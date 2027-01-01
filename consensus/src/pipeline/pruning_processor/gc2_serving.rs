//! The pruning proof follows the DAG. The served UTXO diffs follow the
//! *executed* chain. Check every indexed hop before advancing either the
//! serving table or its durable resume position. Never replay a raw DAG
//! parent diff in place of an accepted GC2 SecurityParent transition.
use super::{
    BlockHash, HeaderStoreReader, MuHash, MuHashExtensions, Ordering, PruningProcessor, PruningStoreReader, SelectedChainStoreReader,
    StoreResultExt, UtxoDiffsStoreReader, WriteBatch,
};
use crate::model::stores::{
    gc2_bootstrap::freshness,
    pruning_meta::PruningMetaStores,
    selected_chain::DbSelectedChainStore,
    utxo_set::{DbUtxoSetStore, UtxoSetStoreReader},
};
use kaspa_consensus_core::{header::Header, utxo::utxo_diff::UtxoDiff};
use kaspa_database::prelude::CachePolicy;
use kaspa_muhash::MuHashScheme;
use std::{io, sync::Arc};

fn pending(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}
fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn stable(meta: &PruningMetaStores) -> io::Result<(u64, BlockHash)> {
    let session = meta.import_session().map_err(pending)?;
    if session.active.is_some()
        || session.utxos_started
        || session.utxos_imported
        || !meta.try_pruning_utxoset_stable_flag().map_err(pending)?
        || !meta.try_is_anticone_fully_synced().map_err(pending)?
    {
        return Err(pending("GC2 serving table belongs to an unfinished import"));
    }
    Ok((session.epoch, meta.utxoset_position().map_err(pending)?))
}

// A protection stop permits reconstructing the existing table, never
// repairing the cursor or creating a new native snapshot.
fn stopped_position(
    target: BlockHash, initial: (u64, BlockHash), current: (u64, BlockHash), snapshot_missing: bool,
) -> io::Result<()> {
    if initial != current || initial.1 != target || snapshot_missing {
        return Err(pending("stopped GC2 recovery requires an intact serving point"));
    }
    Ok(())
}

fn index(store: &DbSelectedChainStore, id: BlockHash) -> io::Result<u64> {
    let at = store.get_by_hash(id).map_err(pending)?;
    if store.get_by_index(at).map_err(pending)? != id {
        return Err(invalid("GC2 serving chain index is inconsistent"));
    }
    Ok(at)
}

fn rebuild(table: &DbUtxoSetStore, scheme: MuHashScheme, check: impl Fn() -> io::Result<()>) -> io::Result<MuHash> {
    let mut actual = MuHash::new_with_scheme(scheme);
    for (n, item) in table.iterator().enumerate() {
        if n % 4096 == 0 {
            check()?;
        }
        let (id, value) = item.map_err(pending)?;
        actual.add_utxo(&id, &value);
    }
    check()?;
    Ok(actual)
}

fn transition(table: &DbUtxoSetStore, mut actual: MuHash, diff: &UtxoDiff, expected: BlockHash) -> io::Result<MuHash> {
    for (id, value) in &diff.remove {
        if UtxoSetStoreReader::get(table, id).map_err(pending)?.as_ref() != value {
            return Err(invalid("GC2 serving diff removes a different UTXO"));
        }
        actual.remove_utxo(id, value);
    }
    for (id, value) in &diff.add {
        if !diff.remove.contains_key(id) && UtxoSetStoreReader::get(table, id).optional().map_err(pending)?.is_some() {
            return Err(invalid("GC2 serving diff overwrites an existing UTXO"));
        }
        actual.add_utxo(id, value);
    }
    if actual.clone().finalize() != expected {
        return Err(invalid("GC2 serving UTXO transition commitment differs"));
    }
    Ok(actual)
}

fn commit(db: &super::DB, meta: &mut PruningMetaStores, diff: &UtxoDiff, next: BlockHash) -> io::Result<()> {
    let estimate = bincode::serialized_size(diff)
        .map_err(pending)?
        .checked_mul(3)
        .and_then(|n| n.checked_add(4096))
        .ok_or_else(|| pending("GC2 serving batch size overflow"))?;
    let lease = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(estimate).map_err(pending)?;
    let mut batch = WriteBatch::default();
    let result = (|| {
        meta.utxo_set.write_diff_batch(&mut batch, diff).map_err(pending)?;
        meta.set_utxoset_position(&mut batch, next).map_err(pending)?;
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        let mut options = rocksdb::WriteOptions::default();
        options.set_sync(true);
        db.write_opt(batch, &options).map_err(pending)
    })();
    if result.is_err() {
        meta.invalidate_serving_cache();
    }
    result
}

impl PruningProcessor {
    fn serving_check(&self) -> io::Result<()> {
        if self.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        freshness::ready(&self.config.params, !self.config.is_archival)
    }

    fn serving_header(&self, id: BlockHash) -> io::Result<Arc<Header>> {
        let header = self.headers_store.get_header(id).map_err(pending)?;
        if header.hash != id || kaspa_consensus_core::hashing::header::hash(&header) != id {
            return Err(invalid("GC2 serving header identity mismatch"));
        }
        Ok(header)
    }

    // Do not move the durable point onto a branch whose executed path
    // cannot be addressed. A later attempt can see a completed selection.
    pub(super) fn serving_span(&self, old: BlockHash, target: BlockHash) -> io::Result<(u64, u64)> {
        self.serving_check()?;
        let chain = self.selected_chain_store.try_read().ok_or_else(|| pending("GC2 selected chain busy"))?;
        let first = index(&chain, old)?;
        let end = index(&chain, target)?;
        if first > end || end > chain.get_tip().map_err(pending)?.0 {
            return Err(invalid("GC2 serving position is outside the selected branch"));
        }
        Ok((first, end))
    }

    pub(super) fn advance_gc2_serving(&self, mut position: BlockHash, target: BlockHash) -> io::Result<()> {
        let (mut at, end) = self.serving_span(position, target)?;
        let (epoch, table) = {
            let meta = self.pruning_meta_stores.read();
            let (epoch, current) = stable(&meta)?;
            if current != position {
                return Err(pending("GC2 serving cursor changed"));
            }
            (epoch, meta.utxo_set.clone_with_new_cache(CachePolicy::Empty))
        };
        let start = self.serving_header(position)?;
        let scheme = self.config.params.utxo_commitment_scheme_at(start.daa_score);
        let cached = self.gc2_served.lock().take();
        let mut actual = match cached {
            Some((e, id, hash)) if e == epoch && id == position && hash.scheme() == scheme => hash,
            _ => rebuild(&table, scheme, || self.serving_check())?,
        };
        if actual.clone().finalize() != start.utxo_commitment {
            return Err(invalid("GC2 stored serving table differs from resume header"));
        }
        while at < end {
            self.serving_check()?;
            let next_at = at.checked_add(1).ok_or_else(|| invalid("GC2 serving index overflow"))?;
            let next = self.selected_chain_store.read().get_by_index(next_at).map_err(pending)?;
            if self.virtual_processor.gc2_security_parent_checked_v1(next)? != position {
                return Err(invalid("GC2 serving edge differs from accepted parent"));
            }
            let header = self.serving_header(next)?;
            let scheme = self.config.params.utxo_commitment_scheme_at(header.daa_score);
            if scheme != actual.scheme() {
                actual = rebuild(&table, scheme, || self.serving_check())?;
            }
            let (diff, _owner) = match self.utxo_diffs_store.get(next) {
                Ok(diff) => (diff, None),
                Err(error @ kaspa_database::prelude::StoreError::KeyNotFound(_)) => self
                    .virtual_processor
                    .replay_gc2_walk_step_v1(&table, &UtxoDiff::default(), next, false)?
                    .ok_or_else(|| pending(error))?,
                Err(error) => return Err(pending(error)),
            };
            actual = transition(&table, actual, &diff, header.utxo_commitment)?;
            // No lock is held over an ancestry read or a table scan.
            let pp = self.pruning_point_store.try_read().ok_or_else(|| pending("GC2 serving point busy"))?;
            let chain = self.selected_chain_store.try_read().ok_or_else(|| pending("GC2 serving index busy"))?;
            let mut meta = self.pruning_meta_stores.try_write().ok_or_else(|| pending("GC2 serving import busy"))?;
            if pp.pruning_point().map_err(pending)? != target
                || index(&chain, target)? != end
                || index(&chain, position)? != at
                || index(&chain, next)? != next_at
                || stable(&meta)? != (epoch, position)
            {
                return Err(pending("GC2 serving generation changed before diff commit"));
            }
            self.serving_check()?;
            commit(&self.db, &mut meta, &diff, next)?;
            position = next;
            at = next_at;
        }
        if position != target || stable(&self.pruning_meta_stores.read())? != (epoch, target) {
            return Err(pending("GC2 serving replay did not reach its target"));
        }
        self.serving_check()?;
        *self.gc2_served.lock() = Some((epoch, target, actual));
        Ok(())
    }

    // Includes ordinary pruned and archival advancement. The selected
    // tip can change while the snapshot is decoded, but the serving cut
    // must remain the same and no import may take over its physical table.
    pub(super) fn check_gc2_serving_before_gc(&self, point: BlockHash) -> io::Result<()> {
        if self.config.params.isolated_gc2_profile().is_none() || point == self.config.genesis.hash {
            return Ok(());
        }
        let before = stable(&self.pruning_meta_stores.read())?;
        if before.1 != point {
            return Err(pending("GC2 serving UTXOs not ready for collection"));
        }
        self.advance_gc2_serving(point, point)?;
        self.virtual_processor.validate_recovery_pruning_v1(point)?;
        if self.pruning_point_store.read().pruning_point().map_err(pending)? != point
            || stable(&self.pruning_meta_stores.read())? != before
        {
            return Err(pending("GC2 serving generation changed during payout validation"));
        }
        self.serving_check()
    }

    fn inspect_stopped_serving(&self, target: BlockHash) -> io::Result<()> {
        let (initial, table) = {
            let meta = self.pruning_meta_stores.read();
            (stable(&meta)?, meta.utxo_set.clone_with_new_cache(CachePolicy::Empty))
        };
        let selected = || -> io::Result<u64> {
            let chain = self.selected_chain_store.try_read().ok_or_else(|| pending("GC2 selected chain busy"))?;
            let at = index(&chain, target)?;
            if at > chain.get_tip().map_err(pending)?.0 {
                return Err(invalid("stopped GC2 serving point outside the selected chain"));
            }
            Ok(at)
        };
        let at = selected()?;
        let check = || -> io::Result<()> {
            if self.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if !crate::consensus::factory::inspecting_stopped_gc2_owner(&self.db)
                || self.pruning_point_store.read().pruning_point().map_err(pending)? != target
            {
                return Err(pending("GC2 stopped reader changed during verification"));
            }
            stopped_position(target, initial, stable(&self.pruning_meta_stores.read())?, false)
        };
        check()?;
        let header = self.serving_header(target)?;
        let scheme = self.config.params.utxo_commitment_scheme_at(header.daa_score);
        let mut actual = rebuild(&table, scheme, check)?;
        if actual.finalize() != header.utxo_commitment {
            return Err(invalid("stopped GC2 serving commitment differs"));
        }
        let missing = self.virtual_processor.palw_pruning_snapshot_missing_at_v1(target).map_err(pending)?;
        if selected()? != at {
            return Err(pending("GC2 serving index changed during inspection"));
        }
        check()?;
        stopped_position(target, initial, stable(&self.pruning_meta_stores.read())?, missing)
    }

    // VERIFIED reopen only. A crash can precede either serving-table
    // completion or native snapshot publication. Recover those independently
    // of destructive GC, which remains the pruning worker's responsibility.
    pub(crate) fn recover_gc2_serving(&self) -> io::Result<()> {
        let target = self.pruning_point_store.read().pruning_point().map_err(pending)?;
        if crate::consensus::factory::inspecting_stopped_gc2_owner(&self.db) {
            return self.inspect_stopped_serving(target);
        }
        let (_, position) = stable(&self.pruning_meta_stores.read())?;
        if position != target && !self.confirm_pruning_depth_below_virtual(target) {
            return Err(pending("GC2 serving target lacks ordinary pruning depth"));
        }
        self.advance_gc2_serving(position, target)?;
        if self.virtual_processor.palw_pruning_snapshot_missing_at_v1(target).map_err(pending)? {
            if !self.confirm_pruning_depth_below_virtual(target) {
                return Err(pending("GC2 serving capture lacks pruning depth"));
            }
            self.virtual_processor
                .with_pruning_snapshots_before_delete_while_v1(target, || self.serving_check().is_ok(), || ())
                .map_err(pending)?;
        }
        self.serving_check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
    use kaspa_database::prelude::ConnBuilder;

    fn id(n: u64) -> BlockHash {
        BlockHash::from_u64_word(n)
    }

    #[test]
    fn stopped_serving_rejects_repairs_unpublished_snapshots_and_import_epoch_changes() {
        let point = id(19);
        let before = (7, point);
        assert!(stopped_position(point, before, before, false).is_ok());
        assert!(stopped_position(point, before, before, true).is_err());
        assert!(stopped_position(id(20), before, before, false).is_err());
        assert!(stopped_position(point, before, (8, point), false).is_err());
        assert!(stopped_position(point, before, (7, id(18)), false).is_err());
    }

    #[test]
    fn serving_diff_reopens_at_the_exact_cursor_and_rehashes_mapping_transition() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let open = || ConnBuilder::default().with_files_limit(16).with_db_path(root.path().join("pp")).build().unwrap();
        let key = TransactionOutpoint::new(id(7), 1);
        let old = UtxoEntry::new(10, Default::default(), 3, false);
        let next = UtxoEntry::new(10, Default::default(), 9, false);
        let mut seed = UtxoDiff::default();
        seed.add.insert(key, old.clone());
        {
            let db = open();
            let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Count(8));
            commit(&db, &mut meta, &seed, id(1)).unwrap();
        }
        let mut expected = MuHash::new_with_scheme(MuHashScheme::Shake256V2);
        expected.add_utxo(&key, &next);
        let root = expected.finalize();
        {
            let db = open();
            let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Count(8));
            assert_eq!(stable(&meta).unwrap(), (0, id(1)));
            let legacy = rebuild(&meta.utxo_set, MuHashScheme::LegacyV1, || Ok(())).unwrap();
            let current = rebuild(&meta.utxo_set, MuHashScheme::Shake256V2, || Ok(())).unwrap();
            let mut diff = UtxoDiff::default();
            diff.add.insert(key, next.clone());
            assert!(transition(&meta.utxo_set, current.clone(), &diff, root).is_err());
            diff.remove.insert(key, next.clone());
            assert!(transition(&meta.utxo_set, current.clone(), &diff, root).is_err());
            diff.remove.insert(key, old);
            assert!(transition(&meta.utxo_set, legacy, &diff, root).is_err());
            assert!(transition(&meta.utxo_set, current.clone(), &diff, id(9)).is_err());
            assert_eq!(stable(&meta).unwrap(), (0, id(1)));
            transition(&meta.utxo_set, current, &diff, root).unwrap();
            commit(&db, &mut meta, &diff, id(2)).unwrap();
        }
        let db = open();
        let meta = PruningMetaStores::new(db, CachePolicy::Empty);
        assert_eq!(stable(&meta).unwrap(), (0, id(2)));
        assert_eq!(rebuild(&meta.utxo_set, MuHashScheme::Shake256V2, || Ok(())).unwrap().finalize(), root);
    }

    #[test]
    fn serving_index_rejects_a_detached_cursor_after_equal_length_reorg() {
        use crate::model::stores::selected_chain::SelectedChainStore;
        use kaspa_consensus_core::ChainPath;
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(tmp.path().join("index")).build().unwrap();
        let mut store = DbSelectedChainStore::new(db.clone(), CachePolicy::Count(8));
        let mut batch = WriteBatch::default();
        store.init_with_pruning_point(&mut batch, id(1)).unwrap();
        db.write(batch).unwrap();
        let mut batch = WriteBatch::default();
        store.apply_changes(&mut batch, &ChainPath { added: vec![id(2), id(3)], removed: vec![] }).unwrap();
        db.write(batch).unwrap();
        assert_eq!(index(&store, id(2)).unwrap(), 1);
        let mut batch = WriteBatch::default();
        store.apply_changes(&mut batch, &ChainPath { removed: vec![id(2), id(3)], added: vec![id(4), id(5)] }).unwrap();
        db.write(batch).unwrap();
        let reopened = DbSelectedChainStore::new(db, CachePolicy::Empty);
        assert_eq!(index(&reopened, id(4)).unwrap(), 1);
        assert!(index(&reopened, id(2)).is_err());
        assert!(index(&reopened, id(3)).is_err());
    }

    #[test]
    fn serving_cache_after_an_aborted_batch_does_not_authorize_the_next_edge() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(tmp.path().join("pp")).build().unwrap();
        let mut meta = PruningMetaStores::new(db.clone(), CachePolicy::Count(8));
        commit(&db, &mut meta, &UtxoDiff::default(), id(1)).unwrap();
        let mut abandoned = WriteBatch::default();
        let key = TransactionOutpoint::new(id(8), 0);
        let mut diff = UtxoDiff::default();
        diff.add.insert(key, UtxoEntry::new(10, Default::default(), 7, false));
        meta.utxo_set.write_diff_batch(&mut abandoned, &diff).unwrap();
        meta.set_utxoset_position(&mut abandoned, id(2)).unwrap();
        drop(abandoned);
        meta.invalidate_serving_cache();
        assert_eq!(stable(&meta).unwrap(), (0, id(1)));
        assert!(UtxoSetStoreReader::get(&meta.utxo_set, &key).optional().unwrap().is_none());
        let mut batch = WriteBatch::default();
        meta.set_pruning_utxoset_stable_flag(&mut batch, false).unwrap();
        db.write(batch).unwrap();
        assert!(stable(&meta).is_err());
    }
}
