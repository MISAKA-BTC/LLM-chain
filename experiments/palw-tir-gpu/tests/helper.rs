//! **The real helper process on the real device** (Metal here): the node's client spawns `palw-tir-gpu-helper`, mirrored — every
//! answer checked against the CPU executor's — and runs the golden programs' cells through it, equal to the CPU stepper's value for
//! value; a helper that cannot open a device is a refusal, never a different answer.

#![allow(warnings)]
mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use misaka_palw_tir::{MapParams, Tensor};
use misaka_palw_tir::program::TirProgramV1;
use misaka_palw_tir_exec::{CpuDeviceV1, NodeValue, StepSink, TirCellStepperV1, TirDeviceV1, TirParams, TirPlan, TirProcessDeviceV1};
use serde_json::Value;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

#[derive(Default)]
struct Collect(BTreeMap<u32, Vec<i128>>);
impl StepSink for Collect {
    fn node(&mut self, v: &NodeValue<'_>) {
        if v.commit {
            self.0.insert(v.slot, v.data.to_i128s());
        }
    }
}

#[test]
fn the_gpu_helper_process_serves_cells_equal_to_the_cpu_under_the_mirror() {
    if common::device().is_none() {
        return;
    }
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_palw-tir-gpu-helper"));
    let device = TirProcessDeviceV1::spawn(&helper, &[], true).expect("the helper starts and says hello");
    eprintln!("device: {}", device.name());
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../consensus-vectors/tir-v1/programs");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let (mut cells, mut positions) = (0, 0);
    for f in &files {
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let p = TirProgramV1::decode_canonical(&hex(doc["program_borsh_hex"].as_str().unwrap())).unwrap();
        let mut params = MapParams::default();
        for e in doc["params"].as_array().unwrap() {
            let j = e["param"].as_u64().unwrap() as u16;
            let layer = e["layer"].as_u64().map(|l| l as u16);
            let d = &p.params[j as usize];
            let shape: Vec<usize> = d.shape.iter().map(|x| *x as usize).collect();
            params.tensors.insert((j, layer), Tensor::from_le_bytes(d.dtype, &shape, &hex(e["le_hex"].as_str().unwrap())).unwrap());
        }
        let tokens: Vec<u32> = doc["steps"].as_array().unwrap().iter().map(|s| s["token"].as_u64().unwrap() as u32).collect();
        let Ok(plan) = TirPlan::compile(&p) else { continue };
        let Ok(tp) = TirParams::from_map(&plan, &params) else { continue };
        let n = plan.occurrences.len();
        if n < 3 {
            continue;
        }
        let cut = 1 + (n - 2) / 2;
        for occ in [0..cut, cut..n] {
            let mut cpu = CpuDeviceV1.cell_stepper(&plan, &tp, occ.clone()).unwrap();
            let mut prefix = (occ.start > 0).then(|| CpuDeviceV1.cell_stepper(&plan, &tp, 0..occ.start).unwrap());
            let Ok(mut dev) = device.cell_stepper(&plan, &tp, occ.clone()) else { panic!("the helper refuses {occ:?}") };
            cells += 1;
            for tok in &tokens {
                let carry_in = match prefix.as_mut() {
                    Some(pre) => pre.step_cell(*tok, 0..occ.start, &[], &mut Collect::default()).unwrap(),
                    None => Vec::new(),
                };
                let (mut sc, mut sd) = (Collect::default(), Collect::default());
                let rc = cpu.step_cell(*tok, occ.clone(), &carry_in, &mut sc);
                let rd = dev.step_cell(*tok, occ.clone(), &carry_in, &mut sd);
                match (rc, rd) {
                    (Ok(a), Ok(b)) => {
                        assert_eq!(a, b);
                        assert_eq!(sc.0, sd.0);
                        positions += 1;
                    }
                    (Err(a), Err(b)) => {
                        let _ = (a, b); // both fail (the mirror reports its own difference as an error too: checked below)
                    }
                    (a, b) => panic!("CPU {:?} vs helper {:?}", a.is_ok(), b.is_ok()),
                }
            }
        }
    }
    assert!(!device.poisoned(), "no mirror difference on any step");
    eprintln!("{cells} cells, {positions} positions through the helper process");
    assert!(cells > 0);
}

#[test]
fn a_helper_that_cannot_start_is_an_error_the_node_falls_back_from() {
    assert!(TirProcessDeviceV1::spawn(std::path::Path::new("/nonexistent/palw-tir-gpu-helper"), &[], true).is_err());
}

#[cfg(unix)]
#[test]
fn projection_helper_tiles_signed_rows_and_declines_an_oversized_row() {
    use misaka_palw_tir_exec::{
        kernels::matmul::{GpuProjectionKernel, ProjectionKernel},
        projection_process::ProjectionProcess,
    };
    if common::device().is_none() { return; }
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_palw-tir-gpu-helper"));
    let process = ProjectionProcess::new(&helper, 8.try_into().unwrap()).unwrap();
    let first_job = process.job_guard().unwrap();
    let second_job = process.job_guard().unwrap();
    process.check_ready().unwrap();
    let info = process.device_info().expect("the projection worker observed its adapter");
    assert!(!info.name.is_empty() && !info.backend.is_empty());
    let (_, limits) = process.adapter_info().unwrap();
    let limits = limits.expect("worker reported the limits of its live adapter");
    assert!(limits.shader_int64_enabled && limits.workgroup_invocations >= 256);
    assert!(limits.workgroup_xyz[0] >= 256 && limits.storage_bindings >= 5 && limits.group_bindings >= 5);
    assert!(limits.max_buffer_bytes >= 4096 && limits.max_binding_bytes >= 4096);
    assert!(limits.storage_offset_alignment.is_power_of_two());
    assert!(limits.subgroup_size_range[0] <= limits.subgroup_size_range[1]);

    assert_ne!(info.separate_pool_bytes, Some(0));
    let mut out = [0; 3];
    let x = [-2, 3, -4, 5];
    let weights = [-128, 0, 0, 127, 4, -3, 2, -1, 1, 2, 3, 4];
    assert_eq!(process.project(&weights, &x, &mut out, &|| Ok(())).unwrap(), 2);
    assert_eq!(out, [891, -30, 12]);
    let mut untouched = [123];
    assert_eq!(process.project(&[0; 9], &[1; 9], &mut untouched, &|| Ok(())).unwrap(), 0);
    assert_eq!(untouched, [123]);
    let transfers = process.transfers();
    assert_eq!(transfers.requests, 2);
    assert_eq!(transfers.acknowledged_dispatches, 2);
    assert_eq!(transfers.interrupted_requests, 0);
    assert!(transfers.last_tile_error_kind.is_none());
    assert_eq!(transfers.request_bytes, 2 * 8 + 8 + 12);
    assert_eq!(transfers.activation_bytes_omitted, 8);
    assert_eq!(transfers.reply_bytes, 2 * 16 + 3 * 8);
    let pid = process.observe_worker(Some).unwrap();
    assert!(std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status().unwrap().success());
    let start = std::time::Instant::now();
    while process.observe_worker(Some).is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    process.check_ready().unwrap();
    assert_ne!(process.observe_worker(Some), Some(pid));
    assert_eq!(process.project(&weights[..4], &x, &mut untouched, &|| Ok(())).unwrap(), 1);
    assert_eq!(untouched, [891]);
    assert_eq!(process.transfers().activation_bytes_omitted, 8, "new worker needs the full activation");
    let changed = [-2, 3, -4, -5];
    process.project(&weights[..4], &changed, &mut untouched, &|| Ok(())).unwrap();
    assert_eq!(untouched, [-379]);
    assert_eq!(process.transfers().activation_bytes_omitted, 8);
    process.project(&weights[..4], &changed, &mut untouched, &|| Ok(())).unwrap();
    assert_eq!(untouched, [-379]);
    assert_eq!(process.transfers().activation_bytes_omitted, 16);
    let active_pid = process.observe_worker(Some).unwrap();
    drop(first_job);
    assert_eq!(process.observe_worker(Some), Some(active_pid));
    drop(second_job);
    assert!(process.observe_worker(Some).is_none());
    assert!(!std::process::Command::new("ps").args(["-p", &active_pid.to_string(), "-o", "pid="]).output().unwrap().status.success());
    assert_eq!(process.device_info(), Some(info));
}

mod projection_frames {
    use misaka_palw_tir::TirResult;
    use misaka_palw_tir_exec::{kernels::matmul::{GpuProjectionKernel, ProjectionKernel}, projection_process::serve};
    use std::{io, num::NonZeroUsize};

    struct Probe;
    impl GpuProjectionKernel for Probe {
        fn host_workspace_bytes(&self) -> Result<u64, String> {
            Ok(0)
        }
        fn check_ready(&self) -> Result<(), String> {
            Ok(())
        }
    }
    impl ProjectionKernel for Probe {
        fn project(&self, _: &[i8], _: &[i16], _: &mut [i64], _: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
            panic!("invalid input reached the GPU")
        }
    }

    #[test]
    fn negotiated_sampling_preserves_output_and_legacy_reply_width() {
        use misaka_palw_tir_exec::projection_process::{WorkerDeviceInfo, SAMPLE_INTERVAL, serve_observed};
        struct Timed;
        impl ProjectionKernel for Timed {
            fn project(&self, _: &[i8], _: &[i16], out: &mut [i64], _: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
                out[0] = -731;
                Ok(1)
            }
        }
        impl GpuProjectionKernel for Timed {
            fn check_ready(&self) -> Result<(), String> { Ok(()) }
            fn host_workspace_bytes(&self) -> Result<u64, String> { Ok(0) }
            fn project_sample(&self, w: &[i8], x: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<(u64, Option<u64>)> {
                Ok((self.project(w, x, out, check)?, Some(537)))
            }
        }
        let info = WorkerDeviceInfo {
            name: "unit".into(), backend: "test".into(), device_type: String::new(), driver: String::new(),
            driver_info: String::new(), vendor_id: 0, device_id: 0, separate_pool_bytes: None,
        };
        let frame = [1u8, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0];
        // A repeat must name the last complete activation on this connection.
        let cap = 2.try_into().unwrap();
        for (prior, width) in [(false, 1u32), (true, 2u32)] {
            let mut request = if prior { frame.to_vec() } else { Vec::new() };
            request.extend((width | (1 << 31)).to_le_bytes());
            request.extend(1u32.to_le_bytes());
            let error = misaka_palw_tir_exec::projection_process::serve_tiles(
                &Timed, cap, Some(&info), true, true, &mut request.as_slice(), &mut Vec::new(),
            ).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
        let count = SAMPLE_INTERVAL as usize + 1;
        for (metadata, timing, magic) in [(None, true, b"PGMPRJ01"), (Some(&info), false, b"PGMPRJI1"), (Some(&info), true, b"PGMPRJT1")] {
            let mut reply = Vec::new();
            serve_observed(&Timed, 1.try_into().unwrap(), metadata, timing, &mut frame.repeat(count).as_slice(), &mut reply).unwrap();
            assert_eq!(&reply[..8], magic);
            let payload = &reply[if metadata.is_some() { 8 + 10 + 8 + 16 } else { 8 }..];
            let timed = metadata.is_some() && timing;
            let width = if timed { 24 } else { 16 };
            assert_eq!(payload.len(), count * width);
            for (i, tile) in payload.chunks_exact(width).enumerate() {
                assert_eq!(tile[..8], 1u64.to_le_bytes());
                if timed {
                    let sample = if i.is_multiple_of(SAMPLE_INTERVAL as usize) { 537u64 } else { 0 };
                    assert_eq!(tile[8..16], sample.to_le_bytes());
                }
                assert_eq!(tile[width-8..], (-731i64).to_le_bytes());
            }
        }
    }

    #[test]
    fn transport_reuses_storage_across_different_signed_tile_shapes() {
        struct Dot;
        impl GpuProjectionKernel for Dot {
            fn check_ready(&self) -> Result<(), String> { Ok(()) }
            fn host_workspace_bytes(&self) -> Result<u64, String> { Ok(0) }
        }
        impl ProjectionKernel for Dot {
            fn project(&self, w: &[i8], x: &[i16], out: &mut [i64], _: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
                assert!(out.iter().all(|&v| v == 0));
                for (dst, row) in out.iter_mut().zip(w.chunks_exact(x.len())) {
                    *dst = row.iter().zip(x).map(|(&a, &b)| i64::from(a) * i64::from(b)).sum();
                }
                Ok(1)
            }
        }
        let mut request = Vec::new();
        let mut expected = b"PGMPRJ01".to_vec();
        for (x, w, y) in [
            (&[-9i16, 3][..], &[2i8, -1, -3, 4][..], &[-21i64, 39][..]),
            (&[300], &[-1, 0, 1, 2], &[-300, 0, 300, 600]),
            (&[-2, 3, -5, 11], &[7, -1, 2, 1], &[-16]),
            (&[8, -4], &[-3, 2], &[-32]),
        ] {
            request.extend((x.len() as u32).to_le_bytes());
            request.extend((y.len() as u32).to_le_bytes());
            request.extend(w.iter().map(|&v| v as u8));
            for v in x { request.extend(v.to_le_bytes()); }
            expected.extend(1u64.to_le_bytes());
            for v in y { expected.extend(v.to_le_bytes()); }
        }
        let mut reply = Vec::new();
        serve(&Dot, 4.try_into().unwrap(), &mut request.as_slice(), &mut reply).unwrap();
        assert_eq!(reply, expected);
    }

    #[test]
    fn refuses_malformed_or_truncated_frames_before_dispatch() {
        let cap = NonZeroUsize::new(16).unwrap();
        for (k, rows) in [(0u32, 1u32), (1, 0), (9, 2), (u32::MAX, u32::MAX)] {
            let frame = [k.to_le_bytes(), rows.to_le_bytes()].concat();
            let mut reply = Vec::new();
            assert_eq!(serve(&Probe, cap, &mut &frame[..], &mut reply).unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(reply, b"PGMPRJ01");
        }
        for frame in [&[1, 0][..], &[1, 0, 0, 0, 1, 0, 0, 0, 42]] {
            assert_eq!(serve(&Probe, cap, &mut &frame[..], &mut Vec::new()).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        }
        assert!(serve(&Probe, cap, &mut io::empty(), &mut Vec::new()).is_ok());
    }
}

#[test]
fn projection_startup_reports_an_invalid_pool_through_the_socket_protocol() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_palw-tir-gpu-helper"))
        .args(["--projection-v1", "128"])
        .env("MISAKA_TIR_GPU_POOL_BYTES", "0")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(&result.stdout[..8], b"PGMPRJER");
    let length = u16::from_le_bytes(result.stdout[8..10].try_into().unwrap()) as usize;
    assert_eq!(result.stdout.len(), 10 + length);
    assert!(std::str::from_utf8(&result.stdout[10..]).unwrap().contains("MISAKA_TIR_GPU_POOL_BYTES"));

    let mut reply = Vec::new();
    let message = format!("{}不", "x".repeat(1023));
    misaka_palw_tir_exec::projection_process::startup_refusal(&mut reply, &message).unwrap();
    assert_eq!(reply.len(), 10 + 1023);
    assert!(std::str::from_utf8(&reply[10..]).is_ok());
}

#[cfg(unix)]
#[test]
fn a_capped_worker_must_report_a_bounded_discrete_pool() {
    use misaka_palw_tir_exec::{kernels::matmul::GpuProjectionKernel, projection_process::ProjectionProcess};
    use std::{fs, os::unix::fs::PermissionsExt};

    let dir = std::env::temp_dir().join(format!("pgm1-capped-worker-{}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    let script = dir.join("worker");
    fs::write(&script, b"#!/bin/sh\nprintf '%s' \"$MISAKA_TIR_GPU_POOL_BYTES\" > \"$0.limit\"\ncat \"$0.ready\"\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let requested = 128u64 << 20;
    let effective = std::env::var("MISAKA_TIR_GPU_POOL_BYTES").ok().map(|n| n.parse::<u64>().unwrap().min(requested)).unwrap_or(requested);
    for capacity in [None, Some(0), Some(512), Some(effective + 1), Some(effective)] {
        let mut ready = b"PGMPRJ01".to_vec();
        if let Some(size) = capacity {
            ready = b"PGMPRJI1".to_vec();
            ready.extend([0; 18]); // Five empty strings and two u32 adapter IDs.
            ready.extend(size.to_le_bytes());
        }
        fs::write(dir.join("worker.ready"), ready).unwrap();
        let process = ProjectionProcess::with_pool_limit(&script, 8.try_into().unwrap(), std::num::NonZeroU64::new(requested)).unwrap();
        assert_eq!(process.check_ready().is_ok(), capacity == Some(effective) && effective >= (1 << 20) + 8 * 64);
        assert_eq!(fs::read_to_string(dir.join("worker.limit")).unwrap(), effective.to_string());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn timed_dispatches_probe_one_row_and_preserve_the_projection() {
    use misaka_palw_tir_exec::{kernels::matmul::GpuProjectionKernel, projection_process::ProjectionProcess};
    use std::time::{Duration, Instant};
    if common::device().is_none() { return; }
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_palw-tir-gpu-helper"));
    let process = ProjectionProcess::new(&helper, 64.try_into().unwrap()).unwrap();
    process.check_ready().unwrap();
    let x = [-2, 3, -4, 5];
    let weights = [-128, 0, 0, 127, 4, -3, 2, -1, 1, 2, 3, 4];
    let mut dst = [0; 3];
    let deadline = Instant::now() + Duration::from_secs(300);
    assert_eq!(process.project_before(&weights, &x, &mut dst, Some(deadline), &|| Ok(())).unwrap(), 2);
    assert_eq!(dst, [891, -30, 12]);
    assert_eq!(process.transfers().deadline_limited_requests, 1);
    let expired = Instant::now();
    let mut intact = [42; 3];
    assert!(process.project_before(&weights, &x, &mut intact, Some(expired), &|| Ok(())).is_err());
    assert_eq!(intact, [42; 3]);
    assert_eq!(process.transfers().requests, 2);
}

#[cfg(unix)]
#[test]
fn cancellation_reaps_a_worker_stalled_mid_reply() {
    use misaka_palw_tir::{TirError, TirErrorKind};
    use misaka_palw_tir_exec::{kernels::matmul::{GpuProjectionKernel, ProjectionKernel}, projection_process::ProjectionProcess};
    use std::{fs, os::unix::fs::PermissionsExt, time::{Duration, Instant}};
    let dir = std::env::temp_dir().join(format!("pgm1-stalled-worker-{}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    let script = dir.join("worker");
    fs::write(&script, b"#!/bin/sh\nprintf PGMPRJ01\ndd bs=1 count=11 of=/dev/null 2>/dev/null\ntouch \"$0.waiting\"\nexec /bin/sleep 30\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let process = ProjectionProcess::new(&script, 8.try_into().unwrap()).unwrap();
    process.check_ready().unwrap();
    let start = Instant::now();
    let waiting = dir.join("worker.waiting");
    let check = || {
        if waiting.exists() { Err(TirError::new(TirErrorKind::Operand, "cancel")) } else { Ok(()) }
    };
    let mut dst = [42];
    assert!(process.device_info().is_none(), "legacy readiness carries no adapter observation");
    let err = process.project(&[1], &[1], &mut dst, &check).unwrap_err();
    assert_eq!(err, TirError::new(TirErrorKind::Operand, "cancel"));
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(dst, [42]);
    let stats = process.transfers();
    assert_eq!(stats.requests, 0);
    assert_eq!(stats.acknowledged_dispatches, 0);
    assert_eq!(stats.interrupted_requests, 1);
    assert_eq!((stats.interrupted_request_bytes, stats.interrupted_reply_bytes), (11, 0));
    assert_eq!((stats.request_bytes, stats.reply_bytes), (0, 0));
    assert_eq!(stats.last_tile_error_kind, Some(std::io::ErrorKind::Other));
    assert_eq!(process.project(&[1], &[1], &mut dst, &|| Ok(())).unwrap_err().kind, TirErrorKind::Missing);
    // Fill the receive buffer, then truncate the next (smaller) tile. Neither
    // bytes from the previous reply nor a partial word may reach the caller.
    let first = dir.join("worker.first");
    fs::write(&first, [1u64.to_le_bytes(), (-75i64).to_le_bytes(), 3i64.to_le_bytes()].concat()).unwrap();
    let reply = dir.join("worker.reply");
    fs::write(&reply, [1u64.to_le_bytes().as_slice(), &[7; 4]].concat()).unwrap();
    fs::write(&script, b"#!/bin/sh\nprintf PGMPRJ01\ndd bs=1 count=12 of=/dev/null 2>/dev/null\ncat \"$0.first\"\ndd bs=1 count=11 of=/dev/null 2>/dev/null\ncat \"$0.reply\"\n").unwrap();
    process.check_ready().unwrap();
    let mut good = [0; 2];
    assert_eq!(process.project(&[-25, 1], &[3], &mut good, &|| Ok(())).unwrap(), 1);
    assert_eq!(good, [-75, 3]);
    assert!(process.project(&[1], &[1], &mut dst, &|| Ok(())).is_err());
    assert_eq!(dst, [42]);
    let stats = process.transfers();
    assert_eq!(stats.acknowledged_dispatches, 1);
    assert_eq!((stats.request_bytes, stats.reply_bytes), (12, 24));
    assert_eq!(stats.interrupted_requests, 2);
    assert_eq!((stats.interrupted_request_bytes, stats.interrupted_reply_bytes), (22, 12));
    assert_eq!(stats.last_tile_error_kind, Some(std::io::ErrorKind::UnexpectedEof));
    fs::remove_file(script).unwrap();
    fs::remove_file(first).unwrap();
    fs::remove_file(reply).unwrap();
    fs::remove_file(waiting).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn cancellation_during_partial_startup_or_while_waiting_for_the_connection() {
    use misaka_palw_tir::{TirError, TirErrorKind};
    use misaka_palw_tir_exec::{kernels::matmul::GpuProjectionKernel, projection_process::ProjectionProcess};
    use std::{fs, os::unix::fs::PermissionsExt, sync::atomic::{AtomicBool, Ordering}, thread, time::{Duration, Instant}};
    let dir = std::env::temp_dir().join(format!("pgm1-slow-start-{}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    let script = dir.join("worker");
    fs::write(&script, b"#!/bin/sh\nprintf PGM\necho $$ > \"$0.pid\"\nexec /bin/sleep 30\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let process = ProjectionProcess::new(&script, 8.try_into().unwrap()).unwrap();
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let expired = || TirError::new(TirErrorKind::Operand, "execution deadline exceeded");
    let pid_file = dir.join("worker.pid");
    thread::scope(|scope| {
        let pending = scope.spawn(|| process.check_ready_controlled(&|| {
            if cancel.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(5) { Err(expired()) } else { Ok(()) }
        }));
        while !pid_file.exists() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(10));
        }
        let since = Instant::now();
        let err = process.check_ready_controlled(&|| {
            if since.elapsed() > Duration::from_millis(100) { Err(expired()) } else { Ok(()) }
        }).unwrap_err();
        assert_eq!(err, expired());
        assert!(since.elapsed() < Duration::from_secs(2));
        cancel.store(true, Ordering::Release);
        assert_eq!(pending.join().unwrap().unwrap_err(), expired());
    });
    assert!(start.elapsed() < Duration::from_secs(5));
    let pid = fs::read_to_string(&pid_file).unwrap();
    let status = std::process::Command::new("ps").args(["-p", pid.trim(), "-o", "pid="]).output().unwrap();
    assert!(!status.status.success() && status.stdout.is_empty());
    fs::remove_file(pid_file).unwrap();
    fs::remove_file(script).unwrap();
    fs::remove_dir(dir).unwrap();
}
