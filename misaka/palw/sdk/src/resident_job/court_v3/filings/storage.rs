//! Reacquire unresolved provider reservations independently of the
//! bounded filing display, including generations which have retired.
use super::*;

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

    fn observe(&mut self, id: Hash64, actor: Hash64, amount: u64, retired: bool, row: impl FnOnce() -> Value) -> io::Result<()> {
        self.totals.add(amount, retired)?;
        self.providers.entry(actor).or_default().add(amount, retired)?;
        if self.after.is_some() {
            if self.after == Some(id) {
                self.after = None;
            }
        } else if self.rows.len() < DISPLAY {
            self.rows.push((actor, row()));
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
    Ok(with_storage_page(state, claim, resume, |_| Ok(()))?.map(|(page, _)| page))
}

pub(in super::super) fn with_storage_page<T>(
    state: &PalwChainStateV2,
    claim: Hash64,
    resume: Option<(Hash64, Hash64)>,
    funding: impl FnOnce(&Book) -> io::Result<T>,
) -> io::Result<Option<(Value, T)>> {
    let mut page = Page::new(resume.map(|r| r.1));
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
                json!({
                    "depositId":item.deposit_id, "releaseId":item.release_id, "lease":item.scope.suppliers,
                    "reserveId":item.reserve_id, "status":"awaitingProviderEvidence",
                    "actor":item.provider.recipient, "reservedBytes":item.provider.bytes.to_string(),
                    "reservedSompi":item.amount.to_string(), "source":s.source, "payer":s.payer, "refundTo":s.refund,
                    "sourceDepositSompi":d.opening.to_string(), "sourceBurnSompi":d.burned.to_string(),
                    "sourceCreditsSompi":d.due.to_string(), "otherProviderReservesSompi":others.to_string(),
                    "caseDigest":s.case.digest, "slot":s.slot, "generation":s.generation.to_string(),
                    "latestGeneration":item.latest_generation.to_string(), "retiredGeneration":retired,
                    "publicationBlock":item.publication.position().block, "manifest":lease.manifest,
                    "leaseUntilMs":lease.until_ms.to_string(), "retainedUntilMs":lease.retained_until_ms.to_string(),
                    "firstBlock":item.first.position().block, "partCount":e.parts.len(), "storedBytes":e.stored.to_string(),
                    "releaseBlock":item.release.accepted.block
                })
            })
        },
        funding,
    )?;
    inventory.map(|(id, basis)| Ok((page.finish(id)?, basis))).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_pages_reopen_hidden_shares_by_id_without_turning_reserves_into_income() {
        let h = Hash64::from_u64_word;
        let read = |after| {
            let mut page = Page::new(after);
            for n in 1..=DISPLAY as u64 + 1 {
                page.observe(h(n), h(123), 5, false, || json!({"reserveId":h(n)})).unwrap();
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
            page.observe(h(1), h(100), 3, true, || json!({"generation":"1"})).unwrap();
            for n in 2..=DISPLAY as u64 {
                page.observe(h(n), h(101), 2, true, || json!({})).unwrap();
            }
            page.observe(h(500), h(100), 5, false, || json!({"generation":"2"})).unwrap();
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
