//! Match each paid instruction against the original selected part or
//! release, even if several roles share a recipient and a queue drain.
use super::*;
use crate::api::{CourtCreditsV3, CourtLegV3};
use upload::ServiceCredit;

#[derive(Default)]
pub(super) struct Audit {
    // One identity per positive credit. The deposit and terminal are
    // independently reopened by Receipts on their actual selected edges.
    due: BTreeMap<(Hash64, ServicePurpose), (upload::ServiceIds, Hash64, u64)>,
    count: u64,
    report: Option<CourtCreditsV3>,
    shown: BTreeMap<u64, CourtLegV3>,
}

impl Audit {
    pub(super) fn include(&mut self, book: &Book, display: bool, receipts: &mut receipts::Receipts) -> io::Result<()> {
        if display {
            if self.count != 0 || self.report.replace(CourtCreditsV3::default()).is_some() {
                return Err(invalid());
            }
        }
        book.visit_identified_credits(|ids, credit_id, credit| {
            if credit.purpose == ServicePurpose::Delivery(0) {
                receipts.register(credit.source, ids)?;
            }
            if self.due.insert((credit.source, credit.purpose), (ids, credit_id, self.count)).is_some() {
                return Err(invalid());
            }
            self.count = self.count.checked_add(1).ok_or_else(invalid)?;
            Ok(())
        })
    }

    pub(super) fn observe(&mut self, credit: ServiceCredit, at: Position, segment: &Segment) -> io::Result<()> {
        let std::collections::btree_map::Entry::Occupied(due) = self.due.entry((credit.source, credit.purpose)) else {
            return Err(invalid());
        };
        let &(ids, expected, index) = due.get();
        if at.block != credit.block
            || ids.credit_id(credit, at)? != expected
            || segment.drained.is_some() != segment.output.is_some()
            || segment.output.is_some_and(|o| {
                o.value < credit.amount || o.block == credit.block || [o.transaction, o.block].contains(&Hash64::default())
            })
        {
            return Err(invalid());
        }
        due.remove();
        if let Some(r) = &mut self.report {
            let amounts = if segment.output.is_some() { &mut r.paid } else { &mut r.queued };
            let n = &mut amounts[credit.purpose.column()];
            *n = n.checked_add(credit.amount.into()).ok_or_else(invalid)?;
            r.count = r.count.checked_add(1).ok_or_else(invalid)?;
            if index < DISPLAYED_FILINGS as u64 && self.shown.insert(index, CourtLegV3 { credit, drain: segment.output }).is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(super) fn complete(&self) -> io::Result<()> {
        if !self.due.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }

    // Only credits created on the checkpoint itself must still be in
    // its post-state queue. A later terminal leaves older delivery IDs
    // intact and cannot establish when an older credit drained.
    pub(super) fn pinned(
        &mut self,
        book: &Book,
        block: Hash64,
        mut created: impl FnMut(ServiceCredit) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.report.is_some() {
            return Err(invalid());
        }
        book.visit_identified_credits(|ids, id, credit| {
            let (current, expected, _) = self.due.remove(&(credit.source, credit.purpose)).ok_or_else(invalid)?;
            if current.deposit != ids.deposit || ids.terminal.is_some() && ids.terminal != current.terminal || id != expected {
                return Err(invalid());
            }
            if credit.block == block {
                created(credit)?;
            }
            Ok(())
        })
    }

    pub(super) fn take_report(&mut self, paid: u128, queued: u128) -> io::Result<Option<CourtCreditsV3>> {
        self.complete()?;
        let Some(mut r) = self.report.take() else { return Ok(None) };
        if r.count != self.count
            || r.paid.into_iter().try_fold(0u128, u128::checked_add) != Some(paid)
            || r.queued.into_iter().try_fold(0u128, u128::checked_add) != Some(queued)
            || self.shown.keys().copied().ne(0..self.count.min(DISPLAYED_FILINGS as u64))
        {
            return Err(invalid());
        }
        r.visible = std::mem::take(&mut self.shown).into_values().collect();
        Ok(Some(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::CourtDrainV3;
    #[test]
    fn reverse_payment_uses_the_selected_part_position_and_exact_terminal_clock() {
        let h = Hash64::from_u64_word;
        let (mut book, part) = upload::test_filing_prefix();
        let claim = book.times.claim;
        let before = money::derive(&book).unwrap();
        let source = book.entries[&part.case].start.source;
        book.append(part.clone()).unwrap();
        let during = money::derive(&book).unwrap();
        let end = terminal_position(h(90), book.times.limits.lock_ms);
        book.sweep(end, &BTreeMap::from([(part.case, BTreeSet::new())])).unwrap();
        let after = money::derive(&book).unwrap();
        let setup = || {
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(claim, &after, |_| Ok(50)).unwrap();
            audit.legs.get_or_insert_with(Audit::default).include(&book, false, &mut audit.receipts).unwrap();
            audit.current_block = end.block;
            audit
        };
        let mut wrong_cut = setup();
        assert!(wrong_cut.credits_at(claim, &during, &after, end.ms - 1).is_err());
        wrong_cut.credits_at(claim, &during, &after, end.ms).unwrap();
        let reopen = |balances: &Accounts| {
            let mut a = setup();
            a.credits_at(claim, &during, &after, end.ms)?;
            a.current_block = part.accepted.block;
            a.credits_at(claim, &before, balances, part.accepted.ms)?;
            a.current_block = part.origin.block;
            a.credits_at(claim, &Accounts::new(), &before, part.origin.ms)?;
            a.legs.unwrap().complete()
        };
        reopen(&during).unwrap();
        // Same source, purpose, amount, payee and block. A different
        // mergeset position still names a different paid instruction.
        let mut wrong = during.clone();
        wrong.get_mut(&source).unwrap().delivery[1].0.order ^= 1;
        assert!(reopen(&wrong).is_err());
        let mut wrong = during.clone();
        wrong.get_mut(&source).unwrap().delivery[1].0.group ^= 1;
        assert!(reopen(&wrong).is_err());
    }

    #[test]
    fn same_recipient_cannot_move_an_earlier_delivery_to_the_later_refund_or_storage() {
        let h = Hash64::from_u64_word;
        let (mut b, part) = court::upload::test_filing_prefix();
        let entry = b.entries.get_mut(&part.case).unwrap();
        entry.start.refund = entry.parts[0].fee_recipient;
        let end = Position { block: h(80), ms: part.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
        b.sweep(end, &BTreeMap::from([(part.case, BTreeSet::new())])).unwrap();
        let mut credits = Vec::new();
        b.visit_service_credits(|c| {
            credits.push(c);
            Ok(())
        })
        .unwrap();
        assert_eq!(credits[0].recipient, credits[1].recipient);
        let setup = || {
            let mut a = Audit::default();
            a.include(&b, true, &mut receipts::Receipts::default()).unwrap();
            a
        };
        let first = b.entries[&part.case].origin;
        let queued = Segment::default();
        let drain = CourtDrainV3 { block: end.block, transaction: h(91), index: Some(3), value: 50 };
        let paid = Segment { drained: Some(2), output: Some(drain), remaining: 45 };
        let mut a = setup();
        a.observe(credits[1], end, &queued).unwrap();
        assert!(a.complete().is_err());
        a.observe(credits[0], first, &paid).unwrap();
        let rows = a.take_report(5, 10).unwrap().unwrap();
        assert_eq!((rows.paid, rows.queued), ([5, 0, 0], [0, 0, 10]));
        assert_eq!(rows.visible[0].drain, Some(drain));
        assert_eq!(rows.visible[1].drain, None);
        assert!(a.observe(credits[0], first, &paid).is_err());
        assert!(setup().observe(credits[1], end, &paid).is_err());
        assert!(setup().observe(ServiceCredit { purpose: ServicePurpose::Judgment, ..credits[1] }, end, &queued).is_err());
        assert!(setup().observe(ServiceCredit { recipient: h(111), ..credits[0] }, first, &paid).is_err());
    }
}
