mod gc2_execution;
mod gc2_recovery;
use super::utxo_set_override::{set_genesis_utxo_commitment_from_config, set_initial_utxo_set};
use super::{Consensus, ctl::Ctl};
use crate::{model::stores::U64Key, pipeline::ProcessingCounters};
use kaspa_consensus_core::{config::Config, mining_rules::MiningRules};
use kaspa_consensus_notify::root::ConsensusNotificationRoot;
use kaspa_consensusmanager::{ActivationError, ConsensusCreationResult, ConsensusFactory, ConsensusInstance, DynConsensusCtl, SessionLock};
use kaspa_core::{debug, time::unix_now, warn};
use kaspa_database::{
    prelude::{
        BatchDbWriter, CachePolicy, CachedDbAccess, CachedDbItem, DB, DEFAULT_PRESET_CONSENSUS_BLOCK_CACHE_BYTES,
        RocksDbPreset, StoreError, StoreResult,
    },
    registry::DatabaseStorePrefixes,
};

#[cfg(test)]
use kaspa_database::prelude::DirectDbWriter;
use kaspa_consensus_core::api::ConsensusApi;
use kaspa_txscript::caches::TxScriptCacheCounters;
use kaspa_utils::mem_size::MemSizeEstimator;
use parking_lot::RwLock;
use rocksdb::WriteBatch;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, error::Error, fs, path::PathBuf, sync::Arc};

#[derive(Serialize, Deserialize, Clone)]
pub struct ConsensusEntry {
    key: u64,
    directory_name: String,
    creation_timestamp: u64,
}

impl MemSizeEstimator for ConsensusEntry {}

impl ConsensusEntry {
    pub fn new(key: u64, directory_name: String, creation_timestamp: u64) -> Self {
        Self { key, directory_name, creation_timestamp }
    }

    pub fn from_key(key: u64) -> Self {
        Self { key, directory_name: format!("consensus-{:0>3}", key), creation_timestamp: unix_now() }
    }
}

pub enum ConsensusEntryType {
    Existing(ConsensusEntry),
    New(ConsensusEntry),
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct MultiConsensusMetadata {
    current_consensus_key: Option<u64>,
    staging_consensus_key: Option<u64>,
    /// Max key used for a consensus entry
    max_key_used: u64,
    /// Memorizes whether this node was recently an archive node
    is_archival_node: bool,
    /// General serialized properties to be used cross DB versions
    props: HashMap<Vec<u8>, Vec<u8>>,
    /// The DB scheme version
    version: u32,
}

// kaspa-pq Selected-Parent EVM Lane (ADR-0020): bumped 6 → 7. The consensus
// header is bincode-serialized on disk (`database::access`), so the four new
// EVM header fields change the stored header layout; per ADR-0001 we reject an
// old-shape DB at open time (clean resync) rather than migrate it.
//
// MISAKA ADR-0038: bumped 7 → 8. `Header` gained `palw_commitment`, a `Vec<u8>`, and the header
// store is bincode over that struct — so a v7 database's rows no longer match the current layout.
// Without the bump the version check passes and the mismatch surfaces as a deserialize PANIC deep
// in an unrelated read path, which is precisely the "reject cleanly, never migrate" rule this
// constant exists to enforce (mainnet-readiness audit §5).
//
// PQ UTXO accumulator storage: 8 → 9 adds a scheme tag to serialized
// accumulator states (4096 legacy bytes, 4097 tagged bytes). The new decoder
// accepts both, so this upgrade changes only management metadata. Persist v9
// before any tagged state can be written; an old binary must use a pre-upgrade
// backup, not relabel a v9 database as v8. Headers and genesis are unchanged.
// GC2 versioned header storage: 9 -> 10. Version-aware codecs keep every
// old header row byte-for-byte readable. A v3 row contains a fixed extension;
// old v9 binaries do not understand it. Persist the writer gate before any
// consensus instance opens, even when the configured GC2 activation is later.
// This is a storage gate, not authorization to activate a consensus profile.
pub const UNTAGGED_UTXO_STATE_DB_VERSION: u32 = 8;
pub const PRE_GC2_HEADER_DB_VERSION: u32 = 9;
// Writer v11 may store packed block bodies, short accepted links and
// bounded accumulator deltas. Every reader still accepts the preceding
// full rows. Fence v10 binaries before opening ANY writable generation,
// including a future active profile and an interrupted staging import.
pub const PRE_GC2_COMPACTION_DB_VERSION: u32 = 10;
pub const LATEST_DB_VERSION: u32 = 11;
impl Default for MultiConsensusMetadata {
    fn default() -> Self {
        Self {
            current_consensus_key: Default::default(),
            staging_consensus_key: Default::default(),
            max_key_used: Default::default(),
            is_archival_node: Default::default(),
            props: Default::default(),
            version: LATEST_DB_VERSION,
        }
    }
}

#[derive(Clone)]
pub struct MultiConsensusManagementStore {
    db: Arc<DB>,
    entries: CachedDbAccess<U64Key, ConsensusEntry>,
    metadata: CachedDbItem<MultiConsensusMetadata>,
}

impl MultiConsensusManagementStore {
    pub fn new(db: Arc<DB>) -> Self {
        Self::initialize(db, None).expect("cannot initialize consensus management metadata")
    }

    /// The daemon and direct factory both check the generation root before
    /// interpreting an absent management record as a first start.
    pub fn open_for_startup(db: Arc<DB>, root: &std::path::Path) -> StoreResult<Self> {
        Self::initialize(db, Some(root))
    }

    fn initialize(db: Arc<DB>, root: Option<&std::path::Path>) -> StoreResult<Self> {
        let store = Self::open_existing(db);
        if store.disk_metadata()?.is_none() {
            if store.entries.iterator().next().is_some() {
                return Err(StoreError::DataInconsistency("missing metadata for registered generations".into()));
            }
            if let Some(root) = root {
                let unavailable = |error: std::io::Error| StoreError::LocalResourceUnavailable(error.to_string());
                match fs::read_dir(root) {
                    Ok(entries) => {
                        for entry in entries {
                            if entry.map_err(unavailable)?.file_name().to_string_lossy().starts_with("consensus-") {
                                return Err(StoreError::DataInconsistency("missing metadata for existing consensus directory".into()));
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                    Err(error) => return Err(unavailable(error)),
                }
            }
            store.persist_metadata(&MultiConsensusMetadata::default())?;
        }
        Ok(store)
    }

    /// Read an existing management database without initializing missing metadata.
    pub fn open_existing(db: Arc<DB>) -> Self {
        Self {
            db: db.clone(),
            entries: CachedDbAccess::new(db.clone(), CachePolicy::Empty, DatabaseStorePrefixes::ConsensusEntries.into()),
            metadata: CachedDbItem::new(db, DatabaseStorePrefixes::MultiConsensusMetadata.into()),
        }
    }

    // Bincode's convenience decoder accepts trailing bytes. Check the exact
    // frozen layout before changing the final u32, including duplicate map keys.
    fn disk_metadata(&self) -> StoreResult<Option<(MultiConsensusMetadata, Vec<u8>)>> {
        use bincode::Options;
        if self.db.get_pinned(b"multi-consensus-metadata-key")?.is_some() {
            return Err(StoreError::DataInconsistency("obsolete management key requires a matching backup reader".into()));
        }
        let key: Vec<u8> = DatabaseStorePrefixes::MultiConsensusMetadata.into();
        let Some(raw) = self.db.get(key)? else { return Ok(None) };
        let meta: MultiConsensusMetadata = bincode::DefaultOptions::new().with_fixint_encoding()
            .with_limit(raw.len() as u64).reject_trailing_bytes().deserialize(&raw)?;
        if bincode::serialized_size(&meta)? != raw.len() as u64
            || [meta.current_consensus_key, meta.staging_consensus_key].into_iter().flatten()
                .any(|key| key == 0 || key > meta.max_key_used)
            || (meta.current_consensus_key.is_some() && meta.current_consensus_key == meta.staging_consensus_key)
        {
            return Err(StoreError::DataInconsistency("inconsistent consensus management record".into()));
        }
        Ok(Some((meta, raw)))
    }

    fn writer_metadata(&self) -> StoreResult<MultiConsensusMetadata> {
        // Independently opened stores need not share the metadata cache.
        self.metadata.invalidate_cache();
        let (meta, _) = self.disk_metadata()?.ok_or_else(|| StoreError::DataInconsistency("missing management record".into()))?;
        if meta.version != LATEST_DB_VERSION {
            return Err(StoreError::DataInconsistency("consensus writer version has not been prepared".into()));
        }
        self.sync_metadata()?;
        Ok(meta)
    }

    fn persist_metadata(&self, metadata: &MultiConsensusMetadata) -> StoreResult<()> {
        let mut batch = WriteBatch::default();
        self.metadata.stage_write(BatchDbWriter::new(&mut batch), metadata)?;
        self.write_generation_batch(batch)
    }

    fn checked_entry(&self, key: u64) -> StoreResult<ConsensusEntry> {
        let entry = self.entries.read(key.into())?;
        if entry.key != key || entry.directory_name != format!("consensus-{key:03}") {
            return Err(StoreError::DataInconsistency("consensus directory differs from its management key".into()));
        }
        Ok(entry)
    }

    /// The directory name of the active consensus, if one exists. None otherwise
    pub fn active_consensus_dir_name(&self) -> StoreResult<Option<String>> {
        let metadata = self.metadata.read()?;
        match metadata.current_consensus_key {
            Some(key) => Ok(Some(self.checked_entry(key)?.directory_name)),
            None => Ok(None),
        }
    }

    // Validate the directory before reserving its number. Otherwise a failed
    // attempt could turn an unrelated directory into a reclaimable orphan.
    fn check_unallocated(root: Option<&std::path::Path>, new_entry: &ConsensusEntry) -> StoreResult<()> {
        if let Some(root) = root {
            let path = root.join(&new_entry.directory_name);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(StoreError::LocalResourceUnavailable(e.to_string())),
                Ok(_) => {
                    return Err(StoreError::DataInconsistency(format!("unregistered generation already exists at {}", path.display())));
                }
            }
        }
        Ok(())
    }

    /// The entry type signifies whether the returned entry is an existing/new consensus
    pub fn active_consensus_entry(&mut self) -> StoreResult<ConsensusEntryType> {
        self.select_active_entry(None)
    }

    fn select_active_entry(&mut self, root: Option<&std::path::Path>) -> StoreResult<ConsensusEntryType> {
        let mut metadata = self.writer_metadata()?;
        if metadata.props.contains_key(gc2_recovery::PENDING) || metadata.props.contains_key(gc2_recovery::CHECKING) {
            return Err(StoreError::LocalResourceUnavailable("GC2 recovery owns the pending generation".into()));
        }
        match metadata.current_consensus_key {
            Some(key) => Ok(ConsensusEntryType::Existing(self.checked_entry(key)?)),
            None => {
                if metadata.staging_consensus_key.is_some() || self.entries.iterator().next().is_some() {
                    return Err(StoreError::DataInconsistency("consensus inventory has no active generation".into()));
                }
                metadata.max_key_used = metadata.max_key_used.checked_add(1)
                    .ok_or_else(|| StoreError::DataInconsistency("consensus generation keys exhausted".into()))?;
                let entry = ConsensusEntry::from_key(metadata.max_key_used);
                Self::check_unallocated(root, &entry)?;
                self.persist_metadata(&metadata)?;
                Ok(ConsensusEntryType::New(entry))
            }
        }
    }

    // This function assumes metadata is already set
    pub fn staging_consensus_entry(&mut self) -> Option<ConsensusEntry> {
        let metadata = self.metadata.read().unwrap();
        match metadata.staging_consensus_key {
            Some(key) => Some(self.entries.read(key.into()).unwrap()),
            None => None,
        }
    }

    pub fn save_new_active_consensus(&mut self, entry: ConsensusEntry) -> StoreResult<()> {
        let mut current = self.writer_metadata()?;
        if current.props.contains_key(gc2_recovery::PENDING) || current.props.contains_key(gc2_recovery::VERIFIED)
            || current.props.contains_key(gc2_recovery::CHECKING)
        {
            return Err(StoreError::LocalResourceUnavailable("GC2 recovery owns generation publication".into()));
        }
        let key = entry.key;
        if current.current_consensus_key.is_some() || current.staging_consensus_key.is_some()
            || key != current.max_key_used || key == 0 || entry.directory_name != format!("consensus-{key:03}")
        {
            return Err(StoreError::DataInconsistency("initial consensus allocation changed".into()));
        }
        if self.entries.has(key.into())? {
            return Err(StoreError::KeyAlreadyExists(format!("{key}")));
        }
        let mut batch = WriteBatch::default();
        self.entries.write_many_without_cache(BatchDbWriter::new(&mut batch), &mut std::iter::once((key.into(), entry)))?;
        current.current_consensus_key = Some(key);
        self.metadata.stage_write(BatchDbWriter::new(&mut batch), &current)?;
        self.write_generation_batch(batch)
    }

    pub fn new_staging_consensus_entry(&mut self) -> StoreResult<ConsensusEntry> {
        self.allocate_staging_entry(None)
    }

    fn allocate_staging_entry(&mut self, root: Option<&std::path::Path>) -> StoreResult<ConsensusEntry> {
        let mut metadata = self.writer_metadata()?;
        if metadata.props.contains_key(gc2_recovery::VERIFIED) || metadata.props.contains_key(gc2_recovery::PENDING)
            || metadata.props.contains_key(gc2_recovery::CHECKING)
        {
            return Err(StoreError::LocalResourceUnavailable("cannot replace a GC2 adoption with a peer generation".into()));
        }
        if metadata.staging_consensus_key.is_some() {
            return Err(StoreError::DataInconsistency("previous staging consensus still registered".into()));
        }
        let new_key = metadata
            .max_key_used
            .checked_add(1)
            .ok_or_else(|| StoreError::DataInconsistency("consensus generation keys exhausted".into()))?;
        let new_entry = ConsensusEntry::from_key(new_key);
        Self::check_unallocated(root, &new_entry)?;
        metadata.max_key_used = new_key;
        metadata.staging_consensus_key = Some(new_key);
        let mut batch = WriteBatch::default();
        self.entries
            .write_many_without_cache(BatchDbWriter::new(&mut batch), &mut std::iter::once((new_key.into(), new_entry.clone())))?;
        self.metadata.stage_write(BatchDbWriter::new(&mut batch), &metadata)?;
        self.write_generation_batch(batch)?;
        Ok(new_entry)
    }

    #[cfg(test)]
    fn commit_staging_consensus(&mut self) -> Result<(), ActivationError> {
        self.commit_staging_owner(None)
    }

    pub(super) fn commit_staging_owner(&mut self, directory: Option<&std::path::Path>) -> Result<(), ActivationError> {
        use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
        let before = self.writer_metadata().map_err(completed)?;
        if [gc2_recovery::PENDING, gc2_recovery::VERIFIED, gc2_recovery::CHECKING, gc2_recovery::RETIRING, gc2_recovery::DISCARD]
            .iter().any(|name| before.props.contains_key(*name))
        {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "GC2 recovery owns generation publication").into());
        }
        let key = before.staging_consensus_key.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "missing staging owner"))?;
        let entry = self.checked_entry(key).map_err(completed)?;
        if key != before.max_key_used || directory.is_some_and(|path| !path.ends_with(&entry.directory_name)) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "staging consensus owner changed").into());
        }
        let mut after = before.clone();
        after.current_consensus_key = after.staging_consensus_key.take();
        if let Err(error) = self.persist_metadata(&after) {
            // A failed acknowledgment is not evidence of rollback. Re-read
            // without the cache and synchronize the WAL under the same lock.
            self.resolve_switch(&before, &after, error)?;
        }
        Ok(())
    }

    fn resolve_switch(
        &self,
        before: &MultiConsensusMetadata,
        after: &MultiConsensusMetadata,
        error: StoreError,
    ) -> Result<(), ActivationError> {
        use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
        match self.writer_metadata() {
            Ok(actual) if &actual == after => Ok(()),
            Ok(actual) if &actual == before => Err(ActivationError::Refused(completed(error))),
            Ok(_) => Err(ActivationError::Indeterminate(std::io::Error::new(
                std::io::ErrorKind::InvalidData, "management state differs from both sides of the staging switch",
            ))),
            Err(failure) => Err(ActivationError::Indeterminate(completed(failure))),
        }
    }

    /// fsync the management DB's WAL, making every metadata write before it durable across an OS crash.
    fn sync_metadata(&self) -> StoreResult<()> {
        self.db.flush_wal(true)?;
        Ok(())
    }

    pub fn cancel_staging_consensus(&mut self) -> StoreResult<()> {
        let mut owner = self.writer_metadata()?;
        if owner.props.contains_key(gc2_recovery::PENDING) || owner.props.contains_key(gc2_recovery::CHECKING) {
            return Err(StoreError::LocalResourceUnavailable("GC2 recovery owns the pending generation".into()));
        }
        owner.staging_consensus_key = None;
        self.persist_metadata(&owner)
    }

    fn finish_generation_removal(&mut self, key: u64, mut metadata: MultiConsensusMetadata) -> StoreResult<()> {
        let retirement = gc2_recovery::retired_owner(&metadata)?;
        if metadata.current_consensus_key == Some(key) || retirement.is_some_and(|owner| owner != key) {
            return Err(StoreError::DataInconsistency("consensus generation is not releasable".into()));
        }
        let mut batch = WriteBatch::default();
        self.entries.delete(BatchDbWriter::new(&mut batch), key.into())?;
        if retirement.is_some() {
            metadata.props.remove(gc2_recovery::RETIRING);
            self.metadata.stage_write(BatchDbWriter::new(&mut batch), &metadata)?;
        } else if metadata.staging_consensus_key == Some(key) {
            metadata.staging_consensus_key = None;
            self.metadata.stage_write(BatchDbWriter::new(&mut batch), &metadata)?;
        }
        self.write_generation_batch(batch)
    }

    fn write_generation_batch(&self, batch: WriteBatch) -> StoreResult<()> {
        let mut options = rocksdb::WriteOptions::default();
        options.set_sync(true);
        let result = self.db.write_opt(batch, &options);
        self.metadata.invalidate_cache();
        result?;
        Ok(())
    }

    #[cfg(test)]
    fn delete_entry(&mut self, entry: ConsensusEntry) -> StoreResult<()> {
        self.entries.delete(DirectDbWriter::new(&self.db), entry.key.into())
    }

    pub fn is_archival_node(&self) -> StoreResult<bool> {
        match self.metadata.read() {
            Ok(data) => Ok(data.is_archival_node),
            Err(StoreError::KeyNotFound(_)) => Ok(false),
            Err(err) => Err(err),
        }
    }

    pub fn set_is_archival_node(&mut self, is_archival_node: bool) -> StoreResult<()> {
        let mut metadata = self.writer_metadata()?;
        if metadata.is_archival_node != is_archival_node {
            metadata.is_archival_node = is_archival_node;
            self.persist_metadata(&metadata)?;
        }
        Ok(())
    }

    /// Returns the current version of this database
    pub fn version(&self) -> StoreResult<u32> {
        match self.metadata.read() {
            Ok(data) => Ok(data.version),
            Err(err) => Err(err),
        }
    }

    /// Establish the durable writer format before opening a consensus instance.
    /// Returns true only for a supported metadata-only v8/v9/v10 -> v11 upgrade.
    /// No consensus generation, UTXO state, entry or property is rewritten.
    pub fn prepare_writable_version(&mut self) -> StoreResult<bool> {
        // A previous failed synchronous write must not leave a speculative
        // cached version that allows a retry to start tagged-state writes.
        self.metadata.invalidate_cache();
        let (metadata, mut raw) = self.disk_metadata()?
            .ok_or_else(|| StoreError::DataInconsistency("missing management record".into()))?;
        match metadata.version {
            LATEST_DB_VERSION => {
                // This also persists newly initialized metadata and covers a
                // retry after an ambiguous write failure in the same process.
                self.sync_metadata()?;
                Ok(false)
            }
            UNTAGGED_UTXO_STATE_DB_VERSION | PRE_GC2_HEADER_DB_VERSION | PRE_GC2_COMPACTION_DB_VERSION => {
                // Preserve even the byte order of opaque property pairs. The
                // historical version is the final fixed-width field in v8..v10.
                let offset = raw.len() - std::mem::size_of::<u32>();
                raw[offset..].copy_from_slice(&LATEST_DB_VERSION.to_le_bytes());
                let mut batch = WriteBatch::default();
                let key: Vec<u8> = DatabaseStorePrefixes::MultiConsensusMetadata.into();
                // Do not publish the newer cache entry until the synchronous WAL
                // write has completed. The batch contains only this one key.
                batch.put(key, raw);
                self.write_generation_batch(batch)?;
                Ok(true)
            }
            version => Err(StoreError::DataInconsistency(format!(
                "database version {version} cannot be opened by this build (version {LATEST_DB_VERSION}); \
                 only versions {UNTAGGED_UTXO_STATE_DB_VERSION}, {PRE_GC2_HEADER_DB_VERSION} and {PRE_GC2_COMPACTION_DB_VERSION} have compatible metadata-only upgrades; \
                 the database has not been reset or relabeled"
            ))),
        }
    }

    pub fn should_upgrade(&self) -> StoreResult<bool> {
        match self.metadata.read() {
            Ok(data) if data.version > LATEST_DB_VERSION => Err(StoreError::DataInconsistency(format!(
                "database version {} is newer than supported version {LATEST_DB_VERSION}; refusing downgrade",
                data.version
            ))),
            Ok(data) => Ok(data.version != LATEST_DB_VERSION),
            Err(StoreError::KeyNotFound(_)) => Ok(false),
            Err(err) => Err(err),
        }
    }
}

// Retain at most one small batch of paths/keys even for a legacy archive
// with many generations. A later pass starts with the remaining inventory.
const MAX_GENERATION_REMOVALS: usize = 16;

/// Select obsolete generations only after reading the entire management inventory.
fn orphan_consensus_dirs(root: &std::path::Path, store: &MultiConsensusManagementStore) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let metadata = store.writer_metadata()?;
    if [gc2_recovery::PENDING, gc2_recovery::VERIFIED, gc2_recovery::CHECKING, gc2_recovery::DISCARD, gc2_recovery::RETIRING]
        .iter().any(|name| metadata.props.contains_key(*name))
    {
        return Ok(vec![]);
    }
    let Some(active) = metadata.current_consensus_key else { return Ok(vec![]) };
    for row in store.entries.iterator() {
        let (key, entry) = row?;
        if entry.key == 0 || entry.key > metadata.max_key_used || key.as_ref() != entry.key.to_le_bytes()
            || entry.directory_name != format!("consensus-{:03}", entry.key)
        {
            return Err("consensus entry differs from its management key or canonical directory".into());
        }
    }
    store.checked_entry(active)?;
    if let Some(key) = metadata.staging_consensus_key {
        store.checked_entry(key)?;
    }
    if !fs::symlink_metadata(root.join(format!("consensus-{active:03}")))?.is_dir() {
        return Err("active consensus directory unavailable".into());
    }
    let mut orphans = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(key) = name.strip_prefix("consensus-").and_then(|n| n.parse::<u64>().ok()) else { continue };
        if key < active
            && name == format!("consensus-{key:03}")
            && !store.entries.has(key.into())?
            && entry.file_type()?.is_dir()
        {
            orphans.push(entry.path());
            if orphans.len() == MAX_GENERATION_REMOVALS {
                break;
            }
        }
    }
    Ok(orphans)
}

pub struct Factory {
    open_generations: parking_lot::Mutex<std::collections::BTreeMap<u64, std::sync::Weak<()>>>,
    management_store: Arc<RwLock<MultiConsensusManagementStore>>,
    config: Config,
    db_root_dir: PathBuf,
    db_parallelism: usize,
    notification_root: Arc<ConsensusNotificationRoot>,
    counters: Arc<ProcessingCounters>,
    tx_script_cache_counters: Arc<TxScriptCacheCounters>,
    fd_budget: i32,
    mining_rules: Arc<MiningRules>,
    rocksdb_preset: RocksDbPreset,
    wal_dir: Option<PathBuf>,
    cache_budget: Option<usize>,
    /// G14 capacity lane: the staging DB's storage reservation (an envelope over everything the
    /// staging DB will hold), from creation until commit or cancel. Always `None` on a node without
    /// `--storage-cap-bytes`.
    staging_reservation: parking_lot::Mutex<Option<(kaspa_utils::storage_budget::StorageReservation, PathBuf)>>,
    #[cfg(test)]
    retained_fixture_clock_v1: Option<Arc<retained_source_wire_fixture_v1::FixtureClockV1>>,
}

impl Factory {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        management_db: Arc<DB>,
        config: &Config,
        db_root_dir: PathBuf,
        db_parallelism: usize,
        notification_root: Arc<ConsensusNotificationRoot>,
        counters: Arc<ProcessingCounters>,
        tx_script_cache_counters: Arc<TxScriptCacheCounters>,
        fd_budget: i32,
        mining_rules: Arc<MiningRules>,
        rocksdb_preset: RocksDbPreset,
        wal_dir: Option<PathBuf>,
        cache_budget: Option<usize>,
    ) -> Self {
        assert!(fd_budget > 0, "fd_budget has to be positive");
        let mut config = config.clone();
        // kaspa-pq (audit L-01): bake the genesis premine (15B KAS single-key ML-DSA-87
        // P2PKH, network-specific owner payload — see config::premine) into the genesis
        // utxo_commitment + hash for every network, so all nodes agree on the
        // premine-aware genesis identity. (Multisig/P2SH is consensus-disabled in PQ-only.)
        set_genesis_utxo_commitment_from_config(&mut config);
        Self::from_prepared_config_v1(
            management_db,
            config,
            db_root_dir,
            db_parallelism,
            notification_root,
            counters,
            tx_script_cache_counters,
            fd_budget,
            mining_rules,
            rocksdb_preset,
            wal_dir,
            cache_budget,
        )
    }

    // Production enters only after the unchanged canonical-genesis guard above.
    // A cfg(test)-only exact retained-fixture seam shares the ordinary factories,
    // management publication and controls without exposing an Args override.
    #[allow(clippy::too_many_arguments)]
    fn from_prepared_config_v1(
        management_db: Arc<DB>,
        mut config: Config,
        db_root_dir: PathBuf,
        db_parallelism: usize,
        notification_root: Arc<ConsensusNotificationRoot>,
        counters: Arc<ProcessingCounters>,
        tx_script_cache_counters: Arc<TxScriptCacheCounters>,
        fd_budget: i32,
        mining_rules: Arc<MiningRules>,
        rocksdb_preset: RocksDbPreset,
        wal_dir: Option<PathBuf>,
        cache_budget: Option<usize>,
    ) -> Self {
        assert!(fd_budget > 0, "fd_budget has to be positive");
        config.process_genesis = false;
        let mut management_store = MultiConsensusManagementStore::open_for_startup(management_db, &db_root_dir)
            .expect("cannot validate consensus management inventory");
        // The daemon is not the only caller. Guard direct Factory users before
        // archival metadata, generation cleanup or any consensus writer starts.
        management_store.prepare_writable_version().expect("cannot prepare consensus database writer version");
        let management_store = Arc::new(RwLock::new(management_store));
        Self {
            management_store,
            config,
            db_root_dir,
            db_parallelism,
            notification_root,
            counters,
            tx_script_cache_counters,
            fd_budget,
            mining_rules,
            rocksdb_preset,
            wal_dir,
            cache_budget,
            staging_reservation: parking_lot::Mutex::new(None),
            open_generations: Default::default(),
            #[cfg(test)]
            retained_fixture_clock_v1: None,
        }
        // The active open owns mode publication and inactive cleanup. A
        // completed version write alone does not validate the active DB.
    }

    fn attach_exec_carrier_reader(&self, consensus: &Arc<Consensus>) -> ConsensusCreationResult<()> {
        if self.config.params.palw_winner_schedule_policy().is_some() {
            let native = super::exec_carrier::NativeHistory(Arc::downgrade(consensus),None);
            consensus.install_exec_carrier_source(Arc::new(kaspa_consensus_core::palw_state_v2::exec_carrier::ChainCarrierReader(native)))
                .map_err(|why| kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>("native EXEC carrier reader", why))?;
        }
        Ok(())
    }

    /// **RocksDB footprint bounds**: on only when the node runs under a storage budget
    /// (`--storage-cap-bytes`); an uncapped node opens its consensus DBs exactly as before.
    fn consensus_storage_bounds(&self) -> Option<kaspa_database::prelude::StorageDbBounds> {
        use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
        use kaspa_database::prelude::StorageDbBounds;
        kaspa_utils::storage_budget::global()?;
        if self.rocksdb_preset == RocksDbPreset::Default
            && matches!(self.config.params.palw_consensus_mode, PalwConsensusMode::ConsensusV2(_))
        {
            Some(if self.config.is_archival { StorageDbBounds::ARCHIVAL_PALW } else { StorageDbBounds::PRUNED_PALW })
        } else {
            Some(StorageDbBounds::CONSENSUS)
        }
    }

    /// Under a storage budget, a DB's WAL is fsynced when the node enters the low-space pause.
    fn register_low_space_flush(db: &Arc<DB>) {
        if let Some(budget) = kaspa_utils::storage_budget::global() {
            budget.add_owned_pause_hook(db, |db| {
                if let Err(e) = db.flush_wal(true) {
                    warn!("low-space pause: consensus WAL fsync failed: {e}");
                }
            });
        }
    }

    /// **Reclaim before use, for consensus directories** (G14 capacity lane): delete `consensus-NNN`
    /// directories no metadata entry names any more — left by a crash between a directory's removal
    /// and its entry's, or by an interrupted reset. Never a directory any entry names (active,
    /// staging, or an inactive one the factory's own post-commit / startup deletion owns — that one
    /// may still be open while a commit drops it), and never a directory whose key is not below the
    /// active key (a consensus being created right now registers its entry only once it opened).
    /// Returns the bytes freed.
    pub fn reclaim_obsolete_consensus_dirs(&self) -> u64 {
        let paths = match orphan_consensus_dirs(&self.db_root_dir, &self.management_store.read()) {
            Ok(paths) => paths,
            Err(error) => {
                warn!("[storage] cannot verify obsolete consensus generations: {error}");
                return 0;
            }
        };
        let mut freed = 0u64;
        for path in paths {
            let bytes = kaspa_utils::storage_budget::disk_usage(&path);
            match fs::remove_dir_all(&path) {
                Ok(()) => {
                    warn!(
                        "[storage] removed orphaned consensus directory {} ({bytes} bytes; no metadata entry names it)",
                        path.display()
                    );
                    freed = freed.saturating_add(bytes);
                }
                Err(e) => warn!("[storage] cannot remove orphaned consensus directory {}: {e}", path.display()),
            }
        }
        freed
    }

    fn track_generation(&self, key: u64, db: &kaspa_database::prelude::DB) {
        let mut generations = self.open_generations.lock();
        generations.retain(|_, lifetime| lifetime.strong_count() != 0);
        generations.insert(key, db.open_lifetime());
    }

    /// Inventory the management DB before touching a generation. A failed removal
    /// retains its row (and staging reservation) so the same cleanup can be retried.
    fn remove_unused_generations(&self, include_inactive: bool) -> Result<(), Box<dyn Error>> {
        let mut store = self.management_store.write();
        let metadata = store.writer_metadata()?;
        if metadata.props.contains_key(gc2_recovery::PENDING) || metadata.props.contains_key(gc2_recovery::CHECKING)
            || metadata.props.contains_key(gc2_recovery::DISCARD) || metadata.props.contains_key(gc2_recovery::VERIFIED)
            || metadata.props.contains_key(gc2_recovery::RETIRING)
        {
            // Only the recovery journal may remove its named generation.
            return Ok(());
        }
        let mut keys = Vec::new();
        let mut remaining = false;
        let mut active_seen = false;
        let mut staging_seen = false;
        for row in store.entries.iterator() {
            let (key, entry) = row?;
            if entry.key == 0 || entry.key > metadata.max_key_used
                || key.as_ref() != entry.key.to_le_bytes()
                || entry.directory_name != format!("consensus-{:03}", entry.key)
            {
                return Err("unverified consensus generation directory".into());
            }
            if metadata.current_consensus_key == Some(entry.key) {
                active_seen = true;
                continue;
            }
            let staging = metadata.staging_consensus_key == Some(entry.key);
            staging_seen |= staging;
            if metadata.current_consensus_key.is_none() {
                return Err("missing active consensus generation".into());
            }
            if staging || include_inactive {
                if keys.len() == MAX_GENERATION_REMOVALS {
                    remaining = true;
                } else {
                    keys.push(entry.key);
                }
            }
        }
        let Some(active) = metadata.current_consensus_key else {
            if metadata.staging_consensus_key.is_none() {
                return Ok(());
            }
            return Err("missing active consensus generation".into());
        };
        if !active_seen || metadata.staging_consensus_key == Some(active) {
            return Err("inconsistent active consensus generation".into());
        }
        let active_dir = self.db_root_dir.join(format!("consensus-{active:03}"));
        if !fs::symlink_metadata(&active_dir)?.is_dir() {
            return Err("active consensus directory unavailable".into());
        }
        if let Some(staging) = metadata.staging_consensus_key {
            if !staging_seen {
                // Older versions could persist the row deletion before clearing its pointer.
                // Recover only when the named directory has already disappeared.
                let path = self.db_root_dir.join(format!("consensus-{staging:03}"));
                match fs::symlink_metadata(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    _ => return Err("staging directory lacks its management entry".into()),
                }
                store.finish_generation_removal(staging, metadata.clone())?;
            }
        }
        for key in keys {
            // An owned session or a running DB destructor can outlive the
            // consensus controller and even the last processing worker.
            if self.open_generations.lock().get(&key).is_some_and(|lifetime| lifetime.strong_count() != 0) {
                return Err(format!("consensus generation {key} is still open").into());
            }
            let dir = self.db_root_dir.join(format!("consensus-{key:03}"));
            match fs::remove_dir_all(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(format!("cannot remove {}: {e}", dir.display()).into()),
            }
            let current = store.metadata.read()?;
            store.finish_generation_removal(key, current)?;
        }
        if remaining {
            // Never allocate another staging generation while this finite
            // cleanup pass still has managed predecessors to retire.
            return Err("more inactive generations remain for the next cleanup pass".into());
        }
        self.release_staging_reservation();
        Ok(())
    }

    /// Release the staging reservation and hand the staging directory back to the active category
    /// (after a commit it IS the active DB; after a cancel it is gone).
    fn release_staging_reservation(&self) {
        if let Some((reservation, dir)) = self.staging_reservation.lock().take() {
            if let Some(budget) = kaspa_utils::storage_budget::global() {
                budget.unassign_path(&dir);
            }
            drop(reservation);
        }
    }

    /// **The block cache a consensus database is opened with.** `--rocksdb-cache-size` (and the HDD preset's own
    /// figure) when the operator or the preset names one; otherwise, under the default preset, 256 MiB instead of
    /// RocksDB's built-in 32 MB — the PALW chain state's ~57 MB tip row makes a data block no 32 MB cache can keep, so
    /// every point read of a row beside it was a 57 MB disk read (the 2026-10-03 panel starvation,
    /// docs/design/palw/verification/t12-panel-backlog-1003.md §4). Node-local: no consensus rule and no on-disk format reads it.
    fn consensus_cache_budget(&self) -> Option<usize> {
        self.cache_budget
            .or_else(|| matches!(self.rocksdb_preset, RocksDbPreset::Default).then_some(DEFAULT_PRESET_CONSENSUS_BLOCK_CACHE_BYTES))
    }
}

impl ConsensusFactory for Factory {
    fn new_active_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)> {
        assert!(!self.notification_root.is_closed());

        let mut config = self.config.clone();
        let mut is_new_consensus = false;
        use crate::model::stores::gc2_bootstrap::recovery::progress::{Recorder, Stage};
        let mut progress = Recorder::start(&self.db_root_dir, &self.config.params);
        let recovery = self.recovery_import(&mut progress)?;
        let failure = |e: StoreError| kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
            "active generation metadata", &e.to_string());
        progress.stage(Stage::Opening);
        let selected = match &recovery {
            Some(import) => ConsensusEntryType::Existing(import.entry.clone()),
            None => self.management_store.write().select_active_entry(Some(&self.db_root_dir)).map_err(failure)?,
        };
        let entry = match selected {
            ConsensusEntryType::Existing(entry) => {
                config.process_genesis = false;
                entry
            }
            ConsensusEntryType::New(entry) => {
                // Configure to process genesis only if this is a brand new consensus
                config.process_genesis = true;
                is_new_consensus = true;
                entry
            }
        };

        let dir = self.db_root_dir.join(entry.directory_name.clone());
        let open = |create, progress: &mut Recorder<'_>| {
            let build = || kaspa_database::prelude::ConnBuilder::default()
            .with_create_if_missing(create)
            .with_db_path(dir.clone())
            .with_parallelism(self.db_parallelism)
            .with_files_limit(self.fd_budget / 2)
            .with_preset(self.rocksdb_preset)
            .with_wal_dir(self.wal_dir.clone())
            .with_cache_budget(self.consensus_cache_budget())
            .with_storage_bounds(self.consensus_storage_bounds())
            .try_build();
            let result = if crate::model::stores::gc2_bootstrap::recovery::using_pinned_generation(&self.config.params) {
                progress.retry(|_| build())
            } else {
                build()
            };
            result.map_err(|e|kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "active generation open", &e.to_string()))
        };
        let mut db = open(is_new_consensus || recovery.as_ref().is_some_and(|r| r.allow_create), &mut progress)?;
        if let Some(import) = &recovery {
            import.read(self, &db, &mut progress)?;
            progress.stage(Stage::Reopening);
            // Republish only a generation reopened from disk. No staged
            // cache, cursor, or volatile row should stand in for a WAL read.
            drop(db);
            db = open(false, &mut progress)?;
            progress.stage(Stage::CheckingRoots);
            import.reopened(self, &db, &mut progress)?;
        } else if crate::model::stores::gc2_bootstrap::recovery::using_pinned_generation(&self.config.params) {
            progress.stage(Stage::CheckingRoots);
            self.recheck_verified_owner(entry.key, &db, &mut progress)?;
        }
        progress.stage(Stage::CheckingExecution);
        self.track_generation(entry.key, &db);
        Self::register_low_space_flush(&db);

        let session_lock = SessionLock::new();
        let consensus = Arc::new(Consensus::new_with_recovery(
            db.clone(),
            Arc::new(config),
            session_lock.clone(),
            self.notification_root.clone(),
            self.counters.clone(),
            self.tx_script_cache_counters.clone(),
            entry.creation_timestamp,
            self.mining_rules.clone(),
            Some(&mut progress),
        )?);

        self.attach_exec_carrier_reader(&consensus)?;
        if let Some(import) = &recovery {
            import.commit(self, &db, &consensus, &mut progress)?;
        } else if let Some(profile) = self.config.params.isolated_gc2_profile()
            && let Some(generation) = crate::model::stores::gc2_bootstrap::recovery::configured(profile) {
            progress.retry(|_| gc2_execution::check(&consensus))
                .map_err(|e|kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                    "verified GC2 executable state", &e.to_string()))?;
            progress.retry(|_| consensus.virtual_processor.verify_recovery_v1(profile, generation.block(), None, Some(&consensus.pruning_processor)))
                .map_err(|e|kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                    "verified GC2 cold reopen", &e.to_string()))?;
        }

        // We write the new active entry only once the instance was created successfully.
        // This way we can safely avoid processing genesis in future process runs
        if is_new_consensus {
            // kaspa-pq: import the genesis premine UTXO(s) into the new consensus.
            set_initial_utxo_set(&self.config, consensus.clone(), self.config.params.genesis.hash);
            self.management_store.write().save_new_active_consensus(entry).map_err(failure)?;
        }

        #[cfg(test)]
        self.register_retained_fixture_instance_v1(&consensus, false);
        self.management_store.write().set_is_archival_node(self.config.is_archival).map_err(failure)?;
        if recovery.is_none() && !crate::model::stores::gc2_bootstrap::recovery::using_pinned_generation(&self.config.params) {
            self.delete_inactive_consensus_entries();
        }
        progress.stage(Stage::AwaitingRpc);
        Ok((
            ConsensusInstance::new_initializing(session_lock, consensus.clone()),
            Arc::new(Ctl::new(self.management_store.clone(), db, consensus)),
        ))
    }

    fn new_staging_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)> {
        assert!(!self.notification_root.is_closed());

        // G14 storage (IBD lane): the losing generation goes BEFORE new space is reserved or used. A staging DB whose
        // cancel could not remove its directory (or any other non-active entry) would otherwise sit beside the new one
        // until restart — three DBs where the budget holds two. (The capacity lane's staging reservation, when merged,
        // belongs right after this call.)
        self.remove_unused_generations(!self.config.is_archival).map_err(|error| {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "staging consensus generation cleanup",
                &error.to_string(),
            )
        })?;

        // G14 capacity lane: under a storage budget, reserve the staging DB's whole envelope BEFORE
        // anything is created (after reclaiming obsolete data), so the staging DB and the active DB
        // never together exceed the cap. A refusal is a local capacity condition: the IBD flow
        // reports it as such and no peer or chain is condemned for it.
        let reservation = match kaspa_utils::storage_budget::global() {
            Some(budget) => {
                use kaspa_utils::storage_budget::StorageCategory;
                let bytes = budget.config().budgets[StorageCategory::StagingDb.index()];
                match budget.reserve_after_reclaim(StorageCategory::StagingDb, bytes) {
                    Ok(r) => Some(r),
                    Err(refusal) => {
                        warn!("staging consensus not created: {refusal}");
                        return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<
                            kaspa_utils::storage_budget::StorageReservation,
                        >("staging consensus DB storage reservation", &refusal.to_string()));
                    }
                }
            }
            None => None,
        };
        let open_error = |error: &dyn std::fmt::Display| {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "staging consensus database creation",
                &error.to_string(),
            )
        };
        let entry = self.management_store.write().allocate_staging_entry(Some(&self.db_root_dir)).map_err(|e| open_error(&e))?;
        let dir = self.db_root_dir.join(entry.directory_name);
        if let (Some(reservation), Some(budget)) = (reservation, kaspa_utils::storage_budget::global()) {
            budget.assign_path(dir.clone(), kaspa_utils::storage_budget::StorageCategory::StagingDb);
            *self.staging_reservation.lock() = Some((reservation, dir.clone()));
        }
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_db_path(dir)
            .with_parallelism(self.db_parallelism)
            .with_files_limit(self.fd_budget / 2) // active and staging consensuses should have equal budgets
            .with_preset(self.rocksdb_preset)
            .with_wal_dir(self.wal_dir.clone())
            .with_cache_budget(self.consensus_cache_budget())
            .with_storage_bounds(self.consensus_storage_bounds())
            .try_build()
            .map_err(|error| {
                self.delete_staging_entry();
                open_error(&error)
            })?;
        self.track_generation(entry.key, &db);
        Self::register_low_space_flush(&db);

        // A privately armed test fixture was fingerprinted before constructing
        // this Factory. Preserve that exact prepared Config in its staging node;
        // normal production factories still use the unchanged startup gate.
        #[cfg(test)]
        let staging_config = self
            .retained_fixture_staging_config_v1()
            .unwrap_or_else(|| Arc::new(self.config.to_builder().skip_adding_genesis().build()));
        #[cfg(not(test))]
        let staging_config = Arc::new(self.config.to_builder().skip_adding_genesis().build());
        let session_lock = SessionLock::new();
        let consensus = match Consensus::new(
            db.clone(),
            staging_config,
            session_lock.clone(),
            self.notification_root.clone(),
            self.counters.clone(),
            self.tx_script_cache_counters.clone(),
            entry.creation_timestamp,
            self.mining_rules.clone(),
        ).and_then(|consensus| {
            let consensus = Arc::new(consensus);
            // Staging owns no verified UTXO set until its import closes.
            consensus.set_pruning_utxoset_stable_flag(false).map_err(|error|
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Consensus>(
                    "staging import marker", &error.to_string()))?;
            self.attach_exec_carrier_reader(&consensus)?;
            Ok(consensus)
        }) {
            Ok(consensus) => consensus,
            Err(unavailable) => {
                // No staging instance or worker was published. Release its DB
                // handle before the existing cancellation path removes precisely
                // the newly registered staging entry; active consensus is intact.
                drop(db);
                self.delete_staging_entry();
                return Err(unavailable);
            }
        };

        #[cfg(test)]
        self.register_retained_fixture_instance_v1(&consensus, true);
        Ok((
            ConsensusInstance::new_initializing(session_lock, consensus.clone()),
            Arc::new(Ctl::new(self.management_store.clone(), db, consensus)),
        ))
    }

    fn close(&self) {
        debug!("Consensus factory: closing");
        self.notification_root.close();
    }

    fn delete_inactive_consensus_entries(&self) {
        if let Err(error) = self.remove_unused_generations(!self.config.is_archival) {
            warn!("Cannot finish inactive consensus generation cleanup: {error}");
        }
    }

    fn delete_staging_entry(&self) {
        if let Err(error) = self.remove_unused_generations(false) {
            warn!("Cannot finish staging consensus cleanup: {error}");
        }
    }
}

#[cfg(test)]
mod g14_orphan_dir_tests {
    use super::*;

    #[test]
    fn stopped_reader_uses_active_generation_while_staging_exists() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("meta")).build().unwrap();
        assert!(MultiConsensusManagementStore::open_existing(db.clone()).active_consensus_dir_name().is_err());
        let mut writer = MultiConsensusManagementStore::new(db.clone());
        let ConsensusEntryType::New(active) = writer.active_consensus_entry().unwrap() else { panic!("expected empty store") };
        writer.save_new_active_consensus(active.clone()).unwrap();
        let staging = writer.new_staging_consensus_entry().unwrap();
        assert_ne!(active.directory_name, staging.directory_name);
        assert_eq!(MultiConsensusManagementStore::open_existing(db).active_consensus_dir_name().unwrap(), Some(active.directory_name));
    }

    #[test]
    fn initial_allocation_never_adopts_or_reclaims_an_unregistered_generation() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("meta")).build().unwrap();
        let mut store = MultiConsensusManagementStore::open_for_startup(db, temp.path()).unwrap();
        let path = temp.path().join("consensus-001");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("claim"), b"unregistered").unwrap();
        for _ in 0..2 {
            assert!(store.select_active_entry(Some(temp.path())).is_err());
            assert_eq!(store.writer_metadata().unwrap().max_key_used, 0);
        }
        assert_eq!(fs::read(path.join("claim")).unwrap(), b"unregistered");
    }

    #[test]
    fn interrupted_staging_publication_reconciles_only_exact_synced_owners() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("meta")).build().unwrap();
        let mut store = MultiConsensusManagementStore::new(db);
        let ConsensusEntryType::New(active) = store.active_consensus_entry().unwrap() else { panic!("expected empty store") };
        store.save_new_active_consensus(active.clone()).unwrap();
        let stage = store.new_staging_consensus_entry().unwrap();
        let before = store.writer_metadata().unwrap();
        let mut after = before.clone();
        after.current_consensus_key = after.staging_consensus_key.take();
        let failure = || StoreError::LocalResourceUnavailable("ambiguous write".into());
        assert!(matches!(store.resolve_switch(&before, &after, failure()), Err(ActivationError::Refused(_))));
        assert!(store.commit_staging_owner(Some(std::path::Path::new(&active.directory_name))).is_err());
        assert_eq!(store.active_consensus_dir_name().unwrap(), Some(active.directory_name));
        store.commit_staging_owner(Some(std::path::Path::new(&stage.directory_name))).unwrap();
        store.resolve_switch(&before, &after, failure()).unwrap();
        assert!(store.commit_staging_owner(Some(std::path::Path::new(&stage.directory_name))).is_err());
        store.new_staging_consensus_entry().unwrap();
        assert!(matches!(store.resolve_switch(&before, &after, failure()), Err(ActivationError::Indeterminate(_))));
        assert_eq!(store.active_consensus_dir_name().unwrap(), Some(stage.directory_name));
    }

    #[test]
    fn archival_mode_survives_cold_reopen_without_another_metadata_write() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
            MultiConsensusManagementStore::new(db)
        };
        let mut store = open();
        assert!(!store.is_archival_node().unwrap());
        for archival in [true, false, true] {
            store.set_is_archival_node(archival).unwrap();
            drop(store);
            store = open();
            assert_eq!(store.is_archival_node().unwrap(), archival);
        }
    }

    #[test]
    fn staging_removal_is_retryable_across_management_reopen() {
        use kaspa_database::prelude::ConnBuilder;
        const CRASH_FIXTURE: &str = "MISAKA_TEST_STAGING_REMOVAL_CRASH";
        if let Some(path) = std::env::var_os(CRASH_FIXTURE) {
            let path = PathBuf::from(path);
            let db = ConnBuilder::default()
                .with_files_limit(16)
                .with_create_if_missing(false)
                .with_db_path(path.join("management"))
                .build()
                .unwrap();
            let mut store = MultiConsensusManagementStore::new(db);
            let stage = store.staging_consensus_entry().unwrap();
            let dir = path.join("generations").join(stage.directory_name);
            assert_eq!(fs::read(dir.join("fixture")).unwrap(), b"unfinished fixture generation");
            fs::remove_dir_all(dir).unwrap();
            // Exit with management RocksDB still open, between filesystem removal and the batch.
            std::process::exit(42);
        }
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let (tx, _rx) = async_channel::unbounded();
        let open = || {
            let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
            Factory::new(
                db,
                &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS),
                root.clone(),
                1,
                Arc::new(ConsensusNotificationRoot::new(tx.clone())),
                Default::default(),
                Default::default(),
                32,
                Arc::new(MiningRules::default()),
                RocksDbPreset::Default,
                None,
                None,
            )
        };
        let factory = open();
        let mut store = factory.management_store.write();
        let ConsensusEntryType::New(active) = store.active_consensus_entry().unwrap() else { panic!("expected empty store") };
        let active_dir = root.join(&active.directory_name);
        fs::create_dir_all(&active_dir).unwrap();
        fs::write(active_dir.join("claim"), b"pending").unwrap();
        store.save_new_active_consensus(active).unwrap();
        let staging = store.new_staging_consensus_entry().unwrap();
        assert!(store.new_staging_consensus_entry().is_err());
        let path = root.join(&staging.directory_name);
        // A regular file where the staging directory belongs makes removal fail.
        fs::write(&path, b"retain on error").unwrap();
        drop(store);
        assert!(factory.new_staging_consensus().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"retain on error");
        drop(factory);
        let factory = open();
        assert_eq!(factory.management_store.write().staging_consensus_entry().unwrap().key, staging.key);
        drop(factory);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("fixture"), b"unfinished fixture generation").unwrap();
        let test = std::thread::current().name().unwrap().to_owned();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test])
            .env(CRASH_FIXTURE, temp.path())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(42));
        let factory = open();
        factory.delete_inactive_consensus_entries();
        drop(factory);
        let factory = open();
        let mut store = factory.management_store.write();
        assert!(store.staging_consensus_entry().is_none());
        assert!(!store.entries.has(staging.key.into()).unwrap());
        // Reproduce the split metadata left by a crash in the legacy cancellation path.
        let legacy = store.new_staging_consensus_entry().unwrap();
        store.delete_entry(legacy.clone()).unwrap();
        let legacy_dir = root.join(&legacy.directory_name);
        fs::create_dir(&legacy_dir).unwrap();
        drop(store);
        drop(factory);
        let factory = open();
        assert!(factory.remove_unused_generations(false).is_err());
        assert!(legacy_dir.is_dir());
        fs::remove_dir(&legacy_dir).unwrap();
        factory.delete_staging_entry();
        drop(factory);
        let mut factory = open();
        let next = legacy.key + 1;
        let unowned = root.join(format!("consensus-{next:03}"));
        fs::create_dir(&unowned).unwrap();
        fs::write(unowned.join("capture"), b"unknown owner").unwrap();
        assert!(factory.new_staging_consensus().is_err());
        assert_eq!(fs::read(unowned.join("capture")).unwrap(), b"unknown owner");
        assert_eq!(factory.management_store.read().metadata.read().unwrap().max_key_used, legacy.key);
        fs::rename(&unowned, temp.path().join("preserved-capture")).unwrap();
        let wal = temp.path().join("wal");
        fs::write(&wal, b"unavailable WAL mount").unwrap();
        factory.wal_dir = Some(wal.clone());
        assert!(factory.new_staging_consensus().is_err());
        assert_eq!(fs::read(wal).unwrap(), b"unavailable WAL mount");
        drop(factory);
        let factory = open();
        let mut store = factory.management_store.write();
        assert!(store.staging_consensus_entry().is_none());
        assert!(!store.entries.has(next.into()).unwrap());
        drop(store);
        let (instance, ctl) = factory.new_staging_consensus().unwrap();
        assert_eq!(factory.management_store.write().staging_consensus_entry().unwrap().key, next + 1);
        let held = instance.unguarded_session();
        drop((instance, ctl));
        factory.delete_staging_entry();
        assert_eq!(factory.management_store.write().staging_consensus_entry().unwrap().key, next + 1);
        assert!(factory.new_staging_consensus().is_err());
        assert!(factory.db_root_dir.join(format!("consensus-{:03}", next + 1)).is_dir());
        drop(held);
        factory.delete_staging_entry();
        assert!(factory.management_store.write().staging_consensus_entry().is_none());
        assert_eq!(fs::read(active_dir.join("claim")).unwrap(), b"pending");
    }

    #[test]
    fn orphan_collection_respects_the_batch_limit_and_rechecks_registered_owners() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("meta")).build().unwrap();
        let mut store = MultiConsensusManagementStore::new(db);
        for _ in 0..MAX_GENERATION_REMOVALS + 5 {
            let ConsensusEntryType::New(entry) = store.active_consensus_entry().unwrap() else { panic!() };
            fs::create_dir_all(root.join(&entry.directory_name)).unwrap();
        }
        let ConsensusEntryType::New(active) = store.active_consensus_entry().unwrap() else { panic!() };
        let active_dir = root.join(&active.directory_name);
        fs::create_dir_all(&active_dir).unwrap();
        store.save_new_active_consensus(active).unwrap();
        let first = orphan_consensus_dirs(&root, &store).unwrap();
        assert_eq!(first.len(), MAX_GENERATION_REMOVALS);
        for dir in first {
            assert_ne!(dir, active_dir);
            fs::remove_dir(dir).unwrap();
        }
        assert_eq!(orphan_consensus_dirs(&root, &store).unwrap().len(), 5);
        fs::remove_dir(active_dir).unwrap();
        assert!(orphan_consensus_dirs(&root, &store).is_err());
    }

    #[test]
    fn only_unnamed_consensus_dirs_below_the_active_key_are_orphans() {
        use kaspa_database::prelude::{ConnBuilder, DbKey};
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        let (tx, _rx) = async_channel::unbounded();
        let factory = Factory::new(
            db.clone(),
            &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS),
            root.clone(),
            1,
            Arc::new(ConsensusNotificationRoot::new(tx)),
            Default::default(),
            Default::default(),
            32,
            Arc::new(MiningRules::default()),
            RocksDbPreset::Default,
            None,
            None,
        );
        let mut store = factory.management_store.write();
        let ConsensusEntryType::New(first) = store.active_consensus_entry().unwrap() else { panic!("expected empty store") };
        store.save_new_active_consensus(first.clone()).unwrap();
        let second = store.new_staging_consensus_entry().unwrap();
        store.commit_staging_consensus().unwrap();
        store.new_staging_consensus_entry().unwrap();
        store.commit_staging_consensus().unwrap();
        let staging = store.new_staging_consensus_entry().unwrap();
        store.delete_entry(first).unwrap();
        for name in ["consensus-001", "consensus-002", "consensus-003", "consensus-004", "consensus-005", "consensus-01", "other"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join("consensus-000"), b"file").unwrap();
        assert_eq!(orphan_consensus_dirs(&root, &store).unwrap(), vec![root.join("consensus-001")]);
        let entry_key = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), U64Key::from(second.key));
        let old_file = root.join("consensus-001/obsolete");
        let kept_file = root.join("consensus-002/retained");
        fs::write(&old_file, vec![1; 16_384]).unwrap();
        fs::write(&kept_file, b"pending claim").unwrap();
        db.put(entry_key.as_ref(), [0xff]).unwrap();
        drop(store);
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        assert!(old_file.exists());
        assert_eq!(fs::read(&kept_file).unwrap(), b"pending claim");
        let mut store = factory.management_store.write();
        store.entries.write(DirectDbWriter::new(&db), second.key.into(), second).unwrap();
        assert_eq!(orphan_consensus_dirs(&root, &store).unwrap(), vec![root.join("consensus-001")]);
        store.delete_entry(staging.clone()).unwrap();
        drop(store);
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        assert!(old_file.exists());
        factory.management_store.write().entries.write(DirectDbWriter::new(&db), staging.key.into(), staging).unwrap();
        let allocated = kaspa_utils::storage_budget::disk_usage(&old_file);
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), allocated);
        assert!(!root.join("consensus-001").exists());
        assert_eq!(fs::read(kept_file).unwrap(), b"pending claim");
        assert!(root.join("consensus-004").is_dir());
    }
}

#[cfg(test)]
#[path = "factory/retained_source_wire_fixture_v1.rs"]
pub(crate) mod retained_source_wire_fixture_v1;
