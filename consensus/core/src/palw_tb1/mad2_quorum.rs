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
    let (anchor, decision, sigs) = witness.ballot_rows(network, authority)?;
    let proposal = opening(anchor)?;
    if proposal.policy != authority.policy || proposal.policy_version != authority.version || daa >= proposal.deadline_exclusive {
        return None;
    }
    let ballot = ballot(proposal.commitment(authority.block, authority.marker), anchor, decision);
    let marker = verify_rows(&witness, sigs, ballot, SIGN_DOMAIN, QUORUM_DOMAIN)?;
    Some(VerifiedBallot { anchor, proposal, yes: decision == 1, marker })
}

impl<'a> Witness<'a> {
    /// Check the fixed roster and quorum widths at both decoding and signature
    /// verification boundaries. A caller must not turn a partial row or a
    /// sub-quorum into an authenticated marker by bypassing `ballot_rows`.
    fn valid_row_shape(&self, sigs: &[u8]) -> bool {
        let Some(n) = (self.f as usize).checked_mul(3).and_then(|v| v.checked_add(1)) else { return false };
        let keys = self.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
        let rows = sigs.chunks_exact(ROW);
        self.f != 0
            && keys.remainder().is_empty()
            && keys.len() == n
            && rows.remainder().is_empty()
            && (n - self.f as usize..=n).contains(&rows.len())
    }

    pub(super) fn ballot_rows(&self, network: [u8; 64], authority: AdmissionAuthorityReceipt) -> Option<(Hash64, u8, &'a [u8])> {
        let keys = self.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
        if roster_marker(network, self.epoch, self.f, keys.clone()) != authority.marker {
            return None;
        }
        let (anchor, body) = self.quorum.split_first_chunk()?;
        let anchor = Hash64::from_bytes(*anchor);
        let (&decision, sigs) = body.split_first()?;
        if decision > 1 || !self.valid_row_shape(sigs) {
            return None;
        }
        Some((anchor, decision, sigs))
    }
}

pub(super) fn verify_rows(
    witness: &Witness<'_>,
    sigs: &[u8],
    ballot: [u8; 64],
    sign_domain: &[u8],
    quorum_domain: &[u8],
) -> Option<[u8; 64]> {
    if !witness.valid_row_shape(sigs) {
        return None;
    }
    let mut hash = Sha3_512::new().chain_update(quorum_domain).chain_update(ballot);
    let mut prior = None;
    for row in sigs.chunks_exact(ROW) {
        let (slot, signature) = row.split_first_chunk()?;
        let slot = u32::from_be_bytes(*slot);
        if prior.is_some_and(|last| last >= slot) {
            return None;
        }
        let offset = (slot as usize).checked_mul(PANEL_REPLY_KEY_BYTES)?;
        let key = MLDSA87VerificationKey::new(*witness.keys.get(offset..)?.first_chunk()?);
        let sig = MLDSA87Signature::new(signature.try_into().ok()?);
        // Match the canonical portable verifier used by native script and TB1
        // release validation; consensus does not select a verifier by CPU.
        ml_dsa_87::portable::verify(&key, &ballot, sign_domain, &sig).ok()?;
        hash.update(row);
        prior = Some(slot);
    }
    Some(hash.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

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
