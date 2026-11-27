//! OS observations for the standalone process, independent of reservation pools.
use serde_json::Value;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use serde_json::json;

#[cfg(target_os = "macos")]
pub fn sample() -> Option<Value> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
    // SAFETY: the V4 destination matches the requested Darwin rusage flavor.
    let usage = unsafe {
        if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    Some(json!({
        "resident_bytes":usage.ri_resident_size,
        "physical_footprint_bytes":usage.ri_phys_footprint,
        "lifetime_peak_physical_footprint_bytes":usage.ri_lifetime_max_phys_footprint
    }))
}

#[cfg(target_os = "linux")]
pub fn sample() -> Option<Value> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let bytes = |name: &str| -> Option<u64> {
        let value = status.lines().find_map(|line| line.strip_prefix(name))?.trim().strip_suffix(" kB")?;
        value.trim().parse::<u64>().ok()?.checked_mul(1024)
    };
    Some(json!({"resident_bytes":bytes("VmRSS:")?, "lifetime_peak_resident_bytes":bytes("VmHWM:")?}))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn sample() -> Option<Value> {
    None
}
