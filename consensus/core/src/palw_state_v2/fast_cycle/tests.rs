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
    borsh::to_vec(&(2u8, block, 0u64, elapsed, true)).unwrap()
}
fn finish(mut b: TransitionBuilder<'_>, p: PalwBlockContextV2, elapsed: u64) -> (PalwChainStateV2, PalwStateDeltaV2) {
    b.write_kernel_row(TABLE, super::super::exec_carrier::CURSOR.to_vec(), Some(clock_bytes(p.block, elapsed))).unwrap();
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: b.state.last_point, new: Some(p) });
    b.state.last_point = Some(p);
    let delta = PalwStateDeltaV2 { point: p, entries: b.entries };
    (b.state, delta)
}

/// Start at the already authenticated native admission boundary. This fixture
/// tests real ledger effects; it does not replace the eight-signature reader.
pub(crate) fn fixture() -> (PalwStateParamsV2, PalwChainStateV2, VerifiedLeaseAdmission, PalwTransitionExtrasV1) {
    fixture_with_profile(|_|{})
}
pub(crate) fn fixture_with_profile(update:impl FnOnce(&mut FastFinalProfileV1)) -> (PalwStateParamsV2, PalwChainStateV2, VerifiedLeaseAdmission, PalwTransitionExtrasV1) {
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
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, super::super::exec_carrier::CURSOR.to_vec()), clock_bytes(h(120), 0));
    let mut profile = FastFinalProfileV1 {
        network: h(1),
        activation_daa: 10,
        origin_ms: 1_700_000_000_000,
        capacity_commitment: h(2),
        carrier_policy: h(3),
        job_class: h(4),
        max_payload_bytes: 1_000_000,
        court: crate::palw_tb1::winner_capacity::fast_court::test_policy(),
        economics: None,
        meter: None,
        retarget: None,
        max_jobs_per_cycle: 1,
        review: None,
        operators: None,
        publication: None,
        public_supply: None,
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
    (p, state, VerifiedLeaseAdmission { receipt, available: Resources([1_000_000; 6]), max_live: 3 }, extras)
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
