//! Rebind live FastFinal600 material to the selected history at startup/import.
//! Core checks signed scopes, retained packet signatures, admission fences and
//! phase bounds. Here we also have the actual branch and the original bodies.
use super::VirtualStateProcessor;
use crate::{
    consensus::reader_store_io_error,
    model::stores::headers::HeaderStoreReader,
    pipeline::virtual_processor::processor::gc2_history_checked_v1::{CarrierFloorV1, check_history_header_v1},
};
use kaspa_consensus_core::{
    BlockHash,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_requests_v1},
    palw_state_v2::{PalwChainStateV2, fast_jobs::execution, fast_vss::{PhaseCutV1, PreparationOutcomeV1}},
    palw_tb1::{fast_cycle_release, fast_cycle_vss},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use kaspa_database::prelude::StoreResultExt;
use std::{io::{self, ErrorKind}, sync::atomic::Ordering};

fn invalid(reason: &'static str) -> io::Error { io::Error::new(ErrorKind::InvalidData, reason) }
fn pending(reason: impl ToString) -> io::Error { io::Error::new(ErrorKind::WouldBlock, reason.to_string()) }

#[derive(Clone, Copy)]
pub(super) enum CutClock {
    // Exact non-monotonic observation, verified against its parent by
    // the caller. It can close a subsequent V2 check but not start one.
    Raw(u64),
    Schedule(u64),
    // First selected child whose monotonic schedule has reached this cut.
    // The immediate parent's timestamp contributes to the child only.
    Crossing(u64),
    // Exact market steps are checked against the CLOCK delta in supply::replay_clock.
    // They can lag SCHEDULE and must never reset its running timestamp maximum.
    Listing(u64),
}

type Event = (u64, BlockHash, Option<CutClock>, Option<NativeDemandLeaseV1>);

pub(super) struct History<'a> {
    vp: &'a VirtualStateProcessor,
    floor: CarrierFloorV1,
    events: Vec<Event>,
}

fn check_carrier(transactions: &[Transaction], message: &[u8], signatures: usize) -> io::Result<()> {
    // EXEC may have additional BFT disclosures in the same body.
    let exec = message.starts_with(execution::TAG);
    let mut controls = transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && (!exec || tx.payload.starts_with(execution::TAG)));
    let Some(tx) = controls.next() else { return Err(invalid("cycle control missing from retained body")); };
    if controls.next().is_some() || !tx.id_is_current() || !tx.payload.starts_with(message)
        || tx.payload.len() != message.len() + signatures * MLDSA87_SIGNATURE_LEN {
        return Err(invalid("retained cycle control differs from its accepted payload"));
    }
    Ok(())
}

impl<'a> History<'a> {
    pub(super) fn new(vp: &'a VirtualStateProcessor) -> io::Result<Self> {
        Ok(Self { vp, floor: vp.carrier_floor_v1()?, events: Vec::new() })
    }

    /// The same pinned lower bound used by court_event and the reverse walk.
    pub(super) fn court_history_floor_v3(&self) -> (BlockHash, u64, u64) {
        self.floor.point
    }

    // This is an endpoint for a payment rewind, never a carrier. Its
    // clock must be checked against the committed state at the boundary.
    pub(super) fn court_payment_floor_v3(&mut self, point: (BlockHash, u64, u64), clock: u64) -> io::Result<()> {
        if point != self.floor.point { return Err(invalid("Court payment endpoint differs from pinned history")); }
        self.court_floor_endpoint(Some(CutClock::Schedule(clock)))
    }

    pub(super) fn court_floor_endpoint(&mut self, clock: Option<CutClock>) -> io::Result<()> {
        let point = self.floor.point;
        let quota = reserve_native_requests_v1(4 * size_of::<Event>() as u64).map_err(|e| io::Error::new(ErrorKind::WouldBlock, e))?;
        self.events.try_reserve(1).map_err(|e| io::Error::new(ErrorKind::OutOfMemory, e))?;
        self.events.push((point.2, point.0, clock, quota));
        Ok(())
    }

    // The oldest event stops the walk before its incoming edge. If the
    // first payment is itself on that event, include its actual parent
    // as a stopping point. This adds neither an approval nor a clock.
    pub(super) fn court_debit_parent_v3(&mut self, block: BlockHash, blue: u64) -> io::Result<()> {
        if blue <= self.floor.point.2 || block == self.floor.point.0 {
            return Err(invalid("Court payment cannot cross its retained boundary"));
        }
        let parent = self.court_parent(block)?;
        if parent == self.floor.point.0 {
            return self.court_floor_endpoint(None);
        }
        let prior = self.remember(parent, None, None, None)?.ok_or_else(||
            super::super::palw_historical_state_v1::missing_history_v1("missing Court payment predecessor"))?;
        if prior >= blue { return Err(invalid("Court payment did not follow its predecessor")); }
        Ok(())
    }

    // Court supplies absolute schedule timestamps only for the monotonic
    // clock. Raw V1 observations need the immediate parent's timestamp.
    pub(super) fn court_event(
        &mut self, hash: BlockHash, daa: u64, clock: Option<CutClock>,
    ) -> io::Result<u64> {
        self.remember(hash, None, Some(daa), clock)?.ok_or_else(||
            super::super::palw_historical_state_v1::missing_history_v1("live Court event outside retained carrier history"))
    }

    pub(super) fn crossing(&mut self, hash: BlockHash, daa: u64, threshold: u64) -> io::Result<()> {
        self.remember(hash, None, Some(daa), Some(CutClock::Crossing(threshold)))?.ok_or_else(||
            super::super::palw_historical_state_v1::missing_history_v1("missing Court sweep position"))?;
        Ok(())
    }

    pub(super) fn court_parent(&mut self, hash: BlockHash) -> io::Result<BlockHash> {
        self.floor.parent(self.vp, hash)
    }

    /// Older source anchors may be below the pruning point. Require the
    /// carrier whenever retained, including any equal-DAA block above it.
    fn remember(
        &mut self, hash: BlockHash, blue: Option<u64>, daa: Option<u64>, clock: Option<CutClock>,
    ) -> io::Result<Option<u64>> {
        if self.vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
        let Some(header) = self.vp.headers_store.get_header(hash).optional().map_err(reader_store_io_error)? else {
            if self.floor.point.0 != self.vp.genesis.hash && blue.is_none_or(|n| n < self.floor.point.2)
                && daa.is_none_or(|n| n <= self.floor.point.1) {
                return Ok(None);
            }
            return Err(pending("retained cycle header unavailable"));
        };
        check_history_header_v1(&header, hash)?;
        if blue.is_some_and(|n| n != header.blue_score) || daa.is_some_and(|n| n != header.daa_score) {
            return Err(invalid("cycle receipt differs from carrier Blue or DAA"));
        }
        if header.blue_score < self.floor.point.2 || hash == self.floor.point.0 { return Ok(None); }
        if header.blue_score == self.floor.point.2 { return Err(invalid("cycle receipt conflicts with pruning point")); }
        let quota = reserve_native_requests_v1(4 * size_of::<Event>() as u64).map_err(|e| io::Error::new(ErrorKind::WouldBlock, e))?;
        self.events.try_reserve(1).map_err(|e| io::Error::new(ErrorKind::OutOfMemory, e))?;
        self.events.push((header.blue_score, hash, clock, quota));
        Ok(Some(header.blue_score))
    }

    fn carrier(&self, hash: BlockHash, message: &[u8], signatures: usize) -> io::Result<()> {
        let body = self.vp.restored_body_v1(hash)?;
        check_carrier(&body.transactions, message, signatures)
    }

    fn admission(
        &mut self, anchor: BlockHash, block: BlockHash, blue: Option<u64>, daa: u64, clock: u64, body: &[u8], signatures: usize,
    ) -> io::Result<()> {
        if let Some(at) = self.remember(block, blue, Some(daa), Some(CutClock::Schedule(clock)))? {
            if self.remember(anchor, None, None, None)?.is_some_and(|source| source >= at) {
                return Err(invalid("cycle consent source does not precede its carrier"));
            }
            self.carrier(block, body, signatures)?;
        }
        Ok(())
    }

    fn cut(&mut self, at: PhaseCutV1, parent: Option<BlockHash>, packet: Option<&[u8]>) -> io::Result<()> {
        self.timed_cut(at, parent, packet, CutClock::Schedule)
    }

    fn timed_cut(&mut self, at: PhaseCutV1, parent: Option<BlockHash>, packet: Option<&[u8]>, mode: fn(u64) -> CutClock) -> io::Result<()> {
        if self.remember(at.block, Some(at.blue_score), Some(at.daa_score), Some(mode(at.clock_ms)))?.is_some() {
            if let Some(expected) = parent && self.floor.parent(self.vp, at.block)? != expected {
                return Err(invalid("cycle freeze or certificate changed its security parent"));
            }
            if let Some(payload) = packet { self.carrier(at.block, payload, 0)?; }
        }
        Ok(())
    }

    // Walk the accepted suffix once. A Blue jump may skip numeric scores.
    // Each parent's timestamp contributes to the child's monotonic clock.
    pub(super) fn finish(self, block: BlockHash, clock: u64) -> io::Result<()> {
        self.finish_with_edges(block, clock, |_, _| Ok(()))
    }

    // Include the last visited block (without an incoming edge) before
    // checking the pinned generation, even for an empty schedule.
    pub(super) fn finish_with_edges(
        mut self, block: BlockHash, clock: u64,
        mut verify: impl FnMut(BlockHash, Option<BlockHash>) -> io::Result<()>,
    ) -> io::Result<()> {
        let vp = self.vp;
        let result = walk_with_boundary(self.events, block, clock, |block| {
            if vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
            let header = vp.headers_store.get_header(block).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, block)?;
            Ok((header.blue_score, header.timestamp))
        }, |block| self.floor.parent(vp, block), |block, prior| {
            if vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
            verify(block, prior)
        });
        self.floor.check(vp)?;
        result
    }
}

fn walk_with_boundary(
    events: Vec<Event>, block: BlockHash, clock: u64,
    read: impl FnMut(BlockHash) -> io::Result<(u64, u64)>,
    mut parent: impl FnMut(BlockHash) -> io::Result<BlockHash>,
    mut verify: impl FnMut(BlockHash, Option<BlockHash>) -> io::Result<()>,
) -> io::Result<()> {
    let mut last = block;
    walk(events, block, clock, read, |child| {
        let prior = parent(child)?;
        verify(child, Some(prior))?;
        last = prior;
        Ok(prior)
    })?;
    verify(last, None)
}

fn walk(
    mut events: Vec<Event>, mut block: BlockHash, mut clock: u64,
    mut read: impl FnMut(BlockHash) -> io::Result<(u64, u64)>,
    mut parent: impl FnMut(BlockHash) -> io::Result<BlockHash>,
) -> io::Result<()> {
    // We pop from the end. Establish the raw bound before checking
    // capped publications in that same block, regardless of input order.
    events.sort_unstable_by_key(|row| (row.0, matches!(row.2, Some(CutClock::Schedule(_)))));
    let mut maximum = 0;
    let mut child_blue = None;
    let mut listing = None;
    let mut schedule_at = None;
    // A clock jump can close several windows. The smallest threshold
    // suffices for *all* earlier clocks, while each cut must pass here.
    let mut crossing: Option<(u64, u64)> = None;
    while !events.is_empty() {
        let (score, timestamp) = read(block)?;
        if let Some(child) = child_blue {
            if score >= child { return Err(invalid("cycle history does not descend")); }
            if let Some((cut, due)) = crossing {
                if child == cut {
                    if timestamp != clock { return Err(invalid("Court sweep did not cross at its immediate parent")); }
                } else if timestamp >= due {
                    return Err(invalid("Court sweep skipped a quiet selected block"));
                }
            }
            maximum = maximum.max(timestamp);
        }
        while let Some((blue, expected, when, _)) = events.last() {
            if *blue < score { break; }
            if (*blue, *expected) != (score, block) {
                return Err(invalid("cycle acceptance is not on the restored selected branch"));
            }
            match *when {
                Some(CutClock::Schedule(earlier)) => {
                    if let Some((_, due)) = crossing.take() {
                        if earlier >= due { return Err(invalid("Court sweep follows an already expired prefix")); }
                    }
                    schedule_at = Some(score);
                    check_clock(earlier, maximum, clock)?;
                    clock = earlier;
                    maximum = 0;
                }
                Some(CutClock::Raw(earlier)) => {
                    if let Some((_, due)) = crossing.take() {
                        if earlier >= due { return Err(invalid("Court sweep follows an expired raw clock")); }
                    }
                }
                Some(CutClock::Crossing(due)) => {
                    if schedule_at != Some(score) || clock < due {
                        return Err(invalid("Court sweep lacks its reached schedule bound"));
                    }
                    crossing = Some((score, crossing.map_or(due, |(_, old)| old.min(due))));
                }
                Some(CutClock::Listing(at)) => {
                    if at > clock || listing.is_some_and(|(b, later)| at > later || (b == block && at != later)) {
                        return Err(invalid("listing publication clock differs from selected order"));
                    }
                    listing = Some((block, at));
                }
                None => {}
            }
            events.pop();
        }
        if !events.is_empty() {
            child_blue = Some(score);
            block = parent(block)?;
        }
    }
    if crossing.is_some() {
        return Err(super::super::palw_historical_state_v1::missing_history_v1("Court sweep lacks an earlier selected clock"));
    }
    Ok(())
}

fn check_clock(earlier: u64, intervening_max: u64, later: u64) -> io::Result<()> {
    if earlier.max(intervening_max) != later { return Err(invalid("cycle clock differs from selected prefix")); }
    Ok(())
}

impl VirtualStateProcessor {
    pub(super) fn check_selected_rounds_v1(&self, state: &PalwChainStateV2) -> io::Result<()> {
        let leases = state.fast_cycle_leases()?;
        let jobs = state.fast_cycle_pending_jobs()?;
        let mut cycles = state.fast_vss_active()?;
        cycles.extend(state.fast_listing_active()?);
        if leases.is_empty() && jobs.is_empty() && cycles.is_empty() { return Ok(()); }
        let tip = state.last_point().ok_or_else(|| invalid("missing cycle checkpoint"))?;
        let params = &self.native_redemption_params_v33;
        let profile = params.palw_fast_final600_at(tip.daa_score).ok_or_else(|| invalid("missing restored cycle profile"))?;
        let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("missing selected cycle clock"))?;
        let now = profile.origin_ms.checked_add(elapsed).ok_or_else(|| invalid("cycle clock overflow"))?;
        let mut history = History::new(self)?;
        // The original acceptance fence was checked by check_cycle_intake_history.
        // No new intake, current-duty or unexpired-work requirement is imposed.
        for duty in leases {
            history.admission(duty.lease.source_anchor, duty.accepted_block, None, duty.accepted_daa,
                duty.accepted_clock_ms, &duty.lease.message(), 8)?;
        }
        for job in jobs {
            history.admission(job.offer.source_anchor, job.accepted.block, Some(job.accepted.blue_score), job.accepted.daa_score,
                job.accepted_clock_ms, &job.offer.message()?, 3)?;
        }
        for cycle in cycles {
            history.cut(cycle.initialized, None, None)?;
            for cut in cycle.cuts.into_iter().flatten() { history.cut(cut, None, None)?; }
            if let Some(outcome) = cycle.outcome {
                history.cut(match outcome {
                    PreparationOutcomeV1::Ready(row) => row.accepted,
                    PreparationOutcomeV1::Failed(at) => at,
                }, None, None)?;
            }
            // Independent preparations can legitimately have no Job yet.
            if cycle.plan.is_execution() {
                if let Some(queue) = state.fast_cycle_queue(cycle.plan.lease, cycle.plan.cycle_sequence)? {
                    history.cut(PhaseCutV1 {
                        block: queue.accepted_block, blue_score: queue.accepted_blue, daa_score: queue.accepted_daa,
                        clock_ms: queue.accepted_clock_ms,
                    }, Some(queue.source_anchor), None)?;
                }
                if let Some(close) = state.fast_exec_close_for_cycle(cycle.id())? {
                    history.cut(PhaseCutV1 {
                        block: close.accepted.block, blue_score: close.accepted.blue_score, daa_score: close.accepted.daa_score,
                        clock_ms: close.clock_ms,
                    }, Some(close.close.parent), Some(&close.close.encode()?))?;
                }
            }
            for reference in cycle.round_refs(state)? {
                let id = reference.id();
                for ready in [false, true] {
                    let bytes = if ready { fast_cycle_vss::MAX_READY_RECORDS * fast_cycle_vss::READY_PACKET_BYTES }
                        else { fast_cycle_vss::MAX_PUBLIC_RECORDS * fast_cycle_vss::MAX_PUBLIC_PACKET_BYTES };
                    let _memory = reserve_native_requests_v1(2 * bytes as u64).map_err(|e| io::Error::new(ErrorKind::WouldBlock, e))?;
                    for packet in state.fast_vss_packets(id, ready)? {
                        history.cut(packet.accepted, None, Some(&packet.payload))?;
                    }
                }
                let mode: fn(u64) -> CutClock = if cycle.plan.listing_pair().is_some() {
                    CutClock::Listing
                } else {
                    CutClock::Schedule
                };
                let mut publish = |at, parent, body: Option<&[u8]>| history.timed_cut(at, parent, body, mode);
                if let Some(row) = state.fast_vss_freeze(id)? {
                    publish(row.close, Some(row.selected_parent), None)?;
                }
                if let Some(row) = state.fast_vss_short_freeze(id)? {
                    publish(row.accepted, None, Some(&row.payload))?;
                }
                for row in state.fast_vss_releases(id)? {
                    publish(row.accepted, None, Some(&row.payload))?;
                }
                if let Some(row) = state.fast_vss_certificate(id)? {
                    let result = fast_cycle_release::ReconstructedCycleSeedV1 { release_root: row.release_root, seed: row.seed };
                    publish(row.accepted, Some(row.parent),
                        Some(&fast_cycle_release::certificate_payload(id, row.close, row.freeze, result)))?;
                }
            }
        }
        history.finish(tip.block, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn court_payment_walk_visits_the_original_boundary_once_without_inventing_a_child() {
        let h = BlockHash::from_u64_word;
        let mut visited = Vec::new();
        for has_history in [false, true] {
            visited.clear();
            let events = if has_history { vec![(2, h(2), None, None)] } else { vec![] };
            walk_with_boundary(events, h(4), 100, |b| {
                Ok((if b == h(4) { 4 } else if b == h(3) { 3 } else { 2 }, 100))
            }, |b| {
                assert_ne!(b, h(2));
                Ok(if b == h(4) { h(3) } else { h(2) })
            }, |b, parent| {
                visited.push((b, parent));
                Ok(())
            }).unwrap();
            if has_history {
                assert_eq!(visited, [(h(4), Some(h(3))), (h(3), Some(h(2))), (h(2), None)]);
            } else {
                assert_eq!(visited, [(h(4), None)]);
            }
        }
    }

    #[test]
    fn round_restore_checks_original_consent_version_and_complete_packet() {
        use kaspa_consensus_core::palw_fast_final600::cycle::{CycleLeaseV1, LEASE_TAG};
        let control = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let mut signed = LEASE_TAG.to_vec();
        signed.extend(CycleLeaseV1::INDEPENDENT.to_le_bytes());
        signed.resize(CycleLeaseV1::SIGNED_BYTES, 1);
        let mut payload = signed.clone();
        payload.resize(CycleLeaseV1::PAYLOAD_BYTES, 2);
        let tx = control(payload.clone());
        check_carrier(std::slice::from_ref(&tx), &signed, 8).unwrap();
        signed[8..10].copy_from_slice(&CycleLeaseV1::RESIDENT.to_le_bytes());
        assert!(check_carrier(std::slice::from_ref(&tx), &signed, 8).is_err());
        check_carrier(std::slice::from_ref(&tx), &payload, 0).unwrap();
        assert!(check_carrier(&[tx.clone(), tx], &payload, 0).is_err());
        let exec = control(execution::TAG.to_vec());
        check_carrier(&[exec, control(vec![1])], execution::TAG, 0).unwrap();
    }

    #[test]
    fn round_restore_binds_stalled_and_jumping_clocks_to_the_same_prefix() {
        check_clock(120, 90, 120).unwrap();
        check_clock(120, 170, 170).unwrap();
        check_clock(120, 0, 120).unwrap();
        for (before, maximum, after) in [(120, 90, 119), (120, 170, 121), (120, 170, 171), (120, 0, 121)] {
            assert_eq!(check_clock(before, maximum, after).unwrap_err().kind(), ErrorKind::InvalidData);
        }
    }

    #[test]
    fn court_crossing_cannot_skip_a_quiet_block_or_relabel_a_clock_plateau() {
        use CutClock::{Crossing, Schedule};
        let h = BlockHash::from_u64_word;
        let run = |first, second, oldest, middle, parent| {
            let events = vec![(1, h(1), Some(Schedule(oldest)), None), (4, h(4), Some(Crossing(first)), None),
                (4, h(4), Some(Schedule(120)), None), (4, h(4), Some(Crossing(second)), None)];
            walk(events, h(4), 120, |at| {
                Ok(if at == h(4) { (4, 200) } else if at == h(3) { (3, parent) }
                    else if at == h(2) { (2, middle) } else { (1, 80) })
            }, |at| Ok(if at == h(4) { h(3) } else if at == h(3) { h(2) } else { h(1) }))
        };
        run(101, 120, 85, 100, 120).unwrap();
        run(120, 101, 85, 100, 120).unwrap();
        for r in [run(100, 120, 85, 100, 120), run(120, 100, 85, 100, 120),
            run(90, 120, 90, 80, 120), run(120, 120, 85, 120, 120),
            run(101, 120, 85, 120, 115), run(101, 121, 85, 100, 120)] {
            assert_eq!(r.unwrap_err().kind(), ErrorKind::InvalidData);
        }
    }

    #[test]
    fn first_monotonic_sweep_can_use_a_checked_raw_anchor_but_not_an_unknown_clock() {
        use CutClock::{Crossing, Raw, Schedule};
        let h = BlockHash::from_u64_word;
        let run = |anchor| {
            let events = vec![(1, h(1), anchor, None), (2, h(2), Some(Schedule(60)), None),
                (2, h(2), Some(Crossing(55)), None)];
            walk(events, h(2), 60, |at| Ok(if at == h(2) { (2, 80) } else { (1, 60) }), |_| Ok(h(1)))
        };
        run(Some(Raw(54))).unwrap();
        assert_eq!(run(Some(Raw(55))).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(run(None).unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn released_unpublished_failure_rewinds_the_original_edge_without_opening_the_floor() {
        let h = BlockHash::from_u64_word;
        let replay = |include_parent: bool, available: bool| {
            // A jumped deadline can record Original, miss and lock at
            // once. All three point at 7, so none is its predecessor.
            let mut events = Vec::new();
            for _ in 0..3 {
                events.push((7, h(7), Some(CutClock::Schedule(100)), None));
            }
            if include_parent { events.push((3, h(3), None, None)); }
            let mut edges = Vec::new();
            walk(events, h(8), 100, |id| {
                Ok(if id == h(8) { (8, 120) } else if id == h(7) { (7, 100) } else { (3, 100) })
            }, |child| {
                assert_ne!(child, h(3));
                if child == h(7) && !available { return Err(pending("missing Original delta")); }
                edges.push(child);
                Ok(if child == h(8) { h(7) } else { h(3) })
            })?;
            Ok::<_, io::Error>(edges)
        };
        assert_eq!(replay(false, true).unwrap(), [h(8)]);
        assert_eq!(replay(true, false).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(replay(true, true).unwrap(), [h(8), h(7)]);
    }

    #[test]
    fn released_supplier_first_on_approval_rewinds_to_its_parent_without_crossing_the_floor() {
        let h = BlockHash::from_u64_word;
        let run = |floor_event: bool, available: bool| {
            // The approval and deposit are both in block 5. The first
            // lock and a later coinbase follow, with gaps in Blue scores.
            let mut events = vec![
                (5, h(5), Some(CutClock::Schedule(50)), None),
                (5, h(5), Some(CutClock::Schedule(50)), None),
                (9, h(9), Some(CutClock::Schedule(80)), None),
                (9, h(9), Some(CutClock::Crossing(75)), None),
            ];
            if floor_event { events.push((2, h(2), None, None)); }
            let mut debits = Vec::new();
            walk(events, h(10), 80, |b| {
                Ok(if b == h(10) { (10, 95) } else if b == h(9) { (9, 80) }
                    else if b == h(5) { (5, 80) } else { (2, 40) })
            }, |child| {
                assert_ne!(child, h(2));
                if child == h(5) && !available { return Err(pending("missing retained deposit")); }
                debits.push(child);
                Ok(if child == h(10) { h(9) } else if child == h(9) { h(5) } else { h(2) })
            })?;
            Ok::<_, io::Error>(debits)
        };
        assert_eq!(run(false, true).unwrap(), [h(10), h(9)]);
        assert_eq!(run(true, false).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(run(true, true).unwrap(), [h(10), h(9), h(5)]);
    }

    #[test]
    fn retained_court_preserves_pending_parent_and_rechecks_same_block_cuts() {
        let h = BlockHash::from_u64_word;
        let run = |first, available| {
            let events = vec![(2, h(2), Some(CutClock::Schedule(50)), None),
                (2, h(2), Some(CutClock::Schedule(first)), None), (1, h(1), None, None)];
            walk(events, h(2), 50, |b| Ok(if b == h(2) { (2, 100) } else { (1, 50) }),
                |_| if available { Ok(h(1)) } else { Err(pending("missing EXEC")) })
        };
        assert_eq!(run(50, false).unwrap_err().kind(), ErrorKind::WouldBlock);
        run(50, true).unwrap();
        assert_eq!(run(49, true).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn listing_cuts_keep_their_own_clock_and_selected_carrier() {
        use CutClock::{Listing, Schedule};
        let h = BlockHash::from_u64_word;
        let run = |block, first, second, raw| {
            let events = vec![
                (1, h(1), Some(Schedule(raw)), None),
                (2, block, Some(Listing(first)), None),
                (3, h(3), Some(Listing(second)), None),
            ];
            walk(events, h(3), 200, |at| {
                Ok(if at == h(3) { (3, 230) } else if at == h(2) { (2, 200) } else { (1, 100) })
            }, |at| Ok(if at == h(3) { h(2) } else { h(1) }))
        };
        run(h(2), 90, 110, 100).unwrap();
        assert!(run(h(9), 90, 110, 100).is_err());
        assert!(run(h(2), 111, 110, 100).is_err());
        assert!(run(h(2), 90, 201, 100).is_err());
        assert!(run(h(2), 90, 110, 201).is_err());
    }

    #[test]
    fn listing_publication_cannot_exceed_its_same_block_schedule() {
        use CutClock::{Listing, Schedule};
        let h = BlockHash::from_u64_word;
        for pair in [[Schedule(100), Listing(101)], [Listing(101), Schedule(100)], [Listing(99), Listing(98)]] {
            let events = pair.into_iter().map(|cut| (1, h(1), Some(cut), None)).collect();
            assert!(walk(events, h(2), 200, |at| Ok(if at == h(2) { (2, 300) } else { (1, 200) }), |_| Ok(h(1))).is_err());
        }
    }

    #[test]
    fn round_restore_rejects_sibling_and_skipped_blue_but_allows_several_same_block_cuts() {
        let h = BlockHash::from_u64_word;
        let run = |score, cut, time| {
            let events = vec![(score, cut, Some(CutClock::Schedule(time)), None),
                (70, h(1), Some(CutClock::Schedule(110)), None), (88, h(3), Some(CutClock::Schedule(170)), None)];
            walk(events, h(3), 170, |at| {
                if at == h(3) { Ok((88, 200)) } // the tip timestamp belongs to the next block
                else if at == h(2) { Ok((81, 170)) }
                else if at == h(1) { Ok((70, 100)) }
                else { panic!("walked beyond the earliest event") }
            }, |at| Ok(if at == h(3) { h(2) } else { h(1) }))
        };
        run(70, h(1), 110).unwrap();
        run(81, h(2), 110).unwrap();
        assert!(run(81, h(9), 110).is_err());
        assert!(run(80, h(2), 110).is_err());
        assert!(run(70, h(1), 111).is_err());
        let pending = walk(vec![(70, h(1), None, None)], h(3), 170, |_| Ok((88, 200)), |_| Err(pending("pending parent")));
        assert_eq!(pending.unwrap_err().kind(), ErrorKind::WouldBlock);
    }
}
