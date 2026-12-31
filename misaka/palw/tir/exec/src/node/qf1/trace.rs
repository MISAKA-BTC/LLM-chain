//! RFC-0066 logical records from the TIR executor. Each leaf binds the final
//! count. Replay can stream directly with the signed answer length; a producer
//! can buffer canonical records until numerical execution determines Stop.
mod archive;
pub(super) mod prefill;
mod spool;
use super::{LocalAnswer, LocalInstance};
use crate::{NodeValue, StepSink, TirExecutor};
pub use archive::{RetainedOriginal, RetainedTrace, recover_retained_generations, retained_trace_file_bytes, retained_value_bytes};
use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{
        self, Stop, TreeBuilder, TreeKind, TreeRoot,
        readout_chunks::{HashChunk, record_count},
    },
    palw_tir_step_v1::{PalwTirJobShapeV1, PalwTirStepSpaceV1},
};
use misaka_palw_tir::{DType, TirError, TirErrorKind, TirResult};
use spool::{BodySpool, SpoolPlan};

pub use spool::{SpoolReadTimings, TraceSpoolUsage};

// Framing, position, stage, layer, node, lane offset, lane count and dtype.
const TILE_HEADER_BYTES: usize = 23;

/// Monotonic wall time of completed trace operations, local to one invocation.
#[derive(Clone, Copy, Debug)]
pub struct TraceTimings {
    /// Re-read the producer spool and feed its records to the final tree.
    pub body_replay: Option<std::time::Duration>,
    /// File input and checksum updates included in body_replay for a file-backed spool.
    pub spool_read: Option<SpoolReadTimings>,
    /// Finish the trace tree and derive the ticket from all four roots.
    pub merkle_seal: std::time::Duration,
    /// Flush and publish the retained generation.
    pub publish: Option<std::time::Duration>,
}

pub struct LocalTrace {
    pub timings: TraceTimings,
    /// Transient body storage used when Stop determines the final trace length.
    pub spool: Option<TraceSpoolUsage>,
    pub kv_spill: Option<super::KvSpillUsage>,
    pub retained_generation: Option<std::path::PathBuf>,
    pub retained_files: Option<super::RetainedFileUsage>,
    pub answer: LocalAnswer,
    pub roots: [TreeRoot; 4],
    pub ticket: [u8; 32],
    pub opening: Option<TraceOpening>,
    /// Authenticated terminal record retained with the original for direct Court disclosure.
    pub stop_opening: TraceOpening,
    /// Last compression record and End, in their signed trace order.
    pub end_openings: [TraceOpening; 2],
}

pub struct TraceOpening {
    pub index: u64,
    pub record: Vec<u8>,
    pub siblings: Vec<[u8; 64]>,
}

#[derive(Clone, Copy)]
pub struct TraceRequest {
    pub context_digest: Hash64,
    pub answer_len: u32,
    /// Disclosure at one absolute logical trace index, if requested.
    pub open: Option<u64>,
}

fn tokens_root(s: [u8; 32], kind: TreeKind, tokens: &[u32]) -> Result<TreeRoot, &'static str> {
    let n = tokens.len() as u64;
    let mut tree = TreeBuilder::new(s, kind, n, n, None)?;
    for &id in tokens {
        tree.push(&id.to_le_bytes())?;
    }
    Ok(tree.finish()?.0)
}

/// Canonical commitment to the framed EXEC tokens for an external worker.
pub fn input_root(attempt: [u8; 32], tokens: &[u32]) -> Result<TreeRoot, &'static str> {
    tokens_root(attempt, TreeKind::Input, tokens)
}

fn init_record(context: Hash64, descriptor: Hash64, attempt: [u8; 32], input: TreeRoot, len: u32, limit: u16) -> Vec<u8> {
    let mut record = Vec::with_capacity(320);
    record.extend_from_slice(&[0; 5]);
    record.extend_from_slice(context.as_byte_slice());
    record.extend_from_slice(descriptor.as_byte_slice());
    record.extend_from_slice(&attempt);
    record.extend_from_slice(&input.digest);
    record.extend_from_slice(&len.to_le_bytes());
    record.extend_from_slice(&limit.to_le_bytes());
    let payload_bytes = (record.len() - 5) as u32;
    record[1..5].copy_from_slice(&payload_bytes.to_le_bytes());
    record
}

struct Geometry {
    tiles: u64,
    count: u64,
    chunks: u32,
}

impl Geometry {
    fn new(space: &PalwTirStepSpaceV1, len: u32, steps: u32, cap: u64) -> Result<Self, String> {
        palw_qf1::check_capacity(len, steps)?;
        let positions = len + steps - 1;
        let shape = PalwTirJobShapeV1 { prefill: len, positions };
        let tiles = space.running_commit_tiles(&shape, positions);
        let chunks = record_count(steps)?;
        let count = tiles.saturating_add(u128::from(chunks) + u128::from(steps) + 3);
        if count > u128::from(cap) {
            return Err("QF1 logical trace exceeds registered leaf budget".into());
        }
        Ok(Self { tiles: tiles as u64, count: count as u64, chunks })
    }
}

/// Maximum producer body bytes through the last allowed decision. The post block
/// runs only on prediction positions. A history dimension grows up to its window.
pub fn body_spool_bytes(
    space: &kaspa_consensus_core::palw_tir_step_v1::PalwTirStepSpaceV1,
    len: u32,
    limit: u32,
) -> Result<u64, String> {
    palw_qf1::check_capacity(len, limit)?;
    if space.layout.commit_tiles.iter().any(|&tile| tile != 64) {
        return Err("QF1 body quote requires 64-lane commit tiles".into());
    }
    let positions = len + limit - 1;
    let shape = PalwTirJobShapeV1 { prefill: len, positions };
    let tiles = space.running_commit_tiles(&shape, positions);
    // Init envelope, two digests, seed, input root, prompt length and generation limit.
    let mut bytes = 5 + 64 + 64 + 32 + 64 + 4 + 2 + 25 * u128::from(limit) + TILE_HEADER_BYTES as u128 * tiles;
    for &(block, _) in space.occurrences() {
        let first = if block == space.program.schedule.post { len - 1 } else { 0 };
        let window = u128::from(space.info.blocks[block as usize].window.unwrap_or(1));
        let history_sum = |end: u32| {
            let end = u128::from(end);
            let rising = end.min(window);
            rising * (rising + 1) / 2 + (end - rising) * window
        };
        let history = history_sum(positions) - history_sum(first);
        for node in space.program.blocks[block as usize].nodes.iter().filter(|n| n.commit) {
            let rows = if node.out.shape.contains(&misaka_palw_tir::Dim::H) { history } else { u128::from(positions - first) };
            bytes += rows * u128::from(node.out.elements_at(1)) * node.out.dtype.width() as u128;
        }
    }
    u64::try_from(bytes).map_err(|_| "QF1 body spool exceeds byte address space".into())
}

pub const DEFAULT_BODY_SPOOL_BYTES: usize = 1 << 30;

/// Worst-case retained Original at the registered generation limit. File sizes
/// are logical payloads; the host reservation includes the supplied executor
/// working envelope and excludes the separately held model placement.
pub struct RetainedOriginalCapacity {
    pub trace_leaves: u64,
    pub body_bytes: u64,
    /// Additional spool file bytes when retaining the Original.
    pub spool_file_bytes: u64,
    pub unretained_spool_file_bytes: u64,
    pub retained_trace_bytes: u64,
    pub retained_original_bytes: u64,
    pub execution_host_bytes: u64,
    pub unretained_execution_host_bytes: u64,
}

pub fn retained_original_capacity(
    space: &PalwTirStepSpaceV1,
    prompt: u32,
    limit: u32,
    executor_working_bytes: u64,
) -> Result<RetainedOriginalCapacity, String> {
    retained_original_capacity_with_retry(space, prompt, limit, executor_working_bytes, crate::fused::metal::metal_enabled())
}

/// Quotes both producer modes for a backend with the specified position rollback capability.
pub fn retained_original_capacity_with_retry(
    space: &PalwTirStepSpaceV1,
    prompt: u32,
    limit: u32,
    executor_working_bytes: u64,
    can_retry: bool,
) -> Result<RetainedOriginalCapacity, String> {
    let layout = Geometry::new(space, prompt, limit, u64::MAX)?;
    let body_bytes = body_spool_bytes(space, prompt, limit)?;
    let spool = (limit > 1).then(|| SpoolPlan::new(body_bytes, isize::MAX as usize)).transpose()?;
    let retained_trace_bytes = retained_trace_file_bytes(body_bytes, layout.chunks, layout.count)?;
    let retained_original_bytes =
        retained_trace_bytes.checked_add(retained_value_bytes(prompt, limit)?).ok_or("QF1 retained Original size overflow")?;
    let buffers = buffer_bytes(layout.count, spool, 0, can_retry);
    let retained_buffers = buffers + archive::writer_buffer_bytes(layout.count.next_power_of_two());
    Ok(RetainedOriginalCapacity {
        trace_leaves: layout.count,
        body_bytes,
        spool_file_bytes: 0,
        unretained_spool_file_bytes: spool.map_or(0, SpoolPlan::file_bytes),
        retained_trace_bytes,
        retained_original_bytes,
        unretained_execution_host_bytes: super::execution_reservation(executor_working_bytes, limit, Some(buffers))?,
        execution_host_bytes: super::execution_reservation(executor_working_bytes, limit, Some(retained_buffers))?,
    })
}

/// Host reservation for a complete verifier replay of an externally sized
/// Original. The working set includes batched trace staging at the original
/// registration limit. Only the disclosure tree uses the claimed answer size.
pub fn verifier_execution_quote(
    space: &PalwTirStepSpaceV1,
    prompt: u32,
    limit: u32,
    answer_len: u32,
    working_with_staging: u64,
) -> Result<u64, String> {
    verifier_execution_quote_with_retry(space, prompt, limit, answer_len, working_with_staging, crate::fused::metal::metal_enabled())
}

/// Includes the TRACE checkpoint when the selected backend can replay an interrupted position.
pub fn verifier_execution_quote_with_retry(
    space: &PalwTirStepSpaceV1,
    prompt: u32,
    limit: u32,
    answer_len: u32,
    working_with_staging: u64,
    can_retry: bool,
) -> Result<u64, String> {
    Ok(verifier_capacity(space, prompt, limit, answer_len, working_with_staging, can_retry)?.execution_host_bytes)
}

/// Storage and canonical TRACE geometry for an externally supplied answer length.
pub struct VerifierCapacity {
    pub execution_host_bytes: u64,
    pub trace_leaves: u64,
    pub body_tiles: u64,
    pub readout_chunks: u32,
}

pub fn verifier_capacity(
    space: &PalwTirStepSpaceV1,
    prompt: u32,
    limit: u32,
    answer_len: u32,
    working_with_staging: u64,
    can_retry: bool,
) -> Result<VerifierCapacity, String> {
    palw_qf1::check_capacity(prompt, limit)?;
    if answer_len > limit {
        return Err("QF1 trace answer exceeds original limit".into());
    }
    let layout = Geometry::new(space, prompt, answer_len, u64::MAX)?;
    let execution_host_bytes =
        super::execution_reservation(working_with_staging, limit, Some(buffer_bytes(layout.count, None, 0, can_retry)))?;
    Ok(VerifierCapacity { execution_host_bytes, trace_leaves: layout.count, body_tiles: layout.tiles, readout_chunks: layout.chunks })
}

fn buffer_bytes(leaves: u64, spool: Option<SpoolPlan>, archive_buffers: u64, can_retry: bool) -> u64 {
    // Five Merkle paths at most (frontier and four openings) for device retry.
    let mark = if can_retry {
        let levels = u64::from(leaves.next_power_of_two().ilog2()) + 1;
        4096 + 5 * 64 * levels
    } else {
        0
    };
    mark + spool.map_or(0, |s| s.host_bytes()) + archive_buffers
}

impl LocalInstance<'_> {
    /// Logical TRACE length for a disclosure on this concrete layout.
    pub fn trace_leaf_count(&self, prompt_len: u32, answer_len: u32, cap: u64) -> Result<u64, String> {
        Ok(Geometry::new(&self.space, prompt_len, answer_len, cap)?.count)
    }
}

pub(super) struct Trace {
    control: super::RunControl,
    s: [u8; 32],
    len: u32,
    steps: u32,
    layout: Geometry,
    input: TreeRoot,
    tree: TreeBuilder<4>,
    spool_plan: Option<SpoolPlan>,
    direct_body_remaining: Option<u64>,
    archive_plan: Option<archive::Plan>,
    archive: Option<archive::Writer>,
    buffered: Option<BodySpool>,
    spool_usage: Option<TraceSpoolUsage>,
    body_replay_time: Option<std::time::Duration>,
    spool_read: Option<SpoolReadTimings>,
    stop_record: Vec<u8>,
    final_chunk_record: Vec<u8>,
    next: u64,
    tiles: u64,
    opening: Option<(u64, Vec<u8>)>,
    post: u8,
    // Reuse the envelope buffer for every committed tile.
    record: Vec<u8>,
    tail: Option<(TreeRoot, TreeRoot)>,
    // The final padded tree and retained files are sealed after the executor returns.
    pub(super) scratch_lease: Option<tempfile::NamedTempFile>,
    pub(super) seal_lease: Option<super::memory::TirMemoryLeaseV1>,
}

impl Trace {
    pub(super) fn check_original_count(&self, count: u64) -> Result<(), String> {
        let expected = self.layout.count;
        if count != expected {
            return Err(format!("QF1 Original TRACE count {count} differs from expected {expected}"));
        }
        Ok(())
    }

    pub(super) fn begin(
        instance: &LocalInstance<'_>,
        prompt: &[u32],
        limit: u32,
        cap: u64,
        s: [u8; 32],
        request: TraceRequest,
    ) -> Result<Self, String> {
        let mut trace = Self::init(instance, prompt, limit, cap, s, request)?;
        trace.push()?;
        Ok(trace)
    }

    pub(super) fn original(
        instance: &LocalInstance<'_>,
        prompt: &[u32],
        limit: u32,
        cap: u64,
        s: [u8; 32],
        request: TraceRequest,
    ) -> Result<Self, String> {
        let mut trace = Self::init(instance, prompt, limit, cap, s, request)?;
        let bytes = body_spool_bytes(&instance.space, trace.len, limit)?;
        if limit > 1 {
            let shared = instance.archive.is_some() && cfg!(any(target_os = "linux", target_os = "macos"));
            let default_budget = if shared { isize::MAX as usize } else { DEFAULT_BODY_SPOOL_BYTES };
            trace.spool_plan = Some(SpoolPlan::new(bytes, instance.trace_spool_bytes.unwrap_or(default_budget))?);
        } else {
            if let Some(budget) = instance.trace_spool_bytes {
                // Preserve the explicitly requested logical body admission cap.
                SpoolPlan::new(bytes, budget)?;
            }
            trace.direct_body_remaining = Some(bytes);
        }
        if let Some((parent, budget)) = &instance.archive {
            trace.archive_plan = Some(archive::Plan::new(
                parent,
                *budget,
                bytes,
                trace.layout.chunks,
                trace.layout.count,
                retained_value_bytes(trace.len, limit)?,
            )?);
        }
        // Admission opens the selected writer before publishing Init.
        Ok(trace)
    }

    fn init(
        instance: &LocalInstance<'_>,
        prompt: &[u32],
        limit: u32,
        cap: u64,
        s: [u8; 32],
        request: TraceRequest,
    ) -> Result<Self, String> {
        instance.control.check()?;
        let len = u32::try_from(prompt.len()).map_err(|_| "QF1 prompt length")?;
        // Reserve worst-case capacity before doing any numerical work; a short
        // claimed answer does not loosen the original registration budget.
        Geometry::new(&instance.space, len, limit, cap)?;
        let steps = request.answer_len;
        if steps > limit {
            return Err("QF1 trace answer exceeds original limit".into());
        }
        let layout = Geometry::new(&instance.space, len, steps, cap)?;
        let stop_index = layout.count - 2 - u64::from(layout.chunks);
        let tree = TreeBuilder::with_openings(
            s,
            TreeKind::Trace,
            layout.count,
            cap,
            [request.open, Some(stop_index), Some(layout.count - 2), Some(layout.count - 1)],
        )?;
        let input = input_root(s, prompt)?;
        Ok(Self {
            control: instance.control.clone(),
            s,
            len,
            steps,
            layout,
            input,
            tree,
            spool_plan: None,
            direct_body_remaining: None,
            archive_plan: None,
            archive: None,
            buffered: None,
            spool_usage: None,
            body_replay_time: None,
            spool_read: None,
            stop_record: Vec::new(),
            final_chunk_record: Vec::new(),
            next: 0,
            tiles: 0,
            opening: request.open.map(|i| (i, Vec::new())),
            post: instance.space.program.schedule.post,
            record: init_record(request.context_digest, instance.identity.descriptor, s, input, len, limit as u16),
            tail: None,
            scratch_lease: None,
            seal_lease: None,
        })
    }

    pub(super) fn spool_usage(&self) -> Option<TraceSpoolUsage> {
        self.buffered.as_ref().map(BodySpool::usage).or(self.spool_usage)
    }

    pub(super) fn buffer_reservation(&self, can_retry: bool) -> u64 {
        buffer_bytes(self.layout.count, self.spool_plan, self.archive_plan.as_ref().map_or(0, |p| p.host_bytes()), can_retry)
    }

    pub(super) fn file_reservations(&self) -> (u64, Option<(&std::path::Path, u64)>) {
        let archive = self.archive_plan.as_ref().map(archive::Plan::storage);
        let extra = if archive.is_some() { 0 } else { self.spool_plan.map_or(0, SpoolPlan::file_bytes) };
        (extra, archive)
    }

    pub(super) fn reserve_retained(
        &mut self,
        directory: &std::path::Path,
        capacity: std::num::NonZeroU64,
        control: &super::RunControl,
    ) -> Result<(), String> {
        if let Some(plan) = &mut self.archive_plan {
            plan.reserve(directory, capacity, control).map_err(|e| format!("QF1 retained reservation: {e}"))?;
        }
        Ok(())
    }

    pub(super) fn open_spool(&mut self, prompt: &[u32]) -> Result<(), String> {
        if let Some(plan) = self.archive_plan.take() {
            self.archive = Some(archive::Writer::open(plan, prompt, &self.control).map_err(|e| e.to_string())?);
        }
        if let Some(plan) = self.spool_plan.take() {
            self.control.check()?;
            self.buffered = Some(BodySpool::open(plan, self.archive.as_ref())?);
        }
        if self.next == 0 {
            self.push()?;
        }
        Ok(())
    }

    pub(super) fn resolve_length(
        &mut self,
        instance: &LocalInstance<'_>,
        steps: u32,
        cap: u64,
        progress: &mut super::Progress<'_>,
    ) -> Result<(), String> {
        if self.direct_body_remaining.take().is_some_and(|n| n != 0) {
            return Err("QF1 direct body length differs from the executed geometry".into());
        }
        let Some(records) = self.buffered.take() else {
            progress.record(super::RunPhase::TraceRecords);
            return Ok(());
        };
        let usage = records.usage();
        if usage.written_bytes != body_spool_bytes(&instance.space, self.len, steps)? {
            return Err("QF1 recorded body length differs from the executed geometry".into());
        }
        self.spool_usage = Some(usage);
        let layout = Geometry::new(&instance.space, self.len, steps, cap)?;
        let mut tree = TreeBuilder::with_openings(
            self.s,
            TreeKind::Trace,
            layout.count,
            cap,
            [
                self.opening.as_ref().map(|(i, _)| *i),
                Some(layout.count - 2 - u64::from(layout.chunks)),
                Some(layout.count - 2),
                Some(layout.count - 1),
            ],
        )?;
        let mut index = super::BodyIndexProgress { records_indexed: 0, records_total: self.next };
        progress.state.body_index = Some(index);
        progress.record(super::RunPhase::TraceRecords);
        let start = std::time::Instant::now();
        self.spool_read = records.replay(self.next, |record| {
            if index.records_indexed.is_multiple_of(1024) {
                self.control.check()?;
            }
            match &mut self.archive {
                Some(archive) if usage.shares_retained_records => archive.index_existing(&mut tree, record),
                Some(archive) => archive.push(&mut tree, record),
                None => tree.push(record),
            }?;
            index.records_indexed += 1;
            if index.records_indexed.is_multiple_of(65536) {
                progress.state.body_index = Some(index);
                progress.record(super::RunPhase::TraceRecords);
            }
            Ok(())
        })?;
        progress.state.body_index = Some(index);
        if usage.shares_retained_records {
            self.archive
                .as_mut()
                .ok_or("missing retained records")?
                .finish_body_replay(usage.written_bytes)
                .map_err(|e| e.to_string())?;
        }
        self.body_replay_time = Some(start.elapsed());
        self.tree = tree;
        self.steps = steps;
        self.layout = layout;
        Ok(())
    }

    fn start(&mut self, kind: u8) -> &mut Vec<u8> {
        self.record.clear();
        self.record.extend_from_slice(&[kind, 0, 0, 0, 0]);
        &mut self.record
    }

    fn push(&mut self) -> Result<(), &'static str> {
        if self.next.is_multiple_of(1024) {
            self.control.check()?;
        }
        let len = u32::try_from(self.record.len() - 5).map_err(|_| "QF1 record length")?;
        self.record[1..5].copy_from_slice(&len.to_le_bytes());
        if let Some(remaining) = &mut self.direct_body_remaining {
            *remaining = remaining.checked_sub(self.record.len() as u64).ok_or("QF1 direct body exceeds registered geometry")?;
        }
        if let Some(buffer) = &mut self.buffered {
            buffer.push(&self.record)?;
        } else if let Some(archive) = &mut self.archive {
            archive.push(&mut self.tree, &self.record)?;
        } else {
            self.tree.push(&self.record)?;
        }
        if let Some((_, value)) = self.opening.as_mut().filter(|(i, _)| *i == self.next) {
            value.clone_from(&self.record);
        }
        self.next += 1;
        Ok(())
    }

    pub(super) fn node_value(&mut self, pos: u32, v: &NodeValue<'_>) -> Result<(), &'static str> {
        if !v.commit || !v.dtype.committable() {
            return Err("QF1 invalid commit type");
        }
        for start in (0..v.data.len()).step_by(64) {
            self.record.clear();
            prefill::append_tile(&mut self.record, pos, self.post, v, start)?;
            self.push()?;
            self.tiles += 1;
        }
        Ok(())
    }

    pub(super) fn decision(&mut self, j: u32, pos: u32, id: u32, max: i32, argmax: u16) -> Result<(), String> {
        if j >= self.steps || pos != self.len - 1 + j {
            return Err("QF1 decision outside original trace length".into());
        }
        let record = self.start(2);
        for value in [j, pos, id] {
            record.extend_from_slice(&value.to_le_bytes());
        }
        record.extend_from_slice(&max.to_le_bytes());
        record.extend_from_slice(&u32::from(argmax).to_le_bytes());
        Ok(self.push()?)
    }

    pub(super) fn end(&mut self, answer: &LocalAnswer, chunks: &[HashChunk]) -> Result<(), String> {
        let t = answer.tokens.len() as u32;
        let n = answer.processed_positions;
        if t != self.steps || n != self.len + t - 1 || self.tiles != self.layout.tiles || chunks.len() != self.layout.chunks as usize {
            return Err("QF1 executed trace geometry differs from Original".into());
        }
        let rec = self.start(3);
        for value in [t, n, *answer.tokens.last().ok_or("empty QF1 result")?] {
            rec.extend_from_slice(&value.to_le_bytes());
        }
        rec.push(match answer.stop {
            Stop::Eos => 0,
            Stop::Limit => 1,
        });
        self.push()?;
        self.stop_record.clone_from(&self.record);
        for c in chunks {
            let rec = self.start(4);
            rec.extend_from_slice(&c.index.to_le_bytes());
            rec.extend_from_slice(&c.consumed.to_le_bytes());
            rec.extend_from_slice(&c.length.to_le_bytes());
            rec.push(u8::from(c.final_flag));
            rec.extend_from_slice(&c.chain_after);
            self.push()?;
        }
        self.final_chunk_record.clone_from(&self.record);
        let y = tokens_root(self.s, TreeKind::Answer, &answer.tokens)?;
        let z = TreeRoot::build(self.s, TreeKind::Readout, std::iter::once(answer.z.as_slice()), 1)?;
        let [rx, ry, rz] = [self.input.digest, y.digest, z.digest];
        let (l, tiles, h, d) = (self.len, self.tiles, self.layout.chunks, self.layout.count);
        let rec = self.start(5);
        for root in [rx, ry, rz] {
            rec.extend_from_slice(&root);
        }
        for value in [l, t, n] {
            rec.extend_from_slice(&value.to_le_bytes());
        }
        rec.extend_from_slice(&tiles.to_le_bytes());
        rec.extend_from_slice(&t.to_le_bytes());
        rec.extend_from_slice(&h.to_le_bytes());
        rec.extend_from_slice(&d.to_le_bytes());
        rec.extend_from_slice(&answer.z);
        self.push()?;
        self.tail = Some((y, z));
        Ok(())
    }

    pub(super) fn finish(mut self, answer: LocalAnswer, progress: &mut super::Progress<'_>) -> Result<LocalTrace, String> {
        let count = self.layout.count;
        let padded = count.next_power_of_two();
        let mut padding = super::SealPaddingProgress { leaves_hashed: 0, leaves_total: padded - count };
        progress.state.seal_padding = Some(padding);
        progress.record(super::RunPhase::MerkleSeal);
        let mut observe = |height: u32, index: u64| {
            if height == 0 {
                let hashed = index + 1 - count;
                if hashed.is_multiple_of(65536) || index + 1 == padded {
                    padding.leaves_hashed = hashed;
                    progress.state.seal_padding = Some(padding);
                    progress.record(super::RunPhase::MerkleSeal);
                }
            }
        };
        let seal_start = std::time::Instant::now();
        let (y, z) = self.tail.ok_or("missing QF1 End")?;
        let (trace, [siblings, stop_path, chunk_path, end_path]) = match &mut self.archive {
            Some(archive) => archive.finish_tree(self.tree, &self.control, observe)?,
            None => self.tree.finish_with_check(|h, i, _| observe(h, i), || self.control.check())?,
        };
        let roots = [self.input, y, z, trace];
        let ticket = palw_qf1::ticket(roots.each_ref())?;
        self.control.check()?;
        let merkle_seal = seal_start.elapsed();
        progress.state.root_sealed = true;
        if self.archive.is_some() {
            progress.record(super::RunPhase::Publish);
        }
        let publish_start = self.archive.as_ref().map(|_| std::time::Instant::now());
        let (retained_generation, retained_files) = self
            .archive
            .map(|a| a.publish(self.s, &roots, ticket, &answer, &self.control))
            .transpose()
            .map_err(|e| e.to_string())?
            .unzip();
        let publish = publish_start.map(|start| start.elapsed());
        progress.state.material_durable = retained_generation.is_some();
        let opening = self.opening.map(|(index, record)| TraceOpening { index, record, siblings });
        let stop_opening = TraceOpening {
            index: self.layout.count - 2 - u64::from(self.layout.chunks),
            record: self.stop_record,
            siblings: stop_path,
        };
        let end_openings = [
            TraceOpening { index: self.layout.count - 2, record: self.final_chunk_record, siblings: chunk_path },
            TraceOpening { index: self.layout.count - 1, record: self.record, siblings: end_path },
        ];
        Ok(LocalTrace {
            timings: TraceTimings { body_replay: self.body_replay_time, spool_read: self.spool_read, merkle_seal, publish },
            retained_generation,
            retained_files,
            kv_spill: answer.kv_spill,
            spool: self.spool_usage,
            answer,
            roots,
            ticket,
            opening,
            stop_opening,
            end_openings,
        })
    }
}

// Numerical positions produce only TirValue records. Stop/decision/Readout
// and durable TRACE indexes advance outside this transaction.
struct PositionMark {
    tree: Option<TreeBuilder<4>>,
    spool: Option<spool::Mark>,
    archive_record_bytes: Option<u64>,
    direct_body_remaining: Option<u64>,
    next: u64,
    tiles: u64,
    opening: Option<(u64, Vec<u8>)>,
}
impl Trace {
    fn position_mark(&self) -> PositionMark {
        PositionMark {
            tree: self.buffered.is_none().then(|| self.tree.clone()),
            spool: self.buffered.as_ref().map(BodySpool::mark),
            direct_body_remaining: self.direct_body_remaining,
            archive_record_bytes: self.archive.as_ref().filter(|_| self.buffered.is_none()).map(archive::Writer::record_bytes),
            next: self.next,
            tiles: self.tiles,
            opening: self.opening.clone(),
        }
    }

    fn rewind_position(&mut self, mark: PositionMark) -> Result<(), String> {
        if let Some(tree) = mark.tree {
            self.tree = tree;
        }
        if let Some(spool) = mark.spool {
            self.buffered.as_mut().ok_or("missing QF1 producer spool")?.rewind_to(spool)?;
        }
        if let Some(bytes) = mark.archive_record_bytes {
            self.archive.as_mut().ok_or("missing QF1 retained writer")?.rewind(mark.next, bytes).map_err(|e| e.to_string())?;
        }
        self.direct_body_remaining = mark.direct_body_remaining;
        self.next = mark.next;
        self.tiles = mark.tiles;
        self.opening = mark.opening;
        Ok(())
    }
}

struct Observed<'a> {
    pos: u32,
    trace: Option<&'a mut Trace>,
    control: &'a super::RunControl,
    inner: &'a mut dyn StepSink,
}

impl StepSink for Observed<'_> {
    fn check_execution(&self) -> TirResult<()> {
        self.control.check_execution()?;
        self.inner.check_execution()
    }
    fn node(&mut self, _: &NodeValue<'_>) {
        unreachable!("executor calls the fallible observer")
    }
    fn try_node(&mut self, v: &NodeValue<'_>) -> TirResult<()> {
        self.check_execution()?;
        if let Some(trace) = &mut self.trace {
            trace.node_value(self.pos, v).map_err(|e| TirError::new(TirErrorKind::Operand, e))?;
        }
        self.inner.try_node(v)
    }
}

pub(super) fn step(
    exec: &mut TirExecutor<'_>,
    mut pager: Option<&mut crate::exec::kv_spill::KvSpill>,
    id: u32,
    mut prediction: Option<&mut super::Prediction<'_>>,
    mut trace: Option<&mut Trace>,
    device: &crate::fused::metal::AttemptDevice,
    control: &super::RunControl,
    progress: &mut super::Progress<'_>,
) -> Result<(), String> {
    control.check()?;
    let pos = exec.pos();
    let mark = if device.can_retry() { trace.as_deref().map(Trace::position_mark) } else { None };
    let mut run = |trace: Option<&mut Trace>, progress: &mut super::Progress<'_>| {
        let post = prediction.is_some();
        let mut no_sink = crate::NoSink;
        let sink: &mut dyn StepSink = match prediction.as_deref_mut() {
            Some(p) => {
                p.next = 0;
                p.selected = None;
                p
            }
            None => &mut no_sink,
        };
        let mut observed = Observed { pos, trace, control, inner: sink };
        device.measure(|| match pager.as_deref_mut() {
            Some(pager) => {
                let result = pager.step(exec, id, &mut observed, post);
                progress.state.kv_spill = Some(pager.usage);
                result
            }
            None => exec.step_opt(id, &mut observed, post),
        })
    };
    match run(trace.as_deref_mut(), progress) {
        Ok(()) => Ok(()),
        Err(e) => {
            control.check()?;
            let Some(reason) = device.resume_cpu() else {
                return Err(e.to_string());
            };
            if let (Some(t), Some(mark)) = (trace.as_deref_mut(), mark) {
                t.rewind_position(mark)?;
            }
            progress.state.cpu_retry = Some(super::CpuRetry { position: pos, reason });
            progress.record(super::RunPhase::RetryCpu);
            control.check()?;
            if let Err(error) = run(trace, progress) {
                control.check()?;
                return Err(error.to_string());
            }
            Ok(())
        }
    }
}
