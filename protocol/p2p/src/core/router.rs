use crate::core::hub::HubEvent;
use crate::pb::RejectMessage;
use crate::pb::{KaspadMessage, kaspad_message::Payload as KaspadMessagePayload};
use crate::{KaspadMessagePayloadType, common::ProtocolError};
use crate::{Peer, make_message};
use kaspa_core::memory_budget::MemoryBudget;
use kaspa_core::{debug, error, info, trace, warn};
use kaspa_utils::networking::PeerId;
use kaspa_utils_tower::transport::{Outbound, connection_budget};
use parking_lot::{Mutex, RwLock};
use seqlock::SeqLock;
use std::fmt::{Debug, Display};
use std::net::SocketAddr;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;
use std::{collections::HashMap, sync::Arc};
use tokio::select;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{Receiver as MpscReceiver, Sender as MpscSender, channel as mpsc_channel};
use tokio::sync::oneshot::{Sender as OneshotSender, channel as oneshot_channel};
use tonic::Streaming;

use super::peer::{PeerKey, PeerProperties};

pub struct IncomingRoute {
    rx: MpscReceiver<KaspadMessage>,
    id: u32,
}

// BLANK_ROUTE_ID is the value that is used in the p2p when no request or response IDs
// are needed. To support backward compatibility, this is set to the default gRPC value
// for uint32.
pub const BLANK_ROUTE_ID: u32 = 0;
static ROUTE_ID: AtomicU32 = AtomicU32::new(BLANK_ROUTE_ID + 1);

impl IncomingRoute {
    pub fn new(rx: MpscReceiver<KaspadMessage>) -> Self {
        // After 2^32 allocations ROUTE_ID wraps; skip BLANK_ROUTE_ID (0) on the wrap so a
        // recycled id never collides with the "blank/unrouted" sentinel. (A full u64 id
        // would also need the protobuf `request_id`/`response_id` wire field widened from
        // uint32 — a coordinated version bump — so this is the safe in-place mitigation.)
        let mut id = ROUTE_ID.fetch_add(1, Ordering::SeqCst);
        if id == BLANK_ROUTE_ID {
            id = ROUTE_ID.fetch_add(1, Ordering::SeqCst);
        }
        Self { rx, id }
    }

    pub fn id(&self) -> u32 {
        self.id
    }
}

impl Deref for IncomingRoute {
    type Target = MpscReceiver<KaspadMessage>;

    fn deref(&self) -> &Self::Target {
        &self.rx
    }
}

impl DerefMut for IncomingRoute {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.rx
    }
}

#[derive(Clone)]
pub struct SharedIncomingRoute(Arc<tokio::sync::Mutex<IncomingRoute>>);

impl SharedIncomingRoute {
    pub fn new(incoming_route: IncomingRoute) -> Self {
        Self(Arc::new(tokio::sync::Mutex::new(incoming_route)))
    }

    pub async fn recv(&mut self) -> Option<KaspadMessage> {
        self.0.lock().await.recv().await
    }
}

/// The policy for handling the case where route capacity is reached for a specific route type
pub enum IncomingRouteOverflowPolicy {
    /// Drop the incoming message
    Drop,

    /// Disconnect from this peer
    Disconnect,
}

impl From<KaspadMessagePayloadType> for IncomingRouteOverflowPolicy {
    fn from(msg_type: KaspadMessagePayloadType) -> Self {
        match msg_type {
            // Inv messages are unique in the sense that no harm is done if some of them are dropped
            // (EVM tx invs included — §14.2 makes their gossip strictly lower priority, so
            // shedding them under pressure is the designed behavior, never a disconnect)
            KaspadMessagePayloadType::InvTransactions
            | KaspadMessagePayloadType::InvRelayBlock
            | KaspadMessagePayloadType::InvEvmTransactions
            | KaspadMessagePayloadType::InvEvmDepositClaims => IncomingRouteOverflowPolicy::Drop,
            _ => IncomingRouteOverflowPolicy::Disconnect,
        }
    }
}

#[derive(Debug, Default)]
struct RouterMutableState {
    /// Used on router init to signal the router receive loop to start listening
    start_signal: Option<OneshotSender<()>>,

    /// Used on router close to signal the router receive loop to exit
    shutdown_signal: Option<OneshotSender<()>>,

    /// Properties of the peer
    properties: Arc<PeerProperties>,

    /// Duration of the last ping to this peer
    last_ping_duration: u64,
}

impl RouterMutableState {
    fn new(start_signal: Option<OneshotSender<()>>, shutdown_signal: Option<OneshotSender<()>>) -> Self {
        Self { start_signal, shutdown_signal, ..Default::default() }
    }
}

/// A router object for managing the communication to a network peer. It is named a router because it's responsible
/// for internally routing messages to P2P flows based on registration and message types
#[derive(Debug)]
pub struct Router {
    /// Internal identity of this peer
    identity: SeqLock<PeerId>,

    /// The socket address of this peer
    net_address: SocketAddr,

    /// Indicates whether this connection is an outbound connection
    is_outbound: bool,

    /// Time of creation of this object and the connection it holds
    connection_started: Instant,

    /// Routing map for mapping messages to subscribed flows
    routing_map_by_type: RwLock<HashMap<KaspadMessagePayloadType, MpscSender<KaspadMessage>>>,

    routing_map_by_id: RwLock<HashMap<u32, MpscSender<KaspadMessage>>>,

    /// The outgoing route for sending messages to this peer
    outgoing_route: MpscSender<Outbound<KaspadMessage>>,
    outgoing_budget: Arc<MemoryBudget>,
    gc2_certificate_limit_v1: AtomicU32,
    gc2_notice_frame: std::sync::OnceLock<Box<NegotiatedFrame>>,
    gc2_fragment_sink: std::sync::OnceLock<FragmentSink>,
    gc2_fragment_sender: Arc<tokio::sync::Semaphore>,

    /// A channel sender for internal event management. Used to send information from each router to a central hub object
    hub_sender: MpscSender<HubEvent>,

    /// Used for managing router mutable state
    mutable_state: Mutex<RouterMutableState>,
}

impl Display for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.net_address)
    }
}

impl From<&Router> for PeerKey {
    fn from(value: &Router) -> Self {
        Self::new(value.identity.read(), value.net_address.ip().into())
    }
}

impl From<&Router> for Peer {
    fn from(router: &Router) -> Self {
        Self::new(
            router.identity(),
            router.net_address,
            router.is_outbound,
            router.connection_started,
            router.properties(),
            router.last_ping_duration(),
        )
    }
}

fn message_summary(msg: &KaspadMessage) -> impl Debug {
    // TODO (low priority): display a concise summary of the message. Printing full messages
    // overflows the logs and is hardly useful, hence we currently only return the type
    msg.payload.as_ref().map(std::convert::Into::<KaspadMessagePayloadType>::into)
}

impl Router {
    pub(crate) async fn new(
        net_address: SocketAddr,
        is_outbound: bool,
        hub_sender: MpscSender<HubEvent>,
        mut incoming_stream: Streaming<KaspadMessage>,
        outgoing_route: MpscSender<Outbound<KaspadMessage>>,
    ) -> Arc<Self> {
        let (start_sender, start_receiver) = oneshot_channel();
        let (shutdown_sender, mut shutdown_receiver) = oneshot_channel();

        let router = Arc::new(Router {
            identity: Default::default(),
            net_address,
            is_outbound,
            connection_started: Instant::now(),
            routing_map_by_type: RwLock::new(HashMap::new()),
            routing_map_by_id: RwLock::new(HashMap::new()),
            outgoing_route,
            outgoing_budget: connection_budget(),
            gc2_certificate_limit_v1: AtomicU32::new(0),
            gc2_notice_frame: std::sync::OnceLock::new(),
            gc2_fragment_sink: std::sync::OnceLock::new(),
            gc2_fragment_sender: Arc::new(tokio::sync::Semaphore::new(1)),
            hub_sender,
            mutable_state: Mutex::new(RouterMutableState::new(Some(start_sender), Some(shutdown_sender))),
        });

        let router_clone = router.clone();
        // Start the router receive loop
        tokio::spawn(async move {
            // Wait for a start signal before entering the receive loop
            let _ = start_receiver.await;
            loop {
                select! {
                    biased; // We use biased polling so that the shutdown signal is always checked first

                    _ = &mut shutdown_receiver => {
                        debug!("P2P, Router receive loop - shutdown signal received, exiting router receive loop, router-id: {}", router.identity());
                        break;
                    }

                    res = incoming_stream.message() => match res {
                        Ok(Some(msg)) => {
                            trace!("P2P msg: {:?}, router-id: {}, peer: {}", message_summary(&msg), router.identity(), router);
                            match router.route_to_flow(msg) {
                                Ok(()) => {},
                                Err(e) => {
                                    match e {
                                        ProtocolError::IgnorableReject(reason) => debug!("P2P, got reject message: {} from peer: {}", reason, router),
                                        ProtocolError::Rejected(reason) => warn!("P2P, got reject message: {} from peer: {}", reason, router),
                                        e => warn!("P2P, route error: {} for peer: {}", e, router),
                                    }
                                    break;
                                },
                            }
                        }
                        Ok(None) => {
                            info!("P2P, incoming stream ended from peer {}", router);
                            break;
                        }
                        Err(status) => {
                            if let Some(err) = match_for_io_error(&status) {
                                info!("P2P, network error: {} from peer {}", err, router);
                            } else {
                                info!("P2P, network error: {} from peer {}", status, router);
                            }
                            break;
                        }
                    }
                }
            }
            router.close().await;
            debug!("P2P, Router receive loop - exited, router-id: {}, router refs: {}", router.identity(), Arc::strong_count(&router));
        });

        router_clone
    }

    /// Internal identity of this peer
    pub fn identity(&self) -> PeerId {
        self.identity.read()
    }

    pub fn set_identity(&self, identity: PeerId) {
        *self.identity.lock_write() = identity;
    }

    /// The socket address of this peer
    pub fn net_address(&self) -> SocketAddr {
        self.net_address
    }

    pub fn key(&self) -> PeerKey {
        self.into()
    }

    /// Set before PeerClosing is enqueued, even if the remote closes during initialization.
    pub fn is_closed(&self) -> bool {
        self.mutable_state.lock().shutdown_signal.is_none()
    }

    /// Indicates whether this connection is an outbound connection
    pub fn is_outbound(&self) -> bool {
        self.is_outbound
    }

    pub fn connection_started(&self) -> Instant {
        self.connection_started
    }

    pub fn time_connected(&self) -> u64 {
        Instant::now().duration_since(self.connection_started).as_millis() as u64
    }

    pub fn properties(&self) -> Arc<PeerProperties> {
        self.mutable_state.lock().properties.clone()
    }

    pub fn set_properties(&self, properties: Arc<PeerProperties>) {
        self.mutable_state.lock().properties = properties;
    }

    /// Sets the duration of the last ping
    pub fn set_last_ping_duration(&self, last_ping_duration: u64) {
        self.mutable_state.lock().last_ping_duration = last_ping_duration;
    }

    pub fn last_ping_duration(&self) -> u64 {
        self.mutable_state.lock().last_ping_duration
    }

    pub fn incoming_flow_baseline_channel_size() -> usize {
        256
    }

    /// Send a signal to start this router's receive loop
    pub fn start(&self) {
        // Acquire state mutex and send the start signal
        let op = self.mutable_state.lock().start_signal.take();
        if let Some(signal) = op {
            let _ = signal.send(());
        } else {
            debug!("P2P, Router start was called more than once, router-id: {}", self.identity())
        }
    }

    /// Subscribe to specific message types.
    ///
    /// This should be used by `ConnectionInitializer` instances to register application-specific flows
    pub fn subscribe(&self, msg_types: Vec<KaspadMessagePayloadType>) -> IncomingRoute {
        self.subscribe_with_capacity(msg_types, Self::incoming_flow_baseline_channel_size())
    }

    /// Subscribe to specific message types with a specific channel capacity.
    ///
    /// This should be used by `ConnectionInitializer` instances to register application-specific flows.
    pub fn subscribe_with_capacity(&self, msg_types: Vec<KaspadMessagePayloadType>, capacity: usize) -> IncomingRoute {
        let (sender, receiver) = mpsc_channel(capacity);
        let incoming_route = IncomingRoute::new(receiver);
        let mut map_by_type = self.routing_map_by_type.write();
        for msg_type in msg_types {
            match map_by_type.insert(msg_type, sender.clone()) {
                Some(_) => {
                    // Overrides an existing route -- panic
                    error!(
                        "P2P, Router::subscribe overrides an existing message type: {:?}, router-id: {}",
                        msg_type,
                        self.identity()
                    );
                    panic!("P2P, Tried to subscribe to an existing route");
                }
                None => {
                    trace!("P2P, Router::subscribe - msg_type: {:?} route is registered, router-id:{:?}", msg_type, self.identity());
                }
            }
        }
        let mut map_by_id = self.routing_map_by_id.write();
        match map_by_id.insert(incoming_route.id, sender.clone()) {
            Some(_) => {
                // Overrides an existing route -- panic
                error!(
                    "P2P, Router::subscribe overrides an existing route id: {:?}, router-id: {}",
                    incoming_route.id,
                    self.identity()
                );
                panic!("P2P, Tried to subscribe to an existing route");
            }
            None => {
                trace!(
                    "P2P, Router::subscribe - route id: {:?} route is registered, router-id:{:?}",
                    incoming_route.id,
                    self.identity()
                );
            }
        }
        incoming_route
    }

    /// Install only the negotiated profile's non-authoritative frame filter.
    pub fn set_gc2_notice_profile_v3(
        &self,
        profile: kaspa_consensus_core::palw_gc2::profile::Gc2Profile,
    ) -> Result<(), ProtocolError> {
        self.set_gc2_notice_transport_v3(profile, false)
    }

    pub fn set_gc2_notice_transport_v3(
        &self,
        profile: kaspa_consensus_core::palw_gc2::profile::Gc2Profile,
        fragments: bool,
    ) -> Result<(), ProtocolError> {
        self.install_gc2_frame(NegotiatedFrame {
            profile: profile.id(),
            fragments,
            limit: profile.manifest().certification.max_certificate_bytes,
            notice: kaspa_consensus_core::palw_gc2::court_v3::registration::notice_frame_contract(profile),
        })
    }
    /// Transport-only channel. A negotiated peer may hand off one bounded
    /// piece directly to its consumer without queuing a second whole copy.
    pub fn set_gc2_fragment_sink_v3(
        &self,
        accept: impl Fn(crate::pb::Gc2CertificateBroadcastMessage) + Send + Sync + 'static,
    ) -> bool {
        self.gc2_fragment_width_v3().is_some() && self.gc2_fragment_sink.set(FragmentSink(Box::new(accept))).is_ok()
    }

    pub fn try_gc2_fragment_sender_v3(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.gc2_fragment_sender.clone().try_acquire_owned().ok()
    }

    pub fn reserve_gc2_assembly_v3(&self, bytes: u64) -> Option<kaspa_core::memory_budget::MemoryLease> {
        self.outgoing_budget.try_reserve(kaspa_core::memory_budget::MemoryClass::Transport, bytes).ok()
    }

    pub fn gc2_fragment_width_v3(&self) -> Option<u32> {
        self.gc2_notice_frame.get()?.width(self.gc2_certificate_limit_v1.load(Ordering::Acquire))
    }

    fn install_gc2_frame(&self, frame: NegotiatedFrame) -> Result<(), ProtocolError> {
        let fixed = self.gc2_notice_frame.get_or_init(|| Box::new(frame));
        if **fixed != frame {
            return Err(ProtocolError::Other("GC2 relay profile changed within one session"));
        }
        self.set_gc2_certificate_limit_v1(fixed.limit);
        Ok(())
    }
    pub fn set_gc2_certificate_limit_v1(&self, limit: u32) {
        self.gc2_certificate_limit_v1.store(limit, Ordering::Release);
    }
    /// Routes a message coming from the network to the corresponding registered flow
    pub fn route_to_flow(&self, msg: KaspadMessage) -> Result<(), ProtocolError> {
        if msg.payload.is_none() {
            debug!("P2P, Route to flow got empty payload, peer: {}", self);
            return Err(ProtocolError::Other("received kaspad p2p message with empty payload"));
        }
        if !prefix_history_message_bounded_v1(msg.payload.as_ref().expect("payload was just verified")) {
            return Err(ProtocolError::Other("public prefix history message exceeds its bounded wire envelope"));
        }
        if !row_stream_generation_bounded_v1(msg.payload.as_ref().expect("payload was just verified")) {
            return Err(ProtocolError::Other("PALW row stream generation is not one bounded current generation"));
        }
        let cap = self.gc2_certificate_limit_v1.load(Ordering::Acquire);
        let fixed = self.gc2_notice_frame.get();
        let limit = fixed.map_or(cap, |f| cap.min(f.limit));
        if let Some(KaspadMessagePayload::Gc2CertificateBroadcast(piece)) = msg.payload.as_ref()
            && (piece.notice_total != 0 || piece.notice_offset != 0 || !piece.notice_digest.is_empty())
        {
            if msg.request_id != BLANK_ROUTE_ID
                || msg.response_id != BLANK_ROUTE_ID
                || !fixed.is_some_and(|contract| contract.accepts_piece(cap, piece))
            {
                return Err(ProtocolError::Other("unnegotiated or malformed GC2 notice fragment"));
            }
            if let Some(sink) = self.gc2_fragment_sink.get()
                && let Some(KaspadMessagePayload::Gc2CertificateBroadcast(piece)) = msg.payload
            {
                (sink.0)(piece);
            }
            return Ok(());
        }
        if !gc2_message_bounded_v1(
            msg.payload.as_ref().expect("payload was just verified"),
            limit as usize,
            fixed.and_then(|f| f.notice.as_ref()),
        ) {
            return Err(ProtocolError::Other("GC2 relay message exceeds negotiated profile bounds"));
        }
        let msg_type: KaspadMessagePayloadType = msg.payload.as_ref().expect("payload was just verified").into();
        // Handle the special case of a reject message ending the connection
        if msg_type == KaspadMessagePayloadType::Reject {
            let Some(KaspadMessagePayload::Reject(reject)) = msg.payload else { unreachable!() };
            return Err(ProtocolError::from_reject_message(reject.reason));
        }

        let op = if msg.response_id != BLANK_ROUTE_ID {
            self.routing_map_by_id.read().get(&msg.response_id).cloned()
        } else {
            self.routing_map_by_type.read().get(&msg_type).cloned()
        };

        if let Some(sender) = op {
            match sender.try_send(msg) {
                Ok(_) => Ok(()),
                Err(TrySendError::Closed(_)) => Err(ProtocolError::ConnectionClosed),
                Err(TrySendError::Full(_)) => {
                    let overflow_policy: IncomingRouteOverflowPolicy = msg_type.into();
                    match overflow_policy {
                        IncomingRouteOverflowPolicy::Drop => Ok(()),
                        IncomingRouteOverflowPolicy::Disconnect => {
                            Err(ProtocolError::IncomingRouteCapacityReached(msg_type, self.to_string()))
                        }
                    }
                }
            }
        } else {
            Err(ProtocolError::NoRouteForMessageType(msg_type))
        }
    }

    /// Allows bounded sidecar flows to avoid filling the generic transport queue.
    pub fn queued_outgoing_messages_v1(&self) -> usize {
        self.outgoing_route.max_capacity().saturating_sub(self.outgoing_route.capacity())
    }

    /// Enqueues a locally-originated message to be sent to the network peer
    pub async fn enqueue(&self, msg: KaspadMessage) -> Result<(), ProtocolError> {
        self.enqueue_with_resources(msg, Vec::new()).await
    }

    /// Prepare one message before entering a short publication guard. Neither
    /// admission nor queue reservation waits. Dropping the returned callback
    /// releases the slot and budgets without enqueuing the message.
    pub fn prepare_enqueue(&self, msg: KaspadMessage) -> Result<impl FnOnce() + '_, ProtocolError> {
        let msg = self.admit_outbound(msg, Vec::new())?;
        let permit = self.outgoing_route.try_reserve().map_err(|err| match err {
            TrySendError::Closed(()) => ProtocolError::ConnectionClosed,
            TrySendError::Full(()) => ProtocolError::OutgoingRouteCapacityReached(self.to_string()),
        })?;
        Ok(move || permit.send(msg))
    }

    /// Carry generation/session reservations through queue, codec, and final HTTP
    /// Bytes ownership. Dropping the queue item or a failed send releases all tickets.
    pub async fn enqueue_with_resources(
        &self,
        msg: KaspadMessage,
        resources: tonic::codec::RetainedResources,
    ) -> Result<(), ProtocolError> {
        self.enqueue_admitted(self.admit_outbound(msg, resources)?)
    }

    fn admit_outbound(
        &self,
        msg: KaspadMessage,
        resources: tonic::codec::RetainedResources,
    ) -> Result<Outbound<KaspadMessage>, ProtocolError> {
        assert!(msg.payload.is_some(), "Kaspad P2P message should always have a value");
        Outbound::with_traced_resources(msg, &self.outgoing_budget, resources, |send, msg| {
            if let Some(KaspadMessagePayload::PruningPointProof(proof)) = &msg.payload {
                let format = self.properties().protocol_version.into();
                crate::convert::pruning::trace_proof_send(send, format, proof, msg.response_id);
            }
        })
        .map_err(|error| ProtocolError::LocalTransportCapacityUnavailable(error.to_string()))
    }

    /// Transfer a preconstruction ticket without an additional global raw charge.
    pub async fn enqueue_preallocated(
        &self,
        msg: KaspadMessage,
        lease: kaspa_core::memory_budget::MemoryLease,
        resources: tonic::codec::RetainedResources,
    ) -> Result<(), ProtocolError> {
        let msg = Outbound::with_preallocated(msg, &self.outgoing_budget, lease, resources)
            .map_err(|error| ProtocolError::LocalTransportCapacityUnavailable(error.to_string()))?;
        self.enqueue_admitted(msg)
    }

    fn enqueue_admitted(&self, msg: Outbound<KaspadMessage>) -> Result<(), ProtocolError> {
        match self.outgoing_route.try_send(msg) {
            Ok(_) => Ok(()),
            Err(TrySendError::Closed(_)) => Err(ProtocolError::ConnectionClosed),
            Err(TrySendError::Full(_)) => Err(ProtocolError::OutgoingRouteCapacityReached(self.to_string())),
        }
    }

    /// Based on the type of the protocol error, tries sending a reject message before shutting down the connection
    pub async fn try_sending_reject_message(&self, err: &ProtocolError) {
        if err.can_send_outgoing_message() {
            // Send an explicit reject message for easier tracing of logical bugs causing protocol errors.
            // No need to handle errors since we are closing anyway
            let _ = self.enqueue(make_message!(KaspadMessagePayload::Reject, RejectMessage { reason: err.to_reject_message() })).await;
        }
    }

    /// Closes the router, signals exit, and cleans up all resources so that underlying connections will be aborted correctly.
    /// Returns true of this is the first call to close
    pub async fn close(self: &Arc<Router>) -> bool {
        // Acquire state mutex and send the shutdown signal
        // NOTE: Using a block to drop the lock asap
        {
            let mut state = self.mutable_state.lock();

            // Make sure start signal was fired, just in case `self.start()` was never called
            if let Some(signal) = state.start_signal.take() {
                let _ = signal.send(());
            }

            if let Some(signal) = state.shutdown_signal.take() {
                let _ = signal.send(());
            } else {
                // This means the router was already closed
                trace!("P2P, Router close was called more than once, router-id: {}", self.identity());
                return false;
            }
        }

        // Drop all flow senders
        self.routing_map_by_type.write().clear();
        self.routing_map_by_id.write().clear();

        // Send a close notification to the central Hub
        self.hub_sender.send(HubEvent::PeerClosing(self.clone())).await.expect("hub receiver should never drop before senders");

        true
    }
}

fn row_stream_generation_bounded_v1(payload: &KaspadMessagePayload) -> bool {
    match payload {
        KaspadMessagePayload::PruningPointPalwRowStream(message) => {
            message.generation == kaspa_consensus_core::palw_row_stream_v1::PALW_ROW_STREAM_CURRENT_GENERATION_V1
                && message.byte_len == message.generation_bytes.len() as u64
                && message.generation_bytes.len() <= 4 << 20
                && message.pruning_point_hash.as_ref().is_some_and(|hash| hash.bytes.len() == 64)
        }
        _ => true,
    }
}

fn prefix_history_message_bounded_v1(payload: &KaspadMessagePayload) -> bool {
    match payload {
        KaspadMessagePayload::PalwPrefixHistoryRequest(request) => request.request.len() <= 512,
        KaspadMessagePayload::PalwPrefixHistoryRecord(record) => {
            record.record.len() <= 90_224 && record.context_id.as_ref().is_none_or(|id| id.bytes.len() == 64)
        }
        _ => true,
    }
}

fn match_for_io_error(err_status: &tonic::Status) -> Option<&std::io::Error> {
    let mut err: &(dyn std::error::Error + 'static) = err_status;

    loop {
        if let Some(io_err) = err.downcast_ref::<std::io::Error>() {
            return Some(io_err);
        }

        // h2::Error do not expose std::io::Error with `source()`
        // https://github.com/hyperium/h2/pull/462
        if let Some(h2_err) = err.downcast_ref::<h2::Error>()
            && let Some(io_err) = h2_err.get_io()
        {
            return Some(io_err);
        }

        err = err.source()?;
    }
}

#[cfg(test)]
mod prefix_history_tests {
    use super::*;

    #[test]
    fn oversized_public_history_fields_are_refused_before_entering_a_flow_queue() {
        let mut record = crate::pb::PalwPrefixHistoryRecordMessage {
            context_id: Some(crate::pb::Hash { bytes: vec![1; 64] }),
            record: vec![2; 90_224],
        };
        assert!(prefix_history_message_bounded_v1(&KaspadMessagePayload::PalwPrefixHistoryRecord(record.clone())));
        record.context_id.as_mut().unwrap().bytes.push(1);
        assert!(!prefix_history_message_bounded_v1(&KaspadMessagePayload::PalwPrefixHistoryRecord(record.clone())));
        record.context_id.as_mut().unwrap().bytes.pop();
        record.record.push(2);
        assert!(!prefix_history_message_bounded_v1(&KaspadMessagePayload::PalwPrefixHistoryRecord(record)));
        assert!(!prefix_history_message_bounded_v1(&KaspadMessagePayload::PalwPrefixHistoryRequest(
            crate::pb::PalwPrefixHistoryRequestMessage { request: vec![0; 513] }
        )));
    }

    #[test]
    fn a_row_stream_generation_must_be_the_one_current_bounded_generation() {
        let ok = crate::pb::PruningPointPalwRowStreamMessage {
            pruning_point_hash: Some(crate::pb::Hash { bytes: vec![1; 64] }),
            generation: kaspa_consensus_core::palw_row_stream_v1::PALW_ROW_STREAM_CURRENT_GENERATION_V1,
            byte_len: 4,
            generation_bytes: vec![9; 4],
        };
        assert!(row_stream_generation_bounded_v1(&KaspadMessagePayload::PruningPointPalwRowStream(ok.clone())));
        let mut history = ok.clone();
        history.generation = 2;
        assert!(!row_stream_generation_bounded_v1(&KaspadMessagePayload::PruningPointPalwRowStream(history)));
        let mut truncated = ok.clone();
        truncated.byte_len = 3;
        assert!(!row_stream_generation_bounded_v1(&KaspadMessagePayload::PruningPointPalwRowStream(truncated)));
        let mut unnamed = ok;
        unnamed.pruning_point_hash = None;
        assert!(!row_stream_generation_bounded_v1(&KaspadMessagePayload::PruningPointPalwRowStream(unnamed)));
    }
}

#[cfg(test)]
mod candidate_summary_route_tests {
    use super::*;
    use crate::pb::{
        BlockLocatorMessage, BlockMessage, IbdCandidateSummaryMessage, IbdChainBlockLocatorMessage, PruningPointProofMessage,
    };
    use crate::{dequeue_with_timeout, make_response};
    use std::time::Duration;

    pub(super) fn router() -> Router {
        let (outgoing_route, _) = mpsc_channel(8);
        let (hub_sender, _) = mpsc_channel(8);
        Router {
            identity: Default::default(),
            net_address: "127.0.0.1:26311".parse().unwrap(),
            is_outbound: true,
            connection_started: Instant::now(),
            routing_map_by_type: Default::default(),
            routing_map_by_id: Default::default(),
            outgoing_route,
            hub_sender,
            mutable_state: Mutex::new(RouterMutableState::new(None, None)),
            outgoing_budget: connection_budget(),
            gc2_certificate_limit_v1: AtomicU32::new(0),
            gc2_notice_frame: std::sync::OnceLock::new(),
            gc2_fragment_sink: std::sync::OnceLock::new(),
            gc2_fragment_sender: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    #[test]
    fn abandoning_a_prepared_send_restores_capacity_without_delivering_the_body() {
        let mut router = router();
        let (outgoing, mut rx) = mpsc_channel(1);
        router.outgoing_route = outgoing;
        let body = || make_message!(KaspadMessagePayload::EvmTransaction, crate::pb::EvmTransactionMessage { raw: vec![1] });
        let send = router.prepare_enqueue(body()).unwrap();
        assert!(matches!(router.prepare_enqueue(body()), Err(ProtocolError::OutgoingRouteCapacityReached(_))));
        assert!(rx.try_recv().is_err());
        drop(send);
        assert_eq!(router.queued_outgoing_messages_v1(), 0);
        assert!(rx.try_recv().is_err());
        let next = router.prepare_enqueue(body()).unwrap();
        next();
        assert!(rx.try_recv().is_ok());
        assert!(rx.try_recv().is_err());
    }

    // t12 2026-10-31: optional summary timeout was tolerated, but its late reply
    // reached the next block request and disconnected an otherwise usable peer.
    #[tokio::test]
    async fn a_shared_summary_route_reproduces_the_relay_disconnect() {
        let router = router();
        let mut route = router.subscribe(vec![]);
        let expired: Result<_, ProtocolError> =
            dequeue_with_timeout!(route, KaspadMessagePayload::IbdCandidateSummary, Duration::from_millis(1));
        assert!(expired.is_err());
        router
            .route_to_flow(make_response!(
                KaspadMessagePayload::IbdCandidateSummary,
                IbdCandidateSummaryMessage::default(),
                route.id()
            ))
            .unwrap();
        router.route_to_flow(make_response!(KaspadMessagePayload::Block, BlockMessage::default(), route.id())).unwrap();
        let block: Result<_, ProtocolError> = dequeue_with_timeout!(route, KaspadMessagePayload::Block);
        assert!(matches!(block, Err(ProtocolError::UnexpectedMessage(..))));
    }

    #[test]
    fn late_challenger_proof_stays_off_the_ibd_route() {
        let router = router();
        let mut ibd =
            router.subscribe(vec![KaspadMessagePayloadType::IbdChainBlockLocator, KaspadMessagePayloadType::PruningPointProof]);
        let mut challenger = router.subscribe_with_capacity(vec![], 1);
        let proof = || KaspadMessagePayload::PruningPointProof(PruningPointProofMessage::default());
        router.route_to_flow(KaspadMessage { payload: Some(proof()), response_id: challenger.id(), request_id: 0 }).unwrap();
        router
            .route_to_flow(KaspadMessage {
                payload: Some(KaspadMessagePayload::IbdChainBlockLocator(IbdChainBlockLocatorMessage::default())),
                response_id: 0,
                request_id: 0,
            })
            .unwrap();
        router.route_to_flow(KaspadMessage { payload: Some(proof()), response_id: 0, request_id: 0 }).unwrap();

        assert!(matches!(ibd.try_recv().unwrap().payload, Some(KaspadMessagePayload::IbdChainBlockLocator(_))));
        assert!(matches!(ibd.try_recv().unwrap().payload, Some(KaspadMessagePayload::PruningPointProof(_))));
        assert!(matches!(challenger.try_recv().unwrap().payload, Some(KaspadMessagePayload::PruningPointProof(_))));
    }

    #[tokio::test]
    async fn late_candidate_summaries_do_not_poison_block_or_locator_responses() {
        let router = router();
        let mut relay = router.subscribe(vec![]);
        let mut summary = router.subscribe(vec![]);
        let expired: Result<_, ProtocolError> =
            dequeue_with_timeout!(summary, KaspadMessagePayload::IbdCandidateSummary, Duration::from_millis(1));
        assert!(expired.is_err());
        // A late reply before the block, then another before the locator.
        for payload in
            [KaspadMessagePayload::Block(BlockMessage::default()), KaspadMessagePayload::BlockLocator(BlockLocatorMessage::default())]
        {
            router
                .route_to_flow(make_response!(
                    KaspadMessagePayload::IbdCandidateSummary,
                    IbdCandidateSummaryMessage::default(),
                    summary.id()
                ))
                .unwrap();
            router.route_to_flow(KaspadMessage { payload: Some(payload), response_id: relay.id(), request_id: 0 }).unwrap();
        }
        let block: Result<_, ProtocolError> = dequeue_with_timeout!(relay, KaspadMessagePayload::Block);
        assert!(block.is_ok());
        let locator: Result<_, ProtocolError> = dequeue_with_timeout!(relay, KaspadMessagePayload::BlockLocator);
        assert!(locator.is_ok());
        // Late replies stay on the live optional route; they do not cause a no-route disconnect.
        assert!(summary.try_recv().is_ok());
        assert!(summary.try_recv().is_ok());
        assert!(relay.try_recv().is_err());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NegotiatedFrame {
    profile: kaspa_hashes::Hash64,
    limit: u32,
    fragments: bool,
    notice: Option<NoticeFrame>,
}

type Fragment = crate::pb::Gc2CertificateBroadcastMessage;

struct FragmentSink(Box<dyn Fn(Fragment) + Send + Sync>);

impl Debug for FragmentSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GC2 notice sink")
    }
}

impl NegotiatedFrame {
    fn width(&self, cap: u32) -> Option<u32> {
        // Two tags + worst-case u32 varints and a length-delimited 64-byte digest.
        // Even including metadata, each message fits the old certificate budget.
        const OVERHEAD: u32 = 2 * (1 + 5) + 1 + 1 + 64;
        if !self.fragments || self.notice.is_none() || cap != self.limit {
            return None;
        }
        self.limit.checked_sub(OVERHEAD).filter(|width| *width >= 8)
    }

    fn accepts_piece(&self, cap: u32, p: &Fragment) -> bool {
        use kaspa_consensus_core::palw_gc2::court_v3::notice::PREFIX;
        let Some(width) = self.width(cap) else { return false };
        let Some((rules, bounds)) = self.notice else { return false };
        let Ok(maximum) = bounds.maximum(rules.max_notice_bytes) else { return false };
        let Some(left) = p.notice_total.checked_sub(p.notice_offset) else { return false };
        p.notice_total > cap
            && p.notice_total <= maximum
            && left != 0
            && p.notice_offset.is_multiple_of(width)
            && p.certificate.len() == left.min(width) as usize
            && p.original_block.len() == 64
            && p.original_block.iter().any(|b| *b != 0)
            && p.notice_digest.len() == 64
            && (p.notice_offset != 0 || p.certificate.starts_with(PREFIX))
    }
}

type NoticeFrame = (
    kaspa_consensus_core::palw_gc2::court_v3::Activation,
    kaspa_consensus_core::palw_gc2::court_v3::notice::Bounds,
);

fn gc2_message_bounded_v1(payload: &KaspadMessagePayload, frame_limit: usize, contract: Option<&NoticeFrame>) -> bool {
    use kaspa_consensus_core::palw_gc2::certificate::{HEADER_BYTES, VOTE_BYTES, MAGIC};
    let hash = |bytes: &[u8]| bytes.len() == 64;
    match payload {
        KaspadMessagePayload::Gc2CertificateBroadcast(raw) => {
            let b = &raw.certificate;
            if frame_limit == 0 || !hash(&raw.original_block) || b.len() > frame_limit
                || raw.notice_total != 0 || raw.notice_offset != 0 || !raw.notice_digest.is_empty() { return false; }
            use kaspa_consensus_core::palw_gc2::court_v3::notice::{Notice, PREFIX};
            if b.starts_with(PREFIX) {
                let Some(&(rules, bounds)) = contract else { return false };
                return Notice::read(b, rules, bounds)
                    .is_ok_and(|notice| notice.original().as_byte_slice() == raw.original_block.as_slice());
            }
            if b.len() < HEADER_BYTES || &b[..8] != MAGIC || b[8..10] != 1u16.to_le_bytes() { return false; }
            let n = u16::from_le_bytes(b[HEADER_BYTES-2..HEADER_BYTES].try_into().unwrap()) as usize;
            n > 0 && n.checked_mul(VOTE_BYTES).and_then(|n| n.checked_add(HEADER_BYTES)) == Some(b.len())
        }
        KaspadMessagePayload::Gc2CertificateInventoryRequest(raw) =>
            frame_limit != 0 && hash(&raw.protocol_profile) && hash(&raw.after_certificate_id) && (1..=16).contains(&raw.limit),
        KaspadMessagePayload::Gc2CertificateInventory(raw) =>
            frame_limit != 0 && hash(&raw.protocol_profile) && hash(&raw.after_certificate_id)
                && raw.entries.len() <= 16 * 128 && raw.entries.len().is_multiple_of(128)
                && (raw.complete || !raw.entries.is_empty()),
        KaspadMessagePayload::Gc2CertificateRequest(raw) =>
            frame_limit != 0 && hash(&raw.protocol_profile) && hash(&raw.certificate_id),
        _ => true,
    }
}
#[cfg(test)]
mod gc2_relay_bounds_tests {
    use super::*;
    #[test]
    fn negotiated_notice_frames_reach_the_existing_replay_flow_only_as_complete_originals() {
        use crate::pb::Gc2CertificateBroadcastMessage;
        use kaspa_consensus_core::palw_gc2::court_v3::{
            Activation,
            notice::{Bounds, FIELDS, PREFIX},
        };
        use kaspa_hashes::Hash64;
        let h = Hash64::from_u64_word;
        let bounds = Bounds { fields: [1; FIELDS] };
        let rules = Activation {
            network: h(1),
            genesis: h(2),
            profile: h(3),
            rules: h(4),
            checkpoint: h(5),
            from_daa: 10,
            max_notice_bytes: bounds.maximum(u32::MAX).unwrap(),
        };
        let contract = (rules, bounds);
        let mut bytes = PREFIX.to_vec();
        for i in 1..=9 {
            bytes.extend_from_slice(h(i).as_byte_slice());
        }
        bytes.extend_from_slice(&[2, 0]); // Admissible at the selected parent, no historical location
        for i in 0..FIELDS {
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.push(i as u8);
        }
        let check = |original: Hash64, data: &[u8], cap, contract: Option<&NoticeFrame>| {
            let raw = Gc2CertificateBroadcastMessage { original_block: original.as_byte_slice().to_vec(), certificate: data.to_vec(),..Default::default() };
            gc2_message_bounded_v1(&KaspadMessagePayload::Gc2CertificateBroadcast(raw), cap, contract)
        };
        let n = bytes.len();
        let router = super::candidate_summary_route_tests::router();
        let mut relay = router.subscribe(vec![KaspadMessagePayloadType::Gc2CertificateBroadcast]);
        let send = || {
            let raw = Gc2CertificateBroadcastMessage { original_block: h(7).as_byte_slice().to_vec(), certificate: bytes.clone(),..Default::default() };
            router.route_to_flow(KaspadMessage {
                payload: Some(KaspadMessagePayload::Gc2CertificateBroadcast(raw)),
                response_id: BLANK_ROUTE_ID,
                request_id: BLANK_ROUTE_ID,
            })
        };
        let fixed = NegotiatedFrame { profile: rules.profile, limit: n as u32, fragments:false, notice: Some(contract) };
        assert!(send().is_err());
        router.install_gc2_frame(fixed).unwrap();
        router.install_gc2_frame(fixed).unwrap();
        assert!(router.install_gc2_frame(NegotiatedFrame { profile: h(77), ..fixed }).is_err());
        assert!(router.install_gc2_frame(NegotiatedFrame { limit: fixed.limit + 1, ..fixed }).is_err());
        assert!(router.install_gc2_frame(NegotiatedFrame { notice: None, ..fixed }).is_err());
        send().unwrap();
        assert!(relay.try_recv().is_ok());
        assert!(relay.try_recv().is_err());
        assert!(check(h(7), &bytes, n, Some(&contract)));
        assert!(!check(h(7), &bytes, n, None));
        assert!(!check(h(7), &bytes, n, Some(&(Activation { profile: h(77), ..rules }, bounds))));
        assert!(!check(h(7), &bytes, n - 1, Some(&contract)));
        assert!(!check(h(8), &bytes, n, Some(&contract)));
        assert!(!check(h(7), &bytes[..n - 1], n, Some(&contract)));
        bytes.push(0);
        assert!(!check(h(7), &bytes, n + 1, Some(&contract)));
        bytes.pop();
        bytes[n - 1] = 0; // repeated field
        assert!(!check(h(7), &bytes, n, Some(&contract)));
    }

    #[test]
    fn gc2_fragments_are_opt_in_and_never_enlarge_the_legacy_frame_or_reach_certificate_routes() {
        use kaspa_consensus_core::palw_gc2::court_v3::{
            Activation,
            notice::{Bounds, FIELDS, PREFIX},
        };
        use kaspa_hashes::Hash64;
        use prost::Message;
        let h = Hash64::from_u64_word;
        let bounds = Bounds { fields: [7; FIELDS] };
        let rules = Activation {
            network: h(1),
            genesis: h(2),
            profile: h(3),
            rules: h(4),
            checkpoint: h(5),
            from_daa: 10,
            max_notice_bytes: bounds.maximum(u32::MAX).unwrap(),
        };
        let cap = 160u32;
        let negotiated = NegotiatedFrame { profile: rules.profile, limit: cap, fragments: true, notice: Some((rules, bounds)) };
        let width = negotiated.width(cap).unwrap();
        let mut bytes = PREFIX.to_vec();
        bytes.resize(rules.max_notice_bytes as usize, 1);
        let piece = |offset: u32| Fragment {
            original_block: h(7).as_byte_slice().to_vec(),
            certificate: bytes[offset as usize..bytes.len().min((offset + width) as usize)].to_vec(),
            notice_total: bytes.len() as u32,
            notice_offset: offset,
            notice_digest: vec![9; 64],
        };
        let packet = |fragment| make_message!(KaspadMessagePayload::Gc2CertificateBroadcast, fragment);
        let old = super::candidate_summary_route_tests::router();
        old.install_gc2_frame(NegotiatedFrame { fragments: false, ..negotiated }).unwrap();
        assert!(old.route_to_flow(packet(piece(0))).is_err());
        let inactive = super::candidate_summary_route_tests::router();
        inactive.install_gc2_frame(NegotiatedFrame { notice: None, ..negotiated }).unwrap();
        assert!(inactive.route_to_flow(packet(piece(0))).is_err());
        let peer = super::candidate_summary_route_tests::router();
        peer.install_gc2_frame(negotiated).unwrap();
        let mut ordinary = peer.subscribe(vec![KaspadMessagePayloadType::Gc2CertificateBroadcast]);
        let received = Arc::new(Mutex::new(Vec::new()));
        let source = received.clone();
        assert!(peer.set_gc2_fragment_sink_v3(move |p| source.lock().extend_from_slice(&p.certificate)));
        assert!(!peer.set_gc2_fragment_sink_v3(|_| {}));
        let legacy = packet(Fragment {
            original_block: h(7).as_byte_slice().to_vec(),
            certificate: vec![1; cap as usize],
            ..Default::default()
        });
        for offset in (0..bytes.len() as u32).step_by(width as usize) {
            let msg = packet(piece(offset));
            assert!(msg.encoded_len() <= legacy.encoded_len());
            peer.route_to_flow(msg).unwrap();
        }
        assert_eq!(*received.lock(), bytes);
        assert!(ordinary.try_recv().is_err());
        for invalid in [
            Fragment { notice_total: rules.max_notice_bytes + 1, ..piece(0) },
            Fragment { notice_offset: 1, ..piece(0) },
            Fragment { notice_digest: vec![], ..piece(0) },
            Fragment { certificate: vec![0; width as usize], ..piece(0) },
            Fragment { certificate: vec![0; cap as usize], ..piece(width) },
        ] {
            assert!(peer.route_to_flow(packet(invalid)).is_err());
        }
        let mut routed = packet(piece(0));
        routed.response_id = ordinary.id();
        assert!(peer.route_to_flow(routed).is_err());
        assert!(ordinary.try_recv().is_err());
        let lease = peer.try_gc2_fragment_sender_v3().unwrap();
        assert!(peer.try_gc2_fragment_sender_v3().is_none());
        drop(lease);
        assert!(peer.try_gc2_fragment_sender_v3().is_some());
    }

    #[test]
    fn gc2_messages_require_negotiation_and_exact_bounded_extents() {
        use crate::pb::*;
        use kaspa_consensus_core::palw_gc2::certificate::{HEADER_BYTES, VOTE_BYTES, MAGIC};
        let mut cert = vec![1; HEADER_BYTES + VOTE_BYTES];
        cert[..8].copy_from_slice(MAGIC); cert[8..10].copy_from_slice(&1u16.to_le_bytes());
        cert[HEADER_BYTES-2..HEADER_BYTES].copy_from_slice(&1u16.to_le_bytes());
        let mut raw = Gc2CertificateBroadcastMessage { original_block: vec![1;64], certificate:cert,..Default::default() };
        assert!(!gc2_message_bounded_v1(&KaspadMessagePayload::Gc2CertificateBroadcast(raw.clone()),0, None));
        assert!(gc2_message_bounded_v1(&KaspadMessagePayload::Gc2CertificateBroadcast(raw.clone()),raw.certificate.len(), None));
        let len=raw.certificate.len(); raw.certificate.push(0);
        assert!(!gc2_message_bounded_v1(&KaspadMessagePayload::Gc2CertificateBroadcast(raw),len+1, None));
        let mut page=Gc2CertificateInventoryMessage { protocol_profile:vec![1;64],after_certificate_id:vec![0;64],entries:vec![2;16*128],complete:false };
        assert!(gc2_message_bounded_v1(&KaspadMessagePayload::Gc2CertificateInventory(page.clone()),len, None));
        page.entries.push(0);
        assert!(!gc2_message_bounded_v1(&KaspadMessagePayload::Gc2CertificateInventory(page),len, None));
    }
}
