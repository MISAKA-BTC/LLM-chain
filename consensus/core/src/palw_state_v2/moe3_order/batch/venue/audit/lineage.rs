//! Check all accepted priorities, including orders no longer in the live
//! FIFO. Reopening a book must not reuse an old priority after rollback.
use super::*;

fn capacity(_: std::collections::TryReserveError) -> PalwStateV2Error {
    PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<History>(
        "continuous market history",
        "allocator refused checkpoint workspace",
    ))
}

pub(super) fn priorities(r: &Route) -> ResultV<()> {
    // Rank is a signed-state counter, not a trusted allocation size. Sort
    // borrowed model IDs and one u64 per actual order. Drop before auditing fills.
    let mut ranks: Vec<(&[u8; 64], u64)> = Vec::new();
    ranks.try_reserve_exact(entries(r, HISTORY).count()).map_err(capacity)?;
    for (_, raw) in entries(r, HISTORY) {
        let history: History = borsh::from_slice(raw).map_err(|_| bad())?;
        let model = raw.first_chunk::<64>().ok_or_else(bad)?;
        if model.as_slice() != history.0.0.as_byte_slice() {
            return Err(bad());
        }
        ranks.push((model, history.2.2));
    }
    ranks.sort_unstable();
    let mut rest = ranks.as_slice();
    for (model, bytes) in entries(r, RUN) {
        let (_, last): State = borsh::from_slice(bytes).map_err(|_| bad())?;
        let n = rest.partition_point(|(key, _)| key.as_slice() <= model);
        let (current, tail) = rest.split_at(n);
        if n as u64 != last || current.iter().enumerate().any(|(i, (key, rank))| key.as_slice() != model || *rank != i as u64 + 1) {
            return Err(bad());
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(())
}

// The trade index sorts by the other order's ID, not execution order.
// A resting seller may be filled by more takers than a single taker may
// consume. Sort only references for this seller. Never size by max_lots.
type EncodedFill = (Hash64, Hash64, u64, u32, TradeRow);

pub(super) fn seller(r: &Route, prefix: &[u8], fees: Creator) -> ResultV<()> {
    let mut records: Vec<(u64, u32, &[u8])> = Vec::new();
    for ((table, key), bytes) in r.aux.range((TABLE, prefix.to_vec())..) {
        if *table != TABLE || !key.starts_with(prefix) {
            break;
        }
        let (_, _, sequence, ordinal, _): EncodedFill = borsh::from_slice(bytes).map_err(|_| bad())?;
        records.try_reserve(1).map_err(capacity)?;
        records.push((sequence, ordinal, bytes));
    }
    records.sort_unstable_by_key(|&(sequence, ordinal, _)| (sequence, ordinal));
    let mut gross = 0u64;
    let mut previous = None;
    for (sequence, ordinal, bytes) in records {
        if previous == Some((sequence, ordinal)) {
            return Err(bad());
        }
        previous = Some((sequence, ordinal));
        let (_, _, _, _, item): EncodedFill = borsh::from_slice(bytes).map_err(|_| bad())?;
        let bid = fees.fees(item.paid);
        let old = fees.fees(gross);
        gross = gross.checked_add(bid.net).ok_or_else(bad)?;
        let new = fees.fees(gross);
        if new.burn.checked_sub(old.burn).and_then(|x| x.checked_add(bid.burn)) != Some(item.burn)
            || new.registrant.checked_sub(old.registrant).and_then(|x| x.checked_add(bid.registrant)) != Some(item.creator)
        {
            return Err(bad());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_model_market_v1::moe3::auction::listing::SWITCH_MS;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn route() -> Route {
        Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }

    #[test]
    fn terminal_orders_consume_priorities_until_the_same_branch_is_undone() {
        let mut r = route();
        let book = |r: &mut Route, model, last| {
            let clock = Listing::new(h(model), h(80), 0).unwrap().advance(SWITCH_MS, |_| None).unwrap();
            let state: State = (clock, last);
            r.aux.insert((TABLE, index(RUN, h(model))), borsh::to_vec(&state).unwrap());
        };
        let put = |r: &mut Route, model, order, rank| {
            let row: History = ((h(model), h(9), true, 30), (1, 0, 0, 3000, 0), (0, 0, rank, 2));
            r.aux.insert((TABLE, index(HISTORY, h(order))), borsh::to_vec(&row).unwrap());
        };
        book(&mut r, 2, 2);
        book(&mut r, 3, 1);
        put(&mut r, 2, 20, 1);
        put(&mut r, 2, 10, 2);
        put(&mut r, 3, 30, 1);
        priorities(&r).unwrap();
        put(&mut r, 2, 10, 1);
        assert!(priorities(&r).is_err());
        r.aux.remove(&(TABLE, index(HISTORY, h(10))));
        assert!(priorities(&r).is_err());
        book(&mut r, 2, 1);
        priorities(&r).unwrap();
        book(&mut r, 2, u64::MAX);
        assert!(priorities(&r).is_err());
    }

    #[test]
    fn cumulative_rounding_is_verified_in_execution_order_even_if_the_total_matches() {
        let mut r = route();
        let prefix = index(TRADE, h(7));
        let put = |r: &mut Route, sequence: u64, marginal: u64| {
            let taker = h(100 - sequence);
            let burn = 350 + marginal;
            let row: EncodedFill = (
                h(10),
                taker,
                sequence,
                0,
                TradeRow {
                    maker: h(7),
                    buyer: h(8),
                    seller: h(9),
                    tick: 70,
                    lots: 1,
                    paid: 7000,
                    proceeds: 7000 - burn,
                    burn,
                    creator: 0,
                },
            );
            r.aux.insert((TABLE, index(&prefix, taker)), borsh::to_vec(&row).unwrap());
        };
        for (seq, fee) in [(2, 332), (3, 333), (4, 332)] {
            put(&mut r, seq, fee);
        }
        seller(&r, &prefix, Creator::Genesis).unwrap();
        put(&mut r, 2, 333);
        put(&mut r, 3, 332);
        assert!(seller(&r, &prefix, Creator::Genesis).is_err());
    }
}
