//! Isolated model safety role. Genesis pins its ordered keys separately from
//! the admission roster. Every update requires a fresh, purpose-bound quorum.
use crate::{
    Hash64,
    palw_tb1::{
        mad2_authority::{AdmissionAuthorityReceipt, roster_marker},
        mad2_quorum::Witness,
        panel_reply_carrier::PANEL_REPLY_KEY_BYTES,
    },
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::collections::BTreeSet;

pub const TAG: &[u8; 8] = b"MAD2ST01";
pub const SCOPED_TAG: &[u8; 8] = b"MAD2ST02";
pub const SCOPED_VOTE_KEY: &[u8] = b"MISAKA/MODEL_SAFETY/sequence/v2";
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
    /// The testnet-12 BFT-only profile enrolls distinct stop and release keys.
    pub fn role_assignment(&self, profile: super::super::mad2_profile::ModelGovernanceProfile) -> Hash64 {
        match self.action {
            Action::Release { .. } if profile.pause_sompi == 0 && profile.resume_sompi == 0 => profile.resume_assignment,
            _ => profile.safety_assignment,
        }
    }

    pub fn scoped_domain(&self) -> &'static [u8] {
        match self.action {
            Action::Stop { .. } => b"MISAKA/MODEL_STOP/decision/v2",
            Action::Release { .. } => b"MISAKA/SAFETY_RESOLVE/decision/v2",
        }
    }

    pub fn scoped_message(
        &self,
        network: [u8; 64],
        authority: AdmissionAuthorityReceipt,
        assignment: Hash64,
        scope: (Hash64, Hash64),
    ) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(self.scoped_domain())
            .chain_update(self.message(network, assignment))
            .chain_update(authority.block.as_bytes())
            .chain_update(scope.0.as_bytes())
            .chain_update(scope.1.as_bytes())
            .finalize()
            .into()
    }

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
    verify_inner(txs, network, authority, |_| assigned, parent, daa, None::<fn(&Control) -> Option<(Hash64, Hash64)>>)
        .map(|verified| (verified.control, verified.marker))
}

#[derive(Clone)]
pub struct AuthorizedControl {
    pub(crate) control: Control,
    pub(crate) marker: [u8; 64],
    pub(crate) witness: Vec<u8>,
    _verified: (),
}

pub(crate) fn verify_inner(
    txs: &[Transaction],
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    assignment_for: impl FnOnce(&Control) -> Hash64,
    parent: Hash64,
    daa: u64,
    scope: Option<impl FnOnce(&Control) -> Option<(Hash64, Hash64)>>,
) -> Option<AuthorizedControl> {
    let payload = super::carrier(txs, if scope.is_some() { SCOPED_TAG } else { TAG })?;
    let mut bytes = payload;
    let control = Control::deserialize(&mut bytes).ok()?;
    if control.parent != parent
        || control.policy != authority.policy
        || control.version != authority.version
        || daa >= control.deadline
    {
        return None;
    }
    let assigned = assignment_for(&control);
    let (message, domain) = if let Some(scope) = scope {
        let declared = <(Hash64, Hash64)>::deserialize(&mut bytes).ok()?;
        if declared != scope(&control)? {
            return None;
        }
        (control.scoped_message(network, authority, assigned, declared), control.scoped_domain())
    } else {
        (control.message(network, assigned), SIGN_DOMAIN)
    };
    let w = Witness::decode(bytes)?;
    let keys = w.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
    if assignment(w.epoch, w.f, keys.clone())? != assigned {
        return None;
    }
    let role = AdmissionAuthorityReceipt { marker: roster_marker(network, w.epoch, w.f, keys), ..authority };
    let frozen = w.frozen_ballot(network, role)?;
    let (anchor, yes) = (frozen.anchor, frozen.decision);
    if anchor != parent || yes != 1 {
        return None;
    }
    let marker = frozen.accept_frozen_ballot(message, domain, b"MISAKA/private/MODEL_SAFETY/quorum/v1")?;
    Some(AuthorizedControl { control, marker, witness: payload.to_vec(), _verified: () })
}

/// Operational review only. The block fold still verifies the full native carrier.
/// The CLI checks a committed parent independently and requires the node to derive
/// the exact same terms at the selected child before binding the ballot to it.
pub mod stop_review;
