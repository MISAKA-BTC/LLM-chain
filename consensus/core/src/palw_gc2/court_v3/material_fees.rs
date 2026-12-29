//! Read-only identity of all retained G14 material charges. Each distinct
//! transaction occurs once even when it paid for several coordinates.
//! This is neither a payment instruction nor a consensus state field.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialFees {
    pub basis: Hash64,
    pub count: u64,
    pub total: u64,
}

impl MaterialAccount {
    pub fn fee_basis_v3(&self, claim: Hash64) -> io::Result<Option<MaterialFees>> {
        if self.charges.is_empty() {
            return Ok(None);
        }
        if claim == Hash64::default() {
            return Err(invalid());
        }
        let count = u64::try_from(self.charges.len()).map_err(|_| invalid())?;
        let total = self.paid()?;
        let mut hash = Sha3_512::new();
        hash.update(b"GC2CRT03/material-fees/v1");
        hash.update(claim.as_byte_slice());
        hash.update(count.to_le_bytes());
        for (id, c) in &self.charges {
            if c.amount == 0 || !nonzero(&[*id, c.block, c.payer]) {
                return Err(invalid());
            }
            hash.update(id.as_byte_slice());
            hash.update(c.block.as_byte_slice());
            hash.update(c.daa.to_le_bytes());
            hash.update(c.ms.to_le_bytes());
            hash.update([u8::from(c.response), u8::from(c.reference)]);
            hash.update(c.input.transaction_id.as_byte_slice());
            hash.update(c.input.index.to_le_bytes());
            hash.update(c.payer.as_byte_slice());
            hash.update(c.amount.to_le_bytes());
        }
        let basis = Hash64::from_bytes(hash.finalize().into());
        Ok(Some(MaterialFees { basis, count, total }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_material_reference_changes_the_basis_even_when_the_total_is_identical() {
        let h = Hash64::from_u64_word;
        let mut account = MaterialAccount::default();
        assert_eq!(account.fee_basis_v3(h(1)).unwrap(), None);
        for i in 1..=33 {
            account.charges.insert(
                h(i),
                MaterialCharge {
                    block: h(10 + i),
                    daa: i,
                    ms: 90,
                    response: false,
                    reference: false,
                    input: crate::tx::TransactionOutpoint::new(h(i + 50), 1),
                    payer: h(100),
                    amount: 2,
                },
            );
        }
        let old = account.fee_basis_v3(h(1)).unwrap().unwrap();
        assert_eq!((old.count, old.total), (33, 66));
        let key = *account.charges.keys().next_back().unwrap();
        let original = account.charges[&key];
        for other in [
            MaterialCharge { reference: true, ..original },
            MaterialCharge { payer: h(101), ..original },
            MaterialCharge { block: h(102), ..original },
            MaterialCharge { ms: 91, ..original },
        ] {
            account.charges.insert(key, other);
            let next = account.fee_basis_v3(h(1)).unwrap().unwrap();
            assert_eq!(old.total, next.total);
            assert_ne!(old.basis, next.basis);
        }
        account.charges.insert(key, MaterialCharge { amount: u64::MAX, ..original });
        assert!(account.fee_basis_v3(h(1)).is_err());
    }
}
