//! Unsigned admission-state probe using only the simulated first-enrollment branch.
//! No fee inputs, private keys, usable ballot, real proposal identifier or dispatch.
use super::{
    testnet12_mad2_fold::fold,
    testnet12_mad2_native::{check, cold, encode},
};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_mode_v2::PalwConsensusMode,
    palw_qf1::{ROLES, ReadoutMetadata},
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2 as State, Qf1TerminalUpdate, apply_delta_v2, revert_delta_v2},
    palw_tb1::mad2_admission::{AdmissionProposal, registration},
    palw_tir_container_v1::palw_tir_bound_container_v1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};

pub(super) fn probe(params: &Params, before: &State, enrolled: &State, header: &Value, isolated: bool) -> Value {
    let bytes = include_bytes!("../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json");
    check(bytes, "651696893bd17042a94bfb61902b1c0a621cf3de18749203f588b10b51bb631a");
    let candidate: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(candidate["network"], params.net.to_string());
    let id = |key: &str| serde_json::from_value::<Hash64>(candidate[key].clone()).unwrap();
    let label = |key: &[u8]| Hash64::from_bytes(Sha512::digest(key).into());
    let model = id("classId");
    let artifact_root = id("inventoryRoot");
    let bound = palw_tir_bound_container_v1(enrolled, model).unwrap();
    let input = candidate["programDisclosureHex"].as_str().unwrap();
    let mut wire = vec![0; input.len() / 2];
    faster_hex::hex_decode(input.as_bytes(), &mut wire).unwrap();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let last = *enrolled.last_point().unwrap();
    let authority = enrolled.mad2_admission_authority().unwrap();
    assert_eq!(authority.block, last.block);
    let network = palw_network_domain_v2_for(b"testnet-12", Some(params.genesis.hash)).as_bytes();
    let daa = last.daa_score + 1;
    let end = enrolled.mad2_generation(authority.block).unwrap().3;
    let cut = params.palw_current_protocol_cut();
    assert!(registration::registered_hex64_active(params, daa));
    let proposal = AdmissionProposal {
        proposal_id: label(b"MISAKA/offline/first-pair/smol/proposal"),
        model,
        artifact_root,
        registration_ref: registration::hex64_registration_ref(model, artifact_root, bound.container_root, &wire),
        readout: ReadoutMetadata { manifest: bound.container_root, final_norm: u16::MAX, scales: [Hash64::default(); ROLES] },
        descriptor: id("descriptor"),
        kernel_contract: registration::active_kernel(params, daa).unwrap(),
        measurement_ref: None,
        policy: authority.policy,
        policy_version: authority.version,
        generation: enrolled.next_admission_generation(model, daa).unwrap(),
        deadline_exclusive: end,
    };
    assert_eq!(proposal.generation, 1);
    // Only exercise the admission payload parser and transition. The empty
    // inputs and outputs intentionally cannot be used as funded transactions.
    let carrier = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
    let packets = |p: AdmissionProposal, data: &[u8]| {
        [carrier(p.evidence_payload().unwrap()), carrier([registration::HEX64_TAG.as_slice(), data].concat())]
    };
    let open = |state: &State, txs: &[Transaction], at| state.common_admission_update(txs, network, at, params, |_, _| false);
    let pair = packets(proposal, &wire);
    assert!(open(before, &pair, daa).is_none());
    assert!(open(enrolled, &pair[..1], daa).is_none());
    assert!(open(enrolled, &pair, end).is_none());
    assert!(open(enrolled, &packets(proposal, &wire[1..]), daa).is_none());
    for bad in [
        AdmissionProposal { generation: 2, ..proposal },
        AdmissionProposal { deadline_exclusive: end + 1, ..proposal },
        AdmissionProposal { descriptor: Hash64::default(), ..proposal },
        AdmissionProposal { kernel_contract: Hash64::default(), ..proposal },
    ] {
        assert!(open(enrolled, &packets(bad, &wire), daa).is_none());
    }
    let (marker, update) = open(enrolled, &pair, daa).expect("registered SmolLM2 opening not admitted");
    assert_eq!(marker, proposal.commitment(authority));
    assert!(matches!(update, Qf1TerminalUpdate::CommonOpening(_, registration::RegistrationOpening::RegisteredHex64)));
    let anchor = label(b"MISAKA/offline/first-pair/smol/opening");
    let point = PalwBlockContextV2 { block: anchor, daa_score: daa, blue_score: last.blue_score + 1, ..last };
    let (post, delta) = fold(params, enrolled, &point, header, &[], Some(update)).unwrap();
    let saved = cold(params, &encode(&post), post.state_root());
    let back = revert_delta_v2(&saved, &delta, &bundle.state).unwrap();
    assert!(encode(&back) == encode(enrolled));
    assert!(encode(&apply_delta_v2(&back, &delta, &bundle.state).unwrap()) == encode(&saved));
    assert!(open(&saved, &pair, daa + 1).is_none());
    assert_eq!(saved.common_admission_pending(anchor, daa), Some(proposal));
    assert_eq!(saved.common_admission_pending(anchor, end - 1), Some(proposal));
    assert!(saved.common_admission_pending(anchor, end).is_none());
    assert_eq!(saved.frozen_admission_authority(anchor), Some(authority));
    assert_eq!(saved.model_evidence_deadline(anchor), Some(end + 64));
    for slot in 0..4 {
        let duty = saved.mad2_ballot_duty(anchor, slot).unwrap();
        let (operator, bond, _, _) = enrolled.mad2_service_seat(authority.block, slot).unwrap();
        assert_eq!((duty.operator, duty.bond, duty.deadline_exclusive), (operator, bond, end));
        assert!(duty.yes_signature.is_none() && duty.no_signature.is_none());
    }
    assert!(saved.mad2_ballot_duty(anchor, 4).is_none());
    assert!(saved.effective_admission_at_cut(model, daa, cut).is_none());
    assert!(!saved.model_mining_authorized_at_cut(model, daa, cut));
    // Same view constructor and clock field as the consensus RPC. The last
    // two queries vary only the read clock, not the underlying saved state.
    use kaspa_consensus_core::{
        palw_user_status_v1::{PalwStatusViewV1, palw_status_view_checked_with_cut_v1},
        palw_user_views_v1::PalwUserViewClockV1,
    };
    let view = |state: &State, next_daa| {
        let clock = PalwUserViewClockV1 { next_daa, raw_depth: None, objective_offence: false };
        let key = PalwStatusViewV1::Mad2Admission(Some(model));
        let mut doc = palw_status_view_checked_with_cut_v1(state, &bundle.state, key, &clock, cut).unwrap().unwrap();
        doc["commonAdmissionActive"] = params.palw_common_admission_active_at(next_daa).into();
        doc
    };
    let initial = view(enrolled, daa);
    let voting = view(&saved, daa + 1);
    let last_vote = view(&saved, end - 1);
    let expired = view(&saved, end);
    assert!(initial["model"]["latestProposal"].is_null());
    assert_eq!(voting["model"]["pendingAdmissionAuthority"], initial["authority"]);
    for doc in [&voting, &last_vote] {
        assert_eq!(doc["model"]["latestProposal"]["state"], "VOTING");
        assert_eq!(doc["model"]["latestProposal"]["anchor"], json!(anchor));
        assert_eq!(doc["model"]["latestProposal"]["deadlineExclusive"], end);
        assert_eq!(doc["model"]["latestEvidenceUntilExclusive"], end + 64);
    }
    assert_eq!(expired["model"]["latestProposal"]["state"], "EXPIRED_UNDECIDED");
    assert!(expired["model"]["pendingAdmissionAuthority"].is_null());
    assert!(expired["model"]["pendingAdmissionOpening"].is_null());
    for doc in [&initial, &voting, &last_vote, &expired] {
        assert_eq!(doc["model"]["miningAuthorized"], false);
        assert!(doc["model"]["effectiveAdmissionYes"].is_null());
    }
    let mut result = json!({"views":[initial,voting,last_vote,expired],
        "diagnosticId":proposal.proposal_id,"commitment":Hash64::from_bytes(marker),
        "payloads":pair.iter().map(|tx|faster_hex::hex_string(&tx.payload)).collect::<Vec<_>>(),
        "model":model,"daa":daa,"generation":1,"registeredHex64":true,"deadlineExclusive":end,
        "evidenceUntilExclusive":end+64,"seats":4,"votes":0,"authorized":false,
        "signed":false,"funded":false,"coldUndoRedo":true,"stateRoot":saved.state_root()});
    if isolated {
        result["isolatedBallots"] = super::testnet12_mad2_ballot_replay::verify(params, &saved, anchor, network, daa + 1);
    }
    result
}
