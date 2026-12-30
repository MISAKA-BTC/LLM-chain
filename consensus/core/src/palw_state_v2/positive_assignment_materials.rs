//! Ephemeral accepted-material output, separate from canonical state/delta.
//! Only the native checkpoint writer creates records. It retains typed buffer
//! reservations until the processor stages the SAME delta and UTXO WriteBatch.
use super::*;
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, NativeRetainedV1};
use misaka_palw_positive_contract::{
    assignment::{
        journal::*,
        open_material::{AssignmentOpenLimitsV2, AssignmentOpenViewV2},
        rows::{AssignmentJournalFrameRow, AssignmentUseRow},
    },
    native::KERNEL_AUX_TABLE,
    rows::{NativeRowBody, NativeRowValue},
};

pub(super) mod metadata;

// Join locks capital, Cancel and Expire establish refund rights. Bind their exact
// writes to the batch too, without consuming a UTXO spend plan.
fn financial_control(kind: AssignmentJournalEventKindV2) -> bool {
    use AssignmentJournalEventKindV2 as Kind;
    matches!(kind, Kind::JoinProver | Kind::Cancel | Kind::Expire | Kind::Settlement)
}

/// Compare the literal control group at the native checkpoint and immediately
/// before persistence. Neither value is serialized or accepted as authority.
/// The original transaction and delta remain the recovery inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AcceptedControl {
    carrier: crate::TransactionHash,
    writes: [u8; 64],
}

impl AcceptedControl {
    fn project(tx: &crate::tx::Transaction, entries: &[PalwDeltaEntryV2]) -> Result<Self, PalwStateV2Error> {
        Ok(Self { carrier: crate::hashing::tx::hash(tx), writes: Self::ordered_writes(entries)? })
    }

    fn ordered_writes(entries: &[PalwDeltaEntryV2]) -> Result<[u8; 64], PalwStateV2Error> {
        let mut state = blake2b_simd::State::new();
        borsh::to_writer(&mut state, &entries).map_err(|_| PalwStateV2Error::DeltaMismatch("Assignment payment projection"))?;
        Ok(*state.finalize().as_array())
    }
}

pub struct PositiveAssignmentAcceptedMaterialV2 {
    header: AssignmentJournalHeaderV2,
    raw: Vec<u8>,
    max_record_bytes: u64,
    projection: Option<AcceptedControl>,
    pub(super) delta_end: usize,
}
impl PositiveAssignmentAcceptedMaterialV2 {
    // The previous Assignment may have been followed by unrelated native
    // work, including Case payments. Only this control's own interval is
    // evidence of its writes. The frame and its replacement head end it.
    fn control_entries<'a>(
        &self,
        view: &AssignmentJournalRecordViewV2<'_>,
        entries: &'a [PalwDeltaEntryV2],
        preceding_end: usize,
    ) -> Result<(AssignmentControlBoundaryV2, &'a [PalwDeltaEntryV2]), PalwStateV2Error> {
        let mismatch = || PalwStateV2Error::DeltaMismatch("Assignment control is not paired with its exact native writes");
        let payload_limit = self.max_record_bytes.checked_sub(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64).ok_or_else(mismatch)?;
        let (boundary, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(view, payload_limit).map_err(|_| mismatch())?;
        let start = usize::try_from(boundary.before_delta_end).map_err(|_| mismatch())?;
        let event = entries.get(start..self.delta_end).ok_or_else(mismatch)?;
        let [.., frame_entry, head_entry] = event else { return Err(mismatch()) };
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) } = frame_entry else {
            return Err(mismatch());
        };
        let frame = view.frame();
        if start < preceding_end || view.header() != self.header
            || NativeRowValue::decode(key, raw).map_err(|_| mismatch())?.body != NativeRowBody::AssignmentJournalFrame(frame)
        {
            return Err(mismatch());
        }
        super::positive_assignment_funds::settlement::check_frame_head(&frame,head_entry).map_err(|_| mismatch())?;
        if matches!(self.header.kind, AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire) && event.len() != 3 {
            return Err(mismatch());
        }
        if self.header.kind == AssignmentJournalEventKindV2::JoinProver {
            super::positive_assignment_funds::settlement::check_join_material(event, body, None)?;
        }
        if self.header.kind == AssignmentJournalEventKindV2::Settlement {
            super::positive_assignment_funds::settlement::receipts::posted(body, event, |_, _| Ok(()))?;
        }
        Ok((boundary, event))
    }

    pub fn header(&self) -> AssignmentJournalHeaderV2 {
        self.header
    }
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }
    pub fn max_record_bytes(&self) -> u64 {
        self.max_record_bytes
    }
}
#[derive(Default)]
pub struct PositiveAssignmentMaterialOutcomeV2 {
    pub(super) records: Vec<PositiveAssignmentAcceptedMaterialV2>,
    pub(super) case_records: Vec<PositiveCaseAcceptedMaterialV2>,
}
impl PositiveAssignmentMaterialOutcomeV2 {
    #[cfg(test)]
    pub(super) fn check_join_batch_fixture(
        tx: &crate::tx::Transaction,
        frame: AssignmentJournalFrameRow,
        payload: &[u8],
        delta: &PalwStateDeltaV2,
        repriced: &PalwStateDeltaV2,
    ) {
        let cap = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64 + payload.len() as u64;
        let record = PositiveAssignmentAcceptedMaterialV2 {
            header: frame.header,
            raw: encode_assignment_journal_record_v2(frame.header, payload, cap).unwrap(),
            max_record_bytes: cap,
            projection: Some(AcceptedControl::project(tx, &delta.entries).unwrap()),
            delta_end: delta.entries.len(),
        };
        let material = Self { records: vec![record], case_records: vec![] };
        material.validate_v2(&delta.entries).unwrap();
        material.check_utxo_settlements_v2(&delta.entries, &[]).unwrap();
        material.check_assignment_payment_batch_v2(delta).unwrap();
        assert!(Self::default().check_assignment_payment_batch_v2(delta).is_err());
        assert!(material.check_assignment_payment_batch_v2(repriced).is_err());
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty() && self.case_records.is_empty()
    }
    pub fn case_records(&self) -> &[PositiveCaseAcceptedMaterialV2] {
        &self.case_records
    }
    pub fn records(&self) -> &[PositiveAssignmentAcceptedMaterialV2] {
        &self.records
    }
    /// Empty old-path output only. It cannot satisfy staging of any new
    /// Assignment mutation; no nonempty record constructor is public.
    pub fn empty_retained_for_legacy_v2() -> NativeRetainedV1<Self> {
        Self::empty_retained_v2()
    }
    pub(crate) fn empty_retained_v2() -> NativeRetainedV1<Self> {
        NativeRetainedV1::from_owner_reserved_v1(Self { records: Vec::new(), case_records: Vec::new() }, None)
    }
    /// Compare independent UTXO acceptance with the actual native writes.
    /// This check only runs after the raw actions have derived and applied
    /// their own settlements against the executed prefix.
    pub(super) fn check_utxo_settlements_v2(
        &self,
        entries: &[PalwDeltaEntryV2],
        plans: &[crate::palw_positive_assignment_funds_v2::AssignmentSpendPlanV2],
    ) -> Result<(), PalwStateV2Error> {
        let mismatch = || PalwStateV2Error::DeltaMismatch("accepted Assignment UTXO spend and rooted settlement differ");
        let mut plans = plans.iter();
        let mut start = 0;
        for record in &self.records {
            let previous = std::mem::replace(&mut start, record.delta_end);
            if record.header.kind != AssignmentJournalEventKindV2::Settlement {
                continue;
            }
            let plan = plans.next().ok_or_else(mismatch)?;
            let view = AssignmentJournalRecordViewV2::decode(&record.raw, record.max_record_bytes).map_err(|_| mismatch())?;
            let expected = plan.accepted_funding_row_v2(&view.frame(), view.payload()).map_err(|_| mismatch())?;
            let (boundary, event) = record.control_entries(&view, entries, previous)?;
            let debit = plan.accepted_debit.ok_or_else(mismatch)?;
            let payment = record.projection.ok_or_else(mismatch)?;
            if !debit.matches_boundary(
                boundary.selected_parent,
                boundary.origin,
                boundary.populated_inputs,
                boundary.input_count,
                boundary.fee,
            ) || payment.carrier != debit.carrier_hash
                || payment.writes != AcceptedControl::ordered_writes(event)?
            {
                return Err(mismatch());
            }
            super::positive_assignment_funds::settlement::check_plan(event, plan, &expected, record.header.origin)?;
        }
        if plans.next().is_some() {
            return Err(mismatch());
        }
        Ok(())
    }

    /// The store receives these two values separately. Match both sides
    /// again before appending any literal to the UTXO batch, even if the
    /// fixed rows still encode a structurally valid payment of the same sum.
    pub fn check_assignment_payment_batch_v2(&self, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
        let mismatch = || PalwStateV2Error::DeltaMismatch("staged Assignment writes differ from accepted financial control");
        let mut records = self.records.iter().filter(|record| financial_control(record.header.kind));
        super::positive_assignment_funds::settlement::visit_financial_controls(delta, |first, end| {
            let record = records.next().ok_or_else(mismatch)?;
            let view = AssignmentJournalRecordViewV2::decode(&record.raw, record.max_record_bytes).map_err(|_| mismatch())?;
            let (boundary, event) = record.control_entries(&view, &delta.entries, first)?;
            if end != record.delta_end
                || usize::try_from(boundary.before_delta_end).ok() != Some(first)
                || record.projection.ok_or_else(mismatch)?.writes != AcceptedControl::ordered_writes(event)?
            {
                return Err(mismatch());
            }
            Ok(())
        })?;
        if records.next().is_some() {
            return Err(mismatch());
        }
        // The same store batch also carries CaseC debits. Their full
        // transaction lives in the Case journal, never the A frame.
        self.visit_case_payments(&delta.entries, |view, _, _| {
            let origin = view.header().origin;
            if origin.accepting_block.0 != delta.point.block.as_bytes()
                || origin.accepted_daa != delta.point.daa_score
                || origin.accepted_blue_score != delta.point.blue_score
            {
                return Err(mismatch());
            }
            Ok(())
        })
    }

    pub(super) fn check_case_source_utxo_settlements_v2(
        &self,
        entries: &[PalwDeltaEntryV2],
        spends: &[QualifiedCaseSourceSpendV2],
    ) -> Result<(), PalwStateV2Error> {
        let mismatch = || PalwStateV2Error::DeltaMismatch("accepted Case payment count differs from native writes");
        let mut spends = spends.iter();
        self.visit_case_payments(entries, |view, boundary, event| {
            spends.next().ok_or_else(mismatch)?.check_material_v2(view, boundary, event)
        })?;
        if spends.next().is_some() {
            return Err(mismatch());
        }
        Ok(())
    }

    fn visit_case_payments(
        &self,
        entries: &[PalwDeltaEntryV2],
        mut visit: impl FnMut(
            misaka_palw_positive_contract::journal::CaseJournalRecordView<'_>,
            &crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2,
            &[PalwDeltaEntryV2],
        ) -> Result<(), PalwStateV2Error>,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2;
        use misaka_palw_positive_contract::journal::{CaseJournalEventKind, CaseJournalRecordView};
        let mismatch = || PalwStateV2Error::DeltaMismatch("accepted Case payment boundary differs from native writes");
        let mut previous_end = 0;
        let mut records = self.case_records.iter().filter_map(|record| {
            let lower = std::mem::replace(&mut previous_end, record.delta_end);
            let h = record.header();
            (h.kind == CaseJournalEventKind::NativeTransaction && h.sequence != 1).then_some((lower, record))
        });
        super::positive_assignment_case::source::payments::visit_groups(entries, |first, end, event| {
            let (lower, record) = records.next().ok_or_else(mismatch)?;
            let view = CaseJournalRecordView::decode(record.raw(), record.limits()).map_err(|_| mismatch())?;
            if first < lower || end != record.delta_end || view.header() != record.header() || view.aux_count() != 1 {
                return Err(mismatch());
            }
            let aux = view.aux().next().ok_or_else(mismatch)?;
            let boundary = AssignmentCaseBoundaryV2::decode(aux.preimage()).map_err(|_| mismatch())?;
            if aux.material() != boundary.material()
                || usize::try_from(boundary.before_delta_end).ok() != Some(first)
                || record.payment_writes != Some(AcceptedControl::ordered_writes(event)?)
            {
                return Err(mismatch());
            }
            visit(view, &boundary, event)
        })?;
        if records.next().is_some() {
            return Err(mismatch());
        }
        Ok(())
    }

    pub(super) fn validate_v2(&self, entries: &[PalwDeltaEntryV2]) -> Result<(), PalwStateV2Error> {
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let mut previous = 0;
        for (index, record) in self.records.iter().enumerate() {
            let view = AssignmentJournalRecordViewV2::decode(&record.raw, record.max_record_bytes)
                .map_err(|_| failure("accepted Assignment material bytes changed"))?;
            if record.header.kind == AssignmentJournalEventKindV2::MetadataReceipt {
                let invalid = || failure("metadata receipt differs from accepted interval");
                let (boundary, receipt) = AssignmentControlBoundaryV2::metadata_from_record_data_v2(&view, view.payload().len() as u64)
                    .map_err(|_| invalid())?;
                let start = usize::try_from(boundary.before_delta_end).map_err(|_| invalid())?;
                if record.header != view.header() || start < previous || record.projection.is_some()
                    || boundary.check_metadata_writes_v2(&view.frame(), &receipt, entries)? != record.delta_end
                {
                    return Err(invalid());
                }
                if receipt.purpose == AssignmentMetadataPurposeV2::Admission {
                    let parent = self.records[..index].last().filter(|p| p.delta_end == start).ok_or_else(invalid)?;
                    let raw = AssignmentJournalRecordViewV2::decode(&parent.raw, parent.max_record_bytes).map_err(|_| invalid())?;
                    boundary.check_admission_inputs_v2(&record.header, &receipt, &raw)?;
                }
                previous = record.delta_end;
                continue;
            }
            let (_, event) = record.control_entries(&view, entries, previous)?;
            previous = record.delta_end;
            let mut assignment = false;
            for entry in event {
                let PalwDeltaEntryV2::KernelRouteRow { table, key, new: Some(bytes), .. } = entry else {
                    continue;
                };
                if *table != KERNEL_AUX_TABLE {
                    continue;
                }
                let row = NativeRowValue::decode(key, bytes).map_err(|_| failure("invalid aux151 material delta"))?;
                match row.body {
                    NativeRowBody::Assignment(a) if a.id() == record.header.assignment && a.last_event == record.header.origin => {
                        assignment = true
                    }
                    _ => {}
                }
            }
            if !assignment {
                return Err(failure("accepted Assignment material lacks atomic frame/head/Assignment delta"));
            }
        }
        // Every disjoint interval above owns exactly one Assignment,
        // frame and head. Metadata alone can share its parent's carrier.
        if self.records.windows(2).any(|w| {
            let (a, b) = (w[0].header.origin, w[1].header.origin);
            a.accepting_block != b.accepting_block || !crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2(a, b)
        }) {
            return Err(failure("Assignment materials are not in native order"));
        }
        validate_case_materials_v2(&self.case_records, &self.records, entries)?;
        Ok(())
    }
}
impl NativeHeapV1 for PositiveAssignmentAcceptedMaterialV2 {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        let Self { header, raw, max_record_bytes: _, projection: _, delta_end: _ } = self;
        header.native_heap_v1(path).add::<Self>(raw.native_heap_v1(path), path)
    }
}
impl NativeHeapV1 for PositiveAssignmentMaterialOutcomeV2 {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        let Self { records, case_records } = self;
        records.native_heap_v1(path).add::<Self>(case_records.native_heap_v1(path), path)
    }
}
impl TransitionBuilder<'_> {
    /// Reserves typed record slots before the first new operation. Exactly one
    /// accepted journal frame per raw action is supported by this profile.
    pub(super) fn reserve_assignment_material_slots_v2(&mut self, count: usize) -> Result<(), PalwStateV2Error> {
        if !self.assignment_materials.is_empty() || self.assignment_materials.capacity() != 0 {
            return Err(PalwStateV2Error::DeltaMismatch("Assignment material capacity already prepared"));
        }
        if count == 0 {
            return Ok(());
        }
        let slots = (count as u64)
            .checked_mul(2)
            .ok_or_else(|| PalwStateV2Error::NativeResource(NativeCoverageV1::overflow::<Self>("Assignment material slots")))?;
        let mut quote = native_writers::NativeWriteQuoteV1::new("accepted Assignment material slots");
        quote.exact::<PositiveAssignmentAcceptedMaterialV2>(slots)?;
        quote.exact::<PositiveAssignmentMaterialOutcomeV2>(1)?;
        quote.exact::<PositiveCaseAcceptedMaterialV2>(slots)?;
        self.admit_native_write_v1(quote)?;
        self.assignment_case_materials.try_reserve_exact(count).map_err(|_| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Self>(
                "accepted Case material slots",
                "allocation refused",
            ))
        })?;
        self.assignment_materials.try_reserve_exact(count).map_err(|_| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Self>(
                "accepted Assignment material slots",
                "allocation refused",
            ))
        })?;
        Ok(())
    }
    /// Must be called inside the same raw native checkpoint AFTER exact row,
    /// head and frame writes. Open supplies the actual immutable material and
    /// custody wrapper; every other event supplies its literal actual opbody.
    pub(super) fn emit_assignment_material_v2(
        &mut self,
        frame: &AssignmentJournalFrameRow,
        payload: &[u8],
        payload_cap: u64,
    ) -> Result<(), PalwStateV2Error> {
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let action = self.assignment_active_raw.as_ref().ok_or_else(|| failure("Assignment material has no active actual carrier"))?;
        if frame.header.origin != action.origin()
            || payload_cap == 0
            || payload_cap == u64::MAX
            || self.assignment_materials.len() == self.assignment_materials.capacity()
        {
            return Err(failure("Assignment material origin/capacity mismatch"));
        }
        let envelope =
            misaka_palw_positive_contract::assignment::control_material::AssignmentControlViewV2::decode(payload, payload_cap)
                .map_err(|_| failure("Assignment event lacks canonical native control envelope"))?;
        let boundary =
            AssignmentControlBoundaryV2::decode(envelope.boundary()).map_err(|_| failure("invalid native Assignment boundary"))?;
        let expected = self.current_assignment_control_boundary_v2(frame.header.assignment)?;
        if boundary != expected {
            return Err(failure("Assignment boundary differs from actual executed prefix"));
        }
        let inner = envelope.inner();
        let native = &action.transaction().payload[3..];
        if frame.header.kind == AssignmentJournalEventKindV2::Open {
            let open = AssignmentOpenViewV2::decode(inner, AssignmentOpenLimitsV2::within_payload(payload_cap))
                .map_err(|_| failure("invalid accepted Open material wrapper"))?;
            if open.native_body() != native {
                return Err(failure("Open material does not bind literal actual op8"));
            }
        } else if inner != native {
            return Err(failure("Assignment event material differs from literal actual opbody"));
        }
        frame.header.check_payload(payload, payload_cap).map_err(|_| failure("Assignment payload hash/shape changed"))?;
        if self.assignment_materials.iter().any(|r| r.header.id() == frame.header.id()) {
            return Err(failure("Assignment material emitted twice"));
        }
        let max_record_bytes = payload_cap
            .checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)
            .ok_or_else(|| failure("Assignment record cap overflow"))?;
        let projection = if financial_control(frame.header.kind) {
            let start = usize::try_from(boundary.before_delta_end).map_err(|_| failure("Assignment payment start overflow"))?;
            let event = self.entries.get(start..).ok_or_else(|| failure("Assignment payment interval absent"))?;
            if frame.header.kind == AssignmentJournalEventKindV2::JoinProver {
                super::positive_assignment_funds::settlement::check_join_material(event, inner, Some(action.transaction()))?;
            }
            Some(AcceptedControl::project(action.transaction(), event)?)
        } else {
            None
        };
        let size = (payload.len() as u64)
            .checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)
            .and_then(|n| n.checked_mul(2))
            .ok_or_else(|| failure("Assignment record buffer overflow"))?;
        let mut quote = native_writers::NativeWriteQuoteV1::new("accepted Assignment literal record");
        quote.exact::<u8>(size)?;
        self.admit_native_write_v1(quote)?;
        let raw = encode_assignment_journal_record_v2(frame.header, payload, max_record_bytes)
            .map_err(|_| failure("Assignment literal record encoding failed"))?;
        self.assignment_materials.push(PositiveAssignmentAcceptedMaterialV2 {
            header: frame.header,
            raw,
            max_record_bytes,
            projection,
            delta_end: self.entries.len(),
        });
        Ok(())
    }
}

#[cfg(test)]
pub(super) const ASSIGNED_CASE_FOLLOWUP_RECORD_OVERHEAD_V2: usize =
    misaka_palw_positive_contract::journal::CASE_JOURNAL_MIN_RECORD_BYTES
        + misaka_palw_positive_contract::journal::CASE_JOURNAL_AUX_MATERIAL_BYTES
        + 4
        + crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2;

pub(super) fn assigned_journal_limits(
    policy: &crate::config::params::PositiveCourtPolicyV2,
    max_aux_entries: u32,
) -> misaka_palw_positive_contract::journal::CaseJournalLimits {
    misaka_palw_positive_contract::journal::CaseJournalLimits {
        max_record_bytes: policy.max_case_journal_bytes,
        max_payload_bytes: policy.max_case_journal_bytes,
        max_aux_entries,
        max_aux_preimage_bytes: crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2 as u64,
        max_total_preimage_bytes: policy.max_case_journal_bytes,
        max_logical_heap_bytes: policy.max_case_heap_bytes,
    }
}

/// The candidate and the checkpoint writer price the same literal payload,
/// including its prefix boundary and every outstanding source obligation.
pub(super) fn check_case_append_v2(
    backing: &super::positive_assignment_backing::NativeCommittedAssignedCaseV2,
    reserve: &super::positive_assignment_case::AssignedSourceJournalReserveV2,
    payload_bytes: usize,
) -> Result<(u64, misaka_palw_positive_contract::journal::CaseJournalLimits, u64), PalwStateV2Error> {
    use crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2;
    let limits = assigned_journal_limits(&backing.material().positive_policy, 1);
    let quote = limits
        .quote_lengths(payload_bytes, std::iter::once(ASSIGNED_CASE_BOUNDARY_BYTES_V2))
        .map_err(|_| PalwStateV2Error::KernelRouteRefused("Case journal exceeds its original record or heap budget".into()))?;
    let sequence = backing.pin().head.sequence.checked_add(1).ok_or(PalwStateV2Error::DeltaMismatch("Case journal sequence"))?;
    let retained = backing
        .records()
        .iter()
        .try_fold(quote.record_bytes, |n, r| n.checked_add(r.raw().len() as u64))
        .ok_or(PalwStateV2Error::DeltaMismatch("Case journal cumulative extent"))?;
    reserve.check_journal_v2(backing.material(), sequence, retained)?;
    Ok((sequence, limits, quote.total_preimage_bytes))
}

pub(super) struct PreparedAssignedCaseJournalV2 {
    record: misaka_palw_positive_contract::journal::CaseJournalRecord,
    limits: misaka_palw_positive_contract::journal::CaseJournalLimits,
}

pub struct PositiveCaseAcceptedMaterialV2 {
    header: misaka_palw_positive_contract::journal::CaseJournalHeader,
    raw: Vec<u8>,
    limits: misaka_palw_positive_contract::journal::CaseJournalLimits,
    payment_writes: Option<[u8; 64]>,
    pub(super) delta_end: usize,
}
impl PositiveCaseAcceptedMaterialV2 {
    pub(super) fn after_append(
        record: &misaka_palw_positive_contract::journal::CaseJournalRecord,
        raw: Vec<u8>,
        limits: misaka_palw_positive_contract::journal::CaseJournalLimits,
        entries: &[PalwDeltaEntryV2],
    ) -> Result<Self, PalwStateV2Error> {
        use crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2;
        use misaka_palw_positive_contract::journal::CaseJournalEventKind;
        let header = record.header;
        let payment_writes = if header.kind == CaseJournalEventKind::NativeTransaction && header.sequence != 1 {
            let mismatch = || PalwStateV2Error::DeltaMismatch("Case payment has no exact native interval");
            let [aux] = record.aux.as_slice() else { return Err(mismatch()) };
            let boundary = AssignmentCaseBoundaryV2::decode(&aux.preimage).map_err(|_| mismatch())?;
            if boundary.case != header.case || boundary.origin != header.origin || boundary.material() != aux.material {
                return Err(mismatch());
            }
            let start = usize::try_from(boundary.before_delta_end).map_err(|_| mismatch())?;
            Some(AcceptedControl::ordered_writes(entries.get(start..).ok_or_else(mismatch)?)?)
        } else {
            None
        };
        Ok(Self { header, raw, limits, payment_writes, delta_end: entries.len() })
    }

    pub fn header(&self) -> misaka_palw_positive_contract::journal::CaseJournalHeader {
        self.header
    }
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }
    pub fn limits(&self) -> misaka_palw_positive_contract::journal::CaseJournalLimits {
        self.limits
    }
}
impl NativeHeapV1 for PositiveCaseAcceptedMaterialV2 {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        let Self { header, raw, limits: _, payment_writes: _, delta_end: _ } = self;
        header.native_heap_v1(path).add::<Self>(raw.native_heap_v1(path), path)
    }
}
fn validate_case_materials_v2(
    records: &[PositiveCaseAcceptedMaterialV2],
    assignment_records: &[PositiveAssignmentAcceptedMaterialV2],
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    use misaka_palw_positive_contract::journal::{CaseJournalEventKind, CaseJournalRecordView};
    let failure = |why| PalwStateV2Error::DeltaMismatch(why);
    let mut previous_case_end = 0;
    let mut source_unions = 0;
    let mut first_receipts = 0;
    let mut binds = assignment_records.iter().filter(|r| r.header.kind == AssignmentJournalEventKindV2::BindResult);
    let mut initial = 0;
    for record in records {
        let view = CaseJournalRecordView::decode(&record.raw, record.limits).map_err(|_| failure("accepted Case material changed"))?;
        if view.header() != record.header || record.delta_end > entries.len() || record.delta_end <= previous_case_end {
            return Err(failure("Case material header/watermark changed"));
        }
        if record.header.kind == CaseJournalEventKind::NativeBody
            && let Some(operation @ (3 | 4)) = view.payload().get(4).copied()
        {
            validate_source_case_material_v2(view, operation, &entries[..record.delta_end], previous_case_end)?;
            source_unions += 1;
            first_receipts += usize::from(operation == 4);
            previous_case_end = record.delta_end;
            continue;
        }
        let checkpoint_entries = &entries[previous_case_end..record.delta_end];
        previous_case_end = record.delta_end;
        let assigned_initial = record.header.kind == CaseJournalEventKind::NativeTransaction && record.header.sequence == 1;
        let mut consumed = None;
        let mut case = false;
        let mut head = false;
        for (offset, entry) in checkpoint_entries.iter().enumerate() {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(bytes) } = entry else {
                continue;
            };
            if *table != KERNEL_AUX_TABLE {
                continue;
            }
            match NativeRowValue::decode(key, bytes).map_err(|_| failure("invalid Case material delta"))?.body {
                NativeRowBody::Case(c)
                    if c.case == record.header.case
                        && c.result == record.header.result
                        && c.coverage.scope == record.header.scope
                        && c.last_event == record.header.origin =>
                {
                    case = true
                }
                NativeRowBody::JournalHead(h)
                    if offset + 1 == checkpoint_entries.len()
                        && h.case == record.header.case
                        && h.sequence == record.header.sequence
                        && h.previous == record.header.previous
                        && h.head == view.head()
                        && h.history == view.history() =>
                {
                    head = true
                }
                NativeRowBody::AssignmentUse(row)
                    if assigned_initial
                        && row.case == record.header.case
                        && row.result == record.header.result
                        && row.origin == record.header.origin =>
                {
                    if old.is_some() || consumed.replace(row).is_some() {
                        return Err(failure("initial Case must consume one new AssignmentUse"));
                    }
                }
                _ => {}
            }
        }
        if !case || !head {
            return Err(failure("Case material missing atomic Case/head mutation"));
        }
        if assigned_initial {
            let use_row = consumed.ok_or_else(|| failure("initial Case is missing its atomic AssignmentUse"))?;
            check_initial_case_bind_result_v2(view, &use_row, binds.next(), record.delta_end)?;
            initial += 1;
        }
    }
    if binds.next().is_some()
        || records.windows(2).any(|w| {
            let (a, b) = (w[0].header.origin, w[1].header.origin);
            a.accepting_block != b.accepting_block || !crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(a, b)
        })
    {
        return Err(failure("Case materials are missing or out of native order"));
    }
    // Each literal matched its own disjoint interval above. Census the
    // complete delta once to catch extra rows in gaps and after the last
    // checkpoint, without decoding every Case payload for every head.
    let (mut assignments, mut frames, mut assignment_heads) = (0, 0, 0);
    let (mut heads, mut uses, mut actual_unions, mut actual_first_receipts) = (0, 0, 0, 0);
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(bytes) } = entry else { continue };
        match NativeRowValue::decode(key, bytes).map_err(|_| failure("invalid aux151 material delta"))?.body {
            NativeRowBody::Assignment(_) => assignments += 1,
            NativeRowBody::AssignmentJournalFrame(_) => frames += 1,
            NativeRowBody::AssignmentJournalHead(_) => assignment_heads += 1,
            NativeRowBody::SourceUnion(_) => actual_unions += 1,
            NativeRowBody::ServiceReceipt(_) if old.is_none() => actual_first_receipts += 1,
            NativeRowBody::JournalHead(_) => heads += 1,
            NativeRowBody::AssignmentUse(_) => uses += 1,
            _ => {}
        }
    }
    if [assignments, frames, assignment_heads] != [assignment_records.len(); 3] {
        return Err(failure("Assignment mutation must have exactly one retained frame and head"));
    }
    if heads != records.len() || uses != initial {
        return Err(failure("Case head or AssignmentUse lacks its exact native material"));
    }
    if actual_unions != source_unions || actual_first_receipts != first_receipts {
        return Err(failure("source rows require exactly one atomic native Case material record"));
    }
    Ok(())
}
/// A source operation must carry the exact Case boundary and own every
/// corresponding state mutation, including the first receipt on an op4.
fn validate_source_case_material_v2(
    record: misaka_palw_positive_contract::journal::CaseJournalRecordView<'_>,
    operation: u8,
    entries: &[PalwDeltaEntryV2],
    previous_case_end: usize,
) -> Result<(), PalwStateV2Error> {
    use crate::{
        palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2,
        palw_positive_source_v2::history::{request_body_data, response_body_data},
    };

    let failure = |why| PalwStateV2Error::DeltaMismatch(why);
    let header = record.header();
    let mut aux = record.aux();
    let aux_entry = aux.next().ok_or_else(|| failure("source event is missing its native boundary"))?;
    let boundary = AssignmentCaseBoundaryV2::decode(aux_entry.preimage()).map_err(|_| failure("source event boundary codec"))?;
    if aux.next().is_some()
        || boundary.material() != aux_entry.material()
        || boundary.case != header.case
        || boundary.origin != header.origin
        || header.origin.event_ordinal != 0
    {
        return Err(failure("source event boundary differs from its native record"));
    }
    let start = usize::try_from(boundary.before_delta_end).map_err(|_| failure("source event delta range"))?;
    if start < previous_case_end {
        return Err(failure("source event overlaps an earlier Case checkpoint"));
    }
    let changes = entries.get(start..).ok_or_else(|| failure("source event delta range"))?;
    let mut case = None;
    let mut union = None;
    let mut receipt = None;
    let mut head = None;
    for (offset, entry) in changes.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(bytes) } = entry else {
            return Err(failure("unexpected source event mutation"));
        };
        if *table != KERNEL_AUX_TABLE {
            return Err(failure("unexpected source event namespace"));
        }
        let decode =
            |raw: &[u8]| NativeRowValue::decode(key, raw).map(|value| value.body).map_err(|_| failure("source delta row codec"));
        let before = old.as_deref().map(decode).transpose()?;
        match (before, decode(bytes)?) {
            (Some(NativeRowBody::Case(before)), NativeRowBody::Case(after)) if case.is_none() => case = Some((before, after)),
            (None, NativeRowBody::SourceUnion(after)) if union.is_none() => union = Some((None, after)),
            (Some(NativeRowBody::SourceUnion(before)), NativeRowBody::SourceUnion(after)) if union.is_none() => {
                union = Some((Some(before), after))
            }
            (None, NativeRowBody::ServiceReceipt(value)) if receipt.is_none() => receipt = Some(value),
            (Some(NativeRowBody::JournalHead(before)), NativeRowBody::JournalHead(after))
                if head.is_none() && offset + 1 == changes.len() =>
            {
                head = Some((before, after))
            }
            _ => return Err(failure("duplicate or foreign source event mutation")),
        }
    }
    let (before, after) = case.ok_or_else(|| failure("source event is missing its Case mutation"))?;
    let (previous_union, next_union) = union.ok_or_else(|| failure("source event is missing its union mutation"))?;
    let (previous_head, next_head) = head.ok_or_else(|| failure("source event is missing its journal head"))?;
    if after.case != header.case
        || after.result != header.result
        || after.coverage.scope != header.scope
        || after.last_event != header.origin
        || previous_head.case != header.case
        || previous_head.head != header.previous
        || previous_head.sequence.checked_add(1) != Some(header.sequence)
        || next_head.case != header.case
        || next_head.sequence != header.sequence
        || next_head.previous != header.previous
        || next_head.head != record.head()
        || next_head.history != record.history()
    {
        return Err(failure("source event does not advance its own Case and journal"));
    }
    let fresh = check_source_change(&before, &after, previous_union, next_union, receipt)?;
    let raw = record.payload();
    if operation == 3 {
        let request = request_body_data(raw).map_err(|_| failure("source request journal codec"))?;
        request.validate(next_union.source_units).map_err(|_| failure("source request journal range"))?;
        if receipt.is_some()
            || request.case != header.case
            || request.contract != before.service.id()
            || request.kind != next_union.kind
            || request.source != next_union.source
            || fresh > request.end - request.first
        {
            return Err(failure("source request delta differs from its literal request"));
        }
    } else {
        response_body_data(header.case, raw).map_err(|_| failure("source response journal codec"))?;
        receipt.ok_or_else(|| failure("source response is missing its first receipt"))?;
    }
    Ok(())
}

// Shared by live literal validation and forward-order delta replay. The
// journal is still needed to prove request bounds and the delivered body.
pub(super) fn check_source_change(
    before: &misaka_palw_positive_contract::rows::CaseRow,
    after: &misaka_palw_positive_contract::rows::CaseRow,
    previous_union: Option<misaka_palw_positive_contract::rows::SourceUnionRow>,
    next_union: misaka_palw_positive_contract::rows::SourceUnionRow,
    receipt: Option<misaka_palw_positive_contract::rows::ServiceReceiptRow>,
) -> Result<u64, PalwStateV2Error> {
    use misaka_palw_positive_contract::rows::{AcceptedMaterial, CaseRow};
    let failure = |why| PalwStateV2Error::DeltaMismatch(why);
    let normalized = CaseRow { usage: before.usage, miner_data: before.miner_data, last_event: before.last_event, ..*after };
    if normalized != *before
        || after.usage.witness_attempts != before.usage.witness_attempts
        || after.usage.transmitted_bytes < before.usage.transmitted_bytes
        || after.usage.retained_bytes < before.usage.retained_bytes
        || next_union.case != after.case
        || previous_union.is_some_and(|u| {
            (u.case, u.kind, u.source, u.source_units)
                != (next_union.case, next_union.kind, next_union.source, next_union.source_units)
        })
    {
        return Err(failure("source event changed its Case or catalog"));
    }
    let work = after
        .usage
        .additional_work
        .checked_sub(before.usage.additional_work)
        .filter(|n| *n != 0)
        .ok_or_else(|| failure("source event work was not charged"))?;
    let material = AcceptedMaterial {
        origin: after.last_event,
        digest: misaka_palw_positive_contract::identity::Digest(after.last_event.carrier_transaction.0),
    };
    if let Some(first) = receipt {
        let mut expected_union = previous_union.ok_or_else(|| failure("source response has no requested union"))?;
        expected_union.completed_units =
            expected_union.completed_units.checked_add(1).ok_or_else(|| failure("source response unit overflow"))?;
        if next_union != expected_union
            || first.case != after.case
            || first.result != after.result
            || first.kind != next_union.kind
            || first.source != next_union.source
            || first.unit >= next_union.source_units
            || first.response != material
            || first.settlement.is_some()
            || first.additional_work != work
            || after.usage.rounds != before.usage.rounds
            || after.usage.unique_source_bytes != before.usage.unique_source_bytes
            || after.usage.fee < before.usage.fee
        {
            return Err(failure("source response does not add one unpaid receipt to the requested union"));
        }
        return Ok(0);
    }
    let old_requested = previous_union.map_or(0, |row| row.requested_units);
    let fresh = next_union.requested_units.checked_sub(old_requested).ok_or_else(|| failure("source request removed units"))?;
    if next_union.union != material
        || next_union.completed_units != previous_union.map_or(0, |row| row.completed_units)
        || before.usage.rounds.checked_add(u64::from(fresh != 0)) != Some(after.usage.rounds)
        || after.usage.unique_source_bytes < before.usage.unique_source_bytes
        || after.usage.fee != before.usage.fee
    {
        return Err(failure("source request changed prior delivery or fee"));
    }
    Ok(fresh)
}

/// The Case record carries the same BindResult frame the Assignment journal
/// committed at this event. Check that cross-link while both native outcomes
/// and their exact pre-commit delta are still owned by the writer.
fn check_initial_case_bind_result_v2(
    record: misaka_palw_positive_contract::journal::CaseJournalRecordView<'_>,
    use_row: &AssignmentUseRow,
    binding: Option<&PositiveAssignmentAcceptedMaterialV2>,
    case_delta_end: usize,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_positive_assignment_case_material_v2::{AssignmentCaseBoundaryV2, initial_assigned_case_bind_header_v2};

    let boundary = record
        .aux()
        .find_map(|aux| AssignmentCaseBoundaryV2::decode(aux.preimage()).ok())
        .ok_or(PalwStateV2Error::DeltaMismatch("initial Case boundary is missing"))?;
    let bind = initial_assigned_case_bind_header_v2(record, boundary, use_row)
        .map_err(|_| PalwStateV2Error::DeltaMismatch("initial Case references a different Assignment BindResult"))?;
    if !binding.is_some_and(|r| r.header == bind && r.delta_end.checked_add(1) == Some(case_delta_end)) {
        return Err(PalwStateV2Error::DeltaMismatch("initial Case BindResult is missing from its atomic Assignment journal"));
    }
    Ok(())
}

fn encode_exact_case_material_v2<T: borsh::BorshSerialize>(value: &T, bytes: usize) -> Result<Vec<u8>, PalwStateV2Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(bytes).map_err(|_| {
        PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<T>("initial Case journal", "allocation refused"))
    })?;
    if out.capacity() > bytes {
        return Err(PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<T>(
            "initial Case journal",
            "allocation exceeded the quote",
        )));
    }
    out.resize(bytes, 0);
    let mut writer = out.as_mut_slice();
    borsh::to_writer(&mut writer, value).map_err(|_| PalwStateV2Error::DeltaMismatch("initial Case journal extent changed"))?;
    if !writer.is_empty() {
        return Err(PalwStateV2Error::DeltaMismatch("initial Case journal extent changed"));
    }
    Ok(out)
}

impl TransitionBuilder<'_> {
    pub(super) fn unpublished_positive_case_materials_v2(
        &self,
        case: misaka_palw_positive_contract::identity::CaseId,
    ) -> impl Iterator<Item = &PositiveCaseAcceptedMaterialV2> {
        self.assignment_case_materials.iter().filter(move |r| r.header.case == case)
    }
    pub(super) fn write_initial_assigned_case_journal_v2(
        &mut self,
        use_row: &misaka_palw_positive_contract::assignment::rows::AssignmentUseRow,
        scope: misaka_palw_positive_contract::identity::ChainScope,
        bind: &AssignmentJournalHeaderV2,
        policy: &crate::config::params::PositiveCourtPolicyV2,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2;
        use misaka_palw_positive_contract::journal::{CaseJournalAux, CaseJournalEventKind, CaseJournalHeader, CaseJournalRecord};
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let action = self.assignment_active_raw.clone().ok_or_else(|| failure("initial Case journal has no actual carrier"))?;
        let boundary = self.current_positive_case_boundary_v2(use_row.case)?;
        let tx = action.transaction();
        let tx_bytes = borsh::object_length(tx).map_err(|_| failure("initial Case native transaction extent"))?;
        let limits = assigned_journal_limits(policy, 2);
        let size =
            limits
                .quote_lengths(tx_bytes, [ASSIGNED_CASE_BOUNDARY_BYTES_V2, ASSIGNMENT_JOURNAL_HEADER_BYTES_V2].into_iter())
                .map_err(|_| PalwStateV2Error::KernelRouteRefused("initial assigned Case journal exceeds original policy".into()))?;
        let mut quote = native_writers::NativeWriteQuoteV1::new("initial Case journal literal bytes");
        quote.exact::<u8>(size.total_preimage_bytes)?;
        quote.exact::<CaseJournalAux>(2)?;
        self.admit_native_write_v1(quote)?;
        let mut aux = [
            CaseJournalAux {
                material: boundary.material(),
                preimage: encode_exact_case_material_v2(&boundary, ASSIGNED_CASE_BOUNDARY_BYTES_V2)?,
            },
            CaseJournalAux {
                material: use_row.binding,
                preimage: encode_exact_case_material_v2(bind, ASSIGNMENT_JOURNAL_HEADER_BYTES_V2)?,
            },
        ];
        // Both references have the exact same origin, so canonical order is
        // digest order. The codec still rejects equal reference bytes.
        if aux[0].material.digest.0 > aux[1].material.digest.0 {
            aux.swap(0, 1);
        }
        let record = CaseJournalRecord {
            header: CaseJournalHeader {
                version: 2,
                revision: 1,
                scope,
                case: use_row.case,
                result: use_row.result,
                sequence: 1,
                previous: misaka_palw_positive_contract::identity::Digest([0; 64]),
                origin: use_row.origin,
                kind: CaseJournalEventKind::NativeTransaction,
            },
            payload: encode_exact_case_material_v2(tx, tx_bytes)?,
            aux: Vec::from(aux),
        };
        self.write_and_emit_positive_case_material_v2(&record, limits)
    }

    pub(super) fn write_prepared_assigned_case_journal_v2(
        &mut self,
        prepared: PreparedAssignedCaseJournalV2,
    ) -> Result<(), PalwStateV2Error> {
        self.write_and_emit_positive_case_material_v2(&prepared.record, prepared.limits)
    }

    pub(super) fn prepare_assigned_case_journal_v2(
        &mut self,
        backing: &super::positive_assignment_backing::NativeCommittedAssignedCaseV2,
        kind: misaka_palw_positive_contract::journal::CaseJournalEventKind,
        source_reserve: &super::positive_assignment_case::AssignedSourceJournalReserveV2,
    ) -> Result<PreparedAssignedCaseJournalV2, PalwStateV2Error> {
        use crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2;
        use misaka_palw_positive_contract::journal::{CaseJournalAux, CaseJournalEventKind, CaseJournalHeader, CaseJournalRecord};
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let action = self.assignment_active_raw.clone().ok_or_else(|| failure("Case journal has no actual carrier"))?;
        let pin = backing.pin();
        let boundary = self.current_positive_case_boundary_v2(pin.case)?;
        let body = action.transaction().payload.get(3..).ok_or_else(|| failure("Case journal has no literal native body"))?;
        let payload_bytes = match kind {
            CaseJournalEventKind::NativeBody => body.len(),
            CaseJournalEventKind::NativeTransaction => {
                borsh::object_length(action.transaction()).map_err(|_| failure("Case journal transaction extent"))?
            }
        };
        let (sequence, limits, preimage_bytes) = check_case_append_v2(backing, source_reserve, payload_bytes)?;
        let mut quote = native_writers::NativeWriteQuoteV1::new("Case literal journal bytes");
        quote.exact::<u8>(preimage_bytes)?;
        quote.exact::<CaseJournalAux>(1)?;
        self.admit_native_write_v1(quote)?;
        let record = CaseJournalRecord {
            header: CaseJournalHeader {
                version: 2,
                revision: 1,
                scope: pin.scope,
                case: pin.case,
                result: pin.result,
                sequence,
                previous: pin.head.head,
                origin: action.origin(),
                kind,
            },
            payload: if kind == CaseJournalEventKind::NativeBody {
                let mut payload = Vec::new();
                payload.try_reserve_exact(payload_bytes).map_err(|_| {
                    PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Vec<u8>>(
                        "Case journal",
                        "payload allocation refused",
                    ))
                })?;
                if payload.capacity() > payload_bytes {
                    return Err(PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Vec<u8>>(
                        "Case journal",
                        "payload allocation exceeded the quote",
                    )));
                }
                payload.extend_from_slice(body);
                payload
            } else {
                encode_exact_case_material_v2(action.transaction(), payload_bytes)?
            },
            aux: vec![CaseJournalAux {
                material: boundary.material(),
                preimage: encode_exact_case_material_v2(&boundary, ASSIGNED_CASE_BOUNDARY_BYTES_V2)?,
            }],
        };
        Ok(PreparedAssignedCaseJournalV2 { record, limits })
    }

    fn write_and_emit_positive_case_material_v2(
        &mut self,
        record: &misaka_palw_positive_contract::journal::CaseJournalRecord,
        limits: misaka_palw_positive_contract::journal::CaseJournalLimits,
    ) -> Result<(), PalwStateV2Error> {
        use misaka_palw_positive_contract::journal::CaseJournalRecordView;
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let action = self.assignment_active_raw.clone().ok_or_else(|| failure("Case material has no actual raw context"))?;
        if record.header.origin != action.origin() || self.assignment_case_materials.len() == self.assignment_case_materials.capacity()
        {
            return Err(failure("Case material origin/capacity changed"));
        }
        let bytes = borsh::object_length(record).map_err(|_| failure("Case record canonical length"))? as u64;
        let requests = bytes.checked_mul(2).ok_or_else(|| failure("Case record allocation overflow"))?;
        let mut quote = native_writers::NativeWriteQuoteV1::new("accepted literal Case record");
        quote.exact::<u8>(requests)?;
        self.admit_native_write_v1(quote)?;
        let raw = record.encode(limits).map_err(|_| failure("Case record encode/limits"))?;
        let view = CaseJournalRecordView::decode(&raw, limits).map_err(|_| failure("Case record changed after encode"))?;
        if !crate::palw_positive_assignment_case_material_v2::assigned_case_native_carrier_matches_v2(action.transaction(), view) {
            return Err(failure("Case record differs from its literal native operation or transaction"));
        }
        if self
            .assignment_case_materials
            .iter()
            .any(|r| r.header.case == record.header.case && r.header.sequence == record.header.sequence)
        {
            return Err(failure("Case material emitted twice"));
        }
        let pin = crate::palw_positive_journal_chain_v2::CaseJournalPinV2::from_record(view);
        self.write_assignment_aux_v2(NativeRowBody::JournalHead(pin.head))?;
        self.assignment_case_materials.push(PositiveCaseAcceptedMaterialV2::after_append(record, raw, limits, &self.entries)?);
        Ok(())
    }
}

impl TransitionBuilder<'_> {
    /// Exact DATA recipe for the active actual raw event. The private Case
    /// factory must compare this with independently loaded native lineage.
    pub(super) fn current_positive_case_boundary_v2(
        &self,
        case: misaka_palw_positive_contract::identity::CaseId,
    ) -> Result<crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2, PalwStateV2Error> {
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let action = self.assignment_active_raw.as_ref().ok_or_else(|| failure("Case boundary has no active native action"))?;
        let (root, end) = self.assignment_raw_boundary.ok_or_else(|| failure("Case boundary has no actual executed prefix"))?;
        crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2::from_actual_data_v2(
            case,
            action.origin(),
            action.selected_parent(),
            root,
            end,
            action.entries(),
            action.fee(),
        )
        .map_err(|_| failure("actual Case boundary cannot be canonically encoded"))
    }
}

impl TransitionBuilder<'_> {
    pub(super) fn current_assignment_control_boundary_v2(
        &self,
        assignment: misaka_palw_positive_contract::assignment::AssignmentId,
    ) -> Result<AssignmentControlBoundaryV2, PalwStateV2Error> {
        let failure = |why| PalwStateV2Error::DeltaMismatch(why);
        let action = self.assignment_active_raw.as_ref().ok_or_else(|| failure("Assignment boundary has no active actual action"))?;
        let (root, end) = self.assignment_raw_boundary.ok_or_else(|| failure("Assignment boundary has no executed prefix"))?;
        AssignmentControlBoundaryV2::from_actual_data_v2(
            assignment,
            action.origin(),
            action.selected_parent(),
            root,
            end,
            action.entries(),
            action.fee(),
        )
        .map_err(|_| failure("Assignment boundary canonical data"))
    }
    /// Must run BEFORE constructing the frame whose payload digest binds the
    /// full envelope; emitting a wrapper only after hashing is forbidden.
    pub(super) fn encode_assignment_control_payload_v2(
        &mut self,
        assignment: misaka_palw_positive_contract::assignment::AssignmentId,
        inner: &[u8],
        max_payload: u64,
    ) -> Result<Vec<u8>, PalwStateV2Error> {
        use misaka_palw_positive_contract::assignment::control_material::{
            ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2, encode_assignment_control_v2,
        };
        let size = inner
            .len()
            .checked_add(ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2)
            .ok_or(PalwStateV2Error::Overflow("Assignment control envelope"))?;
        if max_payload == 0 || max_payload == u64::MAX || size as u64 > max_payload {
            return Err(PalwStateV2Error::DeltaMismatch("Assignment native control envelope exceeds original cap"));
        }
        let boundary = self
            .current_assignment_control_boundary_v2(assignment)?
            .canonical_bytes()
            .map_err(|_| PalwStateV2Error::DeltaMismatch("Assignment boundary canonical bytes"))?;
        let mut quote = native_writers::NativeWriteQuoteV1::new("Assignment native control envelope");
        quote.exact::<u8>(size as u64)?;
        self.admit_native_write_v1(quote)?;
        encode_assignment_control_v2(&boundary, inner, max_payload)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("Assignment control envelope encoding"))
    }
}

#[cfg(test)]
mod settlement_tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::{qualify_assignment_spend_v2, tentative_tests::journal_fixture};
    use misaka_palw_positive_contract::{
        assignment::control_material::encode_assignment_control_v2,
        identity::Digest,
        native::NativeRowKey,
        rows::NativeHash64,
    };

    #[test]
    fn unused_close_binds_both_assignment_images_without_a_spend_plan() {
        use crate::palw_positive_court_v2::coordinator::assignment_body::{PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2};
        use misaka_palw_positive_contract::assignment::rows::{AssignmentJournalHeadRow, AssignmentStatusV2};
        let (a, _, mut tx, auth) = journal_fixture();
        let body = borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::ExpireAssignment { assignment: a.id() },
        }).unwrap();
        tx.payload.truncate(3);
        tx.payload.extend_from_slice(&body);
        tx.finalize();
        let origin = misaka_palw_positive_contract::rows::AcceptedOrigin {
            accepting_block: NativeHash64([7; 64]),
            carrier_block: NativeHash64([8; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_tx_ordinal: 1, event_ordinal: 0,
            accepted_daa: a.bundle.terms.result_before_daa, accepted_blue_score: 20,
        };
        let boundary = AssignmentControlBoundaryV2::from_actual_data_v2(
            a.id(), origin, crate::BlockHash::from_u64_word(31), crate::Hash64::from_u64_word(8), 0,
            &[crate::tx::UtxoEntry::new(10, tx.outputs[1].script_public_key.clone(), 10, false)], 10,
        ).unwrap();
        let cap = auth.max_frame_bytes;
        let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &body, cap).unwrap();
        let head = AssignmentJournalHeadRow {
            assignment: a.id(), next_ordinal: 1, last_frame: Digest([8; 64]), origin: a.origin,
            retention_until_daa: a.bundle.terms.reserve_until_daa,
        };
        let frame = assignment_frame_v2(a.id(), 1, head.last_frame, AssignmentJournalEventKindV2::Expire, origin, &payload, cap).unwrap();
        let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
        let write = |old: Option<NativeRowBody>, new: NativeRowBody| {
            let encode = |body| NativeRowValue::new(body).unwrap().encode().unwrap();
            PalwDeltaEntryV2::KernelRouteRow {
                table: KERNEL_AUX_TABLE, key: new.key().encode(), old: old.map(encode), new: Some(encode(new)),
            }
        };
        let transition = |job| {
            let mut before = a.clone();
            before.job = job;
            let mut after = before.clone();
            after.status = AssignmentStatusV2::ExpiredUnconsumed;
            after.last_event = origin;
            write(Some(NativeRowBody::Assignment(before)), NativeRowBody::Assignment(after))
        };
        let mut delta = PalwStateDeltaV2 {
            point: PalwBlockContextV2 {
                block: crate::Hash64::from_bytes(origin.accepting_block.0),
                daa_score: origin.accepted_daa, blue_score: origin.accepted_blue_score, subsidy: 0,
            },
            entries: vec![
                transition(a.job),
                write(None, NativeRowBody::AssignmentJournalFrame(frame)),
                write(Some(NativeRowBody::AssignmentJournalHead(head)), NativeRowBody::AssignmentJournalHead(next)),
            ],
        };
        let max_record_bytes = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64 + cap;
        let outcome = PositiveAssignmentMaterialOutcomeV2 {
            records: vec![PositiveAssignmentAcceptedMaterialV2 {
                header: frame.header,
                raw: encode_assignment_journal_record_v2(frame.header, &payload, max_record_bytes).unwrap(),
                max_record_bytes,
                projection: Some(AcceptedControl::project(&tx, &delta.entries).unwrap()),
                delta_end: delta.entries.len(),
            }],
            case_records: Vec::new(),
        };
        outcome.check_utxo_settlements_v2(&delta.entries, &[]).unwrap();
        outcome.validate_v2(&delta.entries).unwrap();
        outcome.check_assignment_payment_batch_v2(&delta).unwrap();
        assert!(PositiveAssignmentMaterialOutcomeV2::default().check_assignment_payment_batch_v2(&delta).is_err());
        // Both images still agree with one another and the same frame.
        delta.entries[0] = transition(Digest([77; 64]));
        super::super::positive_assignment_funds::settlement::check_delta(&delta).unwrap();
        assert!(outcome.check_assignment_payment_batch_v2(&delta).is_err());
    }

    #[test]
    fn assignment_utxo_debit_requires_matching_rooted_settlement() {
        let (assignment, funding, tx, auth) = journal_fixture();
        let preview = qualify_assignment_spend_v2(&funding, &auth, &tx, &[175, 10], 20).unwrap();
        let parent = crate::BlockHash::from_u64_word(31);
        let carrier = crate::BlockHash::from_bytes([8; 64]);
        let populated = [
            crate::tx::UtxoEntry::new(175, tx.outputs[1].script_public_key.clone(), 10, false),
            crate::tx::UtxoEntry::new(10, tx.outputs[1].script_public_key.clone(), 10, false),
        ];
        let plan = preview.clone().with_accepted_utxo_v2(parent, carrier, 1, &tx, &populated, 10).unwrap();
        let origin = misaka_palw_positive_contract::rows::AcceptedOrigin {
            accepting_block: NativeHash64([7; 64]),
            carrier_block: NativeHash64([8; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 20,
            accepted_blue_score: 20,
        };
        let boundary = AssignmentControlBoundaryV2::from_actual_data_v2(
            funding.assignment,
            origin,
            parent,
            crate::Hash64::from_u64_word(8),
            0,
            &populated,
            10,
        )
        .unwrap();
        let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &tx.payload[3..], auth.max_frame_bytes).unwrap();
        let frame = assignment_frame_v2(
            funding.assignment,
            1,
            Digest([8; 64]),
            AssignmentJournalEventKindV2::Settlement,
            origin,
            &payload,
            auth.max_frame_bytes,
        )
        .unwrap();
        let new = plan.accepted_funding_row_v2(&frame, &payload).unwrap();
        let mut late = plan.clone();
        late.authorization.dues[0].receipt.origin = origin;
        assert!(late.accepted_funding_row_v2(&frame, &payload).is_err());
        use crate::palw_settlement_once_v1::{
            PALW_SETTLEMENT_ONCE_ROW_VERSION_V1, PALW_SETTLEMENT_ONCE_TABLE_V1,
            PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementOnceRowV1,
        };
        use misaka_palw_positive_contract::{
            assignment::rows::{AssignmentSettlementFundingV2, AssignmentSettlementRow},
            rows::AcceptedMaterial,
        };
        let due = &plan.authorization.dues[0];
        let once = super::super::positive_assignment_funds::obligation(&funding, due).unwrap();
        let marker = PalwSettlementOnceRowV1 {
            version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
            obligation: once,
            consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
            amount: due.amount,
            debit: PalwSettlementDebitV1::NativeUtxo { outpoint: tx.inputs[0].previous_outpoint, amount: due.amount },
            settled_daa: origin.accepted_daa,
        };
        let row = AssignmentSettlementRow {
            assignment: funding.assignment,
            funding: AssignmentSettlementFundingV2::Poster,
            leg: due.kind,
            party: due.party,
            ordinal: 0,
            debit: funding.original_outpoint,
            recipient: due.recipient,
            amount: due.amount,
            receipt: due.receipt,
            once: AcceptedMaterial { origin, digest: Digest(once.id_v1()) },
            origin,
        };
        let append = |body| {
            let v = NativeRowValue::new(body).unwrap();
            PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key: v.body.key().encode(), old: None, new: Some(v.encode().unwrap()) }
        };
        let key = NativeRowKey::AssignmentFunding(funding.assignment).encode();
        let encode = |row| NativeRowValue::new(NativeRowBody::AssignmentFunding(row)).unwrap().encode().unwrap();
        let head = misaka_palw_positive_contract::assignment::rows::AssignmentJournalHeadRow {
            assignment: funding.assignment,
            next_ordinal: 1,
            last_frame: frame.header.previous,
            origin: funding.funding_origin,
            retention_until_daa: assignment.bundle.terms.reserve_until_daa,
        };
        let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
        let mut updated = assignment.clone();
        updated.last_event = origin;
        let mut change = append(NativeRowBody::Assignment(updated));
        let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut change else { unreachable!() };
        *old = Some(NativeRowValue::new(NativeRowBody::Assignment(assignment.clone())).unwrap().encode().unwrap());
        let mut advanced = append(NativeRowBody::AssignmentJournalHead(next));
        let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut advanced else { unreachable!() };
        *old = Some(NativeRowValue::new(NativeRowBody::AssignmentJournalHead(head)).unwrap().encode().unwrap());
        let entries = vec![
            PalwDeltaEntryV2::KernelRouteRow {
                table: PALW_SETTLEMENT_ONCE_TABLE_V1,
                key: once.id_v1().to_vec(),
                old: None,
                new: Some(borsh::to_vec(&marker).unwrap()),
            },
            append(NativeRowBody::AssignmentSettlement(row)),
            PalwDeltaEntryV2::KernelRouteRow {
                table: KERNEL_AUX_TABLE,
                key,
                old: Some(encode(funding)),
                new: Some(encode(new.clone())),
            },
            change,
            append(NativeRowBody::AssignmentJournalFrame(frame)),
            advanced,
        ];
        let max_record_bytes = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64 + auth.max_frame_bytes;
        let mut material = PositiveAssignmentMaterialOutcomeV2 {
            records: vec![PositiveAssignmentAcceptedMaterialV2 {
                header: frame.header,
                raw: encode_assignment_journal_record_v2(frame.header, &payload, max_record_bytes).unwrap(),
                max_record_bytes,
                projection: Some(AcceptedControl::project(&tx, &entries).unwrap()),
                delta_end: entries.len(),
            }],
            case_records: Vec::new(),
        };
        let plans = std::slice::from_ref(&plan);
        let mut delta = PalwStateDeltaV2 {
            point: PalwBlockContextV2 {
                block: kaspa_hashes::Hash64::from_bytes(origin.accepting_block.0),
                daa_score: origin.accepted_daa, blue_score: origin.accepted_blue_score, subsidy: 0,
            },
            entries: entries.clone(),
        };
        let check = super::super::positive_assignment_funds::settlement::check_delta;
        check(&delta).unwrap();
        material.check_utxo_settlements_v2(&entries, plans).unwrap();
        material.validate_v2(&entries).unwrap();
        material.check_assignment_payment_batch_v2(&delta).unwrap();
        assert!(PositiveAssignmentMaterialOutcomeV2::default().check_assignment_payment_batch_v2(&delta).is_err());
        let mut detached = delta.clone();
        detached.entries.clear();
        assert!(material.check_assignment_payment_batch_v2(&detached).is_err());
        detached.entries.push(entries[0].clone());
        assert!(check(&detached).is_err());
        detached.entries = entries.clone();
        detached.entries.extend_from_slice(&entries);
        assert!(check(&detached).is_err(), "same position cannot advance two payments");

        // All of these still have the same txid, body, funding amount,
        // recipients and DAA. The actual Full carrier and inputs must agree.
        let mut other_script = tx.clone();
        other_script.inputs[1].signature_script.push(1);
        assert!(other_script.id_is_current());
        let mut different = populated.clone();
        different[1].block_daa_score += 1;
        let mut other_fee = populated.clone();
        other_fee[1].amount += 1;
        for candidate in [
            preview.clone(),
            preview.clone().with_accepted_utxo_v2(carrier, carrier, 1, &tx, &populated, 10).unwrap(),
            preview.clone().with_accepted_utxo_v2(parent, parent, 1, &tx, &populated, 10).unwrap(),
            preview.clone().with_accepted_utxo_v2(parent, carrier, 2, &tx, &populated, 10).unwrap(),
            preview.clone().with_accepted_utxo_v2(parent, carrier, 1, &other_script, &populated, 10).unwrap(),
            preview.clone().with_accepted_utxo_v2(parent, carrier, 1, &tx, &different, 10).unwrap(),
            qualify_assignment_spend_v2(&preview.old, &auth, &tx, &[175, 11], 20)
                .unwrap()
                .with_accepted_utxo_v2(parent, carrier, 1, &tx, &other_fee, 11)
                .unwrap(),
        ] {
            assert!(material.check_utxo_settlements_v2(&entries, &[candidate]).is_err());
        }
        // Recomputing the write projection cannot move a service to a
        // different in-window position. The carrier still names the first
        // receipt even when the once digest and every amount are unchanged.
        let mut shifted_receipt = row;
        shifted_receipt.receipt.origin.accepted_tx_ordinal += 1;
        detached.entries = entries.clone();
        detached.entries[1] = append(NativeRowBody::AssignmentSettlement(shifted_receipt));
        check(&detached).unwrap();
        let accepted = material.records[0].projection;
        material.records[0].projection = Some(AcceptedControl::project(&tx, &detached.entries).unwrap());
        assert!(material.validate_v2(&detached.entries).is_err());
        assert!(material.check_assignment_payment_batch_v2(&detached).is_err());
        material.records[0].projection = accepted;
        // A detached row may be shape-valid and conserve the same amount.
        // The previously accepted event cannot persist that replacement.
        detached.entries = entries.clone();
        detached.entries[1] = append(NativeRowBody::AssignmentSettlement(AssignmentSettlementRow {
            recipient: Digest([54; 64]),
            ..row
        }));
        assert!(material.check_assignment_payment_batch_v2(&detached).is_err());
        material.check_assignment_payment_batch_v2(&delta).unwrap();
        // The correct rows somewhere in the block are not sufficient.
        let mut shifted = entries.clone();
        shifted.insert(0, entries[0].clone());
        material.records[0].delta_end = shifted.len();
        assert!(material.check_utxo_settlements_v2(&shifted, plans).is_err());
        shifted.rotate_left(1);
        assert!(material.validate_v2(&shifted).is_err());
        material.records[0].delta_end = entries.len();
        shifted = entries.clone();
        shifted[0] = entries[1].clone();
        assert!(material.check_utxo_settlements_v2(&shifted, plans).is_err());
        assert!(material.check_utxo_settlements_v2(&entries, &[]).is_err());
        assert!(PositiveAssignmentMaterialOutcomeV2::default().check_utxo_settlements_v2(&entries, plans).is_err());
        // Keep the once key, receipt digest, DAA and every balance unchanged.
        // A simultaneous or later service, or one on a sibling, is not payable.
        for at in [
            origin,
            misaka_palw_positive_contract::rows::AcceptedOrigin { event_ordinal: 1, ..origin },
            misaka_palw_positive_contract::rows::AcceptedOrigin { accepting_block: NativeHash64([35; 64]), ..origin },
            misaka_palw_positive_contract::rows::AcceptedOrigin { accepted_daa: 1, ..row.receipt.origin },
        ] {
            let shifted = AssignmentSettlementRow { receipt: AcceptedMaterial { origin: at, ..row.receipt }, ..row };
            delta.entries[1] = append(NativeRowBody::AssignmentSettlement(shifted));
            assert!(check(&delta).is_err());
        }
        // A different destination does not change the debited amount or account.
        for changed in [
            AssignmentSettlementRow { recipient: Digest([54; 64]), ..row },
            AssignmentSettlementRow { receipt: AcceptedMaterial { digest: Digest([34; 64]), ..row.receipt }, ..row },
        ] {
            delta.entries[1] = append(NativeRowBody::AssignmentSettlement(changed));
            assert!(material.check_utxo_settlements_v2(&delta.entries, plans).is_err());
        }
        for i in 0..entries.len() {
            delta.entries = entries.clone();
            delta.entries.remove(i);
            assert!(check(&delta).is_err(), "partial native checkpoint missing {i}");
        }
        delta.entries = entries.clone();
        // No other rows can be interleaved between the pairs and the
        // funding advance. Compare the original direction on both walks.
        delta.entries.insert(2, entries[0].clone());
        assert!(check(&delta).is_err(), "a detached once marker cannot serve as R2");
        delta.entries = entries.clone();
        let mut changed = assignment;
        changed.last_event = origin;
        changed.job.0[0] ^= 1;
        let PalwDeltaEntryV2::KernelRouteRow { new: bytes, .. } = &mut delta.entries[3] else { unreachable!() };
        *bytes = Some(NativeRowValue::new(NativeRowBody::Assignment(changed)).unwrap().encode().unwrap());
        assert!(check(&delta).is_err(), "settling cannot replace the job");
        delta.entries = entries.clone();
        delta.entries.insert(2, entries[1].clone());
        material.records[0].delta_end = delta.entries.len();
        assert!(check(&delta).is_err());
        assert!(material.check_utxo_settlements_v2(&delta.entries, plans).is_err());
        delta.entries = entries.clone();
        material.records[0].delta_end = entries.len();
        delta.point.blue_score += 1;
        assert!(check(&delta).is_err());
        delta.point.blue_score -= 1;
        let PalwDeltaEntryV2::KernelRouteRow { new: encoded, .. } = &mut delta.entries[2] else { unreachable!() };
        let mut foreign = new.clone();
        foreign.current_outpoint.as_mut().unwrap().index += 1;
        *encoded = Some(encode(foreign));
        assert!(material.check_utxo_settlements_v2(&delta.entries, plans).is_err());
        assert!(check(&delta).is_err());
        let PalwDeltaEntryV2::KernelRouteRow { new: encoded, .. } = &mut delta.entries[2] else { unreachable!() };
        let mut released = new.clone();
        released.liability_floor -= 1;
        *encoded = Some(encode(released));
        assert!(check(&delta).is_err(), "no corresponding capital movement");
        // Same total, different leg. Both legs individually still balance.
        let mut moved = new;
        moved.fee.paid -= 1;
        moved.fee.remaining += 1;
        moved.surplus.paid += 1;
        moved.surplus.remaining -= 1;
        let PalwDeltaEntryV2::KernelRouteRow { new: encoded, .. } = &mut delta.entries[2] else { unreachable!() };
        *encoded = Some(encode(moved));
        assert!(check(&delta).is_err());
    }
}

#[cfg(test)]
mod source_material_tests {
    use super::*;
    use crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2;
    use misaka_palw_positive_contract::{
        identity::{Digest, PrincipalId, SIGNATURE_BYTES},
        journal::{
            CaseJournalAux, CaseJournalEventKind, CaseJournalHeader, CaseJournalLimits, CaseJournalRecord, CaseJournalRecordView,
        },
        messages::{SourceKind, SourceRequest},
        rows::{
            AcceptedMaterial, AcceptedOrigin, AggregateUsage, CaseRow, JournalHeadRow, NativeHash64, ServiceReceiptRow, SourceUnionRow,
        },
    };

    fn d(n: u8) -> Digest {
        Digest([n; 64])
    }
    fn fixture(operation: u8) -> (PositiveCaseAcceptedMaterialV2, Vec<PalwDeltaEntryV2>) {
        let (_, _, mut before, _, _, _) = crate::palw_positive_rows_v2::tests::signed_bundle();
        before.service.budget.transmitted_bytes = 10_000;
        before.service.budget.retained_bytes = 10_000;
        before.usage = AggregateUsage {
            rounds: 1,
            unique_source_bytes: 4,
            transmitted_bytes: 100,
            additional_work: 4,
            retained_bytes: 100,
            fee: 0,
            witness_attempts: 0,
        };
        let case = before.case;
        let result = before.result;
        let scope = before.coverage.scope;
        let prior_material = AcceptedMaterial { origin: before.last_event, digest: d(19) };
        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([21; 64]),
            carrier_transaction: NativeHash64([23; 64]),
            event_ordinal: 0,
            accepted_daa: 21,
            accepted_blue_score: 21,
            ..before.last_event
        };
        let current = AcceptedMaterial { origin, digest: d(23) };
        let request = SourceRequest {
            version: 2,
            revision: 1,
            case,
            contract: before.service.id(),
            source: d(31),
            kind: SourceKind::Input,
            first: 0,
            end: 2,
        };
        let previous_union = SourceUnionRow {
            case,
            kind: request.kind,
            source: request.source,
            source_units: 3,
            requested_units: 1,
            completed_units: 0,
            union: prior_material,
        };
        let (after_usage, next_union, payload, receipt) = if operation == 3 {
            let mut payload = vec![2, 0, 1, 0, 3];
            payload.extend(borsh::to_vec(&(request, PrincipalId(d(33)), [0u8; SIGNATURE_BYTES])).unwrap());
            (
                AggregateUsage {
                    rounds: 2,
                    unique_source_bytes: 8,
                    transmitted_bytes: 100 + payload.len() as u64,
                    retained_bytes: 100 + payload.len() as u64,
                    additional_work: 6,
                    ..before.usage
                },
                SourceUnionRow { requested_units: 2, union: current, ..previous_union },
                payload,
                None,
            )
        } else {
            let mut payload = vec![2, 0, 1, 0, 4];
            payload.extend(case.0.0);
            payload.extend(request.id().0.0);
            payload.extend(1u32.to_le_bytes());
            payload.push(42);
            (
                AggregateUsage {
                    transmitted_bytes: 100 + payload.len() as u64,
                    retained_bytes: 100 + payload.len() as u64,
                    additional_work: 6,
                    fee: 1,
                    ..before.usage
                },
                SourceUnionRow { completed_units: 1, ..previous_union },
                payload,
                Some(ServiceReceiptRow {
                    case,
                    kind: request.kind,
                    source: request.source,
                    unit: 0,
                    result,
                    duty: prior_material,
                    response: current,
                    provider: PrincipalId(d(33)),
                    bytes: 4,
                    additional_work: 2,
                    settlement: None,
                }),
            )
        };
        let after = CaseRow { usage: after_usage, last_event: origin, ..before };
        let previous_head = JournalHeadRow { case, sequence: 1, previous: d(0), head: d(40), history: prior_material };
        let boundary = AssignmentCaseBoundaryV2 {
            version: 2,
            revision: 1,
            case,
            origin,
            selected_parent: NativeHash64([20; 64]),
            pre_event_root: d(41),
            before_delta_end: 0,
            populated_inputs: d(42),
            input_count: 1,
            fee: 1,
        };
        let header = CaseJournalHeader {
            version: 2,
            revision: 1,
            scope,
            case,
            result,
            sequence: 2,
            previous: previous_head.head,
            origin,
            kind: CaseJournalEventKind::NativeBody,
        };
        let limits = CaseJournalLimits {
            max_record_bytes: 10000,
            max_payload_bytes: 8000,
            max_aux_entries: 1,
            max_aux_preimage_bytes: 500,
            max_total_preimage_bytes: 10000,
            max_logical_heap_bytes: 20000,
        };
        let record = CaseJournalRecord {
            header,
            payload,
            aux: vec![CaseJournalAux { material: boundary.material(), preimage: borsh::to_vec(&boundary).unwrap() }],
        };
        let raw = record.encode(limits).unwrap();
        let view = CaseJournalRecordView::decode(&raw, limits).unwrap();
        let next_head = JournalHeadRow { case, sequence: 2, previous: previous_head.head, head: view.head(), history: view.history() };
        let entry = |old: Option<NativeRowBody>, new: NativeRowBody| {
            let key = new.key().encode();
            let encode = |body| NativeRowValue::new(body).unwrap().encode().unwrap();
            PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: old.map(encode), new: Some(encode(new)) }
        };
        let mut delta = vec![
            entry(Some(NativeRowBody::Case(before)), NativeRowBody::Case(after)),
            entry(Some(NativeRowBody::SourceUnion(previous_union)), NativeRowBody::SourceUnion(next_union)),
        ];
        if let Some(receipt) = receipt {
            delta.push(entry(None, NativeRowBody::ServiceReceipt(receipt)));
        }
        delta.push(entry(Some(NativeRowBody::JournalHead(previous_head)), NativeRowBody::JournalHead(next_head)));
        (PositiveCaseAcceptedMaterialV2 { header, raw, limits, payment_writes: None, delta_end: delta.len() }, delta)
    }
    #[test]
    fn later_case_record_cannot_reuse_an_earlier_case_mutation() {
        let (source, delta) = fixture(3);
        use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2};

        let make_record = |header: CaseJournalHeader, delta_end| {
            let payload = borsh::to_vec(&PositiveNativeBodyV2 {
                version: 2,
                revision: 1,
                operation: PositiveNativeOperationV2::Expire { case: header.case, result: header.result },
            })
            .unwrap();
            let raw = CaseJournalRecord { header, payload, aux: vec![] }.encode(source.limits).unwrap();
            PositiveCaseAcceptedMaterialV2 { header, raw, limits: source.limits, payment_writes: None, delta_end }
        };
        let make_head = |record: &PositiveCaseAcceptedMaterialV2| {
            let view = CaseJournalRecordView::decode(&record.raw, record.limits).unwrap();
            NativeRowBody::JournalHead(JournalHeadRow {
                case: record.header.case,
                sequence: record.header.sequence,
                previous: record.header.previous,
                head: view.head(),
                history: view.history(),
            })
        };
        let head_delta = |body: NativeRowBody| PalwDeltaEntryV2::KernelRouteRow {
            table: KERNEL_AUX_TABLE,
            key: body.key().encode(),
            old: None,
            new: Some(NativeRowValue::new(body).unwrap().encode().unwrap()),
        };
        let first = make_record(source.header, 2);
        let first_head = make_head(&first);
        let NativeRowBody::JournalHead(head) = first_head else { unreachable!() };
        let second = make_record(CaseJournalHeader { sequence: 3, previous: head.head, ..source.header }, 3);
        let entries = [delta[0].clone(), head_delta(NativeRowBody::JournalHead(head)), head_delta(make_head(&second))];
        assert_eq!(validate_case_materials_v2(&[first], &[], &entries[..2]), Ok(()));
        assert_eq!(
            validate_case_materials_v2(&[make_record(source.header, 2), second], &[], &entries),
            Err(PalwStateV2Error::DeltaMismatch("Case material missing atomic Case/head mutation"))
        );
    }

    #[test]
    fn selected_source_prefix_needs_the_whole_case_step_and_one_native_position() {
        use super::super::positive_assignment_funds::settlement::{check_delta, check_prefix};
        for operation in [3, 4] {
            let (record, entries) = fixture(operation);
            let at = record.header.origin;
            let point = PalwBlockContextV2 {
                block: crate::BlockHash::from_bytes(at.accepting_block.0),
                daa_score: at.accepted_daa,
                blue_score: at.accepted_blue_score,
                subsidy: 0,
            };
            let mut delta = PalwStateDeltaV2 { point, entries };
            let state = PalwChainStateV2::genesis();
            let prefix = |e: &[PalwDeltaEntryV2]| check_prefix(&state, point, e);
            prefix(&delta.entries).unwrap();
            check_delta(&delta).unwrap();
            for n in 1..delta.entries.len() {
                assert!(prefix(&delta.entries[..n]).is_err());
                assert!(prefix(&delta.entries[n..]).is_err());
            }
            let mut missing = delta.entries.clone();
            missing.drain(1..missing.len() - 1);
            assert!(prefix(&missing).is_err());
            let mut broken = delta.clone();
            let Some(PalwDeltaEntryV2::KernelRouteRow { key, old: Some(raw), .. }) = broken.entries.last_mut() else { unreachable!() };
            let NativeRowBody::JournalHead(mut head) = NativeRowValue::decode(key, raw).unwrap().body else { unreachable!() };
            head.history.origin.accepted_tx_ordinal += 1;
            *raw = NativeRowValue::new(NativeRowBody::JournalHead(head)).unwrap().encode().unwrap();
            assert!(check_delta(&broken).is_err());
            // A duplicate in another interval must not gain a second
            // payment right at the original transaction position.
            delta.entries.extend_from_within(..);
            assert!(check_delta(&delta).is_err());
            assert!(prefix(&delta.entries).is_err());
        }
    }

    #[test]
    fn replayed_relation_requires_its_own_packet_coverage_case_and_head() {
        use super::super::positive_assignment_funds::settlement::check_delta;
        use misaka_palw_positive_contract::{
            identity::EvidencePartId,
            rows::{CoverageState, PacketReceiptRow},
        };
        let (_, _, mut case, _, witness, mut coverage) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let at = fixture(4).0.header.origin;
        let point = PalwBlockContextV2 {
            block: crate::BlockHash::from_bytes(at.accepting_block.0),
            daa_score: at.accepted_daa,
            blue_score: at.accepted_blue_score,
            subsidy: 0,
        };
        let write = |old: Option<NativeRowBody>, body: NativeRowBody| {
            let encode = |row| NativeRowValue::new(row).unwrap().encode().unwrap();
            PalwDeltaEntryV2::KernelRouteRow {
                table: KERNEL_AUX_TABLE,
                key: body.key().encode(),
                old: old.map(encode),
                new: Some(encode(body)),
            }
        };
        case.status = misaka_palw_positive_contract::messages::ClaimStatus::Pending;
        case.positive_witness = None;
        case.witness_status = misaka_palw_positive_contract::messages::WitnessStatus::Checking;
        coverage.next_relation = 0;
        coverage.state = CoverageState::Checking;
        coverage.frame_bytes = 0;
        coverage.signatures = 0;
        let old = JournalHeadRow {
            case: case.case,
            sequence: 2,
            previous: d(43),
            head: d(44),
            history: AcceptedMaterial { origin: case.last_event, digest: d(45) },
        };
        let mut head = old;
        head.sequence += 1;
        head.previous = old.head;
        head.head = d(46);
        head.history = AcceptedMaterial { origin: at, digest: d(47) };
        let packet = PacketReceiptRow {
            witness: coverage.witness,
            first_relation: 0,
            frame: EvidencePartId(d(48)),
            author: witness.witness.author,
            signed_bytes: 80 + SIGNATURE_BYTES as u64,
            origin: at,
        };
        let mut next = coverage;
        next.last_event = at;
        next.next_relation = 1;
        next.signatures = 1;
        next.frame_bytes = 80;
        let mut delta = PalwStateDeltaV2 {
            point,
            entries: vec![
                write(None, NativeRowBody::PacketReceipt(packet)),
                write(Some(NativeRowBody::Coverage(coverage)), NativeRowBody::Coverage(next)),
                write(Some(NativeRowBody::Case(case)), NativeRowBody::Case(CaseRow { last_event: at, ..case })),
                write(Some(NativeRowBody::JournalHead(old)), NativeRowBody::JournalHead(head)),
            ],
        };
        check_delta(&delta).unwrap();
        for i in 0..4 {
            let mut broken = delta.clone();
            broken.entries.remove(i);
            assert!(check_delta(&broken).is_err());
        }
        delta.entries[0] = write(None, NativeRowBody::PacketReceipt(PacketReceiptRow { first_relation: 1, ..packet }));
        assert!(check_delta(&delta).is_err());
        // Rejection records the failed attempt, with no relation receipt.
        delta.entries.remove(0);
        next.state = CoverageState::EndedUnverified;
        next.next_relation = 0;
        delta.entries[0] = write(Some(NativeRowBody::Coverage(coverage)), NativeRowBody::Coverage(next));
        check_delta(&delta).unwrap();
    }

    #[test]
    fn case_material_census_rejects_unowned_heads_and_shifted_checkpoint_ends() {
        for operation in [3, 4] {
            let (mut record, mut entries) = fixture(operation);
            let check = |r: &PositiveCaseAcceptedMaterialV2, e: &[PalwDeltaEntryV2]| {
                validate_case_materials_v2(std::slice::from_ref(r), &[], e)
            };
            check(&record, &entries).unwrap();
            entries.push(entries.last().unwrap().clone());
            assert!(check(&record, &entries).is_err());
            entries.pop();
            let last = entries.len() - 1;
            entries.swap(last - 1, last);
            assert!(check(&record, &entries).is_err());
            entries.swap(last - 1, last);
            record.delta_end -= 1;
            assert!(check(&record, &entries).is_err());
        }
    }

    #[test]
    fn request_and_first_receipt_require_their_atomic_case_mutations() {
        for operation in [3, 4] {
            let (record, delta) = fixture(operation);
            let records = [record];
            assert_eq!(validate_case_materials_v2(&records, &[], &delta), Ok(()), "op {operation}");
            let mut absent = delta.clone();
            absent.remove(if operation == 3 { 1 } else { 2 });
            let mut absent_record = fixture(operation).0;
            absent_record.delta_end = absent.len();
            assert!(validate_case_materials_v2(&[absent_record], &[], &absent).is_err());
            let mut orphan = delta.clone();
            orphan.push(delta[1].clone());
            assert!(validate_case_materials_v2(&records, &[], &orphan).is_err());
            assert!(validate_case_materials_v2(&[], &[], &[delta[1].clone()]).is_err());
            let view = CaseJournalRecordView::decode(&records[0].raw, records[0].limits).unwrap();
            assert!(validate_source_case_material_v2(view, operation, &delta, 1).is_err());
        }
    }
}
