//! v5, fresh paid Devnet only. Generation accounting has a bounded working
//! set. At most one new timestamp and four old timestamps change per write.
//! Source splits are historical receipts, never replayed on block admission.
pub(super) mod credits;
use super::*;
use crate::palw_model_market_v1::moe3::mdc24::{HORIZON, TICK, WINDOW, checkpoint::Snapshot};
pub(in crate::palw_state_v2::moe3_order::batch) const MAX_PENDING: u32 = 256;
const PREFIX: &[u8] = b"MOE3/batch/v2/mdc/";
const HEAD: &[u8] = b"MOE3/batch/v2/mdc/head";
const TIME: &[u8] = b"MOE3/batch/v2/mdc/time/";
const SPLIT: &[u8] = b"MOE3/batch/v2/mdc/split/";
const OWNER: &[u8] = b"MOE3/batch/v2/mdc/source/";
type Head = (Snapshot, Option<u64>, u64, u128); // last credited round, retired prefix, gross burn
type Span = (u64, u64); // issuance before and after one timestamp
type Split = (u64, Debit, u64, Vec<(u64, u64)>); // clock, source, base, extra by generation
type Checked<T> = Result<T, PalwStateV2Error>;

fn numbered(prefix: &[u8], n: u64) -> Vec<u8> {
    [prefix, &n.to_be_bytes()].concat()
}
fn number(bytes: &[u8]) -> Checked<u64> {
    Ok(u64::from_be_bytes(bytes.try_into().map_err(|_| DeltaMismatch("MDC index width"))?))
}
fn decode_row<T: borsh::BorshDeserialize>(raw: &[u8]) -> Checked<T> {
    borsh::from_slice(raw).map_err(|_| DeltaMismatch("invalid rolling MDC row"))
}
pub(super) fn scan<R: io::Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    let suffix = |p: &[u8], n| key.strip_prefix(p).is_some_and(|s| s.len() == n);
    if key == HEAD {
        Some(Head::scan_native_wire_v1(frame))
    } else if suffix(TIME, 8) {
        Some(Span::scan_native_wire_v1(frame))
    } else if suffix(SPLIT, 8) {
        Some(Split::scan_native_wire_v1(frame))
    } else if suffix(OWNER, 64) {
        Some(u64::scan_native_wire_v1(frame))
    } else {
        credits::scan(key, frame)
    }
}
pub(super) fn owned(r: &PalwKernelRouteStateV1, id: Hash64) -> bool {
    r.aux.contains_key(&(TABLE, index(OWNER, id)))
}
pub(super) fn present(r: &PalwKernelRouteStateV1) -> bool {
    rows(r, PREFIX).next().is_some()
}
pub(in crate::palw_state_v2::moe3_order::batch) fn room(r: &PalwKernelRouteStateV1, needed: usize) -> Checked<bool> {
    let n = rows(r, PENDING).take(MAX_PENDING as usize + 1).count();
    if n > MAX_PENDING as usize {
        return Err(DeltaMismatch("MDC waiting set overflow"));
    }
    Ok(needed <= MAX_PENDING as usize - n)
}
fn head(r: &PalwKernelRouteStateV1) -> Checked<Head> {
    let Some(raw) = r.aux.get(&(TABLE, HEAD.to_vec())) else {
        if present(r) {
            return Err(DeltaMismatch("missing rolling MDC head"));
        }
        return Ok(Head::default());
    };
    if raw.len() > 128 + 56 * (HORIZON as usize + 1) {
        return Err(DeltaMismatch("MDC generation limit"));
    }
    let h: Head = decode_row(raw)?;
    let credited =
        h.0.generated.checked_mul(5).and_then(|n| n.checked_add(h.0.carry.into())).ok_or(DeltaMismatch("MDC credit overflow"))?;
    if h.3.checked_mul(4) != Some(credited) || h.2 > h.0.issued || h.1.is_some() != (h.3 != 0) {
        return Err(DeltaMismatch("MDC checkpoint conservation"));
    }
    Ok(h)
}
pub(super) fn credited(r: &PalwKernelRouteStateV1, period: u64) -> Checked<bool> {
    Ok(head(r)?.1.is_some_and(|p| period <= p))
}
pub(super) fn load(r: &PalwKernelRouteStateV1, trial: Trial, now: u64) -> Checked<(Head, Ledger)> {
    let h = head(r)?;
    // The left endpoint is excluded, even when several awards share it.
    let mut prior = h.2;
    if let Some(cut) = now.checked_sub(WINDOW) {
        if let Some((_, raw)) = r.aux.range((TABLE, TIME.to_vec())..=(TABLE, numbered(TIME, cut))).next_back() {
            let (before, after): Span = decode_row(raw)?;
            if before < prior || before >= after {
                return Err(DeltaMismatch("invalid MDC prefix"));
            }
            prior = after;
        }
    } else if prior != 0 {
        return Err(DeltaMismatch("premature MDC retirement"));
    }
    let window = h.0.issued.checked_sub(prior).ok_or(DeltaMismatch("MDC window overflow"))?;
    let ledger = h.0.open(trial.budget(), now, window).map_err(|_| DeltaMismatch("invalid MDC generations"))?;
    Ok((h, ledger))
}

fn save(b: &mut TransitionBuilder<'_>, mut h: Head, l: &Ledger) -> Checked<()> {
    h.0 = l.checkpoint().map_err(|_| DeltaMismatch("unfinished MDC issuance"))?;
    if let Some(cut) = h.0.ms.checked_sub(WINDOW) {
        for _ in 0..4 {
            let Some((key, raw)) = rows(route(&b.state)?, TIME).next() else { break };
            let ms = number(key)?;
            if ms > cut {
                break;
            }
            let (before, after): Span = decode_row(raw)?;
            if before != h.2 || after <= before || after > h.0.issued {
                return Err(DeltaMismatch("broken MDC prefix"));
            }
            h.2 = after;
            b.write_kernel_row(TABLE, numbered(TIME, ms), None)?;
        }
    }
    b.write_kernel_row_encoded_v1(TABLE, HEAD, Some(&h))
}

pub(super) fn issue(b: &mut TransitionBuilder<'_>, trial: Trial, now: u64, debit: Debit) -> Checked<()> {
    let r = route(&b.state)?;
    let (h, mut l) = load(r, trial, now)?;
    let ((id, work, ticket, _), _) = debit;
    let owner = index(OWNER, id);
    if r.aux.contains_key(&(TABLE, owner.clone())) || b.state.moe3_work_consumed(work) || b.state.moe3_consumed_slot(ticket)?.is_some()
    {
        return Err(DeltaMismatch("duplicate MDC award"));
    }
    apply_event(r, &mut l, (now, None, Some(debit)))?;
    let (base, debits) = l.issued_split(id).map_err(|_| DeltaMismatch("missing MDC split"))?;
    let total = l.balances().1;
    let key = numbered(TIME, now);
    let first = match r.aux.get(&(TABLE, key.clone())) {
        None => h.0.issued,
        Some(raw) => {
            let (start, end): Span = decode_row(raw)?;
            if end != h.0.issued || start >= end {
                return Err(DeltaMismatch("MDC same-clock prefix"));
            }
            start
        }
    };
    let split = numbered(SPLIT, total);
    if r.aux.contains_key(&(TABLE, split.clone())) {
        return Err(DeltaMismatch("duplicate MDC total"));
    }
    b.write_kernel_row_encoded_v1(TABLE, &split, Some(&(now, debit, base, debits)))?;
    b.write_kernel_row_encoded_v1(TABLE, &owner, Some(&total))?;
    b.write_kernel_row_encoded_v1(TABLE, &key, Some(&(first, total)))?;
    save(b, h, &l)
}

pub(super) fn mature(
    b: &mut TransitionBuilder<'_>,
    trial: Trial,
    now: u64,
    daa: u64,
    bound: u64,
    ready: Vec<(Hash64, u64)>,
) -> Checked<()> {
    let r = route(&b.state)?;
    let (mut h, mut l) = load(r, trial, now)?;
    let mut ordered = Vec::with_capacity(ready.len());
    for (id, burn) in ready {
        let period = posted(r, id, burn)?;
        if h.1.is_some_and(|p| period <= p) || (!r.aux.contains_key(&(TABLE, index(venue::HEIGHT, id))) && period >= now / PERIOD_MS) {
            return Err(DeltaMismatch("MDC clearing already credited or still open"));
        }
        ordered.push((period, id, burn));
    }
    // All markets of a round share a DAA and thus mature together. The
    // shared remainder makes a same-clock batch independent of map order.
    ordered.sort_unstable();
    if history::migrated(r, trial)? {
        credits::record(b, now, daa, bound, h.3, &ordered)?;
    }
    for (period, id, burn) in ordered {
        h.1 = Some(period);
        h.3 = h.3.checked_add(burn.into()).ok_or(DeltaMismatch("MDC burn overflow"))?;
        l.credit_burn(BurnId { transaction: id, leg: 0 }, burn).map_err(|_| DeltaMismatch("invalid MDC credit"))?;
        b.write_kernel_row(TABLE, index(PENDING, id), None)?;
    }
    save(b, h, &l)
}

/// Run only on authenticated checkpoint import. Walk the immutable splits
/// and the compact time index in lockstep, with no per-award scratch map.
fn audit_splits(r: &PalwKernelRouteStateV1, h: &Head, trial: Trial, now: u64) -> Checked<()> {
    let bad = || DeltaMismatch("MDC award checkpoint mismatch");
    // Replay the historical allowance even after TIME rows have been trimmed.
    // SPLIT is ordered by cumulative issued amount. A second cursor expires
    // complete timestamps at the open left endpoint, without a history buffer.
    let mut left = rows(r, SPLIT).peekable();
    let mut retired = 0u64;
    let mut migration = history::replay::start(r)?;
    let mut window = |ms: u64, total: u64| -> Checked<u64> {
        if let Some(cut) = ms.checked_sub(WINDOW) {
            while let Some(&(key, raw)) = left.peek() {
                let at = decode_row::<u64>(raw.get(..8).ok_or_else(bad)?)?;
                if at > cut {
                    break;
                }
                retired = number(key)?;
                left.next();
            }
        }
        total.checked_sub(retired).ok_or_else(bad)
    };
    let mut budget = trial.open()?;
    let mut used = (0u64, 0u64);
    let mut seen = 0usize;
    let mut total = 0u64;
    let mut extra = 0u128;
    let mut last = None;
    let mut current = (0u64, 0u64);
    let mut times = rows(r, TIME);
    let mut prefix = 0u64;
    let mut match_span = |ms: u64, end: u64| -> Checked<()> {
        if end <= h.2 {
            if ms.checked_add(WINDOW).is_none_or(|x| x > h.0.ms) {
                return Err(bad());
            }
        } else {
            let (key, raw) = times.next().ok_or_else(bad)?;
            if number(key)? != ms || prefix < h.2 || decode_row::<Span>(raw)? != (prefix, end) {
                return Err(bad());
            }
        }
        prefix = end;
        Ok(())
    };
    for (key, raw) in rows(r, SPLIT) {
        if raw.len() > 400 + 16 * HORIZON as usize {
            return Err(bad());
        }
        let (ms, ((id, work, ticket, recipient), (model, amount, cap)), base, debits): Split = decode_row(raw)?;
        if ms > h.0.ms
            || last.is_some_and(|t| ms < t)
            || amount == 0
            || amount > cap
            || base > amount
            || debits.len() > HORIZON as usize
        {
            return Err(bad());
        }
        if let Some(t) = last.filter(|&t| t != ms) {
            match_span(t, total)?;
        }
        if last.is_none_or(|t| t / TICK != ms / TICK) {
            budget.advance(ms).map_err(|_| bad())?;
            used = (0, 0);
        }
        if base != amount.min(budget.base() - used.0) {
            return Err(bad());
        }
        used.0 += base;
        used.1 = used.1.checked_add(amount - base).ok_or_else(bad)?;
        if used.1 > 4 * budget.base() {
            return Err(bad());
        }
        if let Some(old) = &mut migration {
            old.advance(ms, total, &mut window)?;
        }
        last = Some(ms);
        total = total.checked_add(amount).ok_or_else(bad)?;
        let recent = window(ms, total)?;
        if recent > 5 * trial.base_30_days {
            return Err(bad());
        }
        if let Some(old) = &migration {
            old.check(ms, total, recent)?;
        }
        if number(key)? != total || r.aux_row::<u64>(TABLE, &index(OWNER, id)) != Some(total) {
            return Err(bad());
        }
        let claim: Hash64 = r.aux_row(TABLE, &row(b's', id.as_byte_slice())).ok_or_else(bad)?;
        let award: AwardReceipt = r.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or_else(bad)?;
        let actual = crate::palw_state_v2::moe3_award::minimal_review::issued(r, claim, &award).map_err(DeltaMismatch)?;
        if actual != amount
            || award.check_conservation().is_err()
            || r.aux_row::<Hash64>(TABLE, &row(b'w', work.as_byte_slice())) != Some(claim)
            || (award.source, award.work, award.reservation, award.model, award.coinbase) != (id, work, ticket, model, cap)
            || blake2b_512_keyed(b"MISAKA/mdc/miner/v1", &borsh::to_vec(&award.miner).map_err(|_| bad())?) != recipient
        {
            return Err(bad());
        }
        let mut prev = None;
        let mut sum = base;
        for (generation, take) in debits {
            if take == 0
                || prev.is_some_and(|p| p >= generation)
                || !(ms / TICK).checked_sub(generation).is_some_and(|age| (1..=HORIZON).contains(&age))
            {
                return Err(bad());
            }
            prev = Some(generation);
            sum = sum.checked_add(take).ok_or_else(bad)?;
        }
        if sum != amount {
            return Err(bad());
        }
        extra += u128::from(amount - base);
        if ms / TICK == h.0.ms / TICK {
            current.0 += base;
            current.1 += amount - base;
        }
        seen += 1;
    }
    if let Some(old) = &mut migration {
        old.advance(now, total, &mut window)?;
    }
    if let Some(t) = last {
        match_span(t, total)?;
    }
    if times.next().is_some()
        || total != h.0.issued
        || extra != h.0.consumed
        || current != (h.0.base_used, h.0.extra_used)
        || rows(r, OWNER).count() != seen
    {
        return Err(bad());
    }
    Ok(())
}
pub(super) fn restore(r: &PalwKernelRouteStateV1, trial: Trial, now: u64) -> Checked<()> {
    if rows(r, EVENTS).next().is_some() || !room(r, rows(r, OPEN).take(MAX_PENDING as usize + 1).count())? {
        return Err(DeltaMismatch("mixed MDC rows or overbooked clearing"));
    }
    let (h, _) = load(r, trial, now)?;
    audit_splits(r, &h, trial, now)?;
    if history::migrated(r, trial)? {
        credits::audit(r, trial, &h)?;
    }
    let bad = || DeltaMismatch("invalid MDC credited clearing");
    let venue = r.aux_row::<Clock>(TABLE, CLOCK).is_some_and(|c| c.2.listing.is_some());
    let mut waiting = BTreeMap::new();
    let mut markers = 0;
    for (key, raw) in rows(r, PENDING) {
        let (daa, id, burn): Waiting = decode_row(raw)?;
        if id.as_byte_slice() != key {
            return Err(bad());
        }
        let p = posted(r, id, burn)?;
        if (venue && p != daa) || h.1.is_some_and(|last| p <= last) || waiting.insert(p, daa).is_some_and(|v| v != daa) {
            return Err(bad());
        }
    }
    if !waiting.values().is_sorted() {
        return Err(bad());
    }
    let mut gross = 0u128;
    let mut last = None;
    for (key, raw) in rows(r, CLOSE) {
        let ((block, model, period, root), (_, _, _, burn, _), _): Receipt = decode_row(raw)?;
        let id = receipt_id(block, model, period, root);
        if key != id.as_byte_slice() || (!venue && period >= now / PERIOD_MS) {
            return Err(bad());
        }
        if venue && burn > 0 {
            if !r.aux.contains_key(&(TABLE, index(venue::HEIGHT, id))) {
                return Err(bad());
            }
            markers += 1;
        }
        if burn == 0 || r.aux.contains_key(&(TABLE, index(PENDING, id))) {
            continue;
        }
        let period = posted(r, id, burn)?;
        if !venue && period >= h.0.ms / PERIOD_MS {
            return Err(bad());
        }
        gross = gross.checked_add(burn.into()).ok_or_else(bad)?;
        last = last.max(Some(period));
    }
    if gross != h.3 || last != h.1 || rows(r, venue::HEIGHT).count() != markers {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
