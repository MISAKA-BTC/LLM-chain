//! Reconcile a retained packet without opening a signing or transport path.
//! In particular neither a spent input nor an RPC error implies acceptance.
use super::*;
use kaspa_consensus_core::palw_market_observation_v1::{Anchor, OrderCheckpoint, check_order_publication};
use kaspa_rpc_core::{
    GetPalwAcceptanceReadsRequest, GetPalwAcceptanceReadsResponse as Snapshot, GetVirtualChainFromBlockV2Response as Page,
    GetVirtualChainFromBlockResponse as IdPage, RpcDataVerbosityLevel,
};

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

pub(super) async fn check_before_send(node: &NodeView, r: &Review, order: Order) -> CliResult {
    let read = snapshot(node, r).await?;
    checked_daa(&read, r.parent, order.deadline, Some(r.daa))?;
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
        let tx = Transaction::try_from(parent.transaction).map_err(error)?;
        if tx.id() != point.transaction_id
            || !tx.id_is_current()
            || tx.is_coinbase()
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
        refreshed_daa(node, r.parent, order.deadline, Some(r.daa)).await?;
    }
    crate::wallet::ordinary_locks::check(node, Some((r.parent, r.daa)), r.inputs.iter().map(|(point, _)| *point)).await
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
    seen: std::collections::BTreeSet<Hash64>,
    source_index: Option<u32>,
    review_removed: bool,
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
            }
        }
        Ok(())
    }
}

async fn history(node: &NodeView, r: &Review, stamp: &Stamp, tip: Hash64, tx: &Transaction) -> Result<History, CliError> {
    let mut result = History::default();
    let mut cursor = r.parent;
    // Bound the observation effort. A partial page sequence is never proof of absence.
    for _ in 0..16 {
        if cursor == tip {
            break;
        }
        let (ids, page) = tokio::try_join!(
            node.client.get_virtual_chain_from_block(cursor, true, Some(0)),
            node.client.get_virtual_chain_from_block_v2(cursor, Some(RpcDataVerbosityLevel::Low), Some(0)),
        ).map_err(rpc_failure)?;
        check_ids(cursor, &ids, &page)?;
        if cursor == r.parent && ids.removed_chain_block_hashes.is_empty() {
            result.seen.insert(cursor);
        }
        result.append(&page, stamp)?;
        if page.added_chain_block_hashes.is_empty() {
            if !page.removed_chain_block_hashes.is_empty() {
                return Err(error("review parent no longer selected; successor history pending"));
            }
            break;
        }
        let next = result.through.ok_or_else(|| error("missing POSITION acceptance frontier"))?;
        if next == cursor {
            return Err(error("non-advancing POSITION acceptance page"));
        }
        cursor = next;
    }
    if cursor != tip {
        return Err(error("POSITION acceptance history incomplete; preserve the original packet"));
    }
    if let Some((_, origin)) = result.accepted {
        let rpc = node.client.get_block(origin, true).await.map_err(rpc_failure)?;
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
    Ok(result)
}

fn compare_acceptance(
    prior: Option<Option<Acceptance>>, current: Option<Acceptance>, path: Option<&IdPage>, tip: Hash64,
) -> Result<&'static str, CliError> {
    let Some(prior) = prior else { return Ok("noPriorObservation") };
    if current == prior { return Ok("unchanged"); }
    let Some(old) = prior else { return Ok("newlySelected") };
    if current.is_some_and(|a| a.accepting == old.accepting) {
        return Err(error("POSITION source changed within the same accepting block"));
    }
    // A missing/pruned response is not a withdrawal. Keep the previous
    // cursor until the RPC can show a complete removal to this exact tip.
    let Some(path) = path else { return Ok("historyUnavailable") };
    if path.removed_chain_block_hashes.first() != Some(&old.accepting)
        || path.added_chain_block_hashes.last() != Some(&tip)
        || path.added_chain_block_hashes.contains(&old.accepting)
        || path.removed_chain_block_hashes.contains(&tip)
        || current.is_some_and(|a| !path.added_chain_block_hashes.contains(&a.accepting))
    {
        return Ok("historyUnavailable");
    }
    Ok(if current.is_some() { "reaccepted" } else { "removed" })
}

async fn order_result(
    node: &NodeView, tip: Hash64, order: Option<Hash64>, previous: Option<Anchor>,
) -> Result<Option<Value>, CliError> {
    let Some(id) = order else { return Ok(None) };
    misaka_palw_sdk::moe3_settlement::read_order_settlement(&node.client, &node.params, tip, id, previous)
        .await.map(Some).map_err(rpc_failure)
}

async fn pool_status(node: &NodeView, stamp: &Stamp, tx: &Transaction) -> Result<&'static str, CliError> {
    let Ok(entry) = node.client.get_mempool_entry(stamp.txid, false, false).await else { return Ok("unconfirmed") };
    let current = Transaction::try_from(entry.transaction).map_err(error)?;
    if borsh::to_vec(&current).map_err(error)? != borsh::to_vec(tx).map_err(error)? {
        return Err(error("mempool has different signed bytes for this POSITION ID"));
    }
    Ok("same-signed-packet")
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
) -> Result<(Value, Option<OrderCheckpoint>, Option<Acceptance>), CliError> {
    let (order_id, replaced_id) = match order.side {
        Side::Limit { .. } => (Some(stamp.txid), None),
        Side::Replace { target, .. } => (Some(stamp.txid), Some(target)),
        Side::Cancel { target, .. } => (Some(target), None),
        _ => (None, None),
    };
    // Discard the complete pass on a moving publication. No history row,
    // previous comparison, or input sample is carried across attempts.
    for pass in 0..2 {
        let (first, selected) = tokio::try_join!(snapshot(node, r), sink(node))?;
        let tip = first.sink.parse::<Hash64>().map_err(error)?;
        if tip == Hash64::default() { return Err(error("invalid POSITION receipt tip")); }
        if selected != tip { continue; }
        let reads = tokio::try_join!(
            pool_status(node, stamp, tx),
            history(node, r, stamp, tip, tx),
            order_result(node, tip, order_id, previous),
            order_result(node, tip, replaced_id, previous),
        );
        let (pool, h, settlement, replaced) = match reads {
            Err(e) if pass == 0 && e.diagnostic.as_ref().is_some_and(|d|
                d.parent == Some(tip) && d.code == DiagnosticCode::Conflict && d.retry == RetryClass::Replan) => continue,
            other => other?,
        };
        let acceptance = match (h.accepted, h.source_index) {
            (Some((accepting, source)), Some(source_index)) => Some(Acceptance { accepting, source, source_index }),
            (None, None) => None,
            _ => return Err(error("incomplete POSITION source location")),
        };
        let path = match prior.flatten() {
            Some(old) if Some(old) != acceptance => {
                node.client.get_virtual_chain_from_block(old.accepting, false, Some(0)).await.ok()
            }
            _ => None,
        };
        if snapshot(node, r).await? != first || sink(node).await? != tip { continue; }
        if let (Some(current), Some(old)) = (&settlement, &replaced)
            && let Err(why) = check_order_publication(current, old)
        {
            if pass == 0 { continue; }
            let mut d = kaspa_rpc_core::error::RpcDiagnostic::new(DiagnosticCode::Conflict, RetryClass::Replan, why.into());
            d.parent = Some(tip);
            return Err(rpc_failure(kaspa_rpc_core::RpcError::Diagnostic(Box::new(d))));
        }
        let remaining = first.outpoints.iter().filter(|row| row.present).count();
        if remaining > 0 && h.accepted.is_some() {
            return Err(error("accepted POSITION packet still has an unspent original input"));
        }
        let change = compare_acceptance(prior, acceptance, path.as_ref(), tip)?;
        let next = match (order_id, settlement.as_ref()) {
            (Some(id), Some(doc)) => misaka_palw_sdk::moe3_settlement::next_order_checkpoint(
                &node.params, tip, previous, saved, id, doc, replaced_id.zip(replaced.as_ref()),
            ).map_err(error)?,
            (None, None) => None,
            _ => return Err(error("missing POSITION settlement result")),
        };
        let next = next.filter(|_| change != "historyUnavailable");
        let mut result = json!({"operation":stamp.operation,"genesis":r.genesis,"network":r.network,"txid":stamp.txid,
            "signedHash":stamp.signed_hash,"feeSompi":r.fee,"submission":stage,"mempool":pool,
            "review":{"block":r.parent,"root":r.root,"daa":r.daa,"removed":h.review_removed},
            "observed":{"tip":tip,"virtualDaa":first.virtual_daa,"deadline":order.deadline,
                "withinOriginalWindow":palw_model_sell_window_v1(first.virtual_daa,order.deadline)==PalwModelSellWindowV1::Live,
                "inputsPresent":remaining,"inputCount":r.inputs.len()},
            "selectedAcceptance":acceptance,
            "acceptanceComparison":{"previous":prior.flatten(),"status":change},
            "settlementOrder":order_id,"settlement":settlement,"readOnly":true,"resendAuthorized":false});
        if let Some(old) = replaced {
            result["replacedOrder"] = json!(replaced_id);
            result["replacedSettlement"] = old;
        }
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
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn page(accepting: u64, signed: u64) -> Page {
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
    fn stamp() -> Stamp {
        Stamp { operation: h(1), review: h(2), txid: h(3), signed_hash: h(4) }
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
        let path = IdPage::new(vec![h(6)], vec![h(7), h(8)], vec![]);
        let prior = Some(Some(old));
        assert_eq!(compare_acceptance(None, Some(old), None, h(8)).unwrap(), "noPriorObservation");
        assert_eq!(compare_acceptance(Some(None), Some(old), None, h(8)).unwrap(), "newlySelected");
        assert_eq!(compare_acceptance(prior, Some(old), None, h(8)).unwrap(), "unchanged");
        assert_eq!(compare_acceptance(prior, None, None, h(8)).unwrap(), "historyUnavailable");
        assert_eq!(compare_acceptance(prior, Some(new), Some(&path), h(9)).unwrap(), "historyUnavailable");
        assert_eq!(compare_acceptance(prior, None, Some(&path), h(8)).unwrap(), "removed");
        assert_eq!(compare_acceptance(prior, Some(new), Some(&path), h(8)).unwrap(), "reaccepted");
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
