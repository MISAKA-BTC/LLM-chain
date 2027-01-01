//! A missing physical acceptance row can be reopened from full retained
//! bodies only if the resulting groups reproduce BOTH commitments. Partial
//! acceptance still needs the actual row or ordinary execution. No subsets,
//! new status, persistent repair or replacement of a malformed row.
use super::{VirtualStateProcessor, binding_error, check_history_header_v1, invalid, reader_store_io_error};
use crate::model::stores::{headers::HeaderStoreReader, qf1_legacy::verify_stored_body};
use kaspa_consensus_core::{
    BlockHash,
    acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData as Group},
    block::Block,
    merkle::chained_accepted_id_root,
    palw_gc2::{header::HeaderBindingError, order::OrderError, profile::HistoryLimits},
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
};
use std::io::{self, ErrorKind};

fn entries(block: &Block, hash: BlockHash, parent: bool, lease: &mut Option<NativeDemandLeaseV1>) -> io::Result<Group> {
    verify_stored_body(block, hash)?;
    let count = block.transactions.len() - usize::from(!parent);
    if count > 0
        && let Some(owner) = lease.as_mut()
    {
        owner
            .grow_pending_memory_v1((count as u64).checked_mul(size_of::<AcceptedTxEntry>() as u64).ok_or(ErrorKind::OutOfMemory)?)
            .map_err(super::pending)?;
    }
    let mut accepted_transactions = Vec::new();
    accepted_transactions.try_reserve_exact(count).map_err(|_| ErrorKind::OutOfMemory)?;
    for (i, tx) in block.transactions.iter().enumerate() {
        if tx.is_coinbase() != (i == 0) {
            return Err(invalid("GC2 acceptance source changed coinbase position"));
        }
        if parent || i != 0 {
            accepted_transactions.push(AcceptedTxEntry {
                transaction_id: tx.id(),
                index_within_block: u32::try_from(i).map_err(|_| invalid("GC2 acceptance index overflow"))?,
            });
        }
    }
    if let Some(owner) = lease {
        owner.materialized_v1();
    }
    Ok(Group { block_hash: hash, accepted_transactions })
}

fn authenticate<T>(
    groups: &AcceptanceData,
    previous: BlockHash,
    expected: BlockHash,
    missing: io::Error,
    bind: impl FnOnce(&AcceptanceData) -> Result<T, HeaderBindingError>,
) -> io::Result<T> {
    let count = groups.iter().try_fold(0usize, |n, g| n.checked_add(g.accepted_transactions.len())).ok_or(ErrorKind::OutOfMemory)?;
    {
        // One ID vector, stable sort scratch, and fewer than 4N tree nodes.
        let unit = 2 * size_of::<BlockHash>() + 4 * size_of::<Option<BlockHash>>();
        let bytes = count.checked_mul(unit).ok_or(ErrorKind::OutOfMemory)?;
        let _workspace = reserve_native_pending_requests_v1(bytes as u64).map_err(super::pending)?;
        let mut ids = Vec::new();
        ids.try_reserve_exact(count).map_err(|_| ErrorKind::OutOfMemory)?;
        for group in groups {
            ids.extend(group.accepted_transactions.iter().map(|tx| tx.transaction_id));
        }
        if chained_accepted_id_root(previous, ids) != expected {
            return Err(missing);
        }
    }
    // The ID tree sorts its leaves. Only restore_link binds order, source
    // and ordinal, including an empty merge group and the EXEC annex.
    bind(groups).map_err(|error| match error {
        HeaderBindingError::WrongFoldOrder | HeaderBindingError::Acceptance(OrderError::AcceptanceEntries) => missing,
        other => binding_error(other),
    })
}

impl VirtualStateProcessor {
    pub(super) fn with_reopened_acceptance<T, R>(
        &self,
        blocks: &[BlockHash],
        limits: HistoryLimits,
        previous: BlockHash,
        expected: BlockHash,
        missing: io::Error,
        bind: impl FnOnce(&AcceptanceData) -> Result<T, HeaderBindingError>,
        visit: impl FnOnce(T, &AcceptanceData) -> io::Result<R>,
    ) -> io::Result<R> {
        if blocks.is_empty() || blocks.len() > limits.max_merge_groups as usize {
            return Err(missing);
        }
        let bytes = blocks.len().checked_mul(size_of::<Group>()).ok_or(ErrorKind::OutOfMemory)?;
        let mut lease = reserve_native_pending_requests_v1(bytes as u64).map_err(super::pending)?;
        let mut groups = Vec::new();
        groups.try_reserve_exact(blocks.len()).map_err(|_| ErrorKind::OutOfMemory)?;
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        let mut remaining = u64::from(limits.max_accepted_transactions);
        for (i, &hash) in blocks.iter().enumerate() {
            if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                return Err(ErrorKind::Interrupted.into());
            }
            let header = self.headers_store.get_header(hash).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, hash)?;
            let group = self
                .block_transactions_store
                .with_acceptance_body_v1(hash, remaining + u64::from(i != 0), |body| {
                    entries(&Block::from_arcs(header, body.clone()), hash, i == 0, &mut lease)
                })
                .map_err(reader_store_io_error)?;
            let Some(group) = group else { return Err(missing) };
            let group = group?;
            remaining = remaining
                .checked_sub(group.accepted_transactions.len() as u64)
                .ok_or_else(|| invalid("GC2 acceptance exceeded verified body extent"))?;
            groups.push(group);
        }
        let link = authenticate(&groups, previous, expected, missing, bind)?;
        visit(link, &groups)
    }

    // Ordinary RPC and funding readers keep their existing physical reads
    // and caller limits. Reopen an absent row only under the exact active
    // profile. Physical export/audit readers deliberately remain strict.
    pub(crate) fn with_gc2_payment_acceptance_v1<T>(
        &self,
        block: BlockHash,
        limits: HistoryLimits,
        visit: impl FnOnce(&AcceptanceData) -> io::Result<T>,
    ) -> io::Result<T> {
        self.acceptance_data_store
            .with_gc2_acceptance_row_v1(block, limits, |row| match row {
                Ok(data) => visit(data),
                Err(missing) => {
                    let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
                    check_history_header_v1(&header, block)?;
                    if self
                        .native_redemption_params_v33
                        .isolated_gc2_profile_at(header.daa_score)
                        .is_none_or(|profile| profile.manifest().history != limits)
                    {
                        return Err(reader_store_io_error(missing));
                    }
                    self.with_accepted_link_inner_v1(block, |_, data| visit(data))
                }
            })
            .map_err(reader_store_io_error)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::genesis::SIMNET_GENESIS, subnets::SUBNETWORK_ID_NATIVE, tx::Transaction};
    fn missing() -> io::Error {
        io::ErrorKind::NotFound.into()
    }
    fn body(extra: bool) -> Block {
        let block = Block::from(&SIMNET_GENESIS);
        let mut txs = block.transactions.to_vec();
        if extra {
            txs.push(Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![7]));
        }
        let mut header = (*block.header).clone();
        header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
        header.finalize();
        Block::new(header, txs)
    }

    #[test]
    fn reopened_acceptance_keeps_parent_coinbase_empty_groups_and_original_indices() {
        let b = body(true);
        let parent = entries(&b, b.hash(), true, &mut None).unwrap();
        assert_eq!(parent.accepted_transactions.len(), 2);
        assert_eq!(parent.accepted_transactions[0].index_within_block, 0);
        let merged = entries(&b, b.hash(), false, &mut None).unwrap();
        assert_eq!(merged.accepted_transactions.len(), 1);
        assert_eq!(merged.accepted_transactions[0].index_within_block, 1);
        assert_eq!(merged.accepted_transactions[0].transaction_id, b.transactions[1].id());
        let empty = body(false);
        assert!(entries(&empty, empty.hash(), false, &mut None).unwrap().accepted_transactions.is_empty());
        assert_eq!(entries(&b, empty.hash(), false, &mut None).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn reopened_acceptance_needs_both_roots_and_preserves_partial_acceptance_as_missing() {
        let b = body(true);
        let mut groups = vec![entries(&b, b.hash(), true, &mut None).unwrap()];
        let previous = BlockHash::from_u64_word(7);
        let root = chained_accepted_id_root(previous, b.transactions.iter().map(|t| t.id()).collect());
        let partial = chained_accepted_id_root(previous, vec![b.transactions[0].id()]);
        for (base, wanted) in [(previous, partial), (BlockHash::default(), root)] {
            let result = authenticate::<()>(&groups, base, wanted, missing(), |_| panic!());
            assert_eq!(result.unwrap_err().kind(), ErrorKind::NotFound);
        }
        let bind = |data: &AcceptanceData| {
            if data[0].accepted_transactions[1].index_within_block == 1 { Ok(17) } else { Err(HeaderBindingError::WrongFoldOrder) }
        };
        assert_eq!(authenticate(&groups, previous, root, missing(), bind).unwrap(), 17);
        groups[0].accepted_transactions[1].index_within_block = 2;
        assert_eq!(authenticate(&groups, previous, root, missing(), bind).unwrap_err().kind(), ErrorKind::NotFound);
        let wrong = authenticate::<()>(&groups, previous, root, missing(), |_| Err(HeaderBindingError::WrongRecord));
        assert_eq!(wrong.unwrap_err().kind(), ErrorKind::InvalidData);
    }
}
