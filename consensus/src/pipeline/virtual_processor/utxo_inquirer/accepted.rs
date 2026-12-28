//! Resolve inputs against one immutable acceptance sequence, never today's
//! UTXO set. Keep source coordinates even for rows omitted by the caller.
use std::collections::{HashMap, HashSet, hash_map::Entry};

use super::*;
use kaspa_consensus_core::{block::BlockTransactionsV3, utxo::utxo_collection::UtxoCollection};

#[derive(Clone, Copy)]
struct Position {
    group: usize,
    index: usize,
}

pub(super) struct Accepted<'a, F> {
    groups: &'a AcceptanceData,
    positions: HashMap<TransactionId, Position>,
    bodies: HashMap<usize, BlockTransactionsV3>,
    read: F,
    daa: u64,
    removed: &'a UtxoCollection,
}

impl<'a, F: FnMut(BlockHash) -> std::io::Result<BlockTransactionsV3>> Accepted<'a, F> {
    pub(super) fn new(groups: &'a AcceptanceData, daa: u64, removed: &'a UtxoCollection, read: F) -> UtxoInquirerResult<Self> {
        let mut positions = HashMap::new();
        let mut hashes = HashSet::new();
        for (group, data) in groups.iter().enumerate() {
            let mut previous = None;
            if !hashes.insert(data.block_hash) {
                return Err(UtxoInquirerError::InvalidAcceptanceData(data.block_hash));
            }
            for row in &data.accepted_transactions {
                let index = row.index_within_block as usize;
                if previous.is_some_and(|last| last >= index)
                    || positions.insert(row.transaction_id, Position { group, index }).is_some()
                {
                    return Err(UtxoInquirerError::InvalidAcceptanceData(data.block_hash));
                }
                previous = Some(index);
            }
        }
        Ok(Self { groups, positions, bodies: HashMap::new(), read, daa, removed })
    }

    // Read each required body once, including any parents that are outside
    // the query. An ID commitment alone does not authenticate the witness.
    fn body(&mut self, group: usize) -> UtxoInquirerResult<BlockTransactionsV3> {
        let data = self.groups.get(group).ok_or(UtxoInquirerError::TransactionNotFound)?;
        let block = data.block_hash;
        match self.bodies.entry(group) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(entry) => {
                let body = (self.read)(block).map_err(history_error)?;
                for row in &data.accepted_transactions {
                    let index = row.index_within_block as usize;
                    let tx = body.get(index).ok_or(UtxoInquirerError::MissingTransactionIndexOfBlock(index, block))?;
                    if tx.id() != row.transaction_id || !tx.id_is_current() {
                        return Err(UtxoInquirerError::InvalidAcceptanceData(block));
                    }
                }
                Ok(entry.insert(body).clone())
            }
        }
    }

    fn entries(
        &mut self,
        tx: &Transaction,
        group: usize,
        mut unaccepted: impl FnMut(&TransactionOutpoint) -> UtxoInquirerResult<Option<UtxoEntry>>,
    ) -> UtxoInquirerResult<Vec<UtxoEntry>> {
        let mut entries = Vec::with_capacity(tx.inputs.len());
        for input in &tx.inputs {
            let outpoint = &input.previous_outpoint;
            let missing = UtxoInquirerError::MissingUtxoEntryForOutpoint(*outpoint);
            let entry = if let Some(previous) = self.removed.get(outpoint) {
                previous.clone()
            } else if let Some(source) = self.positions.get(&outpoint.transaction_id).copied() {
                // ordered_body validates a whole group against one composed
                // view. Only a preceding group can create an intra-diff UTXO.
                if source.group >= group {
                    return Err(missing);
                }
                let body = self.body(source.group)?;
                let parent = body.get(source.index).ok_or_else(|| missing.clone())?;
                let output = parent.outputs.get(outpoint.index as usize).ok_or(missing)?;
                UtxoEntry::new(output.value, output.script_public_key.clone(), self.daa, parent.is_coinbase())
            } else {
                unaccepted(outpoint)?.ok_or(missing)?
            };
            entries.push(entry);
        }
        Ok(entries)
    }

    pub(super) fn query(
        &mut self,
        requested: Option<&MergesetBlockAcceptanceData>,
        ids: Option<Vec<TransactionId>>,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        let filter = match ids.as_deref() {
            None => None,
            Some([]) => return Err(UtxoInquirerFindTxsFromAcceptanceDataError::TxIdsFilterIsEmptyError.into()),
            Some([id]) => Some(*id),
            Some(_) => return Err(UtxoInquirerFindTxsFromAcceptanceDataError::TxIdsFilterNeedsLessOrEqualThanOneElementError.into()),
        };
        let mut result = Vec::new();
        let mut matched = false;
        let groups = self.groups;
        for (group, data) in groups.iter().enumerate() {
            if let Some(requested) = requested {
                if requested.block_hash != data.block_hash {
                    continue;
                }
                if !requested
                    .accepted_transactions
                    .iter()
                    .map(|r| (r.transaction_id, r.index_within_block))
                    .eq(data.accepted_transactions.iter().map(|r| (r.transaction_id, r.index_within_block)))
                {
                    return Err(UtxoInquirerError::InvalidAcceptanceData(data.block_hash));
                }
                matched = true;
            }
            for row in &data.accepted_transactions {
                if filter.is_some_and(|id| id != row.transaction_id) {
                    continue;
                }
                let body = self.body(group)?;
                let index = row.index_within_block as usize;
                let tx = body.get(index).ok_or(UtxoInquirerError::MissingTransactionIndexOfBlock(index, data.block_hash))?;
                let entries = self.entries(tx, group, |_| Ok(None))?;
                result.push(SignableTransaction::with_entries(tx.clone(), entries));
            }
        }
        if let Some(group) = requested
            && !matched
        {
            return Err(UtxoInquirerError::InvalidAcceptanceData(group.block_hash));
        }
        if let Some(id) = filter
            && result.is_empty()
        {
            return Err(UtxoInquirerError::MissingQueriedTransactions(vec![id]));
        }
        Ok(result)
    }

    // A raw block can also contain rejected transactions. Only those can
    // fall back to the virtual UTXO set; bind them to their actual witnesses.
    pub(super) fn populate_body(
        &mut self,
        group: usize,
        txs: Vec<Transaction>,
        mut unspent: impl FnMut(&TransactionOutpoint) -> UtxoInquirerResult<Option<UtxoEntry>>,
    ) -> UtxoInquirerResult<Vec<SignableTransaction>> {
        let block = self.groups.get(group).ok_or(UtxoInquirerError::TransactionNotFound)?.block_hash;
        let body = self.body(group)?;
        let mut originals = HashMap::new();
        for (index, tx) in body.iter().enumerate() {
            if !tx.id_is_current() || originals.insert(tx.id(), (index, tx)).is_some() {
                return Err(UtxoInquirerError::InvalidAcceptanceData(block));
            }
        }
        let mut result = Vec::with_capacity(txs.len());
        for tx in txs {
            let (index, original) = originals.remove(&tx.id()).ok_or(UtxoInquirerError::TransactionNotFound)?;
            if original != &tx {
                return Err(UtxoInquirerError::InvalidAcceptanceData(block));
            }
            let accepted = self.positions.get(&tx.id()).is_some_and(|p| p.group == group && p.index == index);
            let entries = self.entries(&tx, group, |point| if accepted { Ok(None) } else { unspent(point) })?;
            result.push(SignableTransaction::with_entries(tx, entries));
        }
        Ok(result)
    }
}
