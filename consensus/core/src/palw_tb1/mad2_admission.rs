//! RFC-0007 common-model ballots. A verified decision authenticates the policy
//! vote. The registration transition separately checks execution and stop state.
pub mod control;
pub mod metadata;
pub mod review;
pub mod retirement;
pub mod service;
pub mod registration;
pub mod identity;
use super::mad2_authority::AdmissionAuthorityReceipt;
use super::mad2_quorum::Witness;
use crate::{Hash64, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

pub const SETTLED_TAG: &[u8; 8] = b"MAD2ES01";
pub fn member_judgement_id(enrollment: Hash64, slot: u32, anchor: Hash64, evidence: Hash64) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/MAD2/seat-judgement/v1")
        .chain_update(enrollment.as_byte_slice()).chain_update(slot.to_be_bytes())
        .chain_update(anchor.as_byte_slice()).chain_update(evidence.as_byte_slice()).finalize().into())
}

pub fn settlement_payload(anchor: Hash64, slot: u32) -> Vec<u8> {
    [SETTLED_TAG.as_slice(), anchor.as_byte_slice(), &slot.to_be_bytes()].concat()
}

pub const MEMBER_TAG: &[u8; 8] = b"MAD2MV01";
pub const COMMIT_TAG: &[u8; 8] = b"MAD2EC01";
pub const EVIDENCE_TAG: &[u8; 8] = b"MAD2EV01";

pub fn evidence_digest(anchor: Hash64, proof: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/MAD2/timely-signatures/v1")
        .chain_update(anchor.as_byte_slice()).chain_update(proof).finalize().into())
}

pub fn evidence_commitment_payload(anchor: Hash64, witness: &[u8]) -> Vec<u8> {
    [COMMIT_TAG.as_slice(), anchor.as_byte_slice(), evidence_digest(anchor, witness).as_byte_slice()].concat()
}

pub fn opposing_evidence_payload(yes: &[u8], no: &[u8]) -> std::io::Result<Vec<u8>> {
    let size = u32::try_from(yes.len()).map_err(std::io::Error::other)?;
    Ok([EVIDENCE_TAG.as_slice(), &size.to_be_bytes(), yes, no].concat())
}

pub const PROPOSAL_TAG: &[u8; 8] = b"MAD2PR02";
pub const QUORUM_TAG: &[u8; 8] = b"MAD2QC03";
pub const SIGN_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v2";
pub const QUORUM_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AdmissionProposal {
    pub proposal_id: Hash64,
    pub model: Hash64,
    pub artifact_root: Hash64,
    pub registration_ref: Hash64,
    pub readout: crate::palw_qf1::ReadoutMetadata,
    pub descriptor: Hash64,
    pub kernel_contract: Hash64,
    pub measurement_ref: Option<Hash64>,
    pub policy: Hash64,
    pub policy_version: u64,
    pub generation: u64,
    pub deadline_exclusive: u64,
}
crate::palw_native_resource_v1::native_struct!(crate::palw_qf1::ReadoutMetadata; manifest, final_norm, scales);
crate::palw_native_resource_v1::native_struct!(AdmissionProposal; proposal_id, model, artifact_root, registration_ref,
    readout, descriptor, kernel_contract, measurement_ref, policy, policy_version, generation, deadline_exclusive);

impl AdmissionProposal {
    pub fn evidence_payload(&self) -> io::Result<Vec<u8>> {
        let mut payload = PROPOSAL_TAG.to_vec();
        self.serialize(&mut payload)?;
        Ok(payload)
    }

    pub fn commitment(&self, authority: AdmissionAuthorityReceipt) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(b"MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v2")
            .chain_update(authority.block.as_bytes())
            .chain_update(authority.marker)
            .chain_update(borsh::to_vec(self).expect("bounded admission proposal"))
            .finalize()
            .into()
    }

    /// The on-disk signing reservation and the evidence reader must agree on
    /// which proposal replacements use the same signing opportunity.
    pub fn vote_key(&self, authority: AdmissionAuthorityReceipt) -> [u8; 64] {
        Sha3_512::new().chain_update(b"MISAKA/private/MAD2/vote-key/v2").chain_update(authority.marker)
            .chain_update(self.model.as_bytes()).chain_update(self.generation.to_be_bytes()).finalize().into()
    }

    fn current(&self, authority: AdmissionAuthorityReceipt, daa: u64) -> bool {
        self.policy == authority.policy && self.policy_version == authority.version && daa < self.deadline_exclusive
    }
}

pub(crate) fn carrier<'a>(txs: &'a [Transaction], tag: &[u8; 8]) -> Option<&'a [u8]> {
    let mut rows =
        txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).filter_map(|tx| tx.payload.strip_prefix(tag));
    let row = rows.next()?;
    rows.next().is_none().then_some(row)
}

pub fn opening(txs: &[Transaction], authority: AdmissionAuthorityReceipt, daa: u64) -> Option<AdmissionProposal> {
    let proposal = AdmissionProposal::try_from_slice(carrier(txs, PROPOSAL_TAG)?).ok()?;
    proposal.current(authority, daa).then_some(proposal)
}

pub fn ballot(commitment: [u8; 64], anchor: Hash64, yes: bool) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(SIGN_DOMAIN)
        .chain_update(commitment)
        .chain_update(anchor.as_bytes())
        .chain_update([u8::from(yes)])
        .finalize()
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AdmissionDecision {
    pub anchor: Hash64,
    pub proposal: AdmissionProposal,
    pub yes: bool,
    pub marker: [u8; 64],
}

pub fn verify(
    pending: impl FnOnce(Hash64) -> Option<AdmissionProposal>,
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    daa: u64,
    txs: &[Transaction],
) -> Option<AdmissionDecision> {
    verify_scoped(|anchor| {
        let proposal = pending(anchor)?;
        Some((proposal, authority))
    }, network, daa, txs).map(|verified| verified.decision)
}

/// Constructed only after verifying a quorum against its selected-branch opening.
#[derive(Clone, Debug)]
pub struct VerifiedAdmission {
    decision: AdmissionDecision,
    witness: Vec<u8>,
}

impl std::ops::Deref for VerifiedAdmission {
    type Target = AdmissionDecision;
    fn deref(&self) -> &Self::Target { &self.decision }
}

impl VerifiedAdmission {
    pub(crate) fn witness(&self) -> &[u8] { &self.witness }
}

pub(crate) fn verify_scoped(
    opening: impl FnOnce(Hash64) -> Option<(AdmissionProposal, AdmissionAuthorityReceipt)>,
    network: [u8; 64], daa: u64, txs: &[Transaction],
) -> Option<VerifiedAdmission> {
    let bytes = carrier(txs, QUORUM_TAG)?;
    let witness = Witness::decode(bytes)?;
    let anchor = Hash64::from_bytes(*witness.quorum.first_chunk()?);
    let (proposal, authority) = opening(anchor)?;
    let frozen = witness.frozen_ballot(network, authority)?;
    let (anchor, decision) = (frozen.anchor, frozen.decision);
    if !proposal.current(authority, daa) {
        return None;
    }
    let yes = decision == 1;
    let message = ballot(proposal.commitment(authority), anchor, yes);
    let marker = frozen.accept_frozen_ballot(message, SIGN_DOMAIN, QUORUM_DOMAIN)?;
    Some(VerifiedAdmission { decision: AdmissionDecision { anchor, proposal, yes, marker }, witness: bytes.to_vec() })
}

/// Diagnostic counts from a selected, already verified MODEL_ADMISSION
/// witness. This never authenticates an incoming vote or authorizes work.
pub(crate) fn retained_quorum_counts(
    witness: &[u8], network: [u8; 64], authority: AdmissionAuthorityReceipt, decision: AdmissionDecision,
) -> Option<(u64, u64, u64)> {
    let w = Witness::decode(witness)?;
    let opening = w.frozen_ballot(network, authority)?;
    if opening.anchor != decision.anchor || opening.decision != u8::from(decision.yes)
        || authority.policy != decision.proposal.policy || authority.version != decision.proposal.policy_version {
        return None;
    }
    let seats = 3 * u64::from(w.f) + 1;
    let threshold = 2 * u64::from(w.f) + 1;
    let mut signed = 0u64;
    let mut previous = None;
    for slot in w.slots() {
        if u64::from(slot) >= seats || previous.is_some_and(|last| last >= slot) { return None; }
        signed += 1;
        previous = Some(slot);
    }
    // Reopen the selected marker over the original slot/signature rows.
    // Do not repeat signature verification on the status request path.
    let message = ballot(decision.proposal.commitment(authority), decision.anchor, decision.yes);
    let marker: [u8; 64] = Sha3_512::new().chain_update(QUORUM_DOMAIN).chain_update(message)
        .chain_update(w.quorum.get(65..)?).finalize().into();
    (marker == decision.marker && signed >= threshold).then_some((seats, threshold, signed))
}

#[cfg(test)]
mod tests;

/// Verify an archived member vote or quorum against an authenticated historical
/// opening. This result cannot be submitted through the new approval interface.
pub(crate) fn evidence_signers(bytes: &[u8], network: [u8; 64], authority: AdmissionAuthorityReceipt,
    proposal: &AdmissionProposal, anchor: Hash64, yes: bool) -> Option<(Vec<u32>, Option<[u8; 64]>)> {
    let witness = Witness::decode(bytes)?;
    if witness.quorum.get(..64)? != anchor.as_byte_slice() || *witness.quorum.get(64)? != u8::from(yes)
        || proposal.policy != authority.policy || proposal.policy_version != authority.version { return None; }
    let message = ballot(proposal.commitment(authority), anchor, yes);
    if let Some(slot) = witness.authenticated_member_ballot(network, authority, message, SIGN_DOMAIN) {
        return Some((vec![slot], None));
    }
    let marker = witness.frozen_ballot(network, authority)?.accept_frozen_ballot(message, SIGN_DOMAIN, QUORUM_DOMAIN)?;
    Some((witness.slots().collect(), Some(marker)))
}
