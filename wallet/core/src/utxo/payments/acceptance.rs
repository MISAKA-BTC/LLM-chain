//! Native txids omit the signature scripts and mass. Check both acceptance
//! projections and the source block before advancing a signed payment.
use super::{locations::Location, DynRpcApi, Error, GetVirtualChainFromBlockResponse as Ids, Payment, Result, State, TransactionId};
use kaspa_consensus_core::{block::Block, hashing::tx::hash, header::{GC2_HEADER_VERSION, Header}, palw_tb1::verify_accepted_body};
use kaspa_rpc_core::{GetVirtualChainFromBlockV2Response as Details, RpcDataVerbosityLevel, RpcOptionalHeader, RpcOptionalTransactionVerboseData};
use std::collections::{HashMap, HashSet};

fn mismatch() -> Error {
    Error::PaymentHistoryUnavailable("selectedOriginalMismatch")
}

fn origin(payment: &Payment, data: &RpcOptionalTransactionVerboseData) -> Result<TransactionId> {
    if payment.phase.signing_fee().is_some()
        || data.transaction_id != Some(payment.original.id())
        || data.hash != Some(hash(&payment.original))
    {
        return Err(mismatch());
    }
    data.block_hash.filter(|h| *h != TransactionId::default()).ok_or_else(mismatch)
}

async fn check_source(rpc: &DynRpcApi, payment: &Payment, source: TransactionId) -> Result<usize> {
    let raw = rpc.get_block(source, true).await.map_err(|e| super::payment_history_failure(e, "paymentSourceMissing"))?;
    if raw.header.hash != source {
        return Err(mismatch());
    }
    let block = Block::try_from(raw).map_err(|_| mismatch())?;
    verify_accepted_body(&block, source).map_err(|_| mismatch())?;
    let mut matches = block.transactions.iter().enumerate().filter(|(_, tx)| tx.id() == payment.original.id());
    let (index, tx) = matches.next().ok_or_else(mismatch)?;
    if index == 0 || matches.next().is_some() || !tx.id_is_current() || tx != &payment.original {
        return Err(mismatch());
    }
    Ok(index)
}

pub(super) async fn check_anchor(rpc: &DynRpcApi, anchor: TransactionId) -> Result<Header> {
    let raw = rpc.get_block(anchor, false).await.map_err(|e| super::payment_history_failure(e, "originalAnchorMissing"))?;
    let header = Header::try_from(&raw.header).map_err(|_| mismatch())?;
    if anchor == TransactionId::default() || raw.header.hash != anchor || header.hash != anchor
        || kaspa_consensus_core::hashing::header::hash(&header) != anchor
        || !raw.verbose_data.is_some_and(|v| v.hash == anchor && v.is_chain_block)
    {
        return Err(Error::PaymentHistoryUnavailable("originalAnchorMissing"));
    }
    Ok(header)
}

async fn link(rpc: &DynRpcApi, block: TransactionId, selected: bool) -> Result<(TransactionId, Header)> {
    let raw = rpc.get_block(block, false).await.map_err(|e| super::payment_history_failure(e, "selectedParentMissing"))?;
    let header = Header::try_from(&raw.header).map_err(|_| mismatch())?;
    let verbose = raw.verbose_data.ok_or_else(mismatch)?;
    if raw.header.hash != block || header.hash != block || verbose.hash != block || verbose.is_chain_block != selected
        || kaspa_consensus_core::hashing::header::hash(&header) != block
        || verbose.selected_parent_hash == TransactionId::default() || verbose.selected_parent_hash == block
        || (header.version != GC2_HEADER_VERSION && !header.direct_parents().contains(&verbose.selected_parent_hash))
        || (header.version == GC2_HEADER_VERSION && header.gc2_extension.security_parent != verbose.selected_parent_hash)
    {
        return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
    }
    Ok((verbose.selected_parent_hash, header))
}

fn accepting_header(header: &RpcOptionalHeader, block: TransactionId, previous: TransactionId) -> Result<()> {
    if header.version.is_none() || header.hash != Some(block) || block == TransactionId::default() || block == previous
        || header.check_gc2_extension_shape().is_err()
        || header.gc2_extension.is_some_and(|extension| extension.security_parent != previous)
    {
        return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
    }
    Ok(())
}

async fn details(rpc: &DynRpcApi, from: TransactionId) -> Result<Details> {
    rpc.get_virtual_chain_from_block_v2(from, Some(RpcDataVerbosityLevel::Low), Some(0)).await
        .map_err(|e| super::payment_history_failure(e, "selectedDetailsMissing"))
}

pub(super) type Matches = HashMap<TransactionId, Location>;

fn check_header(header: &Header, reported: &RpcOptionalHeader, root: TransactionId) -> Result<()> {
    if reported.hash != Some(header.hash) || reported.daa_score != Some(header.daa_score)
        || reported.version != Some(header.version) || header.accepted_id_merkle_root != root
        || (header.version == GC2_HEADER_VERSION && reported.gc2_extension != Some(header.gc2_extension))
    {
        return Err(Error::PaymentHistoryUnavailable("selectedCommitmentMismatch"));
    }
    Ok(())
}

impl State {
    pub(super) async fn verify_page(&self, rpc: &DynRpcApi, from: TransactionId, tip: TransactionId, ids: &Ids) -> Result<Matches> {
        let page = details(rpc, from).await?;
        if ids.removed_chain_block_hashes.as_slice() != page.removed_chain_block_hashes.as_slice()
            || ids.added_chain_block_hashes.as_slice() != page.added_chain_block_hashes.as_slice()
            || ids.added_chain_block_hashes.len() != ids.accepted_transaction_ids.len()
            || ids.accepted_transaction_ids.len() != page.chain_block_accepted_transactions.len()
        {
            return Err(Error::PaymentHistoryUnavailable("selectedPageMismatch"));
        }
        let mut previous = from;
        for &removed in &ids.removed_chain_block_hashes {
            if previous != removed || removed == tip {
                return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
            }
            previous = link(rpc, removed, false).await?.0;
        }
        if ids.added_chain_block_hashes.is_empty() && previous != tip {
            return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
        }

        // Anchor the sorted member sets even on pages with no local matches.
        // Check the first and last edges and every tracked accepting header.
        let join = previous;
        let mut root = check_anchor(rpc, join).await?.accepted_id_merkle_root;
        let tracked: HashMap<_, _> = self.rows.iter().map(|row| (row.original.id(), row)).collect();
        let mut matches = Matches::new();
        for (n, (group, detail)) in ids.accepted_transaction_ids.iter().zip(page.chain_block_accepted_transactions.iter()).enumerate() {
            let block = group.accepting_block_hash;
            let rows = &detail.accepted_transactions;
            let h = &detail.chain_block_header;
            accepting_header(h, block, previous)?;
            if ids.added_chain_block_hashes[n] != block || block == join
                || rows.first().and_then(|r| r.verbose_data.as_ref()?.block_hash) != Some(previous)
                || rows.len() != group.accepted_transaction_ids.len()
            {
                return Err(Error::PaymentHistoryUnavailable("selectedPageMismatch"));
            }
            root = kaspa_consensus_core::merkle::chained_accepted_id_root(root, group.accepted_transaction_ids.clone());
            if h.accepted_id_merkle_root.is_some_and(|value| value != root) {
                return Err(Error::PaymentHistoryUnavailable("selectedCommitmentMismatch"));
            }
            if n == 0 || n + 1 == ids.accepted_transaction_ids.len()
                || group.accepted_transaction_ids.iter().any(|id| tracked.contains_key(id))
            {
                let (parent, header) = link(rpc, block, true).await?;
                if parent != previous {
                    return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
                }
                check_header(&header, h, root)?;
            }
            let mut unique = HashSet::new();
            for (i, (id, row)) in group.accepted_transaction_ids.iter().zip(rows).enumerate() {
                let data = row.verbose_data.as_ref().ok_or_else(mismatch)?;
                if data.transaction_id != Some(*id) || !unique.insert(*id) {
                    return Err(mismatch());
                }
                if let Some(payment) = tracked.get(id) {
                    if i == 0 || matches.contains_key(id) {
                        return Err(mismatch());
                    }
                    let source = origin(payment, data)?;
                    let index = check_source(rpc, payment, source).await?;
                    let location = Location::checked(payment, block, previous, source, index, i, h.daa_score.ok_or_else(mismatch)?)?;
                    matches.insert(*id, location);
                }
            }
            previous = block;
        }
        Ok(matches)
    }

    /// V1 has IDs only. Upgrade remaining selections with the same paired
    /// reads and header checks as a forward scan, without moving the cursor.
    pub(super) async fn upgrade_selected(&mut self, rpc: &DynRpcApi) -> Result<()> {
        if self.version != 1 {
            return Ok(());
        }
        let mut groups: HashMap<_, Vec<_>> = HashMap::new();
        for (index, row) in self.rows.iter().enumerate() {
            if let Some((block, _)) = row.selected && row.locations.selected.is_none() {
                groups.entry(block).or_default().push(index);
            }
        }
        for (block, indices) in groups {
            let previous = link(rpc, block, true).await?.0;
            let ids = rpc.get_virtual_chain_from_block(previous, true, Some(0)).await
                .map_err(|e| super::payment_history_failure(e, "selectedPageMissing"))?;
            if !ids.removed_chain_block_hashes.is_empty() || ids.added_chain_block_hashes.first() != Some(&block) {
                return Err(mismatch());
            }
            let found = self.verify_page(rpc, previous, block, &ids).await?;
            for index in indices {
                let row = &mut self.rows[index];
                let location = found.get(&row.original.id()).filter(|place| place.block == block).ok_or_else(mismatch)?;
                row.locations.selected = Some(*location);
                row.validate_locations()?;
            }
        }
        self.version = 2;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Phase;
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_NATIVE, tx::{Transaction, TransactionInput, TransactionOutpoint}};

    #[test]
    fn matching_payment_id_does_not_cover_a_missing_group_member_or_wrong_clock() -> Result<()> {
        use kaspa_consensus_core::merkle::chained_accepted_id_root;
        let h = TransactionId::from_u64_word;
        let root = chained_accepted_id_root(h(1), vec![h(2), h(3), h(4)]);
        let header = Header::new_finalized(
            1, vec![vec![h(5)]].try_into().unwrap(), Default::default(), root, Default::default(),
            0, 0, 0, 0, 17, Default::default(), 0, Default::default(),
        );
        let mut report = RpcOptionalHeader { hash: Some(header.hash), version: Some(1), daa_score: Some(17), ..Default::default() };
        check_header(&header, &report, root)?;
        assert!(check_header(&header, &report, chained_accepted_id_root(h(1), vec![h(2), h(3)])).is_err());
        report.daa_score = Some(18);
        assert!(check_header(&header, &report, root).is_err());
        Ok(())
    }

    #[test]
    fn payment_history_rejects_a_gc2_gap_even_with_matching_acceptance_ids() -> Result<()> {
        use kaspa_consensus_core::header::Gc2HeaderExtension;
        let h = TransactionId::from_u64_word;
        let mut header = RpcOptionalHeader { hash: Some(h(2)), version: Some(2), ..Default::default() };
        accepting_header(&header, h(2), h(1))?;
        header.version = Some(GC2_HEADER_VERSION);
        assert!(accepting_header(&header, h(2), h(1)).is_err());
        header.gc2_extension = Some(Gc2HeaderExtension {
            contract_id: h(3), security_parent: h(1), ordered_acceptance_root: h(4),
        });
        accepting_header(&header, h(2), h(1))?;
        assert!(accepting_header(&header, h(2), h(5)).is_err());
        assert!(accepting_header(&header, h(6), h(1)).is_err());
        Ok(())
    }

    #[test]
    fn same_txid_different_signature_or_missing_origin_never_proves_selection() -> Result<()> {
        let h = TransactionId::from_u64_word;
        let input = TransactionInput::new(TransactionOutpoint::new(h(2), 1), vec![1], 0, 1);
        let original = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let mut data = RpcOptionalTransactionVerboseData {
            transaction_id: Some(original.id()), hash: Some(hash(&original)), compute_mass: None,
            block_hash: Some(h(3)), block_time: None,
        };
        let mut row = Payment { original, anchor: h(1), phase: Phase::DispatchUnknown, selected: None, revoked: None, locations: Default::default() };
        assert_eq!(origin(&row, &data)?, h(3));
        data.block_hash = None;
        assert!(origin(&row, &data).is_err());
        data.block_hash = Some(h(3));
        row.original.inputs[0].signature_script = vec![2];
        assert!(row.original.id_is_current());
        assert!(origin(&row, &data).is_err());
        Ok(())
    }
}
