//! An accepted ID alone does not mean the POSITION operation took effect.
//! For the current contract, only fold_position and batch::apply can advance
//! a model/signer nonce. Isolate one possible writer before checking the rows.
use super::*;
use kaspa_consensus_core::{merkle::chained_accepted_id_root, tx::PopulatedTransaction};
use misaka_palw_sdk::moe3_position::movement::MovementRows;
use std::collections::BTreeSet;

// These are observation budgets only. Larger merges keep the ordinary receipt.
pub(super) const MAX_IDS: usize = 65_536;
const MAX_BODIES: usize = 64;

fn unknown(reason: &str) -> Value {
    json!({"status":reason,"confirmed":null})
}

fn competing(payload: &[u8], order: Order) -> bool {
    let Some(bytes) = payload.get(8..) else { return false };
    let Ok(other) = borsh::from_slice::<Order>(bytes) else { return false };
    other.genesis == order.genesis && other.model == order.model && other.payload() == payload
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

/// The chained root commits a sorted set, not application order. Inspect
/// authenticated bodies for all accepted IDs, including potential same-ID
/// occurrences with a different witness in another merged body.
async fn isolated(
    node: &NodeView, parent: Hash64, header: &kaspa_rpc_core::RpcHeader, ids: &[Hash64],
    source: Hash64, original: &Transaction, order: Order,
) -> Result<Option<&'static str>, CliError> {
    let rpc = node.client.get_block(header.hash, false).await.map_err(rpc_failure)?;
    let verified = kaspa_consensus_core::header::Header::try_from(&rpc.header).map_err(rpc_failure)?;
    let details = rpc.verbose_data.ok_or_else(|| error("missing POSITION merge set"))?;
    if details.hash != header.hash || rpc.header.hash != header.hash || !details.is_chain_block
        || details.selected_parent_hash != parent || kaspa_consensus_core::hashing::header::hash(&verified) != header.hash
    {
        return Err(error("POSITION accepting header changed during application review"));
    }
    let mut sources = details.merge_set_blues_hashes;
    sources.extend(details.merge_set_reds_hashes);
    sources.push(parent);
    sources.sort_unstable();
    sources.dedup();
    if !sources.contains(&source) {
        return Err(error("POSITION source not in accepting merge set"));
    }
    if sources.len() > MAX_BODIES || sources.len() as u64 > node.params.mergeset_size_limit_history().upper_bound() {
        return Ok(Some("merge-review-limit"));
    }
    let pending: BTreeSet<_> = ids.iter().copied().collect();
    let expected = borsh::to_vec(original).map_err(error)?;
    let mut seen = BTreeSet::new();
    let mut parent_root = None;
    let mut competitor = false;
    let mut observed_original = false;
    for block in sources {
        let Ok(body) = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, block).await else {
            return Ok(Some("merge-body-unavailable"));
        };
        if block == parent {
            if body.transactions.first().is_none_or(|tx| !tx.is_coinbase() || Some(&tx.id()) != ids.first()) {
                return Err(error("POSITION acceptance does not begin with the selected parent's coinbase"));
            }
            parent_root = Some(body.header.accepted_id_merkle_root);
        }
        for tx in body.transactions.iter() {
            if !tx.id_is_current() {
                return Err(error("invalid transaction identity in POSITION merge set"));
            }
            if !pending.contains(&tx.id()) { continue; }
            if tx.id() == original.id() {
                if borsh::to_vec(tx).map_err(error)? != expected {
                    return Err(error("same POSITION ID has a different signature in the merge set"));
                }
                observed_original |= block == source;
            } else if competing(&tx.payload, order) {
                competitor = true;
            }
            seen.insert(tx.id());
        }
    }
    let accepted = checked_ids(parent_root.ok_or_else(|| error("missing selected POSITION parent"))?,
        header.accepted_id_merkle_root, ids, original.id())?;
    if !observed_original || !accepted.is_subset(&seen) {
        return Err(error("incomplete POSITION acceptance bodies"));
    }
    Ok(competitor.then_some("another-market-action"))
}

pub(super) async fn effect(
    node: &NodeView, review: &Review, order: Order, tx: &Transaction, history: &History,
) -> Result<Value, CliError> {
    let Some((accepting, source)) = history.accepted else { return Ok(unknown("no-selected-acceptance")) };
    let Some(child) = history.acceptance_child else { return Ok(unknown("awaiting-committing-child")) };
    let Some(ids) = &history.acceptance_ids else { return Ok(unknown("acceptance-review-limit")) };
    // Release the first carriage before fetching the second. The two small
    // projections retain the exact numeric values even beyond JS precision.
    let Ok((prior, header)) = crate::paid_submission::selected_carriage(node, accepting).await else {
        return Ok(unknown("prior-carriage-unavailable"));
    };
    let parent = prior.parent;
    let old_root = prior.state_root;
    let daa = header.daa_score;
    if prior.state.last_point().is_none_or(|p| p.block != parent || p.daa_score != prior.parent_daa)
        || (review.parent == parent && review.root.is_some_and(|root| root != old_root))
    {
        return Err(error("POSITION review and committed predecessor disagree"));
    }
    if !node.params.palw_common_admission_active_at(daa) || !node.params.palw_current_protocol_active_at(daa) {
        return Ok(unknown("movement-contract-inactive"));
    }
    let populated = PopulatedTransaction::new(tx, review.inputs.iter().map(|(_, e)| e.clone()).collect());
    if tx.payload != order.payload() || tx.id() != review.txid || order.genesis != node.params.genesis.hash
        || Order::accepted_for_market(&populated, order.genesis, true, node.params.palw_market_book_at(daa)).is_none()
    {
        return Err(error("POSITION original is not authenticated under the accepting contract"));
    }
    let Ok(before) = MovementRows::read(&prior.state, review.payer, order) else {
        return Ok(unknown("prior-account-unavailable"));
    };
    drop(prior);
    if let Some(reason) = isolated(node, parent, &header, ids, source, tx, order).await? {
        return Ok(unknown(reason));
    }
    let Ok((post, _)) = crate::paid_submission::selected_carriage(node, child).await else {
        return Ok(unknown("post-carriage-unavailable"));
    };
    if post.parent != accepting || post.parent_daa != daa
        || post.state.last_point().is_none_or(|p| p.block != accepting || p.daa_score != daa || p.blue_score != header.blue_score)
    {
        return Err(error("POSITION committing child does not authenticate this acceptance"));
    }
    let Ok(after) = MovementRows::read(&post.state, review.payer, order) else {
        return Ok(unknown("post-account-unavailable"));
    };
    let mut result = before.compare_isolated(after, daa);
    result["prior"] = json!({"block":parent,"root":old_root,"committedBy":accepting});
    result["accepted"] = json!({"block":accepting,"root":post.state_root,"committedBy":child,
        "daa":daa.to_string(),"transaction":tx.id(),"signedHash":hash(tx),
        "acceptedIdRoot":header.accepted_id_merkle_root,"groupSize":ids.len()});
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::{h, page, stamp};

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
    fn same_market_order_or_second_transfer_blocks_individual_attribution() {
        let original = Order { genesis:h(1), model:h(5), bond:None, deadline:30,
            side:Side::Transfer { recipient:h(6), atoms:13, nonce:7 } };
        for side in [
            Side::Approve { spender:h(9), atoms:0, nonce:7 },
            Side::Cancel { period:2, target:h(8), nonce:7 },
            Side::Transfer { recipient:h(10), atoms:13, nonce:8 },
            Side::TransferFrom { owner:h(10), recipient:h(9), atoms:13, nonce:7 },
        ] {
            let same = Order { side, ..original };
            assert!(competing(&same.payload(), original));
            assert!(!competing(&Order { model:h(99), ..same }.payload(), original));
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
    }
}
