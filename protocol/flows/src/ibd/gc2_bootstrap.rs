//! GC2 adoption authorizes one pre-activation replay origin. It does not
//! authorize the peer's current GC2 pruning point as a replacement ledger.
use super::flow::{IbdType, import_context_header};
use kaspa_consensus_core::{
    BlockHash,
    api::ConsensusApi,
    blockstatus::BlockStatus,
    config::params::Params,
    errors::pruning::{PruningImportError, PruningImportResult},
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
    pub(super) fn check(self, api: &dyn ConsensusApi) -> Result<(), ProtocolError> {
        if self.0 {
            api.gc2_checkpoint_ready_v1()
                .map_err(|err| ProtocolError::LocalNativeResourceUnavailable(format!("GC2 checkpoint hold: {err}")))?;
        }
        Ok(())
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
            if self.0 {
                api.gc2_checkpoint_ready_v1().map_err(|err| {
                    PruningImportError::PruningPointImportContextUnavailable(point, format!("GC2 checkpoint hold: {err}"))
                })?;
            }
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

    /// None rejoins the normal proof/catch-up algorithm, including its work,
    /// finality and fork-choice checks. No implicit common genesis is invented.
    pub(super) async fn select(
        self,
        consensus: &ConsensusProxy,
        relay: &Header,
        shared: Option<BlockHash>,
        peer: BlockHash,
    ) -> Result<Option<IbdType>, ProtocolError> {
        let stable = consensus.async_is_pruning_utxoset_stable().await;
        let anticone = consensus.async_is_pruning_point_anticone_fully_synced().await;
        let complete = stable && anticone;
        // During recovery the old sink header may have gone away. Do not
        // call the infallible timestamp getter before the import finishes.
        let virtual_daa = consensus.clone().spawn_blocking(|api| api.get_virtual_daa_score()).await;
        let selected = if complete { Some(consensus.async_get_sink().await) } else { None };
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
        let local = consensus.async_pruning_point().await;
        let retained = if complete
            && (shared.is_none() || !local_active && peer == self.block)
            && consensus.async_get_block_status(self.block).await == Some(BlockStatus::StatusUTXOValid)
        {
            let header = import_context_header(consensus, self.block).await?;
            self.check_header(&header, self.block, relay)?;
            let sink = selected.ok_or_else(|| self.unavailable("GC2 replay has no stable selected sink"))?;
            sink == self.block
                || consensus
                    .async_is_chain_ancestor_of(self.block, sink)
                    .await
                    .map_err(|_| self.unavailable("GC2 bootstrap ancestry is not locally available"))?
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
        // A resume may legitimately have no published sink. In either
        // case never combine a locator from one import with another's
        // stability flags or a different selected history.
        if local != consensus.async_pruning_point().await
            || stable != consensus.async_is_pruning_utxoset_stable().await
            || anticone != consensus.async_is_pruning_point_anticone_fully_synced().await
        {
            return Err(self.unavailable("GC2 pruning import changed while selecting the replay route"));
        }
        if let Some(sink) = selected
            && sink != consensus.async_get_sink().await
        {
            return Err(self.unavailable("GC2 selected history changed while choosing the replay locator"));
        }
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
            fn is_pruning_utxoset_stable(&self) -> bool {
                false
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
