use std::sync::Arc;

use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::pruning::PruningImportSessionStateV1;
use kaspa_database::prelude::CachePolicy;
use kaspa_database::prelude::DB;
use kaspa_database::prelude::{StoreError, StoreResult};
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
    // Local fence, distinct from the last value read from RocksDB. An
    // unacknowledged write may already be visible to a subsequent read.
    import_sync_unconfirmed: bool,
    anticone_sync_unconfirmed: bool,
    // A local hint to compare the partial virtual copy with the verified
    // source. Never an authorization to skip rows, never reused on reopen.
    pub(crate) copy_owner: parking_lot::Mutex<Option<kaspa_consensus_core::pruning::PruningImportSessionV1>>,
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
            import_sync_unconfirmed: false,
            anticone_sync_unconfirmed: false,
            copy_owner: Default::default(),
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

    /// Commit only the supplied markers, under the pruning metadata writer.
    /// A failed write acknowledgement cannot tell us whether the DB advanced.
    pub(crate) fn persist_import_markers(
        &mut self,
        db: &DB,
        session: Option<&PruningImportSessionStateV1>,
        stable: Option<bool>,
        position: Option<BlockHash>,
    ) -> StoreResult<()> {
        self.persist_import_markers_with(session, stable, position, |batch| {
            let mut options = rocksdb::WriteOptions::default();
            options.set_sync(true);
            db.write_opt(batch, &options)?;
            Ok(())
        })
    }

    fn persist_import_markers_with(
        &mut self,
        session: Option<&PruningImportSessionStateV1>,
        stable: Option<bool>,
        position: Option<BlockHash>,
        commit: impl FnOnce(WriteBatch) -> StoreResult<()>,
    ) -> StoreResult<()> {
        let result = (|| {
            let mut batch = WriteBatch::default();
            if let Some(state) = session {
                self.import_session_access.stage_write(BatchDbWriter::new(&mut batch), state)?;
            }
            if let Some(point) = position {
                self.utxoset_position_access.stage_write(BatchDbWriter::new(&mut batch), &point)?;
            }
            if let Some(flag) = stable {
                self.utxoset_stable_flag_access.stage_write(BatchDbWriter::new(&mut batch), &flag)?;
            }
            commit(batch)
        })();
        if let Err(error) = result {
            // Resolve the next epoch and position from the actual DB on
            // demand. Keep serving disabled until an explicit synchronized
            // flag write, even if a lost acknowledgement left true on disk.
            self.import_sync_unconfirmed = true;
            self.import_session_access.invalidate_cache();
            self.utxoset_position_access.invalidate_cache();
            self.utxoset_stable_flag_access.invalidate_cache();
            return Err(error);
        }
        if let Some(state) = session {
            *self.copy_owner.get_mut() = None;
            self.import_session_access.cache_committed(state.clone());
        }
        if let Some(point) = position {
            self.utxoset_position_access.cache_committed(point);
        }
        if let Some(flag) = stable {
            self.utxoset_stable_flag_access.cache_committed(flag);
            self.import_sync_unconfirmed = false;
        }
        Ok(())
    }

    fn stored_stability_or_legacy(&self) -> StoreResult<Option<bool>> {
        let flag = self.utxoset_stable_flag_access.read().optional()?;
        if flag.is_none() {
            let state = self.import_session()?;
            if state.epoch != 0 || state.active.is_some() || state.utxos_started || state.utxos_imported {
                return Err(StoreError::DataInconsistency("missing stability marker for a pruning import".into()));
            }
        }
        Ok(flag)
    }

    /// Called on a cold startup reader. Do not overwrite interrupted imports
    /// or publish staged defaults in the live caches before the batch commits.
    pub(crate) fn stage_legacy_defaults(&self, batch: &mut WriteBatch) -> StoreResult<()> {
        let flag = self.stored_stability_or_legacy()?;
        let anticone = self.body_missing_anticone_blocks.read_with(|_| ()).optional()?;
        if flag.is_none() {
            self.utxoset_stable_flag_access.stage_write(BatchDbWriter::new(batch), &true)?;
        }
        if anticone.is_none() {
            self.body_missing_anticone_blocks.stage_write(BatchDbWriter::new(batch), &Vec::new())?;
        }
        Ok(())
    }

    pub fn pruning_utxoset_stable_flag(&self) -> bool {
        self.try_pruning_utxoset_stable_flag().unwrap_or(false)
    }

    pub fn try_pruning_utxoset_stable_flag(&self) -> StoreResult<bool> {
        if self.import_sync_unconfirmed {
            return Ok(false);
        }
        Ok(self.stored_stability_or_legacy()?.unwrap_or(true))
    }

    /// Only historical active databases may infer stability from absence.
    /// Every new staging import writes an explicit stable flag and closes
    /// the same session in its final synchronous batch.
    pub(crate) fn completed_staging_import(&self) -> StoreResult<kaspa_consensus_core::pruning::PruningImportSessionV1> {
        let state = self.import_session()?;
        if self.import_sync_unconfirmed || state.epoch == 0 || state.active.is_some() || state.utxos_started || state.utxos_imported
            || self.utxoset_stable_flag_access.read().optional()? != Some(true)
            || !self.try_is_anticone_fully_synced()?
        {
            return Err(kaspa_database::prelude::StoreError::DataInconsistency("staging import has not completed".into()));
        }
        Ok(kaspa_consensus_core::pruning::PruningImportSessionV1 { point: self.utxoset_position()?, epoch: state.epoch })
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

    pub(crate) fn pending_anticone(&self) -> StoreResult<Vec<BlockHash>> {
        Ok(self.body_missing_anticone_blocks.read().optional()?.unwrap_or_default())
    }

    /// The caller pins the point, epoch, body statuses and the metadata writer.
    /// An uncertain acknowledgement must not make an empty marker servable.
    pub(crate) fn acknowledge_anticone(
        &mut self, expected: &[BlockHash], commit: impl FnOnce(WriteBatch) -> StoreResult<()>,
    ) -> StoreResult<bool> {
        let same = self.body_missing_anticone_blocks.read_with(|stored| stored.as_slice() == expected)
            .optional()?.unwrap_or(expected.is_empty());
        if !same { return Ok(false); }
        let mut batch = WriteBatch::default();
        self.body_missing_anticone_blocks.stage_write(BatchDbWriter::new(&mut batch), &Vec::new())?;
        if let Err(error) = commit(batch) {
            self.anticone_sync_unconfirmed = true;
            self.body_missing_anticone_blocks.invalidate_cache();
            return Err(error);
        }
        self.body_missing_anticone_blocks.cache_committed(Vec::new());
        self.anticone_sync_unconfirmed = false;
        Ok(true)
    }

    /// A missing marker keeps the historical empty default. Unreadable
    /// markers cannot establish completion of a GC2 replay import.
    pub(crate) fn try_is_anticone_fully_synced(&self) -> StoreResult<bool> {
        if self.anticone_sync_unconfirmed { return Ok(false); }
        Ok(self.body_missing_anticone_blocks.read_with(Vec::is_empty).optional()?.unwrap_or(true))
    }

    // check if there are any body missing blocks remaining in the anticone of the current pruning point
    pub fn is_anticone_fully_synced(&self) -> bool {
        self.try_is_anticone_fully_synced().unwrap_or(false)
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
    fn anticone_completion_rechecks_the_list_and_fences_a_lost_sync_ack() {
        for landed in [false, true] {
            let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
            let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
            let pending = vec![BlockHash::from_u64_word(17), BlockHash::from_u64_word(21)];
            let mut seed = WriteBatch::default();
            meta.set_body_missing_anticone(&mut seed, pending.clone()).unwrap();
            db.write(seed).unwrap();
            assert!(!meta.acknowledge_anticone(&pending[..1], |_| panic!("wrong list")).unwrap());
            assert!(meta.acknowledge_anticone(&pending, |batch| {
                if landed { db.write(batch)?; }
                Err(StoreError::LocalResourceUnavailable("sync response lost".into()))
            }).is_err());
            assert!(!meta.try_is_anticone_fully_synced().unwrap());
            let reloaded = meta.pending_anticone().unwrap();
            assert_eq!(reloaded, if landed { vec![] } else { pending });
            assert!(meta.acknowledge_anticone(&reloaded, |b| Ok(db.write(b)?)).unwrap());
            assert!(meta.try_is_anticone_fully_synced().unwrap());
            assert!(PruningMetaStores::new(db.clone(), CachePolicy::Empty).try_is_anticone_fully_synced().unwrap());
        }
    }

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
        assert!(reopened.pending_anticone().is_err());
        assert!(!reopened.is_anticone_fully_synced());
        let mut batch = WriteBatch::default();
        assert!(reopened.stage_legacy_defaults(&mut batch).is_err());
        assert!(batch.is_empty());
    }

    #[test]
    fn staging_publication_requires_explicit_durable_completion_of_the_same_import() {
        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let cold = || PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        let mut meta = cold();
        let session = PruningImportSessionV1 { point: BlockHash::from_u64_word(27), epoch: 4 };
        let mut state = PruningImportSessionStateV1 { epoch: session.epoch, ..Default::default() };
        let mut batch = WriteBatch::default();
        meta.set_utxoset_position(&mut batch, session.point).unwrap();
        meta.set_import_session(&mut batch, &state).unwrap();
        db.write(batch).unwrap();
        assert!(cold().try_pruning_utxoset_stable_flag().is_err());
        assert!(cold().completed_staging_import().is_err());
        let mut batch = WriteBatch::default();
        meta.set_pruning_utxoset_stable_flag(&mut batch, true).unwrap();
        assert!(cold().completed_staging_import().is_err());
        db.write(batch).unwrap();
        assert_eq!(cold().completed_staging_import().unwrap(), session);
        let mut batch = WriteBatch::default();
        state.epoch += 1;
        state.active = Some(PruningImportSessionV1 { epoch: state.epoch, ..session });
        meta.set_import_session(&mut batch, &state).unwrap();
        db.write(batch).unwrap();
        assert!(cold().completed_staging_import().is_err());
        let mut batch = WriteBatch::default();
        state.active = None;
        meta.set_import_session(&mut batch, &state).unwrap();
        meta.set_body_missing_anticone(&mut batch, vec![session.point]).unwrap();
        db.write(batch).unwrap();
        assert!(cold().completed_staging_import().is_err());
        let mut batch = WriteBatch::default();
        meta.set_body_missing_anticone(&mut batch, vec![]).unwrap();
        db.write(batch).unwrap();
        assert_ne!(cold().completed_staging_import().unwrap(), session);
    }

    #[test]
    fn import_marker_sync_failure_reads_actual_epoch_and_position_but_fences_stability() {
        for landed in [false, true] {
            let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
            let cold = || PruningMetaStores::new(db.clone(), CachePolicy::Empty);
            let mut meta = cold();
            let old = BlockHash::from_u64_word(27);
            let point = BlockHash::from_u64_word(28);
            let owner = PruningImportSessionV1 { point, epoch: 5 };
            let open = PruningImportSessionStateV1 {
                epoch: owner.epoch, active: Some(owner), utxos_started: true, utxos_imported: true,
            };
            let closed = PruningImportSessionStateV1 { epoch: owner.epoch, ..Default::default() };
            meta.persist_import_markers(&db, Some(&open), Some(false), Some(old)).unwrap();
            let flag = meta.utxoset_stable_flag_access.clone();
            let position = meta.utxoset_position_access.clone();
            let session = meta.import_session_access.clone();
            let error = meta.persist_import_markers_with(Some(&closed), Some(true), Some(point), |batch| {
                if landed {
                    let mut options = rocksdb::WriteOptions::default();
                    options.set_sync(true);
                    db.write_opt(batch, &options)?;
                }
                // Even successful DB visibility is not an acknowledgement.
                assert!(!flag.read()?);
                assert_eq!(position.read()?, old);
                assert_eq!(session.read()?.active, Some(owner));
                Err(StoreError::LocalResourceUnavailable("lost sync acknowledgement".into()))
            }).unwrap_err();
            assert!(matches!(error, StoreError::LocalResourceUnavailable(_)));
            assert!(!meta.try_pruning_utxoset_stable_flag().unwrap());
            assert!(meta.completed_staging_import().is_err());
            assert_eq!(cold().completed_staging_import().is_ok(), landed);
            assert_eq!(meta.utxoset_position().unwrap(), if landed { point } else { old });
            let observed = meta.import_session().unwrap();
            assert_eq!(observed.active, if landed { None } else { Some(owner) });
            meta.persist_import_markers(&db, Some(&observed), None, None).unwrap();
            assert!(!meta.pruning_utxoset_stable_flag());
            let next = PruningImportSessionV1 { point, epoch: observed.epoch + 1 };
            let next_open = PruningImportSessionStateV1 { epoch: next.epoch, active: Some(next), ..Default::default() };
            meta.persist_import_markers(&db, Some(&next_open), Some(false), Some(point)).unwrap();
            assert_eq!(cold().import_session().unwrap().active, Some(next));
            assert!(!cold().pruning_utxoset_stable_flag());
            let next_closed = PruningImportSessionStateV1 { epoch: next.epoch, ..Default::default() };
            meta.persist_import_markers(&db, Some(&next_closed), Some(true), None).unwrap();
            assert_eq!(meta.completed_staging_import().unwrap(), next);
            assert_eq!(cold().completed_staging_import().unwrap(), next);
        }
    }

    #[test]
    fn unacknowledged_import_start_does_not_reuse_a_persisted_epoch() {
        for landed in [false, true] {
            let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
            let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
            let point = BlockHash::from_u64_word(28);
            let owner = PruningImportSessionV1 { point, epoch: 1 };
            let open = PruningImportSessionStateV1 { epoch: 1, active: Some(owner), ..Default::default() };
            meta.persist_import_markers(&db, None, Some(true), Some(point)).unwrap();
            assert_eq!(meta.import_session().unwrap().epoch, 0);
            assert!(meta.persist_import_markers_with(Some(&open), Some(false), None, |batch| {
                if landed {
                    db.write(batch)?;
                }
                Err(StoreError::LocalResourceUnavailable("uncertain start".into()))
            }).is_err());
            assert!(!meta.pruning_utxoset_stable_flag());
            let epoch = meta.import_session().unwrap().epoch + 1;
            assert_eq!(epoch, if landed { 2 } else { 1 });
            let next = PruningImportSessionV1 { point, epoch };
            let retry = PruningImportSessionStateV1 { epoch, active: Some(next), ..Default::default() };
            meta.persist_import_markers(&db, Some(&retry), Some(false), None).unwrap();
            assert_eq!(PruningMetaStores::new(db.clone(), CachePolicy::Empty).import_session().unwrap().active, Some(next));
        }
    }

    #[test]
    fn legacy_defaults_only_fill_absent_markers_before_import_without_overwriting_existing_rows() {
        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let cold = || PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        let mut batch = WriteBatch::default();
        let meta = cold();
        meta.stage_legacy_defaults(&mut batch).unwrap();
        assert!(meta.utxoset_stable_flag_access.read().optional().unwrap().is_none());
        assert!(meta.body_missing_anticone_blocks.read().optional().unwrap().is_none());
        db.write(batch).unwrap();
        assert!(cold().utxoset_stable_flag_access.read().unwrap());
        assert!(cold().body_missing_anticone_blocks.read().unwrap().is_empty());
        let point = BlockHash::from_u64_word(44);
        let mut batch = WriteBatch::default();
        cold().set_body_missing_anticone(&mut batch, vec![point]).unwrap();
        db.write(batch).unwrap();
        let active = PruningImportSessionV1 { point, epoch: 2 };
        let state = PruningImportSessionStateV1 { epoch: 2, active: Some(active), ..Default::default() };
        cold().persist_import_markers(&db, Some(&state), Some(false), Some(point)).unwrap();
        let mut batch = WriteBatch::default();
        cold().stage_legacy_defaults(&mut batch).unwrap();
        assert!(batch.is_empty());
        assert!(!cold().pruning_utxoset_stable_flag());
        assert_eq!(cold().get_body_missing_anticone(), vec![point]);
        assert_eq!(cold().import_session().unwrap().active, Some(active));
    }

    #[test]
    fn missing_stability_after_import_cannot_be_upgraded_to_true() {
        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let cold = || PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        let owner = PruningImportSessionV1 { point: BlockHash::from_u64_word(17), epoch: 1 };
        for state in [
            PruningImportSessionStateV1 { epoch: 1, ..Default::default() },
            PruningImportSessionStateV1 { active: Some(owner), ..Default::default() },
            PruningImportSessionStateV1 { utxos_started: true, ..Default::default() },
            PruningImportSessionStateV1 { utxos_imported: true, ..Default::default() },
        ] {
            cold().persist_import_markers(&db, Some(&state), None, None).unwrap();
            let mut batch = WriteBatch::default();
            assert!(matches!(cold().stage_legacy_defaults(&mut batch), Err(StoreError::DataInconsistency(_))));
            assert!(batch.is_empty());
            assert!(cold().try_pruning_utxoset_stable_flag().is_err());
            assert!(!cold().pruning_utxoset_stable_flag());
        }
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
