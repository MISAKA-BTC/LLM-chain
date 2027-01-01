//! The economic publication deadline can cross in the middle of a G14
//! filing. Reopen only the part prefix through the first such update.
//! The caller checks selected ancestry, terminal evidence and the lease.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepositAtCut {
    pub opening: u64,
    pub burned: u64,
    pub parts: usize,
    pub due: u64,
    pub held: u64,
    pub released: bool,
}

impl DepositAtCut {
    pub(crate) fn derive(
        opening: u64,
        burned: u64,
        delivery: impl Iterator<Item = (Position, u64)>,
        terminal: Option<(Position, u64, u64, u64)>,
        deadline: u64,
        block: Hash64,
        ms: u64,
    ) -> io::Result<Option<Self>> {
        let through = |p: Position| p.through_publication_miss(deadline, block, ms);
        let mut due = 0u64;
        let mut parts = 0usize;
        let mut total = 0usize;
        for (at, amount) in delivery {
            if amount == 0 {
                return Err(invalid());
            }
            if through(at)? {
                if parts != total {
                    return Err(invalid());
                }
                parts = parts.checked_add(1).ok_or_else(invalid)?;
                due = due.checked_add(amount).ok_or_else(invalid)?;
            }
            total = total.checked_add(1).ok_or_else(invalid)?;
        }
        if total == 0 || burned == 0 {
            return Err(invalid());
        }
        let mut reserved = None;
        if let Some((at, judgment, refund, storage)) = terminal
            && through(at)?
        {
            if parts != total {
                return Err(invalid());
            }
            due = due.checked_add(judgment).and_then(|v| v.checked_add(refund)).ok_or_else(invalid)?;
            reserved = Some(storage);
        }
        if parts == 0 {
            return Ok(None);
        }
        let held = crate::palw_native_settlement_v1::conditional::available(opening, 0, burned, due).ok_or_else(invalid)?;
        if reserved.map_or(held == 0, |n| n != held) {
            return Err(invalid());
        }
        Ok(Some(Self { opening, burned, parts, due, held, released: reserved.is_some() }))
    }

    pub(super) fn balanced(&self) -> bool {
        crate::palw_native_settlement_v1::conditional::remaining(self.opening, self.due, 0, self.burned) == Some(self.held)
    }

    /// A subsequent payout cannot turn a credit into paid money at an
    /// earlier cut. Storage is still its own obligation after release.
    pub fn prior(self, paid: u64, queued: u64) -> io::Result<settlement::Prior> {
        settlement::Prior::dedicated(self.opening, self.burned, self.held, self.due, paid, queued)
    }
}

impl Book {
    /// Split the signed inventory by the first accepted part, independently
    /// of physical payout availability. Failed publication can precede more
    /// G14 filings. A later credit never backdates its original deposit.
    pub fn booked_at_failure(&self, failure: FailureRecord) -> io::Result<BTreeSet<Hash64>> {
        let point = failure.fixed;
        let deadline = if failure.terminal == Failure::Inconclusive {
            if failure.lock != Some(point) || self.times.economic.is_none() {
                return Err(invalid());
            }
            self.times.limits.lock_ms.checked_sub(1).ok_or_else(invalid)?
        } else {
            if self.times.failure != Some(failure.terminal) || self.times.economic.is_some() {
                return Err(invalid());
            }
            self.times.limits.publication_ms
        };
        let mut before = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for (id, e) in &self.entries {
            if e.start.case != *id
                || e.parts.first().is_none_or(|p| p.accepted != e.origin || p.case != *id)
                || !seen.insert(e.start.source)
            {
                return Err(invalid());
            }
            if e.origin.through_publication_miss(deadline, point.block, point.ms)? {
                before.insert(e.start.source);
            } else if failure.lock == Some(point) {
                return Err(invalid());
            }
        }
        if seen != self.spent {
            return Err(invalid());
        }
        Ok(before)
    }

    /// A None is a checked first deposit *after* the selected miss.
    /// It never represents an unavailable journal or an empty receipt.
    pub fn deposit_at_publication_miss(&self, id: Case, block: Hash64, ms: u64) -> io::Result<Option<DepositAtCut>> {
        if self.times.economic.is_some()
            || !matches!(self.times.failure, Some(Failure::NotCertified | Failure::CertifiedUnsettled))
            || ms > self.times.clock
        {
            return Err(invalid());
        }
        self.deposit_through(id, self.times.limits.publication_ms, block, ms)
    }

    /// L is inclusive. A quiet docket may have stopped changing before
    /// the lock. Every filing, including retired generations and those
    /// created after a missed publication, must now have its own release.
    /// The selected caller authenticates the first crossing independently.
    pub fn deposit_at_lock(&self, id: Case, block: Hash64, ms: u64) -> io::Result<DepositAtCut> {
        let end = self.times.limits.lock_ms;
        if ms < end || self.times.clock > ms || self.entries.len() != self.releases.len() {
            return Err(invalid());
        }
        let d = self.deposit_through(id, end.checked_sub(1).ok_or_else(invalid)?, block, ms)?.ok_or_else(invalid)?;
        if !d.released {
            return Err(invalid());
        }
        Ok(d)
    }

    /// After authenticating the deposit prefix, recover the minimum debt
    /// still queued at this edge. Only the parent queue was drainable.
    /// Compare the block, not its timestamp or the recipient's current row.
    pub fn service_created_on(&self, id: Case, block: Hash64, cut: DepositAtCut) -> io::Result<u64> {
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let release = self.native_disposition(id)?;
        let quote = &e.start.quote;
        // A checkpoint is after all events on its block. Even a balanced
        // caller projection may omit a delivery or classify a provider
        // reserve as already due. Rejoin the prefix without copying bodies.
        if block == Hash64::default()
            || cut.parts == 0
            || cut.parts > e.parts.len()
            || cut.parts > quote.delivery.len()
            || cut.opening != quote.total()?
            || cut.burned != quote.occupation()?
            || !cut.balanced()
            || e.parts[cut.parts..].iter().any(|p| p.accepted.block == block)
            || !cut.released && release.is_some_and(|r| r.accepted.block == block)
        {
            return Err(invalid());
        }
        let mut amount = 0u64;
        let mut due = 0u64;
        for (p, &fee) in e.parts.iter().zip(&quote.delivery).take(cut.parts) {
            due = due.checked_add(fee).ok_or_else(invalid)?;
            if p.accepted.block == block {
                amount = amount.checked_add(fee).ok_or_else(invalid)?;
            }
        }
        if cut.released {
            let r = release.ok_or_else(invalid)?;
            let costs = quote.release_costs(cut.parts, r.measured_units, e.stored)?;
            if cut.parts != e.parts.len() || cut.held != costs.storage || r.fees.adjudication != costs.judgment {
                return Err(invalid());
            }
            let terminal = r.fees.adjudication.checked_add(r.fees.refund).ok_or_else(invalid)?;
            due = due.checked_add(terminal).ok_or_else(invalid)?;
            if r.accepted.block == block {
                amount = amount.checked_add(terminal).ok_or_else(invalid)?;
            }
        }
        if due != cut.due || cut.held == 0 {
            return Err(invalid());
        }
        Ok(amount)
    }

    fn deposit_through(&self, id: Case, deadline: u64, block: Hash64, ms: u64) -> io::Result<Option<DepositAtCut>> {
        let entry = self.entries.get(&id).ok_or_else(invalid)?;
        let terminal = if let Some(r) = self.checked_native_service(id)? {
            let storage = r.fees.storage.values().copied().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
            Some((r.accepted, r.fees.adjudication, r.fees.refund, storage))
        } else {
            None
        };
        let q = &entry.start.quote;
        if entry.parts.len() > q.delivery.len() {
            return Err(invalid());
        }
        let pieces = entry.parts.iter().zip(&q.delivery).map(|(p, &fee)| (p.accepted, fee));
        DepositAtCut::derive(q.total()?, q.occupation()?, pieces, terminal, deadline, block, ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tied_later_release_cannot_advance_a_selected_storage_reserve() {
        let h = Hash64::from_u64_word;
        let at = |id, ms| Position { block: h(id), ms, group: 0, order: 1 };
        let inspect = |parts: &[(Position, u64)], end| DepositAtCut::derive(30, 10, parts.iter().copied(), end, 10, h(5), 11);
        let both = [(at(4, 10), 5), (at(6, 11), 5)];
        let later = Some((at(6, 11), 5, 0, 5));
        let live = inspect(&both, later).unwrap().unwrap();
        assert_eq!((live.parts, live.due, live.held, live.released), (1, 5, 15, false));
        assert_eq!(live.prior(0, 5).unwrap().other_obligations, 15);
        assert!(live.prior(5, 5).is_err());
        assert!(inspect(&both, Some((at(5, 11), 5, 0, 5))).is_err());
        assert!(inspect(&[both[1], both[0]], None).is_err());
        assert_eq!(inspect(&both[1..], None).unwrap(), None);
        let ended = inspect(&both[..1], Some((at(5, 11), 0, 10, 5))).unwrap().unwrap();
        assert_eq!((ended.due, ended.held, ended.released), (15, 5, true));
        assert!(inspect(&both[..1], Some((at(5, 11), 0, 10, 6))).is_err());
    }
}
