//! RFC-0007 common-model ballots. A verified decision authenticates the policy
//! vote. The registration transition separately checks execution and stop state.
pub mod control;
pub mod review;
pub mod retirement;
pub mod service;
pub mod registration;
use super::mad2_authority::AdmissionAuthorityReceipt;
use super::mad2_quorum::Witness;
use crate::{Hash64, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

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

pub(super) fn carrier<'a>(txs: &'a [Transaction], tag: &[u8; 8]) -> Option<&'a [u8]> {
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

#[cfg(test)]
mod tests;
