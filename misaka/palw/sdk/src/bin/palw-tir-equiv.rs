//! **`palw-tir-equiv` — drill D-F1, offline** (RFC-0002 Phase F, `phase-f-integration.md` §4): a
//! legacy dense row and its PALW-TIR program, same weights, same logits, same rows.
//!
//! ```text
//! palw-tir-equiv --network <id> [--model-id <row>]
//!                (--artifact <file.palwart> [--respan] | --derive [--derive-seed N])
//!                [--tir <file.palwtir>] [--prompts N] [--seed N] [--max-prefill N] [--json]
//!                [--require-registration] [--registered-class-id <hash> --registered-artifact-root <hash>]
//!                [--registered-artifact-digest <hash>]
//! ```
//!
//! The row defaults to testnet-12's dense `Qwen/Qwen2.5-1.5B/graph-v7@8192`. The legacy side runs
//! the A16 engine over the plan compiled from the row's registered profile; the IR side runs the
//! A16 mirror program (which commits every one of the row's node rows) on the typed backend, over
//! the F3 conversion of the same artifact — in memory, or read from `--tir` (a `PALWTIR1` file
//! written by `palw-a16-to-tir`, whose program must be this row's mirror). For the canonical job
//! (the backend's prompt for the zero anchor at the row's canonical length) and `--prompts` random
//! prompts (32 by default), every logits row and every legacy node row must be equal, byte for
//! byte, at every position.
//!
//! `--artifact` names the legacy artifact. Its rotary table is a function of the shape, so an
//! artifact converted at a narrower width can be widened to the row's with `--respan` (the table
//! regenerated, nothing else touched); the tool says whether the artifact then pairs with the
//! root the network registered for the row at genesis. An inventory root by itself does
//! not bind the tokenizer. `--derive` uses the deterministic artifact at the row's exact shape instead (no file:
//! the same function, synthetic weights). `--max-prefill` caps prompt lengths for a quick run.
//!
//! For the current T12 CoreV1 draw, use `--core-v1-anchor <hash> --core-v1-daa <score>`
//! with the exact registered 8K artifact. This is an offline arithmetic comparison.
//!
//! Strict mode checks the class and registration root against genesis or an
//! independently verified pair. It also checks the decoded A16 artifact digest
//! (including the tokenizer commitment) against the T12 8K manifest for that
//! row, or a required external digest for other rows. An external digest cannot
//! override the manifest. Any registration flag enables strict mode. A supplied TIR file must also
//! match the source tokenizer and every converted tensor. No TIR registration,
//! admission or chain membership of external pins is established here.
//!
//! Exit status: 0 equal everywhere, 2 a difference, 1 usage, identity or I/O error.

#![allow(warnings)]
use kaspa_consensus_core::Hash64;
use kaspa_consensus_core::config::class_manifest_const_v1::{QWEN25_A16_8K_MANIFEST_V1, artifact_digest_of};
use kaspa_consensus_core::config::params::Params;
use kaspa_consensus_core::network::NetworkId;
use kaspa_consensus_core::palw_attempt_rules_v1::{
    PalwAttemptRulesV1, palw_attempt_canonical_v1, palw_attempt_job_for_anchor_v1, palw_attempt_output_root_v1,
    palw_attempt_rules_of_params_v1,
};
use kaspa_consensus_core::palw_attempt_v2::palw_attempt_job_v1;
use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
use kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2;
use kaspa_consensus_core::palw_v2::PalwJobContextV2;
use misaka_palw_base0::artifact::{Base0ArtifactV1, decode_artifact_file_mapped_v1};
use misaka_palw_base0::classes::{A16_GRAPH_V7_8K_MODEL_ID, ArtifactSourceV1, CanonicalClassV1, canonical_classes_v1};
use misaka_palw_base0::engine_a16::derived_a16_store;
use misaka_palw_base0::mmap::ReadOnlyMap;
use misaka_palw_base0::qwen25_a16_backend::A16_PREFILL_RUN_POSITIONS;
use misaka_palw_base0::rope::RopeTableV1;
use misaka_palw_base0::tir_a16::{A16MirrorRowsV1, a16_mirror_program_with_rows, a16_tir_tensor_bytes};
use misaka_palw_sdk::tir_equiv::{
    EquivJobV1, EquivReportV1, equiv_jobs_v1, run_core_v1_prefill_equiv_with_position_progress, run_equiv_v1,
};
use misaka_palw_tir::program::{HISTORY_BOUND_V1_SMALL, StateKind, TirProgramV1};
use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::sync::Arc;

const USAGE: &str = "usage: palw-tir-equiv --network <id> [--model-id <row>] (--artifact <file.palwart> [--respan] | --derive [--derive-seed N]) [--tir <file.palwtir>] [--prompts N] [--seed N] [--max-prefill N] [--core-v1-anchor <hash> --core-v1-daa <score> [--position-progress <N>]] [--require-registration] [--registered-class-id <hash> --registered-artifact-root <hash>] [--registered-artifact-digest <hash>] [--json] [--genesis-opening --genesis-tokenizer <tokenizer.json>]";

fn die(message: String) -> ! {
    eprintln!("palw-tir-equiv: {message}");
    std::process::exit(1)
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(|s| s.as_str())
}

fn number<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    match flag(args, name) {
        None => default,
        Some(v) => v.parse().unwrap_or_else(|_| die(format!("{name} {v}: not a number"))),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Registration {
    ArithmeticOnly,
    Genesis,
    Pinned { class: Hash64, root: Hash64 },
}

const DIGEST: &str = "--registered-artifact-digest";

fn registration_pin(value: &str) -> Result<Hash64, &'static str> {
    value.parse::<Hash64>().ok().filter(|h| *h != Hash64::default() && h.to_string() == value)
        .ok_or("registration pins must be nonzero canonical 128-digit lowercase hex")
}

fn check_artifact_digest(actual: Hash64, manifest: Option<Hash64>, external: Option<Hash64>) -> Result<&'static str, &'static str> {
    if manifest.is_some_and(|expected| actual != expected) {
        return Err("A16 artifact digest differs from the T12 8K manifest");
    }
    if external.is_some_and(|expected| actual != expected) {
        return Err("A16 artifact digest differs from the external pin");
    }
    match (manifest, external) {
        (Some(_), Some(_)) => Ok("t12_8k_manifest_and_external_pin"),
        (Some(_), None) => Ok("t12_8k_manifest"),
        (None, Some(_)) => Ok("external_pin"),
        (None, None) => Err("this registration requires an independently verified --registered-artifact-digest"),
    }
}

impl Registration {
    fn parse(args: &[String]) -> Result<Self, &'static str> {
        const STRICT: &str = "--require-registration";
        const CLASS: &str = "--registered-class-id";
        const ROOT: &str = "--registered-artifact-root";
        let switches = [STRICT, "--json", "--derive", "--respan", "--genesis-opening"];
        let opening = args.iter().any(|s| s == "--genesis-opening");
        if opening != args.iter().any(|s| s == "--genesis-tokenizer")
            || opening && ![STRICT, "--json", "--tir"].iter().all(|flag| args.iter().any(|s| s == flag))
        {
            return Err("genesis opening requires --require-registration, --genesis-tokenizer, --tir and --json");
        }
        let valued = [
            CLASS, ROOT, DIGEST, "--genesis-tokenizer", "--network", "--model-id", "--artifact", "--tir", "--prompts", "--seed",
            "--max-prefill", "--core-v1-anchor", "--core-v1-daa", "--position-progress", "--derive-seed",
        ];
        // Reject misspelled switches before deciding whether strict mode was
        // requested. Otherwise an invalid registration switch can silently
        // select the arithmetic-only path.
        if args.iter().any(|s| s.starts_with('-') && !switches.contains(&s.as_str()) && !valued.contains(&s.as_str())) {
            return Err("unknown option; pass values as separate arguments");
        }
        if !args.iter().any(|s| [STRICT, CLASS, ROOT, DIGEST].contains(&s.as_str())) {
            return Ok(Self::ArithmeticOnly);
        }
        let mut seen = std::collections::HashSet::new();
        let mut it = args.iter().map(String::as_str);
        while let Some(key) = it.next() {
            if !seen.insert(key) { return Err("duplicate option in registration check"); }
            if switches.contains(&key) { continue; }
            if !valued.contains(&key) { return Err("unexpected argument in registration check"); }
            let value = it.next().filter(|s| !s.is_empty() && !s.starts_with('-')).ok_or("missing option value in registration check")?;
            if key == DIGEST { registration_pin(value)?; }
        }
        let count = |key: &str| args.iter().filter(|s| s.as_str() == key).count();
        if count("--artifact") != 1 || ["--derive", "--derive-seed", "--respan"].iter().any(|key| count(key) != 0) {
            return Err("registration checks require the original unmodified --artifact");
        }
        let pin = |key: &str| registration_pin(flag(args, key).ok_or("missing registration pin")?);
        match (count(CLASS), count(ROOT)) {
            (0, 0) => Ok(Self::Genesis),
            (1, 1) => Ok(Self::Pinned { class: pin(CLASS)?, root: pin(ROOT)? }),
            _ => Err("supply --registered-class-id and --registered-artifact-root exactly once together"),
        }
    }

    fn check(self, class: Hash64, root: Hash64, genesis: Option<Hash64>) -> Result<Option<&'static str>, &'static str> {
        if self == Self::ArithmeticOnly {
            return Ok(None);
        }
        if genesis.is_some_and(|registered| registered != root) {
            return Err("A16 artifact root differs from this class's genesis registration");
        }
        if let Self::Pinned { class: expected_class, root: expected_root } = self {
            if class != expected_class || root != expected_root {
                return Err("A16 class or artifact root differs from the supplied registration");
            }
            return Ok(Some(if genesis.is_some() { "genesis_and_external_pin" } else { "external_pin" }));
        }
        if genesis.is_none() {
            return Err("no genesis registration; provide the verified class and artifact root together");
        }
        Ok(Some("genesis"))
    }
}

fn core_v1_draw(params: &Params, row: &CanonicalClassV1, anchor: Hash64, daa: u64) -> Option<(PalwJobContextV2, EquivJobV1)> {
    let canonical = palw_attempt_canonical_v1(&row.profile, false)?;
    if canonical != (1023, 2)
        || canonical != row.canonical_job
        || row.profile.n_ctx != 8192
        || palw_attempt_rules_of_params_v1(params) != PalwAttemptRulesV1::CoreV1
        || !params.palw_prefill_draw_active_at(daa)
    {
        return None;
    }
    let (job, prompt) = palw_attempt_job_for_anchor_v1(&row.profile, &anchor, canonical, params.palw_prompt_ids_form_at(daa))?;
    let job = palw_attempt_job_v1(job, params.palw_prefill_draw_active_at(daa));
    if job.exact_decode_tokens != 1 || prompt.len() != 1023 {
        return None;
    }
    let equiv = EquivJobV1 { label: format!("CoreV1 draw at DAA {daa}, anchor {anchor}"), prompt, decode: 1 };
    Some((job, equiv))
}

fn core_v1_mirror_program(row: &CanonicalClassV1, ctx: &PalwJobContextV2) -> Result<(TirProgramV1, A16MirrorRowsV1), String> {
    let context = ctx.max_context_tokens;
    let native_history = kaspa_consensus_core::palw_state_chunk_map::palw_attn_history_bound_v1(&row.profile);
    if context == 0
        || context != row.profile.n_ctx
        || context as usize != row.artifact_shape.max_position
        || context as usize > native_history
        || context > HISTORY_BOUND_V1_SMALL
    {
        return Err("the diagnostic history cannot cover the exact CoreV1 context".into());
    }
    // The native held cap is shared with much longer profiles. On this 8K profile
    // no execution reaches that cap. Both backends see the entire prefix at each position.
    let (mut program, rows) = a16_mirror_program_with_rows(&row.artifact_shape, HISTORY_BOUND_V1_SMALL)?;
    for state in &mut program.states {
        if let StateKind::Hist { window } = &mut state.kind {
            *window = context;
        }
    }
    misaka_palw_tir::validate::validate(&program).map_err(|error| format!("the CoreV1 mirror program: {error}"))?;
    Ok((program, rows))
}

fn opening_file_digest(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() { return Err(std::io::Error::other("expected a regular TIR file")); }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 { break; }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let registration = Registration::parse(&args[1..]).unwrap_or_else(|why| die(why.into()));
    let external_digest = flag(&args, DIGEST).map(registration_pin).transpose().unwrap_or_else(|why| die(why.into()));
    let has = |f: &str| args.iter().any(|a| a == f);
    let network = flag(&args, "--network").unwrap_or_else(|| die(USAGE.into()));
    let model_id = flag(&args, "--model-id").unwrap_or(A16_GRAPH_V7_8K_MODEL_ID);
    let prompts: usize = number(&args, "--prompts", 32);
    let seed: u64 = number(&args, "--seed", 0x5EED);
    let json = has("--json");
    let exact = has("--core-v1-anchor") || has("--core-v1-daa");
    let position_progress = has("--position-progress").then(|| {
        if !exact {
            die("--position-progress requires the exact CoreV1 comparison".into());
        }
        flag(&args, "--position-progress")
            .and_then(|value| value.parse::<NonZeroU64>().ok())
            .unwrap_or_else(|| die("--position-progress requires a positive interval".into()))
    });
    if exact
        && (network != "testnet-12"
            || model_id != A16_GRAPH_V7_8K_MODEL_ID
            || !has("--artifact")
            || ["--derive", "--derive-seed", "--respan", "--tir", "--prompts", "--seed", "--max-prefill"].iter().any(|arg| has(arg)))
    {
        die("CoreV1 comparison requires the original T12 8K artifact and a single unmodified draw".into());
    }

    // The network: its court (the class table's input) and the roots it registered at genesis.
    let network_id: NetworkId = network.parse().unwrap_or_else(|e| die(format!("--network {network}: {e}")));
    let params: Params = network_id.into();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        die(format!("{network_id} has no PALW V2 bundle"));
    };
    let row: CanonicalClassV1 = canonical_classes_v1(&bundle.court)
        .into_iter()
        .find(|c| c.model_id == model_id)
        .unwrap_or_else(|| die(format!("no class row `{model_id}` in this build's table")));
    if registration != Registration::ArithmeticOnly && row.source != ArtifactSourceV1::ConvertedA16 {
        die("registration checks require a converted A16 class".into());
    }
    let registered: Option<Hash64> = bundle.genesis_objects.iter().find_map(|o| match o {
        PalwConsensusObjectV2::ClassRegistered { class_id, artifact_root, .. } if *class_id == row.class_id() => Some(*artifact_root),
        _ => None,
    });

    let exact_job = exact.then(|| {
        let anchor = flag(&args, "--core-v1-anchor")
            .and_then(|v| v.parse::<Hash64>().ok())
            .unwrap_or_else(|| die("CoreV1 comparison requires --core-v1-anchor with 128 hex digits".into()));
        let daa = flag(&args, "--core-v1-daa")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_else(|| die("CoreV1 comparison requires --core-v1-daa with the attempt block's DAA".into()));
        let (ctx, job) = core_v1_draw(&params, &row, anchor, daa)
            .unwrap_or_else(|| die("the supplied DAA and class do not select the T12 1023/1 CoreV1 draw".into()));
        (daa, ctx, job)
    });

    let observed_start = position_progress.map(|_| std::time::Instant::now());
    // The legacy artifact.
    let artifact: Base0ArtifactV1 = if has("--derive") {
        let s = row.artifact_shape;
        Base0ArtifactV1::derive_deterministic(s, number(&args, "--derive-seed", 0x5A16))
            .and_then(|a| a.with_a16_params(derived_a16_store(&s)))
            .unwrap_or_else(|e| die(format!("deriving the artifact at the row's shape: {e:?}")))
    } else {
        let path = PathBuf::from(flag(&args, "--artifact").unwrap_or_else(|| die(USAGE.into())));
        let map = Arc::new(ReadOnlyMap::open(&path).unwrap_or_else(|e| die(format!("{}: {e}", path.display()))));
        let mut a = decode_artifact_file_mapped_v1(map).unwrap_or_else(|e| die(format!("{}: {e}", path.display())));
        if a.shape.max_position != row.artifact_shape.max_position && has("--respan") {
            let s = &mut a.shape;
            eprintln!("respan: the rotary table regenerated from {} to {} positions", s.max_position, row.artifact_shape.max_position);
            s.max_position = row.artifact_shape.max_position;
            a.rope = RopeTableV1::generate(s.d_head, s.max_position, s.ln_theta_gen_q)
                .unwrap_or_else(|e| die(format!("regenerating the rotary table: {e:?}")));
        }
        a
    };
    if artifact.shape != row.artifact_shape {
        die(format!(
            "the artifact's shape {:?} is not the row's {:?}{}",
            artifact.shape,
            row.artifact_shape,
            if artifact.shape.max_position != row.artifact_shape.max_position { " (--respan widens the rotary table)" } else { "" }
        ));
    }
    let root = row.artifact_root(&artifact).unwrap_or_else(|e| die(format!("the row's inventory over this artifact: {e:?}")));
    let checked = registration.check(row.class_id(), root, registered).unwrap_or_else(|why| die(why.into()));
    let exact_artifact_digest = (exact || checked.is_some()).then(|| artifact.artifact_digest());
    let digest_source = checked.map(|_| {
        let canonical = (network_id.to_string() == "testnet-12" && model_id == A16_GRAPH_V7_8K_MODEL_ID)
            .then(|| artifact_digest_of(QWEN25_A16_8K_MANIFEST_V1));
        check_artifact_digest(exact_artifact_digest.expect("checked artifact"), canonical, external_digest)
            .unwrap_or_else(|why| die(why.into()))
    });
    if exact && (registered != Some(root) || exact_artifact_digest != Some(artifact_digest_of(QWEN25_A16_8K_MANIFEST_V1))) {
        die("the original T12 8K artifact digest or registered inventory root differs".into());
    }
    if let Some(start) = observed_start {
        eprintln!("[{:.1}s] original artifact and registered inventory verified", start.elapsed().as_secs_f64());
    }
    let pairing = match registered {
        Some(r) if r == root => format!("PAIRS with the root {network_id} registered for the row at genesis ({root})"),
        Some(r) => format!("does NOT pair: {network_id} registered {r}, this artifact gives {root}"),
        None => format!("{network_id} registers no class `{model_id}` at genesis; this artifact's root is {root}"),
    };

    // The IR program and its params.
    let mirror = if let Some((_, ctx, _)) = &exact_job {
        core_v1_mirror_program(&row, ctx)
    } else {
        let history = if has("--genesis-opening") && artifact.shape.max_position as u64 > u64::from(HISTORY_BOUND_V1_SMALL) {
            misaka_palw_tir::program::HISTORY_BOUND_V1_HELD
        } else { HISTORY_BOUND_V1_SMALL };
        a16_mirror_program_with_rows(&artifact.shape, history)
    };
    let (program, rows) = mirror.unwrap_or_else(|e| die(e));
    let opening_file = has("--genesis-opening").then(|| {
        use std::io::Read;
        let name = flag(&args, "--genesis-tokenizer").unwrap_or_else(|| die(USAGE.into()));
        let mut bytes = Vec::new();
        let file = std::fs::File::open(name).unwrap_or_else(|e| die(e.to_string()));
        file.take((32 << 20) + 1).read_to_end(&mut bytes).unwrap_or_else(|e| die(e.to_string()));
        if bytes.is_empty() || bytes.len() > 32 << 20
            || Base0ArtifactV1::tokenizer_commitment_of(&bytes) != artifact.tokenizer_commitment
        {
            die("tokenizer file differs from the registered A16 source".into());
        }
        let path = std::path::Path::new(flag(&args, "--tir").unwrap_or_else(|| die(USAGE.into())));
        (path, opening_file_digest(path).unwrap_or_else(|e| die(e.to_string())))
    });
    let tensors: BTreeMap<(u16, Option<u16>), Vec<u8>> = match flag(&args, "--tir") {
        Some(p) => {
            let c = misaka_palw_tir_artifact::PalwTirContainerV1::open(std::path::Path::new(p))
                .unwrap_or_else(|e| die(format!("{p}: {e}")));
            // A declared class commits its logits under a scheme (`palw-class declare-layout` sets it;
            // the converter leaves it unset), which no value depends on: compare the programs with it
            // taken from the container.
            let mut mirror = program.clone();
            mirror.logits_scheme_id = c.program.logits_scheme_id;
            if c.program != mirror {
                die(format!("{p} carries another program than this row's mirror (convert the artifact with palw-a16-to-tir)"));
            }
            // Compare the complete conversion before sampling any jobs. Remove
            // each checked tensor so the two full tensor sets never coexist.
            let mut expected = checked.map(|_| {
                if c.header.tokenizer_id.as_slice() != artifact.tokenizer_commitment.as_byte_slice() {
                    die("TIR tokenizer differs from the registered A16 source".into());
                }
                let tensors = a16_tir_tensor_bytes(&artifact, &program).unwrap_or_else(|e| die(e.to_string()));
                if tensors.len() != c.header.tensors.len() {
                    die("TIR tensor count differs from the registered A16 conversion".into());
                }
                tensors
            });
            c.header
                .tensors
                .iter()
                .map(|e| {
                    let b = c.read_tensor_bytes(e.param, e.layer).unwrap_or_else(|x| die(format!("{p}: {x}")));
                    if let Some(tensors) = &mut expected {
                        if tensors.remove(&(e.param, e.layer)).as_deref() != Some(b.as_slice()) {
                            die(format!("TIR tensor {} layer {:?} differs from the registered A16 conversion", e.param, e.layer));
                        }
                    }
                    ((e.param, e.layer), b)
                })
                .collect()
        }
        None => a16_tir_tensor_bytes(&artifact, &program).unwrap_or_else(|e| die(format!("converting the artifact: {e}"))),
    };

    let (jobs, prefill, decode, positions) = if let Some((_, ctx, job)) = &exact_job {
        let prefill = ctx.declared_prefill_tokens as usize;
        (vec![job.clone()], prefill, 1, prefill)
    } else {
        let prefill = (row.canonical_job.0 as usize).min(number(&args, "--max-prefill", usize::MAX)).max(1);
        let decode = row.canonical_job.1 as usize;
        let jobs = equiv_jobs_v1(prefill, decode, artifact.shape.vocab, Hash64::default(), prompts, seed);
        let positions = jobs.iter().map(|j| j.prompt.len() + j.decode).sum();
        (jobs, prefill, decode, positions)
    };
    eprintln!(
        "{model_id} on {network_id}: {} layers, vocab {}, n_ctx {}; {} jobs ({} positions); artifact {pairing}",
        artifact.shape.n_layers,
        artifact.shape.vocab,
        artifact.shape.max_position,
        jobs.len(),
        positions
    );
    let started = std::time::Instant::now();
    if let Some(start) = observed_start {
        eprintln!("[{:.1}s] mirror program and tensor bytes prepared", start.elapsed().as_secs_f64());
    }
    let mut progress = |ji: usize, r: &EquivReportV1| {
        eprintln!(
            "[{:7.1}s] job {}/{} {}: {} positions so far, logits {}/{}, rows {}/{}; legacy {:.1} ms/pos, IR {:.1} ms/pos",
            started.elapsed().as_secs_f64(),
            ji + 1,
            jobs.len(),
            jobs[ji].label,
            r.positions,
            r.logit_rows_equal,
            r.logit_rows,
            r.node_rows_equal,
            r.node_rows,
            1e3 * r.legacy_seconds / r.positions.max(1) as f64,
            1e3 * r.ir_seconds / r.positions.max(1) as f64
        );
    };
    let report = if let Some((_, _, job)) = &exact_job {
        let mut observe_position = |r: &EquivReportV1| {
            eprintln!(
                "[{:.1}s] exact positions {}/{}; native {:.1}s, IR {:.1}s; rows {}/{}, logits {}/{}",
                observed_start.unwrap_or(started).elapsed().as_secs_f64(),
                r.positions,
                positions,
                r.legacy_seconds,
                r.ir_seconds,
                r.node_rows_equal,
                r.node_rows,
                r.logit_rows_equal,
                r.logit_rows,
            );
        };
        run_core_v1_prefill_equiv_with_position_progress(
            &artifact,
            &row.profile,
            &program,
            &rows,
            &tensors,
            job,
            A16_PREFILL_RUN_POSITIONS,
            &mut progress,
            position_progress.map(|every| (every, &mut observe_position as &mut dyn FnMut(&EquivReportV1))),
        )
    } else {
        run_equiv_v1(&artifact, &row.profile, &program, &rows, &tensors, &jobs, &mut progress)
    }
    .unwrap_or_else(|e| die(e));
    let exact_evidence = exact_job.as_ref().map(|(daa, ctx, _)| {
        let [native, mirror] = report.core_v1_selected_tokens.unwrap_or_else(|| die("the draw produced no token comparison".into()));
        if report.positions != positions as u64 || report.logit_rows != 1 {
            die("the CoreV1 comparison did not consume the exact draw schedule".into());
        }
        serde_json::json!({
            "scope": "offline-core-v1-arithmetic-compatibility",
            "attempt_block_daa": daa, "anchor": ctx.job_id.to_string(),
            "context_hash": ctx.context_hash().to_string(), "prompt_root": ctx.prompt_token_ids_hash.to_string(),
            "params_id": params.consensus_params_id().to_string(), "schedule_id": params.consensus_schedule_id().to_string(),
            "artifact_digest": exact_artifact_digest.map(|h| h.to_string()),
            "artifact_tokenizer": artifact.tokenizer_commitment.to_string(), "job_tokenizer": ctx.tokenizer_id.to_string(),
            "mirror_program_root": kaspa_consensus_core::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(&program.encode()).to_string(),
            "max_context": ctx.max_context_tokens, "mirror_history_window": ctx.max_context_tokens,
            "prefill_run_positions": A16_PREFILL_RUN_POSITIONS,
            "selected_tokens": {"native": native, "mirror": mirror},
            "native_output_root": palw_attempt_output_root_v1(ctx, &[native]).to_string(),
            "mirror_ids_under_native_output_rule": palw_attempt_output_root_v1(ctx, &[mirror]).to_string(),
        })
    });
    let verdict = if report.is_equal() { "EQUAL" } else { "DIFFERENT" };
    if json {
        let mut v = serde_json::json!({
            "network": network_id.to_string(), "row": model_id, "class_id": row.class_id().to_string(),
            "artifact_root": root.to_string(), "registered_root": registered.map(|r| r.to_string()),
            "pairs": registered == Some(root), "verdict": verdict, "jobs": report.jobs, "positions": report.positions,
            "logit_rows": report.logit_rows, "logit_rows_equal": report.logit_rows_equal,
            "node_rows": report.node_rows, "node_rows_equal": report.node_rows_equal,
            "ir_commits_without_legacy_row_per_position": report.commits_without_row,
            "legacy_ms_per_position": 1e3 * report.legacy_seconds / report.positions.max(1) as f64,
            "ir_ms_per_position": 1e3 * report.ir_seconds / report.positions.max(1) as f64,
            "first_mismatches": report.first_mismatches, "seed": seed, "prompts": prompts, "prefill": prefill, "decode": decode,
        });
        if let Some(source) = checked {
            v["a16_registration"] = serde_json::json!({
                "source": source, "class_id": row.class_id().to_string(), "artifact_root": root.to_string(),
                "artifact_digest": exact_artifact_digest.map(|h| h.to_string()), "artifact_digest_source": digest_source,
                "tokenizer_commitment": artifact.tokenizer_commitment.to_string(),
                "tokenizer_file_checked": opening_file.is_some(),
                "tir_file_checked": has("--tir"),
            });
        }
        if has("--genesis-opening") {
            if checked.is_none() || !report.is_equal() || report.positions == 0 || report.logit_rows == 0
                || network != "testnet-12" || !model_id.starts_with("Qwen/Qwen2.5-1.5B/graph-v7@") {
                die("expected the original T12 A16 registration and equal execution".into());
            }
            let (path, file_digest) = opening_file.expect("checked Genesis mode");
            let entry = misaka_palw_sdk::lineages::tir::TirLineageV1::open_entry(path).unwrap_or_else(|why|die(why));
            if model_id != format!("Qwen/Qwen2.5-1.5B/graph-v7@{}",entry.class.layout.max_context)
                || entry.class.tokenizer_id != artifact.tokenizer_commitment {
                die("TIR context or tokenizer differs from the original row".into());
            }
            if opening_file_digest(path).unwrap_or_else(|e| die(e.to_string())) != file_digest {
                die("TIR changed between tensor comparison and class opening".into());
            }
            v["tirSha256"] = serde_json::json!(file_digest);
            v["genesisOpening"] = serde_json::json!({"model":entry.class_id(),"artifact":entry.artifact_root,
                "tokenizer":entry.class.tokenizer_id,"maxContext":entry.class.layout.max_context});
        }
        if let Some(evidence) = exact_evidence {
            v["core_v1"] = evidence;
            v["prompts"] = serde_json::json!(0);
            v.as_object_mut().expect("JSON object").remove("seed");
        }
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        println!("{verdict}: {model_id} on {network_id} — {} jobs, {} positions", report.jobs, report.positions);
        println!("  logits rows equal: {}/{}", report.logit_rows_equal, report.logit_rows);
        println!(
            "  legacy node rows equal to their IR commit points: {}/{} ({} IR commit points a position have no legacy row: the fused site's internals)",
            report.node_rows_equal, report.node_rows, report.commits_without_row
        );
        println!("  artifact {pairing}");
        if let Some(source) = checked {
            println!("  A16 registration matched ({source}) class {} root {root}", row.class_id());
            println!("  A16 artifact digest {} ({}) includes tokenizer commitment {} (tokenizer file not checked)",
                exact_artifact_digest.expect("checked artifact"), digest_source.expect("checked source"), artifact.tokenizer_commitment);
        }
        if let Some(evidence) = exact_evidence {
            println!("  CoreV1 comparison: {evidence}");
        }
        println!(
            "  legacy {:.1} ms/position, IR (typed backend) {:.1} ms/position",
            1e3 * report.legacy_seconds / report.positions.max(1) as f64,
            1e3 * report.ir_seconds / report.positions.max(1) as f64
        );
        for m in &report.first_mismatches {
            println!("  mismatch: {m}");
        }
    }
    std::process::exit(if report.is_equal() { 0 } else { 2 });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(byte: u8) -> Hash64 {
        Hash64::from_bytes([byte; 64])
    }

    #[test]
    fn strict_inventory_match_still_requires_the_original_artifact_digest() {
        let canonical = artifact_digest_of(QWEN25_A16_8K_MANIFEST_V1);
        let mut bytes = canonical.as_bytes();
        bytes[0] ^= 1;
        let changed = Hash64::from_bytes(bytes);
        assert!(Registration::Genesis.check(pin(1), pin(2), Some(pin(2))).is_ok());
        assert_eq!(check_artifact_digest(canonical, Some(canonical), None), Ok("t12_8k_manifest"));
        assert_eq!(check_artifact_digest(canonical, Some(canonical), Some(canonical)), Ok("t12_8k_manifest_and_external_pin"));
        assert!(check_artifact_digest(changed, Some(canonical), Some(changed)).is_err());
        assert!(check_artifact_digest(canonical, Some(canonical), Some(changed)).is_err());
        assert!(check_artifact_digest(canonical, None, None).is_err());
        assert!(check_artifact_digest(changed, None, Some(canonical)).is_err());
        assert_eq!(check_artifact_digest(changed, None, Some(changed)), Ok("external_pin"));
    }

    #[test]
    fn strict_parser_rejects_missing_duplicate_or_misspelled_scope() {
        let parse = |s: &str| Registration::parse(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(parse(&format!("--artifact f {DIGEST} {}", pin(7))), Ok(Registration::Genesis));
        assert!(parse(&format!("--artifact f {DIGEST} {}", pin(0))).is_err());
        assert!(parse(&format!("--artifact f {DIGEST} {}", pin(255).to_string().to_uppercase())).is_err());
        for option in ["--prompts", "--seed", "--max-prefill", "--core-v1-anchor", "--core-v1-daa", "--position-progress", DIGEST] {
            let args = format!("--artifact f --require-registration {option}");
            assert!(parse(&args).is_err());
            assert!(parse(&format!("{args} --json")).is_err());
            assert!(parse(&format!("{args} {} {option} {}", pin(1), pin(2))).is_err());
        }
        for bad in ["--require-registratio", "--registered-artifact-diges", "--requre-registration", "-require-registration"] {
            assert!(parse(&format!("--artifact f {bad}")).is_err());
        }
        assert!(parse("--artifact f --require-registration false").is_err());
        assert!(parse("--artifact f --require-registration --json --json").is_err());
        assert_eq!(parse("--network testnet-12 --derive --derive-seed 10 --json"), Ok(Registration::ArithmeticOnly));
    }

    #[test]
    fn arithmetic_equality_alone_cannot_pass_a_registration_check() {
        let (class, root) = (pin(1), pin(2));
        // The check runs before the evaluator and never accepts an
        // arithmetic result in place of an independently supplied identity.
        assert_eq!(Registration::ArithmeticOnly.check(class, root, Some(pin(3))), Ok(None));
        assert!(Registration::Genesis.check(class, root, None).is_err());
        assert!(Registration::Genesis.check(class, root, Some(pin(3))).is_err());
        assert_eq!(Registration::Genesis.check(class, root, Some(root)), Ok(Some("genesis")));
        let external = Registration::Pinned { class, root };
        assert_eq!(external.check(class, root, None), Ok(Some("external_pin")));
        assert_eq!(external.check(class, root, Some(root)), Ok(Some("genesis_and_external_pin")));
        assert!(external.check(class, root, Some(pin(3))).is_err());
        assert!(external.check(pin(3), root, Some(root)).is_err());
        assert!(external.check(class, pin(3), Some(pin(3))).is_err());
        assert!(external.check(class, pin(3), None).is_err());
        assert!(external.check(root, class, None).is_err());
    }

    #[test]
    fn registration_options_never_fall_back_to_a_synthetic_or_partial_check() {
        let parse = |s: &str| Registration::parse(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(parse("--derive"), Ok(Registration::ArithmeticOnly));
        assert_eq!(parse("--artifact f --respan"), Ok(Registration::ArithmeticOnly));
        assert_eq!(parse("--artifact f --require-registration"), Ok(Registration::Genesis));
        let pair = format!("--registered-class-id {} --registered-artifact-root {}", pin(1), pin(2));
        assert_eq!(parse(&format!("--artifact f {pair}")), Ok(Registration::Pinned { class: pin(1), root: pin(2) }));
        for args in [
            format!("--artifact f {pair} {pair}"),
            format!("--artifact f {pair} --tir"),
            format!("--artifact f {pair} --tir f --json --require-registration --genesis-opening"),
            format!("--artifact f {pair} --genesis-tokenizer file"),
            format!("--artifact f {pair} --tir=other.palwtir"),
            format!("--artifact f {pair} --respan"),
            format!("--artifact f {pair} --derive"),
            format!("--artifact f {pair} --model-id row1 --model-id row2"),
            format!("--artifact f --registered-class-id {}", pin(1)),
            format!("--artifact f --registered-artifact-root {}", pin(2)),
            format!("--artifact f --registered-class-id {} --registered-artifact-root {}", pin(1), pin(0)),
            format!("--artifact f --registered-class-id {} --registered-artifact-root", pin(1)),
            "--artifact f --require-registration=true".into(),
            "--derive --require-registration".into(),
        ] {
            assert!(parse(&args).is_err(), "{args}");
        }
    }

    #[test]
    fn exact_t12_selector_uses_the_chain_prompt_and_one_token_draw() {
        let params: Params = "testnet-12".parse::<NetworkId>().unwrap().into();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            panic!("T12 uses ConsensusV2");
        };
        let row = canonical_classes_v1(&bundle.court).into_iter().find(|row| row.model_id == A16_GRAPH_V7_8K_MODEL_ID).unwrap();
        let anchor = Hash64::from_bytes([0x5A; 64]);
        let (ctx, job) = core_v1_draw(&params, &row, anchor, 19_567).unwrap();
        assert_eq!((ctx.declared_prefill_tokens, ctx.exact_decode_tokens, ctx.max_context_tokens), (1023, 1, 8192));
        assert_eq!(ctx.job_id, anchor);
        assert_eq!(ctx.execution_seed, [0x5A; 32]);
        assert_eq!(
            ctx.prompt_token_ids_hash,
            kaspa_consensus_core::palw_attempt_rules_v1::palw_attempt_prompt_root_v1(
                &row.profile,
                &anchor,
                1023,
                params.palw_prompt_ids_form_at(19_567),
            )
            .unwrap()
        );
        let old = equiv_jobs_v1(1023, 2, row.artifact_shape.vocab, anchor, 0, 0);
        assert_ne!(job.prompt, old[0].prompt);
        assert_eq!((job.prompt.len(), job.decode), (1023, 1));
        let native_history = kaspa_consensus_core::palw_state_chunk_map::palw_attn_history_bound_v1(&row.profile);
        assert!(a16_mirror_program_with_rows(&row.artifact_shape, native_history as u32).unwrap_err().contains("worst-case H"));
        let (program, _) = core_v1_mirror_program(&row, &ctx).unwrap();
        let windows: Vec<_> = program
            .states
            .iter()
            .filter_map(|state| match state.kind {
                StateKind::Hist { window } => Some(window),
                _ => None,
            })
            .collect();
        assert_eq!(windows, [8192, 8192]);
        let mut wrong_context = ctx;
        wrong_context.max_context_tokens -= 1;
        assert!(core_v1_mirror_program(&row, &wrong_context).is_err());
    }
}
