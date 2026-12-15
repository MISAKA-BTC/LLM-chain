use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::time::Instant;

use kaspa_consensus_core::pruning::PruningPointProof;
use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::ProtocolError,
    convert::{
        header::HeaderFormat,
        pruning::{ProofSender, legacy_proof_response},
    },
    make_response,
    pb::{PruningPointProofMessage, RequestPruningPointProofMessage, kaspad_message::Payload},
    unwrap_message_with_request_id,
};
use log::debug;

use crate::{flow_context::FlowContext, flow_trait::Flow};

type Stream = (Instant, ProofSender);

fn check_deadline(deadline: Instant, now: Instant) -> Result<(), ProtocolError> {
    if now >= deadline {
        return Err(ProtocolError::Other("expired pruning proof stream"));
    }
    Ok(())
}

// Keep the original deadline even on the last page. Only a successful enqueue
// returns the continuation to the session map.
struct ProofReply {
    message: PruningPointProofMessage,
    deadline: Option<Instant>,
    next: Option<Stream>,
}

impl ProofReply {
    fn first(
        format: HeaderFormat,
        proof: Arc<PruningPointProof>,
        request: RequestPruningPointProofMessage,
        request_id: u32,
        deadline: Instant,
        now: Instant,
    ) -> Result<Self, ProtocolError> {
        if request.stream_id == 0 {
            return Ok(Self { message: legacy_proof_response(format, &proof, request_id)?, deadline: None, next: None });
        }
        check_deadline(deadline, now)?;
        Self::pull((deadline, ProofSender::new(format, proof, request.stream_id)?), request)
    }

    fn pull((deadline, mut sender): Stream, request: RequestPruningPointProofMessage) -> Result<Self, ProtocolError> {
        let (message, done) = sender.pull(request)?;
        Ok(Self { message, deadline: Some(deadline), next: (!done).then_some((deadline, sender)) })
    }

    fn before_enqueue(self, now: Instant) -> Result<(PruningPointProofMessage, Option<Stream>), ProtocolError> {
        if let Some(deadline) = self.deadline {
            check_deadline(deadline, now)?;
        }
        Ok((self.message, self.next))
    }
}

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
        let mut sessions: HashMap<u32, Stream> = HashMap::new();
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
            let reply = if request.offset == 0 {
                sessions.remove(&request_id);
                if request.stream_id != 0 && sessions.len() >= 2 {
                    return Err(ProtocolError::Other("too many active pruning proof streams"));
                }
                let deadline = Instant::now() + Duration::from_secs(600);
                let proof = self.ctx.consensus().unguarded_session().async_try_get_pruning_point_proof().await?;
                ProofReply::first(self.header_format, proof, request, request_id, deadline, Instant::now())?
            } else {
                let stream = sessions.remove(&request_id).ok_or(ProtocolError::Other("unknown pruning proof stream"))?;
                check_deadline(stream.0, Instant::now())?;
                ProofReply::pull(stream, request)?
            };
            let (response, next) = reply.before_enqueue(Instant::now())?;
            self.router.enqueue(make_response!(Payload::PruningPointProof, response, request_id)).await?;
            if let Some(stream) = next {
                sessions.insert(request_id, stream);
            } else {
                debug!("Sent pruning point proof");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::genesis::GENESIS, header::Header};

    fn proof(count: usize) -> Arc<PruningPointProof> {
        Arc::new(vec![vec![Arc::new(Header::from(&GENESIS)); count]])
    }

    #[test]
    fn stream_deadline_excludes_exact_boundary_after_fetch_and_before_last_send() {
        let deadline = Instant::now() + Duration::from_secs(600);
        let before = deadline - Duration::from_nanos(1);
        let request = || RequestPruningPointProofMessage { stream_id: 1, offset: 0 };
        let first = |now| ProofReply::first(HeaderFormat::Compressed, proof(1), request(), 1, deadline, now);
        for late in [deadline, deadline + Duration::from_nanos(1)] {
            assert!(matches!(first(late), Err(ProtocolError::Other("expired pruning proof stream"))));
            assert!(matches!(first(before).unwrap().before_enqueue(late), Err(ProtocolError::Other("expired pruning proof stream"))));
        }
        let (message, next) = first(before).unwrap().before_enqueue(before).unwrap();
        assert!(message.page.is_some() && next.is_none());
    }

    #[test]
    fn expired_or_unsent_page_releases_its_pinned_proof() {
        let deadline = Instant::now() + Duration::from_secs(600);
        let before = deadline - Duration::from_nanos(1);
        for expired in [true, false] {
            let native = proof(24_000);
            let pin = Arc::downgrade(&native);
            let request = RequestPruningPointProofMessage { stream_id: 9, offset: 0 };
            let reply = ProofReply::first(HeaderFormat::Compressed, native, request, 1, deadline, before).unwrap();
            assert!(reply.next.is_some() && pin.upgrade().is_some());
            if expired {
                assert!(reply.before_enqueue(deadline).is_err());
            } else {
                // Admission failed or the flow was cancelled before reinsertion.
                let (_, next) = reply.before_enqueue(before).unwrap();
                assert_eq!(next.as_ref().unwrap().0, deadline);
                drop(next);
            }
            assert!(pin.upgrade().is_none());
        }
    }

    #[test]
    fn legacy_single_response_has_no_stream_deadline() {
        let deadline = Instant::now();
        let native = proof(1);
        let expected = legacy_proof_response(HeaderFormat::Legacy, &native, 1).unwrap();
        let reply = ProofReply::first(HeaderFormat::Legacy, native, Default::default(), 1, deadline, deadline).unwrap();
        let (message, next) = reply.before_enqueue(deadline + Duration::from_secs(1)).unwrap();
        assert_eq!(message, expected);
        assert!(message.page.is_none() && next.is_none());
    }
}
