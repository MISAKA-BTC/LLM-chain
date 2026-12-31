//! Frozen full-grid oracle. Recount eligible orders from their originals at
//! every tick. Test the unsimplified constant product with independent bounds.
use super::*;
fn reference_quote(market: MarketAmounts, lot: u128, tick: u32, creator: Creator, d: u64, s: u64) -> Result<Candidate, Refusal> {
    let x = market.effective_reserve()?;
    let u = market.inventory;
    let p = u64::from(tick) * if creator == Creator::LegacyRegistered { 94 } else { 95 };
    let (pu, xl) = (wide(p.into(), u), wide(x, lot));
    let mut low = 0;
    let mut high = d.abs_diff(s);
    while low < high {
        let n = low + (high - low).div_ceil(2);
        let (cash, atoms) = (u128::from(n) * u128::from(p), u128::from(n) * lot);
        let valid = if d > s {
            u > atoms && x.checked_add(cash).is_some_and(|z| wide(z, u - atoms) >= wide(x, u))
        } else {
            cash <= market.real_cash - market.seed_floor && u.checked_add(atoms).is_some_and(|v| wide(x - cash, v) >= wide(x, u))
        };
        if valid { low = n } else { high = n - 1 }
    }
    Ok(Candidate { tick, p, m: d.min(s), n: low, sells: d > s, gap: if pu > xl { pu - xl } else { xl - pu } })
}
fn distribute(levels: Levels, mut left: u64, fills: &mut BTreeMap<Hash64, Fill>) -> Result<(), Refusal> {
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

impl Book {
    pub(super) fn reference(
        &self,
        ms: u64,
        market: MarketAmounts,
        creator: Creator,
        eligible: impl Fn(Hash64, Hash64) -> bool,
    ) -> Result<Clearing, Refusal> {
        self.reference_band(ms, market, creator, eligible, PERIOD_MS, 1, self.rules.max_tick)
    }
    pub(super) fn reference_band(
        &self,
        ms: u64,
        market: MarketAmounts,
        creator: Creator,
        eligible: impl Fn(Hash64, Hash64) -> bool,
        duration: u64,
        low: u32,
        high: u32,
    ) -> Result<Clearing, Refusal> {
        let start = self.period.checked_mul(duration).ok_or(Overflow)?;
        let end = start.checked_add(duration).ok_or(Overflow)?;
        if low == 0 || low > high || high > self.rules.max_tick {
            return Err(OutsideQuote);
        }
        if ms < end {
            return Err(OutsideQuote);
        }
        market.effective_reserve()?;
        let mut validated = Self::open(self.model, 0, self.rules)?;
        validated.period = self.period;
        let mut fills = BTreeMap::new();
        let mut levels = [Levels::new(), Levels::new()];
        let mut valid = Vec::new();
        for (&id, &o) in &self.orders {
            if !(low..=high).contains(&o.tick) {
                return Err(OutsideQuote);
            }
            let release = validated.admit_timed(start, id, o, creator, duration)?;
            fills.insert(id, Fill { lots: 0, release });
            if o.expires_ms < ms || !eligible(id, o.owner) {
                continue;
            }
            valid.push(o);
            let (side, rank) = match o.side {
                Side::Buy => (0, u32::MAX - o.tick),
                Side::Sell => (1, o.tick),
            };
            levels[side].entry(rank).or_default().entry(o.owner).or_default().push((id, o.lots));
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
        if valid.is_empty() {
            return Ok(out);
        }

        let mut best = None;
        let score = |v: Candidate| (v.m + v.n, v.m, Reverse(v.gap), Reverse(v.tick));
        for tick in low..=high {
            let demand = valid.iter().filter(|o| o.side == Side::Buy && o.tick >= tick).map(|o| o.lots).sum();
            let supply = valid.iter().filter(|o| o.side == Side::Sell && o.tick <= tick).map(|o| o.lots).sum();
            let v = reference_quote(market, self.rules.lot_atoms, tick, creator, demand, supply)?;
            if best.is_none_or(|c| score(v) > score(c)) {
                best = Some(v)
            }
        }
        let c = best.ok_or(InvalidMarket)?;
        if c.m + c.n == 0 {
            return Ok(out);
        }
        out.tick = Some(c.tick);
        out.price = c.p;
        out.matched = c.m;
        out.pool_lots = c.n;
        let [buy, sell] = levels;
        distribute(buy, c.m + if c.sells { c.n } else { 0 }, &mut out.fills)?;
        distribute(sell, c.m + if c.sells { 0 } else { c.n }, &mut out.fills)?;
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
        let (cash, atoms) = (u128::from(c.p) * u128::from(c.n), self.rules.lot_atoms * u128::from(c.n));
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
        if wide(pool.effective_reserve()?, pool.inventory) < wide(market.effective_reserve()?, market.inventory)
            || u128::from(paid) + if c.sells { 0 } else { cash }
                != u128::from(received) + u128::from(out.burn) + u128::from(out.creator) + if c.sells { cash } else { 0 }
            || bought.checked_add(if c.sells { 0 } else { atoms }).ok_or(Overflow)?
                != delivered.checked_add(if c.sells { atoms } else { 0 }).ok_or(Overflow)?
        {
            return Err(InvalidMarket);
        }
        Ok(out)
    }
}

pub(super) fn history(round: u64, markets: u64) -> Vec<(Hash64, Hash64, Limit, bool)> {
    let mut seed = 1220u64.wrapping_add(round);
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        seed >> 24
    };
    let h = Hash64::from_u64_word;
    (0..64)
        .map(|i| {
            let side = if (i / markets) % 2 == 0 { Side::Buy } else { Side::Sell };
            let owner = h((next() % 12) * 2 + u64::from(side == Side::Sell) + 1);
            let tick = match round % 5 {
                0 => 256,
                1 => 1 + (next() % 512) as u32,
                2 => {
                    if side == Side::Buy {
                        1
                    } else {
                        512
                    }
                }
                _ => 250 + (next() % 13) as u32,
            };
            (
                h(1 + i % markets),
                h(round * 100 + i + 1),
                Limit { owner, side, lots: 1 + next() % 32, tick, expires_ms: PERIOD_MS, max_fee: u64::MAX },
                round % 3 == 0 && (i / markets) % 4 != 0,
            )
        })
        .collect()
}
