//! Read from the same checked journal as the publication. A returned
//! credit is a liability, never by itself evidence of a mined payment.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::upload::{Book, Status};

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

// Prefer unresolved cases even if earlier retired slots fill the first page.
// Case and provider prefixes have separate bounds. Every displayed case
// shows the exact total including any omitted provider allocations.
pub(super) fn project(book: &Book) -> io::Result<Value> {
    let closed = book.releases.len();
    let count = book.entries.len();
    let open = count.checked_sub(closed).ok_or_else(|| bad("orphaned Court release"))?;
    let mut rows = Vec::new();
    let mut room = DISPLAY;
    let mut totals = Totals::default();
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
        if rows.len() >= DISPLAY {
            continue;
        }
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
                    providers.push(json!({"actor":actor,"reservedSompi":value.to_string(),"reservedBytes":p.bytes.to_string()}));
                }
            }
            let billing = json!({"minimumSompi":q.minimum.to_string(),"storedBytes":entry.stored.to_string(),
                "storageBytes":q.storage.to_string(),"verificationUnits":q.verification.to_string(),
                "unusedDeliverySompi":c.unused_delivery.to_string(),"unusedAdjudicationSompi":c.unused_judgment.to_string(),
                "unusedStorageSompi":c.unused_storage.to_string(),"extraUnits":extra.to_string()});
            room -= providers.len();
            Some(json!({"block":r.accepted.block,"ms":r.accepted.ms.to_string(),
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
        rows.push(json!({
            "claimant":s.claimant,"ordinarySource":entry.ordinary_source,
            "caseDigest":case.digest,"source":s.source,"payer":s.payer,"refundTo":s.refund,
            "slot":s.slot,"generation":s.generation.to_string(),"status":status,"economic":s.economic,
            "firstBlock":entry.origin.block,"firstMs":entry.origin.ms.to_string(),"lastBlock":last.accepted.block,"lastMs":last.accepted.ms.to_string(),
            "partCount":n,"totalParts":s.digests.len(),"nextEndMs":entry.next_end.to_string(),"uploadEndMs":entry.upload_end.to_string(),
            "depositSompi":opening.to_string(),"heldSompi":entry.remaining.to_string(),"burnSompi":occupation.to_string(),
            "deliverySompi":delivery.to_string(),"outcome":outcome
        }));
    }
    Ok(json!({"caseCount":count.to_string(),"openCount":open.to_string(),"cases":rows,"totals":totals.report()}))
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
