//! Local comparison only. These receipts never enter a balance, a request
//! to a peer, a signature decision or the consensus order snapshot.
use super::{Hash64, Value, parse_id};
use kaspa_consensus_core::palw_market_observation_v1::OrderCheckpoint;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const MAX_OUTPUTS: usize = 131; // Two orders, 64 fills and a refund each, plus a non-consuming funded bid.
const KIND: &str = "moe3-payment-checkpoint-v1";
type Check<T> = Result<T, &'static str>;
const BAD: &str = "inconsistent selected market credit";
const INVALID: &str = "invalid local market payment checkpoint";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Credit {
    transaction_id: Hash64,
    index: u32,
    payment_block: Hash64,
    accepting: Hash64,
    // Bind the allocation, recipient, amount, complete distribution and
    // queue context, without retaining amounts or full settlement rows.
    source: Hash64,
}

impl Credit {
    fn outpoint(&self) -> (Hash64, u32) {
        (self.transaction_id, self.index)
    }
    fn reference(&self) -> Value {
        json!({"transactionId":self.transaction_id,"index":self.index,"paymentBlock":self.payment_block,"accepting":self.accepting})
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct CreditHistory(Vec<Credit>);

pub(super) fn fingerprint(domain: &[u8], data: impl Serialize) -> Check<Hash64> {
    Ok(kaspa_hashes::blake2b_512_keyed(domain, &serde_json::to_vec(&data).map_err(|_| BAD)?))
}
fn hash(value: &Value) -> Check<Hash64> {
    value.as_str().and_then(parse_id).ok_or(BAD)
}

impl CreditHistory {
    pub fn validate(&self) -> Check<()> {
        let zero = Hash64::default();
        let mut sources = BTreeSet::new();
        if self.0.len() > MAX_OUTPUTS
            || self.0.windows(2).any(|w| w[0].outpoint() >= w[1].outpoint())
            || self.0.iter().any(|p| {
                [p.transaction_id, p.payment_block, p.accepting, p.source].contains(&zero)
                    || p.payment_block == p.accepting
                    || !sources.insert(p.source)
            })
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    kind: String,
    checkpoint: OrderCheckpoint,
    credits: CreditHistory,
    check: Hash64,
}

fn encode(checkpoint: OrderCheckpoint, credits: CreditHistory) -> Check<String> {
    credits.validate()?;
    let check = fingerprint(b"MISAKA/order-payments/cursor/v1", (checkpoint, &credits))?;
    serde_json::to_string(&Saved { kind: KIND.into(), checkpoint, credits, check }).map_err(|_| INVALID)
}

pub(super) fn decode(raw: &str) -> Check<(OrderCheckpoint, Option<CreditHistory>)> {
    if let Some(point) = super::decode_checkpoint(raw) {
        return Ok((point, None));
    }
    if raw.len() > 128 * 1024 {
        return Err(INVALID);
    }
    let pin: Saved = serde_json::from_str(raw).map_err(|_| INVALID)?;
    if pin.kind != KIND || encode(pin.checkpoint, pin.credits.clone())? != raw {
        return Err(INVALID);
    }
    Ok((pin.checkpoint, Some(pin.credits)))
}

struct Reading {
    outputs: BTreeMap<(Hash64, u32), Credit>,
    // A native key is scoped to its allocation block. Consulted for
    // non-credited obligations too, so conflicting queue states cannot
    // be hidden by displaying just one side of a replacement.
    obligations: BTreeMap<(Hash64, Hash64), (Hash64, BTreeSet<Hash64>)>,
    complete: bool,
}

impl Reading {
    fn add(&mut self, due: &Value, p: &Value, order: Hash64, block: Hash64, doc: &Value, epoch: Option<u64>) -> Check<()> {
        if p.is_null() {
            self.complete = false;
            return Ok(());
        }
        if hash(&p["transaction"])? != order
            || p["tip"] != doc["tip"]
            || p["virtualGeneration"] != doc["generation"]
            || epoch.is_none_or(|e| p["importEpoch"] != e.to_string())
            || ["payoutKey", "recipient", "sompi"].iter().any(|&k| p[k] != due[k])
        {
            return Err(BAD);
        }
        let key = hash(&p["payoutKey"])?;
        let source = fingerprint(
            b"MISAKA/order-payments/source/v1",
            (
                block,
                key,
                hash(&p["recipient"])?,
                &p["sompi"],
                &due["event"],
                &due["model"],
                &due["leg"],
                (&due["members"], &due["basis"], &due["ownerFeeSompi"]),
                &due["sequence"],
                &due["moveIndex"],
                &due["cause"],
                &due["beforeRoot"],
                (&due["allocationRoot"], &due["allocationDaa"], &due["stage"]),
                &due["root"],
                hash(&p["queueBlock"])?,
                hash(&p["queueRoot"])?,
            ),
        )?;
        let evidence = fingerprint(b"MISAKA/order-payments/resolution/v1", (source, &p["status"], &p["credit"]))?;
        let (prior, orders) = self.obligations.entry((block, key)).or_insert_with(|| (evidence, BTreeSet::new()));
        if *prior != evidence || !orders.insert(order) {
            return Err(BAD);
        }
        if orders.len() > 1 {
            let members = due["members"].as_array().ok_or(BAD)?;
            if !orders.iter().all(|id| members.iter().any(|m| m["orderId"] == json!(id))) {
                return Err(BAD);
            }
        }
        let c = &p["credit"];
        match p["status"].as_str() {
            Some("credited") => {}
            Some("deferred" | "coinbaseQueue" | "awaitingAcceptance") if c.is_null() => return Ok(()),
            Some("ambiguousOutput") if c.is_null() => {
                self.complete = false;
                return Ok(());
            }
            _ => return Err(BAD),
        }
        let entry = Credit {
            transaction_id: hash(&c["transactionId"])?,
            index: c["index"].as_u64().and_then(|n| u32::try_from(n).ok()).ok_or(BAD)?,
            payment_block: hash(&c["paymentBlock"])?,
            accepting: hash(&c["accepting"])?,
            source: fingerprint(b"MISAKA/order-payments/credit/v1", (source, &c["utxoDaa"]))?,
        };
        if let Some(old) = self.outputs.get(&entry.outpoint()) {
            if old != &entry || orders.len() < 2 {
                return Err(BAD);
            }
        } else {
            self.outputs.insert(entry.outpoint(), entry);
        }
        Ok(())
    }

    fn order(&mut self, doc: &Value, refund: &Value, trades: &Value, epoch: Option<u64>) -> Check<()> {
        let order = hash(&doc["order"])?;
        let row = &doc["latest"]["row"];
        let nonzero = |field: &str| row[field].as_str().is_some_and(|s| s != "0");
        let trade_due = row["buy"] == false && nonzero("filledLots")
            || row["buy"] == true
                && row["fills"].is_array()
                && (row["status"] == "self-match-prevented" || nonzero("priceImprovementSompi"));
        let refund_due = row["buy"] != false
            && (matches!(row["status"].as_str(), Some("cancelled" | "expired"))
                || row["status"] == "closed" && nonzero("releasedSompi"));
        if doc["latest"].is_null()
            || doc["generation"].is_null()
            || row["fillsTruncated"] == true
            || trade_due && trades.is_null()
            || refund_due && refund.is_null()
        {
            self.complete = false;
        }
        if !refund.is_null() {
            if hash(&refund["orderId"])? != order {
                return Err(BAD);
            }
            if refund["progress"].is_null() {
                self.complete = false;
            } else {
                self.add(refund, &refund["progress"], order, hash(&refund["allocationBlock"])?, doc, epoch)?;
            }
        }
        if !trades.is_null() {
            if hash(&trades["orderId"])? != order
                || trades["tip"] != doc["tip"]
                || trades["importEpoch"] != json!(epoch.map(|n| n.to_string()))
                || trades["virtualGeneration"] != doc["generation"]
            {
                return Err(BAD);
            }
            let payments = trades["payments"].as_array().ok_or(BAD)?;
            let missing = trades["unobserved"].as_array().ok_or(BAD)?;
            if payments.len() > 64 || missing.len() > 64 || payments.is_empty() && missing.is_empty() {
                return Err(BAD);
            }
            if !covered_seller_events(row, payments, missing)? || !missing.is_empty() {
                self.complete = false;
            }
            for due in payments {
                if hash(&due["orderId"])? != order {
                    return Err(BAD);
                }
                self.add(due, &due["progress"], order, hash(&due["allocationBlock"])?, doc, epoch)?;
            }
        }
        Ok(())
    }
}

// A seller may fill against several takers in one block. Count each
// (block, taker, rank) once, including takers with several maker legs.
// An omitted or unavailable event must not advance the payment cursor.
fn covered_seller_events(row: &Value, payments: &[Value], missing: &[Value]) -> Check<bool> {
    if row["buy"] != false || row["fillsTruncated"] == true { return Ok(true); }
    let Some(fills) = row["fills"].as_array() else { return Ok(true) };
    let sequence = |v: &Value| v.as_str().and_then(|s| s.parse::<u64>().ok().filter(|n| n.to_string() == s)).ok_or(BAD);
    let mut expected = BTreeSet::new();
    for fill in fills {
        expected.insert((hash(&fill["block"])?, hash(&fill["taker"])?, sequence(&fill["tradeSequence"])?));
    }
    for due in payments {
        if !expected.remove(&(hash(&due["allocationBlock"])?, hash(&due["event"])?, sequence(&due["sequence"])?)) {
            return Err(BAD);
        }
    }
    for gap in missing {
        if ["allocationBlock", "event", "sequence"].iter().any(|k| gap.get(*k).is_some()) {
            if !gap["block"].is_null()
                || !expected.remove(&(hash(&gap["allocationBlock"])?, hash(&gap["event"])?, sequence(&gap["sequence"])?))
            {
                return Err(BAD);
            }
        } else if !gap["block"].is_null() && payments.iter().any(|p| p["allocationBlock"] == gap["block"]) {
            return Err(BAD);
        }
    }
    Ok(expected.is_empty())
}

/// Only call this on the internally verified settlement and progress
/// documents. An incomplete observation cannot replace retained evidence.
pub fn compare_order_credits(
    result: &Value,
    previous: Option<&CreditHistory>,
    epoch: Option<u64>,
    can_advance: bool,
) -> Check<(Value, Option<CreditHistory>)> {
    if let Some(old) = previous {
        old.validate()?;
    }
    let mut read = Reading { outputs: BTreeMap::new(), obligations: BTreeMap::new(), complete: can_advance && epoch.is_some() };
    let doc = &result["settlement"];
    read.order(doc, &result["orderRefund"], &result["orderPayments"], epoch)?;
    if !result["replacedSettlement"].is_null() {
        read.order(&result["replacedSettlement"], &result["replacedOrderRefund"], &result["replacedOrderPayments"], epoch)?;
    } else if !result["replacedOrderRefund"].is_null() || !result["replacedOrderPayments"].is_null() {
        return Err(BAD);
    }
    let funded = &result["orderObservation"]["fundedRefund"];
    if !funded.is_null() {
        let id = hash(&funded["transaction"])?;
        if id != hash(&doc["order"])? || result["txid"] != funded["transaction"] {
            return Err(BAD);
        }
        read.add(funded, &result["refundProgress"], id, hash(&funded["accepting"])?, doc, epoch)?;
    } else if !result["refundProgress"].is_null() {
        return Err(BAD);
    }
    let current = CreditHistory(read.outputs.into_values().collect());
    current.validate()?;
    let mut lost = Vec::new();
    let matched = previous.map(|rows| {
        for old in &rows.0 {
            if !current.0.contains(old) {
                lost.push(old.reference());
            }
        }
        (rows.0.len() - lost.len()).to_string()
    });
    let report = json!({"kind":"moe3-credit-comparison-v1","previousKnown":previous.is_some(),"complete":read.complete,
        "matched":matched,"previousUnconfirmed":lost,"currentDistinct":current.0.len().to_string(),"externalWithdrawalAuthorized":false});
    Ok((report, read.complete.then_some(current)))
}

pub(super) fn attach(result: &mut Value, previous: Option<&CreditHistory>, epoch: Option<u64>) -> Check<()> {
    let next = result["nextCheckpoint"].as_str().map(|v| super::decode_checkpoint(v).ok_or(INVALID)).transpose()?;
    let (report, credits) = compare_order_credits(result, previous, epoch, next.is_some())?;
    let saved = next.zip(credits).map(|(point, rows)| encode(point, rows)).transpose()?;
    result["paymentComparison"] = report;
    result["nextPaymentCheckpoint"] = json!(saved);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn pair() -> Value {
        let read = |order: Hash64| {
            let p = json!({"status":"credited","transaction":order,"tip":h(3),"importEpoch":"7","virtualGeneration":"9",
                "payoutKey":h(5),"recipient":h(6),"sompi":"9007199254740993","queueBlock":h(8),"queueRoot":h(9),
                "credit":{"transactionId":h(10),"index":2,"paymentBlock":h(11),"accepting":h(12),"utxoDaa":"90"}});
            let d = json!({"orderId":order,"tip":h(3),"importEpoch":"7","virtualGeneration":"9","unobserved":[],"payments":[{
                "orderId":order,"allocationBlock":h(4),"payoutKey":h(5),"recipient":h(6),"sompi":"9007199254740993",
                "members":[{"orderId":h(1),"sompi":"1"},{"orderId":h(2),"sompi":"9007199254740992"}],
                "orderNetSompi":if order==h(1){"1"}else{"9007199254740992"},"progress":p}]});
            (json!({"order":order,"tip":h(3),"generation":"9","latest":{"row":{}}}), d)
        };
        let (a, b) = read(h(1));
        let (c, d) = read(h(2));
        let point: OrderCheckpoint =
            serde_json::from_value(json!({"anchor":[h(3),h(22)],"scope":h(23),"primary":h(24),"replaced":h(25)})).unwrap();
        json!({"settlement":a,"orderPayments":b,"replacedSettlement":c,"replacedOrderPayments":d,
            "nextCheckpoint":serde_json::to_string(&point).unwrap()})
    }

    #[test]
    fn partial_seller_events_preserve_the_previous_comparison_and_match_again_after_recovery() {
        let mut full = pair();
        for name in ["settlement", "replacedSettlement"] {
            full[name]["latest"]["row"] = json!({"buy":false,"filledLots":"2","fills":[
                {"block":h(4),"taker":h(20),"tradeSequence":"7"},
                {"block":h(4),"taker":h(21),"tradeSequence":"8"}]});
        }
        for name in ["orderPayments", "replacedOrderPayments"] {
            let mut a = full[name]["payments"][0].clone();
            a["event"] = json!(h(20));
            a["sequence"] = json!("7");
            let mut b = a.clone();
            b["event"] = json!(h(21));
            b["sequence"] = json!("8");
            b["payoutKey"] = json!(h(22));
            b["progress"]["payoutKey"] = json!(h(22));
            b["progress"]["credit"]["index"] = json!(3);
            full[name]["payments"] = json!([a,b]);
        }
        attach(&mut full,None,Some(7)).unwrap();
        let (_, prior) = decode(full["nextPaymentCheckpoint"].as_str().unwrap()).unwrap();
        let mut partial = full.clone();
        for name in ["orderPayments","replacedOrderPayments"] {
            partial[name]["payments"].as_array_mut().unwrap().pop();
            partial[name]["unobserved"] = json!([{"block":null,"reason":"historyUnavailable",
                "allocationBlock":h(4),"event":h(21),"sequence":"8"}]);
        }
        attach(&mut partial,prior.as_ref(),Some(7)).unwrap();
        assert_eq!(partial["paymentComparison"]["complete"],false);
        assert_eq!(partial["paymentComparison"]["matched"],"1");
        assert_eq!(partial["paymentComparison"]["currentDistinct"],"1");
        assert!(partial["nextPaymentCheckpoint"].is_null());
        partial["orderPayments"]["unobserved"] = json!([]);
        partial["replacedOrderPayments"]["unobserved"] = json!([]);
        attach(&mut partial,prior.as_ref(),Some(7)).unwrap();
        assert!(partial["nextPaymentCheckpoint"].is_null());
        partial["orderPayments"]["unobserved"] = json!([{"block":null,"reason":"historyUnavailable",
            "allocationBlock":h(4),"event":h(20),"sequence":"7"}]);
        assert!(attach(&mut partial,prior.as_ref(),Some(7)).is_err());
        attach(&mut full,prior.as_ref(),Some(7)).unwrap();
        assert_eq!(full["paymentComparison"]["matched"],"2");
        assert_eq!(full["paymentComparison"]["complete"],true);
    }

    #[test]
    fn pooled_credit_survives_restart_without_saving_an_amount_or_counting_it_twice() {
        let mut first = pair();
        attach(&mut first, None, Some(7)).unwrap();
        let report = &first["paymentComparison"];
        assert_eq!(report["currentDistinct"], "1");
        assert_eq!(report["previousKnown"], false);
        assert!(report["matched"].is_null());
        let raw = first["nextPaymentCheckpoint"].as_str().unwrap();
        assert!(!raw.contains("9007199254740993"));
        let (point, saved) = decode(raw).unwrap();
        assert_eq!(decode(first["nextCheckpoint"].as_str().unwrap()).unwrap(), (point, None));
        assert!(decode(&raw.replace(&h(12).to_string(), &h(20).to_string())).is_err());
        assert!(decode(&format!(" {raw}")).is_err());
        let mut next = pair();
        attach(&mut next, saved.as_ref(), Some(7)).unwrap();
        assert_eq!(next["paymentComparison"]["matched"], "1");
        for name in ["orderPayments", "replacedOrderPayments"] {
            next[name]["payments"][0]["progress"]["credit"]["accepting"] = json!(h(19));
        }
        attach(&mut next, saved.as_ref(), Some(7)).unwrap();
        let report = &next["paymentComparison"];
        assert_eq!(report["matched"], "0");
        assert_eq!(report["previousUnconfirmed"][0]["accepting"], json!(h(12)));
        assert_eq!(report["currentDistinct"], "1");
    }

    #[test]
    fn a_different_allocation_cannot_reuse_an_outpoint_or_diverge_on_the_same_publication() {
        for key in ["payoutKey", "sompi", "recipient", "allocationBlock", "members", "event", "ownerFeeSompi", "basis"] {
            let mut data = pair();
            let due = &mut data["replacedOrderPayments"]["payments"][0];
            due[key] = json!(h(91));
            if matches!(key, "payoutKey" | "recipient" | "sompi") {
                due["progress"][key] = json!(h(91));
            }
            assert!(attach(&mut data, None, Some(7)).is_err());
        }
        let mut data = pair();
        data["replacedOrderPayments"]["payments"][0]["progress"]["credit"]["index"] = json!(3);
        assert!(attach(&mut data, None, Some(7)).is_err());
        assert!(attach(&mut pair(), None, Some(8)).is_err());
    }

    #[test]
    fn funded_refund_cannot_collide_with_a_replaced_order_or_erase_a_missing_credit() {
        let mut data = pair();
        let mut p = data["orderPayments"]["payments"][0]["progress"].clone();
        p["payoutKey"] = json!(h(30));
        data["orderPayments"] = Value::Null;
        data["txid"] = json!(h(1));
        data["orderObservation"] = json!({"fundedRefund":{"transaction":h(1),"payoutKey":h(30),"accepting":h(31),
            "recipient":h(6),"sompi":"9007199254740993","root":h(32)}});
        data["refundProgress"] = p;
        assert!(attach(&mut data, None, Some(7)).is_err());
        data["refundProgress"]["credit"]["index"] = json!(4);
        attach(&mut data, None, Some(7)).unwrap();
        assert_eq!(data["paymentComparison"]["currentDistinct"], "2");
        let (_, old) = decode(data["nextPaymentCheckpoint"].as_str().unwrap()).unwrap();
        data["refundProgress"] = Value::Null;
        attach(&mut data, old.as_ref(), Some(7)).unwrap();
        assert_eq!(data["paymentComparison"]["matched"], "1");
        assert_eq!(data["paymentComparison"]["previousUnconfirmed"][0]["index"], 4);
        assert!(data["nextPaymentCheckpoint"].is_null());
    }

    #[test]
    fn legacy_omission_of_a_due_distribution_is_not_a_zero_credit_snapshot() {
        for row in [
            json!({"buy":false,"filledLots":"1"}),
            json!({"buy":true,"status":"cancelled"}),
            json!({"buy":true,"status":"closed","releasedSompi":"7"}),
            json!({"buy":true,"fills":[],"priceImprovementSompi":"7"}),
        ] {
            let mut data = pair();
            data["orderPayments"] = Value::Null;
            data["settlement"]["latest"]["row"] = row;
            attach(&mut data, None, Some(7)).unwrap();
            assert_eq!(data["paymentComparison"]["complete"], false);
            assert!(data["nextPaymentCheckpoint"].is_null());
        }
    }

    #[test]
    fn unknown_payment_history_is_never_a_complete_empty_read() {
        let mut data = pair();
        attach(&mut data, None, Some(7)).unwrap();
        let (_, old) = decode(data["nextPaymentCheckpoint"].as_str().unwrap()).unwrap();
        for name in ["orderPayments", "replacedOrderPayments"] {
            data[name]["payments"] = json!([]);
            data[name]["unobserved"] = json!([{"reason":"historyUnavailable","block":null}]);
        }
        attach(&mut data, old.as_ref(), Some(7)).unwrap();
        assert_eq!(data["paymentComparison"]["complete"], false);
        assert!(data["nextPaymentCheckpoint"].is_null());
        assert!(!data["nextCheckpoint"].is_null());
        data["orderPayments"] = Value::Null;
        data["replacedOrderPayments"] = Value::Null;
        attach(&mut data, old.as_ref(), Some(7)).unwrap();
        assert_eq!(data["paymentComparison"]["complete"], true);
        assert_eq!(data["paymentComparison"]["currentDistinct"], "0");
        assert!(decode(data["nextPaymentCheckpoint"].as_str().unwrap()).unwrap().1.unwrap().0.is_empty());
        attach(&mut data, old.as_ref(), None).unwrap();
        assert!(data["nextPaymentCheckpoint"].is_null());
    }
}
