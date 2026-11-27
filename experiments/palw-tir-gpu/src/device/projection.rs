//! Execute a host-resident QF1 projection tile on this adapter.
use super::GpuDevice;
use crate::{Form, Recorder};
use misaka_palw_tir::{DType, Prim, interval::Interval};
use misaka_palw_tir_exec::{
    Slice,
    plan::{Acc, NodePlan},
};

use misaka_palw_tir::{TirError, TirErrorKind, TirResult};
use misaka_palw_tir_exec::kernels::matmul::ProjectionKernel;
use std::{
    num::NonZeroUsize,
    sync::atomic::{AtomicU64, Ordering},
};

/// One adapter used by the ordinary TIR executor for exact projection dots.
/// Each submission uploads at most the specified number of weight bytes.
pub struct ProjectionProvider<'a> {
    device: &'a GpuDevice,
    weight_tile_bytes: NonZeroUsize,
    completed_tiles: AtomicU64,
}

impl<'a> ProjectionProvider<'a> {
    pub fn new(device: &'a GpuDevice, weight_tile_bytes: NonZeroUsize) -> Self {
        Self { device, weight_tile_bytes, completed_tiles: AtomicU64::new(0) }
    }

    pub fn completed_tiles(&self) -> u64 {
        self.completed_tiles.load(Ordering::Relaxed)
    }
}

impl ProjectionProvider<'_> {
    fn run(&self, weights: &[i8], activation: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>, sample: bool) -> TirResult<(u64, Option<u64>)> {
        let k = activation.len();
        let binding = self.device.limits.max_storage_buffer_binding_size as usize / 16 * 16;
        if k == 0 || out.len().checked_mul(k) != Some(weights.len()) {
            return Err(TirError::new(TirErrorKind::Shape, "invalid projection geometry"));
        }
        let rows = self.weight_tile_bytes.get().min(binding).min(u32::MAX as usize) / k;
        let rows = rows.min(binding / 8);
        if rows == 0 || k > binding / 4 {
            return Ok((0, None));
        }
        let calls = out.len().div_ceil(rows) as u64;
        let mut time_ns = None;
        for (w, dst) in weights.chunks(rows * k).zip(out.chunks_mut(rows)) {
            check()?;
            time_ns = self.device.projection_tile_sample(w, activation, dst, sample && calls == 1).map_err(|e| TirError::new(TirErrorKind::Missing, e))?;
            self.completed_tiles.fetch_add(1, Ordering::Relaxed);
        }
        Ok((calls, time_ns))
    }
}

impl ProjectionKernel for ProjectionProvider<'_> {
    fn project(&self, weights: &[i8], activation: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
        self.run(weights, activation, out, check, false).map(|(calls, _)| calls)
    }
}

impl misaka_palw_tir_exec::kernels::matmul::GpuProjectionKernel for ProjectionProvider<'_> {
    fn project_sample(&self, weights: &[i8], activation: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<(u64, Option<u64>)> {
        self.run(weights, activation, out, check, true)
    }

    fn check_ready(&self) -> Result<(), String> { self.device.check_integer_kernels() }

    fn host_workspace_bytes(&self) -> Result<u64, String> {
        // W weight bytes bound rows and K separately. Per tile: packed weights,
        // widened activation (4K), result (8 rows), upload copies and mapped
        // readback (8 rows each). Include shared-device buffers on UMA and a
        // fixed allowance for the bounded startup probes and dispatch parameters.
        (self.weight_tile_bytes.get() as u64).checked_mul(64).and_then(|n| n.checked_add(1 << 20))
            .ok_or_else(|| "wgpu projection workspace overflow".into())
    }
}

impl GpuDevice {
    /// Compute complete i8 weight rows times one i16 activation, accumulating in i64.
    /// Publish the caller's output only after the command status and readback succeed.
    pub fn projection_tile(&self, weights: &[i8], activation: &[i16], output: &mut [i64]) -> Result<(), String> {
        self.projection_tile_sample(weights, activation, output, false).map(|_| ())
    }

    /// A sampled single-dispatch tile can also return elapsed device nanoseconds.
    fn projection_tile_sample(&self, weights: &[i8], activation: &[i16], output: &mut [i64], sample: bool) -> Result<Option<u64>, String> {
        let rows = output.len();
        let k = activation.len();
        if rows == 0 || k == 0 || rows.checked_mul(k) != Some(weights.len()) || weights.len() > u32::MAX as usize {
            return Err("invalid wgpu projection tile shape".into());
        }
        // With u32-indexed input, even k products of the two signed extrema fit i64.
        let limit = self.limits.max_storage_buffer_binding_size as u64;
        for (form, count) in [(Form::P8, weights.len()), (Form::S32, k), (Form::I64, rows)] {
            if form.bytes(count) > limit {
                return Err("wgpu projection tile exceeds adapter binding size".into());
            }
        }
        let w = self.upload(Slice::I8(weights), Form::P8, &[rows, k]);
        let x = self.upload(Slice::I16(activation), Form::S32, &[k, 1]);
        let mut plan = NodePlan::for_kernel(Prim::MatMul, DType::I64, Acc::Fast64);
        plan.in_ivs = vec![Interval::of(DType::I8), Interval::of(DType::I16)];
        let mut recorder = Recorder::new(self, 1);
        if sample && self.device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            recorder.timestamp_query = Some(self.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("projection pass time"), ty: wgpu::QueryType::Timestamp, count: 2,
            }));
        }
        let result = recorder.node(&plan, &[&w, &x], &[rows, 1], 0).map_err(|e| format!("wgpu projection tile unavailable: {e:?}"))?;
        // Return status and all rows with the dispatch, in one submission.
        let output_bytes = rows as u64 * 8;
        let query = recorder.timestamp_query.take().filter(|_| recorder.dispatches == 1);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("projection result and status"),
            size: output_bytes + if query.is_some() { 24 } else { 4 },
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let status = recorder.status.clone();
        let enc = recorder.encoder();
        enc.copy_buffer_to_buffer(&result.buf, 0, &staging, 0, output_bytes);
        enc.copy_buffer_to_buffer(&status, 0, &staging, output_bytes, 4);
        if let Some(query) = &query {
            let resolved = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("projection timestamps"), size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
            });
            enc.resolve_query_set(query, 0..2, &resolved, 0);
            enc.copy_buffer_to_buffer(&resolved, 0, &staging, output_bytes + 8, 16);
        }
        let submission = self.queue.submit([recorder.enc.finish()]);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        staging.slice(..).map_async(wgpu::MapMode::Read, move |result| { let _ = tx.send(result); });
        self.device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let data = staging.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
        let (bytes, status_word) = data.split_at(output_bytes as usize);
        if status_word[..4] != [0; 4] {
            return Err("wgpu projection tile returned an arithmetic error".into());
        }
        for (dst, word) in output.iter_mut().zip(bytes.chunks_exact(8)) {
            *dst = i64::from_le_bytes(word.try_into().unwrap());
        }
        Ok(query.and_then(|_| {
            let start = u64::from_le_bytes(status_word[8..16].try_into().unwrap());
            let end = u64::from_le_bytes(status_word[16..24].try_into().unwrap());
            end.checked_sub(start).filter(|&ticks| ticks > 0).map(|ticks| (ticks as f64 * f64::from(self.queue.get_timestamp_period())).round() as u64)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_boundaries_and_signed_accumulation_match_scalar_dots() {
        let Ok(dev) = GpuDevice::new() else { return };
        for k in [1, 3, 4, 15, 16, 511, 512, 513, 4096] {
            let x: Vec<i16> = (0..k).map(|i| if i % 3 == 0 { i16::MAX } else { i16::MIN }).collect();
            let weights: Vec<i8> = (0..33 * k).map(|i| (i % 251) as i8).collect();
            let expected: Vec<i64> =
                weights.chunks_exact(k).map(|row| row.iter().zip(&x).map(|(&w, &a)| i64::from(w) * i64::from(a)).sum()).collect();
            let mut actual = vec![0; 33];
            dev.projection_tile(&weights, &x, &mut actual).unwrap();
            assert_eq!(actual, expected);
            assert!(dev.projection_tile(&weights[1..], &x, &mut actual).is_err());
            assert_eq!(actual, expected);
        }
    }
}

#[cfg(test)]
mod executor_tests {
    use super::*;
    use misaka_palw_tir::{Ref, TensorType, builder::ProgramBuilder};
    use misaka_palw_tir_exec::{NoSink, NodeValue, StepSink, TirExecutor, TirParams, TirPlan};

    #[test]
    fn ordinary_position_uses_bounded_tiles_and_can_retry_after_interruption() {
        let Ok(device) = GpuDevice::new() else { return };
        let provider = ProjectionProvider::new(&device, NonZeroUsize::new(32).unwrap());
        let mut p = ProgramBuilder::new(4, 1 << 18);
        let w = p.konst(DType::I8, &[5, 16], &(0..80).map(|i| i - 40).collect::<Vec<_>>());
        let x = p.konst(DType::I16, &[16, 1], &(0..16).map(|i| 17 - i * 2).collect::<Vec<_>>());
        let mut pre = p.block("projection", vec![]);
        let y = pre.matmul(w, x, DType::I64);
        let y = pre.cast(y, DType::I32);
        let pre = pre.finish(&[y]);
        let mut post = p.block("head", vec![TensorType::fixed(DType::I32, &[5, 1])]);
        let y = post.reshape_fixed(Ref::CarryIn(0), &[5]);
        let Ref::Node(logits) = post.commit(y) else { unreachable!() };
        let post = post.finish(&[]);
        let plan = TirPlan::compile(&p.finish(pre, vec![], post, logits)).unwrap();
        let params = TirParams::new(&plan);
        let mut cpu = TirExecutor::new(&plan, &params).unwrap();
        cpu.step(0, &mut NoSink).unwrap();

        struct Cancel<'a>(&'a ProjectionProvider<'a>);
        impl StepSink for Cancel<'_> {
            fn node(&mut self, _: &NodeValue<'_>) {}
            fn check_execution(&self) -> TirResult<()> {
                if self.0.completed_tiles() > 0 { Err(TirError::new(TirErrorKind::Operand, "cancelled")) } else { Ok(()) }
            }
        }
        let mut accelerated = TirExecutor::new(&plan, &params).unwrap();
        accelerated.set_projection_kernel(&provider);
        assert_eq!(accelerated.step(0, &mut Cancel(&provider)).unwrap_err().msg, "cancelled");
        assert_eq!((accelerated.pos(), provider.completed_tiles()), (0, 1));
        accelerated.step(0, &mut NoSink).unwrap();
        assert_eq!(provider.completed_tiles(), 4);
        assert_eq!(cpu.logits().1.to_i128s(), accelerated.logits().1.to_i128s());
    }
}
