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
        || !lease.lease.independent()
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
    calendar.job_booking(body.id(), duty, elapsed, s, &protected)
}
