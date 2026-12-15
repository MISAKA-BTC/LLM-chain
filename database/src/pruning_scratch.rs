//! Temporary RocksDB generations used to construct or verify a pruning history.
use crate::prelude::{ConnBuilder, DB, StorageDbBounds};
use kaspa_utils::storage_budget;
use std::{fs, io, path::Path, sync::Arc, time::Duration};
use tempfile::TempDir;

const PREFIX: &str = "pruning-db-";
#[cfg(unix)]
const OWNER: &str = ".misaka-pruning-owner-v1";

pub(crate) struct PruningScratch {
    // Remove the directory before releasing its owner lock.
    _directory: TempDir,
    #[cfg(unix)]
    _owner: fs::File,
    _reservation: Option<storage_budget::StorageReservation>,
}

#[cfg(unix)]
fn lock(file: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: file owns this descriptor for the duration of the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn open() -> io::Result<Arc<DB>> {
    let budget = storage_budget::global();
    let base = match budget {
        Some(b) => b.root().join(storage_budget::STORAGE_TMP_DIR),
        None => std::env::temp_dir().join("rusty-kaspa"),
    };
    open_in(&base, budget)
}

/// Planned transient reservation for one capped proof DB. Use the same
/// settings as `open` to check the configured allowance before IBD starts.
pub fn required_budget_bytes() -> u64 {
    StorageDbBounds::PRUNING_SCRATCH.transient_bound()
}

fn open_in(base: &Path, budget: Option<&Arc<storage_budget::StorageBudget>>) -> io::Result<Arc<DB>> {
    // Proof construction can hold consensus locks. Reserve from the last scan
    // without invoking reclaim callbacks that may need the same locks.
    let bounds = budget.map(|_| StorageDbBounds::PRUNING_SCRATCH);
    let reservation = budget
        .map(|b| b.reserve(storage_budget::StorageCategory::IbdSpill, required_budget_bytes()))
        .transpose()
        .map_err(io::Error::other)?;
    if let Some(hold) = &reservation {
        hold.check_fresh_allocation(base).map_err(io::Error::other)?;
    }
    fs::create_dir_all(base)?;
    let directory = tempfile::Builder::new().prefix(PREFIX).tempdir_in(base)?;
    #[cfg(unix)]
    let owner = {
        let file = fs::File::create_new(directory.path().join(".opening"))?;
        lock(&file)?;
        fs::rename(directory.path().join(".opening"), directory.path().join(OWNER))?;
        file
    };
    let mut db = ConnBuilder::default()
        .with_files_limit(10)
        .with_storage_bounds(bounds)
        .with_db_path(directory.path().join("db"))
        .try_build()?;
    Arc::get_mut(&mut db).expect("new database has a single owner").pruning_scratch = Some(PruningScratch {
        _directory: directory,
        #[cfg(unix)]
        _owner: owner,
        _reservation: reservation,
    });
    Ok(db)
}

/// Reclaim only identified generations after their process has released the owner lock.
/// Platforms without this lock still clean their own scratch on normal return.
#[cfg(unix)]
pub fn reclaim(base: &Path, horizon: Duration) -> u64 {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let Ok(entries) = fs::read_dir(base) else { return 0 };
    let mut freed = 0u64;
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(PREFIX) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        let Ok(owner) = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path.join(OWNER))
        else {
            continue;
        };
        let old = owner
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= horizon);
        if old && lock(&owner).is_ok() {
            // A second reclaimer may have already removed this generation while
            // we held its open file. Never act on a replacement directory.
            let Ok(held) = owner.metadata() else { continue };
            let Ok(current) = fs::symlink_metadata(path.join(OWNER)) else { continue };
            if (held.dev(), held.ino()) != (current.dev(), current.ino()) {
                continue;
            }
            let size = storage_budget::disk_usage(&path);
            if fs::remove_dir_all(path).is_ok() {
                freed = freed.saturating_add(size);
            }
        }
    }
    freed
}

#[cfg(not(unix))]
pub fn reclaim(_base: &Path, _horizon: Duration) -> u64 {
    0
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn scratch_rechecks_physical_space_with_an_inflight_producer_before_creating_any_files() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use storage_budget::{StorageBudget, StorageBudgetConfig, StorageCategory, StorageRefusal, StorageRefusalReason};

        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("storage-tmp");
        let config = StorageBudgetConfig::for_cap(root.path().to_owned(), 8_000_000_000);
        let quote = 1 << 20;
        let needed = config.physical_margin_bytes + required_budget_bytes() + quote;
        let free = Arc::new(AtomicU64::new(40_000_000_000));
        let probe = free.clone();
        let budget = StorageBudget::with_probe(
            config,
            Arc::new(move |_| {
                let available = probe.load(Ordering::SeqCst);
                (available != 0).then_some(available)
            }),
        );
        budget.assign_path(base.clone(), StorageCategory::IbdSpill);
        let producer = budget.reserve(StorageCategory::PalwRetained, quote).unwrap();
        let before = budget.snapshot();
        for (available, reason) in [(needed - 1, StorageRefusalReason::PhysicalVolume), (0, StorageRefusalReason::UnknownVolume)] {
            free.store(available, Ordering::SeqCst);
            let error = open_in(&base, Some(&budget)).err().expect("scratch must refuse before opening");
            assert_eq!(error.get_ref().unwrap().downcast_ref::<StorageRefusal>().unwrap().reason, reason);
            assert!(!base.exists());
            assert_eq!(budget.snapshot().reserved, before.reserved);
            assert_eq!(budget.snapshot().physical_free, before.physical_free);
        }
        free.store(needed, Ordering::SeqCst);
        let db = open_in(&base, Some(&budget)).unwrap();
        assert_eq!(budget.snapshot().reserved[StorageCategory::IbdSpill.index()], required_budget_bytes());
        // Keep a scan of the old directory after its final owner has gone.
        free.store(40_000_000_000, Ordering::SeqCst);
        budget.refresh_measurement();
        assert!(budget.snapshot().scanned[StorageCategory::IbdSpill.index()] > 0);
        drop(db);
        assert_eq!(budget.snapshot().reserved, before.reserved);
        // A new, still unwritten spill cannot be credited for the old directory.
        let other = budget.reserve(StorageCategory::IbdSpill, quote).unwrap();
        free.store(needed + quote - 1, Ordering::SeqCst);
        let error = open_in(&base, Some(&budget)).err().expect("the previous directory cannot fund a new DB");
        assert_eq!(error.get_ref().unwrap().downcast_ref::<StorageRefusal>().unwrap().reason, StorageRefusalReason::PhysicalVolume);
        assert_eq!(budget.snapshot().reserved[StorageCategory::IbdSpill.index()], quote);
        free.store(needed + quote, Ordering::SeqCst);
        drop(open_in(&base, Some(&budget)).unwrap());
        drop(other);
        assert_eq!(budget.snapshot().reserved, before.reserved);
        drop(producer);
        assert_eq!(budget.snapshot().reserved[StorageCategory::PalwRetained.index()], 0);
    }

    #[test]
    fn scratch_reserves_before_open_and_releases_with_last_db_reference() {
        use storage_budget::{StorageBudget, StorageBudgetConfig, StorageCategory};
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("storage-tmp");
        let mut cfg = StorageBudgetConfig::for_cap(root.path().to_owned(), 30_000_000_000);
        let amount = required_budget_bytes();
        cfg.budgets[StorageCategory::IbdSpill.index()] = amount;
        let budget = StorageBudget::with_probe(cfg, Arc::new(|_| Some(40_000_000_000)));
        budget.assign_path(base.clone(), StorageCategory::IbdSpill);
        budget.refresh();
        let db = open_in(&base, Some(&budget)).unwrap();
        let keep = db.clone();
        drop(db);
        assert!(open_in(&base, Some(&budget)).is_err());
        let scan = budget.refresh();
        assert_eq!(scan.reserved[StorageCategory::IbdSpill.index()], amount);
        assert!(scan.scanned[StorageCategory::IbdSpill.index()] > 0);
        let path = keep.path().parent().unwrap().to_path_buf();
        drop(keep);
        assert!(!path.exists());
        assert_eq!(budget.refresh().reserved[StorageCategory::IbdSpill.index()], 0);
        assert!(open_in(&base, Some(&budget)).is_ok());
    }

    #[test]
    fn scratch_opens_under_default_8gb_cap_and_refuses_subthreshold_budget_before_writing() {
        use storage_budget::{StorageBudget, StorageBudgetConfig, StorageCategory};
        let root = tempfile::tempdir().unwrap();
        let mut cfg = StorageBudgetConfig::for_cap(root.path().to_owned(), 8_000_000_000);
        let spill = StorageCategory::IbdSpill.index();
        let required = required_budget_bytes();
        assert_eq!(cfg.budgets[spill], 214_748_364);
        assert_eq!(required, 184_549_376);
        assert!(StorageDbBounds::SMALL.transient_bound() > cfg.budgets[spill]);

        let base = root.path().join("storage-tmp");
        let budget = StorageBudget::with_probe(cfg.clone(), Arc::new(|_| Some(40_000_000_000)));
        budget.assign_path(base.clone(), StorageCategory::IbdSpill);
        budget.refresh();
        let db = open_in(&base, Some(&budget)).unwrap();
        // Check the settings RocksDB actually opened, not just the estimate.
        let options = fs::read_dir(db.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("OPTIONS-"))
            .max()
            .unwrap();
        let actual = fs::read_to_string(options).unwrap();
        let bounds = StorageDbBounds::PRUNING_SCRATCH;
        for (name, value) in [
            ("max_total_wal_size", bounds.max_total_wal_size),
            ("target_file_size_base", bounds.target_file_size_base),
            ("max_compaction_bytes", bounds.max_compaction_bytes),
            ("max_manifest_file_size", bounds.max_manifest_file_size as u64),
            ("max_log_file_size", bounds.max_log_file_size as u64),
            ("max_background_jobs", bounds.max_background_jobs as u64),
        ] {
            let expected = format!("{name}={value}");
            assert!(actual.lines().any(|line| line.trim() == expected), "missing RocksDB option {expected}");
        }
        db.put(b"proof-row", b"retained data").unwrap();
        db.flush().unwrap();
        assert_eq!(db.get(b"proof-row").unwrap().as_deref(), Some(&b"retained data"[..]));
        assert_eq!(budget.refresh().reserved[spill], required);
        drop(db);
        assert_eq!(budget.refresh().reserved[spill], 0);

        cfg.budgets[spill] = required - 1;
        let too_small = StorageBudget::with_probe(cfg, Arc::new(|_| Some(40_000_000_000)));
        too_small.refresh();
        let refused_path = root.path().join("refused");
        assert!(open_in(&refused_path, Some(&too_small)).is_err());
        assert!(!refused_path.exists());
        assert_eq!(too_small.refresh().reserved[spill], 0);
    }

    #[test]
    fn scratch_worker() {
        let Some(root) = std::env::var_os("MISAKA_PRUNING_SCRATCH_TEST_ROOT") else { return };
        let base = Path::new(&root);
        let db = open_in(base, None).unwrap();
        db.put(b"fixture", [1; 4096]).unwrap();
        db.flush().unwrap();
        fs::write(base.join("ready"), db.path().parent().unwrap().as_os_str().as_encoded_bytes()).unwrap();
        loop {
            std::thread::park();
        }
    }

    #[test]
    fn live_db_survives_both_reclaimers_and_crashed_db_is_reclaimed() {
        use std::{process::Command, time::Instant};
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("storage-tmp");
        fs::create_dir(&base).unwrap();
        let unknown = base.join("pruning-db-no-owner");
        fs::create_dir(&unknown).unwrap();
        fs::write(unknown.join("unsettled"), b"keep").unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "pruning_scratch::tests::scratch_worker"])
            .env("MISAKA_PRUNING_SCRATCH_TEST_ROOT", &base)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let path = loop {
            if let Ok(path) = fs::read_to_string(base.join("ready"))
                && !path.is_empty()
            {
                break std::path::PathBuf::from(path);
            }
            if Instant::now() >= deadline || child.try_wait().unwrap().is_some() {
                let _ = child.kill();
                let _ = child.wait();
                panic!("scratch worker did not open its DB");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let live = reclaim(&base, Duration::ZERO);
        storage_budget::reclaim_temp_dir(&base, Duration::ZERO);
        let survived = path.join("db/CURRENT").is_file();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(live, 0);
        assert!(survived);
        assert_eq!(reclaim(&base, Duration::from_secs(3600)), 0);
        let bytes = storage_budget::disk_usage(&path);
        assert!(bytes >= 4096);
        assert_eq!(reclaim(&base, Duration::ZERO), bytes);
        assert!(!path.exists());
        assert_eq!(fs::read(unknown.join("unsettled")).unwrap(), b"keep");
        assert_eq!(reclaim(&base, Duration::ZERO), 0);
    }
}
