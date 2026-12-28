use super::*;
use crate::palw_tb1_holder::ready_fees::ReadyFees;
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn duty() -> PanelReplayDuty {
    PanelReplayDuty {
        chain: [1; 64],
        original: h(2),
        original_block: h(3),
        certificate: h(4),
        deadline: 100,
        duty: [5; 64],
        selected: vec![h(6)],
    }
}

#[test]
fn opening_inputs_are_independent_and_the_verifier_must_match_the_fee_plan() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let key = root.join("ready-fee.seed");
    fs::write(&key, [10; 32]).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let plan = json!({
        "maximum_fee_sompi": 10_000,
        "outpoints": [[null,null,null,null],[null,null,null,null]],
        "panel_material": {
            "public_request": true,
            "evaluation_filing_directory":"evidence",
            "original": h(2),
            "outpoints": [format!("{}:0",h(9)),format!("{}:1",h(9))],
            "evaluation_opening_fees":{
                "last_chunk":[format!("{}:2",h(9)),format!("{}:3",h(9))],
                "end":[format!("{}:4",h(9)),format!("{}:5",h(9))]
            }
        }
    });
    let open = |plan: &serde_json::Value| {
        fs::write(root.join("ready-fees.json"), serde_json::to_vec(plan).unwrap()).unwrap();
        ReadyFees::open(root)
    };
    let fees = open(&plan).unwrap().unwrap();
    let dir = root.join("evidence");
    fees.check_evaluation_target(h(2), &dir).unwrap();
    assert!(fees.check_evaluation_target(h(3), &dir).is_err());
    assert!(fees.check_evaluation_target(h(2), &root.join("other")).is_err());
    let material = fees.panel_material.as_ref().unwrap();
    let points = material.evaluation_openings.unwrap();
    assert_eq!(points.last_chunk.map(|p| p.index), [2, 3]);
    assert_eq!(points.end.map(|p| p.index), [4, 5]);
    assert_eq!(material.points.map(|p| p.index), [0, 1]);
    for i in [0, 1, 2, 3, 5] {
        let mut duplicate = plan.clone();
        duplicate["panel_material"]["evaluation_opening_fees"]["end"][0] = format!("{}:{i}", h(9)).into();
        assert!(open(&duplicate).is_err());
    }
    for (k, v) in [
        ("public_request", json!(false)),
        ("evaluation_filing_directory", json!(null)),
        ("original", json!(null)),
        ("retry_from_change", json!(true)),
        ("next_fee_pairs", json!([[format!("{}:6", h(9)), format!("{}:7", h(9))]])),
    ] {
        let mut bad = plan.clone();
        bad["panel_material"][k] = v;
        assert!(open(&bad).is_err(), "{k}");
    }
    assert!(fees.approval_points().is_none());
    let mut funded = plan.clone();
    funded["panel_material"]["evaluation_approval_fees"] = json!([format!("{}:6", h(9)), format!("{}:7", h(9))]);
    assert!(open(&funded).is_err());
    funded["material_only_genesis"] = json!(h(99));
    let approval = open(&funded).unwrap().unwrap();
    assert_eq!(approval.approval_points().unwrap().map(|p| p.index), [6, 7]);
    use crate::palw_tb1_holder::ready_fees::MaterialTask;
    assert!(matches!(fees.material_tasks()[..], [MaterialTask::Request]));
    assert!(matches!(approval.material_tasks()[..], [MaterialTask::Request, MaterialTask::EvaluationApproval]));
    for i in 0..=6 {
        let mut duplicate = funded.clone();
        duplicate["panel_material"]["evaluation_approval_fees"][1] = format!("{}:{i}", h(9)).into();
        assert!(open(&duplicate).is_err());
    }
    funded["panel_material"]["evaluation_opening_fees"] = json!(null);
    funded["panel_material"]["evaluation_filing_directory"] = json!(null);
    assert!(open(&funded).is_err());
    let mut plain = plan;
    plain["panel_material"]["evaluation_opening_fees"] = json!(null);
    plain["panel_material"]["evaluation_filing_directory"] = json!(null);
    assert!(open(&plain).unwrap().unwrap().check_evaluation_target(h(2), &dir).is_err());
}

#[test]
fn only_a_selected_answer_advances_to_end_and_reorg_rewinds_the_request() {
    let stage = |requested, answered| next_record(requested, answered).map(|r| r as u8);
    let none = [false, false];
    let last = [true, false];
    let both = [true, true];
    assert_eq!(stage(none, none), Some(2));
    assert_eq!(stage(last, none), None);
    assert_eq!(stage(last, last), Some(1));
    assert_eq!(stage(both, last), None);
    assert_eq!(stage(both, both), None);
    assert_eq!(stage(last, none), None);
    assert_eq!(stage(none, last), None);
    assert_eq!(stage([false, true], [false, true]), Some(2));
}

#[test]
fn newly_arrived_wait_is_bound_to_one_receipt_and_duty_and_never_competes_with_a_filing() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let draw = duty();
    let folder = root.join(draw.original.to_string());
    fs::create_dir(&folder).unwrap();
    let path = folder.join(format!("evaluation-{}.waiting", Hash64::from_bytes(draw.duty)));
    let lock = File::create(folder.join("evaluation.lock")).unwrap();
    assert!(waiting(root, &draw).unwrap().is_none());
    let exact = borsh::to_vec(&draw).unwrap();
    fs::write(&path, &exact).unwrap();
    lock.try_lock().unwrap();
    assert!(waiting(root, &draw).is_err());
    drop(lock);
    assert!(waiting(root, &draw).unwrap().is_some());
    for changed in [
        PanelReplayDuty { original_block: h(13), ..draw.clone() },
        PanelReplayDuty { deadline: 101, ..draw.clone() },
        PanelReplayDuty { selected: vec![h(17)], ..draw.clone() },
        PanelReplayDuty { certificate: h(19), ..draw.clone() },
    ] {
        assert!(waiting(root, &changed).is_err());
    }
    for suffix in ["candidate", "filing"] {
        let handoff = folder.join(format!("evaluation-{}.{suffix}", draw.original_block));
        fs::write(&handoff, [1]).unwrap();
        assert!(waiting(root, &draw).unwrap().is_none());
        fs::remove_file(handoff).unwrap();
    }
    let mut oversized = exact.clone();
    oversized.push(0);
    fs::write(&path, oversized).unwrap();
    assert!(waiting(root, &draw).is_err());
    fs::rename(&path, folder.join("other")).unwrap();
    symlink(folder.join("other"), path).unwrap();
    assert!(waiting(root, &draw).is_err());
}
