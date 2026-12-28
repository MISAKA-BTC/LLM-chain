//! Reopen the original assignment, frozen interval and authenticated
//! decision. Never ask a live dealer or consult the local exposure log.
use super::*;

pub(super) fn verify_event(terms: Contract, m: Hash64, n: u8, i: u8, a: Allocation, e: Event, now: u64) -> ResultV<()> {
    let first = at(a.start, i)?;
    let end = first.checked_add(SLOT_MS).ok_or(MISSING)?;
    let f = e.frozen;
    if f.0 == Hash64::default()
        || f.1 < a.assigned.1
        || f.2 < a.assigned.2
        || f.2 < first
        || f.2 > now
        || (f.1 == a.assigned.1 && f != a.assigned)
        || e.input == Hash64::default()
    {
        return Err(MISSING);
    }
    if i >= 10 || n >= ROUNDS || (a.ids.is_none() && i != 0) {
        return Err(MISSING);
    }
    let outcome = if i == 9 {
        LAST
    } else if a.ids.is_none() {
        UNASSIGNED
    } else if f.2 >= end {
        SKIPPED
    } else if let Some(d) = e.decided {
        if d.0 == f.0 || d.0 == Hash64::default() || d.1 <= f.1 || d.2 < f.2 || d.2 > now {
            return Err(MISSING);
        }
        if d.2 >= end {
            TIMEOUT
        } else if let Some(proof) = e.proof {
            draw(terms, m, a.listing, n, i, proof)?
        } else {
            CONFLICT
        }
    } else if now < end {
        WAIT
    } else {
        return Err(MISSING);
    };
    if e.outcome != outcome
        || e.proof.is_some() != matches!(outcome, DRAW | CONTINUE | REJECTED)
        || (matches!(outcome, LAST | UNASSIGNED | SKIPPED) && e.decided != Some(f))
    {
        return Err(MISSING);
    }
    Ok(())
}

fn current(r: &Route, m: Hash64) -> ResultV<Listing> {
    let (c, _) = read::<State>(r, ACTIVE, m)?.or(read::<State>(r, RUN, m)?).ok_or(MISSING)?;
    if c.model != m {
        return Err(MISSING);
    }
    c.validate().map_err(|_| MISSING)?;
    Ok(c)
}

fn inspect_round(r: &Route, terms: Contract, clock: Listing, round: u8, origin: u64, now: u64) -> ResultV<usize> {
    if round > clock.settled || round >= ROUNDS {
        return Err(MISSING);
    }
    let finished = round < clock.settled;
    let m = clock.model;
    let a = allocation(r, m, round)?;
    let start = origin.checked_add(clock.opened).and_then(|n| n.checked_add(ROUND_MS * u64::from(round))).ok_or(MISSING)?;
    if a.listing != clock.listing
        || a.start != start
        || a.assigned.0 == Hash64::default()
        || a.assigned.2 < start
        || a.assigned.2 > now
        || (round == 0
            && (a.assigned.2 != start
                || (a.assigned.0 != a.listing && {
                    let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISSING)?;
                    start != origin || !genesis_opening(r, profile, m, a.listing)
                })))
    {
        return Err(MISSING);
    }
    if let Some(ids) = a.ids {
        if ids.contains(&Hash64::default()) || BTreeSet::from(ids).len() != 9 {
            return Err(MISSING);
        }
        supply::check_assignment(r, &ids, m, a.listing, round, start, finished)?;
    }
    let mut count = 0u8;
    let mut terminal = false;
    let mut last = a.assigned;
    for i in 0..10 {
        let k = coordinate(EVENT, m, round, Some(i));
        let value = r.aux.get(&(TABLE, k));
        let due = !terminal && at(start, i)? <= now;
        if due != value.is_some() {
            return Err(MISSING);
        }
        let mut frozen = None;
        let mut proof = None;
        let mut conflict = false;
        let mut decided = None;
        if let Some(raw) = value {
            let e: Event = borsh::from_slice(raw).map_err(|_| MISSING)?;
            verify_event(terms, m, round, i, a, e, now)?;
            if i > 0 && (last.1 >= e.frozen.1 || last.2 >= e.frozen.2) {
                return Err(MISSING);
            }
            last = e.decided.unwrap_or(e.frozen);
            terminal = e.outcome != CONTINUE;
            count += 1;
            if e.outcome != SKIPPED {
                frozen = Some((e.frozen, e.input));
                decided = e.decided;
                proof = e.proof;
                conflict = e.outcome == CONFLICT;
            }
        }
        if let Some(ids) = a.ids
            && i < 9
        {
            supply::check_event(r, ids[i as usize], frozen, proof, conflict, decided)?;
        }
    }
    if finished {
        if !terminal {
            return Err(MISSING);
        }
        if round + 1 < ROUNDS {
            let next = allocation(r, m, round + 1)?.assigned;
            if next.1 < last.1 || next.2 < last.2 || (next.1 == last.1 && next != last) {
                return Err(MISSING);
            }
        }
    } else if clock.tested != count || terminal != clock.cutoff.is_some() {
        return Err(MISSING);
    }
    Ok(usize::from(count))
}

pub(in crate::palw_state_v2::moe3_order::batch::venue) fn snapshot(r: &Route, clock: Option<Clock>) -> ResultV<()> {
    if !enabled(r) {
        if entries(r, ROUND).next().is_some() || entries(r, EVENT).next().is_some() {
            return Err(MISSING);
        }
        return Ok(());
    }
    let (origin, now, p) = clock.ok_or(MISSING)?;
    let terms = contract(r)?;
    if !matches(terms, p, r) || now < origin {
        return Err(MISSING);
    }
    let mut rounds = 0usize;
    let mut events = 0usize;
    let mut active = BTreeMap::<Hash64, BTreeMap<Hash64, Pending>>::new();
    for (n, (id_bytes, raw)) in entries(r, OPEN).enumerate() {
        if n >= p.max_orders as usize {
            return Err(MISSING);
        }
        let row = decode(raw)?;
        if row.0.2 != CONTINUOUS {
            active.entry(row.0.0).or_default().insert(id(id_bytes)?, row);
        }
    }
    for (k, _) in entries(r, ACTIVE).chain(entries(r, RUN)) {
        let model = id(k)?;
        let (c, _) = state(r, model, now - origin)?.ok_or(MISSING)?;
        for n in 0..=c.settled.min(ROUNDS - 1) {
            rounds = rounds.checked_add(1).ok_or(MISSING)?;
            events = events.checked_add(inspect_round(r, terms, c, n, origin, now)?).ok_or(MISSING)?;
        }
        // Once locked, orders may only be appended after a successful
        // continuation. The most recent closed input is still fully present.
        if c.cutoff.is_some() {
            let rows = active.remove(&model).unwrap_or_default();
            let e = latest(r, c)?.ok_or(MISSING)?;
            if input_root(terms, c, c.tested - 1, &rows)? != e.input {
                return Err(MISSING);
            }
        }
    }
    if entries(r, ROUND).count() != rounds || entries(r, EVENT).count() != events {
        return Err(MISSING);
    }
    Ok(())
}

fn round_key(suffix: &[u8]) -> ResultV<(Hash64, u8)> {
    if suffix.len() != 65 || suffix[64] >= ROUNDS {
        return Err(MISSING);
    }
    Ok((id(&suffix[..64])?, suffix[64]))
}

// Only the changed edge is decoded here. The child is available before
// undo and after redo. Missing history invalidates this replay, never a draw.
pub(in crate::palw_state_v2::moe3_order::batch) fn check_replay(
    child: &PalwChainStateV2,
    point: PalwBlockContextV2,
    changes: &[PalwDeltaEntryV2],
) -> ResultV<()> {
    let Some(r) = &child.kernel_route else { return Ok(()) };
    let active = enabled(r);
    let mut touched = BTreeSet::new();
    let mut written = BTreeSet::new();
    let mut first_clock = false;
    let mut first_contract = false;
    let mut created = Vec::new();
    for change in changes {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = change else { continue };
        if key.as_slice() == CLOCK {
            first_clock |= old.is_none();
        }
        if key.as_slice() == TERMS || key.starts_with(ROUND) || key.starts_with(EVENT) {
            if !active || !written.insert(key.as_slice()) || new.is_none() || r.aux.get(&(TABLE, key.clone())) != new.as_ref() {
                return Err(MISSING);
            }
            let raw = new.as_deref().ok_or(MISSING)?;
            let (_, now, _): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISSING)?;
            if key.as_slice() == TERMS {
                if old.is_some() {
                    return Err(MISSING);
                }
                first_contract = true;
            } else if let Some(suffix) = key.strip_prefix(ROUND) {
                let (m, n) = round_key(suffix)?;
                let a: Allocation = borsh::from_slice(raw).map_err(|_| MISSING)?;
                if old.is_some() || a.assigned != selected(&point, now) {
                    return Err(MISSING);
                }
                touched.insert((m, n));
            } else if let Some(suffix) = key.strip_prefix(EVENT) {
                if suffix.len() != 66 || suffix[65] >= 10 {
                    return Err(MISSING);
                }
                let (m, n) = round_key(&suffix[..65])?;
                let e: Event = borsh::from_slice(raw).map_err(|_| MISSING)?;
                if let Some(prev) = old {
                    let prior: Event = borsh::from_slice(prev).map_err(|_| MISSING)?;
                    if prior.outcome != WAIT
                        || prior.proof.is_some()
                        || prior.decided.is_some()
                        || prior.frozen != e.frozen
                        || prior.input != e.input
                        || e.decided != Some(selected(&point, now))
                    {
                        return Err(MISSING);
                    }
                } else {
                    if e.frozen != selected(&point, now) {
                        return Err(MISSING);
                    }
                    created.push((m, n, suffix[65], e.input));
                }
                touched.insert((m, n));
            }
        }
        if active && let Some(k) = key.strip_prefix(OPEN) {
            // Reconstruct admission from the selected child clock, including
            // intermediate rows that a later action removes on the same edge.
            // FILL consumes the previous auction, never a fresh admission.
            let order = id(k)?;
            let (_, _, p): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISSING)?;
            if let Some(bytes) = new {
                let row = decode(bytes)?;
                let (period, elapsed, intake, _) = child.internal_market_phase(row.0.0)?.ok_or(MISSING)?;
                if period != row.0.2
                    || !intake
                    || row.1.3 < elapsed
                    || row.2.0 < point.daa_score
                    || !tick_allowed(child, p, row.0.0, period, row.1.0)?
                {
                    return Err(MISSING);
                }
            } else if r.aux.contains_key(&(TABLE, index(CANCEL, order))) {
                let row = decode(old.as_deref().ok_or(MISSING)?)?;
                let (period, _, _, cancel) = child.internal_market_phase(row.0.0)?.ok_or(MISSING)?;
                if period != row.0.2 || !cancel {
                    return Err(MISSING);
                }
            }
        }
        if active && let Some(k) = key.strip_prefix(ACTIVE) {
            let model = id(k)?;
            for raw in [old, new].into_iter().flatten() {
                let (c, _): State = borsh::from_slice(raw).map_err(|_| MISSING)?;
                if c.model != model {
                    return Err(MISSING);
                }
                touched.insert((model, c.settled));
            }
        }
    }
    if !active {
        return Ok(());
    }
    pricing::edge(r, point, changes)?;
    let (origin, now, p): Clock = r.aux_row(TABLE, CLOCK).ok_or(MISSING)?;
    let terms = contract(r)?;
    if first_contract != first_clock || !matches(terms, p, r) || origin > now {
        return Err(MISSING);
    }
    for (k, _) in entries(r, ACTIVE) {
        let model = id(k)?;
        let (clock, _) = state(r, model, now - origin)?.ok_or(MISSING)?;
        // A pending interval cannot survive the edge that reached its end.
        if let Some(e) = latest(r, clock)?
            && e.outcome == WAIT
            && now >= at(allocation(r, model, clock.settled)?.start, clock.tested)?
        {
            return Err(MISSING);
        }
    }
    for (m, n) in touched {
        inspect_round(r, terms, current(r, m)?, n, origin, now)?;
    }
    if !created.is_empty() {
        // Rebuild the pre-order set from this edge even when it cleared
        // the old round, switched to continuous and admitted new orders.
        let mut rows = BTreeMap::new();
        for (k, raw) in entries(r, OPEN) {
            if rows.len() >= p.max_orders as usize {
                return Err(MISSING);
            }
            rows.insert(id(k)?, decode(raw)?);
        }
        for change in changes.iter().rev() {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, .. } = change else { continue };
            if let Some(k) = key.strip_prefix(OPEN) {
                let id = id(k)?;
                if let Some(prev) = old {
                    rows.insert(id, decode(prev)?);
                } else {
                    rows.remove(&id);
                }
            }
        }
        if rows.len() > p.max_orders as usize {
            return Err(MISSING);
        }
        for (m, n, i, input) in created {
            let mut c = current(r, m)?;
            c.settled = n;
            let before = rows.iter().filter(|(_, row)| row.0.0 == m && row.0.2 == slot(c)).map(|(&k, &row)| (k, row)).collect();
            if input_root(terms, c, i, &before)? != input {
                return Err(MISSING);
            }
        }
    }
    Ok(())
}
