use crate::{flow_context::FlowContext, flow_trait::Flow};
use kaspa_consensus_core::{BlockHash, api::ConsensusApi, errors::consensus::ConsensusResult};
use kaspa_core::debug;
use kaspa_p2p_lib::{
    IncomingRoute, Router, common::ProtocolError, dequeue_with_request_id, make_response, pb::{BlockBodyMessage, kaspad_message::Payload},
};
use std::sync::Arc;

pub struct HandleBlockBodyRequests {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming_route: IncomingRoute,
}

#[async_trait::async_trait]
impl Flow for HandleBlockBodyRequests {
    fn router(&self) -> Option<Arc<Router>> {
        Some(self.router.clone())
    }

    async fn start(&mut self) -> Result<(), ProtocolError> {
        self.start_impl().await
    }
}

impl HandleBlockBodyRequests {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming_route: IncomingRoute) -> Self {
        Self { ctx, router, incoming_route }
    }

    async fn start_impl(&mut self) -> Result<(), ProtocolError> {
        loop {
            let (msg, request_id) = dequeue_with_request_id!(self.incoming_route, Payload::RequestBlockBodies)?;
            let hashes: Vec<_> = msg.try_into()?;
            if hashes.len() > crate::ibd::MAX_REQUEST_HASHES {
                return Err(ProtocolError::Other("RequestBlockBodies: number of requested hashes exceeds the limit"));
            }
            debug!("got request for {} blocks bodies", hashes.len());
            let session = self.ctx.consensus().unguarded_session();

            for hash in hashes {
                // One blocking dispatch per response. Convert before enqueue so backpressure
                // retains only the wire message, never the store body and EVM payload as well.
                let response = session.clone().spawn_blocking(move |c| compact_body_response(c, hash)).await?;
                self.router.enqueue(make_response!(Payload::BlockBody, response, request_id)).await?;
            }
        }
    }
}

fn compact_body_response(consensus: &dyn ConsensusApi, hash: BlockHash) -> ConsensusResult<BlockBodyMessage> {
    let body = consensus.get_block_body(hash)?;
    let payload = consensus.get_block_evm_payload(hash)?;
    Ok((body.as_ref(), &payload).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{block::BlockTransactionsV3, evm::EvmExecutionPayload, tx::Transaction};

    struct Source(Arc<Vec<Transaction>>);

    impl ConsensusApi for Source {
        fn get_block_body(&self, hash: BlockHash) -> ConsensusResult<BlockTransactionsV3> {
            assert_eq!(hash, BlockHash::from_u64_word(8));
            Ok(self.0.clone().into())
        }

        fn get_block_evm_payload(&self, hash: BlockHash) -> ConsensusResult<EvmExecutionPayload> {
            assert_eq!(hash, BlockHash::from_u64_word(8));
            Ok(EvmExecutionPayload { transactions: vec![vec![0xab; 16]], ..Default::default() })
        }
    }

    #[test]
    fn compact_body_response_releases_source_before_enqueue_and_keeps_payload() {
        let source = Source(Arc::new(vec![]));
        let wire = compact_body_response(&source, BlockHash::from_u64_word(8)).unwrap();
        assert_eq!(Arc::strong_count(&source.0), 1);
        let (_, payload): (Vec<Transaction>, EvmExecutionPayload) = wire.try_into().unwrap();
        assert_eq!(payload.transactions, vec![vec![0xab; 16]]);
    }
}
