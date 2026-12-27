//! V4 is a preparation mandate. A quorum certificate fixes the roster and
//! source block, but never substitutes for activation at Job admission.
use super::{CycleLeaseV1, Hash64, PalwChainStateV2, Params, io};
use crate::palw_tb1::common_role::handover::restart::ledger;
use crate::palw_tb1::{
    common_role::handover::authorization::Statement,
    rebootstrap::RecoveryPurpose,
    vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "certified cycle differs from the selected ROLE certificate or generation")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CertifiedRole {
    pub assignment: Hash64,
    pub authority: Hash64,
    pub certificate: Hash64,
    pub generation: u64,
}

impl CertifiedRole {
    fn matches(self, lease: &CycleLeaseV1) -> bool {
        lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR
            && self.assignment == lease.role_assignment
            && self.generation == lease.role_epoch
            && self.certificate == lease.source_anchor
    }
}

// The restart contract persists the DAA of B. Older calendars retain
// only its block identity; never substitute H or the current tip for B.
fn selected_edge(
    params: &Params, state: &PalwChainStateV2, statement: &Statement,
) -> io::Result<(CertifiedRole, Option<u64>)> {
    let [assignment, authority, certificate] = state.tb1_cohort_successor(statement.parent_authority)?.ok_or_else(invalid)?;
    let rules = params.palw_tb1_generation.as_ref().ok_or_else(invalid)?;
    let selected = state.tb1_common_role_assignment(statement.role_round)?.ok_or_else(invalid)?;
    if [assignment, authority, certificate].contains(&Hash64::default())
        || assignment != statement.freeze
        || authority != statement.id()
        || assignment == statement.parent_assignment
        || authority == statement.parent_authority
        || selected.freeze != assignment
        || selected.round != statement.role_round
        || selected.block == certificate
        || state.tb1_cohort_authority(assignment)? != Some(authority)
        || state.tb1_cohort_authority(statement.parent_assignment)? != Some(statement.parent_authority)
        || !state
            .tb1_generation_decision(assignment)?
            .is_some_and(|d| d.authorizes_successor(rules, statement.parent_assignment, selected.block))
    {
        return Err(invalid());
    }
    let certified_at = match (rules.restart, state.tb1_restart_record(ledger::consumption_key(statement))?) {
        (None, None) => None,
        (Some(windows), Some(record))
            if record.assignment == assignment && record.authority == authority && record.certified_block == certificate
                && record.windows == windows && record.calendar == rules.calendar_id() =>
        {
            let point = state.last_point().ok_or_else(invalid)?;
            if record.certified_at > point.daa_score || (certificate == point.block && record.certified_at != point.daa_score) {
                return Err(invalid());
            }
            Some(record.certified_at)
        }
        _ => return Err(invalid()),
    };
    Ok((CertifiedRole { assignment, authority, certificate, generation: statement.generation }, certified_at))
}

/// Rebuild the one pending successor from its retained three-vote packet.
/// No activation receipt is synthesized, even for the unsigned preview.
pub fn pending(params: &Params, state: &PalwChainStateV2) -> io::Result<Option<CertifiedRole>> {
    Ok(inspect_pending(params, state, None)?.map(|(role, _)| role))
}

/// Project the same remaining handover opportunity that native admission
/// checks, without treating a future opening as a selected handover.
pub fn pending_at(
    params: &Params, state: &PalwChainStateV2, candidate_blue: u64, candidate_daa: u64,
) -> io::Result<Option<CertifiedRole>> {
    if state.last_point().is_none_or(|point| candidate_blue <= point.blue_score || candidate_daa < point.daa_score) {
        return Err(invalid());
    }
    Ok(inspect_pending(params, state, Some((candidate_blue, candidate_daa)))?.map(|(role, _)| role))
}

// Earliest remaining opportunity, without committing to an activation
// or shortening the normal/restart windows. No extrapolation of DAA.
fn earliest(daa: u64, start: u64, end: u64, restart: Option<ledger::RestartWindows>) -> Option<u64> {
    let mut first = daa.max(start);
    if let Some(windows) = restart {
        if first >= start.checked_add(windows.normal_until_offset)? {
            first = first.max(start.checked_add(windows.from_offset)?);
        }
        if first >= start.checked_add(windows.until_offset)? {
            return None;
        }
    }
    (first < end).then_some(first)
}

fn inspect_pending(
    params: &Params, state: &PalwChainStateV2, candidate: Option<(u64, u64)>,
) -> io::Result<Option<(CertifiedRole, Option<u64>)>> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    if !params.certified_successor_v4_active_at(point.daa_score) {
        return Ok(None);
    }
    let Some(parent) = CommonVssEpoch::from_state(state)? else { return Ok(None) };
    let Some(id) = parent.authority_id else { return Ok(None) };
    let Some([assignment, authority, _]) = state.tb1_cohort_successor(id)? else { return Ok(None) };
    let (statement, opening) = Statement::certified_opening(params, state, authority)?;
    if statement.parent_assignment != parent.assignment
        || statement.parent_authority != id
        || statement.role_round != parent.round_ref(RecoveryPurpose::Role)
        || parent.epoch_number.checked_add(1) != Some(statement.generation)
        || state.tb1_common_handover(common_round_ref(assignment, RecoveryPurpose::Role))?.is_some()
    {
        return Err(invalid());
    }
    let (role, certified_at) = selected_edge(params, state, &statement)?;
    if certified_at.is_some_and(|daa| !params.certified_successor_v4_active_at(daa)) {
        return Ok(None);
    }
    if let Some((blue, daa)) = candidate {
        let freeze = state.tb1_common_role_freeze(statement.role_round)?.ok_or_else(invalid)?;
        let rules = params.palw_tb1_generation.as_ref().ok_or_else(invalid)?;
        let old_end = parent.plan.rounds.iter().map(|r| r.deadline_exclusive_daa).max().ok_or_else(invalid)?;
        let Some(first) =
            earliest(daa.max(old_end), freeze.terms.service_from_daa, freeze.terms.service_until_exclusive, rules.restart)
        else {
            return Ok(None);
        };
        // The carrier contains just this lease. Even in the best case H
        // follows it. Do not extrapolate the candidate score from its parent.
        if !opening.can_follow_lease(blue, first)
            || ledger::admission(params, state, &statement, first)?.is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some((role, certified_at)))
}

/// The certificate must already be selected at the exact signed source.
pub fn at_certificate(params: &Params, state: &PalwChainStateV2, anchor: Hash64) -> io::Result<CertifiedRole> {
    if state.last_point().is_none_or(|point| point.block != anchor) {
        return Err(invalid());
    }
    pending(params, state)?.filter(|r| r.certificate == anchor).ok_or_else(invalid)
}

pub(super) fn check_selected(
    params: &Params,
    state: &PalwChainStateV2,
    lease: &CycleLeaseV1,
    admission: Option<(u64, u64)>,
) -> io::Result<()> {
    let Some((candidate_blue, candidate_daa)) = admission else {
        return at_certificate(params, state, lease.source_anchor)?.matches(lease).then_some(()).ok_or_else(invalid);
    };
    if candidate_daa >= lease.original_service_until_exclusive_daa
        || state.last_point().is_none_or(|p| candidate_blue <= p.blue_score || candidate_daa < p.daa_score)
    {
        return Err(invalid());
    }
    let active = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
    if active.assignment == lease.role_assignment {
        if active.authority_block() != Some(lease.source_anchor)
            || active.authority_id.is_none()
            || active.epoch_number != lease.role_epoch
            || active.activated_at == lease.source_anchor
        {
            return Err(invalid());
        }
        return Ok(());
    }
    pending_at(params, state, candidate_blue, candidate_daa)?
        .filter(|role| role.matches(lease))
        .map(|_| ())
        .ok_or_else(invalid)
}

/// Restoring old obligations uses their own signed edge, not the current
/// committee. This path cannot grant new work to a retired assignment.
pub(crate) fn check_retained(
    params: &Params, state: &PalwChainStateV2, receipt: &crate::palw_state_v2::fast_cycle::FastCycleLeaseReceipt,
) -> io::Result<()> {
    let lease = &receipt.lease;
    let round = common_round_ref(lease.role_assignment, RecoveryPurpose::Role);
    let (role, certified_at) = if state.tb1_common_handover(round)?.is_some() {
        let (statement, _) = Statement::audit_handover(params, state, round)?;
        selected_edge(params, state, &statement)?
    } else {
        inspect_pending(params, state, None)?.ok_or_else(invalid)?
    };
    if !role.matches(lease)
        || receipt.accepted_block == role.certificate
        || receipt.accepted_daa >= lease.original_service_until_exclusive_daa
        || certified_at.is_some_and(|daa| daa > receipt.accepted_daa || !params.certified_successor_v4_active_at(daa))
    {
        return Err(invalid());
    }
    let duty = state.tb1_common_service_duty(role.assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
    if receipt.seats != duty.seats
        || lease.per_seat_exposure_sompi < duty.exposure_sompi
        || duty.service_until_exclusive != lease.original_service_until_exclusive_daa
        || duty.evidence_until_exclusive != lease.original_evidence_until_exclusive_daa
    {
        return Err(invalid());
    }
    for (seat, expected) in lease.operational_keys.iter().enumerate() {
        let row = state.tb1_common_duty_keys(role.assignment, seat as u8)?.ok_or_else(invalid)?;
        if row.assignment != role.assignment || usize::from(row.seat) != seat
            || (row.operator, row.bond) != duty.seats[seat] || super::super::permit::owner_key_commitment(&row.signing_key) != *expected
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_cannot_reserve_funds_beyond_the_last_possible_handover() {
        let windows = Some(ledger::RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 12 });
        for (now, expected) in
            [(70, Some(100)), (103, Some(103)), (104, Some(108)), (107, Some(108)), (108, Some(108)), (111, Some(111)), (112, None)]
        {
            assert_eq!(earliest(now, 100, 200, windows), expected);
        }
        assert_eq!(earliest(104, 100, 108, windows), None);
        assert_eq!(earliest(104, 100, 108, None), Some(104));
        assert_eq!(earliest(108, 100, 108, None), None);
        assert_eq!(earliest(99, u64::MAX - 8, u64::MAX, windows), None);
    }

    #[test]
    fn source_identity_and_generation_survive_neither_replacement_nor_version_reuse() {
        let mut lease = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().lease;
        lease.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
        lease.seal_intents();
        let h = Hash64::from_u64_word;
        let edge = CertifiedRole {
            assignment: lease.role_assignment,
            authority: h(44),
            certificate: lease.source_anchor,
            generation: lease.role_epoch,
        };
        assert!(edge.matches(&lease));
        assert!(!CertifiedRole { assignment: h(46), ..edge }.matches(&lease));
        assert!(!CertifiedRole { certificate: h(47), ..edge }.matches(&lease));
        assert!(!CertifiedRole { generation: edge.generation + 1, ..edge }.matches(&lease));
        let mut v3 = CycleLeaseV1 { version: CycleLeaseV1::RESIDENT, ..lease };
        v3.seal_intents();
        assert!(!edge.matches(&v3));
        assert_ne!(v3.owner_domain(), lease.owner_domain());
        assert_ne!(v3.worker_domain(), lease.worker_domain());
        assert_ne!(v3.id(), lease.id());
        assert_ne!(v3.funding_intent, lease.funding_intent);
        assert_ne!(v3.capacity_reservation, lease.capacity_reservation);
        assert!(v3.conflicts(&lease) && lease.conflicts(&v3));
    }
}
