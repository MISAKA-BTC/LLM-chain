//!
//! In v6 of the P2P protocol we dropped the filling of DAA and GHOSTDAG indices for each trusted entry
//! since the syncee no longer uses them in the rusty-kaspa design where the full sub-DAG is sent
//!

use itertools::Itertools;
use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::ProtocolError,
    convert::header::HeaderFormat,
    dequeue, dequeue_with_request_id, make_response,
    pb::{
        BlockWithTrustedDataV4Message, DoneBlocksWithTrustedDataMessage, PruningPointsMessage, TrustedDataMessage,
        kaspad_message::Payload,
    },
};
use log::{debug, info};
use std::{sync::Arc, time::Instant};

use crate::{flow_context::FlowContext, flow_trait::Flow, ibd::IBD_BATCH_SIZE};

pub struct PruningPointAndItsAnticoneRequestsFlow {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming_route: IncomingRoute,
    header_format: HeaderFormat,
}

#[async_trait::async_trait]
impl Flow for PruningPointAndItsAnticoneRequestsFlow {
    fn router(&self) -> Option<Arc<Router>> {
        Some(self.router.clone())
    }

    async fn start(&mut self) -> Result<(), ProtocolError> {
        self.start_impl().await
    }
}

impl PruningPointAndItsAnticoneRequestsFlow {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming_route: IncomingRoute, header_format: HeaderFormat) -> Self {
        Self { ctx, router, incoming_route, header_format }
    }

    async fn start_impl(&mut self) -> Result<(), ProtocolError> {
        loop {
            let (_, request_id) = dequeue_with_request_id!(self.incoming_route, Payload::RequestPruningPointAndItsAnticone)?;
            debug!("Got request for pruning point and its anticone");

            let consensus = self.ctx.consensus();
            let mut session = consensus.session().await;

            let history_started = Instant::now();
            let pp_headers = session.async_pruning_point_headers().await;
            let point = pp_headers.last().map(|header| header.hash);
            self.router
                .enqueue(make_response!(
                    Payload::PruningPoints,
                    PruningPointsMessage {
                        headers: pp_headers.into_iter().map(|header| (self.header_format, &*header).into()).collect()
                    },
                    request_id
                ))
                .await?;

            info!("IBD trusted data peer={} point={point:?} stage=history_enqueued elapsed_ms={}", self.router, history_started.elapsed().as_millis());
            let build_started = Instant::now();
            let trusted_data = session.async_get_pruning_point_anticone_and_trusted_data().await;
            info!("IBD trusted data peer={} point={point:?} stage=source_build elapsed_ms={} ok={}",
                self.router, build_started.elapsed().as_millis(), trusted_data.is_ok());
            let trusted_data = trusted_data?;
            let prepare_started = Instant::now();
            let message = TrustedDataMessage {
                daa_window: trusted_data
                    .daa_window_blocks
                    .iter()
                    .map(|daa_block| (self.header_format, daa_block).into())
                    .collect_vec(),
                ghostdag_data: trusted_data.ghostdag_blocks.iter().map(|gd| gd.into()).collect_vec(),
            };
            let prepare_ms = prepare_started.elapsed().as_millis();
            let enqueue_started = Instant::now();
            let result = self.router
                .enqueue(make_response!(
                    Payload::TrustedData,
                    message,
                    request_id
                ))
                .await;
            // Enqueue includes local transport admission. It does not report when
            // the codec or socket sent the message, or when the peer received it.
            info!("IBD trusted data peer={} point={point:?} stage=source_enqueue prepare_ms={prepare_ms} elapsed_ms={} ok={} daa={} ghostdag={} anticone={}",
                self.router, enqueue_started.elapsed().as_millis(), result.is_ok(),
                trusted_data.daa_window_blocks.len(), trusted_data.ghostdag_blocks.len(), trusted_data.anticone.len());
            result?;

            for hashes in trusted_data.anticone.chunks(IBD_BATCH_SIZE) {
                for &hash in hashes {
                    let block = session.async_get_block(hash).await?;
                    self.router
                        .enqueue(make_response!(
                            Payload::BlockWithTrustedDataV4,
                            // No need to send window indices in v6
                            BlockWithTrustedDataV4Message { block: Some((self.header_format, &block).into()), ..Default::default() },
                            request_id
                        ))
                        .await?;
                }

                if hashes.len() == IBD_BATCH_SIZE {
                    // No timeout here, as we don't care if the syncee takes its time computing,
                    // since it only blocks this dedicated flow
                    drop(session); // Avoid holding the session through dequeue calls
                    dequeue!(self.incoming_route, Payload::RequestNextPruningPointAndItsAnticoneBlocks)?;
                    session = consensus.session().await;
                }
            }

            self.router
                .enqueue(make_response!(Payload::DoneBlocksWithTrustedData, DoneBlocksWithTrustedDataMessage {}, request_id))
                .await?;
            debug!("Finished sending pruning point anticone")
        }
    }
}
