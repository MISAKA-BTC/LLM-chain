//! **The node's storage budget: one managed root, one byte cap, per-category budgets, reservations
//! taken before large writes, reclaim before use, and a clean low-space stop** (G14 capacity lane,
//! `docs/design/palw/storage/capacity.md`).
//!
//! Node-local and default OFF: nothing here is read by a consensus rule, and a node started without
//! `--storage-cap-bytes` never constructs a [`StorageBudget`], so every call site that asks
//! [`global`] gets `None` and behaves exactly as before.
//!
//! # The model
//!
//! * **Charge.** Every byte under the managed root (and any extra path registered with it, e.g. an
//!   external RocksDB WAL dir) is assigned to one [`StorageCategory`] by the longest registered path
//!   prefix (unmatched bytes under the root are [`StorageCategory::Other`]). A periodic scan
//!   ([`StorageBudget::refresh`]) measures the ALLOCATED size on disk. A category's charge combines
//!   the scan with its outstanding reservations according to its [`ReservationMode`]:
//!   - `Envelope` (staging DB, IBD spill): the reservation is an upper bound on everything the
//!     category will hold, so the charge is `max(scanned, reserved)` — a staging DB that grows into
//!     its reservation is not counted twice.
//!   - `Additive` (everything else): a reservation covers bytes NOT YET on disk (a file about to be
//!     written, a log rotation's compressed copy), so the charge is `scanned + reserved` — while the
//!     write is in progress its bytes count twice, which errs on the safe side.
//! * **Reservation.** [`StorageBudget::reserve`] refuses when `cap − safety_margin − charge < bytes`
//!   (reservations never eat into the safety margin; only organic growth of live state can), when the
//!   category would exceed its own budget, or when the physical volume (minus its margin and every
//!   outstanding not-yet-materialised reservation) has less than `bytes` free. The returned
//!   [`StorageReservation`] releases on drop. Concurrent tasks therefore never count the same free
//!   bytes twice.
//! * **Reclaim before use.** [`StorageBudget::reserve_after_reclaim`] first runs every registered
//!   [`StorageReclaimer`] in [`ReclaimMode::Obsolete`] (data nothing can use any more: orphaned staging
//!   DB dirs, abandoned temp files, log archives beyond the rotation window), rescans, and only if the
//!   reservation is still refused runs them again in [`ReclaimMode::UnderPressure`] (re-makeable data
//!   whose obligations have ended, oldest first). **A reclaimer never deletes material the node is
//!   still liable for**; when that is all that is left, the reservation is refused and the caller
//!   waits — space shortage is never converted into deleting evidence.
//! * **Low-space stop.** After every refresh, when the headroom (the smaller of cap headroom and
//!   physical headroom) falls under `safety_margin`, the budget first reclaims under pressure, and if
//!   that is not enough it enters the PAUSED state: every registered pause hook runs (the node's hooks
//!   fsync the RocksDB WALs), [`StorageBudget::is_paused`] turns true and intake that writes
//!   (IBD, relay block intake, RPC block submission) waits in [`StorageBudget::wait_until_writable`].
//!   It resumes when the headroom is back above `resume_margin` (hysteresis). Pausing is an intake
//!   decision upstream of consensus: no block is ever judged, and none is marked invalid, because of it.
//!
//! The budget is a measured, conservative bound — not a filesystem quota. The managed root should sit
//! on a dedicated quota-capable volume (XFS project quota) so the kernel enforces the cap the budget
//! plans against.
mod volume;
pub use volume::{LocalVolumeHold, VolumeMargin};

use parking_lot::Mutex;
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// The cap the 30 GB pruned-node policy recommends (`--storage-cap-bytes=30000000000`).
pub const RECOMMENDED_STORAGE_CAP_BYTES: u64 = 30_000_000_000;

/// What a byte on disk is for. The index is the position in every per-category array.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StorageCategory {
    /// The active consensus DB, the meta DB and the UTXO index.
    ActiveDb = 0,
    /// The staging consensus DB an IBD-with-headers-proof builds next to the active one.
    StagingDb = 1,
    /// RocksDB write-ahead logs, info logs and compaction headroom of the active DBs.
    WalMaintenance = 2,
    /// PALW retained material (`palw-retention/`, `palw-panel/`). A reclaim TARGET: never a reason
    /// to delete material the node is still liable for.
    PalwRetained = 3,
    /// IBD / snapshot receive-and-unpack spill files.
    IbdSpill = 4,
    /// The node's own log files.
    Logs = 5,
    /// Everything else under the managed root (reports, peer stores, management data).
    Other = 6,
}

pub const STORAGE_CATEGORY_COUNT: usize = 7;

impl StorageCategory {
    pub const ALL: [StorageCategory; STORAGE_CATEGORY_COUNT] = [
        StorageCategory::ActiveDb,
        StorageCategory::StagingDb,
        StorageCategory::WalMaintenance,
        StorageCategory::PalwRetained,
        StorageCategory::IbdSpill,
        StorageCategory::Logs,
        StorageCategory::Other,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            StorageCategory::ActiveDb => "active-db",
            StorageCategory::StagingDb => "staging-db",
            StorageCategory::WalMaintenance => "wal-maintenance",
            StorageCategory::PalwRetained => "palw-retained",
            StorageCategory::IbdSpill => "ibd-spill",
            StorageCategory::Logs => "logs",
            StorageCategory::Other => "other",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// How a reservation in this category combines with what the scan sees (see the module docs).
    pub fn reservation_mode(self) -> ReservationMode {
        match self {
            StorageCategory::StagingDb | StorageCategory::IbdSpill => ReservationMode::Envelope,
            _ => ReservationMode::Additive,
        }
    }
}

impl fmt::Display for StorageCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationMode {
    /// charge = max(scanned, reserved): the reservation bounds everything the category will hold.
    Envelope,
    /// charge = scanned + reserved: the reservation covers bytes not yet on disk.
    Additive,
}

/// The initial DESIGN budget for a 30 GB cap (the G14 brief; not measured — adjust from
/// measurements). Sums to exactly 30,000,000,000.
pub const DESIGN_BUDGET_30GB: [u64; STORAGE_CATEGORY_COUNT] = [
    10_497_346_816, // active DBs
    10_497_346_816, // staging DBs
    4_000_000_000,  // WAL / compaction / maintenance
    2_000_000_000,  // PALW retained material (reclaim target)
    805_306_368,    // IBD spill: 384 MiB × 2 sessions
    2_000_000_000,  // logs
    200_000_000,    // other
];

/// The per-category budgets for `cap`: the 30 GB design budget scaled proportionally (so a 50 MB
/// test cap keeps the same shape). Operators override single categories on top.
pub fn budgets_for_cap(cap: u64) -> [u64; STORAGE_CATEGORY_COUNT] {
    let mut out = [0u64; STORAGE_CATEGORY_COUNT];
    for (i, design) in DESIGN_BUDGET_30GB.iter().enumerate() {
        out[i] = ((*design as u128 * cap as u128) / RECOMMENDED_STORAGE_CAP_BYTES as u128) as u64;
    }
    out
}

/// The safety margin used when the operator does not name one: 1 % of the cap, at least 64 MiB
/// (but never more than an eighth of the cap, so tiny test caps stay usable).
pub fn default_safety_margin(cap: u64) -> u64 {
    (cap / 100).max(64 << 20).min(cap / 8)
}

#[derive(Clone, Debug)]
pub struct StorageBudgetConfig {
    /// The managed root (`<appdir>/<network>`).
    pub root: PathBuf,
    /// Optional Unix holder directory. Only direct, regular Original End disclosures are managed here.
    #[cfg(unix)]
    pub qf1_holder_dir: Option<PathBuf>,
    pub cap_bytes: u64,
    pub budgets: [u64; STORAGE_CATEGORY_COUNT],
    /// Under this much headroom the node pauses write intake; reservations never use it.
    pub safety_margin_bytes: u64,
    /// The node resumes once headroom is back above this (≥ safety margin; hysteresis).
    pub resume_margin_bytes: u64,
    /// Free bytes the PHYSICAL volume must keep besides the cap's own margin (another tenant, the
    /// filesystem's own reserve).
    pub physical_margin_bytes: u64,
}

impl StorageBudgetConfig {
    pub fn for_cap(root: PathBuf, cap_bytes: u64) -> Self {
        let safety = default_safety_margin(cap_bytes);
        Self {
            root,
            #[cfg(unix)]
            qf1_holder_dir: None,
            cap_bytes,
            budgets: budgets_for_cap(cap_bytes),
            safety_margin_bytes: safety,
            resume_margin_bytes: safety.saturating_mul(2).min(cap_bytes / 4).max(safety),
            physical_margin_bytes: safety,
        }
    }

    /// Problems an operator should hear about (not refusals): budgets that do not fit the cap, a
    /// margin that leaves nothing usable.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let sum: u128 = self.budgets.iter().map(|b| *b as u128).sum();
        if sum > self.cap_bytes as u128 {
            out.push(format!(
                "the per-category budgets sum to {sum} bytes, above the cap of {} bytes; the cap is what is enforced",
                self.cap_bytes
            ));
        }
        if self.safety_margin_bytes >= self.cap_bytes {
            out.push(format!(
                "the safety margin {} leaves no usable space under the cap {}",
                self.safety_margin_bytes, self.cap_bytes
            ));
        }
        if self.resume_margin_bytes < self.safety_margin_bytes {
            out.push("the resume margin is below the safety margin; it is raised to it".to_string());
        }
        out
    }
}

/// Why a reservation was refused. Never a statement about any block or peer: the node lacks space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageRefusal {
    pub category: StorageCategory,
    pub requested: u64,
    pub reason: StorageRefusalReason,
    /// The headroom that was available under the limit that refused.
    pub available: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageRefusalReason {
    /// `cap − safety_margin − charge < requested`.
    Cap,
    /// The category's own budget would be exceeded.
    CategoryBudget,
    /// The physical volume has less free space than requested (after its margin and pending reservations).
    PhysicalVolume,
    /// The node cannot measure the physical free space on its data volume.
    UnknownVolume,
    /// Allocated bytes in a managed path could not be measured.
    UnknownUsage,
    /// The node is in the low-space PAUSED state.
    Paused,
}

impl fmt::Display for StorageRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self.reason {
            StorageRefusalReason::Cap => "the storage cap",
            StorageRefusalReason::CategoryBudget => "the category budget",
            StorageRefusalReason::PhysicalVolume => "the physical volume",
            StorageRefusalReason::UnknownVolume => "unavailable physical free-space measurement",
            StorageRefusalReason::UnknownUsage => "incomplete managed-path measurement",
            StorageRefusalReason::Paused => "the low-space pause",
        };
        write!(
            f,
            "local storage: {} bytes for {} refused by {why} ({} bytes available) — a node-local capacity condition, not a validation result",
            self.requested, self.category, self.available
        )
    }
}

impl std::error::Error for StorageRefusal {}

/// How hard a reclaimer may work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReclaimMode {
    /// Only data nothing can use any more (orphans, abandoned temp files, logs beyond the window).
    Obsolete,
    /// Also re-makeable data whose obligations have ended, oldest first, until `need` bytes are free.
    UnderPressure { need: u64 },
}

/// Something that can give bytes back. Implementations MUST NOT delete material the node is still
/// liable for (unresolved claim / court / DA material, permanent registrations), and MUST treat
/// "could not determine whether it is still owed" as owed.
pub trait StorageReclaimer: Send + Sync {
    fn name(&self) -> &str;
    /// Reclaim, returning the bytes it believes it freed (the next scan is authoritative).
    fn reclaim(&self, mode: ReclaimMode) -> u64;
}

/// A reclaimer from a closure (the node wires its GC passes with these).
pub struct FnReclaimer<F: Fn(ReclaimMode) -> u64 + Send + Sync> {
    name: String,
    f: F,
}

impl<F: Fn(ReclaimMode) -> u64 + Send + Sync> FnReclaimer<F> {
    pub fn new(name: impl Into<String>, f: F) -> Arc<Self> {
        Arc::new(Self { name: name.into(), f })
    }
}

impl<F: Fn(ReclaimMode) -> u64 + Send + Sync> StorageReclaimer for FnReclaimer<F> {
    fn name(&self) -> &str {
        &self.name
    }
    fn reclaim(&self, mode: ReclaimMode) -> u64 {
        (self.f)(mode)
    }
}

/// **Old logs** (G14 reclaim): rotated archives of the node's own log files. In
/// [`ReclaimMode::Obsolete`] only archives beyond the rotation window (`<name>.<n>.gz` with
/// `n > keep`, left by a build with a wider window) and files ending `.partial`/`.tmp`; under
/// pressure, the remaining archives oldest-index first. The active log file is never touched.
pub fn reclaim_log_archives(dir: &Path, keep: u32, mode: ReclaimMode) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut archives: Vec<(u32, PathBuf, u64)> = Vec::new();
    let mut freed = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let bytes = allocated_bytes(&meta);
        if name.ends_with(".tmp") || name.ends_with(".partial") {
            if std::fs::remove_file(&path).is_ok() {
                freed = freed.saturating_add(bytes);
            }
            continue;
        }
        // `<base>.log.<n>.gz`
        let Some(stem) = name.strip_suffix(".gz") else { continue };
        let Some((base, index)) = stem.rsplit_once('.') else { continue };
        let Ok(index) = index.parse::<u32>() else { continue };
        if !base.ends_with(".log") {
            continue;
        }
        if index > keep {
            if std::fs::remove_file(&path).is_ok() {
                freed = freed.saturating_add(bytes);
            }
        } else {
            archives.push((index, path, bytes));
        }
    }
    if let ReclaimMode::UnderPressure { need } = mode {
        // Highest index = oldest archive first.
        archives.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, path, bytes) in archives {
            if freed >= need {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                freed = freed.saturating_add(bytes);
            }
        }
    }
    freed
}

/// Snapshot sessions unlink their spill at creation on Unix. A visible old
/// spill can remain after a crash between create and unlink. Other files in
/// the same directory can still belong to active tokenizer workers.
#[cfg(unix)]
pub fn reclaim_temp_dir(dir: &Path, horizon: Duration) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut freed = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !(name.starts_with("misaka-palw-snapshot-") && name.ends_with(".spill")) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() || meta.modified().ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age < horizon) {
            continue;
        }
        let bytes = allocated_bytes(&meta);
        if std::fs::remove_file(&path).is_ok() {
            freed = freed.saturating_add(bytes);
        }
    }
    freed
}

// Windows opens spills with FILE_FLAG_DELETE_ON_CLOSE. Leave named files
// to their owner on systems where live spills may remain visible.
#[cfg(not(unix))]
pub fn reclaim_temp_dir(_dir: &Path, _horizon: Duration) -> u64 {
    0
}

/// Free bytes of the physical volume holding a path (`None` = unknown, suspends intake).
pub type FreeSpaceProbe = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

/// One measurement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageSnapshot {
    /// When false, scanned and charge retain the most recent complete scan.
    pub usage_known: bool,
    pub scanned: [u64; STORAGE_CATEGORY_COUNT],
    pub reserved: [u64; STORAGE_CATEGORY_COUNT],
    pub charge: [u64; STORAGE_CATEGORY_COUNT],
    pub charge_total: u64,
    pub cap_bytes: u64,
    pub physical_free: Option<u64>,
    /// min(cap headroom, physical headroom), before the safety margin.
    pub headroom: u64,
    pub paused: bool,
}

impl StorageSnapshot {
    /// Actual scanned bytes without outstanding reservations.
    pub fn measured_bytes(&self) -> Option<u64> {
        self.usage_known.then(|| sum_scanned_bytes(&self.scanned))
    }

    pub fn summary_line(&self) -> String {
        let cats =
            StorageCategory::ALL.iter().map(|c| format!("{}={}", c.name(), self.charge[c.index()])).collect::<Vec<_>>().join(" ");
        format!(
            "storage: {} of {} bytes charged (headroom {}{}{}), {}",
            self.charge_total,
            self.cap_bytes,
            self.headroom,
            if self.usage_known { "" } else { ", usage unknown" },
            if self.paused { ", PAUSED" } else { "" },
            cats
        )
    }
}

#[derive(Default)]
struct State {
    // Included in PalwRetained reservations until a full scan started
    // after publication succeeds. A scan racing publication cannot retire it.
    retained_pending_scan: u64,
    usage_known: bool,
    scanned: [u64; STORAGE_CATEGORY_COUNT],
    reserved: [u64; STORAGE_CATEGORY_COUNT],
    physical_free: Option<u64>,
    paused: bool,
    paused_since: Option<Instant>,
}

struct PauseHook {
    live: Box<dyn Fn() -> bool + Send + Sync>,
    flush: Box<dyn Fn() + Send + Sync>,
}

pub struct StorageBudget {
    config: StorageBudgetConfig,
    state: Mutex<State>,
    /// Longest prefix first.
    paths: Mutex<Vec<(PathBuf, StorageCategory)>>,
    reclaimers: Mutex<Vec<Arc<dyn StorageReclaimer>>>,
    pause_hooks: Mutex<Vec<PauseHook>>,
    probe: FreeSpaceProbe,
    measurement_lock: Mutex<()>,
    resumed: event_listener::Event,
    paused_flag: AtomicBool,
}

impl StorageBudget {
    /// A budget probing the real volume (sysinfo's mount list).
    pub fn new(config: StorageBudgetConfig) -> Arc<Self> {
        Self::with_probe(config, Arc::new(volume_free_bytes))
    }

    /// A budget with an injected free-space probe (tests scale the volume down with it).
    pub fn with_probe(mut config: StorageBudgetConfig, probe: FreeSpaceProbe) -> Arc<Self> {
        config.resume_margin_bytes = config.resume_margin_bytes.max(config.safety_margin_bytes);
        let root = config.root.clone();
        let budget = Arc::new(Self {
            config,
            state: Mutex::new(State::default()),
            paths: Mutex::new(vec![(root, StorageCategory::Other)]),
            reclaimers: Mutex::new(Vec::new()),
            pause_hooks: Mutex::new(Vec::new()),
            probe,
            measurement_lock: Mutex::new(()),
            resumed: event_listener::Event::new(),
            paused_flag: AtomicBool::new(false),
        });
        budget.refresh_measurement();
        budget
    }

    pub fn config(&self) -> &StorageBudgetConfig {
        &self.config
    }

    pub fn root(&self) -> &Path {
        &self.config.root
    }

    /// Assign every byte under `path` to `category` (longest prefix wins). Replaces an earlier
    /// assignment of the same path.
    pub fn assign_path(&self, path: impl Into<PathBuf>, category: StorageCategory) {
        assign_storage_path(&mut self.paths.lock(), path.into(), category);
    }

    /// Forget an assignment (its bytes fall back to the next-longest prefix).
    pub fn unassign_path(&self, path: &Path) {
        if path == self.config.root {
            return;
        }
        self.paths.lock().retain(|(p, _)| p != path);
    }

    pub fn register_reclaimer(&self, reclaimer: Arc<dyn StorageReclaimer>) {
        self.reclaimers.lock().push(reclaimer);
    }

    /// Run when the node enters the low-space pause (the node's hooks fsync its DB WALs).
    pub fn add_pause_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        self.pause_hooks.lock().push(PauseHook { live: Box::new(|| true), flush: Box::new(hook) });
    }

    /// A transient DB should neither stay alive because of its flush callback
    /// nor leave a callback behind on every cancelled or completed IBD.
    pub fn add_owned_pause_hook<T: Send + Sync + 'static>(
        &self, owner: &Arc<T>, hook: impl Fn(&T) + Send + Sync + 'static,
    ) {
        let weak = Arc::downgrade(owner);
        let live = weak.clone();
        let mut hooks = self.pause_hooks.lock();
        // Reap on registration too. A healthy volume may never pause.
        hooks.retain(|entry| (entry.live)());
        hooks.push(PauseHook {
            live: Box::new(move || live.strong_count() != 0),
            flush: Box::new(move || {
                if let Some(owner) = weak.upgrade() {
                    hook(&owner);
                }
            }),
        });
    }

    pub fn is_paused(&self) -> bool {
        self.paused_flag.load(Ordering::Acquire)
    }

    /// Wait until the node is out of the low-space pause. Returns at once when not paused.
    pub async fn wait_until_writable(&self) {
        loop {
            if !self.is_paused() {
                return;
            }
            let listener = self.resumed.listen();
            if !self.is_paused() {
                return;
            }
            listener.await;
        }
    }

    /// Blocking variant with a timeout; `true` when writable.
    pub fn wait_until_writable_blocking(&self, timeout: Duration) -> bool {
        if !self.is_paused() {
            return true;
        }
        let listener = self.resumed.listen();
        if !self.is_paused() {
            return true;
        }
        listener.wait_timeout(timeout);
        !self.is_paused()
    }

    fn charges(&self, state: &State) -> ([u64; STORAGE_CATEGORY_COUNT], u64) {
        let mut charge = [0u64; STORAGE_CATEGORY_COUNT];
        let mut total = 0u64;
        for c in StorageCategory::ALL {
            let i = c.index();
            charge[i] = match c.reservation_mode() {
                ReservationMode::Envelope => state.scanned[i].max(state.reserved[i]),
                ReservationMode::Additive => state.scanned[i].saturating_add(state.reserved[i]),
            };
            total = total.saturating_add(charge[i]);
        }
        (charge, total)
    }

    /// Bytes reserved but not yet visible to the scan — what the physical volume must still provide.
    fn pending(&self, state: &State) -> u64 {
        StorageCategory::ALL
            .iter()
            .map(|c| {
                let i = c.index();
                match c.reservation_mode() {
                    ReservationMode::Envelope => state.reserved[i].saturating_sub(state.scanned[i]),
                    ReservationMode::Additive => state.reserved[i],
                }
            })
            .fold(0u64, u64::saturating_add)
    }

    fn headroom(&self, state: &State) -> u64 {
        if !state.usage_known {
            return 0;
        }
        let (_, total) = self.charges(state);
        let cap_headroom = self.config.cap_bytes.saturating_sub(total);
        match state.physical_free {
            Some(free) => cap_headroom.min(free.saturating_sub(self.pending(state)).saturating_sub(self.config.physical_margin_bytes)),
            None => 0,
        }
    }

    /// Point-in-time preflight for a new retained-material reservation.
    /// A cap or stale physical refusal can trigger reclamation on the real
    /// reserve path. Do not suppress that path or run GC for a hint. Honor
    /// active pauses, category limits and actual outstanding physical writes.
    pub fn check_retained_room(&self, path: &Path, bytes: u64) -> Result<(), StorageRefusal> {
        let category = StorageCategory::PalwRetained;
        let refusal = |reason, available| StorageRefusal { category, requested: bytes, reason, available };
        let required_now = || {
            let state = self.state.lock();
            if state.paused {
                return Err(refusal(StorageRefusalReason::Paused, 0));
            }
            if !state.usage_known {
                return Err(refusal(StorageRefusalReason::UnknownUsage, 0));
            }
            if state.physical_free.is_none() {
                return Err(refusal(StorageRefusalReason::UnknownVolume, 0));
            }
            let i = category.index();
            let available = self.config.budgets[i].saturating_sub(state.reserved[i]);
            if bytes > available {
                return Err(refusal(StorageRefusalReason::CategoryBudget, available));
            }
            self.pending(&state)
                .checked_sub(state.retained_pending_scan)
                .and_then(|pending| pending.checked_add(self.config.physical_margin_bytes))
                .and_then(|floor| floor.checked_add(bytes))
                .ok_or_else(|| refusal(StorageRefusalReason::PhysicalVolume, 0))
        };
        let before = required_now()?;
        let free = (self.probe)(path).ok_or_else(|| refusal(StorageRefusalReason::UnknownVolume, 0))?;
        let required = before.max(required_now()?);
        if free < required {
            return Err(refusal(StorageRefusalReason::PhysicalVolume, free.saturating_sub(required - bytes)));
        }
        Ok(())
    }

    /// Reserve `bytes` in `category`, or say which limit refused. Never blocks, never reclaims.
    pub fn reserve(self: &Arc<Self>, category: StorageCategory, bytes: u64) -> Result<StorageReservation, StorageRefusal> {
        let mut state = self.state.lock();
        self.check_locked(&state, category, bytes, true)?;
        state.reserved[category.index()] = state.reserved[category.index()].saturating_add(bytes);
        Ok(StorageReservation { budget: Arc::clone(self), category, bytes })
    }

    fn check_locked(
        &self,
        state: &State,
        category: StorageCategory,
        bytes: u64,
        refuse_when_paused: bool,
    ) -> Result<(), StorageRefusal> {
        let refusal = |reason, available| Err(StorageRefusal { category, requested: bytes, reason, available });
        if refuse_when_paused && state.paused {
            return refusal(StorageRefusalReason::Paused, 0);
        }
        let Some(free) = state.physical_free else { return refusal(StorageRefusalReason::UnknownVolume, 0) };
        if !state.usage_known {
            return refusal(StorageRefusalReason::UnknownUsage, 0);
        }
        let i = category.index();
        // The charge of the category and of the whole root once this reservation is added.
        let (charge, total) = self.charges(state);
        let new_cat = match category.reservation_mode() {
            ReservationMode::Envelope => state.scanned[i].max(state.reserved[i].saturating_add(bytes)),
            ReservationMode::Additive => charge[i].saturating_add(bytes),
        };
        let added = new_cat.saturating_sub(charge[i]);
        let usable = self.config.cap_bytes.saturating_sub(self.config.safety_margin_bytes);
        if total.saturating_add(added) > usable {
            return refusal(StorageRefusalReason::Cap, usable.saturating_sub(total));
        }
        let budget = self.config.budgets[i];
        // Additive categories with organic growth (the active DB, retained material) may already sit
        // above their budget from scanned bytes alone; their reservations are limited to the
        // reservations' own share of the budget so a growing DB does not block every log rotation.
        let cat_charge_for_budget = match category.reservation_mode() {
            ReservationMode::Envelope => new_cat,
            ReservationMode::Additive => state.reserved[i].saturating_add(bytes),
        };
        if cat_charge_for_budget > budget {
            let used = match category.reservation_mode() {
                ReservationMode::Envelope => charge[i],
                ReservationMode::Additive => state.reserved[i],
            };
            return refusal(StorageRefusalReason::CategoryBudget, budget.saturating_sub(used));
        }
        let avail = free.saturating_sub(self.pending(state)).saturating_sub(self.config.physical_margin_bytes);
        if added > avail {
            return refusal(StorageRefusalReason::PhysicalVolume, avail);
        }
        Ok(())
    }

    /// **Reclaim before use**: run the obsolete-data reclaimers, rescan, reserve; if still refused for
    /// lack of space, reclaim under pressure (never liability material), rescan and try once more.
    pub fn reserve_after_reclaim(
        self: &Arc<Self>,
        category: StorageCategory,
        bytes: u64,
    ) -> Result<StorageReservation, StorageRefusal> {
        self.refresh_measurement();
        {
            let state = self.state.lock();
            let reason = if state.physical_free.is_none() {
                Some(StorageRefusalReason::UnknownVolume)
            } else if !state.usage_known {
                Some(StorageRefusalReason::UnknownUsage)
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(StorageRefusal { category, requested: bytes, reason, available: 0 });
            }
        }
        self.run_reclaimers(ReclaimMode::Obsolete);
        self.refresh_measurement();
        match self.reserve(category, bytes) {
            Ok(r) => Ok(r),
            Err(refusal) if matches!(refusal.reason, StorageRefusalReason::Cap | StorageRefusalReason::PhysicalVolume) => {
                let need = bytes.saturating_sub(refusal.available);
                self.run_reclaimers(ReclaimMode::UnderPressure { need });
                self.refresh_measurement();
                self.reserve(category, bytes)
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// Run every reclaimer once; the bytes they report freed.
    pub fn run_reclaimers(&self, mode: ReclaimMode) -> u64 {
        let initial = self.snapshot();
        if !initial.usage_known || initial.physical_free.is_none() {
            return 0;
        }
        let reclaimers = self.reclaimers.lock().clone();
        let mut reported = 0u64;
        let mut headroom = initial.headroom;
        for r in reclaimers {
            let request = match mode {
                ReclaimMode::UnderPressure { need } => {
                    let remaining = need.saturating_sub(headroom.saturating_sub(initial.headroom));
                    if remaining == 0 {
                        break;
                    }
                    ReclaimMode::UnderPressure { need: remaining }
                }
                ReclaimMode::Obsolete => ReclaimMode::Obsolete,
            };
            let bytes = r.reclaim(request);
            if bytes > 0 {
                log::info!("[storage] reclaimer {} reported {} bytes ({:?})", r.name(), bytes, request);
                reported = reported.saturating_add(bytes);
                if matches!(mode, ReclaimMode::UnderPressure { .. }) {
                    // Unlinking shared extents can lower the managed allocation
                    // while leaving the limiting volume headroom unchanged.
                    self.refresh_measurement();
                    let snapshot = self.snapshot();
                    if !snapshot.usage_known || snapshot.physical_free.is_none() {
                        break;
                    }
                    headroom = snapshot.headroom;
                }
            }
        }
        reported
    }

    /// Scan and probe, without changing the pause state.
    pub fn refresh_measurement(&self) {
        let _measurement = self.measurement_lock.lock();
        let published = self.state.lock().retained_pending_scan;
        let scanned = self.scan();
        let free = (self.probe)(&self.config.root);
        let mut state = self.state.lock();
        state.usage_known = scanned.is_ok();
        match scanned {
            Ok(counts) => {
                state.scanned = counts;
                state.reserved[StorageCategory::PalwRetained.index()] -= published;
                state.retained_pending_scan -= published;
            }
            Err(error) => log::warn!("[storage] incomplete allocation scan: {error}"),
        }
        state.physical_free = free;
    }

    /// **One monitor tick**: measure, and enter or leave the low-space pause. Before pausing it
    /// reclaims under pressure; pause hooks run (outside the lock) on entry. Returns the snapshot.
    pub fn refresh(&self) -> StorageSnapshot {
        self.refresh_measurement();
        let shortfall = || {
            let state = self.state.lock();
            let headroom = self.headroom(&state);
            // Below the margin — or still paused and not yet back above the resume margin — reclaim
            // first: data may have become reclaimable since the last tick.
            (state.usage_known
                && state.physical_free.is_some()
                && (headroom < self.config.safety_margin_bytes || (state.paused && headroom < self.config.resume_margin_bytes)))
                .then(|| self.config.resume_margin_bytes - headroom.min(self.config.resume_margin_bytes))
        };
        if shortfall().is_some() {
            self.run_reclaimers(ReclaimMode::Obsolete);
            self.refresh_measurement();
            if let Some(need) = shortfall() {
                self.run_reclaimers(ReclaimMode::UnderPressure { need });
                self.refresh_measurement();
            }
        }
        let (entered, left) = {
            let mut state = self.state.lock();
            let headroom = self.headroom(&state);
            let mut entered = false;
            let mut left = false;
            if !state.paused && (!state.usage_known || state.physical_free.is_none() || headroom < self.config.safety_margin_bytes) {
                state.paused = true;
                state.paused_since = Some(Instant::now());
                self.paused_flag.store(true, Ordering::Release);
                entered = true;
            } else if state.paused && state.usage_known && state.physical_free.is_some() && headroom >= self.config.resume_margin_bytes
            {
                state.paused = false;
                state.paused_since = None;
                self.paused_flag.store(false, Ordering::Release);
                left = true;
            }
            (entered, left)
        };
        if entered {
            log::warn!(
                "[storage] capacity measurement unavailable or headroom under the safety margin of {} bytes: PAUSING write intake (IBD, block relay, block submission). \
                 State is flushed; nothing is invalidated. The node resumes once {} bytes are free under the cap.",
                self.config.safety_margin_bytes,
                self.config.resume_margin_bytes
            );
            let mut hooks = self.pause_hooks.lock();
            hooks.retain(|entry| (entry.live)());
            for hook in hooks.iter() {
                (hook.flush)();
            }
        }
        if left {
            log::info!("[storage] headroom recovered: resuming write intake");
            self.resumed.notify(usize::MAX);
        }
        self.snapshot()
    }

    /// How long the node has been in the low-space pause.
    pub fn paused_for(&self) -> Option<Duration> {
        self.state.lock().paused_since.map(|t| t.elapsed())
    }

    pub fn snapshot(&self) -> StorageSnapshot {
        let state = self.state.lock();
        let (charge, charge_total) = self.charges(&state);
        StorageSnapshot {
            usage_known: state.usage_known,
            scanned: state.scanned,
            reserved: state.reserved,
            charge,
            charge_total,
            cap_bytes: self.config.cap_bytes,
            physical_free: state.physical_free,
            headroom: self.headroom(&state),
            paused: state.paused,
        }
    }

    fn release(&self, category: StorageCategory, bytes: u64) {
        let mut state = self.state.lock();
        let i = category.index();
        state.reserved[i] = state.reserved[i].saturating_sub(bytes);
    }

    fn try_grow(&self, category: StorageCategory, extra: u64) -> Result<(), StorageRefusal> {
        let mut state = self.state.lock();
        // Growing an existing reservation is not refused by the pause itself — the write it covers is
        // already in progress; finishing it cleanly is what releases space — but it never crosses
        // a limit.
        self.check_locked(&state, category, extra, false)?;
        state.reserved[category.index()] = state.reserved[category.index()].saturating_add(extra);
        Ok(())
    }

    /// Allocated bytes per category, from a walk of the root and every registered path.
    fn scan(&self) -> std::io::Result<[u64; STORAGE_CATEGORY_COUNT]> {
        let paths = self.paths.lock().clone();
        #[cfg(unix)]
        let holder_dir = self.config.qf1_holder_dir.as_deref();
        #[cfg(not(unix))]
        let holder_dir = None;
        scan_managed_paths(&self.config.root, &paths, holder_dir, &|| false)
    }
}

/// Periodic storage telemetry for a node without a storage cap. The cache
/// starts empty and a failed scan invalidates the current observation.
pub struct StorageUsage {
    root: PathBuf,
    paths: Vec<(PathBuf, StorageCategory)>,
    holder_dir: Option<PathBuf>,
    measured_bytes: Mutex<Option<u64>>,
}

impl StorageUsage {
    pub fn new(root: PathBuf, paths: impl IntoIterator<Item = (PathBuf, StorageCategory)>, holder_dir: Option<PathBuf>) -> Self {
        let mut assigned = vec![(root.clone(), StorageCategory::Other)];
        for (path, category) in paths {
            assign_storage_path(&mut assigned, path, category);
        }
        Self { root, paths: assigned, holder_dir, measured_bytes: Mutex::new(None) }
    }

    pub fn refresh(&self) -> std::io::Result<()> {
        self.refresh_until(|| false)
    }

    /// Only the optional telemetry walk may be cancelled. A partial scan
    /// cannot replace a complete sample or influence storage enforcement.
    pub fn refresh_until(&self, cancelled: impl Fn() -> bool) -> std::io::Result<()> {
        let measured = scan_managed_paths(&self.root, &self.paths, self.holder_dir.as_deref(), &cancelled);
        *self.measured_bytes.lock() = measured.as_ref().ok().map(sum_scanned_bytes);
        measured.map(|_| ())
    }

    pub fn measured_bytes(&self) -> Option<u64> {
        *self.measured_bytes.lock()
    }
}

fn assign_storage_path(paths: &mut Vec<(PathBuf, StorageCategory)>, path: PathBuf, category: StorageCategory) {
    paths.retain(|(existing, _)| *existing != path);
    paths.push((path, category));
    paths.sort_by_key(|(path, _)| std::cmp::Reverse(path.as_os_str().len()));
}

fn sum_scanned_bytes(counts: &[u64; STORAGE_CATEGORY_COUNT]) -> u64 {
    counts.iter().copied().fold(0, u64::saturating_add)
}

fn check_scan_cancelled(cancelled: &impl Fn() -> bool) -> std::io::Result<()> {
    if cancelled() {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

fn scan_managed_paths(
    root: &Path,
    paths: &[(PathBuf, StorageCategory)],
    _holder_dir: Option<&Path>,
    cancelled: &impl Fn() -> bool,
) -> std::io::Result<[u64; STORAGE_CATEGORY_COUNT]> {
    check_scan_cancelled(cancelled)?;
    let mut out = [0u64; STORAGE_CATEGORY_COUNT];
    #[cfg(unix)]
    let disclosures = scan_holder_disclosures(_holder_dir, &mut out[StorageCategory::PalwRetained.index()], cancelled)?;
    // Aliases within a category share one allocation. Across categories each
    // owner still needs headroom for its own reservation envelope.
    #[cfg(unix)]
    let mut category_links = std::collections::HashSet::new();
    // An external assignment may itself contain other assignments or the managed root.
    // Walk each outermost tree once, still attributing files by the longest prefix.
    for (top, _) in paths {
        check_scan_cancelled(cancelled)?;
        if paths.iter().any(|(other, _)| other != top && top.starts_with(other)) {
            continue;
        }
        let mut charge = |file: &Path, meta: &std::fs::Metadata| {
            #[cfg(unix)]
            if !disclosures.is_empty() {
                use std::os::unix::fs::MetadataExt;
                if disclosures.contains(&(meta.dev(), meta.ino())) {
                    return;
                }
            }
            let category = classify(paths, file);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() > 1 && !category_links.insert((category.index(), meta.dev(), meta.ino())) {
                    return;
                }
            }
            out[category.index()] = out[category.index()].saturating_add(allocated_bytes(meta));
        };
        if top.as_path() != root {
            match std::fs::metadata(top) {
                Ok(meta) if meta.is_file() => {
                    charge(top, &meta);
                    continue;
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(std::io::Error::new(err.kind(), format!("{}: {err}", top.display()))),
            }
        }
        walk(top, &mut charge, cancelled)?;
    }
    // Compaction may remove optional descendants during a walk. The managed
    // root itself must still be readable, even if an outer assignment covered it.
    check_scan_cancelled(cancelled)?;
    std::fs::read_dir(root)?;
    Ok(out)
}

/// Account for durable End disclosures even when the configured holder is outside the managed tree.
#[cfg(unix)]
fn scan_holder_disclosures(
    directory: Option<&Path>,
    bytes: &mut u64,
    cancelled: &impl Fn() -> bool,
) -> std::io::Result<std::collections::HashSet<(u64, u64)>> {
    use std::os::unix::fs::MetadataExt;
    let mut files = std::collections::HashSet::new();
    let Some(dir) = directory else { return Ok(files) };
    for entry in std::fs::read_dir(dir)? {
        check_scan_cancelled(cancelled)?;
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".end")) else { continue };
        if id.len() != 128 || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            continue;
        }
        let meta = match std::fs::symlink_metadata(entry.path()) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if meta.is_file() && files.insert((meta.dev(), meta.ino())) {
            *bytes = bytes.saturating_add(allocated_bytes(&meta));
        }
    }
    Ok(files)
}

/// The category of a file: the longest assigned prefix; RocksDB WAL and info-log files of the
/// active DBs are maintenance overhead.
fn classify(paths: &[(PathBuf, StorageCategory)], file: &Path) -> StorageCategory {
    let category = paths.iter().find(|(p, _)| file.starts_with(p)).map(|(_, c)| *c).unwrap_or(StorageCategory::Other);
    if category == StorageCategory::ActiveDb
        && let Some(name) = file.file_name().and_then(|n| n.to_str())
        && (name.ends_with(".log") || name == "LOG" || name.starts_with("LOG.old"))
    {
        return StorageCategory::WalMaintenance;
    }
    category
}

/// Do not follow descendant symlinks. A missing entry is normal during compaction,
/// and optional assigned paths may not exist yet. Other errors invalidate the scan.
fn walk(top: &Path, f: &mut impl FnMut(&Path, &std::fs::Metadata), cancelled: &impl Fn() -> bool) -> std::io::Result<()> {
    use std::{fs, io::ErrorKind};
    let mut dirs = vec![top.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        check_scan_cancelled(cancelled)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(std::io::Error::new(err.kind(), format!("{}: {err}", dir.display()))),
        };
        for entry in entries {
            check_scan_cancelled(cancelled)?;
            let path = entry?.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) => return Err(std::io::Error::new(err.kind(), format!("{}: {err}", path.display()))),
            };
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file() {
                f(&path, &meta);
            }
        }
    }
    Ok(())
}

/// The bytes a file occupies on disk (allocated blocks on unix, so preallocated WAL tails count).
pub fn allocated_bytes(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.blocks().saturating_mul(512)
    }
    #[cfg(not(unix))]
    {
        meta.len()
    }
}

/// Allocated bytes of everything under `path` (a file or a directory).
pub fn disk_usage(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if meta.is_file() {
        return allocated_bytes(&meta);
    }
    let mut total = 0u64;
    let _ = walk(path, &mut |_, meta| total = total.saturating_add(allocated_bytes(meta)), &|| false);
    total
}

/// Available and total bytes on the filesystem where a write to this path will land.
/// A not-yet-created directory inherits its closest existing parent's filesystem.
pub fn volume_space(path: &Path) -> Option<(u64, u64)> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut path = std::path::absolute(path).ok()?;
        loop {
            match std::fs::symlink_metadata(&path) {
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && path.pop() => (),
                Err(_) => return None,
            }
        }
        let probe = path.canonicalize().ok()?;
        #[cfg(unix)]
        {
            use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
            let path = CString::new(probe.as_os_str().as_bytes()).ok()?;
            let mut stat = MaybeUninit::<libc::statvfs>::uninit();
            // SAFETY: path is NUL-terminated and stat points to writable storage.
            if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
                return None;
            }
            // SAFETY: successful statvfs initialized the structure.
            let stat = unsafe { stat.assume_init() };
            // statvfs widths vary across Unix targets.
            fn widen(value: impl Into<u64>) -> u64 {
                value.into()
            }
            let unit = widen(stat.f_frsize);
            if unit == 0 {
                return None;
            }
            Some((widen(stat.f_bavail).checked_mul(unit)?, widen(stat.f_blocks).checked_mul(unit)?))
        }
        #[cfg(not(unix))]
        {
            let disks = sysinfo::Disks::new_with_refreshed_list();
            disks
                .list()
                .iter()
                .filter(|d| probe.starts_with(d.mount_point()))
                .max_by_key(|d| d.mount_point().as_os_str().len())
                .map(|d| (d.available_space(), d.total_space()))
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

pub fn volume_free_bytes(path: &Path) -> Option<u64> {
    volume_space(path).map(|(free, _)| free)
}

/// Allocate one new directory under an operator-owned generation root.
/// Count *all* sibling directories, even incomplete attempts without a
/// manifest. Never evict an old generation to create a slot. Writers and
/// external rotation must cooperate on this same local directory lock.
#[cfg(unix)]
pub fn create_generation_directory(destination: &Path, limit: std::num::NonZeroU16) -> std::io::Result<()> {
    use std::{fs, io, os::{fd::AsRawFd, unix::fs::MetadataExt}};
    let parent = destination.parent().filter(|_| destination.file_name().is_some()).ok_or(io::ErrorKind::InvalidInput)?;
    if parent.canonicalize()? != parent {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let lock = fs::File::open(parent)?;
    // SAFETY: lock owns the directory descriptor through the count, mkdir and sync.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let held = lock.metadata()?;
    let mut left = limit.get();
    for (index, row) in fs::read_dir(parent)?.enumerate() {
        if index >= 65536 {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "generation root has too many entries"));
        }
        let kind = row?.file_type()?;
        if kind.is_symlink() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "symlink in generation root"));
        }
        if kind.is_dir() {
            left -= 1;
            if left == 0 {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "generation limit reached, retain pinned backups"));
            }
        }
    }
    let now = fs::symlink_metadata(parent)?;
    if !now.is_dir() || (held.dev(), held.ino()) != (now.dev(), now.ino()) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "generation root changed during reservation"));
    }
    fs::create_dir(destination)?;
    lock.sync_all()
}

#[cfg(not(unix))]
pub fn create_generation_directory(_: &Path, _: std::num::NonZeroU16) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "generation export needs local directory locking"))
}

/// A held reservation; released on drop.
pub struct StorageReservation {
    budget: Arc<StorageBudget>,
    category: StorageCategory,
    bytes: u64,
}

impl StorageReservation {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Minimum *fresh* free space for the outstanding writes. Published
    /// material already affects a new volume probe even before the scanner
    /// sees it. Snapshot first so a concurrent publication cannot be missed
    /// both here and by the subsequent filesystem probe.
    pub fn required_free_before_retained_write(&self) -> Option<u64> {
        let state = self.budget.state.lock();
        self.required_free(&state)
    }

    fn required_free(&self, state: &State) -> Option<u64> {
        self.budget.pending(state).checked_sub(state.retained_pending_scan)?.checked_add(self.budget.config.physical_margin_bytes)
    }

    /// Check the target volume before creating an independent scratch directory.
    /// A point-in-time check only. Do not scan, reclaim or hold the state lock during I/O.
    pub fn check_fresh_allocation(&self, path: &Path) -> Result<(), StorageRefusal> {
        let refused = |reason, available| StorageRefusal { category: self.category, requested: self.bytes, reason, available };
        let required_now = || {
            let state = self.budget.state.lock();
            if state.paused {
                return Err(refused(StorageRefusalReason::Paused, 0));
            }
            if !state.usage_known {
                return Err(refused(StorageRefusalReason::UnknownUsage, 0));
            }
            // The last scan can belong to a deleted generation. No outstanding
            // reservation in this envelope can rely on those bytes being written.
            let extra = match self.category.reservation_mode() {
                ReservationMode::Additive => 0,
                ReservationMode::Envelope => {
                    let i = self.category.index();
                    state.reserved[i].min(state.scanned[i])
                }
            };
            self.required_free(&state)
                .and_then(|bytes| bytes.checked_add(extra))
                .ok_or_else(|| refused(StorageRefusalReason::PhysicalVolume, 0))
        };
        let before = required_now()?;
        let free = (self.budget.probe)(path).ok_or_else(|| refused(StorageRefusalReason::UnknownVolume, 0))?;
        let required = before.max(required_now()?);
        if free < required {
            let other = required.saturating_sub(self.bytes);
            return Err(refused(StorageRefusalReason::PhysicalVolume, free.saturating_sub(other)));
        }
        Ok(())
    }

    /// Keep the written part of a retained-material reservation charged until
    /// a complete measurement. Drop releases only the unused estimate.
    pub fn handoff_retained(&mut self, bytes: u64) {
        assert_eq!(self.category, StorageCategory::PalwRetained);
        assert!(bytes <= self.bytes);
        self.budget.state.lock().retained_pending_scan += bytes;
        self.bytes -= bytes;
    }

    pub fn category(&self) -> StorageCategory {
        self.category
    }

    /// Make sure the reservation covers at least `bytes` (a stream whose total is known only once
    /// it starts). Refused growth leaves the reservation as it was.
    pub fn ensure(&mut self, bytes: u64) -> Result<(), StorageRefusal> {
        if bytes <= self.bytes {
            return Ok(());
        }
        let extra = bytes - self.bytes;
        self.budget.try_grow(self.category, extra)?;
        self.bytes = bytes;
        Ok(())
    }
}

impl Drop for StorageReservation {
    fn drop(&mut self) {
        self.budget.release(self.category, self.bytes);
    }
}

impl fmt::Debug for StorageReservation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StorageReservation").field("category", &self.category).field("bytes", &self.bytes).finish()
    }
}

static GLOBAL: OnceLock<Arc<StorageBudget>> = OnceLock::new();

/// Install the process's budget (the daemon does this once when `--storage-cap-bytes` is set).
/// A second install is refused and returns the argument back.
pub fn install_global(budget: Arc<StorageBudget>) -> Result<(), Arc<StorageBudget>> {
    GLOBAL.set(budget)
}

/// The process's budget, if the node runs with one.
pub fn global() -> Option<&'static Arc<StorageBudget>> {
    GLOBAL.get()
}

/// Reserve through the process's budget for a small, frequent write: the reservation is taken at
/// once when it fits, and only a refusal for lack of space runs the reclaimers (one scan) and tries
/// again. `Ok(None)` when no budget is installed (unchanged behaviour).
pub fn reserve_global(category: StorageCategory, bytes: u64) -> Result<Option<StorageReservation>, StorageRefusal> {
    match global() {
        Some(b) => match b.reserve(category, bytes) {
            Ok(r) => Ok(Some(r)),
            Err(refusal) if matches!(refusal.reason, StorageRefusalReason::Cap | StorageRefusalReason::PhysicalVolume) => {
                b.reserve_after_reclaim(category, bytes).map(Some)
            }
            Err(refusal) => Err(refusal),
        },
        None => Ok(None),
    }
}

/// Reserve through the process's budget for a LARGE operation (an IBD spill, a staging DB): obsolete
/// data is always reclaimed first, so new temp space is never taken while reclaimable history sits
/// on disk. `Ok(None)` when no budget is installed.
pub fn reserve_global_after_reclaim(category: StorageCategory, bytes: u64) -> Result<Option<StorageReservation>, StorageRefusal> {
    match global() {
        Some(b) => b.reserve_after_reclaim(category, bytes).map(Some),
        None => Ok(None),
    }
}

/// `true` unless an installed budget is in the low-space pause.
pub fn global_writable() -> bool {
    global().is_none_or(|b| !b.is_paused())
}

/// Wait for an installed budget to leave the low-space pause (immediate without a budget).
pub async fn wait_global_writable() {
    if let Some(b) = global() {
        b.wait_until_writable().await;
    }
}

/// The directory managed temp / spill files go to: `<root>/storage-tmp` when a budget is installed,
/// otherwise the OS temp dir (unchanged behaviour).
pub fn managed_temp_dir() -> PathBuf {
    match global() {
        Some(b) => {
            let dir = b.root().join(STORAGE_TMP_DIR);
            let _ = std::fs::create_dir_all(&dir);
            dir
        }
        None => std::env::temp_dir(),
    }
}

/// The managed temp directory's name under the root.
pub const STORAGE_TMP_DIR: &str = "storage-tmp";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncapped_storage_usage_reports_only_a_complete_measurement() {
        let temp = tempdir("uncapped-usage");
        let root = temp.join("node");
        let external = temp.join("logs");
        std::fs::create_dir(&root).unwrap();
        let usage = StorageUsage::new(root.clone(), [(external.clone(), StorageCategory::Logs)], None);
        assert_eq!(usage.measured_bytes(), None);
        usage.refresh().unwrap();
        assert_eq!(usage.measured_bytes(), Some(0));

        std::fs::create_dir(&external).unwrap();
        let sst = root.join("000001.sst");
        let log = external.join("kaspad.log");
        std::fs::write(&sst, [1; 4_096]).unwrap();
        std::fs::write(&log, [2; 4_096]).unwrap();
        assert_eq!(usage.measured_bytes(), Some(0), "the read does not rescan");
        usage.refresh().unwrap();
        let actual = allocated_bytes(&std::fs::metadata(&sst).unwrap()) + allocated_bytes(&std::fs::metadata(&log).unwrap());
        assert!(actual > 0);
        assert_eq!(usage.measured_bytes(), Some(actual));

        let checks = std::cell::Cell::new(0);
        let cancelled = usage.refresh_until(|| {
            checks.set(checks.get() + 1);
            checks.get() > 3
        });
        assert_eq!(cancelled.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(usage.measured_bytes(), None);
        usage.refresh().unwrap();
        assert_eq!(usage.measured_bytes(), Some(actual));

        std::fs::rename(&root, temp.join("missing")).unwrap();
        assert!(usage.refresh().is_err());
        assert_eq!(usage.measured_bytes(), None);
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn capped_storage_sample_excludes_reservations_and_stale_counts() {
        let mut sample = StorageSnapshot::default();
        sample.reserved[StorageCategory::ActiveDb.index()] = 1_024;
        assert_eq!(sample.measured_bytes(), None);
        sample.usage_known = true;
        assert_eq!(sample.measured_bytes(), Some(0));
        sample.scanned[StorageCategory::ActiveDb.index()] = 256;
        assert_eq!(sample.measured_bytes(), Some(256));
        sample.usage_known = false;
        assert_eq!(sample.measured_bytes(), None);
    }
    use std::sync::atomic::AtomicU64;

    const MB: u64 = 1_000_000;

    #[cfg(unix)]
    #[test]
    fn volume_probe_resolves_future_directory_and_fails_closed_on_broken_links() {
        let root = tempdir("volume-probe");
        let (_, total) = volume_space(&root).unwrap();
        assert!(total > 0);
        let link = root.join("target");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        assert_eq!(volume_space(&link.join("future/capture")).unwrap().1, total);
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(root.join("missing"), &link).unwrap();
        assert!(volume_space(&link.join("future/capture")).is_none());
        let file = root.join("file");
        std::fs::write(&file, b"existing").unwrap();
        assert!(volume_space(&file.join("capture")).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn spill_collection_preserves_named_worker_material() {
        let root = tempdir("live-material");
        let spill = root.join("misaka-palw-snapshot-interrupted.spill");
        let tokenizer = root.join("misaka-rooted-tokenizer-live");
        std::fs::write(&spill, b"abandoned").unwrap();
        std::fs::write(&tokenizer, b"active").unwrap();
        reclaim_temp_dir(&root, Duration::ZERO);
        assert!(!spill.exists());
        assert_eq!(std::fs::read(&tokenizer).unwrap(), b"active");
        std::fs::remove_dir_all(root).unwrap();
    }

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("storage-budget-{tag}-{}-{}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A volume of `size` bytes that the test fills by writing files under `root`.
    fn fake_volume(root: PathBuf, size: u64) -> FreeSpaceProbe {
        Arc::new(move |_| Some(size.saturating_sub(disk_usage(&root))))
    }

    fn write_file(path: &Path, bytes: u64) {
        use std::io::Write;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        let chunk = vec![0xA5u8; 64 * 1024];
        let mut left = bytes;
        while left > 0 {
            let n = left.min(chunk.len() as u64) as usize;
            f.write_all(&chunk[..n]).unwrap();
            left -= n as u64;
        }
        f.sync_all().unwrap();
    }

    /// A 50 MB cap with the design shape: active 17.5, staging 17.5, wal 6.67, retained 3.33,
    /// spill 1.34, logs 3.33, other 0.33 (MB), margin 1 MB, resume 2 MB.
    fn budget_50mb(root: &Path, volume: u64) -> Arc<StorageBudget> {
        let mut config = StorageBudgetConfig::for_cap(root.to_path_buf(), 50 * MB);
        config.safety_margin_bytes = MB;
        config.resume_margin_bytes = 2 * MB;
        config.physical_margin_bytes = 0;
        let b = StorageBudget::with_probe(config, fake_volume(root.to_path_buf(), volume));
        b.assign_path(root.join("datadir/consensus"), StorageCategory::ActiveDb);
        b.assign_path(root.join("palw-retention"), StorageCategory::PalwRetained);
        b.assign_path(root.join("logs"), StorageCategory::Logs);
        b.assign_path(root.join(STORAGE_TMP_DIR), StorageCategory::IbdSpill);
        b
    }

    #[test]
    fn retained_handoff_holds_written_bytes_until_the_next_complete_scan() {
        let root = tempdir("producer-handoff");
        let budget = budget_50mb(&root, 100 * MB);
        budget.refresh_measurement();
        let category = StorageCategory::PalwRetained;
        let mut hold = budget.reserve(category, 3 * MB).unwrap();
        let path = root.join("palw-retention/attempt.partial");
        write_file(&path, MB);
        hold.handoff_retained(2 * MB);
        drop(hold);
        assert_eq!(budget.snapshot().reserved[category.index()], 2 * MB);
        assert!(budget.reserve(category, 2 * MB).is_err());
        let other = budget.reserve(category, MB).unwrap();
        let competitor = budget.reserve(StorageCategory::Logs, MB).unwrap();
        assert_eq!(other.required_free_before_retained_write(), Some(2 * MB));
        drop(competitor);
        assert_eq!(other.required_free_before_retained_write(), Some(MB));
        budget.refresh_measurement();
        assert_eq!(budget.snapshot().scanned[category.index()], allocated_bytes(&path.metadata().unwrap()));
        assert_eq!(budget.snapshot().reserved[category.index()], MB);
        drop(other);
        budget.refresh_measurement();
        assert_eq!(budget.snapshot().reserved[category.index()], 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retained_publication_during_a_scan_waits_for_the_following_scan() {
        use std::sync::Barrier;
        let root = tempdir("producer-race");
        let gate = Arc::new(Barrier::new(2));
        let armed = Arc::new(AtomicBool::new(false));
        let probe = {
            let gate = gate.clone();
            let armed = armed.clone();
            Arc::new(move |_: &Path| {
                if armed.swap(false, Ordering::SeqCst) {
                    gate.wait();
                    gate.wait();
                }
                Some(100 * MB)
            })
        };
        let mut config = StorageBudgetConfig::for_cap(root.clone(), 50 * MB);
        config.safety_margin_bytes = MB;
        config.physical_margin_bytes = 0;
        let budget = StorageBudget::with_probe(config, probe);
        let category = StorageCategory::PalwRetained;
        let retained = root.join("palw-retention");
        budget.assign_path(retained.clone(), category);
        budget.refresh_measurement();
        let mut hold = budget.reserve(category, MB).unwrap();
        armed.store(true, Ordering::SeqCst);
        std::thread::scope(|scope| {
            scope.spawn(|| budget.refresh_measurement());
            gate.wait();
            write_file(&retained.join("capture"), MB);
            hold.handoff_retained(MB);
            gate.wait();
        });
        assert_eq!(budget.snapshot().reserved[category.index()], MB);
        budget.refresh_measurement();
        assert_eq!(budget.snapshot().reserved[category.index()], 0);
        assert!(budget.snapshot().scanned[category.index()] > 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deep_storage_and_overlapping_external_paths_are_charged_once() {
        let dir = tempdir("deep-overlap");
        let root = dir.join("home");
        let external = dir.join("external");
        let data = root.join("nested/".repeat(24)).join("court");
        let wal = external.join("wal/000001.log");
        write_file(&data, MB);
        write_file(&wal, MB);
        let budget = budget_50mb(&root, 100 * MB);
        budget.assign_path(external.clone(), StorageCategory::Other);
        budget.assign_path(external.join("wal"), StorageCategory::WalMaintenance);
        let log = dir.join("outside.log");
        write_file(&log, MB);
        budget.assign_path(log.clone(), StorageCategory::Logs);
        let snap = budget.refresh();
        assert!(snap.usage_known);
        let court_bytes = allocated_bytes(&std::fs::metadata(&data).unwrap());
        let wal_bytes = allocated_bytes(&std::fs::metadata(&wal).unwrap());
        assert_eq!(snap.scanned[StorageCategory::WalMaintenance.index()], wal_bytes);
        let log_bytes = allocated_bytes(&std::fs::metadata(log).unwrap());
        assert_eq!(snap.scanned[StorageCategory::Logs.index()], log_bytes);
        assert_eq!(snap.charge_total, court_bytes + wal_bytes + log_bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn same_category_links_keep_one_charge_until_the_last_unlink() {
        let dir = tempdir("category-links");
        let file = dir.join("claim.material");
        let alias = dir.join("claim.answer");
        write_file(&file, MB);
        std::fs::hard_link(&file, &alias).unwrap();
        let bytes = allocated_bytes(&std::fs::metadata(&file).unwrap());
        let budget = StorageBudget::with_probe(StorageBudgetConfig::for_cap(dir.clone(), 64 * MB), Arc::new(|_| Some(100 * MB)));
        assert_eq!(budget.refresh().charge_total, bytes);
        std::fs::remove_file(file).unwrap();
        assert_eq!(budget.refresh().charge_total, bytes);
        std::fs::remove_file(alias).unwrap();
        assert_eq!(budget.refresh().charge_total, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn holder_disclosures_charge_existing_and_new_files_across_restart() {
        let dir = tempdir("holder-disclosures");
        let root = dir.join("node");
        let holder = dir.join("holder");
        let first = holder.join(format!("{}.end", "a".repeat(128)));
        let second = holder.join(format!("{}.end", "b".repeat(128)));
        write_file(&first, MB);
        write_file(&holder.join("unrelated.end"), MB);
        write_file(&holder.join("subdir").join(second.file_name().unwrap()), MB);
        std::os::unix::fs::symlink(&first, holder.join(format!("{}.end", "c".repeat(128)))).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::hard_link(&first, root.join("alias")).unwrap();
        let bytes = allocated_bytes(&std::fs::metadata(&first).unwrap());
        let mut config = StorageBudgetConfig::for_cap(root, bytes * 2);
        config.qf1_holder_dir = Some(holder.clone());
        let open = || StorageBudget::with_probe(config.clone(), Arc::new(|_| Some(100 * MB)));
        let budget = open();
        let initial = budget.refresh();
        assert!(initial.usage_known && !initial.paused);
        assert_eq!(initial.scanned[StorageCategory::PalwRetained.index()], bytes);
        assert_eq!(initial.charge_total, bytes);
        write_file(&second, MB);
        let measured = budget.refresh();
        assert_eq!(measured.charge_total, bytes + allocated_bytes(&std::fs::metadata(second).unwrap()));
        assert!(measured.paused);
        drop(budget);
        let reopened = open();
        assert_eq!(reopened.refresh(), measured);
        std::fs::rename(&holder, dir.join("moved-holder")).unwrap();
        let unavailable = reopened.refresh();
        assert!(!unavailable.usage_known && unavailable.paused);
        assert_eq!(unavailable.scanned, measured.scanned);
        std::fs::rename(dir.join("moved-holder"), &holder).unwrap();
        assert_eq!(reopened.refresh(), measured);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn obsolete_cleanup_that_restores_headroom_skips_pressure_collection() {
        let root = tempdir("recovered-after-obsolete");
        let free = Arc::new(Mutex::new(0));
        let probe = free.clone();
        let budget =
            StorageBudget::with_probe(StorageBudgetConfig::for_cap(root.clone(), 50 * MB), Arc::new(move |_| Some(*probe.lock())));
        budget.register_reclaimer(FnReclaimer::new("recover", move |mode| {
            assert!(matches!(mode, ReclaimMode::Obsolete));
            *free.lock() = 100 * MB;
            1
        }));
        let measured = budget.refresh();
        assert!(!measured.paused && measured.headroom > 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn incomplete_scan_preserves_charge_and_pauses_without_reclamation() {
        let dir = tempdir("incomplete");
        let root = dir.join("home");
        write_file(&root.join("court"), MB);
        let budget = budget_50mb(&root, 100 * MB);
        let normal = budget.refresh();
        assert!(normal.charge_total > 0);
        let mut held = budget.reserve(StorageCategory::PalwRetained, MB).unwrap();
        held.handoff_retained(MB);
        drop(held);
        // A path component stopped being a directory. The volume itself is still measurable.
        let external = dir.join("external");
        std::fs::write(&external, b"file").unwrap();
        budget.assign_path(external.join("wal"), StorageCategory::WalMaintenance);
        budget.register_reclaimer(FnReclaimer::new("unexpected collection", |_| panic!("incomplete scan triggered deletion")));
        assert_eq!(budget.reserve_after_reclaim(StorageCategory::Logs, 1).unwrap_err().reason, StorageRefusalReason::UnknownUsage);
        assert_eq!(budget.reserve(StorageCategory::Logs, 1).unwrap_err().reason, StorageRefusalReason::UnknownUsage);
        let failed = budget.refresh();
        assert!(!failed.usage_known && failed.paused && failed.physical_free.is_some());
        assert_eq!((failed.scanned, failed.headroom), (normal.scanned, 0));
        assert_eq!(failed.reserved[StorageCategory::PalwRetained.index()], MB);
        std::fs::remove_file(&external).unwrap();
        std::fs::create_dir(&external).unwrap();
        let recovered = budget.refresh();
        assert!(recovered.usage_known && !recovered.paused);
        assert_eq!(recovered.scanned, normal.scanned);
        assert_eq!(recovered.reserved[StorageCategory::PalwRetained.index()], 0);
        assert!(budget.reserve(StorageCategory::Logs, 1).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_managed_root_preserves_usage_until_it_returns() {
        let dir = tempdir("missing-root");
        let root = dir.join("home");
        let offline = dir.join("offline");
        write_file(&root.join("court"), MB);
        let budget = budget_50mb(&root, 100 * MB);
        let before = budget.refresh();
        assert!(before.usage_known && before.charge_total > 0);
        budget.register_reclaimer(FnReclaimer::new("unexpected collection", |_| panic!("missing root triggered deletion")));
        std::fs::rename(&root, &offline).unwrap();
        assert_eq!(budget.reserve_after_reclaim(StorageCategory::Logs, 1).unwrap_err().reason, StorageRefusalReason::UnknownUsage);
        let missing = budget.refresh();
        assert!(missing.paused && !missing.usage_known);
        assert_eq!((missing.scanned, missing.headroom), (before.scanned, 0));
        assert!(budget.reserve(StorageCategory::Logs, 1).is_err());
        std::fs::rename(offline, &root).unwrap();
        let restored = budget.refresh();
        assert!(restored.usage_known && !restored.paused);
        assert_eq!(restored.scanned, before.scanned);
        assert!(budget.reserve(StorageCategory::Logs, 1).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_volume_pauses_intake_without_authorizing_reclamation() {
        let root = tempdir("unknown-volume");
        let free = Arc::new(Mutex::new(None));
        let source = free.clone();
        let budget = StorageBudget::with_probe(StorageBudgetConfig::for_cap(root.clone(), 50 * MB), Arc::new(move |_| *source.lock()));
        budget.register_reclaimer(FnReclaimer::new("unexpected collection", |_| panic!("unknown free space triggered deletion")));
        assert_eq!(budget.reserve(StorageCategory::Logs, 1).unwrap_err().reason, StorageRefusalReason::UnknownVolume);
        assert_eq!(budget.reserve_after_reclaim(StorageCategory::Logs, 1).unwrap_err().reason, StorageRefusalReason::UnknownVolume);
        budget.refresh();
        assert!(budget.is_paused());
        *free.lock() = Some(100 * MB);
        budget.refresh();
        assert!(!budget.is_paused());
        assert!(budget.reserve(StorageCategory::Logs, 1).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_design_budget_sums_to_the_recommended_cap_and_scales_down() {
        assert_eq!(DESIGN_BUDGET_30GB.iter().sum::<u64>(), RECOMMENDED_STORAGE_CAP_BYTES);
        let small = budgets_for_cap(50 * MB);
        assert!(small.iter().sum::<u64>() <= 50 * MB);
        assert_eq!(small[StorageCategory::ActiveDb.index()], small[StorageCategory::StagingDb.index()]);
        assert!(StorageBudgetConfig::for_cap(PathBuf::from("/x"), 50 * MB).warnings().is_empty());
    }

    #[test]
    fn retained_preflight_is_read_only_and_rechecks_the_live_volume() {
        let root = tempdir("preflight-retained");
        let config = StorageBudgetConfig::for_cap(root.clone(), 50 * MB);
        let category = StorageCategory::PalwRetained;
        let allowance = config.budgets[category.index()];
        let floor = config.physical_margin_bytes;
        let free = Arc::new(Mutex::new(Some(1 << 40)));
        let probe = free.clone();
        let budget = StorageBudget::with_probe(config, Arc::new(move |_| *probe.lock()));
        let mut other = budget.reserve(category, 40).unwrap();
        let original = budget.snapshot().reserved;
        assert_eq!(budget.check_retained_room(&root, allowance).unwrap_err().reason, StorageRefusalReason::CategoryBudget);
        *free.lock() = None;
        assert_eq!(budget.check_retained_room(&root, 10).unwrap_err().reason, StorageRefusalReason::UnknownVolume);
        *free.lock() = Some(floor + 49);
        assert_eq!(budget.check_retained_room(&root, 10).unwrap_err().reason, StorageRefusalReason::PhysicalVolume);
        *free.lock() = Some(floor + 50);
        budget.check_retained_room(&root, 10).unwrap();
        assert_eq!(budget.snapshot().reserved, original);
        other.handoff_retained(20);
        *free.lock() = Some(floor + 30);
        budget.check_retained_room(&root, 10).unwrap();
        *free.lock() = Some(floor + 29);
        assert!(budget.check_retained_room(&root, 10).is_err());
        drop(other);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn source_preflight_leaves_cap_reclaim_to_the_real_reservation() {
        let root = tempdir("retained-cap");
        let budget = StorageBudget::with_probe(
            StorageBudgetConfig::for_cap(root.clone(), 50 * MB),
            Arc::new(|_| Some(1 << 40)),
        );
        let cat = StorageCategory::PalwRetained;
        let reclaimed = Arc::new(AtomicBool::new(false));
        let called = reclaimed.clone();
        budget.register_reclaimer(FnReclaimer::new("only-on-real-reserve", move |_| {
            called.store(true, Ordering::Release);
            0
        }));
        budget.state.lock().scanned[StorageCategory::Other.index()] = 50 * MB;
        assert_eq!(budget.reserve(cat, 1).err().unwrap().reason, StorageRefusalReason::Cap);
        budget.check_retained_room(&root, 1).unwrap();
        assert!(!reclaimed.load(Ordering::Acquire));
        let held = budget.reserve_after_reclaim(cat, 1).unwrap();
        assert!(reclaimed.load(Ordering::Acquire));
        drop(held);
        budget.state.lock().paused = true;
        assert_eq!(budget.check_retained_room(&root, 1).unwrap_err().reason, StorageRefusalReason::Paused);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retained_preflight_rechecks_growth_while_sampling_the_volume() {
        let root = tempdir("retained-growth");
        let config = StorageBudgetConfig::for_cap(root.clone(), 50 * MB);
        let available = config.physical_margin_bytes + 11;
        let other = Arc::new(Mutex::new(None::<StorageReservation>));
        let inflight = Arc::downgrade(&other);
        let budget = StorageBudget::with_probe(
            config,
            Arc::new(move |_| {
                if let Some(hold) = inflight.upgrade().unwrap().lock().as_mut() {
                    hold.ensure(2).unwrap();
                    return Some(available);
                }
                Some(1 << 40)
            }),
        );
        *other.lock() = Some(budget.reserve(StorageCategory::PalwRetained, 1).unwrap());
        let refusal = budget.check_retained_room(&root, 10).unwrap_err();
        assert_eq!(refusal.reason, StorageRefusalReason::PhysicalVolume);
        assert_eq!(refusal.available, 9);
        drop(other.lock().take());
        budget.check_retained_room(&root, 10).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fresh_allocation_includes_a_reservation_grown_during_the_probe() {
        let root = tempdir("fresh-inflight");
        let config = StorageBudgetConfig::for_cap(root.clone(), 50 * MB);
        let available = config.physical_margin_bytes + MB + 1;
        let inflight = Arc::new(Mutex::new(None::<StorageReservation>));
        let during_probe = Arc::downgrade(&inflight);
        let budget = StorageBudget::with_probe(
            config,
            Arc::new(move |_| {
                let inflight = during_probe.upgrade().unwrap();
                let mut guard = inflight.lock();
                if let Some(other) = guard.as_mut() {
                    other.ensure(2).unwrap();
                    return Some(available);
                }
                Some(1 << 40)
            }),
        );
        let scratch = budget.reserve(StorageCategory::IbdSpill, MB).unwrap();
        *inflight.lock() = Some(budget.reserve(StorageCategory::PalwRetained, 1).unwrap());
        let refusal = scratch.check_fresh_allocation(&root).unwrap_err();
        assert_eq!(refusal.reason, StorageRefusalReason::PhysicalVolume);
        assert_eq!(refusal.available, MB - 1);
        drop(inflight.lock().take());
        scratch.check_fresh_allocation(&root).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Deliverable 5a: two concurrent tasks cannot both count the same free bytes.
    #[test]
    fn reservations_prevent_double_use_of_the_same_free_bytes() {
        let root = tempdir("double");
        let b = budget_50mb(&root, 1 << 40);
        b.refresh();
        // Usable = 50 − 1 (margin) = 49 MB; two 30 MB additive reservations cannot both fit even
        // though each alone would.
        let first = b.reserve(StorageCategory::WalMaintenance, 6 * MB).unwrap();
        let mut held = vec![first];
        // Fill the cap with additive "other" reservations up to the category limits: logs 3.33 MB.
        held.push(b.reserve(StorageCategory::Logs, 3 * MB).unwrap());
        let refused = b.reserve(StorageCategory::Logs, MB).unwrap_err();
        assert_eq!(refused.reason, StorageRefusalReason::CategoryBudget, "{refused}");
        // Envelope categories: one IBD spill session of 1.2 MB fits the 1.34 MB budget, a second does not.
        let spill = b.reserve(StorageCategory::IbdSpill, 1_200_000).unwrap();
        assert_eq!(b.reserve(StorageCategory::IbdSpill, 1_200_000).unwrap_err().reason, StorageRefusalReason::CategoryBudget);
        drop(spill);
        let spill_again = b.reserve(StorageCategory::IbdSpill, 1_200_000).unwrap();
        // Cap: active DB bytes on disk + staging reservation must stay under 49 MB.
        write_file(&root.join("datadir/consensus/consensus-001/000001.sst"), 15 * MB);
        b.refresh();
        let staging = b.reserve(StorageCategory::StagingDb, 17 * MB).unwrap();
        let snap = b.snapshot();
        assert!(snap.charge_total <= 49 * MB, "{}", snap.summary_line());
        // Everything else left: 49 − (15 + 17 + 6 + 3 + 1.2) ≈ 6.8 MB; a 7 MB request is refused by the cap.
        let err = b.reserve(StorageCategory::PalwRetained, 7 * MB).unwrap_err();
        assert_eq!(err.reason, StorageRefusalReason::Cap, "{err}");
        assert!(b.reserve(StorageCategory::PalwRetained, 3 * MB).is_ok());
        drop((held, spill_again, staging));
        assert_eq!(b.snapshot().reserved, [0; STORAGE_CATEGORY_COUNT], "every guard released its bytes");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Deliverable 5b: an IBD-like staging DB grows next to the active DB inside its reservation and
    /// the pair never exceeds the cap; a staging DB that would not fit is refused BEFORE it is created.
    #[test]
    fn ibd_like_staging_next_to_the_active_db_stays_within_the_cap() {
        let root = tempdir("staging");
        let b = budget_50mb(&root, 1 << 40);
        let consensus = root.join("datadir/consensus");
        write_file(&consensus.join("consensus-001/000001.sst"), 12 * MB);
        b.refresh();
        // The factory's sequence: reserve, then assign the new dir to the staging category.
        let staging = b.reserve_after_reclaim(StorageCategory::StagingDb, 17 * MB).unwrap();
        b.assign_path(consensus.join("consensus-002"), StorageCategory::StagingDb);
        for i in 0..8 {
            write_file(&consensus.join(format!("consensus-002/{i:06}.sst")), 2 * MB);
            let snap = b.refresh();
            // The envelope does not double-count what the staging DB already wrote.
            assert_eq!(snap.charge[StorageCategory::StagingDb.index()], 17 * MB, "{}", snap.summary_line());
            assert!(snap.charge_total + b.config().safety_margin_bytes <= b.config().cap_bytes, "{}", snap.summary_line());
            assert!(!snap.paused);
        }
        // The commit: staging becomes active, the old active dir is deleted, the reservation released.
        std::fs::remove_dir_all(consensus.join("consensus-001")).unwrap();
        b.unassign_path(&consensus.join("consensus-002"));
        drop(staging);
        let snap = b.refresh();
        assert_eq!(snap.charge[StorageCategory::StagingDb.index()], 0);
        assert!(snap.charge[StorageCategory::ActiveDb.index()] >= 16 * MB);
        // A second staging DB the size of the budget does not fit beside a 16 MB active DB plus a
        // 20 MB retained pile: refused up front, nothing created.
        write_file(&root.join("palw-retention/owed.material"), 20 * MB);
        b.refresh();
        let err = b.reserve_after_reclaim(StorageCategory::StagingDb, 17 * MB).unwrap_err();
        assert_eq!(err.reason, StorageRefusalReason::Cap, "{err}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn repeated_generation_rotation_retains_only_live_flush_hooks_without_a_pause() {
        let root = tempdir("generation-hooks");
        let b = budget_50mb(&root, 1 << 40);
        let permanent = Arc::new(AtomicU64::new(0));
        let calls = permanent.clone();
        b.add_pause_hook(move || { calls.fetch_add(1, Ordering::SeqCst); });
        let active = Arc::new(AtomicU64::new(0));
        let flush = |db: &AtomicU64| { db.fetch_add(1, Ordering::SeqCst); };
        b.add_owned_pause_hook(&active, flush);
        for _ in 0..512 {
            let staging = Arc::new(AtomicU64::new(0));
            b.add_owned_pause_hook(&staging, flush);
            assert_eq!(b.pause_hooks.lock().len(), 3);
            assert_eq!(Arc::strong_count(&staging), 1);
        }
        write_file(&root.join("datadir/consensus/consensus-001/a.sst"), 50 * MB);
        assert!(b.refresh().paused);
        assert_eq!(b.pause_hooks.lock().len(), 2);
        assert_eq!(permanent.load(Ordering::SeqCst), 1);
        assert_eq!(active.load(Ordering::SeqCst), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Deliverable 5c: the low-space pause engages under the margin, hooks run, reservations are
    /// refused, and the node resumes (waking async waiters) once space is reclaimed.
    #[test]
    fn low_space_pauses_intake_then_resumes_when_space_is_reclaimed() {
        let root = tempdir("pause");
        let b = budget_50mb(&root, 1 << 40);
        let flushed = Arc::new(AtomicU64::new(0));
        let f = Arc::clone(&flushed);
        b.add_pause_hook(move || {
            f.fetch_add(1, Ordering::SeqCst);
        });
        write_file(&root.join("datadir/consensus/consensus-001/a.sst"), 30 * MB);
        assert!(!b.refresh().paused);
        // Organic growth of live state (not a reservation) pushes headroom under the 1 MB margin.
        write_file(&root.join("datadir/consensus/consensus-001/b.sst"), 19_500_000);
        let snap = b.refresh();
        assert!(snap.paused, "{}", snap.summary_line());
        assert!(b.is_paused() && !global_writable_for(&b));
        assert_eq!(flushed.load(Ordering::SeqCst), 1, "pause hooks (WAL fsync) ran once on entry");
        assert_eq!(b.reserve(StorageCategory::Logs, 1000).unwrap_err().reason, StorageRefusalReason::Paused);
        // Still paused at 1.5 MB headroom (hysteresis: resume needs 2 MB).
        std::fs::remove_file(root.join("datadir/consensus/consensus-001/b.sst")).unwrap();
        write_file(&root.join("datadir/consensus/consensus-001/b.sst"), 18_500_000);
        assert!(b.refresh().paused);
        assert_eq!(flushed.load(Ordering::SeqCst), 1, "hooks do not re-run while already paused");
        // A waiter blocked on the pause is released by the resume.
        let waiter = {
            let b = Arc::clone(&b);
            std::thread::spawn(move || b.wait_until_writable_blocking(Duration::from_secs(20)))
        };
        std::thread::sleep(Duration::from_millis(100));
        std::fs::remove_file(root.join("datadir/consensus/consensus-001/b.sst")).unwrap();
        let snap = b.refresh();
        assert!(!snap.paused, "{}", snap.summary_line());
        assert!(waiter.join().unwrap(), "the blocked intake was woken by the resume");
        assert!(b.reserve(StorageCategory::Logs, 1000).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn global_writable_for(b: &StorageBudget) -> bool {
        !b.is_paused()
    }

    /// The physical volume is a limit too: a cap larger than the disk does not let reservations
    /// overrun the disk, and pending (not yet written) reservations are subtracted from free space.
    #[test]
    fn the_physical_volume_limits_reservations_below_the_cap() {
        let root = tempdir("phys");
        // A 20 MB "disk" under a 50 MB cap.
        let b = budget_50mb(&root, 20 * MB);
        b.refresh();
        let spill = b.reserve(StorageCategory::IbdSpill, 1_300_000).unwrap();
        let staging = b.reserve(StorageCategory::StagingDb, 17 * MB).unwrap();
        // 20 − 1.3 − 17 = 1.7 MB physically left for new bytes.
        let err = b.reserve(StorageCategory::WalMaintenance, 2 * MB).unwrap_err();
        assert_eq!(err.reason, StorageRefusalReason::PhysicalVolume, "{err}");
        drop((spill, staging));
        std::fs::remove_dir_all(&root).unwrap();
    }

    struct DirReclaimer {
        dir: PathBuf,
        calls: Mutex<Vec<ReclaimMode>>,
        log: Arc<Mutex<Vec<String>>>,
    }
    impl StorageReclaimer for DirReclaimer {
        fn name(&self) -> &str {
            "test-obsolete"
        }
        fn reclaim(&self, mode: ReclaimMode) -> u64 {
            self.calls.lock().push(mode);
            self.log.lock().push(format!("reclaim {mode:?}"));
            if mode != ReclaimMode::Obsolete {
                return 0;
            }
            let freed = disk_usage(&self.dir);
            let _ = std::fs::remove_dir_all(&self.dir);
            freed
        }
    }

    /// Deliverable 5d: obsolete data (an orphaned staging dir) is reclaimed BEFORE the new space is
    /// reserved, so a reservation that only fits after the GC succeeds.
    #[test]
    fn gc_frees_obsolete_data_before_the_reservation_is_taken() {
        let root = tempdir("gc");
        let b = budget_50mb(&root, 1 << 40);
        let orphan = root.join("datadir/consensus/consensus-007");
        write_file(&orphan.join("000001.sst"), 20 * MB);
        write_file(&root.join("datadir/consensus/consensus-008/000001.sst"), 15 * MB);
        b.refresh();
        // Without reclaim the staging reservation does not fit (35 + 17 > 49).
        assert_eq!(b.reserve(StorageCategory::StagingDb, 17 * MB).unwrap_err().reason, StorageRefusalReason::Cap);
        let log = Arc::new(Mutex::new(Vec::new()));
        let r = Arc::new(DirReclaimer { dir: orphan.clone(), calls: Mutex::new(Vec::new()), log: Arc::clone(&log) });
        b.register_reclaimer(r.clone());
        let staging = b.reserve_after_reclaim(StorageCategory::StagingDb, 17 * MB).unwrap();
        assert!(!orphan.exists(), "the orphan went first");
        assert_eq!(r.calls.lock().first(), Some(&ReclaimMode::Obsolete), "obsolete reclaim runs before any reservation");
        assert_eq!(staging.bytes(), 17 * MB);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reported_unlinks_without_measured_headroom_do_not_end_pressure_recovery() {
        let root = tempdir("shared-pressure");
        let b = budget_50mb(&root, 2 * MB);
        b.refresh_measurement();
        b.register_reclaimer(FnReclaimer::new("shared-extents", |_| MB));
        let called = Arc::new(Mutex::new(Vec::new()));
        let observed = called.clone();
        b.register_reclaimer(FnReclaimer::new("next", move |mode| {
            observed.lock().push(mode);
            0
        }));
        let mode = ReclaimMode::UnderPressure { need: MB };
        assert_eq!(b.run_reclaimers(mode), MB);
        assert_eq!(&*called.lock(), &[mode]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A reclaimer that models the retention janitor's contract: it frees only unowed material and
    /// reports what it freed; owed material stays even when the reservation must then be refused.
    struct LiabilityAwareReclaimer {
        dir: PathBuf,
    }
    impl StorageReclaimer for LiabilityAwareReclaimer {
        fn name(&self) -> &str {
            "test-retention"
        }
        fn reclaim(&self, mode: ReclaimMode) -> u64 {
            let ReclaimMode::UnderPressure { mut need } = mode else { return 0 };
            let mut freed = 0;
            for entry in std::fs::read_dir(&self.dir).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if need == 0 || name.starts_with("owed-") {
                    continue;
                }
                let bytes = disk_usage(&entry.path());
                std::fs::remove_file(entry.path()).unwrap();
                freed += bytes;
                need = need.saturating_sub(bytes);
            }
            freed
        }
    }

    /// Deliverable 5e: retained liability material is never deleted to fit; the reservation is refused
    /// instead (and the low-space pause, not deletion, is what a node in that state gets).
    #[test]
    fn retained_liability_material_is_never_deleted_to_fit() {
        let root = tempdir("liability");
        let b = budget_50mb(&root, 1 << 40);
        let retention = root.join("palw-retention");
        write_file(&retention.join("owed-1.material"), 17 * MB);
        write_file(&retention.join("owed-2.material"), 17 * MB);
        write_file(&retention.join("done-3.material"), 5 * MB);
        b.register_reclaimer(Arc::new(LiabilityAwareReclaimer { dir: retention.clone() }));
        b.refresh();
        // 39 MB retained + 17 MB staging > 49: the unowed 5 MB goes, the owed 34 MB stays, refused.
        let err = b.reserve_after_reclaim(StorageCategory::StagingDb, 17 * MB).unwrap_err();
        assert_eq!(err.reason, StorageRefusalReason::Cap, "{err}");
        assert!(!retention.join("done-3.material").exists());
        assert!(retention.join("owed-1.material").exists() && retention.join("owed-2.material").exists());
        // Organic growth of owed material into the margin pauses the node rather than deleting it.
        write_file(&retention.join("owed-4.material"), 19 * MB);
        assert!(b.refresh().paused);
        for n in ["owed-1.material", "owed-2.material", "owed-4.material"] {
            assert!(retention.join(n).exists(), "{n} survived the pause");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn log_reclaim_drops_archives_beyond_the_window_first_and_never_the_active_log() {
        let dir = tempdir("logs");
        write_file(&dir.join("rusty-kaspa.log"), 300_000);
        for n in 1..=10u32 {
            write_file(&dir.join(format!("rusty-kaspa.log.{n}.gz")), 100_000);
        }
        write_file(&dir.join("rusty-kaspa_err.log.3.gz"), 100_000);
        assert!(reclaim_log_archives(&dir, 8, ReclaimMode::Obsolete) >= 200_000);
        assert!(!dir.join("rusty-kaspa.log.9.gz").exists() && !dir.join("rusty-kaspa.log.10.gz").exists());
        assert!(dir.join("rusty-kaspa.log.8.gz").exists(), "inside the window stays in Obsolete mode");
        reclaim_log_archives(&dir, 8, ReclaimMode::UnderPressure { need: 150_000 });
        assert!(!dir.join("rusty-kaspa.log.8.gz").exists() && !dir.join("rusty-kaspa.log.7.gz").exists(), "oldest first");
        assert!(dir.join("rusty-kaspa.log.1.gz").exists());
        assert!(dir.join("rusty-kaspa.log").exists(), "the active log is never reclaimed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rocksdb_wal_and_info_logs_of_the_active_db_are_maintenance_and_growth_is_bounded_by_ensure() {
        let root = tempdir("classify");
        let b = budget_50mb(&root, 1 << 40);
        write_file(&root.join("datadir/consensus/consensus-001/000009.log"), 2 * MB);
        write_file(&root.join("datadir/consensus/consensus-001/LOG.old.123"), MB);
        write_file(&root.join("datadir/consensus/consensus-001/000010.sst"), 3 * MB);
        let snap = b.refresh();
        assert!(snap.scanned[StorageCategory::WalMaintenance.index()] >= 3 * MB);
        assert!(snap.scanned[StorageCategory::ActiveDb.index()] >= 3 * MB && snap.scanned[StorageCategory::ActiveDb.index()] < 4 * MB);
        // A spill whose total is only known once the stream starts grows its reservation, within budget.
        let mut spill = b.reserve(StorageCategory::IbdSpill, 600_000).unwrap();
        spill.ensure(1_300_000).unwrap();
        assert_eq!(spill.bytes(), 1_300_000);
        assert_eq!(spill.ensure(2 * MB).unwrap_err().reason, StorageRefusalReason::CategoryBudget);
        assert_eq!(spill.bytes(), 1_300_000, "refused growth leaves the reservation as it was");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
