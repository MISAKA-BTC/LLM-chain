//! GC2 adoption authorizes one pre-activation replay origin. It does not
//! authorize the peer's current GC2 pruning point as a replacement ledger.
use super::flow::{IbdType, import_context_header, import_context_status};
use kaspa_consensus_core::{
    BlockHash,
    api::{ConsensusApi, VirtualChainStampV1},
    blockstatus::BlockStatus,
    config::params::Params,
    errors::{
        consensus::{ConsensusError, HistoryReadV1},
        pruning::{PruningImportError, PruningImportResult},
    },
    pruning::PruningImportSessionV1,
    hashing,
    header::{GC2_HEADER_VERSION, Header},
};
use kaspa_consensusmanager::ConsensusProxy;
use kaspa_p2p_lib::common::ProtocolError;

/// Cache only applicability, never the result. Non-GC2 routes do not need
/// a checkpoint provider, including backends without the optional API.
#[derive(Clone, Copy)]
pub(super) struct Checkpoint(bool);

impl Checkpoint {
    pub(super) fn for_params(params: &Params) -> Self {
        Self(params.isolated_gc2_profile().is_some())
    }

    pub(super) fn enabled(self) -> bool {
        self.0
    }

    /// The adopted window is local to the process. No peer header, DAA or
    /// system clock supplied by the sender can renew it.
    fn read(self, api: &dyn ConsensusApi) -> Result<(), ConsensusError> {
        if self.0 {
            api.gc2_checkpoint_ready_v1().map_err(|err| {
                ConsensusError::History(api.history_read_kind_v1(&err), format!("GC2 checkpoint hold: {err}"))
            })?;
        }
        Ok(())
    }

    pub(super) fn check(self, api: &dyn ConsensusApi) -> Result<(), ProtocolError> {
        self.read(api).map_err(Into::into)
    }

    /// A closed window and invalid local history require intervention. A
    /// missing publication, including during a first import, stays pollable.
    /// Check both on this instance, never on a separately reopened session.
    pub(super) fn at_start(self, session: &ConsensusProxy) -> Result<(), (bool, ProtocolError)> {
        session.with_consensus_api_v1(|api| {
            self.read(api).map_err(|error| (api.gc2_checkpoint_window_open_v1(), error.into()))
        })
    }

    pub(super) fn ready(self, session: &ConsensusProxy) -> Result<(), ProtocolError> {
        session.with_consensus_api_v1(|api| self.check(api))
    }

    /// Check *inside* the worker. A queued call may first run long after
    /// receipt of its last frame. Preserve the native error type so the
    /// missing-PQ-parent recovery path still applies.
    pub(super) async fn import<T: Send + 'static>(
        self,
        session: &ConsensusProxy,
        point: BlockHash,
        import: impl FnOnce(&dyn ConsensusApi) -> PruningImportResult<T> + Send + 'static,
    ) -> PruningImportResult<T> {
        session.clone().spawn_blocking(move |api| {
            self.read(api).map_err(|error| match error {
                ConsensusError::History(HistoryReadV1::Interrupted, _) => PruningImportError::PruningValidationInterrupted,
                _ => PruningImportError::PruningPointImportContextUnavailable(point, error.to_string()),
            })?;
            import(api)
        }).await
    }

    /// Only repeat an immutable UTXO append or a pre-publication copy.
    /// Each call passes through the checkpoint and session gates again.
    /// No DB guard or worker is held across the asynchronous delay.
    pub(super) async fn replayable_utxo<T: Send + 'static>(
        self, session: &ConsensusProxy, router: &kaspa_p2p_lib::Router, point: BlockHash,
        operation: impl Fn(&dyn ConsensusApi) -> PruningImportResult<T> + Sync + Send + 'static,
    ) -> PruningImportResult<T> {
        use std::time::Duration;
        let operation = std::sync::Arc::new(operation);
        let mut delay = Duration::from_millis(250);
        loop {
            if router.is_closed() {
                return Err(PruningImportError::PruningUtxoResourceWait(
                    point, kaspa_consensus_core::errors::consensus::HistoryReadV1::Source, "UTXO stream closed".into(),
                ));
            }
            let attempt = operation.clone();
            match self.import(session, point, move |api| attempt(api)).await {
                Err(error) if same_utxo_step(point, &error) => {
                    kaspa_core::warn!("Holding UTXO import for {delay:?}: {error}");
                    let mut remaining = delay;
                    while !remaining.is_zero() {
                        let tick = remaining.min(Duration::from_millis(250));
                        tokio::time::sleep(tick).await;
                        if router.is_closed() { return Err(error); }
                        remaining -= tick;
                    }
                    delay = (delay * 2).min(Duration::from_secs(30));
                }
                result => return result,
            }
        }
    }
}

pub(super) fn same_utxo_step(point: BlockHash, error: &PruningImportError) -> bool {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1::{Memory, Storage};
    matches!(error, PruningImportError::PruningUtxoResourceWait(target, Memory | Storage, _) if *target == point)
}

#[derive(Clone, Copy)]
pub(super) struct Fence {
    pub(super) block: BlockHash,
    daa: u64,
    blue: u64,
    utxo: BlockHash,
    evm: BlockHash,
    activation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Replay(BlockHash),
    Resume,
    Bootstrap,
    Wait,
}

/// An unfinished import has no readable sink. Its epoch is still mandatory:
/// an aborted session may be replaced by another at the exact same point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RouteScope {
    local: BlockHash,
    epoch: u64,
    active: Option<PruningImportSessionV1>,
    started: bool,
    imported: bool,
    stable: bool,
    anticone: bool,
    generation: u64,
    virtual_daa: u64,
    publication: Option<VirtualChainStampV1>,
}

impl Fence {
    pub(super) fn configured(params: &Params) -> Option<Self> {
        let profile = params.isolated_gc2_profile()?;
        let manifest = profile.manifest();
        let point = manifest.bootstrap;
        Some(Self {
            block: point.block,
            daa: point.daa_score,
            blue: point.blue_score,
            utxo: point.utxo_state,
            evm: point.evm_state,
            activation: manifest.activation_daa,
        })
    }

    fn unavailable(self, why: &str) -> ProtocolError {
        PruningImportError::PruningPointImportContextUnavailable(self.block, why.into()).into()
    }

    fn active_header(self, header: &Header) -> bool {
        header.version == GC2_HEADER_VERSION || header.daa_score >= self.activation
    }

    // Earlier ordinary (pre-GC2) sync retains its own rules. Once the
    // triggering header crosses activation, only the exact origin can start
    // a pruned import. A low relay cannot admit a later pruning point.
    pub(super) fn check_header(self, header: &Header, advertised: BlockHash, relay: &Header) -> Result<(), ProtocolError> {
        // Apply the same locally adopted commitments before downloading a
        // proof or resuming an import as the virtual processor applies at
        // installation. Never compare an earlier legacy block to these roots.
        let exact = header.hash == self.block
            && header.daa_score == self.daa
            && header.blue_score == self.blue
            && header.utxo_commitment == self.utxo
            && header.evm_commitment_root == self.evm;
        let prior = header.hash != self.block && header.daa_score <= self.daa && header.blue_score < self.blue;
        if header.check_gc2_extension_shape().is_err()
            || header.hash != advertised
            || hashing::header::hash(header) != advertised
            || self.active_header(header)
            || !(exact || prior && !self.active_header(relay))
        {
            return Err(self.unavailable("pruning point differs from the locally adopted GC2 replay boundary"));
        }
        Ok(())
    }

    // Only the active instance may attest that no GC2 virtual ledger is
    // being replaced. A newly created staging DB cannot answer this check.
    pub(super) async fn check_incumbent(self, consensus: &ConsensusProxy) -> Result<(), ProtocolError> {
        let allowed = consensus.clone().spawn_blocking(move |api| api.gc2_pruned_bootstrap_allowed_v1(self.block)).await;
        if !allowed {
            return Err(self.unavailable("cannot replace the incumbent GC2 ledger or establish its adopted bootstrap"));
        }
        Ok(())
    }

    fn route(
        self,
        peer: BlockHash,
        local: BlockHash,
        shared: Option<BlockHash>,
        complete: bool,
        retained: bool,
        local_active: bool,
    ) -> Route {
        if complete {
            // A real shared locator needs no snapshot import. If the
            // advertised origin is only a locally known header, the peer
            // cannot supply its past; use the ordinary catch-up checks.
            if let Some(hash) = shared
                && (peer != self.block || retained || local_active)
            {
                return Route::Replay(hash);
            }
            if retained {
                return Route::Replay(self.block);
            }
        }
        if local_active || peer != self.block {
            return Route::Wait;
        }
        if local == self.block {
            return if complete { Route::Wait } else { Route::Resume };
        }
        Route::Bootstrap
    }

    async fn capture(self, consensus: &ConsensusProxy) -> Result<RouteScope, ProtocolError> {
        consensus.clone().spawn_blocking(move |api| {
            let changed = || ProtocolError::from(ConsensusError::History(
                HistoryReadV1::GenerationChanged, "GC2 import or publication changed during IBD selection".into(),
            ));
            let generation = api.palw_producer_read_generation_v1()
                .ok_or_else(|| self.unavailable("GC2 publication generation unavailable"))?;
            let (state, stable, anticone) = api.checked_pruning_import_v1()?;
            let local = api.checked_pruning_point_v1()?;
            let virtual_daa = api.get_virtual_daa_score();
            if state.active.is_some_and(|session| session.point != local || session.epoch != state.epoch) {
                return Err(changed());
            }
            let publication = if stable && anticone {
                if state.active.is_some() || state.utxos_started || state.utxos_imported {
                    return Err(changed());
                }
                let stamp = api.virtual_chain_stamp_v1()?.ok_or_else(|| self.unavailable("GC2 publication unavailable"))?;
                if stamp.generation != generation || stamp.history.import_epoch != state.epoch || stamp.history.pruning_point != local {
                    return Err(changed());
                }
                Some(stamp)
            } else {
                None
            };
            if api.palw_producer_read_generation_v1() != Some(generation) {
                return Err(changed());
            }
            Ok(RouteScope {
                local, epoch: state.epoch, active: state.active, started: state.utxos_started, imported: state.utxos_imported,
                stable, anticone, generation, virtual_daa, publication,
            })
        }).await
    }

    /// None rejoins the normal proof/catch-up algorithm, including its work,
    /// finality and fork-choice checks. No implicit common genesis is invented.
    pub(super) async fn select(
        self,
        consensus: &ConsensusProxy,
        relay: &Header,
        shared: Option<BlockHash>,
        peer: BlockHash,
    ) -> Result<Option<IbdType>, ProtocolError> {
        let before = self.capture(consensus).await?;
        let route = self.select_at(before, consensus, relay, shared, peer).await;
        // Includes pre-activation fallback and a fresh proof download. A
        // changed generation also invalidates a negative locator decision.
        if before != self.capture(consensus).await? {
            return Err(ConsensusError::History(
                HistoryReadV1::GenerationChanged, "GC2 history changed while selecting the replay route".into(),
            ).into());
        }
        route
    }

    async fn select_at(
        self,
        scope: RouteScope,
        consensus: &ConsensusProxy,
        relay: &Header,
        shared: Option<BlockHash>,
        peer: BlockHash,
    ) -> Result<Option<IbdType>, ProtocolError> {
        let RouteScope { local, virtual_daa, publication, stable, anticone, .. } = scope;
        let selected = publication.map(|stamp| stamp.sink);
        let complete = selected.is_some();
        let local_active = if virtual_daa >= self.activation {
            true
        } else if let Some(sink) = selected {
            let header = import_context_header(consensus, sink).await?;
            self.active_header(&header)
        } else {
            false
        };
        if !self.active_header(relay) && !local_active && peer != self.block {
            return Ok(None);
        }
        let retained = if complete
            && (shared.is_none() || !local_active && peer == self.block)
            && import_context_status(consensus, self.block).await? == Some(BlockStatus::StatusUTXOValid)
        {
            let header = import_context_header(consensus, self.block).await?;
            self.check_header(&header, self.block, relay)?;
            let sink = selected.ok_or_else(|| self.unavailable("GC2 replay has no stable selected sink"))?;
            sink == self.block
                || consensus
                    .async_is_chain_ancestor_of(self.block, sink)
                    .await
                    .map_err(|error| match error {
                        ConsensusError::History(..) => error.into(),
                        _ => self.unavailable("GC2 bootstrap ancestry is not locally available"),
                    })?
        } else {
            false
        };
        let locator = match self.route(peer, local, shared, complete, retained, local_active) {
            Route::Replay(hash) => hash,
            Route::Resume => {
                self.check_incumbent(consensus).await?;
                // Start from the established point itself. A higher locator
                // may be header-only and has no accepted GC2 history yet.
                let header = import_context_header(consensus, local).await?;
                self.check_header(&header, peer, relay)?;
                local
            }
            Route::Bootstrap => {
                self.check_incumbent(consensus).await?;
                return Ok(None);
            }
            Route::Wait => return Err(self.unavailable("GC2 history unavailable from a shared locator or the adopted bootstrap")),
        };
        Ok(Some(IbdType::Sync { highest_known_syncer_chain_hash: locator, is_utxo_stable: stable, is_pp_anticone_synced: anticone }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(i: u64) -> BlockHash {
        BlockHash::from_u64_word(i)
    }
    #[test]
    fn only_local_resource_waits_at_the_same_utxo_point_repeat_the_step() {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1::*;
        for kind in [Memory, Storage, Continue, Unavailable, InvalidData, Source, GenerationChanged, Interrupted] {
            let error = PruningImportError::PruningUtxoResourceWait(h(1), kind, "same message".into());
            assert_eq!(same_utxo_step(h(1), &error), matches!(kind, Memory | Storage));
            assert!(!same_utxo_step(h(2), &error));
            let protocol = ProtocolError::from(error);
            assert!(protocol.is_local_native_resource_unavailable());
            assert!(!protocol.can_send_outgoing_message());
        }
        assert!(!same_utxo_step(h(1), &PruningImportError::PruningPointImportContextUnavailable(h(1), "same message".into())));
        assert!(!same_utxo_step(h(1), &PruningImportError::PruningValidationInterrupted));
        let invalid = PruningImportError::PruningUtxoLocalDataInvalid(h(1), "same message".into());
        assert!(!same_utxo_step(h(1), &invalid));
        let invalid = ProtocolError::from(invalid);
        assert!(!invalid.is_local_native_resource_unavailable());
        assert!(!invalid.can_send_outgoing_message());
    }

    fn fixture() -> (Fence, Header) {
        let mut header = Header::from_precomputed_hash(h(1), vec![h(2)]);
        header.daa_score = 10;
        header.blue_score = 16;
        header.hash = hashing::header::hash(&header);
        (Fence { block: header.hash, daa: 10, blue: 16, utxo: header.utxo_commitment, evm: header.evm_commitment_root, activation: 20 }, header)
    }

    #[test]
    fn missing_locator_needs_exact_bootstrap_or_retained_replay() {
        let (f, _) = fixture();
        assert_eq!(f.route(f.block, h(2), None, true, false, false), Route::Bootstrap);
        assert_eq!(f.route(h(3), h(2), None, true, false, false), Route::Wait);
        assert_eq!(f.route(h(3), h(2), None, true, true, true), Route::Replay(f.block));
        assert_eq!(f.route(h(3), h(2), Some(h(4)), true, false, true), Route::Replay(h(4)));
        assert_eq!(f.route(f.block, h(2), Some(f.block), true, false, false), Route::Bootstrap);
    }

    #[test]
    fn resume_only_at_unactivated_origin_and_never_over_active_gc2() {
        let (f, _) = fixture();
        assert_eq!(f.route(f.block, f.block, None, false, false, false), Route::Resume);
        assert_eq!(f.route(f.block, f.block, Some(h(4)), false, false, false), Route::Resume);
        assert_eq!(f.route(h(3), f.block, Some(h(4)), false, false, false), Route::Wait);
        for local in [f.block, h(2)] {
            assert_eq!(f.route(f.block, local, None, false, true, true), Route::Wait);
            assert_eq!(f.route(f.block, local, None, true, false, true), Route::Wait);
        }
    }

    #[tokio::test]
    async fn interrupted_origin_reopens_only_the_audited_local_import_without_a_published_sink() {
        use kaspa_consensus_core::{
            api::ConsensusApi,
            errors::consensus::{ConsensusError, ConsensusResult},
        };
        use kaspa_consensusmanager::{ConsensusInstance, SessionLock};
        use std::sync::Arc;
        struct Import {
            header: Header,
            allowed: bool,
        }
        impl ConsensusApi for Import {
            fn get_virtual_daa_score(&self) -> u64 {
                0
            }
            fn pruning_point(&self) -> BlockHash {
                self.header.hash
            }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                Some(9)
            }
            fn pruning_import_status(&self) -> PruningImportResult<(kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool)> {
                Ok((kaspa_consensus_core::pruning::PruningImportSessionStateV1 {
                    epoch: 7, active: Some(PruningImportSessionV1 { epoch: 7, point: self.header.hash }), ..Default::default()
                }, false))
            }
            fn is_pruning_point_anticone_fully_synced(&self) -> bool {
                true
            }
            fn get_header(&self, hash: BlockHash) -> ConsensusResult<Arc<Header>> {
                if hash != self.header.hash {
                    return Err(ConsensusError::HeaderNotFound(hash));
                }
                Ok(Arc::new(self.header.clone()))
            }
            fn gc2_pruned_bootstrap_allowed_v1(&self, point: BlockHash) -> bool {
                self.allowed && point == self.header.hash
            }
        }
        let (f, header) = fixture();
        let mut relay = header.clone();
        relay.daa_score = f.activation;
        for allowed in [true, false] {
            let instance = ConsensusInstance::new(SessionLock::new(), Arc::new(Import { header: header.clone(), allowed }));
            let session = instance.unguarded_session();
            let route = f.select(&session, &relay, None, f.block).await;
            if allowed {
                assert!(matches!(route, Ok(Some(IbdType::Sync {
                        highest_known_syncer_chain_hash, is_utxo_stable: false, is_pp_anticone_synced: true
                    })) if highest_known_syncer_chain_hash == f.block));
            } else {
                assert!(matches!(route,Err(e) if e.is_local_native_resource_unavailable()));
            }
            assert!(f.select(&session, &relay, Some(h(5)), h(4)).await.is_err());
        }
    }

    #[tokio::test]
    async fn replay_and_bootstrap_discard_same_point_generation_changes() {
        use kaspa_consensus_core::{
            api::ChainHistoryScopeV1, errors::consensus::ConsensusResult, pruning::PruningImportSessionStateV1,
        };
        use kaspa_consensusmanager::{ConsensusInstance, SessionLock};
        use std::sync::{Arc, atomic::{AtomicU64, Ordering::SeqCst}};

        struct View {
            complete: bool,
            switch: bool,
            generation_reads: AtomicU64,
            epoch_reads: AtomicU64,
        }
        impl ConsensusApi for View {
            fn get_virtual_daa_score(&self) -> u64 { if self.complete { 20 } else { 0 } }
            fn checked_pruning_point_v1(&self) -> ConsensusResult<BlockHash> { Ok(h(7)) }
            fn is_pruning_point_anticone_fully_synced(&self) -> bool { self.complete }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                let previous = self.generation_reads.fetch_add(1, SeqCst);
                Some(9 + u64::from(self.complete && self.switch && previous >= 2))
            }
            fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
                let previous = self.epoch_reads.fetch_add(1, SeqCst);
                let epoch = 3 + u64::from(!self.complete && self.switch && previous > 0);
                Ok((PruningImportSessionStateV1 { epoch, ..Default::default() }, self.complete))
            }
            fn virtual_chain_stamp_v1(&self) -> ConsensusResult<Option<VirtualChainStampV1>> {
                assert!(self.complete);
                Ok(Some(VirtualChainStampV1 {
                    sink: h(4),
                    generation: 9 + u64::from(self.switch && self.generation_reads.load(SeqCst) > 2),
                    history: ChainHistoryScopeV1 { import_epoch: 3, pruning_point: h(7) },
                    retention_root: h(1),
                }))
            }
            fn gc2_pruned_bootstrap_allowed_v1(&self, _: BlockHash) -> bool { true }
        }
        let (f, mut relay) = fixture();
        relay.daa_score = f.activation;
        for complete in [false, true] {
            for switch in [false, true] {
                let instance = ConsensusInstance::new(SessionLock::new(), Arc::new(View {
                    complete, switch, generation_reads: AtomicU64::new(0), epoch_reads: AtomicU64::new(0),
                }));
                let route = f.select(&instance.unguarded_session(), &relay, Some(h(4)), f.block).await;
                if switch {
                    assert!(matches!(route, Err(ProtocolError::ConsensusError(ConsensusError::History(HistoryReadV1::GenerationChanged, _)))));
                } else if complete {
                    assert!(matches!(route, Ok(Some(IbdType::Sync { highest_known_syncer_chain_hash, .. })) if highest_known_syncer_chain_hash == h(4)));
                } else {
                    assert!(matches!(route, Ok(None)));
                }
            }
        }
    }

    #[tokio::test]
    async fn checkpoint_probe_uses_one_local_window_and_preserves_typed_history() {
        use kaspa_consensusmanager::{ConsensusInstance, SessionLock};
        use std::sync::Arc;
        struct Read(bool, HistoryReadV1);
        impl ConsensusApi for Read {
            fn gc2_checkpoint_window_open_v1(&self) -> bool { self.0 }
            fn gc2_checkpoint_ready_v1(&self) -> std::io::Result<()> {
                Err(std::io::Error::other(ConsensusError::History(self.1, "same detail".into())))
            }
        }
        for open in [true, false] {
            for kind in [HistoryReadV1::Unavailable, HistoryReadV1::InvalidData, HistoryReadV1::GenerationChanged, HistoryReadV1::Interrupted] {
                let instance = ConsensusInstance::new(SessionLock::new(), Arc::new(Read(open, kind)));
                let session = instance.unguarded_session();
                Checkpoint(false).at_start(&session).unwrap();
                assert!(matches!(Checkpoint(true).at_start(&session),
                    Err((window, ProtocolError::ConsensusError(ConsensusError::History(reason, _)))) if window == open && reason == kind));
            }
        }
    }

    #[test]
    fn proof_endpoint_must_reopen_adopted_hash_scores_and_version() {
        let (f, header) = fixture();
        let mut relay = header.clone();
        relay.daa_score = f.activation;
        f.check_header(&header, f.block, &relay).unwrap();
        assert!(f.check_header(&header, h(5), &relay).is_err());
        assert!(Fence { blue: 17, ..f }.check_header(&header, f.block, &relay).is_err());
        assert!(Fence { daa: 11, ..f }.check_header(&header, f.block, &relay).is_err());
        let mut altered = header.clone();
        altered.timestamp += 1;
        assert!(f.check_header(&altered, f.block, &relay).is_err());
        altered.version = GC2_HEADER_VERSION;
        altered.hash = hashing::header::hash(&altered);
        assert!(Fence { block: altered.hash, ..f }.check_header(&altered, altered.hash, &relay).is_err());
        let mut earlier = header.clone();
        earlier.blue_score -= 1;
        earlier.hash = hashing::header::hash(&earlier);
        f.check_header(&earlier, earlier.hash, &header).unwrap();
        assert!(f.check_header(&earlier, earlier.hash, &relay).is_err());
        assert!(f.check_header(&relay, relay.hash, &header).is_err());
    }
}
