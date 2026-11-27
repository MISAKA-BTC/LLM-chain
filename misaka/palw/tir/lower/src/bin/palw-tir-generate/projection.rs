//! Local worker for exact i8 × i16 projection tiles offered by the common decoder.
use super::{Args, ExecutionControl};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult};
use misaka_palw_tir_exec::{
    kernels::matmul::{GpuProjectionKernel, ProjectionKernel},
    projection_process::ProjectionProcess,
};
use serde_json::{Value, json};
use std::time::Instant;

pub(super) struct DecoderProjection {
    pub process: ProjectionProcess,
    deadline: Option<Instant>,
}

impl DecoderProjection {
    pub fn open(args: &Args, control: &ExecutionControl) -> Result<Option<Self>, String> {
        let Some(path) = args.projection_helper.as_ref() else { return Ok(None) };
        let tile = args.projection_tile_bytes.ok_or("projection tile budget missing")?;
        let path = path.canonicalize().map_err(|e| format!("projection helper {}: {e}", path.display()))?;
        let process = ProjectionProcess::with_shared_pool(&path, tile, args.device_pool_bytes, args.device_pool_directory.as_deref())
            .map_err(|e| e.to_string())?;
        process.check_ready_controlled(&|| control.check().map_err(|e| TirError::new(TirErrorKind::Operand, e)))
            .map_err(|e| format!("projection helper startup: {e}"))?;
        Ok(Some(Self { process, deadline: control.deadline() }))
    }

    pub fn report(&self, args: &Args) -> Value {
        let transfers = self.process.transfers();
        json!({
            "tile_bytes": args.projection_tile_bytes,
            "shared_pool_capacity_bytes": args.device_pool_bytes,
            "host_workspace_bytes": self.process.host_workspace_bytes().ok(),
            "requests": transfers.requests, "acknowledged_dispatches": transfers.acknowledged_dispatches,
            "request_bytes": transfers.request_bytes, "reply_bytes": transfers.reply_bytes,
            "elapsed_us": transfers.elapsed_us,
            "adapter": self.process.device_info().map(|info| json!({
                "name": info.name, "backend": info.backend, "driver": info.driver, "device_type": info.device_type,
            })),
        })
    }
}

impl ProjectionKernel for DecoderProjection {
    fn project(&self, weights: &[i8], x: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
        self.process.project_before(weights, x, out, self.deadline, check)
    }
}
