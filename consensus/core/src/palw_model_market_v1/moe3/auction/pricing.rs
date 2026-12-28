//! RFC-0016 §11.7.3. All prices and limits are integral ticks. This is
//! independent of the legacy listing configuration and internal purchases.
use super::{listing::Policy, *};

impl Policy {
    fn inward(rules: Rules, k: u32, width: u32) -> Result<(u32, u32), Refusal> {
        if k == 0 || k > rules.max_tick {
            return Err(OutsideQuote);
        }
        let product = |n: u32| u64::from(k).checked_mul(u64::from(n)).ok_or(Overflow);
        let low = product(100 - width)?.div_ceil(100).max(1);
        let high = (product(100 + width)? / 100).min(u64::from(rules.max_tick));
        Ok((u32::try_from(low).map_err(|_| Overflow)?, u32::try_from(high).map_err(|_| Overflow)?))
    }

    pub(crate) fn with_reference(self, rules: Rules, reference: u32) -> Result<Self, Refusal> {
        let (low, high) = Self::inward(rules, reference, 5)?;
        let policy = Self { reference, low, high, max_matches: self.max_matches };
        if !policy.valid(rules) {
            return Err(InvalidMarket);
        }
        Ok(policy)
    }

    pub(crate) fn opening_band(self, rules: Rules, x: u128, u: u128) -> Result<Self, Refusal> {
        rules.validate()?;
        if u == 0 || x == 0 {
            return Err(InvalidMarket);
        }
        // Exact: both factors fit u128. Compare the remainder to its
        // complement to round halves down without doubling the numerator.
        let divisor = wide(95, u);
        let (q, r) = wide(x, rules.lot_atoms).div_rem(divisor);
        let tick = if q >= Uint256::from_u128(rules.max_tick.into()) {
            rules.max_tick
        } else {
            (q.as_u64() as u32).checked_add(u32::from(r > divisor - r)).ok_or(Overflow)?.max(1)
        };
        self.with_reference(rules, tick)
    }

    pub(crate) fn next_band(self, rules: Rules, tick: u32) -> Result<Self, Refusal> {
        if !(1..=rules.max_tick).contains(&tick) {
            return Err(OutsideQuote);
        }
        let (low, high) = Self::inward(rules, self.reference, 2)?;
        self.with_reference(rules, tick.clamp(low, high))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RULES: Rules = Rules { lot_atoms: 1, max_tick: u32::MAX, max_orders: 8, max_lots: 10 };
    const BASE: Policy = Policy { reference: 1, low: 1, high: 1, max_matches: 4 };

    #[test]
    fn first_reference_rounds_half_down_then_clamps_with_wide_products() {
        let k = |x, u| BASE.opening_band(RULES, x, u).unwrap().reference;
        assert_eq!(k(1, u128::MAX), 1);
        assert_eq!(k(201 * 95 - 1, 2), 100);
        assert_eq!(k(201 * 95, 2), 100);
        assert_eq!(k(201 * 95 + 1, 2), 101);
        assert!(BASE.opening_band(RULES, 1, 0).is_err());
        let wide_lot = Rules { lot_atoms: u128::MAX, max_lots: 1, ..RULES };
        assert_eq!(BASE.opening_band(wide_lot, 9500, u128::MAX).unwrap().reference, 100);
        assert_eq!(BASE.opening_band(wide_lot, u128::MAX, 1).unwrap().reference, u32::MAX);
    }

    #[test]
    fn price_band_and_step_round_inward_without_widening_on_repeated_limits() {
        let p = BASE.with_reference(RULES, 101).unwrap();
        assert_eq!((p.low, p.high), (96, 106));
        assert_eq!(p.next_band(RULES, 106).unwrap().reference, 103);
        assert_eq!(p.next_band(RULES, 96).unwrap().reference, 99);
        let mut stuck = BASE.with_reference(RULES, 49).unwrap();
        for _ in 0..40 {
            stuck = stuck.next_band(RULES, stuck.high).unwrap();
        }
        assert_eq!((stuck.low, stuck.reference, stuck.high), (47, 49, 51));
        let top = BASE.with_reference(RULES, u32::MAX).unwrap();
        assert_eq!(top.high, u32::MAX);
        assert_eq!(top.next_band(RULES, u32::MAX).unwrap(), top);
    }
}
