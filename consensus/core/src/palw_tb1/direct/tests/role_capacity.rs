//! Start at the authenticated ROLE publication boundary. The native
//! verifier owns signature, ancestor batch and seed verification. Exercise
//! the actual assignment fold, retained locks, cursor and capacity readers.
use super::*;
use super::super::super::{COMMON_ROLE_FREEZE, position, public_key};
use crate::palw_tb1::{
    carriage::Rules,
    common_role::{CommonRoleAssignment, CommonRoleFreeze, handover::{ScheduleOpening, generation}, intent},
    release_batch_carrier::{COMMON_BATCH_TAG, source_windows_permit},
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
fn source_permits(state: &PalwChainStateV2, round: Hash64, blue: u64, daa: u64) -> bool {
    use crate::{config::params::DEVNET_PARAMS, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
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
    let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
    source_windows_permit(&DEVNET_PARAMS, state, &[tx], blue, daa, |_, _, _, _, _| unreachable!()).unwrap()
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
