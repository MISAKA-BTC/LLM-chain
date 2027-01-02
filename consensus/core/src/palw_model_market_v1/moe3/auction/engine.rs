//! Between consecutive demand/supply changes only the pool quantity
//! varies. The best volume is at one end, but its best *price* may be
//! strictly inside the interval.
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Depth {
    pub(super) prices: BTreeMap<u32, (u64, u64)>,
    owners: BTreeMap<Hash64, (Side, u64)>,
    total: u64,
}
impl Depth {
    pub(super) fn add(&mut self, o: Limit, rules: Rules) -> Result<(), Refusal> {
        let total = self.total.checked_add(o.lots).ok_or(Overflow)?;
        if total > rules.max_lots || self.owners.get(&o.owner).is_some_and(|x| x.0 != o.side) {
            return Err(OutsideQuote);
        }
        self.total = total;
        self.owners.entry(o.owner).or_insert((o.side, 0)).1 += o.lots;
        let level = self.prices.entry(o.tick).or_default();
        match o.side {
            Side::Buy => level.0 += o.lots,
            Side::Sell => level.1 += o.lots,
        }
        Ok(())
    }
    pub(super) fn remove(&mut self, o: Limit) {
        self.total -= o.lots;
        let owner = self.owners.get_mut(&o.owner).unwrap();
        owner.1 -= o.lots;
        if owner.1 == 0 {
            self.owners.remove(&o.owner);
        }
        let level = self.prices.get_mut(&o.tick).unwrap();
        match o.side {
            Side::Buy => level.0 -= o.lots,
            Side::Sell => level.1 -= o.lots,
        }
        if *level == (0, 0) {
            self.prices.remove(&o.tick);
        }
    }
}
impl BorshDeserialize for Book {
    fn deserialize_reader<R: std::io::Read>(reader: &mut R) -> std::io::Result<Self> {
        let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid order book");
        let (model, period, rules, len) = <(Hash64, u64, Rules, u32)>::deserialize_reader(reader)?;
        rules.validate().map_err(|_| bad())?;
        if len > rules.max_orders {
            return Err(bad());
        }
        let mut depth = Depth::default();
        let mut orders = BTreeMap::new();
        for _ in 0..len {
            let (id, o) = <(Hash64, Limit)>::deserialize_reader(reader)?;
            o.reservation(rules).map_err(|_| bad())?;
            if orders.last_key_value().is_some_and(|(old, _)| *old >= id) {
                return Err(bad());
            }
            depth.add(o, rules).map_err(|_| bad())?;
            orders.insert(id, o);
        }
        Ok(Book { model, period, rules, orders, depth })
    }
}

fn score(v: Candidate) -> (u64, u64, Reverse<Uint256>, Reverse<u32>) {
    (v.m + v.n, v.m, Reverse(v.gap), Reverse(v.tick))
}

// First true in a closed interval, or the upper endpoint if none.
fn lower(mut lo: u32, mut hi: u32, test: impl Fn(u32) -> bool) -> u32 {
    while lo < hi {
        let k = lo + (hi - lo) / 2;
        if test(k) { hi = k } else { lo = k + 1 }
    }
    lo
}
#[cfg(test)]
pub(super) fn select(
    market: MarketAmounts,
    rules: Rules,
    creator: Creator,
    levels: &BTreeMap<u32, (u64, u64)>,
) -> Result<Candidate, Refusal> {
    select_band(market, rules, creator, levels, 1, rules.max_tick)
}

pub(super) fn select_band(
    market: MarketAmounts,
    rules: Rules,
    creator: Creator,
    levels: &BTreeMap<u32, (u64, u64)>,
    low: u32,
    high: u32,
) -> Result<Candidate, Refusal> {
    if low == 0
        || low > high
        || high > rules.max_tick
        || levels.first_key_value().is_some_and(|(&tick, _)| tick < low)
        || levels.last_key_value().is_some_and(|(&tick, _)| tick > high)
    {
        return Err(OutsideQuote);
    }
    // Read each occupied price once to initialise demand and check the
    // shared bid/ask volume bound. The subsequent sweep only subtracts
    // those bids and adds those asks, so neither accumulator can wrap.
    let mut d = 0u64;
    let mut remaining = rules.max_lots;
    for &(buy, sell) in levels.values() {
        remaining = remaining.checked_sub(buy).and_then(|n| n.checked_sub(sell)).ok_or(InvalidMarket)?;
        d += buy;
    }
    let lot = rules.lot_atoms;
    let xl = wide(market.effective_reserve()?, lot);
    let u = market.inventory;
    let unit = creator.fees(100).net as u128;
    let p = |k: u32| unit * u128::from(k);
    // Closest tick to XL/U, smaller tick on equality. When n=0, this is
    // the only ranking component that can change inside a flat interval.
    let above = lower(low, high, |k| wide(p(k), u) >= xl);
    let gap = |k| {
        let a = wide(p(k), u);
        if a >= xl { a - xl } else { xl - a }
    };
    let nearest = if above > low && gap(above - 1) <= gap(above) { above - 1 } else { above };
    let mut best = None;
    let mut consider = |lo: u32, hi: u32, d: u64, s: u64| -> Result<(), Refusal> {
        if lo > hi || (d == 0 && s == 0) {
            return Ok(());
        }
        let mut v = quote(market, lot, if d > s { hi } else { lo }, creator, d, s)?;
        if lo != hi {
            let atoms = u128::from(v.n) * lot;
            // For n>0 every feasible sale is above the curve and every
            // feasible purchase below it. Find the closest end of the plateau.
            let k = if v.n == 0 {
                nearest.clamp(lo, hi)
            } else if d > s {
                lower(lo, hi, |k| wide(p(k), u - atoms) >= xl)
            } else {
                let valid = |k| wide(p(k), u + atoms) <= xl && p(k) * u128::from(v.n) <= market.real_cash - market.seed_floor;
                let k = lower(lo, hi, |k| !valid(k));
                if valid(k) { k } else { k - 1 }
            };
            v.tick = k;
            v.p = p(k) as u64;
            v.gap = gap(k);
        }
        if best.is_none_or(|old| score(v) > score(old)) {
            best = Some(v)
        }
        Ok(())
    };
    let mut s = 0;
    let mut lo = low;
    for (&tick, &(buy, sell)) in levels {
        consider(lo, tick - 1, d, s)?;
        s += sell;
        consider(tick, tick, d, s)?;
        d -= buy;
        if tick == high {
            return best.ok_or(InvalidMarket);
        }
        lo = tick + 1;
    }
    consider(lo, high, d, s)?;
    best.ok_or(InvalidMarket)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_book_matches_grid_across_reorders_restarts_and_stops() {
        for round in 0..120 {
            let count = if round % 2 == 0 { 1 } else { 4 };
            let rules = Rules { lot_atoms: 1, max_tick: 512, max_orders: 64, max_lots: 4096 };
            let creator = match round % 3 {
                0 => Creator::Registered,
                1 => Creator::Genesis,
                _ => Creator::LegacyRegistered,
            };
            let mut books = BTreeMap::new();
            let mut inverted = BTreeMap::new();
            let input = reference::history(round, count);
            for &(m, id, o, _) in &input {
                books.entry(m).or_insert_with(|| Book::open(m, 0, rules).unwrap()).admit(1, id, o, creator).unwrap();
            }
            for &(m, id, o, _) in input.iter().rev() {
                inverted.entry(m).or_insert_with(|| Book::open(m, 0, rules).unwrap()).admit(1, id, o, creator).unwrap();
            }
            for &(m, id, o, cancel) in &input {
                if cancel {
                    for map in [&mut books, &mut inverted] {
                        map.get_mut(&m).unwrap().cancel(PERIOD_MS - 1, id, o.owner).unwrap();
                    }
                }
            }
            assert_eq!(books, inverted);
            for b in books.values() {
                let snap = borsh::to_vec(b).unwrap();
                let replay = borsh::from_slice::<Book>(&snap).unwrap();
                assert_eq!(b, &replay);
                let market = MarketAmounts {
                    real_cash: 2_000_000,
                    virtual_cash: 22_000_000,
                    seed_floor: if round % 4 == 0 { 2_000_000 } else { 3 },
                    inventory: 1000,
                    holders: 5000,
                    issued: 6000,
                    retired: 0,
                };
                let eligible = |_: Hash64, owner: Hash64| round % 13 != 0 && owner != Hash64::from_u64_word(7);
                let expected = b.reference(PERIOD_MS, market, creator, eligible).unwrap();
                let actual = replay.clear_orders(PERIOD_MS, market, creator, eligible).unwrap();
                assert_eq!(expected, actual, "round {round}");
            }
        }
    }
    #[test]
    fn cumulative_prices_check_both_sides_before_the_first_quote() {
        let rules = Rules { lot_atoms: 2, max_tick: 17, max_orders: 4, max_lots: 12 };
        let market = MarketAmounts {
            real_cash: 7000, virtual_cash: 0, seed_floor: 0, inventory: 13, holders: 200, issued: 213, retired: 0,
        };
        let sweep = |a, b| select(market, rules, Creator::Genesis, &BTreeMap::from([(2, a), (16, b)]));
        assert!(sweep((0, 5), (7, 0)).is_ok());
        assert!(matches!(sweep((0, 6), (7, 0)), Err(InvalidMarket)));
        assert!(matches!(sweep((1, 0), (u64::MAX, 0)), Err(InvalidMarket)));
        assert!(matches!(sweep((0, u64::MAX), (0, 1)), Err(InvalidMarket)));
    }

    #[test]
    fn interior_pool_plateaus_and_ties() {
        let rules = Rules { lot_atoms: 2, max_tick: 17, max_orders: 4, max_lots: 128 };
        for x in [50, 380, 705, 2349, 7000, 10_000, 20_000] {
            for (d, s) in [(0, 12), (1, 7), (7, 1), (1, 1), (11, 0)] {
                for floor in [0, x / 2, x] {
                    let market = MarketAmounts {
                        real_cash: x,
                        virtual_cash: 0,
                        seed_floor: floor,
                        inventory: 13,
                        holders: 200,
                        issued: 213,
                        retired: 0,
                    };
                    let lv = BTreeMap::from([(2, (0, s)), (16, (d, 0))]);
                    let got = select(market, rules, Creator::Genesis, &lv).unwrap();
                    let oracle = (1..=17)
                        .map(|k| {
                            quote(market, 2, k, Creator::Genesis, if k <= 16 { d } else { 0 }, if k >= 2 { s } else { 0 }).unwrap()
                        })
                        .max_by_key(|c| score(*c))
                        .unwrap();
                    if oracle.m + oracle.n != 0 { assert_eq!(score(got), score(oracle)) } else { assert_eq!(got.m + got.n, 0) }
                }
            }
        }
    }
}
