use super::*;
use crate::palw_fast_final600::{PAYLOAD_EXPIRE_MS, cycle::PreparationPhasesV1};
use crate::palw_state_v2::{
    PalwBondStateV2, PalwBondStatusV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2,
    palw_operator_id_v2, revert_delta_v2,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64, daa: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: daa, blue_score: n, subsidy: 0 }
}
fn clock_bytes(block: Hash64, elapsed: u64) -> Vec<u8> {
    let slot = elapsed / crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
    borsh::to_vec(&(2u8, block, slot, elapsed, true)).unwrap()
}
pub(crate) fn finish(mut b: TransitionBuilder<'_>, p: PalwBlockContextV2, elapsed: u64) -> (PalwChainStateV2, PalwStateDeltaV2) {
    b.write_kernel_row(TABLE, super::super::exec_carrier::CURSOR.to_vec(), Some(clock_bytes(p.block, elapsed))).unwrap();
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: b.state.last_point, new: Some(p) });
    b.state.last_point = Some(p);
    let delta = PalwStateDeltaV2 { point: p, entries: b.entries };
    (b.state, delta)
}

/// Start at the already authenticated native admission boundary. This fixture
/// tests real ledger effects; it does not replace the eight-signature reader.
pub(crate) fn fixture() -> (PalwStateParamsV2, PalwChainStateV2, VerifiedLeaseAdmission, PalwTransitionExtrasV1) {
    fixture_with_profile(|_| {})
}
pub(crate) fn fixture_with_profile(update: impl FnOnce(&mut FastFinalProfileV1)) -> (PalwStateParamsV2, PalwChainStateV2, VerifiedLeaseAdmission, PalwTransitionExtrasV1) {
    fixture_with_profile_and_stock(update, None)
}

/// Set the test lease capacity before sealing and validating its admission.
/// Production VerifiedLeaseAdmission remains immutable outside its issuer.
pub(crate) fn fixture_with_retained_stock(capacity: Option<u64>) -> (PalwStateParamsV2, PalwChainStateV2, VerifiedLeaseAdmission, PalwTransitionExtrasV1) {
    fixture_with_profile_and_stock(|_| {}, capacity)
}

fn fixture_with_profile_and_stock(update: impl FnOnce(&mut FastFinalProfileV1), capacity: Option<u64>) -> (PalwStateParamsV2, PalwChainStateV2, VerifiedLeaseAdmission, PalwTransitionExtrasV1) {
    let p = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1 { private_common_admission: true, ..Default::default() };
    let mut state = PalwChainStateV2::genesis();
    state.last_point = Some(point(120, 120));
    state.kernel_route = Some(crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(70), h(71)),
        None,
        Default::default(),
    ));
    let seats = std::array::from_fn(|i| {
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint { transaction_id: h(200 + i as u64), index: 0 });
        let pubkey = vec![i as u8 + 1; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN];
        let owner = palw_operator_id_v2(&pubkey);
        state.bonds.insert(
            bond,
            PalwBondStateV2 {
                pubkey,
                operator_id: owner,
                collateral: 1_000_000,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 1,
                payout_payload: owner,
                capable_classes: BTreeSet::new(),
            },
        );
        (owner, bond)
    });
    let mut b = TransitionBuilder::new(&state, &p, false, false, false, false, &extras);
    super::super::bmr1::common_tb1::bind(&mut b, &point(120, 120), h(50), &seats, 200, 300, 100).unwrap();
    state = b.state;
    // The first carrier is the lease admission at elapsed zero. Its
    // parent must not already have occupied the same slot.
    let mut profile = FastFinalProfileV1 {
        network: h(1),
        activation_daa: 10,
        origin_ms: 1_700_000_000_000,
        capacity_commitment: h(2),
        carrier_policy: h(3),
        job_class: h(4),
        max_payload_bytes: 1_000_000,
        court: crate::palw_tb1::winner_capacity::fast_court::test_policy(),
        ..crate::palw_fast_final600::test_native_profile()
    };
    update(&mut profile);
    let mut lease = CycleLeaseV1 {
        version: 1,
        network: profile.network,
        profile: profile.id(),
        source_anchor: h(120),
        role_assignment: h(50),
        role_epoch: 2,
        first_sequence: 2,
        end_sequence_exclusive: 3,
        operational_keys: [h(21), h(22), h(23), h(24)],
        funding_intent: Hash64::default(),
        capacity_reservation: Hash64::default(),
        resources: Resources([100_000; 6]),
        per_seat_exposure_sompi: 100,
        phases: PreparationPhasesV1::CANDIDATE,
        original_service_until_exclusive_daa: 200,
        original_evidence_until_exclusive_daa: 300,
        coverage_until_ms: profile.cycle_start(2).unwrap() + PAYLOAD_EXPIRE_MS,
    };
    if let Some(capacity) = capacity { lease.resources.0[5] = capacity; }
    lease.seal_intents();
    let receipt = FastCycleLeaseReceipt {
        lease,
        profile,
        accepted_block: h(121),
        accepted_daa: 121,
        accepted_clock_ms: profile.origin_ms,
        seats,
        lot_indices: seats.map(|(_, bond)| state.bmr1_source(bond).unwrap().sequence + 1),
        released_seats: 0,
    };
    receipt.validate().unwrap();
    (p, state, VerifiedLeaseAdmission { expected_parent: h(120), receipt, available: Resources([1_000_000; 6]), max_live: 3 }, extras)
}

#[test]
fn native_cycle_lease_reserves_four_real_lots_once_and_ordinary_undo_restores_all_indexes() {
    let (p, parent, verified, extras) = fixture();
    let row = verified.receipt.clone();
    let id = row.id();
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    bind(&mut b, &point(121, 121), &verified).unwrap();
    let after_first = b.state.clone();
    assert!(bind(&mut b, &point(121, 121), &verified).is_err());
    assert_eq!(b.state.kernel_route, after_first.kernel_route);
    for (seat, &(owner, bond)) in row.seats.iter().enumerate() {
        let source = b.state.bmr1_source(bond).unwrap();
        let lot = b.state.bmr1_lot(bond, row.lot_indices[seat]).unwrap();
        assert_eq!((source.reserved, lot.remaining, lot.owner, lot.model), (200, 100, owner, id));
        assert!(lot.held);
        assert_eq!(b.state.tb1_holder_balance(bond).unwrap(), 200);
        assert!(
            b.state
                .fast_cycle_service_backed(id, seat, ConsensusTimeMs(row.profile.origin_ms), |p| (*p == bond.0).then_some(1_000_000))
                .unwrap()
        );
        assert!(!b.state.fast_cycle_service_backed(id, seat, ConsensusTimeMs(row.profile.origin_ms), |_| None).unwrap());
    }
    let (child, delta) = finish(b, point(121, 121), 0);
    validate_state(&child).unwrap();
    let replay = apply_delta_v2(&parent, &delta, &p).unwrap();
    assert_eq!(replay.state_root(), child.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &p).unwrap().state_root(), parent.state_root());
    let mut damaged = child.clone();
    damaged.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, due(&row.lease)));
    assert!(validate_state(&damaged).is_err());
    let mut changed = delta.clone();
    let entry = changed
        .entries
        .iter_mut()
        .find(|entry| {
            matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:k,..} if k==&key(LEASE,id))
        })
        .unwrap();
    let PalwDeltaEntryV2::KernelRouteRow { new, .. } = entry else { unreachable!() };
    let mut forgery = row.clone();
    forgery.accepted_clock_ms += 1;
    *new = Some(borsh::to_vec(&forgery).unwrap());
    assert!(apply_delta_v2(&parent, &changed, &p).is_err());
}

#[test]
fn native_cycle_release_requires_both_horizons_and_preserves_live_cycles_cases_and_old_principal() {
    let (p, parent, verified, extras) = fixture();
    let row = verified.receipt.clone();
    let id = row.id();
    let end = row.lease.coverage_until_ms - row.profile.origin_ms;
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    bind(&mut b, &point(121, 121), &verified).unwrap();
    let (held, _) = finish(b, point(121, 121), 0);
    let mut b = TransitionBuilder::new(&held, &p, false, false, false, false, &extras);
    sweep(&mut b, 299, end).unwrap();
    sweep(&mut b, 300, end - 1).unwrap();
    assert_eq!(b.state.fast_cycle_lease(id).unwrap().unwrap().released_seats, 0);
    pending_cycle(&mut b, id, 2, true).unwrap();
    evidence_case(&mut b, id, 0, h(901), ConsensusTimeMs(row.lease.coverage_until_ms - 1), true).unwrap();
    sweep(&mut b, 300, end).unwrap();
    assert_eq!(b.state.fast_cycle_lease(id).unwrap().unwrap().released_seats, 0);
    pending_cycle(&mut b, id, 2, false).unwrap();
    sweep(&mut b, 300, end).unwrap();
    assert_eq!(b.state.fast_cycle_lease(id).unwrap().unwrap().released_seats, 0b1110);
    for (seat, &(_, bond)) in row.seats.iter().enumerate() {
        assert_eq!(b.state.bmr1_source(bond).unwrap().reserved, if seat == 0 { 200 } else { 100 });
    }
    assert!(evidence_case(&mut b, id, 1, h(902), ConsensusTimeMs(row.lease.coverage_until_ms), true).is_err());
    evidence_case(&mut b, id, 0, h(901), ConsensusTimeMs(row.lease.coverage_until_ms), false).unwrap();
    sweep(&mut b, 300, end).unwrap();
    assert!(b.state.fast_cycle_lease(id).unwrap().unwrap().closed());
    assert!(b.state.fast_cycle_leases().unwrap().is_empty());
    for &(_, bond) in &row.seats {
        assert_eq!(b.state.bmr1_source(bond).unwrap().reserved, 100);
        assert_eq!(b.state.tb1_holder_balance(bond).unwrap(), 100);
        assert_eq!(b.state.bond(&bond).unwrap().collateral, 1_000_000);
    }
    let (closed, delta) = finish(b, point(301, 300), end);
    validate_state(&closed).unwrap();
    let replay = apply_delta_v2(&held, &delta, &p).unwrap();
    assert_eq!(replay.state_root(), closed.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &p).unwrap().state_root(), held.state_root());
    let mut early = closed.clone();
    early
        .kernel_route
        .as_mut()
        .unwrap()
        .aux
        .insert((TABLE, super::super::exec_carrier::CURSOR.to_vec()), clock_bytes(h(301), end - 1));
    assert!(validate_state(&early).is_err());
}

#[test]
fn cycle_intents_bind_exposure_and_resources_without_hash_self_reference() {
    let (_, _, verified, _) = fixture();
    let original = *verified.lease();
    let mut changed = original;
    changed.per_seat_exposure_sompi += 1;
    assert!(changed.validate(&verified.receipt.profile).is_err());
    changed.seal_intents();
    changed.validate(&verified.receipt.profile).unwrap();
    assert_ne!(changed.id(), original.id());
    assert_ne!(changed.funding_intent, original.funding_intent);
    assert_ne!(changed.capacity_reservation, original.capacity_reservation);
    let mut resources = original;
    resources.resources.0[5] += 1;
    resources.seal_intents();
    assert_ne!(resources.funding_intent, original.funding_intent);
    assert_ne!(resources.capacity_reservation, original.capacity_reservation);
    assert_eq!(borsh::to_vec(&resources).unwrap().len(), CycleLeaseV1::WIRE_BYTES);
}

#[test]
fn source_bound_lease_fold_requires_the_revalidated_current_parent() {
    let (p, parent, mut verified, extras) = fixture();
    // This fixture starts AFTER authenticated historical consent admission.
    // Only the signed source is older; the sealed proof names the current parent.
    verified.receipt.lease.source_anchor = h(119);
    verified.receipt.lease.seal_intents();
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    bind(&mut b, &point(121, 121), &verified).unwrap();
    let id = verified.receipt.id();
    assert_eq!(b.state.fast_cycle_lease(id).unwrap().unwrap().lease.source_anchor, h(119));
    let mut stale = verified.clone();
    stale.expected_parent = h(119);
    let mut rejected = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    assert!(bind(&mut rejected, &point(121, 121), &stale).is_err());
    assert!(rejected.entries.is_empty());
    assert_eq!(rejected.state.state_root(), parent.state_root());
}


#[test]
fn unsigned_preflight_counts_the_same_held_court_charge_as_the_fold() {
    use crate::palw_state_v2::{PalwClaimPhaseV2, PalwClaimSourceV2, PalwClaimStateV2, PalwCourtSessionStateV2, palw_bond_headroom_v1};
    use crate::config::params::ForkActivation;
    use crate::palw_bisect::{PalwBisectLadderV1, PalwBisectSpaceV1};
    use crate::palw_mode_v2::PalwConsensusMode;
    let (p, mut state, verified, _) = fixture();
    let p = p.with_rcore_plus_mirrors(Some(0), 1000, vec![]);
    let mut params = crate::config::params::palw_t12_release_v2_params();
    params.palw_audit_2026_09_23 = Some(ForkActivation::new(0));
    params.palw_offence_attribution = Some(ForkActivation::new(0));
    params.palw_held_context = Some(ForkActivation::new(0));
    let PalwConsensusMode::ConsensusV2(bundle) = &mut params.palw_consensus_mode else { unreachable!() };
    bundle.state = p.clone();
    let ladder_cap = crate::palw_court_v2::palw_refutation_leaf_cap_v2(&bundle.court, false);
    let challenger = verified.receipt.seats[0].1;
    let producer = verified.receipt.seats[1].1;
    let (class, claim, session) = (h(910), h(911), h(912));
    let before = unsigned_current_work_headroom(&params, &state, &challenger, 121).unwrap();
    // A rooted ledger fixture for the work-room predicate, not a substitute
    // for native claim admission or a proof that the challenge is correct.
    state.class_step_ladders.insert(class, 2);
    state.claims.insert(claim, PalwClaimStateV2 {
        source: PalwClaimSourceV2::Attempt, class_id: class, bond: producer, pwu: 1,
        accepted_daa: 100, rebound_daa: None, accepted_blue_score: 100, accepted_block: h(100),
        trace_root: h(913), output_root: h(914), execution_root: h(915), trace_chunk_count: 1,
        trace_retention_daa: 1000, reserved: 10, immature_contribution: 0, escrowed_reward: 200,
        work_leaves: 0, work_id: None, phase: PalwClaimPhaseV2::Provisional,
        rights_reserved: 0, job_identity: h(916), rcore: Default::default(),
    });
    state.court_sessions.insert(session, PalwCourtSessionStateV2 {
        claim, challenger_bond: challenger, opened_daa: 120, deadline_daa: 500,
        ladder: PalwBisectLadderV1::open(&h(913), &h(914), &h(915), &h(916),
            PalwBisectSpaceV1::StepLeaves, 2, 120, 130).unwrap(),
        dissection: None,
    });
    state.courts_by_challenger.insert((challenger, session));
    let extras = PalwTransitionExtrasV1 {
        audit_2026_09_23_active: true, settled_anchor_depth: params.palw_settled_anchor_depth,
        offence_attribution_active: true, held_context_ladder: Some(ladder_cap), ..Default::default()
    };
    let b = TransitionBuilder::new(&state, &p, false, false, false, false, &extras);
    let actual = unsigned_current_work_headroom(&params, &state, &challenger, 121).unwrap();
    assert_eq!(actual, b.gate_room(&challenger, 121, PalwRcoreGateV1::Work).unwrap());
    let public = palw_bond_headroom_v1(&state, &p, &challenger, 121, params.palw_settled_anchor_depth);
    assert_eq!(public - actual, 90, "the held charge is 100, but the court index alone counts 10");
    assert_eq!(before - actual, 100);
    // With the charge fence dormant the public count is the fold's answer.
    params.palw_offence_attribution = None;
    assert_eq!(unsigned_current_work_headroom(&params, &state, &challenger, 121).unwrap(), public);
    params.palw_offence_attribution = Some(ForkActivation::new(0));
    // Rewinding this court releases exactly its charge on the same selected state.
    state.courts_by_challenger.remove(&(challenger, session));
    state.court_sessions.remove(&session);
    assert_eq!(unsigned_current_work_headroom(&params, &state, &challenger, 121).unwrap(), before);
}

#[test]
fn independent_round_intake_and_consent_never_alias_legacy() {
    use crate::palw_fast_final600::cycle::CyclePlanV1;
    let (_, _, verified, _) = fixture();
    let profile = verified.receipt.profile;
    let old = *verified.lease();
    let mut lease = old;
    lease.version = CycleLeaseV1::INDEPENDENT;
    assert!(lease.validate(&profile).is_err());
    lease.seal_intents();
    lease.validate(&profile).unwrap();
    assert_ne!(lease.owner_domain(), old.owner_domain());
    assert_ne!(lease.worker_domain(), old.worker_domain());
    assert_ne!(lease.id(), old.id());
    let cut = lease.intake_cut(&profile, 2).unwrap();
    for (t, expected) in [(cut - 1, 2), (cut, 3), (cut + 1, 3)] {
        assert_eq!(CycleLeaseV1::intake_sequence(&profile, ConsensusTimeMs(t)), Ok(expected));
    }
    assert!(CycleLeaseV1::intake_sequence(&profile, ConsensusTimeMs(profile.origin_ms - 1)).is_err());
    assert!(CycleLeaseV1::intake_sequence(&profile, ConsensusTimeMs(u64::MAX)).is_err());
    let plan = CyclePlanV1::independent(&lease, 2).unwrap();
    let refs = plan.round_refs(&lease, &profile).unwrap();
    assert_ne!(refs[0].id(), refs[1].id());
    assert!(plan.round_refs(&old, &profile).is_err());
    assert!(CyclePlanV1 { source_anchor: h(999), ..plan }.round_refs(&lease, &profile).is_err());
    assert!(CyclePlanV1::independent(&lease, 3).is_err());
    let mut resident = CycleLeaseV1 { version: CycleLeaseV1::RESIDENT, ..lease };
    assert!(resident.validate(&profile).is_err());
    resident.seal_intents();
    resident.validate(&profile).unwrap();
    let resident_cut = resident.intake_cut(&profile, 2).unwrap();
    assert_eq!(cut + 30_000, resident_cut);
    for (t, expected) in [(cut, 2), (resident_cut - 1, 2), (resident_cut, 3), (resident_cut + 1, 3)] {
        for version in [resident.version, CycleLeaseV1::CERTIFIED_SUCCESSOR] {
            assert_eq!(CycleLeaseV1::intake_sequence_for(version, &profile, ConsensusTimeMs(t)), Ok(expected));
        }
    }
    assert!(CycleLeaseV1::intake_sequence_for(5, &profile, ConsensusTimeMs(cut)).is_err());
    assert_ne!(resident.id(), lease.id());
    assert_ne!(resident.capacity_reservation, lease.capacity_reservation);
    assert_ne!(resident.funding_intent, lease.funding_intent);
    assert!(resident.conflicts(&lease));
    assert!(plan.round_refs(&resident, &profile).is_err());
    let v3 = CyclePlanV1::independent(&resident, 2).unwrap();
    assert!(v3.round_refs(&lease, &profile).is_err());
    let pair = v3.round_refs(&resident, &profile).unwrap();
    assert_ne!(pair[0].id(), pair[1].id());
    assert_ne!(pair[0].id(), refs[0].id());
    assert_ne!(pair[1].id(), refs[1].id());
    let other = CycleLeaseV1 { role_assignment: h(999), ..old };
    assert!(!old.conflicts(&other));
    assert!(lease.conflicts(&other) && other.conflicts(&lease));
    assert!(!lease.conflicts(&CycleLeaseV1 { first_sequence: 3, end_sequence_exclusive: 4, ..other }));
}

#[test]
fn independent_round_prepares_without_jobs_skips_missed_cycles_and_reverts() {
    use super::super::fast_vss;
    use crate::palw_fast_final600::EXECUTION_CYCLE_MS;
    let (p, parent, mut verified, extras) = fixture();
    let profile = verified.receipt.profile;
    let lease = &mut verified.receipt.lease;
    lease.version = CycleLeaseV1::INDEPENDENT;
    lease.first_sequence = 999_999;
    lease.end_sequence_exclusive = 1_000_001;
    lease.coverage_until_ms = profile.cycle_start(1_000_000).unwrap() + PAYLOAD_EXPIRE_MS;
    lease.resources.0[5] = 4_000_000;
    verified.available.0[5] = 5_000_000;
    lease.seal_intents();
    let id = lease.id();
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    bind(&mut b, &point(121, 121), &verified).unwrap();
    let (prior, _) = finish(b, point(121, 121), 0);
    let mut b = TransitionBuilder::new(&prior, &p, false, false, false, false, &extras);
    let elapsed = 999_998 * EXECUTION_CYCLE_MS + 10;
    fast_vss::advance(&mut b, &point(122, 122), elapsed).unwrap();
    let (after, delta) = finish(b, point(122, 122), elapsed);
    assert!(after.fast_cycle_queue(id, 1_000_000).unwrap().is_none());
    assert!(after.fast_vss_plan(id, 999_999).unwrap().is_none());
    let (plan, refs) = after.fast_vss_plan(id, 1_000_000).unwrap().unwrap();
    assert_eq!(plan.cycle_sequence, 1_000_000);
    assert_eq!(after.fast_vss_active().unwrap().len(), 1);
    for round in refs { assert!(after.fast_vss_freeze(round.id()).unwrap().is_none()); }
    assert!(!after.fast_job_window(&verified.receipt, 1_000_000,
        ConsensusTimeMs(profile.cycle_start(1_000_000).unwrap() - 100_000), 123, 123).unwrap());
    assert!(retained_stock(&after, id).unwrap() > retained_stock(&prior, id).unwrap());
    let held = fast_vss::prepared_stock(&after, id).unwrap();
    assert!(held > 0);
    assert_eq!(available_retained_stock(&after, id).unwrap() + held + retained_stock(&after, id).unwrap(),
        verified.receipt.lease.resources.0[5]);
    fast_vss::validate_restored_state(&after).unwrap();
    let replay = apply_delta_v2(&prior, &delta, &p).unwrap();
    assert_eq!(replay.state_root(), after.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &p).unwrap().state_root(), prior.state_root());
}


/// Only the common ROLE registration and owner-authorized lots are seeded.
/// Round initialization, phase clocks, signed Ready rows and joint closing
/// are exercised by the native transition code in fast_vss.
pub(crate) fn independent_fixture(keys: [[u8; 2592]; 4]) ->
    (PalwStateParamsV2, PalwChainStateV2, Hash64, PalwTransitionExtrasV1) {
    lease_fixture(keys, CycleLeaseV1::INDEPENDENT)
}

pub(crate) fn lease_fixture(keys: [[u8; 2592]; 4], version: u16) ->
    (PalwStateParamsV2, PalwChainStateV2, Hash64, PalwTransitionExtrasV1) {
    lease_fixture_with_profile(keys, version, |_| {})
}

pub(crate) fn lease_fixture_with_profile(keys: [[u8; 2592]; 4], version: u16, update: impl FnOnce(&mut FastFinalProfileV1)) ->
    (PalwStateParamsV2, PalwChainStateV2, Hash64, PalwTransitionExtrasV1) {
    lease_fixture_with_epoch(keys, version, 2, update)
}

pub(crate) fn lease_fixture_with_epoch(keys: [[u8; 2592]; 4], version: u16, epoch: u64, update: impl FnOnce(&mut FastFinalProfileV1)) ->
    (PalwStateParamsV2, PalwChainStateV2, Hash64, PalwTransitionExtrasV1) {
    let (p, mut parent, mut verified, extras) = fixture_with_profile(update);
    let profile = verified.receipt.profile;
    let lease = &mut verified.receipt.lease;
    lease.version = version;
    lease.role_epoch = epoch;
    lease.first_sequence = 102;
    lease.end_sequence_exclusive = 104;
    lease.coverage_until_ms = profile.cycle_start(103).unwrap() + PAYLOAD_EXPIRE_MS;
    lease.resources.0[5] = 4_000_000;
    verified.available.0[5] = 5_000_000;
    for (i, key) in keys.iter().enumerate() {
        let seat = i as u8;
        let (operator, bond) = verified.receipt.seats[i];
        let binding = crate::palw_tb1::common_keys::CommonDutyKeyBinding {
            network: lease.network, assignment: lease.role_assignment, operator, bond, seat,
            signing_key: *key, channels: [h(51 + i as u64), h(61 + i as u64), h(71 + i as u64)],
        };
        lease.operational_keys[i] = crate::palw_fast_final600::permit::owner_key_commitment(key);
        let k = super::super::qf1_terminal_court::common_keys_row(lease.role_assignment, seat);
        parent.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), borsh::to_vec(&binding).unwrap());
    }
    lease.seal_intents();
    let id = lease.id();
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    bind(&mut b, &point(121, 121), &verified).unwrap();
    let state = finish(b, point(121, 121), 0).0;
    (p, state, id, extras)
}

#[test]
fn restored_resident_preparation_must_reach_its_own_terminal_before_lease_release() {
    use crate::palw_fast_final600::EXECUTION_CYCLE_MS;
    use crate::palw_state_v2::fast_vss;
    let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
    let (p, parent, id, extras) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
    let duty = parent.fast_cycle_lease(id).unwrap().unwrap();
    let elapsed = 100 * EXECUTION_CYCLE_MS + 10;
    let end = duty.lease.coverage_until_ms - duty.profile.origin_ms;
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    fast_vss::advance(&mut b, &point(122, 122), elapsed).unwrap();
    let (mut held, _) = finish(b, point(122, 122), elapsed);
    let encoded = borsh::to_vec(&held.kernel_route.as_ref().unwrap().aux).unwrap();
    held.kernel_route.as_mut().unwrap().aux = borsh::from_slice(&encoded).unwrap();
    fast_vss::validate_restored_state(&held).unwrap();
    validate_state(&held).unwrap();
    let cycle = held.fast_vss_active().unwrap().pop().unwrap();
    assert_eq!(cycle.plan.lease, id);
    assert!(cycle.outcome.is_none());
    let mut b = TransitionBuilder::new(&held, &p, false, false, false, false, &extras);
    sweep(&mut b, 300, end).unwrap();
    assert_eq!(b.state.fast_cycle_lease(id).unwrap().unwrap().released_seats, 0);
    // Cross the original cuts on the next selected block with no Ready
    // messages. The ordinary VSS owner, not the clock alone, records failure.
    fast_vss::advance(&mut b, &point(300, 300), end).unwrap();
    sweep(&mut b, 300, end).unwrap();
    let (after, delta) = finish(b, point(300, 300), end);
    let replay = apply_delta_v2(&held, &delta, &p).unwrap();
    assert_eq!(replay.state_root(), after.state_root());
    assert!(replay.fast_cycle_lease(id).unwrap().unwrap().closed());
    let terminal = replay.fast_vss_cycle(cycle.id()).unwrap().unwrap();
    assert!(terminal.outcome.is_some() && terminal.ready().is_none() && terminal.reclaimed_at.is_some());
    let prior = revert_delta_v2(&replay, &delta, &p).unwrap();
    assert_eq!(prior.state_root(), held.state_root());
    assert_eq!(prior.fast_vss_active().unwrap(), vec![cycle]);
}

pub(crate) mod independent_admission;

// This fixture starts after lease admission. No handover receipt is
// installed. Preparation has its own reservation and never opens intake.
#[test]
fn certified_lease_prepares_before_activation_without_creating_a_job_or_releasing_its_hold() {
    use crate::palw_fast_final600::EXECUTION_CYCLE_MS;
    use crate::palw_state_v2::fast_vss;
    let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
    let (p, parent, id, extras) = lease_fixture(keys, CycleLeaseV1::CERTIFIED_SUCCESSOR);
    let duty = parent.fast_cycle_lease(id).unwrap().unwrap();
    assert!(!parent.fast_job_authority_active(&duty.lease).unwrap());
    let elapsed = 100 * EXECUTION_CYCLE_MS + 10;
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    fast_vss::advance(&mut b, &point(122, 122), elapsed).unwrap();
    let (prepared, delta) = finish(b, point(122, 122), elapsed);
    let sequence = duty.lease.first_sequence;
    let (plan, rounds) = prepared.fast_vss_plan(id, sequence).unwrap().unwrap();
    assert_eq!(plan.source_anchor, duty.lease.source_anchor);
    assert_ne!(rounds[0].id(), rounds[1].id());
    assert!(prepared.fast_cycle_collected_offers(id, sequence).unwrap().is_empty());
    assert!(prepared.fast_cycle_queue(id, sequence).unwrap().is_none());
    assert!(!prepared.fast_job_authority_active(&duty.lease).unwrap());
    assert!(fast_vss::prepared_stock(&prepared, id).unwrap() > 0);
    let replay = apply_delta_v2(&parent, &delta, &p).unwrap();
    assert_eq!(replay.state_root(), prepared.state_root());
    assert_eq!(revert_delta_v2(&replay, &delta, &p).unwrap().state_root(), parent.state_root());
    let mut b = TransitionBuilder::new(&prepared, &p, false, false, false, false, &extras);
    let end = duty.lease.coverage_until_ms - duty.profile.origin_ms;
    sweep(&mut b, 300, end).unwrap();
    assert_eq!(b.state.fast_cycle_lease(id).unwrap().unwrap().released_seats, 0);
    fast_vss::advance(&mut b, &point(300, 300), end).unwrap();
    sweep(&mut b, 300, end).unwrap();
    assert!(b.state.fast_cycle_lease(id).unwrap().unwrap().closed());
}
