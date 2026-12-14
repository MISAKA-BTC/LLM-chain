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

    /// Only votes are untrusted. Use the accepting header's DAA. Indices
    /// refer to the frozen order. Each ordinary vote contains both signatures.
    pub fn verify_yes(&self, accepting_daa: u64, votes: &[(u8, &[u8])]) -> Result<(), Rejection> {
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

#[cfg(test)]
mod tests;
