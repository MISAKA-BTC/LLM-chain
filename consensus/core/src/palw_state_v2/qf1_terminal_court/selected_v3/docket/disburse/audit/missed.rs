//! Compare the authenticated journal on the first missed-publication
//! block with the same deposit in the retained prefix. Later delivery,
//! refund and coinbase activity must not be backdated to the miss.
use super::*;

use court::{
    settlement::{Asset, Disposition, Source},
    upload::DepositAtCut,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AtCut {
    block: Hash64,
    deposit: DepositAtCut,
    grant: Source,
    edge: Option<u64>,
    paid: u64,
    queued: u64,
}

impl AtCut {
    pub(super) fn new(block: Hash64, deposit: DepositAtCut, grant: Source) -> Self {
        Self { block, deposit, grant, edge: None, paid: 0, queued: 0 }
    }

    pub(super) fn check(&mut self, block: Hash64, edge: u64, actual: &ServiceBalance, remaining: Option<u64>) -> io::Result<()> {
        let held = actual.storage.values().copied().try_fold(actual.held, u64::checked_add).ok_or_else(invalid)?;
        let d = self.deposit;
        if self.edge.is_some()
            || self.block != block
            || actual.opening != d.opening
            || actual.occupation_burn != d.burned
            || actual.delivery.len() != d.parts
            || actual.refund.is_some() != d.released
            || held != d.held
            || actual.total()? != d.opening
            || remaining != Some(d.due)
        {
            return Err(invalid());
        }
        self.edge = Some(edge);
        Ok(())
    }

    pub(super) fn prior(&self, source: Hash64, paid_now: u64) -> io::Result<court::settlement::Prior> {
        self.finish(source, paid_now)?;
        self.deposit.prior(self.paid, self.queued)
    }

    pub(super) fn mark_lock(&mut self, block: Hash64, edge: u64, due: u64) -> io::Result<()> {
        if self.block != block || self.edge.is_some() || !self.deposit.released || self.deposit.due != due {
            return Err(invalid());
        }
        self.edge = Some(edge);
        Ok(())
    }

    pub(super) fn credit_on(&mut self, block: Hash64, edge: u64, drain: Option<u64>, amount: u64) -> io::Result<()> {
        if let Some(cut) = self.edge {
            if (block == self.block) != (cut == edge) || edge < cut || drain.is_some_and(|at| at >= edge) {
                return Err(invalid());
            }
        }
        self.credit(drain, amount)
    }

    pub(super) fn credit(&mut self, drain: Option<u64>, amount: u64) -> io::Result<()> {
        // Reverse order: a smaller edge means a later block. Credits on
        // this edge precede undo of its parent-queue drain, so they cannot
        // accidentally borrow the old recipient's payment.
        let Some(cut) = self.edge else { return Ok(()) };
        let slot = if drain.is_some_and(|at| at >= cut) { &mut self.paid } else { &mut self.queued };
        *slot = slot.checked_add(amount).ok_or_else(invalid)?;
        Ok(())
    }

    pub(super) fn finish(&self, source: Hash64, paid_now: u64) -> io::Result<CourtSourcePaymentV3> {
        if self.edge.is_none()
            || self.paid > paid_now
            || self.grant.id != source
            || self.grant.asset != Asset::Service
            || self.grant.opening != self.deposit.opening
            || self.grant.opening > self.grant.cap
        {
            return Err(invalid());
        }
        let prior = self.deposit.prior(self.paid, self.queued)?;
        // Reuse the signed failure disposition. The dedicated account
        // retains the residual. A second general transfer is never due.
        if self.grant.close(prior)? != (Disposition { carried: self.deposit.held, ..Default::default() }) {
            return Err(invalid());
        }
        Ok(CourtSourcePaymentV3 { source, paid: self.paid, queued: self.queued })
    }
}

impl CourtPaymentAuditV3 {
    pub(super) fn check_miss(&mut self, claim: Hash64, block: Hash64, balances: &Accounts) -> io::Result<()> {
        for (id, actual) in balances {
            let s = self.sources.get_mut(id).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            let remaining = s.due.checked_sub(s.paid).and_then(|n| n.checked_sub(s.queued));
            s.miss.as_mut().ok_or_else(invalid)?.check(block, self.edge, actual, remaining)?;
        }
        // A missing source cannot be retired at its first deposit.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(id: Hash64) -> Source {
        let h = Hash64::from_u64_word;
        Source {
            id,
            asset: Asset::Service,
            opening: 30,
            cap: 30,
            owner: h(7),
            recipient: h(8),
            currency: h(9),
            refund: h(2),
            burn: h(10),
        }
    }

    #[test]
    fn first_failure_reopens_each_deposit_before_later_refunds_and_drains() {
        let h = Hash64::from_u64_word;
        let at = |block, ms| Position { block: h(block), ms, group: 1, order: 1 };
        let cut = Observed { block: h(5), ms: 11, daa: 8 };
        let mut b =
            ServiceBalance { opening: 30, held: 15, occupation_burn: 10, delivery: vec![(at(4, 10), h(2), 5)], ..Default::default() };
        let id = h(3);
        let claim = h(6);
        let early = Accounts::from([(id, b.clone())]);
        b.held = 0;
        b.storage.insert(h(1), 5);
        b.refund = Some((h(2), 10));
        let late = Accounts::from([(id, b.clone())]);
        let from_tip = |b: &ServiceBalance, release| {
            DepositAtCut::derive(
                b.opening,
                b.occupation_burn,
                b.delivery.iter().map(|&(p, _, n)| (p, n)),
                Some((release, 0, 10, 5)),
                10,
                cut.block,
                cut.ms,
            )
        };
        let expected = from_tip(&b, at(8, 11)).unwrap().unwrap();
        assert_eq!((expected.due, expected.held, expected.released), (5, 15, false));
        let setup = || {
            let mut ledger = CourtPaymentAuditV3::default();
            ledger.register(claim, &late, |_| Ok(10)).unwrap();
            ledger.sources.get_mut(&id).unwrap().miss = Some(AtCut::new(cut.block, expected, grant(id)));
            ledger.edge = 1;
            ledger.current_block = h(8);
            ledger.credits(claim, &early, &late).unwrap();
            ledger.edge = 2;
            ledger.current_block = cut.block;
            ledger.drain(palw_panel_payout_key_v1(&h(2)), h(2), 5);
            ledger
        };
        assert!(setup().check_miss(claim, h(8), &early).is_err());
        assert!(setup().check_miss(claim, cut.block, &late).is_err());
        assert!(setup().credits(claim, &Accounts::new(), &early).is_err());
        let mut ledger = setup();
        ledger.check_miss(claim, cut.block, &early).unwrap();
        ledger.edge = 3;
        ledger.current_block = h(4);
        ledger.credits(claim, &Accounts::new(), &early).unwrap();
        assert_eq!(ledger.finish_claim(claim).unwrap(), (1, 5, 10));
        let closed = from_tip(&b, at(5, 11)).unwrap().unwrap();
        assert_eq!((closed.due, closed.held, closed.released), (15, 5, true));
        b.delivery[0].0 = at(7, 11);
        assert_eq!(from_tip(&b, at(8, 11)).unwrap(), None);
        assert!(from_tip(&b, at(5, 11)).is_err());
    }

    #[test]
    fn a_shared_drain_can_be_paid_at_one_cut_and_still_queued_at_another() {
        let h = Hash64::from_u64_word;
        let id = h(3);
        let d = DepositAtCut { opening: 30, burned: 10, parts: 2, due: 10, held: 10, released: false };
        let mut late = AtCut::new(h(7), d, grant(id));
        let mut early = AtCut::new(h(6), d, grant(h(4)));
        late.edge = Some(2);
        early.edge = Some(4);
        for cut in [&mut early, &mut late] {
            cut.credit(Some(1), 5).unwrap();
            cut.credit(Some(3), 5).unwrap();
        }
        assert_eq!(late.finish(id, 10).unwrap(), CourtSourcePaymentV3 { source: id, paid: 5, queued: 5 });
        assert_eq!(early.finish(h(4), 10).unwrap(), CourtSourcePaymentV3 { source: h(4), paid: 0, queued: 10 });
        assert!(early.finish(id, 10).is_err());
        assert!(late.finish(id, 4).is_err());
        late.grant.asset = Asset::Bond;
        assert!(late.finish(id, 10).is_err());
    }

    #[test]
    fn a_retained_cut_cannot_use_the_parent_drain_for_its_new_refund() {
        let h = Hash64::from_u64_word;
        let deposit = DepositAtCut { opening: 30, burned: 10, parts: 1, due: 15, held: 5, released: true };
        let mut cut = AtCut::new(h(7), deposit, grant(h(3)));
        cut.mark_lock(h(7), 4, 15).unwrap();
        assert!(cut.credit_on(h(7), 4, Some(4), 10).is_err());
        assert!(cut.credit_on(h(8), 4, None, 10).is_err());
        cut.credit_on(h(7), 4, Some(2), 10).unwrap();
        cut.credit_on(h(5), 5, Some(4), 5).unwrap();
        assert_eq!(cut.finish(h(3), 15).unwrap().queued, 10);
    }

    #[test]
    fn same_edge_refund_stays_queued_while_the_earlier_delivery_is_drained() {
        let h = Hash64::from_u64_word;
        let claim = h(9);
        let payee = h(2);
        let id = h(3);
        let block = h(4);
        let deposit = DepositAtCut { opening: 30, burned: 10, parts: 1, due: 15, held: 5, released: true };
        let mut b = ServiceBalance {
            opening: 30,
            held: 15,
            occupation_burn: 10,
            delivery: vec![(Position { block: h(1), ms: 10, group: 1, order: 1 }, payee, 5)],
            ..Default::default()
        };
        let before = Accounts::from([(id, b.clone())]);
        b.held = 0;
        b.storage.insert(h(8), 5);
        b.refund = Some((payee, 10));
        let after = Accounts::from([(id, b)]);
        let mut ledger = CourtPaymentAuditV3::for_claim(claim);
        ledger.register(claim, &after, |_| Ok(0)).unwrap();
        ledger.sources.get_mut(&id).unwrap().miss = Some(AtCut::new(block, deposit, grant(id)));
        ledger.select(claim, [id].into_iter()).unwrap();
        ledger.at_miss = Some(crate::api::CourtServiceCutV3 { block, sources: 0, paid: 0, queued: 0, visible: Vec::new() });
        let key = palw_panel_payout_key_v1(&payee);
        ledger.edge = 1;
        ledger.drain(key, payee, 12); // later payout also includes two unrelated units
        ledger.edge = 2;
        ledger.current_block = block;
        ledger.check_miss(claim, block, &after).unwrap();
        ledger.credits(claim, &before, &after).unwrap();
        ledger.drain(key, payee, 5);
        ledger.edge = 3;
        ledger.current_block = h(1);
        ledger.credits(claim, &Accounts::new(), &before).unwrap();
        let report = ledger.finish_ledger(claim, h(10), 7).unwrap();
        assert_eq!((report.totals.paid, report.totals.queued), (15, 0));
        let cut = report.at_miss.unwrap();
        assert_eq!((cut.block, cut.sources, cut.paid, cut.queued), (block, 1, 5, 10));
        assert_eq!(cut.visible, vec![CourtSourcePaymentV3 { source: id, paid: 5, queued: 10 }]);
    }
}
