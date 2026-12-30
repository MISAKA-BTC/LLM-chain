//! A cold reader of the same immutable owner rows used by the normal fold.
//! Reopening a different branch
//! rebuilds it from that branch's market, payment and liability journals.
use super::*;
use crate::{
    palw_model_market_v1::PALW_MODEL_SUPPLY_UNITS_V1,
    palw_state_v2::moe3_migration::{self, CURSOR, HISTORICAL, PENDING, Progress},
    palw_vesting_v1::{palw_reporter_payout_key_v1, palw_vesting_payout_key_v1},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WholeHoldingV1 {
    pub model: Hash64,
    pub original_holder: Hash64,
    pub whole_units: u64,
    pub since: Option<u64>,
    /// When true these units already contribute to MOE3 holders. They
    /// cannot be counted again or assigned to a wallet from the holder ID.
    pub included_in_atoms: bool,
}

pub struct SelectedHoldingsV1<'a> {
    state: &'a PalwChainStateV2,
    pub block: Hash64,
    pub daa: u64,
    pub vesting_sompi: u128,
    pub pending_payout_sompi: u128,
    pub deferred_refund_sompi: u128,
    /// Kept separate from queued payments and still-contested entitlements.
    pub reporter_award_sompi: u128,
    pub pending_reveal_sompi: u128,
}

impl SelectedHoldingsV1<'_> {
    /// Defer hashing the selected state until an observer requests the root.
    /// Cold-start and IBD already authenticate the native commitment.
    pub fn root(&self) -> Hash64 {
        self.state.state_root()
    }

    pub fn whole_positions(&self) -> impl Iterator<Item = WholeHoldingV1> + '_ {
        self.state.model_positions_iter().map(|(&(model, original_holder), &whole_units)| WholeHoldingV1 {
            model,
            original_holder,
            whole_units,
            since: self.state.model_position_since(&model, &original_holder),
            included_in_atoms: self.state.moe3_legacy_market_migrated(model),
        })
    }

    /// Returns (released, escrowed) POSITION in atoms. A retired book
    /// retains its ownership rows, even though new orders are disabled.
    pub fn wallet_atoms(&self, model: Hash64, owner: Hash64) -> Result<(u128, u128), PalwStateV2Error> {
        let free = self.state.position_value(&wallet_position(model, owner))?;
        let locked = reservations::balances(self.state, model, owner)?.1;
        Ok((free, locked))
    }

    /// The bond outpoint is the original ownership key. A missing payout
    /// identity does not erase the balance or authorize an alternate payee.
    pub fn bond_atoms(&self, model: Hash64, bond: PalwBondKeyV2) -> Result<(u128, Option<Hash64>), PalwStateV2Error> {
        Ok((self.state.position_value(&position(model, bond))?, self.state.bond(&bond).map(|b| b.payout_payload)))
    }

    /// Contested claims retain the accepted contract and its original clock.
    /// Their conditional escrow is not a payable reward.
    pub fn open_claims(&self) -> impl Iterator<Item = (&Hash64, &PalwClaimStateV2)> {
        self.state.claims_iter().filter(|(_, claim)| !claim.phase.is_terminal())
    }

    /// A funded buy waiting for coinbase queue room still has its own
    /// ordering score, source transaction and committed refund payload.
    pub fn deferred_refunds(&self) -> impl Iterator<Item = Result<(u64, Hash64, PalwPayoutV2), PalwStateV2Error>> + '_ {
        deferred(self.state)
    }

    pub fn pending_reveals(&self) -> impl Iterator<Item = (&Hash64, &PalwPendingRewardV1)> {
        self.state.reward_pending_iter()
    }

    pub fn reporter_awards(&self) -> impl Iterator<Item = (&Hash64, &PalwPayoutV2)> {
        self.state.reporter_rewards_iter()
    }

    /// Keep the source key, original recipient and amount together.
    pub fn pending_payouts(&self) -> impl Iterator<Item = (&Hash64, &PalwPayoutV2)> {
        self.state.pending_payouts_iter()
    }

    /// Native vesting legs keep their original payees even after the
    /// corresponding bond or claim has retired. Includes the reserve leg.
    pub fn vesting(&self) -> impl Iterator<Item = &crate::palw_vesting_v1::PalwVestingRowV1> {
        self.state.vesting.values()
    }

    pub fn executor_vesting(&self) -> impl Iterator<Item = (&Hash64, &crate::palw_work_slice_v2::PalwExecV2RewardRowV1)> {
        self.state.exec_v2_reward_vesting_iter_v1()
    }
}

fn deferred(state: &PalwChainStateV2) -> impl Iterator<Item = Result<(u64, Hash64, PalwPayoutV2), PalwStateV2Error>> + '_ {
    const INVALID: PalwStateV2Error = DeltaMismatch("inconsistent deferred refund");
    pending_refunds(state).map(|((_, key), raw)| {
        let suffix = key.strip_prefix(DEFERRED).filter(|s| s.len() == REFUND_KEY_LEN).ok_or(INVALID)?;
        let score = u64::from_be_bytes(suffix[..8].try_into().map_err(|_| INVALID)?);
        let id = Hash64::from_bytes(suffix[8..].try_into().map_err(|_| INVALID)?);
        let payout = borsh::from_slice(raw).map_err(|_| INVALID)?;
        Ok((score, id, payout))
    })
}

impl PalwChainStateV2 {
    /// The caller authenticates the selected point and supplies its schedule.
    /// Never use this whole-state traversal on the order admission path.
    pub fn selected_holdings_v1(&self, block: Hash64, expected: Option<Profile>) -> Result<SelectedHoldingsV1<'_>, PalwStateV2Error> {
        let tip = self.last_point().filter(|p| p.block == block).ok_or(DeltaMismatch("wrong asset checkpoint block"))?;
        // Also validates allowance/nonces and the OPEN-derived reservations.
        // The atom supply already includes unredeemed legacy units by model.
        self.check_market_checkpoint_v1(expected)?;
        self.check_whole_backing(tip.daa_score)?;
        let vesting_sompi = self.checked_unmoved_rewards(tip.daa_score)?;
        let pending_payout_sompi = self.pending_payouts_iter().try_fold(0u128, |total, (_, row)| {
            total.checked_add(u128::from(row.amount)).ok_or(DeltaMismatch("pending payout sum overflow"))
        })?;
        let deferred_refund_sompi = deferred(self).try_fold(0u128, |total, item| {
            let (score, _, row) = item?;
            if score > tip.blue_score {
                return Err(DeltaMismatch("deferred refund ahead of selected block"));
            }
            total.checked_add(u128::from(row.amount)).ok_or(DeltaMismatch("deferred refund sum overflow"))
        })?;
        let pending_reveal_sompi = self.reward_pending_iter().try_fold(0u128, |total, (id, row)| {
            if self.reporter_reward(id).is_some() || self.pending_payout(&palw_reporter_payout_key_v1(id)).is_some() {
                return Err(DeltaMismatch("reporter award still open after release"));
            }
            total.checked_add(u128::from(row.amount)).ok_or(DeltaMismatch("pending reveal sum overflow"))
        })?;
        let reporter_award_sompi = self.reporter_rewards_iter().try_fold(0u128, |total, (id, row)| {
            if self.pending_payout(&palw_reporter_payout_key_v1(id)).is_some() {
                return Err(DeltaMismatch("reporter award queued twice"));
            }
            total.checked_add(u128::from(row.amount)).ok_or(DeltaMismatch("reporter award sum overflow"))
        })?;
        Ok(SelectedHoldingsV1 {
            state: self,
            block,
            daa: tip.daa_score,
            vesting_sompi,
            pending_payout_sompi,
            deferred_refund_sompi,
            reporter_award_sompi,
            pending_reveal_sompi,
        })
    }

    fn check_whole_backing(&self, daa: u64) -> Result<(), PalwStateV2Error> {
        for (&line, market) in self.model_markets_iter() {
            if self.moe3_legacy_market_migrated(line)
                || self.moe3_market(line).is_some()
                || self.bmr1_retirement(line).is_some()
                || market.opened_daa > daa
            {
                return Err(BAD);
            }
            if market.is_open() {
                self.moe3_amounts_from_whole_market(&line).map_err(|_| BAD)?.ok_or(BAD)?;
            } else if market.position_units != 0
                || market.retired_units != 0
                || market.sold_units != 0
                || market.msk_reserve != market.seed_pledged_sompi
            {
                return Err(BAD);
            }
        }
        if let Some(route) = &self.kernel_route {
            if let Some(raw) = route.aux.get(&(TABLE, CURSOR.to_vec())) {
                let last: Hash64 = borsh::from_slice(raw).map_err(|_| BAD)?;
                if !self.moe3_legacy_market_pending(last) && !self.moe3_legacy_market_migrated(last) {
                    return Err(BAD);
                }
            }
            for (key, raw) in mdc::rows(route, HISTORICAL) {
                let model = Hash64::from_bytes(key.try_into().map_err(|_| BAD)?);
                let old: crate::palw_model_market_v1::PalwModelMarketV1 = borsh::from_slice(raw).map_err(|_| BAD)?;
                moe3_migration::check_historical_backing(old)?;
                if !self.moe3_legacy_market_migrated(model)
                    || old.opened_daa > daa
                    || old.position_units.checked_add(old.retired_units).is_none_or(|n| n > PALW_MODEL_SUPPLY_UNITS_V1)
                {
                    return Err(BAD);
                }
            }
            let mut pending = false;
            for (key, raw) in mdc::rows(route, PENDING) {
                let model = Hash64::from_bytes(key.try_into().map_err(|_| BAD)?);
                pending = true;
                borsh::from_slice::<Progress>(raw).map_err(|_| BAD)?.check_holdings(self, model)?;
                if self.moe3_legacy_market_migrated(model)
                    || self.moe3_market(model).is_some()
                    || self.bmr1_retirement(model).is_some()
                {
                    return Err(BAD);
                }
            }
            if pending {
                moe3_migration::check_claim_cursors(self)?;
            }
        }
        // One pass in original (line,holder) order. The unredeemed part
        // can decrease but cannot exceed the original holder supply.
        let mut current = None;
        let mut remaining = 0;
        for (&(model, holder), &units) in self.model_positions_iter() {
            if units == 0 || self.model_position_since(&model, &holder).is_some_and(|since| since > daa) {
                return Err(BAD);
            }
            if current != Some(model) {
                current = Some(model);
                let opening = if self.moe3_legacy_market_migrated(model) {
                    self.moe3_legacy_market_history(model)
                } else {
                    self.model_market(&model).copied()
                };
                remaining = opening.filter(|m| m.is_open()).ok_or(BAD)?.positions_out();
            }
            remaining = remaining.checked_sub(units).ok_or(BAD)?;
        }
        if self.model_position_since.keys().any(|k| !self.model_positions.contains_key(k)) {
            return Err(BAD);
        }
        Ok(())
    }

    fn checked_unmoved_rewards(&self, daa: u64) -> Result<u128, PalwStateV2Error> {
        const INVALID: PalwStateV2Error = DeltaMismatch("inconsistent selected vesting or payout obligation");
        let mut held = 0u128;
        for (id, row) in &self.vesting {
            let total = row.total_sompi_u128();
            // The same total can belong to a different Final. Compare the
            // immutable fields copied by write_vesting_row_at_final while
            // its claim is retained. A retired claim leaves its original
            // payees in this row, never derived from today's bond registry.
            let cap = row.escrowed_reward.checked_sub(row.buyback_bound).ok_or(INVALID)?;
            if *id != row.claim_id
                || self.claim(id).is_some_and(|claim| {
                    !matches!(claim.phase, PalwClaimPhaseV2::Final { final_daa } if final_daa == row.final_daa)
                        || row.producer_bond != claim.bond
                        || row.class_id != claim.class_id
                        || row.execution_root != claim.execution_root
                        || row.escrowed_reward != claim.escrowed_reward
                })
                || row.final_daa > daa
                || row.expiry_daa < row.final_daa
                || row.matured_at.is_some_and(|at| at < row.final_daa || at > daa)
                || total > u128::from(cap)
                || self.pending_payout(&palw_vesting_payout_key_v1(id)).is_some()
            {
                return Err(INVALID);
            }
            held = held.checked_add(total).ok_or(INVALID)?;
        }
        for (id, row) in self.exec_v2_reward_vesting_iter_v1() {
            let total = row.total_sompi_u128();
            if row.final_daa > daa
                || row.final_daa > row.liability_until
                || total > u128::from(row.allocation_sompi)
                || self.vesting.get(id).is_some_and(|native| native.final_daa != row.final_daa)
            {
                return Err(INVALID);
            }
            held = held.checked_add(total).ok_or(INVALID)?;
        }
        // Seat queues can aggregate many unrelated claims. Never deduct the
        // whole queue from a particular claim or infer payment from expiry.
        let counters = self.vesting_counters();
        if held.checked_add(counters.moved).and_then(|n| n.checked_add(counters.burned)) != Some(counters.created) {
            return Err(INVALID);
        }
        Ok(held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_model_market_v1::PalwModelMarketV1,
    };

    fn selected() -> PalwChainStateV2 {
        let h = Hash64::from_u64_word;
        let mut s = PalwChainStateV2::genesis();
        s.last_point = Some(PalwBlockContextV2 { block: h(90), daa_score: 10, blue_score: 8, subsidy: 0 });
        s.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        s
    }

    #[test]
    fn fresh_selected_genesis_handles_an_empty_book_and_a_partial_pledge() {
        let h = Hash64::from_u64_word;
        let mut s = PalwChainStateV2::genesis();
        s.last_point = Some(PalwBlockContextV2 { block: h(1), daa_score: 0, blue_score: 0, subsidy: 0 });
        let empty = s.selected_holdings_v1(h(1), None).unwrap();
        assert_eq!(empty.vesting_sompi, 0);
        assert_eq!(empty.pending_payout_sompi, 0);
        s.model_markets.insert(h(2), PalwModelMarketV1::pledge_v1(0, 37, h(3)));
        s.selected_holdings_v1(h(1), None).unwrap();
        s.model_positions.insert((h(2), h(3)), 1);
        assert!(s.selected_holdings_v1(h(1), None).is_err());
    }

    #[test]
    fn original_rows_are_not_a_second_asset_after_conversion() {
        let h = Hash64::from_u64_word;
        let mut s = selected();
        let (model, owner, payer) = (h(3), h(4), h(5));
        let mut old = PalwModelMarketV1::seed_v1(1, 100_000, owner);
        old.position_units -= 2;
        s.model_markets.insert(model, old);
        assert!(s.selected_holdings_v1(h(90), None).is_err());
        s.model_positions.insert((model, owner), 2);
        assert!(s.selected_holdings_v1(h(91), None).is_err());
        let before = s.selected_holdings_v1(h(90), None).unwrap();
        let previous_root = before.root();
        let whole = before.whole_positions().next().unwrap();
        assert_eq!((whole.whole_units, whole.since, whole.included_in_atoms), (2, None, false));
        let market = s.moe3_amounts_from_whole_market(&model).unwrap().unwrap();
        s.model_markets.remove(&model);
        let route = s.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&market).unwrap());
        route.aux.insert((TABLE, index(ACTIVE, model)), borsh::to_vec(&h(12)).unwrap());
        assert!(s.selected_holdings_v1(h(90), None).is_err());
        s.kernel_route.as_mut().unwrap().aux.insert((TABLE, index(HISTORICAL, model)), borsh::to_vec(&old).unwrap());
        let migrated = s.selected_holdings_v1(h(90), None).unwrap();
        assert_eq!(migrated.wallet_atoms(model, payer).unwrap(), (0, 0));
        assert!(migrated.whole_positions().next().unwrap().included_in_atoms);
        assert_ne!(migrated.root(), previous_root);
        let atoms = 2 * POSITION_ATOMS_PER_WHOLE;
        s.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, payer)), borsh::to_vec(&atoms).unwrap());
        assert!(s.selected_holdings_v1(h(90), None).is_err());
        s.model_positions.remove(&(model, owner));
        let released = s.selected_holdings_v1(h(90), None).unwrap();
        assert_eq!(released.wallet_atoms(model, payer).unwrap(), (atoms, 0));
        assert_eq!(released.whole_positions().count(), 0);
        s.model_position_since.insert((model, owner), 9);
        assert!(s.selected_holdings_v1(h(90), None).is_err());
    }

    #[test]
    fn deferred_buy_keeps_original_score_until_coinbase_queue_takes_over() {
        let h = Hash64::from_u64_word;
        let mut s = selected();
        let id = h(32);
        let row = PalwPayoutV2 { payload: h(37), amount: 417 };
        let route = s.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, DEFERRED_COUNT.to_vec()), borsh::to_vec(&1u32).unwrap());
        route.aux.insert((TABLE, refund_key(9, id)), borsh::to_vec(&row).unwrap());
        assert!(s.selected_holdings_v1(h(90), None).is_err());
        let route = s.kernel_route.as_mut().unwrap();
        route.aux.remove(&(TABLE, refund_key(9, id)));
        route.aux.insert((TABLE, refund_key(8, id)), borsh::to_vec(&row).unwrap());
        let held = s.selected_holdings_v1(h(90), None).unwrap();
        assert_eq!((held.deferred_refund_sompi, held.pending_payout_sompi), (417, 0));
        assert_eq!(held.deferred_refunds().next().unwrap().unwrap(), (8, id, row));
        s.pending_payouts.insert(palw_model_refund_payout_key_v1(&id), row);
        assert!(s.selected_holdings_v1(h(90), None).is_err());
        let route = s.kernel_route.as_mut().unwrap();
        route.aux.remove(&(TABLE, refund_key(8, id)));
        route.aux.remove(&(TABLE, DEFERRED_COUNT.to_vec()));
        let queued = s.selected_holdings_v1(h(90), None).unwrap();
        assert_eq!((queued.deferred_refund_sompi, queued.pending_payout_sompi), (0, 417));
    }

    #[test]
    fn native_restore_reopens_unmoved_rewards_even_when_the_book_balances() {
        let h = Hash64::from_u64_word;
        let mut s = selected();
        let block = h(90);
        let original = s.vesting_counters.moved;
        s.vesting_counters.moved = 1;
        s.check_market_checkpoint_v1(None).unwrap();
        assert!(s.selected_holdings_v1(block, None).is_err());
        s.vesting_counters.moved = original;
        assert_eq!(s.selected_holdings_v1(block, None).unwrap().vesting_sompi, 0);
        assert!(s.selected_holdings_v1(h(91), None).is_err());
    }

    #[test]
    fn reporter_award_survives_queue_transition_on_exactly_one_side() {
        let h = Hash64::from_u64_word;
        let mut s = selected();
        let id = h(42);
        let payment = PalwPayoutV2 { payload: h(7), amount: 51 };
        s.reporter_rewards.insert(id, payment);
        let before = s.selected_holdings_v1(h(90), None).unwrap();
        assert_eq!((before.reporter_award_sompi, before.pending_payout_sompi), (51, 0));
        let key = palw_reporter_payout_key_v1(&id);
        s.pending_payouts.insert(key, payment);
        assert!(s.selected_holdings_v1(h(90), None).is_err());
        s.reporter_rewards.remove(&id);
        let after = s.selected_holdings_v1(h(90), None).unwrap();
        assert_eq!((after.reporter_award_sompi, after.pending_payout_sompi), (0, 51));
        assert_eq!(after.pending_payouts().next(), Some((&key, &payment)));
        s.vesting_counters.moved = u128::MAX;
        s.vesting_counters.burned = 1;
        assert!(s.selected_holdings_v1(h(90), None).is_err());
    }
}
