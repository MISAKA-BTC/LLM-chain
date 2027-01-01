use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::tx::{TransactionInput, TransactionOutput};
use kaspa_consensus_core::{BlockHasher, tx::Transaction};
use kaspa_consensus_core::{
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    subnets::SUBNETWORK_ID_SIZE,
};
use kaspa_database::prelude::CachePolicy;
use kaspa_database::prelude::DB;
use kaspa_database::prelude::StoreError;
use kaspa_database::prelude::{BatchDbWriter, CachedDbAccess, DirectDbWriter};
use kaspa_database::registry::DatabaseStorePrefixes;
use kaspa_utils::mem_size::MemSizeEstimator;
use rocksdb::WriteBatch;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod tx_id_projection;
mod cold;
pub(crate) use cold::{BodySweep, verify_body_row};

pub trait BlockTransactionsStoreReader {
    fn get(&self, hash: BlockHash) -> Result<kaspa_consensus_core::block::BlockTransactionsV3, StoreError>;
}

pub trait BlockTransactionsStore: BlockTransactionsStoreReader {
    // This is append only
    fn insert(&self, hash: BlockHash, transactions: kaspa_consensus_core::block::BlockTransactionsV3) -> Result<(), StoreError>;
    fn delete(&self, hash: BlockHash) -> Result<(), StoreError>;
}

#[derive(Clone, Serialize, Deserialize)]
struct BlockBody(kaspa_consensus_core::block::BlockTransactionsV3);

impl MemSizeEstimator for BlockBody {
    fn estimate_mem_bytes(&self) -> usize {
        // This is the immutable allocation retained by a cache entry, not a
        // serialized-length estimate. PQ P2PKH witnesses are normally 7,226 B,
        // and their 69 B output scripts spill the 35 B inline SmallVec.
        let mut bytes = size_of::<Self>()
            .saturating_add(size_of::<Vec<Transaction>>())
            .saturating_add(2 * size_of::<usize>()) // Arc strong/weak counters
            .saturating_add(self.0.capacity().saturating_mul(size_of::<Transaction>()));
        for tx in self.0.iter() {
            bytes = bytes
                .saturating_add(tx.inputs.capacity().saturating_mul(size_of::<TransactionInput>()))
                .saturating_add(tx.outputs.capacity().saturating_mul(size_of::<TransactionOutput>()))
                .saturating_add(tx.payload.capacity());
            for input in &tx.inputs {
                bytes = bytes.saturating_add(input.signature_script.capacity());
            }
            for output in &tx.outputs {
                bytes = bytes.saturating_add(output.script_public_key.heap_capacity_bytes());
            }
        }
        bytes
    }
}

/// A DB + cache implementation of `BlockTransactionsStore` trait, with concurrency support.
#[derive(Clone)]
pub struct DbBlockTransactionsStore {
    db: Arc<DB>,
    access: CachedDbAccess<BlockHash, BlockBody, BlockHasher>,
    pack_bodies: bool,
}

impl DbBlockTransactionsStore {
    pub fn new(db: Arc<DB>, cache_policy: CachePolicy) -> Self {
        Self { db: Arc::clone(&db), pack_bodies: false, access: CachedDbAccess::new(db, cache_policy, DatabaseStorePrefixes::BlockTransactions.into()) }
    }

    pub fn clone_with_new_cache(&self, cache_policy: CachePolicy) -> Self {
        Self::new(Arc::clone(&self.db), cache_policy).with_body_packing(self.pack_bodies)
    }

    pub(crate) fn with_body_packing(mut self, enabled: bool) -> Self {
        self.pack_bodies = enabled;
        self
    }

    fn encode_body(&self, block: BlockHash, bytes: Vec<u8>) -> Vec<u8> {
        if self.pack_bodies {
            cold::pack(block, &bytes).unwrap_or(bytes)
        } else {
            bytes
        }
    }

    /// Read stored cached IDs without cold-decoding a transaction body. A warm
    /// Arc cache hit is borrowed; a cold row remains pinned through both scans.
    /// This ticket covers only the newly owned IDs, not RocksDB pin/cache memory.
    pub fn rpc_transaction_ids_v1(
        &self,
        hash: BlockHash,
    ) -> Result<kaspa_consensus_core::block::RetainedTransactionIdsV1, StoreError> {
        use kaspa_consensus_core::block::RetainedTransactionIdsV1;
        use kaspa_core::memory_budget::{MemoryClass, global_memory_budget};
        let reserve = |bytes| {
            global_memory_budget()
                .try_reserve(MemoryClass::Snapshot, bytes)
                .map_err(|why| StoreError::LocalResourceUnavailable(why.to_string()))
        };
        if let Some(body) = self.access.read_from_cache(hash) {
            let bytes = tx_id_projection::id_reservation_bytes::<kaspa_consensus_core::tx::TransactionId>(body.0.len())
                .ok_or_else(|| StoreError::LocalResourceUnavailable("transaction IDs allocation overflow".into()))?;
            let mut ids = RetainedTransactionIdsV1 { ids: Vec::new(), memory: Some(reserve(bytes)?) };
            ids.ids.try_reserve_exact(body.0.len()).map_err(|why| StoreError::LocalResourceUnavailable(why.to_string()))?;
            ids.ids.extend(body.0.iter().map(Transaction::id));
            ids.memory.as_ref().unwrap().materialized();
            return Ok(ids);
        }
        let prefix: Vec<u8> = DatabaseStorePrefixes::BlockTransactions.into();
        let key = kaspa_database::prelude::DbKey::new(&prefix, hash);
        let bytes = self.db.get_pinned(&key)?.ok_or(StoreError::KeyNotFound(key))?;
        let bytes = cold::decode(hash, &bytes)?;
        let ids =
            tx_id_projection::project_ids(&bytes, reserve, kaspa_consensus_core::tx::TransactionId::from_bytes).map_err(|why| {
                match why {
                    tx_id_projection::ProjectionError::Codec(error) => StoreError::DataInconsistency(error.to_string()),
                    tx_id_projection::ProjectionError::Capacity(error) => error,
                    tx_id_projection::ProjectionError::Allocation(error) => StoreError::LocalResourceUnavailable(error.to_string()),
                }
            })?;
        ids.lease.materialized();
        Ok(RetainedTransactionIdsV1 { ids: ids.ids, memory: Some(ids.lease) })
    }

    pub fn has(&self, hash: BlockHash) -> Result<bool, StoreError> {
        self.access.has(hash)
    }

    /// A cached body is insufficient to clear a durable import marker.
    /// Check the stored envelope and framing, one pinned row at a time.
    pub(crate) fn verify_stored_body_v1(&self, hash: BlockHash) -> Result<bool, StoreError> {
        let prefix: Vec<u8> = DatabaseStorePrefixes::BlockTransactions.into();
        let key = kaspa_database::prelude::DbKey::new(&prefix, hash);
        let Some(row) = self.db.get_pinned(&key)? else { return Ok(false) };
        cold::verify_body_row(key.as_ref(), &row, self.pack_bodies)?;
        Ok(true)
    }

    /// Read only the EXEC carrier from pinned history, without decoding the
    /// surrounding transactions or extending their lifetime in the body cache.
    pub(crate) fn read_private_moe2_exec_slot(
        &self,
        close: &kaspa_consensus_core::header::Header,
        slot: u64,
        reservation: BlockHash,
    ) -> Result<(BlockHash, kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot), StoreError> {
        use kaspa_consensus_core::{
            palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        };
        let prefix = [u8::from(DatabaseStorePrefixes::BlockTransactions)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, close.hash);
        let raw = self.db.get_pinned(&key)?.ok_or(StoreError::KeyNotFound(key))?;
        let raw = cold::decode(close.hash, &raw)?;
        let mut payload = None;
        let mut multiple = false;
        tx_id_projection::scan_transactions(&raw, |_, subnet, bytes| {
            if subnet == AsRef::<[u8]>::as_ref(&SUBNETWORK_ID_PALW_LIFECYCLE) && bytes.starts_with(EXEC_CLOSE_CARRIER_TAG) {
                multiple |= payload.replace(bytes).is_some();
            }
        })
        .map_err(|error| StoreError::DataInconsistency(error.to_string()))?;
        let payload = payload
            .filter(|_| !multiple)
            .ok_or_else(|| StoreError::DataInconsistency("expected one private EXEC carrier in the stored close".into()))?;
        ExecCloseCarrier::read_reserved_slot(close, payload, slot, reservation)
            .map_err(|error| StoreError::DataInconsistency(format!("stored private EXEC carrier: {error:?}")))
    }

    /// Price a historical Full replay from the same body as the archive
    /// reader, without constructing a Transaction or accepting the cached ID
    /// as verification. None means that its input suite cannot fit this table.
    pub(crate) fn archived_input_usage_v2(
        &self,
        block: BlockHash,
        index: u32,
        expected: BlockHash,
        limit: u64,
    ) -> Result<Option<kaspa_consensus_core::pq_accounts::auth_limits::Usage>, StoreError> {
        let prefix = [u8::from(DatabaseStorePrefixes::BlockTransactions)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, block);
        let pinned = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        let raw = cold::decode(block, &pinned)?;
        if raw.len() as u64 > limit {
            return Ok(None);
        }
        input_usage_from_archive_v2(&raw, index, expected)
    }

    /// Scan a bounded, pinned block once for the ordered accepted suffix.
    /// Release each transaction before decoding the next. The caller
    /// checks the decoded identity against the accepted ID at that index.
    pub(crate) fn visit_archive_suffix_v2(
        &self,
        block: BlockHash,
        rows: &mut dyn Iterator<Item = Result<kaspa_consensus_core::acceptance_data::AcceptedTxEntry, StoreError>>,
        maximum_bytes: u64,
        maximum_heap: u64,
        mut visit: impl FnMut(BlockHash, &Transaction) -> Result<(), StoreError>,
    ) -> Result<u64, StoreError> {
        let prefix = [u8::from(DatabaseStorePrefixes::BlockTransactions)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, block);
        let raw = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        let raw = cold::decode(block, &raw)?;
        let bytes = raw.len() as u64;
        if bytes > maximum_bytes {
            return Err(StoreError::LocalResourceUnavailable("suffix block exceeds replay byte limit".into()));
        }
        scan_archive_suffix_v2(&raw, rows, |id, wire, heap| {
            if heap > maximum_heap {
                return Err(StoreError::LocalResourceUnavailable("suffix transaction exceeds replay heap".into()));
            }
            let lease = reserve_native_pending_requests_v1(heap)
                .map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?
                .ok_or_else(|| StoreError::LocalResourceUnavailable("suffix allocator is not armed".into()))?;
            let tx: Transaction = bincode::deserialize(wire)?;
            lease.materialized_v1();
            visit(id, &tx)
        })?;
        Ok(bytes)
    }

    /// Borrow the existing block body and decode only the accepted transaction
    /// after checking its typed allocation bound. Do not populate the cache.
    pub(crate) fn archive_transaction_v2(
        &self,
        block: BlockHash,
        index: u32,
        maximum_bytes: u64,
        maximum_heap: u64,
    ) -> Result<(ArchivedTransactionV2, u64), StoreError> {
        self.archive_transaction_with_limits_v2(block, index, maximum_bytes, maximum_heap)?
            .map_err(|why| StoreError::LocalResourceUnavailable(why.into()))
    }

    /// The inner error denotes a deterministic paid limit. A missing archive,
    /// bad framing or local allocator refusal still uses the outer error.
    pub(crate) fn archive_transaction_with_limits_v2(
        &self,
        block: BlockHash,
        index: u32,
        maximum_bytes: u64,
        maximum_heap: u64,
    ) -> Result<Result<(ArchivedTransactionV2, u64), &'static str>, StoreError> {
        let prefix = [u8::from(DatabaseStorePrefixes::BlockTransactions)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, block);
        let raw = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        let raw = cold::decode(block, &raw)?;
        let bytes = raw.len() as u64;
        if bytes > maximum_bytes {
            return Ok(Err("block archive exceeds replay byte limit"));
        }
        let (wire, heap) = archived_transaction_wire_v2(&raw, index)?
            .ok_or_else(|| StoreError::DataInconsistency("accepted transaction index outside archived block".into()))?;
        if heap > maximum_heap {
            return Ok(Err("archived transaction exceeds replay heap limit"));
        }
        // The bounded scan above priced this allocation. The pending
        // request also charges ordinary nodes without a strict checker.
        // Refusal or a missing owner must remain a local resource error.
        let lease = reserve_native_pending_requests_v1(heap)
            .map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?
            .ok_or_else(|| StoreError::LocalResourceUnavailable("archive transaction allocator is not armed".into()))?;
        let transaction = bincode::deserialize(wire)?;
        lease.materialized_v1();
        Ok(Ok((ArchivedTransactionV2 { transaction, heap, lease }, bytes)))
    }

    // Reopen exactly one original body at a time. Price every nested
    // vector before decoding. This read must not populate a cache or let a
    // retained transaction escape its reservation.
    pub(crate) fn with_acceptance_body_v1<T>(
        &self,
        block: BlockHash,
        maximum: u64,
        remaining_bytes: &mut u64,
        visit: impl FnOnce(&kaspa_consensus_core::block::BlockTransactionsV3) -> T,
    ) -> Result<Option<T>, StoreError> {
        let key = kaspa_database::prelude::DbKey::new(&[DatabaseStorePrefixes::BlockTransactions as u8], block);
        let raw = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        let raw = cold::decode_charged(block, &raw, remaining_bytes)?;
        with_acceptance_body(&raw, maximum, visit)
    }

    pub fn insert_batch(
        &self,
        batch: &mut WriteBatch,
        hash: BlockHash,
        transactions: kaspa_consensus_core::block::BlockTransactionsV3,
    ) -> Result<(), StoreError> {
        if self.access.has(hash)? {
            return Err(StoreError::KeyAlreadyExists(hash.to_string()));
        }
        self.access.write_with_encoder(BatchDbWriter::new(batch), hash, BlockBody(transactions), |bytes| self.encode_body(hash, bytes))?;
        Ok(())
    }

    pub fn delete_batch(&self, batch: &mut WriteBatch, hash: BlockHash) -> Result<(), StoreError> {
        self.access.delete(BatchDbWriter::new(batch), hash)
    }
}

impl BlockTransactionsStoreReader for DbBlockTransactionsStore {
    fn get(&self, hash: BlockHash) -> Result<kaspa_consensus_core::block::BlockTransactionsV3, StoreError> {
        Ok(self.access.read_with_decoder(hash, |row| {
            let bytes = cold::decode(hash, row)?;
            Ok(bincode::deserialize(&bytes)?)
        })?.0)
    }
}

impl BlockTransactionsStore for DbBlockTransactionsStore {
    fn insert(&self, hash: BlockHash, transactions: kaspa_consensus_core::block::BlockTransactionsV3) -> Result<(), StoreError> {
        if self.access.has(hash)? {
            return Err(StoreError::KeyAlreadyExists(hash.to_string()));
        }
        self.access.write_with_encoder(DirectDbWriter::new(&self.db), hash, BlockBody(transactions), |bytes| self.encode_body(hash, bytes))?;
        Ok(())
    }

    fn delete(&self, hash: BlockHash) -> Result<(), StoreError> {
        self.access.delete(DirectDbWriter::new(&self.db), hash)
    }
}

pub(crate) struct ArchivedTransactionV2 {
    pub transaction: Transaction,
    pub heap: u64,
    pub lease: NativeDemandLeaseV1,
}

/// Scan the existing bincode BlockBody/Transaction representations. Counts
/// cannot allocate or advance past a complete field. Even when the selected
/// transaction comes first, validate the rest of the stored framing.
fn archived_transaction_wire_v2(raw: &[u8], index: u32) -> Result<Option<(&[u8], u64)>, StoreError> {
    scan_archived_transaction_v2(raw, index, |_, _| {})
}

fn input_usage_from_archive_v2(
    raw: &[u8],
    index: u32,
    expected: BlockHash,
) -> Result<Option<kaspa_consensus_core::pq_accounts::auth_limits::Usage>, StoreError> {
    use kaspa_consensus_core::pq_accounts::auth_limits::{TX_MAX, Usage, native_input_shape};
    let mut usage = Some(Usage::default());
    let (wire, _) = scan_archived_transaction_v2(raw, index, |script, sig_ops| {
        usage = usage.and_then(|sum| sum.add_checked(native_input_shape(script, sig_ops).ok()?).ok())
            .filter(|amount| amount.fits(TX_MAX));
    })?.ok_or_else(|| StoreError::DataInconsistency("missing archived transaction".into()))?;
    if !wire.ends_with(&expected.as_bytes()) {
        return Err(StoreError::DataInconsistency("archived transaction ID differs from acceptance".into()));
    }
    Ok(usage.filter(|u| u.checks != 0))
}

fn scan_archived_transaction_v2<'a>(
    raw: &'a [u8],
    index: u32,
    input: impl FnMut(&[u8], u8),
) -> Result<Option<(&'a [u8], u64)>, StoreError> {
    let mut selected = None;
    scan_archive_rows_v2(raw, Some(index), input, |position, wire, heap| {
        if position == u64::from(index) {
            selected = Some((wire, heap));
        }
        Ok(())
    })?;
    Ok(selected)
}

fn scan_archive_suffix_v2(
    raw: &[u8],
    rows: &mut dyn Iterator<Item = Result<kaspa_consensus_core::acceptance_data::AcceptedTxEntry, StoreError>>,
    mut visit: impl FnMut(BlockHash, &[u8], u64) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let mut next = rows.next().transpose()?;
    scan_archive_rows_v2(
        raw,
        None,
        |_, _| {},
        |position, wire, heap| {
            if let Some(row) = &next {
                let expected = u64::from(row.index_within_block);
                if expected < position {
                    return Err(StoreError::DataInconsistency("accepted suffix indices are not increasing".into()));
                }
                if expected == position {
                    visit(row.transaction_id, wire, heap)?;
                    next = rows.next().transpose()?;
                }
            }
            Ok(())
        },
    )?;
    if next.is_some() {
        return Err(StoreError::DataInconsistency("suffix index outside archived block".into()));
    }
    Ok(())
}

fn with_acceptance_body<T>(
    raw: &[u8],
    maximum: u64,
    visit: impl FnOnce(&kaspa_consensus_core::block::BlockTransactionsV3) -> T,
) -> Result<Option<T>, StoreError> {
    let mut heap = 256u64;
    let mut count = 0;
    scan_archive_rows_v2(raw, None, |_, _| {}, |index, _, allocated| {
        count = index + 1;
        heap = heap.checked_add(allocated).ok_or_else(|| StoreError::LocalResourceUnavailable("acceptance body size overflow".into()))?;
        Ok(())
    })?;
    if count == 0 {
        return Err(StoreError::DataInconsistency("empty stored acceptance body".into()));
    }
    if count > maximum {
        return Ok(None);
    }
    let lease = reserve_native_pending_requests_v1(heap).map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
    let body: BlockBody = bincode::deserialize(raw)?;
    if let Some(owner) = &lease {
        owner.materialized_v1();
    }
    Ok(Some(visit(&body.0)))
}

fn scan_archive_rows_v2<'a>(
    raw: &'a [u8],
    meter: Option<u32>,
    mut input: impl FnMut(&[u8], u8),
    mut visit: impl FnMut(u64, &'a [u8], u64) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    fn invalid() -> StoreError {
        StoreError::DataInconsistency("malformed archived block transactions".into())
    }
    fn take<'a>(raw: &mut &'a [u8], count: usize) -> Result<&'a [u8], StoreError> {
        let (head, tail) = raw.split_at_checked(count).ok_or_else(invalid)?;
        *raw = tail;
        Ok(head)
    }
    fn count(raw: &mut &[u8]) -> Result<u64, StoreError> {
        Ok(u64::from_le_bytes(take(raw, 8)?.try_into().map_err(|_| invalid())?))
    }
    fn blob(raw: &mut &[u8]) -> Result<u64, StoreError> {
        let size = count(raw)?;
        take(raw, usize::try_from(size).map_err(|_| invalid())?)?;
        Ok(size)
    }
    fn hash(raw: &mut &[u8]) -> Result<(), StoreError> {
        if blob(raw)? != 64 {
            return Err(invalid());
        }
        Ok(())
    }
    fn grow(heap: &mut u64, count: u64, unit: usize) -> Result<(), StoreError> {
        *heap = count.checked_mul(unit as u64).and_then(|n| n.checked_mul(2)).and_then(|n| heap.checked_add(n)).ok_or_else(invalid)?;
        Ok(())
    }

    let mut cursor = raw;
    let transactions = count(&mut cursor)?;
    for position in 0..transactions {
        let start = cursor;
        take(&mut cursor, 2)?; // version
        let mut heap = size_of::<Transaction>() as u64;
        let inputs = count(&mut cursor)?;
        grow(&mut heap, inputs, size_of::<TransactionInput>())?;
        for _ in 0..inputs {
            hash(&mut cursor)?;
            take(&mut cursor, 4)?; // outpoint index
            let len = count(&mut cursor)?;
            let script = take(&mut cursor, usize::try_from(len).map_err(|_| invalid())?)?;
            grow(&mut heap, len, 1)?;
            let tail = take(&mut cursor, 8 + 1)?; // sequence and sigops
            if meter.is_some_and(|index| position == u64::from(index)) {
                input(script, tail[8]);
            }
        }
        let outputs = count(&mut cursor)?;
        grow(&mut heap, outputs, size_of::<TransactionOutput>())?;
        for _ in 0..outputs {
            take(&mut cursor, 8 + 2)?; // amount and script version
            grow(&mut heap, blob(&mut cursor)?, 1)?;
        }
        take(&mut cursor, 8 + SUBNETWORK_ID_SIZE + 8)?; // lock, subnetwork and gas
        grow(&mut heap, blob(&mut cursor)?, 1)?;
        take(&mut cursor, 8)?; // mass
        hash(&mut cursor)?; // cached id; caller revalidates the actual transaction
        visit(position, &start[..start.len() - cursor.len()], heap)?;
    }
    if !cursor.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
#[path = "block_transactions/retained_body_v3_tests.rs"]
mod retained_body_v3_tests;

#[cfg(test)]
#[path = "block_transactions/capacity_weight_tests.rs"]
mod capacity_weight_tests;

#[cfg(test)]
#[path = "block_transactions/tx_id_projection_tests.rs"]
mod tx_id_projection_tests;

#[cfg(test)]
mod archive_tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{ScriptPublicKey, TransactionOutpoint},
    };

    #[test]
    fn acceptance_replay_prices_the_whole_body_and_checks_its_tail_before_visiting() {
        let txs: Vec<_> = (0..2).map(|n| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![n])).collect();
        let mut raw = bincode::serialize(&BlockBody(txs.into())).unwrap();
        assert!(with_acceptance_body::<()>(&raw, 1, |_| panic!()).unwrap().is_none());
        assert_eq!(with_acceptance_body(&raw, 2, |body| body.len()).unwrap(), Some(2));
        raw.pop();
        assert!(with_acceptance_body(&raw, 1, |_| ()).is_err());
        assert!(with_acceptance_body(&0u64.to_le_bytes(), 1, |_| ()).is_err());
    }

    #[test]
    fn assignment_suffix_streams_only_accepted_indices_and_rejects_trailing_damage() {
        use kaspa_consensus_core::acceptance_data::AcceptedTxEntry;
        let txs: Vec<_> = (0u8..40).map(|n| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![n])).collect();
        let raw = bincode::serialize(&BlockBody(txs.clone().into())).unwrap();
        let read = |bytes: &[u8], indices: &[u32]| {
            let mut rows = indices.iter().map(|&index| {
                Ok(AcceptedTxEntry {
                    transaction_id: txs.get(index as usize).map(Transaction::id).unwrap_or_default(),
                    index_within_block: index,
                })
            });
            let mut visited = Vec::new();
            scan_archive_suffix_v2(bytes, &mut rows, |id, wire, heap| {
                let tx: Transaction = bincode::deserialize(wire)?;
                assert_eq!(id, tx.id());
                assert!(tx.id_is_current());
                assert!(heap >= size_of::<Transaction>() as u64);
                visited.push(u32::from(tx.payload[0]));
                Ok(())
            })
            .map(|_| visited)
        };
        let selected: Vec<u32> = (3..40).filter(|i| *i != 17).collect();
        assert_eq!(read(&raw, &selected).unwrap(), selected);
        for bad in [[4, 4], [9, 7], [1, 40]] {
            assert!(read(&raw, &bad).is_err());
        }
        assert!(read(&raw[..raw.len() - 1], &[3]).is_err());
    }

    #[test]
    fn archive_input_meter_uses_only_selected_scripts_and_requires_the_exact_id_and_tail() {
        use kaspa_consensus_core::pq_accounts::{auth_limits::Scheme, native};
        let make = |sig_ops, bytes| Transaction::new(
            0,
            vec![TransactionInput::new(TransactionOutpoint::new(BlockHash::from_bytes([9; 64]), 7), bytes, 0, sig_ops)],
            vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![],
        );
        let mut script = native::MAGIC.to_vec();
        script.resize(native::MAX_WITNESS_BYTES, 0);
        let first = make(1, vec![0]);
        let second = make(2, script);
        let raw = bincode::serialize(&BlockBody(vec![first.clone(), second.clone()].into())).unwrap();
        assert_eq!(input_usage_from_archive_v2(&raw, 0, first.id()).unwrap(), None);
        let dual = Scheme::MlDsa87.cost().add_checked(Scheme::SlhShake256s.cost()).unwrap();
        assert_eq!(input_usage_from_archive_v2(&raw, 1, second.id()).unwrap(), Some(dual));
        assert!(input_usage_from_archive_v2(&raw, 1, BlockHash::from_bytes([17; 64])).is_err());
        assert!(input_usage_from_archive_v2(&raw[..raw.len()-1], 1, second.id()).is_err());
    }

    #[test]
    fn archive_selects_literal_transaction_and_validates_block_tail() {
        let tx = |n: u8| {
            let tx = Transaction::new(
                u16::from(n),
                vec![TransactionInput::new(TransactionOutpoint::new(BlockHash::from_bytes([n; 64]), 7), vec![n; 131], 17, 1)],
                vec![TransactionOutput::new(23, ScriptPublicKey::new(3, [n; 200].as_slice().into()))],
                27,
                SUBNETWORK_ID_NATIVE,
                0,
                vec![n; 55],
            );
            tx.set_mass(13);
            tx
        };
        let first = tx(1);
        let selected = tx(2);
        let last = tx(3);
        let body = BlockBody(vec![first, selected.clone(), last].into());
        let raw = bincode::serialize(&body).unwrap();
        let (wire, heap) = archived_transaction_wire_v2(&raw, 1).unwrap().unwrap();
        assert_eq!(wire, bincode::serialize(&selected).unwrap());
        assert_eq!(bincode::deserialize::<Transaction>(wire).unwrap(), selected);
        assert!(heap > 131 + 200 + 55);
        assert!(archived_transaction_wire_v2(&raw, 3).unwrap().is_none());
        assert!(archived_transaction_wire_v2(&raw[..raw.len() - 1], 0).is_err());
        let mut extra = raw.clone();
        extra.push(0);
        assert!(archived_transaction_wire_v2(&extra, 0).is_err());

        let mut bad = raw;
        bad[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(archived_transaction_wire_v2(&bad, 0).is_err());
    }
}
