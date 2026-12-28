use super::*;

pub(super) fn resting(r: &Route, key: Hash64, row: Pending) -> ResultV<Resting> {
    Ok(resting_history(r, key, row)?.0)
}
fn resting_history(r: &Route, key: Hash64, row: Pending) -> ResultV<(Resting, History)> {
    let (priority, lots, gross): Rank = read(r, RANK, key)?.ok_or_else(bad)?;
    let order = Limit { lots, ..limit(row) };
    let h: History = read(r, HISTORY, key)?.ok_or_else(bad)?;
    if h.0 != (row.0.0, order.owner, row.0.3, order.tick)
        || h.1.0 != lots
        || h.1.1.checked_add(row.1.1) != Some(lots)
        || h.1.2 != gross
        || h.2.2 != priority
        || h.2.3 != 0
        || row.0.2 != CONTINUOUS
    {
        return Err(bad());
    }
    Ok((Resting { order, deadline: row.2.0, priority, left: row.1.1, gross }, h))
}
/// Cancel/expiry callers have already released the aggregate reservation
/// index. Keep per-order history and refund identifiers independent.
pub(super) fn finish_release(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    p: Profile,
    key: Hash64,
    row: Pending,
    end: u8,
) -> ResultV<()> {
    let r = db(&b.state)?;
    let (item, mut h) = resting_history(r, key, row)?;
    let held = item.held(p.rules()).map_err(|_| bad())?;
    h.1.3 = h.1.3.checked_add(held.sompi).ok_or_else(bad)?;
    h.1.4 = held.atoms;
    h.2.3 = end;
    b.write_kernel_row(TABLE, index(OPEN, key), None)?;
    b.write_kernel_row(TABLE, index(RANK, key), None)?;
    b.write_kernel_row_encoded_v1(TABLE, &index(HISTORY, key), Some(&h))?;
    refund(b, ctx, key, row.0.1, held.sompi)?;
    credit(b, row.0.0, row.0.1, held.atoms)
}
fn store(b: &mut TransitionBuilder<'_>, key: Hash64, mut row: Pending, item: Resting, h: History) -> ResultV<()> {
    if item.left != 0 {
        row.1.1 = item.left;
        b.write_kernel_row_encoded_v1(TABLE, &index(OPEN, key), Some(&row))?;
        b.write_kernel_row_encoded_v1(TABLE, &index(RANK, key), Some(&(item.priority, item.order.lots, item.gross)))?;
    } else {
        b.write_kernel_row(TABLE, index(OPEN, key), None)?;
        b.write_kernel_row(TABLE, index(RANK, key), None)?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &index(HISTORY, key), Some(&h))
}
pub(super) fn load(r: &Route, p: Profile, model: Hash64, last: u64, who: Creator) -> ResultV<Clob> {
    load_observing_other_markets(r, p, model, last, who, |_| Ok(()))
}

fn load_observing_other_markets(
    r: &Route,
    p: Profile,
    model: Hash64,
    last: u64,
    who: Creator,
    mut observe: impl FnMut(&Pending) -> ResultV<()>,
) -> ResultV<Clob> {
    let mut orders = vec![];
    for (i, (k, v)) in entries(r, OPEN).enumerate() {
        if i >= p.max_orders as usize {
            return Err(bad());
        }
        let row = decode(v)?;
        if row.0.0 == model {
            if creator(row) != who {
                return Err(bad());
            }
            let key = id(k)?;
            orders.push((key, resting(r, key, row)?));
        } else {
            observe(&row)?;
        }
    }
    Clob::restore(p.rules(), who, last, orders).map_err(|_| bad())
}
// The global reservation cap includes untouched markets. A fully matched
// taker needs no slot, and retiring a maker can fund a residual slot.
fn fits(state: &PalwChainStateV2, p: Profile, before: usize, after: usize) -> ResultV<bool> {
    let other = open_count(state).checked_sub(before).ok_or_else(bad)?;
    Ok(other.checked_add(after).is_some_and(|n| n <= p.max_orders as usize))
}

pub(in crate::palw_state_v2::moe3_order::batch) fn preview(
    state: &PalwChainStateV2,
    p: Profile,
    prepared: &Prepared,
    now: u64,
    daa: u64,
) -> ResultV<bool> {
    let r = db(state)?;
    let model = prepared.row.0.0;
    let (_, last) = read::<State>(r, RUN, model)?.ok_or_else(bad)?;
    // Slots are global. During the existing bounded OPEN scan, use each
    // other continuous market's own listing clock, as venue::advance does.
    // Listing orders remain reserved up to clearing even if ineligible.
    let elapsed = state.batch_elapsed_ms()?.ok_or_else(bad)?;
    let mut clocks = ExpiryClocks::default();
    let mut retired_elsewhere = 0usize;
    let mut book = load_observing_other_markets(r, p, model, last, prepared.creator, |row| {
        if row.0.2 == CONTINUOUS && clocks.expired(row, daa, |id| Ok(super::state(r, id, elapsed)?.ok_or_else(bad)?.0))? {
            retired_elsewhere += 1;
        }
        Ok(())
    })?;
    // RFC-0016 §11.8(2): the signed parent can still contain a maker
    // whose DAA deadline is behind the proposed acceptance. The selected
    // fold releases it before matching. Project that same ordering on this
    // private book, without crediting a balance or enqueuing a refund.
    let before = book.orders().len().checked_add(retired_elsewhere).ok_or_else(bad)?;
    drop(book.expire(now, daa));
    let cap = p.listing.ok_or_else(bad)?.max_matches;
    let Ok(after) = book.projected_len(p.rules(), prepared.creator, cap, limit(prepared.row), prepared.row.2.0, now, daa) else {
        return Ok(false);
    };
    // The selected parent still counts expired orders. Subtract the
    // original market and the known releases elsewhere exactly once.
    fits(state, p, before, after)
}

pub(super) fn trade_root(fills: &[TradeRow]) -> ResultV<Hash64> {
    Ok(kaspa_hashes::blake2b_512_keyed(b"MISAKA/clob/trades/v1", &borsh::to_vec(&fills).map_err(|_| bad())?))
}

fn order_fees(h: &mut History, c: Creator) -> ResultV<()> {
    let fee = c.fees(h.1.2);
    h.2.0 = fee.burn;
    h.2.1 = fee.registrant;
    Ok(())
}
pub(in crate::palw_state_v2::moe3_order::batch) fn execute(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    p: Profile,
    order: Order,
    payer: Hash64,
    key: Hash64,
    now: u64,
    books: &mut Books,
) -> ResultV<bool> {
    let r = db(&b.state)?;
    let model = order.model;
    if let Side::Cancel { target, .. } = order.side {
        let Some(row) = read::<Pending>(r, OPEN, target)? else { return Ok(false) };
        if (row.0.0, row.0.1, row.0.2) != (model, payer, CONTINUOUS) {
            return Ok(false);
        }
        let patch = reservations::plan(&b.state, p, row, false)?.ok_or_else(bad)?;
        reservations::apply(b, patch)?;
        finish_release(b, ctx, p, target, row, 2)?;
        books.remove(&model);
        b.write_kernel_row_encoded_v1(TABLE, &index(CANCEL, target), Some(&(ctx.block, key)))?;
        return Ok(true);
    }
    if [HISTORY, OPEN, FILL, CANCEL].iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, key)))) {
        return Ok(false);
    }
    let Some(Prepared { row, assets, creator: who, remaining, .. }) =
        b.state.prepare_limit(p, order, payer, ctx.daa_score, b.extras.current_protocol_cut, now)?
    else {
        return Ok(false);
    };
    if assets.sompi != order.side.deposit().map_or(0, |v| v.0) {
        return Err(bad());
    }
    let (mut clock, last): State = read(r, RUN, model)?.ok_or_else(bad)?;
    clock.observed = clock.opened.checked_add(now).ok_or_else(bad)?;
    clock.validate().map_err(|_| bad())?;
    let book = match books.entry(model) {
        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::btree_map::Entry::Vacant(e) => e.insert(load(r, p, model, last, who)?),
    };
    if book.last() != last {
        return Err(bad());
    }
    let before = book.orders().len();
    let taker = limit(row);
    let Ok(staged) =
        book.stage(p.rules(), who, p.listing.ok_or_else(bad)?.max_matches, key, taker, order.deadline, now, ctx.daa_score, |_| true)
    else {
        return Ok(false);
    };
    if !fits(&b.state, p, before, staged.projected_len())? {
        return Ok(false);
    }
    let out = staged.execution();
    let priority = staged.priority();
    let mut cash = BTreeMap::<Hash64, u64>::new();
    let mut atoms = BTreeMap::<Hash64, u128>::new();
    let mut h: History =
        ((model, payer, row.0.3, taker.tick), (taker.lots, 0, 0, out.released.sompi, out.released.atoms), (0, 0, priority, 0));
    let mut changes = vec![];
    let (mut burn, mut leg) = (0u64, 0u64);
    for fill in &out.fills {
        let maker = fill.maker;
        let old = read::<Pending>(r, OPEN, maker)?.ok_or_else(bad)?;
        let (mut updated, mut prior) = resting_history(r, maker, old)?;
        let gross = who.fees(fill.paid).net;
        prior.1.1 = prior.1.1.checked_add(fill.lots).ok_or_else(bad)?;
        prior.1.2 = prior.1.2.checked_add(if row.0.3 { gross } else { fill.paid }).ok_or_else(bad)?;
        order_fees(&mut prior, who)?;
        updated.left = updated.left.checked_sub(fill.lots).ok_or_else(bad)?;
        updated.gross = prior.1.2;
        if updated.left == 0 {
            prior.2.3 = 1;
        }
        changes.push((maker, old, updated, prior));
        h.1.1 += fill.lots;
        h.1.2 += if row.0.3 { fill.paid } else { gross };
        *cash.entry(fill.seller).or_default() += fill.proceeds;
        *atoms.entry(fill.buyer).or_default() += u128::from(fill.lots) * p.lot_atoms;
        burn += fill.burn;
        leg += fill.creator;
    }
    order_fees(&mut h, who)?;
    if out.residual.is_none() {
        h.2.3 = if out.self_cancel { 4 } else { 1 };
    }
    if b.check_model_payout_room(cash.len() + 3).is_err() {
        return Ok(false);
    }
    let input = borsh::to_vec(&(clock, key, order, payer)).map_err(|_| bad())?;
    let root = kaspa_hashes::blake2b_512_keyed(b"MISAKA/clob/input/v1", &input);
    let digest = receipt_id(ctx.block, model, CONTINUOUS, root);
    if r.aux.contains_key(&(TABLE, index(CLOSE, digest))) {
        return Err(bad());
    }
    let holds = reservations::plan_execution(
        &b.state,
        p,
        changes.iter().map(|(_, old, updated, _)| (*old, updated.left)),
        out.residual.map(|item| {
            let mut residual = row;
            residual.1.1 = item.left;
            residual
        }),
    )?;
    if leg > 0 {
        let Some(line) = b.state.model_line_or_founding(&model) else { return Ok(false) };
        match b.distribute_model_leg(ctx, &model, &digest, b"moe3-clob", &line, leg) {
            Err(PalwStateV2Error::BondBudgetRefused(_)) => return Ok(false),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    if let Some(rest) = remaining {
        write_atoms(b, wallet_position(model, payer), rest)?;
    }
    reservations::apply(b, holds)?;
    for (maker, old, updated, prior) in changes {
        store(b, maker, old, updated, prior)?;
    }
    if let Some(item) = out.residual {
        store(b, key, row, item, h)?;
    } else {
        b.write_kernel_row_encoded_v1(TABLE, &index(HISTORY, key), Some(&h))?;
    }
    for (owner, value) in cash {
        SellerLeg::Continuous { block: ctx.block, taker: key }.queue(b, ctx, model, owner, value)?;
    }
    for (owner, value) in atoms {
        credit(b, model, owner, value)?;
    }
    credit(b, model, payer, out.released.atoms)?;
    if out.released.sompi != 0 {
        // Distinct from the final cancellation/expiry refund for this same ID.
        b.write_model_fee(ctx, &model, &key, b"moe3-clob-improvement", Some(payer), out.released.sompi)?;
    }
    if let Some(first) = out.fills.first() {
        for (n, fill) in out.fills.iter().enumerate() {
            for (a, z) in [(key, fill.maker), (fill.maker, key)] {
                let k = [TRADE, a.as_byte_slice(), z.as_byte_slice()].concat();
                b.write_kernel_row_encoded_v1(TABLE, &k, Some(&(ctx.block, key, priority, n as u32, *fill)))?;
            }
        }
        // One burn leg for the entire taker. Individual prices remain in TRADE.
        let receipt: Receipt = (
            (ctx.block, model, CONTINUOUS, root),
            (u64::from(first.tick) * who.fees(100).net, h.1.1, 0, burn, leg),
            trade_root(&out.fills)?,
        );
        b.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, digest), Some(&receipt))?;
        if let Some(t) = p.mdc {
            mdc::enqueue(b, t, ctx.daa_score, digest, burn)?;
        }
    }
    b.write_kernel_row_encoded_v1(TABLE, &index(RUN, model), Some(&(clock, priority)))?;
    // Publish the block-local FIFO only after every ledger write succeeds.
    // Dropping a refused plan leaves even the cached price depth untouched.
    staged.commit();
    b.model_moves += 1;
    Ok(true)
}
