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
