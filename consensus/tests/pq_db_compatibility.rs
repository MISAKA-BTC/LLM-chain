//! DB v8/v9/v10 -> v11 compatibility through the public management and Factory APIs.
//! The fixture layout is the immutable v8 bincode schema; no production fields
//! are exposed for tests. These tests use real RocksDB files and cold reopen.
use kaspa_consensus::consensus::factory::{
    ConsensusEntry, Factory, LATEST_DB_VERSION, MultiConsensusManagementStore, PRE_GC2_COMPACTION_DB_VERSION, PRE_GC2_HEADER_DB_VERSION, UNTAGGED_UTXO_STATE_DB_VERSION,
};
use kaspa_consensus_core::{config::Config, mining_rules::MiningRules};
use kaspa_consensus_notify::root::ConsensusNotificationRoot;
use kaspa_database::{
    prelude::{ConnBuilder, DB, DbKey, RocksDbPreset, StoreError},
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

fn factory_for_version_test(db: Arc<DB>, root: PathBuf) -> Factory {
    let (tx, _rx) = async_channel::unbounded();
    Factory::new(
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
        let mut store = MultiConsensusManagementStore::new(db.clone());
        store.set_version(old_version).unwrap();
        db.flush_wal(true).unwrap();
        let before_rows = raw_management_rows(&db);
        drop(store);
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
        let mut store = MultiConsensusManagementStore::new(db.clone());
        store.set_version(old_version).unwrap();
        db.flush_wal(true).unwrap();
        drop(store);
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
fn utxo_state_v9_direct_factory_rejects_incompatible_versions_before_cleanup() {
    for version in [UNTAGGED_UTXO_STATE_DB_VERSION - 1, LATEST_DB_VERSION + 1] {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let root = temp.path().join("generations");
        let db = ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join("management")).build().unwrap();
        seed_v8_inventory(&db);
        let mut store = MultiConsensusManagementStore::new(db.clone());
        for key in 1u8..=3 {
            let path = root.join(format!("consensus-{key:03}"));
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("utxo-state"), [key; 4096]).unwrap();
        }
        store.set_is_archival_node(true);
        store.set_version(version).unwrap();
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
