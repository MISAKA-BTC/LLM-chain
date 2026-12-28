//! Existing generations must be readable and belong to this network before
//! the management writer fence can be advanced, including direct Factory use.
use super::*;
use crate::model::stores::headers::{DbHeadersStore, HeaderStoreReader};
use std::path::Path;

fn unavailable(error: impl std::fmt::Display) -> StoreError {
    StoreError::LocalResourceUnavailable(error.to_string())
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
