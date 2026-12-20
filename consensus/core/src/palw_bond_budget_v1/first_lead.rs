//! RFC-0012 §3.2. One non-transferable first opportunity per model.
//! The authenticated activation/migration must supply the immutable plan,
//! including the historical first identity. No private or public preset
//! currently supplies plans. A CLI quote is never a plan.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize)]
pub struct Plan {
    pub model: Hash64,
    pub first_id: Hash64,
    pub owner_epoch: u64,
    pub expires_exclusive: u64,
    pub reward_sompi: u64,
}

// Reuse table 5's fixed-size auxiliary encoding and ordinary delta 190.
// The epoch's two existing reservation counters are the only debits.
// The aggregate ledger is their sum, not a second independently spendable pot.
pub(super) const MARKER: u64 = u64::MAX - 2;
pub(super) fn is_record(row: &PalwModelBudgetRowV1) -> bool {
    row.reserved_sompi == MARKER && matches!(row.capital, HELD | ASSIGNED | EXPIRED)
}

// An auxiliary marker is outside the representable sum of all live capital.
const HELD: u128 = u128::MAX;
const ASSIGNED: u128 = u128::MAX - 1;
const EXPIRED: u128 = u128::MAX - 2;

/// No plan can be supplied by a worker, mutable local policy or RPC.
/// A future versioned fence must bind the complete migration and plan set.
/// Keep expired plans through the first post-expiry tick, including DAA skips.
pub(crate) fn approved_plans(_params: &crate::palw_state_v2::PalwStateParamsV2, _now: u64) -> &'static [Plan] {
    &[]
}

impl Plan {
    fn key(&self) -> Hash64 {
        // Never key the tombstone by epoch, assignment or mutable identity.
        keyed64(b"misaka-palw/bond-budget/first-lead/v1", &[self.model.as_byte_slice()])
    }

    fn row(&self, status: u128) -> PalwModelBudgetRowV1 {
        let id = keyed64(b"misaka-palw/bond-budget/first-lead-terms/v1", &[&enc(self)]);
        PalwModelBudgetRowV1 {
            epoch: self.owner_epoch,
            capital: status,
            weight: PalwAllocationWeightV1::from_le_bytes(id.as_bytes()),
            reserved_sompi: MARKER,
        }
    }

    fn record(&self, state: &mut PalwBondBudgetStateV1, status: u128, j: &mut Vec<PalwBudgetWriteV1>) {
        put(&mut state.models, PALW_BUDGET_TABLE_MODELS_V1, &self.key(), Some(self.row(status)), j);
    }

    /// Called after release/roll/accrual and before admitting new consumption.
    /// Also call on an eligibility change in effective order. A previous
    /// epoch's counters have already been dropped by the V3 roll.
    pub fn update(
        &self,
        state: &mut PalwBondBudgetStateV1,
        mirror: &PalwBondBudgetMirrorV1,
        now: u64,
        eligible: bool,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<(), &'static str> {
        let epoch = state.header.allocation.ok_or("missing allocation")?;
        if self.first_id == Hash64::default()
            || self.reward_sompi == 0
            || !mirror.active_at(now)
            || mirror.policy.digest() != state.header.policy_digest
            || mirror.allocation_epoch_at(now) != Some(epoch.index)
            || !mirror.allocation_at(now).and_then(|p| p.average).is_some_and(|p| p.block_opportunity)
        {
            return Err("invalid first Lead plan or clock");
        }
        if epoch.index < self.owner_epoch {
            return Ok(());
        }
        let held = match state.models.get(&self.key()) {
            None => false,
            Some(r) if *r == self.row(HELD) => true,
            Some(r) if *r == self.row(ASSIGNED) || *r == self.row(EXPIRED) => return Ok(()),
            _ => return Err("first Lead history differs from migration"),
        };
        if !eligible || now >= self.expires_exclusive || epoch.index != self.owner_epoch {
            if held && epoch.index == self.owner_epoch {
                let mut live = *state.models.get(&self.model).ok_or("missing model")?;
                let key = palw_allocation_blocks_key_v1(&self.model, epoch.index);
                let mut blocks = *state.models.get(&key).ok_or("missing block reservation")?;
                if live.epoch != epoch.index
                    || blocks.epoch != epoch.index
                    || blocks.reserved_sompi != PALW_ALLOCATION_BLOCKS_MARKER_V1
                    || blocks.weight.to_le_bytes() != self.model.as_bytes()
                {
                    return Err("different first Lead accounting owner");
                }
                live.reserved_sompi = live.reserved_sompi.checked_sub(self.reward_sompi).ok_or("missing first reward")?;
                blocks.capital = blocks.capital.checked_sub(PALW_BUDGET_BLOCK_UNIT_V1 as u128).ok_or("missing first block")?;
                put(&mut state.models, PALW_BUDGET_TABLE_MODELS_V1, &self.model, Some(live), j);
                put(&mut state.models, PALW_BUDGET_TABLE_MODELS_V1, &key, (blocks.capital != 0).then_some(blocks), j);
            }
            self.record(state, EXPIRED, j);
            return Ok(());
        }
        if held
            || state.model_available(&self.model) < self.reward_sompi
            || state.model_blocks_available_v1(&self.model, now) < PALW_BUDGET_BLOCK_UNIT_V1
        {
            return Ok(());
        }
        // Every live row is limited to floor(accrual * weight / sum).
        // The sum of these floors is bounded by each aggregate accrual.
        let granted = state.reserve_model_reward(&self.model, self.reward_sompi, j);
        debug_assert_eq!(granted, self.reward_sompi);
        state.reserve_model_blocks_v1(&self.model, PALW_BUDGET_BLOCK_UNIT_V1, j);
        self.record(state, HELD, j);
        Ok(())
    }

    pub(crate) fn held(&self, state: &PalwBondBudgetStateV1, now: u64) -> bool {
        now < self.expires_exclusive
            && state.header.allocation.is_some_and(|e| e.index == self.owner_epoch)
            && state.models.get(&self.key()) == Some(&self.row(HELD))
    }

    pub(crate) fn matches(&self, state: &PalwBondBudgetStateV1, now: u64, ask: PalwBudgetAskV1) -> bool {
        self.held(state, now) && ask.block_units == PALW_BUDGET_BLOCK_UNIT_V1 && ask.reward_sompi == self.reward_sompi
    }

    /// The claim now owns the existing debits. No release and re-reserve
    /// interval, no discount on per-bond limits, no credit to a second claim.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn transfer(
        &self,
        state: &mut PalwBondBudgetStateV1,
        policy: &PalwBondBudgetPolicyV1,
        capital: u64,
        id: Hash64,
        bond: PalwBondKeyV2,
        now: u64,
        ask: PalwBudgetAskV1,
        mode: PalwHoldModeV1,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<PalwBudgetVectorV1, PalwBudgetRefusalV1> {
        if !self.matches(state, now, ask) {
            return Err(PalwBudgetRefusalV1::ModelBlockOpportunity);
        }
        let grant = state.preview_claim_moded_v1(policy, capital, bond, None, ask, mode)?;
        if grant.reward_sompi != self.reward_sompi {
            return Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward });
        }
        state.reserve_liable_moded_v1(
            policy,
            capital,
            id,
            bond,
            Some((self.model, self.owner_epoch)),
            now,
            grant,
            ask.liability_sompi,
            PalwBudgetOriginV1::Attempt,
            true,
            mode,
            j,
        )?;
        self.record(state, ASSIGNED, j);
        Ok(grant)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;

    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn bond(i: u32) -> PalwBondKeyV2 {
        PalwBondKeyV2(TransactionOutpoint::new(h(100), i))
    }
    fn setup() -> (PalwBondBudgetMirrorV1, PalwBondBudgetStateV1, Plan) {
        let mirror = PalwBondBudgetMirrorV1 {
            from_daa: 0,
            policy: PalwBondBudgetPolicyV1::unapproved_probe_v1(),
            allocation: Some((0, palw_model_bond_allocation_estimate_v1())),
        };
        let p = mirror.allocation_at(0).unwrap();
        let mut b = PalwBondBudgetStateV1::new(0, &mirror.policy);
        let mut j = vec![];
        b.assign(p, bond(1), &[(h(1), 7000), (h(2), 7000)], 1, 14000, 0, |_| true, &mut j).unwrap();
        b.roll_epoch_v3(p, 2, 1440, |_| (14000, true), &BTreeMap::new(), |_, a| a, &mut j);
        let plan = Plan { model: h(1), first_id: h(9), owner_epoch: 2, expires_exclusive: 1460, reward_sompi: 5 };
        (mirror, b, plan)
    }

    fn replay(b: &mut PalwBondBudgetStateV1, journal: &[PalwBudgetWriteV1], undo: bool) {
        for i in 0..journal.len() {
            let PalwBudgetWriteV1::Row { table, key, old, new } = &journal[if undo { journal.len() - i - 1 } else { i }] else {
                panic!("no header writes in this operation")
            };
            b.apply_row(*table, key, old, new, undo).unwrap();
        }
    }

    #[test]
    fn both_accruals_before_reservation_and_only_one_regular_attempt() {
        let (m, mut b, p) = setup();
        let mut j = vec![];
        b.accrue(9, &mut vec![]);
        p.update(&mut b, &m, 1441, true, &mut j).unwrap();
        assert!(j.is_empty());
        b.accrue(1, &mut vec![]);
        let before = b.clone();
        p.update(&mut b, &m, 1441, true, &mut j).unwrap();
        let held = b.clone();
        assert_eq!((b.model_available(&h(1)), b.model_blocks_available_v1(&h(1), 1441)), (0, 0));
        assert_eq!((b.model_available(&h(2)), b.model_blocks_available_v1(&h(2), 1441)), (5, PALW_BUDGET_BLOCK_UNIT_V1));
        replay(&mut b, &j, true);
        assert_eq!(b, before);
        replay(&mut b, &j, false);
        assert_eq!(b, held);
        j.clear();
        p.update(&mut b, &m, 1442, true, &mut j).unwrap();
        assert!(j.is_empty());
        let ask = PalwBudgetAskV1 { block_units: PALW_BUDGET_BLOCK_UNIT_V1, reward_sompi: 5, ..Default::default() };
        let mode = PalwHoldModeV1::PanelOne;
        assert!(p.transfer(&mut b, &m.policy, 0, h(10), bond(1), 1442, ask, mode, &mut j).is_err());
        assert!(j.is_empty());
        p.transfer(&mut b, &m.policy, 10_000_000, h(10), bond(1), 1442, ask, mode, &mut j).unwrap();
        assert_eq!(b.claim_row(&h(10)).unwrap().reserved.reward_sompi, 5);
        assert_eq!(b.models[&h(1)].reserved_sompi, 5);
        assert_eq!(b.model_blocks_available_v1(&h(1), 1442), PALW_BUDGET_BLOCK_UNIT_V1 / 2);
        assert!(p.transfer(&mut b, &m.policy, 10_000_000, h(11), bond(2), 1442, ask, mode, &mut j).is_err());
        let accepted = b.clone();
        replay(&mut b, &j, true);
        assert_eq!(b, held);
        replay(&mut b, &j, false);
        assert_eq!(b, accepted);
        let mut restored: PalwBondBudgetStateV1 = borsh::from_slice(&enc(&b)).unwrap();
        p.update(&mut restored, &m, 1443, true, &mut vec![]).unwrap();
        assert_eq!(restored, accepted);
    }

    #[test]
    fn expiry_or_revocation_releases_only_the_hold_and_never_recreates_it() {
        for (at, allowed) in [(1460, true), (1442, false)] {
            let (m, mut b, p) = setup();
            b.accrue(40, &mut vec![]);
            let mut j = vec![];
            p.update(&mut b, &m, 1440, true, &mut j).unwrap();
            assert!(j.is_empty());
            p.update(&mut b, &m, 1441, true, &mut j).unwrap();
            assert_eq!(b.reserve_model_reward(&h(1), 2, &mut j), 2);
            b.reserve_model_blocks_v1(&h(1), 17, &mut j);
            p.update(&mut b, &m, at, allowed, &mut j).unwrap();
            assert_eq!(b.models[&h(1)].reserved_sompi, 2);
            assert_eq!(b.models[&palw_allocation_blocks_key_v1(&h(1), 2)].capital, 17);
            j.clear();
            p.update(&mut b, &m, at + 1, true, &mut j).unwrap();
            assert!(j.is_empty());
            let replacement = Plan { first_id: h(8), ..p };
            assert!(replacement.update(&mut b, &m, at + 1, true, &mut j).is_err());
        }
    }

    #[test]
    fn epoch_roll_never_debits_new_rows() {
        let (m, mut b, mut p) = setup();
        p.expires_exclusive = 3000;
        b.accrue(10, &mut vec![]);
        p.update(&mut b, &m, 1441, true, &mut vec![]).unwrap();
        b.roll_epoch_v3(m.allocation_at(2160).unwrap(), 3, 2160, |_| (14000, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        b.accrue(40, &mut vec![]);
        p.update(&mut b, &m, 2161, true, &mut vec![]).unwrap();
        assert_eq!(b.model_available(&h(1)), 20);
        assert_eq!(b.model_blocks_available_v1(&h(1), 2161), PALW_BUDGET_BLOCK_UNIT_V1);
        assert_eq!(b.models[&p.key()], p.row(EXPIRED));
    }
}
