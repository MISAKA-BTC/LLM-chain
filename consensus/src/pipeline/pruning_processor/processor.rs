//! TODO: module comment about locking safety and consistency of various pruning stores

#[path = "gc2_replay.rs"]
mod gc2_replay;
#[path = "gc2_serving.rs"]
mod gc2_serving;
#[path = "legacy_court.rs"]
mod legacy_court;
#[path = "prune_row_locks.rs"]
mod prune_row_locks;

use crate::{
    consensus::{
        services::{ConsensusServices, DbParentsManager, DbPruningPointManager},
        storage::ConsensusStorage,
    },
    model::{
        services::reachability::{MTReachabilityService, ReachabilityService},
        stores::{
            evm::{EvmHeaderStore, EvmPayloadStore, EvmStateStore},
            ghostdag::{CompactGhostdagData, GhostdagStoreReader},
            headers::HeaderStoreReader,
            past_pruning_points::PastPruningPointsStoreReader,
            pruning::PruningStoreReader,
            pruning_samples::PruningSamplesStoreReader,
            reachability::{DbReachabilityStore, ReachabilityStoreReader, StagingReachabilityStore},
            relations::StagingRelationsStore,
            selected_chain::{SelectedChainStore, SelectedChainStoreReader},
            statuses::StatusesStoreReader,
            tips::{TipsStore, TipsStoreReader},
            utxo_diffs::UtxoDiffsStoreReader,
            virtual_state::VirtualStateStoreReader,
        },
    },
    pipeline::virtual_processor::VirtualStateProcessor,
    processes::{pruning_proof::PruningProofManager, reachability::inquirer as reachability, relations},
};
use crossbeam_channel::Receiver as CrossbeamReceiver;
use itertools::Itertools;
use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::{
    BlockHashMap, BlockHashSet, BlockLevel,
    blockhash::ORIGIN,
    blockstatus::BlockStatus::StatusHeaderOnly,
    config::Config,
    muhash::MuHashExtensions,
    pruning::{PruningPointProof, PruningPointTrustedData},
    trusted::ExternalGhostdagData,
};
use kaspa_consensusmanager::{SessionLock, SessionWriteGuard};
use kaspa_core::{debug, info, trace, warn};
use kaspa_database::prelude::{BatchDbWriter, DB, MemoryWriter, StoreResultExt};
use kaspa_muhash::MuHash;
use kaspa_utils::iter::IterExtensions;
use parking_lot::RwLockUpgradableReadGuard;
use rocksdb::WriteBatch;
use std::{
    collections::{VecDeque, hash_map::Entry::Vacant},
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Owns one pruning write phase so ordinary error returns also report the
/// interval. Drop the guard before logging to keep logging off the lock tail.
struct PruningWritePhase<'a> {
    guard: Option<SessionWriteGuard<'a>>,
    point: BlockHash,
    phase: &'static str,
    stage: &'static str,
    wait: Duration,
    acquired_at: Instant,
    held: Duration,
    max_slice: Duration,
    yield_wait: Duration,
    yields: u64,
    completed: bool,
}

impl<'a> PruningWritePhase<'a> {
    fn acquire(lock: &'a SessionLock, point: BlockHash, phase: &'static str, stage: &'static str) -> Self {
        let waiting_at = Instant::now();
        let guard = lock.blocking_write();
        let acquired_at = Instant::now();
        Self {
            guard: Some(guard),
            point,
            phase,
            stage,
            wait: acquired_at.duration_since(waiting_at),
            acquired_at,
            held: Duration::ZERO,
            max_slice: Duration::ZERO,
            yield_wait: Duration::ZERO,
            yields: 0,
            completed: false,
        }
    }

    fn close_slice(&mut self, ended_at: Instant) {
        let slice = ended_at.duration_since(self.acquired_at);
        self.held += slice;
        self.max_slice = self.max_slice.max(slice);
    }

    fn blocking_yield(&mut self) {
        let yielding_at = Instant::now();
        self.close_slice(yielding_at);
        self.guard.as_mut().expect("pruning write phase owns its guard").blocking_yield();
        self.acquired_at = Instant::now();
        self.yield_wait += self.acquired_at.duration_since(yielding_at);
        self.yields += 1;
    }

    fn complete(mut self) {
        self.completed = true;
    }
}

impl Drop for PruningWritePhase<'_> {
    fn drop(&mut self) {
        self.close_slice(Instant::now());
        drop(self.guard.take());
        info!(
            "Pruning {}: write_phase={} stage={} completed={} wait_us={} held_us={} max_slice_us={} yield_calls={} yield_us={}",
            self.point,
            self.phase,
            self.stage,
            self.completed,
            self.wait.as_micros(),
            self.held.as_micros(),
            self.max_slice.as_micros(),
            self.yields,
            self.yield_wait.as_micros(),
        );
    }
}

#[derive(Default)]
struct CourtPinReleaseStats {
    scanned: usize,
    pinned: usize,
    committed_markers: usize,
    committed_payloads: usize,
    committed_batches: usize,
}

pub enum PruningProcessingMessage {
    Exit,
    Process { sink_ghostdag_data: CompactGhostdagData },
}

/// A processor dedicated for moving the pruning point and pruning any possible data in its past
pub struct PruningProcessor {
    // Channels
    receiver: CrossbeamReceiver<PruningProcessingMessage>,

    // DB
    db: Arc<DB>,

    // Storage
    storage: Arc<ConsensusStorage>,

    // Managers and Services
    reachability_service: MTReachabilityService<DbReachabilityStore>,
    pruning_point_manager: DbPruningPointManager,
    pruning_proof_manager: Arc<PruningProofManager>,
    parents_manager: DbParentsManager,

    // kaspa-pq ADR-0022: used to capture the as-of-pruning-point overlay snapshot via the
    // same compute path the virtual processor validates with (before below-pp rows are pruned).
    virtual_processor: Arc<VirtualStateProcessor>,

    // At most one verified serving accumulator. Never persisted or reused
    // after an import epoch or cursor change.
    gc2_served: parking_lot::Mutex<Option<(u64,BlockHash,MuHash)>>,
    gc2_link_sweep: parking_lot::Mutex<crate::model::stores::gc2_ledger::LinkSweep>,
    gc2_body_sweep: parking_lot::Mutex<crate::model::stores::block_transactions::BodySweep>,

    // Pruning lock
    pruning_lock: SessionLock,

    // Config
    config: Arc<Config>,

    // Signals
    is_consensus_exiting: Arc<AtomicBool>,
}

impl Deref for PruningProcessor {
    type Target = ConsensusStorage;

    fn deref(&self) -> &Self::Target {
        &self.storage
    }
}

impl PruningProcessor {
    pub fn new(
        receiver: CrossbeamReceiver<PruningProcessingMessage>,
        db: Arc<DB>,
        storage: &Arc<ConsensusStorage>,
        services: &Arc<ConsensusServices>,
        virtual_processor: Arc<VirtualStateProcessor>,
        pruning_lock: SessionLock,
        config: Arc<Config>,
        is_consensus_exiting: Arc<AtomicBool>,
    ) -> Self {
        Self {
            receiver,
            db,
            storage: storage.clone(),
            reachability_service: services.reachability_service.clone(),
            pruning_point_manager: services.pruning_point_manager.clone(),
            pruning_proof_manager: services.pruning_proof_manager.clone(),
            parents_manager: services.parents_manager.clone(),
            virtual_processor,
            gc2_served: Default::default(),
            gc2_link_sweep: Default::default(),
            gc2_body_sweep: Default::default(),
            pruning_lock,
            config,
            is_consensus_exiting,
        }
    }

    /// G14 capacity lane: delete the RPC-only EVM index rows of a block being pruned (see
    /// [`crate::model::stores::evm::gc_pruned_block_rpc_indexes_batch`]). A read failure skips the
    /// GC for this block (the rows stay, as they did before this lane) — it never fails the prune.
    fn gc_pruned_block_evm_rpc_indexes(&self, batch: &mut WriteBatch, current: BlockHash) {
        use crate::model::stores::evm::{
            EvmHeaderStoreReader, EvmPayloadStoreReader, EvmReceiptsStoreReader, EvmRpcIndexStoresRef,
            gc_pruned_block_rpc_indexes_batch,
        };
        use kaspa_database::prelude::StoreResultExt;
        let payload = self.evm_payload_store.get(current).optional().ok().flatten();
        let receipts = self.evm_receipts_store.get(current).optional().ok().flatten();
        let evm_number = self.evm_header_store.get(current).optional().ok().flatten().map(|h| h.evm_number);
        if payload.is_none() && receipts.is_none() && evm_number.is_none() {
            return; // no EVM rows for this block (every non-EVM network / pre-activation block)
        }
        #[cfg(feature = "evm")]
        let payload_tx_hashes: Vec<kaspa_hashes::EvmH256> =
            payload.as_ref().map(|p| p.transactions.iter().map(|raw| kaspa_evm::tx::tx_hash(raw)).collect()).unwrap_or_default();
        #[cfg(not(feature = "evm"))]
        let payload_tx_hashes: Vec<kaspa_hashes::EvmH256> = {
            let _ = &payload; // raw-tx rows are written only by an `evm` build
            Vec::new()
        };
        let stores = EvmRpcIndexStoresRef {
            raw_tx: &self.evm_raw_tx_store,
            tx_lookup: &self.evm_tx_index_store,
            block_hash_map: &self.evm_block_hash_map_store,
            numbers: &self.evm_number_store,
            logs: &self.evm_log_index_store,
        };
        if let Err(e) = gc_pruned_block_rpc_indexes_batch(
            batch,
            current,
            &payload_tx_hashes,
            receipts.as_ref(),
            evm_number,
            &stores,
            |b| self.evm_payload_store.has(b).unwrap_or(true),
            |b| self.evm_receipts_store.has(b).unwrap_or(true),
        ) {
            warn!("G14: EVM RPC index GC skipped for pruned block {current}: {e}");
        }
    }

    pub(crate) fn gc2_link_storage(&self) -> serde_json::Value {
        if self.config.is_archival { return serde_json::Value::Null; }
        let sweep = *self.gc2_link_sweep.lock();
        serde_json::json!({"scanComplete":sweep.complete && sweep.hold.is_none(),
            "historyRead":sweep.hold.map(|h|h.as_str()),"historyResume":sweep.hold.map(|h|h.resume_key()),
            "convertedThisInstance":sweep.rewritten,
            "logicalBytesSavedThisInstance":sweep.saved})
    }

    pub(crate) fn gc2_body_storage(&self) -> serde_json::Value {
        if self.config.is_archival { return serde_json::Value::Null; }
        let sweep = *self.gc2_body_sweep.lock();
        serde_json::json!({"scanComplete":sweep.complete && sweep.hold.is_none(),
            "historyRead":sweep.hold.map(|h|h.as_str()),"historyResume":sweep.hold.map(|h|h.resume_key()),
            "completedPassesThisInstance":sweep.passes,"convertedThisInstance":sweep.rewritten,
            "logicalBytesSavedThisInstance":sweep.saved})
    }

    fn collect_public_prefix_page(&self) -> kaspa_database::prelude::StoreResult<usize> {
        if !self.config.is_archival && self.config.retention_period_days.is_none()
            && self.config.params.isolated_gc2_profile().is_some()
        {
            return self.virtual_processor.gc_confirmed_prefix_history_v1();
        }
        self.virtual_processor.gc_expired_prefix_history()
    }

    pub fn worker(self: &Arc<Self>) {
        // Retry a previously authorized interrupted move even when no
        // further blocks arrive. Only a Process message can select a new point.
        let mut recovered = false;
        let mut relay_cursor = None;
        let idle_gc_interval = Duration::from_secs(60);
        let mut gc_ticks = crossbeam_channel::after(idle_gc_interval);
        loop {
            let sink_ghostdag_data = crossbeam_channel::select! {
                recv(self.receiver) -> message => match message {
                    Ok(PruningProcessingMessage::Process { sink_ghostdag_data }) => sink_ghostdag_data,
                    Ok(PruningProcessingMessage::Exit) | Err(_) => break,
                },
                recv(gc_ticks) -> _ => {
                    let mut interval = idle_gc_interval;
                    // Reader leases also exist on archival and idle nodes.
                    // Their expiry never authorizes a persistent deletion.
                    self.virtual_processor.gc2_expire_reader_paths_v1();
                    if !recovered && !self.is_consensus_exiting.load(Ordering::Relaxed)
                        && self.pruning_meta_stores.try_read().is_some_and(|m| !m.is_in_transitional_ibd_state())
                    {
                        recovered = self.recover_pruning_workflows_if_needed();
                    }
                    if recovered && !self.config.is_archival && !self.is_consensus_exiting.load(Ordering::Relaxed) {
                        if self.config.params.isolated_gc2_profile().is_some() {
                            // Single local writer, no observer lock across native history reads.
                            let mut bodies = *self.gc2_body_sweep.lock();
                            // Revisit raw appends that could not reserve compression at
                            // write time. begin_page keeps an unfinished pass moving.
                            {
                                match self.virtual_processor.compact_gc2_body_page(&mut bodies, idle_gc_interval) {
                                    Ok(()) => {
                                        bodies.hold = None;
                                        *self.gc2_body_sweep.lock() = bodies;
                                        if !bodies.complete { interval = Duration::from_secs(1); }
                                    }
                                    Err(error) => {
                                        self.gc2_body_sweep.lock().hold = Some(VirtualStateProcessor::history_read_kind_v1(&error));
                                        warn!("GC2 body storage migration deferred: {error}");
                                    }
                                }
                            }
                            let mut scan = *self.gc2_link_sweep.lock();
                            {
                                match self.virtual_processor.compact_gc2_link_page(&mut scan) {
                                    Ok(()) => {
                                        scan.hold = None;
                                        *self.gc2_link_sweep.lock() = scan;
                                        if !scan.complete { interval = Duration::from_secs(1); }
                                    }
                                    Err(error) => {
                                        self.gc2_link_sweep.lock().hold = Some(VirtualStateProcessor::history_read_kind_v1(&error));
                                        warn!("GC2 accepted-link storage migration deferred: {error}");
                                    }
                                }
                            }
                        }
                        match self.virtual_processor.gc_expired_relay_page_v2(&mut relay_cursor) {
                            Ok(true) => interval = Duration::from_secs(1),
                            Ok(false) => {}
                            Err(error) => warn!("PALW relay custody retirement deferred: {error}"),
                        }
                        match self.collect_public_prefix_page() {
                            Ok(rows) if rows == VirtualStateProcessor::PREFIX_GC_BATCH => {
                                // Yield to block processing between bounded commits. Recheck the
                                // checkpoint and import guards on every pass through the backlog.
                                interval = Duration::from_secs(1);
                            }
                            Ok(_) => {}
                            Err(error) => warn!("Periodic PALW pruning deferred: {error}"),
                        }
                    }
                    gc_ticks = crossbeam_channel::after(interval);
                    continue;
                }
            };
            if !recovered && !self.recover_pruning_workflows_if_needed() {
                // Recovery could fail for several reasons:
                // (a) Consensus has exited while it was undergoing
                // (b) Consensus is in a transitional state
                // (c) Consensus is no longer in a transitional state per-se but has yet to catch up on sufficient block data
                // For (a), the best course of measure is to exit the loop
                // For (b)+(c), it is to attempt it again
                // Continuing the loop satisfies both since if consensus exited the next iteration of the loop will exit as well
                continue;
            }
            recovered = self.advance_pruning_point_if_possible(sink_ghostdag_data);
        }
    }

    pub(crate) fn recover_pruning_workflows_if_needed(&self) -> bool {
        // returns true if recovery was completed successfully or was not needed
        let pruning_point_read = self.pruning_point_store.read();
        let pruning_meta_read = self.pruning_meta_stores.read();
        if pruning_meta_read.is_in_transitional_ibd_state() {
            return false;
        }
        let read = || -> kaspa_database::prelude::StoreResult<_> {
            Ok((pruning_point_read.pruning_point()?, pruning_point_read.retention_checkpoint()?,
                pruning_point_read.retention_period_root()?, pruning_meta_read.utxoset_position()?))
        };
        let (pruning_point, retention_checkpoint, retention_period_root, pruning_utxoset_position) = match read() {
            Ok(values) => values,
            Err(error) => {
                warn!("Pruning recovery held on missing or unreadable progress: {error}");
                return false;
            }
        };
        drop(pruning_point_read);
        drop(pruning_meta_read);

        // A lost acknowledgement may leave the new point readable before
        // its WAL is durable. Never advance the serving set or delete the
        // old history on the strength of that read alone.
        if (pruning_utxoset_position != pruning_point || retention_checkpoint != retention_period_root)
            && let Err(error) = self.db.flush_wal(true)
        {
            warn!("Waiting for durable pruning move at {pruning_point}: {error}");
            return false;
        }

        debug!(
            "[PRUNING PROCESSOR] recovery check: current pruning point: {}, retention checkpoint: {:?}, pruning utxoset position: {:?}",
            pruning_point, retention_checkpoint, pruning_utxoset_position
        );

        // This indicates the node crashed during a former pruning point move and we need to recover
        if pruning_utxoset_position != pruning_point {
            info!("Recovering pruning utxo-set from {} to the pruning point {}", pruning_utxoset_position, pruning_point);
            if !self.advance_pruning_utxoset(pruning_utxoset_position, pruning_point) {
                info!("Interrupted while advancing the pruning point UTXO set: Process is exiting");
                return false;
            }
        }
        // The following two checks are implicitly checked in advance_pruning_utxoset, and hence can theoretically
        // be skipped if that function was called. As these checks are cheap, we  perform them regardless
        // as to not complicate the logic.

        // If the latest pruning point is the result of an IBD catchup, it is guaranteed that the headers selected tip
        // is pruning_depth on top of it
        // but crucially it is not guaranteed *virtual* is of sufficient depth above it
        // internally the pruning process checks this process for virtual and fails otherwise
        // for this reason, pruning is held until virtual has advanced enough.
        if !self.confirm_pruning_depth_below_virtual(pruning_point) {
            return false;
        }
        let pruning_meta_read = self.pruning_meta_stores.read();

        // A damaged completion marker cannot authorize resuming deletion.
        let ready = pruning_meta_read.try_is_anticone_fully_synced().and_then(|synced| {
            if synced { pruning_meta_read.try_pruning_utxoset_stable_flag() } else { Ok(false) }
        });
        match ready {
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) => {
                warn!("Pruning recovery deferred reading import completion at {pruning_point}: {error}");
                return false;
            }
        }

        drop(pruning_meta_read);
        trace!(
            "retention_checkpoint: {:?} | retention_period_root: {} | pruning_point: {}",
            retention_checkpoint, retention_period_root, pruning_point
        );

        // Archival nodes keep their retention root when the pruning point moves. A crash
        // before snapshot publication still leaves the new point unservable on restart.
        let delete_pending = retention_checkpoint != retention_period_root;
        let recover_palw_snapshot = match self.virtual_processor.palw_pruning_snapshot_missing_at_v1(pruning_point) {
            Ok(missing) => missing,
            Err(why) => {
                warn!("Pruning recovery deferred reading snapshot identity at {pruning_point}: {why}");
                return false;
            }
        };
        // A time-based retention window can leave both retention markers unchanged
        // across a point move. Complete an interrupted EVM anchor in that case too.
        if !delete_pending
            && !self.config.is_archival
            && pruning_point != self.config.genesis.hash
            && let Err(why) = self.ensure_pp_evm_anchor(pruning_point)
        {
            warn!("Pruning recovery deferred at {pruning_point}: {why}");
            return false;
        }
        if delete_pending || recover_palw_snapshot {
            return self.capture_and_prune(pruning_point, delete_pending.then_some(retention_period_root));
        }
        if let Err(why) = self.check_gc2_serving_before_gc(pruning_point) {
            warn!("Deferred GC2 serving recovery at {pruning_point}: {why}");
            return false;
        }
        true
    }

    fn capture_and_prune(&self, point: BlockHash, retention_root: Option<BlockHash>) -> bool {
        match self.virtual_processor.with_pruning_snapshots_before_delete_while_v1(
            point,
            || !self.is_consensus_exiting.load(Ordering::Relaxed),
            || {
                self.check_gc2_serving_before_gc(point).map_err(|e| e.to_string())?;
                retention_root.map_or(Ok(()), |root| self.prune(point, root))
            },
        ) {
            Ok(Ok(())) => true,
            Ok(Err(why)) => {
                warn!("Pruning deferred at {point}: {why}");
                false
            }
            Err(why) => {
                warn!("Pruning deferred before snapshot readiness at {point}: {why}");
                false
            }
        }
    }

    fn advance_pruning_point_if_possible(&self, sink_ghostdag_data: CompactGhostdagData) -> bool {
        let pruning_point_read = self.pruning_point_store.upgradable_read();
        let (current_pruning_point, current_index) = match pruning_point_read.pruning_point_and_index() {
            Ok(pair) => pair,
            Err(error) => { warn!("Pruning point read deferred: {error}"); return false; }
        };
        let new_pruning_points = self.pruning_point_manager.next_pruning_points(sink_ghostdag_data, current_pruning_point);

        if let Some(new_pruning_point) = new_pruning_points.last().copied() {
            // **Unit D, site 3: the safe frontier is a pruning CEILING.**
            //
            // Everything at or below the frontier is resolved and travels summarized in the state
            // carriage; everything above it may still be EVIDENCE — an unresolved claim's history,
            // an open court's committed roots. Pruning those would make a live dispute
            // unadjudicable by deletion, which is a way to win a court case that no rule mentions.
            // The gate reads the same frontier the fork-choice authority orders by, so pruning
            // cannot advance past what selection still considers unsettled.
            //
            // Trivially true (and skipped) on every network with no V2 bundle.
            if !self.virtual_processor.palw_pruning_point_allowed_v2(new_pruning_point) {
                info!(
                    "Pruning point retained at {current_pruning_point} after PALW deferred candidate {new_pruning_point}"
                );
                return true;
            }
            if self.config.params.isolated_gc2_profile().is_some()
                && let Err(why) = self.serving_span(current_pruning_point, new_pruning_point)
            {
                info!("GC2 pruning deferred before point movement: {why}");
                return true;
            }
            let retention_period_root = match pruning_point_read.retention_period_root() {
                Ok(root) => root,
                Err(error) => { warn!("Retention root read deferred: {error}"); return false; }
            };
            let Some(new_pp_index) = current_index.checked_add(new_pruning_points.len() as u64) else {
                warn!("Cannot advance exhausted pruning point index");
                return false;
            };
            let mut batch = WriteBatch::default();
            let mut pruning_point_write = RwLockUpgradableReadGuard::upgrade(pruning_point_read);
            let history = self.past_pruning_points_store.clone_with_new_cache(kaspa_database::prelude::CachePolicy::Empty);
            for (i, past_pp) in new_pruning_points.iter().copied().enumerate() {
                if let Err(error) = history.insert_batch(&mut batch, current_index + i as u64 + 1, past_pp) {
                    warn!("Pruning point sample deferred: {error}");
                    return false;
                }
            }

            // For archival nodes, keep the retention root in place
            let adjusted_retention_period_root = if self.config.is_archival {
                retention_period_root
            } else {
                let requested = self.advance_retention_period_root(retention_period_root, new_pruning_point);
                // Only the physical retention target is local. The selected
                // pruning point and proof progress independently of replay.
                let physical = self.gc2_retention_root(retention_period_root, requested).unwrap_or_else(|why| {
                    warn!("GC2 retention held at {retention_period_root}: {why}");
                    retention_period_root
                });
                physical
            };

            if let Err(error) = pruning_point_write.commit_move(
                &mut batch, new_pruning_point, new_pp_index, (!self.config.is_archival).then_some(adjusted_retention_period_root),
                |batch| {
                    let mut options = rocksdb::WriteOptions::default();
                    options.set_sync(true);
                    self.db.write_opt(batch, &options)?;
                    Ok(())
                },
            ) {
                warn!("Pruning point write deferred, rechecking durable move before GC: {error}");
                return false;
            }
            drop(pruning_point_write);

            trace!("New Pruning Point: {} | New Retention Period Root: {}", new_pruning_point, adjusted_retention_period_root);

            // Inform the user
            info!("Periodic pruning point movement: advancing from {} to {}", current_pruning_point, new_pruning_point);

            // Advance the pruning point utxoset to the state of the new pruning point using chain-block UTXO diffs
            if !self.advance_pruning_utxoset(current_pruning_point, new_pruning_point) {
                info!("Interrupted while advancing the pruning point UTXO set: Process is exiting");
                return false;
            }
            info!("Updated the pruning point UTXO set");

            // Both normal advancement and cold recovery require exact servable
            // snapshots before the first below-point row may be removed.
            return self.capture_and_prune(new_pruning_point, Some(adjusted_retention_period_root));
        }
        true
    }

    fn advance_pruning_utxoset(&self, utxoset_position: BlockHash, new_pruning_point: BlockHash) -> bool {
        // If the latest pruning point is the result of an IBD catchup, it is guaranteed that the headers selected tip
        // is pruning_depth on top of it
        // but crucially it is not guaranteed *virtual* is of sufficient depth above it
        // internally the pruning process checks this process for virtual and fails otherwise
        // for this reason, pruning is held until virtual has advanced enough.
        if !self.confirm_pruning_depth_below_virtual(new_pruning_point) {
            return false;
        }

        if self.config.params.isolated_gc2_profile().is_some() {
            return match self.advance_gc2_serving(utxoset_position,new_pruning_point) {
                Ok(()) => true,
                Err(why) => {
                    warn!("GC2 serving UTXO progress held at a verified edge: {why}");
                    false
                }
            };
        }

        for chain_block in self.reachability_service.forward_chain_iterator(utxoset_position, new_pruning_point, true).skip(1) {
            if self.is_consensus_exiting.load(Ordering::Relaxed) {
                return false;
            }
            // halt pruning if an unstable IBD state was initiated in the midst of it
            let pruning_meta_read = self.pruning_meta_stores.upgradable_read();

            if pruning_meta_read.is_in_transitional_ibd_state() {
                return false;
            }
            let mut pruning_meta_write = RwLockUpgradableReadGuard::upgrade(pruning_meta_read);

            let utxo_diff = self.utxo_diffs_store.get(chain_block).expect("chain blocks have utxo state");
            let mut batch = WriteBatch::default();
            pruning_meta_write.utxo_set.write_diff_batch(&mut batch, utxo_diff.as_ref()).unwrap();
            pruning_meta_write.set_utxoset_position(&mut batch, chain_block).unwrap();
            self.db.write(batch).unwrap();
            drop(pruning_meta_write);
        }

        if self.config.enable_sanity_checks {
            info!("Performing a sanity check that the new UTXO set has the expected UTXO commitment");
            self.assert_utxo_commitment(new_pruning_point);
        }
        true
    }

    /// Recent history with retired per-block snapshots needs a verified EVM anchor
    /// before the diffs used to reconstruct it can be deleted.
    #[cfg(feature = "evm")]
    fn ensure_pp_evm_anchor(&self, point: BlockHash) -> Result<(), String> {
        use crate::model::stores::evm::{
            DbEvmStateCheckpointStore, EvmCodeStoreReader, EvmHeaderStoreReader, EvmStateCheckpointStoreReader,
            EvmStateDiffStoreReader, EvmStateStoreReader,
        };
        let retired = self.config.evm_retire_206 && self.config.evm_flat_authoritative && self.config.evm_shadow_state_backend;
        if !retired
            || !self.config.evm_history_mode.writes_state_history()
            || self.config.evm_history_mode.retains_state_history_past_pruning()
        {
            return Ok(());
        }
        let l1 = self.headers_store.get_header(point).map_err(|e| format!("EVM anchor L1 header: {e}"))?;
        if !self.config.is_evm_active(l1.daa_score) {
            return Ok(());
        }
        let header = self.evm_header_store.get(point).map_err(|e| format!("EVM anchor header: {e}"))?;
        if l1.evm_commitment_root != header.commitment_root() {
            return Err("EVM header differs from pruning point commitment".into());
        }
        // A failed batch must never authorize a retry through a staged cache entry.
        let anchors = DbEvmStateCheckpointStore::new(self.db.clone(), kaspa_database::prelude::CachePolicy::Empty);
        let verify = |snapshot: &kaspa_consensus_core::evm::EvmStateSnapshot| {
            let db = kaspa_evm::snapshot::seed_cachedb(snapshot).map_err(|e| format!("EVM anchor decoding: {e}"))?;
            if kaspa_hashes::EvmH256::from_bytes(kaspa_evm::state::state_root(&db).0) != header.state_root {
                return Err("EVM anchor differs from the committed state root".to_string());
            }
            Ok(())
        };
        if let Some(checkpoint) = anchors.get(point).map_err(|e| format!("reading EVM anchor: {e}"))? {
            if checkpoint.block != point || checkpoint.evm_number != header.evm_number || checkpoint.state_root != header.state_root {
                return Err("EVM checkpoint identity differs from the pruning point".into());
            }
            return verify(&checkpoint.decode_snapshot().map_err(|e| format!("EVM checkpoint: {e}"))?);
        }
        let snapshot = if let Some(snapshot) = self.evm_state_store.get(point).optional().map_err(|e| format!("EVM snapshot: {e}"))? {
            verify(&snapshot)?;
            snapshot
        } else {
            let (seed, diffs) = crate::processes::evm::gather_reconstruction_inputs(
                point,
                |b| anchors.get(b),
                |b| self.evm_state_diff_store.get(b),
                |b| self.headers_store.get_compact_header_data(b).map(|c| !self.config.is_evm_active(c.daa_score)),
            )
            .map_err(|e| format!("EVM anchor inputs: {e}"))?;
            kaspa_evm::reconstruct::reconstruct_evm_state(
                &seed,
                &diffs,
                |h| self.evm_code_store.get(*h).ok().flatten(),
                header.state_root,
            )
            .map_err(|e| format!("EVM anchor verification: {e}"))?
        };
        let checkpoint =
            kaspa_consensus_core::evm::EvmStateCheckpointV1::build(point, header.evm_number, header.state_root, &snapshot);
        let mut batch = WriteBatch::default();
        anchors.insert_batch(&mut batch, point, checkpoint).map_err(|e| format!("stage EVM anchor: {e}"))?;
        self.db.write(batch).map_err(|e| format!("persist EVM anchor: {e}"))?;
        info!("Materialized verified EVM pruning anchor {point}");
        Ok(())
    }

    #[cfg(not(feature = "evm"))]
    fn ensure_pp_evm_anchor(&self, _point: BlockHash) -> Result<(), String> {
        Ok(())
    }

    // PR-9.5e: `pruning_point` is a block hash (BlockHash) despite the fn name; the
    // utxo_commitment read below is a 64-byte Hash64 (the MuHash accumulator commitment).
    fn assert_utxo_commitment(&self, pruning_point: BlockHash) {
        info!("Verifying the new pruning point UTXO commitment (sanity test)");
        let header = self.headers_store.get_header(pruning_point).unwrap();
        let commitment = header.utxo_commitment;
        let mut multiset = MuHash::new_with_scheme(self.config.params.utxo_commitment_scheme_at(header.daa_score));
        let pruning_meta_read = self.pruning_meta_stores.read();
        for (outpoint, entry) in pruning_meta_read.utxo_set.iterator().map(|r| r.unwrap()) {
            multiset.add_utxo(&outpoint, &entry);
        }
        assert_eq!(multiset.finalize(), commitment, "Updated pruning point utxo set does not match the header utxo commitment");
        info!("Pruning point UTXO commitment was verified correctly (sanity test)");
    }

    fn court_evm_pins(&self, point: BlockHash) -> Result<BlockHashSet, String> {
        let mut pins = BlockHashSet::default();
        if self.config.palw_winner_court_clock.is_none() { return Ok(pins); }
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.palw_consensus_mode else {
            return Ok(pins);
        };
        let store = self.palw_state_v2_store.read().clone();
        for (stage, snapshot) in [("snapshot", Some(point)), ("tip", None)] {
            let started = Instant::now();
            let result = store.collect_court_pins(&bundle.state, snapshot, &mut pins);
            if let Err(kaspa_database::prelude::StoreError::LocalResourceUnavailable(_)) = &result {
                // Keep the verified pins, not two complete states. Snapshot is
                // first, so this can either finish tip early or release snapshot.
                let other = snapshot.is_none().then_some(point);
                if store.release_resident_court_pins(other, &mut pins).map_err(|e| format!("Court pin peer row: {e}"))? {
                    info!("Court pin {stage} at {point}: released exclusive opposite row, retrying once");
                    let hit = store.collect_court_pins(&bundle.state, snapshot, &mut pins)
                        .map_err(|e| format!("Court pin {stage} retry after {} ms: {e}", started.elapsed().as_millis()))?;
                    info!("Court pin {stage} retry at {point}: resident={hit}, union={}, elapsed_ms={}", pins.len(), started.elapsed().as_millis());
                    return Ok(pins);
                }
            }
            let hit = result.map_err(|e| format!("Court pin {stage} after {} ms: {e}", started.elapsed().as_millis()))?;
            info!("Court pin {stage} at {point}: resident={hit}, union={}, elapsed_ms={}", pins.len(), started.elapsed().as_millis());
        }
        Ok(pins)
    }

    fn release_court_evm_pins(&self, pins: &BlockHashSet, stats: &mut CourtPinReleaseStats) -> Result<(), String> {
        use crate::model::stores::block_transactions::BlockTransactionsStoreReader;
        let prefix = [kaspa_database::registry::DatabaseStorePrefixes::Qf1RetainedEvmPayload as u8];
        for row in self.db.iterator(rocksdb::IteratorMode::From(&prefix, rocksdb::Direction::Forward)) {
            let (key, _) = row.map_err(|e| e.to_string())?;
            let Some(suffix) = key.strip_prefix(prefix.as_slice()) else { break };
            stats.scanned += 1;
            let hash = BlockHash::try_from_slice(suffix).map_err(|_| "invalid Court payload pin")?;
            if pins.contains(&hash) {
                stats.pinned += 1;
                continue;
            }
            let mut batch = WriteBatch::default();
            let delete_payload = !self.block_transactions_store.has(hash).map_err(|e| e.to_string())?;
            if delete_payload {
                self.evm_payload_store.delete_batch(&mut batch, hash).map_err(|e| e.to_string())?;
            }
            batch.delete(key);
            self.db.write(batch).map_err(|e| e.to_string())?;
            stats.committed_markers += 1;
            stats.committed_payloads += usize::from(delete_payload);
            stats.committed_batches += 1;
        }
        Ok(())
    }

    fn prune(&self, new_pruning_point: BlockHash, retention_period_root: BlockHash) -> Result<(), String> {
        if self.config.is_archival {
            warn!("The node is configured as an archival node -- avoiding data pruning. Note this might lead to heavy disk usage.");
            return Ok(());
        }

        // BEFORE deleting anything below the new pruning point, make sure the
        // pruning point itself keeps a servable EVM state anchor — the sub-pp
        // diffs/checkpoints this materialization reads are exactly what the GC
        // below is about to delete.
        self.ensure_pp_evm_anchor(new_pruning_point)?;

        // Recovery can arrive here with a pending deletion written by an
        // older binary or an import. Check before the first destructive batch,
        // not only when scheduling normal retention above.
        let requested_root = retention_period_root;
        let mut repeat_gc2_cut = false;
        let retention_period_root = if self.config.params.isolated_gc2_profile().is_some() {
            let completed = self.pruning_point_store.read().retention_checkpoint().map_err(|e| format!("retention checkpoint: {e}"))?;
            match self.gc2_retention_root(completed, requested_root) {
                Ok(root) => {
                    repeat_gc2_cut = root == completed;
                    root
                }
                Err(why) if completed == requested_root => {
                    // No pending deletion. Leave the current checkpoint and
                    // the separate idle material collector operational.
                    warn!("GC2 body collection held at {completed}: {why}");
                    return Ok(());
                }
                Err(why) => return Err(why),
            }
        } else {
            requested_root
        };

        // For an exact bootstrap import the predecessor anticone may be
        // outside the origin's future. It remains an input to ordinary replay
        // even when a newer pruning point has a different anticone.
        // At a completed physical cut a newer logical point still needs
        // its material sweep and tip cleanup. Its newer proof window cannot
        // authorize rewriting any of the retained GHOSTDAG rows.
        let preserve_history = repeat_gc2_cut || self.config.params.isolated_gc2_profile().is_some_and(|p| {
            retention_period_root == p.manifest().bootstrap.block && retention_period_root != self.config.genesis.hash
        });

        info!("Header and Block pruning: preparing proof and anticone data...");

        let proof = self.pruning_proof_manager.try_get_pruning_point_proof().map_err(|e| format!("pruning proof: {e}"))?;
        let data =
            self.pruning_proof_manager.get_pruning_point_anticone_and_trusted_data().map_err(|e| format!("pruning anticone: {e}"))?;

        let genesis = self.past_pruning_points_store.get(0).unwrap();

        assert_eq!(new_pruning_point, proof[0].last().unwrap().hash);
        assert_eq!(new_pruning_point, data.anticone[0]);
        assert_eq!(genesis, self.config.genesis.hash);
        assert_eq!(genesis, proof.last().unwrap().last().unwrap().hash);

        // We keep full data for pruning point and its anticone, relations for DAA/GD
        // windows and pruning proof, and only headers for past pruning points
        let keep_blocks: BlockHashSet = data.anticone.iter().copied().collect();
        let mut keep_relations: BlockHashMap<BlockLevel> = std::iter::empty()
            .chain(data.anticone.iter().copied())
            .chain(data.daa_window_blocks.iter().map(|th| th.header.hash))
            .chain(data.ghostdag_blocks.iter().map(|gd| gd.hash))
            .chain(proof[0].iter().map(|h| h.hash))
            .map(|h| (h, 0)) // Mark block level 0 for all the above. Note that below we add the remaining levels
            .collect();
        let keep_headers: BlockHashSet = self.past_pruning_points();

        info!("Header and Block pruning: waiting for consensus write permissions...");

        let mut initial = PruningWritePhase::acquire(&self.pruning_lock, new_pruning_point, "initial", "court-pins");
        let mut court_cut = self.court_cut(new_pruning_point)?;
        let mut court_evm_pins = self.court_evm_pins(new_pruning_point)?;
        let mut legacy_inventory = self.virtual_processor.qf1_legacy.lock();
        let mut legacy_pins = self.legacy_court_pins(new_pruning_point, &mut legacy_inventory)?;
        court_evm_pins.extend(legacy_pins.iter().copied());
        if court_cut != self.court_cut(new_pruning_point)? { return Err("Court view changed during pin audit".into()); }
        if court_cut.is_some() {
            legacy_inventory.sweep(&self.db,&legacy_pins).map_err(|e|format!("legacy Court collection: {e}"))?;
        }
        initial.stage = "court-marker-release";
        let release_started = Instant::now();
        let mut release_stats = CourtPinReleaseStats::default();
        let release = self.release_court_evm_pins(&court_evm_pins, &mut release_stats);
        drop(legacy_inventory);
        let release_elapsed = release_started.elapsed();
        info!(
            "Pruning {new_pruning_point}: pin_release_ms={} complete={} scanned={} pinned={} committed_markers={} committed_payload_deletes={} committed_batches={}",
            release_elapsed.as_millis(),
            release.is_ok(),
            release_stats.scanned,
            release_stats.pinned,
            release_stats.committed_markers,
            release_stats.committed_payloads,
            release_stats.committed_batches,
        );
        release.map_err(|e| format!("Court pin release after {} ms: {e}", release_elapsed.as_millis()))?;

        initial.stage = "ghostdag-cleanup";
        info!("Starting Header and Block pruning...");
        let ghostdag_started = Instant::now();

        let (ghostdag_updates, write_started) = {
            let mut counter = 0;
            let mut batch = WriteBatch::default();
            // At this point keep_relations only holds level-0 relations which is the correct filtering criteria for primary GHOSTDAG
            // Resolve every fallible ancestry query before staging the first
            // cache mutation. A read failure must leave the old view intact.
            let mut retained = BlockHashSet::default();
            if !preserve_history && self.config.params.isolated_gc2_profile().is_some() {
                for kept in keep_relations.keys().copied() {
                    if self.ghostdag_store.get_data(kept).optional().map_err(|e| format!("GC2 GHOSTDAG read: {e}"))?.is_some()
                        && self.reachability_service.try_is_dag_ancestor_of(retention_period_root, kept)
                            .map_err(|e| format!("GC2 retained GHOSTDAG ancestry: {e:?}"))?
                    {
                        retained.insert(kept);
                    }
                }
            }
            for kept in keep_relations.keys().copied().filter(|h| !preserve_history && !retained.contains(h)) {
                let Some(ghostdag) = self.ghostdag_store.get_data(kept).optional().unwrap() else {
                    continue;
                };
                if ghostdag.unordered_mergeset().any(|h| !keep_relations.contains_key(&h)) {
                    let mut mutable_ghostdag: ExternalGhostdagData = ghostdag.as_ref().into();
                    mutable_ghostdag.mergeset_blues.retain(|h| keep_relations.contains_key(h));
                    mutable_ghostdag.mergeset_reds.retain(|h| keep_relations.contains_key(h));
                    mutable_ghostdag.blues_anticone_sizes.retain(|k, _| keep_relations.contains_key(k));
                    if !keep_relations.contains_key(&mutable_ghostdag.selected_parent) {
                        mutable_ghostdag.selected_parent = ORIGIN;
                    }
                    counter += 1;
                    self.ghostdag_store.update_batch(&mut batch, kept, &Arc::new(mutable_ghostdag.into())).unwrap();
                }
            }
            let write_started = Instant::now();
            self.db.write(batch).unwrap();
            (counter, write_started)
        };
        let ghostdag_finished = Instant::now();

        // No need to hold the prune guard while we continue populating keep_relations.
        initial.complete();
        info!(
            "Pruning {new_pruning_point}: ghostdag_cleanup_us={} scanned={} updated={ghostdag_updates} ghostdag_scan_us={} ghostdag_write_us={}",
            ghostdag_finished.duration_since(ghostdag_started).as_micros(),
            keep_relations.len(),
            write_started.duration_since(ghostdag_started).as_micros(),
            ghostdag_finished.duration_since(write_started).as_micros(),
        );

        // Add additional levels only after filtering GHOSTDAG data via level 0
        for (level, level_proof) in proof.iter().enumerate().skip(1) {
            let level = level as BlockLevel;
            // We obtain the headers of the pruning point anticone (including the pruning point)
            // in order to mark all parents of anticone roots at level as not-to-be-deleted.
            // This optimizes multi-level parent validation (see ParentsManager)
            // by avoiding the deletion of high-level parents which might still be needed for future
            // header validation (avoiding the need for reference blocks; see therein).
            //
            // Notes:
            //
            // 1. Normally, such blocks would be part of the proof for this level, but here we address the rare case
            //    where there are a few such parallel blocks (since the proof only contains the past of the pruning point's
            //    selected-tip-at-level)
            // 2. We refer to the pp anticone as roots even though technically it might contain blocks which are not a pure
            //    antichain (i.e., some of them are in the past of others). These blocks only add redundant info which would
            //    be included anyway.
            let roots_parents_at_level = data
                .anticone
                .iter()
                .copied()
                .map(|hash| self.headers_store.get_header_with_block_level(hash).expect("pruning point anticone is not pruned"))
                .filter(|root| level > root.block_level) // If the root itself is at level, there's no need for its level-parents
                .flat_map(|root| self.parents_manager.parents_at_level(&root.header, level).iter().copied().collect_vec());
            for hash in level_proof.iter().map(|header| header.hash).chain(roots_parents_at_level) {
                if let Vacant(e) = keep_relations.entry(hash) {
                    // This hash was not added by any lower level -- mark it as affiliated with proof level `level`
                    e.insert(level);
                }
            }
        }

        let mut traversal = PruningWritePhase::acquire(&self.pruning_lock, new_pruning_point, "traversal", "tips-and-chain-index");
        self.refresh_court_pins(new_pruning_point,&mut court_cut,&mut legacy_pins,&mut court_evm_pins)?;
        let mut reachability_read = self.reachability_store.upgradable_read();

        {
            // Start with a batch for pruning body tips and selected chain stores
            let mut batch = WriteBatch::default();

            // Prune tips which can no longer be merged by virtual.
            // By the prunality proof, any tip which isn't in future(pruning_point) will never be merged
            // by virtual and hence can be safely deleted
            let mut tips_write = self.body_tips_store.write();
            let pruned_tips = tips_write
                .get()
                .unwrap()
                .read()
                .iter()
                .copied()
                .filter(|&h| !reachability_read.try_is_dag_ancestor_of(new_pruning_point, h).unwrap())
                .collect_vec();
            tips_write.prune_tips_with_writer(BatchDbWriter::new(&mut batch), &pruned_tips).unwrap();
            if !pruned_tips.is_empty() {
                info!(
                    "Header and Block pruning: pruned {} tips: {}...{}",
                    pruned_tips.len(),
                    pruned_tips.iter().take(5.min(pruned_tips.len().div_ceil(2))).reusable_format(", "),
                    pruned_tips.iter().rev().take(5.min(pruned_tips.len() / 2)).reusable_format(", ")
                )
            }

            // Prune the selected chain index below the pruning point
            let mut selected_chain_write = self.selected_chain_store.write();
            // Temp — bug fix upgrade logic: the prev wrong logic might have pruned the new retention period root from the selected chain store,
            //                               hence we verify its existence first and only then proceed.
            // TODO (in upcoming versions): remove this temp condition
            if retention_period_root == new_pruning_point
                || selected_chain_write.get_by_hash(retention_period_root).optional().unwrap().is_some()
            {
                selected_chain_write.prune_below_point(BatchDbWriter::new(&mut batch), retention_period_root).unwrap();
            }

            // Flush the batch to the DB
            self.db.write(batch).unwrap();

            // Calling the drops explicitly after the batch is written in order to avoid possible errors.
            drop(selected_chain_write);
            drop(tips_write);
        }

        // Now we traverse the anti-future of the new pruning point starting from origin and going up.
        // The most efficient way to traverse the entire DAG from the bottom-up is via the reachability tree
        info!(
            "Pruning {new_pruning_point}: traversal_setup_us={}",
            traversal.acquired_at.elapsed().as_micros()
        );
        traversal.stage = "dag-rows";
        let mut queue = if preserve_history {
            VecDeque::new()
        } else {
            VecDeque::<BlockHash>::from_iter(reachability_read.get_children(ORIGIN).unwrap().iter().copied())
        };
        let (mut counter, mut traversed) = (0, 0);
        #[cfg(test)]
        let observer = self.virtual_processor.pruning_traversal_for_test.get();
        #[cfg(test)]
        if let Some(observer) = observer {
            // Count once under the worker's existing reachability guard, in opted-in tests only.
            let reachable_rows = reachability_read.count().expect("count this pruning pass's reachable rows") as u64;
            let now = Instant::now();
            *observer.lock().unwrap() = Some(crate::pipeline::pruning_test_progress::Traversal {
                target: (new_pruning_point, retention_period_root),
                reachable_rows,
                visited: 0,
                started_at: now,
                continuously_active_since: now,
                changed_at: now,
            });
        }
        info!("Header and Block pruning: starting traversal from: {} (genesis: {})", queue.iter().reusable_format(", "), genesis);
        while let Some(current) = queue.pop_front() {
            if reachability_read.try_is_dag_ancestor_of(retention_period_root, current).unwrap() {
                continue;
            }
            traversed += 1;
            // Obtain the tree children of `current` and push them to the queue before possibly being deleted below
            queue.extend(reachability_read.get_children(current).unwrap().iter());

            // Release and recapture to allow consensus progress during pruning.
            if traversal.acquired_at.elapsed() > Duration::from_millis(5) {
                drop(reachability_read);
                if self.is_consensus_exiting.load(Ordering::Relaxed) {
                    traversal.stage = "shutdown";
                    drop(traversal);
                    info!("Header and Block pruning interrupted: Process is exiting");
                    return Err("consensus is exiting".into());
                }
                traversal.blocking_yield();
                self.refresh_court_pins(new_pruning_point,&mut court_cut,&mut legacy_pins,&mut court_evm_pins)?;
                reachability_read = self.reachability_store.upgradable_read();
            }

            if traversed % 1000 == 0 {
                info!("Header and Block pruning: traversed: {}, pruned {}...", traversed, counter);
            }

            // Remove window cache entries
            self.block_window_cache_for_difficulty.remove(&current);
            self.block_window_cache_for_past_median_time.remove(&current);

            if !keep_blocks.contains(&current) {
                // Copy a still-owned preimage before the first destructive
                // batch. On restart the same hash can only name identical bytes.
                if legacy_pins.contains(&current) {
                    self.preserve_legacy_preimage(current)?;
                }
                let mut batch = WriteBatch::default();
                // Match virtual's PALW -> statuses order, retaining the header
                // processor's relations -> reachability-relations -> statuses order.
                // All four guards remain held through the same durable row batch.
                let prune_row_locks::RowGuards {
                    palw: mut palw_write,
                    relations: mut relations_write,
                    reachability_relations: mut reachability_relations_write,
                    statuses: mut statuses_write,
                } = prune_row_locks::lock_rows(&self.storage);
                let mut staging_reachability_relations = StagingRelationsStore::new(&mut reachability_relations_write);
                let mut staging_reachability = StagingReachabilityStore::new(reachability_read);

                // Prune data related to block bodies and UTXO state
                self.utxo_multisets_store.delete_batch(&mut batch, current).unwrap();
                self.utxo_diffs_store.delete_batch(&mut batch, current).unwrap();
                self.acceptance_data_store.delete_batch(&mut batch, current).unwrap();
                // kaspa-pq (ADR-0009 Addendum B §B.3(c)): prune the per-block
                // rewarded `(bond, epoch)` keys. A no-op for blocks that rewarded
                // nothing (no row), i.e. every block while the overlay is dormant.
                let rewarded_commit = self.rewarded_epochs_store.delete_batch_tracked(&mut batch, current).unwrap();
                // kaspa-pq ADR-0018 "本格版" (PoS-v2, Phase 1): prune the per-block
                // validator quality sub-pool sibling. A no-op while inert (no row).
                // The per-epoch `epoch_accumulator_store` is keyed by epoch (not
                // block), so it is not pruned here — bounded by epoch count and
                // inert today; pruning finalized-and-buried epochs is a later slice.
                let quality_commit = self.block_quality_pool_store.delete_batch_tracked(&mut batch, current).unwrap();
                // kaspa-pq ADR-0018 "本格版" (PoS-v2, Phase 4): prune the per-block reserve balance.
                // A no-op while inert (no row). The drip recurrence only reads the immediate
                // (recent) selected parent, so pruning deep blocks never breaks it.
                self.reserve_balance_store.delete_batch(&mut batch, current).unwrap();
                self.block_transactions_store.delete_batch(&mut batch, current).unwrap();
                // **ADR-0042 Unit C: the PALW V2 delta row of a pruned block** (launch blockers §8,
                // third bullet). One row per chain block, written by `commit_utxo_state` and never
                // deleted — on a V2 network that is unbounded growth of the one store nothing ever
                // reclaimed.
                //
                // Safe for the same reason the UTXO diffs above are: the only reader is the state
                // walk, and it never descends below the finality point, which is at or above the
                // pruning point. A row this loop deletes can never be asked for again — and if the
                // arithmetic behind that sentence were ever wrong, `palw_state_walk` refuses a
                // missing delta by name rather than reading it as nothing (Decision 5), so the
                // failure is a named refusal and not a silently lighter chain.
                //
                // A no-op (delete-of-absent) on every network without a V2 bundle, which is every
                // shipped preset.
                palw_write.delete_delta_batch(&mut batch, current).unwrap();
                // Paid public material has its own lifetime. The proposed pruning
                // point can be newer than the completed retention checkpoint.
                // Reclaim it only after checkpoint publication, never per body.
                // kaspa-pq ADR-0020 (EVM lane): prune this pruned block's per-block
                // EVM data (audit H-01 — without this the EVM stores grew O(state ×
                // blocks) and were never reclaimed). All keyed by the L1 block hash;
                // a no-op (delete-of-absent) on nets/blocks with no EVM rows, so it
                // is inert on mainnet/simnet and on pre-activation blocks. The
                // executor only ever seeds from the selected-parent snapshot (a
                // recent, kept block) and the pruning-point anchor snapshot is in
                // keep_blocks, so deleting buried blocks' EVM state is safe; archival
                // (`is_archival`) nodes skip pruning entirely and retain everything.
                //
                // A Court source retains its EVM payload through its funded obligations.
                // The full snapshot (206), receipts and trace are reclaimed here. §12: whether this block's EVM STATE remains
                // queryable past pruning depends on `--evm-history-mode`:
                //   - `archive`: keep the header + archive diff (220) + checkpoint
                //     (221) so `reconstruct_evm_state_at` can rebuild this pruned
                //     block's state (the dropped snapshot is replaced by replaying
                //     the checkpoint forward through the diffs).
                //   - `head`/`recent`: reclaim the header + diff + checkpoint too
                //     (a no-op in `head`, which writes no diffs) — state history is
                //     kept only for unpruned blocks.
                // The content-addressed code store (222) is NEVER per-block pruned:
                // a `code_hash` is shared by every block that references that code,
                // so deleting it on one block's pruning would corrupt others.
                // G14 capacity lane (`--storage-gc-pruned-evm-indexes`, implied by
                // `--storage-cap-bytes`): the RPC-only indexes derived from this block's payload
                // and receipts go with them, read BEFORE those rows are deleted below. Off by
                // default and in archive history mode; never a commitment or validation input.
                if self.config.storage_gc_pruned_evm_indexes && !self.config.evm_history_mode.retains_state_history_past_pruning() {
                    self.gc_pruned_block_evm_rpc_indexes(&mut batch, current);
                }
                self.evm_state_store.delete_batch(&mut batch, current).unwrap();
                if court_evm_pins.contains(&current) {
                    use crate::model::stores::evm::EvmPayloadStoreReader;
                    if self.evm_payload_store.has(current).map_err(|e| e.to_string())? {
                        let prefix = [kaspa_database::registry::DatabaseStorePrefixes::Qf1RetainedEvmPayload as u8];
                        batch.put([prefix.as_slice(), current.as_byte_slice()].concat(), []);
                    }
                } else {
                    self.evm_payload_store.delete_batch(&mut batch, current).unwrap();
                }
                self.evm_receipts_store.delete_batch(&mut batch, current).unwrap();
                // §11: the per-block trace replay plan is reclaimed with the rest of
                // the block's EVM rows (a trace cannot outlive its pre-state snapshot).
                self.evm_trace_store.delete_batch(&mut batch, current).unwrap();
                if self.config.evm_history_mode.retains_state_history_past_pruning() {
                    // Archive: keep header + diff + checkpoint for historical reconstruction.
                } else {
                    self.evm_header_store.delete_batch(&mut batch, current).unwrap();
                    self.evm_state_diff_store.delete_batch(&mut batch, current).unwrap();
                    self.evm_state_checkpoint_store.delete_batch(&mut batch, current).unwrap();
                }

                if let Some(&affiliated_proof_level) = keep_relations.get(&current) {
                    if statuses_write.get(current).optional().unwrap().is_some_and(|s| s.is_valid()) {
                        // We set the status to header-only only if it was previously set to a valid
                        // status. This is important since some proof headers might not have their status set
                        // and we would like to preserve this semantic (having a valid status implies that
                        // other parts of the code assume the existence of GD data etc.)
                        statuses_write.set_batch(&mut batch, current, StatusHeaderOnly).unwrap();
                    }

                    // delete relations and ghostdag unless current is in level 0 of the pruning proof
                    if affiliated_proof_level > 0 {
                        let mut staging_relations = StagingRelationsStore::new(&mut relations_write);
                        relations::delete_level_relations(MemoryWriter, &mut staging_relations, current).optional().unwrap();
                        staging_relations.commit(&mut batch).unwrap();
                        self.ghostdag_store.delete_batch(&mut batch, current).optional().unwrap();
                    }
                    // while we keep headers for keep relation blocks regardless,
                    // some of those relations blocks may accidentally have a pruning sample stored,
                    // delete those samples unless the block is a pruning block itself
                    if !keep_headers.contains(&current) {
                        self.pruning_samples_store.delete_batch(&mut batch, current).unwrap();
                    }
                } else {
                    // Count only blocks which get fully pruned including DAG relations
                    counter += 1;
                    // Prune data related to headers: relations, reachability, ghostdag
                    let mergeset = relations::delete_reachability_relations(
                        MemoryWriter, // Both stores are staging so we just pass a dummy writer
                        &mut staging_reachability_relations,
                        &staging_reachability,
                        current,
                    );
                    reachability::delete_block(&mut staging_reachability, current, &mut mergeset.iter().copied()).unwrap();
                    let mut staging_relations = StagingRelationsStore::new(&mut relations_write);
                    relations::delete_level_relations(MemoryWriter, &mut staging_relations, current).optional().unwrap();
                    staging_relations.commit(&mut batch).unwrap();

                    self.ghostdag_store.delete_batch(&mut batch, current).optional().unwrap();

                    // Remove additional header related data
                    self.daa_excluded_store.delete_batch(&mut batch, current).unwrap();
                    self.depth_store.delete_batch(&mut batch, current).unwrap();
                    // Remove status completely
                    statuses_write.delete_batch(&mut batch, current).unwrap();

                    if !keep_headers.contains(&current) {
                        // Prune the actual headers
                        self.headers_store.delete_batch(&mut batch, current).unwrap();

                        // We want to keep the pruning sample from POV for past pruning points
                        // so that pruning point queries keep working for blocks right after the current
                        // pruning point (keep_headers contains the past pruning points)
                        self.pruning_samples_store.delete_batch(&mut batch, current).unwrap();
                    }
                }

                let reachability_write = staging_reachability.commit(&mut batch).unwrap();
                staging_reachability_relations.commit(&mut batch).unwrap();

                // Flush the batch to the DB
                self.db.write(batch).unwrap();
                rewarded_commit.committed();
                quality_commit.committed();

                // Calling the drops explicitly after the batch is written in order to avoid possible errors.
                drop(reachability_write);
                drop(statuses_write);
                drop(reachability_relations_write);
                drop(relations_write);
                drop(palw_write);

                reachability_read = self.reachability_store.upgradable_read();
            }
            #[cfg(test)]
            if let Some(observer) = observer {
                // Publish only after this actual tree row has been processed.
                observer.lock().unwrap().as_mut().unwrap().finish_row(traversed as u64, Instant::now());
            }
        }

        drop(reachability_read);
        traversal.complete();

        info!("Header and Block pruning completed: traversed: {}, pruned {}", traversed, counter);
        info!(
            "Header and Block pruning stats: proof size: {}, pruning point and anticone: {}, unique headers in proof and windows: {}, pruning points in history: {}",
            proof.iter().map(|l| l.len()).sum::<usize>(),
            keep_blocks.len(),
            keep_relations.len(),
            keep_headers.len()
        );

        if self.config.enable_sanity_checks {
            self.assert_proof_rebuilding(proof, new_pruning_point).map_err(|e| format!("pruning proof rebuild: {e}"))?;
            self.assert_data_rebuilding(data, new_pruning_point);
        }

        {
            // Set the retention checkpoint to the new retention root only after we successfully pruned its past
            let mut pruning_point_write = self.pruning_point_store.write();
            let mut batch = WriteBatch::default();
            if retention_period_root != requested_root {
                // A pre-upgrade pending target is complete only up to the
                // protected boundary. Publish the two markers atomically.
                pruning_point_write.set_retention_period_root(&mut batch, retention_period_root).unwrap();
            }
            pruning_point_write.set_retention_checkpoint(&mut batch, retention_period_root).unwrap();
            self.db.write(batch).unwrap();
            drop(pruning_point_write);
        }
        // Use the same bounded, generation-checked path as the idle worker.
        // Local archive faults do not invalidate an already completed prune.
        if let Err(error) = self.collect_public_prefix_page() {
            warn!("Post-checkpoint PALW prefix GC deferred: {error}");
        }
        Ok(())
    }

    /// Adjusts the retention period root to latest pruning point sample that covers the retention period.
    /// This is the pruning point sample B such that B.timestamp <= retention_period_days_ago. This may return the old hash if
    /// the retention period cannot be covered yet with the node's current history.
    ///
    /// This function is expected to be called only when a new pruning point is determined and right before
    /// doing any pruning. Pruning point must be the new pruning point this node is advancing to.
    ///
    /// The returned retention_period_root is guaranteed to be in past(pruning_point) or the pruning point itself.
    pub fn advance_retention_period_root(&self, retention_period_root: BlockHash, pruning_point: BlockHash) -> BlockHash {
        match self.config.retention_period_days {
            // If the retention period wasn't set, immediately default to the pruning point.
            None => pruning_point,
            Some(retention_period_days) => {
                // The retention period in milliseconds we need to cover
                // Note: If retention period is set to an amount lower than what the new pruning point would cover
                // this function will simply return the new pruning point. The new pruning point passed as an argument
                // to this function serves as a clamp.
                let retention_period_ms = (retention_period_days * 86400.0 * 1000.0).ceil() as u64;

                // The target timestamp we would like to find a point below
                let Ok(sink_timestamp_as_current_time) = self.headers_store.get_timestamp(self.get_sink()) else {
                    return retention_period_root;
                };
                let retention_period_root_ts_target = sink_timestamp_as_current_time.saturating_sub(retention_period_ms);

                // Iterate from the new pruning point to the prev retention root and search for the first point with enough days above it.
                // Note that prev retention root is always a past pruning point, so we can iterate via pruning samples until we reach it.
                let mut new_retention_period_root = pruning_point;

                trace!(
                    "Adjusting the retention period root to cover the required retention period. Target timestamp: {}",
                    retention_period_root_ts_target,
                );

                while new_retention_period_root != retention_period_root {
                    let block = new_retention_period_root;

                    let Ok(timestamp) = self.headers_store.get_timestamp(block) else { return retention_period_root };
                    trace!("block | timestamp = {} | {}", block, timestamp);
                    if timestamp <= retention_period_root_ts_target {
                        trace!("block {} timestamp {} >= {}", block, timestamp, retention_period_root_ts_target);
                        // We are now at a pruning point that is at or below our retention period target
                        break;
                    }

                    let Ok(previous) = self.pruning_samples_store.pruning_sample_from_pov(block) else { return retention_period_root };
                    if previous == block || self.is_consensus_exiting.load(Ordering::Relaxed)
                        || !matches!(self.reachability_service.try_is_chain_ancestor_of(previous, block), Ok(true))
                    {
                        return retention_period_root;
                    }
                    new_retention_period_root = previous;
                }

                new_retention_period_root
            }
        }
    }

    fn get_sink(&self) -> BlockHash {
        self.lkg_virtual_state.load().ghostdag_data.selected_parent
    }

    fn past_pruning_points(&self) -> BlockHashSet {
        (0..self.pruning_point_store.read().pruning_point_index().unwrap())
            .map(|index| self.past_pruning_points_store.get(index).unwrap())
            .collect()
    }

    fn confirm_pruning_depth_below_virtual(&self, pruning_point: BlockHash) -> bool {
        // Fresh pruned-IBD fix (2026-06-26): the virtual state is not established until the
        // virtual processor resolves it, so a missing VirtualState here means the pruning depth
        // below virtual is not yet confirmable. DEFER pruning (return false) instead of
        // panicking with KeyNotFound(VirtualState) -- the worker retries on its next Process
        // message, by which time virtual has advanced. Same fallible-read posture ab6f90e
        // applied to the virtual-processor reachability reads (it missed this one).
        let Ok(virtual_state) = self.virtual_stores.read().state.get() else {
            return false;
        };
        let Ok(pp_bs) = self.headers_store.get_blue_score(pruning_point) else { return false };
        pp_bs.checked_add(self.config.params.pruning_depth()).is_some_and(|minimum| virtual_state.ghostdag_data.blue_score >= minimum)
    }

    fn assert_proof_rebuilding(
        &self,
        ref_proof: Arc<PruningPointProof>,
        new_pruning_point: BlockHash,
    ) -> Result<(), crate::processes::pruning_proof::ProofInternalError> {
        info!("Rebuilding the pruning proof after pruning data (sanity test)");
        let built_proof = self.pruning_proof_manager.try_build_pruning_point_proof(new_pruning_point)?;
        if ref_proof.len() != built_proof.len() {
            panic!("Rebuilt proof does not match the original one ({} ref vs. {} rebuilt levels)", ref_proof.len(), built_proof.len());
        }
        for (i, (ref_level, built_level)) in ref_proof.iter().zip(built_proof.iter()).enumerate() {
            if ref_level.iter().map(|h| h.hash).ne(built_level.iter().map(|h| h.hash)) {
                panic!("Rebuilt proof for level {} does not match the original one", i);
            }
        }
        info!("Proof was rebuilt successfully following pruning");
        Ok(())
    }

    fn assert_data_rebuilding(&self, ref_data: Arc<PruningPointTrustedData>, new_pruning_point: BlockHash) {
        info!("Rebuilding pruning point trusted data (sanity test)");
        let virtual_state = self.lkg_virtual_state.load();
        let built_data = self
            .pruning_proof_manager
            .calculate_pruning_point_anticone_and_trusted_data(new_pruning_point, virtual_state.parents.iter().copied());
        assert_eq!(
            ref_data.anticone.iter().copied().collect::<BlockHashSet>(),
            built_data.anticone.iter().copied().collect::<BlockHashSet>()
        );
        assert_eq!(
            ref_data.daa_window_blocks.iter().map(|th| th.header.hash).collect::<BlockHashSet>(),
            built_data.daa_window_blocks.iter().map(|th| th.header.hash).collect::<BlockHashSet>()
        );
        assert_eq!(
            ref_data.ghostdag_blocks.iter().map(|gd| gd.hash).collect::<BlockHashSet>(),
            built_data.ghostdag_blocks.iter().map(|gd| gd.hash).collect::<BlockHashSet>()
        );
        info!("Trusted data was rebuilt successfully following pruning");
    }
}

#[cfg(test)]
mod write_phase_tests {
    use super::*;

    #[test]
    fn pruning_write_phase_releases_its_guard_on_early_return() {
        fn defer(lock: &SessionLock) -> Result<(), &'static str> {
            let _phase = PruningWritePhase::acquire(lock, BlockHash::default(), "initial", "court-pins");
            Err("pin source unavailable")
        }

        let lock = SessionLock::new();
        assert_eq!(defer(&lock), Err("pin source unavailable"));
        let phase = PruningWritePhase::acquire(&lock, BlockHash::default(), "initial", "court-pins");
        phase.complete();
    }
}
