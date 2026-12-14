//! Registry-authorized inputs retain the original UTXO script and amount in SIGHASH_ALL.
use crate::{
    Hash64,
    hashing::{
        sighash::{Mldsa87SigHashReusedValues, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    tx::{TransactionInput, VerifiableTransaction},
};
use kaspa_hashes::blake2b_512_keyed;
use misaka_pq_auth::account::{AccountPolicy, KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};

pub mod recovery_fee;

pub const MAGIC: &[u8; 8] = b"LMCUTXO1";
pub const DOMAIN: &[u8] = b"MISAKA/native/utxo-spend/v1";
pub const MAX_WITNESS_BYTES: usize = MAGIC.len() + KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES;

/// A size exception only. Ownership and both signatures are checked with the spent UTXO.
pub fn is_dual_witness(input: &TransactionInput) -> bool {
    input.sig_op_count == 2 && input.signature_script.len() == MAX_WITNESS_BYTES && input.signature_script.starts_with(MAGIC)
}

/// Both wallet and validator hash the populated input, including the original
/// locking script for bridge refunds. The previous outpoint provides uniqueness.
pub fn digest(network: Hash64, tx: &impl VerifiableTransaction, index: usize, cache: &impl Mldsa87SigHashReusedValues) -> Hash64 {
    let input = calc_mldsa87_signature_hash(tx, index, SIG_HASH_ALL, cache);
    let mut bytes = [0u8; 128];
    bytes[..64].copy_from_slice(network.as_byte_slice());
    bytes[64..].copy_from_slice(input.as_byte_slice());
    blake2b_512_keyed(DOMAIN, &bytes)
}

pub fn verify(policy: AccountPolicy, digest: Hash64, witness: &[u8]) -> bool {
    let Some((keys, signature)) = witness.strip_prefix(MAGIC).and_then(|w| w.split_at_checked(KEY_PAIR_BYTES)) else {
        return false;
    };
    policy.authorizes_spend(keys, signature, digest, DOMAIN, true)
}
