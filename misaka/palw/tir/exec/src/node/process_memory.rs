//! OS observations for the standalone process, independent of reservation pools.
use serde_json::Value;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use serde_json::json;

#[cfg(target_os = "macos")]
fn memory_pressure_level() -> Option<i32> {
    let mut level = 0i32;
    let mut size = std::mem::size_of_val(&level);
    // SAFETY: sysctl copies into a writable int with its exact byte capacity.
    let status = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&raw mut level).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && size == std::mem::size_of_val(&level)).then_some(level)
}

#[cfg(target_os = "macos")]
pub fn sample_pid(pid: u32) -> Option<Value> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
    // SAFETY: the V4 destination matches the requested Darwin rusage flavor.
    let usage = unsafe {
        if libc::proc_pid_rusage(i32::try_from(pid).ok()?, libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    Some(json!({
        "resident_bytes":usage.ri_resident_size,
        "storage_read_bytes":usage.ri_diskio_bytesread,
        "storage_write_bytes":usage.ri_diskio_byteswritten,
        "physical_footprint_bytes":usage.ri_phys_footprint,
        "system_memory_pressure_level":memory_pressure_level(),
        "lifetime_peak_physical_footprint_bytes":usage.ri_lifetime_max_phys_footprint
    }))
}

#[cfg(target_os = "linux")]
pub fn sample_pid(pid: u32) -> Option<Value> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let bytes = |name: &str| -> Option<u64> {
        let value = status.lines().find_map(|line| line.strip_prefix(name))?.trim().strip_suffix(" kB")?;
        value.trim().parse::<u64>().ok()?.checked_mul(1024)
    };
    let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok().and_then(|membership| {
        let mounts = std::fs::read_to_string(format!("/proc/{pid}/mountinfo")).ok()?;
        let sample = cgroup_memory_at(&membership, &mounts, std::path::Path::new(&format!("/proc/{pid}/root")))?;
        (std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()? == membership).then_some(sample)
    });
    let io = std::fs::read_to_string(format!("/proc/{pid}/io")).ok();
    Some(json!({
        "resident_bytes":bytes("VmRSS:")?, "lifetime_peak_resident_bytes":bytes("VmHWM:")?, "cgroup_v2":cgroup,
        "storage_read_bytes":io.as_deref().and_then(|data| proc_io_bytes(data, "read_bytes")),
        "storage_write_bytes":io.as_deref().and_then(|data| proc_io_bytes(data, "write_bytes")),
    }))
}

#[cfg(any(target_os = "linux", test))]
fn proc_io_bytes(data: &str, name: &str) -> Option<u64> {
    data.lines().filter_map(|line| line.split_once(':')).find(|(key, _)| *key == name)?.1.trim().parse().ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn sample_pid(_pid: u32) -> Option<Value> {
    None
}

pub fn sample() -> Option<Value> {
    sample_pid(std::process::id())
}

/// Observe the visible v2 hierarchy. A parent can be closer to its limit
/// than the leaf because its charge includes the process's siblings.
#[cfg(any(target_os = "linux", test))]
fn cgroup_memory_at(membership: &str, mounts: &str, process_root: &std::path::Path) -> Option<Value> {
    use std::path::{Component, Path};
    let group = Path::new(membership.lines().find_map(|line| line.strip_prefix("0::"))?);
    if !group.is_absolute() || group.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    mounts.lines().find_map(|line| {
        let (left, right) = line.split_once(" - ")?;
        if right.split_whitespace().next()? != "cgroup2" {
            return None;
        }
        let mut fields = left.split_whitespace().skip(3);
        let root = fields.next()?;
        let mount = fields.next()?;
        // Escaped mount names are not literal paths. Skip unresolvable views.
        if root.contains('\\') || mount.contains('\\') {
            return None;
        }
        let mount_path = process_root.join(Path::new(mount).strip_prefix("/").ok()?);
        let mount = mount_path.as_path();
        let dir = mount.join(group.strip_prefix(root).ok()?);
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let current = |p: &Path| read(&p.join("memory.current"))?.trim().parse::<u64>().ok();
        let used = current(&dir)?;
        let mut limits = Vec::new();
        for parent in dir.ancestors().take_while(|p| p.starts_with(mount)) {
            // The real hierarchy root can omit controller interface files.
            let maximum = match std::fs::read_to_string(parent.join("memory.max")) {
                Ok(maximum) => maximum,
                Err(e) if parent == mount && root == "/" && e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => return None,
            };
            if maximum.trim() == "max" {
                continue;
            }
            let limit: u64 = maximum.trim().parse().ok()?;
            let charged = if parent == dir { used } else { current(parent)? };
            limits.push((limit, limit.saturating_sub(charged)));
        }
        Some(serde_json::json!({
            "current_bytes":used,
            "visible_limit_bytes":limits.iter().map(|v| v.0).min(),
            "visible_headroom_bytes":limits.iter().map(|v| v.1).min(),
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgroup_charge_and_shared_parent_headroom() {
        let tmp = tempfile::tempdir().unwrap();
        let mount = tmp.path().join("memory");
        let leaf = mount.join("worker");
        std::fs::create_dir_all(&leaf).unwrap();
        for (dir, limit, charge) in [(&mount, "4096", "4000"), (&leaf, "2048", "500")] {
            std::fs::write(dir.join("memory.max"), limit).unwrap();
            std::fs::write(dir.join("memory.current"), charge).unwrap();
        }
        let mounts = format!("1 2 0:1 /service {} rw - cgroup2 cgroup rw", mount.display());
        let sample = cgroup_memory_at("0::/service/worker\n", &mounts, std::path::Path::new("/")).unwrap();
        assert_eq!(sample["current_bytes"], 500);
        assert_eq!(sample["visible_limit_bytes"], 2048);
        assert_eq!(sample["visible_headroom_bytes"], 96);
        assert!(cgroup_memory_at("0::/service/../worker", &mounts, std::path::Path::new("/")).is_none());
        std::fs::write(mount.join("memory.max"), "max").unwrap();
        std::fs::write(leaf.join("memory.max"), "max").unwrap();
        assert!(cgroup_memory_at("0::/service/worker", &mounts, std::path::Path::new("/")).unwrap()["visible_limit_bytes"].is_null());
    }

    #[test]
    fn proc_io_distinguishes_storage_from_syscall_bytes() {
        let io = "rchar: 8040\nwchar: 1023\nread_bytes: 0\nwrite_bytes: 4096\ncancelled_write_bytes: 27";
        assert_eq!(proc_io_bytes(io, "read_bytes"), Some(0));
        assert_eq!(proc_io_bytes(io, "write_bytes"), Some(4096));
        assert_eq!(proc_io_bytes("rchar: 8040", "read_bytes"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn live_darwin_pressure_and_footprint() {
        let value = sample().unwrap();
        assert!(value["storage_read_bytes"].is_u64() && value["storage_write_bytes"].is_u64());
        assert!(value["system_memory_pressure_level"].is_i64());
        assert!(value["physical_footprint_bytes"].as_u64().unwrap() > 0);
    }
}
