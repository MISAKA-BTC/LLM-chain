//! Entry point shared by the standalone development helper and the SDK worker.
fn pool_limit() -> Result<Option<std::num::NonZeroU64>, String> {
    std::env::var_os("MISAKA_TIR_GPU_POOL_BYTES").map(|raw| {
        raw.to_str().and_then(|s| s.parse().ok()).ok_or_else(|| "MISAKA_TIR_GPU_POOL_BYTES requires a positive integer in bytes".into())
    }).transpose()
}

fn projections(amount: &std::ffi::OsStr, shared: Option<(&std::ffi::OsStr, &std::ffi::OsStr)>) -> Result<(), Box<dyn std::error::Error>> {
    use misaka_palw_tir_exec::{kernels::matmul::GpuProjectionKernel, projection_process};
    use crate::{GpuDevice, device::ProjectionProvider};
    let mut writer = std::io::BufWriter::new(std::io::stdout().lock());
    let prepare = || -> Result<_, Box<dyn std::error::Error>> {
        let cap = amount.to_str().ok_or("invalid projection tile size")?.parse()?;
        projection_process::workspace_bytes(cap)?;
        let limit = pool_limit()?;
        let lease = if let Some((directory, capacity)) = shared {
            let capacity = capacity.to_str().ok_or("invalid shared device capacity")?.parse()?;
            if limit.is_none_or(|n| n > capacity) {
                return Err("shared GPU reservation requires a discrete pool limit within capacity".into());
            }
            Some(misaka_palw_tir_exec::shared_pool::reserve_device(directory.as_ref(), capacity,
                projection_process::worker_workspace_bytes(cap)?)?)
        } else { None };
        let device = GpuDevice::new()?;
        let pool = device.limited_pool_bytes(limit)?;
        if let Some(capacity) = pool {
            let required = ProjectionProvider::new(&device, cap).host_workspace_bytes()?;
            if required > capacity {
                return Err(format!("projection workspace requires {required} bytes, separate GPU pool has {capacity}").into());
            }
        }
        Ok((lease, device, cap, pool))
    };
    let (lease, device, cap, pool) = match prepare() {
        Ok(args) => args,
        Err(e) => {
            projection_process::startup_refusal(&mut writer, &e.to_string())?;
            return Err(e);
        }
    };
    if lease.is_some() {
        use std::io::Write;
        writer.write_all(projection_process::DEVICE_LEASE_HELD)?;
        writer.flush()?;
    }
    let provider = ProjectionProvider::new(&device, cap);
    let _job = provider.job_guard();
    let wants_info = std::env::var_os(projection_process::INFO_ENV).as_deref() == Some(std::ffi::OsStr::new("1"));
    if wants_info && std::env::var_os(projection_process::LIMITS_ENV).as_deref() == Some(std::ffi::OsStr::new("1")) {
        let l = &device.limits;
        projection_process::WorkerAdapterLimits {
            max_buffer_bytes: l.max_buffer_size, max_binding_bytes: l.max_storage_buffer_binding_size,
            storage_offset_alignment: l.min_storage_buffer_offset_alignment, storage_bindings: l.max_storage_buffers_per_shader_stage,
            group_bindings: l.max_bindings_per_bind_group, workgroup_invocations: l.max_compute_invocations_per_workgroup,
            workgroup_xyz: [l.max_compute_workgroup_size_x, l.max_compute_workgroup_size_y, l.max_compute_workgroup_size_z],
            workgroup_storage_bytes: l.max_compute_workgroup_storage_size, workgroups_per_dimension: l.max_compute_workgroups_per_dimension,
            subgroup_size_range: [device.info.subgroup_min_size, device.info.subgroup_max_size],
            subgroup_supported: device.adapter.features().contains(wgpu::Features::SUBGROUP),
            shader_int64_enabled: device.device.features().contains(wgpu::Features::SHADER_INT64),
        }.write_frame(&mut writer)?;
    }
    let info = wants_info.then(|| {
        let adapter = &device.info;
        projection_process::WorkerDeviceInfo {
            name: adapter.name.clone(),
            backend: format!("{:?}", adapter.backend),
            device_type: format!("{:?}", adapter.device_type),
            driver: adapter.driver.clone(),
            driver_info: adapter.driver_info.clone(),
            vendor_id: adapter.vendor,
            device_id: adapter.device,
            separate_pool_bytes: pool,
        }
    });
    let timing = std::env::var_os(projection_process::TIMING_ENV).as_deref() == Some(std::ffi::OsStr::new("1"));
    let reuse = std::env::var_os(projection_process::REUSE_ENV).as_deref() == Some(std::ffi::OsStr::new("1"));
    projection_process::serve_tiles(&provider, cap, info.as_ref(), timing, reuse, &mut std::io::stdin().lock(), &mut writer)?;
    Ok(())
}

pub fn run() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let projection = match args.as_slice() {
        [flag, amount] if flag == "--projection-v1" => Some((amount, None)),
        [flag, amount, pool, directory, capacity] if flag == "--projection-v1" && pool == "--shared-device-pool" =>
            Some((amount, Some((directory.as_os_str(), capacity.as_os_str())))),
        _ => None,
    };
    if let Some((amount, shared)) = projection {
        if let Err(e) = projections(amount, shared) { eprintln!("{e}"); std::process::exit(1); }
        return;
    }
    if !args.is_empty() { eprintln!("unknown helper arguments"); std::process::exit(2); }
    let limit = pool_limit().unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(2); });
    let device = match crate::GpuDeviceV1::open_with_pool_limit(limit) {
        Ok(d) => d,
        Err(why) => {
            eprintln!("palw-tir-gpu-helper: no device: {why}");
            std::process::exit(3);
        }
    };
    eprintln!("palw-tir-gpu-helper: serving cell steps on {}", misaka_palw_tir_exec::TirDeviceV1::name(&device));
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let (mut r, mut w) = (stdin.lock(), stdout.lock());
    if let Err(e) = misaka_palw_tir_exec::serve_cell_requests_v1(&mut r, &mut w, &device) {
        eprintln!("palw-tir-gpu-helper: {e}");
        std::process::exit(1);
    }
}
