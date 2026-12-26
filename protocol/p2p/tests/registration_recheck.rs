//! Exercise the gap between READY and registration in both hub paths.
use kaspa_p2p_lib::{
    Adaptor, ConnectionInitializer, Hub, KaspadHandshake, PeerProperties, Router, common::ProtocolError, pb::VersionMessage,
};
use kaspa_utils::networking::PeerId;
use kaspa_utils_tower::counters::TowerConnectionCounters;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use uuid::Uuid;

struct Endpoint {
    hub: Hub,
    network: String,
    id: Uuid,
    reject: bool,
    routes: Option<mpsc::Sender<kaspa_p2p_lib::IncomingRoute>>,
    observed: mpsc::Sender<(bool, usize, Option<u64>)>,
}

#[tonic::async_trait]
impl ConnectionInitializer for Endpoint {
    async fn initialize_connection(&self, router: Arc<Router>) -> Result<(), ProtocolError> {
        let mut handshake = KaspadHandshake::new(&router);
        router.start();
        let remote = handshake
            .handshake(VersionMessage {
                protocol_version: 108,
                id: self.id.as_bytes().to_vec(),
                network: self.network.clone(),
                ..Default::default()
            })
            .await?;
        router.set_identity(PeerId::new(Uuid::from_slice(&remote.id).unwrap()));
        router
            .set_properties(Arc::new(PeerProperties { t12_pq_params_mismatch_at: self.reject.then_some(100), ..Default::default() }));
        if let Some(tx) = &self.routes {
            let route = router.subscribe(vec![kaspa_p2p_lib::KaspadMessagePayloadType::RequestPruningPointProof]);
            assert!(tx.try_send(route).is_ok());
        }
        handshake.exchange_ready_messages().await?;
        Ok(())
    }

    fn validate_registered_connection(&self, router: &Router) -> Result<(), ProtocolError> {
        if self.reject {
            self.observed
                .try_send((router.is_outbound(), self.hub.active_peers_len(), router.properties().t12_pq_params_mismatch_at))
                .unwrap();
            return Err(ProtocolError::Other("fixture crossed while registering"));
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registration_rechecks_after_ready_on_inbound_and_outbound() {
    for reject_outbound in [false, true] {
        tokio::time::timeout(Duration::from_secs(15), async {
            let network = format!("isolated-{}", Uuid::new_v4());
            let (tx, mut rx) = mpsc::channel(1);
            let endpoint = |hub: &Hub, reject| {
                Arc::new(Endpoint {
                    hub: hub.clone(),
                    network: network.clone(),
                    id: Uuid::new_v4(),
                    reject,
                    routes: None,
                    observed: tx.clone(),
                })
            };
            let inbound = Hub::new();
            let outbound = Hub::new();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            drop(listener);
            let server = Adaptor::bidirectional(
                addr.into(),
                inbound.clone(),
                endpoint(&inbound, !reject_outbound),
                Arc::new(TowerConnectionCounters::default()),
            )
            .unwrap();
            let client = Adaptor::client_only(
                outbound.clone(),
                endpoint(&outbound, reject_outbound),
                Arc::new(TowerConnectionCounters::default()),
            );
            client.connect_peer_with_retries(addr.to_string(), 20, Duration::from_millis(50)).await.unwrap();
            assert_eq!(rx.recv().await.unwrap(), (reject_outbound, 1, Some(100)));
            let checked = if reject_outbound { &outbound } else { &inbound };
            while checked.has_peers() {
                tokio::task::yield_now().await;
            }
            client.close().await;
            server.close().await;
        })
        .await
        .expect("registration stalled");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registration_retains_the_live_peer_on_a_duplicate_key() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let network = format!("isolated-{}", Uuid::new_v4());
        let (tx, _rx) = mpsc::channel(1);
        let (routes, mut incoming) = mpsc::channel(2);
        let inbound = Hub::new();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let server = Adaptor::bidirectional(
            addr.into(),
            inbound.clone(),
            Arc::new(Endpoint {
                hub: inbound.clone(),
                network: network.clone(),
                id: Uuid::new_v4(),
                reject: false,
                routes: Some(routes),
                observed: tx.clone(),
            }),
            Arc::new(TowerConnectionCounters::default()),
        )
        .unwrap();
        let id = Uuid::new_v4();
        let client = || {
            let hub = Hub::new();
            Adaptor::client_only(
                hub.clone(),
                Arc::new(Endpoint { hub, network: network.clone(), id, reject: false, routes: None, observed: tx.clone() }),
                Arc::new(TowerConnectionCounters::default()),
            )
        };
        let (first, second) = (client(), client());
        first.connect_peer_with_retries(addr.to_string(), 20, Duration::from_millis(50)).await.unwrap();
        let _kept_route = incoming.recv().await.unwrap();
        while !inbound.has_peers() {
            tokio::task::yield_now().await;
        }
        let original = inbound.active_peers()[0].net_address();
        second.connect_peer_with_retries(addr.to_string(), 20, Duration::from_millis(50)).await.unwrap();
        let mut rejected_route = incoming.recv().await.unwrap();
        assert!(rejected_route.recv().await.is_none());
        assert_eq!(inbound.active_peers_len(), 1);
        assert_eq!(inbound.active_peers()[0].net_address(), original);
        second.close().await;
        first.close().await;
        server.close().await;
    })
    .await
    .expect("duplicate registration stalled");
}

struct HoldFirst {
    endpoint: Endpoint,
    first: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[tonic::async_trait]
impl ConnectionInitializer for HoldFirst {
    async fn initialize_connection(&self, router: Arc<Router>) -> Result<(), ProtocolError> {
        if self.first.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
        self.endpoint.initialize_connection(router).await
    }
}

#[tokio::test]
async fn stalled_inbound_does_not_block_registration_close_or_reconnect() {
    // A barrier, rather than a sleep, makes the ordering deterministic.
    // The slow handshake may proceed only after the second peer reconnects.
    tokio::time::timeout(Duration::from_secs(4), async {
        let network = format!("isolated-{}", Uuid::new_v4());
        let (tx, _rx) = mpsc::channel(1);
        let endpoint = |hub: &Hub| Endpoint {
            hub: hub.clone(),
            network: network.clone(),
            id: Uuid::new_v4(),
            reject: false,
            routes: None,
            observed: tx.clone(),
        };
        let inbound = Hub::new();
        let gate = Arc::new(HoldFirst {
            endpoint: endpoint(&inbound),
            first: true.into(),
            entered: Default::default(),
            release: Default::default(),
        });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let counters = || Arc::new(TowerConnectionCounters::default());
        let server = Adaptor::bidirectional(addr.into(), inbound.clone(), gate.clone(), counters()).unwrap();
        let client = || {
            let hub = Hub::new();
            Adaptor::client_only(hub.clone(), Arc::new(endpoint(&hub)), counters())
        };
        let slow = client();
        let fast = client();
        let connecting = tokio::spawn({
            let slow = slow.clone();
            async move { slow.connect_peer_with_retries(addr.to_string(), 20, Duration::from_millis(50)).await }
        });
        gate.entered.notified().await;
        let key = fast.connect_peer(addr.to_string()).await.unwrap();
        while !fast.has_peer(key) || !inbound.has_peers() {
            tokio::task::yield_now().await;
        }
        assert_eq!(inbound.active_peers_len(), 1);
        fast.terminate(key).await;
        while fast.has_peers() || inbound.has_peers() {
            tokio::task::yield_now().await;
        }
        assert_eq!(fast.connect_peer(addr.to_string()).await.unwrap(), key);
        while !fast.has_peer(key) || !inbound.has_peers() {
            tokio::task::yield_now().await;
        }
        gate.release.notify_one();
        connecting.await.unwrap().unwrap();
        while inbound.active_peers_len() != 2 || !slow.has_peers() {
            tokio::task::yield_now().await;
        }
        fast.close().await;
        slow.close().await;
        server.close().await;
    })
    .await
    .expect("an independent peer was blocked by the first handshake");
}
