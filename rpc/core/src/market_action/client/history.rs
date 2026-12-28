//! Check both projections of a selected path. The chained root commits
//! membership but sorts IDs, so it cannot replace the source and order checks.
use super::*;
use crate::{GetVirtualChainFromBlockV2Response as Details, RpcDataVerbosityLevel};
use kaspa_consensus_core::merkle::chained_accepted_id_root;
use std::collections::BTreeSet;

// Neither chain projection supplies the detached headers. Bound the only
// per-block reads to the old fork, never the potentially long added suffix.
const MAX_DETACHED: usize = 32;
type Location = (Hash64, Hash64); // accepting block, source block

fn detached_budget(count: usize) -> RpcResult<()> {
    if count > MAX_DETACHED {
        return Err(fault(DiagnosticCode::NativeUnavailable, RetryClass::AfterRecovery,
            "POSITION detached path exceeds the 32-header review bound. Keep the original receipt"));
    }
    Ok(())
}

fn detached_link(expected: Hash64, block: Hash64, selected: bool, parent: Hash64) -> RpcResult<Hash64> {
    if expected != block || selected || parent == Hash64::default() || parent == block {
        return Err(changed());
    }
    Ok(parent)
}

fn check_groups(
    mut parent: Hash64, mut root: Hash64, end_root: Hash64, ids: &PathPage, details: &Details,
    packet: Option<(Hash64, Hash64)>,
) -> RpcResult<Option<Location>> {
    let blocks = &ids.added_chain_block_hashes;
    if blocks.is_empty()
        || blocks.as_slice() != details.added_chain_block_hashes.as_slice()
        || ids.removed_chain_block_hashes.as_slice() != details.removed_chain_block_hashes.as_slice()
        || blocks.len() != ids.accepted_transaction_ids.len()
        || blocks.len() != details.chain_block_accepted_transactions.len()
    {
        return Err(changed());
    }
    let mut found = None;
    for ((&block, group), rows) in blocks.iter().zip(&ids.accepted_transaction_ids)
        .zip(details.chain_block_accepted_transactions.iter())
    {
        let h = &rows.chain_block_header;
        let members = &group.accepted_transaction_ids;
        if block == Hash64::default() || parent == block || h.hash != Some(block) || group.accepting_block_hash != block
            || h.version.is_none() || h.check_gc2_extension_shape().is_err() || h.gc2_extension.is_some_and(|g| g.security_parent != parent)
            || members.is_empty() || rows.accepted_transactions.len() != members.len()
        {
            return Err(changed());
        }
        let mut unique = BTreeSet::new();
        for (i, (&id, row)) in members.iter().zip(&rows.accepted_transactions).enumerate() {
            let data = row.verbose_data.as_ref().ok_or_else(missing)?;
            let source = data.block_hash.filter(|&b| b != Hash64::default()).ok_or_else(missing)?;
            if data.transaction_id != Some(id) || !unique.insert(id) || (i == 0 && source != parent) {
                return Err(changed());
            }
            if let Some((transaction, signed)) = packet && transaction == id {
                if i == 0 || data.hash != Some(signed) || found.is_some() || source == block {
                    return Err(changed());
                }
                found = Some((block, source));
            }
        }
        root = chained_accepted_id_root(root, members.clone());
        if h.accepted_id_merkle_root.is_some_and(|expected| expected != root) {
            return Err(changed());
        }
        parent = block;
    }
    if root != end_root { return Err(changed()); }
    Ok(found)
}

// An empty added suffix can only describe a retreat to an ancestor.
// An empty page, a continuation or incomplete projections cannot do so.
fn retreat_shape(from: Hash64, tip: Hash64, ids: &PathPage, details: &Details) -> RpcResult<()> {
    let removed = &ids.removed_chain_block_hashes;
    detached_budget(removed.len())?;
    let mut seen = BTreeSet::new();
    if tip == Hash64::default() || removed.first() != Some(&from)
        || removed.as_slice() != details.removed_chain_block_hashes.as_slice()
        || !ids.added_chain_block_hashes.is_empty() || !details.added_chain_block_hashes.is_empty()
        || !ids.accepted_transaction_ids.is_empty() || !details.chain_block_accepted_transactions.is_empty()
        || removed.iter().any(|&id| id == tip || id == Hash64::default() || !seen.insert(id))
    {
        return Err(changed());
    }
    Ok(())
}

async fn detached_join(client: &(impl RpcApi + ?Sized), from: Hash64, removed: &[Hash64]) -> RpcResult<Hash64> {
    detached_budget(removed.len())?;
    let mut join = from;
    for &block in removed {
        if block != join { return Err(changed()); }
        let (selected, parent, _) = header(client, block).await?;
        join = detached_link(join, block, selected, parent)?;
    }
    Ok(join)
}

impl ActionCheckpoint {
    /// Verify one bounded V1/V2 page before using its IDs or the absence
    /// of an ID. The caller owns the session, duplicate and page budgets.
    pub async fn verify_history_page(
        client: &(impl RpcApi + ?Sized), cursor: Hash64, ids: &PathPage, details: &Details,
        packet: Option<(Hash64, Hash64)>,
    ) -> RpcResult<Option<(Hash64, Hash64)>> {
        detached_budget(ids.removed_chain_block_hashes.len())?;
        let (&end, prefix) = ids.added_chain_block_hashes.split_last().ok_or_else(missing)?;
        let join = detached_join(client, cursor, &ids.removed_chain_block_hashes).await?;
        let (selected, _, start) = header(client, join).await?;
        if !selected || ids.added_chain_block_hashes.contains(&join) { return Err(changed()); }
        let (live, parent, last) = header(client, end).await?;
        if !live || parent != prefix.last().copied().unwrap_or(join) { return Err(changed()); }
        if let Some(&first) = prefix.first() {
            let (selected, before, _) = header(client, first).await?;
            if !selected || before != join { return Err(changed()); }
        }
        check_groups(join, start.accepted_id_merkle_root, last.accepted_id_merkle_root, ids, details, packet)
    }

    /// Verify a single removal-only page. Both the original header and
    /// the join must still agree with the same live tip after the walk.
    pub async fn verify_retreat(
        client: &(impl RpcApi + ?Sized), from: Hash64, tip: Hash64, ids: &PathPage, details: &Details,
    ) -> RpcResult<()> {
        retreat_shape(from, tip, ids, details)?;
        if detached_join(client, from, &ids.removed_chain_block_hashes).await? != tip
            || !header(client, tip).await?.0 || header(client, from).await?.0 || client.get_sink().await?.sink != tip
        {
            return Err(changed());
        }
        Ok(())
    }

    /// A structural path alone does not prove absence of a signed packet.
    /// Receipt readers use withdrawal_receipt with an independently located
    /// acceptance, or None to require its absence on the new suffix.
    pub async fn withdrawal_path(client: &(impl RpcApi + ?Sized), from: Hash64, tip: Hash64) -> RpcResult<PathPage> {
        withdrawal(client, from, tip, None, None).await
    }

    pub async fn withdrawal_receipt(
        client: &(impl RpcApi + ?Sized), from: Hash64, tip: Hash64,
        transaction: Hash64, signed_hash: Hash64, selected: Option<(Hash64, Hash64)>,
    ) -> RpcResult<PathPage> {
        withdrawal(client, from, tip, Some((transaction, signed_hash)), selected).await
    }
}

fn check_reselection(found: Option<Location>, selected: Option<Location>) -> RpcResult<()> {
    if found != selected {
        // A portable checkpoint cannot attest a new position or transfer
        // its old effect to it. A new local receipt must verify the body.
        return Err(fault(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange,
            "POSITION acceptance changed location. Refresh the signed receipt and its source before comparison"));
    }
    Ok(())
}

async fn withdrawal(
    client: &(impl RpcApi + ?Sized), from: Hash64, tip: Hash64,
    packet: Option<(Hash64, Hash64)>, selected: Option<Location>,
) -> RpcResult<PathPage> {
    if from == tip || [from,tip].contains(&Hash64::default()) { return Err(changed()); }
    let mut path = PathPage::new(vec![], vec![], vec![]);
    let mut seen = BTreeSet::new();
    let mut cursor = from;
    let mut found = None;
    for _ in 0..256 {
        let mut page = client.get_virtual_chain_from_block(cursor, true, Some(0)).await?;
        if cursor == from {
            if page.removed_chain_block_hashes.first() != Some(&from) { return Err(changed()); }
        } else if !page.removed_chain_block_hashes.is_empty() {
            return Err(changed());
        }
        detached_budget(page.removed_chain_block_hashes.len())?;
        if seen.len().saturating_add(page.added_chain_block_hashes.len()) > 262_144 {
            return Err(missing());
        }
        let details = client.get_virtual_chain_from_block_v2(cursor, Some(RpcDataVerbosityLevel::Low), Some(0)).await?;
        if page.added_chain_block_hashes.is_empty() {
            if cursor != from || !seen.is_empty() { return Err(changed()); }
            ActionCheckpoint::verify_retreat(client, from, tip, &page, &details).await?;
            check_reselection(None, selected)?;
            return Ok(page);
        }
        if let Some(location) = ActionCheckpoint::verify_history_page(client, cursor, &page, &details, packet).await?
            && found.replace(location).is_some()
        {
            return Err(changed());
        }
        // Retain hashes only, not the witnesses/IDs from every page.
        page.accepted_transaction_ids.clear();
        cursor = withdrawal_page(&mut path, &mut seen, page, from, tip)?;
        if cursor == tip {
            if header(client, from).await?.0 || client.get_sink().await?.sink != tip { return Err(changed()); }
            check_reselection(found, selected)?;
            return Ok(path);
        }
    }
    Err(missing())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RpcAcceptedTransactionIds, RpcChainBlockAcceptedTransactions, RpcOptionalHeader,
        RpcOptionalTransaction, RpcOptionalTransactionVerboseData,
    };

    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

    fn sample() -> (PathPage, Details, Hash64) {
        let mut root = h(50);
        let mut parent = h(5);
        let mut groups = vec![];
        let mut rows = vec![];
        for block in [h(8), h(9), h(10)] {
            let mut members = vec![parent];
            if block == h(9) { members.push(h(77)); }
            root = chained_accepted_id_root(root, members.clone());
            let accepted_transactions = members.iter().map(|&id| RpcOptionalTransaction {
                version: None, inputs: vec![], outputs: vec![], lock_time: None, subnetwork_id: None,
                gas: None, payload: None, mass: None,
                verbose_data: Some(RpcOptionalTransactionVerboseData {
                    transaction_id: Some(id), hash: Some(h(88)), compute_mass: None,
                    block_hash: Some(parent), block_time: None,
                }),
            }).collect();
            groups.push(RpcAcceptedTransactionIds { accepting_block_hash: block, accepted_transaction_ids: members });
            rows.push(RpcChainBlockAcceptedTransactions {
                chain_block_header: RpcOptionalHeader { hash: Some(block), version: Some(2), ..Default::default() },
                accepted_transactions,
            });
            parent = block;
        }
        let ids = PathPage::new(vec![h(7), h(6)], vec![h(8), h(9), h(10)], groups);
        let details = Details {
            removed_chain_block_hashes: ids.removed_chain_block_hashes.clone().into(),
            added_chain_block_hashes: ids.added_chain_block_hashes.clone().into(),
            chain_block_accepted_transactions: rows.into(),
        };
        (ids, details, root)
    }

    #[test]
    fn matching_rpc_projections_cannot_skip_the_frontier_or_claim_a_coinbase() {
        let (mut ids, mut details, root) = sample();
        assert!(check_groups(h(4), h(50), root, &ids, &details, None).is_err());
        assert!(check_groups(h(5), h(50), root, &ids, &details, Some((h(8), h(88)))).is_err());
        // Drop a middle block in both projections. Repairing the one
        // claimed parent still cannot reproduce the immutable final root.
        ids.added_chain_block_hashes.remove(1);
        ids.accepted_transaction_ids.remove(1);
        details.added_chain_block_hashes = ids.added_chain_block_hashes.clone().into();
        let rows = std::sync::Arc::make_mut(&mut details.chain_block_accepted_transactions);
        rows.remove(1);
        assert!(check_groups(h(5), h(50), root, &ids, &details, None).is_err());
        std::sync::Arc::make_mut(&mut details.chain_block_accepted_transactions)[1]
            .accepted_transactions[0].verbose_data.as_mut().unwrap().block_hash = Some(h(8));
        assert!(check_groups(h(5), h(50), root, &ids, &details, None).is_err());
    }

    #[test]
    fn reselected_packet_requires_independent_location_and_exact_witness() {
        let (ids, details, root) = sample();
        let read = |id, signed| check_groups(h(5), h(50), root, &ids, &details, Some((id, signed)));
        let location = read(h(77), h(88)).unwrap();
        assert_eq!(location, Some((h(9), h(8))));
        assert!(read(h(77), h(89)).is_err());
        assert!(check_reselection(location, location).is_ok());
        assert!(check_reselection(location, None).is_err());
        assert!(check_reselection(location, Some((h(9), h(6)))).is_err());
        assert!(check_reselection(None, location).is_err());
        assert!(check_reselection(read(h(99), h(88)).unwrap(), None).is_ok());
    }

    #[test]
    fn ancestor_retreat_requires_two_exact_removal_only_projections() {
        let (mut ids, mut details, _) = sample();
        let check = |ids: &PathPage, details: &Details| retreat_shape(h(7), h(5), ids, details);
        assert!(check(&ids, &details).is_err());
        ids.added_chain_block_hashes.clear();
        details.added_chain_block_hashes = vec![].into();
        assert!(check(&ids, &details).is_err());
        ids.accepted_transaction_ids.clear();
        assert!(check(&ids, &details).is_err());
        details.chain_block_accepted_transactions = vec![].into();
        check(&ids, &details).unwrap();
        for removed in [vec![], vec![h(6)], vec![h(7), h(5)], vec![h(7), h(6), h(7)], vec![h(7), Hash64::default()]] {
            ids.removed_chain_block_hashes = removed.clone();
            assert!(check(&ids, &details).is_err());
            details.removed_chain_block_hashes = removed.into();
            assert!(check(&ids, &details).is_err());
        }
    }

    #[test]
    fn removed_headers_must_reach_the_join_in_reverse_order() {
        assert!(detached_budget(32).is_ok());
        assert!(detached_budget(33).is_err());
        let parent = detached_link(h(7), h(7), false, h(6)).unwrap();
        assert_eq!(detached_link(parent, h(6), false, h(5)).unwrap(), h(5));
        assert!(detached_link(parent, h(4), false, h(5)).is_err());
        assert!(detached_link(parent, h(6), true, h(5)).is_err());
    }
}
