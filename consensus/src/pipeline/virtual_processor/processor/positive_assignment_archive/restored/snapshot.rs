//! The authenticated snapshot supplies every owner, frame count and A
//! record size. Only Case records need a length prefix. Neither side takes
//! DB keys, signatures, economic decisions or retention limits from the peer.
use super::*;
use crate::model::stores::palw_state_v2::assignment_journal::{AdmissionSource, PaymentOrder, Payments, metadata, retained_control};
use kaspa_consensus_core::{palw_positive_rows_v2::restore::PositiveAuxRowsV2, palw_state_v2::PalwStateCarriageV2};
use misaka_palw_positive_contract::journal::CASE_JOURNAL_MIN_RECORD_BYTES;
use std::{
    cell::Cell,
    io::{Read, Write},
};

fn owners(aux: &PositiveAuxRowsV2, mut apply: impl FnMut(&AssignmentRow) -> io::Result<()>) -> io::Result<()> {
    let first = NativeRowKey::Assignment(AssignmentId(Digest([0; 64]))).encode();
    for ((table, k), value) in aux.range((KERNEL_AUX_TABLE, first.clone())..) {
        if *table != KERNEL_AUX_TABLE || !k.starts_with(&first[..5]) {
            break;
        }
        let _scratch = reserve(OpenQuote::scratch_bytes())?;
        let NativeRowBody::Assignment(a) = NativeRowValue::decode(k, value).map_err(|_| invalid("snapshot assignment"))?.body else {
            return Err(invalid("snapshot assignment owner kind"));
        };
        apply(&a)?;
    }
    Ok(())
}

fn get(aux: &PositiveAuxRowsV2, key: NativeRowKey) -> io::Result<NativeRowBody> {
    let k = key.encode();
    let value = aux.get(&(KERNEL_AUX_TABLE, k.clone())).ok_or_else(|| invalid("missing snapshot journal link"))?;
    Ok(NativeRowValue::decode(&k, value).map_err(|_| invalid("snapshot journal link codec"))?.body)
}

fn write_owner(
    store: &DbPalwStateV2Store,
    aux: &PositiveAuxRowsV2,
    carriage: &PalwStateCarriageV2,
    a: &AssignmentRow,
    out: &mut dyn Write,
) -> io::Result<()> {
    let id = a.id();
    let NativeRowBody::AssignmentJournalHead(head) = get(aux, NativeRowKey::AssignmentJournalHead(id))? else {
        return Err(invalid("snapshot assignment head kind"));
    };
    let frame = |ordinal| {
        let NativeRowBody::AssignmentJournalFrame(f) = get(aux, NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })?
        else {
            return Err(invalid("snapshot frame kind"));
        };
        Ok(f)
    };
    let first = frame(0)?;
    let quote = OpenQuote::for_payload(first.header.payload_bytes).map_err(|_| invalid("snapshot Open length"))?;
    let _held = reserve(quote.record_bytes)?;
    store
        .with_positive_assignment_journal_record_v2(first.header.id(), quote.record_bytes, |raw| {
            let open = AssignmentJournalRecordViewV2::decode(raw, quote.record_bytes).map_err(|_| invalid("snapshot Open codec"))?;
            let (original, _) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, &first, &open)
                .map_err(|_| invalid("snapshot Open owner"))?;
            let m = &original.material;
            let policy = &m.assignment_policy;
            if head.next_ordinal == 0
                || head.next_ordinal > u64::from(policy.max_history_frames)
                || head.retention_until_daa != m.custody.retention_until_daa
            {
                return Err(invalid("snapshot owner history limits"));
            }
            let mut left = m
                .native_assignment_journal_storage_limit_v2()
                .checked_sub(quote.record_bytes)
                .ok_or_else(|| invalid("snapshot Open storage"))?;
            let after_open =
                policy.max_replay_work.min(m.custody.replay_work).checked_sub(quote.work).ok_or_else(|| wait("snapshot Open work"))?;
            let room = |case| {
                remaining_heap(
                    m.custody.heap_bytes,
                    policy.max_heap_bytes,
                    m.native_preimages.physical.max_heap_bytes,
                    case,
                    OpenQuote::scratch_bytes() + quote.record_bytes,
                )
            };
            let room_left = room(None)?;
            let after_open = original.check_retained_relay_cursors_v2(aux, a, room_left, after_open)?;
            let mut payments = Payments::for_history(aux, a, room_left, after_open, PaymentOrder::Export, head.next_ordinal, Some(m))
                .map_err(reader_store_io_error)?;
            let after_open = after_open.checked_sub(payments.work).ok_or_else(|| wait("snapshot receipt work"))?;
            let remaining = |left, worker_bytes| {
                use crate::model::stores::palw_state_v2::assignment_journal::AssignmentJournalReadReportV2;
                let used = m.native_assignment_journal_storage_limit_v2().checked_sub(left)?;
                after_open.checked_sub(AssignmentJournalReadReportV2::work_for(used, worker_bytes)?)
            };
            let mut worker_bytes = 0;
            let mut work = remaining(left, worker_bytes).ok_or_else(|| wait("snapshot Open replay"))?;
            out.write_all(raw)?;
            let mut prior = first.header;
            let mut tip = first.append_to(None, head.retention_until_daa).map_err(|_| invalid("snapshot Open head"))?;
            let mut recorded = m.custody.replay_work;
            let mut provider = None;
            // The previous Join buffer is released before reading its
            // invoice. Keep only the boundary, original fee limit and body summary.
            let mut join = None;
            for ordinal in 1..head.next_ordinal {
                let f = frame(ordinal)?;
                if u64::from(f.header.payload_bytes) > policy.max_frame_bytes {
                    return Err(invalid("snapshot assignment chain"));
                }
                let len = u64::from(f.header.payload_bytes) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
                left = left.checked_sub(len).ok_or_else(|| invalid("snapshot history storage"))?;
                if f.header.kind == AssignmentJournalEventKindV2::MetadataReceipt {
                    worker_bytes = a.worker_key.len();
                }
                work = remaining(left, worker_bytes).ok_or_else(|| wait("snapshot history work"))?;
                if payments.heap.checked_add(len).is_none_or(|n| n > room_left) {
                    return Err(wait("snapshot payment index and frame exceed original heap"));
                }
                let _record = reserve(len)?;
                kaspa_consensus_core::palw_positive_rows_v2::assignment::assignment_frame_carrier_v2(&prior, &f)
                    .map_err(|_| invalid("snapshot Assignment differs from preceding carrier"))?;
                tip = f.append_to(Some(&tip), head.retention_until_daa).map_err(|_| invalid("snapshot journal order"))?;
                store
                    .with_positive_assignment_journal_record_v2(tip.last_frame, len, |raw| {
                        let view = AssignmentJournalRecordViewV2::decode(raw, len).map_err(|_| invalid("snapshot frame codec"))?;
                        if view.frame() != f {
                            return Err(invalid("snapshot frame identity"));
                        }
                        let personal =
                            retained_control(&view, &mut payments, |key| get(aux, key).ok()).map_err(reader_store_io_error)?;
                        if let Some((boundary, receipt)) = metadata(&view).map_err(reader_store_io_error)? {
                            payments.check_metadata_payment(&f, &receipt).map_err(reader_store_io_error)?;
                            let worker =
                                *provider.get_or_insert_with(|| misaka_palw_positive_contract::identity::principal(&a.worker_key));
                            if receipt.provider != worker
                                || !AssignmentControlBoundaryV2::metadata_position_v2(receipt.purpose, &f.header, prior.origin)
                            {
                                return Err(invalid("snapshot metadata provider or predecessor"));
                            }
                            recorded = m
                                .remaining_metadata_work_v2(&receipt, recorded)
                                .ok_or_else(|| invalid("snapshot metadata differs from original limits"))?;
                            if receipt.purpose == AssignmentMetadataPurposeV2::Admission {
                                let source = if prior.kind == AssignmentJournalEventKindV2::Open {
                                    AdmissionSource::read(m, &open, None).map_err(reader_store_io_error)?
                                } else {
                                    join.take().ok_or_else(|| invalid("snapshot admission missing preceding Join"))?
                                };
                                source.check(m, &prior, &f.header, &boundary, &receipt).map_err(reader_store_io_error)?;
                            }
                        }
                        join = if f.header.kind == AssignmentJournalEventKindV2::JoinProver {
                            Some(AdmissionSource::read(m, &view, personal).map_err(reader_store_io_error)?)
                        } else {
                            None
                        };
                        prior = f.header;
                        out.write_all(raw)
                    })
                    .map_err(reader_store_io_error)??;
            }
            payments.finish().map_err(reader_store_io_error)?;
            if tip != head {
                return Err(invalid("snapshot assignment tip"));
            }
            if let Some(pin) = case_pin(a, |key| get(aux, key))? {
                let heap = room(Some(m.positive_policy.max_case_heap_bytes))?;
                check_case(
                    store,
                    aux,
                    &original,
                    &|k| carriage.bonds.get(k),
                    pin,
                    carriage.last_point.as_ref(),
                    heap,
                    work,
                    |_, record| {
                        let raw = record.raw_bytes();
                        let n = u32::try_from(raw.len()).map_err(|_| invalid("snapshot Case size"))?;
                        out.write_all(&n.to_le_bytes())?;
                        out.write_all(raw)
                    },
                )?;
            }
            Ok(())
        })
        .map_err(reader_store_io_error)?
}

pub(super) fn read_record(reader: &mut PruningJournalsV2<'_>, n: u64) -> io::Result<Vec<u8>> {
    if n == 0 || n > reader.limit() {
        return Err(invalid("truncated snapshot journal"));
    }
    let size = usize::try_from(n).map_err(|_| wait("snapshot journal address space"))?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(size).map_err(|_| wait("snapshot journal allocation"))?;
    if raw.capacity() > size {
        return Err(wait("snapshot journal allocation exceeds lease"));
    }
    raw.resize(size, 0);
    reader.read_exact(&mut raw)?;
    Ok(raw)
}

// Only one owner's A or Case bytes coexist with the uncommitted batch.
// The original replay budgets apply independently of this IBD allocation.
pub(super) struct Records {
    pub(super) records: Vec<Vec<u8>>,
    next: Cell<usize>,
    lease: NativeDemandLeaseV1,
}

impl Records {
    fn new(n: u64, minimum: usize, available: u64) -> io::Result<Self> {
        if n == 0 || n > available / minimum as u64 {
            return Err(invalid("snapshot journal record count"));
        }
        let lease = reserve(n.checked_mul(size_of::<Vec<u8>>() as u64).ok_or_else(|| wait("snapshot index extent"))?)?;
        let count = usize::try_from(n).map_err(|_| wait("snapshot index address space"))?;
        let mut records = Vec::new();
        records.try_reserve_exact(count).map_err(|_| wait("snapshot journal index"))?;
        if records.capacity() > count {
            return Err(wait("snapshot index exceeds lease"));
        }
        Ok(Self { records, next: Cell::new(0), lease })
    }

    fn push(&mut self, input: &mut PruningJournalsV2<'_>, len: u64) -> io::Result<()> {
        if self.records.len() >= self.records.capacity() || len > input.limit() {
            return Err(invalid("truncated snapshot record"));
        }
        self.lease.grow_pending_memory_v1(len).map_err(|why| io::Error::new(ErrorKind::WouldBlock, why))?;
        self.records.push(read_record(input, len)?);
        Ok(())
    }
}

impl CaseJournalSourceV2 for Records {
    type Error = StoreError;
    fn with_record<T>(&self, _id: Digest, max: u64, visit: impl FnOnce(&[u8]) -> T) -> Result<T, Self::Error> {
        // The common checker verifies the requested digest on both passes.
        // First visit newest to oldest, then the same bytes in forward order.
        let i = self.next.get();
        let n = self.records.len();
        let index = if i < n { n - i - 1 } else { i - n };
        let raw = self
            .records
            .get(index)
            .filter(|r| r.len() as u64 <= max)
            .ok_or_else(|| StoreError::DataInconsistency("snapshot Case read extent".into()))?;
        self.next.set(i + 1);
        Ok(visit(raw))
    }
}

pub(super) fn receive_assignment(
    state: &PalwChainStateV2,
    id: AssignmentId,
    count: u64,
    limits: AssignmentJournalReadLimitsV2,
    open: &[u8],
    input: &mut PruningJournalsV2<'_>,
) -> io::Result<Records> {
    if count > limits.max_frames {
        return Err(invalid("snapshot assignment count"));
    }
    let mut left = limits.max_total_raw_bytes / 2;
    let available = input.limit().saturating_add(open.len() as u64).min(left);
    let mut frames = Records::new(count, ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 + 1, available)?;
    if open.len() as u64 > limits.max_record_bytes {
        return Err(invalid("snapshot Open exceeds admission"));
    }
    left = left.checked_sub(open.len() as u64).ok_or_else(|| invalid("snapshot assignment Open storage"))?;
    for ordinal in 1..count {
        let NativeRowBody::AssignmentJournalFrame(frame) =
            row(state, NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })?
        else {
            return Err(invalid("snapshot assignment ordinal"));
        };
        let len = u64::from(frame.header.payload_bytes) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        if len > limits.max_record_bytes {
            return Err(invalid("snapshot frame exceeds admission"));
        }
        left = left.checked_sub(len).ok_or_else(|| invalid("snapshot assignment storage"))?;
        frames.push(input, len)?;
    }
    frames.lease.materialized_v1();
    Ok(frames)
}

fn case_size(input: &mut PruningJournalsV2<'_>) -> io::Result<u64> {
    let mut prefix = [0; 4];
    if input.limit() < prefix.len() as u64 {
        return Err(invalid("truncated snapshot Case length"));
    }
    // A short physical read within a verified extent remains a local I/O error.
    input.read_exact(&mut prefix)?;
    Ok(u64::from(u32::from_le_bytes(prefix)))
}

fn local_journal_error(e: io::Error) -> io::Error {
    if matches!(e.get_ref().and_then(|inner| inner.downcast_ref::<StoreError>()), Some(StoreError::KeyNotFound(_))) {
        return io::Error::new(ErrorKind::NotFound, e);
    }
    e
}

pub(super) fn receive_case(
    input: &mut PruningJournalsV2<'_>,
    m: &AssignmentAdmissionMaterialV2,
    pin: CaseJournalPinV2,
    work: u64,
) -> io::Result<Records> {
    let limits = case_journal_limits_v2(m).map_err(fault)?;
    let count = pin.head.sequence;
    if count > limits.max_events {
        return Err(invalid("snapshot Case count"));
    }
    let mut left = limits.max_total_record_bytes / 2;
    let mut room = case_bytes(work, m.positive_policy.max_case_work, count)?;
    if room / (CASE_JOURNAL_MIN_RECORD_BYTES as u64) < count {
        return Err(wait("snapshot Case replay budget"));
    }
    let mut frames = Records::new(count, CASE_JOURNAL_MIN_RECORD_BYTES, input.limit().min(left))?;
    for _ in 0..count {
        let n = case_size(input)?;
        if n < CASE_JOURNAL_MIN_RECORD_BYTES as u64 || n > limits.record_limits.max_record_bytes {
            return Err(invalid("snapshot Case frame extent"));
        }
        left = left.checked_sub(n).ok_or_else(|| invalid("snapshot Case original storage"))?;
        room = room.checked_sub(n).ok_or_else(|| wait("snapshot Case replay budget"))?;
        frames.push(input, n)?;
    }
    frames.lease.materialized_v1();
    Ok(frames)
}

impl VirtualStateProcessor {
    pub(crate) fn write_pruning_journals_v2(&self, carriage: &PalwStateCarriageV2, out: &mut dyn Write) -> io::Result<()> {
        let Some(route) = &carriage.kernel_route else { return Ok(()) };
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| wait("snapshot archive busy"))?.clone();
        owners(&route.aux, |a| {
            if self.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(ErrorKind::Interrupted.into());
            }
            write_owner(&store, &route.aux, carriage, a, out)
        })
    }

    pub(in crate::pipeline::virtual_processor) fn stage_pruning_journals_v2(
        &self,
        store: &DbPalwStateV2Store,
        state: &PalwChainStateV2,
        mut journals: Option<&mut PruningJournalsV2<'_>>,
        batch: &mut rocksdb::WriteBatch,
    ) -> io::Result<NativeStoreWriteTicketV1> {
        let mut writes = JournalBatch::new(store, batch);
        if let Some(route) = state.kernel_route_state_v1() {
            owners(&route.aux, |a| {
                if self.is_consensus_exiting.load(Ordering::Acquire) {
                    return Err(ErrorKind::Interrupted.into());
                }
                match journals.as_deref_mut() {
                    Some(reader) => check_journals(store, state, a, Some((reader, &mut writes))),
                    None => check_journals(store, state, a, None).map_err(local_journal_error),
                }
            })?;
        }
        if journals.is_some_and(|reader| reader.limit() != 0) {
            return Err(invalid("extra records after selected snapshot journals"));
        }
        Ok(writes.finish())
    }
}

#[cfg(test)]
#[test]
fn pruning_case_replays_the_same_bounded_records_backward_then_forward_without_disk_fallback() {
    let mut data = &[1u8, 2, 3][..];
    let mut reader = (&mut data as &mut dyn Read).take(3);
    assert!(Records::new(4, 1, reader.limit()).is_err());
    assert!(read_record(&mut reader, 4).is_err());
    let mut frames = Records::new(2, 1, reader.limit()).unwrap();
    frames.push(&mut reader, 1).unwrap();
    frames.push(&mut reader, 2).unwrap();
    assert!(frames.push(&mut reader, 1).is_err());
    let read = |limit| frames.with_record(Digest([0; 64]), limit, |r| r.to_vec());
    assert!(read(1).is_err());
    for bytes in [vec![2, 3], vec![1], vec![1], vec![2, 3]] {
        assert_eq!(read(2).unwrap(), bytes);
    }
    assert!(read(2).is_err());
}

#[cfg(test)]
#[test]
fn legacy_snapshot_reacquires_only_missing_originals_and_preserves_local_failures() {
    use kaspa_database::prelude::DbKey;
    let absent = || StoreError::KeyNotFound(DbKey::new(&[1], [2; 64]));
    let from_case = case_read_error(CaseJournalChainErrorV2::Source(absent()));
    assert_eq!(from_case.kind(), ErrorKind::WouldBlock);
    assert_eq!(local_journal_error(from_case).kind(), ErrorKind::NotFound);
    assert_eq!(local_journal_error(reader_store_io_error(absent())).kind(), ErrorKind::NotFound);
    let busy = reader_store_io_error(StoreError::LocalResourceUnavailable("quota".into()));
    assert_eq!(local_journal_error(busy).kind(), ErrorKind::WouldBlock);
    assert_eq!(local_journal_error(invalid("control")).kind(), ErrorKind::InvalidData);
}

#[cfg(test)]
#[test]
fn snapshot_case_distinguishes_an_incomplete_prefix_from_a_truncated_local_file() {
    let mut bytes = &[1u8, 2, 3][..];
    for n in 0..4 {
        let mut short = (&mut bytes as &mut dyn Read).take(n);
        assert_eq!(case_size(&mut short).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(short.limit(), n);
    }
    let mut damaged = (&mut bytes as &mut dyn Read).take(4);
    assert_eq!(case_size(&mut damaged).unwrap_err().kind(), ErrorKind::UnexpectedEof);
}

#[cfg(test)]
#[test]
fn pruning_replay_charges_open_both_passes_and_one_worker_before_case_bytes() {
    use crate::model::stores::palw_state_v2::assignment_journal::AssignmentJournalReadReportV2 as Report;
    let open = 100u64;
    let metadata = 10u64;
    assert_eq!(Report::work_for(open, 0), Some(400));
    let spent = Report::work_for(open + 2 * metadata, 32).unwrap();
    assert_eq!(spent, 512);
    assert_eq!(Report::work_for(u64::MAX, 0), None);
    assert_eq!(case_bytes(606 - spent, 100, 2).unwrap(), 10);
    assert_eq!(case_bytes(605 - spent, 100, 2).unwrap(), 9);
    assert_eq!(case_bytes(606 - spent, 93, 2).unwrap(), 9);
    // Whole journal bytes leave up to eight more units for receipt indexing.
    assert_eq!(case_work(606 - spent, 93, 2).unwrap() - 9 * CASE_WORK_PER_BYTE, 8);
    assert_eq!(case_bytes(3, 100, 2).unwrap_err().kind(), ErrorKind::WouldBlock);
}
