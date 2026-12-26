//! Process-local admission for audited retained bytes. Reserve before allocating,
//! carry the lease with the last owner, and reserve simultaneous copies separately.
//! This is an admission bound, not a measurement of allocator RSS.
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum MemoryClass {
    Transport,
    Snapshot,
    Native,
    Cache,
}
impl MemoryClass {
    fn lease_trace_id(self) -> u64 {
        match self {
            Self::Transport | Self::Snapshot | Self::Native => transport_trace_id(),
            Self::Cache => 0,
        }
    }
}
// Correlate leases across layers without retaining owners or exposing process addresses.
// Zero denotes disabled tracing. Budget IDs also cover banks created before logging starts.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

const TRANSPORT_TRACE: &str = "kaspa_core::memory_budget::transport";

#[doc(hidden)]
pub fn transport_trace_id() -> u64 {
    if log::log_enabled!(target: TRANSPORT_TRACE, log::Level::Debug) { next_id() } else { 0 }
}

#[doc(hidden)]
pub fn transport_trace(event: fmt::Arguments<'_>) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        let elapsed = START.get_or_init(std::time::Instant::now).elapsed().as_micros();
        log::debug!(target: TRANSPORT_TRACE, "transport mono_us={elapsed} {event}");
    }
    #[cfg(target_arch = "wasm32")]
    let _ = event;
}

const CLASSES: usize = 4;
const MIB: u64 = 1 << 20;
const DEFAULT_TRANSPORT_BUDGET: u64 = 1536 * MIB;
const MAX_TRANSPORT_BUDGET: u64 = 3072 * MIB;

/// The retained protobuf and the encoder buffers coexist. An IBD provider can
/// provision additional room for a large pruning proof without changing the
/// wire limit or increasing the process-wide capacity.
pub fn transport_budget_limit() -> u64 {
    static LIMIT: OnceLock<u64> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let configured = std::env::var("MISAKA_TRANSPORT_BUDGET_BYTES").ok();
        configured_transport_budget(configured.as_deref())
    })
}

fn configured_transport_budget(value: Option<&str>) -> u64 {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_TRANSPORT_BUDGET)
        .clamp(DEFAULT_TRANSPORT_BUDGET, MAX_TRANSPORT_BUDGET)
}

#[derive(Clone, Debug)]
pub struct MemoryBudgetSnapshot {
    pub limit_bytes: u64,
    pub reserved_bytes: u64,
    pub class_bytes: [u64; CLASSES],
    pub pending_bytes: u64,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MemoryBudgetError {
    pub class: MemoryClass,
    pub requested_bytes: u64,
    pub available_bytes: u64,
    pub external_reason: Option<String>,
}
impl fmt::Display for MemoryBudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} byte budget refused {} bytes ({} available)", self.class, self.requested_bytes, self.available_bytes)?;
        if let Some(reason) = &self.external_reason {
            write!(f, ": {reason}")?;
        }
        Ok(())
    }
}
impl std::error::Error for MemoryBudgetError {}

#[derive(Debug, Default)]
struct Usage {
    total: u64,
    pending: u64,
    classes: [u64; CLASSES],
    // Per-bank order of admission decisions and balance changes. Logging
    // happens after unlocking, so emission timestamps alone can be reordered.
    seq: u64,
}
impl Usage {
    fn advance(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }
}

/// One live observation. Only `available` participates in admission. The provider
/// already deducted its safety margin (128 MiB for the node's live probe).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeadroomSample {
    pub available: Option<u64>,
    pub host_bytes: Option<u64>,
    pub cgroup_bytes: Option<u64>,
    /// Static diagnostic code only, never paths or raw measurement errors.
    pub lazyfree_status: &'static str,
    pub lazyfree_age_ms: Option<u64>,
    /// Eligible before per-cgroup caps. Actual headroom gain can be smaller or zero.
    pub lazyfree_eligible_bytes: u64,
}
impl HeadroomSample {
    fn unavailable(status: &'static str) -> Self {
        Self {
            available: None,
            host_bytes: None,
            cgroup_bytes: None,
            lazyfree_status: status,
            lazyfree_age_ms: None,
            lazyfree_eligible_bytes: 0,
        }
    }
}

struct Reading(Option<u64>);
impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(value) => write!(f, "{value}"),
            None => f.write_str("NA"),
        }
    }
}

struct BudgetRefusal {
    seq: u64,
    class: MemoryClass,
    requested: u64,
    request_pending: bool,
    external: bool,
    total_left: u64,
    class_left: u64,
    sample: HeadroomSample,
    live_left: Option<u64>,
    local_available: u64,
    pending: u64,
    classes: [u64; CLASSES],
}
impl fmt::Display for BudgetRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.external { "external" } else { "local" };
        let [transport, snapshot, native, cache] = self.classes;
        let sample = self.sample;
        let minimum = self.local_available;
        // Preserve the established Native diagnostic field names.
        let cap = if self.class == MemoryClass::Native { "native" } else { "class" };
        write!(
            f,
            "kind={kind} bytes={} request_pending={} total_left={} {cap}_left={} probe_measured={} probe_bytes={} \
             pending_bytes={} live_left={} local_available={minimum} min_total={} min_{cap}={} min_live={} \
             transport_bytes={transport} snapshot_bytes={snapshot} native_bytes={native} cache_bytes={cache} \
             host_bytes={} cgroup_bytes={} lazyfree_status={} lazyfree_age_ms={} lazyfree_eligible_bytes={}",
            self.requested,
            self.request_pending,
            self.total_left,
            self.class_left,
            sample.available.is_some(),
            Reading(sample.available),
            self.pending,
            Reading(self.live_left),
            self.total_left == minimum,
            self.class_left == minimum,
            self.live_left == Some(minimum),
            Reading(sample.host_bytes),
            Reading(sample.cgroup_bytes),
            sample.lazyfree_status,
            Reading(sample.lazyfree_age_ms),
            sample.lazyfree_eligible_bytes,
        )
    }
}

/// All classes share one total. Class caps are ceilings within it, never extra pools.
pub type ExternalMemoryAccounting = dyn Fn([u64; CLASSES], u64) -> Result<(), String> + Send + Sync;
pub struct MemoryBudget {
    trace_id: u64,
    limit: u64,
    class_limits: [u64; CLASSES],
    usage: Mutex<Usage>,
    external: OnceLock<Box<ExternalMemoryAccounting>>,
    headroom: OnceLock<Box<dyn Fn() -> HeadroomSample + Send + Sync>>,
}
impl fmt::Debug for MemoryBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.snapshot().fmt(f)
    }
}
// A full transport trace records every lease. Surface a bounded sample of
// refusals even when tracing is off, using the original admission probe.
#[cfg(not(target_arch = "wasm32"))]
fn take_refusal_sample(next: &AtomicU64, now_secs: u64) -> bool {
    next.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |at| (now_secs >= at).then(|| now_secs.saturating_add(10))).is_ok()
}

impl MemoryBudget {
    #[doc(hidden)]
    pub fn trace_id(&self) -> u64 {
        self.trace_id
    }
    pub fn new(limit: u64, class_limits: [u64; CLASSES]) -> Arc<Self> {
        Arc::new(Self {
            trace_id: next_id(),
            limit,
            class_limits,
            usage: Mutex::new(Usage::default()),
            external: OnceLock::new(),
            headroom: OnceLock::new(),
        })
    }
    fn charge(&self, class: MemoryClass, bytes: u64, pending: bool) -> Result<(u64, u64), MemoryBudgetError> {
        self.charge_observed(class, bytes, pending, |refusal| {
            #[cfg(not(target_arch = "wasm32"))]
            if class == MemoryClass::Transport && log::log_enabled!(target: TRANSPORT_TRACE, log::Level::Warn) {
                static START: OnceLock<std::time::Instant> = OnceLock::new();
                static NEXT: AtomicU64 = AtomicU64::new(0);
                if take_refusal_sample(&NEXT, START.get_or_init(std::time::Instant::now).elapsed().as_secs()) {
                    log::warn!(target: TRANSPORT_TRACE, "transport admission refused bank={} seq={} {refusal}", self.trace_id, refusal.seq);
                }
            }
            if log::log_enabled!(target: TRANSPORT_TRACE, log::Level::Debug) {
                let event = if class == MemoryClass::Native { "native_refused" } else { "budget_refused" };
                transport_trace(format_args!("event={event} bank={} {refusal} class={class:?} seq={}", self.trace_id, refusal.seq));
            }
        })
    }
    fn charge_observed(
        &self,
        class: MemoryClass,
        bytes: u64,
        pending: bool,
        observe: impl FnOnce(BudgetRefusal),
    ) -> Result<(u64, u64), MemoryBudgetError> {
        let mut usage = self.usage.lock().unwrap_or_else(|e| e.into_inner());
        let total_left = self.limit.saturating_sub(usage.total);
        let class_left = self.class_limits[class as usize].saturating_sub(usage.classes[class as usize]);
        // The live probe already excludes resident allocations. Charge only
        // this increment against it; subtracting all retained tickets again
        // can permanently deny tiny requests while their state owners live.
        let sample = self.headroom.get().map_or_else(|| HeadroomSample::unavailable("unconfigured"), |probe| probe());
        let live_left = sample.available.map(|live| live.saturating_sub(usage.pending));
        let available = total_left.min(class_left).min(live_left.unwrap_or(u64::MAX));
        let error = if bytes > available {
            MemoryBudgetError { class, requested_bytes: bytes, available_bytes: available, external_reason: None }
        } else {
            let mut next_classes = usage.classes;
            next_classes[class as usize] += bytes;
            let next_pending = usage.pending + if pending { bytes } else { 0 };
            if let Err(reason) = self.external.get().map_or(Ok(()), |external| external(next_classes, next_pending)) {
                MemoryBudgetError { class, requested_bytes: bytes, available_bytes: 0, external_reason: Some(reason) }
            } else {
                usage.total += bytes;
                usage.pending = next_pending;
                usage.classes = next_classes;
                return Ok((available, usage.advance()));
            }
        };
        if class != MemoryClass::Cache {
            // No second probe, lock acquisition or logging under the usage guard.
            let refusal = BudgetRefusal {
                seq: usage.advance(),
                class,
                requested: bytes,
                request_pending: pending,
                external: error.external_reason.is_some(),
                total_left,
                class_left,
                sample,
                live_left,
                local_available: available,
                pending: usage.pending,
                classes: usage.classes,
            };
            drop(usage);
            observe(refusal);
        }
        Err(error)
    }
    pub fn set_headroom_probe(&self, probe: Box<dyn Fn() -> Option<u64> + Send + Sync>) -> Result<(), String> {
        self.set_headroom_sample_probe(Box::new(move || HeadroomSample {
            available: probe(),
            ..HeadroomSample::unavailable("unknown")
        }))
    }
    pub fn set_headroom_sample_probe(&self, probe: Box<dyn Fn() -> HeadroomSample + Send + Sync>) -> Result<(), String> {
        self.headroom.set(probe).map_err(|_| "byte budget headroom probe is already installed".to_string())
    }
    /// Install a host-accounting bridge once, before services start. The hook
    /// atomically replaces this bank's aggregate, rather than appending a second
    /// reservation for clones, splits or transfers. Never call back into this bank.
    pub fn set_external_accounting(&self, hook: Box<ExternalMemoryAccounting>) -> Result<(), String> {
        let usage = self.usage.lock().unwrap_or_else(|e| e.into_inner());
        if self.external.get().is_some() {
            return Err("byte budget host accounting is already installed".into());
        }
        hook(usage.classes, usage.pending)?;
        self.external.set(hook).map_err(|_| "byte budget host accounting raced startup".to_string())
    }
    /// Reconcile a previously failed host release/phase update. A daemon can
    /// retry this periodically without retaining allocation owners or payloads.
    pub fn refresh_external_accounting(&self) -> Result<(), String> {
        let usage = self.usage.lock().unwrap_or_else(|e| e.into_inner());
        self.external.get().map_or(Ok(()), |hook| hook(usage.classes, usage.pending))
    }
    #[track_caller]
    pub fn try_reserve(self: &Arc<Self>, class: MemoryClass, bytes: u64) -> Result<MemoryLease, MemoryBudgetError> {
        self.reserve_phase(class, bytes, true)
    }
    /// Charge a known retained allocation whose construction boundary is not
    /// represented by this lease. Prefer try_reserve before new construction.
    #[track_caller]
    pub fn try_reserve_retained(self: &Arc<Self>, class: MemoryClass, bytes: u64) -> Result<MemoryLease, MemoryBudgetError> {
        self.reserve_phase(class, bytes, false)
    }
    #[track_caller]
    fn reserve_phase(self: &Arc<Self>, class: MemoryClass, bytes: u64, pending: bool) -> Result<MemoryLease, MemoryBudgetError> {
        let trace_id = class.lease_trace_id();
        let (available, seq) = self.charge(class, bytes, pending)?;
        let lease = MemoryLease(Arc::new(Reservation {
            trace_id,
            budget: Arc::clone(self),
            class,
            bytes,
            pending: AtomicU64::new(if pending { bytes } else { 0 }),
        }));
        if trace_id != 0 {
            let caller = std::panic::Location::caller();
            let file = caller.file().rsplit(['/', '\\']).next().unwrap_or_default();
            transport_trace(format_args!(
                "event=reserve bank={} lease={trace_id} class={class:?} bytes={bytes} pending={pending} \
                 owner={file}:{} available_before={available} seq={seq}",
                self.trace_id,
                caller.line()
            ));
        }
        Ok(lease)
    }
    pub fn snapshot(&self) -> MemoryBudgetSnapshot {
        let usage = self.usage.lock().unwrap_or_else(|e| e.into_inner());
        MemoryBudgetSnapshot {
            limit_bytes: self.limit,
            reserved_bytes: usage.total,
            class_bytes: usage.classes,
            pending_bytes: usage.pending,
        }
    }
}
#[derive(Debug)]
struct Reservation {
    trace_id: u64,
    budget: Arc<MemoryBudget>,
    class: MemoryClass,
    bytes: u64,
    pending: AtomicU64,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        let mut usage = self.budget.usage.lock().unwrap_or_else(|e| e.into_inner());
        usage.total -= self.bytes;
        let pending = self.pending.load(Ordering::Relaxed);
        usage.pending -= pending;
        usage.classes[self.class as usize] -= self.bytes;
        let external_failed = self.budget.external.get().is_some_and(|external| {
            // A failed release may leave a conservative host row. The next
            // mutation replaces that row, including reductions, so it cannot
            // require the stale row's bytes in order to make progress.
            external(usage.classes, usage.pending).is_err()
        });
        let seq = usage.advance();
        let remaining = usage.total;
        let pending_after = usage.pending;
        drop(usage);
        if self.trace_id != 0 {
            transport_trace(format_args!(
                "event=release bank={} lease={} class={:?} bytes={} seq={seq} pending_released={pending} \
                 reserved_after={remaining} pending_after={pending_after} external_failed={external_failed}",
                self.budget.trace_id, self.trace_id, self.class, self.bytes
            ));
        }
    }
}
/// Clones share a reservation: bytes return only when the last clone is dropped.
#[must_use = "keep this lease until the corresponding allocation's last owner is gone"]
#[derive(Clone, Debug)]
pub struct MemoryLease(Arc<Reservation>);
impl MemoryLease {
    #[doc(hidden)]
    pub fn trace_id(&self) -> u64 {
        self.0.trace_id
    }
    pub fn bytes(&self) -> u64 {
        self.0.bytes
    }
    /// Call after the reserved allocation exists. Retention remains charged,
    /// while only not-yet-materialized promises subtract from live headroom.
    /// Clones share this phase transition; repeated calls have no effect.
    pub fn materialized(&self) {
        let mut usage = self.0.budget.usage.lock().unwrap_or_else(|e| e.into_inner());
        let pending = self.0.pending.swap(0, Ordering::Relaxed);
        usage.pending -= pending;
        let external_failed = self.0.budget.external.get().is_some_and(|external| external(usage.classes, usage.pending).is_err());
        if self.0.trace_id != 0 && (pending != 0 || external_failed) {
            let seq = usage.advance();
            let pending_after = usage.pending;
            drop(usage);
            transport_trace(format_args!(
                "event=materialized bank={} lease={} class={:?} pending_released={pending} pending_after={pending_after} \
                 seq={seq} external_failed={external_failed}",
                self.0.budget.trace_id, self.0.trace_id, self.0.class
            ));
        }
    }
    /// Split unique ownership without charging either budget a second time.
    pub fn split(&mut self, bytes: u64) -> Result<Self, MemoryBudgetError> {
        let class = self.0.class;
        let available = if Arc::strong_count(&self.0) == 1 { self.0.bytes } else { 0 };
        if bytes > available || Arc::strong_count(&self.0) != 1 {
            return Err(MemoryBudgetError { class, requested_bytes: bytes, available_bytes: available, external_reason: None });
        }
        let trace_id = class.lease_trace_id();
        let source = Arc::get_mut(&mut self.0).expect("unique lease checked");
        source.bytes -= bytes;
        let pending = source.pending.load(Ordering::Relaxed).min(bytes);
        source.pending.fetch_sub(pending, Ordering::Relaxed);
        let child = Self(Arc::new(Reservation {
            trace_id,
            budget: Arc::clone(&source.budget),
            class,
            bytes,
            pending: AtomicU64::new(pending),
        }));
        if trace_id != 0 {
            transport_trace(format_args!(
                "event=split bank={} source={} lease={trace_id} class={class:?} bytes={bytes} pending_bytes={pending}",
                source.budget.trace_id, source.trace_id
            ));
        }
        Ok(child)
    }
    /// Consolidate unique tickets from the same bank/class without reserving
    /// the transferred bytes again. Refusal returns the original ticket.
    pub fn merge(&mut self, mut other: Self) -> Result<(), Self> {
        if Arc::strong_count(&self.0) != 1
            || Arc::strong_count(&other.0) != 1
            || !Arc::ptr_eq(&self.0.budget, &other.0.budget)
            || self.0.class != other.0.class
        {
            return Err(other);
        }
        let source = Arc::get_mut(&mut other.0).expect("unique merge source");
        let destination = Arc::get_mut(&mut self.0).expect("unique merge target");
        destination.bytes += source.bytes;
        let pending = source.pending.swap(0, Ordering::Relaxed);
        destination.pending.fetch_add(pending, Ordering::Relaxed);
        let transferred = std::mem::take(&mut source.bytes);
        if source.trace_id != 0 || destination.trace_id != 0 {
            transport_trace(format_args!(
                "event=merge source={} lease={} bytes={transferred} bank={} pending_bytes={pending}",
                source.trace_id, destination.trace_id, source.budget.trace_id
            ));
        }
        Ok(())
    }
    /// Increase a uniquely owned reservation before growing its allocation.
    /// Shared leases must reserve a distinct simultaneous allocation instead.
    pub fn grow(&mut self, additional: u64) -> Result<(), MemoryBudgetError> {
        let class = self.0.class;
        let Some(source) = Arc::get_mut(&mut self.0) else {
            return Err(MemoryBudgetError { class, requested_bytes: additional, available_bytes: 0, external_reason: None });
        };
        let (_, seq) = source.budget.charge(class, additional, true)?;
        source.bytes += additional;
        source.pending.fetch_add(additional, Ordering::Relaxed);
        if source.trace_id != 0 {
            transport_trace(format_args!(
                "event=grow lease={} additional={additional} bytes={} bank={} seq={seq}",
                source.trace_id, source.bytes, source.budget.trace_id
            ));
        }
        Ok(())
    }
}

/// Effective capacity includes ancestor cgroups, including a limit at the mount
/// root. It never treats swap as RAM. Off Linux use a finite conservative default.
fn effective_capacity() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        capacity_from(
            &std::fs::read_to_string("/proc/meminfo").ok()?,
            &std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default(),
            |path| std::fs::read_to_string(path).ok(),
        )
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        let bytes = system.total_memory();
        (bytes != 0).then_some(bytes)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}
#[cfg(any(target_os = "linux", test))]
fn capacity_from(meminfo: &str, membership: &str, read: impl Fn(&std::path::Path) -> Option<String>) -> Option<u64> {
    use std::path::{Component, Path};
    let mut limit = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024));
    if let Some(group) = membership.lines().find_map(|line| line.strip_prefix("0::")) {
        let relative = Path::new(group.trim_start_matches('/'));
        if !relative.components().any(|p| matches!(p, Component::ParentDir)) {
            let root = Path::new("/sys/fs/cgroup");
            let mut path = root.join(relative);
            loop {
                if let Some(max) = read(&path.join("memory.max")).and_then(|s| s.trim().parse::<u64>().ok()) {
                    limit = Some(limit.map_or(max, |l| l.min(max)));
                }
                if path == root || !path.pop() {
                    break;
                }
            }
        }
    }
    limit
}

/// Default total: 70% of effective physical capacity. On an unknown platform use
/// 2 GiB. Operators can lower the total via MISAKA_MEMORY_BUDGET_BYTES; the
/// environment cannot raise it above the capacity-derived bound. Leave 30% for
/// unaudited node state, allocator overhead, consensus and other services.
pub fn global_memory_budget() -> &'static Arc<MemoryBudget> {
    static GLOBAL: OnceLock<Arc<MemoryBudget>> = OnceLock::new();
    GLOBAL.get_or_init(|| {
        let derived = effective_capacity().map(|n| n / 10 * 7).unwrap_or(2 << 30);
        let total =
            std::env::var("MISAKA_MEMORY_BUDGET_BYTES").ok().and_then(|s| s.parse::<u64>().ok()).map_or(derived, |n| n.min(derived));
        // Transport can carry a legacy 320 MiB message with simultaneous codec
        // copies. All classes still compete for the same total.
        MemoryBudget::new(
            total,
            [
                total.min(transport_budget_limit()),
                total.saturating_sub((total / 8).min(128 * MIB)),
                total.saturating_sub((total / 8).min(128 * MIB)),
                total.min(512 * MIB),
            ],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn refusal_sample_does_not_repeat_or_rewind() {
        let next = AtomicU64::new(0);
        for (time, expected) in [(0, true), (0, false), (9, false), (10, true), (8, false), (19, false), (21, true)] {
            assert_eq!(take_refusal_sample(&next, time), expected);
        }
    }

    #[test]
    fn transport_budget_override_is_bounded() {
        assert_eq!(configured_transport_budget(None), 1536 * MIB);
        assert_eq!(configured_transport_budget(Some("invalid")), 1536 * MIB);
        assert_eq!(configured_transport_budget(Some("0")), 1536 * MIB);
        assert_eq!(configured_transport_budget(Some("2684354560")), 2560 * MIB);
        assert_eq!(configured_transport_budget(Some("4294967296")), 3072 * MIB);
    }

    #[test]
    fn classes_compete_and_last_owner_releases() {
        let b = MemoryBudget::new(100, [80, 100, 100, 100]);
        let a = b.try_reserve(MemoryClass::Transport, 70).unwrap();
        let copied_owner = a.clone();
        assert!(b.try_reserve(MemoryClass::Transport, 11).is_err());
        assert!(b.try_reserve(MemoryClass::Native, 31).is_err());
        drop(a);
        assert_eq!(b.snapshot().reserved_bytes, 70);
        drop(copied_owner);
        assert!(b.try_reserve(MemoryClass::Native, 100).is_ok());
        assert_eq!(b.snapshot().reserved_bytes, 0);
    }
    #[test]
    fn transfer_growth_failure_and_progress() {
        let b = MemoryBudget::new(100, [100; 4]);
        let mut owner = b.try_reserve(MemoryClass::Native, 80).unwrap();
        let mut split = owner.split(50).unwrap();
        assert_eq!(b.snapshot().reserved_bytes, 80);
        assert!(split.grow(21).is_err());
        assert_eq!(split.bytes(), 50);
        drop(owner);
        split.grow(50).unwrap();
        assert_eq!(b.snapshot().reserved_bytes, 100);
        drop(split);
        assert!(b.try_reserve(MemoryClass::Snapshot, 100).is_ok());
        assert!(b.try_reserve(MemoryClass::Native, u64::MAX).is_err());
    }
    #[test]
    fn shared_lease_cannot_split_or_grow() {
        let b = MemoryBudget::new(100, [100; 4]);
        let mut a = b.try_reserve(MemoryClass::Native, 80).unwrap();
        let copy = a.clone();
        assert!(a.split(10).is_err());
        assert!(a.grow(10).is_err());
        drop(copy);
        assert!(a.split(10).is_ok());
    }
    #[test]
    fn native_refusal_with_and_without_transport_at_fixed_headroom() {
        const REQUEST: u64 = 7_491_124_906;
        const AVAILABLE: u64 = 1_197_762_909;
        // Replay the observed arithmetic with a synthetic total bottleneck.
        // The historical log did not identify the actual limiting component.
        let total = 10 * 1024 * MIB;
        let b = MemoryBudget::new(total, [MAX_TRANSPORT_BUDGET, total, total - 128 * MIB, total]);
        let snapshot = total - MAX_TRANSPORT_BUDGET - AVAILABLE;
        let _snapshot = b.try_reserve_retained(MemoryClass::Snapshot, snapshot).unwrap();
        let transfer = b.try_reserve_retained(MemoryClass::Transport, MAX_TRANSPORT_BUDGET).unwrap();
        b.set_headroom_probe(Box::new(|| Some(8 * 1024 * MIB))).unwrap();
        let check = |transport, expected| {
            let mut observed = false;
            let error = b
                .charge_observed(MemoryClass::Native, REQUEST, true, |row| {
                    assert!(b.usage.try_lock().is_ok());
                    assert_eq!(row.classes, [transport, snapshot, 0, 0]);
                    assert_eq!(row.local_available, expected);
                    assert!(row.to_string().contains("min_total=true min_native=false min_live=false"));
                    observed = true;
                })
                .unwrap_err();
            assert!(observed);
            assert_eq!(error.available_bytes, expected);
            assert_eq!(b.snapshot().reserved_bytes, snapshot + transport);
        };
        check(MAX_TRANSPORT_BUDGET, AVAILABLE);
        drop(transfer);
        check(0, AVAILABLE + MAX_TRANSPORT_BUDGET);
        assert_eq!(REQUEST - (AVAILABLE + MAX_TRANSPORT_BUDGET), 3_072_136_525);
    }

    #[test]
    fn window58_native_and_transport_overlap_releases_only_the_last_owner() {
        // Logical tickets only. Model a shared total bottleneck without
        // attributing the historical difference to any particular owner.
        const REQUEST: u64 = 7_491_124_906;
        const BASE: u64 = 5_223_740_745;
        const TRANSFER: u64 = 2_343_480_007;
        const DELTA: u64 = 300_892_394;
        const TOTAL: u64 = 8_779_016_596;
        let bank = MemoryBudget::new(TOTAL, [MAX_TRANSPORT_BUDGET, TOTAL, TOTAL - 128 * MIB, TOTAL]);
        let baseline = bank.try_reserve_retained(MemoryClass::Native, TOTAL - BASE - TRANSFER).unwrap();
        let transfer = bank.try_reserve_retained(MemoryClass::Transport, TRANSFER).unwrap();
        let refusal = |class, bytes, available| {
            let before = bank.snapshot();
            let mut observation = None;
            let error = bank
                .charge_observed(class, bytes, true, |row| {
                    assert!(bank.usage.try_lock().is_ok());
                    observation = Some(row);
                })
                .unwrap_err();
            let row = observation.unwrap();
            assert_eq!(row.class, class);
            assert_eq!(row.classes, before.class_bytes);
            assert_eq!(row.pending, before.pending_bytes);
            assert_eq!(row.local_available, available);
            assert_eq!(error.available_bytes, available);
            assert_eq!(bank.snapshot().reserved_bytes, before.reserved_bytes);
            assert_eq!(bank.snapshot().pending_bytes, before.pending_bytes);
            row
        };
        let check = |available| {
            let row = refusal(MemoryClass::Native, REQUEST, available);
            assert!(row.to_string().contains("min_total=true min_native=false min_live=false"));
            row.seq
        };
        let first = check(BASE);
        assert_eq!(REQUEST - BASE, 2_267_384_161);
        let control = bank.try_reserve_retained(MemoryClass::Native, 13_443_714).unwrap();
        check(5_210_297_031);
        drop(control);
        let overlap = bank.try_reserve(MemoryClass::Transport, DELTA).unwrap();
        assert_eq!(bank.snapshot().pending_bytes, DELTA);
        let during = check(4_922_848_351);
        assert!(during > first);
        let frame = overlap.clone();
        overlap.materialized();
        drop(overlap);
        assert_eq!(bank.snapshot().pending_bytes, 0);
        let row = refusal(MemoryClass::Transport, 576_853_072, 576_853_071);
        assert!(row.seq > during);
        assert_eq!(row.total_left, 4_922_848_351);
        assert!(row.to_string().contains("min_total=false min_class=true min_live=false"));
        let retry = bank.try_reserve(MemoryClass::Transport, 576_853_071).unwrap();
        assert_eq!(bank.snapshot().class_bytes[MemoryClass::Transport as usize], MAX_TRANSPORT_BUDGET);
        drop(retry);
        check(4_922_848_351);
        drop(frame);
        assert!(check(BASE) > row.seq);
        drop(transfer);
        drop(baseline);
        let mut owner = bank.try_reserve(MemoryClass::Native, REQUEST).unwrap();
        let page = owner.split(DELTA).unwrap();
        assert_eq!(bank.snapshot().reserved_bytes, REQUEST);
        page.materialized();
        page.materialized();
        assert_eq!(bank.snapshot().pending_bytes, REQUEST - DELTA);
        drop(owner);
        assert_eq!(bank.snapshot().reserved_bytes, DELTA);
        assert_eq!(bank.snapshot().pending_bytes, 0);
        drop(page);
        assert_eq!(bank.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn native_refusal_samples_once_and_reports_all_ties_before_mutation() {
        let b = MemoryBudget::new(100, [100, 100, 70, 100]);
        let _cache = b.try_reserve_retained(MemoryClass::Cache, 10).unwrap();
        let _native = b.try_reserve_retained(MemoryClass::Native, 5).unwrap();
        let _transfer = b.try_reserve(MemoryClass::Transport, 20).unwrap();
        let calls = Arc::new(AtomicU64::new(0));
        let counter = calls.clone();
        b.set_headroom_sample_probe(Box::new(move || HeadroomSample {
            available: Some(if counter.fetch_add(1, Ordering::SeqCst) == 0 { 85 } else { 10 }),
            host_bytes: Some(101),
            cgroup_bytes: Some(99),
            lazyfree_status: "fresh",
            lazyfree_age_ms: Some(12),
            lazyfree_eligible_bytes: 4,
        }))
        .unwrap();
        assert!(b.set_headroom_probe(Box::new(|| None)).is_err());
        let mut event = String::new();
        let error = b.charge_observed(MemoryClass::Native, 66, true, |row| event = row.to_string()).unwrap_err();
        assert_eq!(error.available_bytes, 65);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            event,
            "kind=local bytes=66 request_pending=true total_left=65 native_left=65 probe_measured=true probe_bytes=85 \
             pending_bytes=20 live_left=65 local_available=65 min_total=true min_native=true min_live=true \
             transport_bytes=20 snapshot_bytes=0 native_bytes=5 cache_bytes=10 \
             host_bytes=101 cgroup_bytes=99 lazyfree_status=fresh lazyfree_age_ms=12 lazyfree_eligible_bytes=4"
        );
        let error = b.charge_observed(MemoryClass::Native, 1, false, |row| event = row.to_string()).unwrap_err();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(error.available_bytes, 0);
        assert!(event.contains("probe_bytes=10 pending_bytes=20 live_left=0 local_available=0"));
        assert!(event.contains("min_total=false min_native=false min_live=true"));
        assert_eq!(b.snapshot().pending_bytes, 20);
    }

    #[test]
    fn native_refusal_distinguishes_missing_measurement_and_external_veto() {
        let b = MemoryBudget::new(100, [100, 100, 70, 100]);
        b.set_headroom_probe(Box::new(|| None)).unwrap();
        assert!(b.set_headroom_sample_probe(Box::new(|| HeadroomSample::unavailable("unused"))).is_err());
        let mut event = String::new();
        let error = b.charge_observed(MemoryClass::Native, 71, true, |row| event = row.to_string()).unwrap_err();
        assert_eq!(error.available_bytes, 70);
        assert!(event.contains("probe_measured=false probe_bytes=NA pending_bytes=0 live_left=NA"));
        assert!(event.contains("min_total=false min_native=true min_live=false"));
        assert!(event.contains("host_bytes=NA cgroup_bytes=NA lazyfree_status=unknown lazyfree_age_ms=NA"));
        b.set_external_accounting(Box::new(|_, pending| if pending == 0 { Ok(()) } else { Err("private".into()) })).unwrap();
        let error = b.charge_observed(MemoryClass::Native, 70, true, |row| event = row.to_string()).unwrap_err();
        assert_eq!(error.available_bytes, 0);
        assert_eq!(error.external_reason.as_deref(), Some("private"));
        assert!(event.starts_with("kind=external bytes=70 "));
        assert!(event.contains("local_available=70"));
        assert!(!event.contains("private"));
        assert_eq!(b.snapshot().reserved_bytes, 0);
        assert!(b.try_reserve_retained(MemoryClass::Native, 70).is_ok());
    }

    #[test]
    fn live_headroom_counts_only_pending_promises_and_materialization_makes_progress() {
        let live = Arc::new(AtomicU64::new(100));
        let b = MemoryBudget::new(1000, [1000; 4]);
        let probe = live.clone();
        b.set_headroom_probe(Box::new(move || Some(probe.load(Ordering::SeqCst)))).unwrap();
        let first = b.try_reserve(MemoryClass::Native, 80).unwrap();
        assert!(b.try_reserve(MemoryClass::Snapshot, 30).is_err(), "same free bytes cannot be promised twice");
        live.store(20, Ordering::SeqCst); // the first allocation now appears in actual usage
        first.materialized();
        first.materialized();
        assert_eq!(b.snapshot().pending_bytes, 0);
        let small = b.try_reserve(MemoryClass::Transport, 10).unwrap();
        assert_eq!(b.snapshot().reserved_bytes, 90);
        assert_eq!(b.snapshot().pending_bytes, 10);
        drop(small);
        drop(first);
        assert_eq!(b.snapshot().pending_bytes, 0);
        assert!(b.try_reserve(MemoryClass::Transport, 20).is_ok());
    }
    #[test]
    fn host_hook_is_atomic_and_transfer_does_not_duplicate_bytes() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        let host = Arc::new(AtomicU64::new(0));
        let failure = Arc::new(AtomicBool::new(false));
        let b = MemoryBudget::new(100, [100; 4]);
        let h = host.clone();
        let fail = failure.clone();
        b.set_external_accounting(Box::new(move |classes, _pending| {
            if fail.load(Ordering::SeqCst) {
                return Err("simulated host I/O failure".into());
            }
            h.store(classes.iter().sum(), Ordering::SeqCst);
            Ok(())
        }))
        .unwrap();
        let mut owner = b.try_reserve(MemoryClass::Native, 80).unwrap();
        let part = owner.split(30).unwrap();
        assert_eq!(host.load(Ordering::SeqCst), 80);
        owner.merge(part).unwrap();
        failure.store(true, Ordering::SeqCst);
        assert!(owner.grow(1).is_err());
        assert_eq!(owner.bytes(), 80);
        assert_eq!(b.snapshot().reserved_bytes, 80);
        drop(owner); // failed release leaves a stale external row
        assert_eq!(b.snapshot().reserved_bytes, 0);
        failure.store(false, Ordering::SeqCst);
        b.refresh_external_accounting().unwrap();
        assert_eq!(host.load(Ordering::SeqCst), 0, "a failed release is repairable without a new allocation");
        let next = b.try_reserve(MemoryClass::Transport, 10).unwrap();
        assert_eq!(host.load(Ordering::SeqCst), 10, "replaces stale row rather than appending");
        drop(next);
        assert_eq!(host.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn root_and_ancestor_limits_are_effective() {
        let cap = capacity_from("MemTotal: 16000 kB", "0::/a/b", |p| match p.to_str().unwrap() {
            "/sys/fs/cgroup/a/b/memory.max" => Some("max".into()),
            "/sys/fs/cgroup/a/memory.max" => Some("6000000".into()),
            "/sys/fs/cgroup/memory.max" => Some("4000000".into()),
            _ => None,
        });
        assert_eq!(cap, Some(4000000));
    }
    #[test]
    fn concurrent_admission_is_atomic_and_returns_capacity() {
        let b = MemoryBudget::new(100, [100; 4]);
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let b = b.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    b.try_reserve(MemoryClass::Native, 80)
                })
            })
            .collect();
        let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        drop(results);
        assert_eq!(b.snapshot().reserved_bytes, 0);
        assert!(b.try_reserve(MemoryClass::Transport, 100).is_ok());
    }
}
