//! A pending result can span a pool lookup, canonical reads and CPU-heavy replay.
//! A new consensus can start at the same publication number, and an import can
//! finish without changing that number. Check all three identities on return.
use kaspa_consensus_core::api::ConsensusApi;
use kaspa_consensusmanager::{ConsensusManager, ConsensusProxy};
use kaspa_eth_rpc::{EthResult, EthRpcError};
use std::sync::{Arc, Weak};

#[derive(PartialEq, Eq)]
struct Publication {
    generation: u64,
    import_epoch: u64,
}

fn unavailable() -> EthRpcError {
    EthRpcError::server("pending publication changed or unavailable, retry")
}

async fn publication(manager: &Arc<ConsensusManager>, session: &ConsensusProxy) -> EthResult<Publication> {
    // Metadata may require storage I/O. Sample it between two generation
    // checks. Recheck manager identity after the blocking task rejoins.
    let owner = manager.clone();
    let observed = session
        .clone()
        .spawn_blocking(move |api| {
            if !owner.is_current_consensus_v1(api) || api.is_consensus_in_transitional_ibd_state() {
                return Err(unavailable());
            }
            let generation = api.palw_producer_read_generation_v1().ok_or_else(unavailable)?;
            let (state, stable, anticone) = api.checked_pruning_import_v1().map_err(|_| unavailable())?;
            if !stable || !anticone || state.active.is_some() || state.utxos_started || state.utxos_imported {
                return Err(unavailable());
            }
            Ok(Publication { generation, import_epoch: state.epoch })
        })
        .await?;
    if !session.with_consensus_api_v1(|api| {
        api.palw_producer_read_generation_v1() == Some(observed.generation) && manager.is_current_consensus_v1(api)
    }) {
        return Err(unavailable());
    }
    Ok(observed)
}

pub(super) struct PendingRead {
    manager: Arc<ConsensusManager>,
    // Keep identity across a simulation without pinning the database or
    // holding a pruning read lock during the CPU-bound operation.
    source: Weak<dyn ConsensusApi>,
    initial: Publication,
}

impl PendingRead {
    pub(super) async fn begin(manager: &Arc<ConsensusManager>, session: &ConsensusProxy) -> EthResult<Self> {
        Ok(Self { manager: manager.clone(), source: session.weak_consensus_api_v1(), initial: publication(manager, session).await? })
    }

    pub(super) async fn check(&self, session: &ConsensusProxy) -> EthResult<()> {
        if !self.source.ptr_eq(&session.weak_consensus_api_v1()) || publication(&self.manager, session).await? != self.initial {
            return Err(unavailable());
        }
        Ok(())
    }
}

/// Use only after the initial session has been consumed by the read. Do not
/// acquire a second session while a pruning writer could be waiting on us.
pub(super) async fn finish<T>(read: Option<PendingRead>, result: EthResult<T>) -> EthResult<T> {
    if let Some(read) = read {
        let session = read.manager.consensus().session().await;
        read.check(&session).await?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        BlockHash,
        errors::consensus::{ConsensusError, ConsensusResult},
        pruning::{PruningImportSessionStateV1, PruningImportSessionV1},
    };
    use kaspa_consensusmanager::ConsensusCtl;
    use std::{sync::Mutex, thread::JoinHandle};

    struct State {
        generation: Option<u64>,
        import: PruningImportSessionStateV1,
        stable: bool,
        anticone: bool,
        transitional: bool,
        unreadable: bool,
        advance_during_import_read: bool,
    }

    struct Reader(Mutex<State>);

    impl ConsensusCtl for Reader {
        fn start(&self) -> Vec<JoinHandle<()>> {
            unreachable!()
        }
        fn stop(&self) {
            unreachable!()
        }
        fn make_active(&self) {
            unreachable!()
        }
    }

    impl ConsensusApi for Reader {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            self.0.lock().unwrap().generation
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            self.0.lock().unwrap().transitional
        }
        fn checked_pruning_import_v1(&self) -> ConsensusResult<(PruningImportSessionStateV1, bool, bool)> {
            let mut state = self.0.lock().unwrap();
            if state.unreadable {
                return Err(ConsensusError::GeneralOwned("import metadata unavailable".into()));
            }
            if state.advance_during_import_read {
                state.generation = Some(8);
            }
            Ok((state.import.clone(), state.stable, state.anticone))
        }
    }

    fn fixture() -> (Arc<ConsensusManager>, Arc<Reader>) {
        let reader = Arc::new(Reader(Mutex::new(State {
            generation: Some(7),
            import: PruningImportSessionStateV1 { epoch: 3, ..Default::default() },
            stable: true,
            anticone: true,
            transitional: false,
            unreadable: false,
            advance_during_import_read: false,
        })));
        (Arc::new(ConsensusManager::from_consensus(reader.clone())), reader)
    }

    #[tokio::test]
    async fn matching_generation_and_epoch_do_not_authorize_a_replaced_instance() {
        let (manager, _) = fixture();
        let (other, _) = fixture();
        let original = manager.consensus().session().await;
        let replacement = other.consensus().session().await;
        assert!(PendingRead::begin(&other, &original).await.is_err());
        let read = PendingRead::begin(&manager, &original).await.unwrap();
        assert!(read.check(&replacement).await.is_err());
    }

    #[tokio::test]
    async fn pending_rejects_unavailable_and_partial_imports_at_either_boundary() {
        let failures: &[fn(&mut State)] = &[
            |s| s.transitional = true,
            |s| s.unreadable = true,
            |s| s.generation = None,
            |s| s.stable = false,
            |s| s.anticone = false,
            |s| s.import.active = Some(PruningImportSessionV1 { point: BlockHash::from_u64_word(4), epoch: 3 }),
            |s| s.import.utxos_started = true,
            |s| s.import.utxos_imported = true,
        ];
        for fail in failures {
            let (manager, reader) = fixture();
            let session = manager.consensus().session().await;
            let read = PendingRead::begin(&manager, &session).await.unwrap();
            fail(&mut reader.0.lock().unwrap());
            assert!(read.check(&session).await.is_err());
            assert!(PendingRead::begin(&manager, &session).await.is_err());
        }
    }

    #[tokio::test]
    async fn completed_import_invalidates_an_empty_pending_result_at_same_generation() {
        let (manager, reader) = fixture();
        let read = PendingRead::begin(&manager, &manager.consensus().session().await).await.unwrap();
        reader.0.lock().unwrap().import.epoch += 1;
        assert!(finish(Some(read), Ok(None::<u64>)).await.is_err());
    }

    #[tokio::test]
    async fn publication_change_during_metadata_or_after_replay_invalidates_result() {
        let (manager, reader) = fixture();
        let read = PendingRead::begin(&manager, &manager.consensus().session().await).await.unwrap();
        reader.0.lock().unwrap().advance_during_import_read = true;
        assert!(PendingRead::begin(&manager, &manager.consensus().session().await).await.is_err());
        assert!(finish(Some(read), Ok(0u64)).await.is_err());
    }

    #[tokio::test]
    async fn stable_zero_and_absence_survive_pending_checks() {
        let (manager, _) = fixture();
        for result in [Some(0u64), None] {
            let read = PendingRead::begin(&manager, &manager.consensus().session().await).await.unwrap();
            assert_eq!(finish(Some(read), Ok(result)).await.unwrap(), result);
        }
        assert_eq!(finish(None, Ok(9u64)).await.unwrap(), 9);
    }
}
