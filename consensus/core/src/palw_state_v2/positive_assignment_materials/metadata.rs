//! A metadata receipt is a writer event, not a second operation or spend.
//! Match its exact forward image before staging. Redo and undo inspect the
//! same three rows even when only the selected delta is available.
use super::*;
use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2;
use crate::palw_state_v2::positive_assignment_funds::settlement::check_frame_head;
use misaka_palw_positive_contract::rows::AcceptedOrigin;

fn mismatch() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("Assignment metadata differs from its executed control")
}

impl AssignmentControlBoundaryV2 {
    pub fn check_admission_parent_v2(
        child: &AssignmentJournalHeaderV2,
        parent: &AssignmentJournalHeaderV2,
    ) -> Result<(), PalwStateV2Error> {
        if !matches!(parent.kind, AssignmentJournalEventKindV2::Open | AssignmentJournalEventKindV2::JoinProver)
            || !child.is_receipt_of(parent.origin)
            || child.assignment != parent.assignment
            || parent.origin.event_ordinal != 0
        {
            return Err(mismatch());
        }
        Ok(())
    }

    /// The second event reuses the actual input images of its Open or Join.
    /// Neither envelope supplies an independent source of authority.
    pub fn check_admission_inputs_v2(
        &self,
        child: &AssignmentJournalHeaderV2,
        receipt: &AssignmentMetadataReceiptV2,
        previous: &AssignmentJournalRecordViewV2<'_>,
    ) -> Result<(), PalwStateV2Error> {
        let parent = previous.header();
        let (prior, body) =
            Self::native_body_from_record_data_v2(previous, previous.payload().len() as u64).map_err(|_| mismatch())?;
        self.check_admission_pair_v2(child, receipt, &parent, &prior, u64::try_from(body.len()).map_err(|_| mismatch())?)
    }

    /// A forward snapshot retains only the immediately preceding decoded
    /// boundary and canonical length, never another full journal payload.
    pub fn check_admission_pair_v2(
        &self,
        child: &AssignmentJournalHeaderV2,
        receipt: &AssignmentMetadataReceiptV2,
        parent: &AssignmentJournalHeaderV2,
        prior: &Self,
        body_bytes: u64,
    ) -> Result<(), PalwStateV2Error> {
        Self::check_admission_parent_v2(child, parent)?;
        receipt.check_shape(self.assignment).map_err(|_| mismatch())?;
        // The canonical operation is billed once. The enclosing envelope,
        // signatures in the carrier inputs and journal header are not its body.
        if receipt.purpose != AssignmentMetadataPurposeV2::Admission
            || receipt.bytes != body_bytes
            || prior.origin != parent.origin
            || receipt.fee == 0
            || child.previous != parent.id()
            || parent.ordinal.checked_add(1) != Some(child.ordinal)
            || child.origin != self.origin
            || child.assignment != self.assignment
            || prior.assignment != self.assignment
            || prior.selected_parent != self.selected_parent
            || prior.input_count != self.input_count
            || prior.populated_inputs != self.populated_inputs
            || prior.fee != self.fee
            || prior.before_delta_end >= self.before_delta_end
            || prior.pre_event_root == self.pre_event_root
        {
            return Err(mismatch());
        }
        Ok(())
    }

    pub fn metadata_position_v2(
        purpose: AssignmentMetadataPurposeV2,
        header: &AssignmentJournalHeaderV2,
        prior: AcceptedOrigin,
    ) -> bool {
        header.kind == AssignmentJournalEventKindV2::MetadataReceipt
            && match purpose {
                AssignmentMetadataPurposeV2::Admission => header.is_receipt_of(prior),
                AssignmentMetadataPurposeV2::FixedMetadataRetention => assignment_tx_precedes_v2(prior, header.origin),
            }
    }

    /// The restored prefix must actually contain the prior Assignment
    /// and head. A matching pair of invented CAS images is insufficient.
    pub fn check_archived_admission_v2(
        &self,
        prefix: &PalwChainStateV2,
        frame: &AssignmentJournalFrameRow,
        receipt: &AssignmentMetadataReceiptV2,
        delta: &PalwStateDeltaV2,
        material: &crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
        original: &NativeAcceptedCaseCarriageV2,
    ) -> Result<(), PalwStateV2Error> {
        if receipt.purpose != AssignmentMetadataPurposeV2::Admission || prefix.state_root().as_bytes() != self.pre_event_root.0 {
            return Err(mismatch());
        }
        let end = self.check_metadata_delta_v2(frame, receipt, delta)?;
        let body = original.transaction().payload.strip_prefix(&[1, 0, 176]).ok_or_else(mismatch)?;
        if !frame.header.is_receipt_of(original.origin()) || original.origin().event_ordinal != 0 {
            return Err(mismatch());
        }
        // The archive already checked the whole preceding control. Reuse
        // only that control's own fee leg for the billing ceiling.
        let personal = if frame.header.ordinal == 1 {
            None
        } else {
            let start = end - 3;
            let count = 6 + usize::from(material.funding_relay.requires_relay());
            let from = start.checked_sub(count).ok_or_else(mismatch)?;
            Some(super::super::positive_assignment_funds::settlement::check_join_material(
                &delta.entries[from..start],
                body,
                Some(original.transaction()),
            )?)
        };
        material.check_admission_charge_v2(receipt, body, personal).ok_or_else(mismatch)?;
        let aux = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
        for entry in &delta.entries[end - 3..end] {
            let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, .. } = entry else { return Err(mismatch()) };
            if aux.get(&(KERNEL_AUX_TABLE, key.clone())) != old.as_ref() {
                return Err(mismatch());
            }
        }
        Ok(())
    }

    /// The same block and both clocks are mandatory before persistence
    /// and when recovering an earlier executed prefix.
    pub fn check_metadata_delta_v2(
        &self,
        frame: &AssignmentJournalFrameRow,
        receipt: &AssignmentMetadataReceiptV2,
        delta: &PalwStateDeltaV2,
    ) -> Result<usize, PalwStateV2Error> {
        if self.origin.accepting_block.0 != delta.point.block.as_bytes()
            || self.origin.accepted_daa != delta.point.daa_score
            || self.origin.accepted_blue_score != delta.point.blue_score
        {
            return Err(mismatch());
        }
        self.check_metadata_writes_v2(frame, receipt, &delta.entries)
    }

    /// Check a decoded literal against its bounded slice. Return the first
    /// index after this event, independently of caller-supplied delta ends.
    pub(super) fn check_metadata_writes_v2(
        &self,
        frame: &AssignmentJournalFrameRow,
        receipt: &AssignmentMetadataReceiptV2,
        entries: &[PalwDeltaEntryV2],
    ) -> Result<usize, PalwStateV2Error> {
        let start = usize::try_from(self.before_delta_end).map_err(|_| mismatch())?;
        let end = start.checked_add(3).ok_or_else(mismatch)?;
        let [_, literal, head] = entries.get(start..end).ok_or_else(mismatch)? else { return Err(mismatch()) };
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) } = literal else {
            return Err(mismatch());
        };
        let prior = check_frame_head(frame, head)?.ok_or_else(mismatch)?;
        if frame.header.origin != self.origin
            || frame.header.assignment != self.assignment
            || receipt.assignment != self.assignment
            || !Self::metadata_position_v2(receipt.purpose, &frame.header, prior)
            || NativeRowValue::decode(key, raw).map_err(|_| mismatch())?.body != NativeRowBody::AssignmentJournalFrame(*frame)
        {
            return Err(mismatch());
        }
        if receipt.provider != check_metadata_group(frame, prior, entries, start)? {
            return Err(mismatch());
        }
        Ok(end)
    }
}

// Replay may only have the forward delta, not the retained invoice.
// Same-carrier events require both halves of the append in this delta.
// Never infer a retention payment from the absence of the first half.
pub(in crate::palw_state_v2) fn check_metadata_group(
    frame: &AssignmentJournalFrameRow,
    prior: AcceptedOrigin,
    entries: &[PalwDeltaEntryV2],
    start: usize,
) -> Result<misaka_palw_positive_contract::identity::PrincipalId, PalwStateV2Error> {
    let [entry, _, head] = entries.get(start..start.checked_add(3).ok_or_else(mismatch)?).ok_or_else(mismatch)? else {
        return Err(mismatch());
    };
    if frame.header.is_receipt_of(prior) {
        // The admission must begin immediately after the actual
        // operation's frame and head, even on archive-only replay.
        let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) }) =
            start.checked_sub(2).and_then(|i| entries.get(i))
        else {
            return Err(mismatch());
        };
        let NativeRowBody::AssignmentJournalFrame(parent) = NativeRowValue::decode(key, raw).map_err(|_| mismatch())?.body else {
            return Err(mismatch());
        };
        AssignmentControlBoundaryV2::check_admission_parent_v2(&frame.header, &parent.header)?;
        if parent.header.id() != frame.header.previous {
            return Err(mismatch());
        }
        let PalwDeltaEntryV2::KernelRouteRow { old: Some(before), .. } = head else { return Err(mismatch()) };
        let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key: prev_key, new: Some(after), .. }) =
            start.checked_sub(1).and_then(|i| entries.get(i))
        else {
            return Err(mismatch());
        };
        if before != after
            || !matches!(NativeRowValue::decode(prev_key, after).map_err(|_| mismatch())?.body,
                NativeRowBody::AssignmentJournalHead(h) if h.last_frame == frame.header.previous && h.assignment == frame.header.assignment)
        {
            return Err(mismatch());
        }
    }

    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(old), new: Some(new) } = entry else {
        return Err(mismatch());
    };
    let NativeRowBody::Assignment(mut before) = NativeRowValue::decode(key, old).map_err(|_| mismatch())?.body else {
        return Err(mismatch());
    };
    if before.last_event != prior || before.id() != frame.header.assignment {
        return Err(mismatch());
    }
    before.last_event = frame.header.origin;
    let worker = misaka_palw_positive_contract::identity::principal(&before.worker_key);
    if NativeRowValue::decode(key, new).map_err(|_| mismatch())?.body != NativeRowBody::Assignment(before) {
        return Err(mismatch());
    }
    Ok(worker)
}
