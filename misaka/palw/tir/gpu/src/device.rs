//! **The device: one wgpu adapter that can hold PALW-TIR values exactly, or none.**
//!
//! A device is admitted only if it offers `SHADER_INT64` — native `i64`/`u64` in WGSL (Metal
//! MSL ≥ 2.3 on an Apple3+/Metal3 GPU, `shaderInt64` on Vulkan). Without it an exact accumulator
//! would need a 64-bit emulation in every kernel; with it the hot loops stay 32-bit and only the
//! chunk combines, the narrowing chains and the transcendentals touch 64-bit words. A host whose
//! adapter lacks the feature has no TIR device and runs the CPU executor, which is always correct:
//! the backend is an accelerator, never a requirement.
//!
//! A bounded cache reuses pipelines by WGSL source and operand count (a kernel
//! is specialised per operand forms and per primitive attributes, see [`crate::wgsl`]).

use std::collections::HashMap;

mod pipeline_cache;
mod projection;
pub use projection::ProjectionProvider;
use pipeline_cache::PipelineCache;
use std::sync::{Arc, Mutex};

/// Why no TIR device is available (the caller runs the CPU executor instead).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    /// No adapter at all (no Metal/Vulkan device, or a headless host).
    NoAdapter(String),
    /// The adapter lacks `SHADER_INT64`: it cannot hold an exact 64-bit accumulator natively.
    NoInt64(String),
    /// A mandatory startup kernel cannot run within the reported compute limits.
    ComputeLimit(String),
    /// The adapter refused the device request.
    Request(String),
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceError::NoAdapter(m) => write!(f, "no GPU adapter: {m}"),
            DeviceError::NoInt64(m) => write!(f, "the adapter has no SHADER_INT64: {m}"),
            DeviceError::ComputeLimit(m) => write!(f, "insufficient GPU compute limits: {m}"),
            DeviceError::Request(m) => write!(f, "the device request failed: {m}"),
        }
    }
}

impl std::error::Error for DeviceError {}

/// A TIR device: the wgpu device and queue, the adapter's description and limits, and the
/// pipelines compiled so far.
pub struct GpuDevice {
    pub(crate) adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    pub limits: wgpu::Limits,
    pipelines: Mutex<PipelineCache>,
    layouts: Mutex<HashMap<usize, Arc<wgpu::BindGroupLayout>>>,
}

/// The integer startup probes use a 256-lane pointwise pass, a 64-entry
/// argmax workgroup array, and two operands plus params, output and status.
fn check_compute_limits(limits: &wgpu::Limits) -> Result<(), DeviceError> {
    for (name, available, required) in [
        ("max_compute_invocations_per_workgroup", u64::from(limits.max_compute_invocations_per_workgroup), 256),
        ("max_compute_workgroup_size_x", u64::from(limits.max_compute_workgroup_size_x), 256),
        ("max_compute_workgroup_storage_size", u64::from(limits.max_compute_workgroup_storage_size), 256),
        ("max_storage_buffers_per_shader_stage", u64::from(limits.max_storage_buffers_per_shader_stage), 5),
        ("max_bindings_per_bind_group", u64::from(limits.max_bindings_per_bind_group), 5),
        ("max_storage_buffer_binding_size", limits.max_storage_buffer_binding_size, 4096),
        ("max_buffer_size", limits.max_buffer_size, 4096),
    ] {
        if available < required {
            return Err(DeviceError::ComputeLimit(format!("{name} is {available}, requires {required}")));
        }
    }
    Ok(())
}

impl GpuDevice {
    pub(crate) fn storage_binding_limit(&self) -> u64 {
        self.limits.max_storage_buffer_binding_size.min(self.limits.max_buffer_size)
    }

    /// The high-performance adapter, if it is a TIR device.
    pub fn new() -> Result<Self, DeviceError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| DeviceError::NoAdapter(e.to_string()))?;
        let info = adapter.get_info();
        if !adapter.features().contains(wgpu::Features::SHADER_INT64) {
            return Err(DeviceError::NoInt64(format!("{} ({:?})", info.name, info.backend)));
        }
        // Every limit the adapter has: the kernels size their buffers and dispatches against them.
        let limits = adapter.limits();
        check_compute_limits(&limits)?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("palw-tir-gpu"),
            required_features: wgpu::Features::SHADER_INT64 | (adapter.features() & wgpu::Features::TIMESTAMP_QUERY),
            required_limits: limits.clone(),
            experimental_features: Default::default(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: Default::default(),
        }))
        .map_err(|e| DeviceError::Request(e.to_string()))?;
        Ok(GpuDevice { adapter, device, queue, info, limits, pipelines: Mutex::new(PipelineCache::new(128, 4 << 20)), layouts: Mutex::new(HashMap::new()) })
    }

    /// Exercise the same elementwise pipeline and status/readback path as a cell
    /// before a worker advertises readiness. Includes wide signed division and
    /// inputs on either side of the integer exponential range reduction.
    pub fn check_integer_kernels(&self) -> Result<(), String> {
        use crate::{DevTensor, Form, Recorder, wgsl::EwOp};
        use misaka_palw_tir::{DType, Rounding, arith};
        use misaka_palw_tir_exec::{elem::Slice, layout::Layout};

        let x = [i64::MIN, -(1i64 << 48) - 1, -11_629_081, -11_629_080, -3, 3, i64::MAX];
        let d = [1i64 << 32, (1i64 << 34) + 3, 7, 2, 2, 2, i64::MAX - 1];
        let shape = [x.len()];
        let a = self.upload(Slice::I64(&x), Form::I64, &shape);
        let b = self.upload(Slice::I64(&d), Form::I64, &shape);
        let args = [(&a, a.layout), (&b, b.layout)];
        let output = DevTensor {
            buf: self.alloc(Form::I64, x.len()), form: Form::I64, dtype: DType::I64, layout: Layout::contiguous(&shape),
        };
        let divided = std::array::from_fn(|i| arith::div_round(x[i].into(), d[i].into(), Rounding::HalfAwayFromZero).unwrap());
        for (op, operands, expected) in [
            (EwOp::Div(2), &args[..], divided),
            (EwOp::IntExp, &args[..1], x.map(|n| arith::int_exp(n.into()))),
        ] {
            let mut command = Recorder::new(self, 1);
            command.ew(op, &shape, (&output.buf, output.form, &output.layout), operands, &[], &[], None, false, 0)
                .map_err(|error| format!("wgpu {op:?} startup check unavailable: {error:?}"))?;
            if command.finish()[0] != 0 || self.download(&output).to_i128s() != expected {
                return Err(format!("wgpu {op:?} startup check failed on {}", self.describe()));
            }
        }
        // The higher-index maximum is encountered by an earlier lane. The
        // cross-lane reduction must still return the lowest vocabulary index.
        let mut logits = [i32::MIN; 130];
        logits[63] = i32::MAX;
        logits[128] = i32::MAX;
        let scores = self.upload(Slice::I32(&logits), Form::S32, &[logits.len()]);
        let mut command = Recorder::new(self, 1);
        let winner = command.argmax_contiguous(&scores, 0, &[1], false)
            .map_err(|error| format!("wgpu argmax startup check unavailable: {error:?}"))?;
        if command.finish()[0] != 0 || self.download(&winner).to_i128s() != [63] {
            return Err(format!("wgpu argmax startup check failed on {}", self.describe()));
        }
        // Both signed extrema and a dot product exceeding the i32 accumulator.
        let x = [i16::MIN; 1024];
        let mut w = [i8::MIN; 2048];
        w[1024..].fill(i8::MAX);
        let mut projections = [0; 2];
        self.projection_tile(&w, &x, &mut projections)?;
        if projections != [4_294_967_296, -4_261_412_864] {
            return Err(format!("wgpu projection startup check failed on {}", self.describe()));
        }
        Ok(())
    }

    /// One line naming the device (benchmarks, test logs).
    pub fn describe(&self) -> String {
        format!("{} ({:?}, {:?})", self.info.name, self.info.backend, self.info.device_type)
    }

    /// The bind group layout of a kernel with `n_ops` operands: `0` the parameter words (read),
    /// `1` the output and `2` the status words (read-write), then the operands (read). Explicit, so
    /// that a kernel may declare a binding it does not touch (a `fail` it never calls).
    pub fn layout(&self, n_ops: usize) -> Arc<wgpu::BindGroupLayout> {
        let mut layouts = self.layouts.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(layouts.entry(n_ops).or_insert_with(|| {
            let entry = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let mut entries = vec![entry(0, true), entry(1, false), entry(2, false)];
            entries.extend((0..n_ops).map(|k| entry(3 + k as u32, true)));
            Arc::new(
                self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("palw-tir-gpu kernel"),
                    entries: &entries,
                }),
            )
        }))
    }

    /// The compute pipeline of a WGSL source (entry point `main`) with `n_ops` operands, compiled on
    /// first use.
    ///
    /// A source that fails to compile is a defect of this crate, not of the program being run, so
    /// it panics with the compiler's message: every source this crate generates is compiled by the
    /// conformance suite.
    pub fn pipeline(&self, src: &str, n_ops: usize) -> Arc<wgpu::ComputePipeline> {
        // Serialize misses so concurrent recorders cannot compile duplicate
        // pipelines or multiply the transient compiler working set.
        let mut cache = self.pipelines.lock().unwrap_or_else(|p| p.into_inner());
        cache.get_or_compile(src, n_ops, || self.compile_pipeline(src, n_ops))
    }

    fn compile_pipeline(&self, src: &str, n_ops: usize) -> Arc<wgpu::ComputePipeline> {
        let layout = self.layout(n_ops);
        let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("palw-tir-gpu kernel"),
            bind_group_layouts: &[Some(&*layout)],
            immediate_size: 0,
        });
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("palw-tir-gpu kernel"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        Arc::new(self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("palw-tir-gpu kernel"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        }))
    }

    /// Pipelines compiled so far.
    pub fn pipeline_count(&self) -> usize {
        self.pipelines.lock().unwrap_or_else(|p| p.into_inner()).compilations
    }

    /// Block until every submitted command has finished.
    pub fn wait(&self) {
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("the device answers a poll");
    }
}


#[cfg(test)]
mod limit_tests {
    use super::*;

    #[test]
    fn startup_checks_mandatory_kernel_limits_before_requesting_a_device() {
        let baseline = wgpu::Limits::default();
        assert!(check_compute_limits(&baseline).is_ok());
        for (limits, name) in [
            (wgpu::Limits { max_compute_workgroup_size_x: 255, ..baseline.clone() }, "max_compute_workgroup_size_x"),
            (wgpu::Limits { max_compute_invocations_per_workgroup: 255, ..baseline.clone() }, "max_compute_invocations_per_workgroup"),
            (wgpu::Limits { max_storage_buffers_per_shader_stage: 4, ..baseline.clone() }, "max_storage_buffers_per_shader_stage"),
            (wgpu::Limits { max_storage_buffer_binding_size: 4095, ..baseline.clone() }, "max_storage_buffer_binding_size"),
            (wgpu::Limits { max_buffer_size: 4095, ..baseline.clone() }, "max_buffer_size"),
        ] {
            assert!(check_compute_limits(&limits).unwrap_err().to_string().contains(name));
        }
    }
}
