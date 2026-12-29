//!
//! Implementation of the [`UtxoContext`] which is a runtime
//! primitive responsible for monitoring multiple addresses,
//! generation of address-related events and balance tracking.
//!

mod authority;
pub use kaspa_rpc_core::pq_account::isolated_owner;
mod market;
mod model_display;
mod service_income;

use crate::encryption::sha256_hash;
use crate::events::Events;
use crate::imports::*;
use crate::result::Result;
use crate::storage::TransactionRecord;
use crate::tx::PendingTransaction;
use crate::utxo::palw_locks::PalwLocks;
use crate::utxo::{
    Maturity, OutgoingTransaction, PendingUtxoEntryReference, UtxoContextBinding, UtxoEntryId, UtxoEntryReference,
    UtxoEntryReferenceExtension, UtxoProcessor,
};
use kaspa_consensus_client::UtxoEntry;
use kaspa_hashes::Hash;
use sorted_insert::SortedInsertBinaryByKey;

static UTXO_CONTEXT_ID_SEQUENCER: AtomicU64 = AtomicU64::new(0);
fn next_utxo_context_id() -> Hash {
    let id = UTXO_CONTEXT_ID_SEQUENCER.fetch_add(1, Ordering::SeqCst);
    Hash::from_slice(sha256_hash(id.to_le_bytes().as_slice()).as_ref())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct UtxoContextId(pub(crate) Hash);

impl Default for UtxoContextId {
    fn default() -> Self {
        UtxoContextId(next_utxo_context_id())
    }
}

impl From<AccountId> for UtxoContextId {
    fn from(id: AccountId) -> Self {
        UtxoContextId(id.0)
    }
}

impl From<&AccountId> for UtxoContextId {
    fn from(id: &AccountId) -> Self {
        UtxoContextId(id.0)
    }
}

impl From<UtxoContextId> for AccountId {
    fn from(id: UtxoContextId) -> Self {
        AccountId(id.0)
    }
}

impl UtxoContextId {
    pub fn new(id: Hash) -> Self {
        UtxoContextId(id)
    }

    pub fn short(&self) -> String {
        let hex = self.to_hex();
        format!("[{}]", &hex[0..4])
    }
}

impl ToHex for UtxoContextId {
    fn to_hex(&self) -> String {
        self.0.to_hex()
    }
}

impl std::fmt::Display for UtxoContextId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

pub enum UtxoEntryVariant {
    Mature(UtxoEntryReference),
    Pending(UtxoEntryReference),
    Stasis(UtxoEntryReference),
}

pub(crate) struct OutgoingSubmission {
    generation: u64,
    outgoing: OutgoingTransaction,
    removed: Vec<UtxoEntryReference>,
}

pub struct Context {
    /// Mature (Confirmed) UTXOs
    pub(crate) mature: Vec<UtxoEntryReference>,
    // Explicit local change already emitted its acceptance event. Keep
    // that classification until removal or a non-forced outpoint update.
    explicit_mature: AHashSet<UtxoEntryId>,
    // A balance read can reconcile an output before the DAA handler runs.
    demotion_unreported: bool,
    /// UTXOs that are pending confirmation
    pub(crate) pending: AHashMap<UtxoEntryId, UtxoEntryReference>,
    /// UTXOs that are in stasis (freshly minted coinbase transactions only)
    pub(crate) stasis: AHashMap<UtxoEntryId, UtxoEntryReference>,
    /// All UTXOs in possession of this context instance
    pub(crate) map: AHashMap<UtxoEntryId, UtxoEntryReference>,
    /// Outgoing transactions that have not yet been confirmed.
    /// PALW payments require their transaction ID in selected acceptance data.
    pub(crate) outgoing: AHashMap<TransactionId, OutgoingTransaction>,
    /// Total balance of all UTXOs in this context (mature, pending)
    balance: Option<Balance>,
    /// Addresses monitored by this UTXO context
    addresses: Arc<DashSet<Arc<Address>>>,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            mature: vec![],
            explicit_mature: AHashSet::new(),
            demotion_unreported: false,
            pending: AHashMap::default(),
            stasis: AHashMap::default(),
            map: AHashMap::default(),
            outgoing: AHashMap::default(),
            balance: None,
            addresses: Arc::new(DashSet::new()),
        }
    }
}

impl Context {
    fn reserved_for_submission(&self, entry: &UtxoEntryReference) -> bool {
        self.outgoing.values().any(|tx| tx.utxo_entries().contains_key(entry.id_as_ref()))
    }

    fn new_with_mature(mature: Vec<UtxoEntryReference>) -> Self {
        let map = mature.iter().map(|entry| (entry.id(), entry.clone())).collect();
        let explicit_mature = mature.iter().filter(|e| !e.is_coinbase()).map(|e| e.id()).collect();
        Self { mature, map, explicit_mature, ..Default::default() }
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.mature.clear();
        self.explicit_mature.clear();
        self.demotion_unreported = false;
        self.stasis.clear();
        self.pending.clear();
        self.outgoing.clear();
        self.addresses.clear();
        self.balance = None;
    }
}

struct Inner {
    id: UtxoContextId,
    binding: UtxoContextBinding,
    context: Mutex<Context>,
    processor: UtxoProcessor,
    // Monetary provenance belongs to the context, independently of a mutable
    // processor connection. A same-network reconnect keeps lawful entries.
    network_id: Mutex<Option<NetworkId>>,
}

impl Inner {
    pub fn new(processor: &UtxoProcessor, binding: UtxoContextBinding) -> Self {
        Self {
            id: binding.id(),
            binding,
            context: Mutex::new(Context::default()),
            processor: processor.clone(),
            network_id: Mutex::new(processor.network_id().ok()),
        }
    }

    pub fn new_with_mature_entries(processor: &UtxoProcessor, binding: UtxoContextBinding, mature: Vec<UtxoEntryReference>) -> Self {
        let context = Context::new_with_mature(mature);
        Self {
            id: binding.id(),
            binding,
            context: Mutex::new(context),
            processor: processor.clone(),
            network_id: Mutex::new(processor.network_id().ok()),
        }
    }
}

///
///  UtxoContext is a data structure responsible for monitoring multiple addresses
/// for transactions.  It scans the address set for existing UtxoEntry records, then
/// monitors for transaction-related events in order to maintain a consistent view
/// on that UtxoEntry set throughout its connection lifetime.
///
/// UtxoContext typically represents a single wallet account, but can monitor any set
/// of addresses. When receiving transaction events, UtxoContext detects types of these
/// events and emits corresponding notifications on the UtxoProcessor event multiplexer.
///
/// In addition to standard monitoring, UtxoContext works in conjunction with the
/// TransactionGenerator to track outgoing transactions in an effort to segregate
/// different types of UtxoEntry updates (regular incoming vs. change).
///
#[derive(Clone)]
pub struct UtxoContext {
    inner: Arc<Inner>,
}

impl UtxoContext {
    pub fn new(processor: &UtxoProcessor, binding: UtxoContextBinding) -> Self {
        Self { inner: Arc::new(Inner::new(processor, binding)) }
    }

    /// For caller-certified mature ordinary entries only. Scans must use
    /// normal DAA classification. Coinbase authority is always rechecked.
    pub fn new_with_mature_entries(
        processor: &UtxoProcessor,
        binding: UtxoContextBinding,
        mature_entries: Vec<UtxoEntryReference>,
    ) -> Self {
        Self { inner: Arc::new(Inner::new_with_mature_entries(processor, binding, mature_entries)) }
    }

    pub fn context(&self) -> MutexGuard<'_, Context> {
        self.inner.context.lock().unwrap()
    }

    pub fn processor(&self) -> &UtxoProcessor {
        &self.inner.processor
    }

    pub fn binding(&self) -> UtxoContextBinding {
        self.inner.binding.clone()
    }

    pub fn id(&self) -> UtxoContextId {
        self.inner.id
    }

    pub fn id_as_ref(&self) -> &UtxoContextId {
        &self.inner.id
    }

    pub(crate) fn network_matches_processor(&self) -> bool {
        let owned = *self.inner.network_id.lock().unwrap();
        owned.is_some() && self.processor().network_id().ok() == owned
    }

    fn require_context_network(&self, context: &Context) -> Result<()> {
        let mut owned = self.inner.network_id.lock().unwrap();
        let current = self.processor().network_id()?;
        match *owned {
            Some(network) if network != current => Err(Error::UtxoContextNetworkMismatch),
            Some(_) => Ok(()),
            // Accounts can be constructed before selecting a network. Bind only
            // an empty context's first monetary import, never reinterpret money.
            None if context.map.is_empty()
                && context.mature.is_empty()
                && context.pending.is_empty()
                && context.stasis.is_empty()
                && context.outgoing.is_empty() =>
            {
                *owned = Some(current);
                Ok(())
            }
            None => Err(Error::UtxoContextNetworkMismatch),
        }
    }

    /// An iterator snapshot must still be present. Generator priority
    /// inputs and intermediate batch outputs can be external to the context.
    pub(crate) fn is_entry_spendable(&self, entry: &UtxoEntryReference, from_iterator: bool) -> bool {
        if !self.network_matches_processor() {
            return false;
        }
        let Ok(locks) = self.processor().palw_locks() else { return false };
        let context = self.context();
        let id = entry.id_as_ref();
        if let Some(current) = context.map.get(id) {
            if current.block_daa_score() != entry.block_daa_score()
                || current.is_coinbase() != entry.is_coinbase()
                || context.pending.contains_key(id)
                || context.stasis.contains_key(id)
            {
                return false;
            }
        } else if from_iterator {
            return false;
        }
        self.spendable_with_locks(&context, entry, locks.as_deref())
    }

    fn spendable_with_locks(&self, context: &Context, entry: &UtxoEntryReference, locks: Option<&PalwLocks>) -> bool {
        if context.reserved_for_submission(entry) || locks.is_some_and(|locks| locks.contains(&entry.outpoint().into())) {
            return false;
        }
        if !entry.is_coinbase()
            && (context.explicit_mature.contains(entry.id_as_ref())
                || (entry.block_daa_score() == kaspa_consensus_core::constants::UNACCEPTED_DAA_SCORE
                    && !context.map.contains_key(entry.id_as_ref())))
        {
            return true;
        }
        match (self.processor().network_params(), self.processor().current_daa_score()) {
            (Ok(params), Some(daa)) => matches!(entry.maturity(&params, daa), Maturity::Confirmed),
            _ => !entry.is_coinbase(),
        }
    }

    /// Selected DAA can regress for any output. Coinbase DNS authority
    /// may also disappear independently. Keep both pending indexes in sync.
    pub(crate) fn refresh_mature_entries(&self, for_notification: bool) -> bool {
        self.processor()
            .with_current_utxo_generation(|| {
                if !self.network_matches_processor() {
                    return Ok(false);
                }
                let params = self.processor().network_params().ok();
                let daa = self.processor().current_daa_score();
                let mut context = self.context();
                let mut demoted = Vec::new();
                let Context { mature, explicit_mature, .. } = &mut *context;
                mature.retain(|entry| {
                    if !entry.is_coinbase() && explicit_mature.contains(entry.id_as_ref()) {
                        return true;
                    }
                    let maturity = match (&params, daa) {
                        (Some(params), Some(daa)) => entry.maturity(params, daa),
                        _ if !entry.is_coinbase() => return true,
                        _ => Maturity::Pending,
                    };
                    match maturity {
                        Maturity::Confirmed => true,
                        other => {
                            demoted.push((entry.clone(), other));
                            false
                        }
                    }
                });
                context.demotion_unreported |= !demoted.is_empty();
                for (entry, maturity) in demoted {
                    let pending = PendingUtxoEntryReference::new(entry.clone(), self.clone());
                    match maturity {
                        Maturity::Stasis => {
                            context.stasis.insert(entry.id(), entry.clone());
                            self.processor().stasis().insert(entry.id(), pending);
                        }
                        Maturity::Pending => {
                            context.pending.insert(entry.id(), entry.clone());
                            self.processor().pending().insert(entry.id(), pending);
                        }
                        Maturity::Confirmed => unreachable!(),
                    }
                }
                Ok(for_notification && std::mem::take(&mut context.demotion_unreported))
            })
            .unwrap_or(false)
    }

    // A DAA or branch notification may invalidate the lock snapshot without
    // changing the connection generation. Discard the whole page in that case.
    fn read_mature<T: Default>(&self, read: impl FnOnce(&mut dyn Iterator<Item = &UtxoEntryReference>) -> T) -> T {
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        self.refresh_mature_entries(false);
        processor
            .with_utxo_observation_generation(generation, || {
                if !self.network_matches_processor() {
                    return Ok(T::default());
                }
                let locks = processor.palw_locks()?;
                let result = {
                    let context = self.context();
                    let mut entries =
                        context.mature.iter().filter(|entry| self.spendable_with_locks(&context, entry, locks.as_deref()));
                    read(&mut entries)
                };
                if let Some(snapshot) = locks {
                    if !processor.palw_locks()?.is_some_and(|current| Arc::ptr_eq(&current, &snapshot)) {
                        return Ok(T::default());
                    }
                }
                Ok(result)
            })
            .unwrap_or_default()
    }

    pub(crate) fn spendable_range(&self, from: usize, to: usize) -> Vec<UtxoEntryReference> {
        if from >= to {
            return Vec::new();
        }
        self.read_mature(|entries| entries.skip(from).take(to - from).cloned().collect())
    }

    pub fn mature_utxo_size(&self) -> usize {
        self.read_mature(|entries| entries.count())
    }

    pub fn pending_utxo_size(&self) -> usize {
        if !self.network_matches_processor() {
            return 0;
        }
        self.refresh_mature_entries(false);
        self.context().pending.len()
    }

    pub fn balance(&self) -> Option<Balance> {
        if !self.network_matches_processor() {
            return None;
        }
        let previous = self.context().balance.clone()?;
        self.refresh_mature_entries(false);
        let mut current = self.calculate_balance_now();
        if (
            current.mature,
            current.pending,
            current.outgoing,
            current.mature_utxo_count,
            current.pending_utxo_count,
            current.stasis_utxo_count,
            current.mature_total,
            current.mature_restricted,
            current.palw_locks_known,
        ) == (
            previous.mature,
            previous.pending,
            previous.outgoing,
            previous.mature_utxo_count,
            previous.pending_utxo_count,
            previous.stasis_utxo_count,
            previous.mature_total,
            previous.mature_restricted,
            previous.palw_locks_known,
        ) {
            return Some(previous);
        }
        current.delta(&Some(previous));
        self.context().balance.replace(current.clone());
        Some(current)
    }

    pub fn addresses(&self) -> Arc<DashSet<Arc<Address>>> {
        self.context().addresses.clone()
    }

    pub async fn clear(&self) -> Result<()> {
        let local = self.addresses();
        let addresses = local.iter().map(|v| v.clone()).collect::<Vec<_>>();
        if !addresses.is_empty() {
            self.processor().unregister_addresses(addresses).await?;
            local.clear();
        }

        self.processor().with_current_utxo_generation(|| {
            let mut context = self.context();
            // Explicit clear releases this context's tracking only. Old global
            // rows must not survive its later binding to another network.
            self.processor().pending().retain(|_, row| row.utxo_context() != self);
            self.processor().stasis().retain(|_, row| row.utxo_context() != self);
            self.processor().outgoing().retain(|_, row| row.originating_context() != self);
            context.clear();
            *self.inner.network_id.lock().unwrap() = None;
            Ok(())
        })
    }

    pub async fn update_balance(&self) -> Result<Balance> {
        self.update_balance_for_generation(self.processor().utxo_observation_generation()).await
    }

    pub(crate) async fn update_balance_for_generation(&self, generation: u64) -> Result<Balance> {
        self.processor().with_utxo_observation_generation(generation, || self.require_context_network(&self.context()))?;
        let previous_balance = self.context().balance.clone();
        let mut balance = self.calculate_balance().await;
        balance.delta(&previous_balance);
        self.processor().with_utxo_observation_generation(generation, || {
            let mut context = self.context();
            self.require_context_network(&context)?;
            context.balance.replace(balance.clone());
            drop(context);
            self.processor().try_notify(Events::Balance { balance: Some(balance.clone()), id: self.id() })
        })?;

        Ok(balance)
    }

    /// Bind local accounting to the generation that selected and checked these inputs.
    pub(crate) fn register_outgoing_transaction(
        &self,
        pending_tx: &PendingTransaction,
        generation: u64,
    ) -> Result<OutgoingSubmission> {
        self.processor().with_utxo_observation_generation(generation, || {
            let daa = self.processor().current_daa_score().ok_or(Error::MissingDaaScore("register_outgoing_transaction()"))?;
            let mut context = self.context();
            self.require_context_network(&context)?;
            let outgoing = OutgoingTransaction::new(daa, self.clone(), pending_tx.clone());
            // Two generators can have selected the same input before either submitted.
            // Batch transactions may legitimately spend a pending *output*.
            let conflicts =
                |other: &OutgoingTransaction| other.utxo_entries().keys().any(|id| pending_tx.utxo_entries().contains_key(id));
            if context.outgoing.contains_key(&outgoing.id())
                || context.outgoing.values().any(conflicts)
                || self.processor().outgoing().iter().any(|row| conflicts(row.value()))
            {
                return Err(Error::custom("transaction or input already pending"));
            }
            let dashmap::mapref::entry::Entry::Vacant(slot) = self.processor().outgoing().entry(outgoing.id()) else {
                return Err(Error::custom("transaction already pending"));
            };
            slot.insert(outgoing.clone());
            let mut removed = Vec::new();
            context.mature.retain(|entry| {
                if !pending_tx.utxo_entries().contains_key(&entry.id()) {
                    return true;
                }
                removed.push(entry.clone());
                false
            });
            context.outgoing.insert(outgoing.id(), outgoing.clone());
            Ok(OutgoingSubmission { generation, outgoing, removed })
        })
    }

    /// A late reply must neither publish against nor roll back another submission.
    /// The RPC result remains authoritative even if local notification fails.
    pub(crate) async fn finish_outgoing_transaction(
        &self,
        submission: OutgoingSubmission,
        result: Result<TransactionId>,
    ) -> Result<TransactionId> {
        let OutgoingSubmission { generation, outgoing, removed } = submission;
        let id = outgoing.id();
        let processor = self.processor();
        let applied = processor.with_utxo_observation_generation(generation, || {
            let mut context = self.context();
            if !context.outgoing.get(&id).is_some_and(|row| row.same_submission(&outgoing)) {
                return Err(Error::StaleUtxoObservation);
            }
            if let Err(error) = &result {
                // A transport failure can arrive after mempool admission. Keep the
                // inputs reserved until normal ledger reconciliation in that case.
                if processor.requires_palw_locks()
                    && !matches!(error, Error::KaspaRpcClientResult(kaspa_rpc_core::RpcError::RejectedTransaction(tx, _)) if *tx == id)
                {
                    return Ok(());
                }
                if processor.outgoing().remove_if(&id, |_, row| row.same_submission(&outgoing)).is_none() {
                    return Err(Error::StaleUtxoObservation);
                }
                context.outgoing.remove(&id);
                // Synthetic batch inputs never belonged to this context.
                for entry in removed {
                    let key = entry.id();
                    if context.map.get(&key).is_some_and(|current| Arc::ptr_eq(&current.utxo, &entry.utxo))
                        && !context.pending.contains_key(&key)
                        && !context.stasis.contains_key(&key)
                        && !context.mature.iter().any(|other| other.id() == key)
                        && !context.outgoing.values().any(|other| other.utxo_entries().contains_key(&key))
                    {
                        context.mature.sorted_insert_binary_asc_by_key(entry, |entry| entry.amount_as_ref());
                    }
                }
                return Ok(());
            }
            if !processor.outgoing().get(&id).is_some_and(|row| row.same_submission(&outgoing)) {
                return Err(Error::StaleUtxoObservation);
            }
            drop(context);
            let record = if outgoing.is_batch() {
                TransactionRecord::new_batch(self, &outgoing, None)?
            } else {
                TransactionRecord::new_outgoing(self, &outgoing, None)?
            };
            processor.try_notify(Events::Pending { record })
        });
        if let Err(error) = applied {
            log_warn!("Skipping local wallet update for transaction {id}: {error}");
        } else {
            if let Err(error) = self.update_balance_for_generation(generation).await {
                log_warn!("Wallet balance update after transaction {id}: {error}");
            }
        }
        result
    }

    /// Insert `utxo_entry` into the `UtxoSet`.
    /// NOTE: The insert will be ignored if already present in the inner map.
    pub async fn insert(&self, utxo_entry: UtxoEntryReference, current_daa_score: u64, force_maturity: bool) -> Result<()> {
        self.processor().with_current_utxo_generation(|| {
            let mut context = self.context();
            self.require_context_network(&context)?;
            if let std::collections::hash_map::Entry::Vacant(e) = context.map.entry(utxo_entry.id().clone()) {
                e.insert(utxo_entry.clone());
                if force_maturity {
                    if !utxo_entry.is_coinbase() {
                        context.explicit_mature.insert(utxo_entry.id());
                    }
                    context.mature.sorted_insert_binary_asc_by_key(utxo_entry.clone(), |entry| entry.amount_as_ref());
                } else {
                    let params = self.processor().network_params()?;
                    match utxo_entry.maturity(&params, current_daa_score) {
                        Maturity::Stasis => {
                            context.stasis.insert(utxo_entry.id().clone(), utxo_entry.clone());
                            self.processor()
                                .stasis()
                                .insert(utxo_entry.id().clone(), PendingUtxoEntryReference::new(utxo_entry, self.clone()));
                        }
                        Maturity::Pending => {
                            context.pending.insert(utxo_entry.id().clone(), utxo_entry.clone());
                            self.processor()
                                .pending()
                                .insert(utxo_entry.id().clone(), PendingUtxoEntryReference::new(utxo_entry, self.clone()));
                        }
                        Maturity::Confirmed => {
                            context.mature.sorted_insert_binary_asc_by_key(utxo_entry.clone(), |entry| entry.amount_as_ref());
                        }
                    }
                }
                Ok(())
            } else {
                // log_warn!("Warning: Ignoring duplicate UTXO entry");
                Ok(())
            }
        })
    }

    pub async fn update(&self, utxo_entry: UtxoEntryReference, _current_daa_score: u64, force_maturity: bool) -> Result<bool> {
        self.processor().with_current_utxo_generation(|| {
            let mut context = self.context();
            self.require_context_network(&context)?;
            if context.map.get(&utxo_entry.id()).is_some() {
                // if old_entry.block_daa_score() > utxo_entry.block_daa_score() {
                //     return Ok(false);
                // }
                let id = utxo_entry.id();
                if !force_maturity || utxo_entry.is_coinbase() {
                    context.explicit_mature.remove(&id);
                }
                let entry = PendingUtxoEntryReference::new(utxo_entry.clone(), self.clone());

                context.stasis.entry(id.clone()).and_modify(|e| *e = utxo_entry.clone());
                self.processor().stasis().entry(id.clone()).and_modify(|e| *e = entry.clone());

                context.pending.entry(id.clone()).and_modify(|e| *e = utxo_entry.clone());
                self.processor().pending().entry(id.clone()).and_modify(|e| *e = entry.clone());

                if let Some(entry) = context.mature.iter_mut().find(|entry| entry.id() == id) {
                    *entry = utxo_entry.clone();
                }

                context.map.entry(id.clone()).and_modify(|e| *e = utxo_entry);

                return Ok(true);
            }

            Ok(false)
        })
    }

    pub async fn remove(&self, utxos: Vec<UtxoEntryReference>) -> Result<Vec<UtxoEntryVariant>> {
        self.processor().with_current_utxo_generation(|| {
            let mut context = self.context();
            self.require_context_network(&context)?;
            let mut removed = vec![];
            let mut remove_mature_ids = vec![];

            for utxo in utxos.into_iter() {
                let id = utxo.id();
                // remove from local map
                if context.map.remove(&id).is_some() {
                    context.explicit_mature.remove(&id);
                    if let Some(pending) = context.pending.remove(&id) {
                        removed.push(UtxoEntryVariant::Pending(pending));
                        if self.processor().pending().remove(&id).is_none() {
                            log_error!("Error: unable to remove utxo entry from global pending (with context)");
                        }
                    } else if let Some(stasis) = context.stasis.remove(&id) {
                        removed.push(UtxoEntryVariant::Stasis(stasis));
                        if self.processor().stasis().remove(&id).is_none() {
                            log_error!("Error: unable to remove utxo entry from global pending (with context)");
                        }
                    } else {
                        remove_mature_ids.push(id);
                    }
                } else if context.outgoing.get(&utxo.transaction_id()).is_none() {
                    // log_warm!("Warning: UTXO not found in UtxoContext map!");
                }
            }

            context.mature.retain(|entry| {
                if remove_mature_ids.contains(&entry.id()) {
                    removed.push(UtxoEntryVariant::Mature(entry.clone()));
                    false
                } else {
                    true
                }
            });

            Ok(removed)
        })
    }

    /// This function handles `Pending` (or a direct long-DAA `Stasis`) to `Mature`.
    pub async fn promote(&self, utxos: Vec<UtxoEntryReference>) -> Result<()> {
        self.promote_for_generation(utxos, self.processor().utxo_observation_generation()).await
    }

    pub(crate) async fn promote_for_generation(&self, utxos: Vec<UtxoEntryReference>, generation: u64) -> Result<()> {
        let transactions = HashMap::group_from(utxos.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
        for (txid, utxos) in transactions.into_iter() {
            let promoted = self.processor().with_utxo_observation_generation(generation, || {
                let mut context = self.context();
                self.require_context_network(&context)?;
                if context.outgoing.contains_key(&txid) {
                    unreachable!("Error: promotion of the outgoing transaction!");
                }
                let mut promoted = Vec::new();
                for entry in utxos {
                    let removed_pending = context.pending.remove(entry.id_as_ref()).is_some();
                    let removed_stasis = context.stasis.remove(entry.id_as_ref()).is_some();
                    if removed_pending || removed_stasis {
                        self.processor().pending().remove(entry.id_as_ref());
                        self.processor().stasis().remove(entry.id_as_ref());
                        context.mature.sorted_insert_binary_asc_by_key(entry.clone(), |entry| entry.amount_as_ref());
                        promoted.push(entry);
                    }
                }
                Ok(promoted)
            })?;
            if !promoted.is_empty() {
                let record = TransactionRecord::new_incoming(self, txid, &promoted);
                self.processor().notify(Events::Maturity { record }).await?;
            }
        }
        Ok(())
    }

    /// A selected DAA rollback may put an unspent Pending coinbase back in Stasis.
    pub(crate) async fn stow_pending_coinbases_for_generation(
        &self,
        utxos: Vec<UtxoEntryReference>,
        current_daa_score: u64,
        generation: u64,
    ) -> Result<bool> {
        let stowed = self.processor().with_utxo_observation_generation(generation, || {
            let mut context = self.context();
            self.require_context_network(&context)?;
            let params = self.processor().network_params()?;
            let mut stowed = Vec::new();
            if self.processor().current_daa_score() != Some(current_daa_score) {
                return Ok(stowed);
            }
            for observed in utxos {
                let id = observed.id_as_ref();
                let Some(entry) = context.pending.get(id) else { continue };
                if !Arc::ptr_eq(&observed.utxo, &entry.utxo)
                    || !entry.is_coinbase()
                    || !matches!(entry.maturity(&params, current_daa_score), Maturity::Stasis)
                    || context.stasis.contains_key(id)
                    || self.processor().stasis().contains_key(id)
                {
                    continue;
                }
                // The outpoint's identity is stable, but its entry can have
                // changed since selection or belong to another context.
                {
                    let Some(global) = self.processor().pending().get(id) else { continue };
                    if !Arc::ptr_eq(&self.inner, &global.utxo_context().inner)
                        || !Arc::ptr_eq(&entry.utxo, &global.entry().utxo)
                    {
                        continue;
                    }
                }
                let entry = context.pending.remove(id).expect("pending entry is locked");
                self.processor().pending().remove(id);
                context.stasis.insert(entry.id(), entry.clone());
                self.processor().stasis().insert(entry.id(), PendingUtxoEntryReference::new(entry.clone(), self.clone()));
                stowed.push(entry);
            }
            Ok(stowed)
        })?;
        let changed = !stowed.is_empty();
        for (txid, entries) in HashMap::group_from(stowed.into_iter().map(|entry| (entry.transaction_id(), entry))) {
            let record = TransactionRecord::new_stasis(self, txid, &entries);
            self.processor().notify(Events::Stasis { record }).await?;
        }
        Ok(changed)
    }

    /// This function handles `Stasis` to `Pending` transformation.
    pub async fn revive(&self, utxos: Vec<UtxoEntryReference>) -> Result<()> {
        self.revive_for_generation(utxos, self.processor().utxo_observation_generation()).await
    }

    pub(crate) async fn revive_for_generation(&self, utxos: Vec<UtxoEntryReference>, generation: u64) -> Result<()> {
        let transactions = HashMap::group_from(utxos.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
        for (txid, utxos) in transactions.into_iter() {
            let revived = self.processor().with_utxo_observation_generation(generation, || {
                let mut context = self.context();
                self.require_context_network(&context)?;
                let mut revived = Vec::new();
                for entry in utxos {
                    if context.stasis.remove(entry.id_as_ref()).is_some() {
                        self.processor().stasis().remove(entry.id_as_ref());
                        context.pending.insert(entry.id(), entry.clone());
                        self.processor().pending().insert(entry.id(), PendingUtxoEntryReference::new(entry.clone(), self.clone()));
                        revived.push(entry);
                    }
                }
                Ok(revived)
            })?;
            if !revived.is_empty() {
                let record = TransactionRecord::new_incoming(self, txid, &revived);
                self.processor().notify(Events::Pending { record }).await?;
            }
        }
        Ok(())
    }

    pub fn remove_outgoing_transaction(&self, txid: &TransactionId) -> Option<OutgoingTransaction> {
        let mut context = self.context();
        context.outgoing.remove(txid)
    }

    pub async fn extend_from_scan(&self, utxo_entries: Vec<UtxoEntryReference>, current_daa_score: u64) -> Result<()> {
        self.extend_from_scan_inner(utxo_entries, current_daa_score, None).await
    }

    pub(crate) async fn extend_from_scan_for_generation(
        &self,
        utxo_entries: Vec<UtxoEntryReference>,
        current_daa_score: u64,
        generation: u64,
    ) -> Result<()> {
        self.extend_from_scan_inner(utxo_entries, current_daa_score, Some(generation)).await
    }

    async fn extend_from_scan_inner(
        &self,
        utxo_entries: Vec<UtxoEntryReference>,
        current_daa_score: u64,
        generation: Option<u64>,
    ) -> Result<()> {
        let classify = || -> Result<_> {
            let mut context = self.context();
            self.require_context_network(&context)?;

            let mut pending = vec![];
            let mut mature = Vec::with_capacity(utxo_entries.len());

            let params = self.processor().network_params()?;

            for utxo_entry in utxo_entries.into_iter() {
                if let std::collections::hash_map::Entry::Vacant(e) = context.map.entry(utxo_entry.id()) {
                    e.insert(utxo_entry.clone());
                    match utxo_entry.maturity(&params, current_daa_score) {
                        Maturity::Stasis => {
                            context.stasis.insert(utxo_entry.id().clone(), utxo_entry.clone());
                            self.processor()
                                .stasis()
                                .insert(utxo_entry.id().clone(), PendingUtxoEntryReference::new(utxo_entry, self.clone()));
                        }
                        Maturity::Pending => {
                            pending.push(utxo_entry.clone());
                            context.pending.insert(utxo_entry.id().clone(), utxo_entry.clone());
                            self.processor()
                                .pending()
                                .insert(utxo_entry.id().clone(), PendingUtxoEntryReference::new(utxo_entry, self.clone()));
                        }
                        Maturity::Confirmed => {
                            mature.push(utxo_entry.clone());
                        }
                    }
                } else {
                    log_warn!("ignoring duplicate utxo entry");
                }
            }

            context.mature.extend(mature.iter().cloned());
            context.mature.sort_by_key(|entry| entry.amount());

            Ok((pending, mature))
        };
        let generation = generation.unwrap_or_else(|| self.processor().utxo_observation_generation());
        let (pending, mature) = self.processor().with_utxo_observation_generation(generation, classify)?;
        // Preserve pending-before-mature delivery. Bound the number of records
        // waiting for one timestamp response even for large address scans.
        for entries in [pending, mature] {
            let grouped = HashMap::group_from(entries.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
            let mut records = grouped.into_iter().map(|(id, utxos)| TransactionRecord::new_external(self, id, &utxos));
            loop {
                let batch: Vec<_> = records.by_ref().take(UtxoProcessor::DISCOVERY_BATCH).collect();
                if batch.is_empty() {
                    break;
                }
                self.processor().handle_scan_batch(batch, generation).await?;
            }
        }

        Ok(())
    }

    pub async fn calculate_balance(&self) -> Balance {
        if !self.network_matches_processor() {
            return Balance::default();
        }
        self.refresh_mature_entries(false);
        self.calculate_balance_now()
    }

    fn calculate_balance_now(&self) -> Balance {
        let locks = self.processor().palw_locks();
        let context = self.context();
        // A selected-branch change can re-add an input after registration.
        // Count it again only after reconciliation releases the submission.
        let mut mature = 0u64;
        let mut mature_count = 0usize;
        let mut restricted = 0u64;
        let mut restricted_mature_count = 0;
        let mut restricted_points = AHashSet::new();
        let restriction = locks.as_ref().ok().and_then(Option::as_ref);
        for entry in &context.mature {
            if context.reserved_for_submission(entry) {
                continue;
            }
            mature += entry.amount();
            mature_count += 1;
            if let Some(locks) = restriction {
                let point = entry.outpoint().into();
                if locks.contains(&point) && restricted_points.insert(point) {
                    restricted += entry.amount();
                    restricted_mature_count += 1;
                }
            }
        }
        let pending: u64 = context.pending.values().map(|e| e.as_ref().amount).sum();

        // this will aggregate only transactions containing
        // the final payments (not compound transactions)
        // and outgoing transactions that have not yet
        // been accepted
        let mut outgoing_without_batch_tx = 0;
        let mut outgoing: u64 = 0;
        let mut consumed: u64 = 0;

        let transactions = context.outgoing.values().filter(|tx| !tx.is_accepted());
        for tx in transactions {
            if let Some(payment_value) = tx.payment_value() {
                consumed += tx.aggregate_input_value();
                if tx.is_batch() {
                    outgoing += tx.fees() + tx.aggregate_output_value();
                } else {
                    // final tx
                    outgoing += tx.fees() + payment_value;
                    outgoing_without_batch_tx += payment_value;
                }
            } else {
                // compound tx has no payment value
                outgoing += tx.fees() + tx.aggregate_output_value();
                consumed += tx.aggregate_input_value();
            }
        }

        // TODO - remove this check once we are confident that
        // this condition does not occur. This is a temporary
        // log for a fixed bug, but we want to keep the check
        // just in case.
        if consumed < outgoing {
            log_error!(
                "Error: outgoing transaction value exceeds available balance, mature: {mature}, consumed: {consumed}, outgoing: {outgoing}"
            );
        }

        // register_outgoing_transaction already removed the inputs from mature.
        // A later PALW reservation of those inputs cannot debit unrelated entries.
        // On PALW networks, change is selectable only once it enters the mature set.
        let spendable = match &locks {
            Ok(Some(_)) => mature.saturating_sub(restricted),
            Ok(None) => (mature + consumed).saturating_sub(outgoing),
            Err(_) => 0,
        };
        let spendable_count = if locks.is_ok() { mature_count.saturating_sub(restricted_mature_count) } else { 0 };
        let mut balance = Balance::new(spendable, pending, outgoing_without_batch_tx, spendable_count, context.pending.len(), context.stasis.len());
        if !matches!(&locks, Ok(None)) {
            balance.mature_total = Some(mature);
            balance.mature_restricted = restriction.map(|_| restricted);
            balance.palw_locks_known = Some(locks.is_ok());
        }
        balance
    }

    pub(crate) async fn update_utxos(&self, utxos: Vec<UtxoEntryReference>, current_daa_score: u64) -> Result<()> {
        if utxos.is_empty() {
            return Ok(());
        }

        let utxos = HashMap::group_from(utxos.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
        for (txid, utxos) in utxos.into_iter() {
            // get outgoing transaction from the processor in case the transaction
            // originates from a different [`Account`] represented by a different [`UtxoContext`].
            let outgoing_transaction = self.processor().outgoing().get(&txid).map(|row| row.value().clone());
            if let Some(outgoing) = &outgoing_transaction {
                outgoing.verify_outputs(&utxos)?;
            }
            let force_maturity_if_outgoing = outgoing_transaction.is_some();
            let is_batch = outgoing_transaction.as_ref().map_or_else(|| false, |tx| tx.is_batch());
            if !is_batch {
                for utxo in utxos.iter() {
                    if let Err(err) = self.update(utxo.clone(), current_daa_score, force_maturity_if_outgoing).await {
                        // TODO - remove `Result<>` from insert at a later date once
                        // we are confident that the insert will never result in an error.
                        log_error!("{}", err);
                    }
                }
            }
        }

        Ok(())
    }

    pub(crate) async fn handle_utxo_added(&self, utxos: Vec<UtxoEntryReference>, current_daa_score: u64) -> Result<()> {
        if !self.network_matches_processor() {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        // add UTXOs to account set

        let params = self.processor().network_params()?;

        let mut accepted_outgoing_transactions = AHashSet::new();

        let added = HashMap::group_from(utxos.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
        for (txid, utxos) in added.into_iter() {
            // get outgoing transaction from the processor in case the transaction
            // originates from a different [`Account`] represented by a different [`UtxoContext`].
            let outgoing_transaction = self.processor().outgoing().get(&txid).map(|row| row.value().clone());

            if let Some(outgoing) = &outgoing_transaction {
                outgoing.verify_outputs(&utxos)?;
            }
            let force_maturity_if_outgoing = outgoing_transaction.is_some();
            let is_coinbase_stasis =
                utxos.first().map(|utxo| matches!(utxo.maturity(&params, current_daa_score), Maturity::Stasis)).unwrap_or_default();
            let is_batch = outgoing_transaction.as_ref().map_or_else(|| false, |tx| tx.is_batch());
            if !is_batch {
                for utxo in utxos.iter() {
                    if let Err(err) = self.insert(utxo.clone(), current_daa_score, force_maturity_if_outgoing).await {
                        // TODO - remove `Result<>` from insert at a later date once
                        // we are confident that the insert will never result in an error.
                        log_error!("{}", err);
                    }
                }
            }

            if let Some(outgoing_transaction) = outgoing_transaction {
                if !outgoing_transaction.journaled() {
                    accepted_outgoing_transactions.insert(outgoing_transaction.clone());
                }
                if outgoing_transaction.is_batch() && outgoing_transaction.journaled() {
                    continue;
                }
                if outgoing_transaction.is_batch() {
                    let record = TransactionRecord::new_batch(self, &outgoing_transaction, Some(current_daa_score))?;
                    self.processor().notify(Events::Maturity { record }).await?;
                } else if outgoing_transaction.originating_context() == self {
                    let record = TransactionRecord::new_change(self, &outgoing_transaction, Some(current_daa_score), &utxos)?;
                    self.processor().notify(Events::Maturity { record }).await?;
                } else {
                    let record =
                        TransactionRecord::new_transfer_incoming(self, &outgoing_transaction, Some(current_daa_score), &utxos)?;
                    self.processor().notify(Events::Maturity { record }).await?;
                }
            } else if !is_coinbase_stasis {
                // do not notify if coinbase transaction is in stasis
                let record = TransactionRecord::new_incoming(self, txid, &utxos);
                self.processor().notify(Events::Pending { record }).await?;
            }
        }

        for outgoing_transaction in accepted_outgoing_transactions.into_iter() {
            outgoing_transaction.tag_as_accepted_at_daa_score(current_daa_score);
        }

        Ok(())
    }

    pub(crate) async fn handle_utxo_removed(&self, utxos: Vec<UtxoEntryReference>, current_daa_score: u64) -> Result<()> {
        if !self.network_matches_processor() {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        // remove UTXOs from account set

        let outgoing_transactions = self.processor().outgoing();

        #[allow(clippy::mutable_key_type)]
        let mut accepted_outgoing_transactions = HashSet::<OutgoingTransaction>::new();
        for utxo in &utxos {
            for outgoing_transaction in outgoing_transactions.iter() {
                // Removal can be a competing spend or reorg. Only a selected
                // transaction ID can settle a PALW wallet's outgoing record.
                if !self.processor().requires_palw_locks() && outgoing_transaction.utxo_entries().contains_key(&utxo.id()) {
                    accepted_outgoing_transactions.insert((*outgoing_transaction).clone());
                }
            }
        }

        for accepted_outgoing_transaction in accepted_outgoing_transactions.into_iter() {
            if accepted_outgoing_transaction.is_batch() {
                let record = TransactionRecord::new_batch(self, &accepted_outgoing_transaction, Some(current_daa_score))?;
                self.processor().notify(Events::Maturity { record }).await?;
            } else if accepted_outgoing_transaction.destination_context().is_some() {
                let record =
                    TransactionRecord::new_transfer_outgoing(self, &accepted_outgoing_transaction, Some(current_daa_score), &utxos)?;
                self.processor().notify(Events::Maturity { record }).await?;
            } else {
                let record = TransactionRecord::new_outgoing(self, &accepted_outgoing_transaction, Some(current_daa_score))?;
                self.processor().notify(Events::Maturity { record }).await?;
            }
        }

        if utxos.is_empty() {
            return Ok(());
        }

        let removed = self.remove(utxos).await?;

        let mut mature = vec![];
        let mut pending = vec![];
        let mut stasis = vec![];

        removed.into_iter().for_each(|entry| match entry {
            UtxoEntryVariant::Mature(utxo) => {
                mature.push(utxo);
            }
            UtxoEntryVariant::Pending(utxo) => {
                pending.push(utxo);
            }
            UtxoEntryVariant::Stasis(utxo) => {
                stasis.push(utxo);
            }
        });

        let mature = HashMap::group_from(mature.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
        let pending = HashMap::group_from(pending.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));
        let stasis = HashMap::group_from(stasis.into_iter().map(|utxo| (utxo.transaction_id(), utxo)));

        for (txid, utxos) in mature.into_iter() {
            let record = TransactionRecord::new_external(self, txid, &utxos);
            self.processor().notify(Events::Maturity { record }).await?;
        }

        for (txid, utxos) in pending.into_iter() {
            let record = TransactionRecord::new_reorg(self, txid, &utxos);
            self.processor().notify(Events::Reorg { record }).await?;
        }

        for (txid, utxos) in stasis.into_iter() {
            let record = TransactionRecord::new_stasis(self, txid, &utxos);
            self.processor().notify(Events::Stasis { record }).await?;
        }

        Ok(())
    }

    pub async fn register_addresses(&self, addresses: &[Address]) -> Result<()> {
        {
            let context = self.context();
            self.require_context_network(&context)?;
        }
        if addresses.is_empty() {
            log_error!("utxo processor: register for an empty address set");
        }

        let local = self.addresses();

        // addresses are filtered for a known address set where
        // addresses can already be registered with the processor
        // as a part of address space (Scan window) pre-caching.
        let addresses = addresses
            .iter()
            .filter_map(|address| {
                let address = Arc::new(address.clone());
                if local.insert(address.clone()) { Some(address) } else { None }
            })
            .collect::<Vec<_>>();

        if addresses.is_not_empty() {
            self.processor().register_addresses(addresses, self).await?;
        }

        Ok(())
    }

    pub async fn unregister_addresses(&self, addresses: Vec<Address>) -> Result<()> {
        if !addresses.is_empty() {
            let local = self.addresses();
            let addresses = addresses.clone().into_iter().map(Arc::new).collect::<Vec<_>>();
            self.processor().unregister_addresses(addresses.clone()).await?;
            addresses.iter().for_each(|address| {
                local.remove(address);
            });
        } else {
            log_warn!("utxo processor: unregister for an empty address set")
        }

        Ok(())
    }

    pub async fn scan_and_register_addresses(&self, addresses: Vec<Address>, current_daa_score: Option<u64>) -> Result<()> {
        let generation = self.processor().utxo_observation_generation();
        self.register_addresses(&addresses).await?;
        let resp = self.processor().rpc_api().get_utxos_by_addresses(addresses).await?;
        let refs: Vec<UtxoEntryReference> = resp.into_iter().map(UtxoEntryReference::from).collect();
        let current_daa_score = current_daa_score.or_else(|| {
                self.processor()
                    .current_daa_score()
            }).ok_or(Error::MissingDaaScore("Expecting DAA score or initialized UtxoProcessor when invoking scan_and_register_addresses() - You might be accessing UtxoProcessor APIs before it is initialized (see `utxo-proc-start` event)"))?;
        self.extend_from_scan_for_generation(refs, current_daa_score, generation).await?;
        self.update_balance().await?;
        Ok(())
    }

    pub async fn get_utxos(&self, addresses: Option<Vec<Address>>, min_amount_sompi: Option<u64>) -> Result<Vec<UtxoEntry>> {
        self.refresh_mature_entries(false);
        let utxos: Vec<_> = crate::utxo::UtxoIterator::new(self).collect();
        let mut amount = 0;
        if let Some(addresses) = &addresses {
            if let Some(min_amount_sompi) = min_amount_sompi {
                let mut amount = 0;
                let filtered_utxos = utxos
                    .iter()
                    .filter_map(|utxo| {
                        if let Some(address) = utxo.address()
                            && addresses.contains(&address)
                            && amount < min_amount_sompi
                        {
                            amount += utxo.amount();
                            return Some(utxo.entry().clone());
                        }

                        None
                    })
                    .collect();
                return Ok(filtered_utxos);
            } else {
                let filtered_utxos = utxos
                    .iter()
                    .filter_map(|utxo| {
                        if let Some(address) = utxo.address()
                            && addresses.contains(&address)
                        {
                            return Some(utxo.entry().clone());
                        }
                        None
                    })
                    .collect();
                return Ok(filtered_utxos);
            }
        }
        if let Some(min_amount_sompi) = min_amount_sompi {
            let filtered_utxos = utxos
                .iter()
                .filter_map(|utxo| {
                    if amount < min_amount_sompi {
                        amount += utxo.amount();
                        return Some(utxo.entry().clone());
                    }
                    None
                })
                .collect();
            return Ok(filtered_utxos);
        }
        Ok(utxos.iter().map(|utxo| utxo.entry().clone()).collect())
    }
}

impl Eq for UtxoContext {}

impl PartialEq for UtxoContext {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl std::hash::Hash for UtxoContext {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

impl Ord for UtxoContext {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.id().cmp(other.id_as_ref())
    }
}

impl PartialOrd for UtxoContext {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
