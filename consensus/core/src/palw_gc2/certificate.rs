//! Carrier-independent, bounded Gate C certificate wire. Credentials and
//! assignments are never accepted from this frame: the verifier resolves them
//! from the authenticated ledger. Historical observation checks the complete
//! frozen assignment; economic receipts additionally enforce their effect window.
use super::{
    attestation::{AttestationError, GateCAssignment, PositiveVote, VerifiedCertificate, VerifiedSelectedReceipt},
    profile::Gc2Profile,
};
use crate::{Hash64, mldsa87_primitives::MLDSA87_SIGNATURE_LEN};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;

pub use super::attestation::VerifiedPanelEvidenceV2;
pub mod minimal;

/// Shape validation for transport/DB only. Neither alternative grants credit.
pub fn check_envelope_shape(profile: Gc2Profile, bytes: &[u8]) -> Result<(), CertificateError> {
    if bytes.starts_with(minimal::MAGIC) {
        minimal::MinimalCertificateEnvelopeV1::read(profile, bytes).map(|_| ())
    } else {
        CertificateEnvelope::read(profile, bytes).map(|_| ())
    }
}
pub const MAGIC: &[u8; 8] = b"MSKGC2C1";
pub const HEADER_BYTES: usize = 8 + 2 + 4 * 64 + 2;
pub const VOTE_BYTES: usize = 64 + MLDSA87_SIGNATURE_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CertificateError {
    Encoding,
    Version,
    Profile,
    Limit,
    VoteOrder,
    Resource,
    Attestation(AttestationError),
}
impl From<AttestationError> for CertificateError {
    fn from(error: AttestationError) -> Self {
        Self::Attestation(error)
    }
}

/// Borrowed raw data only. No Deserialize path can produce a verified receipt.
#[derive(Clone, Copy, Debug)]
pub struct CertificateEnvelope<'a> {
    profile: Hash64,
    original: Hash64,
    frozen_selection: Hash64,
    seed_certificate: Hash64,
    votes: &'a [u8],
    raw: &'a [u8],
}
impl<'a> CertificateEnvelope<'a> {
    pub fn read(profile: Gc2Profile, bytes: &'a [u8]) -> Result<Self, CertificateError> {
        if bytes.len() > profile.manifest().certification.max_certificate_bytes as usize || bytes.len() < HEADER_BYTES {
            return Err(CertificateError::Limit);
        }
        let mut remaining = bytes.strip_prefix(MAGIC).ok_or(CertificateError::Encoding)?;
        if u16::from_le_bytes(take(&mut remaining)?) != 1 {
            return Err(CertificateError::Version);
        }
        let protocol = Hash64::from_bytes(take(&mut remaining)?);
        let original = Hash64::from_bytes(take(&mut remaining)?);
        let frozen_selection = Hash64::from_bytes(take(&mut remaining)?);
        let seed_certificate = Hash64::from_bytes(take(&mut remaining)?);
        if protocol != profile.id() {
            return Err(CertificateError::Profile);
        }
        if [original, frozen_selection, seed_certificate].contains(&Hash64::default()) {
            return Err(CertificateError::Encoding);
        }
        let count = usize::from(u16::from_le_bytes(take(&mut remaining)?));
        if count == 0 || count > usize::from(profile.threshold().seats()) || count.checked_mul(VOTE_BYTES) != Some(remaining.len()) {
            return Err(CertificateError::Limit);
        }
        let mut previous: Option<&[u8]> = None;
        for vote in remaining.chunks_exact(VOTE_BYTES) {
            let panel = &vote[..64];
            if panel == [0; 64] || previous.is_some_and(|prior| prior >= panel) {
                return Err(CertificateError::VoteOrder);
            }
            previous = Some(panel);
        }
        Ok(Self { profile: protocol, original, frozen_selection, seed_certificate, votes: remaining, raw: bytes })
    }
    pub fn profile(&self) -> Hash64 {
        self.profile
    }
    pub fn original(&self) -> Hash64 {
        self.original
    }
    pub fn frozen_selection(&self) -> Hash64 {
        self.frozen_selection
    }
    pub fn seed_certificate(&self) -> Hash64 {
        self.seed_certificate
    }
    pub fn vote_count(&self) -> usize {
        self.votes.len() / VOTE_BYTES
    }

    fn verify<T>(
        &self,
        profile: Gc2Profile,
        assignment: &GateCAssignment<'_>,
        verify: impl FnOnce(&[PositiveVote<'_>]) -> Result<T, AttestationError>,
    ) -> Result<T, CertificateError> {
        if self.profile != profile.id() {
            return Err(CertificateError::Profile);
        }
        assignment.check_certificate_scope(profile, self.original, self.frozen_selection, self.seed_certificate)?;
        // Both vectors are bounded by the previously checked raw frame, not by
        // an untrusted collection length decoded by a generic serializer.
        let signatures: Vec<_> = self
            .votes
            .chunks_exact(VOTE_BYTES)
            .map(|vote| MLDSA87Signature::new(vote[64..].try_into().expect("fixed signature chunk")))
            .collect();
        let votes: Vec<_> = self
            .votes
            .chunks_exact(VOTE_BYTES)
            .zip(&signatures)
            .map(|(vote, signature)| PositiveVote {
                panel_id: Hash64::from_bytes(vote[..64].try_into().expect("fixed panel chunk")),
                signature,
            })
            .collect();
        Ok(verify(&votes)?)
    }
    pub fn verify_observed(
        &self,
        profile: Gc2Profile,
        assignment: &GateCAssignment<'_>,
    ) -> Result<VerifiedCertificate, CertificateError> {
        self.verify(profile, assignment, |votes| assignment.verify_complete_observation(votes))
    }

    pub fn authenticate_observed(
        self,
        profile: Gc2Profile,
        assignment: &GateCAssignment<'_>,
    ) -> Result<VerifiedObservedEnvelope<'a>, CertificateError> {
        let certificate = self.verify_observed(profile, assignment)?;
        let (work, subject) = assignment.original_parts();
        Ok(VerifiedObservedEnvelope {
            raw: self.raw,
            profile: self.profile,
            certificate: ObservedCertificateV1::P2(certificate),
            work,
            subject,
        })
    }
    pub fn verify_selected_panel_evidence(
        &self,
        profile: Gc2Profile,
        assignment: &GateCAssignment<'_>,
        security_parent: Hash64,
        effect_daa: u64,
    ) -> Result<(VerifiedSelectedReceipt, Option<VerifiedPanelEvidenceV2>), CertificateError> {
        self.verify(profile, assignment, |votes| {
            let receipt = assignment.verify_selected_receipt(security_parent, effect_daa, votes)?;
            Ok(if profile.manifest().version == 2 {
                assignment.selected_panel_evidence(receipt, votes).map(|e| (receipt, Some(e)))
            } else {
                Ok((receipt, None))
            })
        })?
    }
    /// Selected verification already authenticates the complete portable quorum before
    /// applying its extra branch/window tests. Return the exact verified bytes as well.
    pub fn selected_publication_v1(
        self,
        profile: Gc2Profile,
        assignment: &GateCAssignment<'_>,
        parent: Hash64,
        daa: u64,
    ) -> Result<(VerifiedSelectedReceipt, Option<VerifiedPanelEvidenceV2>, VerifiedObservedEnvelope<'a>), CertificateError> {
        let (selected, evidence) = self.verify_selected_panel_evidence(profile, assignment, parent, daa)?;
        let (work, subject) = assignment.original_parts();
        let global = VerifiedObservedEnvelope {
            raw: self.raw,
            profile: self.profile,
            certificate: ObservedCertificateV1::P2(*selected.certificate()),
            work,
            subject,
        };
        Ok((selected, evidence, global))
    }
    pub fn verify_selected(
        &self,
        profile: Gc2Profile,
        assignment: &GateCAssignment<'_>,
        security_parent: Hash64,
        effect_daa: u64,
    ) -> Result<VerifiedSelectedReceipt, CertificateError> {
        self.verify(profile, assignment, |votes| assignment.verify_selected_receipt(security_parent, effect_daa, votes))
    }
}

/// Each alternative retains its own native authority; a two-role confirmation
/// is never represented as a legacy P2 threshold certificate.
#[derive(Clone, Copy, Debug)]
pub enum ObservedCertificateV1 {
    P2(VerifiedCertificate),
    Minimal(crate::palw_state_v2::gc2_certification::VerifiedMinimalCreditV1),
}
impl ObservedCertificateV1 {
    pub fn certificate_id(&self) -> Hash64 {
        match self {
            Self::P2(row) => row.certificate_id(),
            Self::Minimal(row) => row.certificate_id(),
        }
    }
}

/// The exact bounded frame and its matching complete historical verification.
/// Persistence accepts this capability, never a raw frame plus unrelated proof.
#[derive(Clone, Copy, Debug)]
pub struct VerifiedObservedEnvelope<'a> {
    raw: &'a [u8],
    profile: Hash64,
    certificate: ObservedCertificateV1,
    work: super::WorkContext,
    subject: super::CertificationSubject,
}
impl<'a> VerifiedObservedEnvelope<'a> {
    pub fn bytes(&self) -> &'a [u8] {
        self.raw
    }
    pub fn profile(&self) -> Hash64 {
        self.profile
    }
    pub fn certificate(&self) -> &ObservedCertificateV1 {
        &self.certificate
    }
    pub fn legacy_certificate(&self) -> Option<&VerifiedCertificate> {
        match &self.certificate {
            ObservedCertificateV1::P2(row) => Some(row),
            _ => None,
        }
    }
    pub fn work(&self) -> &super::WorkContext {
        &self.work
    }
    pub fn subject(&self) -> &super::CertificationSubject {
        &self.subject
    }
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], CertificateError> {
    let (head, tail) = bytes.split_first_chunk::<N>().ok_or(CertificateError::Encoding)?;
    *bytes = tail;
    Ok(*head)
}

pub fn encode(
    profile: Gc2Profile,
    original: Hash64,
    frozen_selection: Hash64,
    seed_certificate: Hash64,
    votes: &[PositiveVote<'_>],
) -> Result<Vec<u8>, CertificateError> {
    if votes.is_empty() || votes.len() > usize::from(profile.threshold().seats()) {
        return Err(CertificateError::Limit);
    }
    let len = votes.len().checked_mul(VOTE_BYTES).and_then(|n| n.checked_add(HEADER_BYTES)).ok_or(CertificateError::Limit)?;
    if len > profile.manifest().certification.max_certificate_bytes as usize {
        return Err(CertificateError::Limit);
    }
    let mut bytes = Vec::with_capacity(len);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&1u16.to_le_bytes());
    for hash in [profile.id(), original, frozen_selection, seed_certificate] {
        bytes.extend_from_slice(hash.as_byte_slice());
    }
    bytes.extend_from_slice(&(votes.len() as u16).to_le_bytes());
    for vote in votes {
        bytes.extend_from_slice(vote.panel_id.as_byte_slice());
        bytes.extend_from_slice(vote.signature.as_slice());
    }
    CertificateEnvelope::read(profile, &bytes)?;
    Ok(bytes)
}

/// Assemble a normal live carrier from independent replay votes. Restore
/// canonical ordering after network delivery and count each assigned signer
/// once. An incomplete but otherwise valid set is resumable.
pub fn encode_active_quorum(
    profile: Gc2Profile,
    assignment: &GateCAssignment<'_>,
    now: u64,
    votes: &[PositiveVote<'_>],
) -> Result<Option<Vec<u8>>, CertificateError> {
    if votes.len() > usize::from(profile.threshold().seats()) {
        return Err(CertificateError::Limit);
    }
    let (_, subject) = assignment.original_parts();
    let original = subject.original_id;
    let selection = assignment.selection_id();
    let seed = assignment.seed_certificate();
    assignment.check_certificate_scope(profile, original, selection, seed)?;
    let mut ordered: Vec<_> = votes.iter().map(|v| PositiveVote { panel_id: v.panel_id, signature: v.signature }).collect();
    ordered.sort_unstable_by(|a, b| a.panel_id.as_byte_slice().cmp(b.panel_id.as_byte_slice()));
    if ordered.windows(2).any(|pair| pair[0].panel_id == pair[1].panel_id) {
        return Err(CertificateError::VoteOrder);
    }
    match assignment.verify_positive_votes(now, &ordered) {
        Err(AttestationError::InsufficientApprovals) => Ok(None),
        Err(other) => Err(other.into()),
        Ok(_) => encode(profile, original, selection, seed, &ordered).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gc2_certificate_frame_is_fixed_bounded_and_canonical() {
        let h = Hash64::from_u64_word;
        let profile = super::super::profile::fixture_profile(h(42));
        let signature = MLDSA87Signature::new([0; MLDSA87_SIGNATURE_LEN]);
        let a = Hash64::from_bytes([1; 64]);
        let b = Hash64::from_bytes([2; 64]);
        let votes = [PositiveVote { panel_id: a, signature: &signature }, PositiveVote { panel_id: b, signature: &signature }];
        let bytes = encode(profile, h(1), h(2), h(3), &votes).unwrap();
        assert_eq!(bytes.len(), HEADER_BYTES + 2 * VOTE_BYTES);
        let frame = CertificateEnvelope::read(profile, &bytes).unwrap();
        assert_eq!(
            (frame.profile(), frame.original(), frame.frozen_selection(), frame.seed_certificate(), frame.vote_count()),
            (profile.id(), h(1), h(2), h(3), 2)
        );
        assert!(encode(profile, h(1), h(2), h(3), &[]).is_err());
        let duplicate = [PositiveVote { panel_id: a, signature: &signature }, PositiveVote { panel_id: a, signature: &signature }];
        assert_eq!(encode(profile, h(1), h(2), h(3), &duplicate), Err(CertificateError::VoteOrder));
        let reverse = [PositiveVote { panel_id: b, signature: &signature }, PositiveVote { panel_id: a, signature: &signature }];
        assert_eq!(encode(profile, h(1), h(2), h(3), &reverse), Err(CertificateError::VoteOrder));
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(CertificateEnvelope::read(profile, &trailing).is_err());
        assert!(CertificateEnvelope::read(profile, &bytes[..bytes.len() - 1]).is_err());
        let mut unknown = bytes.clone();
        unknown[8] = 2;
        assert!(matches!(CertificateEnvelope::read(profile, &unknown), Err(CertificateError::Version)));
        let mut wrong_scope = bytes.clone();
        wrong_scope[10] ^= 1;
        assert!(matches!(CertificateEnvelope::read(profile, &wrong_scope), Err(CertificateError::Profile)));
        let mut huge = bytes.clone();
        huge[HEADER_BYTES - 2..HEADER_BYTES].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(matches!(CertificateEnvelope::read(profile, &huge), Err(CertificateError::Limit)));
    }
}
