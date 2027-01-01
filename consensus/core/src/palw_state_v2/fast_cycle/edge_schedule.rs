//! W12. Blue bounds constrain signed SCHEDULE windows, never the number
//! of selected edges. Unrelated clocks cannot narrow these intervals.
use super::*;
use std::collections::BTreeMap;

/// The selected parent cannot itself carry the next admission. Advancing
/// a W12 cursor requires strictly greater Blue, even at unchanged DAA.
/// Do not predict the actual jump, or derive an edge number from it.
pub(super) fn first_candidate_blue(params: &Params, state: &PalwChainStateV2) -> io::Result<Option<u64>> {
    let Some(rules) = params.palw_tb1_carriage.filter(|r| r.per_edge()) else { return Ok(None) };
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    state.tb1_selected_position(params.genesis.hash, rules.id())?.checked_add(1)
        .ok_or_else(|| invalid("W12 selected position overflow"))?;
    point.blue_score.checked_add(1).map(Some).ok_or_else(|| invalid("W12 candidate Blue overflow"))
}

/// The full signed SCHEDULE partition remains protected. Check its
/// complement against every still reachable selected TB1 obligation.
pub(super) fn duties_fit(state: &PalwChainStateV2, outside: Resources, first: Option<u64>) -> io::Result<bool> {
    use crate::palw_tb1::stage_capacity::{SelectedPositionBounds, SelectedRangeReader, existing_duties_fit};
    let Some(blue_min) = first else { return existing_duties_fit(state, outside) };
    let daa_min = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score;
    let held = SelectedRangeReader::new(state)?.upper_at(SelectedPositionBounds {
        blue_min, blue_max: u64::MAX, daa_min, daa_max: u64::MAX,
    })?;
    Ok(outside.subtract(Resources(held)).is_some())
}

fn pressure<'a>(rows: impl Iterator<Item = ([u64; 7], &'a [Resources; 9])>, min: u64, max: u64) -> io::Result<Resources> {
    if min > max {
        return Err(invalid("inverted Blue range"));
    }
    let mut events = BTreeMap::<u64, [i128; 5]>::new();
    let mut peak = [0u64; 6];
    let overflow = || invalid("SCHEDULE pressure overflow");
    for (cuts, phases) in rows {
        // A resident plan was already selected. Include the entire first
        // interval until the first cut, even without an exact anchor Blue.
        let mut bounds = [0; 8];
        for (dst, value) in bounds[1..6].iter_mut().zip(cuts) {
            *dst = value.checked_add(1).ok_or_else(overflow)?;
        }
        bounds[6..].copy_from_slice(&cuts[5..]);
        if bounds.windows(2).any(|w| w[0] > w[1]) || phases[8].0[..5] != [0; 5] {
            return Err(invalid("invalid SCHEDULE calendar"));
        }
        // Neither a missed turn nor a passed cut discharges stock.
        let release = phases[6].0[5].checked_add(phases[7].0[5]).ok_or_else(overflow)?;
        let retained = phases[..6].iter().map(|p| p.0[5]).fold(release, u64::max);
        peak[5] = peak[5].checked_add(phases[8].0[5]).and_then(|v| v.checked_add(retained)).ok_or_else(overflow)?;
        for (i, row) in phases[..8].iter().enumerate() {
            let slot = i.min(6);
            let start = min.max(bounds[slot]);
            let end = bounds[slot + 1];
            if start >= end || start > max {
                continue;
            }
            for (axis, &value) in row.0[..5].iter().enumerate() {
                events.entry(start).or_default()[axis] += i128::from(value);
                events.entry(end).or_default()[axis] -= i128::from(value);
            }
        }
    }
    let mut total = [0i128; 5];
    for delta in events.into_values() {
        for i in 0..5 {
            total[i] += delta[i];
            peak[i] = peak[i].max(u64::try_from(total[i]).map_err(|_| overflow())?);
        }
    }
    Ok(Resources(peak))
}

pub(super) fn plan_pressure(plans: &[SchedulePlan], min: u64, max: u64) -> io::Result<Resources> {
    pressure(
        plans.iter().map(|plan| {
            let t = plan.timing();
            (
                [
                    t.exchange_through,
                    t.complaints_through,
                    t.reveals_through,
                    t.ready_after,
                    t.ready_through,
                    t.release_from,
                    t.deadline_exclusive,
                ],
                plan.phase_resources(),
            )
        }),
        min,
        max,
    )
}

/// Price only this pre-start position. Keep the entire signed stock
/// partition and the actual Court loan. Never borrow from a later lease.
pub(crate) fn initial_room(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    blue: u64,
    daa: u64,
) -> io::Result<Resources> {
    if state.tb1_common_direct_start()?.is_some() || !state.tb1_open_stage_assignments()?.is_empty() {
        return Err(invalid("initial position has already been consumed"));
    }
    control_room(params, state, native, blue, daa)
}

fn control_room(params: &Params, state: &PalwChainStateV2, native: &dyn ConsensusApi, blue: u64, daa: u64) -> io::Result<Resources> {
    let unavailable = || invalid("unavailable W12 initial position");
    let point = state.last_point().ok_or_else(unavailable)?;
    let policy = params.palw_winner_schedule_policy().ok_or_else(unavailable)?;
    if !params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
        || point.blue_score >= blue
        || daa < point.daa_score
        || daa < policy.activation_daa
        || !params.resident_service_v3_active_at(daa)
        || !state.fast_cycle_leases()?.is_empty()
        || stock::total(state)? != 0
    {
        return Err(unavailable());
    }
    let plans = SchedulePlan::read_all_resident(native, &policy, point.block)?;
    if plans.is_empty() {
        return Err(unavailable());
    }
    let mut used = plan_pressure(&plans, blue, blue)?;
    policy.schedule_partition.subtract(used).ok_or_else(unavailable)?;
    used.0[5] = policy.schedule_partition.0[5];
    let cap = params.palw_winner_service_capacity_at(daa).ok_or_else(unavailable)?;
    if let Some(shared) = params.palw_shared_winner_mass_at(daa) {
        let left = state.tb1_unlent_mass(daa, cap, shared).map_err(io::Error::other)?;
        for i in 0..2 {
            let lent = shared[i].checked_sub(left[i]).ok_or_else(unavailable)?;
            used.0[i] = used.0[i].checked_add(lent).ok_or_else(unavailable)?;
        }
    }
    params.palw_tb1_stage_capacity_policy().ok_or_else(unavailable)?.partition.subtract(used).ok_or_else(unavailable)
}

/// The first, as-yet unaccepted lease cannot be its own funding or
/// capacity source. The selected Start owns this one packet. Concurrent
/// or later leases retain their signed reservations without discount.
pub(crate) fn initial_lease_room(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    blue: u64,
    daa: u64,
    assignment: Hash64,
) -> io::Result<Resources> {
    use crate::palw_tb1::stage_capacity::{SelectedPositionBounds, SelectedRangeReader};
    let missing = || invalid("no free W12 initial lease position under selected Start");
    let point = state.last_point().ok_or_else(missing)?;
    let start = state.tb1_common_direct_start()?.ok_or_else(missing)?;
    let rules = params.palw_tb1_carriage.ok_or_else(missing)?;
    let position = state.tb1_selected_position(params.genesis.hash, rules.id())?.checked_add(1).ok_or_else(missing)?;
    if start.assignment != assignment
        || start.genesis != params.genesis.hash
        || state.tb1_open_stage_assignments()?.as_slice() != [assignment]
        || state.tb1_stage_reservation(assignment)?.ok_or_else(missing)?.id() != start.reservations
        || start.block == point.block
        || !native.palw_gc2_checked_ancestor_v1(start.block, point.block)?
        || daa >= start.service_until_exclusive
        || position < 3
    {
        return Err(missing());
    }
    let all = control_room(params, state, native, blue, daa)?;
    let held = Resources(SelectedRangeReader::new(state)?.upper_at(SelectedPositionBounds {
        blue_min: blue,
        blue_max: blue,
        daa_min: daa,
        daa_max: daa,
    })?);
    if held.0[0] != 0 || held.0[1] != 0 {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "existing TB1 marker precedes lease"));
    }
    all.subtract(held).ok_or_else(missing)
}

pub(crate) fn separate_initial_packet(params: &Params, state: &PalwChainStateV2, lease: &CycleLeaseV1) -> io::Result<bool> {
    Ok(params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
        && lease.initial_resident()
        && !state.tb1_first_lease_spent()?
        && state.fast_cycle_leases()?.is_empty()
        && stock::total(state)? == 0)
}

#[test]
fn selected_blue_releases_turns_but_never_stock() {
    let mut a = [Resources([0; 6]); 9];
    a[6] = Resources([30, 40, 0, 0, 1, 4]);
    a[7] = Resources([10, 5, 2, 1, 0, 3]);
    a[8].0[5] = 10;
    let first = ([1, 2, 3, 4, 5, 7, 10], &a);
    let next = ([1, 2, 3, 4, 5, 10, 12], &a);
    assert_eq!(pressure([first, next].into_iter(), 8, 11).unwrap().0, [40, 45, 2, 1, 1, 34]);
    assert_eq!(pressure([first, first].into_iter(), 9, 9).unwrap().0, [80, 90, 4, 2, 2, 34]);
    assert_eq!(pressure([first, next].into_iter(), 12, u64::MAX).unwrap().0, [0, 0, 0, 0, 0, 34]);
    assert!(pressure([([u64::MAX; 7], &a)].into_iter(), 1, 1).is_err());
}

#[test]
fn w12_first_packet_does_not_reserve_admission_mass_on_later_edges() {
    let mut params = crate::config::params::DEVNET_PARAMS;
    let (_, _, verified, _) = super::tests::fixture();
    let mut lease = verified.receipt.lease;
    lease.version = CycleLeaseV1::RESIDENT;
    lease.role_epoch = 1;
    lease.resources = Resources([32_285, 86_300, 13, 70_000, 70_000, 2_000_000]);
    let packet = Resources([56_019, 181_236, 13, 70_000, 70_000, 100_000]);
    assert!(check_lease_carriage(&params, &lease, Some(packet)).is_err());
    params.palw_tb1_carriage = Some(crate::palw_tb1::carriage::Rules {
        version: 2,
        origin_ms: 10_000,
        interval_ms: 1_000,
        slot_limit: 48_000,
        order: [2, 0, 1, 3],
        max_faults: 1,
        quorum: 3,
        max_skew_ms: 10,
        signature_ms: 35,
        propagation_ms: 50,
        verification_ms: 20,
    });
    assert!(check_lease_carriage(&params, &lease, None).is_err());
    check_lease_carriage(&params, &lease, Some(packet)).unwrap();
    for i in [0, 1, 2] {
        let mut short = packet;
        short.0[i] -= 1;
        assert!(check_lease_carriage(&params, &lease, Some(short)).is_err());
    }
    for i in [0, 1, 2] {
        let mut short = lease;
        short.resources.0[i] -= 1;
        assert!(check_lease_carriage(&params, &short, Some(packet)).is_err());
    }
    let transport = CycleLeaseV1::PAYLOAD_BYTES as u64 + crate::palw_tb1::carriage_block::BYTES as u64 + 1;
    for (axis, size) in [(3, transport), (4, transport - 1)] {
        let mut short = lease;
        short.resources.0[axis] = size;
        assert!(check_lease_carriage(&params, &short, Some(packet)).is_err());
        let mut room = packet;
        room.0[axis] = size;
        assert!(check_lease_carriage(&params, &lease, Some(room)).is_err());
    }
    lease.role_epoch = 2;
    assert!(check_lease_carriage(&params, &lease, Some(packet)).is_err());
}

#[test]
fn w12_selected_parent_cannot_occupy_the_next_plan_release_position() {
    let mut params = crate::config::params::DEVNET_PARAMS;
    let (_, mut state, _, _) = super::tests::fixture();
    let mut point = *state.last_point().unwrap();
    point.block = params.genesis.hash;
    point.blue_score = 120;
    state.last_point = Some(point);
    assert_eq!(first_candidate_blue(&params, &state).unwrap(), None);
    params.palw_tb1_carriage = Some(crate::palw_tb1::carriage::Rules {
        version: 2, origin_ms: 10_000, interval_ms: 1_000, slot_limit: 48_000, order: [2, 0, 1, 3],
        max_faults: 1, quorum: 3, max_skew_ms: 10, signature_ms: 35, propagation_ms: 50, verification_ms: 20,
    });
    let first = first_candidate_blue(&params, &state).unwrap().unwrap();
    assert_eq!(first, 121);
    let mut phases = [Resources([0; 6]); 9];
    phases[6] = Resources([38_673, 111_852, 128, 1_048_576, 65_536, 4]);
    phases[7] = Resources([18_337, 30_508, 128, 1_048_576, 65_536, 3]);
    phases[8].0[5] = 40;
    let plan = |end| ([110, 111, 112, 113, 114, 115, end], &phases);
    let cap = Resources([61_327, 148_148, 12_288, 100_663_296, 3_145_728, 6_291_456]);
    let lease = Resources([32_285, 86_300, 13, 70_000, 70_000, 2_000_000]);
    let room = |from, end| cap.subtract(pressure([plan(end)].into_iter(), from, u64::MAX).unwrap()).unwrap();
    assert!(room(120, 121).subtract(lease).is_none());
    assert!(room(first, 122).subtract(lease).is_none());
    assert!(room(first, 121).subtract(lease).is_some());
    assert_eq!(room(first, 121).0[5], cap.0[5] - 47);
    point.blue_score = u64::MAX;
    state.last_point = Some(point);
    assert!(first_candidate_blue(&params, &state).is_err());
    point.blue_score = 121;
    point.block = Hash64::from_u64_word(123);
    state.last_point = Some(point);
    assert!(first_candidate_blue(&params, &state).is_err());
}
