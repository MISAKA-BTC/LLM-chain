//! Reconstruct the unspent reservations from a signed prefix before the
//! branch-specific fee allocator may return any of them to the payer.
use super::*;

/// The unconsumed delivery allowance and the two independently priced
/// reservations at closure. A confirmed failed share is returned only
/// after this split, never by repricing the remaining providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseCosts {
    pub remaining: u64,
    pub unused_delivery: u64,
    pub unused_judgment: u64,
    pub unused_storage: u64,
    pub judgment: u64,
    pub storage: u64,
}

impl Quote {
    pub fn release_costs(&self, parts: usize, consumed: u64, stored: u64) -> io::Result<ReleaseCosts> {
        let opening = self.total()?;
        if parts == 0
            || stored == 0
            || stored > self.storage
            || consumed > self.verification
            || (consumed != 0 && parts != self.delivery.len())
        {
            return Err(invalid());
        }
        let remaining = self
            .delivery
            .get(..parts)
            .ok_or_else(invalid)?
            .iter()
            .copied()
            .try_fold(opening.checked_sub(self.occupation()?).ok_or_else(invalid)?, u64::checked_sub)
            .ok_or_else(invalid)?;
        let unused_delivery = self.delivery[parts..].iter().copied().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
        let judgment = self.cost(consumed)?;
        let storage = self.cost(stored)?;
        let unused_judgment = self.cost(self.verification)?.checked_sub(judgment).ok_or_else(invalid)?;
        let unused_storage = self.cost(self.storage)?.checked_sub(storage).ok_or_else(invalid)?;
        if [unused_delivery, unused_judgment, unused_storage, judgment, storage].into_iter().try_fold(0u64, u64::checked_add)
            != Some(remaining)
        {
            return Err(invalid());
        }
        Ok(ReleaseCosts { remaining, unused_delivery, unused_judgment, unused_storage, judgment, storage })
    }

    pub(in super::super) fn settle_prefix(
        &self,
        remaining: u64,
        parts: usize,
        consumed: u64,
        stored: u64,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<Fees> {
        let split = self.release_costs(parts, consumed, stored)?;
        if remaining != split.remaining {
            return Err(invalid());
        }
        let fees = self.settle(remaining, consumed, stored, failed)?;
        let reserved = fees.storage.values().copied().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
        let returned = split.storage.checked_sub(reserved).ok_or_else(invalid)?;
        let refund = [split.unused_delivery, split.unused_judgment, split.unused_storage, returned]
            .into_iter()
            .try_fold(0u64, u64::checked_add)
            .ok_or_else(invalid)?;
        if fees.adjudication != split.judgment || fees.refund != refund || (failed.is_empty() && returned != 0) {
            return Err(invalid());
        }
        Ok(fees)
    }
}
