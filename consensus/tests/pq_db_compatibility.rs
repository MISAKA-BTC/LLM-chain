//! DB v8/v9/v10 -> v11 compatibility through the public management and Factory APIs.
//! The fixture layout is the immutable v8 bincode schema; no production fields
//! are exposed for tests. These tests use real RocksDB files and cold reopen.
use kaspa_consensus::consensus::factory::{
    ConsensusEntry, Factory, LATEST_DB_VERSION, MultiConsensusManagementStore, PRE_GC2_COMPACTION_DB_VERSION, PRE_GC2_HEADER_DB_VERSION, UNTAGGED_UTXO_STATE_DB_VERSION,
};
use kaspa_consensus::model::stores::headers::{DbHeadersStore, HeaderStore};
use kaspa_consensus_core::{
    config::{
        Config,
        genesis::{DEVNET_GENESIS, GenesisBlock, SIMNET_GENESIS},
    },
    mining_rules::MiningRules,
};
use kaspa_consensus_notify::root::ConsensusNotificationRoot;
use kaspa_database::{
    prelude::{CachePolicy, ConnBuilder, DB, DbKey, RocksDbPreset, StoreError},
    registry::DatabaseStorePrefixes,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Frozen field order from the uploaded v8 metadata, not the production type.
/// Keep this fixture unchanged if a later format changes its private fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct V8Metadata {
    current_consensus_key: Option<u64>,
    staging_consensus_key: Option<u64>,
    max_key_used: u64,
    is_archival_node: bool,
    props: HashMap<Vec<u8>, Vec<u8>>,
    version: u32,
}

fn metadata_key() -> Vec<u8> {
    DatabaseStorePrefixes::MultiConsensusMetadata.into()
}

fn read_metadata(db: &DB) -> V8Metadata {
    bincode::deserialize(&db.get(metadata_key()).unwrap().unwrap()).unwrap()
}

// Only frozen fixtures can write an arbitrary version. The production
// management interface has no operation for relabeling a live database.
fn set_fixture_version(db: &DB, version: u32) {
    let mut metadata = read_metadata(db);
    metadata.version = version;
    db.put(metadata_key(), bincode::serialize(&metadata).unwrap()).unwrap();
}

fn seed_v8_inventory(db: &DB) -> V8Metadata {
    let metadata = V8Metadata {
        current_consensus_key: Some(2),
        staging_consensus_key: Some(3),
        max_key_used: 3,
        is_archival_node: true,
        props: HashMap::from([(b"retained-property".to_vec(), vec![0, 1, 255]), (b"other-property".to_vec(), b"unchanged".to_vec())]),
        version: 8,
    };
    assert_eq!(UNTAGGED_UTXO_STATE_DB_VERSION, metadata.version);
    let mut batch = rocksdb::WriteBatch::default();
    batch.put(metadata_key(), bincode::serialize(&metadata).unwrap());
    // Inactive/current/staging entries use the unchanged public entry codec.
    for key in 1u64..=3 {
        let db_key = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), key.to_le_bytes());
        let entry = ConsensusEntry::new(key, format!("consensus-{key:03}"), 1_000 + key);
        batch.put(db_key.as_ref(), bincode::serialize(&entry).unwrap());
    }
    let mut options = rocksdb::WriteOptions::default();
    options.set_sync(true);
    db.write_opt(batch, &options).unwrap();
    metadata
}

fn raw_management_rows(db: &DB) -> BTreeMap<Vec<u8>, Vec<u8>> {
    db.iterator(rocksdb::IteratorMode::Start)
        .map(|row| {
            let (key, value) = row.unwrap();
            (key.to_vec(), value.to_vec())
        })
        .collect()
}

fn generation_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(generation_files(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

fn assert_metadata_identity(before: &V8Metadata, after: &V8Metadata) {
    assert_eq!(after.current_consensus_key, before.current_consensus_key);
    assert_eq!(after.staging_consensus_key, before.staging_consensus_key);
    assert_eq!(after.max_key_used, before.max_key_used);
    assert_eq!(after.is_archival_node, before.is_archival_node);
    assert_eq!(after.props, before.props);
}

// Use the ordinary header codec in the active generation. A directory or
// an arbitrary marker file alone cannot establish a network identity.
fn seed_active_genesis(root: &Path, genesis: &GenesisBlock, wal_dir: Option<PathBuf>) {
    let active = root.join("consensus-002");
    fs::create_dir_all(&active).unwrap();
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(active).with_wal_dir(wal_dir).build().unwrap();
    let headers = DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty);
    headers.insert(genesis.hash, Arc::new(genesis.into()), 0).unwrap();
    db.flush_wal(true).unwrap();
}

fn factory_for_version_test(db: Arc<DB>, root: PathBuf) -> Factory {
    try_factory_for_version_test(db, root).expect("factory startup refused")
}

fn try_factory_for_version_test(db: Arc<DB>, root: PathBuf) -> Result<Factory, StoreError> {
    let (tx, _rx) = async_channel::unbounded();
    Factory::try_new(
        db,
        &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS),
        root,
        1,
        Arc::new(ConsensusNotificationRoot::new(tx)),
        Default::default(),
        Default::default(),
        32,
        Arc::new(MiningRules::default()),
        RocksDbPreset::Default,
        None,
        None,
    )
}

#[test]
fn startup_rejects_missing_wrong_or_corrupt_active_genesis_without_changing_a_management_byte() {
    for version in [8, 9, 10, 11] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        seed_v8_inventory(&db);
        set_fixture_version(&db, version);
        let before = raw_management_rows(&db);
        let rejected = || {
            assert!(try_factory_for_version_test(db.clone(), root.clone()).is_err());
            assert_eq!(raw_management_rows(&db), before);
        };
        rejected();
        assert!(!root.exists());
        seed_active_genesis(&root, &SIMNET_GENESIS, None);
        rejected();
        let dir = root.join("consensus-002");
        fs::rename(&dir, root.join("other-network")).unwrap();
        seed_active_genesis(&root, &DEVNET_GENESIS, None);
        let hash = kaspa_consensus_core::config::params::DEVNET_PARAMS.genesis.hash;
        let key = DbKey::new(DatabaseStorePrefixes::CompressedHeaders.as_ref(), hash);
        let edit = |value: &[u8]| {
            let active = ConnBuilder::default().with_files_limit(16).with_db_path(dir.clone()).build().unwrap();
            let old = active.get(key.as_ref()).unwrap().unwrap();
            active.put(key.as_ref(), value).unwrap();
            old
        };
        let raw = edit(&[0xff]);
        rejected();
        edit(&raw);
        let mut expected = before;
        let bytes = expected.get_mut(&metadata_key()).unwrap();
        let end = bytes.len();
        bytes[end - 4..].copy_from_slice(&LATEST_DB_VERSION.to_le_bytes());
        for _ in 0..2 {
            drop(factory_for_version_test(db.clone(), root.clone()));
            assert_eq!(raw_management_rows(&db), expected);
        }
    }
}

#[test]
fn interrupted_legacy_recovery_requires_its_original_owner_before_upgrade() {
    for version in [8, 9, 10] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        let mut seed = seed_v8_inventory(&db);
        seed.version = version;
        seed_active_genesis(&root, &DEVNET_GENESIS, None);
        let mut mismatched = 2u64.to_le_bytes().to_vec();
        mismatched.extend_from_slice(&[b'f'; 64]);
        seed.props.insert(b"gc2/recovery/pending/v1".to_vec(), mismatched);
        db.put(metadata_key(), bincode::serialize(&seed).unwrap()).unwrap();
        let before = raw_management_rows(&db);
        assert!(try_factory_for_version_test(db.clone(), root.clone()).is_err());
        assert_eq!(raw_management_rows(&db), before);
    }
}

#[test]
fn utxo_state_v9_upgrade_preserves_inventory_and_legacy_generation_files() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let root = temp.path().join("generations");
    let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    let db = open();
    let before = seed_v8_inventory(&db);
    let mut store = MultiConsensusManagementStore::new(db.clone());
    let before_rows = raw_management_rows(&db);

    // Closed RocksDB generations contain a frozen v8 UTXO multiset row.
    // Compare every file byte, including the SST/WAL, without reopening
    // them during the metadata upgrade.
    fs::create_dir_all(&root).unwrap();
    for key in 1u8..=3 {
        let generation =
            ConnBuilder::default().with_files_limit(16).with_db_path(root.join(format!("consensus-{key:03}"))).build().unwrap();
        let row_key = DbKey::new(DatabaseStorePrefixes::UtxoMultisets.as_ref(), [key; 64]);
        let mut legacy_row = 4096u64.to_le_bytes().to_vec();
        legacy_row.extend_from_slice(&[key; 4096]);
        generation.put(row_key.as_ref(), &legacy_row).unwrap();
        generation.flush().unwrap();
        generation.flush_wal(true).unwrap();
    }
    let before_files = generation_files(&root);
    assert!(!before_files.is_empty());
    assert!(store.should_upgrade().unwrap());
    assert!(store.prepare_writable_version().unwrap());
    assert_eq!(store.version().unwrap(), LATEST_DB_VERSION);
    assert!(!store.should_upgrade().unwrap());
    assert_metadata_identity(&before, &read_metadata(&db));
    let after_rows = raw_management_rows(&db);
    assert_eq!(after_rows.len(), before_rows.len());
    for (key, value) in &before_rows {
        if key != &metadata_key() {
            assert_eq!(after_rows.get(key), Some(value));
        }
    }
    assert_eq!(generation_files(&root), before_files);
    assert!(!store.prepare_writable_version().unwrap());
    assert_eq!(raw_management_rows(&db), after_rows);
    drop(store);
    drop(db);

    let db = open();
    let mut store = MultiConsensusManagementStore::open_existing(db.clone());
    assert_eq!(store.version().unwrap(), LATEST_DB_VERSION);
    assert_metadata_identity(&before, &read_metadata(&db));
    assert_eq!(store.active_consensus_dir_name().unwrap().as_deref(), Some("consensus-002"));
    assert_eq!(
        bincode::serialize(&store.staging_consensus_entry().unwrap()).unwrap(),
        bincode::serialize(&ConsensusEntry::new(3, "consensus-003".into(), 1_003)).unwrap()
    );
    assert_eq!(raw_management_rows(&db), after_rows);
    assert_eq!(generation_files(&root), before_files);
    assert!(!store.prepare_writable_version().unwrap());
}

#[test]
fn utxo_state_v9_upgrade_write_failure_cannot_publish_a_writable_version() {
    for old_version in [UNTAGGED_UTXO_STATE_DB_VERSION, PRE_GC2_HEADER_DB_VERSION, PRE_GC2_COMPACTION_DB_VERSION] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let path = temp.path().join("management");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(path.clone()).build().unwrap();
        drop(MultiConsensusManagementStore::new(db.clone()));
        set_fixture_version(&db, old_version);
        db.flush_wal(true).unwrap();
        let before_rows = raw_management_rows(&db);
        drop(db);

        let mut options = rocksdb::Options::default();
        options.set_max_open_files(16);
        let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, &path, false).unwrap();
        let db = Arc::new(DB::new(inner, kaspa_utils::fd_budget::acquire_guard(16).unwrap()));
        let mut store = MultiConsensusManagementStore::open_existing(db.clone());
        for _ in 0..2 {
            assert!(matches!(store.prepare_writable_version(), Err(StoreError::DbError(_))));
            assert_eq!(store.version().unwrap(), old_version);
            assert_eq!(raw_management_rows(&db), before_rows);
        }
        // A caller bypassing the daemon still cannot acquire a Factory after
        // the required durable write failed.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            factory_for_version_test(db.clone(), temp.path().join("generations"))
        }));
        assert!(result.is_err());
        assert_eq!(raw_management_rows(&db), before_rows);
        assert!(!temp.path().join("generations").exists());
    }
}

#[test]
fn utxo_state_v9_direct_factory_upgrades_before_consensus_creation() {
    for old_version in [UNTAGGED_UTXO_STATE_DB_VERSION, PRE_GC2_HEADER_DB_VERSION, PRE_GC2_COMPACTION_DB_VERSION] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        let db = open();
        drop(MultiConsensusManagementStore::new(db.clone()));
        set_fixture_version(&db, old_version);
        db.flush_wal(true).unwrap();
        let factory = factory_for_version_test(db.clone(), root.clone());
        assert_eq!(MultiConsensusManagementStore::open_existing(db.clone()).version().unwrap(), LATEST_DB_VERSION);
        assert!(!root.exists());
        drop(factory);
        drop(db);
        let store = MultiConsensusManagementStore::open_existing(open());
        assert_eq!(store.version().unwrap(), LATEST_DB_VERSION);
    }
}

#[test]
fn v11_startup_verifies_active_genesis_and_archival_consent_before_relabeling() {
    for version in [8, 9, 10, 11] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        let db = open();
        seed_v8_inventory(&db);
        set_fixture_version(&db, version);
        db.flush_wal(true).unwrap();
        let before = raw_management_rows(&db);
        let mut expected = before.clone();
        let raw = expected.get_mut(&metadata_key()).unwrap();
        let end = raw.len();
        raw[end - 4..].copy_from_slice(&LATEST_DB_VERSION.to_le_bytes());
        for key in [1, 3] {
            fs::create_dir_all(root.join(format!("consensus-{key:03}"))).unwrap();
        }

        let mut store = MultiConsensusManagementStore::open_existing(db.clone());
        let no_consent = |_: bool| -> Result<(), StoreError> {
            panic!("invalid active generation must fail before asking for approval")
        };
        assert!(store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), None, no_consent).is_err());
        assert!(!root.join("consensus-002").exists());
        assert_eq!(raw_management_rows(&db), before);

        let wal = (version == 9).then(|| temp.path().join("wal"));
        seed_active_genesis(&root, &DEVNET_GENESIS, wal.clone());
        assert!(store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::SIMNET_PARAMS), wal.as_deref(), no_consent).is_err());
        assert_eq!(raw_management_rows(&db), before);

        let mut asked = false;
        let refused = store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), wal.as_deref(), |archival| {
            assert!(archival);
            asked = true;
            assert_eq!(raw_management_rows(&db), before);
            Err(StoreError::LocalResourceUnavailable("archival change declined".into()))
        });
        assert!(asked && refused.is_err());
        assert_eq!(raw_management_rows(&db), before);
        drop(store);
        drop(db);

        let db = open();
        assert_eq!(raw_management_rows(&db), before);
        let mut store = MultiConsensusManagementStore::open_for_startup(db.clone(), &root).unwrap();
        let mut approved = false;
        let upgraded = store
            .prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), wal.as_deref(), |archival| {
                assert!(archival);
                assert_eq!(raw_management_rows(&db), before);
                approved = true;
                Ok(())
            })
            .unwrap();
        assert!(approved);
        assert_eq!(upgraded, version != LATEST_DB_VERSION);
        drop(store);
        drop(db);
        assert_eq!(raw_management_rows(&open()), expected);
    }
}

#[test]
fn v11_startup_rechecks_management_sequence_after_archival_consent() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let root = temp.path().join("generations");
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    seed_v8_inventory(&db);
    for key in [1, 3] {
        fs::create_dir_all(root.join(format!("consensus-{key:03}"))).unwrap();
    }
    seed_active_genesis(&root, &DEVNET_GENESIS, None);
    let before = raw_management_rows(&db);
    let mut store = MultiConsensusManagementStore::open_for_startup(db.clone(), &root).unwrap();
    let mut asked = false;
    let result = store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), None, |archival| {
        assert!(archival);
        asked = true;
        // Even an intervening change back to the old bytes invalidates the observation.
        set_fixture_version(&db, 9);
        db.put(metadata_key(), before.get(&metadata_key()).unwrap()).unwrap();
        Ok(())
    });
    assert!(asked && result.is_err());
    assert_eq!(raw_management_rows(&db), before);
    assert!(store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), None, |_| Ok(())).unwrap());
}

#[test]
fn v11_legacy_upgrade_preserves_unowned_generation_and_rechecks_after_approval() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let root = temp.path().join("generations");
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    seed_v8_inventory(&db);
    seed_active_genesis(&root, &DEVNET_GENESIS, None);
    let old = root.join("consensus-001");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("retained"), b"unknown history").unwrap();
    let key = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), 1u64.to_le_bytes());
    let row = db.get(key.as_ref()).unwrap().unwrap();
    db.delete(key.as_ref()).unwrap();
    let mut store = MultiConsensusManagementStore::open_for_startup(db.clone(), &root).unwrap();
    let before = raw_management_rows(&db);
    assert!(store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), None, |_| panic!("missing owner")).is_err());
    assert_eq!(raw_management_rows(&db), before);
    assert_eq!(fs::read(old.join("retained")).unwrap(), b"unknown history");
    db.put(key.as_ref(), row).unwrap();
    let before = raw_management_rows(&db);
    let active = root.join("consensus-002");
    let saved = temp.path().join("saved");
    let result = store.prepare_writable_for_startup(&root, &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), None, |_| {
        fs::rename(&active, &saved).unwrap();
        seed_active_genesis(&root, &SIMNET_GENESIS, None);
        Ok(())
    });
    assert!(result.is_err());
    assert!(saved.is_dir());
    assert_eq!(raw_management_rows(&db), before);
}

#[test]
fn v11_direct_factory_refuses_wrong_network_before_upgrading_or_reclaiming() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let root = temp.path().join("generations");
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    seed_v8_inventory(&db);
    for key in [1, 3] {
        fs::create_dir_all(root.join(format!("consensus-{key:03}"))).unwrap();
    }
    seed_active_genesis(&root, &SIMNET_GENESIS, None);
    let files = generation_files(&root);
    for version in [8, 9, 10, 11] {
        set_fixture_version(&db, version);
        let before = raw_management_rows(&db);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| factory_for_version_test(db.clone(), root.clone())));
        assert!(result.is_err());
        assert_eq!(raw_management_rows(&db), before);
        assert_eq!(generation_files(&root), files);
    }
}

#[test]
fn utxo_state_v9_direct_factory_rejects_incompatible_versions_before_cleanup() {
    for version in [UNTAGGED_UTXO_STATE_DB_VERSION - 1, LATEST_DB_VERSION + 1] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        seed_v8_inventory(&db);
        let store = MultiConsensusManagementStore::new(db.clone());
        for key in 1u8..=3 {
            let path = root.join(format!("consensus-{key:03}"));
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("utxo-state"), [key; 4096]).unwrap();
        }
        assert!(store.is_archival_node().unwrap());
        set_fixture_version(&db, version);
        let mut store = MultiConsensusManagementStore::open_existing(db.clone());
        db.flush_wal(true).unwrap();
        let before_rows = raw_management_rows(&db);
        let before_files = generation_files(&root);
        if version > LATEST_DB_VERSION {
            assert!(store.should_upgrade().is_err());
        }
        assert!(store.prepare_writable_version().is_err());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| factory_for_version_test(db.clone(), root.clone())));
        assert!(result.is_err());
        assert_eq!(MultiConsensusManagementStore::open_existing(db.clone()).version().unwrap(), version);
        assert_eq!(raw_management_rows(&db), before_rows);
        assert_eq!(generation_files(&root), before_files);
    }
}

#[test]
fn gc2_header_v10_upgrade_from_v9_changes_only_metadata_and_reopens_cold() {
    check_cold_upgrade(PRE_GC2_HEADER_DB_VERSION);
}

#[test]
fn gc2_v11_writer_fence_precedes_packed_rows_and_keeps_the_entire_v10_inventory() {
    assert_eq!(LATEST_DB_VERSION, 11);
    check_cold_upgrade(PRE_GC2_COMPACTION_DB_VERSION);
}

fn check_cold_upgrade(version: u32) {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    let db = open();
    let mut before = seed_v8_inventory(&db);
    before.version = version;
    db.put(metadata_key(), bincode::serialize(&before).unwrap()).unwrap();
    db.flush_wal(true).unwrap();
    let before_rows = raw_management_rows(&db);
    let mut store = MultiConsensusManagementStore::open_existing(db.clone());
    assert_eq!(store.version().unwrap(), version);
    assert!(store.prepare_writable_version().unwrap());
    assert_eq!(store.version().unwrap(), LATEST_DB_VERSION);
    assert_metadata_identity(&before, &read_metadata(&db));
    let after_rows = raw_management_rows(&db);
    assert_eq!(after_rows.len(), before_rows.len());
    for (key, value) in before_rows {
        if key != metadata_key() {
            assert_eq!(after_rows.get(&key), Some(&value));
        }
    }
    assert!(!store.prepare_writable_version().unwrap());
    drop(store);
    drop(db);
    let db = open();
    let store = MultiConsensusManagementStore::open_existing(db.clone());
    assert_eq!(store.version().unwrap(), LATEST_DB_VERSION);
    assert_eq!(store.active_consensus_dir_name().unwrap().as_deref(), Some("consensus-002"));
    assert_metadata_identity(&before, &read_metadata(&db));
    assert_eq!(raw_management_rows(&db), after_rows);
}

#[test]
fn v11_upgrade_interruption_and_factory_retry_preserve_every_generation_and_property_byte() {
    const FIXTURE: &str = "LLMARKET_TEST_DB11_INTERRUPTION";
    const PHASE: &str = "LLMARKET_TEST_DB11_AFTER_SYNC";
    if let Some(path) = std::env::var_os(FIXTURE) {
        let path = PathBuf::from(path);
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(path.join("management"))
            .with_create_if_missing(false).build().unwrap();
        let mut store = MultiConsensusManagementStore::open_for_startup(db, &path.join("generations")).unwrap();
        assert!(store.should_upgrade().unwrap());
        if std::env::var_os(PHASE).is_some() {
            assert!(store.prepare_writable_for_startup(&path.join("generations"), &Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS), None, |_| Ok(())).unwrap());
        }
        // No database drop, clean close or explicit flush outside the real gate.
        std::process::exit(42);
    }
    for version in [8, 9, 10] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        let db = open();
        let mut seed = seed_v8_inventory(&db);
        seed.version = version;
        seed.props.insert(b"open-liability".to_vec(), vec![9; 64]);
        db.put(metadata_key(), bincode::serialize(&seed).unwrap()).unwrap();
        db.flush_wal(true).unwrap();
        let mut expected = raw_management_rows(&db);
        drop(db);
        for key in 1..=3 {
            let dir = root.join(format!("consensus-{key:03}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("retained"), [key as u8; 64]).unwrap();
        }
        seed_active_genesis(&root, &DEVNET_GENESIS, None);
        let journals = temp.path().join("independent");
        fs::create_dir(&journals).unwrap();
        fs::write(journals.join("signed"), [7; 64]).unwrap();
        fs::write(journals.join("exposure"), [8; 64]).unwrap();
        let protected = (generation_files(&root), generation_files(&journals));
        for after in [false, true] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", std::thread::current().name().unwrap()]).env(FIXTURE, temp.path()).env_remove(PHASE);
            if after {
                child.env(PHASE, "1");
                let raw = expected.get_mut(&metadata_key()).unwrap();
                let end = raw.len();
                raw[end - 4..].copy_from_slice(&LATEST_DB_VERSION.to_le_bytes());
            }
            assert_eq!(child.status().unwrap().code(), Some(42));
            let db = open();
            assert_eq!(raw_management_rows(&db), expected);
            assert_eq!((generation_files(&root), generation_files(&journals)), protected);
        }
        let db = open();
        let _factory = factory_for_version_test(db.clone(), root.clone());
        assert_eq!(raw_management_rows(&db), expected);
        assert_eq!((generation_files(&root), generation_files(&journals)), protected);
    }
}

#[test]
fn v11_refuses_legacy_marker_or_missing_and_malformed_metadata_before_initialization() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let root = temp.path().join("generations");
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    let check = || {
        let before = raw_management_rows(&db);
        assert!(MultiConsensusManagementStore::open_for_startup(db.clone(), &root).is_err());
        assert_eq!(raw_management_rows(&db), before);
    };
    db.put(b"multi-consensus-metadata-key", b"obsolete").unwrap();
    check();
    db.delete(b"multi-consensus-metadata-key").unwrap();
    fs::create_dir_all(root.join("consensus-001")).unwrap();
    check();
    fs::remove_dir(root.join("consensus-001")).unwrap();
    let seed = seed_v8_inventory(&db);
    db.delete(metadata_key()).unwrap();
    check();
    let mut raw = bincode::serialize(&seed).unwrap();
    raw.push(0);
    db.put(metadata_key(), &raw).unwrap();
    check();
    db.put(metadata_key(), &raw[..raw.len() - 2]).unwrap();
    check();
    let mut alias = seed;
    alias.staging_consensus_key = alias.current_consensus_key;
    db.put(metadata_key(), bincode::serialize(&alias).unwrap()).unwrap();
    check();
}

#[test]
fn stale_management_handle_cannot_revert_the_v11_writer_or_republish_an_old_staging_pointer() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    seed_v8_inventory(&db);
    let mut stale = MultiConsensusManagementStore::open_existing(db.clone());
    assert_eq!(stale.version().unwrap(), 8);
    assert!(stale.set_is_archival_node(false).is_err());
    assert_eq!(stale.version().unwrap(), 8);
    let mut writer = MultiConsensusManagementStore::open_existing(db.clone());
    assert!(writer.prepare_writable_version().unwrap());
    writer.cancel_staging_consensus().unwrap();
    stale.set_is_archival_node(false).unwrap();
    let after = read_metadata(&db);
    assert_eq!(after.version, LATEST_DB_VERSION);
    assert_eq!(after.current_consensus_key, Some(2));
    assert_eq!(after.staging_consensus_key, None);
    assert!(!after.is_archival_node);
    assert!(stale.save_new_active_consensus(ConsensusEntry::from_key(3)).is_err());
    assert_eq!(read_metadata(&db), after);
}

#[test]
fn v11_rejects_inconsistent_generation_rows_before_upgrade_or_reset() {
    for version in [8, 9, 10, 11] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        seed_v8_inventory(&db);
        set_fixture_version(&db, version);
        let mut store = MultiConsensusManagementStore::open_existing(db.clone());
        let reject = || {
            let before = raw_management_rows(&db);
            let mut writer = MultiConsensusManagementStore::open_existing(db.clone());
            assert!(writer.check_explicit_reset().is_err());
            assert!(writer.prepare_writable_version().is_err());
            assert_eq!(raw_management_rows(&db), before);
        };
        for key in 1u64..=3 {
            let row = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), key.to_le_bytes());
            let original = db.get(row.as_ref()).unwrap().unwrap();
            let mut trailing = original.clone();
            trailing.push(1);
            db.put(row.as_ref(), trailing).unwrap();
            reject();
            let foreign = ConsensusEntry::new(key, "consensus-099".into(), 1_000 + key);
            db.put(row.as_ref(), bincode::serialize(&foreign).unwrap()).unwrap();
            reject();
            if key == 2 || (key == 3 && version < LATEST_DB_VERSION) {
                db.delete(row.as_ref()).unwrap();
                reject();
            }
            db.put(row.as_ref(), original).unwrap();
        }
        let bad = DbKey::new(DatabaseStorePrefixes::ConsensusEntries.as_ref(), [1u8; 7]);
        db.put(bad.as_ref(), bincode::serialize(&ConsensusEntry::from_key(1)).unwrap()).unwrap();
        reject();
        db.delete(bad.as_ref()).unwrap();
        let original = read_metadata(&db);
        let mut orphaned = original.clone();
        orphaned.current_consensus_key = None;
        db.put(metadata_key(), bincode::serialize(&orphaned).unwrap()).unwrap();
        reject();
        let mut wrong_high_water = original.clone();
        wrong_high_water.max_key_used += 1;
        db.put(metadata_key(), bincode::serialize(&wrong_high_water).unwrap()).unwrap();
        reject();
        db.put(metadata_key(), bincode::serialize(&original).unwrap()).unwrap();
        assert!(store.check_explicit_reset().is_ok());
        assert_eq!(store.prepare_writable_version().unwrap(), version < LATEST_DB_VERSION);
    }
}

#[test]
fn independent_management_readers_observe_committed_version_mode_and_staging() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    seed_v8_inventory(&db);
    let reader = MultiConsensusManagementStore::open_existing(db.clone());
    let mut writer = MultiConsensusManagementStore::open_existing(db);
    assert_eq!(reader.version().unwrap(), 8);
    assert!(reader.should_upgrade().unwrap());
    assert!(reader.is_archival_node().unwrap());
    assert!(reader.try_staging_consensus_entry().unwrap().is_some());
    writer.prepare_writable_version().unwrap();
    writer.set_is_archival_node(false).unwrap();
    writer.cancel_staging_consensus().unwrap();
    assert_eq!(reader.version().unwrap(), LATEST_DB_VERSION);
    assert!(!reader.should_upgrade().unwrap());
    assert!(!reader.is_archival_node().unwrap());
    assert!(reader.try_staging_consensus_entry().unwrap().is_none());
    assert_eq!(reader.active_consensus_dir_name().unwrap().as_deref(), Some("consensus-002"));
}

#[test]
fn concurrent_management_writers_allocate_once_and_retain_archival_change() {
    use std::sync::Barrier;
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let open = || ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    let db = open();
    let before = seed_v8_inventory(&db);
    let mut store = MultiConsensusManagementStore::open_existing(db.clone());
    store.prepare_writable_version().unwrap();
    store.cancel_staging_consensus().unwrap();
    drop(store);
    let barrier = Arc::new(Barrier::new(3));
    let handles = (0..3).map(|index| {
        let barrier = barrier.clone();
        let mut writer = MultiConsensusManagementStore::open_existing(db.clone());
        std::thread::spawn(move || {
            barrier.wait();
            if index == 0 {
                writer.set_is_archival_node(false).unwrap();
                false
            } else {
                writer.new_staging_consensus_entry().is_ok()
            }
        })
    }).collect::<Vec<_>>();
    assert_eq!(handles.into_iter().map(|handle| handle.join().unwrap()).filter(|&allocated| allocated).count(), 1);
    drop(db);
    let db = open();
    let after = read_metadata(&db);
    assert_eq!(after.max_key_used, 4);
    assert_eq!(after.current_consensus_key, Some(2));
    assert_eq!(after.staging_consensus_key, Some(4));
    assert_eq!(after.props, before.props);
    assert!(!after.is_archival_node);
    assert_eq!(after.version, LATEST_DB_VERSION);
}

#[test]
fn reset_preflight_and_ordinary_stage_changes_honor_every_gc2_recovery_intent() {
    let temp = kaspa_database::utils::get_kaspa_tempdir();
    let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
    let mut metadata = seed_v8_inventory(&db);
    let mut store = MultiConsensusManagementStore::open_existing(db.clone());
    for version in [7, LATEST_DB_VERSION + 1] {
        set_fixture_version(&db, version);
        assert!(store.check_explicit_reset().is_err());
        assert!(store.active_consensus_dir_name().is_err());
        assert!(store.try_staging_consensus_entry().is_err());
        assert_eq!(store.version().unwrap(), version);
    }
    metadata.version = LATEST_DB_VERSION;
    for intent in ["pending", "checking", "discard", "verified", "retiring"] {
        let mut frozen = metadata.clone();
        frozen.props.insert(format!("gc2/recovery/{intent}/v1").into_bytes(), vec![1]);
        db.put(metadata_key(), bincode::serialize(&frozen).unwrap()).unwrap();
        let before = raw_management_rows(&db);
        assert!(store.check_explicit_reset().is_err());
        assert!(store.cancel_staging_consensus().is_err());
        assert!(store.new_staging_consensus_entry().is_err());
        assert_eq!(raw_management_rows(&db), before);
    }
}
