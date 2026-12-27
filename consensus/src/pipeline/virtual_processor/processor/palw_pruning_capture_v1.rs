//! A pruning caller must prove exact-point PALW serving readiness before deleting
//! the delta history used to reconstruct it. Local faults never invalidate work.
mod retry;
mod confirmed_prefix;
use super::*;
use crate::model::stores::palw_state_v2::DbPalwStateV2Store;
use crate::processes::palw_state_walk::PalwStateWalkError;
use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;
use kaspa_database::prelude::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum PalwPruningCaptureFaultV1 {
    #[error("PALW pruning snapshot context: {0}")]
    Context(&'static str),
    #[error("PALW pruning snapshot store: {0}")]
    Store(StoreError),
    #[error("PALW pruning snapshot native capacity: {0}")]
    NativeResource(NativeCoverageV1),
    #[error("PALW pruning snapshot walk: {0}")]
    Walk(PalwStateWalkError),
    #[error("overlay pruning snapshot: {0}")]
    Overlay(RuleError),
}
impl PalwPruningCaptureFaultV1 {
    fn store(error: StoreError) -> Self {
        match error {
            StoreError::LocalResourceUnavailable(reason) => Self::NativeResource(NativeCoverageV1::unsupported::<
                kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
            >(
                "PALW pruning snapshot store capacity", &reason
            )),
            other => Self::Store(other),
        }
    }
    fn walk(error: PalwStateWalkError) -> Self {
        match error.native_capacity_v1() {
            Some(capacity) => Self::NativeResource(capacity),
            None => Self::Walk(error),
        }
    }
}

/// A local capacity refusal on an optional earlier anchor may be recoverable:
/// the live tip has a different wire shape. Never swallow corruption, a missing
/// row, or an error on the mandatory tip. The caller independently checks the
/// selected key, state root, and each delta before publishing the replacement.
fn optional_checkpoint<T>(read: Result<Option<T>, StoreError>) -> Result<Option<T>, PalwPruningCaptureFaultV1> {
    match read {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) => Err(PalwPruningCaptureFaultV1::Context("chosen snapshot anchor disappeared")),
        Err(StoreError::LocalResourceUnavailable(_)) => Ok(None),
        Err(error) => Err(PalwPruningCaptureFaultV1::store(error)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PruningCaptureContextV1 {
    pruning_point: BlockHash,
    epoch: u64,
    active: Option<kaspa_consensus_core::pruning::PruningImportSessionV1>,
    utxos_started: bool,
    utxos_imported: bool,
    stable: bool,
}

impl VirtualStateProcessor {
    /// Recovery only needs the durable identity to detect an interrupted publication.
    /// Actual serving and any deletion still require the fully validated carriage.
    pub(crate) fn palw_pruning_snapshot_missing_at_v1(&self, point: BlockHash) -> Result<bool, PalwPruningCaptureFaultV1> {
        if self.palw_state_params_v2.is_none() || point == self.genesis.hash {
            return Ok(false);
        }
        self.palw_state_v2_store
            .read()
            .pruning_snapshot_key()
            .map(|key| key.is_none_or(|(captured, _)| captured != point))
            .map_err(PalwPruningCaptureFaultV1::store)
    }

    pub(crate) const PREFIX_GC_BATCH: usize = 64;

    /// Cache grants, acknowledgements and archive reclamation all require
    /// one completed generation. Keep it pinned through the read or DB write.
    fn with_material_gc_v1<T>(
        &self,
        visit: impl FnOnce(&DbPalwStateV2Store, BlockHash, BlockHash, u64) -> kaspa_database::prelude::StoreResult<T>,
    ) -> kaspa_database::prelude::StoreResult<Option<T>> {
        let Some(_import) = self.pruning_import_session_lock.try_lock() else {
            debug!("PALW prefix GC held: reason=IMPORT_LOCK_BUSY");
            return Ok(None);
        };
        let Some(pruning) = self.pruning_point_store.try_read() else {
            debug!("PALW prefix GC held: reason=PRUNING_POINT_BUSY");
            return Ok(None);
        };
        let Some(meta) = self.pruning_meta_stores.try_read() else {
            debug!("PALW prefix GC held: reason=PRUNING_METADATA_BUSY");
            return Ok(None);
        };
        let point = pruning.pruning_point()?;
        let checkpoint = pruning.retention_checkpoint()?;
        let import = meta.import_session()?;
        if import.active.is_some() || import.utxos_started || import.utxos_imported || !meta.try_pruning_utxoset_stable_flag()?
            || (self.native_redemption_params_v33.isolated_gc2_profile().is_some() && !meta.try_is_anticone_fully_synced()?) {
            debug!("PALW prefix GC held: reason=IBD_IN_PROGRESS point={point} checkpoint={checkpoint}");
            return Ok(None);
        }
        if checkpoint != pruning.retention_period_root()?
            || meta.utxoset_position()? != point
            || (point == self.genesis.hash && checkpoint != point)
        {
            debug!("PALW prefix GC held: reason=RETENTION_CHECKPOINT_NOT_READY point={point} checkpoint={checkpoint}");
            return Ok(None);
        }
        let Some(palw) = self.palw_state_v2_store.try_write() else {
            debug!("PALW prefix GC held: reason=PALW_STATE_BUSY");
            return Ok(None);
        };
        if point != self.genesis.hash && palw.pruning_snapshot_key()?.is_none_or(|(captured, _)| captured != point) {
            debug!("PALW prefix GC held: reason=PRUNING_SNAPSHOT_NOT_READY point={point} checkpoint={checkpoint}");
            return Ok(None);
        }
        visit(&palw, point, checkpoint, import.epoch).map(Some)
    }

    /// Disposable cache leases use the irreversible point, even on archival
    /// nodes. The public archive itself follows the older retention checkpoint.
    pub(super) fn with_verified_cache_gc_v1<T>(
        &self,
        visit: impl FnOnce(&DbPalwStateV2Store, BlockHash, u64) -> kaspa_database::prelude::StoreResult<T>,
    ) -> Result<T, String> {
        self.with_material_gc_v1(|palw, point, _, _| visit(palw, point, self.headers_store.get_daa_score(point)?))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "native cache GC deferred until pruning generation is stable".to_string())
    }

    /// Drain one bounded expiry batch even when the pruning point stays fixed.
    /// Use the completed retention checkpoint and hold the import/point generation
    /// through the DB write. A busy transition leaves the batch for the next tick.
    pub(crate) fn gc_expired_prefix_history(&self) -> kaspa_database::prelude::StoreResult<usize> {
        if self.palw_state_params_v2.is_none() {
            return Ok(0);
        }
        let Some((point, checkpoint, daa, count, next)) = self.with_material_gc_v1(|palw, point, checkpoint, _| {
            if checkpoint == self.genesis.hash {
                return Ok((point, checkpoint, 0, 0, None));
            }
            let daa = self.headers_store.get_daa_score(checkpoint)?;
            let mut batch = WriteBatch::default();
            let (count, next) = palw.gc_prefix_history_page_v1(&mut batch, daa, Self::PREFIX_GC_BATCH)?;
            if count != 0 {
                self.db.write(batch)?;
            }
            Ok((point, checkpoint, daa, count, next))
        })? else {
            return Ok(0);
        };
        let drained = next.is_none_or(|until| until >= daa);
        debug!(
            "PALW prefix GC: point={point} checkpoint={checkpoint} checkpoint_daa={daa} rows={count} drained={drained} next_expiry={next:?}"
        );
        debug!(
            "PALW GC RocksDB: checkpoint={checkpoint} live_sst_bytes={:?} pending_compaction_bytes={:?}",
            self.db.property_int_value("rocksdb.live-sst-files-size").ok().flatten(),
            self.db.property_int_value("rocksdb.estimate-pending-compaction-bytes").ok().flatten(),
        );
        Ok(count)
    }

    // A short, nonblocking generation read. An import/point change is a local
    // retry, never permission to publish a snapshot from another generation.
    fn pruning_capture_context_v1(&self) -> Result<PruningCaptureContextV1, PalwPruningCaptureFaultV1> {
        let _import =
            self.pruning_import_session_lock.try_lock().ok_or(PalwPruningCaptureFaultV1::Context("import mutation in progress"))?;
        let pruning = self.pruning_point_store.try_read().ok_or(PalwPruningCaptureFaultV1::Context("pruning point is changing"))?;
        let meta = self.pruning_meta_stores.try_read().ok_or(PalwPruningCaptureFaultV1::Context("import metadata is changing"))?;
        let session = meta.import_session().map_err(PalwPruningCaptureFaultV1::store)?;
        Ok(PruningCaptureContextV1 {
            pruning_point: pruning.pruning_point().map_err(PalwPruningCaptureFaultV1::store)?,
            epoch: session.epoch,
            active: session.active,
            utxos_started: session.utxos_started,
            utxos_imported: session.utxos_imported,
            stable: meta.try_pruning_utxoset_stable_flag().map_err(PalwPruningCaptureFaultV1::store)?,
        })
    }

    fn check_pruning_capture_context_v1(&self, expected: &PruningCaptureContextV1) -> Result<(), PalwPruningCaptureFaultV1> {
        if &self.pruning_capture_context_v1()? != expected {
            return Err(PalwPruningCaptureFaultV1::Context("pruning/import generation changed during capture"));
        }
        Ok(())
    }

    fn require_served_pruning_point_v1(
        &self,
        point: BlockHash,
        carriage: &kaspa_consensus_core::palw_native_resource_v1::NativeStateCarriageV1,
    ) -> Result<(), PalwPruningCaptureFaultV1> {
        match carriage.last_point.as_ref() {
            Some(last) if last.block == point => Ok(()),
            // Genesis is the pre-transition state; its established carriage may have no last point.
            None if point == self.genesis.hash => Ok(()),
            _ => Err(PalwPruningCaptureFaultV1::Context("served carriage last point differs")),
        }
    }

    pub(super) fn capture_pruning_point_palw_state_checked_v1(&self, point: BlockHash) -> Result<(), PalwPruningCaptureFaultV1> {
        self.capture_pruning_point_palw_state_while_v1(point, || true)
    }

    /// The checkpoint is a local cancellation/progress door, not a consensus
    /// policy. Each historical delta still uses the unchanged checked replay.
    pub(super) fn capture_pruning_point_palw_state_while_v1(
        &self,
        point: BlockHash,
        keep_running: impl Fn() -> bool,
    ) -> Result<(), PalwPruningCaptureFaultV1> {
        let Some(params) = self.palw_state_params_v2.as_ref() else { return Ok(()) };
        let started = std::time::Instant::now();
        info!("PALW: pruning snapshot capture {point} started (detached reader)");
        let context = self.pruning_capture_context_v1()?;
        // DbPalwStateV2Store clones share the same DB/config and immutable delta
        // rows. Pin/decode owned native state without holding its GLOBAL lock:
        // the dense-floor incident held it for 46 minutes of full-state replay,
        // blocking virtual commits, then PALW readers behind their queued writer.
        let detached =
            self.palw_state_v2_store.try_read().ok_or(PalwPruningCaptureFaultV1::Context("PALW store is changing"))?.clone();
        let checkpoint = || {
            if !keep_running() {
                return Err(PalwPruningCaptureFaultV1::Context("pruning capture interrupted"));
            }
            self.check_pruning_capture_context_v1(&context)
        };
        checkpoint()?;
        // Exact durable snapshots remain reusable after partially completed GC.
        if let Some(carriage) =
            detached.load_pruning_snapshot_carriage_cached(params, point).map_err(PalwPruningCaptureFaultV1::store)?
        {
            self.require_served_pruning_point_v1(point, &carriage)?;
            checkpoint()?;
            return Ok(());
        }
        // Choose from compact durable identities BEFORE materializing state.
        // A previous exact checkpoint can be hundreds of deltas from the next
        // point while the live tip is tens of thousands of dense-floor rows away.
        let tip_key = detached
            .tip_key()
            .map_err(PalwPruningCaptureFaultV1::store)?
            .ok_or(PalwPruningCaptureFaultV1::Context("active PALW tip is absent"))?;
        if !self.reachability_service.has_reachability_data(point) || !self.reachability_service.has_reachability_data(tip_key.0) {
            return Err(PalwPruningCaptureFaultV1::Context("snapshot anchor/target reachability is absent"));
        }
        let prior = detached.pruning_snapshot_key().map_err(PalwPruningCaptureFaultV1::store)?;
        let prior_path = prior
            .filter(|(block, _)| self.reachability_service.has_reachability_data(*block))
            .map(|key| (key, self.dag_traversal_manager.calculate_chain_path(key.0, point, None)));
        // On one indexed selected chain the index difference is the path length.
        // Only construct the live-tip path if it wins or the index lacks an endpoint.
        let build_tip_path = || self.dag_traversal_manager.calculate_chain_path(tip_key.0, point, None);
        let mut tip_path = None;
        let use_prior = if let Some((_, path)) = &prior_path {
            let indexed_distance = {
                let chain = self.selected_chain_store.read();
                // This index is only a cost hint. If unreadable, use the exact DAG walk.
                let tip = chain.get_by_hash(tip_key.0).ok();
                let target = chain.get_by_hash(point).ok();
                tip.zip(target).map(|(a, b)| a.abs_diff(b))
            };
            let tip_distance = indexed_distance.unwrap_or_else(|| {
                let path = tip_path.insert(build_tip_path());
                (path.removed.len() + path.added.len()) as u64
            });
            ((path.removed.len() + path.added.len()) as u64) < tip_distance
        } else {
            false
        };
        let prior_anchor = match prior_path {
            Some((key, path)) if use_prior => {
                let loaded = optional_checkpoint(detached.load_pruning_snapshot_retained_v1(params))?;
                if loaded.is_none() {
                    info!("PALW: pruning snapshot {point} checkpoint capacity refused; trying verified tip");
                }
                loaded.map(|state| (key, path, true, state))
            }
            _ => None,
        };
        let (anchor_key, path, from_checkpoint, (tip, mut state)) = match prior_anchor {
            Some(anchor) => anchor,
            None => {
                checkpoint()?;
                // Admit the alternative before allocating a potentially long
                // rollback path. Reuse an exact path built for the cost check.
                let loaded = detached
                    .load_tip_retained_v1(params)
                    .map_err(PalwPruningCaptureFaultV1::store)?
                    .ok_or(PalwPruningCaptureFaultV1::Context("active PALW tip is absent"))?;
                if loaded.0 != tip_key.0 {
                    return Err(PalwPruningCaptureFaultV1::Context("chosen snapshot anchor identity changed"));
                }
                checkpoint()?;
                (tip_key, tip_path.unwrap_or_else(build_tip_path), false, loaded)
            }
        };
        // The compact identity selects cost only. Its state must still decode,
        // rebuild and match its recorded root through the ordinary native loader.
        // A concurrent changed row is retry, not an unauthenticated new anchor.
        if tip != anchor_key.0 || state.state_root() != anchor_key.1 {
            return Err(PalwPruningCaptureFaultV1::Context("chosen snapshot anchor identity changed"));
        }
        checkpoint()?;
        info!(
            "PALW: pruning snapshot {point} loaded {} anchor {tip} after {} ms ({} hops)",
            if from_checkpoint { "checkpoint" } else { "tip" },
            started.elapsed().as_millis(),
            path.removed.len() + path.added.len()
        );
        if tip != point {
            info!(
                "PALW: reconstructing pruning snapshot {point} from {tip}: {} revert / {} apply deltas (detached reader)",
                path.removed.len(),
                path.added.len()
            );
            let total = path.removed.len() + path.added.len();
            // At most 31 seconds of local capacity waits per capture.
            let mut delays = [10, 20, 40, 80, 160].into_iter();
            let mut completed = 0usize;
            let mut progress_at = std::time::Instant::now();
            for (blocks, revert) in [(&path.removed, true), (&path.added, false)] {
                for block in blocks.iter() {
                    state = retry::replay(&mut delays, &checkpoint, || {
                        let (_, delta) = detached.delta_of_retained_v1(*block).map_err(|error| match error {
                            StoreError::KeyNotFound(_) => PalwStateWalkError::MissingDelta(*block),
                            other => PalwStateWalkError::Store(other),
                        })?;
                        state.try_delta_v1(&delta, params, revert).map_err(PalwStateWalkError::from)
                    })?;
                    checkpoint()?;
                    completed += 1;
                    if progress_at.elapsed() >= std::time::Duration::from_secs(30) || completed == total {
                        info!(
                            "PALW: pruning snapshot {point} replay {completed}/{total} deltas, elapsed {} s",
                            started.elapsed().as_secs()
                        );
                        progress_at = std::time::Instant::now();
                    }
                    std::thread::yield_now();
                }
            }
        }
        if state.last_point().is_some_and(|last| last.block != point) || (state.last_point().is_none() && point != self.genesis.hash) {
            return Err(PalwPruningCaptureFaultV1::Context("reconstructed snapshot last point differs"));
        }
        checkpoint()?;
        // Serialize only publication with import/point changes. A busy writer
        // must not discard a long completed replay. Poll in bounded 10ms slices,
        // holding NO guards between attempts, checking cancellation/generation.
        let publication_started = std::time::Instant::now();
        let mut progress_at = publication_started;
        loop {
            if !keep_running() {
                return Err(PalwPruningCaptureFaultV1::Context("pruning capture interrupted before publication"));
            }
            let publish = || -> Result<(), PalwPruningCaptureFaultV1> {
                let _import = self
                    .pruning_import_session_lock
                    .try_lock()
                    .ok_or(PalwPruningCaptureFaultV1::Context("import mutation in progress"))?;
                let pruning =
                    self.pruning_point_store.try_read().ok_or(PalwPruningCaptureFaultV1::Context("pruning point is changing"))?;
                let meta =
                    self.pruning_meta_stores.try_read().ok_or(PalwPruningCaptureFaultV1::Context("import metadata is changing"))?;
                let session = meta.import_session().map_err(PalwPruningCaptureFaultV1::store)?;
                let fresh = PruningCaptureContextV1 {
                    pruning_point: pruning.pruning_point().map_err(PalwPruningCaptureFaultV1::store)?,
                    epoch: session.epoch,
                    active: session.active,
                    utxos_started: session.utxos_started,
                    utxos_imported: session.utxos_imported,
                    stable: meta.try_pruning_utxoset_stable_flag().map_err(PalwPruningCaptureFaultV1::store)?,
                };
                if fresh != context {
                    return Err(PalwPruningCaptureFaultV1::Context("pruning/import generation changed before publication"));
                }
                let mut store =
                    self.palw_state_v2_store.try_write().ok_or(PalwPruningCaptureFaultV1::Context("PALW publication is busy"))?;
                let mut batch = WriteBatch::default();
                let _ticket = store
                    .set_pruning_snapshot_batch_tracked_v1(&mut batch, point, &state)
                    .map_err(PalwPruningCaptureFaultV1::store)?;
                self.db.write(batch).map_err(|e| PalwPruningCaptureFaultV1::store(e.into()))?;
                Ok(())
            };
            match publish() {
                Ok(()) => break,
                Err(PalwPruningCaptureFaultV1::Context(
                    "import mutation in progress"
                    | "pruning point is changing"
                    | "import metadata is changing"
                    | "PALW publication is busy",
                )) => {
                    if progress_at.elapsed() >= std::time::Duration::from_secs(30) {
                        info!(
                            "PALW: pruning snapshot {point} awaiting publication for {} s; computed state retained",
                            publication_started.elapsed().as_secs()
                        );
                        progress_at = std::time::Instant::now();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(error) => return Err(error),
            }
        }
        info!(
            "PALW: pruning snapshot {point} publication durable after {} ms ({} ms total)",
            publication_started.elapsed().as_millis(),
            started.elapsed().as_millis()
        );
        // Publication no longer needs the replay state. Release its retained
        // native leases before reserving memory for the independent readback.
        drop(state);
        // Serving verification may decode/copy the carriage. It also belongs
        // outside the global PALW write lock; GC still waits for its success.
        let carriage = detached
            .load_pruning_snapshot_carriage_cached(params, point)
            .map_err(PalwPruningCaptureFaultV1::store)?
            .ok_or(PalwPruningCaptureFaultV1::Context("durable exact-point snapshot is not servable"))?;
        self.require_served_pruning_point_v1(point, &carriage)?;
        checkpoint()?;
        info!("PALW: captured and verified the V2 state at pruning point {point} in {} ms", started.elapsed().as_millis());
        Ok(())
    }

    /// Both ordinary advancement and cold recovery use this exact guard. The
    /// deletion callback cannot execute on a store, resource or context fault.
    pub(crate) fn with_pruning_snapshots_before_delete_v1<T>(
        &self,
        point: BlockHash,
        delete: impl FnOnce() -> T,
    ) -> Result<T, PalwPruningCaptureFaultV1> {
        self.with_pruning_snapshots_before_delete_while_v1(point, || true, delete)
    }

    pub(crate) fn with_pruning_snapshots_before_delete_while_v1<T>(
        &self,
        point: BlockHash,
        keep_running: impl Fn() -> bool,
        delete: impl FnOnce() -> T,
    ) -> Result<T, PalwPruningCaptureFaultV1> {
        if self.dns_params.is_some() {
            // Cold recovery may follow a partially completed deletion. Reuse
            // the existing serving row for exactly this point; a read fault is
            // not absence and must not trigger reconstruction from deleted rows.
            let existing = self.pruning_overlay_snapshot_store.read().get().optional().map_err(PalwPruningCaptureFaultV1::store)?;
            if existing.as_ref().is_none_or(|snapshot| snapshot.pruning_point != point) {
                self.capture_pruning_point_overlay_snapshot(point).map_err(|error| match error {
                    RuleError::LocalNativeCapacityUnavailable(capacity) => PalwPruningCaptureFaultV1::NativeResource(capacity),
                    other => PalwPruningCaptureFaultV1::Overlay(other),
                })?;
            }
        }
        self.capture_pruning_point_palw_state_while_v1(point, &keep_running)?;
        if !keep_running() {
            return Err(PalwPruningCaptureFaultV1::Context("pruning capture interrupted before deletion"));
        }
        Ok(delete())
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::*;

    #[test]
    fn pruning_capture_only_retries_capacity_on_optional_checkpoint() {
        assert_eq!(optional_checkpoint(Ok(Some(42))).unwrap(), Some(42));
        assert_eq!(optional_checkpoint::<u8>(Err(StoreError::LocalResourceUnavailable("capacity".into()))).unwrap(), None);
        assert!(matches!(optional_checkpoint::<u8>(Ok(None)), Err(PalwPruningCaptureFaultV1::Context(_))));
        let bad = StoreError::DataInconsistency("bad root".into());
        assert!(matches!(
            optional_checkpoint::<u8>(Err(bad)),
            Err(PalwPruningCaptureFaultV1::Store(StoreError::DataInconsistency(_)))
        ));
    }
}
