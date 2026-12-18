//! Reconstruct legacy operator duties on the committed parent, using the
//! claim's own header even when its actual acceptance was on a later block.
use super::testnet12_mad2_native::native_header;
use kaspa_consensus_core::{
    config::params::Params,
    hashing::header::{hash, pre_pow_hash_64},
    palw_attempt_v2::{palw_job_anchor_v1, palw_network_domain_v2_for, palw_nonce_bucket_v1},
    palw_audit_door_v1::{palw_audit_on_turn_v1, palw_capacity_audit_candidates_v1},
    palw_state_v2::{PalwChainStateV2, PalwStateParamsV2},
    palw_user_views_v1::palw_bond_key_text_v1 as bond,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn duties(
    params: &Params,
    cfg: &PalwStateParamsV2,
    state: &PalwChainStateV2,
    now: u64,
    copies: usize,
    inputs: &[BTreeMap<String, Value>],
) -> Value {
    assert_eq!(copies, inputs.len());
    let source = &inputs[0];
    assert!(inputs.iter().all(|i| i == source));
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let mut operators = BTreeMap::new();
    let mut jobs = BTreeMap::new();
    let mut blocks = BTreeSet::new();
    for me in cfg.capacity_audit_operators() {
        let mut candidates = BTreeMap::new();
        for row in palw_capacity_audit_candidates_v1(state, cfg, me) {
            let id = row.claim_id.to_string();
            let on_turn = palw_audit_on_turn_v1(&row, me, now);
            assert!(candidates.insert(id.clone(), on_turn).is_none());
            if jobs.contains_key(&id) {
                continue;
            }
            let job = &row.job;
            let key = job.accepted_block.to_string();
            let header = native_header(&source[&key]);
            assert_eq!(hash(&header), job.accepted_block);
            blocks.insert(key);
            let original = state.claim(&row.claim_id).unwrap();
            let bucket = palw_nonce_bucket_v1(header.nonce);
            let anchor = palw_job_anchor_v1(domain, pre_pow_hash_64(&header), job.class_id, &row.producer.0, bucket);
            jobs.insert(
                id,
                json!({
                    "producer":bond(&row.producer),"class":job.class_id,"licensed":row.licensed_daa,
                    "required":row.k_aud,"received":row.receipted.iter().map(bond).collect::<Vec<_>>(),
                    "header":header.hash,"sourceDaa":header.daa_score,"sourceBlue":header.blue_score,
                    "acceptedDaa":original.accepted_daa,"acceptedBlue":original.accepted_blue_score,
                    "retainedUntil":original.trace_retention_daa,"baseAnchor":anchor,"bucket":bucket,
                    "prefillDraw":params.palw_prefill_draw_active_at(header.daa_score),
                    "artifact":job.artifact_root,"heldToFinal":job.held_to_final,"freePrompt":job.free_prompt,
                    "execution":job.execution_root,"trace":job.trace_root,"output":job.output_root
                }),
            );
        }
        assert!(operators.insert(bond(me), candidates).is_none());
    }
    assert!(blocks.iter().eq(source.keys()));
    json!({"operators":operators,"jobs":jobs,"replayed":false})
}
