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
        if !(4..=64).contains(&n) || (n - 1) % 3 != 0 {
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
        if !(self.opens_daa..=self.expires_daa).contains(&accepting_daa) {
            return Err(Rejection::OutsideVotingWindow);
        }
        if self.activation_daa <= accepting_daa || self.activation_daa - accepting_daa < self.minimum_notice {
            return Err(Rejection::ActivationWindowMissed);
        }
        let (digest, domain, policy) = self.transcript()?;
        let n = self.roster.len();
        if votes.len() < 2 * ((n - 1) / 3) + 1 {
            return Err(Rejection::InsufficientQuorum);
        }
        let len = match policy {
            SignaturePolicy::Both => SIGNATURE_PAIR_BYTES,
            SignaturePolicy::SlhDsaShake256s => slh::SIG_LEN,
            SignaturePolicy::MlDsa87 => return Err(Rejection::Halted),
        };
        if votes.len() > n
            || votes.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || votes.iter().any(|(i, sig)| usize::from(*i) >= n || sig.len() != len)
        {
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
        if !(4..=64).contains(&n) || (n - 1) % 3 != 0 || ctx.roster.iter().any(|s| s.keys.len() != slh::PK_LEN) {
            return Err(Rejection::InvalidRoster);
        }
        let mut bytes = Vec::new();
        for id in [
            ctx.network, ctx.genesis, ctx.prior_policy, self.restrictions,
            self.frozen_policy, self.successor_policy, self.successor_descriptor,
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

#[cfg(test)]
mod tests;
