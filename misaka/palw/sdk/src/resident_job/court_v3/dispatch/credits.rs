//! Rebuild the source order and every charge independently of the RPC.
//! Display only a bounded prefix. The totals still cover all prior slots.
use super::*;
use kaspa_consensus_core::{
    api::CourtCreditsV3,
    palw_gc2::court_v3::upload::{Book, ServiceCredit, ServicePurpose},
    palw_state_v2::palw_panel_payout_key_v1,
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct ExpectedCredits {
    count: u64,
    totals: [u128; 3],
    shown: Vec<(Hash64, Hash64, ServiceCredit)>,
    // The paying edge drains only its parent's queue. A credit created
    // on the last committed edge is still pending, even outside DISPLAY.
    created: [u128; 3],
    by_source: BTreeMap<Hash64, u64>,
    available: BTreeMap<Hash64, u64>,
}

impl ExpectedCredits {
    pub(super) fn new(book: &Book, view: &PalwStateCarriageVerifiedV1) -> io::Result<Self> {
        let mut result = Self::default();
        book.visit_identified_credits(|ids, key, credit| {
            result.include(ids.deposit, key, credit, view.parent, || {
                view.state
                    .pending_payout(&palw_panel_payout_key_v1(&credit.recipient))
                    .filter(|p| p.payload == credit.recipient)
                    .map_or(0, |p| p.amount)
            })
        })?;
        Ok(result)
    }

    fn include(
        &mut self,
        deposit: Hash64,
        key: Hash64,
        credit: ServiceCredit,
        parent: Hash64,
        queue: impl FnOnce() -> u64,
    ) -> io::Result<()> {
        let error = || bad("Court service credit overflow");
        self.count = self.count.checked_add(1).ok_or_else(error)?;
        let amount = &mut self.totals[credit.purpose.column()];
        *amount = amount.checked_add(credit.amount.into()).ok_or_else(error)?;
        if credit.purpose == ServicePurpose::Delivery(0) && self.by_source.len() < DISPLAY {
            self.by_source.insert(credit.source, 0);
        }
        let visible = self.shown.len() < DISPLAY;
        if visible {
            self.shown.push((deposit, key, credit));
            self.available.entry(credit.recipient).or_insert_with(queue);
        }
        if credit.block == parent {
            let fresh = &mut self.created[credit.purpose.column()];
            *fresh = fresh.checked_add(credit.amount.into()).ok_or_else(error)?;
            if let Some(n) = self.by_source.get_mut(&credit.source) {
                *n = n.checked_add(credit.amount).ok_or_else(error)?;
            }
            // Reserve a hidden current-edge contribution before any
            // displayed credit can use this same recipient balance.
            if !visible && let Some(n) = self.available.get_mut(&credit.recipient) {
                *n = n.checked_sub(credit.amount).ok_or_else(|| bad("Court credit absent from selected parent queue"))?;
            }
        }
        Ok(())
    }

    pub(super) fn covers_sources(&self, ledger: &LedgerObservation) -> bool {
        ledger.visible.len() == self.by_source.len()
            && ledger.visible.iter().all(|s| self.by_source.get(&s.source).is_some_and(|&n| n <= s.queued))
    }

    pub(super) fn covers_total(&self, queued: u128) -> bool {
        self.created.into_iter().try_fold(0u128, u128::checked_add).is_some_and(|n| n <= queued)
    }

    pub(super) fn project(&self, data: &CourtCreditsV3, query: Query) -> Option<Value> {
        if self.count != data.count
            || self.shown.len() != data.visible.len()
            || (0..3).any(|i| data.queued[i] < self.created[i] || data.paid[i].checked_add(data.queued[i]) != Some(self.totals[i]))
        {
            return None;
        }
        let mut rows = Vec::new();
        let mut available = self.available.clone();
        for (i, ((deposit, key, expected), leg)) in self.shown.iter().zip(&data.visible).enumerate() {
            if *expected != leg.credit {
                return None;
            }
            let c = leg.credit;
            // The carriage commits to its parent, not to its own drain.
            // A shared queue key is emptied as a whole, once per edge.
            if let Some(output) = leg.drain {
                if c.block == query.parent || output.block == query.tip {
                    return None;
                }
            } else {
                let n = available.get_mut(&c.recipient)?;
                *n = n.checked_sub(c.amount)?;
            }
            // Only rows from the same deposit have chronological part
            // order. Across deposits only a common accrual edge is tied.
            if data.visible[..i].iter().any(|earlier| {
                let prior = earlier.credit;
                prior.recipient == c.recipient
                    && (prior.block == c.block && earlier.drain != leg.drain
                        || prior.source == c.source && earlier.drain.is_none() && leg.drain.is_some())
            }) {
                return None;
            }
            let (purpose, part) = match c.purpose {
                ServicePurpose::Delivery(i) => ("delivery", Some(i)),
                ServicePurpose::Judgment => ("adjudication", None),
                ServicePurpose::Refund => ("refund", None),
            };
            let drain = leg.drain.map(|o| {
                json!({"block":o.block,"transactionId":o.transaction,"outputIndex":o.index,
                "valueSompi":o.value.to_string()})
            });
            rows.push(json!({"depositId":deposit,"creditId":key,"source":c.source,"block":c.block,"recipient":c.recipient,
                "purpose":purpose,"partIndex":part,"amountSompi":c.amount.to_string(),"drain":drain}));
        }
        let column = |i: usize| json!({"paidSompi":data.paid[i].to_string(),"queuedSompi":data.queued[i].to_string()});
        Some(json!({"count":data.count.to_string(),"delivery":column(0),"adjudication":column(1),"refund":column(2),"rows":rows}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::CourtLegV3;
    #[test]
    fn a_matching_total_does_not_replace_the_original_part_payee_or_its_hidden_fee() {
        let h = Hash64::from_u64_word;
        let c = ServiceCredit { source: h(1), block: h(2), recipient: h(3), purpose: ServicePurpose::Delivery(0), amount: 7 };
        let shown: Vec<_> = (0..DISPLAY)
            .map(|i| (h(8), h(i as u64 + 20), ServiceCredit { purpose: ServicePurpose::Delivery(i as u32), ..c }))
            .collect();
        let expected = ExpectedCredits {
            count: DISPLAY as u64 + 1,
            totals: [7 * DISPLAY as u128, 0, 3],
            shown,
            available: BTreeMap::from([(h(3), 7 * DISPLAY as u64)]),
            ..Default::default()
        };
        let query = Query { tip: h(81), parent: h(80), claim: h(82) };
        let mut data = CourtCreditsV3 {
            count: expected.count,
            paid: [0; 3],
            queued: expected.totals,
            visible: expected.shown.iter().map(|&(_, _, credit)| CourtLegV3 { credit, drain: None }).collect(),
        };
        let result = expected.project(&data, query).unwrap();
        assert_eq!(result["rows"][0]["creditId"], json!(h(20)));
        assert_eq!(result["rows"][0]["depositId"], json!(h(8)));
        assert_eq!(result["refund"]["queuedSompi"], "3");
        data.visible[0].credit.recipient = h(4);
        assert!(expected.project(&data, query).is_none());
        data.visible[0].credit.recipient = h(3);
        data.queued[2] -= 1;
        data.queued[1] += 1;
        assert!(expected.project(&data, query).is_none());
    }

    #[test]
    fn a_current_refund_cannot_borrow_an_earlier_delivery_drain_or_another_pending_row() {
        use kaspa_consensus_core::api::CourtDrainV3;
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(91), parent: h(90), claim: h(4) };
        let part = ServiceCredit { source: h(5), recipient: h(7), block: h(80), purpose: ServicePurpose::Delivery(0), amount: 6 };
        let refund = ServiceCredit { purpose: ServicePurpose::Refund, block: q.parent, ..part };
        let mut expected = ExpectedCredits {
            count: 2,
            totals: [6, 0, 6],
            shown: vec![(h(10), h(11), part), (h(10), h(12), refund)],
            available: BTreeMap::from([(part.recipient, 6)]),
            created: [0, 0, 6],
            ..Default::default()
        };
        let drain = CourtDrainV3 { block: q.parent, transaction: h(55), index: Some(4), value: 17 };
        let mut data = CourtCreditsV3 {
            count: 2,
            paid: [6, 0, 0],
            queued: [0, 0, 6],
            visible: vec![CourtLegV3 { credit: part, drain: Some(drain) }, CourtLegV3 { credit: refund, drain: None }],
        };
        assert!(expected.project(&data, q).is_some());
        data.visible[0].drain = Some(CourtDrainV3 { block: q.tip, ..drain });
        assert!(expected.project(&data, q).is_none());
        data.visible[0].drain = None;
        data.visible[1].drain = Some(CourtDrainV3 { block: h(89), ..drain });
        data.paid = [0, 0, 6];
        data.queued = [6, 0, 0];
        assert!(expected.project(&data, q).is_none());
        // Even on a later edge, the same payee cannot have received
        // the refund while the earlier part was still in that queue.
        let later = Query { parent: h(92), tip: h(93), ..q };
        data.visible[1].drain = Some(CourtDrainV3 { block: later.parent, ..drain });
        expected.created = [0; 3];
        assert!(expected.project(&data, later).is_none());
        data.visible[1].drain = None;
        data.paid = [0; 3];
        data.queued = expected.totals;
        assert!(expected.project(&data, later).is_none());
        expected.available.insert(part.recipient, 12);
        assert!(expected.project(&data, later).is_some());
    }

    #[test]
    fn two_generations_credited_on_one_edge_share_the_drain_and_keep_their_own_minima() {
        use kaspa_consensus_core::api::{CourtDrainV3, CourtSourcePaymentV3};
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(91), parent: h(90), claim: h(4) };
        let a = ServiceCredit { source: h(5), recipient: h(7), block: h(80), purpose: ServicePurpose::Delivery(0), amount: 6 };
        let b = ServiceCredit { source: h(6), ..a };
        let mut expected = ExpectedCredits::default();
        expected.include(h(10), h(11), a, q.parent, || 6).unwrap();
        expected.include(h(20), h(21), b, q.parent, || panic!("one shared queue")).unwrap();
        let drain = CourtDrainV3 { block: h(81), transaction: h(55), index: None, value: 17 };
        let mut data = CourtCreditsV3 {
            count: 2,
            paid: [12, 0, 0],
            queued: [0; 3],
            visible: vec![CourtLegV3 { credit: a, drain: Some(drain) }, CourtLegV3 { credit: b, drain: Some(drain) }],
        };
        assert!(expected.project(&data, q).is_some());
        data.visible[0].drain = None;
        data.paid[0] = 6;
        data.queued[0] = 6;
        assert!(expected.project(&data, q).is_none());
        // Older RPC views can prove aggregate or source totals only.
        // Include a current credit beyond the displayed credit prefix.
        for i in 1..(DISPLAY - 1) {
            let part = ServiceCredit { purpose: ServicePurpose::Delivery(i as u32), ..b };
            expected.include(h(20), h(100 + i as u64), part, q.parent, || panic!("one shared queue")).unwrap();
        }
        let refund = ServiceCredit { purpose: ServicePurpose::Refund, block: q.parent, amount: 3, ..b };
        expected.include(h(20), h(233), refund, q.parent, || panic!("hidden row")).unwrap();
        assert_eq!(expected.available[&a.recipient], 3);
        assert_eq!(expected.shown.len(), DISPLAY);
        assert_eq!(expected.created, [0, 0, 3]);
        assert!(!expected.covers_total(2));
        assert!(expected.covers_total(3));
        let subtotal = (DISPLAY as u64 - 1) * 6;
        let mut ledger = LedgerObservation {
            totals: Observation {
                sources: 2,
                paid: u128::from(6 + subtotal),
                queued: 3,
                generation: 1,
                import_epoch: 2,
                parent_daa: 3,
            },
            visible: vec![
                CourtSourcePaymentV3 { source: a.source, paid: 6, queued: 0 },
                CourtSourcePaymentV3 { source: b.source, paid: subtotal, queued: 3 },
            ],
        };
        assert!(expected.covers_sources(&ledger));
        ledger.visible[0] = CourtSourcePaymentV3 { source: a.source, paid: 3, queued: 3 };
        ledger.visible[1] = CourtSourcePaymentV3 { source: b.source, paid: subtotal + 3, queued: 0 };
        assert!(!expected.covers_sources(&ledger));
    }
}
