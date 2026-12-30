//! RFC-0016 §11.7. Resolve the boundary before the current position's
//! orders. A pending freeze deliberately closes admission without closing
//! settlement. Only evidence selected on a later edge may reopen intake.
use super::*;
use crate::palw_model_market_v1::moe3::auction::listing::{RANDOM_MS, SLOT_MS};
use crate::palw_native_resource_v1::wire::wire_struct;
use borsh::{BorshDeserialize, BorshSerialize};
use sha2::{Digest, Sha256};

mod restore;
pub(in crate::palw_state_v2::moe3_order::batch) use restore::check_replay;
pub(super) use restore::snapshot;
#[cfg(test)]
mod tests;

type Contract = (Hash64, Hash64, Hash64); // network, genesis, book
const TERMS: &[u8] = b"MOE3/listing/v7/contract";
const ROUND: &[u8] = b"MOE3/listing/v7/round/";
const EVENT: &[u8] = b"MOE3/listing/v7/boundary/";
const MISSING: PalwStateV2Error = DeltaMismatch("T13-MARKET-1 selected history missing or inconsistent");
const WAIT: u8 = 0;
const CONTINUE: u8 = 1;
const DRAW: u8 = 2;
const UNASSIGNED: u8 = 3;
const TIMEOUT: u8 = 4;
const CONFLICT: u8 = 5;
const REJECTED: u8 = 6;
const LAST: u8 = 7;
const SKIPPED: u8 = 8;
type Point = (Hash64, u64, u64); // selected block, blue score, capped elapsed RateClock
type Proof = (u64, [u8; 32]);

#[derive(Clone, Copy, PartialEq, Eq, Debug, BorshSerialize, BorshDeserialize)]
struct Allocation {
    listing: Hash64,
    start: u64,
    assigned: Point,
    ids: Option<[Hash64; 9]>,
}
wire_struct!(Allocation;Hash64,u64,Point,Option<[Hash64;9]>);

#[derive(Clone, Copy, PartialEq, Eq, Debug, BorshSerialize, BorshDeserialize)]
struct Event {
    frozen: Point,
    input: Hash64,
    decided: Option<Point>,
    proof: Option<Proof>,
    outcome: u8,
}
wire_struct!(Event;Point,Hash64,Option<Point>,Option<Proof>,u8);

pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if k == TERMS {
        Some(Contract::scan_native_wire_v1(r))
    } else if k.strip_prefix(ROUND).is_some_and(|s| s.len() == 65) {
        Some(Allocation::scan_native_wire_v1(r))
    } else if k.strip_prefix(EVENT).is_some_and(|s| s.len() == 66) {
        Some(Event::scan_native_wire_v1(r))
    } else {
        None
    }
}

impl crate::config::params::Params {
    pub fn listing_contract_at(&self, daa: u64) -> Option<Contract> {
        if !self.t13_market_1_at(daa) {
            return None;
        }
        let genesis = self.genesis.hash;
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(genesis));
        Some((network, genesis, self.palw_tx_profile_at(daa)?.t13_market_1?))
    }
}

pub(in crate::palw_state_v2::moe3_order::batch) fn enabled(r: &Route) -> bool {
    r.aux.contains_key(&(TABLE, TERMS.to_vec()))
}

fn contract(r: &Route) -> ResultV<Contract> {
    r.aux_row(TABLE, TERMS).ok_or(MISSING)
}

fn matches(c: Contract, p: Profile, r: &Route) -> bool {
    c.0.as_bytes() == r.header.policy.network_domain
        && c.1 != Hash64::default()
        && p.listing.is_some()
        && crate::palw_tx_profile::TxProfile::market_1_book_id(c.0, c.1, &p) == c.2
}

pub(crate) fn check_contract(r: &Route, expected: Option<Contract>) -> ResultV<()> {
    if enabled(r) != expected.is_some() {
        return Err(MISSING);
    }
    if let Some(required) = expected {
        let (_, _, p): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISSING)?;
        if contract(r)? != required || !matches(required, p, r) {
            return Err(MISSING);
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2::moe3_order::batch) fn activate(b: &mut TransitionBuilder<'_>, p: Profile, opening: bool) -> ResultV<()> {
    let r = db(&b.state)?;
    let expected = b.extras.t13_market_1;
    if !opening {
        return check_contract(r, expected);
    }
    if enabled(r) {
        return Err(MISSING);
    }
    if let Some(c) = expected {
        if !matches(c, p, r) || entries(r, ACTIVE).next().is_some() || entries(r, RUN).next().is_some() {
            return Err(MISSING);
        }
        b.write_kernel_row_encoded_v1(TABLE, TERMS, Some(&c))?;
        if p.activation_daa == 0
            && let Some(models) = b.extras.autonomous_genesis_models.clone()
        {
            for &(model, artifact) in models.iter() {
                let r = db(&b.state)?;
                if genesis_opening(r, p, model, c.1) {
                    if r.aux_row::<Hash64>(TABLE, &key(b'z', model.as_byte_slice())) != Some(artifact) {
                        return Err(MISSING);
                    }
                    let k = index(NEW, model);
                    // A zero-cut registration may already have queued this
                    // opening on the very edge that installs the book.
                    if r.aux.contains_key(&(TABLE, k.clone())) {
                        if r.aux_row::<Hash64>(TABLE, &k) != Some(c.1) {
                            return Err(MISSING);
                        }
                        continue;
                    }
                    b.write_kernel_row_encoded_v1(TABLE, &k, Some(&c.1))?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn genesis_opening(r: &Route, p: Profile, model: Hash64, opening: Hash64) -> bool {
    p.activation_daa == 0
        && contract(r).is_ok_and(|t| t.1 == opening)
        && r.aux_row::<Hash64>(TABLE, &key(b'z', model.as_byte_slice())).is_some()
        && r.aux_row::<Hash64>(TABLE, &index(crate::palw_state_v2::moe3_migration::ACTIVE, model)) == Some(opening)
}

fn coordinate(prefix: &[u8], m: Hash64, round: u8, i: Option<u8>) -> Vec<u8> {
    let mut key = index(prefix, m);
    key.push(round);
    key.extend(i);
    key
}
fn allocation(r: &Route, m: Hash64, round: u8) -> ResultV<Allocation> {
    r.aux_row(TABLE, &coordinate(ROUND, m, round, None)).ok_or(MISSING)
}
pub(super) fn assigned(r: &Route, model: Hash64, n: u8) -> ResultV<(Hash64, u64)> {
    let a = allocation(r, model, n)?;
    Ok((a.assigned.0, a.assigned.1))
}
pub(super) fn reservation_matches(
    r: &Route,
    terms: Contract,
    model: Hash64,
    opening: Hash64,
    round: u8,
    i: u8,
    assigned: Hash64,
    id: Hash64,
) -> bool {
    round < ROUNDS
        && i < 9
        && contract(r).is_ok_and(|t| t == terms)
        && allocation(r, model, round)
            .is_ok_and(|a| a.listing == opening && a.assigned.0 == assigned && a.ids.is_some_and(|ids| ids[usize::from(i)] == id))
}
fn event(r: &Route, m: Hash64, round: u8, i: u8) -> ResultV<Event> {
    r.aux_row(TABLE, &coordinate(EVENT, m, round, Some(i))).ok_or(MISSING)
}
fn selected(ctx: &PalwBlockContextV2, ms: u64) -> Point {
    (ctx.block, ctx.blue_score, ms)
}
fn at(start: u64, i: u8) -> ResultV<u64> {
    start.checked_add(RANDOM_MS + SLOT_MS * u64::from(i)).ok_or(MISSING)
}
fn reduce(bytes: [u8; 32], left: u8) -> Option<u8> {
    let n = u128::from(left);
    if !(2..=10).contains(&n) {
        return None;
    }
    let limit = (1u128 << 64) / n * n;
    for word in bytes.chunks_exact(8) {
        let x = u128::from(u64::from_le_bytes(word.try_into().ok()?));
        if x < limit {
            return Some((x % n) as u8);
        }
    }
    None
}
fn draw(c: Contract, model: Hash64, listing: Hash64, round: u8, i: u8, proof: Proof) -> ResultV<u8> {
    if round >= ROUNDS || i >= 9 {
        return Err(MISSING);
    }
    let terms = (c.1, c.0, 1u8, model, listing, round, i, proof.0, proof.1);
    let d =
        Sha256::new().chain_update(b"MISAKA/T13-MARKET-1/close").chain_update(borsh::to_vec(&terms).map_err(|_| bad())?).finalize();
    Ok(match reduce(d.into(), 10 - i) {
        None => REJECTED,
        Some(0) => DRAW,
        Some(_) => CONTINUE,
    })
}

fn input_root(c: Contract, clock: Listing, i: u8, rows: &BTreeMap<Hash64, Pending>) -> ResultV<Hash64> {
    let bytes = borsh::to_vec(&(c, clock.model, clock.listing, clock.settled, i, rows)).map_err(|_| bad())?;
    Ok(kaspa_hashes::blake2b_512_keyed(b"MISAKA/T13-MARKET-1/freeze", &bytes))
}
fn orders(r: &Route, p: Profile, clock: Listing) -> ResultV<BTreeMap<Hash64, Pending>> {
    let mut rows = BTreeMap::new();
    for value in expiry::market_orders(r, p, clock.model)? {
        let (id, row) = value?;
        if rows.len() >= p.max_orders as usize || row.0.2 != slot(clock) || rows.insert(id, row).is_some() {
            return Err(MISSING);
        }
    }
    Ok(rows)
}

// Only a complete set is usable. Retain the decision even when it was
// negative. Late material cannot replace this round's original allocation.
pub(super) fn open(b: &mut TransitionBuilder<'_>, ctx: &PalwBlockContextV2, origin: u64, clock: Listing) -> ResultV<()> {
    let k = coordinate(ROUND, clock.model, clock.settled, None);
    if clock.settled >= ROUNDS || db(&b.state)?.aux.contains_key(&(TABLE, k.clone())) {
        return Err(MISSING);
    }
    let start = origin.checked_add(clock.opened).and_then(|n| n.checked_add(ROUND_MS * u64::from(clock.settled))).ok_or(MISSING)?;
    let now = origin.checked_add(clock.observed).ok_or(MISSING)?;
    if clock.settled == 0 {
        supply::reserve_market_at(b, ctx, clock.model, clock.listing, start)?;
    }
    let ids = supply::allocate(b, ctx, clock.model, clock.listing, clock.settled, start)?;
    if start > now || ids.is_some_and(|ids| ids.contains(&Hash64::default()) || BTreeSet::from(ids).len() != 9) {
        return Err(MISSING);
    }
    let row = Allocation { listing: clock.listing, start, assigned: selected(ctx, now), ids };
    b.write_kernel_row_encoded_v1(TABLE, &k, Some(&row))
}

fn settle_pending(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    now: u64,
    clock: &mut Listing,
    row: Allocation,
    terms: Contract,
) -> ResultV<()> {
    let i = clock.tested.checked_sub(1).ok_or(MISSING)?;
    let mut e = event(db(&b.state)?, clock.model, clock.settled, i)?;
    if e.outcome != WAIT {
        return Ok(());
    }
    if i >= 9 || e.frozen.1 >= ctx.blue_score || e.frozen.0 == ctx.block || e.frozen.2 > now {
        return Err(MISSING);
    }
    let id = row.ids.ok_or(MISSING)?[usize::from(i)];
    let deadline = at(row.start, i + 1)?;
    e.outcome = if now >= deadline {
        // Even a timeout must reopen the original assignment and freeze.
        // An absent local row or an overlooked certificate is not a timeout.
        supply::check_event(db(&b.state)?, id, Some((e.frozen, e.input)), None, false, None)?;
        TIMEOUT
    } else {
        match supply::release(b, ctx, id, e.frozen.0, e.input, now)? {
            None => return Ok(()),
            Some((_, None)) => CONFLICT,
            Some((sequence, Some(seed))) => {
                let proof = (sequence, seed);
                e.proof = Some(proof);
                draw(terms, clock.model, clock.listing, clock.settled, i, proof)?
            }
        }
    };
    e.decided = Some(selected(ctx, now));
    if e.outcome == CONTINUE {
        clock.cutoff = None;
    }
    let k = coordinate(EVENT, clock.model, clock.settled, Some(i));
    b.write_kernel_row_encoded_v1(TABLE, &k, Some(&e))
}

pub(super) fn advance(
    b: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    p: Profile,
    origin: u64,
    mut clock: Listing,
    elapsed: u64,
) -> ResultV<Listing> {
    let r = db(&b.state)?;
    let terms = contract(r)?;
    clock.validate().map_err(|_| bad())?;
    check_clock(r, clock)?;
    if elapsed < clock.observed {
        return Err(MISSING);
    }
    let now = origin.checked_add(elapsed).ok_or(MISSING)?;
    clock.observed = elapsed;
    let first = clock.settled;
    while clock.settled < ROUNDS {
        let row = allocation(db(&b.state)?, clock.model, clock.settled)?;
        if row.listing != clock.listing || row.start.checked_sub(origin) != Some(clock.opened + u64::from(clock.settled) * ROUND_MS) {
            return Err(MISSING);
        }
        if clock.cutoff.is_some() {
            settle_pending(b, ctx, now, &mut clock, row, terms)?;
        }
        let i = clock.tested;
        if clock.cutoff.is_none() && i < 10 && now >= at(row.start, i)? {
            let k = coordinate(EVENT, clock.model, clock.settled, Some(i));
            let r = db(&b.state)?;
            if r.aux.contains_key(&(TABLE, k.clone())) {
                return Err(MISSING);
            }
            // When crossing several rounds the retained OPEN rows still
            // belong to the first one; no orders existed in skipped rounds.
            let accepted = if first == clock.settled { orders(r, p, clock)? } else { BTreeMap::new() };
            let input = input_root(terms, clock, i, &accepted)?;
            let outcome = if i == 9 {
                LAST
            } else if let Some(ids) = row.ids {
                if now >= at(row.start, i + 1)? {
                    SKIPPED
                } else {
                    supply::freeze(b, ctx, ids[usize::from(i)], input, now)?;
                    WAIT
                }
            } else {
                UNASSIGNED
            };
            let frozen = selected(ctx, now);
            let record = Event { frozen, input, outcome, decided: (outcome != WAIT).then_some(frozen), proof: None };
            b.write_kernel_row_encoded_v1(TABLE, &k, Some(&record))?;
            clock.tested += 1;
            clock.cutoff = Some(at(ROUND_MS * u64::from(clock.settled), i)?);
        }
        if now.checked_sub(row.start).ok_or(MISSING)? < ROUND_MS {
            break;
        }
        if clock.cutoff.is_none() {
            return Err(MISSING);
        }
        if let Some(ids) = row.ids {
            supply::finish(b, ctx, &ids)?;
        }
        clock.settled += 1;
        clock.tested = 0;
        clock.cutoff = None;
        if clock.settled < ROUNDS {
            open(b, ctx, origin, clock)?;
        } else {
            supply::end_market(b, ctx, clock.model, clock.listing)?;
        }
    }
    clock.validate().map_err(|_| bad())?;
    Ok(clock)
}

fn latest(r: &Route, clock: Listing) -> ResultV<Option<Event>> {
    clock.tested.checked_sub(1).map(|i| event(r, clock.model, clock.settled, i)).transpose()
}

pub(super) fn check_clock(r: &Route, clock: Listing) -> ResultV<()> {
    if clock.settled == ROUNDS {
        return Ok(());
    }
    let row = allocation(r, clock.model, clock.settled)?;
    if row.listing != clock.listing || latest(r, clock)?.is_some_and(|e| e.outcome != CONTINUE) != clock.cutoff.is_some() {
        return Err(MISSING);
    }
    Ok(())
}

pub(super) fn waiting(r: &Route, model: Hash64) -> ResultV<bool> {
    if !enabled(r) {
        return Ok(false);
    }
    let Some((c, _)) = read::<State>(r, ACTIVE, model)? else { return Ok(false) };
    Ok(latest(r, c)?.is_some_and(|e| e.outcome == WAIT))
}

pub(super) fn observation(r: &Route, model: Hash64) -> ResultV<Option<serde_json::Value>> {
    if !enabled(r) {
        return Ok(None);
    }
    let Some((c, _)) = read::<State>(r, ACTIVE, model)?.or(read::<State>(r, RUN, model)?) else { return Ok(None) };
    let recent = latest(r, c)?;
    let assigned = c.settled < ROUNDS && allocation(r, model, c.settled)?.ids.is_some();
    let reason = match recent.map(|e| e.outcome) {
        None if c.settled == ROUNDS => "continuous",
        None => "open",
        Some(WAIT) => "pending",
        Some(CONTINUE) => "continue",
        Some(DRAW) => "draw",
        Some(UNASSIGNED) => "unassigned",
        Some(TIMEOUT) => "timeout",
        Some(CONFLICT) => "conflict",
        Some(REJECTED) => "rejected",
        Some(LAST) => "last",
        Some(SKIPPED) => "skipped",
        _ => return Err(MISSING),
    };
    Ok(Some(serde_json::json!({
        "version":1, "assigned":assigned, "outcome":reason, "waiting":waiting(r, model)?,
        "boundary":c.tested.checked_sub(1), "frozenAtMs":recent.map(|e|e.frozen.2),
        "decidedAtMs":recent.and_then(|e| e.decided.map(|p|p.2))
    })))
}
