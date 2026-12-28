//! Read one selected clearing. Its child retains outcomes, but not the
//! signed limits. Recover those from adjacent FILL / OPEN journal pairs,
//! then reuse the book's real selection, allocation and per-owner rounding.
use super::*;
use crate::palw_model_market_v1::moe3::{MarketAmounts, auction::listing::ROUND_MS};
use crate::palw_state_v2::{PalwDeltaEntryV2 as Entry, PalwStateDeltaV2};
use kaspa_hashes::blake2b_512_keyed;

const MISMATCH: PalwStateV2Error = DeltaMismatch("unverified auction sale");
type Checked<T> = Result<T, PalwStateV2Error>;

fn encode<T: borsh::BorshSerialize>(value: &T) -> Checked<Vec<u8>> {
    borsh::to_vec(value).map_err(|_| MISMATCH)
}

// A completely crossed book journals no pool change. Walk back from
// the child through any later edits (including retirement in this block)
// so that the clearing sees its own before/after reserves.
fn pool(child: &PalwChainStateV2, model: Hash64, rows: &[Entry], close: usize) -> Checked<(MarketAmounts, MarketAmounts)> {
    let pool_key = key(b'n', model.as_byte_slice());
    let mut current = child.read_moe3_market(model)?;
    let mut after = None;
    for (i, row) in rows.iter().enumerate().rev() {
        let Entry::KernelRouteRow { table: TABLE, key, old, new } = row else { continue };
        if *key != pool_key {
            continue;
        }
        let next = new.as_deref().map(borsh::from_slice::<MarketAmounts>).transpose().map_err(|_| MISMATCH)?;
        if current != next || old == new {
            return Err(MISMATCH);
        }
        if i < close && after.replace(current.ok_or(MISMATCH)?).is_some() {
            return Err(MISMATCH);
        }
        current = old.as_deref().map(borsh::from_slice::<MarketAmounts>).transpose().map_err(|_| MISMATCH)?;
    }
    let before = current.ok_or(MISMATCH)?;
    Ok((before, after.unwrap_or(before)))
}

pub(super) fn sale(child: &PalwChainStateV2, profile: Profile, delta: &PalwStateDeltaV2, order: Hash64) -> Checked<Details> {
    let r = child.kernel_route.as_ref().ok_or(MISMATCH)?;
    let (origin, time, saved): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISMATCH)?;
    let now = time.checked_sub(origin).ok_or(MISMATCH)?;
    let ((event, owner, buy), (_, filled, _, _)): Outcome = r.aux_row(TABLE, &index(FILL, order)).ok_or(MISMATCH)?;
    let close_key = index(CLOSE, event);
    let close: Receipt = r.aux_row(TABLE, &close_key).ok_or(MISMATCH)?;
    let ((block, model, period, root), legs, fills_root) = close;
    if child.last_point() != Some(&delta.point)
        || !profile.valid()
        || profile != saved
        || delta.point.daa_score < profile.activation_daa
        || buy
        || filled == 0
        || block != delta.point.block
        || event != receipt_id(block, model, period, root)
        || period == venue::CONTINUOUS
        || [order, owner, model].contains(&Hash64::default())
    {
        return Err(MISMATCH);
    }

    let mut first = None;
    let mut end = None;
    let mut count = 0;
    for (i, row) in delta.entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key, old, new } = row else { continue };
        if key == &close_key {
            if old.is_some() || new.as_ref() != r.aux.get(&(TABLE, close_key.clone())) || end.replace(i).is_some() {
                return Err(MISMATCH);
            }
        } else if key.starts_with(FILL) && new.as_deref().is_some_and(|bytes| bytes.starts_with(event.as_byte_slice())) {
            if end.is_some() || count >= profile.max_orders {
                return Err(MISMATCH);
            }
            first.get_or_insert(i);
            count += 1;
        }
    }
    let (first, end) = (first.ok_or(MISMATCH)?, end.ok_or(MISMATCH)?);
    let (market, after) = pool(child, model, &delta.entries[first..], end - first)?;
    let stage = if profile.listing.is_some() { Some(venue::state(r, model, now)?.ok_or(MISMATCH)?.0) } else { None };
    let (mut book, start, signed) = if let Some(mut clock) = stage {
        if period >= u64::from(clock.settled) {
            return Err(MISMATCH);
        }
        clock.settled = period as u8;
        clock.observed = clock.opened.checked_add(period * ROUND_MS).ok_or(MISMATCH)?;
        clock.tested = 0;
        clock.cutoff = None;
        (Book::listing(clock, profile.rules()).map_err(|_| MISMATCH)?, Some(clock), venue::ROUND_BASE + period)
    } else {
        let ms = period.checked_mul(PERIOD_MS).ok_or(MISMATCH)?;
        (Book::open(model, ms, profile.rules()).map_err(|_| MISMATCH)?, None, period)
    };

    let mut stream = delta.entries[first..end].iter();
    let mut orders = BTreeMap::new();
    let mut previous = None;
    let mut rate = None;
    for _ in 0..count {
        let Some(Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(raw) }) = stream.next() else { return Err(MISMATCH) };
        let id = Hash64::from_bytes(key.strip_prefix(FILL).ok_or(MISMATCH)?.try_into().map_err(|_| MISMATCH)?);
        let outcome: Outcome = borsh::from_slice(raw).map_err(|_| MISMATCH)?;
        let ((receipt, payer, bid), (lots, _, refund, _)) = outcome;
        let Some(Entry::KernelRouteRow { table: TABLE, key: removed, old: Some(bytes), new: None }) = stream.next() else {
            return Err(MISMATCH);
        };
        let row = decode(bytes)?;
        let creator = if row.2.1 { Creator::LegacyRegistered } else { Creator::Genesis };
        if previous.replace(id).is_some_and(|prior| prior >= id)
            || r.aux.get(&(TABLE, key.clone())) != Some(raw)
            || *removed != index(OPEN, id)
            || r.aux.contains_key(&(TABLE, removed.clone()))
            || r.aux.contains_key(&(TABLE, index(CANCEL, id)))
            || receipt != event
            || row.0 != (model, payer, signed, bid)
            || row.1.1 != lots
            || rate.replace(creator).is_some_and(|prior| prior != creator)
            || row.2.1 && burn_only_book(r)
        {
            return Err(MISMATCH);
        }
        if let Some(clock) = start {
            let policy = venue::pricing::policy(r, profile, model, signed)?;
            book.submit_listing(clock, policy, id, limit(row), creator)
        } else {
            book.admit(period * PERIOD_MS, id, limit(row), creator)
        }
        .map_err(|_| MISMATCH)?;
        // A positive execution passed the entire book's payout-room check.
        // Each nonzero bid refund therefore precedes the next order or sale.
        if refund != 0
            && !matches!(stream.next(), Some(Entry::Payout {key, old:None, new:Some(p)})
            if *key == palw_model_refund_payout_key_v1(&id) && p.payload == payer && p.amount == refund)
        {
            return Err(MISMATCH);
        }
        orders.insert(id, (bytes, row.2.0, outcome));
    }
    let mut input = encode(&book)?;
    for (bytes, ..) in orders.values() {
        input.extend_from_slice(bytes);
    }
    input.extend(encode(&market)?);
    if let Some(clock) = stage {
        input.extend(encode(&clock)?);
    }
    if blake2b_512_keyed(b"MISAKA/auction/input/v1", &input) != root {
        return Err(MISMATCH);
    }

    // A disabled, retired or underfunded clearing has no positive sale.
    let eligible = |id: Hash64, _: Hash64| orders.get(&id).is_some_and(|(_, deadline, _)| *deadline >= delta.point.daa_score);
    let rate = rate.ok_or(MISMATCH)?;
    let result = if let Some(clock) = stage {
        let policy = venue::pricing::policy(r, profile, model, signed)?;
        book.clear_listing(clock, policy, market, rate, eligible)
    } else {
        book.clear_orders(now, market, rate, eligible)
    }
    .map_err(|_| MISMATCH)?;
    if legs != (result.price, result.matched, result.pool_lots, result.burn, result.creator)
        || result.after != after
        || blake2b_512_keyed(b"MISAKA/auction/fills/v1", &encode(&(&result.fills, &result.proceeds))?) != fills_root
    {
        return Err(MISMATCH);
    }
    let mut items = vec![];
    for (&id, (_, _, ((_, payer, bid), (_, lots, cash, atoms)))) in &orders {
        let f = result.fills.get(&id).ok_or(MISMATCH)?;
        if (f.lots, f.release.sompi, f.release.atoms) != (*lots, *cash, *atoms) {
            return Err(MISMATCH);
        }
        if !*bid && *payer == owner && *lots > 0 {
            items.push(Item { order: id, lots: *lots, gross: lots.checked_mul(result.price).ok_or(MISMATCH)? });
        }
    }
    if !items.iter().any(|item| item.order == order) {
        return Err(MISMATCH);
    }
    let mut selected = None;
    for (&payee, assets) in &result.proceeds {
        if assets.sompi == 0 {
            continue;
        }
        let from = end - stream.len();
        let Some(Entry::Payout { old: None, new: Some(payment), .. }) = stream.next() else { return Err(MISMATCH) };
        if payment.payload != payee || payment.amount != assets.sompi {
            return Err(MISMATCH);
        }
        if payee == owner {
            selected = Some((from, assets.sompi));
        }
    }
    if stream.any(|entry| matches!(entry, Entry::Payout { .. })) {
        return Err(MISMATCH);
    }
    let (from, amount) = selected.ok_or(MISMATCH)?;
    Ok(Details { model, owner, event, amount, items, from, until: from + 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use misaka_palw_kernel::rows::LedgerScalarsV1;

    // Use the normal writers to exercise the actual input ordering, refund
    // interleaving and omission of unchanged pool writes.
    fn clearing(listing: bool) -> (Profile, PalwChainStateV2, PalwChainStateV2, PalwStateDeltaV2) {
        let h = Hash64::from_u64_word;
        let (model, buyer, seller) = (h(10), h(21), h(22));
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut initial = PalwChainStateV2::genesis();
        let mut r = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 });
        let market =
            MarketAmounts { virtual_cash: 959500, real_cash: 0, seed_floor: 0, inventory: 100, holders: 100, issued: 200, retired: 0 };
        initial.classes.insert(
            model,
            PalwClassStateV2 {
                artifact_root: model,
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 0,
                registrant_bond: None,
                fused_attention: false,
            },
        );
        r.aux.insert((TABLE, key(b'z', model.as_byte_slice())), encode(&model).unwrap());
        r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), encode(&market).unwrap());
        r.aux.insert((TABLE, wallet_position(model, seller)), encode(&100u128).unwrap());
        initial.kernel_route = Some(r);
        let p = Profile {
            activation_daa: 10,
            max_step_ms: ROUND_MS,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            mdc: None,
            listing: listing.then_some(venue::Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        };
        let extra = PalwTransitionExtrasV1 {
            batch_auction: Some(p),
            moe3_burn_only: true,
            current_protocol_cut: Some(1),
            ..Default::default()
        };
        let ctx = |n| PalwBlockContextV2 { block: h(200 + n), daa_score: n, blue_score: n, subsidy: 0 };
        let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extra);
        advance_at(&mut b, &ctx(11), p, 0).unwrap();
        if listing {
            venue::opened(&mut b, &ctx(12), model).unwrap();
        }
        advance_at(&mut b, &ctx(12), p, 1).unwrap();
        let period = if listing { venue::ROUND_BASE } else { 0 };
        for (id, payer, buy, lots, nonce) in [(31, seller, false, 1, 0), (32, buyer, true, 3, 0), (33, seller, false, 1, 1)] {
            let side = Side::Limit { period, buy, lots, nonce, tick: 101, max_fee: 10000, expires_ms: 2 * ROUND_MS };
            let order = Order { genesis: h(1), model, bond: None, deadline: 60, side };
            accept_order(&mut b, &ctx(12), order, payer, h(id)).unwrap();
        }
        b.state.last_point = Some(ctx(12));
        let mut c = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extra);
        let point = ctx(13);
        advance_at(&mut c, &point, p, if listing { 1 + ROUND_MS } else { PERIOD_MS }).unwrap();
        c.entries.push(Entry::LastPoint { old: b.state.last_point, new: Some(point) });
        c.state.last_point = Some(point);
        let delta = PalwStateDeltaV2 { point, entries: c.entries };
        (p, b.state, c.state, delta)
    }

    #[test]
    fn two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund() {
        let h = Hash64::from_u64_word;
        for listing in [false, true] {
            let (p, parent, child, delta) = clearing(listing);
            let read = |id| child.market_payment_origin(p, h(212), &delta, h(id), Leg::Auction);
            let payment = read(31).unwrap();
            assert_eq!(read(33).unwrap(), payment);
            assert_eq!(payment.items.len(), 2);
            assert!(payment.items.iter().all(|item| item.gross == 9595 && item.lots == 1));
            assert_eq!(payment.row, PalwPayoutV2 { payload: h(22), amount: 18231 });
            assert_eq!(payment.move_index, Some(0));
            assert!(read(32).is_err());
            parent.check_market_payment_parent(p, &payment).unwrap();
            assert!(child.check_market_payment_parent(p, &payment).is_err());
        }
    }

    #[test]
    fn auction_pool_is_bound_before_a_later_edit_in_the_same_block() {
        let h = Hash64::from_u64_word;
        let (p, _, mut child, mut delta) = clearing(true);
        let model = h(10);
        let market = child.read_moe3_market(model).unwrap().unwrap();
        let next = MarketAmounts { real_cash: 5000, ..market };
        let row = key(b'n', model.as_byte_slice());
        let new = encode(&next).unwrap();
        child.kernel_route.as_mut().unwrap().aux.insert((TABLE, row.clone()), new.clone());
        assert!(sale(&child, p, &delta, h(31)).is_err());
        delta.entries.insert(
            delta.entries.len() - 1,
            Entry::KernelRouteRow { table: TABLE, key: row, old: Some(encode(&market).unwrap()), new: Some(new) },
        );
        sale(&child, p, &delta, h(31)).unwrap();
    }

    #[test]
    fn auction_origin_requires_every_fill_original_input_and_seller_payment() {
        let h = Hash64::from_u64_word;
        let (p, _, child, delta) = clearing(true);
        let read = |d: &PalwStateDeltaV2| sale(&child, p, d, h(33));
        let payment = read(&delta).unwrap();
        let mut missing = delta.clone();
        missing.entries.remove(payment.from);
        assert!(read(&missing).is_err());
        let mut partial = delta.clone();
        partial.entries.retain(|e| !matches!(e, Entry::KernelRouteRow{table: TABLE,key,..} if *key==index(FILL,h(31))));
        assert!(read(&partial).is_err());
        let mut changed = delta.clone();
        for e in &mut changed.entries {
            if let Entry::KernelRouteRow { table: TABLE, key, old: Some(raw), .. } = e
                && *key == index(OPEN, h(31))
            {
                let mut row = decode(raw).unwrap();
                row.2.0 += 1; // Still eligible, but not the signed deadline.
                *raw = encode(&row).unwrap();
            }
        }
        assert!(read(&changed).is_err());
        let mut extra = delta.clone();
        extra.entries.insert(payment.until, delta.entries[payment.from].clone());
        assert!(read(&extra).is_err());
        let mut duplicate = delta.clone();
        duplicate.entries.extend(delta.entries);
        assert!(read(&duplicate).is_err());
    }
}
