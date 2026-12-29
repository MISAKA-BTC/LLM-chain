//! RFC-0012 §3.5. Reopen accepted receipts on this selected branch. Neither
//! a joint Ready, the signed quote anchor, nor a later queue freeze proves
//! this was the first opportunity at which a miner could prepare the Job.
use super::*;
use crate::{
    palw_bond_budget_v1::{
        PalwBudgetOriginV1,
        first_exec::{Schedule, SelectedDebits},
    },
    palw_state_v2::{PalwBlockContextV2, fast_jobs::JobPhaseV1},
    palw_tb1::exec_close_carrier::{ExecCloseCarrier, ObservedExecSlot, PaidPreparation},
};

mod later;
mod opening;

enum Accepted {
    Fast(Hash64, Hash64),
    Ordinary(Box<PaidPreparation>),
}

impl Accepted {
    fn fast(&self) -> Option<(Hash64, Hash64)> {
        match self {
            Self::Fast(block, offer) => Some((*block, *offer)),
            Self::Ordinary(_) => None,
        }
    }
}

type Header = (u64, u64); // DAA, selected Blue score
type Debit<'a> = (Hash64, &'a PalwBudgetClaimRowV1);

fn within_tip(block: Hash64, (daa, blue): Header, tip: &PalwBlockContextV2) -> bool {
    if block == tip.block { (daa, blue) == (tip.daa_score, tip.blue_score) } else { daa <= tip.daa_score && blue < tip.blue_score }
}

fn registration(
    state: &PalwChainStateV2,
    id: Hash64,
    (reservation, claim): Debit<'_>,
    ordinary_decision: Option<Hash64>,
    slot_body: &impl Fn(Hash64, u64, Hash64) -> Option<ObservedExecSlot>,
) -> Option<(Hash64, Option<u64>, Value, Option<PaidPreparation>)> {
    use PalwBudgetOriginV1::{FastExecBound, FastJobOffer, Moe2ExecBound};
    let daa = claim.accepted_daa;
    let (offer, source_anchor, expires_at, bound) = match claim.origin {
        Moe2ExecBound { close, slot, expires_at } => {
            let receipt = state.tb1_exec_close_receipt(close)?;
            let preparation = receipt.preparation_for(close)?;
            let ObservedExecSlot { preparation: prepared, slot: actual, paid } = slot_body(close, slot, reservation)?;
            if prepared != preparation
                || (actual.close, actual.close_daa, actual.slot) != (close, daa, slot)
                || actual.reservation_key() != reservation
                || actual.quote.model != id
                || actual.quote.funding_bond != claim.bond
                || (ordinary_decision.is_some()
                    && (actual.quote.policy != state.bond_budget()?.header.policy_digest
                        || actual.quote.limits.max_reward != claim.reserved.reward_sompi
                        || !actual.matches_budget_origin(claim.origin).ok()?))
                || actual.quote.deadline.checked_add(1) != Some(expires_at)
            {
                return None;
            }
            let window = state
                .tb1_prepared_mining_pair(preparation, state.last_point()?.block)
                .ok()
                .flatten()
                .map(|pair| json!({"closeBlueScore":pair.exec().close_blue_score, "releaseFromDaa":pair.exec().release_from_daa}));
            return Some((
                close,
                None,
                json!({
                    "origin":"execClose","slot":slot,"registration":Hash64::from_bytes(actual.registration),
                    "preparedBlock":preparation,"signedQuoteAnchor":actual.quote.quote_anchor,"serviceWindow":window,
                }),
                paid.filter(|source| {
                    source.closure.commitment(receipt.selected_parent()) == receipt.freeze_id
                        && actual.quote.limits.max_reward == claim.reserved.reward_sompi
                }),
            ));
        }
        FastJobOffer { offer, source_anchor, expires_at } => (offer, source_anchor, expires_at, None),
        FastExecBound { offer, source_anchor, expires_at, close, slot, offer_accepted_daa } if offer_accepted_daa == daa => {
            (offer, source_anchor, expires_at, Some((close, slot)))
        }
        _ => return None,
    };
    let row = state.fast_cycle_offer(offer).ok()??;
    let job = &row.offer.job;
    if row.accepted.daa_score != daa
        || ordinary_decision.is_some_and(|decision| job.accepted_model != decision)
        || (ordinary_decision.is_some()
            && (job.quote.policy != state.bond_budget()?.header.policy_digest
                || job.quote.limits.max_reward != claim.reserved.reward_sompi))
        || job.class_id != id
        || job.quote.model != id
        || job.quote.funding_bond != claim.bond
        || job.quote.deadline.checked_add(1) != Some(expires_at)
        || row.offer.source_anchor != source_anchor
        || job.quote.quote_anchor != source_anchor
    {
        return None;
    }
    // After an EXEC handoff the key belongs to the actual slot. The
    // acceptance point remains that of the signed pre-VSS offer.
    match (&row.phase, bound) {
        (JobPhaseV1::Queued | JobPhaseV1::Unexecuted { .. }, None) if row.reward_reservation == reservation => {}
        (JobPhaseV1::ExecBound { close, slot, reservation: key }, Some((block, index)))
            if (*close, *slot, *key) == (block, index, reservation) =>
        {
            let receipt = state.fast_exec_close(block).ok()??;
            let entry = receipt.close.rows.get(usize::try_from(index).ok()?)?;
            if entry.offer != offer
                || receipt.lease != row.offer.lease
                || !within_tip(row.accepted.block, (daa, row.accepted.blue_score), &receipt.accepted)
                || block == row.accepted.block
            {
                return None;
            }
            let (_, actual) =
                ExecCloseCarrier::open_reserved_context(block, receipt.accepted.daa_score, index, reservation, &entry.context).ok()?;
            if actual.quote != job.quote || (ordinary_decision.is_some() && !actual.matches_budget_origin(claim.origin).ok()?) {
                return None;
            }
        }
        _ => return None,
    }
    let cut = state
        .fast_cycle_lease(row.offer.lease)
        .ok()
        .flatten()
        .and_then(|d| d.lease.intake_cut(&d.profile, row.offer.cycle_sequence).ok());
    Some((
        row.accepted.block,
        Some(row.accepted.blue_score),
        json!({
            "origin":"fastJobOffer","offer":offer,"initialReservation":row.reward_reservation,
            "modelDecisionBlock":job.accepted_model,"signedQuoteAnchor":source_anchor,
            "execCloseBlock":bound.map(|b|b.0),"slot":bound.map(|b|b.1),
            "serviceWindow":{"lease":row.offer.lease,"cycle":row.offer.cycle_sequence,
                "intakeExclusiveMs":cut,"acceptedClockMs":row.accepted_clock_ms},
        }),
        None,
    ))
}

fn same_point(point: &Value, block: Hash64, stamp: Header) -> bool {
    point["block"] == block.to_string() && point["daa"] == stamp.0 && point["blueScore"] == stamp.1
}

fn ordered(opened: Hash64, first: Option<Header>, block: Hash64, daa: u64, blue: Option<u64>, tip: &PalwBlockContextV2) -> bool {
    opened != block
        && daa <= tip.daa_score
        && blue.is_none_or(|score| within_tip(block, (daa, score), tip))
        && first.is_none_or(|(a, rank)| a <= daa && blue.is_none_or(|score| rank < score))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn read(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Hash64,
    debits: Option<SelectedDebits<'_>>,
    header: &impl Fn(Hash64) -> Option<Header>,
    slot_body: &impl Fn(Hash64, u64, Hash64) -> Option<ObservedExecSlot>,
    intake: &Value,
    history: Option<&FirstExecHistoryV1<'_>>,
    network: Option<&crate::config::params::Params>,
    ready_at_opening: impl FnOnce(u64) -> Option<bool>,
) -> Value {
    let mut measurement = observe(state, params, model, debits, header, slot_body, intake, history, network, ready_at_opening);
    if let Some(tip) = state.last_point()
        && matches!(params.first_exec_at(tip.daa_score), Some(Schedule::Genesis(..)))
    {
        measurement["assessment"] = assessment(&measurement, tip, history.is_some());
    }
    measurement
}

// Report only what the selected branch establishes. A measured sequence
// alone does not attest readiness of private resources, approval or payout.
fn assessment(m: &Value, tip: &PalwBlockContextV2, selected: bool) -> Value {
    let opening = &m["openingBudget"];
    let budget = match (opening["miningAuthorized"].as_bool(), opening["jointReady"].as_bool(), opening["budgetReady"].as_bool()) {
        (Some(true), Some(true), Some(true)) if m["additionalBudgetDaa"] == 0 => "availableAtListing",
        (Some(false), _, Some(false)) => "miningAuthorizationUnavailable",
        (Some(true), Some(false), Some(false)) => "jointServiceUnavailable",
        (Some(true), Some(true), Some(false)) => "budgetUnavailableAtListing",
        _ => "unobserved",
    };
    let points = if !selected {
        "requestSingleModelHistory"
    } else if m["A"]["blueScore"].as_u64().is_none() || !opening["stateRoot"].is_string() {
        "openingUnconfirmed"
    } else if m["J"]["blueScore"].as_u64().is_none() {
        "registrationUnconfirmed"
    } else if !m["P"].is_object() {
        "preparationUnconfirmed"
    } else if m["P"]["block"] == m["A"]["block"] {
        "measuredAtListing"
    } else {
        "measuredAfterListing"
    };
    json!({
        "selectedTip":tip.block, "selectedDaa":tip.daa_score, "selectedBlueScore":tip.blue_score,
        "points":points, "openingBudget":budget,
    })
}

#[allow(clippy::too_many_arguments)]
fn observe(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Hash64,
    debits: Option<SelectedDebits<'_>>,
    header: &impl Fn(Hash64) -> Option<Header>,
    slot_body: &impl Fn(Hash64, u64, Hash64) -> Option<ObservedExecSlot>,
    intake: &Value,
    history: Option<&FirstExecHistoryV1<'_>>,
    network: Option<&crate::config::params::Params>,
    ready_at_opening: impl FnOnce(u64) -> Option<bool>,
) -> Value {
    let mut observation = json!({
        "A":null,"P":null,"J":null,"additionalBudgetDaa":null,
        "preparationReason":"firstOpportunityNotRecorded",
        "registrationReason":"openingUnavailable",
    });
    let Some(tip) = state.last_point() else { return observation };
    let Some((position, proposal, decision, opened)) = state.first_exec_selected_opening(model) else { return observation };
    let resolve = |block| if tip.block == block { Some((tip.daa_score, tip.blue_score)) } else { header(block) };
    let first = resolve(opened);
    if first.is_some_and(|point| !within_tip(opened, point, tip)) {
        return observation;
    }
    observation["A"] = json!({
        "block":opened, "marketPosition":position, "proposalBlock":proposal,"decisionBlock":decision,
        "daa":first.map(|p|p.0),"blueScore":first.map(|p|p.1),
    });
    // A later read at the same DAA is not evidence of the balance at A.
    if opened == tip.block && ready_at_opening(tip.daa_score) == Some(true) {
        observation["additionalBudgetDaa"] = json!(0);
    }
    let mut accepted = record_registration(
        state,
        params,
        model,
        debits,
        slot_body,
        intake,
        &mut observation,
        tip,
        opened,
        decision,
        first,
        resolve,
        history.is_some(),
    );
    if let (Some(reader), Some((daa, blue))) = (history, first)
        && matches!(params.first_exec_at(daa), Some(Schedule::Genesis(..)))
    {
        let successor = opening::record(
            state,
            params,
            network,
            reader,
            model,
            (position, proposal, decision, opened),
            (daa, blue),
            tip,
            accepted.as_ref().and_then(Accepted::fast),
            &mut observation,
        );
        // Limit extra work to a single filtered query and the existing
        // history budget. Every retry starts at the newly selected A.
        let Some(child) = successor else { return observation };
        let mut trace = later::Trace {
            tip,
            model,
            opening: (position, proposal, decision, opened),
            history: reader,
            resolve: &resolve,
            remaining: network.map_or(1, |network| {
                network
                    .isolated_gc2_profile_at(daa)
                    .map_or(PALW_USER_STATUS_ROWS_V1, |p| PALW_USER_STATUS_ROWS_V1.min(p.manifest().history.max_parent_reads as usize))
                    .saturating_sub(1)
            }),
        };
        let mut retained = None;
        if child != tip.block
            && intake["status"] == "used"
            && observation["J"].is_null()
            && params
                .bond_budget()
                .is_some_and(|mirror| daa.checked_add(mirror.policy.window_daa).is_some_and(|cutoff| tip.daa_score >= cutoff))
        {
            match recover_first(&mut trace, child, params, (daa, blue), slot_body, &mut observation) {
                Ok((source, evidence)) => {
                    accepted = source;
                    retained = evidence;
                }
                Err(reason) => {
                    observation["registrationReason"] = json!(reason);
                }
            }
        }
        if observation["P"].is_null()
            && let (Some(source), Some(network)) = (accepted, network)
        {
            let evidence = match source {
                Accepted::Fast(registration, offer) => {
                    let Some(row) = retained.or_else(|| opening::Retained::read(state, registration, offer)) else {
                        observation["preparationReason"] = json!("retainedJobSourceUnavailable");
                        return observation;
                    };
                    if row.row.offer.source_anchor == opened {
                        if registration == child && observation["J"]["historyBasis"] == "selectedOpeningSuccessor" {
                            if trace.remaining == 0 {
                                observation["preparationReason"] = json!("firstExecHistoryLimit");
                                return observation;
                            }
                            opening::recover(reader, tip.block, network, model, trace.opening, (daa, blue), row, &mut observation);
                        }
                        return observation;
                    }
                    later::Evidence::Fast(Box::new(row))
                }
                Accepted::Ordinary(slot) => later::Evidence::Ordinary(slot),
            };
            match later::measure(&mut trace, network, &evidence, &observation) {
                Ok(point) => {
                    observation["P"] = point;
                    observation["preparationReason"] = Value::Null;
                }
                Err(reason) => observation["preparationReason"] = json!(reason),
            }
        }
    }
    observation
}

// Recover the earliest transition to USED, never a later surviving debit.
// A missing intermediate state, ambiguous first debit or incomplete order
// ends this pass. Do not advance past that point in search of an easier J.
fn recover_first(
    trace: &mut later::Trace<'_>,
    mut child: Hash64,
    params: &PalwStateParamsV2,
    first: Header,
    slot_body: &impl Fn(Hash64, u64, Hash64) -> Option<ObservedExecSlot>,
    observation: &mut Value,
) -> Result<(Option<Accepted>, Option<opening::Retained>), &'static str> {
    use crate::palw_bond_budget_v1::first_exec;
    use std::io::ErrorKind::InvalidData;
    let (model, opening, resolve) = (trace.model, trace.opening, trace.resolve);
    let mut prior = first;
    let immediate = child;
    while child != trace.tip.block {
        let (result, stamp, next) = trace.visit(child, Some(prior), |at, point, _| {
            let book = at.bond_budget().ok_or(InvalidData)?;
            let intake = first_exec::view(book, model, false).ok_or(InvalidData)?;
            if intake["status"] != "used" {
                return Ok(None);
            }
            let debits = first_exec::selected_debits(book, Some(&model), true);
            let mut row = json!({"J":null});
            let accepted = record_registration(
                at,
                params,
                model,
                debits.get(&model).copied(),
                slot_body,
                &intake,
                &mut row,
                point,
                opening.3,
                opening.2,
                Some(first),
                |id| resolve(id),
                true,
            );
            if row["J"]["block"] != child.to_string()
                || row["J"]["blueScore"] != point.blue_score
                || row["J"]["daa"] != point.daa_score
            {
                return Ok(Some((None, None, None)));
            }
            row["J"]["postStateRoot"] = json!(at.state_root());
            row["J"]["historyBasis"] = json!(if immediate == child { "selectedOpeningSuccessor" } else { "selectedFirstUse" });
            let evidence = accepted
                .as_ref()
                .and_then(Accepted::fast)
                .and_then(|(registration, offer)| opening::Retained::read(at, registration, offer));
            Ok(Some((Some(row["J"].take()), accepted, evidence)))
        })?;
        if let Some((staged, accepted, evidence)) = result {
            // visit checked the result and epoch before releasing these rows.
            if !apply_archived_registration(observation, staged) {
                return Err("firstRegistrationEvidenceUnavailable");
            }
            return Ok((accepted, evidence));
        }
        prior = stamp;
        child = next;
    }
    Err("ordinaryHistoryIncomplete")
}

fn apply_archived_registration(observation: &mut Value, staged: Option<Value>) -> bool {
    if let Some(point) = staged {
        observation["J"] = point;
        observation["registrationReason"] = Value::Null;
        observation["preparationReason"] = json!("firstServiceWindowUnconfirmed");
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn record_registration(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Hash64,
    debits: Option<SelectedDebits<'_>>,
    slot_body: &impl Fn(Hash64, u64, Hash64) -> Option<ObservedExecSlot>,
    intake: &Value,
    observation: &mut Value,
    tip: &PalwBlockContextV2,
    opened: Hash64,
    decision: Hash64,
    first: Option<Header>,
    resolve: impl Fn(Hash64) -> Option<Header>,
    resolve_ties: bool,
) -> Option<Accepted> {
    let debits = debits.unwrap_or_default();
    let debit = debits.dedicated;
    observation["registrationReason"] = json!(match debit {
        None if intake["status"] == "used" => "dedicatedReceiptNotRetainedOrOrdinaryUse",
        None => "noDedicatedRegistration",
        Some(_) => "registrationEvidenceUnavailable",
    });
    let mut confirmed = None;
    let ((key, claim), ordinary) = match debit {
        Some(Some(item)) => (item, false),
        Some(None) => return None,
        None if !debits.has_ordinary() => return None,
        None => {
            observation["registrationReason"] = json!("ordinaryHistoryIncomplete");
            let (Some((opening, _)), Some(book), Some(mirror)) = (first, state.bond_budget(), params.bond_budget()) else {
                return None;
            };
            if !matches!(params.first_exec_at(opening), Some(Schedule::Genesis(..))) {
                return None;
            }
            match debits.ordinary(book, mirror, opening, tip.daa_score) {
                Ok(Some(item)) => (item, true),
                Ok(None) => return None,
                Err("ordinaryFirstUseUnresolved") if resolve_ties => {
                    let evidence =
                        debits.ordinary_ties(book, mirror, model, opening, tip.daa_score, PALW_USER_STATUS_ROWS_V1, |item| {
                            let (block, saved, _, _) = registration(state, model, item, Some(decision), slot_body)?;
                            let (daa, blue) = resolve(block)?;
                            (daa == item.1.accepted_daa
                                && saved.is_none_or(|value| value == blue)
                                && ordered(opened, first, block, daa, Some(blue), tip))
                            .then_some((block, blue))
                        });
                    match evidence {
                        Ok((item, block, blue)) => {
                            confirmed = Some((block, blue));
                            (item, true)
                        }
                        Err(reason) => {
                            observation["registrationReason"] = json!(reason);
                            return None;
                        }
                    }
                }
                Err(reason) => {
                    observation["registrationReason"] = json!(reason);
                    return None;
                }
            }
        }
    };
    if ordinary {
        observation["registrationReason"] = json!("ordinaryRegistrationEvidenceUnavailable");
    }
    let Some((block, retained_blue, mut point, paid)) =
        registration(state, model, (key, claim), ordinary.then_some(decision), slot_body)
    else {
        return None;
    };
    let stamp = resolve(block);
    let daa = claim.accepted_daa;
    let blue = retained_blue.or_else(|| stamp.map(|p| p.1));
    if confirmed.is_some_and(|(id, rank)| id != block || stamp != Some((daa, rank)))
        || (ordinary && blue.is_none())
        || stamp.is_some_and(|p| p.0 != daa || Some(p.1) != blue)
        || !ordered(opened, first, block, daa, blue, tip)
    {
        return None;
    }
    if matches!(params.first_exec_schedule(), Some(Schedule::Genesis(..))) {
        point["budgetSource"] = json!(if ordinary { "ordinary" } else { "dedicated" });
    }
    point["block"] = json!(block);
    point["daa"] = json!(daa);
    point["blueScore"] = json!(blue);
    point["reservation"] = json!(key);
    observation["J"] = point;
    observation["registrationReason"] = Value::Null;
    match claim.origin {
        PalwBudgetOriginV1::FastJobOffer { offer, .. } | PalwBudgetOriginV1::FastExecBound { offer, .. } => {
            Some(Accepted::Fast(block, offer))
        }
        _ => paid.map(|source| Accepted::Ordinary(Box::new(source))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_replacement_withdraws_a_measured_preparation_without_losing_a_proven_registration() {
        let h = Hash64::from_u64_word;
        let tip = PalwBlockContextV2 { block: h(4), daa_score: 9, blue_score: 40, subsidy: 0 };
        let mut m = json!({
           "A":{"block":h(1),"daa":9,"blueScore":10},
           "P":{"block":h(2),"daa":9,"blueScore":20},
           "J":{"block":h(3),"daa":9,"blueScore":30},
           "openingBudget":{"miningAuthorized":true,"jointReady":true,"budgetReady":true,"stateRoot":h(9)},
           "additionalBudgetDaa":0,
        });
        assert_eq!(assessment(&m, &tip, false)["points"], "requestSingleModelHistory");
        assert_eq!(assessment(&m, &tip, true)["points"], "measuredAfterListing");
        assert_eq!(assessment(&m, &tip, true)["openingBudget"], "availableAtListing");
        assert!(same_point(&m["J"], h(3), (9, 30)));
        assert!(!same_point(&m["J"], h(7), (9, 30)));
        assert!(!same_point(&m["J"], h(3), (9, 31)));
        m["P"] = Value::Null;
        let replacement = PalwBlockContextV2 { block: h(6), ..tip };
        let held = assessment(&m, &replacement, true);
        assert_eq!(held["points"], "preparationUnconfirmed");
        assert_eq!(held["selectedTip"], h(6).to_string());
        m["J"] = Value::Null;
        assert_eq!(assessment(&m, &replacement, true)["points"], "registrationUnconfirmed");
        m["openingBudget"] = Value::Null;
        assert_eq!(assessment(&m, &replacement, true)["openingBudget"], "unobserved");
        assert_eq!(assessment(&m, &replacement, true)["points"], "openingUnconfirmed");
    }
    #[test]
    fn expired_ordinary_debit_uses_one_authenticated_child_without_inferring_readiness() {
        let empty = json!({"J":null,"P":null,"registrationReason":"ordinaryHistoryIncomplete"});
        let point = json!({"historyBasis":"selectedOpeningSuccessor","daa":131,"blueScore":170});
        let mut out = empty.clone();
        for count in [0, 2] {
            apply_archived_registration(&mut out, later::confirmed(Ok(()), count, Some(point.clone())).ok());
            assert_eq!(out, empty);
        }
        let stale = later::confirmed(Err(std::io::ErrorKind::WouldBlock.into()), 1, Some(point.clone()));
        apply_archived_registration(&mut out, stale.ok());
        assert_eq!(out, empty);
        apply_archived_registration(&mut out, None);
        assert_eq!(out, empty);
        apply_archived_registration(&mut out, later::confirmed(Ok(()), 1, Some(point.clone())).ok());
        assert_eq!(out["J"], point);
        assert!(out["P"].is_null() && out["registrationReason"].is_null());
    }

    #[test]
    fn first_exec_same_daa_requires_distinct_selected_blocks_in_blue_order() {
        let id = |b| Hash64::from_bytes([b; 64]);
        let tip = PalwBlockContextV2 { block: id(3), daa_score: 42, blue_score: 20, subsidy: 0 };
        let first = Some((42, 18));
        assert!(ordered(id(1), first, id(2), 42, Some(19), &tip));
        assert!(ordered(id(1), first, id(3), 42, Some(20), &tip));
        assert!(!ordered(id(1), first, id(1), 42, Some(19), &tip));
        assert!(!ordered(id(1), first, id(2), 42, Some(18), &tip));
        assert!(!ordered(id(1), first, id(2), 42, Some(20), &tip));
        assert!(!ordered(id(1), first, id(2), 41, Some(19), &tip));
    }
}
