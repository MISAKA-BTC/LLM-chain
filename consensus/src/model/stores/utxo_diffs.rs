use std::sync::Arc;

use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::{
    BlockHasher,
    tx::{ScriptPublicKey, TransactionOutpoint, UtxoEntry},
    utxo::utxo_diff::UtxoDiff,
};
use kaspa_database::prelude::CachePolicy;
use kaspa_database::prelude::DB;
use kaspa_database::prelude::StoreError;
use kaspa_database::prelude::{BatchDbWriter, CachedDbAccess, DirectDbWriter};
use kaspa_database::registry::DatabaseStorePrefixes;
use rocksdb::WriteBatch;

/// Store for holding the UTXO difference (delta) of a block relative to its selected parent.
/// Note that this data is lazy-computed only for blocks which are candidates to being chain
/// blocks. However, once the diff is computed, it is permanent. This store has a relation to
/// block status, such that if a block has status `StatusUTXOValid` then it is expected to have
/// utxo diff data as well as utxo multiset data and acceptance data.
pub trait UtxoDiffsStoreReader {
    fn get(&self, hash: BlockHash) -> Result<Arc<UtxoDiff>, StoreError>;
}

pub trait UtxoDiffsStore: UtxoDiffsStoreReader {
    fn insert(&self, hash: BlockHash, utxo_diff: Arc<UtxoDiff>) -> Result<(), StoreError>;
    fn delete(&self, hash: BlockHash) -> Result<(), StoreError>;
}

/// A DB + cache implementation of `UtxoDifferencesStore` trait, with concurrency support.
#[derive(Clone)]
pub struct DbUtxoDiffsStore {
    db: Arc<DB>,
    access: CachedDbAccess<BlockHash, Arc<UtxoDiff>, BlockHasher>,
}

impl DbUtxoDiffsStore {
    pub fn new(db: Arc<DB>, cache_policy: CachePolicy) -> Self {
        Self { db: Arc::clone(&db), access: CachedDbAccess::new(db, cache_policy, DatabaseStorePrefixes::UtxoDiffs.into()) }
    }

    pub fn clone_with_new_cache(&self, cache_policy: CachePolicy) -> Self {
        Self::new(Arc::clone(&self.db), cache_policy)
    }

    /// Validate and lend one persisted UTXO diff without loading either map
    /// into the ordinary cache. The bound is checked before scanning it.
    pub(crate) fn with_utxo_archive_v2<T>(
        &self,
        block: BlockHash,
        maximum_bytes: u64,
        visit: impl FnOnce(UtxoArchiveViewV2<'_>, u64) -> T,
    ) -> Result<T, StoreError> {
        let prefix = [u8::from(DatabaseStorePrefixes::UtxoDiffs)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, block);
        let raw = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        let bytes = raw.len() as u64;
        if bytes > maximum_bytes {
            return Err(StoreError::LocalResourceUnavailable("UTXO archive exceeds replay byte limit".into()));
        }
        Ok(visit(UtxoArchiveViewV2::new(&raw)?, bytes))
    }

    /// Pin the physical delta for an entire group of related inputs. Admit its working space before decoding any scripts.
    pub(crate) fn with_debit_archive_v3<T>(
        &self,
        block: BlockHash,
        maximum: Option<u64>,
        visit: impl FnOnce(UtxoArchiveViewV2<'_>) -> T,
    ) -> Result<T, StoreError> {
        use kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1;
        let prefix = [u8::from(DatabaseStorePrefixes::UtxoDiffs)];
        let key = kaspa_database::prelude::DbKey::new(&prefix, block);
        let raw = self.db.get_pinned(&key)?.ok_or_else(|| StoreError::KeyNotFound(key))?;
        if maximum.is_some_and(|limit| raw.len() as u64 > limit) {
            return Err(StoreError::LocalResourceUnavailable("UTXO archive exceeds replay byte limit".into()));
        }
        // One temporary script and the sum of the retained scripts never
        // exceed two copies of the encoded maps. Index slots are charged
        // separately by the caller. Pinned data never escapes this scope.
        let bytes = (raw.len() as u64).checked_mul(2).ok_or_else(malformed_utxo_archive)?;
        let _lease = reserve_native_pending_requests_v1(bytes).map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
        Ok(visit(UtxoArchiveViewV2::new(&raw)?))
    }

    pub fn insert_batch(&self, batch: &mut WriteBatch, hash: BlockHash, utxo_diff: Arc<UtxoDiff>) -> Result<(), StoreError> {
        if self.access.has(hash)? {
            return Err(StoreError::KeyAlreadyExists(hash.to_string()));
        }
        self.access.write(BatchDbWriter::new(batch), hash, utxo_diff)?;
        Ok(())
    }

    pub fn delete_batch(&self, batch: &mut WriteBatch, hash: BlockHash) -> Result<(), StoreError> {
        self.access.delete(BatchDbWriter::new(batch), hash)
    }
}

impl UtxoDiffsStoreReader for DbUtxoDiffsStore {
    fn get(&self, hash: BlockHash) -> Result<Arc<UtxoDiff>, StoreError> {
        self.access.read(hash)
    }
}

impl UtxoDiffsStore for DbUtxoDiffsStore {
    fn insert(&self, hash: BlockHash, utxo_diff: Arc<UtxoDiff>) -> Result<(), StoreError> {
        if self.access.has(hash)? {
            return Err(StoreError::KeyAlreadyExists(hash.to_string()));
        }
        self.access.write(DirectDbWriter::new(&self.db), hash, utxo_diff)?;
        Ok(())
    }

    fn delete(&self, hash: BlockHash) -> Result<(), StoreError> {
        self.access.delete(DirectDbWriter::new(&self.db), hash)
    }
}

pub(crate) struct UtxoArchiveViewV2<'a> {
    added: &'a [u8],
    removed: &'a [u8],
}

pub(crate) struct ArchiveUtxoEntryV2<'a> {
    amount: u64,
    version: u16,
    pub(crate) script: &'a [u8],
    daa: u64,
    coinbase: bool,
}

impl ArchiveUtxoEntryV2<'_> {
    /// Call only after admitting the owned script and input slots.
    pub(crate) fn to_entry_v2(&self) -> UtxoEntry {
        UtxoEntry::new(self.amount, ScriptPublicKey::new(self.version, self.script.into()), self.daa, self.coinbase)
    }
}

impl<'a> UtxoArchiveViewV2<'a> {
    pub(super) fn new(mut raw: &'a [u8]) -> Result<Self, StoreError> {
        let added = raw;
        visit_utxo_map_v2(&mut raw, |_, _| Ok(()))?;
        let removed = raw;
        visit_utxo_map_v2(&mut raw, |_, _| Ok(()))?;
        if !raw.is_empty() {
            return Err(malformed_utxo_archive());
        }
        Ok(Self { added, removed })
    }

    pub(crate) fn byte_len_v2(&self) -> u64 {
        // new() retains the complete validated row starting at the added map.
        self.added.len() as u64
    }

    /// Replay in the original mapping. The caller caps the entire serialized
    /// delta before parsing, so even the largest individual script is bounded.
    pub(super) fn replay_multiset(&self, sum: &mut kaspa_muhash::MuHash) -> Result<(), StoreError> {
        use kaspa_consensus_core::muhash::MuHashExtensions;
        let mut removed = self.removed;
        visit_utxo_map_v2(&mut removed, |point, row| {
            sum.remove_utxo(&point, &row.to_entry_v2());
            Ok(())
        })?;
        let mut added = self.added;
        visit_utxo_map_v2(&mut added, |point, row| {
            sum.add_utxo(&point, &row.to_entry_v2());
            Ok(())
        })
    }

    /// Stage the requested debits from the very same pinned rows
    /// used for replay. The caller drops all staged inputs on any error.
    /// At a change of mapping the caller supplies the fully remapped
    /// child accumulator from ordinary validation instead of the parent.
    pub(crate) fn replay_debits_v3(
        &self,
        mut sum: kaspa_muhash::MuHash,
        apply: bool,
        expected: BlockHash,
        mut visit: impl FnMut(bool, TransactionOutpoint, UtxoEntry) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        use kaspa_consensus_core::muhash::MuHashExtensions;
        for (removed, mut raw) in [(true, self.removed), (false, self.added)] {
            visit_utxo_map_v2(&mut raw, |point, row| {
                let entry = row.to_entry_v2();
                if apply {
                    if removed {
                        sum.remove_utxo(&point, &entry);
                    } else {
                        sum.add_utxo(&point, &entry);
                    }
                }
                visit(removed, point, entry)
            })?;
        }
        if sum.finalize() != expected {
            return Err(StoreError::DataInconsistency("debit archive differs from accepted UTXO commitment".into()));
        }
        Ok(())
    }

    /// Read only the pinned maps. Later creation, spending or replacement
    /// prevents opening a latest input at the requested protected prefix.
    pub(crate) fn touches_any_v2(&self, points: &[TransactionOutpoint]) -> Result<bool, StoreError> {
        let mut changed = false;
        for mut raw in [self.added, self.removed] {
            visit_utxo_map_v2(&mut raw, |at, _| {
                changed |= points.contains(&at);
                Ok(())
            })?;
        }
        Ok(changed)
    }

    /// Account for the physical outputs of one original transaction. A
    /// later accepted spend in this same block cancels its addition in
    /// the net diff. The caller must resolve every remaining false slot
    /// from that suffix before accepting any of these observations.
    pub(crate) fn original_outputs_v2(
        &self,
        tx: &kaspa_consensus_core::tx::Transaction,
        daa: u64,
        seen: &mut [bool],
    ) -> Result<(), StoreError> {
        let mismatch = || StoreError::DataInconsistency("archived UTXO differs from original output".into());
        if seen.len() != tx.outputs.len() || seen.iter().any(|v| *v) {
            return Err(mismatch());
        }
        let id = tx.id();
        let mut removed = self.removed;
        visit_utxo_map_v2(&mut removed, |at, _| {
            if at.transaction_id == id {
                return Err(mismatch());
            }
            Ok(())
        })?;
        let mut added = self.added;
        visit_utxo_map_v2(&mut added, |at, coin| {
            if at.transaction_id != id {
                return Ok(());
            }
            let index = at.index as usize;
            let output = tx.outputs.get(index).ok_or_else(mismatch)?;
            if seen[index]
                || coin.daa != daa
                || coin.coinbase != tx.is_coinbase()
                || coin.amount != output.value
                || coin.version != output.script_public_key.version()
                || coin.script != output.script_public_key.script()
            {
                return Err(mismatch());
            }
            seen[index] = true;
            Ok(())
        })
    }

    /// A consumed input cannot remain in the additions, including a
    /// same-prefix creation which must cancel out of both maps.
    pub(crate) fn spent_input_v2(&self, point: TransactionOutpoint) -> Result<Option<ArchiveUtxoEntryV2<'a>>, StoreError> {
        let mut added = self.added;
        visit_utxo_map_v2(&mut added, |at, _| {
            if at == point {
                return Err(StoreError::DataInconsistency("spent input remains in UTXO additions".into()));
            }
            Ok(())
        })?;
        let mut raw = self.removed;
        let mut found = None;
        visit_utxo_map_v2(&mut raw, |at, entry| {
            if at == point {
                if found.is_some() {
                    return Err(StoreError::DataInconsistency("duplicate removed outpoint in UTXO archive".into()));
                }
                found = Some(entry);
            }
            Ok(())
        })?;
        Ok(found)
    }
}

fn malformed_utxo_archive() -> StoreError {
    StoreError::DataInconsistency("malformed UTXO archive".into())
}

/// Read the existing fixed-int bincode map and borrow script bodies. A count
/// never allocates. Every iteration consumes one complete outpoint and entry.
fn visit_utxo_map_v2<'a>(
    raw: &mut &'a [u8],
    mut visit: impl FnMut(TransactionOutpoint, ArchiveUtxoEntryV2<'a>) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    fn take<const N: usize>(raw: &mut &[u8]) -> Result<[u8; N], StoreError> {
        let (head, tail) = raw.split_first_chunk::<N>().ok_or_else(malformed_utxo_archive)?;
        *raw = tail;
        Ok(*head)
    }

    let count = u64::from_le_bytes(take(raw)?);
    for _ in 0..count {
        if u64::from_le_bytes(take(raw)?) != 64 {
            return Err(malformed_utxo_archive());
        }
        let point = TransactionOutpoint::new(BlockHash::from_bytes(take(raw)?), u32::from_le_bytes(take(raw)?));
        let amount = u64::from_le_bytes(take(raw)?);
        let version = u16::from_le_bytes(take(raw)?);
        let len = usize::try_from(u64::from_le_bytes(take(raw)?)).map_err(|_| malformed_utxo_archive())?;
        let (script, tail) = raw.split_at_checked(len).ok_or_else(malformed_utxo_archive)?;
        *raw = tail;
        let daa = u64::from_le_bytes(take(raw)?);
        let coinbase = match take(raw)? {
            [0] => false,
            [1] => true,
            _ => return Err(malformed_utxo_archive()),
        };
        visit(point, ArchiveUtxoEntryV2 { amount, version, script, daa, coinbase })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_assignment_outputs_keep_their_indices_scripts_and_acceptance_clock() {
        use kaspa_consensus_core::{
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::{Transaction, TransactionOutput},
        };
        let script = ScriptPublicKey::new(3, [0x51; 9].as_slice().into());
        let out = TransactionOutput::new(23, script.clone());
        let tx = Transaction::new(0, vec![], vec![out.clone(), out], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![]);
        let at = |i| TransactionOutpoint::new(tx.id(), i);
        let coin = UtxoEntry::new(23, script, 27, false);
        let check = |add: Vec<(TransactionOutpoint, UtxoEntry)>, remove: Vec<(TransactionOutpoint, UtxoEntry)>| {
            let raw = bincode::serialize(&(add, remove)).unwrap();
            let mut seen = [false; 2];
            UtxoArchiveViewV2::new(&raw).unwrap().original_outputs_v2(&tx, 27, &mut seen).map(|_| seen)
        };
        let row = |index| (at(index), coin.clone());
        assert_eq!(check(vec![row(1), row(0)], vec![]).unwrap(), [true, true]);
        assert_eq!(check(vec![row(1)], vec![]).unwrap(), [false, true]);
        assert!(check(vec![row(1), row(1)], vec![]).is_err());
        assert!(check(vec![row(2)], vec![]).is_err());
        assert!(check(vec![row(0)], vec![row(1)]).is_err());
        for changed in [
            UtxoEntry { amount: 24, ..coin.clone() },
            UtxoEntry { block_daa_score: 26, ..coin.clone() },
            UtxoEntry { is_coinbase: true, ..coin.clone() },
            UtxoEntry { script_public_key: ScriptPublicKey::new(4, [0x51; 9].as_slice().into()), ..coin.clone() },
            UtxoEntry { script_public_key: ScriptPublicKey::new(3, [0x52; 9].as_slice().into()), ..coin.clone() },
        ] {
            assert!(check(vec![row(0), (at(1), changed)], vec![]).is_err());
        }
    }

    #[test]
    fn assignment_spent_input_cannot_survive_the_net_change_at_the_same_index() {
        let point = TransactionOutpoint::new(BlockHash::from_u64_word(7), 2);
        let mut diff = UtxoDiff::default();
        diff.add.insert(point, UtxoEntry::default());
        diff.remove.insert(point, UtxoEntry::default());
        let raw = bincode::serialize(&diff).unwrap();
        let archive = UtxoArchiveViewV2::new(&raw).unwrap();
        assert!(archive.spent_input_v2(point).is_err());
        assert!(archive.spent_input_v2(TransactionOutpoint::new(point.transaction_id, 1)).unwrap().is_none());
    }

    #[test]
    fn pinned_utxo_archive_reopens_and_reads_only_original_inputs() {
        let hash = |byte| BlockHash::from_bytes([byte; 64]);
        let added = TransactionOutpoint::new(hash(1), 0);
        let removed = TransactionOutpoint::new(hash(2), 1);
        let entry = UtxoEntry::new(400, ScriptPublicKey::new(3, [0x51; 200].as_slice().into()), 41, true);
        let mut diff = UtxoDiff::default();
        diff.add.insert(added, entry.clone());
        diff.remove.insert(removed, entry.clone());
        let raw = bincode::serialize(&diff).unwrap();
        let view = UtxoArchiveViewV2::new(&raw).unwrap();
        assert!(view.touches_any_v2(&[added]).unwrap());
        assert!(view.touches_any_v2(&[removed]).unwrap());
        assert!(!view.touches_any_v2(&[TransactionOutpoint::new(hash(1), 1)]).unwrap());
        assert!(view.spent_input_v2(added).is_err());
        assert!(view.spent_input_v2(TransactionOutpoint::new(hash(1), 1)).unwrap().is_none());
        assert_eq!(view.spent_input_v2(removed).unwrap().unwrap().to_entry_v2(), entry);
        assert!(UtxoArchiveViewV2::new(&raw[..raw.len() - 1]).is_err());
        let mut bad = raw.clone();
        *bad.last_mut().unwrap() = 2;
        assert!(UtxoArchiveViewV2::new(&bad).is_err());
        let duplicate = bincode::serialize(&(diff.add.clone(), vec![(removed, entry.clone()), (removed, entry.clone())])).unwrap();
        assert!(UtxoArchiveViewV2::new(&duplicate).unwrap().spent_input_v2(removed).is_err());

        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = |create| {
            kaspa_database::prelude::ConnBuilder::default()
                .with_files_limit(10)
                .with_db_path(dir.path().to_path_buf())
                .with_create_if_missing(create)
                .build()
                .unwrap()
        };
        let block = hash(9);
        let store = DbUtxoDiffsStore::new(open(true), CachePolicy::Empty);
        store.insert(block, Arc::new(diff)).unwrap();
        drop(store);
        let store = DbUtxoDiffsStore::new(open(false), CachePolicy::Empty);
        assert!(store.with_utxo_archive_v2(block, raw.len() as u64 - 1, |_, _| ()).is_err());
        let restored = store
            .with_utxo_archive_v2(block, raw.len() as u64, |view, bytes| {
                assert_eq!(bytes, raw.len() as u64);
                view.spent_input_v2(removed).unwrap().unwrap().to_entry_v2()
            })
            .unwrap();
        assert_eq!(restored, entry);
        use kaspa_consensus_core::muhash::MuHashExtensions;
        let parent = kaspa_muhash::MuHash::from_utxo(&removed, &entry);
        let child = kaspa_muhash::MuHash::from_utxo(&added, &entry);
        let expected = child.clone().finalize();
        assert!(view.replay_debits_v3(parent.clone(), true, parent.clone().finalize(), |_, _, _| Ok(())).is_err());
        view.replay_debits_v3(child, false, expected, |_, _, _| Ok(())).unwrap();
        let mut changes = vec![];
        assert!(store.with_debit_archive_v3(block, Some(raw.len() as u64 - 1), |_| ()).is_err());
        store
            .with_debit_archive_v3(block, Some(raw.len() as u64), |archive| {
                archive.replay_debits_v3(parent, true, expected, |remove, at, coin| {
                    changes.push((remove, at, coin));
                    Ok(())
                })
            })
            .unwrap()
            .unwrap();
        assert_eq!(changes, vec![(true, removed, entry.clone()), (false, added, entry)]);
    }
}
