//! An accepted ID alone does not mean the POSITION operation took effect.
//! For the current contract, only fold_position and batch::apply can advance
//! a model/signer nonce. Account for every possible writer before checking the rows.
use super::*;
use kaspa_consensus_core::{merkle::chained_accepted_id_root, tx::PopulatedTransaction};
use misaka_palw_sdk::moe3_position::movement::{AssetPoint, AssetRows, ForeignWriters, MAX_TRANSFERS, sources};
use std::collections::{BTreeMap, BTreeSet};
use kaspa_rpc_core::market_action::possible_payer;

// These are observation budgets only. Larger merges keep the ordinary receipt.
pub(super) const MAX_IDS: usize = sources::MAX_IDS;
const MAX_BODIES: usize = sources::MAX_GROUPS;

fn unknown(reason: &str) -> Value {
    json!({"status":reason,"confirmed":null})
}

fn candidate(payload: &[u8], order: Order) -> Option<Order> {
    let other = borsh::from_slice::<Order>(payload.get(8..)?).ok()?;
    (other.genesis == order.genesis && other.model == order.model && other.payload() == payload).then_some(other)
}

fn checked_ids(parent_root: Hash64, root: Hash64, ids: &[Hash64], target: Hash64) -> Result<BTreeSet<Hash64>, CliError> {
    let set: BTreeSet<_> = ids.iter().copied().collect();
    if ids.len() < 2 || ids.len() > MAX_IDS || ids.len() != set.len() || !set.contains(&target)
        || ids[0] == target || chained_accepted_id_root(parent_root, ids.to_vec()) != root
    {
        return Err(error("POSITION acceptance group differs from the committed transaction IDs"));
    }
    Ok(set)
}

enum Observation {
    Unavailable(&'static str),
    Candidates(BTreeMap<Hash64, Order>, ForeignWriters),
}

// Only the canonical first key can authenticate under accepted_for_market.
// An unknown witness, or any occurrence compatible with the packet's payer,
// keeps the writer in scope. A canonical key by itself proves no signature.
#[derive(Default)]
struct Witnesses {
    matched_source: bool,
    possible_writer: bool,
}
impl Witnesses {
    fn observe(&mut self, matches_source: bool, payer: Hash64, possible: Option<Hash64>) {
        self.matched_source |= matches_source;
        self.possible_writer |= possible.is_none_or(|key| key == payer);
    }

    fn keep(&self) -> bool { !self.matched_source || self.possible_writer }
}

// Identities can repeat in the merge set, but the retained packet has
// exactly one source slot. A copy elsewhere cannot repair a missing source.
fn original_at(
    source: Hash64, source_index: u32, block: Hash64, index: usize, original: &[u8], occurrence: &[u8],
) -> Result<bool, CliError> {
    if original != occurrence || (source == block && index != source_index as usize) {
        return Err(error("conflicting POSITION original or duplicate in its source block"));
    }
    Ok(source == block)
}

// Legacy merge-set metadata can omit a direct EXEC source. This is a
// missing observation, not evidence that an accepted Original was withdrawn.
// A current, complete source list contradicting the accepted page is an error.
fn missing_source(gc2: bool, ordered: bool) -> Result<Observation, CliError> {
    if gc2 && !ordered {
        Ok(Observation::Unavailable("legacy-merge-coverage-unavailable"))
    } else {
        Err(error("incomplete POSITION acceptance bodies"))
    }
}

// The commitment reader regroups the locations by source and slot. Compare
// the two RPC pages' shared order before that normalization can hide a swap.
// The caller visits the hinted groups in order and each body by rising index.
fn record_location(
    locations: &mut sources::Locations, ids: &[Hash64], id: Hash64, block: Hash64, index: u32,
) -> Result<(), &'static str> {
    if locations.contains_key(&id) {
        return Err("duplicate-accepted-location");
    }
    if ids.get(locations.len()) != Some(&id) {
        return Err("ordered-acceptance-mismatch");
    }
    locations.insert(id, (block, index));
    Ok(())
}

/// The chained root commits a sorted set, not application order. Inspect
/// authenticated bodies for all accepted IDs, including potential same-ID
/// occurrences with a different witness in another merged body.
async fn accepted_orders(
    node: &NodeView, rpc: kaspa_rpc_core::RpcBlock, accepting: Hash64, ids: &[Hash64],
    source: Hash64, original: &Transaction, order: Order, payer: Hash64, history: &History,
    view: &PositionPublication,
) -> Result<Observation, CliError> {
    let header = &rpc.header;
    let verified = kaspa_consensus_core::header::Header::try_from(&rpc.header).map_err(rpc_failure)?;
    let details = rpc.verbose_data.ok_or_else(|| error("missing POSITION merge set"))?;
    if details.hash != accepting || header.hash != accepting || !details.is_chain_block
        || kaspa_consensus_core::hashing::header::hash(&verified) != header.hash
    {
        return Err(error("POSITION accepting header changed during application review"));
    }
    let parent = details.selected_parent_hash;
    let gc2 = verified.version == kaspa_consensus_core::header::GC2_HEADER_VERSION;
    if gc2 && verified.gc2_extension.security_parent != parent {
        return Err(error("POSITION selected parent differs from the GC2 accepting header"));
    }
    let profile = node.params.isolated_gc2_profile_at(verified.daa_score);
    let hint = if gc2 {
        match sources::read_hint(&node.client, view, &node.params, &verified).await {
            Ok(value) => value,
            Err(e) if kaspa_wrpc_client::error::rpc_error_is_connection_loss(&e) => return Err(rpc_failure(e)),
            Err(e) if e.diagnostic().is_some_and(|d| d.code == DiagnosticCode::Conflict) => return Err(rpc_failure(e)),
            Err(_) => return Ok(Observation::Unavailable("ordered-sources-unavailable")),
        }
    } else { None };
    let ordered = hint.is_some();
    let sources = hint.unwrap_or_else(|| {
        let mut old = details.merge_set_blues_hashes;
        old.extend(details.merge_set_reds_hashes);
        old.push(parent);
        old.sort_unstable();
        old.dedup();
        old
    });
    if !sources.contains(&source) {
        return missing_source(gc2, ordered);
    }
    if sources.len() > MAX_BODIES || !ordered && sources.len() as u64 > node.params.mergeset_size_limit_history().upper_bound()
        || node.params.isolated_gc2_profile_at(header.daa_score).is_some_and(|profile| {
            let limits = profile.manifest().history;
            sources.len() > limits.max_merge_groups as usize || ids.len() > limits.max_accepted_transactions as usize
        })
    {
        return Ok(Observation::Unavailable("merge-review-limit"));
    }
    let source_index = history.source_index.filter(|i| *i != 0).ok_or_else(|| error("missing POSITION source index"))?;
    if history.accepted_witnesses.get(&original.id()) != Some(&(source, hash(original))) {
        return Err(error("POSITION source and signed hash differ from the accepted witness"));
    }
    let pending: BTreeSet<_> = ids.iter().copied().collect();
    let expected = borsh::to_vec(original).map_err(error)?;
    let mut seen = BTreeSet::new();
    let mut parent_root = None;
    let mut candidates = BTreeMap::from([(original.id(), order)]);
    let mut witnesses = BTreeMap::<Hash64, Witnesses>::new();
    let mut observed_original = false;
    let mut foreign = ForeignWriters::default();
    let mut locations = sources::Locations::new();
    let mut headers = BTreeMap::new();
    for &block in &sources {
        let Ok(body) = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, block).await else {
            return Ok(Observation::Unavailable("merge-body-unavailable"));
        };
        if ordered { headers.insert(block, body.header.clone()); }
        if block == parent {
            if body.transactions.first().is_none_or(|tx| !tx.is_coinbase() || Some(&tx.id()) != ids.first()) {
                return Err(error("POSITION acceptance does not begin with the selected parent's coinbase"));
            }
            parent_root = Some(body.header.accepted_id_merkle_root);
        }
        for (index, tx) in body.transactions.iter().enumerate() {
            if !tx.id_is_current() {
                return Err(error("invalid transaction identity in POSITION merge set"));
            }
            if !pending.contains(&tx.id()) { continue; }
            if tx.id() == original.id() {
                observed_original |= original_at(source, source_index, block, index, &expected, &borsh::to_vec(tx).map_err(error)?)?;
            }
            if ordered {
                // Missing verbose fields on unrelated transactions can be
                // recovered only for a unique slot that reopens the header.
                // Every market candidate still needs its signed witness.
                let exact = history.accepted_witnesses.get(&tx.id()).is_none_or(|w| *w == (block, hash(tx)));
                if !exact { continue; }
                if let Err(reason) = record_location(&mut locations, ids, tx.id(), block, u32::try_from(index).map_err(error)?) {
                    return Ok(Observation::Unavailable(reason));
                }
            }
            if tx.id() == original.id() {
                foreign.record_position(tx.id(), order, Some(payer), block, index);
            } else if let Some(other) = candidate(&tx.payload, order) {
                // One ID can occur in multiple merged bodies. Its payload is
                // committed by the ID. Count the accepted action only once.
                candidates.insert(tx.id(), other);
                let exact = history.accepted_witnesses.get(&tx.id()) == Some(&(block, hash(tx)));
                let key = possible_payer(tx);
                foreign.record_position(tx.id(), other, key, block, index);
                witnesses.entry(tx.id()).or_default().observe(exact, payer, key);
                // Excluding a foreign nonce does not exclude writes into
                // our wallet, the recipient or an observed allowance.
                if let Some(seller) = key.filter(|k| *k != payer) {
                    foreign.observe(order, payer, tx.id(), other, seller);
                }
                if candidates.len() > MAX_TRANSFERS {
                    return Ok(Observation::Unavailable("movement-review-limit"));
                }
            }
            seen.insert(tx.id());
        }
    }
    let accepted = checked_ids(parent_root.ok_or_else(|| error("missing selected POSITION parent"))?,
        header.accepted_id_merkle_root, ids, original.id())?;
    if !observed_original {
        return Err(error("missing signed POSITION original at its exact location"));
    }
    if !accepted.is_subset(&seen) {
        return missing_source(gc2, ordered);
    }
    // A matching ID somewhere in the merge set cannot stand in for the
    // actual accepted occurrence. Legacy omissions remain unknown.
    for (id, evidence) in &witnesses {
        if !history.accepted_witnesses.contains_key(id) {
            return Ok(Observation::Unavailable("acceptance-witness-unavailable"));
        }
        if !evidence.matched_source {
            return Err(error("POSITION candidate source or signed hash differs from its accepted witness"));
        }
    }
    if ordered {
        if locations.len() != accepted.len() {
            return Ok(Observation::Unavailable("ordered-witness-unavailable"));
        }
        let profile = profile.ok_or_else(|| error("missing GC2 source contract"))?;
        match foreign.bind_execution_order(profile, &verified, parent, &sources, &headers, &locations) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(Observation::Unavailable("ordered-reader-busy")),
            Err(e) => return Err(error(e)),
        }
    }
    candidates.retain(|id, _| witnesses.get(id).is_none_or(Witnesses::keep));
    Ok(Observation::Candidates(candidates, foreign))
}

pub(super) fn authenticate_original(
    node: &NodeView, review: &Review, order: Order, tx: &Transaction, daa: u64,
) -> CliResult {
    let populated = PopulatedTransaction::new(tx, review.inputs.iter().map(|(_, e)| e.clone()).collect());
    if possible_payer(tx) != Some(review.payer) || tx.payload != order.payload() || tx.id() != review.txid || order.genesis != node.params.genesis.hash
        || Order::accepted_for_market(&populated, order.genesis, true, node.params.palw_market_book_at(daa)).is_none()
    {
        return Err(error("POSITION original is not authenticated under the accepting contract"));
    }
    Ok(())
}

pub(super) async fn effect(
    node: &NodeView, review: &Review, order: Order, tx: &Transaction, history: &History, view: &PositionPublication,
) -> Result<Value, CliError> {
    let Some((accepting, source)) = history.accepted else { return Ok(unknown("no-selected-acceptance")) };
    let Some(child) = history.acceptance_child else { return Ok(unknown("awaiting-committing-child")) };
    let Some(ids) = &history.acceptance_ids else { return Ok(unknown("acceptance-review-limit")) };
    // The accepting projection names any older maker ids to read at the
    // parent. Keep one full carriage live at a time.
    let rpc = node.client.get_block(accepting, false).await.map_err(rpc_failure)?;
    let parent = rpc.verbose_data.as_ref().ok_or_else(|| error("missing POSITION merge set"))?.selected_parent_hash;
    let header = rpc.header.clone();
    let daa = header.daa_score;
    if !node.params.palw_common_admission_active_at(daa) || !node.params.palw_current_protocol_active_at(daa) {
        return Ok(unknown("movement-contract-inactive"));
    }
    if matches!(order.side, Side::Limit { .. } | Side::Cancel { .. } | Side::Replace { .. })
        && node.params.palw_market_book_at(daa).is_none()
    {
        return Ok(unknown("order-contract-inactive"));
    }
    authenticate_original(node, review, order, tx, daa)?;
    let (candidates, foreign) = match accepted_orders(node, rpc, accepting, ids, source, tx, order, review.payer, history, view).await? {
        Observation::Unavailable(reason) => return Ok(unknown(reason)),
        Observation::Candidates(candidates, foreign) => (candidates, foreign),
    };
    let profile = node.params.palw_market_book_at(daa);
    let account = |state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| {
        kaspa_rpc_core::market_action::Accounts::selected(state, review.payer, order).and_then(|row| row.encode()).ok()
    };
    use kaspa_rpc_core::market_action::refund;
    let Ok((post, _)) = crate::paid_submission::selected_carriage(node, child).await else {
        return Ok(unknown("post-carriage-unavailable"));
    };
    if post.parent != accepting || post.parent_daa != daa
        || post.state.last_point().is_none_or(|p| p.block != accepting || p.daa_score != daa || p.blue_score != header.blue_score)
    {
        return Err(error("POSITION committing child does not authenticate this acceptance"));
    }
    let Ok(mut after) = AssetRows::read_with_writers(&post.state, profile, review.payer, order, &candidates, &foreign) else {
        return Ok(unknown("post-account-unavailable"));
    };
    let post_root = post.state_root;
    let post_commitment = post.committed_root;
    let post_account = account(&post.state);
    let post_refund = after.read_refunds(&post.state, tx.id()).map_err(error)?;
    drop(post);
    let Ok((prior, _)) = crate::paid_submission::selected_carriage(node, accepting).await else {
        return Ok(unknown("prior-carriage-unavailable"));
    };
    let old_root = prior.state_root;
    if prior.parent != parent || prior.state.last_point().is_none_or(|p| p.block != parent || p.daa_score != prior.parent_daa)
        || (review.parent == parent && review.root.is_some_and(|root| root != old_root))
    {
        return Err(error("POSITION review and committed predecessor disagree"));
    }
    let Ok(mut before) = after.read_predecessor(&prior.state) else {
        return Ok(unknown("prior-account-unavailable"));
    };
    let before_commitment = prior.committed_root;
    let first_account = account(&prior.state);
    let prior_refund = before.read_refunds(&prior.state, tx.id()).map_err(error)?;
    drop(prior);
    let point = AssetPoint {
        transaction: tx.id(), signed_hash: hash(tx), source,
        source_index: history.source_index.ok_or_else(|| error("missing signed POSITION source index"))?,
        accepting, committed_by: child, before_root: old_root, after_root: post_root, daa,
    };
    let Some(mut result) = before.compare_with_order_steps(after, point) else {
        return Ok(unknown("inconsistent-action-rows"));
    };
    refund::Rows::attach(prior_refund,post_refund,point,review.payer,&mut result).map_err(error)?;
    if result.get("nonceUse").is_some() {
        result["nonceUse"]["source"] = json!(source);
        result["nonceUse"]["sourceIndex"] = json!(history.source_index);
    }
    result["prior"] = json!({"block":parent,"root":old_root,"committedBy":accepting,
        "commitment":before_commitment,"account":first_account});
    result["accepted"] = json!({"block":accepting,"root":post_root,"committedBy":child,
        "commitment":post_commitment,"account":post_account,
        "daa":daa.to_string(),"transaction":tx.id(),"signedHash":hash(tx),
        "acceptedIdRoot":header.accepted_id_merkle_root,"groupSize":ids.len()});
    Ok(result)
}

/// Called only after next_order_checkpoint has validated the documents,
/// their common publication and the selected tip. The old auction format
/// retains a cancellation ID but no amount. Require the prior OPEN row or a signed
/// opening and matching close in this very group. Never infer it from this latest row.
pub(super) fn link_order(
    effect: &mut Value, order: Order, payer: Hash64, txid: Hash64,
    current: &Value, replaced: Option<&Value>,
) -> CliResult {
    if effect.get("nonceUse").is_none() { return Ok(()); }
    let accepting = &effect["accepted"]["block"];
    let matches_row = |doc: &Value, id: Hash64, cancellation: bool| -> Result<Option<bool>, CliError> {
        let row = &doc["latest"]["row"];
        if row.is_null() || row["status"] == "not-found" { return Ok(None); }
        if row["orderId"] != json!(id) {
            return Err(error("POSITION order ID differs from signed action"));
        }
        if cancellation {
            if row["status"] != "cancelled" || row["cancelTransaction"] != json!(txid) {
                // Another owner may have placed the target of a failed cancellation.
                return Ok(Some(false));
            }
            if &row["cancelBlock"] != accepting {
                return Err(error("POSITION cancellation has a different accepting block"));
            }
        }
        if (row.get("model").is_some() && row["model"] != json!(order.model))
            || (row.get("owner").is_some() && row["owner"] != json!(payer))
        {
            return Err(error("POSITION order belongs to a different model or payer"));
        }
        Ok(Some(true))
    };
    let primary = match order.side {
        Side::Cancel { target, .. } => matches_row(current, target, true)?,
        Side::Limit { .. } | Side::Replace { .. } => matches_row(current, txid, false)?,
        _ => return Err(error("unexpected POSITION action for order comparison")),
    };
    if primary == Some(true) && effect["assetEffect"]["version"] == 3 {
        let row = &current["latest"]["row"];
        let closing = &effect["assetEffect"]["auctionClose"]["transaction"];
        if row["status"] != "cancelled" || &row["cancelBlock"] != accepting
            || closing.is_null() || &row["cancelTransaction"] != closing
        {
            return Err(error("POSITION listing order closed by a different transaction or block"));
        }
    }
    let secondary = if let Side::Replace { target, .. } = order.side {
        let old = replaced.ok_or_else(|| error("missing replaced POSITION order"))?;
        let cancelled = matches_row(old, target, true)?;
        if primary == Some(true) && cancelled == Some(false) {
            return Err(error("replacement did not cancel the signed original order"));
        }
        cancelled
    } else { primary };
    let usage = &effect["nonceUse"];
    let mut consumed = usage["consumed"].as_bool();
    if let Some(writers) = usage.get("orderedWriters") {
        let mut matching = writers.as_array().ok_or_else(|| error("invalid ordered POSITION candidates"))?
            .iter().filter(|w| w["transaction"] == json!(txid));
        let resolved = matching.next().and_then(|w| w["applied"].as_bool())
            .ok_or_else(|| error("missing ordered POSITION transaction"))?;
        if matching.next().is_some() || consumed.is_some_and(|c| c != resolved) {
            return Err(error("inconsistent ordered POSITION nonce use"));
        }
        consumed = Some(resolved);
    }
    for found in [primary, secondary].into_iter().flatten() {
        if consumed.is_some_and(|used| used != found) {
            return Err(error("POSITION order record conflicts with the selected nonce transition"));
        }
    }
    let matched = primary.zip(secondary).map(|(new, old)| new && old);
    if matched == Some(true) && effect["orderSteps"].is_object()
        && let Side::Limit { period, .. } = order.side
        && matches!(period, kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS
            | kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::MARKET_1_CONTINUOUS)
    {
        let block = serde_json::from_value::<Hash64>(accepting.clone()).map_err(error)?;
        match AssetRows::selected_placement_steps(&effect["orderSteps"], &current["latest"]["row"], block, txid) {
            Some(true) => {}
            Some(false) => return Err(error("POSITION intermediate fills conflict with the selected order history")),
            None => {
                effect["orderSteps"] = Value::Null;
                if !effect["assetEffect"].is_null() && current["generation"].is_string() {
                    effect["orderStepsStatus"] = json!("unobserved");
                }
            }
        }
    }
    effect["orderRecordMatch"] = json!(matched);
    if matched != Some(true) || current.get("generation").and_then(Value::as_str).is_none()
        || replaced.is_some_and(|old| old["generation"] != current["generation"])
    {
        effect["assetEffect"] = Value::Null;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::{h, page, stamp};

    #[test]
    fn same_sorted_id_root_does_not_validate_swapped_acceptance_pages() {
        let ids = [h(9), h(6), h(4), h(7)];
        let root = chained_accepted_id_root(h(1), ids.to_vec());
        let rows = [(h(9), h(8), 0), (h(6), h(8), 3), (h(4), h(8), 7), (h(7), h(2), 2)];
        let review = |page: &[Hash64]| -> Result<sources::Locations, &'static str> {
            assert!(checked_ids(h(1), root, page, h(6)).is_ok());
            let mut locations = sources::Locations::new();
            for (id, block, index) in rows {
                record_location(&mut locations, page, id, block, index)?;
            }
            Ok(locations)
        };
        let mut locations = review(&ids).unwrap();
        assert_eq!(record_location(&mut locations, &ids, h(6), h(2), 4), Err("duplicate-accepted-location"));
        for (i, j) in [(1, 2), (2, 3)] {
            let mut swapped = ids;
            swapped.swap(i, j);
            assert_eq!(review(&swapped), Err("ordered-acceptance-mismatch"));
        }
    }

    #[test]
    fn legacy_gc2_merge_metadata_cannot_disprove_a_missing_exec_source() {
        assert!(matches!(missing_source(true, false), Ok(Observation::Unavailable("legacy-merge-coverage-unavailable"))));
        assert!(missing_source(true, true).is_err());
        assert!(missing_source(false, false).is_err());
    }

    #[test]
    fn a_copy_does_not_replace_the_exact_original_source_index_or_signed_bytes() {
        let original = b"packet";
        let check = |block, index, copy:&[u8]| original_at(h(5), 7, block, index, original, copy);
        assert!(check(h(5), 7, original).unwrap());
        assert!(!check(h(6), 7, original).unwrap());
        assert!(check(h(5), 8, original).is_err());
        assert!(check(h(5), 7, b"other").is_err());
        assert!(check(h(6), 7, b"other").is_err());
    }

    #[test]
    fn mixed_market_keeps_ambiguous_witnesses_even_after_a_different_key() {
        let mut foreign = Witnesses::default();
        foreign.observe(false, h(1), Some(h(2)));
        assert!(foreign.keep());
        foreign.observe(true, h(1), Some(h(2)));
        assert!(!foreign.keep());
        for unknown_or_match in [None,Some(h(1))] {
            for first in [false,true] {
                let mut w = Witnesses::default();
                if first { w.observe(false,h(1),unknown_or_match); }
                w.observe(true,h(1),Some(h(2)));
                if !first { w.observe(false,h(1),unknown_or_match); }
                assert!(w.keep());
            }
        }
    }

    #[test]
    fn movement_requires_complete_ids_and_one_original() {
        let ids = vec![h(4), h(3), h(8)];
        let root = chained_accepted_id_root(h(1), ids.clone());
        assert_eq!(checked_ids(h(1), root, &ids, h(3)).unwrap().len(), 3);
        assert!(checked_ids(h(1), root, &ids[..2], h(3)).is_err());
        assert!(checked_ids(h(1), root, &ids, h(4)).is_err());
        assert!(checked_ids(h(2), root, &ids, h(3)).is_err());
        let duplicate = vec![h(4), h(3), h(3)];
        let other = chained_accepted_id_root(h(1), duplicate.clone());
        assert!(checked_ids(h(1), other, &duplicate, h(3)).is_err());
    }

    #[test]
    fn same_market_candidates_include_orders_approvals_and_transfers() {
        let original = Order { genesis:h(1), model:h(5), bond:None, deadline:30,
            side:Side::Transfer { recipient:h(6), atoms:13, nonce:7 } };
        for side in [
            Side::Approve { spender:h(9), atoms:0, nonce:7 },
            Side::Cancel { period:2, target:h(8), nonce:7 },
            Side::Transfer { recipient:h(10), atoms:13, nonce:8 },
            Side::TransferFrom { owner:h(10), recipient:h(9), atoms:13, nonce:7 },
        ] {
            let same = Order { side, ..original };
            assert_eq!(candidate(&same.payload(), original), Some(same));
            assert_eq!(candidate(&Order { model:h(99), ..same }.payload(), original), None);
        }
    }

    #[test]
    fn movement_group_includes_later_rows_but_excludes_next_page() {
        let mut first = page(10, 4);
        let group = &mut std::sync::Arc::make_mut(&mut first.chain_block_accepted_transactions)[0];
        let mut before = group.accepted_transactions[0].clone();
        before.verbose_data.as_mut().unwrap().transaction_id = Some(h(20));
        let mut after = before.clone();
        after.verbose_data.as_mut().unwrap().transaction_id = Some(h(30));
        group.accepted_transactions.insert(0, before);
        group.accepted_transactions.push(after);
        let mut history = History::default();
        history.append(&first, &stamp()).unwrap();
        assert!(history.acceptance_child.is_none());
        let mut next = page(11, 4);
        std::sync::Arc::make_mut(&mut next.chain_block_accepted_transactions)[0]
            .accepted_transactions[0].verbose_data.as_mut().unwrap().transaction_id = Some(h(90));
        history.append(&next, &stamp()).unwrap();
        assert_eq!(history.acceptance_ids, Some(vec![h(20), h(3), h(30)]));
        assert_eq!(history.acceptance_child, Some(h(11)));
        assert_eq!(history.accepted_witnesses.get(&h(20)), Some(&(h(9),h(4))));
        assert!(!history.accepted_witnesses.contains_key(&h(90)));
    }

    fn cancellation(id: Hash64, tx: Hash64, block: Hash64) -> Value {
        json!({"latest":{"row":{"status":"cancelled","orderId":id,"cancelTransaction":tx,"cancelBlock":block}}})
    }

    #[test]
    fn listing_close_link_must_survive_the_latest_order_read() {
        let order = Order { genesis:h(1), model:h(5), bond:None, deadline:30,
            side:Side::Limit { buy:true, period:0x4c4d060100000000, nonce:3, tick:100, lots:5, max_fee:9000, expires_ms:600 } };
        let mut effect = json!({"accepted":{"block":h(3)},"nonceUse":{"consumed":true},
            "assetEffect":{"version":3,"auctionClose":{"transaction":h(6)}}});
        let check = |e: &mut Value, tx, block| {
            let mut doc=cancellation(h(2),tx,block);
            doc["generation"]=json!("1");
            link_order(e, order, h(4), h(2), &doc, None)
        };
        check(&mut effect,h(6),h(3)).unwrap();
        assert_eq!(effect["assetEffect"]["version"],3);
        assert!(check(&mut effect,h(7),h(3)).is_err());
        assert!(check(&mut effect,h(6),h(4)).is_err());
    }

    #[test]
    fn ordered_nonconsuming_cancel_cannot_match_a_live_cancellation() {
        let order = Order { model:h(2), genesis:h(1), bond:None, deadline:20,
            side:Side::Cancel { target:h(6), nonce:4, period:0 } };
        let mut e = json!({"accepted":{"block":h(3)},"nonceUse":{"consumed":null,
            "orderedWriters":[{"transaction":h(7),"applied":false},{"transaction":h(8),"applied":true}]}});
        assert!(link_order(&mut e, order, h(4), h(7), &cancellation(h(6),h(7),h(3)), None).is_err());
        link_order(&mut e, order, h(4), h(7), &cancellation(h(6),h(8),h(3)), None).unwrap();
        assert_eq!(e["orderRecordMatch"], false);
    }

    #[test]
    fn cancellation_needs_the_exact_transaction_and_accepting_block() {
        let order = Order { genesis:h(1), model:h(5), bond:None, deadline:30,
            side:Side::Cancel { target:h(8), period:2, nonce:3 } };
        let mut effect = json!({"accepted":{"block":h(3)},"nonceUse":{"consumed":true}});
        let check = |e: &mut Value, doc: Value| link_order(e, order, h(4), h(2), &doc, None);
        check(&mut effect, cancellation(h(8), h(2), h(3))).unwrap();
        assert_eq!(effect["orderRecordMatch"], true);
        assert!(effect.get("releasedAtoms").is_none());
        for doc in [cancellation(h(9), h(2), h(3)), cancellation(h(8), h(1), h(3)), cancellation(h(8), h(2), h(4))] {
            assert!(check(&mut effect, doc).is_err());
        }
        effect["nonceUse"]["consumed"] = Value::Null;
        check(&mut effect, cancellation(h(8), h(1), h(3))).unwrap();
        assert_eq!(effect["orderRecordMatch"], false);
        check(&mut effect, json!({"latest":null})).unwrap();
        assert!(effect["orderRecordMatch"].is_null());
    }

    #[test]
    fn cancellation_effect_does_not_survive_unavailable_publication() {
        let order = Order { genesis:h(1), model:h(5), bond:None, deadline:30,
            side:Side::Cancel { target:h(8), period:2, nonce:3 } };
        let mut doc = cancellation(h(8), h(2), h(3));
        let mut effect = json!({"accepted":{"block":h(3)},"nonceUse":{"consumed":true},
            "assetEffect":{"refundSompi":"9007199254740993"}});
        doc["generation"] = json!("5");
        link_order(&mut effect, order, h(4), h(2), &doc, None).unwrap();
        assert_eq!(effect["assetEffect"]["refundSompi"],"9007199254740993");
        link_order(&mut effect, order, h(4), h(2), &json!({"latest":null}), None).unwrap();
        assert!(effect["assetEffect"].is_null());
    }

    #[test]
    fn replacement_requires_the_new_order_and_the_prior_cancellation_together() {
        let order = Order { genesis:h(1), model:h(5), bond:None, deadline:30, side:Side::Replace {
            target:h(8), buy:false, period:2, tick:4, lots:1, max_fee:2, expires_ms:1000, nonce:3 } };
        let mut effect = json!({"accepted":{"block":h(3)},"nonceUse":{"consumed":true}});
        let new = json!({"latest":{"row":{"status":"open","orderId":h(2),"owner":h(4),"model":h(5)}}});
        let old = cancellation(h(8), h(2), h(3));
        link_order(&mut effect, order, h(4), h(2), &new, Some(&old)).unwrap();
        assert_eq!(effect["orderRecordMatch"], true);
        assert!(link_order(&mut effect, order, h(6), h(2), &new, Some(&old)).is_err());
        assert!(link_order(&mut effect, order, h(4), h(2), &new, None).is_err());
        link_order(&mut effect, order, h(4), h(2), &new, Some(&json!({"latest":null}))).unwrap();
        assert!(effect["orderRecordMatch"].is_null());
        effect["nonceUse"]["consumed"] = json!(false);
        assert!(link_order(&mut effect, order, h(4), h(2), &new, Some(&json!({"latest":null}))).is_err());
    }
}
