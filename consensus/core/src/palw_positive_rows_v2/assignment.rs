//! Current rooted assignment DTO reader. Structural/signature checks are not
//! accepted-prefix, lock, lease, computation or selected-verifier authority.
use super::*;
use misaka_palw_positive_contract::assignment::{AssignmentId, journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, rows::*};

/// Exact byte extents committed by the current rooted Assignment history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssignmentJournalExtentV2 {
    pub record_bytes: u64,
    pub largest_record_bytes: u64,
}

/// Full selected histories know the preceding event kind. A receipt
/// sharing a carrier must have the same parent as in native delta replay.
/// Independent retention transactions keep their own acceptance slots.
/// The caller compares frame hashes and ordinals separately. A return
/// value of None denotes an adjacent admission, never a new carrier.
pub fn assignment_frame_carrier_v2(
    prior: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    next: &AssignmentJournalFrameRow,
) -> Result<Option<AcceptedOrigin>, PositiveRowErrorV2> {
    use misaka_palw_positive_contract::assignment::journal::AssignmentJournalEventKindV2 as Kind;
    if next.header.kind != Kind::MetadataReceipt && next.header.origin.event_ordinal != 0 {
        return Err(PositiveRowErrorV2::InconsistentLinks);
    }
    if crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(prior.origin, next.header.origin) {
        return Ok(Some(next.header.origin));
    }
    crate::palw_state_v2::AssignmentControlBoundaryV2::check_admission_parent_v2(&next.header, prior)
        .map_err(|_| PositiveRowErrorV2::InconsistentLinks)?;
    Ok(None)
}

fn measure_assignment_journal_v2(
    head: &AssignmentJournalHeadRow,
    open_origin: AcceptedOrigin,
    maximum_frames: u64,
    maximum_record_bytes: u64,
    maximum_total_bytes: u64,
    mut read: impl FnMut(u64) -> Result<AssignmentJournalFrameRow, PositiveRowErrorV2>,
) -> Result<AssignmentJournalExtentV2, PositiveRowErrorV2> {
    if head.next_ordinal == 0 || open_origin.event_ordinal != 0 {
        return Err(PositiveRowErrorV2::InconsistentLinks);
    }
    if head.next_ordinal > maximum_frames {
        return Err(ContractError::Budget.into());
    }
    let mut extent = AssignmentJournalExtentV2::default();
    let mut prior: Option<AssignmentJournalHeadRow> = None;
    let mut previous_header = None;
    for ordinal in 0..head.next_ordinal {
        let frame = read(ordinal)?;
        if frame.header.assignment != head.assignment
            || frame.header.ordinal != ordinal
            || (ordinal == 0 && frame.header.origin != open_origin)
        {
            return Err(PositiveRowErrorV2::InconsistentLinks);
        }
        if let Some(header) = &previous_header {
            assignment_frame_carrier_v2(header, &frame)?;
        }
        let bytes = u64::from(frame.header.payload_bytes) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        extent.record_bytes = extent
            .record_bytes
            .checked_add(bytes)
            .filter(|n| *n <= maximum_total_bytes && bytes <= maximum_record_bytes)
            .ok_or(ContractError::Budget)?;
        extent.largest_record_bytes = extent.largest_record_bytes.max(bytes);
        previous_header = Some(frame.header);
        prior = Some(frame.append_to(prior.as_ref(), head.retention_until_daa)?);
    }
    if prior.as_ref() != Some(head) {
        return Err(PositiveRowErrorV2::InconsistentLinks);
    }
    Ok(extent)
}

/// Walk the complete r1 pre-return prefix. This is a structural read of
/// a restored state: bound it by the available keys and wire widths. The
/// writer additionally needs the signed policy, control bodies and roles.
pub(crate) fn unused_close_frame_v2(
    head: &AssignmentJournalHeadRow,
    origin: AcceptedOrigin,
    keys: usize,
    mut read: impl FnMut(u64) -> Result<AssignmentJournalFrameRow, PositiveRowErrorV2>,
) -> Result<AssignmentJournalFrameRow, PositiveRowErrorV2> {
    use misaka_palw_positive_contract::assignment::journal::AssignmentJournalEventKindV2 as Kind;
    let wrong = PositiveRowErrorV2::InconsistentLinks;
    let end = head.next_ordinal.checked_sub(1).filter(|&n| n > 0).ok_or(wrong)?;
    let limit = u64::try_from(keys).map_err(|_| wrong)?.min(u64::from(u32::MAX));
    let max_record = u64::from(u32::MAX) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
    let mut close = None;
    measure_assignment_journal_v2(head, origin, limit, max_record, u64::MAX, |ordinal| {
        let frame = read(ordinal)?;
        match frame.header.kind {
            Kind::Open if ordinal == 0 => {}
            Kind::JoinProver if ordinal < end => {}
            Kind::Cancel | Kind::Expire if ordinal == end => close = Some(frame),
            _ => return Err(wrong),
        }
        Ok(frame)
    })?;
    close.ok_or(wrong)
}

/// Check a projected list against the accepted journal. A joined account
/// supplies its funding origin, never a local index or a replacement clock.
/// An unavailable item is distinct from the end of the list.
fn ordered_history(
    head: &AssignmentJournalHeadRow,
    origin: AcceptedOrigin,
    use_row: Option<AssignmentUseRow>,
    status: AssignmentStatusV2,
    max_frames: u64,
    max_record: u64,
    total_bytes: u64,
    mut joins: impl Iterator<Item = Option<AcceptedOrigin>>,
    mut read: impl FnMut(u64) -> Result<AssignmentJournalFrameRow, PositiveRowErrorV2>,
) -> Result<Option<AssignmentJournalFrameRow>, PositiveRowErrorV2> {
    use misaka_palw_positive_contract::assignment::journal::AssignmentJournalEventKindV2 as Kind;
    let wrong = PositiveRowErrorV2::InconsistentLinks;
    // Keep the actual accepted decision. A later A/J debit or independent
    // retention receipt can be the tip without changing this authority.
    let mut close = None;
    let mut step = AssignmentStatusV2::Open;
    measure_assignment_journal_v2(head, origin, max_frames, max_record, total_bytes, |i| {
        let frame = read(i)?;
        let event = frame.header.origin;
        match frame.header.kind {
            Kind::Open if i == 0 => {}
            Kind::JoinProver if matches!(step, AssignmentStatusV2::Open | AssignmentStatusV2::Consumed { .. }) => {
                if joins.next() != Some(Some(event)) {
                    return Err(wrong);
                }
            }
            Kind::BindResult if step == AssignmentStatusV2::Open => {
                let u = use_row.ok_or(wrong)?;
                if u.assignment != head.assignment
                    || u.origin != event
                    || u.binding.origin != event
                    || u.binding.digest != frame.header.id()
                {
                    return Err(wrong);
                }
                step = AssignmentStatusV2::Consumed { case: u.case, result: u.result };
            }
            Kind::Cancel | Kind::Expire if step == AssignmentStatusV2::Open => {
                close = Some(frame);
                step = if frame.header.kind == Kind::Cancel {
                    AssignmentStatusV2::Cancelled
                } else {
                    AssignmentStatusV2::ExpiredUnconsumed
                };
            }
            Kind::MetadataReceipt | Kind::Settlement => {}
            _ => return Err(wrong),
        }
        Ok(frame)
    })?;
    if status != step || joins.next().is_some() || use_row.is_some() != matches!(step, AssignmentStatusV2::Consumed { .. }) {
        return Err(wrong);
    }
    Ok(close)
}

/// Role keys are sorted by bond, not by admission. Check every role even
/// when only one actor is requested. Historical frames may still refer to
/// a retired prover, but new work has exactly one current assignee.
#[derive(Default)]
pub(crate) struct ProverHead {
    initial: bool,
    active: Option<AcceptedOrigin>,
    last_retired: Option<AcceptedOrigin>,
}

impl ProverHead {
    pub(crate) fn observe(&mut self, role: &AssignmentRoleRow, open: AcceptedOrigin) -> Result<(), PositiveRowErrorV2> {
        use misaka_palw_positive_contract::assignment::AssignmentRoleV2;
        if role.role != AssignmentRoleV2::Prover {
            return Err(PositiveRowErrorV2::WrongRowKind);
        }
        let joined = matches!(role.authorization, AssignmentRoleAuthorizationV2::Joined(_));
        self.record(open, role.origin, joined, role.retired)
    }

    fn record(&mut self, open: AcceptedOrigin, at: AcceptedOrigin, joined: bool, retired: bool) -> Result<(), PositiveRowErrorV2> {
        use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2 as before;
        let wrong = PositiveRowErrorV2::InconsistentLinks;
        if at.event_ordinal != 0 {
            return Err(wrong);
        }
        if joined {
            if !before(open, at) {
                return Err(wrong);
            }
        } else {
            if self.initial || open != at {
                return Err(wrong);
            }
            self.initial = true;
        }
        if retired {
            match self.last_retired {
                Some(p) if before(at, p) => {}
                Some(p) if !before(p, at) => return Err(wrong),
                _ => self.last_retired = Some(at),
            }
        } else if self.active.replace(at).is_some() {
            return Err(wrong);
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<AcceptedOrigin, PositiveRowErrorV2> {
        let active = self.active.ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
        if !self.initial
            || self.last_retired.is_some_and(|r| !crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(r, active))
        {
            return Err(PositiveRowErrorV2::InconsistentLinks);
        }
        Ok(active)
    }
}

pub struct PositiveAssignmentRowsV2 {
    pub assignment: AssignmentRow,
    pub funding: AssignmentFundingRow,
    pub use_row: Option<AssignmentUseRow>,
    pub journal: AssignmentJournalHeadRow,
}
impl PositiveRowsV2<'_> {
    /// Walk at most the original frame budget using exact native keys. This
    /// prices rooted metadata only; the owner still checks every literal byte.
    pub fn assignment_journal_extent_v2(
        &self,
        head: &AssignmentJournalHeadRow,
        open_origin: AcceptedOrigin,
        maximum_frames: u64,
        maximum_record_bytes: u64,
        maximum_total_bytes: u64,
    ) -> Result<AssignmentJournalExtentV2, PositiveRowErrorV2> {
        measure_assignment_journal_v2(head, open_origin, maximum_frames, maximum_record_bytes, maximum_total_bytes, |ordinal| {
            let key = NativeRowKey::AssignmentJournalFrame { assignment: head.assignment, ordinal };
            match self.required(key)? {
                NativeRowBody::AssignmentJournalFrame(frame) => Ok(frame),
                _ => Err(PositiveRowErrorV2::WrongRowKind),
            }
        })
    }

    pub(crate) fn check_assignment_projection_v2(
        &self,
        rooted: &PositiveAssignmentRowsV2,
        policy: &misaka_palw_positive_contract::assignment::policy::AssignmentPolicyV2,
        total_bytes: u64,
        joins: impl Iterator<Item = Option<AcceptedOrigin>>,
    ) -> Result<Option<AssignmentJournalFrameRow>, PositiveRowErrorV2> {
        let row = &rooted.assignment;
        let assignment = row.id();
        if row.assignment_policy != policy.id() || row.last_event != rooted.journal.origin || rooted.journal.assignment != assignment {
            return Err(PositiveRowErrorV2::InconsistentLinks);
        }
        ordered_history(
            &rooted.journal,
            row.origin,
            rooted.use_row,
            row.status,
            u64::from(policy.max_history_frames),
            policy.max_frame_bytes.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64).ok_or(ContractError::Budget)?,
            total_bytes,
            joins,
            |ordinal| match self.required(NativeRowKey::AssignmentJournalFrame { assignment, ordinal })? {
                NativeRowBody::AssignmentJournalFrame(frame) => Ok(frame),
                _ => Err(PositiveRowErrorV2::WrongRowKind),
            },
        )
    }

    pub fn assignment(&self, id: AssignmentId) -> Result<PositiveAssignmentRowsV2, PositiveRowErrorV2> {
        let NativeRowBody::Assignment(assignment) = self.required(NativeRowKey::Assignment(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentFunding(funding) = self.required(NativeRowKey::AssignmentFunding(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let NativeRowBody::AssignmentJournalHead(journal) = self.required(NativeRowKey::AssignmentJournalHead(id))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        let use_row = match self.read(NativeRowKey::AssignmentUse(id))?.map(|r| r.body) {
            None => None,
            Some(NativeRowBody::AssignmentUse(row)) => Some(row),
            _ => return Err(PositiveRowErrorV2::WrongRowKind),
        };
        assignment.validate_shape()?;
        funding.validate_shape()?;
        if !crate::palw_positive_assignment_funds_v2::matches_poster_open_v2(&assignment, &funding)
            || !crate::palw_positive_assignment_funds_v2::poster_floors_match_v2(&funding)
            || journal.retention_until_daa < assignment.bundle.terms.reserve_until_daa
        {
            return Err(PositiveRowErrorV2::InconsistentLinks);
        }
        match (assignment.status, use_row) {
            (AssignmentStatusV2::Consumed { case, result }, Some(row)) if row.case == case && row.result == result => {}
            (AssignmentStatusV2::Consumed { .. }, _) | (_, Some(_)) => return Err(PositiveRowErrorV2::InconsistentLinks),
            _ => {}
        }
        Ok(PositiveAssignmentRowsV2 { assignment, funding, use_row, journal })
    }
}

#[cfg(test)]
mod assignment_journal_extent_tests {
    use super::*;
    use misaka_palw_positive_contract::assignment::journal::{AssignmentJournalEventKindV2, AssignmentJournalHeaderV2};

    fn frame(ordinal: u64, previous: Digest, kind: AssignmentJournalEventKindV2, payload_bytes: u32) -> AssignmentJournalFrameRow {
        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([(ordinal + 3) as u8; 64]),
            accepted_tx_ordinal: ordinal as u32,
            event_ordinal: 0,
            accepted_daa: 10,
            accepted_blue_score: 11,
        };
        let payload_digest = Digest([4; 64]);
        AssignmentJournalFrameRow {
            header: AssignmentJournalHeaderV2 {
                version: 2,
                revision: 1,
                assignment: AssignmentId(Digest([5; 64])),
                ordinal,
                previous,
                kind,
                origin,
                payload_digest,
                payload_bytes,
            },
            payload: AcceptedMaterial { origin, digest: payload_digest },
        }
    }

    #[test]
    fn active_prover_is_the_last_accepted_join_independent_of_bond_order() {
        let mut events = [frame(0, Digest([0; 64]), AssignmentJournalEventKindV2::Open, 10).header.origin; 3];
        events[1].carrier_transaction = NativeHash64([4; 64]);
        events[2].carrier_transaction = NativeHash64([5; 64]);
        events[1].accepted_tx_ordinal = 1;
        events[2].accepted_tx_ordinal = 2;
        let check = |order: &[usize], flags: [bool; 3]| {
            let mut head = ProverHead::default();
            for &i in order {
                head.record(events[0], events[i], i != 0, flags[i])?;
            }
            head.finish()
        };
        for order in [[2, 1, 0], [1, 2, 0], [2, 0, 1], [1, 0, 2], [0, 2, 1], [0, 1, 2]] {
            assert_eq!(check(&order, [true, true, false]).unwrap(), events[2]);
            for bad in [[true, false, true], [false, true, true], [false, true, false], [true, true, true]] {
                assert!(check(&order, bad).is_err());
            }
        }
        assert!(check(&[1, 2], [true, true, false]).is_err());
        assert_eq!(check(&[1, 0], [true, false, false]).unwrap(), events[1]);
        assert_eq!(check(&[0], [false, false, false]).unwrap(), events[0]);
    }

    #[test]
    fn unused_quote_cannot_skip_an_earlier_join_or_payment_before_the_close() {
        use AssignmentJournalEventKindV2 as E;
        let open = frame(0, Digest([0; 64]), E::Open, 10);
        for kind in [E::Cancel, E::Expire] {
            for earlier in [E::JoinProver, E::Settlement, E::BindResult, E::Cancel] {
                let first = frame(1, open.header.id(), earlier, 10);
                let last = frame(2, first.header.id(), E::JoinProver, 10);
                let close = frame(3, last.header.id(), kind, 10);
                let frames = [open, first, last, close];
                let mut head = None;
                for f in frames {
                    head = Some(f.append_to(head.as_ref(), 100).unwrap());
                }
                let check = |missing, keys| {
                    unused_close_frame_v2(&head.unwrap(), open.header.origin, keys, |i| {
                        if Some(i) == missing {
                            return Err(PositiveRowErrorV2::MissingRequiredRow);
                        }
                        Ok(frames[i as usize])
                    })
                };
                assert_eq!(check(None, 4).ok(), (earlier == E::JoinProver).then_some(close));
                assert!(check(Some(1), 4).is_err());
                assert!(check(None, 3).is_err());
            }
        }
    }

    #[test]
    fn projected_joins_follow_numeric_frames_including_retired_roles_on_a_clock_plateau() {
        use AssignmentJournalEventKindV2 as E;
        let open = frame(0, Digest([0; 64]), E::Open, 10);
        let first = frame(1, open.header.id(), E::JoinProver, 10);
        let fee = frame(2, first.header.id(), E::Settlement, 10);
        let second = frame(3, fee.header.id(), E::JoinProver, 10);
        let cancel = frame(4, second.header.id(), E::Cancel, 10);
        let frames = [open, first, fee, second, cancel];
        let mut head = None;
        for f in frames {
            head = Some(f.append_to(head.as_ref(), 100).unwrap());
        }
        let head = head.unwrap();
        let check = |joins: &[Option<AcceptedOrigin>], status| {
            ordered_history(&head, open.header.origin, None, status, 5, 1024, 5120, joins.iter().copied(), |i| Ok(frames[i as usize]))
        };
        let a = Some(first.header.origin);
        let b = Some(second.header.origin);
        let closed = AssignmentStatusV2::Cancelled;
        assert_eq!(check(&[a, b], closed).unwrap(), Some(cancel));
        for bad in [&[a][..], &[b, a], &[a, a], &[None, b], &[a, b, None], &[a, Some(fee.header.origin)]] {
            assert!(check(bad, closed).is_err());
        }
        assert!(check(&[a, b], AssignmentStatusV2::ExpiredUnconsumed).is_err());
    }

    #[test]
    fn unused_decision_survives_service_debits_and_later_retention_on_one_daa() {
        use AssignmentJournalEventKindV2 as E;
        let walk = |decision, later, status| {
            let mut frames: Vec<AssignmentJournalFrameRow> = Vec::new();
            let mut head = None;
            let mut previous = Digest([0; 64]);
            for kind in
                [E::Open, E::MetadataReceipt, E::JoinProver, E::MetadataReceipt, E::Settlement, decision, later, E::MetadataReceipt]
            {
                let mut f = frame(frames.len() as u64, previous, kind, 10);
                if matches!(frames.len(), 1 | 3) {
                    f.header.origin = AcceptedOrigin { event_ordinal: 1, ..frames.last().unwrap().header.origin };
                    f.payload.origin = f.header.origin;
                }
                head = Some(f.append_to(head.as_ref(), 100).unwrap());
                previous = f.header.id();
                frames.push(f);
            }
            ordered_history(
                &head.unwrap(),
                frames[0].header.origin,
                None,
                status,
                8,
                1024,
                8192,
                [Some(frames[2].header.origin)].into_iter(),
                |i| Ok(frames[i as usize]),
            )
        };
        for (kind, status) in [(E::Cancel, AssignmentStatusV2::Cancelled), (E::Expire, AssignmentStatusV2::ExpiredUnconsumed)] {
            let actual = walk(kind, E::Settlement, status).unwrap().unwrap();
            assert_eq!((actual.header.kind, actual.header.ordinal), (kind, 5));
            assert!(walk(E::Settlement, E::Settlement, status).is_err());
            for bad in [E::Cancel, E::Expire, E::JoinProver, E::BindResult] {
                assert!(walk(kind, bad, status).is_err());
            }
        }
    }

    #[test]
    fn bound_case_projection_requires_the_exact_use_frame_across_post_bind_joins() {
        use AssignmentJournalEventKindV2 as E;
        let open = frame(0, Digest([0; 64]), E::Open, 10);
        let bind = frame(1, open.header.id(), E::BindResult, 10);
        let join = frame(2, bind.header.id(), E::JoinProver, 10);
        let frames = [open, bind, join];
        let mut head = None;
        for f in frames {
            head = Some(f.append_to(head.as_ref(), 100).unwrap());
        }
        let head = head.unwrap();
        let case = CaseId(Digest([7; 64]));
        let result = ResultId(Digest([8; 64]));
        let status = AssignmentStatusV2::Consumed { case, result };
        let mut u = AssignmentUseRow {
            assignment: head.assignment,
            case,
            result,
            origin: bind.header.origin,
            binding: AcceptedMaterial { origin: bind.header.origin, digest: bind.header.id() },
        };
        let check = |use_row| {
            ordered_history(&head, open.header.origin, use_row, status, 3, 1024, 3072, [Some(join.header.origin)].into_iter(), |i| {
                Ok(frames[i as usize])
            })
        };
        assert_eq!(check(Some(u)).unwrap(), None);
        assert!(check(None).is_err());
        u.binding.digest = join.header.id();
        assert!(check(Some(u)).is_err());
    }

    #[test]
    fn restored_secondary_receipt_requires_the_original_admission_even_with_a_rebuilt_head() {
        use AssignmentJournalEventKindV2 as E;
        let open = frame(0, Digest([0; 64]), E::Open, 10);
        let initial = open.append_to(None, 100).unwrap();
        let check = |kind, event, shared| {
            let mut parent = frame(1, open.header.id(), kind, 10);
            parent.header.origin.event_ordinal = event;
            parent.payload.origin = parent.header.origin;
            let prior = parent.append_to(Some(&initial), 100).unwrap();
            let mut child = frame(2, parent.header.id(), E::MetadataReceipt, 10);
            if shared {
                child.header.origin = parent.header.origin;
            }
            child.header.origin.event_ordinal = event + 1;
            child.payload.origin = child.header.origin;
            let head = child.append_to(Some(&prior), 100).unwrap();
            measure_assignment_journal_v2(&head, open.header.origin, 3, 1024, 3072, |i| Ok([open, parent, child][i as usize]))
        };
        check(E::JoinProver, 0, true).unwrap();
        assert!(check(E::JoinProver, 1, true).is_err());
        for kind in [E::BindResult, E::Cancel, E::Expire, E::Settlement, E::MetadataReceipt] {
            assert!(check(kind, 0, true).is_err());
        }
        check(E::MetadataReceipt, 0, false).unwrap();
    }

    #[test]
    fn assignment_history_only_shares_an_acceptance_slot_with_a_writer_receipt_of_the_same_transaction() {
        use AssignmentJournalEventKindV2 as E;
        let open = frame(0, Digest([0; 64]), E::Open, 10);
        let prior = open.append_to(None, 100).unwrap();
        let first = open.header.origin;
        let nested = AcceptedOrigin { event_ordinal: 1, ..first };
        let check = |kind, origin| {
            let mut second = frame(1, open.header.id(), kind, 10);
            second.header.origin = origin;
            second.payload.origin = origin;
            // Recompute the head too. A valid hash chain alone is insufficient.
            let head = second.append_to(Some(&prior), 100).unwrap();
            measure_assignment_journal_v2(&head, first, 2, 1024, 2048, |n| Ok([open, second][n as usize]))
        };
        check(E::MetadataReceipt, nested).unwrap();
        for kind in [E::JoinProver, E::Cancel, E::Expire, E::Settlement, E::BindResult] {
            assert!(check(kind, nested).is_err());
        }
        for bad in [
            AcceptedOrigin { carrier_transaction: NativeHash64([99; 64]), ..nested },
            AcceptedOrigin { carrier_block: NativeHash64([98; 64]), ..nested },
            AcceptedOrigin { accepted_daa: first.accepted_daa + 1, ..nested },
            AcceptedOrigin { accepted_tx_ordinal: first.accepted_tx_ordinal + 1, ..first },
        ] {
            assert!(check(E::MetadataReceipt, bad).is_err());
        }
        let later = AcceptedOrigin { accepted_tx_ordinal: 1, carrier_transaction: NativeHash64([77; 64]), ..first };
        check(E::Settlement, later).unwrap();
        check(E::MetadataReceipt, later).unwrap();
        let secondary = AcceptedOrigin { event_ordinal: 1, ..later };
        check(E::MetadataReceipt, secondary).unwrap();
        for kind in [E::Cancel, E::Expire, E::JoinProver, E::Settlement, E::BindResult] {
            assert!(check(kind, secondary).is_err());
        }
    }

    #[test]
    fn exact_history_sizes_and_links_bound_the_rooted_walk() {
        let open = frame(0, Digest([0; 64]), AssignmentJournalEventKindV2::Open, 100);
        let bind = frame(1, open.header.id(), AssignmentJournalEventKindV2::BindResult, 200);
        let first = open.append_to(None, 100).unwrap();
        let head = bind.append_to(Some(&first), 100).unwrap();
        let header_bytes = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        let total = 2 * header_bytes + 300;
        let largest = header_bytes + 200;
        let mut reads = 0;
        let actual = measure_assignment_journal_v2(&head, open.header.origin, 2, largest, total, |n| {
            reads += 1;
            Ok([open, bind][n as usize])
        })
        .unwrap();
        assert_eq!(actual, AssignmentJournalExtentV2 { record_bytes: total, largest_record_bytes: largest });
        assert_eq!(reads, 2);
        assert!(measure_assignment_journal_v2(&head, open.header.origin, 1, largest, total, |_| unreachable!()).is_err());
        assert!(
            measure_assignment_journal_v2(&head, open.header.origin, 2, largest, total - 1, |n| Ok([open, bind][n as usize])).is_err()
        );
        assert!(
            measure_assignment_journal_v2(&head, open.header.origin, 2, largest - 1, total, |n| Ok([open, bind][n as usize])).is_err()
        );
        let mut detached = bind;
        detached.header.previous = Digest([9; 64]);
        assert!(
            measure_assignment_journal_v2(&head, open.header.origin, 2, largest, total, |n| Ok([open, detached][n as usize])).is_err()
        );
        assert!(
            measure_assignment_journal_v2(&head, open.header.origin, 2, largest, total, |n| {
                if n == 0 { Ok(open) } else { Err(PositiveRowErrorV2::MissingRequiredRow) }
            })
            .is_err()
        );
    }
}
