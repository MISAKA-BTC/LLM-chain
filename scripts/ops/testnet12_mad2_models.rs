//! Read-only audit of the ordinary or RC3 Testnet12 registry before first enrollment.
//! Usage: audit [--smol-limits | --paid-review | --paid-materials declarations/] profile.json data.json car0.bin car1.bin [car2.bin] car3.bin
//! RPC observations at the child are reported separately from its authenticated parent.
//! Never infers worker readiness, possession of a key, or an effective vote.
#[path = "../../misaka/apps/cli/src/paid_submission/model_review.rs"]
mod model_review;
mod testnet12_mad2_native;
mod testnet12_smol_limits;
mod testnet12_paid_materials;
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_admission_v2::{PalwAdmissionV2Error, check_palw_producer_entitlement_v2},
    palw_attempt_v2::PalwAttemptUnsignedV2,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwConsensusObjectV2 as Object, palw_bond_headroom_v1, palw_bond_may_take_work_v2, palw_bond_producer_floor_shortfall_v1,
    },
    palw_tb1::mad2_admission::registration,
    palw_tir_container_v1::{palw_tir_bound_container_v1, palw_tir_container_registrant_v1},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use testnet12_mad2_native::{check, cold, native_header};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next().unwrap();
    let limits = first == "--smol-limits";
    let materials = (first == "--paid-materials").then(|| std::path::PathBuf::from(args.next().unwrap()));
    let paid = first == "--paid-review" || materials.is_some();
    let profile = std::fs::read(if limits || paid { args.next().unwrap() } else { first }).unwrap();
    let overlay: Value = serde_json::from_slice(&profile).unwrap();
    let rc3 = overlay.get("palw_mad2_first").is_some();
    let pin = if rc3 {
        "4c0b41eb0a59eef38c841be0a83dd270a967b6b1af5f452c9c0c94091021a9ed"
    } else {
        "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9"
    };
    check(&profile, pin);
    let p = palw_t12_shipped_params().override_params(serde_json::from_slice(&profile).unwrap()).unwrap();
    let PalwConsensusMode::ConsensusV2(b) = &p.palw_consensus_mode else { panic!() };
    let reference: Value = serde_json::from_str(include_str!("../../docs/evidence/palw/devnet-seven-1216/registry.json")).unwrap();
    let raw = std::fs::read(args.next().unwrap()).unwrap();
    let data: Value = serde_json::from_slice(&raw).unwrap();
    let peers = data["identities"].as_array().unwrap();
    let mut seen = BTreeSet::new();
    assert_eq!(p.palw_mad2_first.is_some(), rc3);
    assert!(peers.len() == 4 || (!rc3 && peers.len() == 3));
    let network = if rc3 {
        json!({"genesis":p.genesis.hash.to_string(), "params":p.consensus_params_id().to_string(),
               "schedule":p.consensus_schedule_id().to_string()})
    } else {
        reference["checkpoint"].clone()
    };
    for who in peers {
        for k in ["params", "schedule", "genesis"] {
            assert_eq!(who[k], network[k]);
        }
        let peer = who["peer"].as_str().unwrap();
        assert!(!peer.is_empty() && seen.insert(peer));
    }
    assert_eq!(data["headers"].as_array().unwrap().len(), 2);
    let parent = native_header(&data["headers"][0]);
    let child = native_header(&data["headers"][1]);
    assert!(child.direct_parents().contains(&parent.hash));
    for (point, h) in [("parent", &parent), ("child", &child)] {
        let a = &data[point];
        assert_eq!(a["block"], json!(h.hash));
        assert_eq!(a["daa"], h.daa_score);
        assert_eq!(a["blue"], h.blue_score);
        assert_eq!(a["palwCommitment"], json!(h.palw_state_root));
        assert_eq!(a["utxoCommitment"], json!(h.utxo_commitment));
    }
    assert_eq!(data["child"]["parent"], json!(parent.hash));
    let car = &data["carriage"];
    assert_eq!(car["parent"], json!(parent.hash));
    assert_eq!(car["root"], json!(child.palw_state_root));
    let mut inputs: usize = 0;
    let mut bytes = Vec::new();
    for arg in args {
        let body = std::fs::read(arg).unwrap();
        assert_eq!(car["bytes"], body.len());
        check(&body, car["sha256"].as_str().unwrap());
        if inputs == 0 {
            bytes = body;
        } else {
            assert!(body == bytes);
        }
        inputs += 1;
    }
    assert_eq!(peers.len(), inputs);
    let state = cold(&p, &bytes, child.palw_state_root);
    let pt = state.last_point().unwrap();
    assert_eq!((pt.block, pt.daa_score, pt.blue_score), (parent.hash, parent.daa_score, parent.blue_score));
    let rpc = &data["root"];
    assert_eq!(rpc["selectedBlock"], json!(child.hash));
    assert_eq!(rpc["selectedDaa"], child.daa_score);
    assert_eq!(rpc["authorityEnrolled"], false);
    assert_eq!(rpc.get("authority"), Some(&Value::Null));
    assert!(state.mad2_admission_authority().is_none());
    assert_eq!(rpc["kind"], "palwMad2Admission");
    assert!(rpc["nowDaa"].as_u64().unwrap() > child.daa_score);
    let daa = child.daa_score;
    state.check_mad2_first(p.palw_mad2_first).unwrap();
    if let Some(stage) = p.palw_mad2_first {
        assert_eq!(stage.activation_daa, 32101);
        assert!(parent.daa_score >= stage.activation_daa && stage.accepts(daa));
        assert_eq!(state.mad2_first_boundary().unwrap(), Some(stage));
        let admission = kaspa_consensus_core::palw_tb1::mad2_first::enrollment_profile(&p, &state, daa).unwrap().unwrap();
        assert_eq!(Some(admission.service_until_exclusive), stage.end());
    }
    let genesis: BTreeMap<_, _> = b
        .genesis_objects
        .iter()
        .filter_map(|obj| match obj {
            Object::ClassRegistered { class_id, artifact_root, .. }
            | Object::ClassRegisteredTirV1 { class_id, artifact_root, .. }
            | Object::ClassRegisteredGenV1 { class_id, artifact_root, .. } => Some((*class_id, *artifact_root)),
            _ => None,
        })
        .collect();
    assert_eq!(genesis.len(), 3);
    let mut models = vec![];
    let mut ids = BTreeSet::new();
    let floor = b.state.min_collateral_sompi();
    let rpc_models = data["models"].as_array().unwrap();
    assert_eq!(rpc_models.len(), 7);
    let cut = p.palw_current_protocol_cut();
    // Only on-chain necessary conditions. This is not a seat draw or a UTXO check.
    let bonds: Vec<_> = state
        .bonds_iter()
        .filter(|(key, bond)| {
            bond.registered_daa <= pt.daa_score
                && palw_bond_may_take_work_v2(bond, floor)
                && state.bond_freeze_of_v1(key).is_none()
                && palw_bond_producer_floor_shortfall_v1(&state, &b.state, key, daa).is_none()
                && palw_bond_headroom_v1(&state, &b.state, key, daa, p.palw_settled_anchor_depth) > 0
                && bond.collateral > state.bmr1_source(**key).map_or(0, |s| s.reserved)
        })
        .collect();
    let operators = bonds.iter().map(|(_, b)| b.operator_id).collect::<BTreeSet<_>>();
    let mut decl = BTreeSet::new();
    for item in reference["classes"].as_array().unwrap() {
        let id: Hash64 = serde_json::from_value(item["classId"].clone()).unwrap();
        assert!(ids.insert(id));
        let r = rpc_models.iter().find(|m| m["model"] == item["classId"]).unwrap();
        assert_eq!(r["miningAuthorized"], false);
        assert_eq!(r.get("effectiveAdmissionYes"), Some(&Value::Null));
        let row = state.class(&id).unwrap();
        assert_eq!(json!(row.artifact_root), item["artifactRoot"]);
        assert_eq!(row.registered_daa, item["registeredDaa"]);
        decl.clear();
        let mut direct = BTreeSet::new();
        let mut dormant = 0;
        for &(key, bond) in &bonds {
            if bond.capable_classes.contains(&id) {
                decl.insert(bond.operator_id);
            }
            // Exercise only the legacy direct admission predicate. These unsigned,
            // incomplete values are never sent or used as a claim or award.
            let zero = Hash64::default();
            let probe = PalwAttemptUnsignedV2 {
                version: 2,
                network_domain: zero,
                challenge: zero,
                class_id: id,
                executor_bond: key.0,
                executor_pubkey: bond.pubkey.clone(),
                operator_id: bond.operator_id,
                artifact_root: row.artifact_root,
                trace_root: zero,
                output_root: zero,
                pwu: 0,
                trace_manifest_root: zero,
                trace_chunk_count: 0,
                trace_retention_daa: 0,
                execution_root: zero,
            };
            match check_palw_producer_entitlement_v2(&state, &probe) {
                Ok(()) => {
                    direct.insert(bond.operator_id);
                }
                Err(PalwAdmissionV2Error::ClassDormant { class_id: x, .. }) if x == id => dormant += 1,
                Err(err) => panic!("unexpected direct entitlement rejection: {err:?}"),
            }
        }
        let market = genesis.get(&id).map(|root| {
            assert_eq!(*root, row.artifact_root);
            state.check_admission_genesis_market(id, *root, p.palw_current_protocol_active_at(daa)).is_ok()
        });
        let tir = state.tir_class_v1(&id);
        let bound = palw_tir_bound_container_v1(&state, id);
        let active = palw_tir_container_registrant_v1(&state, &id).unwrap();
        if rc3 {
            // The RPC view names the child. Count a binding only when the
            // restored parent already has the same inventory, owner and container.
            let inventory = kaspa_consensus_core::palw_artifact_identity_v1::palw_registered_inventory_root_v1(&state, &id);
            let registrant = active.map(|(key, _)| kaspa_consensus_core::palw_user_views_v1::palw_bond_key_text_v1(key));
            let binding = bound.as_ref().map(|v| json!({"containerRoot":v.container_root, "boundDaa":v.bound_daa}));
            assert_eq!(r.get("registeredTirInventoryRoot"), Some(&json!(inventory.map(|v| v.hash()))));
            assert_eq!(r.get("activeContainerRegistrantBond"), Some(&json!(registrant)));
            assert_eq!(r.get("containerBinding"), Some(&json!(binding)));
            assert!(matches!(
                kaspa_consensus_core::palw_producer_v2::palw_producer_class_hold_v1(
                    &state,
                    id,
                    daa,
                    p.palw_common_admission_active_at(daa),
                    cut
                ),
                Some(kaspa_consensus_core::palw_producer_v2::PalwProducerClassHoldV1::MiningAuthorityNotEnrolled)
            ));
        }
        let bond = active.map(|(key, owner)| {
            json!({
            "meetsWorkFloor":palw_bond_may_take_work_v2(owner,floor),
            "producerFloorShortfall":palw_bond_producer_floor_shortfall_v1(&state,&b.state,key,daa),
            "workHeadroom":palw_bond_headroom_v1(&state,&b.state,key,daa,p.palw_settled_anchor_depth).to_string()
            })
        });
        let prim =
            tir.map(|rec| p.palw_tir_v1_fence().is_some_and(|f| f.activation.is_active(daa) && f.prim_set_id == rec.prim_set_id));
        models.push(json!({
        "model":id,"name":item["label"],"registeredDaa":row.registered_daa,"status":format!("{:?}",row.status),
        "directEntitlementOperatorIds":direct.len(),"directDormantRejections":dormant,"declaredCapableOperatorIds":decl.len(),
        "genesisMarketEligible":market,"hasRegistrantBond":row.registrant_bond.is_some(),"activeRegistrant":bond,
        "programValid":tir.map(|rec|rec.check_program_v1().is_ok()),"activePrimSetMatches":prim,
        "containerBoundDaa":bound.map(|r|r.bound_daa),
        "registeredMarketCheck":tir.map(|_|state.check_registered_hex64_market(id).is_ok()),
        "migrationPending":state.moe3_legacy_market_pending(id),"migrationCompleted":state.moe3_legacy_market_migrated(id),
        "migrationWaitingClaim":state.moe3_migration_waiting_claim(id),
        "moe3Exists":state.moe3_market(id).is_some(),"stopped":state.common_model_stopped(id),
        "effectiveYes":state.effective_admission_at_cut(id,daa,cut).map(|v|v.yes),
        "miningAuthorized":state.model_mining_authorized_at_cut(id,daa,cut)
        }));
    }
    assert_eq!(ids.len(), 7);
    assert_eq!(ids, state.class_ids().into_iter().collect());
    assert!(genesis.keys().all(|id| ids.contains(id)));
    let mut report = json!({
    "time":data["time"],"peers":inputs,"parent":data["parent"],"child":data["child"],"carriage":car,
    "childRpc":{"enrolled":false,"authorized":0,"models":7},
    "parentStateAtChildDaa":{"enrolled":false,"commonActive":p.palw_common_admission_active_at(daa),"currentProtocol":p.palw_current_protocol_active_at(daa),
    "registeredHex64":registration::registered_hex64_active(&p,daa),"activeKernel":registration::active_kernel(&p,daa).is_some(),"workFloor":floor,
    "totalBonds":state.bonds_iter().count(),"workFloorAndRoomBonds":bonds.len(),"workFloorAndRoomOperatorIds":operators.len(),
    "models":models}
    });
    if let Some(stage) = p.palw_mad2_first {
        report["firstEnrollment"] = json!({"profileSha256":pin,"stageId":stage.id().unwrap(),
            "activationDaa":stage.activation_daa,"deadlineExclusive":stage.end().unwrap(),
            "eligibleAtChildDaa":true,"matchingBindingViews":7,"producerHold":"MiningAuthorityNotEnrolled"});
    }
    if paid {
        assert!(rc3);
        let mut reviews = Vec::new();
        for id in ids {
            let inputs = model_review::inspect(&p, &state, id, daa, None).unwrap();
            let rpc = rpc_models.iter().find(|r| r["model"] == json!(id)).unwrap();
            assert_eq!(inputs["registeredTir"], !rpc["registeredTirInventoryRoot"].is_null());
            assert_eq!(inputs["activeContainerRegistrant"], !rpc["activeContainerRegistrantBond"].is_null());
            assert_eq!(inputs["containerBoundDaa"], rpc["containerBinding"]["boundDaa"]);
            assert_eq!(inputs["miningAuthorized"], rpc["miningAuthorized"]);
            assert_eq!(inputs["marketExists"], state.moe3_market(id).is_some());
            assert!(inputs["effectiveYesBlock"].is_null() && inputs["disclosureMatches"].is_null());
            assert!(inputs["blockers"].as_array().unwrap().contains(&json!("NO_EFFECTIVE_MODEL_YES")));
            reviews.push(inputs);
        }
        // The header may wrap the inner state root in a fork-choice commitment.
        report["reviewStateRoot"] = json!(state.state_root());
        report["paidReviews"] = json!(reviews);
    }
    if let Some(folder) = materials {
        report["materials"] = testnet12_paid_materials::check_materials(&state, &folder);
    }
    if limits {
        assert!(rc3);
        report["smolLimits"] = testnet12_smol_limits::review(&p, &state, daa);
    }
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
