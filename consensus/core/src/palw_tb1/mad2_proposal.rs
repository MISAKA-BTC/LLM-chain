//! MAD2 opening carrier and domain-separated commitment.
use super::mad2_authority::AdmissionAuthorityReceipt;
use crate::{Hash64, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use sha3::{Digest, Sha3_512};
use std::io;

pub const TAG: &[u8; 8] = b"MAD2PR01";

/// A newly proposed fork model and an existing additional model seeking fork
/// designation have different origins. Neither origin confers genesis privileges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[borsh(use_discriminant = true)]
#[repr(u8)]
pub enum ModelClass {
    Additional = 1,
    ForkDesignated = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Proposal {
    pub id: Hash64,
    pub descriptor: Hash64,
    pub kernel_contract: Hash64,
    pub requested: ModelClass,
    pub origin: ModelClass,
    pub policy: Hash64,
    pub policy_version: u64,
    pub generation: u64,
    pub deadline_exclusive: u64,
}

impl Proposal {
    pub fn commitment(&self, enrollment_block: Hash64, roster: [u8; 64]) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(b"MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v1")
            .chain_update(enrollment_block.as_bytes())
            .chain_update(roster)
            .chain_update(self.id.as_bytes())
            .chain_update(self.descriptor.as_bytes())
            .chain_update(self.kernel_contract.as_bytes())
            .chain_update([self.requested as u8, self.origin as u8])
            .chain_update(self.policy.as_bytes())
            .chain_update(self.policy_version.to_be_bytes())
            .chain_update(self.generation.to_be_bytes())
            .chain_update(self.deadline_exclusive.to_be_bytes())
            .finalize()
            .into()
    }
}

impl Proposal {
    pub fn evidence_payload(&self) -> io::Result<Vec<u8>> {
        use borsh::BorshSerialize;
        let mut payload = TAG.to_vec();
        self.serialize(&mut payload)?;
        Ok(payload)
    }
}

/// Build a marker only for an opening within the enrolled policy and deadline.
pub fn template_marker(txs: &[Transaction], authority: AdmissionAuthorityReceipt, daa: u64) -> Option<[u8; 64]> {
    Some(opening(txs, authority, daa)?.commitment(authority.block, authority.marker))
}

pub fn opening(txs: &[Transaction], authority: AdmissionAuthorityReceipt, daa: u64) -> Option<Proposal> {
    let mut bodies =
        txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).filter_map(|tx| tx.payload.strip_prefix(TAG));
    let proposal: Proposal = borsh::from_slice(bodies.next()?).ok()?;
    if bodies.next().is_some()
        || proposal.policy != authority.policy
        || proposal.policy_version != authority.version
        || daa >= proposal.deadline_exclusive
    {
        return None;
    }
    Some(proposal)
}
