//! Authenticate the unique next roster after ROLE has selected it and its owners have bound their duty keys.
use super::{ScheduleOpening, digest};
use crate::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{rebootstrap::RecoveryPurpose, signatures, stage_capacity::Allocation, vss_public::successor_ready::CommonVssEpoch},
    tx::TransactionOutpoint,
};
use borsh::BorshSerialize;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub const TAG: &[u8; 8] = b"TB1HCR01";
pub const DOMAIN: &[u8] = b"MISAKA/TB1/common-duty/successor-authorization/v1";
pub(crate) const AUTHORITY: &[u8; 8] = b"TB1COA01";
pub(crate) const SUCCESSOR: &[u8; 8] = b"TB1CES01";
pub const OPENING_BYTES: usize = 400;
pub const VOTE_BYTES: usize = 1 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
pub const CERTIFICATE_BYTES: usize = TAG.len() + OPENING_BYTES + 3 * VOTE_BYTES;

#[derive(BorshSerialize, borsh::BorshDeserialize)]
pub struct Statement {
    pub genesis: Hash64,
    pub policy: Hash64,
    pub parent_authority: Hash64,
    pub parent_assignment: Hash64,
    pub role_round: Hash64,
    pub freeze: Hash64,
    pub role_result: Hash64,
    pub generation: u64,
    pub key_commitments: [Hash64; 4],
    pub plan: Hash64,
    pub schedule: Hash64,
    pub deadline_exclusive_daa: u64,
}

impl Statement {
    pub fn message(&self) -> Vec<u8> {
        borsh::to_vec(self).expect("fixed TB1 handover statement")
    }

    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/common-duty/cohort-identity/v1", &self.message())
    }

    /// For signers at a selected point and for admission. Reconstruct all statement fields
    /// from the same state; the packet transports the already committed public schedule opening.
    pub fn selected(params: &Params, state: &PalwChainStateV2, opening: &ScheduleOpening) -> io::Result<(Self, CommonVssEpoch)> {
        let fail = |s| io::Error::new(io::ErrorKind::InvalidData, s);
        let policy = params
            .palw_tb1_stage_capacity_policy()
            .filter(|p| p.authenticated_handover && p.short_freeze)
            .ok_or_else(|| fail("inactive authenticated handover profile"))?
            .id();
        let source = CommonVssEpoch::from_state(state)?.ok_or_else(|| fail("missing predecessor roster"))?;
        if source.capacity_policy != Some(policy) {
            return Err(fail("predecessor capacity policy differs"));
        }
        let statement = Self::from_predecessor(
            params.genesis.hash,
            policy,
            state,
            opening,
            source.assignment,
            source.epoch_number,
            source.plan.rounds[2].deadline_exclusive_daa,
        )?;
        Ok((statement, source))
    }

    /// Bounded reconstruction also used when reopening an already selected generation.
    pub(crate) fn from_predecessor(
        genesis: Hash64,
        policy: Hash64,
        state: &PalwChainStateV2,
        opening: &ScheduleOpening,
        assignment: Hash64,
        generation: u64,
        role_deadline: u64,
    ) -> io::Result<Self> {
        let fail = |s| io::Error::new(io::ErrorKind::InvalidData, s);
        let parent_authority = state.tb1_cohort_authority(assignment)?.ok_or_else(|| fail("unauthenticated predecessor"))?;
        let round = super::super::super::vss_public::successor_ready::common_round_ref(assignment, RecoveryPurpose::Role);
        let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| fail("missing selected ROLE freeze"))?;
        let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| fail("missing selected ROLE result"))?;
        if freeze.round != round || selected.round != round || selected.freeze != freeze.id() {
            return Err(fail("ROLE result and freeze differ"));
        }
        let plan = opening
            .selected_plan(state, selected.freeze, &freeze.terms, &selected.seats)?
            .ok_or_else(|| fail("invalid committed or unanimously selected schedule opening"))?;
        let duty =
            state.tb1_common_service_duty(selected.freeze).map_err(io::Error::other)?.ok_or_else(|| fail("missing successor duty"))?;
        let predecessor_duty =
            state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.ok_or_else(|| fail("missing predecessor duty"))?;
        let mut key_commitments = [Hash64::default(); 4];
        for (i, seat) in selected.seats.iter().enumerate() {
            let key = state.tb1_common_duty_keys(selected.freeze, i as u8)?.ok_or_else(|| fail("missing successor key"))?;
            if key.assignment != selected.freeze
                || usize::from(key.seat) != i
                || key.bond != seat.bond
                || key.operator != seat.operator
                || duty.seats[i] != (seat.operator, seat.bond)
            {
                return Err(fail("successor keys differ from ROLE and locked duty"));
            }
            key_commitments[i] = key.successor_key_commitment();
        }
        let generation = generation.checked_add(1).ok_or_else(|| fail("TB1 generation exhausted"))?;
        let deadline_exclusive_daa = role_deadline.min(predecessor_duty.service_until_exclusive);
        let base = plan.commitments().map_err(fail)?.0;
        let authorized = state
            .tb1_unanimous_event_intent(selected.freeze)?
            .map_or(base, |intent| crate::palw_tb1::split_contract::authorized_event_plan(base, intent));
        Ok(Self {
            genesis,
            policy,
            parent_authority,
            parent_assignment: assignment,
            role_round: round,
            freeze: selected.freeze,
            role_result: match state.tb1_generation_decision(selected.freeze)? {
                Some(d) if d.predecessor == assignment => d.result(&selected)?,
                Some(_) => return Err(fail("wrong generation predecessor")),
                None => selected.marker(),
            },
            generation,
            key_commitments,
            plan: authorized,
            schedule: opening.commitment(),
            deadline_exclusive_daa,
        })
    }

    /// Recover the signed opening before the successor epoch starts. At this point
    /// the certificate and successor edge exist, but the handover receipt does not.
    pub fn certified_opening(
        params: &Params,
        state: &PalwChainStateV2,
        expected_authority: Hash64,
    ) -> io::Result<(Self, ScheduleOpening)> {
        Self::certified_with_voters(params, state, expected_authority).map(|(s, o, _)| (s, o))
    }

    /// Only signers in the selected, verified certificate are observable.
    /// Absence from this quorum says nothing about other local ballots.
    pub fn certified_with_voters(
        params: &Params, state: &PalwChainStateV2, expected_authority: Hash64,
    ) -> io::Result<(Self, ScheduleOpening, [usize; 3])> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "missing or inconsistent certified successor");
        let current = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
        let predecessor = current.authority_id.ok_or_else(invalid)?;
        let [assignment, authority, _] = state.tb1_cohort_successor(predecessor)?.ok_or_else(invalid)?;
        if authority != expected_authority || state.tb1_cohort_authority(assignment)? != Some(authority) {
            return Err(invalid());
        }
        let record = state.tb1_cohort_certificate(assignment)?.ok_or_else(invalid)?;
        let start = record.len().checked_sub(CERTIFICATE_BYTES).ok_or_else(invalid)?;
        let packet = record[start..].strip_prefix(TAG).ok_or_else(invalid)?;
        let opening = borsh::from_slice(&packet[..OPENING_BYTES])?;
        let (statement, source) = Self::selected(params, state, &opening)?;
        if statement.id() != authority || statement.freeze != assignment || statement.parent_authority != predecessor {
            return Err(invalid());
        }
        let voters = statement.verify_retained(&opening, &source.keys, &record)?;
        Ok((statement, opening, voters))
    }

    /// Open a retained normal handover at a pinned state, including retired generations.
    /// Admission already checks these signatures. Recheck them on demand for audit.
    pub fn audit_handover(params: &Params, state: &PalwChainStateV2, successor_round: Hash64) -> io::Result<(Self, [usize; 3])> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "inconsistent retained TB1 handover");
        let handover = state.tb1_common_handover(successor_round)?.ok_or_else(invalid)?;
        let successor = CommonVssEpoch::for_role_round(state, successor_round)?.ok_or_else(invalid)?;
        let source = CommonVssEpoch::for_role_round(state, handover.source_round)?.ok_or_else(invalid)?;
        let policy =
            params.palw_tb1_stage_capacity_policy().filter(|p| p.authenticated_handover && p.short_freeze).ok_or_else(invalid)?.id();
        if source.capacity_policy != Some(policy) || successor.capacity_policy != Some(policy) {
            return Err(invalid());
        }
        let statement = Self::from_predecessor(
            params.genesis.hash,
            policy,
            state,
            &handover.opening,
            source.assignment,
            source.epoch_number,
            source.plan.rounds[2].deadline_exclusive_daa,
        )?;
        if successor.authority_id != Some(statement.id())
            || source.authority_id != Some(statement.parent_authority)
            || statement.freeze != successor.assignment
            || statement.role_round != handover.source_round
        {
            return Err(invalid());
        }
        let retained = state.tb1_cohort_certificate(successor.assignment)?.ok_or_else(invalid)?;
        let seats = statement.verify_retained(&handover.opening, &source.keys, &retained)?;
        Ok((statement, seats))
    }

    fn verify_retained(&self, opening: &ScheduleOpening, keys: &[[u8; 2592]; 4], retained: &[u8]) -> io::Result<[usize; 3]> {
        let packet = retained
            .strip_prefix(self.message().as_slice())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "retained TB1 statement differs from selected state"))?;
        self.verify_packet(opening, keys, packet)
    }

    pub fn successor_ready(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        opening: &ScheduleOpening,
        blue: u64,
        daa: u64,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<bool> {
        Ok(self.successor_hold(params, state, opening, blue, daa, unspent)?.is_none())
    }

    /// A selected successor can remain valid while its activation conditions are pending.
    pub fn successor_hold(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        opening: &ScheduleOpening,
        blue: u64,
        daa: u64,
        mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Option<&'static str>> {
        for seat in 0..4 {
            if !state.tb1_mining_duty_backed(self.freeze, seat, daa, &mut unspent).map_err(io::Error::other)? {
                return Ok(Some("successor seat duty is not funded"));
            }
        }
        let freeze = state.tb1_common_role_freeze(self.role_round)?.ok_or_else(|| io::Error::other("missing ROLE freeze"))?;
        let selected = state.tb1_common_role_assignment(self.role_round)?.ok_or_else(|| io::Error::other("missing ROLE result"))?;
        let Some(plan) = opening.selected_plan(state, selected.freeze, &freeze.terms, &selected.seats)? else {
            return Ok(Some("successor schedule differs from the committed ROLE terms"));
        };
        Ok(Allocation::review(params, state, self.freeze, &plan, blue, daa, freeze.terms.evidence_until_exclusive)?
            .err()
            .map(|reason| reason.reason()))
    }

    /// Verify a single ballot against its authenticated predecessor seat.
    pub fn verify_vote(&self, keys: &[[u8; 2592]; 4], expected_seat: usize, vote: &[u8]) -> io::Result<()> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid predecessor vote");
        let key = keys.get(expected_seat).ok_or_else(invalid)?;
        if vote.len() != VOTE_BYTES
            || usize::from(vote[0]) != expected_seat
            || !signatures::verify(&MLDSA87VerificationKey::new(*key), &vote[1..], &self.message(), DOMAIN)
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn check_votes(&self, keys: &[[u8; 2592]; 4], votes: &[u8]) -> io::Result<[usize; 3]> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid predecessor quorum");
        if votes.len() != 3 * VOTE_BYTES {
            return Err(invalid());
        }
        let mut seats = [0; 3];
        for (i, vote) in votes.chunks_exact(VOTE_BYTES).enumerate() {
            let seat = usize::from(vote[0]);
            if i > 0 && seat <= seats[i - 1] {
                return Err(invalid());
            }
            self.verify_vote(keys, seat, vote)?;
            seats[i] = seat;
        }
        Ok(seats)
    }

    pub fn verify_packet(&self, opening: &ScheduleOpening, keys: &[[u8; 2592]; 4], packet: &[u8]) -> io::Result<[usize; 3]> {
        if packet.len() != CERTIFICATE_BYTES || !packet.starts_with(TAG) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid successor certificate framing"));
        }
        let (encoded, votes) = packet[TAG.len()..].split_at(OPENING_BYTES);
        if self.schedule != opening.commitment() || encoded != borsh::to_vec(opening)?.as_slice() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "successor certificate schedule mismatch"));
        }
        self.check_votes(keys, votes)
    }

    /// Construct the canonical quorum available locally. An absent or invalid
    /// fourth ballot cannot withhold a certificate signed by the other three.
    pub fn packet_from_votes(
        &self,
        opening: &ScheduleOpening,
        keys: &[[u8; 2592]; 4],
        votes: [Option<&[u8]>; 4],
    ) -> io::Result<Option<Vec<u8>>> {
        if opening.commitment() != self.schedule {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "incorrect successor schedule opening"));
        }
        let mut packet = Vec::with_capacity(CERTIFICATE_BYTES);
        packet.extend_from_slice(TAG);
        borsh::to_writer(&mut packet, opening)?;
        for (seat, vote) in votes.into_iter().enumerate() {
            if let Some(vote) = vote
                && self.verify_vote(keys, seat, vote).is_ok()
            {
                packet.extend_from_slice(vote);
                if packet.len() == CERTIFICATE_BYTES {
                    return Ok(Some(packet));
                }
            }
        }
        Ok(None)
    }

    pub fn assemble(
        params: &Params,
        state: &PalwChainStateV2,
        opening: &ScheduleOpening,
        mut votes: [&[u8]; 3],
    ) -> io::Result<Vec<u8>> {
        let (statement, source) = Self::selected(params, state, opening)?;
        if votes.iter().any(|v| v.len() != VOTE_BYTES) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "incorrect predecessor vote length"));
        }
        votes.sort_unstable_by_key(|v| v[0]);
        let mut packet = Vec::with_capacity(CERTIFICATE_BYTES);
        packet.extend_from_slice(TAG);
        borsh::to_writer(&mut packet, opening)?;
        for vote in votes {
            packet.extend_from_slice(vote);
        }
        statement.check_votes(&source.keys, &packet[TAG.len() + OPENING_BYTES..])?;
        Ok(packet)
    }
}

#[derive(Clone)]
pub struct Verified {
    pub(crate) certificate: Vec<u8>,
    pub(crate) restart: Option<(Hash64, super::restart::ledger::Record)>,
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) parent_assignment: Hash64,
    pub(crate) parent_authority: Hash64,
    pub(crate) assignment: Hash64,
    pub(crate) id: Hash64,
}

impl Verified {
    pub fn successor_authority(&self) -> Hash64 {
        self.id
    }

    pub fn at_parent(
        params: &Params,
        state: &PalwChainStateV2,
        block: Hash64,
        parent: Hash64,
        blue: u64,
        daa: u64,
        payload: &[u8],
        mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Option<Self>> {
        if state.last_point().is_none_or(|p| p.block != parent)
            || !params.palw_tb1_common_roles_active_at(daa)
            || payload.len() != CERTIFICATE_BYTES
            || !payload.starts_with(TAG)
        {
            return Ok(None);
        }
        let (opening, votes) = payload[TAG.len()..].split_at(OPENING_BYTES);
        let Ok(opening) = borsh::from_slice::<ScheduleOpening>(opening) else { return Ok(None) };
        let (statement, source) = Statement::selected(params, state, &opening)?;
        if !(source.plan.rounds[2].release_from_daa..statement.deadline_exclusive_daa).contains(&daa)
            || !state.tb1_split_permits(
                source.assignment,
                RecoveryPurpose::Role,
                crate::palw_tb1::split_windows::Service::Handover,
                daa,
            )?
            || state.tb1_cohort_successor(statement.parent_authority)?.is_some()
            || state.tb1_cohort_authority(statement.freeze)?.is_some()
        {
            return Ok(None);
        }
        let signers = statement.check_votes(&source.keys, votes)?;
        for seat in signers {
            if !state.tb1_mining_duty_backed(source.assignment, seat, daa, &mut unspent).map_err(io::Error::other)? {
                return Ok(None);
            }
        }
        if !statement.successor_ready(params, state, &opening, blue, daa, unspent)? {
            return Ok(None);
        }
        Ok(Some(Self {
            block,
            parent,
            certificate: [statement.message().as_slice(), payload].concat(),
            restart: super::restart::ledger::Record::authorize(params, state, &statement, block, daa, signers)?,
            parent_assignment: source.assignment,
            parent_authority: statement.parent_authority,
            assignment: statement.freeze,
            id: statement.id(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn selected_keys_and_role_result_bind_one_successor_independently_of_quorum() {
        let h = Hash64::from_u64_word;
        let opening: ScheduleOpening = borsh::from_slice(&[0; OPENING_BYTES]).unwrap();
        let mut statement = Statement {
            genesis: h(1),
            policy: h(2),
            parent_authority: h(3),
            parent_assignment: h(4),
            role_round: h(5),
            freeze: h(6),
            role_result: h(7),
            generation: 2,
            key_commitments: [h(8), h(9), h(10), h(11)],
            plan: h(12),
            schedule: opening.commitment(),
            deadline_exclusive_daa: 17,
        };
        let id = statement.id();
        let keys = [4, 5, 6, 7].map(|s| ml_dsa_87::generate_key_pair([s; 32]));
        let public = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        let votes: [Vec<u8>; 4] = std::array::from_fn(|i| {
            let mut vote = vec![i as u8];
            vote.extend_from_slice(ml_dsa_87::sign(&keys[i].signing_key, &statement.message(), DOMAIN, [0; 32]).unwrap().as_slice());
            vote
        });
        let selected = |seats: [usize; 3]| seats.map(|i| votes[i].as_slice()).concat();
        assert_eq!(CERTIFICATE_BYTES, 14_292);
        for seats in [[0, 1, 2], [0, 2, 3]] {
            assert_eq!(statement.check_votes(&public, &selected(seats)).unwrap(), seats);
            assert_eq!(statement.id(), id);
        }
        assert!(statement.check_votes(&public, &selected([0, 0, 1])).is_err());
        assert!(statement.check_votes(&public, &selected([3, 2, 1])).is_err());
        let mut available = votes.each_ref().map(|vote| Some(vote.as_slice()));
        available[0] = Some(votes[1].as_slice());
        let packet = statement.packet_from_votes(&opening, &public, available).unwrap().unwrap();
        assert_eq!(packet.len(), CERTIFICATE_BYTES);
        assert_eq!(statement.verify_packet(&opening, &public, &packet).unwrap(), [1, 2, 3]);
        assert_eq!(&packet[TAG.len() + OPENING_BYTES..], selected([1, 2, 3]).as_slice());
        let mut retained = [statement.message(), packet.clone()].concat();
        assert_eq!(statement.verify_retained(&opening, &public, &retained).unwrap(), [1, 2, 3]);
        retained[0] ^= 1;
        assert!(statement.verify_retained(&opening, &public, &retained).is_err());
        retained[0] ^= 1;
        retained.pop();
        assert!(statement.verify_retained(&opening, &public, &retained).is_err());
        available[1] = None;
        assert!(statement.packet_from_votes(&opening, &public, available).unwrap().is_none());
        let mut other_schedule = opening.clone();
        other_schedule.daa_stride += 1;
        assert!(statement.packet_from_votes(&other_schedule, &public, available).is_err());
        let first = selected([0, 1, 2]);
        assert!(statement.check_votes(&public, &first[..first.len() - 1]).is_err());
        statement.key_commitments.swap(1, 2);
        assert_ne!(statement.id(), id);
        assert!(statement.check_votes(&public, &first).is_err());
        statement.key_commitments.swap(1, 2);
        statement.role_result = h(14);
        assert!(statement.check_votes(&public, &first).is_err());
    }
}
