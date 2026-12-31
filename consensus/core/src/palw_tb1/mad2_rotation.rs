//! Successor registration authorized by the outgoing fixed committee.
use super::{
    mad2_admission::carrier,
    mad2_authority::{self, AdmissionAuthorityReceipt, FundedRoster},
    mad2_profile::ModelGovernanceProfile,
    mad2_quorum::Witness,
};
use crate::{
    Hash64,
    palw_state_v2::PalwChainStateV2,
    tx::{Transaction, TransactionOutpoint},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"MAD2RT01";
pub const QUORUM_DOMAIN: &[u8] = b"MISAKA/MAD2/roster-quorum/v1";
pub const DOMAIN: &[u8] = b"MISAKA/MAD2/roster-transition/v1";

#[derive(Clone, Copy, BorshDeserialize, BorshSerialize)]
pub struct Terms {
    pub previous: AdmissionAuthorityReceipt,
    pub successor: [u8; 64],
    pub generation: u64,
    pub boundary_daa: u64,
    pub service_until_exclusive: u64,
    pub reason: Hash64,
    pub safety: Hash64,
    pub resume: Hash64,
}

impl Terms {
    pub fn valid_successor(&self, network: [u8; 64], keys: &[u8]) -> bool {
        self.reason != Hash64::default()
            && self.safety != Hash64::default()
            && self.resume != Hash64::default()
            && self.safety != self.resume
            && self.boundary_daa != 0
            && self.service_until_exclusive > self.boundary_daa
            && keys.get(72..80) == Some(self.generation.to_be_bytes().as_slice())
            && mad2_authority::decode_terms(keys, network) == Some((self.successor, self.previous.policy, self.previous.version))
    }

    pub fn message(&self, network: [u8; 64], successor_keys: &[u8]) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(DOMAIN)
            .chain_update(network)
            .chain_update(borsh::to_vec(self).expect("fixed rotation terms"))
            .chain_update(mad2_authority::assignment_digest(successor_keys).as_byte_slice())
            .finalize()
            .into()
    }

    pub fn payload(&self, successor_keys: &[u8], witness: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut bytes = TAG.to_vec();
        self.serialize(&mut bytes)?;
        u32::try_from(successor_keys.len()).map_err(std::io::Error::other)?.serialize(&mut bytes)?;
        bytes.extend_from_slice(successor_keys);
        bytes.extend_from_slice(witness);
        Ok(bytes)
    }
}

#[derive(Clone)]
pub struct Rotation {
    pub(crate) previous: AdmissionAuthorityReceipt,
    pub(crate) roster: FundedRoster,
    pub(crate) proof: Vec<u8>,
    marker: [u8; 64],
}

impl Rotation {
    pub fn marker(&self) -> [u8; 64] {
        self.marker
    }
}

pub fn verify(
    state: &PalwChainStateV2,
    mut profile: ModelGovernanceProfile,
    network: [u8; 64],
    txs: &[Transaction],
    block: Hash64,
    daa: u64,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Option<Rotation> {
    let proof = carrier(txs, TAG)?;
    let mut bytes = proof;
    let terms = Terms::deserialize(&mut bytes).ok()?;
    let size = u32::deserialize(&mut bytes).ok()? as usize;
    let (keys, witness) = bytes.split_at_checked(size)?;
    let current = state.mad2_admission_authority()?;
    let (epoch, _, _, until) = state.mad2_generation(current.block)?;
    if terms.previous != current
        || epoch.checked_add(1)? != terms.generation
        || !terms.valid_successor(network, keys)
        || terms.boundary_daa > daa
        || daa >= until
        || daa >= terms.service_until_exclusive
    {
        return None;
    }
    let vote = Witness::decode(witness)?.frozen_ballot(network, current)?;
    if vote.anchor != current.block || vote.decision != 1 {
        return None;
    }
    let marker = vote.accept_frozen_ballot(terms.message(network, keys), DOMAIN, QUORUM_DOMAIN)?;
    profile.safety_assignment = terms.safety;
    profile.resume_assignment = terms.resume;
    profile.service_until_exclusive = terms.service_until_exclusive;
    let authority = AdmissionAuthorityReceipt { block, marker: terms.successor, ..current };
    let roster = mad2_authority::fund_terms(keys, txs, profile, network, authority, state, unspent)?;
    Some(Rotation { previous: current, roster, proof: proof.to_vec(), marker })
}
