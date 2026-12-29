//! Reacquire unresolved provider reservations independently of the
//! bounded filing display, including generations which have retired.
use super::*;

struct Page {
    after: Option<Hash64>,
    last: Option<Hash64>,
    more: bool,
    count: u64,
    amount: u128,
    rows: Vec<Value>,
}

impl Page {
    fn new(after: Option<Hash64>) -> Self {
        Self { after, last: None, more: false, count: 0, amount: 0, rows: Vec::new() }
    }

    fn observe(&mut self, id: Hash64, amount: u64, row: impl FnOnce() -> Value) -> io::Result<()> {
        self.count = self.count.checked_add(1).ok_or_else(|| bad("Court storage count overflow"))?;
        self.amount = self.amount.checked_add(u128::from(amount)).ok_or_else(|| bad("Court storage total overflow"))?;
        if self.after.is_some() {
            if self.after == Some(id) {
                self.after = None;
            }
        } else if self.rows.len() < DISPLAY {
            self.rows.push(row());
            self.last = Some(id);
        } else {
            self.more = true;
        }
        Ok(())
    }

    fn finish(self, inventory: Hash64) -> io::Result<Value> {
        if self.after.is_some() {
            return Err(bad("Court storage resume point is absent from this inventory"));
        }
        let next = if self.more { self.last } else { None };
        Ok(json!({
            "inventory":inventory, "nextAfter":next, "rows":self.rows,
            "pendingCount":self.count.to_string(), "reservedSompi":self.amount.to_string()
        }))
    }
}

/// Supply (inventory, nextAfter) from the previous page. A changed
/// inventory requires a fresh first page. Totals cover the whole book
/// on every page, including the undisplayed rows. A missing publication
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
            page.observe(item.reserve_id, item.amount, || {
                json!({
                    "depositId":item.deposit_id, "releaseId":item.release_id, "lease":item.scope.suppliers,
                    "reserveId":item.reserve_id, "status":"awaitingProviderEvidence",
                    "actor":item.provider.recipient, "reservedBytes":item.provider.bytes.to_string(),
                    "reservedSompi":item.amount.to_string(), "source":s.source, "payer":s.payer, "refundTo":s.refund,
                    "sourceDepositSompi":d.opening.to_string(), "sourceBurnSompi":d.burned.to_string(),
                    "sourceCreditsSompi":d.due.to_string(), "otherProviderReservesSompi":others.to_string(),
                    "caseDigest":s.case.digest, "slot":s.slot, "generation":s.generation.to_string(),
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
                page.observe(h(n), 5, || json!({"reserveId":h(n)})).unwrap();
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
}
