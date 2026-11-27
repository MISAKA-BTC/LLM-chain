//! Process-local probes for the kernels used by the selected Metal route.
#[cfg(all(feature = "metal", target_os = "macos"))]
use super::*;

#[cfg(all(feature = "metal", target_os = "macos"))]
pub(super) fn unit_available(kind: i32) -> TirResult<bool> {
    use misaka_palw_tir::arith::{ONE, int_rsqrt};
    use std::sync::OnceLock;
    static PASSED: [OnceLock<bool>; 3] = [const { OnceLock::new() }; 3];
    let Some(cache) = PASSED.get(kind as usize) else { return Ok(false) };
    if let Some(&passed) = cache.get() {
        return Ok(passed);
    }
    // One nonzero row spans the 128-thread reduction boundary. The other
    // row is zero. A small mean drives wide RMS through its negative exponent.
    const N: usize = 129;
    let mut input = [0; 2 * N];
    input[0] = -3;
    input[N - 1] = 4;
    let mut out = [i32::MAX; 2 * N];
    // SAFETY: two complete rows in both buffers, synchronous dispatch.
    let status = unsafe { ffi::tir_metal_unit_rows(kind, input.as_ptr(), 2, N as u32, 0, out.as_mut_ptr()) };
    let passed = match status {
        0 => {
            let mean = 25 * ONE / N as i128;
            let scale = match kind {
                0 => int_rsqrt(25),
                1 => int_rsqrt(mean),
                // floor((floor(log2(mean)) - 24) / 2) = -2.
                _ => int_rsqrt(mean << 4) << 2,
            };
            input.iter().zip(out).all(|(&lane, result)| {
                let product = i128::from(lane) * scale;
                let expected = if kind == 0 { (product >> 21).clamp(-32767, 32767) } else { product };
                expected == i128::from(result)
            })
        }
        1 => false,
        2 => return Ok(false), // current heap refused the probe
        _ => return Err(device_error(status)),
    };
    Ok(*cache.get_or_init(|| passed))
}

/// Exercise the selected QF1 kernels under the caller's active Metal heap.
/// A false result means the probe could not pass under this configuration.
pub fn qf1_kernel_checks() -> Result<Vec<(&'static str, bool)>, String> {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    {
        if !metal_enabled() {
            return Err("QF1 kernel checks require the Metal backend".into());
        }
        #[cfg(test)]
        if command_fault::FAIL_STARTUP.replace(false) {
            return Err(device_error(-3).to_string());
        }
        let mut checks = Vec::new();
        for (name, kind) in [("l2_unit_q15", 0), ("rms_unit_q24", 1), ("rms_norm_wide_q36", 2)] {
            checks.push((name, unit_available(kind).map_err(|e| e.to_string())?));
        }
        checks.push(("gemv_i8_i16", projection_available().map_err(|e| e.to_string())?));
        if metal_scores_enabled() {
            checks.push(("gqa_scores", scores_available().map_err(|e| e.to_string())?));
            checks.push(("gqa_values", values_available().map_err(|e| e.to_string())?));
            checks.push(("int_exp_q24", exp_available().map_err(|e| e.to_string())?));
        }
        Ok(checks)
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    Err("QF1 kernel checks require the Metal backend".into())
}
