//! RFC-0016 §11.7.3. Persist each opening and each populated close once.
//! Reading a price never needs the current reserves, an RPC quote, a new
//! committee, or a traversal of the historical fill log.
use super::*;
use crate::palw_model_market_v1::moe3::auction::Clearing;
use crate::palw_native_resource_v1::wire::wire_struct;
use borsh::{BorshDeserialize, BorshSerialize};

mod restore;
pub(super) use restore::{check_fills, edge, replay, snapshot};
#[cfg(test)]
mod tests;

const BAND: &[u8] = b"MOE3/listing/v1/price-v7/";
const DEAL: &[u8] = b"MOE3/listing/v1/clearing-v7/";
const QUOTE: &[u8] = b"MOE3/listing/v1/quote-v7/";
const STEP: u64 = 5_000;
type Anchor = (Hash64, u64); // block and selected blue score, never DAA
type Quote = (u64, Option<u32>, u64); // last 5s boundary, tick, lots. Absent when suppressed.

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Band {
    listing: Hash64,
    policy: Policy,
    // Only round zero carries the actual opening X,U. A later LP change
    // or buy cannot reprice an opening.
    reserves: Option<(u128, u128)>,
    prefix: Option<Anchor>,
    source: Option<Hash64>,
}
wire_struct!(Band; Hash64,Policy,Option<(u128,u128)>,Option<Anchor>,Option<Hash64>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Deal {
    receipt: Hash64,
    blue: u64,
    qualified: bool,
}
wire_struct!(Deal; Hash64,u64,bool);

pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    let round = |prefix: &[u8]| k.strip_prefix(prefix).is_some_and(|s| s.len() == 65 && s[64] < ROUNDS);
    if round(BAND) {
        Some(Band::scan_native_wire_v1(r))
    } else if round(DEAL) {
        Some(Deal::scan_native_wire_v1(r))
    } else if k.strip_prefix(QUOTE).is_some_and(|s| s.len() == 64) {
        Some(Quote::scan_native_wire_v1(r))
    } else {
        None
    }
}

fn row(prefix: &[u8], model: Hash64, round: u8) -> Vec<u8> {
    [prefix, model.as_byte_slice(), &[round]].concat()
}

fn load<T: BorshDeserialize>(r: &Route, k: Vec<u8>) -> ResultV<Option<T>> {
    r.aux.get(&(TABLE, k)).map(|v| borsh::from_slice(v).map_err(|_| bad())).transpose()
}

fn band(r: &Route, model: Hash64, round: u8) -> ResultV<Band> {
    load(r, row(BAND, model, round))?.ok_or_else(bad)
}

fn write_once<T: BorshSerialize>(b: &mut TransitionBuilder<'_>, k: Vec<u8>, v: &T) -> ResultV<()> {
    if db(&b.state)?.aux.contains_key(&(TABLE, k.clone())) {
        return Err(bad());
    }
    b.write_kernel_row_encoded_v1(TABLE, &k, Some(v))
}

pub(in crate::palw_state_v2::moe3_order::batch) fn policy(r: &Route, p: Profile, model: Hash64, period: u64) -> ResultV<Policy> {
    let base = p.listing.ok_or_else(bad)?;
    if !control::enabled(r) || period == CONTINUOUS {
        return Ok(base);
    }
    let n = period.checked_sub(ROUND_BASE).filter(|n| *n < u64::from(ROUNDS)).ok_or_else(bad)? as u8;
    let price = band(r, model, n)?.policy;
    if base.with_reference(p.rules(), price.reference).map_err(|_| bad())? != price {
        return Err(bad());
    }
    Ok(price)
}

pub(super) fn open(b: &mut TransitionBuilder<'_>, p: Profile, c: Listing) -> ResultV<()> {
    if c.settled != 0 || c.observed != c.opened || c.listing == Hash64::default() {
        return Err(bad());
    }
    let m = b.state.read_moe3_market(c.model)?.ok_or_else(bad)?;
    let x = m.effective_reserve().map_err(|_| bad())?;
    let policy = p.listing.ok_or_else(bad)?.opening_band(p.rules(), x, m.inventory).map_err(|_| bad())?;
    write_once(
        b,
        row(BAND, c.model, 0),
        &Band { listing: c.listing, policy, reserves: Some((x, m.inventory)), prefix: None, source: None },
    )
}

// Count distinct owners with nonzero fills on each side, never the pool.
// Only user-user lots count toward the volume requirement.
#[derive(Default)]
struct Owners([BTreeSet<Hash64>; 2]);
impl Owners {
    fn add(&mut self, owner: Hash64, buy: bool, filled: u64) -> ResultV<()> {
        if filled > 0 {
            if owner == Hash64::default() || self.0[usize::from(!buy)].contains(&owner) {
                return Err(bad());
            }
            self.0[usize::from(buy)].insert(owner);
        }
        Ok(())
    }
    fn qualified(&self, matched: u64) -> bool {
        matched >= 4 && self.0.iter().all(|set| set.len() >= 2)
    }
}

pub(in crate::palw_state_v2::moe3_order::batch) fn record(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    book: &Book,
    result: &Clearing,
    digest: Hash64,
) -> ResultV<()> {
    let r = db(&b.state)?;
    if !control::enabled(r) {
        return Ok(());
    }
    let n = u8::try_from(book.period).map_err(|_| bad())?;
    let price = band(r, book.model, n)?.policy;
    if n >= ROUNDS || result.tick.is_some_and(|k| !(price.low..=price.high).contains(&k)) {
        return Err(bad());
    }
    let mut owners = Owners::default();
    for (&id, fill) in &result.fills {
        let order = book.orders().get(&id).ok_or_else(bad)?;
        owners.add(order.owner, order.side == Direction::Buy, fill.lots)?;
    }
    let deal = Deal { receipt: digest, blue: ctx.blue_score, qualified: owners.qualified(result.matched) };
    write_once(b, row(DEAL, book.model, n), &deal)
}

impl Deal {
    fn receipt(self, r: &Route, model: Hash64, n: u8) -> ResultV<Receipt> {
        let receipt = read::<Receipt>(r, CLOSE, self.receipt)?.ok_or_else(bad)?;
        let ((block, m, period, root), (price, matched, _, _, leg), _) = receipt;
        let p = band(r, model, n)?.policy;
        if model != m
            || period != u64::from(n)
            || receipt_id(block, m, period, root) != self.receipt
            || (leg != 0 && fee::rate(r, model)? != Creator::Developer)
            || price % 95 != 0
            || (price != 0 && !(u64::from(p.low)..=u64::from(p.high)).contains(&(price / 95)))
            || self.qualified && (matched < 4 || price == 0)
        {
            return Err(bad());
        }
        Ok(receipt)
    }
    fn confirmed(self, block: Hash64, anchor: Anchor) -> bool {
        self.blue < anchor.1 || self.blue == anchor.1 && block == anchor.0
    }
}

fn next_band(r: &Route, p: Profile, model: Hash64, n: u8, prefix: Option<Anchor>) -> ResultV<Band> {
    let previous = band(r, model, n.checked_sub(1).ok_or_else(bad)?)?;
    let mut next = Band { reserves: None, prefix, ..previous };
    let Some(anchor) = prefix else { return Ok(next) };
    // An unavailable or shorter prefix cannot undo a source already used
    // on this branch. Reorg restores the prior immutable Band itself.
    let floor = if let Some(source) = previous.source {
        let ((_, m, period, _), _, _) = read::<Receipt>(r, CLOSE, source)?.ok_or_else(bad)?;
        if m != model || period >= u64::from(n) {
            return Err(bad());
        }
        (period as u8) + 1
    } else {
        0
    };
    // The newest eligible close dominates even when already used. Never
    // fall through to a stale older close. Distinct receipts at equal DAA
    // retain independent positions in the selected prefix.
    for i in (n.saturating_sub(4).max(floor)..n).rev() {
        let Some(deal) = load::<Deal>(r, row(DEAL, model, i))? else { continue };
        let ((block, ..), (price, ..), _) = deal.receipt(r, model, i)?;
        if !deal.qualified || !deal.confirmed(block, anchor) {
            continue;
        }
        if previous.source != Some(deal.receipt) {
            let tick = u32::try_from(price / 95).map_err(|_| bad())?;
            next.policy = previous.policy.next_band(p.rules(), tick).map_err(|_| bad())?;
            next.source = Some(deal.receipt);
        }
        break;
    }
    Ok(next)
}

fn boundary(c: Listing) -> u64 {
    c.elapsed() / STEP * STEP
}

pub(super) fn advance(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    p: Profile,
    old: Listing,
    next: Listing,
) -> ResultV<()> {
    if old.model != next.model || old.listing != next.listing || next.settled < old.settled || next.settled > ROUNDS {
        return Err(bad());
    }
    let r = db(&b.state)?;
    if !control::enabled(r) {
        return Ok(());
    }
    let model = old.model;
    let changed = old.settled != next.settled;
    if changed {
        let prefix = b.extras.batch_confirmed;
        if prefix.is_some_and(|(id, blue)| id == Hash64::default() || blue >= ctx.blue_score) {
            return Err(bad());
        }
        for n in old.settled + 1..=next.settled.min(ROUNDS - 1) {
            let value = next_band(db(&b.state)?, p, model, n, prefix)?;
            if value.listing != old.listing {
                return Err(bad());
            }
            write_once(b, row(BAND, model, n), &value)?;
        }
    } else {
        // The per-model clock may only be journaled at phase transitions.
        // The parent book clock, not that sparse row, guards resampling.
        let (origin, last, _): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        let elapsed = last.checked_sub(origin).and_then(|ms| ms.checked_sub(old.opened)).ok_or_else(bad)?;
        if elapsed / STEP == next.elapsed() / STEP {
            return Ok(());
        }
    }
    let prev = read::<Quote>(db(&b.state)?, QUOTE, model)?;
    let sample = if changed
        || b.state.bmr1_retirement(model).is_some()
        || !b.state.model_mining_authorized_at_cut(model, ctx.daa_score, b.extras.current_protocol_cut)
    {
        None
    } else {
        indication::sample(&b.state, next, p, ctx.daa_score)?.map(|(k, lots)| (boundary(next), k, lots))
    };
    if prev != sample {
        b.write_kernel_row_encoded_v1(TABLE, &index(QUOTE, model), sample.as_ref())?;
    }
    Ok(())
}

pub(super) fn display(r: &Route, c: Listing) -> ResultV<(Option<Hash64>, u64, Option<(Option<u32>, u64)>)> {
    let selected = band(r, c.model, c.settled)?;
    let quote = read::<Quote>(r, QUOTE, c.model)?;
    let at = boundary(c);
    if selected.listing != c.listing
        || quote.is_some_and(|(ms, k, lots)| {
            ms != at
                || k.is_some() != (lots != 0)
                || k.is_some_and(|tick| !(selected.policy.low..=selected.policy.high).contains(&tick))
        })
    {
        return Err(bad());
    }
    Ok((selected.source, at, quote.map(|(_, k, lots)| (k, lots))))
}
