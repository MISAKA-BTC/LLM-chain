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
        let mirror = params.bond_budget().ok_or(InvalidData)?;
        if !first_exec::observed_roll_matches(book, mirror, stamp.0) {
            return Err(InvalidData.into());
        }
        let current = first_exec::current_pool(book, mirror, stamp.0);
        let permitted = at.model_mining_authorized_at_cut(model, stamp.0, network.and_then(|p| p.palw_current_protocol_cut()));
        let ready = first_exec::current_ready(at, stamp.0)?;
        let mut budget = first_exec::intake_view(book, model, !current, permitted, Some(ready)).ok_or(InvalidData)?;
        budget["stateRoot"] = json!(at.state_root());
        let preparation = accepted.and_then(|(registration, offer)| {
            if successor != Some(registration) {
                return None;
            }
            let evidence = Retained::read(state, registration, offer)?;
            direct_preparation(&evidence, at, network?, model, decision)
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

// Keep only the selected Job, lease and candidate rows. The history
// callback cannot borrow the entire child state across another read.
pub(super) struct Retained {
    pub(super) row: crate::palw_state_v2::fast_jobs::AcceptedJobOfferV1,
    lease: crate::palw_state_v2::fast_cycle::FastCycleLeaseReceipt,
    snapshot: crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1,
}

impl Retained {
    pub(super) fn read(state: &PalwChainStateV2, registration: Hash64, offer: Hash64) -> Option<Self> {
        let row = state.fast_cycle_offer(offer).ok()??;
        if row.id() != offer || row.accepted.block != registration {
            return None;
        }
        let lease = state.fast_cycle_lease(row.offer.lease).ok()??;
        if !state.fast_job_window_at_acceptance(&lease, &row).ok()? {
            return None;
        }
        let snapshot = state.minimal_review_candidate_snapshot(row.offer.review.as_ref()?.candidate_snapshot).ok()??;
        Some(Self { row, lease, snapshot })
    }
}

// The first pass over A yielded its direct successor. After that child's
// successful generation check, reopen only A and match both ends, including
// the post-state root. No nested reader, state clone or search for a later P.
#[allow(clippy::too_many_arguments)]
pub(super) fn recover(
    history: &FirstExecHistoryV1<'_>,
    tip: Hash64,
    network: &Params,
    model: Hash64,
    opening: Opening,
    first: Header,
    evidence: Retained,
    measurement: &mut Value,
) {
    let (_, _, decision, block) = opening;
    let registration = evidence.row.accepted.block;
    let mut visits = 0usize;
    let mut staged = None;
    let read = history(tip, block, &mut |at, successor| {
        visits += 1;
        let point = at.last_point().ok_or(InvalidData)?;
        if visits != 1
            || (point.block, point.daa_score, point.blue_score) != (block, first.0, first.1)
            || at.first_exec_selected_opening(model) != Some(opening)
            || successor != Some(registration)
            || measurement["openingBudget"]["stateRoot"] != at.state_root().to_string()
        {
            return Err(InvalidData.into());
        }
        staged = direct_preparation(&evidence, at, network, model, decision);
        Ok(())
    });
    apply_recovered(measurement, read, visits, staged);
}

fn apply_recovered(measurement: &mut Value, read: io::Result<()>, visits: usize, staged: Option<Value>) {
    let Some(mut point) = staged else { return };
    let j = &measurement["J"];
    if read.is_err()
        || visits != 1
        || j["historyBasis"] != "selectedOpeningSuccessor"
        || j["origin"] != "fastJobOffer"
        || j["block"] != point["registrationBlock"]
        || j["offer"] != point["offer"]
        || j["signedQuoteAnchor"] != point["block"]
        || ["block", "daa", "blueScore"].iter().any(|&k| measurement["A"][k] != point[k])
        || !measurement["P"].is_null()
    {
        return;
    }
    point["historyBasis"] = json!("selectedOpeningSuccessor");
    measurement["P"] = point;
    measurement["preparationReason"] = Value::Null;
}

// A cannot be preceded by another legal preparation for this model.
// Only a real registration on its immediate successor, signed against A,
// establishes this lower bound. A later Job can skip an earlier window.
pub(super) fn direct_preparation(
    evidence: &Retained,
    at: &PalwChainStateV2,
    network: &Params,
    model: Hash64,
    decision: Hash64,
) -> Option<Value> {
    let point = at.last_point()?;
    let row = &evidence.row;
    let registration = row.accepted.block;
    let offer = row.id();
    let body = &row.offer;
    let terms = body.review.as_ref()?;
    let sequence = body.cycle_sequence;
    let lease = at.fast_cycle_lease(body.lease).ok()??;
    let retained = &evidence.lease;
    let ready = at.fast_vss_ready(body.lease, sequence).ok()??;
    let clock = crate::palw_fast_final600::ConsensusTimeMs(row.accepted_clock_ms);
    if row.accepted.blue_score <= point.blue_score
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
    if evidence.snapshot != snapshot {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovered_opening_requires_the_same_child_offer_and_completed_read() {
        let observed = json!({
            "A":{"block":"a","daa":12,"blueScore":40},
            "P":null,"preparationReason":"firstServiceWindowUnconfirmed",
            "J":{"block":"j","signedQuoteAnchor":"a","origin":"fastJobOffer","daa":12,"blueScore":41,
                 "offer":"original","historyBasis":"selectedOpeningSuccessor"}
        });
        let point = json!({"block":"a","daa":12,"blueScore":40,"registrationBlock":"j","offer":"original"});
        let mut out = observed.clone();
        for count in [0, 2] {
            apply_recovered(&mut out, Ok(()), count, Some(point.clone()));
            assert_eq!(out, observed);
        }
        apply_recovered(&mut out, Err(io::ErrorKind::WouldBlock.into()), 1, Some(point.clone()));
        apply_recovered(&mut out, Ok(()), 1, None);
        assert_eq!(out, observed);
        for field in ["block", "blueScore", "registrationBlock", "offer"] {
            let mut wrong = point.clone();
            wrong[field] = json!("replaced");
            apply_recovered(&mut out, Ok(()), 1, Some(wrong));
            assert_eq!(out, observed);
        }
        apply_recovered(&mut out, Ok(()), 1, Some(point));
        assert_eq!(out["P"]["historyBasis"], "selectedOpeningSuccessor");
        assert!(out["preparationReason"].is_null());
        assert_eq!(out["J"], observed["J"]);
    }
}
