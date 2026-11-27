//! Execute a host-resident QF1 projection tile on this adapter.
use super::GpuDevice;
use crate::{DevTensor, Form, Recorder};
use misaka_palw_tir::{DType, Prim, interval::Interval};
use misaka_palw_tir_exec::{
    Slice,
    plan::{Acc, NodePlan},
};

use misaka_palw_tir::{TirError, TirErrorKind, TirResult};
use misaka_palw_tir_exec::kernels::matmul::ProjectionKernel;
use std::{
    num::NonZeroUsize,
    sync::{Mutex, atomic::{AtomicU64, Ordering}},
};

#[derive(Default)]
struct ProjectionActivation {
    state: Mutex<ActivationState>,
}

#[derive(Default)]
struct ActivationState {
    users: usize,
    resident: Option<(Box<[i16]>, DevTensor)>,
}

struct ActivationGuard<'a>(&'a ProjectionActivation);

impl Drop for ActivationGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.users -= 1;
        if state.users == 0 { state.resident = None; }
    }
}

impl ProjectionActivation {
    fn guard(&self) -> ActivationGuard<'_> {
        self.state.lock().unwrap().users += 1;
        ActivationGuard(self)
    }

    fn upload(&self, device: &GpuDevice, values: &[i16]) -> DevTensor {
        let mut state = self.state.lock().unwrap();
        let slot = &mut state.resident;
        if let Some((stored, tensor)) = slot.as_ref() && stored.as_ref() == values {
            return tensor.clone();
        }
        // Release our prior references before allocating the replacement. Each
        // in-flight command keeps its own handle until its readback fence.
        *slot = None;
        let tensor = device.upload(Slice::I16(values), Form::S32, &[values.len(), 1]);
        *slot = Some((values.into(), tensor.clone()));
        tensor
    }
}

/// One adapter used by the ordinary TIR executor for exact projection dots.
/// Each submission uploads at most the specified number of weight bytes.
pub struct ProjectionProvider<'a> {
    device: &'a GpuDevice,
    weight_tile_bytes: NonZeroUsize,
    completed_tiles: AtomicU64,
    activation: ProjectionActivation,
}

impl<'a> ProjectionProvider<'a> {
    pub fn new(device: &'a GpuDevice, weight_tile_bytes: NonZeroUsize) -> Self {
        Self { device, weight_tile_bytes, completed_tiles: AtomicU64::new(0), activation: ProjectionActivation::default() }
    }

    pub fn completed_tiles(&self) -> u64 {
        self.completed_tiles.load(Ordering::Relaxed)
    }
}

impl ProjectionProvider<'_> {
    fn run(&self, weights: &[i8], activation: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>, sample: bool) -> TirResult<(u64, Option<u64>)> {
        let k = activation.len();
        let limits = &self.device.limits;
        let binding = usize::try_from(limits.max_storage_buffer_binding_size.min(limits.max_buffer_size))
            .unwrap_or(usize::MAX) / 16 * 16;
        if k == 0 || out.len().checked_mul(k) != Some(weights.len()) {
            return Err(TirError::new(TirErrorKind::Shape, "invalid projection geometry"));
        }
        let rows = self.weight_tile_bytes.get().min(binding).min(u32::MAX as usize) / k;
        // The readback also carries status, alignment padding and optional timestamps.
        let staging_rows = usize::try_from(limits.max_buffer_size.saturating_sub(24) / 8).unwrap_or(usize::MAX);
        let rows = rows.min(binding / 8).min(staging_rows);
        if rows == 0 || k > binding / 4 {
            return Ok((0, None));
        }
        let calls = out.len().div_ceil(rows) as u64;
        let _activation_guard = self.activation.guard();
        let mut time_ns = None;
        for (w, dst) in weights.chunks(rows * k).zip(out.chunks_mut(rows)) {
            check()?;
            time_ns = self.device
                .projection_tile_sample(w, activation, dst, sample && calls == 1, Some(&self.activation))
                .map_err(|e| TirError::new(TirErrorKind::Missing, e))?;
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
    fn job_guard(&self) -> Option<Box<dyn Send + '_>> { Some(Box::new(self.activation.guard())) }

    fn project_sample(&self, weights: &[i8], activation: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<(u64, Option<u64>)> {
        self.run(weights, activation, out, check, true)
    }

    fn check_ready(&self) -> Result<(), String> { self.device.check_integer_kernels() }

    fn host_workspace_bytes(&self) -> Result<u64, String> {
        // W weight bytes bound rows and K separately. Per tile: packed weights,
        // widened activation (4K), result (8 rows), upload copies and mapped
        // readback (8 rows each). Include shared-device buffers on UMA and a
        // fixed allowance for the bounded startup probes and dispatch parameters.
        misaka_palw_tir_exec::projection_process::worker_workspace_bytes(self.weight_tile_bytes).map_err(|e| e.to_string())
    }
}

impl GpuDevice {
    /// Compute complete i8 weight rows times one i16 activation, accumulating in i64.
    /// Publish the caller's output only after the command status and readback succeed.
    pub fn projection_tile(&self, weights: &[i8], activation: &[i16], output: &mut [i64]) -> Result<(), String> {
        self.projection_tile_sample(weights, activation, output, false, None).map(|_| ())
    }

    /// A sampled single-dispatch tile can also return elapsed device nanoseconds.
    fn projection_tile_sample(&self, weights: &[i8], activation: &[i16], output: &mut [i64], sample: bool, cache: Option<&ProjectionActivation>) -> Result<Option<u64>, String> {
        let rows = output.len();
        let k = activation.len();
        if rows == 0 || k == 0 || rows.checked_mul(k) != Some(weights.len()) || weights.len() > u32::MAX as usize {
            return Err("invalid wgpu projection tile shape".into());
        }
        // With u32-indexed input, even k products of the two signed extrema fit i64.
        if rows as u64 * 8 + if sample { 24 } else { 4 } > self.limits.max_buffer_size {
            return Err("wgpu projection readback exceeds adapter buffer size".into());
        }
        let limit = self.limits.max_storage_buffer_binding_size.min(self.limits.max_buffer_size);
        for (form, count) in [(Form::P8, weights.len()), (Form::S32, k), (Form::I64, rows)] {
            if form.bytes(count) > limit {
                return Err("wgpu projection tile exceeds adapter binding size".into());
            }
        }
        let w = self.upload(Slice::I8(weights), Form::P8, &[rows, k]);
        let x = match cache {
            Some(cache) => cache.upload(self, activation),
            None => self.upload(Slice::I16(activation), Form::S32, &[k, 1]),
        };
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
    fn activation_reuse_compares_values_and_preserves_signed_results() {
        let Ok(dev) = GpuDevice::new() else { return };
        let provider = ProjectionProvider::new(&dev, NonZeroUsize::new(4).unwrap());
        let guard = provider.activation.guard();
        let mut values = [i16::MIN, i16::MAX, -3, 2];
        let weights = [1i8, -2, 3, -4];
        let mut out = [0i64];
        let project = |x: &[i16], out: &mut [i64]| {
            provider.project(&weights, x, out, &|| Ok(())).unwrap();
            assert_eq!(out[0], weights.iter().zip(x).map(|(&w,&a)| i64::from(w)*i64::from(a)).sum::<i64>());
            provider.activation.state.lock().unwrap().resident.as_ref().unwrap().1.buf.clone()
        };
        let first = project(&values, &mut out);
        let other_owner = values.to_vec();
        assert!(std::sync::Arc::ptr_eq(&first, &project(&other_owner, &mut out)));
        values[3] = -12;
        assert!(!std::sync::Arc::ptr_eq(&first, &project(&values, &mut out)));
        drop(guard);
        assert!(provider.activation.state.lock().unwrap().resident.is_none());
    }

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
