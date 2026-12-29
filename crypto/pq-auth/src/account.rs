//! Generation-bound enrollment and routine key changes. The state writer must apply
//! the returned record against the same selected-parent row used for authorization.
use crate::{SignaturePolicy, verify};
use fips205::slh_dsa_shake_256s;
use kaspa_hashes::{Hash64, blake2b_512_address_payload, blake2b_512_keyed};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;

pub mod isolated_recovery;
pub mod recovery_fee;
pub mod recovery_key;
pub mod recovery_window;

pub const COMMAND_MAGIC: &[u8; 8] = b"LMCAUTH1";
pub const KEY_PAIR_BYTES: usize = 2592 + slh_dsa_shake_256s::PK_LEN;
pub const SIGNATURE_PAIR_BYTES: usize = 4627 + slh_dsa_shake_256s::SIG_LEN;

const KEY_SET: &[u8] = b"MISAKA/account/key-set/v1";
pub const REGISTER: &[u8] = b"MISAKA/account/register/v1";
pub const ROTATE: &[u8] = b"MISAKA/account/rotate/v1";
pub const RECOVER: &[u8] = b"MISAKA/account/recover/v1";
pub const RECOVERY_POSSESSION: &[u8] = b"MISAKA/account/recovery-possession/v1";
pub const POSSESSION: &[u8] = b"MISAKA/account/successor-possession/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccountPolicy {
    pub owner: Hash64,
    pub generation: u64,
    pub key_commitment: Hash64,
    pub require_both_for_spend: bool,
}

pub(crate) fn commitment(keys: &[u8]) -> Option<Hash64> {
    (keys.len() == MLDSA87VerificationKey::len() + slh_dsa_shake_256s::PK_LEN).then(|| blake2b_512_keyed(KEY_SET, keys))
}

impl AccountPolicy {
    pub fn matches_keys(self, keys: &[u8]) -> bool {
        commitment(keys) == Some(self.key_commitment)
    }

    fn digest(self, network_domain: Hash64, prior: Option<&Self>) -> Hash64 {
        let mut body = Vec::new();
        body.extend_from_slice(network_domain.as_byte_slice());
        body.extend_from_slice(self.owner.as_byte_slice());
        body.extend_from_slice(&self.generation.to_be_bytes());
        if let Some(old) = prior {
            body.extend_from_slice(old.key_commitment.as_byte_slice());
            body.push(u8::from(old.require_both_for_spend));
        }
        body.extend_from_slice(self.key_commitment.as_byte_slice());
        body.push(u8::from(self.require_both_for_spend));
        blake2b_512_keyed(if prior.is_some() { ROTATE } else { REGISTER }, &body)
    }

    /// Prepare the signable body for either enrollment or a routine change. Validation uses the same encoding.
    pub fn prepare(
        network: Hash64,
        owner: Hash64,
        prior: Option<&Self>,
        new_keys: &[u8],
        require_both: bool,
    ) -> Option<(Self, Hash64)> {
        let key_commitment = commitment(new_keys)?;
        let generation = match prior {
            Some(old) if old.owner == owner => old.generation.checked_add(1)?,
            None if blake2b_512_address_payload(&new_keys[..MLDSA87VerificationKey::len()]) == owner => 0,
            _ => return None,
        };
        let next = Self { owner, generation, key_commitment, require_both_for_spend: require_both };
        Some((next, next.digest(network, prior)))
    }

    /// Only the original ML-DSA key can enroll an unregistered native address.
    pub fn enroll(
        network: Hash64,
        owner: Hash64,
        existing: Option<&Self>,
        keys: &[u8],
        signatures: &[u8],
        require_both: bool,
    ) -> Option<Self> {
        if existing.is_some() {
            return None;
        }
        let (policy, digest) = Self::prepare(network, owner, None, keys, require_both)?;
        verify(SignaturePolicy::Both, keys, signatures, digest.as_byte_slice(), REGISTER).then_some(policy)
    }

    /// Prove control using the selected-parent policy. The caller binds network,
    /// operation, nonce, expiry and subject to the operation digest. The policy
    /// further binds the stable owner and the active key generation to each use.
    pub fn operation_message(self, digest: Hash64) -> Hash64 {
        let mut body = Vec::with_capacity(201);
        body.extend_from_slice(self.owner.as_byte_slice());
        body.extend_from_slice(&self.generation.to_be_bytes());
        body.extend_from_slice(self.key_commitment.as_byte_slice());
        body.push(u8::from(self.require_both_for_spend));
        body.extend_from_slice(digest.as_byte_slice());
        blake2b_512_keyed(b"MISAKA/account/operation/v1", &body)
    }

    /// Both keys open the stored commitment even when the policy only requires
    /// the normal key to sign. A frozen normal scheme cannot authorize spending.
    pub fn authorizes_spend(self, keys: &[u8], signature: &[u8], digest: Hash64, domain: &[u8], normal_active: bool) -> bool {
        if !normal_active || commitment(keys) != Some(self.key_commitment) {
            return false;
        }
        let message = self.operation_message(digest);
        if self.require_both_for_spend {
            verify(SignaturePolicy::Both, keys, signature, message.as_byte_slice(), domain)
        } else {
            verify(SignaturePolicy::MlDsa87, &keys[..MLDSA87VerificationKey::len()], signature, message.as_byte_slice(), domain)
        }
    }

    /// During a normal-scheme freeze the previously enrolled independent key
    /// may reset keys for this owner only. No new scheme is activated here.
    pub fn recover(
        self,
        network: Hash64,
        old_keys: &[u8],
        recovery_signature: &[u8],
        new_keys: &[u8],
        possession: &[u8],
    ) -> Option<Self> {
        if commitment(old_keys)? != self.key_commitment {
            return None;
        }
        let (next, digest) = Self::prepare(network, self.owner, Some(&self), new_keys, self.require_both_for_spend)?;
        let recovery_key = &old_keys[MLDSA87VerificationKey::len()..];
        (verify(SignaturePolicy::SlhDsaShake256s, recovery_key, recovery_signature, digest.as_byte_slice(), RECOVER)
            && verify(SignaturePolicy::Both, new_keys, possession, digest.as_byte_slice(), RECOVERY_POSSESSION))
        .then_some(next)
    }

    /// Existing control and possession of both replacement keys authorize the exact successor.
    pub fn rotate(
        self,
        network: Hash64,
        old_keys: &[u8],
        authorization: &[u8],
        new_keys: &[u8],
        possession: &[u8],
        require_both: bool,
    ) -> Option<Self> {
        if commitment(old_keys)? != self.key_commitment {
            return None;
        }
        let (next, digest) = Self::prepare(network, self.owner, Some(&self), new_keys, require_both)?;
        (verify(SignaturePolicy::Both, old_keys, authorization, digest.as_byte_slice(), ROTATE)
            && verify(SignaturePolicy::Both, new_keys, possession, digest.as_byte_slice(), POSSESSION))
        .then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_recovery_requires_registered_slh_and_successor_possession() {
        use fips205::traits::{KeyGen, SerDes, Signer};
        use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
        use rand_core::SeedableRng;
        use slh_dsa_shake_256s::KG;

        let network = Hash64::from_u64_word(17);
        let old_ml = generate_key_pair([1; 32]);
        let (old_pk, old_sk) = KG::keygen_from_seed(&[2; 32], &[3; 32], &[4; 32]);
        let old = [old_ml.verification_key.as_slice(), &old_pk.into_bytes()].concat();
        let owner = blake2b_512_address_payload(old_ml.verification_key.as_slice());
        let (prior, _) = AccountPolicy::prepare(network, owner, None, &old, true).unwrap();
        let new_ml = generate_key_pair([5; 32]);
        let (new_pk, new_sk) = KG::keygen_from_seed(&[6; 32], &[7; 32], &[8; 32]);
        let new = [new_ml.verification_key.as_slice(), &new_pk.into_bytes()].concat();
        let (next, msg) = AccountPolicy::prepare(network, owner, Some(&prior), &new, true).unwrap();
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([9; 32]);
        let release = old_sk.try_sign_with_rng(&mut rng, msg.as_byte_slice(), RECOVER, false).unwrap();
        let ml = sign(&new_ml.signing_key, msg.as_byte_slice(), RECOVERY_POSSESSION, [10; 32]).unwrap();
        let slh = new_sk.try_sign_with_rng(&mut rng, msg.as_byte_slice(), RECOVERY_POSSESSION, false).unwrap();
        let possession = [ml.as_slice(), &slh].concat();
        assert_eq!(prior.recover(network, &old, &release, &new, &possession), Some(next));
        assert!(prior.recover(network, &old, &release, &new, ml.as_slice()).is_none());
        assert!(prior.recover(owner, &old, &release, &new, &possession).is_none());
        assert!(next.recover(network, &old, &release, &new, &possession).is_none());
    }

    #[test]
    fn spend_rechecks_policy_generation_and_freeze() {
        use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};

        let key = generate_key_pair([8; 32]);
        let keys = [key.verification_key.as_slice(), &[9; slh_dsa_shake_256s::PK_LEN]].concat();
        let owner = blake2b_512_address_payload(key.verification_key.as_slice());
        let (policy, _) = AccountPolicy::prepare(owner, owner, None, &keys, false).unwrap();
        let digest = Hash64::from_bytes([11; 64]);
        let domain = b"MISAKA/evm/spend/v1";
        let signature = sign(&key.signing_key, policy.operation_message(digest).as_byte_slice(), domain, [7; 32]).unwrap();
        assert!(policy.authorizes_spend(&keys, signature.as_slice(), digest, domain, true));
        assert!(!policy.authorizes_spend(&keys, signature.as_slice(), digest, domain, false));
        for changed in [
            AccountPolicy { generation: 1, ..policy },
            AccountPolicy { owner: digest, ..policy },
            AccountPolicy { require_both_for_spend: true, ..policy },
        ] {
            assert!(!changed.authorizes_spend(&keys, signature.as_slice(), digest, domain, true));
        }
    }

    #[test]
    fn enrollment_and_successors_bind_the_original_address_and_generation() {
        let network = Hash64::from_bytes([9; 64]);
        let mut keys = vec![1; MLDSA87VerificationKey::len() + slh_dsa_shake_256s::PK_LEN];
        let owner = blake2b_512_address_payload(&keys[..MLDSA87VerificationKey::len()]);
        let (original, first) = AccountPolicy::prepare(network, owner, None, &keys, false).unwrap();
        assert!(AccountPolicy::prepare(network, network, None, &keys, false).is_none());
        keys[0] ^= 1;
        assert!(AccountPolicy::prepare(network, owner, None, &keys, false).is_none());
        let (next, rotated) = AccountPolicy::prepare(network, owner, Some(&original), &keys, true).unwrap();
        assert_eq!((next.owner, next.generation), (owner, 1));
        assert_ne!(first, rotated);
        for (chain, prior, both) in [(owner, original, true), (network, original, false), (network, next, true)] {
            assert_ne!(AccountPolicy::prepare(chain, owner, Some(&prior), &keys, both).unwrap().1, rotated);
        }
        let exhausted = AccountPolicy { generation: u64::MAX, ..next };
        assert!(AccountPolicy::prepare(network, owner, Some(&exhausted), &keys, true).is_none());
        assert!(AccountPolicy::enroll(network, owner, Some(&original), &keys, &[], false).is_none());
    }
}
