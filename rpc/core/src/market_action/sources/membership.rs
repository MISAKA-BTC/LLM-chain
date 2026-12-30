//! The EVM lane consumes GC2's full ordered list, including sources
//! with zero native transactions. A raw merge list can differ. Reopen
//! membership without requesting the large UTXO bodies or trusting
//! verbose transaction IDs as evidence of a successful EVM execution.
use super::*;
use crate::{GetVirtualChainFromBlockV2Response as Page, RpcDataVerbosityLevel, market_position::PositionPublication};
use kaspa_consensus_core::{
    config::params::Params,
    hashing::header::hash as header_hash,
    header::{GC2_HEADER_VERSION, Gc2HeaderExtension},
    merkle::chained_accepted_id_root,
};

fn changed() -> RpcError {
    RpcError::General("inconsistent or unavailable GC2 source history".into())
}

// Keep the wire ordinal until the source scan. The ID root is sorted and
// regrouping alone would normalize a reordered acceptance page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Origin {
    source: Hash64,
    ordinal: usize,
}

fn origins(page: &Page, accepting: Hash64, extension: Gc2HeaderExtension) -> RpcResult<BTreeMap<Hash64, Origin>> {
    let group = page.chain_block_accepted_transactions.first().ok_or_else(changed)?;
    let parent = extension.security_parent;
    if !page.removed_chain_block_hashes.is_empty()
        || page.added_chain_block_hashes.first() != Some(&accepting)
        || group.chain_block_header.hash != Some(accepting)
        || group.chain_block_header.version != Some(GC2_HEADER_VERSION)
        || group.chain_block_header.gc2_extension != Some(extension)
        || page.added_chain_block_hashes.len() != page.chain_block_accepted_transactions.len()
        || group.accepted_transactions.is_empty()
        || group.accepted_transactions.len() > MAX_IDS
    {
        return Err(changed());
    }
    let mut ids = BTreeMap::new();
    for (i, tx) in group.accepted_transactions.iter().enumerate() {
        let data = tx.verbose_data.as_ref().ok_or_else(changed)?;
        let id = data.transaction_id.ok_or_else(changed)?;
        let source = data.block_hash.ok_or_else(changed)?;
        if (i == 0 && source != parent) || source == Hash64::default() || ids.insert(id, Origin { source, ordinal: i }).is_some() {
            return Err(changed());
        }
    }
    Ok(ids)
}

fn collect_slots(source: Hash64, body: &[Hash64], ids: &BTreeMap<Hash64, Origin>, locations: &mut Locations) -> RpcResult<()> {
    for (n, &id) in body.iter().enumerate() {
        // The same ID can be unaccepted in another source. Only the
        // occurrence selected by this row advances the acceptance cursor.
        let Some(origin) = ids.get(&id).filter(|row| row.source == source) else { continue };
        if origin.ordinal != locations.len() {
            return Err(changed());
        }
        let index = u32::try_from(n).map_err(|_| changed())?;
        if locations.insert(id, (source, index)).is_some() {
            return Err(changed());
        }
    }
    Ok(())
}

/// Use with a selected accepting header inside a caller-owned read session.
/// Only confirms membership in the committed GC2 execution order. Verify
/// the payload itself separately, then recheck the outer publication.
pub async fn read_verified_sources(
    client: &(impl RpcApi + ?Sized),
    view: &PositionPublication,
    params: &Params,
    accepting: &Header,
) -> RpcResult<Vec<Hash64>> {
    verified_locations(client, view, params, accepting, None).await.map(|(blocks, _)| blocks)
}

/// Bind an ordinal on the caller's own acceptance page to the committed
/// carrier and its body index. Verify the full body and publication separately.
pub async fn read_verified_source_slot(
    client: &(impl RpcApi + ?Sized),
    view: &PositionPublication,
    params: &Params,
    accepting: &Header,
    page: &Page,
    ordinal: u32,
    transaction: Hash64,
) -> RpcResult<(Hash64, u32)> {
    read_verified_source_scope(client, view, params, accepting, page, ordinal, transaction).await.map(|(slot, _, _)| slot)
}

/// Reopen the complete committed GC2 order on the caller's existing
/// acceptance page. Empty groups are significant. Locations authenticate
/// indices and transaction IDs, not the signed bodies at those indices.
pub async fn read_verified_source_scope(
    client: &(impl RpcApi + ?Sized),
    view: &PositionPublication,
    params: &Params,
    accepting: &Header,
    page: &Page,
    ordinal: u32,
    transaction: Hash64,
) -> RpcResult<((Hash64, u32), Vec<Hash64>, Locations)> {
    let (blocks, locations) = verified_locations(client, view, params, accepting, Some(page)).await?;
    let slot = requested_slot(page, ordinal, transaction, &locations)?;
    Ok((slot, blocks, locations))
}

fn requested_slot(page: &Page, ordinal: u32, transaction: Hash64, locations: &Locations) -> RpcResult<(Hash64, u32)> {
    let row = page
        .chain_block_accepted_transactions
        .first()
        .and_then(|g| g.accepted_transactions.get(ordinal as usize))
        .and_then(|tx| tx.verbose_data.as_ref())
        .ok_or_else(changed)?;
    let location = locations.get(&transaction).copied().ok_or_else(changed)?;
    if row.transaction_id != Some(transaction) || row.block_hash != Some(location.0) {
        return Err(changed());
    }
    Ok(location)
}

async fn verified_locations(
    client: &(impl RpcApi + ?Sized),
    view: &PositionPublication,
    params: &Params,
    accepting: &Header,
    page: Option<&Page>,
) -> RpcResult<(Vec<Hash64>, Locations)> {
    let blocks = read_hint(client, view, params, accepting).await?.ok_or_else(changed)?;
    let profile = params.isolated_gc2_profile_at(accepting.daa_score).ok_or_else(changed)?;
    let parent = accepting.gc2_extension.security_parent;
    if blocks.len() > profile.manifest().history.max_merge_groups as usize {
        return Err(changed());
    }
    let ids = if let Some(page) = page {
        origins(page, accepting.hash, accepting.gc2_extension)?
    } else {
        let page = client.get_virtual_chain_from_block_v2(parent, Some(RpcDataVerbosityLevel::Low), Some(0)).await?;
        origins(&page, accepting.hash, accepting.gc2_extension)?
    };
    if ids.len() > profile.manifest().history.max_accepted_transactions as usize {
        return Err(changed());
    }
    let mut headers = BTreeMap::new();
    let mut locations = Locations::new();
    for &id in &blocks {
        let block = client.get_block(id, false).await?;
        let h = Header::try_from(&block.header)?;
        let details = block.verbose_data.ok_or_else(changed)?;
        if block.header.hash != id || h.hash != id || details.hash != id || header_hash(&h) != id {
            return Err(changed());
        }
        // Both RPC projections are only lookup hints. Their exact indices
        // and group membership are authenticated by the commitment below.
        collect_slots(id, &details.transaction_ids, &ids, &mut locations)?;
        headers.insert(id, Arc::new(h));
    }
    let prior = headers.get(&parent).ok_or_else(changed)?;
    if locations.len() != ids.len()
        || chained_accepted_id_root(prior.accepted_id_merkle_root, ids.keys().copied().collect()) != accepting.accepted_id_merkle_root
    {
        return Err(changed());
    }
    CheckedOrder::reopen(profile, accepting, parent, &blocks, &headers, &locations).map_err(|e| RpcError::General(e.to_string()))?;
    Ok((blocks, locations))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_page_requires_the_original_gc2_extension_and_unique_ids() {
        use crate::{RpcChainBlockAcceptedTransactions, RpcOptionalHeader, RpcOptionalTransaction, RpcOptionalTransactionVerboseData};
        let h = Hash64::from_u64_word;
        let extension = Gc2HeaderExtension { contract_id: h(1), security_parent: h(2), ordered_acceptance_root: h(3) };
        let tx = |n, source| RpcOptionalTransaction {
            version: None,
            inputs: vec![],
            outputs: vec![],
            lock_time: None,
            subnetwork_id: None,
            gas: None,
            payload: None,
            mass: None,
            verbose_data: Some(RpcOptionalTransactionVerboseData {
                transaction_id: Some(h(n)),
                hash: Some(h(8)),
                compute_mass: None,
                block_hash: Some(h(source)),
                block_time: None,
            }),
        };
        let page = |transactions| Page {
            removed_chain_block_hashes: vec![].into(),
            added_chain_block_hashes: vec![h(4)].into(),
            chain_block_accepted_transactions: vec![RpcChainBlockAcceptedTransactions {
                chain_block_header: RpcOptionalHeader {
                    hash: Some(h(4)),
                    version: Some(GC2_HEADER_VERSION),
                    gc2_extension: Some(extension),
                    ..Default::default()
                },
                accepted_transactions: transactions,
            }]
            .into(),
        };
        let original = page(vec![tx(5, 2), tx(6, 7)]);
        let locations = Locations::from([(h(6), (h(7), 9))]);
        assert_eq!(requested_slot(&original, 1, h(6), &locations).unwrap(), (h(7), 9));
        assert!(requested_slot(&original, 0, h(6), &locations).is_err());
        assert!(requested_slot(&original, 9, h(6), &locations).is_err());
        assert!(requested_slot(&page(vec![tx(5, 2), tx(6, 2)]), 1, h(6), &locations).is_err());
        assert_eq!(origins(&original, h(4), extension).unwrap()[&h(6)], Origin { source: h(7), ordinal: 1 });
        assert!(origins(&original, h(4), Gc2HeaderExtension { ordered_acceptance_root: h(9), ..extension }).is_err());
        assert!(origins(&page(vec![tx(5, 2), tx(5, 7)]), h(4), extension).is_err());
        assert!(origins(&page(vec![tx(5, 7)]), h(4), extension).is_err());
    }

    #[test]
    fn sorted_root_cannot_hide_reordered_rows_inside_or_across_sources() {
        let h = Hash64::from_u64_word;
        let rows = [(h(8), h(6)), (h(4), h(6)), (h(2), h(6)), (h(7), h(5))];
        let scan = |page: &[(Hash64, Hash64)]| {
            let ids = page.iter().enumerate().map(|(ordinal, &(id, source))| (id, Origin { source, ordinal })).collect();
            let mut locations = Locations::new();
            collect_slots(h(6), &[h(8), h(7), h(4), h(2)], &ids, &mut locations)?;
            collect_slots(h(9), &[], &ids, &mut locations)?;
            collect_slots(h(5), &[h(1), h(7)], &ids, &mut locations)?;
            Ok::<_, RpcError>(locations)
        };
        assert_eq!(scan(&rows).unwrap()[&h(4)], (h(6), 2));
        for (a, b) in [(1, 2), (2, 3)] {
            let mut swapped = rows;
            swapped.swap(a, b);
            assert!(scan(&swapped).is_err());
        }
    }

    #[test]
    fn only_the_accepted_native_occurrence_supplies_the_evm_group_slot() {
        let h = Hash64::from_u64_word;
        let ids = BTreeMap::from([(h(1), Origin { source: h(7), ordinal: 0 }), (h(2), Origin { source: h(9), ordinal: 1 })]);
        let mut locations = Locations::new();
        collect_slots(h(7), &[h(1), h(2)], &ids, &mut locations).unwrap();
        collect_slots(h(8), &[], &ids, &mut locations).unwrap();
        assert_eq!(locations.len(), 1);
        collect_slots(h(9), &[h(3), h(4), h(2)], &ids, &mut locations).unwrap();
        assert_eq!(locations, Locations::from([(h(1), (h(7), 0)), (h(2), (h(9), 2))]));
        assert!(collect_slots(h(9), &[h(2)], &ids, &mut locations).is_err());
    }
}
