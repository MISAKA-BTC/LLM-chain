//! Bind the optional order payments to the same publication as POSITION.
//! A checkpoint for the order alone is not a history of its coinbase outputs.
use super::*;
use kaspa_rpc_core::{
    RpcResult, api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_position::PositionPublication,
};
use serde_json::json;

fn changed(tip: Hash64) -> RpcError {
    let mut d = RpcDiagnostic::new(DiagnosticCode::Conflict, RetryClass::Replan, "order payment publication changed".into());
    d.parent = Some(tip);
    RpcError::Diagnostic(Box::new(d))
}

// Pending and safety-stop replies have no generation. A legacy publication
// can expose an import epoch without a local virtual generation.
pub fn same_order_sample(daa: Option<u64>, generation: Option<u64>, doc: &Value) -> bool {
    daa.is_none_or(|v| doc["daa"] == v.to_string())
        && generation.is_none_or(|g| doc.get("generation").is_none_or(|v| v == &json!(g.to_string())))
}

/// For a receipt already bracketed by a PositionPublication. Recheck the
/// publication after all related orders, action pages and bodies are read.
pub async fn read_order_payments_at(
    client: &(impl RpcApi + ?Sized), params: &Params, view: &PositionPublication, order: Hash64, previous: Option<Anchor>,
) -> RpcResult<(Value, Value, Value, Option<u64>)> {
    let tip = view.selected_block();
    if !view.matches_params(params) {
        return Err(changed(tip));
    }
    let result = kaspa_rpc_core::market_order::read_order_payments(client, params, tip, order, previous).await?;
    if result.3 != view.import_epoch() || !same_order_sample(view.selected_daa(), view.virtual_generation(), &result.0) {
        return Err(changed(tip));
    }
    Ok(result)
}

/// Single-order SDK entry. Check the virtual generation even if the sink,
/// native order contents and import epoch stayed unchanged.
pub async fn read_order_payments(
    client: &(impl RpcApi + ?Sized), params: &Params, tip: Hash64, order: Hash64, previous: Option<Anchor>,
) -> RpcResult<(Value, Value, Value, Option<u64>)> {
    let view = PositionPublication::read(client, params.net, params.genesis.hash, tip).await?;
    let result = read_order_payments_at(client, params, &view, order, previous).await?;
    if PositionPublication::read(client, params.net, params.genesis.hash, tip).await? != view
        || client.get_sink().await?.sink != tip
    {
        return Err(changed(tip));
    }
    Ok(result)
}

fn review(
    (doc, refund, trades, epoch): (Value, Value, Value, Option<u64>), complete: bool,
) -> Result<Value, &'static str> {
    let mut result = json!({"kind":"moe3-order-review-v1", "settlement":doc, "importEpoch":epoch.map(|v|v.to_string()),
        "orderRefund":refund, "orderPayments":trades, "externalWithdrawalAuthorized":false});
    // Even a previous order anchor carries no authenticated credit history.
    // Keep previousKnown false and matched null. Never turn a partial
    // currentDistinct into a total, a spendable balance or a withdrawal.
    let (report, _) = compare_order_credits(&result, None, epoch, complete)?;
    result["paymentComparison"] = report;
    Ok(result)
}

/// The standalone CLI does not own a stored signed receipt. Report how
/// many distinct outputs were observed, preserving the exact payment rows.
pub async fn read_order_payment_review(
    client: &(impl RpcApi + ?Sized), params: &Params, tip: Hash64, order: Hash64, previous: Option<Anchor>,
) -> RpcResult<Value> {
    let rows = read_order_payments(client, params, tip, order, previous).await?;
    let invalid = |why: &'static str| {
        let mut d = RpcDiagnostic::new(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, why.into());
        d.parent = Some(tip);
        RpcError::Diagnostic(Box::new(d))
    };
    let complete = next_order_checkpoint(params, tip, previous, None, order, &rows.0, None).map_err(invalid)?.is_some();
    review(rows, complete).map_err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn seller() -> (Value, Value, Value, Option<u64>) {
        let order = h(1);
        let doc = json!({"order":order,"tip":h(2),"generation":"7","latest":{"row":{
            "buy":false,"owner":h(3),"filledLots":"2"}}});
        let payment = |n: u64| {
            let key = h(n + 10);
            let progress = json!({"tip":h(2),"virtualGeneration":"7","importEpoch":"5","transaction":order,
                "status":"credited","payoutKey":key,"recipient":h(3),"sompi":"9007199254740993",
                "queueBlock":h(4),"queueRoot":h(5),"credit":{"transactionId":h(6),"index":n,"paymentBlock":h(7),
                "accepting":h(8),"utxoDaa":"17"}});
            json!({"orderId":order,"allocationBlock":h(4),"event":h(n + 20),"sequence":n.to_string(),
                "moveIndex":null,"payoutScheme":"market-seller-v1","leg":"moe3-clob-sell","basis":"net",
                "payoutKey":key,"recipient":h(3),"sompi":"9007199254740993","orderNetSompi":"1",
                "members":[{"orderId":order,"sompi":"1"},{"orderId":h(9),"sompi":"9007199254740992"}],
                "progress":progress})
        };
        let trades = json!({"orderId":order,"tip":h(2),"virtualGeneration":"7","importEpoch":"5",
            "payments":[payment(1),payment(2)],"unobserved":[]});
        (doc, Value::Null, trades, Some(5))
    }

    #[test]
    fn standalone_review_preserves_each_event_and_never_assigns_the_pool_to_one_order() {
        let rows = seller();
        let result = review(rows.clone(), true).unwrap();
        assert_eq!(result["orderPayments"], rows.2);
        let report = &result["paymentComparison"];
        assert_eq!(report["complete"], true);
        assert_eq!(report["currentDistinct"], "2");
        assert_eq!(report["previousKnown"], false);
        assert!(report["matched"].is_null());
        assert_eq!(report["externalWithdrawalAuthorized"], false);
        for path in ["/orderId", "/progress/transaction", "/progress/payoutKey", "/progress/recipient"] {
            let mut changed = rows.clone();
            *changed.2["payments"][1].pointer_mut(path).unwrap() = json!(h(45));
            assert!(review(changed, true).is_err(), "{path}");
        }
        let mut duplicate = rows;
        duplicate.2["payments"][1]["progress"]["credit"]["index"] = json!(1);
        assert!(review(duplicate, true).is_err());
    }

    #[test]
    fn improvement_and_cancelled_remainder_are_distinct_even_at_one_recipient_and_amount() {
        let (mut doc, _, mut trades, epoch) = seller();
        doc["latest"]["row"] = json!({"buy":true,"owner":h(3),"status":"cancelled",
            "priceImprovementSompi":"100","releasedSompi":"200","fills":[]});
        let mut refund = trades["payments"][1].clone();
        refund["cause"] = json!("cancelled");
        refund["sompi"] = json!("100");
        refund["progress"]["sompi"] = json!("100");
        for key in ["members","orderNetSompi","leg","basis","moveIndex","sequence","payoutScheme"] {
            refund.as_object_mut().unwrap().remove(key);
        }
        trades["payments"].as_array_mut().unwrap().truncate(1);
        let improvement = &mut trades["payments"][0];
        improvement["leg"] = json!("moe3-clob-improvement");
        improvement["payoutScheme"] = json!("model-move-v1");
        improvement["moveIndex"] = json!("0");
        improvement["sompi"] = json!("100");
        improvement["members"] = json!([{"orderId":h(1),"sompi":"100"}]);
        improvement["orderNetSompi"] = json!("100");
        improvement["progress"]["sompi"] = json!("100");
        let mut rows = (doc, refund, trades, epoch);
        let result = review(rows.clone(), true).unwrap();
        assert_eq!(result["paymentComparison"]["currentDistinct"], "2");
        assert_eq!(result["paymentComparison"]["complete"], true);
        assert_eq!(result["orderPayments"]["payments"][0]["moveIndex"], "0");
        rows.1["progress"]["credit"]["index"] = json!(1);
        assert!(review(rows.clone(), true).is_err());
        rows.1["progress"] = Value::Null;
        let partial = review(rows, true).unwrap();
        assert_eq!(partial["paymentComparison"]["currentDistinct"], "1");
        assert_eq!(partial["paymentComparison"]["complete"], false);
    }

    #[test]
    fn lost_queue_page_and_legacy_unknown_do_not_certify_the_current_count() {
        let mut rows = seller();
        rows.2["payments"][0]["progress"] = Value::Null;
        let partial = review(rows.clone(), true).unwrap();
        assert_eq!(partial["paymentComparison"]["currentDistinct"], "1");
        assert_eq!(partial["paymentComparison"]["complete"], false);
        rows.2 = Value::Null;
        rows.3 = None;
        let unknown = review(rows, true).unwrap();
        assert!(unknown["importEpoch"].is_null());
        assert!(unknown["orderPayments"].is_null());
        assert_eq!(unknown["paymentComparison"]["complete"], false);
        assert_eq!(review(seller(), false).unwrap()["paymentComparison"]["complete"], false);
    }
}
