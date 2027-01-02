use crate::{flow_context::FlowContext, flow_trait::Flow};
use kaspa_consensus_core::errors::consensus::ConsensusError;
use kaspa_core::debug;
use kaspa_p2p_lib::{
    IncomingRoute, Router, common::ProtocolError, convert::header::HeaderFormat, dequeue_with_request_id, make_response,
    pb::kaspad_message::Payload,
};
use std::sync::Arc;

pub struct HandleIbdBlockRequests {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming_route: IncomingRoute,
    header_format: HeaderFormat,
}

#[async_trait::async_trait]
impl Flow for HandleIbdBlockRequests {
    fn router(&self) -> Option<Arc<Router>> {
        Some(self.router.clone())
    }

    async fn start(&mut self) -> Result<(), ProtocolError> {
        self.start_impl().await
    }
}

impl HandleIbdBlockRequests {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming_route: IncomingRoute, header_format: HeaderFormat) -> Self {
        Self { ctx, router, incoming_route, header_format }
    }

    async fn start_impl(&mut self) -> Result<(), ProtocolError> {
        loop {
            let (msg, request_id) = dequeue_with_request_id!(self.incoming_route, Payload::RequestIbdBlocks)?;
            let hashes: Vec<_> = msg.try_into()?;
            if hashes.len() > crate::ibd::MAX_REQUEST_HASHES {
                return Err(ProtocolError::Other("RequestIbdBlocks: number of requested hashes exceeds the limit"));
            }

            debug!("got request for {} IBD blocks", hashes.len());
            let session = self.ctx.consensus().unguarded_session();

            for hash in hashes {
                let block = match session.async_get_block(hash).await {
                    Ok(block) => block,
                    Err(ConsensusError::BlockNotFound(_)) => {
                        session
                            .clone()
                            .spawn_blocking(move |consensus| {
                                let mut block = consensus.palw_qf1_source_body(hash)?;
                                // Court retains the committed transaction body. IBD must also serve the EVM bytes.
                                let payload = consensus.get_block_evm_payload(hash)?;
                                if !kaspa_consensus_core::evm::evm_payload_matches_header(&block.header, &payload) {
                                    return Err(ConsensusError::MissingData(hash));
                                }
                                block.evm_payload = Arc::new(payload);
                                Ok(block)
                            })
                            .await?
                    }
                    Err(error) => return Err(error.into()),
                };
                self.router.enqueue(make_response!(Payload::IbdBlock, (self.header_format, &block).into(), request_id)).await?;
            }
        }
    }
}
