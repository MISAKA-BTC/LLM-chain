use std::sync::Arc;

use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::pruning::PruningImportSessionStateV1;
use kaspa_database::prelude::CachePolicy;
use kaspa_database::prelude::DB;
use kaspa_database::prelude::StoreResult;
use kaspa_database::prelude::StoreResultExt;
use kaspa_database::prelude::{BatchDbWriter, CachedDbItem};
use kaspa_database::registry::DatabaseStorePrefixes;
use rocksdb::WriteBatch;

use super::utxo_set::DbUtxoSetStore;

/// Used in order to group stores related to the pruning point utxoset under a single lock
pub struct PruningMetaStores {
    pub utxo_set: DbUtxoSetStore,
    utxoset_position_access: CachedDbItem<BlockHash>,
    utxoset_stable_flag_access: CachedDbItem<bool>,
    import_session_access: CachedDbItem<PruningImportSessionStateV1>,
    body_missing_anticone_blocks: CachedDbItem<Vec<BlockHash>>,
}

impl PruningMetaStores {
    pub fn new(db: Arc<DB>, utxoset_cache_policy: CachePolicy) -> Self {
        Self {
            utxo_set: DbUtxoSetStore::new(db.clone(), utxoset_cache_policy, DatabaseStorePrefixes::PruningUtxoset.into()),
            utxoset_position_access: CachedDbItem::new(db.clone(), DatabaseStorePrefixes::PruningUtxosetPosition.into()),
            utxoset_stable_flag_access: CachedDbItem::new(db.clone(), DatabaseStorePrefixes::PruningUtxosetSyncFlag.into()),
            // The existing sync flag is a singleton at [60]. Its session sibling
            // uses [60, 1], preserving old DBs and scarce top-level prefixes.
            import_session_access: CachedDbItem::new(db.clone(), vec![DatabaseStorePrefixes::PruningUtxosetSyncFlag as u8, 1]),
            body_missing_anticone_blocks: CachedDbItem::new(db.clone(), DatabaseStorePrefixes::BodyMissingAnticone.into()),
        }
    }

    /// Represents the exact point of the current pruning point utxoset. Used in order to safely
    /// progress the pruning point utxoset in batches and to allow recovery if the process crashes
    /// during the pruning point utxoset movement
    pub fn utxoset_position(&self) -> StoreResult<BlockHash> {
        self.utxoset_position_access.read()
    }

    pub fn set_utxoset_position(&mut self, batch: &mut WriteBatch, pruning_utxoset_position: BlockHash) -> StoreResult<()> {
        self.utxoset_position_access.write(BatchDbWriter::new(batch), &pruning_utxoset_position)
    }

    // A batch writer can have populated caches before a failed DB write.
    // Resume from RocksDB after any uncertain outcome, under the same guard.
    pub(crate) fn invalidate_serving_cache(&mut self) {
        self.utxoset_position_access.invalidate_cache();
        self.utxo_set = self.utxo_set.clone_with_new_cache(CachePolicy::Empty);
    }

    /// Flip the sync flag in the same batch as your other writes
    pub fn set_pruning_utxoset_stable_flag(&mut self, batch: &mut WriteBatch, stable: bool) -> StoreResult<()> {
        self.utxoset_stable_flag_access.write(BatchDbWriter::new(batch), &stable)
    }

    pub fn import_session(&self) -> StoreResult<PruningImportSessionStateV1> {
        if let Some(state) = self.import_session_access.read().optional()? {
            return Ok(state);
        }
        // An absent import record is exactly epoch zero on a fresh or
        // historical DB. Cache that logical value too: otherwise every UTXO
        // page would issue two negative RocksDB reads. All changes require
        // the exclusive metadata guard and replace this same cached item.
        let state = PruningImportSessionStateV1::default();
        self.import_session_access.cache_committed(state.clone());
        Ok(state)
    }

    pub fn set_import_session(&mut self, batch: &mut WriteBatch, state: &PruningImportSessionStateV1) -> StoreResult<()> {
        self.import_session_access.write(BatchDbWriter::new(batch), state)
    }

    /// Read the flag; default to true if missing - this is important because a node upgrading should have this value true
    /// as all non staging consensuses had a stable utxoset previously
    pub fn pruning_utxoset_stable_flag(&self) -> bool {
        self.try_pruning_utxoset_stable_flag().unwrap()
    }

    pub fn try_pruning_utxoset_stable_flag(&self) -> StoreResult<bool> {
        Ok(self.utxoset_stable_flag_access.read().optional()?.unwrap_or(true))
    }

    /// Represents blocks in the anticone of the current pruning point which may lack a block body
    /// These blocks need to be kept track of as they require trusted validation,
    /// so that downloading of further blocks on top of them could resume
    pub fn set_body_missing_anticone(&mut self, batch: &mut WriteBatch, body_missing_anticone: Vec<BlockHash>) -> StoreResult<()> {
        self.body_missing_anticone_blocks.write(BatchDbWriter::new(batch), &body_missing_anticone)
    }

    /// Default to empty if missing - this is important because a node upgrading should have this value empty
    /// since all non staging consensuses had no missing body anticone previously
    pub fn get_body_missing_anticone(&self) -> Vec<BlockHash> {
        self.body_missing_anticone_blocks.read().optional().unwrap().unwrap_or(vec![])
    }

    /// A missing marker keeps the historical empty default. Unreadable
    /// markers cannot establish completion of a GC2 replay import.
    pub(crate) fn try_is_anticone_fully_synced(&self) -> StoreResult<bool> {
        Ok(self.body_missing_anticone_blocks.read_with(Vec::is_empty).optional()?.unwrap_or(true))
    }

    // check if there are any body missing blocks remaining in the anticone of the current pruning point
    pub fn is_anticone_fully_synced(&self) -> bool {
        self.get_body_missing_anticone().is_empty()
    }

    pub fn is_in_transitional_ibd_state(&self) -> bool {
        !self.is_anticone_fully_synced() || !self.pruning_utxoset_stable_flag()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::pruning::PruningImportSessionV1;
    use kaspa_database::{create_temp_db, prelude::ConnBuilder};

    #[test]
    fn checked_anticone_distinguishes_absent_incomplete_and_unreadable_markers() {
        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        assert!(meta.try_is_anticone_fully_synced().unwrap());
        for missing in [vec![BlockHash::from_u64_word(17)], vec![]] {
            let expected = missing.is_empty();
            let mut batch = WriteBatch::default();
            meta.set_body_missing_anticone(&mut batch, missing).unwrap();
            db.write(batch).unwrap();
            meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
            assert_eq!(meta.try_is_anticone_fully_synced().unwrap(), expected);
        }
        let key: Vec<u8> = DatabaseStorePrefixes::BodyMissingAnticone.into();
        db.put(key, [0xff]).unwrap();
        let reopened = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        assert!(reopened.try_is_anticone_fully_synced().is_err());
    }

    #[test]
    fn cached_empty_import_epoch_is_replaced_and_survives_store_reopen() {
        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        assert_eq!(meta.import_session().unwrap().epoch, 0);
        assert_eq!(meta.import_session().unwrap().epoch, 0);
        let point = BlockHash::from_u64_word(12);
        for epoch in [1, 2] {
            for active in [Some(PruningImportSessionV1 { point, epoch }), None] {
                let mut batch = WriteBatch::default();
                meta.set_import_session(&mut batch, &PruningImportSessionStateV1 { epoch, active, ..Default::default() }).unwrap();
                meta.set_pruning_utxoset_stable_flag(&mut batch, active.is_none()).unwrap();
                db.write(batch).unwrap();
                let live = meta.import_session().unwrap();
                assert_eq!((live.epoch, live.active), (epoch, active));
                meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
                let reopened = meta.import_session().unwrap();
                assert_eq!((reopened.epoch, reopened.active), (epoch, active));
                assert_eq!(meta.try_pruning_utxoset_stable_flag().unwrap(), active.is_none());
            }
        }
    }
}
