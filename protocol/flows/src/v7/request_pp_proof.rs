use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::time::Instant;

use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::ProtocolError,
    convert::{
        header::HeaderFormat,
        pruning::{ProofSender, legacy_proof_response},
    },
    make_response,
    pb::kaspad_message::Payload,
    unwrap_message_with_request_id,
};
use log::debug;

use crate::{flow_context::FlowContext, flow_trait::Flow};

pub struct RequestPruningPointProofFlow {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming_route: IncomingRoute,
    header_format: HeaderFormat,
}

#[async_trait::async_trait]
impl Flow for RequestPruningPointProofFlow {
    fn router(&self) -> Option<Arc<Router>> {
        Some(self.router.clone())
    }

    async fn start(&mut self) -> Result<(), ProtocolError> {
        self.start_impl().await
    }
}

impl RequestPruningPointProofFlow {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming_route: IncomingRoute, header_format: HeaderFormat) -> Self {
        Self { ctx, router, incoming_route, header_format }
    }

    async fn start_impl(&mut self) -> Result<(), ProtocolError> {
        // Ordinary IBD and the challenger have independent response routes.
        // Expire abandoned pulls even when this peer stops requesting proofs.
        let mut sessions: HashMap<u32, (Instant, ProofSender)> = HashMap::new();
        loop {
            sessions.retain(|_, (deadline, _)| *deadline > Instant::now());
            let incoming = match sessions.values().map(|(deadline, _)| *deadline).min() {
                Some(deadline) => match tokio::time::timeout_at(deadline, self.incoming_route.recv()).await {
                    Ok(msg) => msg,
                    Err(_) => continue,
                },
                None => self.incoming_route.recv().await,
            };
            let (request, request_id) = unwrap_message_with_request_id!(incoming, Payload::RequestPruningPointProof)?;
            let (response, done) = if request.offset == 0 {
                sessions.remove(&request_id);
                if request.stream_id != 0 && sessions.len() >= 2 {
                    return Err(ProtocolError::Other("too many active pruning proof streams"));
                }
                let deadline = Instant::now() + Duration::from_secs(600);
                let proof = self.ctx.consensus().unguarded_session().async_try_get_pruning_point_proof().await?;
                if request.stream_id == 0 {
                    (legacy_proof_response(self.header_format, &proof, request_id)?, true)
                } else {
                    let mut sender = ProofSender::new(self.header_format, proof, request.stream_id)?;
                    let result = sender.pull(request)?;
                    if !result.1 {
                        sessions.insert(request_id, (deadline, sender));
                    }
                    result
                }
            } else {
                let (deadline, sender) = sessions.get_mut(&request_id).ok_or(ProtocolError::Other("unknown pruning proof stream"))?;
                if *deadline <= Instant::now() {
                    return Err(ProtocolError::Other("expired pruning proof stream"));
                }
                sender.pull(request)?
            };
            if done {
                sessions.remove(&request_id);
            }
            self.router.enqueue(make_response!(Payload::PruningPointProof, response, request_id)).await?;
            if done {
                debug!("Sent pruning point proof");
            }
        }
    }
}
