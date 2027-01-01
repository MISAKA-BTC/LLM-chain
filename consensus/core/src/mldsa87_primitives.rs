//! **The ML-DSA-87 primitives every lane shares**: the key and signature lengths, the P2PKH
//! script a 64-byte payload pays to, and a key's 64-byte id.
//!
//! They were first written for the DNS-finality overlay (`dns_finality`), and every PALW lane, the
//! coinbase, the premine and the EVM bridge came to read them from there. PALW never depended on
//! the overlay, only on these four definitions, so they live here and the overlay re-exports them
//! under its old names. Every value is byte-identical to what it was: the lengths
//! are FIPS 204's, the script is ADR-0019 §8's, and the key id is the unkeyed BLAKE2b-512 of the
//! key. This legacy key identity is distinct from the domain-separated native P2PKH
//! address payload; derive the latter with `kaspa_hashes::blake2b_512_address_payload`
//! when constructing a payer-address output. Do not substitute the key id for an address.

use crate::Hash64;
use crate::tx::{ScriptPublicKey, ScriptVec};
use blake2b_simd::Params as Blake2bParams;

/// 2592 bytes — an ML-DSA-87 verification key (FIPS 204), equal to `kaspa_txscript::MLDSA87_PK_LEN`.
pub const MLDSA87_PUBKEY_LEN: usize = 2592;

/// 4627 bytes — an ML-DSA-87 signature (FIPS 204), equal to `kaspa_txscript::MLDSA87_SIG_LEN`.
pub const MLDSA87_SIGNATURE_LEN: usize = 4627;

/// **The ML-DSA-87 P2PKH `ScriptPublicKey` paying `payload`.**
///
/// The 69-byte script is
/// `OpDup ‖ OpBlake2b512 ‖ OpData64 ‖ <payload64> ‖ OpEqualVerify ‖ OpCheckSigMlDsa87` at
/// `ScriptPublicKey` version 0 (ADR-0019 §8). The opcode bytes are literals because
/// `consensus-core` does not depend on `kaspa-txscript`; the output is byte-identical to
/// `kaspa_txscript::pay_to_address_script(&Address::new(_, Version::PubKeyHashMlDsa87, payload))`,
/// which a parity test in the `consensus` crate pins.
pub fn p2pkh_mldsa87_spk(payload: &[u8; 64]) -> ScriptPublicKey {
    const OP_DUP: u8 = 0x76;
    const OP_BLAKE2B_512: u8 = 0xc4;
    const OP_DATA64: u8 = 0x40;
    const OP_EQUAL_VERIFY: u8 = 0x88;
    const OP_CHECKSIG_MLDSA87: u8 = 0xa6;

    let mut script = Vec::with_capacity(69);
    script.push(OP_DUP);
    script.push(OP_BLAKE2B_512);
    script.push(OP_DATA64);
    script.extend_from_slice(payload);
    script.push(OP_EQUAL_VERIFY);
    script.push(OP_CHECKSIG_MLDSA87);
    ScriptPublicKey::new(0, ScriptVec::from_slice(&script))
}

/// **The payload a P2PKH-ML-DSA-87 script pays, or `None` when `spk` is not one** — the exact
/// inverse of [`p2pkh_mldsa87_spk`], so a payload read off an output and paid back through
/// `p2pkh_mldsa87_spk` lands on the very script it was read from.
///
/// The 2026-09-23 Position route matrix, P-B1: a refused carrier market move is refunded to the
/// script its own carrier's change output pays, and the payout plumbing can only pay a payload.
/// Everything else — the sink's `OP_RETURN`, a P2SH, a script of another version — is `None`.
pub fn p2pkh_mldsa87_payload(spk: &ScriptPublicKey) -> Option<Hash64> {
    p2pkh_mldsa87_script_payload(spk.version(), spk.script())
}

pub(crate) fn p2pkh_mldsa87_script_payload(version: u16, script: &[u8]) -> Option<Hash64> {
    if version != 0 || script.len() != 69 {
        return None;
    }
    // `OpDup ‖ OpBlake2b512 ‖ OpData64 ‖ <payload64> ‖ OpEqualVerify ‖ OpCheckSigMlDsa87`.
    if script[0] != 0x76 || script[1] != 0xc4 || script[2] != 0x40 || script[67] != 0x88 || script[68] != 0xa6 {
        return None;
    }
    let mut payload = [0u8; 64];
    payload.copy_from_slice(&script[3..67]);
    Some(Hash64::from_bytes(payload))
}

/// **A key's 64-byte id**: the unkeyed BLAKE2b-512 of the verification key. Unkeyed because the
/// input is a fixed-length key, not a multi-field structure. This is NOT the native
/// P2PKH address payload; that uses `kaspa_hashes::blake2b_512_address_payload`.
pub fn mldsa87_key_id(pubkey: &[u8]) -> Hash64 {
    let mut out = [0u8; 64];
    out.copy_from_slice(Blake2bParams::new().hash_length(64).to_state().update(pubkey).finalize().as_bytes());
    Hash64::from_bytes(out)
}

pub(crate) fn push_data2<const N: usize>(bytes: &[u8]) -> Option<(&[u8; N], &[u8])> {
    let tail = bytes.strip_prefix(&[0x4d, N as u8, (N >> 8) as u8])?;
    tail.split_first_chunk()
}

/// Authenticate the canonical first P2PKH input, including the payload and all outputs.
pub(crate) fn authenticated_first_payer(tx: &impl crate::tx::VerifiableTransaction) -> Option<Hash64> {
    authenticated_first_payer_key(tx).map(|(owner, _)| owner)
}

pub(crate) fn authenticated_first_payer_key(tx: &impl crate::tx::VerifiableTransaction) -> Option<(Hash64, &[u8; MLDSA87_PUBKEY_LEN])> {
    authenticated_payer_key_at(tx, 0)
}

/// Structural check for an ALL payer. Does not establish ownership or authorization.
pub(crate) fn all_payer_shape(bytes: &[u8]) -> Option<(&[u8; MLDSA87_PUBKEY_LEN], &[u8; MLDSA87_SIGNATURE_LEN + 1])> {
    let (signature, tail) = push_data2::<{ MLDSA87_SIGNATURE_LEN + 1 }>(bytes)?;
    let (key, tail) = push_data2::<MLDSA87_PUBKEY_LEN>(tail)?;
    (tail.is_empty() && signature[MLDSA87_SIGNATURE_LEN] == crate::hashing::sighash_type::SIG_HASH_ALL.to_u8())
        .then_some((key, signature))
}

pub(crate) fn authenticated_payer_key_at(tx: &impl crate::tx::VerifiableTransaction, index: usize) -> Option<(Hash64, &[u8; MLDSA87_PUBKEY_LEN])> {
    use crate::hashing::{sighash::{calc_mldsa87_signature_hash, Mldsa87SigHashReusedValuesUnsync}, sighash_type::SIG_HASH_ALL};
    let entry = tx.utxo(index)?;
    let owner = p2pkh_mldsa87_payload(&entry.script_public_key)?;
    let (key, signature) = all_payer_shape(&tx.inputs().get(index)?.signature_script)?;
    if kaspa_hashes::blake2b_512_address_payload(key) != owner {
        return None;
    }
    let hash = calc_mldsa87_signature_hash(tx, index, SIG_HASH_ALL, &Mldsa87SigHashReusedValuesUnsync::new());
    // A payload-scoped hit substitutes only the cryptographic operation.
    // Ownership, sighash, outputs, nonce, validity and script costs are rechecked.
    if let Some(network) = crate::palw_state_v2::moe3_order::signature_cache_network(tx.tx()) {
        return misaka_pq_auth::market_cache::verify_input(network, key, hash, &signature[..MLDSA87_SIGNATURE_LEN])
            .valid().then_some((owner, key));
    }
    misaka_pq_auth::verify(
        misaka_pq_auth::SignaturePolicy::MlDsa87,
        key,
        &signature[..MLDSA87_SIGNATURE_LEN],
        hash.as_byte_slice(),
        b"kaspa-pq-v2/tx/mldsa87",
    ).then_some((owner, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The overlay's names are the same values, so nothing that hashed through them moves.
    #[test]
    fn the_overlay_names_are_the_same_values() {
        assert_eq!(crate::dns_finality::STAKE_VALIDATOR_PUBKEY_LEN, MLDSA87_PUBKEY_LEN);
        assert_eq!(crate::dns_finality::STAKE_ATTESTATION_SIG_LEN, MLDSA87_SIGNATURE_LEN);
        let payload = [0x5Au8; 64];
        assert_eq!(crate::dns_finality::p2pkh_mldsa87_spk(&payload), p2pkh_mldsa87_spk(&payload));
        assert_eq!(p2pkh_mldsa87_spk(&payload).script().len(), 69);
        assert_eq!(crate::dns_finality::validator_id_from_pubkey(&[7u8; 32]), mldsa87_key_id(&[7u8; 32]));
    }

    /// P-B1: reading a payload back off its own script is the identity, and nothing else reads as one.
    #[test]
    fn a_payload_reads_back_off_its_own_script_and_nothing_else_does() {
        let payload = [0x5Au8; 64];
        assert_eq!(p2pkh_mldsa87_payload(&p2pkh_mldsa87_spk(&payload)), Some(Hash64::from_bytes(payload)));
        let sink = crate::palw_model_market_v1::palw_model_sink_spk_v1(&Hash64::from_bytes(payload));
        assert_eq!(p2pkh_mldsa87_payload(&sink), None, "a market sink is an OP_RETURN, not a payee");
        let other_version = ScriptPublicKey::new(1, ScriptVec::from_slice(p2pkh_mldsa87_spk(&payload).script()));
        assert_eq!(p2pkh_mldsa87_payload(&other_version), None);
        let mut bytes = p2pkh_mldsa87_spk(&payload).script().to_vec();
        bytes[68] = 0xac;
        assert_eq!(p2pkh_mldsa87_payload(&ScriptPublicKey::new(0, ScriptVec::from_slice(&bytes))), None);
    }
}
