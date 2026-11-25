//! A self-contained roster opening for native MAD2 quorum publication.
//! The selected-parent authority authenticates the keys before signature checks.
use super::{
    mad2_authority::{AdmissionAuthorityReceipt, roster_marker},
    mad2_proposal::Proposal,
    panel_reply_carrier::PANEL_REPLY_KEY_BYTES,
};
use crate::{Hash64, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use libcrux_ml_dsa::ml_dsa_65::{self, MLDSA65Signature, MLDSA65VerificationKey};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"MAD2QC02";
pub const LEGACY_TAG: &[u8; 8] = b"MAD2QC01";
pub const SIGN_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v1";
pub const QUORUM_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v1";
const ROW: usize = 4 + 3309;

pub fn ballot(proposal: [u8; 64], anchor: Hash64, decision: u8) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(SIGN_DOMAIN)
        .chain_update(proposal)
        .chain_update(anchor.as_bytes())
        .chain_update([decision])
        .finalize()
        .into()
}

pub struct Witness<'a> {
    pub epoch: u64,
    pub f: u32,
    pub keys: &'a [u8],
    pub quorum: &'a [u8],
}

impl<'a> Witness<'a> {
    pub fn decode(bytes: &'a [u8]) -> Option<Self> {
        let (epoch, tail) = bytes.split_first_chunk()?;
        let (f, tail) = tail.split_first_chunk()?;
        let f = u32::from_be_bytes(*f);
        if f == 0 {
            return None;
        }
        let count = (f as usize).checked_mul(3)?.checked_add(1)?;
        let (keys, quorum) = tail.split_at_checked(count.checked_mul(PANEL_REPLY_KEY_BYTES)?)?;
        Some(Self { epoch: u64::from_be_bytes(*epoch), f, keys, quorum })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct VerifiedBallot {
    pub anchor: Hash64,
    pub proposal: Proposal,
    pub yes: bool,
    pub marker: [u8; 64],
}

pub fn verify(
    opening: impl FnOnce(Hash64) -> Option<Proposal>,
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    daa: u64,
    txs: &[Transaction],
) -> Option<VerifiedBallot> {
    let mut payloads =
        txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).filter_map(|tx| tx.payload.strip_prefix(TAG));
    let witness = Witness::decode(payloads.next()?)?;
    let keys = witness.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
    if payloads.next().is_some() || roster_marker(network, witness.epoch, witness.f, keys.clone()) != authority.marker {
        return None;
    }
    let (anchor, body) = witness.quorum.split_first_chunk()?;
    let anchor = Hash64::from_bytes(*anchor);
    let (&decision, sigs) = body.split_first()?;
    let rows = sigs.chunks_exact(ROW);
    if decision > 1 || !rows.remainder().is_empty() || rows.len() < keys.len() - witness.f as usize || rows.len() > keys.len() {
        return None;
    }
    let proposal = opening(anchor)?;
    if proposal.policy != authority.policy || proposal.policy_version != authority.version || daa >= proposal.deadline_exclusive {
        return None;
    }
    let ballot = ballot(proposal.commitment(authority.block, authority.marker), anchor, decision);
    let mut hash = Sha3_512::new().chain_update(QUORUM_DOMAIN).chain_update(ballot);
    let mut prior = None;
    for row in rows {
        let (slot, signature) = row.split_first_chunk()?;
        let slot = u32::from_be_bytes(*slot);
        if prior.is_some_and(|last| last >= slot) {
            return None;
        }
        let offset = (slot as usize).checked_mul(PANEL_REPLY_KEY_BYTES)?;
        let key = MLDSA65VerificationKey::new(*witness.keys.get(offset..)?.first_chunk()?);
        let sig = MLDSA65Signature::new(signature.try_into().ok()?);
        ml_dsa_65::verify(&key, &ballot, SIGN_DOMAIN, &sig).ok()?;
        hash.update(row);
        prior = Some(slot);
    }
    Some(VerifiedBallot { anchor, proposal, yes: decision == 1, marker: hash.finalize().into() })
}
