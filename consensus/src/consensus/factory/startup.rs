//! Existing generations must be readable and belong to this network before
//! the management writer fence can be advanced, including direct Factory use.
use super::*;
use crate::model::stores::headers::{DbHeadersStore, HeaderStoreReader};
use kaspa_consensus_core::BlockHash;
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
        genesis: BlockHash,
        wal_dir: Option<&Path>,
        approve: impl FnOnce(bool) -> StoreResult<()>,
    ) -> StoreResult<bool> {
        let _generation = self.generation_guard();
        let sequence = self.db.latest_sequence_number();
        let metadata = self.readable_metadata()?;
        self.validate_inventory_for_open(&metadata, metadata.version == LATEST_DB_VERSION)?;
        let inspect = || -> StoreResult<()> {
            self.check_registered_directories(root)?;
            if let Some(active) = metadata.current_consensus_key {
                let name = self.checked_entry(active)?.directory_name;
                inspect_genesis(&root.join(&name), wal_dir.map(|base| base.join(&name)), genesis)?;
            }
            Ok(())
        };
        inspect()?;
        approve(metadata.is_archival_node)?;
        // Filesystem changes do not advance the management sequence. Reopen
        // before an irreversible legacy upgrade after possible user input.
        if metadata.version != LATEST_DB_VERSION {
            inspect()?;
        }
        // The operator callback can take time or re-enter through another
        // handle. A changed inventory must go through the entire check again.
        if self.db.latest_sequence_number() != sequence {
            return Err(unavailable("management inventory changed during startup preflight"));
        }
        self.prepare_writable_version()
    }
}

fn inspect_genesis(dir: &Path, wal: Option<PathBuf>, expected: BlockHash) -> StoreResult<()> {
    if !fs::symlink_metadata(dir).map_err(unavailable)?.is_dir() {
        return Err(StoreError::DataInconsistency("invalid active consensus directory".into()));
    }
    let guard = kaspa_utils::fd_budget::acquire_guard(32).map_err(unavailable)?;
    let mut options = rocksdb::Options::default();
    options.set_max_open_files(32);
    if let Some(path) = wal {
        // Match ConnBuilder's per-generation WAL path without creating it.
        if !fs::symlink_metadata(&path).map_err(unavailable)?.is_dir() {
            return Err(StoreError::DataInconsistency("invalid generation WAL directory".into()));
        }
        options.set_wal_dir(path);
    }
    let inner = rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options, dir, false)?;
    let headers = DbHeadersStore::new(Arc::new(DB::new(inner, guard)), CachePolicy::Empty, CachePolicy::Empty);
    let header = headers.get_header(expected)?;
    header.check_gc2_extension_shape().map_err(|error| StoreError::DataInconsistency(error.to_string()))?;
    if header.hash != expected || kaspa_consensus_core::hashing::header::hash(&header) != expected {
        return Err(StoreError::DataInconsistency("active generation genesis mismatch".into()));
    }
    Ok(())
}
