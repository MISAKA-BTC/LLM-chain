//! Storage-only encoding for the GC2 replay range. The pruning floor pins
//! the adopted origin and every executed SecurityParent back to that origin.
//! Ordinary pruning, import anchors and mapping transitions retain full rows.
//! No delta can be used to create a credit or to replace a header check.
use super::super::utxo_diffs::UtxoArchiveViewV2;
use super::*;
use kaspa_consensus_core::utxo::utxo_diff::UtxoDiff;
use kaspa_database::prelude::DbKey;
use kaspa_muhash::{SERIALIZED_MUHASH_SIZE, VERSIONED_MUHASH_SIZE};
use sha3::{Digest, Sha3_512};
use std::io;

const TAG: &[u8; 8] = b"MSKUTX01";
const LIMIT: u8 = 7;
const MAX_DIFF: usize = 2048;
const SIZE: usize = 8 + 1 + 64 + 64;
pub(crate) const REPLAY_READ_LIMIT: u32 = (LIMIT as u32) * (MAX_DIFF as u32 + SIZE as u32) + VERSIONED_MUHASH_SIZE as u32 + 8;

fn invalid() -> StoreError {
    StoreError::DataInconsistency("invalid GC2 accumulator replay dependency".into())
}

fn key(hash: BlockHash) -> DbKey {
    DbKey::new(&[DatabaseStorePrefixes::UtxoMultisets as u8], hash)
}

fn full(raw: &[u8]) -> Result<MuHash, StoreError> {
    // bincode serialize_bytes writes a fixed little-endian length first.
    let (len, value) = raw.split_first_chunk::<8>().ok_or_else(invalid)?;
    if u64::from_le_bytes(*len) != value.len() as u64 || !matches!(value.len(), SERIALIZED_MUHASH_SIZE | VERSIONED_MUHASH_SIZE) {
        return Err(invalid());
    }
    MuHash::deserialize_versioned(value).map_err(|_| invalid())
}

struct Step {
    block: BlockHash,
    parent: BlockHash,
    depth: u8,
    checksum: [u8; 64],
}

impl Step {
    fn read(block: BlockHash, raw: &[u8]) -> Result<Self, StoreError> {
        if raw.len() != SIZE || !raw.starts_with(TAG) || !(1..=LIMIT).contains(&raw[8]) {
            return Err(invalid());
        }
        let parent = BlockHash::from_bytes(raw[9..73].try_into().unwrap());
        if parent == block || parent == BlockHash::default() || block == BlockHash::default() {
            return Err(invalid());
        }
        Ok(Self { block, parent, depth: raw[8], checksum: raw[73..].try_into().unwrap() })
    }

    fn compute(&self, diff: &[u8], sum: &MuHash) -> [u8; 64] {
        let mut h = Sha3_512::new();
        h.update(TAG);
        h.update([self.depth]);
        h.update(self.block.as_byte_slice());
        h.update(self.parent.as_byte_slice());
        h.update((diff.len() as u64).to_le_bytes());
        h.update(diff);
        h.update(sum.serialize_versioned());
        h.finalize().into()
    }
}

pub(super) fn expand(db: &DB, block: BlockHash, raw: &[u8]) -> Result<MuHash, StoreError> {
    if !raw.starts_with(TAG) {
        return full(raw);
    }
    let mut chain = Vec::with_capacity(LIMIT as usize);
    let mut step = Step::read(block, raw)?;
    let mut sum = loop {
        let parent = step.parent;
        let remaining = step.depth - 1;
        chain.push(step);
        let k = key(parent);
        let row = db.get_pinned(&k)?.ok_or(StoreError::KeyNotFound(k))?;
        if !row.starts_with(TAG) {
            // A later verified import can materialize an intermediate
            // anchor in full. No dependency beyond a full row is needed.
            break full(&row)?;
        }
        step = Step::read(parent, &row)?;
        if step.depth != remaining {
            return Err(invalid());
        }
    };
    for step in chain.into_iter().rev() {
        let k = DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], step.block);
        let diff = db.get_pinned(&k)?.ok_or(StoreError::KeyNotFound(k))?;
        if diff.len() > MAX_DIFF {
            return Err(invalid());
        }
        UtxoArchiveViewV2::new(&diff)?.replay_multiset(&mut sum)?;
        if step.compute(&diff, &sum) != step.checksum {
            return Err(invalid());
        }
    }
    Ok(sum)
}

impl DbUtxoMultisetsStore {
    pub(crate) fn prepare_executed_delta(
        &self,
        block: BlockHash,
        parent: Option<BlockHash>,
        diff: &UtxoDiff,
        sum: &MuHash,
    ) -> Result<Option<[u8; SIZE]>, StoreError> {
        let Some(parent) = parent else { return Ok(None) };
        if block == parent || parent == BlockHash::default() || block == BlockHash::default() {
            return Err(invalid());
        }
        if diff.add.len().saturating_add(diff.remove.len()) > 20 || bincode::serialized_size(diff)? > MAX_DIFF as u64 {
            return Ok(None);
        }
        let parent_key = key(parent);
        let row = self.db.get_pinned(&parent_key)?.ok_or(StoreError::KeyNotFound(parent_key))?;
        let depth = if row.starts_with(TAG) {
            Step::read(parent, &row)?.depth + 1
        } else {
            full(&row)?;
            1
        };
        if depth > LIMIT {
            return Ok(None);
        }
        let mut replay = self.get(parent)?;
        if replay.scheme() != sum.scheme() {
            return Ok(None);
        }
        // This is the exact immutable map that is serialized into the same
        // WriteBatch below the caller. Never reconstruct it from a new map
        // whose iteration order could differ.
        let bytes = bincode::serialize(diff)?;
        if bytes.len() > MAX_DIFF {
            return Ok(None);
        }
        UtxoArchiveViewV2::new(&bytes)?.replay_multiset(&mut replay)?;
        if replay.serialize_versioned() != sum.serialize_versioned() {
            // A transition that is not expressible by this physical delta
            // still has the original full, independently executed value.
            return Ok(None);
        }
        if self.access.has(block)? {
            return Err(StoreError::KeyAlreadyExists(block.to_string()));
        }
        let step = Step { block, parent, depth, checksum: [0; 64] };
        let mut out = [0; SIZE];
        out[..8].copy_from_slice(TAG);
        out[8] = depth;
        out[9..73].copy_from_slice(parent.as_byte_slice());
        out[73..].copy_from_slice(&step.compute(&bytes, sum));
        Ok(Some(out))
    }

    pub(crate) fn insert_executed_batch(
        &self,
        batch: &mut WriteBatch,
        block: BlockHash,
        delta: Option<[u8; SIZE]>,
        sum: MuHash,
    ) -> Result<(), StoreError> {
        if let Some(bytes) = delta {
            // Do not install the expanded value in cache before DB publication.
            batch.put(key(block), bytes);
            Ok(())
        } else {
            self.insert_batch(batch, block, sum)
        }
    }
}

/// The final inventory scan reads the complete staged DB. The page manifest
/// authenticates the exact values; the ordinary history reader still checks
/// SecurityParent and the header's UTXO commitment before use.
pub(crate) fn verify_recovery_row(
    db: &DB,
    k: &[u8],
    raw: &[u8],
    charge: impl FnOnce() -> io::Result<()>,
    bind: impl FnOnce(BlockHash, BlockHash, BlockHash) -> io::Result<()>,
) -> io::Result<()> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "GC2 accumulator inventory mismatch");
    if k.len() != 65 || k[0] != DatabaseStorePrefixes::UtxoMultisets as u8 {
        return Err(bad());
    }
    if !raw.starts_with(TAG) {
        return full(raw).map(|_| ()).map_err(|_| bad());
    }
    charge()?;
    let block = BlockHash::from_bytes(k[1..].try_into().unwrap());
    let step = Step::read(block, raw).map_err(|_| bad())?;
    let mut sum = expand(db, block, raw).map_err(crate::model::stores::gc2_bootstrap::recovery::availability::completed)?;
    bind(block, step.parent, sum.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::utxo_diffs::DbUtxoDiffsStore;
    use kaspa_consensus_core::{
        muhash::MuHashExtensions,
        tx::{ScriptPublicKey, TransactionOutpoint, UtxoEntry},
    };
    use kaspa_muhash::MuHashScheme::{LegacyV1, Shake256V2};

    fn id(i: u8) -> BlockHash {
        BlockHash::from_bytes([i; 64])
    }

    fn insert(db: &Arc<DB>, i: u8, diff: UtxoDiff, value: MuHash) {
        let store = DbUtxoMultisetsStore::new(db.clone(), CachePolicy::Empty);
        let mut batch = WriteBatch::default();
        let prepared = store.prepare_executed_delta(id(i), Some(id(i - 1)), &diff, &value).unwrap();
        store.insert_executed_batch(&mut batch, id(i), prepared, value).unwrap();
        DbUtxoDiffsStore::new(db.clone(), CachePolicy::Empty).insert_batch(&mut batch, id(i), Arc::new(diff)).unwrap();
        assert!(!store.access.has(id(i)).unwrap());
        db.write(batch).unwrap();
    }

    #[test]
    fn multiset_delta_reopens_across_full_anchors_and_both_mappings() {
        for scheme in [LegacyV1, Shake256V2] {
            let tmp = kaspa_database::utils::get_kaspa_tempdir();
            let open = |create| {
                kaspa_database::prelude::ConnBuilder::default()
                    .with_db_path(tmp.path().to_path_buf())
                    .with_create_if_missing(create)
                    .with_files_limit(12)
                    .build()
                    .unwrap()
            };
            let db = open(true);
            let mut sum = MuHash::new_with_scheme(scheme);
            DbUtxoMultisetsStore::new(db.clone(), CachePolicy::Empty).insert(id(1), sum.clone()).unwrap();
            let mut expected = Vec::new();
            let entry = UtxoEntry::new(41, ScriptPublicKey::new(0, [0x51; 69].as_slice().into()), 30, true);
            for i in 2..=18 {
                let point = TransactionOutpoint::new(id(i), 0);
                let mut diff = UtxoDiff::default();
                if i > 2 {
                    let previous = TransactionOutpoint::new(id(i - 1), 0);
                    diff.remove.insert(previous, entry.clone());
                    sum.remove_utxo(&previous, &entry);
                }
                diff.add.insert(point, entry.clone());
                sum.add_utxo(&point, &entry);
                insert(&db, i, diff, sum.clone());
                expected.push((i, sum.serialize_versioned()));
                let row = db.get(key(id(i))).unwrap().unwrap();
                assert_eq!(row.len() == SIZE, (i - 1) % 8 != 0);
                if row.len() == SIZE {
                    assert_eq!(row[8], (i - 1) % 8);
                }
            }
            drop(db);
            let db = open(false);
            let store = DbUtxoMultisetsStore::new(db.clone(), CachePolicy::Empty);
            for (i, bytes) in expected.into_iter().rev() {
                assert_eq!(store.get(id(i)).unwrap().serialize_versioned(), bytes);
            }
            let k = key(id(8));
            let row = db.get(&k).unwrap().unwrap();
            let root = store.get(id(8)).unwrap().finalize();
            verify_recovery_row(
                &db,
                k.as_ref(),
                &row,
                || Ok(()),
                |b, p, r| {
                    assert_eq!((b, p, r), (id(8), id(7), root));
                    Ok(())
                },
            )
            .unwrap();
            assert!(verify_recovery_row(&db, k.as_ref(), &row, || Err(io::Error::other("not enabled")), |_, _, _| panic!()).is_err());
            let mut batch = WriteBatch::default();
            let parent = store.get(id(5)).unwrap();
            store.set_batch(&mut batch, id(5), parent).unwrap();
            db.write(batch).unwrap();
            db.delete(key(id(1))).unwrap();
            assert!(store.get(id(4)).is_err());
            assert_eq!(store.get(id(8)).unwrap().finalize(), root);
        }
    }

    #[test]
    fn multiset_delta_rejects_missing_or_changed_rows_and_cross_branch_references() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_db_path(tmp.path().to_path_buf())
            .with_files_limit(12)
            .build()
            .unwrap();
        let store = DbUtxoMultisetsStore::new(db.clone(), CachePolicy::Empty);
        let sum = MuHash::new_with_scheme(LegacyV1);
        store.insert(id(1), sum.clone()).unwrap();
        for i in 2..=4 {
            insert(&db, i, UtxoDiff::default(), sum.clone());
        }
        let k = key(id(4));
        let good = db.get(&k).unwrap().unwrap();
        assert_eq!(good.len(), SIZE);
        for pos in [0, 8, 9, 73, SIZE - 1] {
            let mut changed = good.clone();
            changed[pos] ^= 1;
            db.put(&k, changed).unwrap();
            assert!(store.get(id(4)).is_err());
        }
        assert!(expand(&db, id(5), &good).is_err());
        db.put(&k, &good).unwrap();
        let diff = DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], id(2));
        db.put(&diff, [0; MAX_DIFF + 1]).unwrap();
        assert!(store.get(id(4)).is_err());
        db.delete(&diff).unwrap();
        assert!(store.get(id(4)).is_err());
    }

    #[test]
    fn multiset_delta_never_crosses_a_mapping_boundary_or_forces_non_replayable_changes() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_db_path(tmp.path().to_path_buf())
            .with_files_limit(12)
            .build()
            .unwrap();
        let store = DbUtxoMultisetsStore::new(db.clone(), CachePolicy::Empty);
        store.insert(id(1), MuHash::new_with_scheme(LegacyV1)).unwrap();
        let mut v2 = MuHash::new_with_scheme(Shake256V2);
        insert(&db, 2, UtxoDiff::default(), v2.clone());
        let entry = UtxoEntry::new(41, ScriptPublicKey::new(0, [0x51; 69].as_slice().into()), 30, true);
        v2.add_utxo(&TransactionOutpoint::new(id(2), 0), &entry);
        insert(&db, 3, UtxoDiff::default(), v2.clone());
        assert_eq!(store.get(id(3)).unwrap().serialize_versioned(), v2.serialize_versioned());
        for i in [2, 3] {
            assert_eq!(db.get(key(id(i))).unwrap().unwrap().len(), VERSIONED_MUHASH_SIZE + 8);
        }
    }
}
