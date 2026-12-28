//! Reopen the source against the selected UTXO snapshot, before any
//! virtual child. A locked award has no maturity row yet. The award
//! block's own coinbase is accepted only on the next selected edge.
use super::*;
use crate::tx::{TransactionOutpoint, UtxoEntry};

impl LockedAward {
    /// The original writer appended ordered BFT seats after the Panel.
    /// Validate each leg separately: an unchanged total cannot authorize
    /// redirecting service to a different seat or changing the odd sompi.
    pub(super) fn check_service_plan(
        &self,
        state: &PalwChainStateV2,
        claim: Hash64,
        award: &AwardReceipt,
        funding: &IssuedFunding,
    ) -> Result<(), &'static str> {
        let route = state.kernel_route.as_ref().ok_or("missing deferred service ledger")?;
        let plan = issued_income::selected_plan(state, route, claim, funding, award.bft_authority, self.bft_service_planned)
            .map_err(|_| "deferred service differs from the original plan")?;
        let seats = plan.as_ref().map_or(0, |p| p.payees.len());
        let count = self.service.len().checked_sub(seats).ok_or("missing deferred BFT recipients")?;
        let (panel, bft) = self.service.split_at(count);
        if bft.iter().copied().ne(plan.iter().flat_map(|p| p.payments(award.bft))) {
            return Err("deferred BFT seats differ from the original split");
        }
        // Public G14 has exactly one approved replay seat. A substituted
        // two- or three-seat split can have the same sum and canonical dust.
        // Old non-G14 archives retain their original bounded seat plan.
        let finality = state.fow1_public_final_receipt(&self.subject.as_bytes());
        if count > 3
            || finality.is_some_and(|r| r.claim != claim || (award.panel != 0 && count != 1))
            || (count == 0) != (award.panel == 0)
            || panel
                .iter()
                .map(|(_, n)| *n)
                .ne(crate::palw_model_market_v1::moe3::service_payments(panel, award.panel).map(|(_, n)| n))
        {
            return Err("deferred Panel seats differ from the original split");
        }
        Ok(())
    }
}

/// A reorg may leave a correct live change and a stale alternative
/// change. Check all derivable purposes even when a receipt is absent.
/// The underlying transaction ids depend on the input, claim and purpose.
pub(super) fn reject_stale_changes(
    claim: Hash64,
    award: &AwardReceipt,
    funding: &IssuedFunding,
    locked: &LockedAward,
    live: Option<(TransactionOutpoint, u64)>,
    lookup: &mut impl FnMut(TransactionOutpoint) -> Option<UtxoEntry>,
) -> Result<(), PalwStateV2Error> {
    use maturity_receipt::DebitReceipt;
    let bad = PalwStateV2Error::DeltaMismatch;
    let service =
        award.panel.checked_add(if locked.bft_service_planned { award.bft } else { 0 }).ok_or(bad("deferred service overflow"))?;
    let original = (funding.outpoint, funding.output_value);
    let after_service = if service == 0 {
        original
    } else {
        DebitReceipt::remainder_for(0, claim, original.0, original.1, service)
            .map_err(bad)?
            .ok_or(bad("missing deferred market principal"))?
    };
    let market = award.purchase.checked_add(award.lp_cash).ok_or(bad("deferred market overflow"))?;
    let worker = award.purchase.checked_sub(award.lp_cash).ok_or(bad("invalid deferred worker leg"))?;
    let changes = [
        (service > 0).then_some(after_service),
        DebitReceipt::remainder_for(1, claim, after_service.0, after_service.1, market).map_err(bad)?,
        DebitReceipt::remainder_for(2, claim, after_service.0, after_service.1, market).map_err(bad)?,
        market_expiry::remainder(worker_forfeiture::LOSS_REMAINDER, original.0, claim, original.1, worker),
    ];
    for (id, _) in changes.into_iter().flatten() {
        if live.is_none_or(|(current, _)| current != id) && lookup(id).is_some() {
            return Err(bad("unexpected deferred change from another disposition"));
        }
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub(super) fn check_locked_source(
        &self,
        genesis: Hash64,
        claim: Hash64,
        locked: &LockedAward,
        award: &AwardReceipt,
        funding: &IssuedFunding,
        lookup: &mut impl FnMut(TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let point = self.last_point().ok_or(bad("missing selected point for locked award"))?;
        if point.daa_score < locked.award_daa {
            return Err(bad("locked award follows its selected point"));
        }
        let entry = lookup(funding.outpoint);
        if point.block == award.block {
            if point.daa_score != locked.award_daa || entry.is_some() {
                return Err(bad("locked award coinbase accepted before its child"));
            }
            return Ok(());
        }
        let entry = entry.ok_or(bad("missing locked award UTXO"))?;
        let (close, slot) = match funding.expiry_close_slot {
            Some(pair) => pair,
            None => {
                // Before the burn cut U stored no slot. Use exactly the
                // same bounded original intake as the eventual release.
                let close = self.qf1_source_close(claim).ok_or(bad("missing locked EXEC close"))?;
                let intake = self.qf1_panel_intake(close, point.block).ok_or(bad("missing locked EXEC intake"))?;
                let slot = paired_fill::unique_settlement_slot(claim, intake)?.ok_or(bad("missing locked Original slot"))?;
                (close, slot)
            }
        };
        let reference = Moe2AwardReference { claim, close, slot, attempt: funding.attempt, reservation: award.reservation };
        if !entry.is_coinbase
            || entry.amount != funding.output_value
            || entry.script_public_key != deferred_source_script(genesis, reference)
        {
            return Err(bad("locked award UTXO differs from original custody"));
        }
        Ok(())
    }

    /// Stream original owners, including pending and never-released awards.
    /// No payment, service right or maturity is derived from the UTXO alone.
    pub fn check_moe3_maturity_utxos(
        &self,
        genesis: Hash64,
        mut lookup: impl FnMut(TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let lock = row(b'L', &[]);
        for prefix in [maturity_receipt::MATURE, worker_forfeiture::RECEIPT] {
            for ((_, key), _) in
                route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
            {
                let id = &key[prefix.len()..];
                if id.len() != 64 || !route.aux.contains_key(&(TABLE, row(b'L', id))) {
                    return Err(bad("maturity or forfeiture has no original custody"));
                }
            }
        }
        for ((_, key), _) in
            route.aux.range((TABLE, lock.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&lock))
        {
            let claim = Hash64::from_bytes(key[lock.len()..].try_into().map_err(|_| bad("invalid locked Claim key"))?);
            self.check_moe3_maturity_utxo(claim, genesis, &mut lookup)?;
        }

        let issued = row(b'U', &[]);
        let minimal = issued_income::issued_prefix();
        for ((_, key), raw) in
            route.aux.range((TABLE, issued.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&issued))
        {
            let id = &key[issued.len()..];
            let claim = Hash64::from_bytes(id.try_into().map_err(|_| bad("invalid funded Claim key"))?);
            let funding: IssuedFunding = borsh::from_slice(raw).map_err(|_| bad("invalid awarded funding"))?;
            if route.aux_row::<Hash64>(TABLE, &funding_owner_key(funding.outpoint)) != Some(claim) {
                return Err(bad("funding outpoint belongs to another award"));
            }
            if route.aux.contains_key(&(TABLE, row(b'L', id))) || route.aux.contains_key(&(TABLE, [minimal.as_slice(), id].concat())) {
                continue;
            }
            if self.qf1_has_deferred_award(claim) {
                return Err(bad("deferred award lost its original custody"));
            }
            // Earlier immediate contracts carry no v2 service or market debits.
            if funding.expiry_close_slot.is_some() {
                let award = self.moe3_award_receipt(claim).ok_or(bad("missing immediate v2 award"))?;
                immediate_custody::ImmediateCustody::open_debits(self, claim, &award, &funding)
                    .map_err(bad)?
                    .check_utxos(genesis, &mut lookup)
                    .map_err(bad)?;
            }
        }
        immediate_custody::check_restored(self, genesis, &mut lookup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::qf1_terminal_court::{DEFERRED_AWARD_CONTRACT, POST_FINAL_SUBJECT};
    use maturity_receipt::{DebitReceipt, MATURE, claim_key, debit_key, restore_tests::fixture};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn point(block: Hash64, daa: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block, daa_score: daa, blue_score: daa, subsidy: 0 }
    }

    #[test]
    fn selected_coinbase_waits_for_child_then_preserves_locked_source_until_maturity() {
        let (mut route, claim, locked, award, funding, maturity) = fixture(true);
        let reference = maturity.reference(claim, &funding, &award);
        let script = deferred_source_script(h(90), reference);
        let entry = UtxoEntry::new(funding.output_value, script.clone(), 13, true);
        let input = funding.outpoint;
        let owner = (TABLE, funding_owner_key(input));
        route.aux.insert(owner.clone(), borsh::to_vec(&claim).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        let check = |state: &PalwChainStateV2, coin: Option<UtxoEntry>| {
            state.check_moe3_maturity_utxos(h(90), |id| if id == input { coin.clone() } else { None })
        };
        state.set_last_point_for_tests(Some(point(award.block, locked.award_daa)));
        check(&state, None).unwrap();
        assert!(check(&state, Some(entry.clone())).is_err());
        state.set_last_point_for_tests(Some(point(h(13), 13)));
        check(&state, Some(entry.clone())).unwrap();
        assert!(check(&state, None).is_err());
        for wrong in [
            UtxoEntry { amount: award.coinbase, ..entry.clone() },
            UtxoEntry { is_coinbase: false, ..entry.clone() },
            UtxoEntry { script_public_key: deferred_source_script(h(91), reference), ..entry.clone() },
        ] {
            assert!(check(&state, Some(wrong)).is_err());
        }
        let mut split = state.clone();
        split.kernel_route.as_mut().unwrap().aux.insert(owner, borsh::to_vec(&h(77)).unwrap());
        assert!(check(&split, Some(entry.clone())).is_err());
        let mut duplicate = state.clone();
        duplicate
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((TABLE, row(b'U', h(77).as_byte_slice())), borsh::to_vec(&funding).unwrap());
        assert!(check(&duplicate, Some(entry.clone())).is_err());
        let after = DebitReceipt::remainder_for(0, claim, input, entry.amount, award.panel).unwrap().unwrap();
        assert!(
            state
                .check_moe3_maturity_utxos(h(90), |id| {
                    if id == input {
                        Some(entry.clone())
                    } else if id == after.0 {
                        Some(UtxoEntry::new(after.1, script.clone(), 13, true))
                    } else {
                        None
                    }
                })
                .is_err()
        );
        check(&state, Some(entry)).unwrap();
    }

    #[test]
    fn legacy_mature_service_retains_original_fees_and_rejects_stale_economic_effects() {
        let (mut route, claim, _, award, funding, maturity) = fixture(false);
        let reference = maturity.reference(claim, &funding, &award);
        let debit = DebitReceipt::new(
            0,
            claim,
            &maturity,
            maturity.matured_at,
            maturity.matured_daa,
            funding.outpoint,
            funding.output_value,
            award.panel,
        )
        .unwrap();
        let current = debit.remainder.unwrap();
        let extra = DebitReceipt::remainder_for(1, claim, current.0, current.1, 90).unwrap().unwrap();
        route.aux.insert((TABLE, funding_owner_key(funding.outpoint)), borsh::to_vec(&claim).unwrap());
        route.aux.insert((TABLE, claim_key(MATURE, claim)), borsh::to_vec(&maturity).unwrap());
        route.aux.insert((TABLE, debit_key(claim, 0)), borsh::to_vec(&debit).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        state.set_last_point_for_tests(Some(point(maturity.matured_at, maturity.matured_daa)));
        let check = |old: bool, stale: bool, daa| {
            state.check_moe3_maturity_utxos(h(90), |id| {
                let amount = if id == current.0 {
                    current.1
                } else if old && id == funding.outpoint {
                    funding.output_value
                } else if stale && id == extra.0 {
                    extra.1
                } else {
                    return None;
                };
                Some(UtxoEntry::new(amount, deferred_source_script(h(90), reference), daa, true))
            })
        };
        check(false, false, maturity.funding_utxo_daa).unwrap();
        assert!(check(true, false, maturity.funding_utxo_daa).is_err());
        assert!(check(false, true, maturity.funding_utxo_daa).is_err());
        assert!(check(false, false, funding.source_daa).is_err());
    }

    #[test]
    fn public_replay_service_rejects_a_balanced_extra_panel_seat_after_restore() {
        let (state, claim, mut locked, award, funding, _, _) =
            worker_forfeiture::tests::restorable_gc2_maturity_version(true);
        locked.check_service_plan(&state, claim, &award, &funding).unwrap();
        let original = locked.service.clone();
        assert_eq!(original.len(), 1);
        locked.service = vec![(original[0].0, 3), (h(888), 2)];
        assert_eq!(locked.service.iter().map(|(_, n)| *n).sum::<u64>(), award.panel);
        assert!(locked.check_service_plan(&state, claim, &award, &funding).is_err());
        locked.service = original;
        locked.check_service_plan(&state, claim, &award, &funding).unwrap();
    }

    #[test]
    fn immediate_v2_before_minimal_keeps_the_actual_change_and_no_alternate_burn() {
        let (mut route, claim, _, mut award, funding, _) = fixture(true);
        route.aux.remove(&(TABLE, row(b'L', claim.as_byte_slice())));
        for prefix in [DEFERRED_AWARD_CONTRACT, POST_FINAL_SUBJECT] {
            route.aux.remove(&(TABLE, claim_key(prefix, claim)));
        }
        award.market_terminal = Some(award.block);
        award.gross_atoms = 700;
        award.lp_atoms = 200;
        award.miner_atoms = 500;
        route.aux.insert((TABLE, row(b'r', claim.as_byte_slice())), borsh::to_vec(&award).unwrap());
        route.aux.insert((TABLE, funding_owner_key(funding.outpoint)), borsh::to_vec(&claim).unwrap());
        let service = market_expiry::ServiceDebit::from_award(claim, &award, &funding).unwrap();
        let filled = market_expiry::ReserveDebit::from_award(service, &award).unwrap().remainder_output().unwrap();
        let market = service.market_input().unwrap();
        let stale = DebitReceipt::remainder_for(2, claim, market.0, market.1, 90).unwrap().unwrap();
        assert_eq!((filled.1, stale.1), (12, 12));
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        state.set_last_point_for_tests(Some(point(h(77), 19)));
        let check = |live: bool, extra: bool| {
            state.check_moe3_maturity_utxos(h(90), |id| {
                ((live && id == filled.0) || (extra && id == stale.0))
                    .then(|| UtxoEntry::new(12, source_script(h(90), service.reference, true), 13, true))
            })
        };
        check(true, false).unwrap();
        assert!(check(true, true).is_err());
        assert!(check(false, false).is_err());
        assert!(check(false, true).is_err());
    }

    #[test]
    fn deferred_plan_checks_each_seat_and_integer_remainder_before_payout() {
        use crate::palw_state_v2::bmr1::qf1::{award_service_key, service_key};
        use crate::palw_tb1::mad2_admission::service::Plan;
        let (mut route, claim, mut locked, award, funding, _) = fixture(true);
        let plan = Plan { parent: h(42), period: 7, payees: vec![h(33), h(34), h(33)] };
        route.aux.insert((TABLE, award_service_key(claim.as_byte_slice())), borsh::to_vec(&(h(32), plan.period)).unwrap());
        route.aux.insert((TABLE, service_key(h(32), plan.period)), borsh::to_vec(&(award.bft_authority, &plan)).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        let check = |lock: &LockedAward| lock.check_service_plan(&state, claim, &award, &funding);
        assert!(check(&locked).is_err());
        locked.bft_service_planned = true;
        locked.service = vec![(h(40), 3), (h(41), 2), (h(33), 2), (h(34), 2), (h(33), 1)];
        check(&locked).unwrap();
        for (a, b) in [(0, 1), (2, 3), (2, 4)] {
            let mut wrong = locked.clone();
            wrong.service.swap(a, b);
            assert!(check(&wrong).is_err());
        }
        locked.service.pop();
        assert!(check(&locked).is_err());
    }
}
