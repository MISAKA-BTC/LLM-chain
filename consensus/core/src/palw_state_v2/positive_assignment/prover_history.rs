//! Historical prover changes are not admission authority. Keep the service
//! recipient fixed at Open, and verify the prover that actually held each
//! Case prefix, independently of the latest retired flags.
use super::*;
use crate::{
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_positive_assignment_funds_v2::assignment_tx_precedes_v2 as precedes,
    palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeOperationV2 as Op, decode_assignment_body_v2, scan_assignment_body_v2,
    },
};
use misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES;

fn key(id: AssignmentId, bond: NativeOutpoint) -> NativeRowKey {
    NativeRowKey::AssignmentRole { assignment: id, role: AssignmentRoleV2::Prover, bond }
}

pub(super) fn role_at(
    rows: &PositiveRowsV2<'_>,
    id: AssignmentId,
    bond: NativeOutpoint,
) -> Result<AssignmentRoleRow, PalwStateV2Error> {
    let Some(NativeRowBody::AssignmentRole(r)) = rows.read(key(id, bond)).map_err(refusal)?.map(|v| v.body) else {
        return Err(missing_assignment_history());
    };
    Ok(r)
}

// Compare all fields including the signed consent, lease and admission.
// A later replacement can only flip retirement, never rewrite the work.
pub(in crate::palw_state_v2) fn active_at(selected: &AssignmentRoleRow, mut before: AssignmentRoleRow, event: AcceptedOrigin) -> bool {
    if before.retired || !precedes(before.origin, event) {
        return false;
    }
    before.retired = selected.retired;
    before == *selected
}

/// At a handover the selected predecessor must have retired. At the
/// terminal control the last prover must still be the incumbent. In both
/// cases the literal pre-event row must show the original, active role.
pub(super) fn check_incumbent(
    selected: &AssignmentRoleRow,
    before: &PositiveRowsV2<'_>,
    event: AcceptedOrigin,
    replacement: bool,
) -> Result<(), PalwStateV2Error> {
    let prior = role_at(before, selected.assignment, selected.bond)?;
    if selected.retired != replacement || !active_at(selected, prior, event) {
        return Err(refusal("prover tenure differs at handover or close"));
    }
    Ok(())
}

/// Read the first Assignment prefix after op13, including the prefix
/// before an adjacent writer receipt. A later retirement or a J debit at
/// the tip cannot stand in for the original handover.
#[inline(never)]
pub(in crate::palw_state_v2) fn installed_join(
    post: &PalwChainStateV2,
    prior: &AssignmentRoleRow,
    incoming: &AssignmentRoleRow,
    head: &AssignmentJournalHeadRow,
    frame: &AssignmentJournalFrameRow,
) -> Result<AssignmentProverFundingRow, PalwStateV2Error> {
    let id = frame.header.assignment;
    let rows = PositiveRowsV2::new(post);
    let expected = frame.append_to(Some(head), head.retention_until_daa).map_err(refusal)?;
    let read = |key| rows.read(key).map_err(refusal)?.map(|v| v.body).ok_or_else(missing_assignment_history);
    if frame.header.kind != AssignmentJournalEventKindV2::JoinProver
        || !prior.retired
        || prior.bond == incoming.bond
        || incoming.origin != frame.header.origin
        || read(NativeRowKey::AssignmentJournalHead(id))? != NativeRowBody::AssignmentJournalHead(expected)
        || read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: frame.header.ordinal })?
            != NativeRowBody::AssignmentJournalFrame(*frame)
        || role_at(&rows, id, prior.bond)? != *prior
    {
        return Err(refusal("handover did not retire the original incumbent at the accepted Join"));
    }
    let mut installed = role_at(&rows, id, incoming.bond)?;
    if installed.retired {
        return Err(refusal("successor already retired at its own Join"));
    }
    installed.retired = incoming.retired;
    let NativeRowBody::AssignmentProverFunding(f) =
        read(NativeRowKey::AssignmentProverFunding { assignment: id, prover: incoming.bond })?
    else {
        return Err(missing_assignment_history());
    };
    if installed != *incoming
        || f.funding_origin != frame.header.origin
        || f.last_settlement.is_some()
        || f.current_outpoint != Some(f.original_outpoint)
    {
        return Err(refusal("successor or original lock differs at Join"));
    }
    Ok(f)
}

// A dense join number cannot locate a physical control after a Case
// bind or a partial payment. Reopen its actual predecessor and Use.
fn join_link(
    head: &AssignmentJournalHeadRow,
    frame: &AssignmentJournalFrameRow,
    index: usize,
    previous: AcceptedOrigin,
    at: AcceptedOrigin,
) -> bool {
    frame.header.kind == AssignmentJournalEventKindV2::JoinProver
        && frame.header.origin == at
        && head.origin == previous
        && before_handover(previous, Some(at)).ok() == Some(true)
        && head.next_ordinal.checked_sub(1).and_then(|n| usize::try_from(n).ok()) == Some(index)
        && frame.append_to(Some(head), head.retention_until_daa).is_ok()
}

// A Case event and op13 cannot occupy the same transaction position.
// An equal DAA alone is neither a predecessor nor a successor.
fn before_handover(event: AcceptedOrigin, next: Option<AcceptedOrigin>) -> Result<bool, PalwStateV2Error> {
    let Some(join) = next else { return Ok(true) };
    if precedes(event, join) {
        Ok(true)
    } else if precedes(join, event) {
        Ok(false)
    } else {
        Err(refusal("ambiguous prover and Case positions"))
    }
}

// Visit even empty tenures: the caller must still authenticate each
// intervening or trailing join. Never consume the next prover's first event.
fn visit_tenure<I: Iterator>(
    events: &mut std::iter::Peekable<I>,
    mut previous: AcceptedOrigin,
    until: Option<AcceptedOrigin>,
    origin: impl Fn(&I::Item) -> AcceptedOrigin,
    mut check: impl FnMut(&I::Item, AcceptedOrigin) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    while let Some(record) = events.peek() {
        let at = origin(record);
        if !before_handover(at, until)? {
            break;
        }
        if !precedes(previous, at) {
            return Err(refusal("Case event outside the accepted prover sequence"));
        }
        check(record, at)?;
        previous = at;
        events.next();
    }
    Ok(())
}

fn exact_count(state: &PalwChainStateV2, key: NativeRowKey, expected: usize) -> Result<(), PalwStateV2Error> {
    let aux = &state.kernel_route_state_v1().ok_or_else(missing_assignment_history)?.aux;
    let mut prefix = key.encode();
    // Both keys end in the bond outpoint. Keep role and Assignment.
    prefix.truncate(prefix.len().checked_sub(64 + 4).ok_or_else(missing_assignment_history)?);
    let n = aux
        .range((KERNEL_AUX_TABLE, prefix.clone())..)
        .take_while(|((table, k), _)| *table == KERNEL_AUX_TABLE && k.starts_with(&prefix))
        .take(expected.checked_add(1).ok_or_else(missing_assignment_history)?)
        .count();
    if n != expected {
        return Err(refusal("selected prover or personal funding has no matching accepted history"));
    }
    Ok(())
}

impl NativeAssignmentRulesV2 {
    /// The loader verifies the literal Assignment journal and Case carriers
    /// separately. Merge their selected positions without allocating a roster
    /// or using today's active seat as the author of earlier transactions.
    pub(in crate::palw_state_v2) fn check_prover_history_v2(
        &self,
        state: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        available: u64,
        remaining: &mut u64,
    ) -> Result<(), PalwStateV2Error> {
        self.replay_prover_tenures_v2(
            state,
            backing.assignment(),
            backing.material(),
            backing.assignment_records(),
            Some(backing),
            available,
            remaining,
        )
        .map(|_| ())
    }

    // The same physical Join is replayed with or without an assigned
    // Case. A closed unused contract has no Case events, but still owns
    // the complete set of retired roles, J payments and R2 predecessors.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn replay_prover_tenures_v2(
        &self,
        state: &PalwChainStateV2,
        a: &AssignmentRow,
        material: &AssignmentAdmissionMaterialV2,
        controls: &[NativeCommittedAssignmentRecordV2],
        backing: Option<&NativeCommittedAssignedCaseV2>,
        available: u64,
        remaining: &mut u64,
    ) -> Result<AssignmentRoleRow, PalwStateV2Error> {
        let capacity = || {
            PalwStateV2Error::NativeContextUnavailable(
                crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
            )
        };
        let id = a.id();
        let policy = self.assignment_policy();
        let cases = backing.map(|b| b.records()).unwrap_or_default();
        let schedule = &material.native_preimages.source_policy.work;
        let charge = |remaining: &mut u64, signatures, reads, bytes| -> Result<(), PalwStateV2Error> {
            let work = schedule.court_operation_work(signatures, reads, 0, 0).map_err(refusal)?;
            let wire = if bytes == 0 { 0 } else { schedule.court_body_work(bytes).map_err(refusal)? };
            *remaining = remaining.checked_sub(work).and_then(|n| n.checked_sub(wire)).ok_or_else(capacity)?;
            Ok(())
        };
        if controls.len() >= policy.max_history_frames as usize || cases.len() > policy.max_history_frames as usize {
            return Err(refusal("prover history exceeds the original journal limits"));
        }
        let reads = (controls.len() as u64).checked_add(cases.len() as u64).and_then(|n| n.checked_add(4)).ok_or_else(capacity)?;
        charge(remaining, 0, reads, 0)?;
        let workspace = (2 * MAX_NATIVE_KEY_BYTES + 2 * size_of::<NativeRowValue>()) as u64;
        let available = available.checked_sub(workspace).ok_or_else(capacity)?;
        let workspace_lease =
            reserve_native_pending_requests_v1(workspace).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
        let rows = PositiveRowsV2::new(state);
        let original = a.bundle.terms.prover;
        let mut current = role_at(&rows, id, original)?;
        workspace_lease.materialized_v1();
        let mut count = 0usize;
        let mut events = cases.iter().peekable();
        let bound = match backing {
            Some(_) => Some(cases.first().ok_or_else(missing_assignment_history)?.carriage().origin()),
            None => None,
        };
        let mut previous = a.origin;
        let mut verify_until = |role: &AssignmentRoleRow, until: Option<AcceptedOrigin>| {
            visit_tenure(
                &mut events,
                role.origin,
                until,
                |r| r.carriage().origin(),
                |r, at| {
                    let prefix = r.carriage().prefix_state().map_err(|_| missing_assignment_history())?;
                    let prior = role_at(&PositiveRowsV2::new(prefix), id, role.bond)?;
                    if !active_at(role, prior, at) {
                        return Err(refusal("Case prefix and accepted prover tenure differ"));
                    }
                    Ok(())
                },
            )?;
            // A join is an Assignment control, not a Case operation. The
            // Case row cannot change between it and the next Case prefix.
            Ok::<_, PalwStateV2Error>(events.peek().copied())
        };
        for (index, record) in controls.iter().enumerate() {
            let c = record.carriage();
            let tx = c.transaction();
            if tx.payload.get(7) != Some(&13) {
                continue;
            }
            // A secondary admission event retains the same signed Join
            // transaction. Only its original operation changes the roster.
            if c.origin().event_ordinal != 0 {
                use misaka_palw_positive_contract::assignment::journal::AssignmentJournalRecordViewV2;
                let prior = index.checked_sub(1).and_then(|i| controls.get(i)).ok_or_else(missing_assignment_history)?;
                charge(remaining, 0, 1, record.raw().len() as u64)?;
                let view = AssignmentJournalRecordViewV2::decode(record.raw(), record.raw().len() as u64).map_err(refusal)?;
                let h = view.header();
                let key = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: index as u64 + 1 };
                let (_, receipt) =
                    AssignmentControlBoundaryV2::metadata_from_record_data_v2(&view, policy.max_frame_bytes).map_err(refusal)?;
                if receipt.purpose != misaka_palw_positive_contract::assignment::journal::AssignmentMetadataPurposeV2::Admission
                    || h.origin != c.origin()
                    || !h.is_receipt_of(prior.carriage().origin())
                    || prior.carriage().origin().event_ordinal != 0
                    || rows.read(key).map_err(refusal)?.map(|v| v.body) != Some(NativeRowBody::AssignmentJournalFrame(view.frame()))
                {
                    return Err(refusal("secondary prover event differs from selected admission"));
                }
                continue;
            }
            count = count.checked_add(1).ok_or_else(capacity)?;
            let at = c.origin();
            if count > policy.max_prover_joins as usize
                || count.checked_add(3).is_none_or(|n| n > policy.max_role_candidates as usize)
                || !precedes(previous, at)
            {
                return Err(refusal("prover replacement count, order or retirement differs"));
            }
            let following = verify_until(&current, Some(at))?;
            let prefix = c.prefix_state().map_err(|_| missing_assignment_history())?;
            let before = PositiveRowsV2::new(prefix);
            let relay = self.funding_relay_profile().requires_relay();
            // The initial R pair includes the purpose signature. Each
            // actual R2 is metered by the shared package reader below.
            // Two bounded inventory entries, three role reads, two
            // personal funding reads and the registered key. R also
            // opens its two rows, four Assignment rows, C and four
            // selected/prefix copies of R and its binding.
            // Also read the preceding journal head, selected frame and
            // the original Assignment and, after binding, both copies of
            // the Use and the two Case rows bracketing the handover.
            let bound_before = bound.map(|event| before_handover(event, Some(at))).transpose()?.unwrap_or(false);
            let reads = if relay { 19 } else { 8 };
            charge(remaining, if relay { 3 } else { 1 }, reads + if bound_before { 7 } else { 4 }, tx.payload.len() as u64)?;
            let Some(NativeRowBody::AssignmentJournalHead(head)) =
                before.read(NativeRowKey::AssignmentJournalHead(id)).map_err(refusal)?.map(|v| v.body)
            else {
                return Err(missing_assignment_history());
            };
            let frame = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: head.next_ordinal };
            let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows.read(frame).map_err(refusal)?.map(|v| v.body) else {
                return Err(missing_assignment_history());
            };
            let predecessor = index.checked_sub(1).map_or(a.origin, |i| controls[i].carriage().origin());
            if !join_link(&head, &frame, index, predecessor, at) {
                return Err(refusal("prover change does not extend its own Assignment control"));
            }
            if backing.is_none() {
                // The Case loader already matches its literal controls.
                // Reopen the same populated boundary on the unused path.
                charge(remaining, 0, 1, record.raw().len() as u64)?;
                let (selected, _) = close::reopen_control(record, id, head.next_ordinal, policy.max_frame_bytes)?;
                if selected.frame() != frame {
                    return Err(refusal("unused Join differs from selected physical frame"));
                }
            }
            let prior_use = before.read(NativeRowKey::AssignmentUse(id)).map_err(refusal)?.map(|v| v.body);
            let case = if bound_before {
                let (bound, backing) = bound.zip(backing).ok_or_else(missing_assignment_history)?;
                let Some(NativeRowBody::AssignmentUse(used)) = prior_use else {
                    return Err(missing_assignment_history());
                };
                if used.origin != bound
                    || used.binding.origin != bound
                    || (used.case, used.result) != (backing.pin().case, backing.pin().result)
                    || rows.read(NativeRowKey::AssignmentUse(id)).map_err(refusal)?.map(|v| v.body)
                        != Some(NativeRowBody::AssignmentUse(used))
                {
                    return Err(refusal("prover join references another accepted Case binding"));
                }
                let case_key = NativeRowKey::Case(used.case);
                let Some(NativeRowBody::Case(prior)) = before.read(case_key).map_err(refusal)?.map(|v| v.body) else {
                    return Err(missing_assignment_history());
                };
                let after = match following {
                    Some(event) => event.carriage().prefix_state().map_err(|_| missing_assignment_history())?,
                    None => state,
                };
                let retained = PositiveRowsV2::new(after).read(case_key).map_err(refusal)?.ok_or_else(missing_assignment_history)?;
                if retained.body != NativeRowBody::Case(prior) {
                    return Err(refusal("prover change rewrites Case usage or responsibility before the next Case event"));
                }
                Some(prior)
            } else if prior_use.is_some() {
                return Err(refusal("pre-Case prover change sees a premature Use"));
            } else {
                None
            };
            let Some(NativeRowBody::Assignment(original)) =
                before.read(NativeRowKey::Assignment(id)).map_err(refusal)?.map(|v| v.body)
            else {
                return Err(missing_assignment_history());
            };
            let status = if bound_before { a.status } else { AssignmentStatusV2::Open };
            if original != (AssignmentRow { status, last_event: predecessor, ..a.clone() }) {
                return Err(refusal("prover change differs from its original Assignment prefix"));
            }
            check_incumbent(&current, &before, at, true)?;
            let limits = self.body_limits().map_err(refusal)?;
            let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(missing_assignment_history)?;
            let scan = scan_assignment_body_v2(body, limits).map_err(refusal)?;
            let spare = available.checked_sub(scan.heap).ok_or_else(capacity)?;
            let lease =
                reserve_native_pending_requests_v1(scan.heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
            let Op::JoinAssignmentProver { consent, signature } = decode_assignment_body_v2(body, limits).map_err(refusal)?.operation
            else {
                return Err(refusal("unexpected prover control body"));
            };
            lease.materialized_v1();
            let next = role_at(&rows, id, consent.prover)?;
            super::super::positive_assignment_funds::successor::selected_work(
                &original,
                &consent,
                self.positive_policy().max_attempts,
                case.as_ref(),
                at,
                |key| {
                    // Only an admitted attempt needs its original record width.
                    charge(remaining, 0, 1, 0)?;
                    Ok(before.read(key).map_err(refusal)?.ok_or_else(missing_assignment_history)?.body)
                },
            )?;
            if before.read(key(id, consent.prover)).map_err(refusal)?.is_some()
                || next.origin != at
                || next.signature != signature
                || next.authorization != AssignmentRoleAuthorizationV2::Joined(consent)
            {
                return Err(refusal("prover handover differs from the original accepted control"));
            }
            // The unused close has already authenticated every selected
            // role in assignment_role_accounts_v2_at. Case replay owns
            // that signature check here.
            if backing.is_some() {
                next.authenticate(a).map_err(refusal)?;
            }
            charge(remaining, 0, 5, 0)?;
            let after = match controls.get(index + 1) {
                Some(r) => r.carriage().prefix_state().map_err(|_| missing_assignment_history())?,
                None => state,
            };
            let installed = installed_join(after, &current, &next, &head, &frame)?;
            close::check_join_carriage(self, &rows, prefix, a, &next, &installed, tx, spare, |selected, refund_before| {
                // The structural capital check also reads the tip pair.
                charge(remaining, 0, 2, 0)?;
                let mut post = state;
                let mut account = selected.clone();
                let mut end = controls.len();
                for _ in 0..2 {
                    let Some(last) = account.last_settlement else { break };
                    // At most admission and one completed retention. Price
                    // the bounded search, exact frame and predecessor row.
                    charge(remaining, 0, u64::from(usize::BITS - end.leading_zeros()) + 3, 0)?;
                    let pos = controls[..end].partition_point(|r| precedes(r.carriage().origin(), last.origin));
                    if pos <= index || pos >= end {
                        return Err(missing_assignment_history());
                    }
                    let debit = controls[pos].carriage();
                    let ordinal = u64::try_from(pos).ok().and_then(|n| n.checked_add(1)).ok_or_else(capacity)?;
                    let key = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal };
                    let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows.read(key).map_err(refusal)?.map(|r| r.body) else {
                        return Err(missing_assignment_history());
                    };
                    if debit.origin() != last.origin || frame.header.ordinal != ordinal {
                        return Err(refusal("personal payment differs from retained carrier"));
                    }
                    // The service ordinal search, writer frames and previous split
                    // use numeric bisection. At most two services, with up to
                    // three frame searches and one earlier obligation per line.
                    let levels = u64::from(u64::BITS - ordinal.leading_zeros()) + 1;
                    let bytes = borsh::object_length(debit.transaction())
                        .map_err(refusal)?
                        .checked_add(controls[pos].raw().len())
                        .ok_or_else(capacity)?;
                    charge(remaining, 0, 64 + 9 * levels, u64::try_from(bytes).map_err(refusal)?)?;
                    let (record, _) = close::reopen_control(&controls[pos], id, ordinal, policy.max_frame_bytes)?;
                    if record.frame() != frame {
                        return Err(refusal("personal debit differs from the original populated control"));
                    }
                    let before = debit.prefix_state().map_err(|_| missing_assignment_history())?;
                    // Another account can pay this same worker before this J
                    // moves again. Only the very next prefix owns its tail.
                    let immediate = match controls.get(pos + 1) {
                        Some(next) => next.carriage().prefix_state().map_err(|_| missing_assignment_history())?,
                        None => state,
                    };
                    let prior = super::super::positive_assignment_funds::settlement::archive::join_step(
                        (before, immediate, state),
                        (debit.transaction(), debit.entries(), debit.fee()),
                        &frame,
                        &account,
                    )?;
                    let predecessor = prior.current_outpoint.ok_or_else(missing_assignment_history)?;
                    if prior.last_settlement.is_none() != (predecessor == prior.original_outpoint) {
                        return Err(refusal("personal payment skips the selected predecessor"));
                    }
                    *remaining = super::super::positive_assignment_case::check_recovered_join_rotation_v2(
                        (before, immediate, post),
                        a,
                        &account,
                        predecessor,
                        refund_before,
                        (spare, *remaining),
                        schedule,
                    )?;
                    // At the earlier debit its successor was still live in
                    // this prefix. The final tip may already have collected it.
                    post = before;
                    account = prior;
                    end = pos;
                }
                if account != installed {
                    return Err(refusal("personal payments do not return to the original Join"));
                }
                Ok(())
            })?;
            current = next;
            previous = at;
        }
        if verify_until(&current, None)?.is_some() {
            return Err(refusal("unvisited Case operation after last prover"));
        }
        if current.retired {
            return Err(refusal("no remaining active prover at the selected Assignment"));
        }
        exact_count(state, key(id, original), count.checked_add(1).ok_or_else(capacity)?)?;
        exact_count(state, NativeRowKey::AssignmentProverFunding { assignment: id, prover: original }, count)?;
        Ok(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
    use misaka_palw_positive_contract::rows::NativeHash64;

    #[test]
    fn joined_prover_requires_the_previous_physical_control_after_case_binding() {
        let (row, ..) = journal_fixture();
        let previous = AcceptedOrigin { accepted_tx_ordinal: 3, ..row.origin };
        let at = AcceptedOrigin { accepted_tx_ordinal: 4, carrier_transaction: NativeHash64([44; 64]), ..row.origin };
        let head = AssignmentJournalHeadRow {
            assignment: row.id(),
            next_ordinal: 3,
            last_frame: Digest([31; 64]),
            origin: previous,
            retention_until_daa: row.bundle.terms.reserve_until_daa,
        };
        let frame =
            assignment_frame_v2(row.id(), 3, head.last_frame, AssignmentJournalEventKindV2::JoinProver, at, &[2, 0, 1, 0, 13], 32)
                .unwrap();
        assert!(join_link(&head, &frame, 2, previous, at));
        assert!(!join_link(&head, &frame, 1, previous, at));
        assert!(!join_link(&head, &frame, 2, row.origin, at));
        assert!(!join_link(&AssignmentJournalHeadRow { last_frame: Digest([32; 64]), ..head }, &frame, 2, previous, at));
        assert!(!join_link(&head, &frame, 2, previous, AcceptedOrigin { accepted_tx_ordinal: 5, ..at }));
    }

    #[test]
    fn same_daa_case_order_preserves_the_predecessor_until_the_actual_handover() {
        let (a, ..) = journal_fixture();
        let position = |n: u8| AcceptedOrigin {
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            ..a.origin
        };
        let join = Some(position(4));
        assert!(before_handover(position(3), join).unwrap());
        assert!(!before_handover(position(5), join).unwrap());
        assert!(before_handover(position(4), join).is_err());
        assert!(before_handover(AcceptedOrigin { event_ordinal: 1, ..position(4) }, join).is_err());
        assert!(before_handover(AcceptedOrigin { carrier_transaction: NativeHash64([19; 64]), ..position(4) }, join).is_err());
        assert!(before_handover(position(6), None).unwrap());
    }

    #[test]
    fn accepted_tenures_preserve_empty_intervals_and_do_not_consume_a_successors_first_case_event() {
        let (row, ..) = journal_fixture();
        let at = |n: u32| AcceptedOrigin { accepted_tx_ordinal: n, carrier_transaction: NativeHash64([n as u8; 64]), ..row.origin };
        let mut events = [2, 3, 7, 8].into_iter().peekable();
        let mut seen = Vec::new();
        for (seat, until) in [(1, Some(4)), (4, Some(6)), (6, Some(9)), (9, None)] {
            visit_tenure(
                &mut events,
                at(seat),
                until.map(at),
                |n| at(*n),
                |n, _| {
                    seen.push((seat, *n));
                    Ok(())
                },
            )
            .unwrap();
        }
        assert_eq!(seen, [(1, 2), (1, 3), (6, 7), (6, 8)]);
        assert!(events.next().is_none());
        for invalid in [[2, 2], [3, 2], [1, 3], [2, 4]] {
            let mut events = invalid.into_iter().peekable();
            assert!(visit_tenure(&mut events, at(1), Some(at(4)), |n| at(*n), |_, _| Ok(())).is_err());
        }
    }

    fn open_prover(row: &AssignmentRow) -> AssignmentRoleRow {
        AssignmentRoleRow {
            assignment: row.id(),
            role: AssignmentRoleV2::Prover,
            bond: row.bundle.terms.prover,
            key: [91; PUBKEY_BYTES],
            signature: [92; SIGNATURE_BYTES],
            bundle: row.bundle.id(),
            authorization: AssignmentRoleAuthorizationV2::Initial,
            admission: row.admission_material,
            funding: None,
            lease: row.reservation,
            origin: row.origin,
            retired: false,
        }
    }

    #[test]
    fn prover_cannot_use_a_second_event_or_relabel_its_carrier_to_start_work() {
        let (row, ..) = journal_fixture();
        let role = open_prover(&row);
        let work = AcceptedOrigin {
            accepted_tx_ordinal: row.origin.accepted_tx_ordinal + 1,
            carrier_transaction: NativeHash64([42; 64]),
            ..row.origin
        };
        assert!(active_at(&role, role.clone(), work));
        for invalid in [
            AcceptedOrigin { carrier_transaction: row.origin.carrier_transaction, ..work },
            AcceptedOrigin { accepted_tx_ordinal: row.origin.accepted_tx_ordinal, event_ordinal: 1, ..work },
            AcceptedOrigin { accepting_block: NativeHash64([43; 64]), ..work },
        ] {
            assert!(!active_at(&role, role.clone(), invalid));
            assert!(before_handover(row.origin, Some(invalid)).is_err());
        }
    }

    #[test]
    fn unused_close_and_replacement_reopen_the_same_incumbent_before_retirement() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let (row, ..) = journal_fixture();
        let initial = open_prover(&row);
        let event = AcceptedOrigin {
            accepted_tx_ordinal: row.origin.accepted_tx_ordinal + 1,
            carrier_transaction: NativeHash64([41; 64]),
            ..row.origin
        };
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(Hash64::from_u64_word(7), Hash64::from_u64_word(8)),
            None,
            misaka_palw_kernel::rows::LedgerScalarsV1::default(),
        ));
        let put = |state: &mut PalwChainStateV2, role: &AssignmentRoleRow| {
            let bytes = NativeRowValue::new(NativeRowBody::AssignmentRole(role.clone())).unwrap().encode().unwrap();
            state.kernel_route.as_mut().unwrap().aux.insert((KERNEL_AUX_TABLE, key(row.id(), role.bond).encode()), bytes);
        };
        let retired = AssignmentRoleRow { retired: true, ..initial.clone() };
        assert!(check_incumbent(&initial, &PositiveRowsV2::new(&state), event, false).is_err());
        put(&mut state, &initial);
        let prefix = PositiveRowsV2::new(&state);
        check_incumbent(&initial, &prefix, event, false).unwrap();
        check_incumbent(&retired, &prefix, event, true).unwrap();
        assert!(check_incumbent(&initial, &prefix, event, true).is_err());
        assert!(check_incumbent(&retired, &prefix, event, false).is_err());
        put(&mut state, &retired);
        assert!(check_incumbent(&retired, &PositiveRowsV2::new(&state), event, true).is_err());
        let mut changed = initial.clone();
        changed.signature[0] ^= 1;
        put(&mut state, &changed);
        assert!(check_incumbent(&initial, &PositiveRowsV2::new(&state), event, false).is_err());
    }

    #[test]
    fn historical_prover_prefix_allows_later_retirement_but_never_another_lease_or_signer() {
        let (row, ..) = journal_fixture();
        let original = open_prover(&row);
        let later = AcceptedOrigin {
            accepted_tx_ordinal: row.origin.accepted_tx_ordinal + 1,
            carrier_transaction: NativeHash64([41; 64]),
            ..row.origin
        };
        let mut selected = original.clone();
        selected.retired = true;
        assert!(active_at(&selected, original.clone(), later));
        assert!(!active_at(&selected, selected.clone(), later));
        assert!(!active_at(&selected, original.clone(), row.origin));
        let mut wrong = original.clone();
        wrong.lease.digest.0[0] ^= 1;
        assert!(!active_at(&selected, wrong, later));
        let mut wrong = original;
        wrong.key[0] ^= 1;
        assert!(!active_at(&selected, wrong, later));
    }
}
