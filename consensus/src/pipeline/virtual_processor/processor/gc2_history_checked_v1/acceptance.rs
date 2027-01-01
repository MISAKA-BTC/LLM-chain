//! A missing physical acceptance row can be reopened from full retained
//! bodies only if the resulting groups reproduce BOTH commitments. An
//! existing publication of the same fold may supply partial acceptance.
//! For historical folds, the original UTXO delta may identify the sources.
//! No subset search, status change, DB write or repair of malformed rows.
mod delta;
pub(in super::super) use delta::read_group;
use super::{VirtualStateProcessor, binding_error, check_history_header_v1, invalid, reader_store_io_error};
use crate::model::stores::{headers::HeaderStoreReader, qf1_legacy::verify_stored_body};
use kaspa_consensus_core::{
    BlockHash,
    acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData as Group},
    block::Block,
    header::Header,
    merkle::chained_accepted_id_root,
    palw_gc2::profile::Gc2Profile,
    palw_gc2::{header::HeaderBindingError, order::OrderError, profile::HistoryLimits},
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
};
use std::io::{self, ErrorKind};

fn entries(
    block: &Block,
    hash: BlockHash,
    parent: bool,
    lease: &mut Option<NativeDemandLeaseV1>,
    input_count: &mut usize,
) -> io::Result<Group> {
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
            *input_count = input_count.checked_add(tx.inputs.len()).ok_or(ErrorKind::OutOfMemory)?;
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

// A virtual fold stores accepted IDs in execution order. Match them
// without renumbering the original source positions. A duplicate in a
// different group cannot establish which source was used: the ordered
// commitment below still has to match the actual selection.
fn project(groups: &mut AcceptanceData, ids: &[BlockHash]) -> bool {
    if ids.is_empty()
        || groups.first().and_then(|g| g.accepted_transactions.first()).map(|tx| tx.transaction_id) != ids.first().copied()
    {
        return false;
    }
    let mut rest = ids;
    for group in groups {
        group.accepted_transactions.retain(|tx| {
            if rest.first() != Some(&tx.transaction_id) {
                return false;
            }
            rest = &rest[1..];
            true
        });
    }
    rest.is_empty()
}

pub(in super::super) fn matches_ids(groups: &AcceptanceData, previous: BlockHash, expected: BlockHash) -> io::Result<bool> {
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
        Ok(chained_accepted_id_root(previous, ids) == expected)
    }
}

fn authenticate<T>(
    groups: &AcceptanceData,
    previous: BlockHash,
    expected: BlockHash,
    missing: io::Error,
    bind: impl FnOnce(&AcceptanceData) -> Result<T, HeaderBindingError>,
) -> io::Result<T> {
    if !matches_ids(groups, previous, expected)? {
        return Err(missing);
    }
    bind_order(groups, missing, bind)
}

fn historical<T>(
    groups: &mut AcceptanceData,
    previous: BlockHash,
    expected: BlockHash,
    missing: io::Error,
    recover: impl FnOnce(&mut AcceptanceData) -> io::Result<()>,
    bind: impl FnOnce(&AcceptanceData) -> Result<T, HeaderBindingError>,
) -> io::Result<T> {
    if matches_ids(groups, previous, expected)? {
        return bind_order(groups, missing, bind);
    }
    recover(groups)?;
    authenticate(groups, previous, expected, missing, bind)
}

fn bind_order<T>(
    groups: &AcceptanceData,
    missing: io::Error,
    bind: impl FnOnce(&AcceptanceData) -> Result<T, HeaderBindingError>,
) -> io::Result<T> {
    // The ID tree sorts its leaves. Only restore_link binds order, source
    // and ordinal, including an empty merge group and the EXEC annex.
    bind(groups).map_err(|error| match error {
        HeaderBindingError::WrongFoldOrder | HeaderBindingError::Acceptance(OrderError::AcceptanceEntries) => missing,
        other => binding_error(other),
    })
}

// Include every empty group and original index in the same bincode
// representation used by the physical archive. Never build a wire copy.
fn check_reopened_extent(groups: &AcceptanceData, remaining: u64) -> io::Result<()> {
    if remaining != u64::MAX && bincode::serialized_size(groups).map_err(super::invalid)? > remaining {
        return Err(super::pending(kaspa_database::prelude::StoreError::LocalResourceUnavailable(
            "reopened GC2 acceptance exceeds remaining replay byte limit".into(),
        )));
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(super) fn with_reopened_acceptance<T, R>(
        &self,
        blocks: &[BlockHash],
        profile: Gc2Profile,
        previous: BlockHash,
        header: &Header,
        missing: io::Error,
        mut remaining_bytes: u64,
        bind: impl FnOnce(&AcceptanceData) -> Result<T, HeaderBindingError>,
        visit: impl FnOnce(T, &AcceptanceData) -> io::Result<R>,
    ) -> io::Result<R> {
        let limits = profile.manifest().history;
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
        let mut input_count = 0;
        let mut remaining = u64::from(limits.max_accepted_transactions);
        for (i, &hash) in blocks.iter().enumerate() {
            if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                return Err(ErrorKind::Interrupted.into());
            }
            let header = self.headers_store.get_header(hash).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, hash)?;
            let group = self
                .block_transactions_store
                .with_acceptance_body_v1(hash, remaining + u64::from(i != 0), &mut remaining_bytes, |body| {
                    entries(&Block::from_arcs(header, body.clone()), hash, i == 0, &mut lease, &mut input_count)
                })
                .map_err(reader_store_io_error)?;
            let Some(group) = group else { return Err(missing) };
            let group = group?;
            remaining = remaining
                .checked_sub(group.accepted_transactions.len() as u64)
                .ok_or_else(|| invalid("GC2 acceptance exceeded verified body extent"))?;
            groups.push(group);
        }
        let (generation, view, publication) = self.lkg_virtual_state.load_gc2_versioned();
        let authenticated = if let Some(row) = publication
            && row.ledger_tip == blocks[0]
            && row.effective_order == header.gc2_extension.ordered_acceptance_root
            && row.parent_palw_commitment == header.palw_state_root
            && view.daa_score == header.daa_score
            && view.parents.as_slice() == header.direct_parents()
            && (view.accepted_tx_ids.len() as u64) < u64::from(limits.max_accepted_transactions) - remaining
        {
            let result = (|| {
                row.check_view(profile, &view).map_err(reader_store_io_error)?;
                if !project(&mut groups, &view.accepted_tx_ids) {
                    return Err(missing);
                }
                authenticate(&groups, previous, header.accepted_id_merkle_root, missing, bind)
            })();
            if self.lkg_virtual_state.load_versioned().0 != generation {
                return Err(super::pending(super::super::palw_historical_state_v1::HistoryGenerationChanged));
            }
            result
        } else {
            historical(
                &mut groups,
                previous,
                header.accepted_id_merkle_root,
                missing,
                |rows| delta::project(self, rows, header, &mut remaining_bytes, input_count),
                bind,
            )
        };
        let link = authenticated?;
        check_reopened_extent(&groups, remaining_bytes)?;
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
            .with_gc2_acceptance_row_v1(block, limits, u64::MAX, |row| match row {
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
    fn historical_projection_counts_all_original_inputs_before_reserving_the_debit_index() {
        use kaspa_consensus_core::tx::{TransactionInput, TransactionOutpoint};
        let base = body(false);
        let mut txs = base.transactions.to_vec();
        let point = |i| TransactionOutpoint::new(BlockHash::from_u64_word(i), 0);
        let inputs = (1..=3).map(|i| TransactionInput::new(point(i), vec![], 0, 0)).collect();
        txs.push(Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![7]));
        let mut header = (*base.header).clone();
        header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
        header.finalize();
        let b = Block::new(header, txs);
        let mut count = 5;
        let group = entries(&b, b.hash(), false, &mut None, &mut count).unwrap();
        assert_eq!((group.accepted_transactions.len(), count), (1, 8));
        entries(&base, base.hash(), false, &mut None, &mut count).unwrap();
        assert_eq!(count, 8);
        count = usize::MAX - 2;
        assert_eq!(entries(&b, b.hash(), false, &mut None, &mut count).unwrap_err().kind(), ErrorKind::OutOfMemory);
    }

    #[test]
    fn recovered_acceptance_charges_original_indices_and_empty_groups_before_delivery() {
        let b = body(true);
        let mut groups = vec![entries(&b, b.hash(), true, &mut None, &mut 0).unwrap()];
        let first = bincode::serialize(&groups).unwrap().len() as u64;
        groups.push(Group { block_hash: BlockHash::from_u64_word(42), accepted_transactions: vec![] });
        let complete = bincode::serialize(&groups).unwrap().len() as u64;
        assert_eq!(check_reopened_extent(&groups, first).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(check_reopened_extent(&groups, complete - 1).is_err());
        assert!(check_reopened_extent(&groups, complete).is_ok());
    }

    #[test]
    fn reopened_acceptance_keeps_parent_coinbase_empty_groups_and_original_indices() {
        let b = body(true);
        let parent = entries(&b, b.hash(), true, &mut None, &mut 0).unwrap();
        assert_eq!(parent.accepted_transactions.len(), 2);
        assert_eq!(parent.accepted_transactions[0].index_within_block, 0);
        let merged = entries(&b, b.hash(), false, &mut None, &mut 0).unwrap();
        assert_eq!(merged.accepted_transactions.len(), 1);
        assert_eq!(merged.accepted_transactions[0].index_within_block, 1);
        assert_eq!(merged.accepted_transactions[0].transaction_id, b.transactions[1].id());
        let empty = body(false);
        assert!(entries(&empty, empty.hash(), false, &mut None, &mut 0).unwrap().accepted_transactions.is_empty());
        assert_eq!(entries(&b, empty.hash(), false, &mut None, &mut 0).unwrap_err().kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn reopened_partial_acceptance_uses_the_published_sequence_without_renumbering_or_inventing_a_source() {
        let h = BlockHash::from_u64_word;
        let group = |block, ids: &[u64]| Group {
            block_hash: h(block),
            accepted_transactions: ids
                .iter()
                .enumerate()
                .map(|(i, id)| AcceptedTxEntry { transaction_id: h(*id), index_within_block: i as u32 + u32::from(block != 1) })
                .collect(),
        };
        let original = vec![group(1, &[10, 11, 12]), group(2, &[13]), group(3, &[14, 15])];
        for ids in [vec![], vec![h(12)], vec![h(10), h(16)], vec![h(10), h(12), h(11)]] {
            assert!(!project(&mut original.clone(), &ids));
        }
        let mut rows = original;
        let ids = vec![h(10), h(12), h(15)];
        assert!(project(&mut rows, &ids));
        assert_eq!(rows[0].accepted_transactions[1].index_within_block, 2);
        assert!(rows[1].accepted_transactions.is_empty());
        assert_eq!(rows[2].accepted_transactions[0].index_within_block, 2);
        let root = chained_accepted_id_root(h(20), ids);
        assert!(authenticate(&rows, h(20), root, missing(), |_| Ok(())).is_ok());
        assert!(authenticate::<()>(&rows, h(20), root, missing(), |_| Err(HeaderBindingError::WrongFoldOrder)).is_err());
    }

    #[test]
    fn reopened_acceptance_needs_both_roots_and_preserves_partial_acceptance_as_missing() {
        let b = body(true);
        let mut groups = vec![entries(&b, b.hash(), true, &mut None, &mut 0).unwrap()];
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
