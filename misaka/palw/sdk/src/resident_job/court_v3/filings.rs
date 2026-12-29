//! Read from the same checked journal as the publication. A returned
//! credit is a liability, never by itself evidence of a mined payment.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::upload::{Book, DepositHistory, Status};
use std::collections::BTreeMap;
mod storage;
pub(super) use storage::with_storage_page;
pub use storage::{court_storage_page_v3, selected_court_storage_v3};

fn sum(values: impl IntoIterator<Item = u64>) -> io::Result<u64> {
    values.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(|| bad("Court charge overflow"))
}

fn verify_total(opening: u64, items: [u64; 6]) -> io::Result<()> {
    if sum(items)? != opening {
        return Err(bad("Court charge differs from the original deposit"));
    }
    Ok(())
}

// Dedicated deposits are one native denomination. A merged payout
// queue in the current state cannot establish which credits were drained.
#[derive(Default)]
struct Totals([u128; 7]);
impl Totals {
    fn add(&mut self, deposit: u64, charges: [u64; 6]) -> io::Result<()> {
        verify_total(deposit, charges)?;
        for (sum, n) in self.0.iter_mut().zip(std::iter::once(deposit).chain(charges)) {
            *sum = sum.checked_add(u128::from(n)).ok_or_else(|| bad("Court filing total overflow"))?;
        }
        Ok(())
    }
    fn report(self) -> Value {
        let [deposit, burn, delivery, held, storage, judgment, refund] = self.0.map(|n| n.to_string());
        json!({"depositSompi":deposit, "burnSompi":burn, "deliverySompi":delivery, "heldSompi":held,
            "reservedSompi":storage, "adjudicationSompi":judgment, "refundSompi":refund,
            "settlement":"payoutHistoryRequired"})
    }
}

// This breakdown comes from the authenticated parts and release alone.
// Paid vs queued still requires an independent selected-history read.
fn failure_balance(history: DepositHistory) -> io::Result<Value> {
    let mut later = history.current.due;
    let first = if let Some(d) = history.at_failure {
        d.check_successor(history.current)?;
        later = later.checked_sub(d.due).ok_or_else(|| bad("Court charge precedes its accepted deposit"))?;
        Some(json!({"partCount":d.parts,"creditsSompi":d.due.to_string(),
            "heldSompi":(if d.released {0} else {d.held}).to_string(),
            "reservedSompi":(if d.released {d.held} else {0}).to_string()}))
    } else {
        None
    };
    Ok(json!({"atCut":first,"subsequentCreditsSompi":later.to_string()}))
}

// Prefer unresolved cases even if earlier retired slots fill the first page.
// Case and provider prefixes have separate bounds. Every displayed case
// shows the exact total including any omitted provider allocations.
pub(super) fn project(book: &Book, deposits: Option<&BTreeMap<Hash64, DepositHistory>>) -> io::Result<Value> {
    let closed = book.releases.len();
    let count = book.entries.len();
    let open = count.checked_sub(closed).ok_or_else(|| bad("orphaned Court release"))?;
    let mut rows = Vec::new();
    let mut room = DISPLAY;
    let mut totals = Totals::default();
    let mut retired_storage = 0u128;
    for (case, entry) in book.filings_open_first() {
        let s = &entry.start;
        let last = entry.parts.last().ok_or_else(|| bad("empty selected Court filing"))?;
        let n = entry.parts.len();
        let delivery = sum(s.quote.delivery.get(..n).ok_or_else(|| bad("missing Court delivery quote"))?.iter().copied())?;
        let opening = s.quote.total()?;
        let occupation = s.quote.occupation()?;
        let release = book.releases.get(case);
        let (storage, judgment, refund) = match release {
            Some(r) => (sum(r.fees.storage.values().copied())?, r.fees.adjudication, r.fees.refund),
            None => (0, 0, 0),
        };
        totals.add(opening, [occupation, delivery, entry.remaining, storage, judgment, refund])?;
        let latest = book.latest_generation(*case)?;
        let retired = s.generation < latest;
        if retired {
            retired_storage = retired_storage.checked_add(u128::from(storage)).ok_or_else(|| bad("Court retired storage overflow"))?;
        }
        if rows.len() >= DISPLAY {
            continue;
        }
        let records = book.service_records(*case)?;
        let ids = records.ids();
        let outcome = if let Some(r) = release {
            let q = &s.quote;
            let c = q.release_costs(n, r.measured_units, entry.stored)?;
            // Native GC2CRT03 currently has no accepted failed-storage
            // posting. Do not classify a missing provider as a failed one.
            if !r.failed.is_empty()
                || sum([c.unused_delivery, c.unused_judgment, c.unused_storage])? != refund
                || c.storage != storage
                || c.judgment != judgment
                || q.providers.len() != r.fees.storage.len()
            {
                return Err(bad("Court settlement does not match the original reservations"));
            }
            let floor = |bytes: u64| (u128::from(storage) * u128::from(bytes) / u128::from(q.storage)) as u64;
            let extra = storage
                .checked_sub(sum(q.providers.iter().map(|p| floor(p.bytes)))?)
                .ok_or_else(|| bad("Court storage rounding overflow"))?;
            let mut providers = Vec::new();
            for (i, ((actor, value), p)) in r.fees.storage.iter().zip(&q.providers).enumerate() {
                if p.recipient != *actor || floor(p.bytes).checked_add(u64::from((i as u64) < extra)) != Some(*value) {
                    return Err(bad("Court storage allocation differs from the original provider order"));
                }
                if i < room {
                    let mut share = json!({"actor":actor,"reservedSompi":value.to_string(),"reservedBytes":p.bytes.to_string()});
                    if *value != 0 {
                        share["reserveId"] = json!(records.storage_id(*actor, *value)?);
                        share["status"] = json!("awaitingProviderEvidence");
                    }
                    providers.push(share);
                }
            }
            let billing = json!({"minimumSompi":q.minimum.to_string(),"storedBytes":entry.stored.to_string(),
                "storageBytes":q.storage.to_string(),"verificationUnits":q.verification.to_string(),
                "unusedDeliverySompi":c.unused_delivery.to_string(),"unusedAdjudicationSompi":c.unused_judgment.to_string(),
                "unusedStorageSompi":c.unused_storage.to_string(),"extraUnits":extra.to_string()});
            room -= providers.len();
            Some(json!({"releaseId":ids.terminal.ok_or_else(|| bad("Court release identity missing"))?, "block":r.accepted.block,"ms":r.accepted.ms.to_string(),
                "refundSompi":refund.to_string(),"adjudicationSompi":judgment.to_string(),
                "adjudicator":r.adjudicator,"measuredUnits":r.measured_units.to_string(),
                "reservedSompi":storage.to_string(),"providerCount":r.fees.storage.len().to_string(),"providers":providers,"billing":billing}))
        } else {
            None
        };
        let status = match entry.status {
            Status::Uploading => "uploading",
            Status::Ready => "ready",
            Status::NoSlashHold => "noSlashHold",
            Status::Refuted => "refuted",
            Status::Dismissed => "dismissed",
            Status::Abandoned => "abandoned",
            Status::Inconclusive => "inconclusive",
        };
        let mut row = json!({
            "claimant":s.claimant,"ordinarySource":entry.ordinary_source,
            "caseDigest":case.digest,"depositId":ids.deposit,"balanceId":records.current_balance_id()?,"source":s.source,"payer":s.payer,"refundTo":s.refund,
            "slot":s.slot,"generation":s.generation.to_string(),"status":status,"economic":s.economic,
            "latestGeneration":latest.to_string(),"retiredGeneration":retired,
            "firstBlock":entry.origin.block,"firstMs":entry.origin.ms.to_string(),"lastBlock":last.accepted.block,"lastMs":last.accepted.ms.to_string(),
            "partCount":n,"totalParts":s.digests.len(),"nextEndMs":entry.next_end.to_string(),"uploadEndMs":entry.upload_end.to_string(),
            "depositSompi":opening.to_string(),"heldSompi":entry.remaining.to_string(),"burnSompi":occupation.to_string(),
            "deliverySompi":delivery.to_string(),"outcome":outcome
        });
        if let Some(by_source) = deposits {
            let history = by_source.get(&s.source).ok_or_else(|| bad("missing selected Court funding history"))?;
            let mut balance = failure_balance(*history)?;
            if let Some(d) = history.at_failure {
                balance["atCut"]["balanceId"] = json!(records.balance_id(d.parts, d.released)?);
            }
            row["failureBalance"] = balance;
        }
        rows.push(row);
    }
    let mut report = totals.report();
    report["retiredReservedSompi"] = json!(retired_storage.to_string());
    Ok(json!({"caseCount":count.to_string(),"openCount":open.to_string(),"cases":rows,"totals":report}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_generations_balance_before_display_and_do_not_certify_a_payout() {
        let mut totals = Totals::default();
        for _ in 0..DISPLAY {
            totals.add(10, [1, 2, 0, 3, 0, 4]).unwrap();
        }
        assert!(totals.add(10, [1, 2, 0, 3, 1, 4]).is_err());
        totals.add(u64::MAX, [1, 2, u64::MAX - 3, 0, 0, 0]).unwrap();
        let report = totals.report();
        assert_eq!(report["depositSompi"], (u128::from(u64::MAX) + 320).to_string());
        assert_eq!(report["heldSompi"], (u64::MAX - 3).to_string());
        assert_eq!(report["reservedSompi"], "96");
        assert_eq!(report["settlement"], "payoutHistoryRequired");
        assert!(report.get("paidSompi").is_none());
    }

    #[test]
    fn a_storage_reservation_cannot_also_be_counted_as_a_refund() {
        assert!(verify_total(21, [1, 2, 0, 3, 5, 10]).is_ok());
        assert!(verify_total(21, [1, 2, 0, 3, 5, 13]).is_err());
        assert!(verify_total(21, [1, 2, 18, 0, 0, 0]).is_ok());
        assert!(verify_total(0, [u64::MAX, 1, 0, 0, 0, 0]).is_err());
    }
}

#[cfg(test)]
mod funding_tests {
    use super::*;
    use kaspa_consensus_core::palw_gc2::court_v3::upload::DepositAtCut;
    #[test]
    fn a_late_first_has_no_pre_failure_balance_even_when_its_eventual_credit_matches() {
        let d = DepositAtCut { opening: 30, burned: 10, due: 5, parts: 1, held: 15, released: false };
        let end = DepositAtCut { due: 15, held: 5, released: true, ..d };
        let mut h = DepositHistory { at_failure: Some(d), at_lock: Some(end), current: end };
        let first = failure_balance(h).unwrap();
        assert_eq!(first["atCut"]["heldSompi"], "15");
        assert_eq!(first["atCut"]["creditsSompi"], "5");
        assert_eq!(first["subsequentCreditsSompi"], "10");
        assert!(first["atCut"].get("paidSompi").is_none());
        h.at_failure = None;
        let later = failure_balance(h).unwrap();
        assert!(later["atCut"].is_null());
        assert_eq!(later["subsequentCreditsSompi"], "15");
        h.at_failure = Some(end);
        let closed = failure_balance(h).unwrap();
        assert_eq!(closed["atCut"]["reservedSompi"], "5");
        assert_eq!(closed["subsequentCreditsSompi"], "0");
        h.current = d;
        assert!(failure_balance(h).is_err());
    }
}
