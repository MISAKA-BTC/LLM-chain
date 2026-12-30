//! Original, one-use market grants. A grant is indexed by the actual
//! independent VSS RoundRef. No secondary search for unused or newer stock.
use super::*;
use crate::{
    palw_fast_final600::{ConsensusTimeMs, FastFinalProfileV1, cycle::CyclePlanV1},
    palw_native_resource_v1::wire::wire_struct,
    palw_state_v2::{
        fast_cycle,
        fast_vss::{self, FastRoundFreezeReceiptV1},
    },
    palw_tb1::fast_cycle_release as wire,
};
use borsh::{BorshDeserialize, BorshSerialize};

mod capacity;
pub(crate) use capacity::{check_evidence_scope, check_selected_lease, due_lanes, market_room_for, stage_peak};
const GRANT: &[u8] = b"MOE3/listing/v7/TB1/";
const LIVE: &[u8] = b"MOE3/listing/v7/TB1-live/";
const MISSING: PalwStateV2Error = DeltaMismatch("T13-MARKET-1 missing or inconsistent native supply evidence");
type Contract = (Hash64, Hash64, Hash64);
#[derive(Clone, Copy, PartialEq, Eq, Debug, BorshSerialize, BorshDeserialize)]
struct Grant {
    terms: Contract,
    model: Hash64,
    opening: Hash64,
    round: u8,
    boundary: u8,
    start: u64,
    lane: u16,
    serial: u64,
    lease: Hash64,
    qualification: Hash64,
    assigned: Hash64,
    conflict: Option<Hash64>,
    finished: Option<Hash64>,
}
wire_struct!(Grant;Contract,Hash64,Hash64,u8,u8,u64,u16,u64,Hash64,Hash64,Hash64,Option<Hash64>,Option<Hash64>);

impl Grant {
    fn window(&self) -> ResultV<(u64, u64)> {
        if self.lane >= 256 || self.boundary >= 9 || self.round >= ROUNDS || self.serial % 10 != u64::from(self.boundary) {
            return Err(MISSING);
        }
        let from = self.start.checked_add(750_000 + u64::from(self.boundary) * 15_000).ok_or(MISSING)?;
        Ok((from, from.checked_add(14_999).ok_or(MISSING)?))
    }
    fn profile(&self, r: &Route) -> ResultV<FastFinalProfileV1> {
        Ok(fast_cycle::lease_from_route(r, self.lease).map_err(|_| MISSING)?.ok_or(MISSING)?.profile)
    }
    fn absolute_window(&self, profile: &FastFinalProfileV1) -> ResultV<(u64, u64)> {
        let (lo, hi) = self.window()?;
        Ok((profile.consensus_time(lo).map_err(|_| MISSING)?.0, profile.consensus_time(hi).map_err(|_| MISSING)?.0))
    }
    fn policy(mut self, id: Hash64) -> ResultV<Hash64> {
        self.finished = None;
        self.conflict = None;
        Ok(kaspa_hashes::blake2b_512_keyed(b"MISAKA/T13-MARKET-1/grant", &borsh::to_vec(&(self, id)).map_err(|_| MISSING)?))
    }
    // The short vote binds the close directly. Also bind that same position
    // into the release statement, even on sibling blocks with identical orders.
    fn frozen_policy(self, id: Hash64, close: fast_vss::PhaseCutV1) -> ResultV<Hash64> {
        let encoded = borsh::to_vec(&(self.policy(id)?, close)).map_err(|_| MISSING)?;
        Ok(kaspa_hashes::blake2b_512_keyed(b"MISAKA/T13-MARKET-1/frozen-grant", &encoded))
    }
    fn live_key(&self, id: Hash64) -> Vec<u8> {
        index(&index(LIVE, self.lease), id)
    }
}

pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    use crate::palw_state_v2::moe3_order::evidence;
    if k.starts_with(evidence::PREFIX) {
        return evidence::scan(k, r);
    }
    if k.strip_prefix(LANE).is_some_and(|s| s.len() == 64) {
        Some(Lane::scan_native_wire_v1(r))
    } else if k.strip_prefix(HELD).is_some_and(|s| s.len() == 2) {
        Some(Hash64::scan_native_wire_v1(r))
    } else if k.strip_prefix(GRANT).is_some_and(|s| s.len() == 64) {
        Some(Grant::scan_native_wire_v1(r))
    } else if k.strip_prefix(LIVE).is_some_and(|s| s.len() == 128) {
        Some(Hash64::scan_native_wire_v1(r))
    } else {
        None
    }
}
fn grant(r: &Route, id: Hash64) -> ResultV<Grant> {
    read(r, GRANT, id)?.ok_or(MISSING)
}
fn invalid(_: PalwStateV2Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "market TB1 original grant mismatch")
}
fn serial(n: u64, lane: u16, i: u8) -> ResultV<u64> {
    n.checked_mul(2560).and_then(|s| s.checked_add(10 * u64::from(lane) + u64::from(i))).filter(|_| i < 9 && lane < 256).ok_or(MISSING)
}
pub(super) fn allocate(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    model: Hash64,
    opening: Hash64,
    round: u8,
    start: u64,
) -> ResultV<Option<[Hash64; 9]>> {
    let terms = b.extras.t13_market_1.ok_or(MISSING)?;
    if model == Hash64::default() || opening == Hash64::default() || round >= ROUNDS {
        return Err(MISSING);
    }
    let (original, lane, _) = read::<Lane>(db(&b.state)?, LANE, model)?.ok_or(MISSING)?;
    if original != opening {
        return Err(MISSING);
    }
    let mut source = None;
    for duty in b.state.fast_cycle_leases().map_err(|_| MISSING)? {
        let Some(n) = duty.profile.cycle_at(duty.profile.consensus_time(start).map_err(|_| MISSING)?) else { continue };
        if !duty.lease.resident() || !duty.lease.admits_sequence(n) || duty.lease.network != terms.0 {
            continue;
        }
        if source.replace((duty, n)).is_some() {
            return Err(MISSING);
        }
    }
    let rules = capacity::rules(b)?;
    if let Some(rules) = rules {
        capacity::check_allocation(&b.state, rules, model, opening, lane, source.as_ref().map(|(duty, _)| duty))?;
    }
    let Some((duty, n)) = source else { return Ok(None) };
    let lease = duty.id();
    // A genuine failed individual preparation may stay unassigned. A
    // missing service hold or storage contract cannot fund that fallback.
    let unavailable = || if rules.is_some() { Err(MISSING) } else { Ok(None) };
    let absolute_start = duty.profile.consensus_time(start).map_err(|_| MISSING)?.0;
    if duty.released_seats != 0
        || p.daa_score >= duty.lease.original_service_until_exclusive_daa
        || absolute_start.checked_add(ROUND_MS).is_none_or(|end| end > duty.lease.coverage_until_ms)
        || fast_cycle::available_retained_stock(&b.state, lease).map_err(|_| MISSING)? < 9 * PUBLICATION_BYTES
    {
        return unavailable();
    }
    let keys = fast_vss::role_keys(&b.state, lease).map_err(|_| MISSING)?;
    for (seat, &(owner, bond)) in duty.seats.iter().enumerate() {
        let Some(lot) = b.state.gc2_held_service_lot(lease, bond) else { return unavailable() };
        if lot.owner != owner
            || lot.index != duty.lot_indices[seat]
            || lot.remaining != duty.lease.per_seat_exposure_sompi
            || b.state.bmr1_source(bond).is_none_or(|s| s.owner != owner || s.reserved < lot.remaining)
            || b.state
                .tb1_common_duty_keys(duty.lease.role_assignment, seat as u8)
                .map_err(|_| MISSING)?
                .is_none_or(|row| row.signing_key != keys[seat] || row.channels[..2].contains(&Hash64::default()))
        {
            return unavailable();
        }
    }
    let mut ids = [Hash64::default(); 9];
    let mut rows = Vec::with_capacity(9);
    for i in 0..9u8 {
        let plan = CyclePlanV1::listing(&duty.lease, n, lane * 5 + u16::from(i / 2)).map_err(|_| MISSING)?;
        let Some(cycle) = b.state.fast_vss_cycle(plan.listing_id()).map_err(|_| MISSING)? else { return Ok(None) };
        if cycle.plan != plan || cycle.profile != duty.profile {
            return Err(MISSING);
        }
        let Some(ready) = cycle.ready() else { return Ok(None) };
        if cycle.reclaimed_at.is_some() || ready.accepted.blue_score >= p.blue_score || ready.accepted.clock_ms >= absolute_start {
            return Ok(None);
        }
        let q = ready.rounds[usize::from(i % 2)];
        q.with_qualification(&keys, |_| Ok(())).map_err(|_| MISSING)?;
        if q.round != cycle.round_refs(&b.state).map_err(|_| MISSING)?[usize::from(i % 2)].id() {
            return Err(MISSING);
        }
        if read::<Grant>(db(&b.state)?, GRANT, q.round)?.is_some() {
            return Ok(None);
        }
        if b.state.fast_vss_freeze(q.round).map_err(|_| MISSING)?.is_some() {
            return Err(MISSING);
        }
        ids[usize::from(i)] = q.round;
        rows.push(Grant {
            terms,
            model,
            opening,
            round,
            boundary: i,
            start,
            lane,
            serial: serial(n, lane, i)?,
            lease,
            qualification: q.qual_root,
            assigned: p.block,
            conflict: None,
            finished: None,
        });
    }
    if BTreeSet::from(ids).len() != 9 || ids.contains(&Hash64::default()) {
        return Err(MISSING);
    }
    for (row, id) in rows.iter().zip(ids) {
        b.write_kernel_row_encoded_v1(TABLE, &index(GRANT, id), Some(row))?;
        b.write_kernel_row_encoded_v1(TABLE, &row.live_key(id), Some(&id))?;
    }
    Ok(Some(ids))
}
pub(super) fn freeze(b: &mut TransitionBuilder<'_>, p: &PalwBlockContextV2, id: Hash64, input: Hash64, now: u64) -> ResultV<()> {
    let row = grant(db(&b.state)?, id)?;
    let (from, to) = row.window()?;
    if !(from..=to).contains(&now) || row.finished.is_some() || row.conflict.is_some() || Some(row.terms) != b.extras.t13_market_1 {
        return Err(MISSING);
    }
    let clock = row.profile(db(&b.state)?)?.consensus_time(now).map_err(|_| MISSING)?;
    let close = fast_vss::PhaseCutV1 { block: p.block, blue_score: p.blue_score, daa_score: p.daa_score, clock_ms: clock.0 };
    fast_vss::freeze_listing(b, p, id, row.frozen_policy(id, close)?, input, clock.0)
}
pub(super) fn release(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    id: Hash64,
    block: Hash64,
    input: Hash64,
    now: u64,
) -> ResultV<Option<(u64, Option<[u8; 32]>)>> {
    let mut row = grant(db(&b.state)?, id)?;
    let clock = row.profile(db(&b.state)?)?.consensus_time(now).map_err(|_| MISSING)?;
    let f = b.state.fast_vss_freeze(id).map_err(|_| MISSING)?.ok_or(MISSING)?;
    let (from, to) = row.window()?;
    if !(from..=to).contains(&now)
        || row.finished.is_some()
        || row.conflict.is_some()
        || Some(row.terms) != b.extras.t13_market_1
        || f.close.block != block
        || f.consumer_root != input
        || f.policy_root != row.frozen_policy(id, f.close)?
        || f.close.blue_score >= p.blue_score
        || f.close.block == p.block
        || f.close.clock_ms > clock.0
    {
        return Err(MISSING);
    }
    let (cycle, purpose) = b.state.fast_vss_round(id).map_err(|_| MISSING)?.ok_or(MISSING)?;
    let q = cycle.ready().ok_or(MISSING)?.rounds[usize::from(purpose)];
    let records = b.state.fast_vss_releases(id).map_err(|_| MISSING)?;
    if records.len() < 3 {
        return Ok(None);
    }
    let packets: Vec<_> = records.iter().map(|v| v.payload.as_slice()).collect();
    let Ok(result) = wire::reconstruct(&q, f.freeze, &packets) else {
        row.conflict = Some(p.block);
        b.write_kernel_row_encoded_v1(TABLE, &index(GRANT, id), Some(&row))?;
        return Ok(Some((row.serial, None)));
    };
    let Some(cert) = b.state.fast_vss_certificate(id).map_err(|_| MISSING)? else { return Ok(None) };
    if cert.accepted.block != p.block
        || cert.accepted.clock_ms != clock.0
        || cert.accepted.blue_score != p.blue_score
        || cert.accepted.daa_score != p.daa_score
        || cert.freeze != f.freeze
        || cert.close != block
        || cert.seed != result.seed
        || cert.release_root != result.release_root
    {
        return Err(MISSING);
    }
    Ok(Some((row.serial, Some(cert.seed))))
}

pub(super) fn finish(b: &mut TransitionBuilder<'_>, p: &PalwBlockContextV2, ids: &[Hash64; 9]) -> ResultV<()> {
    for (i, &id) in ids.iter().enumerate() {
        let mut row = grant(db(&b.state)?, id)?;
        let live = row.live_key(id);
        if row.finished.is_some() || usize::from(row.boundary) != i || db(&b.state)?.aux_row::<Hash64>(TABLE, &live) != Some(id) {
            return Err(MISSING);
        }
        row.finished = Some(p.block);
        b.write_kernel_row_encoded_v1(TABLE, &index(GRANT, id), Some(&row))?;
        b.write_kernel_row_encoded_v1(TABLE, &live, None::<&Hash64>)?;
    }
    Ok(())
}
mod restore;
pub(in crate::palw_state_v2::moe3_order::batch) use restore::check_replay;
pub(crate) use restore::{candidate_clock, raw_through, replay_clock, reserved_bytes, selected_clock, window};
pub(super) use restore::{check_assignment, check_event, snapshot};

// Each accepted payload is bounded by the existing FastVss codecs. Include
// freeze, close index, stable quorum, four full releases and certificate.
pub(crate) const PUBLICATION_BYTES: u64 = 65_536;

const LANE: &[u8] = b"MOE3/listing/v7/TB1-lane/";
const HELD: &[u8] = b"MOE3/listing/v7/TB1-held/";
type Lane = (Hash64, u16, Option<Hash64>);
fn held(lane: u16) -> Vec<u8> {
    [HELD, &lane.to_be_bytes()].concat()
}
#[cfg(test)]
fn reserve_market(b: &mut TransitionBuilder<'_>, p: &PalwBlockContextV2, model: Hash64, opening: Hash64) -> ResultV<()> {
    if capacity::rules(b)?.is_some() {
        return Err(MISSING);
    }
    reserve_market_at(b, p, model, opening, 0)
}
pub(super) fn reserve_market_at(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    model: Hash64,
    opening: Hash64,
    start: u64,
) -> ResultV<()> {
    let r = db(&b.state)?;
    let genesis = b.extras.t13_market_1.is_some_and(|t| opening == t.1)
        && b.extras.batch_auction.is_some_and(|a| a.activation_daa == 0)
        && !r.aux.contains_key(&(TABLE, CLOCK.to_vec()));
    if (opening != p.block && !genesis) || read::<Lane>(r, LANE, model)?.is_some() {
        return Err(MISSING);
    }
    let lane = if let Some(rules) = capacity::rules(b)? {
        capacity::opening_lane(b, model, opening, start, rules)?
    } else {
        let count = fast_vss::listing::lane_count(b.extras.exec_schedule_policy.as_ref().ok_or(MISSING)?).ok_or(MISSING)?;
        (0..count).find(|&i| !r.aux.contains_key(&(TABLE, held(i)))).ok_or(DeltaMismatch("market TB1 reservation unavailable"))?
    };
    b.write_kernel_row_encoded_v1(TABLE, &held(lane), Some(&model))?;
    b.write_kernel_row_encoded_v1(TABLE, &index(LANE, model), Some(&(opening, lane, None::<Hash64>)))
}
pub(super) fn end_market(b: &mut TransitionBuilder<'_>, p: &PalwBlockContextV2, model: Hash64, opening: Hash64) -> ResultV<()> {
    let r = db(&b.state)?;
    let (original, lane, closed) = read::<Lane>(r, LANE, model)?.ok_or(MISSING)?;
    if original != opening || closed.is_some() || r.aux_row::<Hash64>(TABLE, &held(lane)) != Some(model) {
        return Err(MISSING);
    }
    b.write_kernel_row_encoded_v1(TABLE, &held(lane), None::<&Hash64>)?;
    b.write_kernel_row_encoded_v1(TABLE, &index(LANE, model), Some(&(opening, lane, Some(p.block))))
}

pub(crate) fn outstanding(state: &PalwChainStateV2, id: Hash64) -> ResultV<bool> {
    Ok(read::<Grant>(db(state)?, GRANT, id)?.is_some_and(|g| g.finished.is_none()))
}
pub(crate) fn pending(state: &PalwChainStateV2, id: Hash64) -> io::Result<bool> {
    let g = grant(db(state).map_err(invalid)?, id).map_err(invalid)?;
    Ok(g.conflict.is_none() && g.finished.is_none())
}
pub fn market_room(
    s: &PalwChainStateV2,
    policy: &crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
) -> ResultV<bool> {
    let maximum = fast_vss::listing::lane_count(policy).ok_or(MISSING)?;
    Ok(entries(db(s)?, HELD).take(maximum.into()).count() < usize::from(maximum))
}

#[cfg(test)]
mod tests;
