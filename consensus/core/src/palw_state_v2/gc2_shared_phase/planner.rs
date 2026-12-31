//! Admission proves service opportunities on a selected history that crosses each
//! deadline with nondecreasing DAA and the native maximum step. It supplies no
//! wall-time or inclusion guarantee. A repeated DAA never creates a second unit.
use std::io;

const MAX_UNITS: u16 = 16_384;
pub(crate) const MAX_PHASE_WORK: usize = 65_536;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn no_room(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PhaseLoad {
    /// Marker, bytes, compute Mass, transient Mass, storage Mass, verification.
    pub resources: [u64; 6],
    pub io: u64,
    pub transport: u64,
}

impl PhaseLoad {
    pub(crate) fn checked_add(self, other: Self) -> io::Result<Self> {
        let add = |a: u64, b: u64| a.checked_add(b).ok_or_else(|| invalid("shared resource sum overflow"));
        let mut resources = self.resources;
        for (sum, value) in resources.iter_mut().zip(other.resources) {
            *sum = add(*sum, value)?;
        }
        Ok(Self { resources, io: add(self.io, other.io)?, transport: add(self.transport, other.transport)? })
    }
}

pub(crate) fn fits(total: PhaseLoad, ordinary: PhaseLoad, other: PhaseLoad, own: PhaseLoad) -> io::Result<bool> {
    if total.resources[0] != 1 {
        return Err(invalid("shared calendar requires one native marker per block"));
    }
    let used = ordinary.checked_add(other)?.checked_add(own)?;
    Ok(used.resources.iter().zip(total.resources).all(|(used, cap)| *used <= cap)
        && used.io <= total.io
        && used.transport <= total.transport)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PhaseStage {
    pub earliest: u64,
    pub deadline: u64,
    pub delay: u64,
    pub units: u16,
    pub load: PhaseLoad,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct UnitWindow {
    pub stage: u8,
    pub unit: u16,
    pub first: u64,
    pub last: u64,
}

/// Compute the conservative source windows used only by prospective planning.
/// The VSS reader opens on the source parent after the previous signed cut;
/// the normal acceptance then occurs on a later block. Leave a complete
/// maximum-step margin for each, without counting either as a funded marker.
pub(crate) fn funded_vss_source_stages(
    parent_daa: u64,
    parent_blue: u64,
    exchange_until_blue: u64,
    max_daa_step: u64,
    signed: &[PhaseStage; 7],
) -> io::Result<[PhaseStage; 7]> {
    if max_daa_step == 0 || signed[..4].windows(2).any(|p| p[0].deadline >= p[1].deadline) {
        return Err(invalid("invalid original VSS signed cuts or selected DAA progress bound"));
    }
    // A selected-parent edge increases blue by at least one; it can repeat
    // DAA or increase DAA by at most this native step. This gives a one-sided
    // upper bound for the first point meeting a future blue exchange cut.
    let exchange_bound = exchange_until_blue
        .saturating_sub(parent_blue)
        .checked_mul(max_daa_step)
        .and_then(|span| parent_daa.checked_add(span))
        .ok_or_else(|| invalid("original VSS exchange bound overflows"))?;
    let mut source = *signed;
    for (i, row) in source.iter_mut().enumerate() {
        let s = signed[i];
        if s.earliest <= parent_daa || s.earliest > s.deadline {
            return Err(invalid("invalid original prospective VSS interval"));
        }
        // Qualified preparation waits for the closing Ready cut. Later release
        // and certificate sources retain their separate signed service windows.
        let earliest_parent = match i {
            0 => s.earliest.max(exchange_bound),
            1..=4 => s.earliest.max(signed[i - 1].deadline.checked_add(1).ok_or_else(|| invalid("original VSS cut overflows"))?),
            _ => s.earliest,
        };
        row.earliest = earliest_parent.checked_add(max_daa_step).ok_or_else(|| invalid("VSS source parent margin overflows"))?;
        row.deadline = s.deadline.checked_sub(max_daa_step).ok_or_else(|| no_room("VSS lacks a subsequent accepted block"))?;
        if row.earliest > row.deadline {
            return Err(no_room("VSS source, parent and later acceptance do not fit original deadline"));
        }
    }
    Ok(source)
}

/// First legal placement, in signed stage and unit order. None from the reader
/// means the whole interval fits. Some(end) names the end of a real blocking
/// segment that intersects the probe; moving its start past that end cannot
/// discard a feasible equal-width placement. Readers fail closed on missing data.
pub(crate) fn plan_units(
    parent_daa: u64,
    max_daa_step: u64,
    unit_limit: u16,
    stages: &[PhaseStage],
    available: impl FnMut(u64, u64, PhaseLoad) -> io::Result<Option<u64>>,
) -> io::Result<Vec<UnitWindow>> {
    place_units(parent_daa, max_daa_step, unit_limit, stages, 1, available)
}

fn place_units(
    parent_daa: u64,
    max_daa_step: u64,
    unit_limit: u16,
    stages: &[PhaseStage],
    next_source_gap: u64,
    mut available: impl FnMut(u64, u64, PhaseLoad) -> io::Result<Option<u64>>,
) -> io::Result<Vec<UnitWindow>> {
    if max_daa_step == 0 || !(1..=MAX_UNITS).contains(&unit_limit) || stages.len() != 7 {
        return Err(invalid("invalid shared selected-opportunity bounds"));
    }
    let count = stages
        .iter()
        .try_fold(0u16, |n, s| n.checked_add(s.units))
        .filter(|&n| n <= unit_limit)
        .ok_or_else(|| invalid("shared opportunities exceed signed unit count"))?;
    let mut out = Vec::with_capacity(usize::from(count));
    let mut previous_last = parent_daa;
    let mut probes_left = MAX_PHASE_WORK;
    for (index, stage) in stages.iter().enumerate() {
        if stage.units == 0
            || stage.earliest <= parent_daa
            || stage.earliest > stage.deadline
            || stage.load.resources[0] != 1
            || stage.load.resources[1..].contains(&0)
            || stage.load.io < stage.load.resources[1]
            || stage.load.transport < stage.load.resources[1]
        {
            return Err(invalid("invalid complete funded marker, interval or transport"));
        }
        let mut first = stage.earliest;
        if index > 0 {
            first = previous_last
                .checked_add(stage.delay.max(next_source_gap))
                .ok_or_else(|| invalid("shared stage dependency exceeds DAA range"))?
                .max(first);
        }
        for unit in 0..stage.units {
            if unit != 0 {
                first = previous_last.checked_add(next_source_gap).ok_or_else(|| invalid("shared unit exceeds DAA range"))?;
            }
            loop {
                let last = first.checked_add(max_daa_step - 1).ok_or_else(|| invalid("complete shared marker overflows DAA"))?;
                if last > stage.deadline {
                    return Err(no_room("complete shared marker cannot meet signed deadline"));
                }
                probes_left = probes_left.checked_sub(1).ok_or_else(|| invalid("shared calendar search bound exceeded"))?;
                if let Some(blocked_through) = available(first, last, stage.load)? {
                    if blocked_through < first {
                        return Err(invalid("invalid shared calendar conflict endpoint"));
                    }
                    first = blocked_through.checked_add(1).ok_or_else(|| no_room("shared obligation has no later opportunity"))?;
                } else {
                    out.push(UnitWindow { stage: index as u8, unit, first, last });
                    previous_last = last;
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// A previously accepted Court may need its entire recurring phase for timely
/// notices, even much earlier than its latest-notice placement.
pub(crate) fn turn_conflict(
    (period, phase, width): (u8, u8, u64),
    first: u64,
    last: u64,
    held_from: u64,
    held_through: u64,
) -> io::Result<Option<u64>> {
    if !(2..=16).contains(&period) || phase >= period || width == 0 || first > last || held_from > held_through {
        return Err(invalid("invalid shared phase or DAA interval"));
    }
    let low = first.max(held_from);
    let high = last.min(held_through);
    if low > high {
        return Ok(None);
    }
    let bucket = low / width;
    let p = u64::from(period);
    let delta = (u64::from(phase) + p - bucket % p) % p;
    // If the next phase begins beyond the representable DAA, it cannot meet high.
    if delta > high / width - bucket {
        return Ok(None);
    }
    let target = bucket + delta;
    let head = target.checked_mul(width).ok_or_else(|| invalid("shared phase start overflow"))?;
    let tail = head.checked_add(width - 1).unwrap_or(u64::MAX).min(held_through);
    Ok(Some(tail))
}

pub(crate) fn gc2_new_court_intersects_dealer(
    turn: (u8, u8, u64),
    held_from: u64,
    held_through: u64,
    windows: impl IntoIterator<Item = (u64, u64)>,
) -> io::Result<bool> {
    // Validate the proposed phase and span even with no pre-existing dealer.
    turn_conflict(turn, held_from, held_from, held_from, held_through)?;
    for (i, (first, last)) in windows.into_iter().enumerate() {
        if i >= MAX_PHASE_WORK {
            return Err(invalid("too many existing dealer unit windows"));
        }
        if turn_conflict(turn, first, last, held_from, held_through)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load() -> PhaseLoad {
        PhaseLoad { resources: [1; 6], io: 1, transport: 1 }
    }
    fn stages() -> [PhaseStage; 7] {
        [PhaseStage { earliest: 1, deadline: 700, delay: 0, units: 1, load: load() }; 7]
    }

    #[test]
    fn r12_preserves_old_periodic_turn_for_early_notices_and_checks_reverse_booking() {
        let mut requests = stages();
        requests[0].units = 2;
        requests[0].deadline = 39;
        let turn = (2, 0, 10);
        let planned = plan_units(0, 10, 8, &requests, |first, last, _| turn_conflict(turn, first, last, 0, u64::MAX)).unwrap();
        assert_eq!(planned.len(), 8);
        assert_eq!((planned[0].first, planned[0].last, planned[1].first, planned[1].last), (10, 19, 30, 39));
        let windows = || planned.iter().map(|w| (w.first, w.last));
        assert!(!gc2_new_court_intersects_dealer(turn, 0, 700, windows()).unwrap());
        assert!(gc2_new_court_intersects_dealer((2, 1, 10), 0, 700, windows()).unwrap());
        requests[0].deadline = 38;
        assert!(plan_units(0, 10, 8, &requests, |first, last, _| turn_conflict(turn, first, last, 0, u64::MAX)).is_err());
        // With no earlier phase two paid full units fit before DAA 21.
        requests[0].deadline = 20;
        assert_eq!(plan_units(0, 10, 8, &requests, |_, _, _| Ok(None)).unwrap()[1].last, 20);
    }

    #[test]
    fn r12_full_marker_window_is_hit_even_with_repeated_daa_and_maximum_jumps() {
        let mut requests = stages();
        requests[0].units = 2;
        let schedule = plan_units(0, 10, 8, &requests, |_, _, _| Ok(None)).unwrap();
        // Exhaust all monotone histories by reachability, including a self-loop
        // (arbitrarily many blocks repeating any DAA). No crossing can avoid a
        // full width-10 window, while width 9 admits a legal 10-step skip.
        let can_skip = |first: u64, last: u64| {
            let start = first - 1;
            let end = last + 1;
            let mut reachable = vec![false; (end - start + 1) as usize];
            reachable[0] = true;
            for daa in start..=end {
                if (first..=last).contains(&daa) || !reachable[(daa - start) as usize] {
                    continue;
                }
                for next in daa..=daa.saturating_add(10).min(end) {
                    if !(first..=last).contains(&next) {
                        reachable[(next - start) as usize] = true;
                    }
                }
            }
            reachable[(end - start) as usize]
        };
        for window in &schedule {
            assert!(!can_skip(window.first, window.last));
            assert!(can_skip(window.first, window.last - 1));
        }
        assert!(schedule.windows(2).all(|pair| pair[0].last < pair[1].first));
        // No selected history crossing that boundary has been observed here.
        assert_eq!([1u64; 9].iter().filter(|&&daa| (schedule[1].first..=schedule[1].last).contains(&daa)).count(), 0);
    }

    #[test]
    fn r12_dependency_is_measured_from_last_possible_previous_unit() {
        let mut requests = stages();
        requests[0].delay = u64::MAX; // the first stage has no predecessor
        requests[0].units = 2;
        requests[1].delay = 7;
        requests[1].deadline = 36;
        let result = plan_units(0, 10, 8, &requests, |_, _, _| Ok(None)).unwrap();
        assert_eq!((result[1].last, result[2].first, result[2].last), (20, 27, 36));
        requests[1].deadline -= 1;
        assert!(plan_units(0, 10, 8, &requests, |_, _, _| Ok(None)).is_err());
        requests[1].deadline = u64::MAX;
        requests[1].delay = u64::MAX;
        assert!(plan_units(0, 10, 8, &requests, |_, _, _| Ok(None)).is_err());
    }

    #[test]
    fn r12_checks_all_resource_axes_including_original_old_and_ordinary_verification() {
        let mut cap = PhaseLoad { resources: [3; 6], io: 3, transport: 3 };
        cap.resources[0] = 1;
        let mut background = load();
        background.resources[0] = 0;
        assert!(fits(cap, background, background, load()).unwrap());
        for axis in 0..8 {
            let mut own = load();
            match axis {
                0..=5 => own.resources[axis] += 1,
                6 => own.io += 1,
                _ => own.transport += 1,
            }
            assert!(!fits(cap, background, background, own).unwrap());
        }
        cap.resources[5] = 137_344_553_588;
        let mut ordinary = background;
        ordinary.resources[5] = 27_468_910_718;
        let mut old = background;
        old.resources[5] = 27_473_540_849;
        let mut new = load();
        new.resources[5] = 44_953_025_116;
        assert!(fits(cap, ordinary, old, new).unwrap());
        old.resources[5] += new.resources[5];
        assert!(!fits(cap, ordinary, old, new).unwrap());
        old.resources[5] = u64::MAX;
        assert!(fits(cap, ordinary, old, new).is_err());
        cap.resources[0] = 2;
        assert!(fits(cap, background, background, load()).is_err());
    }

    #[test]
    fn r12_bounded_work_and_invalid_intervals_fail_closed() {
        let mut rows = stages();
        rows[0].deadline = u64::MAX;
        assert!(plan_units(0, 0, 7, &rows, |_, _, _| Ok(None)).is_err());
        assert!(plan_units(0, 10, 6, &rows, |_, _, _| Ok(None)).is_err());
        assert!(plan_units(0, 10, 7, &rows, |_, _, _| Ok(Some(u64::MAX))).is_err());
        assert!(plan_units(0, 10, 7, &rows, |_, _, _| Ok(Some(0))).is_err());
        let mut attempts = 0;
        assert!(
            plan_units(0, 10, 7, &rows, |first, _, _| {
                attempts += 1;
                Ok(Some(first))
            })
            .is_err()
        );
        assert_eq!(attempts, MAX_PHASE_WORK);
        rows[0].earliest = u64::MAX - 5;
        assert!(plan_units(0, 10, 7, &rows, |_, _, _| Ok(None)).is_err());
        assert!(turn_conflict((2, 2, 10), 0, 10, 0, 100).is_err());
        assert_eq!(turn_conflict((16, 1, u64::MAX), u64::MAX, u64::MAX, 0, u64::MAX).unwrap(), Some(u64::MAX));
        assert_eq!(turn_conflict((16, 2, u64::MAX), u64::MAX, u64::MAX, 0, u64::MAX).unwrap(), None);
        assert!(gc2_new_court_intersects_dealer((2, 0, 10), 5, 4, []).is_err());
    }
}

/// The chosen phase must remain free of earlier dealers throughout the supplied
/// prospective Court horizon. A dealer may reuse a different phase used by an
/// earlier dealer only at disjoint unit windows; the ordinary capacity reader
/// still checks each placement, in either arrival order.
pub(crate) fn keep_future_court_phase(
    period: u8,
    width: u64,
    court_free_mask: u16,
    first: u64,
    last: u64,
    windows: impl IntoIterator<Item = (u64, u64)>,
) -> io::Result<(u16, Option<u8>)> {
    if !(2..=16).contains(&period) || width == 0 || first > last {
        return Err(invalid("invalid future Court phase bounds"));
    }
    let full = u16::MAX >> (16 - period);
    if court_free_mask == 0 || court_free_mask & !full != 0 {
        return Err(no_room("no independent Court phase available"));
    }
    // An earlier Court and its already admitted counterpart both retain their
    // full turns. At that point, reserving a third speculative Court would
    // make the same two-order booking depend on which arrived first.
    let existing_counterpart = (full & !court_free_mask).count_ones() >= 2;
    let mut clear = court_free_mask;
    let mut work = MAX_PHASE_WORK;
    for (start, end) in windows {
        if start > end {
            return Err(invalid("invalid prior funded dealer unit window"));
        }
        work = work.checked_sub(1 + usize::from(period)).ok_or_else(|| invalid("future Court overlap calculation bound exceeded"))?;
        if end < first || start > last {
            continue;
        }
        for phase in 0..period {
            let bit = 1u16 << phase;
            if clear & bit != 0 && turn_conflict((period, phase, width), start, end, first, last)?.is_some() {
                clear &= !bit;
            }
        }
    }
    if existing_counterpart {
        // The normal planner rechecks every held dealer unit against each
        // candidate interval; separate bookings may reuse a turn over time.
        return Ok((court_free_mask, None));
    }
    let protected = (0..period)
        .rev()
        .find(|phase| clear & (1u16 << phase) != 0)
        .ok_or_else(|| no_room("existing dealers leave no full future Court phase"))?;
    let eligible = court_free_mask & !(1u16 << protected);
    if eligible == 0 {
        return Err(no_room("one remaining phase must serve the future Court"));
    }
    Ok((eligible, Some(protected)))
}

/// Prefer one phase; if that fails, try pairs with the greatest circular
/// separation first. The caller supplies only phases compatible with upstream
/// ownership and excludes at least one independently available future Court
/// phase. Every funded unit is still one complete native maximum-step window.
pub(crate) fn plan_units_in_protected_phases(
    parent_daa: u64,
    max_daa_step: u64,
    unit_limit: u16,
    stages: &[PhaseStage],
    period: u8,
    eligible_mask: u16,
    mut available: impl FnMut(u64, u64, PhaseLoad) -> io::Result<Option<u64>>,
) -> io::Result<(u16, Vec<UnitWindow>)> {
    if !(2..=16).contains(&period) || max_daa_step == 0 {
        return Err(invalid("invalid funded dealer phase policy"));
    }
    let full = u16::MAX >> (16 - period);
    if eligible_mask == 0 || eligible_mask & !full != 0 || eligible_mask == full {
        return Err(invalid("dealer availability must preserve a separate Court phase"));
    }
    let phases: Vec<u8> = (0..period).filter(|&p| eligible_mask & (1u16 << p) != 0).collect();
    let mut masks: Vec<u16> = phases.iter().map(|&p| 1u16 << p).collect();
    for gap in (1..=period / 2).rev() {
        for (i, &a) in phases.iter().enumerate() {
            for &b in &phases[i + 1..] {
                if (b - a).min(period - (b - a)) == gap {
                    masks.push((1u16 << a) | (1u16 << b));
                }
            }
        }
    }
    let mut work_left = MAX_PHASE_WORK;
    let cycle = u64::from(period);
    let gap = max_daa_step.checked_add(1).ok_or_else(|| invalid("shared source acceptance margin overflow"))?;
    for mask in masks {
        let plan = place_units(parent_daa, max_daa_step, unit_limit, stages, gap, |first, last, load| {
            work_left = work_left.checked_sub(1).ok_or_else(|| invalid("shared dealer phase search bound exceeded"))?;
            let bucket = first / max_daa_step;
            let current = bucket % cycle;
            if first % max_daa_step == 0 && mask & (1u16 << current) != 0 {
                return available(first, last, load);
            }
            let distance = (1..=cycle)
                .find(|d| mask & (1u16 << ((current + d) % cycle)) != 0)
                .ok_or_else(|| invalid("empty dealer candidate phase mask"))?;
            let next = bucket
                .checked_add(distance)
                .and_then(|bucket| bucket.checked_mul(max_daa_step))
                .ok_or_else(|| invalid("next complete dealer phase exceeds DAA range"))?;
            Ok(Some(next - 1))
        });
        match plan {
            Ok(windows) => return Ok((mask, windows)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
    Err(no_room("no approved dealer phase assignment can meet all signed stage deadlines"))
}

#[cfg(test)]
mod single_phase_tests {
    use super::*;

    fn signed_plan() -> [PhaseStage; 7] {
        let counts = [48, 16, 16, 16, 3, 1, 1];
        std::array::from_fn(|i| PhaseStage {
            earliest: if i < 5 { 1 } else { 4_201 },
            deadline: if i < 5 { 4_200 } else { 5_000 },
            delay: if i == 0 { 0 } else { 8 },
            units: counts[i],
            load: PhaseLoad { resources: [1; 6], io: 1, transport: 1 },
        })
    }

    #[test]
    fn r12_preserves_a_future_court_phase_with_two_real_101_unit_dealer_shapes() {
        let stages = signed_plan();
        let (first, exec) =
            plan_units_in_protected_phases(0, 10, 128, &stages, 4, 0b0101, |lo, hi, _| turn_conflict((4, 1, 10), lo, hi, 0, u64::MAX))
                .unwrap();
        assert_eq!(first, 1);
        let (second, panel) = plan_units_in_protected_phases(0, 10, 128, &stages, 4, 0b0101, |lo, hi, _| {
            let old = turn_conflict((4, 1, 10), lo, hi, 0, u64::MAX)?;
            let earlier = exec.iter().filter(|w| w.first <= hi && lo <= w.last).map(|w| w.last).max();
            Ok(old.max(earlier))
        })
        .unwrap();
        assert_eq!(second, 4);
        assert_eq!(exec.len(), 101);
        assert_eq!(panel.len(), 101);
        let all = exec.iter().chain(&panel);
        assert!(all.clone().all(|w| w.first % 10 == 0 && w.last == w.first + 9));
        assert!(exec.iter().all(|w| w.first / 10 % 4 == 0));
        assert!(panel.iter().all(|w| w.first / 10 % 4 == 2));
        assert!(!gc2_new_court_intersects_dealer((4, 3, 10), 0, 5_000, all.map(|w| (w.first, w.last))).unwrap());
        // The final unit of pre-release stage 4 occurs after unit #98.
        assert!(exec[98].last <= 4_200 && exec[99].first >= 4_201);
    }

    #[test]
    fn prospective_eight_phase_dealer_keeps_old_turn_and_four_complete_new_courts() {
        let mut stages = signed_plan();
        for (i, stage) in stages.iter_mut().enumerate() {
            (stage.earliest, stage.deadline) = if i < 5 { (1, 8_000) } else { (8_001, 9_000) };
        }
        let courts = [(4, 1, 10), (8, 2, 10), (8, 3, 10), (8, 6, 10), (8, 7, 10)];
        let free = 0b0001_0001;
        let (mask, units) = plan_units_in_protected_phases(0, 10, 128, &stages, 8, free, |first, last, _| {
            let mut end = None;
            for turn in courts {
                end = end.max(turn_conflict(turn, first, last, 0, 9_000)?);
            }
            Ok(end)
        })
        .unwrap();
        assert_eq!(units.len(), 101);
        assert_eq!(mask & !free, 0);
        for turn in courts {
            assert!(!gc2_new_court_intersects_dealer(turn, 0, 9_000, units.iter().map(|w| (w.first, w.last))).unwrap());
        }
        assert!(units.iter().all(|w| w.first % 10 == 0 && w.last == w.first + 9));
        // No extra marker, DAA-to-block conversion or old phase renumbering.
        assert!(units.windows(2).all(|p| p[0].last < p[1].first));
    }

    #[test]
    fn r12_refuses_split_phase_only_plan_and_propagates_invalid_state() {
        let mut stages = signed_plan();
        for (i, s) in stages.iter_mut().enumerate() {
            s.units = 1;
            s.delay = 0;
            s.earliest = 10 * (i as u64 + 1);
            s.deadline = s.earliest + 9;
        }
        assert!(plan_units(0, 10, 7, &stages, |_, _, _| Ok(None)).is_ok());
        assert!(plan_units_in_protected_phases(0, 10, 7, &stages, 4, 0b0101, |_, _, _| Ok(None)).is_err());
        let mut reads = 0;
        assert!(
            plan_units_in_protected_phases(0, 10, 128, &signed_plan(), 4, 0b0101, |_, _, _| {
                reads += 1;
                Err(invalid("corrupt obligation"))
            })
            .is_err()
        );
        assert_eq!(reads, 1);
    }

    #[test]
    fn r12_short_101_unit_window_needs_two_phases_and_keeps_future_court() {
        let mut short = signed_plan();
        for (i, s) in short.iter_mut().enumerate() {
            (s.earliest, s.deadline) = if i < 5 { (1, 1989) } else { (2000, 2049) };
        }
        let (mask, w) = plan_units_in_protected_phases(0, 10, 128, &short, 4, 0b0101, |_, _, _| Ok(None)).unwrap();
        assert_eq!(mask, 0b0101);
        assert_eq!(w.len(), 101);
        assert_eq!((w[0].first, w[95].last, w[98].last), (20, 1929, 1989));
        for phase in [1, 3] {
            assert!(!gc2_new_court_intersects_dealer((4, phase, 10), 0, 2050, w.iter().map(|w| (w.first, w.last))).unwrap());
        }
        assert!(
            plan_units_in_protected_phases(0, 10, 128, &short, 4, 0b0101, |lo, hi, _| {
                Ok(w.iter().filter(|p| p.first <= hi && lo <= p.last).map(|p| p.last).max())
            })
            .is_err(),
            "a second simultaneous dealer cannot reuse the same 101 windows"
        );
        short[4].deadline = 1988;
        assert!(plan_units_in_protected_phases(0, 10, 128, &short, 4, 0b0101, |_, _, _| Ok(None)).is_err());
        assert!(plan_units_in_protected_phases(0, 10, 128, &signed_plan(), 4, 0b1111, |_, _, _| Ok(None)).is_err());
    }

    #[test]
    fn r12_dynamic_future_court_turn_avoids_existing_dealers_and_keeps_time_disjoint_use() {
        assert_eq!(keep_future_court_phase(4, 10, 0b1101, 0, 100, [(0, 9)]).unwrap(), (0b0101, Some(3)));
        // Earlier funded dealer already holds phase 3: reserve phase 2 instead.
        assert_eq!(keep_future_court_phase(4, 10, 0b1101, 0, 100, [(30, 39)]).unwrap(), (0b1001, Some(2)));
        assert_eq!(keep_future_court_phase(4, 10, 0b1101, 100, 200, [(30, 39)]).unwrap(), (0b0101, Some(3)));
        assert!(keep_future_court_phase(4, 10, 0b1101, 0, 100, [(0, 9), (20, 29), (30, 39)]).is_err());
        assert_eq!(keep_future_court_phase(4, 10, 0b0101, 0, 100, []).unwrap(), (0b0101, None));
        assert_eq!(keep_future_court_phase(4, 10, 0b0101, 0, 100, [(0, 9)]).unwrap(), (0b0101, None));
        assert_eq!(keep_future_court_phase(4, 10, 0b0001, 0, 100, []).unwrap(), (0b0001, None));
        assert!(keep_future_court_phase(4, 10, 0, 0, 100, []).is_err());
    }

    #[test]
    fn r12_regular_vss_windows_include_signed_cuts_pending_acceptance_and_exchange() {
        let mut stages = signed_plan();
        let ends = [1005, 1365, 1725, 2085, 2185, 2245, 2305];
        for (i, stage) in stages.iter_mut().enumerate() {
            stage.earliest = if i == 0 { 1 } else { ends[i - 1] + 1 };
            stage.deadline = ends[i];
        }
        let source = funded_vss_source_stages(0, 50, 52, 10, &stages).unwrap();
        assert_eq!((source[0].earliest, source[0].deadline), (30, 995));
        assert_eq!((source[1].earliest, source[1].deadline), (1016, 1355));
        let (mask, units) = plan_units_in_protected_phases(0, 10, 128, &source, 4, 0b0101, |_, _, _| Ok(None)).unwrap();
        assert_eq!(mask, 0b0101);
        assert_eq!(units.len(), 101);
        assert!(units.windows(2).all(|pair| pair[0].last + 10 < pair[1].first));
        for u in &units {
            let i = usize::from(u.stage);
            assert!(u.first - 10 >= stages[i].earliest && u.last + 10 <= stages[i].deadline);
            if (1..=4).contains(&i) {
                assert!(u.first - 10 > stages[i - 1].deadline);
            }
        }
        let mut invalid_terms = stages;
        invalid_terms[1].deadline = stages[0].deadline;
        assert!(funded_vss_source_stages(0, 50, 52, 10, &invalid_terms).is_err());
        assert!(funded_vss_source_stages(0, 0, u64::MAX, 10, &stages).is_err());
        let mut no_parent_room = stages;
        no_parent_room[4].deadline = no_parent_room[4].earliest + 10;
        assert!(funded_vss_source_stages(0, 50, 52, 10, &no_parent_room).is_err());
    }
}
