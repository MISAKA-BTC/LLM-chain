//! Recover the opening balance without confusing a later retained balance
//! with an observation at the first selected market opening.
use super::*;
use crate::{config::params::Params, palw_bond_budget_v1::first_exec};
use std::io::{self, ErrorKind::InvalidData};

type Opening = (u64, Hash64, Hash64, Hash64);

#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    network: Option<&Params>,
    history: &FirstExecHistoryV1<'_>,
    model: Hash64,
    opening: Opening,
    stamp: Header,
    tip: &PalwBlockContextV2,
    accepted: Option<(Hash64, Hash64)>,
    measurement: &mut Value,
) -> Option<Hash64> {
    let (_, _, decision, block) = opening;
    let mut staged = None;
    let mut visits = 0usize;
    let mut visit = |at: &PalwChainStateV2, successor: Option<Hash64>| -> io::Result<()> {
        visits += 1;
        let point = at.last_point().ok_or(InvalidData)?;
        if visits != 1
            || (point.block, point.daa_score, point.blue_score) != (block, stamp.0, stamp.1)
            || at.first_exec_selected_opening(model) != Some(opening)
            || (block == tip.block) != successor.is_none()
            || successor == Some(block)
        {
            return Err(InvalidData.into());
        }
        let book = at.bond_budget().ok_or(InvalidData)?;
        let current = first_exec::current_pool(book, params.bond_budget().ok_or(InvalidData)?, stamp.0);
        let permitted = at.model_mining_authorized_at_cut(model, stamp.0, network.and_then(|p| p.palw_current_protocol_cut()));
        let ready = first_exec::current_ready(at, stamp.0)?;
        let mut budget = first_exec::intake_view(book, model, !current, permitted, Some(ready)).ok_or(InvalidData)?;
        budget["stateRoot"] = json!(at.state_root());
        let preparation = accepted.and_then(|(registration, offer)| {
            if successor != Some(registration) {
                return None;
            }
            direct_preparation(state, at, network?, model, decision, registration, offer)
        });
        staged = Some((budget, preparation, successor));
        Ok(())
    };
    let read = if block == tip.block { visit(state, None) } else { history(tip.block, block, &mut visit) };
    // A successful callback precedes the native owner's final epoch check.
    // Even a fully computed result must be discarded if that check failed.
    let (budget, preparation, successor) = match (read, visits, staged) {
        (Ok(()), 1, Some(evidence)) => evidence,
        (Err(error), _, _) if error.kind() != InvalidData => {
            measurement["openingBudgetReason"] = json!("selectedOpeningUnavailable");
            return None;
        }
        _ => {
            measurement["openingBudgetReason"] = json!("inconsistentSelectedOpening");
            return None;
        }
    };
    if budget["budgetReady"] == true {
        measurement["additionalBudgetDaa"] = json!(0);
    }
    let unused = budget["status"] != "used";
    measurement["openingBudget"] = budget;
    if let Some(point) = preparation {
        measurement["P"] = point;
        measurement["preparationReason"] = Value::Null;
    } else if accepted.is_some() {
        measurement["preparationReason"] = json!("firstServiceWindowUnconfirmed");
    }
    successor.filter(|_| unused)
}

// A cannot be preceded by another legal preparation for this model.
// Only a real registration on its immediate successor, signed against A,
// establishes this lower bound. A later Job can skip an earlier window.
fn direct_preparation(
    state: &PalwChainStateV2,
    at: &PalwChainStateV2,
    network: &Params,
    model: Hash64,
    decision: Hash64,
    registration: Hash64,
    offer: Hash64,
) -> Option<Value> {
    let point = at.last_point()?;
    let row = state.fast_cycle_offer(offer).ok()??;
    let body = &row.offer;
    let terms = body.review.as_ref()?;
    let sequence = body.cycle_sequence;
    let lease = at.fast_cycle_lease(body.lease).ok()??;
    let retained = state.fast_cycle_lease(body.lease).ok()??;
    let ready = at.fast_vss_ready(body.lease, sequence).ok()??;
    let clock = crate::palw_fast_final600::ConsensusTimeMs(row.accepted_clock_ms);
    if row.id() != offer
        || row.accepted.block != registration
        || row.accepted.blue_score <= point.blue_score
        || row.accepted.daa_score < point.daa_score
        || body.version != 2
        || body.source_anchor != point.block
        || terms.snapshot_parent != point.block
        || body.job.accepted_model != decision
        || body.job.class_id != model
        || body.job.quote.quote_anchor != point.block
        || body.job.quote.limits.max_reward != row.reserved_reward_sompi
        || !lease.lease.resident()
        || lease.id() != body.lease
        || lease.released_seats != 0
        || retained.lease != lease.lease
        || retained.profile != lease.profile
        || !network.admits_new_cycle_version(lease.lease.version, row.accepted.daa_score)
        || at.fast_job_shared_capacity_hold(network, row.accepted.daa_score).ok()?.is_some()
        || !lease.review_window_possible(body, row.accepted.daa_score).ok()?
        || !at.fast_job_window(&lease, sequence, clock, row.accepted.blue_score, row.accepted.daa_score).ok()?
        || !state.fast_job_window_at_acceptance(&retained, &row).ok()?
        || !(body.job.earliest_open_daa..=body.job.latest_open_daa).contains(&ready.accepted.daa_score)
        || at.fast_cycle_queue(body.lease, sequence).ok()?.is_some()
        || !at
            .fast_cycle_profile_occupancy(&lease.profile, sequence, usize::try_from(lease.profile.max_jobs_per_cycle).ok()?)
            .ok()?
            .is_empty()
        || !at.fast_cycle_collected_offers(body.lease, sequence).ok()?.is_empty()
        || at.fast_cycle_offer(offer).ok()?.is_some()
    {
        return None;
    }
    body.validate(&lease.profile).ok()?;
    let snapshot = crate::palw_state_v2::minimal_review::verify_candidate_snapshot(network, at, body).ok()?;
    if state.minimal_review_candidate_snapshot(terms.candidate_snapshot).ok()?? != snapshot {
        return None;
    }
    let cut = lease.lease.intake_cut(&lease.profile, sequence).ok()?;
    Some(json!({
        "block":point.block,"daa":point.daa_score,"blueScore":point.blue_score,
        "basis":"selectedOpeningParent","registrationBlock":registration,"offer":offer,
        "lease":body.lease,"cycle":sequence,"intakeExclusiveMs":cut,
        "acceptedClockMs":row.accepted_clock_ms,"candidateSnapshot":terms.candidate_snapshot,
    }))
}
