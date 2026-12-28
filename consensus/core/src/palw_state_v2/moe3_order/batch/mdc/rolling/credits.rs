//! Selected migrations retain the actual confirmation clock per clearing
//! batch. The amount always comes from CLOSE. Reconstruct individual slices
//! on checkpoint import, including generations already absent from the head.
use super::*;

const CONFIRMED: &[u8] = b"MOE3/mdc24/confirmed/v1/";
const BAD: PalwStateV2Error = DeltaMismatch("MDC confirmed burn history mismatch");
type Batch = (u64, u64, u64, Vec<(u64, Hash64)>); // elapsed, DAA, protected before, sources

pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn present(r: &PalwKernelRouteStateV1) -> bool {
    rows(r, CONFIRMED).next().is_some()
}
pub(super) fn scan<R: io::Read>(key: &[u8], f: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    key.strip_prefix(CONFIRMED).is_some_and(|suffix| suffix.len() == 16).then(|| Batch::scan_native_wire_v1(f))
}

fn key(gross: u128) -> Vec<u8> {
    [CONFIRMED, &gross.to_be_bytes()].concat()
}

// ExitGate supplies the DAA of a protected ancestor. An invented future
// bound must not make an otherwise unprotected burn usable for issuance.
fn eligible(profile: Profile, origin: u64, bound: u64, daa: u64) -> bool {
    profile.activation_daa <= origin
        && origin < bound
        && bound <= daa
        && profile.mdc.is_some_and(|trial| daa - origin >= trial.maturity_daa)
}

// Route import already checks the DAA ordering of the entire confirmation
// journal. Once the selected point is known, only its last batch and the
// bounded pending set need an additional check against that point.
pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn check_selected_daa(
    r: &PalwKernelRouteStateV1,
    activation: u64,
    tip: u64,
) -> Checked<()> {
    if let Some((_, raw)) = r.aux.range((TABLE, CONFIRMED.to_vec())..=(TABLE, key(u128::MAX))).next_back() {
        let daa: u64 = decode_row(raw.get(8..16).ok_or(BAD)?)?;
        if !(activation..=tip).contains(&daa) {
            return Err(BAD);
        }
    }
    for (_, raw) in rows(r, PENDING) {
        let (origin, _, _): Waiting = decode_row(raw)?;
        if !(activation..=tip).contains(&origin) {
            return Err(BAD);
        }
    }
    Ok(())
}

pub(super) fn record(
    b: &mut TransitionBuilder<'_>,
    now: u64,
    daa: u64,
    bound: u64,
    mut gross: u128,
    ordered: &[(u64, Hash64, u64)],
) -> Checked<()> {
    let r = route(&b.state)?;
    let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or(BAD)?;
    if ordered.is_empty() || ordered.len() > MAX_PENDING as usize {
        return Err(BAD);
    }
    let mut sources = Vec::with_capacity(ordered.len());
    for &(_, id, amount) in ordered {
        let (origin, stored, burn): Waiting = r.aux_row(TABLE, &index(PENDING, id)).ok_or(BAD)?;
        if (stored, burn) != (id, amount) || !eligible(profile, origin, bound, daa) {
            return Err(BAD);
        }
        gross = gross.checked_add(u128::from(burn)).ok_or(BAD)?;
        sources.push((origin, id));
    }
    if r.aux.contains_key(&(TABLE, key(gross))) {
        return Err(BAD);
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(gross), Some(&(now, daa, bound, sources)))
}

fn clock(raw: &[u8]) -> Checked<u64> {
    decode_row(raw.get(..8).ok_or(BAD)?)
}

// Replay with the production allocator. The two moving windows are checked
// by audit_splits. Reopen after each event to forget temporary source sets.
// Same-clock burns may precede all awards: none unlock until the next tick.
pub(super) fn audit(r: &PalwKernelRouteStateV1, trial: Trial, h: &Head) -> Checked<()> {
    let mut batches = rows(r, CONFIRMED).peekable();
    let mut splits = rows(r, SPLIT).peekable();
    let mut snapshot = Snapshot::default();
    let mut gross = 0u128;
    let mut last_period = None;
    let mut last_daa = None;
    let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or(BAD)?;
    if profile.mdc != Some(trial) {
        return Err(BAD);
    }
    let listing = profile.listing.is_some();
    loop {
        let burn = batches.peek().map(|(_, raw)| clock(raw)).transpose()?;
        let award = splits.peek().map(|(_, raw)| clock(raw)).transpose()?;
        let Some(ms) = burn.into_iter().chain(award).min() else { break };
        let mut l = snapshot.open(trial.budget(), ms, 0).map_err(|_| BAD)?;
        if burn == Some(ms) {
            let (k, raw) = batches.next().ok_or(BAD)?;
            if raw.len() > 28 + 72 * MAX_PENDING as usize {
                return Err(BAD);
            }
            let (_, daa, bound, sources): Batch = decode_row(raw)?;
            if sources.is_empty() || sources.len() > MAX_PENDING as usize || last_daa.is_some_and(|prev| daa < prev) {
                return Err(BAD);
            }
            last_daa = Some(daa);
            let mut prev = None;
            for (origin, id) in sources {
                let (_, (_, _, _, amount, _), _): Receipt = r.aux_row(TABLE, &index(CLOSE, id)).ok_or(BAD)?;
                let period = posted(r, id, amount)?;
                if !eligible(profile, origin, bound, daa)
                    || r.aux.contains_key(&(TABLE, index(PENDING, id)))
                    || (listing && period != origin)
                    || (!listing && period >= ms / PERIOD_MS)
                    || last_period.is_some_and(|p| period <= p)
                    || prev.is_some_and(|old| (period, id) <= old)
                {
                    return Err(BAD);
                }
                prev = Some((period, id));
                gross = gross.checked_add(u128::from(amount)).ok_or(BAD)?;
                l.credit_burn(BurnId { transaction: id, leg: 0 }, amount).map_err(|_| BAD)?;
            }
            last_period = prev.map(|(p, _)| p);
            if k != gross.to_be_bytes() {
                return Err(BAD);
            }
        } else {
            let (_, raw) = splits.next().ok_or(BAD)?;
            let (_, debit, base, debits): Split = decode_row(raw)?;
            apply_event(r, &mut l, (ms, None, Some(debit)))?;
            let ((id, _, _, _), _) = debit;
            if l.issued_split(id).map_err(|_| BAD)? != (base, debits) {
                return Err(BAD);
            }
        }
        snapshot = l.checkpoint().map_err(|_| BAD)?;
    }
    if snapshot != h.0 || gross != h.3 || last_period != h.1 {
        return Err(BAD);
    }
    Ok(())
}

// The selected child is available both before undo and after redo. Rebuild
// the one confirmation batch from the removed waiting rows. A later award in
// the same block may spend an older slice, so compare against the first HEAD
// write, not the final snapshot. The cumulative burn cannot change again.
pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn check_edge(
    r: &PalwKernelRouteStateV1,
    profile: Profile,
    daa: u64,
    now: u64,
    entries: &[PalwDeltaEntryV2],
) -> Checked<()> {
    let trial = profile.mdc.ok_or(BAD)?;
    let mut removed = Vec::new();
    let mut confirmed = None;
    let mut first = None;
    let mut issued = false;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key.as_slice() == HEAD {
            if new.is_none() {
                return Err(BAD);
            }
            first.get_or_insert((old.as_deref(), new.as_deref().ok_or(BAD)?));
        } else if key.starts_with(TIME) {
            if new.is_none() && old.is_none() {
                return Err(BAD);
            }
            issued = true;
        } else if key.starts_with(SPLIT) || key.starts_with(OWNER) {
            if old.is_some() || new.is_none() {
                return Err(BAD);
            }
            issued = true;
        } else if key.starts_with(CONFIRMED) {
            let raw = new.as_deref().ok_or(BAD)?;
            if old.is_some() || confirmed.is_some() || raw.len() > 28 + 72 * MAX_PENDING as usize {
                return Err(BAD);
            }
            confirmed = Some((key.as_slice(), raw));
        } else if key.starts_with(PENDING) && new.is_none() {
            if removed.len() >= MAX_PENDING as usize {
                return Err(BAD);
            }
            let waiting: Waiting = decode_row(old.as_deref().ok_or(BAD)?)?;
            if key.as_slice() != index(PENDING, waiting.1).as_slice() {
                return Err(BAD);
            }
            removed.push(waiting);
        }
    }
    if first.is_none() && confirmed.is_none() && removed.is_empty() && !issued {
        return Ok(());
    }
    let (old, new) = first.ok_or(BAD)?;
    let prior = old.map(decode_row::<Head>).transpose()?.unwrap_or_default();
    let after = head(r)?;
    if removed.is_empty() {
        if !issued || confirmed.is_some() || (after.1, after.3) != (prior.1, prior.3) {
            return Err(BAD);
        }
        return check_issues(r, trial, now, prior.0, prior.2, false, &after, entries);
    }
    let (batch_key, raw) = confirmed.ok_or(BAD)?;
    let (at, recorded, bound, sources): Batch = decode_row(raw)?;
    if (at, recorded) != (now, daa) || sources.len() != removed.len() || batch_key != key(after.3).as_slice() {
        return Err(BAD);
    }
    let mut ledger = prior.0.open(trial.budget(), now, 0).map_err(|_| BAD)?;
    let mut gross = prior.3;
    let mut last = None;
    for ((origin, id, amount), src) in removed.into_iter().zip(sources) {
        let period = posted(r, id, amount)?;
        if src != (origin, id)
            || !eligible(profile, origin, bound, daa)
            || (profile.listing.is_some() && period != origin)
            || (profile.listing.is_none() && period >= now / PERIOD_MS)
            || prior.1.is_some_and(|p| period <= p)
            || last.is_some_and(|p| (period, id) <= p)
            || r.aux.contains_key(&(TABLE, index(PENDING, id)))
        {
            return Err(BAD);
        }
        last = Some((period, id));
        gross = gross.checked_add(amount.into()).ok_or(BAD)?;
        ledger.credit_burn(BurnId { transaction: id, leg: 0 }, amount).map_err(|_| BAD)?;
    }
    let next: Head = decode_row(new)?;
    if (next.1, next.3) != (last.map(|p| p.0), gross)
        || (after.1, after.3) != (next.1, next.3)
        || next.0 != ledger.checkpoint().map_err(|_| BAD)?
    {
        return Err(BAD);
    }
    check_issues(r, trial, now, next.0, prior.2, true, &after, entries)
}

// Recreate only the changed award slices. Every split advances the gross
// prefix exactly once and must agree with the committed native receipt.
fn check_issues(
    r: &PalwKernelRouteStateV1,
    trial: Trial,
    now: u64,
    mut snapshot: Snapshot,
    mut retired: u64,
    mut needs_head: bool,
    after: &Head,
    entries: &[PalwDeltaEntryV2],
) -> Checked<()> {
    // Every write on this edge uses the same clock. Expired prefixes can
    // move from TIME into HEAD, but the excluded amount cannot change.
    let excluded = window_start(r, now, after.2)?;
    let mut owner = None;
    let mut span_start = None;
    let mut trimmed = 0;
    let mut heads = 0;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if let Some(suffix) = key.strip_prefix(TIME) {
            let ms = number(suffix)?;
            let prev = old.as_deref().map(decode_row::<Span>).transpose()?;
            if let Some(raw) = new {
                let prior = span_start.take().ok_or(BAD)?;
                let first = match prev {
                    Some((start, end)) if start < end && end == prior => start,
                    None => prior,
                    _ => return Err(BAD),
                };
                if ms != now || owner.is_some() || decode_row::<Span>(raw)? != (first, snapshot.issued) {
                    return Err(BAD);
                }
            } else {
                let (start, end) = prev.ok_or(BAD)?;
                if !needs_head || span_start.is_some() || trimmed >= 4 || now.checked_sub(WINDOW).is_none_or(|cut| ms > cut)
                    || start != retired || end <= start || end > excluded
                {
                    return Err(BAD);
                }
                retired = end;
                trimmed += 1;
            }
        } else if key.as_slice() == HEAD {
            let h: Head = decode_row(new.as_deref().ok_or(BAD)?)?;
            if !needs_head || span_start.is_some() || h.0 != snapshot || (h.1, h.2, h.3) != (after.1, retired, after.3) {
                return Err(BAD);
            }
            needs_head = false;
            trimmed = 0;
            heads += 1;
        } else if let Some(suffix) = key.strip_prefix(SPLIT) {
            let raw = new.as_deref().ok_or(BAD)?;
            if needs_head || raw.len() > 400 + 16 * HORIZON as usize {
                return Err(BAD);
            }
            let (at, debit, base, debits): Split = decode_row(raw)?;
            let ((id, _, _, _), _) = debit;
            needs_head = true;
            span_start = Some(snapshot.issued);
            let window = snapshot.issued.checked_sub(excluded).ok_or(BAD)?;
            let mut ledger = snapshot.open(trial.budget(), now, window).map_err(|_| BAD)?;
            verify_debit(r, debit)?;
            apply_event(r, &mut ledger, (now, None, Some(debit)))?;
            snapshot = ledger.checkpoint().map_err(|_| BAD)?;
            if at != now || number(suffix)? != snapshot.issued || ledger.issued_split(id).map_err(|_| BAD)? != (base, debits) {
                return Err(BAD);
            }
            owner = Some(id);
        } else if let Some(suffix) = key.strip_prefix(OWNER) {
            let raw = new.as_deref().ok_or(BAD)?;
            if owner.take().ok_or(BAD)?.as_byte_slice() != suffix || decode_row::<u64>(raw)? != snapshot.issued {
                return Err(BAD);
            }
        }
    }
    if heads == 0 || needs_head || retired != after.2 || snapshot != after.0 {
        return Err(BAD);
    }
    Ok(())
}
