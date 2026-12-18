//! Read committed T12 1.7B owner reservations. Arguments: profile native.json car0 car1 car2 [car3].
//! No mutation of captured state. A release-axis replay on a clone is not a chain transition.
mod testnet12_mad2_native;
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_bond_budget_v1::PalwBudgetVectorV1,
    palw_mode_v2::PalwConsensusMode,
    palw_user_status_v1::{palw_bond_budget_json_v1, palw_claim_budget_json_v1},
    palw_user_views_v1::palw_bond_key_text_v1,
};
use serde_json::{Value, json};
use testnet12_mad2_native::{check, cold, native_header};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let profile = std::fs::read(args.next().unwrap()).unwrap();
    check(&profile, "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9");
    let params = palw_t12_shipped_params().override_params(serde_json::from_slice(&profile).unwrap()).unwrap();
    let PalwConsensusMode::ConsensusV2(v2) = &params.palw_consensus_mode else { panic!() };
    let cfg = &v2.state;
    let d: Value = serde_json::from_slice(&std::fs::read(args.next().unwrap()).unwrap()).unwrap();
    let parent = native_header(&d["header"]);
    let child = native_header(&d["child"]);
    assert!(child.direct_parents().contains(&parent.hash));
    let cp = &d["sample"]["cp"];
    assert_eq!(cp["block"], json!(parent.hash));
    assert_eq!(cp["daa"], parent.daa_score);
    assert_eq!(cp["blue"], parent.blue_score);
    assert_eq!(cp["palwCommitment"], json!(parent.palw_state_root));
    assert_eq!(cp["utxoCommitment"], json!(parent.utxo_commitment));
    let now = cp["nowDaa"].as_u64().unwrap();
    assert_eq!(now, cp["virtualDaa"].as_u64().unwrap().max(parent.daa_score + 1));
    let car = &d["carriage"];
    assert_eq!(car["parent"], cp["block"]);
    assert_eq!(car["root"], json!(child.palw_state_root));
    let paths: Vec<_> = args.collect();
    assert!(matches!(paths.len(), 3 | 4));
    let bytes = std::fs::read(&paths[0]).unwrap();
    assert_eq!(car["bytes"], bytes.len());
    check(&bytes, car["sha256"].as_str().unwrap());
    for path in &paths[1..] {
        assert!(std::fs::read(path).unwrap() == bytes);
    }
    let state = cold(&params, &bytes, child.palw_state_root);
    let pt = state.last_point().unwrap();
    assert_eq!((pt.block, pt.daa_score, pt.blue_score), (parent.hash, parent.daa_score, parent.blue_score));
    let terms: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-smol-assignment-funding-23792.json")).unwrap();
    let model: Hash64 = serde_json::from_value(terms["modelClass"].clone()).unwrap();
    let bond = state.class(&model).unwrap().registrant_bond.unwrap();
    assert_eq!(palw_bond_key_text_v1(&bond), terms["registrantBond"]);
    let current = &d["sample"]["admission"]["model"];
    assert_eq!(current["activeContainerRegistrantBond"], terms["registrantBond"]);
    assert_eq!(current["model"], terms["modelClass"]);
    let book = state.bond_budget().unwrap();
    let owner = book.bond_row(&bond).unwrap();
    let mut total = PalwBudgetVectorV1::ZERO;
    let mut rows = Vec::new();
    for (id, row) in &book.claims {
        if row.bond != bond || !row.in_window {
            continue;
        }
        total = total.checked_add(row.reserved).unwrap();
        let view = palw_claim_budget_json_v1(&state, cfg, id, now).unwrap();
        let material: Vec<_> = book
            .material_income
            .values()
            .filter(|m| m.income() == Some(*id))
            .map(|m| json!({"root":m.root,"amount":m.amount,"release":m.release()}))
            .collect();
        rows.push(json!({"view":view, "accepted":row.accepted_daa,
            "releaseIndexed":book.releases.contains(&(row.reuse_not_before,*id)), "material":material}));
    }
    assert_eq!(total, owner.window);
    let mut scratch = book.clone();
    scratch.release_due(now, &mut Vec::new());
    let after = scratch.bond_row(&bond).unwrap();
    let claims: Vec<_> = state
        .claims_iter()
        .map(|(id, r)| {
            json!({"id":id,"accepted":r.accepted_daa,
        "class":r.class_id,"phase":format!("{:?}",r.phase),"producer":r.bond==bond,
        "panel":state.panel(id).is_some_and(|panel| panel.seats.iter().any(|s| s.bond == bond))})
        })
        .collect();
    let queues: Vec<_> = state
        .pending_payouts_iter()
        .filter(|(k, _)| state.bond_budget_native_queue_income_v1(**k, &bond).is_some())
        .map(|(k, v)| json!({"id":k,"amount":v.amount}))
        .collect();
    println!(
        "{}",
        json!({"block":pt.block,"child":child.hash,"daa":pt.daa_score,"carriage":car,"copies":paths.len(),
        "owner":palw_bond_budget_json_v1(&state,cfg,&bond,now).unwrap(), "rows":rows,"claims":claims,"queues":queues,
        "windowDaa":cfg.bond_budget().unwrap().policy.window_daa,
        "windowAfterReleaseOnly":after.window.reward_sompi,"heldAfterReleaseOnly":scratch.withdrawal_holds(&bond,now),
        "withdrawalWindow":book.window_holds(&bond,now),"withdrawalLiability":book.liability_holds(&bond,now)})
    );
}
