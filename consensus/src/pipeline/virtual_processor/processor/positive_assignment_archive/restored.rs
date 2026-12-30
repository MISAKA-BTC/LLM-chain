//! Availability at a selected cold or imported checkpoint. Only retained
//! owners select records. A store hit never authorizes a payment or replaces
//! the original transaction, signature and ancestry checks at execution.
mod snapshot;
use super::*;
use crate::consensus::reader_store_io_error;
use crate::model::stores::palw_state_v2::assignment_journal::AssignmentJournalReadLimitsV2;
use crate::model::stores::palw_state_v2::assignment_journal::snapshot::JournalBatch;
use kaspa_consensus_core::api::PruningJournalsV2;
use kaspa_consensus_core::palw_positive_funding_relay_v2::{
    CaseRelayOpenReplayQuoteV2 as OpenQuote, pending_funding_relay_archive_workspace_v2,
};
use kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalSourceV2;
use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
use std::io::{self, ErrorKind};
use std::sync::atomic::Ordering;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, why)
}
fn wait(why: &'static str) -> io::Error {
    io::Error::new(ErrorKind::WouldBlock, why)
}
fn fault(e: NativeAssignmentArchiveErrorV2) -> io::Error {
    use NativeAssignmentArchiveErrorV2 as E;
    match e {
        E::Invalid(why) => invalid(why),
        E::InvalidContinuation => invalid("unexpected continuation in retained journal"),
        E::Unavailable(why) => wait(why),
        E::Resource(reason) => io::Error::new(ErrorKind::WouldBlock, reason),
    }
}

fn row(state: &PalwChainStateV2, key: NativeRowKey) -> io::Result<NativeRowBody> {
    PositiveRowsV2::new(state)
        .read(key)
        .map_err(|_| invalid("retained assignment key or body"))?
        .map(|r| r.body)
        .ok_or_else(|| invalid("missing selected assignment link"))
}

fn reserve(bytes: u64) -> io::Result<NativeDemandLeaseV1> {
    reserve_native_pending_requests_v1(bytes)
        .map_err(|reason| io::Error::new(ErrorKind::WouldBlock, reason))?
        .ok_or_else(|| wait("assignment restore scratch unavailable"))
}

fn check_relay(
    vp: &VirtualStateProcessor,
    store: &DbPalwStateV2Store,
    state: &PalwChainStateV2,
    custody: &FundingRelayCustodyRowV2,
) -> io::Result<()> {
    let _scratch = reserve(pending_funding_relay_archive_workspace_v2())?;
    let NativeRowBody::FundingRelayAuthorization(auth) =
        row(state, NativeRowKey::FundingRelayAuthorization { funding: custody.funding_outpoint, purpose: custody.purpose })?
    else {
        return Err(invalid("retained relay authorization kind"));
    };
    let aux = &state.kernel_route_state_v1().ok_or_else(|| invalid("missing selected relay route"))?.aux;
    store
        .check_restored_relay_material_v2(aux, &auth, custody, || {
            use crate::model::stores::pruning::PruningStoreReader;
            let held = || StoreError::LocalResourceUnavailable("relay retirement checkpoint unavailable".into());
            // Never wait for a pruning writer while reading an archive.
            let pruning = vp.pruning_point_store.try_read().ok_or_else(held)?;
            let checkpoint = pruning.retention_checkpoint()?;
            if checkpoint == vp.genesis.hash || checkpoint != pruning.retention_period_root()? {
                return Err(held());
            }
            let daa = vp.headers_store.get_daa_score(checkpoint)?;
            if state.last_point().is_none_or(|at| at.daa_score < daa) {
                return Err(held());
            }
            Ok(daa)
        })
        .map_err(reader_store_io_error)
}

// The Case pin is already authenticated by the snapshot/selected delta walk.
// Reopen its immutable journal without retaining a third copy of each frame
// or charging another pair of Result signatures to the restore pass.
fn case_pin(
    a: &AssignmentRow,
    mut get: impl FnMut(NativeRowKey) -> io::Result<NativeRowBody>,
) -> io::Result<Option<CaseJournalPinV2>> {
    let AssignmentStatusV2::Consumed { case, result } = a.status else { return Ok(None) };
    let NativeRowBody::Result(r) = get(NativeRowKey::Result(result))? else { return Err(invalid("assigned Result kind")) };
    let NativeRowBody::JournalHead(head) = get(NativeRowKey::JournalHead(case))? else {
        return Err(invalid("assigned Case head kind"));
    };
    if r.role_assignment != (AcceptedMaterial { origin: a.origin, digest: a.id().0 }) || r.result.case_id() != case {
        return Err(invalid("assigned Result differs from retained Open"));
    }
    Ok(Some(CaseJournalPinV2 { scope: r.result.scope, case, result, head }))
}

// Retain the typed missing key for a legacy snapshot that did not
// carry journals. Cold startup still treats this as temporary unavailability.
fn case_read_error(e: CaseJournalChainErrorV2<StoreError>) -> io::Error {
    match e {
        CaseJournalChainErrorV2::Source(missing @ StoreError::KeyNotFound(_)) => reader_store_io_error(missing),
        other => fault(case_journal_fault_v2(other)),
    }
}

// Two reads per event. Per unique byte allow four journal identity
// hashes, two decodes, boundary inspection, native body scan and the
// first control digest. A separate charge covers the receipt index.
const CASE_WORK_PER_BYTE: u64 = 9;

fn case_work(work: u64, cap: u64, events: u64) -> io::Result<u64> {
    let reads = events.checked_mul(2).ok_or_else(|| invalid("Case read count overflow"))?;
    work.min(cap).checked_sub(reads).ok_or_else(|| wait("assigned Case journal read work"))
}

fn case_bytes(work: u64, cap: u64, events: u64) -> io::Result<u64> {
    Ok(case_work(work, cap, events)? / CASE_WORK_PER_BYTE)
}

#[allow(clippy::too_many_arguments)]
fn check_case<'b>(
    store: &impl CaseJournalSourceV2<Error = StoreError>,
    aux: &'b kaspa_consensus_core::palw_positive_rows_v2::restore::PositiveAuxRowsV2,
    view: &'b AssignmentAdmissionMaterialViewV2<'_>,
    lookup: &'b dyn Fn(&PalwBondKeyV2) -> Option<&'b PalwBondStateV2>,
    pin: CaseJournalPinV2,
    tip: Option<&'b PalwBlockContextV2>,
    heap: u64,
    work: u64,
    mut visit: impl FnMut(Digest, CaseJournalRecordView<'_>) -> io::Result<()>,
) -> io::Result<()> {
    let m = &view.material;
    let mut limits = case_journal_limits_v2(m).map_err(fault)?;
    let n = pin.head.sequence;
    if n == 0 || n > limits.max_events {
        return Err(invalid("assigned Case exceeds original history"));
    }
    let budget = case_work(work, m.positive_policy.max_case_work, n)?;
    let unique = budget / CASE_WORK_PER_BYTE;
    limits.max_total_record_bytes = limits.max_total_record_bytes.min(2 * unique);
    limits.max_index_bytes = n * size_of::<Digest>() as u64;
    let scratch = limits.max_index_bytes
        + size_of::<CheckedCaseJournalLinksV2>() as u64
        + kaspa_consensus_core::palw_native_resource_v1::positive_journal::POSITIVE_JOURNAL_DECODE_WORKSPACE_BYTES_V1 as u64;
    if scratch > heap {
        return Err(wait("assigned Case archive index exceeds original capacity"));
    }
    limits.record_limits.max_logical_heap_bytes = limits.record_limits.max_logical_heap_bytes.min(heap);
    let _scratch = reserve(scratch)?;
    let (links, requests) =
        kaspa_consensus_core::palw_positive_journal_chain_v2::check_case_journal_links_with_requests_v2(store, pin, limits)
            .map_err(case_read_error)?;
    let used = links.quote().total_record_bytes / 2;
    let remaining = budget - used * CASE_WORK_PER_BYTE;
    let mut payments = kaspa_consensus_core::palw_state_v2::RetainedCaseFundingV2::open(
        aux,
        view,
        lookup,
        tip.ok_or_else(|| invalid("missing selected Case point"))?,
        pin.case,
        requests,
        heap - scratch,
        remaining,
    )?;
    links
        .visit_forward_with_id(store, |key, record| {
            let boundary = exact_case_boundary_v2(record).map_err(fault)?;
            payments.visit(record, boundary)?;
            visit(key, record)
        })
        .map_err(|e| match e {
            CaseJournalVisitErrorV2::Chain(e) => case_read_error(e),
            CaseJournalVisitErrorV2::Visitor(e) => e,
        })?;
    payments.finish()
}

fn remaining_heap(owner: u64, policy: u64, physical: u64, case: Option<u64>, held: u64) -> io::Result<u64> {
    let cap = owner.min(policy).min(physical);
    case.map_or(cap, |n| n.min(cap)).checked_sub(held).ok_or_else(|| wait("original Open exceeds shared journal heap"))
}

fn check_journals(
    store: &DbPalwStateV2Store,
    state: &PalwChainStateV2,
    a: &AssignmentRow,
    incoming: Option<(&mut PruningJournalsV2<'_>, &mut JournalBatch<'_>)>,
) -> io::Result<()> {
    let id = a.id();
    let mut scratch = reserve(OpenQuote::scratch_bytes())?;
    let NativeRowBody::AssignmentJournalFrame(frame) =
        row(state, NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: 0 })?
    else {
        return Err(invalid("retained Open kind"));
    };
    let NativeRowBody::AssignmentJournalHead(head) = row(state, NativeRowKey::AssignmentJournalHead(id))? else {
        return Err(invalid("retained assignment head kind"));
    };
    let price = OpenQuote::for_payload(frame.header.payload_bytes).map_err(|_| invalid("retained Open extent"))?;
    scratch.grow_pending_memory_v1(price.record_bytes).map_err(|e| io::Error::new(ErrorKind::WouldBlock, e))?;
    let verify = |raw: &[u8], source: Option<(&mut PruningJournalsV2<'_>, &mut JournalBatch<'_>)>| -> io::Result<()> {
        let open =
            AssignmentJournalRecordViewV2::decode(raw, price.record_bytes).map_err(|_| invalid("invalid retained Open frame"))?;
        let (view, inventory) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, &frame, &open)
            .map_err(|_| invalid("retained Open differs from original custody"))?;
        let m = &view.material;
        if inventory.record_bytes != price.record_bytes || head.retention_until_daa != m.custody.retention_until_daa {
            return Err(invalid("selected assignment extent or reservation changed"));
        }
        let policy = &m.assignment_policy;
        let room = |case| {
            remaining_heap(
                m.custody.heap_bytes,
                policy.max_heap_bytes,
                m.native_preimages.physical.max_heap_bytes,
                case,
                OpenQuote::scratch_bytes() + price.record_bytes,
            )
        };
        let heap = room(None)?;
        let work = m
            .custody
            .replay_work
            .min(policy.max_replay_work)
            .checked_sub(price.work)
            .ok_or_else(|| wait("Open exceeds original work"))?;
        let aux = &state.kernel_route_state_v1().ok_or_else(|| invalid("missing assignment route"))?.aux;
        let work = view.check_retained_relay_cursors_v2(aux, a, heap, work)?;
        let limits = AssignmentJournalReadLimitsV2 {
            max_frames: u64::from(policy.max_history_frames),
            max_record_bytes: policy
                .max_frame_bytes
                .checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)
                .ok_or_else(|| invalid("original assignment frame bound overflow"))?,
            max_total_raw_bytes: m
                .native_assignment_journal_storage_limit_v2()
                .checked_mul(2)
                .ok_or_else(|| invalid("original assignment replay bound overflow"))?,
            max_work: work,
            max_heap_bytes: heap,
        };
        let pin = case_pin(a, |key| row(state, key))?;
        let case_budget = |spent| {
            Ok::<_, io::Error>((
                room(Some(m.positive_policy.max_case_heap_bytes))?,
                work.checked_sub(spent).ok_or_else(|| wait("assignment work exhausted"))?,
            ))
        };
        if let Some((reader, batch)) = source {
            let frames = snapshot::receive_assignment(state, id, head.next_ordinal, limits, raw, reader)?;
            let report = store
                .visit_selected_assignment_journal_v2(
                    state,
                    id,
                    limits,
                    Some((&open, m)),
                    Some((raw, &frames.records)),
                    |key, _, bytes| batch.assignment(key, bytes),
                )
                .map_err(reader_store_io_error)?;
            drop(frames);
            if let Some(pin) = pin {
                let (heap, work) = case_budget(report.hash_work)?;
                let records = snapshot::receive_case(reader, m, pin, work)?;
                check_case(&records, aux, &view, &|k| state.bond(k), pin, state.last_point(), heap, work, |key, r| {
                    batch.case(key, r.raw_bytes()).map_err(reader_store_io_error)
                })?;
            }
        } else {
            let report = store
                .visit_selected_assignment_journal_v2(state, id, limits, Some((&open, m)), None, |_, _, _| Ok(()))
                .map_err(reader_store_io_error)?;
            if let Some(pin) = pin {
                let (heap, work) = case_budget(report.hash_work)?;
                check_case(store, aux, &view, &|k| state.bond(k), pin, state.last_point(), heap, work, |_, _| Ok(()))?;
            }
        }
        Ok(())
    };
    match incoming {
        Some((reader, batch)) => {
            let open = snapshot::read_record(reader, price.record_bytes)?;
            verify(&open, Some((reader, batch)))
        }
        None => store
            .with_positive_assignment_journal_record_v2(frame.header.id(), price.record_bytes, |raw| verify(raw, None))
            .map_err(reader_store_io_error)?,
    }
}

impl VirtualStateProcessor {
    pub(in crate::pipeline::virtual_processor) fn check_selected_assignment_material_v2(
        &self,
        state: &PalwChainStateV2,
        owner: &NativeRowBody,
    ) -> io::Result<()> {
        if self.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(ErrorKind::Interrupted.into());
        }
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| wait("native assignment archive busy"))?;
        match owner {
            NativeRowBody::Assignment(a) => check_journals(&store, state, a, None),
            NativeRowBody::FundingRelayCustody(r) => check_relay(self, &store, state, r),
            _ => Err(invalid("unexpected assignment archive owner")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_open_and_assigned_case_share_the_smaller_original_workspace() {
        assert_eq!(remaining_heap(80, 90, 85, None, 30).unwrap(), 50);
        assert_eq!(remaining_heap(80, 90, 85, Some(60), 30).unwrap(), 30);
        assert_eq!(remaining_heap(80, 90, 85, Some(100), 30).unwrap(), 50);
        for (owner, policy, physical, case) in [(29, 40, 40, 40), (40, 29, 40, 40), (40, 40, 29, 40), (40, 40, 40, 29)] {
            assert_eq!(remaining_heap(owner, policy, physical, Some(case), 30).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn missing_selected_case_material_waits_while_a_changed_pin_is_invalid() {
        use kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalInvalidV2;
        use kaspa_database::prelude::DbKey;
        let classify = |e| case_read_error(e).kind();
        assert_eq!(
            classify(CaseJournalChainErrorV2::Source(StoreError::KeyNotFound(DbKey::new(&[1], [2; 64])))),
            ErrorKind::WouldBlock
        );
        assert_eq!(classify(CaseJournalChainErrorV2::Invalid(CaseJournalInvalidV2::ChangedOnReread)), ErrorKind::InvalidData);
    }
}
