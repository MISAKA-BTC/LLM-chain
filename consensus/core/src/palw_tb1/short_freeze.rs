//! Candidate common-duty publication gate. A profile must explicitly select it at registration.
use super::{rebootstrap::RecoveryPurpose, signatures};
use crate::{Hash64, api::ConsensusApi, palw_state_v2::PalwChainStateV2};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub const DOMAIN: &[u8] = b"MISAKA/TB1/common-duty/short-freeze/v1";
pub const TAG: &[u8; 8] = b"TB1SFR01";
const VOTE_BYTES: usize = 1 + 4627;
const MESSAGE_BYTES: usize = 6 * 64 + 1;
pub const CERTIFICATE_BYTES: usize = TAG.len() + MESSAGE_BYTES + 3 * VOTE_BYTES;

/// Supplied by the selected native close and its assignment, never by the certificate.
pub struct ShortFreeze {
    pub network: Hash64,
    pub ruleset: Hash64,
    pub assignment: Hash64,
    pub purpose: RecoveryPurpose,
    pub round: Hash64,
    pub close: Hash64,
    pub freeze_id: Hash64,
}

impl ShortFreeze {
    pub fn message(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(MESSAGE_BYTES);
        for value in [self.network, self.ruleset, self.assignment] {
            bytes.extend_from_slice(value.as_byte_slice());
        }
        bytes.push(self.purpose.ordinal() as u8);
        for value in [self.round, self.close, self.freeze_id] {
            bytes.extend_from_slice(value.as_byte_slice());
        }
        bytes
    }

    /// Confirm at least three selected-parent edges; blue score alone does not count edges.
    pub fn check_depth(&self, native: &dyn ConsensusApi, parent: Hash64) -> io::Result<()> {
        let close = native.get_header(self.close).map_err(io::Error::other)?;
        let tip = native.get_header(parent).map_err(io::Error::other)?;
        if tip.blue_score.checked_sub(close.blue_score).is_none_or(|n| n < 3)
            || tip.daa_score.checked_sub(close.daa_score).is_none_or(|n| n < 1)
        {
            return Err(io::Error::other("short TB1 close lacks blue or DAA depth"));
        }
        let mut cursor = parent;
        for _ in 0..3 {
            cursor = native.get_ghostdag_data(cursor).map_err(io::Error::other)?.selected_parent;
        }
        if cursor != self.close && !native.is_chain_ancestor_of(self.close, cursor).map_err(io::Error::other)? {
            return Err(io::Error::other("short TB1 close lacks selected-parent depth"));
        }
        Ok(())
    }

    /// The caller reconstructs this statement and the registration policy on the selected branch.
    pub fn check_certificate(
        &self,
        native: &dyn ConsensusApi,
        close_state: &PalwChainStateV2,
        parent: Hash64,
        certificate: &[u8],
    ) -> io::Result<()> {
        if close_state.last_point().is_none_or(|point| point.block != self.close) {
            return Err(io::Error::other("TB1 vote keys from another close"));
        }
        self.check_depth(native, parent)?;
        self.check_votes(certificate, |seat| {
            let key = close_state
                .tb1_common_duty_keys(self.assignment, seat)?
                .ok_or_else(|| io::Error::other("missing selected TB1 signing key"))?;
            if key.network != self.network || key.assignment != self.assignment || key.seat != seat {
                return Err(io::Error::other("TB1 signing key does not belong to frozen seat"));
            }
            Ok(MLDSA87VerificationKey::new(key.signing_key))
        })
    }

    fn check_votes(
        &self,
        certificate: &[u8],
        mut selected_key: impl FnMut(u8) -> io::Result<MLDSA87VerificationKey>,
    ) -> io::Result<()> {
        let message = self.message();
        let votes = certificate
            .strip_prefix(TAG.as_slice())
            .and_then(|p| p.strip_prefix(message.as_slice()))
            .filter(|v| v.len() == 3 * VOTE_BYTES)
            .ok_or_else(|| io::Error::other("incorrect TB1 freeze statement or quorum"))?;
        let mut last = None;
        for vote in votes.chunks_exact(VOTE_BYTES) {
            let seat = vote[0];
            if seat >= 4 || last.is_some_and(|previous| seat <= previous) {
                return Err(io::Error::other("invalid TB1 freeze signer order"));
            }
            if !signatures::verify(&selected_key(seat)?, &vote[1..], &message, DOMAIN) {
                return Err(io::Error::other("invalid TB1 freeze approval"));
            }
            last = Some(seat);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn exactly_three_ordered_seats_approve_one_statement() {
        let id = Hash64::from_u64_word;
        let mut freeze = ShortFreeze {
            network: id(1),
            ruleset: id(2),
            assignment: id(3),
            purpose: RecoveryPurpose::Exec,
            round: id(4),
            close: id(5),
            freeze_id: id(6),
        };
        let keys = [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
        let mut cert = TAG.to_vec();
        let message = freeze.message();
        cert.extend_from_slice(&message);
        let key = |seat: u8| Ok(MLDSA87VerificationKey::new(keys[seat as usize].verification_key.as_slice().try_into().unwrap()));
        for seat in [0, 2, 3] {
            cert.push(seat);
            cert.extend_from_slice(ml_dsa_87::sign(&keys[seat as usize].signing_key, &message, DOMAIN, [0; 32]).unwrap().as_slice());
        }
        assert_eq!(cert.len(), CERTIFICATE_BYTES);
        assert!(freeze.check_votes(&cert, key).is_ok());
        assert!(freeze.check_votes(&cert[..cert.len() - VOTE_BYTES], key).is_err());
        let second = TAG.len() + message.len() + VOTE_BYTES;
        cert[second] = 0;
        assert!(freeze.check_votes(&cert, key).is_err());
        cert[second] = 2;
        freeze.purpose = RecoveryPurpose::Panel;
        assert!(freeze.check_votes(&cert, key).is_err());
        freeze.purpose = RecoveryPurpose::Exec;
        freeze.close = id(7);
        cert[TAG.len()..TAG.len() + message.len()].copy_from_slice(&freeze.message());
        assert!(freeze.check_votes(&cert, key).is_err());
    }
}
