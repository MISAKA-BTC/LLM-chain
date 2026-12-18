//! Offline only. Replay the public pre-enrollment snapshot against the remote
//! miner library. Never build a block, load an operator key or submit work.
use misaka_palw_remote::template::{
    TemplateObservation, TemplatePolicy, TemplateRefusal, check_templates, producer_facts_from_wire_v1, recheck_before_submit,
    template_digest_v1,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn observation(row: &Value, i: usize) -> TemplateObservation {
    let h = &row["header"];
    let f = &row["data"][i]["facts"];
    let text = |k: &str| f[k].as_str().unwrap();
    let facts = producer_facts_from_wire_v1(
        text("chainPoint"),
        text("classId"),
        text("artifactRoot"),
        text("classTarget"),
        f["pwu"].as_u64().unwrap(),
        f["minTraceRetentionDaa"].as_u64().unwrap(),
        text("bondRegisteredPubkey"),
        text("notReadyReason"),
    )
    .unwrap();
    assert_eq!(h["daaScore"], f["daaScore"]);
    assert_eq!(h["daaScore"], row["cp"]["virtualDaa"]);
    assert_eq!(f["chainPoint"], row["cp"]["block"]);
    assert!(text("notReadyReason").contains("MAD2 authority is not enrolled at the selected parent"));
    TemplateObservation {
        node: row["who"]["peer"].as_str().unwrap().to_owned(),
        network_id: "testnet-12".into(),
        pruning_point: serde_json::from_value(h["pruningPoint"].clone()).unwrap(),
        version: serde_json::from_value(h["version"].clone()).unwrap(),
        pow_algo_id: serde_json::from_value(h["powAlgoId"].clone()).unwrap(),
        bits: serde_json::from_value(h["bits"].clone()).unwrap(),
        daa_score: h["daaScore"].as_u64().unwrap(),
        palw_state_root: serde_json::from_value(h["palwStateRoot"].clone()).unwrap(),
        parents: serde_json::from_value(h["parentsByLevel"][0].clone()).unwrap(),
        facts,
    }
}

fn main() {
    let rows: Vec<Value> = serde_json::from_reader(std::io::stdin().lock()).unwrap();
    let n = rows.len();
    assert!((3..=4).contains(&n));
    let mut models = BTreeSet::new();
    let mut results = vec![];
    for i in 0..7 {
        let actual: Vec<_> = rows.iter().map(|r| observation(r, i)).collect();
        let first = &actual[0];
        let digest = template_digest_v1(first);
        let daa = first.daa_score;
        assert!(models.insert(first.facts.class_id));
        assert!(actual.iter().all(|t| template_digest_v1(t) == digest && t.facts == first.facts));
        let policy = TemplatePolicy {
            min_agree: 2,
            max_template_age_daa: TemplatePolicy::DEFAULT_MAX_TEMPLATE_AGE_DAA,
            held_pubkey: first.facts.bond_pubkey.clone(),
            held_artifact_root: first.facts.artifact_root,
        };
        let hold = TemplateRefusal::NotReady(first.facts.not_ready_reason.clone());
        assert_eq!(check_templates(&actual, &policy, daa), Err(hold.clone()));
        // Isolate one negative respondent at a time. This in-memory
        // control is only for testing the voting and retry predicates.
        let mut control = actual.clone();
        for t in &mut control {
            t.facts.not_ready_reason.clear();
        }
        let reference = check_templates(&control, &policy, daa).unwrap();
        assert_eq!(reference.agreeing.len(), n);
        assert_eq!(recheck_before_submit(&reference, &actual, &policy, daa), Err(hold.clone()));
        for j in 0..n {
            let mut mixed = control.clone();
            mixed[j] = actual[j].clone();
            assert_eq!(check_templates(&mixed, &policy, daa), Err(hold.clone()));
            assert_eq!(recheck_before_submit(&reference, &mixed, &policy, daa), Err(hold.clone()));
        }
        results.push(json!({"model":first.facts.class_id,"templateDigest":digest,"observedHold":true,"singleDenialControls":n}));
    }
    println!("{}", json!(results));
}
