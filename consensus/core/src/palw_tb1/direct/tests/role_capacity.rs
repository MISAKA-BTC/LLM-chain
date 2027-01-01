//! Start at the authenticated ROLE publication boundary. The native
//! verifier owns signature, ancestor batch and seed verification. Exercise
//! the actual assignment fold, retained locks, cursor and capacity readers.
use super::*;
use super::super::super::{COMMON_ROLE_FREEZE, position, public_key};
use crate::palw_tb1::{
    carriage::Rules,
    common_role::{CommonRoleAssignment, CommonRoleFreeze, handover::{ScheduleOpening, generation}, intent},
    release_batch_carrier::{COMMON_BATCH_TAG, direct_role_batch_turn, source_windows_permit},
    short_freeze,
    split_windows::Service,
    stage_capacity::{SelectedPositionBounds, SelectedRangeReader, existing_duties_fit, future_mass_peak},
    vss_public::successor_ready::common_round_ref,
};

fn put<T: borsh::BorshSerialize>(state: &mut PalwChainStateV2, key: Vec<u8>, value: &T) {
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), borsh::to_vec(value).unwrap());
}

// Only the source calendar is under test here. Signature verification is
// independent and a framed message never authorizes release or a payment.
fn source_batch(round: Hash64) -> crate::tx::Transaction {
    use crate::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
    let mut payload = COMMON_BATCH_TAG.to_vec();
    payload.extend_from_slice(&3u32.to_be_bytes());
    for seat in 0..3u32 {
        let mut message = 64u32.to_be_bytes().to_vec();
        message.extend_from_slice(round.as_byte_slice());
        message.extend_from_slice(&[0; 128]);
        message.extend_from_slice(&seat.to_be_bytes());
        message.extend_from_slice(&3u32.to_be_bytes());
        for dealer in 0..3u32 {
            message.extend_from_slice(&dealer.to_be_bytes());
            message.extend_from_slice(&[0; 66]);
        }
        payload.extend_from_slice(&(message.len() as u32).to_be_bytes());
        payload.extend_from_slice(&message);
        payload.extend_from_slice(&[0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN]);
    }
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

fn source_permits(state: &PalwChainStateV2, round: Hash64, blue: u64, daa: u64) -> bool {
    source_windows_permit(&crate::config::params::DEVNET_PARAMS, state, &[source_batch(round)], blue, daa, |_, _, _, _, _| unreachable!()).unwrap()
}

#[test]
fn w12_role_batch_retired_only_after_selected_result_child_and_restored_on_undo() {
    let terms = CommonRoleTerms {
        next_suite: h(21), next_schedule: h(6001), service_from_daa: 200, service_until_exclusive: 300,
        evidence_until_exclusive: 400, exposure_sompi: 100, max_candidates: 4,
    };
    let f = Fixture::with_role_policy(terms.policy_root());
    let s = &f.start;
    let mut state = f.genesis.clone();
    for row in &f.registrations {
        let seat = direct(state.last_point().unwrap().block, Action::Seat(Box::new(row.clone())));
        state = transition(&f.params, &state, point(row.blue), seat).unwrap().0;
    }
    state = transition(&f.params, &state, point(s.blue), f.start_update()).unwrap().0;
    let round = common_round_ref(s.assignment, RecoveryPurpose::Role);
    let mut candidates = s.seats.to_vec();
    candidates.sort_by_key(|seat| seat.operator);
    let freeze = CommonRoleFreeze {
        block: h(170), parent: h(169), round, ready_cut: h(144), qual_root: h(2001), qualified_dealer_mask: 15,
        terms, candidates,
    };
    let roster: Vec<_> = freeze.candidates.iter().enumerate().map(|(i, seat)| {
        let keys: [Hash64; 4] = std::array::from_fn(|k| h(7000 + (4 * i + k) as u64));
        (*seat, keys, false)
    }).collect();
    put(&mut state, public_key(intent::ROSTER, round), &roster);
    put(&mut state, public_key(COMMON_ROLE_FREEZE, round), &freeze);
    put(&mut state, public_key(short_freeze::TAG, round), &[h(174), freeze.block, freeze.id()]);
    let rules = Rules {
        version: 2, origin_ms: 10_000, interval_ms: 1_000, slot_limit: 48_000, order: [2, 0, 1, 3],
        max_faults: 1, quorum: 3, max_skew_ms: 10, signature_ms: 35, propagation_ms: 50, verification_ms: 20,
    };
    let at = |blue| PalwBlockContextV2 { daa_score: 180, ..point(blue) };
    state.last_point = Some(at(175));
    put(&mut state, position::KEY.to_vec(), &(s.genesis, rules.id(), h(174), h(175), 12u64));
    let load = |ledger: &PalwChainStateV2| {
        SelectedRangeReader::new(ledger)?.upper_at(SelectedPositionBounds {
            blue_min: 178, blue_max: 178, daa_min: 180, daa_max: 180,
        })
    };
    assert_eq!(load(&state).unwrap(), [5; 6]);
    assert!(source_permits(&state, round, 176, 180));
    assert!(!source_permits(&state, round, 176, 190));
    let result = CommonRoleAssignment { block: h(176), parent: h(175), round, freeze: freeze.id(), seats: s.seats };
    // A capacity refusal is recorded too. It does not reopen the election.
    let opening = ScheduleOpening { rounds: s.plan.rounds.clone(), blue_stride: 0, daa_stride: 100 };
    let raw = borsh::to_vec(&(result.block, s.assignment, freeze.terms.next_schedule, 7u8, opening)).unwrap();
    let decision: generation::Decision = borsh::from_slice(&raw).unwrap();
    let update = Qf1TerminalUpdate::CommonRoleAssignment(Box::new(result), Some(Box::new(decision)));
    let extras = PalwTransitionExtrasV1 {
        private_common_admission: true, testnet_common_tb1: true, tb1_edge_genesis: Some(s.genesis),
        tb1_edge_rules: Some(rules), ..Default::default()
    };
    let step = |parent: &PalwChainStateV2, blue, update| {
        let mut builder = TransitionBuilder::new(parent, &f.params, false, false, false, false, &extras);
        if let Some(update) = update {
            fold_terminal_court(&mut builder, Some(parent.last_point().unwrap().block), &at(blue), update).unwrap();
            assert_eq!(load(&builder.state).unwrap(), [5; 6]);
        }
        position::advance(&mut builder, parent, &at(blue)).unwrap();
        finish(builder, at(blue), (blue - 120) * 1_000)
    };
    let (elected, election_delta) = step(&state, 176, Some(update));
    assert_eq!(load(&elected).unwrap(), [5; 6]);
    let (child, child_delta) = step(&elected, 177, None);
    // The fixture has one unit per axis on every slice, including stock.
    // Keep all original stock and the entire phase-seven authorization.
    assert_eq!(load(&child).unwrap(), [4, 4, 4, 4, 4, 5]);
    assert_eq!(future_mass_peak(&child, 178, 180, None).unwrap(), [4, 4]);
    let room = Resources([4, 4, 4, 4, 4, 5]);
    assert!(existing_duties_fit(&child, room).unwrap());
    assert!(!existing_duties_fit(&elected, room).unwrap());
    assert_eq!(child.tb1_stage_reservation(s.assignment).unwrap().unwrap().id(), s.reservations);
    assert!(child.tb1_split_permits(s.assignment, RecoveryPurpose::Role, Service::Handover, 180).unwrap());
    assert!(source_permits(&child, round, 175, 180));
    assert!(!source_permits(&child, round, 178, 180));
    let reopen = |certificate, id, txs: &[crate::tx::Transaction]| {
        direct_role_batch_turn(&child, s.assignment, round, id, certificate, txs).unwrap()
    };
    let original = source_batch(round);
    assert!(reopen(h(176), freeze.id(), std::slice::from_ref(&original)));
    assert!(!reopen(h(178), freeze.id(), std::slice::from_ref(&original)));
    assert!(!reopen(h(176), h(123), std::slice::from_ref(&original)));
    assert!(!reopen(h(176), freeze.id(), &[original.clone(), original]));
    let mut legacy = child.clone();
    legacy.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, position::KEY.to_vec()));
    assert!(source_permits(&legacy, round, 178, 180));
    assert_eq!(load(&legacy).unwrap(), [5; 6]);
    for key in [
        public_key(intent::LOCK, freeze.id()), public_key(short_freeze::TAG, round),
        public_key(generation::ROW, freeze.id()), public_key(COMMON_ROLE_FREEZE, round),
    ] {
        let mut missing = child.clone();
        missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key));
        assert!(load(&missing).is_err());
    }
    let mut wrong = child.clone();
    wrong.last_point = Some(at(177 + 1));
    assert!(load(&wrong).is_err());
    let restored = revert_delta_v2(&child, &child_delta, &f.params).unwrap();
    assert_eq!(load(&restored).unwrap(), [5; 6]);
    let prior = revert_delta_v2(&restored, &election_delta, &f.params).unwrap();
    assert_eq!(load(&prior).unwrap(), [5; 6]);
    let replay = apply_delta_v2(&prior, &election_delta, &f.params).unwrap();
    let replay = apply_delta_v2(&replay, &child_delta, &f.params).unwrap();
    assert_eq!(replay.state_root(), child.state_root());
    assert_eq!(load(&replay).unwrap(), load(&child).unwrap());
}

#[test]
fn w12_direct_role_reserves_both_marker_cases_on_every_original_edge() {
    use crate::palw_tb1::stage_capacity::ORIGINAL_WINDOW_POLICY;
    let terms = CommonRoleTerms {
        next_suite: h(21), next_schedule: h(6001), service_from_daa: 200, service_until_exclusive: 300,
        evidence_until_exclusive: 400, exposure_sompi: 100, max_candidates: 4,
    };
    let f = Fixture::with_capacity(terms.policy_root(), ORIGINAL_WINDOW_POLICY);
    let s = &f.start;
    let mut state = f.genesis.clone();
    for row in &f.registrations {
        let seat = direct(state.last_point().unwrap().block, Action::Seat(Box::new(row.clone())));
        state = transition(&f.params, &state, point(row.blue), seat).unwrap().0;
    }
    state = transition(&f.params, &state, point(s.blue), f.start_update()).unwrap().0;
    let legacy = state.clone();
    let rules = Rules {
        version: 2, origin_ms: 10_000, interval_ms: 1_000, slot_limit: 48_000, order: [2, 0, 1, 3],
        max_faults: 1, quorum: 3, max_skew_ms: 10, signature_ms: 35, propagation_ms: 50, verification_ms: 20,
    };
    put(&mut state, position::KEY.to_vec(), &(s.genesis, rules.id(), s.parent, s.block, 11u64));
    let at = |daa_min, daa_max| SelectedPositionBounds { blue_min: 171, blue_max: 200, daa_min, daa_max };
    let mut reader = SelectedRangeReader::new(&state).unwrap();
    let stock = 3 * 1_048_576;
    let published = [38_673, 111_852, 4_096, 33_554_432, 65_536, stock];
    // Release determines the two Mass peaks. Control determines verifier
    // units and I/O. Neither original obligation is removed before election.
    for bounds in [at(179, 180), at(180, 180), at(189, 190)] {
        assert_eq!(reader.upper_at(bounds).unwrap(), published);
        assert!(!reader.role_marker_free(h(99), Some(7), bounds).unwrap());
    }
    for bounds in [at(179, 179), at(190, 299)] {
        assert_eq!(reader.upper_at(bounds).unwrap(), [0, 0, 0, 0, 0, stock]);
    }
    assert_eq!(reader.upper_at(at(300, 300)).unwrap(), [0; 6]);
    let mut old = SelectedRangeReader::new(&legacy).unwrap();
    assert_eq!(old.upper_at(at(180, 180)).unwrap(), [71_166, 198_984, 4_224, 34_603_008, 131_072, stock]);

    // The original freeze occupies the last Blue in phase five. No
    // valid publication can precede its selected parent, even at the
    // same DAA. At the next Blue the entire publication remains covered.
    let close = SelectedPositionBounds { blue_min: 170, blue_max: 170, ..at(180, 180) };
    assert_eq!(reader.upper_at(close).unwrap(), [18_437, 30_908, 4_096, 33_554_432, 65_536, stock]);
    assert_eq!(reader.upper_at(SelectedPositionBounds { blue_max: 171, ..close }).unwrap(), published);
    let full = Resources([38_673, 111_852, 4_096, 33_554_432, 1_048_576, stock]);
    assert_eq!(future_mass_peak(&state, s.blue, s.daa, None).unwrap(), [38_673, 111_852]);
    assert!(existing_duties_fit(&state, full).unwrap());
    for axis in 0..6 {
        let mut less = full;
        less.0[axis] -= 1;
        assert!(!existing_duties_fit(&state, less).unwrap());
    }
    let remaining = ORIGINAL_WINDOW_POLICY.partition.subtract(full).unwrap();
    // Different obligation: SCHEDULE reserves its batch *and* funded
    // publication reference. They may coincide with ROLE, so never
    // credit either of them against the predecessor's reservation.
    use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
    let native = NativeCarriageMassParamsV22::from_consensus_params(&crate::config::params::DEVNET_PARAMS);
    let reference = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 {
        max_payload_bytes: 8 + 2 * 64, ..crate::palw_tb1::winner_capacity::funded_control_envelope()
    }).unwrap();
    let schedule = Resources([38_673 + reference.compute_mass, 111_852 + reference.transient_mass, 256, 2_097_152, 131_072, 2_000_000]);
    assert!(existing_duties_fit(&state, ORIGINAL_WINDOW_POLICY.partition.subtract(schedule).unwrap()).unwrap());
    let lease = Resources([32_285, 86_300, 13, 70_000, 70_000, 2_000_000]);
    assert!(remaining.subtract(lease).is_some());
    assert!(remaining.subtract(schedule).unwrap().subtract(lease).is_none());
    assert!(remaining.subtract(Resources([0, 181_236, 0, 0, 0, 0])).is_none());

    // A retransmitted marked batch and an unmarked control must not
    // share a turn even if both use the same DAA. An ordinary payment
    // still has its own lane. No signature or payment is granted here.
    let round = common_round_ref(s.assignment, RecoveryPurpose::Role);
    let batch = source_batch(round);
    let permits = |ledger: &PalwChainStateV2, rows: &[crate::tx::Transaction]| {
        source_windows_permit(&crate::config::params::DEVNET_PARAMS, ledger, rows, 178, 180, |_, _, _, _, _| unreachable!()).unwrap()
    };
    assert!(!permits(&state, std::slice::from_ref(&batch)));
    let freeze = CommonRoleFreeze {
        block: h(170), parent: h(169), round, ready_cut: h(144), qual_root: h(2001), qualified_dealer_mask: 15,
        terms, candidates: s.seats.to_vec(),
    };
    state.last_point = Some(PalwBlockContextV2 { daa_score: 180, ..point(175) });
    put(&mut state, position::KEY.to_vec(), &(s.genesis, rules.id(), h(174), h(175), 12u64));
    put(&mut state, public_key(COMMON_ROLE_FREEZE, round), &freeze);
    let allowed = |ledger: &PalwChainStateV2, service| {
        ledger.tb1_service_permits_at(s.assignment, RecoveryPurpose::Role, service, 178, 180).unwrap()
    };
    assert!(allowed(&state, Service::ShortFreeze));
    assert!(!permits(&state, std::slice::from_ref(&batch)));
    assert!(!allowed(&state, Service::Certificate));
    put(&mut state, public_key(short_freeze::TAG, round), &[h(174), freeze.block, freeze.id()]);
    assert!(!allowed(&state, Service::ShortFreeze));
    assert!(permits(&state, std::slice::from_ref(&batch)));
    assert!(allowed(&state, Service::Certificate));
    assert!(!allowed(&state, Service::Handover));
    for tag in [b"TB1SFR01", b"TB1CRA01", b"TB1HCR01", b"TB1REL03"] {
        let mut other = batch.clone();
        other.payload = tag.to_vec();
        assert!(!permits(&state, &[batch.clone(), other.clone()]));
        assert!(permits(&legacy, &[batch.clone(), other]));
    }
    let mut payment = batch.clone();
    payment.subnetwork_id = crate::subnets::SUBNETWORK_ID_NATIVE;
    payment.payload.clear();
    assert!(permits(&state, &[batch, payment]));
    let mut missing = state.clone();
    missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, common_keys_row(s.assignment, 0)));
    assert!(SelectedRangeReader::new(&missing).is_err());
    assert_eq!(state.tb1_stage_reservation(s.assignment).unwrap().unwrap().id(), s.reservations);
}
