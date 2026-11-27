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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static ON: AtomicBool = AtomicBool::new(false);
/// Calls the GPU answered, and calls it handed back (a row beyond its word): for the gate and the operator's log.
static ANSWERED: AtomicUsize = AtomicUsize::new(0);
static HANDED_BACK: AtomicUsize = AtomicUsize::new(0);
static MIN_ELEMS: AtomicUsize = AtomicUsize::new(DEFAULT_MIN_ELEMS);

/// A call smaller than this runs on the CPU: a GPU dispatch costs more than the whole row work below it (measured, the doc of
/// `tir-exec-bench --metal`). Tests set it to 0.
pub const DEFAULT_MIN_ELEMS: usize = 1 << 15;

#[cfg(all(feature = "metal", target_os = "macos"))]
mod ffi {
    unsafe extern "C" {
        pub fn tir_metal_gemv(weights: *const i8, x: *const i16, out: *mut i64, rows: u32, k: u32) -> i32;
        pub fn tir_metal_set_budget(bytes: u64) -> i32;
        pub fn tir_metal_memory_stats(out: *mut u64);
        pub fn tir_metal_gemv_rows(max_rows: u32, k: u32) -> u32;
        pub fn tir_metal_available() -> i32;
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
}

/// Cumulative high-water marks for the configured heap path.
pub fn metal_buffer_stats() -> MetalBufferStats {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        let mut words = [0; 9];
        // SAFETY: the bridge writes nine counters while holding the dispatch lock.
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

pub fn metal_enabled() -> bool {
    ON.load(Ordering::Relaxed) && ATTEMPT.get() != AttemptMode::Cpu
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
    Interrupted(MetalFailure),
    Cpu,
}

thread_local! {
    static ATTEMPT: std::cell::Cell<AttemptMode> = const { std::cell::Cell::new(AttemptMode::Outside) };
}

/// A synchronous QF1 attempt can replay an interrupted position on this thread.
pub(crate) struct AttemptDevice {
    previous: AttemptMode,
    thread_bound: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl AttemptDevice {
    pub(crate) fn enter() -> Self {
        let mode = if metal_enabled() { AttemptMode::Armed } else { AttemptMode::Cpu };
        Self { previous: ATTEMPT.replace(mode), thread_bound: std::marker::PhantomData }
    }
    pub(crate) fn can_retry(&self) -> bool {
        ATTEMPT.get() == AttemptMode::Armed
    }
    pub(crate) fn resume_cpu(&self) -> Option<MetalFailure> {
        let AttemptMode::Interrupted(reason) = ATTEMPT.get() else {
            return None;
        };
        ATTEMPT.set(AttemptMode::Cpu);
        Some(reason)
    }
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
                Some(Ok(out.into_iter().map(i128::from).collect()))
            }
            1 | 2 => {
                HANDED_BACK.fetch_add(1, Ordering::Relaxed);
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
            HANDED_BACK.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        if rc != 0 {
            return Some(Err(device_error(rc)));
        }
        ANSWERED.fetch_add(1, Ordering::Relaxed);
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
        let rc = unsafe { ffi::tir_metal_gemv(w.as_ptr(), x.as_ptr(), sums.as_mut_ptr(), 2, K as u32) };
        match rc {
            0 => (),
            1 => return Ok(*PASSED.get_or_init(|| false)),
            2 => return Ok(false),
            _ => return Err(device_error(rc)),
        }
        w.chunks_exact(K).zip(sums).all(|(row, gpu)| {
            row.iter().zip(&x).map(|(&weight, &value)| i64::from(weight) * i64::from(value)).sum::<i64>() == gpu
        })
    };
    Ok(*PASSED.get_or_init(|| passed))
}

/// Payload quota for all three shared buffers of a projection dispatch.
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) const GEMV_TILE_BYTES: usize = 4 << 20;

// Fail one submitted command in this test thread after the configured number of
// successful projection tiles. Production builds have no fault injection path.
#[cfg(all(test, feature = "metal", target_os = "macos"))]
pub(crate) mod command_fault {
    use std::cell::Cell;
    thread_local! {pub(crate) static AFTER: Cell<Option<usize>> = const {Cell::new(None)};}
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

/// Dispatch only contiguous weight rows. The caller owns the Fast64 range
/// facts and performs the normal narrowing and observation after this returns.
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) fn gemv(weights: &[i8], x: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> misaka_palw_tir::TirResult<bool> {
    let k = x.len();
    if !metal_enabled()
        || k == 0
        || k > GEMV_TILE_BYTES / 3
        || weights.len() < MIN_ELEMS.load(Ordering::Relaxed)
        || out.len().checked_mul(k) != Some(weights.len())
        || out.is_empty()
    {
        return Ok(false);
    }
    if !projection_available()? {
        HANDED_BACK.fetch_add(1, Ordering::Relaxed);
        return Ok(false);
    }
    // x is copied once per tile; each row adds k weight bytes and one i64 result.
    let rows = (GEMV_TILE_BYTES - k * size_of::<i16>()) / (k + size_of::<i64>());
    // SAFETY: both dimensions are bounded by GEMV_TILE_BYTES above.
    let rows = unsafe { ffi::tir_metal_gemv_rows(rows.min(out.len()) as u32, k as u32) } as usize;
    if rows == 0 {
        HANDED_BACK.fetch_add(1, Ordering::Relaxed);
        return Ok(false);
    }
    for (w, result) in weights.chunks(rows * k).zip(out.chunks_mut(rows)) {
        check()?;
        // SAFETY: each complete row has exactly k i8 values, x has k i16
        // values, and the synchronous command writes one i64 per row.
        let status = unsafe { ffi::tir_metal_gemv(w.as_ptr(), x.as_ptr(), result.as_mut_ptr(), result.len() as u32, k as u32) };
        #[cfg(test)]
        if status == 0 && command_fault::fired() {
            return Err(device_error(-3));
        }
        match status {
            0 => {
                ANSWERED.fetch_add(1, Ordering::Relaxed);
            }
            1 | 2 => {
                HANDED_BACK.fetch_add(1, Ordering::Relaxed);
                return Ok(false);
            }
            _ => return Err(device_error(status)),
        }
    }
    Ok(true)
}
