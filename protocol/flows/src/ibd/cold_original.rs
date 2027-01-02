//! Verify and replenish a reopened consensus’s retained Original and EXEC sources.
use kaspa_consensus_core::{BlockHash, api::ConsensusApi};
use kaspa_consensusmanager::ConsensusProxy;
use kaspa_p2p_lib::common::ProtocolError;
use std::{future::Future, sync::Weak};
use tokio::sync::Mutex;

#[derive(Default)]
pub(crate) struct ColdOriginalRefill(Mutex<Option<(Weak<dyn ConsensusApi>, u64)>>);

impl ColdOriginalRefill {
    pub(super) async fn refill<F: Future<Output = Result<bool, ProtocolError>>>(
        &self,
        session: &ConsensusProxy,
        download: impl FnOnce(BlockHash) -> F,
    ) -> Result<(), ProtocolError> {
        // Other peer flows must remain free to finish IBD while this peer fetches.
        let Ok(mut completed) = self.0.try_lock() else { return Ok(()) };
        let instance = session.weak_consensus_api_v1();
        let Some(view) = stable_view(session).await? else { return Ok(()) };
        if completed.as_ref().is_some_and(|(previous, epoch)| previous.ptr_eq(&instance) && *epoch == view.0)
            && !session.with_consensus_api_v1(|api| api.gc2_material_refill_needed_v1(view.0)) {
            return Ok(());
        }
        // A previous success cannot cover an interrupted recheck, even
        // if the last local hold disappears before the next idle tick.
        *completed = None;
        if download(view.1).await?
            && !session.with_consensus_api_v1(|api| api.gc2_material_refill_needed_v1(view.0))
            && stable_view(session).await? == Some(view) {
            *completed = Some((instance, view.0));
        }
        Ok(())
    }
}

async fn stable_view(session: &ConsensusProxy) -> Result<Option<(u64, BlockHash)>, ProtocolError> {
    session
        .clone()
        .spawn_blocking(|api| {
            let epoch = || -> Result<Option<u64>, ProtocolError> {
                let (state, stable) = api.pruning_import_status()?;
                Ok((stable && state.active.is_none() && !state.utxos_started && !state.utxos_imported).then_some(state.epoch))
            };
            let Some(before) = epoch()? else { return Ok(None) };
            // The session is unguarded. A checked publication may span
            // an import or lack the local resources to verify its sidecar.
            let tip = match api.get_checked_sink_v1().map_err(ProtocolError::from) {
                Err(e) if e.is_local_native_resource_unavailable() => {
                    kaspa_core::debug!("Cold Court publication deferred: {e}");
                    return Ok(None);
                }
                other => other?,
            };
            Ok((epoch()? == Some(before)).then_some((before, tip)))
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::pruning::PruningImportSessionV1;
    use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
    use std::sync::{Arc, Mutex as State};

    #[derive(Default)]
    struct View(State<(PruningImportSessionStateV1, bool)>, State<BlockHash>, State<bool>);
    impl ConsensusApi for View {
        fn gc2_material_refill_needed_v1(&self, _: u64) -> bool {
            *self.2.lock().unwrap()
        }
        fn get_sink(&self) -> BlockHash {
            *self.1.lock().unwrap()
        }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok(self.0.lock().unwrap().clone())
        }
    }

    #[tokio::test]
    async fn court_refill_needs_a_checked_publication_inside_one_import_epoch() {
        use kaspa_consensus_core::errors::consensus::{ConsensusError, ConsensusResult, HistoryReadV1};
        #[derive(Default)]
        struct Changing(State<PruningImportSessionStateV1>, State<usize>);
        impl ConsensusApi for Changing {
            fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
                Ok((self.0.lock().unwrap().clone(), true))
            }
            fn get_checked_sink_v1(&self) -> ConsensusResult<BlockHash> {
                let mut calls = self.1.lock().unwrap();
                *calls += 1;
                match *calls {
                    1 => return Err(ConsensusError::History(HistoryReadV1::Memory, "publication".into())),
                    2 => self.0.lock().unwrap().epoch += 1,
                    3 => return Err(ConsensusError::History(HistoryReadV1::InvalidData, "binding".into())),
                    _ => {}
                }
                Ok(BlockHash::from_u64_word(8))
            }
        }
        let session = ConsensusProxy::new_without_session_guard(Arc::new(Changing::default()));
        assert_eq!(stable_view(&session).await.unwrap(), None);
        assert_eq!(stable_view(&session).await.unwrap(), None);
        assert!(matches!(stable_view(&session).await,
            Err(ProtocolError::ConsensusError(ConsensusError::History(HistoryReadV1::InvalidData, _)))));
        assert_eq!(stable_view(&session).await.unwrap(), Some((1, BlockHash::from_u64_word(8))));
    }

    #[tokio::test]
    async fn retry_unstable_failed_and_changed_imports_on_the_same_peer() {
        let refill = ColdOriginalRefill::default();
        let view = Arc::new(View::default());
        let session = ConsensusProxy::new_without_session_guard(view.clone());
        refill.refill(&session, |_| async { panic!("unstable import") }).await.unwrap();
        {
            let mut state = view.0.lock().unwrap();
            state.1 = true;
            state.0.active = Some(PruningImportSessionV1 { epoch: 0, point: BlockHash::default() });
        }
        refill.refill(&session, |_| async { panic!("active token") }).await.unwrap();
        view.0.lock().unwrap().0.active = None;
        // Drop the network future after it has acquired the lock and started the fetch.
        {
            let (started, ready) = tokio::sync::oneshot::channel();
            let attempt = refill.refill(&session, |_| async {
                started.send(()).unwrap();
                std::future::pending().await
            });
            tokio::select! {
                _ = attempt => panic!("unfinished network download returned"),
                result = ready => result.unwrap(),
            }
        }
        assert!(refill.refill(&session, |_| async { Err(ProtocolError::Other("source unavailable")) }).await.is_err());
        refill
            .refill(&session, |_| async {
                // A simultaneous peer must not stall behind this download.
                refill.refill(&session, |_| async { panic!("concurrent fetch") }).await?;
                view.0.lock().unwrap().0.epoch += 1;
                Ok(true)
            })
            .await
            .unwrap();
        let alternate = BlockHash::from_u64_word(17);
        refill
            .refill(&session, |tip| {
                assert_eq!(tip, BlockHash::default());
                async {
                    *view.1.lock().unwrap() = alternate;
                    Ok(true)
                }
            })
            .await
            .unwrap();
        // A selected tip before public activation must not consume its instance's refill.
        refill.refill(&session, |_| async { Ok(false) }).await.unwrap();
        let mut runs = 0;
        refill
            .refill(&session, |_| async {
                runs += 1;
                Ok(true)
            })
            .await
            .unwrap();
        assert_eq!(runs, 1);
        refill.refill(&session, |_| async { panic!("cache already supplied") }).await.unwrap();
        view.0.lock().unwrap().0.epoch += 1;
        refill
            .refill(&session, |_| async {
                runs += 1;
                Ok(true)
            })
            .await
            .unwrap();
        assert_eq!(runs, 2);
        *view.2.lock().unwrap() = true;
        refill.refill(&session, |_| async {
            *view.2.lock().unwrap() = false;
            runs += 1;
            Ok(true)
        }).await.unwrap();
        assert_eq!(runs, 3);
        *view.2.lock().unwrap() = true;
        refill.refill(&session, |_| async {
            *view.2.lock().unwrap() = false;
            Ok(false)
        }).await.unwrap();
        refill.refill(&session, |_| async { runs += 1; Ok(true) }).await.unwrap();
        assert_eq!(runs, 4);
        let replacement = Arc::new(View(State::new(view.pruning_import_status().unwrap()), State::new(view.get_sink()),State::new(false)));
        let new_session = ConsensusProxy::new_without_session_guard(replacement);
        refill
            .refill(&new_session, |_| async {
                runs += 1;
                Ok(true)
            })
            .await
            .unwrap();
        assert_eq!(runs, 5);
    }
}
