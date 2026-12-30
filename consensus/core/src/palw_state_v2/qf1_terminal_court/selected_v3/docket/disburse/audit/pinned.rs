//! Reverse only the retained edges. Match prior instructions to the
//! committed journal rather than classifying them as paid or queued.
use super::*;

// Only parent rows drain. The opening block's credits are therefore
// present in its post-state even if an older balance drained on that
// same block. Consume each amount once across claims and generations.
fn attribute_at_floor(credit: upload::ServiceCredit, segment: &mut Segment, origin: &mut Origin) -> io::Result<()> {
    if credit.amount == 0 || segment.drained.is_some() != segment.output.is_some() {
        return Err(invalid());
    }
    let total = if let Some(output) = segment.output {
        if output.block == credit.block
            || output.value < segment.remaining
            || [output.transaction, output.block].contains(&Hash64::default())
        {
            return Err(invalid());
        }
        &mut origin.paid
    } else {
        &mut origin.queued
    };
    segment.remaining = segment.remaining.checked_sub(credit.amount).ok_or_else(invalid)?;
    *total = total.checked_add(credit.amount).ok_or_else(invalid)?;
    Ok(())
}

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

    pub(super) fn pinned_book(&mut self, book: &Book, records: &[Carrier], block: Hash64) -> io::Result<()> {
        if !self.pinned || book.entries.is_empty() {
            return Err(invalid());
        }
        let balances = money::derive(book)?;
        self.check_pinned_balances(book.times.claim, &balances)?;
        self.receipts.pinned(book, records, &balances)?;
        self.legs.as_mut().ok_or_else(invalid)?.pinned(book, block, |credit| {
            let key = palw_panel_payout_key_v1(&credit.recipient);
            let (to, segment) = self.recipients.get_mut(&key).ok_or_else(invalid)?;
            if *to != credit.recipient {
                return Err(invalid());
            }
            let source = self.sources.get_mut(&credit.source).ok_or_else(invalid)?;
            attribute_at_floor(credit, segment, source)
        })?;
        for (&case, entry) in &book.entries {
            let id = entry.start.source;
            let source = self.sources.remove(&id).ok_or_else(invalid)?;
            let early = balances.get(&id).ok_or_else(invalid)?.deposit()?;
            let created = book.service_created_on(case, block, early)?;
            let older = early.due.checked_sub(created).ok_or_else(invalid)?;
            let known = source.paid.checked_add(source.queued).ok_or_else(invalid)?;
            if older.checked_add(known) != Some(source.deposit.due) {
                return Err(invalid());
            }
            if entry.origin.block == block {
                // This proves coverage of this source's credits, never
                // the physical First input preceding the checkpoint.
                source.deposit.prior(source.paid, source.queued)?;
            }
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
    pub fn finish_after_funded_checkpoint(self, floor: &State) -> io::Result<()> {
        if self.edge == 0 {
            return Err(invalid());
        }
        self.finish_pinned(floor)
    }

    /// An exact import may have no child yet. Check the actual queued
    /// credits at this point without accepting a truncated reverse walk.
    pub fn finish_at_funded_checkpoint(self, floor: &State, block: Hash64) -> io::Result<()> {
        if self.edge != 0 || floor.last_point().map(|p| p.block) != Some(block) {
            return Err(invalid());
        }
        self.finish_pinned(floor)
    }

    fn finish_pinned(mut self, floor: &State) -> io::Result<()> {
        if !self.pinned || self.requested.is_some() || self.claims.is_empty() {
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
                let block = floor.last_point().ok_or_else(invalid)?.block;
                self.pinned_book(book, records, block)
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
    fn checkpoint_credits_share_one_queue_budget_and_cannot_use_the_parent_drain() {
        let h = Hash64::from_u64_word;
        let (book, _) = upload::test_filing_prefix();
        let balances = money::derive(&book).unwrap();
        let (&id, balance) = balances.first_key_value().unwrap();
        let deposit = balance.deposit().unwrap();
        let origin = |claim| Origin { claim, deposit, miss: None, lock: None, paid: 0, queued: 0 };
        let mut first = origin(h(10));
        let mut second = origin(h(11));
        let delivery =
            upload::ServiceCredit { source: id, purpose: ServicePurpose::Delivery(0), block: h(40), recipient: h(3), amount: 5 };
        let refund = upload::ServiceCredit { source: h(17), purpose: ServicePurpose::Refund, amount: 7, ..delivery };
        let pending = || Segment { remaining: 12, ..Default::default() };
        let mut row = pending();
        attribute_at_floor(delivery, &mut row, &mut first).unwrap();
        attribute_at_floor(refund, &mut row, &mut second).unwrap();
        assert_eq!((first.queued, second.queued, row.remaining), (5, 7, 0));
        assert!(attribute_at_floor(refund, &mut row, &mut second).is_err());
        let drain = |block, value| Segment {
            remaining: 12,
            drained: Some(1),
            output: Some(crate::api::CourtDrainV3 { block, transaction: h(70), index: Some(2), value }),
        };
        let mut first = origin(h(10));
        let mut second = origin(h(11));
        assert!(attribute_at_floor(delivery, &mut drain(h(40), 12), &mut first).is_err());
        assert!(attribute_at_floor(delivery, &mut drain(h(41), 11), &mut first).is_err());
        let mut merged = drain(h(41), 20);
        attribute_at_floor(delivery, &mut merged, &mut first).unwrap();
        attribute_at_floor(refund, &mut merged, &mut second).unwrap();
        assert_eq!((first.paid, second.paid, merged.remaining), (5, 7, 0));
        assert_eq!((first.queued, second.queued), (0, 0));
    }

    #[test]
    fn exact_funded_import_requires_the_named_endpoint_and_no_rewound_child() {
        use crate::palw_state_v2::{PalwBlockWorkV3, PalwStateParamsV2, apply_palw_transition_v3};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 800, 0).unwrap();
        let point = Point { block: h(2), daa_score: 1, blue_score: 1, subsidy: 0 };
        let (floor, _) = apply_palw_transition_v3(&State::genesis(), &params, &point, &[], PalwBlockWorkV3::None).unwrap();
        let attempt = |edge, block| {
            let mut audit = CourtPaymentAuditV3::after_funded_checkpoint();
            audit.claims.insert(h(9));
            audit.edge = edge;
            audit.finish_at_funded_checkpoint(&floor, block).unwrap_err().kind()
        };
        assert_eq!(attempt(0, point.block), io::ErrorKind::WouldBlock);
        assert_eq!(attempt(1, point.block), io::ErrorKind::InvalidData);
        assert_eq!(attempt(0, h(3)), io::ErrorKind::InvalidData);
    }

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
