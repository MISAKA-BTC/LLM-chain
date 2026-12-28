//! Reconcile only the child-side rows touched by a selected delta.
use super::*;
mod atomic;
pub(in crate::palw_state_v2::moe3_order::batch) use self::atomic::check_batch;

pub(in crate::palw_state_v2::moe3_order::batch) fn check(
    child: &PalwChainStateV2,
    point: PalwBlockContextV2,
    key: &[u8],
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> ResultV<()> {
    pricing::replay(child, point, key, old, new)?;
    if !key.starts_with(ROOT) {
        return Ok(());
    }
    let r = db(child)?;
    if let Some(suffix) = key.strip_prefix(TRADE) {
        let (first, second) = suffix.split_at_checked(64).ok_or_else(bad)?;
        let (a, b) = (id(first)?, id(second)?);
        let bytes = new.ok_or_else(bad)?;
        let (block, taker, rank, ordinal, fill): (Hash64, Hash64, u64, u32, TradeRow) = borsh::from_slice(bytes).map_err(|_| bad())?;
        let mirror = [TRADE, second, first].concat();
        let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if old.is_some()
            || r.aux.get(&(TABLE, key.to_vec())).map(Vec::as_slice) != Some(bytes)
            || a == b
            || block != point.block
            || ordinal >= profile.listing.ok_or_else(bad)?.max_matches
            || ![(a, b), (b, a)].contains(&(taker, fill.maker))
            || r.aux.get(&(TABLE, mirror)).map(Vec::as_slice) != Some(bytes)
        {
            return Err(bad());
        }
        let maker = read::<History>(r, HISTORY, fill.maker)?.ok_or_else(bad)?;
        let incoming = read::<History>(r, HISTORY, taker)?.ok_or_else(bad)?;
        let (buyer, seller) = if maker.0.2 { (maker.0.1, incoming.0.1) } else { (incoming.0.1, maker.0.1) };
        if maker.0.0 != incoming.0.0
            || maker.0.2 == incoming.0.2
            || buyer == seller
            || (buyer, seller) != (fill.buyer, fill.seller)
            || incoming.2.2 != rank
            || maker.2.2 >= rank
            || fill.tick != maker.0.3
            || (if incoming.0.2 { fill.tick > incoming.0.3 } else { fill.tick < incoming.0.3 })
            || fill.lots == 0
            || fill.lots > maker.1.1
            || fill.lots > incoming.1.1
            || fill.lots.checked_mul(100 * u64::from(fill.tick)) != Some(fill.paid)
            || fill.proceeds.checked_add(fill.burn).and_then(|n| n.checked_add(fill.creator)) != Some(fill.paid)
        {
            return Err(bad());
        }
    } else if let Some(suffix) = key.strip_prefix(HISTORY) {
        let order = id(suffix)?;
        let next: History = borsh::from_slice(new.ok_or_else(bad)?).map_err(|_| bad())?;
        // Undo exposes the old row, including intermediate maker fills. A
        // valid final aggregate cannot repair an incorrect earlier fee carry.
        let last = read::<History>(r, HISTORY, order)?.ok_or_else(bad)?;
        let (_, _, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        let rate = audit::history_terms(r, p, order, last)?;
        let valid_fees = |row: History| {
            let fees = rate.fees(row.1.2);
            row.0 == last.0 && (row.2.0, row.2.1) == (fees.burn, fees.registrant)
                && accounted(row, p.lot_atoms)
        };
        if !valid_fees(next) { return Err(bad()); }
        if let Some(bytes) = old {
            let prior: History = borsh::from_slice(bytes).map_err(|_| bad())?;
            if !valid_fees(prior) { return Err(bad()); }
            if prior.0 != next.0
                || prior.1.0 != next.1.0
                || prior.2.2 != next.2.2
                || prior.2.3 != 0
                || prior.1.1 > next.1.1
                || prior.1.2 > next.1.2
                || prior.1.3 > next.1.3
                || prior.1.4 > next.1.4
            {
                return Err(bad());
            }
        }
        // Multiple takers may update one maker in this block. Its final
        // receipt, rather than an intermediate release, must match the book.
        if last.2.3 == 0 {
            continuous::resting(r, order, read::<Pending>(r, OPEN, order)?.ok_or_else(bad)?)?;
        } else if r.aux.contains_key(&(TABLE, index(RANK, order))) {
            return Err(bad());
        }
    } else if let Some(suffix) = key.strip_prefix(RUN) {
        let model = id(suffix)?;
        let (clock, last): State = borsh::from_slice(new.ok_or_else(bad)?).map_err(|_| bad())?;
        if clock.model != model || clock.settled != ROUNDS {
            return Err(bad());
        }
        clock.validate().map_err(|_| bad())?;
        match old {
            Some(raw) => {
                let (before, n): State = borsh::from_slice(raw).map_err(|_| bad())?;
                if before.model != model
                    || before.opened != clock.opened
                    || before.listing != clock.listing
                    || before.observed > clock.observed
                    || n.checked_add(1) != Some(last)
                {
                    return Err(bad());
                }
            }
            None if last != 0 => return Err(bad()),
            None => {}
        }
    }
    Ok(())
}

// Recheck all intermediate releases even if a later maker fill in the
// same delta leaves a correct aggregate. Only open lots remain in escrow.
fn accounted(row: History, lot_atoms: u128) -> bool {
    let ((_, _, buy, tick), (lots, filled, gross, refund, atoms), (_, _, _, end)) = row;
    let Some(remaining) = lots.checked_sub(filled) else { return false };
    if end > 4 || (end == 1) != (remaining == 0) { return false; }
    let held = if end == 0 { remaining } else { 0 };
    if buy {
        atoms == 0 && (lots - held).checked_mul(100 * u64::from(tick))
            .is_some_and(|spent| gross.checked_add(refund) == Some(spent))
    } else {
        refund == 0 && u128::from(remaining - held).checked_mul(lot_atoms) == Some(atoms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_model_market_v1::moe3::auction::listing::SWITCH_MS;

    #[test]
    fn continuous_delta_keeps_the_listing_clock_and_advances_once_per_taker() {
        let h = Hash64::from_u64_word;
        let point = PalwBlockContextV2 { block: h(10), daa_score: 10, blue_score: 10, subsidy: 0 };
        let mut child = PalwChainStateV2::genesis();
        child.kernel_route = Some(Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let key = index(RUN, h(4));
        let state = |listing, elapsed: u64, rank: u64| {
            let clock = Listing::new(h(4), h(listing), 0).unwrap().advance(SWITCH_MS + elapsed, |_| None).unwrap();
            borsh::to_vec(&(clock, rank)).unwrap()
        };
        let origin = state(5, 0, 0);
        let one = state(5, 1, 1);
        let two = state(5, 1, 2);
        check(&child, point, &key, None, Some(&origin)).unwrap();
        check(&child, point, &key, Some(&origin), Some(&one)).unwrap();
        check(&child, point, &key, Some(&one), Some(&two)).unwrap();
        assert!(check(&child, point, &key, None, Some(&one)).is_err());
        assert!(check(&child, point, &key, Some(&origin), Some(&two)).is_err());
        assert!(check(&child, point, &key, Some(&one), Some(&state(6, 2, 2))).is_err());
        assert!(check(&child, point, &key, Some(&one), Some(&state(5, 0, 2))).is_err());
    }
}
