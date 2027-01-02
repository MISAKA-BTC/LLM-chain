//!
//! Implements [`UtxoProcessor`], which is the main component
//! of the UTXO subsystem. It is responsible for managing and
//! coordinating multiple [`UtxoContext`] instances acting as
//! a hub for UTXO event dispersal and related processing.
//!

use crate::imports::*;
// use futures::pin_mut;
use kaspa_notify::{
    listener::ListenerId,
    scope::{Scope, UtxosChangedScope, VirtualChainChangedScope, VirtualDaaScoreChangedScope},
};
use kaspa_rpc_core::{
    GetServerInfoResponse, RpcFeeEstimate,
    api::{
        ctl::{RpcCtl, RpcState},
        ops::{RPC_API_REVISION, RPC_API_VERSION},
    },
    message::UtxosChangedNotification,
};
use kaspa_wrpc_client::KaspaRpcClient;
use workflow_core::channel::{Channel, DuplexChannel, Receiver, Sender};
use workflow_core::task::spawn;

use crate::events::Events;
use crate::result::Result;
use crate::utxo::palw_locks::{self, PalwLocks};
use crate::utxo::{Maturity, OutgoingTransaction, PendingUtxoEntryReference, SyncMonitor, UtxoContext, UtxoEntryId};
use crate::wallet::WalletBusMessage;
use kaspa_rpc_core::{
    Notification,
    notify::connection::{ChannelConnection, ChannelType},
};

#[derive(Clone)]
struct Listener {
    id: ListenerId,
    generation: u64,
    receiver: Receiver<Notification>,
}

pub struct Inner {
    /// Coinbase UTXOs in stasis
    stasis: DashMap<UtxoEntryId, PendingUtxoEntryReference>,
    /// UTXOs pending maturity
    pending: DashMap<UtxoEntryId, PendingUtxoEntryReference>,
    /// Outgoing Transactions
    outgoing: DashMap<TransactionId, OutgoingTransaction>,
    /// Address to UtxoContext map (maps all addresses used by
    /// all UtxoContexts to their respective UtxoContexts)
    address_to_utxo_context_map: DashMap<Arc<Address>, UtxoContext>,
    // ---
    current_daa_score: Arc<AtomicU64>,
    network_id: Arc<Mutex<Option<NetworkId>>>,
    // Runtime DNS authority is per processor; remember the global policy values so
    // SDK maturity-period updates propagate without sharing observed anchors.
    network_runtime_params: Mutex<HashMap<NetworkId, (Arc<NetworkParams>, (u64, u64))>>,
    rpc: Mutex<Option<Rpc>>,
    is_connected: AtomicBool,
    listener: Mutex<Option<Listener>>,
    rpc_binding: AtomicU64,
    subscription_changed: Channel<()>,
    // Each run owns a fresh stop request and completion pair.
    task_guard: AsyncMutex<Option<(Sender<()>, Receiver<()>)>>,
    task_is_running: AtomicBool,
    sync_proc: SyncMonitor,
    multiplexer: Multiplexer<Box<Events>>,
    wallet_bus: Option<Channel<WalletBusMessage>>,
    notification_guard: AsyncRwLock<()>,
    connect_disconnect_guard: AsyncMutex<()>,
    sync_binding: AsyncMutex<()>,
    metrics: Arc<Metrics>,
    metrics_kinds: Mutex<Vec<MetricsUpdateKind>>,
    connection_signaler: Mutex<Option<Sender<std::result::Result<(), String>>>>,
    fee_rate_task_ctl: DuplexChannel,
    fee_rate_task_is_running: AtomicBool,
    /// The DAA score at which the DNS confirmed anchor was last polled
    /// (`get_dns_confirmation` → `NetworkParams::set_dns_confirmed_anchor_daa`). The anchor
    /// only moves at attestation-epoch cadence, so polling it on every virtual DAA tick would
    /// be pure chatter; this throttles the refresh to ~once per epoch worth of DAA.
    dns_anchor_polled_at_daa: AtomicU64,
    /// Bind an asynchronous DNS observation to the RPC/network connection that
    /// began it; reset and publication share this mutex, never an await.
    dns_anchor_connection_generation: Mutex<u64>,
    palw_locks: Mutex<Option<Arc<PalwLocks>>>,
    palw_lock_revision: AtomicU64,
    palw_lock_refresh: AsyncMutex<()>,
    palw_refresh_running: AtomicBool,
}

impl Inner {
    pub fn new(
        rpc: Option<Rpc>,
        network_id: Option<NetworkId>,
        multiplexer: Multiplexer<Box<Events>>,
        wallet_bus: Option<Channel<WalletBusMessage>>,
    ) -> Self {
        Self {
            stasis: DashMap::new(),
            pending: DashMap::new(),
            outgoing: DashMap::new(),
            address_to_utxo_context_map: DashMap::new(),
            current_daa_score: Arc::new(AtomicU64::new(0)),
            network_id: Arc::new(Mutex::new(network_id)),
            network_runtime_params: Mutex::new(HashMap::new()),
            rpc: Mutex::new(rpc.clone()),
            is_connected: AtomicBool::new(false),
            listener: Mutex::new(None),
            rpc_binding: AtomicU64::new(0),
            subscription_changed: Channel::oneshot(),
            task_guard: AsyncMutex::new(None),
            task_is_running: AtomicBool::new(false),
            sync_proc: SyncMonitor::new(rpc.clone(), &multiplexer),
            multiplexer,
            wallet_bus,
            notification_guard: Default::default(),
            connect_disconnect_guard: Default::default(),
            sync_binding: Default::default(),
            metrics: Arc::new(Metrics::default()),
            metrics_kinds: Mutex::new(vec![]),
            connection_signaler: Mutex::new(None),
            fee_rate_task_ctl: DuplexChannel::oneshot(),
            fee_rate_task_is_running: AtomicBool::new(false),
            dns_anchor_polled_at_daa: AtomicU64::new(0),
            dns_anchor_connection_generation: Mutex::new(0),
            palw_locks: Mutex::new(None),
            palw_lock_revision: AtomicU64::new(0),
            palw_lock_refresh: AsyncMutex::new(()),
            palw_refresh_running: AtomicBool::new(false),
        }
    }
}

#[derive(Clone)]
pub struct UtxoProcessor {
    inner: Arc<Inner>,
}

impl UtxoProcessor {
    pub fn new(
        rpc: Option<Rpc>,
        network_id: Option<NetworkId>,
        multiplexer: Option<Multiplexer<Box<Events>>>,
        wallet_bus: Option<Channel<WalletBusMessage>>,
    ) -> Self {
        let multiplexer = multiplexer.unwrap_or_default();
        UtxoProcessor { inner: Arc::new(Inner::new(rpc, network_id, multiplexer, wallet_bus)) }
    }

    pub fn rpc_api(&self) -> Arc<DynRpcApi> {
        self.inner.rpc.lock().unwrap().as_ref().expect("UtxoProcessor RPC not initialized").rpc_api().clone()
    }

    pub fn try_rpc_api(&self) -> Option<Arc<DynRpcApi>> {
        self.inner.rpc.lock().unwrap().as_ref().map(|rpc| rpc.rpc_api()).cloned()
    }

    pub fn rpc_ctl(&self) -> RpcCtl {
        self.inner.rpc.lock().unwrap().as_ref().expect("UtxoProcessor RPC not initialized").rpc_ctl().clone()
    }

    pub fn try_rpc_ctl(&self) -> Option<RpcCtl> {
        self.inner.rpc.lock().unwrap().as_ref().map(|rpc| rpc.rpc_ctl()).cloned()
    }

    pub fn rpc_url(&self) -> Option<String> {
        self.try_rpc_ctl()?.descriptor()
    }

    pub fn rpc_client(&self) -> Option<Arc<KaspaRpcClient>> {
        self.try_rpc_api()?.downcast_arc::<KaspaRpcClient>().ok()
    }

    pub async fn bind_rpc(&self, rpc: Option<Rpc>) -> Result<()> {
        // Rebinding must be able to invalidate an in-flight handshake without
        // waiting for the previous server to reply.
        // Serialize the handoff with notification application (write side)
        // and handshake publication, without holding either guard for RPC I/O.
        let handoff = self.notification_lock().await;
        let sync_binding = self.inner.sync_binding.lock().await;
        let previous = {
            let mut generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
            let previous = self.try_rpc_api().zip(self.take_listener());
            self.inner.rpc_binding.fetch_add(1, Ordering::SeqCst);
            self.inner.rpc.lock().unwrap().clone_from(&rpc);
            self.inner.is_connected.store(false, Ordering::SeqCst);
            self.invalidate_dns_anchor_connection(&mut generation);
            self.inner.metrics.unregister_sink();
            previous
        };
        let rpc_api = rpc.as_ref().map(|rpc| rpc.rpc_api().clone());
        self.metrics().bind_rpc(rpc_api);
        self.sync_proc().bind_rpc(rpc).await?;
        let _ = self.inner.subscription_changed.sender.try_send(());
        drop(sync_binding);
        drop(handoff);
        if let Some((api, id)) = previous {
            Self::release_listener(&api, id).await;
        }
        Ok(())
    }

    pub fn metrics(&self) -> &Arc<Metrics> {
        &self.inner.metrics
    }

    pub fn wallet_bus(&self) -> &Option<Channel<WalletBusMessage>> {
        &self.inner.wallet_bus
    }

    pub fn has_rpc(&self) -> bool {
        self.inner.rpc.lock().unwrap().is_some()
    }

    pub fn multiplexer(&self) -> &Multiplexer<Box<Events>> {
        &self.inner.multiplexer
    }

    pub async fn notification_lock(&self) -> AsyncRwLockReadGuard<'_, ()> {
        self.inner.notification_guard.read().await
    }

    pub fn sync_proc(&self) -> &SyncMonitor {
        &self.inner.sync_proc
    }

    pub fn listener_id(&self) -> Result<ListenerId> {
        self.inner.listener.lock().unwrap().as_ref().map(|listener| listener.id).ok_or(Error::ListenerId)
    }

    fn take_listener(&self) -> Option<ListenerId> {
        let listener = self.inner.listener.lock().unwrap().take()?;
        listener.receiver.close();
        Some(listener.id)
    }

    fn listener_rpc(&self) -> Result<(Arc<DynRpcApi>, ListenerId)> {
        let _generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
        Ok((self.try_rpc_api().ok_or(Error::NotConnected)?, self.listener_id()?))
    }

    pub fn set_network_id(&self, network_id: &NetworkId) {
        if let Err(error) = self.try_set_network_id(network_id) {
            log_warn!("UtxoProcessor: {error}");
        }
    }

    pub fn try_set_network_id(&self, network_id: &NetworkId) -> Result<()> {
        let mut generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
        if self.is_connected() {
            return Err(Error::NetworkTypeConnected);
        }
        self.invalidate_dns_anchor_connection(&mut generation);
        self.inner.network_id.lock().unwrap().replace(*network_id);
        if let Ok(params) = self.network_params() {
            params.set_dns_confirmed_anchor_daa(0);
        }
        Ok(())
    }

    fn invalidate_dns_anchor_connection(&self, generation: &mut u64) {
        *generation = generation.wrapping_add(1);
        self.invalidate_palw_locks();
        self.inner.dns_anchor_polled_at_daa.store(0, Ordering::Relaxed);
        if let Ok(params) = self.network_params() {
            params.set_dns_confirmed_anchor_daa(0);
        }
    }

    fn publish_dns_anchor_observation(&self, params: &NetworkParams, started: u64, observation: Option<(bool, u64)>) {
        let generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
        if *generation == started && self.is_connected() {
            params.set_dns_confirmed_anchor_daa(dns_shortcut_after_poll(observation));
        }
    }

    pub(crate) fn payment_reservations_changed(&self) {
        self.invalidate_palw_locks();
        self.schedule_palw_refresh();
    }

    fn invalidate_palw_locks(&self) {
        let mut locks = self.inner.palw_locks.lock().unwrap();
        self.inner.palw_lock_revision.fetch_add(1, Ordering::SeqCst);
        locks.take();
    }

    pub(crate) fn requires_palw_locks(&self) -> bool {
        self.network_id().is_ok_and(palw_locks::requires_palw_locks)
    }

    pub(crate) fn palw_locks(&self) -> Result<Option<Arc<PalwLocks>>> {
        if !self.requires_palw_locks() {
            return Ok(None);
        }
        self.inner.palw_locks.lock().unwrap().clone().map(Some).ok_or_else(palw_locks::unavailable)
    }

    pub(crate) fn check_palw_inputs(
        &self,
        points: impl IntoIterator<Item = kaspa_consensus_core::tx::TransactionOutpoint>,
    ) -> Result<()> {
        if let Some(locks) = self.palw_locks()? {
            locks.check(points)?;
        }
        Ok(())
    }

    pub(crate) async fn refresh_palw_locks(&self) -> Result<Option<Arc<PalwLocks>>> {
        if !self.requires_palw_locks() {
            return Ok(None);
        }
        let _refresh = self.inner.palw_lock_refresh.lock().await;
        let (generation, revision, daa, rpc) = {
            let generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
            let mut locks = self.inner.palw_locks.lock().unwrap();
            let daa = self.current_daa_score().ok_or_else(palw_locks::unavailable)?;
            let rpc = self.try_rpc_api().ok_or_else(palw_locks::unavailable)?;
            // Clear before a refresh so an unconfirmed view cannot be used by synchronous callers.
            locks.take();
            (*generation, self.inner.palw_lock_revision.load(Ordering::SeqCst), daa, rpc)
        };
        let session = crate::utxo::payments::session_guard(&rpc);
        let network = self.network_id()?;
        let held = crate::utxo::payments::held(network).await?;
        #[cfg(unix)]
        let book = misaka_input_reservations::root()?;
        #[cfg(unix)]
        let provisioned = book.try_exists()?;
        #[cfg(not(unix))]
        let provisioned = false;
        // Do not require the publication RPC for an empty, unprovisioned
        // wallet. Payments and shared reservations need the exact ledger.
        let live = if provisioned || !held.is_empty() {
            Some(crate::utxo::payments::Live::read(rpc.as_ref(), network).await?)
        } else {
            None
        };
        let view = kaspa_rpc_core::payment_locks::read_payment_locks(rpc.as_ref()).await?;
        session()?;
        if view.network_id != network || view.daa_score != daa {
            return Err(palw_locks::unavailable());
        }
        if let Some(publication) = &live {
            publication.check_locks(&view)?;
        }
        #[cfg(unix)]
        let points = {
            let mut points = Vec::<kaspa_consensus_core::tx::TransactionOutpoint>::new();
            if provisioned {
                let contexts: HashMap<_, _> = self.inner.address_to_utxo_context_map.iter()
                    .map(|entry| (entry.value().id(), entry.value().clone())).collect();
                for context in contexts.into_values() {
                    for entry in context.context().map.values() {
                        points.push(entry.outpoint().into());
                    }
                }
            }
            points
        };
        #[cfg(unix)]
        let inventory = || -> Result<_> {
            if book.try_exists()? != provisioned {
                return Err(Error::StaleUtxoObservation);
            }
            let genesis = live.as_ref().map(|p| p.genesis()).unwrap_or_default();
            Ok(misaka_input_reservations::shared::reserved_read_only(&book, genesis, points.iter().copied())?)
        };
        #[cfg(unix)]
        let original = inventory()?;
        if let Some(publication) = &live {
            publication.recheck(rpc.as_ref()).await?;
        }
        if crate::utxo::payments::held(network).await? != held || self.network_id()? != network
            || !self.try_rpc_api().is_some_and(|current| Arc::ptr_eq(&current, &rpc))
        {
            return Err(Error::StaleUtxoObservation);
        }
        #[cfg(unix)]
        let held = {
            if inventory()? != original {
                return Err(Error::StaleUtxoObservation);
            }
            let mut held = held;
            held.extend(original);
            held
        };
        session()?;
        let locks = Arc::new(PalwLocks::from_checked(view, held));
        self.with_utxo_observation_generation(generation, || {
            let mut current = self.inner.palw_locks.lock().unwrap();
            if self.current_daa_score() != Some(daa) || self.inner.palw_lock_revision.load(Ordering::SeqCst) != revision {
                return Err(palw_locks::unavailable());
            }
            current.replace(Arc::clone(&locks));
            Ok(Some(locks))
        })
    }

    // Notifications invalidate inline. The RPC reads run independently so the
    // DAA and UTXO notifications that establish a new view can keep advancing.
    fn schedule_palw_refresh(&self) {
        if !self.is_connected() || !self.has_rpc() || self.inner.palw_refresh_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let processor = self.clone();
        spawn(async move {
            loop {
                let revision = processor.inner.palw_lock_revision.load(Ordering::SeqCst);
                processor.refresh_palw_balances().await;
                processor.inner.palw_refresh_running.store(false, Ordering::SeqCst);
                if processor.inner.palw_lock_revision.load(Ordering::SeqCst) == revision
                    || !processor.is_connected()
                    || processor.inner.palw_refresh_running.swap(true, Ordering::SeqCst)
                {
                    break;
                }
            }
        });
    }

    async fn refresh_palw_balances(&self) {
        if self.requires_palw_locks() {
            let generation = self.utxo_observation_generation();
            match crate::utxo::payments::reconcile(self).await {
                Ok(state) => {
                    if let Err(error) = self.apply_selected_payments(&state, generation) {
                        log_trace!("Payment selection changed: {error}");
                    }
                }
                Err(error) => log_trace!("Waiting for selected payment history: {error}"),
            }
        }
        let result = self.refresh_palw_locks().await;
        if let Err(error) = result {
            log_trace!("PALW collateral refresh: {error}");
        }
        let contexts: HashMap<_, _> =
            self.inner.address_to_utxo_context_map.iter().map(|entry| (entry.value().id(), entry.value().clone())).collect();
        for context in contexts.into_values() {
            if let Err(error) = context.update_balance().await {
                log_trace!("PALW balance refresh: {error}");
            }
        }
    }

    pub(crate) fn utxo_observation_generation(&self) -> u64 {
        *self.inner.dns_anchor_connection_generation.lock().unwrap()
    }

    // Serialize the synchronous installation of an RPC response with rebind,
    // disconnect and network changes. The guard must never span an await.
    pub(crate) fn with_utxo_observation_generation<T>(&self, started: u64, apply: impl FnOnce() -> Result<T>) -> Result<T> {
        let generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
        if *generation != started {
            return Err(Error::StaleUtxoObservation);
        }
        apply()
    }

    pub(crate) fn with_current_utxo_generation<T>(&self, apply: impl FnOnce() -> Result<T>) -> Result<T> {
        self.with_utxo_observation_generation(self.utxo_observation_generation(), apply)
    }

    pub fn network_id(&self) -> Result<NetworkId> {
        (*self.inner.network_id.lock().unwrap()).ok_or(Error::MissingNetworkId)
    }

    pub fn network_params(&self) -> Result<Arc<NetworkParams>> {
        let network_id = self.network_id()?;
        let config = NetworkParams::from(network_id);
        let periods = (config.coinbase_transaction_maturity_period_daa(), config.user_transaction_maturity_period_daa());
        let mut runtime = self.inner.network_runtime_params.lock().unwrap();
        let (params, previous) = runtime.entry(network_id).or_insert_with(|| (Arc::new(config.for_processor()), periods));
        if periods != *previous {
            params.set_coinbase_transaction_maturity_period_daa(periods.0);
            params.set_user_transaction_maturity_period_daa(periods.1);
            *previous = periods;
        }
        Ok(params.clone())
    }

    pub fn pending(&self) -> &DashMap<UtxoEntryId, PendingUtxoEntryReference> {
        &self.inner.pending
    }

    pub fn outgoing(&self) -> &DashMap<TransactionId, OutgoingTransaction> {
        &self.inner.outgoing
    }

    pub fn stasis(&self) -> &DashMap<UtxoEntryId, PendingUtxoEntryReference> {
        &self.inner.stasis
    }

    pub fn current_daa_score(&self) -> Option<u64> {
        self.is_connected().then_some(self.inner.current_daa_score.load(Ordering::SeqCst))
    }

    pub fn address_to_utxo_context_map(&self) -> &DashMap<Arc<Address>, UtxoContext> {
        &self.inner.address_to_utxo_context_map
    }

    pub fn address_to_utxo_context(&self, address: &Address) -> Option<UtxoContext> {
        self.inner.address_to_utxo_context_map.get(address).map(|v| v.clone())
    }

    pub async fn register_addresses(&self, addresses: Vec<Arc<Address>>, utxo_context: &UtxoContext) -> Result<()> {
        addresses.iter().for_each(|address| {
            self.inner.address_to_utxo_context_map.insert(address.clone(), utxo_context.clone());
        });

        if self.is_connected() {
            if !addresses.is_empty() {
                let addresses = addresses.into_iter().map(|address| (*address).clone()).collect::<Vec<_>>();
                let utxos_changed_scope = UtxosChangedScope::new(addresses);
                let (rpc, listener) = self.listener_rpc()?;
                rpc.start_notify(listener, utxos_changed_scope.into()).await?;
            } else {
                log_error!("registering an empty address list!");
            }
        }
        Ok(())
    }

    pub async fn unregister_addresses(&self, addresses: Vec<Arc<Address>>) -> Result<()> {
        addresses.iter().for_each(|address| {
            self.inner.address_to_utxo_context_map.remove(address);
        });

        if self.is_connected() {
            if !addresses.is_empty() {
                let addresses = addresses.into_iter().map(|address| (*address).clone()).collect::<Vec<_>>();
                let utxos_changed_scope = UtxosChangedScope::new(addresses);
                let (rpc, listener) = self.listener_rpc()?;
                rpc.stop_notify(listener, utxos_changed_scope.into()).await?;
            } else {
                log_error!("unregistering empty address list!");
            }
        }
        Ok(())
    }

    pub async fn notify(&self, event: Events) -> Result<()> {
        self.multiplexer()
            .try_broadcast(Box::new(event))
            .map_err(|_| Error::Custom("multiplexer channel error during notify".to_string()))?;
        Ok(())
    }

    pub fn try_notify(&self, event: Events) -> Result<()> {
        self.multiplexer()
            .try_broadcast(Box::new(event))
            .map_err(|_| Error::Custom("multiplexer channel error during try_notify".to_string()))?;
        Ok(())
    }

    pub async fn handle_daa_score_change(&self, current_daa_score: u64) -> Result<()> {
        self.handle_daa_for_generation(self.utxo_observation_generation(), current_daa_score).await
    }

    async fn handle_daa_for_generation(&self, generation: u64, current_daa_score: u64) -> Result<()> {
        let palw = self.with_utxo_observation_generation(generation, || {
            let palw = self.requires_palw_locks();
            if palw {
                self.invalidate_palw_locks();
            }
            self.inner.current_daa_score.store(current_daa_score, Ordering::SeqCst);
            Ok(palw)
        })?;
        if palw {
            self.schedule_palw_refresh();
        }
        self.refresh_dns_anchor(current_daa_score, generation).await;
        self.with_utxo_observation_generation(generation, || self.try_notify(Events::DaaScoreChange { current_daa_score }))?;
        self.handle_pending_for_generation(current_daa_score, generation).await?;
        self.handle_outgoing(current_daa_score, generation).await
    }

    /// Refresh [`NetworkParams::dns_confirmed_anchor_daa`] from the node's
    /// `get_dns_confirmation` — the input [`UtxoEntryReferenceExtension::dns_settled`] reads to
    /// keep a coinbase Pending until the anchor passes it. Throttled to ~once per 100 DAA (the
    /// attestation-epoch cadence the anchor itself moves at) and inert on networks whose params
    /// carry no settlement. A failed or disconnected poll clears the DNS shortcut:
    /// only the long DAA maturity remains when the node no longer vouches for an anchor.
    async fn refresh_dns_anchor(&self, current_daa_score: u64, expected: u64) {
        let (params, started, rpc) = {
            let generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
            if *generation != expected {
                return;
            }
            let Ok(params) = self.network_params() else { return };
            if params.coinbase_settlement_long_maturity_daa() == 0 {
                return;
            }
            if !self.is_connected() {
                params.set_dns_confirmed_anchor_daa(0);
                return;
            }
            let Some(rpc) = self.try_rpc_api() else {
                params.set_dns_confirmed_anchor_daa(0);
                return;
            };
            let last = self.inner.dns_anchor_polled_at_daa.load(Ordering::Relaxed);
            if current_daa_score < last.saturating_add(100) && last != 0 {
                return;
            }
            self.inner.dns_anchor_polled_at_daa.store(current_daa_score, Ordering::Relaxed);
            (params, *generation, rpc)
        };
        let observation = rpc
            .get_dns_confirmation()
            .await
            .ok()
            .map(|confirmation| (confirmation.available, confirmation.last_dns_confirmed_anchor_daa_score));
        // A delayed success from the previous connection cannot restore an anchor
        // that disconnect/rebind/retirement has revoked. Never hold a mutex across RPC.
        self.publish_dns_anchor_observation(&params, started, observation);
    }

    pub async fn handle_pending(&self, current_daa_score: u64) -> Result<()> {
        self.handle_pending_for_generation(current_daa_score, self.utxo_observation_generation()).await
    }

    #[allow(clippy::mutable_key_type)]
    async fn handle_pending_for_generation(&self, current_daa_score: u64, generation: u64) -> Result<()> {
        self.with_utxo_observation_generation(generation, || Ok(()))?;
        let registered: HashSet<UtxoContext> = self.inner.address_to_utxo_context_map.iter().map(|row| row.value().clone()).collect();
        let mut updated_contexts: HashSet<UtxoContext> =
            registered.into_iter().filter(|context| context.refresh_mature_entries(true)).collect();
        // Selection keeps global rows until the matching context mutation commits.
        // A switch while a notification is awaited cannot orphan the remaining rows.
        let (mature_entries, revived_entries, stowed_entries) = self.with_utxo_observation_generation(generation, || {
            let params = self.network_params()?;
            let mut mature_entries = Vec::new();
            let mut revived_entries = Vec::new();
            let mut stowed_entries = Vec::new();
            for entry in self.inner.pending.iter() {
                if !entry.utxo_context().network_matches_processor() {
                    continue;
                }
                match entry.maturity(&params, current_daa_score) {
                    Maturity::Confirmed => mature_entries.push(entry.value().clone()),
                    Maturity::Stasis => stowed_entries.push(entry.value().clone()),
                    Maturity::Pending => {}
                }
            }
            for entry in self.inner.stasis.iter() {
                if !entry.utxo_context().network_matches_processor() {
                    continue;
                }
                match entry.maturity(&params, current_daa_score) {
                    Maturity::Confirmed => mature_entries.push(entry.value().clone()),
                    Maturity::Pending => revived_entries.push(entry.value().clone()),
                    Maturity::Stasis => {}
                }
            }
            Ok((mature_entries, revived_entries, stowed_entries))
        })?;

        // ------

        let promotions =
            HashMap::group_from(mature_entries.into_iter().map(|utxo| (utxo.inner.utxo_context.clone(), utxo.inner.entry.clone())));
        updated_contexts.extend(promotions.keys().cloned());

        for (context, utxos) in promotions.into_iter() {
            context.promote_for_generation(utxos, generation).await?;
        }

        // ------

        let revivals =
            HashMap::group_from(revived_entries.into_iter().map(|utxo| (utxo.inner.utxo_context.clone(), utxo.inner.entry.clone())));
        updated_contexts.extend(revivals.keys().cloned());

        for (context, utxos) in revivals.into_iter() {
            context.revive_for_generation(utxos, generation).await?;
        }

        let stowed =
            HashMap::group_from(stowed_entries.into_iter().map(|utxo| (utxo.inner.utxo_context.clone(), utxo.inner.entry.clone())));
        for (context, utxos) in stowed {
            if context.stow_pending_coinbases_for_generation(utxos, current_daa_score, generation).await? {
                updated_contexts.insert(context);
            }
        }

        for context in updated_contexts.into_iter() {
            context.update_balance_for_generation(generation).await?;
        }

        Ok(())
    }

    pub(super) fn apply_selected_payments(&self, state: &crate::utxo::payments::State, generation: u64) -> Result<()> {
        self.with_utxo_observation_generation(generation, || {
            let outgoing = self.outgoing().iter().map(|row| row.value().clone()).collect::<Vec<_>>();
            for tx in outgoing {
                if !tx.journaled() || !tx.originating_context().network_matches_processor() {
                    continue;
                }
                let Some(accepted) = state.acceptance(tx.id()) else { continue };
                // Equal DAAs can belong to two distinct accepting blocks.
                let previous = tx.selected_block();
                if previous == accepted.map(|(block, _)| block) {
                    continue;
                }
                let context = tx.originating_context();
                let inputs = tx.utxo_entries().values().cloned().collect::<Vec<_>>();
                if previous.is_some() {
                    let record = crate::storage::TransactionRecord::new_reorg(context, tx.id(), &inputs);
                    self.try_notify(Events::Reorg { record })?;
                    tx.set_selected(None);
                }
                if let Some((_, daa)) = accepted {
                    use crate::storage::TransactionRecord;
                    let record = if tx.is_batch() {
                        TransactionRecord::new_batch(context, &tx, Some(daa))?
                    } else if tx.destination_context().is_some() {
                        TransactionRecord::new_transfer_outgoing(context, &tx, Some(daa), &inputs)?
                    } else {
                        TransactionRecord::new_outgoing(context, &tx, Some(daa))?
                    };
                    self.try_notify(Events::Maturity { record })?;
                    tx.set_selected(accepted);
                }
            }
            Ok(())
        })
    }

    async fn handle_outgoing(&self, current_daa_score: u64, generation: u64) -> Result<()> {
        let mut released = HashMap::new();
        self.with_utxo_observation_generation(generation, || {
            let longevity = self.network_params()?.user_transaction_maturity_period_daa();
            self.inner.outgoing.retain(|_, outgoing| {
                if !outgoing.originating_context().network_matches_processor() {
                    return true;
                }
                let accepted = outgoing.acceptance_daa_score();
                if accepted != 0 && current_daa_score.saturating_sub(accepted) > longevity {
                    let context = outgoing.originating_context();
                    if context.remove_outgoing_transaction(&outgoing.id()).is_some() {
                        let state = context.context();
                        if outgoing.utxo_entries().keys().any(|id| state.map.contains_key(id)) {
                            released.entry(context.id()).or_insert_with(|| context.clone());
                        }
                    }
                    false
                } else {
                    true
                }
            });
            Ok(())
        })?;
        // Re-added inputs can become selectable on expiry alone. Publish
        // after releasing the outgoing map and the generation guard.
        for context in released.into_values() {
            context.update_balance_for_generation(generation).await?;
        }
        Ok(())
    }

    pub fn register_outgoing_transaction(&self, outgoing_transaction: OutgoingTransaction) {
        self.inner.outgoing.insert(outgoing_transaction.id(), outgoing_transaction);
    }

    pub fn cancel_outgoing_transaction(&self, transaction_id: TransactionId) {
        self.inner.outgoing.remove(&transaction_id);
    }

    pub(crate) const DISCOVERY_BATCH: usize = 128;

    pub async fn handle_discovery(&self, record: TransactionRecord) -> Result<()> {
        self.handle_scan_batch(vec![record], self.utxo_observation_generation()).await
    }

    pub(crate) async fn handle_scan_batch(&self, records: Vec<TransactionRecord>, generation: u64) -> Result<()> {
        if let Some(wallet_bus) = self.wallet_bus() {
            // The wallet checks its store before querying timestamps.
            for record in records {
                self.with_utxo_observation_generation(generation, || Ok(()))?;
                wallet_bus.sender.send(WalletBusMessage::ScanDiscovery { record, generation }).await?;
            }
        } else {
            let records = self.resolve_discovery_times(records, generation).await?;
            self.with_utxo_observation_generation(generation, || {
                for record in records {
                    self.try_notify(Events::Discovery { record })?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(crate) async fn resolve_discovery_times(
        &self,
        mut records: Vec<TransactionRecord>,
        generation: u64,
    ) -> Result<Vec<TransactionRecord>> {
        if records.is_empty() {
            return Ok(records);
        }
        let network = self.network_id()?;
        if records.len() > Self::DISCOVERY_BATCH || records.iter().any(|r| r.network_id() != &network) {
            return Err(Error::StaleUtxoObservation);
        }
        let scores = records.iter().map(TransactionRecord::block_daa_score).collect();
        let rpc = self.try_rpc_api().ok_or(Error::NotConnected)?;
        self.with_utxo_observation_generation(generation, || Ok(()))?;
        // The RPC returns a timestamp per input in request order, including
        // duplicates. Reject the entire reply before assigning any partial zip.
        let response = rpc.get_daa_score_timestamp_estimate(scores).await;
        self.with_utxo_observation_generation(generation, || {
            let message = match response {
                Ok(times) if times.len() == records.len() => {
                    for (record, time) in records.iter_mut().zip(times) {
                        record.set_unixtime(time);
                    }
                    return Ok(records);
                }
                Ok(times) => format!("Expected {} discovery timestamps, received {}", records.len(), times.len()),
                Err(err) => format!("Unable to resolve DAA to unixtime: {err}"),
            };
            self.try_notify(Events::Error { message })?;
            Ok(Vec::new())
        })
    }

    pub async fn handle_utxo_changed(&self, utxos: UtxosChangedNotification) -> Result<()> {
        let current_daa_score = self.current_daa_score().ok_or(Error::NotConnected)?;

        #[allow(clippy::mutable_key_type)]
        let mut updated_contexts: HashSet<UtxoContext> = HashSet::default();

        let added = (*utxos.added).clone().into_iter().filter_map(|entry| entry.address.clone().map(|address| (address, entry)));
        let mut added = HashMap::group_from(added);

        let removed = (*utxos.removed).clone().into_iter().filter_map(|entry| entry.address.clone().map(|address| (address, entry)));
        let mut removed = HashMap::group_from(removed);

        // Create separate lists for entries that appear in both added and removed
        let mut common_added = HashMap::new();
        //let mut common_removed = HashMap::new();

        // Find common entries and separate them
        for (address, removed_entries) in removed.clone().into_iter() {
            if let Some(added_entries) = added.get(&address) {
                //let mut common_entries_removed = Vec::new();
                let mut common_entries_added = Vec::new();

                for removed_entry in removed_entries.iter() {
                    if let Some(added_entry) = added_entries.iter().find(|added_entry| added_entry.outpoint == removed_entry.outpoint)
                    {
                        //common_entries_removed.push(removed_entry.clone());
                        common_entries_added.push(added_entry.clone());
                    }
                }

                if !common_entries_added.is_empty() {
                    //common_removed.insert(address.clone(), common_entries_removed.clone());
                    common_added.insert(address.clone(), common_entries_added.clone());

                    // Remove common entries from original lists
                    if let Some(entries) = removed.get_mut(&address) {
                        entries.retain(|entry| !common_entries_added.iter().any(|common| common.outpoint == entry.outpoint));
                    }
                    if let Some(entries) = added.get_mut(&address) {
                        entries.retain(|entry| !common_entries_added.iter().any(|common| common.outpoint == entry.outpoint));
                    }
                }
            }
        }

        // Clean up empty entries
        removed.retain(|_, entries| !entries.is_empty());
        added.retain(|_, entries| !entries.is_empty());

        // Process remaining removed entries
        for (address, entries) in removed.into_iter() {
            if let Some(utxo_context) = self.address_to_utxo_context(&address) {
                updated_contexts.insert(utxo_context.clone());
                let entries = entries.iter().map(|entry| entry.into()).collect::<Vec<_>>();
                if entries.is_not_empty() {
                    utxo_context.handle_utxo_removed(entries, current_daa_score).await?;
                }
            } else {
                log_error!("receiving UTXO Changed 'removed' notification for an unknown address: {}", address);
            }
        }

        // Process remaining added entries
        for (address, entries) in added.into_iter() {
            if let Some(utxo_context) = self.address_to_utxo_context(&address) {
                updated_contexts.insert(utxo_context.clone());
                let entries = entries.iter().map(|entry| entry.into()).collect::<Vec<_>>();
                if entries.is_not_empty() {
                    utxo_context.handle_utxo_added(entries, current_daa_score).await?;
                }
            } else {
                log_error!("receiving UTXO Changed 'added' notification for an unknown address: {}", address);
            }
        }

        for (address, entries_added) in common_added.into_iter() {
            if let Some(utxo_context) = self.address_to_utxo_context(&address) {
                updated_contexts.insert(utxo_context.clone());
                //let entries_removed = common_removed.get(&address).unwrap();

                let added_utxos = entries_added.iter().map(|entry| entry.into()).collect::<Vec<_>>();
                //let removed_utxos = entries_removed.iter().map(|entry| entry.into()).collect::<Vec<_>>();

                utxo_context.update_utxos(added_utxos, current_daa_score).await?;
            } else {
                log_error!("receiving UTXO Changed 'added' notification for an unknown address: {}", address);
            }
        }

        // Update balances for affected contexts
        for context in updated_contexts.iter() {
            context.update_balance().await?;
        }

        Ok(())
    }

    pub fn is_connected(&self) -> bool {
        self.inner.is_connected.load(Ordering::SeqCst)
    }

    pub fn is_synced(&self) -> bool {
        self.sync_proc().is_synced()
    }

    pub fn is_running(&self) -> bool {
        self.inner.task_is_running.load(Ordering::SeqCst)
    }

    pub async fn init_state_from_server(&self) -> Result<bool> {
        let started = self.utxo_observation_generation();
        let rpc = self.try_rpc_api().ok_or(Error::NotConnected)?;
        self.publish_server_info(started, rpc.get_server_info().await?)
    }

    fn publish_server_info(&self, started: u64, info: GetServerInfoResponse) -> Result<bool> {
        self.with_utxo_observation_generation(started, || {
            let GetServerInfoResponse {
                rpc_api_version,
                rpc_api_revision,
                server_version,
                network_id: server_network_id,
                has_utxo_index,
                is_synced,
                virtual_daa_score,
            } = info;
            if rpc_api_version > RPC_API_VERSION {
                let current = format!("{RPC_API_VERSION}.{RPC_API_REVISION}");
                let connected = format!("{rpc_api_version}.{rpc_api_revision}");
                return Err(Error::RpcApiVersion(current, connected));
            }
            let url = self.try_rpc_ctl().ok_or(Error::NotConnected)?.descriptor();
            if !has_utxo_index {
                self.try_notify(Events::UtxoIndexNotEnabled { url })?;
                return Err(Error::MissingUtxoIndex);
            }
            let network_id = self.network_id()?;
            if network_id != server_network_id {
                return Err(Error::InvalidNetworkType(network_id.to_string(), server_network_id.to_string()));
            }

            self.inner.current_daa_score.store(virtual_daa_score, Ordering::SeqCst);
            log_trace!(
                "Connected to kaspad: '{server_version}' on '{server_network_id}';  SYNC: {is_synced}  DAA: {virtual_daa_score}"
            );
            self.try_notify(Events::ServerStatus { server_version, is_synced, network_id, url })?;
            Ok(is_synced)
        })
    }

    pub async fn handle_connect_impl(&self) -> Result<()> {
        self.connect_with_signaler(false, None).await
    }

    async fn start_connection(&self, started: u64, rpc: &Arc<DynRpcApi>) -> Result<()> {
        let is_synced = self.publish_server_info(started, rpc.get_server_info().await?)?;
        let channel = Channel::unbounded();
        let listener = rpc.register_new_listener(ChannelConnection::new("utxo processor", channel.sender, ChannelType::Persistent));
        let subscribed: Result<()> = async {
            rpc.start_notify(listener, Scope::VirtualDaaScoreChanged(VirtualDaaScoreChangedScope {})).await?;
            if self.requires_palw_locks() {
                rpc.start_notify(listener, Scope::VirtualChainChanged(VirtualChainChangedScope::default())).await?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = self.install_listener(started, listener, channel.receiver, subscribed) {
            Self::release_listener(rpc, listener).await;
            return Err(error);
        }
        if self.requires_palw_locks() {
            self.refresh_palw_balances().await;
        }
        let _sync_binding = self.inner.sync_binding.lock().await;
        self.with_utxo_observation_generation(started, || self.try_notify(Events::UtxoProcStart))?;
        self.sync_proc().track(is_synced).await?;
        self.with_utxo_observation_generation(started, || {
            let this = self.clone();
            self.inner.metrics.register_sink(Arc::new(Box::new(move |snapshot: MetricsSnapshot| {
                if let Err(err) = this.deliver_metrics_snapshot(Box::new(snapshot)) {
                    log_warn!("Error ingesting metrics snapshot: {err}");
                }
                None
            })));
            Ok(())
        })
    }

    fn install_listener(&self, started: u64, id: ListenerId, receiver: Receiver<Notification>, subscribed: Result<()>) -> Result<()> {
        subscribed?;
        self.with_utxo_observation_generation(started, || {
            *self.inner.listener.lock().unwrap() = Some(Listener { id, generation: started, receiver });
            self.inner.is_connected.store(true, Ordering::SeqCst);
            let _ = self.inner.subscription_changed.sender.try_send(());
            Ok(())
        })
    }

    /// Allows use to supply a channel Sender that will
    /// receive the result of the wRPC connection attempt.
    pub fn set_connection_signaler(&self, signal: Sender<std::result::Result<(), String>>) {
        *self.inner.connection_signaler.lock().unwrap() = Some(signal);
    }

    pub async fn handle_connect(&self) -> Result<()> {
        self.connect_with_signaler(true, None).await
    }

    async fn connect_with_signaler(&self, report: bool, binding: Option<u64>) -> Result<()> {
        let _guard = self.inner.connect_disconnect_guard.lock().await;
        let (started, rpc, signal) = {
            let mut generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
            if binding.is_some_and(|binding| binding != self.inner.rpc_binding.load(Ordering::SeqCst)) {
                return Err(Error::StaleUtxoObservation);
            }
            let signal = if report { self.inner.connection_signaler.lock().unwrap().take() } else { None };
            if self.is_connected() {
                if let Some(signal) = signal {
                    let _ = signal.try_send(Ok(()));
                }
                return Ok(());
            }
            self.invalidate_dns_anchor_connection(&mut generation);
            (*generation, self.try_rpc_api(), signal)
        };
        let result = match &rpc {
            Some(api) => self.start_connection(started, api).await,
            None => Err(Error::NotConnected),
        };
        let result = self.with_utxo_observation_generation(started, || result);
        // A failed attempt owns only its captured RPC and its own generation.
        if let Err(error) = &result
            && let Ok(listener) = self.end_connection(started)
        {
            // Only a successful end_connection owns the poll. The connection
            // guard excludes a subsequent handshake until the old poll stops.
            if let Err(stop_error) = self.sync_proc().stop().await {
                log_warn!("Failed to stop sync monitor: {stop_error}");
            }
            if listener.is_some() {
                let _ = self.try_notify(Events::UtxoProcStop);
            }
            if report {
                let _ = self.try_notify(Events::UtxoProcError { message: error.to_string() });
            }
            if let Some(api) = rpc {
                if let Some(id) = listener {
                    Self::release_listener(&api, id).await;
                }
                if report
                    && let Ok(client) = api.downcast_arc::<KaspaRpcClient>()
                    && let Err(disconnect_error) = client.disconnect().await
                {
                    log_warn!("Failed to disconnect RPC after negotiation error: {disconnect_error}");
                }
            }
        }
        if let Some(signal) = signal {
            let _ = signal.try_send(result.as_ref().map(|_| ()).map_err(|error| error.to_string()));
        }
        result
    }

    fn end_connection(&self, started: u64) -> Result<Option<ListenerId>> {
        let mut generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
        if *generation != started {
            return Err(Error::StaleUtxoObservation);
        }
        self.inner.is_connected.store(false, Ordering::SeqCst);
        self.invalidate_dns_anchor_connection(&mut generation);
        self.inner.metrics.unregister_sink();
        let listener = self.take_listener();
        let _ = self.inner.subscription_changed.sender.try_send(());
        Ok(listener)
    }

    async fn release_listener(rpc: &Arc<DynRpcApi>, id: ListenerId) {
        if let Err(error) = rpc.unregister_listener(id).await {
            log_warn!("Failed to unregister UTXO listener: {error}");
        }
    }

    pub async fn handle_disconnect(&self) -> Result<()> {
        self.disconnect_binding(None).await
    }

    async fn disconnect_binding(&self, binding: Option<u64>) -> Result<()> {
        let _guard = self.inner.connect_disconnect_guard.lock().await;
        let started = self.utxo_observation_generation();
        if binding.is_some_and(|binding| binding != self.inner.rpc_binding.load(Ordering::SeqCst)) {
            return Err(Error::StaleUtxoObservation);
        }
        let rpc = self.try_rpc_api();
        let listener = self.end_connection(started)?;
        let stopped = self.sync_proc().stop().await;
        self.cleanup().await?;
        let notified = self.try_notify(Events::UtxoProcStop);
        if let Some((api, id)) = rpc.zip(listener) {
            api.unregister_listener(id).await?;
        }
        stopped.and(notified)
    }

    pub async fn cleanup(&self) -> Result<()> {
        self.inner.pending.clear();
        self.inner.stasis.clear();
        self.inner.outgoing.clear();
        self.inner.address_to_utxo_context_map.clear();
        Ok(())
    }

    async fn handle_notification(&self, generation: u64, notification: Notification) -> Result<()> {
        let _lock = self.inner.notification_guard.write().await;
        self.with_utxo_observation_generation(generation, || {
            if !self.is_connected() {
                return Err(Error::NotConnected);
            }
            Ok(())
        })?;

        match notification {
            Notification::VirtualDaaScoreChanged(virtual_daa_score_changed_notification) => {
                self.handle_daa_for_generation(generation, virtual_daa_score_changed_notification.virtual_daa_score).await?;
            }

            Notification::VirtualChainChanged(_) => {
                if self.requires_palw_locks() {
                    self.invalidate_palw_locks();
                    self.schedule_palw_refresh();
                }
            }

            Notification::UtxosChanged(utxos_changed_notification) => {
                if !self.is_synced() {
                    self.sync_proc().track(true).await?;
                }

                self.handle_utxo_changed(utxos_changed_notification).await?;
            }

            _ => {
                log_warn!("unknown notification: {:?}", notification);
            }
        }

        Ok(())
    }

    fn deliver_metrics_snapshot(&self, snapshot: Box<MetricsSnapshot>) -> Result<()> {
        let metrics_kinds = self.inner.metrics_kinds.lock().unwrap().clone();
        for kind in metrics_kinds.into_iter() {
            match kind {
                MetricsUpdateKind::WalletMetrics => {
                    let mempool_size = snapshot.get(&Metric::NetworkMempoolSize) as u64;
                    let metrics = MetricsUpdate::WalletMetrics { mempool_size };
                    self.try_notify(Events::Metrics { network_id: self.network_id()?, metrics })?;
                }
            }
        }

        Ok(())
    }

    pub async fn start_metrics(&self) -> Result<()> {
        let rpc = self.try_rpc_api().ok_or(Error::NotConnected)?;
        self.inner.metrics.start_task().await?;
        self.inner.metrics.bind_rpc(Some(rpc));

        Ok(())
    }

    pub async fn stop_metrics(&self) -> Result<()> {
        self.inner.metrics.stop_task().await?;
        self.inner.metrics.bind_rpc(None);

        Ok(())
    }

    fn control_binding(&self) -> (u64, Option<RpcCtl>) {
        let _generation = self.inner.dns_anchor_connection_generation.lock().unwrap();
        (self.inner.rpc_binding.load(Ordering::SeqCst), self.try_rpc_ctl())
    }

    async fn handle_rpc_state(&self, binding: u64, state: RpcState) -> Result<()> {
        let connected = self.is_connected();
        match state {
            RpcState::Connected if !connected => self.connect_with_signaler(true, Some(binding)).await?,
            RpcState::Disconnected if connected => {}
            _ => return Ok(()),
        }
        let started = self.utxo_observation_generation();
        self.with_utxo_observation_generation(started, || {
            if self.inner.rpc_binding.load(Ordering::SeqCst) != binding {
                return Err(Error::StaleUtxoObservation);
            }
            let network_id = self.network_id()?;
            let url = self.rpc_url();
            self.try_notify(match state {
                RpcState::Connected => Events::Connect { network_id, url },
                RpcState::Disconnected => Events::Disconnect { network_id, url },
            })
        })?;
        if state == RpcState::Disconnected {
            self.disconnect_binding(Some(binding)).await?;
        }
        Ok(())
    }

    pub async fn start(&self) -> Result<()> {
        let mut task = self.inner.task_guard.lock().await;
        if self.is_running() {
            return Err(Error::custom("UtxoProcessor::start() called while task is already running"));
        }
        let (mut binding, ctl) = self.control_binding();
        let ctl = ctl.ok_or(Error::NotConnected)?;
        let mut controls = ctl.multiplexer().channel();
        if ctl.is_connected() {
            self.connect_with_signaler(true, Some(binding)).await.unwrap_or_else(|err| log_error!("{err}"));
        }

        let (stop, stopping) = workflow_core::channel::oneshot();
        let (stopped, done) = workflow_core::channel::oneshot();
        *task = Some((stop, done));
        self.inner.task_is_running.store(true, Ordering::SeqCst);
        let this = self.clone();
        spawn(async move {
            loop {
                // A listener owns its queue. A discarded receiver cannot feed
                // a later connection, even when the RPC reuses a listener id.
                let control_receiver = controls.receiver.clone();
                let listener = this.inner.listener.lock().unwrap().clone();
                let next_notification = async move {
                    match listener {
                        Some(listener) => (listener.generation, listener.receiver.recv().await),
                        None => futures::future::pending().await,
                    }
                };
                select_biased! {
                    _ = stopping.recv().fuse() => break,
                    _ = this.inner.subscription_changed.receiver.recv().fuse() => {
                        let (current, ctl) = this.control_binding();
                        if current != binding {
                            binding = current;
                            // When unbound only stop or a new binding wakes this task.
                            let ctl = ctl.unwrap_or_default();
                            controls = ctl.multiplexer().channel();
                            if ctl.is_connected() {
                                this.handle_rpc_state(binding, RpcState::Connected).await.unwrap_or_else(|err| log_error!("{err}"));
                            }
                        }
                    },
                    state = control_receiver.recv().fuse() => {
                        if let Ok(state) = state {
                            this.handle_rpc_state(binding, state).await.unwrap_or_else(|err| log_error!("{err}"));
                        } else {
                            controls = RpcCtl::new().multiplexer().channel();
                            this.handle_rpc_state(binding, RpcState::Disconnected).await.ok();
                        }
                    },
                    event = next_notification.fuse() => {
                        match event {
                            (generation, Ok(notification)) => {
                                if let Err(err) = this.handle_notification(generation, notification).await
                                    && !matches!(err, Error::StaleUtxoObservation | Error::NotConnected)
                                {
                                    this.try_notify(Events::UtxoProcError { message: err.to_string() }).ok();
                                }
                            }
                            (generation, Err(_)) if generation == this.utxo_observation_generation() => {
                                this.disconnect_binding(Some(binding)).await.unwrap_or_else(|err| log_error!("{err}"));
                            }
                            _ => {}
                        }
                    },
                }
            }
            if this.is_connected() {
                this.disconnect_binding(Some(binding)).await.unwrap_or_else(|err| log_error!("{err}"));
            }
            this.inner.task_is_running.store(false, Ordering::SeqCst);
            let _ = stopped.try_send(());
        });
        Ok(())
    }

    pub async fn stop(&self) -> Result<()> {
        let mut task = self.inner.task_guard.lock().await;
        if let Some((stop, done)) = task.as_ref() {
            let _ = stop.try_send(());
            let result = done.recv().await;
            *task = None;
            if result.is_err() {
                self.inner.task_is_running.store(false, Ordering::SeqCst);
                return Err(Error::custom("UtxoProcessor task exited without acknowledgement"));
            }
        }
        Ok(())
    }

    pub fn enable_metrics_kinds(&self, metrics_kinds: &[MetricsUpdateKind]) {
        *self.inner.metrics_kinds.lock().unwrap() = metrics_kinds.to_vec();
    }

    pub async fn start_fee_rate_poller(&self, poller_interval: Duration) -> Result<()> {
        self.stop_fee_rate_poller().await.ok();

        let this = self.clone();
        this.inner.fee_rate_task_is_running.store(true, Ordering::SeqCst);
        let fee_rate_task_ctl_receiver = self.inner.fee_rate_task_ctl.request.receiver.clone();
        let fee_rate_task_ctl_sender = self.inner.fee_rate_task_ctl.response.sender.clone();

        let mut interval = workflow_core::task::interval(poller_interval);

        spawn(async move {
            loop {
                select_biased! {
                    _ = interval.next().fuse() => {
                        if let Some(rpc) = this.try_rpc_api()
                            && let Ok(fee_rate) = rpc.get_fee_estimate().await
                        {
                            let RpcFeeEstimate { priority_bucket, normal_buckets, low_buckets } = fee_rate;
                            this.notify(Events::FeeRate {
                                priority : priority_bucket.into(),
                                normal : normal_buckets.first().expect("missing normal feerate bucket").into(),
                                low : low_buckets.first().expect("missing normal feerate bucket").into()
                            }).await.ok();
                        }
                    },
                    _ = fee_rate_task_ctl_receiver.recv().fuse() => {
                        break;
                    },
                }
            }

            fee_rate_task_ctl_sender.send(()).await.unwrap();
        });

        Ok(())
    }

    pub async fn stop_fee_rate_poller(&self) -> Result<()> {
        if self.inner.fee_rate_task_is_running.load(Ordering::SeqCst) {
            self.inner.fee_rate_task_ctl.signal(()).await.expect("UtxoProcessor::stop_task() `signal` error");
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod mock {
    use super::*;

    impl UtxoProcessor {
        // Exercise stale observations across a simulated switch even with no live RPC.
        pub fn mock_switch_network(&self, network_id: &NetworkId) {
            let was_connected = self.is_connected();
            self.mock_set_connected(false);
            self.try_set_network_id(network_id).unwrap();
            self.mock_set_connected(was_connected);
        }

        pub fn mock_set_connected(&self, connected: bool) {
            self.inner.is_connected.store(connected, Ordering::SeqCst);
        }

        pub fn mock_set_palw_locks(&self, outpoints: Vec<String>) {
            let sink = TransactionId::from_bytes([1; 64]);
            let daa = self.current_daa_score().unwrap();
            let facts = kaspa_rpc_core::GetPalwProducerFactsResponse {
                available: true,
                chain_point: sink.to_string(),
                daa_score: daa,
                locked_bond_outpoints: outpoints,
                ..Default::default()
            };
            self.inner.palw_locks.lock().unwrap().replace(Arc::new(PalwLocks::parse(facts, sink, daa).unwrap()));
        }
    }
}

/// **RFC-0012: what the wallet keeps of the DNS coinbase shortcut after polling `get_dns_confirmation`.** The anchor the node
/// reports while its DNS overlay is live; `0` — no shortcut — when the node reports none or cannot be reached,
/// so a previously cached anchor can never keep accelerating coinbases after the node stopped vouching for it. The long maturity
/// fallback (`coinbase_settlement_long_maturity_daa`) needs no observation and still applies.
pub(crate) fn dns_shortcut_after_poll(observation: Option<(bool, u64)>) -> u64 {
    match observation {
        Some((true, last_confirmed_anchor_daa)) => last_confirmed_anchor_daa,
        Some((false, _)) | None => 0,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod dns_observation_generation_tests {
    use super::*;
    use kaspa_consensus_core::dns_finality::{DnsCoinbaseSettlement, coinbase_spend_settled};

    #[tokio::test]
    async fn old_listener_queue_and_control_cannot_mutate_reconnected_wallet() {
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, None);
        let old_binding = processor.control_binding().0;
        let old = processor.utxo_observation_generation();
        let channel = Channel::unbounded();
        processor.install_listener(old, 7, channel.receiver.clone(), Ok(())).unwrap();
        let event =
            || Notification::VirtualDaaScoreChanged(kaspa_rpc_core::VirtualDaaScoreChangedNotification { virtual_daa_score: 999 });
        channel.sender.try_send(event()).unwrap();
        processor.bind_rpc(None).await.unwrap();
        assert!(channel.sender.try_send(event()).is_err());
        let stale = channel.receiver.try_recv().unwrap();
        let current = processor.utxo_observation_generation();
        assert!(matches!(processor.handle_notification(current, event()).await, Err(Error::NotConnected)));
        let new_channel = Channel::unbounded();
        processor.install_listener(current, 7, new_channel.receiver, Ok(())).unwrap();
        processor.inner.current_daa_score.store(123, Ordering::SeqCst);
        processor.mock_set_palw_locks(vec![]);
        assert!(matches!(processor.handle_notification(old, stale).await, Err(Error::StaleUtxoObservation)));
        assert!(matches!(processor.handle_rpc_state(old_binding, RpcState::Disconnected).await, Err(Error::StaleUtxoObservation)));
        assert!(matches!(processor.handle_daa_for_generation(old, 999).await, Err(Error::StaleUtxoObservation)));
        assert!(matches!(processor.handle_pending_for_generation(999, old).await, Err(Error::StaleUtxoObservation)));
        assert!(matches!(processor.handle_outgoing(999, old).await, Err(Error::StaleUtxoObservation)));
        assert_eq!(processor.current_daa_score(), Some(123));
        assert!(processor.palw_locks().unwrap().is_some());
        assert!(processor.inner.listener.lock().unwrap().as_ref().unwrap().receiver.is_empty());
        processor.sync_proc().track(true).await.unwrap();
        assert!(matches!(processor.disconnect_binding(Some(old_binding)).await, Err(Error::StaleUtxoObservation)));
        assert!(processor.is_synced());
        processor.handle_disconnect().await.unwrap();
        assert!(!processor.is_connected());
        assert!(!processor.is_synced());
    }

    #[tokio::test]
    async fn processor_can_stop_unbound_and_restart_with_a_new_rpc() {
        let rpc = || Rpc::from(Arc::new(crate::tests::RpcCoreMock::new()));
        let processor = UtxoProcessor::new(Some(rpc()), Some(NetworkId::with_suffix(NetworkType::Testnet, 12)), None, None);
        processor.start().await.unwrap();
        let binding = processor.control_binding().0;
        processor.bind_rpc(None).await.unwrap();
        assert!(matches!(processor.handle_rpc_state(binding, RpcState::Connected).await, Err(Error::StaleUtxoObservation)));
        processor.stop().await.unwrap();
        assert!(!processor.is_running());
        assert!(matches!(processor.start().await, Err(Error::NotConnected)));
        processor.bind_rpc(Some(rpc())).await.unwrap();
        processor.start().await.unwrap();
        processor.stop().await.unwrap();
        assert!(!processor.is_running());
    }

    #[tokio::test]
    async fn stale_handshake_cannot_publish_or_tear_down_the_next_connection() {
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let rpc = || Rpc::from(Arc::new(crate::tests::RpcCoreMock::new()));
        let processor = UtxoProcessor::new(Some(rpc()), Some(network), None, None);
        let old = processor.utxo_observation_generation();
        processor.bind_rpc(Some(rpc())).await.unwrap();
        let current = processor.utxo_observation_generation();
        let info = |virtual_daa_score| GetServerInfoResponse {
            rpc_api_version: RPC_API_VERSION,
            rpc_api_revision: RPC_API_REVISION,
            server_version: "wallet-mock".into(),
            network_id: network,
            has_utxo_index: true,
            is_synced: true,
            virtual_daa_score,
        };
        assert!(processor.publish_server_info(current, info(200)).unwrap());
        assert!(processor.install_listener(current, 1, Channel::unbounded().receiver, Err(Error::ListenerId)).is_err());
        assert!(!processor.is_connected());
        assert!(processor.listener_id().is_err());
        processor.install_listener(current, 2, Channel::unbounded().receiver, Ok(())).unwrap();
        processor.mock_set_palw_locks(vec![]);
        assert!(matches!(processor.publish_server_info(old, info(500)), Err(Error::StaleUtxoObservation)));
        assert!(matches!(processor.install_listener(old, 3, Channel::unbounded().receiver, Ok(())), Err(Error::StaleUtxoObservation)));
        assert!(matches!(processor.end_connection(old), Err(Error::StaleUtxoObservation)));
        assert_eq!(processor.current_daa_score(), Some(200));
        assert_eq!(processor.listener_id().unwrap(), 2);
        assert!(processor.palw_locks().unwrap().is_some());
        assert_eq!(processor.end_connection(current).unwrap(), Some(2));
        assert!(!processor.is_connected());
        assert!(processor.palw_locks().is_err());
    }

    #[tokio::test]
    async fn connection_handlers_serialize_and_reject_a_missing_rpc_without_panicking() {
        let processor = UtxoProcessor::new(None, Some(NetworkId::with_suffix(NetworkType::Testnet, 12)), None, None);
        let guard = processor.inner.connect_disconnect_guard.lock().await;
        assert!(processor.handle_connect().now_or_never().is_none());
        assert!(processor.handle_disconnect().now_or_never().is_none());
        drop(guard);
        assert!(matches!(processor.handle_connect().await, Err(Error::NotConnected)));
        assert!(!processor.is_connected());
        assert!(processor.listener_id().is_err());
    }

    #[test]
    fn connected_processor_cannot_drop_palw_checks_by_changing_network() {
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let other = NetworkId::with_suffix(NetworkType::Testnet, 10);
        let processor = UtxoProcessor::new(None, Some(network), None, None);
        processor.mock_set_connected(true);
        processor.mock_set_palw_locks(vec![]);
        let generation = processor.utxo_observation_generation();
        assert!(matches!(processor.try_set_network_id(&other), Err(Error::NetworkTypeConnected)));
        processor.set_network_id(&other);
        assert_eq!(processor.network_id().unwrap(), network);
        assert_eq!(processor.utxo_observation_generation(), generation);
        assert!(processor.palw_locks().unwrap().is_some());
        processor.mock_set_connected(false);
        processor.try_set_network_id(&other).unwrap();
        assert_eq!(processor.network_id().unwrap(), other);
        assert_ne!(processor.utxo_observation_generation(), generation);
    }

    #[tokio::test]
    async fn palw_refresh_replaces_or_invalidates_same_tip_reservations() {
        use kaspa_consensus_core::tx::TransactionOutpoint;
        use kaspa_rpc_core::{GetPalwProducerFactsResponse, GetServerInfoResponse, GetSinkResponse};

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let node = Arc::new(crate::tests::RpcCoreMock::new());
        let processor = UtxoProcessor::new(Some(node.clone().into()), Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(1_600, Ordering::SeqCst);
        let sink = TransactionId::from_bytes([8; 64]);
        let point = TransactionOutpoint::new(TransactionId::from_bytes([9; 64]), 1);
        let publish = |locked: bool, dedicated: bool| {
            let info = GetServerInfoResponse {
                rpc_api_version: 1, rpc_api_revision: 0, server_version: "wallet-mock".into(),
                network_id: network, has_utxo_index: true, is_synced: true, virtual_daa_score: 1_600,
            };
            let points = vec![format!("{}:{}", point.transaction_id, point.index)];
            let facts = GetPalwProducerFactsResponse {
                available: true, chain_point: sink.to_string(), daa_score: 1_600,
                locked_bond_outpoints: if locked { points.clone() } else { vec![] },
                exclusive_fee_outpoints: if dedicated { points } else { vec![] },
                ..Default::default()
            };
            node.set_palw_view(info, GetSinkResponse { sink }, facts);
        };
        for reserved in [false, true, false] {
            publish(reserved, reserved);
            processor.refresh_palw_locks().await.unwrap();
            assert_eq!(processor.check_palw_inputs([point]).is_err(), reserved);
        }
        publish(false, true);
        assert!(processor.refresh_palw_locks().await.is_err());
        assert!(processor.palw_locks().is_err());
        assert!(processor.check_palw_inputs([point]).is_err());
    }

    #[tokio::test]
    async fn palw_snapshot_controls_available_balance_selection_and_signing_inputs() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::TransactionOutpoint;

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(1_600, Ordering::SeqCst);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let entry = |seed, amount| -> UtxoEntryReference {
            UtxoEntry {
                address: None,
                outpoint: TransactionOutpoint::new(TransactionId::from_bytes([seed; 64]), 0).into(),
                amount,
                script_public_key: ScriptPublicKey::new(0, Default::default()),
                block_daa_score: 1_000,
                is_coinbase: false,
            }
            .into()
        };
        let bonded = entry(13, 2_000_000);
        let reserved = entry(14, 3_000_000);
        let ordinary = entry(15, 4_000_000);
        for entry in [&bonded, &reserved, &ordinary] {
            context.insert(entry.clone(), 1_600, false).await.unwrap();
        }
        assert_eq!(context.update_balance().await.unwrap().mature, 0);
        assert_eq!(context.balance().unwrap().palw_locks_known, Some(false));
        assert!(UtxoIterator::new(&context).next().is_none());
        assert!(context.balance().unwrap().to_balance_strings(&NetworkType::Testnet, None).mature.contains("N/A"));
        let page = |from, to| context.spendable_range(from, to).into_iter().map(|entry| entry.id()).collect::<Vec<_>>();
        assert_eq!(context.mature_utxo_size(), 0);
        assert!(page(0, usize::MAX).is_empty());

        processor.mock_set_palw_locks(vec![
            format!("{}:0", bonded.transaction_id()),
            format!("{}:0", reserved.transaction_id()),
            format!("{}:0", bonded.transaction_id()),
        ]);
        let balance = context.update_balance().await.unwrap();
        assert_eq!((balance.mature, balance.mature_utxo_count), (4_000_000, 1));
        assert_eq!((balance.mature_total, balance.mature_restricted), (Some(9_000_000), Some(5_000_000)));
        assert_eq!(balance.palw_locks_known, Some(true));
        assert_eq!(UtxoIterator::new(&context).map(|entry| entry.id()).collect::<Vec<_>>(), [ordinary.id()]);
        assert!(processor.check_palw_inputs([reserved.outpoint().into()]).is_err());
        assert_eq!(context.mature_utxo_size(), 1);
        assert_eq!(page(0, 1), [ordinary.id()]);
        assert!(page(1, usize::MAX).is_empty());

        processor.mock_set_palw_locks(vec![format!("{}:0", reserved.transaction_id())]);
        assert_eq!(context.mature_utxo_size(), 2);
        assert_eq!(page(0, 1), [bonded.id()]);
        assert_eq!(page(1, usize::MAX), [ordinary.id()]);
        assert!(page(1, 1).is_empty());
        assert!(page(4, 5).is_empty());

        let mut saved = UtxoIterator::new(&context);
        processor.invalidate_palw_locks();
        assert!(saved.next().is_none());
        assert_eq!(context.balance().unwrap().mature, 0);
        assert_eq!(context.mature_utxo_size(), 0);
        assert!(page(0, 3).is_empty());
        processor.mock_set_palw_locks(vec![]);
        assert_eq!(context.update_balance().await.unwrap().mature, 9_000_000);
        assert_eq!(context.mature_utxo_size(), 3);
        assert_eq!(page(0, usize::MAX), [bonded.id(), reserved.id(), ordinary.id()]);
        assert!(processor.check_palw_inputs([bonded.outpoint().into()]).is_ok());
        processor.bind_rpc(None).await.unwrap();
        assert!(processor.check_palw_inputs([ordinary.outpoint().into()]).is_err());
        assert_eq!(context.balance().unwrap().palw_locks_known, Some(false));
    }

    #[tokio::test]
    async fn t12_wallet_balances33_deducts_one_bond_across_four_reports() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::TransactionOutpoint;

        // balances33/d/pair.json reports only aggregate coinbase values. Use synthetic
        // outpoints and split the mature coinbase subtotal across the reported count.
        const DAA: u64 = 30_626;
        const TOTAL: u64 = 236_312_417_719_368;
        const BOND: u64 = 3_119_145_986_560;
        const OTHER: u64 = 16_878_974_280_140;
        const COINS: u64 = 1_580;
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(DAA, Ordering::SeqCst);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let point = |n: u64| {
            let mut bytes = [0; 64];
            bytes[..8].copy_from_slice(&n.to_le_bytes());
            TransactionOutpoint::new(TransactionId::from_bytes(bytes), 0)
        };
        let coins = TOTAL - BOND - OTHER;
        for n in 1..=COINS + 2 {
            let (amount, block_daa_score) = match n {
                1 => (BOND, 2_737),
                2 => (OTHER, 5_300),
                _ => (coins / COINS + if n == 3 { coins % COINS } else { 0 }, 20_000),
            };
            let entry = UtxoEntry {
                address: None,
                outpoint: point(n).into(),
                amount,
                script_public_key: ScriptPublicKey::new(0, Default::default()),
                block_daa_score,
                is_coinbase: n > 2,
            };
            context.insert(entry.into(), DAA, false).await.unwrap();
        }
        // Isolate only the reported collateral. The residual is not a live spendability estimate.
        let bond = point(1);
        processor.mock_set_palw_locks(vec![format!("{}:0", bond.transaction_id); 4]);
        for _ in 0..2 {
            let balance = context.update_balance().await.unwrap();
            assert_eq!((balance.mature_total, balance.mature_restricted), (Some(TOTAL), Some(BOND)));
            assert_eq!((balance.mature, balance.mature_utxo_count), (233_193_271_732_808, 1_581));
        }
        let selected: HashSet<TransactionOutpoint> = UtxoIterator::new(&context).map(|entry| entry.outpoint().into()).collect();
        assert_eq!(selected.len(), 1_581);
        assert!(!selected.contains(&bond));
        assert!(processor.check_palw_inputs([bond]).is_err());
        assert_eq!(context.mature_utxo_size(), 1_581);
        assert_eq!(context.spendable_range(1_580, 1_582).len(), 1);
    }

    #[tokio::test]
    #[ignore = "set T12_AGE_WALLET to the output of testnet12_age_pages.py --wallet-out"]
    async fn t12_wallet_age34_replays_paired_account_and_seat7_locks() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::TransactionOutpoint;
        use kaspa_rpc_core::GetPalwProducerFactsResponse;

        #[derive(Deserialize)]
        struct Account {
            sink: String,
            daa: u64,
            script: String,
            locks: Vec<String>,
            bond: String,
            rows: Vec<(String, u64, u64, bool)>,
        }

        let path = std::env::var_os("T12_AGE_WALLET").expect("missing paired account");
        let account: Account = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let daa = account.daa;
        assert_eq!((daa, account.rows.len(), account.locks.len()), (30_626, 1_782, 246));
        assert!(account.sink.starts_with("b9551e52") && account.bond.starts_with("e3469ff8"));
        assert!(account.locks.contains(&account.bond));
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(daa, Ordering::SeqCst);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let script: ScriptPublicKey = format!("0000{}", account.script).parse().unwrap();
        let mut all = HashSet::new();
        let mut expected = HashSet::new();
        for (key, amount, born, coinbase) in account.rows {
            let (id, index) = key.split_once(':').unwrap();
            let point = TransactionOutpoint::new(id.parse().unwrap(), index.parse().unwrap());
            assert!(all.insert(point));
            if daa - born >= (if coinbase { 1_000 } else { 100 }) && key != account.bond {
                expected.insert(point);
            }
            let entry = UtxoEntry {
                address: None,
                outpoint: point.into(),
                amount,
                script_public_key: script.clone(),
                block_daa_score: born,
                is_coinbase: coinbase,
            };
            context.insert(entry.into(), daa, false).await.unwrap();
        }
        assert_eq!(expected.len(), 1_581);
        let unknown = context.update_balance().await.unwrap();
        assert_eq!((unknown.mature, unknown.palw_locks_known), (0, Some(false)));
        assert_eq!(unknown.mature_total, Some(236_312_417_719_368));
        assert_eq!((unknown.pending, unknown.pending_utxo_count, unknown.stasis_utxo_count), (86_503_014, 106, 94));

        // The captures agree on the outputs. Replay at the earlier paired observation
        // with its own seat7 reservation set, not the later page DAA.
        let sink = account.sink.parse().unwrap();
        let facts = GetPalwProducerFactsResponse {
            available: true,
            chain_point: account.sink,
            daa_score: daa,
            locked_bond_outpoints: account.locks,
            ..Default::default()
        };
        processor.inner.palw_locks.lock().unwrap().replace(Arc::new(PalwLocks::parse(facts, sink, daa).unwrap()));
        let balance = context.update_balance().await.unwrap();
        assert_eq!(balance.palw_locks_known, Some(true));
        assert_eq!((balance.mature_total, balance.mature_restricted), (Some(236_312_417_719_368), Some(3_119_145_986_560)));
        assert_eq!((balance.mature, balance.mature_utxo_count), (233_193_271_732_808, 1_581));
        let selected: HashSet<TransactionOutpoint> = UtxoIterator::new(&context).map(|entry| entry.outpoint().into()).collect();
        assert!(selected == expected);
        let mut paged = HashSet::new();
        for start in (0..context.mature_utxo_size()).step_by(1000) {
            for entry in context.spendable_range(start, start + 1000) {
                let point: TransactionOutpoint = entry.outpoint().into();
                assert!(paged.insert(point));
            }
        }
        assert!(paged == expected);
        assert!(context.spendable_range(expected.len(), usize::MAX).is_empty());
    }

    #[tokio::test]
    #[ignore = "requires the offline audit fixture identified by T12_WALLET_OVERLAP"]
    async fn t12_wallet_audit_overlap_matches_cli_spendability() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::TransactionOutpoint;
        use kaspa_rpc_core::GetPalwProducerFactsResponse;

        #[derive(Deserialize)]
        struct Audit {
            rows: Vec<CliRow>,
            sdk: SdkAudit,
        }

        #[derive(Deserialize)]
        struct CliRow {
            first: (String, String, u64, Vec<String>),
            last: (String, String, u64, Vec<String>),
            machine: (u8, f64, CliWallet, String),
        }

        #[derive(Deserialize)]
        struct CliWallet {
            ok: bool,
            total: usize,
            mature: CountAndAmount,
            bonded: CountAndAmount,
            reserved: CountAndAmount,
            immature: CountAndAmount,
            recent: Vec<CliUtxo>,
        }

        #[derive(Deserialize)]
        struct CountAndAmount {
            count: usize,
            sompi: u64,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct CliUtxo {
            outpoint: String,
            sompi: u64,
            block_daa_score: u64,
            coinbase: bool,
            mature: bool,
            bonded: bool,
            reserved: bool,
        }

        #[derive(Deserialize)]
        struct SdkAudit {
            snapshots: Vec<SdkSnapshot>,
        }

        #[derive(Deserialize)]
        struct SdkSnapshot {
            first: (String, String, String, Vec<String>),
            last: (String, String, String, Vec<String>),
            direct: Vec<(String, String, String, bool)>,
            mature: Vec<(String, String, String, bool)>,
        }

        let path = std::env::var_os("T12_WALLET_OVERLAP").expect("set T12_WALLET_OVERLAP to the audit JSON");
        let bytes = std::fs::read(path).expect("could not read the audit fixture");
        let audit: Audit = serde_json::from_slice(&bytes).expect("invalid audit fixture structure");
        assert_eq!(audit.rows.len(), 7);
        assert_eq!(audit.sdk.snapshots.len(), 2);
        let snapshot = &audit.sdk.snapshots[0];
        let sink: TransactionId = snapshot.first.1.parse().expect("invalid snapshot sink");
        let daa: u64 = snapshot.first.2.parse().expect("invalid snapshot DAA");

        let sdk_rows = |rows: &[(String, String, String, bool)]| -> HashSet<_> {
            rows.iter()
                .map(|(outpoint, amount, daa, coinbase)| {
                    (
                        outpoint.clone(),
                        amount.parse::<u64>().expect("invalid SDK amount"),
                        daa.parse::<u64>().expect("invalid SDK UTXO DAA"),
                        *coinbase,
                    )
                })
                .collect()
        };
        let expected_sdk = sdk_rows(&snapshot.direct);
        assert_eq!(expected_sdk.len(), 86);
        for snapshot in &audit.sdk.snapshots {
            for stamp in [&snapshot.first, &snapshot.last] {
                assert!(stamp.1 == sink.to_string() && stamp.2.parse::<u64>().ok() == Some(daa));
            }
            assert_eq!((snapshot.direct.len(), snapshot.mature.len()), (86, 86));
            assert!(sdk_rows(&snapshot.direct) == expected_sdk && sdk_rows(&snapshot.mature) == expected_sdk);
        }

        let mut cli_rows = HashSet::new();
        let mut locked = Vec::new();
        let mut bonded_total = 0;
        for row in &audit.rows {
            for stamp in [&row.first, &row.last] {
                assert!(stamp.1 == sink.to_string() && stamp.2 == daa && stamp.3 == snapshot.first.3);
            }
            let wallet = &row.machine.2;
            assert_eq!(row.machine.0, 0);
            assert!(wallet.ok);
            assert_eq!(wallet.total, wallet.recent.len());
            assert_eq!((wallet.immature.count, wallet.immature.sompi), (0, 0));
            for utxo in &wallet.recent {
                assert!(utxo.mature);
                assert!(cli_rows.insert((utxo.outpoint.clone(), utxo.sompi, utxo.block_daa_score, utxo.coinbase)));
                if utxo.bonded || utxo.reserved {
                    locked.push(utxo.outpoint.clone());
                }
                if utxo.bonded {
                    bonded_total += utxo.sompi;
                }
            }
        }
        assert!(cli_rows == expected_sdk, "SDK and CLI observed different UTXOs");
        assert_eq!(audit.rows.iter().map(|row| row.machine.2.bonded.count).sum::<usize>(), 13);
        assert_eq!(bonded_total, 773_088_859_981_440);

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(daa, Ordering::SeqCst);
        let facts = GetPalwProducerFactsResponse {
            available: true,
            chain_point: sink.to_string(),
            daa_score: daa,
            locked_bond_outpoints: locked,
            ..Default::default()
        };
        processor.inner.palw_locks.lock().unwrap().replace(Arc::new(PalwLocks::parse(facts, sink, daa).unwrap()));
        for row in &audit.rows {
            let wallet = &row.machine.2;
            let context = UtxoContext::new(&processor, UtxoContextBinding::default());
            let mut expected = HashSet::new();
            for utxo in &wallet.recent {
                let (txid, index) = utxo.outpoint.split_once(':').expect("invalid audit outpoint");
                let point = TransactionOutpoint::new(
                    txid.parse().expect("invalid audit transaction ID"),
                    index.parse().expect("invalid audit outpoint index"),
                );
                if !utxo.bonded && !utxo.reserved {
                    expected.insert(point);
                }
                let entry = UtxoEntry {
                    address: None,
                    outpoint: point.into(),
                    amount: utxo.sompi,
                    script_public_key: ScriptPublicKey::new(0, Default::default()),
                    block_daa_score: utxo.block_daa_score,
                    is_coinbase: utxo.coinbase,
                };
                assert!(context.insert(entry.into(), daa, false).await.is_ok());
            }
            let selected: HashSet<TransactionOutpoint> = UtxoIterator::new(&context).map(|entry| entry.outpoint().into()).collect();
            assert!(selected == expected, "wallet selected a different set than the CLI");
            assert_eq!(context.mature_utxo_size(), expected.len());
            let visible: HashSet<TransactionOutpoint> =
                context.spendable_range(0, usize::MAX).iter().map(|entry| entry.outpoint().into()).collect();
            assert!(visible == expected, "mature range differs from the CLI");
            let balance = context.update_balance().await.expect("could not calculate audit wallet balance");
            let restricted = wallet.bonded.sompi + wallet.reserved.sompi;
            assert_eq!((balance.mature, balance.mature_utxo_count), (wallet.mature.sompi, wallet.mature.count));
            assert_eq!(balance.mature_total, Some(wallet.mature.sompi + restricted));
            assert_eq!(balance.mature_restricted, Some(restricted));
            assert_eq!(balance.palw_locks_known, Some(true));
        }
    }

    #[tokio::test]
    async fn pending_coinbase_returns_to_stasis_when_daa_rolls_back() {
        use crate::utxo::UtxoContextBinding;
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint};

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(1_500, Ordering::SeqCst);
        assert_eq!(processor.network_params().unwrap().coinbase_transaction_stasis_period_daa(), 500);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let entry: crate::utxo::UtxoEntryReference = UtxoEntry {
            address: None,
            outpoint: TransactionOutpoint::new(TransactionId::from_bytes([37; 64]), 0).into(),
            amount: 2_000_000,
            script_public_key: ScriptPublicKey::new(0, Default::default()),
            block_daa_score: 1_000,
            is_coinbase: true,
        }
        .into();
        context.insert(entry.clone(), 1_500, false).await.unwrap();
        assert_eq!(context.update_balance().await.unwrap().pending, entry.amount());
        let events = processor.multiplexer().channel();

        processor.handle_daa_score_change(1_499).await.unwrap();
        assert!(context.context().map.contains_key(&entry.id()));
        assert!(!context.context().pending.contains_key(&entry.id()));
        assert!(context.context().stasis.contains_key(&entry.id()));
        assert!(!processor.pending().contains_key(&entry.id()));
        assert!(processor.stasis().contains_key(&entry.id()));
        let balance = context.balance().unwrap();
        assert_eq!((balance.pending, balance.stasis_utxo_count), (0, 1));
        assert!(matches!(*events.receiver.try_recv().unwrap(), Events::DaaScoreChange { current_daa_score: 1_499 }));
        assert!(matches!(*events.receiver.try_recv().unwrap(), Events::Stasis { .. }));
        assert!(matches!(*events.receiver.try_recv().unwrap(), Events::Balance { .. }));

        processor.handle_daa_score_change(1_500).await.unwrap();
        assert!(processor.pending().contains_key(&entry.id()));
        assert!(!processor.stasis().contains_key(&entry.id()));
        let balance = context.balance().unwrap();
        assert_eq!((balance.pending, balance.stasis_utxo_count), (entry.amount(), 0));
        assert!(matches!(*events.receiver.try_recv().unwrap(), Events::DaaScoreChange { current_daa_score: 1_500 }));
        assert!(matches!(*events.receiver.try_recv().unwrap(), Events::Pending { .. }));
        assert!(matches!(*events.receiver.try_recv().unwrap(), Events::Balance { .. }));
    }

    #[tokio::test]
    async fn t12_wallet_025_ordinary_outputs_roll_back_to_the_initial_pending_set_and_promote_once() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_addresses::{Address, Prefix, Version};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint};

        const BORN: u64 = 30_623;
        const PENDING: u64 = BORN + 99;
        const MATURE: u64 = BORN + 100;
        const TOTAL: u64 = 294_787_201_934;
        // Public outpoints and amounts from age34/sdk-check.json. The DAA
        // sequence, address and lock assignments are local replay inputs.
        let rows = [
            (
                "0068109311b5c08a4b5d3601ba022b7c3e04bbffb533f11e058496fd142370c2b48a1d9655b8c08f0c327589ad54e06b3000d088c263571b70bbc92465013b08",
                4_219_560_042,
            ),
            (
                "9dd7c0a995f196ba2f852ea11ecd78498a54491e32501efdfa5fe75d4b9d5d388862a5fac85311667c655371446540a90dc9ea4f68ae952c5f0d8c8b798b24ed",
                287_160_684_518,
            ),
            (
                "1fc739d78075d893059eef7659dc6f535520711858826b54fdc8b1218fe73dea2571d0be0a29a792ed58eb771613c8efbea29b8afdf56998e58face55b4b9515",
                3_406_957_374,
            ),
        ];
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let address = Address::new(Prefix::Testnet, Version::PubKey, &[25; 32]);
        context.register_addresses(std::slice::from_ref(&address)).await.unwrap();
        processor.mock_set_connected(true);
        assert_eq!(processor.network_params().unwrap().user_transaction_maturity_period_daa(), 100);
        let entries = rows.map(|(id, amount)| -> UtxoEntryReference {
            UtxoEntry {
                address: Some(address.clone()),
                outpoint: TransactionOutpoint::new(id.parse().unwrap(), 0).into(),
                amount,
                script_public_key: ScriptPublicKey::new(0, Default::default()),
                block_daa_score: BORN,
                is_coinbase: false,
            }
            .into()
        });
        let [bond, reserved, free] = &entries;
        let locks = || vec![format!("{}:0", rows[0].0), format!("{}:0", rows[1].0), format!("{}:0", rows[0].0)];
        let pending_rows = || {
            // Inspect both indexes before any getter can repair stale classification.
            let state = context.context();
            assert_eq!((state.map.len(), state.pending.len(), state.mature.len(), state.stasis.len()), (3, 3, 0, 0));
            assert_eq!(processor.pending().len(), 3);
            assert!(processor.stasis().is_empty());
            entries.each_ref().map(|entry| {
                assert!(processor.pending().contains_key(&entry.id()));
                let pending = &state.pending[&entry.id()];
                (pending.id(), pending.amount(), pending.block_daa_score())
            })
        };
        processor.handle_daa_score_change(PENDING).await.unwrap();
        processor.mock_set_palw_locks(locks());
        for entry in &entries {
            context.insert(entry.clone(), PENDING, false).await.unwrap();
        }
        let initial = pending_rows();
        let baseline = context.update_balance().await.unwrap();
        assert_eq!((baseline.pending, baseline.pending_utxo_count, baseline.mature_total), (TOTAL, 3, Some(0)));
        for _ in 0..2 {
            let events = processor.multiplexer().channel();
            for _ in 0..2 {
                processor.handle_daa_score_change(MATURE).await.unwrap();
                assert!(processor.pending().is_empty());
                assert_eq!(context.context().mature.len(), 3);
                assert!(UtxoIterator::new(&context).next().is_none(), "lock view must be refreshed");
                processor.mock_set_palw_locks(locks());
                let balance = context.balance().unwrap();
                assert_eq!((balance.pending, balance.pending_utxo_count, balance.mature_total), (0, 0, Some(TOTAL)));
                assert_eq!((balance.mature, balance.mature_utxo_count), (free.amount(), 1));
                assert_eq!(balance.mature_restricted, Some(bond.amount() + reserved.amount()));
                assert_eq!(UtxoIterator::new(&context).map(|entry| entry.id()).collect::<Vec<_>>(), [free.id()]);
            }
            let mut promotions = 0;
            while let Ok(event) = events.receiver.try_recv() {
                if matches!(*event, Events::Maturity { .. }) {
                    promotions += 1;
                }
            }
            assert_eq!(promotions, 3, "duplicate DAA notification must not promote twice");
            let mut previously_mature = UtxoIterator::new(&context);
            processor.handle_daa_score_change(PENDING).await.unwrap();
            assert_eq!(pending_rows(), initial);
            processor.mock_set_palw_locks(vec![]);
            assert!(previously_mature.next().is_none(), "old iterator cannot select a rolled-back output");
            let balance = context.balance().unwrap();
            assert_eq!((balance.pending, balance.pending_utxo_count), (baseline.pending, baseline.pending_utxo_count));
            assert_eq!((balance.mature_total, balance.mature, balance.stasis_utxo_count), (Some(0), 0, 0));
            assert!(UtxoIterator::new(&context).next().is_none());
        }

        // Removing a pending output cancels its promotion. Reorg requires an
        // explicit add, even if the clock subsequently crosses 100 again.
        context.handle_utxo_removed(vec![free.clone()], PENDING).await.unwrap();
        assert!(!processor.pending().contains_key(&free.id()));
        processor.handle_daa_score_change(MATURE).await.unwrap();
        processor.mock_set_palw_locks(locks());
        assert_eq!(context.balance().unwrap().mature_total, Some(TOTAL - free.amount()));
        assert!(UtxoIterator::new(&context).next().is_none());
        processor.handle_daa_score_change(PENDING).await.unwrap();
        assert!(!context.context().map.contains_key(&free.id()));
        for _ in 0..2 {
            context.handle_utxo_added(vec![free.clone()], PENDING).await.unwrap();
        }
        assert_eq!(pending_rows(), initial);
        processor.handle_daa_score_change(MATURE).await.unwrap();
        processor.mock_set_palw_locks(locks());
        assert_eq!(context.balance().unwrap().mature_total, Some(TOTAL));
        assert_eq!(UtxoIterator::new(&context).map(|entry| entry.id()).collect::<Vec<_>>(), [free.id()]);
        processor.mock_set_connected(false);
        context.clear().await.unwrap();
    }

    #[tokio::test]
    async fn rfc0012_actual_money_mutation_serializes_with_network_switch_and_stale_promotion_keeps_rows() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint};
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, Some(Channel::unbounded()));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(1_550, Ordering::SeqCst);
        processor.network_params().unwrap().set_coinbase_transaction_maturity_period_daa(550);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let make_entry = |seed, coinbase, daa| -> crate::utxo::UtxoEntryReference {
            UtxoEntry {
                address: None,
                outpoint: TransactionOutpoint::new(TransactionId::from_bytes([seed; 64]), 0).into(),
                amount: 2_000_000,
                script_public_key: ScriptPublicKey::new(0, Default::default()),
                block_daa_score: daa,
                is_coinbase: coinbase,
            }
            .into()
        };
        let entry = make_entry(27, false, 1_000);
        // Stall the actual insert on the context lock after it takes the authority
        // gate. A simultaneous public network switch must wait for the monetary
        // map/classification commit, rather than replace its params mid-operation.
        let context_guard = context.context();
        let writer_context = context.clone();
        let writer_entry = entry.clone();
        let writer = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(writer_context.insert(writer_entry, 1_550, false))
                .unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match processor.inner.dns_anchor_connection_generation.try_lock() {
                Err(std::sync::TryLockError::WouldBlock) => break,
                Err(error) => panic!("generation mutex: {error}"),
                Ok(guard) => drop(guard),
            }
            assert!(Instant::now() < deadline, "actual insert did not reach its authority gate");
            std::thread::yield_now();
        }
        let switching = processor.clone();
        let (started_send, started_recv) = mpsc::channel();
        let (done_send, done_recv) = mpsc::channel();
        let switcher = std::thread::spawn(move || {
            started_send.send(()).unwrap();
            switching.mock_switch_network(&NetworkId::new(NetworkType::Devnet));
            done_send.send(()).unwrap();
        });
        started_recv.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(done_recv.recv_timeout(Duration::from_millis(30)), Err(mpsc::RecvTimeoutError::Timeout)));
        drop(context_guard);
        writer.join().unwrap();
        done_recv.recv_timeout(Duration::from_secs(2)).unwrap();
        switcher.join().unwrap();
        assert_eq!(context.context().map.len(), 1);
        assert!(UtxoIterator::new(&context).next().is_none());
        assert!(matches!(context.remove(vec![entry.clone()]).await, Err(Error::UtxoContextNetworkMismatch)));
        processor.mock_switch_network(&network);
        processor.mock_set_palw_locks(vec![]);
        assert!(UtxoIterator::new(&context).next().is_some());

        let pending = make_entry(28, false, 1_500);
        let stasis = make_entry(29, true, 1_000);
        context.insert(pending.clone(), 1_550, false).await.unwrap();
        context.insert(stasis.clone(), 1_010, false).await.unwrap();
        let old_generation = processor.utxo_observation_generation();
        processor.mock_switch_network(&network);
        assert!(matches!(
            context.promote_for_generation(vec![pending.clone()], old_generation).await,
            Err(Error::StaleUtxoObservation)
        ));
        assert!(matches!(context.revive_for_generation(vec![stasis.clone()], old_generation).await, Err(Error::StaleUtxoObservation)));
        assert!(processor.pending().contains_key(&pending.id()));
        assert!(processor.stasis().contains_key(&stasis.id()));
        assert!(context.context().pending.contains_key(&pending.id()));
        assert!(context.context().stasis.contains_key(&stasis.id()));
        processor.inner.current_daa_score.store(1_600, Ordering::SeqCst);
        processor.handle_pending(1_600).await.unwrap();
        assert!(!processor.pending().contains_key(&pending.id()));
        assert!(!processor.stasis().contains_key(&stasis.id()));
        assert_eq!(context.context().mature.len(), 3, "long-DAA jump may promote directly from stasis");
        assert!(context.context().pending.is_empty() && context.context().stasis.is_empty());
        processor.mock_set_palw_locks(vec![]);
        assert_eq!(context.balance().unwrap().mature, 6_000_000);
        let clearing = make_entry(30, true, 1_600);
        context.insert(clearing.clone(), 1_610, false).await.unwrap();
        assert!(processor.stasis().contains_key(&clearing.id()));
        context.clear().await.unwrap();
        assert!(processor.pending().is_empty() && processor.stasis().is_empty());
        assert!(context.context().map.is_empty());
        processor.mock_switch_network(&NetworkId::new(NetworkType::Devnet));
        context.insert(make_entry(31, false, 1_000), 1_550, false).await.unwrap();
        assert_eq!(context.context().map.len(), 1, "explicit cleared context may bind its new ledger without old global rows");
    }

    #[tokio::test]
    async fn rfc0012_scan_reply_and_saved_selection_cannot_cross_rpc_or_network_generation() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint};

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        // Discovery uses the actual wallet bus, so the successful import below
        // does not require an invented RPC timestamp response.
        let bus = Channel::unbounded();
        let processor = UtxoProcessor::new(None, Some(network), None, Some(bus));
        processor.mock_set_connected(true);
        processor.inner.current_daa_score.store(1_550, Ordering::SeqCst);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        let entry: crate::utxo::UtxoEntryReference = UtxoEntry {
            address: None,
            outpoint: TransactionOutpoint::new(TransactionId::from_bytes([23; 64]), 0).into(),
            amount: 2_000_000,
            script_public_key: ScriptPublicKey::new(0, Default::default()),
            block_daa_score: 1_000,
            is_coinbase: false,
        }
        .into();
        let old_rpc = processor.utxo_observation_generation();
        processor.bind_rpc(None).await.unwrap();
        assert!(matches!(
            context.extend_from_scan_for_generation(vec![entry.clone()], 1_550, old_rpc).await,
            Err(Error::StaleUtxoObservation),
        ));
        assert!(context.context().map.is_empty());
        assert_eq!((context.mature_utxo_size(), context.pending_utxo_size()), (0, 0));
        assert!(processor.pending().is_empty() && processor.stasis().is_empty());

        processor.mock_set_connected(true);
        let current = processor.utxo_observation_generation();
        context.extend_from_scan_for_generation(vec![entry.clone()], 1_550, current).await.unwrap();
        context.update_balance().await.unwrap();
        processor.mock_set_palw_locks(vec![]);
        assert_eq!(context.balance().unwrap().mature, 2_000_000);
        let mut saved_iterator = UtxoIterator::new(&context);
        let change =
            kaspa_wallet_keys::kaspa_pq::derive_keypair("testnet-12", 0, 0, 0, &[21; 64]).address(kaspa_addresses::Prefix::Testnet);
        let settings = crate::tx::GeneratorSettings::try_new_with_context(
            context.clone(),
            Some(vec![entry.clone()]),
            change,
            1,
            1,
            crate::tx::PaymentDestination::Change,
            None,
            crate::tx::Fees::None,
            None,
            None,
        )
        .unwrap();
        let generator = crate::tx::Generator::try_new(settings, None, None).unwrap();
        generator.stash([entry.clone()]);

        let pending: crate::utxo::UtxoEntryReference = UtxoEntry {
            address: None,
            outpoint: TransactionOutpoint::new(TransactionId::from_bytes([24; 64]), 0).into(),
            amount: 3_000_000,
            script_public_key: ScriptPublicKey::new(0, Default::default()),
            block_daa_score: 1_500,
            is_coinbase: false,
        }
        .into();
        context.insert(pending.clone(), 1_550, false).await.unwrap();

        processor.mock_switch_network(&NetworkId::new(NetworkType::Devnet));
        assert!(
            matches!(context.extend_from_scan_for_generation(vec![], 1_550, current).await, Err(Error::StaleUtxoObservation),),
            "an empty old response must also refuse"
        );
        assert!(saved_iterator.next().is_none(), "non-coinbase saved selection also pins its network");
        assert!(generator.generate_transaction().unwrap().is_none(), "saved priority and stash cannot fund another network");
        assert!(UtxoIterator::new(&context).next().is_none(), "a newly constructed iterator also checks context provenance");
        let change =
            kaspa_wallet_keys::kaspa_pq::derive_keypair("testnet-12", 0, 0, 0, &[21; 64]).address(kaspa_addresses::Prefix::Testnet);
        assert!(
            matches!(
                crate::tx::GeneratorSettings::try_new_with_context(
                    context.clone(),
                    Some(vec![entry.clone()]),
                    change,
                    1,
                    1,
                    crate::tx::PaymentDestination::Change,
                    None,
                    crate::tx::Fees::None,
                    None,
                    None,
                ),
                Err(Error::UtxoContextNetworkMismatch)
            ),
            "fresh generation cannot reinterpret the old ledger"
        );
        assert_eq!(context.context().map.len(), 2, "refusal preserves existing lawful entries");
        assert!(context.balance().is_none(), "another network cannot publish this ledger's balance");
        assert!(matches!(
            context.extend_from_scan_for_generation(vec![], 1_550, processor.utxo_observation_generation(),).await,
            Err(Error::UtxoContextNetworkMismatch)
        ));
        assert!(matches!(context.remove(vec![entry.clone()]).await, Err(Error::UtxoContextNetworkMismatch)));
        processor.handle_pending(1_000_000).await.unwrap();
        assert!(processor.pending().contains_key(&pending.id()), "other-network time cannot consume the original pending right");
        assert_eq!(context.context().pending.len(), 1);
        processor.mock_switch_network(&network);
        assert!(saved_iterator.next().is_none(), "returning to the same network does not revive an earlier generation");
        context.extend_from_scan_for_generation(vec![], 1_550, processor.utxo_observation_generation()).await.unwrap();
        processor.mock_set_palw_locks(vec![]);
        assert!(UtxoIterator::new(&context).next().is_some(), "original-network fresh selection preserves lawful money");
        assert_eq!(context.balance().unwrap().mature, 2_000_000);
        processor.bind_rpc(None).await.unwrap();
        processor.mock_set_connected(true);
        context.extend_from_scan_for_generation(vec![], 1_550, processor.utxo_observation_generation()).await.unwrap();
        processor.mock_set_palw_locks(vec![]);
        assert!(UtxoIterator::new(&context).next().is_some(), "same-network RPC rebind has a lawful fresh path");
    }

    #[tokio::test]
    async fn rfc0012_a_delayed_success_from_a_previous_rpc_cannot_restore_dns_spendability() {
        // Local settings keep this ordered interleaving independent of global
        // wallet network settings. These are connection mechanics, not real wRPC.
        let params = NetworkParams {
            coinbase_transaction_maturity_period_daa: AtomicU64::new(1_000),
            coinbase_transaction_stasis_period_daa: 500,
            user_transaction_maturity_period_daa: AtomicU64::new(100),
            additional_compound_transaction_mass: 100,
            coinbase_settlement_long_maturity_daa: 600,
            dns_confirmed_anchor_daa: AtomicU64::new(0),
        };
        let processor = UtxoProcessor::new(None, None, None, None);
        processor.mock_set_connected(true);
        let old = *processor.inner.dns_anchor_connection_generation.lock().unwrap();
        processor.publish_dns_anchor_observation(&params, old, Some((true, 1_050)));
        assert_eq!(params.dns_confirmed_anchor_daa(), 1_050);
        // The old poll was started above, but its reply arrives after a rebind
        // and the new connection's unavailable/retired observation.
        processor.bind_rpc(None).await.unwrap();
        assert!(!processor.is_connected());
        processor.mock_set_connected(true);
        let current = *processor.inner.dns_anchor_connection_generation.lock().unwrap();
        processor.publish_dns_anchor_observation(&params, current, Some((false, 1_050)));
        processor.publish_dns_anchor_observation(&params, old, Some((true, 2_000)));
        assert_eq!(params.dns_confirmed_anchor_daa(), 0, "the old successful reply cannot revive its shortcut");
        let settled = |pov| {
            coinbase_spend_settled(
                1_000,
                pov,
                0,
                Some(&DnsCoinbaseSettlement {
                    long_maturity_daa: 600,
                    confirmed_anchor_daa: (params.dns_confirmed_anchor_daa() > 0).then_some(params.dns_confirmed_anchor_daa()),
                }),
            )
        };
        assert!(!settled(1_100), "the young coinbase remains held");
        assert!(settled(1_600), "ordinary long maturity remains lawful");
        processor.publish_dns_anchor_observation(&params, current, Some((true, 1_060)));
        assert_eq!(params.dns_confirmed_anchor_daa(), 1_060, "a current fresh observation still works");
        processor.mock_switch_network(&NetworkId::new(NetworkType::Devnet));
        processor.publish_dns_anchor_observation(&params, current, Some((true, 3_000)));
        assert_eq!(params.dns_confirmed_anchor_daa(), 1_060, "a previous network cannot overwrite the current observation");
    }

    #[tokio::test]
    async fn rfc0012_wallet_dns_authority_is_processor_owned_and_rechecks_already_mature_coinbases() {
        use crate::utxo::{UtxoContextBinding, UtxoIterator};
        use kaspa_consensus_client::UtxoEntry;
        use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint};

        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let processor = UtxoProcessor::new(None, Some(network), None, None);
        let other = UtxoProcessor::new(None, Some(network), None, None);
        processor.mock_set_connected(true);
        other.mock_set_connected(true);
        processor.inner.current_daa_score.store(1_550, Ordering::SeqCst);
        other.inner.current_daa_score.store(1_550, Ordering::SeqCst);
        let params = processor.network_params().unwrap();
        let other_params = other.network_params().unwrap();
        assert!(!Arc::ptr_eq(&params, &other_params));
        // Exercise the supported runtime wallet display policy without changing
        // shared static settings or the consensus 600-DAA fallback. The ordinary
        // 500-DAA stasis has elapsed, but this output is younger than 600 DAA.
        params.set_coinbase_transaction_maturity_period_daa(550);
        other_params.set_coinbase_transaction_maturity_period_daa(550);
        let generation = *processor.inner.dns_anchor_connection_generation.lock().unwrap();
        processor.publish_dns_anchor_observation(&params, generation, Some((true, 1_050)));
        assert_eq!(NetworkParams::from(network).dns_confirmed_anchor_daa(), 0, "node observations never enter shared configuration");
        assert_eq!(other_params.dns_confirmed_anchor_daa(), 0);

        let entry = UtxoEntry {
            address: None,
            outpoint: TransactionOutpoint::new(TransactionId::from_bytes([19; 64]), 0).into(),
            amount: 2_000_000,
            script_public_key: ScriptPublicKey::new(0, Default::default()),
            block_daa_score: 1_000,
            is_coinbase: true,
        };
        let entry: crate::utxo::UtxoEntryReference = entry.into();
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        context.insert(entry.clone(), 1_550, false).await.unwrap();
        assert_eq!(context.mature_utxo_size(), 0);
        assert!(context.get_utxos(None, None).await.unwrap().is_empty());
        processor.mock_set_palw_locks(vec![]);
        assert_eq!(context.mature_utxo_size(), 1);
        assert_eq!(context.get_utxos(None, None).await.unwrap().len(), 1);
        context.update_balance().await.unwrap();
        assert_eq!(context.balance().unwrap().mature, 2_000_000);
        let mut old_iterator = UtxoIterator::new(&context);
        let change =
            kaspa_wallet_keys::kaspa_pq::derive_keypair("testnet-12", 0, 0, 0, &[17; 64]).address(kaspa_addresses::Prefix::Testnet);
        let settings = crate::tx::GeneratorSettings::try_new_with_context(
            context.clone(),
            Some(vec![entry.clone()]),
            change,
            1,
            1,
            crate::tx::PaymentDestination::Change,
            None,
            crate::tx::Fees::None,
            None,
            None,
        )
        .unwrap();
        let generator = crate::tx::Generator::try_new(settings, None, None).unwrap();
        generator.stash([entry.clone()]);
        // One processor's fresh confirmation cannot undo another's revocation.
        processor.publish_dns_anchor_observation(&params, generation, Some((false, 1_050)));
        let other_generation = *other.inner.dns_anchor_connection_generation.lock().unwrap();
        other.publish_dns_anchor_observation(&other_params, other_generation, Some((true, 1_550)));
        assert_eq!(processor.network_params().unwrap().dns_confirmed_anchor_daa(), 0);
        assert!(old_iterator.next().is_none(), "a previously constructed iterator must not reuse the old shortcut");
        assert!(generator.generate_transaction().unwrap().is_none(), "priority, stash and saved source inputs all recheck authority");
        assert!(context.get_utxos(None, None).await.unwrap().is_empty());
        assert_eq!(context.mature_utxo_size(), 0);
        assert_eq!(context.pending_utxo_size(), 1, "the output is retained for lawful later maturity");
        assert!(processor.pending().contains_key(&entry.id()));
        let balance = context.balance().unwrap();
        assert_eq!((balance.mature, balance.pending), (0, 2_000_000));

        processor.inner.current_daa_score.store(1_600, Ordering::SeqCst);
        processor.handle_pending(1_600).await.unwrap();
        assert_eq!(
            context.get_utxos(None, None).await.unwrap().len(),
            1,
            "ordinary long maturity restores lawful selection without DNS"
        );
        processor.mock_set_palw_locks(vec![]);
        assert_eq!(context.balance().unwrap().mature, 2_000_000);
        assert_eq!(context.pending_utxo_size(), 0);
        assert_eq!(other_params.dns_confirmed_anchor_daa(), 1_550);
        processor.bind_rpc(None).await.unwrap();
        assert_eq!(other_params.dns_confirmed_anchor_daa(), 1_550, "disconnect revokes only its own processor");
    }
}
