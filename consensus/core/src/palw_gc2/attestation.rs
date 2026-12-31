//! Positive replay attestations for the shared GC2 Panel.
//!
//! The caller supplies the selection and reservations reconstructed from the
//! authenticated ledger and independent TB1 draw. Votes cannot choose that
//! context, add a duty, select an inclusion block, or reserve resources.
use std::collections::{BTreeMap, BTreeSet};

use borsh::{BorshDeserialize, BorshSerialize};
mod panel_evidence;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
pub use panel_evidence::{PanelVoteV2, VerifiedPanelEvidenceV2, VoteContextV2};

pub use super::draw::AuthenticatedDraw;
use super::{CanonicalComputation, CertificationSubject, Gc2IdentityError, WorkContext, commitment};
use crate::{
    Hash64,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_tb1::{exec_registration::exec_target_threshold, panel_reply_carrier::actor_id},
};

pub const GATE_C_REPLAY_SIGNATURE_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/gate-c-replay/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttestationError {
    InvalidThreshold,
    InvalidFrozenSelection,
    InvalidRegistration,
    InvalidAssignment,
    IneligibleTicket,
    SubjectMismatch,
    ExcludedParticipant,
    DuplicateReservation,
    DuplicateVote,
    UnknownVoter,
    InvalidSignature,
    OutsideReplayWindow,
    InsufficientApprovals,
    Identity(Gc2IdentityError),
}

impl From<Gc2IdentityError> for AttestationError {
    fn from(value: Gc2IdentityError) -> Self {
        Self::Identity(value)
    }
}

/// GC2 starts with 3f+1 positions and requires 2f+1 positive approvals.
/// The protocol profile supplies the limit on assignable positions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Threshold {
    seats: u16,
    approvals: u16,
}

impl Threshold {
    pub fn new(faults: u16, max_seats: u16) -> Result<Self, AttestationError> {
        let seats = faults.checked_mul(3).and_then(|count| count.checked_add(1)).ok_or(AttestationError::InvalidThreshold)?;
        if seats > max_seats {
            return Err(AttestationError::InvalidThreshold);
        }
        Ok(Self { seats, approvals: seats - faults })
    }

    pub fn seats(self) -> u16 {
        self.seats
    }

    pub fn approvals(self) -> u16 {
        self.approvals
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
#[repr(u8)]
#[borsh(use_discriminant = true)]
pub enum ReplayDuty {
    G14 = 0,
    GateC = 1,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Participant {
    pub actor: Hash64,
    pub operator: Hash64,
}

impl Participant {
    pub(super) fn overlaps(self, other: Self) -> bool {
        self.actor == other.actor || self.operator == other.operator
    }
}

/// A common registration always supplies both role commitments. A worker can
/// be assigned either role with this credential and a distinct reservation.
#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize)]
pub struct PanelRegistration {
    pub panel_id: Hash64,
    pub operator: Hash64,
    pub signing_key: [u8; MLDSA87_PUBKEY_LEN],
    pub role_generation: u64,
    pub bond_source: Hash64,
    pub activation_epoch: u64,
    pub expiry_epoch: u64,
    pub canonical_profiles: Hash64,
    pub g14_service_schedule: Hash64,
    pub gate_c_service_schedule: Hash64,
    pub shared_resource_envelope: Hash64,
    pub retention_contract: Hash64,
}

impl PanelRegistration {
    pub fn eligible_at(&self, epoch: u64) -> bool {
        self.activation_epoch <= epoch
            && epoch < self.expiry_epoch
            && self.signing_key != [0; MLDSA87_PUBKEY_LEN]
            && [
                self.panel_id,
                self.operator,
                self.bond_source,
                self.canonical_profiles,
                self.g14_service_schedule,
                self.gate_c_service_schedule,
                self.shared_resource_envelope,
                self.retention_contract,
            ]
            .into_iter()
            .all(|id| id != Hash64::default())
    }

    pub fn participant(&self) -> Participant {
        Participant { actor: actor_id(&MLDSA87VerificationKey::new(self.signing_key)), operator: self.operator }
    }
}

/// Frozen in ledger order before the independent Gate C share release.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct FrozenSelection {
    pub subject_id: Hash64,
    pub execution_context_id: Hash64,
    pub assignment_id: Hash64,
    pub g14_approval: Hash64,
    pub miner: Participant,
    pub g14_attestor: Participant,
    pub population_root: Hash64,
    pub selection_epoch: u64,
    pub selection_rule: Hash64,
    pub resources_and_cost: Hash64,
    pub deadline_contract: Hash64,
    pub material_manifest_root: Hash64,
    pub replay_from_daa: u64,
    pub replay_until_daa_exclusive: u64,
    pub threshold: Threshold,
}

impl FrozenSelection {
    pub fn selection_id(&self) -> Result<Hash64, AttestationError> {
        Ok(commitment(b"MISAKA/PALW/GC2/frozen-selection/v1", self)?)
    }
}

/// Position is the index into the authenticated draw result. Distinct
/// positions assigned to one Panel retain separate reservations.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Reservation {
    pub resource_slot: Hash64,
    pub liability_lot: Hash64,
}

impl Reservation {
    /// Role-separated ID for the same common Panel credential. Both roles use
    /// the original replay subject, including its four roots and counts.
    pub fn duty_id(
        &self,
        duty: ReplayDuty,
        subject: &CertificationSubject,
        assignment_id: Hash64,
        panel: &PanelRegistration,
        deadline_contract: Hash64,
    ) -> Result<Hash64, AttestationError> {
        Ok(commitment(
            b"MISAKA/PALW/GC2/panel-duty/v1",
            &(duty, subject.subject_id()?, assignment_id, panel.panel_id, panel.role_generation, self, deadline_contract),
        )?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AssignedPosition<'a> {
    pub panel: &'a PanelRegistration,
    pub reservation: Reservation,
}

struct AssignedPanel<'a> {
    panel: &'a PanelRegistration,
    positions: Vec<PositionCommitment>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(crate) struct PositionCommitment {
    pub(crate) index: u16,
    pub(crate) duty_id: Hash64,
    pub(crate) reservation: Reservation,
}

/// The vote can only select the registered panel whose entire assignment it
/// signs. Positions and signing keys are derived from the authenticated draw.
pub struct PositiveVote<'a> {
    pub panel_id: Hash64,
    pub signature: &'a MLDSA87Signature,
}

/// One assigned signer covering all its booked positions. This holds only the
/// native digest/key projection of a checked draw, not evidence of replay.
pub struct GateCVoteRequest<'a> {
    pub panel: &'a PanelRegistration,
    pub message: Hash64,
    pub positions: u16,
}
impl GateCVoteRequest<'_> {
    pub fn verify_signature(&self, signature: &MLDSA87Signature) -> Result<(), AttestationError> {
        let key = MLDSA87VerificationKey::new(self.panel.signing_key);
        ml_dsa_87::portable::verify(&key, self.message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, signature)
            .map_err(|_| AttestationError::InvalidSignature)
    }
}
pub struct GateCAssignment<'a> {
    work: &'a WorkContext,
    subject: &'a CertificationSubject,
    selection: &'a FrozenSelection,
    selection_id: Hash64,
    seed_certificate: Hash64,
    draw_result: Hash64,
    panels: BTreeMap<Hash64, AssignedPanel<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedCertificate {
    certificate_id: Hash64,
    approved_positions: u16,
    execution_context_id: Hash64,
    subject_id: Hash64,
    selection_id: Hash64,
}

impl VerifiedCertificate {
    pub fn certificate_id(&self) -> Hash64 {
        self.certificate_id
    }

    pub(crate) fn selection_id(&self) -> Hash64 {
        self.selection_id
    }

    pub fn approved_positions(&self) -> u16 {
        self.approved_positions
    }

    pub(crate) fn binds_original(&self, work: &WorkContext, subject: &CertificationSubject) -> Result<bool, Gc2IdentityError> {
        Ok(self.execution_context_id == work.execution_context_id()? && self.subject_id == subject.subject_id()?)
    }
}

/// A branch transition's admission result. The branch and clock bind the
/// handoff, while the portable certificate remains carrier independent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedSelectedReceipt {
    parent: Hash64,
    daa: u64,
    original: Hash64,
    g14_approval: Hash64,
    certificate: VerifiedCertificate,
}

crate::palw_native_resource_v1::native_struct!(VerifiedCertificate; certificate_id, approved_positions, execution_context_id, subject_id, selection_id);
crate::palw_native_resource_v1::native_struct!(VerifiedSelectedReceipt; parent, daa, original, g14_approval, certificate);

impl VerifiedSelectedReceipt {
    pub(crate) fn transition(&self) -> (Hash64, u64) {
        (self.parent, self.daa)
    }

    pub(crate) fn original(&self) -> Hash64 {
        self.original
    }

    pub(crate) fn g14_approval(&self) -> Hash64 {
        self.g14_approval
    }

    pub(crate) fn certificate(&self) -> &VerifiedCertificate {
        &self.certificate
    }
}

impl<'a> GateCAssignment<'a> {
    /// Bind an externally carried certificate to the independently adopted
    /// protocol and to the same authenticated history used for the draw.
    pub(crate) fn check_certificate_scope(
        &self,
        profile: super::profile::Gc2Profile,
        original: Hash64,
        frozen_selection: Hash64,
        seed_certificate: Hash64,
    ) -> Result<(), AttestationError> {
        let terms = profile.manifest();
        if self.work.protocol_profile != profile.id()
            || self.work.network_id != terms.network
            || self.work.genesis_hash != terms.genesis
            || self.subject.original_id != original
            || self.selection_id != frozen_selection
            || self.seed_certificate != seed_certificate
            || self.selection.threshold != profile.threshold()
            || !profile.active_at(self.selection.replay_from_daa)
            || self
                .selection
                .replay_until_daa_exclusive
                .checked_sub(self.selection.replay_from_daa)
                .is_none_or(|window| window == 0 || window > terms.certification.max_replay_window_daa)
            || self.panels.values().any(|panel| panel.positions.len() > usize::from(terms.certification.max_reservations_per_panel))
        {
            return Err(AttestationError::InvalidAssignment);
        }
        Ok(())
    }
    /// Called after the normal branch reader resolves the frozen population,
    /// release and fund/retention reservations for this branch.
    pub fn verify_selected_receipt(
        &self,
        selected_parent: Hash64,
        effect_daa: u64,
        votes: &[PositiveVote<'_>],
    ) -> Result<VerifiedSelectedReceipt, AttestationError> {
        Ok(VerifiedSelectedReceipt {
            parent: selected_parent,
            daa: effect_daa,
            original: self.subject.original_id,
            g14_approval: self.selection.g14_approval,
            certificate: self.verify_positive_votes(effect_daa, votes)?,
        })
    }

    /// Bind the derived draw to the verified Original and its EXEC opening.
    /// The native ledger supplies the canonical numerical commitments.
    pub fn new(
        work: &'a WorkContext,
        subject: &'a CertificationSubject,
        authenticated_exec: Hash64,
        computation: &CanonicalComputation,
        selection: &'a FrozenSelection,
        draw: &AuthenticatedDraw<'a>,
    ) -> Result<Self, AttestationError> {
        Self::from_positions(
            work,
            subject,
            authenticated_exec,
            computation,
            selection,
            draw.frozen_selection(),
            draw.seed_certificate(),
            draw.positions(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn from_positions(
        work: &'a WorkContext,
        subject: &'a CertificationSubject,
        authenticated_exec: Hash64,
        computation: &CanonicalComputation,
        selection: &'a FrozenSelection,
        frozen_selection: Hash64,
        seed_certificate: Hash64,
        positions: &[AssignedPosition<'a>],
    ) -> Result<Self, AttestationError> {
        let selection_id = selection.selection_id()?;
        if subject.attempt != work.attempt_context_key(authenticated_exec)? || subject.work_key != computation.work_key()? {
            return Err(AttestationError::SubjectMismatch);
        }
        if !exec_target_threshold(&work.ticket_target).is_some_and(|target| target.admits_ticket_be(&subject.ticket)) {
            return Err(AttestationError::IneligibleTicket);
        }
        if selection.subject_id != subject.subject_id()?
            || selection.execution_context_id != work.execution_context_id()?
            || frozen_selection != selection_id
            || selection.replay_from_daa >= selection.replay_until_daa_exclusive
            || [
                selection.assignment_id,
                selection.g14_approval,
                selection.population_root,
                selection.selection_rule,
                selection.resources_and_cost,
                selection.deadline_contract,
                selection.miner.actor,
                selection.miner.operator,
                selection.g14_attestor.actor,
                selection.g14_attestor.operator,
                seed_certificate,
                selection.material_manifest_root,
            ]
            .into_iter()
            .any(|id| id == Hash64::default())
        {
            return Err(AttestationError::InvalidFrozenSelection);
        }
        if positions.len() != usize::from(selection.threshold.seats()) {
            return Err(AttestationError::InvalidAssignment);
        }

        let mut panels = BTreeMap::<Hash64, AssignedPanel<'a>>::new();
        let mut actors = BTreeMap::new();
        let mut resource_slots = BTreeSet::new();
        let mut liability_lots = BTreeSet::new();
        let mut ordered_duties = Vec::with_capacity(positions.len());
        for (index, position) in positions.iter().enumerate() {
            let panel = position.panel;
            if !panel.eligible_at(selection.selection_epoch) {
                return Err(AttestationError::InvalidRegistration);
            }
            let participant = panel.participant();
            if participant.overlaps(selection.miner) || participant.overlaps(selection.g14_attestor) {
                return Err(AttestationError::ExcludedParticipant);
            }
            if actors.insert(participant.actor, panel.panel_id).is_some_and(|previous| previous != panel.panel_id) {
                return Err(AttestationError::InvalidAssignment);
            }
            let reservation = position.reservation;
            if reservation.resource_slot == Hash64::default() || reservation.liability_lot == Hash64::default() {
                return Err(AttestationError::InvalidAssignment);
            }
            if !resource_slots.insert(reservation.resource_slot) || !liability_lots.insert(reservation.liability_lot) {
                return Err(AttestationError::DuplicateReservation);
            }
            let group = panels.entry(panel.panel_id).or_insert_with(|| AssignedPanel { panel, positions: Vec::new() });
            if group.panel != panel {
                return Err(AttestationError::InvalidAssignment);
            }
            let duty_id =
                reservation.duty_id(ReplayDuty::GateC, subject, selection.assignment_id, panel, selection.deadline_contract)?;
            ordered_duties.push(duty_id);
            group.positions.push(PositionCommitment { index: index as u16, duty_id, reservation });
        }
        let draw_result = commitment(b"MISAKA/PALW/GC2/ordered-duties/v1", &ordered_duties)?;
        Ok(Self { work, subject, selection, selection_id, seed_certificate, draw_result, panels })
    }

    pub fn assigned_panels(&self) -> impl Iterator<Item = &PanelRegistration> {
        self.panels.values().map(|group| group.panel)
    }
    pub fn selection_id(&self) -> Hash64 {
        self.selection_id
    }
    pub fn seed_certificate(&self) -> Hash64 {
        self.seed_certificate
    }
    pub fn positive_vote_request(&self, now_daa: u64, panel_id: Hash64) -> Result<GateCVoteRequest<'_>, AttestationError> {
        let message = self.positive_vote_message_at(now_daa, panel_id)?;
        let group = self.panels.get(&panel_id).ok_or(AttestationError::UnknownVoter)?;
        let positions = u16::try_from(group.positions.len()).map_err(|_| AttestationError::InvalidAssignment)?;
        Ok(GateCVoteRequest { panel: group.panel, message, positions })
    }
    /// Digest for the positive full-replay vote, signed with
    /// `GATE_C_REPLAY_SIGNATURE_DOMAIN`. It binds every position held by the
    /// signer in the authenticated assignment.
    pub fn positive_vote_message_at(&self, now_daa: u64, panel_id: Hash64) -> Result<Hash64, AttestationError> {
        self.check_live_window(now_daa)?;
        self.positive_vote_message(panel_id)
    }

    fn check_live_window(&self, now_daa: u64) -> Result<(), AttestationError> {
        if now_daa < self.selection.replay_from_daa || now_daa >= self.selection.replay_until_daa_exclusive {
            return Err(AttestationError::OutsideReplayWindow);
        }
        Ok(())
    }

    pub(crate) fn original_parts(&self) -> (WorkContext, CertificationSubject) {
        (*self.work, *self.subject)
    }

    fn positive_vote_message(&self, panel_id: Hash64) -> Result<Hash64, AttestationError> {
        let group = self.panels.get(&panel_id).ok_or(AttestationError::UnknownVoter)?;
        let replay_context = (
            self.work.network_id,
            self.work.genesis_hash,
            self.work.protocol_profile,
            self.selection.execution_context_id,
            self.work.model_artifact,
            self.work.model_descriptor,
            self.work.rule,
            self.work.decoder,
            self.work.runtime_semantics,
            self.subject,
        );
        let duty_context = (
            self.selection_id,
            self.selection.population_root,
            self.seed_certificate,
            self.selection.material_manifest_root,
            self.draw_result,
            &group.positions,
            group.panel,
        );
        Ok(commitment(b"MISAKA/PALW/GC2/full-replay-match/v1", &(replay_context, duty_context))?)
    }

    /// Count distinct authenticated positions, verifying at most one vote per
    /// assigned Panel. Receipt identity depends only on the subject and the
    /// frozen selection. The actual draw and reservations are validated separately.
    pub fn verify_positive_votes(&self, now_daa: u64, votes: &[PositiveVote<'_>]) -> Result<VerifiedCertificate, AttestationError> {
        self.check_live_window(now_daa)?;
        self.verify_complete_observation(votes)
    }

    /// Historical cryptographic validity of the frozen assignment and its
    /// complete threshold. Arrival time is not a signed fact and is not read.
    /// This does not extend a liability or authorize a new economic transition.
    /// Honest signers use positive_vote_message_at within the original window.
    pub fn verify_complete_observation(&self, votes: &[PositiveVote<'_>]) -> Result<VerifiedCertificate, AttestationError> {
        if votes.len() > self.panels.len() {
            return Err(AttestationError::InvalidAssignment);
        }
        let mut visited = BTreeSet::new();
        let mut approved_positions = 0;
        for vote in votes {
            if !visited.insert(vote.panel_id) {
                return Err(AttestationError::DuplicateVote);
            }
            let group = self.panels.get(&vote.panel_id).ok_or(AttestationError::UnknownVoter)?;
            let message = self.positive_vote_message(vote.panel_id)?;
            let key = MLDSA87VerificationKey::new(group.panel.signing_key);
            ml_dsa_87::portable::verify(&key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, vote.signature)
                .map_err(|_| AttestationError::InvalidSignature)?;
            // Groups partition the verified u16 position space, and each
            // panel contributes at most once.
            approved_positions += group.positions.len() as u16;
        }
        if approved_positions < self.selection.threshold.approvals() {
            return Err(AttestationError::InsufficientApprovals);
        }
        Ok(VerifiedCertificate {
            certificate_id: self.subject.certificate_id(self.selection_id)?,
            approved_positions,
            execution_context_id: self.selection.execution_context_id,
            subject_id: self.selection.subject_id,
            selection_id: self.selection_id,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::palw_gc2::draw::{
        DrawError, DrawPolicy, ReservedSeat, SeedMaterial, SharedPanelCandidate, VerifiedGateCRelease, derive_draw, population_root,
    };

    fn id(value: u64) -> Hash64 {
        Hash64::from_u64_word(value)
    }

    fn panel(index: u64, signing_key: &MLDSA87VerificationKey) -> PanelRegistration {
        PanelRegistration {
            panel_id: id(10 + index),
            operator: id(20 + index),
            signing_key: signing_key.as_slice().try_into().unwrap(),
            role_generation: 2,
            bond_source: id(30 + index),
            activation_epoch: 3,
            expiry_epoch: 6,
            canonical_profiles: id(40),
            g14_service_schedule: id(41),
            gate_c_service_schedule: id(42),
            shared_resource_envelope: id(43),
            retention_contract: id(44),
        }
    }

    #[derive(Clone)]
    struct Fixture {
        work: WorkContext,
        subject: CertificationSubject,
        authenticated_exec: Hash64,
        computation: CanonicalComputation,
        selection: FrozenSelection,
        draw: TestDraw,
    }

    #[derive(Clone, Copy)]
    struct TestDraw {
        frozen_selection: Hash64,
        seed_certificate: Hash64,
    }

    impl Fixture {
        fn new() -> Self {
            let mut ticket_target = [0; 33];
            ticket_target[0] = 1;
            let work = WorkContext {
                network_id: id(101),
                genesis_hash: id(102),
                protocol_profile: id(103),
                original_contract: id(104),
                registration_id: id(105),
                registration_slot_key: id(106),
                execution_anchor: id(107),
                execution_anchor_state: id(108),
                execution_anchor_order: id(109),
                model_artifact: id(110),
                model_descriptor: id(111),
                rule: id(112),
                decoder: id(113),
                runtime_semantics: id(114),
                input_generator: id(115),
                prompt: id(116),
                exec_round: id(117),
                exec_slot: 1,
                exec_entropy_commitment: id(118),
                ticket_target,
                resource_envelope: id(119),
                expiry_policy: id(120),
            };
            let authenticated_exec = id(140);
            let computation = CanonicalComputation {
                numerical_program_and_artifact: id(141),
                input_and_initial_state: id(142),
                prefix_origin_and_positions: id(143),
                stop_and_readout_semantics: id(144),
            };
            let subject = CertificationSubject {
                attempt: work.attempt_context_key(authenticated_exec).unwrap(),
                work_key: computation.work_key().unwrap(),
                original_id: id(123),
                roots: [id(124), id(125), id(126), id(127)],
                counts: [1, 2, 3, 4],
                ticket: [1; 32],
            };
            let selection = FrozenSelection {
                subject_id: subject.subject_id().unwrap(),
                execution_context_id: work.execution_context_id().unwrap(),
                assignment_id: id(128),
                g14_approval: id(129),
                miner: Participant { actor: id(130), operator: id(131) },
                g14_attestor: Participant { actor: id(132), operator: id(133) },
                population_root: id(134),
                selection_epoch: 4,
                selection_rule: id(135),
                resources_and_cost: id(136),
                deadline_contract: id(137),
                material_manifest_root: id(138),
                replay_from_daa: 100,
                replay_until_daa_exclusive: 122,
                threshold: Threshold::new(1, 4).unwrap(),
            };
            let draw = TestDraw { frozen_selection: selection.selection_id().unwrap(), seed_certificate: id(139) };
            Self { work, subject, authenticated_exec, computation, selection, draw }
        }

        fn assignment<'a>(&'a self, positions: &[AssignedPosition<'a>]) -> Result<GateCAssignment<'a>, AttestationError> {
            GateCAssignment::from_positions(
                &self.work,
                &self.subject,
                self.authenticated_exec,
                &self.computation,
                &self.selection,
                self.draw.frozen_selection,
                self.draw.seed_certificate,
                positions,
            )
        }
    }

    fn positions(panels: [&PanelRegistration; 4]) -> [AssignedPosition<'_>; 4] {
        std::array::from_fn(|index| AssignedPosition {
            panel: panels[index],
            reservation: Reservation { resource_slot: id(200 + index as u64), liability_lot: id(204 + index as u64) },
        })
    }

    fn gate_c_policy(fixture: &Fixture) -> DrawPolicy {
        DrawPolicy {
            freeze_position: 50,
            exec: SeedMaterial { session: id(600), material: id(601) },
            g14_panel: SeedMaterial { session: id(602), material: id(603) },
            gate_c: SeedMaterial { session: id(604), material: id(605) },
            resources_and_cost: fixture.selection.resources_and_cost,
            minimum_liability_per_seat: 10,
            max_population: 8,
            max_reservations_per_panel: 4,
        }
    }

    fn release_for(fixture: &mut Fixture, policy: &DrawPolicy, candidates: &[SharedPanelCandidate<'_>]) -> VerifiedGateCRelease {
        fixture.selection.selection_rule = policy.selection_rule().unwrap();
        fixture.selection.population_root = population_root(candidates).unwrap();
        VerifiedGateCRelease::for_test(
            fixture.selection.selection_id().unwrap(),
            policy.gate_c,
            policy.freeze_position + 1,
            id(610),
            [7; 32],
        )
    }

    fn candidate<'a>(panel: &'a PanelRegistration, reservations: &'a [ReservedSeat]) -> SharedPanelCandidate<'a> {
        SharedPanelCandidate {
            registration: panel,
            active: true,
            mature_at_epoch: 4,
            supports_replay: true,
            eligible_stake: 40,
            reservations,
        }
    }

    #[test]
    fn derived_draw_excludes_miners_and_g14_and_binds_each_reserved_position() {
        let mut fixture = Fixture::new();
        let keys = [21, 22, 23, 24].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let slots = positions(panels.each_ref()).map(|position| ReservedSeat { reservation: position.reservation, liability: 10 });
        let other_slots: [_; 3] = std::array::from_fn(|i| ReservedSeat {
            reservation: Reservation { resource_slot: id(620 + i as u64), liability_lot: id(630 + i as u64) },
            liability: 10,
        });
        fixture.selection.miner.actor = panels[0].participant().actor;
        fixture.selection.g14_attestor.operator = panels[1].operator;
        let mut candidates = [
            candidate(&panels[0], &other_slots[..1]),
            candidate(&panels[1], &other_slots[1..2]),
            candidate(&panels[2], &other_slots[2..]),
            candidate(&panels[3], &slots),
        ];
        candidates[2].mature_at_epoch = 5;
        let policy = gate_c_policy(&fixture);
        let release = release_for(&mut fixture, &policy, &candidates);
        let draw = derive_draw(&fixture.selection, &policy, &candidates, &release).unwrap();
        assert_eq!(draw.positions().len(), 4);
        for (position, slot) in draw.positions().iter().zip(slots) {
            assert_eq!(position.panel, &panels[3]);
            assert_eq!(position.reservation, slot.reservation);
        }
        candidates.reverse();
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &release), Ok(draw.clone()));
        let assignment = GateCAssignment::new(
            &fixture.work,
            &fixture.subject,
            fixture.authenticated_exec,
            &fixture.computation,
            &fixture.selection,
            &draw,
        )
        .unwrap();
        let panel_id = panels[3].panel_id;
        let message = assignment.positive_vote_message(panel_id).unwrap();
        let signature =
            ml_dsa_87::sign(&keys[3].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap();
        let certified = assignment.verify_positive_votes(110, &[PositiveVote { panel_id, signature: &signature }]).unwrap();
        assert_eq!(certified.approved_positions(), 4);
    }

    #[test]
    fn draw_requires_pre_share_freeze_independent_material_and_unchanged_population() {
        let mut fixture = Fixture::new();
        let key = ml_dsa_87::generate_key_pair([25; 32]);
        let panel = panel(0, &key.verification_key);
        let slots = positions([&panel; 4]).map(|position| ReservedSeat { reservation: position.reservation, liability: 10 });
        let mut candidates = [candidate(&panel, &slots)];
        let mut policy = gate_c_policy(&fixture);
        let release = release_for(&mut fixture, &policy, &candidates);
        let too_early = VerifiedGateCRelease::for_test(
            release.frozen_selection(),
            release.source(),
            policy.freeze_position,
            release.certificate(),
            release.seed(),
        );
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &too_early), Err(DrawError::InvalidSeed));
        candidates[0].eligible_stake = 45;
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &release), Err(DrawError::PopulationMismatch));

        policy.gate_c.material = policy.g14_panel.material;
        let repeated = release_for(&mut fixture, &policy, &candidates);
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &repeated), Err(DrawError::InvalidSeed));
    }

    #[test]
    fn absent_or_oversubscribed_liability_cannot_produce_partial_draw() {
        let mut fixture = Fixture::new();
        let keys = [27, 28].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 2] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let slots = positions([&panels[0], &panels[1], &panels[1], &panels[1]])
            .map(|position| ReservedSeat { reservation: position.reservation, liability: 10 });
        let policy = gate_c_policy(&fixture);
        let mut candidates = [candidate(&panels[0], &slots[..1]), candidate(&panels[1], &slots[1..])];
        candidates[0].eligible_stake = u64::MAX;
        candidates[1].eligible_stake = 30;
        let release = release_for(&mut fixture, &policy, &candidates);
        // The deterministic seeded draw selects the highest stake more often
        // than its single reserved lot. Empty replacement positions fail.
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &release), Err(DrawError::InsufficientCapacity));

        candidates[0].active = false;
        let short = release_for(&mut fixture, &policy, &candidates);
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &short), Err(DrawError::InsufficientCapacity));
        candidates[1].eligible_stake = 29;
        let unfunded = release_for(&mut fixture, &policy, &candidates);
        assert_eq!(derive_draw(&fixture.selection, &policy, &candidates, &unfunded), Err(DrawError::InvalidPopulation));
    }

    pub fn verified_credit_fixture(
        anchor: Hash64,
        attempt_slot: u64,
        numerical_input: Hash64,
        full_subset: bool,
    ) -> (WorkContext, CertificationSubject, VerifiedCertificate) {
        let (work, subject, accepted) = verified_selected_receipt_fixture(id(1), anchor, attempt_slot, numerical_input, full_subset);
        (work, subject, *accepted.certificate())
    }

    pub fn verified_selected_receipt_fixture(
        parent: Hash64,
        anchor: Hash64,
        attempt_slot: u64,
        numerical_input: Hash64,
        full_subset: bool,
    ) -> (WorkContext, CertificationSubject, VerifiedSelectedReceipt) {
        selected_receipt_fixture(None, parent, anchor, attempt_slot, numerical_input, full_subset)
    }

    pub(crate) fn verified_selected_receipt_from_original(
        source: &crate::palw_state_v2::gc2_original_receipt::OriginalSource,
        g14_approval: Hash64,
        parent: Hash64,
        full_subset: bool,
    ) -> VerifiedSelectedReceipt {
        with_original_signed_votes(source, g14_approval, |assignment, votes| {
            let selected = if full_subset { votes } else { &votes[1..] };
            assignment.verify_selected_receipt(parent, 110, selected).unwrap()
        })
    }

    pub(crate) fn with_original_signed_votes<T>(
        source: &crate::palw_state_v2::gc2_original_receipt::OriginalSource,
        g14_approval: Hash64,
        visit: impl FnOnce(&GateCAssignment<'_>, &[PositiveVote<'_>]) -> T,
    ) -> T {
        let mut fixture = Fixture::new();
        fixture.work = source.work;
        fixture.subject = source.subject;
        fixture.computation = source.computation;
        fixture.authenticated_exec = source.authenticated_exec;
        fixture.selection.subject_id = source.subject.subject_id().unwrap();
        fixture.selection.execution_context_id = source.work.execution_context_id().unwrap();
        fixture.selection.g14_approval = g14_approval;
        fixture.draw.frozen_selection = fixture.selection.selection_id().unwrap();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let assignment = fixture.assignment(&positions(panels.each_ref())).unwrap();
        let signatures: [_; 4] = std::array::from_fn(|i| {
            let message = assignment.positive_vote_message(panels[i].panel_id).unwrap();
            ml_dsa_87::sign(&keys[i].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap()
        });
        let votes: [_; 4] = [3, 2, 1, 0].map(|i| PositiveVote { panel_id: panels[i].panel_id, signature: &signatures[i] });
        visit(&assignment, &votes)
    }

    pub fn verified_selected_receipt_for_profile(
        profile: super::super::profile::Gc2Profile,
        parent: Hash64,
        anchor: Hash64,
        attempt_slot: u64,
        numerical_input: Hash64,
        full_subset: bool,
    ) -> (WorkContext, CertificationSubject, VerifiedSelectedReceipt) {
        selected_receipt_fixture(Some(profile), parent, anchor, attempt_slot, numerical_input, full_subset)
    }

    fn selected_receipt_fixture(
        profile: Option<super::super::profile::Gc2Profile>,
        parent: Hash64,
        anchor: Hash64,
        attempt_slot: u64,
        numerical_input: Hash64,
        full_subset: bool,
    ) -> (WorkContext, CertificationSubject, VerifiedSelectedReceipt) {
        let mut fixture = Fixture::new();
        if let Some(profile) = profile {
            fixture.work.network_id = profile.manifest().network;
            fixture.work.genesis_hash = profile.manifest().genesis;
            fixture.work.protocol_profile = profile.id();
        }
        fixture.work.execution_anchor = anchor;
        fixture.work.exec_slot = attempt_slot;
        fixture.computation.input_and_initial_state = numerical_input;
        fixture.subject.attempt = fixture.work.attempt_context_key(fixture.authenticated_exec).unwrap();
        fixture.subject.work_key = fixture.computation.work_key().unwrap();
        fixture.selection.subject_id = fixture.subject.subject_id().unwrap();
        fixture.selection.execution_context_id = fixture.work.execution_context_id().unwrap();
        fixture.draw.frozen_selection = fixture.selection.selection_id().unwrap();

        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let assignment = fixture.assignment(&positions(panels.each_ref())).unwrap();
        let signatures: [_; 4] = std::array::from_fn(|i| {
            let message = assignment.positive_vote_message(panels[i].panel_id).unwrap();
            ml_dsa_87::sign(&keys[i].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap()
        });
        let votes: [_; 4] = [3, 2, 1, 0].map(|i| PositiveVote { panel_id: panels[i].panel_id, signature: &signatures[i] });
        let selected = if full_subset { &votes[..] } else { &votes[1..] };
        let accepted = assignment.verify_selected_receipt(parent, 110, selected).unwrap();
        (fixture.work, fixture.subject, accepted)
    }

    #[test]
    fn complete_threshold_has_stable_identity_across_signer_subsets_and_order() {
        let fixture = Fixture::new();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let assignment = fixture.assignment(&positions(panels.each_ref())).unwrap();
        let signatures: [_; 4] = std::array::from_fn(|i| {
            let message = assignment.positive_vote_message(panels[i].panel_id).unwrap();
            ml_dsa_87::sign(&keys[i].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap()
        });
        let vote = |i: usize| PositiveVote { panel_id: panels[i].panel_id, signature: &signatures[i] };
        let first = assignment.verify_positive_votes(100, &[vote(0), vote(1), vote(2)]).unwrap();
        let other = assignment.verify_positive_votes(121, &[vote(3), vote(1), vote(0)]).unwrap();
        assert_eq!(first, other);
        assert_eq!(first.approved_positions(), 3);
        assert_eq!(assignment.verify_positive_votes(100, &[vote(0), vote(1)]), Err(AttestationError::InsufficientApprovals));
        assert_eq!(assignment.verify_positive_votes(100, &[vote(0), vote(1), vote(1)]), Err(AttestationError::DuplicateVote));
        assert_eq!(assignment.verify_positive_votes(99, &[vote(0), vote(1), vote(2)]), Err(AttestationError::OutsideReplayWindow));
        assert_eq!(assignment.verify_positive_votes(122, &[vote(0), vote(1), vote(2)]), Err(AttestationError::OutsideReplayWindow));
    }

    #[test]
    fn repeated_panel_uses_one_vote_and_distinct_reserved_positions() {
        let fixture = Fixture::new();
        let keys = [1, 2, 3].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 3] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let mut positions = positions([&panels[0], &panels[1], &panels[0], &panels[2]]);
        let assignment = fixture.assignment(&positions).unwrap();
        let signatures: [_; 2] = std::array::from_fn(|i| {
            let message = assignment.positive_vote_message(panels[i].panel_id).unwrap();
            ml_dsa_87::sign(&keys[i].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap()
        });
        let votes: [_; 2] = std::array::from_fn(|i| PositiveVote { panel_id: panels[i].panel_id, signature: &signatures[i] });
        assert_eq!(assignment.verify_positive_votes(110, &votes).unwrap().approved_positions(), 3);
        positions[2].reservation.liability_lot = positions[0].reservation.liability_lot;
        assert_eq!(fixture.assignment(&positions).err(), Some(AttestationError::DuplicateReservation));
    }

    #[test]
    fn wrong_replay_domain_or_changed_duty_cannot_reuse_a_signature() {
        let fixture = Fixture::new();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let mut positions = positions(panels.each_ref());
        let assignment = fixture.assignment(&positions).unwrap();
        let message = assignment.positive_vote_message(panels[0].panel_id).unwrap();
        let bad_domain =
            ml_dsa_87::sign(&keys[0].signing_key, message.as_byte_slice(), b"MISAKA/PALW/GC2/g14-replay/v1", [9; 32]).unwrap();
        let valid = ml_dsa_87::sign(&keys[0].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap();
        let reassigned = GateCAssignment::from_positions(
            &fixture.work,
            &fixture.subject,
            fixture.authenticated_exec,
            &fixture.computation,
            &fixture.selection,
            fixture.draw.frozen_selection,
            id(402),
            &positions,
        )
        .unwrap();
        assert_ne!(reassigned.positive_vote_message(panels[0].panel_id).unwrap(), message);
        let vote = |signature| PositiveVote { panel_id: panels[0].panel_id, signature };
        assert_eq!(assignment.verify_positive_votes(110, &[vote(&bad_domain)]), Err(AttestationError::InvalidSignature));
        positions[0].reservation.resource_slot = id(401);
        assert_eq!(
            fixture.assignment(&positions).unwrap().verify_positive_votes(110, &[vote(&valid)]),
            Err(AttestationError::InvalidSignature)
        );
        let g14 = positions[0]
            .reservation
            .duty_id(
                ReplayDuty::G14,
                &fixture.subject,
                fixture.selection.assignment_id,
                &panels[0],
                fixture.selection.deadline_contract,
            )
            .unwrap();
        let gate_c = positions[0]
            .reservation
            .duty_id(
                ReplayDuty::GateC,
                &fixture.subject,
                fixture.selection.assignment_id,
                &panels[0],
                fixture.selection.deadline_contract,
            )
            .unwrap();
        assert_ne!(g14, gate_c);
    }

    #[test]
    fn miner_or_g14_cannot_enter_the_draw_as_known_aliases() {
        let mut fixture = Fixture::new();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let mut panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        fixture.selection.miner.actor = panels[0].participant().actor;
        fixture.draw.frozen_selection = fixture.selection.selection_id().unwrap();
        assert_eq!(fixture.assignment(&positions(panels.each_ref())).err(), Some(AttestationError::ExcludedParticipant));

        fixture.selection.miner.actor = id(412);
        fixture.selection.g14_attestor.operator = panels[2].operator;
        fixture.draw.frozen_selection = fixture.selection.selection_id().unwrap();
        assert_eq!(fixture.assignment(&positions(panels.each_ref())).err(), Some(AttestationError::ExcludedParticipant));

        fixture.selection.g14_attestor.operator = id(413);
        fixture.draw.frozen_selection = fixture.selection.selection_id().unwrap();
        panels[2].gate_c_service_schedule = Hash64::default();
        assert_eq!(fixture.assignment(&positions(panels.each_ref())).err(), Some(AttestationError::InvalidRegistration));
    }

    #[test]
    fn assignment_rejects_a_changed_execution_anchor_or_numerical_work() {
        let mut fixture = Fixture::new();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let positions = positions(panels.each_ref());
        let original_work = fixture.work;
        fixture.work.execution_anchor = id(414);
        assert_eq!(fixture.assignment(&positions).err(), Some(AttestationError::SubjectMismatch));
        fixture.work = original_work;
        fixture.computation.input_and_initial_state = id(415);
        assert_eq!(fixture.assignment(&positions).err(), Some(AttestationError::SubjectMismatch));
    }

    #[test]
    fn threshold_and_frozen_window_are_strict() {
        assert_eq!(Threshold::new(1, 3), Err(AttestationError::InvalidThreshold));
        assert_eq!(Threshold::new(u16::MAX, u16::MAX), Err(AttestationError::InvalidThreshold));
        assert_eq!(Threshold::new(2, 7).unwrap().approvals(), 5);
        let fixture = Fixture::new();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let positions = positions(panels.each_ref());
        let frozen = FrozenSelection { material_manifest_root: id(501), ..fixture.selection };
        assert_eq!(
            GateCAssignment::from_positions(
                &fixture.work,
                &fixture.subject,
                fixture.authenticated_exec,
                &fixture.computation,
                &frozen,
                fixture.draw.frozen_selection,
                fixture.draw.seed_certificate,
                &positions
            )
            .err(),
            Some(AttestationError::InvalidFrozenSelection),
        );
        assert_eq!(fixture.assignment(&positions[..3]).err(), Some(AttestationError::InvalidAssignment));
    }
    #[test]
    fn gc2_p2_native_collector_canonicalizes_signed_quorum_and_rejects_replays_outside_original() {
        use super::super::certificate::{CertificateEnvelope, encode_active_quorum};
        let profile = crate::palw_gc2::profile::fixture_profile_p2(id(42));
        let mut f = Fixture::new();
        f.work.protocol_profile = profile.id();
        f.work.network_id = profile.manifest().network;
        f.work.genesis_hash = profile.manifest().genesis;
        f.subject.attempt = f.work.attempt_context_key(f.authenticated_exec).unwrap();
        f.selection.execution_context_id = f.work.execution_context_id().unwrap();
        f.selection.subject_id = f.subject.subject_id().unwrap();
        f.draw.frozen_selection = f.selection.selection_id().unwrap();
        let keys = [21, 22, 23, 24].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let assigned = positions(panels.each_ref());
        let assignment = f.assignment(&assigned).unwrap();
        let sigs: [_; 4] = std::array::from_fn(|i| {
            let msg = assignment.positive_vote_message_at(100, panels[i].panel_id).unwrap();
            ml_dsa_87::sign(&keys[i].signing_key, msg.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [2; 32]).unwrap()
        });
        let vote = |i: usize| PositiveVote { panel_id: panels[i].panel_id, signature: &sigs[i] };
        assert!(encode_active_quorum(profile, &assignment, 100, &[vote(3), vote(0)]).unwrap().is_none());
        assert!(encode_active_quorum(profile, &assignment, 100, &[vote(3), vote(0), vote(0)]).is_err());
        let raw = encode_active_quorum(profile, &assignment, 100, &[vote(3), vote(0), vote(2)]).unwrap().unwrap();
        assert_eq!(raw, encode_active_quorum(profile, &assignment, 121, &[vote(2), vote(3), vote(0)]).unwrap().unwrap());
        let frame = CertificateEnvelope::read(profile, &raw).unwrap();
        assert_eq!(frame.vote_count(), 3);
        let receipt = frame.verify_selected(profile, &assignment, id(920), 121).unwrap();
        let equivalent = encode_active_quorum(profile, &assignment, 101, &[vote(2), vote(1), vote(0)]).unwrap().unwrap();
        assert_eq!(
            CertificateEnvelope::read(profile, &equivalent).unwrap().verify_selected(profile, &assignment, id(920), 121).unwrap(),
            receipt
        );
        assert!(encode_active_quorum(profile, &assignment, 122, &[vote(0), vote(2), vote(3)]).is_err());
        let different = GateCAssignment::from_positions(
            &f.work,
            &f.subject,
            f.authenticated_exec,
            &f.computation,
            &f.selection,
            f.draw.frozen_selection,
            id(933),
            &assigned,
        )
        .unwrap();
        assert!(encode_active_quorum(profile, &different, 100, &[vote(0), vote(2), vote(3)]).is_err());
        let forged = PositiveVote { panel_id: panels[1].panel_id, signature: &sigs[0] };
        assert!(encode_active_quorum(profile, &assignment, 100, &[vote(2), forged, vote(0)]).is_err());
    }

    #[test]
    fn p2_equivalent_selected_c1_frames_project_only_their_signed_positions() {
        let p = crate::palw_gc2::profile::fixture_profile_p2(id(42));
        let mut f = Fixture::new();
        f.work.protocol_profile = p.id();
        f.work.network_id = p.manifest().network;
        f.work.genesis_hash = p.manifest().genesis;
        f.subject.attempt = f.work.attempt_context_key(f.authenticated_exec).unwrap();
        f.selection.execution_context_id = f.work.execution_context_id().unwrap();
        f.selection.subject_id = f.subject.subject_id().unwrap();
        f.draw.frozen_selection = f.selection.selection_id().unwrap();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let assigned = positions(panels.each_ref());
        let a = f.assignment(&assigned).unwrap();
        let signatures: [_; 4] = std::array::from_fn(|i| {
            ml_dsa_87::sign(
                &keys[i].signing_key,
                a.positive_vote_message_at(100, panels[i].panel_id).unwrap().as_byte_slice(),
                GATE_C_REPLAY_SIGNATURE_DOMAIN,
                [9; 32],
            )
            .unwrap()
        });
        let verify = |which: [usize; 3]| {
            let votes = which.map(|i| PositiveVote { panel_id: panels[i].panel_id, signature: &signatures[i] });
            let wire = crate::palw_gc2::certificate::encode(
                p,
                f.subject.original_id,
                f.draw.frozen_selection,
                f.draw.seed_certificate,
                &votes,
            )
            .unwrap();
            let frame = crate::palw_gc2::certificate::CertificateEnvelope::read(p, &wire).unwrap();
            assert!(frame.verify_selected_panel_evidence(p, &a, id(900), 122).is_err());
            frame.verify_selected_panel_evidence(p, &a, id(900), 110).unwrap()
        };
        let (a1, v1) = verify([0, 1, 2]);
        let (a2, v2) = verify([1, 2, 3]);
        assert_eq!(a1.certificate().certificate_id(), a2.certificate().certificate_id());
        let (v1, v2) = (v1.unwrap(), v2.unwrap());
        assert_eq!(v1.0.voters.len(), 3);
        assert_eq!(v2.0.voters.len(), 3);
        let mut union = std::collections::BTreeSet::new();
        for v in v1.0.voters.iter().chain(&v2.0.voters) {
            let p = panels.iter().find(|p| p.panel_id == v.panel).unwrap();
            assert!(v1.0.context.verify(&f.work, &f.subject, p, v));
            let mut bad = v.clone();
            bad.positions[0].index ^= 1;
            assert!(!v1.0.context.verify(&f.work, &f.subject, p, &bad));
            for pos in &v.positions {
                union.insert((v.panel, pos.index));
            }
        }
        assert_eq!(union.len(), 4);
        assert!(v1.0.voters.iter().all(|v| v.panel != panels[3].panel_id));
    }

    #[test]
    fn historical_observation_survives_delivery_delay_without_extending_live_authority() {
        let profile = crate::palw_gc2::profile::fixture_profile(id(42));
        let mut fixture = Fixture::new();
        fixture.work.protocol_profile = profile.id();
        fixture.work.network_id = profile.manifest().network;
        fixture.work.genesis_hash = profile.manifest().genesis;
        fixture.subject.attempt = fixture.work.attempt_context_key(fixture.authenticated_exec).unwrap();
        fixture.selection.execution_context_id = fixture.work.execution_context_id().unwrap();
        fixture.selection.subject_id = fixture.subject.subject_id().unwrap();
        fixture.draw.frozen_selection = fixture.selection.selection_id().unwrap();
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let panels: [_; 4] = std::array::from_fn(|i| panel(i as u64, &keys[i].verification_key));
        let assigned = positions(panels.each_ref());
        let assignment = fixture.assignment(&assigned).unwrap();
        let signatures: [_; 3] = std::array::from_fn(|i| {
            let message = assignment.positive_vote_message_at(100, panels[i].panel_id).unwrap();
            ml_dsa_87::sign(&keys[i].signing_key, message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap()
        });
        let votes: [_; 3] = std::array::from_fn(|i| PositiveVote { panel_id: panels[i].panel_id, signature: &signatures[i] });
        let observed = assignment.verify_complete_observation(&votes).unwrap();
        assert_eq!(observed, assignment.verify_positive_votes(100, &votes).unwrap());
        assert_eq!(assignment.positive_vote_message_at(99, panels[0].panel_id), Err(AttestationError::OutsideReplayWindow));
        assert_eq!(assignment.positive_vote_message_at(122, panels[0].panel_id), Err(AttestationError::OutsideReplayWindow));
        assert_eq!(assignment.verify_selected_receipt(id(900), 122, &votes), Err(AttestationError::OutsideReplayWindow));
        // Reconstructing the immutable historical assignment has the same
        // result; no current DAA or forged in-window timestamp is supplied.
        let restored = fixture.assignment(&assigned).unwrap();
        assert_eq!(restored.verify_complete_observation(&votes).unwrap(), observed);
        // Wire round-trip reconstructs the same historical authority without
        // a receiver clock. An effect at the late DAA is still rejected.
        let wire = crate::palw_gc2::certificate::encode(
            profile,
            fixture.subject.original_id,
            fixture.draw.frozen_selection,
            fixture.draw.seed_certificate,
            &votes,
        )
        .unwrap();
        let envelope = crate::palw_gc2::certificate::CertificateEnvelope::read(profile, &wire).unwrap();
        let authenticated = envelope.authenticate_observed(profile, &restored).unwrap();
        assert_eq!(authenticated.bytes(), wire.as_slice());
        assert_eq!(authenticated.legacy_certificate(), Some(&observed));
        assert_eq!(*authenticated.work(), fixture.work);
        assert_eq!(*authenticated.subject(), fixture.subject);
        assert!(envelope.verify_selected(profile, &restored, id(900), 122).is_err());
        let mut altered_window = fixture.clone();
        altered_window.selection.replay_from_daa += 1;
        altered_window.draw.frozen_selection = altered_window.selection.selection_id().unwrap();
        assert!(altered_window.assignment(&assigned).and_then(|scope| scope.verify_complete_observation(&votes)).is_err());
        let mut changed_panel = panel(0, &keys[0].verification_key);
        changed_panel.role_generation += 1;
        let changed = positions([&changed_panel, &panels[1], &panels[2], &panels[3]]);
        assert!(fixture.assignment(&changed).and_then(|scope| scope.verify_complete_observation(&votes)).is_err());
        let bad_signature = ml_dsa_87::sign(&keys[0].signing_key, &[0; 64], GATE_C_REPLAY_SIGNATURE_DOMAIN, [9; 32]).unwrap();
        let bad_votes = [
            PositiveVote { panel_id: panels[0].panel_id, signature: &bad_signature },
            PositiveVote { panel_id: panels[1].panel_id, signature: &signatures[1] },
            PositiveVote { panel_id: panels[2].panel_id, signature: &signatures[2] },
        ];
        assert_eq!(assignment.verify_complete_observation(&bad_votes), Err(AttestationError::InvalidSignature));
    }
}

// Exact local owner request for the temporary assignment maps and commitment writers.
pub(crate) fn native_assignment_requests(
    population: u64,
    seats: u64,
) -> Result<u64, crate::palw_native_resource_v1::NativeCoverageV1> {
    use crate::palw_native_resource_v1::{TirNativeRequestsV1, btree_node_envelope_bytes_v1};
    let mut q = TirNativeRequestsV1::new();
    q.add_v1(population.saturating_mul(btree_node_envelope_bytes_v1::<Hash64, AssignedPanel<'_>>() as u64))?;
    q.add_v1(seats.saturating_mul(btree_node_envelope_bytes_v1::<Hash64, ()>() as u64).saturating_mul(2))?;
    q.vec_v1::<PositionCommitment>(seats)?;
    q.vec_v1::<u8>(seats.saturating_mul(194).saturating_add(8192))?;
    Ok(q.bytes_v1())
}
crate::palw_native_resource_v1::native_struct!(Threshold;seats,approvals);
crate::palw_native_resource_v1::native_struct!(Participant;actor,operator);
crate::palw_native_resource_v1::native_struct!(PanelRegistration;panel_id,operator,signing_key,role_generation,bond_source,activation_epoch,expiry_epoch,canonical_profiles,g14_service_schedule,gate_c_service_schedule,shared_resource_envelope,retention_contract);
crate::palw_native_resource_v1::native_struct!(FrozenSelection;subject_id,execution_context_id,assignment_id,g14_approval,miner,g14_attestor,population_root,selection_epoch,selection_rule,resources_and_cost,deadline_contract,material_manifest_root,replay_from_daa,replay_until_daa_exclusive,threshold);
crate::palw_native_resource_v1::native_struct!(Reservation;resource_slot,liability_lot);
