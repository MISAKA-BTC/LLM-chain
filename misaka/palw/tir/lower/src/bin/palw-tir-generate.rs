//! `palw-tir-generate` — greedy generation with a `PALWTIR1` artifact (a lowered artifact or a
//! declared class) on the typed backend (`misaka-palw-tir-exec`): each prompt's ids are fed one
//! position at a time, then the argmax of the logits (ties to the lowest id, the decode rule's
//! `base0_decode_token_select_v1`) is fed back until `--new-tokens` ids or the EOS id.
//!
//! Prompts are JSON `{"records": [{"input_ids": [...], ...}, ...]}` (e.g. an HF reference file
//! written by `hf_greedy.py`); with `--compare`, each record's `generated` is the expected output.
//! Prints each prompt's ids, and the prefill and decode throughput of this host.

#![allow(warnings)]
use clap::Parser;
use misaka_palw_tir_artifact::PalwTirContainerV1;
use misaka_palw_tir_exec::{NoSink, ParamData, TirExecutor, TirParams, TirPlan};
use misaka_palw_tir_lower::lower::IntTensor;
use std::borrow::Cow;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(name = "palw-tir-generate", about = "Greedy generation with a PALWTIR1 artifact on the typed backend")]
struct Args {
    /// A `PALWTIR1` container (`palw-tir-fidelity --artifact-out` or `palw-class declare-layout --out`).
    artifact: PathBuf,
    /// Bound managed weight storage using the node pager (requires feature node-runtime).
    #[arg(long)]
    weight_budget_bytes: Option<std::num::NonZeroU64>,
    /// Keep row-addressable tensors below this size resident. Zero pages all eligible rows.
    #[arg(long, requires = "weight_budget_bytes")]
    pin_below_bytes: Option<u64>,
    /// Run eligible kernels on Metal with this device buffer budget in bytes.
    #[arg(long)]
    metal_buffer_bytes: Option<std::num::NonZeroU64>,
    /// Prompt records (JSON `{"records": [{"input_ids": [...]}, ...]}`).
    #[arg(long)]
    prompts: Option<PathBuf>,
    /// Write one final-layer carry row per greedy decision, in record/decision/lane order (i32 LE).
    #[arg(long, requires = "prompts", conflicts_with = "sequences")]
    readout_out: Option<PathBuf>,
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

fn run(a: &Args) -> Result<serde_json::Value, String> {
    use misaka_palw_tir_exec::fused::metal;
    if let Some(bytes) = a.metal_buffer_bytes {
        metal::set_metal_buffer_budget(bytes.get())?;
        metal::set_metal_backend(true)?;
        metal::set_metal_scores_enabled(true);
    }
    let mut report = run_artifact(a)?;
    if let Some(bytes) = a.metal_buffer_bytes {
        let (answered, fallbacks) = metal::metal_counts();
        let stats = metal::metal_buffer_stats();
        report["metal"] = serde_json::json!({
            "buffer_budget_bytes": bytes.get(), "answered_calls": answered, "cpu_handoffs": fallbacks,
            "timed_commands": stats.timed_commands, "gpu_time_ns": stats.gpu_time_ns,
            "peak_reserved_bytes": stats.peak_reserved_bytes, "peak_allocated_bytes": stats.peak_allocated_bytes,
            "weight_copy_bytes": stats.gemv_weight_copy_bytes, "batched_projections": metal::metal_batched_projections()
        });
    }
    Ok(report)
}

fn run_artifact(a: &Args) -> Result<serde_json::Value, String> {
    let t0 = Instant::now();
    if let Some(budget) = a.weight_budget_bytes {
        #[cfg(feature = "node-runtime")]
        {
            use misaka_palw_tir_exec::node::{TirArtifactV1, TirResidencyPolicyV1};
            let mut tiers = misaka_palw_tir_exec::tiers::TirTierRulesV1::default();
            if let Some(bytes) = a.pin_below_bytes {
                tiers.pin_below_bytes = bytes;
            }
            let model = TirArtifactV1::open_with_rules(&a.artifact, TirResidencyPolicyV1::StreamedBytes(budget.get()), tiers)?;
            let mut result =
                run_loaded(a, model.plan(), model.params(), model.header(), t0, || model.check_weights_unmodified())?;
            let stats = model.residency_stats().ok_or("requested streamed weights were not activated")?;
            result["weights"] = serde_json::json!({
                "budget_bytes": budget.get(), "pinned_bytes": stats.pinned_bytes, "floor_bytes": stats.floor_bytes,
                "projection_read_bytes": stats.projection_read_bytes, "routed_read_bytes": stats.routed_bytes_read,
                "pin_below_bytes": tiers.pin_below_bytes, "routed_hits": stats.hits, "routed_misses": stats.misses,
                "routed_evictions": stats.evictions, "routed_capacity_bytes": stats.routed_capacity_bytes,
                "resident_routed_bytes": stats.resident_routed_bytes, "whole_reads": stats.whole_reads
            });
            return Ok(result);
        }
        #[cfg(not(feature = "node-runtime"))]
        return Err(format!("--weight-budget-bytes {budget} requires the node-runtime build feature"));
    }
    let c = PalwTirContainerV1::open(&a.artifact).map_err(|e| e.to_string())?;
    let program = c.program.clone();
    let plan = TirPlan::compile(&program).map_err(|e| e.to_string())?;
    let mut tensors: Vec<(u16, Option<u16>, IntTensor)> = Vec::new();
    for e in &c.header.tensors {
        let d = &program.params[e.param as usize];
        let bytes = c.read_tensor_bytes(e.param, e.layer).map_err(|x| x.to_string())?;
        let t = IntTensor::from_le_bytes(d.dtype, d.shape.iter().map(|x| *x as usize).collect(), &bytes).map_err(|x| x.to_string())?;
        tensors.push((e.param, e.layer, t));
    }
    let mut xp = TirParams::new(&plan);
    for (j, layer, t) in &tensors {
        use misaka_palw_tir_lower::lower::IntData;
        let data = match &t.data {
            IntData::I8(v) => ParamData::I8(Cow::Borrowed(v)),
            IntData::I16(v) => ParamData::I16(Cow::Borrowed(v)),
            IntData::I32(v) => ParamData::I32(Cow::Borrowed(v)),
            IntData::I64(v) => ParamData::I64(Cow::Borrowed(v)),
            IntData::Idx(v) => ParamData::Idx(Cow::Borrowed(v)),
        };
        xp.insert(&plan, *j, *layer, data).map_err(|e| e.to_string())?;
    }
    eprintln!("[{:>6.1}s] loaded {} tensors", t0.elapsed().as_secs_f64(), tensors.len());
    run_loaded(a, &plan, &xp, &c.header, t0, || Ok(()))
}

struct ReadoutFile<'a> {
    source: misaka_palw_tir_exec::readout::DecoderReadout,
    file: tempfile::NamedTempFile,
    dest: &'a Path,
    row: Vec<u8>,
    rows: u64,
}

fn output_location(path: &Path) -> Result<PathBuf, String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Ok(dir.canonicalize().map_err(|e| e.to_string())?.join(path.file_name().ok_or("missing filename")?))
}

impl<'a> ReadoutFile<'a> {
    fn open(dest: &'a Path, plan: &TirPlan, args: &Args, prompts: &Path) -> Result<Self, String> {
        let output = output_location(dest)?;
        for other in [Some(args.artifact.as_path()), Some(prompts), args.out.as_deref()].into_iter().flatten() {
            if output_location(other)? == output || other.canonicalize().is_ok_and(|p| p == output) {
                return Err("Readout must have a separate output path".into());
            }
        }
        let source = misaka_palw_tir_exec::readout::DecoderReadout::resolve(plan).map_err(|e| e.to_string())?;
        let file = tempfile::NamedTempFile::new_in(output.parent().ok_or("missing output directory")?).map_err(|e| e.to_string())?;
        Ok(Self { source, file, dest, row: Vec::new(), rows: 0 })
    }

    fn step(&mut self, exec: &mut TirExecutor<'_>, token: u32) -> Result<(), String> {
        self.source.step(exec, token, &mut self.row).map_err(|e| e.to_string())?;
        self.file.write_all(&self.row).map_err(|e| e.to_string())?;
        self.rows += 1;
        Ok(())
    }

    fn finish(self, plan: &TirPlan, tokenizer_id: &[u8; 64]) -> Result<serde_json::Value, String> {
        self.file.persist(self.dest).map_err(|e| e.to_string())?;
        let src = self.source;
        Ok(serde_json::json!({
            "profile": "final-layer-carry0-per-decision-i32le-v1",
            "program_blake2b512": misaka_palw_tir_lower::artifact::program_digest(&plan.program),
            "tokenizer_id": tokenizer_id.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            "block": src.block, "layer": src.layer, "node": src.node, "slot": src.slot,
            "width": src.width, "rows": self.rows
        }))
    }
}

fn run_loaded(
    a: &Args,
    plan: &TirPlan,
    xp: &TirParams<'_>,
    header: &misaka_palw_tir_artifact::PalwTirContainerHeaderV1,
    t0: Instant,
    check_weights: impl FnOnce() -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    let vocab = plan.program.token_bound;
    if a.eos.is_some_and(|id| id >= vocab) {
        return Err("EOS outside vocabulary".into());
    }
    if let (Some(sp), Some(lp)) = (&a.sequences, &a.logits_out) {
        let meta: serde_json::Value = serde_json::from_str(&header.meta).unwrap_or(serde_json::Value::Null);
        let scale = meta["logits_scale"].as_f64();
        if !a.integer_logits && scale.is_none() {
            return Err("the artifact's provenance carries no logits_scale".into());
        }
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(sp).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let seqs = v["sequences"].as_array().ok_or("sequences: no `sequences`")?;
        let parent = lp.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        let mut output = BufWriter::new(file.as_file_mut());
        let (mut n, t1) = (0usize, Instant::now());
        for s in seqs {
            let mut exec = TirExecutor::new(plan, xp).map_err(|e| e.to_string())?;
            exec.set_fused(a.metal_buffer_bytes.is_some());
            for t in token_ids(s, vocab)? {
                exec.step(t, &mut NoSink).map_err(|e| e.to_string())?;
                let (_, l) = exec.logits();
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
        }
        output.flush().map_err(|e| e.to_string())?;
        drop(output);
        check_weights()?;
        file.persist(lp).map_err(|e| e.to_string())?;
        eprintln!(
            "[{:>6.1}s] {n} positions teacher-forced ({:.2}/s) -> {}",
            t0.elapsed().as_secs_f64(),
            n as f64 / t1.elapsed().as_secs_f64(),
            lp.display()
        );
        return Ok(
            serde_json::json!({ "positions": n, "logits_scale": scale, "encoding": if a.integer_logits { "i64le" } else { "f32le" } }),
        );
    }
    let prompts = a.prompts.as_ref().ok_or("--prompts (or --sequences with --logits-out)")?;
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(prompts).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let recs = v["records"].as_array().ok_or("prompts: no `records`")?;
    let (mut prefill_n, mut prefill_s, mut decode_n, mut decode_s) = (0usize, 0f64, 0usize, 0f64);
    let mut out = Vec::new();
    let (mut same, mut total) = (0usize, 0usize);
    let mut readout = a.readout_out.as_ref().map(|path| ReadoutFile::open(path, plan, a, prompts)).transpose()?;
    for r in recs {
        let ids = token_ids(&r["input_ids"], vocab)?;
        if ids.is_empty() {
            return Err("empty generation prompt".into());
        }
        let mut exec = TirExecutor::new(plan, xp).map_err(|e| e.to_string())?;
        exec.set_fused(a.metal_buffer_bytes.is_some());
        let tp = Instant::now();
        let mut step = |exec: &mut TirExecutor<'_>, token, decision| -> Result<(), String> {
            if decision && let Some(writer) = &mut readout {
                return writer.step(exec, token);
            }
            exec.step(token, &mut NoSink).map_err(|e| e.to_string())
        };
        for (i, &t) in ids.iter().enumerate() {
            step(&mut exec, t, i + 1 == ids.len() && a.new_tokens > 0)?;
        }
        prefill_n += ids.len();
        prefill_s += tp.elapsed().as_secs_f64();
        let td = Instant::now();
        let mut out_ids = Vec::new();
        while out_ids.len() < a.new_tokens {
            let (_, l) = exec.logits();
            let mut id = 0;
            for i in 1..l.len() {
                if l.get(i) > l.get(id) {
                    id = i;
                }
            }
            let id = id as u32;
            out_ids.push(id);
            if out_ids.len() >= a.new_tokens || Some(id) == a.eos {
                break;
            }
            step(&mut exec, id, true)?;
            decode_n += 1;
        }
        decode_s += td.elapsed().as_secs_f64();
        let mut line = format!("{} prompt ids -> {out_ids:?}", ids.len());
        let mut rec = serde_json::json!({ "input_ids": ids, "generated": out_ids });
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
        out.push(rec);
    }
    check_weights()?;
    let pf = prefill_n as f64 / prefill_s.max(1e-9);
    let dc = decode_n as f64 / decode_s.max(1e-9);
    eprintln!("prefill {prefill_n} positions at {pf:.2}/s, decode {decode_n} at {dc:.2}/s");
    let mut report = serde_json::json!({
        "artifact": a.artifact.display().to_string(),
        "records": out,
        "identical": same,
        "total": total,
        "prefill_positions_per_s": pf,
        "decode_positions_per_s": dc,
    });
    if let Some(writer) = readout {
        report["readout"] = writer.finish(plan, &header.tokenizer_id)?;
    }
    Ok(report)
}

fn main() {
    let a = Args::parse();
    match run(&a) {
        Ok(v) => {
            if let Some(p) = &a.out
                && let Err(e) = std::fs::write(p, serde_json::to_vec_pretty(&v).unwrap_or_default())
            {
                eprintln!("palw-tir-generate: {}: {e}", p.display());
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("palw-tir-generate: {e}");
            std::process::exit(1);
        }
    }
}
