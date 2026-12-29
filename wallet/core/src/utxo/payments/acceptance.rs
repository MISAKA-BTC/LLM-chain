//! Native txids omit the signature scripts and mass. Check both acceptance
//! projections and the source block before advancing a signed payment.
use super::{DynRpcApi, Error, GetVirtualChainFromBlockResponse as Ids, Payment, Result, State, TransactionId};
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

async fn check_source(rpc: &DynRpcApi, payment: &Payment, source: TransactionId) -> Result<()> {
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
    Ok(())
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

async fn parent(rpc: &DynRpcApi, block: TransactionId, selected: bool) -> Result<TransactionId> {
    let raw = rpc.get_block(block, false).await.map_err(|e| super::payment_history_failure(e, "selectedParentMissing"))?;
    let header = Header::try_from(&raw.header).map_err(|_| mismatch())?;
    let verbose = raw.verbose_data.ok_or_else(mismatch)?;
    if raw.header.hash != block || header.hash != block || verbose.hash != block || verbose.is_chain_block != selected
        || verbose.selected_parent_hash == TransactionId::default()
        || (header.version == GC2_HEADER_VERSION && header.gc2_extension.security_parent != verbose.selected_parent_hash)
    {
        return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
    }
    Ok(verbose.selected_parent_hash)
}

fn accepting_header(header: &RpcOptionalHeader, block: TransactionId, previous: TransactionId) -> Result<()> {
    if header.hash != Some(block) || block == TransactionId::default() || block == previous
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

impl State {
    pub(super) async fn verify_page(&self, rpc: &DynRpcApi, from: TransactionId, tip: TransactionId, ids: &Ids) -> Result<()> {
        let page = details(rpc, from).await?;
        if ids.removed_chain_block_hashes.as_slice() != page.removed_chain_block_hashes.as_slice()
            || ids.added_chain_block_hashes.as_slice() != page.added_chain_block_hashes.as_slice()
            || ids.added_chain_block_hashes.len() != ids.accepted_transaction_ids.len()
            || ids.accepted_transaction_ids.len() != page.chain_block_accepted_transactions.len()
        {
            return Err(Error::PaymentHistoryUnavailable("selectedPageMismatch"));
        }
        // Follow each removed block from this cursor. Agreement between
        // the two projections alone cannot establish a contiguous removal.
        let mut previous = from;
        for &removed in &ids.removed_chain_block_hashes {
            if previous != removed || removed == tip {
                return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
            }
            previous = parent(rpc, removed, false).await?;
        }
        if ids.added_chain_block_hashes.is_empty() && previous != tip {
            return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
        }
        let tracked: HashMap<_, _> = self.rows.iter().map(|row| (row.original.id(), row)).collect();
        let mut checked = HashSet::new();
        for (group, detail) in ids.accepted_transaction_ids.iter().zip(page.chain_block_accepted_transactions.iter()) {
            // The first accepted row is the selected parent's coinbase.
            let rows = &detail.accepted_transactions;
            accepting_header(&detail.chain_block_header, group.accepting_block_hash, previous)?;
            if rows.first().and_then(|r| r.verbose_data.as_ref()?.block_hash) != Some(previous)
                || rows.len() != group.accepted_transaction_ids.len()
            {
                return Err(Error::PaymentHistoryUnavailable("selectedPageMismatch"));
            }
            let mut checked_parent = false;
            for (i, (id, row)) in group.accepted_transaction_ids.iter().zip(rows).enumerate() {
                let data = row.verbose_data.as_ref().ok_or_else(mismatch)?;
                if data.transaction_id != Some(*id) {
                    return Err(mismatch());
                }
                if let Some(payment) = tracked.get(id) {
                    if i == 0 || !checked.insert(*id) {
                        return Err(mismatch());
                    }
                    if !checked_parent {
                        if parent(rpc, group.accepting_block_hash, true).await? != previous {
                            return Err(Error::PaymentHistoryUnavailable("selectedParentMismatch"));
                        }
                        checked_parent = true;
                    }
                    check_source(rpc, payment, origin(payment, data)?).await?;
                }
            }
            previous = group.accepting_block_hash;
        }
        Ok(())
    }

    /// Older stores recorded only txids. Revisit their accepting blocks once,
    /// after applying any removals, before exposing or pruning those rows.
    pub(super) async fn upgrade_selected(&mut self, rpc: &DynRpcApi) -> Result<()> {
        if self.version != 1 {
            return Ok(());
        }
        let mut groups: HashMap<_, Vec<_>> = HashMap::new();
        for row in &self.rows {
            if let Some((block, _)) = row.selected {
                groups.entry(block).or_default().push(row);
            }
        }
        for (block, payments) in groups {
            let previous = parent(rpc, block, true).await?;
            let page = details(rpc, previous).await?;
            let first = page.chain_block_accepted_transactions.first().ok_or_else(mismatch)?;
            accepting_header(&first.chain_block_header, block, previous)?;
            if !page.removed_chain_block_hashes.is_empty() || page.added_chain_block_hashes.first() != Some(&block)
                || first.accepted_transactions.first().and_then(|r| r.verbose_data.as_ref()?.block_hash) != Some(previous)
            {
                return Err(mismatch());
            }
            for payment in payments {
                let mut rows = first.accepted_transactions.iter().filter_map(|r| r.verbose_data.as_ref())
                    .filter(|v| v.transaction_id == Some(payment.original.id()));
                let source = origin(payment, rows.next().ok_or_else(mismatch)?)?;
                if rows.next().is_some() {
                    return Err(mismatch());
                }
                check_source(rpc, payment, source).await?;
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
        let mut row = Payment { original, anchor: h(1), phase: Phase::DispatchUnknown, selected: None, revoked: None };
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
