//! Rebuild the source order and every charge independently of the RPC.
//! Display only a bounded prefix. The totals still cover all prior slots.
use super::*;
use kaspa_consensus_core::{
    api::CourtCreditsV3,
    palw_gc2::court_v3::upload::{Book, ServiceCredit, ServicePurpose},
    palw_state_v2::palw_panel_payout_key_v1,
};
use std::collections::BTreeMap;

// One recipient queue is drained as a whole. If a credit outside
// the RPC prefix accrued on the same selected block, it consumed the
// same output (or is still queued). Bound the keys by visible rows
// and the source breakdown by visible deposits, never by the journal.
#[derive(Default)]
struct SharedQueue {
    amounts: [u64; 3],
    sources: BTreeMap<Hash64, u64>,
    refunds: Vec<(Hash64, Hash64, ServiceCredit)>,
}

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
    shared: BTreeMap<(Hash64, Hash64), SharedQueue>,
    watched: BTreeMap<Hash64, Hash64>,
    parent_refunds: Vec<(Hash64, Hash64, ServiceCredit)>,
    missing_queue: bool,
}

impl ExpectedCredits {
    pub(super) fn new(book: &Book, view: &PalwStateCarriageVerifiedV1) -> io::Result<Self> {
        let result = Self::for_page(book, view, Vec::new())?;
        if result.missing_queue {
            return Err(bad("Court credit absent from selected parent queue"));
        }
        Ok(result)
    }

    pub(super) fn for_page(
        book: &Book,
        view: &PalwStateCarriageVerifiedV1,
        targets: Vec<(Hash64, Hash64, Hash64)>,
    ) -> io::Result<Self> {
        let mut result = Self::default();
        let queue = |actor| {
            view.state.pending_payout(&palw_panel_payout_key_v1(&actor)).filter(|p| p.payload == actor).map_or(0, |p| p.amount)
        };
        result.watch_refunds(view.parent, targets, &queue)?;
        book.visit_identified_credits(|ids, key, credit| {
            result.include(ids.deposit, key, credit, view.parent, || queue(credit.recipient))
        })?;
        if !result.watched.is_empty() {
            return Err(bad("Court refund absent from selected credits"));
        }
        Ok(result)
    }

    // Enrol the actual beneficiaries before walking the book: a prior
    // hidden delivery or refund to the same address consumes queue room.
    fn watch_refunds(
        &mut self,
        parent: Hash64,
        targets: Vec<(Hash64, Hash64, Hash64)>,
        queue: impl Fn(Hash64) -> u64,
    ) -> io::Result<()> {
        if targets.len() > DISPLAY {
            return Err(bad("Court refund page exceeded"));
        }
        for (block, key, actor) in targets {
            if block != parent {
                continue;
            }
            if self.watched.insert(key, actor).is_some() {
                return Err(bad("duplicate Court refund"));
            }
            self.available.entry(actor).or_insert_with(|| queue(actor));
        }
        Ok(())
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
            self.shared.entry((credit.recipient, credit.block)).or_default();
        } else if let Some(tail) = self.shared.get_mut(&(credit.recipient, credit.block)) {
            let subtotal = &mut tail.amounts[credit.purpose.column()];
            *subtotal = subtotal.checked_add(credit.amount).ok_or_else(error)?;
            if self.by_source.contains_key(&credit.source) {
                let n = tail.sources.entry(credit.source).or_default();
                *n = n.checked_add(credit.amount).ok_or_else(error)?;
                if credit.purpose == ServicePurpose::Refund {
                    // A checked Book emits at most one refund per source.
                    tail.refunds.push((deposit, key, credit));
                }
            }
        }
        if let Some(recipient) = self.watched.remove(&key) {
            if credit.block != parent || credit.purpose != ServicePurpose::Refund || credit.recipient != recipient {
                return Err(bad("Court refund differs from selected release"));
            }
            // Do not repeat a credit already covered by the prefix
            // or by its same-block shared output.
            let shared = self.by_source.contains_key(&credit.source) && self.shared.contains_key(&(recipient, credit.block));
            if !visible && !shared {
                self.parent_refunds.push((deposit, key, credit));
            }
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
                match n.checked_sub(credit.amount) {
                    Some(left) => *n = left,
                    None => self.missing_queue = true,
                }
            }
        }
        Ok(())
    }

    pub(super) fn covers_sources(&self, ledger: &LedgerObservation) -> bool {
        // Older queued amounts already charged to a visible deposit
        // cannot fund a new refund in the undisplayed source suffix.
        let room = ledger.visible.iter().try_fold(ledger.totals.queued, |remaining, s| {
            let older = s.queued.checked_sub(*self.by_source.get(&s.source)?)?;
            remaining.checked_sub(older.into())
        });
        ledger.visible.len() == self.by_source.len() && room.is_some_and(|n| self.covers_total(n))
    }

    pub(super) fn covers_total(&self, queued: u128) -> bool {
        !self.missing_queue && self.created.into_iter().try_fold(0u128, u128::checked_add).is_some_and(|n| n <= queued)
    }

    // Reopen only credits from the exact same queue and accrual block.
    // A payment to the same actor on another block is insufficient.
    pub(super) fn project_ledger(&self, observation: &CreditObservation, query: Query) -> Option<Value> {
        let data = &observation.credits;
        let (mut result, mut available) = self.project_visible(data, query)?;
        let mut sources = BTreeMap::new();
        for s in &observation.current.visible {
            let fresh = *self.by_source.get(&s.source)?;
            if sources.insert(s.source, [s.queued.checked_sub(fresh)?, s.paid]).is_some() {
                return None;
            }
        }
        let mut remaining = [data.queued, data.paid];
        for (n, fresh) in remaining[0].iter_mut().zip(self.created) {
            *n = n.checked_sub(fresh)?;
        }
        let mut drains = BTreeMap::new();
        let mut used = std::collections::BTreeSet::new();
        let mut refunds = Vec::new();
        for (index, leg) in data.visible.iter().enumerate() {
            let c = leg.credit;
            let key = (c.recipient, c.block);
            let tail = if used.insert(key) { self.shared.get(&key) } else { None };
            let side = usize::from(leg.drain.is_some());
            // All parent-edge credits were subtracted above. The queue
            // reserves its hidden parent contributions in include().
            // Visible queued rows have already been charged by project_visible.
            let mut total = if leg.drain.is_some() { c.amount } else { 0 };
            if c.block != query.parent {
                let n = &mut sources.get_mut(&c.source)?[side];
                *n = n.checked_sub(c.amount)?;
                let n = &mut remaining[side][c.purpose.column()];
                *n = n.checked_sub(c.amount.into())?;
                if let Some(hidden) = tail {
                    for (&source, &amount) in &hidden.sources {
                        // A later credit in this deposit cannot be paid
                        // while an older credit to that payee is queued.
                        if leg.drain.is_some()
                            && data.visible.iter().any(|prior| {
                                prior.credit.source == source && prior.credit.recipient == c.recipient && prior.drain.is_none()
                            })
                        {
                            return None;
                        }
                        let n = &mut sources.get_mut(&source)?[side];
                        *n = n.checked_sub(amount)?;
                    }
                    for (n, amount) in remaining[side].iter_mut().zip(hidden.amounts) {
                        *n = n.checked_sub(amount.into())?;
                        total = total.checked_add(amount)?;
                    }
                }
            }
            let balance = if let Some(output) = leg.drain {
                // Several accrual blocks may use one physical drain.
                drains.entry((c.recipient, output.block)).or_insert(output.value)
            } else {
                available.get_mut(&c.recipient)?
            };
            *balance = balance.checked_sub(total)?;
            if let Some(hidden) = tail {
                let anchor = &result["rows"][index];
                for &(deposit, id, refund) in &hidden.refunds {
                    refunds.push(json!({"source":refund.source, "depositId":deposit, "creditId":id,
                        "block":refund.block, "recipient":refund.recipient, "amountSompi":refund.amount.to_string(),
                        "purpose":"refund", "drain":anchor["drain"], "sharedWithCreditId":anchor["creditId"]}));
                }
            }
        }
        if !self.parent_refunds.is_empty() {
            let mut queued = Vec::new();
            for &(deposit, key, credit) in &self.parent_refunds {
                if credit.block != query.parent {
                    return None;
                }
                queued.push(json!({"source":credit.source, "depositId":deposit, "creditId":key,
                    "recipient":credit.recipient, "amountSompi":credit.amount.to_string(),
                    "block":credit.block, "purpose":"refund", "drain":null, "parentQueue":true}));
            }
            result["parentQueueRefunds"] = Value::Array(queued);
        }
        if !refunds.is_empty() {
            result["sharedRefunds"] = Value::Array(refunds);
        }
        Some(result)
    }

    fn project_visible(&self, data: &CourtCreditsV3, query: Query) -> Option<(Value, BTreeMap<Hash64, u64>)> {
        if self.missing_queue
            || self.count != data.count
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
        let report =
            json!({"count":data.count.to_string(),"delivery":column(0),"adjudication":column(1),"refund":column(2),"rows":rows});
        Some((report, available))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::CourtLegV3;
    #[test]
    fn parent_refund_beyond_both_prefixes_needs_its_own_undrained_queue_balance() {
        use kaspa_consensus_core::api::CourtSourcePaymentV3;
        let h = Hash64::from_u64_word;
        let q = Query { claim: h(1), tip: h(3), parent: h(2) };
        let n = DISPLAY as u64;
        let recipient = h(901);
        let refund = ServiceCredit { source: h(900), block: q.parent, recipient, purpose: ServicePurpose::Refund, amount: 10 };
        let project = |balance, release| {
            let refund = ServiceCredit { block: release, ..refund };
            let mut expected = ExpectedCredits::default();
            expected.watch_refunds(q.parent, vec![(release, h(904), recipient)], |_| balance).unwrap();
            let mut rows = Vec::new();
            for i in 0..n {
                let credit = ServiceCredit {
                    source: h(100 + i),
                    block: h(90),
                    recipient: h(80),
                    purpose: ServicePurpose::Delivery(0),
                    amount: 1,
                };
                expected.include(h(200 + i), h(300 + i), credit, q.parent, || n).unwrap();
                rows.push(CourtSourcePaymentV3 { source: credit.source, paid: 0, queued: 1 });
            }
            // The hidden delivery consumes five units before this page's
            // refund. None of the displayed credits names this payee.
            let first = ServiceCredit { purpose: ServicePurpose::Delivery(0), amount: 5, ..refund };
            expected.include(h(902), h(903), first, q.parent, || unreachable!()).unwrap();
            expected.include(h(902), h(904), refund, q.parent, || unreachable!()).unwrap();
            let obs = CreditObservation {
                current: LedgerObservation {
                    totals: Observation {
                        sources: n + 1,
                        paid: 0,
                        queued: u128::from(n + 15),
                        generation: 1,
                        import_epoch: 2,
                        parent_daa: 3,
                    },
                    visible: rows,
                },
                missed: None,
                locked: None,
                credits: CourtCreditsV3 {
                    count: expected.count,
                    visible: expected.shown.iter().map(|&(_, _, credit)| CourtLegV3 { credit, drain: None }).collect(),
                    paid: [0; 3],
                    queued: expected.totals,
                },
            };
            (expected, obs)
        };
        let (expected, mut obs) = project(15, q.parent);
        assert!(expected.covers_sources(&obs.current));
        let result = expected.project_ledger(&obs, q).unwrap();
        let row = &result["parentQueueRefunds"][0];
        assert_eq!(row["creditId"], json!(h(904)));
        assert_eq!(row["amountSompi"], "10");
        assert!(row["drain"].is_null());
        assert!(result.get("sharedRefunds").is_none());
        obs.current.totals.paid += 1;
        obs.current.totals.queued -= 1;
        assert!(!expected.covers_sources(&obs.current));
        let (short, obs) = project(14, q.parent);
        assert!(!short.covers_sources(&obs.current));
        assert!(short.project_ledger(&obs, q).is_none());
        let (old, obs) = project(15, h(90));
        assert!(old.project_ledger(&obs, q).unwrap().get("parentQueueRefunds").is_none());
        let mut wrong = ExpectedCredits::default();
        wrong.watch_refunds(q.parent, vec![(q.parent, h(904), h(91))], |_| 15).unwrap();
        assert!(wrong.include(h(902), h(904), refund, q.parent, || 15).is_err());
    }

    #[test]
    fn refund_past_the_credit_prefix_must_fit_the_shared_queue_and_actual_drain() {
        use kaspa_consensus_core::api::{CourtDrainV3, CourtSourcePaymentV3};
        let h = Hash64::from_u64_word;
        let first = (DISPLAY - 1) as u64;
        let gross = first + 9;
        let query = Query { claim: h(1), tip: h(20), parent: h(19) };
        let part = ServiceCredit { source: h(5), block: h(10), recipient: h(3), purpose: ServicePurpose::Delivery(0), amount: 1 };
        let last = ServiceCredit { source: h(6), block: h(11), amount: 6, ..part };
        let refund = ServiceCredit { purpose: ServicePurpose::Refund, amount: 3, ..last };
        let setup = |q: Query, queue: u64, hidden: ServiceCredit, paid: bool| {
            let mut expected = ExpectedCredits::default();
            expected.watch_refunds(q.parent, vec![(hidden.block, h(201), hidden.recipient)], |_| queue).unwrap();
            for i in 0..first {
                let c = ServiceCredit { purpose: ServicePurpose::Delivery(i as u32), ..part };
                expected.include(h(80), h(100 + i), c, q.parent, || queue).unwrap();
            }
            expected.include(h(81), h(200), last, q.parent, || panic!("same queue")).unwrap();
            expected.include(h(81), h(201), hidden, q.parent, || panic!("outside display")).unwrap();
            let drain = paid.then_some(CourtDrainV3 { block: h(15), transaction: h(16), index: Some(2), value: gross });
            let (a, b) = if paid { (gross, 0) } else { (0, gross) };
            let source = |source, n| CourtSourcePaymentV3 { source, paid: if paid { n } else { 0 }, queued: if paid { 0 } else { n } };
            let observation = CreditObservation {
                current: LedgerObservation {
                    totals: Observation {
                        sources: 2,
                        paid: a.into(),
                        queued: b.into(),
                        generation: 1,
                        import_epoch: 2,
                        parent_daa: 3,
                    },
                    visible: vec![source(part.source, first), source(last.source, 9)],
                },
                missed: None,
                locked: None,
                credits: CourtCreditsV3 {
                    count: expected.count,
                    visible: expected.shown.iter().map(|&(_, _, credit)| CourtLegV3 { credit, drain }).collect(),
                    paid: if paid { expected.totals } else { [0; 3] },
                    queued: if paid { [0; 3] } else { expected.totals },
                },
            };
            (expected, observation)
        };
        let (expected, mut obs) = setup(query, 0, refund, true);
        let report = expected.project_ledger(&obs, query).unwrap();
        assert_eq!(report["rows"].as_array().unwrap().len(), DISPLAY);
        let row = &report["sharedRefunds"][0];
        assert_eq!(row["source"], json!(last.source));
        assert_eq!(row["depositId"], json!(h(81)));
        assert_eq!(row["sharedWithCreditId"], json!(h(200)));
        assert_eq!(row["creditId"], json!(h(201)));
        assert_eq!(row["amountSompi"], "3");
        assert_eq!(row["drain"]["valueSompi"], gross.to_string());
        // The output covers the displayed deliveries but not the refund.
        for leg in &mut obs.credits.visible {
            leg.drain.as_mut().unwrap().value -= 1;
        }
        assert!(expected.project_ledger(&obs, query).is_none());
        let (expected, mut obs) = setup(query, 0, refund, true);
        obs.credits.paid[2] = 0;
        obs.credits.queued[2] = 3;
        obs.current.visible[1].paid = 6;
        obs.current.visible[1].queued = 3;
        obs.current.totals.paid -= 3;
        obs.current.totals.queued += 3;
        assert!(expected.project_ledger(&obs, query).is_none());
        for q in [query, Query { parent: last.block, ..query }] {
            let (expected, obs) = setup(q, gross, refund, false);
            let queued = expected.project_ledger(&obs, q).unwrap();
            assert!(queued["sharedRefunds"][0]["drain"].is_null());
            assert!(queued.get("parentQueueRefunds").is_none());
            let (short, obs) = setup(q, gross - 1, refund, false);
            assert!(short.project_ledger(&obs, q).is_none());
        }
        for other in [ServiceCredit { block: h(12), ..refund }, ServiceCredit { recipient: h(4), ..refund }] {
            let (expected, obs) = setup(query, 0, other, true);
            assert!(expected.project_ledger(&obs, query).unwrap().get("sharedRefunds").is_none());
        }
    }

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
        let (result, _) = expected.project_visible(&data, query).unwrap();
        assert_eq!(result["rows"][0]["creditId"], json!(h(20)));
        assert_eq!(result["rows"][0]["depositId"], json!(h(8)));
        assert_eq!(result["refund"]["queuedSompi"], "3");
        data.visible[0].credit.recipient = h(4);
        assert!(expected.project_visible(&data, query).is_none());
        data.visible[0].credit.recipient = h(3);
        data.queued[2] -= 1;
        data.queued[1] += 1;
        assert!(expected.project_visible(&data, query).is_none());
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
        assert!(expected.project_visible(&data, q).is_some());
        data.visible[0].drain = Some(CourtDrainV3 { block: q.tip, ..drain });
        assert!(expected.project_visible(&data, q).is_none());
        data.visible[0].drain = None;
        data.visible[1].drain = Some(CourtDrainV3 { block: h(89), ..drain });
        data.paid = [0, 0, 6];
        data.queued = [6, 0, 0];
        assert!(expected.project_visible(&data, q).is_none());
        // Even on a later edge, the same payee cannot have received
        // the refund while the earlier part was still in that queue.
        let later = Query { parent: h(92), tip: h(93), ..q };
        data.visible[1].drain = Some(CourtDrainV3 { block: later.parent, ..drain });
        expected.created = [0; 3];
        assert!(expected.project_visible(&data, later).is_none());
        data.visible[1].drain = None;
        data.paid = [0; 3];
        data.queued = expected.totals;
        assert!(expected.project_visible(&data, later).is_none());
        expected.available.insert(part.recipient, 12);
        assert!(expected.project_visible(&data, later).is_some());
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
        assert!(expected.project_visible(&data, q).is_some());
        data.visible[0].drain = None;
        data.paid[0] = 6;
        data.queued[0] = 6;
        assert!(expected.project_visible(&data, q).is_none());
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
