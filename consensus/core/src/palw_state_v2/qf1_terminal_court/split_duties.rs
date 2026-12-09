//! Consent is append-only on the selected branch and follows the existing kernel-row undo log.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_tb1::{
    common_role::handover::{Handover, ScheduleOpening},
    rebootstrap::{RecoveryPurpose, RecoveryRound},
    split_contract::{self, Terms},
    split_windows::{Service, SplitWindows},
    vss_public::successor_ready::common_round_ref,
};
use std::io;

pub(super) const CONSENT: &[u8; 8] = b"TB1SCN01";
pub(super) const SCHEDULE: &[u8; 8] = b"TB1SCH06";

pub(super) fn schedule_key(assignment: Hash64) -> Vec<u8> {
    [SCHEDULE.as_slice(), assignment.as_byte_slice()].concat()
}
pub(super) fn key(assignment: Hash64, seat: u8) -> Vec<u8> {
    [CONSENT.as_slice(), assignment.as_byte_slice(), &[seat]].concat()
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent signed TB1 service windows")
}
fn consents(route: &PalwKernelRouteStateV1, assignment: Hash64) -> io::Result<[Option<Hash64>; 4]> {
    let mut ids = [None; 4];
    for (index, id) in ids.iter_mut().enumerate() {
        *id = route.aux.get(&(TABLE, key(assignment, index as u8))).map(|raw| borsh::from_slice(raw)).transpose()?;
    }
    Ok(ids)
}
fn unanimous(ids: [Option<Hash64>; 4], exact: Hash64) -> io::Result<bool> {
    if ids.iter().flatten().any(|id| *id != exact) {
        return Err(invalid());
    }
    Ok(ids.iter().all(Option::is_some))
}

/// Partial legacy opt-in retains the original paid floor. Event opt-in never
/// mixes with a key whose owner accepted a different generation contract.
fn consent_mode(ids: [Option<Hash64>; 4], terms: &Terms) -> io::Result<(bool, bool)> {
    if terms.amendment.is_some() {
        return Ok((unanimous(ids, split_contract::event_digest(terms)?)?, true));
    }
    if ids.iter().flatten().all(|id| *id == terms.digest) {
        return Ok((unanimous(ids, terms.digest)?, false));
    }
    let event = split_contract::event_digest(terms)?;
    Ok((unanimous(ids, event)?, true))
}
impl PalwChainStateV2 {
    /// The exact opening first accepted from a selected KEY06 owner and worker.
    /// Activation still requires all four seats and the predecessor quorum.
    pub fn tb1_successor_schedule(&self, assignment: Hash64) -> io::Result<Option<ScheduleOpening>> {
        self.kernel_route().and_then(|route| route.aux.get(&(TABLE, schedule_key(assignment))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub(crate) fn tb1_check_schedule_enrollment(
        &self, assignment: Hash64, opening: &ScheduleOpening, digest: Hash64,
    ) -> io::Result<()> {
        if let Some(enrolled) = self.tb1_successor_schedule(assignment)? {
            if borsh::to_vec(&enrolled)? != borsh::to_vec(opening)? {
                return Err(invalid());
            }
        }
        self.tb1_check_event_enrollment(assignment, digest)
    }

    pub(crate) fn tb1_split_for_new_allocation(&self, assignment: Hash64, rounds: &[RecoveryRound; 3]) -> io::Result<Option<SplitWindows>> {
        let Some(route) = self.kernel_route() else { return Ok(None) };
        let ids = consents(route, assignment)?;
        if ids.iter().all(Option::is_none) {
            return Ok(None);
        }
        let exact = split_contract::selected_terms(self, assignment)?;
        split_contract::compare_windows(&exact, rounds)?;
        let (complete, event) = consent_mode(ids, &exact)?;
        if event && !complete {
            return Err(invalid());
        }
        Ok(complete.then_some(exact.windows))
    }

    pub(crate) fn tb1_check_event_enrollment(&self, assignment: Hash64, digest: Hash64) -> io::Result<()> {
        let route = self.kernel_route().ok_or_else(invalid)?;
        let ids = consents(route, assignment)?;
        for (seat, id) in ids.into_iter().enumerate() {
            if self.tb1_common_duty_keys(assignment, seat as u8)?.is_some() && id != Some(digest) {
                return Err(invalid());
            }
            if id.is_some_and(|prior| prior != digest) {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(crate) fn tb1_has_event_consent(&self, assignment: Hash64) -> io::Result<bool> {
        let Some(route) = self.kernel_route() else { return Ok(false) };
        let ids = consents(route, assignment)?;
        if ids.iter().all(Option::is_none) {
            return Ok(false);
        }
        Ok(consent_mode(ids, &restored_terms(route, assignment)?)?.1)
    }

    pub(crate) fn tb1_unanimous_event_intent(&self, assignment: Hash64) -> io::Result<Option<Hash64>> {
        let Some(route) = self.kernel_route() else { return Ok(None) };
        let ids = consents(route, assignment)?;
        if ids.iter().all(Option::is_none) {
            return Ok(None);
        }
        let terms = restored_terms(route, assignment)?;
        let (complete, event) = consent_mode(ids, &terms)?;
        if !event {
            return Ok(None);
        }
        if !complete {
            return Err(invalid());
        }
        Ok(Some(split_contract::event_digest(&terms)?))
    }

    /// A physical reservation and activated, quorum-authorized handover are
    /// required. Preparatory KEY05 votes never activate native service.
    pub fn tb1_event_service(&self, assignment: Hash64) -> io::Result<bool> {
        let Some(row) = self.tb1_stage_reservation(assignment)? else { return Ok(false) };
        if !row.event_linked() {
            return Ok(false);
        }
        if row.assignment != assignment || row.split_windows()?.is_none() {
            return Err(invalid());
        }
        let intent = self.tb1_unanimous_event_intent(assignment)?.ok_or_else(invalid)?;
        let route = self.kernel_route().ok_or_else(invalid)?;
        check_activated_authority(route, &row, intent, false)?;
        Ok(true)
    }

    pub fn tb1_service_permits_at(
        &self,
        assignment: Hash64,
        purpose: RecoveryPurpose,
        service: Service,
        blue: u64,
        daa: u64,
    ) -> io::Result<bool> {
        self.tb1_service_permits_with_background(assignment, purpose, service, blue, daa, 0, 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tb1_service_permits_with_background(
        &self,
        assignment: Hash64,
        purpose: RecoveryPurpose,
        service: Service,
        blue: u64,
        daa: u64,
        ordinary_io: u64,
        ordinary_transport: u64,
    ) -> io::Result<bool> {
        if !matches!(purpose, RecoveryPurpose::Role) && self.tb1_event_service(assignment)? {
            let row = self.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
            if !row.event_permits(purpose, service, blue, daa) {
                return Ok(false);
            }
            let packet = row.event_resources(purpose, service).ok_or_else(invalid)?;
            let policy = &stage_capacity::ORIGINAL_WINDOW_POLICY;
            if row.policy != policy.id() || packet != policy.phases[purpose.ordinal() as usize][service.stage()] {
                return Err(invalid());
            }
            let bounds = stage_capacity::SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: daa, daa_max: daa };
            let mut reader = stage_capacity::SelectedRangeReader::new(self)?;
            let Some(parent) = self.last_point() else { return Ok(false) };
            if blue <= parent.blue_score || daa < parent.daa_score {
                return Ok(false);
            }
            let other = reader.upper_at(bounds)?;
            if packet
                .0
                .iter()
                .zip(other)
                .zip(policy.partition.0)
                .any(|((&own, other), cap)| own.checked_add(other).is_none_or(|sum| sum > cap))
            {
                return Ok(false);
            }
            let [compute, transient, verify, io, transport, _] = packet.0;
            let bytes = transient.div_ceil(crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR);
            return self.tb1_conditional_packet_room(
                blue,
                daa,
                [1, bytes, compute, transient, compute.max(transient), verify],
                io,
                transport,
                [ordinary_io, ordinary_transport],
            );
        }
        self.tb1_split_permits(assignment, purpose, service, daa)
    }
    pub fn tb1_split_permits(&self, assignment: Hash64, purpose: RecoveryPurpose, service: Service, daa: u64) -> io::Result<bool> {
        if let Some(row) = self.tb1_stage_reservation(assignment)? {
            if row.assignment != assignment {
                return Err(invalid());
            }
            if row.event_linked() && !matches!(purpose, RecoveryPurpose::Role) {
                return Ok(false);
            }
            return Ok(row.split_windows()?.is_none_or(|s| s.permits(purpose, service, daa)));
        }
        // A consenting successor cannot publish until its reservation has actually opened.
        let Some(route) = self.kernel_route() else { return Ok(true) };
        Ok(consents(route, assignment)?.iter().all(Option::is_none))
    }
}
pub(super) fn verify_allocation(state: &PalwChainStateV2, r: &stage_capacity::Reservation) -> io::Result<()> {
    let split = r.split_windows()?;
    let Some(route) = state.kernel_route() else {
        return if split.is_none() { Ok(()) } else { Err(invalid()) };
    };
    let ids = consents(route, r.assignment)?;
    if ids.iter().all(Option::is_none) {
        return if split.is_none() { Ok(()) } else { Err(invalid()) };
    }
    let terms = split_contract::selected_terms(state, r.assignment)?;
    let (complete, event) = consent_mode(ids, &terms)?;
    if event != r.event_linked() || (event && !complete) {
        return Err(invalid());
    }
    let expected = complete.then_some(terms.windows);
    if expected != split {
        return Err(invalid());
    }
    Ok(())
}
fn get<T: borsh::BorshDeserialize>(route: &PalwKernelRouteStateV1, tag: &[u8], id: Hash64) -> io::Result<T> {
    let key = [tag, id.as_byte_slice()].concat();
    route.aux_row(TABLE, &key).ok_or_else(invalid)
}
fn restored_terms(route: &PalwKernelRouteStateV1, assignment: Hash64) -> io::Result<Terms> {
    let own_round = common_round_ref(assignment, RecoveryPurpose::Role);
    let own_key = [handover::RECORD, own_round.as_byte_slice()].concat();
    let source = if let Some(bytes) = route.aux.get(&(TABLE, own_key)) {
        let owner: Handover = borsh::from_slice(bytes)?;
        if owner.assignment != assignment || owner.round() != own_round {
            return Err(invalid());
        }
        owner.source_round
    } else {
        route.aux_row(TABLE, handover::CURRENT).ok_or_else(invalid)?
    };
    let parent: Handover = get(route, handover::RECORD, source)?;
    let auth = get(route, handover::authorization::AUTHORITY, parent.assignment)?;
    let freeze = get(route, COMMON_ROLE_FREEZE, source)?;
    let selected = get(route, COMMON_ROLE_ASSIGNMENT, source)?;
    if parent.round() != source {
        return Err(invalid());
    }
    let proposed: Option<ScheduleOpening> = route.aux.get(&(TABLE, schedule_key(assignment)))
        .map(|raw| borsh::from_slice(raw)).transpose()?;
    split_contract::terms_from_history(&parent, auth, &freeze, &selected, assignment, proposed.as_ref())
}

/// Cross-check the native quorum record and its selected predecessor edge.
/// A stored event-shaped resource vector alone cannot create an authority.
/// Snapshot restoration also checks the three retained ML-DSA-87 votes.
fn check_activated_authority(
    route: &PalwKernelRouteStateV1,
    r: &stage_capacity::Reservation,
    intent: Hash64,
    verify_votes: bool,
) -> io::Result<()> {
    use crate::palw_tb1::common_role::handover::authorization::{self, Statement};
    let round = common_round_ref(r.assignment, RecoveryPurpose::Role);
    let handover: Handover = get(route, handover::RECORD, round)?;
    let parent: Handover = get(route, handover::RECORD, handover.source_round)?;
    let selected: crate::palw_tb1::common_role::CommonRoleAssignment = get(route, COMMON_ROLE_ASSIGNMENT, handover.source_round)?;
    let freeze: crate::palw_tb1::common_role::CommonRoleFreeze = get(route, COMMON_ROLE_FREEZE, handover.source_round)?;
    r.check_event_plan(&handover.plan, freeze.terms.evidence_until_exclusive)?;
    let authority: Hash64 = get(route, authorization::AUTHORITY, r.assignment)?;
    let predecessor: Hash64 = get(route, authorization::AUTHORITY, parent.assignment)?;
    let [next, id, block]: [Hash64; 3] = get(route, authorization::SUCCESSOR, predecessor)?;
    let retained: Vec<u8> = get(route, COHORT_CERTIFICATE, r.assignment)?;
    let prefix = retained.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?;
    let (raw, packet) = retained.split_at(prefix);
    let statement: Statement = borsh::from_slice(raw)?;
    let effective = if let Some(raw) = route.aux.get(&(TABLE, schedule_key(r.assignment))) {
        let proposed: ScheduleOpening = borsh::from_slice(raw)?;
        if borsh::to_vec(&proposed)? != borsh::to_vec(&handover.opening)? { return Err(invalid()); }
        let original = parent.opening.next().ok_or_else(invalid)?;
        split_contract::proposed_role_terms(&original, &proposed, &freeze.terms)?
    } else { freeze.terms.clone() };
    let expected_plan = handover.opening.plan(&effective, &selected.seats).ok_or_else(invalid)?;
    if borsh::to_vec(&expected_plan)? != borsh::to_vec(&handover.plan)? { return Err(invalid()); }
    let base = handover.plan.commitments().map_err(|_| invalid())?.0;
    if round != handover.round()
        || handover.assignment != r.assignment
        || parent.round() != handover.source_round
        || selected.freeze != r.assignment
        || selected.round != handover.source_round
        || selected.marker() != statement.role_result
        || statement.freeze != r.assignment
        || statement.role_round != handover.source_round
        || statement.generation != handover.epoch_number
        || parent.epoch_number.checked_add(1) != Some(statement.generation)
        || statement.id() != authority
        || statement.plan != split_contract::authorized_event_plan(base, intent)
        || statement.schedule != handover.opening.commitment()
        || statement.policy != r.policy
        || statement.parent_authority != predecessor
        || statement.parent_assignment != parent.assignment
        || next != r.assignment
        || id != authority
        || block == Hash64::default()
    {
        return Err(invalid());
    }
    if verify_votes {
        let mut keys = [[0; 2592]; 4];
        for (i, key) in keys.iter_mut().enumerate() {
            let get_binding = |assignment| -> io::Result<crate::palw_tb1::common_keys::CommonDutyKeyBinding> {
                route.aux_row(TABLE, &common_keys_row(assignment, i as u8)).ok_or_else(invalid)
            };
            let new = get_binding(r.assignment)?;
            if new.successor_key_commitment() != statement.key_commitments[i] {
                return Err(invalid());
            }
            *key = get_binding(parent.assignment)?.signing_key;
        }
        statement.verify_packet(&handover.opening, &keys, packet)?;
    }
    Ok(())
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((_, key), raw) in route.aux.range((TABLE, SCHEDULE.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(SCHEDULE))
    {
        let assignment = Hash64::from_bytes(key[SCHEDULE.len()..].try_into().map_err(|_| invalid())?);
        let opening: ScheduleOpening = borsh::from_slice(raw)?;
        let terms = restored_terms(route, assignment)?;
        let ids = consents(route, assignment)?;
        if terms.amendment != Some(opening.commitment()) || ids.iter().all(Option::is_none) {
            return Err(invalid());
        }
        consent_mode(ids, &terms)?;
    }
    let entries = route.aux.range((TABLE, CONSENT.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(CONSENT));
    for ((_, k), raw) in entries {
        let bytes: &[u8; 65] = k[CONSENT.len()..].try_into().map_err(|_| invalid())?;
        let assignment = Hash64::from_bytes(bytes[..64].try_into().map_err(|_| invalid())?);
        let seat = bytes[64];
        if seat >= 4 {
            return Err(invalid());
        }
        let binding: crate::palw_tb1::common_keys::CommonDutyKeyBinding =
            route.aux_row(TABLE, &common_keys_row(assignment, seat)).ok_or_else(invalid)?;
        if binding.assignment != assignment
            || binding.seat != seat
            || !route.aux.contains_key(&(TABLE, common_key_point_row(assignment, seat)))
        {
            return Err(invalid());
        }
        let terms = restored_terms(route, assignment)?;
        let id = borsh::from_slice::<Hash64>(raw)?;
        let ids = consents(route, assignment)?;
        let (_, event) = consent_mode(ids, &terms)?;
        if event {
            for (i, prior) in ids.iter().enumerate() {
                if route.aux.contains_key(&(TABLE, common_keys_row(assignment, i as u8))) && *prior != Some(id) {
                    return Err(invalid());
                }
            }
        }
        if id != terms.digest && id != split_contract::event_digest(&terms)? {
            return Err(invalid());
        }
        let reservation_key = [stage_capacity::RECORD, assignment.as_byte_slice()].concat();
        if route.aux.contains_key(&(TABLE, reservation_key))
            && !route
                .aux
                .contains_key(&(TABLE, [handover::RECORD, common_round_ref(assignment, RecoveryPurpose::Role).as_byte_slice()].concat()))
        {
            return Err(invalid());
        }
    }
    // Scan the reverse direction as well. A narrowed reservation needs all four matching approvals.
    for ((_, k), raw) in route
        .aux
        .range((TABLE, stage_capacity::RECORD.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(stage_capacity::RECORD))
    {
        let r: stage_capacity::Reservation = borsh::from_slice(raw)?;
        if k[stage_capacity::RECORD.len()..] != *r.assignment.as_byte_slice() {
            return Err(invalid());
        }
        let split = r.split_windows()?;
        let ids = consents(route, r.assignment)?;
        if split.is_none() && ids.iter().all(Option::is_none) {
            continue;
        }
        let terms = restored_terms(route, r.assignment)?;
        let (complete, event) = consent_mode(ids, &terms)?;
        if event != r.event_linked() || (event && !complete) {
            return Err(invalid());
        }
        let expected = complete.then_some(terms.windows);
        if event {
            check_activated_authority(route, &r, ids[0].ok_or_else(invalid)?, true)?;
        }
        if split != expected {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_mix_of_old_and_signed_bindings_uses_the_original_price_until_unanimous() {
        let id = Hash64::from_u64_word(13);
        for mask in 0u8..16 {
            let votes = std::array::from_fn(|i| (mask & (1 << i) != 0).then_some(id));
            assert_eq!(unanimous(votes, id).unwrap(), mask == 15);
        }
        let mut votes = [Some(id); 4];
        votes[2] = Some(Hash64::from_u64_word(12));
        assert!(unanimous(votes, id).is_err());
    }
}
