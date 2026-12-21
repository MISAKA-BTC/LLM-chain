//! Checkpoint-only reconciliation. Walk each trade twice, once in each
//! party's order index. Do not retain an unbounded trade history in RAM.
use super::*;

pub(super) fn verify(r: &Route, p: Profile) -> ResultV<()> {
    let mut visited = 0usize;
    for (suffix, raw) in entries(r, HISTORY) {
        let order = id(suffix)?;
        let ((model, owner, buy, tick), (lots, filled, gross, cash, atoms), (burn, leg, rank, end)): History =
            borsh::from_slice(raw).map_err(|_| bad())?;
        let (_, last) = read::<State>(r, RUN, model)?.ok_or_else(bad)?;
        let registered = !burn_only_book(r) && !r.aux.contains_key(&(TABLE, key(b'z', model.as_byte_slice())));
        let fees = if registered { Creator::LegacyRegistered } else { Creator::Genesis };
        let remaining = lots.checked_sub(filled).ok_or_else(bad)?;
        let expected = fees.fees(gross);
        if lots == 0
            || lots > p.max_lots
            || tick == 0
            || tick > p.max_tick
            || rank == 0
            || rank > last
            || end > 4
            || (end == 1) != (remaining == 0)
            || burn != expected.burn
            || leg != expected.registrant
            || r.aux.contains_key(&(TABLE, index(OPEN, order))) != (end == 0)
            || r.aux.contains_key(&(TABLE, index(CANCEL, order))) != (end == 2)
            || r.aux.contains_key(&(TABLE, index(FILL, order)))
        {
            return Err(bad());
        }
        let held = if end == 0 { remaining } else { 0 };
        if buy {
            let unit = u64::from(tick) * 100;
            if gross.checked_add(cash) != Some((lots - held) * unit) || atoms != 0 {
                return Err(bad());
            }
        } else if atoms != u128::from(remaining - held) * p.lot_atoms || cash != 0 {
            return Err(bad());
        }
        let mut checked_lots = 0u64;
        let mut checked_gross = 0u64;
        let mut net = 0u64;
        let mut seller_burn = 0u64;
        let mut seller_leg = 0u64;
        // Only the incoming side is bounded by max_matches. A resting
        // maker can fill over many blocks, so never buffer its history.
        let mut incoming = Vec::new();
        let prefix = index(TRADE, order);
        for ((table, k), bytes) in r.aux.range((TABLE, prefix.clone())..) {
            if *table != TABLE || !k.starts_with(&prefix) {
                break;
            }
            let other = id(&k[prefix.len()..])?;
            let mirror = [TRADE, other.as_byte_slice(), order.as_byte_slice()].concat();
            if r.aux.get(&(TABLE, mirror)) != Some(bytes) {
                return Err(bad());
            }
            let (block, taker, no, ordinal, f): (Hash64, Hash64, u64, u32, TradeRow) = borsh::from_slice(bytes).map_err(|_| bad())?;
            let peer = read::<History>(r, HISTORY, other)?.ok_or_else(bad)?;
            let (maker_id, taker_id, price, maker_rank, taker_rank) =
                if rank < peer.2.2 { (order, other, tick, rank, peer.2.2) } else { (other, order, peer.0.3, peer.2.2, rank) };
            let (buyer, seller) = if buy { (owner, peer.0.1) } else { (peer.0.1, owner) };
            if model != peer.0.0
                || buy == peer.0.2
                || buyer == seller
                || (buyer, seller) != (f.buyer, f.seller)
                || maker_rank >= taker_rank
                || (f.maker, taker, f.tick, no) != (maker_id, taker_id, price, taker_rank)
                || ordinal >= p.listing.ok_or_else(bad)?.max_matches
                || f.lots == 0
                || f.lots > lots
                || (if buy { price > tick } else { price < tick })
                || f.lots.checked_mul(100 * u64::from(price)) != Some(f.paid)
                || f.proceeds.checked_add(f.burn).and_then(|n| n.checked_add(f.creator)) != Some(f.paid)
            {
                return Err(bad());
            }
            if order == taker {
                if incoming.len() >= p.listing.ok_or_else(bad)?.max_matches as usize {
                    return Err(bad());
                }
                incoming.push((ordinal, if buy { price } else { u32::MAX - price }, maker_rank, block));
            }
            if !buy {
                // Buyer cost is a multiple of 100. Its fees are exact, even
                // for a split order. Seller fees use cumulative differences.
                let bid = fees.fees(f.paid);
                let fee = f.burn.checked_sub(bid.burn).ok_or_else(bad)?;
                let leg = f.creator.checked_sub(bid.registrant).ok_or_else(bad)?;
                if !(bid.net / 20..=bid.net.div_ceil(20)).contains(&fee)
                    || (registered && !(bid.net / 100..=bid.net.div_ceil(100)).contains(&leg))
                    || (!registered && leg != 0)
                {
                    return Err(bad());
                }
                seller_burn = seller_burn.checked_add(fee).ok_or_else(bad)?;
                seller_leg = seller_leg.checked_add(leg).ok_or_else(bad)?;
            }
            checked_lots = checked_lots.checked_add(f.lots).ok_or_else(bad)?;
            checked_gross = checked_gross.checked_add(if buy { f.paid } else { fees.fees(f.paid).net }).ok_or_else(bad)?;
            net = net.checked_add(f.proceeds).ok_or_else(bad)?;
            visited = visited.checked_add(1).ok_or_else(bad)?;
        }
        incoming.sort_unstable_by_key(|v| v.0);
        for (i, &(ordinal, price, maker_rank, block)) in incoming.iter().enumerate() {
            if ordinal as usize != i
                || (i > 0 && {
                    let (_, prior_price, prior_rank, prior_block) = incoming[i - 1];
                    prior_block != block || (prior_price, prior_rank) >= (price, maker_rank)
                })
            {
                return Err(bad());
            }
        }
        if (checked_lots, checked_gross) != (filled, gross)
            || (!buy && (net, seller_burn, seller_leg) != (expected.net, expected.burn, expected.registrant))
        {
            return Err(bad());
        }
    }
    if visited != entries(r, TRADE).count() {
        return Err(bad());
    }
    Ok(())
}
