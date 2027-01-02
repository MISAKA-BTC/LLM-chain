//! RFC-0016 integer accounting, independent of the legacy whole-POSITION market.
//! The caller authenticates the coinbase source, model weights and pre-draw limits.
pub mod auction;
pub mod mdc24;
pub mod reservation;
pub mod trade;

use crate::Hash64;
use kaspa_math::Uint256;
use std::collections::BTreeMap;

pub const POSITION_ATOMS_PER_WHOLE: u128 = 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    DuplicateModel,
    ZeroWeight,
    Overflow,
    InvalidMarket,
    LiquidityDust,
    OutsideQuote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelBudget {
    // Both LP legs have this same MISAKA budget. Only the purchase leg buys POSITION.
    lp: u128,
    miner_purchase: u128,
}

impl ModelBudget {
    pub fn lp_leg(&self) -> u128 {
        self.lp
    }
    pub fn miner_purchase(&self) -> u128 {
        self.miner_purchase
    }
    pub fn purchase(&self) -> u128 {
        self.lp + self.miner_purchase
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Allocation {
    pub verification: u128,
    pub bft: u128,
    pub models: BTreeMap<Hash64, ModelBudget>,
}

// Both multiplicands fit in 128 bits. The quotient fits because weight <= total.
fn share(amount: u128, weight: u128, total: u128) -> (u128, u128) {
    let product = Uint256::from_u128(amount) * Uint256::from_u128(weight);
    let (q, r) = product.div_rem(Uint256::from_u128(total));
    (q.as_u128(), r.as_u128())
}

/// Split a filled purchase using the cash contribution of the LP purchase leg.
pub(crate) fn purchased_position_split(gross: u128, lp_cash: u128, purchase: u128) -> Result<(u128, u128), Refusal> {
    if purchase == 0 || lp_cash > purchase {
        return Err(Refusal::InvalidMarket);
    }
    let lp = share(gross, lp_cash, purchase).0;
    let miner = gross - lp;
    if lp == 0 || miner == 0 {
        return Err(Refusal::LiquidityDust);
    }
    Ok((lp, miner))
}

fn apportion(amount: u128, weights: &BTreeMap<Hash64, u128>, total: u128) -> BTreeMap<Hash64, u128> {
    let mut ranking = Vec::with_capacity(weights.len());
    let mut result = BTreeMap::new();
    let mut remaining = amount;
    for (&id, &weight) in weights {
        let (part, remainder) = share(amount, weight, total);
        remaining -= part;
        result.insert(id, part);
        ranking.push((std::cmp::Reverse(remainder), id));
    }
    ranking.sort_unstable(); // Decreasing remainder, then increasing canonical model ID.
    // The sum of fractional remainders is strictly less than the number of rows.
    for (_, id) in ranking.into_iter().take(remaining as usize) {
        *result.get_mut(&id).unwrap() += 1;
    }
    result
}

/// The source allocation and every restored single-model receipt use the
/// same integer cut. Only D absorbs the four independent floor residues.
pub(crate) fn source_legs(coinbase: u128) -> (u128, u128, ModelBudget) {
    let verification = coinbase / 20;
    let bft = coinbase / 20;
    let lp = coinbase / 5;
    let miner_purchase = coinbase - verification - bft - 2 * lp;
    (verification, bft, ModelBudget { lp, miner_purchase })
}

pub fn allocate_coinbase(coinbase: u128, max_coinbase: u128, weights: &[(Hash64, u128)]) -> Result<Allocation, Refusal> {
    if coinbase > max_coinbase {
        return Err(Refusal::OutsideQuote);
    }
    let mut total = 0u128;
    let mut unique = BTreeMap::new();
    for &(id, weight) in weights {
        if unique.insert(id, weight).is_some() {
            return Err(Refusal::DuplicateModel);
        }
        total = total.checked_add(weight).ok_or(Refusal::Overflow)?;
    }
    if total == 0 {
        return Err(Refusal::ZeroWeight);
    }
    let (verification, bft, budget) = source_legs(coinbase);
    let extra = apportion(budget.miner_purchase - 2 * budget.lp, &unique, total);
    let models = apportion(budget.lp, &unique, total)
        .into_iter()
        .map(|(id, leg)| (id, ModelBudget { lp: leg, miner_purchase: 2 * leg + extra[&id] }))
        .collect();
    Ok(Allocation { verification, bft, models })
}

/// Split an already authenticated service pool in the committed seat order.
pub(crate) fn service_payments<T: Copy>(recipients: &[T], total: u64) -> impl Iterator<Item = (T, u64)> + '_ {
    let seats = recipients.len() as u64;
    recipients
        .iter()
        .copied()
        .enumerate()
        .map(move |(i, recipient)| (recipient, total / seats + u64::from((i as u64) < total % seats)))
}

/// All POSITION fields count atoms (100,000,000 atoms per POSITION).
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct MarketAmounts {
    pub virtual_cash: u128,
    pub real_cash: u128,
    pub seed_floor: u128,
    pub inventory: u128,
    pub holders: u128,
    pub retired: u128,
    pub issued: u128,
}

#[derive(Clone, Copy)]
pub struct QuoteLimits {
    pub max_purchase: u128,
    pub max_lp_cash: u128,
    pub min_miner_atoms: u128,
    pub max_gross_atoms: u128,
    pub max_lp_atoms: u128,
    pub expected_gross_atoms: Option<u128>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MarketQuote {
    pub gross_atoms: u128,
    pub lp_atoms: u128,
    pub miner_atoms: u128,
    pub after: MarketAmounts,
}

impl MarketAmounts {
    pub fn at_registration() -> Self {
        let issued = u128::from(super::PALW_MODEL_POSITION_SUPPLY_V1) * POSITION_ATOMS_PER_WHOLE;
        Self {
            virtual_cash: u128::from(super::PALW_MODEL_MARKET_VIRTUAL_SOMPI_V2),
            real_cash: 0,
            seed_floor: 0,
            inventory: issued,
            holders: 0,
            retired: 0,
            issued,
        }
    }

    /// Verify cash and POSITION supply before using the effective reserve.
    pub fn effective_reserve(&self) -> Result<u128, Refusal> {
        let x = self.virtual_cash.checked_add(self.real_cash).ok_or(Refusal::Overflow)?;
        let supply = self.inventory.checked_add(self.holders).and_then(|n| n.checked_add(self.retired)).ok_or(Refusal::Overflow)?;
        if x == 0 || self.inventory == 0 || self.real_cash < self.seed_floor || supply != self.issued {
            return Err(Refusal::InvalidMarket);
        }
        Ok(x)
    }

    /// A zero allocation creates no market receipt. A failed quote changes no balances.
    pub fn quote(&self, budget: ModelBudget, limits: QuoteLimits) -> Result<Option<MarketQuote>, Refusal> {
        let purchase = budget.purchase();
        if purchase == 0 {
            return Ok(None);
        }
        let x = self.effective_reserve()?;
        if purchase > limits.max_purchase || budget.lp > limits.max_lp_cash {
            return Err(Refusal::OutsideQuote);
        }
        let buy_x = x.checked_add(purchase).ok_or(Refusal::Overflow)?;
        // U - ceil(X*U/(X+B)) = floor(U*B/(X+B)).
        let gross = share(self.inventory, purchase, buy_x).0;
        let (lp_atoms, miner_atoms) = purchased_position_split(gross, budget.lp, purchase)?;
        if gross > limits.max_gross_atoms
            || miner_atoms < limits.min_miner_atoms
            || lp_atoms > limits.max_lp_atoms
            || limits.expected_gross_atoms.is_some_and(|expected| expected != gross)
        {
            return Err(Refusal::OutsideQuote);
        }
        let after = Self {
            real_cash: self.real_cash.checked_add(purchase).and_then(|n| n.checked_add(budget.lp)).ok_or(Refusal::Overflow)?,
            inventory: self.inventory - miner_atoms,
            holders: self.holders.checked_add(miner_atoms).ok_or(Refusal::Overflow)?,
            ..*self
        };
        after.effective_reserve()?;
        Ok(Some(MarketQuote { gross_atoms: gross, lp_atoms, miner_atoms, after }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    const LIMITS: QuoteLimits = QuoteLimits {
        max_purchase: u128::MAX,
        max_lp_cash: u128::MAX,
        min_miner_atoms: 0,
        max_gross_atoms: u128::MAX,
        max_lp_atoms: u128::MAX,
        expected_gross_atoms: None,
    };

    #[test]
    fn service_remainder_follows_committed_seat_order() {
        let seats = [9, 3, 7];
        assert_eq!(service_payments(&seats, 11).collect::<Vec<_>>(), [(9, 4), (3, 4), (7, 3)]);
        assert_eq!(service_payments(&seats, 1).collect::<Vec<_>>(), [(9, 1), (3, 0), (7, 0)]);
    }

    #[test]
    fn every_source_residue_balances_before_model_and_service_rounding() {
        let weights = [(id(3), 2), (id(1), 3), (id(2), 2)];
        for c in (0u128..=101).chain([u64::MAX as u128, u128::MAX]) {
            let a = allocate_coinbase(c, c, &weights).unwrap();
            assert_eq!((a.verification, a.bft), (c / 20, c / 20));
            assert_eq!(a.models.values().map(|m| m.lp_leg()).sum::<u128>(), c / 5);
            let cash = a.models.values().map(|m| m.lp_leg() + m.purchase()).sum::<u128>();
            assert_eq!(cash + a.verification + a.bft, c);
            for budget in a.models.values() {
                assert!(budget.miner_purchase() >= 2 * budget.lp_leg());
                if budget.purchase() == 0 {
                    assert_eq!(MarketAmounts::at_registration().quote(*budget, LIMITS).unwrap(), None);
                }
            }
            if let Ok(pool) = u64::try_from(a.verification) {
                // A repeated recipient may own two authenticated seats.
                let seats = [id(7), id(8), id(7)];
                let rows = service_payments(&seats, pool).collect::<Vec<_>>();
                assert_eq!(rows.iter().map(|(_, n)| *n).sum::<u64>(), pool);
                assert_eq!(rows[0].1, pool / 3 + u64::from(pool % 3 != 0));
                assert_eq!(rows[2].1, pool / 3);
            }
        }
    }

    #[test]
    fn coupled_models_use_the_same_lp_allocation_and_canonical_ties() {
        let weights = [(id(1), 1), (id(2), 4), (id(3), 4), (id(4), 4)];
        let a = allocate_coinbase(21, 21, &weights).unwrap();
        assert_eq!((a.bft, a.verification), (1, 1));
        for (i, expected) in [2, 3, 3, 3].into_iter().enumerate() {
            let b = a.models[&weights[i].0];
            assert_eq!((b.miner_purchase(), b.lp_leg()), (expected, 1));
        }
        let mut reversed = weights;
        reversed.reverse();
        assert_eq!(allocate_coinbase(21, 21, &reversed).unwrap(), a);
        assert_eq!(allocate_coinbase(21, 20, &weights), Err(Refusal::OutsideQuote));
        assert_eq!(allocate_coinbase(0, 0, &[(id(1), 0)]), Err(Refusal::ZeroWeight));
        assert_eq!(allocate_coinbase(0, 0, &[(id(1), 1), (id(1), 0)]), Err(Refusal::DuplicateModel));
        assert_eq!(allocate_coinbase(0, 0, &[(id(1), u128::MAX), (id(2), 1)]), Err(Refusal::Overflow));
        let max = allocate_coinbase(u128::MAX, u128::MAX, &[(id(1), u128::MAX - 1), (id(2), 1)]).unwrap();
        assert_eq!(max.models.values().map(|b| b.purchase() + b.lp_leg()).sum::<u128>() + max.bft + max.verification, u128::MAX);
        let ties = allocate_coinbase(5, 5, &[(id(2), 1), (id(1), 1)]).unwrap();
        assert_eq!((ties.models[&id(1)].lp_leg(), ties.models[&id(2)].lp_leg()), (1, 0));
    }
    #[test]
    fn quote_matches_reference_grid_and_conserves_assets() {
        let mut counts = [0; 3];
        for c in 0..=32 {
            let budget = allocate_coinbase(c, c, &[(id(1), 1)]).unwrap().models[&id(1)];
            for x in 1..=12 {
                for inventory in 1..=20 {
                    let market = MarketAmounts {
                        virtual_cash: x,
                        real_cash: 0,
                        seed_floor: 0,
                        inventory,
                        holders: 0,
                        retired: 0,
                        issued: inventory,
                    };
                    let quote = market.quote(budget, LIMITS);
                    let buy = budget.purchase();
                    let gross = inventory - (x * inventory).div_ceil(x + buy);
                    let lp = if buy == 0 { 0 } else { gross * budget.lp_leg() / buy };
                    if c == 0 {
                        assert_eq!(quote, Ok(None));
                        counts[0] += 1;
                    } else if lp == 0 || lp == gross {
                        assert_eq!(quote, Err(Refusal::LiquidityDust));
                        counts[1] += 1;
                    } else {
                        let q = quote.unwrap().unwrap();
                        assert_eq!((q.gross_atoms, q.lp_atoms, q.miner_atoms), (gross, lp, gross - lp));
                        assert_eq!(q.after.holders, gross - lp);
                        assert_eq!(q.after.inventory + q.after.holders, inventory);
                        assert_eq!(q.after.real_cash, buy + budget.lp_leg());
                        counts[2] += 1;
                    }
                }
            }
        }
        assert_eq!(counts, [240, 3355, 4325]);
    }
    #[test]
    fn quote_checks_limits_seed_supply_and_effective_reserve() {
        let b = allocate_coinbase(100, 100, &[(id(1), 1)]).unwrap().models[&id(1)];
        let m = MarketAmounts { virtual_cash: 5, real_cash: 5, seed_floor: 5, inventory: 100, holders: 1, retired: 2, issued: 103 };
        let q = m.quote(b, LIMITS).unwrap().unwrap();
        assert_eq!((q.gross_atoms, q.miner_atoms, q.lp_atoms), (87, 63, 24));
        for l in [
            QuoteLimits { max_purchase: 69, ..LIMITS },
            QuoteLimits { max_lp_cash: 19, ..LIMITS },
            QuoteLimits { min_miner_atoms: 64, ..LIMITS },
            QuoteLimits { max_gross_atoms: 86, ..LIMITS },
            QuoteLimits { max_lp_atoms: 23, ..LIMITS },
            QuoteLimits { expected_gross_atoms: Some(88), ..LIMITS },
        ] {
            assert_eq!(m.quote(b, l), Err(Refusal::OutsideQuote));
        }
        assert_eq!(MarketAmounts { seed_floor: 6, ..m }.quote(b, LIMITS), Err(Refusal::InvalidMarket));
        assert_eq!(MarketAmounts { issued: 104, ..m }.quote(b, LIMITS), Err(Refusal::InvalidMarket));
        let large = MarketAmounts {
            virtual_cash: u128::MAX - 75,
            real_cash: 0,
            seed_floor: 0,
            inventory: u128::MAX,
            holders: 0,
            retired: 0,
            issued: u128::MAX,
        };
        assert_eq!(large.quote(b, LIMITS), Err(Refusal::Overflow));
    }
}
