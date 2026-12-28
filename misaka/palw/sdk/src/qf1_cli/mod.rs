//! Materialize the isolated fixed-scale QF1 conversion in the native PALWTIR1 format.
//! A replay uses the node reader and local QF1 instance, with a private memory attribution.
#[cfg(test)]
mod benchmark;
mod prompt;
use misaka_palw_tir_exec::node::process_memory;
mod runtime_config;
mod target;
use runtime_config::RuntimeConfig;
use kaspa_consensus_core::Hash64;
use kaspa_hashes::blake2b_512_keyed;
use misaka_palw_tir_artifact::{PALW_TIR_CONTAINER_MAGIC_V1, container_header_v1};
use misaka_palw_tir_exec::node::{TirArtifactV1, TirResidencyPolicyV1};
use misaka_palw_tir_lower::qf1::visit_fixed_scale_tensors;
use serde_json::json;
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use misaka_palw_sdk::lineages::tir::standalone_weight_policy;
use misaka_palw_sdk::qf1_local::{MANIFEST, TOKENIZER, bind, layout};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn pack(inventory: &Path, dest: &Path, mut flags: &[String]) -> Result<()> {
    let mut output_budget = None;
    let mut keep_free = None;
    while let [flag, value, rest @ ..] = flags {
        let slot = match flag.as_str() {
            "--output-budget-bytes" if output_budget.is_none() => &mut output_budget,
            "--keep-free-bytes" if keep_free.is_none() => &mut keep_free,
            _ => return Err(format!("unknown or repeated pack option: {flag}").into()),
        };
        *slot = Some(value.parse::<u64>()?);
        flags = rest;
    }
    if !flags.is_empty() {
        return Err("missing pack option value".into());
    }
    if dest.exists() {
        return Err("destination already exists".into());
    }
    let model = misaka_palw_sdk::qf1_local::program()?;
    let tokenizer: Hash64 = TOKENIZER.parse()?;
    let header =
        container_header_v1(&model.program, borsh::to_vec(&layout(&model.program))?, tokenizer.as_bytes(), MANIFEST.to_owned())?;
    let mut pending: BTreeMap<_, _> =
        header.tensors.iter().map(|e| ((model.program.params[usize::from(e.param)].name.clone(), e.layer), e)).collect();
    let hb = borsh::to_vec(&header)?;
    let parent = dest.parent().filter(|x| !x.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // Byte length of the QF1 inventory pinned by the lowering recipe.
    const INVENTORY_BYTES: usize = 110_222;
    let mut manifest = Vec::with_capacity(INVENTORY_BYTES + 1);
    fs::File::open(inventory)?.take((INVENTORY_BYTES + 1) as u64).read_to_end(&mut manifest)?;
    if manifest.len() != INVENTORY_BYTES {
        return Err("wrong integer inventory length".into());
    }
    let last = header.tensors.last().ok_or("missing QF1 tensor table")?;
    let file_bytes = last.offset.checked_add(last.bytes).ok_or("QF1 artifact length overflow")?;
    if let Some(budget) = output_budget && file_bytes > budget {
        return Err(format!("QF1 model output requires {file_bytes} bytes, budget {budget}").into());
    }
    // Reclaim interrupted imports for this destination before counting free space.
    let name = dest.file_name().ok_or("missing QF1 output file name")?;
    let stage = misaka_palw_tir_lower::leased_stage::create(parent, name, misaka_palw_tir_lower::leased_stage::Purpose::Import)?;
    let floor = keep_free.unwrap_or(0);
    let mut tmp = tempfile::NamedTempFile::new_in(stage.path())?;
    if floor > 0 {
        misaka_palw_tir_exec::node::qf1::reserve_output_with_headroom(tmp.as_file(), file_bytes, floor)?;
    } else {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        misaka_palw_tir_exec::node::qf1::check_storage(0, Some((parent, file_bytes)))?;
    }
    tmp.write_all(PALW_TIR_CONTAINER_MAGIC_V1)?;
    tmp.write_all(&header.version.to_le_bytes())?;
    tmp.write_all(&u32::try_from(hb.len())?.to_le_bytes())?;
    tmp.write_all(&hb)?;
    visit_fixed_scale_tensors(&mut io::stdin().lock(), &manifest, |name, layer, bytes| {
        let e = pending.remove(&(name.to_owned(), layer)).ok_or("unknown or duplicate graph parameter")?;
        if e.bytes != bytes.byte_len() as u64 {
            return Err("tensor length differs from registered shape".into());
        }
        tmp.seek(SeekFrom::Start(e.offset))?;
        bytes.write_to(&mut tmp)?;
        Ok(())
    })?;
    if !pending.is_empty() {
        return Err("missing graph parameter".into());
    }
    tmp.as_file().sync_all()?;
    // Validate the normal reader before making the verified complete file visible.
    let a = TirArtifactV1::open_with_residency(tmp.path(), TirResidencyPolicyV1::StreamedBytes(64 << 20))?;
    bind(&a)?;
    drop(a);
    tmp.persist_noclobber(dest)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[derive(Default)]
struct PlanOptions<'a> {
    archive: Option<&'a Path>,
    check_scratch: bool,
    authenticate: bool,
    verification_length: Option<u32>,
    max_leaves: Option<std::num::NonZeroU64>,
    projection_tile: Option<std::num::NonZeroUsize>,
    cache_limit: Option<u64>,
    batch: Option<std::num::NonZeroU32>,
}

impl<'a> PlanOptions<'a> {
    fn parse(mut args: &'a [String]) -> Result<Self> {
        let mut options = Self::default();
        while let [flag, tail @ ..] = args {
            if flag == "--authenticate" && !options.authenticate {
                options.authenticate = true;
                args = tail;
                continue;
            }
            if flag == "--check-scratch" && !options.check_scratch {
                options.check_scratch = true;
                args = tail;
                continue;
            }
            let [value, rest @ ..] = tail else { return Err("invalid QF1 plan option or missing value".into()); };
            match flag.as_str() {
                "--wgpu-projection-tile-bytes" if options.projection_tile.is_none() => options.projection_tile = Some(value.parse()?),
                "--storage" if options.archive.is_none() => options.archive = Some(Path::new(value)),
                "--max-leaves" if options.max_leaves.is_none() => options.max_leaves = Some(value.parse()?),
                "--verify-answer-length" if options.verification_length.is_none() => options.verification_length = Some(value.parse()?),
                "--projection-cache-bytes" if options.cache_limit.is_none() => options.cache_limit = Some(value.parse()?),
                "--prefill-batch" if options.batch.is_none() => options.batch = Some(value.parse()?),
                _ => return Err("invalid or duplicate QF1 plan option".into()),
            }
            args = rest;
        }
        Ok(options)
    }
}

/// Fixed QF1 visits every per-layer projection once per position and visits
/// the non-layered output head only when predicting. A layer slab is cold on
/// the first position of each prefix chunk, then shared within that chunk.
fn projection_read_estimate(
    p: &misaka_palw_tir_exec::tiers::TirResidencyArithmeticV1, policy: TirResidencyPolicyV1,
    prompt: u32, decisions: u32, batch: u32,
) -> serde_json::Value {
    let prefix = u64::from(prompt - 1);
    let decisions = u64::from(decisions);
    let (prefix_hits, decision_hits) = match policy {
        TirResidencyPolicyV1::LayerCachedBytes { .. } => {
            let repeated = prefix - prefix.div_ceil(u64::from(batch));
            (repeated * p.layered_projection_prefix_bytes, 0)
        }
        _ => (prefix * p.layered_projection_prefix_bytes, decisions * p.projection_cache_bytes),
    };
    let prefix_reads = prefix * p.layered_projection_bytes - prefix_hits;
    let decision_reads = decisions * p.projection_bytes - decision_hits;
    json!({
        "decisions":decisions, "prefix_positions":prefix, "prefill_read_bytes":prefix_reads,
        "prediction_read_bytes":decision_reads,"total_read_bytes":prefix_reads + decision_reads,
        "served_from_cache_bytes":prefix_hits + decision_hits
    })
}

fn effective_prefill_batch(requested: u32, prompt: u32) -> u32 {
    requested.min(prompt.saturating_sub(1)).max(1)
}

fn weight_memory_mode(policy: TirResidencyPolicyV1) -> &'static str {
    match policy {
        TirResidencyPolicyV1::LayerCachedBytes { .. } | TirResidencyPolicyV1::HybridBytes { .. } => "hybrid",
        TirResidencyPolicyV1::PageCache => "mapped",
        _ => "streamed",
    }
}

fn execution_backend(projection_helper: bool, scalar_cpu: bool) -> &'static str {
    use misaka_palw_tir_exec::fused::metal;
    if projection_helper {
        "wgpu-projections"
    } else if scalar_cpu {
        "scalar-cpu"
    } else if !metal::metal_enabled() {
        "cpu"
    } else if metal::metal_scores_enabled() {
        "metal-gqa"
    } else {
        "metal-projections"
    }
}

/// Size an Original from a pinned QF1 header, optionally binding the full weight inventory.
fn plan(
    path: &Path, prompt: u32, limit: u32, budget: u64, options: PlanOptions<'_>, config: Option<&RuntimeConfig>,
) -> Result<()> {
    use kaspa_consensus_core::{
        palw_qf1::{self, ReadoutBinding},
        palw_tir_attempt_v1::{PalwTirJobFactsV1, palw_tir_job_context_v1},
        palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1},
        palw_tir_step_v1::PalwTirStepSpaceV1,
    };
    use misaka_palw_tir_exec::node::qf1::{
        DEFAULT_BODY_SPOOL_BYTES, retained_original_capacity_with_retry, verifier_capacity,
    };
    use misaka_palw_tir_exec::node::{TirWeightStoreV1, memory::HostPriority, tir_executor_storage_need_v1};
    palw_qf1::check_capacity(prompt, limit)?;
    if config.is_some() && (options.cache_limit.is_some() || options.batch.is_some() || options.projection_tile.is_some()) {
        return Err("resource options overlap --runtime-config".into());
    }
    let projection_tile = config.and_then(|c| c.projection.as_ref().map(|(_, cap)| *cap)).or(options.projection_tile);
    if projection_tile.is_some() && misaka_palw_tir_exec::fused::metal::metal_enabled() {
        return Err("wgpu projection helper requires the cpu base backend".into());
    }
    let worker_workspace = projection_tile.map(misaka_palw_tir_exec::projection_process::worker_workspace_bytes).transpose()?;
    let workspace = projection_tile.map(misaka_palw_tir_exec::projection_process::workspace_bytes).transpose()?.unwrap_or(0);
    let cache_limit = config.map_or(options.cache_limit, |c| c.cache);
    let batch = config.map(|c| c.batch).or(options.batch).map_or(1, |b| b.get());
    let file = misaka_palw_tir_artifact::PalwTirContainerV1::open(path)?;
    let expected = misaka_palw_sdk::qf1_local::standalone_program(&file.header.meta)?;
    let class = PalwTirClassV1 {
        version: PALW_TIR_CLASS_VERSION_V1,
        program: file.header.program.clone(),
        layout: borsh::from_slice(&file.header.layout)?,
        tokenizer_id: Hash64::from_bytes(file.header.tokenizer_id),
    };
    if file.program != expected.program
        || class.layout != layout(&file.program)
        || class.tokenizer_id.to_string() != TOKENIZER
    {
        return Err("unexpected standalone QF1 header".into());
    }
    let batch = effective_prefill_batch(batch, prompt);
    let policy = standalone_weight_policy(Some(budget), cache_limit, batch, config.map(|c| c.host))?;
    let placement = TirWeightStoreV1::projection_weight_quote(&file, policy, Default::default())?;
    let space = PalwTirStepSpaceV1::new(&class)?;
    ReadoutBinding::from_step_space(&space, expected.final_norm)?;
    let facts = PalwTirJobFactsV1::of(&class, &file.program, Hash64::default());
    let ctx = palw_tir_job_context_v1(&facts, (prompt, limit));
    let shape = space.job_shape(&ctx)?;
    let exec = misaka_palw_tir_exec::TirPlan::compile(&file.program)?;
    let kv_placement = misaka_palw_tir_exec::node::qf1::kv_spill_capacity(&exec, shape.positions)?;
    let streamed = misaka_palw_tir_exec::node::memory::qf1_streamed_executor_storage_need(&space, &exec, &ctx, &placement)?;
    let (working, scratch_kv) = if config.is_some_and(|c| c.kv.is_none()) {
        (misaka_palw_tir_exec::node::memory::qf1_resident_kv_streamed_executor_storage_need(&space, &exec, &ctx, &placement)?, 0)
    } else {
        (streamed, kv_placement.disk_bytes)
    };
    let replay_bytes = misaka_palw_tir_exec::node::qf1::replay_execution_quote(&exec, working, limit, batch as usize)?;
    let replay_total = replay_bytes.checked_add(budget).and_then(|n| n.checked_add(workspace)).ok_or("standalone replay host reservation overflow")?;
    let batch_trace = misaka_palw_tir_exec::node::qf1::trace_prefill_quote(&space, &exec, prompt, batch as usize)?;
    let working_with_staging = working.checked_add(batch_trace).ok_or("trace batch quote overflow")?;
    let can_retry = projection_tile.is_some() || misaka_palw_tir_exec::fused::metal::metal_enabled();
    let retained = retained_original_capacity_with_retry(&space, prompt, limit, working_with_staging, can_retry)?;
    let tir_leaves = space.leaf_count_capped(&ctx, u64::MAX)?;
    if let Some(cap) = options.max_leaves {
        if tir_leaves.max(retained.trace_leaves) > cap.get() {
            return Err(format!("QF1 plan requires {tir_leaves} TIR and {} TRACE leaves at generation limit {limit}; supplied max-leaves {cap}", retained.trace_leaves).into());
        }
    }
    let root_host = retained.unretained_execution_host_bytes.checked_add(workspace)
        .and_then(|bytes| bytes.checked_add(budget)).ok_or("producer host reservation overflow")?;
    let root_scratch = scratch_kv.checked_add(retained.unretained_spool_file_bytes).ok_or("producer scratch extent overflow")?;
    let retained_execution = retained.execution_host_bytes.checked_add(workspace).ok_or("retained projection workspace overflow")?;
    let total_host = budget.checked_add(retained_execution).ok_or("standalone host reservation overflow")?;
    let scratch_cap = config.and_then(|c| c.scratch_pool.as_ref().map(|(_, cap)| cap.get()));
    let pool_shortfall = |bytes: u64| scratch_cap.map(|cap| bytes.saturating_sub(cap));
    let retained_scratch = scratch_kv.checked_add(retained.spool_file_bytes).ok_or("retained scratch extent overflow")?;
    let kv_limits = config.and_then(|c| c.kv);
    let kv_host_shortfall = kv_limits.map(|(host, _)| kv_placement.host_payload_bytes.saturating_sub(host));
    let kv_disk_shortfall = kv_limits.map(|(_, disk)| kv_placement.disk_bytes.saturating_sub(disk));
    // All transient files use the same tempfile volume. An empty plan needs no capacity query.
    let check_scratch = options.check_scratch || options.archive.is_some();
    let scratch_available = if check_scratch && root_scratch > 0 {
        misaka_palw_tir_exec::node::qf1::storage_capacity(root_scratch, None)?.first().map(|volume| volume.available_bytes)
    } else { None };
    let scratch_shortfall = |bytes: u64| if bytes == 0 {
        check_scratch.then_some(0)
    } else {
        scratch_available.map(|available| bytes.saturating_sub(available))
    };
    let pager_traffic = |decisions| {
        (scratch_kv > 0).then(|| {
            misaka_palw_tir_exec::node::qf1::kv_spill_traffic(&exec, prompt, decisions, batch as usize).map(|io| json!({
                "read_bytes":io.read_bytes, "written_bytes":io.written_bytes, "verified_rows":io.verified_rows,
                "read_pages":io.read_pages, "written_pages":io.written_pages
            }))
        }).transpose()
    };
    let verifier = if let Some(answer_len) = options.verification_length {
        let verifier = verifier_capacity(&space, prompt, limit, answer_len, working_with_staging, can_retry)?;
        let quote = verifier.execution_host_bytes.checked_add(workspace).ok_or("verifier projection workspace overflow")?;
        let required = budget.checked_add(quote).ok_or("verifier host reservation overflow")?;
        Some(json!({
            "kv_spill_logical_io":pager_traffic(answer_len)?,
            "projection_logical_io":projection_read_estimate(&placement, policy, prompt, answer_len, batch),
            "trace_leaves":verifier.trace_leaves, "body_tiles":verifier.body_tiles, "readout_chunks":verifier.readout_chunks,
            "answer_length":answer_len, "execution_host_bytes":quote, "process_host_bytes":required,
            "scratch_file_bytes":scratch_kv, "scratch_pool_shortfall_bytes":pool_shortfall(scratch_kv), "scratch_volume_shortfall_bytes":scratch_shortfall(scratch_kv), "host_shortfall_bytes":config.map(|c|required.saturating_sub(c.host_ceiling(HostPriority::New))),
            "panel_host_shortfall_bytes":config.map(|c|required.saturating_sub(c.host_ceiling(HostPriority::Panel))),
            "kv_host_shortfall_bytes":kv_host_shortfall, "kv_disk_shortfall_bytes":kv_disk_shortfall
        }))
    } else { None };
    let configured = if let Some(c) = config {
        let required = total_host;
        let retained_shortfall = c.retained_pool.as_ref().map(|(_, cap)| retained.retained_original_bytes.saturating_sub(cap.get()));
        let available = c.host_ceiling(HostPriority::New);
        Some(json!({
            "retained_pool_shortfall_bytes":retained_shortfall, "retained_pool_capacity_bytes":c.retained_pool.as_ref().map(|(_, cap)| cap.get()),
            "scratch_pool_capacity_bytes":scratch_cap, "scratch_pool_shortfall_bytes":pool_shortfall(retained_scratch),
            "fits_configured_budgets":required <= available && retained_shortfall.unwrap_or(0) == 0 && pool_shortfall(retained_scratch).unwrap_or(0) == 0 && kv_host_shortfall.unwrap_or(0) == 0 && kv_disk_shortfall.unwrap_or(0) == 0,
            "host_budget_bytes":c.host.get(), "retained_process_host_bytes":required, "host_shortfall_bytes":required.saturating_sub(available),
            "new_job_host_ceiling_bytes":available, "bound_producer_host_ceiling_bytes":c.host_ceiling(HostPriority::Ongoing),
            "panel_host_ceiling_bytes":c.host_ceiling(HostPriority::Panel),
            "kv_ssd_spill":c.kv.is_some(), "kv_host_shortfall_bytes":kv_host_shortfall, "kv_disk_shortfall_bytes":kv_disk_shortfall
        }))
    } else { None };
    let disk = retained
        .spool_file_bytes
        .checked_add(retained.retained_original_bytes)
        .and_then(|n| n.checked_add(scratch_kv))
        .ok_or("QF1 scratch and Original extent overflow")?;
    let volumes = options.archive
        .map(|dir| {
            let scratch = disk - retained.retained_original_bytes;
            misaka_palw_tir_exec::node::qf1::storage_capacity(scratch, Some((dir, retained.retained_original_bytes)))
        })
        .transpose()?;
    let volume_rows = volumes.as_ref().map(|volumes| {
        volumes
            .iter()
            .map(|v| {
                json!({
                    "directory":v.directory.to_string_lossy(),"required_file_bytes":v.required_file_bytes,"available_bytes":v.available_bytes,
                    "shortfall_bytes":v.shortfall_bytes()
                })
            })
            .collect::<Vec<_>>()
    });
    let kv = space
        .hist_instances()
        .iter()
        .try_fold(0u64, |total, state| {
            let misaka_palw_tir::program::StateKind::Hist { window } = file.program.states[state.state as usize].kind else {
                return None;
            };
            state
                .elements
                .checked_mul(state.dtype.width() as u64)?
                .checked_mul(u64::from(window.min(shape.positions)))?
                .checked_add(total)
        })
        .ok_or("QF1 history byte count")?;
    let root_only = json!({
        "process_host_bytes":root_host,"scratch_file_bytes":root_scratch,"scratch_pool_shortfall_bytes":pool_shortfall(root_scratch),"scratch_volume_shortfall_bytes":scratch_shortfall(root_scratch),
        "host_shortfall_bytes":config.map(|c|root_host.saturating_sub(c.host_ceiling(HostPriority::New))),
        "kv_host_shortfall_bytes":kv_host_shortfall,"kv_disk_shortfall_bytes":kv_disk_shortfall,
        "required_body_spool_limit_bytes":if limit > 1 {retained.body_bytes} else {0},
        "fits_default_body_spool_limit":limit == 1 || retained.body_bytes <= DEFAULT_BODY_SPOOL_BYTES as u64
    });
    let mut report = json!({
        "scope":"qf1_original_capacity","gpu_required":config.is_some_and(|c|c.gpu_required),"configured_retention":configured,"verification":verifier,"payload_authenticated":false,"input_positions":prompt,"generation_limit":limit,
        "projection_logical_io_at_limit":projection_read_estimate(&placement, policy, prompt, limit, batch),
        "max_positions":shape.positions,"weight_budget_bytes":budget,"weight_floor_bytes":placement.floor_bytes,
        "spare_weight_bytes_before_composites":placement.spare_weight_bytes(budget),"projection_cache_bytes":placement.projection_cache_bytes,"weight_tile_bytes":placement.projection_tile_bytes,"executor_quote_bytes":tir_executor_storage_need_v1(&space,&exec,&ctx)?,
        "streamed_weight_and_kv_executor_quote_bytes":streamed,
        "trace_prefill_batch_host_bytes":batch_trace,"replay_prefill_batch":batch,"streamed_replay_process_host_bytes":replay_total,
        "wgpu_worker_workspace_bytes":worker_workspace, "wgpu_projection_pool_limit_bytes":config.and_then(|c| c.projection_pool_limit),
        "wgpu_projection_workspace_bytes":workspace,"backend":execution_backend(projection_tile.is_some(), config.is_some_and(|c| c.scalar_cpu)),
        "metal_heap_budget_bytes":misaka_palw_tir_exec::fused::metal::metal_buffer_stats().budget_bytes,
        "streamed_retained_execution_host_bytes": retained_execution,
        "streamed_retained_process_host_bytes":total_host, "retained_run_logical_file_bytes":disk, "storage_volumes":volume_rows,
        "kv_spill_executor_quote_bytes":misaka_palw_tir_exec::node::memory::qf1_spilled_executor_storage_need(&space,&exec,&ctx)?,
        "kv_spill_host_payload_bytes":kv_placement.host_payload_bytes,"kv_spill_disk_bytes":kv_placement.disk_bytes,
        "kv_spill_largest_occurrence_bytes":kv_placement.largest_occurrence_bytes,"kv_spill_checksum_bytes":kv_placement.checksum_bytes,
        "unretained_spool_file_bytes":retained.unretained_spool_file_bytes,
        "logical_history_bytes":kv,"spool_file_bytes":retained.spool_file_bytes,"body_spool_bytes":retained.body_bytes,"max_trace_leaves":retained.trace_leaves,"retained_trace_file_bytes":retained.retained_trace_bytes,"retained_original_file_bytes":retained.retained_original_bytes,
        "max_tir_leaves":tir_leaves
    });
    if let Some(cap) = options.max_leaves { report["checked_max_leaves"] = json!(cap.get()); }
    report["memory_mode"] = json!(weight_memory_mode(policy));
    report["kv_spill_logical_io_at_limit"] = json!(pager_traffic(limit)?);
    report["metal_shared_weights_requested"] = json!(config.is_some_and(|c| c.metal_shared_weights));
    report["scratch_volume_available_bytes"] = json!(scratch_available);
    report["root_only_producer"] = root_only;
    report["numerical_replay"] = json!({
        "process_host_bytes":replay_total,"host_shortfall_bytes":config.map(|c|replay_total.saturating_sub(c.host_ceiling(HostPriority::New))),
        "scratch_file_bytes":scratch_kv, "scratch_pool_shortfall_bytes":pool_shortfall(scratch_kv),"scratch_volume_shortfall_bytes":scratch_shortfall(scratch_kv)
    });
    report["mining_eligible"] = json!(false);
    report["logical_profile"] = json!("QF1");
    if options.authenticate {
        if let Some(cfg) = config {
            let mut run = RunOptions::default();
            cfg.configure_run(&mut run)?;
            misaka_palw_sdk::lineages::tir::standalone_memory_limits_with_admission(
                run.host_bytes, false, None, run.host_pool, None, run.host_admission,
            )?;
        }
        let artifact = TirArtifactV1::open_with_residency(path, policy)?;
        if artifact.header() != &file.header {
            return Err("QF1 artifact header changed during planning".into());
        }
        let model = misaka_palw_sdk::qf1_local::bind_standalone(&artifact)?;
        let identity = model.identity();
        let (_, leaves) = artifact.inventory_root()?;
        artifact.check_weights_unmodified()?;
        report["authenticated_instance"] = json!({
            "artifact_root":identity.inventory.to_string(), "local_descriptor":identity.descriptor.to_string(),
            "class":identity.class.to_string(), "tokenizer":identity.tokenizer.to_string(), "inventory_leaves":leaves,
            "graph_ir_root":class.graph_ir_root().to_string(), "layout_digest":class.layout_digest().to_string(),
        });
        report["payload_authenticated"] = json!(true);
    }
    println!("{}", report);
    Ok(())
}

#[derive(Default)]
struct RunOptions<'a> {
    scalar_cpu: bool,
    metal_shared_weights: bool,
    gpu_required: bool,
    kv: Option<(u64, u64)>,
    retention: Option<(&'a Path, u64)>,
    body_bytes: Option<usize>,
    timeout_ms: Option<u64>,
    job_timeout_ms: Option<u64>,
    progress_ms: Option<std::num::NonZeroU64>,
    metal_bytes: Option<u64>,
    projection_pool_limit: Option<std::num::NonZeroU64>,
    device_pool_directory: Option<&'a Path>,
    scratch_pool: Option<(&'a Path, std::num::NonZeroU64)>,
    retained_pool: Option<(&'a Path, std::num::NonZeroU64)>,
    projection_helper: Option<(&'a Path, std::num::NonZeroUsize)>,
    prefill_batch: Option<std::num::NonZeroU32>,
    projection_cache: Option<u64>,
    host_bytes: Option<std::num::NonZeroU64>,
    host_pool: Option<&'a Path>,
    host_admission: Option<misaka_palw_tir_exec::node::memory::SharedHostAdmission>,
    expected: Option<(u32, [u8; 32])>,
    expected_trace_count: Option<std::num::NonZeroU64>,
    retained_input_root: Option<Hash64>,
    worker_original_body: bool,
    worker_evaluation_body: bool,
    worker_retained_original: bool,
    exec_binding: Option<(misaka_palw_tir_exec::node::qf1::Identity, Hash64)>,
    fixed_target: Option<kaspa_consensus_core::palw_an1_input_binding_and_panel_court_v1::An1TargetThreshold257V1>,
    trace_context: Option<(Hash64, kaspa_hashes::Hash, Hash64)>,
}

impl<'a> RunOptions<'a> {
    fn parse(mut args: &'a [String]) -> Result<Self> {
        let mut options = Self::default();
        if let [host, disk, rest @ ..] = args
            && !host.starts_with("--")
        {
            options.kv = Some((host.parse()?, disk.parse()?));
            args = rest;
        }
        while !args.is_empty() {
            args = match args {
                [flag, dir, bytes, rest @ ..] if flag == "--retain" && options.retention.is_none() => {
                    options.retention = Some((Path::new(dir), bytes.parse()?));
                    rest
                }
                [flag, bytes, rest @ ..] if flag == "--body-spool-bytes" && options.body_bytes.is_none() => {
                    options.body_bytes = Some(bytes.parse()?);
                    rest
                }
                [flag, dir, rest @ ..] if flag == "--host-pool-dir" && options.host_pool.is_none() => {
                    options.host_pool = Some(Path::new(dir));
                    rest
                }
                [flag, class, ongoing, panel, court, rest @ ..] if flag == "--host-pool-admission" && options.host_admission.is_none() => {
                    use misaka_palw_tir_exec::node::memory::{HostPriority, SharedHostAdmission};
                    let priority = match class.as_str() {
                        "new" => HostPriority::New,
                        "ongoing" => HostPriority::Ongoing,
                        "panel" => HostPriority::Panel,
                        "court" => HostPriority::Court,
                        _ => return Err("expected host pool priority new, ongoing, panel or court".into()),
                    };
                    options.host_admission = Some(SharedHostAdmission {
                        priority, reserved_bytes: [ongoing.parse()?, panel.parse()?, court.parse()?],
                    });
                    rest
                }
                [flag, size, rest @ ..] if flag == "--prefill-batch" && options.prefill_batch.is_none() => {
                    options.prefill_batch = Some(size.parse()?);
                    rest
                }
                [flag, bytes, rest @ ..] if flag == "--host-budget-bytes" && options.host_bytes.is_none() => {
                    options.host_bytes = Some(bytes.parse()?);
                    rest
                }
                [flag, bytes, rest @ ..] if flag == "--projection-cache-bytes" && options.projection_cache.is_none() => {
                    options.projection_cache = Some(bytes.parse()?);
                    rest
                }
                [flag, path, cap, rest @ ..] if flag == "--wgpu-projection-helper" && options.projection_helper.is_none() => {
                    options.projection_helper = Some((Path::new(path), cap.parse()?));
                    rest
                }
                [flag, bytes, rest @ ..] if flag == "--metal-buffer-bytes" && options.metal_bytes.is_none() => {
                    options.metal_bytes = Some(bytes.parse()?);
                    rest
                }
                [flag, ms, rest @ ..] if flag == "--progress-ms" && options.progress_ms.is_none() => {
                    options.progress_ms = Some(ms.parse()?);
                    rest
                }
                [flag, rest @ ..] if flag == "--metal-shared-weights" && !options.metal_shared_weights => {
                    options.metal_shared_weights = true;
                    rest
                }
                [flag, rest @ ..] if flag == "--scalar-cpu" && !options.scalar_cpu => {
                    options.scalar_cpu = true;
                    rest
                }
                [flag, rest @ ..] if flag == "--require-gpu" && !options.gpu_required => {
                    options.gpu_required = true;
                    rest
                }
                [flag, ms, rest @ ..] if flag == "--job-timeout-ms" && options.job_timeout_ms.is_none() => {
                    options.job_timeout_ms = Some(ms.parse()?);
                    rest
                }
                [flag, ms, rest @ ..] if flag == "--timeout-ms" && options.timeout_ms.is_none() => {
                    options.timeout_ms = Some(ms.parse()?);
                    rest
                }
                [flag, job, seed, context, rest @ ..] if flag == "--trace-context" && options.trace_context.is_none() => {
                    options.trace_context = Some((job.parse()?, seed.parse()?, context.parse()?));
                    rest
                }
                [flag, rest @ ..] if flag == "--worker-retained-original" && !options.worker_retained_original => {
                    options.worker_retained_original = true;
                    rest
                }
                [flag, rest @ ..] if flag == "--worker-evaluation-body" && !options.worker_evaluation_body => {
                    options.worker_evaluation_body = true;
                    rest
                }
                [flag, rest @ ..] if flag == "--worker-original-body" && !options.worker_original_body => {
                    options.worker_original_body = true;
                    rest
                }
                [flag, descriptor, inventory, class, tokenizer, input, rest @ ..] if flag == "--exec-binding" && options.exec_binding.is_none() => {
                    let identity = misaka_palw_tir_exec::node::qf1::Identity {
                        descriptor: descriptor.parse()?, inventory: inventory.parse()?,
                        class: class.parse()?, tokenizer: tokenizer.parse()?,
                    };
                    options.exec_binding = Some((identity, input.parse()?));
                    rest
                }
                [flag, raw, rest @ ..] if flag == "--fixed-target" && options.fixed_target.is_none() => {
                    options.fixed_target = Some(target::parse(raw)?);
                    rest
                }
                [flag, root, rest @ ..] if flag == "--retained-input-root" && options.retained_input_root.is_none() => {
                    options.retained_input_root = Some(root.parse()?);
                    rest
                }
                [flag, count, rest @ ..] if flag == "--verify-trace-count" && options.expected_trace_count.is_none() => {
                    options.expected_trace_count = Some(count.parse()?);
                    rest
                }
                [flag, length, ticket, rest @ ..] if flag == "--verify-original" && options.expected.is_none() => {
                    options.expected = Some((length.parse()?, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes()));
                    rest
                }
                _ => return Err("invalid or duplicate QF1 run option".into()),
            }
        }
        // A non-paying evaluator determines EOS and all four counts independently.
        // The parent compares a complete result; no miner-supplied expected
        // result, sealed producer generation or retained input enters this run.
        if options.worker_evaluation_body
            && (options.exec_binding.is_none() || options.expected.is_some() || options.expected_trace_count.is_some()
                || options.retention.is_some() || options.body_bytes.is_some() || options.retained_input_root.is_some()
                || options.worker_original_body || options.worker_retained_original
                || options.job_timeout_ms.is_none_or(|ms| ms == 0))
        {
            return Err("--worker-evaluation-body requires a bound, time-limited independent EXEC".into());
        }
        if options.worker_retained_original && (options.exec_binding.is_none() || options.retention.is_none() || options.expected.is_some()) {
            return Err("--worker-retained-original requires a bound producer with retention".into());
        }
        if options.worker_original_body && (options.exec_binding.is_none() || options.expected_trace_count.is_none()) {
            return Err("--worker-original-body requires the bound EXEC and complete Original replay".into());
        }
        if options.exec_binding.is_some() && options.fixed_target.is_none() {
            return Err("--exec-binding requires the fixed EXEC target".into());
        }
        if options.fixed_target.is_some() && options.trace_context.is_none() {
            return Err("--fixed-target requires an explicit --trace-context".into());
        }
        if options.expected_trace_count.is_some() && options.expected.is_none() {
            return Err("--verify-trace-count requires --verify-original".into());
        }
        if options.expected.is_some() && (options.retention.is_some() || options.body_bytes.is_some()) {
            return Err("producer storage options supplied for complete Original replay".into());
        }
        Ok(options)
    }
}

#[cfg(test)]
mod evaluation_options {
    use super::RunOptions;

    fn bound() -> Vec<String> {
        let root = "01".repeat(64);
        let seed = "02".repeat(32);
        let target = format!("01{}", "00".repeat(32));
        format!("--trace-context {root} {seed} {root} --fixed-target {target} --exec-binding {root} {root} {root} {root} {root}")
            .split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn independent_panel_requires_binding_and_deadline_without_an_expected_output() {
        let mut args = bound();
        args.push("--worker-evaluation-body".into());
        assert!(RunOptions::parse(&args).is_err());
        args.extend(["--job-timeout-ms".to_owned(), "0".to_owned()]);
        assert!(RunOptions::parse(&args).is_err());
        *args.last_mut().unwrap() = "1000".into();
        let opts = RunOptions::parse(&args).unwrap();
        assert!(opts.worker_evaluation_body && opts.expected.is_none() && opts.retention.is_none());
        // Remove the context, fixed target, or binding as a unit.
        for range in [0..4, 4..6, 6..12] {
            let mut short = args.clone();
            short.drain(range);
            assert!(RunOptions::parse(&short).is_err());
        }
        for suffix in [
            "--worker-evaluation-body".to_owned(),
            "--worker-original-body".into(),
            "--retain archive 128 --worker-retained-original".into(),
            "--retain archive 128".into(),
            "--body-spool-bytes 128".into(),
            format!("--verify-original 1 {}", "03".repeat(32)),
            format!("--retained-input-root {}", "04".repeat(64)),
        ] {
            let mut mixed = args.clone();
            mixed.extend(suffix.split_whitespace().map(str::to_owned));
            assert!(RunOptions::parse(&mixed).is_err(), "{suffix}");
        }
    }

    #[test]
    fn original_worker_still_requires_the_expected_ticket_and_trace_count() {
        let mut args = bound();
        args.push("--worker-original-body".into());
        assert!(RunOptions::parse(&args).is_err());
        args.extend(["--verify-original".to_owned(), "1".into(), "05".repeat(32)]);
        assert!(RunOptions::parse(&args).is_err());
        args.extend(["--verify-trace-count".to_owned(), "2".into()]);
        assert!(RunOptions::parse(&args).unwrap().worker_original_body);
    }
}

fn claimed_trace(attempt: &str, count: u64, digest: &str) -> Result<kaspa_consensus_core::palw_qf1::TreeRoot> {
    use kaspa_consensus_core::palw_qf1::{TreeKind, TreeRoot};
    Ok(TreeRoot::from_claimed_digest(
        attempt.parse::<kaspa_hashes::Hash>()?.as_bytes(), TreeKind::Trace, count, digest.parse::<Hash64>()?.as_bytes(),
    )?)
}

const OPENING_MEMORY: u64 = 256 << 10;
// Includes constructing and validating the pinned QF1 graph for source coordinates.
const SOURCE_CHECK_MEMORY: u64 = OPENING_MEMORY + (2 << 20);

fn readout_profile(flags: &[String]) -> (misaka_palw_sdk::qf1_local::readout_check::Profile, &[String]) {
    use misaka_palw_sdk::qf1_local::readout_check::Profile;
    match flags {
        [flag, rest @ ..] if flag == "--portable-tiles" => (Profile::PortableTiles, rest),
        _ => (Profile::FixedScale, flags),
    }
}

fn disclosure_resources(flags: &[String], bytes: u64) -> Result<(
    misaka_palw_tir_exec::node::qf1::RunControl,
    Option<misaka_palw_tir_exec::node::memory::TirMemoryLeaseV1>,
)> {
    let mut deadline = None;
    let mut config = None;
    let mut rest = flags;
    while !rest.is_empty() {
        match rest {
            [flag, ms, tail @ ..] if flag == "--timeout-ms" && deadline.is_none() => {
                deadline = Some(std::time::Instant::now().checked_add(std::time::Duration::from_millis(ms.parse()?))
                    .ok_or("QF1 timeout out of range")?);
                rest = tail;
            }
            [flag, path, tail @ ..] if flag == "--runtime-config" && config.is_none() => {
                config = Some(Path::new(path));
                rest = tail;
            }
            _ => return Err("expected optional --timeout-ms and --runtime-config once each".into()),
        }
    }
    let control = misaka_palw_tir_exec::node::qf1::RunControl::new(deadline);
    control.check()?;
    let lease = config.map(|path| RuntimeConfig::open(path)?.reserve_disclosure(&control, bytes)).transpose()?;
    Ok((control, lease))
}

fn open_material(dir: &Path, attempt: &str, count: u64, digest: &str, index: u64, original: Option<(&str, &str)>, flags: &[String]) -> Result<()> {
    use kaspa_consensus_core::palw_qf1::TreeKind;
    use misaka_palw_tir_exec::node::qf1::{RetainedOriginal, RetainedTrace};
    let (extra_indices, flags) = flags.split_at(flags.iter().position(|s| s.starts_with("--")).unwrap_or(flags.len()));
    if extra_indices.len() >= 16 {
        return Err("expected 1 to 16 QF1 opening indices".into());
    }
    let mut indices = vec![index];
    for s in extra_indices { indices.push(s.parse()?); }
    let (control, _lease) = disclosure_resources(flags, OPENING_MEMORY)?;
    let root = claimed_trace(attempt, count, digest)?;
    let open = match original {
        Some((ticket, kind)) => {
            let kind = match kind {
                "input" => TreeKind::Input,
                "answer" => TreeKind::Answer,
                "readout" => TreeKind::Readout,
                "trace" => TreeKind::Trace,
                _ => return Err("unknown QF1 tree kind".into()),
            };
            RetainedOriginal::open_controlled(dir, root, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control)?.openings(kind, &indices)?
        }
        None => RetainedTrace::open_controlled(dir, root, control)?.openings(&indices)?,
    };
    let many = open.len() > 1;
    let mut out = io::BufWriter::new(io::stdout().lock());
    if many { out.write_all(b"[")?; }
    for (i, o) in open.into_iter().enumerate() {
        if i > 0 { out.write_all(b",")?; }
        let row = json!({
            "index":o.index, "record":o.record, "siblings":o.siblings.into_iter().map(|h|Hash64::from_bytes(h).to_string()).collect::<Vec<_>>()
        });
        serde_json::to_writer(&mut out, &row)?;
    }
    if many { out.write_all(b"]")?; }
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

/// Bytes the OS charged to this process for storage I/O. Buffered writeback
/// can be charged after the phase that issued the write.
fn process_storage_io() -> Option<(u64, u64)> {
    #[cfg(target_os = "macos")]
    {
        let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
        // SAFETY: the requested flavor matches the destination's size and alignment.
        unsafe {
            if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast()) != 0 {
                return None;
            }
            let usage = usage.assume_init();
            Some((usage.ri_diskio_bytesread, usage.ri_diskio_byteswritten))
        }
    }
    #[cfg(target_os = "linux")]
    {
        let io = fs::read_to_string("/proc/self/io").ok()?;
        let field = |name: &str| io.lines().find_map(|line| line.strip_prefix(name))?.trim().parse().ok();
        Some((field("read_bytes:")?, field("write_bytes:")?))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

fn storage_delta(start: Option<(u64, u64)>, end: Option<(u64, u64)>) -> Option<serde_json::Value> {
    let ((r0, w0), (r1, w1)) = start.zip(end)?;
    Some(json!({"read_bytes": r1.checked_sub(r0)?, "write_bytes": w1.checked_sub(w0)?}))
}

/// A filesystem ID lets readers identify shared volumes on this host.
fn filesystem_device(metadata: std::io::Result<fs::Metadata>) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.ok().map(|m| m.dev())
    }
    #[cfg(not(unix))]
    { let _ = metadata; None }
}

fn metal_device_memory() -> Option<serde_json::Value> {
    let usage = misaka_palw_tir_exec::fused::metal::metal_device_memory()?;
    Some(json!({
        "allocated_bytes":usage.allocated_bytes, "sampled_peak_bytes":usage.sampled_peak_bytes,
        "recommended_working_set_bytes":usage.recommended_working_set_bytes, "samples":usage.samples
    }))
}

fn metal_environment() -> Option<serde_json::Value> {
    use misaka_palw_tir_exec::fused::metal;
    if !metal::metal_enabled() { return None; }
    let env = metal::metal_environment()?;
    Some(json!({
        "device_name":env.device_name,"os_build":env.os_build,"registry_id":env.registry_id.to_string(),
        "unified_memory":env.unified_memory,"simd_gemv":env.simd_gemv,
        "shader_source_sha256":kaspa_hashes::Hash::from_bytes(env.shader_source_sha256).to_string(),
    }))
}

fn worker_device_info(p: &misaka_palw_tir_exec::projection_process::ProjectionProcess) -> serde_json::Value {
    json!(p.adapter_info().map(|(d, limits)| json!({
        "adapter_limits":limits.map(|l| json!({
            "max_buffer_bytes":l.max_buffer_bytes, "max_storage_binding_bytes":l.max_binding_bytes,
            "storage_offset_alignment":l.storage_offset_alignment, "storage_buffers_per_stage":l.storage_bindings,
            "bindings_per_group":l.group_bindings,"workgroup_invocations":l.workgroup_invocations,
            "workgroup_xyz":l.workgroup_xyz,"workgroup_storage_bytes":l.workgroup_storage_bytes,
            "workgroups_per_dimension":l.workgroups_per_dimension,"subgroup_size_range":l.subgroup_size_range,
            "subgroup_supported":l.subgroup_supported,"shader_int64_enabled":l.shader_int64_enabled
        })),
        "name":d.name, "backend":d.backend, "device_type":d.device_type,
        "driver":d.driver, "driver_info":d.driver_info, "vendor_id":d.vendor_id, "device_id":d.device_id,
        "unified_memory":d.separate_pool_bytes.is_none(), "separate_pool_bytes_at_startup":d.separate_pool_bytes
    })))
}

fn projection_transfers(provider: &misaka_palw_tir_exec::projection_process::ProjectionProcess) -> serde_json::Value {
    let t = provider.transfers();
    json!({
        "acknowledged_dispatches":t.acknowledged_dispatches, "interrupted_requests":t.interrupted_requests,
        "interrupted_request_bytes":t.interrupted_request_bytes, "interrupted_reply_bytes":t.interrupted_reply_bytes,
        "last_tile_io_error_kind":t.last_tile_error_kind.map(|kind|format!("{kind:?}")),
        "completed_requests":t.requests, "activation_bytes_omitted":t.activation_bytes_omitted, "request_bytes":t.request_bytes, "reply_bytes":t.reply_bytes,
        "deadline_limited_requests":t.deadline_limited_requests, "total_round_trip_us":t.elapsed_us, "max_round_trip_us":t.slowest_us,
        "gpu_pass_time": {
            "sample_every_requests":misaka_palw_tir_exec::projection_process::SAMPLE_INTERVAL,
            "samples":t.kernel_timing.samples,
            "mean_ns":t.kernel_timing.total_ns.checked_div(t.kernel_timing.samples),
            "p95_upper_ns":t.kernel_timing.p95_upper_ns(),
            "max_ns":(t.kernel_timing.samples > 0).then_some(t.kernel_timing.max_ns)
        }
    })
}

fn spool_read_io(io: misaka_palw_tir_exec::node::qf1::SpoolReadTimings) -> serde_json::Value {
    json!({"bytes": io.bytes, "reads": io.reads, "file_read_us": io.file_read.as_micros(), "checksum_update_us": io.checksum.as_micros()})
}

fn kv_io(usage: misaka_palw_tir_exec::node::qf1::KvSpillUsage) -> serde_json::Value {
    json!({
        "read_bytes": usage.read_bytes, "written_bytes": usage.written_bytes, "verified_rows": usage.verified_rows,
        "reused_host_windows": usage.reused_host_windows,
        "prefill_batches": usage.prefill_batches, "batched_positions": usage.batched_positions,
        "read_pages": usage.read_pages, "written_pages": usage.written_pages,
        "disk_reserved_bytes": usage.capacity.disk_bytes, "allocated_file_bytes_at_reservation": usage.allocated_file_bytes,
        "host_payload_quote_bytes": usage.capacity.host_payload_bytes
    })
}

fn replay(
    path: &Path,
    input: &Path,
    limit: u32,
    cap: u64,
    weight_budget: Option<u64>,
    trace: bool,
    options: RunOptions<'_>,
) -> Result<()> {
    let job_started = std::time::Instant::now();
    let job_deadline = options.job_timeout_ms.map(|ms| job_started
        .checked_add(std::time::Duration::from_millis(ms)).ok_or("QF1 job timeout out of range")).transpose()?;
    let open_control = job_deadline.map(|end| misaka_palw_tir_exec::node::qf1::RunControl::new(Some(end)));
    if let Some(control) = &open_control { control.check()?; }
    if !trace && (options.retention.is_some() || options.body_bytes.is_some() || options.expected.is_some() || options.trace_context.is_some()) {
        return Err("Original material and comparison options require trace execution".into());
    }
    if options.expected.is_some_and(|(answer_len, _)| answer_len == 0 || answer_len > limit) {
        return Err("QF1 Original answer length outside the generation limit".into());
    }
    if options.expected_trace_count.is_some_and(|count| count.get() > cap) {
        return Err("QF1 Original TRACE count exceeds the supplied leaf budget".into());
    }
    if options.prefill_batch.is_some_and(|b| b.get() > 1) && options.kv.is_none() {
        return Err("--prefill-batch requires KV spill budgets".into());
    }
    if options.scalar_cpu
        && (options.gpu_required || options.projection_helper.is_some() || misaka_palw_tir_exec::fused::metal::metal_enabled())
    {
        return Err("--scalar-cpu requires the CPU backend".into());
    }
    let projection_selected = options.projection_helper.is_some();
    if projection_selected && (misaka_palw_tir_exec::fused::metal::metal_enabled() || options.metal_bytes.is_some()) {
        return Err("wgpu projection helper requires the cpu base backend".into());
    }
    let provider = options.projection_helper.map(|(path, cap)| misaka_palw_tir_exec::projection_process::ProjectionProcess::with_shared_pool(path, cap, options.projection_pool_limit, options.device_pool_directory)).transpose()?;
    if options.gpu_required && !projection_selected && !misaka_palw_tir_exec::fused::metal::metal_enabled() {
        return Err("QF1 requires a GPU for this run".into());
    }
    if options.metal_shared_weights && (!misaka_palw_tir_exec::fused::metal::metal_enabled() || weight_budget.is_none()
        || (options.metal_bytes.is_none() && options.host_bytes.is_none())) {
        return Err("shared weight staging requires native Metal and bounded weights and heap".into());
    }
    misaka_palw_tir_exec::fused::metal::set_metal_shared_weight_staging(options.metal_shared_weights);
    let purpose = if trace { "fow1-conformance" } else { "local-inference" };
    let ids = if let Some(root) = options.retained_input_root {
        use kaspa_consensus_core::palw_qf1::{TreeKind, TreeRoot, VOCAB, check_capacity};
        use misaka_palw_tir_exec::node::qf1::RetainedOriginal;
        let (Some((_, attempt, context)), Some(count), Some((length, ticket))) =
            (options.trace_context, options.expected_trace_count, options.expected)
        else {
            return Err("--retained-input-root requires --trace-context, --verify-trace-count and --verify-original".into());
        };
        let trace_root = TreeRoot::from_claimed_digest(attempt.as_bytes(), TreeKind::Trace, count.get(), root.as_bytes())?;
        let archive = RetainedOriginal::open_controlled(input, trace_root, ticket, RunControl::new(job_deadline))?;
        if let Some((registered, _)) = options.exec_binding {
            archive.check_context(context, registered.descriptor, limit)?;
        }
        let [prompt, answer, _, _] = archive.roots();
        check_capacity(u32::try_from(prompt.count())?, limit)?;
        if answer.count() != u64::from(length) {
            return Err("retained Original differs from external answer length".into());
        }
        let ids = archive.token_ids(TreeKind::Input)?;
        if ids.iter().any(|&id| id >= VOCAB) {
            return Err("retained Original contains an invalid QF1 input token".into());
        }
        ids
    } else {
        prompt::open(input, limit, job_deadline)?
    };
    if let Some((_, expected)) = options.exec_binding {
        let (_, attempt, _) = options.trace_context.ok_or("missing EXEC attempt")?;
        let input = misaka_palw_tir_exec::node::qf1::input_root(attempt.as_bytes(), &ids)?;
        if input.digest != expected.as_bytes() {
            return Err("worker input differs from derived EXEC tokens".into());
        }
    }
    let prompt = u32::try_from(ids.len())?;
    let batch = effective_prefill_batch(options.prefill_batch.map_or(1, |b| b.get()), prompt);
    let policy = standalone_weight_policy(weight_budget, options.projection_cache, batch, options.host_bytes)?;
    let metal_enabled = misaka_palw_tir_exec::fused::metal::metal_enabled();
    let backend = execution_backend(projection_selected, options.scalar_cpu);
    let memory_mode = weight_memory_mode(policy);
    use misaka_palw_tir_exec::node::{memory::AdmissionCheck, qf1::RunControl};
    use std::sync::{Arc, OnceLock};
    let execution_control = Arc::new(OnceLock::<RunControl>::new());
    let ledger_check: Option<AdmissionCheck> = if options.host_pool.is_some() && (job_deadline.is_some() || options.timeout_ms.is_some()) {
        let execution = Arc::clone(&execution_control);
        let opening = open_control.clone();
        Some(Arc::new(move || execution.get().or(opening.as_ref()).map_or(Ok(()), RunControl::check)))
    } else { None };
    let host = misaka_palw_sdk::lineages::tir::standalone_memory_limits_with_admission(
        options.host_bytes, metal_enabled, options.metal_bytes, options.host_pool, ledger_check, options.host_admission,
    )?;
    let heap_budget = std::num::NonZeroU64::new(misaka_palw_tir_exec::fused::metal::metal_buffer_stats().budget_bytes);
    let thermal_start = misaka_palw_tir_exec::fused::metal::host_thermal_state();
    let io_start = process_storage_io();
    let start = std::time::Instant::now();
    let a = if let Some(ms) = options.progress_ms {
        let interval = std::time::Duration::from_millis(ms.get());
        let control = misaka_palw_tir_exec::node::qf1::RunControl::new(job_deadline);
        let mut last = None;
        let mut seen = 0;
        let mut declared = None;
        let report = |visited: u64, total: Option<u64>, error: Option<&str>| {
            let usage = host.as_ref().map(|pool| pool.usage());
            let row = json!({
                "schema_version":1, "purpose":purpose, "logical_profile":"QF1", "phase":"model_open",
                "backend":backend, "memory_mode":memory_mode, "job_elapsed_ms":job_started.elapsed().as_millis(),
                "contract_identity":null, "job":null, "attempt":null, "decode_limit":limit,
                "elapsed_ms":start.elapsed().as_millis(), "position_committed":0, "output_tokens_committed":0,
                "inventory_bytes_visited":visited, "inventory_payload_bytes":total,
                "open_process_storage_io":storage_delta(io_start,process_storage_io()),
                "process_host_budget_bytes":options.host_bytes, "process_host_reserved_bytes":usage.map(|u|u.reserved_bytes),
                "process_memory":process_memory::sample(), "root_sealed":false,
                "material_durable":false, "mining_eligible":false, "reason":error
            });
            let _ = writeln!(io::stderr().lock(), "{row}");
        };
        let result = TirArtifactV1::open_authenticated_with_progress(path, policy, &control, &mut |visited, total| {
            seen = visited;
            declared = Some(total);
            let now = std::time::Instant::now();
            if last.is_none_or(|t| now.duration_since(t) >= interval) || visited == total {
                report(visited, declared, None);
                last = Some(now);
            }
        });
        if let Err(error) = &result { report(seen, declared, Some(error)); }
        result?
    } else {
        match &open_control {
            Some(control) => TirArtifactV1::open_authenticated_with_control(path, policy, control)?,
            None => TirArtifactV1::open_with_residency(path, policy)?,
        }
    };
    let worker_before_seal = std::sync::Mutex::new(None);
    let mut local = misaka_palw_sdk::qf1_local::bind_standalone(&a)?
        .with_gpu_required(options.gpu_required)
        .with_scalar_cpu(options.scalar_cpu);
    if let Some(control) = &open_control { control.check()?; }
    if let Some(p) = &provider { local = local.with_gpu_projection(p); }
    if let Some((dir, capacity)) = options.retained_pool { local = local.with_retained_pool(dir, capacity); }
    if let Some((dir, capacity)) = options.scratch_pool { local = local.with_scratch_pool(dir, capacity); }
    let kv = options.kv;
    if let Some(batch) = options.prefill_batch { local = local.with_prefill_batch(batch); }
    if let Some((dir, bytes)) = options.retention {
        local = local.with_retained_trace(dir, bytes)?;
    }
    if let Some(bytes) = options.body_bytes {
        local = local.with_trace_spool_bytes(bytes)?;
    }
    if let Some((host, disk)) = kv {
        local = local.with_kv_spill(host, disk)?;
    }
    let class = a.class()?;
    let id = local.identity();
    if options.exec_binding.is_some_and(|(registered, _)| registered != id) {
        return Err("worker artifact differs from registered EXEC model identity".into());
    }
    let (job, attempt, context) = options.trace_context.unwrap_or_else(|| {
        let job = blake2b_512_keyed(b"MISAKA/private/QF1/replay-job/v1", id.class.as_byte_slice());
        let context = blake2b_512_keyed(b"MISAKA/private/QF1/local-trace/v1", job.as_byte_slice());
        (job, kaspa_hashes::Hash::from_bytes([0; 32]), context)
    });
    let open_millis = start.elapsed().as_millis();
    let io_open = process_storage_io();
    let memory_open = process_memory::sample();
    let opened_weights = a.residency_stats();
    let exec_start = std::time::Instant::now();
    let execution_deadline = options.timeout_ms.map(|ms| exec_start
        .checked_add(std::time::Duration::from_millis(ms)).ok_or("QF1 timeout out of range")).transpose()?;
    if let Some(deadline) = job_deadline.into_iter().chain(execution_deadline).min() {
        let control = execution_control.get_or_init(|| RunControl::new(Some(deadline)));
        local = local.with_run_control(control.clone());
    }
    if options.progress_ms.is_some() || provider.is_some() {
        use misaka_palw_tir_exec::{fused::metal, node::qf1::RunPhase};
        let interval = options.progress_ms.map(|ms| std::time::Duration::from_millis(ms.get()));
        let final_worker = &worker_before_seal;
        let last = std::sync::Mutex::new(None);
        let artifact = &a;
        let configured_metal = metal_enabled;
        let projection = provider.as_ref();
        let host_pool = host.clone();
        let host_capacity = options.host_bytes;
        local = local.with_progress_observer(move |state, error| {
            if state.phase == RunPhase::StopReadout && error.is_none()
                && let Some(p) = projection {
                *final_worker.lock().unwrap() = p.observe_worker(process_memory::sample_pid);
            }
            let Some(interval) = interval else { return };
            let mut last = last.lock().unwrap();
            let now = std::time::Instant::now();
            let key = (state.phase, state.cpu_retry);
            if error.is_none() && last.is_some_and(|(k, t)| k == key && now.duration_since(t) < interval) {
                return;
            }
            *last = Some((key, now));
            let heap = configured_metal.then(metal::metal_buffer_stats);
            let host_usage = host_pool.as_ref().map(|pool|pool.usage());
            let weights = artifact.residency_stats();
            let mut row = json!({
                "schema_version": 1, "purpose": purpose, "logical_profile": "QF1",
                "contract_identity": id.descriptor.to_string(), "job": state.job.to_string(),
                "attempt": kaspa_hashes::Hash::from_bytes(state.attempt).to_string(),
                "elapsed_ms": now.duration_since(exec_start).as_millis(),
                "phase": state.phase.as_str(), "position_committed": state.position_committed, "kv_io": state.kv_spill.map(kv_io),
                "output_tokens_committed": state.output_tokens_committed, "decode_limit": limit,
                "backend": if state.cpu_retry.is_some() { "cpu" } else { backend },
                "memory_mode":memory_mode, "job_elapsed_ms":now.duration_since(job_started).as_millis(),
                "host_quote_bytes": state.host_quote_bytes, "host_reserved_bytes": state.host_reserved_bytes,
                "process_host_budget_bytes": host_capacity, "process_host_reserved_bytes": host_usage.map(|u|u.reserved_bytes),
                "process_host_peak_reserved_bytes": host_usage.map(|u|u.peak_reserved_bytes),
                "metal_device_memory":configured_metal.then(metal_device_memory).flatten(),
                "process_metal_heap_budget_bytes": heap_budget,
                "process_metal_heap_peak_reserved_bytes": heap.as_ref().filter(|_| heap_budget.is_some()).map(|s|s.peak_reserved_bytes),
                "process_metal_heap_peak_allocated_bytes": heap.as_ref().filter(|_| heap_budget.is_some()).map(|s|s.peak_allocated_bytes),
                "artifact_logical_read_bytes": weights.map(|s|s.bytes_read),
                "projection_served_from_cache_bytes": weights.map(|s|s.projection_served_from_cache_bytes),
                "projection_read_bytes": weights.map(|s|s.projection_read_bytes),
                "execution_process_storage_io": storage_delta(io_open, process_storage_io()),
                "process_memory":process_memory::sample(),
                "process_host_to_shared_copy_bytes": heap.as_ref().map(|s|s.host_to_shared_copy_bytes),
                "process_shared_to_host_copy_bytes": heap.as_ref().map(|s|s.shared_to_host_copy_bytes),
                "process_gemv_weight_copy_bytes": heap.as_ref().map(|s|s.gemv_weight_copy_bytes),
                "process_gemv_activation_copy_bytes": heap.as_ref().map(|s|s.gemv_activation_copy_bytes),
                "trace_body_index": state.body_index.map(|i|json!({"records_indexed":i.records_indexed,"records_total":i.records_total})),
                "trace_spool_bytes": state.trace_spool_bytes, "root_sealed": state.root_sealed,
                "material_durable": state.material_durable, "mining_eligible": false,
                "cpu_retry_position": state.cpu_retry.map(|r| r.position),
                "cpu_retry_reason": state.cpu_retry.map(|r| format!("{:?}", r.reason)), "reason": error,
            });
            row["trace_seal_padding"] = json!(state.seal_padding.map(|p|json!({"leaves_hashed":p.leaves_hashed,"leaves_total":p.leaves_total})));
            row["trace_spool"] = json!(state.trace_spool.map(|s| json!({
                "reserved_bytes": s.reserved_bytes, "written_bytes": s.written_bytes,
                "file_backed": s.file_backed, "shares_retained_records": s.shares_retained_records,
                "allocated_file_bytes_at_reservation": s.allocated_file_bytes
            })));
            row["process_retained_history_bytes"] = json!(heap.as_ref().map(|s|s.retained_history_bytes));
            row["process_history_reused_bytes"] = json!(heap.as_ref().map(|s|s.history_reused_bytes));
            row["process_weight_registration_hits"] = json!(heap.as_ref().map(|s|s.weight_registration_hits));
            row["process_retained_weight_registration_bytes"] = json!(heap.as_ref().map(|s|s.retained_weight_registration_bytes));
            row["process_gemv_aliased_weight_bytes"] = json!(heap.as_ref().map(|s|s.gemv_aliased_weight_bytes));
            if let Some(p) = projection {
                row["wgpu_projection_transfers"] = projection_transfers(p);
                row["wgpu_worker_device"] = worker_device_info(p);
                row["wgpu_worker_memory"] = json!(p.observe_worker(process_memory::sample_pid));
            }
            let _ = writeln!(io::stderr().lock(), "{row}");
        });
    }
    let (answer, trace_result) = if trace {
        let run = match options.expected {
            Some((answer_len, ticket)) => {
                let request = misaka_palw_tir_exec::node::qf1::TraceRequest { context_digest: context, answer_len, open: Some(1) };
                let expected = misaka_palw_tir_exec::node::qf1::OriginalExpectation {
                    ticket, trace_count: options.expected_trace_count.map(|n| n.get()),
                };
                local.replay_trace_with_original(&ids, limit, cap, job, attempt.as_bytes(), request, Some(expected))?
            }
            None => local.produce_trace(&ids, limit, cap, job, attempt.as_bytes(), context, Some(1))?,
        };
        let opening = run.opening.ok_or("missing requested local trace opening")?;
        if !run.roots[3].verify_opening(opening.index, &opening.record, &opening.siblings) {
            return Err("local trace opening failed verification".into());
        }
        if options.worker_original_body || options.worker_evaluation_body || options.worker_retained_original {
            if let Some(control) = &open_control { control.check()?; }
            let body = json!({
                "counts":run.roots.map(|root| root.count()),
                "roots":run.roots.map(|root| Hash64::from_bytes(root.digest)),
                "ticket":run.ticket,
            });
            let response = if options.worker_retained_original {
                let generation = run.retained_generation.as_deref()
                    .and_then(Path::file_name).and_then(|s| s.to_str()).ok_or("missing sealed QF1 generation")?;
                json!({"generation":generation,"body":body})
            } else { body };
            let mut out = io::stdout().lock();
            serde_json::to_writer(&mut out, &response)?;
            out.write_all(b"\n")?;
            out.flush()?;
            return Ok(());
        }
        let spool = run.spool.as_ref();
        let mut trace_result = json!({
            "body_replay_us":run.timings.body_replay.map(|d|d.as_micros()),
            "body_spool_read":run.timings.spool_read.map(spool_read_io),
            "merkle_seal_us":run.timings.merkle_seal.as_micros(),
            "publish_us":run.timings.publish.map(|d|d.as_micros()),
            "retained_generation": run.retained_generation,
            "retained_files":run.retained_files.map(|u|json!({"logical_bytes":u.logical_bytes,"allocated_bytes_after_seal":u.allocated_bytes})),
            "trace_count": run.roots[3].count(),
            "job":job.to_string(), "attempt":attempt.to_string(), "context_digest":context.to_string(),
            "kv_io": run.kv_spill.map(kv_io),
            "complete_replay": options.expected.is_some(),
            "spool_allocated_file_bytes_at_reservation":spool.and_then(|s|s.allocated_file_bytes),
            "spool_reserved_bytes": spool.map(|s|s.reserved_bytes),
            "spool_shares_retained_records": spool.map(|s|s.shares_retained_records),
            "spool_written_bytes": spool.map(|s|s.written_bytes),
            "spool_file_backed": spool.map(|s|s.file_backed),
            "roots": run.roots.map(|root| Hash64::from_bytes(root.digest).to_string()),
            "ticket": run.ticket
        });
        if let Some(target) = options.fixed_target {
            trace_result["fixed_target_decimal"] = json!(target.to_decimal_string());
            trace_result["ticket_meets_target"] = json!(target.admits_ticket_be(&run.ticket));
        }
        (run.answer, Some(trace_result))
    } else {
        (local.replay(&ids, limit, cap, job, [0; 32])?, None)
    };
    let finished = std::time::Instant::now();
    let exec_millis = finished.duration_since(exec_start).as_millis();
    let io_end = process_storage_io();
    let thermal_end = misaka_palw_tir_exec::fused::metal::host_thermal_state();
    let memory_end = process_memory::sample();
    let metal = misaka_palw_tir_exec::fused::metal::metal_buffer_stats();
    let (metal_launches, metal_fallbacks) = misaka_palw_tir_exec::fused::metal::metal_counts();
    let weights = a.residency_stats().map(|s| {
        json!({
            "pinned_bytes":s.pinned_bytes,"projection_tile_bytes":s.projection_tile_bytes,
            "open_logical_read_bytes":opened_weights.map(|w|w.bytes_read),
            "execution_logical_read_bytes":opened_weights.and_then(|w|s.bytes_read.checked_sub(w.bytes_read)),
            "projection_cache_bytes":s.projection_cache_bytes,"projection_served_from_cache_bytes":s.projection_served_from_cache_bytes,
            "projection_read_bytes":s.projection_read_bytes,"routed_read_bytes":s.routed_bytes_read,
            "routed_cache_hits":s.hits,"routed_cache_misses":s.misses,"routed_cache_evictions":s.evictions,
            "logical_read_bytes":s.bytes_read,"gathered_read_bytes":s.gathered_bytes,"gathered_cache_charge_bytes":s.gathered_cache_charge_bytes,"gathered_cache_capacity_bytes":s.gathered_cache_capacity_bytes,"gathered_cache_hit_bytes":s.gathered_cache_hit_bytes,"whole_reads":s.whole_reads
        })
    });
    let timing = answer.timings;
    let rate = |count: usize, elapsed: std::time::Duration| {
        (count > 0 && !elapsed.is_zero()).then(|| count as f64 / elapsed.as_secs_f64())
    };
    let generation_timing = json!({
        "time_to_first_token_us":timing.time_to_first_token.as_micros(),
        "prefill_positions":timing.prefill_positions,"prefill_us":timing.prefill.as_micros(),
        "prefill_positions_per_s":rate(timing.prefill_positions as usize, timing.prefill),
        "decode_positions_after_first":answer.tokens.len() - 1,
        "decode_after_first_us":timing.decode_after_first.map(|d|d.as_micros()),
        "decode_tokens_per_s":timing.decode_after_first.and_then(|d|rate(answer.tokens.len()-1,d)),
    });
    let (_, leaves) = a.inventory_root()?;
    let mut report = json!({
        "purpose":purpose, "process_host_budget_bytes":options.host_bytes, "process_host_peak_reserved_bytes":host.as_ref().map(|p|p.usage().peak_reserved_bytes),
        "process_storage_io":{"open":storage_delta(io_start,io_open),"execution":storage_delta(io_open,io_end)},
        "process_memory":{"after_open":memory_open,"after_execution":memory_end},
        "open_ms":open_millis,"execution_ms":exec_millis,"generation_timing":generation_timing,"weight_store":weights,
        "metal_device_memory":metal_enabled.then(metal_device_memory).flatten(),
        "metal_buffer_heap":heap_budget.map(|_|json!({
            "budget_bytes":metal.budget_bytes,"peak_reserved_bytes":metal.peak_reserved_bytes,
            "peak_allocated_bytes":metal.peak_allocated_bytes,"refused":metal.refused,
            "allocations":metal.heap_allocations,"gemv_buffer_reuses":metal.gemv_buffer_reuses,
            "retained_gemv_heap_bytes":metal.retained_gemv_heap_bytes
        })),
        "gpu_required":options.gpu_required,"committed_gpu_kernels":answer.gpu_kernels,"metal_environment":metal_environment(),
        "metal_kernel_checks":answer.metal_kernel_checks.as_ref().map(|v|v.iter().copied().collect::<BTreeMap<_, _>>()),
        "metal_command_metrics": (metal_launches > 0).then(||json!({
            "host_to_shared_copy_bytes":metal.host_to_shared_copy_bytes, "shared_to_host_copy_bytes":metal.shared_to_host_copy_bytes,
            "history_copy_bytes":metal.history_copy_bytes, "history_reused_bytes":metal.history_reused_bytes,
            "retained_history_bytes":metal.retained_history_bytes, "max_command_readback_bytes":metal.max_command_readback_bytes,
            "weight_registration_hits":metal.weight_registration_hits,
            "retained_weight_registration_bytes":metal.retained_weight_registration_bytes,
            "gemv_aliased_weight_bytes":metal.gemv_aliased_weight_bytes,
            "gemv_weight_copy_bytes":metal.gemv_weight_copy_bytes, "gemv_activation_copy_bytes":metal.gemv_activation_copy_bytes,
            "timed_commands":metal.timed_commands,"gpu_time_ns":metal.gpu_time_ns,"mean_gpu_command_ns":metal.gpu_time_ns.checked_div(metal.timed_commands),"p95_gpu_time_upper_ns":metal.p95_gpu_time_upper_ns,"max_gpu_command_ns":metal.max_gpu_command_ns
        })),
        "metal_exp_dispatches":misaka_palw_tir_exec::fused::metal::metal_exp_dispatches(), "metal_value_dispatches":misaka_palw_tir_exec::fused::metal::metal_value_dispatches(), "metal_score_dispatches":misaka_palw_tir_exec::fused::metal::metal_score_dispatches(), "metal_dispatches":metal_launches,"metal_fallbacks":metal_fallbacks,
        "kv_io":answer.kv_spill.map(kv_io), "kv_spill_budgets":kv.map(|(host,disk)|json!({"host_payload_bytes":host,"disk_bytes":disk})), "trace":trace_result,"weight_budget_bytes":weight_budget,"artifact_bytes":a.container().file_len,"parameter_instances":a.header().tensors.len(),
        "artifact_root":id.inventory.to_string(),"inventory_leaves":leaves,"class":id.class.to_string(),
        "graph_ir_root":class.graph_ir_root().to_string(),"layout_digest":class.layout_digest().to_string(),
        "tokenizer":id.tokenizer.to_string(),"local_descriptor":id.descriptor.to_string(),
        "cpu_retry":answer.cpu_retry.map(|r|json!({"position":r.position,"reason":format!("{:?}",r.reason)})),"input_positions":ids.len(),"decode_limit":limit,"processed_positions":answer.processed_positions,"output_ids":answer.tokens,
        "stop":format!("{:?}",answer.stop),"readout_z":Hash64::from_bytes(answer.z).to_string(),
    });
    report["job_elapsed_ms"] = json!(finished.duration_since(job_started).as_millis());
    report["backend"] = json!(if answer.cpu_retry.is_some() { "cpu" } else { backend });
    report["memory_mode"] = json!(memory_mode);
    report["replay_prefill_batch"] = json!(batch);
    if let Some(calls) = answer.scalar_projection_calls { report["scalar_projection_calls"] = json!(calls); }
    report["mining_eligible"] = json!(false);
    if let Some(admission) = host.as_ref().and_then(|p| p.shared_host_admission()) {
        let [ongoing, panel, court] = admission.reserved_bytes;
        report["shared_host_admission"] = json!({"priority":format!("{:?}",admission.priority),
            "ongoing_reserved_bytes":ongoing,"panel_reserved_bytes":panel,"court_reserved_bytes":court});
    }
    report["metal_fallback_input_bytes"] = json!(misaka_palw_tir_exec::fused::metal::metal_fallback_input_bytes());
    if let Some((_, cap)) = options.projection_helper { report["wgpu_projection_tile_bytes"] = json!(cap); }
    if let Some(p) = &provider {
        report["wgpu_device_pool_directory"] = json!(options.device_pool_directory);
        report["wgpu_projection_pool_limit_bytes"] = json!(options.projection_pool_limit);
        report["wgpu_projection_transfers"] = projection_transfers(p);
        report["wgpu_worker_device"] = worker_device_info(p);
        report["wgpu_worker_memory"] = json!(*worker_before_seal.lock().unwrap());
        report["wgpu_worker_memory_phase"] = json!("stop_readout");
        report["wgpu_worker_live_after_execution"] = json!(p.observe_worker(Some).is_some());
    }
    report["host_environment"] = json!({
        "os": std::env::consts::OS, "architecture": std::env::consts::ARCH,
        "available_parallelism": std::thread::available_parallelism().ok().map(|n| n.get()),
        "rayon_threads": rayon::current_num_threads(),
        "thermal_state_before_open": thermal_start, "thermal_state_after_execution": thermal_end,
        "os_page_cache_policy": "uncontrolled",
        "filesystem_devices": {
            "artifact": filesystem_device(a.container().tensor_file().descriptor().metadata()),
            "temporary": filesystem_device(fs::metadata(std::env::temp_dir())),
            "retention": options.retention.and_then(|(dir, _)| filesystem_device(fs::metadata(dir)))
        }
    });
    report["metal_shared_weights_requested"] = json!(options.metal_shared_weights);
    report["prompt_token_ids_root"] = json!(answer.prompt_token_ids_root.to_string());
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

type HostPool = std::sync::Arc<misaka_palw_tir_exec::node::memory::ProcessMemoryBudget>;

fn preparation_limits(mut options: &[String]) -> Result<(Option<u64>, Option<HostPool>)> {
    let (mut weight_budget, mut host_budget, mut directory) = (None, None, None);
    while !options.is_empty() {
        let [flag, value, rest @ ..] = options else { return Err("missing model preparation option value".into()) };
        match flag.as_str() {
            "--weight-budget-bytes" if weight_budget.is_none() => weight_budget = Some(value.parse()?),
            "--host-budget-bytes" if host_budget.is_none() => host_budget = Some(value.parse()?),
            "--host-pool-dir" if directory.is_none() => directory = Some(Path::new(value)),
            _ => return Err(format!("unknown or repeated model preparation option {flag}").into()),
        }
        options = rest;
    }
    let host = misaka_palw_sdk::lineages::tir::standalone_memory_limits_with_pool(host_budget, false, None, directory)?;
    Ok((weight_budget, host))
}

#[derive(Default)]
struct TileOptions {
    host: Option<HostPool>,
    weight_budget: Option<u64>,
    projection_cache: Option<u64>,
    deadline: Option<std::time::Instant>,
    measure: bool,
    scalar_cpu: bool,
}

fn residual_tile_weight_policy(budget: Option<u64>, cache: Option<u64>) -> Result<TirResidencyPolicyV1> {
    let policy = standalone_weight_policy(budget, cache, 1, None)?;
    Ok(match budget {
        Some(budget_bytes) => TirResidencyPolicyV1::CompositeBytes {
            budget_bytes, cache_bytes: cache.unwrap_or(0),
            adapter_bytes: misaka_palw_sdk::qf1_local::residual_tiles::Candidate::adapter_bytes()?,
        },
        None => policy,
    })
}

fn tiles(
    parent: &str, section: &str, job: Option<(&str, u32, Vec<&str>)>, options: TileOptions,
) -> Result<()> {
    use kaspa_consensus_core::palw_qf1::{VOCAB, is_eos};
    use misaka_palw_sdk::qf1_local::residual_tiles::Candidate;
    use misaka_palw_tir_exec::{NoSink, Slice, TirExecutor};
    use sha2::{Digest, Sha256};
    let TileOptions { weight_budget, projection_cache, deadline, measure, scalar_cpu, host } = options;
    if scalar_cpu && misaka_palw_tir_exec::fused::metal::metal_enabled() {
        return Err("--scalar-cpu requires the CPU backend".into());
    }
    let control = misaka_palw_tir_exec::control::ExecutionControl::new(deadline);
    control.check()?;
    let job = job.map(|(path, limit, remaining)| {
        prompt::open(Path::new(path), limit, deadline).map(|ids| (ids, limit, remaining))
    }).transpose()?;
    let section = Path::new(section);
    if job.is_some() {
        // Diagnose a missing or malformed section before authenticating the entire parent.
        Candidate::section_reference(section)?;
    }
    let policy = residual_tile_weight_policy(weight_budget, projection_cache)?;
    let sample = || (std::time::Instant::now(), process_storage_io());
    let before_open = measure.then(sample);
    let setup_bytes = host.as_ref().map(|_| if job.is_none() {
        Candidate::pack_workspace_bytes()
    } else {
        Candidate::adapter_bytes()
    }).transpose()?;
    let setup_lease = host.as_ref().zip(setup_bytes).map(|(pool, bytes)| {
        pool.reserve(if job.is_none() { "tir-qf1-pack-section" } else { "tir-qf1-scale-tables" }, bytes)
    }).transpose()?;
    let parent = if deadline.is_some() {
        TirArtifactV1::open_authenticated_with_rules(Path::new(parent), policy, Default::default(),
            &|| control.check().map_err(str::to_owned), &mut |_, _| {})?
    } else {
        TirArtifactV1::open_with_residency(Path::new(parent), policy)?
    };
    control.check()?;
    let candidate = Candidate::over(&parent)?;
    if job.is_none() {
        candidate.write(&parent, section)?;
    }
    let artifact = candidate.open(&parent, section)?;
    let id = candidate.bind(&artifact)?.identity();
    drop(candidate);
    drop(setup_lease);
    let reference = artifact.composite_ref().unwrap();
    let mut report = json!({"class":id.class,"parent":reference.parent_class,"inventory":id.inventory,"descriptor":id.descriptor,
        "adapter_root":reference.adapter_root,"section_bytes":fs::metadata(section)?.len(),
        "program_sha256":format!("{:x}",Sha256::digest(&artifact.class()?.program))});
    if job.is_none() {
        if let Some(budget) = weight_budget {
            let stats = artifact.residency_stats().ok_or("missing packed residual-tile weight placement")?;
            report["weight_store"] = json!({"budget_bytes":budget,"whole_reads":stats.whole_reads});
        }
        if let Some(pool) = &host {
            let usage = pool.usage();
            report["section_writer_workspace_bytes"] = json!(setup_bytes);
            report["process_host_budget_bytes"] = json!(pool.capacity_bytes());
            report["process_host_peak_reserved_bytes"] = json!(usage.peak_reserved_bytes);
        }
        use kaspa_consensus_core::{
            config::params::{PALW_T12_MODEL_PANEL_ONE_FENCE_DAA_V1, palw_t12_shipped_params},
            palw_improve_composite_v1::{PalwTirCompositeAdmissionV1, palw_tir_composite_admits_v1},
            palw_mode_v2::PalwConsensusMode,
            palw_tir_admission_v1::palw_tir_carriable_close_bytes_v1,
            palw_tir_close_size_v1::PALW_TIR_CLOSE_SIZING_WORK_CAP_V1,
        };
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("T12 has no court".into()) };
        let daa = PALW_T12_MODEL_PANEL_ONE_FENCE_DAA_V1;
        let rules = PalwTirCompositeAdmissionV1 {
            court: params.palw_kary_court_active_at(daa),
            carriable: palw_tir_carriable_close_bytes_v1(&bundle.court),
            work_cap: PALW_TIR_CLOSE_SIZING_WORK_CAP_V1,
        };
        let sizes = palw_tir_composite_admits_v1(
            &parent.class()?,
            &reference.parent_class,
            &reference.parent_root,
            &artifact.class()?,
            &id.class,
            &id.inventory,
            reference,
            &rules,
        );
        report["composite_court"] = match sizes {
            Ok(bounds) => {
                json!({"daa":daa,"carriable":rules.carriable,"bounds":bounds.len(),"max_close":bounds.iter().map(|b|b.close_bytes).max(),
                "max_root_claim":bounds.iter().map(|b|b.root_claim_bytes).max()})
            }
            Err(reason) => json!({"daa":daa,"carriable":rules.carriable,"refusal":reason.to_string()}),
        };
    }
    if let Some((first, limit, remaining)) = job {
        let batch = !remaining.is_empty();
        let mut previous_weights = None;
        let mut previous_gpu = (0, 0);
        let identity = report;
        let geometry = host.as_ref().map(|_| -> Result<_> {
            use kaspa_consensus_core::{palw_tir_attempt_v1::PalwTirJobFactsV1, palw_tir_step_v1::PalwTirStepSpaceV1};
            let class = artifact.class()?;
            Ok((PalwTirStepSpaceV1::new(&class)?, PalwTirJobFactsV1::of(&class, &artifact.plan().program, id.class)))
        }).transpose()?;
        let inputs = std::iter::once(Ok(first)).chain(remaining.into_iter().map(|path| prompt::open(Path::new(path), limit, deadline)));
        for (index, ids) in inputs.enumerate() {
            let ids = ids?;
            let before_job = if index == 0 { before_open } else { measure.then(sample) };
            control.check()?;
            artifact.check_weights_unmodified()?;
            let mut report = identity.clone();
            let _executor_lease = if let Some((pool, (space, facts))) = host.as_ref().zip(geometry.as_ref()) {
                use misaka_palw_tir_exec::node::memory;
                let ctx = kaspa_consensus_core::palw_tir_attempt_v1::palw_tir_job_context_v1(facts, (ids.len().try_into()?, limit));
                // The fixed scale section adds only small scalar and per-channel tables.
                // The parent's pinned set already bounds each such operand.
                let working = match artifact.weight_store() {
                    Some(store) => memory::qf1_resident_kv_streamed_executor_storage_need(space, artifact.plan(), &ctx, &store.arithmetic())?,
                    None => memory::tir_executor_storage_need_v1(space, artifact.plan(), &ctx)?,
                };
                let bytes = misaka_palw_tir_exec::node::qf1::replay_execution_quote(artifact.plan(), working, limit, 1)?;
                let lease = pool.reserve("tir-qf1-tile-replay", bytes)?;
                report["executor_reserved_bytes"] = json!(bytes);
                report["process_host_budget_bytes"] = json!(pool.capacity_bytes());
                Some(lease)
            } else { None };
            let scalar = misaka_palw_tir_exec::kernels::matmul::ScalarProjection::default();
            let mut engine = TirExecutor::new(artifact.plan(), artifact.params())?;
            if scalar_cpu {
                engine.set_projection_kernel(&scalar);
            } else {
                engine.set_fused(true);
            }
            let mut values = NoSink;
            let mut checked = control.observe(&mut values);
            let mut unobserved = NoSink;
            let sink: &mut dyn misaka_palw_tir_exec::StepSink = if deadline.is_some() { &mut checked } else { &mut unobserved };
            let before_prefill = measure.then(sample);
            for &token in &ids[..ids.len() - 1] {
                engine.step_opt(token, sink, false)?;
            }
            let before_decisions = measure.then(sample);
            let mut token = *ids.last().unwrap();
            let mut answers = Vec::new();
            let mut hashes = Vec::new();
            for _ in 0..limit {
                engine.step_opt(token, sink, true)?;
                let (_, Slice::I32(logits)) = engine.logits() else { return Err("missing i32 logits".into()) };
                if logits.len() != VOCAB as usize {
                    return Err("vocabulary mismatch".into());
                }
                let max = logits.iter().max().ok_or("empty logits")?;
                token = logits.iter().position(|x| x == max).unwrap() as u32;
                let mut digest = Sha256::new();
                let (blocks, tail) = logits.as_chunks::<256>();
                for block in blocks {
                    digest.update(block.map(i32::to_le_bytes).as_flattened());
                }
                for value in tail {
                    digest.update(value.to_le_bytes());
                }
                hashes.push(format!("{:x}", digest.finalize()));
                answers.push(token);
                if is_eos(token) {
                    break;
                }
            }
            if let (Some(open), Some(prefill), Some(decisions)) = (before_job, before_prefill, before_decisions) {
                let end = sample();
                report["measurement"] = json!({
                    "open_and_prepare_us":(prefill.0 - open.0).as_micros(),
                    "prefill_us":(decisions.0 - prefill.0).as_micros(),
                    "decisions_us":(end.0 - decisions.0).as_micros(),
                    "prefill_positions":ids.len() - 1, "decision_positions":answers.len(),
                    "process_storage_io":{"open_and_prepare":storage_delta(open.1,prefill.1),
                        "prefill":storage_delta(prefill.1,decisions.1),"decisions":storage_delta(decisions.1,end.1)},
                    "process_memory":process_memory::sample(),
                    "metal_device_memory":misaka_palw_tir_exec::fused::metal::metal_enabled().then(metal_device_memory).flatten(),
                });
            }
            artifact.check_weights_unmodified()?;
            if let Some(budget) = weight_budget {
                let weights = artifact.residency_stats().ok_or("missing residual-tile weight placement")?;
                if weights.budget_bytes != budget {
                    return Err("residual-tile weight budget differs from request".into());
                }
                let (reads, whole, cached) = previous_weights.unwrap_or((0, 0, 0));
                previous_weights = Some((weights.projection_read_bytes, weights.whole_reads, weights.projection_served_from_cache_bytes));
                report["weight_store"] = json!({"budget_bytes":budget,"pinned_bytes":weights.pinned_bytes,
                    "floor_bytes":weights.floor_bytes,"projection_tile_bytes":weights.projection_tile_bytes,
                    "projection_read_bytes":weights.projection_read_bytes - reads,"whole_reads":weights.whole_reads - whole});
                if let Some(limit) = projection_cache {
                    report["weight_store"]["projection_cache_limit_bytes"] = json!(limit);
                    report["weight_store"]["projection_cache_bytes"] = json!(weights.projection_cache_bytes);
                    report["weight_store"]["projection_served_from_cache_bytes"] = json!(weights.projection_served_from_cache_bytes - cached);
                }
            }
            if let Some(pool) = &host {
                report["process_host_peak_reserved_bytes"] = json!(pool.usage().peak_reserved_bytes);
            }
            report["output_ids"] = json!(answers);
            if misaka_palw_tir_exec::fused::metal::metal_enabled() {
                let counts = misaka_palw_tir_exec::fused::metal::metal_counts();
                let (answered, handed_back) = (counts.0 - previous_gpu.0, counts.1 - previous_gpu.1);
                previous_gpu = counts;
                if answered == 0 {
                    return Err("residual-tile replay completed without a Metal kernel".into());
                }
                report["metal_answered_calls"] = json!(answered);
                report["metal_handed_back_calls"] = json!(handed_back);
            }
            if scalar_cpu {
                report["scalar_projection_calls"] = json!(scalar.completed_calls());
            }
            report["logits_sha256"] = json!(hashes);
            report["input_ids"] = json!(ids);
            report["stop"] = json!(if is_eos(token) { "Eos" } else { "Limit" });
            let output = if batch { serde_json::to_string(&report)? } else { serde_json::to_string_pretty(&report)? };
            control.check()?;
            writeln!(io::stdout().lock(), "{output}")?;
        }
        return Ok(());
    }
    let output = serde_json::to_string_pretty(&report)?;
    control.check()?;
    println!("{output}");
    Ok(())
}

fn full_tiles(parent: &str, section: &str, export: bool, options: &[String]) -> Result<()> {
    use kaspa_consensus_core::{
        config::params::{PALW_T12_MODEL_PANEL_ONE_FENCE_DAA_V1, palw_t12_shipped_params},
        palw_mode_v2::PalwConsensusMode,
        palw_tir_admission_v1::{palw_tir_carriable_close_bytes_v1, palw_tir_carried_closes_admit_v1},
        palw_tir_attempt_v1::palw_tir_canonical_context_v1,
        palw_tir_close_size_v1::PALW_TIR_CLOSE_SIZING_WORK_CAP_V1,
        palw_tir_fence2_v1::palw_tir_close_twin_v1,
        palw_tir_step_v1::PalwTirStepSpaceV1,
    };
    use misaka_palw_sdk::qf1_local::residual_tiles::Candidate;
    let (weight_budget, host) = preparation_limits(options)?;
    let section = Path::new(section);
    Candidate::section_reference(section)?;
    // Candidate keeps its generated scale tables alive alongside the opened section.
    let _scale_tables = host.as_ref().map(|pool| -> Result<_> {
        Ok(pool.reserve("tir-qf1-scale-tables", Candidate::adapter_bytes()?)?)
    }).transpose()?;
    let parent = TirArtifactV1::open_with_residency(Path::new(parent), residual_tile_weight_policy(weight_budget, None)?)?;
    let candidate = Candidate::over(&parent)?;
    let source = candidate.open(&parent, section)?;
    if export {
        return Ok(candidate.write_full(&source, io::BufWriter::new(io::stdout().lock()))?);
    }
    let (id, root) = candidate.full_identity(&source)?;
    let class = source.class()?;
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("T12 has no court".into()) };
    let daa = PALW_T12_MODEL_PANEL_ONE_FENCE_DAA_V1;
    let space = PalwTirStepSpaceV1::new(&class)?;
    let job = palw_tir_canonical_context_v1(&class, id, (1, class.layout.max_context)).ok_or("invalid QF1 context")?;
    let limit = palw_tir_carriable_close_bytes_v1(&bundle.court);
    let bounds = palw_tir_carried_closes_admit_v1(
        &space,
        &space.program,
        &job,
        params.palw_kary_court_active_at(daa),
        limit,
        PALW_TIR_CLOSE_SIZING_WORK_CAP_V1,
        palw_tir_close_twin_v1(params.palw_tir_demand_rules_at(daa)),
    );
    let sizing = match bounds {
        Ok(bounds) => json!({"bounds":bounds.len(),"max_close":bounds.iter().map(|b|b.close_bytes).max(),
            "max_root_claim":bounds.iter().map(|b|b.root_claim_bytes).max()}),
        Err(reason) => json!({"refusal":reason.to_string()}),
    };
    let mut report = json!({"class":id,"inventory":root,"context":class.layout.max_context,
        "daa":daa,"carriable":limit,"full_court":sizing});
    if weight_budget.is_some() {
        let stats = source.residency_stats().ok_or("missing residual-tile weight placement")?;
        report["weight_store"] = json!({"budget_bytes":stats.budget_bytes,"whole_reads":stats.whole_reads,
            "descriptor_read_bytes":stats.bytes_read});
    }
    if let Some(pool) = host {
        report["process_host_budget_bytes"] = json!(pool.capacity_bytes());
        report["process_host_peak_reserved_bytes"] = json!(pool.usage().peak_reserved_bytes);
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

pub(crate) fn run() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [cmd, backend, bytes] if cmd == "check-backend" => {
            if !misaka_palw_sdk::lineages::tir::select_standalone_backend(backend)? {
                return Err("check-backend expects metal or metal-gqa".into());
            }
            let bytes = bytes.parse::<u64>()?;
            misaka_palw_sdk::lineages::tir::set_metal_buffer_budget(bytes)?;
            let checks = misaka_palw_tir_exec::fused::metal::qf1_kernel_checks()?.into_iter().collect::<BTreeMap<_, _>>();
            let passed = checks.values().all(|&ok| ok);
            println!("{}", json!({"schema_version":1, "backend":backend, "heap_budget_bytes":bytes, "metal_environment":metal_environment(), "checks":checks,"passed":passed}));
            if passed { Ok(()) } else { Err("Metal kernel checks did not pass under the selected budget".into()) }
        }
        [cmd, parent, section, options @ ..] if cmd == "export-tiles" || cmd == "full-tiles" => {
            full_tiles(parent, section, cmd == "export-tiles", options)
        }
        [cmd, inventory, file, flags @ ..] if cmd == "pack" => pack(Path::new(inventory), Path::new(file), flags),
        [cmd, parent, section, flags @ ..] if cmd == "pack-tiles" => {
            let (weight_budget, host) = preparation_limits(flags)?;
            tiles(parent, section, None, TileOptions { weight_budget, host, ..TileOptions::default() })
        }
        [cmd, parent, section, input, limit, options @ ..] if cmd == "replay-tiles" => {
            let started = std::time::Instant::now();
            let mut options = options;
            let mut heap_bytes = None;
            if let [backend, heap, rest @ ..] = options
                && !backend.starts_with("--")
            {
                if !misaka_palw_sdk::lineages::tir::select_standalone_backend(backend)? {
                    return Err("replay-tiles device heap requires metal or metal-gqa".into());
                }
                heap_bytes = Some(heap.parse()?);
                options = rest;
            }
            let (mut host_budget, mut directory) = (None, None);
            let mut config = TileOptions::default();
            let mut remaining = Vec::new();
            while !options.is_empty() {
                if options[0] == "--measure" {
                    if config.measure { return Err("repeated replay-tiles --measure".into()); }
                    config.measure = true;
                    options = &options[1..];
                    continue;
                }
                if options[0] == "--scalar-cpu" {
                    if config.scalar_cpu { return Err("repeated replay-tiles --scalar-cpu".into()); }
                    config.scalar_cpu = true;
                    options = &options[1..];
                    continue;
                }
                let [flag, bytes, rest @ ..] = options else { return Err("missing replay-tiles option value".into()) };
                match flag.as_str() {
                    "--next-input" => remaining.push(bytes.as_str()),
                    "--host-budget-bytes" if host_budget.is_none() => host_budget = Some(bytes.parse()?),
                    "--host-pool-dir" if directory.is_none() => directory = Some(Path::new(bytes)),
                    "--weight-budget-bytes" if config.weight_budget.is_none() => config.weight_budget = Some(bytes.parse()?),
                    "--projection-cache-bytes" if config.projection_cache.is_none() => config.projection_cache = Some(bytes.parse()?),
                    "--job-timeout-ms" if config.deadline.is_none() => {
                        config.deadline = Some(started.checked_add(std::time::Duration::from_millis(bytes.parse()?))
                            .ok_or("QF1 job timeout out of range")?);
                    }
                    _ => return Err("unknown or repeated replay-tiles option".into()),
                }
                options = rest;
            }
            let check = config.deadline.map(|end| {
                let control = misaka_palw_tir_exec::control::ExecutionControl::new(Some(end));
                std::sync::Arc::new(move || control.check()) as misaka_palw_tir_exec::node::memory::AdmissionCheck
            });
            config.host = misaka_palw_sdk::lineages::tir::standalone_memory_limits_with_pool_check(
                host_budget, misaka_palw_tir_exec::fused::metal::metal_enabled(), heap_bytes, directory, check,
            )?;
            tiles(parent, section, Some((input.as_str(), limit.parse()?, remaining)), config)
        }
        [cmd, parent] if cmd == "recover-originals" => {
            let reclaimed = misaka_palw_tir_exec::node::qf1::recover_retained_generations(Path::new(parent))?;
            println!("{}", json!({"reclaimed_generations": reclaimed}));
            Ok(())
        }
        [cmd, dir, attempt, count, root, index, flags @ ..] if cmd == "open-trace" => {
            open_material(Path::new(dir), attempt, count.parse()?, root, index.parse()?,None,flags)
        }
        [cmd, dir, attempt, count, root, ticket, kind, flags @ ..] if cmd == "export-tokens" => {
            use kaspa_consensus_core::palw_qf1::TreeKind;
            let kind = match kind.as_str() {
                "input" => TreeKind::Input,
                "answer" => TreeKind::Answer,
                _ => return Err("expected input or answer".into()),
            };
            let (control, _lease) = disclosure_resources(flags, OPENING_MEMORY)?;
            let material = misaka_palw_tir_exec::node::qf1::RetainedOriginal::open_controlled(
                Path::new(dir), claimed_trace(attempt, count.parse()?, root)?, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(),
                control,
            )?;
            let tokens = material.token_ids(kind)?;
            let mut out = io::BufWriter::new(io::stdout().lock());
            serde_json::to_writer(&mut out, &tokens)?;
            out.write_all(b"\n")?;
            out.flush()?;
            Ok(())
        }
        [cmd, dir, attempt, count, root, ticket, relation, flags @ ..] if cmd == "export-terminal" => {
            use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation;
            let relation = match relation.as_str() {
                "stop" => Qf1TerminalRelation::Stop,
                "end" => Qf1TerminalRelation::End,
                _ => return Err("expected terminal relation stop or end".into()),
            };
            let root = claimed_trace(attempt, count.parse()?, root)?;
            let (control, _lease) = disclosure_resources(flags, OPENING_MEMORY)?;
            let material = misaka_palw_tir_exec::node::qf1::RetainedOriginal::open_controlled(
                Path::new(dir), root, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control,
            )?;
            let disclosure = material.terminal_disclosure(relation)?;
            let mut out = io::stdout().lock();
            out.write_all(&disclosure)?;
            out.flush()?;
            Ok(())
        }
        [cmd, dir, attempt, count, root, ticket, context, limit, position, layer, history, tile, candidate, flags @ ..] if cmd == "check-kv-tile" => {
            let root = claimed_trace(attempt, count.parse()?, root)?;
            let (profile, flags) = readout_profile(flags);
            let (control, _lease) = disclosure_resources(flags, SOURCE_CHECK_MEMORY)?;
            let archive = misaka_palw_tir_exec::node::qf1::RetainedOriginal::open_controlled(
                Path::new(dir), root, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control,
            )?;
            let mut opts = fs::File::options();
            opts.read(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::custom_flags(&mut opts, libc::O_NONBLOCK);
            let mut file = opts.open(candidate)?;
            if !file.metadata()?.is_file() { return Err("expected a 128-byte KV tile file".into()); }
            let mut bytes = [0; 128];
            file.read_exact(&mut bytes)?;
            if file.read(&mut [0])? != 0 { return Err("expected a 128-byte KV tile file".into()); }
            let actual = misaka_palw_sdk::qf1_local::readout_check::kv_tile_for(
                profile, &archive, context.parse()?, limit.parse()?, position.parse()?, layer.parse()?, history, tile.parse()?,
            )?;
            println!("{}", json!({"scope":"local_qf1_kv_append_source","tile_matches":actual == bytes}));
            Ok(())
        }
        [cmd, dir, attempt, count, root, ticket, context, limit, index, flags @ ..] if cmd == "check-readout-chunk" => {
            let root = claimed_trace(attempt, count.parse()?, root)?;
            let index = index.parse()?;
            let (profile, flags) = readout_profile(flags);
            let (control, _lease) = disclosure_resources(flags, SOURCE_CHECK_MEMORY)?;
            let archive = misaka_palw_tir_exec::node::qf1::RetainedOriginal::open_controlled(
                Path::new(dir), root, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control,
            )?;
            let matches = misaka_palw_sdk::qf1_local::readout_check::check_for(profile, &archive, context.parse()?, limit.parse()?, index)?;
            println!("{}", json!({"scope":"local_qf1_readout_chunk","index":index,"compression_matches":matches}));
            Ok(())
        }
        [cmd, dir, attempt, count, root, ticket, limit, flags @ ..] if cmd == "check-terminal" => {
            let root = claimed_trace(attempt, count.parse()?, root)?;
            let (control, _lease) = disclosure_resources(flags, OPENING_MEMORY)?;
            let material = misaka_palw_tir_exec::node::qf1::RetainedOriginal::open_controlled(
                Path::new(dir), root, ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control,
            )?;
            let [stop, end] = material.check_terminal(limit.parse()?)?;
            println!("{}", json!({"scope":"local_qf1_terminal_relations","stop":format!("{stop:?}"),"end":format!("{end:?}")}));
            Ok(())
        }
        [cmd, dir, replay, attempt, count, root, ticket, replay_count, replay_root, replay_ticket, flags @ ..]
            if cmd == "locate-original" =>
        {
            use kaspa_consensus_core::palw_qf1::TreeKind;
            use misaka_palw_tir_exec::node::qf1::RetainedOriginal;
            let (control, _lease) = disclosure_resources(flags, 2 * OPENING_MEMORY)?;
            let claim = RetainedOriginal::open_controlled(Path::new(dir), claimed_trace(attempt, count.parse()?, root)?,
                ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control.clone())?;
            let replay = RetainedOriginal::open_controlled(Path::new(replay), claimed_trace(attempt, replay_count.parse()?, replay_root)?,
                replay_ticket.parse::<kaspa_hashes::Hash>()?.as_bytes(), control)?;
            let mut rows = Vec::new();
            for (tree, name) in [(TreeKind::Input, "input"), (TreeKind::Answer, "answer"),
                (TreeKind::Readout, "readout"), (TreeKind::Trace, "trace")] {
                let i = tree as usize - 1;
                let (claimed, actual) = (claim.roots()[i], replay.roots()[i]);
                if claimed.count() != actual.count() {
                    rows.push(json!({"tree": name, "claimed_count": claimed.count(), "replay_count": actual.count()}));
                } else if let Some((opening, replayed)) = claim.first_difference(&replay, tree)? {
                    rows.push(json!({"tree": name, "index": opening.index, "record": opening.record,
                        "siblings": opening.siblings.into_iter().map(|h|Hash64::from_bytes(h).to_string()).collect::<Vec<_>>(),
                        "replay_record": replayed.record}));
                }
            }
            println!("{}", serde_json::to_string(&rows)?);
            Ok(())
        }
        [cmd, dir, attempt, count, root, ticket, kind, index, flags @ ..] if cmd == "open-original" => {
            open_material(Path::new(dir), attempt, count.parse()?, root, index.parse()?,Some((ticket,kind)),flags)
        }
        [cmd, file, length, limit, flag, path, rest @ ..] if cmd == "plan" && flag == "--runtime-config" => {
            let c = RuntimeConfig::open(Path::new(path))?;
            let options = PlanOptions::parse(rest)?;
            let metal = misaka_palw_sdk::lineages::tir::select_budgeted_standalone_backend(c.backend, Some(c.host), c.device)?;
            if let Some(bytes) = c.device.filter(|_| metal) {
                misaka_palw_sdk::lineages::tir::set_metal_buffer_budget(bytes)?;
            }
            plan(Path::new(file), length.parse()?, limit.parse()?, c.weight, options, Some(&c))
        }
        [cmd, file, ids, limit, cap, flag, path, args @ ..] if (cmd == "trace" || cmd == "replay") && flag == "--runtime-config" => {
            let c = RuntimeConfig::open(Path::new(path))?;
            let mut options = RunOptions::parse(args)?;
            c.configure_run(&mut options)?;
            let metal = misaka_palw_sdk::lineages::tir::select_budgeted_standalone_backend(c.backend, Some(c.host), c.device)?;
            options.metal_bytes = c.device.filter(|_| metal);
            replay(Path::new(file), Path::new(ids), limit.parse()?, cap.parse()?, Some(c.weight), cmd == "trace", options)
        }
        [cmd, file, prompt, limit, budget, backend @ ..] if cmd == "plan" => {
            let split = backend.iter().position(|s| s.starts_with("--")).unwrap_or(backend.len());
            let (backend, args) = backend.split_at(split);
            let options = PlanOptions::parse(args)?;
            match backend {
                [] => (),
                [name] if name == "cpu" => (),
                [name, heap] if name == "metal" || name == "metal-gqa" => {
                    misaka_palw_sdk::lineages::tir::set_metal_buffer_budget(heap.parse()?)?;
                    misaka_palw_sdk::lineages::tir::select_standalone_backend(name)?;
                }
                _ => return Err("plan backend must be cpu, metal <heap-budget-bytes> or metal-gqa <heap-budget-bytes>".into()),
            }
            plan(Path::new(file), prompt.parse()?, limit.parse()?, budget.parse()?, options, None)
        }
        [cmd, file, ids, limit, cap] if cmd == "replay" => {
            replay(Path::new(file), Path::new(ids), limit.parse()?, cap.parse()?, None, false, RunOptions::default())
        }
        [cmd, file, ids, limit, cap, bytes, backend, kv_args @ ..] if cmd == "trace" || cmd == "replay" => {
            misaka_palw_sdk::lineages::tir::select_standalone_backend(backend)?;
            let budget = if bytes == "mapped" { None } else { Some(bytes.parse()?) };
            replay(Path::new(file), Path::new(ids), limit.parse()?, cap.parse()?, budget, cmd == "trace", RunOptions::parse(kv_args)?)
        }
        _ => Err(concat!(
            "usage: ", env!("CARGO_BIN_NAME"), " check-backend <metal|metal-gqa> <heap-budget-bytes> | ",
            "plan <model> <input-length> <decode-limit> --runtime-config <file> [--max-leaves <registered-cap>] [--authenticate] [--check-scratch] [--storage <dir>] [--verify-answer-length <positions>] | ",
            "(trace|replay) <model> <input-ids.json> <decode-limit> <leaf-budget> --runtime-config <file> [job options] | ",
            "pack <inventory.json> <new.palwtir> [--output-budget-bytes N] [--keep-free-bytes N] | ",
            "plan <model.palwtir> <input-length> <decode-limit> <weight-budget-bytes> [cpu|(metal|metal-gqa) <heap-budget-bytes>] [--projection-cache-bytes <bytes>] [--prefill-batch <positions>] [--wgpu-projection-tile-bytes <weight-tile-bytes>] [--check-scratch] [--storage <archive-parent>] [--verify-answer-length <positions>] | ",
            "replay <model.palwtir> <input-ids.json> <decode-limit> <leaf-budget> [<mapped|weight-budget-bytes> <cpu|metal|metal-gqa> [<kv-host-bytes> <kv-disk-bytes>] [--wgpu-projection-helper <path> <weight-tile-bytes>] [--require-gpu|--scalar-cpu] [--job-timeout-ms <milliseconds>] [--timeout-ms <milliseconds>] [--progress-ms <interval>] [--host-budget-bytes <bytes> [--host-pool-dir <directory> [--host-pool-admission <new|ongoing|panel|court> <ongoing-bytes> <panel-bytes> <court-bytes>]]] [--projection-cache-bytes <bytes>] [--prefill-batch <positions>] [--metal-buffer-bytes <bytes>] [--metal-shared-weights]] | ",
            "trace <model.palwtir> <input-ids.json|generation-dir> <decode-limit> <leaf-budget> <mapped|weight-budget-bytes> <cpu|metal|metal-gqa> [<kv-host-bytes> <kv-disk-bytes>] [--retain <parent-dir> <bytes>] [--body-spool-bytes <bytes>] [--wgpu-projection-helper <path> <weight-tile-bytes>] [--require-gpu|--scalar-cpu] [--job-timeout-ms <milliseconds>] [--timeout-ms <milliseconds>] [--progress-ms <interval>] [--host-budget-bytes <bytes> [--host-pool-dir <directory> [--host-pool-admission <new|ongoing|panel|court> <ongoing-bytes> <panel-bytes> <court-bytes>]]] [--projection-cache-bytes <bytes>] [--metal-buffer-bytes <bytes>] [--metal-shared-weights] [--prefill-batch <positions>] [--trace-context <job-hex> <attempt-hex> <context-digest-hex> [--fixed-target <33-byte-be-hex> [--exec-binding <descriptor> <inventory> <class> <tokenizer> <input-root>]]] [--verify-original <answer-count> <ticket-hex> [--verify-trace-count <count>] [--retained-input-root <trace-root-hex>]] [--worker-original-body|--worker-evaluation-body|--worker-retained-original] | ",
            "recover-originals <parent-dir> | ",
            "open-trace <generation-dir> <attempt-hex> <count> <trace-root-hex> <index> [additional-indices...] [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "export-tokens <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <input|answer> [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "export-terminal <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <stop|end> [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "check-kv-tile <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <context-hex> <decode-limit> <position> <layer> <key|value> <tile-index> <128-byte-file> [--portable-tiles] [--timeout-ms <ms>] [--runtime-config <file>] | ",
            "check-readout-chunk <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <context-hex> <decode-limit> <chunk-index> [--portable-tiles] [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "check-terminal <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <decode-limit> [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "locate-original <generation-dir> <replay-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <replay-count> <replay-root-hex> <replay-ticket-hex> [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "open-original <generation-dir> <attempt-hex> <trace-count> <trace-root-hex> <ticket-hex> <input|answer|readout|trace> <index> [additional-indices...] [--timeout-ms <milliseconds>] [--runtime-config <file>] | ",
            "pack-tiles <parent> <new-section> [--weight-budget-bytes N] [--host-budget-bytes N [--host-pool-dir DIR]] | replay-tiles <parent> <section> <input-ids.json> <decode-limit> [<metal|metal-gqa> <heap-budget-bytes>] [--weight-budget-bytes N [--projection-cache-bytes N]] [--host-budget-bytes N [--host-pool-dir DIR]] [--job-timeout-ms N] [--measure] [--scalar-cpu] [--next-input <input-ids.json> ...] | ",
            "full-tiles|export-tiles <parent> <section> [--weight-budget-bytes N] [--host-budget-bytes N [--host-pool-dir DIR]] (export writes the full binary to stdout)"
        )
        .into()),
    }
}
