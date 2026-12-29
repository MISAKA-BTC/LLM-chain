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

async fn observe(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    claim: Hash64,
    page: &Value,
    local: &Value,
    credits: &credits::ExpectedCredits,
) -> Option<Value> {
    let expected = Expected::new(local, view.parent_daa, publication.virtual_generation(), publication.import_epoch())?;
    let q = Query { claim, tip: publication.selected_block(), parent: view.parent };
    let request = GetPalwFenceScheduleRequest { view: INVENTORY_VIEW.into(), key: q.key().ok()? };
    let reply = client.get_palw_fence_schedule(request).await.ok()?;
    let observation = InventoryObservation::decode(&reply, params.genesis.hash, q, view.committed_root).ok()?;
    let ledger = &observation.payments.current;
    if !credits.covers_sources(ledger) || !credits.covers_total(ledger.totals.queued) {
        return None;
    }
    credits.project(&observation.payments.credits, q)?;
    backing(page, local, expected, ledger, observation.records.current)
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
    let Some((mut page, basis)) = filings::with_storage_page(&view.state, claim, resume, |book| {
        if book.releases.is_empty() {
            return Ok(None);
        }
        Ok(Some((filings::project(book, None)?, credits::ExpectedCredits::new(book, view)?)))
    })?
    else {
        return Ok(None);
    };
    let funding = if let Some((local, credits)) = basis {
        let proof = observe(client, params, publication, view, claim, &page, &local, &credits).await;
        if &live_publication(client, params, publication.selected_block()).await? != publication {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "Court publication changed during storage funding replay"));
        }
        proof.unwrap_or_else(|| json!({"status":"awaitingSelectedHistory"}))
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
