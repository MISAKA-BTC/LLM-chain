//! Loopback transport only. Synthetic headers do not represent a selected chain.
#[path = "fixtures/t12_proof.rs"]
mod fixture;

use kaspa_p2p_lib::{
    Adaptor, ConnectionInitializer, Hub, IncomingRoute, KaspadHandshake, KaspadMessagePayloadType as Kind, PeerProperties, Router,
    common::ProtocolError,
    convert::{
        header::HeaderFormat,
        pruning::{ProofReceiver, ProofSender},
    },
    make_request, make_response,
    pb::{VersionMessage, kaspad_message::Payload},
};
use kaspa_utils::networking::PeerId;
use kaspa_utils_tower::counters::TowerConnectionCounters;
use prost::Message;
use rand::{RngCore, SeedableRng, rngs::StdRng};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::sync::mpsc;
use uuid::Uuid;

const VERSION: u32 = 108;

struct TransportLog;
impl log::Log for TransportLog {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.target() == "kaspa_core::memory_budget::transport"
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            eprintln!("{}", r.args());
        }
    }
    fn flush(&self) {}
}

struct Peer {
    network: String,
    local: Uuid,
    expected: Uuid,
    ready: mpsc::Sender<(Arc<Router>, IncomingRoute)>,
}

#[tonic::async_trait]
impl ConnectionInitializer for Peer {
    async fn initialize_connection(&self, router: Arc<Router>) -> Result<(), ProtocolError> {
        let mut handshake = KaspadHandshake::new(&router);
        router.start();
        let version = handshake
            .handshake(VersionMessage {
                protocol_version: VERSION,
                id: self.local.as_bytes().to_vec(),
                network: self.network.clone(),
                ..Default::default()
            })
            .await?;
        if version.protocol_version != VERSION || version.network != self.network || version.id != self.expected.as_bytes() {
            return Err(ProtocolError::Other("unexpected loopback endpoint"));
        }
        router.set_identity(PeerId::new(self.expected));
        router.set_properties(Arc::new(PeerProperties {
            protocol_version: VERSION,
            advertised_protocol_version: VERSION,
            ..Default::default()
        }));
        let kind = if router.is_outbound() { Kind::PruningPointProof } else { Kind::RequestPruningPointProof };
        let route = router.subscribe(vec![kind]);
        handshake.exchange_ready_messages().await?;
        self.ready.send((router, route)).await.map_err(|_| ProtocolError::Other("test ended"))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t12_proof_pages_cross_loopback_with_the_normal_router_and_frame_limit() {
    log::set_logger(&TransportLog).unwrap();
    log::set_max_level(log::LevelFilter::Debug);
    tokio::time::timeout(Duration::from_secs(600), transfer()).await.expect("loopback deadline");
}

async fn transfer() {
    // Fixed, distinct payloads exercise the compressed path without relying on
    // a run of identical bytes collapsing to a tiny fraction of the incident.
    let mut rng = StdRng::seed_from_u64(502_155_152);
    let proof = fixture::proof(|| {
        let mut bytes = vec![0; 7900];
        rng.fill_bytes(&mut bytes);
        bytes
    });
    let network = format!("isolated-{}", Uuid::new_v4());
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let (server_ready, mut server_rx) = mpsc::channel(1);
    let (client_ready, mut client_rx) = mpsc::channel(1);
    let outgoing = Arc::new(TowerConnectionCounters::default());
    let incoming = Arc::new(TowerConnectionCounters::default());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let server = Adaptor::bidirectional(
        addr.into(),
        Hub::new(),
        Arc::new(Peer { network: network.clone(), local: a, expected: b, ready: server_ready }),
        outgoing.clone(),
    )
    .unwrap();
    let client =
        Adaptor::client_only(Hub::new(), Arc::new(Peer { network, local: b, expected: a, ready: client_ready }), incoming.clone());
    client.connect_peer_with_retries(addr.to_string(), 20, Duration::from_millis(50)).await.unwrap();
    let (donor, mut requests) = server_rx.recv().await.unwrap();
    let (joiner, mut replies) = client_rx.recv().await.unwrap();
    let format: HeaderFormat = VERSION.into();
    let mut rx = ProofReceiver::new(format);
    let mut tx = ProofSender::new(format, proof.clone(), rx.request().stream_id).unwrap();
    let mut decoded_bytes = 0;
    let mut pages = 0;
    let sent_before = outgoing.bytes_tx.load(Ordering::SeqCst);
    let received_before = incoming.bytes_rx.load(Ordering::SeqCst);
    let result = loop {
        joiner.enqueue(make_request!(Payload::RequestPruningPointProof, rx.request(), replies.id())).await.unwrap();
        let req = requests.recv().await.unwrap();
        assert_eq!(req.request_id, replies.id());
        let Some(Payload::RequestPruningPointProof(pull)) = req.payload else { panic!("wrong request") };
        let (page, done) = tx.pull(pull).unwrap();
        let response = make_response!(Payload::PruningPointProof, page, req.request_id);
        let size = response.encoded_len();
        donor.enqueue(response).await.unwrap();
        let reply = replies.recv().await.unwrap();
        assert_eq!(reply.response_id, replies.id());
        assert_eq!(reply.encoded_len(), size);
        let Some(Payload::PruningPointProof(part)) = reply.payload else { panic!("wrong response") };
        assert!(part.encoded_len() <= 8 << 20);
        pages += 1;
        decoded_bytes += size;
        let result = rx.feed(part).unwrap();
        assert_eq!(result.is_some(), done);
        if let Some(all) = result {
            break all;
        }
    };
    let sent = outgoing.bytes_tx.load(Ordering::SeqCst) - sent_before;
    let received = incoming.bytes_rx.load(Ordering::SeqCst) - received_before;
    assert!(pages > 1 && decoded_bytes >= 502_155_152 && sent > 320 << 20);
    assert_eq!(sent, received);
    assert_eq!(result, *proof);
    eprintln!("T12 loopback pages={pages} response_protobuf_bytes={decoded_bytes} grpc_body_bytes={received}");
    client.close().await;
    server.close().await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while kaspa_core::memory_budget::global_memory_budget().snapshot().class_bytes
            [kaspa_core::memory_budget::MemoryClass::Transport as usize]
            != 0
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("transport reservations were not released");
}
