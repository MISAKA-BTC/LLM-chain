//! Consent is append-only on the selected branch and follows the existing kernel-row undo log.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_tb1::{
    common_role::handover::{Handover, ScheduleOpening},
    rebootstrap::{RecoveryPurpose, RecoveryRound},
    split_contract::{
        self, Terms,
        default_schedule::{DefaultScheduleProposal, RULES_VERSION},
    },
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
fn decode_proposal(raw: &[u8]) -> io::Result<DefaultScheduleProposal> {
    let proposal: DefaultScheduleProposal = borsh::from_slice(raw)?;
    if !matches!(proposal.rules_version, RULES_VERSION | crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION)
        || proposal.source_parent == Hash64::default()
    {
        return Err(invalid());
    }
    Ok(proposal)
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
    /// An adoption may designate only an actually selected successor with no
    /// existing owner consent, key, authority, certificate or resource booking.
    pub(crate) fn tb1_successor_is_unsigned(&self, assignment: Hash64) -> io::Result<bool> {
        let Some(route) = self.kernel_route() else { return Ok(false) };
        if consents(route, assignment)?.iter().any(Option::is_some)
            || self.tb1_successor_proposal(assignment)?.is_some()
            || self.tb1_cohort_authority(assignment)?.is_some()
            || self.tb1_cohort_certificate(assignment)?.is_some()
            || self.tb1_stage_reservation(assignment)?.is_some()
        {
            return Ok(false);
        }
        for seat in 0..4 {
            if self.tb1_common_duty_keys(assignment, seat)?.is_some()
                || route.aux.contains_key(&(TABLE, common_key_point_row(assignment, seat)))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The original derivation parent and rule are retained with the exact
    /// opening first accepted from a selected KEY06 owner and worker.
    /// Activation still requires all four seats and the predecessor quorum.
    pub fn tb1_successor_proposal(&self, assignment: Hash64) -> io::Result<Option<DefaultScheduleProposal>> {
        self.kernel_route()
            .and_then(|route| route.aux.get(&(TABLE, schedule_key(assignment))))
            .map(|bytes| decode_proposal(bytes))
            .transpose()
    }

    pub fn tb1_successor_schedule(&self, assignment: Hash64) -> io::Result<Option<ScheduleOpening>> {
        Ok(self.tb1_successor_proposal(assignment)?.map(|proposal| proposal.opening))
    }

    pub(crate) fn tb1_check_proposal_enrollment(
        &self,
        assignment: Hash64,
        proposal: &DefaultScheduleProposal,
        digest: Hash64,
    ) -> io::Result<()> {
        if let Some(enrolled) = self.tb1_successor_proposal(assignment)?
            && borsh::to_vec(&enrolled)? != borsh::to_vec(proposal)?
        {
            return Err(invalid());
        }
        self.tb1_check_event_enrollment(assignment, digest)
    }

    pub(crate) fn tb1_split_for_new_allocation(
        &self,
        assignment: Hash64,
        rounds: &[RecoveryRound; 3],
    ) -> io::Result<Option<SplitWindows>> {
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
        // Only a new candidate sees the current predecessor state.
        // Reopening the ancestral release at its own header (including
        // repeated DAA) still uses its original contract below.
        if purpose == RecoveryPurpose::Role
            && self.last_point().is_some_and(|p| blue > p.blue_score)
            && self.kernel_route().is_some_and(|r| r.aux.contains_key(&(TABLE, super::position::KEY.to_vec())))
            && let Some(row) = self.tb1_stage_reservation(assignment)?
            && let Some(start) = self.tb1_initial_capacity_start(&row)?
        {
            let round = common_round_ref(assignment, purpose);
            let result = self.tb1_common_role_assignment(round)?;
            if service == Service::Release && result.is_some() { return Ok(false); }
            if row.policy == stage_capacity::ORIGINAL_WINDOW_POLICY.id() {
                let role = &start.plan.rounds[purpose.ordinal() as usize];
                let Some(freeze) = self.tb1_common_role_freeze(round)? else { return Ok(false) };
                if freeze.round != round || freeze.terms.policy_root() != role.freeze_policy
                    || blue <= role.vss_and_freeze_blue[5]
                {
                    return Ok(false);
                }
                // A prior step must already be selected. No certificate
                // in the candidate itself can unlock another carrier.
                let short = self.tb1_short_freeze(round)?;
                if service == Service::ShortFreeze {
                    if short.is_some() || result.is_some() { return Ok(false); }
                } else {
                    let Some([block, close, id]) = short else { return Ok(false) };
                    if block == close || close != freeze.block || id != freeze.id() { return Ok(false); }
                    if service == Service::Handover {
                        if result.is_none_or(|r| r.round != round || r.freeze != id) { return Ok(false); }
                    } else if result.is_some() {
                        return Ok(false);
                    }
                }
            }
        }
        self.tb1_split_permits(assignment, purpose, service, daa)
    }
    /// Reconstruct the direct-only scope from selected rows, never from
    /// the current cohort. The direct receipt survives a later handover.
    pub(crate) fn tb1_initial_capacity_start(
        &self, row: &stage_capacity::Reservation,
    ) -> io::Result<Option<crate::palw_tb1::direct::StartReceipt>> {
        let Some(route) = self.kernel_route() else { return Ok(None) };
        if initial_capacity_network(route, row)?.is_none() { return Ok(None); }
        // Includes all four registrations, duty keys and the authority.
        let start = self.tb1_common_direct_start()?.ok_or_else(invalid)?;
        // The same cursor must name the point being priced. A valid row
        // belonging to another selected branch cannot free capacity here.
        let raw = route.aux.get(&(TABLE, super::position::KEY.to_vec())).ok_or_else(invalid)?;
        let ([_, rules, _, _], _): ([Hash64; 4], u64) = borsh::from_slice(raw)?;
        self.tb1_selected_position(start.genesis, rules)?;
        Ok(Some(start))
    }

    pub fn tb1_split_permits(&self, assignment: Hash64, purpose: RecoveryPurpose, service: Service, daa: u64) -> io::Result<bool> {
        let row = self.tb1_stage_reservation(assignment)?;
        if let Some(route) = self.kernel_route().filter(|r| r.aux.contains_key(&(TABLE, super::position::KEY.to_vec()))) {
            // W12 START has no successor Decision or KEY05 enrollment.
            // Use its actual four registrations and original ROLE interval.
            // A missing START or reservation cannot grant legacy service.
            let Some(start) = super::direct::selected(route)? else { return Ok(false) };
            if start.assignment == assignment {
                let row = row.ok_or_else(invalid)?;
                if self.tb1_initial_capacity_start(&row)?.is_none() {
                    return Err(invalid());
                }
                let role = &start.plan.rounds[RecoveryPurpose::Role.ordinal() as usize];
                return Ok(purpose == RecoveryPurpose::Role
                    && (role.release_from_daa..role.deadline_exclusive_daa).contains(&daa));
            }
        }
        if let Some(row) = row {
            if row.assignment != assignment {
                return Err(invalid());
            }
            if purpose != RecoveryPurpose::Role && row.event_linked() {
                return Ok(false);
            }
            return Ok(row.split_windows()?.is_none_or(|s| s.permits(purpose, service, daa)));
        }
        // A consenting successor cannot publish until its reservation has actually opened.
        let Some(route) = self.kernel_route() else { return Ok(true) };
        Ok(consents(route, assignment)?.iter().all(Option::is_none))
    }
}
// The W12 cursor is committed from the first selected child. W10/W11
// direct starts have no such cursor and retain their original accounting.
fn initial_capacity_network(route: &PalwKernelRouteStateV1, row: &stage_capacity::Reservation) -> io::Result<Option<Hash64>> {
    let Some(raw) = route.aux.get(&(TABLE, super::position::KEY.to_vec())) else { return Ok(None) };
    let Some(start) = super::direct::selected(route)? else { return Ok(None) };
    if start.assignment != row.assignment {
        return Ok(None);
    }
    super::position::validate_snapshot(route)?;
    // The first field of the fixed-width cursor is its Genesis.
    if !raw.starts_with(start.genesis.as_byte_slice())
        || start.reservations != row.id()
        || start.policy != row.policy
        || (start.blue, start.daa) != (row.accepted_blue, row.accepted_daa)
        || row.split_windows()?.is_some()
        || row.event_linked()
        || consents(route, row.assignment)?.iter().any(Option::is_some)
    {
        return Err(invalid());
    }
    row.check_plan_intervals(&start.plan, start.evidence_until_exclusive)?;
    Ok(Some(start.network))
}

pub(super) fn verify_allocation(state: &PalwChainStateV2, r: &stage_capacity::Reservation) -> io::Result<()> {
    let split = r.split_windows()?;
    let Some(route) = state.kernel_route() else {
        return if split.is_none() && r.direct_capacity_network().is_none() { Ok(()) } else { Err(invalid()) };
    };
    let ids = consents(route, r.assignment)?;
    if let Some(network) = r.direct_capacity_network() {
        // direct::bind installs all four key points before committing
        // capacity. The START receipt itself is written afterwards.
        if split.is_some() || r.event_linked() || ids.iter().any(Option::is_some)
            || !route.aux.contains_key(&(TABLE, super::position::KEY.to_vec()))
            || state.tb1_common_direct_start()?.is_some()
        {
            return Err(invalid());
        }
        super::position::validate_snapshot(route)?;
        for seat in 0..4 {
            let reg = state.tb1_direct_registration(seat)?.ok_or_else(invalid)?;
            reg.check_identity(network, r.assignment, usize::from(seat))?;
            if reg.blue >= r.accepted_blue || reg.daa > r.accepted_daa
                || state.tb1_common_key_point(r.assignment, seat)? != Some((reg.block, reg.blue))
                || state.tb1_common_duty_keys(r.assignment, seat)?.as_ref() != Some(&reg.binding)
            {
                return Err(invalid());
            }
        }
        return Ok(());
    }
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
    let proposed: Option<DefaultScheduleProposal> =
        route.aux.get(&(TABLE, schedule_key(assignment))).map(|raw| decode_proposal(raw)).transpose()?;
    let public = crate::palw_state_v2::gc2_protocol_profile::read_public_activation(route)?;
    if public.is_some_and(|a| parent.epoch_number > a.rules.predecessor_generation)
        && !route.aux.contains_key(&(TABLE, schedule_key(parent.assignment)))
    {
        return Err(invalid());
    }
    let capacity = crate::palw_state_v2::gc2_protocol_profile::read_capacity(route)?;
    if capacity.is_some_and(|c| parent.epoch_number > c.rules.predecessor_generation) {
        let prior = route.aux.get(&(TABLE, schedule_key(parent.assignment))).ok_or_else(invalid)?;
        if decode_proposal(prior)?.rules_version != crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION {
            return Err(invalid());
        }
    }
    split_contract::terms_from_history_with_capacity(
        &parent,
        auth,
        &freeze,
        &selected,
        assignment,
        proposed.as_ref(),
        public,
        capacity,
    )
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
        let proposal = decode_proposal(raw)?;
        if borsh::to_vec(&proposal.opening)? != borsh::to_vec(&handover.opening)? {
            return Err(invalid());
        }
        let original = parent.opening.next().ok_or_else(invalid)?;
        split_contract::proposed_role_terms(&original, &proposal.opening, &freeze.terms)?
    } else {
        freeze.terms.clone()
    };
    let expected_plan = handover.opening.plan(&effective, &selected.seats).ok_or_else(invalid)?;
    if borsh::to_vec(&expected_plan)? != borsh::to_vec(&handover.plan)? {
        return Err(invalid());
    }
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
    for ((_, key), raw) in
        route.aux.range((TABLE, SCHEDULE.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(SCHEDULE))
    {
        let assignment = Hash64::from_bytes(key[SCHEDULE.len()..].try_into().map_err(|_| invalid())?);
        let proposal = decode_proposal(raw)?;
        let terms = restored_terms(route, assignment)?;
        let ids = consents(route, assignment)?;
        if terms.amendment != Some(proposal.opening.commitment()) || ids.iter().all(Option::is_none) {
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
            && !route.aux.contains_key(&(
                TABLE,
                [handover::RECORD, common_round_ref(assignment, RecoveryPurpose::Role).as_byte_slice()].concat(),
            ))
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
        if initial_capacity_network(route, &r)?.is_some() {
            continue;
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
    fn restored_default_proposal_retains_source_and_rejects_unversioned_or_unknown_rows() {
        use crate::palw_tb1::common_role::handover::authorization::OPENING_BYTES;
        let opening: ScheduleOpening = borsh::from_slice(&[0; OPENING_BYTES]).unwrap();
        let mut proposal = DefaultScheduleProposal { source_parent: Hash64::from_u64_word(7), rules_version: RULES_VERSION, opening };
        let raw = borsh::to_vec(&proposal).unwrap();
        assert_eq!(raw.len(), crate::palw_tb1::split_contract::default_schedule::PROPOSAL_BYTES);
        assert_eq!(decode_proposal(&raw).unwrap().source_parent, proposal.source_parent);
        assert!(decode_proposal(&raw[..raw.len() - 1]).is_err());
        assert!(decode_proposal(&borsh::to_vec(&proposal.opening).unwrap()).is_err());
        let mut extended = raw;
        extended.push(0);
        assert!(decode_proposal(&extended).is_err());
        proposal.rules_version = crate::palw_gc2::capacity_v1::SCHEDULE_RULES_VERSION;
        assert_eq!(decode_proposal(&borsh::to_vec(&proposal).unwrap()).unwrap().rules_version, proposal.rules_version);
        // Structural decoding accepts v2; the retained cohort/descriptor check
        // is mandatory before it can become a signing authority.
        proposal.rules_version += 1;
        assert!(decode_proposal(&borsh::to_vec(&proposal).unwrap()).is_err());
        proposal.rules_version = RULES_VERSION;
        proposal.source_parent = Hash64::default();
        assert!(decode_proposal(&borsh::to_vec(&proposal).unwrap()).is_err());
    }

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

    fn h(value: u64) -> Hash64 {
        Hash64::from_u64_word(value)
    }

    fn put<T: borsh::BorshSerialize>(route: &mut PalwKernelRouteStateV1, key: Vec<u8>, value: &T) {
        route.aux.insert((TABLE, key), borsh::to_vec(value).unwrap());
    }

    fn row_key(prefix: &[u8], id: Hash64) -> Vec<u8> {
        [prefix, id.as_byte_slice()].concat()
    }

    struct ScheduleFixture {
        state: PalwChainStateV2,
        parent: Handover,
        freeze: crate::palw_tb1::common_role::CommonRoleFreeze,
        selected: crate::palw_tb1::common_role::CommonRoleAssignment,
        original: ScheduleOpening,
        proposed: ScheduleOpening,
        proposal: DefaultScheduleProposal,
        intent: Hash64,
        bindings: [crate::palw_tb1::common_keys::CommonDutyKeyBinding; 4],
    }

    fn schedule_fixture() -> ScheduleFixture {
        use crate::palw_tb1::common_role::{CommonRoleAssignment, CommonRoleFreeze, CommonRoleSeat, CommonRoleTerms};
        let seats = std::array::from_fn(|index| CommonRoleSeat {
            operator: h(100 + index as u64),
            bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(200 + index as u64), 0)),
        });
        let opening = ScheduleOpening {
            rounds: [
                RecoveryRound {
                    vss_and_freeze_blue: [4842, 4890, 4914, 4938, 4962, 5002],
                    release_from_daa: 2503,
                    deadline_exclusive_daa: 2524,
                    freeze_policy: h(10),
                },
                RecoveryRound {
                    vss_and_freeze_blue: [4690, 4738, 4762, 4786, 4810, 5050],
                    release_from_daa: 2529,
                    deadline_exclusive_daa: 2553,
                    freeze_policy: crate::palw_tb1::panel_reply_carrier::replay_policy_id(1),
                },
                RecoveryRound {
                    vss_and_freeze_blue: [5054, 5102, 5126, 5150, 5174, 5212],
                    release_from_daa: 2617,
                    deadline_exclusive_daa: 2649,
                    freeze_policy: Hash64::default(),
                },
            ],
            blue_stride: 680,
            daa_stride: 340,
        };
        let parent_terms = CommonRoleTerms {
            next_suite: h(11),
            next_schedule: opening.commitment(),
            service_from_daa: 2310,
            service_until_exclusive: 2650,
            evidence_until_exclusive: 2990,
            exposure_sompi: 1,
            max_candidates: 4,
        };
        let (original, terms) = opening.successor(&parent_terms).unwrap();
        let parent = Handover {
            epoch_number: 4,
            block: h(501),
            parent: h(500),
            source_round: h(400),
            assignment: h(4),
            plan: opening.plan(&parent_terms, &seats).unwrap(),
            seats,
            opening,
        };
        let freeze = CommonRoleFreeze {
            block: h(601),
            parent: h(600),
            round: parent.round(),
            ready_cut: h(602),
            qual_root: h(603),
            qualified_dealer_mask: 15,
            terms,
            candidates: seats.to_vec(),
        };
        let selected = CommonRoleAssignment { block: h(605), parent: h(604), round: parent.round(), freeze: freeze.id(), seats };
        let mut proposed = original.clone();
        proposed.rounds[0].vss_and_freeze_blue = [5440, 5488, 5512, 5536, 5560, 5584];
        proposed.rounds[0].release_from_daa = 2795;
        proposed.rounds[1].vss_and_freeze_blue = [5316, 5364, 5388, 5412, 5436, 5604];
        proposed.rounds[1].release_from_daa = 2810;
        proposed.rounds[2].vss_and_freeze_blue = [5750, 5798, 5822, 5846, 5870, 5908];
        let proposal = DefaultScheduleProposal { source_parent: h(606), rules_version: RULES_VERSION, opening: proposed.clone() };
        let terms =
            split_contract::terms_from_history(&parent, h(40), &freeze, &selected, selected.freeze, Some(&proposal), None).unwrap();
        let intent = split_contract::event_digest(&terms).unwrap();
        let bindings = std::array::from_fn(|index| crate::palw_tb1::common_keys::CommonDutyKeyBinding {
            network: h(1),
            assignment: selected.freeze,
            operator: seats[index].operator,
            bond: seats[index].bond,
            seat: index as u8,
            signing_key: [index as u8 + 1; 2592],
            channels: [h(701 + index as u64), h(711 + index as u64), h(721 + index as u64)],
        });
        let mut route = PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(1), h(2)),
            None,
            Default::default(),
        );
        put(&mut route, handover::CURRENT.to_vec(), &parent.round());
        put(&mut route, row_key(handover::RECORD, parent.round()), &parent);
        put(&mut route, row_key(handover::authorization::AUTHORITY, parent.assignment), &h(40));
        put(&mut route, row_key(COMMON_ROLE_FREEZE, parent.round()), &freeze);
        put(&mut route, row_key(COMMON_ROLE_ASSIGNMENT, parent.round()), &selected);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        // The cold state rebuilds transient cohort-census readiness for these
        // parameters. Begin from that native form rather than genesis's warm
        // cache flags, which are neither rooted nor serialized.
        let state = crate::palw_state_v2::PalwStateCarriageV2::from_state(&state)
            .into_state(&state_params(), Some(state.state_root()))
            .unwrap();
        ScheduleFixture { state, parent, freeze, selected, original, proposed, proposal, intent, bindings }
    }

    fn enrollment_rows(fixture: &ScheduleFixture, count: usize) -> Vec<(Vec<u8>, Vec<u8>)> {
        let assignment = fixture.selected.freeze;
        let mut rows = vec![(schedule_key(assignment), borsh::to_vec(&fixture.proposal).unwrap())];
        for binding in &fixture.bindings[..count] {
            rows.push((key(assignment, binding.seat), borsh::to_vec(&fixture.intent).unwrap()));
            rows.push((common_key_point_row(assignment, binding.seat), borsh::to_vec(&(h(800), 5270u64)).unwrap()));
            rows.push((common_keys_row(assignment, binding.seat), borsh::to_vec(binding).unwrap()));
        }
        rows
    }

    fn enroll(fixture: &mut ScheduleFixture, count: usize) {
        for (key, value) in enrollment_rows(fixture, count) {
            fixture.state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), value);
        }
    }

    fn state_params() -> crate::palw_state_v2::PalwStateParamsV2 {
        let params = crate::config::params::palw_t12_shipped_params();
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = params.palw_consensus_mode else {
            panic!("testnet-12 uses state V2");
        };
        bundle.state.clone()
    }

    fn roundtrip(state: &PalwChainStateV2) -> PalwChainStateV2 {
        use crate::palw_state_v2::PalwStateCarriageV2;
        let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(state)).unwrap();
        let decoded: PalwStateCarriageV2 = borsh::from_slice(&bytes).unwrap();
        let restored = decoded.into_state(&state_params(), Some(state.state_root())).unwrap();
        assert_eq!(restored.state_root(), state.state_root());
        assert_eq!(borsh::to_vec(&PalwStateCarriageV2::from_state(&restored)).unwrap(), bytes);
        assert_eq!(restored, *state);
        restored
    }

    #[test]
    fn restart_certificate_snapshot_and_one_shot_delta_on_either_branch() {
        use crate::palw_native_resource_v1::NativeWireReaderV1;
        use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, apply_delta_v2, revert_delta_v2};
        use handover::{
            authorization as auth, generation,
            restart::ledger::{self, Record, RestartWindows},
        };
        use libcrux_ml_dsa::ml_dsa_87;
        let ScheduleFixture { mut state, parent, mut freeze, mut selected, mut original, mut bindings, .. } = schedule_fixture();
        let windows = RestartWindows { normal_until_offset: 4, from_offset: 6, until_offset: 10 };
        let mut profile = crate::config::params::palw_t12_shipped_params();
        let rules = generation::Rules {
            prior_params: Default::default(),
            prior_schedule: Default::default(),
            genesis: profile.genesis.hash,
            activation_daa: 500,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            receipt_calendar: true,
            restart: Some(windows),
            max_shift: 3,
            blue_after_result: original.rounds.each_ref().map(|r| r.vss_and_freeze_blue.map(|v| v - 5000)),
            daa_after_start: original.rounds.each_ref().map(|r| [r.release_from_daa - 2650, r.deadline_exclusive_daa - 2650]),
        };
        profile.palw_tb1_generation = Some(rules);
        freeze.terms.next_schedule = rules.id();
        selected.freeze = freeze.id();
        original.blue_stride = 0;
        let decision: generation::Decision = borsh::from_slice(
            &borsh::to_vec(&(selected.block, parent.assignment, freeze.terms.next_schedule, 0x80u8, &original)).unwrap(),
        )
        .unwrap();
        let (role_result, plan) = ledger::fixture_plan(&decision, &selected, &freeze.terms);
        let route = state.kernel_route.as_mut().unwrap();
        put(route, row_key(COMMON_ROLE_FREEZE, parent.round()), &freeze);
        put(route, row_key(COMMON_ROLE_ASSIGNMENT, parent.round()), &selected);
        put(route, row_key(generation::ROW, selected.freeze), &decision);
        let keys = [14, 15, 16, 17].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        for (i, b) in bindings.iter_mut().enumerate() {
            b.assignment = selected.freeze;
            b.network = profile.genesis.hash;
            let mut old = b.clone();
            old.assignment = parent.assignment;
            old.signing_key = keys[i].verification_key.as_slice().try_into().unwrap();
            put(route, common_keys_row(old.assignment, old.seat), &old);
            put(route, common_key_point_row(old.assignment, old.seat), &(h(503), 100u64));
            put(route, common_keys_row(b.assignment, b.seat), b);
            put(route, common_key_point_row(b.assignment, b.seat), &(h(921), 123u64));
        }
        let s = auth::Statement {
            genesis: profile.genesis.hash,
            policy: stage_capacity::TESTNET12_INITIAL_POLICY.id(),
            parent_assignment: parent.assignment,
            parent_authority: h(40),
            role_round: parent.round(),
            freeze: selected.freeze,
            role_result,
            generation: parent.epoch_number + 1,
            key_commitments: bindings.each_ref().map(|b| b.successor_key_commitment()),
            plan: plan.commitments().unwrap().0,
            schedule: original.commitment(),
            deadline_exclusive_daa: 2649,
        };
        let mut cert = s.message();
        cert.extend_from_slice(auth::TAG);
        borsh::to_writer(&mut cert, &original).unwrap();
        for i in [0, 2, 3] {
            cert.push(i as u8);
            cert.extend_from_slice(ml_dsa_87::sign(&keys[i].signing_key, &s.message(), auth::DOMAIN, [0; 32]).unwrap().as_slice());
        }
        let public = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        let votes = s.verify_packet(&original, &public, &cert[s.message().len()..]).unwrap();
        let (key, row) = Record::authorize(&profile, &state, &s, h(922), 2648, votes).unwrap().unwrap();
        assert!(Record::authorize(&profile, &state, &s, h(922), 2649, votes).is_err());
        assert!(ledger::admission(&profile, &state, &s, 2656).is_err());
        assert_eq!(key, ledger::consumption_key(&s));
        let route = state.kernel_route.as_mut().unwrap();
        let encoded = borsh::to_vec(&row).unwrap();
        assert_eq!(encoded.len(), ledger::BYTES);
        for n in [0, ledger::BYTES - 1, ledger::BYTES] {
            let mut reader = NativeWireReaderV1::new(&encoded[..n], n as u64);
            assert_eq!(super::super::scan_row(&row_key(ledger::ROW, key), &mut reader).is_ok(), n == ledger::BYTES);
        }
        put(route, row_key(auth::AUTHORITY, s.freeze), &s.id());
        put(route, row_key(auth::SUCCESSOR, s.parent_authority), &[s.freeze, s.id(), row.certified_block]);
        put(route, row_key(COHORT_CERTIFICATE, s.freeze), &cert);
        put(route, row_key(ledger::ROW, key), &row);
        // Before the new service, the previous generation still owes evidence until 2990.
        let prior = stage_capacity::Reservation::make(
            &stage_capacity::TESTNET12_INITIAL_POLICY,
            parent.assignment,
            &parent.plan,
            4590,
            2310,
            2990,
            profile.mergeset_size_limit_history().upper_bound(),
        )
        .unwrap();
        put(route, row_key(stage_capacity::RECORD, parent.assignment), &prior);
        put(route, stage_capacity::ACTIVE.to_vec(), &vec![parent.assignment]);
        let state = roundtrip(&state);
        for (daa, allowed) in
            [(2649, false), (2650, true), (2653, true), (2654, false), (2655, false), (2656, true), (2659, true), (2660, false)]
        {
            assert_eq!(row.allows(&s, daa).unwrap(), allowed);
            assert_eq!(ledger::admission(&profile, &state, &s, daa).unwrap().is_some(), allowed);
        }
        assert!(Record::authorize(&profile, &state, &s, h(923), 2648, votes).is_err());
        let mut incompatible = profile.clone();
        incompatible.palw_tb1_generation = None;
        assert!(ledger::admission(&incompatible, &state, &s, 2656).is_err());
        assert!(Record { service_from: u64::MAX, ..row }.allows(&s, u64::MAX).is_err());
        assert!(Record { voters: 3, ..row }.allows(&s, 2656).is_err());
        for daa in [2649, 2654, 2655, 2660] {
            assert!(row.consume(h(923), daa).is_err());
        }
        for missing in [row_key(ledger::ROW, key), row_key(COHORT_CERTIFICATE, s.freeze), common_keys_row(s.freeze, 1)] {
            let mut altered = state.kernel_route().unwrap().clone();
            altered.aux.remove(&(TABLE, missing));
            assert!(super::super::restart_receipts::validate_snapshot(&altered).is_err());
        }
        // Before either window, this certificate is a pending right. The
        // predecessor and its current allocation must already be recoverable.
        let validate_pending = super::super::restart_receipts::validate_snapshot;
        let pending = state.kernel_route().unwrap();
        validate_pending(pending).unwrap();
        let cert_point = PalwBlockContextV2 { block: row.certified_block, daa_score: row.certified_at, blue_score: 5200, subsidy: 0 };
        let writes = [
            row_key(ledger::ROW, key),
            row_key(COHORT_CERTIFICATE, s.freeze),
            row_key(auth::AUTHORITY, s.freeze),
            row_key(auth::SUCCESSOR, s.parent_authority),
        ].map(|key| PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            new: pending.aux.get(&(TABLE, key.clone())).cloned(),
            old: None,
            key,
        });
        let check = super::super::restart_receipts::check_start;
        check(&state, cert_point, &writes).unwrap();
        assert!(check(&state, PalwBlockContextV2 { block: h(998), ..cert_point }, &writes).is_err());
        assert!(check(&state, PalwBlockContextV2 { daa_score: 2649, ..cert_point }, &writes).is_err());
        for i in 0..writes.len() {
            let mut torn = writes.to_vec();
            torn.remove(i);
            assert!(check(&state, cert_point, &torn).is_err());
            if i != 0 {
                assert!(check(&state, cert_point, &writes[..i]).is_err());
            }
        }
        for missing in [
            row_key(stage_capacity::RECORD, parent.assignment),
            row_key(handover::RECORD, parent.round()),
            stage_capacity::ACTIVE.to_vec(),
            handover::CURRENT.to_vec(),
            common_key_point_row(parent.assignment, 3),
            common_key_point_row(s.freeze, 0),
        ] {
            let mut altered = pending.clone();
            assert!(altered.aux.remove(&(TABLE, missing)).is_some());
            assert!(validate_pending(&altered).is_err());
        }
        let mut stale = pending.clone();
        put(&mut stale, stage_capacity::ACTIVE.to_vec(), &Vec::<Hash64>::new());
        assert!(validate_pending(&stale).is_err());
        let mut swapped = parent.clone();
        swapped.seats.swap(1, 2);
        let mut shifted = parent.clone();
        shifted.epoch_number += 1;
        for old in [swapped, shifted] {
            let mut altered = pending.clone();
            put(&mut altered, row_key(handover::RECORD, parent.round()), &old);
            assert!(validate_pending(&altered).is_err());
        }
        for bad in [
            Record { certified_at: 2649, ..row },
            Record { voters: 7, ..row },
            Record { calendar: h(900), ..row },
            Record { consumed_at: 2656, consumed_block: h(923), ..row },
        ] {
            let mut altered = state.kernel_route().unwrap().clone();
            put(&mut altered, row_key(ledger::ROW, key), &bad);
            assert!(super::super::restart_receipts::validate_snapshot(&altered).is_err());
        }
        let params = state_params();
        let extras = crate::palw_state_v2::PalwTransitionExtrasV1::default();
        for daa in [2650, 2656] {
            let point = PalwBlockContextV2 { block: h(daa), daa_score: daa, blue_score: 5270, subsidy: 0 };
            let used = row.consume(point.block, daa).unwrap();
            let receipt = Handover {
                epoch_number: s.generation,
                block: point.block,
                parent: h(923),
                source_round: s.role_round,
                assignment: s.freeze,
                plan: plan.clone(),
                seats: selected.seats,
                opening: original.clone(),
            };
            let reservation = stage_capacity::Reservation::make(
                &stage_capacity::TESTNET12_INITIAL_POLICY,
                s.freeze,
                &plan,
                point.blue_score,
                daa,
                freeze.terms.evidence_until_exclusive,
                profile.mergeset_size_limit_history().upper_bound(),
            )
            .unwrap();
            let reservation_key = row_key(stage_capacity::RECORD, s.freeze);
            let start_key = row_key(handover::RECORD, receipt.round());
            let validate = super::super::restart_receipts::validate_snapshot;
            let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
            builder.write_kernel_row_encoded_v1(TABLE, &row_key(ledger::ROW, key), Some(&used)).unwrap();
            builder.write_kernel_row_encoded_v1(TABLE, &reservation_key, Some(&reservation)).unwrap();
            assert!(validate(builder.state.kernel_route().unwrap()).is_err());
            let mut active = vec![parent.assignment, s.freeze];
            active.sort_unstable();
            builder.write_kernel_row_encoded_v1(TABLE, stage_capacity::ACTIVE, Some(&active)).unwrap();
            builder.write_kernel_row_encoded_v1(TABLE, &row_key(handover::RECORD, receipt.round()), Some(&receipt)).unwrap();
            builder.write_kernel_row_encoded_v1(TABLE, handover::CURRENT, Some(&receipt.round())).unwrap();
            let delta = PalwStateDeltaV2 { point, entries: builder.entries.clone() };
            let restored = roundtrip(&builder.state);
            let snapshot = restored.kernel_route().unwrap();
            validate(snapshot).unwrap();
            // A sorted index containing the new assignment is not sufficient.
            // Neither a stale undo pointer nor a dropped / invented obligation may survive.
            let mut lost = delta.clone();
            let mut phantom = delta.clone();
            let mut extra = active.clone();
            extra.push(h(998));
            extra.sort_unstable();
            for (bad, ids) in [(&mut lost, vec![s.freeze]), (&mut phantom, extra.clone())] {
                for entry in &mut bad.entries {
                    if let PalwDeltaEntryV2::KernelRouteRow { key, new, .. } = entry {
                        if key == stage_capacity::ACTIVE {
                            *new = Some(borsh::to_vec(&ids).unwrap());
                        }
                    }
                }
            }
            let mut undo = delta.clone();
            for entry in &mut undo.entries {
                if let PalwDeltaEntryV2::KernelRouteRow { key, old, .. } = entry {
                    if key == handover::CURRENT {
                        *old = Some(borsh::to_vec(&h(998)).unwrap());
                    }
                }
            }
            let mut dropped = snapshot.clone();
            put(&mut dropped, stage_capacity::ACTIVE.to_vec(), &vec![s.freeze]);
            // Removing both the index entry and the permanent receipt
            // cannot alias expiry, even after the successor took over.
            let mut erased = dropped.clone();
            assert!(erased.aux.remove(&(TABLE, row_key(stage_capacity::RECORD, parent.assignment))).is_some());
            assert!(validate(&erased).is_err());
            let mut dangling = snapshot.clone();
            put(&mut dangling, stage_capacity::ACTIVE.to_vec(), &extra);
            let accepted = [
                apply_delta_v2(&state, &lost, &params).is_ok(),
                apply_delta_v2(&state, &phantom, &params).is_ok(),
                revert_delta_v2(&restored, &undo, &params).is_ok(),
                validate(&dropped).is_ok(),
                validate(&dangling).is_ok(),
            ];
            assert_eq!(accepted, [false; 5], "lost, phantom, undo pointer, lost snapshot, phantom snapshot");
            // An expired service can leave the index. Its unresolved Court
            // evidence cannot. A later case closure need not edit the index.
            let retired = h(996);
            let past = stage_capacity::Reservation::make(
                &stage_capacity::TESTNET12_INITIAL_POLICY,
                retired,
                &parent.plan,
                4590,
                2310,
                2650,
                profile.mergeset_size_limit_history().upper_bound(),
            )
            .unwrap();
            let mut historical = snapshot.clone();
            put(&mut historical, row_key(stage_capacity::RECORD, retired), &past);
            validate(&historical).unwrap();
            let case = h(997);
            let case_key =
                [crate::palw_state_v2::bmr1::common_tb1::OPEN_CASE, retired.as_byte_slice(), &[0], case.as_byte_slice()].concat();
            put(&mut historical, case_key.clone(), &case);
            assert!(validate(&historical).is_err());
            let mut held_ids = active.clone();
            held_ids.push(retired);
            held_ids.sort_unstable();
            put(&mut historical, stage_capacity::ACTIVE.to_vec(), &held_ids);
            validate(&historical).unwrap();
            historical.aux.remove(&(TABLE, case_key));
            validate(&historical).unwrap();
            let mut missing = snapshot.clone();
            missing.aux.remove(&(TABLE, reservation_key.clone()));
            assert!(validate(&missing).is_err());
            for index in [stage_capacity::ACTIVE, handover::CURRENT] {
                let mut missing = snapshot.clone();
                missing.aux.remove(&(TABLE, index.to_vec()));
                assert!(validate(&missing).is_err());
                let mut orphan = delta.clone();
                orphan.entries.retain(|entry| matches!(entry, PalwDeltaEntryV2::KernelRouteRow { key, .. } if key == index));
                assert_eq!(orphan.entries.len(), 1);
                assert!(apply_delta_v2(&state, &orphan, &params).is_err());
                assert!(revert_delta_v2(&restored, &orphan, &params).is_err());
            }
            let mut stale_head = snapshot.clone();
            put(&mut stale_head, handover::CURRENT.to_vec(), &receipt.source_round);
            assert!(validate(&stale_head).is_err());
            let mut stale_index = snapshot.clone();
            put(&mut stale_index, stage_capacity::ACTIVE.to_vec(), &Vec::<Hash64>::new());
            assert!(validate(&stale_index).is_err());
            // Both starts are legal separately. They cannot be spliced.
            let other_daa = if daa == 2650 { 2656 } else { 2650 };
            let mut changed = snapshot.clone();
            put(&mut changed, row_key(ledger::ROW, key), &row.consume(point.block, other_daa).unwrap());
            assert!(validate(&changed).is_err());
            let mut wrong_blue = reservation.clone();
            wrong_blue.accepted_blue += 1;
            let mut wrong_policy = reservation.clone();
            wrong_policy.policy = h(900);
            for bad in [wrong_blue, wrong_policy] {
                let mut changed = snapshot.clone();
                put(&mut changed, reservation_key.clone(), &bad);
                assert!(validate(&changed).is_err());
            }
            let mut swapped = receipt.clone();
            swapped.seats.swap(0, 1);
            let mut shifted = receipt.clone();
            shifted.plan.rounds[0].release_from_daa += 1;
            for bad in [swapped, shifted] {
                let mut changed = snapshot.clone();
                put(&mut changed, start_key.clone(), &bad);
                assert!(validate(&changed).is_err());
            }
            for index in 0..delta.entries.len() {
                let mut torn = delta.clone();
                torn.entries.remove(index);
                assert!(apply_delta_v2(&state, &torn, &params).is_err(), "forward omission {index}");
                assert!(revert_delta_v2(&restored, &torn, &params).is_err(), "undo omission {index}");
                if index != 0 {
                    assert!(crate::palw_state_v2::apply_delta_prefix_v2(&state, &delta, index, &params).is_err());
                }
            }
            let mut stale = delta.clone();
            stale.point.daa_score = other_daa;
            assert!(apply_delta_v2(&state, &stale, &params).is_err());
            stale.point = PalwBlockContextV2 { blue_score: point.blue_score + 1, ..point };
            assert!(apply_delta_v2(&state, &stale, &params).is_err());
            let held = restored.tb1_restart_record(key).unwrap().unwrap();
            assert!(!held.allows(&s, 2658).unwrap());
            assert!(ledger::admission(&profile, &restored, &s, 2658).unwrap().is_none());
            assert!(held.consume(h(924), 2658).is_err());
            assert!(apply_delta_v2(&restored, &delta, &params).is_err());
            let reverted = revert_delta_v2(&restored, &delta, &params).unwrap();
            assert_eq!(reverted, state);
            assert_eq!(reverted.tb1_restart_record(key).unwrap(), Some(row));
            assert_eq!(apply_delta_v2(&reverted, &delta, &params).unwrap(), restored);
        }
    }

    #[test]
    fn selected_schedule_native_row_scan_consumes_complete_proposal() {
        use crate::palw_native_resource_v1::NativeWireReaderV1;
        let fixture = schedule_fixture();
        let key = schedule_key(fixture.selected.freeze);
        let bytes = borsh::to_vec(&fixture.proposal).unwrap();
        assert_eq!(bytes.len(), crate::palw_tb1::split_contract::default_schedule::PROPOSAL_BYTES);
        let mut reader = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        super::super::scan_row(&key, &mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
        for length in [399, 400, 471] {
            let mut truncated = NativeWireReaderV1::new(&bytes[..length], length as u64);
            assert!(super::super::scan_row(&key, &mut truncated).is_err());
        }
    }

    #[test]
    fn selected_schedule_snapshot_and_recorded_undo_preserve_original_history() {
        use crate::palw_state_v2::{PalwStateDeltaV2, apply_delta_v2, revert_delta_v2};
        let fixture = schedule_fixture();
        let original_root = fixture.state.state_root();
        let original_bytes = borsh::to_vec(fixture.state.kernel_route().unwrap()).unwrap();
        assert!(fixture.state.tb1_successor_schedule(fixture.selected.freeze).unwrap().is_none());
        assert!(
            fixture
                .original
                .selected_plan(&fixture.state, fixture.selected.freeze, &fixture.freeze.terms, &fixture.selected.seats,)
                .unwrap()
                .is_some()
        );
        roundtrip(&fixture.state);

        let params = state_params();
        let extras = crate::palw_state_v2::PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&fixture.state, &params, false, false, false, false, &extras);
        for (key, bytes) in enrollment_rows(&fixture, 4) {
            builder.write_kernel_row(TABLE, key, Some(bytes)).unwrap();
        }
        let delta = PalwStateDeltaV2 {
            point: PalwBlockContextV2 { block: h(800), daa_score: 2635, blue_score: 5270, subsidy: 0 },
            entries: builder.entries.clone(),
        };
        assert_eq!(delta.entries.len(), 13);
        assert_ne!(builder.state.state_root(), original_root);
        let restored = roundtrip(&builder.state);
        assert_eq!(
            borsh::to_vec(&restored.tb1_successor_proposal(fixture.selected.freeze).unwrap().unwrap()).unwrap(),
            borsh::to_vec(&fixture.proposal).unwrap()
        );
        let replayed = apply_delta_v2(&fixture.state, &delta, &params).unwrap();
        assert_eq!(replayed, builder.state);
        let reverted = revert_delta_v2(&restored, &delta, &params).unwrap();
        assert_eq!(reverted.state_root(), original_root);
        assert_eq!(reverted, fixture.state);
        assert_eq!(borsh::to_vec(reverted.kernel_route().unwrap()).unwrap(), original_bytes);
        assert!(reverted.tb1_successor_schedule(fixture.selected.freeze).unwrap().is_none());
        assert!(
            fixture
                .original
                .selected_plan(&reverted, fixture.selected.freeze, &fixture.freeze.terms, &fixture.selected.seats,)
                .unwrap()
                .is_some()
        );
        assert!(apply_delta_v2(&restored, &delta, &params).is_err());
    }

    #[test]
    fn selected_schedule_requires_four_matching_bindings_and_rejects_conflicts_before_write() {
        for count in 1..=4 {
            let mut fixture = schedule_fixture();
            enroll(&mut fixture, count);
            let state = roundtrip(&fixture.state);
            let selected =
                fixture.proposed.selected_plan(&state, fixture.selected.freeze, &fixture.freeze.terms, &fixture.selected.seats);
            if count == 4 {
                assert!(selected.unwrap().is_some());
                assert_eq!(state.tb1_unanimous_event_intent(fixture.selected.freeze).unwrap(), Some(fixture.intent));
            } else {
                assert!(selected.is_err());
                assert!(state.tb1_unanimous_event_intent(fixture.selected.freeze).is_err());
            }
            assert!(!state.tb1_event_service(fixture.selected.freeze).unwrap());
            let before = state.state_root();
            let mut other = fixture.proposal.clone();
            other.opening.rounds[0].vss_and_freeze_blue[0] += 1;
            assert!(state.tb1_check_proposal_enrollment(fixture.selected.freeze, &other, fixture.intent).is_err());
            other = fixture.proposal.clone();
            other.source_parent = h(999);
            assert!(state.tb1_check_proposal_enrollment(fixture.selected.freeze, &other, fixture.intent).is_err());
            other = fixture.proposal.clone();
            other.rules_version += 1;
            assert!(state.tb1_check_proposal_enrollment(fixture.selected.freeze, &other, fixture.intent).is_err());
            assert!(state.tb1_check_proposal_enrollment(fixture.selected.freeze, &fixture.proposal, h(999)).is_err());
            assert_eq!(state.state_root(), before);
            state.tb1_check_proposal_enrollment(fixture.selected.freeze, &fixture.proposal, fixture.intent).unwrap();
        }

        let mut fixture = schedule_fixture();
        enroll(&mut fixture, 4);
        let original_terms = split_contract::terms_from_history(
            &fixture.parent,
            h(40),
            &fixture.freeze,
            &fixture.selected,
            fixture.selected.freeze,
            None,
            None,
        )
        .unwrap();
        let mut mixed = fixture.state.kernel_route().unwrap().clone();
        put(&mut mixed, key(fixture.selected.freeze, 2), &split_contract::event_digest(&original_terms).unwrap());
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&mixed).unwrap()).is_err());
        let mut missing = fixture.state.kernel_route().unwrap().clone();
        missing.aux.remove(&(TABLE, schedule_key(fixture.selected.freeze)));
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&missing).unwrap()).is_err());
        for length in [399, 400, 401, 471, 473] {
            let mut malformed = fixture.state.kernel_route().unwrap().clone();
            malformed.aux.insert((TABLE, schedule_key(fixture.selected.freeze)), vec![0; length]);
            assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&malformed).unwrap()).is_err());
        }
    }

    #[test]
    fn selected_schedule_handover_snapshot_retains_new_plan_and_predecessor_quorum() {
        use crate::palw_tb1::common_role::handover::authorization::{self, Statement};
        use libcrux_ml_dsa::ml_dsa_87;
        let mut fixture = schedule_fixture();
        enroll(&mut fixture, 4);
        let plan = fixture
            .proposed
            .selected_plan(&fixture.state, fixture.selected.freeze, &fixture.freeze.terms, &fixture.selected.seats)
            .unwrap()
            .unwrap();
        let opening = fixture.proposed.clone();
        let handover = Handover {
            epoch_number: 5,
            block: h(901),
            parent: h(900),
            source_round: fixture.parent.round(),
            assignment: fixture.selected.freeze,
            plan,
            seats: fixture.selected.seats,
            opening,
        };
        let policy = &stage_capacity::ORIGINAL_WINDOW_POLICY;
        let mut statement = Statement {
            genesis: h(1),
            policy: policy.id(),
            parent_authority: h(40),
            parent_assignment: fixture.parent.assignment,
            role_round: fixture.parent.round(),
            freeze: fixture.selected.freeze,
            role_result: fixture.selected.marker(),
            generation: 5,
            key_commitments: fixture.bindings.each_ref().map(|binding| binding.successor_key_commitment()),
            plan: split_contract::authorized_event_plan(handover.plan.commitments().unwrap().0, fixture.intent),
            schedule: handover.opening.commitment(),
            deadline_exclusive_daa: 2649,
        };
        let keys = [41, 42, 43, 44].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let public = keys.each_ref().map(|key| key.verification_key.as_slice().try_into().unwrap());
        let votes: [Vec<u8>; 4] = std::array::from_fn(|index| {
            let mut vote = vec![index as u8];
            vote.extend_from_slice(
                ml_dsa_87::sign(&keys[index].signing_key, &statement.message(), authorization::DOMAIN, [0; 32]).unwrap().as_slice(),
            );
            vote
        });
        let certificate = statement
            .packet_from_votes(
                &handover.opening,
                &public,
                [Some(votes[0].as_slice()), None, Some(votes[2].as_slice()), Some(votes[3].as_slice())],
            )
            .unwrap()
            .unwrap();
        assert_eq!(statement.verify_packet(&handover.opening, &public, &certificate).unwrap(), [0, 2, 3]);
        let base = handover.plan.commitments().unwrap().0;
        statement.plan = base;
        assert!(statement.verify_packet(&handover.opening, &public, &certificate).is_err());
        statement.plan = split_contract::authorized_event_plan(base, fixture.intent);

        // Build the exact retained reservation wire, including event lane 6,
        // unchanged ROLE release reservation and the original evidence bound.
        let accepted_blue = 5302u64;
        let accepted_daa = 2651u64;
        let split = SplitWindows::from_rounds(&handover.plan.rounds).unwrap();
        let windows: [[(u64, u64, stage_capacity::Resources); 9]; 3] = std::array::from_fn(|purpose| {
            let round = &handover.plan.rounds[purpose];
            std::array::from_fn(|phase| {
                let (start, end) = match phase {
                    0 => (accepted_blue, round.vss_and_freeze_blue[0] + 1),
                    1..=5 => (round.vss_and_freeze_blue[phase - 1] + 1, round.vss_and_freeze_blue[phase] + 1),
                    6 if purpose < 2 => (accepted_daa, round.deadline_exclusive_daa),
                    6 => {
                        let interval = split.window(RecoveryPurpose::Role, Service::Release).unwrap();
                        (interval.start, interval.end)
                    }
                    7 => (round.release_from_daa, round.deadline_exclusive_daa),
                    8 => (accepted_daa, fixture.freeze.terms.evidence_until_exclusive),
                    _ => unreachable!(),
                };
                (start, end, policy.phases[purpose][phase])
            })
        });
        let reservation: stage_capacity::Reservation =
            borsh::from_slice(&borsh::to_vec(&(fixture.selected.freeze, policy.id(), accepted_blue, accepted_daa, windows)).unwrap())
                .unwrap();
        reservation.check_event_plan(&handover.plan, fixture.freeze.terms.evidence_until_exclusive).unwrap();
        let route = fixture.state.kernel_route.as_mut().unwrap();
        for (index, public_key) in public.iter().enumerate() {
            let mut binding = fixture.bindings[index].clone();
            binding.assignment = fixture.parent.assignment;
            binding.signing_key = *public_key;
            put(route, common_keys_row(fixture.parent.assignment, index as u8), &binding);
        }
        put(route, row_key(handover::RECORD, handover.round()), &handover);
        put(route, row_key(authorization::AUTHORITY, handover.assignment), &statement.id());
        put(route, row_key(authorization::SUCCESSOR, h(40)), &[handover.assignment, statement.id(), h(900)]);
        let retained = [statement.message(), certificate].concat();
        put(route, row_key(COHORT_CERTIFICATE, handover.assignment), &retained);
        put(route, row_key(stage_capacity::RECORD, handover.assignment), &reservation);
        put(route, handover::CURRENT.to_vec(), &handover.round());
        check_activated_authority(route, &reservation, fixture.intent, true).unwrap();
        let restored = roundtrip(&fixture.state);
        assert!(restored.tb1_event_service(handover.assignment).unwrap());
        assert_eq!(restored.tb1_unanimous_event_intent(handover.assignment).unwrap(), Some(fixture.intent));
        assert_eq!(
            restored_terms(restored.kernel_route().unwrap(), handover.assignment).unwrap().amendment,
            Some(fixture.proposed.commitment())
        );

        let mut bad_vote = restored.kernel_route().unwrap().clone();
        let mut corrupted = retained.clone();
        *corrupted.last_mut().unwrap() ^= 1;
        put(&mut bad_vote, row_key(COHORT_CERTIFICATE, handover.assignment), &corrupted);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&bad_vote).unwrap()).is_err());
        let mut bad_opening = restored.kernel_route().unwrap().clone();
        let mut changed_proposal = fixture.proposal.clone();
        changed_proposal.opening = fixture.original;
        put(&mut bad_opening, schedule_key(handover.assignment), &changed_proposal);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&bad_opening).unwrap()).is_err());
        let mut missing_vote = restored.kernel_route().unwrap().clone();
        missing_vote.aux.remove(&(TABLE, key(handover.assignment, 3)));
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&missing_vote).unwrap()).is_err());
    }

    // Retained rows only. Reconstruct the accepted generation-two authority
    // using the normal statement derivation, without creating any signatures.
    fn court_recovered_parent(stage: &crate::palw_gc2::public_court_activation_v1::PublicCourtActivationV1) -> PalwChainStateV2 {
        use crate::palw_state_v2::bmr1::common_tb1::{ASSIGNMENT, CommonServiceDuty};
        use crate::palw_tb1::{
            common_rebootstrap::{CommonRecovery, CommonRecoveryReceipt, KEY_BOUND_DOMAIN, approval_id},
            common_role::handover::authorization::{AUTHORITY, SUCCESSOR, Statement},
        };
        let mut f = schedule_fixture();
        let mut plan = f.parent.plan.clone();
        plan.roster = CommonRecovery::roster(&f.parent.seats);
        let receipt = CommonRecoveryReceipt {
            block: h(402),
            parent: h(401),
            terms: CommonRecovery {
                genesis: stage.genesis,
                ruleset: stage.recovery_ruleset,
                predecessor: h(403),
                generation: 1,
                stable_anchor: h(404),
                valid_from_daa: 1,
                deadline_exclusive_daa: 2,
                plan,
                terms: f.freeze.terms.clone(),
                seats: f.parent.seats,
            },
        };
        let first = receipt.terms.assignment();
        let keys = f.bindings.each_ref().map(|k| k.successor_key_commitment());
        let authority = approval_id(KEY_BOUND_DOMAIN, &borsh::to_vec(&(&receipt.terms, keys)).unwrap());
        let source = common_round_ref(first, RecoveryPurpose::Role);
        f.freeze.round = source;
        f.selected.round = source;
        f.selected.freeze = f.freeze.id();
        let current = f.selected.freeze;
        let handover = Handover {
            epoch_number: 2,
            block: h(910),
            parent: h(909),
            source_round: source,
            assignment: current,
            plan: f.original.plan(&f.freeze.terms, &f.selected.seats).unwrap(),
            seats: f.selected.seats,
            opening: f.original.clone(),
        };
        let route = f.state.kernel_route.as_mut().unwrap();
        route.aux.clear();
        put(route, COMMON_RECOVERY_KEY.to_vec(), &receipt);
        put(route, row_key(INITIAL_SUCCESSOR_KEYS, first), &keys);
        put(route, row_key(AUTHORITY, first), &authority);
        put(route, row_key(COMMON_ROLE_FREEZE, source), &f.freeze);
        put(route, row_key(COMMON_ROLE_ASSIGNMENT, source), &f.selected);
        let policy = &stage_capacity::TESTNET12_INITIAL_POLICY;
        for (id, plan) in [(first, &receipt.terms.plan), (current, &handover.plan)] {
            let duty = CommonServiceDuty {
                seats: f.selected.seats.map(|s| (s.operator, s.bond)),
                service_until_exclusive: plan.rounds[2].deadline_exclusive_daa + 1,
                evidence_until_exclusive: plan.rounds[2].deadline_exclusive_daa + 341,
                exposure_sompi: 1,
            };
            put(route, row_key(ASSIGNMENT, id), &duty);
            for binding in &f.bindings {
                let binding = crate::palw_tb1::common_keys::CommonDutyKeyBinding { assignment: id, ..binding.clone() };
                put(route, common_keys_row(id, binding.seat), &binding);
                put(route, common_key_point_row(id, binding.seat), &(h(802), 800u64));
            }
            let windows: [[(u64, u64, stage_capacity::Resources); 9]; 3] = std::array::from_fn(|purpose| {
                let round = &plan.rounds[purpose];
                std::array::from_fn(|phase| {
                    let (from, until) = match phase {
                        0 => (500, round.vss_and_freeze_blue[0] + 1),
                        1..=5 => (round.vss_and_freeze_blue[phase - 1] + 1, round.vss_and_freeze_blue[phase] + 1),
                        6 | 7 => (round.release_from_daa, round.deadline_exclusive_daa),
                        _ => (500, duty.evidence_until_exclusive),
                    };
                    (from, until, policy.phases[purpose][phase])
                })
            });
            put(route, row_key(stage_capacity::RECORD, id), &(id, policy.id(), 500u64, 500u64, windows));
        }
        let statement = Statement::from_predecessor(
            stage.genesis,
            policy.id(),
            &f.state,
            &handover.opening,
            first,
            1,
            receipt.terms.plan.rounds[2].deadline_exclusive_daa,
        )
        .unwrap();
        let route = f.state.kernel_route.as_mut().unwrap();
        put(route, row_key(AUTHORITY, current), &statement.id());
        put(route, row_key(SUCCESSOR, authority), &[current, statement.id(), h(909)]);
        put(route, handover::CURRENT.to_vec(), &handover.round());
        put(route, row_key(handover::RECORD, handover.round()), &handover);
        let mut freeze = f.freeze;
        freeze.round = handover.round();
        freeze.terms = handover.opening.successor(&freeze.terms).unwrap().1;
        f.selected.round = freeze.round;
        f.selected.freeze = freeze.id();
        put(route, row_key(COMMON_ROLE_FREEZE, freeze.round), &freeze);
        put(route, row_key(COMMON_ROLE_ASSIGNMENT, freeze.round), &f.selected);
        f.state
    }

    #[test]
    fn public_court_predecessor_is_anchored_once_and_replayed_in_both_directions() {
        use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, apply_delta_v2, gc2_protocol_profile, revert_delta_v2};
        let (_, mut stage) = crate::palw_gc2::public_court_activation_v1::fixture();
        let mut parent = court_recovered_parent(&stage);
        let a = stage.adoption_anchor;
        parent.last_point = Some(PalwBlockContextV2 { block: a.block, daa_score: a.daa_score, blue_score: a.blue_score, subsidy: 0 });
        stage.adoption_anchor.palw_state = parent.state_root();
        let point = PalwBlockContextV2 { block: h(951), daa_score: stage.activation_daa, blue_score: a.blue_score + 1, subsidy: 0 };
        let params = state_params();
        let extras = crate::palw_state_v2::PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let mut wrong = stage;
        wrong.adoption_anchor.palw_state = h(952);
        assert!(gc2_protocol_profile::fold_stage(&mut builder, &parent, &point, Some(wrong)).is_err());
        assert!(builder.entries.is_empty());
        gc2_protocol_profile::fold_stage(&mut builder, &parent, &point, Some(stage)).unwrap();
        assert_eq!(builder.entries.len(), 1);
        builder.entries.push(PalwDeltaEntryV2::LastPoint { old: parent.last_point, new: Some(point) });
        let mut delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let child = apply_delta_v2(&parent, &delta, &params).unwrap();
        let restored = roundtrip(&child);
        restored.check_public_court(Some(stage)).unwrap();
        let first = restored.tb1_common_initial_recovery().unwrap().unwrap().terms.assignment();
        let current = restored.tb1_common_handover(restored.tb1_current_common_handover().unwrap().unwrap()).unwrap().unwrap();
        for key in [
            COMMON_RECOVERY_KEY.to_vec(),
            row_key(INITIAL_SUCCESSOR_KEYS, first),
            row_key(handover::authorization::AUTHORITY, first),
            row_key(handover::authorization::AUTHORITY, current.assignment),
            common_keys_row(first, 1),
            common_keys_row(current.assignment, 2),
        ] {
            let mut lost = restored.clone();
            lost.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key.clone()));
            assert!(lost.check_public_court(Some(stage)).is_err());
            let mut lost = parent.clone();
            lost.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key));
            let mut reanchored = stage;
            reanchored.adoption_anchor.palw_state = lost.state_root();
            assert!(reanchored.check_adoption_parent(&lost).is_err());
        }
        for changed in ["genesis", "ruleset", "generation"] {
            let mut lost = restored.clone();
            let mut receipt = lost.tb1_common_initial_recovery().unwrap().unwrap();
            match changed {
                "genesis" => receipt.terms.genesis = h(952),
                "ruleset" => receipt.terms.ruleset = kaspa_hashes::Hash::from_bytes([0xab; 32]),
                "generation" => receipt.terms.generation += 1,
                _ => unreachable!(),
            }
            put(lost.kernel_route.as_mut().unwrap(), COMMON_RECOVERY_KEY.to_vec(), &receipt);
            assert!(lost.check_public_court(Some(stage)).is_err());
        }
        assert!(restored.check_public_court(None).is_err());
        assert!(restored.check_public_court(Some(wrong)).is_err());
        assert!(restored.gc2_protocol_manifest().unwrap().is_none());
        assert_eq!(revert_delta_v2(&restored, &delta, &params).unwrap(), parent);
        delta.entries.insert(0, delta.entries[0].clone());
        assert!(apply_delta_v2(&parent, &delta, &params).is_err());
        assert!(revert_delta_v2(&child, &delta, &params).is_err());
    }

    #[test]
    fn public_v2_adoption_checks_the_exact_parent_and_reopens_the_same_row() {
        use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, apply_delta_v2, gc2_protocol_profile, revert_delta_v2};
        let mut fixture = schedule_fixture();
        let (prior, mut activation) = crate::palw_gc2::public_activation::fixture_v2();
        let bootstrap = activation.manifest.bootstrap;
        fixture.state.last_point = Some(PalwBlockContextV2 {
            block: bootstrap.block,
            daa_score: bootstrap.daa_score,
            blue_score: bootstrap.blue_score,
            subsidy: 0,
        });
        activation.rules.predecessor_generation = fixture.parent.epoch_number;
        activation.rules.predecessor_assignment = fixture.parent.assignment;
        activation.rules.first_assignment = fixture.selected.freeze;
        activation.adoption_v2.as_mut().unwrap().adoption_parent.palw_state = fixture.state.state_root();
        let profile = activation.adopt(&prior).unwrap();
        let point = PalwBlockContextV2 {
            block: h(950),
            daa_score: activation.manifest.activation_daa,
            blue_score: bootstrap.blue_score + 1,
            subsidy: 0,
        };
        let params = state_params();
        let extras = crate::palw_state_v2::PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&fixture.state, &params, false, false, false, false, &extras);
        let mut wrong = activation;
        wrong.adoption_v2.as_mut().unwrap().adoption_parent.palw_state = h(986);
        assert!(
            gc2_protocol_profile::fold_capacity(&mut builder, &fixture.state, &point, Some(wrong.adopt(&prior).unwrap())).is_err()
        );
        assert!(builder.entries.is_empty());
        gc2_protocol_profile::fold_capacity(&mut builder, &fixture.state, &point, Some(profile)).unwrap();
        gc2_protocol_profile::fold(&mut builder, &point, profile).unwrap();
        builder.entries.push(PalwDeltaEntryV2::LastPoint { old: fixture.state.last_point, new: Some(point) });
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let child = apply_delta_v2(&fixture.state, &delta, &params).unwrap();
        let restored = roundtrip(&child);
        assert_eq!(restored.gc2_public_activation().unwrap(), Some(activation));
        restored.check_gc2_protocol_profile(Some(profile)).unwrap();
        let reverted = revert_delta_v2(&child, &delta, &params).unwrap();
        assert_eq!(reverted.state_root(), fixture.state.state_root());
        assert_eq!(apply_delta_v2(&reverted, &delta, &params).unwrap().state_root(), child.state_root());
    }

    #[test]
    fn public_key06_restore_binds_first_generation_and_authenticated_rules() {
        use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, apply_delta_v2, gc2_protocol_profile};
        let mut fixture = schedule_fixture();
        let isolated_intent = fixture.intent;
        // Public adoption chooses its actual first selected cohort. It need not
        // be isolated generation five; an earlier historical cohort is retained.
        fixture.parent.epoch_number = 2;
        put(fixture.state.kernel_route.as_mut().unwrap(), row_key(handover::RECORD, fixture.parent.round()), &fixture.parent);
        let (prior, mut activation) = crate::palw_gc2::public_activation::fixture();
        activation.rules.predecessor_generation = fixture.parent.epoch_number;
        activation.rules.predecessor_assignment = fixture.parent.assignment;
        activation.rules.first_assignment = fixture.selected.freeze;
        let profile = activation.adopt(&prior).unwrap();
        let bootstrap = activation.manifest.bootstrap;
        fixture.state.last_point = Some(PalwBlockContextV2 {
            block: bootstrap.block,
            daa_score: bootstrap.daa_score,
            blue_score: bootstrap.blue_score,
            subsidy: 0,
        });
        assert!(fixture.state.tb1_successor_is_unsigned(fixture.selected.freeze).unwrap());
        activation.check_bootstrap_state(&fixture.state).unwrap();

        let point = PalwBlockContextV2 {
            block: h(950),
            daa_score: activation.manifest.activation_daa,
            blue_score: bootstrap.blue_score + 1,
            subsidy: 0,
        };
        let params = state_params();
        let extras = crate::palw_state_v2::PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&fixture.state, &params, false, false, false, false, &extras);
        gc2_protocol_profile::fold(&mut builder, &point, profile).unwrap();
        builder.entries.push(PalwDeltaEntryV2::LastPoint { old: fixture.state.last_point, new: Some(point) });
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        fixture.state = apply_delta_v2(&fixture.state, &delta, &params).unwrap();
        fixture.state.check_gc2_protocol_profile(Some(profile)).unwrap();
        let terms = split_contract::terms_from_history(
            &fixture.parent,
            h(40),
            &fixture.freeze,
            &fixture.selected,
            fixture.selected.freeze,
            Some(&fixture.proposal),
            Some(activation),
        )
        .unwrap();
        fixture.intent = split_contract::event_digest(&terms).unwrap();
        assert_ne!(fixture.intent, isolated_intent);
        enroll(&mut fixture, 4);
        assert!(!fixture.state.tb1_successor_is_unsigned(fixture.selected.freeze).unwrap());
        let restored = roundtrip(&fixture.state);
        assert_eq!(restored.tb1_unanimous_event_intent(fixture.selected.freeze).unwrap(), Some(fixture.intent));
        assert!(
            fixture
                .proposed
                .selected_plan(&restored, fixture.selected.freeze, &fixture.freeze.terms, &fixture.selected.seats,)
                .unwrap()
                .is_some()
        );

        let route = restored.kernel_route().unwrap();
        let mut missing = route.clone();
        missing.aux.remove(&(TABLE, gc2_protocol_profile::PUBLIC_ACTIVATION_KEY.to_vec()));
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&missing).unwrap()).is_err());
        let mut wrong_first = route.clone();
        let mut changed = activation;
        changed.rules.first_assignment = h(999);
        put(&mut wrong_first, gc2_protocol_profile::PUBLIC_ACTIVATION_KEY.to_vec(), &changed);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&wrong_first).unwrap()).is_err());
        let mut old_consent = route.clone();
        put(&mut old_consent, key(fixture.selected.freeze, 0), &isolated_intent);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&old_consent).unwrap()).is_err());
        let mut missing_parent = route.clone();
        changed = activation;
        changed.rules.predecessor_generation = 1;
        put(&mut missing_parent, gc2_protocol_profile::PUBLIC_ACTIVATION_KEY.to_vec(), &changed);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&missing_parent).unwrap()).is_err());
    }

    #[test]
    fn capacity_native_activation_requires_exact_unsigned_parent_and_reverts() {
        use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, apply_delta_v2, gc2_protocol_profile, revert_delta_v2};
        let mut fixture = schedule_fixture();
        let (base, mut capacity) = crate::palw_gc2::capacity_v1::fixture();
        capacity.rules.first_assignment = fixture.selected.freeze;
        capacity.rules.predecessor_assignment = fixture.parent.assignment;
        capacity.rules.predecessor_generation = fixture.parent.epoch_number;
        let row = gc2_protocol_profile::ProtocolProfileRow { version: 1, manifest: *base.manifest() };
        put(fixture.state.kernel_route.as_mut().unwrap(), gc2_protocol_profile::PROFILE_KEY.to_vec(), &row);
        fixture.state.last_point = Some(PalwBlockContextV2 {
            block: capacity.adoption_anchor.block,
            daa_score: capacity.adoption_anchor.daa_score,
            blue_score: capacity.adoption_anchor.blue_score,
            subsidy: 0,
        });
        capacity.adoption_anchor.palw_state = fixture.state.state_root();
        let profile = base.with_capacity(capacity).unwrap();
        capacity.check_adoption_parent(&fixture.state).unwrap();
        let before = borsh::to_vec(fixture.state.kernel_route().unwrap()).unwrap();
        fixture.state.check_gc2_protocol_profile(Some(profile)).unwrap();
        let params = state_params();
        let extras = crate::palw_state_v2::PalwTransitionExtrasV1::default();
        let point = PalwBlockContextV2 {
            block: h(950),
            daa_score: capacity.activation_daa,
            blue_score: capacity.adoption_anchor.blue_score + 1,
            subsidy: 0,
        };
        let mut builder = TransitionBuilder::new(&fixture.state, &params, false, false, false, false, &extras);
        gc2_protocol_profile::fold_capacity(
            &mut builder,
            &fixture.state,
            &PalwBlockContextV2 { daa_score: capacity.activation_daa - 1, ..point },
            Some(profile),
        )
        .unwrap();
        assert!(builder.entries.is_empty());
        assert_eq!(borsh::to_vec(builder.state.kernel_route().unwrap()).unwrap(), before);
        gc2_protocol_profile::fold_capacity(&mut builder, &fixture.state, &point, Some(profile)).unwrap();
        gc2_protocol_profile::fold_capacity(&mut builder, &fixture.state, &point, Some(profile)).unwrap();
        gc2_protocol_profile::fold(&mut builder, &point, profile).unwrap();
        assert_eq!(builder.entries.len(), 1);
        builder.entries.push(PalwDeltaEntryV2::LastPoint { old: fixture.state.last_point, new: Some(point) });
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let child = apply_delta_v2(&fixture.state, &delta, &params).unwrap();
        child.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(child.gc2_capacity().unwrap(), Some(capacity));
        let restored = roundtrip(&child);
        restored.check_gc2_protocol_profile(Some(profile)).unwrap();
        let reverted = revert_delta_v2(&restored, &delta, &params).unwrap();
        reverted.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(reverted, fixture.state);
        assert_eq!(borsh::to_vec(reverted.kernel_route().unwrap()).unwrap(), before);
        assert_eq!(apply_delta_v2(&reverted, &delta, &params).unwrap().state_root(), child.state_root());

        for change in 0..3 {
            let mut parent = fixture.state.clone();
            let at = parent.last_point.as_mut().unwrap();
            match change {
                0 => at.block = h(999),
                1 => at.daa_score += 1,
                _ => at.blue_score += 1,
            }
            let mut builder = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
            assert!(gc2_protocol_profile::fold_capacity(&mut builder, &parent, &point, Some(profile)).is_err());
            assert!(builder.entries.is_empty());
        }
        // Even a newly pinned root cannot move a successor whose first KEY
        // has already been accepted into another capacity/expiry agreement.
        put(fixture.state.kernel_route.as_mut().unwrap(), common_keys_row(fixture.selected.freeze, 0), &fixture.bindings[0]);
        capacity.adoption_anchor.palw_state = fixture.state.state_root();
        assert!(capacity.check_adoption_parent(&fixture.state).is_err());
        let signed_profile = base.with_capacity(capacity).unwrap();
        let mut builder = TransitionBuilder::new(&fixture.state, &params, false, false, false, false, &extras);
        assert!(gc2_protocol_profile::fold_capacity(&mut builder, &fixture.state, &point, Some(signed_profile)).is_err());
        assert!(builder.entries.is_empty());
    }

    fn capacity_review_fixture() -> (ScheduleFixture, crate::palw_gc2::capacity_v1::IsolatedCapacityV1) {
        use crate::palw_state_v2::gc2_protocol_profile;
        let mut fixture = schedule_fixture();
        let (base, mut capacity) = crate::palw_gc2::capacity_v1::fixture();
        capacity.rules.first_assignment = fixture.selected.freeze;
        capacity.rules.predecessor_assignment = fixture.parent.assignment;
        capacity.rules.predecessor_generation = fixture.parent.epoch_number;
        let row = gc2_protocol_profile::ProtocolProfileRow { version: 1, manifest: *base.manifest() };
        put(fixture.state.kernel_route.as_mut().unwrap(), gc2_protocol_profile::PROFILE_KEY.to_vec(), &row);
        fixture.state.last_point = Some(PalwBlockContextV2 {
            block: capacity.adoption_anchor.block,
            daa_score: capacity.adoption_anchor.daa_score,
            blue_score: capacity.adoption_anchor.blue_score,
            subsidy: 0,
        });
        capacity.adoption_anchor.palw_state = fixture.state.state_root();
        (fixture, capacity)
    }

    #[test]
    fn capacity_review_reports_actual_native_source_without_mutation() {
        use crate::palw_gc2::capacity_v1::review_adoption_parent_v1 as review;
        let (fixture, capacity) = capacity_review_fixture();
        let root = fixture.state.state_root();
        let before = fixture.state.clone();
        let context = review(&fixture.state, capacity.adoption_anchor.block, capacity.activation_daa, None).unwrap();
        assert_eq!(context["adoptionAnchor"]["block"], serde_json::json!(capacity.adoption_anchor.block));
        assert_eq!(context["adoptionAnchor"]["palwState"], serde_json::json!(root));
        assert_eq!(context["firstAssignment"], serde_json::json!(fixture.selected.freeze));
        assert_eq!(context["successorUnsigned"], true);
        assert_eq!(context["nativeAdoptionParentChecked"], false);
        let checked = review(&fixture.state, capacity.adoption_anchor.block, capacity.activation_daa, Some(&capacity)).unwrap();
        assert_eq!(checked["nativeAdoptionParentChecked"], true);
        assert_eq!(checked["checkedCapacityId"], serde_json::json!(capacity.id().unwrap()));
        assert_eq!(checked["permissionToActivate"], false);
        assert_eq!(fixture.state, before);
        assert_eq!(fixture.state.state_root(), root);
    }

    #[test]
    fn capacity_review_refuses_header_parent_state_relabelled_as_current_tip() {
        use crate::palw_gc2::capacity_v1::review_adoption_parent_v1 as review;
        let (fixture, capacity) = capacity_review_fixture();
        // The exact state exported under an older child's header stays older,
        // even when its aux rows happen to equal the current tip's aux rows.
        let actual_tip = h(999);
        assert!(review(&fixture.state, actual_tip, capacity.activation_daa, None).is_err());
        assert!(review(&fixture.state, actual_tip, capacity.activation_daa, Some(&capacity)).is_err());
        let mut current = fixture.state.clone();
        current.last_point.as_mut().unwrap().block = actual_tip;
        let context = review(&current, actual_tip, capacity.activation_daa, None).unwrap();
        assert_eq!(context["adoptionAnchor"]["block"], serde_json::json!(actual_tip));
        assert_ne!(context["adoptionAnchor"]["palwState"], serde_json::json!(capacity.adoption_anchor.palw_state));
        assert!(review(&current, actual_tip, capacity.activation_daa, Some(&capacity)).is_err());
    }

    #[test]
    fn capacity_review_keeps_every_unsigned_component_as_a_native_barrier() {
        use crate::palw_gc2::capacity_v1::review_adoption_parent_v1 as review;
        for component in 0..7 {
            let (mut fixture, mut capacity) = capacity_review_fixture();
            let assignment = fixture.selected.freeze;
            let route = fixture.state.kernel_route.as_mut().unwrap();
            match component {
                0 => put(route, key(assignment, 0), &fixture.intent),
                1 => put(route, schedule_key(assignment), &fixture.proposal),
                2 => put(route, row_key(crate::palw_tb1::common_role::handover::authorization::AUTHORITY, assignment), &h(900)),
                3 => put(route, row_key(COHORT_CERTIFICATE, assignment), &vec![1u8]),
                4 => {
                    // A retained booking, even before any owner key, is a
                    // barrier. The unsigned classifier does not grant it service.
                    let windows = [[(0u64, 1u64, stage_capacity::Resources([0; 6])); 9]; 3];
                    let reservation: stage_capacity::Reservation =
                        borsh::from_slice(&borsh::to_vec(&(assignment, h(901), 0u64, 0u64, windows)).unwrap()).unwrap();
                    put(route, row_key(stage_capacity::RECORD, assignment), &reservation);
                }
                5 => put(route, common_keys_row(assignment, 0), &fixture.bindings[0]),
                _ => put(route, common_key_point_row(assignment, 0), &(h(902), 100u64)),
            }
            capacity.adoption_anchor.palw_state = fixture.state.state_root();
            let context = review(&fixture.state, capacity.adoption_anchor.block, capacity.activation_daa, None).unwrap();
            assert_eq!(context["successorUnsigned"], false, "component {component}");
            assert!(
                review(&fixture.state, capacity.adoption_anchor.block, capacity.activation_daa, Some(&capacity)).is_err(),
                "component {component}"
            );
        }
    }

    #[test]
    fn capacity_review_requires_the_actual_next_clock_and_original_window() {
        use crate::palw_gc2::capacity_v1::review_adoption_parent_v1 as review;
        let (fixture, mut capacity) = capacity_review_fixture();
        let parent = capacity.adoption_anchor.block;
        let at = capacity.adoption_anchor.daa_score;
        for next in [at - 1, at, at + capacity.width + 1] {
            let context = review(&fixture.state, parent, next, None).unwrap();
            assert_eq!(context["activationWithinNativeWindow"], false);
            assert!(review(&fixture.state, parent, next, Some(&capacity)).is_err());
        }
        // A descriptor pinned to a guessed later DAA does not authorize the
        // actual next candidate, even when both lie inside the width bound.
        assert!(review(&fixture.state, parent, capacity.activation_daa + 1, Some(&capacity)).is_err());
        capacity.activation_daa += 1;
        capacity.rules.court.from_daa = capacity.activation_daa;
        assert!(review(&fixture.state, parent, capacity.activation_daa, Some(&capacity)).is_ok());
    }

    #[test]
    fn capacity_review_rejects_a_selection_detached_from_the_native_freeze() {
        use crate::palw_gc2::capacity_v1::review_adoption_parent_v1 as review;
        let (mut fixture, mut capacity) = capacity_review_fixture();
        fixture.selected.freeze = h(998);
        put(fixture.state.kernel_route.as_mut().unwrap(), row_key(COMMON_ROLE_ASSIGNMENT, fixture.parent.round()), &fixture.selected);
        capacity.rules.first_assignment = fixture.selected.freeze;
        capacity.adoption_anchor.palw_state = fixture.state.state_root();
        assert!(review(&fixture.state, capacity.adoption_anchor.block, capacity.activation_daa, None).is_err());
        assert!(review(&fixture.state, capacity.adoption_anchor.block, capacity.activation_daa, Some(&capacity)).is_err());
    }
}
