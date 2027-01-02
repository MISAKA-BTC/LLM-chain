//! Two complete, independently initialized jobs on one authenticated, open model.
use super::*;
use misaka_palw_tir_exec::{
    fused::metal,
    node::qf1::{OriginalExpectation, RunControl, TraceRequest},
};
use std::time::Instant;

#[test]
#[ignore = "requires the full QF1 fixture and an explicitly selected local benchmark configuration"]
fn compare_first_and_warm_qf1_jobs() -> Result<()> {
    let model = std::env::var_os("MISAKA_PRIVATE_QF1_FULL").ok_or("missing model")?;
    let config = std::env::var("PGM1_BENCH_CONFIG")?;
    let duty = std::env::var("PGM1_BENCH_DUTY")?;
    let cfg = RuntimeConfig::open(Path::new(&config))?;
    let verifier = match duty.as_str() {
        "producer" => false,
        "panel" => true,
        _ => return Err("expected producer or panel".into()),
    };
    if cfg.projection.is_some() {
        return Err("this benchmark covers CPU and native Metal".into());
    }
    let gpu = misaka_palw_sdk::lineages::tir::select_budgeted_standalone_backend(cfg.backend, Some(cfg.host), cfg.device)?;
    let mut opts = RunOptions { worker_original_body: verifier, worker_retained_original: !verifier, ..Default::default() };
    cfg.configure_run(&mut opts)?;
    let pool = misaka_palw_sdk::lineages::tir::standalone_memory_limits_with_admission(
        Some(cfg.host),
        gpu,
        cfg.device,
        opts.host_pool,
        None,
        opts.host_admission,
    )?
    .unwrap();
    metal::set_metal_shared_weight_staging(cfg.metal_shared_weights);
    let short: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../docs/evidence/palw/pgm1-qf1-runtime/three-decisions.json"))?;
    let longer: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../docs/evidence/palw/pgm1-qf1-runtime/33-token-original.json"))?;
    let workload = std::env::var("PGM1_BENCH_WORKLOAD").or_else(|e| match e {
        std::env::VarError::NotPresent => Ok("three-decisions".to_owned()),
        e => Err(e),
    })?;
    let (reference, cap, retained_bytes) = match workload.as_str() {
        "three-decisions" => (&short, &short["leaf_budget"], &short["retained_original_budget_bytes"]),
        "33-token-original" => (&longer, &longer["leaf_cap"], &longer["original"]["retained_files"]["logical_bytes"]),
        _ => return Err("expected PGM1_BENCH_WORKLOAD three-decisions or 33-token-original".into()),
    };
    let input: Vec<u32> = serde_json::from_value(reference["input_ids"].clone())?;
    let limit = reference["generation_limit"].as_u64().unwrap() as u32;
    let cap = cap.as_u64().unwrap();
    let ticket = reference["ticket_hex"].as_str().unwrap().parse::<kaspa_hashes::Hash>()?.as_bytes();
    let threshold = kaspa_consensus_core::palw_an1_input_binding_and_panel_court_v1::An1TargetThreshold257V1::MaxTwoPow256;
    let archive = tempfile::tempdir()?;
    let before_open = process_storage_io();
    let open_start = Instant::now();
    let batch = effective_prefill_batch(cfg.batch.get(), u32::try_from(input.len())?);
    let policy = standalone_weight_policy(Some(cfg.weight), cfg.cache, batch, Some(cfg.host))?;
    let artifact = TirArtifactV1::open_with_residency(Path::new(&model), policy)?;
    let mut local = bind(&artifact)?.with_gpu_required(gpu).with_prefill_batch(cfg.batch);
    if let Some((dir, capacity)) = opts.retained_pool {
        local = local.with_retained_pool(dir, capacity);
    }
    if let Some((dir, capacity)) = opts.scratch_pool {
        local = local.with_scratch_pool(dir, capacity);
    }
    if let Some((host, disk)) = cfg.kv {
        local = local.with_kv_spill(host, disk)?;
    }
    if !verifier {
        local = local.with_retained_trace(archive.path(), retained_bytes.as_u64().unwrap())?;
    }
    let identity = local.identity();
    assert_eq!(json!(identity.descriptor.to_string()), short["instance"]);
    assert_eq!(json!(identity.inventory.to_string()), reference["artifact_root"]);
    let job = blake2b_512_keyed(b"MISAKA/private/QF1/replay-job/v1", identity.class.as_byte_slice());
    let context = blake2b_512_keyed(b"MISAKA/private/QF1/local-trace/v1", job.as_byte_slice());
    let open_us = open_start.elapsed().as_micros();
    let open_io = storage_delta(before_open, process_storage_io());
    for pass in ["first", "warm"] {
        let thermal = metal::host_thermal_state();
        let io = process_storage_io();
        let device = metal::metal_buffer_stats();
        let weights_before = artifact.residency_stats();
        let start = Instant::now();
        let run = local.for_job(RunControl::new(None));
        let trace = if verifier {
            let answer_len = u32::try_from(reference["output_ids"].as_array().unwrap().len())?;
            let request = TraceRequest { context_digest: context, answer_len, open: Some(1) };
            let expected = OriginalExpectation { ticket, trace_count: reference["trace_count"].as_u64() };
            run.replay_trace_with_original(&input, limit, cap, job, [0; 32], request, Some(expected))?
        } else {
            run.produce_trace(&input, limit, cap, job, [0; 32], context, Some(1))?
        };
        let elapsed = start.elapsed();
        let after = metal::metal_buffer_stats();
        let answer = &trace.answer;
        assert_eq!(json!(&answer.tokens), reference["output_ids"]);
        assert_eq!(json!(format!("{:?}", answer.stop)), reference["stop"]);
        assert_eq!(json!(Hash64::from_bytes(answer.z).to_string()), reference["readout_z"]);
        assert_eq!(json!(trace.roots.map(|r| Hash64::from_bytes(r.digest).to_string())), reference["roots"]);
        assert_eq!(json!(trace.roots[3].count()), reference["trace_count"]);
        assert_eq!(trace.ticket, ticket);
        assert!(threshold.admits_ticket_be(&trace.ticket));
        let opening = trace.opening.as_ref().unwrap();
        assert!(trace.roots[3].verify_opening(opening.index, &opening.record, &opening.siblings));
        assert_eq!(trace.retained_generation.is_some(), !verifier);
        assert_eq!(answer.gpu_kernels > 0, gpu);
        assert!(answer.cpu_retry.is_none());
        let timing = answer.timings;
        let placement = weights_before.zip(artifact.residency_stats()).map(|(before, after)| json!({
            "projection_bytes":after.projection_bytes, "projection_cache_bytes":after.projection_cache_bytes,
            "projection_tile_bytes":after.projection_tile_bytes,
            "projection_read_bytes":after.projection_read_bytes - before.projection_read_bytes,
            "projection_served_from_cache_bytes":after.projection_served_from_cache_bytes - before.projection_served_from_cache_bytes,
        }));
        let mut row = json!({
            "workload":workload, "input_tokens":input.len(), "generation_limit":limit,
            "replay_prefill_batch":batch, "memory_mode":weight_memory_mode(policy),
            "duty":duty, "pass":pass, "backend":cfg.backend, "artifact_open_us":open_us, "open_io":open_io,
            "execution_us":elapsed.as_micros(), "ttft_us":timing.time_to_first_token.as_micros(),
            "prefill_positions":timing.prefill_positions, "prefill_us":timing.prefill.as_micros(),
            "decode_tokens_after_first":answer.tokens.len()-1, "decode_after_first_us":timing.decode_after_first.map(|d|d.as_micros()),
            "seal_us":trace.timings.merkle_seal.as_micros(), "publish_us":trace.timings.publish.map(|d|d.as_micros()),
            "body_spool_read":trace.timings.spool_read.map(spool_read_io),
            "body_replay_us":trace.timings.body_replay.map(|d|d.as_micros()), "execution_io":storage_delta(io, process_storage_io()),
            "gpu_kernels":answer.gpu_kernels, "host_peak_reserved_bytes":pool.usage().peak_reserved_bytes,
            "device_peak_reserved_bytes":after.peak_reserved_bytes, "host_to_device_copy_bytes":after.host_to_shared_copy_bytes-device.host_to_shared_copy_bytes,
            "device_to_host_copy_bytes":after.shared_to_host_copy_bytes-device.shared_to_host_copy_bytes,
            "thermal_before":thermal, "thermal_after":metal::host_thermal_state(), "threads":rayon::current_num_threads(),
            "process_memory":process_memory::sample(), "metal_environment":gpu.then(metal_environment),
            "host_budget_bytes":cfg.host.get(), "weight_budget_bytes":cfg.weight, "device_budget_bytes":cfg.device,
            "retained_files_allocated_bytes":trace.retained_files.map(|f|f.allocated_bytes),
            "target":threshold.to_decimal_string(), "ticket":reference["ticket_hex"], "mining_eligible":false
        });
        row["artifact_root"] = json!(identity.inventory.to_string());
        row["descriptor"] = json!(identity.descriptor.to_string());
        row["output_ids"] = json!(answer.tokens);
        row["stop"] = json!(format!("{:?}", answer.stop));
        row["weight_placement"] = json!(placement);
        row["debug_assertions"] = json!(cfg!(debug_assertions));
        println!("PGM1_BENCH {row}");
    }
    Ok(())
}
