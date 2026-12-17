//! Replay the fixed public replay49/jobs.txt on stdin. No signer, node or ledger.
//! Each TSV row reports attempt ID, generated tokens, material size, SHA-256
//! and execution microseconds. The five controls precede the 16 new attempts.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    network::NetworkId,
    palw_attempt_v2::palw_attempt_job_v1,
    palw_base0_profile::{PALW_RC_BASE0_CANONICAL, PALW_RC_BASE0_GEOMETRY, base0_profile_v1},
};
use misaka_palw_base0::{
    produce::{base0_execute_for_attempt_v1, base0_material_encode_v1, base0_rc_job_v1},
    rc::{palw_rc_base0_artifact_root_v1, palw_rc_base0_artifact_v1},
};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    time::Instant,
};

fn main() {
    let mut corpus = String::new();
    io::stdin().take(32 * 1024).read_to_string(&mut corpus).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(corpus.as_bytes())), "4465331e26658c56d0ff93f0f1cb15c1e55b8a735b8809097c98796b3ba91ff9");
    let params = Params::from("testnet-12".parse::<NetworkId>().unwrap());
    let model = palw_rc_base0_artifact_v1().unwrap();
    let shape = PALW_RC_BASE0_GEOMETRY;
    let profile = base0_profile_v1(shape).unwrap();
    assert_eq!(model.execution_class_id(shape).unwrap(), profile.shape_profile_id());
    eprintln!("model={} artifact={}", profile.shape_profile_id(), palw_rc_base0_artifact_root_v1().unwrap());
    let (prefill, decode) = PALW_RC_BASE0_CANONICAL;
    for row in corpus.lines() {
        let fields: Vec<_> = row.split_ascii_whitespace().collect();
        let [claim, anchor, daa, tokens, trace, output, execution] = fields.as_slice() else { panic!("invalid replay row") };
        let daa = daa.parse::<u64>().unwrap();
        let (context, prompt) = base0_rc_job_v1(
            &profile,
            anchor.parse::<Hash64>().unwrap(),
            shape.vocab_size as usize,
            prefill,
            decode,
            params.palw_prompt_ids_form_at(daa),
        );
        assert!(prompt.iter().copied().eq(tokens.split(',').map(|s| s.parse::<usize>().unwrap())));
        let draw = params.palw_prefill_draw_fence().is_some_and(|f| f.is_active(daa));
        let job = palw_attempt_job_v1(context, draw);
        let start = Instant::now();
        let run = base0_execute_for_attempt_v1(&model, &profile, &job, &prompt).unwrap();
        let micros = start.elapsed().as_micros();
        for (root, expected) in [(run.trace_root, trace), (run.output_root, output), (run.execution_root, execution)] {
            assert_eq!(root.to_string(), *expected, "divergence for {claim}");
        }
        let material = base0_material_encode_v1(&run).unwrap();
        println!("{claim}\t{}\t{}\t{:x}\t{micros}", run.generated_token_ids.len(), material.len(), Sha256::digest(&material));
    }
}
