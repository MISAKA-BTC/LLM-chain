//! Relations between immutable periodic reservations on the same native DAA grid.
//! A wider period does not renumber an older phase or release its other turns.

type Turn = (u8, u8, u64);

fn validate((period, phase, width): Turn) -> Result<(), &'static str> {
    if !(2..=16).contains(&period) || phase >= period || width == 0 {
        return Err("invalid Court marker period, phase or width");
    }
    Ok(())
}

fn gcd(mut a: u8, mut b: u8) -> u8 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Compare the two immutable, zero-origin reservations over their actual common
/// inclusive DAA interval. Scan buckets of the slower recurring turn and jump
/// directly to the next bucket of the other turn. A whole joint period is
/// sufficient even when an unresolved obligation holds through u64::MAX.
pub(crate) fn overlap_in_range(a: Turn, b: Turn, first: u64, last: u64, work: &mut usize) -> Result<bool, &'static str> {
    validate(a)?;
    validate(b)?;
    if first > last {
        return Err("reversed Court reservation interval");
    }
    let cycle = |t: Turn| u128::from(t.0) * u128::from(t.2);
    let (slow, fast) = if cycle(a) >= cycle(b) { (a, b) } else { (b, a) };
    let (span, step) = (cycle(slow), cycle(fast));
    let (mut x, mut y) = (span, step);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    let from = u128::from(first);
    let through = (span / x)
        .checked_mul(step)
        .and_then(|joint| from.checked_add(joint - 1))
        .map_or(u128::from(last), |end| end.min(u128::from(last)));
    let next = |at: u128, (period, phase, width): Turn| {
        let (period, phase, width) = (u128::from(period), u128::from(phase), u128::from(width));
        let bucket = at / width;
        let distance = (period + phase - bucket % period) % period;
        if distance == 0 { at } else { (bucket + distance) * width }
    };
    let mut at = from;
    loop {
        *work = work.checked_sub(1).ok_or("public Court phase search bound exceeded")?;
        let start = next(at, slow);
        if start > through {
            return Ok(false);
        }
        // Arithmetic is wider than DAA. Nothing beyond 'through' is reserved.
        let end = ((start / u128::from(slow.2)) + 1) * u128::from(slow.2) - 1;
        if next(start, fast) <= end.min(through) {
            return Ok(true);
        }
        if end >= through {
            return Ok(false);
        }
        at = end + 1;
    }
}

pub(crate) fn available_in_range(period: u8, width: u64, first: u64, last: u64, work: &mut usize) -> Result<u16, &'static str> {
    validate((period, 0, width))?;
    let mut mask = 0;
    for phase in 0..period {
        let turn = (period, phase, width);
        if overlap_in_range(turn, turn, first, last, work)? {
            mask |= 1u16 << phase;
        }
    }
    Ok(mask)
}

pub(crate) fn subtract_occupied(
    mask: &mut u16,
    period: u8,
    width: u64,
    held: Turn,
    first: u64,
    last: u64,
    work: &mut usize,
) -> Result<(), &'static str> {
    validate((period, 0, width))?;
    for phase in 0..period {
        let bit = 1u16 << phase;
        if *mask & bit != 0 && overlap_in_range((period, phase, width), held, first, last, work)? {
            *mask &= !bit;
        }
    }
    Ok(())
}

/// A mixed batch receives one joint plan before any slot is installed. On V2
/// the bit number belongs to each slot's own width; only DAA intersections
/// consume one another's opportunities. Keep the earlier opposite-pair
/// preference, then try the unprotected layout just as the four-phase owner did.
pub(crate) fn match_public_batch(
    first: u64,
    slots: &[(u8, u64, u64, u16)],
    public: (u8, u64),
    free: u16,
    work: &mut usize,
) -> Result<Vec<u8>, &'static str> {
    fn place(
        first: u64,
        slots: &[(u8, u64, u64, u16)],
        used: &mut Vec<(Turn, u64)>,
        phases: &mut Vec<u8>,
        work: &mut usize,
    ) -> Result<bool, &'static str> {
        let Some(&(period, width, last, mask)) = slots.get(phases.len()) else { return Ok(true) };
        for phase in 0..period {
            if mask & (1u16 << phase) == 0 {
                continue;
            }
            *work = work.checked_sub(1).ok_or("public Court phase search bound exceeded")?;
            let turn = (period, phase, width);
            let mut conflict = false;
            for &(old, end) in used.iter() {
                if overlap_in_range(old, turn, first, last.min(end), work)? {
                    conflict = true;
                    break;
                }
            }
            if conflict {
                continue;
            }
            phases.push(phase);
            used.push((turn, last));
            if place(first, slots, used, phases, work)? {
                return Ok(true);
            }
            used.pop();
            phases.pop();
        }
        Ok(false)
    }
    validate((public.0, 0, public.1))?;
    if slots.is_empty() || slots.len() > 16 || public.0 != 4 {
        return Err("invalid public Court batch");
    }
    for &(p, w, last, _) in slots {
        validate((p, 0, w))?;
        if last < first {
            return Err("invalid public Court horizon");
        }
    }
    for protected in [0b0101u16, 0b1010, 0] {
        if free & protected != protected {
            continue;
        }
        let mut used = Vec::new();
        let mut phases = Vec::new();
        for phase in 0..public.0 {
            if protected & (1u16 << phase) != 0 {
                used.push(((public.0, phase, public.1), u64::MAX));
            }
        }
        if place(first, slots, &mut used, &mut phases, work)? {
            return Ok(phases);
        }
    }
    Err("no distinct Court phases meet all slot deadlines")
}

/// Equal-width turns meet exactly when their phase residues agree modulo gcd.
/// Width changes retain the historical fail-closed behavior; no DAA conversion
/// or finite sample is used to infer that two infinite reservations are disjoint.
pub(crate) fn overlap(a: Turn, b: Turn) -> Result<bool, &'static str> {
    validate(a)?;
    validate(b)?;
    if a.2 != b.2 {
        return Err("incompatible Court marker calendars");
    }
    let common = gcd(a.0, b.0);
    Ok(a.1 % common == b.1 % common)
}

pub(crate) fn blocked_mask(period: u8, width: u64, held: Turn) -> Result<u16, &'static str> {
    validate((period, 0, width))?;
    let mut mask = 0;
    for phase in 0..period {
        if overlap((period, phase, width), held)? {
            mask |= 1u16 << phase;
        }
    }
    Ok(mask)
}

/// Bound the common grid before allocating or searching. The adopted 4/8
/// coexistence uses eight cells; unrelated co-prime periods cannot grow work.
pub(crate) fn common_period(periods: impl IntoIterator<Item = u8>) -> Result<u8, &'static str> {
    let mut common = 1u8;
    for period in periods {
        if !(2..=16).contains(&period) {
            return Err("invalid Court marker period");
        }
        common = (common / gcd(common, period))
            .checked_mul(period)
            .filter(|&n| n <= 16)
            .ok_or("mixed Court period exceeds bounded grid")?;
    }
    if common < 2 {
        return Err("empty Court calendar");
    }
    Ok(common)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_batch_uses_coordinates_and_one_budget_across_backtracking() {
        let slots = [(4, 10, 219, 1 << 1), (4, 180, 219, 1 << 1)];
        assert!(match_public_batch(179, &slots, (4, 180), 0, &mut 65_536).is_err());
        let different_deadlines = [(4, 10, 175, 1 << 1), (4, 180, 219, 1 << 1)];
        assert_eq!(match_public_batch(169, &different_deadlines, (4, 180), 0, &mut 65_536), Ok(vec![1, 1]));
        assert!(match_public_batch(169, &different_deadlines, (4, 180), 0, &mut 1).is_err());
    }

    #[test]
    fn mixed_widths_compare_interior_daa_and_signed_endpoints_with_one_budget() {
        let old = (4, 1, 10);
        let public = (4, 1, 180);
        let mut work = 65_536;
        assert!(!overlap_in_range(old, public, 179, 209, &mut work).unwrap());
        assert!(overlap_in_range(old, public, 179, 220, &mut work).unwrap()); // 210..=219 only
        assert!(overlap_in_range(old, public, 219, 219, &mut work).unwrap());
        assert!(!overlap_in_range(old, public, 220, 220, &mut work).unwrap());
        let mut mask = 15;
        subtract_occupied(&mut mask, 4, 180, old, 0, 179, &mut work).unwrap();
        assert_eq!(mask, 0b1110);
        assert!(work < 65_536);
        assert!(overlap_in_range(old, public, 210, 210, &mut 0).is_err());
        assert!(!overlap_in_range((4, 0, 180), (4, 2, 180), 0, u64::MAX, &mut work).unwrap());
        assert!(overlap_in_range((2, 1, u64::MAX), (4, 1, u64::MAX), u64::MAX, u64::MAX, &mut work).unwrap());
    }

    #[test]
    fn exact_mixed_range_matches_native_daa_predicates() {
        for a in [(2, 0, 1), (3, 1, 2), (4, 2, 5), (4, 1, 10)] {
            for b in [(2, 1, 3), (3, 2, 6), (4, 1, 8), (4, 3, 10)] {
                for first in 0..61 {
                    for last in first..65 {
                        let covers = |(p, phase, w): Turn, d| d / w % u64::from(p) == u64::from(phase);
                        let direct = (first..=last).any(|d| covers(a, d) && covers(b, d));
                        assert_eq!(overlap_in_range(a, b, first, last, &mut 65_536).unwrap(), direct);
                    }
                }
            }
        }
    }

    #[test]
    fn old_four_phase_owns_both_residues_of_new_eight_phase() {
        assert_eq!(blocked_mask(8, 10, (4, 1, 10)).unwrap(), 0b0010_0010);
        assert_eq!(blocked_mask(4, 10, (8, 5, 10)).unwrap(), 0b0010);
        assert!(!overlap((8, 1, 10), (8, 5, 10)).unwrap());
        assert!(overlap((4, 1, 10), (8, 5, 10)).unwrap());
        assert!(!overlap((4, 1, 10), (8, 3, 10)).unwrap());
        assert!(overlap((4, 1, 10), (8, 3, 11)).is_err());
        assert_eq!(common_period([4, 8, 4]).unwrap(), 8);
        assert!(common_period([7, 8]).is_err());
    }

    #[test]
    fn congruence_matches_complete_finite_cycles_for_every_native_period() {
        for a in 2u8..=16 {
            for b in 2u8..=16 {
                let cycle = u16::from(a / gcd(a, b)) * u16::from(b);
                for x in 0..a {
                    for y in 0..b {
                        let actual = (0..cycle).any(|n| n % u16::from(a) == u16::from(x) && n % u16::from(b) == u16::from(y));
                        assert_eq!(overlap((a, x, 10), (b, y, 10)).unwrap(), actual);
                    }
                }
            }
        }
    }
}
