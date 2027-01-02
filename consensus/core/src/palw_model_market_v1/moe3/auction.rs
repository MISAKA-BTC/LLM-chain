//! RFC-0016 §11. Pure integer clearing. Inputs are ordered by consensus ID,
//! never by arrival. The caller owns authentication, escrow and the journal.
use super::{MarketAmounts, Refusal, share, trade::Creator};
use crate::Hash64;
use Refusal::{InvalidMarket, OutsideQuote, Overflow};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_math::Uint256;
use std::{cmp::Reverse, collections::BTreeMap};

mod engine;
mod pricing;
pub mod listing;
pub mod clob;
pub const PERIOD_MS: u64 = 360_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct Rules {
    pub lot_atoms: u128,
    pub max_tick: u32,
    pub max_orders: u32,
    pub max_lots: u64,
}

impl Rules {
    pub fn validate(self) -> Result<(), Refusal> {
        if self.lot_atoms == 0
            || self.max_tick == 0
            || self.max_orders == 0
            || self.max_lots == 0
            || self.lot_atoms.checked_mul(self.max_lots.into()).is_none()
            || self
                .max_lots
                .checked_mul(u64::from(self.max_tick) * 100)
                .is_none()
        {
            return Err(InvalidMarket);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Limit {
    pub owner: Hash64,
    pub side: Side,
    pub lots: u64,
    pub tick: u32,
    pub expires_ms: u64,
    pub max_fee: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Assets {
    pub sompi: u64,
    pub atoms: u128,
}

impl Limit {
    pub fn reservation(self, rules: Rules) -> Result<Assets, Refusal> {
        rules.validate()?;
        if self.tick == 0
            || self.tick > rules.max_tick
            || self.lots == 0
            || self.lots > rules.max_lots
        {
            return Err(OutsideQuote);
        }
        Ok(match self.side {
            Side::Buy => Assets {
                sompi: self.lots * 100 * u64::from(self.tick),
                atoms: 0,
            },
            Side::Sell => Assets {
                sompi: 0,
                atoms: u128::from(self.lots) * rules.lot_atoms,
            },
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize)]
pub struct Book {
    pub model: Hash64,
    pub period: u64,
    pub rules: Rules,
    orders: BTreeMap<Hash64, Limit>,
    #[borsh(skip)]
    depth: engine::Depth,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Fill {
    pub lots: u64,
    pub release: Assets,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clearing {
    pub tick: Option<u32>,
    pub price: u64,
    pub matched: u64,
    pub pool_lots: u64,
    pub fills: BTreeMap<Hash64, Fill>,
    /// Net cash or atoms due in addition to released reservations.
    pub proceeds: BTreeMap<Hash64, Assets>,
    pub burn: u64,
    pub creator: u64,
    pub after: MarketAmounts,
}

#[derive(Clone, Copy)]
struct Candidate {
    tick: u32,
    p: u64,
    m: u64,
    n: u64,
    sells: bool,
    gap: Uint256,
}

fn wide(x: u128, y: u128) -> Uint256 {
    Uint256::from_u128(x) * Uint256::from_u128(y)
}

fn quote(
    market: MarketAmounts,
    lot: u128,
    tick: u32,
    creator: Creator,
    d: u64,
    s: u64,
) -> Result<Candidate, Refusal> {
    let x = market.effective_reserve()?;
    let u = market.inventory;
    let p = u64::from(tick) * creator.fees(100).net;
    let xl = wide(x, lot);
    let pu = wide(p.into(), u);
    let gap = if pu >= xl { pu - xl } else { xl - pu };
    let sells = d > s;
    let mut hi = d.abs_diff(s);
    if sells {
        hi = hi.min(u64::try_from((u - 1) / lot).unwrap_or(u64::MAX));
    } else {
        hi = hi.min(
            u64::try_from((market.real_cash - market.seed_floor) / u128::from(p))
                .unwrap_or(u64::MAX),
        );
    }
    // For n>0 divide the constant-product inequality by n. The predicate
    // is monotone and the full products fit in 256 bits.
    let mut lo = 0;
    while lo < hi {
        let n = lo + (hi - lo).div_ceil(2);
        let atoms = u128::from(n).checked_mul(lot).ok_or(Overflow)?;
        let allowed = if sells {
            wide(p.into(), u - atoms) >= xl
        } else {
            u.checked_add(atoms)
                .is_some_and(|v| wide(p.into(), v) <= xl)
        };
        if allowed { lo = n } else { hi = n - 1 }
    }
    Ok(Candidate {
        tick,
        p,
        m: d.min(s),
        n: lo,
        sells,
        gap,
    })
}

type Levels = BTreeMap<u32, BTreeMap<Hash64, Vec<(Hash64, u64)>>>;

fn allocate(
    levels: Levels,
    mut left: u64,
    fills: &mut BTreeMap<Hash64, Fill>,
) -> Result<(), Refusal> {
    for owners in levels.into_values() {
        if left == 0 {
            break;
        }
        let total: u64 = owners.values().flatten().map(|o| o.1).sum();
        let take = left.min(total);
        let mut residual = take;
        let mut quotas = Vec::new();
        for (owner, orders) in owners {
            let lots: u64 = orders.iter().map(|o| o.1).sum();
            let (q, rem) = share(take.into(), lots.into(), total.into());
            residual -= q as u64;
            quotas.push((Reverse(rem), owner, q as u64, orders));
        }
        quotas.sort_unstable_by_key(|r| (r.0, r.1));
        for (_, _, mut q, orders) in quotas {
            if residual > 0 {
                q += 1;
                residual -= 1
            }
            for (id, size) in orders {
                let filled = q.min(size);
                fills.get_mut(&id).ok_or(InvalidMarket)?.lots = filled;
                q -= filled;
            }
            if q != 0 {
                return Err(InvalidMarket);
            }
        }
        if residual != 0 {
            return Err(InvalidMarket);
        }
        left -= take;
    }
    if left != 0 {
        return Err(InvalidMarket);
    }
    Ok(())
}

impl Limit {
    pub(crate) fn checked(self, rules: Rules, creator: Creator) -> Result<Assets, Refusal> {
        let order = self;
        let reserve = self.reservation(rules)?;
        let max_gross = match order.side {
            Side::Buy => reserve.sompi,
            Side::Sell => order.lots * u64::from(rules.max_tick) * creator.fees(100).net,
        };
        let fees = creator.fees(max_gross);
        // Round each leg up for the worst marginal share of an aggregated sell.
        let margin = if order.side == Side::Sell {
            u64::from(max_gross % 20 != 0)
                + u64::from(creator == Creator::LegacyRegistered && max_gross % 100 != 0)
        } else {
            0
        };
        if fees.burn + fees.registrant + margin > order.max_fee {
            return Err(OutsideQuote);
        }
        Ok(reserve)
    }
}

impl Book {
    pub fn open(model: Hash64, elapsed_ms: u64, rules: Rules) -> Result<Self, Refusal> {
        rules.validate()?;
        Ok(Self {
            model,
            period: elapsed_ms / PERIOD_MS,
            rules,
            orders: BTreeMap::new(),
            depth: Default::default(),
        })
    }

    pub(crate) fn totals(&self) -> &BTreeMap<u32, (u64, u64)> {
        &self.depth.prices
    }

    pub fn orders(&self) -> &BTreeMap<Hash64, Limit> {
        &self.orders
    }

    /// The caller debits exactly these assets and the order row atomically.
    /// Require a fee ceiling sufficient at every executable price so that
    /// fee exclusions cannot recursively change the winning tick.
    pub fn admit(
        &mut self,
        ms: u64,
        id: Hash64,
        order: Limit,
        creator: Creator,
    ) -> Result<Assets, Refusal> {
        self.admit_timed(ms, id, order, creator, PERIOD_MS)
    }

    fn admit_timed(&mut self, ms: u64, id: Hash64, order: Limit, creator: Creator, period_ms: u64) -> Result<Assets, Refusal> {
        let reserve = order.checked(self.rules, creator)?;
        if ms / period_ms != self.period
            || order.expires_ms < ms
            || self.orders.contains_key(&id)
            || self.orders.len() >= self.rules.max_orders as usize
        {
            return Err(OutsideQuote);
        }
        self.depth.add(order, self.rules)?;
        self.orders.insert(id, order);
        Ok(reserve)
    }

    pub fn cancel(&mut self, ms: u64, id: Hash64, owner: Hash64) -> Result<Assets, Refusal> {
        if ms / PERIOD_MS != self.period {return Err(OutsideQuote);}
        self.cancel_owner(id,owner)
    }

    fn cancel_owner(&mut self, id: Hash64, owner: Hash64) -> Result<Assets, Refusal> {
        let order = self.orders.get(&id).ok_or(OutsideQuote)?;
        if order.owner != owner {
            return Err(OutsideQuote);
        }
        let release = order.reservation(self.rules)?;
        self.depth.remove(*order);
        self.orders.remove(&id);
        Ok(release)
    }

    /// Verify a restored book and allocate one common price before advancing
    /// the period. Expired/ineligible rows still get release entries.
    pub fn clear(
        &self,
        ms: u64,
        market: MarketAmounts,
        creator: Creator,
        eligible: impl Fn(Hash64) -> bool,
    ) -> Result<Clearing, Refusal> {
        self.clear_orders(ms, market, creator, |_, owner| eligible(owner))
    }

    pub fn clear_orders(
        &self,
        ms: u64,
        market: MarketAmounts,
        creator: Creator,
        eligible: impl Fn(Hash64, Hash64) -> bool,
    ) -> Result<Clearing, Refusal> {
        self.clear_timed(ms, market, creator, eligible, PERIOD_MS, 1, self.rules.max_tick)
    }

    fn clear_timed(
        &self, ms: u64, market: MarketAmounts, creator: Creator,
        eligible: impl Fn(Hash64, Hash64) -> bool, period_ms: u64, low: u32, high: u32,
    ) -> Result<Clearing, Refusal> {
        let start = self.period.checked_mul(period_ms).ok_or(Overflow)?;
        let end = start.checked_add(period_ms).ok_or(Overflow)?;
        if ms < end {
            return Err(OutsideQuote);
        }
        market.effective_reserve()?;
        self.rules.validate()?;
        let mut fills = BTreeMap::new();
        let mut levels = [Levels::new(), Levels::new()];
        let mut changes = self.depth.prices.clone();
        for (&id, &o) in &self.orders {
            let release = o.checked(self.rules, creator)?;
            if o.expires_ms < start {
                return Err(OutsideQuote);
            }
            fills.insert(id, Fill { lots: 0, release });
            if o.expires_ms < ms || !eligible(id, o.owner) {
                let level = changes.get_mut(&o.tick).ok_or(InvalidMarket)?;
                match o.side {
                    Side::Buy => level.0 -= o.lots,
                    Side::Sell => level.1 -= o.lots,
                }
                if *level == (0, 0) {
                    changes.remove(&o.tick);
                }
                continue;
            }
            let (side, rank) = match o.side {
                Side::Buy => (0, u32::MAX - o.tick),
                Side::Sell => (1, o.tick),
            };
            levels[side]
                .entry(rank)
                .or_default()
                .entry(o.owner)
                .or_default()
                .push((id, o.lots));
        }
        let mut out = Clearing {
            tick: None,
            price: 0,
            matched: 0,
            pool_lots: 0,
            fills,
            proceeds: BTreeMap::new(),
            burn: 0,
            creator: 0,
            after: market,
        };
        if changes.is_empty() {
            return Ok(out);
        }
        let c = engine::select_band(market, self.rules, creator, &changes, low, high)?;
        if c.m + c.n == 0 {
            return Ok(out);
        }
        out.tick = Some(c.tick);
        out.price = c.p;
        out.matched = c.m;
        out.pool_lots = c.n;
        let [buy, sell] = levels;
        allocate(buy, c.m + if c.sells { c.n } else { 0 }, &mut out.fills)?;
        allocate(sell, c.m + if c.sells { 0 } else { c.n }, &mut out.fills)?;
        let mut sellers = BTreeMap::<Hash64, u64>::new();
        let (mut paid, mut received, mut bought, mut delivered) = (0u64, 0u64, 0u128, 0u128);
        for (id, f) in &mut out.fills {
            if f.lots == 0 {
                continue;
            }
            let order = self.orders[id];
            let atoms = u128::from(f.lots) * self.rules.lot_atoms;
            match order.side {
                Side::Buy => {
                    if c.tick > order.tick {
                        return Err(OutsideQuote);
                    }
                    let gross = f.lots * 100 * u64::from(c.tick);
                    f.release.sompi -= gross;
                    let fee = creator.fees(gross);
                    out.burn += fee.burn;
                    out.creator += fee.registrant;
                    out.proceeds.entry(order.owner).or_default().atoms += atoms;
                    paid += gross;
                    bought += atoms;
                }
                Side::Sell => {
                    if c.tick < order.tick {
                        return Err(OutsideQuote);
                    }
                    f.release.atoms -= atoms;
                    *sellers.entry(order.owner).or_default() += f.lots * c.p;
                    delivered += atoms;
                }
            }
        }
        for (owner, gross) in sellers {
            let fee = creator.fees(gross);
            out.burn += fee.burn;
            out.creator += fee.registrant;
            out.proceeds.entry(owner).or_default().sompi = fee.net;
            received += fee.net;
        }
        let (cash, atoms) = (
            u128::from(c.p) * u128::from(c.n),
            self.rules.lot_atoms * u128::from(c.n),
        );
        let pool = &mut out.after;
        if c.sells {
            pool.real_cash = pool.real_cash.checked_add(cash).ok_or(Overflow)?;
            pool.inventory = pool.inventory.checked_sub(atoms).ok_or(InvalidMarket)?;
            pool.holders = pool.holders.checked_add(atoms).ok_or(Overflow)?;
        } else {
            pool.real_cash = pool.real_cash.checked_sub(cash).ok_or(InvalidMarket)?;
            pool.inventory = pool.inventory.checked_add(atoms).ok_or(Overflow)?;
            pool.holders = pool.holders.checked_sub(atoms).ok_or(InvalidMarket)?;
        }
        if wide(pool.effective_reserve()?, pool.inventory)
            < wide(market.effective_reserve()?, market.inventory)
            || u128::from(paid) + if c.sells { 0 } else { cash }
                != u128::from(received)
                    + u128::from(out.burn)
                    + u128::from(out.creator)
                    + if c.sells { cash } else { 0 }
            || bought
                .checked_add(if c.sells { 0 } else { atoms })
                .ok_or(Overflow)?
                != delivered
                    .checked_add(if c.sells { atoms } else { 0 })
                    .ok_or(Overflow)?
        {
            return Err(InvalidMarket);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Creator::LegacyRegistered;
    use Side::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn market() -> MarketAmounts {
        MarketAmounts {
            virtual_cash: 930000,
            real_cash: 10000,
            seed_floor: 10000,
            inventory: 100,
            holders: 100,
            retired: 0,
            issued: 200,
        }
    }
    fn rules() -> Rules {
        Rules {
            lot_atoms: 1,
            max_tick: 200,
            max_orders: 32,
            max_lots: 500,
        }
    }
    fn book() -> Book {
        Book::open(h(8), 0, rules()).unwrap()
    }
    fn order(owner: u64, side: Side, lots: u64, tick: u32) -> Limit {
        Limit {
            owner: h(owner),
            side,
            lots,
            tick,
            expires_ms: 2 * PERIOD_MS,
            max_fee: 1000000,
        }
    }
    #[test]
    fn fee_split_keeps_both_user_sides_at_the_same_net_price() {
        for origin in [Creator::Genesis, Creator::Registered, Creator::Developer] {
            let mut b = book();
            let mut pool = market();
            pool.virtual_cash = 940_000;
            for (i, side) in [(1, Buy), (2, Sell)] {
                let mut limit = order(i, side, 1, 100);
                limit.max_fee = if side == Buy { 500 } else { 950 };
                b.admit(359999, h(i), limit, origin).unwrap();
            }
            let out = b.clear(360000, pool, origin, |_| true).unwrap();
            assert_eq!((out.price, out.matched, out.pool_lots), (9500, 1, 0));
            let paid = if origin == Creator::Developer { 195 } else { 0 };
            assert_eq!((out.burn, out.creator, out.proceeds[&h(2)].sompi), (975 - paid, paid, 9025));
            assert_eq!(out.after, pool);
        }
    }

    #[test]
    fn legacy_price_and_fee_example_at_the_exact_boundary() {
        let mut b = book();
        for (i, side) in [(1, Buy), (2, Sell)] {
            b.admit(359999, h(i), order(i, side, 1, 100), LegacyRegistered)
                .unwrap();
        }
        assert!(b.clear(359999, market(), LegacyRegistered, |_| true).is_err());
        assert!(b.cancel(360000, h(1), h(1)).is_err());
        assert!(
            b.admit(360000, h(5), order(5, Buy, 1, 100), LegacyRegistered)
                .is_err()
        );
        let out = b.clear(360000, market(), LegacyRegistered, |_| true).unwrap();
        assert_eq!(
            (out.tick, out.price, out.matched, out.pool_lots),
            (Some(100), 9400, 1, 0)
        );
        assert_eq!((out.burn, out.creator), (970, 194));
        assert_eq!(out.proceeds[&h(2)].sompi, 8836);
        assert_eq!(out.proceeds[&h(1)].atoms, 1);
        assert_eq!(out.after, market());
        let restored: Book = borsh::from_slice(&borsh::to_vec(&b).unwrap()).unwrap();
        assert_eq!(
            restored
                .clear(360001, market(), LegacyRegistered, |_| true)
                .unwrap(),
            out
        );
        let expired = b
            .clear(3 * PERIOD_MS, market(), LegacyRegistered, |_| true)
            .unwrap();
        assert_eq!((expired.tick, expired.burn, expired.creator), (None, 0, 0));
        assert_eq!(expired.fills[&h(1)].release.sompi, 10000);
        assert_eq!(expired.fills[&h(2)].release.atoms, 1);
    }
    #[test]
    fn prorata_is_by_owner_then_order_and_not_insertion_order() {
        let mut b = book();
        let mut reverse = book();
        let list = [
            (h(1), order(10, Buy, 1, 100)),
            (h(2), order(10, Buy, 2, 100)),
            (h(3), order(20, Buy, 3, 100)),
            (h(4), order(25, Sell, 3, 100)),
        ];
        for (id, o) in list {
            b.admit(0, id, o, LegacyRegistered).unwrap();
        }
        for (id, o) in list.into_iter().rev() {
            reverse.admit(0, id, o, LegacyRegistered).unwrap();
        }
        let out = b.clear(PERIOD_MS, market(), LegacyRegistered, |_| true).unwrap();
        assert_eq!(
            out,
            reverse
                .clear(PERIOD_MS, market(), LegacyRegistered, |_| true)
                .unwrap()
        );
        assert_eq!(out.fills[&h(1)].lots, 1);
        assert_eq!(out.fills[&h(2)].lots, 1);
        assert_eq!(out.fills[&h(3)].release.sompi, 20000);
        assert!(
            b.admit(0, h(42), order(10, Sell, 1, 100), LegacyRegistered)
                .is_err()
        );
        assert!(b.cancel(1, h(1), h(20)).is_err());
        assert_eq!(b.cancel(359999, h(1), h(10)).unwrap().sompi, 10000);
        assert!(b.cancel(359999, h(1), h(10)).is_err());
        let none = b.clear(PERIOD_MS, market(), LegacyRegistered, |_| false).unwrap();
        assert!(none.tick.is_none() && none.proceeds.is_empty());
    }
    #[test]
    fn pool_uses_actual_backing_and_never_reduces_product() {
        let mut b = book();
        b.admit(0, h(1), order(1, Sell, 10, 50), LegacyRegistered)
            .unwrap();
        assert_eq!(
            b.clear(PERIOD_MS, market(), LegacyRegistered, |_| true)
                .unwrap()
                .tick,
            None
        );
        let market = MarketAmounts {
            seed_floor: 300,
            ..market()
        };
        let out = b.clear(PERIOD_MS, market, LegacyRegistered, |_| true).unwrap();
        assert_eq!(out.pool_lots, 2);
        assert!(out.after.real_cash >= market.seed_floor);
        assert_eq!(out.fills[&h(1)].release.atoms, 8);
        let mut b = book();
        b.admit(10, h(1), order(1, Buy, 100, 200), LegacyRegistered)
            .unwrap();
        let out = b.clear(PERIOD_MS, market, LegacyRegistered, |_| true).unwrap();
        assert_eq!(
            (out.tick, out.pool_lots, out.after.inventory),
            (Some(200), 50, 50)
        );
        assert_eq!(out.fills[&h(1)].release.sompi, 1000000);
    }
    #[test]
    fn pool_binary_search_matches_exhaustive_integer_product() {
        for x in [1u128, 51, 199, 1000, 4999] {
            for u in 1..=14 {
                let a = MarketAmounts {
                    real_cash: x,
                    virtual_cash: 0,
                    seed_floor: x / 7,
                    inventory: u,
                    holders: 80,
                    retired: 0,
                    issued: u + 80,
                };
                for lot in 1..=3 {
                    for tick in 1..=8 {
                        for (d, s) in [(15, 0), (10, 10), (6, 15)] {
                            let c = quote(a, lot, tick, Creator::Genesis, d, s).unwrap();
                            let best = (0..=d.abs_diff(s))
                                .filter(|&n| {
                                    let cash = u128::from(n) * u128::from(c.p);
                                    let atoms = u128::from(n) * lot;
                                    if d > s {
                                        u > atoms && (x + cash) * (u - atoms) >= x * u
                                    } else {
                                        cash <= x - a.seed_floor
                                            && (x - cash) * (u + atoms) >= x * u
                                    }
                                })
                                .max()
                                .unwrap();
                            assert_eq!(best, c.n);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod reference;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod load;

#[cfg(test)]
mod stage_tests;
