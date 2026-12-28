use crate::{ConnectionInitializer, Peer, Router, common::ProtocolError, pb::KaspadMessage};
use futures::StreamExt;
use kaspa_core::{debug, info, warn};
use parking_lot::RwLock;
use std::{
    collections::{HashMap, hash_map::Entry::Occupied},
    sync::Arc,
};
use tokio::sync::mpsc::{Receiver as MpscReceiver, Sender as MpscSender};
use tokio_stream::wrappers::ReceiverStream;

use super::peer::PeerKey;
use rand::prelude::IteratorRandom;

#[derive(Debug)]
pub(crate) enum HubEvent {
    NewPeer(Arc<Router>),
    PeerClosing(Arc<Router>),
}

/// Hub of active peers (represented as Router objects). Note that all public methods of this type are exposed through the Adaptor
#[derive(Debug, Clone)]
pub struct Hub {
    /// Map of currently active peers
    ///
    /// Note: the map key holds the node id and IP to prevent node impersonating.
    pub(crate) peers: Arc<RwLock<HashMap<PeerKey, Arc<Router>>>>,
}

impl Hub {
    pub fn new() -> Self {
        Self { peers: Arc::new(RwLock::new(HashMap::new())) }
    }

    /// One bounded poller handles inbound VERSION/READY without occupying
    /// the registry loop. Only established connections reach NewPeer.
    pub(crate) fn start_handshakes(
        incoming: MpscReceiver<Arc<Router>>,
        hub: MpscSender<HubEvent>,
        initializer: Arc<dyn ConnectionInitializer>,
    ) {
        tokio::spawn(async move {
            ReceiverStream::new(incoming)
                .for_each_concurrent(Self::HANDSHAKES, |router| {
                    let initializer = initializer.clone();
                    let hub = hub.clone();
                    async move {
                        match initializer.initialize_connection(router.clone()).await {
                            Ok(()) => {
                                hub.send(HubEvent::NewPeer(router)).await.expect("router keeps the hub alive");
                            }
                            Err(err) => {
                                router.try_sending_reject_message(&err).await;
                                router.close().await;
                                match err {
                                    ProtocolError::LoopbackConnection(_)
                                    | ProtocolError::PeerAlreadyExists(_)
                                    | ProtocolError::VersionMismatch(_, ..=6) => {
                                        debug!("P2P, handshake failed for inbound peer {}: {}", router, err);
                                    }
                                    _ => {
                                        warn!("P2P, handshake failed for inbound peer {}: {}", router, err);
                                    }
                                }
                            }
                        }
                    }
                })
                .await;
        });
    }

    pub(crate) const HANDSHAKES: usize = 2;

    /// Starts a loop for receiving central hub events from all peer routers. This mechanism is used for
    /// managing a collection of active peers and for supporting a broadcast operation.
    pub(crate) fn start_event_loop(self, mut hub_receiver: MpscReceiver<HubEvent>, initializer: Arc<dyn ConnectionInitializer>) {
        tokio::spawn(async move {
            while let Some(new_event) = hub_receiver.recv().await {
                match new_event {
                    HubEvent::NewPeer(new_router) => {
                        // A receive task may have queued PeerClosing before either
                        // direction completed initialization. The registry is serial.
                        if new_router.is_closed() {
                            continue;
                        }
                        if new_router.is_outbound() {
                            info!("P2P Connected to outgoing peer {} (outbound: {})", new_router, self.peers_query(true) + 1);
                        } else {
                            info!("P2P Connected to incoming peer {} (inbound: {})", new_router, self.peers_query(false) + 1);
                        }
                        self.insert_new_router(new_router, initializer.as_ref());
                    }
                    HubEvent::PeerClosing(router) => {
                        if let Occupied(entry) = self.peers.write().entry(router.key()) {
                            // We search for the router by identity, but make sure to delete it only if it's actually the same object.
                            // This is extremely important in cases of duplicate connection rejection etc.
                            if Arc::ptr_eq(entry.get(), &router) {
                                entry.remove_entry();
                                debug!("P2P, Hub event loop, removing peer, router-id: {}", router.identity());
                            }
                        }
                    }
                }
            }
            debug!("P2P, Hub event loop exiting");
        });
    }

    fn insert_new_router(&self, new_router: Arc<Router>, initializer: &dyn ConnectionInitializer) {
        let key = new_router.key();
        {
            let mut peers = self.peers.write();
            // Keep a live incumbent visible to boundary rechecks. A closed
            // incumbent may be replaced before its PeerClosing is consumed.
            if let Some(old) = peers.get(&key) {
                if Arc::ptr_eq(old, &new_router) {
                    return;
                }
                if !old.is_closed() {
                    drop(peers);
                    warn!("P2P, Hub event loop, refusing duplicate key: {}", key);
                    tokio::spawn(async move {
                        new_router.close().await;
                    });
                    return;
                }
            }
            peers.insert(key, new_router.clone());
        }
        // A boundary crossed during initialization or outbound event delivery
        // might have missed this peer. Later snapshots can already see it.
        if let Err(err) = initializer.validate_registered_connection(&new_router) {
            if let Occupied(entry) = self.peers.write().entry(key) {
                if Arc::ptr_eq(entry.get(), &new_router) {
                    entry.remove_entry();
                }
            }
            warn!("P2P, registration rejected for {}: {}", new_router, err);
            // close sends PeerClosing to this same loop, which might be full.
            tokio::spawn(async move {
                new_router.close().await;
            });
        }
    }

    /// Selects a random subset of peers, trying to select at least half for outbound when possible
    fn select_some_peers(&self, num_peers: usize) -> impl Iterator<Item = Arc<Router>> {
        let peers = self.peers.read();
        let total_outbound = peers.values().filter(|peer| peer.is_outbound()).count();
        let total_inbound = peers.len() - total_outbound;

        let mut outbound_count = num_peers.div_ceil(2).min(total_outbound);

        // If there won't be enough inbound peers to meet the num_peers after we've selected only half for outbound,
        // try to require more outbound peers for the difference
        if total_inbound + outbound_count < num_peers {
            outbound_count = (num_peers - total_inbound).min(total_outbound);
        }

        let inbound_count = (num_peers - outbound_count).min(total_inbound);

        let thread_rng = &mut rand::thread_rng();

        peers
            .values()
            .filter(|peer| peer.is_outbound())
            .cloned()
            .choose_multiple(thread_rng, outbound_count) // Randomly select about half from outbound
            .into_iter() // Then select the rest from inbound
            .chain(peers.values().filter(|peer| !peer.is_outbound()).cloned().choose_multiple(thread_rng, inbound_count))
    }

    /// Send a message to a specific peer
    pub async fn send(&self, peer_key: PeerKey, msg: KaspadMessage) -> Result<bool, ProtocolError> {
        let op = self.peers.read().get(&peer_key).cloned();
        if let Some(router) = op {
            router.enqueue(msg).await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Broadcast a message to all peers (except an optional filtered peer)
    pub async fn broadcast(&self, msg: KaspadMessage, filter_peer: Option<PeerKey>) {
        let peers = self
            .peers
            .read()
            .values()
            .filter(|&r| filter_peer.is_none_or(|filter_peer| r.key() != filter_peer))
            .cloned()
            .collect::<Vec<_>>();
        for router in peers {
            let _ = router.enqueue(msg.clone()).await;
        }
    }

    /// Snapshot negotiated routes outside any consensus guard. Keep the router
    /// itself so a replacement connection cannot inherit the version check.
    pub fn routers_with_min_version(&self, min_protocol_version: u32) -> Vec<Arc<Router>> {
        self.peers.read().values().filter(|r| r.properties().protocol_version >= min_protocol_version).cloned().collect()
    }

    /// Broadcast a message to all peers whose negotiated protocol version is at least
    /// `min_protocol_version`. Used for message types older-protocol peers have no
    /// route for: routing an unknown type disconnects the peer, so the filter is a
    /// compatibility requirement, not an optimization (kaspa-pq EVM Lane §14.2).
    pub async fn broadcast_to_peers_with_min_version(&self, msg: KaspadMessage, min_protocol_version: u32) {
        for router in self.routers_with_min_version(min_protocol_version) {
            let _ = router.enqueue(msg.clone()).await;
        }
    }

    /// Broadcast a message to only some number of peers
    pub async fn broadcast_to_some_peers(&self, msg: KaspadMessage, num_peers: usize) {
        assert!(num_peers > 0);

        let peers = self.select_some_peers(num_peers);

        for router in peers {
            let _ = router.enqueue(msg.clone()).await;
        }
    }

    /// Broadcast a vector of messages to all peers (except an optional filtered peer)
    pub async fn broadcast_many(&self, msgs: Vec<KaspadMessage>, filter_peer: Option<PeerKey>) {
        if msgs.is_empty() {
            return;
        }
        let peers = self
            .peers
            .read()
            .values()
            .filter(|&r| filter_peer.is_none_or(|filter_peer| r.key() != filter_peer))
            .cloned()
            .collect::<Vec<_>>();
        for router in peers {
            for msg in msgs.iter().cloned() {
                let _ = router.enqueue(msg).await;
            }
        }
    }

    /// Terminate a specific peer
    pub async fn terminate(&self, peer_key: PeerKey) {
        let op = self.peers.read().get(&peer_key).cloned();
        if let Some(router) = op {
            // This will eventually lead to peer removal through the Hub event loop
            router.close().await;
        }
    }

    /// Terminate all peers
    pub async fn terminate_all_peers(&self) {
        let peers = self.peers.write().drain().map(|(_, r)| r).collect::<Vec<_>>();
        for router in peers {
            router.close().await;
        }
    }

    /// Returns a list of all currently active peers
    pub fn active_peers(&self) -> Vec<Peer> {
        self.peers.read().values().map(|r| r.as_ref().into()).collect()
    }

    /// Returns the number of currently active peers
    pub fn active_peers_len(&self) -> usize {
        self.peers.read().len()
    }

    /// Returns the number of outbound/inbound active peers (depending on the `outbound` argument)
    pub fn peers_query(&self, outbound: bool) -> usize {
        self.peers.read().values().filter(|r| r.is_outbound() == outbound).count()
    }

    /// Returns whether there are currently active peers
    pub fn has_peers(&self) -> bool {
        !self.peers.read().is_empty()
    }

    /// Returns whether a peer matching `peer_key` is registered
    pub fn has_peer(&self, peer_key: PeerKey) -> bool {
        self.peers.read().contains_key(&peer_key)
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}
