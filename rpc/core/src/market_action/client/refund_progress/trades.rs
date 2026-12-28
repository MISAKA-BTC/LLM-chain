//! Order settlement remains strict. Supplements can be absent on older
//! readers, and a lost queue page never erases the observed obligation.
use super::*;
use crate::market_order::Publication;
use kaspa_consensus_core::palw_market_observation_v1::OrderContract;
use refund::trade;

fn hash(v: &Value) -> RpcResult<Hash64> {
    id(v).map_err(|_| corrupt())
}
fn n(v: &Value) -> RpcResult<u64> {
    v.as_str().and_then(|s| s.parse().ok()).ok_or_else(corrupt)
}

fn work(row: &Value, order: Hash64) -> RpcResult<Vec<Option<Hash64>>> {
    if row["status"] == "closed" && row["buy"] == false && n(&row["filledLots"])? != 0 {
        return Ok(vec![Some(hash(&row["clearing"]["block"])?)]);
    }
    let Some(fills) = row["fills"].as_array() else { return Ok(vec![]) };
    if row["buy"] == true {
        if trade::release(row).is_none() {
            return Ok(vec![]);
        }
        // Without a taker fill (e.g. immediate self-match prevention)
        // locate the first order row, never an arbitrary later maker fill.
        let mut start = None;
        for fill in fills.iter().filter(|v| v["taker"] == json!(order)) {
            let block = hash(&fill["block"])?;
            if start.replace(block).is_some_and(|old| old != block) {
                return Err(corrupt());
            }
        }
        return Ok(vec![start]);
    }
    let mut blocks = Vec::new();
    for fill in fills {
        let at = Some(hash(&fill["block"])?);
        if !blocks.contains(&at) {
            blocks.push(at)
        }
    }
    Ok(blocks)
}

pub(crate) async fn trade_payments(
    client: &(impl RpcApi + ?Sized),
    tip: Hash64,
    doc: &Value,
    publication: &Publication,
    contract: &OrderContract,
) -> RpcResult<Value> {
    let row = &doc["latest"]["row"];
    let order = hash(&doc["order"])?;
    let jobs = work(row, order)?;
    let incomplete = row["buy"] == false && row["fillsTruncated"] == true;
    if jobs.is_empty() && !incomplete {
        return Ok(Value::Null);
    }
    let daa = n(&doc["daa"])?;
    let generation = n(&doc["generation"])?;
    let mut budget = proceeds_review::Budget::default();
    let mut keys = BTreeSet::new();
    let mut payments = Vec::new();
    let mut unknown = Vec::new();
    // Do not present a partial set of seller fills as a full payment.
    if incomplete {
        unknown.push(json!({"block":null,"reason":"incompleteFills"}));
    } else {
        for start in jobs {
            let result = async {
                let epoch = publication.epoch.ok_or_else(missing)?;
                let q = Request { tip, transaction: order, start: start.unwrap_or(tip) };
                let q = if start.is_none() { orders::locate(client, q, daa, epoch, generation, true).await? } else { q };
                proceeds_review::block_payments(client, contract, doc, q, epoch, generation, daa, &mut budget).await
            }
            .await;
            match result {
                Ok(block) => {
                    for due in block.payments {
                        if !keys.insert((hash(&due["allocationBlock"])?, hash(&due["payoutKey"])?)) {
                            return Err(corrupt());
                        }
                        payments.push(due);
                    }
                    unknown.extend(block.unobserved);
                    if block.stop { break; }
                }
                Err(e) => {
                    let Some(reason) = unavailable(&e) else { return Err(e) };
                    if reason == "unsupported" {
                        unknown.push(json!({"block":null,"reason":reason}));
                        break;
                    }
                    unknown.push(json!({"block":start,"reason":reason}));
                }
            }
        }
    }
    let mut result = json!({"kind":"moe3-order-payments-v1","orderId":order,"tip":tip,"virtualGeneration":generation.to_string(),
        "importEpoch":publication.epoch.map(|n|n.to_string()),"payments":payments,"unobserved":unknown,"externalWithdrawalAuthorized":false});
    limit_report(&mut result, 192 * 1024)?;
    Ok(result)
}

// Keep a prefix of whole, independently verified events. Neither a member
// list nor a queue proof may be split to fit in the response. The marker
// keeps this partial report out of the next payment checkpoint.
fn limit_report(result: &mut Value, limit: usize) -> RpcResult<()> {
    let size = result.to_string().len();
    if size <= limit && result["payments"].as_array().is_some_and(|v| v.len() <= 64)
        && result["unobserved"].as_array().is_some_and(|v| v.len() <= 64)
    {
        return Ok(());
    }
    result["unobserved"] = json!([{"block":null,"reason":"displayLimit"}]);
    let mut bytes = result.to_string().len();
    let payments = result["payments"].as_array_mut().ok_or_else(corrupt)?;
    while bytes > limit || payments.len() > 64 {
        let removed = payments.pop().ok_or_else(corrupt)?;
        bytes -= removed.to_string().len() + usize::from(!payments.is_empty());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_bound_keeps_whole_verified_events_and_marks_the_gap() {
        let first = json!({"sequence":"1","members":[{"sompi":"9007199254740993"}]});
        let mut report = json!({"payments":[first,{"sequence":"2","members":["x".repeat(512)]}],"unobserved":[]});
        let expected = json!({"payments":[first],"unobserved":[{"block":null,"reason":"displayLimit"}]});
        limit_report(&mut report, expected.to_string().len()).unwrap();
        assert_eq!(report, expected);
    }

    #[test]
    fn placement_is_not_a_later_maker_fill_or_cancellation() {
        let h = Hash64::from_u64_word;
        let order = h(1);
        let mut bid = json!({"buy":true,"status":"cancelled","priceImprovementSompi":"8","releasedSompi":"108",
            "fills":[{"block":h(4),"taker":order},{"block":h(5),"taker":h(6)}]});
        assert_eq!(work(&bid, order).unwrap(), vec![Some(h(4))]);
        bid["fills"][1]["taker"] = json!(order);
        assert!(work(&bid, order).is_err());
        bid["fills"] = json!([]);
        bid["priceImprovementSompi"] = json!("0");
        assert!(work(&bid, order).unwrap().is_empty());
        bid["status"] = json!("self-match-prevented");
        bid["releasedSompi"] = json!("100");
        bid["tick"] = json!("1");
        bid["unfilledLots"] = json!("1");
        assert_eq!(work(&bid, order).unwrap(), vec![None]);
    }
}
