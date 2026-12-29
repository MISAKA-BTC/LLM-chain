//! Wallet payment recovery (RFC-0019). A successful RPC reply is not
//! acceptance. Neither a vanished input nor a returned input proves the
//! identity of its spender. Never resubmit an ambiguous payment here.
mod acceptance;
mod dispatch;
pub(crate) use dispatch::Dispatch;
mod funding;
mod live;
mod locations;
pub(crate) use live::Live;
mod recovery;
#[cfg(unix)]
mod reservations;
mod resume;
mod signing;
pub(crate) use signing::SigningIntent;
mod store;
pub(super) use store::{market_checkpoint, pq_checkpoint};

use crate::{error::Error, result::Result, rpc::DynRpcApi, utxo::UtxoProcessor};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    network::NetworkId,
    tx::{SignableTransaction, Transaction, TransactionId, TransactionOutpoint},
};
use kaspa_rpc_core::{GetVirtualChainFromBlockResponse, mempool_observation::PoolObservation, payment_locks::read_payment_locks};
use kaspa_wrpc_client::KaspaRpcClient;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, Weak, atomic::{AtomicBool, Ordering}},
};

fn payment_history_failure(err: kaspa_rpc_core::RpcError, fallback: &'static str) -> Error {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1::*;
    Error::PaymentHistoryUnavailable(match err.history_read_v1() {
        Some(Continue) => "selectedHistoryPending",
        Some(Memory) => "selectedHistoryMemory",
        Some(Storage) => "selectedHistoryStorage",
        Some(Source) => "selectedHistorySource",
        Some(GenerationChanged) => "selectedHistoryChanged",
        Some(Interrupted) => "selectedHistoryInterrupted",
        Some(InvalidData) => "selectedHistoryInvalid",
        Some(Unavailable) => "selectedHistoryUnavailable",
        None => fallback,
    })
}

const MAX_ROWS: usize = 2048;
const MAX_PAGES: usize = 32;

/// Same URL and tip do not identify a durable publication. Keep this small
/// enough to retain on an in-memory pending transaction after signing.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Publication {
    pub(super) genesis: TransactionId,
    pub(super) params: kaspa_consensus_core::Hash,
    pub(super) schedule: kaspa_consensus_core::Hash,
    pub(super) epoch: u64,
    salt: String,
}

impl Publication {
    fn checked(status: kaspa_rpc_core::GetPalwNodeStatusResponse) -> Result<Self> {
        let error = || Error::PaymentHistoryUnavailable("paymentPublicationUnavailable");
        if !status.import_session_available || !status.pruning_import_stable || !status.import_session_point.is_empty()
            || !matches!(status.import_session_phase.as_str(), "idle" | "legacy-stable")
        {
            return Err(error());
        }
        let view = Self {
            genesis: status.genesis_hash.parse().map_err(|_| error())?,
            params: status.consensus_params_id.parse().map_err(|_| error())?,
            schedule: status.consensus_schedule_id.parse().map_err(|_| error())?,
            epoch: status.import_session_epoch,
            salt: status.drill_salt_id,
        };
        if view.genesis == TransactionId::default() || view.params == kaspa_consensus_core::Hash::default()
            || view.schedule == kaspa_consensus_core::Hash::default() {
            return Err(error());
        }
        Ok(view)
    }

    // The wallet and market readers obtain status independently. The
    // selected tip alone does not identify the import or its rules.
    pub(super) fn matches_position(&self, cut: &kaspa_rpc_core::market_position::PositionPublication) -> bool {
        cut.matches_status(self.params, self.schedule, self.epoch, &self.salt)
    }

    pub(crate) async fn read(rpc: &DynRpcApi) -> Result<Self> {
        Self::checked(rpc.get_palw_node_status().await.map_err(|_| Error::PaymentHistoryUnavailable("paymentPublicationUnavailable"))?)
    }

    pub(crate) async fn recheck(&self, rpc: &DynRpcApi) -> Result<()> {
        if *self != Self::read(rpc).await? {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }
}

pub(crate) fn session_guard(rpc: &Arc<DynRpcApi>) -> impl Fn() -> Result<()> + use<> {
    let client = rpc.clone().downcast_arc::<KaspaRpcClient>().ok();
    let session = client.map(|client| {
        let clock = client.read_session();
        (client, clock)
    });
    move || {
        if session.as_ref().is_some_and(|(client, clock)| !client.same_read_session(clock)) {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }
}

// Custom RpcApi adapters do not expose the wRPC clock. Scope overlapping
// reads to the adapter itself, without retaining it or reviving old reads
// after a newer caller cancels. Processor generation still guards rebinding.
pub(super) struct ActiveRead<T: ?Sized> {
    source: Weak<T>,
    key: String,
    current: Weak<AtomicBool>,
}

pub(super) fn begin_adapter_read<T: ?Sized>(
    registry: &Mutex<Vec<ActiveRead<T>>>, rpc: &Arc<T>, key: &str,
) -> Result<Arc<AtomicBool>> {
    let full = || Error::custom("wallet observation limit reached");
    if key.is_empty() || key.len() > 768 {
        return Err(full());
    }
    let mut reads = registry.lock().unwrap();
    let source = Arc::downgrade(rpc);
    reads.retain(|read| {
        let Some(current) = read.current.upgrade() else { return false };
        if read.source.ptr_eq(&source) && read.key == key {
            current.store(false, Ordering::Release);
            return false;
        }
        read.source.strong_count() != 0
    });
    if reads.iter().filter(|read| read.source.ptr_eq(&source)).count() >= 128 {
        return Err(full());
    }
    let current = Arc::new(AtomicBool::new(true));
    reads.push(ActiveRead { source, key: key.to_owned(), current: Arc::downgrade(&current) });
    Ok(current)
}

/// Wallet display reads share the wRPC client's latest-request clock. A
/// cancelled newer request never revives an older observation of that key.
pub(super) fn observation_guard(rpc: &Arc<DynRpcApi>, key: &str) -> Result<impl Fn() -> Result<()> + use<>> {
    static ACTIVE: Mutex<Vec<ActiveRead<DynRpcApi>>> = Mutex::new(Vec::new());
    let (session, adapter) = match rpc.clone().downcast_arc::<KaspaRpcClient>() {
        Ok(client) => {
            let clock = client.begin_observation(key).ok_or_else(|| Error::custom("wallet observation limit reached"))?;
            (Some((client, clock)), None)
        }
        Err(_) => (None, Some(begin_adapter_read(&ACTIVE, rpc, key)?)),
    };
    Ok(move || {
        if session.as_ref().is_some_and(|(client, clock)| !client.same_read_session(clock))
            || adapter.as_ref().is_some_and(|current| !current.load(Ordering::Acquire))
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    })
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Signed,
    DispatchUnknown,
    RpcReceived,
    // Append-only Borsh tags. Legacy readers must fail closed on this phase.
    Signing { fee: u64 },
    SigningBound { fee: u64, genesis: TransactionId, sources: [u8; 32] },
    // Never eligible for unsent(), finish(), claim() or first dispatch.
    Recovered { fee: u64, genesis: Option<TransactionId>, sources: [u8; 32], backup: [u8; 32] },
    // Keep the original genesis through sealing, dispatch and RPC acknowledgment.
    // Older signed records have no such pin and retain their historical tags.
    SignedBound(TransactionId),
    DispatchBound(TransactionId),
    RpcReceivedBound(TransactionId),
    // Older unsigned rows lack a source digest. Keep the mandatory local
    // input rescan even after migration has pinned the reservation genesis.
    LegacySigningBound { fee: u64, genesis: TransactionId },
    // Borsh 10. The Unix enrollment reader verifies this layout too.
    Recorded(dispatch::Flight),
}

impl Phase {
    fn is_signed(self) -> bool {
        matches!(self, Self::Signed | Self::SignedBound(_))
    }

    fn claim_dispatch(self) -> Result<Self> {
        match self {
            Self::Signed => Ok(Self::DispatchUnknown),
            Self::SignedBound(genesis) => Ok(Self::DispatchBound(genesis)),
            _ => Err(Error::StaleUtxoObservation),
        }
    }

    // A recovered original must never acquire either of these transitions.
    fn after_dispatch(self, acknowledged: bool) -> Result<Self> {
        match self {
            Self::Recorded(mut record) if !record.acknowledged => {
                if !acknowledged { return Ok(Self::SignedBound(record.genesis)); }
                record.acknowledged = true;
                Ok(Self::Recorded(record))
            }
            Self::DispatchUnknown => Ok(if acknowledged { Self::RpcReceived } else { Self::Signed }),
            Self::DispatchBound(genesis) => Ok(if acknowledged { Self::RpcReceivedBound(genesis) } else { Self::SignedBound(genesis) }),
            _ => Err(Error::StaleUtxoObservation),
        }
    }

    fn signing_fee(self) -> Option<u64> {
        match self {
            Self::Signing { fee } | Self::SigningBound { fee, .. } | Self::LegacySigningBound { fee, .. } => Some(fee),
            _ => None,
        }
    }

    fn genesis(self) -> Option<TransactionId> {
        match self {
            Self::SigningBound { genesis, .. } | Self::LegacySigningBound { genesis, .. } | Self::SignedBound(genesis)
            | Self::DispatchBound(genesis) | Self::RpcReceivedBound(genesis) => Some(genesis),
            Self::Recorded(record) => Some(record.genesis),
            Self::Recovered { genesis, .. } => genesis,
            _ => None,
        }
    }
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Payment {
    original: Transaction,
    anchor: TransactionId,
    phase: Phase,
    selected: Option<(TransactionId, u64)>,
    revoked: Option<TransactionId>,
    #[borsh(skip)]
    locations: locations::Locations,
}

#[derive(BorshSerialize, BorshDeserialize)]
pub(super) struct State {
    version: u8,
    network: String,
    revision: u64,
    cursor: Option<TransactionId>,
    rows: Vec<Payment>,
}

impl State {
    fn empty(network: NetworkId) -> Self {
        Self { version: 2, network: network.to_string(), revision: 0, cursor: None, rows: Vec::new() }
    }

    fn check_genesis(&self, genesis: TransactionId) -> Result<()> {
        if self.rows.iter().any(|row| row.phase.genesis().is_some_and(|expected| expected != genesis)) {
            return Err(Error::PaymentHistoryUnavailable("paymentGenesisMismatch"));
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.rows.len() > MAX_ROWS || self.rows.is_empty() != self.cursor.is_none() || self.cursor == Some(TransactionId::default())
        {
            return Err(Error::custom("invalid payment recovery cursor or capacity"));
        }
        let mut points = HashSet::new();
        let mut ids = HashSet::new();
        for row in &self.rows {
            row.validate_locations()?;
            let tx = &row.original;
            if let Phase::Recorded(record) = row.phase {
                record.verify(tx)?;
            }
            if row.anchor == TransactionId::default()
                || tx.inputs.is_empty()
                || !tx.id_is_current()
                || row.phase.genesis() == Some(TransactionId::default())
                || (row.phase.signing_fee().is_some() && (row.selected.is_some() || row.revoked.is_some()
                    || tx.inputs.iter().any(|i| !i.signature_script.is_empty())))
                || (matches!(row.phase, Phase::Recovered { .. } | Phase::SignedBound(_) | Phase::DispatchBound(_) | Phase::RpcReceivedBound(_))
                    && tx.inputs.iter().any(|i| i.signature_script.is_empty()))
                || !ids.insert(tx.id())
                || tx.inputs.iter().any(|input| !points.insert(input.previous_outpoint))
            {
                return Err(Error::custom("invalid or conflicting signed payment"));
            }
        }
        Ok(())
    }

    pub(super) fn points(&self) -> impl Iterator<Item = TransactionOutpoint> + '_ {
        self.rows.iter().flat_map(|row| row.original.inputs.iter().map(|input| input.previous_outpoint))
    }

    pub(super) fn acceptance(&self, id: TransactionId) -> Option<Option<(TransactionId, u64)>> {
        self.rows.iter().find(|row| row.original.id() == id).map(|row| row.selected)
    }

    fn add(&mut self, tx: Transaction, anchor: TransactionId) -> Result<()> {
        self.cursor.get_or_insert(anchor);
        self.rows.push(Payment { original: tx, anchor, phase: Phase::Signed, selected: None, revoked: None, locations: Default::default() });
        if let Err(error) = self.validate() {
            self.rows.pop();
            if self.rows.is_empty() {
                self.cursor = None;
            }
            return Err(error);
        }
        Ok(())
    }

    #[cfg(test)]
    fn apply(
        &mut self,
        page: GetVirtualChainFromBlockResponse,
        daa: u64,
        tip: TransactionId,
        seen: &mut HashSet<TransactionId>,
    ) -> Result<()> {
        self.apply_page(page, daa, tip, seen, None)
    }

    // Prepare the complete transition before changing any row. The test-only
    // ID projection exercises old snapshots that lack a source location.
    fn apply_page(
        &mut self, page: GetVirtualChainFromBlockResponse, daa: u64, tip: TransactionId,
        seen: &mut HashSet<TransactionId>, mut matches: Option<acceptance::Matches>,
    ) -> Result<()> {
        use std::collections::HashMap;
        let cursor = self.cursor.ok_or(Error::StaleUtxoObservation)?;
        let removed = page.removed_chain_block_hashes;
        let added = page.added_chain_block_hashes;
        let groups = page.accepted_transaction_ids;
        if added.len() != groups.len()
            || removed.first().is_some_and(|first| *first != cursor || !seen.is_empty())
            || (added.is_empty() && removed.is_empty() && cursor != tip)
            || removed.iter().any(|block| *block == TransactionId::default() || *block == tip || !seen.insert(*block))
        {
            return Err(Error::StaleUtxoObservation);
        }
        let tracked: HashMap<_, _> = self.rows.iter().enumerate().map(|(n, row)| (row.original.id(), n)).collect();
        let detached: HashSet<_> = removed.into_iter().collect();
        let mut accepted = HashMap::new();
        for (block, group) in added.iter().copied().zip(groups) {
            if block == TransactionId::default()
                || block == cursor
                || !seen.insert(block)
                || group.accepting_block_hash != block
                || (block == tip && added.last() != Some(&tip))
            {
                return Err(Error::StaleUtxoObservation);
            }
            let mut ids = HashSet::new();
            for (offset, id) in group.accepted_transaction_ids.into_iter().enumerate() {
                if !ids.insert(id) {
                    return Err(Error::StaleUtxoObservation);
                }
                let Some(&index) = tracked.get(&id) else { continue };
                let row = &self.rows[index];
                if row.selected.is_some_and(|(prior, _)| !detached.contains(&prior)) {
                    return Err(Error::StaleUtxoObservation);
                }
                let place = if let Some(found) = &mut matches {
                    let place = found.remove(&id).ok_or(Error::StaleUtxoObservation)?;
                    if place.block != block || place.accepted_index as usize != offset || place.accepting_daa > daa {
                        return Err(Error::StaleUtxoObservation);
                    }
                    place.check_original(row)?;
                    Some(place)
                } else {
                    None
                };
                if accepted.insert(index, (block, place)).is_some() {
                    return Err(Error::StaleUtxoObservation);
                }
            }
        }
        if matches.is_some_and(|remaining| !remaining.is_empty()) {
            return Err(Error::StaleUtxoObservation);
        }
        for (index, row) in self.rows.iter_mut().enumerate() {
            if let Some((block, _)) = row.selected && detached.contains(&block) {
                row.locations.revoked = row.locations.selected.take();
                row.revoked = Some(block);
                row.selected = None;
            }
            if let Some((block, place)) = accepted.remove(&index) {
                row.locations.selected = place;
                row.selected = Some((block, daa));
            }
        }
        self.cursor = Some(added.last().copied().unwrap_or(tip));
        Ok(())
    }

    async fn scan(&mut self, rpc: &DynRpcApi, tip: TransactionId, daa: u64, current: impl Fn() -> Result<()>) -> Result<bool> {
        let mut seen = HashSet::new();
        for _ in 0..MAX_PAGES {
            let from = self.cursor.ok_or(Error::StaleUtxoObservation)?;
            if from == tip {
                break;
            }
            let page = rpc
                .get_virtual_chain_from_block(from, true, Some(0))
                .await
                .map_err(|e| payment_history_failure(e, "selectedPageMissing"))?;
            let matches = self.verify_page(rpc, from, tip, &page).await?;
            current()?;
            self.apply_page(page, daa, tip, &mut seen, Some(matches))
                .map_err(|_| Error::PaymentHistoryUnavailable("selectedPageMismatch"))?;
        }
        Ok(self.cursor == Some(tip))
    }

    /// Immediate senders, including explicit-UTXO payments, use the same
    /// paired history reads as the restart path. Only reconcile() advances
    /// a partial scan or upgrades legacy accepted-ID rows.
    async fn dispatch_history(
        &mut self, network: NetworkId, original: &SignableTransaction, rpc: &Arc<DynRpcApi>, publication: &Live,
    ) -> Result<TransactionId> {
        let tx = &original.tx;
        let current = session_guard(rpc);
        let view = read_payment_locks(rpc.as_ref()).await?;
        publication.check_locks(&view)?;
        if self.version < 2 || view.network_id != network {
            return Err(Error::PaymentHistoryUnavailable("paymentHistorySyncRequired"));
        }
        self.check_genesis(publication.genesis())?;
        #[cfg(unix)]
        self.verify_reservations(network, publication.genesis())?;
        view.check(tx.inputs.iter().map(|i| i.previous_outpoint))?;
        if self.cursor.is_some_and(|cursor| cursor != view.sink) {
            if !self.scan(rpc.as_ref(), view.sink, view.daa_score, &current).await? {
                return Err(Error::PaymentHistoryUnavailable("selectedScanIncomplete"));
            }
            let after = read_payment_locks(rpc.as_ref()).await?;
            if !after.same_view(&view) {
                return Err(Error::StaleUtxoObservation);
            }
            after.check(tx.inputs.iter().map(|i| i.previous_outpoint))?;
        }
        if let Some(row) = self.rows.iter().find(|row| row.original.id() == tx.id())
            && row.anchor != view.sink
        {
            acceptance::check_anchor(rpc.as_ref(), row.anchor).await?;
        }
        self.check_funding(rpc.as_ref(), publication, original).await?;
        publication.recheck(rpc.as_ref()).await?;
        if rpc.get_sink().await?.sink != view.sink {
            return Err(Error::StaleUtxoObservation);
        }
        current()?;
        Ok(view.sink)
    }
}

pub(crate) async fn held(network: NetworkId) -> Result<HashSet<TransactionOutpoint>> {
    Ok(store::load(network).await?.points().collect())
}

/// Reserve all inputs atomically across contexts, explicit sweeps and
/// concurrent clients. Before network I/O commit the ambiguous state too.
pub(crate) async fn prepare(network: NetworkId, original: &SignableTransaction, rpc: &Arc<DynRpcApi>) -> Result<Dispatch> {
    let tx = &original.tx;
    if tx.inputs.iter().any(|input| input.signature_script.is_empty()) {
        return Err(Error::custom("missing payment signature"));
    }
    let current = session_guard(rpc);
    let publication = Live::read(rpc.as_ref(), network).await?;
    let mut state = store::load(network).await?;
    let sink = state.dispatch_history(network, original, rpc, &publication).await?;
    current()?;
    state.add(tx.clone(), sink)?;
    state.rows.last_mut().ok_or(Error::StaleUtxoObservation)?.phase = Phase::SignedBound(publication.genesis());
    #[cfg(unix)]
    {
        let hold = state.reserve_last(network, publication.genesis())?;
        store::save_reserved(network, &mut state, hold).await?;
        state.record_original(network, publication.genesis(), tx.id())?;
    }
    #[cfg(not(unix))]
    store::save(network, &mut state).await?;
    current()?;
    Dispatch::commit(&mut state, network, tx, &publication, rpc).await
}

pub(super) async fn reconcile(processor: &UtxoProcessor) -> Result<State> {
    reconcile_with_view(processor).await.map(|(state, _)| state)
}

async fn reconcile_with_view(processor: &UtxoProcessor) -> Result<(State, Option<Live>)> {
    let generation = processor.utxo_observation_generation();
    let network = processor.network_id()?;
    let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
    let session = session_guard(&rpc);
    let mut state = store::load(network).await?;
    let Some(cursor) = state.cursor else {
        return Ok((state, None));
    };
    let publication = Live::read(rpc.as_ref(), network).await?;
    state.check_genesis(publication.genesis())?;
    #[cfg(unix)]
    state.verify_reservations(network, publication.genesis())?;
    let info = rpc.get_server_info().await?;
    let tip = rpc.get_sink().await?.sink;
    let daa = info.virtual_daa_score;
    if publication.tip != tip || publication.daa != daa {
        return Err(Error::StaleUtxoObservation);
    }
    let current = || {
        session()?;
        if !info.is_synced
            || info.network_id != network
            || tip == TransactionId::default()
            || processor.utxo_observation_generation() != generation
            || processor.current_daa_score() != Some(daa)
            || processor.network_id()? != network
            || !processor.try_rpc_api().is_some_and(|api| Arc::ptr_eq(&api, &rpc))
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    };
    current()?;
    let complete = state.scan(rpc.as_ref(), tip, daa, &current).await?;
    let upgrade = complete && state.version == 1;
    if upgrade {
        state.upgrade_selected(rpc.as_ref()).await?;
    }
    if complete && cursor != tip && state.rows.iter().any(|row| row.selected.is_some()) {
        // A local maturity timeout is not a finality boundary. Compact only
        // after the selected pruning point has passed the *observation* DAA.
        if let Ok(dag) = rpc.get_block_dag_info().await
            && dag.network == network
            && dag.sink == tip
            && dag.virtual_daa_score == daa
            && dag.pruning_point_hash != TransactionId::default()
            && let Ok(point) = rpc.get_block(dag.pruning_point_hash, false).await
            && point.header.hash == dag.pruning_point_hash
            && kaspa_consensus_core::header::Header::try_from(&point.header).is_ok_and(|h| h.hash == dag.pruning_point_hash)
            && point.verbose_data.as_ref().is_some_and(|v| v.is_chain_block && v.hash == dag.pruning_point_hash)
            && point.header.daa_score <= daa
        {
            state.rows.retain(|row| !row.selected.is_some_and(|(_, observed)| observed < point.header.daa_score));
            if state.rows.is_empty() {
                state.cursor = None;
            }
        }
    }
    let after = rpc.get_server_info().await?;
    if after.network_id != network || !after.is_synced || after.virtual_daa_score != daa || rpc.get_sink().await?.sink != tip {
        return Err(Error::StaleUtxoObservation);
    }
    publication.recheck(rpc.as_ref()).await?;
    current()?;
    #[cfg(unix)]
    let migrated = complete && state.migrate_holds(network, publication.genesis())?;
    #[cfg(not(unix))]
    let migrated = false;
    if cursor != tip || upgrade || migrated {
        store::save(network, &mut state).await?;
    } else if store::load(network).await?.revision != state.revision {
        return Err(Error::StaleUtxoObservation);
    }
    current()?;
    if !complete {
        // Store progress across bounded scans without publishing partial
        // acceptance results or releasing a single reservation.
        return Err(Error::PaymentHistoryUnavailable("selectedScanIncomplete"));
    }
    Ok((state, Some(publication)))
}

impl State {
    // A matching pending packet can disprove an old unsent snapshot. A
    // later miss cannot restore the first-dispatch right. Never manufacture
    // a destination or a local transport record from a node observation.
    fn retain_exposure(row: &mut Payment, pool: PoolObservation) -> Result<bool> {
        if pool != PoolObservation::Present || !row.phase.is_signed() {
            return Ok(false);
        }
        row.phase = row.phase.claim_dispatch()?;
        Ok(true)
    }

    async fn observe_pending(
        &mut self, id: TransactionId, rpc: &DynRpcApi, live: &Live, current: impl Fn() -> Result<()>,
    ) -> Result<Option<(PoolObservation, Option<bool>)>> {
        let Some(row) = self.rows.iter_mut().find(|row| row.original.id() == id) else { return Ok(None) };
        if row.selected.is_some() || row.phase.signing_fee().is_some() {
            return Ok(None);
        }
        let pool = PoolObservation::exposure(&row.original, rpc.get_mempool_entry(id, true, false).await)?;
        live.recheck(rpc).await?;
        current()?;
        if Self::retain_exposure(row, pool.0)? {
            store::save(live.network, self).await?;
            current()?;
        }
        Ok(Some(pool))
    }
}

impl UtxoProcessor {
    /// Read a local payment only by its exact ID. Never expose the signed
    /// payload in status output or infer settlement from selected acceptance.
    pub async fn payment_status(&self, id: TransactionId) -> Result<String> {
        let generation = self.utxo_observation_generation();
        let network = self.network_id()?;
        let rpc = self.try_rpc_api().ok_or(Error::NotConnected)?;
        let session = observation_guard(&rpc, &format!("wallet/payment/{id}"))?;
        let (mut state, reason, live) = match reconcile_with_view(self).await {
            Ok((state, live)) => (state, None, live),
            Err(Error::PaymentHistoryUnavailable(reason)) => (store::load(network).await?, Some(reason), None),
            Err(error) => return Err(error),
        };
        let pool = if let Some(publication) = &live {
            let current = || {
                session()?;
                if self.utxo_observation_generation() != generation || self.network_id()? != network
                    || !self.try_rpc_api().is_some_and(|api| Arc::ptr_eq(&api, &rpc))
                {
                    return Err(Error::StaleUtxoObservation);
                }
                Ok(())
            };
            current()?;
            state.observe_pending(id, rpc.as_ref(), publication, current).await?
        } else { None };
        // Resolve the external dispatch evidence outside the processor lock.
        // Recheck both the read clock and the journal after filesystem I/O.
        let row = state.rows.iter().find(|row| row.original.id() == id)
            .ok_or_else(|| Error::custom("payment not tracked or beyond pruning point"))?;
        let mut report = row.observed_status(&state, reason, live.as_ref())?;
        report["mempoolLookup"] = serde_json::json!(pool.map(|(seen, _)| seen.reason()));
        report["mempoolOrphan"] = serde_json::json!(pool.and_then(|(_, orphan)| orphan));
        report["originalEndpointMatches"] = serde_json::json!(match row.phase {
            Phase::Recorded(record) => record.matches_endpoint(&rpc),
            _ => None,
        });
        // Same sink, different sender or durable journal revision.
        if store::load(network).await?.revision != state.revision {
            return Err(Error::StaleUtxoObservation);
        }
        session()?;
        self.with_utxo_observation_generation(generation, || {
            if self.network_id()? != network || !self.try_rpc_api().is_some_and(|api| Arc::ptr_eq(&api, &rpc)) {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(report.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{network::NetworkType, subnets::SUBNETWORK_ID_NATIVE, tx::TransactionInput};
    use kaspa_rpc_core::RpcAcceptedTransactionIds;

    fn hash(n: u8) -> TransactionId {
        TransactionId::from_bytes([n; 64])
    }

    #[test]
    fn adapter_receipt_clock_separates_rpcs_and_never_revives_a_superseded_read() -> Result<()> {
        let registry = Mutex::new(Vec::new());
        let first = Arc::new(());
        let second = Arc::new(());
        let old = begin_adapter_read(&registry, &first, "payout/id")?;
        let other_adapter = begin_adapter_read(&registry, &second, "payout/id")?;
        let other_subject = begin_adapter_read(&registry, &first, "market-action/id")?;
        drop(begin_adapter_read(&registry, &first.clone(), "payout/id")?);
        assert!(!old.load(Ordering::Acquire));
        assert!(other_adapter.load(Ordering::Acquire));
        assert!(other_subject.load(Ordering::Acquire));
        Ok(())
    }

    #[test]
    fn history_diagnostics_leave_payment_outcomes_unknown_with_distinct_causes() {
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1::*};
        let mut reasons = HashSet::new();
        for kind in [Continue, Memory, Storage, Source, GenerationChanged, Interrupted, InvalidData, Unavailable] {
            let err = kaspa_rpc_core::RpcError::from(ConsensusError::History(kind, "same message".into()));
            let Error::PaymentHistoryUnavailable(reason) = payment_history_failure(err, "unknown") else { panic!() };
            assert_ne!(reason, "unknown");
            assert!(reasons.insert(reason));
        }
    }

    #[test]
    fn same_sink_and_epoch_do_not_identify_the_market_rules_or_isolated_session() -> Result<()> {
        use kaspa_rpc_core::GetPalwNodeStatusResponse as Status;
        let status = Status {
            genesis_hash: hash(1).to_string(),
            consensus_params_id: kaspa_consensus_core::Hash::from(2u64).to_string(),
            consensus_schedule_id: kaspa_consensus_core::Hash::from(3u64).to_string(),
            drill_salt_id: "session-a".into(),
            import_session_available: true,
            pruning_import_stable: true,
            import_session_phase: "idle".into(),
            ..Default::default()
        };
        let original = Publication::checked(status.clone())?;
        for next in [
            Status { consensus_params_id: kaspa_consensus_core::Hash::from(4u64).to_string(), ..status.clone() },
            Status { consensus_schedule_id: kaspa_consensus_core::Hash::from(5u64).to_string(), ..status.clone() },
            Status { drill_salt_id: "session-b".into(), ..status },
        ] {
            assert!(original != Publication::checked(next)?);
        }
        Ok(())
    }

    #[test]
    fn same_sink_different_import_epoch_invalidates_payment_review() -> Result<()> {
        let mut status = kaspa_rpc_core::GetPalwNodeStatusResponse {
            genesis_hash: hash(1).to_string(), consensus_params_id: kaspa_consensus_core::Hash::from(2u64).to_string(),
            consensus_schedule_id: kaspa_consensus_core::Hash::from(3u64).to_string(),
            import_session_available: true, pruning_import_stable: true, import_session_phase: "idle".into(),
            ..Default::default()
        };
        let original = Publication::checked(status.clone())?;
        status.import_session_epoch = 1;
        assert!(original != Publication::checked(status.clone())?);
        status.import_session_phase = "importing".into();
        assert!(Publication::checked(status).is_err());
        assert!(Publication::checked(Default::default()).is_err());
        Ok(())
    }

    fn pending() -> State {
        let mut state = State::empty(NetworkId::with_suffix(NetworkType::Testnet, 13));
        let input = TransactionInput::new(TransactionOutpoint::new(hash(7), 0), vec![1, 2], 0, 1);
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        state.add(tx, hash(1)).unwrap();
        state.revision = 1;
        state.rows[0].phase = Phase::DispatchUnknown;
        state
    }

    #[test]
    fn observed_packet_never_regains_first_dispatch_after_a_pool_miss() -> Result<()> {
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let mut state = pending();
        state.rows[0].phase = Phase::SignedBound(hash(6));
        for unknown in [PoolObservation::LegacyUnknown, PoolObservation::Unsupported, PoolObservation::Missing] {
            assert!(!State::retain_exposure(&mut state.rows[0], unknown)?);
        }
        assert!(State::retain_exposure(&mut state.rows[0], PoolObservation::Present)?);
        let mut restart = store::decode(&store::encode(&state)?, network)?;
        let row = &mut restart.rows[0];
        assert!(!State::retain_exposure(row, PoolObservation::Missing)?);
        assert!(row.phase == Phase::DispatchBound(hash(6)));
        assert!(row.phase.claim_dispatch().is_err());
        assert!(row.selected.is_none());
        Ok(())
    }

    #[test]
    fn payment_status_binds_current_publication_without_relabeling_selected_acceptance() -> Result<()> {
        let mut state = pending();
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let live = Live {
            network, tip: hash(1), daa: 11, sample: Some((9, (1 << 54) + 1)), protection: None,
            identity: Publication {
                genesis: hash(5), params: kaspa_consensus_core::Hash::from(1u64),
                schedule: kaspa_consensus_core::Hash::from(2u64), epoch: 8, salt: String::new(),
            },
        };
        state.rows[0].phase = Phase::DispatchBound(hash(5));
        state.rows[0].selected = Some((hash(3), 7));
        let row = &state.rows[0];
        let read = |view: &Live| row.observed_status(&state, None, Some(view));
        let doc = read(&live)?;
        assert_eq!(doc["selectedBlock"], serde_json::json!(hash(3)));
        assert_eq!(doc["observedPublication"]["selectedBlock"], doc["observedSink"]);
        assert_eq!(doc["observedPublication"]["virtualGeneration"], "18014398509481985");
        assert_eq!(doc["observedDaa"], "7");
        assert_eq!(doc["firstDispatchReviewable"], false);
        assert!(read(&Live { tip: hash(4), ..live.clone() }).is_err());
        assert!(read(&Live { identity: Publication { genesis: hash(4), ..live.identity.clone() }, ..live.clone() }).is_err());
        assert!(row.observed_status(&state, Some("selectedPageMissing"), Some(&live)).is_err());
        let missing: serde_json::Value = serde_json::from_str(&row.status(&state, Some("selectedPageMissing"))?).unwrap();
        assert!(missing["observedPublication"].is_null() && missing["selectedBlock"].is_null());
        Ok(())
    }

    fn page(block: TransactionId, ids: Vec<TransactionId>) -> GetVirtualChainFromBlockResponse {
        GetVirtualChainFromBlockResponse::new(
            vec![],
            vec![block],
            vec![RpcAcceptedTransactionIds { accepting_block_hash: block, accepted_transaction_ids: ids }],
        )
    }

    #[test]
    fn source_and_accepting_positions_move_together_across_reselection_and_restart() -> Result<()> {
        let mut state = pending();
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let row = &state.rows[0];
        let id = row.original.id();
        let old = locations::Location::checked(row, hash(2), hash(1), hash(1), 5, 1, 10)?;
        let new = locations::Location::checked(row, hash(3), hash(1), hash(4), 7, 2, 11)?;
        state.apply_page(page(hash(2), vec![hash(9), id]), 12, hash(2), &mut HashSet::new(), Some([(id, old)].into()))?;
        let saved = store::encode(&state)?;
        let mut restored = store::decode(&saved, network)?;
        let replace = || {
            let mut next = page(hash(3), vec![hash(8), hash(9), id]);
            next.removed_chain_block_hashes.push(hash(2));
            next
        };
        for wrong in [
            None, Some(old),
            Some(locations::Location { accepted_index: 1, ..new }),
            Some(locations::Location { accepting_daa: 13, ..new }),
            Some(locations::Location { packet: [0; 32], ..new }),
        ] {
            let found = wrong.map(|p| [(id, p)].into()).unwrap_or_default();
            assert!(restored.apply_page(replace(), 12, hash(3), &mut HashSet::new(), Some(found)).is_err());
            assert_eq!(store::encode(&restored)?, saved);
        }
        restored.apply_page(replace(), 12, hash(3), &mut HashSet::new(), Some([(id, new)].into()))?;
        let mut again = store::decode(&store::encode(&restored)?, network)?;
        let row = &again.rows[0];
        let report = row.observed_status(&again, None, None)?;
        assert_eq!(report["observedDaa"], "12");
        assert_eq!(report["selectedLocation"], new.receipt());
        assert_eq!(report["revokedLocation"], old.receipt());
        assert_eq!(report["selectedLocation"]["packetSha256"], report["signedBorshSha256"]);
        assert_eq!(report["firstDispatchReviewable"], false);
        let missing = row.observed_status(&again, Some("selectedPageMissing"), None)?;
        assert!(missing["selectedLocation"].is_null() && missing["revokedLocation"].is_null());
        let retreat = GetVirtualChainFromBlockResponse::new(vec![hash(3)], vec![], vec![]);
        again.apply_page(retreat, 12, hash(1), &mut HashSet::new(), Some(Default::default()))?;
        assert!(again.rows[0].locations.selected.is_none());
        assert_eq!(again.rows[0].locations.revoked, Some(new));
        Ok(())
    }

    #[test]
    fn location_trailer_is_optional_but_never_accepted_partially_or_for_another_packet() -> Result<()> {
        use sha2::{Digest, Sha256};
        let mut state = pending();
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        state.rows[0].selected = Some((hash(2), 20));
        let legacy = borsh::to_vec(&state)?;
        let seal = |mut bytes: Vec<u8>| {
            bytes.extend_from_slice(&Sha256::digest(&bytes));
            bytes
        };
        let old = store::decode(&seal(legacy.clone()), network)?;
        assert!(old.rows[0].observed_status(&old, None, None)?["selectedLocation"].is_null());
        let place = locations::Location::checked(&state.rows[0], hash(2), hash(1), hash(3), 2, 1, 19)?;
        state.rows[0].locations.selected = Some(place);
        let bytes = store::encode(&state)?;
        let data = &bytes[..bytes.len() - 32];
        assert_eq!(&data[..legacy.len()], legacy.as_slice());
        for offset in [legacy.len(), legacy.len() + 8, legacy.len() + 13, data.len() - 2] {
            let mut corrupt = data.to_vec();
            corrupt[offset] ^= 1;
            assert!(store::decode(&seal(corrupt), network).is_err());
        }
        assert!(store::decode(&seal(data[..data.len() - 1].to_vec()), network).is_err());
        let mut extra = data.to_vec();
        extra.push(0);
        assert!(store::decode(&seal(extra), network).is_err());
        state.rows[0].original.inputs[0].signature_script[0] ^= 1;
        assert!(state.rows[0].original.id_is_current());
        assert!(store::encode(&state).is_err());
        Ok(())
    }

    #[test]
    fn previous_store_version_preserves_dispatch_tags_until_checked_migration() -> Result<()> {
        let mut state = pending();
        state.version = 1;
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        for (tag, phase) in [Phase::Signed, Phase::DispatchUnknown, Phase::RpcReceived].into_iter().enumerate() {
            state.rows[0].phase = phase;
            assert_eq!(borsh::to_vec(&phase)?, [tag as u8]);
            let loaded = store::decode(&store::encode(&state)?, network)?;
            assert!(loaded.version == 1 && loaded.rows[0].phase == phase);
        }
        state.version = 3;
        assert_eq!(store::decode(&store::encode(&state)?, network).is_ok(), cfg!(unix));
        state.version = 4;
        assert!(store::decode(&store::encode(&state)?, network).is_err());
        Ok(())
    }

    #[test]
    fn restart_holds_exact_signed_original_and_rejects_corrupt_or_cross_network_rows() {
        let state = pending();
        let mut bytes = store::encode(&state).unwrap();
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let mut loaded = store::decode(&bytes, network).unwrap();
        assert_eq!(loaded.rows[0].original, state.rows[0].original);
        assert!(loaded.rows[0].phase == Phase::DispatchUnknown);
        assert!(loaded.add(state.rows[0].original.clone(), hash(2)).is_err());
        assert!(store::decode(&bytes, NetworkId::new(NetworkType::Mainnet)).is_err());
        bytes[4] ^= 1;
        assert!(store::decode(&bytes, network).is_err());
    }

    #[test]
    fn exact_acceptance_only_and_reorg_restores_hold_without_resubmission() {
        let mut state = pending();
        let id = state.rows[0].original.id();
        state.apply(page(hash(2), vec![hash(8)]), 11, hash(2), &mut HashSet::new()).unwrap();
        assert_eq!(state.acceptance(id), Some(None));
        state.apply(page(hash(3), vec![id]), 12, hash(3), &mut HashSet::new()).unwrap();
        assert_eq!(state.acceptance(id), Some(Some((hash(3), 12))));
        let mut replacement = page(hash(4), vec![]);
        replacement.removed_chain_block_hashes.push(hash(3));
        state.apply(replacement, 12, hash(4), &mut HashSet::new()).unwrap();
        assert_eq!(state.acceptance(id), Some(None));
        assert_eq!(state.rows[0].revoked, Some(hash(3)));
        assert_eq!(state.points().count(), 1);
        assert!(state.rows[0].phase == Phase::DispatchUnknown);
        assert!(state.apply(page(hash(5), vec![id, id]), 13, hash(5), &mut HashSet::new()).is_err());
        let mut invalid = page(hash(6), vec![id]);
        invalid.accepted_transaction_ids[0].accepting_block_hash = hash(7);
        assert!(state.apply(invalid, 13, hash(6), &mut HashSet::new()).is_err());
    }

    #[tokio::test]
    async fn same_score_reacceptance_notifies_revocation_then_maturity_once() -> Result<()> {
        use crate::{
            events::Events,
            tx::{
                Fees, PaymentOutputs,
                generator::test::{change_address, make_generator, output_address},
            },
            utxo::{UtxoContext, UtxoContextBinding},
        };
        let network = NetworkId::with_suffix(NetworkType::Testnet, 12);
        let destination = PaymentOutputs::from((output_address(NetworkType::Testnet), 2_000_000_000u64));
        let pending = make_generator(network, &[50.0], &[], None, Fees::SenderPays(100_000_000), change_address, destination.into())?
            .generate_transaction()?
            .unwrap();
        let processor = UtxoProcessor::new(None, Some(network), None, None);
        let context = UtxoContext::new(&processor, UtxoContextBinding::default());
        context.register_addresses(&[change_address(NetworkType::Testnet)]).await?;
        processor.mock_set_connected(true);
        processor.handle_daa_score_change(1_600).await?;
        processor.mock_set_palw_locks(vec![]);
        let generation = processor.utxo_observation_generation();
        let id = pending.id();
        pending.inner.is_submitted.store(true, std::sync::atomic::Ordering::SeqCst);
        let registered = context.register_outgoing_transaction(&pending, generation)?;
        context.finish_outgoing_transaction(registered, Ok(id)).await?;
        let mut state = State::empty(network);
        state.add(pending.transaction(), hash(1))?;
        state.apply(page(hash(2), vec![id]), 1_600, hash(2), &mut HashSet::new())?;
        processor.apply_selected_payments(&state, generation)?;
        let events = processor.multiplexer().channel();
        let mut moved = page(hash(3), vec![id]);
        moved.removed_chain_block_hashes.push(hash(2));
        state.apply(moved, 1_600, hash(3), &mut HashSet::new())?;
        processor.apply_selected_payments(&state, generation)?;
        processor.apply_selected_payments(&state, generation)?;
        assert!(matches!(&*events.receiver.try_recv().unwrap(), Events::Reorg{ record } if record.id == id));
        assert!(matches!(&*events.receiver.try_recv().unwrap(), Events::Maturity{ record } if record.id == id));
        assert!(events.receiver.try_recv().is_err());
        processor.mock_set_connected(false);
        context.clear().await?;
        Ok(())
    }
}
