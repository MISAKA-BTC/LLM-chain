//! Existing generations must be readable and belong to this network before
//! the management writer fence can be advanced, including direct Factory use.
use super::*;
use crate::model::stores::headers::{DbHeadersStore, HeaderStoreReader};
use std::path::Path;

fn unavailable(error: impl std::fmt::Display) -> StoreError {
    StoreError::LocalResourceUnavailable(error.to_string())
}

impl MultiConsensusMetadata {
    fn unused_prefix_generation(&self) -> bool {
        self.version == LATEST_DB_VERSION && self.max_key_used == 0
            && self.current_consensus_key.is_none() && self.staging_consensus_key.is_none()
            && !self.recovery_owns_generation()
    }

    pub(super) fn check_prefix_inventory(&self, config: &Config, wal_dir: Option<&Path>) -> StoreResult<()> {
        if config.params.isolated_gc2_profile().is_some_and(|p| p.isolated_prefix_end().is_some())
            && (!config.params.is_paid_devnet() || !config.is_archival || wal_dir.is_some()
                || !self.unused_prefix_generation()
                || crate::model::stores::gc2_bootstrap::recovery::using_pinned_generation(&config.params))
        {
            return Err(unavailable("isolated P2 prefix requires a fresh local archive without recovery"));
        }
        Ok(())
    }
}

impl MultiConsensusManagementStore {
    /// A missing row is not a retirement certificate. A crash during ordinary
    /// cleanup can leave a row without a directory, never the reverse. GC2
    /// detached copies have their own names and journal in gc2_recovery.
    pub(super) fn check_registered_directories(&self, root: &Path) -> StoreResult<()> {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(unavailable(error)),
        };
        for entry in entries {
            let entry = entry.map_err(unavailable)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some(suffix) = name.strip_prefix("consensus-") else { continue };
            let Some(key) = suffix.parse::<u64>().ok().filter(|key| *key != 0 && name == format!("consensus-{key:03}")) else {
                return Err(StoreError::DataInconsistency(format!("unrecognized generation path {name}")));
            };
            // Read the row directly, not a cache populated before another
            // management handle retired a generation.
            self.checked_entry(key)?;
            if !entry.file_type().map_err(unavailable)?.is_dir() {
                return Err(StoreError::DataInconsistency(format!("expected a generation directory at {name}")));
            }
        }
        Ok(())
    }

    pub fn prepare_writable_for_startup(
        &mut self,
        root: &Path,
        config: &Config,
        wal_dir: Option<&Path>,
        approve: impl FnOnce(bool) -> StoreResult<()>,
    ) -> StoreResult<bool> {
        let _generation = self.generation_guard();
        let sequence = self.db.latest_sequence_number();
        let metadata = self.readable_metadata()?;
        metadata.check_prefix_inventory(config, wal_dir)?;
        self.validate_inventory_for_open(&metadata, metadata.version == LATEST_DB_VERSION)?;
        let inspect = || -> StoreResult<Option<mainnet_history::HistoryWrite>> {
            self.check_registered_directories(root)?;
            let active = if let Some(key) = metadata.current_consensus_key {
                let name = self.checked_entry(key)?.directory_name;
                Some(inspect_genesis(&root.join(name), wal_dir, config)?)
            } else {
                if !metadata.recovery_owns_generation() {
                    if metadata.staging_consensus_key.is_some() {
                        return Err(StoreError::DataInconsistency("no active generation for staging inventory".into()));
                    }
                    Self::check_empty_root(root)?;
                }
                None
            };
            if metadata.version < LATEST_DB_VERSION && metadata.recovery_owns_generation() {
                gc2_recovery::preflight_upgrade(&metadata, active.as_deref(), config, root, wal_dir.is_some())
                    .map_err(|e| StoreError::LocalResourceUnavailable(format!("cannot admit GC2 recovery upgrade: {e}")))?;
            }
            mainnet_history::pending(&metadata, config, active.as_ref())
        };
        let mut history = inspect()?;
        approve(metadata.is_archival_node)?;
        // Filesystem changes do not advance the management sequence. Reopen
        // before an irreversible legacy upgrade after possible user input.
        if metadata.version != LATEST_DB_VERSION || history.is_some() || mainnet_history::managed(config) {
            history = inspect()?;
        }
        // The operator callback can take time or re-enter through another
        // handle. A changed inventory must go through the entire check again.
        if self.db.latest_sequence_number() != sequence {
            return Err(unavailable("management inventory changed during startup preflight"));
        }
        let upgraded = self.prepare_writable_version()?;
        if let Some(bytes) = history {
            self.record_mainnet_history(bytes)?;
        }
        Ok(upgraded)
    }
}

pub(super) fn inspect_genesis(dir: &Path, wal: Option<&Path>, config: &Config) -> StoreResult<Arc<DB>> {
    let db = gc2_recovery::read_local_with_wal(dir, wal).map_err(|error| match error.kind() {
        std::io::ErrorKind::InvalidData => StoreError::DataInconsistency(error.to_string()),
        _ => unavailable(error),
    })?;
    check_genesis(&db, config)?;
    Ok(db)
}

pub(super) fn check_genesis(db: &Arc<DB>, config: &Config) -> StoreResult<()> {
    let expected = config.genesis.hash;
    let headers = DbHeadersStore::new(db.clone(), CachePolicy::Empty, CachePolicy::Empty);
    let header = headers.get_header(expected).map_err(|error| match error {
        StoreError::KeyNotFound(_) => StoreError::DataInconsistency("generation lacks the expected network Genesis".into()),
        other => other,
    })?;
    header.check_gc2_extension_shape().map_err(|error| StoreError::DataInconsistency(error.to_string()))?;
    if header.hash != expected
        || kaspa_consensus_core::hashing::header::hash(&header) != expected
        || header.as_ref() != &kaspa_consensus_core::header::Header::from(&config.genesis)
    {
        return Err(StoreError::DataInconsistency("active generation genesis mismatch".into()));
    }
    Ok(())
}

#[test]
fn initial_prefix_refuses_prior_generation_and_recovery_intents_before_open() {
    let fresh = MultiConsensusMetadata::default;
    assert!(fresh().unused_prefix_generation());
    for prior in [
        MultiConsensusMetadata { version: LATEST_DB_VERSION - 1, ..fresh() },
        MultiConsensusMetadata { current_consensus_key: Some(1), ..fresh() },
        MultiConsensusMetadata { staging_consensus_key: Some(1), ..fresh() },
        MultiConsensusMetadata { max_key_used: 1, ..fresh() },
    ] {
        assert!(!prior.unused_prefix_generation());
    }
    for key in [gc2_recovery::PENDING, gc2_recovery::CHECKING, gc2_recovery::VERIFIED, gc2_recovery::RETIRING, gc2_recovery::DISCARD] {
        let mut prior = fresh();
        prior.props.insert(key.to_vec(), vec![]);
        assert!(!prior.unused_prefix_generation());
    }
}
