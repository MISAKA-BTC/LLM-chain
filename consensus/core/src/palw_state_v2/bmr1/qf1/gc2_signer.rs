//! Individually signed P2 false-positive positions share the original Court filing.
use super::*;
pub(in crate::palw_state_v2) fn filing_for_gc2(
    s: &PalwChainStateV2,
    claim: Hash64,
) -> Result<(Hash64, Hash64, u64), PalwStateV2Error> {
    filing_from_route(s.kernel_route.as_ref().ok_or(INVALID)?, claim).map_err(|_| INVALID)
}
pub(in crate::palw_state_v2) fn filing_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
) -> std::io::Result<(Hash64, Hash64, u64)> {
    let raw = route.aux.get(&(TABLE, row(FILING, claim.as_byte_slice()))).ok_or(std::io::ErrorKind::InvalidData)?;
    borsh::from_slice(raw)
}
pub(in crate::palw_state_v2) fn recovery_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    offence: Hash64,
) -> std::io::Result<Option<RecoveryReceipt>> {
    route.aux.get(&(TABLE, row(COLLECTION, offence.as_byte_slice()))).map(|r| borsh::from_slice(r)).transpose()
}
pub(in crate::palw_state_v2) fn filing_debits(
    s: &PalwChainStateV2,
    claim: Hash64,
    evidence: Hash64,
) -> Result<u128, PalwStateV2Error> {
    filing_debits_from_route(s.kernel_route.as_ref().ok_or(INVALID)?, claim, evidence).map_err(|_| INVALID)
}
pub(in crate::palw_state_v2) fn filing_debits_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    evidence: Hash64,
) -> std::io::Result<u128> {
    let mut sum = 0u128;
    for role in [MINER, PANEL] {
        let Some(raw) = route.aux.get(&(TABLE, row(role, claim.as_byte_slice()))) else {
            continue;
        };
        let contract: Contract = borsh::from_slice(raw)?;
        if let Some(receipt) = recovery_from_route(route, offence_id(claim, role, contract))? {
            if receipt.claim != claim || receipt.evidence != evidence {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            sum = sum.checked_add(u128::from(receipt.principal_debit)).ok_or(std::io::ErrorKind::InvalidData)?;
        }
    }
    Ok(sum)
}
#[allow(clippy::too_many_arguments)]
pub(in crate::palw_state_v2) fn collect_position(
    b: &mut TransitionBuilder<'_>,
    p: PalwBlockContextV2,
    claim: Hash64,
    case: Hash64,
    filing: (Hash64, Hash64, u64),
    offence: Hash64,
    reservation: Hash64,
    funding: PalwBondKeyV2,
    index: u64,
    model: Hash64,
    operator: Hash64,
    cap: u64,
    execution: Hash64,
    cumulative: &mut u128,
) -> Result<(), PalwStateV2Error> {
    let (evidence, evidence_case, filing_daa) = filing;
    if let Some(done) = b.state.qf1_bmr1_recovery(offence) {
        if done.claim != claim
            || done.funding != funding
            || done.lot != index
            || done.evidence != evidence
            || done.evidence_case != evidence_case
            || done.cap != cap
            || b.state.consumed_offence(&offence).is_none()
        {
            return Err(INVALID);
        }
        *cumulative = cumulative.checked_add(u128::from(done.principal_debit)).ok_or(INVALID)?;
        return Ok(());
    }
    let d = Duty::Gc2GateC;
    let lot = b.state.bmr1_lot_checked_v1(funding, index)?.ok_or(INVALID)?;
    let source = b.state.bmr1_source_checked_v1(funding)?.ok_or(INVALID)?;
    let backing = b.state.bond(&funding).ok_or(INVALID)?;
    if lot.owner != operator
        || lot.funding != funding
        || lot.model != model
        || lot.purpose != d.purpose()
        || !lot.held
        || lot.remaining != cap
        || backing.operator_id != operator
        || b.state.consumed_offence(&offence).is_some()
        || !super::super::duty_pointer_present(&b.state, d, reservation, funding)
    {
        return Err(INVALID);
    }
    let others = b
        .committed_at(&funding, p.daa_score)?
        .saturating_sub(u128::from(lot.remaining))
        .checked_add(b.read().accuser_ledger_v1(&funding, p.daa_score))
        .ok_or(INVALID)?;
    let free = u128::from(backing.collateral).saturating_sub(others);
    let debit =
        source.collectible(lot, backing.collateral).map_err(|_| INVALID)?.min(cap).min(u64::try_from(free).map_err(|_| INVALID)?);
    if debit > 0 {
        let (plan, initial) = b
            .state
            .bmr1_court_recovery_from_owner(
                offence,
                evidence,
                claim,
                reservation,
                model,
                operator,
                Purpose::GateC,
                cap,
                &[CourtLot { duty: d, bond: funding, index, maximum: debit }],
            )
            .map_err(|_| INVALID)?;
        let (_, s, l, _) = initial.collect(&plan, source, lot, lot.sequence, debit).map_err(|_| INVALID)?;
        if b.slash_bond(funding, u128::from(debit))? != debit {
            return Err(INVALID);
        }
        b.write_kernel_row_encoded_v1(TABLE, &source_key(funding), Some(&s))?;
        b.write_kernel_row_encoded_v1(TABLE, &lot_key(funding, index), Some(&l))?;
        super::super::panel_v2::change_balance(b, funding, false, debit)?;
    }
    let previous = *cumulative;
    *cumulative = previous.checked_add(u128::from(debit)).ok_or(INVALID)?;
    let split = super::claim_split(&b.state, claim)?;
    let reward = u64::try_from(split.individual_share(previous, debit)).map_err(|_| INVALID)?;
    let burn = debit.checked_sub(reward).ok_or(INVALID)?;
    b.write_consumed_offence(
        offence,
        Some(PalwConsumedOffenceV1 {
            kind: PalwOffenceKindV1::PanelFalseValidV2,
            accused: funding.0,
            amount: cap,
            collected: debit,
            accepted_daa: p.daa_score,
            execution_root: execution,
            claim_id: claim,
        }),
    )?;
    let r = RecoveryReceipt {
        claim,
        decision: p.block,
        case,
        evidence_case,
        evidence,
        funding,
        lot: index,
        opening_sequence: lot.sequence,
        cap,
        principal_debit: debit,
        finder_reserve: reward,
        initial_burn: burn,
        filing_daa,
        finder_output: None,
        awarded: 0,
        terminal_burn: 0,
    };
    b.write_kernel_row_encoded_v1(TABLE, &row(COLLECTION, offence.as_byte_slice()), Some(&r))?;
    update_totals(b, |s| {
        s.recovered = s.recovered.checked_add(debit.into())?;
        s.finder_reserved = s.finder_reserved.checked_add(reward.into())?;
        s.court_burn = s.court_burn.checked_add(burn.into())?;
        Some(())
    })?;
    if reward > 0 {
        if !b.params.rcore_plus_active_at(p.daa_score) {
            return Err(INVALID);
        }
        if let Some((committed_daa, commitment, reporter, payload)) =
            read::<(u64, Hash64, PalwBondKeyV2, Hash64)>(&b.state, row(PRIORITY, offence.as_byte_slice()))?
            && b.state.bond(&reporter).is_some_and(|r| r.payout_payload == payload)
            && independent(&b.state, offence, claim, reporter)?
        {
            return pay_finder(b, p.daa_score, offence, PalwRewardWinnerV1 { committed_daa, commitment, reporter, payload }, reward);
        }
        let reveal_until = p.daa_score.checked_add(b.params.window_receipt()).ok_or(INVALID)?;
        b.write_reward_pending(
            offence,
            Some(PalwPendingRewardV1 { amount: reward, reveal_until, evidence_id: evidence, best: None }),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    #[test]
    fn gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay() {
        let h = Hash64::from_u64_word;
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(3), 4, 1000, 100, 1000, 0).unwrap().with_rcore_plus_mirrors(
            Some(0),
            100,
            Vec::new(),
        );
        let extras = PalwTransitionExtrasV1::default();
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let model = h(4);
        let who = h(5);
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(6), 1));
        b.write_bond(
            bond,
            Some(PalwBondStateV2 {
                pubkey: vec![],
                operator_id: who,
                collateral: 100_000,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 0,
                payout_payload: h(7),
                capable_classes: [model].into_iter().collect(),
            }),
        )
        .unwrap();
        let assigned = [(h(10), 101u64), (h(11), 102), (h(12), 101)];
        for &(reservation, cap) in &assigned {
            move_hold(&mut b, model, bond, Purpose::GateC, Duty::Gc2GateC.key(reservation, bond), cap, true).unwrap();
            super::super::super::panel_v2::change_balance(&mut b, bond, true, cap).unwrap();
        }
        let claim = h(13);
        let decision = h(14);
        let point = PalwBlockContextV2 { block: decision, daa_score: 19, blue_score: 19, subsidy: 0 };
        let filing = (h(15), decision, 17);
        let offences = [h(16), h(17)];
        let unsigned = b.state.bmr1_lot(bond, 3).unwrap();
        for _pass in 0..2 {
            let mut cumulative = 0;
            for (i, offence) in offences.into_iter().enumerate() {
                collect_position(
                    &mut b,
                    point,
                    claim,
                    decision,
                    filing,
                    offence,
                    assigned[i].0,
                    bond,
                    1 + i as u64,
                    model,
                    who,
                    assigned[i].1,
                    h(18),
                    &mut cumulative,
                )
                .unwrap();
            }
            assert_eq!(cumulative, 203);
            let totals = b.state.bmr1_supply_totals().unwrap();
            assert_eq!((totals.recovered, totals.finder_reserved, totals.court_burn), (203, 99, 104));
            assert_eq!(super::super::super::panel_v2::balance(&b.state, bond).unwrap(), 101);
            assert_eq!(b.state.bmr1_lot(bond, 3).unwrap(), unsigned);
        }
        assert_eq!(b.state.qf1_bmr1_recovery(offences[0]).unwrap().finder_reserve, 49);
        assert_eq!(b.state.qf1_bmr1_recovery(offences[1]).unwrap().finder_reserve, 50);
        accounting::audit(&b.state, None).unwrap();
        // Neither totals nor the two convictions change when the second
        // receipt points at an already consumed lot or an unsigned one.
        let mut invalid = b.state.clone();
        let mut receipt = invalid.qf1_bmr1_recovery(offences[1]).unwrap();
        for lot in [1, 3] {
            receipt.lot = lot;
            let key = (TABLE, row(COLLECTION, offences[1].as_byte_slice()));
            invalid.kernel_route.as_mut().unwrap().aux.insert(key, borsh::to_vec(&receipt).unwrap());
            assert!(accounting::audit(&invalid, None).is_err());
        }
        let old = parent.bond(&bond).cloned();
        let delta = PalwStateDeltaV2 { point, entries: b.entries };
        let applied = apply_delta_v2(&parent, &delta, &params).unwrap();
        assert_eq!(applied.bond(&bond).unwrap().slashed, 203);
        let restored = revert_delta_v2(&applied, &delta, &params).unwrap();
        assert_eq!(restored.bond(&bond).cloned(), old);
        assert_eq!(restored.kernel_route, parent.kernel_route);
    }
}
