//! RFC-0066 prediction-position replay for an explicitly pinned, local TIR instance.
//! A committed producer location identifies a value; accepting its intended Qwen
//! semantics requires the separate lowering/instance assessment.
pub mod cost_review;
mod tir_witness;
pub use crate::exec::kv_spill::{KvSpillCapacity, KvSpillTraffic, KvSpillUsage, kv_spill_capacity, kv_spill_traffic};
mod progress;
pub(crate) mod storage;
pub use storage::{RetainedFileUsage, VolumeCapacity, check_storage, reserve_output_with_headroom, storage_capacity};
mod trace;
use super::{TirArtifactV1, memory, positive_court::greedy_index};
use crate::kernels::matmul::{GpuProjectionKernel, ProjectionKernel};
use crate::{NodeValue, Slice, StepSink, TirExecutor};
use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{self, ROLES, Readout, ReadoutBinding, Stop, VOCAB, WIDTH, WorkInput, WorkModel},
    palw_tir_attempt_v1::{PalwTirJobFactsV1, palw_tir_job_context_v1},
    palw_tir_step_v1::PalwTirStepSpaceV1,
};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult};
use progress::Progress;
pub use progress::{BodyIndexProgress, RunPhase, RunProgress, SealPaddingProgress};
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use trace::Trace;
pub use trace::{
    DEFAULT_BODY_SPOOL_BYTES, LocalTrace, RetainedOriginal, RetainedOriginalCapacity, RetainedTrace, SpoolReadTimings, TraceOpening,
    TraceRequest, TraceSpoolUsage, TraceTimings, VerifierCapacity, body_spool_bytes, input_root, recover_retained_generations,
    retained_original_capacity, retained_original_capacity_with_retry, retained_trace_file_bytes, retained_value_bytes,
    verifier_capacity, verifier_execution_quote, verifier_execution_quote_with_retry,
};

/// External values checked during a complete non-paying replay.
#[derive(Clone, Copy, Debug)]
pub struct OriginalExpectation {
    pub ticket: [u8; 32],
    pub trace_count: Option<u64>,
}

/// Cooperative local execution control. Clones cancel the same bound runs.
/// A deadline uses the caller's monotonic clock and never enters the Original.
#[derive(Clone)]
pub struct RunControl {
    inner: crate::control::ExecutionControl,
}

impl RunControl {
    pub fn new(deadline: Option<Instant>) -> Self {
        Self { inner: crate::control::ExecutionControl::new(deadline) }
    }

    pub fn cancel(&self) {
        self.inner.cancel();
    }

    fn check_execution(&self) -> TirResult<()> {
        self.check().map_err(|e| TirError::new(TirErrorKind::Operand, e))
    }

    /// Poll the caller's local cancellation and monotonic deadline.
    pub fn check(&self) -> Result<(), &'static str> {
        match self.inner.interruption() {
            Some(crate::control::Interrupted::Cancelled) => Err("QF1 execution cancelled"),
            Some(crate::control::Interrupted::Deadline) => Err("QF1 execution deadline exceeded"),
            None => Ok(()),
        }
    }
}

/// The manifest digest binds source inventory and conversion recipe. Scale
/// references are in POST_BLOCK[0..36], FINAL_NORM order in that manifest.
pub struct LocalInstance<'a> {
    artifact: &'a TirArtifactV1,
    space: Arc<PalwTirStepSpaceV1>,
    readout: Arc<ReadoutBinding>,
    facts: PalwTirJobFactsV1,
    identity: Identity,
    metadata: palw_qf1::ReadoutMetadata,
    trace_spool_bytes: Option<usize>,
    archive: Option<(std::path::PathBuf, u64)>,
    kv_spill: Option<(u64, u64)>,
    scratch_pool: Option<(std::path::PathBuf, std::num::NonZeroU64)>,
    retained_pool: Option<(std::path::PathBuf, std::num::NonZeroU64)>,
    prefill_batch: usize,
    gpu_required: bool,
    scalar_cpu: bool,
    projection: Option<&'a dyn GpuProjectionKernel>,
    control: RunControl,
    observer: Option<progress::ProgressObserver<'a>>,
    work_model: Arc<OnceLock<Result<WorkModel, String>>>,
}

struct AttemptProjection<'a> {
    kernel: &'a dyn GpuProjectionKernel,
    deadline: Option<Instant>,
}

impl ProjectionKernel for AttemptProjection<'_> {
    fn project(&self, weights: &[i8], x: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
        use crate::fused::metal;
        if !metal::projection_active() {
            return Ok(0);
        }
        match self.kernel.project_before(weights, x, out, self.deadline, check) {
            Ok(n) => {
                metal::projection_completed(n);
                Ok(n)
            }
            Err(e) => {
                check()?;
                if e.kind == TirErrorKind::Missing {
                    metal::projection_failed(metal::MetalFailure::Command);
                }
                Err(e)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Identity {
    pub descriptor: Hash64,
    pub inventory: Hash64,
    pub class: Hash64,
    pub tokenizer: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuRetry {
    pub position: u32,
    pub reason: crate::fused::metal::MetalFailure,
}

/// Monotonic elapsed times for a successful local invocation, including retries.
#[derive(Clone, Copy, Debug)]
pub struct GenerationTimings {
    /// Preflight through commitment of the first selected token; excludes artifact binding.
    pub time_to_first_token: Duration,
    /// Prefix positions actually evaluated, excluding an imported checkpoint and the first prediction.
    pub prefill_positions: u32,
    pub prefill: Duration,
    /// Time between the first and last committed token. A single decision has no decode interval.
    pub decode_after_first: Option<Duration>,
}

pub struct LocalAnswer {
    /// Input token commitment used by the execution context.
    pub prompt_token_ids_root: Hash64,
    /// Complete GPU kernel calls in successful positions and batches of this execution.
    pub gpu_kernels: u64,
    /// Completed scalar reference projection calls when requested for this execution.
    pub scalar_projection_calls: Option<u64>,
    /// Numerical probes of the selected Metal route after admission, before executing positions.
    pub metal_kernel_checks: Option<Vec<(&'static str, bool)>>,
    pub timings: GenerationTimings,
    /// KV spill file usage for this run, including any retried work.
    pub kv_spill: Option<KvSpillUsage>,
    pub tokens: Vec<u32>,
    pub stop: Stop,
    pub processed_positions: u32,
    /// Local diagnostic. Zero-based position resumed on CPU after a Metal command failure.
    pub cpu_retry: Option<CpuRetry>,
    pub z: [u8; 64],
}

// Equality is the deterministic answer previously exposed to callers. Local
// timing, GPU participation and scratch usage may differ on a matching replay.
impl PartialEq for LocalAnswer {
    fn eq(&self, other: &Self) -> bool {
        self.tokens == other.tokens
            && self.stop == other.stop
            && self.processed_positions == other.processed_positions
            && self.z == other.z
    }
}

impl Eq for LocalAnswer {}

impl<'a> LocalInstance<'a> {
    pub fn bind(artifact: &'a TirArtifactV1, manifest: Hash64, final_norm: u16, scales: &[Hash64; ROLES]) -> Result<Self, String> {
        Self::bind_inventory(artifact, manifest, final_norm, scales, false)
    }

    /// Evaluate the full portable PALWTIR1 represented by these tensor bytes.
    /// The full class commits to the ordinary inventory tree. Even when the
    /// bytes are locally held in sections, no composite root or opening is
    /// used for this numerical replay or for the signed QF1 descriptor.
    pub fn bind_full_weights(
        artifact: &'a TirArtifactV1,
        manifest: Hash64,
        final_norm: u16,
        scales: &[Hash64; ROLES],
    ) -> Result<Self, String> {
        Self::bind_inventory(artifact, manifest, final_norm, scales, true)
    }

    fn bind_inventory(
        artifact: &'a TirArtifactV1,
        manifest: Hash64,
        final_norm: u16,
        scales: &[Hash64; ROLES],
        full_weights: bool,
    ) -> Result<Self, String> {
        let class = artifact.class()?;
        let space = PalwTirStepSpaceV1::new(&class).map_err(|e| e.to_string())?;
        let readout = ReadoutBinding::from_step_space(&space, final_norm)?;
        artifact.check_weights_unmodified()?;
        let (inventory, _) = if full_weights && artifact.composite_ref().is_some() {
            artifact.tensor_section_root(0..space.program.params.len())?
        } else {
            artifact.inventory_root()?
        };
        artifact.check_weights_unmodified()?;
        let class_id = class.class_id(&inventory);
        let descriptor = readout.instance_descriptor(manifest, class_id, scales);
        let work_model = OnceLock::new();
        if full_weights || artifact.composite_ref().is_none() {
            work_model.get_or_init(|| Ok(readout.work_model(class.graph_ir_root(), inventory)));
        }
        Ok(Self {
            artifact,
            facts: PalwTirJobFactsV1::of(&class, &space.program, class_id),
            space: Arc::new(space),
            readout: Arc::new(readout),
            identity: Identity { descriptor, inventory, class: class_id, tokenizer: class.tokenizer_id },
            metadata: palw_qf1::ReadoutMetadata { manifest, final_norm, scales: *scales },
            trace_spool_bytes: None,
            archive: None,
            kv_spill: None,
            scratch_pool: None,
            retained_pool: None,
            prefill_batch: 1,
            gpu_required: false,
            scalar_cpu: false,
            projection: None,
            control: RunControl::new(None),
            observer: None,
            work_model: Arc::new(work_model),
        })
    }

    /// Require GPU participation in successful numerical work before returning an answer or sealing an Original.
    pub fn with_gpu_required(mut self, required: bool) -> Self {
        self.gpu_required = required;
        self
    }

    /// Use generic TIR operations and scalar i8 × i16 projections on CPU.
    pub fn with_scalar_cpu(mut self, enabled: bool) -> Self {
        self.scalar_cpu = enabled;
        self
    }

    /// Select an independently budgeted GPU projection implementation for this run.
    pub fn with_gpu_projection(mut self, kernel: &'a dyn GpuProjectionKernel) -> Self {
        self.projection = Some(kernel);
        self
    }

    /// Apply a shared scratch-file payload cap to each job using this instance.
    pub fn with_scratch_pool(mut self, directory: &std::path::Path, capacity: std::num::NonZeroU64) -> Self {
        self.scratch_pool = Some((directory.to_owned(), capacity));
        self
    }

    /// Charge durable Original payloads to a ledger on the generation's filesystem.
    pub fn with_retained_pool(mut self, directory: &std::path::Path, capacity: std::num::NonZeroU64) -> Self {
        self.retained_pool = Some((directory.to_owned(), capacity));
        self
    }

    /// Limit the encoded Original body. Unknown final lengths require a spool;
    /// a single-decision Original checks the cap while writing directly.
    pub fn with_trace_spool_bytes(mut self, bytes: usize) -> Result<Self, String> {
        if bytes == 0 || bytes > isize::MAX as usize {
            return Err("invalid QF1 trace spool byte budget".into());
        }
        self.trace_spool_bytes = Some(bytes);
        Ok(self)
    }

    /// Number of prompt positions to execute together with paged KV histories.
    pub fn with_prefill_batch(mut self, size: std::num::NonZeroU32) -> Self {
        self.prefill_batch = size.get() as usize;
        self
    }

    /// Keep the current occurrence's KV windows in memory and the complete history in private scratch.
    pub fn with_kv_spill(mut self, host_payload_bytes: u64, disk_bytes: u64) -> Result<Self, String> {
        if host_payload_bytes == 0 || disk_bytes == 0 {
            return Err("KV spill budgets must be positive".into());
        }
        self.kv_spill = Some((host_payload_bytes, disk_bytes));
        Ok(self)
    }

    /// Publish the Original's records and arbitrary TRACE openings in a new generation under this directory.
    pub fn with_retained_trace(mut self, parent: &std::path::Path, budget_bytes: u64) -> Result<Self, String> {
        if budget_bytes == 0 {
            return Err("retained TRACE budget must be positive".into());
        }
        recover_retained_generations(parent).map_err(|e| format!("QF1 retained generation recovery: {e}"))?;
        self.archive = Some((parent.to_owned(), budget_bytes));
        Ok(self)
    }

    /// Bind a shared cancellation handle and optional local execution deadline.
    /// Observation is cooperative between committed node values, streamed projection tiles,
    /// Fast64 CPU batches, Metal projection dispatches, KV spill pages and batches of trace records. Pending
    /// device commands and filesystem calls can outlast the deadline. The final cancellation
    /// check precedes manifest publication.
    pub fn with_run_control(mut self, control: RunControl) -> Self {
        self.control = control;
        self
    }

    /// Start a separate job on the same authenticated model and resource pools.
    /// The caller supplies its cancellation/deadline. Progress observers are job-local.
    pub fn for_job(&self, control: RunControl) -> LocalInstance<'_> {
        LocalInstance {
            artifact: self.artifact,
            space: Arc::clone(&self.space),
            readout: Arc::clone(&self.readout),
            facts: self.facts,
            identity: self.identity,
            metadata: self.metadata,
            trace_spool_bytes: self.trace_spool_bytes,
            archive: self.archive.clone(),
            kv_spill: self.kv_spill,
            scratch_pool: self.scratch_pool.clone(),
            retained_pool: self.retained_pool.clone(),
            prefill_batch: self.prefill_batch,
            gpu_required: self.gpu_required,
            scalar_cpu: self.scalar_cpu,
            projection: self.projection,
            control,
            observer: None,
            work_model: Arc::clone(&self.work_model),
        }
    }

    /// Keep an auditor's replay generation only for the lifetime of its witness construction.
    pub fn temporary_audit_job(&self) -> std::io::Result<(LocalInstance<'_>, tempfile::TempDir)> {
        let (directory, budget) = self.archive.as_ref().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "QF1 audit requires an explicit retained TRACE directory and budget")
        })?;
        let scratch = tempfile::Builder::new().prefix("qf1-audit-").tempdir_in(directory)?;
        let mut job = self.for_job(self.control.clone());
        job.archive = Some((scratch.path().to_owned(), *budget));
        Ok((job, scratch))
    }

    pub fn identity(&self) -> Identity {
        self.identity
    }

    /// Public preimage for the Court's registered-program and Readout checks.
    pub fn program_disclosure(&self) -> Result<Vec<u8>, String> {
        let layout = borsh::to_vec(&self.artifact.class()?.layout).map_err(|err| err.to_string())?;
        borsh::to_vec(&(layout, &self.metadata)).map_err(|err| err.to_string())
    }

    /// Identify the numerical QF1 computation using its actual input IDs and
    /// decode limit. Trace metadata, packaging and registration identity do
    /// not enter this digest. Callers authenticate the input before using it.
    pub fn computational_work_key(&self, prompt: &[u32], limit: u32) -> Result<Hash64, String> {
        let input = WorkInput::new(prompt, limit)?;
        self.artifact.check_weights_unmodified()?;
        let model = self.work_model.get_or_init(|| {
            // Composite registrations commit section roots. This computation
            // key uses the same ordinary inventory as a single full file.
            let (inventory, _) =
                kaspa_consensus_core::palw_tir_artifact_v1::palw_tir_inventory_root_v1(&self.space.program, self.artifact)
                    .map_err(|e| e.to_string())?;
            Ok(self.readout.work_model(self.artifact.class()?.graph_ir_root(), inventory))
        });
        self.artifact.check_weights_unmodified()?;
        let model = model.as_ref().map_err(Clone::clone)?;
        Ok(model.work_key(input))
    }

    /// Non-paying replay from an empty KV history. The context supplies the
    /// pre-registered leaf budget and this attempt's local memory attribution.
    pub fn replay(&self, prompt: &[u32], limit: u32, max_leaves: u64, job: Hash64, seed: [u8; 32]) -> Result<LocalAnswer, String> {
        self.tracked(job, seed, |p| self.drive(prompt, limit, max_leaves, p, None, None, None))
    }

    pub fn replay_trace(
        &self,
        prompt: &[u32],
        limit: u32,
        max_leaves: u64,
        job: Hash64,
        seed: [u8; 32],
        request: TraceRequest,
    ) -> Result<LocalTrace, String> {
        self.replay_trace_with_ticket(prompt, limit, max_leaves, job, seed, request, None)
    }

    /// Compare an independently supplied Original ticket before reporting a ready result.
    pub fn replay_trace_with_ticket(
        &self,
        prompt: &[u32],
        limit: u32,
        max_leaves: u64,
        job: Hash64,
        seed: [u8; 32],
        request: TraceRequest,
        expected_ticket: Option<[u8; 32]>,
    ) -> Result<LocalTrace, String> {
        self.replay_trace_with_original(
            prompt,
            limit,
            max_leaves,
            job,
            seed,
            request,
            expected_ticket.map(|ticket| OriginalExpectation { ticket, trace_count: None }),
        )
    }

    /// Check the supplied count during preflight and the Ticket after TRACE sealing.
    pub fn replay_trace_with_original(
        &self,
        prompt: &[u32],
        limit: u32,
        max_leaves: u64,
        job: Hash64,
        seed: [u8; 32],
        request: TraceRequest,
        expected: Option<OriginalExpectation>,
    ) -> Result<LocalTrace, String> {
        self.tracked(job, seed, |p| {
            let mut trace = Trace::begin(self, prompt, limit, max_leaves, seed, request)?;
            if let Some(count) = expected.and_then(|e| e.trace_count) {
                trace.check_original_count(count)?;
            }
            let answer = self.drive(prompt, limit, max_leaves, p, Some(&mut trace), None, None)?;
            let result = trace.finish(answer, p)?;
            p.state.host_reserved_bytes = 0;
            if let Some(original) = expected {
                p.record(RunPhase::CompareOriginal);
                self.control.check()?;
                if result.ticket != original.ticket {
                    return Err("complete replay differs from external Original ticket".into());
                }
            }
            Ok(result)
        })
    }

    /// Independently replay the attestation. A wrong declared length changes
    /// only the trace geometry and never the registered numerical limit.
    pub fn replay_attestation_trace(
        &self,
        prompt: &[u32],
        limit: u32,
        max_leaves: u64,
        job: Hash64,
        seed: [u8; 32],
        context_digest: Hash64,
        declared: u32,
    ) -> Result<LocalTrace, String> {
        let request = TraceRequest { context_digest, answer_len: declared, open: None };
        let first = self.tracked(job, seed, |p| {
            let mut trace = Trace::begin(self, prompt, limit, max_leaves, seed, request)?;
            let answer = self.drive(prompt, limit, max_leaves, p, Some(&mut trace), None, Some(declared))?;
            if answer.tokens.len() == declared as usize {
                return trace.finish(answer, p).map(Ok);
            }
            Ok(Err(answer))
        })?;
        let answer = match first {
            Ok(trace) => return Ok(trace),
            Err(answer) => answer,
        };
        let actual = u32::try_from(answer.tokens.len()).map_err(|_| "QF1 answer length")?;
        let replay = self.replay_trace(prompt, limit, max_leaves, job, seed, TraceRequest { answer_len: actual, ..request })?;
        if answer != replay.answer || answer.prompt_token_ids_root != replay.answer.prompt_token_ids_root {
            return Err("QF1 numerical replay changed while rebuilding trace".into());
        }
        Ok(replay)
    }

    /// Construct the Original with one numerical execution. Stop fixes the
    /// final tree geometry; no prior answer or predicted length is required.
    pub fn produce_trace(
        &self,
        prompt: &[u32],
        limit: u32,
        max_leaves: u64,
        job: Hash64,
        seed: [u8; 32],
        context_digest: Hash64,
        open: Option<u64>,
    ) -> Result<LocalTrace, String> {
        let request = TraceRequest { context_digest, answer_len: limit, open };
        self.tracked(job, seed, |p| {
            let mut trace = Trace::original(self, prompt, limit, max_leaves, seed, request)?;
            let answer = self.drive(prompt, limit, max_leaves, p, Some(&mut trace), None, None)?;
            trace.finish(answer, p)
        })
    }

    fn drive(
        &self,
        prompt: &[u32],
        limit: u32,
        max_leaves: u64,
        progress: &mut Progress<'_>,
        mut trace: Option<&mut Trace>,
        verified_prefix: Option<&misaka_palw_tir::RunState>,
        length_hint: Option<u32>,
    ) -> Result<LocalAnswer, String> {
        self.control.check()?;
        let device = crate::fused::metal::AttemptDevice::enter(self.projection.is_some());
        if self.scalar_cpu && (self.gpu_required || device.can_retry() || self.projection.is_some()) {
            return Err("QF1 scalar reference execution requires the CPU backend".into());
        }
        if self.gpu_required && !device.can_retry() {
            return Err("QF1 requires a GPU for this run".into());
        }
        self.artifact.check_weights_unmodified()?;
        let len = u32::try_from(prompt.len()).map_err(|_| "QF1 input length")?;
        palw_qf1::check_capacity(len, limit)?;
        if prompt.iter().any(|&id| id >= VOCAB) {
            return Err("QF1 input ID out of range".into());
        }
        let mut ctx = palw_tir_job_context_v1(&self.facts, (len, limit));
        ctx.job_id = progress.state.job;
        ctx.execution_seed = progress.state.attempt;
        ctx.prompt_token_ids_hash =
            kaspa_consensus_core::palw_prompt_ids_v1::prompt_token_ids_root_v1(prompt).map_err(|e| e.to_string())?;
        self.space.leaf_count_capped(&ctx, max_leaves).map_err(|e| e.to_string())?;
        let plan = self.artifact.plan();
        let streamed = self
            .artifact
            .weight_store()
            .filter(|store| self.artifact.composite_ref().is_none() && store.policy().projection_cache_limit().is_some());
        let resident_need = || match streamed {
            Some(store) => memory::qf1_resident_kv_streamed_executor_storage_need(&self.space, plan, &ctx, &store.arithmetic()),
            None => memory::tir_executor_storage_need_v1(&self.space, plan, &ctx),
        };
        let need = match (self.kv_spill, verified_prefix) {
            (Some(_), None) => match streamed {
                Some(store) => memory::qf1_streamed_executor_storage_need(&self.space, plan, &ctx, &store.arithmetic())?,
                None => memory::qf1_spilled_executor_storage_need(&self.space, plan, &ctx)?,
            },
            (Some(_), Some(_)) => {
                // The imported checkpoint is materialized during migration to the private KV file.
                let kv = kv_spill_capacity(plan, len + limit - 1).map_err(|e| e.to_string())?;
                resident_need()?.checked_add(kv.host_payload_bytes).ok_or("QF1 checkpoint import reservation overflow")?
            }
            (None, _) => resident_need()?,
        };
        if self.prefill_batch > 1 && self.kv_spill.is_none() {
            return Err("batched prefill requires paged KV histories".into());
        }
        let batch = self.prefill_batch.min(prompt.len().saturating_sub(1)).max(1);
        let quote = match trace.as_deref() {
            Some(t) => execution_reservation(
                need.checked_add(trace_prefill_quote(&self.space, plan, len, batch)?).ok_or("QF1 batch quote overflow")?,
                limit,
                Some(t.buffer_reservation(device.can_retry())),
            )?,
            None => replay_execution_quote(plan, need, limit, batch)?,
        };
        let extra = self.projection.map(|p| p.host_workspace_bytes()).transpose()?.unwrap_or(0);
        let quote = quote.checked_add(extra).ok_or("QF1 GPU projection workspace overflow")?;
        progress.state.host_quote_bytes = quote;
        let lease = memory::reserve_v1(&memory::memory_reserver_v1(), "tir-qf1-local", self.identity.class, &ctx, quote)?;
        if lease.is_some() {
            progress.state.host_reserved_bytes = quote;
        }
        let (spool, retained) = trace.as_deref().map_or((0, None), Trace::file_reservations);
        let kv_disk = if let Some((host, disk)) = self.kv_spill {
            let capacity = kv_spill_capacity(plan, len + limit - 1).map_err(|e| e.to_string())?;
            capacity.check_budget(host, disk).map_err(|e| e.to_string())?;
            capacity.disk_bytes
        } else {
            0
        };
        let scratch_bytes = spool.checked_add(kv_disk).ok_or("QF1 scratch volume size overflow")?;
        storage::check_storage(scratch_bytes, retained)?;
        let mut scratch_lease = self
            .scratch_pool
            .as_ref()
            .filter(|_| scratch_bytes > 0)
            .map(|(dir, capacity)| storage::reserve_disk(dir, storage::SCRATCH_POOL, *capacity, scratch_bytes, &self.control))
            .transpose()
            .map_err(|e| format!("QF1 scratch reservation: {e}"))?;
        // A producer's spool belongs to Trace and can outlive the numerical executor on any return.
        if let Some(trace) = trace.as_deref_mut() {
            trace.scratch_lease = scratch_lease.take();
            if let Some((directory, capacity)) = &self.retained_pool {
                trace.reserve_retained(directory, *capacity, &self.control)?;
            }
        }
        self.control.check()?;
        let attempt_projection = self.projection.map(|kernel| AttemptProjection { kernel, deadline: self.control.inner.deadline() });
        let scalar = crate::kernels::matmul::ScalarProjection::default();
        let mut exec = TirExecutor::new(plan, self.artifact.params()).map_err(|e| e.to_string())?;
        // The typed executor only fuses regions preserving every committed output.
        // An observer that needs internal nodes still selects the unfused route.
        if self.scalar_cpu {
            exec.set_projection_kernel(&scalar);
        } else {
            exec.set_fused(true);
        }
        let (&last, prefix) = prompt.split_last().ok_or("QF1 empty input")?;
        // Only the offline paired replay supplies this state. Its prefix values
        // have already been entered into each original's independent trace.
        if let Some(state) = verified_prefix {
            exec.import_state(state).map_err(|e| e.to_string())?;
        }
        progress.state.position_committed = exec.pos();
        // Drop the worker guard on every return before releasing the execution lease.
        #[cfg(all(feature = "metal", target_os = "macos"))]
        let mut registration_marker = 0;
        #[cfg(all(feature = "metal", target_os = "macos"))]
        let weight_registration = crate::fused::metal::RegistrationJob::enter(&mut registration_marker);
        let projection_job = self.projection.and_then(|p| p.job_guard());
        let metal_kernel_checks = if let Some(provider) = &attempt_projection {
            match provider.kernel.check_ready_controlled(&|| self.control.check_execution()) {
                Ok(()) => exec.set_projection_kernel(provider),
                Err(e) if self.gpu_required || e.kind != TirErrorKind::Missing => return Err(e.msg),
                Err(_) => {
                    use crate::fused::metal;
                    metal::projection_failed(metal::MetalFailure::Unavailable);
                    let reason = device.resume_cpu().expect("failed projection startup");
                    progress.state.cpu_retry = Some(CpuRetry { position: exec.pos(), reason });
                    progress.record(RunPhase::RetryCpu);
                }
            }
            None
        } else if device.can_retry() {
            match crate::fused::metal::qf1_kernel_checks() {
                Ok(checks) => Some(checks),
                Err(error) if self.gpu_required => return Err(error),
                Err(error) => {
                    let reason = device.resume_cpu().ok_or(error)?;
                    progress.state.cpu_retry = Some(CpuRetry { position: exec.pos(), reason });
                    progress.record(RunPhase::RetryCpu);
                    None
                }
            }
        } else {
            None
        };
        if self.gpu_required
            && self.projection.is_none()
            && !metal_kernel_checks.as_ref().is_some_and(|checks| checks.iter().any(|(_, passed)| *passed))
        {
            return Err("QF1 required GPU has no usable kernel under the selected budget".into());
        }
        self.control.check()?;
        if let Some(trace) = trace.as_deref_mut() {
            trace.open_spool(prompt)?;
            progress.observe_spool(trace);
        }
        let pager = self
            .kv_spill
            .map(|(host, disk)| {
                crate::exec::kv_spill::KvSpill::open(&mut exec, len + limit - 1, host, disk, &|| self.control.check_execution())
            })
            .transpose();
        self.control.check()?;
        let mut pager = pager.map_err(|e| e.to_string())?;
        progress.state.kv_spill = pager.as_ref().map(|p| p.usage);
        let mut token = last;
        let prefill_start = Instant::now();
        let prefill_positions = (len - 1).checked_sub(exec.pos()).ok_or("QF1 checkpoint beyond prefill")?;
        if prefill_positions > 0 {
            progress.record(RunPhase::Prefill);
        }
        for ids in prefix.get(exec.pos() as usize..).ok_or("QF1 checkpoint beyond prefill")?.chunks(batch) {
            if ids.len() > 1
                && let Some(pager) = &mut pager
            {
                let check = || self.control.check_execution();
                let mut records =
                    trace.as_ref().map(|_| trace::prefill::PrefillRecords::new(&self.space, exec.pos(), ids.len())).transpose()?;
                let result = device.measure(|| match &mut records {
                    Some(stage) => pager.prefill_observed(&mut exec, ids, &check, &mut |pos, v| {
                        stage.observe(pos, v, &self.control).map_err(|s| TirError::new(TirErrorKind::Operand, s))
                    }),
                    None => pager.prefill_batch(&mut exec, ids, &check),
                });
                progress.state.kv_spill = Some(pager.usage);
                if result.is_ok() {
                    if let (Some(records), Some(t)) = (records, trace.as_deref_mut()) {
                        records.publish(t)?;
                        progress.observe_spool(t);
                    }
                    progress.state.position_committed = exec.pos();
                    progress.record(RunPhase::Prefill);
                    continue;
                }
                // The pager restored the batch's committed start. Replay in
                // canonical position order to preserve the first semantic failure.
                self.control.check()?;
                if let Some(reason) = device.resume_cpu() {
                    progress.state.cpu_retry = Some(CpuRetry { position: exec.pos(), reason });
                    progress.record(RunPhase::RetryCpu);
                }
            }
            for &id in ids {
                trace::step(&mut exec, pager.as_mut(), id, None, trace.as_deref_mut(), &device, &self.control, progress)?;
                progress.state.position_committed = exec.pos();
                if let Some(t) = trace.as_deref() {
                    progress.observe_spool(t);
                }
                progress.record(RunPhase::Prefill);
            }
        }
        let prefill = prefill_start.elapsed();
        progress.record(RunPhase::Decision);
        let mut sink = Prediction {
            argmax: self.readout.argmax(),
            selected: None,
            producers: self.readout.producers(),
            next: 0,
            rows: std::array::from_fn(|_| Vec::with_capacity(WIDTH)),
        };
        let mut readout = if trace.is_some() { Readout::default() } else { Readout::digest_only() };
        let mut tokens = Vec::with_capacity(limit as usize);
        let mut first_commit = None;
        let (first_commit, last_commit) = loop {
            trace::step(&mut exec, pager.as_mut(), token, Some(&mut sink), trace.as_deref_mut(), &device, &self.control, progress)?;
            if sink.next != ROLES {
                return Err("QF1 incomplete producer sequence".into());
            }
            readout.step(&std::array::from_fn(|role| sink.rows[role].as_slice()))?;
            let (shape, data) = exec.logits();
            if shape != [VOCAB as usize] {
                return Err("QF1 logits width".into());
            }
            token = match data {
                Slice::I8(v) => greedy_index(v),
                Slice::I16(v) => greedy_index(v),
                Slice::I32(v) => greedy_index(v),
                _ => return Err("QF1 logits storage".into()),
            }
            .ok_or("QF1 empty logits")? as u32;
            if sink.selected != Some(token) {
                return Err("QF1 committed TopK differs from greedy selection".into());
            }
            if let Some(trace) = trace.as_mut() {
                let max = i32::try_from(data.get(token as usize)).map_err(|_| "QF1 winning logit outside i32")?;
                trace.decision(tokens.len() as u32, exec.pos() - 1, token, max, self.readout.argmax().1)?;
            }
            tokens.push(token);
            let committed = Instant::now();
            let first = *first_commit.get_or_insert(committed);
            progress.state.output_tokens_committed = tokens.len() as u32;
            progress.state.position_committed = exec.pos();
            if let Some(t) = trace.as_deref() {
                progress.observe_spool(t);
            }
            progress.record(RunPhase::Decision);
            let stopped = palw_qf1::is_eos(token) || tokens.len() == limit as usize;
            if length_hint.is_some_and(|hint| (tokens.len() == hint as usize) != stopped) {
                trace = None;
            }
            if stopped {
                break (first, committed);
            }
        };
        let gpu_kernels = device.completed_kernels();
        if self.gpu_required && gpu_kernels == 0 {
            return Err("QF1 required GPU completed no kernel in a committed position".into());
        }
        progress.record(RunPhase::StopReadout);
        // All projection replies are complete. Body indexing and sealing only need the CPU.
        drop(projection_job);
        #[cfg(all(feature = "metal", target_os = "macos"))]
        drop(weight_registration);
        let stop = palw_qf1::stop_reason(len, &tokens, limit)?;
        let (z, chunks) = readout.finish(len, &tokens, limit)?;
        let answer = LocalAnswer {
            prompt_token_ids_root: ctx.prompt_token_ids_hash,
            gpu_kernels,
            scalar_projection_calls: self.scalar_cpu.then(|| scalar.completed_calls()),
            metal_kernel_checks,
            timings: GenerationTimings {
                time_to_first_token: first_commit.duration_since(progress.started),
                prefill_positions,
                prefill,
                decode_after_first: (tokens.len() > 1).then(|| last_commit.duration_since(first_commit)),
            },
            kv_spill: pager.map(|p| p.usage),
            tokens,
            stop,
            processed_positions: exec.pos(),
            cpu_retry: progress.state.cpu_retry,
            z,
        };
        if let Some(trace) = trace {
            trace.resolve_length(self, answer.tokens.len() as u32, max_leaves, progress)?;
            trace.end(&answer, &chunks)?;
            trace.seal_lease = lease;
        }
        self.artifact.check_weights_unmodified()?;
        self.control.check()?;
        Ok(answer)
    }
}

/// Additional host reservation for causal carry buffers and position-ordered trace records.
pub fn trace_prefill_quote(space: &PalwTirStepSpaceV1, plan: &crate::TirPlan, prompt: u32, batch: usize) -> Result<u64, String> {
    if batch <= 1 {
        return Ok(0);
    }
    trace::prefill::record_quote(space, prompt, batch)?
        .checked_add(crate::exec::kv_spill::prefill_carry_quote(plan, batch)?)
        .ok_or_else(|| "QF1 trace batch quote overflow".into())
}

/// Local replay working bytes after accounting for the effective prefill batch.
pub fn replay_execution_quote(plan: &crate::TirPlan, need: u64, limit: u32, batch: usize) -> Result<u64, String> {
    if batch == 0 {
        return Err("prefill batch size must be positive".into());
    }
    let extra = if batch > 1 { crate::exec::kv_spill::prefill_carry_quote(plan, batch)? } else { 0 };
    execution_reservation(need, limit, None)?.checked_add(extra).ok_or_else(|| "QF1 prefill reservation overflow".into())
}

fn execution_reservation(need: u64, limit: u32, trace_buffers: Option<u64>) -> Result<u64, String> {
    // One position of i16 rows + chunk records (including Vec growth),
    // compression scratch, and the canonical token result.
    let row_bytes = (2 * ROLES * WIDTH) as u64;
    let chunks = if trace_buffers.is_some() { u64::from(palw_qf1::readout_chunks::record_count(limit)?) } else { 0 };
    let extra = row_bytes
        + 32768
        + u64::from(limit) * size_of::<u32>() as u64
        + 2 * chunks * size_of::<palw_qf1::readout_chunks::HashChunk>() as u64;
    need.checked_add(extra).and_then(|n| n.checked_add(trace_buffers.unwrap_or(0))).ok_or_else(|| "QF1 memory quote overflow".into())
}

struct Prediction<'a> {
    argmax: (u8, u16),
    selected: Option<u32>,
    producers: &'a [(u8, u16); ROLES],
    next: usize,
    rows: [Vec<i16>; ROLES],
}
impl StepSink for Prediction<'_> {
    fn node(&mut self, v: &NodeValue<'_>) {
        if v.layer.is_none() && (v.block, v.node) == self.argmax && v.data.len() == 1 {
            self.selected = u32::try_from(v.data.get(0)).ok();
        }
        let role = v.layer.map(usize::from).unwrap_or(ROLES - 1);
        if role != self.next || self.producers[role] != (v.block, v.node) {
            return;
        }
        let row = &mut self.rows[role];
        row.clear();
        match v.data {
            Slice::I8(values) => row.extend(values.iter().copied().map(i16::from)),
            Slice::I16(values) => row.extend_from_slice(values),
            _ => return,
        }
        self.next += 1;
    }
}

#[cfg(all(test, feature = "metal", target_os = "macos"))]
#[path = "qf1/retry_tests.rs"]
mod retry_tests;

#[cfg(test)]
#[path = "../../tests/common/qf1_prediction_artifact.rs"]
mod prediction_fixture;

#[cfg(test)]
mod control_tests {
    use super::*;

    #[test]
    fn controlled_artifact_open_preserves_identity_and_accepts_a_fresh_job_after_cancellation() {
        use crate::node::TirResidencyPolicyV1;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controlled.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let expected = TirArtifactV1::open(&path).unwrap().inventory_root().unwrap();
        for policy in [TirResidencyPolicyV1::PageCache, TirResidencyPolicyV1::StreamedBytes(64 << 20)] {
            let stopped = RunControl::new(None);
            stopped.cancel();
            assert_eq!(
                TirArtifactV1::open_authenticated_with_control(&path, policy, &stopped).err().unwrap(),
                "QF1 execution cancelled"
            );
            let artifact = TirArtifactV1::open_authenticated_with_control(&path, policy, &RunControl::new(None)).unwrap();
            assert_eq!(artifact.inventory_root().unwrap(), expected);
        }
    }

    #[test]
    fn model_open_reports_logical_bytes_for_each_placement_and_can_cancel_from_progress() {
        use crate::node::TirResidencyPolicyV1::{Bytes, PageCache, StreamedBytes};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("progress.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let container = misaka_palw_tir_artifact::PalwTirContainerV1::open(&path).unwrap();
        let payload: u64 = container.header.tensors.iter().map(|t| t.bytes).sum();
        let reference = TirArtifactV1::open(&path).unwrap().inventory_root().unwrap();
        for policy in [PageCache, Bytes(64 << 20), StreamedBytes(64 << 20)] {
            let control = RunControl::new(None);
            let mut events = Vec::new();
            let artifact = TirArtifactV1::open_authenticated_with_progress(&path, policy, &control, &mut |seen, total| {
                assert_eq!(total, payload);
                events.push(seen);
            })
            .unwrap();
            assert_eq!(events.first(), Some(&0));
            assert_eq!(events.last(), Some(&payload));
            assert!(events.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(artifact.inventory_root().unwrap(), reference);
            let stopped = TirArtifactV1::open_authenticated_with_progress(&path, policy, &control, &mut |seen, _| {
                if seen > 0 {
                    control.cancel();
                }
            });
            assert!(stopped.err().unwrap().contains("QF1 execution cancelled"));
        }
    }

    #[test]
    fn moving_weights_after_header_read_preserves_the_opened_inventory() {
        use crate::node::TirResidencyPolicyV1::{Bytes, PageCache, StreamedBytes};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.palwtir");
        let moved = dir.path().join("original.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let expected = TirArtifactV1::open(&path).unwrap().inventory_root().unwrap();
        for policy in [PageCache, Bytes(64 << 20), StreamedBytes(64 << 20)] {
            // The first control check precedes header parsing; the next enters placement.
            let checks = std::sync::atomic::AtomicUsize::new(0);
            let opened = TirArtifactV1::open_authenticated_with_rules(
                &path,
                policy,
                Default::default(),
                &|| {
                    if checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                        std::fs::rename(&path, &moved).map_err(|e| e.to_string())?;
                        std::fs::write(&path, b"replacement").map_err(|e| e.to_string())?;
                    }
                    Ok(())
                },
                &mut |_, _| {},
            )
            .unwrap();
            assert!(moved.exists());
            opened.check_weights_unmodified().unwrap();
            assert_eq!(opened.inventory_root().unwrap(), expected);
            assert!(TirArtifactV1::open(&path).is_err());
            std::fs::rename(&moved, &path).unwrap();
        }
    }

    #[test]
    fn borrowed_inventory_checks_control_inside_one_tensor_and_preserves_split_rows() {
        use crate::node::residency::{InstanceBytes, authenticate_instance};
        use kaspa_consensus_core::palw_artifact::artifact_leaf_parts_v1;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controlled.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let mut program = TirArtifactV1::open(&path).unwrap().plan().program.clone();
        let param = &mut program.params[0];
        param.dtype = misaka_palw_tir::DType::I8;
        param.shape = vec![1500, 3000];
        let bytes: Vec<u8> = (0..4_500_000).map(|i| (i % 251) as u8).collect();
        let control = RunControl::new(None);
        let mut hashed = Vec::new();
        let mut observed = 0;
        let result = authenticate_instance(
            &program,
            0,
            None,
            InstanceBytes::Borrowed(&bytes),
            &|| control.check().map_err(str::to_owned),
            &mut |leaf| hashed.push(leaf),
            &mut |_, chunk| {
                observed += chunk.len();
                control.cancel();
            },
        );
        assert_eq!(result.unwrap_err(), "QF1 execution cancelled");
        assert_eq!(observed, 4 << 20);
        let expected: Vec<_> = bytes
            .chunks_exact(3000)
            .enumerate()
            .map(|(i, row)| artifact_leaf_parts_v1(&program.params[0].name, None, (i * 3000) as u32, row))
            .collect();
        assert_eq!(hashed, expected[..observed / 3000]);
        hashed.clear();
        authenticate_instance(
            &program,
            0,
            None,
            InstanceBytes::Borrowed(&bytes),
            &|| Ok(()),
            &mut |leaf| hashed.push(leaf),
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(hashed, expected);
    }

    #[test]
    fn selected_projection_counts_only_committed_calls_and_retries_original() {
        use std::sync::atomic::AtomicUsize;
        struct Provider {
            calls: AtomicUsize,
            fail_at: usize,
        }
        impl ProjectionKernel for Provider {
            fn project(&self, w: &[i8], x: &[i16], out: &mut [i64], _: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
                if self.calls.fetch_add(1, Ordering::SeqCst) == self.fail_at {
                    return Err(TirError::new(TirErrorKind::Missing, "test device lost"));
                }
                for (dst, row) in out.iter_mut().zip(w.chunks_exact(x.len())) {
                    *dst = row.iter().zip(x).map(|(&a, &b)| i64::from(a) * i64::from(b)).sum();
                }
                Ok(3)
            }
        }
        impl GpuProjectionKernel for Provider {
            fn check_ready(&self) -> Result<(), String> {
                Ok(())
            }
            fn host_workspace_bytes(&self) -> Result<u64, String> {
                Ok(4096)
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prediction.palwtir");
        let norm = prediction_fixture::write(&path, true, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let caps = kv_spill_capacity(artifact.plan(), 4).unwrap();
        let bind = || {
            LocalInstance::bind(&artifact, id, norm, &[id; ROLES])
                .unwrap()
                .with_kv_spill(caps.host_payload_bytes, caps.disk_bytes)
                .unwrap()
        };
        let run = |local: &LocalInstance<'_>| local.produce_trace(&[9, 2], 3, 400000, id, [3; 32], id, Some(1));
        let baseline = run(&bind()).unwrap();
        let reference = bind().with_scalar_cpu(true);
        let scalar = run(&reference.for_job(RunControl::new(None))).unwrap();
        assert_eq!(baseline.answer.scalar_projection_calls, None);
        assert!(scalar.answer.scalar_projection_calls.unwrap() > 0);
        assert_eq!(scalar.answer.gpu_kernels, 0);
        assert_eq!(scalar.answer.z, baseline.answer.z);
        assert_eq!(scalar.roots, baseline.roots);
        assert_eq!(scalar.ticket, baseline.ticket);
        for fail_at in [0, 1, usize::MAX] {
            let provider = Provider { calls: AtomicUsize::new(0), fail_at };
            let local = bind().with_gpu_projection(&provider).with_gpu_required(true);
            let result = run(&local);
            if fail_at == 0 {
                assert_eq!(result.err().as_deref(), Some("QF1 required GPU completed no kernel in a committed position"));
                continue;
            }
            let actual = result.unwrap();
            assert_eq!(actual.answer.gpu_kernels, if fail_at == 1 { 3 } else { 6 });
            assert_eq!(actual.answer.cpu_retry.map(|r| r.position), (fail_at == 1).then_some(2));
            assert_eq!(actual.answer.tokens, baseline.answer.tokens);
            assert_eq!(actual.answer.z, baseline.answer.z);
            assert_eq!(actual.roots, baseline.roots);
            assert_eq!(actual.ticket, baseline.ticket);
            provider.calls.store(0, Ordering::SeqCst);
            let verifier = TraceRequest { context_digest: id, answer_len: baseline.answer.tokens.len() as u32, open: Some(1) };
            let replay = local.replay_trace_with_ticket(&[9, 2], 3, 400000, id, [3; 32], verifier, Some(baseline.ticket)).unwrap();
            assert_eq!(replay.roots, baseline.roots);
            assert_eq!(replay.answer.cpu_retry, actual.answer.cpu_retry);
            assert_eq!(replay.answer.gpu_kernels, actual.answer.gpu_kernels);
        }
    }

    #[test]
    fn gathered_rows_yield_to_composite_placements_and_preserve_duplicate_order() {
        use crate::{
            Buf,
            node::{TirResidencyPolicyV1, TirWeightStoreV1, residency::TirStoreOpenV1},
            rows::TirRowSourceV1,
            tiers::TirTierRulesV1,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rows.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let container = misaka_palw_tir_artifact::PalwTirContainerV1::open(&path).unwrap();
        let budget = 8 << 20;
        let policy = TirResidencyPolicyV1::StreamedBytes(budget);
        let TirStoreOpenV1::Resident(store) =
            TirWeightStoreV1::open(&container, policy, TirTierRulesV1 { pin_below_bytes: 0 }).unwrap()
        else {
            panic!("expected streamed store")
        };
        let gather = || {
            let mut out = Buf::I16(Vec::new());
            store.gather_rows(0, None, &[7, 9, 7], &mut out).unwrap();
            assert_eq!(out.slice().to_i128s(), [-10000, 3, -10000]);
        };
        gather();
        assert!(store.stats().gathered_cache_charge_bytes >= 4);
        gather();
        assert_eq!((store.stats().gathered_bytes, store.stats().gathered_cache_hit_bytes), (4, 4));
        let arithmetic = store.arithmetic();
        let spare = arithmetic.routed_capacity(budget) - arithmetic.routed_bytes;
        let lease = store.reserve_composite(spare).unwrap();
        assert_eq!(store.stats().gathered_cache_charge_bytes, 0);
        gather();
        assert_eq!((store.stats().gathered_bytes, store.stats().gathered_cache_charge_bytes), (8, 0));
        drop(lease);
        gather();
        gather();
        assert_eq!((store.stats().gathered_bytes, store.stats().gathered_cache_hit_bytes), (12, 8));
        assert!(store.gather_rows(0, None, &[VOCAB], &mut Buf::I16(Vec::new())).is_err());
    }

    #[test]
    fn hybrid_projection_prefixes_match_canonical_rows_within_one_budget() {
        use crate::{
            node::{TirResidencyPolicyV1, TirWeightStoreV1},
            rows::TirRowSourceV1,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hybrid.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let container = misaka_palw_tir_artifact::PalwTirContainerV1::open(&path).unwrap();
        let floor = TirWeightStoreV1::streamed_weight_quote(&container, 8 << 20, Default::default()).unwrap().floor_bytes;
        let expected: Vec<_> = (0..8 * WIDTH).map(|i| u8::from(i / WIDTH == i % WIDTH)).collect();
        let mut reference = None;
        for (budget, limit, cached) in
            [(floor, u64::MAX, 0), (8 << 20, 1, 0), (8 << 20, 3 * WIDTH as u64 + 1, 3 * WIDTH), (8 << 20, u64::MAX, 8 * WIDTH)]
        {
            let policy = TirResidencyPolicyV1::HybridBytes { budget_bytes: budget, cache_bytes: limit };
            let artifact = TirArtifactV1::open_with_residency(&path, policy).unwrap();
            let store = artifact.weight_store().unwrap();
            let quote = TirWeightStoreV1::hybrid_weight_quote(&container, budget, limit, Default::default()).unwrap();
            assert_eq!(store.arithmetic(), quote);
            assert_eq!(quote.projection_cache_bytes, cached as u64);
            assert!(quote.projection_tile_bytes + quote.pinned_bytes + quote.projection_cache_bytes + quote.in_flight_bytes <= budget);
            assert_eq!(*reference.get_or_insert(store.root()), store.root());
            let before = store.stats();
            let mut got = Vec::new();
            assert!(
                store
                    .visit_projection(2, None, &mut |bytes| {
                        got.extend_from_slice(bytes);
                        Ok(())
                    })
                    .unwrap()
            );
            assert_eq!(got, expected);
            let after = store.stats();
            assert_eq!(after.projection_served_from_cache_bytes, cached as u64);
            assert_eq!(after.bytes_read - before.bytes_read, (expected.len() - cached) as u64);
        }
    }

    #[test]
    fn mandatory_composite_pins_fit_before_projection_tiles_and_cached_rows() {
        use crate::node::{TirResidencyPolicyV1, TirWeightStoreV1};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parent.palwtir");
        prediction_fixture::write(&path, true, true, [8; 64]);
        let file = misaka_palw_tir_artifact::PalwTirContainerV1::open(&path).unwrap();
        let policy = |budget_bytes| TirResidencyPolicyV1::CompositeBytes { budget_bytes, cache_bytes: u64::MAX, adapter_bytes: 256 };
        let roomy = TirWeightStoreV1::projection_weight_quote(&file, policy(8 << 20), Default::default()).unwrap();
        let floor = roomy.floor_bytes;
        assert!(TirWeightStoreV1::projection_weight_quote(&file, policy(floor - 1), Default::default()).is_err());
        for budget in [floor, floor + roomy.projection_tile_bytes + WIDTH as u64] {
            let parent = TirArtifactV1::open_with_residency(&path, policy(budget)).unwrap();
            let store = parent.weight_store().unwrap();
            let _lease = store.reserve_composite(256).unwrap().unwrap();
            assert_eq!(store.stats().floor_bytes, floor);
            if budget == floor {
                assert_eq!(store.stats().projection_cache_bytes, 0);
                assert!(store.reserve_composite(1).is_err());
            } else {
                assert!(store.stats().projection_cache_bytes > 0);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn standalone_budget_follows_shared_weight_store_and_mapping() {
        const CHILD: &str = "MISAKA_TEST_TIR_PLACEMENT_BUDGET";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "node::qf1::control_tests::standalone_budget_follows_shared_weight_store_and_mapping"])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let budget = std::num::NonZeroU64::new(8 << 20).unwrap();
        let pool = memory::ProcessMemoryBudget::install(budget).unwrap();
        assert!(memory::ProcessMemoryBudget::install(budget).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.palwtir");
        prediction_fixture::write(&path, false, true, [8; 64]);
        let policy = crate::node::TirResidencyPolicyV1::StreamedBytes(budget.get());
        let artifact = TirArtifactV1::open_with_residency(&path, policy).unwrap();
        let shared = artifact.weight_store().unwrap().clone();
        drop(artifact);
        assert_eq!(pool.usage().reserved_bytes, budget.get());
        assert!(TirArtifactV1::open(&path).err().unwrap().contains("tir-weight-placement"));
        drop(shared);
        assert_eq!(pool.usage().reserved_bytes, 0);
        let mapped = TirArtifactV1::open(&path).unwrap();
        assert_eq!(pool.usage().reserved_bytes, path.metadata().unwrap().len());
        drop(mapped);
        assert_eq!(pool.usage().reserved_bytes, 0);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn scratch_pool_charges_kv_and_unretained_spool_together_until_seal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.palwtir");
        let norm = prediction_fixture::write(&path, false, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let bind = || LocalInstance::bind(&artifact, id, norm, &[id; ROLES]).unwrap();
        let kv = kv_spill_capacity(artifact.plan(), 4).unwrap();
        let instance = bind();
        let plan = retained_original_capacity(&instance.space, 2, 3, 0).unwrap();
        assert!(kv.disk_bytes > 0 && plan.unretained_spool_file_bytes > 0);
        let total = std::num::NonZeroU64::new(kv.disk_bytes + plan.unretained_spool_file_bytes).unwrap();
        let instance = instance
            .with_kv_spill(kv.host_payload_bytes, kv.disk_bytes)
            .unwrap()
            .with_trace_spool_bytes(plan.body_bytes as usize)
            .unwrap()
            .with_scratch_pool(dir.path(), total);
        let control = RunControl::new(None);
        let other = storage::reserve_disk(dir.path(), storage::SCRATCH_POOL, total, 1, &control).unwrap();
        let run = || instance.produce_trace(&[9, 2], 3, 400000, id, [3; 32], id, None);
        assert!(run().err().unwrap().contains("shared TIR scratch pool requested"));
        drop(other);
        let observed = std::sync::atomic::AtomicBool::new(false);
        let instance = instance.with_progress_observer(|s, _| {
            if s.phase == RunPhase::MerkleSeal && !observed.swap(true, Ordering::Relaxed) {
                assert!(storage::reserve_disk(dir.path(), storage::SCRATCH_POOL, total, 1, &control).is_err());
            }
        });
        let result = instance.produce_trace(&[9, 2], 3, 400000, id, [3; 32], id, None).unwrap();
        assert!(observed.load(Ordering::Relaxed));
        assert_eq!(result.answer.stop, Stop::Eos);
        let _full = storage::reserve_disk(dir.path(), storage::SCRATCH_POOL, total, total.get(), &control).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn retained_capacity_covers_early_eos_and_matches_runtime_host_quote() {
        let models = tempfile::tempdir().unwrap();
        let generations = tempfile::tempdir().unwrap();
        let path = models.path().join("fixture.palwtir");
        let norm = prediction_fixture::write(&path, false, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let prompt = [9, 2];
        let limit = 3;
        let host_observed = std::sync::Mutex::new(0);
        let seal_observed = std::sync::Mutex::new(None);
        let instance = LocalInstance::bind(&artifact, id, norm, &[id; ROLES]).unwrap();
        let class = artifact.class().unwrap();
        let facts = PalwTirJobFactsV1::of(&class, &instance.space.program, instance.identity.class);
        let ctx = palw_tir_job_context_v1(&facts, (prompt.len() as u32, limit));
        let kv = kv_spill_capacity(artifact.plan(), 4).unwrap();
        let working = memory::qf1_spilled_executor_storage_need(&instance.space, artifact.plan(), &ctx).unwrap();
        let plan = retained_original_capacity(&instance.space, prompt.len() as u32, limit, working).unwrap();
        let cpu = retained_original_capacity_with_retry(&instance.space, 2, limit, working, false).unwrap();
        let gpu = retained_original_capacity_with_retry(&instance.space, 2, limit, working, true).unwrap();
        let rollback = 4096 + 320 * (u64::from(plan.trace_leaves.next_power_of_two().ilog2()) + 1);
        assert_eq!(gpu.execution_host_bytes - cpu.execution_host_bytes, rollback);
        assert_eq!(gpu.unretained_execution_host_bytes - cpu.unretained_execution_host_bytes, rollback);
        let verifier_at_limit = |retry| verifier_execution_quote_with_retry(&instance.space, 2, limit, limit, working, retry).unwrap();
        assert_eq!(verifier_at_limit(true) - verifier_at_limit(false), rollback);
        let instance = instance
            .with_kv_spill(kv.host_payload_bytes, kv.disk_bytes)
            .unwrap()
            .with_retained_pool(models.path(), plan.retained_original_bytes.try_into().unwrap())
            .with_retained_trace(generations.path(), plan.retained_original_bytes)
            .unwrap()
            .with_trace_spool_bytes(plan.body_bytes as usize)
            .unwrap()
            .with_progress_observer(|s, _| {
                *host_observed.lock().unwrap() = s.host_quote_bytes;
                if s.phase == RunPhase::MerkleSeal {
                    *seal_observed.lock().unwrap() = s.seal_padding;
                }
            });
        let run = instance.produce_trace(&prompt, limit, 400000, id, [3; 32], id, None).unwrap();
        let padding = run.roots[3].count().next_power_of_two() - run.roots[3].count();
        assert_eq!(*seal_observed.lock().unwrap(), Some(SealPaddingProgress { leaves_hashed: padding, leaves_total: padding }));
        assert_eq!(*host_observed.lock().unwrap(), plan.execution_host_bytes);
        assert!(run.timings.body_replay.is_some() && run.timings.publish.is_some());
        let spool = run.spool.unwrap();
        assert_eq!(spool.reserved_bytes, plan.body_bytes);
        assert!(spool.shares_retained_records);
        assert_eq!(spool.allocated_file_bytes, Some(0));
        assert_eq!(plan.spool_file_bytes, 0);
        assert_eq!(plan.unretained_spool_file_bytes, plan.body_bytes);
        assert_eq!(run.answer.stop, Stop::Eos);
        assert_eq!(run.answer.timings.prefill_positions, 1);
        assert!(run.answer.timings.time_to_first_token >= run.answer.timings.prefill);
        assert_eq!(run.answer.timings.decode_after_first.is_some(), run.answer.tokens.len() > 1);
        assert!(run.roots[3].count() < plan.trace_leaves);
        let count = run.answer.tokens.len() as u32;
        let verifier = verifier_execution_quote(&instance.space, 2, limit, count, working).unwrap();
        let shape = verifier_capacity(&instance.space, 2, limit, count, working, false).unwrap();
        assert_eq!(shape.trace_leaves, run.roots[3].count());
        assert_eq!(shape.trace_leaves, shape.body_tiles + u64::from(count) + u64::from(shape.readout_chunks) + 3);
        assert!(count < limit && verifier < plan.execution_host_bytes);
        assert!(verifier_execution_quote(&instance.space, 2, limit, 0, working).is_err());
        assert!(verifier_execution_quote(&instance.space, 2, limit, limit + 1, working).is_err());
        let request = TraceRequest { context_digest: id, answer_len: count, open: Some(1) };
        let checked = instance.replay_trace_with_ticket(&prompt, limit, 400000, id, [3; 32], request, Some(run.ticket)).unwrap();
        assert_eq!(checked.roots, run.roots);
        assert_eq!(*host_observed.lock().unwrap(), verifier);
        use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation;
        let material = RetainedOriginal::open(run.retained_generation.as_ref().unwrap(), run.roots[3], run.ticket).unwrap();
        assert_eq!(material.token_ids(palw_qf1::TreeKind::Input).unwrap(), prompt);
        assert_eq!(material.token_ids(palw_qf1::TreeKind::Answer).unwrap(), run.answer.tokens);
        assert!(material.token_ids(palw_qf1::TreeKind::Readout).is_err());
        let stop_wire = material.terminal_disclosure(Qf1TerminalRelation::Stop).unwrap();
        let [answer, stop] = material.stop_openings().unwrap();
        assert_eq!(&stop_wire[..4], answer.record);
        assert_eq!(&stop_wire[4..22], stop.record);
        let expected_paths: Vec<_> = answer.siblings.into_iter().chain(stop.siblings).flatten().collect();
        assert_eq!(stop_wire[22..], expected_paths);
        assert_eq!(material.check_terminal(limit).unwrap(), [palw_qf1::terminal::TerminalOutcome::ChallengeNotEstablished; 2]);
        use std::os::unix::fs::MetadataExt;
        let generation = run.retained_generation.unwrap();
        let charge = generation.join(storage::RETAINED_LEASE);
        assert_eq!(std::fs::read(charge).unwrap(), plan.retained_original_bytes.to_le_bytes());
        let metas = std::fs::read_dir(&generation)
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| e.file_name() != storage::RETAINED_LEASE)
            .map(|e| e.metadata().unwrap())
            .collect::<Vec<_>>();
        let actual: u64 = metas.iter().map(|m| m.len()).sum();
        let allocated: u64 = metas.iter().map(|m| m.blocks() * 512).sum();
        let reported = run.retained_files.unwrap();
        assert_eq!(reported.logical_bytes, actual);
        assert_eq!(reported.allocated_bytes, Some(allocated));
        assert!(actual < plan.retained_original_bytes);
        assert!(
            instance.produce_trace(&prompt, limit, 400000, id, [3; 32], id, None).err().unwrap().contains("retained pool requested")
        );
        assert_eq!(recover_retained_generations(generations.path()).unwrap(), 0);
        std::fs::remove_dir_all(generation).unwrap();
        let next = instance.produce_trace(&prompt, limit, 400000, id, [3; 32], id, None).unwrap();
        assert_eq!(next.ticket, run.ticket);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn altered_retained_body_fails_checksum_before_publication() {
        use std::os::unix::fs::FileExt;
        let models = tempfile::tempdir().unwrap();
        let archive = tempfile::tempdir().unwrap();
        let path = models.path().join("fixture.palwtir");
        let norm = prediction_fixture::write(&path, false, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let run = LocalInstance::bind(&artifact, id, norm, &[id; ROLES])
            .unwrap()
            .with_retained_trace(archive.path(), 128 << 20)
            .unwrap()
            .with_progress_observer(|p, reason| {
                if p.phase == RunPhase::TraceRecords && reason.is_none() {
                    let generation = archive.path().read_dir().unwrap().next().unwrap().unwrap().path();
                    let records = std::fs::File::options().read(true).write(true).open(generation.join("records")).unwrap();
                    let mut byte = [0];
                    records.read_exact_at(&mut byte, 8).unwrap();
                    records.write_all_at(&[byte[0] ^ 1], 8).unwrap();
                }
            })
            .produce_trace(&[9, 2], 3, 400000, id, [3; 32], id, None);
        assert_eq!(run.err().as_deref(), Some("QF1 body spool checksum mismatch"));
        assert_eq!(archive.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn batched_original_matches_serial_across_sliding_windows_and_short_final_batch() {
        let models = tempfile::tempdir().unwrap();
        let path = models.path().join("history.palwtir");
        let norm = prediction_fixture::write_schedule(&path, false, true, [8; 64], false);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let prompt = [9, 2, 5, 8, 1, 3, 4];
        let kv = kv_spill_capacity(artifact.plan(), prompt.len() as u32).unwrap();
        let bind = |batch| {
            LocalInstance::bind(&artifact, id, norm, &[id; ROLES])
                .unwrap()
                .with_kv_spill(kv.host_payload_bytes, kv.disk_bytes)
                .unwrap()
                .with_prefill_batch(std::num::NonZeroU32::new(batch).unwrap())
        };
        let produce = |batch| bind(batch).produce_trace(&prompt, 1, 400000, id, [3; 32], id, Some(4)).unwrap();
        let capped = bind(4).with_trace_spool_bytes(1).unwrap();
        let error = capped.produce_trace(&prompt, 1, 400000, id, [3; 32], id, None).err().unwrap();
        assert!(error.contains("body spool reservation"));
        let serial = produce(1);
        let batched = produce(4);
        assert_eq!(batched.kv_spill.unwrap().batched_positions, 6);
        assert_eq!(batched.answer.timings.prefill_positions, 6);
        assert!(batched.answer.timings.decode_after_first.is_none());
        assert_eq!(batched.roots, serial.roots);
        assert_eq!(batched.ticket, serial.ticket);
        let opening = serial.opening.unwrap();
        let staged = batched.opening.unwrap();
        assert_eq!(staged.record, opening.record);
        assert_eq!(staged.siblings, opening.siblings);
        let request = TraceRequest { context_digest: id, answer_len: 1, open: Some(4) };
        let scalar = bind(4)
            .with_scalar_cpu(true)
            .replay_trace_with_ticket(&prompt, 1, 400000, id, [3; 32], request, Some(serial.ticket))
            .unwrap();
        assert_eq!(scalar.roots, serial.roots);
        assert_eq!(scalar.kv_spill.unwrap().batched_positions, 6);
        let replay = bind(4).replay_trace_with_ticket(&prompt, 1, 400000, id, [3; 32], request, Some(serial.ticket)).unwrap();
        assert!(serial.spool.is_none() && serial.timings.body_replay.is_none() && serial.timings.publish.is_none());
        assert!(replay.timings.body_replay.is_none() && replay.timings.publish.is_none());
        assert_eq!(replay.roots, serial.roots);
        assert_eq!(replay.kv_spill.unwrap().batched_positions, 6);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn replay_rejects_changed_ticket_or_count_without_publishing_an_original() {
        let dir = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.palwtir");
        let norm = prediction_fixture::write(&path, false, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let prompt = [9, 2];
        let model = LocalInstance::bind(&artifact, id, norm, &[id; ROLES]).unwrap();
        let original = model.produce_trace(&prompt, 1, 400000, id, [3; 32], id, None).unwrap();
        let verifier = model.for_job(RunControl::new(None)).with_retained_trace(staging.path(), 128 << 20).unwrap();
        let request = TraceRequest { context_digest: id, answer_len: 1, open: None };
        let replay = |ticket, count| verifier.replay_trace_with_original(
            &prompt, 1, 400000, id, [3; 32], request, Some(OriginalExpectation { ticket, trace_count: Some(count) }),
        );
        let count = original.roots[3].count();
        let mut changed = original.ticket;
        changed[31] ^= 1;
        assert!(replay(original.ticket, count + 1).err().unwrap().contains("TRACE count"));
        assert_eq!(replay(changed, count).err().as_deref(), Some("complete replay differs from external Original ticket"));
        let verified = replay(original.ticket, count).unwrap();
        assert_eq!(verified.roots, original.roots);
        assert!(verified.retained_generation.is_none());
        assert_eq!(staging.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn interrupted_generation_has_no_sealed_original() {
        let dir = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.palwtir");
        let norm = prediction_fixture::write(&path, false, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let model = LocalInstance::bind(&artifact, id, norm, &[id; ROLES]).unwrap();
        let expired = model.for_job(RunControl::new(Some(Instant::now())));
        assert_eq!(expired.replay(&[9, 2], 3, 400000, id, [3; 32]).err().as_deref(), Some("QF1 execution deadline exceeded"));

        let control = RunControl::new(None);
        let events = std::sync::Mutex::new(Vec::new());
        let instance = model.for_job(control.clone()).with_retained_trace(staging.path(), 128 << 20).unwrap().with_progress_observer(
            |p, reason| {
                events.lock().unwrap().push((*p, reason.map(ToOwned::to_owned)));
                if p.phase == RunPhase::Publish && reason.is_none() {
                    assert_eq!(staging.path().read_dir().unwrap().count(), 1);
                    std::thread::scope(|scope| scope.spawn(|| control.cancel()).join().unwrap());
                }
            },
        );
        let result = instance.produce_trace(&[9, 2], 3, 400000, id, [3; 32], id, Some(1));
        let events = events.lock().unwrap();
        let (p, reason) = events.last().unwrap();
        assert_eq!(p.phase, RunPhase::Publish);
        assert!(p.root_sealed && !p.material_durable);
        assert_eq!(p.position_committed, 3);
        assert_eq!(p.output_tokens_committed, 2);
        assert_eq!(reason.as_deref(), Some("QF1 execution cancelled"));
        assert!(!events.iter().any(|(p, _)| p.phase == RunPhase::ResultReady));
        assert_eq!(result.err().as_deref(), Some("QF1 execution cancelled"));
        assert_eq!(staging.path().read_dir().unwrap().count(), 0);
        drop(events);
        let next = model.for_job(RunControl::new(None));
        let prompt = [2, 9];
        let job = Hash64::from_u64_word(6);
        let original = next.produce_trace(&prompt, 1, 400000, job, [4; 32], id, None).unwrap();
        let independent = LocalInstance::bind(&artifact, id, norm, &[id; ROLES]).unwrap();
        let request = TraceRequest { context_digest: id, answer_len: 1, open: None };
        let replay = independent.replay_trace_with_ticket(&prompt, 1, 400000, job, [4; 32], request, Some(original.ticket)).unwrap();
        assert_eq!(original.roots, replay.roots);
        assert_eq!(original.answer.tokens, replay.answer.tokens);
        assert!(original.retained_generation.is_none());
    }
}
