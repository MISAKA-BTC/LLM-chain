use std::ops::Deref;
use std::sync::Arc;

use arc_swap::ArcSwap;
use kaspa_consensus_core::BlockHash;
use kaspa_consensus_core::api::stats::VirtualStateStats;
use kaspa_consensus_core::{
    BlockHashMap, BlockHashSet, HashMapCustomHasher, block::VirtualStateApproxId, coinbase::BlockRewardData,
    config::genesis::GenesisBlock, tx::TransactionId, utxo::utxo_diff::UtxoDiff,
};
use kaspa_database::prelude::{BatchDbWriter, CachedDbItem, DirectDbWriter, StoreResultExt};
use kaspa_database::prelude::{CachePolicy, StoreResult};
use kaspa_database::prelude::{DB, StoreError};
use kaspa_database::registry::DatabaseStorePrefixes;
use kaspa_muhash::MuHash;
use rocksdb::WriteBatch;
use serde::{Deserialize, Serialize};

use super::gc2_ledger::{DbGc2LedgerStore, Gc2VirtualPublication, Gc2VirtualSidecarV2};
#[cfg(test)]
use super::gc2_ledger::Gc2VirtualSidecarV1;
use super::ghostdag::GhostdagData;
use super::utxo_set::DbUtxoSetStore;
use kaspa_consensus_core::palw_gc2::profile::Gc2Profile;
use sha3::{Digest, Sha3_512};

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct VirtualState {
    pub parents: Vec<BlockHash>,
    pub ghostdag_data: GhostdagData,
    pub daa_score: u64,
    pub bits: u32,
    pub past_median_time: u64,
    pub multiset: MuHash,
    pub utxo_diff: UtxoDiff, // This is the UTXO diff from the selected tip to the virtual. i.e., if this diff is applied on the past UTXO of the selected tip, we'll get the virtual UTXO set.
    pub accepted_tx_ids: Vec<TransactionId>, // TODO: consider saving `accepted_id_merkle_root` directly
    pub mergeset_rewards: BlockHashMap<BlockRewardData>,
    pub mergeset_non_daa: BlockHashSet,
}

impl VirtualState {
    pub fn new(
        parents: Vec<BlockHash>,
        daa_score: u64,
        bits: u32,
        past_median_time: u64,
        multiset: MuHash,
        utxo_diff: UtxoDiff,
        accepted_tx_ids: Vec<TransactionId>,
        mergeset_rewards: BlockHashMap<BlockRewardData>,
        mergeset_non_daa: BlockHashSet,
        ghostdag_data: GhostdagData,
    ) -> Self {
        Self {
            parents,
            ghostdag_data,
            daa_score,
            bits,
            past_median_time,
            multiset,
            utxo_diff,
            accepted_tx_ids,
            mergeset_rewards,
            mergeset_non_daa,
        }
    }

    pub fn from_genesis(genesis: &GenesisBlock, ghostdag_data: GhostdagData) -> Self {
        Self::from_genesis_with_scheme(genesis, ghostdag_data, kaspa_muhash::MuHashScheme::LegacyV1)
    }

    pub fn from_genesis_with_scheme(genesis: &GenesisBlock, ghostdag_data: GhostdagData, scheme: kaspa_muhash::MuHashScheme) -> Self {
        Self {
            parents: vec![genesis.hash],
            ghostdag_data,
            daa_score: genesis.daa_score,
            bits: genesis.bits,
            past_median_time: genesis.timestamp,
            multiset: MuHash::new_with_scheme(scheme),
            utxo_diff: UtxoDiff::default(), // Virtual diff is initially empty since genesis receives no reward
            accepted_tx_ids: genesis.build_genesis_transactions().into_iter().map(|tx| tx.id()).collect(),
            mergeset_rewards: BlockHashMap::new(),
            mergeset_non_daa: BlockHashSet::from_iter(std::iter::once(genesis.hash)),
        }
    }

    pub fn to_virtual_state_approx_id(&self) -> VirtualStateApproxId {
        VirtualStateApproxId::new(self.daa_score, self.ghostdag_data.blue_work, self.ghostdag_data.selected_parent)
    }
}

impl From<&VirtualState> for VirtualStateStats {
    fn from(state: &VirtualState) -> Self {
        Self {
            num_parents: state.parents.len() as u32,
            daa_score: state.daa_score,
            bits: state.bits,
            past_median_time: state.past_median_time,
        }
    }
}

/// Represents the "last known good" virtual state. To be used by any logic which does not want to wait
/// for a possible virtual state write to complete but can rather settle with the last known state
#[derive(Clone, Default)]
pub struct LkgVirtualState {
    inner: Arc<ArcSwap<VersionedVirtualState>>,
}

#[derive(Default)]
struct VersionedVirtualState {
    generation: u64,
    // Process-local invalidation of material checks, never a chain clock.
    // A cold start scans from scratch, even at epoch zero.
    last_gc2_detach: u64,
    state: Arc<VirtualState>,
    gc2: Option<Gc2VirtualPublication>,
}

/// Guard for accessing the last known good virtual state (lock-free)
/// It's a simple newtype over arc_swap::Guard just to avoid explicit dependency
pub struct LkgVirtualStateGuard(arc_swap::Guard<Arc<VersionedVirtualState>>);

impl Deref for LkgVirtualStateGuard {
    type Target = Arc<VirtualState>;

    fn deref(&self) -> &Self::Target {
        &self.0.state
    }
}

impl LkgVirtualStateGuard {
    pub(crate) fn gc2_sidecar(&self) -> Option<Gc2VirtualPublication> {
        self.0.gc2
    }
}

impl LkgVirtualState {
    /// The sidecar and state are read from one atomic publication. Callers
    /// still validate the profile and captured binding before using ledger_tip.
    pub(crate) fn load_gc2_versioned(&self) -> (u64, Arc<VirtualState>, Option<Gc2VirtualPublication>) {
        let snapshot = self.inner.load();
        (snapshot.generation, snapshot.state.clone(), snapshot.gc2)
    }
    /// Provides a temporary borrow to the last known good virtual state.
    pub fn load(&self) -> LkgVirtualStateGuard {
        LkgVirtualStateGuard(self.inner.load())
    }

    /// Loads the last known good virtual state.
    pub fn load_full(&self) -> Arc<VirtualState> {
        self.inner.load().state.clone()
    }

    /// One atomic publication identity and its corresponding state. Native
    /// read sessions must recheck this identity before returning authority:
    /// moving away and back to the same selected parent still invalidates a
    /// previous session. This process-local identity is not a chain clock.
    pub fn load_versioned(&self) -> (u64, Arc<VirtualState>) {
        let snapshot = self.inner.load();
        (snapshot.generation, snapshot.state.clone())
    }

    // Kept private in order to make sure it is only updated by DbVirtualStateStore
    fn store(&self, virtual_state: Arc<VirtualState>) {
        self.store_with_gc2(virtual_state, None, false);
    }

    pub(crate) fn last_gc2_detach(&self) -> u64 {
        self.inner.load().last_gc2_detach
    }

    fn store_with_gc2(&self, virtual_state: Arc<VirtualState>, gc2: Option<Gc2VirtualPublication>, detached: bool) {
        self.inner.rcu(|previous| {
            let generation = previous.generation.checked_add(1).expect("virtual state publication generation exhausted");
            Arc::new(VersionedVirtualState {
                generation,
                last_gc2_detach: if detached { generation } else { previous.last_gc2_detach },
                state: virtual_state.clone(),
                gc2,
            })
        });
    }
}

#[cfg(test)]
mod lkg_generation_tests {
    use super::*;

    #[test]
    fn returning_to_the_same_state_invalidates_the_old_generation() {
        let cache = LkgVirtualState::default();
        let original = Arc::new(VirtualState::default());
        cache.store(original.clone());
        let (before, state) = cache.load_versioned();
        assert!(Arc::ptr_eq(&original, &state));
        cache.store(Arc::new(VirtualState::default()));
        cache.store(original.clone());
        let (after, state) = cache.clone().load_versioned();
        assert_eq!(after, before + 2);
        assert!(Arc::ptr_eq(&original, &state));
        assert!(Arc::ptr_eq(&original, &cache.load()));
        assert!(Arc::ptr_eq(&original, &cache.load_full()));
    }

    #[test]
    fn detached_publication_invalidates_prior_material_checks_even_when_returning_to_the_same_tip() {
        let cache = LkgVirtualState::default();
        let original = Arc::new(VirtualState::default());
        cache.store(original.clone());
        let before = cache.load_versioned().0;
        cache.store_with_gc2(Arc::new(VirtualState::default()), None, true);
        cache.store_with_gc2(original.clone(), None, true);
        let required = cache.last_gc2_detach();
        assert!(required > before);
        assert_eq!(required, cache.load_versioned().0);
        cache.store_with_gc2(original, None, false);
        assert_eq!(required, cache.last_gc2_detach());
    }

    #[test]
    fn concurrent_publications_do_not_reuse_a_generation() {
        let cache = LkgVirtualState::default();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let cache = cache.clone();
                scope.spawn(move || {
                    for _ in 0..25 {
                        cache.store(Arc::new(VirtualState::default()));
                    }
                });
            }
        });
        assert_eq!(cache.load_versioned().0, 100);
    }
}

/// Used in order to group virtual related stores under a single lock
pub struct VirtualStores {
    pub state: DbVirtualStateStore,
    pub utxo_set: DbUtxoSetStore,
}

impl VirtualStores {
    /// Caller holds the virtual read guard and checks the selected parent.
    pub fn selected_parent_amount(
        &self,
        state: &VirtualState,
        outpoint: &kaspa_consensus_core::tx::TransactionOutpoint,
    ) -> StoreResult<Option<u64>> {
        state.utxo_diff.amount_before(outpoint, |point| {
            super::utxo_set::UtxoSetStoreReader::get(&self.utxo_set, point).optional().map(|entry| entry.map(|utxo| utxo.amount))
        })
    }

    pub fn new(db: Arc<DB>, lkg_virtual_state: LkgVirtualState, utxoset_cache_policy: CachePolicy) -> Self {
        Self {
            state: DbVirtualStateStore::new(db.clone(), lkg_virtual_state),
            utxo_set: DbUtxoSetStore::new(db, utxoset_cache_policy, DatabaseStorePrefixes::VirtualUtxoset.into()),
        }
    }
}

/// Reader API for `VirtualStateStore`.
pub trait VirtualStateStoreReader {
    fn get(&self) -> StoreResult<Arc<VirtualState>>;
}

pub trait VirtualStateStore: VirtualStateStoreReader {
    fn set(&mut self, state: Arc<VirtualState>) -> StoreResult<()>;
}

/// A DB + cache implementation of `VirtualStateStore` trait
#[derive(Clone)]
pub struct DbVirtualStateStore {
    db: Arc<DB>,
    access: CachedDbItem<Arc<VirtualState>>,
    /// The "last known good" virtual state
    lkg_virtual_state: LkgVirtualState,
}

/// No Clone/Deserialize: this publication belongs to one staged writer.
pub(crate) struct PendingGc2VirtualPublication {
    state: Arc<VirtualState>,
    sidecar: Gc2VirtualPublication,
    encoded_identity: [u8; 64],
    _serialized_owner: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
}

impl DbVirtualStateStore {
    pub fn new(db: Arc<DB>, lkg_virtual_state: LkgVirtualState) -> Self {
        let access = CachedDbItem::new(db.clone(), DatabaseStorePrefixes::VirtualState.into());
        // Init the LKG cache from DB store data. A DESERIALIZATION failure here means the data
        // directory holds a VirtualState written by an incompatible store layout (e.g. the
        // pre-§F-wiring `BlockRewardData` without `finality_fees` — kaspa-pq ADR-0018 §F) —
        // surface an actionable message instead of a raw bincode unwrap. This runs at storage
        // construction, BEFORE the `Consensus::new` genesis-pin guard, and also covers nets
        // whose genesis did NOT change (devnet/simnet), which that guard cannot catch.
        let gc2 = DbGc2LedgerStore::new(db.clone())
            .virtual_record()
            .expect("GC2 virtual sidecar is malformed; restore the matching stopped-node checkpoint");
        let state = access
                .read()
                .optional()
                .expect(
                    "consensus DB VirtualState failed to decode — the store format changed \
                     (incompatible data directory from an older binary); wipe the data directory \
                     to re-genesis onto the current chain",
                );
        assert!(gc2.is_none() || state.is_some(),
            "GC2 virtual sidecar has no matching VirtualState; restore the matching stopped-node checkpoint");
        lkg_virtual_state.store_with_gc2(state.unwrap_or_default(), gc2, false);
        Self { db, access, lkg_virtual_state }
    }

    /// A funded read holds the virtual-stores read guard. A durable publication
    /// may already exist even if publishing its matching LKG failed. A reader
    /// must retry in that case, even if both generations name the same tip.
    fn gc2_publication_for_funding(&self) -> StoreResult<Option<Gc2VirtualPublication>> {
        let published = self.lkg_virtual_state.load().gc2_sidecar();
        let durable = DbGc2LedgerStore::new(self.db.clone()).virtual_record()?;
        if durable != published {
            return Err(StoreError::LocalResourceUnavailable(
                "GC2 funding view has a different durable and published generation".into(),
            ));
        }
        Ok(published)
    }

    /// Use the actual base of this virtual UTXO diff. The lookup guard belongs
    /// to the caller and remains held through every selected_parent_amount read.
    pub(crate) fn checked_funding_parent(
        &self,
        state: &VirtualState,
        installed: Option<Gc2Profile>,
        tip: BlockHash,
        native_commitment: impl FnOnce() -> BlockHash,
    ) -> StoreResult<()> {
        let profile = installed.filter(|profile| profile.active_at(state.daa_score));
        let changed = || StoreError::LocalResourceUnavailable("selected TB1 UTXO funding parent changed".into());
        match (profile, self.gc2_publication_for_funding()?) {
            (None, None) => {
                if state.ghostdag_data.selected_parent != tip { return Err(changed()); }
            }
            (Some(profile), Some(row)) => {
                row.check_view(profile, state)?;
                if row.ledger_tip != tip { return Err(changed()); }
                if row.parent_palw_commitment != native_commitment() {
                    return Err(StoreError::DataInconsistency("GC2 funding native parent commitment differs".into()));
                }
            }
            (Some(_), None) => return Err(StoreError::LocalResourceUnavailable("GC2 funding publication is missing".into())),
            (None, Some(_)) => return Err(StoreError::DataInconsistency("GC2 funding publication has no active profile".into())),
        }
        Ok(())
    }

    fn reject_legacy_gc2_write(&self) -> StoreResult<()> {
        if DbGc2LedgerStore::new(self.db.clone()).virtual_record()?.is_some() {
            return Err(StoreError::DataInconsistency("legacy virtual writer cannot replace an active GC2 publication".into()));
        }
        Ok(())
    }

    /// Enqueue old-layout VirtualState and its fixed GC2 execution base in one
    /// batch. Neither ordinary cache nor LKG publication changes on this path.
    pub(crate) fn stage_gc2_batch(
        &self,
        batch: &mut WriteBatch,
        state: Arc<VirtualState>,
        profile: Gc2Profile,
        sidecar: Gc2VirtualSidecarV2,
    ) -> StoreResult<PendingGc2VirtualPublication> {
        sidecar.check_view(profile, &state)?;
        self.stage_gc2_checked_data(batch, state, sidecar.into())
    }

    // Private transport stage used after the execution owner's view check.
    // Tests exercise publication mechanics here without manufacturing a profile.
    fn stage_gc2_checked_data(
        &self,
        batch: &mut WriteBatch,
        state: Arc<VirtualState>,
        sidecar: Gc2VirtualPublication,
    ) -> StoreResult<PendingGc2VirtualPublication> {
        let extent = bincode::serialized_size(&state)?;
        let expected = usize::try_from(extent)
            .map_err(|_| StoreError::LocalResourceUnavailable("GC2 virtual wire extent exceeds host address space".into()))?;
        // One exact serde buffer plus worst-case two copies/capacity in the
        // enclosing WriteBatch. Keep the ticket through the actual DB commit.
        let memory = extent
            .checked_mul(3)
            .and_then(|n| n.checked_add(2 * super::gc2_ledger::GC2_VIRTUAL_MAX_BYTES as u64 + 512))
            .ok_or_else(|| StoreError::LocalResourceUnavailable("GC2 virtual serialization reservation overflow".into()))?;
        let serialized_owner = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(memory)
            .map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
        let bytes = bincode::serialize(&state)?;
        if bytes.len() != expected || bytes.capacity() > expected {
            return Err(StoreError::LocalResourceUnavailable("GC2 virtual serializer exceeded its exact reservation".into()));
        }
        let encoded_identity: [u8; 64] = Sha3_512::digest(&bytes).into();
        DbGc2LedgerStore::new(self.db.clone()).stage_virtual(batch, &sidecar)?;
        batch.put([u8::from(DatabaseStorePrefixes::VirtualState)], bytes);
        if let Some(owner) = &serialized_owner {
            owner.materialized_v1();
        }
        Ok(PendingGc2VirtualPublication { state, sidecar, encoded_identity, _serialized_owner: serialized_owner })
    }

    /// The caller still holds the virtual writer after the enclosing DB write
    /// succeeds. A dropped or failed batch cannot publish this capability.
    pub(crate) fn publish_gc2_committed(&self, pending: PendingGc2VirtualPublication, detached: bool) -> StoreResult<()> {
        let stored = DbGc2LedgerStore::new(self.db.clone()).virtual_record()?;
        if stored != Some(pending.sidecar) {
            return Err(StoreError::DataInconsistency("GC2 virtual batch was not committed at this generation".into()));
        }
        let raw = self
            .db
            .get_pinned([u8::from(DatabaseStorePrefixes::VirtualState)])?
            .ok_or_else(|| StoreError::DataInconsistency("GC2 virtual state is missing after batch commit".into()))?;
        let actual: [u8; 64] = Sha3_512::digest(&raw).into();
        if actual != pending.encoded_identity {
            return Err(StoreError::DataInconsistency("GC2 sidecar and actual persisted virtual bytes differ".into()));
        }
        // Template readers verify that both views identify the same publication
        // with Arc::ptr_eq. Re-decoding these bytes would create a second owner.
        self.access.cache_committed(Arc::clone(&pending.state));
        self.lkg_virtual_state.store_with_gc2(pending.state, Some(pending.sidecar), detached);
        Ok(())
    }

    pub fn clone_with_new_cache(&self) -> Self {
        Self::new(self.db.clone(), self.lkg_virtual_state.clone())
    }

    pub fn is_initialized(&self) -> StoreResult<bool> {
        match self.access.read() {
            Ok(_) => Ok(true),
            Err(StoreError::KeyNotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn set_batch(&mut self, batch: &mut WriteBatch, state: Arc<VirtualState>) -> StoreResult<()> {
        self.reject_legacy_gc2_write()?;
        self.lkg_virtual_state.store(state.clone()); // Keep the LKG cache up-to-date
        self.access.write(BatchDbWriter::new(batch), &state)
    }
}

impl VirtualStateStoreReader for DbVirtualStateStore {
    fn get(&self) -> StoreResult<Arc<VirtualState>> {
        self.access.read()
    }
}

impl VirtualStateStore for DbVirtualStateStore {
    fn set(&mut self, state: Arc<VirtualState>) -> StoreResult<()> {
        self.reject_legacy_gc2_write()?;
        self.lkg_virtual_state.store(state.clone()); // Keep the LKG cache up-to-date
        self.access.write(DirectDbWriter::new(&self.db), &state)
    }
}

#[cfg(test)]
mod gc2_publication_tests {
    use super::*;
    fn h(n: u8) -> BlockHash {
        BlockHash::from_bytes([n; 64])
    }
    fn row(generation: u64) -> Gc2VirtualPublication {
        Gc2VirtualSidecarV2 { base: Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: h(1),
            network: h(2),
            genesis: h(3),
            ledger_tip: h(4),
            secure_head: h(5),
            parent_palw_commitment: h(6),
            parent_utxo_commitment: h(7),
            parent_evm_commitment: BlockHash::default(),
            effective_order: h(8),
            virtual_binding: h(9),
            certified_index: h(10),
            generation,
        }, confirmed_head: h(11) }.into()
    }
    #[test]
    fn gc2_lkg_and_cache_publish_only_after_the_exact_batch_commit() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_files_limit(10)
            .with_db_path(dir.path().to_path_buf())
            .with_create_if_missing(true)
            .build()
            .unwrap();
        let lkg = LkgVirtualState::default();
        let mut store = DbVirtualStateStore::new(db.clone(), lkg.clone());
        let before = Arc::new(VirtualState::default());
        store.set(before.clone()).unwrap();
        let original_generation = lkg.load_versioned().0;
        let after = Arc::new(VirtualState { daa_score: 20, ..VirtualState::default() });
        let mut dropped = WriteBatch::default();
        let pending = store.stage_gc2_checked_data(&mut dropped, after.clone(), row(1)).unwrap();
        assert!(Arc::ptr_eq(&lkg.load_full(), &before));
        assert_eq!(lkg.load().gc2_sidecar(), None);
        assert_eq!(store.get().unwrap().daa_score, 0);
        drop(dropped);
        drop(pending);
        assert_eq!(lkg.load_versioned().0, original_generation);
        let mut uncommitted = WriteBatch::default();
        let pending = store.stage_gc2_checked_data(&mut uncommitted, after.clone(), row(1)).unwrap();
        assert!(store.publish_gc2_committed(pending, true).is_err());
        assert_eq!(lkg.last_gc2_detach(), 0);
        drop(uncommitted);
        assert!(Arc::ptr_eq(&lkg.load_full(), &before));
        assert_eq!(store.get().unwrap().daa_score, 0);
        let mut batch = WriteBatch::default();
        let pending = store.stage_gc2_checked_data(&mut batch, after.clone(), row(1)).unwrap();
        db.write(batch).unwrap();
        assert!(Arc::ptr_eq(&lkg.load_full(), &before)); // durable is not yet published
        assert!(matches!(store.gc2_publication_for_funding(), Err(StoreError::LocalResourceUnavailable(_))));
        store.publish_gc2_committed(pending, true).unwrap();
        assert_eq!(store.gc2_publication_for_funding().unwrap(), Some(row(1)));
        let (generation, published, sidecar) = lkg.load_gc2_versioned();
        assert_eq!(generation, original_generation + 1);
        assert_eq!(lkg.last_gc2_detach(), generation);
        assert!(Arc::ptr_eq(&published, &after));
        assert_eq!(sidecar, Some(row(1)));
        assert!(Arc::ptr_eq(&store.get().unwrap(), &published));
        assert_eq!(published.daa_score, 20);
        assert!(store.set(Arc::new(VirtualState::default())).is_err());
        // Even a committed sidecar cannot authorize different VirtualState bytes.
        let later = Arc::new(VirtualState { daa_score: 21, ..VirtualState::default() });
        let mut batch = WriteBatch::default();
        let pending = store.stage_gc2_checked_data(&mut batch, later, row(2)).unwrap();
        batch.put([u8::from(DatabaseStorePrefixes::VirtualState)], bincode::serialize(&after).unwrap());
        db.write(batch).unwrap();
        assert!(store.publish_gc2_committed(pending, true).is_err());
        assert_eq!(lkg.load_versioned().0, generation);
        assert_eq!(lkg.last_gc2_detach(), generation);
        assert_eq!(lkg.load().gc2_sidecar(), Some(row(1)));
        assert!(Arc::ptr_eq(&store.get().unwrap(), &published));
        // Both sidecars name the same ledger tip, but the durable generation
        // changed and failed to publish. Funding cannot use the stale row.
        assert!(matches!(store.gc2_publication_for_funding(), Err(StoreError::LocalResourceUnavailable(_))));
    }

    #[test]
    fn gc2_v2_cold_reopen_restores_one_state_and_confirmation_publication() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = |create| kaspa_database::prelude::ConnBuilder::default()
            .with_files_limit(10).with_db_path(dir.path().to_path_buf())
            .with_create_if_missing(create).build().unwrap();
        let db = open(true);
        let lkg = LkgVirtualState::default();
        let store = DbVirtualStateStore::new(db.clone(), lkg.clone());
        let state = Arc::new(VirtualState { daa_score: 20, ..VirtualState::default() });
        let mut batch = WriteBatch::default();
        let pending = store.stage_gc2_checked_data(&mut batch, state.clone(), row(1)).unwrap();
        db.write(batch).unwrap();
        // Reopen from durable data, without publishing the original process cache.
        drop(pending);
        drop(store);
        drop(db);
        drop(lkg);
        let db = open(false);
        let lkg = LkgVirtualState::default();
        let restored = DbVirtualStateStore::new(db.clone(), lkg.clone());
        let (_, published, publication) = lkg.load_gc2_versioned();
        assert_eq!(published.daa_score, 20);
        assert!(Arc::ptr_eq(&restored.get().unwrap(), &published));
        assert_eq!(publication, Some(row(1)));
        let publication = publication.unwrap();
        assert_eq!(publication.format_version(), 2);
        assert_eq!(publication.generation, 1);
        assert_eq!(publication.confirmed_head(), Some(h(11)));
        let mut legacy = *publication;
        legacy.generation = 2;
        assert!(DbGc2LedgerStore::new(db).stage_virtual(&mut WriteBatch::default(), &legacy.into()).is_err());
    }

    #[test]
    fn gc2_cold_reopen_rejects_a_sidecar_without_virtual_state_before_lkg_publication() {
        for format in [1, 2] {
            let dir = kaspa_database::utils::get_kaspa_tempdir();
            let open = |create| kaspa_database::prelude::ConnBuilder::default()
                .with_files_limit(10).with_db_path(dir.path().to_path_buf())
                .with_create_if_missing(create).build().unwrap();
            let db = open(true);
            let publication = if format == 1 { Gc2VirtualPublication::Legacy(*row(1)) } else { row(1) };
            let mut batch = WriteBatch::default();
            DbGc2LedgerStore::new(db.clone()).stage_virtual(&mut batch, &publication).unwrap();
            db.write(batch).unwrap();
            drop(db);
            let db = open(false);
            let lkg = LkgVirtualState::default();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                DbVirtualStateStore::new(db.clone(), lkg.clone())
            }));
            assert!(result.is_err());
            assert_eq!(lkg.load_versioned().0, 0);
            assert_eq!(lkg.load().gc2_sidecar(), None);
        }
    }
}
