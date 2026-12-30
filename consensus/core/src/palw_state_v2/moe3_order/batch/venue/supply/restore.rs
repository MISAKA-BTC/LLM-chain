use super::*;
use crate::palw_state_v2::fast_vss::{CycleVssStateV1, FastPublicationPacketV1};

// The exchange advances at most one configured step per selected edge.
// Only preparation and funded service expiry follow uncapped SCHEDULE time.
fn clock_row(s: &PalwChainStateV2) -> io::Result<Clock> {
    let row: Clock = db(s).map_err(invalid)?.aux_row(TABLE, CLOCK).ok_or_else(|| invalid(MISSING))?;
    if row.0 > row.1 || row.2.listing.is_none() || row.2.max_step_ms == 0 {
        return Err(invalid(MISSING));
    }
    Ok(row)
}
pub(super) fn project(profile: &FastFinalProfileV1, last: u64, step: u64, raw: ConsensusTimeMs) -> io::Result<ConsensusTimeMs> {
    let elapsed = raw.0.checked_sub(profile.origin_ms).filter(|e| *e >= last && step > 0).ok_or_else(|| invalid(MISSING))?;
    profile.consensus_time(elapsed.min(last.saturating_add(step))).map_err(|_| invalid(MISSING))
}
pub(crate) fn candidate_clock(
    s: &PalwChainStateV2,
    profile: &FastFinalProfileV1,
    raw: ConsensusTimeMs,
) -> io::Result<ConsensusTimeMs> {
    let (_, last, p) = clock_row(s)?;
    project(profile, last, p.max_step_ms, raw)
}
pub(crate) fn selected_clock(s: &PalwChainStateV2, profile: &FastFinalProfileV1, elapsed: u64) -> io::Result<u64> {
    let (_, last, _) = clock_row(s)?;
    if last > elapsed {
        return Err(invalid(MISSING));
    }
    profile.consensus_time(last).map(|t| t.0).map_err(|_| invalid(MISSING))
}
pub(crate) fn replay_clock(
    s: &PalwChainStateV2,
    profile: &FastFinalProfileV1,
    changes: &[PalwDeltaEntryV2],
    elapsed: u64,
) -> ResultV<u64> {
    let (origin, last, p) = clock_row(s).map_err(|_| MISSING)?;
    let mut clocks = changes.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key.as_slice() == CLOCK => Some((old, new)),
        _ => None,
    });
    if let Some((old, new)) = clocks.next() {
        let (start, prior, saved): Clock = borsh::from_slice(old.as_deref().ok_or(MISSING)?).map_err(|_| MISSING)?;
        if clocks.next().is_some()
            || saved != p
            || start != origin
            || prior < origin
            || elapsed < prior
            || last != elapsed.min(prior.saturating_add(p.max_step_ms))
            || new.as_deref() != db(s)?.aux.get(&(TABLE, CLOCK.to_vec())).map(Vec::as_slice)
        {
            return Err(MISSING);
        }
    } else if last != elapsed {
        return Err(MISSING);
    }
    selected_clock(s, profile, elapsed).map_err(|_| MISSING)
}
pub(crate) fn raw_through(s: &PalwChainStateV2, profile: &FastFinalProfileV1, through: u64, end_exclusive: u64) -> io::Result<u64> {
    let end = end_exclusive.checked_sub(1).ok_or_else(|| invalid(MISSING))?;
    let (_, last, p) = clock_row(s)?;
    let upper = profile.origin_ms.saturating_add(last).saturating_add(p.max_step_ms);
    Ok(if upper <= through { end } else { through.min(end) })
}

pub(crate) fn window(s: &PalwChainStateV2, f: &FastRoundFreezeReceiptV1, live: bool) -> io::Result<(u64, u64)> {
    let row = grant(db(s).map_err(invalid)?, f.round).map_err(invalid)?;
    let profile = row.profile(db(s).map_err(invalid)?).map_err(invalid)?;
    let (lo, hi) = row.absolute_window(&profile).map_err(invalid)?;
    if f.policy_root != row.frozen_policy(f.round, f.close).map_err(invalid)?
        || f.qual_root != row.qualification
        || !(lo..=hi).contains(&f.close.clock_ms)
        || live && (row.finished.is_some() || row.conflict.is_some())
    {
        return Err(invalid(MISSING));
    }
    Ok((lo, hi))
}

// Reserve a whole publication, then charge its actual rows to the same
// lease as they arrive. A translated upper bound is never added twice.
pub(crate) fn reserved_bytes(s: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(r) = s.kernel_route.as_ref() else { return Ok(0) };
    let prefix = index(LIVE, lease);
    let mut remaining = 0u64;
    for ((t, k), v) in r.aux.range((TABLE, prefix.clone())..) {
        if *t != TABLE || !k.starts_with(&prefix) {
            break;
        }
        let round = id(&k[prefix.len()..]).map_err(invalid)?;
        let g = grant(r, round).map_err(invalid)?;
        if g.lease != lease || g.finished.is_some() || round != borsh::from_slice::<Hash64>(v)? {
            return Err(invalid(MISSING));
        }
        let mut budget = PUBLICATION_BYTES;
        for key in fast_vss::listing_publication_keys(s, round)? {
            if let Some(bytes) = r.aux.get(&(TABLE, key.clone())) {
                budget = budget.checked_sub((9 + key.len() + bytes.len()) as u64).ok_or_else(|| invalid(MISSING))?;
            }
        }
        remaining = remaining.checked_add(budget).ok_or_else(|| invalid(MISSING))?;
    }
    Ok(remaining)
}
pub(in super::super) fn check_assignment(
    r: &Route,
    ids: &[Hash64; 9],
    model: Hash64,
    opening: Hash64,
    round: u8,
    start: u64,
    finished: bool,
) -> ResultV<()> {
    let first = grant(r, ids[0])?;
    for (i, &id) in ids.iter().enumerate() {
        let g = grant(r, id)?;
        if (g.model, g.opening, g.round, g.start, g.finished.is_some()) != (model, opening, round, start, finished)
            || (g.lease, g.assigned, g.finished, g.terms) != (first.lease, first.assigned, first.finished, first.terms)
            || usize::from(g.boundary) != i
            || g.serial != serial(first.serial / 2560, g.lane, g.boundary)?
            || first.lane != g.lane
            || r.aux_row::<Hash64>(TABLE, &g.live_key(id)) != (!finished).then_some(id)
        {
            return Err(MISSING);
        }
    }
    Ok(())
}
pub(in super::super) fn check_event(
    r: &Route,
    id: Hash64,
    frozen: Option<((Hash64, u64, u64), Hash64)>,
    proof: Option<(u64, [u8; 32])>,
    conflict: bool,
    decided: Option<(Hash64, u64, u64)>,
) -> ResultV<()> {
    let g = grant(r, id)?;
    let f = fast_vss::listing_freeze_from_route(r, id).map_err(|_| MISSING)?;
    let cert = fast_vss::certificate_from_route(r, id).map_err(|_| MISSING)?;
    let profile = g.profile(r)?;
    let absolute =
        |(block, blue, elapsed)| -> ResultV<_> { Ok((block, blue, profile.consensus_time(elapsed).map_err(|_| MISSING)?.0)) };
    let frozen = frozen.map(|(pos, input)| -> ResultV<_> { Ok((absolute(pos)?, input)) }).transpose()?;
    let decided = decided.map(absolute).transpose()?;
    let coordinate = |c: fast_vss::PhaseCutV1| (c.block, c.blue_score, c.clock_ms);
    if f.map(|v| (coordinate(v.close), v.consumer_root)) != frozen
        || cert.is_some_and(|v| Some(coordinate(v.accepted)) != decided)
        || g.conflict.is_some() != conflict
        || cert.map(|v| (g.serial, v.seed)) != proof
        || conflict && proof.is_some()
    {
        return Err(MISSING);
    }
    if let Some(block) = g.conflict {
        let releases = fast_vss::listing_shares_from_route(r, id).map_err(|_| MISSING)?;
        if releases.len() != 3
            || releases
                .iter()
                .max_by_key(|v| v.accepted.blue_score)
                .is_none_or(|v| v.accepted.block != block || Some(coordinate(v.accepted)) != decided)
        {
            return Err(MISSING);
        }
    }
    if let Some(f) = f {
        let (from, to) = g.absolute_window(&profile)?;
        if f.policy_root != g.frozen_policy(id, f.close)?
            || f.qual_root != g.qualification
            || !(from..=to).contains(&f.close.clock_ms)
            || cert.is_some_and(|c| {
                c.freeze != f.freeze
                    || c.close != f.close.block
                    || c.accepted.blue_score <= f.close.blue_score
                    || !(from..=to).contains(&c.accepted.clock_ms)
            })
        {
            return Err(MISSING);
        }
    } else if conflict || proof.is_some() {
        return Err(MISSING);
    }
    Ok(())
}
pub(in super::super) fn snapshot(r: &Route) -> ResultV<()> {
    let enabled = control::enabled(r);
    if !enabled && [HELD, LANE, GRANT, LIVE].into_iter().any(|key| entries(r, key).next().is_some()) {
        return Err(MISSING);
    }
    if enabled {
        for (k, _) in entries(r, ACTIVE).chain(entries(r, RUN)) {
            let m = id(k)?;
            let (_, _, closed) = read::<Lane>(r, LANE, m)?.ok_or(MISSING)?;
            if closed.is_some() != read::<State>(r, RUN, m)?.is_some() {
                return Err(MISSING);
            }
        }
    }
    for (k, v) in entries(r, HELD) {
        let model = id(v)?;
        let (_, lane, closed) = read::<Lane>(r, LANE, model)?.ok_or(MISSING)?;
        if k != lane.to_be_bytes() || closed.is_some() {
            return Err(MISSING);
        }
    }
    for (k, v) in entries(r, LANE) {
        let model = id(k)?;
        let (opening, lane, closed): Lane = borsh::from_slice(v).map_err(|_| MISSING)?;
        if lane >= 256
            || opening == Hash64::default()
            || closed == Some(Hash64::default())
            || (r.aux_row::<Hash64>(TABLE, &held(lane)) == Some(model)) != closed.is_none()
            || !matches_opening(r, model, opening)
            || control::assigned(r, model, 0).is_err()
        {
            return Err(MISSING);
        }
    }
    for (key, raw) in entries(r, LIVE) {
        if key.len() != 128 {
            return Err(MISSING);
        }
        let round = id(&key[64..])?;
        let row = grant(r, round)?;
        if row.finished.is_some() || id(&key[..64])? != row.lease || borsh::from_slice::<Hash64>(raw).map_err(|_| MISSING)? != round {
            return Err(MISSING);
        }
    }
    for (key, raw) in entries(r, GRANT) {
        let round = id(key)?;
        let g: Grant = borsh::from_slice(raw).map_err(|_| MISSING)?;
        g.window()?;
        if g.lane >= 256 || read::<Lane>(r, LANE, g.model)?.is_none_or(|(o, l, _)| l != g.lane || o != g.opening) {
            return Err(MISSING);
        }
        if !control::reservation_matches(r, g.terms, g.model, g.opening, g.round, g.boundary, g.assigned, round)
            || g.finished == Some(Hash64::default())
            || g.conflict == Some(Hash64::default())
        {
            return Err(MISSING);
        }
        let duty = fast_cycle::lease_from_route(r, g.lease).map_err(|_| MISSING)?.ok_or(MISSING)?;
        let start = duty.profile.consensus_time(g.start).map_err(|_| MISSING)?;
        let n = duty.profile.cycle_at(start).ok_or(MISSING)?;
        let plan = CyclePlanV1::listing(&duty.lease, n, g.lane * 5 + u16::from(g.boundary / 2)).map_err(|_| MISSING)?;
        let cycle: CycleVssStateV1 = fast_vss::listing_cycle_from_route(r, plan.listing_id()).map_err(|_| MISSING)?;
        let ready = cycle.ready().ok_or(MISSING)?;
        let q = ready.rounds[usize::from(g.boundary % 2)];
        if cycle.plan != plan
            || cycle.profile != duty.profile
            || ready.accepted.clock_ms >= start.0
            || start.0.checked_add(ROUND_MS).is_none_or(|end| end > duty.lease.coverage_until_ms)
            || q.round != round
            || q.qual_root != g.qualification
            || g.serial != serial(n, g.lane, g.boundary)?
            || cycle.reclaimed_at.is_some() && g.finished.is_none()
        {
            return Err(MISSING);
        }
        if let Some(block) = g.conflict {
            let f = fast_vss::listing_freeze_from_route(r, round).map_err(|_| MISSING)?.ok_or(MISSING)?;
            let packets: Vec<FastPublicationPacketV1> = fast_vss::listing_shares_from_route(r, round).map_err(|_| MISSING)?;
            if packets.len() != 3 || !packets.iter().any(|v| v.accepted.block == block) {
                return Err(MISSING);
            }
            let raw: Vec<_> = packets.iter().map(|p| p.payload.as_slice()).collect();
            if cycle.reclaimed_at.is_none() && wire::reconstruct(&q, f.freeze, &raw).is_ok() {
                return Err(MISSING);
            }
        }
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub fn check_listing_contract_v1(&self, expected: Option<Contract>) -> ResultV<()> {
        let Some(r) = self.kernel_route.as_ref() else { return if expected.is_none() { Ok(()) } else { Err(MISSING) } };
        control::check_contract(r, expected)?;
        crate::palw_state_v2::moe3_order::evidence::check_snapshot(self, expected)?;
        fast_vss::check_listing_terms(self, expected)
    }
}

// Called on the destination of redo and the source of undo. Multiple
// consecutive writes of a lane are legal on the switch to continuous.
pub(in crate::palw_state_v2::moe3_order::batch) fn check_replay(
    s: &PalwChainStateV2,
    p: PalwBlockContextV2,
    changes: &[PalwDeltaEntryV2],
) -> ResultV<()> {
    let Some(r) = &s.kernel_route else { return Ok(()) };
    crate::palw_state_v2::moe3_order::evidence::check_replay(s, changes)?;
    let mut final_rows = BTreeMap::new();
    let mut leases = BTreeSet::new();
    for change in changes {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = change else { continue };
        if !(k.starts_with(GRANT) || k.starts_with(LIVE) || k.starts_with(HELD) || k.starts_with(LANE)) {
            continue;
        }
        if !control::enabled(r) || final_rows.insert(k, new.as_deref()).is_some_and(|prior| prior != old.as_deref()) {
            return Err(MISSING);
        }
        if let Some(suffix) = k.strip_prefix(GRANT) {
            let round = id(suffix)?;
            let g: Grant = borsh::from_slice(new.as_deref().ok_or(MISSING)?).map_err(|_| MISSING)?;
            g.window()?;
            if let Some(raw) = old {
                let prev: Grant = borsh::from_slice(raw).map_err(|_| MISSING)?;
                if prev.finished.is_some()
                    || prev.policy(round)? != g.policy(round)?
                    || !(g.finished == Some(p.block) && prev.conflict == g.conflict
                        || g.finished.is_none() && prev.conflict.is_none() && g.conflict == Some(p.block))
                {
                    return Err(MISSING);
                }
            } else if g.assigned != p.block || g.finished.is_some() || g.conflict.is_some() {
                return Err(MISSING);
            }
            if !control::reservation_matches(r, g.terms, g.model, g.opening, g.round, g.boundary, g.assigned, round) {
                return Err(MISSING);
            }
            leases.insert(g.lease);
        } else if let Some(suffix) = k.strip_prefix(LIVE) {
            if suffix.len() != 128 || old.is_some() == new.is_some() {
                return Err(MISSING);
            }
            let round = id(&suffix[64..])?;
            let g = grant(r, round)?;
            if id(&suffix[..64])? != g.lease
                || id(new.as_deref().or(old.as_deref()).ok_or(MISSING)?)? != round
                || if new.is_some() { g.assigned != p.block } else { g.finished != Some(p.block) }
            {
                return Err(MISSING);
            }
            leases.insert(g.lease);
        } else if let Some(suffix) = k.strip_prefix(LANE) {
            let model = id(suffix)?;
            let (opening, lane, closed): Lane = borsh::from_slice(new.as_deref().ok_or(MISSING)?).map_err(|_| MISSING)?;
            if lane >= 256 || !matches_opening(r, model, opening) || old.is_none() && control::assigned(r, model, 0)?.0 != p.block {
                return Err(MISSING);
            }
            if let Some(old) = old {
                if closed != Some(p.block) || borsh::from_slice::<Lane>(old).map_err(|_| MISSING)? != (opening, lane, None) {
                    return Err(MISSING);
                }
            } else if closed.is_some() {
                return Err(MISSING);
            }
        } else if let Some(suffix) = k.strip_prefix(HELD) {
            let lane = u16::from_be_bytes(suffix.try_into().map_err(|_| MISSING)?);
            if old.is_some() == new.is_some() {
                return Err(MISSING);
            }
            let model = id(new.as_deref().or(old.as_deref()).ok_or(MISSING)?)?;
            let (_, assigned, closed) = read::<Lane>(r, LANE, model)?.ok_or(MISSING)?;
            if lane != assigned || if new.is_some() { control::assigned(r, model, 0)?.0 != p.block } else { closed != Some(p.block) } {
                return Err(MISSING);
            }
        }
    }
    for (k, raw) in final_rows {
        if r.aux.get(&(TABLE, k.to_vec())).map(Vec::as_slice) != raw {
            return Err(MISSING);
        }
        if let Some(suffix) = k.strip_prefix(GRANT) {
            let round = id(suffix)?;
            let g = grant(r, round)?;
            if r.aux_row::<Hash64>(TABLE, &g.live_key(round)) != g.finished.is_none().then_some(round) {
                return Err(MISSING);
            }
        }
    }
    for lease in leases {
        fast_cycle::retained_stock(s, lease).map_err(|_| MISSING)?;
    }
    Ok(())
}
