use super::*;
use crate::market_order::Publication;
use refund::origin::{EXPIRY_VIEW, ExpiryPage, Origin, VIEW as ORIGIN};

fn number(v: &Value) -> RpcResult<u64> {
    v.as_str().and_then(|s| s.parse().ok()).ok_or_else(corrupt)
}

async fn progress(client: &(impl RpcApi + ?Sized), q: Route, cut: Cut, daa: u64, score: u64, mut due: Value) -> RpcResult<Value> {
    due["orderId"] = json!(q.transaction);
    due["recipient"] = json!(q.signer);
    due["payoutKey"] = json!(palw_model_refund_payout_key_v1(&q.transaction));
    due["allocationBlock"] = json!(q.accepting);
    due["allocationRoot"] = json!(cut.root);
    match follow(client, q, cut, daa, score, &due).await {
        Ok(p) => due["progress"] = p,
        Err(e) => {
            let Some(reason) = unavailable(&e) else { return Err(e) };
            due["progress"] = Value::Null;
            due["reason"] = json!(reason);
        }
    }
    Ok(due)
}

// A signed effect also covers an open and a cancellation in one
// transition, where the parent snapshot has no order to reopen.
pub(in crate::market_action::client) async fn cancel_payment(
    client: &(impl RpcApi + ?Sized),
    q: Query,
    s: Snapshot,
    daa: u64,
    score: u64,
    effect: &Value,
) -> RpcResult<Value> {
    let target = id(&effect["cancelledOrderId"]).map_err(|_| corrupt())?;
    if target == q.transaction || number(&effect["refundSompi"])? == 0 {
        return Err(corrupt());
    }
    let route = Route { transaction: target, ..Route::from(q) };
    progress(
        client,
        route,
        s.into(),
        daa,
        score,
        json!({"cause":"cancelled","event":q.transaction,"model":q.model,
        "sompi":effect["refundSompi"],"allocationDaa":s.daa.to_string(),"beforeRoot":s.before.root}),
    )
    .await
}

async fn origin(client: &(impl RpcApi + ?Sized), request: Request, daa: u64) -> RpcResult<Origin> {
    let reply = client
        .get_palw_fence_schedule(GetPalwFenceScheduleRequest {
            view: ORIGIN.into(),
            key: request.encode().map_err(|_| corrupt())?,
        })
        .await?;
    if !reply.available || !reply.found {
        return Err(missing());
    }
    if reply.now_daa != daa || reply.view_json.len() > 3328 {
        return Err(corrupt());
    }
    let Unique(doc) = serde_json::from_str(&reply.view_json).map_err(|_| corrupt())?;
    let data = Origin::decode(&doc).map_err(|_| corrupt())?;
    if data.request != request {
        return Err(corrupt());
    }
    Ok(data)
}

pub(super) async fn locate(
    client: &(impl RpcApi + ?Sized),
    mut request: Request,
    daa: u64,
    epoch: u64,
    generation: u64,
    placement: bool,
) -> RpcResult<Request> {
    let mut seen = BTreeSet::new();
    for _ in 0..64 {
        if !seen.insert(request.start) {
            return Err(corrupt());
        }
        let reply = client
            .get_palw_fence_schedule(GetPalwFenceScheduleRequest {
                view: (if placement { refund::trade::PLACEMENT } else { EXPIRY_VIEW }).into(),
                key: request.encode().map_err(|_| corrupt())?,
            })
            .await?;
        if !reply.available || !reply.found {
            return Err(missing());
        }
        if reply.now_daa != daa || reply.view_json.len() > 640 {
            return Err(corrupt());
        }
        let Unique(doc) = serde_json::from_str(&reply.view_json).map_err(|_| corrupt())?;
        let page = ExpiryPage::decode_named(&doc, placement).map_err(|_| corrupt())?;
        if page.request != request {
            return Err(corrupt());
        }
        if page.epoch != epoch || page.generation != generation {
            return Err(changed());
        }
        request.start = page.block;
        if page.found {
            return Ok(request);
        }
    }
    Err(missing())
}

pub(super) async fn headers(
    client: &(impl RpcApi + ?Sized),
    request: Request,
    daa: u64,
    expected: Hash64,
    commitments: (Hash64, Hash64),
) -> RpcResult<(Hash64, crate::RpcHeader, Option<Hash64>)> {
    let (live, parent, h) = header(client, request.start).await?;
    if !live || parent != expected {
        return Err(changed());
    }
    let (before, after) = commitments;
    if h.version != GC2_HEADER_VERSION || h.daa_score > daa || h.palw_state_root != before {
        return Err(corrupt());
    }
    let child = if request.start == request.tip {
        None
    } else {
        let chain = client.get_virtual_chain_from_block(request.start, false, Some(0)).await?;
        if !chain.removed_chain_block_hashes.is_empty() || !chain.accepted_transaction_ids.is_empty() {
            return Err(changed());
        }
        let next = chain.added_chain_block_hashes.first().copied().ok_or_else(missing)?;
        let (live, parent, child) = header(client, next).await?;
        if !live || parent != request.start {
            return Err(changed());
        }
        if child.version != GC2_HEADER_VERSION || child.palw_state_root != after {
            return Err(corrupt());
        }
        Some(next)
    };
    Ok((parent, h, child))
}

async fn from_order(client: &(impl RpcApi + ?Sized), doc: &Value, request: Request, epoch: Option<u64>) -> RpcResult<Value> {
    let row = &doc["latest"]["row"];
    let epoch = epoch.ok_or_else(missing)?;
    let generation = number(&doc["generation"])?;
    let daa = number(&doc["daa"])?;
    let request =
        if row["status"] == "expired" { locate(client, request, daa, epoch, generation, false).await? } else { request };
    let data = origin(client, request, daa).await?;
    if data.epoch != epoch || data.generation != generation {
        return Err(changed());
    }
    if !data.matches(row) || request.start == request.tip && doc["latest"]["root"] != json!(data.after) {
        return Err(corrupt());
    }
    let (parent, h, child) = headers(client, request, daa, data.parent, data.commitments()).await?;
    let value = if !data.buy {
        Value::Null
    } else {
        let route = Route {
            tip: request.tip,
            parent,
            accepting: request.start,
            child,
            transaction: request.transaction,
            signer: data.owner,
            trade: false,
        };
        let cut = Cut { epoch, generation, root: data.after };
        let mut due = json!({"cause":row["status"],"event":data.event,"model":data.model,"beforeRoot":data.before,
            "sompi":data.amount.to_string(),"allocationDaa":h.daa_score.to_string(),
            "stage":if data.deferred {"deferred"} else {"coinbaseQueue"},
            "limitTick":data.tick.to_string(),"reservedLots":data.lots.to_string()});
        if let Some((deadline, expires, elapsed)) = data.expiry {
            if h.daa_score <= deadline && elapsed <= expires {
                return Err(corrupt());
            }
            due["expiry"] =
                json!({"deadlineDaa":deadline.to_string(),"expiresMs":expires.to_string(),"elapsedMs":elapsed.to_string()});
        }
        progress(client, route, cut, daa, h.blue_score, due).await?
    };
    if origin(client, request, daa).await? != data {
        return Err(changed());
    }
    Ok(value)
}

// Only called with a locally validated order projection. The strict
// settlement and its checkpoint never contain transient payment data.
pub(crate) async fn order_payment(
    client: &(impl RpcApi + ?Sized),
    tip: Hash64,
    doc: &Value,
    publication: &Publication,
) -> RpcResult<Value> {
    let row = &doc["latest"]["row"];
    let start = match row["status"].as_str() {
        Some("expired") if row["buy"] == true => &doc["tip"],
        Some("cancelled") if row["buy"] != false => &row["cancelBlock"],
        Some("closed") if row["buy"] == true && number(&row["releasedSompi"])? != 0 => &row["clearing"]["block"],
        _ => return Ok(Value::Null),
    };
    let request =
        Request { tip, start: id(start).map_err(|_| corrupt())?, transaction: id(&doc["order"]).map_err(|_| corrupt())? };
    match from_order(client, doc, request, publication.epoch).await {
        Err(e) if unavailable(&e).is_some() => {
            Ok(json!({"orderId":request.transaction,"allocationBlock":(row["status"]!="expired").then_some(request.start),
            "cause":row["status"],"progress":null,"reason":unavailable(&e)}))
        }
        other => other,
    }
}
