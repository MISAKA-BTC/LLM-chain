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
            let release = book.checked_release(id)?;
            if result.delivery != release.delivery {
                return Err(invalid());
            }
            result.held = 0;
            result.judgment = release.adjudicator.map(|to| (to, release.fees.adjudication));
            result.storage.clone_from(&release.fees.storage);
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
