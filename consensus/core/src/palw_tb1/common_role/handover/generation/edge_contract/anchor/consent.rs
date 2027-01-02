//! Payer consent to reserve a specific set of outputs. This never replaces
//! a transaction witness or authorizes a different duty, refund or debit.
pub mod consistency;
use super::fees::HolderBudget;
use crate::{
    Hash64,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    tx::TransactionOutpoint,
};
use kaspa_hashes::blake2b_512_address_payload;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub const DOMAIN: &[u8] = b"MISAKA/TB1/selected-book/payer-consent/v1";

pub struct Consent<'a> {
    pub key: &'a [u8; MLDSA87_PUBKEY_LEN],
    pub signature: &'a [u8; MLDSA87_SIGNATURE_LEN],
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "TB1 reservation payer consent or fee scope mismatch")
}

/// Ordered exactly like the native reservation's ROLE and optional paid
/// batches. The first appearance of each payer fixes its signature position.
pub struct Challenge {
    pub digest: Hash64,
    pub payers: Vec<Hash64>,
}

impl Challenge {
    pub(crate) fn derive(parent: Hash64, root: Hash64, record: &[u8], budget: &HolderBudget<'_>) -> io::Result<Self> {
        let count = budget.quotes.len();
        if parent == Hash64::default()
            || root == Hash64::default()
            || record.is_empty()
            || count == 0
            || count > super::super::book::MAX_COINS
        {
            return Err(invalid());
        }
        // Record includes genesis, rules, authority-bound ROLE round,
        // accepting child, reservation terms, all owners and exact outpoints.
        let mut hash = Sha3_512::new();
        hash.update(DOMAIN);
        hash.update(parent.as_byte_slice());
        hash.update(root.as_byte_slice());
        hash.update((record.len() as u64).to_le_bytes());
        hash.update(record);
        hash.update(budget.total_cap.to_le_bytes());
        hash.update((count as u64).to_le_bytes());
        let mut remaining = budget.total_cap;
        let mut seen = BTreeSet::new();
        let mut points = BTreeSet::new();
        let mut payers = Vec::new();
        for quote in budget.quotes {
            let tx = quote.unsigned;
            let ([input], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
            let TransactionOutpoint { transaction_id, index } = input.previous_outpoint;
            if !points.insert((transaction_id, index))
                || !input.signature_script.is_empty()
                || quote.packet.is_empty()
                || tx.payload.as_slice() != quote.packet
                || quote.reservation == Hash64::default()
                || quote.payer_address == Hash64::default()
                || p2pkh_mldsa87_payload(&output.script_public_key) != Some(quote.payer_address)
                || quote.fee == 0
                || quote.fee > quote.cap
                || quote.change == 0
                || quote.change != output.value
                || quote.change.checked_add(quote.fee).is_none()
                || !tx.id_is_current()
            {
                return Err(invalid());
            }
            remaining = remaining.checked_sub(quote.fee).ok_or_else(invalid)?;
            if seen.insert(quote.payer_address) {
                payers.push(quote.payer_address);
            }
            hash.update(quote.reservation.as_byte_slice());
            hash.update(quote.payer_address.as_byte_slice());
            hash.update(quote.cap.to_le_bytes());
            hash.update(quote.fee.to_le_bytes());
            hash.update(quote.change.to_le_bytes());
            hash.update(crate::hashing::tx::hash(tx).as_byte_slice());
        }
        Ok(Self { digest: Hash64::from_bytes(hash.finalize().into()), payers })
    }

    pub fn verify(&self, consents: &[Consent<'_>]) -> io::Result<()> {
        verify_payers(&self.payers, self.digest, DOMAIN, consents)
    }
}

fn verify_payers(payers: &[Hash64], digest: Hash64, domain: &[u8], consents: &[Consent<'_>]) -> io::Result<()> {
    if payers.is_empty() || consents.len() != payers.len() {
        return Err(invalid());
    }
    for (address, consent) in payers.iter().zip(consents) {
        if blake2b_512_address_payload(consent.key) != *address
            || !crate::palw_tb1::signatures::verify(
                &MLDSA87VerificationKey::new(*consent.key),
                consent.signature,
                digest.as_byte_slice(),
                domain,
            )
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::fees::HolderQuote;
    use super::*;
    use crate::{
        constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
        mldsa87_primitives::p2pkh_mldsa87_spk,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{Transaction, TransactionInput, TransactionOutput},
    };
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn every_distinct_payer_signs_the_same_exact_reservation_once() {
        let keys = [17, 19].map(|n| ml_dsa_87::generate_key_pair([n; 32]));
        let addresses = keys.each_ref().map(|k| blake2b_512_address_payload(k.verification_key.as_slice()));
        let id = |n| Hash64::from_bytes([n; 64]);
        let txs = [0, 1, 2].map(|n| {
            Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(TransactionOutpoint::new(id(7), n), vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
                vec![TransactionOutput::new(92, p2pkh_mldsa87_spk(&addresses[n as usize % 2].as_bytes()))],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![1],
            )
        });
        let quotes = [0, 1, 2].map(|i| HolderQuote {
            reservation: id(if i == 0 { 3 } else { 4 }),
            payer_address: addresses[i % 2],
            packet: &[1],
            unsigned: &txs[i],
            fee: 8,
            change: 92,
            cap: 10,
        });
        let mut budget = HolderBudget { quotes: &quotes, total_cap: 24 };
        let first = Challenge::derive(id(1), id(2), &[5], &budget).unwrap();
        assert_eq!(first.payers, addresses);
        let sigs = keys.each_ref().map(|k| ml_dsa_87::sign(&k.signing_key, first.digest.as_byte_slice(), DOMAIN, [98; 32]).unwrap());
        let consent = |i: usize| Consent {
            key: keys[i].verification_key.as_slice().try_into().unwrap(),
            signature: sigs[i].as_slice().try_into().unwrap(),
        };
        let both = [consent(0), consent(1)];
        first.verify(&both).unwrap();
        assert!(first.verify(&both[..1]).is_err());
        assert!(first.verify(&[consent(1), consent(0)]).is_err());
        assert!(first.verify(&[consent(0), consent(0)]).is_err());
        for (parent, root, body) in [(8, 2, 5), (1, 9, 5), (1, 2, 6)] {
            assert!(Challenge::derive(id(parent), id(root), &[body], &budget).unwrap().verify(&both).is_err());
        }
        budget.total_cap = 23;
        assert!(Challenge::derive(id(1), id(2), &[5], &budget).is_err());
        budget.total_cap = 25;
        assert!(Challenge::derive(id(1), id(2), &[5], &budget).unwrap().verify(&both).is_err());
    }
}
