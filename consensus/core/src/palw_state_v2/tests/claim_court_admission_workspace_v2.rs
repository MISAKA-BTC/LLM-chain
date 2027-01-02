//! Actual attempt/rider calls and funded-original admission phase. Stored escrow
//! rows exercise membership, not a new funded-original authorization campaign.
#![allow(warnings)]
use super::*;
use crate::palw_native_resource_v1::{NativeDemandCheckerV1, NativeSnapshotResourceLimitsV1, NativeTransitionReservationV1};
use crate::palw_state_v2::palw_court_capacity_fold_v1 as court;
use std::{cell::Cell, rc::Rc, sync::Arc};

fn checker(bytes: u64) -> Arc<NativeDemandCheckerV1> {
    NativeDemandCheckerV1::new(NativeSnapshotResourceLimitsV1 { memory_bytes: bytes, database_bytes: 0 })
}
fn builder<'a>(
    s: &PalwChainStateV2,
    p: &'a PalwStateParamsV2,
    e: &'a PalwTransitionExtrasV1,
    c: &Arc<NativeDemandCheckerV1>,
) -> TransitionBuilder<'a> {
    let mut b = TransitionBuilder::new(s, p, false, false, false, false, e);
    b.native_reservation = NativeTransitionReservationV1::for_checker_v1(c);
    b
}
fn escrow(s: &mut PalwChainStateV2, contract: u64, claim: Hash64, open: bool) {
    let row = crate::palw_funded_escrow_v1::PalwFundedEscrowRowV1::fresh_v1(
        h64(contract),
        claim,
        stored_outpoint(contract),
        1000,
        h64(3),
        h64(4),
        71,
        10100,
        open,
    )
    .unwrap();
    s.funded_escrows.insert(h64(contract), row);
}
fn stored_outpoint(n: u64) -> crate::tx::TransactionOutpoint {
    crate::tx::TransactionOutpoint::new(h64(n + 10000), 0)
}
fn source() -> (PalwChainStateV2, PalwStateParamsV2, Hash64) {
    let base = params().with_worker_carve_permille(620).unwrap();
    let (mut s, _) = apply(&PalwChainStateV2::genesis(), &base, &ctx(1, 70, 1), &register_class_and_bond(), None);
    // Same native class-record fact used by existing fused-court fixtures; no
    // court/session has yet been opened, so deadline indices are unchanged.
    s.classes.get_mut(&h64(1)).unwrap().fused_attention = true;
    let lead = attempt(40, 1);
    let id = attempt_id_v2(&lead.attempt);
    let (mut s, _) = apply(&s, &base, &PalwBlockContextV2 { subsidy: 1000, ..ctx(2, 71, 2) }, &[], Some(&lead));
    escrow(&mut s, 2001, id, true);
    escrow(&mut s, 2002, id, true); // F=2, D=1 (same claim)
    escrow(&mut s, 2003, id, false);
    let policy = crate::palw_court_capacity_v1::palw_court_capacity_placeholder_policy_v1();
    let p = base.with_court_capacity_v1(Some(crate::palw_court_capacity_v1::PalwCourtCapacityMirrorV1 { from_daa: 0, policy }));
    (s, p, id)
}
fn origin(env: &PalwAttemptEnvelopeV2) -> PalwAttemptOriginV1 {
    PalwAttemptOriginV1 {
        rider: false,
        carrying_block: ctx(3, 80, 3).block,
        escrows_reward: true,
        escrow_subsidy: 0,
        escrow_carve: None,
        execution_key: crate::palw_attempt_v2::execution_commitment_v3(&env.attempt, h64(5)),
        carrying_bits: 0,
        job_anchor: h64(5),
        floor_event: PalwFloorEventSourceV1::BlockBlue,
        budget_block_units: crate::palw_bond_budget_v1::PALW_BUDGET_BLOCK_UNIT_V1,
    }
}
fn membership_q(s: &PalwChainStateV2, p: &PalwStateParamsV2, e: &PalwTransitionExtrasV1, claim: Hash64) -> u64 {
    let c = checker(u64::MAX);
    let mut b = builder(s, p, e, &c);
    b.check_funded_original_court_admission_native_v2(claim, 80).unwrap();
    let q = c.outstanding().0;
    drop(b);
    assert_eq!(c.outstanding(), (0, 0));
    q
}

#[test]
fn claim_court_membership_real_attempt_and_funded_phase_refuse_before_write_and_retry() {
    let (s, p, claim) = source();
    let e = PalwTransitionExtrasV1::default();
    let q = membership_q(&s, &p, &e, claim);
    assert!(q > 0);
    let env = attempt(40, 2);
    for cap in [0, q - 1] {
        for funded in [false, true] {
            let c = checker(cap);
            let mut b = builder(&s, &p, &e, &c);
            let result = if funded {
                b.check_funded_original_court_admission_native_v2(claim, 80)
            } else {
                apply_attempt(&mut b, &ctx(3, 80, 3), &env, origin(&env))
            };
            assert!(matches!(result, Err(PalwStateV2Error::NativeResource(_))));
            assert_eq!(b.state, s);
            assert_eq!(b.state.state_root(), s.state_root());
            assert!(b.entries.is_empty());
            assert_eq!(c.outstanding(), (0, 0));
        }
    }
    let c = checker(q);
    let mut b = builder(&s, &p, &e, &c);
    b.check_funded_original_court_admission_native_v2(claim, 80).unwrap();
    assert_eq!(c.outstanding(), (q, 0)); // Set gone, construction owner alive
    drop(b);
    assert_eq!(c.outstanding(), (0, 0));
    let c = checker(u64::MAX);
    let mut b = builder(&s, &p, &e, &c);
    apply_attempt(&mut b, &ctx(3, 80, 3), &env, origin(&env)).unwrap();
    assert!(b.state.claims.contains_key(&attempt_id_v2(&env.attempt)));
    assert!(c.outstanding().0 >= q);
    let mut raw = TransitionBuilder::new(&s, &p, false, false, false, false, &e);
    apply_attempt(&mut raw, &ctx(3, 80, 3), &env, origin(&env)).unwrap();
    assert_eq!(b.state, raw.state);
    assert_eq!(b.state.state_root(), raw.state.state_root());
    assert_eq!(borsh::to_vec(&b.entries).unwrap(), borsh::to_vec(&raw.entries).unwrap());
    drop(b);
    assert_eq!(c.outstanding(), (0, 0));
}

#[test]
fn claim_court_count_matches_collector_duplicates_exclusion_deadline_and_dormancy() {
    let (mut s, p, claim) = source();
    let e = PalwTransitionExtrasV1::default();
    let q = membership_q(&s, &p, &e, claim);
    assert_eq!(court::palw_funded_court_reserve_claims_v1(&s).len(), 1);
    s.funded_escrows.remove(&h64(2002));
    assert_eq!(membership_q(&s, &p, &e, claim) * 2, q, "F bounds streamed D memberships");
    let c = checker(0);
    let dormant = params();
    let mut b = builder(&s, &dormant, &e, &c);
    b.check_funded_original_court_admission_native_v2(claim, 80).unwrap();
    assert_eq!(c.outstanding(), (0, 0)); // dormant, no Set
    drop(b);
    s.funded_escrows.clear();
    assert_eq!(membership_q(&s, &p, &e, claim), 0, "F=0 allocates no Set");
    // Independently preserve the old collecting/sorting count predicate. The
    // public reserved collector still sorts; this claim-only check needs count.
    use crate::palw_court_paid_ingress_v1::{PalwCourtIngressScheduleV1, set_palw_court_ingress_test_schedule_v1};
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            set_palw_court_ingress_test_schedule_v1(None);
        }
    }
    let _reset = Reset;
    set_palw_court_ingress_test_schedule_v1(Some(PalwCourtIngressScheduleV1 { fee_sompi_per_session: 0 }));
    let p = p.with_court_outsider_lane_from_daa(Some(0));
    let cap = crate::palw_court_paid_ingress_v1::palw_court_ingress_reserved_claims_cap_v1(palw_max_concurrent_court_sessions_v1(
        p.turn_deadline_daa(),
    ));
    // Stored-row count projections, not fresh authenticated claim admissions:
    // hit the exact cap and its exclusion boundary, then phase/deadline edges.
    let template = s.claims[&claim].clone();
    for i in 1..cap {
        s.claims.insert(h64(3000 + i), template.clone());
    }
    let hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(&p, &template, palw_da_disclose_window_daa_v1(&p));
    for phase in [
        PalwClaimPhaseV2::Provisional,
        PalwClaimPhaseV2::PanelBound { bound_daa: 72 },
        PalwClaimPhaseV2::ReceiptLicensed { licensed_daa: 73 },
        PalwClaimPhaseV2::Final { final_daa: 80 },
        PalwClaimPhaseV2::Voided { voided_daa: 80, reason: PalwVoidReasonV2::BindTimeout },
    ] {
        s.claims.get_mut(&claim).unwrap().phase = phase;
        for now in [0, 71, 80, hard, hard.saturating_add(1)] {
            for exclude in [None, Some(claim), Some(h64(999))] {
                let mut old: Vec<_> = s
                    .claims
                    .iter()
                    .filter(|(_, row)| {
                        row.accepted_daa >= p.court_outsider_lane_from_daa().unwrap()
                            && crate::palw_legacy_public_filer_v1::palw_dispute_phase_reservable_v1(&row.phase, false)
                            && crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
                                &p,
                                row,
                                palw_da_disclose_window_daa_v1(&p),
                            ) >= now
                    })
                    .map(|(id, row)| (row.accepted_daa, *id))
                    .collect();
                old.sort_unstable();
                let old = old.into_iter().filter(|(_, id)| Some(*id) != exclude).count() as u64;
                let result = court::court_ingress_claim_admits_excluding_v1(&s, &p, &h64(1), now, exclude);
                assert_eq!(result.is_ok(), old < cap);
                if let Err(PalwStateV2Error::CourtClaimAdmissionFull { admitted, .. }) = result {
                    assert_eq!(admitted, old);
                }
            }
        }
    }
}

struct Observation;
impl Drop for Observation {
    fn drop(&mut self) {
        court::observe_claim_membership_admission_v2(None);
    }
}
#[test]
fn claim_court_actual_rider_preserves_typed_local_failure_after_prior_writes() {
    let (s, mut p, claim) = source();
    assert!(s.claims[&claim].escrowed_reward > 0, "the actual lead fold must create a shareable carve");
    p.capacity_riders_from_daa = Some(0);
    let e = PalwTransitionExtrasV1::default();
    let admission = crate::palw_admission_v2::PalwAdmissionParamsV2::new(1000).unwrap();
    let mut rider = attempt(40, 8);
    rider.attempt.challenge = crate::palw_capacity_s567_v1::palw_rider_challenge_v1(&claim, 0);
    rider.attempt.trace_chunk_count = crate::palw_attempt_v2::PALW_ATTEMPT_V2_TRACE_CHUNKS;
    rider.attempt.trace_manifest_root =
        crate::palw_attempt_v2::attempt_trace_manifest_root_v1(rider.attempt.trace_root, rider.attempt.trace_chunk_count);
    rider.attempt.trace_retention_daa = s.claims[&claim].trace_retention_daa;
    let q = membership_q(&s, &p, &e, claim);
    let before = Rc::new(Cell::new(None));
    let c = checker(u64::MAX);
    let mut b = builder(&s, &p, &e, &c);
    let observed = before.clone();
    let observed_c = c.clone();
    let _observation = Observation;
    court::observe_claim_membership_admission_v2(Some(Box::new(move || observed.set(Some(observed_c.outstanding().0)))));
    b.pending_riders.push((claim, vec![rider.clone()]));
    let mut skips = Vec::new();
    apply_pending_riders_v1(&mut b, &ctx(3, 72, 3), &p, Some(&admission), &mut skips).unwrap();
    assert!(skips.is_empty(), "baseline must pass actual rider admission: {skips:?}");
    let prior = before.get().expect("real rider reached funded Set admission");
    assert!(prior > 0, "lead writes precede this phase");
    drop(b);
    assert_eq!(c.outstanding(), (0, 0));
    before.set(None);
    let c = checker(prior + q - 1);
    let mut b = builder(&s, &p, &e, &c);
    let observed = before.clone();
    let observed_c = c.clone();
    court::observe_claim_membership_admission_v2(Some(Box::new(move || observed.set(Some(observed_c.outstanding().0)))));
    let rider_id = attempt_id_v2(&rider.attempt);
    b.pending_riders.push((claim, vec![rider]));
    let mut skips = Vec::new();
    let result = apply_pending_riders_v1(&mut b, &ctx(3, 72, 3), &p, Some(&admission), &mut skips);
    assert!(skips.is_empty(), "local refusal never becomes a semantic skipped rider");
    assert_eq!(before.get(), Some(prior), "not an earlier writer refusal");
    assert!(matches!(result, Err(PalwStateV2Error::NativeResource(_))), "no CapacityRiders string/semantic skip");
    assert!(!b.state.claims.contains_key(&rider_id));
    // The block fold propagates this typed error and publishes no output.
    // Dropping failed construction cannot publish its partially written lead.
    drop(b);
    assert_eq!(c.outstanding(), (0, 0));
    let context = PalwStateV2Error::NativeContextUnavailable(
        crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
    );
    assert!(matches!(rider_attempt_refusal_v2(0, context), PalwStateV2Error::NativeContextUnavailable(_)));
    assert!(matches!(rider_attempt_refusal_v2(2, PalwStateV2Error::MissingClaim(claim)), PalwStateV2Error::CapacityRiders(_)));
}

#[test]
fn winning_original_transfers_its_bucket_entry_at_constant_occupancy() {
    let (s, p, existing) = source();
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut b = TransitionBuilder::new(&s, &p, false, false, false, false, &extras);
    let point = ctx(3, 80, 3);
    let hard =
        crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(&p, &s.claims[&existing], palw_da_disclose_window_daa_v1(&p));
    let cap = p.court_capacity_at_v1(point.daa_score).unwrap().admission_claims_per_bucket(p.turn_deadline_daa());
    assert!(cap >= 2);
    for i in 1..cap {
        let room = court::winner_court_bucket_room(&b.state, &p, h64(1), point.daa_score, hard).unwrap();
        assert_eq!((room.legacy_claims, room.winner_reservations, room.capacity), (1, i - 1, cap));
        assert_eq!(room.bucket, hard / room.width_daa);
        court::reserve_winner_court_bucket(&mut b, &point, h64(1), hard, h64(4000 + i), 1024 + i).unwrap();
        if i == 1 {
            assert!(court::reserve_winner_court_bucket(&mut b, &point, h64(1), hard + room.width_daa, h64(4001), 2048).is_err());
            assert_eq!(b.state.winner_work_material_bytes(h64(4001)), Some(1025));
            assert!(b.state.check_unassigned_winner_slot(hard + room.width_daa, h64(4001)).is_err());
        }
    }
    let full = |b: &mut TransitionBuilder<'_>| {
        let preview = court::check_winner_court_room(&b.state, &p, h64(1), point.daa_score, hard);
        assert_eq!(preview, court::reserve_winner_court_bucket(b, &point, h64(1), hard, h64(9999), 2048));
        assert!(matches!(preview, Err(PalwStateV2Error::CourtClaimAdmissionFull { admitted, .. }) if admitted == cap));
    };
    let total: u128 = (1..cap).map(|i| u128::from(1024 + i)).sum();
    assert_eq!(b.state.winner_work_material_totals(hard).unwrap(), (total, 0));
    court::release_elapsed_winner_buckets(&mut b, hard).unwrap();
    full(&mut b);
    court::assign_winner_court_bucket(&mut b, hard, h64(4001), h64(5001)).unwrap();
    full(&mut b);
    assert_eq!(b.state.winner_work_material_bytes(h64(4001)), Some(1025));
    assert_eq!(b.state.winner_work_material_totals(hard).unwrap(), (total - 1025, 1025));
    assert_eq!(b.state.winner_work_material_totals(hard + 1).unwrap(), (0, 0));
    let cap = u64::try_from(total).unwrap() + 9;
    assert!(b.state.check_winner_material_stock(hard, [4, 5].into_iter(), Some(cap)).is_ok());
    assert!(b.state.check_winner_material_stock(hard, [4, 6].into_iter(), Some(cap)).is_err());
    assert!(b.state.check_winner_material_stock(hard, [1].into_iter(), None).is_err());
    assert!(b.state.check_winner_material_stock(hard + 1, [cap].into_iter(), Some(cap)).is_ok());
    b.state.check_winner_court_owner(hard, h64(4001), h64(5001)).unwrap();
    assert!(b.state.check_winner_court_owner(hard, h64(4001), h64(5002)).is_err());
    assert!(court::assign_winner_court_bucket(&mut b, hard, h64(4001), h64(5002)).is_err());
    assert!(court::assign_winner_court_bucket(&mut b, hard + 1, h64(4001), h64(5001)).is_err());
    // The existing escrow claim retains its own place. Rechecking its admission excludes itself.
    b.check_funded_original_court_admission_native_v2(existing, point.daa_score).unwrap();
    // A timely material request survives its hard cut while unresolved. An elapsed
    // independent reservation can still be reclaimed during the same sweep.
    let claim = h64(5001);
    let table = crate::palw_state_v2::qf1_terminal_court::TABLE;
    let mut case_key = crate::palw_state_v2::qf1_terminal_court::key(b'M', &claim.as_bytes());
    case_key.extend_from_slice(h64(5002).as_byte_slice());
    let mut case = crate::palw_tb1::panel_material::PanelMaterialCase {
        request: h64(6001),
        deadline: hard,
        attempt: [1; 32],
        root: h64(6002),
        count: 1,
        index: 0,
        pending: true,
    };
    b.write_kernel_row_encoded_v1(table, &case_key, Some(&case)).unwrap();
    assert_eq!(b.state.winner_work_material_totals(hard + 1).unwrap(), (0, 1025));
    assert!(b.state.check_winner_material_stock(hard + 1, [cap - 1024].into_iter(), Some(cap)).is_err());
    court::release_elapsed_winner_buckets(&mut b, hard + 1).unwrap();
    court::release_elapsed_winner_buckets(&mut b, hard + 1).unwrap();
    assert_eq!(b.state.winner_work_material_bytes(h64(4001)), Some(1025));
    assert_eq!(b.state.winner_work_material_totals(hard + 1).unwrap(), (0, 1025));
    assert_eq!(b.state.winner_work_material_bytes(h64(4002)), None);
    case.pending = false;
    b.write_kernel_row_encoded_v1(table, &case_key, Some(&case)).unwrap();
    court::release_elapsed_winner_buckets(&mut b, hard + 2).unwrap();
    assert_eq!(b.state.winner_work_material_totals(hard + 2).unwrap(), (0, 0));
    assert_eq!(b.state.winner_work_material_bytes(h64(4001)), None);
    assert!(!b.state.kernel_route.as_ref().unwrap().aux.keys().any(|(_, key)| key.starts_with(court::WINNER_COURT_SLOT)));
    assert!(court::assign_winner_court_bucket(&mut b, hard, h64(4001), h64(5001)).is_err());
    assert!(court::palw_funded_court_reserve_claims_v1(&b.state).contains(&existing));
}

#[test]
fn winner_stock_and_sweep_wait_for_the_claims_held_lot() {
    let (state, params, existing) = source();
    let extras = PalwTransitionExtrasV1 {
        private_common_admission: true,
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let point = ctx(3, 80, 3);
    let hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
        &params,
        &state.claims[&existing],
        palw_da_disclose_window_daa_v1(&params),
    );
    let reservation = h64(4001);
    let claim = h64(5001);
    court::reserve_winner_court_bucket(&mut builder, &point, h64(1), hard, reservation, 1025).unwrap();
    court::assign_winner_court_bucket(&mut builder, hard, reservation, claim).unwrap();
    bmr1::duty_exposure(&mut builder, bmr1::Duty::PanelSeat, claim, h64(1), bond_key(1), 1, true).unwrap();
    assert_eq!(builder.state.winner_work_material_totals(hard + 1).unwrap(), (0, 1025));
    court::release_elapsed_winner_buckets(&mut builder, hard + 1).unwrap();
    assert_eq!(builder.state.winner_work_material_bytes(reservation), Some(1025));
    bmr1::duty_exposure(&mut builder, bmr1::Duty::PanelSeat, claim, h64(1), bond_key(1), 1, false).unwrap();
    assert_eq!(builder.state.winner_work_material_totals(hard + 1).unwrap(), (0, 0));
    let post_final_key = [super::super::qf1_terminal_court::POST_FINAL_CONTRACT.as_slice(), claim.as_byte_slice()].concat();
    let terms = crate::palw_tb1::exec_registration::PostFinalTerms {
        last_final_daa: hard,
        notice_width_daa: 7,
        miner_liability_sompi: 1,
        panel_liability_sompi: 1,
    };
    builder.write_kernel_row_encoded_v1(super::super::qf1_terminal_court::TABLE, &post_final_key, Some(&(terms, h64(5)))).unwrap();
    for duty in [bmr1::Duty::Qf1Miner, bmr1::Duty::Qf1Panel, bmr1::Duty::Qf1Supplier] {
        bmr1::duty_exposure(&mut builder, duty, claim, h64(1), bond_key(1), 1, true).unwrap();
        court::release_elapsed_winner_buckets(&mut builder, hard + 1).unwrap();
        assert_eq!(builder.state.winner_work_material_bytes(reservation), Some(1025));
        bmr1::duty_exposure(&mut builder, duty, claim, h64(1), bond_key(1), 1, false).unwrap();
    }
    court::release_elapsed_winner_buckets(&mut builder, hard + 1).unwrap();
    assert_eq!(builder.state.winner_work_material_bytes(reservation), None);
    // Replaying the same eligible cut cannot free a second slot or
    // remove an unrelated reservation once the original was consumed.
    let released = builder.state.state_root();
    court::release_elapsed_winner_buckets(&mut builder, hard + 1).unwrap();
    assert_eq!(builder.state.state_root(), released);
}

#[test]
fn winner_slots_share_active_outside_ingress_across_deadline_buckets() {
    let (s, p, existing) = source();
    let p = p.with_court_outsider_lane_from_daa(Some(0));
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let point = ctx(3, 80, 3);
    let turn = p.turn_deadline_daa();
    let width = p.court_capacity_at_v1(point.daa_score).unwrap().admission_bucket_daa(turn, p.window_court());
    let cap =
        crate::palw_court_paid_ingress_v1::palw_court_ingress_reserved_claims_cap_v1(palw_max_concurrent_court_sessions_v1(turn));
    let mut b = TransitionBuilder::new(&s, &p, false, false, false, false, &extras);
    assert_eq!(court::court_ingress_reserved_claims_v1(&b.state, &p, point.daa_score), vec![existing]);
    // Fill the non-reserved room with already-open sessions. The legacy claim
    // still needs its own first outside session even when it has no current one.
    let max_sessions = palw_max_concurrent_court_sessions_v1(turn);
    let ladder = crate::palw_bisect::PalwBisectLadderV1::open(
        &h64(31),
        &h64(32),
        &h64(33),
        &h64(34),
        crate::palw_bisect::PalwBisectSpaceV1::StepLeaves,
        8,
        point.daa_score,
        point.daa_score + turn,
    )
    .unwrap();
    for n in 1..max_sessions {
        b.state.court_sessions.insert(
            h64(8000 + n),
            PalwCourtSessionStateV2 {
                claim: h64(6000 + n),
                challenger_bond: PalwBondKeyV2(stored_outpoint(n)),
                opened_daa: point.daa_score,
                deadline_daa: point.daa_score + turn,
                ladder: ladder.clone(),
                dissection: None,
            },
        );
    }
    assert!(matches!(
        court::reserve_winner_court_bucket(&mut b, &point, h64(1), point.daa_score + width, h64(9999), 2048),
        Err(PalwStateV2Error::CourtSessionsAtCapacity { .. })
    ));
    assert!(matches!(
        court::check_winner_court_room(&b.state, &p, h64(1), point.daa_score, point.daa_score + width),
        Err(PalwStateV2Error::CourtSessionsAtCapacity { .. })
    ));
    b.state.court_sessions.clear();
    assert!(cap >= 2);
    for n in 1..cap {
        court::check_winner_court_room(&b.state, &p, h64(1), point.daa_score, point.daa_score + width * n).unwrap();
        court::reserve_winner_court_bucket(&mut b, &point, h64(1), point.daa_score + width * n, h64(4000 + n), 1024 + n).unwrap();
    }
    court::assign_winner_court_bucket(&mut b, point.daa_score + width, h64(4001), h64(5001)).unwrap();
    let later = point.daa_score + width * cap;
    for result in [
        court::check_winner_court_room(&b.state, &p, h64(1), point.daa_score, later),
        court::reserve_winner_court_bucket(&mut b, &point, h64(1), later, h64(9999), 2048),
        court::palw_court_ingress_claim_admits_v1(&b.state, &p, &h64(1), point.daa_score),
    ] {
        assert!(matches!(result, Err(PalwStateV2Error::CourtClaimAdmissionFull { bucket: 0, admitted, cap: limit, .. })
            if admitted == cap && limit == cap));
    }
    assert_eq!(court::court_ingress_reserved_claims_v1(&b.state, &p, point.daa_score), vec![existing]);
    court::palw_court_ingress_claim_admits_v1(&b.state, &p, &h64(1), point.daa_score + width + 1).unwrap();
}

#[test]
fn clocked_stock_transfers_once_and_unclaimed_slots_expire_after_the_inclusive_deadline() {
    let (state, params, existing) = source();
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let point = ctx(3, 80, 3);
    let policy = params.court_capacity_at_v1(point.daa_score).unwrap();
    let width = policy.admission_bucket_daa(params.turn_deadline_daa(), params.window_court());
    let legacy_hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
        &params,
        &state.claims[&existing],
        palw_da_disclose_window_daa_v1(&params),
    );
    let first = ((point.daa_score.max(legacy_hard) / width) + 1) * width;
    let last = first + width;
    let deadline = last + 1;
    let class = h64(1);
    let slots = [(h64(4001), h64(5001), 11u64), (h64(4002), h64(5002), 17u64)];
    for winners in 0..=slots.len() {
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        for &(slot, _, bytes) in &slots {
            court::reserve_winner_stock(&mut builder, &point, class, deadline, slot, bytes, first, last).unwrap();
            assert!(court::reserve_winner_stock(&mut builder, &point, class, deadline + 1, slot, bytes, first, last).is_err());
        }
        let service_count = |b: &TransitionBuilder<'_>, now| match court::winner_court_bucket_room(&b.state, &params, class, now, last)
        {
            Ok(room) => room.winner_reservations,
            Err(PalwStateV2Error::CourtClaimAdmissionFull { bucket, admitted, .. }) if bucket == last / width => admitted,
            other => panic!("unexpected service room: {other:?}"),
        };
        assert_eq!(service_count(&builder, point.daa_score), 2);
        let mut assigned = 0u128;
        for &(slot, claim, bytes) in &slots[..winners] {
            builder.state.check_unassigned_winner_slot(deadline, slot).unwrap();
            for outside in [first - 1, last + 1] {
                assert!(court::assign_winner_stock(&mut builder, point.daa_score, class, deadline, slot, claim, outside).is_err());
            }
            court::assign_winner_stock(&mut builder, point.daa_score, class, deadline, slot, claim, last).unwrap();
            // The Original writer installs its exact deadline in the same transition as the transfer.
            let due = [qf1_terminal_court::HARD_DUE.as_slice(), &last.to_be_bytes(), claim.as_byte_slice()].concat();
            builder.write_kernel_row_encoded_v1(qf1_terminal_court::TABLE, &due, Some(&true)).unwrap();
            assert_eq!(service_count(&builder, point.daa_score), 2);
            assert!(builder.state.check_unassigned_winner_slot(deadline, slot).is_err());
            assert!(court::assign_winner_stock(&mut builder, point.daa_score, class, deadline, slot, claim, last).is_err());
            assert!(court::assign_winner_stock(&mut builder, point.daa_score, class, deadline, slot, h64(6001), last).is_err());
            assigned += u128::from(bytes);
        }
        assert_eq!(service_count(&builder, last), 2);
        court::release_elapsed_winner_buckets(&mut builder, deadline).unwrap();
        assert_eq!(builder.state.winner_work_material_totals(deadline).unwrap(), (28 - assigned, assigned));
        assert!(builder.state.check_winner_material_stock(deadline, [1].into_iter(), Some(28)).is_err());
        for _ in 0..2 {
            court::release_elapsed_winner_buckets(&mut builder, deadline + 1).unwrap();
            for &(slot, claim, _) in &slots {
                assert_eq!(builder.state.winner_work_material_bytes(slot), None);
                assert!(court::assign_winner_stock(&mut builder, point.daa_score, class, deadline, slot, claim, last).is_err());
            }
            assert!(builder.state.check_winner_material_stock(deadline + 1, [28].into_iter(), Some(28)).is_ok());
            assert!(court::palw_funded_court_reserve_claims_v1(&builder.state).contains(&existing));
        }
    }
}

#[test]
fn pre_exec_service_cover_checks_an_interior_full_bucket_before_writing() {
    let (state, params, existing) = source();
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let point = ctx(3, 80, 3);
    let class = h64(1);
    let policy = params.court_capacity_at_v1(point.daa_score).unwrap();
    let width = policy.admission_bucket_daa(params.turn_deadline_daa(), params.window_court());
    let legacy_hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
        &params,
        &state.claims[&existing],
        palw_da_disclose_window_daa_v1(&params),
    );
    // Use a bucket after the old claim so it does not change the measured occupancy.
    let middle = ((legacy_hard.max(point.daa_score) / width) + 2) * width;
    let first = middle - 1;
    let last = middle + width;
    let deadline = last + 1;
    let cap = policy.admission_claims_per_bucket(params.turn_deadline_daa());
    let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    for i in 0..cap {
        let room = court::timed_winner_court_room(&b.state, &params, class, point.daa_score, middle, middle).unwrap();
        assert_eq!(room.winner_reservations, i);
        court::reserve_winner_stock(&mut b, &point, class, deadline, h64(7000 + i), 1, middle, middle).unwrap();
    }
    let delta = PalwStateDeltaV2 { point, entries: b.entries.clone() };
    let replay = apply_delta_v2(&state, &delta, &params).unwrap();
    assert_eq!(replay.kernel_route, b.state.kernel_route);
    let reverted = revert_delta_v2(&replay, &delta, &params).unwrap();
    assert_eq!(reverted.kernel_route, state.kernel_route);
    let rejected = h64(8000);
    let preview = court::timed_winner_court_room(&b.state, &params, class, point.daa_score, first, last);
    assert_eq!(preview, court::timed_winner_court_room(&replay, &params, class, point.daa_score, first, last));
    assert!(matches!(preview, Err(PalwStateV2Error::CourtClaimAdmissionFull { bucket, admitted, .. })
        if bucket == middle / width && admitted == cap));
    assert!(court::reserve_winner_stock(&mut b, &point, class, deadline, rejected, 1, first, last).is_err());
    assert_eq!(b.state.winner_work_material_bytes(rejected), None);
    // Earlier hard deadlines cease to compete with the next bucket, even though stock is still funded.
    let later = court::timed_winner_court_room(&b.state, &params, class, middle + 1, last, last).unwrap();
    assert_eq!(later.winner_reservations, 0);
    assert_eq!(b.state.winner_work_material_totals(middle + 1).unwrap(), (u128::from(cap), 0));
}

#[test]
fn shared_marker_slots_reserve_capacity_together_and_replay_atomically() {
    use crate::palw_tb1::winner_capacity::{PeriodicCourtStages, ServiceVector};
    let (state, params, legacy_claim) = source();
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let close = ctx(3, 80, 3);
    let policy = params.court_capacity_at_v1(close.daa_score).unwrap();
    let width = policy.admission_bucket_daa(params.turn_deadline_daa(), params.window_court());
    let old_hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
        &params,
        &state.claims[&legacy_claim],
        palw_da_disclose_window_daa_v1(&params),
    );
    let first = (old_hard.max(close.daa_score + 32) / width + 1) * width;
    let last = first + width;
    let deadline = last + 5;
    let slots = [h64(6100), h64(6101)];
    let rate = ServiceVector { compute_mass: 3, transient_mass: 5, verification_units: 7 };
    let cap = ServiceVector { compute_mass: 6, transient_mass: 10, verification_units: 14 };
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    let stages = PeriodicCourtStages { notice: close.daa_score + 1, windows: [9, 1, 9, 9], markers: [1, 1, 1] };
    // DAA 84..=86 is the only complete acquisition phase before 86.
    // Reserve it for the constrained slot even though the other slot sorts first.
    let constrained = PeriodicCourtStages { windows: [5, 1, 9, 9], ..stages };
    let plan = |slots: &[Option<(PeriodicCourtStages, u64)>]| {
        builder.state.plan_court_phases(close.blue_score, close.daa_score, 2, 3, slots, None)
    };
    assert_eq!(plan(&[None, Some((constrained, first))]).unwrap(), [(2, 1, 3), (2, 0, 3)]);
    assert!(plan(&[Some((constrained, first)); 2]).is_err());
    let turns = plan(&[None, Some((stages, first))]).unwrap();
    for (slot, &turn) in slots.into_iter().zip(&turns) {
        court::reserve_winner_stock(&mut builder, &close, h64(1), deadline, slot, 17, first, last).unwrap();
        court::reserve_winner_service_vector(
            &mut builder,
            &close,
            deadline,
            slot,
            last,
            rate,
            cap,
            Some(turn),
            (slot == slots[1]).then_some(stages),
            None,
        )
        .unwrap();
    }
    let cutoff = close.blue_score + 2;
    court::record_original_cutoff(&mut builder, deadline, slots[1], cutoff).unwrap();
    let route = builder.state.kernel_route.as_ref().unwrap();
    for (phase, slot) in slots.into_iter().enumerate() {
        let key = [b"G14TRSV5".as_slice(), &deadline.to_be_bytes(), slot.as_byte_slice()].concat();
        let turn: (u8, u8, u64) = if slot == slots[0] {
            route.aux_row(qf1_terminal_court::TABLE, &key).unwrap()
        } else {
            let (turn, restored): (_, PeriodicCourtStages) = route.aux_row(qf1_terminal_court::TABLE, &key).unwrap();
            assert_eq!(restored, stages);
            turn
        };
        assert_eq!(turn, (2, phase as u8, 3));
        assert_eq!(builder.state.registered_winner_service_rate(deadline, slot), Ok(Some(rate)));
    }
    assert!(builder.state.winner_marker_turn(close.daa_score, 2, 3).is_err());
    assert!(builder.state.check_winner_service_vector(close.daa_score, last, rate, cap).is_err());
    let delta = PalwStateDeltaV2 { point: close, entries: builder.entries.clone() };
    let restored = apply_delta_v2(&state, &delta, &params).unwrap();
    assert_eq!(restored.kernel_route, builder.state.kernel_route);
    qf1_terminal_court::check_winner_stock_snapshot(restored.kernel_route.as_ref().unwrap()).unwrap();
    let reverted = revert_delta_v2(&restored, &delta, &params).unwrap();
    assert_eq!(reverted.kernel_route, state.kernel_route);

    // A sibling with no Original reaches PANEL close under the same funded
    // clock. Only the new staged slot frees its capacity and unused reward.
    use crate::palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetOriginV1, PalwBudgetVectorV1};
    let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
    let mut budget = PalwBondBudgetStateV1::new(close.daa_score, &policy);
    let reward = 17;
    budget
        .reserve(
            &policy,
            10_000_000_000,
            slots[1],
            bond_key(1),
            None,
            close.daa_score,
            PalwBudgetVectorV1 { reward_sompi: reward, ..PalwBudgetVectorV1::ZERO },
            PalwBudgetOriginV1::Moe2ExecBound { close: close.block, slot: 1, expires_at: deadline },
            false,
            &mut Vec::new(),
        )
        .unwrap();
    let mut unassigned = restored.clone();
    unassigned.bond_budget = Some(budget);
    let cutoff_point = ctx(8, close.daa_score + 2, cutoff);
    let mut elapsed = TransitionBuilder::new(&unassigned, &params, false, false, false, false, &extras);
    court::expire_unassigned_winner_slots(&mut elapsed, cutoff - 1).unwrap();
    assert!(elapsed.entries.is_empty());
    court::expire_unassigned_winner_slots(&mut elapsed, cutoff).unwrap();
    let writes = elapsed.entries.len();
    assert!(writes > 0);
    court::expire_unassigned_winner_slots(&mut elapsed, cutoff + 1).unwrap();
    assert_eq!(elapsed.entries.len(), writes);
    assert_eq!(elapsed.state.winner_work_material_bytes(slots[1]), None);
    assert!(elapsed.state.registered_winner_service_rate(deadline, slots[1]).is_err());
    assert_eq!(elapsed.state.registered_winner_service_rate(deadline, slots[0]), Ok(Some(rate)));
    assert_eq!(elapsed.state.winner_marker_turn(cutoff_point.daa_score, 2, 3), Ok(turns[1]));
    let expired = elapsed.state.bond_budget().unwrap().claim_row(&slots[1]).unwrap();
    assert!(!expired.live);
    assert_eq!(expired.consumed, PalwBudgetVectorV1::ZERO);
    assert_eq!(expired.reserved.reward_sompi, 0);
    let expiry_delta = PalwStateDeltaV2 { point: cutoff_point, entries: elapsed.entries };
    let expired_state = apply_delta_v2(&unassigned, &expiry_delta, &params).unwrap();
    assert_eq!(expired_state.kernel_route, elapsed.state.kernel_route);
    assert_eq!(expired_state.bond_budget, elapsed.state.bond_budget);
    let undone = revert_delta_v2(&expired_state, &expiry_delta, &params).unwrap();
    assert_eq!(undone.state_root(), unassigned.state_root());

    // Exercise both ownership transfers and their marker bindings. These are
    // synthetic transition fixtures, not signed Originals or real Claims.
    use crate::palw_tb1::winner_clock::Deadlines;
    use qf1_terminal_court::{CLAIM_SERVICE_RATE, CLOCKS, HARD_DUE, TABLE};
    let intake = ctx(4, close.daa_score + 1, 4);
    let claims = [h64(7100), h64(7101)];
    let mut assigned = TransitionBuilder::new(&restored, &params, false, false, false, false, &extras);
    for (slot, claim) in slots.into_iter().zip(claims) {
        let rate_key = [CLAIM_SERVICE_RATE.as_slice(), claim.as_byte_slice()].concat();
        assigned.write_kernel_row_encoded_v1(TABLE, &rate_key, Some(&rate)).unwrap();
        let terms_key = [b"G14MSRV2".as_slice(), claim.as_byte_slice()].concat();
        assigned.write_kernel_row_encoded_v1(TABLE, &terms_key, Some(&(1u64, 1u64, 0u64))).unwrap();
        court::assign_winner_stock(&mut assigned, intake.daa_score, h64(1), deadline, slot, claim, first).unwrap();
        let due = [HARD_DUE.as_slice(), &first.to_be_bytes(), claim.as_byte_slice()].concat();
        assigned.write_kernel_row_encoded_v1(TABLE, &due, Some(&true)).unwrap();
        let clocks = Deadlines {
            accepted: intake.daa_score,
            notice_until: intake.daa_score + 1,
            hard_until: first,
            material_until: deadline,
            liability_until: deadline,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        };
        let clock_key = [CLOCKS.as_slice(), claim.as_byte_slice()].concat();
        assigned.write_kernel_row_encoded_v1(TABLE, &clock_key, Some(&clocks)).unwrap();
    }
    let assigned_delta = PalwStateDeltaV2 { point: intake, entries: assigned.entries.clone() };
    let assigned_state = apply_delta_v2(&restored, &assigned_delta, &params).unwrap();
    assert_eq!(assigned_state.kernel_route, assigned.state.kernel_route);
    qf1_terminal_court::check_winner_stock_snapshot(assigned_state.kernel_route.as_ref().unwrap()).unwrap();
    let mut after_cutoff = TransitionBuilder::new(&assigned_state, &params, false, false, false, false, &extras);
    court::expire_unassigned_winner_slots(&mut after_cutoff, cutoff).unwrap();
    assert!(after_cutoff.entries.is_empty());
    for (phase, claim) in claims.into_iter().enumerate() {
        let key = [b"G14TRCL5".as_slice(), claim.as_byte_slice()].concat();
        let route = assigned_state.kernel_route.as_ref().unwrap();
        let turn: (u64, Hash64, (u8, u8, u64)) = if phase == 0 {
            route.aux_row(TABLE, &key).unwrap()
        } else {
            let (booking, staged): (_, bool) = route.aux_row(TABLE, &key).unwrap();
            assert!(staged);
            booking
        };
        assert_eq!(turn, (deadline, slots[phase], (2, phase as u8, 3)));
        let expected = (phase == 1).then(|| (stages.placement(turn.2, first).unwrap(), stages.markers, 6));
        assert_eq!(assigned_state.qf1_periodic_court_stages(claim).unwrap(), expected);
    }
    let phase = (2, 1, 3);
    let layout = stages.placement(phase, first).unwrap();
    for [start, end, _] in layout {
        for state in [&restored, &assigned_state] {
            assert!(state.court_stages_overlap(start, start).unwrap());
            assert!(state.court_stages_overlap(end, end).unwrap());
            assert!(!state.court_stages_overlap(start - 1, start - 1).unwrap());
        }
    }
    check_skipped_response_retry(&assigned_state, &params, &extras, claims[1]);
    let mut corrupt = assigned_state.kernel_route.as_ref().unwrap().clone();
    let marker_key = [b"G14TRSV5".as_slice(), &deadline.to_be_bytes(), slots[1].as_byte_slice()].concat();
    corrupt.aux.insert((TABLE, marker_key), borsh::to_vec(&(2u8, 1u8, 3u64)).unwrap());
    assert!(qf1_terminal_court::check_winner_stock_snapshot(&corrupt).is_err());
    assert_eq!(revert_delta_v2(&assigned_state, &assigned_delta, &params).unwrap().kernel_route, restored.kernel_route);
}

// Exercise the normal expiry fold and its reversible due-row writes with the
// assigned phase from the two-slot fixture. The block jumps over DAA 87.
fn check_skipped_response_retry(
    assigned: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    extras: &PalwTransitionExtrasV1,
    claim: Hash64,
) {
    use crate::palw_tb1::{
        material_supplier::{AttributionPolicy, SupplierFunding},
        panel_material::PanelMaterialCase,
    };
    use qf1_terminal_court::TABLE;
    let actor = h64(7300);
    let case =
        PanelMaterialCase { request: h64(7299), deadline: 94, attempt: [0; 32], root: h64(7298), count: 1, index: 0, pending: true };
    let mut setup = TransitionBuilder::new(assigned, params, false, false, false, false, extras);
    setup
        .write_kernel_row_encoded_v1(TABLE, &[b"M".as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat(), Some(&case))
        .unwrap();
    let original = [b"G14MTRN1".as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
    setup.write_kernel_row_encoded_v1(TABLE, &original, Some(&(87u64, 93u64))).unwrap();
    let funding = SupplierFunding {
        attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 1, protected_pair_mass: 1, relay_sompi_per_kg: 1 },
        inputs: [stored_outpoint(10), stored_outpoint(11)],
        fees: [1, 1],
        reuse_response_change: true,
    };
    setup.write_kernel_row_encoded_v1(TABLE, &[b"G14SFND2".as_slice(), claim.as_byte_slice()].concat(), Some(&funding)).unwrap();
    let remaining = [b"G14SFEE1".as_slice(), claim.as_byte_slice()].concat();
    setup.write_kernel_row_encoded_v1(TABLE, &remaining, Some(&2u64)).unwrap();
    for point in funding.inputs {
        let key = [b"G14SOWN2".as_slice(), point.transaction_id.as_byte_slice(), &point.index.to_be_bytes()].concat();
        setup.write_kernel_row_encoded_v1(TABLE, &key, Some(&claim)).unwrap();
    }
    setup.write_kernel_row_encoded_v1(TABLE, &[b"G14MTD01".as_slice(), &87u64.to_be_bytes()].concat(), Some(&(claim, actor))).unwrap();
    let parent = apply_delta_v2(assigned, &PalwStateDeltaV2 { point: ctx(5, 84, 5), entries: setup.entries }, params).unwrap();
    let point = ctx(6, 88, 6);
    let mut underfunded = TransitionBuilder::new(&parent, params, false, false, false, false, extras);
    underfunded.write_kernel_row_encoded_v1(TABLE, &remaining, Some(&1u64)).unwrap();
    qf1_terminal_court::close_elapsed_winner_cases(&mut underfunded, &point).unwrap();
    assert_eq!(underfunded.state.qf1_reserved_material_turn_at(89), None);
    assert!(underfunded.state.qf1_pending_material_case_at(claim, actor, 89).unwrap().is_some());
    let mut fold = TransitionBuilder::new(&parent, params, false, false, false, false, extras);
    qf1_terminal_court::close_elapsed_winner_cases(&mut fold, &point).unwrap();
    let delta = PalwStateDeltaV2 { point, entries: fold.entries };
    let recovered = apply_delta_v2(&parent, &delta, params).unwrap();
    assert_eq!(recovered.qf1_material_request_turn(claim, actor), Some((87, 93)));
    assert_eq!(recovered.qf1_material_retry_turn(claim, actor), Some(89));
    assert_eq!(recovered.qf1_reserved_material_turn_at(87), None);
    assert_eq!(recovered.qf1_reserved_material_turn_at(89), Some((claim, actor)));
    assert_eq!(recovered.qf1_original_material_turn_at(89), None);
    qf1_terminal_court::check_winner_stock_snapshot(recovered.kernel_route.as_ref().unwrap()).unwrap();
    assert_eq!(revert_delta_v2(&recovered, &delta, params).unwrap().kernel_route, parent.kernel_route);
    let retry_point = ctx(7, 89, 7);
    let mut retry_extras = extras.clone();
    retry_extras.qf1_empty_service_block = Some(retry_point.block);
    retry_extras.qf1_service_input_values = Some((retry_point.block, [100, 100]));
    let mut second = TransitionBuilder::new(&recovered, params, false, false, false, false, &retry_extras);
    qf1_terminal_court::close_elapsed_winner_cases(&mut second, &retry_point).unwrap();
    assert_eq!(second.state.qf1_material_empty_block(claim, actor), None);
    assert_eq!(second.state.qf1_material_retry_turn(claim, actor), None);
    assert_eq!(second.state.qf1_reserved_material_turn_at(89), None);
    assert_eq!(second.state.qf1_material_turn_funding(claim, actor), None);
    assert!(second.state.qf1_pending_material_case_at(claim, actor, 90).unwrap().is_some());
}

#[test]
fn two_shared_slots_reserve_when_only_one_slots_mass_fits() {
    use crate::palw_tb1::winner_capacity::ServiceVector;
    let (state, params, legacy_claim) = source();
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        winner_exclusive_marker: true,
        ..Default::default()
    };
    let close = ctx(3, 80, 3);
    let policy = params.court_capacity_at_v1(close.daa_score).unwrap();
    let width = policy.admission_bucket_daa(params.turn_deadline_daa(), params.window_court());
    let old_hard = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
        &params,
        &state.claims[&legacy_claim],
        palw_da_disclose_window_daa_v1(&params),
    );
    let first = (old_hard.max(close.daa_score + 3) / width + 1) * width;
    let last = first + width;
    let deadline = last + 5;
    let rate = ServiceVector { compute_mass: 92_061, transient_mass: 200_460, verification_units: 45_785_376_306 };
    // One slot fits. The sum of both transients does not. Distinct marker turns
    // are different blocks, so the close still reserves both.
    let cap = ServiceVector { compute_mass: 283_962, transient_mass: 301_075, verification_units: 137_344_553_588 };
    let slots = [h64(6200), h64(6201)];
    let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    for slot in slots {
        court::reserve_winner_stock(&mut builder, &close, h64(1), deadline, slot, 17, first, last).unwrap();
        court::reserve_winner_service_vector(
            &mut builder,
            &close,
            deadline,
            slot,
            last,
            rate,
            cap,
            Some((2, u8::from(slot == slots[1]), 180)),
            None,
            None,
        )
        .unwrap();
    }
    let route = builder.state.kernel_route.as_ref().unwrap();
    for (phase, slot) in slots.into_iter().enumerate() {
        let key = [b"G14TRSV5".as_slice(), &deadline.to_be_bytes(), slot.as_byte_slice()].concat();
        let turn: (u8, u8, u64) = route.aux_row(qf1_terminal_court::TABLE, &key).unwrap();
        assert_eq!(turn, (2, phase as u8, 180));
    }
    assert!(matches!(
        court::reserve_winner_service_vector(
            &mut builder, &close, deadline, h64(6202), last,
            ServiceVector { transient_mass: rate.transient_mass * 2, ..rate }, cap, Some((2, 0, 180)), None, None,
        ),
        Err(PalwStateV2Error::CourtCapacityRefused(ref why)) if why == "winner service transient Mass exhausted"
            || why == "no remaining independent Court marker turn"
    ));
}

#[test]
fn timed_slot_rates_follow_registration_assignment_and_release_deltas() {
    use crate::palw_tb1::{winner_capacity::ServiceVector, winner_clock::Deadlines};
    use qf1_terminal_court::{CLAIM_SERVICE_RATE, CLOCKS, HARD_DUE, TABLE};

    let (state, params, legacy_claim) = source();
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
            network_domain: h64(41),
            ruleset_digest: h64(42),
            ..Default::default()
        }),
        ..Default::default()
    };
    let close = ctx(3, 80, 3);
    let policy = params.court_capacity_at_v1(close.daa_score).unwrap();
    let width = policy.admission_bucket_daa(params.turn_deadline_daa(), params.window_court());
    let old_deadline = crate::palw_court_clock_v2::palw_claim_court_reserve_hard_v2(
        &params,
        &state.claims[&legacy_claim],
        palw_da_disclose_window_daa_v1(&params),
    );
    let first = (old_deadline.max(close.daa_score + 3) / width + 1) * width;
    let last = first + width;
    let funded = last + 5;
    let class = h64(1);
    let slots = [h64(4100), h64(4101)];
    let won = h64(5100);
    let rate = ServiceVector { compute_mass: 3, transient_mass: 5, verification_units: 7 };
    let cap = ServiceVector { compute_mass: 6, transient_mass: 10, verification_units: 14 };

    let replay = |parent: &PalwChainStateV2, b: &TransitionBuilder<'_>, point| {
        let delta = PalwStateDeltaV2 { point, entries: b.entries.clone() };
        let child = apply_delta_v2(parent, &delta, &params).unwrap();
        assert_eq!(child.kernel_route, b.state.kernel_route);
        assert_eq!(revert_delta_v2(&child, &delta, &params).unwrap().kernel_route, parent.kernel_route);
        qf1_terminal_court::check_winner_stock_snapshot(child.kernel_route.as_ref().unwrap()).unwrap();
        child
    };

    let mut register = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
    for slot in slots {
        court::reserve_winner_stock(&mut register, &close, class, funded, slot, 17, first, last).unwrap();
        if slot == slots[1] {
            // Both would fit the Mass budget. One missing verification unit refuses the second rate.
            let tight = ServiceVector { verification_units: cap.verification_units - 1, ..cap };
            let entries = register.entries.len();
            assert!(matches!(
                court::reserve_winner_service_vector(&mut register, &close, funded, slot, last, rate, tight, None, None, None),
                Err(PalwStateV2Error::CourtCapacityRefused(ref why)) if why == "winner service verification capacity exhausted"
            ));
            assert_eq!(register.entries.len(), entries);
        }
        court::reserve_winner_service_vector(&mut register, &close, funded, slot, last, rate, cap, None, None, None).unwrap();
        assert_eq!(register.state.registered_winner_service_rate(funded, slot), Ok(Some(rate)));
    }
    let registered = replay(&state, &register, close);

    let intake = ctx(4, close.daa_score + 1, 4);
    let mut assign = TransitionBuilder::new(&registered, &params, false, false, false, false, &extras);
    let assigned_rate = assign.state.registered_winner_service_rate(funded, slots[0]).unwrap().unwrap();
    let rate_key = [CLAIM_SERVICE_RATE.as_slice(), won.as_byte_slice()].concat();
    assign.write_kernel_row_encoded_v1(TABLE, &rate_key, Some(&assigned_rate)).unwrap();
    let terms_key = [b"G14MSRV2".as_slice(), won.as_byte_slice()].concat();
    assign.write_kernel_row_encoded_v1(TABLE, &terms_key, Some(&(1u64, 1u64, 0u64))).unwrap();
    court::assign_winner_stock(&mut assign, intake.daa_score, class, funded, slots[0], won, first).unwrap();
    let due = [HARD_DUE.as_slice(), &first.to_be_bytes(), won.as_byte_slice()].concat();
    assign.write_kernel_row_encoded_v1(TABLE, &due, Some(&true)).unwrap();
    let clocks = Deadlines {
        accepted: intake.daa_score,
        notice_until: intake.daa_score + 1,
        hard_until: first,
        material_until: funded,
        liability_until: funded,
        evidence_bytes: 1,
        source_body_bytes: 1,
        max_position_tiles: 1,
    };
    let clock_key = [CLOCKS.as_slice(), won.as_byte_slice()].concat();
    assign.write_kernel_row_encoded_v1(TABLE, &clock_key, Some(&clocks)).unwrap();
    let assigned = replay(&registered, &assign, intake);
    assert!(assigned.registered_winner_service_rate(funded, slots[0]).is_err());
    assert!(assigned.check_winner_service_vector(first, last, rate, cap).is_err());
    assert!(assigned.check_winner_service_vector(first + 1, last, rate, cap).is_ok());
    assert_eq!(assigned.winner_work_material_totals(funded), Ok((17, 17)));

    let end = ctx(5, funded + 1, 5);
    let mut release = TransitionBuilder::new(&assigned, &params, false, false, false, false, &extras);
    court::release_elapsed_winner_buckets(&mut release, end.daa_score).unwrap();
    let released = replay(&assigned, &release, end);
    for slot in slots {
        assert_eq!(released.winner_work_material_bytes(slot), None);
    }
    assert_eq!(released.check_winner_service_vector(end.daa_score, u64::MAX, cap, cap), Ok(()));
    // The original still owns its accepted rate even after the service and unclaimed stock expire.
    assert_eq!(released.kernel_route.as_ref().unwrap().aux_row::<ServiceVector>(TABLE, &rate_key), Some(rate));
}

#[test]
fn original_only_court_view_keeps_historical_terms_unset() {
    use crate::config::params::palw_t12_shipped_params;
    use crate::palw_user_views_v1::{PalwCourtTargetV1, palw_court_state_json_v1};
    let claim = Hash64::from_bytes([1; 64]);
    let original = Hash64::from_bytes([2; 64]);
    let preset = palw_t12_shipped_params();
    let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &preset.palw_consensus_mode else {
        panic!("missing PALW state parameters");
    };
    let policy = crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(claim, original);
    let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(policy, None, Default::default());
    let key = [b"R".as_slice(), claim.as_byte_slice()].concat();
    route.aux.insert((212, key), borsh::to_vec(&(original, 700u64)).unwrap());
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    let doc = palw_court_state_json_v1(&state, &bundle.state, PalwCourtTargetV1::Claim(claim), &Default::default()).unwrap();
    assert_eq!(doc["winnerCourtContract"]["originalDeadlineExclusive"], 700);
    assert!(doc["winnerCourtContract"]["signedClock"].is_null());
    assert!(doc["winnerCourtContract"]["reservedServicePerDaa"].is_null());
    assert!(doc["winnerCourtContract"]["appliedClock"].is_null());
}
