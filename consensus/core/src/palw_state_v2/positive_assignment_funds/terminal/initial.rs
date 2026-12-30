//! The same selected originals serve the legacy receipt path and the
//! versioned closing fold. A cancellation/expiry is not a payment, and an
//! accepted Use cannot be substituted for the actual first Case transaction.
use super::*;
use crate::{
    palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2,
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2, palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
};
use misaka_palw_positive_contract::assignment::{
    journal::{
        ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalEventKindV2 as K, AssignmentJournalHeaderV2,
        AssignmentJournalRecordViewV2,
    },
    rows::AssignmentStatusV2 as Status,
};

fn missing() -> PalwStateV2Error {
    PalwStateV2Error::NativeContextUnavailable(HistoryUnavailable)
}

#[derive(Clone, Copy)]
pub(super) enum Journal<'a> {
    Used {
        archive: &'a NativeCommittedAssignedCaseV2,
        bind_index: usize,
    },
    Unused {
        carrier: &'a NativeAcceptedCaseCarriageV2,
        controls: &'a [NativeCommittedAssignmentRecordV2],
        legacy_close: Option<usize>,
    },
}

impl<'a> Journal<'a> {
    pub(super) fn admissions(self) -> (&'a NativeAcceptedCaseCarriageV2, &'a [NativeCommittedAssignmentRecordV2]) {
        match self {
            Self::Used { archive, .. } => (archive.open_carriage(), archive.assignment_records()),
            Self::Unused { carrier, controls, .. } => (carrier, controls),
        }
    }

    pub(super) fn case(self) -> Option<&'a NativeCommittedAssignedCaseV2> {
        match self {
            Self::Used { archive, .. } => Some(archive),
            Self::Unused { .. } => None,
        }
    }
}

fn index(ordinal: u64, controls: usize) -> Result<usize, PalwStateV2Error> {
    // Open is retained separately, so the first control has ordinal one.
    let n = ordinal.checked_sub(1).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| refused("invalid control ordinal"))?;
    if n >= controls {
        return Err(missing());
    }
    Ok(n)
}

fn same_checkpoint(a: AssignmentControlBoundaryV2, b: AssignmentCaseBoundaryV2) -> bool {
    a == b.assignment_control_v2(a.assignment)
}

fn bind_control(
    raw: &[u8],
    max: u64,
    bind: AssignmentJournalHeaderV2,
    boundary: AssignmentCaseBoundaryV2,
) -> Result<(AssignmentControlBoundaryV2, &[u8]), PalwStateV2Error> {
    if u64::from(bind.payload_bytes) > max {
        return Err(refused("BindResult exceeds original frame cap"));
    }
    let extent = u64::from(bind.payload_bytes) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
    let data = AssignmentJournalRecordViewV2::decode(raw, extent).map_err(refused)?;
    let (control, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&data, max).map_err(refused)?;
    if bind.kind != K::BindResult || data.header() != bind || !same_checkpoint(control, boundary) {
        return Err(refused("original BindResult differs from Case boundary"));
    }
    Ok((control, body))
}

fn close_index(status: Status, count: usize, paid: Option<AcceptedMaterial>) -> Result<usize, PalwStateV2Error> {
    if !matches!(status, Status::Cancelled | Status::ExpiredUnconsumed) {
        return Err(refused("unused controls without a selected cancellation or expiry"));
    }
    count.checked_sub(1 + usize::from(paid.is_some())).ok_or_else(missing)
}

impl NativeCommittedAssignedCaseV2 {
    /// Cross-check the *retained* controls used by the Case factory.
    /// The result borrows an actual selected prefix, not a closure permit.
    pub fn original_result_prefix_v2<'a>(
        &'a self,
        state: &'a PalwChainStateV2,
        bind: AssignmentJournalHeaderV2,
        boundary: AssignmentCaseBoundaryV2,
    ) -> Result<&'a PalwChainStateV2, PalwStateV2Error> {
        History::used(state, self, bind, boundary)?.bind_prefix()
    }
}

impl<'a> History<'a, ()> {
    /// The selected Case header and its Use have already been joined by
    /// initial_assigned_case_bind_header_v2. Resolve that exact ordinal in
    /// the independently retained Assignment controls, not the latest one.
    pub(in crate::palw_state_v2) fn used(
        prefix: &'a PalwChainStateV2,
        archive: &'a NativeCommittedAssignedCaseV2,
        bind: AssignmentJournalHeaderV2,
        boundary: AssignmentCaseBoundaryV2,
    ) -> Result<Self, PalwStateV2Error> {
        let open = archive.material();
        let row = archive.assignment();
        let pin = archive.pin();
        let records = archive.assignment_records();
        if bind.kind != K::BindResult
            || bind.assignment != row.id()
            || open.assignment != row.id()
            || archive.open_carriage().origin() != row.origin
            || open.origin != row.origin
            || row.status != (Status::Consumed { case: pin.case, result: pin.result })
            || boundary.case != pin.case
            || !precedes(row.origin, bind.origin)
            || records.len() >= open.assignment_policy.max_history_frames as usize
        {
            return Err(refused("BindResult differs from original Assignment or Case"));
        }
        let at = index(bind.ordinal, records.len())?;
        let record = &records[at];
        let (control, body) = bind_control(record.raw(), open.assignment_policy.max_frame_bytes, bind, boundary)?;
        let actual = record.carriage();
        let first = archive.records().first().ok_or_else(missing)?.carriage();
        if actual.origin() != bind.origin
            || first.origin() != bind.origin
            || actual.selected_parent().as_bytes() != control.selected_parent.0
            || actual.fee() != control.fee
            || usize::try_from(control.input_count).ok() != Some(actual.entries().len())
            || !first.matches_signed_carrier_v2(actual.transaction(), actual.entries(), actual.fee(), actual.selected_parent())
            || first.prefix_state().map_err(|_| missing())?.state_root().as_bytes() != control.pre_event_root.0
            || actual.transaction().payload.get(3..) != Some(body)
            || actual.prefix_state().map_err(|_| missing())?.state_root().as_bytes() != control.pre_event_root.0
            || records.last().is_none_or(|entry| entry.carriage().origin() != row.last_event)
        {
            return Err(refused("Assignment and Case retain different BindResult originals"));
        }
        Ok(Self { prefix, open, journal: Journal::Used { archive, bind_index: at }, phase: () })
    }

    /// Bind the archive to the actual selected head. Only the original
    /// r1 path can infer a close from the length of the payment suffix.
    /// The full inventory obtains its decision from the ordered projection.
    pub(in crate::palw_state_v2) fn unused(
        prefix: &'a PalwChainStateV2,
        rooted: &PositiveAssignmentRowsV2,
        open: &'a AssignmentAdmissionMaterialV2,
        carrier: &'a NativeAcceptedCaseCarriageV2,
        controls: &'a [NativeCommittedAssignmentRecordV2],
    ) -> Result<Self, PalwStateV2Error> {
        let row = &rooted.assignment;
        let head = rooted.journal;
        if !matches!(row.status, Status::Cancelled | Status::ExpiredUnconsumed)
            || controls.is_empty()
            || rooted.use_row.is_some()
            || row.id() != open.assignment
            || head.assignment != open.assignment
            || row.origin != open.origin
            || carrier.origin() != row.origin
            || row.last_event != head.origin
            || head.next_ordinal > u64::from(open.assignment_policy.max_history_frames)
            || head.next_ordinal.checked_sub(1) != u64::try_from(controls.len()).ok()
            || controls.last().is_none_or(|c| c.carriage().origin() != head.origin)
        {
            return Err(refused("unused history differs from selected Open, close or payment"));
        }
        let legacy_close = if (open.version, open.revision) == (2, 1) {
            let last = rooted.funding.last_settlement;
            let n = close_index(row.status, controls.len(), last)?;
            let terminal = controls[n].carriage();
            if !matches!(
                (row.status, terminal.transaction().payload.get(7)),
                (Status::Cancelled, Some(10)) | (Status::ExpiredUnconsumed, Some(11))
            ) || last.is_some_and(|paid| paid.origin != head.origin || !precedes(terminal.origin(), paid.origin))
            {
                return Err(refused("r1 close differs from the original first-return suffix"));
            }
            Some(n)
        } else {
            open.check_row(row).map_err(refused)?;
            None
        };
        Ok(Self { prefix, open, journal: Journal::Unused { carrier, controls, legacy_close }, phase: () })
    }

    pub(in crate::palw_state_v2) fn first_return(&self) -> Result<&'a [NativeCommittedAssignmentRecordV2], PalwStateV2Error> {
        let Journal::Unused { controls, legacy_close: Some(close_index), .. } = self.journal else {
            return Err(refused("first unused return requires its original r1 close"));
        };
        if close_index.checked_add(1) != Some(controls.len()) {
            return Err(refused("first unused return requires the terminal control, not a prior payment"));
        }
        Ok(controls)
    }

    fn bind_prefix(&self) -> Result<&'a PalwChainStateV2, PalwStateV2Error> {
        let Journal::Used { archive, bind_index } = self.journal else { return Err(missing()) };
        archive.assignment_records().get(bind_index).ok_or_else(missing)?.carriage().prefix_state().map_err(|_| missing())
    }

    // Private to the monetary owner. The r1 writer supplies neither the
    // signed dedicated reservation nor the authenticated fixed originals.
    // Never substitute a transaction's receipt list or ordinary spare space.
    pub(in super::super) fn first_archive(
        self,
        context: &'a PalwBlockContextV2,
        close: AcceptedMaterial,
        extension: &super::super::successor::OriginalJoin<'a>,
        entries: &'a [metadata::Original<'a>],
    ) -> Option<NativeAssignmentFullHistoryV2<'a>> {
        // The original r1 material has no explicit §11 undertaking,
        // even on a network that already requires relay registration.
        if (self.open.version, self.open.revision) == (2, 1) {
            return None;
        }
        let rooted = PositiveRowsV2::new(self.prefix).assignment(self.open.assignment).ok()?;
        let poster = entries.first()?;
        if extension.material != self.open
            || poster.manifest != extension.poster_manifest
            || !poster.matches_open(&self.open.money.usage)
        {
            return None;
        }
        // Restore the allowance at the last accepted Join. A later
        // cancellation or failure cannot legitimize consuming reservations
        // that were still needed at admission. The poster is not a Join.
        let rows = PositiveRowsV2::new(self.prefix);
        let (limits, terminal) = extension.check_open(&rooted.assignment, &rows, entries.len().checked_sub(1)?).ok()?;
        // Do not allocate or project a closing archive when the selected
        // Open/Join is missing its own native service event. The same
        // pair is checked again on the actual closing prefix.
        // Only the accepted prefix is billed.
        for (ordinal, (fixed, accepted)) in extension.fixed.get(..entries.len())?.iter().zip(entries).enumerate() {
            accepted.check_admission_slot(self.journal, &rows, self.open.assignment)?;
            if ordinal > 0 {
                let earlier = accepted.join?;
                extension.incremental(ordinal, earlier.catalogue, earlier.measured)?;
            }
            if !fixed.matches(accepted.manifest, accepted.items, accepted.split, accepted.measured.retained_bytes) {
                return None;
            }
        }
        // Only the accepted Open supplies the catalogue order, aggregate
        // allowance and terminal reservation. Entries are checked against
        // the selected physical admissions in the closing fold below.
        let fixed = metadata::Originals { entries, catalogues: extension.catalogues, limits };
        let reserved = extension.terminal_bytes;
        let history = History {
            prefix: self.prefix,
            open: self.open,
            journal: self.journal,
            phase: AtClose { context, close, fixed, reserved, terminal, crossing: None },
        };
        let request = history.full_archive(self.prefix)?;
        request.native_terminal_headroom_v2()?;
        // This request cannot project or pay. Reconstruct and size the
        // closure only after the processor supplies the selected headers.
        Some(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::{CaseId, PUBKEY_BYTES};

    #[test]
    fn bind_result_ordinal_skips_open_and_never_falls_back_to_the_last_control() {
        assert!(index(0, 2).is_err());
        assert!(matches!(index(1, 0), Err(PalwStateV2Error::NativeContextUnavailable(_))));
        assert_eq!(index(1, 2).unwrap(), 0);
        assert_eq!(index(2, 2).unwrap(), 1);
        assert!(index(3, 2).is_err());
        assert!(index(u64::MAX, 2).is_err());
    }

    #[test]
    fn first_case_and_assignment_need_the_same_parent_inputs_and_execution_position() {
        let (row, tx, mut entries, _) = fixture(&[2; PUBKEY_BYTES]);
        let mut origin = row.funding_origin;
        origin.carrier_transaction.0 = tx.id().as_bytes();
        let parent = Hash64::from_u64_word(12);
        let root = Hash64::from_u64_word(13);
        let control = |entries: &[UtxoEntry]| {
            AssignmentControlBoundaryV2::from_actual_data_v2(row.assignment, origin, parent, root, 7, entries, 10).unwrap()
        };
        let case =
            AssignmentCaseBoundaryV2::from_actual_data_v2(CaseId(Digest([4; 64])), origin, parent, root, 7, &entries, 10).unwrap();
        let a = control(&entries);
        assert!(same_checkpoint(a, case));
        assert!(!same_checkpoint(AssignmentControlBoundaryV2 { before_delta_end: 8, ..a }, case));
        assert!(!same_checkpoint(AssignmentControlBoundaryV2 { fee: 11, ..a }, case));
        let mut other = a;
        other.selected_parent.0[0] ^= 1;
        assert!(!same_checkpoint(other, case));
        other = a;
        other.pre_event_root.0[0] ^= 1;
        assert!(!same_checkpoint(other, case));
        entries.reverse();
        assert!(!same_checkpoint(control(&entries), case));
        assert!(!same_checkpoint(control(&entries[..1]), case));
    }

    #[test]
    fn retained_bind_reopens_only_the_selected_literal_control_under_the_original_cap() {
        use misaka_palw_positive_contract::assignment::{
            control_material::encode_assignment_control_v2, journal::encode_assignment_journal_record_v2,
        };
        let (row, tx, entries, _) = fixture(&[3; PUBKEY_BYTES]);
        let mut at = row.funding_origin;
        at.carrier_transaction.0 = tx.id().as_bytes();
        let parent = Hash64::from_u64_word(11);
        let root = Hash64::from_u64_word(18);
        let control = AssignmentControlBoundaryV2::from_actual_data_v2(row.assignment, at, parent, root, 3, &entries, 10).unwrap();
        let case = AssignmentCaseBoundaryV2::from_actual_data_v2(CaseId(Digest([5; 64])), at, parent, root, 3, &entries, 10).unwrap();
        // Only control framing is under test. The native admission checks
        // the original op9 body against the funded Result separately.
        let body = [2, 0, 1, 0, 9, 7];
        let payload = encode_assignment_control_v2(&control.canonical_bytes().unwrap(), &body, 8192).unwrap();
        let max = payload.len() as u64;
        let bind = assignment_frame_v2(row.assignment, 2, Digest([1; 64]), K::BindResult, at, &payload, max).unwrap().header;
        let mut raw = encode_assignment_journal_record_v2(bind, &payload, 8192).unwrap();
        assert_eq!(bind_control(&raw, max, bind, case).unwrap(), (control, body.as_slice()));
        assert!(bind_control(&raw, max - 1, bind, case).is_err());
        assert!(bind_control(&raw, max, AssignmentJournalHeaderV2 { ordinal: 1, ..bind }, case).is_err());
        assert!(bind_control(&raw, max, bind, AssignmentCaseBoundaryV2 { before_delta_end: 4, ..case }).is_err());
        *raw.last_mut().unwrap() ^= 1;
        assert!(bind_control(&raw, max, bind, case).is_err());
    }

    #[test]
    fn unused_terminal_is_immediately_before_the_optional_first_refund() {
        let (row, ..) = fixture(&[3; PUBKEY_BYTES]);
        for status in [Status::Cancelled, Status::ExpiredUnconsumed] {
            assert!(close_index(status, 0, None).is_err());
            assert_eq!(close_index(status, 1, None).unwrap(), 0);
            assert_eq!(close_index(status, 3, None).unwrap(), 2);
            assert!(close_index(status, 1, Some(row.reservation)).is_err());
            assert_eq!(close_index(status, 4, Some(row.reservation)).unwrap(), 2);
        }
        assert!(close_index(Status::Open, 1, None).is_err());
    }
}
