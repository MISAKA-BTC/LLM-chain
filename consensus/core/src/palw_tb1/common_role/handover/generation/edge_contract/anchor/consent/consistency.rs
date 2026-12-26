//! Distinct from an exact transaction approval. Authorizes locking the
//! specified inputs for phase two only. Never a payer script witness.
use super::super::fees::preflight::ConsistencyFee;
use super::{Consent, invalid};
use crate::Hash64;
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub const DOMAIN: &[u8] = b"MISAKA/TB1/selected-book/consistent-payer/v1";

pub struct Challenge {
    pub digest: Hash64,
    pub payers: Vec<Hash64>,
}

impl Challenge {
    /// The controller derives the record and scopes from the selected
    /// projection. No signer-supplied digest is trusted at admission.
    pub(crate) fn derive(
        parent: Hash64,
        root: Hash64,
        record: &[u8],
        fees: &[ConsistencyFee],
        scopes: &[Hash64],
        total_cap: u64,
    ) -> io::Result<Self> {
        if parent == Hash64::default()
            || root == Hash64::default()
            || record.is_empty()
            || scopes.len() != fees.len()
            || fees.is_empty()
            || fees.len() > super::super::super::book::MAX_COINS
        {
            return Err(invalid());
        }
        let mut hash = Sha3_512::new();
        hash.update(DOMAIN);
        hash.update(parent.as_byte_slice());
        hash.update(root.as_byte_slice());
        hash.update((record.len() as u64).to_le_bytes());
        hash.update(record);
        hash.update(total_cap.to_le_bytes());
        hash.update((fees.len() as u64).to_le_bytes());
        let mut seen = BTreeSet::new();
        let mut points = BTreeSet::new();
        let mut payers = Vec::new();
        let mut left = total_cap;
        for (f, scope) in fees.iter().zip(scopes) {
            if *scope == Hash64::default()
                || f.payer == Hash64::default()
                || f.point.transaction_id == Hash64::default()
                || f.fee == 0
                || f.fee > f.cap
                || f.change == 0
                || f.change.checked_add(f.fee).is_none()
                || f.dealer >= 4
                || f.sender >= 4
                || !points.insert((f.point.transaction_id, f.point.index))
            {
                return Err(invalid());
            }
            left = left.checked_sub(f.fee).ok_or_else(invalid)?;
            if seen.insert(f.payer) {
                payers.push(f.payer);
            }
            hash.update(scope.as_byte_slice());
            hash.update([f.purpose.ordinal() as u8, f.dealer, f.sender]);
            hash.update(f.point.transaction_id.as_byte_slice());
            hash.update(f.point.index.to_le_bytes());
            hash.update(f.payer.as_byte_slice());
            for value in [f.fee, f.change, f.mass, f.cap] {
                hash.update(value.to_le_bytes());
            }
        }
        Ok(Self { digest: Hash64::from_bytes(hash.finalize().into()), payers })
    }
    pub fn verify(&self, consents: &[Consent<'_>]) -> io::Result<()> {
        super::verify_payers(&self.payers, self.digest, DOMAIN, consents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_tb1::rebootstrap::RecoveryPurpose, tx::TransactionOutpoint};
    use libcrux_ml_dsa::ml_dsa_87;
    #[test]
    fn pre_cut_consent_is_ordered_branch_bound_and_not_an_exact_id_approval() {
        let id = |i| Hash64::from_bytes([i; 64]);
        let keys = [5, 8].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
        let payers = keys.each_ref().map(|k| kaspa_hashes::blake2b_512_address_payload(k.verification_key.as_slice()));
        let fees = [0, 1, 2].map(|i| ConsistencyFee {
            purpose: RecoveryPurpose::Role,
            dealer: i,
            sender: 0,
            point: TransactionOutpoint::new(id(1), i.into()),
            payer: payers[i as usize % 2],
            fee: 4,
            change: 23,
            mass: 5,
            cap: 6,
        });
        let scopes = [id(7), id(8), id(9)];
        let make = |fees: &[ConsistencyFee], scopes: &[Hash64], cap| Challenge::derive(id(2), id(3), b"record", fees, scopes, cap);
        let first = make(&fees, &scopes, 12).unwrap();
        assert_eq!(first.payers, payers);
        let sigs = keys.each_ref().map(|k| ml_dsa_87::sign(&k.signing_key, first.digest.as_byte_slice(), DOMAIN, [0; 32]).unwrap());
        let consent = |i: usize| Consent {
            key: keys[i].verification_key.as_slice().try_into().unwrap(),
            signature: sigs[i].as_slice().try_into().unwrap(),
        };
        let both = [consent(0), consent(1)];
        first.verify(&both).unwrap();
        assert!(first.verify(&[consent(1), consent(0)]).is_err());
        assert!(first.verify(&both[..1]).is_err());
        assert!(super::super::verify_payers(&payers, first.digest, super::super::DOMAIN, &both).is_err());
        assert!(make(&fees, &scopes, 11).is_err());
        assert!(make(&fees, &scopes, 13).unwrap().verify(&both).is_err());
        assert!(make(&fees, &[id(7), id(9), id(8)], 12).unwrap().verify(&both).is_err());
        assert!(Challenge::derive(id(4), id(3), b"record", &fees, &scopes, 12).unwrap().verify(&both).is_err());
        let mut changed = fees;
        changed[1].purpose = RecoveryPurpose::Panel;
        assert!(make(&changed, &scopes, 12).unwrap().verify(&both).is_err());
        changed[1].point = fees[0].point;
        assert!(make(&changed, &scopes, 12).is_err());
    }
}
