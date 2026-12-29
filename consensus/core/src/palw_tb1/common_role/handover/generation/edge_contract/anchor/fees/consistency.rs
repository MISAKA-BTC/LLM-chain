//! Pre-cut terms for one common VSS Consistent publication. The commitment
//! is not a transaction ID, a signature, or an executable lifecycle payload.
//! It needs a separate payer consent and an authenticated selected parent.
use crate::{
    Hash64,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    palw_tb1::vss_public::{COMMON_PUBLIC_CONTEXT, VssBroadcast, common_broadcast_message},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const PACKET_BYTES: usize = 8 + 64 + 64 + 4 + 4 + 1 + MLDSA87_SIGNATURE_LEN;
const DOMAIN: &[u8] = b"MISAKA/TB1/selected-book/consistent-fee/v1";

/// The round commits to the accepted handover, purpose and schedule.
/// Neither the payer nor the transaction supplies the active cut.
#[derive(Clone, Copy)]
pub struct Duty {
    round: Hash64,
    dealer: u8,
    sender: u8,
}

impl Duty {
    pub fn new(round: Hash64, dealer: usize, sender: usize) -> Option<Self> {
        if round == Hash64::default() || dealer >= 4 || sender >= 4 {
            return None;
        }
        Some(Self { round, dealer: dealer as u8, sender: sender as u8 })
    }

    pub fn name(&self) -> String {
        format!("vss-{}-{}-{}-2-0.packet", self.round, self.dealer, self.sender)
    }

    pub fn commitment(&self, point: TransactionOutpoint, payer: Hash64, change: u64, mass: u64) -> Option<Hash64> {
        if point.transaction_id == Hash64::default() || payer == Hash64::default() || change == 0 {
            return None;
        }
        let digest = Sha3_512::new()
            .chain_update(DOMAIN)
            .chain_update(self.round.as_byte_slice())
            .chain_update([self.dealer, self.sender])
            .chain_update(point.transaction_id.as_byte_slice())
            .chain_update(point.index.to_le_bytes())
            .chain_update(payer.as_byte_slice())
            .chain_update(change.to_le_bytes())
            .chain_update(mass.to_le_bytes())
            .finalize();
        Some(Hash64::from_bytes(digest.into()))
    }

    pub fn verifies(&self, cut: Hash64, key: &[u8; 2592], packet: &[u8]) -> bool {
        if cut == Hash64::default() || packet.len() != PACKET_BYTES {
            return false;
        }
        let body =
            common_broadcast_message(&self.round.as_bytes(), self.dealer.into(), self.sender.into(), cut, VssBroadcast::Consistent);
        let Some(signature) = packet.strip_prefix(body.as_slice()).and_then(|s| s.try_into().ok()) else {
            return false;
        };
        misaka_pq_auth::ml87::verify(&MLDSA87VerificationKey::new(*key), &body, COMMON_PUBLIC_CONTEXT, &MLDSA87Signature::new(signature)).is_ok()
    }

    /// Compare the actual carrier with the reservation before signing and
    /// again at admission. The ordinary payer script must still be verified.
    pub fn matches(&self, expected: Hash64, cut: Hash64, keys: &[[u8; 2592]; 4], tx: &Transaction, signed: bool) -> bool {
        let ([input], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
            return false;
        };
        let Some(payer) = p2pkh_mldsa87_payload(&output.script_public_key) else {
            return false;
        };
        tx.version == TX_VERSION
            && tx.lock_time == 0
            && tx.gas == 0
            && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && input.sequence == MAX_TX_IN_SEQUENCE_NUM
            && input.sig_op_count == 1
            && input.signature_script.is_empty() != signed
            && tx.payload.len() == PACKET_BYTES
            && self.commitment(input.previous_outpoint, payer, output.value, tx.mass()) == Some(expected)
            && tx.id_is_current()
            && self.verifies(cut, &keys[self.sender as usize], &tx.payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{TransactionInput, TransactionOutput},
    };

    #[test]
    fn fixed_before_cut_rechecked_after_cut() {
        let id = |v| Hash64::from_bytes([v; 64]);
        let point = TransactionOutpoint::new(id(1), 4);
        let duty = Duty::new(id(2), 1, 3).unwrap();
        assert!(Duty::new(id(0), 1, 3).is_none());
        assert!(Duty::new(id(2), 4, 3).is_none());
        assert!(Duty::new(id(2), 1, 4).is_none());
        let expected = duty.commitment(point, id(3), 98, 7).unwrap();
        let key = ml_dsa_87::generate_key_pair([90; 32]);
        let mut keys = [[0; 2592]; 4];
        keys[3].copy_from_slice(key.verification_key.as_slice());
        let mut msg = common_broadcast_message(&id(2).as_bytes(), 1, 3, id(4), VssBroadcast::Consistent);
        let sig = ml_dsa_87::sign(&key.signing_key, &msg, COMMON_PUBLIC_CONTEXT, [0; 32]).unwrap();
        msg.extend_from_slice(sig.as_slice());
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(point, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
            vec![TransactionOutput::new(98, p2pkh_mldsa87_spk(&id(3).as_bytes()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
            0,
            msg,
        )
        .with_mass(7);
        assert!(duty.matches(expected, id(4), &keys, &tx, false));
        assert!(!duty.matches(expected, id(4), &keys, &tx, true));
        tx.inputs[0].signature_script.push(1);
        assert!(duty.matches(expected, id(4), &keys, &tx, true));
        assert!(!duty.matches(expected, id(5), &keys, &tx, true));
        assert!(!duty.matches(tx.id(), id(4), &keys, &tx, true));
        for other in [Duty::new(id(6), 1, 3), Duty::new(id(2), 0, 3), Duty::new(id(2), 1, 0)] {
            assert!(!other.unwrap().matches(expected, id(4), &keys, &tx, true));
        }
        for change in 0..13 {
            let mut altered = tx.clone();
            match change {
                0 => altered.inputs[0].previous_outpoint.index += 1,
                1 => altered.outputs[0].value -= 1,
                2 => altered.outputs[0].script_public_key = p2pkh_mldsa87_spk(&id(7).as_bytes()),
                3 => altered.set_mass(8),
                4 => altered.inputs[0].sequence -= 1,
                5 => altered.inputs[0].sig_op_count = 2,
                6 => altered.inputs.push(tx.inputs[0].clone()),
                7 => altered.outputs.push(tx.outputs[0].clone()),
                8 => altered.payload[145] ^= 1,
                9 => altered.payload[144] = 1,
                10 => altered.gas += 1,
                11 => altered.lock_time += 1,
                _ => altered.payload.push(0),
            }
            altered.finalize();
            assert!(!duty.matches(expected, id(4), &keys, &altered, true), "{change}");
        }
    }
}
