//! Restored v6 auction settlements. FILL is keyed by order, with the
//! receipt ID first in its fixed-width Borsh value. Sort only borrowed
//! references, then rebuild one bounded book's outputs at a time.
use super::*;
use crate::palw_model_market_v1::moe3::auction::Fill;

type Row<'a> = (&'a [u8; 64], &'a [u8; 64 + 64 + 1 + 8 * 3 + 16]);

fn capacity(_: std::collections::TryReserveError) -> PalwStateV2Error {
    PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<Outcome>(
        "auction settlement index",
        "allocator refused checkpoint workspace",
    ))
}

pub(super) fn reconcile(r: &Route, p: Profile, continuous: &mut Settlements) -> ResultV<()> {
    let mut rows: Vec<Row<'_>> = Vec::new();
    rows.try_reserve_exact(entries(r, FILL).count()).map_err(capacity)?;
    for (order, raw) in entries(r, FILL) {
        rows.push((order.try_into().map_err(|_| bad())?, raw.try_into().map_err(|_| bad())?));
    }
    rows.sort_unstable_by(|a, b| a.1[..64].cmp(&b.1[..64]));
    let mut pending = rows.as_slice();
    let mut rounds = Vec::<&[u8; 72]>::new();
    for (key, raw) in entries(r, CLOSE) {
        let ((block, model, period, _), legs, root): Receipt = borsh::from_slice(raw).map_err(|_| bad())?;
        if period == CONTINUOUS {
            continuous.add(block, model, legs, root)?;
            continue;
        }
        // The stored round is the zero-based Book period. ROUND_BASE is
        // only used when signing an order. Empty rounds write no receipt.
        let (clock, _) = read::<State>(r, ACTIVE, model)?.or(read::<State>(r, RUN, model)?).ok_or_else(bad)?;
        let n = pending.partition_point(|row| &row.1[..64] <= key);
        if period >= u64::from(clock.settled) || n == 0 || n > p.max_orders as usize || &pending[0].1[..64] != key {
            return Err(bad());
        }
        // Borrow the canonical (model, round) bytes for duplicate detection.
        rounds.try_reserve(1).map_err(capacity)?;
        rounds.push(raw.get(64..136).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
        let (batch, rest) = pending.split_at(n);
        pending = rest;
        pricing::check_fills(r, model, period, id(key)?, batch.iter().map(|(_, raw)| raw.as_slice()))?;
        let band = pricing::policy(r, p, model, ROUND_BASE + period)?;
        check(r, p, band, batch, legs, root, fee::rate(r, model)?)?;
    }
    rounds.sort_unstable();
    if !pending.is_empty() || rounds.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(bad());
    }
    Ok(())
}

fn check(r: &Route, p: Profile, policy: Policy, rows: &[Row<'_>], legs: (u64, u64, u64, u64, u64), root: Hash64, rate: Creator) -> ResultV<()> {
    let (price, matched, pool, burn, creator) = legs;
    let mut paid = 0u64;
    let unit = rate.fees(100).net;
    let tick = price / unit;
    if price % unit != 0 || (price != 0 && !(u64::from(policy.low)..=u64::from(policy.high)).contains(&tick)) {
        return Err(bad());
    }
    let mut fills = BTreeMap::new();
    let mut proceeds = BTreeMap::<Hash64, Assets>::new();
    let mut owners = BTreeMap::new();
    let (mut total, mut buys, mut sells, mut burned) = (0u64, 0u64, 0u64, 0u64);
    for &(key, raw) in rows {
        let order = id(key)?;
        let ((_, owner, buy), (lots, filled, cash, atoms)): Outcome = borsh::from_slice(raw).map_err(|_| bad())?;
        total = total.checked_add(lots).ok_or_else(bad)?;
        if lots == 0
            || total > p.max_lots
            || filled > lots
            || (filled > 0 && price == 0)
            || owners.insert(owner, buy).is_some_and(|old| old != buy)
            || r.aux.contains_key(&(TABLE, index(CANCEL, order)))
        {
            return Err(bad());
        }
        fills.insert(order, Fill { lots: filled, release: Assets { sompi: cash, atoms } });
        // Rules::validate bounds max_lots * max_tick * 100 and max_lots * lot_atoms.
        if buy {
            let gross = filled * tick * 100;
            let reserved = cash.checked_add(gross).ok_or_else(bad)?;
            let limit = reserved / lots / 100;
            if atoms != 0
                || reserved % (lots * 100) != 0
                || !(u64::from(policy.low)..=u64::from(policy.high)).contains(&limit)
                || (filled != 0 && limit < tick)
            {
                return Err(bad());
            }
            buys += filled;
            if filled != 0 {
                burned += rate.fees(gross).burn;
                paid += rate.fees(gross).registrant;
                proceeds.entry(owner).or_default().atoms += u128::from(filled) * p.lot_atoms;
            }
        } else {
            if cash != 0 || atoms != u128::from(lots - filled) * p.lot_atoms {
                return Err(bad());
            }
            sells += filled;
            if filled != 0 {
                proceeds.entry(owner).or_default().sompi += filled * price;
            }
        }
    }
    // Seller fees are rounded once per owner across all orders of the round.
    for assets in proceeds.values_mut().filter(|a| a.sompi != 0) {
        let fee = rate.fees(assets.sompi);
        assets.sompi = fee.net;
        burned += fee.burn;
        paid += fee.registrant;
    }
    if matched != buys.min(sells) || pool != buys.abs_diff(sells) || (buys == 0 && sells == 0) != (price == 0) || burned != burn || paid != creator {
        return Err(bad());
    }
    let bytes = borsh::to_vec(&(fills, proceeds)).map_err(|_| bad())?;
    if kaspa_hashes::blake2b_512_keyed(b"MISAKA/auction/fills/v1", &bytes) != root {
        return Err(bad());
    }
    Ok(())
}
