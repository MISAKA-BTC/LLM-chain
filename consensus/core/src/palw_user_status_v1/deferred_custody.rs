//! Read-only amounts from v5 custody records. A later selected block is not a
//! payment receipt. The checked caller propagates malformed state as an error.
use crate::palw_state_v2::moe3_award::{
    DeferredCustodyAmounts, DeferredCustodyDebitView, DeferredCustodyPoint, DeferredCustodyView, WorkerForfeitureView,
};
use crate::tx::TransactionOutpoint;
use serde_json::{Value, json};

fn point(value: DeferredCustodyPoint) -> Value {
    json!({"block": value.block, "daa": value.daa.to_string()})
}

fn output(value: Option<(TransactionOutpoint, u64)>) -> Value {
    value
        .map(|(out, amount)| {
            json!({
                "transactionId": out.transaction_id, "index": out.index, "sompi": amount.to_string(),
            })
        })
        .unwrap_or(Value::Null)
}

fn retained(value: DeferredCustodyAmounts) -> Value {
    json!({
        "workerPurchaseSompi": value.worker_purchase.to_string(),
        "lpPurchaseSompi": value.lp_purchase.to_string(),
        "lpCashSompi": value.lp_cash.to_string(),
        "panelSompi": value.panel.to_string(),
        "bftSompi": value.bft.to_string(),
        "otherSompi": value.other.to_string(),
    })
}

fn debit(value: DeferredCustodyDebitView) -> Value {
    json!({
        "point": point(value.point),
        "sourceTransactionId": value.input.transaction_id, "sourceIndex": value.input.index,
        "inputSompi": value.input_amount.to_string(), "inputUtxoDaa": value.input_utxo_daa.to_string(),
        "amountSompi": value.debit.to_string(), "applied": true,
        "remainder": output(value.remainder),
    })
}

fn forfeiture(value: WorkerForfeitureView) -> Value {
    json!({
        "version": value.version, "claim": value.claim, "point": point(value.point),
        "protocolProfile": value.protocol_profile, "rulesId": value.rules_id,
        "authorityDigest": value.authorization, "firstRefutationDigest": value.refutation,
        "awardBlock": value.award, "sourceBlock": value.source,
        "sourceTransactionId": value.funding_outpoint.transaction_id, "sourceIndex": value.funding_outpoint.index,
        "sourceSompi": value.funding_value.to_string(), "sourceDaa": value.source_daa.to_string(),
        "inputUtxoDaa": value.funding_utxo_daa.to_string(),
        "workerBurnedSompi": value.worker_burned.to_string(),
        "retained": retained(value.retained), "remainder": output(value.remainder),
        "marketOrderTerminated": value.market_order_terminated,
        "panelPaymentIssued": value.panel_payment_issued, "bftPaymentIssued": value.bft_payment_issued,
        "bftPlanPresent": value.bft_plan_present,
    })
}

/// Replaces historical payment estimates only for a validated v5 L custody.
/// Original contract allocations stay visible in receipt; current money is in
/// deferredCustody.retained and the actual purpose-debit records.
pub(super) fn apply(doc: &mut Value, value: DeferredCustodyView, cumulative_worker_burn: u128) {
    doc["deferredCustody"] = json!({
        "version": value.version, "claim": value.claim, "phase": value.phase.as_str(),
        "awardBlock": value.award, "sourceBlock": value.source,
        "originalFunding": output(Some((value.original_funding, value.original_funding_value))),
        "sourceDaa": value.source_daa.to_string(),
        "fundingUtxoDaa": value.funding_utxo_daa.map(|daa| daa.to_string()),
        "originalCoinbaseSompi": value.original_coinbase.to_string(),
        "originalExpiryBurnV2": value.original_v2_expiry,
        "originalQuoteDeadlineDaa": value.original_quote_deadline.to_string(),
        "bftPlanPresent": value.bft_plan_present,
        "maturity": value.maturity.map(point),
        "serviceDebit": value.service.map(debit),
        "marketReserveDebit": value.market_reserve.map(debit),
        "expiryBurnDebit": value.expiry_burn.map(debit),
        "marketTerminal": value.market_terminal.map(point),
        "retained": retained(value.retained), "remainder": output(value.remainder),
    });
    doc["fundingEvidence"] = "authenticatedDeferredCustody".into();
    doc["currentCustodyOutput"] = output(value.remainder);
    doc["workerForfeiture"] = value.worker_forfeiture.map(forfeiture).unwrap_or(Value::Null);
    doc["cumulativeWorkerForfeitureSompi"] = cumulative_worker_burn.to_string().into();
    doc["serviceFunding"] = value
        .service
        .filter(|v| v.debit > 0)
        .map(|v| {
            let mut actual = debit(v);
            actual["awardBlock"] = json!(value.award);
            actual["appliedBlock"] = json!(v.point.block);
            actual
        })
        .unwrap_or(Value::Null);
    doc["marketReserveFunding"] = value
        .market_reserve
        .map(|v| {
            let mut actual = debit(v);
            actual["reserveSompi"] = v.debit.to_string().into();
            actual["marketFillBlock"] = json!(v.point.block);
            actual
        })
        .unwrap_or(Value::Null);
    doc["marketBurn"] = value
        .expiry_burn
        .map(|v| {
            json!({
                "block": v.point.block, "burnedSompi": v.debit.to_string(),
                "deadlineDaa": value.original_quote_deadline.to_string(),
                "spentTransactionId": v.input.transaction_id, "spentIndex": v.input.index,
                "remainder": output(v.remainder),
            })
        })
        .unwrap_or(Value::Null);
    if let Some(receipt) = doc.get_mut("receipt").filter(|r| r.is_object()) {
        let bft_allocated = receipt.get("bftSompi").and_then(Value::as_str).is_some_and(|amount| amount != "0");
        let bft_paid = value.service.is_some() && value.bft_plan_present && bft_allocated;
        receipt["bftPlanPresent"] = value.bft_plan_present.into();
        receipt["bftPaid"] = bft_paid.into();
        receipt["bftHeldSompi"] = value.retained.bft.to_string().into();
        receipt["serviceDisposition"] = if !bft_allocated {
            "noAllocation"
        } else if bft_paid {
            "allocatedToPayout"
        } else {
            "heldAtSource"
        }
        .into();
        receipt["marketTerminal"] = value.market_terminal.map(|v| v.block).map_or(Value::Null, |hash| json!(hash));
        let market_held =
            u128::from(value.retained.worker_purchase) + u128::from(value.retained.lp_purchase) + u128::from(value.retained.lp_cash);
        receipt["unallocatedSompi"] = market_held.to_string().into();
    }
}
