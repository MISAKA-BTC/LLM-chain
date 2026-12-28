//! A cancelled bid has its own authenticated refund origin. Even when a
//! merged writer cannot be replayed, its exact cancellation ID and allocation
//! may still be known. Do not promote this evidence to a nonce, assetEffect,
//! output, signing permission or a second entry in the credit comparison.
use super::*;
use kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1;

fn conflict() -> CliError {
    error("POSITION cancellation origin conflicts with the selected signed receipt")
}

fn decimal(value: &Value) -> Result<u64, CliError> {
    value.as_str().and_then(|s| s.parse::<u64>().ok().filter(|v| v.to_string() == s)).ok_or_else(conflict)
}

fn root(value: &Value) -> Result<Hash64, CliError> {
    value.as_str().and_then(|s| s.parse::<Hash64>().ok().filter(|v| *v != Hash64::default() && v.to_string() == s))
        .ok_or_else(conflict)
}

pub(super) fn attach(
    node: &NodeView, review: &Review, order: Order, tx: &Transaction, stamp: &Stamp,
    selected: Acceptance, result: &mut Value,
) -> CliResult {
    let Some((daa, link)) = link(order, review.payer, stamp, selected, result)? else { return Ok(()) };
    if !node.params.palw_common_admission_active_at(daa) || !node.params.palw_current_protocol_active_at(daa)
        || node.params.palw_market_book_at(daa).is_none()
    {
        return Ok(());
    }
    // An early return from movement::effect may have skipped this check.
    if result["orderObservation"]["accepted"].is_null() {
        movement::authenticate_original(node, review, order, tx, daa)?;
    }
    result["signedCancellationRefund"] = link;
    let at = decimal(&result["settlement"]["daa"])?;
    let contract = misaka_palw_sdk::moe3_settlement::OrderContract::from_params(&node.params, at).map_err(error)?;
    let pin = misaka_palw_sdk::moe3_settlement::OrderUpdate::cancellation_checkpoint(&contract, result).map_err(error)?;
    result["cancellationCheckpoint"] = json!(pin);
    Ok(())
}

// Only for the validated order pair and refund origins inside observe().
// The history walk and verify_source have matched the signed packet at this
// exact source index. A later cancellation of the same order is not ours.
fn link(
    order: Order, payer: Hash64, stamp: &Stamp, selected: Acceptance, result: &Value,
) -> Result<Option<(u64, Value)>, CliError> {
    let (target, slot, settlement) = match order.side {
        Side::Cancel { target, .. } => (target, "orderRefund", "settlement"),
        Side::Replace { target, .. } => (target, "replacedOrderRefund", "replacedSettlement"),
        _ => return Ok(None),
    };
    let due = &result[slot];
    let doc = &result[settlement];
    let row = &doc["latest"]["row"];
    let observed = &result["observed"];
    if !matches!(result["acceptanceComparison"]["status"].as_str(),
        Some("noPriorObservation" | "newlySelected" | "unchanged" | "reaccepted"))
        || !observed["importEpoch"].is_string() || !observed["virtualGeneration"].is_string()
        || due["sompi"].is_null() || row["status"] != "cancelled" || row["cancelTransaction"] != json!(stamp.txid)
    {
        return Ok(None);
    }
    let txid = json!(stamp.txid);
    let owner = json!(payer);
    let model = json!(order.model);
    let block = json!(selected.accepting);
    let id = json!(target);
    let key = palw_model_refund_payout_key_v1(&target);
    let daa = decimal(&due["allocationDaa"])?;
    let before = root(&due["beforeRoot"])?;
    let after = root(&due["allocationRoot"])?;
    let amount = decimal(&due["sompi"])?;
    let wrong_terms = |row: &Value| {
        row.get("owner").is_some_and(|v| v != &owner) || row.get("model").is_some_and(|v| v != &model)
            || row["buy"] == false
    };
    if amount == 0 || daa > order.deadline || order.bond.is_some() || target == stamp.txid || before == after
        || selected.source_index == 0 || selected.source == selected.accepting
        || doc["tip"] != observed["tip"] || doc["generation"] != observed["virtualGeneration"]
        || row["cancelBlock"] != block || doc["order"] != id || row["orderId"] != id || wrong_terms(row)
        || due["orderId"] != id || due["cause"] != "cancelled" || due["event"] != txid || due["recipient"] != owner
        || due["model"] != model || due["allocationBlock"] != block || due["payoutKey"] != json!(key)
    {
        return Err(conflict());
    }
    if let Side::Replace { buy, .. } = order.side {
        let next = &result["settlement"];
        let new_row = &next["latest"]["row"];
        if new_row.is_null() || new_row["status"] == "not-found" {
            return Ok(None);
        }
        if !buy || next["order"] != txid || new_row["orderId"] != txid || wrong_terms(new_row)
            || next["tip"] != doc["tip"] || next["generation"] != doc["generation"]
        {
            return Err(conflict());
        }
    }
    let observation = &result["orderObservation"];
    let effect = &observation["assetEffect"];
    if !observation["fundedRefund"].is_null() || observation["nonceUse"]["consumed"] == false
        || observation["orderRecordMatch"] == false
        || !observation["accepted"].is_null() && (observation["accepted"]["block"] != block
            || observation["accepted"]["daa"] != due["allocationDaa"]
            || observation["prior"]["root"] != due["beforeRoot"] || observation["accepted"]["root"] != due["allocationRoot"])
        || !effect.is_null() && (effect["cancelledOrderId"] != id || effect["refundSompi"] != due["sompi"])
    {
        return Err(conflict());
    }
    Ok(Some((daa, json!({"slot":slot,"orderId":target,"transaction":stamp.txid,"signer":payer,"model":order.model,
        "accepting":selected.accepting,"source":selected.source,"sourceIndex":selected.source_index,"signedHash":stamp.signed_hash,
        "refundSompi":amount.to_string(),"payoutKey":key,"beforeRoot":before,"allocationRoot":after,
        "externalWithdrawalAuthorized":false}))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::{h, stamp};

    fn fixture(replace: bool) -> (Order, Acceptance, Value) {
        let side = if replace {
            Side::Replace { target:h(6), buy:true, period:2, tick:4, lots:1, max_fee:2, expires_ms:1000, nonce:3 }
        } else {
            Side::Cancel { target:h(6), period:2, nonce:3 }
        };
        let order = Order { genesis:h(1), model:h(2), bond:None, deadline:30, side };
        let selected = Acceptance { accepting:h(5), source:h(7), source_index:2 };
        let latest = json!({"order":h(6),"tip":h(12),"generation":"9","latest":{"row":{
            "orderId":h(6),"status":"cancelled","cancelBlock":h(5),"cancelTransaction":stamp().txid,
            "releasedSompi":null}}});
        let due = json!({"cause":"cancelled","orderId":h(6),"event":stamp().txid,"model":h(2),"recipient":h(8),
            "allocationBlock":h(5),"beforeRoot":h(9),"allocationRoot":h(10),"allocationDaa":"29",
            "payoutKey":palw_model_refund_payout_key_v1(&h(6)), "sompi":"9007199254741000","progress":null});
        let mut result = json!({"observed":{"tip":h(12),"importEpoch":"7","virtualGeneration":"9"},
            "acceptanceComparison":{"status":"reaccepted"},"orderObservation":{"status":"prior-carriage-unavailable"}});
        if replace {
            result["replacedOrderRefund"] = due;
            result["replacedSettlement"] = latest;
            result["settlement"] = json!({"order":stamp().txid,"tip":h(12),"generation":"9",
                "latest":{"row":{"orderId":stamp().txid,"status":"open","buy":true,"owner":h(8),"model":h(2)}}});
        } else {
            result["orderRefund"] = due;
            result["settlement"] = latest;
        }
        (order, selected, result)
    }

    #[test]
    fn signed_cancellation_import_binds_the_verified_source_and_each_order_id() {
        use kaspa_consensus_core::{Hash, network::{NetworkId, NetworkType}};
        use misaka_palw_sdk::moe3_settlement::{OrderContract, OrderUpdate};
        let network = NetworkId::new(NetworkType::Devnet);
        let book = json!({"activation_daa":10,"max_step_ms":500,"lot_atoms":1,"max_tick":150,"max_orders":8,
            "max_lots":50,"mdc":null,"listing":{"reference":100,"low":95,"high":105,"max_matches":4}});
        let text = json!({"kind":"moe3-order-contract-v1","network":"devnet","genesis":h(1),
            "consensusParamsId":Hash::from_u64_word(2),"consensusScheduleId":Hash::from_u64_word(3),"profileId":h(4),
            "activationDaa":"10","bookJson":book.to_string(),"burnOnly":true}).to_string();
        let contract = OrderContract::from_trusted_json(&text, network).unwrap();
        for replace in [false, true] {
            let (order, selected, mut result) = fixture(replace);
            let (_, proof) = link(order, h(8), &stamp(), selected, &result).unwrap().unwrap();
            result["signedCancellationRefund"] = proof;
            result["selectedAcceptance"] = json!(selected);
            result["txid"] = json!(stamp().txid);
            result["signedHash"] = json!(stamp().signed_hash);
            result["history"] = json!({"complete":true,"through":h(12)});
            result["network"] = json!("devnet");
            result["genesis"] = json!(h(1));
            result["readOnly"] = json!(true);
            result["resendAuthorized"] = json!(false);
            let rules: Value = serde_json::from_str(&text).unwrap();
            for slot in ["settlement","replacedSettlement"] {
                if result[slot].is_null() { continue; }
                for k in ["network","genesis","profileId","consensusParamsId","consensusScheduleId"] {
                    result[slot][k] = rules[k].clone();
                }
            }
            let pin = OrderUpdate::cancellation_checkpoint(&contract, &result).unwrap();
            let expected = (if replace { stamp().txid } else { h(6) }).to_string();
            let old = replace.then(|| h(6).to_string());
            assert!(OrderUpdate::parse(network, &text, &expected, old.as_deref(), Some(&pin)).is_ok());
            assert!(OrderUpdate::parse(network, &text, &h(20).to_string(), old.as_deref(), Some(&pin)).is_err());
            for path in ["/selectedAcceptance/sourceIndex", "/signedHash", "/history/complete"] {
                let mut changed = result.clone();
                *changed.pointer_mut(path).unwrap() = Value::Null;
                assert!(OrderUpdate::cancellation_checkpoint(&contract, &changed).is_err(), "{path}");
            }
        }
    }

    #[test]
    fn exact_listing_refund_survives_missing_carriage_without_promoting_the_nonce_or_credit() {
        for replace in [false, true] {
            let (order, selected, mut result) = fixture(replace);
            let check = |v: &Value| link(order, h(8), &stamp(), selected, v).unwrap().unwrap().1;
            let evidence = check(&result);
            assert_eq!(evidence["slot"], if replace { "replacedOrderRefund" } else { "orderRefund" });
            assert_eq!(evidence["refundSompi"], "9007199254741000");
            assert_eq!(evidence["orderId"], json!(h(6)));
            assert_eq!(evidence["signedHash"], json!(stamp().signed_hash));
            assert_eq!(evidence["sourceIndex"], 2);
            assert_eq!(evidence["externalWithdrawalAuthorized"], false);
            for k in ["nonceUse", "credit", "assetEffect", "spendableSompi"] {
                assert!(evidence.get(k).is_none());
            }
            result["orderObservation"] = json!({"nonceUse":{"consumed":null,"writers":[
                {"transaction":h(11),"nonce":"3"},{"transaction":stamp().txid,"nonce":"3"}]}});
            assert_eq!(check(&result), evidence);
        }
    }

    #[test]
    fn cancellation_refund_rejects_foreign_origins_and_preserves_a_different_winner_as_unattributed() {
        let (order, selected, result) = fixture(false);
        let check = |v: &Value| link(order, h(8), &stamp(), selected, v);
        for k in ["orderId","event","recipient","model","allocationBlock","payoutKey"] {
            let mut changed = result.clone();
            changed["orderRefund"][k] = json!(h(20));
            assert!(check(&changed).is_err(), "{k}");
        }
        let mut changed = result.clone();
        changed["orderRefund"]["event"] = json!(h(20));
        changed["settlement"]["latest"]["row"]["cancelTransaction"] = json!(h(20));
        assert!(check(&changed).unwrap().is_none());
        for path in ["/orderRefund/sompi","/observed/importEpoch","/observed/virtualGeneration"] {
            let mut missing = result.clone();
            *missing.pointer_mut(path).unwrap() = Value::Null;
            assert!(check(&missing).unwrap().is_none(), "{path}");
        }
        for status in ["removed", "historyUnavailable"] {
            let mut changed = result.clone();
            changed["acceptanceComparison"]["status"] = json!(status);
            assert!(check(&changed).unwrap().is_none());
        }
        let mut changed = result;
        changed["orderObservation"] = json!({"nonceUse":{"consumed":false}});
        assert!(check(&changed).is_err());
    }

    #[test]
    fn replacement_requires_both_orders_and_consistent_allocation_roots() {
        let (order, selected, mut result) = fixture(true);
        let check = |v: &Value| link(order, h(8), &stamp(), selected, v);
        result["orderObservation"] = json!({"prior":{"root":h(9)},"accepted":{"root":h(10),"block":h(5),"daa":"29"},
            "assetEffect":{"cancelledOrderId":h(6),"refundSompi":"9007199254741000"}});
        assert!(check(&result).unwrap().is_some());
        for path in ["/settlement/latest/row/owner", "/settlement/order", "/settlement/generation", "/replacedOrderRefund/beforeRoot",
            "/replacedOrderRefund/allocationRoot", "/orderObservation/assetEffect/refundSompi"] {
            let mut changed = result.clone();
            *changed.pointer_mut(path).unwrap() = json!(h(21));
            assert!(check(&changed).is_err(), "{path}");
        }
        result["settlement"]["latest"]["row"] = json!({"status":"not-found"});
        assert!(check(&result).unwrap().is_none());
    }
}
