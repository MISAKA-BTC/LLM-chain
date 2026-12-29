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
        let held = opening.checked_sub(burned).and_then(|n| n.checked_sub(due)).ok_or_else(invalid)?;
        if reserved.map_or(held == 0, |n| n != held) {
            return Err(invalid());
        }
        Ok(Some(Self { opening, burned, parts, due, held, released: reserved.is_some() }))
    }

    /// A subsequent payout cannot turn a credit into paid money at an
    /// earlier cut. Storage is still its own obligation after release.
    pub fn prior(self, paid: u64, queued: u64) -> io::Result<settlement::Prior> {
        if paid.checked_add(queued) != Some(self.due)
            || self.due.checked_add(self.burned).and_then(|n| n.checked_add(self.held)) != Some(self.opening)
        {
            return Err(invalid());
        }
        Ok(settlement::Prior { paid, credited: queued, burned: self.burned, other_obligations: self.held, ..Default::default() })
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

    fn deposit_through(&self, id: Case, deadline: u64, block: Hash64, ms: u64) -> io::Result<Option<DepositAtCut>> {
        let entry = self.entries.get(&id).ok_or_else(invalid)?;
        let terminal = if self.releases.contains_key(&id) {
            let r = self.checked_release(id)?;
            let storage = r.fees.storage.values().copied().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
            Some((r.accepted, r.fees.adjudication, r.fees.refund, storage))
        } else {
            self.check_unreleased(id)?;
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
    fn lock_includes_the_crossing_release_but_never_a_tied_sibling_or_an_unreleased_source() {
        let (mut b, p) = super::super::test_filing_prefix();
        let id = p.case;
        let end = b.times.limits.lock_ms;
        let at = Position { block: Hash64::from_u64_word(96), ms: end + 1, group: u32::MAX, order: u32::MAX };
        assert!(b.deposit_at_lock(id, at.block, at.ms).is_err());
        let mut quiet = b.clone();
        let early = Position { block: Hash64::from_u64_word(95), ms: p.accepted.ms + 1, ..at };
        let failed = BTreeMap::from([(id, BTreeSet::new())]);
        quiet.sweep(early, &failed).unwrap();
        let d = quiet.deposit_at_lock(id, at.block, end).unwrap();
        assert_eq!((d.parts, d.due, d.held, d.released), (1, 15, 5, true));
        assert!(quiet.deposit_at_lock(id, at.block, end - 1).is_err());
        b.append(p).unwrap();
        b.sweep(at, &failed).unwrap();
        let d = b.deposit_at_lock(id, at.block, at.ms).unwrap();
        assert_eq!((d.parts, d.due, d.held, d.released), (2, 15, 5, true));
        assert!(b.deposit_at_lock(id, early.block, at.ms).is_err());
        assert!(b.deposit_at_lock(id, at.block, end).is_err());
    }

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
