//! Unsigned comparison against public genesis. Only artificial, historical anchors.
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_gc2::capacity_v1::CapacityAnchorV1,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2, palw_operator_id_v2},
    palw_tb1::{mad2_authority, mad2_first},
};
use serde_json::{Value, json};

fn decode(s: &Value) -> Vec<u8> {
    let text = s.as_str().unwrap();
    text.as_bytes().chunks_exact(2).map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap()).collect()
}

fn main() {
    let raw = std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap();
    let prior = palw_t12_shipped_params().override_params(serde_json::from_slice(&raw).unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-mad2-service-seats-public.json")).unwrap();
    let enrollment = decode(&manifest["mad2EnrollmentPayloadHex"]);
    let PalwConsensusMode::ConsensusV2(bundle) = &prior.palw_consensus_mode else { panic!("missing public genesis") };
    let mut cases = vec![];
    for (cut, parent) in [(30001, 1), (30002, 1), (30001, 2)] {
        let anchor = CapacityAnchorV1 {
            block: Hash64::from_u64_word(parent),
            daa_score: 30000,
            blue_score: 60000,
            palw_state: Hash64::from_u64_word(3),
        };
        let stage = mad2_first::FirstEnrollmentV1::new(&prior, cut, anchor).unwrap();
        let mut overlay: Value = serde_json::from_slice(&raw).unwrap();
        overlay["palw_mad2_first"] = json!(stage);
        let params = palw_t12_shipped_params().override_params(serde_json::from_value(overlay).unwrap()).unwrap();
        let p = mad2_first::carrier_profile(&params, cut).unwrap();
        let (marker, policy, _) = mad2_authority::assigned_payload(&enrollment, p.admission_plan, stage.network.as_bytes()).unwrap();
        assert_eq!(policy, p.policy_id);
        let terms = mad2_authority::enrolled_terms(&enrollment, p.admission_plan).unwrap();
        assert_eq!(terms, decode(&manifest["mad2TermsHex"]));
        let mut bindings = vec![];
        let mut seats = vec![];
        for (i, seat) in manifest["serviceSeats"].as_array().unwrap().iter().enumerate() {
            let bond = PalwBondKeyV2(serde_json::from_value(seat["bond"].clone()).unwrap());
            let owners: Vec<_> = bundle
                .genesis_objects
                .iter()
                .filter_map(|o| match o {
                    PalwConsensusObjectV2::BondRegistered { bond: registered, pubkey, operator_pubkey, .. } if *registered == bond => {
                        assert_eq!((pubkey.len(), operator_pubkey.len()), (2592, 2592));
                        Some(json!({"ownerKeyId":palw_operator_id_v2(pubkey),"operator":palw_operator_id_v2(operator_pubkey)}))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(owners.len(), 1);
            bindings.push(owners[0].clone());
            let ballot = &terms[84 + 2592 * i..84 + 2592 * (i + 1)];
            let msg = |profile| {
                mad2_authority::bond_consent_message(
                    profile,
                    stage.network.as_bytes(),
                    marker,
                    i as u64,
                    &bond,
                    ballot,
                    &decode(&seat["stopKeyHex"]),
                    &decode(&seat["resumeKeyHex"]),
                )
                .unwrap()
            };
            let mut altered = p;
            altered.service_bond_sompi += 1;
            assert_ne!(msg(p), msg(altered));
            seats.push(json!({"slot":i,"bond":bond.0,"message":Hash64::from_bytes(msg(p))}));
        }
        cases.push(json!({"stage":stage,"stageId":stage.id().unwrap(),"bindings":bindings,
            "review":{"seats":seats,"admissionPlan":p.admission_plan,"serviceBondSompi":p.service_bond_sompi,
                      "serviceUntilExclusive":p.service_until_exclusive,"evidenceWindowDaa":p.evidence_window_daa}}));
    }
    println!(
        "{}",
        json!({"genesis":prior.genesis.hash,"params":prior.consensus_params_id(),
                         "schedule":prior.consensus_schedule_id(),"cases":cases})
    );
}
