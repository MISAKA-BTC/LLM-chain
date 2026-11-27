//! Isolated model safety role. Genesis pins its ordered keys separately from
//! the admission roster. Every update requires a fresh, purpose-bound quorum.
use crate::{
    Hash64,
    palw_tb1::{
        mad2_authority::{AdmissionAuthorityReceipt, roster_marker},
        mad2_quorum::{Witness, verify_rows},
        panel_reply_carrier::PANEL_REPLY_KEY_BYTES,
    },
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::collections::BTreeSet;

pub const TAG: &[u8; 8] = b"MAD2ST01";
pub const SIGN_DOMAIN: &[u8] = b"MISAKA/private/MODEL_SAFETY/decision/v1";

pub fn assignment<'a>(epoch: u64, faults: u32, keys: impl IntoIterator<Item = &'a [u8]>) -> Option<Hash64> {
    let mut seen = BTreeSet::new();
    let mut hash = Sha3_512::new()
        .chain_update(b"MISAKA/private/MODEL_SAFETY/assignment/v1")
        .chain_update(epoch.to_be_bytes())
        .chain_update(faults.to_be_bytes());
    for key in keys {
        if key.len() != PANEL_REPLY_KEY_BYTES || !seen.insert(key) {
            return None;
        }
        hash.update(key);
    }
    (faults > 0 && seen.len() == (faults as usize).checked_mul(3)?.checked_add(1)?).then(|| Hash64::from_bytes(hash.finalize().into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Action {
    Stop { cause: Hash64 },
    Release { stop: Hash64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Control {
    pub model: Hash64,
    pub artifact: Hash64,
    pub policy: Hash64,
    pub version: u64,
    pub parent: Hash64,
    pub predecessor: Option<Hash64>,
    pub sequence: u64,
    pub deadline: u64,
    pub action: Action,
}

impl Control {
    pub fn message(&self, network: [u8; 64], assignment: Hash64) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(SIGN_DOMAIN)
            .chain_update(network)
            .chain_update(assignment.as_bytes())
            .chain_update(borsh::to_vec(self).expect("bounded safety action"))
            .finalize()
            .into()
    }
}

/// The body begins with the control terms and ends with the public, ordered
/// roster witness and YES rows. The parent serves as the canonical action anchor.
pub fn verify(
    txs: &[Transaction],
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    assigned: Hash64,
    parent: Hash64,
    daa: u64,
) -> Option<(Control, [u8; 64])> {
    let mut bytes = super::carrier(txs, TAG)?;
    let control = Control::deserialize(&mut bytes).ok()?;
    if control.parent != parent
        || control.policy != authority.policy
        || control.version != authority.version
        || daa >= control.deadline
    {
        return None;
    }
    let w = Witness::decode(bytes)?;
    let keys = w.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
    if assignment(w.epoch, w.f, keys.clone())? != assigned {
        return None;
    }
    let role = AdmissionAuthorityReceipt { marker: roster_marker(network, w.epoch, w.f, keys), ..authority };
    let (anchor, yes, rows) = w.ballot_rows(network, role)?;
    if anchor != parent || yes != 1 {
        return None;
    }
    let message = control.message(network, assigned);
    let marker = verify_rows(&w, rows, message, SIGN_DOMAIN, b"MISAKA/private/MODEL_SAFETY/quorum/v1")?;
    Some((control, marker))
}
