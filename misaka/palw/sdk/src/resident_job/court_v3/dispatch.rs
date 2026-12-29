//! One operator history read for one selected Claim. The existing
//! publication brackets the carriage, including the GC2 protection
//! sample. A missing or changing sample leaves the obligations intact.
use super::*;
use crate::resident_job::{Params, PositionPublication, RpcApi, field, live_publication};
use kaspa_consensus_core::{
    api::CourtInventoryV3, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest,
    court_payments::{
        CREDITS_VIEW, CUT_VIEW, CreditObservation, CutObservation, INVENTORY_VIEW, InventoryObservation, LOCK_VIEW, LedgerObservation,
        LockObservation, Observation, Query, SOURCE_VIEW, VIEW,
    },
    error::RpcError,
};

pub(super) mod batch;
mod credits;
mod cut;
mod reporter;
mod material;
mod storage;
pub use storage::court_storage_with_funding_v3;

#[derive(Clone, Copy)]
struct Expected {
    sources: u64,
    credits: u128,
    daa: u64,
    generation: u64,
    epoch: u64,
}

impl Expected {
    fn new(filings: &Value, daa: u64, generation: Option<u64>, epoch: Option<u64>) -> Option<Self> {
        let sources: u64 = field(&filings["caseCount"]).ok()?;
        let totals = &filings["totals"];
        if sources == 0 || totals["settlement"] != "payoutHistoryRequired" {
            return None;
        }
        let sum = |keys: [&str; 3]| keys.into_iter().try_fold(0u128, |n, k| n.checked_add(field::<u128>(&totals[k]).ok()?));
        let credits = sum(["deliverySompi", "adjudicationSompi", "refundSompi"])?;
        let excluded = sum(["heldSompi", "reservedSompi", "burnSompi"])?;
        if credits.checked_add(excluded)? != field::<u128>(&totals["depositSompi"]).ok()? {
            return None;
        }
        Some(Self { sources, credits, daa, generation: generation?, epoch: epoch? })
    }

    fn matches(&self, sources: u64, paid: u128, queued: u128, daa: u64, generation: u64, epoch: u64) -> bool {
        (sources, daa, generation, epoch) == (self.sources, self.daa, self.generation, self.epoch)
            && paid.checked_add(queued) == Some(self.credits)
    }
}

// Read each fee from the verified local book. A matching count and grand
// total cannot detect a different deposit or a displaced retired generation.
fn visible_payments(filings: &Value, ledger: &LedgerObservation) -> Option<Value> {
    let cases = filings["cases"].as_array()?;
    if cases.len() != ledger.visible.len() || cases.len() as u64 != ledger.totals.sources.min(DISPLAY as u64) {
        return None;
    }
    let mut rows = Vec::with_capacity(cases.len());
    let mut seen = std::collections::BTreeSet::new();
    for (case, cash) in cases.iter().zip(&ledger.visible) {
        let delivery = field::<u64>(&case["deliverySompi"]).ok()?;
        let burn = field::<u64>(&case["burnSompi"]).ok()?;
        let held = field::<u64>(&case["heldSompi"]).ok()?;
        let (due, retained) = match case.get("outcome")? {
            Value::Null if held > 0 => (delivery, held),
            end if !end.is_null() && held == 0 => (
                delivery.checked_add(field::<u64>(&end["adjudicationSompi"]).ok()?)?
                    .checked_add(field::<u64>(&end["refundSompi"]).ok()?)?,
                field::<u64>(&end["reservedSompi"]).ok()?,
            ),
            _ => return None,
        };
        if delivery == 0 || burn == 0 || !seen.insert(cash.source)
            || field::<Hash64>(&case["source"]).ok()? != cash.source
            || cash.paid.checked_add(cash.queued)? != due
            || due.checked_add(burn)?.checked_add(retained)? != field::<u64>(&case["depositSompi"]).ok()?
        {
            return None;
        }
        let balance = field::<Hash64>(&case["balanceId"]).ok()?;
        if balance == Hash64::default() {
            return None;
        }
        rows.push(
            json!({"source":cash.source,"balanceId":balance,"paidSompi":cash.paid.to_string(),"queuedSompi":cash.queued.to_string()}),
        );
    }
    Some(Value::Array(rows))
}

async fn read(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    query: Query,
    root: Hash64,
    joint: Option<InventoryObservation>,
    expected: Expected,
    inventory: CourtInventoryV3,
    credits: &credits::ExpectedCredits,
    at_miss: Option<&cut::ExpectedCut>,
    at_lock: Option<&cut::ExpectedCut>,
    filings: &Value,
) -> Option<Value> {
    if !publication.matches_params(params) || publication.selected_block() != query.tip {
        return None;
    }
    let request = |view: &str| Some(GetPalwFenceScheduleRequest { view: view.into(), key: query.key().ok()? });
    let genesis = params.genesis.hash;
    // Never combine history from two reads. Only an explicitly unknown
    // view may fall back to one older observation, with the cut absent.
    let mut earlier = None;
    let mut detailed = None;
    let mut locked = None;
    let mut payments = None;
    let mut verified_inventory = None;
    let observed = if let Some(v) = joint {
        verified_inventory = Some(reconcile_inventory(inventory, v.records)?);
        Some(v.payments)
    } else {
        match client.get_palw_fence_schedule(request(INVENTORY_VIEW)?).await {
            Ok(reply) => {
                let v = InventoryObservation::decode(&reply, genesis, query, root).ok()?;
                verified_inventory = Some(reconcile_inventory(inventory, v.records)?);
                Some(v.payments)
            }
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{INVENTORY_VIEW}' (")) => {
                match client.get_palw_fence_schedule(request(CREDITS_VIEW)?).await {
                    Ok(reply) => Some(CreditObservation::decode(&reply, genesis, query, root).ok()?),
                    Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{CREDITS_VIEW}' (")) => None,
                    Err(_) => return None,
                }
            }
            Err(_) => return None,
        }
    };
    if let Some(v) = observed {
        payments = Some(credits.project(&v.credits, query)?);
        earlier = match (at_miss, v.missed.as_ref()) {
            (Some(expected), Some(actual)) => Some(expected.reconcile(actual)?),
            (None, None) => None,
            _ => return None,
        };
        locked = match (at_lock, v.locked.as_ref()) {
            (Some(expected), Some(actual)) => Some(expected.reconcile(actual)?),
            (None, None) => None,
            _ => return None,
        };
        detailed = Some(v.current);
    }
    if let Some(lock) = at_lock.filter(|_| detailed.is_none()) {
        match client.get_palw_fence_schedule(request(LOCK_VIEW)?).await {
            Ok(reply) => {
                let v = LockObservation::decode(&reply, genesis, query, root).ok()?;
                locked = Some(lock.reconcile(&v.lock)?);
                earlier = match (at_miss, v.missed.as_ref()) {
                    (Some(expected), Some(actual)) => Some(expected.reconcile(actual)?),
                    (None, None) => None,
                    _ => return None,
                };
                detailed = Some(v.current);
            }
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{LOCK_VIEW}' (")) => {}
            Err(_) => return None,
        }
    }
    if let Some(cut) = at_miss.filter(|_| detailed.is_none()) {
        match client.get_palw_fence_schedule(request(CUT_VIEW)?).await {
            Ok(reply) => {
                let both = CutObservation::decode(&reply, genesis, query, root).ok()?;
                earlier = Some(cut.reconcile(&both.earlier)?);
                detailed = Some(both.current);
            }
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{CUT_VIEW}' (")) => {}
            Err(_) => return None,
        }
    }
    if detailed.is_none() {
        match client.get_palw_fence_schedule(request(SOURCE_VIEW)?).await {
            Ok(reply) => detailed = Some(LedgerObservation::decode(&reply, genesis, query, root).ok()?),
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{SOURCE_VIEW}' (")) => {}
            Err(_) => return None,
        }
    }
    let (o, visible) = if let Some(ledger) = detailed {
        if !credits.covers_sources(&ledger) {
            return None;
        }
        (ledger.totals, Some(visible_payments(filings, &ledger)?))
    } else {
        let reply = client.get_palw_fence_schedule(request(VIEW)?).await.ok()?;
        (Observation::decode(&reply, genesis, query, root).ok()?, None)
    };
    if !credits.covers_total(o.queued)
        || !expected.matches(o.sources, o.paid, o.queued, o.parent_daa, o.generation, o.import_epoch)
        || &live_publication(client, params, query.tip).await.ok()? != publication
    {
        return None;
    }
    let mut history = json!({
        "genesis":genesis,"tip":query.tip,"claim":query.claim,"parent":query.parent,"committedRoot":root,
        "parentDaa":o.parent_daa.to_string(),"sourceCount":o.sources.to_string(),
        "paidSompi":o.paid.to_string(),"queuedSompi":o.queued.to_string(),
        "virtualGeneration":o.generation.to_string(),"importEpoch":o.import_epoch.to_string()
    });
    if let Some(ids) = verified_inventory {
        history["inventory"] = ids;
    }
    if let Some(rows) = visible {
        history["visibleSources"] = rows;
    }
    if let Some(cut) = earlier {
        history["atMiss"] = cut;
    }
    if let Some(lock) = locked {
        history["atLock"] = lock;
    }
    if let Some(payments) = payments {
        history["serviceCredits"] = payments;
    }
    Some(history)
}

// Only a successful comparison with the independently decoded state
// carriage may advertise coverage of the non-displayed source suffix.
fn reconcile_inventory(expected: CourtInventoryV3, actual: CourtInventoryV3) -> Option<Value> {
    (actual == expected).then(|| json!({"current":actual.current,"missed":actual.missed,"locked":actual.locked}))
}

/// Attach a history observation only to fresh, verified bookkeeping.
/// The caller retains the same read-session and pinned-header checks as
/// for the rest of the inspection. Never carry a prior observation forward.
pub async fn selected_court_with_payments_v3(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    job: Moe2AwardReference,
    original: Hash64,
    work: Option<Hash64>,
) -> io::Result<Option<Value>> {
    let (mut cut, mut lock, mut credits, mut inventory) = (None, None, None, None);
    let mut expected_batch=None;
    let Some(mut report) = inspect_court_v3(&view.state, job.claim, job.reservation, original, work, |book, missed, locked, batch| {
        expected_batch=batch;
        if !book.entries.is_empty() {
            let current = book.service_inventory_id(None)?;
            inventory = Some(CourtInventoryV3 {
                current,
                missed: missed.map(|m| book.service_inventory_id(Some((m.block, m.ms)))).transpose()?,
                locked: locked.map(|_| current),
            });
        }
        credits = Some(credits::ExpectedCredits::new(book, view)?);
        cut = missed.map(|at| cut::ExpectedCut::new(book, at, false)).transpose()?;
        lock = locked.map(|at| cut::ExpectedCut::new(book, at, true)).transpose()?;
        Ok(())
    })?
    else {
        return Ok(None);
    };
    let q = Query { tip: publication.selected_block(), parent: view.parent, claim: job.claim };
    let (mut reporter_history, mut joint) = (None, None);
    let basis=if report["recoveries"].is_null(){None}else{view.state.gc2_court_reporter_basis_v3(job.claim)?};
    let mut batch_history=None;
    let mut paired=None;
    if let Some(batch)=expected_batch {
        match batch.fetch(client,params,publication,view,q).await {
            Some(batch::Read::Legacy)=>{}
            Some(batch::Read::Verified(field,body,service,reporter)) if reporter.is_some()==basis.is_some()=>{
                batch_history=Some((field,body));
                if let Some(mut r)=reporter {
                    r.service=Some(service);
                    paired=Some(r);
                }else{
                    joint=Some(service);
                }
            }
            _=>return Ok(Some(report)),
        }
    }
    if let Some(basis) = basis {
        match reporter::fetch(client, params, publication, view, q, basis, &report["recoveries"]["totals"], inventory.is_some(),paired).await
        {
            Some(reporter::Read::Legacy) => {}
            Some(reporter::Read::Verified(body, service)) => {
                reporter_history = Some(body);
                joint = service;
            }
            None => return Ok(Some(report)),
        }
    }
    let mut verified = inventory.is_none();
    if let Some(filings) = report.pointer_mut("/publication/filings")
        && let Some(inventory) = inventory
        && let Some(credits) = credits.as_ref()
        && let Some(expected) = Expected::new(filings, view.parent_daa, publication.virtual_generation(), publication.import_epoch())
    {
        if let Some(mut history) = read(
            client,
            params,
            publication,
            q,
            view.committed_root,
            joint,
            expected,
            inventory,
            credits,
            cut.as_ref(),
            lock.as_ref(),
            filings,
        )
        .await
        {
            if let Some((field,batch))=batch_history {
                history[field]=batch;
                let summary=batch::court_failure_display_v3(&history).ok_or_else(||bad("invalid first Court failure receipt display"))?;
                history[field]["summary"]=json!(summary);
            }
            verified = true;
            filings["totals"]["settlement"] = json!("selectedHistory");
            filings["totals"]["history"] = history;
        }
    }
    if !report["materialBasis"].is_null() || !report["ordinaryBasis"].is_null() {
        let observed = material::fetch(client, params, publication, view, q, &report).await;
        // Even a failed or unsupported extra read may have crossed a
        // publication change after checking the other payment histories.
        if &live_publication(client, params, q.tip).await? != publication {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Court publication changed during transaction fee replay"));
        }
        if let Some((ordinary, material)) = observed {
            if let Some(history) = ordinary {
                report["ordinaryHistory"] = history;
            }
            if let Some(history) = material {
                report["materialHistory"] = history;
            }
        }
    }
    if verified && let Some(history) = reporter_history {
        report["recoveries"]["reporterHistory"] = history;
    }
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_credit_totals_cannot_replace_an_unseen_deposit_or_its_missed_prefix() {
        let h = Hash64::from_u64_word;
        let ids = CourtInventoryV3 { current: h(2), missed: Some(h(1)), locked: Some(h(2)) };
        assert_eq!(reconcile_inventory(ids, ids).unwrap()["missed"], json!(h(1)));
        for other in [
            CourtInventoryV3 { missed: None, ..ids },
            CourtInventoryV3 { missed: ids.locked, ..ids },
            CourtInventoryV3 { current: h(3), locked: Some(h(3)), ..ids },
        ] {
            assert!(reconcile_inventory(ids, other).is_none());
        }
    }

    #[test]
    fn only_the_exact_parent_queue_and_paid_partition_can_complete_the_service_read() {
        let mut f = json!({"caseCount":"33","totals":{"settlement":"payoutHistoryRequired",
            "deliverySompi":"18446744073709551615","adjudicationSompi":"4","refundSompi":"3","burnSompi":"5",
            "reservedSompi":"8","heldSompi":"1","depositSompi":"18446744073709551636"}});
        let amount = u128::from(u64::MAX);
        let t = Expected::new(&f, 17, Some(3), Some(4)).unwrap();
        assert!(t.matches(33, amount, 7, 17, 3, 4));
        assert!(t.matches(33, 0, amount + 7, 17, 3, 4));
        assert!(!t.matches(33, amount, 15, 17, 3, 4));
        assert!(!t.matches(32, amount, 7, 17, 3, 4));
        assert!(!t.matches(33, amount, 7, 18, 3, 4));
        assert!(!t.matches(33, amount, 7, 17, 2, 4));
        assert!(!t.matches(33, amount, 7, 17, 3, 5));
        assert!(!t.matches(33, u128::MAX, amount + 8, 17, 3, 4));
        assert!(Expected::new(&f, 17, None, Some(4)).is_none());
        assert!(Expected::new(&f, 17, Some(3), None).is_none());
        f["caseCount"] = json!("0");
        assert!(Expected::new(&f, 17, Some(3), Some(4)).is_none());
        f["caseCount"] = json!("33");
        f["totals"]["settlement"] = json!("selectedHistory");
        assert!(Expected::new(&f, 17, Some(3), Some(4)).is_none());
    }

    #[test]
    fn selected_source_breakdown_cannot_swap_equal_deposits_or_include_reserved_storage() {
        use kaspa_consensus_core::api::CourtSourcePaymentV3;
        let h = Hash64::from_u64_word;
        let filings = json!({"cases":[
            {"source":h(1),"balanceId":h(51),"burnSompi":"1","depositSompi":"11","heldSompi":"3","deliverySompi":"7","outcome":null},
            {"source":h(2),"balanceId":h(52),"burnSompi":"1","depositSompi":"11","heldSompi":"0","deliverySompi":"2","outcome":{"adjudicationSompi":"1","refundSompi":"4","reservedSompi":"3"}}
        ]});
        let mut ledger = LedgerObservation {
            totals: Observation { sources: 2, paid: 7, queued: 7, generation: 1, import_epoch: 2, parent_daa: 3 },
            visible: vec![
                CourtSourcePaymentV3 { source: h(1), paid: 0, queued: 7 },
                CourtSourcePaymentV3 { source: h(2), paid: 7, queued: 0 },
            ],
        };
        let shown = visible_payments(&filings, &ledger).unwrap();
        assert_eq!(shown[1]["paidSompi"], "7");
        assert_eq!(shown[1]["balanceId"], json!(h(52)));
        let mut shifted = filings.clone();
        shifted["cases"][0]["heldSompi"] = json!("2");
        shifted["cases"][1]["outcome"]["reservedSompi"] = json!("4");
        assert!(visible_payments(&shifted, &ledger).is_none());
        let mut incomplete = filings.clone();
        incomplete["cases"][1]["balanceId"] = Value::Null;
        assert!(visible_payments(&incomplete, &ledger).is_none());
        ledger.visible.swap(0, 1);
        assert!(visible_payments(&filings, &ledger).is_none());
        ledger.visible.swap(0, 1);
        ledger.visible[1].paid += 3;
        assert!(visible_payments(&filings, &ledger).is_none());
        ledger.visible.pop();
        assert!(visible_payments(&filings, &ledger).is_none());
    }
}
