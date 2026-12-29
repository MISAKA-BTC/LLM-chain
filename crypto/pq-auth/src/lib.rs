//! The caller selects the policy and domain from authenticated consensus state.
mod verification;
pub use verification::{MAX_PARALLEL, MAX_SCRATCH, ml87};
use verification::{Verifier as Leaf, with_slot};
pub mod account;
pub mod evm;
pub mod market_cache;
pub mod freeze;
pub mod governance_draft;
use fips205::{
    slh_dsa_shake_256s as slh,
    traits::{SerDes, Verifier},
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey, portable};

/// Independent keys and signatures are concatenated in ML-DSA, SLH-DSA order for AND.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignaturePolicy {
    MlDsa87,
    SlhDsaShake256s,
    Both,
}

pub fn verify(policy: SignaturePolicy, keys: &[u8], signatures: &[u8], message: &[u8], domain: &[u8]) -> bool {
    if domain.len() > 255 {
        return false;
    }
    match policy {
        SignaturePolicy::MlDsa87 => {
            if keys.len() != MLDSA87VerificationKey::len() || signatures.len() != MLDSA87Signature::len() {
                return false;
            }
            with_slot(Leaf::Ml, || {
                let (Ok(pk), Ok(sig)) = (keys.try_into(), signatures.try_into()) else { return false };
                portable::verify(&MLDSA87VerificationKey::new(pk), message, domain, &MLDSA87Signature::new(sig)).is_ok()
            })
        }
        SignaturePolicy::SlhDsaShake256s => {
            if keys.len() != slh::PK_LEN || signatures.len() != slh::SIG_LEN {
                return false;
            }
            with_slot(Leaf::Slh, || {
                let (Ok(pk), Ok(sig)) = (keys.try_into(), signatures.try_into()) else { return false };
                slh::PublicKey::try_from_bytes(pk).is_ok_and(|key| key.verify(message, sig, domain))
            })
        }
        SignaturePolicy::Both => {
            if keys.len() != MLDSA87VerificationKey::len() + slh::PK_LEN || signatures.len() != MLDSA87Signature::len() + slh::SIG_LEN
            {
                return false;
            }
            let (ml_key, slh_key) = keys.split_at(MLDSA87VerificationKey::len());
            let (ml_sig, slh_sig) = signatures.split_at(MLDSA87Signature::len());
            verify(SignaturePolicy::MlDsa87, ml_key, ml_sig, message, domain)
                && verify(SignaturePolicy::SlhDsaShake256s, slh_key, slh_sig, message, domain)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fips205::traits::{KeyGen, Signer};
    use rand_core::SeedableRng;

    #[test]
    fn both_signers_must_authorize_the_same_bytes_and_domain() {
        let (message, domain) = (b"policy generation 4".as_slice(), b"test account rotation".as_slice());
        let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([1; 32]);
        let ml_sig = libcrux_ml_dsa::ml_dsa_87::sign(&ml.signing_key, message, domain, [2; 32]).unwrap();
        let (pk, sk) = slh::KG::keygen_from_seed(&[3; 32], &[4; 32], &[5; 32]);
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([6; 32]);
        let sig = sk.try_sign_with_rng(&mut rng, message, domain, false).unwrap();
        let keys = [ml.verification_key.as_slice(), &pk.into_bytes()].concat();
        let mut signatures = [ml_sig.as_slice(), &sig].concat();
        assert!(verify(SignaturePolicy::Both, &keys, &signatures, message, domain));
        assert!(!verify(SignaturePolicy::Both, &keys, ml_sig.as_slice(), message, domain));
        assert!(!verify(SignaturePolicy::Both, &keys, &signatures, message, b"spend"));
        signatures[MLDSA87Signature::len()] ^= 1;
        assert!(!verify(SignaturePolicy::Both, &keys, &signatures, message, domain));
        signatures[MLDSA87Signature::len()] ^= 1;
        signatures[0] ^= 1;
        assert!(!verify(SignaturePolicy::Both, &keys, &signatures, message, domain));
    }
}
