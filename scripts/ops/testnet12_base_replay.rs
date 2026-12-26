//! Offline only. Input is the checked --legacy-headers output of testnet12_income_window.
//! No operator keys, signing or receipt submission.
use kaspa_consensus_core::{
    config::params::palw_t12_shipped_params, palw_attempt_v2::palw_attempt_job_v1, palw_backend::PalwExecutionBackendV1,
    palw_mode_v2::PalwConsensusMode,
};
use misaka_palw_base0::{backend::Base0Backend, classes::resolve_class_v1, rc::palw_rc_base0_artifact_root_v1};
use serde_json::{Value, json};

fn main() {
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let root = palw_rc_base0_artifact_root_v1().unwrap();
    let backend = Base0Backend::new(resolve_class_v1(&bundle.court, bundle.base_class_id, root, &[]).unwrap())
        .with_step_ladder_cap(bundle.court.max_step_leaf_count())
        .with_prompt_ids_form(params.palw_prompt_ids_form_v1());
    let data: Value = serde_json::from_reader(std::io::stdin().lock()).unwrap();
    let rows = data["legacyDuties"]["jobs"].as_object().unwrap();
    assert!(!rows.is_empty());
    for (id, row) in rows {
        assert_eq!(row["class"], json!(bundle.base_class_id));
        assert_eq!(row["artifact"], json!(root));
        assert_eq!(row["freePrompt"], false);
        assert_eq!(row["heldToFinal"], false);
        let draw = params.palw_prefill_draw_active_at(row["sourceDaa"].as_u64().unwrap());
        assert_eq!(row["prefillDraw"], draw);
        let (canonical, prompt) = backend.job_for_anchor(serde_json::from_value(row["baseAnchor"].clone()).unwrap()).unwrap();
        let job = palw_attempt_job_v1(canonical, draw);
        let replay = backend.execute_for_verdict(&job, &prompt).unwrap();
        assert_eq!(json!(replay.execution_root), row["execution"], "execution {id}");
        assert_eq!(json!(replay.trace_root), row["trace"], "trace {id}");
        assert_eq!(json!(replay.output_root.unwrap()), row["output"], "output {id}");
        println!("{}", json!({"claim":id,"job":job.job_id,"source":row["header"],"matched":true}));
    }
}
