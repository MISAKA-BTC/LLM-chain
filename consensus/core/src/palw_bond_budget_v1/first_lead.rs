//! RFC-0012 §3.2. One non-transferable first opportunity per model.
//! The authenticated activation/migration must supply the immutable plan,
//! including the historical first identity. A CLI quote is never a plan.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize)]
pub struct Plan {
    pub model: Hash64,
    pub market_position: u64,
    pub first_id: Hash64,
    pub owner_epoch: u64,
    pub expires_exclusive: u64,
    pub reward_sompi: u64,
}

// Reuse table 5's fixed-size auxiliary encoding and ordinary delta 190.
// No normal model debit is created by a first-pool grant.
const MARKER: u64 = u64::MAX - 2;
const HELD: u128 = u128::MAX;
const ASSIGNED: u128 = u128::MAX - 1;
const EXPIRED: u128 = u128::MAX - 2;
const SPLIT: u128 = u128::MAX - 3;
const NO_BLOCK: u128 = u128::MAX - 4;
const NO_REWARD: u128 = u128::MAX - 5;
const NO_BOTH: u128 = u128::MAX - 6;
const ORDINARY: u128 = u128::MAX - 7;
pub(super) fn is_record(row: &PalwModelBudgetRowV1) -> bool {
    row.reserved_sompi == MARKER && row.capital >= ORDINARY
}

#[derive(Debug, Clone)]
pub(crate) struct Rule {
    pub plans: Vec<Plan>,
    pub epoch: u64,
    pub first_blocks: u64,
    pub first_reward: u64,
    // Must come from the versioned epoch budget, never a local forecast.
    pub total_reward: u64,
    pub actual_carve: bool,
}

#[path = "first_lead_policy.rs"]
mod policy;
#[path = "first_lead_t12.rs"]
pub(crate) mod t12;
pub use t12::{ExecHistory, Testnet12Fence};
pub use policy::Policy;
pub(crate) use policy::{approved_rule, ordinary_bootstrap, selected_plan};

pub(super) fn split_key() -> Hash64 {
    keyed64(b"misaka-palw/bond-budget/first-lead-split/v1", &[])
}

// Bytes 32..40 were zero for fixed genesis cards. Keep those rows byte-identical.
const ACTUAL_CARVE: &[u8; 8] = b"T12CARV3";

// A Testnet12 allocation epoch starts at 18,400 and spans 720 DAA.
// This tag cannot name an ordinary epoch on that schedule. The original
// allocation epoch remains in the model's immutable first Lead record.
pub(super) const DEDICATED_DEBIT: u64 = u64::MAX;

pub(crate) fn actual_carve(b: &PalwBondBudgetStateV1, epoch: u64) -> bool {
    b.models.get(&split_key()).is_some_and(|r| {
        r.epoch == epoch && r.capital == SPLIT && r.reserved_sompi == MARKER
            && &r.weight.to_le_bytes()[32..40] == ACTUAL_CARVE
    })
}

/// Apply the legacy curve to only the ordinary fraction. Round down on
/// each axis. An expired first grant cannot increase this fraction.
pub(crate) fn ordinary(b: &PalwBondBudgetStateV1, epoch: u64, gross: u64, blocks: bool) -> u64 {
    let gross = if blocks { gross } else { gross.saturating_sub(first_exec::deduction(b, epoch)) };
    let Some((total, first)) = split(b, epoch, blocks) else { return gross };
    if !blocks && actual_carve(b, epoch) {
        // DAA is not a block count. Reserve exactly one carve, even on a long plateau.
        return gross.saturating_sub(first);
    }
    if total == 0 {
        return 0;
    }
    (u128::from(gross.min(total)) * u128::from(total.saturating_sub(first)) / u128::from(total)) as u64
}

pub(super) fn required_gross(b: &PalwBondBudgetStateV1, epoch: u64, net: u64, blocks: bool) -> Option<u64> {
    let net = if blocks || net == 0 { net } else { net.checked_add(first_exec::deduction(b, epoch))? };
    let Some((total, first)) = split(b, epoch, blocks) else { return Some(net) };
    if !blocks && actual_carve(b, epoch) {
        return if net == 0 { Some(0) } else { net.checked_add(first) };
    }
    let available = total.checked_sub(first)?;
    if net == 0 {
        return Some(0);
    }
    if net > available {
        return None;
    }
    Some((u128::from(net) * u128::from(total)).div_ceil(u128::from(available)) as u64)
}

pub(crate) fn split(b: &PalwBondBudgetStateV1, epoch: u64, blocks: bool) -> Option<(u64, u64)> {
    let r = b.models.get(&split_key()).filter(|r| r.epoch == epoch && r.capital == SPLIT && r.reserved_sompi == MARKER)?;
    let bytes = r.weight.to_le_bytes();
    let at = if blocks { 0 } else { 16 };
    let total = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let first = u64::from_le_bytes(bytes[at + 8..at + 16].try_into().unwrap());
    Some((total, first))
}

impl Rule {
    pub(crate) fn apply(
        &self,
        b: &mut PalwBondBudgetStateV1,
        mirror: &PalwBondBudgetMirrorV1,
        now: u64,
        eligible: impl Fn(Hash64) -> bool,
        j: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<(), &'static str> {
        let e = b.header.allocation.ok_or("missing allocation")?;
        let policy = mirror.allocation_at(now).ok_or("inactive allocation")?;
        let total_blocks = policy.epoch_daa.checked_mul(PALW_BUDGET_BLOCK_UNIT_V1).ok_or("block supply overflow")?;
        if e.index != self.epoch
            || mirror.allocation_epoch_at(now) != Some(self.epoch)
            || mirror.policy.digest() != b.header.policy_digest
            || !policy.average.is_some_and(|a| a.block_opportunity)
            || self.first_blocks > total_blocks
            || self.first_reward > self.total_reward
        {
            return Err("invalid first Lead split");
        }
        let mut bytes = [0; 64];
        for (chunk, x) in bytes.chunks_exact_mut(8).zip([total_blocks, self.first_blocks, self.total_reward, self.first_reward]) {
            chunk.copy_from_slice(&x.to_le_bytes());
        }
        if self.actual_carve {
            bytes[32..40].copy_from_slice(ACTUAL_CARVE);
        }
        let split = PalwModelBudgetRowV1 {
            epoch: self.epoch,
            capital: SPLIT,
            reserved_sompi: MARKER,
            weight: PalwAllocationWeightV1::from_le_bytes(bytes),
        };
        let mut ordered: Vec<_> = self.plans.iter().collect();
        ordered.sort_by_key(|p| (p.market_position, p.model));
        let mut seen = std::collections::BTreeSet::new();
        let mut bound_keys = std::collections::BTreeSet::new();
        let mut blocks = self.first_blocks;
        let mut reward = self.first_reward;
        let mut candidates = vec![];
        let mut release = vec![];
        // Reconstruct outstanding debits before ranking NEW candidates.
        for p in ordered {
            if !seen.insert(p.model) || p.first_id == Hash64::default() || p.reward_sompi == 0 || p.owner_epoch > e.index {
                return Err("invalid first Lead identity");
            }
            bound_keys.insert(p.key());
            let valid = p.owner_epoch == e.index
                && now < p.expires_exclusive
                && eligible(p.model)
                && b.models.get(&p.model).is_some_and(|r| {
                    r.epoch == e.index && !PalwBondBudgetStateV1::is_allocation_aux_row_v1(r) && r.capital != 0 && !r.weight.is_zero()
                });
            if let Some(r) = b.models.get(&p.key()) {
                if !is_record(r) || r.capital == SPLIT || *r != p.row(r.capital) {
                    return Err("first Lead history differs from migration");
                }
                if r.capital == HELD && !valid {
                    release.push(p);
                } else if p.owner_epoch == e.index && matches!(r.capital, HELD | ASSIGNED) {
                    blocks = blocks.checked_sub(PALW_BUDGET_BLOCK_UNIT_V1).ok_or("first block overspend")?;
                    reward = reward.checked_sub(p.reward_sompi).ok_or("first reward overspend")?;
                }
            } else if valid {
                candidates.push(p)
            } else {
                release.push(p)
            }
        }
        // Do not silently refund another grant if a plan was omitted at a
        // migration or eligibility boundary. History rows are not live debits.
        if b.models.iter().any(|(k, r)| {
            is_record(r) && (r.capital == HELD || (r.epoch == e.index && r.capital == ASSIGNED)) && !bound_keys.contains(k)
        }) {
            return Err("incomplete first Lead plan set");
        }
        match b.models.get(&split_key()) {
            Some(r) if *r == split => {}
            Some(r) if r.epoch >= e.index || !is_record(r) || r.capital != SPLIT => return Err("different first Lead split"),
            _ => put(&mut b.models, PALW_BUDGET_TABLE_MODELS_V1, &split_key(), Some(split), j),
        }
        for p in release {
            p.record(b, EXPIRED, j);
        }
        for p in candidates {
            let status = match (blocks < PALW_BUDGET_BLOCK_UNIT_V1, reward < p.reward_sompi) {
                (true, true) => NO_BOTH,
                (true, false) => NO_BLOCK,
                (false, true) => NO_REWARD,
                (false, false) => {
                    blocks -= PALW_BUDGET_BLOCK_UNIT_V1;
                    reward -= p.reward_sompi;
                    HELD
                }
            };
            p.record(b, status, j);
        }
        Ok(())
    }
}

impl Plan {
    fn key(&self) -> Hash64 { Self::model_key(self.model) }

    fn model_key(model: Hash64) -> Hash64 {
        // Never key the tombstone by epoch, assignment or mutable identity.
        keyed64(b"misaka-palw/bond-budget/first-lead/v1", &[model.as_byte_slice()])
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

    pub(crate) fn record_ordinary(&self, state: &mut PalwBondBudgetStateV1, j: &mut Vec<PalwBudgetWriteV1>) {
        if state.models.get(&self.key()).is_none_or(|r| matches!(r.capital, NO_BOTH | NO_BLOCK | NO_REWARD | EXPIRED | HELD)) {
            self.record(state, ORDINARY, j);
        }
    }
    pub(crate) fn decision(&self, b: &PalwBondBudgetStateV1) -> Option<&'static str> {
        Some(match b.models.get(&self.key())?.capital {
            HELD => "reserved",
            ASSIGNED => "assigned",
            EXPIRED => "expired",
            ORDINARY => "ordinary",
            NO_BOTH => "blocksAndReward",
            NO_BLOCK => "blocks",
            NO_REWARD => "reward",
            _ => return None,
        })
    }
    pub(crate) fn held(&self, state: &PalwBondBudgetStateV1, now: u64) -> bool {
        now < self.expires_exclusive
            && state.header.allocation.is_some_and(|e| e.index == self.owner_epoch)
            && state.models.get(&self.key()) == Some(&self.row(HELD))
    }

    pub(crate) fn usable(&self, state: &PalwBondBudgetStateV1, now: u64) -> bool {
        self.held(state, now)
            && (!actual_carve(state, self.owner_epoch)
                || state.header.allocation.is_some_and(|e| e.accrued_sompi >= self.reward_sompi))
    }

    pub(crate) fn matches(&self, state: &PalwBondBudgetStateV1, now: u64, ask: PalwBudgetAskV1) -> bool {
        self.usable(state, now) && ask.block_units == PALW_BUDGET_BLOCK_UNIT_V1 && ask.reward_sompi == self.reward_sompi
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
        // Retain the model for Panel exposure attribution. A dedicated
        // reward never debits the ordinary model reservation counter.
        let attribution = actual_carve(state, self.owner_epoch).then_some((self.model, DEDICATED_DEBIT));
        state.reserve_liable_moded_v1(
            policy,
            capital,
            id,
            bond,
            attribution,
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
        let plan = Plan { market_position: 1, model: h(1), first_id: h(9), owner_epoch: 2, expires_exclusive: 1460, reward_sompi: 5 };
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

    fn card(m: &PalwBondBudgetMirrorV1) -> Policy {
        Policy {
            activation: 0, epoch_daa: 720, epoch_reward_limit: 100, dedicated_leads: 1,
            dedicated_reward: 10, lead_reward: 5, lifetime_daa: 20, budget_digest: m.policy.digest(),
        }
    }

    #[test]
    fn genesis_schedule_rejects_inconsistent_split_boundary_and_unknown_history() {
        let (m, b, _) = setup();
        let c = card(&m);
        let bytes = c.genesis_trailer().unwrap();
        assert_eq!(Policy::read(&bytes), Some(c));
        assert!(Policy::read(&bytes[1..]).is_none());
        assert!(c.derive(&m, &b, 1440, |_| None).is_err());
        assert!(c.derive(&m, &b, 2160, |_| Some(0)).is_err());
        for bad in [
            Policy { activation: 1, ..c }, Policy { budget_digest: h(0), ..c },
            Policy { dedicated_leads: 720, ..c }, Policy { dedicated_reward: 101, ..c },
            Policy { lifetime_daa: 721, ..c }, Policy { lead_reward: 0, ..c },
        ] {
            assert!(bad.validate(&m).is_err());
        }
    }

    #[test]
    fn ordinary_bootstrap_lead_survives_reassignment_without_taking_a_second_slot() {
        let (m, _, _) = setup();
        let c = card(&m);
        let alloc = m.allocation_at(0).unwrap();
        let mut b = PalwBondBudgetStateV1::new(0, &m.policy);
        let rank = |id| Some(u64::from(id != h(1)));
        let roll = |b: &mut PalwBondBudgetStateV1, index| {
            b.roll_epoch_v3(alloc, index, index * 720, |_| (14000, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        };
        roll(&mut b, 0);
        c.derive(&m, &b, 0, rank).unwrap().apply(&mut b, &m, 0, |_| true, &mut vec![]).unwrap();
        let before = b.clone();
        let first = ordinary_bootstrap(Some(c), None, &b, 1, h(1), rank).unwrap().unwrap();
        assert!(!first.usable(&b, 1));
        assert!(ordinary_bootstrap(Some(c), None, &b, 1, h(1), |_| None).is_err());
        assert!(ordinary_bootstrap(None, None, &b, 1, h(1), rank).unwrap().is_none());
        assert!(ordinary_bootstrap(Some(Policy { activation: 2, ..c }), None, &b, 1, h(1), rank).unwrap().is_none());
        let mut journal = vec![];
        first.record_ordinary(&mut b, &mut journal);
        assert!(ordinary_bootstrap(Some(c), None, &b, 2, h(1), rank).unwrap().is_none());
        let spent = b.clone();
        replay(&mut b, &journal, true);
        assert_eq!(b, before);
        replay(&mut b, &journal, false);
        assert_eq!(b, spent);
        b = borsh::from_slice(&borsh::to_vec(&b).unwrap()).unwrap();
        b.assign(alloc, bond(1), &[(h(1), 7000), (h(2), 7000)], 1, 14000, 0, |_| true, &mut vec![]).unwrap();
        roll(&mut b, 2);
        let rule = c.derive(&m, &b, 1440, rank).unwrap();
        rule.apply(&mut b, &m, 1440, |_| true, &mut vec![]).unwrap();
        assert_eq!(first.decision(&b), Some("ordinary"));
        let other = rule.plans.iter().find(|p| p.model == h(2)).unwrap();
        assert!(other.held(&b, 1440));
        b.assign(alloc, bond(1), &[(h(1), 14000)], 2, 14000, 2, |_| true, &mut vec![]).unwrap();
        roll(&mut b, 4);
        let rule = c.derive(&m, &b, 2880, rank).unwrap();
        rule.apply(&mut b, &m, 2880, |_| true, &mut vec![]).unwrap();
        assert_eq!(first.decision(&b), Some("ordinary"));
        assert!(!rule.plans.iter().any(|p| p.held(&b, 2880)));
    }

    #[test]
    fn ledger_first_lead_uses_all_rows_stable_market_rank_and_original_epoch() {
        let (m, mut b, _) = setup();
        let c = card(&m);
        let positions = |model| Some(u64::from(model == h(1)));
        let rule = c.derive(&m, &b, 1441, positions).unwrap();
        assert_eq!(rule.plans.len(), 2);
        let second = *rule.plans.iter().find(|p| p.model == h(2)).unwrap();
        let first = *rule.plans.iter().find(|p| p.model == h(1)).unwrap();
        let initial = b.clone();
        let mut journal = vec![];
        rule.apply(&mut b, &m, 1441, |_| true, &mut journal).unwrap();
        assert!(second.held(&b, 1459));
        assert_eq!(first.decision(&b), Some("blocks"));
        let mut rolled_back = b.clone();
        replay(&mut rolled_back, &journal, true);
        assert_eq!(rolled_back, initial);
        let changed = c.derive(&m, &b, 1442, |_| Some(0)).unwrap();
        assert!(changed.apply(&mut b, &m, 1442, |_| true, &mut vec![]).is_err());
        let expired = c.derive(&m, &b, 1460, positions).unwrap();
        expired.apply(&mut b, &m, 1460, |_| true, &mut vec![]).unwrap();
        assert_eq!(second.decision(&b), Some("expired"));
        b.roll_epoch_v3(m.allocation_at(2160).unwrap(), 3, 2160, |_| (14000, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        let next = c.derive(&m, &b, 2160, positions).unwrap();
        assert_eq!(next.plans, rule.plans);
        next.apply(&mut b, &m, 2160, |_| true, &mut vec![]).unwrap();
        assert_eq!(second.decision(&b), Some("expired"));
        assert_eq!(first.decision(&b), Some("blocks"));
    }

    fn rule(plans: &[Plan]) -> Rule {
        Rule { plans: plans.to_vec(), epoch: 2, first_blocks: 2 * PALW_BUDGET_BLOCK_UNIT_V1, first_reward: 10, total_reward: 100, actual_carve: false }
    }
    #[test]
    fn simultaneous_activation_with_zero_accrual_and_independent_pools() {
        let (m, mut b, p) = setup();
        let other = Plan { model: h(2), reward_sompi: 6, ..p };
        let before = b.clone();
        let mut j = vec![];
        rule(&[other, p]).apply(&mut b, &m, 1440, |_| true, &mut j).unwrap();
        assert!(p.held(&b, 1440));
        assert_eq!(other.decision(&b), Some("reward"));
        assert_eq!(b.model_available(&p.model), 0);
        let held = b.clone();
        assert!(rule(&[other]).apply(&mut b, &m, 1441, |_| true, &mut vec![]).is_err());
        assert_eq!(b, held);
        replay(&mut b, &j, true);
        assert_eq!(b, before);
        j.clear();
        rule(&[p, other]).apply(&mut b, &m, 1440, |_| true, &mut j).unwrap();
        assert_eq!(b, held);
        j.clear();
        other.record_ordinary(&mut b, &mut j);
        assert_eq!(other.decision(&b), Some("ordinary"));
        replay(&mut b, &j, true);
        assert_eq!(b, held);
        b.accrue(100, &mut vec![]);
        assert_eq!(b.model_available(&p.model), 45);
        assert_eq!(b.model_blocks_available_v1(&p.model, 2159), 359 * PALW_BUDGET_BLOCK_UNIT_V1);
    }
    #[test]
    fn market_priority_and_skip_over_unaffordable_candidate() {
        let (m, mut b, p) = setup();
        let other = Plan { market_position: 0, model: h(2), ..p };
        let plans = [p, other];
        let mut r = rule(&plans);
        r.first_blocks = PALW_BUDGET_BLOCK_UNIT_V1;
        r.apply(&mut b, &m, 1440, |_| true, &mut vec![]).unwrap();
        assert!(other.held(&b, 1440));
        assert_eq!(p.decision(&b), Some("blocks"));
        let (_, mut b, _) = setup();
        rule(&[p, Plan { reward_sompi: 11, ..other }]).apply(&mut b, &m, 1440, |_| true, &mut vec![]).unwrap();
        assert!(p.held(&b, 1440));
    }
    #[test]
    fn first_transfer_at_zero_ordinary_accrual_and_reorg() {
        let (m, mut b, p) = setup();
        let mut j = vec![];
        rule(&[p]).apply(&mut b, &m, 1440, |_| true, &mut j).unwrap();
        let held = b.clone();
        j.clear();
        let ask = PalwBudgetAskV1 { block_units: PALW_BUDGET_BLOCK_UNIT_V1, reward_sompi: 5, ..Default::default() };
        let mode = PalwHoldModeV1::PanelOne;
        assert!(p.transfer(&mut b, &m.policy, 0, h(10), bond(1), 1442, ask, mode, &mut j).is_err());
        assert!(j.is_empty());
        p.transfer(&mut b, &m.policy, 10_000_000, h(10), bond(1), 1442, ask, mode, &mut j).unwrap();
        assert_eq!(b.claim_row(&h(10)).unwrap().reserved.reward_sompi, 5);
        assert_eq!(b.models[&h(1)].reserved_sompi, 0);
        assert_eq!(b.model_blocks_available_v1(&h(1), 1442), held.model_blocks_available_v1(&h(1), 1442));
        assert!(p.transfer(&mut b, &m.policy, 10_000_000, h(11), bond(2), 1442, ask, mode, &mut j).is_err());
        let accepted = b.clone();
        replay(&mut b, &j, true);
        assert_eq!(b, held);
        replay(&mut b, &j, false);
        assert_eq!(b, accepted);
        let mut restored: PalwBondBudgetStateV1 = borsh::from_slice(&enc(&b)).unwrap();
        rule(&[p]).apply(&mut restored, &m, 1443, |_| true, &mut vec![]).unwrap();
        assert_eq!(restored, accepted);
    }

    #[test]
    fn expiry_or_revocation_releases_only_the_hold_and_never_recreates_it() {
        for (at, allowed) in [(1460, true), (1442, false)] {
            let (m, mut b, p) = setup();
            b.accrue(40, &mut vec![]);
            let mut j = vec![];
            rule(&[p]).apply(&mut b, &m, 1440, |_| true, &mut j).unwrap();
            assert!(p.held(&b, 1440));
            rule(&[p]).apply(&mut b, &m, 1441, |_| true, &mut j).unwrap();
            assert_eq!(b.reserve_model_reward(&h(1), 2, &mut j), 2);
            b.reserve_model_blocks_v1(&h(1), 17, &mut j);
            rule(&[p]).apply(&mut b, &m, at, |_| allowed, &mut j).unwrap();
            assert_eq!(b.models[&h(1)].reserved_sompi, 2);
            assert_eq!(b.models[&palw_allocation_blocks_key_v1(&h(1), 2)].capital, 17);
            j.clear();
            rule(&[p]).apply(&mut b, &m, at + 1, |_| true, &mut j).unwrap();
            assert!(j.is_empty());
            let replacement = Plan { first_id: h(8), ..p };
            assert!(rule(&[replacement]).apply(&mut b, &m, at + 1, |_| true, &mut j).is_err());
        }
    }

    #[test]
    fn epoch_roll_never_debits_new_rows() {
        let (m, mut b, mut p) = setup();
        p.expires_exclusive = 3000;
        b.accrue(10, &mut vec![]);
        rule(&[p]).apply(&mut b, &m, 1441, |_| true, &mut vec![]).unwrap();
        b.roll_epoch_v3(m.allocation_at(2160).unwrap(), 3, 2160, |_| (14000, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        b.accrue(40, &mut vec![]);
        Rule { epoch: 3, first_blocks: 0, first_reward: 0, ..rule(&[p]) }.apply(&mut b, &m, 2161, |_| true, &mut vec![]).unwrap();
        assert_eq!(b.model_available(&h(1)), 20);
        assert_eq!(b.model_blocks_available_v1(&h(1), 2161), PALW_BUDGET_BLOCK_UNIT_V1);
        assert_eq!(b.models[&p.key()], p.row(EXPIRED));
    }
}
