use rocksdb::{DBWithThreadMode, MultiThreaded};
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;

pub use conn_builder::ConnBuilder;
use kaspa_utils::fd_budget::FDGuard;
pub use rocksdb_preset::{DEFAULT_PRESET_CONSENSUS_BLOCK_CACHE_BYTES, RocksDbPreset};

mod conn_builder;
mod rocksdb_preset;
mod storage_bounds;
pub use storage_bounds::StorageDbBounds;

/// The DB type used for Kaspad stores
pub struct DB {
    inner: DBWithThreadMode<MultiThreaded>,
    // Struct fields are dropped in declaration order. Keep this immediately
    // after inner and before the fd guard, scratch directory and other owners.
    after_inner: AfterInner,
    _fd_guard: FDGuard,
    pub(crate) pruning_scratch: Option<crate::pruning_scratch::PruningScratch>,
    native_single_directory_quota_path: Option<PathBuf>,
    // Keep last. A Weak<DB> alone expires *before* inner finishes closing.
    open_lifetime: std::sync::Arc<()>,
}

struct AfterInner(u64);

impl AfterInner {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        kaspa_utils::shutdown_trace::record(format_args!("event=db_open db={id}"));
        Self(id)
    }
}

impl Drop for DB {
    fn drop(&mut self) {
        kaspa_utils::shutdown_trace::record(format_args!("event=db_drop_begin db={}", self.after_inner.0));
    }
}

impl Drop for AfterInner {
    fn drop(&mut self) {
        // A panic during unwinding is not evidence of a clean close.
        kaspa_utils::shutdown_trace::record(format_args!(
            "event=db_inner_dropped db={} panicking={}",
            self.0,
            std::thread::panicking()
        ));
    }
}

impl DB {
    /// Non-owning generation fence for directory cleanup. Never upgrade this
    /// marker to hold a DB open. Observe it only after the last owner releases.
    pub fn open_lifetime(&self) -> std::sync::Weak<()> {
        std::sync::Arc::downgrade(&self.open_lifetime)
    }

    /// Correlate the DB handle with its workers, never with a persistent epoch.
    pub fn shutdown_trace_id(&self) -> u64 {
        self.after_inner.0
    }

    /// Provenance is set only by this crate's audited factory with no external
    /// WAL path. An arbitrary RocksDB opened through DB::new remains unknown.
    pub(super) fn new_from_native_directory_factory_v1(
        inner: DBWithThreadMode<MultiThreaded>,
        fd_guard: FDGuard,
        single_directory: bool,
    ) -> Self {
        let native_single_directory_quota_path = single_directory.then(|| inner.path().to_path_buf());
        Self {
            inner,
            after_inner: AfterInner::new(),
            _fd_guard: fd_guard,
            pruning_scratch: None,
            native_single_directory_quota_path,
            open_lifetime: Default::default(),
        }
    }
    pub fn native_single_directory_quota_path_v1(&self) -> Option<&std::path::Path> {
        self.native_single_directory_quota_path.as_deref().filter(|path| *path == self.inner.path())
    }

    pub fn new(inner: DBWithThreadMode<MultiThreaded>, fd_guard: FDGuard) -> Self {
        Self {
            inner,
            after_inner: AfterInner::new(),
            _fd_guard: fd_guard,
            pruning_scratch: None,
            native_single_directory_quota_path: None,
            open_lifetime: Default::default(),
        }
    }
}

impl DerefMut for DB {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.native_single_directory_quota_path = None;
        &mut self.inner
    }
}

impl Deref for DB {
    type Target = DBWithThreadMode<MultiThreaded>;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

/// Deletes an existing DB if it exists
pub fn delete_db(db_dir: PathBuf) {
    if !db_dir.exists() {
        return;
    }
    let options = rocksdb::Options::default();
    let path = db_dir.to_str().unwrap();
    <DBWithThreadMode<MultiThreaded>>::destroy(&options, path).expect("DB is expected to be deletable");
}

#[cfg(test)]
mod shutdown_tests {
    use super::ConnBuilder;
    use std::sync::Arc;

    #[test]
    fn shutdown_reopen_only_after_the_last_db_owner_is_released() {
        let dir = tempfile::tempdir().unwrap();
        let open = || ConnBuilder::default().with_db_path(dir.path().join("db")).with_files_limit(10).try_build();
        let db = open().unwrap();
        let first = db.shutdown_trace_id();
        let lifetime = db.open_lifetime();
        db.put(b"before-stop", b"committed").unwrap();
        let worker = Arc::clone(&db);
        drop(db);
        assert!(open().is_err());
        assert_eq!(worker.shutdown_trace_id(), first);
        assert_eq!(lifetime.strong_count(), 1);
        drop(worker);
        assert_eq!(lifetime.strong_count(), 0);
        let reopened = open().unwrap();
        assert_ne!(reopened.shutdown_trace_id(), first);
        assert_eq!(reopened.get(b"before-stop").unwrap().as_deref(), Some(b"committed".as_slice()));
    }
}
