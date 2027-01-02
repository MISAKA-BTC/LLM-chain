//! One selected settlement event. Reopen the original order terms and
//! payout queue on one publication. Never count a multi-order credit twice.
use super::*;
use crate::market_action::proceeds::{MAX_JSON, Origin, Request as Source, VIEW};
use crate::market_order::read_pinned;
use kaspa_consensus_core::palw_market_observation_v1::OrderContract;
use kaspa_consensus_core::{
    palw_model_market_v1::moe3::trade::Creator,
    palw_state_v2::moe3_order::batch::settlement::{Item, Leg, Payment},
};
use refund::payment::{PROCEEDS_VIEW, ProceedsPage, ProceedsRequest};
use std::collections::BTreeMap;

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

fn sold(row: &Value, p: &Payment, item: Item, sequence: u64, indices: &mut BTreeSet<u64>) -> RpcResult<u64> {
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
        // A single taker has one rank across every member of a pooled
        // seller credit. Each fill position belongs to one order only.
        if f["block"] != json!(p.block) || n(&f["tradeSequence"])? != sequence || !indices.insert(n(&f["tradeIndex"])?) {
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

async fn verify_items(
    client: &(impl RpcApi + ?Sized),
    contract: &OrderContract,
    source: &Origin,
    doc: &Value,
    sequence: u64,
) -> RpcResult<BTreeMap<Hash64, u64>> {
    let q = source.request;
    let p = &source.payment;
    let (receipts, burn_only) = contract.seller_payment_rules(p.daa).ok_or_else(missing)?;
    let expects_receipt = p.leg != Leg::Improvement && receipts;
    if expects_receipt != p.move_index.is_none() {
        return Err(corrupt());
    }
    if p.leg == Leg::Improvement {
        improvement(orders(doc, p)?, p)?;
        return Ok(BTreeMap::from([(q.order, p.row.amount)]));
    }
    let mut members = BTreeMap::new();
    let mut indices = BTreeSet::new();
    let mut total = 0u64;
    for &item in &p.items {
        let other;
        let selected = if item.order == q.order {
            doc
        } else {
            other = read_pinned(client, contract, q.tip, item.order, None).await?;
            if other["generation"] != doc["generation"] || other["daa"] != doc["daa"]
                || other["latest"]["root"] != doc["latest"]["root"] || other["latest"]["elapsedMs"] != doc["latest"]["elapsedMs"]
            {
                return Err(changed());
            }
            &other
        };
        let value = sold(orders(selected, p)?, p, item, sequence, &mut indices)?;
        if members.insert(item.order, value).is_some() {
            return Err(corrupt());
        }
        total = total.checked_add(value).ok_or_else(corrupt)?;
    }
    if p.leg == Leg::Auction {
        // The seller fee is rounded on aggregate gross. Never add rounded
        // per-order estimates. A legacy rate must agree with the price.
        let price = n(&doc["latest"]["row"]["clearing"]["priceSompi"])?;
        if ![Creator::Genesis, Creator::Developer, Creator::LegacyRegistered].into_iter().any(|rate| {
            (!burn_only || rate == Creator::Genesis) && price % rate.fees(100).net == 0 && rate.fees(total).net == p.row.amount
        }) {
            return Err(corrupt());
        }
    } else if total != p.row.amount {
        return Err(corrupt());
    }
    Ok(members)
}

pub(super) async fn page(
    client: &(impl RpcApi + ?Sized),
    request: ProceedsRequest,
    daa: u64,
    source: Cut,
    row: PalwPayoutV2,
) -> RpcResult<ProceedsPage> {
    let result = ProceedsPage::decode(&read(client, PROCEEDS_VIEW, request.encode(), daa, 12544).await?).map_err(|_| corrupt())?;
    if result.epoch != source.epoch || result.generation != source.generation {
        return Err(changed());
    }
    if result.request != request || result.row != row {
        return Err(corrupt());
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Budget {
    events: usize,
    items: usize,
    pages_read: usize,
}

fn events(row: &Value, block: Hash64) -> RpcResult<Vec<(Leg, u64)>> {
    if row["buy"] == true {
        return Ok(vec![(Leg::Improvement, n(&row["priority"])?)]);
    }
    if row["status"] == "closed" {
        return Ok(vec![(Leg::Auction, n(&row["clearing"]["period"])?)]);
    }
    let mut by_sequence = BTreeMap::new();
    let mut by_taker = BTreeMap::new();
    for f in row["fills"].as_array().ok_or_else(corrupt)? {
        if f["block"] != json!(block) {
            continue;
        }
        let taker = id(&f["taker"]).map_err(|_| corrupt())?;
        let seq = n(&f["tradeSequence"])?;
        if by_sequence.insert(seq, taker).is_some_and(|old| old != taker) || by_taker.insert(taker, seq).is_some_and(|old| old != seq)
        {
            return Err(corrupt());
        }
    }
    if by_sequence.is_empty() {
        return Err(corrupt());
    }
    Ok(by_sequence.into_iter().map(|(seq, taker)| (Leg::Continuous { taker }, seq)).collect())
}

fn distribution(data: &Origin, sequence: u64, amounts: BTreeMap<Hash64, u64>, row: &Value) -> RpcResult<Value> {
    let order = data.request.order;
    let share = amounts.get(&order).ok_or_else(corrupt)?;
    let p = &data.payment;
    let amount = p.row.amount;
    let auction = p.leg == Leg::Auction;
    let leg = match p.leg {
        Leg::Auction => "moe3-batch-sell",
        Leg::Continuous { .. } => "moe3-clob-sell",
        Leg::Improvement => "moe3-clob-improvement",
    };
    let members: Vec<_> = amounts.iter().map(|(id, v)| json!({"orderId":id,"sompi":v.to_string()})).collect();
    let mut due = json!({"orderId":order,"recipient":p.row.payload,"model":p.model,
        "event":p.event,"sequence":sequence.to_string(),"moveIndex":p.move_index.map(|v|v.to_string()),
        "payoutScheme":if p.move_index.is_none(){"market-seller-v1"}else{"model-move-v1"},
        "leg":leg,"payoutKey":p.key,"sompi":amount.to_string(),
        "allocationBlock":p.block,"allocationDaa":p.daa.to_string(),
        "allocationRoot":data.after,"beforeRoot":data.before,"stage":"coinbaseQueue",
        "members":members,"basis":if auction {"gross"}else{"net"},
        "orderNetSompi":if auction {(amounts.len()==1).then(||amount.to_string())}else{Some(share.to_string())},
        "progress":null});
    if auction {
        let gross = amounts.values().try_fold(0u64, |t, &a| t.checked_add(a)).ok_or_else(corrupt)?;
        due["ownerFeeSompi"] = json!(gross.checked_sub(amount).ok_or_else(corrupt)?.to_string());
    }
    if p.leg == Leg::Improvement {
        let (improved, rest) = refund::trade::release(row).ok_or_else(corrupt)?;
        if improved.checked_add(rest) != Some(amount) {
            return Err(corrupt());
        }
        due["priceImprovementSompi"] = json!(improved.to_string());
        due["preventedSompi"] = json!(rest.to_string());
    }
    Ok(due)
}

#[derive(Default)]
pub(super) struct BlockRead {
    pub(super) payments: Vec<Value>,
    pub(super) unobserved: Vec<Value>,
    pub(super) stop: bool,
}

impl BlockRead {
    fn record(&mut self, split: bool, block: Hash64, leg: Leg, sequence: u64, result: RpcResult<Value>) -> RpcResult<()> {
        match result {
            Ok(due) => self.payments.push(due),
            Err(e) => {
                // Single-event blocks preserve the old block-level diagnostic.
                // A conflict, corruption or connection error invalidates the
                // entire read, including any earlier successful siblings.
                let Leg::Continuous { taker } = leg else { return Err(e) };
                let Some(reason) = unavailable(&e).filter(|_| split) else { return Err(e) };
                self.stop = reason == "unsupported";
                // Old consumers interpret a populated block as no observed
                // payments anywhere in that block. Keep that field empty.
                self.unobserved.push(if self.stop {
                    json!({"block":null,"reason":reason})
                } else {
                    json!({"block":null,"reason":reason,"allocationBlock":block,"event":taker,"sequence":sequence.to_string()})
                });
            }
        }
        Ok(())
    }
}

pub(super) async fn block_payments(
    client: &(impl RpcApi + ?Sized),
    contract: &OrderContract,
    doc: &Value,
    q: Request,
    epoch: u64,
    generation: u64,
    daa: u64,
    budget: &mut Budget,
) -> RpcResult<BlockRead> {
    let schedule = events(&doc["latest"]["row"], q.start)?;
    let split = schedule.len() > 1;
    let mut results = BlockRead::default();
    for (leg, sequence) in schedule {
        // No individual item or queue page budget is reset on a gap.
        let result = if budget.events < 64 {
            budget.events += 1;
            event_payment(client, contract, doc, q, epoch, generation, daa, budget, leg, sequence).await
        } else {
            Ok(None)
        };
        let Some(result) = result.transpose() else {
            results.unobserved.push(json!({"block":null,"reason":"displayLimit"}));
            results.stop = true;
            break;
        };
        results.record(split, q.start, leg, sequence, result)?;
        if results.stop { break; }
    }
    Ok(results)
}

async fn event_payment(
    client: &(impl RpcApi + ?Sized),
    contract: &OrderContract,
    doc: &Value,
    q: Request,
    epoch: u64,
    generation: u64,
    daa: u64,
    budget: &mut Budget,
    leg: Leg,
    sequence: u64,
) -> RpcResult<Option<Value>> {
    let row = &doc["latest"]["row"];
    let query = Source { tip: q.tip, block: q.start, order: q.transaction, leg };
    let data = origin(client, query, daa).await?;
    if data.epoch != epoch || data.generation != generation {
        return Err(changed());
    }
    if q.start == q.tip && doc["latest"]["root"] != json!(data.after) {
        return Err(corrupt());
    }
    let (parent, h, child) = super::orders::headers(client, q, daa, data.parent, data.commitments()).await?;
    let p = &data.payment;
    if p.daa != h.daa_score {
        return Err(corrupt());
    }
    budget.items = budget.items.checked_add(p.items.len()).ok_or_else(corrupt)?;
    if budget.items > 512 {
        return Ok(None);
    }
    let members = verify_items(client, contract, &data, doc, sequence).await?;
    let mut due = distribution(&data, sequence, members, row)?;
    let route = Route { tip: q.tip, parent, accepting: q.start, child, transaction: p.key, signer: p.row.payload, trade: true };
    let cut = Cut { epoch, generation, root: data.after };
    let mut pages = 64 - budget.pages_read;
    let progress = follow_with_budget(client, route, cut, daa, h.blue_score, &due, &mut pages).await;
    budget.pages_read = 64 - pages;
    match progress {
        Ok(value) => due["progress"] = value,
        Err(e) => {
            let Some(reason) = unavailable(&e) else { return Err(e) };
            due["reason"] = json!(reason);
        }
    }
    if origin(client, query, daa).await? != data {
        return Err(changed());
    }
    Ok(Some(due))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_middle_taker_keeps_verified_siblings_but_conflicts_abort_the_read() {
        let h = Hash64::from_u64_word;
        let leg = |n| Leg::Continuous { taker:h(n) };
        let first = json!({"event":h(3),"progress":null,"reason":"historyUnavailable"});
        let last = json!({"event":h(5),"progress":{"status":"coinbaseQueue"}});
        let mut block = BlockRead::default();
        block.record(true,h(1),leg(3),7,Ok(first.clone())).unwrap();
        block.record(true,h(1),leg(4),8,Err(missing())).unwrap();
        assert!(!block.stop);
        block.record(true,h(1),leg(5),9,Ok(last.clone())).unwrap();
        assert_eq!(block.payments, vec![first,last]);
        assert_eq!(block.unobserved, vec![json!({"block":null,"reason":"historyUnavailable",
            "allocationBlock":h(1),"event":h(4),"sequence":"8"})]);
        for error in [changed(), corrupt(), RpcError::General("disconnected".into())] {
            assert!(block.record(true,h(1),leg(6),10,Err(error)).is_err());
        }
        assert!(block.record(false,h(1),leg(6),10,Err(missing())).is_err());
        assert!(block.record(false,h(1),Leg::Auction,0,Err(missing())).is_err());
    }

    #[test]
    fn pooled_sales_need_a_common_taker_rank_and_distinct_fill_positions() {
        let h = Hash64::from_u64_word;
        let a = Item { order:h(1),lots:1,gross:95 };
        let b = Item { order:h(2),lots:1,gross:95 };
        let p = Payment {block:h(3),daa:10,leg:Leg::Continuous{taker:h(4)},model:h(5),event:h(4),key:h(6),move_index:None,
            row:PalwPayoutV2{payload:h(7),amount:180},items:vec![a,b]};
        let row = |id: Hash64, rank: &str, index: &str| json!({"orderId":id,"fills":[{
            "block":h(3),"taker":h(4),"tradeSequence":rank,"tradeIndex":index,"lots":"1",
            "sellerGrossSompi":"95","sellerNetSompi":"90"}]});
        let mut seen = BTreeSet::new();
        assert_eq!(sold(&row(a.order,"9","0"),&p,a,9,&mut seen).unwrap(),90);
        assert!(sold(&row(b.order,"8","1"),&p,b,9,&mut seen).is_err());
        assert!(sold(&row(b.order,"9","0"),&p,b,9,&mut seen).is_err());
        // Fills at intervening indices may pay a different seller.
        assert_eq!(sold(&row(b.order,"9","2"),&p,b,9,&mut seen).unwrap(),90);
    }

    #[test]
    fn each_taker_has_one_sequence_even_after_several_fills_in_one_block() {
        let h = Hash64::from_u64_word;
        let mut row = json!({"buy":false,"fills":[
            {"block":h(2),"taker":h(3),"tradeSequence":"7"},
            {"block":h(2),"taker":h(3),"tradeSequence":"7"},
            {"block":h(2),"taker":h(4),"tradeSequence":"8"},
            {"block":h(5),"taker":h(6),"tradeSequence":"9"}]});
        assert_eq!(events(&row, h(2)).unwrap(), vec![(Leg::Continuous { taker: h(3) }, 7), (Leg::Continuous { taker: h(4) }, 8)]);
        row["fills"][2]["tradeSequence"] = json!("7");
        assert!(events(&row, h(2)).is_err());
        row["fills"][2]["tradeSequence"] = json!("8");
        row["fills"][2]["taker"] = json!(h(3));
        assert!(events(&row, h(2)).is_err());
    }

    #[test]
    fn improvement_excludes_later_maker_fills_and_cancelled_balance() {
        let h = Hash64::from_u64_word;
        let mut p = Payment {
            block: h(2),
            daa: 10,
            leg: Leg::Improvement,
            model: h(5),
            event: h(1),
            key: h(9),
            move_index: Some(1),
            row: PalwPayoutV2 { payload: h(8), amount: 100 },
            items: vec![Item { order: h(3), lots: 1, gross: 100 }],
        };
        let mut row = json!({"buy":true,"status":"cancelled","tick":"3","unfilledLots":"2","fills":[
            {"block":h(2),"taker":h(1),"maker":h(3),"lots":"1","costSompi":"200"},
            {"block":h(4),"taker":h(7),"maker":h(1),"lots":"1","costSompi":"300"}]});
        assert!(improvement(&row, &p).is_ok());
        row["status"] = json!("self-match-prevented");
        assert!(improvement(&row, &p).is_err());
        p.items.push(Item { order: h(1), lots: 2, gross: 600 });
        p.row.amount = 700;
        assert!(improvement(&row, &p).is_ok());
    }
}
