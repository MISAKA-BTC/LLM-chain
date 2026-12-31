//! Prospective, round-specific assignment lock. This is not ledger finality.
//! The native owner reconstructs the statement from accepted history before
//! verifying these signatures; no wire field can select a roster or deadline.
use super::{GateCHistory, GateCRound, commit, invalid};
use crate::{
    Hash64,
    palw_gc2::{CertificationSubject, WorkContext, attestation::FrozenSelection, draw::DrawPolicy, profile::Gc2Profile},
    palw_tb1::qualification::Tb1Qualification,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use std::io;

pub const FREEZE_CONSENT_TAG: &[u8; 8] = b"GC2FRZ01";
pub const FREEZE_CONSENT_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/TB1/freeze-consent/v1";
pub const FREEZE_CONSENT_VERSION: u16 = 1;
pub const FREEZE_STATEMENT_BYTES: usize = 2 + 13 * 64 + 2 * 8;
pub const FREEZE_VOTE_BYTES: usize = 1 + 4627;
pub const FREEZE_CONSENT_BYTES: usize = 8 + FREEZE_STATEMENT_BYTES + 3 * FREEZE_VOTE_BYTES;

/// Raw terms, never a capability. Each dealer explicitly consents to one
/// statement per (protocol_profile, round) in a durable one-shot journal.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct FreezeConsentStatement {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub dealer_profile: Hash64,
    pub round: Hash64,
    pub authorization: Hash64,
    pub preparation: Hash64,
    pub qualification: Hash64,
    pub original: Hash64,
    pub g14: Hash64,
    pub frozen_selection: Hash64,
    pub selection_policy: Hash64,
    pub close: Hash64,
    pub security_parent: Hash64,
    pub freeze_id: Hash64,
    pub release_from_daa: u64,
    pub deadline_exclusive_daa: u64,
}

pub struct FreezeConsentVote<'a> {
    pub seat: u8,
    pub signature: &'a [u8; 4627],
}

/// Only verifies the exact 3-of-4 signed statement. Native acceptance,
/// full-profile funding authority and branch/body authentication are still
/// mandatory before publication. This object has no Deserialize constructor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedFreezeConsent {
    statement: FreezeConsentStatement,
    packet_commitment: Hash64,
}
impl VerifiedFreezeConsent {
    pub fn statement(&self) -> &FreezeConsentStatement {
        &self.statement
    }
    pub fn packet_commitment(&self) -> Hash64 {
        self.packet_commitment
    }
}

impl FreezeConsentStatement {
    #[allow(clippy::too_many_arguments)]
    pub fn from_frozen(
        profile: Gc2Profile,
        round: &GateCRound,
        work: &WorkContext,
        subject: &CertificationSubject,
        selection: &FrozenSelection,
        policy: &DrawPolicy,
        history: GateCHistory,
        close: Hash64,
        parent: Hash64,
        qualified: &Tb1Qualification<'_>,
    ) -> io::Result<Self> {
        round.check_protocol_scope(profile, work)?;
        let source = round.prepared_source(qualified)?;
        if source != policy.gate_c
            || selection.subject_id != subject.subject_id().map_err(|_| invalid("invalid GC2 freeze subject"))?
            || selection.execution_context_id != work.execution_context_id().map_err(|_| invalid("invalid GC2 freeze context"))?
            || selection.selection_rule != policy.selection_rule().map_err(|_| invalid("invalid GC2 freeze policy"))?
        {
            return Err(invalid("GC2 freeze consent differs from original assignment"));
        }
        let statement = Self {
            version: FREEZE_CONSENT_VERSION,
            protocol_profile: profile.id(),
            dealer_profile: profile.dealer_id(),
            round: source.session,
            authorization: round.authorization,
            preparation: history.preparation,
            qualification: source.material,
            original: history.original,
            g14: history.g14,
            frozen_selection: selection.selection_id().map_err(|_| invalid("invalid GC2 frozen selection"))?,
            selection_policy: selection.selection_rule,
            close,
            security_parent: parent,
            freeze_id: Hash64::from_bytes(round.freeze_commitment(qualified, selection, history, parent)?.as_bytes()),
            release_from_daa: round.release_from_daa,
            deadline_exclusive_daa: round.deadline_exclusive_daa,
        };
        statement.validate()?;
        Ok(statement)
    }
    pub fn validate(&self) -> io::Result<()> {
        if self.version != FREEZE_CONSENT_VERSION
            || [
                self.protocol_profile,
                self.dealer_profile,
                self.round,
                self.authorization,
                self.preparation,
                self.qualification,
                self.original,
                self.g14,
                self.frozen_selection,
                self.selection_policy,
                self.close,
                self.security_parent,
                self.freeze_id,
            ]
            .contains(&Hash64::default())
            || self.close == self.security_parent
            || self.close == self.original
            || self.close == self.g14
            || self.release_from_daa == 0
            || self.deadline_exclusive_daa == u64::MAX
            || self.release_from_daa >= self.deadline_exclusive_daa
        {
            return Err(invalid("invalid GC2 freeze consent terms"));
        }
        Ok(())
    }
    pub fn message(&self) -> io::Result<Hash64> {
        self.validate()?;
        commit(FREEZE_CONSENT_DOMAIN, self)
    }
    /// Worker-side guard. A signature requested after the original close
    /// window is refused even if a different carrier would later be accepted.
    pub fn signing_message_at(&self, now_daa: u64) -> io::Result<Hash64> {
        if now_daa >= self.release_from_daa {
            return Err(invalid("GC2 freeze signing window has closed"));
        }
        self.message()
    }
    pub fn check_signature(&self, keys: &[[u8; 2592]; 4], vote: FreezeConsentVote<'_>) -> io::Result<()> {
        let key = keys.get(usize::from(vote.seat)).ok_or_else(|| invalid("invalid GC2 freeze seat"))?;
        ml_dsa_87::portable::verify(
            &MLDSA87VerificationKey::new(*key),
            self.message()?.as_byte_slice(),
            FREEZE_CONSENT_DOMAIN,
            &MLDSA87Signature::new(*vote.signature),
        )
        .map_err(|_| invalid("invalid GC2 freeze consent signature"))
    }
    /// Exact fixed encoding. The caller supplies exactly three independent
    /// roster seats; sorting only canonicalizes representation.
    pub fn encode_certificate(&self, keys: &[[u8; 2592]; 4], mut votes: [FreezeConsentVote<'_>; 3]) -> io::Result<Vec<u8>> {
        votes.sort_unstable_by_key(|v| v.seat);
        let mut out = Vec::new();
        out.try_reserve_exact(FREEZE_CONSENT_BYTES)
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 freeze packet allocation unavailable"))?;
        out.extend_from_slice(FREEZE_CONSENT_TAG);
        BorshSerialize::serialize(self, &mut out)?;
        for vote in votes {
            self.check_signature(keys, FreezeConsentVote { seat: vote.seat, signature: vote.signature })?;
            out.push(vote.seat);
            out.extend_from_slice(vote.signature);
        }
        self.verify_certificate(keys, &out)?;
        Ok(out)
    }
    /// No arrival DAA is used here: replay verifies the same original
    /// statement and signatures. The native owner checks acceptance positions.
    pub fn verify_certificate(&self, keys: &[[u8; 2592]; 4], frame: &[u8]) -> io::Result<VerifiedFreezeConsent> {
        self.validate()?;
        if frame.len() != FREEZE_CONSENT_BYTES
            || !frame.starts_with(FREEZE_CONSENT_TAG)
            || keys.iter().any(|k| *k == [0; 2592])
            || keys.iter().enumerate().any(|(i, k)| keys[..i].contains(k))
        {
            return Err(invalid("invalid GC2 freeze packet shape or roster"));
        }
        let encoded: Self = borsh::from_slice(&frame[8..8 + FREEZE_STATEMENT_BYTES])?;
        if &encoded != self {
            return Err(invalid("GC2 freeze packet changes native statement"));
        }
        let mut previous = None;
        for raw in frame[8 + FREEZE_STATEMENT_BYTES..].chunks_exact(FREEZE_VOTE_BYTES) {
            let seat = raw[0];
            if previous.is_some_and(|old| old >= seat) {
                return Err(invalid("GC2 freeze votes are not unique canonical seats"));
            }
            previous = Some(seat);
            self.check_signature(keys, FreezeConsentVote { seat, signature: raw[1..].try_into().unwrap() })?;
        }
        Ok(VerifiedFreezeConsent {
            statement: *self,
            packet_commitment: commit(b"MISAKA/PALW/GC2/TB1/freeze-consent-packet/v1", &frame)?,
        })
    }
}

crate::palw_native_resource_v1::native_struct!(FreezeConsentStatement; version, protocol_profile, dealer_profile, round,
    authorization, preparation, qualification, original, g14, frozen_selection, selection_policy, close, security_parent,
    freeze_id, release_from_daa, deadline_exclusive_daa);
crate::palw_native_resource_v1::wire::wire_struct!(FreezeConsentStatement; u16, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, u64, u64);

#[cfg(test)]
mod tests {
    use super::*;
    fn statement() -> FreezeConsentStatement {
        let h = Hash64::from_u64_word;
        FreezeConsentStatement {
            version: 1,
            protocol_profile: h(1),
            dealer_profile: h(2),
            round: h(3),
            authorization: h(4),
            preparation: h(5),
            qualification: h(6),
            original: h(7),
            g14: h(8),
            frozen_selection: h(9),
            selection_policy: h(10),
            close: h(11),
            security_parent: h(12),
            freeze_id: h(13),
            release_from_daa: 20,
            deadline_exclusive_daa: 40,
        }
    }
    #[test]
    fn exact_prospective_quorum_does_not_accept_old_signature_or_changed_assignment() {
        let s = statement();
        assert_eq!(borsh::to_vec(&s).unwrap().len(), FREEZE_STATEMENT_BYTES);
        assert_eq!(FREEZE_CONSENT_BYTES, 14742);
        let pairs: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 1; 32]));
        let keys = pairs.each_ref().map(|p| p.verification_key.as_slice().try_into().unwrap());
        let msg = s.signing_message_at(19).unwrap();
        assert!(s.signing_message_at(20).is_err());
        let sigs: [_; 3] = std::array::from_fn(|i| {
            ml_dsa_87::sign(&pairs[i].signing_key, msg.as_byte_slice(), FREEZE_CONSENT_DOMAIN, [i as u8 + 10; 32]).unwrap()
        });
        let votes = std::array::from_fn(|i| FreezeConsentVote { seat: i as u8, signature: sigs[i].as_slice().try_into().unwrap() });
        let packet = s.encode_certificate(&keys, votes).unwrap();
        let verified = s.verify_certificate(&keys, &packet).unwrap();
        assert_eq!(verified.statement(), &s);
        let mut changed = s;
        changed.frozen_selection = Hash64::from_u64_word(50);
        assert!(changed.verify_certificate(&keys, &packet).is_err());
        let mut duplicate = packet.clone();
        duplicate[8 + FREEZE_STATEMENT_BYTES + FREEZE_VOTE_BYTES] = 0;
        assert!(s.verify_certificate(&keys, &duplicate).is_err());
        assert!(s.verify_certificate(&keys, &packet[..packet.len() - 1]).is_err());
        let mut trailing = packet.clone();
        trailing.push(0);
        assert!(s.verify_certificate(&keys, &trailing).is_err());
        let old =
            ml_dsa_87::sign(&pairs[0].signing_key, msg.as_byte_slice(), crate::palw_tb1::short_freeze::DOMAIN, [90; 32]).unwrap();
        assert!(s.check_signature(&keys, FreezeConsentVote { seat: 0, signature: old.as_slice().try_into().unwrap() }).is_err());
    }
}
