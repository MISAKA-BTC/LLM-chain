//! A storage reservation is the residual of a specific dedicated source.
//! Use the node's original-input and coinbase audit for the payment side.
//! A matched residual is not an attestation that the provider performed.
use super::*;

fn backing(page: &Value, local: &Value, expected: Expected, ledger: &LedgerObservation, inventory: Hash64) -> Option<Value> {
    let t = &ledger.totals;
    if field::<Hash64>(&page["inventory"]).ok()? != inventory
        || !expected.matches(t.sources, t.paid, t.queued, t.parent_daa, t.generation, t.import_epoch)
    {
        return None;
    }
    // The source order is open-first, while the provider page follows
    // selected Firsts. Keep the source IDs, never zip these two lists.
    let mut sources = visible_payments(local, ledger)?;
    for (source, case) in sources.as_array_mut()?.iter_mut().zip(local["cases"].as_array()?) {
        source["heldSompi"] = case["heldSompi"].clone();
        source["retiredGeneration"] = case["retiredGeneration"].clone();
        source["reservedSompi"] = if case["outcome"].is_null() { json!("0") } else { case["outcome"]["reservedSompi"].clone() };
    }
    let amount = |k: &str| field::<u128>(&local["totals"][k]).ok();
    let opening = amount("depositSompi")?;
    let burned = amount("burnSompi")?;
    let active = amount("heldSompi")?;
    let storage = opening.checked_sub(burned)?.checked_sub(t.paid)?.checked_sub(t.queued)?.checked_sub(active)?;
    let retired = amount("retiredReservedSompi")?;
    if storage != amount("reservedSompi")?
        || storage != field::<u128>(&page["reservedSompi"]).ok()?
        || retired > storage
        || retired != field::<u128>(&page["retiredReservedSompi"]).ok()?
    {
        return None;
    }
    Some(json!({
        "status":"selectedHistory", "scope":"allDedicatedDeposits",
        "providerSpendingAuthorized":false, "sourceCount":t.sources.to_string(),
        "depositSompi":opening.to_string(), "burnSompi":burned.to_string(),
        "paidSompi":t.paid.to_string(), "queuedSompi":t.queued.to_string(),
        "heldSompi":active.to_string(), "reservedSompi":storage.to_string(),
        "retiredReservedSompi":retired.to_string(), "visibleSources":sources
    }))
}

// The provider page includes retired sources outside the RPC credit
// prefix. A checked common drain or the exact selected parent's
// undrainable credit can supplement it.
// Never allocate the claim-wide paid total to a particular payer.
fn refunds(page: &Value, payments: &Value) -> Option<Value> {
    let credits = payments["rows"].as_array()?;
    let count = field::<u64>(&payments["count"]).ok()?;
    if credits.len() as u64 != count.min(DISPLAY as u64) {
        return None;
    }
    let shared: &[Value] = match payments.get("sharedRefunds") {
        Some(rows) => rows.as_array()?,
        None => &[],
    };
    let parent: &[Value] = match payments.get("parentQueueRefunds") {
        Some(rows) => rows.as_array()?,
        None => &[],
    };
    if shared.len() > DISPLAY
        || parent.len() > DISPLAY
        || count.checked_sub(credits.len() as u64)? < (shared.len() + parent.len()) as u64
        || parent.iter().any(|r| r["parentQueue"] != true || !r.get("drain").is_some_and(Value::is_null))
    {
        return None;
    }
    let mut result = Vec::new();
    for source in page["pageSources"].as_array()? {
        let amount = field::<u64>(&source["refundSompi"]).ok()?;
        let mut matches =
            credits.iter().chain(shared).chain(parent).filter(|row| row["purpose"] == "refund" && row["source"] == source["source"]);
        let row = matches.next();
        if matches.next().is_some() {
            return None;
        }
        let status = match (amount, row) {
            (0, None) if source["refundCreditId"].is_null() => "notDue",
            (0, _) => return None,
            (_, _) if source["refundCreditId"].is_null() => return None,
            (_, None) if count > credits.len() as u64 => "outsideCreditPrefix",
            (_, None) => return None,
            (_, Some(r)) => {
                if r["creditId"] != source["refundCreditId"]
                    || r["depositId"] != source["depositId"]
                    || r["recipient"] != source["refundTo"]
                    || r["amountSompi"] != source["refundSompi"]
                    || r["block"] != source["releaseBlock"]
                {
                    return None;
                }
                if r.get("drain")?.is_null() { "queued" } else { "paid" }
            }
        };
        let mut refund = json!({"source":source["source"], "creditId":source["refundCreditId"], "status":status});
        if let Some(r) = row
            && let Some(anchor) = r.get("sharedWithCreditId")
        {
            let original = credits.iter().find(|credit| &credit["creditId"] == anchor)?;
            if ["recipient", "block", "drain"].iter().any(|&k| original[k] != r[k]) {
                return None;
            }
            refund["sharedWithCreditId"] = anchor.clone();
        }
        if row.is_some_and(|r| r["parentQueue"] == true) {
            refund["parentQueue"] = json!(true);
        }
        result.push(refund);
    }
    Some(Value::Array(result))
}

// A retry must use the current page's starting cursor. nextAfter would
// advance to another set of providers and skip the missing observation.
fn pending(reason: &str, resume: Option<(Hash64, Hash64)>) -> Value {
    let cursor = resume.map(|(inventory, after)| json!({"inventory":inventory, "after":after}));
    json!({"status":"awaitingSelectedHistory", "reason":reason, "providerSpendingAuthorized":false,
        "retryCursor":cursor, "restartOnInventoryChange":true})
}

async fn observe(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    claim: Hash64,
    page: &Value,
    local: &Value,
    credits: &credits::ExpectedCredits,
) -> Result<Value, &'static str> {
    let expected = Expected::new(local, view.parent_daa, publication.virtual_generation(), publication.import_epoch())
        .ok_or("missingFundingBasis")?;
    let q = Query { claim, tip: publication.selected_block(), parent: view.parent };
    let request = GetPalwFenceScheduleRequest { view: INVENTORY_VIEW.into(), key: q.key().map_err(|_| "invalidSelection")? };
    let reply = client.get_palw_fence_schedule(request).await.map_err(|error| match error {
        RpcError::General(reason) if reason.starts_with(&format!("unknown view '{INVENTORY_VIEW}' (")) => "inventoryViewUnsupported",
        _ => "historyReadUnavailable",
    })?;
    if !reply.available || !reply.found {
        return Err("historyUnavailable");
    }
    let observation =
        InventoryObservation::decode(&reply, params.genesis.hash, q, view.committed_root).map_err(|_| "historyNotVerified")?;
    let ledger = &observation.payments.current;
    if !credits.covers_sources(ledger) || !credits.covers_total(ledger.totals.queued) {
        return Err("unmatchedSourceCredits");
    }
    let payments = credits.project_ledger(&observation.payments, q).ok_or("unmatchedServiceCredits")?;
    let mut proof = backing(page, local, expected, ledger, observation.records.current).ok_or("unmatchedInventoryOrBalances")?;
    proof["pageRefunds"] = refunds(page, &payments).ok_or("unmatchedRefunds")?;
    proof["serviceCredits"] = payments;
    Ok(proof)
}

/// The same storage page and cursor work with an older node. Missing,
/// stale or inconsistent payment evidence keeps all shares on hold.
/// Reopening the same inventory retries the observation without signing,
/// paying, failing a provider or changing any remaining obligation.
pub async fn court_storage_with_funding_v3(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    claim: Hash64,
    resume: Option<(Hash64, Hash64)>,
) -> io::Result<Option<Value>> {
    if !publication.matches_params(params) {
        return Err(bad("Court storage network changed"));
    }
    let Some((mut page, basis)) = filings::with_storage_page(&view.state, claim, resume, |book, targets| {
        // A First (and every subsequent accepted part) already earns a
        // delivery even if no provider allocation has closed yet. Only a
        // Publish without any First lacks a dedicated payment history.
        if book.entries.is_empty() {
            return Ok(None);
        }
        Ok(Some((filings::project(book, None)?, credits::ExpectedCredits::for_page(book, view, targets)?)))
    })?
    else {
        return Ok(None);
    };
    let funding = if let Some((local, credits)) = basis {
        let proof = observe(client, params, publication, view, claim, &page, &local, &credits).await;
        if &live_publication(client, params, publication.selected_block()).await? != publication {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Court publication changed during storage funding replay"));
        }
        proof.unwrap_or_else(|reason| pending(reason, resume))
    } else {
        json!({"status":"noReleasedShares"})
    };
    page["funding"] = funding;
    Ok(Some(page))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::CourtSourcePaymentV3;

    #[test]
    fn first_delivery_is_visible_before_any_provider_share_is_released() {
        let h = Hash64::from_u64_word;
        let page = json!({"inventory":h(99), "reservedSompi":"0", "retiredReservedSompi":"0", "pageSources":[]});
        let local = json!({
            "caseCount":"1",
            "totals":{"depositSompi":"30","burnSompi":"10","heldSompi":"15","reservedSompi":"0","retiredReservedSompi":"0",
                "adjudicationSompi":"0","deliverySompi":"5","refundSompi":"0","settlement":"payoutHistoryRequired"},
            "cases":[{"balanceId":h(51),"retiredGeneration":false,"source":h(1),"depositSompi":"30","burnSompi":"10",
                "heldSompi":"15","deliverySompi":"5","outcome":null}]
        });
        let expected = Expected::new(&local, 7, Some(3), Some(4)).unwrap();
        for (paid, queued) in [(0u64, 5u64), (5, 0)] {
            let ledger = LedgerObservation {
                totals: Observation {
                    sources: 1,
                    paid: paid.into(),
                    queued: queued.into(),
                    generation: 3,
                    import_epoch: 4,
                    parent_daa: 7,
                },
                visible: vec![CourtSourcePaymentV3 { source: h(1), paid, queued }],
            };
            let funding = backing(&page, &local, expected, &ledger, h(99)).unwrap();
            assert_eq!(funding["paidSompi"], paid.to_string());
            assert_eq!(funding["queuedSompi"], queued.to_string());
            assert_eq!(funding["heldSompi"], "15");
            assert_eq!(funding["reservedSompi"], "0");
        }
    }

    #[test]
    fn page_refunds_follow_their_credit_ids_even_when_a_provider_is_the_payer() {
        let h = Hash64::from_u64_word;
        let source = json!({"source":h(1), "depositId":h(2), "refundCreditId":h(3), "refundTo":h(4),
            "releaseBlock":h(5), "refundSompi":"10"});
        let zero = json!({"source":h(6),"refundSompi":"0","refundCreditId":null});
        let page = json!({"pageSources":[zero,source]});
        let delivery = json!({"source":h(1), "depositId":h(2), "creditId":h(7), "purpose":"delivery",
            "recipient":h(4), "amountSompi":"10", "block":h(8), "drain":{"block":h(9)}});
        let refund = json!({"source":h(1), "depositId":h(2), "creditId":h(3), "purpose":"refund",
            "recipient":h(4), "amountSompi":"10", "block":h(5), "drain":null});
        let mut payments = json!({"rows":[delivery, refund], "count":"2"});
        let rows = refunds(&page, &payments).unwrap();
        assert_eq!(rows[0]["status"], "notDue");
        assert_eq!(rows[1]["status"], "queued");
        payments["rows"][1]["drain"] = json!({"block":h(10)});
        assert_eq!(refunds(&page, &payments).unwrap()[1]["status"], "paid");
        payments["rows"][1]["creditId"] = json!(h(7));
        assert!(refunds(&page, &payments).is_none());
        let mut hidden = vec![delivery; DISPLAY];
        for (i, credit) in hidden.iter_mut().enumerate() {
            credit["creditId"] = json!(h(100 + i as u64));
        }
        let mut partial = json!({"rows":hidden, "count":(DISPLAY + 1).to_string()});
        assert_eq!(refunds(&page, &partial).unwrap()[1]["status"], "outsideCreditPrefix");
        let mut linked = refund.clone();
        partial["rows"][DISPLAY - 1]["creditId"] = json!(h(7));
        partial["rows"][DISPLAY - 1]["block"] = linked["block"].clone();
        partial["rows"][DISPLAY - 1]["drain"] = Value::Null;
        linked["sharedWithCreditId"] = json!(h(7));
        partial["sharedRefunds"] = json!([linked]);
        let visible = refunds(&page, &partial).unwrap();
        assert_eq!(visible[1]["status"], "queued");
        assert_eq!(visible[1]["sharedWithCreditId"], json!(h(7)));
        partial["sharedRefunds"][0]["drain"] = json!({"block":h(10)});
        assert!(refunds(&page, &partial).is_none());
        partial["rows"][DISPLAY - 1]["drain"] = json!({"block":h(10)});
        assert_eq!(refunds(&page, &partial).unwrap()[1]["status"], "paid");
        partial["sharedRefunds"][0]["depositId"] = json!(h(99));
        assert!(refunds(&page, &partial).is_none());
        partial["sharedRefunds"] = json!([]);
        partial["parentQueueRefunds"] = json!([refund]);
        partial["parentQueueRefunds"][0]["parentQueue"] = json!(true);
        let pending = refunds(&page, &partial).unwrap();
        assert_eq!(pending[1]["status"], "queued");
        assert_eq!(pending[1]["parentQueue"], true);
        partial["parentQueueRefunds"][0]["drain"] = json!({"block":h(10)});
        assert!(refunds(&page, &partial).is_none());
        partial["parentQueueRefunds"] = json!([]);
        partial["count"] = json!(DISPLAY.to_string());
        assert!(refunds(&page, &partial).is_none());
    }

    #[test]
    fn missing_history_retries_the_same_storage_page_without_carrying_old_payments() {
        let h = Hash64::from_u64_word;
        let first = pending("inventoryViewUnsupported", None);
        assert!(first["retryCursor"].is_null());
        let retry = pending("historyUnavailable", Some((h(1), h(2))));
        assert_eq!(retry["status"], "awaitingSelectedHistory");
        assert_eq!(retry["reason"], "historyUnavailable");
        assert_eq!(retry["retryCursor"], json!({"inventory":h(1), "after":h(2)}));
        assert!(retry.get("pageRefunds").is_none());
        assert!(retry.get("paidSompi").is_none());
        assert_eq!(retry["providerSpendingAuthorized"], false);
    }

    #[test]
    fn storage_funding_excludes_live_holds_and_preserves_the_selected_payment_partition() {
        let h = Hash64::from_u64_word;
        let mut page = json!({"inventory":h(99),"reservedSompi":"5","retiredReservedSompi":"5"});
        let local = json!({
            "caseCount":"2",
            "totals":{"depositSompi":"60","burnSompi":"20","heldSompi":"15","reservedSompi":"5","retiredReservedSompi":"5",
                "adjudicationSompi":"0","deliverySompi":"10","refundSompi":"10","settlement":"payoutHistoryRequired"},
            "cases":[
                {"balanceId":h(51),"retiredGeneration":false,"source":h(1),"depositSompi":"30","burnSompi":"10","heldSompi":"15",
                    "deliverySompi":"5","outcome":null},
                {"balanceId":h(52),"retiredGeneration":true,"source":h(2),"depositSompi":"30","burnSompi":"10","heldSompi":"0",
                    "deliverySompi":"5","outcome":{"adjudicationSompi":"0","refundSompi":"10","reservedSompi":"5"}}
            ]
        });
        let expected = Expected::new(&local, 7, Some(3), Some(4)).unwrap();
        let mut ledger = LedgerObservation {
            totals: Observation { sources: 2, paid: 5, queued: 15, generation: 3, import_epoch: 4, parent_daa: 7 },
            visible: vec![
                CourtSourcePaymentV3 { source: h(1), paid: 0, queued: 5 },
                CourtSourcePaymentV3 { source: h(2), paid: 5, queued: 10 },
            ],
        };
        let read = |page: &Value, ledger: &LedgerObservation| backing(page, &local, expected, ledger, h(99));
        let result = read(&page, &ledger).unwrap();
        assert_eq!(result["reservedSompi"], "5");
        assert_eq!(result["visibleSources"][0]["reservedSompi"], "0");
        assert_eq!(result["visibleSources"][1]["reservedSompi"], "5");
        assert_eq!(result["providerSpendingAuthorized"], false);
        assert!(backing(&page, &local, expected, &ledger, h(98)).is_none());
        page["retiredReservedSompi"] = json!("0");
        assert!(read(&page, &ledger).is_none());
        page["retiredReservedSompi"] = json!("5");
        page["reservedSompi"] = json!("20");
        assert!(read(&page, &ledger).is_none());
        page["reservedSompi"] = json!("5");
        ledger.visible.swap(0, 1);
        assert!(read(&page, &ledger).is_none());
        ledger.visible.swap(0, 1);
        ledger.totals.generation += 1;
        assert!(read(&page, &ledger).is_none());
        ledger.totals.generation -= 1;
        ledger.totals.queued -= 10;
        assert!(read(&page, &ledger).is_none());
        ledger.totals.paid += 10;
        ledger.visible[1].queued = 0;
        ledger.visible[1].paid += 10;
        assert_eq!(read(&page, &ledger).unwrap()["reservedSompi"], "5");
    }
}
