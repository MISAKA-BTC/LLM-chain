//! Never use T12 private keys. Check financial headroom with the original
//! genesis identities separately from an entirely test-owned signing set.
use super::super::{
    enrollment::Opening,
    tests::{params, public_rows, signed_test_material},
};
use super::*;
use crate::palw_state_v2::{
    PalwBondKeyV2, PalwBondStateV2, PalwBondStatusV2, PalwConsensusObjectV2, apply_delta_v2, fast_cycle::tests::finish,
    palw_operator_id_v2, revert_delta_v2,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn blocks() -> (PalwBlockContextV2, PalwBlockContextV2) {
    let point = |n: u64| PalwBlockContextV2 { block: h(1000 + n), daa_score: 40000 + n, blue_score: 150000 + n, subsidy: 0 };
    (point(4), point(5))
}
fn bond(pubkey: Vec<u8>, operator_id: Hash64, collateral: u64) -> PalwBondStateV2 {
    PalwBondStateV2 {
        pubkey,
        operator_id,
        collateral,
        slashed: 0,
        status: PalwBondStatusV2::Active,
        registered_daa: 1,
        payout_payload: operator_id,
        capable_classes: Default::default(),
    }
}

fn add_genesis_owners(params: &Params, state: &mut PalwChainStateV2, draft: &Draft) -> std::collections::BTreeMap<PalwBondKeyV2, u64> {
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let mut inputs = std::collections::BTreeMap::new();
    for seat in &draft.terms.seats {
        let (pubkey, collateral, payout) = bundle
            .genesis_objects
            .iter()
            .find_map(|obj| {
                if let PalwConsensusObjectV2::BondRegistered { bond, pubkey, collateral, payout_payload, .. } = obj {
                    if *bond == seat.bond {
                        return Some((pubkey.clone(), *collateral, *payout_payload));
                    }
                }
                None
            })
            .expect("original T12 owner registration");
        let mut row = bond(pubkey, seat.operator, collateral);
        row.payout_payload = payout;
        state.bonds.insert(seat.bond, row);
        inputs.insert(seat.bond, collateral);
    }
    inputs
}

#[test]
fn genesis_owners_can_review_capacity_but_test_keys_cannot_consent_for_them() {
    let params = params();
    let (parent, at) = blocks();
    let mut state = public_rows();
    state.last_point = Some(parent);
    let incident = selected(&params, &state).unwrap().unwrap();
    let (draft, _, proofs) = signed_test_material(&incident);
    let inputs = add_genesis_owners(&params, &mut state, &draft);
    let extras = PalwTransitionExtrasV1 {
        common_role_release_v2: params.palw_common_role_release_v2_active_at(at.daa_score),
        ..Default::default()
    };
    let root = state.state_root();
    let read = |out: &TransactionOutpoint| inputs.get(&PalwBondKeyV2(*out)).copied();
    let trial = prepare(&params, &state, &at, &extras, &incident, draft.rules, &draft, read).unwrap();
    assert_eq!(trial.result.held_after, [100_000_000; 4]);
    assert_eq!(trial.result.eligible_candidates, 4);
    assert!(trial.apply(std::array::from_fn(|i| proofs[i].as_slice()), None).is_err());
    for missing in &draft.terms.seats {
        assert!(
            prepare(&params, &state, &at, &extras, &incident, draft.rules, &draft, |out| {
                let amount = read(out)?;
                if out == &missing.bond.0 { amount.checked_sub(1) } else { Some(amount) }
            })
            .is_err()
        );
    }
    assert_eq!(state.state_root(), root);
}

#[test]
fn consent_lots_reservation_and_start_commit_or_rollback_together() {
    let params = params();
    let (parent, at) = blocks();
    let mut state = public_rows();
    state.last_point = Some(parent);
    let mut synthetic = selected(&params, &state).unwrap().unwrap();
    // Use a different incident, owners, operators and outpoints. This
    // exercises the post-recognition layer only, never the public trigger.
    synthetic.id = h(890);
    synthetic.authority = h(891);
    let amount = 10_000_000_000_000u64;
    for (i, seat) in synthetic.initial.seats.iter_mut().enumerate() {
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([i as u8 + 1; 32]);
        let pk = key.verification_key.as_slice().to_vec();
        seat.operator = palw_operator_id_v2(&pk);
        seat.bond = PalwBondKeyV2(TransactionOutpoint::new(h(400 + i as u64), 0));
        state.bonds.insert(seat.bond, bond(pk, seat.operator, amount));
    }
    synthetic.initial.plan.roster = CommonRecovery::roster(&synthetic.initial.seats);
    let (draft, _, proofs) = signed_test_material(&synthetic);
    let id = draft.id().unwrap();
    let extras = PalwTransitionExtrasV1 {
        common_role_release_v2: params.palw_common_role_release_v2_active_at(at.daa_score),
        ..Default::default()
    };
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let policy = &bundle.state;
    let seats = draft.terms.seats.map(|seat| (seat.operator, seat.bond));
    let read = |out: &TransactionOutpoint| seats.iter().any(|s| &s.1.0 == out).then_some(amount);
    let packets = std::array::from_fn(|i| proofs[i].as_slice());
    let opening = Opening {
        parent: parent.block,
        points: std::array::from_fn(|i| (h(1001 + i as u64), 150001 + i as u64)),
        tx: h(970),
        full: h(971),
    };
    assert!(review_inner(&params, &state, &at, &extras, draft.rules, &draft, packets, Some(opening), read).is_err());
    // Retain an older duty across this term. The new one needs fresh room.
    let mut before = TransitionBuilder::new(&state, policy, false, false, false, false, &extras);
    common_tb1::bind(&mut before, &parent, h(902), &seats, 40018, 40048, 100_000_000).unwrap();
    let state = before.state;
    super::super::enrollment::fold::test_funded(&params, &state, &at, &extras, &synthetic, &draft, packets, read);
    let root = state.state_root();
    let attempt = || prepare(&params, &state, &at, &extras, &synthetic, draft.rules, &draft, read);
    let mut missing = packets;
    missing[3] = &[];
    assert!(attempt().unwrap().apply(missing, Some(opening)).is_err());
    let wrong = Opening { parent: h(900), ..opening };
    assert!(attempt().unwrap().apply(packets, Some(wrong)).is_err());
    assert_eq!(root, state.state_root());
    assert!(state.tb1_common_service_duty(id).unwrap().is_none());
    assert!(state.tb1_stage_reservation(id).unwrap().is_none());
    let trial = attempt().unwrap();
    assert_eq!(trial.result.already_held, [100_000_000; 4]);
    assert_eq!(trial.result.held_after, [200_000_000; 4]);
    let reservation = trial.result.reservation;
    let (review, builder) = trial.apply(packets, Some(opening)).unwrap();
    let service = review.service.unwrap();
    assert_eq!(service.assignment, id);
    assert!(!service.exec_ready);
    let (after, delta) = finish(builder, at, 15);
    let replay = apply_delta_v2(&state, &delta, policy).unwrap();
    assert_eq!(after.state_root(), replay.state_root());
    assert_eq!(replay.tb1_stage_reservation(id).unwrap().unwrap().id(), reservation);
    assert_eq!(replay.tb1_cohort_authority(id).unwrap(), Some(service.authority));
    for i in 0..4 {
        assert!(replay.tb1_mining_duty_backed(id, i, at.daa_score, read).unwrap());
        assert!(replay.tb1_mining_duty_backed(h(902), i, at.daa_score, read).unwrap());
    }
    let back = revert_delta_v2(&replay, &delta, policy).unwrap();
    assert_eq!(back.state_root(), root);
    assert!(back.tb1_cohort_authority(id).unwrap().is_none());
    assert_eq!(apply_delta_v2(&back, &delta, policy).unwrap().state_root(), after.state_root());
}

fn preview_test(data: &[u8]) {
    use super::super::{
        EnrollmentFence, Parts, PublicSeat,
        consent::{SeatReview, public_roster},
    };
    let prior = params();
    let mut state = public_rows();
    let incident = selected(&prior, &state).unwrap().unwrap();
    let mut keys = public_roster(data).unwrap();
    assert!(public_roster(&data[1..]).is_err());
    // Deliberately synthetic calendar, no public activation point.
    let old = Draft::derive(
        &incident,
        super::super::EnrollmentFence::rule_id(),
        40000,
        40000,
        150000,
        anchor(),
        keys.each_ref().map(|k| k.commitment),
    )
    .unwrap();
    let preview = |s: &PalwChainStateV2, k: &[PublicSeat<'_>; 4]| Draft::preview(&prior, s, 40000, 40000, 150000, k);
    assert!(preview(&state, &keys).is_err());
    add_genesis_owners(&prior, &mut state, &old);
    let root = state.state_root();
    let checked = preview(&state, &keys).unwrap();
    let id = checked.id().unwrap();
    assert_eq!(id, old.id().unwrap());
    assert_eq!(Parts::from_parent(&state, &incident, &checked, id).unwrap().received(), [false; 4]);
    let configured = EnrollmentFence::candidate(&prior, &state, 40000, id, &borsh::to_vec(&checked).unwrap()).unwrap();
    let (parent, at) = blocks();
    let mut live = state.clone();
    let open = |p: &Params, s: &PalwChainStateV2, pt: &PalwBlockContextV2, c, seat| SeatReview::open(p, s, pt, c, seat, data).is_ok();
    assert!(!open(&configured, &live, &at, id, 0));
    live.last_point = Some(parent);
    assert!(!open(&prior, &live, &at, id, 0));
    assert!(!open(&configured, &live, &at, h(42), 0));
    assert!(!open(&configured, &live, &at, id, 4));
    assert!(!open(&configured, &live, &parent, id, 0));
    assert!(!open(&configured, &live, &PalwBlockContextV2 { daa_score: 40016, ..at }, id, 0));
    for i in 0..4 {
        let r = SeatReview::open(&configured, &live, &at, id, i, data).unwrap();
        assert_eq!(r.incident(), incident.id());
        assert_eq!(r.owner(), live.bond(&checked.terms.seats[i as usize].bond).unwrap().pubkey.as_slice());
        assert!(r.check_possessions(&[]).is_err());
        assert!(r.complete(&[], &[]).is_err());
    }
    let mut swapped = state.clone();
    let other = swapped.bonds.get(&checked.terms.seats[1].bond).unwrap().pubkey.clone();
    let own = swapped.bonds.get(&checked.terms.seats[0].bond).unwrap().pubkey.clone();
    swapped.bonds.get_mut(&checked.terms.seats[0].bond).unwrap().pubkey = other;
    swapped.bonds.get_mut(&checked.terms.seats[1].bond).unwrap().pubkey = own;
    assert!(preview(&swapped, &keys).is_err());
    keys.swap(1, 3);
    assert!(preview(&state, &keys).is_err());
    keys.swap(1, 3);
    keys[0].channels.swap(0, 1);
    assert!(preview(&state, &keys).is_err());
    keys[0].channels.swap(0, 1);
    keys[3].signing = keys[0].signing;
    assert!(preview(&state, &keys).is_err());
    assert_eq!(root, state.state_root());
}

#[test]
fn review_unsigned_seats_against_original_bonds() {
    use crate::palw_tb1::common_keys::{CommonDutyKeyBinding, channel_commitment};
    let incident = selected(&params(), &public_rows()).unwrap().unwrap();
    let mut data = Vec::new();
    for (i, seat) in incident.original_owners().iter().enumerate() {
        let pk = |j: usize| -> [u8; 2592] {
            libcrux_ml_dsa::ml_dsa_87::generate_key_pair([(i * 4 + j + 1) as u8; 32]).verification_key.as_slice().try_into().unwrap()
        };
        let b = CommonDutyKeyBinding {
            network: incident.network,
            assignment: Hash64::default(),
            seat: i as u8,
            bond: seat.bond,
            operator: seat.operator,
            signing_key: pk(0),
            channels: std::array::from_fn(|j| channel_commitment(&pk(1 + j))),
        };
        data.extend_from_slice(b.successor_key_commitment().as_byte_slice());
        for j in 0..4 {
            data.extend_from_slice(&pk(j));
        }
    }
    preview_test(&data);
}

#[test]
#[ignore = "offline operator review with four public key sets, no private keys"]
fn review_external_unsigned_seats() {
    let path = std::env::var_os("T12_PUBLIC_SEAT_FIXTURE").unwrap();
    let file = std::fs::File::open(path).unwrap();
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, 41729), &mut data).unwrap();
    preview_test(&data);
}

#[test]
fn pinned_scope_recognizes_original_bond_owner_and_only_the_new_keys() {
    use super::super::EnrollmentFence;
    use crate::{mldsa87_primitives::mldsa87_key_id, palw_tb1::common_keys::CommonDutyKeyBinding};
    let prior = params();
    let mut state = public_rows();
    let incident = selected(&prior, &state).unwrap().unwrap();
    let (draft, _, packets) = signed_test_material(&incident);
    add_genesis_owners(&prior, &mut state, &draft);
    let id = draft.id().unwrap();
    let params = EnrollmentFence::candidate(&prior, &state, draft.fence, id, &borsh::to_vec(&draft).unwrap()).unwrap();
    let fence = params.palw_t12_enrollment.as_ref().unwrap();
    assert!(fence.holder_scope(&prior, Hash64::default(), None).is_err());
    assert!(fence.holder_scope(&params, Hash64::default(), None).unwrap().is_none());
    for (i, packet) in packets.iter().enumerate() {
        let row: CommonDutyKeyBinding = borsh::from_slice(&packet[..BODY_LEN]).unwrap();
        let owner = mldsa87_key_id(&state.bond(&row.bond).unwrap().pubkey);
        let keys = Some((&row.signing_key, row.channels));
        assert!(fence.holder_scope(&params, Hash64::default(), keys).is_err());
        let scope = fence.holder_scope(&params, owner, keys).unwrap().unwrap();
        assert_eq!(scope.seat as usize, i);
        assert_eq!(scope.assignment, id);
        assert_eq!((scope.service_from, scope.service_until, scope.evidence_until), (40016, 40316, 40460));
        assert!(scope.matches_worker(&row.signing_key, row.channels));
        let mut channels = row.channels;
        channels.swap(0, 1);
        assert!(!scope.matches_worker(&row.signing_key, channels));
        let other: CommonDutyKeyBinding = borsh::from_slice(&packets[(i + 1) % 4][..BODY_LEN]).unwrap();
        assert!(!scope.matches_worker(&other.signing_key, other.channels));
    }
}
