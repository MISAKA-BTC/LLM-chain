//! Rejoin every assigned Witness to the prover at opening. Later packet
//! acceptance belongs to the same attempt, even after that prover retires.
use super::*;
use crate::palw_positive_assignment_funds_v2::{assignment_submission_window_v2, assignment_tx_precedes_v2 as precedes};
use misaka_palw_positive_contract::record::wire_size;

#[derive(Clone, Copy)]
enum Event {
    Prover(NativeOutpoint),
    Bind,
    Start { witness: WitnessId, signed: u64, record: u64 },
}

// Key order is by bond or witness hash. Merge the three disjoint row sets
// in native transaction order instead of scanning all roles for each attempt.
// These rows never consume the nonce index, including while this Vec grows.
type Slot = (AssignmentId, u64, u32, Event);
const _: () = assert!(
    3 * std::mem::size_of::<Slot>() <= crate::palw_native_resource_v1::positive_rows::POSITIVE_ROW_ASSIGNMENT_NONCE_INDEX_BYTES_V1
);

#[derive(Default)]
pub(super) struct Tenures(Vec<Slot>);

impl Tenures {
    fn push(&mut self, id: AssignmentId, at: AcceptedOrigin, event: Event) -> Result<(), PositiveRowErrorV2> {
        FundingCarriers::append(&mut self.0, (id, at.accepted_blue_score, at.accepted_tx_ordinal, event))
    }

    pub(super) fn role(&mut self, role: &AssignmentRoleRow) -> Result<(), PositiveRowErrorV2> {
        self.push(role.assignment, role.origin, Event::Prover(role.bond))
    }

    pub(super) fn binding(&mut self, used: &AssignmentUseRow) -> Result<(), PositiveRowErrorV2> {
        self.push(used.assignment, used.origin, Event::Bind)
    }

    pub(super) fn witness(
        &mut self,
        reader: &mut Reader<'_>,
        result: &ResultRow,
        row: &WitnessRow,
        coverage: &CoverageRow,
    ) -> Result<(), PositiveRowErrorV2> {
        // Same discriminator as assigned_case_anchor_v2. A stand-alone
        // Result need not have any Assignment or op13 roster.
        let id = AssignmentId(result.role_assignment.digest);
        add(&mut reader.report.reference_reads, 1)?;
        if !reader.aux.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::Assignment(id).encode())) {
            return Ok(());
        }
        // validate_witness_bundle already linked this Coverage and Result.
        // Use the opening as the accounting position even when the last
        // packet was charged after another prover took over.
        let signed = coverage
            .signatures
            .checked_mul(SIGNATURE_BYTES as u64)
            .and_then(|n| n.checked_add(coverage.frame_bytes))
            .ok_or(ContractError::Budget)?;
        let record = wire_size(result.result.decode)?;
        self.push(id, row.origin, Event::Start { witness: row.witness.id(), signed, record })
    }

    pub(super) fn check(&mut self, reader: &mut Reader<'_>) -> Result<(), PositiveRowErrorV2> {
        self.0.sort_unstable_by_key(|(id, blue, tx, _)| (id.0.0, *blue, *tx));
        for events in self.0.chunk_by(|a, b| a.0 == b.0) {
            if events.iter().any(|e| !matches!(e.3, Event::Prover(_))) {
                reader.assigned_attempts(events[0].0, events)?;
            }
        }
        Ok(())
    }
}

fn limits(a: &AssignmentRow, role: &AssignmentRoleRow, case: &CaseRow) -> (u64, u32, u64) {
    let (end, cap, bytes) = match &role.authorization {
        AssignmentRoleAuthorizationV2::Initial => {
            (a.prover_consent.build_before_daa, a.prover_consent.max_attempts, a.prover_consent.max_submitted_bytes)
        }
        AssignmentRoleAuthorizationV2::Joined(join) => (join.service_before_daa, join.max_attempts, join.max_submitted_bytes),
    };
    // The actual Court may close even earlier. The accepted service
    // contract is an upper bound available in both recovery views.
    (end.min(case.service.deadline), cap, bytes)
}

fn opening(
    row: &WitnessRow,
    used: &AssignmentUseRow,
    role: &AssignmentRoleRow,
    attempt: u32,
    deadline: u64,
) -> Result<(), PositiveRowErrorV2> {
    if row.witness.case != used.case
        || row.witness.result != used.result
        || row.witness.attempt != attempt
        || row.origin.accepted_daa >= deadline
        || role.admission.origin != role.origin
        || row.role_assignment != role.admission
        || row.panel_key != role.key
        || row.record_header.origin != row.origin
        || row.generated_tokens.origin != row.origin
        || !precedes(role.origin, row.origin)
        || !precedes(used.origin, row.origin)
    {
        return inconsistent();
    }
    Ok(())
}

// The writer inserts Witness before Coverage and Case. Both directions
// of the delta therefore expose the original attempt counter and roster.
// This checks links, not signature or arithmetic validity.
#[inline(never)]
pub(crate) fn check_replayed_witness_v2(aux: &PositiveAuxRowsV2, row: &WitnessRow) -> Result<(), PositiveRowErrorV2> {
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let result = reader.result(row.witness.result)?;
    let id = AssignmentId(result.role_assignment.digest);
    if !aux.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::Assignment(id).encode())) {
        return Ok(());
    }
    let NativeRowBody::Assignment(a) = reader.required(NativeRowKey::Assignment(id))? else { return inconsistent() };
    let NativeRowBody::AssignmentUse(used) = reader.required(NativeRowKey::AssignmentUse(id))? else { return inconsistent() };
    let NativeRowBody::AssignmentJournalHead(head) = reader.required(NativeRowKey::AssignmentJournalHead(id))? else {
        return inconsistent();
    };
    let case = reader.case(used.case)?;
    if result.role_assignment.origin != a.origin
        || used.origin != result.origin
        || a.status != (AssignmentStatusV2::Consumed { case: used.case, result: used.result })
        || case.result != used.result
        || head.origin != a.last_event
        || !matches!(case.status, ClaimStatus::ResultCommitted | ClaimStatus::Pending)
        || case.positive_witness.is_some()
        || case.witness_status == misaka_palw_positive_contract::messages::WitnessStatus::Checking
        || !precedes(a.origin, used.origin)
        || !precedes(a.last_event, row.origin)
        || !precedes(case.last_event, row.origin)
        || row.witness.plan != case.coverage.plan
        || row.witness.attempt >= case.service.budget.witness_attempts
    {
        return inconsistent();
    }
    let mut prefix =
        NativeRowKey::AssignmentRole { assignment: id, role: AssignmentRoleV2::Prover, bond: a.bundle.terms.prover }.encode();
    prefix.truncate(prefix.len() - (64 + 4));
    let mut roster = crate::palw_positive_rows_v2::assignment::ProverHead::default();
    // Each role needs at least one earlier Open or Join control.
    let mut left = head.next_ordinal;
    for ((table, key), value) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
        if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
            break;
        }
        left = left.checked_sub(1).ok_or(PositiveRowErrorV2::InconsistentLinks)?;
        let NativeRowBody::AssignmentRole(role) = reader.decode(key, value)? else { return inconsistent() };
        roster.observe(&role, a.origin)?;
        if !role.retired {
            let (deadline, _, bytes) = limits(&a, &role, &case);
            opening(row, &used, &role, case.usage.witness_attempts, deadline)?;
            // The delta precedes Coverage. Check the opening charge here;
            // the ordered row pass accounts for retries and signed frames.
            let record = wire_size(result.result.decode)?;
            let (frames, limit) = assignment_submission_window_v2(&a, &case).ok_or(ContractError::Budget)?;
            let attempts = u64::from(case.usage.witness_attempts.checked_add(1).ok_or(ContractError::Budget)?);
            if record > bytes || record.checked_mul(attempts).and_then(|n| n.checked_add(frames)).is_none_or(|n| n > limit) {
                return inconsistent();
            }
        }
    }
    roster.finish()?;
    Ok(())
}

impl Reader<'_> {
    #[inline(never)]
    fn assigned_attempts(&mut self, id: AssignmentId, events: &[Slot]) -> Result<(), PositiveRowErrorV2> {
        let NativeRowBody::Assignment(a) = self.required(NativeRowKey::Assignment(id))? else { return inconsistent() };
        let NativeRowBody::AssignmentUse(used) = self.required(NativeRowKey::AssignmentUse(id))? else { return inconsistent() };
        let case = self.case(used.case)?;
        if a.status != (AssignmentStatusV2::Consumed { case: used.case, result: used.result }) || case.result != used.result {
            return inconsistent();
        }
        // The global counter is never reset at a Join. Coverage charges
        // even a rejected packet, whether or not there is a receipt.
        let (mut frames, mut room) = assignment_submission_window_v2(&a, &case).ok_or(ContractError::Budget)?;
        let mut previous = None;
        let mut active = None;
        let mut bound = false;
        let mut attempts = 0u32;
        let mut latest = None;
        for &(_, _, _, event) in events {
            let at = match event {
                Event::Prover(bond) => {
                    let key = NativeRowKey::AssignmentRole { assignment: id, role: AssignmentRoleV2::Prover, bond };
                    let NativeRowBody::AssignmentRole(role) = self.required(key)? else { return inconsistent() };
                    let (deadline, remaining, bytes) = limits(&a, &role, &case);
                    let origin = role.origin;
                    active = Some((role, deadline, remaining, bytes));
                    origin
                }
                Event::Bind => {
                    if active.is_none() || bound {
                        return inconsistent();
                    }
                    bound = true;
                    used.origin
                }
                Event::Start { witness, signed, record } => {
                    let submitted = signed.checked_add(record).ok_or(ContractError::Budget)?;
                    frames = frames.checked_sub(signed).ok_or(PositiveRowErrorV2::InconsistentLinks)?;
                    room = room.checked_sub(submitted).ok_or(ContractError::Budget)?;
                    let row = self.witness(witness)?;
                    let Some((role, deadline, remaining, bytes)) = &mut active else { return inconsistent() };
                    if !bound || (row.origin != case.last_event && !precedes(row.origin, case.last_event)) {
                        return inconsistent();
                    }
                    opening(&row, &used, role, attempts, *deadline)?;
                    // A Join may happen while the previous prover is still
                    // checking. Only another Start requires the previous
                    // attempt to have failed in a distinct earlier carrier.
                    if let Some((prior, opened)) = latest {
                        let end = self.coverage(prior)?;
                        if end.case != used.case
                            || end.result != used.result
                            || !matches!(end.state, CoverageState::Mismatched | CoverageState::EndedUnverified)
                            || !precedes(opened, end.last_event)
                            || !precedes(end.last_event, row.origin)
                        {
                            return inconsistent();
                        }
                    }
                    latest = Some((witness, row.origin));
                    // The global ordinal continues across handovers. Only the
                    // new admission resets both personal limits.
                    *bytes = bytes.checked_sub(submitted).ok_or(PositiveRowErrorV2::InconsistentLinks)?;
                    *remaining = remaining.checked_sub(1).ok_or(PositiveRowErrorV2::InconsistentLinks)?;
                    attempts = attempts.checked_add(1).ok_or(ContractError::Budget)?;
                    row.origin
                }
            };
            if previous.is_some_and(|prior| !precedes(prior, at)) {
                return inconsistent();
            }
            previous = Some(at);
        }
        if !bound
            || frames != 0
            || attempts != case.usage.witness_attempts
            || (case.status == ClaimStatus::PositivePassed && case.positive_witness != latest.map(|(id, _)| id))
        {
            return inconsistent();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
