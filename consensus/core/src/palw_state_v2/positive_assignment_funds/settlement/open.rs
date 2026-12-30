//! The writer puts the nonce, A account and three roles before the
//! optional R binding and the first journal frame. The same slice must
//! be complete on attach, detach and at a retained prefix boundary.
use super::*;
use crate::palw_state_v2::positive_assignment::{self as admission, inventory};
use misaka_palw_positive_contract::assignment::{
    AssignmentNonceV2, AssignmentRoleV2,
    funding_relay::RelayFundingPurposeV2::PosterA,
    rows::{AssignmentJournalFrameRow, AssignmentRow, AssignmentStatusV2},
};

fn row(entry: &PalwDeltaEntryV2, fresh: bool) -> Result<NativeRowBody, PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(bytes) } = entry else {
        return Err(mismatch());
    };
    if fresh && old.is_some() {
        return Err(mismatch());
    }
    native(key, bytes)
}

fn nonce(entry: &PalwDeltaEntryV2, a: &AssignmentRow) -> Result<AssignmentNonceV2, PalwStateV2Error> {
    let NativeRowBody::AssignmentNonce(after) = row(entry, false)? else { return Err(mismatch()) };
    let before = match entry {
        PalwDeltaEntryV2::KernelRouteRow { key, old: Some(bytes), .. } => {
            let NativeRowBody::AssignmentNonce(before) = native(key, bytes)? else { return Err(mismatch()) };
            before.nonce
        }
        _ => AssignmentNonceV2::default(),
    };
    if after.poster != a.bundle.terms.poster
        || before.after_accepting(a.bundle.terms.poster_nonce).map_err(|_| mismatch())? != after.nonce
    {
        return Err(mismatch());
    }
    Ok(after.nonce)
}

#[inline(never)]
fn initial_role(
    entry: &PalwDeltaEntryV2,
    kind: AssignmentRoleV2,
    a: &AssignmentRow,
    funds: &AssignmentFundingRow,
) -> Result<(), PalwStateV2Error> {
    let NativeRowBody::AssignmentRole(role) = row(entry, true)? else { return Err(mismatch()) };
    let expected = inventory::role_image(a, kind, &role.key, &role.signature)?;
    if role.retired {
        return Err(mismatch());
    }
    inventory::check_image(expected, &role, funds)
}

struct Opening {
    a: AssignmentRow,
    funds: AssignmentFundingRow,
    nonce: AssignmentNonceV2,
    frame: AssignmentJournalFrameRow,
    retention: u64,
    count: usize,
}

#[inline(never)]
fn decode(tail: &[PalwDeltaEntryV2]) -> Result<Opening, PalwStateV2Error> {
    let [sequence, assignment, account, poster, worker, prover, rest @ ..] = tail else { return Err(mismatch()) };
    let NativeRowBody::Assignment(a) = row(assignment, true)? else { return Err(mismatch()) };
    let NativeRowBody::AssignmentFunding(funds) = row(account, true)? else { return Err(mismatch()) };
    let nonce = nonce(sequence, &a)?;
    if a.status != AssignmentStatusV2::Open
        || a.last_event != a.origin
        || !admission::matches_poster_open_v2(&a, &funds)
        || funds.last_settlement.is_some()
        || funds.current_outpoint != Some(funds.original_outpoint)
        || funds.worker_reserve != funds.worker.initial
        || funds.liability_floor != funds.capital.initial
        || funds.earned_service_due != 0
    {
        return Err(mismatch());
    }
    initial_role(poster, AssignmentRoleV2::Poster, &a, &funds)?;
    initial_role(worker, AssignmentRoleV2::Worker, &a, &funds)?;
    initial_role(prover, AssignmentRoleV2::Prover, &a, &funds)?;
    let first = rest.first().ok_or_else(mismatch)?;
    let (frame, count) = match row(first, false)? {
        NativeRowBody::FundingRelayCustody(c) if c.purpose == PosterA && c.funding_outpoint == funds.original_outpoint => {
            let b = c.binding.ok_or_else(mismatch)?;
            if !matches!(first, PalwDeltaEntryV2::KernelRouteRow { old: Some(_), .. })
                || b.original_contract != a.bundle.id()
                || b.predecessor.is_some()
                || b.origin != a.origin
                || b.original_funding != funds.original_outpoint
                || b.reservation != funds.reservation
            {
                return Err(mismatch());
            }
            (rest.get(1).ok_or_else(mismatch)?, 9)
        }
        NativeRowBody::AssignmentJournalFrame(_) => (first, 8),
        _ => return Err(mismatch()),
    };
    let NativeRowBody::AssignmentJournalFrame(frame) = row(frame, true)? else { return Err(mismatch()) };
    let head = tail.get(count - 1).ok_or_else(mismatch)?;
    let NativeRowBody::AssignmentJournalHead(initial) = row(head, true)? else { return Err(mismatch()) };
    if initial.retention_until_daa < a.bundle.terms.reserve_until_daa
        || frame.header.kind != AssignmentJournalEventKindV2::Open
        || frame.header.assignment != a.id()
        || frame.header.origin != a.origin
        || frame.header.ordinal != 0
        || check_frame_head(&frame, head)?.is_some()
    {
        return Err(mismatch());
    }
    Ok(Opening { a, funds, nonce, frame, retention: initial.retention_until_daa, count })
}

pub(super) fn frame_offset(state: Option<&PalwChainStateV2>, tail: &[PalwDeltaEntryV2]) -> Result<usize, PalwStateV2Error> {
    let opening = decode(tail)?;
    // A prior R remains in the parent on both edges of this Open. A
    // truncated group cannot silently turn that source into a legacy A.
    if let Some(state) = state {
        check_binding_presence(state, opening.funds.original_outpoint, PosterA, tail.get(6))?;
    }
    Ok(opening.count - 2)
}

// Compare the original approval with the historical registry. A role
// retired at the selected tip must still have been eligible at Open.
#[inline(never)]
fn roles(
    entries: &[PalwDeltaEntryV2],
    states: (&PalwChainStateV2, &PalwChainStateV2),
    opening: &Opening,
    mut signatures: &[u8],
    floor: u64,
) -> Result<(), PalwStateV2Error> {
    use AssignmentRoleV2::{Poster, Prover, Worker};
    let (prefix, selected) = states;
    let rows = PositiveRowsV2::new(selected);
    if entries.len() != 3 {
        return Err(mismatch());
    }
    for (entry, kind) in entries.iter().zip([Poster, Worker, Prover]) {
        let original = inventory::original_role(prefix, &opening.a, kind, &mut signatures, mismatch)?;
        if admission::eligible_role_key_v2(prefix, original.bond, floor)? != &original.key
            || row(entry, true)? != NativeRowBody::AssignmentRole(original.clone())
        {
            return Err(mismatch());
        }
        let key = NativeRowKey::AssignmentRole { assignment: opening.a.id(), role: kind, bond: original.bond };
        let Some(NativeRowBody::AssignmentRole(current)) = rows.read(key).map_err(|_| mismatch())?.map(|v| v.body) else {
            return Err(mismatch());
        };
        inventory::check_image(original, &current, &opening.funds)?;
    }
    Ok(())
}

#[inline(never)]
fn relay(
    entry: &PalwDeltaEntryV2,
    states: (&PalwChainStateV2, &PalwChainStateV2),
    opening: &Opening,
    live: bool,
) -> Result<(), PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { key, old: Some(pending), new: Some(new), .. } = entry else {
        return Err(mismatch());
    };
    let (prefix, selected) = states;
    let before = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let after = &selected.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let funding = opening.funds.original_outpoint;
    let index = NativeRowKey::FundingRelayAuthorization { funding, purpose: PosterA };
    let Some(NativeRowBody::FundingRelayAuthorization(auth)) =
        PositiveRowsV2::new(prefix).read(index).map_err(|_| mismatch())?.map(|v| v.body)
    else {
        return Err(mismatch());
    };
    let NativeRowBody::FundingRelayCustody(mut bound) = native(key, new)? else { return Err(mismatch()) };
    if !poster_package(&opening.a, &opening.funds, None, &auth, &bound)? {
        return Err(mismatch());
    }
    bound.binding = None;
    if native(key, pending)? != NativeRowBody::FundingRelayCustody(bound) {
        return Err(mismatch());
    }
    archive::retained_relay(before, after, funding, PosterA, new, live)
}

impl AssignmentControlBoundaryV2 {
    /// The native loader has already verified Full, the populated inputs,
    /// the parent, the executed prefix root and the literal Open envelope.
    /// Validate the rows at that boundary, not another Open by this payer.
    pub fn check_archived_open_v2(
        &self,
        states: (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        frame: AssignmentJournalFrameRow,
        tx: &Transaction,
        material: &crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
        floor: u64,
    ) -> Result<(), PalwStateV2Error> {
        let (prefix, selected) = states;
        let start = usize::try_from(self.before_delta_end).map_err(|_| mismatch())?;
        let tail = delta.entries.get(start..).ok_or_else(mismatch)?;
        let opening = decode(tail)?;
        let entries = &tail[..opening.count];
        let a = &opening.a;
        if opening.frame != frame
            || a.origin != self.origin
            || self.assignment != a.id()
            || self.origin.accepting_block.0 != delta.point.block.as_bytes()
            || self.origin.accepted_daa != delta.point.daa_score
            || self.origin.accepted_blue_score != delta.point.blue_score
            || self.origin.event_ordinal != 0
            || material.funding_relay.requires_relay() != (opening.count == 9)
        {
            return Err(mismatch());
        }
        let before = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
        for entry in entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, .. } = entry else {
                return Err(mismatch());
            };
            if before.get(&(KERNEL_AUX_TABLE, key.clone())) != old.as_ref() {
                return Err(mismatch());
            }
        }
        let rows = PositiveRowsV2::new(selected);
        let current = rows.assignment(a.id()).map_err(|_| mismatch())?;
        let Some(NativeRowBody::AssignmentNonce(sequence)) =
            rows.read(NativeRowKey::AssignmentNonce(a.bundle.terms.poster)).map_err(|_| mismatch())?.map(|v| v.body)
        else {
            return Err(mismatch());
        };
        let mut original = current.assignment;
        original.status = AssignmentStatusV2::Open;
        original.last_event = original.origin;
        let live = current.funding == opening.funds;
        if original != *a
            || !admission::retains_nonce(opening.nonce, sequence.nonce)
            || current.journal.retention_until_daa != material.custody.retention_until_daa
            || (!live
                && (!poster_progress(&opening.funds, &current.funding)
                    || current.funding.last_settlement.is_none_or(|last| {
                        last.origin.event_ordinal != 0
                            || !crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(a.origin, last.origin)
                    })))
        {
            return Err(mismatch());
        }
        if opening.retention != current.journal.retention_until_daa {
            return Err(mismatch());
        }
        let rules = NativeAssignmentRulesV2::from_original_material_data_v2(a, material).map_err(|_| mismatch())?;
        let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(mismatch)?;
        let signatures = admission::open_role_signature_bytes_v2(&rules, a, body)?;
        roles(&entries[3..6], states, &opening, signatures, floor)?;
        crate::palw_positive_assignment_funds_v2::check_archived_assignment_funding_v2(&a.bundle, &opening.funds, tx, &material.money)
            .map_err(|_| mismatch())?;
        if material.funding_relay.requires_relay() {
            relay(&entries[6], states, &opening, live)?;
        }
        Ok(())
    }
}
