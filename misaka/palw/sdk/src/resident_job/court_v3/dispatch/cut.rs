//! Compute the expected prefix from the verified carriage. The RPC is
//! needed only to distinguish earlier physical drains from earlier debts.
use super::*;
use kaspa_consensus_core::{
    api::CourtServiceCutV3,
    palw_gc2::court_v3::upload::{Book, DepositAtCut},
};

pub(super) struct ExpectedCut {
    block: Hash64,
    count: u64,
    due: u128,
    held: u128,
    reserved: u128,
    hidden_created: u128,
    visible: Vec<(Hash64, DepositAtCut, Hash64, u64)>,
}

impl ExpectedCut {
    pub(super) fn new(book: &Book, at: CourtPointV3, lock: bool) -> io::Result<Self> {
        let mut expected = Self { block: at.block, count: 0, due: 0, held: 0, reserved: 0, hidden_created: 0, visible: vec![] };
        for (index, (&id, entry)) in book.filings_open_first().enumerate() {
            let d = if lock {
                book.deposit_at_lock(id, at.block, at.ms)?
            } else if let Some(d) = book.deposit_at_publication_miss(id, at.block, at.ms)? {
                d
            } else {
                continue;
            };
            let created = book.service_created_on(id, at.block, d)?;
            expected.add(index, entry.start.source, d, created, || book.service_records(id)?.balance_id(d.parts, d.released))?;
        }
        Ok(expected)
    }

    fn add(
        &mut self,
        index: usize,
        source: Hash64,
        d: DepositAtCut,
        created: u64,
        balance: impl FnOnce() -> io::Result<Hash64>,
    ) -> io::Result<()> {
        let overflow = || bad("Court publication cut totals overflow");
        self.count = self.count.checked_add(1).ok_or_else(overflow)?;
        self.due = self.due.checked_add(u128::from(d.due)).ok_or_else(overflow)?;
        let column = if d.released { &mut self.reserved } else { &mut self.held };
        *column = column.checked_add(u128::from(d.held)).ok_or_else(overflow)?;
        if index < DISPLAY {
            self.visible.push((source, d, balance()?, created));
        } else {
            self.hidden_created = self.hidden_created.checked_add(u128::from(created)).ok_or_else(overflow)?;
        }
        Ok(())
    }

    pub(super) fn reconcile(&self, c: &CourtServiceCutV3) -> Option<Value> {
        if c.block != self.block
            || c.sources != self.count
            || c.paid.checked_add(c.queued)? != self.due
            || self.visible.len() != c.visible.len()
        {
            return None;
        }
        let mut rows = Vec::with_capacity(self.visible.len());
        let (mut paid, mut queued) = (c.paid, c.queued);
        for (&(source, d, balance, created), cash) in self.visible.iter().zip(&c.visible) {
            if source != cash.source || cash.queued < created {
                return None;
            }
            d.prior(cash.paid, cash.queued).ok()?;
            paid = paid.checked_sub(u128::from(cash.paid))?;
            queued = queued.checked_sub(u128::from(cash.queued))?;
            rows.push(
                json!({"source":source,"balanceId":balance,"partCount":d.parts,"paidSompi":cash.paid.to_string(),"queuedSompi":cash.queued.to_string(),
                "heldSompi":(if d.released {0} else {d.held}).to_string(),
                "reservedSompi":(if d.released {d.held} else {0}).to_string()}),
            );
        }
        let hidden = c.sources.checked_sub(rows.len() as u64)?;
        if queued < self.hidden_created
            || !(u128::from(hidden)..=u128::from(hidden) * u128::from(u64::MAX - 1)).contains(&paid.checked_add(queued)?)
        {
            return None;
        }
        Some(json!({"block":c.block,"sourceCount":c.sources.to_string(),"paidSompi":c.paid.to_string(),
            "queuedSompi":c.queued.to_string(),"heldSompi":self.held.to_string(),"reservedSompi":self.reserved.to_string(),
            "visibleSources":rows}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::CourtSourcePaymentV3;

    #[test]
    fn later_filings_do_not_replace_hidden_earlier_deposits_in_the_cut_report() {
        let h = Hash64::from_u64_word;
        let mut x = ExpectedCut { block: h(1), count: 0, due: 0, held: 0, reserved: 0, hidden_created: 0, visible: vec![] };
        let live = DepositAtCut { opening: 30, burned: 10, parts: 1, due: 5, held: 15, released: false };
        x.add(1, h(2), live, 3, || Ok(h(45))).unwrap();
        x.add(DISPLAY, h(3), DepositAtCut { held: 5, due: 15, released: true, ..live }, 0, || panic!("hidden ID read")).unwrap();
        let mut cut = CourtServiceCutV3 {
            block: h(1),
            sources: 2,
            paid: 15,
            queued: 5,
            visible: vec![CourtSourcePaymentV3 { source: h(2), paid: 0, queued: 5 }],
        };
        let view = x.reconcile(&cut).unwrap();
        assert_eq!(view["visibleSources"][0]["partCount"], 1);
        assert_eq!(view["visibleSources"][0]["balanceId"], json!(h(45)));
        // A matching overall sum cannot hide a larger visible queue.
        cut.paid = 16;
        cut.queued = 4;
        assert!(x.reconcile(&cut).is_none());
        cut.paid = 15;
        cut.queued = 5;
        assert_eq!(view["heldSompi"], "15");
        assert_eq!(view["reservedSompi"], "5");
        assert_eq!(view["visibleSources"][0]["reservedSompi"], "0");
        cut.visible[0].source = h(3);
        assert!(x.reconcile(&cut).is_none());
        cut.visible[0].source = h(2);
        cut.visible[0].queued = 4;
        assert!(x.reconcile(&cut).is_none());
        cut.visible[0].queued = 5;
        cut.block = h(5);
        assert!(x.reconcile(&cut).is_none());
    }

    #[test]
    fn lock_projects_storage_separately_and_rejects_a_later_credit() {
        let h = Hash64::from_u64_word;
        let mut x = ExpectedCut { block: h(4), count: 0, due: 0, held: 0, reserved: 0, hidden_created: 0, visible: vec![] };
        x.add(0, h(3), DepositAtCut { opening: 30, burned: 10, parts: 1, due: 15, held: 5, released: true }, 10, || Ok(h(47)))
            .unwrap();
        let mut c = CourtServiceCutV3 {
            block: h(4),
            sources: 1,
            paid: 5,
            queued: 10,
            visible: vec![CourtSourcePaymentV3 { source: h(3), paid: 5, queued: 10 }],
        };
        let lock = x.reconcile(&c).unwrap();
        assert_eq!(lock["heldSompi"], "0");
        assert_eq!(lock["visibleSources"][0]["balanceId"], json!(h(47)));
        assert_eq!(lock["visibleSources"][0]["reservedSompi"], "5");
        let mut premature = c.clone();
        premature.paid += 1;
        premature.queued -= 1;
        premature.visible[0].paid += 1;
        premature.visible[0].queued -= 1;
        assert!(x.reconcile(&premature).is_none());
        c.queued += 1;
        c.visible[0].queued += 1;
        assert!(x.reconcile(&c).is_none());
    }
}
