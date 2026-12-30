//! W12. Blue bounds constrain signed SCHEDULE windows, never the number
//! of selected edges. Unrelated clocks cannot narrow these intervals.
use super::*;
use std::collections::BTreeMap;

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
    let unavailable = || invalid("unavailable W12 initial position");
    let point = state.last_point().ok_or_else(unavailable)?;
    let policy = params.palw_winner_schedule_policy().ok_or_else(unavailable)?;
    if !params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
        || point.blue_score >= blue
        || daa < point.daa_score
        || daa < policy.activation_daa
        || !params.resident_service_v3_active_at(daa)
        || state.tb1_common_direct_start()?.is_some()
        || !state.fast_cycle_leases()?.is_empty()
        || !state.tb1_open_stage_assignments()?.is_empty()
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
