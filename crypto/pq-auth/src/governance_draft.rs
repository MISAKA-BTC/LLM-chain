//! RFC-0001 §11 initial governance authority. Draft transcripts only, no wire
//! tags, production activation, or reinterpretation of LMCFRZ01.
//!
//! The caller constructs the entire decision from a frozen, authenticated
//! selected-parent snapshot, never from certificate-supplied keys or policy.
//! Enrollment must already have checked possession and key independence.
//! The caller owns proposal validation (including deployed descriptors, resource
//! limits and plan permissions), one-time acceptance, and the durable conflict
//! journal. A verified YES quorum alone does not activate a policy.
use crate::{
    SignaturePolicy,
    account::{KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES},
    verify,
};
use fips205::slh_dsa_shake_256s as slh;
use kaspa_hashes::{Hash64, blake2b_512_keyed};
use std::collections::BTreeSet;

mod checkpoint;
pub mod recovery_v2;
pub mod transport;
pub use checkpoint::VoteReservation;

const UPDATE: &[u8] = b"MISAKA/draft/crypto/update/yes";
const FREEZE: &[u8] = b"MISAKA/draft/crypto/freeze/yes";
const ACTIVATE: &[u8] = b"MISAKA/draft/crypto/recovery-activate/yes";

#[derive(Clone, Copy)]
pub struct Seat<'a> {
    pub id: Hash64,
    pub operator: Hash64,
    /// Ordered ML || SLH for normal governance. Only the pre-enrolled SLH
    /// public key for the independent recovery roster.
    pub keys: &'a [u8],
}

/// Only the initial pair and the pre-authorized ML failure are supported.
/// A stopped required suite closes ordinary governance. No plan, unavailable
/// recovery credentials, or an unsupported successor must select Halted.
#[derive(Clone, Copy)]
pub enum Authority {
    ActiveDual {
        next_policy: Hash64,
        descriptor: Hash64,
    },
    FreezeMlDsa87 {
        plan: Hash64,
    },
    /// Read all fields from the previously authorized plan and accepted freeze.
    ActivateRecovery {
        plan: Hash64,
        freeze_decision: Hash64,
        successor_policy: Hash64,
        successor_descriptor: Hash64,
    },
    Halted,
}

#[derive(Clone, Copy)]
pub struct FrozenDecision<'a> {
    pub network: Hash64,
    pub genesis: Hash64,
    pub parent: Hash64,
    pub prerequisite_state: Hash64,
    pub prior_policy: Hash64,
    pub generation: u64,
    pub roster_generation: u64,
    pub roster: &'a [Seat<'a>],
    /// Immutable payload commitment including migration and resource policy.
    /// Excludes signatures, certificates and resulting ledger state.
    pub proposal: Hash64,
    pub opens_daa: u64,
    pub expires_daa: u64,
    pub activation_daa: u64,
    pub minimum_notice: u64,
    pub authority: Authority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Halted,
    InvalidRoster,
    InvalidGeneration,
    OutsideVotingWindow,
    ActivationWindowMissed,
    InsufficientQuorum,
    InvalidVotes,
    InvalidSignature,
    WrongRecoveryContext,
    WrongBatch,
    InsufficientReservation,
    IncompleteBatch,
    InvalidCheckpoint,
    ReservationExpired,
}

fn signature_len(policy: SignaturePolicy) -> Result<usize, Rejection> {
    match policy {
        SignaturePolicy::Both => Ok(SIGNATURE_PAIR_BYTES),
        SignaturePolicy::SlhDsaShake256s => Ok(slh::SIG_LEN),
        SignaturePolicy::MlDsa87 => Err(Rejection::Halted),
    }
}

/// Only called with the authenticated roster size checked by transcript().
fn check_indices<T>(n: usize, rows: &[(u8, T)]) -> Result<(), Rejection> {
    if rows.len() < 2 * ((n - 1) / 3) + 1 {
        return Err(Rejection::InsufficientQuorum);
    }
    if rows.len() > n || rows.windows(2).any(|pair| pair[0].0 >= pair[1].0) || rows.iter().any(|(i, _)| usize::from(*i) >= n) {
        return Err(Rejection::InvalidVotes);
    }
    Ok(())
}

impl FrozenDecision<'_> {
    /// Draft signing digest and context. The YES domain and fixed layout
    /// distinguish each operation from NO votes and model ballots.
    pub fn transcript(&self) -> Result<(Hash64, &'static [u8], SignaturePolicy), Rejection> {
        let mut body = Vec::new();
        let mut append = |hash: Hash64| body.extend_from_slice(hash.as_byte_slice());
        for hash in [self.network, self.genesis, self.parent, self.prerequisite_state, self.prior_policy, self.proposal] {
            append(hash);
        }
        let (domain, policy, key_len) = match self.authority {
            Authority::ActiveDual { next_policy, descriptor } => {
                append(next_policy);
                append(descriptor);
                (UPDATE, SignaturePolicy::Both, KEY_PAIR_BYTES)
            }
            Authority::FreezeMlDsa87 { plan } => {
                append(plan);
                (FREEZE, SignaturePolicy::SlhDsaShake256s, slh::PK_LEN)
            }
            Authority::ActivateRecovery { plan, freeze_decision, successor_policy, successor_descriptor } => {
                for hash in [plan, freeze_decision, successor_policy, successor_descriptor] {
                    append(hash);
                }
                (ACTIVATE, SignaturePolicy::SlhDsaShake256s, slh::PK_LEN)
            }
            Authority::Halted => return Err(Rejection::Halted),
        };
        let n = self.roster.len();
        // Same seat bound as the existing freeze verifier.
        if !(4..=64).contains(&n) || !(n - 1).is_multiple_of(3) {
            return Err(Rejection::InvalidRoster);
        }
        let next = self.generation.checked_add(1).ok_or(Rejection::InvalidGeneration)?;
        for value in [
            self.generation,
            next,
            self.roster_generation,
            self.opens_daa,
            self.expires_daa,
            self.activation_daa,
            self.minimum_notice,
            n as u64,
        ] {
            body.extend_from_slice(&value.to_be_bytes());
        }
        let mut seats = BTreeSet::new();
        let mut operators = BTreeSet::new();
        let mut ml = BTreeSet::new();
        let mut slh = BTreeSet::new();
        for seat in self.roster {
            if seat.keys.len() != key_len || !seats.insert(seat.id) || !operators.insert(seat.operator) {
                return Err(Rejection::InvalidRoster);
            }
            let (first, second) = seat.keys.split_at(key_len - slh::PK_LEN);
            if (!first.is_empty() && (first.iter().all(|&b| b == 0) || !ml.insert(first)))
                || second.iter().all(|&b| b == 0)
                || !slh.insert(second)
            {
                return Err(Rejection::InvalidRoster);
            }
            body.extend_from_slice(seat.id.as_byte_slice());
            body.extend_from_slice(seat.operator.as_byte_slice());
            body.extend_from_slice(seat.keys);
        }
        Ok((blake2b_512_keyed(domain, &body), domain, policy))
    }

    fn check_window(&self, accepting_daa: u64) -> Result<(), Rejection> {
        if !(self.opens_daa..=self.expires_daa).contains(&accepting_daa) {
            return Err(Rejection::OutsideVotingWindow);
        }
        if self.activation_daa <= accepting_daa || self.activation_daa - accepting_daa < self.minimum_notice {
            return Err(Rejection::ActivationWindowMissed);
        }
        Ok(())
    }

    /// Recovery has no public generic quorum-only entry point.
    pub fn verify_update(&self, accepting_daa: u64, votes: &[(u8, &[u8])]) -> Result<(), Rejection> {
        match self.authority {
            Authority::ActiveDual { next_policy, descriptor }
                if next_policy != self.prior_policy && next_policy != Hash64::default() && descriptor != Hash64::default() =>
            {
                self.verify_yes(accepting_daa, votes)
            }
            Authority::Halted => Err(Rejection::Halted),
            _ => Err(Rejection::WrongRecoveryContext),
        }
    }

    /// Only votes are untrusted. Use the accepting header's DAA. Indices
    /// refer to the frozen order. Each ordinary vote contains both signatures.
    fn verify_yes(&self, accepting_daa: u64, votes: &[(u8, &[u8])]) -> Result<(), Rejection> {
        self.check_window(accepting_daa)?;
        let (digest, domain, policy) = self.transcript()?;
        check_indices(self.roster.len(), votes)?;
        let len = signature_len(policy)?;
        if votes.iter().any(|(_, sig)| sig.len() != len) {
            return Err(Rejection::InvalidVotes);
        }
        for &(index, signature) in votes {
            if !verify(policy, self.roster[usize::from(index)].keys, signature, digest.as_byte_slice(), domain) {
                return Err(Rejection::InvalidSignature);
            }
        }
        Ok(())
    }
}

/// Resolved from the authorized plan before ML is stopped, never from votes.
/// These are commitments, not suite IDs or permission to load arbitrary code.
#[derive(Clone, Copy)]
pub struct EmergencyPlan {
    /// Independently pinned transport, spending limits and permitted uses.
    pub restrictions: Hash64,
    pub frozen_policy: Hash64,
    pub successor_policy: Hash64,
    pub successor_descriptor: Hash64,
    pub minimum_notice: u64,
}

/// Temporary evidence of a valid freeze quorum. This is not ledger acceptance.
/// The selected parent must also contain the same decision when the next
/// certificate is checked. No method here can change assets or fork choice.
pub struct VerifiedFreeze<'a> {
    decision: FrozenDecision<'a>,
    id: Hash64,
    plan: EmergencyPlan,
}

impl EmergencyPlan {
    /// Compute at enrollment. Exclude the later proposal, branch and voting
    /// window: those are bound separately by the signed freeze transcript.
    pub fn commitment(&self, ctx: &FrozenDecision<'_>) -> Result<Hash64, Rejection> {
        let n = ctx.roster.len();
        if !(4..=64).contains(&n) || !(n - 1).is_multiple_of(3) || ctx.roster.iter().any(|s| s.keys.len() != slh::PK_LEN) {
            return Err(Rejection::InvalidRoster);
        }
        let mut bytes = Vec::new();
        for id in [
            ctx.network,
            ctx.genesis,
            ctx.prior_policy,
            self.restrictions,
            self.frozen_policy,
            self.successor_policy,
            self.successor_descriptor,
        ] {
            if id == Hash64::default() {
                return Err(Rejection::WrongRecoveryContext);
            }
            bytes.extend_from_slice(id.as_byte_slice());
        }
        for value in [ctx.generation, ctx.roster_generation, self.minimum_notice, n as u64] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        for seat in ctx.roster {
            bytes.extend_from_slice(seat.id.as_byte_slice());
            bytes.extend_from_slice(seat.operator.as_byte_slice());
            bytes.extend_from_slice(seat.keys);
        }
        Ok(blake2b_512_keyed(b"MISAKA/draft/crypto/recovery-plan", &bytes))
    }

    /// Obtain enrolled_plan from authenticated state before accepting votes.
    pub fn verify_freeze<'a>(
        self,
        enrolled_plan: Hash64,
        decision: FrozenDecision<'a>,
        daa: u64,
        votes: &[(u8, &[u8])],
    ) -> Result<VerifiedFreeze<'a>, Rejection> {
        if !matches!(decision.authority, Authority::FreezeMlDsa87 { plan } if plan == enrolled_plan)
            || self.commitment(&decision)? != enrolled_plan
            || self.frozen_policy == self.successor_policy
            || [self.frozen_policy, self.successor_policy].contains(&decision.prior_policy)
            || decision.minimum_notice < self.minimum_notice
        {
            return Err(Rejection::WrongRecoveryContext);
        }
        decision.verify_yes(daa, votes)?;
        let id = decision.transcript()?.0;
        Ok(VerifiedFreeze { decision, id, plan: self })
    }
}

impl VerifiedFreeze<'_> {
    /// `selected_freeze` comes from reversible state at the authenticated
    /// parent. Never accept the certificate's own reference as that input.
    pub fn verify_successor(
        &self,
        selected_freeze: Option<Hash64>,
        next: &FrozenDecision<'_>,
        daa: u64,
        votes: &[(u8, &[u8])],
    ) -> Result<(), Rejection> {
        let prior = self.decision;
        let Authority::ActivateRecovery { plan, freeze_decision, successor_policy, successor_descriptor } = next.authority else {
            return Err(Rejection::WrongRecoveryContext);
        };
        if selected_freeze != Some(self.id)
            || freeze_decision != self.id
            || plan != self.plan.commitment(&prior)?
            || successor_policy != self.plan.successor_policy
            || successor_descriptor != self.plan.successor_descriptor
            || next.prior_policy != self.plan.frozen_policy
            || next.generation != prior.generation.checked_add(1).ok_or(Rejection::InvalidGeneration)?
            || next.network != prior.network
            || next.genesis != prior.genesis
            || next.opens_daa < prior.activation_daa
            || next.minimum_notice < self.plan.minimum_notice
            || next.parent == prior.parent
            || next.prerequisite_state == prior.prerequisite_state
            || next.roster_generation != prior.roster_generation
            || next.roster.len() != prior.roster.len()
            || !next.roster.iter().zip(prior.roster).all(|(a, b)| (a.id, a.operator, a.keys) == (b.id, b.operator, b.keys))
        {
            return Err(Rejection::WrongRecoveryContext);
        }
        next.verify_yes(daa, votes)
    }
}

/// Transport metadata for votes already received, never an assignment of
/// required voters before a ballot. Any canonical quorum can be packaged.
/// This draft defines no wire encoding and carries no authority of its own.
pub struct VoteManifest {
    decision: Hash64,
    rows: Vec<(u8, Hash64)>,
    id: Hash64,
}

fn signature_id(bytes: &[u8]) -> Hash64 {
    blake2b_512_keyed(b"MISAKA/draft/crypto/seat-signature", bytes)
}

impl VoteManifest {
    pub fn from_votes(decision: &FrozenDecision<'_>, votes: &[(u8, &[u8])]) -> Result<Self, Rejection> {
        let (digest, _, policy) = decision.transcript()?;
        check_indices(decision.roster.len(), votes)?;
        let len = signature_len(policy)?;
        if votes.iter().any(|(_, sig)| sig.len() != len) {
            return Err(Rejection::InvalidVotes);
        }
        let rows = votes.iter().map(|&(index, sig)| (index, signature_id(sig))).collect();
        Ok(Self::new(digest, rows))
    }

    fn new(decision: Hash64, rows: Vec<(u8, Hash64)>) -> Self {
        let mut bytes = decision.as_byte_slice().to_vec();
        bytes.push(rows.len() as u8);
        for (index, hash) in &rows {
            bytes.push(*index);
            bytes.extend_from_slice(hash.as_byte_slice());
        }
        let id = blake2b_512_keyed(b"MISAKA/draft/crypto/vote-batch", &bytes);
        Self { decision, rows, id }
    }

    pub fn id(&self) -> Hash64 {
        self.id
    }

    pub fn rows(&self) -> &[(u8, Hash64)] {
        &self.rows
    }
}

/// One bounded in-memory reassembly. Global reservations, ingress limits,
/// persistence and releasing expired batches belong to the transport layer.
/// Receipt of a seat (including the last one) never authorizes a decision.
pub struct VoteBatch<'a> {
    context: FrozenDecision<'a>,
    manifest: VoteManifest,
    parts: Vec<Option<Box<[u8]>>>,
    reservation: Option<VoteReservation>,
    len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receipt {
    Stored,
    Replay,
}

impl<'a> VoteBatch<'a> {
    /// The reservation covers signature bytes only. Bound metadata by the
    /// frozen roster before copying any untrusted rows.
    pub fn open(
        context: FrozenDecision<'a>,
        daa: u64,
        batch_id: Hash64,
        rows: &[(u8, Hash64)],
        reserved_signature_bytes: usize,
    ) -> Result<Self, Rejection> {
        context.check_window(daa)?;
        let (digest, _, policy) = context.transcript()?;
        check_indices(context.roster.len(), rows)?;
        let len = signature_len(policy)?;
        if rows.len() > reserved_signature_bytes / len {
            return Err(Rejection::InsufficientReservation);
        }
        let manifest = VoteManifest::new(digest, rows.to_vec());
        if manifest.id != batch_id {
            return Err(Rejection::WrongBatch);
        }
        Ok(Self { context, manifest, parts: vec![None; rows.len()], reservation: None, len })
    }

    pub fn receive(&mut self, daa: u64, batch_id: Hash64, seat: u8, signature: &[u8]) -> Result<Receipt, Rejection> {
        self.context.check_window(daa)?;
        self.check_reservation(daa)?;
        if batch_id != self.manifest.id {
            return Err(Rejection::WrongBatch);
        }
        let i = self.manifest.rows.binary_search_by_key(&seat, |row| row.0).map_err(|_| Rejection::InvalidVotes)?;
        if signature.len() != self.len {
            return Err(Rejection::InvalidVotes);
        }
        if let Some(stored) = &self.parts[i] {
            return if stored.as_ref() == signature { Ok(Receipt::Replay) } else { Err(Rejection::WrongBatch) };
        }
        if signature_id(signature) != self.manifest.rows[i].1 {
            return Err(Rejection::WrongBatch);
        }
        self.parts[i] = Some(signature.into());
        Ok(Receipt::Stored)
    }

    /// Re-resolve the decision at the selected parent before finishing. The
    /// transport digest only detects mixing. Always verify every signature
    /// through the operation-specific entry point, including any above q.
    fn votes(&self, current: &FrozenDecision<'_>, daa: u64) -> Result<Vec<(u8, &[u8])>, Rejection> {
        current.check_window(daa)?;
        self.check_reservation(daa)?;
        if current.transcript()?.0 != self.manifest.decision {
            return Err(Rejection::WrongBatch);
        }
        self.manifest
            .rows
            .iter()
            .zip(&self.parts)
            .map(|(&(seat, _), part)| Ok((seat, part.as_deref().ok_or(Rejection::IncompleteBatch)?)))
            .collect()
    }

    pub fn verify_update(&self, current: &FrozenDecision<'_>, daa: u64) -> Result<(), Rejection> {
        current.verify_update(daa, &self.votes(current, daa)?)
    }

    pub fn verify_freeze<'b>(
        &self,
        current: FrozenDecision<'b>,
        daa: u64,
        plan: EmergencyPlan,
        enrolled_plan: Hash64,
    ) -> Result<VerifiedFreeze<'b>, Rejection> {
        plan.verify_freeze(enrolled_plan, current, daa, &self.votes(&current, daa)?)
    }

    pub fn verify_successor(
        &self,
        current: &FrozenDecision<'_>,
        daa: u64,
        freeze: &VerifiedFreeze<'_>,
        selected_freeze: Option<Hash64>,
    ) -> Result<(), Rejection> {
        freeze.verify_successor(selected_freeze, current, daa, &self.votes(current, daa)?)
    }
}

#[cfg(test)]
mod tests;
