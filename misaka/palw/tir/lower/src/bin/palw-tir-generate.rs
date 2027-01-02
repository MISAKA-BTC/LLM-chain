//! `palw-tir-generate` — greedy generation with a `PALWTIR1` artifact (a lowered artifact or a
//! declared class) on the typed backend (`misaka-palw-tir-exec`): each prompt's ids are fed one
//! position at a time, then the argmax of the logits (ties to the lowest id, the decode rule's
//! `base0_decode_token_select_v1`) is fed back until `--new-tokens` ids or the EOS id.
//!
//! Prompts are JSON `{"records": [{"input_ids": [...], ...}, ...]}` (e.g. an HF reference file
//! written by `hf_greedy.py`); with `--compare`, each record's `generated` is the expected output.
//! Prints each prompt's ids, and the prefill and decode throughput of this host.

#![allow(warnings)]
#[cfg(feature = "node-runtime")]
#[path = "palw-tir-generate/checkpoint.rs"]
mod checkpoint;
#[path = "palw-tir-generate/input_file.rs"]
mod input_file;
use input_file::InputFile;
#[path = "palw-tir-generate/projection.rs"]
mod projection;
use projection::DecoderProjection;
#[path = "palw-tir-generate/job_input.rs"]
mod job_input;
#[path = "palw-tir-generate/job_output.rs"]
mod job_output;
#[cfg(feature = "node-runtime")]
#[path = "palw-tir-generate/publication.rs"]
mod publication;
#[path = "palw-tir-generate/record_index.rs"]
mod record_index;
use clap::Parser;
use misaka_palw_tir_artifact::PalwTirContainerV1;
use misaka_palw_tir_exec::control::{ExecutionControl, Interrupted};
use misaka_palw_tir_exec::readout::DecoderSession;
use misaka_palw_tir_exec::{NoSink, ParamData, TirExecutor, TirParams, TirPlan};
use misaka_palw_tir_lower::attempt_frame::AttemptFrame;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[cfg(feature = "node-runtime")]
fn host_priority(value: &str) -> Result<misaka_palw_tir_exec::shared_pool::HostPriority, String> {
    use misaka_palw_tir_exec::shared_pool::HostPriority;
    match value {
        "new" => Ok(HostPriority::New),
        "ongoing" => Ok(HostPriority::Ongoing),
        "panel" => Ok(HostPriority::Panel),
        _ => Err("expected new, ongoing, or panel".into()),
    }
}

#[derive(Parser, Debug)]
#[command(name = "palw-tir-generate", about = "Greedy generation with a PALWTIR1 artifact on the typed backend")]
struct Args {
    /// A `PALWTIR1` container (`palw-tir-fidelity --artifact-out` or `palw-class declare-layout --out`).
    artifact: PathBuf,
    /// Bound managed weight storage using the node pager (requires feature node-runtime).
    #[arg(long)]
    weight_budget_bytes: Option<std::num::NonZeroU64>,
    /// Refuse resident loading when all declared weight payloads together exceed this byte limit.
    #[arg(long, conflicts_with_all = ["weight_budget_bytes", "expect_decoder", "describe_decoder"])]
    resident_weight_limit_bytes: Option<u64>,
    /// Use up to this many bytes of the weight budget for reusable projection rows.
    #[arg(long, requires = "weight_budget_bytes")]
    projection_cache_bytes: Option<u64>,
    /// Keep row-addressable tensors below this size resident. Zero pages all eligible rows.
    #[arg(long, requires = "weight_budget_bytes")]
    pin_below_bytes: Option<u64>,
    /// Use the unfused CPU executor and portable scalar i8 × i16 projections.
    #[arg(long, conflicts_with_all = ["metal_buffer_bytes", "projection_helper", "describe_decoder"])]
    scalar_cpu: bool,
    /// Run eligible kernels on Metal with this device buffer budget in bytes.
    #[arg(long)]
    metal_buffer_bytes: Option<std::num::NonZeroU64>,
    /// Let eligible projection tiles lend their dedicated host pages to synchronous Metal commands.
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires_all = ["metal_buffer_bytes", "weight_budget_bytes"], conflicts_with = "describe_decoder")]
    metal_shared_weights: bool,
    /// Share host placement reservations with workers using this directory (including QF1).
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires_all = ["host_pool_bytes", "kv_disk_bytes"])]
    host_pool_directory: Option<PathBuf>,
    /// Total host pool capacity for weight placement and the live file-backed KV payload.
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires = "host_pool_directory")]
    host_pool_bytes: Option<std::num::NonZeroU64>,
    /// Scheduling priority assigned by the local supervisor in an existing host pool (new, ongoing, panel).
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires = "host_pool_directory", value_parser = host_priority)]
    host_pool_priority: Option<misaka_palw_tir_exec::shared_pool::HostPriority>,
    /// Local PALW wgpu helper for eligible integer projection kernels.
    #[arg(long, requires = "projection_tile_bytes", conflicts_with_all = ["metal_buffer_bytes", "describe_decoder"])]
    projection_helper: Option<PathBuf>,
    /// Maximum weight bytes per request to the projection worker.
    #[arg(long, requires = "projection_helper")]
    projection_tile_bytes: Option<std::num::NonZeroUsize>,
    /// Keep projections smaller than this many i8 weight bytes on the CPU before transport tiling.
    #[arg(long, requires = "projection_helper")]
    projection_min_weight_bytes: Option<std::num::NonZeroUsize>,
    /// Directory for cooperating GPU workers on the same device.
    #[arg(long, requires = "device_pool_bytes", conflicts_with = "describe_decoder")]
    device_pool_directory: Option<PathBuf>,
    /// Total device buffer capacity shared by all workers using this directory.
    #[arg(long, requires = "device_pool_directory")]
    device_pool_bytes: Option<std::num::NonZeroU64>,
    /// Report the local decoder specification and its digest without running inference.
    #[arg(long, conflicts_with_all = ["prompts", "sequences", "expect_decoder"])]
    describe_decoder: bool,
    /// Require this independently pinned local decoder digest before processing any prompts.
    #[arg(long, requires = "prompts", conflicts_with = "sequences", value_parser = decoder_digest)]
    expect_decoder: Option<String>,
    /// Check the artifact and HEX64 final-carry Readout against this registered TIR class id.
    #[arg(long, requires_all = ["expect_decoder", "attempt_frame"])]
    expect_registered_class: Option<String>,
    /// Bind a tokenizer-specific HEX64 frame and execute the attempt in each fixed job record.
    #[arg(long, conflicts_with = "sequences")]
    attempt_frame: Option<PathBuf>,
    /// Prompt records (JSON `{"records": [{"input_ids": [...]}, ...]}`).
    #[arg(long)]
    prompts: Option<PathBuf>,
    /// Write one final-layer carry row per greedy decision, in record/decision/lane order (i32 LE).
    #[arg(long, requires = "prompts", conflicts_with = "sequences")]
    readout_out: Option<PathBuf>,
    /// Independently replay a producer report (--prompts) and compare all generated IDs and Readout rows.
    #[arg(long, requires_all = ["expect_decoder", "replay_inputs"], conflicts_with = "readout_out")]
    replay_readout: Option<PathBuf>,
    /// Token-ID records prepared by the verifier for the original job, in submitted order.
    #[arg(long, requires = "replay_readout")]
    replay_inputs: Option<PathBuf>,
    /// Commit every prefill and decode position's TIR values and compare them during replay.
    #[arg(long, requires = "expect_decoder")]
    trace_positions: bool,
    /// Export a tile at RECORD,POSITION,INDEX. Repeat for up to 513 distinct tiles per replay.
    #[arg(long, requires_all = ["trace_positions", "replay_readout"], value_parser = trace_coordinate)]
    open_trace_tile: Vec<[u32; 3]>,
    /// Ids to generate per prompt at most.
    #[arg(long, default_value_t = 24)]
    new_tokens: usize,
    /// Stop after this id (it is kept as the last generated id).
    #[arg(long)]
    eos: Option<u32>,
    /// Compare with each record's `generated`.
    #[arg(long)]
    compare: bool,
    /// Write the results (JSON).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Publish the checked report and producer Readout together in a new directory. SIGINT cancels this job.
    #[arg(long, requires_all=["expect_decoder","attempt_frame","trace_positions"], conflicts_with_all=["out","readout_out"])]
    publish_job: Option<PathBuf>,
    /// Compare every local Ticket against this independently supplied 33-byte big-endian EXEC threshold (hex).
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires = "publish_job", value_parser = misaka_palw_tir_exec::node::work_target::parse)]
    fixed_target: Option<misaka_palw_tir_exec::node::work_target::Threshold>,
    /// Local monotonic deadline in milliseconds from worker startup, including model authentication.
    #[arg(long)]
    deadline_ms: Option<u64>,
    /// Emit a progress line on stderr after each N completed positions of a managed record.
    #[arg(long, requires = "publish_job")]
    progress_every: Option<std::num::NonZeroU32>,
    /// Sample process memory, Metal allocation and staged report/Readout sizes at every record boundary.
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires = "publish_job")]
    record_resources: bool,
    /// Use a temporary KV file per prompt or teacher-forced sequence within this disk budget.
    #[arg(long, requires = "kv_host_bytes", conflicts_with = "describe_decoder")]
    kv_disk_bytes: Option<u64>,
    /// Directory for workers sharing a scratch-file quota (also used by QF1).
    #[arg(long, requires_all = ["kv_disk_bytes", "scratch_pool_bytes"])]
    scratch_pool_directory: Option<PathBuf>,
    /// Total logical bytes that participating workers may reserve for temporary files.
    #[arg(long, requires = "scratch_pool_directory")]
    scratch_pool_bytes: Option<std::num::NonZeroU64>,
    /// Budget for the pager's live history windows and checksums.
    #[arg(long, requires = "kv_disk_bytes")]
    kv_host_bytes: Option<u64>,
    /// Save a private single-record checkpoint before the first decision, at the requested position count.
    #[arg(long, requires_all=["publish_job","kv_disk_bytes","prefill_position"])]
    save_prefill: Option<PathBuf>,
    #[arg(long, requires = "save_prefill")]
    prefill_position: Option<std::num::NonZeroU32>,
    /// Save a private single-record checkpoint after N generated tokens (including the next input ID).
    #[arg(long, requires_all=["publish_job","kv_disk_bytes","decode_decision"], conflicts_with="save_prefill")]
    save_decode: Option<PathBuf>,
    #[arg(long, requires = "save_decode")]
    decode_decision: Option<std::num::NonZeroU32>,
    /// Resume a worker's saved generation decisions and its remaining steps.
    #[arg(long, requires_all=["publish_job","kv_disk_bytes"], conflicts_with_all=["save_prefill","resume_prefill"])]
    resume_decode: Option<PathBuf>,
    /// Maximum logical bytes of an explicitly saved checkpoint.
    #[arg(long)]
    checkpoint_budget_bytes: Option<u64>,
    /// Resume this worker's independently saved prefill, with a fresh KV file and the same pinned job.
    #[arg(long, requires_all = ["publish_job","kv_disk_bytes"])]
    resume_prefill: Option<PathBuf>,
    /// Save and reuse checked records in a dedicated private batch directory.
    #[arg(long, requires = "publish_job")]
    batch_checkpoints: Option<PathBuf>,
    /// Total logical byte limit for retained batch records.
    #[arg(long, requires = "batch_checkpoints")]
    batch_checkpoint_bytes: Option<u64>,
    /// Zero-based record to which explicit position/decision checkpoint flags apply.
    #[arg(long, requires = "batch_checkpoints")]
    checkpoint_record: Option<usize>,
    /// Same-filesystem ledger charging all completed generations until their directories are removed.
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires_all = ["publish_job", "retained_pool_bytes"])]
    retained_pool_directory: Option<PathBuf>,
    #[cfg(feature = "node-runtime")]
    #[arg(long, requires = "retained_pool_directory")]
    retained_pool_bytes: Option<std::num::NonZeroU64>,
    /// Maximum temporary bytes for nonseekable sequences, prompts and independent replay jobs.
    #[arg(long)]
    input_spool_bytes: Option<u64>,
    /// Limit the managed report plus Readout, or the teacher-forced logits file, in logical bytes.
    #[arg(long)]
    output_budget_bytes: Option<u64>,
    /// Teacher-forced instead: run these token sequences (JSON `{"sequences": [[id, …], …]}`) and
    /// write every position's logits, dequantized by the artifact's `logits_scale`, to
    /// `--logits-out` as little-endian `f32` `[positions, vocab]`.
    #[arg(long, requires = "logits_out")]
    sequences: Option<PathBuf>,
    #[arg(long)]
    logits_out: Option<PathBuf>,
    /// Emit exact integer logits as little-endian i64 per lane, in position/vocabulary order.
    #[arg(long, requires = "sequences")]
    integer_logits: bool,
}

impl Args {
    fn uses_node_resources(&self) -> bool {
        self.publish_job.is_some()
            || self.kv_disk_bytes.is_some()
            || self.device_pool_directory.is_some()
            || self.projection_helper.is_some()
    }

    fn managed_execution(&self) -> bool {
        self.uses_node_resources() || self.deadline_ms.is_some()
    }
}

#[cfg(feature = "node-runtime")]
fn report_pool_refusal(args: &Args, stage: &str, error: &std::io::Error) {
    use misaka_palw_tir_exec::shared_pool::PoolCapacityError;
    if let Some(e) = error.get_ref().and_then(|cause| cause.downcast_ref::<PoolCapacityError>()) {
        emit_pool_refusal(args.expect_decoder.as_deref(), args.deadline_ms, stage, e, None);
    }
}

#[cfg(feature = "node-runtime")]
fn emit_pool_refusal(
    decoder: Option<&str>,
    deadline_ms: Option<u64>,
    stage: &str,
    e: &misaka_palw_tir_exec::shared_pool::PoolCapacityError,
    held: Option<u64>,
) {
    let mut event = serde_json::json!({
        "kind": "pool_capacity", "stage": stage, "pool": e.pool,
        "expected_decoder": decoder, "deadline_ms": deadline_ms,
        "requested_bytes": e.requested_bytes, "resulting_lease_bytes": e.resulting_lease_bytes,
        "available_bytes": e.available_bytes, "capacity_bytes": e.capacity_bytes,
        "priority_limit_bytes": e.priority_limit_bytes,
        "retry_condition": if e.resulting_lease_bytes > e.priority_limit_bytes.saturating_sub(held.unwrap_or(0)) {
            "change_request_or_capacity"
        } else {
            "capacity_available"
        },
    });
    if let Some(bytes) = held {
        event["worker_other_reserved_bytes"] = bytes.into();
    }
    eprintln!("decoder refusal {event}");
}

fn trace_coordinate(s: &str) -> Result<[u32; 3], String> {
    let mut parts = s.split(',');
    let mut coords = [0; 3];
    for c in &mut coords {
        *c = parts.next().and_then(|v| v.parse().ok()).ok_or("expected RECORD,POSITION,INDEX")?;
    }
    if parts.next().is_some() {
        return Err("expected RECORD,POSITION,INDEX".into());
    }
    Ok(coords)
}

fn decoder_digest(value: &str) -> Result<String, String> {
    if value.len() == 128 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err("expected a 64-byte hexadecimal decoder digest".into())
    }
}

fn token_ids(value: &serde_json::Value, vocab: u32) -> Result<Vec<u32>, String> {
    value
        .as_array()
        .ok_or("expected an array of token ids")?
        .iter()
        .enumerate()
        .map(|(i, t)| {
            t.as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&v| v < vocab)
                .ok_or_else(|| format!("token at index {i} is outside the vocabulary or is not an unsigned integer"))
        })
        .collect()
}

fn run(a: &Args, control: &ExecutionControl) -> Result<serde_json::Value, String> {
    use misaka_palw_tir_exec::fused::metal;
    if let Some(bytes) = a.metal_buffer_bytes.filter(|_| !a.describe_decoder) {
        metal::set_metal_buffer_budget(bytes.get())?;
        metal::set_metal_backend(true)?;
        metal::set_metal_scores_enabled(true);
        #[cfg(feature = "node-runtime")]
        metal::set_metal_shared_weight_staging(a.metal_shared_weights);
    }
    let projection = DecoderProjection::open(a, control)?;
    let mut report = run_artifact(a, control, projection.as_ref())?;
    if let Some(provider) = projection {
        report["projection_worker"] = provider.report(a);
        #[cfg(feature = "node-runtime")]
        {
            report["projection_worker"]["process_memory"] = serde_json::json!(provider.process_memory());
        }
    }
    if let Some(bytes) = a.metal_buffer_bytes.filter(|_| !a.describe_decoder) {
        let (answered, fallbacks) = metal::metal_counts();
        let stats = metal::metal_buffer_stats();
        report["metal"] = serde_json::json!({
            "buffer_budget_bytes": bytes.get(), "answered_calls": answered, "cpu_handoffs": fallbacks,
            "timed_commands": stats.timed_commands, "gpu_time_ns": stats.gpu_time_ns,
            "mean_gpu_command_ns": stats.gpu_time_ns.checked_div(stats.timed_commands),
            "p95_gpu_time_upper_ns": (stats.timed_commands > 0).then_some(stats.p95_gpu_time_upper_ns),
            "max_gpu_command_ns": (stats.timed_commands > 0).then_some(stats.max_gpu_command_ns),
            "max_command_readback_bytes": stats.max_command_readback_bytes,
            "peak_reserved_bytes": stats.peak_reserved_bytes, "peak_allocated_bytes": stats.peak_allocated_bytes,
            "weight_copy_bytes": stats.gemv_weight_copy_bytes, "batched_projections": metal::metal_batched_projections(),
            "host_to_shared_copy_bytes": stats.host_to_shared_copy_bytes, "shared_to_host_copy_bytes": stats.shared_to_host_copy_bytes,
            "gemv_activation_copy_bytes": stats.gemv_activation_copy_bytes, "gemv_aliased_weight_bytes": stats.gemv_aliased_weight_bytes,
            "weight_registration_hits": stats.weight_registration_hits,
            "retained_weight_registration_bytes": stats.retained_weight_registration_bytes,
            "retained_history_bytes": stats.retained_history_bytes,
            "history_copy_bytes": stats.history_copy_bytes, "history_reused_bytes": stats.history_reused_bytes,
            "fallback_input_bytes": metal::metal_fallback_input_bytes(),
            "score_dispatches": metal::metal_score_dispatches(), "value_dispatches": metal::metal_value_dispatches(),
            "exp_dispatches": metal::metal_exp_dispatches()
        });
        #[cfg(feature = "node-runtime")]
        {
            report["metal"]["shared_weights_requested"] = a.metal_shared_weights.into();
        }
    }
    Ok(report)
}

fn run_artifact(a: &Args, control: &ExecutionControl, projection: Option<&DecoderProjection>) -> Result<serde_json::Value, String> {
    if a.open_trace_tile.len() > 513 {
        return Err("a replay supports up to 513 tile requests".into());
    }
    if a.open_trace_tile.iter().collect::<std::collections::BTreeSet<_>>().len() != a.open_trace_tile.len() {
        return Err("duplicate trace tile request".into());
    }
    let t0 = Instant::now();
    if a.attempt_frame.is_some()
        && !a.describe_decoder
        && (!a.trace_positions || (a.readout_out.is_none() && a.replay_readout.is_none()))
    {
        return Err("framed work requires Trace and generated or replayed Readout".into());
    }
    if a.attempt_frame.is_some() && !a.describe_decoder && a.expect_decoder.is_none() {
        return Err("framed execution requires --expect-decoder or --describe-decoder".into());
    }
    let deadline_uses_pager = cfg!(feature = "node-runtime") && a.deadline_ms.is_some() && a.resident_weight_limit_bytes.is_none();
    if a.weight_budget_bytes.is_some()
        || a.describe_decoder
        || a.expect_decoder.is_some()
        || a.uses_node_resources()
        || deadline_uses_pager
    {
        #[cfg(feature = "node-runtime")]
        {
            use misaka_palw_tir_exec::node::{TirArtifactV1, TirResidencyPolicyV1};
            let mut tiers = misaka_palw_tir_exec::tiers::TirTierRulesV1::default();
            if let Some(bytes) = a.pin_below_bytes {
                tiers.pin_below_bytes = bytes;
            }
            let policy = match (a.weight_budget_bytes, a.projection_cache_bytes) {
                (Some(budget), Some(cache_bytes)) => TirResidencyPolicyV1::HybridBytes { budget_bytes: budget.get(), cache_bytes },
                (Some(budget), None) => TirResidencyPolicyV1::StreamedBytes(budget.get()),
                (None, _) => TirResidencyPolicyV1::PageCache,
            };
            let open = if a.managed_execution() {
                TirArtifactV1::open_authenticated_with_rules
            } else {
                TirArtifactV1::open_with_rules_checked
            };
            let model = open(&a.artifact, policy, tiers, &|| control.check().map_err(str::to_owned), &mut |_, _| {})?;
            let frame: Option<AttemptFrame> = a
                .attempt_frame
                .as_ref()
                .map(|path| -> Result<AttemptFrame, String> {
                    let file = InputFile::open(path, control).map_err(|e| e.to_string())?;
                    serde_json::from_reader(BufReader::new(file)).map_err(|e| e.to_string())
                })
                .transpose()?;
            if let Some(f) = &frame {
                f.validate(model.plan().program.token_bound)?;
            }
            let spec = if a.describe_decoder || a.expect_decoder.is_some() {
                use misaka_palw_tir_exec::node::decoder_spec::{DOMAIN, DecoderSpec};
                let limit = u32::try_from(a.new_tokens).map_err(|_| "decoder token limit exceeds u32")?;
                let spec = DecoderSpec::from_artifact(&model, limit, a.eos)?;
                let (domain, encoded) = if let Some(f) = &frame {
                    (misaka_palw_tir_lower::attempt_frame::DOMAIN, f.encode(spec.digest().as_array())?)
                } else {
                    (DOMAIN, spec.encode())
                };
                let frame_hash = blake2b_simd::Params::new().key(domain).hash(&encoded);
                let digest = frame_hash.to_hex().to_string();
                if let Some(expected) = &a.expect_decoder
                    && expected != &digest
                {
                    return Err(format!("decoder specification mismatch: expected {expected}, loaded {digest}"));
                }
                if let Some(id) = &a.expect_registered_class {
                    spec.verify_registered_frame(&model, id, frame_hash.as_array(), &encoded)?;
                }
                let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
                let mut description = serde_json::json!({
                    "domain": std::str::from_utf8(domain).unwrap(), "digest": digest, "canonical_hex": hex(&encoded),
                    "program_blake2b512": hex(&spec.program_digest), "inventory_root": hex(&spec.inventory_root),
                    "inventory_leaves": spec.inventory_leaves, "tokenizer_id": hex(&spec.tokenizer_id),
                    "max_new_tokens": spec.max_new_tokens, "eos": spec.eos, "block": spec.block, "layer": spec.layer,
                    "node": spec.node, "slot": spec.slot, "width": spec.width
                });
                if let Some(f) = &frame {
                    if a.describe_decoder && model.layout()?.is_some() {
                        let layout = &model.header().layout;
                        let base = spec.encode();
                        let disclosure = misaka_palw_tir_exec::node::decoder_spec::hex64_program_disclosure(layout, &base, &encoded)?;
                        description["hex64_program_disclosure_hex"] = hex(&disclosure).into();
                    }
                    description["decoder_digest"] = spec.digest().to_hex().to_string().into();
                    description["attempt_frame"] = serde_json::json!(f);
                }
                if a.describe_decoder {
                    return Ok(description);
                }
                Some(description)
            } else {
                None
            };
            let mut result = run_loaded(
                a,
                model.plan(),
                model.params(),
                model.header(),
                spec.as_ref(),
                frame.as_ref(),
                t0,
                control,
                projection,
                || model.check_weights_unmodified(),
            )?;
            if let Some(spec) = spec {
                result["decoder_spec"] = spec;
            }
            let Some(budget) = a.weight_budget_bytes else {
                return Ok(result);
            };
            let stats = model.residency_stats().ok_or("requested streamed weights were not activated")?;
            result["weights"] = serde_json::json!({
                "budget_bytes": budget.get(), "pinned_bytes": stats.pinned_bytes, "floor_bytes": stats.floor_bytes,
                "projection_read_bytes": stats.projection_read_bytes, "routed_read_bytes": stats.routed_bytes_read,
                "projection_cache_limit_bytes": a.projection_cache_bytes, "projection_cache_bytes": stats.projection_cache_bytes,
                "projection_served_from_cache_bytes": stats.projection_served_from_cache_bytes,
                "pin_below_bytes": tiers.pin_below_bytes, "routed_hits": stats.hits, "routed_misses": stats.misses,
                "routed_evictions": stats.evictions, "routed_capacity_bytes": stats.routed_capacity_bytes,
                "resident_routed_bytes": stats.resident_routed_bytes, "whole_reads": stats.whole_reads
            });
            return Ok(result);
        }
        #[cfg(not(feature = "node-runtime"))]
        return Err("weight budgets and decoder specifications require the node-runtime build feature".into());
    }
    control.check()?;
    let c = PalwTirContainerV1::open(&a.artifact).map_err(|e| e.to_string())?;
    control.check()?;
    let weight_bytes =
        c.header.tensors.iter().try_fold(0u64, |sum, e| sum.checked_add(e.bytes)).ok_or("resident weight byte count overflow")?;
    if let Some(limit) = a.resident_weight_limit_bytes {
        if weight_bytes > limit {
            return Err(format!("resident weights require {weight_bytes} bytes, configured limit is {limit}"));
        }
    }
    let plan = TirPlan::compile(&c.program).map_err(|e| e.to_string())?;
    let mut xp = TirParams::new(&plan);
    for e in &c.header.tensors {
        control.check()?;
        let dtype = c.program.params[e.param as usize].dtype;
        let bytes = usize::try_from(e.bytes).map_err(|_| "tensor exceeds address space")?;
        let mut buf = misaka_palw_tir_exec::Buf::try_zeros(dtype, bytes / dtype.width()).map_err(|err| {
            format!(
                "cannot allocate {bytes} bytes for resident tensor {} at layer {:?}: {err}",
                c.program.params[e.param as usize].name, e.layer
            )
        })?;
        let dst = buf.native_bytes_mut();
        c.read_tensor_into_checked(e.param, e.layer, dst, || control.check().map_err(std::io::Error::other))
            .map_err(|e| e.to_string())?;
        #[cfg(target_endian = "big")]
        for element in dst.chunks_exact_mut(dtype.width()) {
            element.reverse();
        }
        let data = ParamData::from_buf(buf).map_err(|e| e.to_string())?;
        xp.insert(&plan, e.param, e.layer, data).map_err(|e| e.to_string())?;
    }
    eprintln!("[{:>6.1}s] loaded {} tensors", t0.elapsed().as_secs_f64(), c.header.tensors.len());
    let mut report = run_loaded(a, &plan, &xp, &c.header, None, None, t0, control, projection, || Ok(()))?;
    if let Some(limit) = a.resident_weight_limit_bytes {
        report["resident_weights"] = serde_json::json!({"payload_bytes": weight_bytes, "limit_bytes": limit});
    }
    Ok(report)
}

struct BudgetWriter<W> {
    error: &'static str,
    inner: W,
    remaining: u64,
}
impl<W: Write> Write for BudgetWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(std::io::Error::other(self.error));
        }
        let written = self.inner.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
enum ReadoutIo<'a> {
    Write(BudgetWriter<tempfile::NamedTempFile>, &'a Path),
    Replay(BufReader<InputFile>, Vec<u8>),
}

struct ReadoutFile<'a> {
    source: misaka_palw_tir_exec::readout::DecoderReadout,
    io: ReadoutIo<'a>,
    row: Vec<u8>,
    rows: u64,
}

fn output_location(path: &Path) -> Result<PathBuf, String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Ok(dir.canonicalize().map_err(|e| e.to_string())?.join(path.file_name().ok_or("missing filename")?))
}

fn separate_output<'a>(dest: &Path, inputs: impl IntoIterator<Item = &'a Path>, label: &str) -> Result<PathBuf, String> {
    let output = output_location(dest)?;
    for input in inputs {
        if output_location(input)? == output || input.canonicalize().is_ok_and(|p| p == output) {
            return Err(format!("{label} must have a separate output path"));
        }
    }
    Ok(output)
}

impl<'a> ReadoutFile<'a> {
    fn open(dest: &'a Path, plan: &TirPlan, args: &Args, prompts: &Path) -> Result<Self, String> {
        let others = [Some(args.artifact.as_path()), Some(prompts), args.out.as_deref(), args.attempt_frame.as_deref()];
        let output = separate_output(dest, others.into_iter().flatten(), "Readout")?;
        let source = misaka_palw_tir_exec::readout::DecoderReadout::resolve(plan).map_err(|e| e.to_string())?;
        let file = tempfile::NamedTempFile::new_in(output.parent().ok_or("missing output directory")?).map_err(|e| e.to_string())?;
        Ok(Self {
            source,
            io: ReadoutIo::Write(
                BudgetWriter {
                    error: "job output byte budget exceeded",
                    inner: file,
                    remaining: args.output_budget_bytes.unwrap_or(u64::MAX),
                },
                dest,
            ),
            row: Vec::new(),
            rows: 0,
        })
    }

    fn replay(
        path: &Path,
        plan: &TirPlan,
        tokenizer_id: &[u8; 64],
        submitted: &serde_json::Value,
        control: &ExecutionControl,
    ) -> Result<Self, String> {
        let source = misaka_palw_tir_exec::readout::DecoderReadout::resolve(plan).map_err(|e| e.to_string())?;
        let rows = submitted["rows"].as_u64().ok_or("invalid producer Readout row count")?;
        if &Self::metadata(&source, plan, tokenizer_id, rows) != submitted {
            return Err("producer Readout coordinates differ from loaded model".into());
        }
        let file = InputFile::open(path, control).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self { source, io: ReadoutIo::Replay(BufReader::new(file), Vec::new()), row: Vec::new(), rows: 0 })
    }

    fn step(
        &mut self,
        exec: &mut DecoderSession<'_>,
        token: u32,
        record: usize,
        trace: &mut dyn misaka_palw_tir_exec::StepSink,
    ) -> Result<(), String> {
        let pos = exec.pos();
        exec.step_with_readout(&self.source, token, &mut self.row, trace).map_err(|e| e.to_string())?;
        self.commit_row(record, pos)
    }

    fn commit_row(&mut self, record: usize, pos: u32) -> Result<(), String> {
        match &mut self.io {
            ReadoutIo::Write(file, _) => file.write_all(&self.row).map_err(|e| e.to_string())?,
            ReadoutIo::Replay(reader, expected) => {
                expected.resize(self.row.len(), 0);
                reader.read_exact(expected).map_err(|e| format!("Readout record {record}, position {pos}: {e}"))?;
                if let Some(byte) = self.row.iter().zip(expected.iter()).position(|(a, b)| a != b) {
                    let lane = byte / 4;
                    let value = |row: &[u8]| i32::from_le_bytes(row[4 * lane..4 * lane + 4].try_into().expect("complete i32 lane"));
                    return Err(format!(
                        "Readout mismatch at record {record}, position {pos}, slot {}, lane {lane}: submitted {}, replay {}",
                        self.source.slot,
                        value(expected),
                        value(&self.row)
                    ));
                }
            }
        }
        self.rows += 1;
        Ok(())
    }

    fn metadata(
        src: &misaka_palw_tir_exec::readout::DecoderReadout,
        plan: &TirPlan,
        tokenizer_id: &[u8; 64],
        rows: u64,
    ) -> serde_json::Value {
        serde_json::json!({
            "profile": "final-layer-carry0-per-decision-i32le-v1",
            "program_blake2b512": misaka_palw_tir_lower::artifact::program_digest(&plan.program),
            "tokenizer_id": tokenizer_id.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            "block": src.block, "layer": src.layer, "node": src.node, "slot": src.slot,
            "width": src.width, "rows": rows
        })
    }

    fn finish(self, plan: &TirPlan, tokenizer_id: &[u8; 64]) -> Result<serde_json::Value, String> {
        match self.io {
            ReadoutIo::Write(file, dest) => {
                file.inner.persist(dest).map_err(|e| e.to_string())?;
            }
            ReadoutIo::Replay(mut reader, _) => {
                if reader.read(&mut [0]).map_err(|e| e.to_string())? != 0 {
                    return Err("trailing Readout bytes after final decision".into());
                }
            }
        }
        Ok(Self::metadata(&self.source, plan, tokenizer_id, self.rows))
    }
}

#[cfg(feature = "node-runtime")]
fn compare_trace(
    record: usize,
    position: u32,
    submitted: Option<&serde_json::Value>,
    replay: &serde_json::Value,
) -> Result<(), String> {
    if submitted == Some(replay) {
        return Ok(());
    }
    let field = match submitted {
        None => "missing position",
        Some(entry) => ["position", "tiles", "root", "readout_first_tile"]
            .into_iter()
            .find(|field| entry.get(*field) != replay.get(*field))
            .unwrap_or("unexpected fields"),
    };
    Err(format!("Trace mismatch at record {record}, position {position}: {field}"))
}

#[cfg(feature = "node-runtime")]
fn compare_work(record: usize, submitted: &serde_json::Value, replay: &serde_json::Value) -> Result<(), String> {
    if submitted == replay {
        return Ok(());
    }
    for (index, tree) in ["Input", "Answer", "Readout", "Trace"].iter().enumerate() {
        for (field, label) in [("counts", "count"), ("roots", "root")] {
            if submitted[field].get(index) != replay[field].get(index) {
                return Err(format!("{tree} {label} mismatch at record {record}, replay {}", replay[field][index]));
            }
        }
    }
    for field in ["codec", "stop", "ticket", "fixed_target_decimal", "ticket_meets_target"] {
        if submitted.get(field) != replay.get(field) {
            return Err(format!("{field} mismatch at record {record}, replay {}", replay[field]));
        }
    }
    Err(format!("unexpected work fields or array length at record {record}"))
}

fn check_decision(expected: Option<&[u32]>, record: usize, decision: usize, observed: Option<u32>) -> Result<(), String> {
    if let Some(tokens) = expected {
        let submitted = tokens.get(decision).copied();
        if submitted != observed {
            let label = |token: Option<u32>| token.map_or_else(|| "end".to_owned(), |id| id.to_string());
            return Err(format!(
                "generated token mismatch at record {record}, decision {decision}: submitted {}, replay {}",
                label(submitted),
                label(observed)
            ));
        }
    }
    Ok(())
}

fn greedy(exec: &DecoderSession<'_>) -> u32 {
    let (_, logits) = exec.logits();
    let mut best = 0;
    for i in 1..logits.len() {
        if logits.get(i) > logits.get(best) {
            best = i;
        }
    }
    best as u32
}

#[cfg(feature = "node-runtime")]
fn report_record_resources(
    a: &Args,
    completed: usize,
    total: usize,
    start: Instant,
    first_token: Option<(Instant, Instant, &str)>,
    records: Option<&job_output::Records>,
    readout: Option<&ReadoutFile<'_>>,
    projection: Option<&DecoderProjection>,
) {
    if !a.record_resources {
        return;
    }
    let gpu = a.metal_buffer_bytes.and_then(|_| misaka_palw_tir_exec::fused::metal::metal_device_memory());
    let sample = serde_json::json!({
        "completed_records": completed, "total_records": total, "elapsed_ms": start.elapsed().as_millis(),
        "first_token": first_token.map(|(record_start, at, source)| serde_json::json!({
            "record_elapsed_us": at.duration_since(record_start).as_micros(),
            "worker_elapsed_us": at.duration_since(start).as_micros(), "source": source
        })),
        "role": if a.replay_readout.is_some() { "panel" } else { "producer" },
        "process_memory": misaka_palw_tir_exec::node::process_memory::sample(),
        "projection_process_memory": projection.and_then(DecoderProjection::process_memory),
        "metal_allocated_bytes": gpu.map(|m| m.allocated_bytes),
        "staged_report": records.and_then(job_output::Records::storage_sample),
        "staged_readout": readout.and_then(|rows| match &rows.io {
            ReadoutIo::Write(writer, _) => job_output::file_storage(writer.inner.as_file(), 0),
            ReadoutIo::Replay(..) => None,
        }),
    });
    eprintln!("decoder resources {sample}");
}

#[cfg(feature = "node-runtime")]
fn attach_file_kv<'a>(
    exec: DecoderSession<'a>,
    positions: u32,
    host: u64,
    disk: u64,
    args: &Args,
    control: &ExecutionControl,
) -> Result<(DecoderSession<'a>, impl Send + Sync + use<>), String> {
    let kv = (args.host_pool_bytes.is_some() || args.scratch_pool_bytes.is_some())
        .then(|| misaka_palw_tir_exec::node::qf1::kv_spill_capacity(exec.plan(), positions))
        .transpose()
        .map_err(|e| e.to_string())?;
    let host_lease = if let Some(kv) = &kv
        && args.host_pool_bytes.is_some()
    {
        Some(misaka_palw_tir_exec::node::memory::standalone_decoder_kv_lease(kv.host_payload_bytes)?)
    } else {
        None
    };
    let scratch_lease =
        if let (Some(kv), Some(directory), Some(capacity)) = (kv, &args.scratch_pool_directory, args.scratch_pool_bytes) {
            let signal = control.clone();
            Some(
                misaka_palw_tir_exec::shared_pool::reserve_scratch(
                    directory,
                    capacity,
                    kv.disk_bytes,
                    std::sync::Arc::new(move || signal.check()),
                )
                .map_err(|e| {
                    report_pool_refusal(args, "kv_reservation", &e);
                    format!("KV scratch reservation: {e}")
                })?,
            )
        } else {
            None
        };
    let exec = exec
        .with_file_kv(positions, host, disk, &|| {
            control.check().map_err(|e| misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, e))
        })
        .map_err(|e| e.to_string())?;
    Ok((exec, (host_lease, scratch_lease)))
}

fn run_loaded(
    a: &Args,
    plan: &TirPlan,
    xp: &TirParams<'_>,
    header: &misaka_palw_tir_artifact::PalwTirContainerHeaderV1,
    decoder_spec: Option<&serde_json::Value>,
    frame: Option<&AttemptFrame>,
    t0: Instant,
    control: &ExecutionControl,
    projection: Option<&DecoderProjection>,
    check_weights: impl Fn() -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    use misaka_palw_tir_exec::kernels::matmul::{ProjectionKernel, ScalarProjection};
    let scalar = ScalarProjection::default();
    let kernel: Option<&dyn ProjectionKernel> =
        if a.scalar_cpu { Some(&scalar) } else { projection.map(|p| p as &dyn ProjectionKernel) };
    let vocab = plan.program.token_bound;
    if a.checkpoint_budget_bytes.is_some() && a.save_prefill.is_none() && a.save_decode.is_none() {
        return Err("checkpoint budget requires a checkpoint destination".into());
    }
    if a.eos.is_some_and(|id| id >= vocab) {
        return Err("EOS outside vocabulary".into());
    }
    if let (Some(sp), Some(lp)) = (&a.sequences, &a.logits_out) {
        let meta: serde_json::Value = serde_json::from_str(&header.meta).unwrap_or(serde_json::Value::Null);
        let scale = meta["logits_scale"].as_f64();
        if !a.integer_logits && scale.is_none() {
            return Err("the artifact's provenance carries no logits_scale".into());
        }
        let mut spool_remaining = a.input_spool_bytes.unwrap_or(u64::MAX);
        let mut seqs = record_index::open(sp, a, control, &mut spool_remaining)?.records;
        // Validated logits have a fixed shape, independent of the input token bound.
        let program = &plan.program;
        let logits_lanes = program.blocks[program.schedule.post as usize].nodes[program.logits as usize].out.elements_at(1);
        if let Some(mut remaining) = a.output_budget_bytes {
            let row_bytes = logits_lanes.checked_mul(if a.integer_logits { 8 } else { 4 }).ok_or("logits row byte count overflow")?;
            for index in 0..seqs.len() {
                let sequence: Vec<serde::de::IgnoredAny> = seqs.parse(index, control)?;
                let required = row_bytes.checked_mul(sequence.len() as u64).ok_or("logits sequence byte count overflow")?;
                remaining = remaining.checked_sub(required).ok_or_else(|| {
                    format!("logits output byte budget exceeded before execution: sequence {index} needs {required} bytes, {remaining} remaining")
                })?;
            }
        }
        let parent = lp.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        let mut output = BufWriter::new(file.as_file_mut());
        #[cfg(feature = "node-runtime")]
        let (mut peak_kv_host, mut peak_kv_disk, mut paged_sequences) = (0u64, 0u64, 0usize);
        let (mut n, t1) = (0usize, Instant::now());
        for index in 0..seqs.len() {
            #[cfg(all(feature = "node-runtime", feature = "metal", target_os = "macos"))]
            let mut registration_marker = 0;
            #[cfg(all(feature = "node-runtime", feature = "metal", target_os = "macos"))]
            let _registration =
                a.metal_shared_weights.then(|| misaka_palw_tir_exec::fused::metal::RegistrationJob::enter(&mut registration_marker));
            let sequence = seqs.parse(index, control)?;
            let ids = token_ids(&sequence, vocab)?;
            #[cfg(feature = "node-runtime")]
            let _kv_leases;
            let mut exec = TirExecutor::new(plan, xp).map_err(|e| e.to_string())?;
            exec.set_fused(a.metal_buffer_bytes.is_some());
            if let Some(kernel) = kernel {
                exec.set_projection_kernel(kernel);
            }
            let mut exec = DecoderSession::new(exec);
            #[cfg(feature = "node-runtime")]
            if let (Some(host), Some(disk)) = (a.kv_host_bytes, a.kv_disk_bytes)
                && !ids.is_empty()
            {
                let positions = u32::try_from(ids.len()).map_err(|_| "KV position count overflow")?;
                (exec, _kv_leases) = attach_file_kv(exec, positions, host, disk, a, control)?;
            }
            for t in ids {
                exec.step(t, &mut control.observe(&mut NoSink)).map_err(|e| e.to_string())?;
                let (_, l) = exec.logits();
                if l.len() as u64 != logits_lanes {
                    return Err("computed logits width differs from the declared output shape".into());
                }
                for lane in 0..l.len() {
                    let x = l.get(lane);
                    if a.integer_logits {
                        let n = i64::try_from(x).map_err(|_| "integer logit exceeds i64")?;
                        output.write_all(&n.to_le_bytes())
                    } else {
                        output.write_all(&((x as f64 * scale.unwrap()) as f32).to_le_bytes())
                    }
                    .map_err(|e| e.to_string())?;
                }
                n += 1;
            }
            #[cfg(feature = "node-runtime")]
            if let Some(usage) = exec.kv_usage() {
                peak_kv_host = peak_kv_host.max(usage.capacity.host_payload_bytes);
                peak_kv_disk = peak_kv_disk.max(usage.capacity.disk_bytes);
                paged_sequences += 1;
            }
        }
        output.flush().map_err(|e| e.to_string())?;
        drop(output);
        check_weights()?;
        control.check()?;
        file.persist(lp).map_err(|e| e.to_string())?;
        eprintln!(
            "[{:>6.1}s] {n} positions teacher-forced ({:.2}/s) -> {}",
            t0.elapsed().as_secs_f64(),
            n as f64 / t1.elapsed().as_secs_f64(),
            lp.display()
        );
        let mut report = serde_json::json!({
            "positions": n, "logits_scale": scale, "encoding": if a.integer_logits { "i64le" } else { "f32le" }
        });
        #[cfg(feature = "node-runtime")]
        if a.kv_disk_bytes.is_some() {
            report["file_kv"] = serde_json::json!({
                "sequences": paged_sequences, "peak_host_payload_bytes": peak_kv_host, "peak_file_bytes": peak_kv_disk,
            });
        }
        if a.scalar_cpu {
            report["scalar_projection_calls"] = scalar.completed_calls().into();
        }
        return Ok(report);
    }
    let prompts = a.prompts.as_ref().ok_or("--prompts (or --sequences with --logits-out)")?;
    let spool_budget = a.input_spool_bytes.unwrap_or(u64::MAX);
    let mut spool_remaining = spool_budget;
    let submitted = record_index::open(prompts, a, control, &mut spool_remaining)?;
    let mut recs = submitted.records;
    #[cfg(feature = "node-runtime")]
    let mut restored_positions = 0usize;
    let (mut prefill_n, mut prefill_s, mut decode_n, mut decode_s) = (0usize, 0f64, 0usize, 0f64);
    #[cfg(feature = "node-runtime")]
    let mut kv_usage = Vec::new();
    let mut out = Vec::new();
    let (mut same, mut total) = (0usize, 0usize);
    let mut readout = a.readout_out.as_ref().map(|path| ReadoutFile::open(path, plan, a, prompts)).transpose()?;
    if let Some(path) = &a.replay_readout {
        if submitted.decoder_spec.as_ref() != decoder_spec || decoder_spec.is_none() {
            return Err("producer report does not name the expected decoder specification".into());
        }
        readout = Some(ReadoutFile::replay(path, plan, &header.tokenizer_id, &submitted.readout, control)?);
    }
    job_input::check(a, &mut recs, frame, readout.as_ref(), vocab, plan.program.history_bound, control, &mut spool_remaining)?;
    let mut staged_records = if a.publish_job.is_some() {
        Some(
            job_output::Records::open(a.out.as_deref().ok_or("missing staged report path")?, a.output_budget_bytes)
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let mut opened: Vec<serde_json::Value> = Vec::new();
    #[cfg(feature = "node-runtime")]
    let trace_key = if a.trace_positions {
        let hex = a.expect_decoder.as_ref().ok_or("tracing requires a fixed decoder")?;
        let mut bytes = [0; 64];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| "invalid decoder digest")?;
        }
        Some(bytes)
    } else {
        None
    };
    #[cfg(feature = "node-runtime")]
    let mut batch = a
        .batch_checkpoints
        .as_ref()
        .map(|dir| checkpoint::Batch::open(dir, a.batch_checkpoint_bytes.unwrap_or(u64::MAX), control))
        .transpose()
        .map_err(|e| e.to_string())?;
    #[cfg(feature = "node-runtime")]
    let initial_cache_remaining = batch.as_ref().map_or(0, |cache| cache.remaining);
    let explicit_checkpoint =
        a.save_prefill.is_some() || a.save_decode.is_some() || a.resume_prefill.is_some() || a.resume_decode.is_some();
    if a.checkpoint_record.is_some_and(|n| !explicit_checkpoint || n >= recs.len())
        || (explicit_checkpoint && recs.len() != 1 && a.checkpoint_record.is_none())
    {
        return Err("select one checkpoint record in the batch".into());
    }
    let record_count = recs.len();
    #[cfg(feature = "node-runtime")]
    let mut first_token = None;
    for record in 0..record_count {
        #[cfg(feature = "node-runtime")]
        report_record_resources(
            a,
            record,
            record_count,
            t0,
            first_token.take(),
            staged_records.as_ref(),
            readout.as_ref(),
            projection,
        );
        #[cfg(feature = "node-runtime")]
        let record_start = Instant::now();
        #[cfg(all(feature = "node-runtime", feature = "metal", target_os = "macos"))]
        let mut registration_marker = 0;
        #[cfg(all(feature = "node-runtime", feature = "metal", target_os = "macos"))]
        let _registration =
            a.metal_shared_weights.then(|| misaka_palw_tir_exec::fused::metal::RegistrationJob::enter(&mut registration_marker));
        let parsed: serde_json::Value = recs.parse(record, control)?;
        let r = &parsed;
        let job = token_ids(&r[if frame.is_some() && a.replay_readout.is_some() { "job_input_ids" } else { "input_ids" }], vocab)?;
        let framed = frame
            .map(|f| f.render(r["attempt"].as_str().ok_or("missing job attempt")?, &job, a.new_tokens, plan.program.history_bound))
            .transpose()?;
        let ids = framed.as_deref().unwrap_or(&job);
        if ids.is_empty() {
            return Err("empty generation prompt".into());
        }
        #[cfg(feature = "node-runtime")]
        let mut work = if let Some(_frame) = frame {
            let hex = r["attempt"].as_str().ok_or("missing job attempt")?;
            let mut attempt = [0; 32];
            for (i, b) in attempt.iter_mut().enumerate() {
                *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| "invalid attempt")?;
            }
            Some(misaka_palw_tir_exec::node::decoder_work::DecoderWork::new(
                attempt,
                trace_key.ok_or("missing decoder digest")?,
                &ids,
                readout.as_ref().ok_or("missing work Readout")?.source.width,
            )?)
        } else {
            None
        };
        let selected = explicit_checkpoint && a.checkpoint_record.unwrap_or(0) == record;
        let start_row = readout.as_ref().map_or(0, |w| w.rows);
        #[cfg(feature = "node-runtime")]
        let cached = batch.as_ref().map(|cache| cache.location(a, r, ids));
        #[cfg(feature = "node-runtime")]
        let exists = cached.as_ref().map(|(path, _)| path.try_exists()).transpose().map_err(|e| e.to_string())?.unwrap_or(false);
        #[cfg(feature = "node-runtime")]
        let reuse = exists && !selected && !a.open_trace_tile.iter().any(|&[r, _, _]| r as usize == record);
        #[cfg(feature = "node-runtime")]
        if let Some(writer) = &readout {
            let remaining = batch.as_ref().filter(|_| !exists).map(|cache| cache.remaining);
            checkpoint::check_record_space(a, plan, ids.len(), writer.source.width, remaining, selected)?;
        }
        // Release the KV reservations after the executor drops the pager.
        #[cfg(feature = "node-runtime")]
        let _kv_leases;
        let mut exec = TirExecutor::new(plan, xp).map_err(|e| e.to_string())?;
        exec.set_fused(a.metal_buffer_bytes.is_some());
        if let Some(kernel) = kernel {
            exec.set_projection_kernel(kernel);
        }
        let mut exec = DecoderSession::new(exec);
        #[cfg(feature = "node-runtime")]
        if let (Some(host), Some(disk)) = (a.kv_host_bytes, a.kv_disk_bytes)
            && !reuse
        {
            let positions = ids
                .len()
                .checked_add(a.new_tokens.saturating_sub(1))
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("KV position count overflow")?;
            (exec, _kv_leases) = attach_file_kv(exec, positions, host, disk, a, control)?;
        }
        let tp = Instant::now();
        let mut positions = Vec::<serde_json::Value>::new();
        let expected_trace = r.get("trace_positions").and_then(|v| v.as_array());
        if a.replay_readout.is_some() && a.trace_positions != r.get("trace_positions").is_some() {
            return Err(format!("trace mode differs from producer at record {record}"));
        }
        let expected_answer = a.replay_readout.as_ref().map(|_| token_ids(&r["generated"], vocab)).transpose()?;
        let checked_token = |token, decision| -> Result<u32, String> {
            check_decision(expected_answer.as_deref(), record, decision, Some(token))?;
            if Some(token) == a.eos || decision + 1 == a.new_tokens {
                check_decision(expected_answer.as_deref(), record, decision + 1, None)?;
            }
            Ok(token)
        };
        let mut out_ids = Vec::new();
        #[cfg(feature = "node-runtime")]
        let mut capture = selected.then(|| checkpoint::Capture::new(a, r, ids, start_row)).flatten();
        #[cfg(feature = "node-runtime")]
        let mut completed = if !exists {
            cached.as_ref().map(|(path, key)| {
                checkpoint::Capture::completed(path.clone(), key.clone(), start_row, batch.as_ref().unwrap().remaining)
            })
        } else {
            None
        };
        #[cfg(feature = "node-runtime")]
        if selected {
            if a.prefill_position.is_some_and(|p| p.get() as usize >= ids.len())
                || a.decode_decision.is_some_and(|n| n.get() as usize > a.new_tokens)
            {
                return Err("checkpoint requires a single record and a reachable position".into());
            }
        }
        #[cfg(feature = "node-runtime")]
        let snapshot = if reuse {
            cached.as_ref().map(|(path, key)| (path, key.clone()))
        } else if selected {
            a.resume_prefill
                .as_ref()
                .or(a.resume_decode.as_ref())
                .map(|path| (path, checkpoint::binding(a, r, ids, a.resume_decode.is_some())))
        } else {
            None
        };
        #[cfg(feature = "node-runtime")]
        if let Some((path, key)) = snapshot {
            let writer = readout.as_mut().ok_or("checkpoint requires Readout")?;
            let width = writer.source.width;
            let mut restore = |pos: u32, entry: serde_json::Value, decision: Option<(u32, &[u8])>| -> Result<(), String> {
                if a.replay_readout.is_some() {
                    compare_trace(record, pos, expected_trace.and_then(|t| t.get(pos as usize)), &entry)?;
                }
                let row = if let Some((id, bytes)) = decision {
                    if id >= vocab || out_ids.last().is_some_and(|last| Some(*last) == a.eos) {
                        return Err("invalid restored decision sequence".into());
                    }
                    out_ids.push(checked_token(id, out_ids.len())?);
                    if a.record_resources && out_ids.len() == 1 {
                        first_token = Some((record_start, Instant::now(), "restored"));
                    }
                    writer.row.clear();
                    writer.row.extend_from_slice(bytes);
                    writer.commit_row(record, pos)?;
                    for snapshot in [&mut capture, &mut completed].into_iter().flatten() {
                        snapshot.record_restored_row(bytes);
                    }
                    Some((entry["readout_first_tile"].as_u64().ok_or("missing Readout tile")?, bytes))
                } else {
                    None
                };
                work.as_mut().ok_or("checkpoint requires work")?.position(
                    pos,
                    entry["tiles"].as_u64().ok_or("missing tiles")?,
                    entry["root"].as_str().ok_or("missing root")?.parse().map_err(|_| "invalid restored root")?,
                    row,
                )?;
                positions.push(entry);
                Ok(())
            };
            exec = checkpoint::load(
                path,
                &key,
                ids.len(),
                (reuse || a.resume_decode.is_some()).then_some(a.new_tokens),
                reuse,
                width,
                exec,
                control,
                &mut restore,
            )
            .map_err(|e| format!("restoring record {record} from {}: {e}", path.display()))?;
            if reuse && (out_ids.len() != a.new_tokens && out_ids.last().copied() != a.eos) {
                return Err("incomplete decision sequence in completed batch record".into());
            }
            if selected
                && (a.decode_decision.is_some_and(|n| n.get() as usize <= out_ids.len())
                    || a.prefill_position.is_some_and(|n| n.get() <= exec.pos()))
            {
                return Err("new checkpoint must follow the restored position".into());
            }
            if a.open_trace_tile.iter().any(|&[r, p, _]| r as usize == record && p < exec.pos()) {
                return Err("requested opening precedes resumed position".into());
            }
            if reuse {
                eprintln!("restored batch record={record}");
            } else if !out_ids.is_empty() {
                eprintln!("resumed decoder decisions={}", out_ids.len());
            } else {
                eprintln!("resumed decoder prefill positions={}", exec.pos());
            }
        }
        // A completed batch record has its committed Trace and rows, with no live executor history.
        let resumed = positions.len().max(exec.pos() as usize);
        #[cfg(feature = "node-runtime")]
        {
            restored_positions += resumed;
        }
        let mut step = |exec: &mut DecoderSession<'_>, token, decision, generated: &[u32]| -> Result<(), String> {
            let run = |exec: &mut DecoderSession<'_>,
                       readout: &mut Option<ReadoutFile<'_>>,
                       trace: &mut dyn misaka_palw_tir_exec::StepSink| {
                let mut sink = control.observe(trace);
                if decision && let Some(writer) = readout {
                    writer.step(exec, token, record, &mut sink)
                } else {
                    exec.step(token, &mut sink).map_err(|e| e.to_string())
                }
            };
            #[cfg(feature = "node-runtime")]
            if let Some(key) = &trace_key {
                let pos = exec.pos();
                use misaka_palw_tir_exec::node::decoder_trace::{DecoderPositionTrace, verify_readout_tile, verify_tile};
                let mut trace = DecoderPositionTrace::new(pos);
                let start = a.open_trace_tile.partition_point(|&[r, p, _]| (r as usize, p) < (record, pos));
                for &[_, _, index] in a.open_trace_tile[start..].iter().take_while(|[r, p, _]| *r as usize == record && *p == pos) {
                    let count = expected_trace
                        .and_then(|v| v.get(positions.len()))
                        .and_then(|entry| entry["tiles"].as_u64())
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or("invalid producer tile count")?;
                    trace.request_tile(count, index).map_err(|e| e.to_string())?;
                }
                if decision {
                    trace.observe_readout(
                        misaka_palw_tir_exec::readout::DecoderReadout::resolve(exec.plan()).map_err(|e| e.to_string())?.slot,
                    );
                }
                run(exec, &mut readout, &mut trace)?;
                let (tiles, root) = trace.commitment(key).map_err(|e| e.to_string())?;
                let mut entry = serde_json::json!({"position": pos, "tiles": tiles, "root": root.to_string()});
                if decision {
                    entry["readout_first_tile"] = trace.readout_first_tile().ok_or("missing decoder Readout in Trace")?.into();
                }
                if let Some(job) = &mut work {
                    let row = trace.readout_first_tile().zip(readout.as_ref().map(|r| r.row.as_slice()));
                    job.position(pos, tiles, root, row)?;
                }
                if a.replay_readout.is_some() {
                    compare_trace(record, pos, expected_trace.and_then(|list| list.get(positions.len())), &entry)?;
                }
                let first_readout = trace.readout_first_tile();
                for result in trace.into_openings() {
                    let (index, proof) = result.map_err(|e| e.to_string())?;
                    let readout_tile = first_readout.and_then(|first| u64::from(index).checked_sub(first));
                    let bytes = verify_tile(key, pos, index, root, &proof).map_err(|e| e.to_string())?;
                    if let (Some(offset), Some(rows)) = (readout_tile, &readout)
                        && offset < u64::from(rows.source.width).div_ceil(64)
                    {
                        let lane = offset as u32 * 64;
                        let from = lane as usize * 4;
                        let to = rows.row.len().min(from + 256);
                        verify_readout_tile(key, pos, index, root, &proof, &rows.source, lane, &rows.row[from..to])
                            .map_err(|e| e.to_string())?;
                    }
                    opened.push(serde_json::json!({
                        "record": record, "position": pos, "index": index, "tiles": tiles,
                        "tile_hex": bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                        "siblings": proof.siblings.iter().map(ToString::to_string).collect::<Vec<_>>()
                    }));
                }
                positions.push(entry);
                for snapshot in [&mut capture, &mut completed].into_iter().flatten() {
                    snapshot
                        .observe(
                            exec,
                            &positions,
                            generated,
                            decision,
                            |token| checked_token(token, generated.len()),
                            readout.as_ref().ok_or("missing Readout")?,
                            control,
                        )
                        .map_err(|e| e.to_string())?;
                }
                if a.progress_every.is_some_and(|every| exec.pos().is_multiple_of(every.get())) {
                    eprintln!("decoder progress record={record} positions={}", exec.pos());
                }
                return Ok(());
            }
            run(exec, &mut readout, &mut NoSink)
        };
        for (i, &t) in ids.iter().enumerate().skip(resumed) {
            step(&mut exec, t, i + 1 == ids.len() && a.new_tokens > 0, &out_ids)?;
        }
        prefill_n += ids.len().saturating_sub(resumed);
        prefill_s += tp.elapsed().as_secs_f64();
        let td = Instant::now();
        while out_ids.len() < a.new_tokens {
            if let Some(&last) = out_ids.last() {
                if Some(last) == a.eos {
                    break;
                }
                step(&mut exec, last, true, &out_ids)?;
                decode_n += 1;
            }
            out_ids.push(checked_token(greedy(&exec), out_ids.len())?);
            #[cfg(feature = "node-runtime")]
            if a.record_resources && out_ids.len() == 1 {
                first_token = Some((record_start, Instant::now(), "generated"));
            }
        }
        check_decision(expected_answer.as_deref(), record, out_ids.len(), None)?;
        decode_s += td.elapsed().as_secs_f64();
        let mut line = format!("{} prompt ids -> {out_ids:?}", ids.len());
        let mut rec = serde_json::json!({ "input_ids": ids, "generated": out_ids });
        #[cfg(feature = "node-runtime")]
        if let Some(work) = work {
            let w = work.finish(&out_ids, a.eos, u32::try_from(a.new_tokens).map_err(|_| "work limit exceeds u32")?)?;
            rec["work"] = serde_json::json!({"codec":"hex64-work-v1", "roots": w.roots.map(|r|r.to_string()), "counts":w.counts,
                "ticket":w.ticket.iter().map(|b|format!("{b:02x}")).collect::<String>(),"stop":if w.eos { "EOS" } else { "LIMIT" }});
            if let Some(target) = a.fixed_target {
                rec["work"]["fixed_target_decimal"] = serde_json::json!(target.to_decimal_string());
                rec["work"]["ticket_meets_target"] = serde_json::json!(target.admits_ticket_be(&w.ticket));
            }
            if a.replay_readout.is_some() {
                compare_work(record, &r["work"], &rec["work"])?;
            }
        }
        if frame.is_some() {
            rec["job_input_ids"] = serde_json::json!(job);
            rec["attempt"] = r["attempt"].clone();
        }
        if a.trace_positions {
            if a.replay_readout.is_some() && expected_trace.map(Vec::len) != Some(positions.len()) {
                return Err(format!("Trace length mismatch at record {record}"));
            }
            rec["trace_positions"] = serde_json::Value::Array(positions);
        }
        if a.compare {
            let want = token_ids(&r["generated"], vocab)?;
            let prefix = out_ids.iter().zip(&want).take_while(|(x, y)| x == y).count();
            same += prefix;
            total += want.len();
            line += &format!(" vs HF {want:?}: {prefix}/{} identical", want.len());
            rec["hf"] = serde_json::json!(want);
            rec["identical_prefix"] = serde_json::json!(prefix);
        }
        eprintln!("[{:>6.1}s] {line}", t0.elapsed().as_secs_f64());
        #[cfg(feature = "node-runtime")]
        if let Some(kv) = exec.kv_usage() {
            kv_usage.push(serde_json::json!({"host_payload_bytes":kv.capacity.host_payload_bytes,"file_bytes":kv.capacity.disk_bytes,"allocated_file_bytes":kv.allocated_file_bytes,"checksum_bytes":kv.capacity.checksum_bytes,"read_bytes":kv.read_bytes,"written_bytes":kv.written_bytes,"verified_rows":kv.verified_rows}));
        }
        #[cfg(feature = "node-runtime")]
        if let Some(snapshot) = completed {
            check_weights()?;
            let bytes = snapshot
                .seal(
                    rec["trace_positions"].as_array().ok_or("missing batch Trace")?,
                    &out_ids,
                    readout.as_ref().ok_or("missing batch Readout")?,
                    &mut exec,
                    control,
                )
                .map_err(|e| e.to_string())?;
            batch.as_mut().unwrap().remaining -= bytes;
            eprintln!("saved batch record={record}");
        }
        #[cfg(feature = "node-runtime")]
        if reuse && a.kv_disk_bytes.is_some() {
            kv_usage.push(serde_json::json!({"restored_complete_record":true}));
        }
        if let Some(records) = &mut staged_records {
            records.append(record, &rec, readout.as_mut()).map_err(|e| e.to_string())?;
        } else {
            out.push(rec);
        }
    }
    #[cfg(feature = "node-runtime")]
    report_record_resources(a, record_count, record_count, t0, first_token, staged_records.as_ref(), readout.as_ref(), projection);
    check_weights()?;
    let pf = prefill_n as f64 / prefill_s.max(1e-9);
    let dc = decode_n as f64 / decode_s.max(1e-9);
    eprintln!("prefill {prefill_n} positions at {pf:.2}/s, decode {decode_n} at {dc:.2}/s");
    let mut report = serde_json::json!({
        "artifact": a.artifact.display().to_string(),
        "identical": same,
        "total": total,
        "prefill_positions_per_s": pf,
        "decode_positions_per_s": dc,
    });
    #[cfg(feature = "node-runtime")]
    if a.record_resources || batch.is_some() || explicit_checkpoint {
        report["position_counts"] = serde_json::json!({
            "executed_prefill": prefill_n,
            "executed_decode": decode_n,
            "restored": restored_positions,
        });
    }
    if a.input_spool_bytes.is_some() || spool_remaining != spool_budget {
        report["input_spooled_bytes"] = (spool_budget - spool_remaining).into();
    }
    if let Some(records) = staged_records {
        records.close().map_err(|e| e.to_string())?;
    } else {
        report["records"] = serde_json::Value::Array(out);
    }
    #[cfg(feature = "node-runtime")]
    if a.kv_disk_bytes.is_some() {
        report["file_kv"] = serde_json::Value::Array(kv_usage);
        if let Some(capacity) = a.scratch_pool_bytes {
            report["scratch_pool_capacity_bytes"] = capacity.get().into();
        }
    }
    #[cfg(feature = "node-runtime")]
    if let Some(cache) = &batch {
        let budget = a.batch_checkpoint_bytes.unwrap_or(u64::MAX);
        report["batch_checkpoints"] = serde_json::json!({
            "budget_bytes": a.batch_checkpoint_bytes,
            "existing_record_bytes": budget - initial_cache_remaining,
            "written_record_bytes": initial_cache_remaining - cache.remaining,
            "retained_record_bytes": budget - cache.remaining,
        });
    }
    if opened.len() != a.open_trace_tile.len() {
        return Err("selected trace position outside replay".into());
    }
    if opened.len() == 1 {
        report["trace_opening"] = opened.pop().expect("one requested opening");
    } else if !opened.is_empty() {
        report["trace_openings"] = opened.into();
    }
    control.check()?;
    if let Some(writer) = readout {
        report["readout"] = writer.finish(plan, &header.tokenizer_id)?;
        if a.replay_readout.is_some() && report["readout"] != submitted.readout {
            return Err("producer Readout coordinates or row count differ from replay".into());
        }
    }
    if a.scalar_cpu {
        report["scalar_projection_calls"] = scalar.completed_calls().into();
    }
    Ok(report)
}

fn main() {
    let mut a = Args::parse();
    a.open_trace_tile.sort_by_key(|c| (c[0], c[1]));
    let start = Instant::now();
    let deadline = a.deadline_ms.map(|ms| start.checked_add(std::time::Duration::from_millis(ms)));
    if deadline == Some(None) {
        eprintln!("decoder deadline outside monotonic clock range");
        std::process::exit(1)
    }
    let control = ExecutionControl::new(deadline.flatten());
    #[cfg(feature = "node-runtime")]
    let mut device_lease = None;
    let result = (|| -> Result<(), String> {
        if a.output_budget_bytes.is_some() && a.publish_job.is_none() && a.sequences.is_none() {
            return Err("output byte budget requires --publish-job or --sequences with --logits-out".into());
        }
        if a.resident_weight_limit_bytes.is_some() && a.uses_node_resources() {
            return Err("--resident-weight-limit-bytes requires resident loading".into());
        }
        if a.managed_execution() && a.prompts.is_none() && a.sequences.is_none() {
            return Err("managed execution requires prompts or teacher-forced sequences".into());
        }
        if a.device_pool_directory.is_some() && a.metal_buffer_bytes.is_none() && a.projection_helper.is_none() {
            return Err("device pool requires a Metal budget or a projection helper".into());
        }
        #[cfg(not(feature = "node-runtime"))]
        if a.uses_node_resources() {
            return Err("managed execution requires the node-runtime build feature".into());
        }
        #[cfg(any(unix, windows))]
        if a.prompts.is_some() || a.sequences.is_some() {
            let signal = control.clone();
            ctrlc::set_handler(move || signal.cancel()).map_err(|e| e.to_string())?;
            control.check()?;
        }
        #[cfg(feature = "node-runtime")]
        let stage = if let Some(dest) = &a.publish_job {
            if let Some(dir) = &a.batch_checkpoints
                && output_location(dir)? == output_location(dest)?
            {
                return Err("batch checkpoints require a directory separate from job publication".into());
            }
            if let Some(path) = a.save_prefill.as_ref().or(a.save_decode.as_ref()) {
                if let Some(dir) = &a.batch_checkpoints
                    && output_location(path)?.parent() == Some(output_location(dir)?.as_path())
                {
                    return Err("save the partial checkpoint outside the dedicated batch record directory".into());
                }
                if output_location(path)? == output_location(dest)? || path.try_exists().map_err(|e| e.to_string())? {
                    return Err("prefill checkpoint requires its own new path".into());
                }
            }
            let dir = publication::stage(dest).map_err(|e| format!("job destination {}: {e}", dest.display()))?;
            #[cfg(unix)]
            if let Some(pool) = &a.retained_pool_directory {
                use std::os::unix::fs::MetadataExt;
                let meta = pool.metadata().map_err(|e| format!("retained pool {}: {e}", pool.display()))?;
                if !meta.is_dir() || meta.dev() != dir.path().metadata().map_err(|e| e.to_string())?.dev() {
                    return Err("retained pool must be a directory on the publication filesystem".into());
                }
            }
            a.out = Some(dir.path().join("report.json"));
            if a.replay_readout.is_none() {
                a.readout_out = Some(dir.path().join("readout.i32le"))
            }
            Some(dir)
        } else {
            None
        };
        if let Some(path) = &a.out {
            let inputs = [
                Some(a.artifact.as_path()),
                a.prompts.as_deref(),
                a.sequences.as_deref(),
                a.logits_out.as_deref(),
                a.replay_readout.as_deref(),
                a.replay_inputs.as_deref(),
                a.attempt_frame.as_deref(),
            ];
            separate_output(path, inputs.into_iter().flatten(), "report")?;
        }
        if let (Some(sequences), Some(logits)) = (&a.sequences, &a.logits_out) {
            separate_output(logits, [a.artifact.as_path(), sequences.as_path()], "logits")?;
        }
        #[cfg(feature = "node-runtime")]
        if let (Some(dir), Some(capacity), Some(budget)) = (&a.device_pool_directory, a.device_pool_bytes, a.metal_buffer_bytes) {
            let signal = control.clone();
            device_lease = Some(
                misaka_palw_tir_exec::shared_pool::reserve_device_checked(
                    dir,
                    capacity,
                    budget.get(),
                    Some(std::sync::Arc::new(move || signal.check())),
                )
                .map_err(|e| {
                    report_pool_refusal(&a, "gpu_admission", &e);
                    format!("GPU admission: {e}")
                })?,
            );
        }
        #[cfg(feature = "node-runtime")]
        let host_pool = if let (Some(dir), Some(capacity)) = (&a.host_pool_directory, a.host_pool_bytes) {
            let signal = control.clone();
            let pool = misaka_palw_tir_exec::node::memory::ProcessMemoryBudget::join_shared_priority(
                capacity,
                dir,
                Some(std::sync::Arc::new(move || signal.check())),
                a.host_pool_priority.unwrap_or_default(),
            )
            .map_err(|e| format!("host admission: {e}"))?;
            let decoder = a.expect_decoder.clone();
            let deadline = a.deadline_ms;
            pool.observe_capacity_refusals(move |stage, held, e| {
                emit_pool_refusal(decoder.as_deref(), deadline, stage, e, Some(held))
            })?;
            Some(pool)
        } else {
            None
        };
        #[cfg(feature = "node-runtime")]
        let projection_workspace = if let (Some(pool), Some(tile)) = (&host_pool, a.projection_tile_bytes) {
            let bytes = misaka_palw_tir_exec::projection_process::workspace_bytes(tile).map_err(|e| e.to_string())?;
            Some(pool.reserve("tir-projection-workspace", bytes)?)
        } else {
            None
        };
        let mut report = run(&a, &control)?;
        #[cfg(feature = "node-runtime")]
        drop(projection_workspace);
        #[cfg(feature = "node-runtime")]
        if let Some(pool) = host_pool {
            let usage = pool.usage();
            report["host_placement"] = serde_json::json!({
                "pool_capacity_bytes": a.host_pool_bytes,
                "worker_peak_reserved_bytes": usage.peak_reserved_bytes,
                "worker_remaining_reserved_bytes": usage.reserved_bytes,
                "priority": format!("{:?}", a.host_pool_priority.unwrap_or_default()),
                "reserved_bands_bytes": pool.shared_host_admission().unwrap_or_default().reserved_bytes
            });
        }
        if let Some(capacity) = a.device_pool_bytes.filter(|_| a.metal_buffer_bytes.is_some()) {
            report["metal"]["shared_pool_capacity_bytes"] = serde_json::json!(capacity.get());
        }
        #[cfg(feature = "node-runtime")]
        let finish_start = Instant::now();
        if a.publish_job.is_some() {
            job_output::finish(
                a.out.as_deref().ok_or("missing staged report path")?,
                a.readout_out.as_deref(),
                a.output_budget_bytes,
                &report,
            )
            .map_err(|e| e.to_string())?;
        } else if let Some(path) = &a.out {
            let dest = output_location(path)?;
            let mut file =
                tempfile::NamedTempFile::new_in(dest.parent().ok_or("missing output directory")?).map_err(|e| e.to_string())?;
            let mut writer = BufWriter::new(file.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, &report).map_err(|e| e.to_string())?;
            writer.flush().map_err(|e| e.to_string())?;
            drop(writer);
            control.check()?;
            file.persist(dest).map_err(|e| e.to_string())?;
        } else if a.describe_decoder {
            println!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
        }
        #[cfg(feature = "node-runtime")]
        if let (Some(stage), Some(dest)) = (stage, a.publish_job.as_ref()) {
            let retain = |bytes, path: &Path| {
                if let (Some(directory), Some(capacity)) = (&a.retained_pool_directory, a.retained_pool_bytes) {
                    let signal = control.clone();
                    misaka_palw_tir_exec::shared_pool::retain_decoder_output(
                        directory,
                        capacity,
                        bytes,
                        path,
                        std::sync::Arc::new(move || signal.check()),
                    )
                    .map_err(|e| {
                        report_pool_refusal(&a, "publication", &e);
                        std::io::Error::new(e.kind(), format!("retained output reservation: {e}"))
                    })?;
                }
                Ok(())
            };
            let publish_start = Instant::now();
            publication::publish(stage, dest, || control.check().map_err(std::io::Error::other), retain)
                .map_err(|e| format!("publishing {}: {e}", dest.display()))?;
            if a.record_resources {
                let published = Instant::now();
                let sample = serde_json::json!({
                    "role": if a.replay_readout.is_some() { "panel" } else { "producer" },
                    "finish_report_us": publish_start.duration_since(finish_start).as_micros(),
                    "publish_us": published.duration_since(publish_start).as_micros(),
                    "worker_to_publication_us": published.duration_since(start).as_micros(),
                    "process_memory": misaka_palw_tir_exec::node::process_memory::sample(),
                });
                eprintln!("decoder publication {sample}");
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("palw-tir-generate: {e}");
        std::process::exit(match control.interruption() {
            Some(Interrupted::Cancelled) => 130,
            Some(Interrupted::Deadline) => 124,
            None => 1,
        });
    }
}
