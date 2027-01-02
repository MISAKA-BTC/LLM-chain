//! Nonexclusive conditional quotas. The selected ledger records useful source,
//! paid and empty-phase opportunities separately. Occupied blocks spend none.
use super::*;
use crate::palw_state_v2::{
    PalwChainStateV2,
    gc2_dealer_lifecycle::event_stages::Gc2EventStageState,
    gc2_dealer_publication::{self as publication, payment},
    gc2_shared_calendar::PendingFunding,
};

const STATE: &[u8] = b"gc2/conditional-progress/v6/";
const LIVE: &[u8] = b"gc2/conditional-live/v6/";
const TERMINAL: &[u8] = b"gc2/conditional-expired-slot/v6/";
#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
pub(super) struct Terminal {
    pub(super) slot: Hash64,
    pub(super) claim: Hash64,
    pub(super) blocks: [Hash64; 2],
    deadline: u64,
    until: u64,
    budget: Hash64,
}
pub(super) fn terminal(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<Terminal>> {
    fetch(r, &key(TERMINAL, id))
}
const CLOCK6: &[u8] = b"gc2/conditional-clock/v6";
const ROUND_ROBIN: &[u8] = b"gc2/conditional-empty-owner/v6";
pub(super) const RETENTION: u64 = (bytes(STATE, 64, 7 * 2 + 4 * 2 + 7 * (89 + 8) + 89 + 3 * 64)
    + bytes(TERMINAL, 64, 5 * 64 + 16)
    + bytes(LIVE, 64, 1)
    + bytes(CLOCK6, 0, 8)
    + bytes(ROUND_ROBIN, 0, 64)) as u64;

#[derive(Clone, Copy, Default, BorshSerialize, BorshDeserialize)]
pub(super) struct Cursor {
    pub(super) used: [u16; 7],
    empty: [u16; 4],
    closed: [Option<PalwBlockContextV2>; 7],
    ticks: [u64; 7],
    expired: Option<PalwBlockContextV2>,
    pub(super) claim: Hash64,
    pub(super) blocks: [Hash64; 2],
}
impl Cursor {
    fn phase(&self) -> Option<usize> {
        self.closed.iter().position(Option::is_none)
    }
    pub(super) fn live(&self) -> bool {
        self.expired.is_none() && self.phase().is_some()
    }
    pub(super) fn contains_source(&self, row: &SelectedBooking, index: usize) -> bool {
        row.stage(index)
            .is_some_and(|s| index - row.counts[..s].iter().map(|n| usize::from(*n)).sum::<usize>() < usize::from(self.used[s]))
    }
    fn open(&self, stage: usize, tick: u64, delay: u64) -> bool {
        self.live()
            && self.phase() == Some(stage)
            && (stage == 0 || self.ticks[stage - 1].checked_add(delay.max(1)).is_some_and(|first| tick >= first))
    }
}
pub(super) fn get(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<Cursor>> {
    fetch(r, &key(STATE, id))
}
pub(super) fn put(b: &mut TransitionBuilder<'_>, id: Hash64, c: &Cursor) -> Result<(), PalwStateV2Error> {
    b.write_kernel_row_encoded_v1(TABLE, &key(STATE, id), Some(c))
}
pub(in crate::palw_state_v2) fn conditional_active(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<bool> {
    Ok(event_service_status(r, id)? == Some(true))
}
pub(in crate::palw_state_v2) fn event_service_status(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<bool>> {
    Ok(if let Some(c) = get(r, id)? { Some(c.live()) } else { terminal(r, id)?.map(|_| false) })
}
pub(super) fn knows_slot(r: &PalwKernelRouteStateV1) -> bool {
    rows(r, STATE).next().is_some() || rows(r, TERMINAL).next().is_some()
}
pub(super) fn last_served(r: &PalwKernelRouteStateV1) -> io::Result<Option<Hash64>> {
    fetch(r, ROUND_ROBIN)
}
pub(super) fn has_live(r: &PalwKernelRouteStateV1) -> bool {
    rows(r, LIVE).next().is_some()
}
fn tick(r: &PalwKernelRouteStateV1) -> io::Result<u64> {
    required::<u64>(r, CLOCK6)?.checked_add(1).ok_or_else(|| invalid("conditional GC2 clock overflow"))
}
pub(in crate::palw_state_v2) fn conditional_claim_within_phase(r: &PalwKernelRouteStateV1, id: Hash64, daa: u64) -> io::Result<bool> {
    let Some(c) = get(r, id)?.filter(|c| c.live()) else { return Ok(false) };
    let stage = c.phase().ok_or_else(|| invalid("conditional Claim lacks active phase"))?;
    let term = super::super::conditional::read(r, id)?
        .and_then(|b| b.stage(stage))
        .ok_or_else(|| invalid("conditional Claim lacks signed phase deadline"))?;
    Ok((term.earliest..=term.deadline).contains(&daa))
}
pub(super) fn stage_available(r: &PalwKernelRouteStateV1, id: Hash64, stage: usize) -> io::Result<bool> {
    let c: Cursor = required(r, &key(STATE, id))?;
    if stage >= 7 || !c.live() || c.phase() != Some(stage) {
        return Ok(false);
    }
    let terms = super::super::conditional::read(r, id)?
        .and_then(|t| t.stage(stage))
        .ok_or_else(|| invalid("conditional GC2 terms missing"))?;
    Ok(c.open(stage, tick(r)?, terms.delay)
        && c.used[stage] < terms.units
        && (stage >= 3 || u32::from(c.used[stage]) + u32::from(c.empty[stage]) < u32::from(terms.units)))
}
pub(in crate::palw_state_v2) fn event_state(
    state: &PalwChainStateV2,
    r: &PalwKernelRouteStateV1,
    id: Hash64,
) -> io::Result<Option<Gc2EventStageState>> {
    let Some(c) = get(r, id)? else { return Ok(None) };
    let next_stage = if let Some(stage) = c.phase()
        && c.live()
        && stage_available(r, id, stage)?
    {
        let p = plan2::read_pending(r, id)?.ok_or_else(|| invalid("missing conditional GC2 plan"))?;
        let active = state.gc2_dealer_slot_was_activated(p.grant.round.slot)
            && state.last_point().is_some_and(|at| at.blue_score >= p.grant.exchange_until_blue);
        active.then_some(stage as u8)
    } else {
        None
    };
    Ok(Some(Gc2EventStageState {
        version: plan2::EVENT_VERSION,
        closed: c.closed,
        next_stage,
        source_units: c.used,
        paid_units: payment::paid_event_units(r, id)?,
        empty_opportunities: c.empty,
        failed_at: c.expired.zip(c.phase()).map(|(at, i)| (i as u8, at)),
    }))
}
pub(super) fn store_new(b: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    if get(route(b)?, id).map_err(transition_error)?.is_some() {
        return Err(stale());
    }
    if fetch::<u64>(route(b)?, CLOCK6).map_err(transition_error)?.is_none() {
        b.write_kernel_row_encoded_v1(TABLE, CLOCK6, Some(&0u64))?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(LIVE, id), Some(&true))?;
    put(b, id, &Cursor::default())
}
fn retire(b: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    b.write_kernel_row_encoded_v1::<bool>(TABLE, &key(LIVE, id), None)?;
    if rows(route(b)?, LIVE).next().is_none() {
        b.write_kernel_row_encoded_v1::<u64>(TABLE, CLOCK6, None)?;
        if route(b)?.aux.contains_key(&(TABLE, ROUND_ROBIN.to_vec())) {
            b.write_kernel_row_encoded_v1::<Hash64>(TABLE, ROUND_ROBIN, None)?;
        }
    }
    Ok(())
}
pub(super) fn remove(b: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    let c: Cursor = required(route(b)?, &key(STATE, id)).map_err(transition_error)?;
    if c.used != [0; 7] {
        return Err(stale());
    }
    if c.live() {
        retire(b, id)?;
    }
    // One compact receipt per original trial. The same permanent slot index
    // and max_trials budget already bound cancelled plans. No live service,
    // fee lock or periodic clock is kept for a cancelled job.
    let r = route(b)?;
    let pending = plan2::read_pending(r, id).map_err(transition_error)?.ok_or_else(stale)?;
    if terminal(r, id).map_err(transition_error)?.is_some() {
        return Err(stale());
    }
    let end = Terminal {
        slot: pending.grant.round.slot,
        claim: c.claim,
        blocks: c.blocks,
        deadline: pending.grant.round.deadline_exclusive_daa,
        until: pending.until_daa,
        budget: pending.payment_budget,
    };
    b.write_kernel_row_encoded_v1(TABLE, &key(TERMINAL, id), Some(&end))?;
    b.write_kernel_row_encoded_v1::<Cursor>(TABLE, &key(STATE, id), None)
}
fn close_if_complete(
    b: &mut TransitionBuilder<'_>,
    id: Hash64,
    c: &mut Cursor,
    stage: usize,
    point: &PalwBlockContextV2,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    if !c.live() || c.phase() != Some(stage) {
        return Ok(());
    }
    let r = route(b)?;
    let booking: SelectedBooking = required(r, &key(super::PREFIX, id)).map_err(transition_error)?;
    let paid = payment::paid_event_units(r, id).map_err(transition_error)?;
    if c.used[stage] != paid[stage] {
        return Ok(());
    }
    let complete = match stage {
        0..=2 => u32::from(paid[stage]) + u32::from(c.empty[stage]) == u32::from(booking.counts[stage]),
        3 => {
            u32::from(paid[3]) + u32::from(c.empty[3]) >= u32::from(booking.counts[3])
                && paid[3] >= 9
                && publication::conditional_paid_ready_quorum(r, id).map_err(transition_error)?
        }
        4 => paid[4] == 3 && c.blocks[1] != Hash64::default(),
        5 | 6 => paid[stage] == 1,
        _ => return Err(stale()),
    };
    if complete {
        let end =
            super::super::conditional::read(r, id).map_err(transition_error)?.and_then(|t| t.stage(stage)).ok_or_else(stale)?.deadline;
        if point.daa_score > end {
            c.expired = Some(*point);
        } else {
            c.closed[stage] = Some(*point);
            c.ticks[stage] = now;
        }
        if !c.live() {
            retire(b, id)?;
        }
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn observe_payment(
    b: &mut TransitionBuilder<'_>,
    id: Hash64,
    stage: usize,
    point: &PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    let Some(mut c) = get(route(b)?, id).map_err(transition_error)? else { return Ok(()) };
    if !c.live() {
        return Ok(());
    }
    let now = tick(route(b)?).map_err(transition_error)?;
    close_if_complete(b, id, &mut c, stage, point, now)?;
    put(b, id, &c)
}
/// Projectors pass no empty-block proof. Authoritative candidates identify
/// the actual selected body, so reorg and replay see the same opportunity.
pub(in crate::palw_state_v2) fn finish_conditional(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    proposal: Option<&VerifiedGc2DealerStageV1>,
    unused: Option<[u64; 2]>,
) -> Result<(), PalwStateV2Error> {
    let Some(r) = b.state.kernel_route() else { return Ok(()) };
    if rows(r, LIVE).next().is_none() {
        return Ok(());
    }
    let now = tick(r).map_err(transition_error)?;
    let manifest = crate::palw_state_v2::gc2_protocol_profile::read(r).map_err(transition_error)?.ok_or_else(stale)?;
    let cap = manifest.manifest.dealer.max_trials as usize;
    let cursor = fetch::<Hash64>(r, ROUND_ROBIN).map_err(transition_error)?;
    let count = rows(r, LIVE).take(cap.saturating_add(1)).count();
    if count > cap {
        return Err(stale());
    }
    let bytes = (count as u64).checked_mul(64).ok_or_else(stale)?;
    let _lease = crate::palw_native_resource_v1::reserve_native_requests_v1(bytes).map_err(PalwStateV2Error::NativeResource)?;
    let mut ids = Vec::new();
    ids.try_reserve_exact(count).map_err(|error| {
        PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<Cursor>(
            "GC2 live index",
            &error.to_string(),
        ))
    })?;
    for (k, _) in rows(r, LIVE) {
        if ids.len() >= cap {
            return Err(stale());
        }
        ids.push(fixed_hash(&k[LIVE.len()..]).map_err(transition_error)?);
    }
    if let Some(previous) = cursor {
        let split = ids.partition_point(|id| *id <= previous);
        ids.rotate_left(split);
    }
    let mut empty_owner = None;
    let mut actual_owner = b.extras.gc2_claim_quota.as_ref().map(|p| p.id);
    for id in ids {
        let r = route(b)?;
        let mut c: Cursor = required(r, &key(STATE, id)).map_err(transition_error)?;
        let stage = c.phase().ok_or_else(stale)?;
        let term = super::super::conditional::read(r, id).map_err(transition_error)?.and_then(|t| t.stage(stage)).ok_or_else(stale)?;
        if point.daa_score > term.deadline {
            c.expired = Some(*point);
            put(b, id, &c)?;
            retire(b, id)?;
            continue;
        }
        let presents = proposal.filter(|p| p.reservation() == id);
        if let Some(event) = presents {
            if event.point() != *point
                || event.stage() != stage
                || !c.open(stage, now, term.delay)
                || !parent.gc2_conditional_service_at(id, point.blue_score, point.daa_score, stage as u8).map_err(transition_error)?
                || c.used[stage] >= term.units
                || stage < 3 && u32::from(c.used[stage]) + u32::from(c.empty[stage]) >= u32::from(term.units)
            {
                return Err(stale());
            }
            let booking: SelectedBooking = required(r, &key(super::PREFIX, id)).map_err(transition_error)?;
            let idx = booking.counts[..stage].iter().sum::<u16>().checked_add(c.used[stage]).ok_or_else(stale)?;
            let k = used(id, idx);
            if r.aux.contains_key(&(TABLE, k.clone())) {
                return Err(stale());
            }
            actual_owner = Some(id);
            c.used[stage] += 1;
            b.write_kernel_row_encoded_v1(TABLE, &k, Some(&point.block))?;
            put(b, id, &c)?;
        } else if let Some(background) = unused
            && proposal.is_none()
            && empty_owner.is_none()
            && stage < 4
            && u32::from(c.used[stage]) + u32::from(c.empty[stage]) < u32::from(term.units)
            && c.open(stage, now, term.delay)
            && parent.gc2_event_stage_state(id).map_err(transition_error)?.is_some_and(|v| v.next_stage == Some(stage as u8))
            && parent
                .kernel_route()
                .map(|pre| payment::paid_event_units(pre, id))
                .transpose()
                .map_err(transition_error)?
                .is_some_and(|paid| paid[stage] == c.used[stage])
            && parent
                .gc2_stage_with_background_at(id, point.blue_score, point.daa_score, stage as u8, background)
                .map_err(transition_error)?
        {
            c.empty[stage] = c.empty[stage].checked_add(1).ok_or_else(stale)?;
            close_if_complete(b, id, &mut c, stage, point, now)?;
            put(b, id, &c)?;
            empty_owner = Some(id);
        }
    }
    if rows(route(b)?, LIVE).next().is_some() {
        b.write_kernel_row_encoded_v1(TABLE, CLOCK6, Some(&now))?;
        if let Some(id) = actual_owner.or(empty_owner) {
            b.write_kernel_row_encoded_v1(TABLE, ROUND_ROBIN, Some(&id))?;
        }
    }
    Ok(())
}
pub(super) fn validate(r: &PalwKernelRouteStateV1, id: Hash64, row: &SelectedBooking, p: &PendingFunding) -> io::Result<()> {
    let c: Cursor = required(r, &key(STATE, id))?;
    let terms = super::super::conditional::read(r, id)?.ok_or_else(|| invalid("missing signed conditional bounds"))?;
    let paid = payment::paid_event_units(r, id)?;
    let mut suffix = false;
    let mut last = None::<PalwBlockContextV2>;
    let mut offset = 0u16;
    for (i, &paid_units) in paid.iter().enumerate() {
        let term = terms.stage(i).ok_or_else(|| invalid("unknown signed conditional stage"))?;
        let seen = u32::from(c.used[i]) + u32::from(c.empty.get(i).copied().unwrap_or(0));
        if c.used[i] > row.counts[i]
            || i != 3 && seen > u32::from(row.counts[i])
            || i == 3 && c.empty[i] > row.counts[i]
            || paid_units > c.used[i]
            || suffix && seen != 0
        {
            return Err(invalid("conditional quota or phase order differs"));
        }
        for n in 0..c.used[i] {
            let block = required(r, &used(id, offset + n))?;
            let source = publication::check_calendar_source(r, id, i, block)?;
            if !(term.earliest..=term.deadline).contains(&source.daa_score)
                || last.is_some_and(|q| source.blue_score <= q.blue_score || source.daa_score < q.daa_score)
            {
                return Err(invalid("conditional source differs from native order or signed ceiling"));
            }
            last = Some(source);
        }
        if let Some(at) = c.closed[i] {
            if suffix
                || paid_units != c.used[i]
                || at.block == Hash64::default()
                || !(term.earliest..=term.deadline).contains(&at.daa_score)
                || c.ticks[i] == 0
                || i > 0 && c.ticks[i - 1].checked_add(term.delay.max(1)).is_none_or(|v| v > c.ticks[i])
                || last.is_some_and(|p| at.blue_score <= p.blue_score || at.daa_score < p.daa_score)
                || i < 3 && seen != u32::from(row.counts[i])
                || i == 3 && (seen < u32::from(row.counts[3]) || !publication::conditional_paid_ready_quorum(r, id)?)
                || i == 4 && (paid_units != 3 || c.blocks[1] == Hash64::default())
                || i >= 5 && paid_units != 1
            {
                return Err(invalid("conditional stage terminal lacks its accepted predecessor or payment"));
            }
            last = Some(at);
        } else {
            suffix = true;
            if c.ticks[i] != 0 {
                return Err(invalid("unclosed conditional stage has a tick"));
            }
        }
        offset = offset.checked_add(row.counts[i]).ok_or_else(|| invalid("invalid conditional extent"))?;
    }
    if let Some(at) = c.expired {
        let stage = c.phase().and_then(|i| terms.stage(i)).ok_or_else(|| invalid("completed conditional service marked expired"))?;
        if at.block == Hash64::default() || at.daa_score <= stage.deadline {
            return Err(invalid("conditional service retired before its signed deadline"));
        }
    }
    if fetch::<bool>(r, &key(LIVE, id))? != c.live().then_some(true) {
        return Err(invalid("conditional active index differs"));
    }
    claims::validate(r, &c, p)
}
pub(super) fn validate_index(r: &PalwKernelRouteStateV1) -> io::Result<()> {
    for tag in [STATE, LIVE] {
        for (k, _) in rows(r, tag) {
            let id = fixed_hash(&k[tag.len()..])?;
            let booking: SelectedBooking = required(r, &key(super::PREFIX, id))?;
            if !booking.conditional() || tag == LIVE && !get(r, id)?.is_some_and(|c| c.live()) {
                return Err(invalid("orphan conditional GC2 state"));
            }
        }
    }
    let terminals = rows(r, TERMINAL).count();
    if terminals > 0 {
        let profile =
            crate::palw_state_v2::gc2_protocol_profile::read(r)?.ok_or_else(|| invalid("cancelled GC2 reservation lost profile"))?;
        let trials: u32 = required(r, super::super::PLAN_COUNT)?;
        if terminals > trials as usize || trials > profile.manifest.dealer.max_trials {
            return Err(invalid("GC2 compact terminal count exceeds signed trial stock"));
        }
        for (k, v) in rows(r, TERMINAL) {
            let id = fixed_hash(&k[TERMINAL.len()..])?;
            let t: Terminal = borsh::from_slice(v)?;
            let (until, at, budget): (u64, u64, Hash64) = required(r, &key(super::super::TERMINAL_RECEIPT, id))?;
            if t.slot == Hash64::default()
                || t.budget == Hash64::default()
                || t.deadline > t.until
                || (t.until, t.budget) != (until, budget)
                || at <= until
                || plan2::slot_reservation(r, t.slot)? != Some((id, true))
                || get(r, id)?.is_some()
                || plan2::read_pending(r, id)?.is_some()
            {
                return Err(invalid("cancelled conditional slot no longer matches its original fee/terminal owner"));
            }
            claims::validate_pair(r, t.claim, t.blocks, t.slot, t.deadline)?;
        }
    }
    if let Some(previous) = fetch::<Hash64>(r, ROUND_ROBIN)?
        && get(r, previous)?.is_none()
        && terminal(r, previous)?.is_none()
    {
        return Err(invalid("conditional rotation owner has no recorded reservation"));
    }
    let active = rows(r, LIVE).next().is_some();
    if active != fetch::<u64>(r, CLOCK6)?.is_some() || !active && fetch::<Hash64>(r, ROUND_ROBIN)?.is_some() {
        return Err(invalid("orphan conditional GC2 clock"));
    }
    Ok(())
}
pub(super) fn scan<R: Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if let Some(suffix) = k.strip_prefix(TERMINAL) {
        return Some(if suffix.len() != 64 {
            Err(invalid("invalid conditional terminal row width"))
        } else {
            Terminal::scan_native_wire_v1(frame)
        });
    }
    if k == CLOCK6 {
        return Some(u64::scan_native_wire_v1(frame));
    }
    if k == ROUND_ROBIN {
        return Some(Hash64::scan_native_wire_v1(frame));
    }
    for tag in [STATE, LIVE] {
        if let Some(suffix) = k.strip_prefix(tag) {
            return Some(if suffix.len() != 64 {
                Err(invalid("conditional state key extent differs"))
            } else if tag == STATE {
                Cursor::scan_native_wire_v1(frame)
            } else {
                bool::scan_native_wire_v1(frame)
            });
        }
    }
    None
}
crate::palw_native_resource_v1::native_struct!(Terminal;slot,claim,blocks,deadline,until,budget);
crate::palw_native_resource_v1::wire::wire_struct!(Terminal;Hash64,Hash64,[Hash64;2],u64,u64,Hash64);
crate::palw_native_resource_v1::native_struct!(Cursor;used,empty,closed,ticks,expired,claim,blocks);
crate::palw_native_resource_v1::wire::wire_struct!(Cursor;[u16;7],[u16;4],[Option<PalwBlockContextV2>;7],[u64;7],Option<PalwBlockContextV2>,Hash64,[Hash64;2]);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::palw_t12_shipped_params,
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwStateDeltaV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2},
    };
    #[test]
    fn conditional_cursor_replays_claim_consumption_and_reinstates_owner_on_disconnect() {
        let h = Hash64::from_u64_word;
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("expected PALW v2") };
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let extras = PalwTransitionExtrasV1::default();
        let id = h(3);
        let p = PalwBlockContextV2 { block: h(10), blue_score: 25, daa_score: 5, subsidy: 0 };
        let q = PalwBlockContextV2 { block: h(11), blue_score: 31, daa_score: 5, subsidy: 0 };
        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        store_new(&mut builder, id).unwrap();
        let mut row = required::<Cursor>(route(&builder).unwrap(), &key(STATE, id)).unwrap();
        assert!(claims::conditional_claim_available(route(&builder).unwrap(), id, 7).unwrap());
        assert!(!claims::conditional_claim_available(route(&builder).unwrap(), id, 8).unwrap());
        claims::record_pair(&mut row, h(12), p.block, false).unwrap();
        put(&mut builder, id, &row).unwrap();
        let original = PalwStateDeltaV2 { point: p, entries: builder.entries };
        let accepted = apply_delta_v2(&parent, &original, &bundle.state).unwrap();
        assert!(!claims::conditional_claim_available(accepted.kernel_route().unwrap(), id, 7).unwrap());
        assert!(claims::conditional_claim_available(accepted.kernel_route().unwrap(), id, 8).unwrap());
        let mut builder = TransitionBuilder::new(&accepted, &bundle.state, false, false, false, false, &extras);
        let mut row = get(route(&builder).unwrap(), id).unwrap().unwrap();
        claims::record_pair(&mut row, h(12), q.block, true).unwrap();
        put(&mut builder, id, &row).unwrap();
        let approval = PalwStateDeltaV2 { point: q, entries: builder.entries };
        let accepted_pair = apply_delta_v2(&accepted, &approval, &bundle.state).unwrap();
        let accepted_route = accepted_pair.kernel_route().unwrap();
        // This unit fixture owns only the reversible cursor, not a complete
        // signed plan and its authoritative Original/G14 source records.
        // Native route restoration must continue rejecting that incomplete
        // owner graph; round-trip the cursor row whose replay is tested here.
        let incomplete = borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(accepted_route).unwrap())
            .err()
            .expect("an orphan conditional cursor is not a restorable native route");
        assert_eq!(incomplete.kind(), io::ErrorKind::InvalidData);
        assert!(incomplete.to_string().contains("selected GC2 original or progress row missing"));
        let cursor_bytes = accepted_route.aux.get(&(TABLE, key(STATE, id))).unwrap();
        let restored: Cursor = borsh::from_slice(cursor_bytes).unwrap();
        assert_eq!(borsh::to_vec(&restored).unwrap(), *cursor_bytes);
        let mut reopened = accepted_route.clone();
        reopened.aux.insert((TABLE, key(STATE, id)), borsh::to_vec(&restored).unwrap());
        assert_eq!(&reopened, accepted_route);
        assert_eq!(claims::completed_claim(&reopened, id).unwrap(), Some(h(12)));
        assert!(!claims::conditional_claim_available(&reopened, id, 8).unwrap());
        let reverted = revert_delta_v2(&accepted_pair, &approval, &bundle.state).unwrap();
        assert_eq!(reverted.kernel_route, accepted.kernel_route);
        assert!(claims::conditional_claim_available(reverted.kernel_route().unwrap(), id, 8).unwrap());
        let replayed = apply_delta_v2(&reverted, &approval, &bundle.state).unwrap();
        assert_eq!(replayed.kernel_route, accepted_pair.kernel_route);
        assert_eq!(revert_delta_v2(&reverted, &original, &bundle.state).unwrap().kernel_route, parent.kernel_route);
    }

    #[test]
    fn terminal_slot_stays_identifiable_and_reorg_restores_preterminal_claim() {
        let h = Hash64::from_u64_word;
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("expected PALW v2") };
        let extras = PalwTransitionExtrasV1::default();
        let mut parent = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let (id, slot) = (h(30), h(31));
        route.aux.insert((TABLE, key(plan2::SLOT_USE_V2, slot)), borsh::to_vec(&id).unwrap());
        parent.kernel_route = Some(route);
        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        let terminal = Terminal { slot, claim: h(40), blocks: [h(41), Hash64::default()], deadline: 90, until: 110, budget: h(32) };
        builder.write_kernel_row_encoded_v1(TABLE, &key(TERMINAL, id), Some(&terminal)).unwrap();
        let p = PalwBlockContextV2 { block: h(42), blue_score: 250, daa_score: 111, subsidy: 0 };
        let delta = PalwStateDeltaV2 { point: p, entries: builder.entries };
        let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        assert_eq!(child.gc2_conditional_original_id(slot).unwrap(), Some(id));
        assert_eq!(child.gc2_selected_service_status(id).unwrap(), Some(false));
        assert!(!child.gc2_original_marker_permits(slot, 200, 251, 112).unwrap());
        assert!(child.gc2_original_marker_permits(h(99), 200, 251, 112).unwrap());
        assert_eq!(
            super::super::conditional_claim_sources(child.kernel_route().unwrap(), id).unwrap(),
            Some((Some(h(40)), [Some(h(41)), None]))
        );
        assert!(!claims::conditional_claim_available(child.kernel_route().unwrap(), id, 8).unwrap());
        let back = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
        assert_eq!(back.kernel_route, parent.kernel_route);
    }

    #[test]
    fn staged_clock_needs_actual_close_and_distinct_successor_transition() {
        let mut row = Cursor::default();
        let point = PalwBlockContextV2 { block: Hash64::from_u64_word(1), blue_score: 99, daa_score: 20, subsidy: 0 };
        assert!(!row.open(1, 1000, 1));
        row.closed[0] = Some(point);
        row.ticks[0] = 7;
        assert!(!row.open(1, 7, 0));
        assert!(row.open(1, 8, 0));
        assert!(!row.open(1, 8, 2));
        assert!(row.open(1, 9, 2));
        row.expired = Some(point);
        assert!(!row.open(1, 1000, 2));
    }
}
