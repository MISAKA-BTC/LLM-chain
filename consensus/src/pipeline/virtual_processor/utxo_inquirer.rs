use std::sync::Arc;

use kaspa_consensus_core::{
    BlockHash,
    acceptance_data::{AcceptanceData, MergesetBlockAcceptanceData},
    tx::{SignableTransaction, Transaction, TransactionId, TransactionOutpoint, UtxoEntry},
    utxo::{
        utxo_diff::ImmutableUtxoDiff,
        utxo_inquirer::{UtxoInquirerError, UtxoInquirerFindTxsFromAcceptanceDataError, UtxoInquirerResult},
    },
};

use super::VirtualStateProcessor;
use crate::model::stores::{
    headers::HeaderStoreReader, selected_chain::SelectedChainStoreReader, utxo_diffs::UtxoDiffsStoreReader,
    utxo_set::UtxoSetStoreReader,
};

mod accepted;
use accepted::Accepted;

#[cfg(test)]
mod tests;

pub struct MergesetAcceptanceMetaData {
    pub accepting_block_hash: BlockHash,
    pub acceptance_data: Arc<AcceptanceData>,
    pub accepting_daa_score: u64,
    pub mergeset_idx: usize,
}

impl VirtualStateProcessor {
    fn inquiry_acceptance(&self, accepting: BlockHash) -> UtxoInquirerResult<Arc<AcceptanceData>> {
        self.accepted_data_for_read_v1(accepting).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound
                || matches!(
                    err.get_ref().and_then(|e| e.downcast_ref::<kaspa_database::prelude::StoreError>()),
                    Some(kaspa_database::prelude::StoreError::KeyNotFound(_))
                )
            {
                UtxoInquirerError::MissingAcceptanceDataForChainBlock(accepting)
            } else {
                UtxoInquirerError::InvalidAcceptanceData(accepting)
            }
        })
    }

    fn inquiry_daa(&self, block: BlockHash) -> UtxoInquirerResult<u64> {
        self.headers_store.get_daa_score(block).map_err(|_| UtxoInquirerError::MissingCompactHeaderForBlockHash(block))
    }

    pub fn find_accepting_data(
        &self,
        block_hash: BlockHash,
        retention_period_root_hash: BlockHash,
        sink_hash: BlockHash,
    ) -> UtxoInquirerResult<Option<MergesetAcceptanceMetaData>> {
        // EXEC annex membership is not a DAG edge. Walk the selected ledger
        // index (including SecurityParent transitions), never the DAG parent
        // iterator. The virtual read lock held by populate_block_transactions
        // keeps this selection and its UTXO snapshot together.
        let target = self.inquiry_daa(block_hash)?;
        let first = self.selected_score_range(target, retention_period_root_hash, Search::AtLeast)?;
        let Some(ancestor) = first.first().copied() else { return Ok(None) };
        let (low, high) = {
            let chain = self.selected_chain_store.read();
            let low = chain.get_by_hash(ancestor).map_err(|_| UtxoInquirerError::MissingIndexForHash(ancestor))?;
            let (high, tip) = chain.get_tip().map_err(|_| UtxoInquirerError::MissingTipData)?;
            if tip != sink_hash || high < low {
                return Err(UtxoInquirerError::MissingIndexForHash(sink_hash));
            }
            (low, high)
        };
        for index in low..=high {
            let candidate =
                self.selected_chain_store.read().get_by_index(index).map_err(|_| UtxoInquirerError::MissingHashAtIndex(index))?;
            let acceptance_data = self.inquiry_acceptance(candidate)?;
            if let Some(mergeset_idx) = acceptance_data.iter().position(|group| group.block_hash == block_hash) {
                return Ok(Some(MergesetAcceptanceMetaData {
                    accepting_block_hash: candidate,
                    acceptance_data,
                    accepting_daa_score: self.inquiry_daa(candidate)?,
                    mergeset_idx,
                }));
            }
        }
        Ok(None)
    }

    pub fn populate_block_transactions(
        &self,
        block_hash: BlockHash,
        txs: Vec<Transaction>,
        retention_period_root_hash: BlockHash,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        let virtual_read = self.virtual_stores.read();
        let (_, sink_hash) = self.selected_chain_store.read().get_tip().map_err(|_| UtxoInquirerError::MissingTipData)?;
        let unspent = |point: &TransactionOutpoint| virtual_read.utxo_set.get(point).ok().map(|entry| (*entry).clone());
        if let Some(meta) = self.find_accepting_data(block_hash, retention_period_root_hash, sink_hash)? {
            let diff = self
                .utxo_diffs_store
                .get(meta.accepting_block_hash)
                .map_err(|_| UtxoInquirerError::MissingUtxoDiffForChainBlock(meta.accepting_block_hash))?;
            let mut accepted = Accepted::new(&meta.acceptance_data, meta.accepting_daa_score, diff.removed(), |hash| {
                self.accepted_body_for_read_v1(hash)
            })?;
            accepted.populate_body(meta.mergeset_idx, txs, unspent)
        } else {
            // No acceptance exists yet. Only current unspent entries apply.
            txs.into_iter()
                .map(|tx| {
                    let entries = tx
                        .inputs
                        .iter()
                        .map(|input| {
                            unspent(&input.previous_outpoint)
                                .ok_or(UtxoInquirerError::MissingUtxoEntryForOutpoint(input.previous_outpoint))
                        })
                        .collect::<UtxoInquirerResult<Vec<_>>>()?;
                    Ok(SignableTransaction::with_entries(tx, entries))
                })
                .collect()
        }
    }

    fn populated_at(
        &self,
        accepting: BlockHash,
        group: Option<&MergesetBlockAcceptanceData>,
        tx_ids: Option<Vec<TransactionId>>,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        let groups = self.inquiry_acceptance(accepting)?;
        let daa = self.inquiry_daa(accepting)?;
        let diff = self.utxo_diffs_store.get(accepting).map_err(|_| UtxoInquirerError::MissingUtxoDiffForChainBlock(accepting))?;
        let mut accepted = Accepted::new(&groups, daa, diff.removed(), |hash| self.accepted_body_for_read_v1(hash))?;
        accepted.query(group, tx_ids)
    }

    pub fn get_populated_transactions_by_block_acceptance_data(
        &self,
        tx_ids: Option<Vec<TransactionId>>,
        block_acceptance_data: MergesetBlockAcceptanceData,
        accepting_block: BlockHash,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        self.populated_at(accepting_block, Some(&block_acceptance_data), tx_ids)
    }

    pub fn get_populated_transactions_by_accepting_block(
        &self,
        tx_ids: Option<Vec<TransactionId>>,
        accepting_block: BlockHash,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        self.populated_at(accepting_block, None, tx_ids)
    }

    /// Assumes the caller holds the pruning read lock.
    pub fn get_populated_transactions_by_accepting_daa_score(
        &self,
        tx_ids: Option<Vec<TransactionId>>,
        accepting_block_daa_score: u64,
        retention_period_root_hash: BlockHash,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        let mut result = Vec::new();
        for block in self.accepting_chain_blocks_at_daa_score(accepting_block_daa_score, retention_period_root_hash)? {
            match self.get_populated_transactions_by_accepting_block(tx_ids.clone(), block) {
                Ok(txs) => result.extend(txs),
                Err(UtxoInquirerError::MissingQueriedTransactions(_)) => continue,
                Err(err) => return Err(err),
            }
        }
        if let Some(ids) = tx_ids {
            if result.is_empty() {
                return Err(UtxoInquirerError::MissingQueriedTransactions(ids));
            }
            if result.len() != 1 {
                return Err(UtxoInquirerError::InvalidAcceptanceData(retention_period_root_hash));
            }
        }
        Ok(result)
    }

    /// Find the earliest retained chain block with this exact DAA.
    pub fn find_accepting_chain_block_hash_at_daa_score(
        &self,
        target_daa_score: u64,
        retention_period_root_hash: BlockHash,
    ) -> UtxoInquirerResult<BlockHash> {
        self.selected_score_range(target_daa_score, retention_period_root_hash, Search::First)?
            .into_iter()
            .next()
            .ok_or(UtxoInquirerError::NoTxAtScore)
    }

    /// Return the whole retained plateau, oldest first, or an error. The
    /// selected-chain read guard covers the search and the complete range.
    pub(crate) fn accepting_chain_blocks_at_daa_score(
        &self,
        target_daa_score: u64,
        retention_period_root_hash: BlockHash,
    ) -> UtxoInquirerResult<Vec<BlockHash>> {
        self.selected_score_range(target_daa_score, retention_period_root_hash, Search::All)
    }

    fn selected_score_range(&self, target: u64, root: BlockHash, search: Search) -> UtxoInquirerResult<Vec<BlockHash>> {
        let chain = self.selected_chain_store.read();
        let low = chain.get_by_hash(root).map_err(|_| UtxoInquirerError::MissingIndexForHash(root))?;
        let (high, tip) = chain.get_tip().map_err(|_| UtxoInquirerError::MissingTipData)?;
        if low > high || chain.get_by_index(low).ok() != Some(root) {
            return Err(UtxoInquirerError::MissingIndexForHash(root));
        }
        score_range(low, high, target, search, |index| {
            let block = chain.get_by_index(index).map_err(|_| UtxoInquirerError::MissingHashAtIndex(index))?;
            if index == high && block != tip {
                return Err(UtxoInquirerError::MissingTipData);
            }
            Ok((block, self.inquiry_daa(block)?))
        })
    }
}

#[derive(Clone, Copy)]
enum Search {
    AtLeast,
    First,
    All,
}

// Same local block count bound as a PALW acceptance read. This limits
// query work only, never the number of blocks admitted at a given DAA.
const MAX_SCORE_BLOCKS: usize = 64;

fn score_range(
    mut low: u64,
    high: u64,
    target: u64,
    search: Search,
    mut read: impl FnMut(u64) -> UtxoInquirerResult<(BlockHash, u64)>,
) -> UtxoInquirerResult<Vec<BlockHash>> {
    if low > high {
        return Err(UtxoInquirerError::NoTxAtScore);
    }
    let mut upper = high;
    while low < upper {
        let mid = low + (upper - low) / 2;
        if read(mid)?.1 < target {
            low = mid + 1; // mid < upper
        } else {
            upper = mid;
        }
    }
    let (first, score) = read(low)?;
    if matches!(search, Search::AtLeast) {
        return Ok((score >= target).then_some(first).into_iter().collect());
    }
    if score != target {
        return Err(UtxoInquirerError::NoTxAtScore);
    }
    let mut blocks = vec![first];
    while matches!(search, Search::All) && low < high {
        low += 1;
        let (block, daa) = read(low)?;
        if daa > target {
            break;
        }
        if daa < target {
            return Err(UtxoInquirerError::InvalidAcceptanceData(block));
        }
        if blocks.len() >= MAX_SCORE_BLOCKS {
            return Err(UtxoInquirerError::TooManyBlocksAtScore(target, MAX_SCORE_BLOCKS));
        }
        blocks.push(block);
    }
    Ok(blocks)
}
