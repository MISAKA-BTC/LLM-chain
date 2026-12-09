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
    while b != 0 { (a, b) = (b, a % b); }
    a
}

/// Equal-width turns meet exactly when their phase residues agree modulo gcd.
/// Width changes retain the historical fail-closed behavior; no DAA conversion
/// or finite sample is used to infer that two infinite reservations are disjoint.
pub(crate) fn overlap(a: Turn, b: Turn) -> Result<bool, &'static str> {
    validate(a)?;
    validate(b)?;
    if a.2 != b.2 { return Err("incompatible Court marker calendars"); }
    let common = gcd(a.0, b.0);
    Ok(a.1 % common == b.1 % common)
}

pub(crate) fn blocked_mask(period: u8, width: u64, held: Turn) -> Result<u16, &'static str> {
    validate((period, 0, width))?;
    let mut mask = 0;
    for phase in 0..period {
        if overlap((period, phase, width), held)? { mask |= 1u16 << phase; }
    }
    Ok(mask)
}

/// Bound the common grid before allocating or searching. The adopted 4/8
/// coexistence uses eight cells; unrelated co-prime periods cannot grow work.
pub(crate) fn common_period(periods: impl IntoIterator<Item = u8>) -> Result<u8, &'static str> {
    let mut common = 1u8;
    for period in periods {
        if !(2..=16).contains(&period) { return Err("invalid Court marker period"); }
        common = (common / gcd(common, period)).checked_mul(period)
            .filter(|&n| n <= 16).ok_or("mixed Court period exceeds bounded grid")?;
    }
    if common < 2 { return Err("empty Court calendar"); }
    Ok(common)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                        let actual = (0..cycle).any(|n| n % u16::from(a) == u16::from(x)
                            && n % u16::from(b) == u16::from(y));
                        assert_eq!(overlap((a, x, 10), (b, y, 10)).unwrap(), actual);
                    }
                }
            }
        }
    }
}
