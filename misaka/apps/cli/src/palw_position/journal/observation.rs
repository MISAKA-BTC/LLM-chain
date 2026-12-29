//! Reconcile a retained packet without opening a signing or transport path.
//! In particular neither a spent input nor an RPC error implies acceptance.
use super::*;
mod scan;
mod movement;
mod cancellation;
use kaspa_consensus_core::palw_market_observation_v1::{Anchor, OrderCheckpoint, check_order_publication};
use kaspa_rpc_core::{
    GetPalwAcceptanceReadsRequest, GetPalwAcceptanceReadsResponse as Snapshot, GetVirtualChainFromBlockV2Response as Page,
    GetVirtualChainFromBlockResponse as IdPage, RpcDataVerbosityLevel, market_position::PositionPublication, mempool_observation::PoolObservation,
};

async fn publication(node: &NodeView, tip: Hash64) -> Result<PositionPublication, CliError> {
    let view = PositionPublication::read(&node.client, node.params.net, node.params.genesis.hash, tip)
        .await.map_err(rpc_failure)?;
    if !view.matches_params(&node.params) {
        return Err(error("receipt publication differs from local network parameters"));
    }
    Ok(view)
}

#[cfg(test)]
use misaka_palw_sdk::moe3_settlement::same_order_sample;

async fn snapshot(node: &NodeView, r: &Review) -> Result<Snapshot, CliError> {
    let outpoints = r.inputs.iter().map(|(op, _)| format!("{}:{}", op.transaction_id, op.index)).collect();
    let read = node
        .client
        .get_palw_acceptance_reads(GetPalwAcceptanceReadsRequest { outpoints, reserve_blocks: vec![] })
        .await
        .map_err(rpc_failure)?;
    if !read.available || read.outpoints.len() != r.inputs.len() || !read.reserve_balances.is_empty() {
        return Err(error("incomplete POSITION funding observation"));
    }
    for ((point, entry), row) in r.inputs.iter().zip(&read.outpoints) {
        if row.outpoint != format!("{}:{}", point.transaction_id, point.index)
            || (row.present
                && (entry.amount != row.amount
                    || (entry.block_daa_score != 0 && entry.block_daa_score != row.block_daa_score)
                    || entry.is_coinbase != row.is_coinbase
                    || entry.script_public_key.version() != row.script_version
                    || faster_hex::hex_string(entry.script_public_key.script()) != row.script_hex))
        {
            return Err(error("original POSITION funding changed"));
        }
    }
    Ok(read)
}

pub(super) async fn check_before_send(node: &NodeView, r: &Review, order: Order, parent: Hash64) -> CliResult {
    let read = snapshot(node, r).await?;
    checked_daa(&read, parent, order.deadline, Some(node.virtual_daa))?;
    let mut pending = false;
    for ((point, entry), row) in r.inputs.iter().zip(&read.outpoints) {
        if row.present {
            continue;
        }
        if entry.block_daa_score != 0 || entry.is_coinbase {
            return Err(error("reserved POSITION input unavailable before dispatch"));
        }
        // Pending change is not visible to the virtual UTXO query yet. The
        // funding scan marks it with DAA zero. Authenticate the parent again.
        let parent = node.client.get_mempool_entry(point.transaction_id, false, false).await.map_err(rpc_failure)?;
        let tx = PoolObservation::checked_packet(point.transaction_id, false, parent).map_err(rpc_failure)?;
        if tx.is_coinbase()
            || tx
                .outputs
                .get(point.index as usize)
                .is_none_or(|out| out.value != entry.amount || out.script_public_key != entry.script_public_key)
        {
            return Err(error("unconfirmed POSITION funding source changed"));
        }
        pending = true;
    }
    if pending {
        refreshed_daa(node, parent, order.deadline, Some(node.virtual_daa)).await?;
    }
    crate::wallet::ordinary_locks::check_node(node, Some((parent, node.virtual_daa)), r.inputs.iter().map(|(point, _)| *point)).await
}

// The compact and verbose views must agree on every group, including
// empty groups. Looking up only our own ID would hide missing history.
fn check_ids(cursor: Hash64, ids: &IdPage, page: &Page) -> CliResult {
    if ids.removed_chain_block_hashes.as_slice() != page.removed_chain_block_hashes.as_slice()
        || ids.removed_chain_block_hashes.first().is_some_and(|h| *h != cursor)
        || ids.added_chain_block_hashes.as_slice() != page.added_chain_block_hashes.as_slice()
        || ids.accepted_transaction_ids.len() != ids.added_chain_block_hashes.len()
        || ids.accepted_transaction_ids.len() != page.chain_block_accepted_transactions.len()
    {
        return Err(error("inconsistent POSITION acceptance path"));
    }
    for ((block, group), rows) in ids.added_chain_block_hashes.iter().zip(&ids.accepted_transaction_ids)
        .zip(page.chain_block_accepted_transactions.iter())
    {
        if group.accepting_block_hash != *block
            || !group.accepted_transaction_ids.iter().copied().map(Some)
                .eq(rows.accepted_transactions.iter().map(|row| row.verbose_data.as_ref().and_then(|d| d.transaction_id)))
        {
            return Err(error("POSITION acceptance IDs differ from the transaction history"));
        }
    }
    Ok(())
}

#[derive(Default, PartialEq, Debug)]
struct History {
    pages: usize,
    seen: std::collections::BTreeSet<Hash64>,
    source_index: Option<u32>,
    review_removed: bool,
    first_child: Option<Hash64>,
    acceptance_child: Option<Hash64>,
    acceptance_ids: Option<Vec<Hash64>>,
    accepted_witnesses: std::collections::BTreeMap<Hash64, (Hash64, Hash64)>,
    through: Option<Hash64>,
    accepted: Option<(Hash64, Hash64)>,
}
impl History {
    fn append(&mut self, page: &Page, stamp: &Stamp) -> CliResult {
        if page.chain_block_accepted_transactions.len() != page.added_chain_block_hashes.len()
            || (self.through.is_some() && !page.removed_chain_block_hashes.is_empty())
        {
            return Err(error("inconsistent or moving POSITION acceptance page"));
        }
        for &block in page.removed_chain_block_hashes.iter() {
            if block == Hash64::default() || !self.seen.insert(block) {
                return Err(error("invalid POSITION removal path"));
            }
        }
        self.review_removed |= !page.removed_chain_block_hashes.is_empty();
        for (&accepting, group) in page.added_chain_block_hashes.iter().zip(page.chain_block_accepted_transactions.iter()) {
            if group.chain_block_header.hash != Some(accepting) || accepting == Hash64::default() || !self.seen.insert(accepting) {
                return Err(error("POSITION acceptance page differs from its header"));
            }
            self.first_child.get_or_insert(accepting);
            if self.accepted.is_some() { self.acceptance_child.get_or_insert(accepting); }
            self.through = Some(accepting);
            for row in &group.accepted_transactions {
                let data = row.verbose_data.as_ref().ok_or_else(|| error("missing accepted transaction details"))?;
                let id = data.transaction_id.ok_or_else(|| error("missing accepted transaction ID"))?;
                if id != stamp.txid {
                    continue;
                }
                if data.hash != Some(stamp.signed_hash) || self.accepted.is_some() {
                    return Err(error("duplicate POSITION acceptance or conflicting signed hash"));
                }
                let origin =
                    data.block_hash.filter(|h| *h != Hash64::default()).ok_or_else(|| error("missing POSITION source block"))?;
                self.accepted = Some((accepting, origin));
                if group.accepted_transactions.len() <= movement::MAX_IDS {
                    self.acceptance_ids = group.accepted_transactions.iter()
                        .map(|tx| tx.verbose_data.as_ref()?.transaction_id).collect();
                    self.accepted_witnesses = group.accepted_transactions.iter().filter_map(|tx| {
                        let data = tx.verbose_data.as_ref()?;
                        Some((data.transaction_id?, (data.block_hash?, data.hash?)))
                    }).collect();
                }
            }
        }
        Ok(())
    }
}

// Recover only the first transport attempt. A former review point must
// still be selected, and its first child must authenticate the original root.
pub(super) async fn unsubmitted(
    node: &NodeView, r: &Review, stamp: &Stamp, session: &kaspa_wrpc_client::client::ReadSession, import: Option<u64>,
) -> Result<Hash64, CliError> {
    let tip = sink(node).await?;
    let (history, current) = scan::walk(node, r.parent, stamp, tip, session, import).await?;
    if history.review_removed || history.accepted.is_some() || r.root.is_none() {
        return Err(error("POSITION review removed, root unavailable or original already selected"));
    }
    if let Some(child) = history.first_child {
        let old = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, child)
            .await.map_err(error)?;
        if old.parent != r.parent || Some(old.state_root) != r.root {
            return Err(error("original POSITION parent or state root changed"));
        }
    } else if current != r.parent {
        return Err(error("missing POSITION review successor"));
    }
    Ok(current)
}

async fn verify_source(node: &NodeView, result: &mut History, stamp: &Stamp, tx: &Transaction) -> CliResult {
    if let Some((_, origin)) = result.accepted {
        let rpc = node.client.get_block(origin, true).await.map_err(rpc_failure)?;
        if rpc.verbose_data.as_ref().is_some_and(|v| v.is_header_only) || rpc.transactions.is_empty() {
            let mut d = kaspa_rpc_core::error::RpcDiagnostic::new(
                DiagnosticCode::NativeUnavailable, RetryClass::AfterRecovery,
                "Missing POSITION source body. Retry with retained or archival history without re-signing.".into(),
            );
            d.parent = result.through;
            d.sources.push(origin.to_string());
            return Err(rpc_failure(kaspa_rpc_core::RpcError::Diagnostic(Box::new(d))));
        }
        if rpc.header.hash != origin {
            return Err(error("POSITION source RPC header identifier changed"));
        }
        let block = kaspa_consensus_core::block::Block::try_from(rpc).map_err(error)?;
        kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, origin)
            .map_err(|_| error("POSITION source block unavailable or inconsistent"))?;
        let mut found = block.transactions.iter().enumerate().filter(|(_, item)| item.id() == stamp.txid);
        let (index, actual) = found.next().ok_or_else(|| error("POSITION packet absent from source block"))?;
        if index == 0 || found.next().is_some()
            || !actual.id_is_current()
            || borsh::to_vec(actual).map_err(error)? != borsh::to_vec(tx).map_err(error)?
        {
            return Err(error("POSITION source block differs from the retained signed packet"));
        }
        result.source_index = Some(u32::try_from(index).map_err(error)?);
    }
    Ok(())
}

// A pure retreat has no last added block. Retain the endpoint that
// the dual-projection walk verified, independently of the returned IDs.
struct VerifiedWithdrawal {
    tip: Hash64,
    path: IdPage,
}

fn compare_acceptance(
    prior: Option<Option<Acceptance>>, current: Option<Acceptance>, path: Option<&VerifiedWithdrawal>, tip: Hash64,
) -> Result<&'static str, CliError> {
    let Some(prior) = prior else { return Ok("noPriorObservation") };
    if current == prior { return Ok("unchanged"); }
    let Some(old) = prior else { return Ok("newlySelected") };
    if current.is_some_and(|a| a.accepting == old.accepting) {
        return Err(error("POSITION source changed within the same accepting block"));
    }
    // A missing/pruned response is not a withdrawal. Keep the previous
    // cursor until the RPC can show a complete removal to this exact tip.
    let Some(VerifiedWithdrawal { tip: checked, path }) = path else { return Ok("historyUnavailable") };
    if path.removed_chain_block_hashes.first() != Some(&old.accepting)
        || *checked != tip || path.added_chain_block_hashes.last().is_some_and(|&end| end != tip)
        || path.added_chain_block_hashes.contains(&old.accepting)
        || path.removed_chain_block_hashes.contains(&tip)
        || current.is_some_and(|a| !path.added_chain_block_hashes.contains(&a.accepting))
    {
        return Ok("historyUnavailable");
    }
    Ok(if current.is_some() { "reaccepted" } else { "removed" })
}

async fn reviewed_orders(
    node: &NodeView, view: &PositionPublication, primary: Option<Hash64>, old: Option<Hash64>, previous: Option<Anchor>,
) -> Result<[(Option<Value>, Value, Value); 2], CliError> {
    let mut results = [(None, Value::Null, Value::Null), (None, Value::Null, Value::Null)];
    // One resident observation permit per server. Complete each review
    // before opening the next. The caller brackets both with the same view.
    for (out, id) in results.iter_mut().zip([primary, old]) {
        if let Some(id) = id {
            let (doc, payment, trades, _) = misaka_palw_sdk::moe3_settlement::read_order_payments_at(
                &node.client, &node.params, view, id, previous,
            ).await.map_err(rpc_failure)?;
            *out = (Some(doc), payment, trades);
        }
    }
    Ok(results)
}

async fn order_result(
    node: &NodeView, tip: Hash64, order: Option<Hash64>, previous: Option<Anchor>,
) -> Result<Option<Value>, CliError> {
    let Some(id) = order else { return Ok(None) };
    misaka_palw_sdk::moe3_settlement::read_order_settlement(&node.client, &node.params, tip, id, previous)
        .await.map(Some).map_err(rpc_failure)
}

async fn pool_status(node: &NodeView, stamp: &Stamp, tx: &Transaction) -> Result<PoolObservation, CliError> {
    let reply = node.client.get_mempool_entry(stamp.txid, false, false).await;
    PoolObservation::signed(tx, reply).map_err(rpc_failure)
}

// Keep the original two-value field for legacy readers. The reason is an
// independent observation, never evidence of rejection or an unused grant.
fn pool_label(pool: PoolObservation) -> &'static str {
    if pool == PoolObservation::Present { "same-signed-packet" } else { "unconfirmed" }
}

fn check_receipt_evidence(unused: bool, selected: bool, in_pool: bool, input_present: bool) -> CliResult {
    if unused && (selected || in_pool) || selected && input_present {
        return Err(error("signed packet conflicts with its dispatch or original inputs; preserve the journal and repeat the read"));
    }
    Ok(())
}

/// Service carriers use the same bounded history, witness check and durable
/// comparison as POSITION. No market effects are inferred for these packets.
pub(crate) async fn service_acceptance(
    node: &NodeView, dir: &Path, operation: Hash64, binding: Hash64, parent: Hash64, tx: &Transaction,
    mut report: Value, remember: bool, unchanged: impl Fn() -> CliResult,
) -> CliResult {
    let stamp = Stamp { operation, review:binding, txid:tx.id(), signed_hash:hash(tx) };
    // A read-only caller still needs the original endpoint's withdrawal
    // evidence. It never advances a saved observation on another reader's behalf.
    let cursor = comparison::Comparison::open(dir,node,&stamp)?;
    let prior = cursor.previous_acceptance();
    report["comparisonMode"] = json!(if remember { "remember" } else { "read-only" });
    let session = node.client.read_session();
    let start = sink(node).await?;
    let epoch = misaka_palw_sdk::resident_job::checked_import(&node.client,&node.params).await.map_err(error)?;
    let (mut history,tip) = scan::walk(node,parent,&stamp,start,&session,epoch).await?;
    let view = publication(node, tip).await?;
    if view.import_epoch() != epoch { return Err(error("receipt import changed during the history read")); }
    verify_source(node,&mut history,&stamp,tx).await?;
    let selected = match (history.accepted, history.source_index) {
        (Some((accepting,source)),Some(source_index)) => Some(Acceptance { accepting,source,source_index }),
        (None,None) => None,
        _ => return Err(error("incomplete service acceptance")),
    };
    if report.get("policyObservation").is_some() && (report["policyObservation"]["tip"] != json!(tip)
        || report["policyObservation"]["importEpoch"] != json!(epoch.map(|v|v.to_string()))
        || report["policyObservation"]["virtualGeneration"] != json!(view.virtual_generation().map(|v|v.to_string()))) {
        return Err(error("account snapshot changed during receipt read"));
    }
    if report["kind"] == "service-packet-receipt" && let Some(found) = selected {
        crate::paid_submission::manual_job::purpose(node,tx,parent,found.accepting,history.acceptance_child,operation,&mut report).await?;
    }
    let pool = pool_status(node,&stamp,tx).await?;
    // Presence is an observation of this ledger cut. Absence alone does
    // not identify the spender, authorize a replacement or prove acceptance.
    let outpoints: Vec<_> = tx.inputs.iter().map(|i|format!("{}:{}",i.previous_outpoint.transaction_id,i.previous_outpoint.index)).collect();
    let request = GetPalwAcceptanceReadsRequest { outpoints:outpoints.clone(),reserve_blocks:vec![] };
    let inspect = |read:Snapshot| -> Result<Value,CliError> {
        if !read.available { return Ok(Value::Null); }
        if read.sink != tip.to_string() || read.outpoints.len()!=outpoints.len() || !read.reserve_balances.is_empty()
            || read.outpoints.iter().zip(&outpoints).any(|(row,point)| &row.outpoint!=point) {
            return Err(error("input observation differs from selected receipt"));
        }
        Ok(json!({"virtualDaa":read.virtual_daa.to_string(),"outpoints":read.outpoints.iter().map(|row|
            json!({"point":row.outpoint,"present":row.present})).collect::<Vec<_>>()}))
    };
    let first = node.client.get_palw_acceptance_reads(request.clone()).await.map_err(rpc_failure)?;
    // Falcon carriers are explicitly exported before local dispatch.
    // The same verified bytes may therefore have arrived by another route.
    let exported_carrier = report["kind"].get("carrier").is_some();
    check_receipt_evidence(!exported_carrier && report["submission"] == "signed-not-dispatched", selected.is_some(),
        pool == PoolObservation::Present, first.available && first.outpoints.iter().any(|i| i.present))?;
    let clock = first.available.then_some(first.virtual_daa);
    let inputs = inspect(first)?;
    let path = match prior.flatten() {
        Some(old) if Some(old) != selected => scan::withdrawal(node, old.accepting, tip, &stamp, selected).await,
        _ => None,
    };
    let change = compare_acceptance(prior,selected,path.as_ref(),tip)?;
    let header = node.client.get_block(tip,false).await.map_err(rpc_failure)?.header;
    let verified = kaspa_consensus_core::header::Header::try_from(&header).map_err(rpc_failure)?;
    let last = inspect(node.client.get_palw_acceptance_reads(request).await.map_err(rpc_failure)?)?;
    let after = publication(node, tip).await?;
    if inputs != last || view != after
        || header.hash != tip || kaspa_consensus_core::hashing::header::hash(&verified) != tip
        || misaka_palw_sdk::resident_job::checked_import(&node.client,&node.params).await.map_err(error)? != epoch
        || view.selected_daa().is_some_and(|daa| daa != header.daa_score)
        || clock.is_some_and(|daa| view.check_again(&after, header.daa_score, daa).is_err())
        || sink(node).await? != tip || !node.client.same_read_session(&session)
    {
        return Err(error("service receipt publication changed; repeat the original read"));
    }
    report["inputObservation"] = inputs;
    report["transaction"] = json!(stamp.txid);
    report["signedHash"] = json!(stamp.signed_hash);
    report["mempool"] = json!(pool_label(pool));
    report["mempoolLookup"] = json!(pool.reason());
    report["selectedAcceptance"] = json!(selected);
    report["acceptanceComparison"] = json!({"previous":prior.flatten(),"status":change,
        "lastWithdrawn":cursor.last_withdrawn(selected,change != "historyUnavailable")});
    report["observed"] = json!({"tip":tip,"headerCommitment":header.palw_state_root,
        "importEpoch":epoch.map(|v|v.to_string()),"virtualGeneration":view.virtual_generation().map(|v|v.to_string()),
        "originalParentRemoved":history.review_removed});
    let next = (change != "historyUnavailable" && header.palw_state_root != Hash64::default())
        .then_some(comparison::Update::Movement((tip,header.palw_state_root)));
    let prior_delivery = prior.flatten().is_some() || cursor.last_withdrawn(selected,false).is_some();
    let deliver = || {
        use std::io::Write;
        unchanged()?;
        if exported_carrier {
            crate::paid_submission::falcon::observe_carrier_delivery(
                dir,operation,binding,tx,&mut report,selected.is_some() || pool == PoolObservation::Present,prior_delivery,remember,
            )?;
        }
        let mut out = std::io::stdout().lock();
        writeln!(out, "{report}").and_then(|_| out.flush()).map_err(error)
    };
    cursor.commit_with_credits(if remember { next } else { None },selected,None,deliver)
}

pub(super) async fn observe(
    node: &NodeView,
    r: &Review,
    order: Order,
    stamp: &Stamp,
    stage: &str,
    tx: &Transaction,
    previous: Option<Anchor>,
    saved: Option<&OrderCheckpoint>,
    prior: Option<Option<Acceptance>>,
) -> Result<(Value, Option<comparison::Update>, Option<Acceptance>), CliError> {
    let (order_id, replaced_id) = match order.side {
        Side::Limit { .. } => (Some(stamp.txid), None),
        Side::Replace { target, .. } => (Some(stamp.txid), Some(target)),
        Side::Cancel { target, .. } => (Some(target), None),
        _ => (None, None),
    };
    // Discard the complete pass on a moving publication. No history row,
    // previous comparison, or input sample is carried across attempts.
    for pass in 0..2 {
        let session = node.client.read_session();
        let (start_tip, import) = tokio::try_join!(sink(node), publication_epoch(node))?;
        if start_tip == Hash64::default() { return Err(error("invalid POSITION receipt tip")); }
        let scan = scan::walk(node, r.parent, stamp, start_tip, &session, import).await;
        let (mut h, tip) = match scan {
            Err(e) if pass == 0 && e.diagnostic.as_ref().is_some_and(|d|
                d.parent == Some(start_tip) && d.code == DiagnosticCode::Conflict && d.retry == RetryClass::Replan) => continue,
            Err(mut e) => {
                e.msg.push_str(". POSITION history unverified. Retry with retained or archival history. Do not re-sign.");
                return Err(e);
            }
            Ok(result) => result,
        };
        // Only sample mutable UTXOs, pool, and order publication after
        // walking the historical prefix, against its actual end point.
        let view = publication(node, tip).await?;
        if view.import_epoch() != import { continue; }
        verify_source(node, &mut h, stamp, tx).await?;
        let first = snapshot(node, r).await?;
        if first.sink.parse::<Hash64>().map_err(error)? != tip { continue; }
        let reads = tokio::try_join!(
            pool_status(node, stamp, tx),
            reviewed_orders(node, &view, order_id, replaced_id, previous),
        );
        let (pool, [(settlement,primary_payment,trades),(replaced,old_payment,old_trades)]) = match reads {
            Err(e) if pass == 0 && e.diagnostic.as_ref().is_some_and(|d|
                d.parent == Some(tip) && d.code == DiagnosticCode::Conflict && d.retry == RetryClass::Replan) => continue,
            other => other?,
        };
        let mut movement = misaka_palw_sdk::moe3_position::movement::read_movement(&node.client, tip, r.payer, order)
            .await.map_err(rpc_failure)?;
        let mut order_observation = None;
        if let Some((_, accounts)) = &mut movement {
            let effect = movement::effect(node, r, order, tx, &h, &view).await?;
            accounts["effectConfirmed"] = effect["confirmed"].clone();
            accounts["effectObservation"] = effect;
        } else if order_id.is_some() {
            order_observation = Some(movement::effect(node, r, order, tx, &h, &view).await?);
        }
        let acceptance = match (h.accepted, h.source_index) {
            (Some((accepting, source)), Some(source_index)) => Some(Acceptance { accepting, source, source_index }),
            (None, None) => None,
            _ => return Err(error("incomplete POSITION source location")),
        };
        let path = match prior.flatten() {
            Some(old) if Some(old) != acceptance => {
                scan::withdrawal(node, old.accepting, tip, stamp, acceptance).await
            }
            _ => None,
        };
        // The body walk above can span a new publication even when the
        // selected tip and import epoch do not move. Sample the primary
        // order again. The replacement must match that same generation too.
        if let Some(current) = settlement.as_ref() {
            match order_result(node, tip, order_id, previous).await {
                Err(e) if pass == 0 && e.diagnostic.as_ref().is_some_and(|d|
                    d.parent == Some(tip) && d.code == DiagnosticCode::Conflict && d.retry == RetryClass::Replan) => continue,
                Err(e) => return Err(e),
                Ok(last) if last.as_ref() != Some(current) => continue,
                _ => {}
            }
        }
        if publication_epoch(node).await? != import || snapshot(node, r).await? != first || sink(node).await? != tip
            || !node.client.same_read_session(&session)
        {
            continue;
        }
        if let (Some(current), Some(old)) = (&settlement, &replaced)
            && let Err(why) = check_order_publication(current, old)
        {
            if pass == 0 { continue; }
            let mut d = kaspa_rpc_core::error::RpcDiagnostic::new(DiagnosticCode::Conflict, RetryClass::Replan, why.into());
            d.parent = Some(tip);
            return Err(rpc_failure(kaspa_rpc_core::RpcError::Diagnostic(Box::new(d))));
        }
        if let (Some((block, root)), Some((current, _))) = (previous, &movement)
            && block == tip && root != *current
        {
            return Err(error("POSITION account root changed at the same selected block"));
        }
        let remaining = first.outpoints.iter().filter(|row| row.present).count();
        check_receipt_evidence(stage == "signed-not-dispatched", acceptance.is_some(), pool == PoolObservation::Present, remaining > 0)?;
        let change = compare_acceptance(prior, acceptance, path.as_ref(), tip)?;
        if matches!(change, "historyUnavailable" | "removed") {
            let unavailable = json!({"status":change,"confirmed":null});
            if let Some((_, accounts)) = &mut movement {
                accounts["effectConfirmed"] = Value::Null;
                accounts["effectObservation"] = unavailable;
            } else if order_observation.is_some() {
                order_observation = Some(unavailable);
            }
        }
        let next = match (order_id, settlement.as_ref()) {
            (Some(id), Some(doc)) => misaka_palw_sdk::moe3_settlement::next_order_checkpoint(
                &node.params, tip, previous, saved, id, doc, replaced_id.zip(replaced.as_ref()),
            ).map_err(error)?.map(comparison::Update::Order),
            (None, None) => movement.as_ref().map(|(root, _)| comparison::Update::Movement((tip, *root))),
            _ => return Err(error("missing POSITION settlement result")),
        };
        if let (Some(effect), Some(doc)) = (&mut order_observation, &settlement) {
            movement::link_order(effect, order, r.payer, stamp.txid, doc, replaced.as_ref())?;
        }
        let next = next.filter(|_| change != "historyUnavailable");
        // Older peers may only publish the generation through the order
        // or the independently re-read action, never through the DAA.
        let generation = view.virtual_generation().map(|g|g.to_string())
            .or_else(|| settlement.as_ref()?.get("generation")?.as_str().map(str::to_owned));
        let mut result = json!({"operation":stamp.operation,"genesis":r.genesis,"network":r.network,"txid":stamp.txid,
            "signedHash":stamp.signed_hash,"feeSompi":r.fee,"submission":stage,"mempool":pool_label(pool),"mempoolLookup":pool.reason(),
            "review":{"block":r.parent,"root":r.root,"daa":r.daa,"removed":h.review_removed},
            "observed":{"tip":tip,"virtualDaa":first.virtual_daa,"deadline":order.deadline,
                "importEpoch":import.map(|n|n.to_string()),"virtualGeneration":generation,
                "withinOriginalWindow":palw_model_sell_window_v1(first.virtual_daa,order.deadline)==PalwModelSellWindowV1::Live,
                "inputsPresent":remaining,"inputCount":r.inputs.len()},
            "history":{"start":r.parent,"through":tip,"pages":h.pages,"complete":true},
            "selectedAcceptance":acceptance,
            "acceptanceComparison":{"previous":prior.flatten(),"status":change},
            "settlementOrder":order_id,"settlement":settlement,"readOnly":true,"resendAuthorized":false});
        if !trades.is_null() {result["orderPayments"]=trades;}
        if !old_trades.is_null() {result["replacedOrderPayments"]=old_trades;}
        if !primary_payment.is_null() { result["orderRefund"]=primary_payment; }
        if !old_payment.is_null() { result["replacedOrderRefund"]=old_payment; }
        if let Some((_, accounts)) = movement {
            result["movement"] = accounts;
        } else if let Some(effect) = order_observation {
            result["orderObservation"] = effect;
        }
        if let Some(old) = replaced {
            result["replacedOrder"] = json!(replaced_id);
            result["replacedSettlement"] = old;
        }
        // Keep the local reconstruction off the wire until the ordinary
        // action and the supplemental publication agree on this session.
        let local_steps = result.get_mut("orderObservation").and_then(Value::as_object_mut)
            .and_then(|row| row.remove("orderSteps")).filter(Value::is_object);
        if local_steps.is_some() && !result["orderObservation"]["assetEffect"].is_null() {
            result["orderObservation"]["orderStepsStatus"] = json!("unobserved");
        }
        let checkpoint = kaspa_rpc_core::market_action::ActionCheckpoint::export(&node.params, r.payer, tx, &result)
            .map_err(error)?;
        let refund = kaspa_rpc_core::market_action::ActionCheckpoint::export_refund(&node.params, r.payer, tx, &result)
            .map_err(error)?;
        let ordered = kaspa_rpc_core::market_action::ActionCheckpoint::export_ordered(&node.params, r.payer, tx, &result)
            .map_err(error)?;
        result["actionPublication"] = Value::Null;
        if let (Some(raw), Some(epoch)) = (refund.as_ref().or(checkpoint.as_ref()), import) {
            let pin = kaspa_rpc_core::market_action::ActionCheckpoint::parse(raw, node.params.net, stamp.txid).map_err(error)?;
            match node.client.read_market_action(&pin).await {
                Ok(doc) => {
                    if doc["status"] != "selected" || doc["tip"] != tip.to_string()
                        || doc["importEpoch"] != epoch.to_string()
                        || generation.as_deref().is_some_and(|g| doc["virtualGeneration"] != g)
                    {
                        continue;
                    }
                    result["observed"]["virtualGeneration"] = doc["virtualGeneration"].clone();
                    if let Some(payment)=doc.get("cancelledOrderRefund") {
                        let slot=if replaced_id.is_some() {"replacedOrderRefund"} else {"orderRefund"};
                        let prior=&result[slot];
                        if !prior.is_null() && (["orderId","cause","allocationBlock"].iter().any(|k| prior[*k]!=payment[*k])
                            || !prior["sompi"].is_null() && ["event","recipient","model","sompi","payoutKey","allocationRoot","beforeRoot","allocationDaa"]
                                .iter().any(|k|prior[*k]!=payment[*k])
                            || !prior["progress"].is_null() && !payment["progress"].is_null() && prior["progress"]!=payment["progress"]) {
                            return Err(error("POSITION cancellation refund changed during order review"))
                        }
                        if prior["sompi"].is_null() { result[slot]=payment.clone(); }
                        else if prior["progress"].is_null() && !payment["progress"].is_null() {
                            result[slot]["progress"]=payment["progress"].clone();
                            result[slot].as_object_mut().unwrap().remove("reason");
                        }
                    }
                    if refund.is_some() {
                        result["refundProgress"] = doc["refundProgress"].clone();
                        if let Some(reason) = doc.get("refundProgressReason") {
                            result["refundProgressReason"] = reason.clone();
                        }
                    }
                    if let (Some(steps), Some(daa)) = (local_steps, view.selected_daa())
                        && !result["orderObservation"]["assetEffect"].is_null()
                    {
                        // A complete nonce sequence may have a legacy action too. Keep
                        // the stronger local sequence when pinning intermediate effects.
                        let ordered_pin = ordered.as_deref().map(|raw| {
                            kaspa_rpc_core::market_action::ActionCheckpoint::parse(raw, node.params.net, stamp.txid)
                        }).transpose().map_err(error)?;
                        let steps_pin = ordered_pin.as_ref().unwrap_or(&pin);
                        match steps_pin.confirmed_order_steps_checkpoint(&node.client, &steps, &doc, daa).await {
                            Ok(raw) => {
                                result["orderObservation"]["orderSteps"] = steps;
                                result["orderObservation"]["orderStepsStatus"] = json!("matched");
                                result["stepsActionCheckpoint"] = json!(raw);
                            }
                            Err(e) if e.diagnostic().is_some_and(|d| d.code == DiagnosticCode::Conflict) && pass == 0 => continue,
                            Err(e) if kaspa_wrpc_client::error::rpc_error_is_connection_loss(&e) => return Err(rpc_failure(e)),
                            Err(e) => {
                                let Some(reason) = kaspa_rpc_core::market_action::ActionCheckpoint::order_steps_absence(&e)
                                    else { return Err(rpc_failure(e)) };
                                result["orderObservation"]["orderStepsStatus"] = json!(reason);
                            }
                        }
                    }
                    result["actionPublication"] = json!({"kind":doc["kind"],"matched":true,
                        "importEpoch":doc["importEpoch"],"virtualGeneration":doc["virtualGeneration"]});
                }
                Err(e) if e.diagnostic().is_some_and(|d| d.code == DiagnosticCode::Conflict) && pass == 0 => continue,
                Err(e) if e.diagnostic().is_some_and(|d| !matches!(d.code,
                    DiagnosticCode::Unsupported | DiagnosticCode::OutsideWindow | DiagnosticCode::NotFinalized | DiagnosticCode::NativeUnavailable))
                    || kaspa_wrpc_client::error::rpc_error_is_transient_transport(&e) => return Err(rpc_failure(e)),
                // Old peers may only expose the authenticated carriages. Never
                // infer the supplemental publication from their tip or DAA.
                Err(e) => result["actionPublication"] = json!({"matched":null,"reason":e.to_string(),
                    "virtualGeneration":null,"resendAuthorized":false}),
            }
            if !node.client.same_read_session(&session) || publication_epoch(node).await? != import
                || snapshot(node, r).await? != first || sink(node).await? != tip || !node.client.same_read_session(&session)
            {
                continue;
            }
        }
        let after = publication(node, tip).await?;
        if view != after || view.selected_daa().is_some_and(|daa| view.check_again(&after, daa, first.virtual_daa).is_err())
            || sink(node).await? != tip || !node.client.same_read_session(&session)
        {
            continue;
        }
        if checkpoint.is_some() {
            if let Some(raw) = ordered {
                result["orderedActionCheckpoint"] = json!(raw);
            }
            if let Some(raw) = refund {
                result["refundActionCheckpoint"] = json!(raw);
            }
        }
        // The order-origin reader may have authenticated a cancellation
        // even if a different writer or a missing carriage blocked replay.
        if let Some(selected) = acceptance {
            cancellation::attach(node, r, order, tx, stamp, selected, &mut result)?;
        }
        result["actionCheckpoint"] = json!(checkpoint);
        return Ok((result, next, acceptance));
    }
    Err(error("POSITION receipt view changed; retry the read without re-signing"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::{
        RpcChainBlockAcceptedTransactions, RpcOptionalHeader, RpcOptionalTransaction, RpcOptionalTransactionVerboseData,
    };
    #[test]
    fn pool_miss_and_unavailable_reads_remain_distinct_without_claiming_a_send() {
        for (pool, reason) in [(PoolObservation::Missing, "notFound"), (PoolObservation::LegacyUnknown, "unobserved"),
            (PoolObservation::Unsupported, "unsupported")]
        {
            assert_eq!(pool_label(pool), "unconfirmed");
            assert_eq!(pool.reason(), reason);
        }
        assert_eq!(pool_label(PoolObservation::Present), "same-signed-packet");
    }

    #[test]
    fn receipt_does_not_advance_past_conflicting_inputs_or_an_unused_dispatch() {
        for (unused, selected, pool, present) in [(true,true,false,false), (true,false,true,false), (false,true,false,true)] {
            assert!(check_receipt_evidence(unused,selected,pool,present).is_err());
        }
        for (unused, selected, pool, present) in [(true,false,false,true), (false,false,false,false), (false,true,false,false)] {
            assert!(check_receipt_evidence(unused,selected,pool,present).is_ok());
        }
    }

    #[test]
    fn orders_and_replacements_must_share_the_receipt_generation_and_selected_clock() {
        let row = json!({"daa":"13","generation":"9007199254740993"});
        assert!(same_order_sample(Some(13), Some(9_007_199_254_740_993), &row));
        assert!(!same_order_sample(Some(13), Some(9_007_199_254_740_992), &row));
        assert!(!same_order_sample(Some(14), Some(9_007_199_254_740_993), &row));
        assert!(same_order_sample(None, None, &row));
        assert!(same_order_sample(Some(13), Some(4), &json!({"daa":"13","status":"pending"})));
        assert!(!same_order_sample(Some(13), Some(4), &json!({"daa":"13","generation":4})));
    }

    pub(super) fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    pub(super) fn page(accepting: u64, signed: u64) -> Page {
        let tx = RpcOptionalTransaction {
            version: None,
            inputs: vec![],
            outputs: vec![],
            lock_time: None,
            subnetwork_id: None,
            gas: None,
            payload: None,
            mass: None,
            verbose_data: Some(RpcOptionalTransactionVerboseData {
                transaction_id: Some(h(3)),
                hash: Some(h(signed)),
                compute_mass: None,
                block_hash: Some(h(9)),
                block_time: None,
            }),
        };
        Page {
            removed_chain_block_hashes: vec![].into(),
            added_chain_block_hashes: vec![h(accepting)].into(),
            chain_block_accepted_transactions: vec![RpcChainBlockAcceptedTransactions {
                chain_block_header: RpcOptionalHeader { hash: Some(h(accepting)), ..Default::default() },
                accepted_transactions: vec![tx],
            }]
            .into(),
        }
    }
    pub(super) fn stamp() -> Stamp {
        Stamp { operation: h(1), review: h(2), txid: h(3), signed_hash: h(4) }
    }
    #[test]
    fn purpose_uses_first_child_after_acceptance_across_pages() {
        let mut history = History::default();
        history.append(&page(10,4),&stamp()).unwrap();
        assert_eq!(history.acceptance_child,None);
        for block in [11,12] {
            let mut next = page(block,4);
            std::sync::Arc::make_mut(&mut next.chain_block_accepted_transactions)[0].accepted_transactions.clear();
            history.append(&next,&stamp()).unwrap();
        }
        assert_eq!(history.acceptance_child,Some(h(11)));
    }

    #[test]
    fn compact_and_verbose_paths_must_match_before_a_receipt_can_advance() {
        let page = page(10, 4);
        let mut ids = IdPage::new(vec![], vec![h(10)], vec![kaspa_rpc_core::RpcAcceptedTransactionIds {
            accepting_block_hash: h(10), accepted_transaction_ids: vec![h(3)],
        }]);
        check_ids(h(6), &ids, &page).unwrap();
        ids.accepted_transaction_ids[0].accepted_transaction_ids.push(h(7));
        assert!(check_ids(h(6), &ids, &page).is_err());
        ids.accepted_transaction_ids[0].accepted_transaction_ids = vec![h(7)];
        assert!(check_ids(h(6), &ids, &page).is_err());
        ids.accepted_transaction_ids[0].accepted_transaction_ids = vec![h(3)];
        ids.accepted_transaction_ids[0].accepting_block_hash = h(12);
        assert!(check_ids(h(6), &ids, &page).is_err());
    }

    #[test]
    fn restart_requires_observed_removal_before_reporting_reacceptance() {
        let old = Acceptance { accepting: h(6), source: h(5), source_index: 1 };
        let new = Acceptance { accepting: h(7), ..old };
        let path = VerifiedWithdrawal { tip: h(8), path: IdPage::new(vec![h(6)], vec![h(7), h(8)], vec![]) };
        let prior = Some(Some(old));
        assert_eq!(compare_acceptance(None, Some(old), None, h(8)).unwrap(), "noPriorObservation");
        assert_eq!(compare_acceptance(Some(None), Some(old), None, h(8)).unwrap(), "newlySelected");
        assert_eq!(compare_acceptance(prior, Some(old), None, h(8)).unwrap(), "unchanged");
        assert_eq!(compare_acceptance(prior, None, None, h(8)).unwrap(), "historyUnavailable");
        assert_eq!(compare_acceptance(prior, Some(new), Some(&path), h(9)).unwrap(), "historyUnavailable");
        assert_eq!(compare_acceptance(prior, None, Some(&path), h(8)).unwrap(), "removed");
        assert_eq!(compare_acceptance(prior, Some(new), Some(&path), h(8)).unwrap(), "reaccepted");
        let retreat = VerifiedWithdrawal { tip: h(5), path: IdPage::new(vec![h(6)], vec![], vec![]) };
        assert_eq!(compare_acceptance(prior, None, Some(&retreat), h(5)).unwrap(), "removed");
        assert_eq!(compare_acceptance(prior, None, Some(&retreat), h(4)).unwrap(), "historyUnavailable");
        assert_eq!(compare_acceptance(prior, Some(new), Some(&retreat), h(5)).unwrap(), "historyUnavailable");
        let rebound = Acceptance { source_index: 2, ..old };
        assert!(compare_acceptance(prior, Some(rebound), Some(&path), h(8)).is_err());
    }

    #[test]
    fn origin_is_not_the_accepting_block_and_a_later_duplicate_aborts() {
        let mut state = History::default();
        let mut first = page(10, 4);
        first.removed_chain_block_hashes = vec![h(6)].into();
        state.append(&first, &stamp()).unwrap();
        assert!(state.review_removed);
        assert_eq!(state.accepted, Some((h(10), h(9))));
        assert!(state.append(&page(11, 4), &stamp()).is_err());
    }
    #[test]
    fn same_id_wrong_witness_or_missing_page_rows_are_not_absence() {
        assert!(History::default().append(&page(10, 5), &stamp()).is_err());
        let mut incomplete = page(10, 4);
        incomplete.chain_block_accepted_transactions = vec![].into();
        assert!(History::default().append(&incomplete, &stamp()).is_err());
        let mut rebound = page(10, 4);
        rebound.added_chain_block_hashes = vec![h(11)].into();
        assert!(History::default().append(&rebound, &stamp()).is_err());
    }
}
