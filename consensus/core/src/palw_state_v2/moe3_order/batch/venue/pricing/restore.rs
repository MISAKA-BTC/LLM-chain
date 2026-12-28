//! Validate the retained round index against original receipts and their
//! exact filled owners. Snapshots reuse the auction audit's borrowed rows.
use super::*;

pub(crate) fn check_fills<'a>(r: &Route, model: Hash64, period: u64, id: Hash64, rows: impl Iterator<Item = &'a [u8]>) -> ResultV<()> {
    if !control::enabled(r) {
        return Ok(());
    }
    let n = u8::try_from(period).map_err(|_| bad())?;
    let deal = load::<Deal>(r, row(DEAL, model, n))?.ok_or_else(bad)?;
    let (_, (_, matched, ..), _) = deal.receipt(r, model, n)?;
    let mut owners = Owners::default();
    for raw in rows {
        let ((receipt, owner, buy), (_, filled, ..)): Outcome = borsh::from_slice(raw).map_err(|_| bad())?;
        if receipt != id {
            return Err(bad());
        }
        owners.add(owner, buy, filled)?;
    }
    if id != deal.receipt || owners.qualified(matched) != deal.qualified {
        return Err(bad());
    }
    Ok(())
}

fn split(suffix: &[u8]) -> ResultV<(Hash64, u8)> {
    let (&n, k) = suffix.split_last().ok_or_else(bad)?;
    if n >= ROUNDS {
        return Err(bad());
    }
    Ok((id(k)?, n))
}

fn selected(r: &Route, model: Hash64) -> ResultV<Listing> {
    let active = read::<State>(r, ACTIVE, model)?;
    let run = read::<State>(r, RUN, model)?;
    let (c, _) = active.or(run).ok_or_else(bad)?;
    if c.model != model || active.is_some() && run.is_some() || (c.settled == ROUNDS) != run.is_some() {
        return Err(bad());
    }
    Ok(c)
}

fn verify(r: &Route, p: Profile, c: Listing, n: u8) -> ResultV<Band> {
    let value = band(r, c.model, n)?;
    let assignment = control::assigned(r, c.model, n)?;
    if value.listing != c.listing
        || n > c.settled
        || (n == 0 && assignment.0 != c.listing && !control::genesis_opening(r, p, c.model, c.listing))
        || value.prefix.is_some_and(|(block, blue)| block == Hash64::default() || blue >= assignment.1)
    {
        return Err(bad());
    }
    if n == 0 {
        let (x, u) = value.reserves.ok_or_else(bad)?;
        let expected = p.listing.ok_or_else(bad)?.opening_band(p.rules(), x, u).map_err(|_| bad())?;
        if value.policy != expected || value.source.is_some() || value.prefix.is_some() {
            return Err(bad());
        }
    } else if next_band(r, p, c.model, n, value.prefix)? != value {
        return Err(bad());
    }
    Ok(value)
}

pub(crate) fn snapshot(r: &Route, clock: Option<Clock>) -> ResultV<()> {
    if !control::enabled(r) {
        if [BAND, DEAL, QUOTE].into_iter().any(|prefix| entries(r, prefix).next().is_some()) {
            return Err(bad());
        }
        return Ok(());
    }
    let (origin, now, p) = clock.ok_or_else(bad)?;
    if p.listing.is_none() || !burn_only_book(r) {
        return Err(bad());
    }
    let now = now.checked_sub(origin).ok_or_else(bad)?;
    for (k, _) in entries(r, ACTIVE).chain(entries(r, RUN)) {
        let model = id(k)?;
        let (c, _) = state(r, model, now)?.ok_or_else(bad)?;
        for n in 0..=c.settled.min(ROUNDS - 1) {
            verify(r, p, c, n)?;
        }
    }
    for (k, _) in entries(r, BAND) {
        let (model, n) = split(k)?;
        if n > selected(r, model)?.settled {
            return Err(bad());
        }
    }
    for (k, raw) in entries(r, DEAL) {
        let (model, n) = split(k)?;
        if n >= selected(r, model)?.settled {
            return Err(bad());
        }
        let value: Deal = borsh::from_slice(raw).map_err(|_| bad())?;
        let ((block, ..), ..) = value.receipt(r, model, n)?;
        // Every nonterminal round closes at the same selected position
        // that fixes the next allocation. No DAA-only approximation.
        if n + 1 < ROUNDS && control::assigned(r, model, n + 1)? != (block, value.blue) {
            return Err(bad());
        }
    }
    for (k, _) in entries(r, QUOTE) {
        let (c, _) = state(r, id(k)?, now)?.ok_or_else(bad)?;
        display(r, c)?;
    }
    Ok(())
}

pub(crate) fn replay(
    child: &PalwChainStateV2,
    point: PalwBlockContextV2,
    key: &[u8],
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> ResultV<()> {
    if ![BAND, DEAL, QUOTE].into_iter().any(|prefix| key.starts_with(prefix)) {
        return Ok(());
    }
    let r = db(child)?;
    if !control::enabled(r) || r.aux.get(&(TABLE, key.to_vec())).map(Vec::as_slice) != new {
        return Err(bad());
    }
    let (origin, now, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
    if let Some(k) = key.strip_prefix(QUOTE) {
        let model = id(k)?;
        let (c, _) = state(r, model, now.checked_sub(origin).ok_or_else(bad)?)?.ok_or_else(bad)?;
        if let Some(raw) = old {
            let (ms, k, lots): Quote = borsh::from_slice(raw).map_err(|_| bad())?;
            if ms % STEP != 0 || ms >= boundary(c) || k.is_some() != (lots != 0) {
                return Err(bad());
            }
            let n = u8::try_from(ms / ROUND_MS).map_err(|_| bad())?;
            let prior = band(r, model, n)?.policy;
            if k.is_some_and(|v| !(prior.low..=prior.high).contains(&v)) {
                return Err(bad());
            }
        }
        if new.is_some() {
            display(r, c)?;
        }
        return Ok(());
    }
    if old.is_some() || new.is_none() {
        return Err(bad());
    }
    if let Some(k) = key.strip_prefix(BAND) {
        let (model, n) = split(k)?;
        let c = selected(r, model)?;
        let value = verify(r, p, c, n)?;
        if control::assigned(r, model, n)? != (point.block, point.blue_score)
            || value.prefix.is_some_and(|(id, blue)| id == Hash64::default() || blue >= point.blue_score)
        {
            return Err(bad());
        }
    } else {
        let (model, n) = split(key.strip_prefix(DEAL).ok_or_else(bad)?)?;
        let deal = load::<Deal>(r, row(DEAL, model, n))?.ok_or_else(bad)?;
        let ((block, ..), ..) = deal.receipt(r, model, n)?;
        if n >= selected(r, model)?.settled || block != point.block || deal.blue != point.blue_score {
            return Err(bad());
        }
    }
    Ok(())
}

// Validate completeness in both directions, not just each supplied row.
// The scratch set covers one edge and borrows its outcomes. Never scan
// unrelated markets or prior fills on undo/redo.
pub(crate) fn edge(r: &Route, point: PalwBlockContextV2, changes: &[PalwDeltaEntryV2]) -> ResultV<()> {
    let mut rounds = BTreeSet::new();
    let mut prices = BTreeSet::new();
    let mut receipts = BTreeMap::new();
    let mut deals = BTreeSet::new();
    let mut fills = BTreeMap::<Hash64, Vec<&[u8]>>::new();
    for e in changes {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = e else { continue };
        let bytes = || new.as_deref().ok_or_else(bad);
        if let Some(k) = key.strip_prefix(ACTIVE) {
            let model = id(k)?;
            let settled = |v: &[u8]| borsh::from_slice::<State>(v).map(|(c, _)| c.settled).map_err(|_| bad());
            let start = old.as_deref().map(settled).transpose()?.map_or(0, |n| n.saturating_add(1));
            let end = new.as_deref().map(settled).transpose()?.unwrap_or(ROUNDS);
            for n in start..=end.min(ROUNDS - 1) {
                if !rounds.insert((model, n)) {
                    return Err(bad());
                }
            }
        } else if let Some(k) = key.strip_prefix(BAND) {
            if !prices.insert(split(k)?) {
                return Err(bad());
            }
        } else if let Some(k) = key.strip_prefix(DEAL) {
            if !deals.insert(split(k)?) {
                return Err(bad());
            }
        } else if let Some(k) = key.strip_prefix(CLOSE) {
            let ((block, m, period, ..), ..): Receipt = borsh::from_slice(bytes()?).map_err(|_| bad())?;
            if period == CONTINUOUS {
                continue;
            }
            let n = u8::try_from(period).map_err(|_| bad())?;
            if block != point.block || n >= ROUNDS || receipts.insert((m, n), id(k)?).is_some() {
                return Err(bad());
            }
        } else if key.starts_with(FILL) {
            let raw = bytes()?;
            let ((receipt, ..), _): Outcome = borsh::from_slice(raw).map_err(|_| bad())?;
            fills.entry(receipt).or_default().push(raw);
        }
    }
    if rounds != prices || receipts.len() != deals.len() {
        return Err(bad());
    }
    for ((model, n), receipt) in receipts {
        if !deals.remove(&(model, n)) {
            return Err(bad());
        }
        let rows = fills.remove(&receipt).ok_or_else(bad)?;
        check_fills(r, model, n.into(), receipt, rows.into_iter())?;
    }
    if !fills.is_empty() {
        return Err(bad());
    }
    Ok(())
}
