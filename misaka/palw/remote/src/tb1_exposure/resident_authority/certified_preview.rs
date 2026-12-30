//! Local arithmetic fixtures mirror the native profile and FastCourt test
//! schedules. These do not set or activate network defaults.
use super::*;
use kaspa_consensus_core::{
    palw_fast_final600::{FastFinalProfileV1, PAYLOAD_EXPIRE_MS},
    palw_tb1::winner_capacity::{LocalEvidencePolicy, ServiceVector, SplitFilingPolicy, fast_court::FastCourtPolicyV1},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

/// Explicit arithmetic fixture, never a deployed network preset.
fn profile() -> FastFinalProfileV1 {
    use kaspa_consensus_core::palw_canonical_ccu_v1::{CanonicalMeterPolicyV1,CanonicalCostTableV1,CanonicalJobGeometryV1};
    let meter=CanonicalMeterPolicyV1 {
        version:1,primitive_set:h(90),table:CanonicalCostTableV1{version:1,matmul_mac:1,
            elementwise:1,transcendental:2,weight_dtype_priced:true},
        reference:CanonicalJobGeometryV1{input_tokens:1,generated_tokens:1},reference_contract:h(91),work_unit:1,
        max_program_bytes:1024,max_logical_nodes:1024,max_positions:128,max_route_facts:128,
        max_route_values:128,max_facts_bytes:100_000,max_ccu:1_000_000,
    };
    FastFinalProfileV1 {
        network: h(1),
        activation_daa: 10,
        origin_ms: 1_800_000_000_000,
        capacity_commitment: h(2),
        carrier_policy: h(3),
        job_class: h(4),
        max_payload_bytes: 1_000_000,
        court: test_policy(),
        economics: Some(kaspa_consensus_core::palw_minimal_economics_v1::MinimalEconomicsPolicyV1 {
            version:1,meter:meter.id(),reference_job:meter.reference_job_id(),
            target_rule:kaspa_consensus_core::palw_minimal_economics_v1::target_rule_id(),
            reward_rule:kaspa_consensus_core::palw_minimal_economics_v1::reward_rule_id(),reward_budget_policy:h(92),
            base_reward_sompi:100,work_unit:meter.work_unit,target_cap:[255;32],
        }),
        meter: Some(meter),
        retarget: Some(kaspa_consensus_core::palw_natural_target_v1::NaturalTargetPolicyV1 {
            version:1,clock_policy:h(3),observation_window_ms:600_000,
            minimum_target:[1;32],initial_target:[128;32],maximum_target:[255;32],
            decrease_numerator:1,decrease_denominator:2,increase_numerator:2,increase_denominator:1,
            max_winners_per_window:32,max_retained_snapshots:4,
        }),
        max_jobs_per_cycle: 1,
        review: Some(kaspa_consensus_core::palw_minimal_review_v1::MinimalReviewPolicyV1 {
            version:2,clock_policy:h(3),operator_boundary_policy:kaspa_consensus_core::palw_minimal_review_v1::operator::boundary_policy_id(),
            candidate_rules:kaspa_consensus_core::palw_minimal_review_v1::hash_order_rule_id(),max_candidates:4,max_active_reviews:2,
            max_registered_operators:8,max_operator_registrations:16,
            randomness:kaspa_consensus_core::palw_minimal_randomness_v1::ReviewRandomnessPolicyV1 {
                version:2,exchange_end_ms:10,complaints_end_ms:20,reveals_end_ms:30,consistent_end_ms:40,
                ready_end_ms:50,freeze_end_ms:60,release_end_ms:70,certificate_end_ms:80,
            },
            supply:kaspa_consensus_core::palw_minimal_review_v1::supply::MinimalSupplyPolicyV1 {
                version:2,probe_rule:kaspa_consensus_core::palw_minimal_review_v1::supply::probe_rule_id(),probes_per_tree:1,
                startup_timeout_ms:10_000,max_probe_bytes:100_000,max_probe_fee_sompi:1_000,max_simultaneous_probes:1,
            },
            max_replacements:1,response_timeout_ms:1_000,role_liability_sompi:[100;2],role_fee_cap_sompi:[10;2],
            replacement_fee_cap_sompi:[10;2],max_retained_bytes:1_000_000,
        }),
    }
}

fn test_policy() -> FastCourtPolicyV1 {
    FastCourtPolicyV1 {
        version: 1,
        service_interval_ms: 1,
        data_ms: 1000,
        reexecution_ms: 180000,
        filing_ms: 1000,
        adjudication_ms: 1000,
        inclusion_ms: 1000,
        replay_units_per_ms: 1_000_000,
        network_stock_bytes: 1 << 30,
        evidence_bytes: 1 << 20,
        source_body_bytes: 1 << 16,
        max_position_tiles: 1024,
        local: LocalEvidencePolicy {
            from_daa: 1,
            concurrent_cases: 1,
            openings_per_case: 2,
            parameter_pieces_per_case: 1,
            parallel_openings: 1,
        },
        split: SplitFilingPolicy { from_daa: 1, cases_per_claim: 1, witness_bytes: 256, chunk_bytes: 128, min_fee_per_part: 1 },
        per_turn: ServiceVector { compute_mass: 1 << 20, transient_mass: 1 << 20, verification_units: 1_000_000 },
        aggregate_per_interval: ServiceVector { compute_mass: 1 << 24, transient_mass: 1 << 24, verification_units: 16_000_000 },
        max_active_claims: 16,
    }
}

fn preview(version: u16, certified_start_floor: Option<u64>) -> InitialLeasePreviewV1 {
    let profile = profile();
    let policy = CycleLeasePolicyTermsV1 {
        version, genesis:h(1), consensus_params:Default::default(), consensus_schedule:Default::default(),
        profile:profile.id(), owner:h(3), worker:h(4), initial_assignment:h(5), initial_authority:h(6),
        initial_source_anchor:h(10), maximum_successor_generations:1, not_before_daa:10, expires_daa:60,
        drain_until_daa:90, first_sequence:8, end_sequence_exclusive:20, cycles_per_lease:4,
        maximum_leases:2, maximum_exchange_attempts_per_peer:2, maximum_exchange_bytes:1_000_000,
        per_seat_exposure_sompi:20, maximum_total_exposure_sompi:40, resources:Resources([1;6]),
        phases:PreparationPhasesV1::CANDIDATE, coverage_until_ms:profile.cycle_start(19).unwrap()+PAYLOAD_EXPIRE_MS,
        maximum_service_until_daa:100, maximum_evidence_until_daa:200,
    };
    let source = CycleLeaseSourceFactsV1 {
        source_anchor:h(10), source_daa_score:11, source_cycle_sequence:2,
        role_assignment:h(5), role_epoch:1, operational_keys:[h(4),h(11),h(12),h(13)],
        original_service_until_exclusive_daa:100, original_evidence_until_exclusive_daa:200,
    };
    InitialLeasePreviewV1 {profile, policy, source, certified_start_floor, derived_lease:None}
}

#[test]
fn resident_pair_uses_the_source_cycle_and_never_reopens_the_signed_horizon() {
    let terms = preview(CycleLeaseV1::RESIDENT, None).policy;
    assert_eq!(terms.lease_window(0, None).unwrap(), Some((8, 12)));
    assert_eq!(terms.lease_window(5, None).unwrap(), Some((9, 13)));
    assert_eq!(terms.lease_window(15, None).unwrap(), Some((19, 20)));
    assert_eq!(terms.lease_window(16, None).unwrap(), None);
    assert!(terms.lease_window(5, Some(9)).is_err());
    assert!(terms.lease_window(u64::MAX - 3, None).is_err());
}

#[test]
fn certified_floor_moves_the_grant_without_ever_widening_the_policy() {
    let mut p = preview(CycleLeaseV1::CERTIFIED_SUCCESSOR, Some(6));
    let signed = borsh::to_vec(&p.policy).unwrap();
    for (floor, first, end) in [(6,8,12), (8,8,12), (11,11,15), (19,19,20)] {
        p.certified_start_floor=Some(floor);
        let lease=p.lease().unwrap();
        assert_eq!((lease.first_sequence,lease.end_sequence_exclusive),(first,end));
        assert_eq!(lease.funding_intent,lease.funding_intent_id());
        assert_eq!(lease.capacity_reservation,lease.capacity_reservation_id());
        assert_eq!(borsh::to_vec(&p.policy).unwrap(),signed);
    }
    assert!(p.policy.from_certified_source(&p.profile,&p.source,20).unwrap().is_none());
    p.policy.coverage_until_ms-=1;
    assert!(p.lease().is_err());
}

#[test]
fn a_new_floor_cannot_reuse_an_old_derived_lease() {
    let mut p=preview(CycleLeaseV1::CERTIFIED_SUCCESSOR,Some(8));
    p.derived_lease=Some(p.lease().unwrap());
    let mut reloaded:InitialLeasePreviewV1=serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(reloaded.lease().is_ok());
    reloaded.certified_start_floor=Some(10);
    assert!(reloaded.lease().is_err());
    reloaded.derived_lease=None;
    let revised=reloaded.lease().unwrap();
    let original=p.derived_lease.unwrap();
    assert_ne!(revised.funding_intent,original.funding_intent);
    assert_ne!(revised.capacity_reservation,original.capacity_reservation);
}

#[test]
fn missing_or_malformed_certificate_floors_are_not_inferred() {
    let mut p=preview(CycleLeaseV1::CERTIFIED_SUCCESSOR,None);
    assert!(p.lease().is_err());
    assert!(p.policy.from_source(&p.profile,&p.source).is_err());
    for floor in [0,5,u64::MAX] {
        assert!(p.policy.from_certified_source(&p.profile,&p.source,floor).is_err());
    }
    p.source.source_cycle_sequence=u64::MAX-3;
    assert!(p.policy.from_certified_source(&p.profile,&p.source,8).is_err());
}

#[test]
fn pre_v4_json_omits_the_floor_and_rejects_its_use() {
    for version in [1,CycleLeaseV1::INDEPENDENT,CycleLeaseV1::RESIDENT] {
        let p=preview(version,None);
        let prior=serde_json::to_string(&p).unwrap();
        let legacy = format!(
            r#"{{"profile":{},"policy":{},"source":{},"derived_lease":null}}"#,
            serde_json::to_string(&p.profile).unwrap(),
            serde_json::to_string(&p.policy).unwrap(),
            serde_json::to_string(&p.source).unwrap(),
        );
        assert_eq!(prior,legacy);
        let loaded:InitialLeasePreviewV1=serde_json::from_str(&prior).unwrap();
        assert_eq!(serde_json::to_string(&loaded).unwrap(),prior);
        let lease=loaded.lease().unwrap();
        assert_eq!((lease.first_sequence,lease.end_sequence_exclusive),(8,12));
        assert!(loaded.policy.from_certified_source(&loaded.profile,&loaded.source,8).is_err());
        for extra in [r#""certified_start_floor":null"#, r#""certified_start_floor":8,"certified_start_floor":9"#] {
            let doc=format!("{{{extra},{}",&prior[1..]);
            assert!(serde_json::from_str::<InitialLeasePreviewV1>(&doc).is_err());
        }
    }
}

#[test]
fn native_predecessor_end_yields_an_adjacent_non_overlapping_v4_range() {
    use kaspa_consensus_core::palw_fast_worker_v1::lease_source::certified_start_floor;
    let predecessor = preview(CycleLeaseV1::RESIDENT, None).lease().unwrap();
    let mut successor = preview(CycleLeaseV1::CERTIFIED_SUCCESSOR, None);
    successor.source.role_epoch = 2;
    successor.source.role_assignment = h(25);
    successor.source.source_anchor = h(26);
    successor.policy.initial_assignment = h(25);
    successor.policy.initial_source_anchor = h(26);
    successor.certified_start_floor = Some(certified_start_floor(&successor.source, &[predecessor]).unwrap());
    let next = successor.lease().unwrap();
    assert_eq!(next.first_sequence, predecessor.end_sequence_exclusive);
    assert!(!next.conflicts(&predecessor));
}
