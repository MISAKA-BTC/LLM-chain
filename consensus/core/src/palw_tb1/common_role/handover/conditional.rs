//! RFC-0006 §9.7. Certify the selection procedure before successor registration.
//! This packet carries no proposed roster, deadlines, or payment instructions.
//! Both the signer and the receiver reconstruct the statement from selected data.
//! A retained certificate alone never admits a successor or starts a job.
use super::{
    authorization::VOTE_BYTES,
    digest,
    restart::succession::{Transition, election::Purpose},
};
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        common_role::promotion::{Position, Roster, Window},
        qualification::Tb1Roster,
        rebootstrap::RecoveryPurpose,
        signatures,
        split_windows::Service,
        vss_public::successor_ready::CommonVssEpoch,
    },
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

// Candidate encoding only. No network Fence is implied by this tag.
pub const TAG: &[u8; 8] = b"TB1CHP01";
pub const DOMAIN: &[u8] = b"MISAKA/TB1/common-duty/conditional-handover/v1";
const HEADER_BYTES: usize = TAG.len() + 64;
pub const CERTIFICATE_BYTES: usize = HEADER_BYTES + 3 * VOTE_BYTES;
type Keys = [[u8; MLDSA87_PUBKEY_LEN]; 4];

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Statement {
    /// Remains the original transition even for the recovery committee's one handover.
    pub transition: Transition,
    pub rules: Hash64,
    pub parent_authority: Hash64,
    pub parent_assignment: Hash64,
    pub role_round: Hash64,
    pub freeze: Hash64,
    pub role_result: Hash64,
    /// All candidates in final rank order, key bindings and registration windows.
    pub ranking: Hash64,
    /// Selected contract for vacancy evidence, promotion, start, relay and late start.
    pub schedule: Hash64,
    /// Selected collateral, fee grants and stage reservations, including alternates.
    pub reservations: Hash64,
    pub certification: Window,
}

impl Statement {
    /// The caller supplies authenticated ROLE and contract data, never values
    /// from the ballot. No finalized seats or successor keys are looked up here.
    #[allow(clippy::too_many_arguments)]
    pub fn from_selected(
        transition: Transition,
        rules: Hash64,
        parent_authority: Hash64,
        parent_assignment: Hash64,
        role_result: Hash64,
        roster: &Roster,
        ranked_keys: &[Hash64],
        schedule: Hash64,
        reservations: Hash64,
        certification: Window,
    ) -> io::Result<Self> {
        let statement = Self {
            transition,
            rules,
            parent_authority,
            parent_assignment,
            role_round: roster.round,
            freeze: roster.freeze,
            role_result,
            ranking: roster.commitment(ranked_keys).map_err(invalid)?,
            schedule,
            reservations,
            certification,
        };
        statement.validate()?;
        Ok(statement)
    }

    fn validate(&self) -> io::Result<()> {
        if self.transition.generation == 0
            || !self.certification.contains(self.certification.open)
            || [
                self.transition.network,
                self.transition.genesis,
                self.transition.predecessor,
                self.rules,
                self.parent_authority,
                self.parent_assignment,
                self.role_round,
                self.freeze,
                self.role_result,
                self.ranking,
                self.schedule,
                self.reservations,
            ]
            .contains(&Hash64::default())
        {
            return Err(invalid("incomplete conditional handover contract"));
        }
        Ok(())
    }

    pub fn message(&self) -> Vec<u8> {
        let mut message = TAG.to_vec();
        self.serialize(&mut message).expect("fixed conditional handover statement");
        message
    }

    /// The same plan has the same ID regardless of which three signers are online.
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/common-duty/conditional-plan/v1", &self.message())
    }

    fn check_keys(&self, keys: &Keys) -> io::Result<()> {
        self.validate()?;
        for (index, key) in keys.iter().enumerate() {
            if key == &[0; MLDSA87_PUBKEY_LEN] || keys[..index].contains(key) {
                return Err(invalid("missing or repeated conditional predecessor key"));
            }
        }
        Ok(())
    }

    /// Reserve using the non-rollback journal for this signer. Never partition
    /// the journal by branch, observed tip, ranking, packet or quorum.
    pub fn reserve_vote(
        &self,
        keys: &Keys,
        seat: usize,
        at: Position,
        persist_once: impl FnOnce(Hash64, Hash64) -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        self.check_keys(keys)?;
        if seat >= keys.len() || !self.certification.contains(at) {
            return Err(invalid("conditional predecessor outside authority"));
        }
        persist_once(self.transition.key(), self.id())?;
        Ok(self.message())
    }

    fn check_vote(keys: &Keys, seat: usize, vote: &[u8], message: &[u8]) -> io::Result<()> {
        let Some(key) = keys.get(seat) else { return Err(invalid("unknown conditional predecessor seat")) };
        if vote.len() != VOTE_BYTES
            || usize::from(vote[0]) != seat
            || !signatures::verify(&MLDSA87VerificationKey::new(*key), &vote[1..], message, DOMAIN)
        {
            return Err(invalid("invalid conditional predecessor ballot"));
        }
        Ok(())
    }

    pub fn verify_vote(&self, keys: &Keys, seat: usize, vote: &[u8]) -> io::Result<()> {
        self.check_keys(keys)?;
        Self::check_vote(keys, seat, vote, &self.message())
    }

    /// A missing or invalid fourth ballot cannot prevent collection.
    pub fn packet_from_votes(&self, keys: &Keys, votes: [Option<&[u8]>; 4]) -> io::Result<Option<Vec<u8>>> {
        self.check_keys(keys)?;
        let message = self.message();
        let mut packet = Vec::with_capacity(CERTIFICATE_BYTES);
        packet.extend_from_slice(TAG);
        packet.extend_from_slice(self.id().as_byte_slice());
        for (seat, vote) in votes.into_iter().enumerate() {
            if let Some(vote) = vote
                && Self::check_vote(keys, seat, vote, &message).is_ok()
            {
                packet.extend_from_slice(vote);
                if packet.len() == CERTIFICATE_BYTES {
                    return Ok(Some(packet));
                }
            }
        }
        Ok(None)
    }

    pub fn verify_packet(&self, keys: &Keys, packet: &[u8]) -> io::Result<[usize; 3]> {
        self.check_keys(keys)?;
        if packet.len() != CERTIFICATE_BYTES
            || !packet.starts_with(TAG)
            || &packet[TAG.len()..HEADER_BYTES] != self.id().as_byte_slice()
        {
            return Err(invalid("conditional handover framing or plan mismatch"));
        }
        let message = self.message();
        let mut seats = [0; 3];
        for (index, vote) in packet[HEADER_BYTES..].chunks_exact(VOTE_BYTES).enumerate() {
            let seat = usize::from(vote[0]);
            if index > 0 && seat <= seats[index - 1] {
                return Err(invalid("duplicate or unordered conditional predecessor ballots"));
            }
            Self::check_vote(keys, seat, vote, &message)?;
            seats[index] = seat;
        }
        Ok(seats)
    }
}

/// Selected receipt, separate from both the original HCR01 certificate and
/// the start/consumption record. Fixed-size storage also bounds IBD decoding.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Accepted {
    pub block: Hash64,
    pub parent: Hash64,
    pub at: Position,
    pub statement: Statement,
    packet: Box<[u8; CERTIFICATE_BYTES]>,
}

impl Accepted {
    /// Verify the original receipt even when the predecessor has since retired.
    /// Reconstruct 'selected' and the keys independently at the recorded parent.
    pub fn verify(&self, selected: &Statement, keys: &Keys) -> io::Result<[usize; 3]> {
        if self.statement != *selected
            || !selected.certification.contains(self.at)
            || self.block == self.parent
            || [self.block, self.parent].contains(&Hash64::default())
        {
            return Err(invalid("conditional certificate differs from selected history"));
        }
        selected.verify_packet(keys, self.packet.as_slice())
    }

    /// Called with the authenticated predecessor or recovery-only authority,
    /// the selected child clocks and the signers' original service lots.
    pub(crate) fn from_quorum(
        selected: &Statement,
        keys: &Keys,
        block: Hash64,
        parent: Hash64,
        at: Position,
        packet: &[u8],
        mut backed: impl FnMut(usize) -> io::Result<bool>,
    ) -> io::Result<Self> {
        if packet.len() != CERTIFICATE_BYTES {
            return Err(invalid("wrong conditional handover packet length"));
        }
        let receipt = Self {
            block,
            parent,
            at,
            statement: *selected,
            packet: Box::<[u8]>::from(packet).try_into().map_err(|_| invalid("wrong conditional handover size"))?,
        };
        for signer in receipt.verify(selected, keys)? {
            if !backed(signer)? {
                return Err(invalid("unfunded conditional predecessor ballot"));
            }
        }
        Ok(receipt)
    }

    /// Normal predecessor path. The selected transition writer additionally
    /// enforces its active contract, single certificate and reservation index.
    #[allow(clippy::too_many_arguments)]
    pub fn at_parent(
        params: &Params,
        state: &PalwChainStateV2,
        selected: &Statement,
        block: Hash64,
        parent: Hash64,
        at: Position,
        packet: &[u8],
        mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Self> {
        let transition = selected.transition;
        if !params.palw_tb1_common_roles_active_at(at.daa)
            || transition.genesis != params.genesis.hash
            || transition.network != Transition::network_id(params.net)
            || state.last_point().is_none_or(|p| p.block != parent || at.daa < p.daa_score || at.blue <= p.blue_score)
        {
            return Err(invalid("wrong conditional handover network, profile or selected parent"));
        }
        let source = CommonVssEpoch::from_state(state)?.ok_or_else(|| invalid("no conditional predecessor"))?;
        let policy = params
            .palw_tb1_stage_capacity_policy()
            .filter(|policy| policy.authenticated_handover)
            .ok_or_else(|| invalid("inactive authenticated predecessor policy"))?;
        let duty = state
            .tb1_common_service_duty(source.assignment)
            .map_err(io::Error::other)?
            .ok_or_else(|| invalid("missing conditional predecessor duty"))?;
        if source.capacity_policy != Some(policy.id())
            || source.assignment != transition.predecessor
            || source.assignment != selected.parent_assignment
            || selected.role_round != Purpose::Ordinary.round(transition, selected.rules, selected.parent_authority)
            || source.authority_id != Some(selected.parent_authority)
            || source.epoch_number.checked_add(1) != Some(transition.generation)
            || selected.certification.close.daa > duty.service_until_exclusive
            || state.tb1_cohort_successor(selected.parent_authority)?.is_some()
            || !state.tb1_split_permits(source.assignment, RecoveryPurpose::Role, Service::Handover, at.daa)?
        {
            return Err(invalid("inactive, conflicting or expired conditional predecessor"));
        }
        Self::from_quorum(selected, &source.keys, block, parent, at, packet, |seat| {
            state.tb1_mining_duty_backed(source.assignment, seat, at.daa, &mut unspent).map_err(io::Error::other)
        })
    }
}

/// Commitment to the full, ordered predecessor key set, including the
/// non-voting seat. Use the same roster encoding as ROLE qualification.
pub(crate) fn holder_root(keys: &Keys) -> io::Result<Hash64> {
    let public = keys.each_ref().map(|key| MLDSA87VerificationKey::new(*key));
    Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &public, f: 1 }
        .root()
        .map(Hash64::from_bytes)
        .map_err(|_| invalid("invalid conditional approval holder roster"))
}

/// Fixed-size, reversible ledger evidence. The expected statement and holder
/// root come from the authenticated pre-election contract or the selected
/// recovery committee. Neither is inferred from the current active cohort.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct StoredApproval {
    receipt: Accepted,
    keys: Box<Keys>,
}

impl StoredApproval {
    // Statement: 12 digests, generation and two 3-axis positions.
    // Receipt: block, parent, 3-axis acceptance point and original packet.
    pub const BYTES: usize = 12 * 64 + 7 * 8 + 2 * 64 + 3 * 8 + CERTIFICATE_BYTES + 4 * MLDSA87_PUBKEY_LEN;

    /// Save an admitted original. This does not replace at_parent or the
    /// corresponding recovery authority, funding and single-use checks.
    pub fn from_accepted(receipt: Accepted, keys: &Keys, holder_root: Hash64) -> io::Result<Self> {
        let row = Self { receipt, keys: Box::new(*keys) };
        row.check(&row.receipt.statement, holder_root)?;
        Ok(row)
    }

    fn check(&self, expected: &Statement, original_root: Hash64) -> io::Result<()> {
        if original_root == Hash64::default() || holder_root(self.keys())? != original_root {
            return Err(invalid("conditional approval differs from the original holder roster"));
        }
        self.receipt.verify(expected, self.keys())?;
        Ok(())
    }

    /// Recheck all three ballots and their authorization window at acceptance,
    /// even after retirement. The history reader also matches block, parent and
    /// clocks to its selected prefix before using this receipt for a start.
    pub fn reopen(&self, expected: &Statement, holder_root: Hash64) -> io::Result<Accepted> {
        self.check(expected, holder_root)?;
        Ok(self.receipt.clone())
    }

    pub fn block(&self) -> Hash64 {
        self.receipt.block
    }

    pub fn parent(&self) -> Hash64 {
        self.receipt.parent
    }

    pub fn at(&self) -> Position {
        self.receipt.at
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }
}

#[cfg(test)]
mod tests;
