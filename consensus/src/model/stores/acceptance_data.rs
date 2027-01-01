use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::BlockHasher;
use kaspa_consensus_core::acceptance_data::AcceptanceData;
use kaspa_consensus_core::acceptance_data::AcceptedTxEntry;
use kaspa_consensus_core::acceptance_data::MergesetBlockAcceptanceData;
use kaspa_database::prelude::CachePolicy;
use kaspa_database::prelude::DB;
use kaspa_database::prelude::StoreError;
use kaspa_database::prelude::{BatchDbWriter, CachedDbAccess, DirectDbWriter};
use kaspa_database::registry::DatabaseStorePrefixes;
use kaspa_utils::mem_size::MemSizeEstimator;
use rocksdb::WriteBatch;
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;

pub trait AcceptanceDataStoreReader {
    fn get(&self, hash: BlockHash) -> Result<Arc<AcceptanceData>, StoreError>;
}

pub trait AcceptanceDataStore: AcceptanceDataStoreReader {
    fn insert(&self, hash: BlockHash, acceptance_data: Arc<AcceptanceData>) -> Result<(), StoreError>;
    fn delete(&self, hash: BlockHash) -> Result<(), StoreError>;
}

/// Simple wrapper for implementing `MemSizeEstimator`
#[derive(Clone, Serialize, Deserialize)]
struct AcceptanceDataEntry(Arc<AcceptanceData>);

impl MemSizeEstimator for AcceptanceDataEntry {
    fn estimate_mem_bytes(&self) -> usize {
        self.0.iter().map(|l| l.accepted_transactions.len()).sum::<usize>() * size_of::<AcceptedTxEntry>()
            + self.0.len() * size_of::<MergesetBlockAcceptanceData>()
            + size_of::<AcceptanceData>()
            + size_of::<Self>()
    }
}

/// A DB + cache implementation of `DbAcceptanceDataStore` trait, with concurrency support.
#[derive(Clone)]
pub struct DbAcceptanceDataStore {
    db: Arc<DB>,
    access: CachedDbAccess<BlockHash, AcceptanceDataEntry, BlockHasher>,
}

impl DbAcceptanceDataStore {
    pub fn new(db: Arc<DB>, cache_policy: CachePolicy) -> Self {
        Self { db: Arc::clone(&db), access: CachedDbAccess::new(db, cache_policy, DatabaseStorePrefixes::AcceptanceData.into()) }
    }

    pub fn clone_with_new_cache(&self, cache_policy: CachePolicy) -> Self {
        Self::new(Arc::clone(&self.db), cache_policy)
    }

    /// Resolve one entry from the persisted bincode representation without
    /// allocating any of its mergeset or transaction vectors.
    pub(crate) fn accepted_origin_at_bounded_v2(
        &self,
        accepting: BlockHash,
        ordinal: u32,
        maximum_bytes: u64,
    ) -> Result<Option<(BlockHash, AcceptedTxEntry, u64)>, StoreError> {
        let prefix = [u8::from(DatabaseStorePrefixes::AcceptanceData)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, accepting);
        let bytes = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        if bytes.len() as u64 > maximum_bytes {
            return Err(StoreError::LocalResourceUnavailable("accepted origin exceeds replay byte limit".into()));
        }
        Ok(accepted_origin_from_bytes_v2(&bytes, ordinal)?.map(|(block, entry)| (block, entry, bytes.len() as u64)))
    }

    /// Lend the canonical persisted record without allocating its vectors or
    /// seeding the ordinary acceptance cache during a paid archive replay.
    pub(crate) fn with_accepted_archive_v2<T>(
        &self,
        accepting: BlockHash,
        maximum_bytes: u64,
        visit: impl FnOnce(AcceptanceArchiveViewV2<'_>) -> T,
    ) -> Result<T, StoreError> {
        self.try_with_accepted_archive_v2(accepting, maximum_bytes, visit)?
            .ok_or_else(|| StoreError::LocalResourceUnavailable("acceptance archive exceeds replay byte limit".into()))
    }

    /// A paid extent violation is distinct from an unavailable local record.
    pub(crate) fn try_with_accepted_archive_v2<T>(
        &self,
        accepting: BlockHash,
        maximum_bytes: u64,
        visit: impl FnOnce(AcceptanceArchiveViewV2<'_>) -> T,
    ) -> Result<Option<T>, StoreError> {
        let prefix = [u8::from(DatabaseStorePrefixes::AcceptanceData)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, accepting);
        let bytes = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        if bytes.len() as u64 > maximum_bytes {
            return Ok(None);
        }
        Ok(Some(visit(AcceptanceArchiveViewV2::new(&bytes)?)))
    }

    /// Restore a GC2 link from the actual archived acceptance. Counts and all
    /// fixed hash frames are checked BEFORE generic decode; no decoded cache
    /// outlives the temporary allocation owner returned to this closure.
    pub(crate) fn with_gc2_acceptance_v1<T>(
        &self,
        block: BlockHash,
        limits: kaspa_consensus_core::palw_gc2::profile::HistoryLimits,
        visit: impl FnOnce(&AcceptanceData) -> T,
    ) -> Result<T, StoreError> {
        self.with_gc2_acceptance_row_v1(block, limits, u64::MAX, |row| row.map(visit))?
    }

    // Only a negative read of this exact physical key can enter the
    // alternate reader. Never catch an error from the consumer or decoder.
    pub(crate) fn with_gc2_acceptance_row_v1<T>(
        &self,
        block: BlockHash,
        limits: kaspa_consensus_core::palw_gc2::profile::HistoryLimits,
        max_bytes: u64,
        visit: impl FnOnce(Result<&AcceptanceData, StoreError>) -> T,
    ) -> Result<T, StoreError> {
        let key = kaspa_database::prelude::DbKey::new(&[u8::from(DatabaseStorePrefixes::AcceptanceData)], block);
        let Some(raw) = self.db.get_pinned(&key)? else { return Ok(visit(Err(StoreError::KeyNotFound(key)))) };
        if raw.len() as u64 > max_bytes {
            return Err(StoreError::LocalResourceUnavailable("acceptance archive exceeds replay byte limit".into()));
        }
        let (groups, transactions) = check_gc2_acceptance_extent_v1(&raw, limits)?;
        let heap = groups
            .checked_mul(size_of::<MergesetBlockAcceptanceData>())
            .and_then(|n| n.checked_add(transactions.checked_mul(size_of::<AcceptedTxEntry>())?))
            .and_then(|n| n.checked_mul(2))
            .and_then(|n| n.checked_add(size_of::<AcceptanceData>()))
            .ok_or_else(|| StoreError::LocalResourceUnavailable("GC2 acceptance allocation overflow".into()))?;
        let lease = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(heap as u64)
            .map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
        let decoded: AcceptanceData = bincode::deserialize(&raw)?;
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        Ok(visit(Ok(&decoded)))
    }

    pub fn insert_batch(
        &self,
        batch: &mut WriteBatch,
        hash: BlockHash,
        acceptance_data: Arc<AcceptanceData>,
    ) -> Result<(), StoreError> {
        if self.access.has(hash)? {
            return Err(StoreError::KeyAlreadyExists(hash.to_string()));
        }
        self.access.write(BatchDbWriter::new(batch), hash, AcceptanceDataEntry(acceptance_data))?;
        Ok(())
    }

    pub fn delete_batch(&self, batch: &mut WriteBatch, hash: BlockHash) -> Result<(), StoreError> {
        self.access.delete(BatchDbWriter::new(batch), hash)
    }
}

impl AcceptanceDataStoreReader for DbAcceptanceDataStore {
    fn get(&self, hash: BlockHash) -> Result<Arc<AcceptanceData>, StoreError> {
        Ok(self.access.read(hash)?.0)
    }
}

impl AcceptanceDataStore for DbAcceptanceDataStore {
    fn insert(&self, hash: BlockHash, acceptance_data: Arc<AcceptanceData>) -> Result<(), StoreError> {
        if self.access.has(hash)? {
            return Err(StoreError::KeyAlreadyExists(hash.to_string()));
        }
        self.access.write(DirectDbWriter::new(&self.db), hash, AcceptanceDataEntry(acceptance_data))?;
        Ok(())
    }

    fn delete(&self, hash: BlockHash) -> Result<(), StoreError> {
        self.access.delete(DirectDbWriter::new(&self.db), hash)
    }
}

type ArchiveOriginV2 = (BlockHash, AcceptedTxEntry);

/// A canonical pinned bincode record. This view never owns a decoded Vec.
pub(crate) struct AcceptanceArchiveViewV2<'a>(&'a [u8]);

impl<'a> AcceptanceArchiveViewV2<'a> {
    fn new(raw: &'a [u8]) -> Result<Self, StoreError> {
        visit_acceptance_bytes_v2(raw, |_, _| false)?;
        Ok(Self(raw))
    }

    pub(crate) fn visit_origins_v2(&self, visit: impl FnMut(u64, ArchiveOriginV2) -> bool) -> Result<(), StoreError> {
        visit_acceptance_bytes_v2(self.0, visit)
    }

    pub(crate) fn byte_len_v2(&self) -> u64 {
        self.0.len() as u64
    }

    /// Bind the original to its unique physical position before using
    /// the surrounding accepted order. A visitor can stop on error.
    fn relative_v2(
        &self,
        at: u32,
        (carrier, index, id): (BlockHash, u32, BlockHash),
        mut stop: impl FnMut(bool, ArchiveOriginV2) -> bool,
    ) -> Result<(), StoreError> {
        let mut pinned = false;
        let mut conflict = false;
        visit_acceptance_bytes_v2(self.0, |ordinal, origin| {
            let here = ordinal == u64::from(at);
            let same = origin.0 == carrier && origin.1.index_within_block == index;
            if here || same || origin.1.transaction_id == id {
                pinned = here && same && origin.1.transaction_id == id;
                conflict = !pinned;
                return conflict;
            }
            stop(ordinal < u64::from(at), origin)
        })?;
        if conflict || !pinned {
            return Err(StoreError::DataInconsistency("archived transaction position differs".into()));
        }
        Ok(())
    }

    /// The archived input may refer to a transaction earlier in the same
    /// accepting prefix. The bound is exclusive and spans all mergeset blocks.
    /// Scan the tail too. A repeated creator or a creation after the
    /// spender is inconsistent with a single authenticated origin.
    pub(crate) fn input_creator_v2(
        &self,
        before: u32,
        spender: (BlockHash, u32, BlockHash),
        transaction: kaspa_consensus_core::TransactionId,
    ) -> Result<Option<ArchiveOriginV2>, StoreError> {
        let mut found = None;
        let mut conflict = spender.2 == transaction;
        self.relative_v2(before, spender, |earlier, origin| {
            if origin.1.transaction_id == transaction {
                conflict = !earlier || found.replace(origin).is_some();
            }
            conflict
        })?;
        if conflict {
            return Err(StoreError::DataInconsistency("archived input lacks a unique earlier creator".into()));
        }
        Ok(found)
    }

    pub(crate) fn visit_output_suffix_v2(
        &self,
        after: u32,
        producer: (BlockHash, u32, BlockHash),
        mut stop: impl FnMut(BlockHash, &mut dyn Iterator<Item = Result<AcceptedTxEntry, StoreError>>) -> bool,
    ) -> Result<(), StoreError> {
        // Pin the producer across all groups before opening any other
        // body. The second pass lends one ordered group at a time.
        let mut invalid_order = false;
        self.relative_v2(after, producer, |earlier, (block, row)| {
            invalid_order = !earlier && (row.index_within_block == 0 || (block == producer.0 && row.index_within_block <= producer.1));
            invalid_order
        })?;
        if invalid_order {
            return Err(StoreError::DataInconsistency("invalid original output suffix order".into()));
        }
        let mut skip = u64::from(after) + 1;
        visit_acceptance_groups_v2(self.0, |block, count, entries| {
            if skip >= count {
                skip -= count;
                return Ok(false);
            }
            for _ in 0..skip {
                entries.next().ok_or_else(|| StoreError::DataInconsistency("truncated acceptance prefix".into()))??;
            }
            skip = 0;
            Ok(stop(block, entries))
        })
    }
}

fn accepted_origin_from_bytes_v2(raw: &[u8], ordinal: u32) -> Result<Option<ArchiveOriginV2>, StoreError> {
    let mut found = None;
    visit_acceptance_bytes_v2(raw, |at, origin| {
        if at == u64::from(ordinal) {
            found = Some(origin);
        }
        false
    })?;
    Ok(found)
}

/// bincode v1 fixed-int sequence and byte-string framing. Both BlockHash
/// and TransactionId serialize as a length-prefixed Hash64. Only a validated
/// view uses early exit, so a bad tail cannot pass an ordinal lookup.
fn visit_acceptance_bytes_v2(raw: &[u8], mut stop: impl FnMut(u64, ArchiveOriginV2) -> bool) -> Result<(), StoreError> {
    let mut ordinal = 0u64;
    visit_acceptance_groups_v2(raw, |block, _, rows| {
        for row in rows {
            if stop(ordinal, (block, row?)) {
                return Ok(true);
            }
            ordinal = ordinal.checked_add(1).ok_or_else(|| StoreError::DataInconsistency("acceptance ordinal overflow".into()))?;
        }
        Ok(false)
    })
}

fn visit_acceptance_groups_v2(
    mut raw: &[u8],
    mut group: impl FnMut(BlockHash, u64, &mut dyn Iterator<Item = Result<AcceptedTxEntry, StoreError>>) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    fn invalid() -> StoreError {
        StoreError::DataInconsistency("malformed accepted origin record".into())
    }
    fn take<const N: usize>(raw: &mut &[u8]) -> Result<[u8; N], StoreError> {
        let (head, tail) = raw.split_first_chunk::<N>().ok_or_else(invalid)?;
        *raw = tail;
        Ok(*head)
    }
    fn hash(raw: &mut &[u8]) -> Result<BlockHash, StoreError> {
        if u64::from_le_bytes(take(raw)?) != 64 {
            return Err(invalid());
        }
        Ok(BlockHash::from_bytes(take(raw)?))
    }

    const ENTRY_BYTES: usize = 8 + 64 + 4;
    let count = u64::from_le_bytes(take(&mut raw)?);
    for _ in 0..count {
        let block = hash(&mut raw)?;
        let entries = u64::from_le_bytes(take(&mut raw)?);
        let extent = usize::try_from(entries).ok().and_then(|n| n.checked_mul(ENTRY_BYTES)).ok_or_else(invalid)?;
        let (body, tail) = raw.split_at_checked(extent).ok_or_else(invalid)?;
        raw = tail;
        let mut rows = body.chunks_exact(ENTRY_BYTES).map(|mut entry| {
            let transaction_id = hash(&mut entry)?;
            let index_within_block = u32::from_le_bytes(take(&mut entry)?);
            Ok(AcceptedTxEntry { transaction_id, index_within_block })
        });
        if group(block, entries, &mut rows)? {
            return Ok(());
        }
    }
    if !raw.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

fn check_gc2_acceptance_extent_v1(
    mut raw: &[u8],
    limits: kaspa_consensus_core::palw_gc2::profile::HistoryLimits,
) -> Result<(usize, usize), StoreError> {
    let invalid = || StoreError::DataInconsistency("GC2 acceptance has invalid framing or exceeds its profile".into());
    fn word(raw: &mut &[u8]) -> Option<u64> {
        let (head, tail) = raw.split_first_chunk::<8>()?;
        *raw = tail;
        Some(u64::from_le_bytes(*head))
    }
    let groups = word(&mut raw).ok_or_else(invalid)?;
    if groups == 0 || groups > u64::from(limits.max_merge_groups) {
        return Err(invalid());
    }
    let mut total = 0usize;
    for _ in 0..groups {
        if word(&mut raw) != Some(64) {
            return Err(invalid());
        }
        raw = raw.get(64..).ok_or_else(invalid)?;
        let count = usize::try_from(word(&mut raw).ok_or_else(invalid)?).map_err(|_| invalid())?;
        total = total.checked_add(count).filter(|n| *n <= limits.max_accepted_transactions as usize).ok_or_else(invalid)?;
        let extent = count.checked_mul(76).ok_or_else(invalid)?;
        let (entries, tail) = raw.split_at_checked(extent).ok_or_else(invalid)?;
        raw = tail;
        for entry in entries.chunks_exact(76) {
            if entry[..8] != 64u64.to_le_bytes() {
                return Err(invalid());
            }
        }
    }
    if !raw.is_empty() {
        return Err(invalid());
    }
    Ok((groups as usize, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gc2_reopen_is_only_available_for_a_missing_physical_acceptance_row() {
        use kaspa_consensus_core::palw_gc2::profile::HistoryLimits;
        use kaspa_database::prelude::{ConnBuilder, DbKey};
        let limits = HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 1, max_parent_reads: 2, max_parent_edges: 2 };
        let block = BlockHash::from_u64_word(3);
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_path_buf())
            .with_create_if_missing(true).build().unwrap();
        let store = DbAcceptanceDataStore::new(db.clone(), CachePolicy::Empty);
        let key = DbKey::new(&[DatabaseStorePrefixes::AcceptanceData as u8], block);
        let absent = store.with_gc2_acceptance_row_v1(block, limits, u64::MAX, |row| {
            matches!(row, Err(StoreError::KeyNotFound(k)) if k.as_ref() == key.as_ref())
        }).unwrap();
        assert!(absent);
        assert!(matches!(store.with_gc2_acceptance_v1(block, limits, |_| ()), Err(StoreError::KeyNotFound(_))));
        let data = vec![MergesetBlockAcceptanceData {
            block_hash: BlockHash::from_u64_word(2),
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: BlockHash::from_u64_word(1), index_within_block: 0 }],
        }];
        let raw = bincode::serialize(&data).unwrap();
        db.put(&key, &raw[..raw.len()-1]).unwrap();
        assert!(matches!(store.with_gc2_acceptance_row_v1(block, limits, u64::MAX, |_| panic!("damaged row reached visitor")),
            Err(StoreError::DataInconsistency(_))));
        db.put(&key, &raw).unwrap();
        assert!(matches!(store.with_gc2_acceptance_row_v1(block, limits, raw.len() as u64 - 1, |_| panic!("over budget")),
            Err(StoreError::LocalResourceUnavailable(_))));
        let mut visits = 0;
        let failure = store.with_gc2_acceptance_row_v1(block, limits, raw.len() as u64, |row| {
            assert_eq!(row.unwrap().len(), 1);
            visits += 1;
            Err::<(), _>(StoreError::KeyNotFound(DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], block)))
        }).unwrap();
        assert!(matches!(failure, Err(StoreError::KeyNotFound(_))));
        assert_eq!(visits, 1);
    }

    #[test]
    fn gc2_acceptance_checks_collection_lengths_before_generic_decode() {
        use kaspa_consensus_core::palw_gc2::profile::HistoryLimits;
        let limits = HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 1, max_parent_reads: 2, max_parent_edges: 2 };
        let block = BlockHash::from_bytes([1; 64]);
        let data = vec![MergesetBlockAcceptanceData {
            block_hash: block,
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: BlockHash::from_bytes([2; 64]), index_within_block: 0 }],
        }];
        let raw = bincode::serialize(&data).unwrap();
        assert_eq!(check_gc2_acceptance_extent_v1(&raw, limits).unwrap(), (1, 1));
        let mut huge = raw.clone();
        huge[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(check_gc2_acceptance_extent_v1(&huge, limits).is_err());
        let mut huge = raw.clone();
        huge[80..88].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(check_gc2_acceptance_extent_v1(&huge, limits).is_err());
        let mut trailing = raw.clone();
        trailing.push(0);
        assert!(check_gc2_acceptance_extent_v1(&trailing, limits).is_err());
        assert!(check_gc2_acceptance_extent_v1(&raw[..raw.len() - 1], limits).is_err());
    }

    #[test]
    fn assignment_output_suffix_starts_after_the_exact_original_across_groups() {
        let h = BlockHash::from_u64_word;
        let group = |n, ids: &[u64]| MergesetBlockAcceptanceData {
            block_hash: h(n),
            accepted_transactions: ids
                .iter()
                .enumerate()
                .map(|(i, id)| AcceptedTxEntry { transaction_id: h(*id), index_within_block: i as u32 + 1 })
                .collect(),
        };
        let raw = bincode::serialize(&vec![group(1, &[4, 5, 6]), group(2, &[]), group(3, &[7])]).unwrap();
        let archive = AcceptanceArchiveViewV2::new(&raw).unwrap();
        let at = (h(1), 2, h(5));
        let mut visits = Vec::new();
        archive
            .visit_output_suffix_v2(1, at, |block, rows| {
                visits.extend(rows.map(|row| (block, row.unwrap().transaction_id)));
                false
            })
            .unwrap();
        assert_eq!(visits, [(h(1), h(6)), (h(3), h(7))]);
        assert!(archive.visit_output_suffix_v2(2, at, |_, _| false).is_err());
        assert!(archive.input_creator_v2(1, at, h(5)).is_err());
        let reversed = bincode::serialize(&vec![group(1, &[4, 5]), group(1, &[6])]).unwrap();
        assert!(AcceptanceArchiveViewV2::new(&reversed).unwrap().visit_output_suffix_v2(1, at, |_, _| false).is_err());
        let repeated = bincode::serialize(&vec![group(1, &[4, 5, 6]), group(3, &[5])]).unwrap();
        assert!(AcceptanceArchiveViewV2::new(&repeated).unwrap().visit_output_suffix_v2(1, at, |_, _| false).is_err());
    }

    #[test]
    fn assignment_creator_must_be_unique_across_all_accepting_groups() {
        let h = BlockHash::from_u64_word;
        let group = |n, transaction_id| MergesetBlockAcceptanceData {
            block_hash: h(n),
            accepted_transactions: vec![AcceptedTxEntry { transaction_id, index_within_block: 1 }],
        };
        let raw = bincode::serialize(&vec![group(1, h(3)), group(2, h(4)), group(5, h(3))]).unwrap();
        let archive = AcceptanceArchiveViewV2::new(&raw).unwrap();
        let at = (h(2), 1, h(4));
        assert!(archive.input_creator_v2(1, at, h(3)).is_err());
        assert!(archive.input_creator_v2(1, at, h(9)).unwrap().is_none());
        for other in [(h(7), 1, h(4)), (h(2), 0, h(4)), (h(2), 1, h(7))] {
            assert!(archive.input_creator_v2(1, other, h(9)).is_err());
        }
        // The current transaction cannot be accepted twice either.
        assert!(archive.input_creator_v2(2, (h(5), 1, h(3)), h(4)).is_err());
        let raw = bincode::serialize(&vec![group(1, h(3)), group(5, h(3)), group(2, h(4))]).unwrap();
        assert!(AcceptanceArchiveViewV2::new(&raw).unwrap().input_creator_v2(2, at, h(3)).is_err());
    }

    #[test]
    fn bounded_acceptance_lookup_matches_persisted_bincode_ordinals() {
        let block = |n| BlockHash::from_bytes([n; 64]);
        let body = AcceptanceDataEntry(Arc::new(vec![
            MergesetBlockAcceptanceData { block_hash: block(1), accepted_transactions: Vec::new() },
            MergesetBlockAcceptanceData {
                block_hash: block(2),
                accepted_transactions: vec![
                    AcceptedTxEntry { transaction_id: block(3), index_within_block: 1 },
                    AcceptedTxEntry { transaction_id: block(4), index_within_block: 7 },
                ],
            },
            MergesetBlockAcceptanceData {
                block_hash: block(5),
                accepted_transactions: vec![AcceptedTxEntry { transaction_id: block(6), index_within_block: 3 }],
            },
        ]));
        let raw = bincode::serialize(&body).unwrap();
        for (ordinal, carrier, tx, index) in [(0, 2, 3, 1), (1, 2, 4, 7), (2, 5, 6, 3)] {
            let (actual_carrier, actual) = accepted_origin_from_bytes_v2(&raw, ordinal).unwrap().unwrap();
            assert_eq!((actual_carrier, actual.transaction_id, actual.index_within_block), (block(carrier), block(tx), index));
        }
        assert!(accepted_origin_from_bytes_v2(&raw, 3).unwrap().is_none());
        let archive = AcceptanceArchiveViewV2::new(&raw).unwrap();
        let second = (block(2), 7, block(4));
        let third = (block(5), 3, block(6));
        assert!(archive.input_creator_v2(1, second, block(4)).is_err());
        assert!(archive.input_creator_v2(1, second, block(8)).unwrap().is_none());
        let (creator, entry) = archive.input_creator_v2(2, third, block(4)).unwrap().unwrap();
        assert_eq!((creator, entry.index_within_block), (block(2), 7));
        assert!(archive.input_creator_v2(1, second, block(6)).is_err());
        assert!(archive.input_creator_v2(3, third, block(6)).is_err());
        assert!(AcceptanceArchiveViewV2::new(&raw[..raw.len() - 1]).is_err());
        assert!(accepted_origin_from_bytes_v2(&raw[..raw.len() - 1], 0).is_err());
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = |create| {
            kaspa_database::prelude::ConnBuilder::default()
                .with_files_limit(10)
                .with_db_path(dir.path().to_path_buf())
                .with_create_if_missing(create)
                .build()
                .unwrap()
        };
        let accepting = block(9);
        let store = DbAcceptanceDataStore::new(open(true), CachePolicy::Empty);
        store.insert(accepting, body.0).unwrap();
        drop(store);
        let store = DbAcceptanceDataStore::new(open(false), CachePolicy::Empty);
        assert!(store.accepted_origin_at_bounded_v2(accepting, 2, raw.len() as u64 - 1).is_err());
        let (carrier, accepted, stored_bytes) = store.accepted_origin_at_bounded_v2(accepting, 2, raw.len() as u64).unwrap().unwrap();
        assert_eq!(
            (carrier, accepted.transaction_id, accepted.index_within_block, stored_bytes),
            (block(5), block(6), 3, raw.len() as u64)
        );

        assert!(store.with_accepted_archive_v2(accepting, raw.len() as u64 - 1, |_| ()).is_err());
        let earlier = store
            .with_accepted_archive_v2(accepting, raw.len() as u64, |view| view.input_creator_v2(2, third, block(4)))
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!((earlier.0, earlier.1.index_within_block), (block(2), 7));

        let mut bad = raw;
        let first_entry_offset = 8 + 2 * (8 + 64 + 8);
        bad[first_entry_offset] = 63;
        assert!(accepted_origin_from_bytes_v2(&bad, 2).is_err());
    }
}
