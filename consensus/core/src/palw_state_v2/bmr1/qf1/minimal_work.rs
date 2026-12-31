//! One objectively convicted CCU signer, one original native liability lot.
use super::*;
use crate::palw_minimal_review_v1::{
    ReviewRoleV1,
    court::{IndividualWorkFaultV1, VerifiedIndividualWorkFaultV1, WorkFaultActorV1},
};
pub fn minimal_work_offence_id(f: &IndividualWorkFaultV1) -> Hash64 {
    crate::palw_minimal_review_v1::digest(
        b"MISAKA/PALW/MinimalGC2/individual-CCU-offence/v2",
        &(f.claim, f.actor, f.operator, f.statement, f.allocation, f.responsibility_source, f.liability_lot),
    )
}
pub(in crate::palw_state_v2) fn collect_minimal_work_fault(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    proof: &VerifiedIndividualWorkFaultV1,
    evidence: Hash64,
    filing_daa: u64,
) -> Result<Hash64, PalwStateV2Error> {
    let f = proof.receipt();
    let offence = minimal_work_offence_id(f);
    if b.state.qf1_bmr1_recovery(offence).is_some() {
        return Ok(offence);
    }
    if b.state.consumed_offence(&offence).is_some() {
        return Err(INVALID);
    }
    let work = b.state.minimal_review_candidate_set(f.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let (d, pointer, cap) = match f.actor {
        WorkFaultActorV1::Miner => {
            let c: Contract = read(&b.state, row(MINER, f.claim.as_byte_slice()))?.ok_or(INVALID)?;
            if c.bond != f.responsibility_source
                || c.index != f.liability_lot
                || c.operator != f.operator
                || c.model != work.source.model
            {
                return Err(INVALID);
            }
            (Duty::Qf1Miner, f.claim, c.cap)
        }
        WorkFaultActorV1::G14 | WorkFaultActorV1::GateC => {
            let role = if f.actor == WorkFaultActorV1::G14 { ReviewRoleV1::G14 } else { ReviewRoleV1::GateC };
            let a = b.state.minimal_review_allocation_by_id(f.allocation).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if a.claim != f.claim
                || a.role != role
                || a.responsibility_source != f.responsibility_source
                || a.liability_lot != f.liability_lot
            {
                return Err(INVALID);
            }
            (
                if role == ReviewRoleV1::G14 { Duty::Gc2G14 } else { Duty::Gc2GateC },
                f.allocation,
                work.policy.role_liability_sompi[role.index()],
            )
        }
    };
    let lot = b.state.bmr1_lot(f.responsibility_source, f.liability_lot).ok_or(INVALID)?;
    let source = b.state.bmr1_source(f.responsibility_source).ok_or(INVALID)?;
    if lot.owner != f.operator || lot.model != work.source.model || lot.purpose != d.purpose() || lot.remaining > cap {
        return Err(INVALID);
    }
    let debit = if lot.remaining == 0 {
        0
    } else {
        let backing = b.state.bond(&f.responsibility_source).ok_or(INVALID)?;
        if !lot.held || backing.operator_id != f.operator {
            return Err(INVALID);
        }
        let available = source.collectible(lot, backing.collateral).map_err(|_| INVALID)?;
        let others = b
            .committed_at(&f.responsibility_source, p.daa_score)?
            .saturating_sub(u128::from(lot.remaining))
            .checked_add(b.read().accuser_ledger_v1(&f.responsibility_source, p.daa_score))
            .ok_or(INVALID)?;
        let free = u128::from(backing.collateral).saturating_sub(others);
        available.min(cap).min(u64::try_from(free).map_err(|_| INVALID)?)
    };
    if debit > 0 {
        let (plan, initial) = b
            .state
            .bmr1_court_recovery_from_owner(
                offence,
                evidence,
                f.claim,
                pointer,
                work.source.model,
                f.operator,
                d.purpose(),
                cap,
                &[CourtLot { duty: d, bond: f.responsibility_source, index: f.liability_lot, maximum: debit }],
            )
            .map_err(|_| INVALID)?;
        let (_, next, spent, _) = initial.collect(&plan, source, lot, lot.sequence, debit).map_err(|_| INVALID)?;
        if f.actor == WorkFaultActorV1::Miner
            && let Some(review) = review_hold::scheduled_case(&b.state, work.source.model)
        {
            review_hold::collect_held(b, review, lot, debit)?;
        }
        if b.slash_bond(f.responsibility_source, u128::from(debit))? != debit {
            return Err(INVALID);
        }
        b.write_kernel_row_encoded_v1(TABLE, &source_key(f.responsibility_source), Some(&next))?;
        b.write_kernel_row_encoded_v1(TABLE, &lot_key(f.responsibility_source, f.liability_lot), Some(&spent))?;
        if f.actor == WorkFaultActorV1::Miner {
            change_balance(b, f.responsibility_source, false, debit)?;
        } else {
            super::super::panel_v2::change_balance(b, f.responsibility_source, false, debit)?;
        }
    }
    // Existing Court finder reserve and burn distribution, from actual debit.
    let reward = claim_split(&b.state, f.claim)?.reserve(u128::from(debit)) as u64;
    let receipt = RecoveryReceipt {
        claim: f.claim,
        decision: p.block,
        case: f.fault,
        evidence_case: p.block,
        evidence,
        funding: f.responsibility_source,
        lot: f.liability_lot,
        opening_sequence: lot.sequence,
        cap,
        principal_debit: debit,
        finder_reserve: reward,
        initial_burn: debit - reward,
        filing_daa,
        finder_output: None,
        awarded: 0,
        terminal_burn: 0,
    };
    let original = b.state.gc2_original_source(f.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    b.write_consumed_offence(
        offence,
        Some(PalwConsumedOffenceV1 {
            kind: PalwOffenceKindV1::CourtConviction,
            accused: f.responsibility_source.0,
            amount: cap,
            collected: debit,
            accepted_daa: p.daa_score,
            execution_root: original.work.execution_anchor,
            claim_id: f.claim,
        }),
    )?;
    b.write_kernel_row_encoded_v1(TABLE, &row(COLLECTION, offence.as_byte_slice()), Some(&receipt))?;
    update_totals(b, |s| {
        s.recovered = s.recovered.checked_add(debit.into())?;
        s.finder_reserved = s.finder_reserved.checked_add(reward.into())?;
        s.court_burn = s.court_burn.checked_add((debit - reward).into())?;
        Some(())
    })?;
    if reward > 0 {
        if !b.params.rcore_plus_active_at(p.daa_score) {
            return Err(INVALID);
        }
        let reveal_until = p.daa_score.checked_add(b.params.window_receipt()).ok_or(INVALID)?;
        b.write_reward_pending(
            offence,
            Some(PalwPendingRewardV1 { amount: reward, reveal_until, evidence_id: evidence, best: None }),
        )?;
    }
    Ok(offence)
}

pub(in crate::palw_state_v2) fn check_minimal_work_recovery(
    state: &PalwChainStateV2,
    f: &IndividualWorkFaultV1,
    receipt: &RecoveryReceipt,
) -> Result<(), PalwStateV2Error> {
    let work = state.minimal_review_candidate_set(f.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let cap = match f.actor {
        WorkFaultActorV1::Miner => {
            let c: Contract = read(state, row(MINER, f.claim.as_byte_slice()))?.ok_or(INVALID)?;
            if c.bond != f.responsibility_source || c.index != f.liability_lot || c.operator != f.operator {
                return Err(INVALID);
            }
            c.cap
        }
        WorkFaultActorV1::G14 => work.policy.role_liability_sompi[0],
        WorkFaultActorV1::GateC => work.policy.role_liability_sompi[1],
    };
    let lot = state.bmr1_lot(f.responsibility_source, f.liability_lot).ok_or(INVALID)?;
    if receipt.cap != cap
        || receipt.principal_debit > cap
        || receipt.opening_sequence > lot.sequence
        || lot.owner != f.operator
        || lot.model != work.source.model
        || receipt.principal_debit > 0 && receipt.opening_sequence >= lot.sequence
    {
        return Err(INVALID);
    }
    Ok(())
}
