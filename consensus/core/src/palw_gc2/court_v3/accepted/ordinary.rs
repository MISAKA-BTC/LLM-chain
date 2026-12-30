//! Ordinary fees paid on accepted Court transactions, separate from
//! service escrow, G14 material fees, and all recoveries. This is rebuilt
//! from the existing journal and UTXO history, never serialized into state.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrdinaryBasis {
    pub id: Hash64,
    /// Publish, First, Next. Never truncate to the visible cases.
    pub counts: [u64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrdinaryFees {
    pub basis: OrdinaryBasis,
    pub amounts: [u128; 3],
}

fn column(record: &Carrier) -> usize {
    match &record.record {
        Record::Publish(..) => 0,
        Record::First(..) => 1,
        Record::Next { .. } => 2,
    }
}

impl OrdinaryBasis {
    pub(crate) fn derive(records: &[Carrier]) -> io::Result<Self> {
        let claim = records.first().ok_or_else(invalid)?.claim();
        let mut digest = Sha3_512::new();
        digest.update(b"GC2CRT03/ordinary-inputs/v1");
        digest.update(claim.as_byte_slice());
        let mut counts = [0u64; 3];
        for event in records {
            let kind = column(event);
            if event.claim() != claim || !nonzero(&[claim, event.at.block, event.source_block, event.tx, event.ordinary]) {
                return Err(invalid());
            }
            counts[kind] = counts[kind].checked_add(1).ok_or_else(invalid)?;
            digest.update([kind as u8]);
            digest.update(event.at.block.as_byte_slice());
            digest.update(event.at.ms.to_le_bytes());
            digest.update(event.at.group.to_le_bytes());
            digest.update(event.at.order.to_le_bytes());
            digest.update(event.source_block.as_byte_slice());
            digest.update(event.tx.as_byte_slice());
            digest.update(event.ordinary.as_byte_slice());
        }
        Ok(Self { id: Hash64::from_bytes(digest.finalize().into()), counts })
    }
}

impl OrdinaryFees {
    pub fn total(&self) -> io::Result<u128> {
        self.check_amounts([0; 3])
    }

    fn check_amounts(&self, earlier: [u64; 3]) -> io::Result<u128> {
        let counts = self.basis.counts;
        if self.basis.id == Hash64::default()
            || !counts[0].checked_add(earlier[0]).is_some_and(|n| (1..=2).contains(&n))
            || counts[1] == 0 && earlier[1] == 0 && counts[2] != 0
            || counts.into_iter().chain(earlier).try_fold(0, u64::checked_add).is_none_or(|n| n > u64::from(u32::MAX))
        {
            return Err(invalid());
        }
        let mut total = 0u128;
        for (amount, count) in self.amounts.into_iter().zip(counts) {
            let count = u128::from(count);
            if !(count..=count * u128::from(u64::MAX)).contains(&amount) {
                return Err(invalid());
            }
            total = total.checked_add(amount).ok_or_else(invalid)?;
        }
        Ok(total)
    }
}

/// The same journal slice is walked in selected block, group and ordinal
/// order by the native reader. Each observed debit consumes one position.
pub struct OrdinaryMeter<'a> {
    rest: &'a [Carrier],
    fees: OrdinaryFees,
}

impl<'a> OrdinaryMeter<'a> {
    pub fn new(records: &'a [Carrier]) -> io::Result<Self> {
        Ok(Self { rest: records, fees: OrdinaryFees { basis: OrdinaryBasis::derive(records)?, amounts: [0; 3] } })
    }

    pub fn observe(&mut self, event: &Carrier, fee: u64) -> io::Result<()> {
        let (expected, tail) = self.rest.split_first().ok_or_else(invalid)?;
        if fee == 0 || !std::ptr::eq(expected, event) && expected != event {
            return Err(invalid());
        }
        let n = &mut self.fees.amounts[column(event)];
        *n = n.checked_add(u128::from(fee)).ok_or_else(invalid)?;
        self.rest = tail;
        Ok(())
    }

    pub fn finish(self) -> io::Result<OrdinaryFees> {
        if !self.rest.is_empty() {
            return Err(invalid());
        }
        self.fees.total()?;
        Ok(self.fees)
    }

    /// Restore only. A signed Publish prefix at the pinned boundary has
    /// no incoming UTXO edge. Verify every later fee, but never expose
    /// the partial amounts as a complete ordinary fee observation.
    pub fn finish_after_publications(self, count: u64) -> io::Result<()> {
        if !self.rest.is_empty() || !(1..=2).contains(&count) {
            return Err(invalid());
        }
        self.fees.check_amounts([count, 0, 0]).map(|_| ())
    }

    /// Restore only. The caller has authenticated the prefix against
    /// the pinned journal. A Next can belong to an earlier First.
    /// Neither the missing fees nor a payable total are reconstructed.
    pub fn finish_after_funded_prefix(self, prefix: &[Carrier]) -> io::Result<()> {
        self.finish_funded(OrdinaryBasis::derive(prefix)?.counts)
    }

    fn finish_funded(self, counts: [u64; 3]) -> io::Result<()> {
        if !self.rest.is_empty() || counts[0] == 0 || counts[1] == 0 {
            return Err(invalid());
        }
        self.fees.check_amounts(counts).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_next_after_a_funded_prefix_never_supplies_the_missing_total() {
        let next = |value| OrdinaryMeter {
            rest: &[],
            fees: OrdinaryFees { basis: OrdinaryBasis { id: Hash64::from_u64_word(7), counts: [0, 0, 2] }, amounts: [0, 0, value] },
        };
        assert!(next(9).finish().is_err());
        assert!(next(9).finish_after_publications(1).is_err());
        next(9).finish_funded([1, 1, 0]).unwrap();
        next(9).finish_funded([2, 3, 7]).unwrap();
        assert!(next(1).finish_funded([1, 1, 0]).is_err());
        for counts in [[1, 0, 0], [0, 1, 0], [3, 1, 0], [1, 1, u32::MAX as u64]] {
            assert!(next(9).finish_funded(counts).is_err());
        }
    }

    #[test]
    fn retained_filing_fees_cannot_be_reported_as_a_complete_ordinary_total() {
        let meter = |counts, amounts| OrdinaryMeter {
            rest: &[],
            fees: OrdinaryFees { basis: OrdinaryBasis { id: Hash64::from_u64_word(7), counts }, amounts },
        };
        let filings = || meter([0, 1, 2], [0, 7, 15]);
        assert!(filings().finish().is_err());
        filings().finish_after_publications(1).unwrap();
        filings().finish_after_publications(2).unwrap();
        assert!(filings().finish_after_publications(0).is_err());
        assert!(filings().finish_after_publications(3).is_err());
        meter([1, 1, 0], [5, 7, 0]).finish_after_publications(1).unwrap();
        assert!(meter([1, 1, 0], [5, 7, 0]).finish_after_publications(2).is_err());
        assert!(meter([0, 0, 1], [0, 0, 4]).finish_after_publications(1).is_err());
        assert!(meter([0, 1, 0], [5, 7, 0]).finish_after_publications(1).is_err());
        assert!(meter([0, 1, 0], [0, 0, 0]).finish_after_publications(1).is_err());
    }
}
