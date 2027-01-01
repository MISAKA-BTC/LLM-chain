//! Native snapshot and undo/redo invariants for the finite collected job queue.
use super::*;
mod atomic;

fn check_offer(state: &PalwChainStateV2, id: Hash64) -> Result<(), PalwStateV2Error> {
    let row = state.fast_cycle_offer(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let offer = &row.offer;
    let lease = state.fast_cycle_lease(offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
    offer.validate(&lease.profile).map_err(|_| INVALID)?;
    if !lease.review_window_possible(offer, row.accepted.daa_score).map_err(|_| INVALID)? { return Err(INVALID); }
    if lease.profile.economics.is_some() {
        // Restore authenticates the original snapshot and BFT generation. It
        // must never reprice a retained trial using today's target/model.
        state.verify_retained_fast_job_economics(&offer.job, offer.source_anchor, row.accepted, &lease.profile)
            .map_err(|_| INVALID)?;
    }
    let at = state.last_point().ok_or(INVALID)?;
    if let Some(terms) = &offer.review {
        let snapshot = state.minimal_review_candidate_snapshot(terms.candidate_snapshot)
            .map_err(|_| INVALID)?.ok_or(INVALID)?;
        if let Some(super::super::gc2_protocol_profile::MinimalContract::Public(v)) = state.gc2_minimal_contract().map_err(|_| INVALID)?
            && row.accepted.daa_score >= v.activation_daa
            && (snapshot.parent.daa_score < v.activation_daa || snapshot.parent.blue_score <= v.adoption_anchor.blue_score)
        { return Err(INVALID); }
        if snapshot.network != offer.network || snapshot.profile != offer.profile || snapshot.lease != offer.lease
            || !super::super::minimal_review::point_at_or_before(row.accepted, *at)
            || snapshot.parent.block != offer.source_anchor || snapshot.parent.block != terms.snapshot_parent
            // The first v2 Job must already bind its delegated owner on
            // restore, even when no later snapshot or review references it.
            || !super::super::minimal_operator::original_owner(
                &snapshot.miner_owner_key, &offer.job.owner, snapshot.parent, row.accepted,
            )
            || snapshot.job_scope != offer.job.id() || snapshot.model != offer.job.class_id
            || snapshot.execution_contract != offer.job.gc2.rule || snapshot.miner_bond != terms.miner_bond
            || snapshot.policy.id() != terms.policy
            || snapshot.original_deadline_ms != terms.original_deadline_ms
            || snapshot.original_deadline_daa != terms.original_deadline_daa {
            return Err(INVALID);
        }
    }
    let now = lease.elapsed_clock(state.selected_rate_clock_ms().map_err(|_| INVALID)?.ok_or(INVALID)?).map_err(|_| INVALID)?;
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let start = lease.profile.cycle_start(offer.cycle_sequence).map_err(|_| INVALID)?;
    let get_id = |k: Vec<u8>| route.aux.get(&(TABLE, k)).map(|raw| borsh::from_slice::<Hash64>(raw)).transpose().map_err(|_| INVALID);
    let global = collection::global_ids(state, &lease.profile, offer.cycle_sequence).map_err(|_| INVALID)?;
    let queue = state.fast_cycle_queue(offer.lease, offer.cycle_sequence).map_err(|_| INVALID)?;
    if at.daa_score < row.accepted.daa_score
        || at.blue_score < row.accepted.blue_score
        || now.0 < row.accepted_clock_ms
        || !state.retained_job_window(&lease, &row).map_err(|_| INVALID)?
        || (lease.lease.independent() && (offer.version != 2 || global.len() != 1
            || state.fast_vss_ready(offer.lease, offer.cycle_sequence).map_err(|_| INVALID)?.is_none_or(|ready|
                !(offer.job.earliest_open_daa..=offer.job.latest_open_daa).contains(&ready.accepted.daa_score)
                    || (lease.lease.resident()
                        && ready.accepted.block == row.accepted.block))
            || get_id(key(ASSIGNED,offer.job.id()))? != Some(id)))
        || !lease.lease.admits_sequence(offer.cycle_sequence)
        || get_id(collection::global_offer_key(offer.profile, offer.cycle_sequence, id))? != Some(id)
        || get_id(collection::collect_key(offer.lease, offer.cycle_sequence, id))? != Some(id)
        || get_id(key(FUNDING, row.reward_reservation))? != Some(id)
        || get_id(key(PUBLIC_CONTRACT, id))? != accepted_offer_contract(state, &row).map_err(|_| INVALID)?
        || !global.contains(&id)
        || queue.as_ref().is_some_and(|q| q.inner_offer_ids.binary_search(&id).is_err())
    {
        return Err(INVALID);
    }
    let mut jobs = BTreeSet::new();
    for other in global {
        let accepted = state.fast_cycle_offer(other).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if accepted.offer.profile != offer.profile
            || accepted.offer.cycle_sequence != offer.cycle_sequence
            || !jobs.insert(accepted.offer.job.id())
        {
            return Err(INVALID);
        }
    }
    let fee_pending = row.original_fee_paid.is_none() && !row.original_fee_released;
    super::super::minimal_review_fee::ownership::check_original(state, &row).map_err(|_| INVALID)?;
    if get_id(key(ACTIVE, id))? != (matches!(row.phase, JobPhaseV1::Queued) || fee_pending).then_some(offer.lease)
        || row.original_fee_released && now.0 <= start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or(INVALID)?
    {
        return Err(INVALID);
    }
    let budget = state.bond_budget().ok_or(INVALID)?;
    let expires = offer.job.quote.deadline.checked_add(1).ok_or(INVALID)?;
    match row.phase {
        JobPhaseV1::Queued => {
            let held = budget.claim_row(&row.reward_reservation).ok_or(INVALID)?;
            if held.origin != (PalwBudgetOriginV1::FastJobOffer { expires_at: expires, offer: id, source_anchor: offer.source_anchor })
                || !held.open
                || !held.live
                || held.consumed != crate::palw_bond_budget_v1::PalwBudgetVectorV1::ZERO
                || held.reserved.reward_sompi != row.reserved_reward_sompi
                || held.bond != offer.job.quote.funding_bond
                || held.model.is_none_or(|(m, _)| m != offer.job.class_id)
                || now.0 > start.checked_add(EXEC_RELEASE_END_MS).ok_or(INVALID)?
            {
                return Err(INVALID);
            }
        }
        JobPhaseV1::ExecBound { close, slot, reservation } => {
            let queue = queue.as_ref().ok_or(INVALID)?;
            let expected = u64::try_from(queue.inner_offer_ids.binary_search(&id).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
            if close == Hash64::default()
                || reservation == Hash64::default()
                || slot != expected
                || (offer.version == 2 && !execution::has_bound_close(route, offer.lease, offer.cycle_sequence, close))
                || budget.claim_row(&row.reward_reservation).is_some()
            {
                return Err(INVALID);
            }
            if let Some(held) = budget.claim_row(&reservation)
                && (held.origin != (PalwBudgetOriginV1::FastExecBound { expires_at: expires, close, slot,
                        offer: id, offer_accepted_daa: row.accepted.daa_score, source_anchor: offer.source_anchor })
                    || held.accepted_daa != row.accepted.daa_score
                    || held.bond != offer.job.quote.funding_bond
                    || held.model.is_none_or(|(m, _)| m != offer.job.class_id))
            {
                return Err(INVALID);
            }
        }
        JobPhaseV1::Unexecuted { block, clock_ms } => {
            if block == Hash64::default()
                || clock_ms > now.0
                || clock_ms <= start.checked_add(EXEC_RELEASE_END_MS).ok_or(INVALID)?
                || row.original_fee_paid.is_some()
                || budget.claim_row(&row.reward_reservation).is_some_and(|r| r.open || r.live || r.reserved.reward_sompi != 0)
            {
                return Err(INVALID);
            }
        }
    }
    funding::validate_offer_payment(state, &row).map_err(|_| INVALID)?;
    Ok(())
}

fn check_queue(state: &PalwChainStateV2, key_bytes: &[u8], raw: &[u8]) -> Result<(), PalwStateV2Error> {
    let q: FrozenCycleQueueV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
    let at = state.last_point().ok_or(INVALID)?;
    if key_bytes != queue_key(q.lease, q.cycle_sequence)
        || q.version != 2
        || q.accepted_blue > at.blue_score
        || q.accepted_daa > at.daa_score
    {
        return Err(INVALID);
    }
    collection::validate_queue(state, &q).map_err(|_| INVALID)
}

pub(in crate::palw_state_v2) fn validate_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    execution::validate_state(state).map_err(|_| INVALID)?;
    state.check_minimal_reward_expiries_v1()?;
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if k.starts_with(QUEUE) {
            check_queue(state, k, raw)?;
            continue;
        }
        let id = if let Some(suffix) = k.strip_prefix(OFFER) {
            Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?)
        } else if let Some(suffix) = k.strip_prefix(ACTIVE).or_else(|| k.strip_prefix(PUBLIC_CONTRACT)) {
            Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?)
        } else if k.starts_with(ASSIGNED) || k.starts_with(GLOBAL) || k.starts_with(COLLECT) || k.starts_with(FUNDING) || k.starts_with(FEE_LOCK) {
            let id: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_cycle_offer(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            let expected = if k.starts_with(ASSIGNED) {
                if !state.fast_cycle_lease(row.offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?.lease.independent() { return Err(INVALID); }
                key(ASSIGNED,row.offer.job.id())
            } else if k.starts_with(GLOBAL) {
                collection::global_offer_key(row.offer.profile, row.offer.cycle_sequence, id)
            } else if k.starts_with(COLLECT) {
                collection::collect_key(row.offer.lease, row.offer.cycle_sequence, id)
            } else if k.starts_with(FUNDING) {
                key(FUNDING, row.reward_reservation)
            } else {
                fee_key(row.offer.original_fee.input)
            };
            if *k != expected {
                return Err(INVALID);
            }
            id
        } else if funding::owns_key(k) || execution::owns_key(k) {
            continue;
        } else {
            return Err(INVALID);
        };
        check_offer(state, id)?;
    }
    funding::validate_state(state).map_err(|_| INVALID)?;
    Ok(())
}

fn transition(prior: &AcceptedJobOfferV1, next: &AcceptedJobOfferV1, point: PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let mut immutable = prior.clone();
    immutable.phase = next.phase.clone();
    immutable.original_fee_paid = next.original_fee_paid;
    immutable.original_fee_released = next.original_fee_released;
    if immutable != *next
        || prior == next
        || prior.original_fee_paid.is_some() && prior.original_fee_paid != next.original_fee_paid
        || prior.original_fee_released && !next.original_fee_released
    {
        return Err(INVALID);
    }
    match (&prior.phase, &next.phase) {
        (JobPhaseV1::Queued, JobPhaseV1::ExecBound { close, .. }) if *close == point.block => {}
        (JobPhaseV1::Queued, JobPhaseV1::Unexecuted { block, .. }) if *block == point.block => {}
        (a, b) if a == b => {}
        _ => return Err(INVALID),
    }
    if next.original_fee_paid.is_some() && !matches!(next.phase, JobPhaseV1::ExecBound { .. }) {
        return Err(INVALID);
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_delta(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    revert: bool,
) -> Result<(), PalwStateV2Error> {
    funding::check_delta(state, delta, revert)?;
    let mut atomic = atomic::JobChanges::default();
    let mut touched = BTreeSet::new();
    let mut touched_queue = false;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if !k.starts_with(PREFIX) {
            continue;
        }
        if let Some(suffix) = k.strip_prefix(OFFER) {
            let id = Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?);
            let next: AcceptedJobOfferV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            next.validate().map_err(|_| INVALID)?;
            if next.id() != id {
                return Err(INVALID);
            }
            let prior = old.as_deref().map(borsh::from_slice::<AcceptedJobOfferV1>).transpose().map_err(|_| INVALID)?;
            if let Some(prior) = prior.as_ref() {
                transition(prior, &next, delta.point)?;
            } else if next.accepted != delta.point
                || next.phase != JobPhaseV1::Queued
                || next.original_fee_paid.is_some()
                || next.original_fee_released
            {
                return Err(INVALID);
            }
            // Only a forward insertion has the selected pre-state. Undo and
            // subsequent updates retain the original authority at acceptance.
            if prior.is_none() && !revert {
                let duty = state.fast_cycle_lease(next.offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
                if !state.fast_job_authority_active(&duty.lease).map_err(|_| INVALID)? {
                    return Err(INVALID);
                }
            }
            atomic.offer(id, prior.as_ref(), &next)?;
            touched.insert(id);
        } else if let Some(suffix) = k.strip_prefix(PUBLIC_CONTRACT) {
            let id = Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?);
            let contract: Hash64 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let offer_key = key(OFFER, id);
            let row = delta.entries.iter().find_map(|entry| match entry {
                PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(raw) }
                    if *key == offer_key => Some(raw),
                _ => None,
            }).ok_or(INVALID)?;
            let row: AcceptedJobOfferV1 = borsh::from_slice(row).map_err(|_| INVALID)?;
            if old.is_some() || row.id() != id || row.accepted != delta.point
                || accepted_offer_contract(state, &row).map_err(|_| INVALID)? != Some(contract) { return Err(INVALID); }
            touched.insert(id);
        } else if k.starts_with(QUEUE) {
            if old.is_some() {
                return Err(INVALID);
            }
            let q: FrozenCycleQueueV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if *k != queue_key(q.lease, q.cycle_sequence)
                || q.version != 2
                || q.accepted_block != delta.point.block
                || q.accepted_blue != delta.point.blue_score
                || q.accepted_daa != delta.point.daa_score
            {
                return Err(INVALID);
            }
            if !revert && state.last_point().is_none_or(|p| p.block != q.source_anchor) {
                return Err(INVALID);
            }
            touched_queue = true;
        } else if k.starts_with(ASSIGNED) || k.starts_with(GLOBAL) || k.starts_with(COLLECT) || k.starts_with(FUNDING) {
            if old.is_some() {
                return Err(INVALID);
            }
            let id: Hash64 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let offer_key = key(OFFER, id);
            let raw = delta
                .entries
                .iter()
                .find_map(|entry| match entry {
                    PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: actual, old: None, new: Some(raw) }
                        if *actual == offer_key =>
                    {
                        Some(raw)
                    }
                    _ => None,
                })
                .ok_or(INVALID)?;
            let row: AcceptedJobOfferV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let expected = if k.starts_with(ASSIGNED) {
                if !state.fast_cycle_lease(row.offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?.lease.independent() { return Err(INVALID); }
                key(ASSIGNED,row.offer.job.id())
            } else if k.starts_with(GLOBAL) {
                collection::global_offer_key(row.offer.profile, row.offer.cycle_sequence, id)
            } else if k.starts_with(COLLECT) {
                collection::collect_key(row.offer.lease, row.offer.cycle_sequence, id)
            } else {
                key(FUNDING, row.reward_reservation)
            };
            if row.id() != id || row.accepted != delta.point || *k != expected {
                return Err(INVALID);
            }
            touched.insert(id);
        } else if k.starts_with(FEE_LOCK) || k.starts_with(ACTIVE) {
            atomic.index(k, old.as_deref(), new.as_deref())?;
            let id = if let Some(suffix) = k.strip_prefix(ACTIVE) {
                Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?)
            } else {
                borsh::from_slice(new.as_ref().or(old.as_ref()).ok_or(INVALID)?).map_err(|_| INVALID)?
            };
            touched.insert(id);
        } else if !funding::owns_key(k) && !execution::owns_key(k) {
            return Err(INVALID);
        }
    }
    atomic.finish(state, delta, revert)?;
    if (!touched.is_empty() || touched_queue) && revert && state.last_point().map(|p| p.block) != Some(delta.point.block) {
        return Err(INVALID);
    }
    for id in touched {
        if state.fast_cycle_offer(id).map_err(|_| INVALID)?.is_some() {
            check_offer(state, id)?;
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if delta.entries.iter().any(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow {table: TABLE,key,..} if execution::owns_key(key))) {
        execution::validate_state(state).map_err(|_|INVALID)?;
    }
    let mut touched = BTreeSet::new();
    for entry in &delta.entries {
        if let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry {
            if let Some(suffix) = k.strip_prefix(OFFER) {
                touched.insert(Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?));
            } else if let Some(suffix) = k.strip_prefix(ACTIVE).or_else(|| k.strip_prefix(PUBLIC_CONTRACT)) {
                touched.insert(Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?));
            } else if k.starts_with(ASSIGNED) || k.starts_with(GLOBAL) || k.starts_with(COLLECT) || k.starts_with(FUNDING) || k.starts_with(FEE_LOCK) {
                touched.insert(borsh::from_slice(new.as_ref().or(old.as_ref()).ok_or(INVALID)?).map_err(|_| INVALID)?);
            } else if k.starts_with(QUEUE)
                && let Some(raw) = state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k.clone())))
            {
                check_queue(state, k, raw)?;
            }
        }
    }
    for id in touched {
        if state.fast_cycle_offer(id).map_err(|_| INVALID)?.is_some() {
            check_offer(state, id)?;
        }
    }
    for id in state.fast_job_active_ids().map_err(|_| INVALID)? {
        check_offer(state, id)?;
    }
    Ok(())
}

/// Reconstruct every retained job row; counters cannot hide uncharged indexes.
pub fn retained_bytes(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let mut result = 0u64;
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        let owner = if k.starts_with(OFFER) {
            borsh::from_slice::<AcceptedJobOfferV1>(raw)?.offer.lease
        } else if k.starts_with(QUEUE) {
            borsh::from_slice::<FrozenCycleQueueV1>(raw)?.lease
        } else if let Some(suffix) = k.strip_prefix(PUBLIC_CONTRACT) {
            let id = Hash64::from_bytes(suffix.try_into().map_err(|_| invalid("invalid public Job contract key"))?);
            state.fast_cycle_offer(id)?.ok_or_else(|| invalid("public contract lost its Job"))?.offer.lease
        } else if k.starts_with(ACTIVE) {
            borsh::from_slice(raw)?
        } else if k.starts_with(ASSIGNED) || k.starts_with(GLOBAL) || k.starts_with(COLLECT) || k.starts_with(FUNDING) || k.starts_with(FEE_LOCK) {
            let id: Hash64 = borsh::from_slice(raw)?;
            state.fast_cycle_offer(id)?.ok_or_else(|| invalid("job stock index has no owner"))?.offer.lease
        } else {
            continue;
        };
        if owner == lease {
            result = result.checked_add((9 + k.len() + raw.len()) as u64).ok_or_else(|| invalid("job retained-byte overflow"))?;
        }
    }
    result.checked_add(funding::retained_bytes(state, lease)?)
        .and_then(|n|n.checked_add(execution::retained_bytes(state,lease).ok()?))
        .ok_or_else(|| invalid("job funding/EXEC retained-byte overflow"))
}
