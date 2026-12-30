//! Reverse only the retained edges. Match prior instructions to the
//! committed journal rather than classifying them as paid or queued.
use super::*;

impl CourtPaymentAuditV3 {
    pub fn after_funded_checkpoint() -> Self {
        Self { pinned: true, ..Self::default() }
    }

    // Reverse all and only credits newer than this balance. The old
    // due amount is intentionally opaque: the queue can include other
    // claims on the same address and cannot establish its paid share.
    pub(super) fn check_pinned_balances(&self, claim: Hash64, balances: &Accounts) -> io::Result<()> {
        for (id, actual) in balances {
            let origin = self.sources.get(id).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            let early = actual.deposit()?;
            let later = origin.deposit;
            early.check_successor(later)?;
            let new = origin.paid.checked_add(origin.queued).ok_or_else(invalid)?;
            if early.due.checked_add(new) != Some(later.due) || early.held.checked_sub(new) != Some(later.held) {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(super) fn pinned_book(&mut self, book: &Book, records: &[Carrier]) -> io::Result<()> {
        if !self.pinned || book.entries.is_empty() {
            return Err(invalid());
        }
        let balances = money::derive(book)?;
        self.check_pinned_balances(book.times.claim, &balances)?;
        self.receipts.pinned(book, records, &balances)?;
        self.legs.as_mut().ok_or_else(invalid)?.pinned(book)?;
        for source in balances.keys() {
            self.sources.remove(source).ok_or_else(invalid)?;
        }
        Ok(())
    }

    fn pinned_queue(&self, pending: impl Fn(Hash64) -> Option<crate::palw_state_v2::PalwPayoutV2>) -> io::Result<()> {
        for (&key, (recipient, segment)) in &self.recipients {
            let row = pending(key);
            if row.is_some_and(|r| r.payload != *recipient || r.amount == 0) || row.map_or(0, |r| r.amount) != segment.remaining {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Only the parent reopened by the last retained edge may supply
    /// this endpoint. No result can be used as a complete payment plan.
    pub fn finish_after_funded_checkpoint(mut self, floor: &State) -> io::Result<()> {
        if !self.pinned || self.requested.is_some() || self.edge == 0 || self.claims.is_empty() {
            return Err(invalid());
        }
        self.pinned_queue(|key| floor.pending_payout(&key).copied())?;
        while let Some(claim) = self.claims.pop_first() {
            let mut found = false;
            floor.visit_gc2_court_funding_v3(claim, |book, records, _| {
                if book.times.claim != claim {
                    return Err(invalid());
                }
                found = true;
                self.pinned_book(book, records)
            })?;
            if !found {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "missing funded Court checkpoint journal"));
            }
        }
        self.complete()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::PalwPayoutV2;

    #[test]
    fn missing_checkpoint_journal_holds_the_suffix_and_cannot_finish_as_a_full_payment() {
        let floor = State::genesis();
        let claim = Hash64::from_u64_word(9);
        let attempt = || {
            let mut audit = CourtPaymentAuditV3::after_funded_checkpoint();
            audit.claims.insert(claim);
            audit.edge = 1;
            audit
        };
        assert_eq!(attempt().finish_after_funded_checkpoint(&floor).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(attempt().finish().is_err());
        assert!(CourtPaymentAuditV3::default().finish_after_funded_checkpoint(&floor).is_err());
    }

    #[test]
    fn funded_floor_requires_the_exact_shared_queue_even_after_a_later_drain() {
        let h = Hash64::from_u64_word;
        let mut audit = CourtPaymentAuditV3::after_funded_checkpoint();
        let recipient = h(7);
        let key = palw_panel_payout_key_v1(&recipient);
        audit.recipients.insert(key, (recipient, Segment { remaining: 13, drained: Some(2), ..Default::default() }));
        let row = |amount, payload| Some(PalwPayoutV2 { payload, amount });
        audit
            .pinned_queue(|id| {
                assert_eq!(id, key);
                row(13, recipient)
            })
            .unwrap();
        for pending in [None, row(5, recipient), row(13, h(8)), row(14, recipient)] {
            assert!(audit.pinned_queue(|_| pending).is_err());
        }
        audit.recipients.get_mut(&key).unwrap().1.remaining = 0;
        audit.pinned_queue(|_| None).unwrap();
        assert!(audit.pinned_queue(|_| row(0, recipient)).is_err());
        assert!(audit.finish().is_err());
    }
}
