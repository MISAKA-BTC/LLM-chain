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

impl FreezeContext<'_> {
    /// Only ML-DSA-87 can be halted by this version. The committed target byte
    /// cannot encode issuance, roster replacement, reactivation or asset transfer.
    pub fn message(&self, activation_daa: u64) -> Option<Hash64> {
        let seats = self.recovery_keys.len();
        if !(4..=64).contains(&seats) || (seats - 1) % 3 != 0 || self.recovery_keys.iter().collect::<BTreeSet<_>>().len() != seats {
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
