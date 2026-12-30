//! Dedicated service balances are separate from the ordinary native fee.
//! The output removed by UTXO admission backs exactly one account. A
//! recipient-only balance does not attest that a payout has been mined.
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ServiceBalance {
    pub opening: u64,
    pub held: u64,
    pub occupation_burn: u64,
    pub delivery: Vec<(Position, Hash64, u64)>,
    pub judgment: Option<(Hash64, u64)>,
    pub storage: BTreeMap<Hash64, u64>,
    pub refund: Option<(Hash64, u64)>,
}
impl ServiceBalance {
    /// Every release records the refund, including zero. Its storage
    /// shares replace the upload hold and cannot coexist with that hold.
    pub(super) fn retained(&self) -> io::Result<u64> {
        if self.refund.is_none() && (self.judgment.is_some() || !self.storage.is_empty()) || self.refund.is_some() && self.held != 0 {
            return Err(invalid());
        }
        self.storage.values().copied().try_fold(self.held, u64::checked_add).ok_or_else(invalid)
    }

    fn due(&self) -> io::Result<u64> {
        self.delivery
            .iter()
            .map(|p| p.2)
            .chain(self.judgment.map(|p| p.1))
            .chain(self.refund.map(|p| p.1))
            .try_fold(0u64, u64::checked_add)
            .ok_or_else(invalid)
    }

    pub(super) fn deposit(&self) -> io::Result<upload::DepositAtCut> {
        let held = self.retained()?;
        let due = self.due()?;
        if crate::palw_native_settlement_v1::conditional::remaining(self.opening, due, 0, self.occupation_burn) != Some(held) {
            return Err(invalid());
        }
        Ok(upload::DepositAtCut {
            opening: self.opening,
            burned: self.occupation_burn,
            parts: self.delivery.len(),
            due,
            held,
            released: self.refund.is_some(),
        })
    }

    pub(super) fn checked_due(&self) -> io::Result<u64> {
        Ok(self.deposit()?.due)
    }

    /// At a missed publication a G14 upload can still be live. Carry its
    /// residual balance, or the storage shares after release, never both.
    pub(super) fn prior(&self, paid: u64, credited: u64) -> io::Result<court::settlement::Prior> {
        let held = self.retained()?;
        if self.refund.is_none() && (held == 0 || self.delivery.is_empty()) {
            return Err(invalid());
        }
        court::settlement::Prior::dedicated(self.opening, self.occupation_burn, held, self.due()?, paid, credited)
    }

    pub(super) fn derive(book: &Book, id: Case) -> io::Result<Self> {
        let entry = book.entries.get(&id).ok_or_else(invalid)?;
        let quote = &entry.start.quote;
        let mut result =
            Self { opening: quote.total()?, occupation_burn: quote.occupation()?, held: entry.remaining, ..Self::default() };
        for (i, part) in entry.parts.iter().enumerate() {
            if part.case != id
                || part.index as usize != i
                || part.generation != entry.start.generation
                || part.fee_recipient == Hash64::default()
            {
                return Err(invalid());
            }
            result.delivery.push((part.accepted, part.fee_recipient, *quote.delivery.get(i).ok_or_else(invalid)?));
        }
        if book.releases.contains_key(&id) {
            let (release, shares) = book.checked_storage(id)?;
            if result.delivery != release.delivery {
                return Err(invalid());
            }
            result.held = 0;
            result.judgment = release.adjudicator.map(|to| (to, release.fees.adjudication));
            // Generic books can apportion a failed share. Native Publish,
            // First and Next grant no individual forfeiture authority.
            // Reject even a zero-valued forfeiture before projecting
            // a refund, independently of equal total or payee.
            for (recipient, share) in shares {
                use court::settlement::StorageAllocation;
                let amount = match share {
                    StorageAllocation::Zero => 0,
                    StorageAllocation::Reserved(amount) => amount,
                    StorageAllocation::Returned(_) => return Err(invalid()),
                };
                result.storage.insert(recipient, amount);
            }
            if result.storage != release.fees.storage {
                return Err(invalid());
            }
            result.refund = Some((release.refund, release.fees.refund));
        }
        result.checked_due()?;
        Ok(result)
    }
}

pub(super) fn derive(book: &Book) -> io::Result<BTreeMap<Hash64, ServiceBalance>> {
    let mut balances = BTreeMap::new();
    for (&case, e) in &book.entries {
        if balances.insert(e.start.source, ServiceBalance::derive(book, case)?).is_some() {
            return Err(invalid());
        }
    }
    Ok(balances)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prior_during_upload_preserves_the_delivery_charge_without_refunding_the_balance() {
        let h = Hash64::from_u64_word;
        let at = Position { block: h(1), group: 0, order: 1, ms: 100 };
        let mut b = ServiceBalance { opening: 30, occupation_burn: 10, held: 15, delivery: vec![(at, h(2), 5)], ..Default::default() };
        for (paid, queued) in [(5, 0), (0, 5)] {
            let p = b.prior(paid, queued).unwrap();
            assert_eq!((p.burned, p.other_obligations, p.paid, p.credited), (10, 15, paid, queued));
        }
        assert!(b.prior(5, 5).is_err());
        b.held = 10;
        b.storage.insert(h(3), 5);
        assert!(b.prior(5, 0).is_err());
        b.refund = Some((h(4), 0));
        assert!(b.prior(5, 0).is_err());
        b.held = 0;
        b.refund = Some((h(4), 10));
        assert_eq!(b.prior(5, 10).unwrap().other_obligations, 5);
    }

    #[test]
    fn a_recipient_credit_and_refund_cannot_wrap_or_count_a_hold_twice() {
        let user = Hash64::from_u64_word(3);
        let mut b = ServiceBalance { opening: 32, occupation_burn: 5, held: 27, ..Default::default() };
        assert_eq!(b.checked_due().unwrap(), 0);
        b.storage.insert(user, 5);
        b.held = 22;
        assert!(b.checked_due().is_err()); // Balanced, but no release.
        b.refund = Some((user, 0));
        assert!(b.checked_due().is_err()); // Still balanced, but two kinds of hold.
        b.refund = Some((user, 22));
        assert!(b.checked_due().is_err());
        b.held = 0;
        assert_eq!(b.checked_due().unwrap(), 22);
        b.occupation_burn -= 1;
        assert!(b.checked_due().is_err());
        b.occupation_burn += 1;
        b.storage.insert(user, u64::MAX);
        assert!(b.checked_due().is_err());
        b.storage.insert(Hash64::from_u64_word(4), 1);
        assert!(b.checked_due().is_err());
    }
}
