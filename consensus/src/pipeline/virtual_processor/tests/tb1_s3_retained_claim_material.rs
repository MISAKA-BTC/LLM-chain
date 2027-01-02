//! Open the stopped S3 producer's actual Court material using the claim roots
//! read from the same generation's durable PALW state.
use kaspa_consensus_core::{
    Hash64,
    palw_attempt_rules_v1::palw_attempt_output_root_v1,
    palw_attempt_v2::palw_attempt_answer_decode_v1,
    palw_freeprompt_v3::{fp_job_id_v3, palw_fp_answer_decode_v1, palw_fp_capture_decode_v1, palw_fp_material_decode_v1},
    palw_prompt_ids_v1::PalwPromptIdsFormV1,
    palw_state_v2::PalwClaimStateV2,
    palw_step_leg::{step_merkle_root_capped_v1, step_tile_leaf_hash_v1},
};
use misaka_palw_base0::produce::{base0_material_decode_v1, base0_material_matches_claim_v1};
use misaka_palw_tir_exec::node::{TirCaptureV1, tir_authenticate_capture_metadata_v1};
use std::{fs, path::Path};

pub(super) fn verify(
    run: &Path,
    award: Hash64,
    awarded_claim: &PalwClaimStateV2,
    covering: Hash64,
    covering_claim: &PalwClaimStateV2,
) {
    let owner = run.join("peer-1/misaka-testnet-12/palw-retention");
    let retained = |id, suffix| fs::read(owner.join(format!("{id}.{suffix}"))).unwrap();
    let form = PalwPromptIdsFormV1::MerkleV1;
    let packet = palw_fp_capture_decode_v1(&retained(award, "material"), form).unwrap();
    let answer = palw_fp_answer_decode_v1(&retained(award, "answer"), form).unwrap();
    let replay = fs::read(run.join(format!("peer-0/misaka-testnet-12/palw-retention/foreign/{award}.replay"))).unwrap();
    assert_eq!(palw_fp_material_decode_v1(&replay, form).unwrap(), packet.material);
    assert_eq!(answer.material, packet.material);
    let capture = TirCaptureV1::decode(&packet.capture).unwrap();
    let binding = &capture.binding;
    assert_eq!(binding.job_context.job_id, fp_job_id_v3(&packet.material.job));
    assert_eq!(packet.material.job.class_id, awarded_claim.class_id);
    assert_eq!(capture.prompt, packet.material.prompt_token_ids);
    assert_eq!(capture.generated, answer.output_token_ids);
    assert_eq!(binding.committed_execution_root, awarded_claim.execution_root);
    assert_eq!(binding.full_logits_trace_root, awarded_claim.trace_root);
    assert_eq!(palw_attempt_output_root_v1(&binding.job_context, &capture.generated), awarded_claim.output_root);
    let cap = awarded_claim.work_leaves;
    tir_authenticate_capture_metadata_v1(&capture, awarded_claim.class_id, form, cap).unwrap();
    assert_eq!(capture.leaves.len() as u64, binding.step_leaf_count);
    let context = binding.job_context.context_hash();
    let hashes: Vec<_> = capture.leaves.iter().map(|leaf| step_tile_leaf_hash_v1(&context, &awarded_claim.class_id, leaf)).collect();
    assert_eq!(step_merkle_root_capped_v1(&hashes, cap).unwrap(), binding.step_merkle_root);

    let dense = base0_material_decode_v1(&retained(covering, "material")).unwrap();
    assert!(base0_material_matches_claim_v1(&dense, covering_claim.execution_root, covering_claim.trace_root).unwrap());
    let answer = palw_attempt_answer_decode_v1(&retained(covering, "answer")).unwrap();
    assert_eq!(answer.anchor, dense.0.job_context.job_id);
    assert_eq!(answer.output_token_ids, dense.3);
    assert_eq!(palw_attempt_output_root_v1(&dense.0.job_context, &answer.output_token_ids), covering_claim.output_root);
    println!("verified S3 capture material: awarded leaves={} covering leaves={}", binding.step_leaf_count, dense.0.step_leaf_count);
}
