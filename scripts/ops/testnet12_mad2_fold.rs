//! Native PALW state transition for the pinned Testnet12 heartbeat replays.
//! The caller must reproduce the observed unmodified state before any trial.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_mode_v2::PalwConsensusMode,
    palw_model_registry_v1::*,
    palw_state_v2::{
        PalwBlockContextV2 as Point, PalwBlockWorkV3, PalwChainStateV2 as State, PalwConsensusObjectV2 as Obj,
        PalwStateDeltaV2 as Delta, PalwTransitionExtrasV1, PositiveCaseReplayInputV2, Qf1TerminalUpdate,
        apply_palw_transition_retained_v8,
    },
    palw_tb1::mad2_admission::registration,
};
use serde_json::Value;

pub(super) fn fold(
    p: &Params,
    s: &State,
    point: &Point,
    header: &Value,
    objects: &[Obj],
    update: Option<Qf1TerminalUpdate>,
) -> Result<(State, Delta), String> {
    let PalwConsensusMode::ConsensusV2(b) = &p.palw_consensus_mode else { panic!() };
    let d = point.daa_score;
    let timestamp = header["timestamp"].as_u64().unwrap();
    let mut x = PalwTransitionExtrasV1::default();
    let profile = p.public_model_profile_at(d).unwrap();
    // Mirror VirtualProcessor::palw_kernel_route_extras_at for the pinned public
    // preset. A heartbeat alone does not exercise creation of the authority rows.
    use kaspa_consensus_core::config::params::ForkActivation;
    let scheduled = |f: &ForkActivation| *f != ForkActivation::never();
    let active = |f: &ForkActivation| scheduled(f) && f.is_active(d);
    let route = p.palw_probabilistic_constraints_v1.filter(active).expect("public kernel route");
    assert_eq!(route.daa_score(), 18400);
    assert!(p.palw_panel_free_v1.as_ref().is_none_or(|f| !scheduled(&f.activation)));
    let mut ruleset = [0; 64];
    ruleset[..32].copy_from_slice(&p.consensus_identity_id().as_bytes());
    x.kernel_route = Some(kaspa_consensus_core::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
        network_domain: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(b"testnet-12", Some(p.genesis.hash)),
        ruleset_digest: Hash64::from_bytes(ruleset),
        chain_genesis: p.genesis.hash,
        attested_artifacts: vec![],
        max_adjudications_per_block: None,
        test_admitted_classes: vec![],
        opv: None,
        typed_roots: p.palw_typed_roots_v1.filter(scheduled).map(|f| f.daa_score()),
        beacon_source: p.palw_beacon_source_opt_in_v1.filter(|f| active(&f.activation)),
        beacon_source_fee: p.palw_beacon_source_fee_v1.filter(|f| active(&f.activation)),
        // All execution and native carriage lanes here require the absent OPV policy.
        funded_execution: None,
        stage_execution: None,
        native_final: None,
        stage_execution_v28: None,
        native_execution39: None,
        native_mining39: None,
        native_carriage_mass: None,
        native_carriage_service: None,
        provider_court: p.palw_provider_court_v1.filter(active).map(|f| f.daa_score()),
        commitment_scope: p.palw_court_commitment_scope_v1_fence().filter(active).map(|f| f.daa_score()),
        verifier_pay: p.palw_verifier_pay_v1.filter(scheduled).map(|f| f.daa_score()),
        model_refutation_seal: p.palw_model_refutation_seal_v1.filter(active).map(|f| f.daa_score()),
        window_class_v37: p.palw_window_class_v37.filter(active).map(|f| f.daa_score()),
    });
    x.mad2_first_activation = p.palw_mad2_first;
    x.private_common_admission = p.palw_common_admission_active_at(d);
    x.testnet_common_tb1 = x.private_common_admission && p.palw_common_recovery_active_at(d) && p.palw_tb1_common_roles_active_at(d);
    x.testnet_winner_contracts = x.testnet_common_tb1 && p.palw_ticket_qualified_panel_active_at(d);
    x.current_protocol_cut = p.palw_current_protocol_cut();
    x.common_admission_from_daa = p.palw_common_admission_v1_fence().map(|v| v.daa_score());
    x.model_review_limit_daa = Some(profile.max_retirement_review_daa);
    x.model_evidence_window_daa = Some(profile.evidence_window_daa);
    assert!(x.private_common_admission && x.testnet_common_tb1);
    x.common_admission_kernel = registration::active_kernel(p, d);
    x.panel_economy_active = p.palw_panel_economy_fence().is_some_and(|f| f.is_active(d));
    x.work_priced_reward_active = p.palw_work_priced_reward_fence().is_some_and(|f| f.is_active(d));
    x.panel_reward_multiple_permille = p.palw_panel_reward_multiple_permille_at(d);
    x.share_growth_final_active = p.palw_share_growth_final_fence().is_some_and(|f| f.is_active(d));
    x.audit_2026_09_11_active = p.palw_audit_2026_09_11_fence().is_some_and(|f| f.is_active(d));
    x.audit_2026_09_11_deep_active = p.palw_audit_2026_09_11_deep_fence().is_some_and(|f| f.is_active(d));
    x.economic_safety =
        p.palw_economic_safety.filter(|f| f.is_active(d)).map(|_| kaspa_consensus_core::palw_state_v2::PalwEconomicSafetyFoldV1 {
            target_time_per_block_ms: p.target_time_per_block(),
            permit_value_sompi: kaspa_consensus_core::palw_economic_safety_v1::PALW_T12_PERMIT_FEE_CEILING_SOMPI,
            maturity_daa: p.palw_exec_quantum_maturity_v1(),
        });
    x.round_lane = p.palw_execution_lane.filter(|lane| lane.activation.is_active(d)).map(|lane| {
        kaspa_consensus_core::palw_execution_lane_v1::PalwExecLaneFoldV1 {
            schedule_span_daa: lane.schedule_span_daa_at(d),
            execution_quantum: if p.palw_execution_quanta_at(d) {
                kaspa_consensus_core::palw_execution_quanta_v1::PALW_EXECUTION_QUANTUM_V1
            } else {
                0
            },
            span_open_round: kaspa_consensus_core::palw_execution_lane_v1::palw_execution_round_v1(timestamp, p.genesis.timestamp),
        }
    });
    x.audit_2026_09_23_active = p.palw_audit_2026_09_23_fence().is_some_and(|f| f.is_active(d));
    if x.audit_2026_09_23_active {
        x.settled_anchor_depth = p.palw_settled_anchor_depth;
    }
    x.epoch_budget_release_active = p.palw_epoch_budget_release.is_some_and(|f| f.is_active(d));
    x.economic_payout = p.palw_economic_payout_at(d).map(|v| v.fold_v1(header["bits"].as_u64().unwrap().try_into().unwrap()));
    x.escrow_carve = if p.palw_dns_retired_at(d) {
        Some(kaspa_consensus_core::palw_reward_v2::PalwRewardParamsV2::new(920).unwrap())
    } else {
        kaspa_consensus_core::config::params::palw_overlay_escrow_carve_at_v1(p.palw_overlay_carve_fence(), d, d)
    };
    x.readiness_v2_active = p.palw_readiness_v2_at(d);
    x.seat_gate_possession_daa = p.palw_seat_gate_possession_daa();
    assert!(p.palw_model_registry_at(d) && x.readiness_v2_active);
    let globals = palw_registry_globals_of_bundle_v1(b);
    let span_daa = p.palw_execution_lane.unwrap().schedule_span_daa;
    let mut works = palw_genesis_model_works_v1(&b.genesis_objects);
    let catalog = palw_rc_typed_class_works_v1();
    for genesis in &b.genesis_objects {
        match genesis {
            Obj::ClassRegistered { class_id, .. } => {
                if let Some(value) = catalog.get(class_id) {
                    works.entry(*class_id).or_insert(*value);
                }
                assert!(works.contains_key(class_id), "missing canonical work for {class_id}");
            }
            Obj::ClassRegisteredTirV1 { class_id, admission, .. } => {
                let program = admission.class.decode_program().unwrap();
                let value = kaspa_consensus_core::palw_tir_work_v1::palw_tir_model_work_v2(
                    &program,
                    &admission.canonical,
                    b.state.tir_fence2_active_at(0),
                )
                .unwrap();
                works.insert(*class_id, value);
            }
            _ => {}
        }
    }
    x.activation_pool = p.palw_activation_pool_at(d);
    x.admission_independence_daa = p.palw_admission_independence_daa();
    x.work_target_active = p.palw_work_target_at(d);
    x.canonical_work_daa = p.palw_canonical_work_daa();
    x.model_immutable_active = p.palw_model_immutable_v1_fence().is_some_and(|f| f.is_active(d));
    x.model_lines_active = p.palw_model_lines_fence().is_some_and(|f| f.is_active(d));
    x.work_target = Some(kaspa_consensus_core::palw_work_target_v1::PalwWorkTargetFoldV1 {
        rate_sompi_per_giga: p.palw_economic_payout_at(d).unwrap().rate_sompi_per_giga,
        block_bits: header["bits"].as_u64().unwrap().try_into().unwrap(),
        max_factor: b.state.class_daa_max_factor(),
        works: works.clone(),
    });
    x.model_registry = Some(PalwModelRegistryFoldV1 {
        globals,
        span_daa,
        genesis_works: works,
        grace_until_daa: PalwModelRegistryFoldV1::grace_until_v1(p.palw_model_registry.unwrap().daa_score(), span_daa, &globals),
        admission_audit_period_daa: p.palw_admission_audit_period_daa,
        readiness_v2_active: x.readiness_v2_active,
        bond_maturity: p.palw_bond_maturity_registry_fold_at(d),
    });
    x.bmr1_policy = p.palw_bmr1_policy.filter(|v| d >= v.from_daa);
    let positive = PositiveCaseReplayInputV2 {
        selected_parent: s.last_point().unwrap().block,
        live_case_cap: p.palw_positive_assignment_v2_at(d).map_or(0, |f| f.policy.live.global as usize),
        load: &mut |_, _| panic!("Unexpected positive case in pinned history"),
    };
    let (after, delta, skips, _) = apply_palw_transition_retained_v8(
        s,
        &b.state,
        Some(&b.admission),
        point,
        objects,
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        p.palw_unavailable_abstains.is_some_and(|f| f.is_active(d)),
        p.palw_capability_bound_at(d),
        p.palw_uncertified_weightless.is_some_and(|f| f.is_active(d)),
        p.palw_da_court.is_some_and(|f| f.is_active(d)),
        &x,
        positive,
        None,
        update,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert!(skips.is_empty());
    Ok((after.into_unreserved_legacy_v1().unwrap(), delta.into_unreserved_legacy_v1().unwrap()))
}
