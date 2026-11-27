//! Exercise admission in an actual helper before it opens an adapter.
#![cfg(any(target_os = "linux", target_os = "macos"))]
use misaka_palw_tir_exec::{kernels::matmul::GpuProjectionKernel, projection_process::ProjectionProcess, shared_pool::reserve_device};
use std::{
    io::{Read, Write},
    num::NonZeroU64,
    path::Path,
    process::{Command, Stdio},
};

#[test]
fn helper_observes_live_reservation_and_recovers_crashed_owner() {
    const CHILD: &str = "PGM1_TEST_DEVICE_LEASE_OWNER";
    let capacity = NonZeroU64::new((1 << 20) + 64).unwrap();
    if let Some(path) = std::env::var_os(CHILD) {
        let _lease = reserve_device(Path::new(&path), capacity, 1).unwrap();
        let mut output = std::io::stdout().lock();
        output.write_all(b"lease-ready\n").unwrap();
        output.flush().unwrap();
        let _ = std::io::stdin().read(&mut [0]);
        return;
    }

    use std::io::{BufRead, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_observes_live_reservation_and_recovers_crashed_owner", "--nocapture"])
        .env(CHILD, dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(owner.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("lease-ready") {
        line.clear();
        assert_ne!(stdout.read_line(&mut line).unwrap(), 0, "owner exited before admission");
    }
    let worker = ProjectionProcess::with_shared_pool(
        Path::new(env!("CARGO_BIN_EXE_palw-tir-gpu-helper")),
        1.try_into().unwrap(),
        Some(capacity),
        Some(dir.path()),
    )
    .unwrap();
    let refusal = worker.check_ready().unwrap_err();
    assert!(refusal.contains("shared TIR device pool requested 1048640 bytes, 1048639 available"), "{refusal}");
    assert!(reserve_device(dir.path(), NonZeroU64::MIN, 1).is_err());
    owner.kill().unwrap();
    owner.wait().unwrap();
    let full = reserve_device(dir.path(), capacity, capacity.get()).unwrap();
    assert!(reserve_device(dir.path(), capacity, 1).is_err());
    drop(full);
    reserve_device(dir.path(), capacity, capacity.get()).unwrap();
}

#[test]
fn older_helper_cannot_ignore_the_lease_request() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("old-helper");
    fs::write(&script, "#!/bin/sh\nprintf PGMPRJI1\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let worker =
        ProjectionProcess::with_shared_pool(&script, 1.try_into().unwrap(), Some(NonZeroU64::new(2 << 20).unwrap()), Some(dir.path()))
            .unwrap();
    assert!(worker.check_ready().unwrap_err().contains("did not confirm shared device reservation"));
}
