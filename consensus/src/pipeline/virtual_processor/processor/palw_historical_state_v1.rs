//! Detached, exact-point historical reads. No producer/template/sink memo is
//! read, evicted or populated. Local capture metadata never contributes work.
use super::*;
use crate::{
    consensus::reader_store_io_error,
    model::stores::palw_state_v2::DbPalwStateV2Store,
    processes::palw_state_walk::{PalwStateWalkError, walk_chain_path_retained_v1},
};
use kaspa_consensus_core::{
    palw_gc2::header::Gc2AcceptedLink, palw_native_resource_v1::NativeChainStateV1, pruning::PruningImportSessionV1,
};
use std::io::{self, Error, ErrorKind};

fn pending(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::new(ErrorKind::WouldBlock, why)
}
fn invalid(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::new(ErrorKind::InvalidData, why)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PalwHistoricalViewV1 {
    epoch: u64,
    active: Option<PruningImportSessionV1>,
    stable: bool,
    pruning_point: BlockHash,
}

impl PalwHistoricalViewV1 {
    pub(super) fn chain_history_scope_v1(&self) -> kaspa_consensus_core::api::ChainHistoryScopeV1 {
        kaspa_consensus_core::api::ChainHistoryScopeV1 { import_epoch: self.epoch, pruning_point: self.pruning_point }
    }

    /// An incomplete capture grants storage-only activation validation solely
    /// for its exact importing point. It never admits a cached old sink or a
    /// historical request from another active import session.
    pub(super) fn check_minimal_activation_import_point_v1(&self, point: BlockHash) -> io::Result<()> {
        if (!self.stable || self.active.is_some()) && self.pruning_point != point {
            return Err(pending("MinimalGC2 incomplete import capture names a different native point"));
        }
        if self.active.is_some_and(|active| active.point != point || active.epoch != self.epoch) {
            return Err(pending("MinimalGC2 active import session differs from its exact native point/epoch"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HistoricalStateKeyV1 {
    view: PalwHistoricalViewV1,
    target: BlockHash,
    root: Option<Hash64>,
    tip: Option<(BlockHash, Hash64)>,
    pruning_snapshot: Option<(BlockHash, Hash64)>,
}

/// An authenticated historical owner, not a selected-head or maturity receipt.
/// Consumers must retain it and recheck its capture before committing a result.
pub(crate) struct PalwHistoricalStateV1 {
    key: HistoricalStateKeyV1,
    state: Arc<NativeChainStateV1>,
    committed_root: Hash64,
}
impl PalwHistoricalStateV1 {
    pub(crate) fn block(&self) -> BlockHash {
        self.key.target
    }
    pub(crate) fn state(&self) -> &NativeChainStateV1 {
        &self.state
    }
    pub(crate) fn state_owner(&self) -> Arc<NativeChainStateV1> {
        Arc::clone(&self.state)
    }
    pub(crate) fn inner_root(&self) -> Hash64 {
        self.key.root.expect("strict historical owner requires its recorded root")
    }
    pub(crate) fn committed_root(&self) -> Hash64 {
        self.committed_root
    }
}

/// One root precedence for accepted-parent checks and detached state capture.
/// A materialized exact tip may include a newly installed carriage whose
/// older retained delta has not been replaced. Corruption is never a fallback.
pub(super) fn retained_inner_root_v1(
    target: BlockHash,
    tip: Option<(BlockHash, Hash64)>,
    pruning: Option<(BlockHash, Hash64)>,
    delta: impl FnOnce() -> io::Result<Option<Hash64>>,
) -> io::Result<Option<Hash64>> {
    if let Some((block, root)) = tip
        && block == target
    {
        return Ok(Some(root));
    }
    match delta()? {
        Some(root) => Ok(Some(root)),
        None => Ok(pruning.filter(|(block, _)| *block == target).map(|(_, root)| root)),
    }
}

pub(super) fn walk_error(error: PalwStateWalkError) -> Error {
    if error.native_capacity_v1().is_some() || error.native_context_v1().is_some() {
        // Native context absence is not evidence that the persisted transition
        // is wrong. Keep its original error as the source of a retry.
        return pending(error);
    }
    match error {
        PalwStateWalkError::MissingDelta(_) | PalwStateWalkError::NoAnchor => pending(error),
        PalwStateWalkError::Store(error) => reader_store_io_error(error),
        other => invalid(other),
    }
}

impl VirtualStateProcessor {
    /// Capture the existing import/pruning generation without interpreting an
    /// active import as completed history. Only storage-only validators running
    /// under their caller's native point/session guards may use this capture.
    /// Ordinary historical readers below still require a stable completed view.
    pub(super) fn palw_historical_view_capture_v1(&self) -> io::Result<PalwHistoricalViewV1> {
        let meta = self.pruning_meta_stores.try_read().ok_or_else(|| pending("historical import metadata is changing"))?;
        let import = meta.import_session().map_err(reader_store_io_error)?;
        let stable = meta.try_pruning_utxoset_stable_flag().map_err(reader_store_io_error)?;
        drop(meta);
        let pruning_point = self
            .pruning_point_store
            .try_read()
            .ok_or_else(|| pending("historical pruning point is changing"))?
            .pruning_point()
            .map_err(reader_store_io_error)?;
        Ok(PalwHistoricalViewV1 { epoch: import.epoch, active: import.active, stable, pruning_point })
    }

    pub(super) fn check_palw_historical_capture_v1(&self, view: &PalwHistoricalViewV1) -> io::Result<()> {
        if self.palw_historical_view_capture_v1()? != *view {
            return Err(pending("historical import/pruning generation changed"));
        }
        Ok(())
    }

    pub(super) fn palw_historical_view_checked_v1(&self) -> io::Result<PalwHistoricalViewV1> {
        let view = self.palw_historical_view_capture_v1()?;
        if !view.stable || view.active.is_some() {
            return Err(pending("historical import view is incomplete"));
        }
        Ok(view)
    }

    pub(super) fn check_palw_historical_view_v1(&self, view: &PalwHistoricalViewV1) -> io::Result<()> {
        if self.palw_historical_view_checked_v1()? != *view {
            return Err(pending("historical import/pruning generation changed"));
        }
        Ok(())
    }

    fn palw_historical_key_checked_v1(&self, target: BlockHash) -> io::Result<HistoricalStateKeyV1> {
        let view = self.palw_historical_view_checked_v1()?;
        let result = (|| {
            let store = self.palw_state_v2_store.try_read().ok_or_else(|| pending("historical native metadata is changing"))?;
            let tip = store.tip_key().map_err(reader_store_io_error)?;
            let pruning_snapshot = store.pruning_snapshot_key().map_err(reader_store_io_error)?;
            let root = retained_inner_root_v1(target, tip, pruning_snapshot, || {
                store.state_root_of(target).optional().map_err(reader_store_io_error)
            })?;
            Ok(HistoricalStateKeyV1 { view, target, root, tip, pruning_snapshot })
        })();
        self.check_palw_historical_view_v1(&view)?;
        result
    }

    /// Reuse G1 verification only while both ordinary post-states remain
    /// retained and valid in the same stable import and pruning capture.
    pub(crate) fn tb1_pair_capture(
        &self,
        parent: BlockHash,
        source: BlockHash,
    ) -> io::Result<kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::initial::replay::Capture>
    {
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::initial::replay::Capture;
        let a = self.palw_historical_key_checked_v1(parent)?;
        let b = self.palw_historical_key_checked_v1(source)?;
        if a.view != b.view || a.pruning_snapshot != b.pruning_snapshot || a.tip != b.tip {
            return Err(pending("TB1 recovery capture changed"));
        }
        let statuses = self.statuses_store.try_read().ok_or_else(|| pending("TB1 recovery status changing"))?;
        for block in [parent, source] {
            if block == self.genesis.hash {
                continue;
            }
            let status = statuses.get(block).map_err(reader_store_io_error)?;
            if status.is_invalid() {
                return Err(invalid("TB1 recovery block is invalid"));
            }
            if status != StatusUTXOValid {
                return Err(pending("TB1 recovery validation incomplete"));
            }
        }
        Ok(Capture {
            import: a.view.epoch,
            pruning: a.view.pruning_point,
            snapshot: a.pruning_snapshot,
            tip: a.tip,
            parent_root: a.root.ok_or_else(|| pending("TB1 parent root unavailable"))?,
            source_root: b.root.ok_or_else(|| pending("TB1 source root unavailable"))?,
        })
    }

    pub(crate) fn check_palw_historical_state_v1(&self, owner: &PalwHistoricalStateV1) -> io::Result<()> {
        if self.palw_historical_key_checked_v1(owner.key.target)? != owner.key {
            return Err(pending("historical native point/root or capture identity changed"));
        }
        Ok(())
    }

    /// Reconstruct a real post-state over accepted semantic links. This never
    /// promotes a raw decoded carriage, candidate declaration or current sink
    /// into authority for another requested historical point.
    pub(crate) fn palw_historical_state_checked_v1(&self, target: BlockHash) -> io::Result<PalwHistoricalStateV1> {
        let key = self.palw_historical_key_checked_v1(target)?;
        let result = self.palw_historical_load_detached_v1(key);
        // Recheck even after a failed load, so an import change does not become
        // a false corruption verdict on a mixed generation.
        if self.palw_historical_key_checked_v1(target)? != key {
            return Err(pending("historical native capture changed during restoration"));
        }
        result
    }

    fn palw_historical_load_detached_v1(&self, key: HistoricalStateKeyV1) -> io::Result<PalwHistoricalStateV1> {
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("historical native parameters unavailable"))?;
        let expected_root = key.root.ok_or_else(|| pending("requested historical post-root is not retained"))?;
        if key.target != self.genesis.hash {
            let status = self
                .statuses_store
                .try_read()
                .ok_or_else(|| pending("historical validation status is changing"))?
                .get(key.target)
                .map_err(reader_store_io_error)?;
            if status.is_invalid() {
                return Err(invalid("historical target is ordinarily invalid"));
            }
            if status != StatusUTXOValid {
                return Err(pending("historical target lacks completed ordinary UTXO validation"));
            }
        }
        let detached = self.palw_state_v2_store.try_read().ok_or_else(|| pending("historical native store is changing"))?.clone();
        // Clone the handle only. No global read guard or producer memo is
        // held through decode/replay; each allocation keeps its native owner.
        let start = detached.load_tip_cached(params).map_err(reader_store_io_error)?;
        let state = match start {
            Some((tip, state)) => {
                if key.tip != Some((tip, state.state_root())) {
                    return Err(pending("historical materialized tip changed while loading"));
                }
                if tip == key.target {
                    state
                } else {
                    let path = self.gc2_chain_path_checked_v1(tip, key.target, false)?;
                    let working = state.try_clone_v1().map_err(|error| pending(error.to_string()))?;
                    Arc::new(match walk_chain_path_retained_v1(&detached, params, working, &path.removed, &path.added) {
                        Ok(state) => state,
                        Err(PalwStateWalkError::MissingDelta(_)) | Err(PalwStateWalkError::NoAnchor) => {
                            self.palw_historical_from_pruning_v1(&detached, key)?
                        }
                        Err(error) => return Err(walk_error(error)),
                    })
                }
            }
            None => Arc::new(self.palw_historical_from_pruning_v1(&detached, key)?),
        };
        if state.last_point().map(|point| point.block) != Some(key.target)
            && !(key.target == self.genesis.hash && state.last_point().is_none())
        {
            return Err(invalid("historical restored state point differs from request"));
        }
        state.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(invalid)?;
        self.check_minimal_gc2_activation_history_v1(&state)?;
        if state.state_root() != expected_root {
            return Err(invalid("historical restored native root differs from retained target root"));
        }
        let header = self.headers_store.get_header(key.target).map_err(reader_store_io_error)?;
        if header.hash != key.target || kaspa_consensus_core::hashing::header::hash(&header) != key.target {
            return Err(invalid("historical target header identity differs"));
        }
        header.check_gc2_extension_shape().map_err(|error| invalid(format!("historical target header shape: {error:?}")))?;
        if let Some(point) = state.last_point()
            && (point.daa_score, point.blue_score) != (header.daa_score, header.blue_score)
        {
            return Err(invalid("historical native point clock differs from its actual header"));
        }
        let committed_root = self.palw_committed_root_v1(&state);
        Ok(PalwHistoricalStateV1 { key, state, committed_root })
    }

    fn palw_historical_from_pruning_v1(
        &self,
        detached: &DbPalwStateV2Store,
        key: HistoricalStateKeyV1,
    ) -> io::Result<NativeChainStateV1> {
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("historical native parameters unavailable"))?;
        let (at, state) = detached
            .load_pruning_snapshot_retained_v1(params)
            .map_err(reader_store_io_error)?
            .ok_or_else(|| pending("historical state has no retained tip/delta/pruning anchor"))?;
        if key.pruning_snapshot != Some((at, state.state_root())) {
            return Err(pending("historical pruning snapshot identity changed while loading"));
        }
        if at == key.target {
            return Ok(state);
        }
        let path = self.gc2_chain_path_checked_v1(at, key.target, false)?;
        walk_chain_path_retained_v1(detached, params, state, &path.removed, &path.added).map_err(walk_error)
    }

    /// The accepted child owns the parent's wrapped header commitment. Keeping
    /// the inner post-root alone is insufficient when a rule leaf wraps it.
    pub(crate) fn palw_historical_parent_checked_v1(&self, child: &Gc2AcceptedLink) -> io::Result<PalwHistoricalStateV1> {
        if self.native_redemption_params_v33.isolated_gc2_profile().map(|profile| profile.id()) != Some(child.profile()) {
            return Err(invalid("historical accepted child belongs to a different local GC2 profile"));
        }
        let owner = self.palw_historical_state_checked_v1(child.parent())?;
        self.check_palw_historical_state_v1(&owner)?;
        if owner.block() != child.parent() || owner.committed_root() != child.parent_palw_commitment() {
            return Err(invalid("historical native state differs from actual accepted child's parent commitment"));
        }
        Ok(owner)
    }
}

#[cfg(test)]
mod historical_root_tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    #[test]
    fn historical_root_exact_materialized_tip_precedes_older_delta() {
        let root = retained_inner_root_v1(h(1), Some((h(1), h(2))), Some((h(1), h(3))), || {
            panic!("exact materialized tip must not read its older delta")
        })
        .unwrap();
        assert_eq!(root, Some(h(2)));
    }
    #[test]
    fn historical_root_delta_precedes_pruning_and_corruption_never_falls_back() {
        let pruning = Some((h(1), h(3)));
        assert_eq!(retained_inner_root_v1(h(1), Some((h(4), h(5))), pruning, || Ok(Some(h(2)))).unwrap(), Some(h(2)));
        assert_eq!(retained_inner_root_v1(h(1), None, pruning, || Ok(None)).unwrap(), Some(h(3)));
        let error = retained_inner_root_v1(h(1), None, pruning, || Err(invalid("corrupt retained delta"))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }
}
