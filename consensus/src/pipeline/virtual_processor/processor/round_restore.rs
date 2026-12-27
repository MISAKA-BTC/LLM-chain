//! Rebind live FastFinal600 material to the selected history at startup/import.
//! Core checks signed scopes, retained packet signatures, admission fences and
//! phase bounds. Here we also have the actual branch and the original bodies.
use super::VirtualStateProcessor;
use crate::{
    consensus::reader_store_io_error,
    model::stores::{headers::HeaderStoreReader, pruning::PruningStoreReader},
    pipeline::virtual_processor::processor::gc2_history_checked_v1::check_history_header_v1,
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

type Event = (u64, BlockHash, Option<u64>, Option<NativeDemandLeaseV1>);

struct History<'a> {
    vp: &'a VirtualStateProcessor,
    floor: BlockHash,
    floor_blue: u64,
    floor_daa: u64,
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

impl History<'_> {
    /// Older source anchors may be below the pruning point. Require the
    /// carrier whenever retained, including any equal-DAA block above it.
    fn remember(
        &mut self, hash: BlockHash, blue: Option<u64>, daa: Option<u64>, clock: Option<u64>,
    ) -> io::Result<Option<u64>> {
        if self.vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
        let Some(header) = self.vp.headers_store.get_header(hash).optional().map_err(reader_store_io_error)? else {
            if self.floor != self.vp.genesis.hash && blue.is_none_or(|n| n < self.floor_blue)
                && daa.is_none_or(|n| n <= self.floor_daa) {
                return Ok(None);
            }
            return Err(pending("retained cycle header unavailable"));
        };
        check_history_header_v1(&header, hash)?;
        if blue.is_some_and(|n| n != header.blue_score) || daa.is_some_and(|n| n != header.daa_score) {
            return Err(invalid("cycle receipt differs from carrier Blue or DAA"));
        }
        if header.blue_score < self.floor_blue || hash == self.floor { return Ok(None); }
        if header.blue_score == self.floor_blue { return Err(invalid("cycle receipt conflicts with pruning point")); }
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
        if let Some(at) = self.remember(block, blue, Some(daa), Some(clock))? {
            if self.remember(anchor, None, None, None)?.is_some_and(|source| source >= at) {
                return Err(invalid("cycle consent source does not precede its carrier"));
            }
            self.carrier(block, body, signatures)?;
        }
        Ok(())
    }

    fn cut(&mut self, at: PhaseCutV1, parent: Option<BlockHash>, packet: Option<&[u8]>) -> io::Result<()> {
        if self.remember(at.block, Some(at.blue_score), Some(at.daa_score), Some(at.clock_ms))?.is_some() {
            if let Some(expected) = parent && self.vp.gc2_security_parent_inner_checked_v1(at.block)? != expected {
                return Err(invalid("cycle freeze or certificate changed its security parent"));
            }
            if let Some(payload) = packet { self.carrier(at.block, payload, 0)?; }
        }
        Ok(())
    }

    // Walk the accepted suffix once. A Blue jump may skip numeric scores.
    // Each parent's timestamp contributes to the child's monotonic clock.
    fn finish(self, block: BlockHash, clock: u64) -> io::Result<()> {
        let vp = self.vp;
        walk(self.events, block, clock, |block| {
            if vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
            let header = vp.headers_store.get_header(block).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, block)?;
            Ok((header.blue_score, header.timestamp))
        }, |block| vp.gc2_security_parent_inner_checked_v1(block))
    }
}

fn walk(
    mut events: Vec<Event>, mut block: BlockHash, mut clock: u64,
    mut read: impl FnMut(BlockHash) -> io::Result<(u64, u64)>,
    mut parent: impl FnMut(BlockHash) -> io::Result<BlockHash>,
) -> io::Result<()> {
    events.sort_unstable_by_key(|row| row.0);
    let mut maximum = 0;
    let mut child_blue = None;
    while !events.is_empty() {
        let (score, timestamp) = read(block)?;
        if let Some(child) = child_blue {
            if score >= child { return Err(invalid("cycle history does not descend")); }
            maximum = maximum.max(timestamp);
        }
        while let Some((blue, expected, when, _)) = events.last() {
            if *blue < score { break; }
            if (*blue, *expected) != (score, block) {
                return Err(invalid("cycle acceptance is not on the restored selected branch"));
            }
            if let Some(earlier) = *when {
                check_clock(earlier, maximum, clock)?;
                clock = earlier;
                maximum = 0;
            }
            events.pop();
        }
        if !events.is_empty() {
            child_blue = Some(score);
            block = parent(block)?;
        }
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
        let cycles = state.fast_vss_active()?;
        if leases.is_empty() && jobs.is_empty() && cycles.is_empty() { return Ok(()); }
        let tip = state.last_point().ok_or_else(|| invalid("missing cycle checkpoint"))?;
        let params = &self.native_redemption_params_v33;
        let profile = params.palw_fast_final600_at(tip.daa_score).ok_or_else(|| invalid("missing restored cycle profile"))?;
        let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("missing selected cycle clock"))?;
        let now = profile.origin_ms.checked_add(elapsed).ok_or_else(|| invalid("cycle clock overflow"))?;
        let floor = self.pruning_point_store.try_read().ok_or_else(|| pending("changing pruning point"))?
            .pruning_point().map_err(reader_store_io_error)?;
        let h = self.headers_store.get_header(floor).map_err(reader_store_io_error)?;
        check_history_header_v1(&h, floor)?;
        let mut history = History { vp: self, floor, floor_blue: h.blue_score, floor_daa: h.daa_score, events: Vec::new() };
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
                if let Some(row) = state.fast_vss_freeze(id)? {
                    history.cut(row.close, Some(row.selected_parent), None)?;
                }
                if let Some(row) = state.fast_vss_short_freeze(id)? {
                    history.cut(row.accepted, None, Some(&row.payload))?;
                }
                for row in state.fast_vss_releases(id)? {
                    history.cut(row.accepted, None, Some(&row.payload))?;
                }
                if let Some(row) = state.fast_vss_certificate(id)? {
                    let result = fast_cycle_release::ReconstructedCycleSeedV1 { release_root: row.release_root, seed: row.seed };
                    history.cut(row.accepted, Some(row.parent),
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
    fn round_restore_rejects_sibling_and_skipped_blue_but_allows_several_same_block_cuts() {
        let h = BlockHash::from_u64_word;
        let run = |score, cut, time| {
            let events = vec![(score, cut, Some(time), None), (70, h(1), Some(110), None), (88, h(3), Some(170), None)];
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
