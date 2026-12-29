//! Compare the authenticated journal on the first missed-publication
//! block with the same deposit in the retained prefix. Later delivery,
//! refund and coinbase activity must not be backdated to the miss.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AtMiss {
    block: Hash64,
    opening: u64,
    burned: u64,
    parts: usize,
    due: u64,
    held: u64,
    released: bool,
}

impl AtMiss {
    pub(super) fn from_tip(
        balance: &ServiceBalance,
        deadline: u64,
        cut: Observed,
        release: Option<Position>,
    ) -> io::Result<Option<Self>> {
        let through = |p: Position| p.through_publication_miss(deadline, cut.block, cut.ms);
        if release.is_some() != balance.refund.is_some() || balance.delivery.is_empty() {
            return Err(invalid());
        }
        let released = release.map(through).transpose()?.unwrap_or(false);
        let mut parts = 0usize;
        let mut due = 0u64;
        for (i, &(at, _, amount)) in balance.delivery.iter().enumerate() {
            if through(at)? {
                if i != parts {
                    return Err(invalid());
                }
                parts = parts.checked_add(1).ok_or_else(invalid)?;
                due = due.checked_add(amount).ok_or_else(invalid)?;
            }
        }
        if released {
            if parts != balance.delivery.len() {
                return Err(invalid());
            }
            for (_, n) in [balance.judgment, balance.refund].into_iter().flatten() {
                due = due.checked_add(n).ok_or_else(invalid)?;
            }
        }
        if parts == 0 {
            return Ok(None);
        }
        let opening = balance.opening;
        let burned = balance.occupation_burn;
        let held = opening.checked_sub(burned).and_then(|n| n.checked_sub(due)).ok_or_else(invalid)?;
        Ok(Some(Self { block: cut.block, opening, burned, parts, due, held, released }))
    }

    fn check(self, block: Hash64, actual: &ServiceBalance, origin: &Origin) -> io::Result<()> {
        let held = actual.storage.values().copied().try_fold(actual.held, u64::checked_add).ok_or_else(invalid)?;
        // While walking backwards, only credits *after* this block have
        // been consumed. A later drain of an old credit is not a new fee.
        if self.block != block
            || actual.opening != self.opening
            || actual.occupation_burn != self.burned
            || actual.delivery.len() != self.parts
            || actual.refund.is_some() != self.released
            || held != self.held
            || actual.total()? != self.opening
            || origin.due.checked_sub(origin.paid).and_then(|v| v.checked_sub(origin.queued)) != Some(self.due)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl CourtPaymentAuditV3 {
    pub(super) fn check_miss(&mut self, claim: Hash64, block: Hash64, balances: &Accounts) -> io::Result<()> {
        for (id, actual) in balances {
            let source = self.sources.get_mut(id).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            let expected = source.miss.take().ok_or_else(invalid)?;
            expected.check(block, actual, source)?;
        }
        // A missing source retains its marker. The first-deposit check
        // will refuse to retire it, even in the single-claim RPC.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let expected = AtMiss::from_tip(&b, 10, cut, Some(at(8, 11))).unwrap().unwrap();
        assert_eq!((expected.due, expected.held, expected.released), (5, 15, false));
        let setup = || {
            let mut ledger = CourtPaymentAuditV3::default();
            ledger.register(claim, &late, |_| Ok(10)).unwrap();
            ledger.sources.get_mut(&id).unwrap().miss = Some(expected);
            ledger.credits(claim, &early, &late).unwrap();
            ledger.drain(palw_panel_payout_key_v1(&h(2)), h(2), 5);
            ledger
        };
        assert!(setup().check_miss(claim, h(8), &early).is_err());
        assert!(setup().check_miss(claim, cut.block, &late).is_err());
        assert!(setup().credits(claim, &Accounts::new(), &early).is_err());
        let mut ledger = setup();
        ledger.check_miss(claim, cut.block, &early).unwrap();
        ledger.credits(claim, &Accounts::new(), &early).unwrap();
        assert_eq!(ledger.finish_claim(claim).unwrap(), (1, 5, 10));
        let closed = AtMiss::from_tip(&b, 10, cut, Some(at(5, 11))).unwrap().unwrap();
        assert_eq!((closed.due, closed.held, closed.released), (15, 5, true));
        b.delivery[0].0 = at(7, 11);
        assert_eq!(AtMiss::from_tip(&b, 10, cut, Some(at(8, 11))).unwrap(), None);
        assert!(AtMiss::from_tip(&b, 10, cut, Some(at(5, 11))).is_err());
    }
}
