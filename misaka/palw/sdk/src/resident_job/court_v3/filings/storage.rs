//! Reacquire unresolved provider reservations independently of the
//! bounded filing display, including generations which have retired.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::Position;

// A publication may be carried by a contributor distinct from the
// accepting block. Reacquire the exact transaction and signed roster.
fn publication_location((at, contributor, transaction): (Position, Hash64, Hash64)) -> Value {
    json!({"block":at.block, "group":at.group, "order":at.order, "ms":at.ms.to_string(),
        "sourceBlock":contributor, "transactionId":transaction})
}

#[derive(Default)]
struct Holds {
    count: u64,
    amount: u128,
    retired_count: u64,
    retired_amount: u128,
}

impl Holds {
    fn add(&mut self, value: u64, retired: bool) -> io::Result<()> {
        if value == 0 {
            return Err(bad("Court storage hold must be positive"));
        }
        let overflow = || bad("Court storage total overflow");
        self.count = self.count.checked_add(1).ok_or_else(overflow)?;
        self.amount = self.amount.checked_add(u128::from(value)).ok_or_else(overflow)?;
        if retired {
            self.retired_count = self.retired_count.checked_add(1).ok_or_else(overflow)?;
            self.retired_amount = self.retired_amount.checked_add(u128::from(value)).ok_or_else(overflow)?;
        }
        Ok(())
    }
}

struct Page {
    after: Option<Hash64>,
    last: Option<Hash64>,
    more: bool,
    totals: Holds,
    // The signed lease has a single canonical roster, regardless of
    // how many generations or prices were used. Retain one total per
    // provider and show only the actors appearing on this page.
    providers: BTreeMap<Hash64, Holds>,
    rows: Vec<(Hash64, Value)>,
}

impl Page {
    fn new(after: Option<Hash64>) -> Self {
        Self { after, last: None, more: false, totals: Holds::default(), providers: BTreeMap::new(), rows: Vec::new() }
    }

    fn observe(
        &mut self,
        id: Hash64,
        actor: Hash64,
        amount: u64,
        retired: bool,
        row: impl FnOnce() -> io::Result<Value>,
    ) -> io::Result<()> {
        self.totals.add(amount, retired)?;
        self.providers.entry(actor).or_default().add(amount, retired)?;
        if self.after.is_some() {
            if self.after == Some(id) {
                self.after = None;
            }
        } else if self.rows.len() < DISPLAY {
            self.rows.push((actor, row()?));
            self.last = Some(id);
        } else {
            self.more = true;
        }
        Ok(())
    }

    fn finish(mut self, inventory: Hash64) -> io::Result<Value> {
        if self.after.is_some() {
            return Err(bad("Court storage resume point is absent from this inventory"));
        }
        let next = if self.more { self.last } else { None };
        let mut providers = Vec::new();
        let mut rows = Vec::with_capacity(self.rows.len());
        let provider_count = self.providers.len();
        for (actor, row) in self.rows {
            if let Some(h) = self.providers.remove(&actor) {
                providers.push(json!({"actor":actor, "pendingCount":h.count.to_string(),
                    "reservedSompi":h.amount.to_string(), "retiredCount":h.retired_count.to_string(),
                    "retiredReservedSompi":h.retired_amount.to_string()}));
            }
            rows.push(row);
        }
        Ok(json!({
            "inventory":inventory, "nextAfter":next, "rows":rows,
            "pendingCount":self.totals.count.to_string(), "reservedSompi":self.totals.amount.to_string(),
            "retiredCount":self.totals.retired_count.to_string(),
            "retiredReservedSompi":self.totals.retired_amount.to_string(),
            "pendingProviderCount":provider_count.to_string(), "pageProvidersAcrossInventory":providers
        }))
    }
}

/// Supply (inventory, nextAfter) from the previous page. A changed
/// inventory requires a fresh first page. Totals cover the whole book
/// on every page, including the undisplayed rows. Provider totals
/// repeat across pages for the same actor and must not be summed.
/// Retired holds are a subset of the total. A missing publication
/// is not a zero balance. This API never signs a receipt or issues a payout.
pub fn selected_court_storage_v3(
    state: &PalwChainStateV2,
    claim: Hash64,
    reservation: Hash64,
    original: Hash64,
    work: Option<Hash64>,
    resume: Option<(Hash64, Hash64)>,
) -> io::Result<Option<Value>> {
    let Some(row) = state.gc2_selected_court_v3(claim)? else {
        return if resume.is_some() { Err(bad("Court storage selection changed")) } else { Ok(None) };
    };
    if row.claim != claim || row.reservation != reservation || row.original.block != original || Some(row.work) != work {
        return Err(bad("Court storage belongs to a different Original or reservation"));
    }
    court_storage_page_v3(state, claim, resume)
}

/// Claim-only inspection. The selected docket reader opens the registration,
/// original funding and signed journal. Use selected_court_storage_v3 to
/// additionally bind a previously observed Job. No docket is not a zero total.
pub fn court_storage_page_v3(state: &PalwChainStateV2, claim: Hash64, resume: Option<(Hash64, Hash64)>) -> io::Result<Option<Value>> {
    Ok(with_storage_page(state, claim, resume, |_, _| Ok(()))?.map(|(page, _)| page))
}

pub(in super::super) fn with_storage_page<T>(
    state: &PalwChainStateV2,
    claim: Hash64,
    resume: Option<(Hash64, Hash64)>,
    funding: impl FnOnce(&Book, Vec<(Hash64, Hash64, Hash64)>) -> io::Result<T>,
) -> io::Result<Option<(Value, T)>> {
    let mut page = Page::new(resume.map(|r| r.1));
    // Several providers can share one dedicated deposit. Show its
    // refund once per page, independently of the open-first ledger prefix.
    let mut sources = BTreeMap::new();
    // The funding callback follows the last visited row. Pass only
    // this page's positive (release block, refund credit, recipient)
    // triples from the same authenticated journal, without a second read.
    let targets = std::cell::RefCell::new(Vec::new());
    let inventory = state.inspect_gc2_court_storage_v3(
        claim,
        resume.map(|r| r.0),
        |item| {
            let e = item.entry;
            let s = &e.start;
            let lease = &item.announcement.lease;
            let d = item.balance;
            let others = d.held.checked_sub(item.amount).ok_or_else(|| bad("Court provider share exceeds its source"))?;
            let retired = s.generation < item.latest_generation;
            page.observe(item.reserve_id, item.provider.recipient, item.amount, retired, || {
                if let std::collections::btree_map::Entry::Vacant(slot) = sources.entry(s.source) {
                    let (costs, refund) = item.refund_terms()?;
                    let amount = item.release.fees.refund;
                    if let Some(id) = refund {
                        targets.borrow_mut().push((item.release.accepted.block, id, s.refund));
                    }
                    let delivery = d
                        .due
                        .checked_sub(amount)
                        .and_then(|v| v.checked_sub(costs.judgment))
                        .ok_or_else(|| bad("Court refund exceeds the original credits"))?;
                    let [start, publication] = item.publication_origins();
                    let first = item.first.position();
                    slot.insert(json!({
                        "source":s.source, "depositId":item.deposit_id, "releaseId":item.release_id,
                        "releaseBlock":item.release.accepted.block, "refundTo":s.refund,
                        "supplyStart":publication_location(start), "publication":publication_location(publication),
                        "g14":item.start_announcement.g14, "economicCertificate":item.announcement.economic.map(|(id, _)| id),
                        "first":{"block":first.block, "group":first.group, "order":first.order},
                        "deliverySompi":delivery.to_string(), "adjudicationSompi":costs.judgment.to_string(),
                        "reservedSompi":costs.storage.to_string(), "refundSompi":amount.to_string(), "refundCreditId":refund,
                        "unusedDeliverySompi":costs.unused_delivery.to_string(),
                        "unusedAdjudicationSompi":costs.unused_judgment.to_string(),
                        "unusedStorageSompi":costs.unused_storage.to_string()
                    }));
                }
                Ok(json!({
                    "depositId":item.deposit_id, "releaseId":item.release_id, "lease":item.scope.suppliers,
                    "reserveId":item.reserve_id, "status":"awaitingProviderEvidence",
                    "actor":item.provider.recipient, "approvalIndex":item.provider_index,
                    "reservedBytes":item.provider.bytes.to_string(),
                    "reservedSompi":item.amount.to_string(), "source":s.source, "payer":s.payer, "refundTo":s.refund,
                    "sourceDepositSompi":d.opening.to_string(), "sourceBurnSompi":d.burned.to_string(),
                    "sourceCreditsSompi":d.due.to_string(), "otherProviderReservesSompi":others.to_string(),
                    "caseDigest":s.case.digest, "slot":s.slot, "generation":s.generation.to_string(),
                    "latestGeneration":item.latest_generation.to_string(), "retiredGeneration":retired,
                    "publicationBlock":item.publication.position().block, "manifest":lease.manifest,
                    "leaseUntilMs":lease.until_ms.to_string(), "retainedUntilMs":lease.retained_until_ms.to_string(),
                    "firstBlock":item.first.position().block, "partCount":e.parts.len(), "storedBytes":e.stored.to_string(),
                    "releaseBlock":item.release.accepted.block
                }))
            })
        },
        |book| funding(book, targets.take()),
    )?;
    let Some((id, basis)) = inventory else { return Ok(None) };
    let mut report = page.finish(id)?;
    report["pageSources"] = Value::Array(sources.into_values().collect());
    report["providerSpendingAuthorized"] = json!(false);
    if report["pendingCount"] != "0" {
        report["providerEvidence"] = json!({
            "status":"awaitingProviderEvidence", "signedReservation":true,
            "missing":"providerPerformanceOrForfeiture", "lookup":"reserveId"
        });
    }
    Ok(Some((report, basis)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplier_locations_keep_acceptance_and_contributor_distinct_at_a_tied_clock() {
        let h = Hash64::from_u64_word;
        let at = Position { block: h(1), group: 2, order: 3, ms: 400 };
        let start = publication_location((at, h(5), h(6)));
        let economic = publication_location((Position { order: 4, ..at }, h(5), h(7)));
        assert_eq!(start["block"], json!(h(1)));
        assert_eq!(start["sourceBlock"], json!(h(5)));
        assert_eq!(start["ms"], economic["ms"]);
        assert_ne!(start["order"], economic["order"]);
        assert_ne!(start["transactionId"], economic["transactionId"]);
    }

    #[test]
    fn resumed_storage_reopens_billing_only_for_visible_reservations() {
        let h = Hash64::from_u64_word;
        let mut page = Page::new(Some(h(2)));
        for n in 1..=2 {
            page.observe(h(n), h(8), 5, true, || panic!("prior row")).unwrap();
        }
        page.observe(h(3), h(8), 7, false, || Ok(json!({"source":h(9)}))).unwrap();
        let report = page.finish(h(10)).unwrap();
        assert_eq!(report["reservedSompi"], "17");
        assert_eq!(report["rows"], json!([{"source":h(9)}]));
        let mut missing = Page::new(None);
        assert!(missing.observe(h(1), h(8), 1, false, || Err(bad("missing retained charges"))).is_err());
    }

    #[test]
    fn storage_pages_reopen_hidden_shares_by_id_without_turning_reserves_into_income() {
        let h = Hash64::from_u64_word;
        let read = |after| {
            let mut page = Page::new(after);
            for n in 1..=DISPLAY as u64 + 1 {
                page.observe(h(n), h(123), 5, false, || Ok(json!({"reserveId":h(n)}))).unwrap();
            }
            page.finish(h(88))
        };
        let first = read(None).unwrap();
        assert_eq!(first["rows"].as_array().unwrap().len(), DISPLAY);
        assert_eq!(first["nextAfter"], json!(h(DISPLAY as u64)));
        let tail = read(Some(h(DISPLAY as u64))).unwrap();
        assert_eq!(tail["rows"], json!([{"reserveId":h(DISPLAY as u64 + 1)}]));
        assert!(tail["nextAfter"].is_null());
        for page in [first, tail] {
            assert_eq!(page["reservedSompi"], ((DISPLAY + 1) * 5).to_string());
            assert_eq!(page["pendingCount"], (DISPLAY + 1).to_string());
            assert!(page.get("paidSompi").is_none());
        }
        assert!(read(Some(h(99))).is_err());
    }

    #[test]
    fn provider_totals_follow_retired_sources_across_pages_without_repricing() {
        let h = Hash64::from_u64_word;
        let read = |cursor| {
            let mut page = Page::new(cursor);
            page.observe(h(1), h(100), 3, true, || Ok(json!({"generation":"1"}))).unwrap();
            for n in 2..=DISPLAY as u64 {
                page.observe(h(n), h(101), 2, true, || Ok(json!({}))).unwrap();
            }
            page.observe(h(500), h(100), 5, false, || Ok(json!({"generation":"2"}))).unwrap();
            page.finish(h(700)).unwrap()
        };
        let head = read(None);
        let tail = read(Some(h(DISPLAY as u64)));
        assert_eq!(head["pendingProviderCount"], "2");
        assert_eq!(head["pageProvidersAcrossInventory"].as_array().unwrap().len(), 2);
        assert_eq!(tail["pageProvidersAcrossInventory"].as_array().unwrap().len(), 1);
        for report in [head, tail] {
            let actor = &report["pageProvidersAcrossInventory"][0];
            assert_eq!(actor["actor"], json!(h(100)));
            assert_eq!(actor["pendingCount"], "2");
            assert_eq!(actor["retiredCount"], "1");
            assert_eq!(actor["reservedSompi"], "8");
            assert_eq!(actor["retiredReservedSompi"], "3");
            assert_eq!(report["retiredReservedSompi"], (3 + 2 * (DISPLAY - 1)).to_string());
            assert_eq!(report["reservedSompi"], (8 + 2 * (DISPLAY - 1)).to_string());
        }
    }
}
