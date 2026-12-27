//! Checkpoint-only reconciliation. Walk each trade twice, once in each
//! party's order index. Do not retain an unbounded trade history in RAM.
mod auction;
mod lineage;
use super::*;
use kaspa_muhash::{MuHash, MuHashScheme};

// TRADE is ordered by the parties' IDs. CLOSE is indexed by the original
// input digest, which cannot be reconstructed from a closed order. Compare
// the common settlement fields with multiplicity, without retaining a map
// of every historical receipt. This transient accumulator is never persisted.
struct Settlements {
    rows: MuHash,
    count: usize,
    burn: u128,
}

impl Settlements {
    fn new() -> Self {
        Self { rows: MuHash::new_with_scheme(MuHashScheme::Shake256V2), count: 0, burn: 0 }
    }

    fn add(&mut self, block: Hash64, model: Hash64, legs: (u64, u64, u64, u64, u64), root: Hash64) -> ResultV<()> {
        self.count = self.count.checked_add(1).ok_or_else(bad)?;
        self.burn = self.burn.checked_add(u128::from(legs.3)).ok_or_else(bad)?;
        self.rows.add_element(&borsh::to_vec(&(b"MISAKA/clob/settlement/v1", block, model, legs, root)).map_err(|_| bad())?);
        Ok(())
    }

    fn check(mut self, r: &Route, p: Profile) -> ResultV<()> {
        let mut actual = Self::new();
        auction::reconcile(r, p, &mut actual)?;
        if self.count != actual.count || self.burn != actual.burn || self.rows.finalize() != actual.rows.finalize() {
            return Err(bad());
        }
        Ok(())
    }
}

/// Fixed-key accounting checks shared by checkpoint reconciliation and
/// the selected order reader. Only verify() walks the mirrored trades.
pub(super) fn history_terms(r: &Route, p: Profile, order: Hash64, history: History) -> ResultV<Creator> {
    let ((model, _, buy, tick), (lots, filled, gross, cash, atoms), (burn, leg, rank, end)) = history;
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
        if gross.checked_add(cash) != Some((lots - held).checked_mul(unit).ok_or_else(bad)?) || atoms != 0 {
            return Err(bad());
        }
    } else if Some(atoms) != u128::from(remaining - held).checked_mul(p.lot_atoms) || cash != 0 {
        return Err(bad());
    }
    Ok(fees)
}

pub(super) fn verify(r: &Route, p: Profile) -> ResultV<()> {
    lineage::priorities(r)?;
    let mut visited = 0usize;
    // snapshot() enters here only for the two-stage venue. Keep older
    // fee contracts and profiles without rolling MDC on their original path.
    let mut settlements = (burn_only_book(r) && p.mdc.is_some_and(mdc::Trial::rolling)).then(Settlements::new);
    for (suffix, raw) in entries(r, HISTORY) {
        let order = id(suffix)?;
        let history: History = borsh::from_slice(raw).map_err(|_| bad())?;
        let fees = history_terms(r, p, order, history)?;
        let registered = matches!(fees, Creator::LegacyRegistered);
        let ((model, owner, buy, tick), (lots, filled, gross, _, _), (_, _, rank, _)) = history;
        let expected = fees.fees(gross);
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
                incoming.push((ordinal, if buy { price } else { u32::MAX - price }, maker_rank, block, f));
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
        if !buy && checked_lots != 0 {
            lineage::seller(r, &prefix, fees)?;
        }
        incoming.sort_unstable_by_key(|v| v.0);
        for (i, &(ordinal, price, maker_rank, block, _)) in incoming.iter().enumerate() {
            if ordinal as usize != i
                || (i > 0 && {
                    let (_, prior_price, prior_rank, prior_block, _) = incoming[i - 1];
                    prior_block != block || (prior_price, prior_rank) >= (price, maker_rank)
                })
            {
                return Err(bad());
            }
        }
        // Each incoming order creates one receipt, even when it crosses
        // multiple makers. Ignore its subsequent fills as a resting maker.
        if let Some(totals) = &mut settlements
            && let Some(&(_, _, _, block, first)) = incoming.first()
        {
            let price = u64::from(first.tick) * fees.fees(100).net;
            let (mut matched, mut burned, mut creator) = (0u64, 0u64, 0u64);
            let fills: Vec<_> = incoming.into_iter().map(|row| row.4).collect();
            for f in &fills {
                matched = matched.checked_add(f.lots).ok_or_else(bad)?;
                burned = burned.checked_add(f.burn).ok_or_else(bad)?;
                creator = creator.checked_add(f.creator).ok_or_else(bad)?;
            }
            totals.add(block, model, (price, matched, 0, burned, creator), continuous::trade_root(&fills)?)?;
        }
        if (checked_lots, checked_gross) != (filled, gross)
            || (!buy && (net, seller_burn, seller_leg) != (expected.net, expected.burn, expected.registrant))
        {
            return Err(bad());
        }
    }
    if let Some(totals) = settlements {
        totals.check(r, p)?;
    }
    if visited != entries(r, TRADE).count() {
        return Err(bad());
    }
    Ok(())
}
