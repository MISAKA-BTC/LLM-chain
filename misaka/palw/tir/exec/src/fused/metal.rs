//! **The Metal backend of the fused unit-row kernels (RFC-0002 §7 F-6)** — `l2_unit_q15` and `rms_unit_q24` on the GPU, behind a
//! node flag (`--palw-tir-metal`), bit-identical to the CPU kernels and so to the reference.
//!
//! Every primitive of these templates is integer and every sum order-free, so a GPU computes exactly the integers the reference
//! does (F-6); this module is one more [`super::FusedKernelV1::run`] body, held by the same gate (`tests/metal_gate.rs`, and the
//! gate of `tir-lower`'s `fused_gate` with the backend on). Like every fused kernel it is outside the identity (F-3): no object,
//! class id or fingerprint reads it, and a node without it, or with the flag off, computes the same bytes on the CPU.
//!
//! The kernel (`metal/unit_rows.metal`) computes one row per threadgroup: the exact sum of squares by a tree reduction, the scalar
//! chain once, and the outputs strided. It computes in 64-bit words; the one place the template needs more (`Σx² · 2^24 / n` in
//! `i128`) is split into a quotient and a remainder, and a row whose result leaves the machine word makes the kernel raise a flag,
//! on which this module returns `None` and the CPU kernel computes the call — so the GPU never answers a value it did not compute
//! exactly. Compiled only with the `metal` feature on macOS; otherwise every function answers "not available".

use misaka_palw_tir::TirResult;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// Host thermal observation when the Darwin framework bridge is built.
pub fn host_thermal_state() -> Option<&'static str> {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    // SAFETY: the bridge returns a scalar and takes no pointers.
    match unsafe { ffi::tir_host_thermal_state() } {
        0 => Some("nominal"),
        1 => Some("fair"),
        2 => Some("serious"),
        3 => Some("critical"),
        _ => None,
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    None
}

mod self_test;
pub use self_test::{MetalEnvironment, metal_environment, qf1_kernel_checks};

static ON: AtomicBool = AtomicBool::new(false);
/// Calls the GPU answered, and calls it handed back (a row beyond its word): for the gate and the operator's log.
static ANSWERED: AtomicUsize = AtomicUsize::new(0);
static SHARED_WEIGHT_STAGING: AtomicBool = AtomicBool::new(false);

/// Use dedicated VM pages for streamed weight stores opened after this call.
pub fn set_metal_shared_weight_staging(enabled: bool) {
    SHARED_WEIGHT_STAGING.store(enabled, Ordering::Relaxed);
}

#[cfg(all(feature = "node", feature = "metal", target_os = "macos"))]
pub(crate) fn metal_shared_weight_staging() -> bool {
    metal_enabled() && SHARED_WEIGHT_STAGING.load(Ordering::Relaxed)
}

static SCORES_ON: AtomicBool = AtomicBool::new(false);
static EXP_COMMANDS: AtomicUsize = AtomicUsize::new(0);
static VALUE_COMMANDS: AtomicUsize = AtomicUsize::new(0);
static SCORE_COMMANDS: AtomicUsize = AtomicUsize::new(0);
static HANDED_BACK: AtomicUsize = AtomicUsize::new(0);
static HANDED_BACK_INPUT_BYTES: AtomicU64 = AtomicU64::new(0);
static MIN_ELEMS: AtomicUsize = AtomicUsize::new(DEFAULT_MIN_ELEMS);

/// A call smaller than this runs on the CPU: a GPU dispatch costs more than the whole row work below it (measured, the doc of
/// `tir-exec-bench --metal`). Tests set it to 0.
pub const DEFAULT_MIN_ELEMS: usize = 1 << 15;

#[cfg(all(feature = "metal", target_os = "macos"))]
mod ffi {
    unsafe extern "C" {
        pub fn tir_metal_int_exp(input: *const i32, out: *mut i32, count: u32) -> i32;
        pub fn tir_metal_values(
            p: *const i32,
            v: *const i16,
            out: *mut i64,
            width: u32,
            kv: u32,
            group: u32,
            positions: u32,
            stride: usize,
            accumulate: i32,
            job: usize,
            key: u64,
        ) -> i32;
        pub fn tir_metal_scores(
            q: *const i16,
            keys: *const i16,
            scores: *mut i64,
            width: u32,
            kv: u32,
            group: u32,
            positions: u32,
            stride: usize,
            job: usize,
            key: u64,
        ) -> i32;
        pub fn tir_metal_gemv(
            weights: *const i8,
            x: *const i16,
            out: *mut i64,
            rows: u32,
            k: u32,
            owner: usize,
            mapped_bytes: usize,
            job: usize,
            base: *const u8,
            extent: usize,
        ) -> i32;
        pub fn tir_metal_finish_registration(job: usize, mapping: *const u8);
        pub fn tir_metal_finish_gemv(owner: usize);
        pub fn tir_metal_set_budget(bytes: u64) -> i32;
        pub fn tir_metal_memory_stats(out: *mut u64);
        pub fn tir_metal_device_memory(out: *mut u64) -> i32;
        pub fn tir_metal_fit_rows(max_rows: u32, row_bytes: usize, common_bytes: usize, result_bytes: usize) -> u32;
        pub fn tir_host_thermal_state() -> i32;
        pub fn tir_metal_available() -> i32;
        pub fn tir_metal_environment(
            name: *mut u8,
            os_build: *mut u8,
            registry_id: *mut u64,
            flags: *mut u8,
            source_sha256: *mut u8,
        ) -> i32;
        pub fn tir_metal_gdn(
            s_now: *const i32,
            k: *const i32,
            v: *const i32,
            q: *const i32,
            p: *const i64,
            h: u32,
            dv: u32,
            dk: u32,
            s_next: *mut i32,
            out: *mut i32,
        ) -> i32;
        pub fn tir_metal_unit_rows(kind: i32, x: *const i32, rows: u32, n: u32, eps: i64, out: *mut i32) -> i32;
    }
}

/// Process-local cap on explicit shared Metal buffer heaps. The physical memory is unified.
pub fn set_metal_buffer_budget(bytes: u64) -> Result<(), String> {
    if bytes == 0 {
        return Err("Metal buffer budget must be positive".into());
    }
    #[cfg(all(feature = "metal", target_os = "macos"))]
    // SAFETY: no pointers; the bridge serializes updates with dispatches.
    match unsafe { ffi::tir_metal_set_budget(bytes) } {
        0 => return Ok(()),
        -2 => return Err("an active Metal buffer budget can only be tightened".into()),
        _ => (),
    }
    Err("Metal shared buffer budgets require a unified-memory Metal device".into())
}

#[derive(Default, Debug)]
pub struct MetalBufferStats {
    pub budget_bytes: u64,
    pub peak_reserved_bytes: u64,
    pub peak_allocated_bytes: u64,
    pub refused: u64,
    pub host_to_shared_copy_bytes: u64,
    pub shared_to_host_copy_bytes: u64,
    pub timed_commands: u64,
    pub gpu_time_ns: u64,
    pub p95_gpu_time_upper_ns: u64,
    pub max_gpu_command_ns: u64,
    pub heap_allocations: u64,
    pub gemv_buffer_reuses: u64,
    pub gemv_weight_copy_bytes: u64,
    pub gemv_activation_copy_bytes: u64,
    pub gemv_aliased_weight_bytes: u64,
    pub retained_gemv_heap_bytes: u64,
    pub history_copy_bytes: u64,
    pub history_reused_bytes: u64,
    pub retained_history_bytes: u64,
    pub max_command_readback_bytes: u64,
    pub weight_registration_hits: u64,
    pub retained_weight_registration_bytes: u64,
}

#[derive(Debug)]
pub struct MetalDeviceMemory {
    pub allocated_bytes: u64,
    pub sampled_peak_bytes: u64,
    pub recommended_working_set_bytes: u64,
    pub samples: u64,
}

/// Observe Metal's process-wide allocation counter on the already opened device.
pub fn metal_device_memory() -> Option<MetalDeviceMemory> {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        let mut out = [0; 4];
        // SAFETY: the shim writes four u64 fields under its device lock.
        if unsafe { ffi::tir_metal_device_memory(out.as_mut_ptr()) } == 0 {
            let [allocated_bytes, sampled_peak_bytes, recommended_working_set_bytes, samples] = out;
            return Some(MetalDeviceMemory { allocated_bytes, sampled_peak_bytes, recommended_working_set_bytes, samples });
        }
    }
    None
}

/// Cumulative high-water marks for the configured heap path.
pub fn metal_buffer_stats() -> MetalBufferStats {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        let mut words = [0; 22];
        // SAFETY: the bridge writes twenty-two counters while holding the dispatch lock.
        unsafe { ffi::tir_metal_memory_stats(words.as_mut_ptr()) };
        let [
            budget_bytes,
            peak_reserved_bytes,
            peak_allocated_bytes,
            refused,
            host_to_shared_copy_bytes,
            shared_to_host_copy_bytes,
            timed_commands,
            gpu_time_ns,
            p95_gpu_time_upper_ns,
            heap_allocations,
            gemv_buffer_reuses,
            retained_gemv_heap_bytes,
            max_gpu_command_ns,
            gemv_weight_copy_bytes,
            gemv_activation_copy_bytes,
            gemv_aliased_weight_bytes,
            weight_registration_hits,
            retained_weight_registration_bytes,
            history_copy_bytes,
            history_reused_bytes,
            retained_history_bytes,
            max_command_readback_bytes,
        ] = words;
        MetalBufferStats {
            budget_bytes,
            peak_reserved_bytes,
            peak_allocated_bytes,
            refused,
            host_to_shared_copy_bytes,
            shared_to_host_copy_bytes,
            timed_commands,
            gpu_time_ns,
            p95_gpu_time_upper_ns,
            heap_allocations,
            gemv_buffer_reuses,
            retained_gemv_heap_bytes,
            max_gpu_command_ns,
            gemv_weight_copy_bytes,
            gemv_activation_copy_bytes,
            gemv_aliased_weight_bytes,
            weight_registration_hits,
            retained_weight_registration_bytes,
            history_copy_bytes,
            history_reused_bytes,
            retained_history_bytes,
            max_command_readback_bytes,
        }
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    MetalBufferStats::default()
}

/// Whether this build carries the backend and the machine has a Metal device.
pub fn metal_available() -> bool {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        // SAFETY: no arguments; the bridge serialises its own state.
        unsafe { ffi::tir_metal_available() == 1 }
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    {
        false
    }
}

/// **Turn the backend on or off** (the node's `--palw-tir-metal`). `Err` names why it cannot be on: this build has none, or no device.
pub fn set_metal_backend(on: bool) -> Result<(), String> {
    if on && !metal_available() {
        return Err(if cfg!(all(feature = "metal", target_os = "macos")) {
            "no Metal device on this machine".into()
        } else {
            "this build carries no Metal backend (build with the `metal` feature on macOS)".into()
        });
    }
    ON.store(on, Ordering::SeqCst);
    Ok(())
}

/// `(answered by the GPU, handed back to the CPU)` since the process started.
pub fn metal_counts() -> (usize, usize) {
    (ANSWERED.load(Ordering::Relaxed), HANDED_BACK.load(Ordering::Relaxed))
}

static BATCHED_PROJECTIONS: AtomicUsize = AtomicUsize::new(0);

#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) fn record_batched_projection() {
    BATCHED_PROJECTIONS.fetch_add(1, Ordering::Relaxed);
}

/// Completed contiguous matrix-vector products belonging to multi-matrix calls.
pub fn metal_batched_projections() -> usize {
    BATCHED_PROJECTIONS.load(Ordering::Relaxed)
}

/// Host tensor input bytes of complete calls explicitly handed back to the CPU.
pub fn metal_fallback_input_bytes() -> u64 {
    HANDED_BACK_INPUT_BYTES.load(Ordering::Relaxed)
}

#[cfg(all(feature = "metal", target_os = "macos"))]
fn record_handoff(input_bytes: usize) {
    HANDED_BACK.fetch_add(1, Ordering::Relaxed);
    HANDED_BACK_INPUT_BYTES.fetch_add(input_bytes as u64, Ordering::Relaxed);
}

/// Opt into grouped attention score, value, and integer exponential kernels.
pub fn set_metal_scores_enabled(enabled: bool) {
    SCORES_ON.store(enabled, Ordering::Relaxed);
}

pub fn metal_scores_enabled() -> bool {
    SCORES_ON.load(Ordering::Relaxed)
}

/// Completed integer exponential commands, excluding the device self-test.
pub fn metal_exp_dispatches() -> usize {
    EXP_COMMANDS.load(Ordering::Relaxed)
}

/// Completed grouped P·V tile commands, excluding the device self-test.
pub fn metal_value_dispatches() -> usize {
    VALUE_COMMANDS.load(Ordering::Relaxed)
}

/// Completed grouped Q·Kᵀ commands, excluding the device self-test.
pub fn metal_score_dispatches() -> usize {
    SCORE_COMMANDS.load(Ordering::Relaxed)
}

pub fn metal_enabled() -> bool {
    ON.load(Ordering::Relaxed) && matches!(ATTEMPT.get(), AttemptMode::Outside | AttemptMode::Armed)
}

/// Local operational failure reported by the Metal bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetalFailure {
    Unavailable,
    Allocation,
    Command,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttemptMode {
    Outside,
    Armed,
    Projection,
    Interrupted(MetalFailure),
    Cpu,
}

thread_local! {
    static KERNELS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static ATTEMPT: std::cell::Cell<AttemptMode> = const { std::cell::Cell::new(AttemptMode::Outside) };
}

/// A synchronous QF1 attempt can replay an interrupted position on this thread.
pub(crate) struct AttemptDevice {
    previous: AttemptMode,
    completed: std::cell::Cell<u64>,
    thread_bound: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl AttemptDevice {
    pub(crate) fn enter(projection: bool) -> Self {
        let mode = if projection {
            AttemptMode::Projection
        } else if metal_enabled() {
            AttemptMode::Armed
        } else {
            AttemptMode::Cpu
        };
        Self { previous: ATTEMPT.replace(mode), completed: std::cell::Cell::new(0), thread_bound: std::marker::PhantomData }
    }
    /// Only successful numerical steps and batches contribute. Probes, work on
    /// other threads, and discarded GPU work before a CPU retry are excluded.
    pub(crate) fn measure<T>(&self, run: impl FnOnce() -> TirResult<T>) -> TirResult<T> {
        if !self.can_retry() {
            return run();
        }
        let before = KERNELS.get();
        let result = run()?;
        self.completed.set(self.completed.get().saturating_add(KERNELS.get().saturating_sub(before)));
        Ok(result)
    }
    pub(crate) fn completed_kernels(&self) -> u64 {
        self.completed.get()
    }
    pub(crate) fn can_retry(&self) -> bool {
        matches!(ATTEMPT.get(), AttemptMode::Armed | AttemptMode::Projection)
    }
    pub(crate) fn resume_cpu(&self) -> Option<MetalFailure> {
        let AttemptMode::Interrupted(reason) = ATTEMPT.get() else {
            return None;
        };
        #[cfg(all(feature = "metal", target_os = "macos"))]
        // SAFETY: the bridge releases only this thread's active job registration.
        unsafe {
            ffi::tir_metal_finish_registration(activation::registration_job(), std::ptr::null())
        };
        ATTEMPT.set(AttemptMode::Cpu);
        Some(reason)
    }
}
/// Only this thread's selected provider contributes to the current QF1 attempt.
pub(crate) fn projection_active() -> bool {
    ATTEMPT.get() == AttemptMode::Projection
}

pub(crate) fn projection_completed(count: u64) {
    KERNELS.set(KERNELS.get().saturating_add(count));
}

pub(crate) fn projection_failed(reason: MetalFailure) {
    ATTEMPT.set(AttemptMode::Interrupted(reason));
}
impl Drop for AttemptDevice {
    fn drop(&mut self) {
        ATTEMPT.set(self.previous);
    }
}

/// The smallest call (in elements) the GPU takes; the rest run on the CPU.
pub fn set_metal_min_elems(n: usize) {
    MIN_ELEMS.store(n, Ordering::SeqCst);
}

#[cfg(all(feature = "metal", target_os = "macos"))]
fn device_error(status: i32) -> misaka_palw_tir::TirError {
    let reason = match status {
        -2 => MetalFailure::Allocation,
        -3 => MetalFailure::Command,
        _ => MetalFailure::Unavailable,
    };
    if ATTEMPT.get() == AttemptMode::Armed {
        ATTEMPT.set(AttemptMode::Interrupted(reason));
    }
    misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Missing, format!("Metal backend failure: {reason:?}"))
}

/// `kind` 0 = `l2_unit_q15`, 1 = `rms_unit_q24`. `x` is `rows * n` elements (each an `i16`/`i32` code). `None`: not taken (flag off,
/// too small, no backend, or a row beyond the kernel's word) — the caller computes it on the CPU.
pub(crate) fn unit_rows(kind: i32, x: &[i128], n: usize, eps: i128) -> Option<TirResult<Vec<i128>>> {
    if !metal_enabled() || n == 0 || x.len() < MIN_ELEMS.load(Ordering::Relaxed) {
        return None;
    }
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        if x.len() % n != 0 {
            return None;
        }
        match self_test::unit_available(kind) {
            Ok(true) => (),
            Ok(false) => {
                record_handoff(size_of_val(x));
                return None;
            }
            Err(e) => return Some(Err(e)),
        }
        let rows = x.len() / n;
        let (rows32, n32) = (u32::try_from(rows).ok()?, u32::try_from(n).ok()?);
        let lanes: Vec<i32> = x.iter().map(|v| i32::try_from(*v).ok()).collect::<Option<_>>()?;
        let mut out = vec![0i32; lanes.len()];
        let eps = i64::try_from(eps).ok()?;
        // SAFETY: `lanes` and `out` hold `rows * n` elements, which the bridge reads and writes and no more.
        let rc = unsafe { ffi::tir_metal_unit_rows(kind, lanes.as_ptr(), rows32, n32, eps, out.as_mut_ptr()) };
        match rc {
            0 => {
                ANSWERED.fetch_add(1, Ordering::Relaxed);
                KERNELS.set(KERNELS.get().saturating_add(1));
                Some(Ok(out.into_iter().map(i128::from).collect()))
            }
            1 | 2 => {
                record_handoff(size_of_val(x));
                None
            }
            _ => Some(Err(device_error(rc))),
        }
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    {
        let _ = (kind, eps);
        None
    }
}

/// **The gated delta rule's position on the GPU** (`gdn_step_q36`): `None` unless the backend is on, the call is large enough, and every
/// operand is in the range the kernel computes in (the state `i32`; every per-head scalar a 64-bit word; every divisor a power of two
/// up to `2^62`) — then the integers are the CPU kernel's. `heads[i]` is `(decay, beta, rm, rd, rz, dm, dd, dz, write_shift, om, od, oz)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn gdn_step(
    s_now: &[i32],
    k: &[i64],
    v: &[i64],
    q: &[i64],
    dims: (usize, usize, usize),
    state_range: (i64, i64),
    heads: &[[i128; 12]],
) -> Option<TirResult<(Vec<i32>, Vec<i128>)>> {
    if !metal_enabled() || s_now.len() < MIN_ELEMS.load(Ordering::Relaxed) {
        return None;
    }
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        let (h, dv, dk) = dims;
        let hv = h.checked_mul(dv)?;
        let hk = h.checked_mul(dk)?;
        // The shader receives the flattened head/value row as a uint grid index.
        u32::try_from(hv).ok()?;
        if heads.len() != h || s_now.len() != hv.checked_mul(dk)? || k.len() != hk || q.len() != hk || v.len() != hv {
            return None;
        }
        let word = |x: i128| i64::try_from(x).ok();
        let pow2_exp = |d: i128| (d > 0 && (d & (d - 1)) == 0 && d.trailing_zeros() <= 62).then(|| d.trailing_zeros() as i64);
        let i32s = |a: &[i64]| a.iter().map(|x| i32::try_from(*x).ok()).collect::<Option<Vec<i32>>>();
        let (k32, v32, q32) = (i32s(k)?, i32s(v)?, i32s(q)?);
        let mut p: Vec<i64> = vec![h as i64, dv as i64, dk as i64, state_range.0, state_range.1];
        for field in 0..12 {
            for hd in heads {
                p.push(match field {
                    3 | 6 | 10 => pow2_exp(hd[field])?,
                    _ => word(hd[field])?,
                });
            }
        }
        let mut s_next = vec![0i32; s_now.len()];
        let mut out = vec![0i32; h * dv];
        // SAFETY: every buffer holds the element count the bridge reads and writes (`h·dv·dk`, `h·dk`, `h·dv`, `5 + 12·h`).
        let rc = unsafe {
            ffi::tir_metal_gdn(
                s_now.as_ptr(),
                k32.as_ptr(),
                v32.as_ptr(),
                q32.as_ptr(),
                p.as_ptr(),
                u32::try_from(h).ok()?,
                u32::try_from(dv).ok()?,
                u32::try_from(dk).ok()?,
                s_next.as_mut_ptr(),
                out.as_mut_ptr(),
            )
        };
        if rc == 2 {
            record_handoff(size_of_val(s_now) + size_of_val(k) + size_of_val(v) + size_of_val(q) + size_of_val(heads));
            return None;
        }
        if rc != 0 {
            return Some(Err(device_error(rc)));
        }
        ANSWERED.fetch_add(1, Ordering::Relaxed);
        KERNELS.set(KERNELS.get().saturating_add(1));
        Some(Ok((s_next, out.into_iter().map(i128::from).collect())))
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    {
        let _ = (s_now, k, v, q, dims, state_range, heads);
        None
    }
}

/// `rms_norm_wide_q36`'s call: `ε` arrives as `eps_zero · 2^eps_shift` already (`None` past 63 bits, which the CPU answers).
pub(crate) fn rms_wide_rows(x: &[i128], n: usize, eps: i128) -> Option<TirResult<Vec<i128>>> {
    if eps >= 1 << 62 {
        return None;
    }
    unit_rows(2, x, n, eps)
}

/// Exercise native wide arithmetic and a short final lane group once for this device.
#[cfg(all(feature = "metal", target_os = "macos"))]
fn projection_available() -> TirResult<bool> {
    static PASSED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&passed) = PASSED.get() {
        return Ok(passed);
    }
    let passed = {
        const K: usize = 1025;
        let mut x = [i16::MIN; K];
        x[..K / 7].fill(i16::MAX);
        x[K - 1] = -17;
        let mut w = [i8::MIN; 2 * K];
        w[K..].fill(i8::MAX);
        w[K - 1] = 1;
        let mut sums = [0i64; 2];
        // SAFETY: two complete rows, K activation values and two output lanes.
        let rc = unsafe { ffi::tir_metal_gemv(w.as_ptr(), x.as_ptr(), sums.as_mut_ptr(), 2, K as u32, 0, 0, 0, std::ptr::null(), 0) };
        match rc {
            0 => (),
            1 => return Ok(*PASSED.get_or_init(|| false)),
            2 => return Ok(false),
            _ => return Err(device_error(rc)),
        }
        w.chunks_exact(K)
            .zip(sums)
            .all(|(row, gpu)| row.iter().zip(&x).map(|(&weight, &value)| i64::from(weight) * i64::from(value)).sum::<i64>() == gpu)
    };
    Ok(*PASSED.get_or_init(|| passed))
}

/// Payload quota for the three shared buffers of one Metal MatMul dispatch.
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) const MATMUL_TILE_BYTES: usize = 4 << 20;

// Fail one submitted command in this test thread after the configured number of
// successful projection tiles. Production builds have no fault injection path.
#[cfg(all(test, feature = "metal", target_os = "macos"))]
pub(crate) mod command_fault {
    use std::cell::Cell;
    thread_local! {
        pub(crate) static AFTER: Cell<Option<usize>> = const {Cell::new(None)};
        pub(crate) static FAIL_STARTUP: Cell<bool> = const {Cell::new(false)};
    }
    pub(super) fn fired() -> bool {
        match AFTER.get() {
            Some(0) => {
                AFTER.set(None);
                true
            }
            Some(n) => {
                AFTER.set(Some(n - 1));
                false
            }
            None => false,
        }
    }
}

#[cfg(all(feature = "metal", target_os = "macos"))]
mod activation;
#[cfg(all(feature = "node", feature = "metal", target_os = "macos"))]
pub use activation::RegistrationJob;
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) use activation::{HistoryScope, with_streamed_activation};
#[cfg(all(feature = "node", feature = "metal", target_os = "macos"))]
pub(crate) use activation::{forget_mapping, with_mapped_weights};

/// Dispatch only contiguous weight rows. The caller owns the Fast64 range
/// facts and performs the normal narrowing and observation after this returns.
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) fn gemv(weights: &[i8], x: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> misaka_palw_tir::TirResult<bool> {
    let k = x.len();
    if !metal_enabled()
        || k == 0
        || k > MATMUL_TILE_BYTES / 3
        || weights.len() < MIN_ELEMS.load(Ordering::Relaxed)
        || out.len().checked_mul(k) != Some(weights.len())
        || out.is_empty()
    {
        return Ok(false);
    }
    if !projection_available()? {
        record_handoff(size_of_val(weights) + size_of_val(x));
        return Ok(false);
    }
    // Size the initial tile including x; each row adds k weight bytes and one i64 result.
    let rows = (MATMUL_TILE_BYTES - k * size_of::<i16>()) / (k + size_of::<i64>());
    // SAFETY: both dimensions are bounded by MATMUL_TILE_BYTES above.
    let rows = unsafe { ffi::tir_metal_fit_rows(rows.min(out.len()) as u32, k, k * size_of::<i16>(), size_of::<i64>()) } as usize;
    if rows == 0 {
        record_handoff(size_of_val(weights) + size_of_val(x));
        return Ok(false);
    }
    let mapped = activation::mapped_pages(weights);
    let mut rows = rows;
    if let Some((page, _, _)) = mapped
        && rows < out.len()
        && page.is_power_of_two()
        && (weights.as_ptr() as usize).is_multiple_of(page)
    {
        // Align successive slices at both row and page boundaries. For a
        // power-of-two page, gcd(page, k) is their shared power-of-two factor.
        let quantum = page >> page.trailing_zeros().min(k.trailing_zeros());
        if rows >= quantum {
            rows -= rows % quantum;
        }
    }
    let shared = activation::owner(x);
    let mut marker = 0;
    let slot = (shared.is_none() && rows < out.len()).then(|| activation::Slot::new(&mut marker));
    let owner = shared.or_else(|| slot.as_ref().map(activation::Slot::owner)).unwrap_or(0);
    for (w, result) in weights.chunks(rows * k).zip(out.chunks_mut(rows)) {
        check()?;
        // A short final tile can share its last page if the exclusive mapping covers it.
        let mapped_bytes = mapped
            .and_then(|(page, _, end)| {
                let start = w.as_ptr() as usize;
                let span = w.len().checked_next_multiple_of(page)?;
                (start.is_multiple_of(page) && span <= end - start).then_some(span)
            })
            .unwrap_or(0);
        // SAFETY: the synchronous kernel reads exactly k weights per output row.
        // Any additional bytes registered with the device belong to the same borrowed mapping.
        let (base, extent) = mapped.map_or((std::ptr::null(), 0), |(_, start, end)| (start as *const u8, end - start));
        let status = unsafe {
            ffi::tir_metal_gemv(
                w.as_ptr(),
                x.as_ptr(),
                result.as_mut_ptr(),
                result.len() as u32,
                k as u32,
                owner,
                mapped_bytes,
                activation::registration_job(),
                base,
                extent,
            )
        };
        #[cfg(test)]
        if status == 0 && command_fault::fired() {
            return Err(device_error(-3));
        }
        match status {
            0 => {
                ANSWERED.fetch_add(1, Ordering::Relaxed);
            }
            1 | 2 => {
                record_handoff(size_of_val(weights) + size_of_val(x));
                return Ok(false);
            }
            _ => return Err(device_error(status)),
        }
    }
    KERNELS.set(KERNELS.get().saturating_add(1));
    Ok(true)
}

#[cfg(all(feature = "metal", target_os = "macos"))]
fn scores_available() -> TirResult<bool> {
    static PASSED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&passed) = PASSED.get() {
        return Ok(passed);
    }
    // Non-multiple width, signed wide results, distinct key heads and a host stride gap.
    let q: [i16; 4 * 7] = std::array::from_fn(|i| if i / 7 == 1 { i16::MAX } else { i16::MIN + i as i16 });
    let keys: [i16; 3 * 2 * 7] = std::array::from_fn(|i| if i / 7 % 2 == 0 { i16::MAX } else { i16::MIN + i as i16 });
    let mut out = [77i64; 4 * 5];
    // SAFETY: four queries, two keys per position, three positions and five slots per output row.
    let rc = unsafe { ffi::tir_metal_scores(q.as_ptr(), keys.as_ptr(), out.as_mut_ptr(), 7, 2, 2, 3, 5, 0, 0) };
    let passed = match rc {
        0 => out.chunks_exact(5).enumerate().all(|(head, row)| {
            row[3..] == [77, 77]
                && (0..3).all(|pos| {
                    row[pos] == (0..7).map(|d| i64::from(q[head * 7 + d]) * i64::from(keys[(pos * 2 + head / 2) * 7 + d])).sum::<i64>()
                })
        }),
        1 => false,
        2 => return Ok(false),
        _ => return Err(device_error(rc)),
    };
    Ok(*PASSED.get_or_init(|| passed))
}

/// Fast64 Q·Kᵀ for the packed time-major grouped-key layout, including offset views.
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) fn gqa_scores(
    q: &[i16],
    keys: &[i16],
    g: &crate::kernels::matmul::Geo,
    out: &mut [i64],
    check: &dyn Fn() -> TirResult<()>,
) -> TirResult<bool> {
    let kv = g.batch.len();
    let Some(&(q0, k0)) = g.batch.first() else { return Ok(false) };
    let Some(heads) = kv.checked_mul(g.m) else { return Ok(false) };
    let Some(q_len) = heads.checked_mul(g.k) else { return Ok(false) };
    if q_len == 0
        || q_len >= MATMUL_TILE_BYTES / 2
        || g.n == 0
        || g.n > u32::MAX as usize
        || g.a_k != 1
        || g.b_k != 1
        || g.a_m != g.k
        || g.b_n != kv * g.k
        || heads.checked_mul(g.n) != Some(out.len())
        || out.len().saturating_mul(g.k) < MIN_ELEMS.load(Ordering::Relaxed)
        || !g
            .batch
            .iter()
            .enumerate()
            .all(|(h, &(a, b))| a.checked_sub(q0) == Some(h * g.m * g.k) && b.checked_sub(k0) == Some(h * g.k))
    {
        return Ok(false);
    }
    let Some(q) = q.get(q0..).and_then(|tail| tail.get(..q_len)) else { return Ok(false) };
    let Some(keys) = keys.get(k0..).and_then(|tail| tail.get(..g.b_n.checked_mul(g.n)?)) else { return Ok(false) };
    let input_bytes = size_of_val(q) + size_of_val(keys);
    let max_positions = g.n.min((MATMUL_TILE_BYTES - 2 * q_len) / (2 * g.b_n + 8 * heads));
    // SAFETY: these three buffer sizes sum to at most MATMUL_TILE_BYTES at max_positions.
    let tile = unsafe { ffi::tir_metal_fit_rows(max_positions as u32, 2 * g.b_n, 2 * q_len, 8 * heads) } as usize;
    if tile == 0 || !scores_available()? {
        record_handoff(input_bytes);
        return Ok(false);
    }
    dispatch_gqa_tiles(g.n, tile, input_bytes, &SCORE_COMMANDS, check, |pos, n| {
        let (job, key) = activation::history_key(pos, false);
        // SAFETY: each bounded tile contains n complete key rows. The destination
        // spans heads rows with original stride g.n, starting at column pos.
        unsafe {
            ffi::tir_metal_scores(
                q.as_ptr(),
                keys[pos * g.b_n..].as_ptr(),
                out[pos..].as_mut_ptr(),
                g.k as u32,
                kv as u32,
                g.m as u32,
                n as u32,
                g.n,
                job,
                key,
            )
        }
    })
}

#[cfg(all(feature = "metal", target_os = "macos"))]
fn values_available() -> TirResult<bool> {
    static PASSED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&passed) = PASSED.get() {
        return Ok(passed);
    }
    // Include gaps in each probability row, signed products above i32,
    // adjacent key groups and a short final contraction tile.
    let p: [i32; 4 * 5] = std::array::from_fn(|i| if i % 2 == 0 { i32::MAX - i as i32 } else { i32::MIN + i as i32 });
    let v: [i16; 3 * 2 * 7] = std::array::from_fn(|i| i16::MIN + i as i16);
    let mut out = [11i64; 4 * 7];
    for (first, n) in [(0, 2), (2, 1)] {
        // SAFETY: four probability rows at stride five, three complete V rows,
        // and space for every output head's seven components.
        let rc = unsafe {
            ffi::tir_metal_values(
                p[first..].as_ptr(),
                v[first * 14..].as_ptr(),
                out.as_mut_ptr(),
                7,
                2,
                2,
                n,
                5,
                i32::from(first != 0),
                0,
                0,
            )
        };
        match rc {
            0 => (),
            1 => return Ok(*PASSED.get_or_init(|| false)),
            2 => return Ok(false),
            _ => return Err(device_error(rc)),
        }
    }
    let passed = out.iter().enumerate().all(|(i, &sum)| {
        let head = i / 7;
        sum == (0..3).map(|t| i64::from(p[head * 5 + t]) * i64::from(v[(t * 2 + head / 2) * 7 + i % 7])).sum::<i64>()
    });
    Ok(*PASSED.get_or_init(|| passed))
}

#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) fn gqa_values(
    p: &[i32],
    v: &[i16],
    g: &crate::kernels::matmul::Geo,
    out: &mut [i64],
    check: &dyn Fn() -> TirResult<()>,
) -> TirResult<bool> {
    let kv = g.batch.len();
    let Some(&(p0, v0)) = g.batch.first() else { return Ok(false) };
    let Some(heads) = kv.checked_mul(g.m) else { return Ok(false) };
    if out.is_empty()
        || out.len() >= MATMUL_TILE_BYTES / 8
        || g.k == 0
        || g.k > u32::MAX as usize
        || heads.checked_mul(g.n) != Some(out.len())
        || g.a_k != 1
        || g.a_m != g.k
        || g.b_n != 1
        || g.b_k != kv * g.n
        || out.len().saturating_mul(g.k) < MIN_ELEMS.load(Ordering::Relaxed)
        || !g
            .batch
            .iter()
            .enumerate()
            .all(|(i, &(a, b))| a.checked_sub(p0) == Some(i * g.m * g.k) && b.checked_sub(v0) == Some(i * g.n))
    {
        return Ok(false);
    }
    let Some(p) = p.get(p0..).and_then(|tail| tail.get(..heads.checked_mul(g.k)?)) else { return Ok(false) };
    let Some(v) = v.get(v0..).and_then(|tail| tail.get(..g.b_k.checked_mul(g.k)?)) else { return Ok(false) };
    let output_bytes = 8 * out.len();
    let input_bytes = size_of_val(p) + size_of_val(v);
    let max_positions = g.k.min((MATMUL_TILE_BYTES - output_bytes) / (2 * g.b_k + 4 * heads));
    // SAFETY: all three buffer lengths together fit MATMUL_TILE_BYTES.
    let tile = unsafe { ffi::tir_metal_fit_rows(max_positions as u32, 2 * g.b_k, output_bytes, 4 * heads) } as usize;
    if tile == 0 || !values_available()? {
        record_handoff(input_bytes);
        return Ok(false);
    }
    dispatch_gqa_tiles(g.k, tile, input_bytes, &VALUE_COMMANDS, check, |first, n| {
        let (job, key) = activation::history_key(first, true);
        // SAFETY: p is heads rows at stride g.k; v has n complete KV rows
        // following first; out holds all heads and components for this MatMul.
        unsafe {
            ffi::tir_metal_values(
                p[first..].as_ptr(),
                v[first * g.b_k..].as_ptr(),
                out.as_mut_ptr(),
                g.n as u32,
                kv as u32,
                g.m as u32,
                n as u32,
                g.k,
                i32::from(first != 0),
                job,
                key,
            )
        }
    })
}

/// Complete each synchronous command before advancing its tile. A concurrent
/// heap cap reduction may require a smaller tile at the same position.
#[cfg(all(feature = "metal", target_os = "macos"))]
fn dispatch_gqa_tiles(
    positions: usize,
    mut tile: usize,
    input_bytes: usize,
    counter: &AtomicUsize,
    check: &dyn Fn() -> TirResult<()>,
    mut dispatch: impl FnMut(usize, usize) -> i32,
) -> TirResult<bool> {
    let mut first = 0;
    while first < positions {
        check()?;
        let n = tile.min(positions - first);
        match dispatch(first, n) {
            0 => {
                ANSWERED.fetch_add(1, Ordering::Relaxed);
                counter.fetch_add(1, Ordering::Relaxed);
                first += n;
            }
            2 if n > 1 => tile = n / 2,
            1 | 2 => {
                record_handoff(input_bytes);
                return Ok(false);
            }
            status => return Err(device_error(status)),
        }
    }
    KERNELS.set(KERNELS.get().saturating_add(1));
    Ok(true)
}

#[cfg(all(feature = "metal", target_os = "macos"))]
fn exp_available() -> TirResult<bool> {
    static PASSED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&passed) = PASSED.get() {
        return Ok(passed);
    }
    let inputs = [i32::MIN, -360501480, -360501479, -23258160, -11629081, -11629080, -11629079, -1, 0, i32::MAX];
    let mut result = [0; 10];
    // SAFETY: both buffers hold the advertised number of i32 lanes.
    let rc = unsafe { ffi::tir_metal_int_exp(inputs.as_ptr(), result.as_mut_ptr(), inputs.len() as u32) };
    let passed = match rc {
        0 => inputs.iter().zip(result).all(|(&x, y)| crate::scalar::int_exp_i64(i64::from(x)) == i64::from(y)),
        1 => false,
        2 => return Ok(false),
        _ => return Err(device_error(rc)),
    };
    Ok(*PASSED.get_or_init(|| passed))
}

#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) fn int_exp(x: &[i32], out: &mut crate::Buf, check: &dyn Fn() -> TirResult<()>) -> TirResult<bool> {
    if x.is_empty() || x.len() < MIN_ELEMS.load(Ordering::Relaxed) {
        return Ok(false);
    }
    if !exp_available()? {
        record_handoff(size_of_val(x));
        return Ok(false);
    }
    let lane = size_of::<i32>();
    let max_tile = x.len().min(MATMUL_TILE_BYTES / (2 * lane));
    // SAFETY: this queries device alignment for the two equally sized buffers.
    let tile = unsafe { ffi::tir_metal_fit_rows(max_tile as u32, lane, 0, lane) } as usize;
    if tile == 0 {
        record_handoff(size_of_val(x));
        return Ok(false);
    }
    let result = crate::kernels::out_vec::<i32>(out);
    result.resize(x.len(), 0);
    dispatch_gqa_tiles(x.len(), tile, size_of_val(x), &EXP_COMMANDS, check, |first, n| {
        // SAFETY: the synchronous command reads and writes n disjoint lanes
        // in the two buffers; tiles are bounded by the shared-buffer quota.
        unsafe { ffi::tir_metal_int_exp(x[first..].as_ptr(), result[first..].as_mut_ptr(), n as u32) }
    })
}
