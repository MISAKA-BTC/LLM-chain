use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

/// Explicit arithmetic fixture, never a deployed network preset.
pub(super) fn profile() -> FastFinalProfileV1 {
    use crate::palw_canonical_ccu_v1::{CanonicalCostTableV1, CanonicalJobGeometryV1, CanonicalMeterPolicyV1};
    let meter = CanonicalMeterPolicyV1 {
        version: 1,
        primitive_set: h(90),
        table: CanonicalCostTableV1 { version: 1, matmul_mac: 1, elementwise: 1, transcendental: 2, weight_dtype_priced: true },
        reference: CanonicalJobGeometryV1 { input_tokens: 1, generated_tokens: 1 },
        reference_contract: h(91),
        work_unit: 1,
        max_program_bytes: 1024,
        max_logical_nodes: 1024,
        max_positions: 128,
        max_route_facts: 128,
        max_route_values: 128,
        max_facts_bytes: 100_000,
        max_ccu: 1_000_000,
    };
    FastFinalProfileV1 {
        network: h(1),
        activation_daa: 10,
        origin_ms: 1_800_000_000_000,
        capacity_commitment: h(2),
        carrier_policy: h(3),
        job_class: h(4),
        max_payload_bytes: 1_000_000,
        court: crate::palw_tb1::winner_capacity::fast_court::test_policy(),
        economics: Some(crate::palw_minimal_economics_v1::MinimalEconomicsPolicyV1 {
            version: 1,
            meter: meter.id(),
            reference_job: meter.reference_job_id(),
            target_rule: crate::palw_minimal_economics_v1::target_rule_id(),
            reward_rule: crate::palw_minimal_economics_v1::reward_rule_id(),
            reward_budget_policy: h(92),
            base_reward_sompi: 100,
            work_unit: meter.work_unit,
            target_cap: [255; 32],
        }),
        meter: Some(meter),
        retarget: Some(crate::palw_natural_target_v1::NaturalTargetPolicyV1 {
            version: 1,
            clock_policy: h(3),
            observation_window_ms: 600_000,
            minimum_target: [1; 32],
            initial_target: [128; 32],
            maximum_target: [255; 32],
            decrease_numerator: 1,
            decrease_denominator: 2,
            increase_numerator: 2,
            increase_denominator: 1,
            max_winners_per_window: 32,
            max_retained_snapshots: 4,
        }),
        max_jobs_per_cycle: 1,
        review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 {
            version: 2,
            clock_policy: h(3),
            operator_boundary_policy: crate::palw_minimal_review_v1::operator::boundary_policy_id(),
            candidate_rules: crate::palw_minimal_review_v1::hash_order_rule_id(),
            max_candidates: 4,
            max_active_reviews: 2,
            max_registered_operators: 8,
            max_operator_registrations: 16,
            randomness: crate::palw_minimal_randomness_v1::ReviewRandomnessPolicyV1 {
                version: 2,
                exchange_end_ms: 10,
                complaints_end_ms: 20,
                reveals_end_ms: 30,
                consistent_end_ms: 40,
                ready_end_ms: 50,
                freeze_end_ms: 60,
                release_end_ms: 70,
                certificate_end_ms: 80,
            },
            supply: crate::palw_minimal_review_v1::supply::MinimalSupplyPolicyV1 {
                version: 2,
                probe_rule: crate::palw_minimal_review_v1::supply::probe_rule_id(),
                probes_per_tree: 1,
                startup_timeout_ms: 10_000,
                max_probe_bytes: 100_000,
                max_probe_fee_sompi: 1_000,
                max_simultaneous_probes: 1,
            },
            max_replacements: 1,
            response_timeout_ms: 1_000,
            role_liability_sompi: [100; 2],
            role_fee_cap_sompi: [10; 2],
            replacement_fee_cap_sompi: [10; 2],
            max_retained_bytes: 1_000_000,
        }),
    }
}

fn terms() -> CycleTermsV1 {
    let p = profile();
    CycleTermsV1 {
        version: 1,
        profile: p.id(),
        network: p.network,
        origin_ms: p.origin_ms,
        cycle_sequence: 7,
        cycle_start_ms: p.cycle_start(7).unwrap(),
        role_assignment: h(5),
        role_epoch: 3,
        exec_round: h(6),
        panel_round: h(7),
        source_anchor: h(8),
        registration_set: h(9),
        funding_reservation: h(10),
        resource_envelope: p.capacity_commitment,
        job_class: p.job_class,
        max_payload_bytes: p.max_payload_bytes,
        court_policy: p.court.id(),
    }
}

#[test]
fn minimal_start_cycle_and_mean_natural_win_target_are_distinct() {
    let p = profile();
    assert_eq!(EXECUTION_CYCLE_MS, 600_000);
    assert_eq!(MEAN_NATURAL_WIN_INTERVAL_MS, 600_000);
    assert_eq!(p.cycle_start(8).unwrap() - p.cycle_start(7).unwrap(), EXECUTION_CYCLE_MS);
    let mut invalid = p;
    invalid.max_jobs_per_cycle = 0;
    assert!(invalid.validate().is_err());
    assert!(native_activation_ready(&p).is_ok());
}

#[test]
fn fast_final_nonzero_origin_is_converted_once() {
    let t = terms();
    let elapsed = t.cycle_sequence * EXECUTION_CYCLE_MS + FINAL_WINDOW_MS[0];
    assert_eq!(t.absolute_clock(elapsed).unwrap(), ConsensusTimeMs(t.cycle_start_ms + FINAL_WINDOW_MS[0]));
    assert!(!t.calendar().unwrap().accepts_final(ConsensusTimeMs(elapsed)));
    assert!(t.calendar().unwrap().accepts_final(t.absolute_clock(elapsed).unwrap()));
    assert!(t.absolute_clock(u64::MAX).is_err());
    let p = profile();
    assert_eq!(p.preparation_range(ConsensusTimeMs(t.cycle_start_ms)), Some(7..=9));
    assert_eq!(p.cycle_at(ConsensusTimeMs(p.origin_ms - 1)), None);
}

#[test]
fn fast_final_signed_cycle_has_exact_bounded_wire_and_no_deadline_extension() {
    let t = terms();
    assert_eq!(borsh::to_vec(&t).unwrap().len(), CycleTermsV1::WIRE_BYTES);
    assert_eq!(borsh::from_slice::<CycleTermsV1>(&borsh::to_vec(&t).unwrap()).unwrap(), t);
    t.check_profile(&profile(), 10).unwrap();
    assert!(t.check_profile(&profile(), 9).is_err());
    assert!(CycleTermsV1 { cycle_start_ms: t.cycle_start_ms + 1, ..t }.validate().is_err());
    assert!(CycleTermsV1 { panel_round: t.exec_round, ..t }.validate().is_err());
    assert!(CycleTermsV1 { cycle_sequence: u64::MAX, ..t }.validate().is_err());
    assert!(CycleCalendarV1::new(u64::MAX - PAYLOAD_EXPIRE_MS + 1).is_err());
    let changed = FastFinalProfileV1 { origin_ms: profile().origin_ms + 1, ..profile() };
    assert_ne!(changed.id(), profile().id());
    assert!(t.check_profile(&changed, 10).is_err());
}

#[test]
fn fast_final_round_separates_role_cycle_purpose_and_source() {
    let t = terms();
    let r = ExecutionRoundRefV2 {
        version: 2,
        network: t.network,
        profile: t.profile,
        role_assignment: t.role_assignment,
        role_epoch: t.role_epoch,
        cycle_sequence: t.cycle_sequence,
        purpose: PurposeV2::Exec,
        source_anchor: t.source_anchor,
        context_commitment: h(90),
        start_ms: t.cycle_start_ms,
        end_exclusive_ms: t.cycle_start_ms + EXECUTION_CYCLE_MS,
    };
    let panel = ExecutionRoundRefV2 { purpose: PurposeV2::Panel, context_commitment: h(91), ..r };
    let bound = CycleTermsV1 { exec_round: r.id(), panel_round: panel.id(), ..t };
    r.check_cycle(&bound, PurposeV2::Exec).unwrap();
    panel.check_cycle(&bound, PurposeV2::Panel).unwrap();
    assert!(r.check_cycle(&bound, PurposeV2::Panel).is_err());
    for changed in [
        ExecutionRoundRefV2 { version: 1, ..r },
        ExecutionRoundRefV2 { role_epoch: r.role_epoch + 1, ..r },
        ExecutionRoundRefV2 { cycle_sequence: r.cycle_sequence + 1, ..r },
        ExecutionRoundRefV2 { source_anchor: h(92), ..r },
        ExecutionRoundRefV2 { context_commitment: h(93), ..r },
        ExecutionRoundRefV2 { purpose: PurposeV2::GateC, ..r },
    ] {
        assert_ne!(changed.id(), r.id());
        assert!(changed.check_cycle(&bound, PurposeV2::Exec).is_err());
    }
}

#[test]
fn fast_final_clock_cannot_reopen_a_window() {
    let old = ConsensusTimeMs(42_000);
    assert_eq!(advance_clock(old, 41_999), old);
    assert_eq!(advance_clock(old, 42_000), old);
    assert_eq!(advance_clock(old, 42_001), ConsensusTimeMs(42_001));
    assert_eq!(advance_clock(ConsensusTimeMs(u64::MAX), 0), ConsensusTimeMs(u64::MAX));
}

#[test]
fn minimal_review_keeps_a_natural_target_with_losing_tickets() {
    let target_bytes = natural_target();
    let target = crate::palw_tb1::exec_registration::exec_target_threshold(&target_bytes).unwrap();
    assert!(target.admits_ticket_be(&[0; 32]));
    assert!(!target.admits_ticket_be(&[255; 32]));
    assert!(crate::palw_tb1::exec_registration::exec_target_threshold(&[1; 33]).is_none());
}
fn natural_target() -> [u8; 33] {
    let mut target = [0; 33];
    target[1] = 128;
    target
}

#[test]
fn fast_final_wrapper_is_strict_and_legacy_is_unchanged() {
    use registration::*;
    assert!(split_wrapper(b"legacy unrelated prefix").unwrap().is_none());
    assert!(split_wrapper(CONTEXT_DOMAIN).is_err());
    let mut bad = CONTEXT_DOMAIN.to_vec();
    bad.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(split_wrapper(&bad).is_err());
    assert!(wrap(b"legacy unrelated prefix", terms()).is_err());
}

#[test]
fn fast_final_permit_equivocation_keeps_one_spend_right() {
    use permit::*;
    let p = DeterministicCarrierPermitV1 {
        version: 1,
        profile: profile().id(),
        authority: h(20),
        selected_anchor: h(21),
        global_slot: 22,
        purpose: CarrierPurposeV1::Control,
        funding_reservation: h(23),
        fee_sompi: 24,
        payload_commitment: h(25),
    };
    let changed = DeterministicCarrierPermitV1 { payload_commitment: h(26), ..p };
    assert_ne!(p.id(), changed.id());
    assert_eq!(p.spend_key(), changed.spend_key());
    assert_ne!(p.spend_key(), DeterministicCarrierPermitV1 { global_slot: p.global_slot + 1, ..p }.spend_key());
    assert_eq!(p.spend_key(), DeterministicCarrierPermitV1 { purpose: CarrierPurposeV1::Exec, ..p }.spend_key());
}

#[test]
fn native_activation_requires_every_supported_policy_and_preserves_the_explicit_cut() {
    let p = profile();
    native_activation_ready(&p).unwrap();
    assert!(!p.active_at(p.activation_daa - 1));
    assert!(p.active_at(p.activation_daa));
    for missing in [
        FastFinalProfileV1 { economics: None, ..p },
        FastFinalProfileV1 { meter: None, ..p },
        FastFinalProfileV1 { retarget: None, ..p },
        FastFinalProfileV1 { review: None, ..p },
    ] {
        assert!(native_activation_ready(&missing).is_err());
        assert!(!missing.active_at(p.activation_daa));
    }
    let review = p.review.unwrap();
    let retarget = p.retarget.unwrap();
    let economics = p.economics.unwrap();
    for invalid in [
        FastFinalProfileV1 {
            review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 { clock_policy: h(999), ..review }),
            ..p
        },
        FastFinalProfileV1 {
            review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 { operator_boundary_policy: h(999), ..review }),
            ..p
        },
        FastFinalProfileV1 {
            review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 { candidate_rules: h(999), ..review }),
            ..p
        },
        FastFinalProfileV1 {
            review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 { max_operator_registrations: 0, ..review }),
            ..p
        },
        FastFinalProfileV1 {
            review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 { response_timeout_ms: u64::MAX, ..review }),
            ..p
        },
        FastFinalProfileV1 {
            review: Some(crate::palw_minimal_review_v1::MinimalReviewPolicyV1 { replacement_fee_cap_sompi: [0; 2], ..review }),
            ..p
        },
        FastFinalProfileV1 {
            retarget: Some(crate::palw_natural_target_v1::NaturalTargetPolicyV1 { clock_policy: h(999), ..retarget }),
            ..p
        },
        FastFinalProfileV1 {
            economics: Some(crate::palw_minimal_economics_v1::MinimalEconomicsPolicyV1 {
                work_unit: economics.work_unit + 1,
                ..economics
            }),
            ..p
        },
    ] {
        assert!(native_activation_ready(&invalid).is_err());
    }
    let mut short = review;
    short.supply.startup_timeout_ms = 4 * u64::from(short.supply.probes_per_tree) * p.court.claim_service_interval_ms().unwrap();
    assert!(native_activation_ready(&FastFinalProfileV1 { review: Some(short), ..p }).is_err());
    short.supply.startup_timeout_ms += 1;
    assert!(native_activation_ready(&FastFinalProfileV1 { review: Some(short), ..p }).is_ok());
    let mut aliased = review;
    aliased.randomness.release_end_ms = aliased.randomness.freeze_end_ms;
    assert!(native_activation_ready(&FastFinalProfileV1 { review: Some(aliased), ..p }).is_err());
}

#[test]
fn heartbeat_density_does_not_create_cycles_or_reopen_missed_intake() {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy;
    let p = profile();
    let policy = NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: p.origin_ms };
    let project = |parents: &[u64]| {
        let elapsed = parents.iter().fold(0, |prior, t| {
            policy.fold_elapsed_ms(Some(prior), p.origin_ms + t).unwrap()
        });
        let now = p.consensus_time(elapsed).unwrap();
        (p.cycle_at(now).unwrap(), cycle::CycleLeaseV1::intake_sequence(&p, now).unwrap())
    };
    assert_eq!(project(&[120_000, 240_000, 360_000, 480_000, 539_999]), (0, 1));
    assert_eq!(project(&[540_000, 539_999]), (0, 2));
    assert_eq!(project(&[599_999]), (0, 2));
    assert_eq!(project(&[120_000, 240_000, 360_000, 480_000, 600_000]), (1, 2));
    assert_eq!(project(&[600_000]), (1, 2));
    assert_eq!(project(&[600_000, 6_000_000, 720_000]), (10, 11));
    // Replaying a sibling restores that prefix, never the abandoned branch's peak.
    assert_eq!(project(&[600_000, 720_000]), (1, 2));
    assert!(p.consensus_time(u64::MAX).is_err());
}

#[test]
fn fast_final_monotonic_clock_preserves_legacy_rule_and_branch_restore() {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy;
    let origin = 1_800_000_000_000;
    let old = NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: origin };
    let new = NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: origin };
    assert_eq!(old.fold_elapsed_ms(Some(40_000), origin + 30_000), Some(30_000));
    assert_eq!(new.fold_elapsed_ms(Some(40_000), origin + 30_000), Some(40_000));
    assert_eq!(new.fold_elapsed_ms(Some(40_000), origin + 50_000), Some(50_000));
    assert_eq!(new.fold_elapsed_ms(Some(20_000), origin + 30_000), Some(30_000));
    assert_eq!(new.fold_elapsed_ms(None, origin), Some(0));
    assert_eq!(new.fold_elapsed_ms(Some(20_000), origin - 1), None);
}

#[test]
fn fast_final_permit_verifies_signature_branch_fee_capacity_and_one_time_right() {
    use crate::palw_tb1::stage_capacity::Resources;
    use libcrux_ml_dsa::ml_dsa_87;
    use permit::*;
    #[derive(Clone, Copy)]
    struct Source {
        allocation: PriorAllocationV1,
        spent: bool,
        closed: Option<u64>,
        on_branch: bool,
    }
    impl PriorPermitSource for Source {
        fn allocation(&self, authority: Hash64) -> Result<Option<PriorAllocationV1>, &'static str> {
            Ok((authority == self.allocation.authority).then_some(self.allocation))
        }
        fn selected_ancestor(&self, prior: Hash64, _: Hash64) -> Result<bool, &'static str> {
            Ok(self.on_branch && prior == self.allocation.selected_anchor)
        }
        fn spent(&self, _: Hash64) -> Result<bool, &'static str> {
            Ok(self.spent)
        }
        fn closed_slot(&self) -> Result<Option<u64>, &'static str> {
            Ok(self.closed)
        }
    }
    let p = profile();
    let actor = ml_dsa_87::generate_key_pair([0x31; 32]);
    let key = actor.verification_key.as_slice().try_into().unwrap();
    let carrier = DeterministicCarrierPermitV1 {
        version: 1,
        profile: p.id(),
        authority: h(30),
        selected_anchor: h(31),
        global_slot: 20,
        purpose: CarrierPurposeV1::Control,
        funding_reservation: h(32),
        fee_sompi: 100,
        payload_commitment: h(33),
    };
    let signature = ml_dsa_87::sign(&actor.signing_key, carrier.id().as_byte_slice(), SIGNATURE_DOMAIN, [0; 32]).unwrap();
    let source = Source {
        allocation: PriorAllocationV1 {
            profile: p.id(),
            policy: p.carrier_policy,
            authority: carrier.authority,
            selected_anchor: carrier.selected_anchor,
            owner_key_commitment: owner_key_commitment(key),
            global_slot: carrier.global_slot,
            purpose: carrier.purpose,
            funding_kind: PriorFundingV1::ExistingBondBudget,
            funding_reservation: carrier.funding_reservation,
            fee_sompi: carrier.fee_sompi,
            resources: Resources([100; 6]),
            max_wire_bytes: 10_000,
            lifetime_slots: 3,
        },
        spent: false,
        closed: Some(19),
        on_branch: true,
    };
    let check = |permit, elapsed, measured, bytes, view: &Source| {
        verify(
            &p,
            10,
            h(40),
            ConsensusTimeMs(p.origin_ms + elapsed),
            permit,
            key,
            signature.as_slice().try_into().unwrap(),
            carrier.payload_commitment,
            carrier.purpose,
            measured,
            bytes,
            view,
        )
    };
    let accepted = check(carrier, 20_000, Resources([50; 6]), 8_000, &source).unwrap();
    assert_eq!(accepted.spend_key(), carrier.spend_key());
    assert!(check(carrier, 19_999, Resources([50; 6]), 8_000, &source).is_err());
    assert!(check(carrier, 24_000, Resources([50; 6]), 8_000, &source).is_err());
    assert!(check(carrier, 23_999, Resources([50; 6]), 8_000, &source).is_ok());
    assert!(check(carrier, 20_000, Resources([50; 6]), 8_000, &Source { spent: true, ..source }).is_err());
    assert!(check(carrier, 20_000, Resources([50; 6]), 8_000, &Source { closed: Some(20), ..source }).is_err());
    assert!(check(carrier, 20_000, Resources([50; 6]), 8_000, &Source { on_branch: false, ..source }).is_err());
    assert!(check(carrier, 20_000, Resources([50; 6]), 10_001, &source).is_err());
    for axis in 0..6 {
        let mut excessive = [50; 6];
        excessive[axis] = 101;
        assert!(check(carrier, 20_000, Resources(excessive), 8_000, &source).is_err());
    }
    let future_credit =
        Source { allocation: PriorAllocationV1 { funding_kind: PriorFundingV1::CertifiedWorkCredit, ..source.allocation }, ..source };
    assert!(check(carrier, 20_000, Resources([50; 6]), 8_000, &future_credit).is_err());
    assert!(check(DeterministicCarrierPermitV1 { fee_sompi: 99, ..carrier }, 20_000, Resources([50; 6]), 8_000, &source).is_err());
    let bad_signature = [0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN];
    assert!(
        verify(
            &p,
            10,
            h(40),
            ConsensusTimeMs(p.origin_ms + 20_000),
            carrier,
            key,
            &bad_signature,
            carrier.payload_commitment,
            carrier.purpose,
            Resources([50; 6]),
            8_000,
            &source
        )
        .is_err()
    );
}

#[test]
fn fast_final_cycle_lease_is_finite_signed_and_preserves_dual_horizons() {
    use crate::palw_tb1::stage_capacity::Resources;
    use cycle::*;
    let p = profile();
    let mut lease = CycleLeaseV1 {
        version: 1,
        network: p.network,
        profile: p.id(),
        source_anchor: h(50),
        role_assignment: h(51),
        role_epoch: 3,
        first_sequence: 7,
        end_sequence_exclusive: 10,
        operational_keys: [h(52), h(53), h(54), h(55)],
        funding_intent: h(56),
        capacity_reservation: h(57),
        resources: Resources([100; 6]),
        per_seat_exposure_sompi: 100,
        phases: PreparationPhasesV1::CANDIDATE,
        original_service_until_exclusive_daa: 500,
        original_evidence_until_exclusive_daa: 900,
        coverage_until_ms: p.cycle_start(9).unwrap() + PAYLOAD_EXPIRE_MS,
    };
    lease.seal_intents();
    lease.validate(&p).unwrap();
    assert_eq!(borsh::to_vec(&lease).unwrap().len(), CycleLeaseV1::WIRE_BYTES);
    assert_eq!(lease.message().len(), CycleLeaseV1::SIGNED_BYTES);
    assert_eq!(CycleLeaseV1::PAYLOAD_BYTES, CycleLeaseV1::SIGNED_BYTES + 8 * 4_627);
    {
        use crate::{pq_accounts::auth_limits::native_static, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
        let mut frame = lease.message();
        frame.resize(CycleLeaseV1::PAYLOAD_BYTES, 0);
        let price = |wire| native_static(&Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, wire));
        assert_eq!(price(frame.clone()).unwrap().checks, 8);
        frame.pop();
        assert!(price(frame).is_err());
    }
    assert!(CycleLeaseV1 { coverage_until_ms: lease.coverage_until_ms - 1, ..lease }.validate(&p).is_err());
    assert!(CycleLeaseV1 { end_sequence_exclusive: lease.first_sequence, ..lease }.validate(&p).is_err());
    assert!(CycleLeaseV1 { end_sequence_exclusive: lease.first_sequence + MAX_LEASE_CYCLES + 1, ..lease }.validate(&p).is_err());
    let plan = CyclePlanV1 {
        version: 1,
        lease: lease.id(),
        cycle_sequence: 8,
        source_anchor: h(58),
        registration_set: h(59),
        exec_context: h(60),
        panel_context: h(61),
    };
    let rounds = plan.round_refs(&lease, &p).unwrap();
    assert_eq!(rounds[0].role_epoch, rounds[1].role_epoch);
    assert_ne!(rounds[0].id(), rounds[1].id());
    let next = CyclePlanV1 { cycle_sequence: 9, ..plan }.round_refs(&lease, &p).unwrap();
    assert_eq!(next[0].role_epoch, rounds[0].role_epoch);
    assert_ne!(next[0].id(), rounds[0].id());
    assert!(CyclePlanV1 { cycle_sequence: 10, ..plan }.round_refs(&lease, &p).is_err());
    assert!(CyclePlanV1 { panel_context: plan.exec_context, ..plan }.round_refs(&lease, &p).is_err());
}

#[test]
fn fast_final_signed_wrapper_round_trip_is_distinct_from_gc2_and_legacy() {
    use crate::palw_gc2::registration as gc2;
    use crate::palw_model_market_v1::moe2::{Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan, settlement::Moe2PreDrawQuote};
    use crate::palw_tb1::exec_registration::*;
    use crate::palw_tb1::winner_capacity::{LocalEvidencePolicy, SplitFilingPolicy};
    use crate::palw_tb1::winner_clock::Policy;
    use libcrux_ml_dsa::ml_dsa_87;
    let p = profile();
    let t = terms();
    let owner = ml_dsa_87::generate_key_pair([0x41; 32]);
    let mut base = HEX64_POST_FINAL_DOMAIN.to_vec();
    for id in [h(70), h(71), h(72), h(73), h(74), h(75), h(76), h(77), h(78), p.job_class, h(80), h(81), h(82), h(83), h(84)] {
        base.extend_from_slice(id.as_byte_slice());
    }
    base.extend_from_slice(owner.verification_key.as_slice());
    base.extend_from_slice(&[0; 32]);
    let original_target = natural_target();
    base.extend_from_slice(&original_target);
    for value in [1u32, 259, 130, 2] {
        base.extend_from_slice(&value.to_be_bytes());
    }
    for value in [100u64, 1, 100] {
        base.extend_from_slice(&value.to_be_bytes());
    }
    let clock = Policy {
        from_daa: 1,
        notice: 14,
        hard: 19,
        material: 19,
        liability: 19,
        data: 1,
        reexecution: 1,
        filing: 1,
        adjudication: 1,
        inclusion: 1,
        daa_per_service_unit: 1,
        replay_units_per_daa: 1,
        network_stock_bytes: 1_000_000,
        evidence_bytes: 1,
        source_body_bytes: 1,
        max_position_tiles: 1,
    };
    base.extend(borsh::to_vec(&clock).unwrap());
    base.extend_from_slice(LOCAL_EVIDENCE_TAG);
    base.extend(
        borsh::to_vec(&LocalEvidencePolicy {
            from_daa: 1,
            concurrent_cases: 2,
            openings_per_case: 859,
            parameter_pieces_per_case: 16,
            parallel_openings: 4,
        })
        .unwrap(),
    );
    base.extend_from_slice(SPLIT_FILING_TAG);
    base.extend(
        borsh::to_vec(&SplitFilingPolicy {
            from_daa: 1,
            cases_per_claim: 2,
            witness_bytes: 200_000,
            chunk_bytes: 16_384,
            min_fee_per_part: 1,
        })
        .unwrap(),
    );
    base.extend(
        borsh::to_vec(&PostFinalTerms {
            last_final_daa: 5,
            notice_width_daa: 10,
            miner_liability_sompi: 20,
            panel_liability_sompi: 15,
        })
        .unwrap(),
    );
    let quote = Moe2PreDrawQuote {
        funding_bond: crate::palw_state_v2::PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(85), 0)),
        model: p.job_class,
        artifact_root: h(78),
        policy: h(82),
        quote_anchor: h(75),
        valid_from: 1,
        deadline: 100,
        limits: Moe2QuantityLimits {
            max_reward: 5,
            max_purchase_sompi: 5,
            min_out: 0,
            max_purchase_units: 5,
            max_lp_sompi: 5,
            max_lp_units: 5,
        },
        plan: Moe2WorkerPlan::Moe3Atoms,
        price_limits: Moe2PriceLimits { max_output_slippage_bps: 1, max_purchase_impact_bps: 1 },
    };
    base.extend_from_slice(MOE2_QUOTE_DOMAIN);
    base.extend(borsh::to_vec(&quote).unwrap());
    let inner_terms = gc2::RegistrationTerms {
        version: gc2::FAULT_STOCK_VERSION,
        protocol_profile: h(86),
        original_contract: gc2::RegistrationTerms::original_contract(h(86), &base),
        model_descriptor: h(71),
        rule: h(87),
        decoder: h(88),
        runtime_semantics: h(89),
        input_generator: h(90),
        prompt: h(91),
        resource_envelope: p.capacity_commitment,
        expiry_policy: h(92),
    };
    let inner = gc2::wrap(&base, inner_terms).unwrap();
    let wire = registration::wrap(&inner, t).unwrap();
    assert_eq!(wire.len(), inner.len() + registration::WRAPPER_OVERHEAD);
    {
        use crate::{palw_state_v2::fast_jobs::execution::{ExecCloseV2, ExecRowV2}, pq_accounts::auth_limits::native_static,
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
        let price = |context: Vec<u8>| {
            let close = ExecCloseV2 { version: 2, parent: h(1), cycle: h(2), round: h(3),
                rows: vec![ExecRowV2 { offer: h(4), context }] };
            native_static(&Transaction::new(0,vec![],vec![],0,SUBNETWORK_ID_PALW_LIFECYCLE,0,close.encode().unwrap()))
        };
        assert_eq!(price(wire.clone()).unwrap().checks,0);
        assert!(price(inner.clone()).is_err());
        let mut trailing = wire.clone();
        trailing.push(0);
        assert!(price(trailing).is_err());
    }
    assert_eq!(gc2::base_context(&wire).unwrap(), base);
    assert!(crate::palw_tb1::exec_close_carrier::valid_context_size(&wire));
    let signature = ml_dsa_87::sign(&owner.signing_key, &registration_key(&wire), registration::SIGNATURE_DOMAIN, [0; 32]).unwrap();
    let (verified, key) = ExecRegistration::verify(&wire, &signature).unwrap();
    assert_eq!(key, registration_key(&wire));
    assert_eq!(verified.fast_final, Some(t));
    assert_eq!(verified.gc2_terms, Some(inner_terms));
    assert_eq!(verified.target, original_target);
    let wrong_domain = ml_dsa_87::sign(&owner.signing_key, &registration_key(&wire), gc2::SIGNATURE_DOMAIN, [0; 32]).unwrap();
    assert!(ExecRegistration::verify(&wire, &wrong_domain).is_err());
    assert!(registration::wrap(&wire, t).is_err());
    let mut trailing = wire.clone();
    trailing.push(0);
    assert!(ExecRegistration::inspect_context(&trailing).is_err());
    assert!(ExecRegistration::inspect_context(&inner).unwrap().fast_final.is_none());
}

#[test]
fn admitted_class_scope_is_explicit_and_cycle_keeps_its_concrete_class() {
    let fixed = profile();
    let mut t = terms();
    t.job_class = h(901);
    assert!(t.check_profile(&fixed, fixed.activation_daa).is_err());
    let mut multi = fixed;
    multi.job_class = multi.admitted_classes_policy_id();
    assert_ne!(multi.id(), fixed.id());
    assert!(t.check_profile(&multi, multi.activation_daa).is_err());
    t.profile = multi.id();
    t.check_profile(&multi, multi.activation_daa).unwrap();
    let first = t.id();
    t.job_class = h(902);
    t.check_profile(&multi, multi.activation_daa).unwrap();
    assert_ne!(first, t.id());
    t.job_class = multi.job_class;
    assert!(t.check_profile(&multi, multi.activation_daa).is_err());
    assert!(!multi.permits_job_class(Hash64::default()));
    let mut foreign = multi;
    foreign.network = h(903);
    assert!(!foreign.uses_admitted_classes());
    assert!(!foreign.permits_job_class(h(902)));
    let mut incomplete = multi;
    incomplete.review = None;
    incomplete.job_class = incomplete.admitted_classes_policy_id();
    assert!(!incomplete.permits_job_class(h(902)));
}

#[test]
fn native_activation_accounts_for_both_roles_and_every_replacement_before_supply() {
    let mut p = profile();
    let mut review = p.review.unwrap();
    review.max_replacements = 1;
    // Either role alone fits, but not both complete sequences.
    review.response_timeout_ms = u64::MAX / 3;
    p.review = Some(review);
    assert!(native_activation_ready(&p).is_err());
    review.max_replacements = 0;
    p.review = Some(review);
    assert!(native_activation_ready(&p).is_ok());
    review.response_timeout_ms = u64::MAX / 2;
    p.review = Some(review);
    assert!(native_activation_ready(&p).is_err());
}

#[test]
fn admitted_job_resources_preserve_the_shared_queue_and_bind_the_actual_reward() {
    use crate::palw_minimal_economics_v1::FrozenJobEconomicsV1;
    let mut p = profile();
    p.job_class = p.admitted_classes_policy_id();
    let legacy = p.id();
    assert!(!p.uses_job_resources());
    p.job_class = p.admitted_resources_policy_id();
    assert!(p.uses_admitted_classes() && p.uses_job_resources());
    assert_ne!(p.id(), legacy);
    let mut t = terms();
    t.profile = p.id();
    t.check_profile(&p, p.activation_daa).unwrap();
    t.resource_envelope = h(713);
    assert!(t.check_profile(&p, p.activation_daa).is_err());

    // These unsigned rows exercise the encoding only, never admission.
    let mut bytes = std::io::Cursor::new(vec![0u8; 65536]);
    let mut row = offer::JobOfferV1 {
        version: 2, network: p.network, profile: p.id(), lease: h(7), source_anchor: h(8), cycle_sequence: 1,
        job: offer::StaticJobV1::deserialize_reader(&mut bytes).unwrap(),
        original_fee: offer::OriginalFeeV1::deserialize_reader(&mut bytes).unwrap(),
        review: None,
    };
    let mut economics = FrozenJobEconomicsV1::deserialize_reader(&mut bytes).unwrap();
    economics.reserved_reward = 331;
    row.job.gc2.resource_envelope = p.capacity_commitment;
    row.job.gc2.expiry_policy = row.job.pre_exec_expiry(row.profile, true);
    let mut old = row.clone();
    old.profile = legacy;
    old.job.gc2.expiry_policy = old.job.pre_exec_expiry(legacy, false);
    let previous = old.job.gc2.expiry_policy;
    old.freeze_economics(economics);
    assert_eq!(previous, old.job.gc2.expiry_policy);
    let original = row.job.gc2.expiry_policy;
    row.freeze_economics(economics);
    let frozen = row.job.gc2.expiry_policy;
    assert_ne!(original, frozen);
    assert_eq!(row.job.gc2.resource_envelope, p.capacity_commitment);
    let j = &row.job;
    let geometry = (64u32, j.job_tokens, j.vocab, j.max_positions, j.decode_tokens, j.max_leaves);
    let per_job = crate::palw_canonical_ccu_v1::digest(b"MISAKA/PALW/GC2/resource-envelope/v1",
        &(geometry, Some(j.court), Some(j.local), Some(j.split), j.quote.limits));
    assert_eq!(frozen, registration::bind_job_resources(j.pre_exec_expiry(row.profile, false), per_job));
    row.freeze_economics(economics);
    assert_eq!(row.job.gc2.expiry_policy, frozen);
    row.job.vocab += 1;
    assert_ne!(row.job.pre_exec_expiry(p.id(), true), frozen);
}
