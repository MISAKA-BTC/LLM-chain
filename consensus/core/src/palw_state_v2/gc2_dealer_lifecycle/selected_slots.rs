//! Selected-parent edges for PLAN4. The clock advances once per selected
//! transition while a contract has future service. All writes use the same
//! reversible delta as the accepted plan, stage source and ordinary fee debit.
use super::{invalid, key, plan2};
use crate::{
    Hash64,
    palw_gc2::selected_calendar::{SelectedAllocation, SelectedUnit},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_state_v2::{
        PalwBlockContextV2, PalwStateV2Error, TransitionBuilder,
        gc2_dealer_publication::{self, VerifiedGc2DealerStageV1},
        qf1_terminal_court::TABLE,
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io::{self, Read};

mod physical;
pub use physical::{ClaimQuotaProof, Gc2IdleOpportunity};
mod claims;
mod events;
pub(in crate::palw_state_v2) use claims::{completed_claim, conditional_claim_available, record as record_claim};
pub(in crate::palw_state_v2) use events::{
    conditional_active, conditional_claim_within_phase, event_service_status, event_state, finish_conditional, observe_payment,
};
pub(super) const CLAIM_RETENTION: u64 = events::RETENTION;
pub(in crate::palw_state_v2) const PREFIX: &[u8] = b"gc2/selected-slots/v4/";
pub(in crate::palw_state_v2) fn conditional_claim_sources(
    r: &PalwKernelRouteStateV1,
    id: Hash64,
) -> io::Result<Option<(Option<Hash64>, [Option<Hash64>; 2])>> {
    let nonzero = |h: Hash64| (h != Hash64::default()).then_some(h);
    Ok(if let Some(c) = events::get(r, id)? {
        Some((nonzero(c.claim), c.blocks.map(nonzero)))
    } else {
        events::terminal(r, id)?.map(|t| (nonzero(t.claim), t.blocks.map(nonzero)))
    })
}
const CLOCK: &[u8] = b"gc2/selected-slot-clock/v4";
const DUE: &[u8] = b"gc2/selected-slot-due/v4/";
const PROGRESS: &[u8] = b"gc2/selected-slot-progress/v4/";
const USE: &[u8] = b"gc2/selected-slot-use/v4/";
const CAP: usize = 128;
const ACTIVE: u8 = 0;
const UNSUCCESSFUL: u8 = 1;
const SOURCES_COMPLETE: u8 = 2;
const fn bytes(prefix: &[u8], suffix: usize, value: usize) -> usize {
    9 + prefix.len() + suffix + value
}
pub(in crate::palw_state_v2) const RETAINED_BYTES: u64 = (bytes(PREFIX, 64, 5 * 64 + 14 + CAP * 8 + 8)
    + bytes(PROGRESS, 64, 8 + 2 + 14 + 1)
    + bytes(DUE, 8, 64)
    + bytes(CLOCK, 0, 8)
    + CAP * bytes(USE, 66, 64)) as u64;

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_state_v2) struct SelectedBooking {
    reservation: Hash64,
    origin: Hash64,
    terms: Hash64,
    commitment: Hash64,
    base_fee_budget: Hash64,
    counts: [u16; 7],
    edges: [u64; CAP],
    accepted_edge: u64,
}

impl SelectedBooking {
    pub(in crate::palw_state_v2) fn new(
        allocation: &SelectedAllocation,
        reservation: Hash64,
        commitment: Hash64,
        counts: [u16; 7],
        accepted_edge: u64,
        base_fee_budget: Hash64,
    ) -> io::Result<Self> {
        let mut row = Self {
            reservation,
            origin: allocation.origin,
            terms: allocation.terms,
            commitment,
            base_fee_budget,
            counts,
            accepted_edge,
            edges: [0; CAP],
        };
        if allocation.units.len() > CAP || !plan2::uses_selected_funding(allocation.version) {
            return Err(invalid("invalid selected GC2 allocation version or extent"));
        }
        for (dest, unit) in row.edges.iter_mut().zip(&allocation.units) {
            *dest = unit.edge;
        }
        if row.allocation()? != *allocation {
            return Err(invalid("selected GC2 allocation changes a stage or unit"));
        }
        Ok(row)
    }
    pub(in crate::palw_state_v2) fn commitment(&self) -> Hash64 {
        self.commitment
    }
    fn count(&self) -> usize {
        self.counts.iter().map(|n| usize::from(*n)).sum()
    }
    fn stage(&self, index: usize) -> Option<usize> {
        let mut end = 0;
        self.counts.iter().position(|n| {
            end += usize::from(*n);
            index < end
        })
    }
    fn conditional(&self) -> bool {
        self.edges[0] == 0
    }
    pub(super) fn allocation(&self) -> io::Result<SelectedAllocation> {
        if self.conditional() {
            let count = self.count();
            if [self.reservation, self.origin, self.terms, self.base_fee_budget].contains(&Hash64::default())
                || self.edges.iter().any(|&edge| edge != 0)
                || self.accepted_edge == 0
                || count > CAP
            {
                return Err(invalid("invalid conditional GC2 scope"));
            }
            let allocation = SelectedAllocation {
                version: plan2::EVENT_VERSION,
                origin: self.origin,
                terms: self.terms,
                units: Vec::new(),
                conditional: Some(crate::palw_gc2::selected_calendar::ConditionalQuota {
                    stage_units: self.counts,
                    original: 1,
                    g14: 1,
                }),
            };
            if allocation.commitment()? != self.commitment {
                return Err(invalid("conditional GC2 quota commitment differs"));
            }
            return Ok(allocation);
        }
        let n = self.count();
        if [self.reservation, self.origin, self.terms, self.commitment, self.base_fee_budget].contains(&Hash64::default())
            || self.counts.contains(&0)
            || n > CAP
            || self.accepted_edge == 0
            || self.edges[0] <= self.accepted_edge
            || self.edges[..n].windows(2).any(|p| p[1] <= p[0])
            || self.edges[n..].iter().any(|e| *e != 0)
        {
            return Err(invalid("invalid retained selected GC2 slot coordinates"));
        }
        let mut units = Vec::with_capacity(n);
        for (stage, &count) in self.counts.iter().enumerate() {
            for unit in 0..count {
                units.push(SelectedUnit { stage: stage as u8, unit, edge: self.edges[units.len()] });
            }
        }
        let allocation = SelectedAllocation { version: 4, origin: self.origin, terms: self.terms, units, conditional: None };
        if allocation.commitment()? != self.commitment {
            return Err(invalid("selected GC2 slot commitment differs"));
        }
        Ok(allocation)
    }
}

#[derive(Clone, Copy, Debug, BorshSerialize, BorshDeserialize)]
struct Progress {
    accepted_tick: u64,
    next: u16,
    used: [u16; 7],
    status: u8,
}
impl Progress {
    fn due_tick(&self, booking: &SelectedBooking) -> io::Result<u64> {
        let i = usize::from(self.next);
        if i >= booking.count() || i >= CAP {
            return Err(invalid("selected GC2 progress exceeds booked units"));
        }
        booking.edges[i]
            .checked_sub(booking.accepted_edge)
            .and_then(|d| self.accepted_tick.checked_add(d))
            .ok_or_else(|| invalid("selected GC2 reservation clock overflows"))
    }
}

fn due(n: u64) -> Vec<u8> {
    [DUE, &n.to_be_bytes()].concat()
}
fn used(id: Hash64, i: u16) -> Vec<u8> {
    [USE, id.as_byte_slice(), &i.to_be_bytes()].concat()
}
fn fetch<T: BorshDeserialize>(r: &PalwKernelRouteStateV1, k: &[u8]) -> io::Result<Option<T>> {
    r.aux.get(&(TABLE, k.to_vec())).map(|v| borsh::from_slice(v)).transpose()
}
fn fixed_hash(b: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(b.try_into().map_err(|_| invalid("invalid selected GC2 row key"))?))
}
fn required<T: BorshDeserialize>(r: &PalwKernelRouteStateV1, k: &[u8]) -> io::Result<T> {
    fetch(r, k)?.ok_or_else(|| invalid("selected GC2 original or progress row missing"))
}
fn rows<'a>(r: &'a PalwKernelRouteStateV1, prefix: &'static [u8]) -> impl Iterator<Item = (&'a Vec<u8>, &'a Vec<u8>)> {
    r.aux
        .range((TABLE, prefix.to_vec())..)
        .take_while(move |((t, k), _)| *t == TABLE && k.starts_with(prefix))
        .map(|((_, k), v)| (k, v))
}

pub(in crate::palw_state_v2) fn read(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<SelectedAllocation>> {
    let Some(row) = fetch::<SelectedBooking>(r, &key(PREFIX, id))? else { return Ok(None) };
    if row.reservation != id {
        return Err(invalid("selected GC2 booking belongs to another reservation"));
    }
    Ok(Some(row.allocation()?))
}
/// Normalize a previous contract against the parent's live reversible counter.
pub(in crate::palw_state_v2) fn remaining_at_parent(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<Vec<(u8, u64)>>> {
    let Some(row) = fetch::<SelectedBooking>(r, &key(PREFIX, id))? else { return Ok(None) };
    if row.conditional() {
        return Ok(Some(Vec::new()));
    }
    let progress: Progress = required(r, &key(PROGRESS, id))?;
    if progress.status != ACTIVE {
        return Ok(Some(Vec::new()));
    }
    let clock: u64 = required(r, CLOCK)?;
    let allocation = row.allocation()?;
    let units = allocation.units.get(usize::from(progress.next)..).ok_or_else(|| invalid("invalid GC2 remaining position cursor"))?;
    let mut remaining = Vec::with_capacity(units.len());
    for unit in units {
        let distance = unit
            .edge
            .checked_sub(row.accepted_edge)
            .and_then(|edge| progress.accepted_tick.checked_add(edge))
            .and_then(|tick| tick.checked_sub(clock))
            .filter(|d| *d > 0)
            .ok_or_else(|| invalid("GC2 remaining selected position is outside its original branch"))?;
        remaining.push((unit.stage, distance));
    }
    Ok(Some(remaining))
}

fn transition_error(error: io::Error) -> PalwStateV2Error {
    if error.kind() == io::ErrorKind::WouldBlock {
        PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<SelectedBooking>(
            "GC2 selected state",
            &error.to_string(),
        ))
    } else {
        stale()
    }
}
fn stale() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("selected GC2 reservation index or slot changed")
}
fn route<'a>(b: &'a TransitionBuilder<'_>) -> Result<&'a PalwKernelRouteStateV1, PalwStateV2Error> {
    b.state.kernel_route.as_ref().ok_or_else(stale)
}
pub(in crate::palw_state_v2) fn fold(b: &mut TransitionBuilder<'_>, row: &SelectedBooking) -> Result<(), PalwStateV2Error> {
    let r = route(b)?;
    let id = row.reservation;
    if r.aux.contains_key(&(TABLE, key(PREFIX, id))) || r.aux.contains_key(&(TABLE, key(PROGRESS, id))) {
        return Err(stale());
    }
    row.allocation().map_err(|_| stale())?;
    if row.conditional() {
        events::store_new(b, id)?;
        return b.write_kernel_row_encoded_v1(TABLE, &key(PREFIX, id), Some(row));
    }
    let current: Option<u64> = fetch(r, CLOCK).map_err(|_| stale())?;
    let accepted_tick = current.unwrap_or(0).checked_add(1).ok_or_else(stale)?;
    let progress = Progress { accepted_tick, next: 0, used: [0; 7], status: ACTIVE };
    let next = due(progress.due_tick(row).map_err(|_| stale())?);
    if r.aux.contains_key(&(TABLE, next.clone())) {
        return Err(stale());
    }
    if current.is_none() {
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&0_u64))?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(PREFIX, id), Some(row))?;
    b.write_kernel_row_encoded_v1(TABLE, &key(PROGRESS, id), Some(&progress))?;
    b.write_kernel_row_encoded_v1(TABLE, &next, Some(&id))
}

/// Parent-state source check used both before wallet signatures and when the
/// native owner authenticates the actual proposed block.
pub(in crate::palw_state_v2) fn permits_next(r: &PalwKernelRouteStateV1, id: Hash64, stage: usize) -> io::Result<bool> {
    let booking: SelectedBooking = required(r, &key(PREFIX, id))?;
    if booking.conditional() {
        return events::stage_available(r, id, stage);
    }
    let progress: Progress = required(r, &key(PROGRESS, id))?;
    if progress.status != ACTIVE {
        return Ok(false);
    }
    let tick: u64 = required(r, CLOCK)?;
    let next = tick.checked_add(1).ok_or_else(|| invalid("selected GC2 clock overflows"))?;
    Ok(progress.due_tick(&booking)? == next
        && booking.stage(usize::from(progress.next)) == Some(stage)
        && fetch::<Hash64>(r, &due(next))? == Some(id))
}

/// VSS may legitimately leave optional complaint, reveal and response slots
/// empty. Preparation, Close and Consent are three different stage-4 actions.
/// Each requires the preceding native payment. A release and a certificate
/// each need their own source. Merely sourcing a marker never settles it.
fn minimum_sources(stage: usize) -> u16 {
    // Four seats, f = 1. Native qualification requires at least three dealers
    // with three distinct Ready signers each. Per-dealer identity and ordinary
    // acceptance are checked by the normal VSS qualification owner.
    match stage {
        3 => 9,
        4 => 3,
        5 | 6 => 1,
        _ => 0,
    }
}

pub(in crate::palw_state_v2) fn finish_block(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proposal: Option<&VerifiedGc2DealerStageV1>,
) -> Result<(), PalwStateV2Error> {
    let Some(r) = b.state.kernel_route.as_ref() else { return Ok(()) };
    let Some(previous) = fetch::<u64>(r, CLOCK).map_err(|_| stale())? else { return Ok(()) };
    let tick = previous.checked_add(1).ok_or_else(stale)?;
    let Some(id) = fetch::<Hash64>(r, &due(tick)).map_err(|_| stale())? else {
        return b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&tick));
    };
    let row: SelectedBooking = required(r, &key(PREFIX, id)).map_err(|_| stale())?;
    let mut progress: Progress = required(r, &key(PROGRESS, id)).map_err(|_| stale())?;
    if progress.status != ACTIVE || progress.due_tick(&row).map_err(|_| stale())? != tick {
        return Err(stale());
    }
    let stage = row.stage(usize::from(progress.next)).ok_or_else(stale)?;
    if let Some(event) = proposal.filter(|event| event.reservation() == id) {
        if event.point() != *point || event.stage() != stage || r.aux.contains_key(&(TABLE, used(id, progress.next))) {
            return Err(stale());
        }
        progress.used[stage] = progress.used[stage].checked_add(1).ok_or_else(stale)?;
        b.write_kernel_row_encoded_v1(TABLE, &used(id, progress.next), Some(&point.block))?;
    }
    progress.next = progress.next.checked_add(1).ok_or_else(stale)?;
    let end: usize = row.counts[..=stage].iter().map(|n| usize::from(*n)).sum();
    let remaining = end.checked_sub(usize::from(progress.next)).ok_or_else(stale)?;
    b.write_kernel_row_encoded_v1::<Hash64>(TABLE, &due(tick), None)?;
    if usize::from(progress.used[stage]) + remaining < usize::from(minimum_sources(stage)) {
        progress.status = UNSUCCESSFUL;
    } else if usize::from(progress.next) == row.count() {
        progress.status = SOURCES_COMPLETE;
    } else {
        let next = due(progress.due_tick(&row).map_err(|_| stale())?);
        if route(b)?.aux.contains_key(&(TABLE, next.clone())) {
            return Err(stale());
        }
        b.write_kernel_row_encoded_v1(TABLE, &next, Some(&id))?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(PROGRESS, id), Some(&progress))?;
    if rows(route(b)?, DUE).next().is_none() {
        b.write_kernel_row_encoded_v1::<u64>(TABLE, CLOCK, None)
    } else {
        b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&tick))
    }
}

fn drop_clock_if_idle(b: &mut TransitionBuilder<'_>) -> Result<(), PalwStateV2Error> {
    if rows(route(b)?, DUE).next().is_none() {
        b.write_kernel_row_encoded_v1::<u64>(TABLE, CLOCK, None)?;
    }
    Ok(())
}
/// Called solely by the unactivated terminal after the original retention
/// deadline. An activated plan keeps its original economic and Court history.
pub(in crate::palw_state_v2) fn remove(b: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    let r = route(b)?;
    let booking: SelectedBooking = required(r, &key(PREFIX, id)).map_err(|_| stale())?;
    if booking.conditional() {
        events::remove(b, id)?;
        return b.write_kernel_row_encoded_v1::<SelectedBooking>(TABLE, &key(PREFIX, id), None);
    }
    let progress: Progress = required(r, &key(PROGRESS, id)).map_err(|_| stale())?;
    if progress.used != [0; 7] {
        return Err(stale());
    }
    if progress.status == ACTIVE {
        let next = due(progress.due_tick(&booking).map_err(|_| stale())?);
        if fetch::<Hash64>(r, &next).map_err(|_| stale())? != Some(id) {
            return Err(stale());
        }
        b.write_kernel_row_encoded_v1::<Hash64>(TABLE, &next, None)?;
    }
    b.write_kernel_row_encoded_v1::<Progress>(TABLE, &key(PROGRESS, id), None)?;
    b.write_kernel_row_encoded_v1::<SelectedBooking>(TABLE, &key(PREFIX, id), None)?;
    if fetch::<u64>(route(b)?, CLOCK).map_err(|_| stale())?.is_some() {
        drop_clock_if_idle(b)?;
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn validate_snapshot(r: &PalwKernelRouteStateV1) -> io::Result<()> {
    let clock = fetch::<u64>(r, CLOCK)?;
    let any_due = rows(r, DUE).next().is_some();
    if clock.is_some() != any_due {
        return Err(invalid("orphan selected GC2 branch clock"));
    }
    let mut future = Vec::new();
    let booking_count = rows(r, PREFIX).count();
    if booking_count > 0 {
        let profile =
            crate::palw_state_v2::gc2_protocol_profile::read(r)?.ok_or_else(|| invalid("selected GC2 calendar lacks profile"))?;
        if booking_count > profile.manifest.dealer.max_trials as usize {
            return Err(invalid("selected GC2 bookings exceed original trial cap"));
        }
    }
    let extent = booking_count.checked_mul(CAP).ok_or_else(|| invalid("selected GC2 snapshot count overflows"))?;
    let bytes = extent
        .checked_mul(std::mem::size_of::<u64>())
        .and_then(|v| u64::try_from(v).ok())
        .ok_or_else(|| invalid("selected GC2 snapshot extent overflows"))?;
    // Reserve and charge only when the imported snapshot actually has PLAN4 rows.
    let _lease = if bytes == 0 {
        None
    } else {
        crate::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?
    };
    future
        .try_reserve_exact(extent)
        .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "selected GC2 snapshot allocation unavailable"))?;
    for (k, raw) in rows(r, PREFIX) {
        let id = fixed_hash(&k[PREFIX.len()..])?;
        let row: SelectedBooking = borsh::from_slice(raw)?;
        let allocation = row.allocation()?;
        let pending = plan2::read_pending(r, id)?.ok_or_else(|| invalid("orphan selected GC2 booking"))?;
        if row.reservation != id
            || plan2::selected_fee_budget_at(allocation.version, row.base_fee_budget, row.origin, row.commitment)?
                != pending.payment_budget
            || row.counts != std::array::from_fn(|i| pending.policy.stage[i].units)
            || plan2::opening(r, &pending)?.is_none_or(|a| a.version != allocation.version)
        {
            return Err(invalid("selected GC2 booking differs from its original contract"));
        }
        if row.conditional() {
            events::validate(r, id, &row, &pending)?;
            continue;
        }
        let p: Progress = required(r, &key(PROGRESS, id))?;
        let booking = super::conditional::read(r, id)?.ok_or_else(|| invalid("selected GC2 stage terms missing"))?;
        let n = usize::from(p.next);
        if n > row.count() {
            return Err(invalid("selected GC2 progress exceeds original positions"));
        }
        let mut counts = [0u16; 7];
        let mut last_source: Option<PalwBlockContextV2> = None;
        let mut failed = false;
        for i in 0..n {
            let stage = row.stage(i).ok_or_else(|| invalid("unknown selected GC2 stage"))?;
            if let Some(block) = fetch::<Hash64>(r, &used(id, i as u16))? {
                let source = gc2_dealer_publication::check_calendar_source(r, id, stage, block)?;
                let stage_window = booking.stage(stage).ok_or_else(|| invalid("selected stage terms missing"))?;
                if !(stage_window.earliest..=stage_window.deadline).contains(&source.daa_score) {
                    return Err(invalid("selected GC2 source changes its original DAA bounds"));
                }
                if last_source.is_some_and(|prior| prior.blue_score >= source.blue_score || prior.daa_score > source.daa_score) {
                    return Err(invalid("selected GC2 consumed source blocks are duplicated or out of order"));
                }
                last_source = Some(source);
                counts[stage] += 1;
            }
            let end: usize = row.counts[..=stage].iter().map(|n| usize::from(*n)).sum();
            if usize::from(counts[stage]) + end - i - 1 < usize::from(minimum_sources(stage)) {
                if i + 1 != n {
                    return Err(invalid("selected GC2 calendar continued after exhausting its original service"));
                }
                failed = true;
            }
        }
        if p.used != counts {
            return Err(invalid("selected GC2 source counts disagree with consumption"));
        }
        let expected = if failed {
            UNSUCCESSFUL
        } else if n == row.count() {
            SOURCES_COMPLETE
        } else {
            ACTIVE
        };
        if p.status != expected {
            return Err(invalid("selected GC2 service terminal differs from remaining slots"));
        }
        if p.status == ACTIVE {
            let now = clock.ok_or_else(|| invalid("active selected GC2 row lost branch clock"))?;
            let next = p.due_tick(&row)?;
            if p.accepted_tick > now
                || next <= now
                || fetch::<Hash64>(r, &due(next))? != Some(id)
                || n > 0 && p.accepted_tick.checked_add(row.edges[n - 1] - row.accepted_edge).is_none_or(|v| v > now)
            {
                return Err(invalid("invalid selected GC2 live cursor"));
            }
            for &edge in &row.edges[n..row.count()] {
                future.push(
                    p.accepted_tick
                        .checked_add(edge - row.accepted_edge)
                        .ok_or_else(|| invalid("selected GC2 future tick overflows"))?,
                );
            }
        }
    }
    events::validate_index(r)?;
    future.sort_unstable();
    if future.windows(2).any(|w| w[0] == w[1]) {
        return Err(invalid("multiple GC2 reservations own the same selected block"));
    }
    for (k, raw) in rows(r, DUE) {
        let tick = u64::from_be_bytes(k[DUE.len()..].try_into().map_err(|_| invalid("invalid selected GC2 due key"))?);
        let id = fixed_hash(raw)?;
        let row: SelectedBooking = required(r, &key(PREFIX, id))?;
        let p: Progress = required(r, &key(PROGRESS, id))?;
        if p.status != ACTIVE || p.due_tick(&row)? != tick {
            return Err(invalid("orphan selected GC2 due obligation"));
        }
    }
    for (k, _) in rows(r, PROGRESS) {
        let id = fixed_hash(&k[PROGRESS.len()..])?;
        if !fetch::<SelectedBooking>(r, &key(PREFIX, id))?.is_some_and(|row| !row.conditional()) {
            return Err(invalid("orphan selected GC2 cursor"));
        }
    }
    for (k, _) in rows(r, USE) {
        let suffix = &k[USE.len()..];
        if suffix.len() != 66 {
            return Err(invalid("invalid selected GC2 consumption key"));
        }
        let id = fixed_hash(&suffix[..64])?;
        let index = u16::from_be_bytes(suffix[64..].try_into().expect("fixed slot index width"));
        if let Some(c) = events::get(r, id)? {
            let row: SelectedBooking = required(r, &key(PREFIX, id))?;
            if !c.contains_source(&row, usize::from(index)) {
                return Err(invalid("orphan conditional source index"));
            }
            continue;
        }
        let p: Progress = required(r, &key(PROGRESS, id))?;
        if index >= p.next {
            return Err(invalid("GC2 source indexed past selected progress"));
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn source_count(r: &PalwKernelRouteStateV1) -> usize {
    rows(r, USE).count()
}

pub(in crate::palw_state_v2) fn scan<R: Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if let Some(shape) = events::scan(key, frame) {
        return Some(shape);
    }
    if key == CLOCK {
        return Some(u64::scan_native_wire_v1(frame));
    }
    for (prefix, width) in [(PREFIX, 64), (PROGRESS, 64), (DUE, 8), (USE, 66)] {
        if let Some(suffix) = key.strip_prefix(prefix) {
            return Some(if suffix.len() != width {
                Err(invalid("invalid selected GC2 state row key"))
            } else if prefix == PREFIX {
                SelectedBooking::scan_native_wire_v1(frame)
            } else if prefix == PROGRESS {
                Progress::scan_native_wire_v1(frame)
            } else {
                Hash64::scan_native_wire_v1(frame)
            });
        }
    }
    None
}
crate::palw_native_resource_v1::native_struct!(SelectedBooking; reservation, origin, terms, commitment, base_fee_budget, counts, edges, accepted_edge);
crate::palw_native_resource_v1::wire::wire_struct!(SelectedBooking; Hash64,Hash64,Hash64,Hash64,Hash64,[u16;7],[u64;128],u64);
crate::palw_native_resource_v1::native_struct!(Progress; accepted_tick,next,used,status);
crate::palw_native_resource_v1::wire::wire_struct!(Progress; u64,u16,[u16;7],u8);
