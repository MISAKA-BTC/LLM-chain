use super::*;
use crate::{
    config::params::palw_t12_shipped_params, palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_mode_v2::PalwConsensusMode,
};

#[test]
fn pending_model_opening_is_immutable_and_replays_without_becoming_a_yes() {
    let h = Hash64::from_u64_word;
    let (model, policy, program) = crate::palw_canonical_ccu_v1::test_model();
    model.check_program(&policy, &program).unwrap();
    let body = ModelWorkAdmissionV1 { version: VERSION, network_profile: h(90), base_registration: h(91), model };
    let point = PalwBlockContextV2 { block: h(92), blue_score: 100, daa_score: 100, subsidy: 0 };
    let proposal = AdmissionProposal {
        proposal_id: h(93),
        model: model.model,
        artifact_root: model.artifact,
        registration_ref: body.registration_ref(),
        readout: crate::palw_qf1::ReadoutMetadata { manifest: h(94), final_norm: 1, scales: [h(95); crate::palw_qf1::ROLES] },
        descriptor: model.descriptor,
        kernel_contract: model.kernel_contract,
        measurement_ref: None,
        policy: h(96),
        policy_version: 1,
        generation: 3,
        deadline_exclusive: 300,
    };
    body.check_proposal(&proposal, &policy).unwrap();
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2 test network") };
    let mut parent = PalwChainStateV2::genesis();
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(97), h(98)), None, Default::default());
    let pending_key = super::super::qf1_terminal_court::key(b'j', &point.block.as_bytes());
    // Start at the genuine pending-proposal namespace. A CCU row cannot
    // substitute a pending proposal or manufacture a BFT YES.
    route.aux.insert((TABLE, pending_key.clone()), borsh::to_vec(&proposal).unwrap());
    parent.kernel_route = Some(route);
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
    // Technical-opening test fixture; the production issuer verifies the
    // ordinary signed registration before constructing this private value.
    let opening = RegistrationOpening::CanonicalWork(Box::new(VerifiedModelWorkOpeningV1 { body, policy, registered_hex64: false }));
    record_opening(&mut builder, &point, &proposal, &opening).unwrap();
    assert!(record_opening(&mut builder, &point, &proposal, &opening).is_err());
    builder.entries.push(PalwDeltaEntryV2::LastPoint { old: None, new: Some(point) });
    let delta = PalwStateDeltaV2 { point, entries: builder.entries };
    check_delta(&delta).unwrap();
    let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
    validate_restored_state(&child).unwrap();
    assert!(child.model_work_for_decision(model.model, h(99)).unwrap().is_none());
    let mut restored = child.clone();
    restored.kernel_route = Some(borsh::from_slice(&borsh::to_vec(child.kernel_route.as_ref().unwrap()).unwrap()).unwrap());
    validate_restored_state(&restored).unwrap();
    restored.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, pending_key.clone()));
    assert!(validate_restored_state(&restored).is_err(), "CCU row cannot survive removal of its native BFT opening");
    restored = child.clone();
    let mut wrong = proposal;
    wrong.generation += 1;
    restored.kernel_route.as_mut().unwrap().aux.insert((TABLE, pending_key), borsh::to_vec(&wrong).unwrap());
    assert!(validate_restored_state(&restored).is_err());
    let mut rewrite = delta.clone();
    for entry in &mut rewrite.entries {
        if let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry
            && k.starts_with(OPENING)
        {
            *old = new.clone();
        }
    }
    assert!(check_delta(&rewrite).is_err());
    let reverted = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
    assert_eq!(reverted.kernel_route, parent.kernel_route);
    assert_eq!(reverted.last_point(), parent.last_point());
}
