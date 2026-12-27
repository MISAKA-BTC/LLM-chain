use std::sync::Arc;

use itertools::Itertools;
use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::pruning::PruningPointProof;
use kaspa_database::prelude::DB;
use kaspa_database::prelude::StoreResult;
use kaspa_database::prelude::{BatchDbWriter, CachedDbItem, DirectDbWriter};
use kaspa_database::registry::DatabaseStorePrefixes;
use kaspa_hashes::ZERO_HASH64;
use rocksdb::WriteBatch;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize)]
struct PruningPointInfo {
    pruning_point: BlockHash,
    _candidate: BlockHash, // Obsolete field. Kept only for avoiding the DB upgrade logic. TODO: remove all together
    index: u64,
}

impl PruningPointInfo {
    pub fn new(pruning_point: BlockHash, index: u64) -> Self {
        Self { pruning_point, _candidate: ZERO_HASH64, index }
    }

    pub fn decompose(self) -> (BlockHash, u64) {
        (self.pruning_point, self.index)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PruningProofDescriptor {
    /// The pruning point associated with this proof descriptor
    pub(crate) pruning_point: BlockHash,
    /// Indicates whether this descriptor was received from an external source (IBD) or was built locally
    pub(crate) external: bool,
    /// The per-level tips
    pub(crate) tips: Vec<BlockHash>,
    /// The per-level roots
    pub(crate) roots: Vec<BlockHash>,
    /// The per-level header counts (used to sanity check loading logic)
    pub(crate) counts: Vec<u64>,
}

impl PruningProofDescriptor {
    pub fn new(pruning_point: BlockHash, tips: Vec<BlockHash>, roots: Vec<BlockHash>, counts: Vec<u64>) -> Self {
        Self { pruning_point, external: false, tips, roots, counts }
    }

    pub(crate) fn from_proof(proof: &PruningPointProof, pruning_point: BlockHash, external: bool) -> Self {
        let (tips, roots, counts) = proof
            .iter()
            .map(|level| (level.last().expect("validated").hash, level.first().expect("validated").hash, level.len() as u64))
            .multiunzip();
        let desc = Self { pruning_point, external, tips, roots, counts };
        assert_eq!(desc.tips[0], pruning_point);
        desc
    }
}

/// Reader API for `PruningStore`.
pub trait PruningStoreReader {
    fn pruning_point(&self) -> StoreResult<BlockHash>;
    fn pruning_point_index(&self) -> StoreResult<u64>;

    /// Returns the pruning point and its index
    fn pruning_point_and_index(&self) -> StoreResult<(BlockHash, u64)>;

    /// Represent the point after which data is fully held (i.e., history is consecutive from this point and up to virtual).
    /// This is usually a pruning point that is at or below the retention period requirement (and for archival
    /// nodes it will remain the initial syncing point or the last pruning point before turning to an archive).
    /// At every pruning point movement, this is adjusted to the next pruning point sample that satisfies the required
    /// retention period.
    fn retention_period_root(&self) -> StoreResult<BlockHash>;

    // During pruning, this is a reference to the retention root before the pruning point move.
    // After pruning, this is updated to point to the retention period root.
    // This checkpoint is used to determine if pruning has successfully completed.
    fn retention_checkpoint(&self) -> StoreResult<BlockHash>;

    /// Returns a compact descriptor of the pruning proof.
    ///
    /// The descriptor contains succinct, per-level metadata sufficient to guide
    /// reconstruction of the full proof from other consensus stores.
    ///
    /// The returned descriptor may lag behind the current pruning point.
    fn pruning_proof_descriptor(&self) -> StoreResult<Arc<PruningProofDescriptor>>;
}

pub trait PruningStore: PruningStoreReader {
    fn set(&mut self, pruning_point: BlockHash, index: u64) -> StoreResult<()>;
}

/// A DB + cache implementation of `PruningStore` trait, with concurrent readers support.
#[derive(Clone)]
pub struct DbPruningStore {
    db: Arc<DB>,
    access: CachedDbItem<PruningPointInfo>,
    retention_checkpoint_access: CachedDbItem<BlockHash>,
    retention_period_root_access: CachedDbItem<BlockHash>,
    pruning_proof_descriptor_access: CachedDbItem<Arc<PruningProofDescriptor>>,
}

impl DbPruningStore {
    pub fn new(db: Arc<DB>) -> Self {
        Self {
            db: Arc::clone(&db),
            access: CachedDbItem::new(db.clone(), DatabaseStorePrefixes::PruningPoint.into()),
            retention_checkpoint_access: CachedDbItem::new(db.clone(), DatabaseStorePrefixes::RetentionCheckpoint.into()),
            retention_period_root_access: CachedDbItem::new(db.clone(), DatabaseStorePrefixes::RetentionPeriodRoot.into()),
            pruning_proof_descriptor_access: CachedDbItem::new(db, DatabaseStorePrefixes::PruningProofDescriptor.into()),
        }
    }

    pub fn clone_with_new_cache(&self) -> Self {
        Self::new(Arc::clone(&self.db))
    }

    /// Sole point writer. The supplied batch already holds append-only
    /// samples staged through a separate cache. Invalidate both singleton
    /// caches on an uncertain result so the next turn reads one disk image.
    pub(crate) fn commit_move(
        &mut self, batch: &mut WriteBatch, point: BlockHash, index: u64, retention: Option<BlockHash>,
        commit: impl FnOnce(WriteBatch) -> StoreResult<()>,
    ) -> StoreResult<()> {
        let row = PruningPointInfo::new(point, index);
        self.access.stage_write(BatchDbWriter::new(batch), &row)?;
        if let Some(root) = retention {
            self.retention_period_root_access.stage_write(BatchDbWriter::new(batch), &root)?;
        }
        if let Err(error) = commit(std::mem::take(batch)) {
            self.access.invalidate_cache();
            self.retention_period_root_access.invalidate_cache();
            return Err(error);
        }
        self.access.cache_committed(row);
        if let Some(root) = retention { self.retention_period_root_access.cache_committed(root); }
        Ok(())
    }

    pub fn set_batch(&mut self, batch: &mut WriteBatch, pruning_point: BlockHash, index: u64) -> StoreResult<()> {
        self.access.write(BatchDbWriter::new(batch), &PruningPointInfo::new(pruning_point, index))
    }

    pub fn set_retention_checkpoint(&mut self, batch: &mut WriteBatch, retention_checkpoint: BlockHash) -> StoreResult<()> {
        self.retention_checkpoint_access.write(BatchDbWriter::new(batch), &retention_checkpoint)
    }

    pub fn set_retention_period_root(&mut self, batch: &mut WriteBatch, retention_period_root: BlockHash) -> StoreResult<()> {
        self.retention_period_root_access.write(BatchDbWriter::new(batch), &retention_period_root)
    }

    pub fn set_pruning_proof_descriptor_batch(
        &mut self,
        batch: &mut WriteBatch,
        descriptor: PruningProofDescriptor,
    ) -> StoreResult<()> {
        self.pruning_proof_descriptor_access.write(BatchDbWriter::new(batch), &Arc::new(descriptor))
    }

    pub fn set_pruning_proof_descriptor(&mut self, descriptor: PruningProofDescriptor) -> StoreResult<()> {
        self.pruning_proof_descriptor_access.write(DirectDbWriter::new(&self.db), &Arc::new(descriptor))
    }
}

impl PruningStoreReader for DbPruningStore {
    fn pruning_point(&self) -> StoreResult<BlockHash> {
        Ok(self.access.read()?.pruning_point)
    }

    fn pruning_point_index(&self) -> StoreResult<u64> {
        Ok(self.access.read()?.index)
    }

    fn pruning_point_and_index(&self) -> StoreResult<(BlockHash, u64)> {
        Ok(self.access.read()?.decompose())
    }

    fn retention_checkpoint(&self) -> StoreResult<BlockHash> {
        self.retention_checkpoint_access.read()
    }

    fn retention_period_root(&self) -> StoreResult<BlockHash> {
        self.retention_period_root_access.read()
    }

    fn pruning_proof_descriptor(&self) -> StoreResult<Arc<PruningProofDescriptor>> {
        self.pruning_proof_descriptor_access.read()
    }
}

impl PruningStore for DbPruningStore {
    fn set(&mut self, pruning_point: BlockHash, index: u64) -> StoreResult<()> {
        self.access.write(DirectDbWriter::new(&self.db), &PruningPointInfo::new(pruning_point, index))
    }
}

#[cfg(test)]
#[test]
fn pruning_move_never_exposes_uncommitted_roots_and_recovers_lost_acknowledgement() {
    use kaspa_database::{create_temp_db, prelude::{ConnBuilder, StoreError}};
    let h = BlockHash::from_u64_word;
    for landed in [false, true] {
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut writer = DbPruningStore::new(db.clone());
        writer.commit_move(&mut WriteBatch::default(), h(3), 2, Some(h(1)), |batch| Ok(db.write(batch)?)).unwrap();
        let reader = writer.clone();
        let failed = writer.commit_move(&mut WriteBatch::default(), h(5), 3, Some(h(2)), |batch| {
            if landed { db.write(batch)?; }
            assert_eq!(reader.pruning_point_and_index()?, (h(3), 2));
            assert_eq!(reader.retention_period_root()?, h(1));
            Err(StoreError::LocalResourceUnavailable("lost write acknowledgement".into()))
        });
        assert!(failed.is_err());
        let expected = if landed { (h(5), 3, h(2)) } else { (h(3), 2, h(1)) };
        for state in [reader, writer.clone_with_new_cache()] {
            assert_eq!(state.pruning_point_and_index().unwrap(), (expected.0, expected.1));
            assert_eq!(state.retention_period_root().unwrap(), expected.2);
        }
    }
}
