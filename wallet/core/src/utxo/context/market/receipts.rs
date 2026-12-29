//! Retain only a trusted, local receipt checkpoint. A handle identifies
//! that exact import, never the latest acceptance or permission to spend.
use super::{ActionCheckpoint, Error, Hash, Hash64, MarketRequest, OrderUpdate, ProtectedPayment, Request, Result, UtxoContext, Value, id, invalid, json};
use crate::utxo::payments::market_checkpoint;
use kaspa_consensus_core::network::NetworkId;
use sha2::{Digest, Sha256};

const PREFIX: &str = "wallet-market-v1:";

#[derive(Clone, Copy)]
enum Subject<'a> {
    Order { contract: &'a str, order: Hash64, replaced: Option<Hash64> },
    Action(Hash64),
    Payout(Hash64),
}

impl<'a> Subject<'a> {
    fn order(contract: &'a str, order: &str, replaced: Option<&str>) -> Result<Self> {
        let order = id(order)?;
        let replaced = replaced.map(id).transpose()?;
        if replaced == Some(order) {
            return Err(invalid());
        }
        Ok(Self::Order { contract, order, replaced })
    }

    fn is_order(self) -> bool {
        matches!(self, Self::Order { .. })
    }

    fn scope(self) -> String {
        match self {
            Self::Order { order, .. } => format!("order/{order}"),
            Self::Action(tx) => format!("market-action/{tx}"),
            Self::Payout(request) => format!("payout/{request}"),
        }
    }

    fn digest(self, network: NetworkId, raw: &[u8]) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(format!("{PREFIX}{network}/{}/", self.scope()));
        if let Self::Order { replaced, .. } = self {
            // OrderUpdate also checks the canonical contract and both order IDs.
            digest.update(replaced.unwrap_or_default().as_bytes());
        }
        digest.update(raw);
        digest.finalize().into()
    }

    fn parse(self, network: NetworkId, raw: Option<&str>) -> Result<MarketRequest> {
        let ((genesis, params, schedule), request) = match self {
            Subject::Order { contract, order, replaced } => {
                let replaced = replaced.map(|h| h.to_string());
                let update = OrderUpdate::parse(network, contract, &order.to_string(), replaced.as_deref(), raw)?;
                let scope: Value = serde_json::from_str(contract).map_err(|_| invalid())?;
                let hash = |name: &str| scope[name].as_str().and_then(|s| s.parse::<Hash>().ok()).ok_or_else(invalid);
                let genesis = id(scope["genesis"].as_str().ok_or_else(invalid)?)?;
                ((genesis, hash("consensusParamsId")?, hash("consensusScheduleId")?), Request::Order(update))
            }
            Subject::Action(tx) => {
                let pin = ActionCheckpoint::parse(raw.ok_or_else(invalid)?, network, tx).map_err(|_| invalid())?;
                (pin.identity(), Request::Action(Box::new(pin)))
            }
            Subject::Payout(id) => {
                let pin = ProtectedPayment::parse(raw.ok_or_else(invalid)?, network, id).map_err(|_| invalid())?;
                (pin.identity(), Request::Payout(Box::new(pin)))
            }
        };
        Ok((genesis, Some((params, schedule)), request))
    }

    async fn remember(self, ctx: &UtxoContext, raw: &str) -> Result<String> {
        let network = ctx.processor().network_id()?;
        self.parse(network, Some(raw))?;
        let valid = ctx.market_storage_guard(network, &self.scope())?;
        valid()?;
        let digest = self.digest(network, raw.as_bytes());
        let retained = market_checkpoint(network, digest, Some(raw.as_bytes().to_vec()), self.is_order()).await;
        valid()?;
        if retained?.as_slice() != raw.as_bytes() {
            return Err(invalid());
        }
        valid()?;
        Ok(format!("{PREFIX}{}", faster_hex::hex_string(&digest)))
    }

    async fn observe(self, ctx: &UtxoContext, source: Option<&str>) -> Result<String> {
        let network = ctx.processor().network_id()?;
        let scope = self.scope();
        let Some(reference) = source.and_then(|s| s.strip_prefix(PREFIX)) else {
            let request = self.parse(network, source)?;
            return ctx.read_guarded_market(&scope, network, std::future::ready(Ok(request))).await;
        };
        let digest = decode_reference(reference)?;
        // Enter the same request clock as a direct wRPC read *before*
        // waiting on IndexedDB. A late load must not replace a newer read.
        ctx.read_guarded_market(&scope, network, async {
            let raw = market_checkpoint(network, digest, None, self.is_order()).await?;
            if self.digest(network, &raw) != digest {
                return Err(invalid());
            }
            self.parse(network, Some(std::str::from_utf8(&raw).map_err(|_| invalid())?))
        })
        .await
    }
}

fn decode_reference(reference: &str) -> Result<[u8; 32]> {
    if reference.len() != 64 || !reference.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
        return Err(invalid());
    }
    let mut digest = [0; 32];
    faster_hex::hex_decode(reference.as_bytes(), &mut digest).map_err(|_| invalid())?;
    Ok(digest)
}

pub(super) async fn observe_order(
    ctx: &UtxoContext, contract: &str, order: &str, replaced: Option<&str>, checkpoint: Option<&str>,
) -> Result<String> {
    Subject::order(contract, order, replaced)?.observe(ctx, checkpoint).await
}

impl UtxoContext {
    /// Retain the original local cancellationCheckpoint from position-receipt,
    /// a trusted nextPaymentCheckpoint or a legacy nextCheckpoint
    /// only after consuming the order comparison. The handle is immutable.
    pub async fn remember_moe3_order_update(
        &self, contract: &str, order: &str, replaced: Option<&str>, checkpoint: &str,
    ) -> Result<String> {
        Subject::order(contract, order, replaced)?.remember(self, checkpoint).await
    }


    /// Import the original local actionCheckpoint, orderedActionCheckpoint,
    /// refundActionCheckpoint or stepsActionCheckpoint. Keep the returned
    /// handle with the independently known transaction ID.
    pub async fn remember_moe3_action_receipt(&self, transaction: &str, checkpoint: &str) -> Result<String> {
        Subject::Action(id(transaction)?).remember(self, checkpoint).await
    }

    /// Import a protectedPaymentCheckpoint from local four-reader status.
    /// Never import peer-supplied evidence. No connection or signature needed.
    pub async fn remember_market_payout_receipt(&self, request: &str, checkpoint: &str) -> Result<String> {
        Subject::Payout(id(request)?).remember(self, checkpoint).await
    }

    /// Recheck a trusted action checkpoint or its local handle. Historical
    /// account changes must never be added to current UTXO totals.
    pub async fn observe_moe3_action_receipt(&self, transaction: &str, checkpoint: &str) -> Result<String> {
        Subject::Action(id(transaction)?).observe(self, Some(checkpoint)).await
    }

    /// Recheck a previously protected P2 checkpoint or its local handle.
    /// This cannot release a local input or authorize an external provider.
    pub async fn observe_market_payout_receipt(&self, request: &str, checkpoint: &str) -> Result<String> {
        Subject::Payout(id(request)?).observe(self, Some(checkpoint)).await
    }
}

// Both current receipt contracts bind importEpoch. The P2 wire has no
// virtualGeneration, so bind that view to the outer publication bracket.
pub(super) fn bind_publication(
    mut doc: Value, tip: Hash64, epoch: Option<u64>, generation: Option<u64>, payout: bool,
) -> Result<String> {
    let epoch = epoch.ok_or(Error::StaleUtxoObservation)?;
    let generation = generation.ok_or(Error::StaleUtxoObservation)?.to_string();
    if doc["tip"] != tip.to_string()
        || doc["importEpoch"] != epoch.to_string()
        || (!payout || doc.get("virtualGeneration").is_some()) && doc["virtualGeneration"] != generation
    {
        return Err(Error::StaleUtxoObservation);
    }
    use kaspa_rpc_core::market_action::{ORDERED_VIEW, REFUND_WRITERS_VIEW, TARGET_VIEW, VIEW, WINDOW_WRITERS_VIEW};
    let ordered = doc["kind"] == ORDERED_VIEW || doc["kind"] == TARGET_VIEW
        || doc["kind"] == REFUND_WRITERS_VIEW || doc["kind"] == WINDOW_WRITERS_VIEW;
    let applied = doc["kind"] == VIEW || (ordered && doc["nonceConsumedByOriginal"] == true);
    if doc.get("orderSteps").is_some() || doc.get("orderStepsStatus").is_some() {
        let steps = &doc["orderSteps"];
        let source = &steps["sourceAction"];
        let selected = applied && doc["status"] == "selected" && doc["assetEffect"].is_object();
        let valid = match doc["orderStepsStatus"].as_str() {
            Some("matched") => selected
                && steps["version"] == 1 && steps["settlement"] == "provisional"
                && steps["events"].as_array().is_some_and(|events| !events.is_empty())
                && ["transaction","source","sourceIndex"].iter().all(|k| !source[*k].is_null() && source[*k] == doc[*k])
                && ["signedHash","parent","accepting","committedBy","model","signer","nonce"].iter()
                    .all(|k| !steps[*k].is_null() && steps[*k] == doc[*k])
                && steps["kind"] == doc["action"] && steps["daa"] == doc["acceptingDaa"]
                && steps["beforeRoot"] == doc["before"]["root"] && steps["afterRoot"] == doc["after"]["root"],
            Some("previousAcceptanceRemoved") => doc["status"] == "previousAcceptanceRemoved"
                && doc["assetEffect"].is_null() && steps.is_null(),
            Some("unsupported" | "historyUnavailable" | "outsideWindow" | "notFinalized" | "unobserved") =>
                selected && steps.is_null(),
            _ => false,
        };
        if payout || (!ordered && doc["kind"] != VIEW) || doc.get("orderSteps").is_none() || !valid {
            return Err(Error::StaleUtxoObservation);
        }
    }
    if let Some(due)=doc.get("cancelledOrderRefund") {
        let effect=&doc["assetEffect"];
        let target=id(due["orderId"].as_str().ok_or(Error::StaleUtxoObservation)?)?;
        let key=kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1(&target);
        let progress=&due["progress"];
        if payout || !applied || doc["status"]!="selected"
            || due["cause"]!="cancelled" || due["event"]!=doc["transaction"] || due["orderId"]==due["event"]
            || due["orderId"]!=effect["cancelledOrderId"] || due["recipient"]!=doc["signer"]
            || due["model"]!=doc["model"] || due["allocationBlock"]!=doc["accepting"]
            || due["beforeRoot"]!=doc["before"]["root"] || due["allocationRoot"]!=doc["after"]["root"]
            || due["allocationDaa"]!=doc["acceptingDaa"] || due["payoutKey"]!=key.to_string()
            || due["sompi"].is_null() || due["sompi"]!=effect["refundSompi"]
            || !progress.is_null() && (progress["kind"]!=kaspa_rpc_core::market_action::refund::payment::PAYMENT_VIEW
                || progress["tip"]!=doc["tip"] || progress["importEpoch"]!=doc["importEpoch"]
                || progress["virtualGeneration"]!=generation || progress["transaction"]!=due["orderId"]
                || ["payoutKey","recipient","sompi"].iter().any(|k| progress[*k]!=due[*k])
                || (progress["status"]=="credited")!=progress["credit"].is_object()) {
            return Err(Error::StaleUtxoObservation);
        }
    }
    if let Some(progress) = doc.get("refundProgress").filter(|v|!v.is_null()) {
        let obligation = &doc["fundedRefund"];
        if payout || (doc["kind"] != kaspa_rpc_core::market_action::refund::VIEW && doc["kind"] != TARGET_VIEW && doc["kind"] != REFUND_WRITERS_VIEW && doc["kind"] != WINDOW_WRITERS_VIEW)
            || doc["status"] != "selected" || doc["nonceConsumedByOriginal"] != false
            || progress["kind"] != kaspa_rpc_core::market_action::refund::payment::PAYMENT_VIEW
            || progress["tip"] != doc["tip"] || progress["importEpoch"] != doc["importEpoch"]
            || progress["virtualGeneration"] != generation || progress["transaction"] != doc["transaction"]
            || ["transaction","payoutKey","recipient","sompi"].iter().any(|k|
                obligation[*k].is_null() || progress[*k] != obligation[*k])
            || (progress["status"] == "credited") != progress["credit"].is_object()
        {
            return Err(Error::StaleUtxoObservation);
        }
    }
    doc["virtualGeneration"] = json!(generation);
    Ok(doc.to_string())
}

// OrderUpdate already authenticates order IDs, the replacement pair, each
// distribution and the native outputs. Its generation belongs to the order
// projection, not the enclosing wallet session. Check both before returning
// any new local checkpoint. Pending and safety-stop have no generation.
pub(super) fn bind_order_publication(
    raw: &str, tip: Hash64, daa: Option<u64>, epoch: Option<u64>, generation: Option<u64>,
) -> Result<()> {
    let doc: Value = serde_json::from_str(raw).map_err(|_| invalid())?;
    let epoch = json!(epoch.map(|n| n.to_string()));
    let tip = json!(tip);
    for (name, refund, trades) in [
        ("settlement", "orderRefund", "orderPayments"),
        ("replacedSettlement", "replacedOrderRefund", "replacedOrderPayments"),
    ] {
        let order = &doc[name];
        if name == "replacedSettlement" && order.is_null() && doc[refund].is_null() && doc[trades].is_null() {
            continue;
        }
        let payments = &doc[trades];
        let progress = &doc[refund]["progress"];
        let same = |d: &Value| d["tip"] == tip && d["virtualGeneration"] == order["generation"] && d["importEpoch"] == epoch;
        if order["tip"] != tip
            || daa.is_some_and(|n| order["daa"] != n.to_string())
            || generation.is_some_and(|g| order.get("generation").is_some_and(|v| v != &json!(g.to_string())))
            || !payments.is_null() && !same(payments)
            || !progress.is_null() && !same(progress)
        {
            return Err(Error::StaleUtxoObservation);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::NetworkType;

    #[test]
    fn market_import_cannot_publish_after_a_newer_read_or_same_network_reconnect() {
        use crate::utxo::payments::begin_adapter_read;
        use std::sync::{Arc, Mutex};
        let registry = Mutex::new(Vec::new());
        let context = Arc::new(());
        let tx = Hash64::from_u64_word(5);
        let begin = |subject: Subject<'_>| begin_adapter_read(&registry, &context, &subject.scope()).unwrap();
        for subject in [Subject::Action(tx), Subject::Payout(tx), Subject::order("contract", &tx.to_string(), None).unwrap()] {
            let save = begin(subject);
            let other = begin(Subject::Action(Hash64::from_u64_word(6)));
            super::super::check_clock(&save, 7, 7).unwrap();
            let read = begin(subject);
            assert!(super::super::check_clock(&save, 7, 7).is_err());
            super::super::check_clock(&other, 7, 7).unwrap();
            super::super::check_clock(&read, 7, 7).unwrap();
            assert!(super::super::check_clock(&read, 7, 9).is_err());
        }
    }

    #[test]
    fn replacement_payment_checkpoints_follow_the_outer_wallet_publication() {
        let h = Hash64::from_u64_word;
        let generation = 9_007_199_254_740_993;
        let order = json!({"tip":h(1),"daa":"27","generation":generation.to_string()});
        let evidence = json!({"tip":h(1),"importEpoch":"8","virtualGeneration":generation.to_string()});
        let doc = json!({"settlement":order,"replacedSettlement":order,"orderPayments":evidence,
            "replacedOrderRefund":{"progress":evidence},"nextPaymentCheckpoint":"local"});
        let read = |d: &Value| bind_order_publication(&d.to_string(), h(1), Some(27), Some(8), Some(generation));
        assert!(read(&doc).is_ok());
        assert!(bind_order_publication(&doc.to_string(), h(1), Some(27), Some(8), Some(generation - 1)).is_err());
        for path in ["/settlement/daa", "/replacedSettlement/tip", "/replacedSettlement/generation",
            "/orderPayments/importEpoch", "/replacedOrderRefund/progress/virtualGeneration"] {
            let mut other = doc.clone();
            *other.pointer_mut(path).unwrap() = json!("0");
            assert!(read(&other).is_err(), "{path}");
        }
        let pending = json!({"settlement":{"tip":h(1),"daa":"27","status":"pending"}});
        assert!(read(&pending).is_ok());
        assert!(bind_order_publication(&pending.to_string(), h(1), None, None, None).is_ok());
    }

    #[test]
    fn receipt_handle_binds_exact_checkpoint_subject_network_and_kind() {
        let main = NetworkId::new(NetworkType::Mainnet);
        let other = NetworkId::new(NetworkType::Simnet);
        let tx = Hash64::from_u64_word(1);
        let subject = Subject::Action(tx);
        let raw = b"checkpoint";
        let original = subject.digest(main, raw);
        let key = faster_hex::hex_string(&original);
        assert_eq!(decode_reference(&key).unwrap(), original);
        for invalid in ["", "../", &"A".repeat(64), &key[..63], &format!("{key}/")] {
            assert!(decode_reference(invalid).is_err());
        }
        assert_ne!(original, subject.digest(other, raw));
        assert_ne!(original, Subject::Payout(tx).digest(main, raw));
        assert_ne!(original, Subject::Action(Hash64::from_u64_word(2)).digest(main, raw));
        assert_ne!(original, subject.digest(main, b"new acceptance"));
    }

    #[test]
    fn order_history_shares_the_direct_read_clock_but_never_another_replacement_handle() {
        let network = NetworkId::new(NetworkType::Mainnet);
        let order = Hash64::from_u64_word(1).to_string();
        let old = Hash64::from_u64_word(2).to_string();
        let a = Subject::order("contract", &order, None).unwrap();
        let b = Subject::order("contract", &order, Some(&old)).unwrap();
        assert_eq!(a.scope(), format!("order/{order}"));
        assert_eq!(a.scope(), b.scope());
        assert_ne!(a.digest(network, b"pin"), b.digest(network, b"pin"));
        assert_ne!(a.digest(network, b"pin"), Subject::Action(id(&order).unwrap()).digest(network, b"pin"));
        assert!(Subject::order("contract", &order, Some(&order)).is_err());
        assert!(b.parse(network, Some("untrusted")).is_err());
    }

    #[test]
    fn ordered_receipt_preserves_skipped_nonce_and_requires_the_current_publication() {
        let tip = Hash64::from_u64_word(23);
        let doc = json!({"kind":kaspa_rpc_core::market_action::ORDERED_VIEW, "tip":tip,
            "importEpoch":"3","virtualGeneration":"6","nonceConsumedByOriginal":false,
            "assetEffect":null,"orderedWriters":[{"nonce":u64::MAX.to_string(),"applied":false}]});
        let raw = bind_publication(doc.clone(),tip,Some(3),Some(6),false).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(),doc);
        assert!(bind_publication(doc,tip,Some(3),Some(7),false).is_err());
    }

    #[test]
    fn pinned_order_steps_require_the_selected_action_and_clear_on_removal() {
        let h = Hash64::from_u64_word;
        let steps = json!({"version":1,"kind":"cancel","sourceAction":{"source":h(2),"transaction":h(3),"sourceIndex":5},
            "signedHash":h(4),"parent":h(5),"accepting":h(6),"committedBy":h(7),"model":h(8),"signer":h(9),
            "nonce":"7","daa":"70","beforeRoot":h(10),"afterRoot":h(11),"events":[{"kind":"release","atoms":"9007199254740993"}],
            "settlement":"provisional"});
        let mut doc = json!({"kind":kaspa_rpc_core::market_action::WINDOW_WRITERS_VIEW,"tip":h(1),
            "importEpoch":"2","virtualGeneration":"3","status":"selected","assetEffect":{"kind":"cancel"},
            "nonceConsumedByOriginal":true,"action":"cancel","source":h(2),"transaction":h(3),"sourceIndex":5,
            "signedHash":h(4),"parent":h(5),"accepting":h(6),"committedBy":h(7),"model":h(8),"signer":h(9),
            "nonce":"7","acceptingDaa":"70","before":{"root":h(10)},"after":{"root":h(11)},
            "orderSteps":steps,"orderStepsStatus":"matched"});
        let bind = |d| bind_publication(d, h(1), Some(2), Some(3), false);
        let raw = bind(doc.clone()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["orderSteps"], steps);
        for (path, wrong) in [("/orderSteps/committedBy", json!(h(13))), ("/orderSteps/sourceAction/sourceIndex", json!(4)),
            ("/orderStepsStatus", json!("unobserved")), ("/nonceConsumedByOriginal", json!(false))]
        {
            let mut bad = doc.clone();
            *bad.pointer_mut(path).unwrap() = wrong;
            assert!(bind(bad).is_err());
        }
        doc["orderSteps"] = Value::Null;
        doc["orderStepsStatus"] = json!("unsupported");
        assert!(bind(doc.clone()).is_ok());
        doc["orderStepsStatus"] = json!("previousAcceptanceRemoved");
        doc["status"] = json!("previousAcceptanceRemoved");
        doc["assetEffect"] = Value::Null;
        assert!(bind(doc.clone()).is_ok());
        doc["orderSteps"] = steps;
        assert!(bind(doc).is_err());
    }

    #[test]
    fn cancellation_payment_uses_the_original_order_and_current_acceptance() {
        let h = Hash64::from_u64_word;
        let key=kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1(&h(3));
        let doc=json!({"kind":kaspa_rpc_core::market_action::VIEW,"tip":h(1),"status":"selected","importEpoch":"3",
            "virtualGeneration":"6","transaction":h(2),"accepting":h(5),"acceptingDaa":"9","model":h(6),"signer":h(4),
            "before":{"root":h(7)},"after":{"root":h(8)},"assetEffect":{"cancelledOrderId":h(3),"refundSompi":"2000"},
            "cancelledOrderRefund":{"orderId":h(3),"event":h(2),"cause":"cancelled","recipient":h(4),"allocationBlock":h(5),
                "model":h(6),"beforeRoot":h(7),"allocationRoot":h(8),"allocationDaa":"9","payoutKey":key,"sompi":"2000",
                "progress":{"kind":kaspa_rpc_core::market_action::refund::payment::PAYMENT_VIEW,
                    "tip":h(1),"importEpoch":"3","virtualGeneration":"6","transaction":h(3),"payoutKey":key,
                    "recipient":h(4),"sompi":"2000","status":"coinbaseQueue","credit":null}}});
        let check=|v|bind_publication(v,h(1),Some(3),Some(6),false);
        assert!(check(doc.clone()).is_ok());
        for kind in [kaspa_rpc_core::market_action::ORDERED_VIEW, kaspa_rpc_core::market_action::TARGET_VIEW,
            kaspa_rpc_core::market_action::REFUND_WRITERS_VIEW, kaspa_rpc_core::market_action::WINDOW_WRITERS_VIEW] {
            let mut ordered = doc.clone();
            ordered["kind"] = json!(kind);
            ordered["nonceConsumedByOriginal"] = json!(true);
            assert!(check(ordered.clone()).is_ok());
            ordered["nonceConsumedByOriginal"] = json!(false);
            assert!(check(ordered).is_err());
        }
        for k in ["event","allocationRoot","beforeRoot","allocationDaa","recipient","payoutKey","sompi"] {
            let mut changed=doc.clone();
            changed["cancelledOrderRefund"][k]=Value::Null;
            assert!(check(changed).is_err());
        }
        let mut wrong=doc;
        wrong["cancelledOrderRefund"]["progress"]["transaction"]=json!(h(2));
        assert!(check(wrong).is_err());
    }

    #[test]
    fn refund_credit_cannot_move_between_publications_or_survive_a_withdrawal() {
        let h = Hash64::from_u64_word;
        let doc = json!({"kind":kaspa_rpc_core::market_action::refund::VIEW, "tip":h(1), "status":"selected",
            "nonceConsumedByOriginal":false,"transaction":h(2),"importEpoch":"3","virtualGeneration":"6",
            "fundedRefund":{"transaction":h(2),"payoutKey":h(3),"recipient":h(4),"sompi":"9007199254741000"},
            "refundProgress":{"kind":kaspa_rpc_core::market_action::refund::payment::PAYMENT_VIEW,
                "tip":h(1),"importEpoch":"3","virtualGeneration":"6","transaction":h(2),"payoutKey":h(3),
                "recipient":h(4),"sompi":"9007199254741000","status":"credited","credit":{
                    "transactionId":h(5),"index":1,"accepting":h(6),"paymentBlock":h(7),"utxoDaa":"9007199254740994"}}});
        let read = |v|bind_publication(v,h(1),Some(3),Some(6),false);
        assert_eq!(serde_json::from_str::<Value>(&read(doc.clone()).unwrap()).unwrap(),doc);
        let mut partial = doc.clone();
        partial["kind"] = json!(kaspa_rpc_core::market_action::TARGET_VIEW);
        assert!(read(partial.clone()).is_ok());
        partial["kind"] = json!(kaspa_rpc_core::market_action::REFUND_WRITERS_VIEW);
        assert!(read(partial.clone()).is_ok());
        partial["kind"] = json!(kaspa_rpc_core::market_action::WINDOW_WRITERS_VIEW);
        assert!(read(partial.clone()).is_ok());
        partial["nonceConsumedByOriginal"] = json!(true);
        assert!(read(partial).is_err());
        for field in ["tip","transaction","payoutKey","recipient","sompi","importEpoch","virtualGeneration","credit"] {
            let mut changed=doc.clone();
            changed["refundProgress"][field]=Value::Null;
            assert!(read(changed).is_err());
        }
        let mut removed=doc;
        removed["status"]=json!("previousAcceptanceRemoved");
        assert!(read(removed.clone()).is_err());
        removed["refundProgress"]=Value::Null;
        removed["fundedRefund"]=Value::Null;
        assert!(read(removed).is_ok());
    }

    #[test]
    fn receipt_reread_needs_same_tip_epoch_and_exact_generation_even_on_withdrawal() {
        let tip = Hash64::from_u64_word(2);
        let doc = json!({"tip":tip,"importEpoch":"2","virtualGeneration":u64::MAX.to_string(),"status":"previousAcceptanceRemoved"});
        let recheck = |doc, epoch, generation, payout| bind_publication(doc, tip, epoch, generation, payout);
        assert!(recheck(doc.clone(), Some(2), Some(u64::MAX), false).is_ok());
        assert!(recheck(doc.clone(), Some(2), None, false).is_err());
        assert!(recheck(doc.clone(), Some(3), Some(u64::MAX), false).is_err());
        assert!(recheck(doc.clone(), Some(2), Some(u64::MAX - 1), false).is_err());
        assert!(recheck(doc, Some(2), Some(u64::MAX - 1), true).is_err());
        let p2 = json!({"tip":tip,"importEpoch":"2","status":"pending","protectedPaymentReceipt":null});
        assert!(recheck(p2.clone(), Some(2), None, true).is_err());
        assert!(recheck(p2.clone(), Some(2), Some(9), false).is_err());
        let result: Value = serde_json::from_str(&recheck(p2, Some(2), Some(9), true).unwrap()).unwrap();
        assert_eq!(result["virtualGeneration"], "9");
        assert!(result["protectedPaymentReceipt"].is_null());
    }
}
