//! Exercise a second proposal on the same test roster. Use the actual 135M
//! disclosure and container. No funds, no public authority and no network.
#[path = "testnet12_smol_limits.rs"]
mod limits;
#[path = "../../misaka/apps/cli/src/paid_submission/model_review.rs"]
mod model_review;
use super::*;
use kaspa_consensus_core::{
    palw_producer_v2::palw_producer_class_hold_v1,
    palw_qf1::{ROLES, ReadoutMetadata},
    palw_state_v2::{palw_bond_headroom_v1, palw_bond_may_take_work_v2, palw_bond_producer_floor_shortfall_v1},
    palw_tb1::mad2_admission::{AdmissionProposal, registration},
    palw_tir_container_v1::palw_tir_bound_container_v1,
};
use std::collections::BTreeSet;

pub(super) fn packets(params: &Params, s: &State, branch: u8) -> Vec<Transaction> {
    let bytes = include_bytes!("../../docs/evidence/palw/testnet12-fence-30835-rc1/registered-135m-291.json");
    super::super::testnet12_mad2_native::check(bytes, "d7aba98470179a4842b30406b5bf1eccad2219986f66af51da64b89723d42793");
    let d: Value = serde_json::from_slice(bytes).unwrap();
    let id = |key: &str| serde_json::from_value::<Hash64>(d[key].clone()).unwrap();
    let model = id("model");
    let artifact_root = id("inventoryRoot");
    let bound = palw_tir_bound_container_v1(s, model).unwrap();
    assert_eq!(d["container"]["containerRoot"], json!(bound.container_root));
    assert_eq!(d["container"]["boundDaa"], bound.bound_daa);
    assert_eq!(d["inventoryLeaves"], bound.inner_leaf_count);
    assert_eq!(s.class(&model).unwrap().artifact_root, artifact_root);
    let raw = d["description"]["hex64_program_disclosure_hex"].as_str().unwrap();
    let mut wire = vec![0; raw.len() / 2];
    faster_hex::hex_decode(raw.as_bytes(), &mut wire).unwrap();
    super::super::testnet12_mad2_native::check(&wire, d["disclosureSha256"].as_str().unwrap());
    let authority = s.mad2_admission_authority().unwrap();
    let daa = s.last_point().unwrap().daa_score + 1;
    let proposal = AdmissionProposal {
        proposal_id: label("second-offer", branch),
        model,
        artifact_root,
        registration_ref: registration::hex64_registration_ref(model, artifact_root, bound.container_root, &wire),
        readout: ReadoutMetadata { manifest: bound.container_root, final_norm: u16::MAX, scales: [Hash64::default(); ROLES] },
        descriptor: id("descriptor"),
        kernel_contract: registration::active_kernel(params, daa).unwrap(),
        measurement_ref: None,
        policy: authority.policy,
        policy_version: authority.version,
        generation: s.next_admission_generation(model, daa).unwrap(),
        deadline_exclusive: s.mad2_generation(authority.block).unwrap().3,
    };
    assert_eq!(proposal.generation, 1);
    assert!(registration::open_registered_hex64(&proposal, s, &wire, params, daa).is_some());
    assert!(registration::open_registered_hex64(&proposal, s, &wire[1..], params, daa).is_none());
    vec![carrier(proposal.evidence_payload().unwrap()), carrier([registration::HEX64_TAG.as_slice(), &wire].concat())]
}

// A migrated genesis market may authorize mining without a live decision.
// Check only the model prerequisites for a registered paid EXEC, using the
// same ledger at two DAA values. This is not a close or a reservation.
fn paid_model_inputs(
    params: &Params,
    tip: &State,
    id: Hash64,
    daa: u64,
    decisions: &[(Hash64, Hash64, bool)],
    disclosures: &[Vec<u8>],
) -> Value {
    let cut = params.palw_current_protocol_cut();
    let index = decisions.iter().position(|d| d.0 == id);
    let expected = index.filter(|&i| decisions[i].2);
    let tir = tip.tir_class_v1(&id).is_some();
    let bound = palw_tir_bound_container_v1(tip, id).map(|r| r.bound_daa);
    assert!(model_review::inspect(params, tip, Hash64::default(), daa, None).is_err());
    let mut reviews = Vec::new();
    for at in [daa, daa + 1] {
        let unsigned = model_review::inspect(params, tip, id, at, None).unwrap();
        assert_eq!(unsigned["registeredTir"], tir);
        assert_eq!(unsigned["containerBoundDaa"], json!(bound));
        assert!(unsigned["disclosureMatches"].is_null());
        assert!(unsigned["blockers"].as_array().unwrap().contains(&json!("DISCLOSURE_NOT_SUPPLIED")));
        assert_eq!(unsigned["effectiveYesBlock"], json!(expected.map(|i| decisions[i].1)));
        for (i, wire) in disclosures.iter().enumerate() {
            let tested = model_review::inspect(params, tip, id, at, Some(wire)).unwrap();
            assert_eq!(tested["disclosureMatches"], json!(expected.map(|j| i == j)));
            assert_eq!(tested["blockers"].as_array().unwrap().is_empty(), expected == Some(i));
            if expected == Some(i) {
                let truncated = model_review::inspect(params, tip, id, at, Some(&wire[..wire.len()-1])).unwrap();
                assert_eq!(truncated["disclosureMatches"], false);
                assert_eq!(truncated["blockers"], json!(["DISCLOSURE_REJECTED"]));
            }
        }
        reviews.push(unsigned);
        assert!(params.palw_ticket_qualified_panel_active_at(at));
        assert!(registration::registered_hex64_active(params, at));
        let receipt = tip.effective_admission_receipt_at_cut(id, at, cut);
        assert_eq!(receipt.as_ref().map(|r| r.0), expected.map(|i| decisions[i].1));
        if let Some((_, vote)) = receipt {
            assert!(vote.yes && vote.proposal.model == id);
            assert!(tip.model_mining_authorized_at_cut(id, at, cut) && tip.moe3_market(id).is_some());
            assert!(tir && bound.is_some_and(|start| start <= at));
            for (i, wire) in disclosures.iter().enumerate() {
                let opened = registration::open_registered_hex64(&vote.proposal, tip, wire, params, at);
                assert_eq!(opened.is_some(), Some(i) == expected);
            }
        }
    }
    json!({"reviews":reviews,"model":id,"tir":tir,"containerBoundDaa":bound,"effectiveYesAndMatchingDisclosure":expected.is_some()})
}

pub(super) fn review(
    params: &Params,
    original: &State,
    tip: &State,
    decisions: &[(Hash64, Hash64, bool)],
    disclosures: &[Vec<u8>],
) -> Value {
    assert_eq!(decisions.len(), 2);
    assert_eq!(disclosures.len(), decisions.len());
    assert_ne!(decisions[0].0, decisions[1].0);
    let PalwConsensusMode::ConsensusV2(b) = &params.palw_consensus_mode else { panic!() };
    let cut = params.palw_current_protocol_cut();
    let daa = tip.last_point().unwrap().daa_score;
    assert!(params.palw_common_admission_active_at(daa));
    let mut seen = BTreeSet::new();
    let mut rows = vec![];
    let registry: Value = serde_json::from_str(include_str!("../../docs/evidence/palw/devnet-seven-1216/registry.json")).unwrap();
    for item in registry["classes"].as_array().unwrap() {
        let id: Hash64 = serde_json::from_value(item["classId"].clone()).unwrap();
        assert!(seen.insert(id));
        assert_eq!(json!(tip.class(&id).unwrap().artifact_root), item["artifactRoot"]);
        assert!(!original.model_mining_authorized_at_cut(id, original.last_point().unwrap().daa_score, cut));
        let view = allocation::status(params, tip, id);
        let active = tip.model_mining_authorized_at_cut(id, daa, cut);
        assert_eq!(view["model"]["miningAuthorized"], active);
        assert_eq!(palw_producer_class_hold_v1(tip, id, daa, true, cut).is_none(), active);
        let vote = decisions.iter().find(|r| r.0 == id);
        if let Some(&(_, hash, yes)) = vote {
            let decision = tip.common_admission_decision(hash).unwrap();
            assert_eq!((decision.proposal.model, decision.yes), (id, yes));
            assert_eq!(view["model"]["latestDecision"]["block"], json!(hash));
            assert_eq!(view["model"]["latestDecision"]["yes"], yes);
            assert_eq!(tip.moe3_market(id).is_some(), yes);
            assert_eq!(active, yes);
            assert_eq!(tip.effective_admission_receipt_at_cut(id, daa, cut), yes.then_some((hash, decision)));
            for slot in 0..4 {
                let retained = tip.mad2_signed_admission_vote(hash, slot);
                assert_eq!(retained.is_some(), slot < 3);
                if let Some(r) = retained {
                    assert_eq!(r.decision(), &decision);
                }
            }
        } else {
            assert!(view["model"]["latestDecision"].is_null());
            assert_eq!(active, tip.moe3_legacy_market_migrated(id));
        }
        let inputs = paid_model_inputs(params, tip, id, daa, decisions, disclosures);
        rows.push(json!({"paidModelInputs":inputs,"name":item["label"],"vote":vote.map(|r|r.2),"authorized":active,"market":tip.moe3_market(id).is_some(),
            "migrationPending":tip.moe3_legacy_market_pending(id),"migrationComplete":tip.moe3_legacy_market_migrated(id)}));
    }
    assert_eq!(seen.len(), 7);
    assert!(decisions.iter().all(|row| seen.contains(&row.0)));
    // Never count a synthetic committee bond towards the available operators.
    let small = decisions[1].0;
    let owner = tip.class(&small).unwrap().registrant_bond.unwrap();
    let mut operators = BTreeSet::new();
    let mut declared = BTreeSet::new();
    for (k, row) in tip.bonds_iter() {
        if original.bond(k).is_none()
            || row.registered_daa > daa
            || !palw_bond_may_take_work_v2(row, b.state.min_collateral_sompi())
            || tip.bond_freeze_of_v1(k).is_some()
            || palw_bond_producer_floor_shortfall_v1(tip, &b.state, k, daa).is_some()
            || palw_bond_headroom_v1(tip, &b.state, k, daa, params.palw_settled_anchor_depth) == 0
            || row.collateral <= tip.bmr1_source(*k).map_or(0, |s| s.reserved)
        {
            continue;
        }
        operators.insert(row.operator_id);
        if row.capable_classes.contains(&small) {
            declared.insert(row.operator_id);
        }
    }
    let capacity = if decisions.iter().all(|r| r.2) { joint_limits(params, tip, decisions, disclosures) } else { Value::Null };
    json!({"capacity":capacity,"models":rows,"selectedDaa":daa,"stateRoot":tip.state_root(),"existingOperatorsWithBondRoom":operators.len(),
      "declaring135M":declared.len(),"registrant135MShortfall":palw_bond_producer_floor_shortfall_v1(tip,&b.state,&owner,daa)})
}

// Compare two minimum demands at the same selected state. Shared marker turns
// use max Mass. Verification work and material stock are additive even then.
fn joint_limits(params: &Params, tip: &State, decisions: &[(Hash64, Hash64, bool)], disclosures: &[Vec<u8>]) -> Value {
    use kaspa_consensus_core::palw_tb1::winner_capacity::ServiceVector;
    let daa = tip.last_point().unwrap().daa_score + 1;
    let root = tip.state_root();
    let mut scans = vec![];
    assert_eq!(disclosures.len(), 2);
    for (i, &(id, block, yes)) in decisions.iter().enumerate() {
        assert!(yes && tip.model_mining_authorized_at_cut(id, daa, params.palw_current_protocol_cut()));
        let (actual, receipt) = tip.effective_admission_receipt_at_cut(id, daa, params.palw_current_protocol_cut()).unwrap();
        assert_eq!(actual, block);
        assert!(registration::open_registered_hex64(&receipt.proposal, tip, &disclosures[1 - i], params, daa).is_none());
        let scan = limits::scan(params, tip, daa, &receipt.proposal, &disclosures[i]);
        if i == 0 {
            assert_eq!(scan, limits::review(params, tip, daa));
        }
        scans.push(scan);
    }
    let service = params.palw_winner_service_capacity_at(daa).unwrap();
    let stock = params.palw_winner_material_stock_at(daa).unwrap().min(params.palw_winner_court_clock.unwrap().network_stock_bytes);
    let (pending, assigned) = tip.winner_work_material_totals(daa).unwrap();
    let mut pairs = vec![];
    for (a, b) in [(0, 0), (0, 1), (1, 1)] {
        let mut bytes = 0u64;
        let mut rate = ServiceVector::default();
        let mut ready = true;
        for i in [a, b] {
            let row = &scans[i]["samples"][0];
            assert_eq!(row["tokens"], 1);
            let Some(n) = row["lowerBound"]["minimum"]["stockBytes"].as_u64() else {
                ready = false;
                break;
            };
            bytes = bytes.checked_add(n).unwrap();
            let cost: ServiceVector = serde_json::from_value(row["lowerBound"]["minimum"]["service"].clone()).unwrap();
            rate.compute_mass = rate.compute_mass.max(cost.compute_mass);
            rate.transient_mass = rate.transient_mass.max(cost.transient_mass);
            rate.verification_units = rate.verification_units.checked_add(cost.verification_units).unwrap();
        }
        if ready {
            let material = tip.check_winner_material_stock(daa, std::iter::once(bytes), Some(stock)).err();
            let work = tip.check_shared_winner_service_vector(daa, daa, rate, service).err();
            pairs.push(json!({"models":[a,b],"stockBytes":bytes,"service":rate,"stockRefusal":material,"serviceRefusal":work}));
        } else {
            pairs.push(json!({"models":[a,b],"notEvaluated":"one-token individual demand refused"}));
        }
    }
    assert_eq!(tip.state_root(), root);
    json!({"daa":daa,"scans":scans,"oneTokenPairs":pairs,"pendingBytes":pending.to_string(),"assignedBytes":assigned.to_string(),
        "scope":"Ordinary registered models, effective votes, zero additional context bytes. Hypothetical overlap, not an admission quote, reservation or Job."})
}
