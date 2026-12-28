use super::{ForkActivation, palw_t12_shipped_params};
use crate::fork_id_v1::fork_id_v1;

// Deliberately small test partition; the shipped network has no adopted winner service slice.
fn service_capacity() -> crate::palw_tb1::winner_capacity::ServiceVector {
    crate::palw_tb1::winner_capacity::ServiceVector { compute_mass: 2, transient_mass: 3, verification_units: 5 }
}

fn court_clock(from_daa: u64) -> crate::palw_tb1::winner_clock::Policy {
    crate::palw_tb1::winner_clock::Policy {
        from_daa, notice: 1, hard: 6, material: 7, liability: 8, data: 1, reexecution: 1,
        filing: 1, adjudication: 1, inclusion: 1, daa_per_service_unit: 1, replay_units_per_daa: 1,
        network_stock_bytes: 1234, evidence_bytes: 10, source_body_bytes: 10, max_position_tiles: 1,
    }
}

/// Small synthetic terms for startup and fork negotiation. No published preset uses these values.
pub(crate) fn funded_court_fixture(cut: u64) -> super::CommonDutySettings {
    use crate::palw_tb1::{exec_registration::PostFinalPolicy, material_supplier::AttributionPolicy,
        winner_capacity::{LocalEvidencePolicy, SplitFilingPolicy}};
    let target = crate::palw_qf1::private_paid::TARGET;
    super::CommonDutySettings {
        common_role_release_v2: None,
        recovery_daa: cut, winner_registration_daa: cut, difficulty_snapshot: crate::Hash64::from_u64_word(17),
        target_high: target[0], target_low: target[1..].try_into().unwrap(),
        court_clock: crate::palw_tb1::winner_clock::Policy {
            notice: 8, hard: 20, material: 21, liability: 22, daa_per_service_unit: 2, ..court_clock(cut)
        },
        bond_policy: crate::palw_bmr1_consent::Policy {
            from_daa: cut, panel_principal: 4, registrant_principal: 1, miner_cap: 5,
            max_review_daa: 2, unwind_units: 2, service_period_daa: 32,
        },
        post_final: Some(PostFinalPolicy { deferred_award: None, from_daa: cut, notice_width_daa: 7,
            miner_liability_sompi: 5, panel_liability_sompi: 4, max_reward_sompi: 1 }),
        service_capacity: Some(service_capacity()),
        split_filing: Some(SplitFilingPolicy { from_daa: cut, cases_per_claim: 1, witness_bytes: 2,
            chunk_bytes: 1, min_fee_per_part: 1 }),
        local_evidence: Some(LocalEvidencePolicy { from_daa: cut, concurrent_cases: 1,
            openings_per_case: 1, parameter_pieces_per_case: 1, parallel_openings: 1 }),
        supplier_attribution: Some(AttributionPolicy { from_daa: cut, inclusion_delay_daa: 1,
            protected_pair_mass: 1, relay_sompi_per_kg: 1 }),
        model_governance: None,
    }
}

#[test]
fn role_release_replay_resolves_the_writing_block_only() {
    let shipped = palw_t12_shipped_params();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let common = full + 10_000;
    let mut duty = funded_court_fixture(common);
    duty.model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(common, full));
    let mut overrides = super::OverrideParams::from(shipped.clone());
    overrides.palw_common_duty = Some(duty);
    let mut params = shipped.override_params(overrides).unwrap();
    let old = params.consensus_params_id();
    let at = (common + 1..).find(|n| !params.fence_schedule_v1().contains(n)).unwrap();
    let release = super::CommonRoleReleaseV2 {
        genesis: params.genesis.hash,
        prior_params_id: old,
        prior_schedule_id: params.consensus_schedule_id(),
        activation_daa: at,
    };
    assert_eq!(params.consensus_params_id_at_role_cut(at), old);
    params.install_common_role_release_v2(release).unwrap();
    let new = params.consensus_params_id();
    assert_ne!(new, old);
    for (daa, expected) in [(0, old), (at - 1, old), (at, new), (at + 1, new), (at - 1, old)] {
        assert_eq!(params.consensus_params_id_at_role_cut(daa), expected);
    }
    params.max_block_mass -= 1;
    assert_ne!(params.consensus_params_id_at_role_cut(at - 1), old);
    assert!(params.validate_palw_v2().is_err());
}

#[test]
fn funded_post_final_configuration_survives_operator_json_and_checks_both_bonds() {
    let shipped = palw_t12_shipped_params();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let cut = full + 10_000;
    let mut duty = funded_court_fixture(cut);
    duty.model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(cut, full));
    let configure = |settings| {
        let mut overrides = super::OverrideParams::from(shipped.clone());
        overrides.palw_common_duty = Some(settings);
        let json = serde_json::to_vec(&overrides).unwrap();
        shipped.clone().override_params(serde_json::from_slice(&json).unwrap()).unwrap()
    };
    let mut native_change = super::OverrideParams::from(shipped.clone());
    native_change.palw_common_duty = Some(duty);
    native_change.max_block_mass = Some(shipped.max_block_mass - 1);
    assert!(shipped.clone().override_params(native_change).unwrap().validate_palw_v2().is_err());
    let candidate = configure(duty);
    candidate.validate_palw_v2().unwrap();
    assert_eq!(candidate.palw_post_final_policy_at(cut - 1), None);
    assert_eq!(candidate.palw_post_final_policy_at(cut), duty.post_final);
    assert_eq!(candidate.consensus_identity_id(), shipped.consensus_identity_id());
    assert_eq!(fork_id_v1(&candidate, cut - 1).fired, fork_id_v1(&shipped, cut - 1).fired);
    assert_ne!(fork_id_v1(&candidate, cut).fired, fork_id_v1(&shipped, cut).fired);
    let saved = super::CommonDutySettings::from_params(&candidate).unwrap();
    assert_eq!(configure(saved).consensus_schedule_id(), candidate.consensus_schedule_id());
    for (miner_cap, panel_principal) in [(4, 4), (5, 3)] {
        let mut invalid = duty;
        invalid.bond_policy.miner_cap = miner_cap;
        invalid.bond_policy.panel_principal = panel_principal;
        assert!(configure(invalid).validate_palw_current_protocol_v1().is_err());
    }
}

#[test]
fn winner_stock_must_cover_both_sources_and_evidence_before_a_profile_can_start() {
    let clock = court_clock(10);
    let minimum = clock.reserved_bytes(crate::palw_tb1::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES as u64).unwrap();
    let mut policy = clock;
    policy.network_stock_bytes = minimum;
    assert!(policy.valid());
    policy.network_stock_bytes -= 1;
    assert!(!policy.valid());
    policy.network_stock_bytes = u64::MAX;
    policy.source_body_bytes = u64::MAX / 2 + 1;
    assert!(!policy.valid());
}

#[test]
fn current_protocol_cut_preserves_history_and_identifies_the_new_rules() {
    let shipped = palw_t12_shipped_params();
    let mut candidate = shipped.clone();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let cut = full + 10_000;
    candidate.palw_current_protocol_v1 = Some(ForkActivation::never());
    assert_eq!(shipped.consensus_params_id(), candidate.consensus_params_id());
    assert_eq!(shipped.consensus_schedule_id(), candidate.consensus_schedule_id());
    assert!(!candidate.palw_current_protocol_active_at(u64::MAX));

    candidate.palw_current_protocol_v1 = Some(ForkActivation::new(full));
    assert!(candidate.validate_palw_current_protocol_v1().is_err());
    candidate.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
    assert!(candidate.validate_palw_current_protocol_v1().is_err());
    candidate.palw_tb1_common_roles_v1 = candidate.palw_current_protocol_v1;
    candidate.palw_t12_initial_recovery_v1 = candidate.palw_current_protocol_v1;
    assert!(candidate.validate_palw_current_protocol_v1().is_err());
    candidate.palw_t12_model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(cut + 1, full));
    assert!(candidate.validate_palw_current_protocol_v1().is_err());
    candidate.palw_t12_model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(cut, full));
    candidate.validate_palw_current_protocol_v1().unwrap();
    assert_eq!(candidate.consensus_identity_id(), shipped.consensus_identity_id());
    assert_ne!(candidate.consensus_params_id(), shipped.consensus_params_id());
    assert_ne!(candidate.consensus_schedule_id(), shipped.consensus_schedule_id());
    assert_eq!(fork_id_v1(&candidate, cut - 1).fired, fork_id_v1(&shipped, cut - 1).fired);
    assert_ne!(fork_id_v1(&candidate, cut).fired, fork_id_v1(&shipped, cut).fired);
    assert!(candidate.palw_qf1_public_material_active_at(cut - 1));
    assert!(!candidate.palw_final_material_validation_at(cut - 1));
    assert!(candidate.palw_final_material_validation_at(cut));
    use crate::palw_tb1::bootstrap::holder_public_end_request_at;
    assert!(!holder_public_end_request_at(&candidate, cut - 1));
    assert!(holder_public_end_request_at(&candidate, cut));
    assert!(!holder_public_end_request_at(&shipped, cut));
    assert!(!candidate.dns_voting_retired_at(cut - 1));
    assert!(candidate.dns_voting_retired_at(cut));
    assert!(!candidate.palw_dns_retired_at(cut));
}

#[test]
fn ticket_qualified_registration_has_its_own_advertised_boundary() {
    let old = palw_t12_shipped_params();
    let mut scheduled = old.clone();
    scheduled.palw_ticket_qualified_panel_v1 = Some(ForkActivation::never());
    assert!(!scheduled.palw_ticket_qualified_panel_active_at(u64::MAX));
    assert_eq!(scheduled.consensus_params_id(), old.consensus_params_id());
    assert_eq!(scheduled.consensus_schedule_id(), old.consensus_schedule_id());

    let cut = 99_876;
    scheduled.palw_ticket_qualified_panel_v1 = Some(ForkActivation::new(cut));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    scheduled.palw_winner_material_stock_bytes = Some(0);
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    scheduled.palw_winner_material_stock_bytes = Some(1234);
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    assert_eq!(scheduled.palw_paid_registration_target(cut), None);
    let snapshot = crate::Hash64::from_u64_word(17);
    let target = crate::palw_qf1::private_paid::TARGET;
    scheduled.palw_winner_difficulty = Some((snapshot, target));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    scheduled.palw_winner_court_clock = Some(court_clock(cut + 1));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    assert!(scheduled.palw_winner_service_capacity_at(cut + 1).is_none());
    scheduled.palw_winner_service_capacity = Some(service_capacity());
    assert_eq!(scheduled.palw_winner_service_capacity_at(cut), None);
    assert_eq!(scheduled.palw_winner_service_capacity_at(cut + 1), Some(service_capacity()));
    use crate::palw_tb1::winner_clock::registration_terms;
    assert_eq!(registration_terms(&scheduled, cut, cut + 20, cut + 30), Ok(None));
    assert!(registration_terms(&scheduled, cut + 1, cut + 20, cut + 30).is_err());
    assert_eq!(scheduled.palw_paid_registration_target(cut), Some((snapshot, target)));
    assert_eq!(scheduled.palw_winner_material_stock_at(cut - 1), None);
    assert_eq!(scheduled.palw_winner_material_stock_at(cut), Some(1234));
    let mut other = scheduled.clone();
    other.palw_winner_difficulty = Some((crate::Hash64::from_u64_word(18), target));
    assert_ne!(other.consensus_schedule_id(), scheduled.consensus_schedule_id());
    assert_ne!(other.consensus_params_id(), scheduled.consensus_params_id());
    other.palw_winner_difficulty = scheduled.palw_winner_difficulty;
    other.palw_winner_material_stock_bytes = Some(1235);
    assert_ne!(other.consensus_schedule_id(), scheduled.consensus_schedule_id());
    assert_ne!(other.consensus_params_id(), scheduled.consensus_params_id());
    assert!(scheduled.validate_palw_current_protocol_v1().is_ok());
    assert!(!scheduled.palw_ticket_qualified_panel_active_at(cut - 1));
    assert!(scheduled.palw_ticket_qualified_panel_active_at(cut));
    use crate::palw_tb1::panel_policy::public_panel_policy;
    let previous = public_panel_policy(&scheduled, cut - 1).unwrap();
    let successor = public_panel_policy(&scheduled, cut).unwrap();
    assert_eq!(previous.id(), super::Params::palw_t12_public_panel_policy_id_v1());
    assert_eq!(successor.id(), super::Params::palw_t12_winner_panel_policy_id());
    assert!(successor.valid_winner_profile());
    let mut sorted = previous;
    sorted.candidates.sort_by_key(|(actor, _)| *actor);
    assert_eq!(sorted.id(), successor.id());
    assert_eq!(scheduled.consensus_identity_id(), old.consensus_identity_id());
    assert_ne!(scheduled.consensus_schedule_id(), old.consensus_schedule_id());
    assert_ne!(scheduled.consensus_params_id(), old.consensus_params_id());
    assert_eq!(fork_id_v1(&scheduled, cut - 1).fired, fork_id_v1(&old, cut - 1).fired);
    assert_ne!(fork_id_v1(&scheduled, cut).fired, fork_id_v1(&old, cut).fired);

    let mut wrong_network = super::MAINNET_PARAMS.clone();
    wrong_network.palw_winner_material_stock_bytes = scheduled.palw_winner_material_stock_bytes;
    wrong_network.palw_ticket_qualified_panel_v1 = scheduled.palw_ticket_qualified_panel_v1;
    assert!(!wrong_network.palw_ticket_qualified_panel_active_at(cut));
    assert!(wrong_network.validate_palw_current_protocol_v1().is_err());
}

#[test]
fn winner_service_axes_have_distinct_identities_and_preserve_tb1_headroom() {
    use crate::palw_tb1::winner_capacity::ServiceVector;
    let mut params = palw_t12_shipped_params();
    assert!(params.palw_winner_service_capacity.is_none());
    let cut = 99_876;
    let full = params.palw_full_protocol_v1_fence().unwrap().daa_score();
    params.palw_t12_model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(cut, full));
    let gate = Some(ForkActivation::new(cut));
    params.palw_current_protocol_v1 = gate;
    params.palw_tb1_common_roles_v1 = gate;
    params.palw_t12_initial_recovery_v1 = gate;
    params.palw_ticket_qualified_panel_v1 = gate;
    params.palw_winner_court_clock = Some(court_clock(cut));
    params.palw_winner_difficulty = Some((crate::Hash64::from_u64_word(17), crate::palw_qf1::private_paid::TARGET));
    let cap = service_capacity();
    params.palw_winner_service_capacity = Some(cap);
    params.validate_palw_current_protocol_v1().unwrap();
    let schedule = params.consensus_schedule_id();
    let fingerprint = params.consensus_params_id();
    for changed in [
        ServiceVector { compute_mass: cap.compute_mass + 1, ..cap },
        ServiceVector { transient_mass: cap.transient_mass + 1, ..cap },
        ServiceVector { verification_units: cap.verification_units + 1, ..cap },
    ] {
        params.palw_winner_service_capacity = Some(changed);
        assert_ne!(params.consensus_schedule_id(), schedule);
        assert_ne!(params.consensus_params_id(), fingerprint);
    }
    let partition = params.palw_tb1_stage_capacity_policy().unwrap().partition.0;
    for invalid in [
        ServiceVector { compute_mass: 0, ..cap },
        ServiceVector { transient_mass: 0, ..cap },
        ServiceVector { verification_units: 0, ..cap },
        ServiceVector { compute_mass: params.max_block_mass - partition[0], ..cap },
        ServiceVector { transient_mass: params.max_block_mass - partition[1], ..cap },
    ] {
        params.palw_winner_service_capacity = Some(invalid);
        assert!(params.validate_palw_current_protocol_v1().is_err());
        assert!(params.palw_winner_service_capacity_at(cut).is_none());
    }
}

fn synthetic_schedule(cut: u64, carrier_network: [u8; 32]) -> crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy;
    SchedulePolicy {
        history_blocks: 2, history_bytes_per_block: 8192,
        rate_clock: crate::palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: 0 },
        activation_daa: cut, generation: 1, purpose_domain: crate::Hash64::from_u64_word(18),
        allocation_policy: crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::rank_pair_policy_id(),
        plan_anchor: crate::Hash64::from_u64_word(19), max_plan_entries: 8,
        schedule_partition: crate::palw_tb1::stage_capacity::Resources([1, 1, 1, 1, 1, 1_048_576]), credit_lifetime_daa: 10,
        permit_lifetime_slots: 2, publication_lead_slots: 0, exec_slot_mask: 0x5555_5555_5555_5555, max_schedule_slots: 3,
        max_reservation_changes: 1, carrier_network, flow_cap: crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1::from_array([100_000; 10]),
        carrier_meter: crate::palw_unified_carrier_and_eligibility_v1::schedule::meter::CarrierMeter::fixture(),
    }
}

#[test]
fn every_rotation_keeps_one_control_turn_out_of_sixty_four_exec_positions() {
    let mut policy = synthetic_schedule(7, [9; 32]);
    let width = crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
    policy.permit_lifetime_slots = 64;
    for control in 0u64..64 {
        policy.exec_slot_mask = !(1u64 << control);
        assert!(policy.calendar_can_progress());
        for cycle in [64, 128, 64] {
            let first = cycle + control;
            assert_eq!((first..first + 64).filter(|&s| policy.exec_slot(s)).count(), 63);
            assert_eq!(policy.control_slot((first + 63) * width), Some(first));
            assert_eq!(policy.control_slot((first + 64) * width), Some(first + 64));
            assert!(!policy.exec_slot(first));
        }
    }
    policy.exec_slot_mask = u64::MAX;
    assert!(!policy.calendar_can_progress());
    assert!(policy.control_slot(127 * width).is_none());
}

#[test]
fn zero_schedule_lead_preserves_separate_signed_slots() {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::{PublicationTiming, SchedulePolicy};
    let mut params = palw_t12_shipped_params();
    let cut = 99_876;
    let full = params.palw_full_protocol_v1_fence().unwrap().daa_score();
    params.palw_t12_model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(cut, full));
    params.palw_ticket_qualified_panel_v1 = Some(ForkActivation::new(cut));
    params.palw_winner_material_stock_bytes = Some(1234);
    params.palw_winner_court_clock = Some(court_clock(cut));
    params.palw_winner_service_capacity = Some(service_capacity());
    params.palw_winner_difficulty = Some((crate::Hash64::from_u64_word(17), crate::palw_qf1::private_paid::TARGET));
    params.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
    params.palw_t12_initial_recovery_v1 = params.palw_current_protocol_v1;
    params.palw_tb1_common_roles_v1 = params.palw_current_protocol_v1;
    params.palw_bmr1_policy = Some(crate::palw_bmr1_consent::Policy {
        from_daa: cut, panel_principal: 1, registrant_principal: 1, miner_cap: 1,
        max_review_daa: 1, unwind_units: 2, service_period_daa: 1,
    });
    let policy = synthetic_schedule(cut, [1; 32]);
    // Native parent clock 20 exposes protected slot 19. Its next child
    // opens both protected 21 and EXEC 22, allowing the previous anchor's
    // slot 20 to be signed and merged while Court/control keeps progressing.
    assert_eq!(policy.control_slot(20_000), Some(19));
    assert_eq!(policy.next_control_timestamp(19), Some(22_000));
    assert_eq!(policy.signing_rounds(0,20_000,22_000,Some(19)), Some(vec![20]));
    assert_eq!(policy.signing_rounds(0,20_000,22_000,Some(20)), Some(vec![]));
    assert_eq!(policy.signing_rounds(0,20_000,24_000,Some(19)), Some(vec![]));
    assert!(!SchedulePolicy {permit_lifetime_slots:1,..policy}.calendar_can_progress());
    check_schedule_plan_window_and_stock(policy);
    check_reservation_opening(policy);
    params.palw_exec_schedule = Some(policy);
    assert_eq!(params.palw_winner_schedule_policy(), Some(policy));
    let encoded = serde_json::to_vec(&super::OverrideParams::from(params.clone())).unwrap();
    let restored = palw_t12_shipped_params().override_params(serde_json::from_slice(&encoded).unwrap()).unwrap();
    assert_eq!(restored.palw_winner_service_capacity, Some(service_capacity()));
    assert_eq!(restored.palw_winner_schedule_policy(), Some(policy));
    assert_eq!(restored.palw_tb1_common_roles_cut(), Some(cut));
    assert_eq!(restored.palw_winner_difficulty, params.palw_winner_difficulty);
    let mut missing = params.clone();
    missing.palw_bmr1_policy = None;
    assert!(!missing.palw_schedule_candidate_valid(&policy));
    assert!(missing.palw_winner_schedule_policy().is_none());
    let mut missing = params.clone();
    missing.palw_t12_initial_recovery_v1 = None;
    assert!(!missing.palw_schedule_candidate_valid(&policy));
    assert!(missing.palw_active_exec_schedule_at(cut).is_none());
    params.validate_palw_current_protocol_v1().unwrap();
    let zero_lead_id = params.consensus_schedule_id();
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy;
    let shifted = NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: 1 };
    assert_eq!(shifted.elapsed_ms(0), None);
    assert_eq!(shifted.elapsed_ms(1), Some(0));
    assert_eq!(shifted.elapsed_ms(1001), Some(1000));
    params.palw_exec_schedule = Some(SchedulePolicy { rate_clock: shifted, ..policy });
    assert_ne!(params.consensus_schedule_id(), zero_lead_id);
    params.palw_exec_schedule = Some(SchedulePolicy { allocation_policy: crate::Hash64::from_u64_word(19), ..policy });
    assert!(params.validate_palw_current_protocol_v1().is_err());
    params.palw_exec_schedule = Some(policy);
    let slots = PublicationTiming { freeze_signed_slot: 10, publication_signed_slot: 11, publication_clock_slot: 12 };
    assert!(!slots.admits(11, policy.publication_lead_slots));
    assert!(slots.admits(12, policy.publication_lead_slots));
    params.palw_exec_schedule = Some(SchedulePolicy { publication_lead_slots: 1, ..policy });
    assert_ne!(params.consensus_schedule_id(), zero_lead_id);
    assert!(!slots.admits(12, 1));
    for invalid in [
        SchedulePolicy { exec_slot_mask: 0, ..policy },
        SchedulePolicy { exec_slot_mask: u64::MAX, ..policy },
        SchedulePolicy { history_blocks: 0, ..policy },
        SchedulePolicy { permit_lifetime_slots: 0, ..policy },
        SchedulePolicy { carrier_network: [0; 32], ..policy },
        SchedulePolicy { purpose_domain: crate::Hash64::default(), ..policy },
        SchedulePolicy { allocation_policy: crate::Hash64::default(), ..policy },
    ] {
        params.palw_exec_schedule = Some(invalid);
        assert!(params.validate_palw_current_protocol_v1().is_err());
    }
}

fn check_reservation_opening(policy: crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy) {
    use crate::palw_state_v2::exec_carrier::control::ReserveOpening;
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduleFreeze};
    let id = crate::Hash64::from_u64_word;
    let freeze = ScheduleFreeze { network: id(51), carrier_network: policy.carrier_network, policy_generation: policy.generation,
        generation: 1, round: 2, roster: id(52), purpose_domain: policy.purpose_domain, credit_set: id(0), reservation: id(53),
        allocation_policy: policy.allocation_policy, first_slot: 101, end_slot_exclusive: 103 };
    let opening = ReserveOpening::new(freeze.clone(), [(id(54), ExecPurpose::Slice)].into_iter().collect());
    let packet = opening.payload().unwrap();
    assert_eq!(ReserveOpening::decode(&packet, &policy).unwrap(), opening);
    let mut unrelated = opening.clone();
    unrelated.freeze.first_slot -= 1;
    assert_ne!(unrelated.commitment().unwrap(), opening.commitment().unwrap());
    let wrong_type = ReserveOpening::new(freeze, [(id(54), ExecPurpose::Transactions)].into_iter().collect());
    assert_ne!(wrong_type.commitment().unwrap(), opening.commitment().unwrap());
    let mut changed = packet;
    *changed.last_mut().unwrap() = 0;
    assert!(ReserveOpening::decode(&changed, &policy).is_err());
    changed.push(0);
    assert!(ReserveOpening::decode(&changed, &policy).is_err());
}

// Use a bounded ring covering the whole declared blue window. No plan is signed,
// funded, or pinned by this candidate review.
fn check_schedule_plan_window_and_stock(base: crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy) {
    use crate::palw_native_carriage_v22::NativeCarriageMassParamsV22;
    use crate::palw_tb1::stage_capacity::{Resources, TESTNET12_INITIAL_POLICY};
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::{ScheduleLimits, SchedulePlanBody, SchedulePolicy};
    let id = crate::Hash64::from_u64_word;
    let mass = NativeCarriageMassParamsV22::from_consensus_params(&palw_t12_shipped_params());
    let mut phases = TESTNET12_INITIAL_POLICY.phases[0];
    phases[5] = phases[7]; // SCHEDULE carries three full freeze signatures in this phase.
    let policy = SchedulePolicy { history_blocks: 125, history_bytes_per_block: 21 * 1024, schedule_partition: Resources([80_000, 220_000, 16_384, 120 << 20, 3 << 20, 4 << 20]), ..base };
    let plan = SchedulePlanBody {
        network: id(1), carrier_network: base.carrier_network, policy_generation: base.generation,
        suite: id(2), generation: 1, round: 3, assignment: id(4), cohort_authority: id(5), roster: id(6),
        reservation_intent: id(7), cuts: [10, 60, 80, 100, 120, 127, 135], channel_keys: std::array::from_fn(|i| [i as u8 + 1; 2592]),
        evidence_until_exclusive_daa: base.activation_daa + 100, phases,
        limits: ScheduleLimits { max_span: 140, max_entries: 512, max_ready: 16, max_release_message: 500, max_matrix_cells: 80 },
    };
    assert!(plan.check_candidate(&policy, 1, &mass).is_ok());
    assert!(plan.check_candidate(&policy, 10, &mass).is_err());
    assert!(plan.check_candidate(&SchedulePolicy { history_blocks: 124, ..policy }, 1, &mass).is_err());
    assert!(plan.check_candidate(&SchedulePolicy { history_bytes_per_block: 20_472 + 136 + 12, ..policy }, 1, &mass).is_err());
    let mut short = plan.clone();
    short.cuts[1] = short.cuts[0] + 1;
    assert!(short.check_candidate(&policy, 1, &mass).is_err());
    let mut missing = plan.clone();
    missing.phases[8].0[5] = 470_000;
    assert!(missing.check_candidate(&policy, 1, &mass).is_err());
    let mut next_round = plan.clone();
    next_round.round += 1;
    assert_eq!(next_round.signing_statement(0).unwrap(), plan.signing_statement(0).unwrap());
    next_round.channel_keys[0][0] ^= 1;
    assert_ne!(next_round.signing_statement(0).unwrap(), plan.signing_statement(0).unwrap());
    assert!(plan.signing_statement(4).is_err());
}

#[test]
fn initial_tb1_recovery_has_its_own_advertised_boundary() {
    let old = palw_t12_shipped_params();
    let mut scheduled = old.clone();
    assert!(old.palw_tb1_initial_capacity_profile().is_none());
    let (base, policy) = scheduled.palw_tb1_common_capacity.take().expect("dormant recovery profile");
    assert_eq!(base.to_string(), "4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e");
    assert_eq!(policy.id(), crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id());
    assert_eq!(scheduled.consensus_params_id(), old.consensus_params_id());
    assert_eq!(scheduled.consensus_schedule_id(), old.consensus_schedule_id());
    scheduled.palw_t12_initial_recovery_v1 = Some(ForkActivation::never());
    assert!(!scheduled.palw_t12_initial_recovery_active_at(u64::MAX));
    assert_eq!(scheduled.consensus_params_id(), old.consensus_params_id());
    assert_eq!(scheduled.consensus_schedule_id(), old.consensus_schedule_id());

    let cut = 99_876;
    scheduled.palw_t12_initial_recovery_v1 = Some(ForkActivation::new(cut));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    scheduled.palw_tb1_common_roles_v1 = Some(ForkActivation::new(cut + 1));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    scheduled.palw_tb1_common_roles_v1 = Some(ForkActivation::new(cut));
    scheduled.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
    scheduled.palw_t12_model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(
        cut, scheduled.palw_full_protocol_v1_fence().unwrap().daa_score(),
    ));
    assert!(!scheduled.palw_tb1_common_roles_active_at(cut - 1));
    assert!(scheduled.palw_tb1_common_roles_active_at(cut));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    use crate::palw_tb1::stage_capacity::{Policy, Resources};
    const TEST_POLICY: Policy = Policy {
        partition: Resources([200_000, 200_000, 32, 32, 32, 2_000_000]), phases: [[Resources([1, 1, 1, 1, 1, 606_539]); 9]; 3],
        max_open_assignments: 2, short_freeze: true, authenticated_handover: true, original_window: false,
    };
    for purpose in 0..3 {
        let mut policy = TEST_POLICY;
        let required = [506_637, 504_885, 606_539][purpose];
        policy.phases[purpose][8].0[5] = required;
        assert!(policy.reserves_public_evidence(4));
        policy.phases[purpose][8].0[5] -= 1;
        assert!(!policy.reserves_public_evidence(4));
    }
    assert!(!TEST_POLICY.reserves_public_evidence(5));
    let mut exact_partition = TEST_POLICY;
    exact_partition.partition.0[5] = exact_partition.phases.iter().map(|stages| stages[8].0[5]).sum();
    assert!(exact_partition.reserves_public_evidence(4));
    exact_partition.partition.0[5] -= 1;
    assert!(!exact_partition.reserves_public_evidence(4));
    let mut missing_joint_ready_work = TEST_POLICY;
    missing_joint_ready_work.phases[0][5].0[2] = 0;
    assert!(!missing_joint_ready_work.reserves_verification_work());
    const MISSING_READY_WORK: Policy = {
        let mut policy = TEST_POLICY;
        policy.phases[1][4].0[2] = 0;
        policy
    };
    scheduled.palw_tb1_common_capacity = Some((base, &MISSING_READY_WORK));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    const FULL_BLOCK: Policy = Policy { partition: Resources([500_000; 6]), ..TEST_POLICY };
    scheduled.palw_tb1_common_capacity = Some((base, &FULL_BLOCK));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    scheduled.palw_tb1_common_capacity = Some((base, &TEST_POLICY));
    assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    use crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY;
    assert_eq!(TESTNET12_INITIAL_POLICY.id().to_string(),
        "c1667795e9b7244945c5b42ec80a86d42800b05a661d6b19572bd44939609774a78cd8399158210039bb7891fefef4c32dbc4bc8a3a8ebf31236b84b0501b830");
    scheduled.palw_tb1_common_capacity = Some((base, &TESTNET12_INITIAL_POLICY));
    assert!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&scheduled).is_some());
    let mut other = scheduled.clone();
    other.palw_tb1_common_capacity = Some((kaspa_hashes::Hash::from_u64_word(7), &TESTNET12_INITIAL_POLICY));
    assert_ne!(other.consensus_params_id(), scheduled.consensus_params_id());
    assert_ne!(other.consensus_schedule_id(), scheduled.consensus_schedule_id());
    assert!(other.validate_palw_current_protocol_v1().is_err());
    assert!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&other).is_none());
    const OTHER_SLICES: Policy = Policy { phases: [[Resources([2; 6]); 9]; 3], ..TEST_POLICY };
    other.palw_tb1_common_capacity = Some((base, &OTHER_SLICES));
    assert_ne!(other.consensus_params_id(), scheduled.consensus_params_id());
    assert!(other.validate_palw_current_protocol_v1().is_err());
    assert!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&other).is_none());
    for mismatch in [None, Some(ForkActivation::never()), Some(ForkActivation::new(cut + 1))] {
        scheduled.palw_current_protocol_v1 = mismatch;
        assert!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&scheduled).is_none());
        assert!(scheduled.validate_palw_current_protocol_v1().is_err());
    }
    scheduled.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
    assert!(scheduled.validate_palw_current_protocol_v1().is_ok());
    assert!(!scheduled.palw_t12_initial_recovery_active_at(cut - 1));
    assert!(scheduled.palw_t12_initial_recovery_active_at(cut));
    assert_eq!(scheduled.consensus_identity_id(), old.consensus_identity_id());
    assert_ne!(scheduled.consensus_schedule_id(), old.consensus_schedule_id());
    assert_ne!(scheduled.consensus_params_id(), old.consensus_params_id());
    assert_eq!(fork_id_v1(&scheduled, cut - 1).fired, fork_id_v1(&old, cut - 1).fired);
    assert_ne!(fork_id_v1(&scheduled, cut).fired, fork_id_v1(&old, cut).fired);

    let mut wrong_network = super::MAINNET_PARAMS.clone();
    wrong_network.palw_tb1_common_roles_v1 = scheduled.palw_tb1_common_roles_v1;
    wrong_network.palw_t12_initial_recovery_v1 = scheduled.palw_t12_initial_recovery_v1;
    assert!(!wrong_network.palw_t12_initial_recovery_active_at(cut));
    assert!(wrong_network.validate_palw_current_protocol_v1().is_err());
}

#[test]
fn mainnet_paid_profile_uses_its_own_capacity_target_and_committee() {
    for original_window in [false, true] {
        check_paid_mainnet_genesis(original_window);
    }
}

fn check_paid_mainnet_genesis(original_window: bool) -> super::Params {
    paid_mainnet_genesis(original_window, false)
}

fn paid_mainnet_genesis(original_window: bool, autonomous: bool) -> super::Params {
    use crate::{Hash, Hash64, palw_tb1::{mad2_profile::test_profile, paid_profile::PaidTb1Profile, panel_policy, stage_capacity}};
    let cut = 100;
    let governance = if autonomous {
        crate::palw_tb1::mad2_profile::ModelGovernanceProfile { service_grant: false, ..test_profile(cut, cut) }
    } else {
        crate::palw_tb1::mad2_profile::ModelGovernanceProfile { pause_sompi: 7, resume_sompi: 9, ..test_profile(cut, cut) }
    };
    let mut params = super::MAINNET_PARAMS;
    params.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
    params.palw_full_protocol_v1 = params.palw_current_protocol_v1;
    params.palw_common_admission_v1 = params.palw_current_protocol_v1;
    assert!(params.install_mainnet_paid_tb1(&governance).is_err());
    assert!(params.palw_tb1_bootstrap_plan_at(cut).is_none());
    assert!(params.palw_paid_registration_target(cut).is_none());
    let mut panel = panel_policy::testnet12_panel_policy().unwrap();
    panel.candidates.sort_by_key(|(actor, _)| *actor);
    panel.max_originals = 2;
    let mut stage = stage_capacity::TESTNET12_INITIAL_POLICY;
    stage.max_open_assignments = 1;
    // The signed resource budget intentionally differs from the T12 table.
    stage.partition.0[5] -= 1;
    let historical_policy = stage.id();
    stage.original_window = original_window;
    assert_eq!(stage.id() != historical_policy, original_window);
    let mut target = [0; 33];
    target[1] = 127;
    let card = PaidTb1Profile {
        predecessor_plan: Hash64::from_u64_word(55), predecessor_params: Hash::from_u64_word(56), stage_capacity: stage,
        activation_daa: cut, difficulty: Hash64::from_u64_word(33), target, court: court_clock(cut),
        bmr1: crate::palw_bmr1_consent::Policy { from_daa: cut, panel_principal: 1, registrant_principal: 1, miner_cap: 1,
            max_review_daa: governance.max_retirement_review_daa, unwind_units: 2, service_period_daa: 1 }, panel,
    };
    let mut payload = params.genesis.coinbase_payload.to_vec();
    payload.extend(card.genesis_trailer().unwrap());
    payload.extend(if autonomous { governance.autonomous_genesis_trailer() } else { governance.genesis_trailer() }.unwrap());
    params.genesis.coinbase_payload = Box::leak(payload.into_boxed_slice());
    params.genesis.hash_merkle_root = crate::merkle::calc_hash_merkle_root(params.genesis.build_genesis_transactions().iter());
    params.genesis.hash = crate::header::Header::from(&params.genesis).hash;
    params.install_mainnet_paid_tb1(&governance).unwrap();
    assert!(params.mainnet_paid_tb1_matches_genesis());
    assert!(params.palw_paid_registration_target(cut - 1).is_none());
    assert!(!params.palw_t12_initial_recovery_active_at(cut));
    assert!(params.palw_common_recovery_active_at(cut));
    assert_eq!(params.palw_tb1_bootstrap_plan_at(cut), Some(card.predecessor_plan));
    assert_eq!(params.palw_tb1_stage_capacity_policy().unwrap().original_window, original_window);
    assert_eq!(params.palw_tb1_stage_capacity_policy().unwrap().id(), card.stage_capacity.id());
    assert_eq!(panel_policy::public_panel_policy(&params, cut).unwrap().id(), card.panel.id());
    assert!(params.palw_paid_registration_target(cut).is_none());
    params.palw_winner_service_capacity = Some(service_capacity());
    assert_eq!(params.palw_paid_registration_target(cut), Some((card.difficulty, target)));
    let mut invalid = params.clone();
    invalid.palw_winner_difficulty = None;
    assert!(invalid.palw_paid_registration_target(cut).is_none());
    assert!(!invalid.mainnet_paid_tb1_matches_genesis());
    params
}

#[test]
fn mainnet_role_generation_requires_the_funded_autonomous_predecessor_and_its_own_cut() {
    use crate::{Hash, Hash64, palw_tb1::common_role::handover::{generation::Rules, restart::RestartWindows}};
    // Exercise only the generation predecessor and signer scope. This fixture
    // supplies no funded Job ledger and does not enable any shipped preset.
    let candidate = |p: &super::Params| Rules {
        prior_params: p.consensus_params_id(),
        prior_schedule: p.consensus_schedule_id(),
        genesis: p.genesis.hash,
        activation_daa: 500,
        blue_after_result: [[240, 304, 328, 352, 376, 400], [64, 128, 152, 176, 200, 418], [460, 524, 548, 572, 596, 620]],
        daa_after_start: [[100, 110], [112, 120], [160, 185]],
        max_shift: 3,
        receipt_calendar: true,
        candidate_intent: false,
        bounded_role_controls: false,
        protected_key_intake: false,
        shared_job_capacity: false,
        edge_commitments: None,
        follow_plan: None,
        restart: Some(RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 }),
    };
    let legacy = paid_mainnet_genesis(true, false);
    assert!(!candidate(&legacy).valid(&legacy));
    let mut p = paid_mainnet_genesis(true, true);
    let rule = candidate(&p);
    let cut = p.palw_common_recovery_cut().unwrap();
    // There is no MAD2 first-enrollment ballot and the governance service
    // has already expired. Neither is a ROLE authorization.
    assert!(p.palw_mad2_first.is_none());
    assert!(p.mainnet_model_profile().unwrap().service_until_exclusive < rule.activation_daa);
    assert!(rule.valid(&p));
    assert!(!Rules { activation_daa: cut, ..rule }.valid(&p));
    assert!(!Rules { activation_daa: u64::MAX, ..rule }.valid(&p));
    assert!(!Rules { prior_params: Hash::default(), ..rule }.valid(&p));
    assert!(!Rules { prior_schedule: Hash::default(), ..rule }.valid(&p));
    assert!(!Rules { genesis: legacy.genesis.hash, ..rule }.valid(&p));
    let diagnostic = Rules { edge_commitments: Some([1, 2, 3].map(Hash64::from_u64_word)), ..rule };
    assert!(!diagnostic.valid(&p));
    assert!(p.mainnet_tb1_generation_profile_at(rule.activation_daa).is_none());
    let first = crate::palw_tb1::common_rebootstrap::authorized_ruleset(&p).unwrap();
    p.palw_tb1_generation = Some(rule);
    assert_eq!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&p), Some(first));
    assert_eq!(p.consensus_params_id_at_role_cut(rule.activation_daa - 1), rule.prior_params);
    assert_ne!(p.consensus_params_id_at_role_cut(rule.activation_daa), rule.prior_params);
    assert!(p.mainnet_tb1_generation_profile_at(rule.activation_daa - 1).is_none());
    assert!(p.mainnet_tb1_generation_profile_at(rule.activation_daa).is_some());
    // This fixture isolates the native generation validator and the exact
    // writer history. It has no funded model ledger or startup approval.
    p.validate_public_predecessor_pins().unwrap();
    let history = super::mainnet_activation::collect_history(&p).unwrap();
    assert_eq!(history, vec![
        (0, rule.prior_params, rule.prior_schedule),
        (rule.activation_daa, p.consensus_params_id(), p.consensus_schedule_id()),
    ]);
    let encoded = serde_json::to_vec(&super::OverrideParams::from(p.clone())).unwrap();
    let decoded: super::OverrideParams = serde_json::from_slice(&encoded).unwrap();
    let mut replay = paid_mainnet_genesis(true, true);
    replay.palw_tb1_generation = decoded.palw_tb1_generation;
    replay.validate_public_predecessor_pins().unwrap();
    assert_eq!(history, super::mainnet_activation::collect_history(&replay).unwrap());
    for daa in [499, 500, 501, 499] {
        let row = history.iter().rev().find(|row| row.0 <= daa).unwrap();
        assert_eq!(replay.consensus_params_id_at_role_cut(daa), row.1);
        assert_eq!(replay.mainnet_tb1_generation_profile_at(daa).is_some(), daa >= rule.activation_daa);
    }
    replay.palw_tb1_generation.as_mut().unwrap().prior_schedule = Hash::default();
    assert!(replay.validate_public_predecessor_pins().is_err());
    assert!(super::mainnet_activation::collect_history(&replay).is_err());
    p.palw_tb1_generation = Some(diagnostic);
    assert!(p.mainnet_tb1_generation_profile_at(rule.activation_daa).is_none());
    p.palw_tb1_generation = None;
    let (_, card) = p.palw_mainnet_paid_tb1.as_mut().unwrap();
    std::sync::Arc::make_mut(card).stage_capacity.partition.0[5] -= 1;
    assert!(!candidate(&p).valid(&p));
}

#[test]
fn paid_genesis_cannot_issue_legacy_licences_even_before_its_first_job() {
    let object = crate::palw_state_v2::PalwConsensusObjectV2::ClassShardPlanDeclared {
        class_id: crate::Hash64::from_u64_word(1), shard_count: 2, signature: vec![1],
    };
    let paid = paid_mainnet_genesis(true, true);
    let cut = paid.mainnet_paid_tb1_profile().unwrap().activation_daa;
    for daa in [cut - 1, cut, cut + 1, cut - 1] {
        assert!(!paid.palw_lifecycle_kind_fences_v1().kind_in_force_at(&object, daa));
        assert!(super::MAINNET_PARAMS.palw_lifecycle_kind_fences_v1().kind_in_force_at(&object, daa));
        assert!(super::TESTNET_PARAMS.palw_lifecycle_kind_fences_v1().kind_in_force_at(&object, daa));
    }
}

#[test]
fn mainnet_schedule_requires_its_own_paid_service_and_selected_anchor() {
    let mut params = check_paid_mainnet_genesis(true);
    let cut = params.mainnet_paid_tb1_profile().unwrap().activation_daa;
    let mut policy = synthetic_schedule(cut, [7; 32]);
    assert!(params.palw_schedule_candidate_valid(&policy));
    assert!(params.palw_winner_schedule_policy().is_none());

    // Funding may precede selection of the actual plan. Neither an empty
    // anchor nor an early schedule is usable, even after the service cut.
    let anchor = policy.plan_anchor;
    policy.plan_anchor = crate::Hash64::default();
    params.palw_exec_schedule = Some(policy);
    assert!(params.palw_schedule_candidate_valid(&policy));
    assert!(params.palw_winner_schedule_policy().is_none());
    policy.plan_anchor = anchor;
    policy.activation_daa = cut - 1;
    params.palw_exec_schedule = Some(policy);
    assert!(!params.palw_schedule_candidate_valid(&policy));
    assert!(params.palw_active_exec_schedule_at(cut).is_none());

    policy.activation_daa = cut + 1;
    params.palw_exec_schedule = Some(policy);
    assert_eq!(params.palw_winner_schedule_policy(), Some(policy));
    assert!(params.palw_active_exec_schedule_at(cut).is_none());
    assert_eq!(params.palw_active_exec_schedule_at(cut + 1), Some(policy));
    assert_eq!(params.palw_active_exec_schedule_at(cut + 2), Some(policy));

    let absent: [fn(&mut super::Params); 9] = [
        |p| p.palw_mainnet_paid_tb1 = None,
        |p| p.palw_common_admission_v1 = None,
        |p| p.palw_tb1_common_roles_v1 = None,
        |p| p.palw_winner_service_capacity = None,
        |p| p.palw_winner_difficulty = None,
        |p| p.palw_ticket_qualified_panel_v1 = None,
        |p| p.palw_bmr1_policy = None,
        |p| p.palw_winner_court_clock = None,
        |p| p.genesis.hash = crate::Hash64::default(),
    ];
    for mutate in absent {
        let mut invalid = params.clone();
        mutate(&mut invalid);
        assert!(!invalid.palw_schedule_candidate_valid(&policy));
        assert!(invalid.palw_winner_schedule_policy().is_none());
        assert!(invalid.palw_active_exec_schedule_at(cut + 1).is_none());
    }

    let mut state = crate::palw_state_v2::PalwChainStateV2::genesis();
    state.set_last_point_for_tests(Some(crate::palw_state_v2::PalwBlockContextV2 {
        block: crate::Hash64::from_u64_word(4), daa_score: cut, blue_score: 1, subsidy: 0,
    }));
    let partition = params.palw_tb1_stage_capacity_policy().map(|stage| stage.partition.0);
    assert!(state.can_record_schedule_history(&policy, partition).unwrap());
    assert!(state.can_record_schedule_history(&policy, None).is_err());

    // Fits the T12 table exactly, but exceeds this genesis's storage stock.
    policy.schedule_partition.0[5] = crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.partition.0[5];
    assert!(state.can_record_schedule_history(&policy, partition).is_err());
    params.palw_exec_schedule = Some(policy);
    assert!(!params.palw_schedule_candidate_valid(&policy));
    assert!(params.palw_winner_schedule_policy().is_none());
}

#[test]
fn paid_genesis_payload_reopens_exact_first_lead_and_original_recovery() {
    use crate::{Hash64, palw_bond_budget_v1::first_lead::Policy};
    let mut p = paid_mainnet_genesis(true, true);
    let terms = p.mainnet_model_profile().unwrap();
    let paid = p.mainnet_paid_tb1_profile().unwrap().clone();
    let cut = terms.activation_daa;
    let first = Policy {
        activation: cut,
        epoch_daa: 128,
        epoch_reward_limit: 100,
        dedicated_leads: 2,
        dedicated_reward: 10,
        lead_reward: 1,
        lifetime_daa: 16,
        budget_digest: Hash64::from_u64_word(97),
    };
    assert!(super::startup_protocol::verify_paid(&p).is_err());
    let install = |p: &mut super::Params, payload: Vec<u8>| {
        p.genesis.coinbase_payload = Box::leak(payload.into_boxed_slice());
        p.genesis.hash_merkle_root = crate::merkle::calc_hash_merkle_root(p.genesis.build_genesis_transactions().iter());
        p.genesis.hash = crate::header::Header::from(&p.genesis).hash;
        p.install_mainnet_paid_tb1(&terms).unwrap();
    };
    let payload = super::mainnet_paid_payload(&first, &paid, terms).unwrap();
    install(&mut p, payload.clone());
    assert_eq!(p.first_lead_genesis_policy(), Some(first));
    super::startup_protocol::verify_paid(&p).unwrap();
    for daa in [cut - 1, cut, cut + 1] {
        assert_eq!(p.palw_exec_service_active_at(daa), daa >= cut);
        assert_eq!(p.palw_mad2_plan_at(daa), (daa >= cut).then_some(terms.admission_plan));
        assert_eq!(p.palw_tb1_bootstrap_plan_at(daa), (daa >= cut).then_some(paid.predecessor_plan));
        assert!(!p.realtime_exec_active_at(daa));
    }
    assert!(super::mainnet_paid_payload(&Policy { activation: cut - 1, ..first }, &paid, terms).is_err());
    let mut different = terms;
    different.full_protocol_daa -= 1;
    assert!(super::mainnet_paid_payload(&first, &paid, different).is_err());
    different = terms;
    different.service_grant = true;
    assert!(super::mainnet_paid_payload(&first, &paid, different).is_err());
    // An intact suffix on top of another valid card must not be accepted.
    let mut duplicate = payload.clone();
    duplicate.extend_from_slice(&payload[crate::config::genesis::MAINNET_COINBASE_PREFIX.len()..]);
    install(&mut p, duplicate);
    assert!(super::startup_protocol::verify_paid(&p).is_err());
}

#[test]
fn mainnet_default_entry_points_share_the_release_and_schedule() {
    let p = super::try_mainnet_shipped_params().unwrap();
    for other in [super::Params::from(p.net), super::Params::from(super::NetworkType::Mainnet),
        crate::config::drill::palw_chain_params_v1(p.net, None).unwrap()]
    {
        assert_eq!(p.genesis.hash, other.genesis.hash);
        assert_eq!(p.consensus_params_id(), other.consensus_params_id());
        assert_eq!(p.consensus_schedule_id(), other.consensus_schedule_id());
    }
}
