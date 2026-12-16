use crate::{flow_context::FlowContext, flow_trait::Flow};
use kaspa_consensus_core::{BlockHash, api::ConsensusApi, errors::consensus::ConsensusResult};
use kaspa_core::debug;
use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::ProtocolError,
    dequeue_with_request_id, make_response,
    pb::{BlockBodyMessage, kaspad_message::Payload},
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

            let router = &self.router;
            send_body_batch(hashes, |hash| {
                let session = session.clone();
                async move {
                    let response = session.spawn_blocking(move |c| compact_body_response(c, hash)).await?;
                    router.enqueue(make_response!(Payload::BlockBody, response, request_id)).await
                }
            })
            .await?;
        }
    }
}

// Router refuses local byte admission before queue insertion. A concurrent native
// reservation can briefly consume the shared host allowance. Drop the failed
// response before waiting and rebuild only that hash, with the original request ID.
// Share the retry allowance across the whole request, not per body.
async fn send_body_batch<F, Fut>(hashes: Vec<BlockHash>, mut send: F) -> Result<(), ProtocolError>
where
    F: FnMut(BlockHash) -> Fut,
    Fut: std::future::Future<Output = Result<(), ProtocolError>>,
{
    let mut delays_ms = [100, 200, 400].into_iter();
    for hash in hashes {
        loop {
            match send(hash).await {
                Ok(()) => break,
                Err(error @ ProtocolError::LocalTransportCapacityUnavailable(_)) => {
                    let Some(delay) = delays_ms.next() else { return Err(error) };
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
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

    #[tokio::test]
    async fn transient_body_refusal_preserves_batch_order_without_replaying_accepted_bodies() {
        let hashes: Vec<_> = (1..=99).map(BlockHash::from_u64_word).collect();
        let mut accepted = vec![];
        let mut attempts = 0;
        send_body_batch(hashes.clone(), |hash| {
            attempts += 1;
            std::future::ready(if attempts == 50 {
                Err(ProtocolError::LocalTransportCapacityUnavailable("pending native reservation".into()))
            } else {
                accepted.push(hash);
                Ok(())
            })
        })
        .await
        .unwrap();
        assert_eq!(attempts, 100);
        assert_eq!(accepted, hashes);
    }

    #[tokio::test]
    async fn body_retry_limit_is_shared_across_the_request() {
        let hashes: Vec<_> = (1..=3).map(BlockHash::from_u64_word).collect();
        let mut seen = vec![];
        let result = send_body_batch(hashes.clone(), |hash| {
            seen.push(hash);
            std::future::ready(if seen.len() == 2 {
                Ok(())
            } else {
                Err(ProtocolError::LocalTransportCapacityUnavailable("busy".into()))
            })
        })
        .await;
        assert!(matches!(result, Err(ProtocolError::LocalTransportCapacityUnavailable(_))));
        assert_eq!(seen, [hashes[0], hashes[0], hashes[1], hashes[1], hashes[1]]);
    }

    #[tokio::test]
    async fn closed_body_route_is_never_retried() {
        let mut calls = 0;
        let result = send_body_batch(vec![BlockHash::from_u64_word(1)], |_| {
            calls += 1;
            std::future::ready(Err(ProtocolError::ConnectionClosed))
        })
        .await;
        assert!(matches!(result, Err(ProtocolError::ConnectionClosed)));
        assert_eq!(calls, 1);
    }
}
