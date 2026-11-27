//! **`palw-tir-gpu-helper` — the GPU device as a helper process for the node's cell steps (RFC-0006).**
//!
//! kaspad (`--palw-tir-shard-gpu`) spawns this binary and speaks the versioned cell wire of `misaka_palw_tir_exec::cellproc` to it over
//! its stdin and stdout: `Hello`, `Open{program, occ, params}`, `Step{..}`, state reads, `Close`. It is built in this workspace
//! (its own lock: wgpu 30), so the node's lock never sees the graphics stack. With no usable device it says so on stderr and exits, and
//! the node runs its cells on the CPU.

#![allow(warnings)]
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, amount] = args.as_slice() {
        if flag == "--projection-v1" {
            let run = || -> Result<(), Box<dyn std::error::Error>> {
                let cap = amount.parse()?;
                let dev = misaka_palw_tir_gpu::GpuDevice::new()?;
                let provider = misaka_palw_tir_gpu::device::ProjectionProvider::new(&dev, cap);
                eprintln!("projection helper: {}", dev.describe());
                misaka_palw_tir_exec::projection_process::serve(&provider, cap, &mut std::io::stdin().lock(), &mut std::io::BufWriter::new(std::io::stdout().lock()))?;
                Ok(())
            };
            if let Err(error) = run() { eprintln!("{error}"); std::process::exit(1); }
            return;
        }
    }
    if !args.is_empty() { eprintln!("unknown helper arguments"); std::process::exit(2); }
    let limit = match std::env::var("MISAKA_TIR_GPU_POOL_BYTES") {
        Ok(raw) => match raw.parse::<std::num::NonZeroU64>() {
            Ok(bytes) => Some(bytes),
            Err(_) => {
                eprintln!("MISAKA_TIR_GPU_POOL_BYTES requires a positive integer in bytes");
                std::process::exit(2);
            }
        },
        Err(std::env::VarError::NotPresent) => None,
        Err(_) => {
            eprintln!("MISAKA_TIR_GPU_POOL_BYTES is not valid UTF-8");
            std::process::exit(2);
        }
    };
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
