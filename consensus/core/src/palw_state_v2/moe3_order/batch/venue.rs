//! Isolated v6 and contract-bound T13 listings. One authenticated start per
//! new market. No implicit adoption of an earlier market. Rolling clock rows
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
pub(crate) mod control;
pub mod supply;
pub(super) mod pricing;
pub(super) mod replay;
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
// Internal ledger periods keep their existing representation. The ALL
// signature, payer sink and transaction ID always cover the original wire
// period, including the rules version, market stage and round.
pub const MARKET_1_ROUND_BASE: u64 = 0x4c4d_0701_0000_0000;
pub const MARKET_1_CONTINUOUS: u64 = 0x4c4d_0702_0000_0000;
pub const ROUND_BASE: u64 = 0x4c4d_0601_0000_0000;
pub const CONTINUOUS: u64 = 0x4c4d_0602_0000_0000;
pub fn period_v7(signed: u64) -> bool {
    signed == MARKET_1_CONTINUOUS || (MARKET_1_ROUND_BASE..MARKET_1_ROUND_BASE + u64::from(ROUNDS)).contains(&signed)
}

pub fn internal_period(v7: bool, signed: u64) -> Option<u64> {
    let (first, running) = if v7 { (MARKET_1_ROUND_BASE, MARKET_1_CONTINUOUS) } else { (ROUND_BASE, CONTINUOUS) };
    if signed == running { return Some(CONTINUOUS); }
    signed.checked_sub(first).filter(|n| *n < u64::from(ROUNDS)).map(|n| ROUND_BASE + n)
}

pub fn signed_period(v7: bool, internal: u64) -> Option<u64> {
    let period = internal_period(false, internal)?;
    Some(if !v7 { period } else if period == CONTINUOUS { MARKET_1_CONTINUOUS } else { MARKET_1_ROUND_BASE + (period - ROUND_BASE) })
}

pub fn internal_order(v7: bool, mut order: Order) -> Option<Order> {
    let period = match &mut order.side {
        Side::Limit { period, .. } | Side::Replace { period, .. } | Side::Cancel { period, .. } => period,
        _ => return None,
    };
    *period = internal_period(v7, *period)?;
    Some(order)
}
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
    if let Some(out) = control::scan(k, r).or_else(|| supply::scan(k, r)).or_else(|| pricing::scan(k, r)) {
        return Some(out);
    }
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
    if control::enabled(r) {
        control::check_clock(r, clock)?;
    } else if !trial_draws(clock) {
        return Err(bad());
    }
    Ok(Some((clock, rank)))
}
pub(super) fn tick_allowed(s: &PalwChainStateV2, p: Profile, model: Hash64, period: u64, tick: u32) -> ResultV<bool> {
    if period == CONTINUOUS { return Ok((1..=p.max_tick).contains(&tick)); }
    let band = pricing::policy(db(s)?, p, model, period)?;
    Ok((band.low..=band.high).contains(&tick))
}
fn slot(c: Listing) -> u64 {
    if c.settled == ROUNDS { CONTINUOUS } else { ROUND_BASE + u64::from(c.settled) }
}
/// Static part of local signing, relay and template selection. Defer orders
/// that cannot fit even the first instant of their signed phase. Never infer
/// a market clock or the final DAA of a round from local time.
pub(in crate::palw_state_v2::moe3_order) fn listing_terms_fit(p: Profile, order: Order, daa: u64) -> bool {
    use crate::palw_model_market_v1::moe3::auction::listing::SWITCH_MS;
    if p.listing.is_none() { return false; }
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
        })
}

impl PalwChainStateV2 {
    pub fn t13_listing_enabled(&self) -> bool {
        self.kernel_route.as_ref().is_some_and(control::enabled)
    }
    pub fn market_phase(&self, model: Hash64) -> ResultV<Option<(u64, u64, bool, bool)>> {
        let Some((period, elapsed, intake, cancel)) = self.internal_market_phase(model)? else { return Ok(None) };
        let signed = signed_period(self.t13_listing_enabled(), period).ok_or_else(bad)?;
        Ok(Some((signed, elapsed, intake, cancel)))
    }
    pub(super) fn internal_market_phase(&self, model: Hash64) -> ResultV<Option<(u64, u64, bool, bool)>> {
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
fn restore_order(r: &Route, book: &mut Book, mut start: Listing, p: Profile, key: Hash64, row: Pending) -> ResultV<()> {
    if row.0.2 != slot(start) || book.model != row.0.0 {
        return Err(bad());
    }
    // Reconstruct at the original round start. A frozen intake does not
    // retroactively disqualify orders already present on the selected branch.
    start.observed = start.opened + u64::from(start.settled) * ROUND_MS;
    start.tested = 0;
    start.cutoff = None;
    book.submit_listing(start, pricing::policy(r, p, start.model, slot(start))?, key, limit(row), creator(r, row)?).map_err(|_| bad())?;
    Ok(())
}
fn creator(r: &Route, row: Pending) -> ResultV<Creator> {
    fee::pending(r, row)?;
    fee::rate(r, row.0.0)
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

pub(super) fn advance(b: &mut TransitionBuilder<'_>, ctx: &PalwBlockContextV2, p: Profile, origin: u64, now: u64) -> ResultV<()> {
    let r = db(&b.state)?;
    let adopted = control::enabled(r);
    let mut updates = BTreeMap::new();
    for (k, raw) in entries(r, ACTIVE) {
        let model = id(k)?;
        let (old, rank): State = borsh::from_slice(raw).map_err(|_| bad())?;
        if updates.len() >= MAX_ACTIVE || rank != 0 || model != old.model || old.settled >= ROUNDS || (!adopted && !trial_draws(old)) {
            return Err(bad());
        }
        updates.insert(model, (old, old));
    }
    let new = entries(r, NEW)
        .take(MAX_ACTIVE - updates.len() + 1)
        .map(|(k, v)| Ok((id(k)?, borsh::from_slice::<Hash64>(v).map_err(|_| bad())?)))
        .collect::<ResultV<Vec<_>>>()?;
    if new.len() + updates.len() > MAX_ACTIVE {
        return Err(bad());
    }
    // The parent order set is still intact here. No operation at this
    // position can enter the freeze, including one at exactly the boundary.
    for (old, next) in updates.values_mut() {
        *next = if adopted {
            control::advance(b, ctx, p, origin, *old, now)?
        } else {
            // Preserve the isolated v6 missing-draw contract byte for byte.
            old.advance(now, |_| None).map_err(|_| bad())?
        };
    }
    let r = db(&b.state)?;
    let mut groups = BTreeMap::new();
    let mut due = 0;
    let mut releases = Vec::new();
    let mut clocks = ExpiryClocks::default();
    expiry::visit_due(&b.state, p, &updates, now, ctx.daa_score, |key, row| {
        fee::pending(r, row)?;
        let model = row.0.0;
        if let Some(&(old, next)) = updates.get(&model) {
            if old.settled != next.settled {
                let (rows, _, who) = groups.entry(model).or_insert((Vec::new(), old, creator(r, row)?));
                if *who != creator(r, row)? {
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
            restore_order(r, &mut book, *old, p, key, row).ok()?;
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
        if adopted {
            pricing::advance(b, ctx, p, old, next)?;
        }
        if next.settled == ROUNDS {
            b.write_kernel_row(TABLE, index(ACTIVE, model), None)?;
            b.write_kernel_row_encoded_v1(TABLE, &index(RUN, model), Some(&(next, 0u64)))?;
        } else if (old.settled, old.tested, old.cutoff) != (next.settled, next.tested, next.cutoff) {
            b.write_kernel_row_encoded_v1(TABLE, &index(ACTIVE, model), Some(&(next, 0u64)))?;
        }
    }
    for (model, block) in new {
        let route = db(&b.state)?;
        if (ctx.block != block && !(adopted && now == 0 && !route.aux.contains_key(&(TABLE,CLOCK.to_vec()))
            && control::genesis_opening(route,p,model,block))) || state(route, model, now)?.is_some() {
            return Err(bad());
        }
        let clock = Listing::new(model, block, now).map_err(|_| bad())?;
        if adopted {
            control::open(b, ctx, origin, clock)?;
            pricing::open(b, p, clock)?;
        }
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
    control::snapshot(r, clock)?;
    pricing::snapshot(r, clock)?;
    supply::snapshot(r)?;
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
            let (orders, _, _) = continuous.entry(model).or_insert((Vec::new(), last, creator(r, row)?));
            orders.push((key, continuous::resting(r, key, row)?));
            ranks += 1;
        } else {
            let book = match auctions.entry(model) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(restored(model, c, p)?),
            };
            restore_order(r, book, c, p, key, row)?;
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

fn ordered(orders: &[AcceptedOrder], v7: bool) -> impl Iterator<Item = AcceptedOrder> + '_ {
    let priority = move |a: &&AcceptedOrder| {
        matches!(a.0, AuthenticatedAction::Trade { order: Order { side: Side::Cancel { period, .. }, .. }, .. }
            if internal_period(v7, period) == Some(CONTINUOUS))
    };
    orders.iter().filter(priority).chain(orders.iter().filter(move |a| !priority(a))).copied()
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
        let v7 = b.state.t13_listing_enabled();
        for a in ordered(orders, v7) {
            if let AuthenticatedAction::Trade { order, payer, txid } = a.0
                && order.tag() == TAG
            {
                if remaining == 0 {
                    refund(b, ctx, txid, payer, order.side.deposit().map_or(0, |v| v.0))?;
                    continue;
                }
                if cold && matches!(order.side, Side::Limit { period, .. } if internal_period(v7,period) == Some(CONTINUOUS)) {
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
