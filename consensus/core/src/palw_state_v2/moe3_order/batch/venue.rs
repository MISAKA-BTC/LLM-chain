//! Isolated v6. One authenticated start per new BFT-admitted market. No
//! implicit adoption of a genesis or pre-existing market. Rolling clock rows
//! leave the active set after the last auction, even when the book is empty.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
pub use crate::palw_model_market_v1::moe3::auction::listing::Policy;
use crate::palw_model_market_v1::moe3::auction::{
    clob::{Clob, Match as TradeRow, Resting},
    listing::{Clock as Listing, Phase, ROUND_MS, ROUNDS},
};
use std::collections::btree_map::Entry;
mod audit;
mod replay;
pub(super) mod settlement;
pub(super) use replay::check as check_replayed_trade;
mod codec;
mod continuous;
mod independent;
mod indication;
pub(crate) mod expiry;
pub(super) use expiry::{check_deadlines, check_replayed_expiry};
pub(super) use continuous::{execute, preview};
mod view;
pub(super) use view::order_view;
pub use view::{LISTING_VIEW, SelectedListing};
type ResultV<T> = Result<T, PalwStateV2Error>;
const ROOT: &[u8] = b"MOE3/listing/v1/";
const NEW: &[u8] = b"MOE3/listing/v1/new/";
const ACTIVE: &[u8] = b"MOE3/listing/v1/active/";
const RUN: &[u8] = b"MOE3/listing/v1/continuous/";
const RANK: &[u8] = b"MOE3/listing/v1/rank/";
const HISTORY: &[u8] = b"MOE3/listing/v1/result/";
const TRADE: &[u8] = b"MOE3/listing/v1/trade/";
pub(super) const HEIGHT: &[u8] = b"MOE3/listing/v1/daa/";
pub(super) const MAX_ACTIVE: usize = 256;
// Signed period word, v6 only. The continuous code carries no auction round.
pub const ROUND_BASE: u64 = 0x4c4d_0601_0000_0000;
pub const CONTINUOUS: u64 = 0x4c4d_0602_0000_0000;
type Rank = (u64, u64, u64); // priority, original lots, cumulative gross
type State = (Listing, u64);
type History = ((Hash64, Hash64, bool, u32), (u64, u64, u64, u64, u128), (u64, u64, u64, u8)); // lots, fills, gross, releases; fees, priority, terminal
const BAD: &str = "invalid two-stage market";
fn bad() -> PalwStateV2Error {
    DeltaMismatch(BAD)
}
fn db(s: &PalwChainStateV2) -> ResultV<&Route> {
    s.kernel_route.as_ref().ok_or_else(bad)
}
fn read<T: borsh::BorshDeserialize>(r: &Route, p: &[u8], id: Hash64) -> ResultV<Option<T>> {
    r.aux.get(&(TABLE, index(p, id))).map(|raw| borsh::from_slice(raw).map_err(|_| bad())).transpose()
}
fn entries<'a>(r: &'a Route, p: &'static [u8]) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
    r.aux
        .range((TABLE, p.to_vec())..)
        .take_while(move |((t, k), _)| *t == TABLE && k.starts_with(p))
        .map(move |((_, k), v)| (&k[p.len()..], v.as_slice()))
}
fn id(k: &[u8]) -> ResultV<Hash64> {
    if k.len() != 64 {
        return Err(bad());
    }
    Ok(Hash64::from_slice(k))
}
pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    let has = |p: &[u8], n| k.strip_prefix(p).is_some_and(|x| x.len() == n);
    if has(NEW, 64) {
        Some(Hash64::scan_native_wire_v1(r))
    } else if has(ACTIVE, 64) || has(RUN, 64) {
        Some(State::scan_native_wire_v1(r))
    } else if has(RANK, 64) {
        Some(Rank::scan_native_wire_v1(r))
    } else if has(HISTORY, 64) {
        Some(History::scan_native_wire_v1(r))
    } else if has(TRADE, 128) {
        Some(<(Hash64, Hash64, u64, u32, TradeRow)>::scan_native_wire_v1(r))
    } else if has(HEIGHT, 64) {
        Some(u64::scan_native_wire_v1(r))
    } else {
        None
    }
}

pub(in crate::palw_state_v2) fn opened(b: &mut TransitionBuilder<'_>, ctx: &PalwBlockContextV2, model: Hash64) -> ResultV<()> {
    if b.extras.batch_auction.and_then(|p| p.listing).is_none() {
        return Ok(());
    }
    let r = db(&b.state)?;
    if ctx.block == Hash64::default() || b.state.read_moe3_market(model)?.is_none() {
        return Err(bad());
    }
    if [NEW, ACTIVE, RUN].iter().any(|p| r.aux.contains_key(&(TABLE, index(p, model)))) {
        return Err(bad());
    }
    if entries(r, ACTIVE).chain(entries(r, NEW)).take(MAX_ACTIVE).count() == MAX_ACTIVE {
        return Err(DeltaMismatch("listing capacity"));
    }
    b.write_kernel_row_encoded_v1(TABLE, &index(NEW, model), Some(&ctx.block))
}
/// A pre-book market need not be listed. When a selected clock exists its
/// identity remains the original opening, including after a second YES.
pub(in crate::palw_state_v2) fn matches_opening(r: &Route, model: Hash64, opened: Hash64) -> bool {
    match (read::<State>(r, ACTIVE, model), read::<State>(r, RUN, model)) {
        (Ok(None), Ok(None)) => true,
        (Ok(Some((clock, _))), Ok(None)) | (Ok(None), Ok(Some((clock, _)))) => clock.model == model && clock.listing == opened,
        _ => false,
    }
}

// In addition to Listing::validate, reject any evidence of a successful
// draw. Isolated v6 closes at the first missing sample, even on replay.
fn trial_draws(clock: Listing) -> bool {
    clock.tested == u8::from(clock.cutoff.is_some())
}
pub(super) fn state(r: &Route, model: Hash64, now: u64) -> ResultV<Option<State>> {
    let a = read::<State>(r, ACTIVE, model)?;
    let c = read::<State>(r, RUN, model)?;
    let Some((mut clock, rank)) = a.or(c) else { return Ok(None) };
    if a.is_some() && c.is_some()
        || (clock.settled == ROUNDS) != c.is_some()
        || (a.is_some() && rank != 0)
        || clock.model != model
        || clock.observed > now
    {
        return Err(bad());
    }
    clock.validate().map_err(|_| bad())?;
    clock.observed = now;
    clock.validate().map_err(|_| bad())?;
    if !trial_draws(clock) {
        return Err(bad());
    }
    Ok(Some((clock, rank)))
}
fn slot(c: Listing) -> u64 {
    if c.settled == ROUNDS { CONTINUOUS } else { ROUND_BASE + u64::from(c.settled) }
}
/// Static part of local signing, relay and template selection. Defer orders
/// that cannot fit even the first instant of their signed phase. Never infer
/// a market clock or the final DAA of a round from local time.
pub(in crate::palw_state_v2::moe3_order) fn listing_terms_fit(p: Profile, order: Order, daa: u64) -> bool {
    use crate::palw_model_market_v1::moe3::auction::listing::SWITCH_MS;
    let Some(policy) = p.listing else { return false };
    if daa < p.activation_daa || order.deadline < daa || order.bond.is_some() {
        return false;
    }
    let (period, nonce, limit) = match order.side {
        Side::Replace { period: CONTINUOUS, .. } => return false,
        Side::Limit { period, tick, lots, expires_ms, nonce, .. } | Side::Replace { period, tick, lots, expires_ms, nonce, .. } => {
            (period, nonce, Some((tick, lots, expires_ms)))
        }
        Side::Cancel { period, nonce, .. } => (period, nonce, None),
        _ => return false,
    };
    let start = if period == CONTINUOUS {
        SWITCH_MS
    } else if (ROUND_BASE..ROUND_BASE + u64::from(ROUNDS)).contains(&period) {
        (period - ROUND_BASE) * ROUND_MS
    } else {
        return false;
    };
    nonce != u64::MAX
        && limit.is_none_or(|(tick, lots, expires)| {
            expires >= start
                && (1..=p.max_lots).contains(&lots)
                && (1..=p.max_tick).contains(&tick)
                && (period == CONTINUOUS || (policy.low..=policy.high).contains(&tick))
        })
}

impl PalwChainStateV2 {
    pub fn market_phase(&self, model: Hash64) -> ResultV<Option<(u64, u64, bool, bool)>> {
        let Some(now) = self.batch_elapsed_ms()? else { return Ok(None) };
        Ok(state(db(self)?, model, now)?.map(|(c, _)| {
            (slot(c), c.elapsed(), !matches!(c.phase(), Phase::Closed(_)), matches!(c.phase(), Phase::Open(_) | Phase::Continuous))
        }))
    }
}
fn restored(model: Hash64, open: Listing, p: Profile) -> ResultV<Book> {
    if open.model != model {
        return Err(bad());
    }
    Book::listing(open, p.rules()).map_err(|_| bad())
}
fn restore_order(book: &mut Book, mut start: Listing, p: Profile, key: Hash64, row: Pending) -> ResultV<()> {
    if row.0.2 != slot(start) || book.model != row.0.0 {
        return Err(bad());
    }
    // Reconstruct at the original round start. A frozen intake does not
    // retroactively disqualify orders already present on the selected branch.
    start.observed = start.opened + u64::from(start.settled) * ROUND_MS;
    start.tested = 0;
    start.cutoff = None;
    book.submit_listing(start, p.listing.ok_or_else(bad)?, key, limit(row), creator(row)).map_err(|_| bad())?;
    Ok(())
}
fn creator(row: Pending) -> Creator {
    if row.2.1 { Creator::LegacyRegistered } else { Creator::Genesis }
}

// Due IDs are ordered as in OPEN, so orders on one market need not be adjacent.
// Cache only the elapsed time of a validated continuous clock, never the
// expiry decision. One market needs no allocation. Each additional key
// corresponds to at least one of the at most max_orders pending rows.
#[derive(Default)]
struct ExpiryClocks {
    first: Option<(Hash64, u64)>,
    others: BTreeMap<Hash64, u64>,
}

impl ExpiryClocks {
    fn expired(&mut self, row: &Pending, daa: u64, load: impl FnOnce(Hash64) -> ResultV<Listing>) -> ResultV<bool> {
        let (model, _, period, _) = row.0;
        if period != CONTINUOUS {
            return Err(bad());
        }
        let checked = || {
            let clock = load(model)?;
            if slot(clock) != CONTINUOUS {
                return Err(bad());
            }
            Ok(clock.elapsed())
        };
        let elapsed = match self.first {
            None => {
                let elapsed = checked()?;
                self.first = Some((model, elapsed));
                elapsed
            }
            Some((first, elapsed)) if first == model => elapsed,
            Some(_) => match self.others.entry(model) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => *entry.insert(checked()?),
            },
        };
        Ok(row.1.3 < elapsed || row.2.0 < daa)
    }
}

pub(super) fn advance(b: &mut TransitionBuilder<'_>, ctx: &PalwBlockContextV2, p: Profile, now: u64) -> ResultV<()> {
    let r = db(&b.state)?;
    let mut updates = BTreeMap::new();
    for (k, raw) in entries(r, ACTIVE) {
        let model = id(k)?;
        let (old, rank): State = borsh::from_slice(raw).map_err(|_| bad())?;
        if updates.len() >= MAX_ACTIVE || rank != 0 || model != old.model || old.settled >= ROUNDS || !trial_draws(old) {
            return Err(bad());
        }
        // The isolated v6 network has no adopted random provider. Fail closed
        // at the first missing draw. Never derive a deadline from a block hash.
        let next = old.advance(now, |_| None).map_err(|_| bad())?;
        updates.insert(model, (old, next));
    }
    let new = entries(r, NEW)
        .take(MAX_ACTIVE - updates.len() + 1)
        .map(|(k, v)| Ok((id(k)?, borsh::from_slice::<Hash64>(v).map_err(|_| bad())?)))
        .collect::<ResultV<Vec<_>>>()?;
    if new.len() + updates.len() > MAX_ACTIVE {
        return Err(bad());
    }
    let mut groups = BTreeMap::new();
    let mut due = 0;
    let mut releases = Vec::new();
    let mut clocks = ExpiryClocks::default();
    expiry::visit_due(&b.state, p, &updates, now, ctx.daa_score, |key, row| {
        fee::pending(r, row)?;
        let model = row.0.0;
        if let Some(&(old, next)) = updates.get(&model) {
            if old.settled != next.settled {
                let (rows, _, who) = groups.entry(model).or_insert_with(|| (Vec::new(), old, creator(row)));
                if *who != creator(row) {
                    return Err(bad());
                }
                rows.push((key, row));
                due += 1;
            }
        } else if clocks.expired(&row, ctx.daa_score, |id| Ok(state(r, id, now)?.ok_or_else(bad)?.0))? {
            releases.push((key, row));
        } else {
            return Err(bad());
        }
        Ok(())
    })?;
    drop(clocks);
    let mut closing = independent::rebuild(p, &groups, due, |model, (rows, old, who)| {
        let mut book = restored(model, *old, p).ok()?;
        for &(key, row) in rows {
            restore_order(&mut book, *old, p, key, row).ok()?;
        }
        Some((book, *who))
    })?;
    // All due auctions and expired continuous orders share the same
    // global order count and may share a cash owner. Use the validated
    // OPEN rows above, in expiry then model/order-ID order. No fresh scan
    // or per-order write of a shared index is needed at the boundary.
    for (book, _) in closing.values() {
        reservations::verify_levels(&b.state, book)?;
    }
    let retiring = releases.iter().chain(groups.values().flat_map(|(rows, _, _)| rows));
    let holds = reservations::plan_execution(&b.state, p, retiring.map(|&(_, row)| (row, 0)), None)?;
    drop(groups);
    reservations::apply(b, holds)?;
    for (key, row) in releases {
        continuous::finish_release(b, ctx, p, key, row, 3)?;
    }
    for (model, (old, next)) in updates {
        if let Some((book, who)) = closing.remove(&model) {
            close(b, ctx, model, book, who, next.elapsed(), Some(next))?;
        }
        if next.settled == ROUNDS {
            b.write_kernel_row(TABLE, index(ACTIVE, model), None)?;
            b.write_kernel_row_encoded_v1(TABLE, &index(RUN, model), Some(&(next, 0u64)))?;
        } else if (old.settled, old.tested) != (next.settled, next.tested) {
            b.write_kernel_row_encoded_v1(TABLE, &index(ACTIVE, model), Some(&(next, 0u64)))?;
        }
    }
    for (model, block) in new {
        if ctx.block != block || state(db(&b.state)?, model, now)?.is_some() {
            return Err(bad());
        }
        let clock = Listing::new(model, block, now).map_err(|_| bad())?;
        b.write_kernel_row(TABLE, index(NEW, model), None)?;
        b.write_kernel_row_encoded_v1(TABLE, &index(ACTIVE, model), Some(&(clock, 0u64)))?;
    }
    Ok(())
}

pub(super) fn snapshot(
    r: &Route,
    clock: Option<Clock>,
    refunded: &BTreeSet<Hash64>,
    payouts: Option<&BTreeMap<Hash64, PalwPayoutV2>>,
) -> ResultV<()> {
    let Some((start, now, p)) = clock.filter(|c| c.2.listing.is_some()) else {
        if entries(r, ROOT).next().is_some() {
            return Err(bad());
        }
        return Ok(());
    };
    let now = now - start;
    if entries(r, NEW).next().is_some() || entries(r, ACTIVE).take(MAX_ACTIVE + 1).count() > MAX_ACTIVE {
        return Err(bad());
    }
    for (k, _) in entries(r, ACTIVE).chain(entries(r, RUN)) {
        state(r, id(k)?, now)?.ok_or_else(bad)?;
    }
    let mut totals = BTreeMap::new();
    let mut auctions = BTreeMap::new();
    let mut continuous = BTreeMap::new();
    let mut ranks = 0;
    for (i, (k, raw)) in entries(r, OPEN).enumerate() {
        let key = id(k)?;
        let row = decode(raw)?;
        let model = row.0.0;
        let (c, last) = state(r, model, now)?.ok_or_else(bad)?;
        if i >= p.max_orders as usize
            || fee::pending(r, row).is_err()
            || row.0.2 != slot(c)
            || [FILL, CANCEL].iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, key))))
            || refunded.contains(&key)
            || payouts.is_some_and(|v| v.contains_key(&palw_model_refund_payout_key_v1(&key)))
        {
            return Err(bad());
        }
        reservations::rebuild(&mut totals, p, row)?;
        if c.settled == ROUNDS {
            if row.1.3 < c.elapsed() {
                return Err(bad());
            }
            let (orders, _, _) = continuous.entry(model).or_insert((Vec::new(), last, creator(row)));
            orders.push((key, continuous::resting(r, key, row)?));
            ranks += 1;
        } else {
            let book = match auctions.entry(model) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(restored(model, c, p)?),
            };
            restore_order(book, c, p, key, row)?;
        }
    }
    independent::rebuild(p, &continuous, ranks, |_, (orders, last, who)| {
        Clob::restore(p.rules(), *who, *last, orders.iter().copied()).ok().map(|_| ())
    })?;
    if ranks != entries(r, RANK).count() || !reservations::matches(r, &totals) {
        return Err(bad());
    }
    audit::verify(r, p)
}

// No cache survives a block, rollback, expiry pass or selected-branch change.
pub(super) type Books = BTreeMap<Hash64, Clob>;

fn ordered(orders: &[AcceptedOrder]) -> impl Iterator<Item = AcceptedOrder> + '_ {
    fn priority(a: &&AcceptedOrder) -> bool {
        matches!(a.0, AuthenticatedAction::Trade { order: Order { side: Side::Cancel { period: CONTINUOUS, .. }, .. }, .. })
    }
    orders.iter().filter(priority).chain(orders.iter().filter(|a| !priority(a))).copied()
}

pub(in crate::palw_state_v2) fn fold_orders(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    orders: &[AcceptedOrder],
) -> ResultV<()> {
    if orders.is_empty() {
        return Ok(());
    }
    let sources = Sources::at(b.extras, ctx.daa_score);
    fold_with_sources(b, ctx, orders, &sources)
}

fn fold_with_sources(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    orders: &[AcceptedOrder],
    sources: &Sources,
) -> ResultV<()> {
    if let Some(p) = b.extras.batch_auction.filter(|p| p.listing.is_some()) {
        let mut books = Books::new();
        let mut remaining = p.max_orders;
        let mut cold = true;
        for a in ordered(orders) {
            if let AuthenticatedAction::Trade { order, payer, txid } = a.0
                && order.tag() == TAG
            {
                if remaining == 0 {
                    refund(b, ctx, txid, payer, order.side.deposit().map_or(0, |v| v.0))?;
                    continue;
                }
                if cold && matches!(order.side, Side::Limit { period: CONTINUOUS, .. }) {
                    cold = false;
                    if remaining > 1 && open_count(&b.state) != 0 {
                        books = independent::warm(b, ctx, p, orders).unwrap_or_default();
                    }
                }
                remaining -= 1;
                apply_cached(b, ctx, order, payer, txid, sources.permits(a.1), &mut books)?;
            } else {
                fold(b, ctx, a)?;
            }
        }
    } else {
        // Keep the legacy ordering and per-order book. Reuse the same
        // permit index even if the listing profile has not started.
        for &a in orders {
            if let AuthenticatedAction::Trade { order, payer, txid } = a.0
                && order.tag() == TAG
            {
                apply_cached(b, ctx, order, payer, txid, sources.permits(a.1), &mut Books::new())?;
            } else {
                fold(b, ctx, a)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::palw_state_v2::moe3_order) mod tests;
