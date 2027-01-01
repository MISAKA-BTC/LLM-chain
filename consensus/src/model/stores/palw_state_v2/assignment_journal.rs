//! Immutable assignment material in the actual PALW RocksDB. The current
//! rooted aux151 head selects history; orphan bytes cannot establish ancestry,
//! successful replay, a lock, computation or credit. Same-batch state undo is
//! owned by the ordinary native writer; raw material survives a reorg.
use super::{DbPalwStateV2Store, NativeStoreWriteTicketV1, native_writer_is_strict_v1};
use kaspa_consensus_core::{
    palw_native_resource_v1::{actual_hard_database_quota_v1, reserve_native_requests_v1},
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
    palw_positive_court_v2::coordinator::assignment_body::{AssignmentBodyLimitsV2, AssignmentBodySummaryV2, scan_assignment_body_v2},
    palw_state_v2::{AssignmentControlBoundaryV2, PalwDeltaEntryV2, PalwStateDeltaV2},
};
use kaspa_database::{
    prelude::{DbKey, StoreError, StoreResult},
    registry::DatabaseStorePrefixes,
};
use misaka_palw_positive_contract::{
    assignment::journal::*,
    identity::Digest,
    native::{KERNEL_AUX_TABLE, NativeRowKey},
    rows::{MAX_NATIVE_KEY_BYTES, MAX_NATIVE_ROW_BYTES, NativeRowBody, NativeRowValue},
};
use rocksdb::WriteBatch;
use std::mem::size_of;
mod payments;
pub(crate) use payments::{PaymentOrder, Payments};
pub(crate) mod terminal;
pub(crate) mod snapshot;
const ASSIGNMENT_JOURNAL_SUFFIX: u8 = 0x4b;
// Read only the native typed envelope. This check runs before publication
// and before the first visitor callback. It never certifies performance.
pub(crate) fn metadata(
    view: &AssignmentJournalRecordViewV2<'_>,
) -> StoreResult<Option<(AssignmentControlBoundaryV2, AssignmentMetadataReceiptV2)>> {
    if view.header().kind != AssignmentJournalEventKindV2::MetadataReceipt {
        return Ok(None);
    }
    AssignmentControlBoundaryV2::metadata_from_record_data_v2(view, view.payload().len() as u64)
        .map(Some)
        .map_err(|_| corrupt("invalid native metadata receipt boundary"))
}

// A selected header hash also commits to the bytes of the control.
// Reopen their subject independently before exposing any forward event.
// Open itself is checked against the accepted material by the cold owner.
fn retained_control(
    view: &AssignmentJournalRecordViewV2<'_>,
    payments: &mut Payments<'_>,
    read: impl FnMut(NativeRowKey) -> Option<NativeRowBody>,
) -> StoreResult<Option<u64>> {
    let h = view.header();
    if matches!(h.kind, AssignmentJournalEventKindV2::Open | AssignmentJournalEventKindV2::MetadataReceipt) {
        return Ok(None);
    }
    let (_, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(view, u64::from(h.payload_bytes))
        .map_err(|_| corrupt("assignment control envelope or operation differs"))?;
    if h.kind == AssignmentJournalEventKindV2::JoinProver {
        return payments.retained_join(&h, body, read).map(Some);
    } else if h.kind == AssignmentJournalEventKindV2::Settlement {
        payments.check(&h, body)?;
    } else if matches!(h.kind, AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire) {
        payments.check_close(&view.frame(), body)?;
    } else if h.kind == AssignmentJournalEventKindV2::BindResult {
        payments.check_bind(&h, body, read)?;
    } else {
        return Err(corrupt("unexpected Assignment control"));
    }
    Ok(None)
}

/// Use the same selected rows for live continuation, cold recovery and
/// snapshot export. This is separate from validating the actual transaction
/// and the pre-event writes, which cannot rule out extra or missing tip rows.
pub(crate) fn retained_event(
    view: &AssignmentJournalRecordViewV2<'_>,
    payments: &mut Payments<'_>,
    aux: &kaspa_consensus_core::palw_positive_rows_v2::restore::PositiveAuxRowsV2,
    quote: Option<(&AssignmentAdmissionMaterialV2, &mut u64)>,
) -> StoreResult<(Option<u64>, Option<(AssignmentControlBoundaryV2, AssignmentMetadataReceiptV2)>)> {
    if let Some((boundary, receipt)) = metadata(view)? {
        let duration = payments.check_metadata_payment(&view.frame(), &receipt)?;
        if let Some((material, left)) = quote {
            *left = material
                .remaining_source_metadata_work_v2(&receipt, *left, duration)
                .ok_or_else(|| corrupt("metadata exceeds the source reservation, original tariff or shared work limit"))?;
        }
        return Ok((None, Some((boundary, receipt))));
    }
    let personal = retained_control(view, payments, |key| {
        let k = key.encode();
        decode(&k, aux.get(&(KERNEL_AUX_TABLE, k.clone()))?).ok()
    })?;
    Ok((personal, None))
}

// Export and restore walk in opposite directions. Only the immediately
// preceding Open/Join can back an admission. No body copies or second
// funding lookup, even if the selected tip has advanced beyond payment.
pub(crate) struct AdmissionSource {
    boundary: AssignmentControlBoundaryV2,
    summary: AssignmentBodySummaryV2,
    personal: Option<u64>,
}
impl AdmissionSource {
    pub(crate) fn read(
        material: &AssignmentAdmissionMaterialV2,
        view: &AssignmentJournalRecordViewV2<'_>,
        personal: Option<u64>,
    ) -> StoreResult<Self> {
        let (boundary, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(view, view.payload().len() as u64)
            .map_err(|_| corrupt("metadata source envelope"))?;
        let limits =
            AssignmentBodyLimitsV2::from_policy(&material.assignment_policy).map_err(|_| corrupt("original admission policy"))?;
        let summary = scan_assignment_body_v2(body, limits).map_err(|_| corrupt("metadata source body"))?;
        Ok(Self { boundary, summary, personal })
    }

    pub(crate) fn check(
        &self,
        material: &AssignmentAdmissionMaterialV2,
        parent: &AssignmentJournalHeaderV2,
        child: &AssignmentJournalHeaderV2,
        boundary: &AssignmentControlBoundaryV2,
        receipt: &AssignmentMetadataReceiptV2,
    ) -> StoreResult<()> {
        boundary
            .check_admission_pair_v2(child, receipt, parent, &self.boundary, self.summary.canonical_bytes)
            .map_err(|_| corrupt("metadata differs from original inputs"))?;
        material
            .check_retained_admission_v2(receipt, &self.summary, self.personal)
            .ok_or_else(|| corrupt("metadata fee or work differs from original admission"))
    }
}

fn admission_inputs(
    header: &AssignmentJournalHeaderV2,
    boundary: &AssignmentControlBoundaryV2,
    receipt: &AssignmentMetadataReceiptV2,
    previous: &AssignmentJournalRecordViewV2<'_>,
) -> StoreResult<()> {
    boundary.check_admission_inputs_v2(header, receipt, previous).map_err(|_| corrupt("inconsistent metadata admission parent or inputs"))
}

fn key(id: Digest) -> [u8; 66] {
    let mut k = [0; 66];
    k[0] = u8::from(DatabaseStorePrefixes::PalwStateV2Tip);
    k[1] = ASSIGNMENT_JOURNAL_SUFFIX;
    k[2..].copy_from_slice(&id.0);
    k
}
fn corrupt(s: &str) -> StoreError {
    StoreError::DataInconsistency(format!("assignment journal: {s}"))
}
fn capacity(s: &str) -> StoreError {
    StoreError::LocalResourceUnavailable(format!("assignment journal: {s}"))
}
fn add(a: u64, b: u64) -> StoreResult<u64> {
    a.checked_add(b).ok_or_else(|| capacity("sum overflow"))
}
fn mul(a: u64, b: u64) -> StoreResult<u64> {
    a.checked_mul(b).ok_or_else(|| capacity("product overflow"))
}
fn bound(a: u64, b: u64) -> StoreResult<u64> {
    if a > b { Err(capacity("finite budget exceeded")) } else { Ok(a) }
}
fn varint(mut n: u64) -> u64 {
    let mut v = 1;
    while n >= 128 {
        n >>= 7;
        v += 1;
    }
    v
}
fn put_bytes(n: u64) -> StoreResult<u64> {
    bound(n, u32::MAX as u64)?;
    add(68 + varint(n), n)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentJournalStoreLimitsV2 {
    pub max_records: u64,
    pub max_delta_entries: u64,
    pub max_record_bytes: u64,
    pub max_total_raw_bytes: u64,
    pub max_work: u64,
    pub max_retained_bytes: u64,
    pub max_batch_bytes: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentJournalStoreQuoteV2 {
    pub records: u64,
    pub raw_bytes: u64,
    pub predecessor_read_bound: u64,
    pub work_bound: u64,
    pub retained_bytes: u64,
    pub batch_added_bytes: u64,
    pub total_batch_bytes: u64,
}
fn decode(key: &[u8], value: &[u8]) -> StoreResult<NativeRowBody> {
    NativeRowValue::decode(key, value).map(|r| r.body).map_err(|_| corrupt("malformed aux151 key/value"))
}
impl DbPalwStateV2Store {
    /// Production typed outcome entry. Limits below are checked allocation
    /// bounds over the actual retained writer output and exact current batch,
    /// not a caller's funding/credit permission or a replacement policy.
    pub fn stage_positive_assignment_material_outcome_v2(
        &mut self,
        batch: &mut WriteBatch,
        delta: &PalwStateDeltaV2,
        outcome: &kaspa_consensus_core::palw_state_v2::PositiveAssignmentMaterialOutcomeV2,
    ) -> StoreResult<Option<(AssignmentJournalStoreQuoteV2, NativeStoreWriteTicketV1)>> {
        // The batch and typed native outcome can travel separately until
        // this point. Recheck each accepted debit interval in forward order
        // before the first put, including absence of orphan payment markers.
        outcome
            .check_assignment_payment_batch_v2(delta)
            .map_err(|_| corrupt("staged Assignment payments differ from the accepted native transition"))?;
        if outcome.records().is_empty() {
            for entry in &delta.entries {
                let PalwDeltaEntryV2::KernelRouteRow { table, key, new: Some(_), .. } = entry else {
                    continue;
                };
                if *table == KERNEL_AUX_TABLE && matches!(key.get(4), Some(10 | 12 | 13 | 14 | 15 | 16 | 17 | 18)) {
                    return Err(corrupt("new Assignment mutation has no retained transition material outcome"));
                }
            }
            return Ok(None);
        }
        let count = outcome.records().len() as u64;
        let references = mul(count, 2 * size_of::<&[u8]>() as u64)?;
        let _refs_lease = reserve_native_requests_v1(references).map_err(|e| capacity(&e.to_string()))?;
        let mut refs = Vec::new();
        refs.try_reserve_exact(count as usize).map_err(|_| capacity("typed outcome references"))?;
        let mut raw = 0;
        let mut added = 0;
        let mut record_cap = 0;
        for record in outcome.records() {
            raw = add(raw, record.raw().len() as u64)?;
            added = add(added, put_bytes(record.raw().len() as u64)?)?;
            record_cap = record_cap.max(record.max_record_bytes());
            refs.push(record.raw());
        }
        let mut heads = 0;
        let mut rows = 0;
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry else {
                continue;
            };
            if *table != KERNEL_AUX_TABLE {
                continue;
            }
            if key.get(4) == Some(&16) {
                heads = add(heads, 1)?;
            }
            for value in [old, new].into_iter().flatten() {
                rows = add(rows, add(key.len() as u64, value.len() as u64)?)?;
            }
        }
        let predecessor = mul(heads, record_cap)?;
        let total_raw = add(raw, predecessor)?;
        let work = add(mul(total_raw, 2)?, mul(mul(add(count, 1)?, rows)?, 4)?)?;
        let batch_bytes = add(batch.size_in_bytes() as u64, added)?;
        let scratch =
            (MAX_NATIVE_ROW_BYTES + MAX_NATIVE_KEY_BYTES + 8 * size_of::<NativeRowValue>() + 2 * size_of::<NativeRowKey>()) as u64;
        let retained = add(
            add(add(total_raw, rows)?, add(batch_bytes, scratch)?)?,
            mul(count, size_of::<AssignmentJournalRecordViewV2<'_>>() as u64)?,
        )?;
        let limits = AssignmentJournalStoreLimitsV2 {
            max_records: count,
            max_delta_entries: delta.entries.len() as u64,
            max_record_bytes: record_cap,
            max_total_raw_bytes: total_raw,
            max_work: work,
            max_retained_bytes: retained,
            max_batch_bytes: batch_bytes,
        };
        self.stage_positive_assignment_journal_batch_v2(batch, delta, &refs, limits).map(Some)
    }
    /// Hold the native write guard through this staging and the batch commit.
    /// All reads, limits and checks finish before this function touches batch.
    /// Actual provenance is independently checked by the private native reader.
    pub fn stage_positive_assignment_journal_batch_v2(
        &mut self,
        batch: &mut WriteBatch,
        delta: &PalwStateDeltaV2,
        records: &[&[u8]],
        limits: AssignmentJournalStoreLimitsV2,
    ) -> StoreResult<(AssignmentJournalStoreQuoteV2, NativeStoreWriteTicketV1)> {
        if [
            limits.max_records,
            limits.max_delta_entries,
            limits.max_record_bytes,
            limits.max_total_raw_bytes,
            limits.max_work,
            limits.max_retained_bytes,
            limits.max_batch_bytes,
        ]
        .into_iter()
        .any(|n| n == 0 || n == u64::MAX)
        {
            return Err(capacity("limits must be explicit finite nonzero"));
        }
        bound(records.len() as u64, limits.max_records)?;
        bound(delta.entries.len() as u64, limits.max_delta_entries)?;
        let mut raw_bytes = 0;
        let mut added = 0;
        let mut row_bytes = 0;
        let mut heads = 0;
        for raw in records {
            bound(raw.len() as u64, limits.max_record_bytes)?;
            raw_bytes = add(raw_bytes, raw.len() as u64)?;
            added = add(added, put_bytes(raw.len() as u64)?)?;
        }
        for entry in &delta.entries {
            if let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry {
                if *table != KERNEL_AUX_TABLE {
                    continue;
                }
                bound(key.len() as u64, MAX_NATIVE_KEY_BYTES as u64)?;
                if key.get(4) == Some(&16) {
                    heads = add(heads, 1)?;
                }
                for bytes in [old, new].into_iter().flatten() {
                    bound(bytes.len() as u64, MAX_NATIVE_ROW_BYTES as u64)?;
                    row_bytes = add(row_bytes, add(key.len() as u64, bytes.len() as u64)?)?;
                }
            }
        }
        let predecessor = mul(heads, limits.max_record_bytes)?;
        bound(add(raw_bytes, predecessor)?, limits.max_total_raw_bytes)?;
        // Explicitly reserve bounded nested delta matching and all raw hashes.
        let work = add(mul(add(raw_bytes, predecessor)?, 2)?, mul(mul(add(records.len() as u64, 1)?, row_bytes)?, 4)?)?;
        bound(work, limits.max_work)?;
        let total_batch = bound(add(batch.size_in_bytes() as u64, added)?, limits.max_batch_bytes)?;
        let scratch =
            (MAX_NATIVE_ROW_BYTES + MAX_NATIVE_KEY_BYTES + 8 * size_of::<NativeRowValue>() + 2 * size_of::<NativeRowKey>()) as u64;
        let retained = bound(
            add(
                add(add(raw_bytes, predecessor)?, row_bytes)?,
                add(add(total_batch, scratch)?, mul(records.len() as u64, size_of::<AssignmentJournalRecordViewV2<'_>>() as u64)?)?,
            )?,
            limits.max_retained_bytes,
        )?;
        let lease = if native_writer_is_strict_v1() {
            reserve_native_requests_v1(retained).map_err(|e| capacity(&e.to_string()))?
        } else {
            None
        };
        if native_writer_is_strict_v1() {
            let path = self.db.native_single_directory_quota_path_v1().ok_or_else(|| capacity("database quota provenance missing"))?;
            let quota = actual_hard_database_quota_v1(path).map_err(|e| capacity(&e.to_string()))?;
            bound(mul(added, 2)?, quota.headroom_bytes())?;
        }
        let mut views = Vec::new();
        views.try_reserve_exact(records.len()).map_err(|_| capacity("record metadata"))?;
        if views.capacity() > records.len() {
            return Err(capacity("record metadata capacity exceeded reservation"));
        }
        for &raw in records {
            views.push(
                AssignmentJournalRecordViewV2::decode(raw, limits.max_record_bytes)
                    .map_err(|_| corrupt("invalid bounded literal record"))?,
            );
        }
        for (i, view) in views.iter().enumerate() {
            let frame = view.frame();
            let header = view.header();
            let id = header.id();
            let receipt = metadata(view)?;
            let admission = receipt.filter(|(_, r)| r.purpose == AssignmentMetadataPurposeV2::Admission);
            if views[..i]
                .iter()
                .any(|v| v.header().id() == id || (v.header().assignment == header.assignment && v.header().ordinal == header.ordinal))
            {
                return Err(corrupt("duplicate immutable frame"));
            }
            if let Some((boundary, r)) = receipt {
                boundary.check_metadata_delta_v2(&frame, &r, delta)
                    .map_err(|_| corrupt("metadata differs from executed Assignment/frame/head"))?;
            }
            // Keep borrowed images in the existing bounded walk. A receipt
            // may not replace both sides of a CAS after an in-batch Open or
            // Join, even if its own worker and head are self-consistent.
            let mut prior_assignment = None;
            let mut prior_head = None;
            let mut matched_frame = false;
            let mut matched_head = false;
            let mut matched_assignment = false;
            for (index, entry) in delta.entries.iter().enumerate() {
                let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry else { continue };
                if *table != KERNEL_AUX_TABLE {
                    continue;
                }
                if key == &(NativeRowKey::AssignmentJournalFrame { assignment: header.assignment, ordinal: header.ordinal }).encode() {
                    if matched_frame || old.is_some() {
                        return Err(corrupt("frame overwrite/repeated delta"));
                    }
                    let Some(bytes) = new else { return Err(corrupt("frame deleted")) };
                    if decode(key, bytes)? != NativeRowBody::AssignmentJournalFrame(frame) {
                        return Err(corrupt("frame differs from literal material"));
                    }
                    matched_frame = true;
                }
                if key == &NativeRowKey::AssignmentJournalHead(header.assignment).encode() {
                    let Some(bytes) = new else { return Err(corrupt("head deleted")) };
                    if receipt.is_some() {
                        if prior_head.is_some() && prior_head != old.as_deref() {
                            return Err(corrupt("discontinuous in-batch metadata head"));
                        }
                        prior_head = Some(bytes.as_slice());
                    }
                    let NativeRowBody::AssignmentJournalHead(next) = decode(key, bytes)? else { return Err(corrupt("head kind")) };
                    if next.next_ordinal != header.ordinal + 1 {
                        continue;
                    }
                    if matched_head {
                        return Err(corrupt("repeated head target"));
                    }
                    let prior = match old {
                        None => None,
                        Some(bytes) => match decode(key, bytes)? {
                            NativeRowBody::AssignmentJournalHead(h) => Some(h),
                            _ => return Err(corrupt("old head kind")),
                        },
                    };
                    if frame.append_to(prior.as_ref(), next.retention_until_daa).map_err(|_| corrupt("stale/discontinuous head"))?
                        != next
                    {
                        return Err(corrupt("head differs from frame"));
                    }
                    if let Some(prior) = prior {
                        if let Some((boundary, registration)) = admission {
                            // Opening the account and recording its admission
                            // are one transaction. Orphan DB bytes cannot
                            // supply the first half of this batch.
                            let parent = views[..i].last().ok_or_else(|| corrupt("missing same-batch admission"))?;
                            if parent.header().id() != prior.last_frame {
                                return Err(corrupt("wrong same-batch admission"));
                            }
                            admission_inputs(&header, &boundary, &registration, parent)?;
                        }
                        if let Some(pre) = views.iter().find(|v| v.header().id() == prior.last_frame) {
                            if pre.header().assignment != prior.assignment
                                || pre.header().ordinal + 1 != prior.next_ordinal
                                || pre.header().origin != prior.origin
                            {
                                return Err(corrupt("in-batch predecessor differs"));
                            }
                        } else {
                            self.with_positive_assignment_journal_record_v2(prior.last_frame, limits.max_record_bytes, |raw| {
                                let pre = AssignmentJournalRecordViewV2::decode(raw, limits.max_record_bytes)
                                    .map_err(|_| corrupt("stored predecessor malformed"))?;
                                if pre.header().id() != prior.last_frame
                                    || pre.header().assignment != prior.assignment
                                    || pre.header().ordinal + 1 != prior.next_ordinal
                                    || pre.header().origin != prior.origin
                                {
                                    return Err(corrupt("stored predecessor differs"));
                                }
                                Ok(())
                            })??;
                        }
                    }
                    matched_head = true;
                }
                if key == &NativeRowKey::Assignment(header.assignment).encode() {
                    let Some(bytes) = new else {
                        if receipt.is_some() {
                            return Err(corrupt("metadata Assignment deleted"));
                        }
                        continue;
                    };
                    if receipt.is_some() && prior_assignment.is_some() && prior_assignment != old.as_deref() {
                        return Err(corrupt("discontinuous in-batch metadata Assignment"));
                    }
                    let NativeRowBody::Assignment(a) = decode(key, bytes)? else { return Err(corrupt("assignment kind")) };
                    if a.last_event == header.origin {
                        if let Some((boundary, _)) = receipt {
                            if usize::try_from(boundary.before_delta_end).ok() != Some(index)
                                || matched_assignment || matched_frame || matched_head
                                || (admission.is_some() && prior_assignment.is_none())
                            {
                                return Err(corrupt("missing or discontinuous metadata predecessor"));
                            }
                        }
                        matched_assignment = true;
                    }
                    prior_assignment = Some(bytes.as_slice());
                }
            }
            if !matched_frame || !matched_head || !matched_assignment {
                return Err(corrupt("raw frame missing atomic frame/head/assignment transition"));
            }
            if let Some(bytes) = self.db.get_pinned(key(id))?
                && bytes.as_ref() != records[i]
            {
                return Err(corrupt("content address has different bytes"));
            }
        }
        // Conversely, a new head/frame cannot escape literal retention.
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old: _, new: Some(bytes) } = entry else { continue };
            if *table != KERNEL_AUX_TABLE {
                continue;
            }
            match decode(key, bytes)? {
                NativeRowBody::AssignmentJournalFrame(f) if !views.iter().any(|v| v.frame() == f) => {
                    return Err(corrupt("frame has no literal record"));
                }
                NativeRowBody::AssignmentJournalHead(h) if !views.iter().any(|v| v.header().id() == h.last_frame) => {
                    return Err(corrupt("head has no literal record"));
                }
                _ => {}
            }
        }
        let quote = AssignmentJournalStoreQuoteV2 {
            records: records.len() as u64,
            raw_bytes,
            predecessor_read_bound: predecessor,
            work_bound: work,
            retained_bytes: retained,
            batch_added_bytes: added,
            total_batch_bytes: total_batch,
        };
        // No fallible operations after the first put.
        for (view, raw) in views.iter().zip(records) {
            batch.put(key(view.header().id()), raw);
        }
        debug_assert_eq!(batch.size_in_bytes() as u64, total_batch);
        Ok((quote, NativeStoreWriteTicketV1 { _lease: lease }))
    }
    /// Real pinned DB bytes, bounded before borrowing; never an active-head or
    /// accepted-lineage capability. Native recovery rechecks selected state.
    pub fn with_positive_assignment_journal_record_v2<T>(
        &self,
        id: Digest,
        max_bytes: u64,
        visit: impl FnOnce(&[u8]) -> T,
    ) -> StoreResult<T> {
        if max_bytes == 0 || max_bytes == u64::MAX {
            return Err(capacity("nonfinite read limit"));
        }
        let k = key(id);
        let bytes = self.db.get_pinned(k)?.ok_or_else(|| StoreError::KeyNotFound(DbKey::new(&k[..2], id.0)))?;
        bound(bytes.len() as u64, max_bytes)?;
        Ok(visit(&bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentJournalReadLimitsV2 {
    pub max_frames: u64,
    pub max_record_bytes: u64,
    pub max_total_raw_bytes: u64,
    pub max_work: u64,
    pub max_heap_bytes: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentJournalReadReportV2 {
    pub frames: u64,
    pub raw_bytes: u64,
    /// Journal authentication including the ordered receipt comparisons.
    pub hash_work: u64,
}
impl AssignmentJournalReadReportV2 {
    /// Both sender and reader reserve both identity domains on both passes.
    /// Metadata additionally prices the original worker once per Assignment.
    pub(crate) fn work_for(bytes: u64, worker_bytes: usize) -> Option<u64> {
        bytes.checked_mul(4)?.checked_add(worker_bytes as u64)
    }
}

impl DbPalwStateV2Store {
    /// Visit actual persisted bytes selected by the supplied CURRENT rooted
    /// state, in event order. This is data-integrity/availability diagnostics;
    /// the private native session must additionally authenticate its state
    /// generation, accepted ancestry, full literal bodies/signatures, funds and
    /// reservations. This return type cannot become recovered-credit authority.
    pub fn visit_positive_assignment_journal_v2(
        &self,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        assignment: misaka_palw_positive_contract::assignment::AssignmentId,
        limits: AssignmentJournalReadLimitsV2,
        mut visit: impl FnMut(AssignmentJournalHeaderV2, &[u8]) -> StoreResult<()>,
    ) -> StoreResult<AssignmentJournalReadReportV2> {
        self.visit_selected_assignment_journal_v2(state, assignment, limits, None, None, |_, header, raw| {
            visit(header, &raw[ASSIGNMENT_JOURNAL_HEADER_BYTES_V2..])
        })
    }

    // Incoming bytes are private until both passes and the enclosing
    // snapshot import succeed. Never splice a missing peer frame from disk.
    fn with_selected_frame_v2<T>(
        &self,
        incoming: Option<(&[u8], &[Vec<u8>])>,
        ordinal: usize,
        id: Digest,
        maximum: u64,
        visit: impl FnOnce(&[u8]) -> T,
    ) -> StoreResult<T> {
        if let Some((first, frames)) = incoming {
            let raw = if ordinal == 0 {
                first
            } else {
                frames.get(ordinal - 1).ok_or_else(|| corrupt("snapshot frame ordinal"))?.as_slice()
            };
            bound(raw.len() as u64, maximum)?;
            return Ok(visit(raw));
        }
        self.with_positive_assignment_journal_record_v2(id, maximum, visit)
    }

    /// The cold reader already pinned and decoded ordinal zero to obtain its
    /// own limits. Reuse that read on the backwalk, then reread it in order.
    pub(crate) fn visit_selected_assignment_journal_v2(
        &self,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        assignment: misaka_palw_positive_contract::assignment::AssignmentId,
        limits: AssignmentJournalReadLimitsV2,
        open: Option<(&AssignmentJournalRecordViewV2<'_>, &AssignmentAdmissionMaterialV2)>,
        incoming: Option<(&[u8], &[Vec<u8>])>,
        mut visit: impl FnMut(Digest, AssignmentJournalHeaderV2, &[u8]) -> StoreResult<()>,
    ) -> StoreResult<AssignmentJournalReadReportV2> {
        if [limits.max_frames, limits.max_record_bytes, limits.max_total_raw_bytes, limits.max_work, limits.max_heap_bytes]
            .into_iter()
            .any(|n| n == 0 || n == u64::MAX)
        {
            return Err(capacity("read limits must be finite nonzero"));
        }
        let fixed_workspace =
            (8 * size_of::<NativeRowValue>() + 2 * size_of::<NativeRowKey>() + MAX_NATIVE_ROW_BYTES + MAX_NATIVE_KEY_BYTES) as u64;
        bound(fixed_workspace, limits.max_heap_bytes)?;
        let mut lease = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(fixed_workspace)
            .map_err(|e| capacity(&e.to_string()))?
            .ok_or_else(|| capacity("assignment read workspace unavailable"))?;
        let rows = kaspa_consensus_core::palw_positive_rows_v2::PositiveRowsV2::new(state).assignment(assignment).map_err(
            |error| match error {
                kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2::MissingKernelRoute
                | kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2::MissingRequiredRow => {
                    capacity("current rooted assignment/head unavailable")
                }
                _ => corrupt("current rooted assignment/head invalid"),
            },
        )?;
        let head = rows.journal;
        // Rooted frame sizes provide an exact byte bound before any literal
        // DB read. Reserve two complete passes and charge both hashes.
        let extent = kaspa_consensus_core::palw_positive_rows_v2::PositiveRowsV2::new(state)
            .assignment_journal_extent_v2(
                &head,
                rows.assignment.origin,
                limits.max_frames,
                limits.max_record_bytes,
                limits.max_total_raw_bytes / 2,
            )
            .map_err(|error| match error {
                kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2::Contract(
                    misaka_palw_positive_contract::ContractError::Budget,
                ) => capacity("rooted history extent exceeds reservation"),
                kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2::MissingRequiredRow => {
                    capacity("current rooted Assignment frame unavailable")
                }
                _ => corrupt("current rooted Assignment frame chain invalid"),
            })?;
        let raw_bound = mul(extent.record_bytes, 2)?;
        let work = |worker| {
            let total = AssignmentJournalReadReportV2::work_for(extent.record_bytes, worker)
                .ok_or_else(|| capacity("journal work overflow"))?;
            bound(total, limits.max_work)
        };
        let mut hash_work = work(0)?;
        let mut worker = None;
        let index = mul(head.next_ordinal, size_of::<Digest>() as u64)?;
        // The caller retains and deducts any separately pinned Open.
        let dynamic = add(index, extent.largest_record_bytes)?;
        let held = bound(add(dynamic, fixed_workspace)?, limits.max_heap_bytes)?;
        let aux = &state.kernel_route_state_v1().ok_or_else(|| capacity("missing assignment route"))?.aux;
        let mut payments = Payments::for_history(
            aux,
            &rows.assignment,
            limits.max_heap_bytes - held,
            limits.max_work - hash_work,
            PaymentOrder::Reopen,
            head.next_ordinal,
            open.map(|(_, material)| material),
        )?;
        let receipt_work = payments.work;
        lease.grow_pending_memory_v1(dynamic).map_err(|e| capacity(&e.to_string()))?;
        let count = usize::try_from(head.next_ordinal).map_err(|_| capacity("frame count address space"))?;
        if incoming.is_some_and(|(_, frames)| frames.len().checked_add(1) != Some(count)) {
            return Err(corrupt("snapshot frame count differs from head"));
        }
        let mut ids = Vec::new();
        ids.try_reserve_exact(count).map_err(|_| capacity("bounded frame index"))?;
        if ids.capacity() > count {
            return Err(capacity("frame index capacity exceeds reservation"));
        }
        lease.materialized_v1();
        let mut expected = head.last_frame;
        let mut pending_receipt: Option<(_, _, AssignmentMetadataReceiptV2)> = None;
        // This is original accepted work, not the current archive read
        // budget. The diagnostic visitor has no authenticated Open profile.
        let mut recorded = open.map_or(0, |(_, m)| m.custody.replay_work);
        let mut raw_bytes = 0;
        for ordinal in (0..head.next_ordinal).rev() {
            let mut check = |view: &AssignmentJournalRecordViewV2<'_>| {
                let bytes = add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64, view.payload().len() as u64)?;
                raw_bytes = add(raw_bytes, bound(bytes, extent.largest_record_bytes)?)?;
                let h = view.header();
                if h.id() != expected || h.assignment != assignment || h.ordinal != ordinal {
                    return Err(corrupt("persisted frame chain identity"));
                }
                let (personal, invoice) = retained_event(view, &mut payments, aux, open.map(|(_, m)| (m, &mut recorded)))?;
                if let Some((child, boundary, child_receipt)) = pending_receipt.take() {
                    let purpose = child_receipt.purpose;
                    if !AssignmentControlBoundaryV2::metadata_position_v2(purpose, &child, h.origin) {
                        return Err(corrupt("metadata purpose differs from selected predecessor"));
                    }
                    if purpose == AssignmentMetadataPurposeV2::Admission {
                        if let Some((_, material)) = open {
                            AdmissionSource::read(material, view, personal)?.check(material, &h, &child, &boundary, &child_receipt)?;
                        } else {
                            admission_inputs(&child, &boundary, &child_receipt, view)?;
                        }
                    }
                }
                if let Some((boundary, receipt)) = invoice {
                    if worker.is_none() {
                        hash_work = work(rows.assignment.worker_key.len())?;
                        bound(add(hash_work, receipt_work)?, limits.max_work)?;
                        worker = Some(misaka_palw_positive_contract::identity::principal(&rows.assignment.worker_key));
                    }
                    if Some(receipt.provider) != worker {
                        return Err(corrupt("persisted metadata provider differs from original worker"));
                    }
                    pending_receipt = Some((h, boundary, receipt));
                }
                Ok((h.previous, h.origin, h.kind))
            };
            let (previous, origin, kind) = if let Some((first, _)) = open.filter(|_| ordinal == 0) {
                check(first)?
            } else {
                self.with_selected_frame_v2(incoming, ordinal as usize, expected, extent.largest_record_bytes, |raw| {
                    let view = AssignmentJournalRecordViewV2::decode(raw, extent.largest_record_bytes)
                        .map_err(|_| corrupt("persisted frame identity/codec"))?;
                    check(&view)
                })??
            };
            if ordinal + 1 == head.next_ordinal && origin != head.origin {
                return Err(corrupt("current head origin differs"));
            }
            if ordinal == 0
                && (origin != rows.assignment.origin || kind != AssignmentJournalEventKindV2::Open || previous != Digest([0; 64]))
            {
                return Err(corrupt("initial accepted origin differs"));
            }
            ids.push(expected);
            expected = previous;
        }
        payments.finish()?;
        // Preserve the single shared work ceiling with the Case walk.
        hash_work = bound(add(hash_work, receipt_work)?, limits.max_work)?;
        if raw_bytes != extent.record_bytes {
            return Err(corrupt("literal history extent differs from rooted frames"));
        }
        for (ordinal, id) in ids.into_iter().rev().enumerate() {
            self.with_selected_frame_v2(incoming, ordinal, id, extent.largest_record_bytes, |raw| {
                raw_bytes = add(raw_bytes, raw.len() as u64)?;
                let view = AssignmentJournalRecordViewV2::decode(raw, extent.largest_record_bytes)
                    .map_err(|_| corrupt("persisted frame changed during read"))?;
                if view.header().id() != id {
                    return Err(corrupt("immutable frame identity changed"));
                }
                visit(id, view.header(), raw)
            })??;
        }
        if raw_bytes != raw_bound {
            return Err(corrupt("literal history extent differs from rooted frames"));
        }
        Ok(AssignmentJournalReadReportV2 { frames: head.next_ordinal, raw_bytes, hash_work })
    }
}
#[cfg(test)]
mod tests;
