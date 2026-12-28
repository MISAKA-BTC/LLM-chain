//! One selected settlement event. Reopen the original order terms and
//! payout queue on one publication. Never count a multi-order credit twice.
use super::*;
use crate::market_action::proceeds::{MAX_JSON, Origin, Request as Source, VIEW};
use crate::market_order::{Publication, read_order_settlement};
use kaspa_consensus_core::{
    palw_model_market_v1::moe3::trade::Creator,
    palw_state_v2::moe3_order::batch::settlement::{Item, Leg, Payment},
};
use refund::payment::{PROCEEDS_VIEW, ProceedsPage, ProceedsRequest};

fn n(v: &Value) -> RpcResult<u64> {
    v.as_str().and_then(|s| s.parse().ok()).ok_or_else(corrupt)
}

async fn read(client: &(impl RpcApi + ?Sized), view: &str, key: io::Result<String>, daa: u64, limit: usize) -> RpcResult<Value> {
    let r =
        client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: view.into(), key: key.map_err(|_| corrupt())? }).await?;
    if !r.available || !r.found {
        return Err(missing());
    }
    if r.now_daa != daa {
        return Err(changed());
    }
    if r.view_json.len() > limit {
        return Err(corrupt());
    }
    let Unique(doc) = serde_json::from_str(&r.view_json).map_err(|_| corrupt())?;
    Ok(doc)
}

async fn origin(client: &(impl RpcApi + ?Sized), q: Source, daa: u64) -> RpcResult<Origin> {
    let data = Origin::decode(&read(client, VIEW, q.encode(), daa, MAX_JSON).await?).map_err(|_| corrupt())?;
    if data.request != q {
        return Err(corrupt());
    }
    Ok(data)
}

fn orders<'a>(doc: &'a Value, payment: &Payment) -> RpcResult<&'a Value> {
    let row = &doc["latest"]["row"];
    if row.is_null() || row["fillsTruncated"] == true {
        return Err(missing());
    }
    if row["owner"] != json!(payment.row.payload)
        || row["model"] != json!(payment.model)
        || row["buy"] != json!(payment.leg == Leg::Improvement)
    {
        return Err(corrupt());
    }
    Ok(row)
}

fn improvement(row: &Value, p: &Payment) -> RpcResult<()> {
    let unit = n(&row["tick"])?.checked_mul(100).ok_or_else(corrupt)?;
    let mut expected = Vec::new();
    for f in row["fills"].as_array().ok_or_else(corrupt)? {
        if f["taker"] != json!(p.event) {
            continue;
        }
        if f["block"] != json!(p.block) {
            return Err(corrupt());
        }
        let lots = n(&f["lots"])?;
        let cost = n(&f["costSompi"])?;
        let gross = lots.checked_mul(unit).and_then(|x| x.checked_sub(cost)).ok_or_else(corrupt)?;
        if gross > 0 {
            expected.push(Item { order: id(&f["maker"]).map_err(|_| corrupt())?, lots, gross });
        }
    }
    if row["status"] == "self-match-prevented" {
        let lots = n(&row["unfilledLots"])?;
        expected.push(Item { order: p.event, lots, gross: lots.checked_mul(unit).ok_or_else(corrupt)? });
    }
    if expected != p.items {
        return Err(corrupt());
    }
    Ok(())
}

fn sold(row: &Value, p: &Payment, item: Item) -> RpcResult<u64> {
    if row["orderId"] != json!(item.order) {
        return Err(corrupt());
    }
    if p.leg == Leg::Auction {
        let c = &row["clearing"];
        if c["receipt"] != json!(p.event)
            || c["block"] != json!(p.block)
            || row["status"] != "closed"
            || n(&row["filledLots"])? != item.lots
            || n(&row["grossSompi"])? != item.gross
        {
            return Err(corrupt());
        }
        return Ok(item.gross);
    }
    let mut gross = 0u64;
    let mut lots = 0u64;
    let mut net = 0u64;
    for f in row["fills"].as_array().ok_or_else(corrupt)? {
        if f["taker"] != json!(p.event) {
            continue;
        }
        if f["block"] != json!(p.block) {
            return Err(corrupt());
        }
        gross = gross.checked_add(n(&f["sellerGrossSompi"])?).ok_or_else(corrupt)?;
        lots = lots.checked_add(n(&f["lots"])?).ok_or_else(corrupt)?;
        net = net.checked_add(n(&f["sellerNetSompi"])?).ok_or_else(corrupt)?;
    }
    if (lots, gross) != (item.lots, item.gross) {
        return Err(corrupt());
    }
    Ok(net)
}

async fn verify_items(client: &(impl RpcApi + ?Sized), params: &Params, source: &Origin, doc: &Value) -> RpcResult<()> {
    let q = source.request;
    let p = &source.payment;
    let book = params.palw_market_book_at(p.daa).ok_or_else(missing)?;
    let gc2 = params.isolated_gc2_profile_at(p.daa).ok_or_else(missing)?;
    let expects_receipt = p.leg != Leg::Improvement && gc2.public_activation().is_some();
    if expects_receipt != p.move_index.is_none() {
        return Err(corrupt());
    }
    if p.leg == Leg::Improvement {
        return improvement(orders(doc, p)?, p);
    }
    let mut total = 0u64;
    for &item in &p.items {
        let other;
        let selected = if item.order == q.order {
            doc
        } else {
            other = read_order_settlement(client, params, q.tip, item.order, None).await?;
            if other["generation"] != doc["generation"] || other["latest"]["root"] != doc["latest"]["root"] {
                return Err(changed());
            }
            &other
        };
        total = total.checked_add(sold(orders(selected, p)?, p, item)?).ok_or_else(corrupt)?;
    }
    if p.leg == Leg::Auction {
        // The seller fee is rounded on aggregate gross. Never add rounded
        // per-order estimates. A legacy rate must agree with the price.
        let price = n(&doc["latest"]["row"]["clearing"]["priceSompi"])?;
        if ![Creator::Genesis, Creator::LegacyRegistered].into_iter().any(|rate| {
            (!params.moe3_burn_only_at(book.activation_daa) || rate == Creator::Genesis)
                && price % rate.fees(100).net == 0
                && rate.fees(total).net == p.row.amount
        }) {
            return Err(corrupt());
        }
    } else if total != p.row.amount {
        return Err(corrupt());
    }
    Ok(())
}

async fn page(client: &(impl RpcApi + ?Sized), request: ProceedsRequest, daa: u64, source: &Origin) -> RpcResult<ProceedsPage> {
    let result = ProceedsPage::decode(&read(client, PROCEEDS_VIEW, request.encode(), daa, 12544).await?).map_err(|_| corrupt())?;
    if result.epoch != source.epoch || result.generation != source.generation {
        return Err(changed());
    }
    if result.request != request || result.row != source.payment.row {
        return Err(corrupt());
    }
    Ok(result)
}

async fn trace(client: &(impl RpcApi + ?Sized), source: &Origin, daa: u64) -> RpcResult<End> {
    let mut request = source.first_page();
    let mut parent = source.parent;
    let mut seen = BTreeSet::from([parent]);
    let mut path = VecDeque::new();
    for _ in 0..64 {
        let part = page(client, request, daa, source).await?;
        for step in &part.steps {
            if step.parent != parent || !seen.insert(step.block) {
                return Err(corrupt());
            }
            if step.block == source.request.block {
                if step.root != source.after {
                    return Err(corrupt());
                }
            } else {
                if path.is_empty() {
                    let chain = client.get_virtual_chain_from_block(parent, false, Some(0)).await?;
                    if !chain.removed_chain_block_hashes.is_empty() || !chain.accepted_transaction_ids.is_empty() {
                        return Err(changed());
                    }
                    path.extend(chain.added_chain_block_hashes);
                }
                if path.pop_front() != Some(step.block) {
                    return Err(changed());
                }
            }
            parent = step.block;
        }
        match part.end {
            End::Continue(next) if !seen.contains(&next) => {
                request.start = next;
                continue;
            }
            End::Continue(_) => return Err(corrupt()),
            End::Credited { payment, accepting, .. } => {
                if seen.contains(&payment) || seen.contains(&accepting) {
                    return Err(corrupt());
                }
                check_output(client, part.steps.last().ok_or_else(corrupt)?, part.end, request.key, part.row).await?;
            }
            _ => {}
        }
        if page(client, request, daa, source).await? != part {
            return Err(changed());
        }
        return Ok(part.end);
    }
    Err(missing())
}

/// Read a single event from its selected block. Deduplicate reports on
/// (allocationBlock, payoutKey), including when querying another member.
pub async fn read_proceeds(client: &(impl RpcApi + ?Sized), params: &Params, q: Source) -> RpcResult<Value> {
    let publication = Publication::read(client, q.tip).await?;
    let doc = read_order_settlement(client, params, q.tip, q.order, None).await?;
    let daa = n(&doc["daa"])?;
    let data = origin(client, q, daa).await?;
    if Some(data.epoch) != publication.epoch || doc["generation"] != data.generation.to_string() {
        return Err(changed());
    }
    let (before, after) = data.commitments();
    let (live, parent, h) = header(client, q.block).await?;
    if !live || parent != data.parent {
        return Err(changed());
    }
    if h.version != GC2_HEADER_VERSION || h.palw_state_root != before || h.daa_score != data.payment.daa || h.daa_score > daa {
        return Err(corrupt());
    }
    if q.block == q.tip {
        if doc["latest"]["root"] != json!(data.after) {
            return Err(corrupt());
        }
    } else {
        let path = client.get_virtual_chain_from_block(q.block, false, Some(0)).await?;
        if !path.removed_chain_block_hashes.is_empty() || !path.accepted_transaction_ids.is_empty() {
            return Err(changed());
        }
        let next = path.added_chain_block_hashes.first().copied().ok_or_else(missing)?;
        let (live, parent, child) = header(client, next).await?;
        if !live || parent != q.block {
            return Err(changed());
        }
        if child.version != GC2_HEADER_VERSION || child.palw_state_root != after {
            return Err(corrupt());
        }
    }
    verify_items(client, params, &data, &doc).await?;
    let mut credit = Value::Null;
    let status = match trace(client, &data, daa).await {
        Ok(End::AtTip) => "coinbaseQueue",
        Ok(End::Unaccepted(_)) => "awaitingAcceptance",
        Ok(End::Ambiguous(_)) => "ambiguousOutput",
        Ok(End::Credited { payment, coinbase, index, accepting, daa }) => {
            credit =
                json!({"paymentBlock":payment,"transactionId":coinbase,"index":index,"accepting":accepting,"utxoDaa":daa.to_string()});
            "credited"
        }
        Ok(End::Continue(_)) => return Err(corrupt()),
        Err(e) => match unavailable(&e) {
            Some(reason) => reason,
            None => return Err(e),
        },
    };
    if origin(client, q, daa).await? != data
        || read_order_settlement(client, params, q.tip, q.order, None).await? != doc
        || Publication::read(client, q.tip).await? != publication
        || client.get_sink().await?.sink != q.tip
    {
        return Err(changed());
    }
    let p = data.payment;
    let (leg, basis) = match p.leg {
        Leg::Improvement => ("moe3-clob-improvement", "releasedSompi"),
        Leg::Continuous { .. } => ("moe3-clob-sell", "grossSompi"),
        Leg::Auction => ("moe3-batch-sell", "grossSompi"),
    };
    let items = p
        .items
        .iter()
        .map(|i| {
            json!({"order":i.order,"lots":i.lots.to_string(),"sompi":i.gross.to_string(),
        "selfPrevented":p.leg==Leg::Improvement && p.event==i.order})
        })
        .collect::<Vec<_>>();
    Ok(json!({"kind":"moe3-market-proceeds-review-v1","tip":q.tip,"order":q.order,"model":p.model,"recipient":p.row.payload,
        "leg":leg,"allocationBlock":p.block,"allocationDaa":p.daa.to_string(),"event":p.event,"payoutKey":p.key,
        "beforeRoot":data.before,"afterRoot":data.after,"moveIndex":p.move_index.map(|v|v.to_string()),
        "sompi":p.row.amount.to_string(),"items":items,"itemBasis":basis,"status":status,"credit":credit,
        "importEpoch":data.epoch.to_string(),"virtualGeneration":data.generation.to_string(),"externalWithdrawalAuthorized":false}))
}
