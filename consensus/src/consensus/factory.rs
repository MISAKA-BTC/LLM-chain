mod gc2_execution;
mod gc2_recovery;
pub(crate) use gc2_recovery::inspecting_stopped_gc2_owner;
mod startup;
mod mainnet_history;
use super::utxo_set_override::{set_genesis_utxo_commitment_from_config, set_initial_utxo_set};
use super::{Consensus, ctl::Ctl};
use crate::{model::stores::U64Key, pipeline::ProcessingCounters};
use kaspa_consensus_core::{config::Config, mining_rules::MiningRules};
use kaspa_consensus_notify::root::ConsensusNotificationRoot;
use kaspa_consensusmanager::{ActivationError, ConsensusCreationResult, ConsensusFactory, ConsensusInstance, DynConsensusCtl, SessionLock};
use kaspa_core::{debug, time::unix_now, warn};
use kaspa_database::{
    prelude::{
        BatchDbWriter, CachePolicy, CachedDbAccess, CachedDbItem, DB, DbKey, DEFAULT_PRESET_CONSENSUS_BLOCK_CACHE_BYTES,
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
    // Only the initialized Factory and its controllers are bound. An
    // independent startup must still be able to append an approved cut.
    release_history: Option<mainnet_history::ReleaseHistory>,
}

impl MultiConsensusMetadata {
    fn recovery_owns_generation(&self) -> bool {
        [gc2_recovery::PENDING, gc2_recovery::VERIFIED, gc2_recovery::CHECKING, gc2_recovery::RETIRING, gc2_recovery::DISCARD, gc2_recovery::ARCHIVE]
            .iter()
            .any(|name| self.props.contains_key(*name))
    }
}

impl MultiConsensusManagementStore {
    // RocksDB excludes a second process, but independent stores and factories
    // can share an Arc<DB>. Serialize read/validate/write across all of them.
    // Stripes bound the lock table. Take any outer management_store lock first.
    fn generation_lock(&self) -> &'static parking_lot::ReentrantMutex<()> {
        static LOCKS: [parking_lot::ReentrantMutex<()>; 64] = [const { parking_lot::ReentrantMutex::new(()) }; 64];
        &LOCKS[(Arc::as_ptr(&self.db) as usize >> 4) % LOCKS.len()]
    }

    fn generation_guard(&self) -> parking_lot::ReentrantMutexGuard<'static, ()> {
        self.generation_lock().lock()
    }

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
        let _generation = store.generation_guard();
        if store.disk_metadata()?.is_none() {
            if store.entries.iterator().next().is_some() {
                return Err(StoreError::DataInconsistency("missing metadata for registered generations".into()));
            }
            if let Some(root) = root {
                Self::check_empty_root(root)?;
            }
            store.persist_metadata(&MultiConsensusMetadata::default())?;
        }
        Ok(store)
    }

    fn check_empty_root(root: &std::path::Path) -> StoreResult<()> {
        let unavailable = |error: std::io::Error| StoreError::LocalResourceUnavailable(error.to_string());
        match fs::read_dir(root) {
            Ok(entries) => {
                for entry in entries {
                    if entry.map_err(unavailable)?.file_name().to_string_lossy().starts_with("consensus-") {
                        return Err(StoreError::DataInconsistency("existing consensus directory without a registered active generation".into()));
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(unavailable(error)),
        }
        Ok(())
    }

    /// Read an existing management database without initializing missing metadata.
    pub fn open_existing(db: Arc<DB>) -> Self {
        Self {
            db: db.clone(),
            entries: CachedDbAccess::new(db.clone(), CachePolicy::Empty, DatabaseStorePrefixes::ConsensusEntries.into()),
            metadata: CachedDbItem::new(db, DatabaseStorePrefixes::MultiConsensusMetadata.into()),
            release_history: None,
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
        if let Some(history) = &self.release_history {
            history.check(&meta)?;
        }
        Ok(Some((meta, raw)))
    }

    fn writer_metadata(&self) -> StoreResult<MultiConsensusMetadata> {
        let _generation = self.generation_guard();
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
        if let Some(history) = &self.release_history {
            history.check(metadata)?;
        }
        let mut batch = WriteBatch::default();
        self.metadata.stage_write(BatchDbWriter::new(&mut batch), metadata)?;
        self.write_generation_batch(batch)
    }

    fn checked_entry(&self, key: u64) -> StoreResult<ConsensusEntry> {
        let db_key = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), key.to_le_bytes());
        let raw = self.db.get_pinned(db_key.as_ref())?.ok_or_else(|| {
            StoreError::DataInconsistency(format!("missing consensus generation {key}"))
        })?;
        Self::decode_entry(key, &raw)
    }

    fn decode_entry(key: u64, raw: &[u8]) -> StoreResult<ConsensusEntry> {
        use bincode::Options;
        let directory = format!("consensus-{key:03}");
        // Frozen entry: u64 key, fixed-width string length, name, u64 timestamp.
        if key == 0 || raw.len() != 3 * std::mem::size_of::<u64>() + directory.len() {
            return Err(StoreError::DataInconsistency("invalid consensus generation row".into()));
        }
        let entry: ConsensusEntry = bincode::DefaultOptions::new().with_fixint_encoding()
            .with_limit(raw.len() as u64).reject_trailing_bytes().deserialize(raw)?;
        if entry.key != key || entry.directory_name != directory {
            return Err(StoreError::DataInconsistency("consensus directory differs from its management key".into()));
        }
        Ok(entry)
    }

    // Validate the entire inventory in constant auxiliary space, including
    // inactive rows that cleanup might otherwise interpret as deletion rights.
    fn visit_entries(&self, metadata: &MultiConsensusMetadata, mut visit: impl FnMut(u64)) -> StoreResult<()> {
        let prefix: Vec<u8> = DatabaseStorePrefixes::ConsensusEntries.into();
        for row in self.db.iterator(rocksdb::IteratorMode::From(&prefix, rocksdb::Direction::Forward)) {
            let (key, raw) = row?;
            let Some(suffix) = key.strip_prefix(prefix.as_slice()) else { break };
            let key = u64::from_le_bytes(suffix.try_into().map_err(|_| {
                StoreError::DataInconsistency("invalid consensus generation key".into())
            })?);
            if key > metadata.max_key_used {
                return Err(StoreError::DataInconsistency("generation exceeds management high water mark".into()));
            }
            Self::decode_entry(key, &raw)?;
            visit(key);
        }
        Ok(())
    }

    fn validate_inventory(&self, metadata: &MultiConsensusMetadata) -> StoreResult<()> {
        self.validate_inventory_for_open(metadata, false)
    }

    fn validate_inventory_for_open(&self, metadata: &MultiConsensusMetadata, allow_split_cancel: bool) -> StoreResult<()> {
        let mut active_seen = false;
        let mut staging_seen = false;
        let mut non_staging_seen = false;
        self.visit_entries(metadata, |key| {
            active_seen |= metadata.current_consensus_key == Some(key);
            staging_seen |= metadata.staging_consensus_key == Some(key);
            non_staging_seen |= metadata.staging_consensus_key != Some(key);
        })?;
        // An initial GC2 import may own a single stage before there is a
        // current generation. It cannot legitimize unrelated inactive rows.
        if !active_seen && (metadata.current_consensus_key.is_some() || non_staging_seen) {
            return Err(StoreError::DataInconsistency("missing active generation for consensus inventory".into()));
        }
        if let Some(staging) = metadata.staging_consensus_key {
            if staging != metadata.max_key_used {
                return Err(StoreError::DataInconsistency("staging owner differs from management high water mark".into()));
            }
            // A v11 handle can still encounter the pre-atomic cancellation
            // ordering. Only cleanup may resolve an absent row after checking
            // the directory. Never allow this exception while upgrading.
            if !staging_seen && !(allow_split_cancel && !metadata.recovery_owns_generation()) {
                return Err(StoreError::DataInconsistency("missing staging generation".into()));
            }
        }
        Ok(())
    }

    fn current_metadata(&self) -> StoreResult<MultiConsensusMetadata> {
        self.disk_metadata()?.map(|(metadata, _)| metadata)
            .ok_or_else(|| StoreError::DataInconsistency("missing management record".into()))
    }

    fn readable_metadata(&self) -> StoreResult<MultiConsensusMetadata> {
        let metadata = self.current_metadata()?;
        if !matches!(metadata.version, UNTAGGED_UTXO_STATE_DB_VERSION | PRE_GC2_HEADER_DB_VERSION
            | PRE_GC2_COMPACTION_DB_VERSION | LATEST_DB_VERSION)
        {
            return Err(StoreError::DataInconsistency(format!("unsupported database version {}", metadata.version)));
        }
        Ok(metadata)
    }

    /// The directory name of the active consensus, if one exists. None otherwise
    pub fn active_consensus_dir_name(&self) -> StoreResult<Option<String>> {
        let _generation = self.generation_guard();
        let metadata = self.readable_metadata()?;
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
        let _generation = self.generation_guard();
        let mut metadata = self.writer_metadata()?;
        if metadata.props.contains_key(gc2_recovery::PENDING) || metadata.props.contains_key(gc2_recovery::CHECKING) {
            return Err(StoreError::LocalResourceUnavailable("GC2 recovery owns the pending generation".into()));
        }
        match metadata.current_consensus_key {
            Some(key) => {
                let entry = self.checked_entry(key)?;
                if let Some(root) = root {
                    let stat = fs::symlink_metadata(root.join(&entry.directory_name))
                        .map_err(|error| StoreError::LocalResourceUnavailable(error.to_string()))?;
                    if !stat.is_dir() {
                        return Err(StoreError::DataInconsistency("invalid active consensus directory".into()));
                    }
                    if let Some(staging) = metadata.staging_consensus_key
                        && !self.entries.has(staging.into())?
                    {
                        // In a split cancellation only an absent directory permits
                        // clearing the old pointer. A present copy needs inspection.
                        if metadata.recovery_owns_generation() || staging != metadata.max_key_used {
                            return Err(StoreError::DataInconsistency("ambiguous staging cancellation".into()));
                        }
                        Self::check_unallocated(Some(root), &ConsensusEntry::from_key(staging))?;
                        self.finish_generation_removal(staging, metadata)?;
                    }
                }
                Ok(ConsensusEntryType::Existing(entry))
            }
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

    pub fn try_staging_consensus_entry(&self) -> StoreResult<Option<ConsensusEntry>> {
        let _generation = self.generation_guard();
        self.readable_metadata()?.staging_consensus_key.map(|key| self.checked_entry(key)).transpose()
    }

    pub fn staging_consensus_entry(&mut self) -> Option<ConsensusEntry> {
        self.try_staging_consensus_entry().expect("cannot identify staging consensus owner")
    }

    pub fn save_new_active_consensus(&mut self, entry: ConsensusEntry) -> StoreResult<()> {
        let _generation = self.generation_guard();
        let mut current = self.writer_metadata()?;
        if current.recovery_owns_generation() {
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
        let _generation = self.generation_guard();
        let mut metadata = self.writer_metadata()?;
        if metadata.recovery_owns_generation() {
            return Err(StoreError::LocalResourceUnavailable("cannot replace a GC2 adoption with a peer generation".into()));
        }
        if metadata.staging_consensus_key.is_some() {
            return Err(StoreError::DataInconsistency("previous staging consensus still registered".into()));
        }
        let active = metadata.current_consensus_key.ok_or_else(|| StoreError::DataInconsistency("missing active consensus owner".into()))?;
        self.checked_entry(active)?;
        let new_key = metadata
            .max_key_used
            .checked_add(1)
            .ok_or_else(|| StoreError::DataInconsistency("consensus generation keys exhausted".into()))?;
        let new_entry = ConsensusEntry::from_key(new_key);
        if self.entries.has(new_key.into())? {
            return Err(StoreError::KeyAlreadyExists(format!("{new_key}")));
        }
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

    fn commit_staging_owner(&mut self, directory: Option<&std::path::Path>) -> Result<(), ActivationError> {
        let _generation = self.generation_guard();
        use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
        let before = self.writer_metadata().map_err(completed)?;
        if before.recovery_owns_generation() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "GC2 recovery owns generation publication").into());
        }
        let key = before.staging_consensus_key.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "missing staging owner"))?;
        let entry = self.checked_entry(key).map_err(completed)?;
        let active = before.current_consensus_key.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "missing active owner"))?;
        self.checked_entry(active).map_err(completed)?;
        if key != before.max_key_used || directory.is_some_and(|path| !path.ends_with(&entry.directory_name)) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "staging consensus owner changed").into());
        }
        let mut after = before.clone();
        after.current_consensus_key = after.staging_consensus_key.take();
        // Publish retirement in the same synced image as the switch. A
        // missing live identity is never reconstructed from the directory.
        let generations = Generations::shared(&self.db);
        let live = generations.live.lock();
        if let Some(owner) = live.get(&active).filter(|o| o.strong_count() != 0)
            && let Some(id) = owner.identity.as_deref()
        {
            let prior = self.checked_entry(active).map_err(completed)?;
            let permit = retirement_key(active);
            if active >= key || after.props.contains_key(&permit) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid prior generation retirement").into());
            }
            after.props.insert(permit, retirement_record(&prior, key, id));
        }
        drop(live);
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
        let _generation = self.generation_guard();
        let mut owner = self.writer_metadata()?;
        if owner.recovery_owns_generation() {
            return Err(StoreError::LocalResourceUnavailable("GC2 recovery owns the pending generation".into()));
        }
        let Some(key) = owner.staging_consensus_key else { return Ok(()) };
        self.checked_entry(key)?;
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
        let removed_permit = metadata.props.remove(&retirement_key(key)).is_some();
        if retirement.is_some() {
            metadata.props.remove(gc2_recovery::RETIRING);
            self.metadata.stage_write(BatchDbWriter::new(&mut batch), &metadata)?;
        } else if metadata.staging_consensus_key == Some(key) {
            metadata.staging_consensus_key = None;
            self.metadata.stage_write(BatchDbWriter::new(&mut batch), &metadata)?;
        } else if removed_permit {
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
        let _generation = self.generation_guard();
        Ok(self.disk_metadata()?.is_some_and(|(data, _)| data.is_archival_node))
    }

    pub fn set_is_archival_node(&mut self, is_archival_node: bool) -> StoreResult<()> {
        let _generation = self.generation_guard();
        let mut metadata = self.writer_metadata()?;
        if metadata.is_archival_node != is_archival_node {
            metadata.is_archival_node = is_archival_node;
            self.persist_metadata(&metadata)?;
        }
        Ok(())
    }

    /// Returns the current version of this database
    pub fn version(&self) -> StoreResult<u32> {
        let _generation = self.generation_guard();
        Ok(self.current_metadata()?.version)
    }

    /// A reset is a separate operator request, never an upgrade fallback.
    /// Do not mutate metadata or resume an in-flight GC2 transfer in preflight.
    pub fn check_explicit_reset(&self) -> StoreResult<()> {
        let _generation = self.generation_guard();
        let metadata = self.readable_metadata()?;
        if metadata.recovery_owns_generation() {
            return Err(StoreError::LocalResourceUnavailable("GC2 recovery owns the database".into()));
        }
        self.validate_inventory(&metadata)
    }

    /// Establish the durable writer format before opening a consensus instance.
    /// Returns true only for a supported metadata-only v8/v9/v10 -> v11 upgrade.
    /// No consensus generation, UTXO state, entry or property is rewritten.
    pub fn prepare_writable_version(&mut self) -> StoreResult<bool> {
        let _generation = self.generation_guard();
        // A previous failed synchronous write must not leave a speculative
        // cached version that allows a retry to start tagged-state writes.
        self.metadata.invalidate_cache();
        let (metadata, mut raw) = self.disk_metadata()?
            .ok_or_else(|| StoreError::DataInconsistency("missing management record".into()))?;
        match metadata.version {
            LATEST_DB_VERSION => {
                self.validate_inventory_for_open(&metadata, true)?;
                // This also persists newly initialized metadata and covers a
                // retry after an ambiguous write failure in the same process.
                self.sync_metadata()?;
                Ok(false)
            }
            UNTAGGED_UTXO_STATE_DB_VERSION | PRE_GC2_HEADER_DB_VERSION | PRE_GC2_COMPACTION_DB_VERSION => {
                self.validate_inventory(&metadata)?;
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
        let _generation = self.generation_guard();
        match self.disk_metadata()? {
            Some((data, _)) if data.version > LATEST_DB_VERSION => Err(StoreError::DataInconsistency(format!(
                "database version {} is newer than supported version {LATEST_DB_VERSION}; refusing downgrade",
                data.version
            ))),
            Some((data, _)) => Ok(data.version != LATEST_DB_VERSION),
            None => Ok(false),
        }
    }
}

// Retain at most one small batch of paths/keys even for a legacy archive
// with many generations. A later pass starts with the remaining inventory.
const MAX_GENERATION_REMOVALS: usize = 16;

/// Publication moves the active key forward, leaving the previous row
/// registered until cleanup has finished removing its directory. An unknown
/// directory, even below the current key, conveys no ownership.
fn retired_consensus_keys(
    root: &std::path::Path,
    store: &MultiConsensusManagementStore,
    metadata: &MultiConsensusMetadata,
) -> Result<Vec<u64>, Box<dyn Error>> {
    if metadata.recovery_owns_generation() {
        return Ok(vec![]);
    }
    let Some(active) = metadata.current_consensus_key else { return Ok(vec![]) };
    store.validate_inventory(metadata)?;
    store.check_registered_directories(root)?;
    if !fs::symlink_metadata(root.join(format!("consensus-{active:03}")))?.is_dir() {
        return Err("active consensus directory unavailable".into());
    }
    let mut keys = Vec::new();
    store.visit_entries(metadata, |key| {
        if key < active && metadata.staging_consensus_key != Some(key)
            && metadata.props.contains_key(&retirement_key(key)) && keys.len() < MAX_GENERATION_REMOVALS
        {
            keys.push(key);
        }
    })?;
    Ok(keys)
}

// Ordinary retirement is distinct from GC2's pinned recovery journal.
// Only a successful staging switch can issue a permit. Legacy inactive
// rows and unregistered directories have no such authority.
fn retirement_key(key: u64) -> Vec<u8> {
    let mut name = b"consensus/retired/v1/".to_vec();
    name.extend_from_slice(&key.to_le_bytes());
    name
}

fn retirement_record(entry: &ConsensusEntry, successor: u64, identity: &[u8]) -> Vec<u8> {
    let mut record = successor.to_le_bytes().to_vec();
    record.extend_from_slice(&entry.creation_timestamp.to_le_bytes());
    record.extend_from_slice(identity);
    record
}

fn retired_identity<'a>(meta: &'a MultiConsensusMetadata, entry: &ConsensusEntry) -> StoreResult<&'a [u8]> {
    let bad = || StoreError::DataInconsistency("unconfirmed consensus generation retirement".into());
    let active = meta.current_consensus_key.ok_or_else(bad)?;
    let record = meta.props.get(&retirement_key(entry.key)).ok_or_else(bad)?;
    if !(17..=144).contains(&record.len()) || meta.recovery_owns_generation()
        || meta.staging_consensus_key == Some(entry.key) {
        return Err(bad());
    }
    let successor = u64::from_le_bytes(record[..8].try_into().map_err(|_| bad())?);
    if entry.key >= successor || successor > active || record[8..16] != entry.creation_timestamp.to_le_bytes() {
        return Err(bad());
    }
    Ok(&record[16..])
}

struct LiveGeneration {
    lifetime: std::sync::Weak<()>,
    identity: Option<Vec<u8>>,
}

impl LiveGeneration {
    fn new(db: &DB) -> Self {
        Self {
            lifetime: db.open_lifetime(),
            identity: db.get_db_identity().ok().filter(|id| (1..=128).contains(&id.len())),
        }
    }

    fn strong_count(&self) -> usize {
        self.lifetime.strong_count()
    }
}

// A controller can outlive its Factory. Keep only weak DB close markers,
// including through a cold reopen of the management handle in this process.
#[derive(Default)]
struct Generations {
    opening: parking_lot::ReentrantMutex<()>,
    live: parking_lot::Mutex<std::collections::BTreeMap<u64, LiveGeneration>>,
}

impl Generations {
    fn shared(db: &DB) -> Arc<Self> {
        use std::sync::LazyLock;
        static REGISTRY: LazyLock<parking_lot::Mutex<HashMap<PathBuf, Arc<Generations>>>> = LazyLock::new(Default::default);
        let path = fs::canonicalize(db.path()).unwrap_or_else(|_| db.path().to_path_buf());
        let mut registry = REGISTRY.lock();
        registry.retain(|_, generations| {
            Arc::strong_count(generations) > 1 || generations.live.lock().values().any(|marker| marker.strong_count() != 0)
        });
        registry.entry(path).or_default().clone()
    }

    // Do not block a second factory across opening/retry waits. Nested cleanup
    // by the opening thread is allowed, with management locks taken afterwards.
    fn begin_open(&self) -> ConsensusCreationResult<parking_lot::ReentrantMutexGuard<'_, ()>> {
        self.opening.try_lock().ok_or_else(|| {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "consensus generation open", "another generation is opening or retiring",
            )
        })
    }
}

pub struct Factory {
    // Expose only the cold-validated active instance to the explicit private
    // constructor. A staging instance never populates this slot.
    #[cfg(feature = "private-integration-config")]
    private_startup_owner: parking_lot::Mutex<std::sync::Weak<Consensus>>,
    generations: Arc<Generations>,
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
        Self::try_new(
            management_db, config, db_root_dir, db_parallelism, notification_root, counters,
            tx_script_cache_counters, fd_budget, mining_rules, rocksdb_preset, wal_dir, cache_budget,
        ).expect("cannot validate consensus startup or prepare database writer")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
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
    ) -> StoreResult<Self> {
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
    ) -> StoreResult<Self> {
        assert!(fd_budget > 0, "fd_budget has to be positive");
        config.process_genesis = false;
        let generations = Generations::shared(&management_db);
        let _opening = generations.opening.try_lock()
            .ok_or_else(|| StoreError::LocalResourceUnavailable("generation open in progress".into()))?;
        let mut management_store = MultiConsensusManagementStore::open_for_startup(management_db, &db_root_dir)?;
        if management_store.prepare_writable_for_startup(&db_root_dir, &config, wal_dir.as_deref(), |_| Ok(()))? {
            kaspa_core::info!("Consensus management metadata upgraded to v{LATEST_DB_VERSION}. Retain the stopped pre-upgrade backup and the latest independent signature and exposure journals.");
        }
        management_store.bind_release_history(&config)?;
        drop(_opening);
        let management_store = Arc::new(RwLock::new(management_store));
        Ok(Self {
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
            #[cfg(feature = "private-integration-config")]
            private_startup_owner: parking_lot::Mutex::new(std::sync::Weak::new()),
            staging_reservation: parking_lot::Mutex::new(None),
            generations,
            #[cfg(test)]
            retained_fixture_clock_v1: None,
        })
        // The active open owns mode publication and inactive cleanup. A
        // completed version write alone does not validate the active DB.
    }

    #[cfg(feature = "private-integration-config")]
    pub fn take_private_startup_owner(&self) -> Option<super::isolated_owner::producer::ColdOwner> {
        std::mem::take(&mut *self.private_startup_owner.lock()).upgrade().map(super::isolated_owner::producer::ColdOwner)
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

    /// Capacity callbacks can run during an open or reservation. Do not
    /// recurse into cleanup, wait on another owner, or cancel a pending stage.
    pub fn reclaim_obsolete_consensus_dirs(&self) -> u64 {
        if self.config.is_archival || self.generations.opening.is_owned_by_current_thread() {
            return 0;
        }
        let Some(_opening) = self.generations.opening.try_lock() else { return 0 };
        let Some(mut store) = self.management_store.try_write() else { return 0 };
        let lock = store.generation_lock();
        if lock.is_owned_by_current_thread() {
            return 0;
        }
        let Some(_generation) = lock.try_lock() else { return 0 };
        let mut freed = 0u64;
        let result = (|| -> Result<(), Box<dyn Error>> {
            let mut metadata = store.writer_metadata()?;
            if metadata.is_archival_node {
                return Ok(());
            }
            for key in retired_consensus_keys(&self.db_root_dir, &store, &metadata)? {
                if self.generation_in_use(key) {
                    continue;
                }
                let current = store.writer_metadata()?;
                if current != metadata {
                    return Err("consensus ownership changed during reclamation".into());
                }
                freed = freed.saturating_add(self.remove_registered_directory(&mut store, key, current, true)?);
                metadata.props.remove(&retirement_key(key));
            }
            Ok(())
        })();
        if let Err(error) = result {
            warn!("[storage] holding obsolete consensus generations: {error}");
        }
        freed
    }

    fn generation_in_use(&self, key: u64) -> bool {
        self.generations.live.lock().get(&key).is_some_and(|lifetime| lifetime.strong_count() != 0)
    }

    // Both paths hold the shared open and generation locks. Keep the ownership
    // row through parent sync so a crash or a failed removal can be retried
    // without treating arbitrary unregistered directories as disposable.
    fn remove_registered_directory(
        &self,
        store: &mut MultiConsensusManagementStore,
        key: u64,
        current: MultiConsensusMetadata,
        measure: bool,
    ) -> Result<u64, Box<dyn Error>> {
        if current.recovery_owns_generation() || current.current_consensus_key == Some(key) || self.generation_in_use(key) {
            return Err(format!("consensus generation {key} is still owned").into());
        }
        let entry = store.checked_entry(key)?;
        let dir = self.db_root_dir.join(&entry.directory_name);
        let bytes = if current.staging_consensus_key == Some(key) {
            // Only explicit stage cancellation may take this path.
            if measure {
                return Err("capacity cannot cancel a staging generation".into());
            }
            match fs::symlink_metadata(&dir) {
                Ok(stat) if stat.is_dir() => fs::remove_dir_all(&dir)?,
                Ok(_) => return Err(format!("invalid generation directory {}", dir.display()).into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
            #[cfg(unix)]
            fs::File::open(&self.db_root_dir)?.sync_all()?;
            0
        } else {
            let identity = retired_identity(&current, &entry)?;
            let allocated = if measure { kaspa_utils::storage_budget::disk_usage(&dir) } else { 0 };
            gc2_recovery::discard_retired(&self.db_root_dir, &entry, identity, self.wal_dir.as_deref())?;
            allocated
        };
        store.finish_generation_removal(key, current)?;
        Ok(bytes)
    }

    fn track_generation(&self, key: u64, db: &kaspa_database::prelude::DB) {
        let mut generations = self.generations.live.lock();
        generations.retain(|_, lifetime| lifetime.strong_count() != 0);
        generations.insert(key, LiveGeneration::new(db));
    }

    /// Inventory the management DB before touching a generation. A failed removal
    /// retains its row (and staging reservation) so the same cleanup can be retried.
    fn remove_unused_generations(&self, include_inactive: bool) -> Result<(), Box<dyn Error>> {
        self.cleanup_generations(include_inactive, false)
    }

    fn cleanup_generations(&self, include_inactive: bool, preserve_staging: bool) -> Result<(), Box<dyn Error>> {
        let _opening = self.generations.opening.try_lock().ok_or("generation open in progress")?;
        let mut store = self.management_store.write();
        let _generation = store.generation_guard();
        let metadata = store.writer_metadata()?;
        if metadata.recovery_owns_generation() {
            // Only the recovery journal may remove its named generation.
            return Ok(());
        }
        let mut keys = Vec::new();
        let mut remaining = false;
        let mut active_seen = false;
        let mut staging_seen = false;
        store.visit_entries(&metadata, |key| {
            if metadata.current_consensus_key == Some(key) {
                active_seen = true;
                return;
            }
            let staging = metadata.staging_consensus_key == Some(key);
            staging_seen |= staging;
            if staging || (include_inactive && metadata.props.contains_key(&retirement_key(key))) {
                if keys.len() == MAX_GENERATION_REMOVALS {
                    remaining = true;
                } else {
                    keys.push(key);
                }
            }
        })?;
        if preserve_staging && metadata.staging_consensus_key.is_some() {
            // Reopening the active generation is not a cancellation decision.
            // Only explicit replacement/cancellation may reclaim the old stage.
            store.validate_inventory(&metadata)?;
            return Ok(());
        }
        let Some(active) = metadata.current_consensus_key else {
            if metadata.staging_consensus_key.is_none() && store.entries.iterator().next().is_none() {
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
            let current = store.writer_metadata()?;
            self.remove_registered_directory(&mut store, key, current, false)?;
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
        let _opening = self.generations.begin_open()?;
        assert!(!self.notification_root.is_closed());

        let mut config = self.config.clone();
        let mut is_new_consensus = false;
        use crate::model::stores::gc2_bootstrap::recovery::progress::{Recorder, Stage};
        let mut progress = Recorder::start(&self.db_root_dir, &self.config.params);
        let failure = |progress: &mut Recorder<'_>, e: StoreError| {
            let cause = crate::model::stores::gc2_bootstrap::recovery::availability::completed(e);
            progress.note_error(&cause);
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "active generation metadata", &cause.to_string())
        };
        self.management_store.read().require_history(&config, None).map_err(|e| failure(&mut progress, e))?;
        if config.params.isolated_gc2_profile().is_some_and(|p| p.isolated_prefix_end().is_some()) {
            self.management_store.read().readable_metadata()
                .and_then(|meta| meta.check_prefix_inventory(&config, self.wal_dir.as_deref()))
                .map_err(|e| failure(&mut progress, e))?;
        }
        let recovery = self.recovery_import(&mut progress)?;
        progress.stage(Stage::Opening);
        let selected = match &recovery {
            Some(import) => ConsensusEntryType::Existing(import.entry.clone()),
            None => self.management_store.write().select_active_entry(Some(&self.db_root_dir)).map_err(|e| failure(&mut progress, e))?,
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
            result.map_err(|e| {
                progress.note_error(&e);
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                    "active generation open", &e.to_string())
            })
        };
        let mut db = open(is_new_consensus || recovery.as_ref().is_some_and(|r| r.allow_create), &mut progress)?;
        let mut reopened = None;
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
            reopened = Some(self.recheck_verified_owner(entry.key, &db, &mut progress)?);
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

        self.management_store.read().require_history(&self.config, Some(&db)).map_err(|e| failure(&mut progress, e))?;
        self.attach_exec_carrier_reader(&consensus)?;
        if let Some(import) = &recovery {
            import.commit(self, &db, &consensus, &mut progress)?;
        } else if let Some(profile) = self.config.params.isolated_gc2_profile()
            && let Some(generation) = crate::model::stores::gc2_bootstrap::recovery::configured(profile) {
            let reopen = reopened.as_ref().ok_or_else(|| kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "verified GC2 cold reopen", "no matching verified owner"))?;
            progress.retry(|_| gc2_execution::check(&consensus))
                .map_err(|e|kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                    "verified GC2 executable state", &e.to_string()))?;
            progress.stage(Stage::CheckingHistory);
            progress.retry(|_| consensus.virtual_processor.verify_recovery_v1(profile, generation.block(), reopen.archive_heads, Some(&consensus.pruning_processor))
                .map_err(crate::model::stores::gc2_bootstrap::recovery::availability::completed_io))
                .map_err(|e|kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                    "verified GC2 cold reopen", &e.to_string()))?;
            self.finish_recovery_handoff(entry.key, &db, &consensus, &generation, reopen, &mut progress)?;
        }

        // No worker or ordinary startup callback inherits cold inspection.
        drop(reopened);

        // We write the new active entry only once the instance was created successfully.
        // This way we can safely avoid processing genesis in future process runs
        if is_new_consensus {
            // kaspa-pq: import the genesis premine UTXO(s) into the new consensus.
            set_initial_utxo_set(&self.config, consensus.clone(), self.config.params.genesis.hash);
            self.management_store.write().save_new_active_consensus(entry).map_err(|e| failure(&mut progress, e))?;
        }

        #[cfg(test)]
        self.register_retained_fixture_instance_v1(&consensus, false);
        self.management_store.write().set_is_archival_node(self.config.is_archival).map_err(|e| failure(&mut progress, e))?;
        if recovery.is_none() && !crate::model::stores::gc2_bootstrap::recovery::using_pinned_generation(&self.config.params) {
            if let Err(error) = self.cleanup_generations(!self.config.is_archival, true) {
                warn!("Cannot finish inactive consensus generation cleanup: {error}");
            }
        }
        #[cfg(feature = "private-integration-config")]
        {
            *self.private_startup_owner.lock() = Arc::downgrade(&consensus);
        }
        progress.stage(Stage::AwaitingRpc);
        Ok((
            ConsensusInstance::new_initializing(session_lock, consensus.clone()),
            Arc::new(Ctl::new(self.management_store.clone(), db, consensus)),
        ))
    }

    fn new_staging_consensus(&self) -> ConsensusCreationResult<(ConsensusInstance, DynConsensusCtl)> {
        let _opening = self.generations.begin_open()?;
        assert!(!self.notification_root.is_closed());

        if self.config.params.isolated_gc2_profile().is_some_and(|p| p.isolated_prefix_end().is_some()) {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<ConsensusEntry>(
                "isolated P2 predecessor", "staging consensus is unavailable while replaying an archival prefix",
            ));
        }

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
    fn generation_open_and_live_owner_fences_survive_factory_and_management_reopen() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        let db = open();
        let first = Generations::shared(&db);
        let second = Generations::shared(&db);
        let opening = first.begin_open().unwrap();
        assert!(std::thread::spawn(move || second.begin_open().is_err()).join().unwrap());
        drop(opening);
        let held = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("held")).build().unwrap();
        first.live.lock().insert(2, LiveGeneration::new(&held));
        drop((first, db));
        let db = open();
        let reopened = Generations::shared(&db);
        assert_ne!(reopened.live.lock().get(&2).unwrap().strong_count(), 0);
        drop(held);
        assert_eq!(reopened.live.lock().get(&2).unwrap().strong_count(), 0);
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
        {
            use crate::model::stores::headers::{DbHeadersStore, HeaderStore};
            let db = ConnBuilder::default().with_files_limit(16).with_db_path(active_dir.clone()).build().unwrap();
            let headers = DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty);
            let genesis = &factory.config.genesis;
            headers.insert(genesis.hash, Arc::new(genesis.into()), 0).unwrap();
            db.flush_wal(true).unwrap();
        }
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
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"retain on error");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("fixture"), b"unfinished fixture generation").unwrap();
        let factory = open();
        factory.cleanup_generations(true, true).unwrap();
        assert_eq!(factory.management_store.read().try_staging_consensus_entry().unwrap().unwrap().key, staging.key);
        assert_eq!(fs::read(path.join("fixture")).unwrap(), b"unfinished fixture generation");
        drop(factory);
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
        assert!(factory.remove_unused_generations(false).is_err());
        drop(factory);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open())).is_err());
        assert!(legacy_dir.is_dir());
        fs::remove_dir(&legacy_dir).unwrap();
        let factory = open();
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

    pub(super) fn cleanup_factory(temp: &std::path::Path) -> Factory {
        use kaspa_database::prelude::ConnBuilder;
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.join("management")).build().unwrap();
        let (tx, _rx) = async_channel::unbounded();
        Factory::new(
            db, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS),
            temp.join("generations"), 1, Arc::new(ConsensusNotificationRoot::new(tx)),
            Default::default(), Default::default(), 32, Arc::new(MiningRules::default()),
            RocksDbPreset::Default, None, None,
        )
    }

    #[test]
    fn retired_collection_respects_the_batch_limit_and_rechecks_registered_owners() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let factory = cleanup_factory(temp.path());
        let root = &factory.db_root_dir;
        let mut store = factory.management_store.write();
        let ConsensusEntryType::New(mut active) = store.active_consensus_entry().unwrap() else { panic!() };
        store.save_new_active_consensus(active.clone()).unwrap();
        // Simulate completed directory removals with the final metadata batch
        // still pending. An unrelated directory has no permit.
        for _ in 0..MAX_GENERATION_REMOVALS + 5 {
            let next = store.new_staging_consensus_entry().unwrap();
            store.commit_staging_consensus().unwrap();
            let mut meta = store.writer_metadata().unwrap();
            meta.props.insert(retirement_key(active.key), retirement_record(&active, next.key, b"fixture"));
            store.persist_metadata(&meta).unwrap();
            active = next;
        }
        let active_dir = root.join(&active.directory_name);
        fs::create_dir_all(&active_dir).unwrap();
        drop(store);
        // The capacity callback also advances its expected inventory after
        // each durable batch, including cases with no remaining bytes.
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        assert_eq!(factory.management_store.read().current_metadata().unwrap().props.len(), 5);
        fs::remove_dir(&active_dir).unwrap();
        assert!(factory.remove_unused_generations(true).is_err());
        assert_eq!(factory.management_store.read().current_metadata().unwrap().props.len(), 5);
        fs::create_dir(&active_dir).unwrap();
        factory.remove_unused_generations(true).unwrap();
        assert!(factory.management_store.read().current_metadata().unwrap().props.is_empty());
        assert!(active_dir.is_dir());
    }

    #[test]
    fn interrupted_retirement_rechecks_management_and_does_not_count_absent_bytes() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let factory = cleanup_factory(temp.path());
        let db = factory.management_store.read().db.clone();
        let mut store = MultiConsensusManagementStore::open_existing(db);
        let ConsensusEntryType::New(prior) = store.active_consensus_entry().unwrap() else { panic!() };
        fs::create_dir_all(&root).unwrap();
        let prior_db = ConnBuilder::default().with_files_limit(16).with_db_path(root.join(&prior.directory_name)).build().unwrap();
        factory.track_generation(prior.key, &prior_db);
        store.save_new_active_consensus(prior.clone()).unwrap();
        let active = store.new_staging_consensus_entry().unwrap();
        fs::create_dir(root.join(&active.directory_name)).unwrap();
        store.commit_staging_consensus().unwrap();
        // Directory removal completed, but management batch is not yet durable.
        drop(prior_db);
        fs::remove_dir_all(root.join(&prior.directory_name)).unwrap();
        {
            let _transaction = store.generation_guard();
            assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
            assert!(store.checked_entry(prior.key).is_ok());
        }
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        assert!(store.checked_entry(prior.key).is_err());
        assert!(store.checked_entry(active.key).is_ok());
        assert!(root.join(active.directory_name).is_dir());
    }

    #[test]
    fn unregistered_older_generation_is_never_a_capacity_permit() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let factory = cleanup_factory(temp.path());
        let mut store = factory.management_store.write();
        let ConsensusEntryType::New(first) = store.active_consensus_entry().unwrap() else { panic!() };
        store.save_new_active_consensus(first.clone()).unwrap();
        let active = store.new_staging_consensus_entry().unwrap();
        store.commit_staging_consensus().unwrap();
        let old = factory.db_root_dir.join(&first.directory_name);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("claim"), b"unknown owner").unwrap();
        fs::create_dir(factory.db_root_dir.join(active.directory_name)).unwrap();
        drop(store);
        // Even an inactive legacy row without a switch record is insufficient.
        factory.remove_unused_generations(true).unwrap();
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        factory.management_store.write().delete_entry(first).unwrap();
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        factory.remove_unused_generations(true).unwrap();
        assert_eq!(fs::read(old.join("claim")).unwrap(), b"unknown owner");
    }

    #[test]
    fn capacity_requires_synced_retirement_registered_identity_and_last_reader_release() {
        use kaspa_database::prelude::ConnBuilder;
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let factory = cleanup_factory(temp.path());
        let root = &factory.db_root_dir;
        let mut store = factory.management_store.write();
        let ConsensusEntryType::New(first) = store.active_consensus_entry().unwrap() else { panic!() };
        let old = root.join(&first.directory_name);
        fs::create_dir_all(root).unwrap();
        let open = || ConnBuilder::default().with_files_limit(16).with_db_path(old.clone()).build().unwrap();
        let held = open();
        factory.track_generation(first.key, &held);
        store.save_new_active_consensus(first.clone()).unwrap();
        let active = store.new_staging_consensus_entry().unwrap();
        let current_dir = root.join(&active.directory_name);
        fs::create_dir(&current_dir).unwrap();
        store.commit_staging_owner(Some(&current_dir)).unwrap();
        let staging = store.new_staging_consensus_entry().unwrap();
        let stage_dir = root.join(&staging.directory_name);
        fs::create_dir(&stage_dir).unwrap();
        let db = store.db.clone();
        let meta = store.writer_metadata().unwrap();
        assert_eq!(retired_identity(&meta, &first).unwrap(), held.get_db_identity().unwrap().as_slice());
        drop(store);
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        drop(held);
        {
            let _open = factory.generations.begin_open().unwrap();
            assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        }
        let mut archival = meta.clone();
        archival.is_archival_node = true;
        factory.management_store.read().persist_metadata(&archival).unwrap();
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        let mut recovering = meta.clone();
        recovering.props.insert(gc2_recovery::PENDING.to_vec(), vec![1]);
        factory.management_store.read().persist_metadata(&recovering).unwrap();
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        factory.management_store.read().persist_metadata(&meta).unwrap();
        for entry in [&first, &active, &staging] {
            let key = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), entry.key.to_le_bytes());
            let raw = db.get(key.as_ref()).unwrap().unwrap();
            db.delete(key.as_ref()).unwrap();
            assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
            db.put(key.as_ref(), [0xff]).unwrap();
            assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
            db.put(key.as_ref(), raw).unwrap();
            assert!(old.is_dir());
        }
        let saved = root.join("preserved-old");
        fs::rename(&old, &saved).unwrap();
        drop(open());
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), 0);
        fs::rename(&old, root.join("replacement")).unwrap();
        fs::rename(saved, &old).unwrap();
        let bytes = kaspa_utils::storage_budget::disk_usage(&old);
        assert_eq!(factory.reclaim_obsolete_consensus_dirs(), bytes);
        assert!(!old.exists());
        assert!(current_dir.is_dir() && stage_dir.is_dir());
        let store = factory.management_store.read();
        assert!(!store.current_metadata().unwrap().props.contains_key(&retirement_key(first.key)));
        assert!(!store.entries.has(first.key.into()).unwrap());
    }
}

#[cfg(test)]
#[path = "factory/retained_source_wire_fixture_v1.rs"]
pub(crate) mod retained_source_wire_fixture_v1;
