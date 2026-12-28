//! Local-only attribution of a cancellation observed by the native reader.
//! The chain pins a particular accepting block, not merely an order or a
//! nonce. A different acceptance needs a fresh review of the signed packet.
use super::{Hash64, OrderContract, OrderUpdate, Value, credits};
use kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1;
use serde::{Deserialize, Serialize};
use serde_json::json;

const INVALID: &str = "invalid local signed cancellation checkpoint";
const CONFLICT: &str = "selected cancellation differs from its original allocation";
pub(super) const PREFIX: &str = r#"{"kind":"moe3-cancellation-checkpoint-v1","#;
const KIND: &str = "moe3-cancellation-checkpoint-v1";
const LIMIT: usize = 128 * 1024;
type Check<T> = Result<T, &'static str>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Link {
    slot: String,
    order_id: Hash64,
    transaction: Hash64,
    signer: Hash64,
    model: Hash64,
    accepting: Hash64,
    source: Hash64,
    source_index: u32,
    signed_hash: Hash64,
    refund_sompi: String,
    payout_key: Hash64,
    before_root: Hash64,
    allocation_root: Hash64,
    external_withdrawal_authorized: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pin {
    kind: String,
    link: Link,
    // Only the two existing order cursor formats are permitted here.
    cursor: Option<String>,
    check: Hash64,
}

impl Link {
    fn scope(&self) -> Check<(Hash64, Option<Hash64>)> {
        if self.external_withdrawal_authorized || self.source_index == 0 || self.source == self.accepting
            || self.before_root == self.allocation_root || self.order_id == self.transaction
            || self.payout_key != palw_model_refund_payout_key_v1(&self.order_id)
            || self.refund_sompi.parse::<u64>().ok().is_none_or(|n| n == 0 || n.to_string() != self.refund_sompi)
            || [self.order_id, self.transaction, self.signer, self.model, self.accepting, self.source, self.signed_hash,
                self.before_root, self.allocation_root].contains(&Hash64::default())
        {
            return Err(INVALID);
        }
        match self.slot.as_str() {
            "orderRefund" => Ok((self.order_id, None)),
            "replacedOrderRefund" => Ok((self.transaction, Some(self.order_id))),
            _ => Err(INVALID),
        }
    }

    fn encode(&self, contract: &OrderContract, cursor: Option<&str>) -> Check<String> {
        // A checksum for the trusted local import, never authentication of
        // a checkpoint supplied by a remote node. Bind the full rules.
        let check = credits::fingerprint(b"MISAKA/order-cancel/cursor/v1", (contract.encode()?, self, cursor))?;
        let pin = Pin { kind: KIND.into(), link: self.clone(), cursor: cursor.map(str::to_owned), check };
        let raw = serde_json::to_string(&pin).map_err(|_| INVALID)?;
        if raw.len() > LIMIT { return Err(INVALID); }
        Ok(raw)
    }

    pub(super) fn open(
        raw: &str, contract: &OrderContract, order: Hash64, replaced: Option<Hash64>,
    ) -> Check<(Self, Option<String>)> {
        if raw.len() > LIMIT { return Err(INVALID); }
        let pin: Pin = serde_json::from_str(raw).map_err(|_| INVALID)?;
        if pin.kind != KIND || pin.check == Hash64::default() || pin.link.scope()? != (order, replaced)
            || pin.link.encode(contract, pin.cursor.as_deref())? != raw
        {
            return Err(INVALID);
        }
        Ok((pin.link, pin.cursor))
    }

    // The caller already validated the paired projections and the origin's
    // committed roots. This check joins them to one original, without using
    // the current queue or output as a substitute for the cancellation.
    fn status(&self, result: &Value) -> Check<&'static str> {
        let (_, replaced) = self.scope()?;
        let primary = &result["settlement"];
        let old = if replaced.is_some() { &result["replacedSettlement"] } else { primary };
        let row = &old["latest"]["row"];
        let due = &result[self.slot.as_str()];
        if row["status"] != "cancelled" || old["generation"].is_null() {
            return Ok("unobserved");
        }
        if row["cancelTransaction"] != json!(self.transaction) {
            return Ok("differentCancellation");
        }
        if row["cancelBlock"] != json!(self.accepting) {
            return Ok("differentAcceptance");
        }
        if due["sompi"].is_null() { return Ok("unobserved"); }
        let mismatched = |r: &Value| r["buy"] == false
            || r.get("owner").is_some_and(|v| v != &json!(self.signer))
            || r.get("model").is_some_and(|v| v != &json!(self.model));
        if old["order"] != json!(self.order_id) || row["orderId"] != old["order"] || mismatched(row)
            || due["cause"] != "cancelled" || due["orderId"] != old["order"]
            || due["event"] != row["cancelTransaction"] || due["allocationBlock"] != row["cancelBlock"]
            || due["recipient"] != json!(self.signer) || due["model"] != json!(self.model)
            || due["beforeRoot"] != json!(self.before_root) || due["allocationRoot"] != json!(self.allocation_root)
            || due["payoutKey"] != json!(self.payout_key) || due["sompi"] != self.refund_sompi
        {
            return Err(CONFLICT);
        }
        if replaced.is_some() {
            let new = &primary["latest"]["row"];
            if new.is_null() || new["status"] == "not-found" { return Ok("unobserved"); }
            if primary["order"] != json!(self.transaction) || new["orderId"] != primary["order"] || mismatched(new)
                || primary["tip"] != old["tip"] || primary["generation"] != old["generation"]
            {
                return Err(CONFLICT);
            }
        }
        Ok("matched")
    }

    pub(super) fn attach(&self, contract: &OrderContract, result: &mut Value, publication_known: bool) -> Check<()> {
        let status = if publication_known { self.status(result)? } else { "unobserved" };
        result["signedCancellationStatus"] = json!(status);
        result["signedCancellationRefund"] = if status == "matched" { json!(self) } else { Value::Null };
        // Do not attach a second payment. Preserve the original link, even
        // after removal, so a later re-selection can be checked independently.
        for key in ["nextCheckpoint", "nextPaymentCheckpoint"] {
            if let Some(raw) = result[key].as_str() {
                result[key] = json!(self.encode(contract, Some(raw))?);
            }
        }
        Ok(())
    }
}

impl OrderUpdate {
    /// Export only after native signature, body, source location and selected
    /// order verification. The returned string is local storage, not an RPC
    /// response to trust, nor a replacement for the signed packet.
    pub fn cancellation_checkpoint(contract: &OrderContract, receipt: &Value) -> Check<String> {
        let link: Link = serde_json::from_value(receipt["signedCancellationRefund"].clone()).map_err(|_| INVALID)?;
        let at = &receipt["selectedAcceptance"];
        let rules: Value = serde_json::from_str(&contract.encode()?).map_err(|_| INVALID)?;
        let observed = &receipt["observed"];
        let counter = |v: &Value| v.as_str().is_some_and(|s| s.parse::<u64>().is_ok_and(|n| n.to_string() == s));
        if receipt["network"] != rules["network"] || receipt["genesis"] != rules["genesis"]
            || !counter(&observed["importEpoch"]) || !counter(&observed["virtualGeneration"])
            || !observed["tip"].is_string() || receipt["history"]["through"] != observed["tip"]
            || receipt["readOnly"] != true || receipt["resendAuthorized"] != false
        {
            return Err(INVALID);
        }
        let (_, replaced) = link.scope()?;
        for doc in std::iter::once(&receipt["settlement"]).chain(replaced.map(|_| &receipt["replacedSettlement"])) {
            if doc["tip"] != observed["tip"] || doc["generation"] != observed["virtualGeneration"]
                || ["network","genesis","profileId","consensusParamsId","consensusScheduleId"].iter().any(|k| doc[*k] != rules[*k])
            {
                return Err(INVALID);
            }
        }
        if receipt["txid"] != json!(link.transaction) || receipt["signedHash"] != json!(link.signed_hash)
            || at["accepting"] != json!(link.accepting) || at["source"] != json!(link.source)
            || at["sourceIndex"] != json!(link.source_index) || receipt["history"]["complete"] != true
            || !matches!(receipt["acceptanceComparison"]["status"].as_str(),
                Some("noPriorObservation" | "newlySelected" | "unchanged" | "reaccepted"))
            || link.status(receipt)? != "matched"
        {
            return Err(INVALID);
        }
        link.encode(contract, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{Hash, network::{NetworkId, NetworkType}};

    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

    fn contract() -> OrderContract {
        let book = json!({"activation_daa":10,"max_step_ms":500,"lot_atoms":1,"max_tick":150,"max_orders":8,
            "max_lots":50,"mdc":null,"listing":{"reference":100,"low":95,"high":105,"max_matches":4}});
        let raw = json!({"kind":"moe3-order-contract-v1","network":"devnet","genesis":h(1),
            "consensusParamsId":Hash::from_u64_word(2),"consensusScheduleId":Hash::from_u64_word(3),"profileId":h(4),
            "activationDaa":"10","bookJson":book.to_string(),"burnOnly":true});
        OrderContract::from_trusted_json(&raw.to_string(), NetworkId::new(NetworkType::Devnet)).unwrap()
    }

    fn receipt() -> Value {
        let key = palw_model_refund_payout_key_v1(&h(5));
        let row = json!({"status":"cancelled","block":h(8),"cancelBlock":h(8),"cancelTransaction":h(6),
            "orderId":h(5),"remainingLots":"0","heldSompi":"0","heldAtoms":"0","feeSompi":"0","releasedSompi":null,
            "releasedAtoms":null,"unfilledLots":null,"expiresMs":null,"deadlineDaa":null,"settlement":"settled"});
        let point = json!({"block":h(16),"root":h(17),"daa":"20","elapsedMs":"1000","row":row});
        let doc = json!({"kind":"moe3-order-settlement-v1","version":1,"network":"devnet","genesis":h(1),
            "consensusParamsId":Hash::from_u64_word(2),"consensusScheduleId":Hash::from_u64_word(3),"profileId":h(4),
            "order":h(5),"tip":h(16),"daa":"20","externalWithdrawalAuthorized":false,"previousAnchor":null,
            "latest":point,"safe":{"block":h(16),"root":h(17)},"settled":point,"comparison":null,"generation":"7","status":"settled"});
        let link = json!({"slot":"orderRefund","orderId":h(5),"transaction":h(6),"signer":h(7),"model":h(9),
            "accepting":h(8),"source":h(10),"sourceIndex":2,"signedHash":h(11),"refundSompi":"10000","payoutKey":key,
            "beforeRoot":h(12),"allocationRoot":h(13),"externalWithdrawalAuthorized":false});
        let due = json!({"orderId":h(5),"event":h(6),"recipient":h(7),"model":h(9),"cause":"cancelled",
            "allocationBlock":h(8),"beforeRoot":h(12),"allocationRoot":h(13),"payoutKey":key,"sompi":"10000","progress":null});
        json!({"settlement":doc,"orderRefund":due,"txid":h(6),"signedHash":h(11),"history":{"complete":true,"through":h(16)},
            "network":"devnet","genesis":h(1),"readOnly":true,"resendAuthorized":false,
            "observed":{"tip":h(16),"importEpoch":"3","virtualGeneration":"7"},
            "selectedAcceptance":{"accepting":h(8),"source":h(10),"sourceIndex":2},
            "acceptanceComparison":{"status":"reaccepted"},"signedCancellationRefund":link})
    }

    #[test]
    fn cancellation_pin_survives_both_cursors_without_a_second_credit() {
        let rules = contract();
        let original = receipt();
        let pin = OrderUpdate::cancellation_checkpoint(&rules, &original).unwrap();
        let parse = |raw: &str| OrderUpdate::parse(NetworkId::new(NetworkType::Devnet), &rules.encode().unwrap(),
            &h(5).to_string(), None, Some(raw)).unwrap();
        let update = parse(&pin);
        assert!(update.saved.is_none() && update.prior_credits.is_none());
        let settlement = Some(original["settlement"].clone());
        let strict: Value = serde_json::from_str(&update.finish(h(16), settlement.clone(), None).unwrap()).unwrap();
        assert_eq!(strict["signedCancellationStatus"], "unobserved");
        assert!(parse(strict["nextCheckpoint"].as_str().unwrap()).cancellation.is_some());
        let raw = update.finish_orders(h(16), settlement, None).unwrap();
        let read = |progress: Value| {
            let mut report: Value = serde_json::from_str(&raw).unwrap();
            report["orderRefund"] = original["orderRefund"].clone();
            report["orderRefund"]["progress"] = progress;
            credits::attach(&mut report, None, Some(3)).unwrap();
            update.cancellation.as_ref().unwrap().attach(&rules, &mut report, true).unwrap();
            report
        };
        let partial = read(Value::Null);
        assert_eq!(partial["signedCancellationRefund"], original["signedCancellationRefund"]);
        assert!(partial["nextPaymentCheckpoint"].is_null());
        assert_eq!(partial["paymentComparison"]["complete"], false);
        let paid = read(json!({"transaction":h(5),"recipient":h(7),"sompi":"10000","payoutKey":original["orderRefund"]["payoutKey"],
            "tip":h(16),"importEpoch":"3","virtualGeneration":"7","queueBlock":h(8),"queueRoot":h(13),"status":"credited",
            "credit":{"transactionId":h(18),"index":0,"paymentBlock":h(19),"accepting":h(20),"utxoDaa":"19"}}));
        assert_eq!(paid["paymentComparison"]["currentDistinct"], "1");
        let next = parse(paid["nextPaymentCheckpoint"].as_str().unwrap());
        assert!(next.cancellation.is_some() && next.saved.is_some());
        let (again, _) = super::super::compare_order_credits(&paid, next.prior_credits.as_ref(), Some(3), true).unwrap();
        assert_eq!(again["matched"], "1");
        assert_eq!(again["currentDistinct"], "1");
    }

    #[test]
    fn cancellation_link_cannot_move_to_a_new_event_block_or_allocation() {
        let original = receipt();
        let link: Link = serde_json::from_value(original["signedCancellationRefund"].clone()).unwrap();
        for (path, status) in [("/settlement/latest/row/cancelTransaction", "differentCancellation"),
            ("/settlement/latest/row/cancelBlock", "differentAcceptance")] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = json!(h(31));
            link.attach(&contract(), &mut changed, true).unwrap();
            assert_eq!(changed["signedCancellationStatus"], status);
            assert!(changed["signedCancellationRefund"].is_null());
        }
        for k in ["event","orderId","recipient","model","allocationBlock","beforeRoot","allocationRoot","payoutKey","sompi"] {
            let mut changed = original.clone();
            changed["orderRefund"][k] = json!(h(31));
            assert!(link.status(&changed).is_err(), "{k}");
        }
        let mut legacy = original.clone();
        link.attach(&contract(), &mut legacy, false).unwrap();
        assert_eq!(legacy["signedCancellationStatus"], "unobserved");
        assert!(legacy["signedCancellationRefund"].is_null());
        for path in ["/observed/importEpoch", "/observed/virtualGeneration", "/history/through", "/network", "/genesis",
            "/settlement/profileId", "/settlement/consensusParamsId", "/settlement/consensusScheduleId", "/resendAuthorized"] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = Value::Null;
            assert!(OrderUpdate::cancellation_checkpoint(&contract(), &changed).is_err(), "{path}");
        }
        let mut missing = original.clone();
        missing["orderRefund"] = Value::Null;
        assert_eq!(link.status(&missing), Ok("unobserved"));
        assert_eq!(link.status(&original), Ok("matched"));
    }

    #[test]
    fn replacement_pin_rejects_swapped_orders_and_modified_original() {
        let mut r = receipt();
        r["signedCancellationRefund"]["slot"] = json!("replacedOrderRefund");
        r["replacedSettlement"] = r["settlement"].take();
        r["replacedOrderRefund"] = r["orderRefund"].take();
        r["settlement"] = r["replacedSettlement"].clone();
        r["settlement"]["order"] = json!(h(6));
        r["settlement"]["latest"] = json!({"row":{"orderId":h(6),"owner":h(7),"model":h(9),"buy":true,"status":"open"}});
        let rules = contract();
        let raw = OrderUpdate::cancellation_checkpoint(&rules, &r).unwrap();
        let (link, _) = Link::open(&raw, &rules, h(6), Some(h(5))).unwrap();
        assert!(Link::open(&raw, &rules, h(5), Some(h(6))).is_err());
        assert!(Link::open(&raw, &rules, h(6), None).is_err());
        assert!(Link::open(&raw.replace(&h(11).to_string(), &h(23).to_string()), &rules, h(6), Some(h(5))).is_err());
        r["settlement"]["latest"] = Value::Null;
        assert_eq!(link.status(&r), Ok("unobserved"));
    }
}
