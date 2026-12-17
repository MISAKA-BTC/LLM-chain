//! **`palw-job-replay` — one committed job, re-executed here, every commitment printed.**
//!
//! An LLM-class block commits its job by construction: the anchor is a pure function of the
//! block's own position, and the prompt, the logits and the selected tokens all follow from it
//! deterministically — that is the class contract ("class" = the set of machines that produce
//! bit-identical traces). This tool is that contract made checkable on any machine holding the
//! artifact: give it the anchor a block committed and it re-derives the prompt, re-runs the
//! inference on THIS machine's CPU, and prints the roots, the material digest and the tokens.
//!
//! Two machines printing the same `material_sha256` for the same anchor have reproduced each
//! other's execution to the byte — full integer logits included, not just the argmax. Handed the
//! producer's retained `.material` file via `--material`, it additionally runs the seat's own
//! `verify_material` against the replay's roots, which is exactly the check a panel seat signs on.
//!
//! ```text
//! palw-job-replay --network testnet-12 --block-daa 30278 --artifact qwen25-1.5b-a16-8k.palwart \
//!                 --anchor <128-hex> [--material <claim>.material] [--label host-a]
//! ```
//!
//! Use the original attempt block's DAA, including when its work was accepted in a merge.
//! The tool replays anchor-derived attempts for shipped network presets and genesis-registered
//! classes. The optional material is checked against the replay commitments.
//!
//! The class is not an input: the artifact resolves against the network's own genesis
//! registrations, so the pairing under test is the one the chain pays for — a file that matches
//! no registered class is a refusal, not a fallback.

use std::path::PathBuf;
use std::str::FromStr;

use kaspa_consensus_core::config::params::Params;
use kaspa_consensus_core::network::NetworkId;
use kaspa_consensus_core::palw_attempt_rules_v1::{PalwAttemptRulesV1, palw_attempt_rules_of_params_v1};
use kaspa_consensus_core::palw_attempt_v2::palw_attempt_job_v1;
use kaspa_consensus_core::palw_backend::{PalwClaimRootsV1, PalwMaterialVerdictV1};
use kaspa_consensus_core::palw_mode_v2::{PalwConsensusMode, PalwCourtParamsV2};
use kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2;
use kaspa_hashes::Hash64;
use misaka_palw_base0::produce::base0_material_decode_any_v1;
use misaka_palw_base0::qwen25_a16_backend::qwen25_a16_material_decode_v1;
use misaka_palw_base0::qwen36_backend::qwen36_material_decode_v1;
use misaka_palw_sdk::PalwClassSdk;
use serde_json::json;
use sha2::{Digest, Sha256};

fn die(message: String) -> ! {
    eprintln!("palw-job-replay: {message}");
    std::process::exit(1)
}

fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

fn h64(s: &str) -> Option<Hash64> {
    let b = hex_bytes(s)?;
    <[u8; 64]>::try_from(b.as_slice()).ok().map(Hash64::from_bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn attempt_draw(params: &Params, block_daa: Option<u64>) -> Result<bool, String> {
    match block_daa {
        Some(daa) => Ok(params.palw_prefill_draw_active_at(daa)),
        None if params.palw_prefill_draw_fence().is_none() => Ok(false),
        None => Err("--block-daa <original attempt block DAA> is required on this network".into()),
    }
}

fn replay_sdk(params: &Params, network: NetworkId, court: PalwCourtParamsV2) -> PalwClassSdk {
    PalwClassSdk::builtin_v1(court, params.palw_prompt_ids_form_v1(), network.to_string().into_bytes())
        .with_attempt_rules_v1(palw_attempt_rules_of_params_v1(params))
        .with_held_answerability_v1(params.palw_held_answerability_v1())
}

fn material_summary(bytes: &[u8]) -> Result<(Vec<u32>, usize, usize), &'static str> {
    if let Ok(retained) = base0_material_decode_any_v1(bytes) {
        let rows = retained.logits_rows();
        Ok((retained.generated_token_ids().to_vec(), rows.len(), rows.first().map_or(0, Vec::len)))
    } else if let Some(run) = qwen25_a16_material_decode_v1(bytes) {
        let row_len = run.logits_rows.first().map_or(0, Vec::len);
        Ok((run.generated, run.logits_rows.len(), row_len))
    } else if let Some(run) = qwen36_material_decode_v1(bytes) {
        Ok((run.generated, 0, 0))
    } else {
        Err("unknown or unreadable replay material format")
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let network = flag("--network").unwrap_or_else(|| "testnet-11".to_string());
    let block_daa = args.iter().position(|a| a == "--block-daa").map(|i| {
        args.get(i + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or_else(|| die("--block-daa requires an unsigned DAA score".into()))
    });
    let artifact_path = flag("--artifact").unwrap_or_else(|| die("--artifact <file> is required".into()));
    let anchor_hex = flag("--anchor").unwrap_or_else(|| die("--anchor <128-hex> is required".into()));
    let material_path = flag("--material");
    let label = flag("--label").unwrap_or_else(|| std::env::var("HOSTNAME").unwrap_or_else(|_| "unlabeled".to_string()));

    let anchor = h64(&anchor_hex).unwrap_or_else(|| die(format!("--anchor {anchor_hex} is not a 128-hex Hash64")));

    // The network's own terms: its court, and the classes its GENESIS registered. The domain and
    // ruleset are main's shipped params — the same place consensus reads them.
    let network_id = NetworkId::from_str(&network).unwrap_or_else(|e| die(format!("--network {network}: {e}")));
    let params: Params = network_id.into();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        die(format!("{network_id} has no PALW V2 bundle, so it has no classes to replay"));
    };
    let prefill_draw = attempt_draw(&params, block_daa).unwrap_or_else(|e| die(e));
    let sdk = replay_sdk(&params, network_id, bundle.court);

    let artifact_bytes = std::fs::read(&artifact_path).unwrap_or_else(|e| die(format!("{artifact_path}: {e}")));
    let artifact_sha256 = sha256_hex(&artifact_bytes);
    drop(artifact_bytes);
    let holding = sdk.load_artifact(&PathBuf::from(&artifact_path)).unwrap_or_else(|e| die(format!("{artifact_path}: {e}")));
    let holdings = [holding];

    // The class under test is the ARTIFACT's own pairing — never "the first class that resolves",
    // because the floor resolves with no file at all and would shadow every model class. The
    // artifact names its class through the SDK's pairing view; the genesis then has to agree on
    // both the class id and the root, so the execution below is the one the chain pays for.
    let paired: Vec<(Hash64, Hash64)> = sdk
        .pairings(&holdings[0])
        .into_iter()
        .filter_map(|(entry, result)| result.ok().map(|root| (entry.class_id(), root)))
        .collect();
    let mut resolved = None;
    for object in bundle.genesis_objects.iter() {
        let PalwConsensusObjectV2::ClassRegistered { class_id, artifact_root, .. } = object else { continue };
        if !paired.iter().any(|(pc, pr)| pc == class_id && pr == artifact_root) {
            continue;
        }
        match sdk.resolve(*class_id, *artifact_root, &holdings) {
            Ok(backend) => {
                resolved = Some((*class_id, *artifact_root, backend));
                break;
            }
            Err(e) => die(format!("the genesis registers this artifact's class {class_id} but it does not resolve: {e}")),
        }
    }
    let Some((class_id, artifact_root, backend)) = resolved else {
        die(format!("{artifact_path} pairs with no class the {network_id} genesis registered"));
    };

    let (job, prompt) = backend.job_for_anchor(anchor).unwrap_or_else(|e| die(format!("job_for_anchor: {e}")));
    let job = palw_attempt_job_v1(job, prefill_draw);
    let started = std::time::Instant::now();
    let outcome = backend.execute(&job, &prompt).unwrap_or_else(|e| die(format!("execute: {e}")));
    let elapsed = started.elapsed();

    let (generated, logits_rows, logits_row_len) = material_summary(&outcome.material).unwrap_or_else(|e| die(e.into()));

    // `--material`: the producer's retained bytes for this claim, verified the way a seat verifies
    // them — against the replay's own roots and the block-derived anchor.
    let mut material_file = json!(null);
    if let Some(path) = material_path {
        let bytes = std::fs::read(&path).unwrap_or_else(|e| die(format!("{path}: {e}")));
        let verdict = backend.verify_material(
            &bytes,
            PalwClaimRootsV1 {
                execution_root: outcome.execution_root,
                trace_root: outcome.trace_root,
                anchor,
                attempt_draw: Some(prefill_draw),
                output_root: Some(outcome.output_root),
                job_pin: None,
            },
        );
        material_file = json!({
            "path": path,
            "sha256": sha256_hex(&bytes),
            "byte_identical_to_replay": bytes == outcome.material,
            "seat_verdict_against_replay_roots": match verdict {
                PalwMaterialVerdictV1::Matches => "Matches",
                PalwMaterialVerdictV1::Mismatch => "Mismatch",
                PalwMaterialVerdictV1::Unverifiable => "Unverifiable",
            },
        });
    }

    let report = json!({
        "label": label,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "network": network_id.to_string(),
        "block_daa": block_daa,
        "attempt_rules": match sdk.attempt_rules_v1() {
            PalwAttemptRulesV1::Legacy => "Legacy",
            PalwAttemptRulesV1::CoreV1 => "CoreV1",
        },
        "prefill_draw": prefill_draw,
        "job_context_hash": job.context_hash().to_string(),
        "declared_prefill_tokens": job.declared_prefill_tokens,
        "exact_decode_tokens": job.exact_decode_tokens,
        "model_id": backend.model_id(),
        "class_id": class_id.to_string(),
        "artifact_root": artifact_root.to_string(),
        "artifact_sha256": artifact_sha256,
        "anchor": anchor.to_string(),
        "prompt_ids": prompt,
        "generated_ids": generated,
        "logits_rows": logits_rows,
        "logits_row_len": logits_row_len,
        "trace_root": outcome.trace_root.to_string(),
        "output_root": outcome.output_root.to_string(),
        "execution_root": outcome.execution_root.to_string(),
        "trace_manifest_root": outcome.trace_manifest_root.to_string(),
        "trace_chunk_count": outcome.trace_chunk_count,
        "material_sha256": sha256_hex(&outcome.material),
        "material_len": outcome.material.len(),
        "inference_ms": elapsed.as_millis() as u64,
        "material_file": material_file,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_attempt_rules_v1::{palw_attempt_canonical_v1, palw_attempt_job_for_anchor_v1};
    use kaspa_consensus_core::palw_context_ladder::palw_a16_context_row_profile_v7;

    #[test]
    fn unreadable_material_cannot_be_reported_as_an_empty_execution() {
        for bytes in [b"".as_slice(), b"not a retained execution".as_slice()] {
            assert_eq!(material_summary(bytes), Err("unknown or unreadable replay material format"));
        }
    }

    #[test]
    fn replay_uses_the_network_attempt_contract_and_inclusive_draw_fence() {
        for (network, rules) in [("testnet-11", PalwAttemptRulesV1::Legacy), ("testnet-12", PalwAttemptRulesV1::CoreV1)] {
            let id = NetworkId::from_str(network).unwrap();
            let params: Params = id.into();
            let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("{network} requires PALW V2") };
            assert_eq!(replay_sdk(&params, id, bundle.court).attempt_rules_v1(), rules);

            let activation = params.palw_prefill_draw_fence().unwrap().daa_score();
            assert!(attempt_draw(&params, None).is_err());
            if let Some(before) = activation.checked_sub(1) {
                assert!(!attempt_draw(&params, Some(before)).unwrap());
            }
            assert!(attempt_draw(&params, Some(activation)).unwrap());
        }
    }

    #[test]
    fn testnet12_qwen_8k_replays_the_one_forward_attempt_at_30278() {
        let params: Params = NetworkId::from_str("testnet-12").unwrap().into();
        let profile = palw_a16_context_row_profile_v7(8192).unwrap();
        // Public attempt f180d16b… at DAA 30278. The independent audit
        // encoded its 1,023 prompt IDs as little-endian u32s.
        let anchor = h64(concat!(
            "b441c288efb2239499e4f1e08f3f5fdc783bdd8ad35a0afc7b2c5a16f2670a47",
            "677e74b63aa17086059e5e436e1536ca26e8a69d36185217f93499e87739ed3b"
        ))
        .unwrap();
        let canonical = palw_attempt_canonical_v1(&profile, false).unwrap();
        let (job, prompt) =
            palw_attempt_job_for_anchor_v1(&profile, &anchor, canonical, params.palw_prompt_ids_form_v1()).unwrap();
        let draw = attempt_draw(&params, Some(30278)).unwrap();
        let replay = palw_attempt_job_v1(job.clone(), draw);

        let ids: Vec<u8> = prompt.iter().flat_map(|&id| u32::try_from(id).unwrap().to_le_bytes()).collect();
        assert_eq!(sha256_hex(&ids), "c2b4830c008966975dd8671b4ed04ee1df2bb4516d15de411394e26a8b65e068");
        assert_eq!((prompt.len(), job.exact_decode_tokens), (1023, 2));
        assert_eq!((replay.declared_prefill_tokens, replay.exact_decode_tokens), (1023, 1));
        assert_eq!(replay.prompt_token_ids_hash, job.prompt_token_ids_hash);
        assert_ne!(replay.context_hash(), job.context_hash());
    }
}
