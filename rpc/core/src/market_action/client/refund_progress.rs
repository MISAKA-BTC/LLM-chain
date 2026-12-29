//! Follow the original obligation inside the same checked publication as
//! the action. Nothing here reports a live balance or a spending right.
use super::*;
use kaspa_consensus_core::{
    header::GC2_HEADER_VERSION,
    merkle::chained_accepted_id_root,
    palw_state_v2::{PalwPayoutV2, palw_model_refund_payout_key_v1},
};
use refund::payment::{End, PAYMENT_VIEW, Page, Position, Request};
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Copy)]
struct Route {
    tip: Hash64,
    parent: Hash64,
    accepting: Hash64,
    child: Option<Hash64>,
    transaction: Hash64,
    signer: Hash64,
    // The trade view queries a native payment key directly. The older
    // refund view queries an order ID and derives its refund key.
    trade: bool,
}
impl Route {
    fn key(self) -> Hash64 {
        if self.trade { self.transaction } else { palw_model_refund_payout_key_v1(&self.transaction) }
    }
}
impl From<Query> for Route {
    fn from(q: Query) -> Self {
        Self {
            tip: q.tip,
            parent: q.parent,
            accepting: q.accepting,
            child: Some(q.child),
            transaction: q.transaction,
            signer: q.signer,
            trade: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Cut {
    epoch: u64,
    generation: u64,
    root: Hash64,
}
impl From<Snapshot> for Cut {
    fn from(s: Snapshot) -> Self {
        Self { epoch: s.epoch, generation: s.generation, root: s.after.root }
    }
}

struct Cursor {
    parent: Hash64,
    next: Hash64,
    queued: bool,
    seen: BTreeSet<Hash64>,
}

impl Cursor {
    fn new(q: impl Into<Route>) -> Self {
        let q = q.into();
        Self { parent: q.parent, next: q.accepting, queued: false, seen: BTreeSet::from([q.parent]) }
    }

    fn check(
        &mut self,
        page: &Page,
        q: impl Into<Route>,
        root: Hash64,
        score: u64,
        deferred: impl Into<Option<bool>>,
    ) -> RpcResult<()> {
        let q = q.into();
        let deferred = deferred.into();
        if page.request != (Request { tip: q.tip, start: self.next, transaction: q.transaction }) {
            return Err(corrupt());
        }
        for (i, step) in page.steps.iter().enumerate() {
            if step.parent != self.parent
                || i == 0 && step.block != self.next
                || step.block == Hash64::default()
                || step.root == Hash64::default()
                || !self.seen.insert(step.block)
                || self.parent == q.accepting && q.child.is_some_and(|c| step.block != c)
            {
                return Err(corrupt());
            }
            let last = i + 1 == page.steps.len();
            let waiting = matches!(step.position, Position::Deferred(_));
            if step.block == q.accepting && (step.root != root || deferred.is_some_and(|d| d != waiting))
                || step.block == q.tip && !last
            {
                return Err(corrupt());
            }
            match &step.position {
                Position::Deferred(at) if q.trade || self.queued || *at != score => return Err(corrupt()),
                Position::Deferred(_) => {}
                Position::Queued => self.queued = true,
                Position::Payable(rows) => {
                    let key = q.key();
                    if !last
                        || rows.len() > kaspa_consensus_core::palw_state_v2::PALW_V2_MAX_PAYOUTS_PER_BLOCK
                        || rows.windows(2).any(|w| w[0].0 >= w[1].0)
                        || !rows.contains(&(key, page.row))
                    {
                        return Err(corrupt());
                    }
                    self.queued = true;
                }
            }
            self.parent = step.block;
        }
        let step = page.steps.last().ok_or_else(corrupt)?;
        let ready = matches!(step.position, Position::Payable(_));
        self.next = match page.end {
            End::AtTip if step.block == q.tip => return Ok(()),
            End::Continue(next) if !ready => next,
            End::Unaccepted(next) if ready && next == q.tip => next,
            End::Ambiguous(next) if ready => next,
            End::Credited { payment, coinbase, accepting, .. }
                if ready
                    && payment != q.tip
                    && payment != accepting
                    && !self.seen.contains(&accepting)
                    && ![coinbase, accepting].contains(&Hash64::default()) =>
            {
                payment
            }
            _ => return Err(corrupt()),
        };
        if step.block == q.tip
            || self.next == Hash64::default()
            || self.seen.contains(&self.next)
            || step.block == q.accepting && q.child.is_some_and(|c| self.next != c)
        {
            return Err(corrupt());
        }
        Ok(())
    }
}

async fn page(
    client: &(impl RpcApi + ?Sized),
    request: Request,
    daa: u64,
    snapshot: Cut,
    row: PalwPayoutV2,
    trade: bool,
) -> RpcResult<Page> {
    if trade {
        let q = refund::payment::ProceedsRequest { tip: request.tip, start: request.start, key: request.transaction };
        let p = proceeds_review::page(client, q, daa, snapshot, row).await?;
        return Ok(Page { request, epoch: p.epoch, generation: p.generation, row: p.row, steps: p.steps, end: p.end });
    }
    let reply = client
        .get_palw_fence_schedule(GetPalwFenceScheduleRequest {
            view: PAYMENT_VIEW.into(),
            key: request.encode().map_err(|_| corrupt())?,
        })
        .await?;
    if !reply.available || !reply.found {
        return Err(missing());
    }
    if reply.now_daa != daa || reply.view_json.len() > 12544 {
        return Err(corrupt());
    }
    let Unique(doc) = serde_json::from_str(&reply.view_json).map_err(|_| corrupt())?;
    let page = Page::decode(&doc).map_err(|_| corrupt())?;
    if page.epoch != snapshot.epoch || page.generation != snapshot.generation {
        return Err(changed());
    }
    if page.request != request || page.row != row {
        return Err(corrupt());
    }
    Ok(page)
}

// A path projection may be truncated at a page boundary, never after
// reaching the pinned tip. No detached block can serve as a paying parent.
fn check_selected_page(path: &PathPage, from: Hash64, tip: Hash64, with_ids: bool) -> RpcResult<()> {
    let blocks = &path.added_chain_block_hashes;
    let groups = &path.accepted_transaction_ids;
    let mut seen = BTreeSet::from([from, Hash64::default()]);
    if !path.removed_chain_block_hashes.is_empty()
        || from == tip || blocks.iter().enumerate().any(|(i, &block)| {
            !seen.insert(block) || (block == tip && i + 1 != blocks.len())
        })
        || (!with_ids && !groups.is_empty())
        || groups.len() > blocks.len()
        || groups.iter().zip(blocks).any(|(group, block)| group.accepting_block_hash != *block)
    {
        return Err(changed());
    }
    if blocks.is_empty() || (with_ids && groups.is_empty()) {
        return Err(missing());
    }
    if with_ids && groups.len() != blocks.len() {
        return Err(changed());
    }
    Ok(())
}

// The selected chain page may end before the next queue page. Compare
// every terminal edge it *does* contain. The selected payment header and
// accepting child below authenticate edges beyond the local page boundary.
fn check_tail(path: &VecDeque<Hash64>, end: End) -> RpcResult<()> {
    let (payment, accepting) = match end {
        End::AtTip => return if path.is_empty() { Ok(()) } else { Err(changed()) },
        End::Continue(next) | End::Ambiguous(next) | End::Unaccepted(next) => (next, None),
        End::Credited { payment, accepting, .. } => (payment, Some(accepting)),
    };
    if path.front().is_some_and(|&id| id != payment)
        || accepting.zip(path.get(1)).is_some_and(|(id, &next)| id != next)
        || matches!(end, End::Unaccepted(_)) && path.len() > 1
    {
        return Err(changed());
    }
    Ok(())
}

fn output_matches(end: End, actual: Hash64, index: Option<u32>) -> RpcResult<()> {
    match end {
        End::Unaccepted(_) if index.is_some() => Ok(()),
        End::Ambiguous(_) if index.is_none() => Ok(()),
        End::Credited { coinbase, index: expected, .. } if coinbase == actual && index == Some(expected) => Ok(()),
        _ => Err(corrupt()),
    }
}

async fn check_payment(client: &(impl RpcApi + ?Sized), page: &Page, key: Hash64, sink_daa: u64) -> RpcResult<()> {
    let step = page.steps.last().ok_or_else(corrupt)?;
    let payment = match page.end {
        End::Unaccepted(block) | End::Ambiguous(block) => block,
        End::Credited { payment, accepting, daa, .. } => {
            if daa > sink_daa || (accepting == page.request.tip && daa != sink_daa) {
                return Err(corrupt());
            }
            payment
        }
        End::AtTip | End::Continue(_) => return Ok(()),
    };
    let raw = client.get_block(payment, true).await?;
    if raw.header.hash != payment {
        return Err(changed());
    }
    if raw.header.daa_score > sink_daa
        || (payment == page.request.tip && raw.header.daa_score != sink_daa)
        || matches!(page.end, End::Credited { daa, .. } if raw.header.daa_score > daa)
    {
        return Err(corrupt());
    }
    let details = raw.verbose_data.as_ref().ok_or_else(missing)?;
    if !details.is_chain_block || details.hash != payment || details.selected_parent_hash != step.block {
        return Err(changed());
    }
    // getBlock can return only the selected header after pruning. Preserve
    // the obligation without calling it paid, pending or ambiguous.
    if details.is_header_only {
        let h = kaspa_consensus_core::header::Header::try_from(&raw.header).map_err(|_| corrupt())?;
        if !raw.transactions.is_empty() || !details.transaction_ids.is_empty()
            || kaspa_consensus_core::hashing::header::hash(&h) != payment
            || h.version != GC2_HEADER_VERSION || h.gc2_extension.security_parent != step.block
        {
            return Err(corrupt());
        }
        return Err(missing());
    }
    let body = Block::try_from(raw).map_err(|_| corrupt())?;
    verify_accepted_body(&body, payment).map_err(|_| corrupt())?;
    let tx = body.transactions.first().ok_or_else(corrupt)?;
    if body.header.version != GC2_HEADER_VERSION
        || body.header.gc2_extension.security_parent != step.block
        || !tx.is_coinbase()
        || !tx.inputs.is_empty()
        || !tx.id_is_current()
        || body.transactions.iter().skip(1).any(|x| x.is_coinbase())
    {
        return Err(corrupt());
    }
    let index = step.position.proceeds_output_index(key, page.row, &tx.outputs).map_err(|_| corrupt())?;
    output_matches(page.end, tx.id(), index)?;
    let End::Credited { coinbase, accepting, daa, .. } = page.end else { return Ok(()) };
    let root = body.header.accepted_id_merkle_root;
    drop(body);
    let (live, parent, child) = header(client, accepting).await?;
    if !live || parent != payment {
        return Err(changed());
    }
    if child.version != GC2_HEADER_VERSION || child.daa_score != daa {
        return Err(corrupt());
    }
    let path = client.get_virtual_chain_from_block(payment, true, Some(0)).await?;
    if path.added_chain_block_hashes.first().is_some_and(|&id| id != accepting) {
        return Err(changed());
    }
    check_selected_page(&path, payment, page.request.tip, true)?;
    verify_coinbase_acceptance(&path, accepting, coinbase, root, child.accepted_id_merkle_root)
}

fn verify_coinbase_acceptance(path: &PathPage, accepting: Hash64, coinbase: Hash64, root: Hash64, expected: Hash64) -> RpcResult<()> {
    let group = path.accepted_transaction_ids.first().ok_or_else(missing)?;
    let ids = &group.accepted_transaction_ids;
    if !path.removed_chain_block_hashes.is_empty()
        || path.added_chain_block_hashes.first() != Some(&accepting)
        || group.accepting_block_hash != accepting
    {
        return Err(changed());
    }
    if ids.len() > sources::MAX_IDS
        || ids.first() != Some(&coinbase)
        || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
        || ids.contains(&Hash64::default())
        || chained_accepted_id_root(root, ids.clone()) != expected
    {
        return Err(corrupt());
    }
    Ok(())
}

async fn follow(
    client: &(impl RpcApi + ?Sized),
    q: Route,
    snapshot: Cut,
    sink_daa: u64,
    score: u64,
    obligation: &Value,
) -> RpcResult<Value> {
    let mut budget = 64;
    follow_with_budget(client, q, snapshot, sink_daa, score, obligation, &mut budget).await
}

fn payout_row(q: Route, obligation: &Value) -> RpcResult<PalwPayoutV2> {
    let amount = obligation["sompi"].as_str().ok_or_else(corrupt)?.parse::<u64>().map_err(|_| corrupt())?;
    if amount == 0 || obligation["sompi"] != amount.to_string()
        || obligation["payoutKey"] != json!(q.key()) || obligation["recipient"] != json!(q.signer)
    {
        return Err(corrupt());
    }
    Ok(PalwPayoutV2 { payload: q.signer, amount })
}

async fn follow_with_budget(
    client: &(impl RpcApi + ?Sized),
    q: Route,
    snapshot: Cut,
    sink_daa: u64,
    score: u64,
    obligation: &Value,
    budget: &mut usize,
) -> RpcResult<Value> {
    let row = payout_row(q, obligation)?;
    let mut cursor = Cursor::new(q);
    let mut path = VecDeque::new();
    // The queue can be displaced by new earlier keys. A finite read
    // budget cannot establish a negative result or predict a deadline.
    while *budget > 0 {
        *budget -= 1;
        let request = Request { tip: q.tip, start: cursor.next, transaction: q.transaction };
        let part = page(client, request, sink_daa, snapshot, row, q.trade).await?;
        cursor.check(&part, q, snapshot.root, score, obligation["stage"].as_str().map(|s| s == "deferred"))?;
        for step in &part.steps {
            if step.block == q.accepting {
                continue;
            }
            if path.is_empty() {
                let chain = client.get_virtual_chain_from_block(step.parent, false, Some(0)).await?;
                check_selected_page(&chain, step.parent, q.tip, false)?;
                path.extend(chain.added_chain_block_hashes);
            }
            if path.pop_front() != Some(step.block) {
                return Err(changed());
            }
        }
        check_tail(&path, part.end)?;
        check_payment(client, &part, q.key(), sink_daa).await?;
        let last = part.steps.last().ok_or_else(corrupt)?;
        let mut doc = json!({"kind":PAYMENT_VIEW,"tip":q.tip,"transaction":q.transaction,
            "payoutKey":obligation["payoutKey"],"recipient":q.signer,"sompi":obligation["sompi"],
            "importEpoch":snapshot.epoch.to_string(),"virtualGeneration":snapshot.generation.to_string(),
            "queueBlock":last.block,"queueRoot":last.root,"credit":null});
        if q.trade {
            doc["kind"] = json!(refund::trade::PAYMENT);
            doc["transaction"] = obligation["orderId"].clone();
        }
        let status = match part.end {
            End::Continue(_) => continue,
            End::AtTip if cursor.queued => "coinbaseQueue",
            End::AtTip => "deferred",
            End::Unaccepted(_) => "awaitingAcceptance",
            End::Ambiguous(_) => "ambiguousOutput",
            End::Credited { payment, coinbase, index, accepting, daa } => {
                doc["credit"] = json!({"paymentBlock":payment,"transactionId":coinbase,"index":index,
                    "accepting":accepting,"utxoDaa":daa.to_string()});
                "credited"
            }
        };
        // Reopen the paying parent after fetching the block and child.
        if page(client, request, sink_daa, snapshot, row, q.trade).await? != part {
            return Err(changed());
        }
        doc["status"] = json!(status);
        return Ok(doc);
    }
    Err(missing())
}

fn unavailable(e: &RpcError) -> Option<&'static str> {
    if matches!(e, RpcError::General(msg) | RpcError::RpcSubsystem(msg)
        if msg.contains("unknown view 'moe3-market-proceeds-origin-v1' (fence-schedule,")
        || msg.contains("unknown view 'moe3-market-proceeds-payment-v1' (fence-schedule,")
        || msg.contains("unknown view 'moe3-trade-placement-v1' (fence-schedule,") || msg.contains("unknown view 'moe3-trade-origin-v1' (fence-schedule,") || msg.contains("unknown view 'moe3-trade-payment-v1' (fence-schedule,") || msg.contains("unknown view 'moe3-order-expiry-v1' (fence-schedule,") || msg.contains("unknown view 'moe3-order-refund-origin-v1' (fence-schedule,") || msg.contains("unknown view 'moe3-refund-payment-v1' (fence-schedule,"))
    {
        return Some("unsupported");
    }
    match e.diagnostic()?.code {
        DiagnosticCode::Unsupported => Some("unsupported"),
        DiagnosticCode::NativeUnavailable => Some("historyUnavailable"),
        DiagnosticCode::OutsideWindow => Some("outsideWindow"),
        DiagnosticCode::NotFinalized => Some("notFinalized"),
        _ => None,
    }
}

pub(super) async fn observe(
    client: &(impl RpcApi + ?Sized),
    q: Query,
    snapshot: Snapshot,
    sink_daa: u64,
    score: u64,
    obligation: &Value,
    doc: &mut Value,
) -> RpcResult<()> {
    match follow(client, q.into(), snapshot.into(), sink_daa, score, obligation).await {
        Ok(progress) => doc["refundProgress"] = progress,
        // The earlier receipt peers have only the obligation. Do not erase
        // that evidence or invent a payment if the supplement is absent.
        Err(e) => {
            let Some(reason) = unavailable(&e) else { return Err(e) };
            doc["refundProgress"] = Value::Null;
            doc["refundProgressReason"] = json!(reason);
        }
    }
    Ok(())
}

mod orders;
mod proceeds_review;
mod trades;
pub(in crate::market_action::client) use orders::cancel_payment;
pub(crate) use orders::order_payment;
pub(crate) use trades::trade_payments;

#[cfg(test)]
mod tests {
    use super::*;
    use refund::payment::Step;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn sample() -> (Query, Page, Page) {
        let q = Query {
            tip: h(7),
            parent: h(1),
            accepting: h(2),
            child: h(3),
            source: h(1),
            index: 1,
            transaction: h(9),
            signed_hash: h(10),
            model: h(11),
            signer: h(12),
        };
        let row = PalwPayoutV2 { payload: q.signer, amount: 10_000 };
        let step = |i: u64, position| Step { block: h(i), parent: h(i - 1), root: h(20 + i), position };
        let page = |start, steps, end| Page {
            request: Request { tip: q.tip, start, transaction: q.transaction },
            epoch: 12,
            generation: 34,
            row,
            steps,
            end,
        };
        let a = page(q.accepting, vec![step(2, Position::Deferred(80)), step(3, Position::Queued)], End::Continue(h(4)));
        let b = page(
            h(4),
            vec![step(4, Position::Payable(vec![(palw_model_refund_payout_key_v1(&q.transaction), row)]))],
            End::Credited { payment: h(5), coinbase: h(31), index: 2, accepting: h(6), daa: 91 },
        );
        (q, a, b)
    }

    #[test]
    fn refund_pages_reject_a_gap_a_replaced_child_or_a_second_queue_entry() {
        let (q, a, b) = sample();
        let verify = |a: &Page, b: &Page| {
            let mut cursor = Cursor::new(q);
            cursor.check(a, q, h(22), 80, true)?;
            cursor.check(b, q, h(22), 80, true)
        };
        assert!(verify(&a, &b).is_ok());
        for i in 0..6 {
            let mut changed = a.clone();
            match i {
                0 => changed.steps[0].root = h(88),
                1 => changed.steps[0].position = Position::Deferred(81),
                2 => changed.steps[1].block = h(8),
                3 => changed.steps[1].parent = h(1),
                4 => changed.end = End::Continue(h(2)),
                _ => changed.end = End::AtTip,
            }
            assert!(verify(&changed, &b).is_err());
        }
        for i in 0..6 {
            let mut changed = b.clone();
            match i {
                0 => changed.request.start = h(8),
                1 => changed.steps[0].parent = h(2),
                2 => changed.steps[0].position = Position::Deferred(80),
                3 => changed.end = End::Continue(h(5)),
                4 => changed.row.amount += 1,
                _ => changed.end = End::Unaccepted(h(5)),
            }
            assert!(verify(&a, &changed).is_err());
        }
        let mut backward = b.clone();
        backward.steps[0].position = Position::Deferred(80);
        backward.end = End::Continue(h(5));
        assert!(verify(&a, &backward).is_err());
    }

    #[test]
    fn order_route_checks_the_origin_root_and_stage_even_at_the_selected_tip() {
        let (q, mut page, _) = sample();
        let route = Route { child: None, tip: q.accepting, ..Route::from(q) };
        page.request.tip = route.tip;
        page.steps.truncate(1);
        page.end = End::AtTip;
        let check = |r, root, stage: Option<bool>| Cursor::new(route).check(&page, r, root, 80, stage);
        assert!(check(route, h(22), Some(true)).is_ok());
        assert!(check(route, h(22), None).is_ok());
        assert!(check(route, h(22), Some(false)).is_err());
        assert!(check(route, h(26), Some(true)).is_err());
        assert!(check(Route { transaction: h(88), ..route }, h(22), Some(true)).is_err());
    }

    #[test]
    fn refund_and_trade_progress_require_the_original_key_recipient_and_integer_amount() {
        let (q, _, _) = sample();
        let key = Hash64::from_bytes([kaspa_consensus_core::palw_state_v2::PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX; 64]);
        for route in [Route::from(q), Route { transaction:key, trade:true, ..Route::from(q) }] {
            let due = json!({"payoutKey":route.key(),"recipient":q.signer,"sompi":"9007199254740993"});
            let row = payout_row(route, &due).unwrap();
            assert_eq!(row.payload, q.signer);
            assert_eq!(row.amount, 9007199254740993);
            for (field, wrong) in [("payoutKey",json!(h(83))), ("recipient",json!(h(85))),
                ("sompi",json!("09007199254740993")), ("sompi",json!(0)), ("sompi",Value::Null)] {
                let mut bad = due.clone();
                bad[field] = wrong;
                assert!(payout_row(route, &bad).is_err());
            }
        }
    }

    #[test]
    fn payment_terminal_edges_match_the_remaining_selected_page_even_when_uncredited() {
        let (_, _, credited) = sample();
        // A page can end immediately before either edge. The payment
        // header and the next acceptance page verify the omitted suffix.
        for ids in [vec![], vec![h(5)], vec![h(5),h(6),h(7)]] {
            check_tail(&VecDeque::from(ids), credited.end).unwrap();
        }
        let tail = VecDeque::from([h(5),h(6)]);
        for end in [End::AtTip, End::Continue(h(8)), End::Unaccepted(h(5)), End::Ambiguous(h(6))] {
            assert!(check_tail(&tail, end).is_err());
        }
        assert!(check_tail(&VecDeque::from([h(5),h(8)]), credited.end).is_err());
        assert!(check_tail(&VecDeque::from([h(8)]), credited.end).is_err());
        check_tail(&tail, End::Ambiguous(h(5))).unwrap();
        check_tail(&VecDeque::from([h(5)]), End::Unaccepted(h(5))).unwrap();
        check_tail(&VecDeque::new(), End::AtTip).unwrap();
    }

    #[test]
    fn payment_path_rejects_detached_repeated_or_post_tip_steps_and_preserves_missing_history() {
        let page = |blocks| PathPage::new(vec![], blocks, vec![]);
        let check = |path: &PathPage| check_selected_page(path, h(4), h(7), false);
        check(&page(vec![h(5)])).unwrap();
        check(&page(vec![h(5),h(6),h(7)])).unwrap();
        assert_eq!(unavailable(&check(&page(vec![])).unwrap_err()), Some("historyUnavailable"));
        for ids in [vec![h(4)], vec![h(6),h(5),h(6)], vec![h(7),h(8)], vec![Hash64::default()]] {
            assert_eq!(unavailable(&check(&page(ids)).unwrap_err()), None);
        }
        let mut path = page(vec![h(5),h(6)]);
        path.removed_chain_block_hashes.push(h(4));
        assert!(check(&path).is_err());
        path.removed_chain_block_hashes.clear();
        let group = |block| crate::RpcAcceptedTransactionIds { accepting_block_hash:block, accepted_transaction_ids:vec![h(80)] };
        path.accepted_transaction_ids.push(group(h(5)));
        assert!(check_selected_page(&path,h(4),h(7),true).is_err());
        path.accepted_transaction_ids.push(group(h(8)));
        assert!(check_selected_page(&path,h(4),h(7),true).is_err());
        path.accepted_transaction_ids[1] = group(h(6));
        check_selected_page(&path,h(4),h(7),true).unwrap();
        assert!(check(&path).is_err());
    }

    #[test]
    fn payment_terminal_classification_rechecks_the_complete_coinbase_batch() {
        use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_spk, tx::TransactionOutput};
        let (q, _, b) = sample();
        let output = |amount| TransactionOutput::new(amount, p2pkh_mldsa87_spk(&q.signer.as_bytes()));
        let position = &b.steps[0].position;
        let key = Route::from(q).key();
        let mut outputs = vec![output(1),output(2),output(b.row.amount)];
        let unique = position.proceeds_output_index(key, b.row, &outputs).unwrap();
        assert_eq!(unique, Some(2));
        output_matches(End::Unaccepted(h(5)), h(31), unique).unwrap();
        output_matches(b.end, h(31), unique).unwrap();
        assert!(output_matches(b.end, h(32), unique).is_err());
        assert!(output_matches(b.end, h(31), Some(1)).is_err());
        assert!(output_matches(End::Ambiguous(h(5)), h(31), unique).is_err());
        outputs.push(output(b.row.amount));
        let duplicate = position.proceeds_output_index(key, b.row, &outputs).unwrap();
        assert_eq!(duplicate, None);
        output_matches(End::Ambiguous(h(5)), h(31), duplicate).unwrap();
        assert!(output_matches(End::Unaccepted(h(5)), h(31), duplicate).is_err());
        assert!(output_matches(b.end, h(31), duplicate).is_err());
        assert!(position.proceeds_output_index(key, b.row, &outputs[..2]).is_err());
    }

    #[test]
    fn refund_output_needs_the_first_accepted_coinbase_on_the_current_branch() {
        let parent_root = h(40);
        let accepted = |ids: Vec<Hash64>, removed: Vec<Hash64>, block| {
            let group = crate::RpcAcceptedTransactionIds { accepting_block_hash: block, accepted_transaction_ids: ids };
            PathPage::new(removed, vec![block], vec![group])
        };
        let ids = vec![h(41), h(42)];
        let root = chained_accepted_id_root(parent_root, ids.clone());
        let check = |path: PathPage| verify_coinbase_acceptance(&path, h(43), h(41), parent_root, root);
        assert!(check(accepted(ids.clone(), vec![], h(43))).is_ok());
        assert!(check(accepted(ids.clone(), vec![h(44)], h(43))).is_err());
        assert!(check(accepted(ids, vec![], h(45))).is_err());
        // The sorted ID root alone does not establish the coinbase slot.
        for wrong in [vec![h(42), h(41)], vec![h(41), h(41)], vec![h(41)], vec![]] {
            assert!(check(accepted(wrong, vec![], h(43))).is_err());
        }
    }

    #[test]
    fn exact_payment_page_preserves_the_obligation_on_old_peers_but_not_conflicts() {
        let (_, a, b) = sample();
        assert_eq!(Page::decode(&a.encode().unwrap()).unwrap(), a);
        let mut doc = b.encode().unwrap();
        assert_eq!(Page::decode(&doc).unwrap(), b);
        doc["extra"] = json!(true);
        assert!(Page::decode(&doc).is_err());
        let mut invalid = b.clone();
        invalid.steps.clear();
        assert!(Page::decode(&invalid.encode().unwrap()).is_err());
        assert_eq!(
            unavailable(&RpcError::General(format!("unknown view '{PAYMENT_VIEW}' (fence-schedule, ...)"))),
            Some("unsupported")
        );
        assert_eq!(unavailable(&missing()), Some("historyUnavailable"));
        for e in [corrupt(), changed(), RpcError::General("unrelated".into())] {
            assert_eq!(unavailable(&e), None);
        }
    }

    #[test]
    fn direct_trade_page_rejects_refund_identity_deferred_queue_and_replaced_child() {
        let (q, _, mut page) = sample();
        let key = palw_model_refund_payout_key_v1(&q.transaction);
        let route = Route { transaction: key, trade: true, accepting: h(4), parent: h(3), child: Some(h(5)), ..Route::from(q) };
        page.request.transaction = key;
        let check = |p: &Page, r: Route| Cursor::new(r).check(p, r, h(24), 80, false);
        assert!(check(&page, route).is_ok());
        let doc = page.named(true).unwrap();
        assert_eq!(Page::decode_named(&doc, true).unwrap(), page);
        assert!(Page::decode(&doc).is_err());
        assert!(check(&page, Route { child: Some(h(81)), ..route }).is_err());
        assert!(check(&page, Route { trade: false, ..route }).is_err());
        page.steps[0].position = Position::Payable(vec![(h(81), page.row)]);
        assert!(check(&page, route).is_err());
        page.steps[0].position = Position::Deferred(80);
        page.end = End::Continue(h(5));
        assert!(Cursor::new(route).check(&page, route, h(24), 80, None).is_err());
    }
}
