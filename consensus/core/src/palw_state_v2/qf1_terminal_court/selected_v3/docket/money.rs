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
    pub(super) fn retained(&self) -> io::Result<u64> {
        self.storage.values().copied().try_fold(self.held, u64::checked_add).ok_or_else(invalid)
    }

    pub(super) fn total(&self) -> io::Result<u64> {
        self.delivery
            .iter()
            .map(|p| p.2)
            .chain(self.storage.values().copied())
            .chain(self.judgment.map(|p| p.1))
            .chain(self.refund.map(|p| p.1))
            .chain([self.held, self.occupation_burn])
            .try_fold(0u64, u64::checked_add)
            .ok_or_else(invalid)
    }

    /// At a missed publication a G14 upload can still be live. Carry its
    /// residual balance, or the storage shares after release, never both.
    pub(super) fn prior(&self, paid: u64, credited: u64) -> io::Result<court::settlement::Prior> {
        let held = self.retained()?;
        if self.refund.is_none() && (self.held == 0 || self.judgment.is_some() || !self.storage.is_empty() || self.delivery.is_empty())
            || self.refund.is_some() && self.held != 0
            || self.total()? != self.opening
            || crate::palw_native_settlement_v1::conditional::available(self.opening, paid, self.occupation_burn, credited)
                != Some(held)
        {
            return Err(invalid());
        }
        Ok(court::settlement::Prior { paid, credited, burned: self.occupation_burn, other_obligations: held, ..Default::default() })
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
            // Returned shares are already in the original refund. An
            // unsigned service outcome cannot remove a positive hold.
            for (recipient, share) in shares {
                use court::settlement::StorageAllocation;
                let amount = match share {
                    StorageAllocation::Zero => 0,
                    StorageAllocation::Reserved(amount) => amount,
                    StorageAllocation::Returned(_) => continue,
                };
                result.storage.insert(recipient, amount);
            }
            if result.storage != release.fees.storage {
                return Err(invalid());
            }
            result.refund = Some((release.refund, release.fees.refund));
        }
        if result.total()? != result.opening {
            return Err(invalid());
        }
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
        assert_eq!(b.total().unwrap(), 32);
        b.storage.insert(user, 5);
        b.refund = Some((user, 22));
        assert_ne!(b.total().unwrap(), 32);
        b.held = 0;
        assert_eq!(b.total().unwrap(), 32);
        b.held = u64::MAX;
        assert!(b.total().is_err());
    }
}
