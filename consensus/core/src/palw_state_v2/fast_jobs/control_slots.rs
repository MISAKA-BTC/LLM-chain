//! One shared read for unsigned preview, holder signing and selected admission.
//! No write until the authenticated Job is bound in the native transition.
use super::*;
use crate::palw_unified_carrier_and_eligibility_v1::schedule::{
    SchedulePlan,
    reserved::{Booking, Duty},
};

pub(crate) fn quote(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    body: &JobOfferV1,
    daa: u64,
) -> io::Result<Option<Booking>> {
    let Some(rules) = params.palw_tb1_carriage.filter(|r| r.reserved_control()) else { return Ok(None) };
    state.check_control_checkpoint(params)?;
    let missing = || io::Error::new(io::ErrorKind::WouldBlock, "missing W13 selected reservation scope");
    let policy = params.palw_active_exec_schedule_at(daa).ok_or_else(missing)?;
    let parent = state.last_point().ok_or_else(missing)?;
    let lease = state.fast_cycle_lease(body.lease)?.ok_or_else(missing)?;
    if !policy.selected_market_calendar(state)?
        || !lease.lease.resident()
        || lease.closed()
        || lease.profile.id() != body.profile
        || !lease.lease.admits_sequence(body.cycle_sequence)
        || lease.released_seats != 0
        || body.version != 2
        || body.review.is_none()
        || !native.palw_gc2_checked_ancestor_v1(lease.accepted_block, parent.block)?
    {
        return Err(invalid("control booking without a live selected market lease"));
    }
    let header = native.get_header(lease.accepted_block).map_err(|_| missing())?;
    if header.hash != lease.accepted_block || crate::hashing::header::hash(&header) != header.hash {
        return Err(invalid("control booking lease header changed"));
    }
    let first =
        if header.timestamp < rules.origin_ms { 0 } else { rules.slot(header.timestamp)?.checked_add(1).ok_or_else(missing)? };
    let end = lease
        .lease
        .coverage_until_ms
        .checked_sub(rules.origin_ms)
        .ok_or_else(missing)?
        .div_ceil(rules.interval_ms)
        .min(rules.slot_limit);
    let duty = Duty { rules: &rules, first, end, active: 15 & !lease.released_seats };
    let origin = policy.rate_clock.origin_ms();
    let now = inclusion_clock(params, native, state, &lease.profile)?.0;
    let start = lease.profile.cycle_start(body.cycle_sequence).map_err(invalid)?;
    let elapsed = now.checked_sub(origin).ok_or_else(missing)?;
    let s = start.checked_sub(origin).ok_or_else(missing)?;
    let deadline = body.review.as_ref().ok_or_else(missing)?.original_deadline_ms.min(lease.lease.coverage_until_ms);
    let until = deadline.checked_sub(origin).ok_or_else(missing)?;
    let mut protected = Vec::new();
    if let Some(closed) = state.exec_slot_cursor() {
        protected.push((0, closed.checked_add(1).ok_or_else(missing)?));
    }
    for plan in SchedulePlan::read_all(native, &policy, parent.block)? {
        let r = plan.round();
        if let Some((at, freeze)) = state.schedule_evidence_freeze(r.generation, r.round)? {
            let _ = state.frozen_exec_inventory(&freeze, at)?.ok_or_else(missing)?;
            // Protect all committed slots, including unspent or cancelled
            // ones, and the publication lead and final merge opportunity.
            let low = freeze.first_slot.saturating_sub(policy.publication_lead_slots);
            protected.push((low, freeze.end_slot_exclusive));
        }
    }
    let calendar = state.tb1_effective_schedule(&policy)?;
    calendar.job_booking_before(body.id(), duty, elapsed, s, &protected, until)
}

/// A reserved child may itself contain a different, independently
/// authorized TB1 original. The matching selected predecessor must exist.
/// This check never supplies an empty packet or a new purpose.
pub(crate) fn check_use(
    state: &PalwChainStateV2,
    owner: Hash64,
    elapsed: u64,
    parent: Hash64,
    stage: crate::palw_tb1::carriage_payload::Stage,
    original: &crate::palw_tb1::carriage_payload::Original,
) -> io::Result<Option<Hash64>> {
    use crate::palw_fast_final600::{
        EXEC_RELEASE_END_MS, EXECUTION_CYCLE_MS, ORIGINAL_WINDOW_MS, PANEL_READY_END_MS, cycle::CycleLeaseV1,
    };
    use crate::palw_tb1::carriage_payload::{Kind, Stage};
    let bad = || invalid("reserved turn belongs to a different Job or release phase");
    let job = state.fast_cycle_offer(owner)?.ok_or(io::ErrorKind::WouldBlock)?;
    let lease = job.offer.lease;
    let sequence = job.offer.cycle_sequence;
    let id = crate::palw_state_v2::fast_vss::cycle_id(lease, sequence);
    let cycle = state.fast_vss_cycle(id)?.ok_or(io::ErrorKind::WouldBlock)?;
    let start = sequence.checked_mul(EXECUTION_CYCLE_MS).ok_or_else(bad)?;
    let freeze = (start.checked_sub(CycleLeaseV1::RESIDENT_CLOSE_LEAD_MS).ok_or_else(bad)?..start).contains(&elapsed);
    let phase = match elapsed.checked_sub(start) {
        None if freeze => 0,
        Some(t) if t <= EXEC_RELEASE_END_MS => 0,
        Some(t) if (ORIGINAL_WINDOW_MS[1]..=PANEL_READY_END_MS).contains(&t) => 1,
        _ => return Err(bad()),
    };
    if cycle.reclaimed_at.is_some() {
        return Err(bad());
    }
    let round = cycle.round_refs(state)?[phase].id();
    if stage == (Stage::Cycle { lease, sequence })
        && original.round == Some(round)
        && (matches!(original.kind, Kind::Short)
            || if freeze { original.kind == Kind::ExecFreeze } else { matches!(original.kind, Kind::Share | Kind::Certificate) })
    {
        return Ok(None);
    }
    let exact = state.fast_vss_freeze(round)?.is_some_and(|f| f.close.block == parent && f.cycle == id)
        || state.fast_vss_short_freeze(round)?.is_some_and(|s| s.accepted.block == parent && s.cycle == id)
        || state.fast_vss_releases(round)?.iter().any(|r| r.accepted.block == parent && r.cycle == id)
        || state.fast_vss_certificate(round)?.is_some_and(|c| c.accepted.block == parent && c.cycle == id);
    if !exact {
        return Err(bad());
    }
    Ok(Some(round))
}
