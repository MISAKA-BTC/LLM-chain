//! A retained Join changes the incumbent and installs one personal lock
//! in the same control. Validate the original direction on both edges.
//! Nothing here grants admission or interprets an r1 Join as a new Open.
use super::*;
use crate::palw_positive_assignment_funds_v2::{assignment_tx_precedes_v2, check_join_owner_v2};
use misaka_palw_positive_contract::assignment::{
    AssignmentRoleV2,
    rows::{AssignmentJournalFrameRow, AssignmentRoleAuthorizationV2, AssignmentStatusV2},
};

// A is not rewritten by op9. Read it from the selected prefix, never
// from a later snapshot in which the poster may already have spent it.
#[inline(never)]
pub(super) fn check_case_source(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    frame: &AssignmentJournalFrameRow,
) -> Result<(), PalwStateV2Error> {
    let read = |key: NativeRowKey| {
        let key = (KERNEL_AUX_TABLE, key.encode());
        native(&key.1, aux.get(&key).ok_or_else(mismatch)?)
    };
    let id = frame.header.assignment;
    let NativeRowBody::AssignmentUse(used) = read(NativeRowKey::AssignmentUse(id))? else { return Err(mismatch()) };
    let NativeRowBody::AssignmentFunding(poster) = read(NativeRowKey::AssignmentFunding(id))? else { return Err(mismatch()) };
    let NativeRowBody::Funding(funds) = read(NativeRowKey::Funding(used.case))? else { return Err(mismatch()) };
    if used.binding != (AcceptedMaterial { origin: frame.header.origin, digest: frame.header.id() })
        || funds.funding_origin != frame.header.origin
        || !crate::palw_positive_assignment_funds_v2::distinct_case_source_v2(&poster, &funds.payer_key, funds.original_outpoint)
    {
        return Err(mismatch());
    }
    Ok(())
}

// Borrow only the pending writes. Their keys are ordered by bond in a
// snapshot, not by the order of the roles in the event.
#[derive(Default)]
pub(super) struct Handover<'a> {
    assignment: Option<&'a PalwDeltaEntryV2>,
    retired: Option<&'a PalwDeltaEntryV2>,
    successor: Option<&'a PalwDeltaEntryV2>,
    account: Option<&'a PalwDeltaEntryV2>,
}

impl<'a> Handover<'a> {
    pub(super) fn pending(&self) -> bool {
        self.retired.is_some() || self.successor.is_some() || self.account.is_some()
    }
    pub(super) fn observe(
        &mut self,
        kind: NativeRowKey,
        entry: &'a PalwDeltaEntryV2,
        allow_initial: bool,
    ) -> Result<(), PalwStateV2Error> {
        let PalwDeltaEntryV2::KernelRouteRow { key, old, new: Some(raw), .. } = entry else { return Err(mismatch()) };
        let field = match kind {
            NativeRowKey::Assignment(_) => &mut self.assignment,
            NativeRowKey::AssignmentRole { .. } if old.is_some() => &mut self.retired,
            NativeRowKey::AssignmentRole { .. } => {
                let NativeRowBody::AssignmentRole(r) = native(key, raw)? else { return Err(mismatch()) };
                if r.retired {
                    return Err(mismatch());
                }
                if r.authorization == AssignmentRoleAuthorizationV2::Initial {
                    return if allow_initial { Ok(()) } else { Err(mismatch()) };
                }
                &mut self.successor
            }
            NativeRowKey::AssignmentProverFunding { .. } if old.is_none() => &mut self.account,
            _ => return Err(mismatch()),
        };
        if field.replace(entry).is_some() {
            return Err(mismatch());
        }
        Ok(())
    }

    pub(super) fn incomplete(&self) -> bool {
        self.assignment.is_some() || self.pending()
    }

    // The native op9 writer changes only status and cursor, then writes
    // Use, Result, ClaimIndex, optional R, Case and the original C coin.
    // The subsequent certification writes do not own another Assignment.
    #[inline(never)]
    pub(super) fn bind(
        self,
        frame: &AssignmentJournalFrameRow,
        entries: &[PalwDeltaEntryV2],
        initial_head: Option<&PalwDeltaEntryV2>,
    ) -> Result<AcceptedOrigin, PalwStateV2Error> {
        if !self.assignment.zip(entries.first()).is_some_and(|(a, b)| std::ptr::eq(a, b)) {
            return Err(mismatch());
        }
        let (old, new) = change(self.assignment)?;
        let NativeRowBody::Assignment(mut a) = old else { return Err(mismatch()) };
        let NativeRowBody::AssignmentUse(used) = fresh(entries.get(1))? else { return Err(mismatch()) };
        let NativeRowBody::JournalHead(head) = fresh(initial_head)? else { return Err(mismatch()) };
        if head.case != used.case || head.sequence != 1 || head.previous != Digest([0; 64]) || head.history.origin != used.origin {
            return Err(mismatch());
        }
        let event = frame.header.origin;
        let previous = a.last_event;
        if a.id() != frame.header.assignment
            || a.status != AssignmentStatusV2::Open
            || !assignment_tx_precedes_v2(previous, event)
            || used.assignment != a.id()
            || used.origin != event
            || used.binding != (AcceptedMaterial { origin: event, digest: frame.header.id() })
        {
            return Err(mismatch());
        }
        a.status = AssignmentStatusV2::Consumed { case: used.case, result: used.result };
        a.last_event = event;
        let NativeRowBody::Result(result) = fresh(entries.get(2))? else { return Err(mismatch()) };
        let NativeRowBody::ClaimIndex(index) = fresh(entries.get(3))? else { return Err(mismatch()) };
        if result.origin != event || index.case != used.case || index.result != used.result {
            return Err(mismatch());
        }
        let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. }) = entries.get(4) else {
            return Err(mismatch());
        };
        // binding_span checks the exact selected package at its own edge.
        let at = match key_kind(key)? {
            NativeRowKey::Case(_) => 4,
            NativeRowKey::FundingRelayCustody {
                purpose: misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::CaseC,
                ..
            } => 5,
            _ => return Err(mismatch()),
        };
        let NativeRowBody::Case(case) = fresh(entries.get(at))? else { return Err(mismatch()) };
        let NativeRowBody::Funding(funds) = fresh(entries.get(at + 1))? else { return Err(mismatch()) };
        misaka_palw_positive_contract::rows::validate_bundle_links(&index, &result, &case, &funds).map_err(|_| mismatch())?;
        funds.consent.validate(&result.result, &case.service, &funds.basis, event.accepted_daa).map_err(|_| mismatch())?;
        if !crate::palw_positive_assignment_funds_v2::initial_case_state_v2(&a, &case, &funds, event)
            || !crate::palw_positive_assignment_funds_v2::assignment_result_matches_v2(&a, &result, &case)
            || !crate::palw_positive_assignment_funds_v2::within_original_case_bounds_v2(&a.bundle, &case, &funds)
            || new != NativeRowBody::Assignment(a)
        {
            return Err(mismatch());
        }
        Ok(previous)
    }

    pub(super) fn close(
        self,
        frame: &AssignmentJournalFrameRow,
        adjacent: &PalwDeltaEntryV2,
    ) -> Result<AcceptedOrigin, PalwStateV2Error> {
        // The close writer emits exactly Assignment, frame, head.
        if !self.assignment.is_some_and(|entry| std::ptr::eq(entry, adjacent)) {
            return Err(mismatch());
        }
        let (old, new) = change(self.assignment)?;
        let NativeRowBody::Assignment(mut a) = old else { return Err(mismatch()) };
        let previous = a.last_event;
        let event = frame.header.origin;
        if a.id() != frame.header.assignment || a.status != AssignmentStatusV2::Open || !assignment_tx_precedes_v2(previous, event) {
            return Err(mismatch());
        }
        a.status = crate::palw_positive_assignment_funds_v2::unused_close_status_v2(
            frame.header.kind,
            event.accepted_daa,
            a.bundle.terms.result_before_daa,
        )
        .ok_or_else(mismatch)?;
        a.last_event = event;
        if new != NativeRowBody::Assignment(a) {
            return Err(mismatch());
        }
        Ok(previous)
    }

    #[inline(never)]
    pub(super) fn finish(
        self,
        frame: &AssignmentJournalFrameRow,
        prefix: &[PalwDeltaEntryV2],
    ) -> Result<(AcceptedOrigin, usize), PalwStateV2Error> {
        // The archive opens four adjacent writes, then the optional R
        // binding checked by binding_span, followed by the frame and head.
        // Preserve their actual order, including legacy unbound images.
        let binding = match prefix.last() {
            Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. }) => {
                matches!(
                    key_kind(key)?,
                    NativeRowKey::FundingRelayCustody {
                        purpose: misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin,
                        ..
                    }
                )
            }
            _ => false,
        };
        let end = prefix.len().checked_sub(usize::from(binding)).ok_or_else(mismatch)?;
        let start = end.checked_sub(4).ok_or_else(mismatch)?;
        for member in [self.assignment, self.retired, self.successor, self.account] {
            let entry = member.ok_or_else(mismatch)?;
            if !prefix[start..end].iter().any(|item| std::ptr::eq(item, entry)) {
                return Err(mismatch());
            }
        }
        let event = frame.header.origin;
        let (old, new) = change(self.assignment)?;
        let NativeRowBody::Assignment(mut a) = old else { return Err(mismatch()) };
        let previous = a.last_event;
        if a.id() != frame.header.assignment || !assignment_tx_precedes_v2(previous, event) {
            return Err(mismatch());
        }
        let NativeRowBody::AssignmentRole(role) = fresh(self.successor)? else { return Err(mismatch()) };
        let NativeRowBody::AssignmentProverFunding(f) = fresh(self.account)? else { return Err(mismatch()) };
        let expected_case = match a.status {
            AssignmentStatusV2::Open if event.accepted_daa < a.bundle.terms.result_before_daa => None,
            AssignmentStatusV2::Consumed { case, result } => Some((case, result)),
            _ => return Err(mismatch()),
        };
        if role.origin != event
            || f.consent.case != expected_case
            || f.last_settlement.is_some()
            || f.current_outpoint != Some(f.original_outpoint)
        {
            return Err(mismatch());
        }
        check_join_owner_v2(&a, &role, &f).map_err(|_| mismatch())?;
        let (prior, retired) = change(self.retired)?;
        let (NativeRowBody::AssignmentRole(before), NativeRowBody::AssignmentRole(after)) = (prior, retired) else {
            return Err(mismatch());
        };
        if before.role != AssignmentRoleV2::Prover
            || before.assignment != a.id()
            || before.bundle != role.bundle
            || before.bond == role.bond
            || !after.retired
            || !crate::palw_state_v2::positive_assignment::prover_history::active_at(&after, before, event)
        {
            return Err(mismatch());
        }
        a.last_event = event;
        if new != NativeRowBody::Assignment(a) {
            return Err(mismatch());
        }
        Ok((previous, start))
    }
}

// Compare the op13 payload with the newly installed account. The actual
// output is available at native emission. At staging the ordered write
// commitment binds this same account, even if the total is unchanged.
pub(in crate::palw_state_v2) fn check_join_material(
    entries: &[PalwDeltaEntryV2],
    body: &[u8],
    tx: Option<&Transaction>,
) -> Result<(u64, u64), PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::{matches_join_funding_body_v2, matches_join_funding_tx_v2};
    if !matches!(entries.len(), 6 | 7) {
        return Err(mismatch());
    }
    for entry in &entries[..4] {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. } = entry else { return Err(mismatch()) };
        if matches!(key_kind(key)?, NativeRowKey::AssignmentProverFunding { .. }) {
            let NativeRowBody::AssignmentProverFunding(f) = fresh(Some(entry))? else { return Err(mismatch()) };
            return if tx.map_or_else(|| matches_join_funding_body_v2(&f, body), |tx| matches_join_funding_tx_v2(&f, tx)) {
                // Initial fee and any already recorded admission accrual.
                // Never substitute the remaining balance at the selected tip.
                Ok((f.fee.initial, f.earned_service_due))
            } else {
                Err(mismatch())
            };
        }
    }
    Err(mismatch())
}

fn fresh(entry: Option<&PalwDeltaEntryV2>) -> Result<NativeRowBody, PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) }) = entry else {
        return Err(mismatch());
    };
    native(key, raw)
}
fn change(entry: Option<&PalwDeltaEntryV2>) -> Result<(NativeRowBody, NativeRowBody), PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { key, old: Some(a), new: Some(b), .. }) = entry else { return Err(mismatch()) };
    Ok((native(key, a)?, native(key, b)?))
}

// At the role CAS the original Assignment and any bound Case are still
// present on attach and detach. Re-read that Case, never its later tip.
#[inline(never)]
pub(super) fn check_role(aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>, key: &[u8], raw: &[u8]) -> Result<(), PalwStateV2Error> {
    let NativeRowBody::AssignmentRole(role) = native(key, raw)? else { return Err(mismatch()) };
    let get = |kind: NativeRowKey| {
        let k = (KERNEL_AUX_TABLE, kind.encode());
        native(&k.1, aux.get(&k).ok_or_else(mismatch)?)
    };
    let NativeRowBody::Assignment(mut a) = get(NativeRowKey::Assignment(role.assignment))? else { return Err(mismatch()) };
    let AssignmentRoleAuthorizationV2::Joined(join) = role.authorization else {
        return role.authenticate(&a).map_err(|_| mismatch());
    };
    let NativeRowBody::AssignmentJournalHead(head) = get(NativeRowKey::AssignmentJournalHead(role.assignment))? else {
        return Err(mismatch());
    };
    if a.last_event != role.origin && a.last_event != head.origin {
        return Err(mismatch());
    }
    a.last_event = head.origin;
    let case = match join.case {
        None if !aux.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(role.assignment).encode())) => None,
        None => return Err(mismatch()),
        Some((case, result)) => {
            let NativeRowBody::AssignmentUse(used) = get(NativeRowKey::AssignmentUse(role.assignment))? else {
                return Err(mismatch());
            };
            if used.binding.origin != used.origin
                || (used.case, used.result) != (case, result)
                || !assignment_tx_precedes_v2(used.origin, role.origin)
            {
                return Err(mismatch());
            }
            let NativeRowBody::Case(c) = get(NativeRowKey::Case(case))? else { return Err(mismatch()) };
            Some(c)
        }
    };
    super::super::successor::selected_work(&a, &join, a.prover_consent.max_attempts, case.as_ref(), role.origin, get)
        .map_err(|_| mismatch())?;
    role.authenticate(&a).map_err(|_| mismatch())
}
