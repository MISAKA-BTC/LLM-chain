//! A retained Join changes the incumbent and installs one personal lock
//! in the same control. Validate the original direction on both edges.
//! Nothing here grants admission or interprets an r1 Join as a new Open.
use super::*;
use crate::palw_positive_assignment_funds_v2::{assignment_tx_precedes_v2, check_join_owner_v2};
use misaka_palw_positive_contract::assignment::{
    AssignmentRoleV2,
    rows::{AssignmentJournalFrameRow, AssignmentRoleAuthorizationV2, AssignmentStatusV2},
};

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
    pub(super) fn finish(self, frame: &AssignmentJournalFrameRow) -> Result<AcceptedOrigin, PalwStateV2Error> {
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
        Ok(previous)
    }
}

fn fresh(entry: Option<&PalwDeltaEntryV2>) -> Result<NativeRowBody, PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { key, old: None, new: Some(raw), .. }) = entry else { return Err(mismatch()) };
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
    super::super::successor::selected_work(&a, &join, a.prover_consent.max_attempts, case.as_ref(), role.origin)
        .map_err(|_| mismatch())?;
    role.authenticate(&a).map_err(|_| mismatch())
}
