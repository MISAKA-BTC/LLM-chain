//! Offline replay of a four-node RC3 header intersection and live template
//! observations. Does not create a Job or assert that any EXEC was scheduled.
#[path = "../../misaka/apps/cli/src/paid_submission/candidate_view.rs"]
mod candidate_view;
use candidate_view::View;
use kaspa_consensus_core::{
    Hash64,
    hashing::header::hash,
    header::Header,
    palw_tb1::freeze::{Tb1MiningPurpose, Tb1MiningRound},
};
use serde_json::{Value, json};

fn id(value: &Value) -> Hash64 {
    serde_json::from_value(value.clone()).unwrap()
}

fn ids(value: &Value) -> Vec<Hash64> {
    serde_json::from_value(value.clone()).unwrap()
}

fn main() {
    let input: Value = serde_json::from_slice(&std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap()).unwrap();
    let saved: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-room-580.json")).unwrap();
    let scores = saved["selectedScores"].as_array().unwrap();
    let history = input["history"].as_array().unwrap();
    assert_eq!(history.len(), scores.len());
    assert_eq!(history.len(), 269);
    let headers: Vec<_> = history
        .iter()
        .zip(scores)
        .map(|(row, score)| {
            let rpc: kaspa_rpc_core::RpcHeader = serde_json::from_value(row["header"].clone()).unwrap();
            let expected = rpc.hash;
            let header = Header::try_from(rpc).unwrap();
            assert_eq!(expected, hash(&header));
            assert_eq!(*score, json!([expected, header.blue_score, header.daa_score, header.timestamp]));
            header
        })
        .collect();

    let mut multi = 0;
    let mut flat = 0;
    let mut jumps = vec![];
    for (pair, row) in headers.windows(2).zip(&history[1..]) {
        let (parent, child) = (&pair[0], &pair[1]);
        let head = (parent.hash, parent.blue_score, parent.daa_score);
        assert_eq!(id(&row["selected"]), parent.hash);
        let mut parents = child.direct_parents().to_vec();
        parents.reverse();
        let view = View::new(parent.hash, child.daa_score, parents);
        let checked = view.exec(head, child, &view).unwrap();
        let (blue, daa) = checked.clock;
        let schedule = Tb1MiningRound {
            chain_id: [0; 64],
            roster_root: [0; 64],
            role_epoch: 1,
            logical_round: 0,
            purpose: Tb1MiningPurpose::Exec,
            schedule_id: [0; 64],
            close_blue_score: blue,
            release_from_daa: daa + 1,
            deadline_exclusive_daa: daa + 10,
        };
        assert!(schedule.accepts_exec_close_at(blue, daa));
        assert!(!schedule.accepts_exec_close_at(blue, daa + 1));
        if daa == parent.daa_score {
            flat += 1;
        }
        let single = View::new(parent.hash, daa, vec![parent.hash]);
        if child.direct_parents().len() > 1 {
            multi += 1;
            assert_ne!(single, view);
            assert!(view.exec(head, child, &single).is_none());
            assert!(single.exec(head, child, &single).is_none());
        }
        if blue > parent.blue_score + 1 {
            assert!(!schedule.accepts_exec_close_at(parent.blue_score + 1, daa));
            jumps.push(json!([parent.blue_score, blue, child.direct_parents().len()]));
        }
        let mut other = child.clone();
        other.palw_state_root = if child.palw_state_root == Hash64::default() { parent.hash } else { Hash64::default() };
        assert_ne!(view.exec(head, &other, &view), Some(checked));
    }
    let views = input["views"].as_array().unwrap();
    assert_eq!(views.len(), 4);
    for row in views {
        assert_eq!(*row, views[0]);
        let point = &row["point"];
        let candidate = &row["candidate"];
        let head = (id(&point["block"]), point["blue"].as_u64().unwrap(), point["daa"].as_u64().unwrap());
        let view = View::new(head.0, point["virtualDaa"].as_u64().unwrap(), ids(&row["parents"]));
        // Only fields used by View::exec were retained for the unmined template.
        let mut projected = Header::from_precomputed_hash(Hash64::default(), ids(&candidate["parents"]));
        projected.blue_score = candidate["blue"].as_u64().unwrap();
        projected.daa_score = candidate["daa"].as_u64().unwrap();
        projected.palw_state_root = id(&candidate["palwStateRoot"]);
        assert!(view.exec(head, &projected, &view).is_some());
    }
    println!(
        "{}",
        json!({"headers":headers.len(), "edges":headers.len()-1, "flatDaa":flat, "multipleParents":multi,
        "blueJumps":jumps,"matchingTemplateViews":views.len()})
    );
}
