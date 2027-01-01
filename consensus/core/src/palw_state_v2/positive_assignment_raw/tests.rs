//! Structural raw-hook/rollback guards only. Dummy scripts below are never
//! represented as real Full native transaction validation or accepted intake.
use super::*;
use crate::{
    config::params::*,
    palw_native_resource_v1::{NativeDemandCheckerV1, NativeSnapshotResourceLimitsV1},
    tx::{ScriptPublicKey, TransactionInput, TransactionOutput},
};
use misaka_palw_positive_contract::{
    assignment::{AssignmentId, AssignmentModeV2, policy::*},
    rows::NativeHash64,
};
fn d(n: u8) -> Digest {
    Digest([n; 64])
}
fn policy(positive: &PositiveCourtFenceV2) -> AssignmentPolicyV2 {
    AssignmentPolicyV2 {
        version: 2,
        revision: 1,
        mode: AssignmentModeV2::CanonicalTirAssignmentV1,
        positive_policy: Digest(positive.policy.root().as_bytes()),
        derivation_policy: canonical_assignment_derivation_id(),
        source_policy: d(11),
        assignment_fee_schedule: d(41),
        case_fee_schedule: d(42),
        reserve_schedule: d(12),
        physical_service_profile: d(43),
        cancellation_policy: d(18),
        live: AssignmentLiveCapsV2 { global: 10, per_poster: 2, per_worker: 2, per_prover: 2, per_class: 4 },
        max_frame_bytes: 32_000,
        max_program_bytes: 65_536,
        max_layout_entries: 1000,
        max_source_catalog_entries: 1000,
        max_role_candidates: 5,
        max_prover_joins: 2,
        max_history_frames: 100,
        max_history_bytes: 100_000,
        max_retained_bytes: 200_000,
        max_replay_bytes: 300_000,
        max_replay_work: 1_000_000,
        max_heap_bytes: 1_000_000,
        accept_window_daa: 100,
        result_window_daa: 100,
        build_window_daa: 100,
        check_window_daa: 100,
        fraud_tail_daa: 100,
        refund_window_daa: 100,
        retention_window_daa: 1000,
    }
}
fn selected(at: u64) -> Params {
    let mut p = TESTNET_PARAMS;
    let positive = PositiveCourtFenceV2::unapproved_probe_at(ForkActivation::new(at));
    let assignment = PositiveAssignmentFenceV2 {
        activation: ForkActivation::new(at),
        policy: policy(&positive),
        native_preimages: None,
        service_capacity: None,
    };
    p.palw_positive_court_v2 = Some(positive);
    p.palw_positive_assignment_v2 = Some(assignment);
    p
}

fn action(ordinal: u32) -> PositiveAssignmentRawActionV2 {
    let mut payload = vec![1, 0, 176, 2, 0, 1, 0, 11];
    payload.extend_from_slice(&[42; 64]);
    action_payload(ordinal, payload)
}
fn action_payload(ordinal: u32, payload: Vec<u8>) -> PositiveAssignmentRawActionV2 {
    let params = selected(0);
    let rules = NativeAssignmentRulesV2::resolve(&params, 1, Hash64::from_bytes([1; 64]), PalwPromptIdsFormV1::Flat).unwrap();
    let spk = ScriptPublicKey::from_vec(0, vec![]);
    let tx = Transaction::new(
        0,
        vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_bytes([ordinal as u8; 64]), 0), vec![], 0, 0)],
        vec![TransactionOutput::new(9, spk.clone())],
        0,
        crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    );
    let origin = AcceptedOrigin {
        accepting_block: NativeHash64([5; 64]),
        carrier_block: NativeHash64([6; 64]),
        carrier_transaction: NativeHash64(tx.id().as_bytes()),
        accepted_tx_ordinal: ordinal,
        event_ordinal: 0,
        accepted_daa: 1,
        accepted_blue_score: 1,
    };
    let checker = NativeDemandCheckerV1::new(NativeSnapshotResourceLimitsV1 { memory_bytes: 1_000_000, database_bytes: 1_000_000 });
    PositiveAssignmentRawActionV2::from_native_transport_v2(
        vec![tx].into(),
        0,
        vec![UtxoEntry::new(10, spk, 0, false)],
        1,
        origin,
        Hash64::from_bytes([7; 64]),
        None,
        rules,
        checker.reserve_requests_v1(100_000, 0).unwrap(),
        checker.reserve_requests_v1(100_000, 0).unwrap(),
    )
    .unwrap()
}
fn point() -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: Hash64::from_bytes([5; 64]), daa_score: 1, blue_score: 1, subsidy: 0 }
}
fn state_params() -> PalwStateParamsV2 {
    PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap()
}

#[test]
fn unconsumed_poster_refusal_aborts_only_the_actual_lock_debit() {
    // A structural transport fixture. Force a semantic refusal at the
    // interleaved callback, independent of why an op12 body is invalid.
    let mut payload = vec![1, 0, 176, 2, 0, 1, 0, 12];
    payload.extend_from_slice(&d(42).0);
    payload.push(0);
    let id = AssignmentId(d(42));
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    for spent in [false, true] {
        let mut raw = action_payload(2, payload.clone());
        let point_in = raw.transaction().inputs[0].previous_outpoint;
        let entry = raw.entries()[0].clone();
        assert!(raw.require_poster_debit_v2(AssignmentId(d(43)), point_in, &entry).is_err());
        let other = TransactionOutpoint::new(Hash64::from_bytes([3; 64]), 0);
        assert!(raw.require_poster_debit_v2(id, other, &entry).is_err());
        let changed = UtxoEntry::new(entry.amount + 1, entry.script_public_key.clone(), 0, false);
        assert!(raw.require_poster_debit_v2(id, point_in, &changed).is_err());
        assert!(raw.case_backing().is_err());
        if spent {
            raw.require_poster_debit_v2(id, point_in, &entry).unwrap();
            assert!(raw.require_poster_debit_v2(id, point_in, &entry).is_err());
        }
        let extras = PalwTransitionExtrasV1 {
            positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 { before_object: 0, action: raw }],
            ..Default::default()
        };
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let (mut cursor, mut previous) = (0, None);
        let result = super::super::positive_assignment::apply_raw_before_object_with_v3(
            &mut builder,
            &point(),
            0,
            None,
            &mut cursor,
            &mut previous,
            &mut |_, _, _| Err(PalwStateV2Error::DeltaMismatch("refused return")),
        );
        assert_eq!(result.is_err(), spent);
        assert_eq!((cursor, previous), if spent { (0, None) } else { (1, Some(2)) });
        assert!(builder.entries.is_empty());
        assert_eq!(builder.state.state_root_preimage(), state.state_root_preimage());
    }
}

fn replay_for(carrier: &PositiveAssignmentRawActionV2) -> NativePendingRelayReplayV2 {
    // A distinct reservation can precede the carrier at the same DAA.
    let original = AcceptedOrigin {
        accepting_block: NativeHash64([9; 64]),
        carrier_block: NativeHash64([10; 64]),
        carrier_transaction: NativeHash64([11; 64]),
        accepted_tx_ordinal: 1,
        accepted_blue_score: carrier.origin().accepted_blue_score - 1,
        ..carrier.origin()
    };
    NativePendingRelayReplayV2 {
        selected_parent: carrier.selected_parent(),
        reservation: AcceptedMaterial { origin: original, digest: d(10) },
        fees: FundingRelayCarrierFeesV2::new(7, 1, 5, 2).unwrap(),
        physical: FundingRelayPhysicalProfileV2 {
            version: 2,
            revision: 1,
            max_frame_bytes: 32_000,
            max_decoded_bytes: 32_000,
            max_heap_bytes: 128_000,
            max_retained_bytes: 64_000,
            max_database_bytes: 64_000,
            max_batch_bytes: 64_000,
            max_replay_reads: 100,
            max_replay_work: 1_000_000,
            max_signatures: 2,
        },
    }
}

#[test]
fn case_source_replay_binds_observed_fees_to_the_exact_pending_reservation() {
    let source = || action_payload(2, vec![1, 0, 176, 2, 0, 1, 0, 12]);
    let replay = replay_for(&source());
    let original = replay.reservation;
    let physical = replay.physical;
    assert_eq!(source().case_relay_fees_v2(original, &physical), None);
    let valid = source().with_pending_relay_replay_v2(replay).unwrap();
    assert_eq!(valid.case_relay_fees_v2(original, &physical), Some(replay.fees));
    assert_eq!(valid.case_relay_fees_v2(AcceptedMaterial { digest: d(24), ..original }, &physical), None);
    let changed = FundingRelayPhysicalProfileV2 { max_replay_reads: physical.max_replay_reads + 1, ..physical };
    assert_eq!(valid.case_relay_fees_v2(original, &changed), None);
    let current = source().origin();
    for origin in [
        AcceptedOrigin { accepted_daa: current.accepted_daa + 1, ..original.origin },
        AcceptedOrigin { accepted_blue_score: current.accepted_blue_score, ..original.origin },
        AcceptedOrigin { carrier_transaction: current.carrier_transaction, ..original.origin },
    ] {
        let reservation = AcceptedMaterial { origin, ..original };
        assert!(source().with_pending_relay_replay_v2(NativePendingRelayReplayV2 { reservation, ..replay }).is_err());
        assert_eq!(valid.case_relay_fees_v2(reservation, &physical), None);
    }
}

#[test]
fn pending_relay_archive_transport_requires_its_exact_parent_and_earlier_block() {
    let relay = || action_payload(2, vec![1, 0, 176, 2, 0, 1, 0, 14]);
    let carrier = relay();
    let replay = replay_for(&carrier);
    assert!(action(2).with_pending_relay_replay_v2(replay).is_err());
    assert!(relay().with_pending_relay_replay_v2(NativePendingRelayReplayV2 { selected_parent: point().block, ..replay }).is_err());
    let origin = AcceptedOrigin { accepting_block: carrier.origin().accepting_block, ..replay.reservation.origin };
    let same_block = NativePendingRelayReplayV2 { reservation: AcceptedMaterial { origin, ..replay.reservation }, ..replay };
    assert!(relay().with_pending_relay_replay_v2(same_block).is_err());
    // Framing permits an initial J read only. Neither op13 consent nor
    // authority to join or spend is supplied by this opaque transport.
    let join = || action_payload(2, vec![1, 0, 176, 2, 0, 1, 0, 13]);
    assert!(join().with_pending_relay_replay_v2(same_block).is_err());
    assert!(join().with_pending_relay_replay_v2(NativePendingRelayReplayV2 { selected_parent: point().block, ..replay }).is_err());
    let j = join().with_pending_relay_replay_v2(replay).unwrap();
    assert_eq!(j.pending_relay_replay_v2(), Some(replay));
    assert!(j.with_pending_relay_replay_v2(replay).is_err());
    let source = || action_payload(2, vec![1, 0, 176, 2, 0, 1, 0, 12]);
    assert!(source().with_pending_relay_replay_v2(same_block).is_err());
    assert!(source().with_pending_relay_replay_v2(NativePendingRelayReplayV2 { selected_parent: point().block, ..replay }).is_err());
    let attached = carrier.with_pending_relay_replay_v2(replay).unwrap();
    assert_eq!(attached.pending_relay_replay_v2(), Some(replay));
    assert!(attached.with_pending_relay_replay_v2(replay).is_err());
}

#[test]
fn rejected_raw_action_restores_exact_canonical_state_and_delta() {
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let before = builder.state.state_root_preimage();
    let entries = builder.entries.len();
    let error = builder.apply_positive_assignment_raw_v2(&point(), &action(1)).unwrap_err();
    assert!(format!("{error}").contains("missing actual") || format!("{error}").contains("MissingKernelRoute"));
    assert_eq!(builder.state.state_root_preimage(), before);
    assert_eq!(builder.entries.len(), entries);
}
#[test]
fn final_raw_schedule_rejects_reverse_ordinals_without_state_change() {
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let extras = PalwTransitionExtrasV1 {
        positive_assignment_actions: vec![
            PositiveAssignmentScheduledActionV2 { before_object: 0, action: action(2) },
            PositiveAssignmentScheduledActionV2 { before_object: 0, action: action(1) },
        ],
        ..Default::default()
    };
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let before = builder.state.state_root_preimage();
    let mut cursor = 0;
    let mut previous = None;
    assert!(
        super::super::positive_assignment::apply_raw_before_object_v2(&mut builder, &point(), 0, None, &mut cursor, &mut previous)
            .is_err()
    );
    assert_eq!(builder.state.state_root_preimage(), before);
    assert!(builder.entries.is_empty());
}
#[test]
fn final_raw_schedule_rejects_a_slot_behind_current_prefix() {
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let extras = PalwTransitionExtrasV1 {
        positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 { before_object: 0, action: action(1) }],
        ..Default::default()
    };
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let mut cursor = 0;
    let mut previous = None;
    assert!(
        super::super::positive_assignment::apply_raw_before_object_v2(&mut builder, &point(), 1, None, &mut cursor, &mut previous)
            .is_err()
    );
    assert!(builder.entries.is_empty());
}

#[test]
fn old_transition_wrapper_cannot_silently_drop_raw_assignment_actions() {
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let extras = PalwTransitionExtrasV1 {
        positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 { before_object: 0, action: action(1) }],
        ..Default::default()
    };
    let error = super::super::apply_palw_transition_retained_v7(
        &state,
        &params,
        None,
        &point(),
        &[],
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        false,
        false,
        false,
        false,
        &extras,
    )
    .err()
    .expect("v7 has no owned new-material output");
    assert!(format!("{error}").contains("require v8"));
}

#[test]
fn missing_native_history_aborts_without_advancing_the_raw_schedule() {
    use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2};
    use misaka_palw_positive_contract::identity::{CaseId, ResultId};
    let mut payload = vec![1, 0, 176];
    payload.extend_from_slice(
        &borsh::to_vec(&PositiveNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveNativeOperationV2::Expire { case: CaseId(d(42)), result: ResultId(d(43)) },
        })
        .unwrap(),
    );
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let extras = PalwTransitionExtrasV1 {
        positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 {
            before_object: 0,
            action: action_payload(1, payload),
        }],
        ..Default::default()
    };
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let before = builder.state.state_root_preimage();
    let mut cursor = 0;
    let mut previous = None;
    let error =
        super::super::positive_assignment::apply_raw_before_object_v2(&mut builder, &point(), 0, None, &mut cursor, &mut previous)
            .unwrap_err();
    assert!(matches!(error, PalwStateV2Error::NativeContextUnavailable(_)));
    assert_eq!(cursor, 0);
    assert_eq!(previous, None);
    assert_eq!(builder.state.state_root_preimage(), before);
    assert!(builder.entries.is_empty());
}

fn source_response_payload(case: misaka_palw_positive_contract::identity::CaseId) -> Vec<u8> {
    use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2};
    use misaka_palw_positive_contract::identity::RequestId;
    let mut payload = vec![1, 0, 176];
    payload.extend_from_slice(
        &borsh::to_vec(&PositiveNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveNativeOperationV2::SourceResponse { case, request: RequestId(d(43)), response: vec![44] },
        })
        .unwrap(),
    );
    payload
}

#[test]
fn source_response_for_unknown_case_does_not_stall_other_accepted_transactions() {
    use misaka_palw_positive_contract::identity::CaseId;
    for route in [None, Some(crate::palw_positive_rows_v2::tests::empty_route())] {
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = route;
        let params = state_params();
        let extras = PalwTransitionExtrasV1 {
            positive_assignment_actions: vec![
                PositiveAssignmentScheduledActionV2 {
                    before_object: 0,
                    action: action_payload(1, source_response_payload(CaseId(d(42)))),
                },
                PositiveAssignmentScheduledActionV2 { before_object: 0, action: action(2) },
            ],
            ..Default::default()
        };
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let mut cursor = 0;
        let mut previous = None;
        super::super::positive_assignment::apply_raw_before_object_v2(&mut builder, &point(), 0, None, &mut cursor, &mut previous)
            .unwrap();
        assert_eq!((cursor, previous), (2, Some(2)));
        assert_eq!(builder.state.state_root_preimage(), state.state_root_preimage());
        assert!(builder.entries.is_empty());
    }
}

#[test]
fn source_response_for_existing_case_keeps_missing_or_corrupt_history_fatal() {
    use crate::palw_positive_rows_v2::tests::{empty_route, signed_bundle};
    use misaka_palw_positive_contract::{
        native::{KERNEL_AUX_TABLE, NativeRowKey},
        rows::{NativeRowBody, NativeRowValue},
    };
    let (_, _, case, ..) = signed_bundle();
    let subject = case.case;
    let valid = NativeRowValue::new(NativeRowBody::Case(case)).unwrap().encode().unwrap();
    for bytes in [valid, vec![255]] {
        let mut state = PalwChainStateV2::genesis();
        let mut route = empty_route();
        route.aux.insert((KERNEL_AUX_TABLE, NativeRowKey::Case(subject).encode()), bytes);
        state.kernel_route = Some(route);
        let params = state_params();
        let extras = PalwTransitionExtrasV1 {
            positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 {
                before_object: 0,
                action: action_payload(1, source_response_payload(subject)),
            }],
            ..Default::default()
        };
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let before = builder.state.state_root_preimage();
        let mut cursor = 0;
        let mut previous = None;
        let error =
            super::super::positive_assignment::apply_raw_before_object_v2(&mut builder, &point(), 0, None, &mut cursor, &mut previous)
                .unwrap_err();
        assert!(matches!(error, PalwStateV2Error::NativeContextUnavailable(_)));
        assert_eq!((cursor, previous), (0, None));
        assert_eq!(builder.state.state_root_preimage(), before);
        assert!(builder.entries.is_empty());
    }
}

#[test]
fn physical_replay_runs_raw_between_omitted_events_and_before_tail_observer() {
    use crate::palw_positive_court_v2::coordinator::native_body::{PositiveNativeBodyV2, PositiveNativeOperationV2};
    use PalwOrderedPhysicalKindV3::{OmittedBatch, OmittedOrdinary};
    use misaka_palw_positive_contract::identity::{CaseId, ResultId};
    let mut payload = vec![1, 0, 176];
    payload.extend_from_slice(
        &borsh::to_vec(&PositiveNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveNativeOperationV2::Expire { case: CaseId(d(42)), result: ResultId(d(43)) },
        })
        .unwrap(),
    );
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let events = [
        PalwOrderedPhysicalEventV3 { accepted_ordinal: None, kind: OmittedOrdinary },
        PalwOrderedPhysicalEventV3 { accepted_ordinal: Some(1), kind: OmittedOrdinary },
        PalwOrderedPhysicalEventV3 { accepted_ordinal: Some(3), kind: OmittedBatch },
    ];
    for (ordinal, expected) in [(2, vec![Some(0), Some(1)]), (4, vec![Some(0), Some(1), Some(2)])] {
        let extras = PalwTransitionExtrasV1 {
            positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 {
                before_object: 0,
                action: action_payload(ordinal, payload.clone()),
            }],
            ..Default::default()
        };
        let mut budget = PalwOrderedReplayBudgetV1::new_v1(
            &state,
            &params,
            point(),
            PalwOrderedReplayRulesV1 {
                unavailable_abstains: false,
                capability_bound: false,
                uncertified_weightless: false,
                da_court: false,
            },
            PalwOrderedReplayLimitsV1 { passes: 1, candidate_visits: 4 },
        )
        .unwrap();
        let mut seen = Vec::new();
        let failure = palw_v2_replay_accepted_prefix_with_physical_checks_v3(
            &mut budget,
            &[],
            PalwBlockWorkV3::None,
            &[],
            Hash64::default(),
            &extras,
            &events,
            &mut |event, accepted, _| {
                assert_eq!(accepted, 0);
                seen.push(event);
                Ok::<_, std::convert::Infallible>(())
            },
            &mut |_, _, _, _| unreachable!("no canonical ordinary objects"),
        )
        .err()
        .unwrap();
        assert_eq!(seen, expected);
        assert!(matches!(failure, PalwOrderedCandidateFailureV2::Native(PalwOrderedReplayFailureV1 {
            location: PalwOrderedReplayLocationV1::RawAssignment { action_index: 0, accepted_tx_ordinal: Some(at) },
            error: PalwStateV2Error::NativeContextUnavailable(_),
        }) if at == ordinal));
    }

    // This unsigned raw release is refused semantically in the fixture;
    // the canonical raw walker consumes its ordinal and reaches the tail.
    let extras = PalwTransitionExtrasV1 {
        positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 { before_object: 0, action: action(4) }],
        ..Default::default()
    };
    let mut budget = PalwOrderedReplayBudgetV1::new_v1(
        &state,
        &params,
        point(),
        PalwOrderedReplayRulesV1 {
            unavailable_abstains: false,
            capability_bound: false,
            uncertified_weightless: false,
            da_court: false,
        },
        PalwOrderedReplayLimitsV1 { passes: 1, candidate_visits: 4 },
    )
    .unwrap();
    let mut seen = Vec::new();
    palw_v2_replay_accepted_prefix_with_physical_checks_v3(
        &mut budget,
        &[],
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        &extras,
        &events,
        &mut |event, accepted, _| {
            assert_eq!(accepted, 0);
            seen.push(event);
            Ok::<_, std::convert::Infallible>(())
        },
        &mut |_, _, _, _| unreachable!("no canonical ordinary objects"),
    )
    .unwrap();
    assert_eq!(seen, [Some(0), Some(1), Some(2), None]);
}

#[test]
fn joint_fee_projection_keeps_observed_debits_and_discards_refused_relay_trials() {
    // Structural transport fixture: the relay fence is dormant, so no
    // signature/registration authority or paid relay success is claimed.
    let state = PalwChainStateV2::genesis();
    let params = state_params();
    let observed = FundingRelayCarrierFeesV2::new(1, 0, 1, 0).unwrap();
    let raw = action_payload(2, vec![1, 0, 176, 2, 0, 1, 0, 14]).with_relay_carrier_fees_v2(observed).unwrap();
    let extras = PalwTransitionExtrasV1 {
        positive_assignment_actions: vec![PositiveAssignmentScheduledActionV2 { before_object: 0, action: raw.clone() }],
        ..Default::default()
    };
    let events = [PalwOrderedPhysicalEventV3 { accepted_ordinal: Some(3), kind: PalwOrderedPhysicalKindV3::OmittedOrdinary }];
    let rules = PalwOrderedReplayRulesV1 {
        unavailable_abstains: false,
        capability_bound: false,
        uncertified_weightless: false,
        da_court: false,
    };
    let mut budget = PalwOrderedReplayBudgetV1::new_v1(
        &state,
        &params,
        point(),
        rules,
        PalwOrderedReplayLimitsV1 { passes: 2, candidate_visits: 4 },
    )
    .unwrap();
    let failed = palw_v2_project_joint_fees_with_physical_checks_v3(
        &mut budget,
        &[],
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        &extras,
        &events,
        &mut |event, _, _| if event.is_none() { Err("discard at tail") } else { Ok(()) },
        &mut |_, _, _, _| Ok(()),
    )
    .err()
    .unwrap();
    assert!(matches!(failed, PalwOrderedCandidateFailureV2::Physical { event_index: None, error: "discard at tail" }));
    assert_eq!(raw.relay_carrier_fees_v2(), Some(observed));
    let (prefix, fees) = palw_v2_project_joint_fees_with_physical_checks_v3(
        &mut budget,
        &[],
        PalwBlockWorkV3::None,
        &[],
        Hash64::default(),
        &extras,
        &events,
        &mut |_, _, _| Ok::<(), &'static str>(()),
        &mut |_, _, _, _| Ok(()),
    )
    .unwrap();
    assert!(fees.manifest.is_empty());
    assert!(fees.relay.is_empty(), "a dormant relay cannot acquire a proposed charge");
    assert_eq!(raw.relay_carrier_fees_v2(), Some(observed), "projection must not rewrite actual UTXO evidence");
    assert_eq!(prefix.state_v1().last_point(), state.last_point());
    assert_eq!(budget.remaining_v1().passes, 0, "failed trials consume the same finite allowance");
    assert!(
        palw_v2_project_joint_fees_with_physical_checks_v3(
            &mut budget,
            &[],
            PalwBlockWorkV3::None,
            &[],
            Hash64::default(),
            &extras,
            &events,
            &mut |_, _, _| Ok::<(), &'static str>(()),
            &mut |_, _, _, _| Ok(()),
        )
        .is_err()
    );
}

#[test]
fn minimal_launch_cannot_arm_an_assignment_by_scheduling_its_probe() {
    let mut p = selected(42);
    assert!(p.validate_palw_positive_assignment_v2().is_err());
    p.palw_positive_assignment_v2.as_mut().unwrap().activation = ForkActivation::never();
    for fence in [p.palw_positive_assignment_v2.clone(), None] {
        p.palw_positive_assignment_v2 = fence;
        p.validate_palw_positive_assignment_v2().unwrap();
        for daa in [0, 41, 42, u64::MAX] {
            assert!(NativeAssignmentRulesV2::resolve(&p, daa, Hash64::from_bytes([1; 64]), PalwPromptIdsFormV1::Flat).is_none());
        }
    }
}
