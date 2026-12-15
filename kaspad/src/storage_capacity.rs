//! **The node's storage budget, wired** (G14 capacity lane; `kaspa_utils::storage_budget` holds the
//! model, `docs/design/palw/storage/capacity.md` the inventory and the plan).
//!
//! Without a cap, only read-only storage telemetry runs. With
//! `--storage-cap-bytes` the daemon additionally:
//! 1. builds the budget over the managed root `<appdir>/<network>` before any database opens, assigns
//!    every known path to its category, and installs it as the process budget (so the consensus
//!    factory, the IBD spill and the intake gates find it);
//! 2. opens every RocksDB with footprint bounds (`StorageDbBounds`);
//! 3. registers the reclaimers that run before large reservations and under pressure — obsolete
//!    consensus dirs, abandoned temp files, old log archives, and the PALW retention janitor's
//!    unowed captures (which never include material the chain can still demand);
//! 4. runs [`StorageBudgetService`]: a periodic scan that drives the low-space pause.
use kaspa_core::{
    info,
    task::service::{AsyncService, AsyncServiceFuture},
    trace, warn,
};
use kaspa_utils::storage_budget::{
    FnReclaimer, ReclaimMode, STORAGE_TMP_DIR, StorageBudget, StorageBudgetConfig, StorageCategory, StorageReservation, StorageUsage,
    reclaim_log_archives, reclaim_temp_dir,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const STORAGE_BUDGET_SERVICE: &str = "storage-budget";
/// How often the managed root is measured.
const STORAGE_SCAN_PERIOD: Duration = Duration::from_secs(15);
/// How often the summary line is logged while nothing changes.
const STORAGE_SUMMARY_PERIOD: Duration = Duration::from_secs(600);
/// A file in the managed temp dir older than this was abandoned (the spill session TTL is 600 s).
const STORAGE_TMP_HORIZON: Duration = Duration::from_secs(3600);

/// Parse `--storage-category-budget=<category>=<bytes>` entries.
pub fn parse_category_budgets(entries: &[String]) -> Result<Vec<(StorageCategory, u64)>, String> {
    entries
        .iter()
        .map(|e| {
            let (name, bytes) =
                e.split_once('=').ok_or_else(|| format!("--storage-category-budget={e}: expected <category>=<bytes>"))?;
            let category = StorageCategory::from_name(name.trim())
                .ok_or_else(|| format!("--storage-category-budget={e}: unknown category {name:?}"))?;
            let bytes = bytes.trim().replace('_', "").parse::<u64>().map_err(|why| format!("--storage-category-budget={e}: {why}"))?;
            Ok((category, bytes))
        })
        .collect()
}

/// The budget's configuration from the arguments; `None` when no cap is set.
pub fn storage_budget_config(
    cap: Option<u64>,
    safety_margin: Option<u64>,
    overrides: &[String],
    root: PathBuf,
) -> Result<Option<StorageBudgetConfig>, String> {
    let Some(cap) = cap else { return Ok(None) };
    if cap == 0 {
        return Err("--storage-cap-bytes must be positive".into());
    }
    let mut config = StorageBudgetConfig::for_cap(root, cap);
    if let Some(margin) = safety_margin {
        config.safety_margin_bytes = margin;
        config.physical_margin_bytes = margin;
        config.resume_margin_bytes = margin.saturating_mul(2);
    }
    for (category, bytes) in parse_category_budgets(overrides)? {
        config.budgets[category.index()] = bytes;
    }
    Ok(Some(config))
}

// Static lower bound for one pruning proof DB. The live reservation still
// checks other writers, WAL, the physical margin and the measured volume.
fn proof_scratch_shortfall(config: &StorageBudgetConfig) -> Option<(u64, u64)> {
    let required = kaspa_database::pruning_scratch::required_budget_bytes();
    let available = config.budgets[StorageCategory::IbdSpill.index()]
        .min(config.cap_bytes.saturating_sub(config.safety_margin_bytes));
    (available < required).then_some((available, required))
}

// At startup there are no pending writers or assigned staging paths. Estimate
// only the physical limit here. The factory checks all limits again after reclaim.
fn staging_volume_startup(config: &StorageBudgetConfig, free: Option<u64>) -> (bool, String) {
    let required = config.budgets[StorageCategory::StagingDb.index()];
    let margin = config.physical_margin_bytes;
    let Some(free) = free else {
        return (false, format!("staging-db requires {required} B, physical free unknown, margin {margin} B, shortfall unknown"));
    };
    let available = free.saturating_sub(margin);
    let shortfall = required.saturating_sub(available);
    let summary = format!(
        "staging-db requires {required} B, physical free {free} B, margin {margin} B, usable {available} B, shortfall {shortfall} B"
    );
    (shortfall == 0, summary)
}

/// The paths of the managed root, by category.
pub struct ManagedPaths {
    pub db_dir: PathBuf,
    pub consensus_db_dir: PathBuf,
    pub meta_db_dir: PathBuf,
    pub utxoindex_db_dir: PathBuf,
    pub log_dir: Option<PathBuf>,
    pub wal_dir: Option<PathBuf>,
    #[cfg(unix)]
    pub qf1_holder_dir: Option<PathBuf>,
}

impl ManagedPaths {
    fn assignments(&self, root: &Path) -> Vec<(PathBuf, StorageCategory)> {
        let mut paths = vec![
            (self.consensus_db_dir.clone(), StorageCategory::ActiveDb),
            (self.meta_db_dir.clone(), StorageCategory::ActiveDb),
            (self.utxoindex_db_dir.clone(), StorageCategory::ActiveDb),
            (root.join("palw-retention"), StorageCategory::PalwRetained),
            (root.join("palw-panel"), StorageCategory::PalwRetained),
            (root.join(STORAGE_TMP_DIR), StorageCategory::IbdSpill),
        ];
        paths.extend(self.log_dir.iter().cloned().map(|path| (path, StorageCategory::Logs)));
        // An external WAL dir is still the node's bytes.
        paths.extend(self.wal_dir.iter().cloned().map(|path| (path, StorageCategory::WalMaintenance)));
        paths
    }

    pub fn observe(&self, root: PathBuf) -> Arc<StorageUsage> {
        let paths = self.assignments(&root);
        #[cfg(unix)]
        let holder_dir = self.qf1_holder_dir.clone();
        #[cfg(not(unix))]
        let holder_dir = None;
        Arc::new(StorageUsage::new(root, paths, holder_dir))
    }
}

/// Build, assign, install and measure the budget. Returns it (the daemon keeps the handle for the
/// reclaimers and the service it registers later).
pub fn install_storage_budget(config: StorageBudgetConfig, paths: &ManagedPaths) -> Arc<StorageBudget> {
    if let Some((available, required)) = proof_scratch_shortfall(&config) {
        warn!(
            "[storage] pruning proof scratch cannot fit before peer sync: effective ibd-spill={available} B, one DB requires {required} B. Check --storage-cap-bytes, safety margin and --storage-category-budget."
        );
    }
    for w in config.warnings() {
        warn!("[storage] {w}");
    }
    let root = config.root.clone();
    #[cfg(unix)]
    let config = StorageBudgetConfig { qf1_holder_dir: paths.qf1_holder_dir.clone(), ..config };
    let budget = StorageBudget::new(config);
    for (path, category) in paths.assignments(&root) {
        budget.assign_path(path, category);
    }
    let _ = std::fs::create_dir_all(root.join(STORAGE_TMP_DIR));
    if kaspa_utils::storage_budget::install_global(Arc::clone(&budget)).is_err() {
        warn!("[storage] a storage budget was already installed in this process; the first one stays in force");
    }
    let snapshot = budget.refresh();
    info!(
        "[storage] budget in force on {}: cap {} bytes, safety margin {} (resume at {}); {}",
        root.display(),
        budget.config().cap_bytes,
        budget.config().safety_margin_bytes,
        budget.config().resume_margin_bytes,
        snapshot.summary_line()
    );
    let (fits_volume, staging) = staging_volume_startup(budget.config(), snapshot.physical_free);
    let volume = budget.root().display();
    if !fits_volume {
        warn!("[storage] before peer sync on managed root {volume}: {staging}. Staging creation will recheck after reclaim.");
    } else {
        info!("[storage] before peer sync on managed root {volume}: {staging}. Other reservations and the cap still apply.");
    }
    if snapshot.charge_total > budget.config().cap_bytes {
        warn!(
            "[storage] the managed root already holds {} bytes, above the cap of {} — the node starts PAUSED and will \
             resume once reclaim brings it under the resume margin",
            snapshot.charge_total,
            budget.config().cap_bytes
        );
    }
    budget
}

/// Register the node-wide reclaimers (consensus dirs are registered by the caller, which holds
/// the factory; the retention janitor registers itself).
pub fn register_basic_reclaimers(budget: &Arc<StorageBudget>, log_dir: Option<PathBuf>) {
    let tmp = budget.root().join(STORAGE_TMP_DIR);
    budget.register_reclaimer(FnReclaimer::new("abandoned-temp-files", move |_mode| {
        reclaim_temp_dir(&tmp, STORAGE_TMP_HORIZON).saturating_add(kaspa_database::pruning_scratch::reclaim(&tmp, STORAGE_TMP_HORIZON))
    }));
    // Also the OS temp dir's leftovers of earlier (uncapped) runs of this node — spill files are
    // unlinked at creation on unix, so a visible one is a crash leftover — and the pruning-proof
    // builder's temp DBs (`$TMP/rusty-kaspa/*`), which a crash can orphan.
    budget.register_reclaimer(FnReclaimer::new("os-temp-leftovers", |_mode| reclaim_os_temp_leftovers(&std::env::temp_dir())));
    if let Some(log_dir) = log_dir {
        budget.register_reclaimer(FnReclaimer::new("log-archives", move |mode| {
            reclaim_log_archives(&log_dir, kaspa_core::log::LOG_FILE_MAX_ROLLS, mode)
        }));
    }
}

/// Spill files and temp DB dirs this node leaves in the OS temp dir, older than the horizon.
fn reclaim_os_temp_leftovers(tmp: &Path) -> u64 {
    reclaim_temp_dir(tmp, STORAGE_TMP_HORIZON)
        .saturating_add(kaspa_database::pruning_scratch::reclaim(&tmp.join("rusty-kaspa"), STORAGE_TMP_HORIZON))
}

/// The bytes one log rotation needs while it writes the compressed archive next to the live file —
/// held for the process lifetime in the logs category (log4rs rotates inside the logger, where no
/// reservation can be taken at the moment of rotation).
pub fn log_rotation_reservation(budget: &Arc<StorageBudget>) -> Option<StorageReservation> {
    match budget.reserve(StorageCategory::Logs, kaspa_core::log::LOG_FILE_MAX_SIZE) {
        Ok(r) => Some(r),
        Err(refusal) => {
            warn!("[storage] no rotation headroom could be reserved for the log files: {refusal}");
            None
        }
    }
}

/// Measures the managed root on a blocking thread. Only the capped service
/// participates in storage enforcement.
#[derive(Clone)]
enum StorageMonitor {
    Budget(Arc<StorageBudget>),
    Usage(Arc<StorageUsage>),
}

pub struct StorageBudgetService {
    monitor: StorageMonitor,
    _standing: Vec<StorageReservation>,
    shutdown: kaspa_utils::triggers::SingleTrigger,
}

impl StorageBudgetService {
    pub fn new(budget: Arc<StorageBudget>, standing: Vec<StorageReservation>) -> Self {
        Self { monitor: StorageMonitor::Budget(budget), _standing: standing, shutdown: Default::default() }
    }

    pub fn observe(usage: Arc<StorageUsage>) -> Self {
        Self { monitor: StorageMonitor::Usage(usage), _standing: Vec::new(), shutdown: Default::default() }
    }

    async fn worker(self: &Arc<Self>) {
        let mut last_summary = std::time::Instant::now();
        let mut was_paused = matches!(&self.monitor, StorageMonitor::Budget(budget) if budget.is_paused());
        loop {
            let shutdown = self.shutdown.listener.clone();
            if shutdown.is_triggered() {
                break;
            }
            let monitor = self.monitor.clone();
            match tokio::task::spawn_blocking(move || match monitor {
                StorageMonitor::Budget(budget) => Ok(Some(budget.refresh())),
                StorageMonitor::Usage(usage) => {
                    let started = std::time::Instant::now();
                    let outcome = usage.refresh_until(|| shutdown.is_triggered());
                    trace!("[storage] uncapped scan elapsed_ms={} complete={}", started.elapsed().as_millis(), outcome.is_ok());
                    outcome.map(|()| None)
                }
            })
            .await
            {
                Ok(Ok(Some(snapshot))) => {
                    if snapshot.paused != was_paused || last_summary.elapsed() >= STORAGE_SUMMARY_PERIOD {
                        if snapshot.paused {
                            warn!("[storage] {}", snapshot.summary_line());
                        } else {
                            info!("[storage] {}", snapshot.summary_line());
                        }
                        last_summary = std::time::Instant::now();
                        was_paused = snapshot.paused;
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(_)) if self.shutdown.listener.is_triggered() => break,
                Ok(Err(e)) => warn!("[storage] incomplete allocation scan: {e}"),
                Err(e) => warn!("[storage] the measurement task failed: {e}"),
            }
            tokio::select! {
                _ = tokio::time::sleep(STORAGE_SCAN_PERIOD) => {}
                _ = self.shutdown.listener.clone() => break,
            }
        }
    }
}

impl AsyncService for StorageBudgetService {
    fn ident(self: Arc<Self>) -> &'static str {
        STORAGE_BUDGET_SERVICE
    }

    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            self.worker().await;
            Ok(())
        })
    }

    fn signal_exit(self: Arc<Self>) {
        trace!("sending an exit signal to {}", STORAGE_BUDGET_SERVICE);
        self.shutdown.trigger.trigger();
    }

    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            trace!("{} stopped", STORAGE_BUDGET_SERVICE);
            Ok(())
        })
    }
}

/// The reclaim mode's byte need (0 for obsolete-only).
pub fn reclaim_need(mode: ReclaimMode) -> u64 {
    match mode {
        ReclaimMode::Obsolete => 0,
        ReclaimMode::UnderPressure { need } => need,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_startup_reports_physical_shortfall_and_preserves_active_data_on_retry() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("consensus-001");
        std::fs::create_dir(&active).unwrap();
        let marker = active.join("marker");
        std::fs::write(&marker, b"original").unwrap();
        let config = StorageBudgetConfig::for_cap(dir.path().to_owned(), 30_000_000_000);
        let category = StorageCategory::StagingDb;
        let required = config.budgets[category.index()];
        assert_eq!(required, 10_497_346_816);
        assert!(!staging_volume_startup(&config, None).0);
        let margin = config.physical_margin_bytes;
        let free = Arc::new(AtomicU64::new(8_189_574_144));
        let probe = Arc::clone(&free);
        let budget = StorageBudget::with_probe(config, Arc::new(move |_| Some(probe.load(Ordering::Relaxed))));
        budget.assign_path(active, StorageCategory::ActiveDb);
        for usable in [8_189_574_144 - margin, required - 1, required, required + 1] {
            free.store(usable + margin, Ordering::Relaxed);
            let (fits, summary) = staging_volume_startup(budget.config(), budget.refresh().physical_free);
            assert_eq!(fits, usable >= required);
            assert!(summary.contains(&format!("physical free {} B", usable + margin)));
            assert!(summary.ends_with(&format!("shortfall {} B", required.saturating_sub(usable))));
            assert_eq!(budget.snapshot().reserved[category.index()], 0);
            let result = budget.reserve_after_reclaim(category, required);
            if usable < required {
                let failure = result.unwrap_err();
                assert_eq!(failure.reason, kaspa_utils::storage_budget::StorageRefusalReason::PhysicalVolume);
                assert_eq!(failure.available, usable);
            } else {
                drop(result.unwrap());
            }
            assert_eq!(budget.snapshot().reserved[category.index()], 0);
            assert_eq!(std::fs::read(&marker).unwrap(), b"original");
        }

        // The last startup sample fits. Change only the probe to check that the
        // live reservation sees both subsequent loss of space and recovery.
        free.store(required + margin - 1, Ordering::Relaxed);
        let failure = budget.reserve_after_reclaim(category, required).unwrap_err();
        assert_eq!(failure.reason, kaspa_utils::storage_budget::StorageRefusalReason::PhysicalVolume);
        assert_eq!(failure.available, required - 1);
        free.store(required + margin, Ordering::Relaxed);
        drop(budget.reserve_after_reclaim(category, required).unwrap());
        assert_eq!(budget.snapshot().reserved[category.index()], 0);
        assert_eq!(std::fs::read(&marker).unwrap(), b"original");
    }

    #[test]
    fn proof_scratch_checks_the_effective_budget_before_network_start() {
        let mut config = StorageBudgetConfig::for_cap(PathBuf::from("/managed"), 8_000_000_000);
        let required = kaspa_database::pruning_scratch::required_budget_bytes();
        let spill = StorageCategory::IbdSpill.index();
        assert_eq!(config.budgets[spill], 214_748_364);
        assert_eq!(required, 184_549_376);
        assert!(proof_scratch_shortfall(&config).is_none());
        for limit in [required - 1, required, required + 1] {
            config.budgets[spill] = limit;
            assert_eq!(proof_scratch_shortfall(&config).is_some(), limit < required);
        }
        config.safety_margin_bytes = config.cap_bytes - required + 1;
        assert_eq!(proof_scratch_shortfall(&config), Some((required - 1, required)));
    }

    #[test]
    fn category_overrides_and_the_cap_parse_and_unknown_categories_are_refused() {
        let root = PathBuf::from("/managed");
        assert!(storage_budget_config(None, None, &[], root.clone()).unwrap().is_none(), "no cap, no budget");
        let config = storage_budget_config(
            Some(30_000_000_000),
            Some(500_000_000),
            &["palw-retained=3_000_000_000".into(), "logs=1000000000".into()],
            root.clone(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.budgets[StorageCategory::PalwRetained.index()], 3_000_000_000);
        assert_eq!(config.budgets[StorageCategory::Logs.index()], 1_000_000_000);
        assert_eq!(config.budgets[StorageCategory::ActiveDb.index()], 10_497_346_816);
        assert_eq!((config.safety_margin_bytes, config.resume_margin_bytes), (500_000_000, 1_000_000_000));
        assert!(storage_budget_config(Some(1), None, &["nope=1".into()], root.clone()).is_err());
        assert!(storage_budget_config(Some(0), None, &[], root).is_err());
    }
}
