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
    visible: Vec<(Hash64, DepositAtCut)>,
}

impl ExpectedCut {
    pub(super) fn new(book: &Book, at: CourtPointV3, lock: bool) -> io::Result<Self> {
        let mut expected = Self { block: at.block, count: 0, due: 0, held: 0, reserved: 0, visible: vec![] };
        for (index, (&id, entry)) in book.filings_open_first().enumerate() {
            if lock {
                let d = book.deposit_at_lock(id, at.block, at.ms)?;
                expected.add(index, entry.start.source, d)?;
            } else if let Some(d) = book.deposit_at_publication_miss(id, at.block, at.ms)? {
                expected.add(index, entry.start.source, d)?;
            }
        }
        Ok(expected)
    }

    fn add(&mut self, index: usize, source: Hash64, d: DepositAtCut) -> io::Result<()> {
        let overflow = || bad("Court publication cut totals overflow");
        self.count = self.count.checked_add(1).ok_or_else(overflow)?;
        self.due = self.due.checked_add(u128::from(d.due)).ok_or_else(overflow)?;
        let column = if d.released { &mut self.reserved } else { &mut self.held };
        *column = column.checked_add(u128::from(d.held)).ok_or_else(overflow)?;
        if index < DISPLAY {
            self.visible.push((source, d));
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
        for (&(source, d), cash) in self.visible.iter().zip(&c.visible) {
            if source != cash.source {
                return None;
            }
            d.prior(cash.paid, cash.queued).ok()?;
            rows.push(
                json!({"source":source,"partCount":d.parts,"paidSompi":cash.paid.to_string(),"queuedSompi":cash.queued.to_string(),
                "heldSompi":(if d.released {0} else {d.held}).to_string(),
                "reservedSompi":(if d.released {d.held} else {0}).to_string()}),
            );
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
        let mut x = ExpectedCut { block: h(1), count: 0, due: 0, held: 0, reserved: 0, visible: vec![] };
        let live = DepositAtCut { opening: 30, burned: 10, parts: 1, due: 5, held: 15, released: false };
        x.add(1, h(2), live).unwrap();
        x.add(DISPLAY, h(3), DepositAtCut { held: 5, due: 15, released: true, ..live }).unwrap();
        let mut cut = CourtServiceCutV3 {
            block: h(1),
            sources: 2,
            paid: 15,
            queued: 5,
            visible: vec![CourtSourcePaymentV3 { source: h(2), paid: 0, queued: 5 }],
        };
        let view = x.reconcile(&cut).unwrap();
        assert_eq!(view["visibleSources"][0]["partCount"], 1);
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
        let mut x = ExpectedCut { block: h(4), count: 0, due: 0, held: 0, reserved: 0, visible: vec![] };
        x.add(0, h(3), DepositAtCut { opening: 30, burned: 10, parts: 1, due: 15, held: 5, released: true }).unwrap();
        let mut c = CourtServiceCutV3 {
            block: h(4),
            sources: 1,
            paid: 5,
            queued: 10,
            visible: vec![CourtSourcePaymentV3 { source: h(3), paid: 5, queued: 10 }],
        };
        let lock = x.reconcile(&c).unwrap();
        assert_eq!(lock["heldSompi"], "0");
        assert_eq!(lock["visibleSources"][0]["reservedSompi"], "5");
        c.queued += 1;
        c.visible[0].queued += 1;
        assert!(x.reconcile(&c).is_none());
    }
}
