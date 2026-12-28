//! Local restart guard. Consensus authorization still comes from the
//! validated release and the selected activation anchors, never this row.
use super::*;
use crate::model::stores::{
    headers::{DbHeadersStore, HeaderStoreReader},
    headers_selected_tip::{DbHeadersSelectedTipStore, HeadersSelectedTipStoreReader},
    palw_state_v2::DbPalwStateV2Store,
    pruning_meta::PruningMetaStores,
    selected_chain::{DbSelectedChainStore, SelectedChainStoreReader},
};
use kaspa_consensus_core::{
    Hash64,
    config::params::mainnet_activation::{self, HistoryEntry},
    network::NetworkType,
    palw_mode_v2::PalwConsensusMode,
};
use std::path::Path;

// Keep the deployed Mainnet encoding byte-for-byte. Other PALW networks
// share a separate slot, including the exact network suffix in its value.
// A separate mandatory marker is set in the same write. Once adopted,
// loss of just the history row must never reopen the legacy admission.
const REQUIRED: &[u8] = b"palw/activation-history/required";
const NETWORK_KEY: &[u8] = b"palw/activation-history/1";
const KEY: &[u8] = b"mainnet/activation-history/1";

// Keep the exact prepared history, including absent keys. A changed
// history can be a valid upgrade for the next Factory but must not let
// this one publish or retire generations under an older contract. Other
// props (notably the GC2 import journal) must remain free to advance.
const RELEASE_KEYS: [&[u8]; 3] = [KEY, NETWORK_KEY, REQUIRED];

#[derive(Clone)]
pub(super) struct ReleaseHistory([Option<Vec<u8>>; 3]);

impl ReleaseHistory {
    pub(super) fn check(&self, metadata: &MultiConsensusMetadata) -> StoreResult<()> {
        if RELEASE_KEYS.into_iter().zip(&self.0).any(|(key, expected)| metadata.props.get(key) != expected.as_ref()) {
            return Err(StoreError::DataInconsistency(
                "activation history changed after startup; reopen with the matching release before generation management".into(),
            ));
        }
        Ok(())
    }
}

fn invalid(reason: impl ToString) -> StoreError {
    StoreError::DataInconsistency(format!(
        "PALW startup history: {}. Restore the matching release and activation file",
        reason.to_string()
    ))
}

// Compare canonical bytes without allocating from a stored length. A prefix
// includes its own row count so that a torn write cannot look like a rollback.
fn encode(genesis: Hash64, rows: &[HistoryEntry]) -> Vec<u8> {
    let mut bytes = genesis.as_byte_slice().to_vec();
    bytes.extend_from_slice(&(rows.len() as u64).to_le_bytes());
    for (at, params, schedule) in rows {
        bytes.extend_from_slice(&at.to_le_bytes());
        bytes.extend_from_slice(&params.as_bytes());
        bytes.extend_from_slice(&schedule.as_bytes());
    }
    bytes
}

fn reconcile(
    genesis: Hash64,
    rows: &[HistoryEntry],
    old: Option<&[u8]>,
    occupied: bool,
    tip: impl FnOnce() -> StoreResult<u64>,
) -> StoreResult<Option<Vec<u8>>> {
    if rows.first().is_none_or(|row| row.0 != 0) || rows.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return Err(invalid("unordered contract history"));
    }
    if let Some(old) = old {
        let encoded = old.get(..64).ok_or_else(|| invalid("truncated Genesis"))?;
        if encoded != genesis.as_byte_slice() {
            return Err(invalid("history belongs to another Genesis"));
        }
        let count = old.get(64..72).and_then(|raw| raw.try_into().ok()).ok_or_else(|| invalid("truncated history count"))?;
        let prefix = usize::try_from(u64::from_le_bytes(count)).map_err(|_| invalid("history count overflow"))?;
        if prefix == 0 || prefix.checked_mul(72).and_then(|bytes| bytes.checked_add(72)) != Some(old.len()) {
            return Err(invalid("malformed history length"));
        }
        let retained = rows.get(..prefix).ok_or_else(|| invalid("previous activation removed"))?;
        if encode(genesis, retained) != old {
            return Err(invalid("previous cut, parameters or schedule changed"));
        }
        let Some(next) = rows.get(prefix) else { return Ok(None) };
        if occupied && next.0 <= tip()? {
            return Err(invalid("an added rule would reinterpret a previously selected header"));
        }
    } else if occupied {
        return Err(invalid("occupied generation has no original activation history"));
    }
    Ok(Some(encode(genesis, rows)))
}

pub(super) fn managed(config: &Config) -> bool {
    match config.net.network_type {
        NetworkType::Mainnet => config.mainnet_paid_tb1_profile().is_some(),
        NetworkType::Devnet | NetworkType::Testnet => matches!(&config.palw_consensus_mode, PalwConsensusMode::ConsensusV2(_)),
        NetworkType::Simnet => false,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct HistoryWrite {
    key: &'static [u8],
    bytes: Vec<u8>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct Selected {
    headers: Hash64,
    executed: Hash64,
    executed_daa: u64,
    last_daa: u64,
    epoch: u64,
    importing: bool,
}

fn selection(db: &Arc<DB>, config: &Config, rows: &[HistoryEntry]) -> StoreResult<Selected> {
    let pruning = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
    let session = pruning.import_session()?;
    let importing = session.active.is_some()
        || session.utxos_started
        || session.utxos_imported
        || !pruning.try_pruning_utxoset_stable_flag()?
        || !pruning.try_is_anticone_fully_synced()?;
    let headers = DbHeadersSelectedTipStore::new(db.clone()).get()?.hash;
    let chain = DbSelectedChainStore::new(db.clone(), CachePolicy::Empty);
    let (index, executed) = chain.get_tip()?;
    if chain.get_by_hash(executed)? != index {
        return Err(invalid("selected chain tip index mismatch"));
    }
    let store = DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty);
    let check = |tip| {
        let header = store.get_header(tip)?;
        header.check_gc2_extension_shape().map_err(invalid)?;
        if header.hash != tip || kaspa_consensus_core::hashing::header::hash(&header) != tip {
            return Err(invalid("selected header does not match its key"));
        }
        let daa = header.daa_score;
        let (_, params, schedule) = mainnet_activation::contract_at(rows, daa).map_err(invalid)?;
        if config.params.consensus_ids_at_role_cut(daa) != (params, schedule) {
            return Err(invalid(format!("selected contract differs at DAA {daa}")));
        }
        Ok(daa)
    };
    // Header sync may run ahead of execution. Never project its permissions
    // onto the selected execution branch, or accept a cut behind either view.
    let executed_daa = check(executed)?;
    let last_daa = if headers == executed { executed_daa } else { executed_daa.max(check(headers)?) };
    Ok(Selected { headers, executed, executed_daa, last_daa, epoch: session.epoch, importing })
}

fn in_transition(metadata: &MultiConsensusMetadata, selected: Option<Selected>) -> bool {
    metadata.staging_consensus_key.is_some()
        || selected.is_some_and(|s| s.importing)
        || [gc2_recovery::PENDING, gc2_recovery::CHECKING, gc2_recovery::RETIRING, gc2_recovery::DISCARD]
            .iter()
            .any(|key| metadata.props.contains_key(*key))
}

fn selected_limit(metadata: &MultiConsensusMetadata, selected: Option<Selected>) -> StoreResult<u64> {
    if !in_transition(metadata, selected)
        && let Some(point) = selected
    {
        return Ok(point.last_daa);
    }
    Err(StoreError::LocalResourceUnavailable(
        "finish generation recovery with the original activation history before adding another cut".into(),
    ))
}

fn configured_history(config: &Config) -> Result<Vec<HistoryEntry>, String> {
    #[cfg(feature = "devnet-prealloc")]
    if !config.initial_utxo_set.is_empty() {
        return mainnet_activation::checked_preallocated_history(config);
    }
    mainnet_activation::network_history(&config.params)
}

fn inspect(
    metadata: &MultiConsensusMetadata,
    config: &Config,
    active: Option<&Arc<DB>>,
) -> StoreResult<(Option<HistoryWrite>, Option<Selected>)> {
    let (key, foreign, tag) = if config.net.is_mainnet() {
        (KEY, NETWORK_KEY, Vec::new())
    } else {
        (NETWORK_KEY, KEY, format!("{}\0", config.net).into_bytes())
    };
    match (metadata.props.get(REQUIRED).map(Vec::as_slice), metadata.props.contains_key(NETWORK_KEY)) {
        (None, false) | (Some([1]), true) => {}
        (Some([1]), false) => return Err(invalid("missing required activation history")),
        _ => return Err(invalid("missing or corrupt history marker")),
    }
    if metadata.props.contains_key(foreign) {
        return Err(invalid("history belongs to a different network"));
    }
    let old = metadata.props.get(key);
    if !managed(config) {
        return if old.is_some() { Err(invalid("cannot reopen a managed chain under a different profile")) } else { Ok((None, None)) };
    }
    let old = old.map(|v| v.strip_prefix(tag.as_slice()).ok_or_else(|| invalid("history network or suffix mismatch"))).transpose()?;
    let rows = configured_history(config).map_err(invalid)?;
    let occupied =
        metadata.current_consensus_key.is_some() || metadata.staging_consensus_key.is_some() || metadata.recovery_owns_generation();
    // Pre-history Testnet/Devnet readers may open an existing *shipped*
    // Genesis and exact built-in contract. Never infer prior cuts from an
    // operator override, private manifest, or a newly introduced network.
    let legacy = old.is_none()
        && occupied
        && !config.is_paid_devnet()
        && matches!((config.net.network_type, config.net.suffix), (NetworkType::Testnet, Some(11 | 12)) | (NetworkType::Devnet, None))
        && mainnet_activation::shipped_network(config.net).is_ok_and(|base| {
            base.genesis.hash == config.genesis.hash
                && mainnet_activation::network_history(&base).is_ok_and(|original| original == rows)
        })
        && active.map(|db| DbPalwStateV2Store::new(db.clone(), CachePolicy::Empty).tip_key()).transpose()?.flatten().is_some();
    let selected = active.map(|db| selection(db, config, &rows)).transpose()?;
    let update =
        reconcile(config.genesis.hash, &rows, old, occupied && !legacy, || selected_limit(metadata, selected))?.map(|value| {
            let mut bytes = tag;
            bytes.extend_from_slice(&value);
            HistoryWrite { key, bytes }
        });
    Ok((update, selected))
}

pub(super) fn pending(
    metadata: &MultiConsensusMetadata,
    config: &Config,
    active: Option<&Arc<DB>>,
) -> StoreResult<Option<HistoryWrite>> {
    inspect(metadata, config, active).map(|(write, _)| write)
}

impl MultiConsensusManagementStore {
    /// Freeze only after the last startup write. Check the durable image
    /// under the same lock used by all handles, not the startup cache.
    pub(super) fn bind_release_history(&mut self, config: &Config) -> StoreResult<()> {
        let _generation = self.generation_guard();
        let metadata = self.writer_metadata()?;
        if pending(&metadata, config, None)?.is_some() {
            return Err(invalid("factory requires a prepared activation history"));
        }
        self.release_history = Some(ReleaseHistory(RELEASE_KEYS.map(|key| metadata.props.get(key).cloned())));
        Ok(())
    }

    /// A factory can outlive the preflight which constructed it. Compare
    /// against the durable image again before opening or switching owners.
    pub(super) fn require_history(&self, config: &Config, db: Option<&Arc<DB>>) -> StoreResult<()> {
        let metadata = self.writer_metadata()?;
        if let Some(db) = db
            && managed(config)
        {
            super::startup::check_genesis(db, config)?;
        }
        if pending(&metadata, config, db)?.is_some() {
            return Err(invalid("generation publication requires the persisted release history"));
        }
        Ok(())
    }

    pub(in crate::consensus) fn commit_staging_checked(
        &mut self,
        directory: &Path,
        config: &Config,
        db: &Arc<DB>,
    ) -> Result<(), ActivationError> {
        use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
        let _generation = self.generation_guard();
        if db.path() != directory {
            return Err(completed(invalid("staging history belongs to a different directory")).into());
        }
        self.require_history(config, Some(db)).map_err(completed)?;
        self.commit_staging_owner(Some(directory))
    }

    pub fn preflight_mainnet(meta: &Path, root: &Path, config: &Config, wal: Option<&Path>) -> StoreResult<()> {
        Self::preflight_selection(meta, root, config, wal, false).map(|_| ())
    }

    pub fn preflight_enrollment(meta: &Path, root: &Path, config: &Config, wal: Option<&Path>) -> StoreResult<()> {
        Self::preflight_selection(meta, root, config, wal, true).map(|_| ())
    }

    /// Return the executed block, its own DAA, and whether selection is
    /// still moving through an import, staging, or header catch-up. This is
    /// an observation of the checked image, never an enrollment permission.
    pub fn preflight_selection(
        meta: &Path,
        root: &Path,
        config: &Config,
        wal: Option<&Path>,
        enrollment: bool,
    ) -> StoreResult<Option<(Hash64, u64, bool)>> {
        let read = || Self::read_history(meta, root, config, wal, enrollment);
        let first = read()?;
        // Registration can run alongside an active writer. A read-only
        // handle is a point-in-time image. Reopen both databases to detect
        // an owner switch, import, or reorg at the very same DAA.
        if enrollment && read()? != first {
            return Err(StoreError::LocalResourceUnavailable("selected generation changed during enrollment, retry".into()));
        }
        Ok(first.and_then(|(metadata, point)| {
            point.map(|s| (s.executed, s.executed_daa, in_transition(&metadata, point) || s.headers != s.executed))
        }))
    }

    fn read_history(
        meta: &Path,
        root: &Path,
        config: &Config,
        wal: Option<&Path>,
        enrollment: bool,
    ) -> StoreResult<Option<(MultiConsensusMetadata, Option<Selected>)>> {
        let empty = || {
            Self::check_empty_root(root)?;
            pending(&MultiConsensusMetadata::default(), config, None)?;
            Ok(None)
        };
        let unavailable = |e: std::io::Error| StoreError::LocalResourceUnavailable(e.to_string());
        match fs::symlink_metadata(meta) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return empty(),
            Err(err) => return Err(unavailable(err)),
            Ok(stat) if !stat.is_dir() => return Err(invalid("expected a local management directory")),
            // A crash after mkdir but before RocksDB initialization.
            Ok(_) if fs::read_dir(meta).map_err(unavailable)?.next().is_none() => return empty(),
            Ok(_) => {}
        }
        let db = gc2_recovery::read_local_with_wal(meta, wal).map_err(unavailable)?;
        let store = Self::open_existing(db);
        if store.disk_metadata()?.is_none() && store.entries.iterator().next().is_none() {
            return empty();
        }
        let metadata = store.readable_metadata()?;
        store.validate_inventory_for_open(&metadata, metadata.version == LATEST_DB_VERSION)?;
        store.check_registered_directories(root)?;
        let active = metadata
            .current_consensus_key
            .map(|key| {
                let name = store.checked_entry(key)?.directory_name;
                super::startup::inspect_genesis(&root.join(name), wal, config)
            })
            .transpose()?;
        if active.is_none() && !metadata.recovery_owns_generation() {
            if metadata.staging_consensus_key.is_some() {
                return Err(invalid("no active generation for staging inventory"));
            }
            Self::check_empty_root(root)?;
        }
        let (change, selected) = inspect(&metadata, config, active.as_ref())?;
        if enrollment && managed(config) && (in_transition(&metadata, selected) || (active.is_some() && change.is_some())) {
            return Err(StoreError::LocalResourceUnavailable(
                "complete startup and recovery under the selected activation history before enrollment".into(),
            ));
        }
        Ok(Some((metadata, selected)))
    }

    pub(super) fn record_mainnet_history(&self, history: HistoryWrite) -> StoreResult<()> {
        let mut metadata = self.writer_metadata()?;
        if history.key == NETWORK_KEY {
            metadata.props.insert(REQUIRED.to_vec(), vec![1]);
        }
        metadata.props.insert(history.key.to_vec(), history.bytes);
        self.persist_metadata(&metadata)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::{
        headers::HeaderStore, headers_selected_tip::HeadersSelectedTipStore, selected_chain::SelectedChainStore,
    };
    use kaspa_consensus_core::{
        Hash, header::Header, network::NetworkId, pruning::PruningImportSessionStateV1, sortable_block::SortableBlock,
    };
    use kaspa_database::prelude::ConnBuilder;

    fn devnet() -> Config {
        Config::new(mainnet_activation::shipped_network(NetworkId::new(NetworkType::Devnet)).unwrap())
    }

    fn open(path: &Path) -> Arc<DB> {
        ConnBuilder::default().with_files_limit(16).with_db_path(path.to_path_buf()).build().unwrap()
    }

    fn set_selected(db: &Arc<DB>, header: &Header, executed: Hash64) {
        let mut batch = WriteBatch::default();
        DbHeadersSelectedTipStore::new(db.clone()).set_batch(&mut batch, SortableBlock::new(header.hash, header.blue_work)).unwrap();
        DbSelectedChainStore::new(db.clone(), CachePolicy::Empty).init_with_pruning_point(&mut batch, executed).unwrap();
        db.write(batch).unwrap();
    }

    #[test]
    fn shipped_history_is_network_specific_and_hash_only_remains_unmanaged() {
        let config = devnet();
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let mut store = MultiConsensusManagementStore::new(open(&temp.path().join("meta")));
        let root = temp.path().join("consensus");
        store.prepare_writable_for_startup(&root, &config, None, |_| Ok(())).unwrap();
        let mut metadata = store.readable_metadata().unwrap();
        assert!(pending(&metadata, &config, None).unwrap().is_none());
        for network in [NetworkId::new(NetworkType::Mainnet), NetworkId::with_suffix(NetworkType::Testnet, 12)] {
            let other = Config::new(mainnet_activation::shipped_network(network).unwrap());
            assert!(pending(&metadata, &other, None).is_err());
            let fresh = pending(&MultiConsensusMetadata::default(), &other, None).unwrap();
            assert_eq!(fresh.is_some(), managed(&other));
        }
        let plain = Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS);
        assert!(pending(&MultiConsensusMetadata::default(), &plain, None).unwrap().is_none());
        assert!(pending(&metadata, &plain, None).is_err());
        metadata.props.remove(NETWORK_KEY);
        assert!(pending(&metadata, &config, None).unwrap_err().to_string().contains("missing required"));
        metadata.props.insert(REQUIRED.to_vec(), vec![0]);
        assert!(pending(&metadata, &config, None).unwrap_err().to_string().contains("corrupt history marker"));
    }

    #[test]
    fn enrollment_and_restart_reopen_the_same_pruned_and_archival_import() {
        let config = devnet();
        for archival in [false, true] {
            let temp = kaspa_database::utils::get_kaspa_tempdir();
            let meta = temp.path().join("meta");
            let root = temp.path().join("consensus");
            let startup = || MultiConsensusManagementStore::preflight_mainnet(&meta, &root, &config, None);
            let enroll = || MultiConsensusManagementStore::preflight_enrollment(&meta, &root, &config, None);
            enroll().unwrap();
            assert!(!meta.exists());
            let mut store = MultiConsensusManagementStore::new(open(&meta));
            store.prepare_writable_for_startup(&root, &config, None, |_| Ok(())).unwrap();
            store.set_is_archival_node(archival).unwrap();
            let ConsensusEntryType::New(entry) = store.select_active_entry(Some(&root)).unwrap() else { panic!() };
            let dir = root.join(&entry.directory_name);
            fs::create_dir_all(&dir).unwrap();
            let db = open(&dir);
            let genesis = Header::from(&config.genesis);
            DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty)
                .insert(genesis.hash, Arc::new(genesis.clone()), 0)
                .unwrap();
            set_selected(&db, &genesis, genesis.hash);
            store.save_new_active_consensus(entry).unwrap();
            let before = store.readable_metadata().unwrap();
            let mut pruning = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
            let mut session = PruningImportSessionStateV1 { epoch: 4, utxos_started: true, ..Default::default() };
            pruning.persist_import_markers(&db, Some(&session), Some(false), Some(genesis.hash)).unwrap();
            startup().unwrap();
            let observe = || MultiConsensusManagementStore::preflight_selection(&meta, &root, &config, None, false).unwrap();
            assert_eq!(observe(), Some((genesis.hash, genesis.daa_score, true)));
            assert!(matches!(enroll(), Err(StoreError::LocalResourceUnavailable(_))));
            session.utxos_started = false;
            pruning.persist_import_markers(&db, Some(&session), Some(true), Some(genesis.hash)).unwrap();
            drop(pruning);
            drop(db);
            drop(store);
            startup().unwrap();
            enroll().unwrap();
            assert_eq!(observe(), Some((genesis.hash, genesis.daa_score, false)));
            let store = MultiConsensusManagementStore::new(open(&meta));
            assert!(before == store.readable_metadata().unwrap());
            store.require_history(&config, Some(&open(&dir))).unwrap();
        }
    }

    #[test]
    fn changed_release_blocks_first_publication_and_staging_even_through_a_clone() {
        let config = devnet();
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("consensus");
        let db = open(&temp.path().join("meta"));
        let mut store = MultiConsensusManagementStore::new(db.clone());
        let other = MultiConsensusManagementStore::open_existing(db);
        assert!(store.bind_release_history(&config).is_err());
        store.prepare_writable_for_startup(&root, &config, None, |_| Ok(())).unwrap();
        store.bind_release_history(&config).unwrap();
        let mut writer = store.clone();
        let ConsensusEntryType::New(entry) = store.select_active_entry(Some(&root)).unwrap() else { panic!() };
        let original = other.writer_metadata().unwrap();
        let mut changed = original.clone();
        *changed.props.get_mut(NETWORK_KEY).unwrap().last_mut().unwrap() ^= 1;
        assert!(writer.persist_metadata(&changed).is_err());
        assert!(other.writer_metadata().unwrap() == original);
        other.persist_metadata(&changed).unwrap();
        assert!(writer.save_new_active_consensus(entry.clone()).is_err());
        assert!(other.writer_metadata().unwrap() == changed);
        assert!(!other.entries.has(entry.key.into()).unwrap());
        other.persist_metadata(&original).unwrap();
        writer.save_new_active_consensus(entry).unwrap();
        let active = other.writer_metadata().unwrap();
        for key in RELEASE_KEYS {
            let mut changed = active.clone();
            if changed.props.remove(key).is_none() {
                changed.props.insert(key.to_vec(), vec![1]);
            }
            other.persist_metadata(&changed).unwrap();
            assert!(store.new_staging_consensus_entry().is_err());
            assert!(writer.set_is_archival_node(true).is_err());
            assert!(other.writer_metadata().unwrap() == changed);
        }
        other.persist_metadata(&active).unwrap();
        let stage = store.new_staging_consensus_entry().unwrap();
        assert_eq!(stage.key, active.max_key_used + 1);
    }

    #[test]
    fn release_binding_preserves_import_progress_but_refuses_history_drift_during_cancel() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let factory = super::super::g14_orphan_dir_tests::cleanup_factory(temp.path());
        let mut owner = factory.management_store.write();
        let other = MultiConsensusManagementStore::open_existing(owner.db.clone());
        let ConsensusEntryType::New(active) = owner.active_consensus_entry().unwrap() else { panic!() };
        fs::create_dir_all(factory.db_root_dir.join(&active.directory_name)).unwrap();
        owner.save_new_active_consensus(active).unwrap();
        let stage = owner.new_staging_consensus_entry().unwrap();
        let dir = factory.db_root_dir.join(&stage.directory_name);
        fs::create_dir_all(&dir).unwrap();
        let evidence = dir.join("retained");
        fs::write(&evidence, b"pending").unwrap();
        let mut pending = other.writer_metadata().unwrap();
        pending.props.insert(gc2_recovery::PENDING.to_vec(), vec![1]);
        other.persist_metadata(&pending).unwrap();
        assert!(owner.writer_metadata().unwrap() == pending);
        pending.props.remove(gc2_recovery::PENDING);
        let mut changed = pending.clone();
        changed.props.insert(REQUIRED.to_vec(), vec![2]);
        other.persist_metadata(&changed).unwrap();
        drop(owner);
        assert!(factory.remove_unused_generations(false).is_err());
        assert!(other.writer_metadata().unwrap() == changed);
        assert_eq!(fs::read(&evidence).unwrap(), b"pending");
        other.persist_metadata(&pending).unwrap();
        factory.remove_unused_generations(false).unwrap();
        assert!(!dir.exists());
        assert!(other.writer_metadata().unwrap().staging_consensus_key.is_none());
    }

    #[test]
    fn staged_publication_rechecks_durable_history_and_genesis_under_the_owner_guard() {
        let config = devnet();
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("consensus");
        let mut store = MultiConsensusManagementStore::new(open(&temp.path().join("meta")));
        store.prepare_writable_for_startup(&root, &config, None, |_| Ok(())).unwrap();
        let ConsensusEntryType::New(active) = store.select_active_entry(Some(&root)).unwrap() else { panic!() };
        store.save_new_active_consensus(active).unwrap();
        let stage = store.new_staging_consensus_entry().unwrap();
        let path = root.join(&stage.directory_name);
        fs::create_dir_all(&path).unwrap();
        let db = open(&path);
        let original = store.readable_metadata().unwrap();
        // A stage without its Genesis cannot take ownership.
        assert!(store.commit_staging_checked(&path, &config, &db).is_err());
        assert!(store.readable_metadata().unwrap() == original);
        let genesis = Header::from(&config.genesis);
        DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty)
            .insert(genesis.hash, Arc::new(genesis.clone()), 0)
            .unwrap();
        set_selected(&db, &genesis, genesis.hash);
        let mut changed = original.clone();
        *changed.props.get_mut(NETWORK_KEY).unwrap().last_mut().unwrap() ^= 1;
        store.persist_metadata(&changed).unwrap();
        assert!(store.commit_staging_checked(&path, &config, &db).is_err());
        assert!(store.readable_metadata().unwrap() == changed);
        store.persist_metadata(&original).unwrap();
        store.commit_staging_checked(&path, &config, &db).unwrap();
        let after = store.readable_metadata().unwrap();
        assert_eq!(after.current_consensus_key, Some(stage.key));
        assert_eq!(after.staging_consensus_key, None);
        assert_eq!(after.props.get(NETWORK_KEY), original.props.get(NETWORK_KEY));
    }

    #[test]
    fn same_height_reorg_and_header_lead_use_fresh_selected_hashes() {
        let config = devnet();
        let rows = mainnet_activation::network_history(&config.params).unwrap();
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let db = open(&temp.path().join("chain"));
        let headers = DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty);
        let insert = |daa, nonce| {
            let mut header = Header::from(&config.genesis);
            header.daa_score = daa;
            header.nonce = nonce;
            header.finalize();
            headers.insert(header.hash, Arc::new(header.clone()), 0).unwrap();
            header
        };
        let a = insert(19, 1);
        let b = insert(19, 2);
        let high = insert(41, 3);
        let read = || selection(&db, &config, &rows).unwrap();
        set_selected(&db, &a, a.hash);
        let before = read();
        set_selected(&db, &high, a.hash);
        let ahead = read();
        assert_eq!((ahead.last_daa, ahead.executed, ahead.executed_daa), (41, a.hash, 19));
        set_selected(&db, &b, b.hash);
        let after = read();
        assert_eq!(before.last_daa, after.last_daa);
        assert_ne!(before, after);
        let mut changed = rows.clone();
        changed.iter_mut().rfind(|r| r.0 <= 19).unwrap().2 = Hash::from_u64_word(1234);
        assert!(selection(&db, &config, &changed).is_err());
        DbHeadersSelectedTipStore::new(db.clone()).set(SortableBlock::new(Hash64::from_u64_word(777), b.blue_work)).unwrap();
        assert!(selection(&db, &config, &rows).is_err());
    }

    #[test]
    fn recovery_keeps_original_contracts_but_freezes_appended_cuts() {
        let genesis = Hash64::from_u64_word(5);
        let rows = [row(0), row(20), row(40)];
        let saved = encode(genesis, &rows[..2]);
        let point = Selected { headers: genesis, executed: genesis, executed_daa: 39, last_daa: 39, epoch: 8, importing: false };
        let mut meta = MultiConsensusMetadata::default();
        let check = |m: &MultiConsensusMetadata, point: Selected, rows: &[HistoryEntry]| {
            reconcile(genesis, rows, Some(&saved), true, || selected_limit(m, Some(point)))
        };
        assert!(check(&meta, point, &rows).unwrap().is_some());
        assert!(check(&meta, Selected { importing: true, ..point }, &rows).is_err());
        meta.staging_consensus_key = Some(2);
        assert!(check(&meta, point, &rows).is_err());
        assert!(check(&meta, point, &rows[..2]).unwrap().is_none());
        meta.staging_consensus_key = None;
        for key in [gc2_recovery::PENDING, gc2_recovery::CHECKING, gc2_recovery::RETIRING, gc2_recovery::DISCARD] {
            meta.props.insert(key.to_vec(), vec![1]);
            assert!(check(&meta, point, &rows).is_err());
            meta.props.remove(key);
        }
        meta.props.insert(gc2_recovery::VERIFIED.to_vec(), vec![1]);
        assert!(check(&meta, point, &rows).unwrap().is_some());
        for (daa, index) in [(19, 0), (20, 1), (41, 2), (20, 1), (5, 0)] {
            assert_eq!(mainnet_activation::contract_at(&rows, daa).unwrap(), rows[index]);
            assert_eq!(mainnet_activation::contract_at(&rows, 19).unwrap(), rows[0]);
        }
    }

    #[test]
    fn malformed_length_foreign_genesis_and_absent_history_have_distinct_errors() {
        let g = Hash64::from_u64_word(5);
        let mut saved = encode(g, &[row(0)]);
        let reason = |old: Option<&[u8]>| reconcile(g, &[row(0)], old, true, || Ok(0)).unwrap_err().to_string();
        assert!(reason(None).contains("no original"));
        saved[0] ^= 1;
        assert!(reason(Some(&saved)).contains("another Genesis"));
        saved[0] ^= 1;
        saved[64..72].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(reason(Some(&saved)).contains("history count overflow") || reason(Some(&saved)).contains("malformed history length"));
    }

    fn row(at: u64) -> HistoryEntry {
        (at, Hash::from_u64_word(at + 1), Hash::from_u64_word(at + 2))
    }

    #[test]
    fn empty_management_directory_is_retryable_but_an_orphan_generation_is_not() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let meta = temp.path().join("meta");
        let root = temp.path().join("consensus");
        let config = Config::new(kaspa_consensus_core::config::params::mainnet_shipped_params());
        let inspect = || MultiConsensusManagementStore::preflight_mainnet(&meta, &root, &config, None);
        inspect().unwrap();
        assert!(!meta.exists());
        fs::create_dir(&meta).unwrap();
        inspect().unwrap();
        fs::create_dir_all(root.join("consensus-001")).unwrap();
        assert!(inspect().is_err());
        assert!(fs::read_dir(&meta).unwrap().next().is_none());
    }

    #[test]
    fn management_cold_reopen_preserves_the_original_history_and_archival_mode() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("meta")).build().unwrap();
            MultiConsensusManagementStore::new(db)
        };
        let genesis = Hash64::from_u64_word(7);
        let rows = [row(0), row(20)];
        let mut store = open();
        store.set_is_archival_node(true).unwrap();
        {
            let _generation = store.generation_guard();
            store.record_mainnet_history(HistoryWrite { key: KEY, bytes: encode(genesis, &rows) }).unwrap();
        }
        drop(store);
        let store = open();
        let meta = store.readable_metadata().unwrap();
        assert!(meta.is_archival_node);
        let saved = meta.props.get(KEY).unwrap().as_slice();
        assert_eq!(reconcile(genesis, &rows, Some(saved), true, || unreachable!()).unwrap(), None);
        assert!(reconcile(genesis, &rows[..1], Some(saved), true, || unreachable!()).is_err());
    }

    #[test]
    fn restart_retains_each_prior_cut_and_rejects_retroactive_extensions() {
        let g = Hash64::from_u64_word(7);
        let rows = [row(0), row(20), row(40)];
        let fresh = reconcile(g, &rows[..2], None, false, || unreachable!()).unwrap().unwrap();
        let check = |list: &[HistoryEntry], tip| reconcile(g, list, Some(&fresh), true, || Ok(tip));
        assert_eq!(check(&rows[..2], 41).unwrap(), None);
        assert_eq!(check(&rows, 39).unwrap(), Some(encode(g, &rows)));
        assert!(check(&rows, 40).is_err());
        assert!(check(&rows, 41).is_err());
        assert!(check(&rows[..1], 10).is_err());
        assert!(check(&[row(0), row(19), row(20)], 10).is_err());
        for index in 0..2 {
            let mut changed = rows;
            changed[index].1 = Hash::default();
            assert!(check(&changed, 0).is_err());
            changed = rows;
            changed[index].2 = Hash::default();
            assert!(check(&changed, 0).is_err());
        }
        assert!(reconcile(Hash64::default(), &rows, Some(&fresh), true, || Ok(0)).is_err());
        assert!(reconcile(g, &rows, None, true, || Ok(0)).is_err());
        for len in 0..fresh.len() {
            assert!(reconcile(g, &rows, Some(&fresh[..len]), true, || Ok(0)).is_err());
        }
    }
}
