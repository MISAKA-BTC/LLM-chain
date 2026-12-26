use crate::{flow_context::FlowContext, flow_trait::Flow, ibd::IBD_BATCH_SIZE};
use itertools::Itertools;
use kaspa_consensus_core::BlockHash; // PR-9.5e: block hashes are Hash64
use kaspa_consensus_core::{
    errors::consensus::ConsensusError,
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_consensusmanager::ConsensusInstance;
use kaspa_core::debug;
use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::ProtocolError,
    dequeue, make_message,
    pb::{
        DonePruningPointUtxoSetChunksMessage, PruningPointUtxoSetChunkMessage, UnexpectedPruningPointMessage, kaspad_message::Payload,
    },
};
use std::sync::Arc;

const CHUNK_SIZE: usize = 1000;

/// Keep a pruning guard for one DB read, not for encoding, transport, or a
/// whole IBD batch. A same-point re-import has a new durable epoch. Never
/// resume a cursor into that new generation, even for an identical hash.
async fn read_page(
    consensus: &ConsensusInstance,
    point: BlockHash,
    cursor: Option<TransactionOutpoint>,
    pinned: Option<u64>,
) -> Result<(u64, Vec<(TransactionOutpoint, UtxoEntry)>), ProtocolError> {
    consensus
        .session()
        .await
        .spawn_blocking(move |api| {
            let epoch = || -> Result<u64, ProtocolError> {
                let state = api.pruning_import_session()?;
                if state.active.is_some() || pinned.is_some_and(|expected| expected != state.epoch) {
                    return Err(ConsensusError::UnexpectedPruningPoint.into());
                }
                Ok(state.epoch)
            };
            let before = epoch()?;
            // The underlying reader checks the exact position and stable marker
            // under the same metadata lock as its iterator.
            let rows = api.get_pruning_point_utxos(point, cursor, CHUNK_SIZE, cursor.is_some())?;
            if epoch()? != before {
                return Err(ConsensusError::UnexpectedPruningPoint.into());
            }
            Ok((before, rows))
        })
        .await
}

pub struct RequestPruningPointUtxoSetFlow {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming_route: IncomingRoute,
}

#[async_trait::async_trait]
impl Flow for RequestPruningPointUtxoSetFlow {
    fn router(&self) -> Option<Arc<Router>> {
        Some(self.router.clone())
    }

    async fn start(&mut self) -> Result<(), ProtocolError> {
        self.start_impl().await
    }
}

impl RequestPruningPointUtxoSetFlow {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming_route: IncomingRoute) -> Self {
        Self { ctx, router, incoming_route }
    }

    async fn start_impl(&mut self) -> Result<(), ProtocolError> {
        loop {
            let expected_pp = dequeue!(self.incoming_route, Payload::RequestPruningPointUtxoSet)?.try_into()?;
            self.handle_request(expected_pp).await?
        }
    }

    async fn handle_request(&mut self, expected_pp: BlockHash) -> Result<(), ProtocolError> {
        let mut epoch = None;
        let mut from_outpoint = None;
        let mut chunks_sent = 0;

        let consensus = self.ctx.consensus();

        loop {
            let (current, pruning_point_utxos) = match read_page(&consensus, expected_pp, from_outpoint, epoch).await {
                Err(ProtocolError::ConsensusError(ConsensusError::UnexpectedPruningPoint)) => {
                    return self.send_unexpected_pruning_point_message().await;
                }
                res => res,
            }?;
            epoch = Some(current);
            debug!("Retrieved {} UTXOs for pruning point {}", pruning_point_utxos.len(), expected_pp);

            // Send the chunk
            let message = make_message!(
                Payload::PruningPointUtxoSetChunk,
                PruningPointUtxoSetChunkMessage {
                    outpoint_and_utxo_entry_pairs: pruning_point_utxos
                        .iter()
                        .map(|(outpoint, entry)| { (outpoint, entry).into() })
                        .collect_vec()
                }
            );
            if !consensus.unguarded_session().with_consensus_api_v1(|api| self.ctx.consensus_manager.is_current_consensus_v1(api)) {
                return self.send_unexpected_pruning_point_message().await;
            }
            self.router.enqueue(message).await?;

            chunks_sent += 1;
            if chunks_sent % IBD_BATCH_SIZE == 0 {
                dequeue!(self.incoming_route, Payload::RequestNextPruningPointUtxoSetChunk)?;
                // On a terminal batch there will be no next page to detect a
                // reassigned instance or same-point import during the ACK.
                if pruning_point_utxos.len() < CHUNK_SIZE {
                    let valid = consensus
                        .session()
                        .await
                        .spawn_blocking(move |api| {
                            api.pruning_import_status().map(|(state, stable)| {
                                stable && state.active.is_none() && state.epoch == current && api.pruning_point() == expected_pp
                            })
                        })
                        .await?;
                    if !valid
                        || !consensus
                            .unguarded_session()
                            .with_consensus_api_v1(|api| self.ctx.consensus_manager.is_current_consensus_v1(api))
                    {
                        return self.send_unexpected_pruning_point_message().await;
                    }
                }
            }

            // This indicates that there are no more entries to query
            if pruning_point_utxos.len() < CHUNK_SIZE {
                return self.send_done_message(expected_pp).await;
            }

            // Mark the beginning of the next chunk
            from_outpoint = Some(pruning_point_utxos.last().expect("not empty by prev condition").0);
        }
    }

    async fn send_unexpected_pruning_point_message(&mut self) -> Result<(), ProtocolError> {
        self.router.enqueue(make_message!(Payload::UnexpectedPruningPoint, UnexpectedPruningPointMessage {})).await?;
        Ok(())
    }

    async fn send_done_message(&mut self, expected_pp: BlockHash) -> Result<(), ProtocolError> {
        debug!("Finished sending UTXOs for pruning point {}", expected_pp);
        self.router.enqueue(make_message!(Payload::DonePruningPointUtxoSetChunks, DonePruningPointUtxoSetChunksMessage {})).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        api::ConsensusApi,
        errors::consensus::ConsensusResult,
        errors::pruning::PruningImportResult,
        pruning::{PruningImportSessionStateV1, PruningImportSessionV1},
    };
    use kaspa_consensusmanager::SessionLock;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

    #[derive(Default)]
    struct Source {
        epoch: AtomicU64,
        importing: AtomicBool,
        change_during_read: AtomicBool,
        pages: AtomicU64,
    }

    impl ConsensusApi for Source {
        fn pruning_import_session(&self) -> PruningImportResult<PruningImportSessionStateV1> {
            let epoch = self.epoch.load(SeqCst);
            let active = self.importing.load(SeqCst).then_some(PruningImportSessionV1 { point: BlockHash::default(), epoch });
            Ok(PruningImportSessionStateV1 { epoch, active, ..Default::default() })
        }

        fn get_pruning_point_utxos(
            &self,
            _point: BlockHash,
            from: Option<TransactionOutpoint>,
            chunk_size: usize,
            skip_first: bool,
        ) -> ConsensusResult<Vec<(TransactionOutpoint, UtxoEntry)>> {
            assert_eq!(chunk_size, 1000);
            assert_eq!(skip_first, from.is_some());
            self.pages.fetch_add(1, SeqCst);
            if self.change_during_read.load(SeqCst) {
                self.epoch.fetch_add(1, SeqCst);
            }
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn pruning_page_releases_writer_and_fences_same_point_imports() {
        let lock = SessionLock::new();
        let source = Arc::new(Source::default());
        let instance = ConsensusInstance::new(lock.clone(), source.clone());
        let point = BlockHash::from_u64_word(12);
        let (epoch, rows) = read_page(&instance, point, None, None).await.unwrap();
        assert_eq!(epoch, 0);
        let cursor = Some(TransactionOutpoint::new(point, 1));
        read_page(&instance, point, cursor, Some(epoch)).await.unwrap();
        // The writer does not wait on the response or the next 98 reads.
        let writer = source.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = lock.blocking_write();
            writer.epoch.store(1, SeqCst);
        })
        .await
        .unwrap();
        assert!(rows.is_empty());
        assert!(matches!(
            read_page(&instance, point, cursor, Some(epoch)).await,
            Err(ProtocolError::ConsensusError(ConsensusError::UnexpectedPruningPoint))
        ));
        source.importing.store(true, SeqCst);
        assert!(matches!(
            read_page(&instance, point, None, None).await,
            Err(ProtocolError::ConsensusError(ConsensusError::UnexpectedPruningPoint))
        ));
        assert_eq!(source.pages.load(SeqCst), 2);
        source.importing.store(false, SeqCst);
        source.change_during_read.store(true, SeqCst);
        assert!(matches!(
            read_page(&instance, point, None, None).await,
            Err(ProtocolError::ConsensusError(ConsensusError::UnexpectedPruningPoint))
        ));
        source.change_during_read.store(false, SeqCst);
        assert_eq!(read_page(&instance, point, None, None).await.unwrap().0, 2);
    }
}
