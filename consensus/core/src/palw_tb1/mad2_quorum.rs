//! A self-contained roster opening for native MAD2 quorum publication.
//! The selected-parent authority authenticates the keys before signature checks.
use super::{
    mad2_authority::{AdmissionAuthorityReceipt, roster_marker},
    mad2_proposal::Proposal,
    panel_reply_carrier::PANEL_REPLY_KEY_BYTES,
};
use crate::{Hash64, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"MAD2QC02";
pub const LEGACY_TAG: &[u8; 8] = b"MAD2QC01";
pub const SIGN_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v1";
pub const QUORUM_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v1";
const ROW: usize = 4 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

/// Strict two-thirds comparison shared with historical DNS replay. Callers
/// choose the unit: model ballots count distinct slots in their frozen roster.
pub(crate) fn strict_two_thirds(signed: u128, total: u128) -> bool {
    if total == 0 {
        return false;
    }
    let signed = signed.min(total);
    let unsigned = total - signed;
    signed > unsigned && signed - unsigned > unsigned
}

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
    if payloads.next().is_some() {
        return None;
    }
    let frozen = witness.frozen_ballot(network, authority)?;
    let (anchor, decision) = (frozen.anchor, frozen.decision);
    let proposal = opening(anchor)?;
    if proposal.policy != authority.policy || proposal.policy_version != authority.version || daa >= proposal.deadline_exclusive {
        return None;
    }
    let ballot = ballot(proposal.commitment(authority.block, authority.marker), anchor, decision);
    let marker = frozen.accept_frozen_ballot(ballot, SIGN_DOMAIN, QUORUM_DOMAIN)?;
    Some(VerifiedBallot { anchor, proposal, yes: decision == 1, marker })
}

impl<'a> Witness<'a> {
    pub(super) fn frozen_ballot(&self, network: [u8; 64], authority: AdmissionAuthorityReceipt) -> Option<FrozenBallot<'a>> {
        let keys = self.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
        if self.f == 0
            || !keys.remainder().is_empty()
            || (self.f as usize).checked_mul(3)?.checked_add(1)? != keys.len()
            || roster_marker(network, self.epoch, self.f, keys.clone()) != authority.marker
        {
            return None;
        }
        let (anchor, body) = self.quorum.split_first_chunk()?;
        let anchor = Hash64::from_bytes(*anchor);
        let (&decision, sigs) = body.split_first()?;
        let rows = sigs.chunks_exact(ROW);
        if decision > 1
            || !rows.remainder().is_empty()
            || rows.len() > keys.len()
            || !strict_two_thirds(rows.len() as u128, keys.len() as u128)
        {
            return None;
        }
        Some(FrozenBallot { anchor, decision, keys: self.keys, signatures: sigs })
    }
}

impl Witness<'_> {
    pub(super) fn authenticated_member_ballot(
        &self,
        network: [u8; 64],
        authority: AdmissionAuthorityReceipt,
        message: [u8; 64],
        domain: &[u8],
    ) -> Option<u32> {
        let keys = self.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
        if roster_marker(network, self.epoch, self.f, keys) != authority.marker {
            return None;
        }
        let row = self.quorum.get(65..)?;
        if row.len() != ROW {
            return None;
        }
        let (index, signature) = row.split_first_chunk()?;
        let slot = u32::from_be_bytes(*index);
        let offset = (slot as usize).checked_mul(PANEL_REPLY_KEY_BYTES)?;
        verify_signature(self.keys.get(offset..)?.first_chunk()?, &message, domain, signature)?;
        Some(slot)
    }

    pub(crate) fn signer_rows(&self) -> impl Iterator<Item = (u32, &[u8])> + '_ {
        self.quorum.get(65..).unwrap_or_default().chunks_exact(ROW).map(|row| {
            let (slot, signature) = row.split_first_chunk().expect("fixed signer row");
            (u32::from_be_bytes(*slot), signature)
        })
    }

    pub(crate) fn slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.signer_rows().map(|(slot, _)| slot)
    }

    /// Signatures in a retained, verified quorum remain ordered by slot.
    pub(crate) fn signature_for_slot(&self, slot: u32) -> Option<&[u8]> {
        self.quorum.get(65..)?.chunks_exact(ROW).find_map(|row| {
            let (index, signature) = row.split_first_chunk()?;
            (u32::from_be_bytes(*index) == slot).then_some(signature)
        })
    }
}

/// Constructed only after authenticating the roster and counting the signature rows.
pub(super) struct FrozenBallot<'a> {
    pub(super) anchor: Hash64,
    pub(super) decision: u8,
    keys: &'a [u8],
    signatures: &'a [u8],
}

impl FrozenBallot<'_> {
    pub(super) fn accept_frozen_ballot(self, ballot: [u8; 64], sign_domain: &[u8], quorum_domain: &[u8]) -> Option<[u8; 64]> {
        let keys = self.keys;
        let rows = self.signatures.chunks_exact(ROW).map(|row| {
            let (slot, signature) = row.split_first_chunk::<4>().expect("fixed quorum row");
            (u32::from_be_bytes(*slot), signature)
        });
        verify_ordered_signatures(
            keys.len() / PANEL_REPLY_KEY_BYTES,
            |slot| keys.get(slot.checked_mul(PANEL_REPLY_KEY_BYTES)?..)?.first_chunk(),
            rows,
            ballot,
            sign_domain,
            quorum_domain,
        )
    }
}

/// Check signatures against slots of an already authenticated, frozen roster.
/// Both the producer and native receipt verifier hash the same canonical rows.
pub fn verify_ordered_signatures<'key, 'sig>(
    seats: usize,
    key_at: impl Fn(usize) -> Option<&'key [u8; PANEL_REPLY_KEY_BYTES]>,
    rows: impl ExactSizeIterator<Item = (u32, &'sig [u8])>,
    ballot: [u8; 64],
    sign_domain: &[u8],
    quorum_domain: &[u8],
) -> Option<[u8; 64]> {
    if seats < 4 || !(seats - 1).is_multiple_of(3) || rows.len() > seats || !strict_two_thirds(rows.len() as u128, seats as u128) {
        return None;
    }
    let mut hash = Sha3_512::new().chain_update(quorum_domain).chain_update(ballot);
    let mut prior = None;
    for (slot, signature) in rows {
        if slot as usize >= seats || prior.is_some_and(|last| last >= slot) {
            return None;
        }
        verify_signature(key_at(slot as usize)?, &ballot, sign_domain, signature)?;
        hash.update(slot.to_be_bytes());
        hash.update(signature);
        prior = Some(slot);
    }
    Some(hash.finalize().into())
}

// A cache hit skips only the ML-DSA operation. Roster, scope, slot order and
// quorum are still checked for every candidate. Replacement affects CPU cost only.
fn verify_signature(key: &[u8; PANEL_REPLY_KEY_BYTES], ballot: &[u8; 64], domain: &[u8], signature: &[u8]) -> Option<()> {
    use std::sync::{LazyLock, Mutex};
    const SLOTS: usize = 4096;
    static VERIFIED: LazyLock<Mutex<Vec<Option<[u8; 64]>>>> = LazyLock::new(|| Mutex::new(vec![None; SLOTS]));
    let digest: [u8; 64] = Sha3_512::new()
        .chain_update(b"MISAKA/MAD2/verified-signature/v1")
        .chain_update((domain.len() as u64).to_be_bytes())
        .chain_update(domain)
        .chain_update(key)
        .chain_update(ballot)
        .chain_update(signature)
        .finalize()
        .into();
    let slot = usize::from(u16::from_be_bytes([digest[0], digest[1]])) % SLOTS;
    if VERIFIED.lock().is_ok_and(|entries| entries[slot] == Some(digest)) {
        return Some(());
    }
    let sig = MLDSA87Signature::new(signature.try_into().ok()?);
    ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(*key), ballot, domain, &sig).ok()?;
    if let Ok(mut entries) = VERIFIED.lock() {
        entries[slot] = Some(digest);
    }
    Some(())
}

pub const BURN_RESUME_DOMAIN: &[u8] = b"MISAKA/model-burn-resume/ballot/v1";

pub fn burn_resume_message(authority: AdmissionAuthorityReceipt, assignment: Hash64, control_digest: [u8; 64]) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(BURN_RESUME_DOMAIN)
        .chain_update(authority.block.as_bytes())
        .chain_update(assignment.as_bytes())
        .chain_update(control_digest)
        .finalize()
        .into()
}

pub fn verify_burn_resume(
    bytes: &[u8],
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    assignment: Hash64,
    predecessor: Hash64,
    message: [u8; 64],
) -> Option<[u8; 64]> {
    let witness = Witness::decode(bytes)?;
    let keys = witness.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
    if super::mad2_admission::control::assignment(witness.epoch, witness.f, keys.clone())? != assignment {
        return None;
    }
    let marker = roster_marker(network, witness.epoch, witness.f, keys);
    let ballot = witness.frozen_ballot(network, AdmissionAuthorityReceipt { marker, ..authority })?;
    if ballot.anchor != predecessor || ballot.decision != 1 {
        return None;
    }
    ballot.accept_frozen_ballot(
        burn_resume_message(authority, assignment, message),
        BURN_RESUME_DOMAIN,
        b"MISAKA/model-burn-resume/quorum/v1",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify_rows(witness: &Witness<'_>, rows: &[u8], message: [u8; 64], domain: &[u8], marker_domain: &[u8]) -> Option<[u8; 64]> {
        let network = [0; 64];
        let authority = AdmissionAuthorityReceipt {
            block: Hash64::default(),
            policy: Hash64::default(),
            version: 1,
            marker: roster_marker(network, witness.epoch, witness.f, witness.keys.chunks_exact(PANEL_REPLY_KEY_BYTES)),
        };
        let mut quorum = vec![0; 64];
        quorum.push(1);
        quorum.extend_from_slice(rows);
        let candidate = Witness { epoch: witness.epoch, f: witness.f, keys: witness.keys, quorum: &quorum };
        candidate.frozen_ballot(network, authority)?.accept_frozen_ballot(message, domain, marker_domain)
    }

    #[test]
    fn quorum_verification_rejects_partial_rows_and_subquorums_at_its_own_boundary() {
        let pairs: Vec<_> = (1u8..=4).map(|seed| ml_dsa_87::generate_key_pair([seed; 32])).collect();
        let keys: Vec<_> = pairs.iter().flat_map(|pair| pair.verification_key.as_slice().iter().copied()).collect();
        let message = ballot([7; 64], Hash64::from_bytes([8; 64]), 1);
        let mut rows = Vec::new();
        for (slot, pair) in pairs.iter().take(3).enumerate() {
            let sig = ml_dsa_87::sign(&pair.signing_key, &message, SIGN_DOMAIN, [9; 32]).unwrap();
            rows.extend_from_slice(&(slot as u32).to_be_bytes());
            rows.extend_from_slice(sig.as_slice());
        }
        let witness = Witness { epoch: 1, f: 1, keys: &keys, quorum: &[] };
        let check = |bytes: &[u8]| verify_rows(&witness, bytes, message, SIGN_DOMAIN, QUORUM_DOMAIN);
        assert!(check(&rows).is_some(), "three distinct authenticated votes satisfy a four-seat quorum");
        assert!(check(&[]).is_none());
        assert!(check(&rows[..2 * ROW]).is_none());
        assert!(check(&rows[..rows.len() - 1]).is_none());
        let mut trailing = rows.clone();
        trailing.push(0);
        assert!(check(&trailing).is_none(), "chunks_exact must not silently discard trailing evidence");
        let mut repeated = rows.clone();
        repeated[ROW..2 * ROW].copy_from_slice(&rows[..ROW]);
        assert!(check(&repeated).is_none());
        let mut outside = rows.clone();
        outside[2 * ROW..2 * ROW + 4].copy_from_slice(&4u32.to_be_bytes());
        assert!(check(&outside).is_none());
        let mut modified = rows.clone();
        modified[4] ^= 1;
        assert!(check(&modified).is_none());
        assert!(verify_rows(&witness, &rows, message, b"MISAKA/private/MODEL_SAFETY/decision/v1", QUORUM_DOMAIN).is_none());
        let malformed = Witness { epoch: 1, f: 1, keys: &keys[..keys.len() - 1], quorum: &[] };
        assert!(verify_rows(&malformed, &rows, message, SIGN_DOMAIN, QUORUM_DOMAIN).is_none());
        let zero_faults = Witness { epoch: 1, f: 0, keys: &keys[..PANEL_REPLY_KEY_BYTES], quorum: &[] };
        assert!(verify_rows(&zero_faults, &rows[..ROW], message, SIGN_DOMAIN, QUORUM_DOMAIN).is_none());
    }

    #[test]
    fn quorum_verification_preserves_the_general_three_f_plus_one_roster() {
        let pairs: Vec<_> = (1u8..=7).map(|seed| ml_dsa_87::generate_key_pair([seed; 32])).collect();
        let keys: Vec<_> = pairs.iter().flat_map(|pair| pair.verification_key.as_slice().iter().copied()).collect();
        let message = ballot([10; 64], Hash64::from_bytes([11; 64]), 1);
        let mut rows = Vec::new();
        for (slot, pair) in pairs.iter().take(5).enumerate() {
            let signature = ml_dsa_87::sign(&pair.signing_key, &message, SIGN_DOMAIN, [12; 32]).unwrap();
            rows.extend_from_slice(&(slot as u32).to_be_bytes());
            rows.extend_from_slice(signature.as_slice());
        }
        let witness = Witness { epoch: 2, f: 2, keys: &keys, quorum: &[] };
        assert!(verify_rows(&witness, &rows, message, SIGN_DOMAIN, QUORUM_DOMAIN).is_some());
        assert!(verify_rows(&witness, &rows[..4 * ROW], message, SIGN_DOMAIN, QUORUM_DOMAIN).is_none());
    }
}
