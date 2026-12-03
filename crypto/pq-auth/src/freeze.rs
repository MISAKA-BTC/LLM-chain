//! Dedicated decision for halting new authorizations with a compromised normal signature scheme.
use crate::{SignaturePolicy, verify};
use fips205::slh_dsa_shake_256s as slh;
use kaspa_hashes::{Hash64, blake2b_512_keyed};
use std::collections::BTreeSet;

const DOMAIN: &[u8] = b"MISAKA/crypto/emergency-freeze/v1";

/// The caller obtains the ordered recovery keys and current generation from selected-parent state.
pub struct FreezeContext<'a> {
    pub network: Hash64,
    pub parent: Hash64,
    pub generation: u64,
    pub recovery_keys: &'a [[u8; slh::PK_LEN]],
}

pub fn valid_roster(keys: &[[u8; slh::PK_LEN]]) -> bool {
    (4..=64).contains(&keys.len())
        && (keys.len() - 1) % 3 == 0
        && keys.iter().collect::<BTreeSet<_>>().len() == keys.len()
}

impl FreezeContext<'_> {
    /// Only ML-DSA-87 can be halted by this version. The committed target byte
    /// cannot encode issuance, roster replacement, reactivation or asset transfer.
    pub fn message(&self, activation_daa: u64) -> Option<Hash64> {
        let seats = self.recovery_keys.len();
        if !valid_roster(self.recovery_keys) {
            return None;
        }
        let mut bytes = vec![1]; // v1 target ID for ML-DSA-87
        bytes.extend_from_slice(self.network.as_byte_slice());
        bytes.extend_from_slice(self.parent.as_byte_slice());
        bytes.extend_from_slice(&self.generation.to_be_bytes());
        bytes.extend_from_slice(&activation_daa.to_be_bytes());
        bytes.push(seats as u8);
        for key in self.recovery_keys {
            bytes.extend_from_slice(key);
        }
        Some(blake2b_512_keyed(DOMAIN, &bytes))
    }

    /// The signature domain, signer order and message are independent of model ballots.
    pub fn authorizes_mldsa_freeze(&self, current_daa: u64, activation_daa: u64, votes: &[(u8, &[u8])]) -> bool {
        let seats = self.recovery_keys.len();
        if activation_daa <= current_daa
            || votes.len() > seats
            || seats < 4
            || votes.len() < 2 * ((seats - 1) / 3) + 1
            || votes.windows(2).any(|rows| rows[0].0 >= rows[1].0)
            || votes.iter().any(|(i, sig)| usize::from(*i) >= seats || sig.len() != slh::SIG_LEN)
        {
            return false;
        }
        let Some(message) = self.message(activation_daa) else { return false };
        votes.iter().all(|(index, signature)| {
            verify(
                SignaturePolicy::SlhDsaShake256s,
                &self.recovery_keys[usize::from(*index)],
                signature,
                message.as_byte_slice(),
                DOMAIN,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_enrolled_recovery_seats_can_only_halt_the_signed_branch_and_boundary() {
        use fips205::traits::{KeyGen, SerDes, Signer};
        use rand_core::SeedableRng;

        let seats = [1u8, 2, 3, 4].map(|seat| {
            slh::KG::keygen_from_seed(&[seat; 32], &[seat + 4; 32], &[seat + 8; 32])
        });
        let keys = seats.each_ref().map(|(key, _)| key.clone().into_bytes());
        let authority = FreezeContext {
            network: Hash64::from_u64_word(11),
            parent: Hash64::from_u64_word(12),
            generation: 1,
            recovery_keys: &keys,
        };
        let message = authority.message(21).unwrap();
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([19; 32]);
        let signatures = [0usize, 1, 3].map(|seat| {
            seats[seat].1.try_sign_with_rng(&mut rng, message.as_byte_slice(), DOMAIN, false).unwrap()
        });
        let votes = [(0, signatures[0].as_slice()), (1, signatures[1].as_slice()), (3, signatures[2].as_slice())];
        assert!(authority.authorizes_mldsa_freeze(20, 21, &votes));
        assert!(!authority.authorizes_mldsa_freeze(21, 21, &votes));
        assert!(!authority.authorizes_mldsa_freeze(20, 22, &votes));
        assert!(!authority.authorizes_mldsa_freeze(20, 21, &votes[..2]));
        assert!(!authority.authorizes_mldsa_freeze(20, 21, &[votes[0], votes[0], votes[2]]));
        let sibling = FreezeContext { parent: Hash64::from_u64_word(13), ..authority };
        assert!(!sibling.authorizes_mldsa_freeze(20, 21, &votes));
    }

    #[test]
    fn freeze_binds_the_roster_chain_generation_and_boundary() {
        let keys = [[1; 64], [2; 64], [3; 64], [4; 64]];
        let ctx = FreezeContext {
            network: Hash64::from_bytes([11; 64]),
            parent: Hash64::from_bytes([12; 64]),
            generation: 2,
            recovery_keys: &keys,
        };
        let msg = ctx.message(13).unwrap();
        assert_ne!(Some(msg), ctx.message(14));
        assert_ne!(Some(msg), FreezeContext { generation: 3, ..ctx }.message(13));
        assert_ne!(Some(msg), FreezeContext { network: ctx.parent, ..ctx }.message(13));
        assert_eq!(FreezeContext { recovery_keys: &[[1; 64]; 4], ..ctx }.message(13), None);
        assert!(!ctx.authorizes_mldsa_freeze(12, 13, &[]));
    }
}
