//! **`palw-tir-gpu-helper` — the GPU device as a helper process for the node's cell steps (RFC-0006).**
//!
//! kaspad (`--palw-tir-shard-gpu`) spawns this binary and speaks the versioned cell wire of `misaka_palw_tir_exec::cellproc` to it over
//! its stdin and stdout: `Hello`, `Open{program, occ, params}`, `Step{..}`, state reads, `Close`. It is built in this workspace
//! (its own lock: wgpu 30), so the node's lock never sees the graphics stack. With no usable device it says so on stderr and exits, and
//! the node runs its cells on the CPU.

#![allow(warnings)]
fn pool_limit() -> Result<Option<std::num::NonZeroU64>, String> {
    std::env::var_os("MISAKA_TIR_GPU_POOL_BYTES").map(|raw| {
        raw.to_str().and_then(|s| s.parse().ok()).ok_or_else(|| "MISAKA_TIR_GPU_POOL_BYTES requires a positive integer in bytes".into())
    }).transpose()
}

fn projections(amount: &str) -> Result<(), Box<dyn std::error::Error>> {
    use misaka_palw_tir_exec::{kernels::matmul::GpuProjectionKernel, projection_process};
    use misaka_palw_tir_gpu::{GpuDevice, device::ProjectionProvider};
    let mut writer = std::io::BufWriter::new(std::io::stdout().lock());
    let prepare = || -> Result<_, Box<dyn std::error::Error>> {
        let cap = amount.parse()?;
        projection_process::workspace_bytes(cap)?;
        let limit = pool_limit()?;
        let device = GpuDevice::new()?;
        let pool = device.limited_pool_bytes(limit)?;
        if let Some(capacity) = pool {
            let required = ProjectionProvider::new(&device, cap).host_workspace_bytes()?;
            if required > capacity {
                return Err(format!("projection workspace requires {required} bytes, separate GPU pool has {capacity}").into());
            }
        }
        Ok((device, cap, pool))
    };
    let (device, cap, pool) = match prepare() {
        Ok(args) => args,
        Err(e) => {
            projection_process::startup_refusal(&mut writer, &e.to_string())?;
            return Err(e);
        }
    };
    let provider = ProjectionProvider::new(&device, cap);
    let _job = provider.job_guard();
    let wants_info = std::env::var_os(projection_process::INFO_ENV).as_deref() == Some(std::ffi::OsStr::new("1"));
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

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, amount] = args.as_slice() && flag == "--projection-v1" {
        if let Err(e) = projections(amount) { eprintln!("{e}"); std::process::exit(1); }
        return;
    }
    if !args.is_empty() { eprintln!("unknown helper arguments"); std::process::exit(2); }
    let limit = pool_limit().unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(2); });
    let device = match misaka_palw_tir_gpu::GpuDeviceV1::open_with_pool_limit(limit) {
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
