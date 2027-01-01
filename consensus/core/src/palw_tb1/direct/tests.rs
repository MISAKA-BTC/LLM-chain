//! Ledger side of direct first service. The carrier/signature tests own
//! verification up to Verified. Here the ordinary terminal fold consumes
//! those inputs, including BMR1 and stage reservations, and journals them.
use super::super::{TABLE, common_key_point_row, common_keys_row, fold_terminal_court};
use super::{SEAT_BYTES, START_BYTES, START_KEY, registration, validate_snapshot};
use crate::{
    Hash64,
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_state_v2::{
        PalwBlockContextV2, PalwBondKeyV2, PalwBondStateV2, PalwBondStatusV2, PalwChainStateV2, PalwStateDeltaV2, PalwStateParamsV2,
        PalwTransitionExtrasV1, Qf1TerminalUpdate, TransitionBuilder, apply_delta_v2, fast_cycle::tests::finish, palw_operator_id_v2,
        revert_delta_v2,
    },
    palw_tb1::{
        common_keys::CommonDutyKeyBinding,
        common_rebootstrap::{CommonRecovery, CommonRecoveryReceipt},
        common_role::{
            CommonRoleSeat, CommonRoleTerms,
            intent::{
                binding_keys,
                succession::{Application, Fee, Mandate},
            },
        },
        direct::{Action, Config, Registration, Seat, StartReceipt, Verified},
        panel_reply_carrier::replay_policy_id,
        rebootstrap::{RecoveryPlan, RecoveryPurpose, RecoveryRound},
        stage_capacity::{Allocation, Policy, RECORD, Reservation, Resources},
        vss_public::successor_ready::CommonVssEpoch,
    },
    tx::TransactionOutpoint,
};
use sha3::{Digest, Sha3_512};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn point(blue: u64) -> PalwBlockContextV2 {
    // Blue can jump and DAA need not advance on every selected edge.
    PalwBlockContextV2 { block: h(blue), blue_score: blue, daa_score: 120, subsidy: 0 }
}

fn transition(
    params: &PalwStateParamsV2,
    state: &PalwChainStateV2,
    child: PalwBlockContextV2,
    update: Qf1TerminalUpdate,
) -> Result<(PalwChainStateV2, PalwStateDeltaV2), crate::palw_state_v2::PalwStateV2Error> {
    let extras = PalwTransitionExtrasV1 { private_common_admission: true, testnet_common_tb1: true, ..Default::default() };
    let mut builder = TransitionBuilder::new(state, params, false, false, false, false, &extras);
    fold_terminal_court(&mut builder, state.last_point().map(|p| p.block), &child, update)?;
    Ok(finish(builder, child, (child.blue_score - 120) * 1_000))
}

fn direct(parent: Hash64, action: Action) -> Qf1TerminalUpdate {
    Qf1TerminalUpdate::DirectService(Box::new(Verified { parent, action }))
}

fn allocation(policy: &Policy, plan: &RecoveryPlan, id: Hash64, child: PalwBlockContextV2) -> Allocation {
    Allocation {
        reservation: Reservation::make(policy, id, plan, child.blue_score, child.daa_score, 300, 1).unwrap(),
        marker_step: None,
        shared_supply: false,
        prior: vec![],
        next: vec![id],
    }
}

fn authority(start: &StartReceipt) -> Hash64 {
    let message = (start.assignment, start.registrations, start.transaction, start.block, start.parent, start.reservations);
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/direct/authority/v1")
            .chain_update(borsh::to_vec(&message).unwrap())
            .finalize()
            .into(),
    )
}

struct Fixture {
    params: PalwStateParamsV2,
    genesis: PalwChainStateV2,
    registrations: [Registration; 4],
    start: StartReceipt,
    policy: Policy,
}

impl Fixture {
    fn new() -> Self {
        Self::with_role_policy(h(302))
    }

    fn with_role_policy(role_policy: Hash64) -> Self {
        let policy = Policy {
            partition: Resources([100; 6]),
            phases: [[Resources([1; 6]); 9]; 3],
            max_open_assignments: 2,
            short_freeze: true,
            authenticated_handover: true,
            original_window: false,
        };
        Self::with_capacity(role_policy, policy)
    }

    fn with_capacity(role_policy: Hash64, policy: Policy) -> Self {
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut genesis = PalwChainStateV2::genesis();
        genesis.last_point = Some(point(120));
        genesis.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(70), h(71)), None, Default::default()));
        let seats: [CommonRoleSeat; 4] = std::array::from_fn(|i| {
            let bond = PalwBondKeyV2(TransactionOutpoint { transaction_id: h(200), index: i as u32 });
            let pubkey = vec![i as u8 + 1; 2592];
            let operator = palw_operator_id_v2(&[i as u8 + 5; 2592]);
            genesis.bonds.insert(
                bond,
                PalwBondStateV2 {
                    pubkey,
                    operator_id: operator,
                    collateral: 1_000_000,
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 1,
                    payout_payload: operator,
                    capable_classes: Default::default(),
                },
            );
            CommonRoleSeat { operator, bond }
        });
        let mut bindings: [CommonDutyKeyBinding; 4] = std::array::from_fn(|i| CommonDutyKeyBinding {
            network: h(1),
            assignment: Hash64::default(),
            operator: seats[i].operator,
            bond: seats[i].bond,
            seat: i as u8,
            signing_key: [i as u8 + 9; 2592],
            channels: [h(500 + i as u64), h(600 + i as u64), h(700 + i as u64)],
        });
        let config = Config {
            version: 1,
            generation: 1,
            successor_until_exclusive: 300,
            successor_evidence_until_exclusive: 400,
            policy: policy.id(),
            suite: h(21),
            open_daa: 110,
            start_until_exclusive: 130,
            service_until_exclusive: 200,
            evidence_until_exclusive: 300,
            exposure_sompi: 100,
            cumulative_cap: 80,
            max_candidates: 4,
            fault_bound: 1,
            common_management: false,
            seats: std::array::from_fn(|i| Seat {
                index: i as u32,
                owner: palw_operator_id_v2(&genesis.bond(&seats[i].bond).unwrap().pubkey),
                operator: seats[i].operator,
                keys: binding_keys(&bindings[i]),
                payer: h(400 + i as u64),
                fee_cap: 20,
            }),
            rounds: std::array::from_fn(|i| RecoveryRound {
                vss_and_freeze_blue: [140, 141, 142, 143, 144, 150 + i as u64 * 10],
                // Keep the EXEC short-release floor reachable at one DAA
                // per edge for the original-window capacity fixture.
                release_from_daa: if policy.original_window && i == 0 { 140 } else { 160 + i as u64 * 10 },
                deadline_exclusive_daa: 170 + i as u64 * 10,
                freeze_policy: [h(300), replay_policy_id(1), role_policy][i],
            }),
        };
        let expected = RecoveryPlan { suite: config.suite, roster: CommonRecovery::roster(&seats), rounds: config.rounds.clone() };
        let assignment = config.assignment_with_plan(h(1), h(2), &seats, &expected);
        let registrations: [Registration; 4] = std::array::from_fn(|i| {
            let child = point(122 + 2 * i as u64);
            let fee = |tx| Fee { input: TransactionOutpoint { transaction_id: h(tx), index: i as u32 }, cap: 10 };
            let application = Application {
                scope: config.scope(assignment, i as u8),
                participant: seats[i],
                keys: config.seats[i].keys,
                mandate: Mandate {
                    payer: config.seats[i].payer,
                    join: fee(801),
                    registration: fee(802),
                    total_cap: 20,
                    until_exclusive_daa: 130,
                },
            };
            bindings[i].assignment = assignment;
            let row = Registration {
                application,
                binding: bindings[i].clone(),
                transaction: h(900 + i as u64),
                block: child.block,
                blue: child.blue_score,
                daa: child.daa_score,
                paid: 5,
            };
            row.check_identity(h(1), assignment, i).unwrap();
            assert_eq!(borsh::to_vec(&row).unwrap().len(), SEAT_BYTES);
            row
        });
        let plan = RecoveryPlan { suite: config.suite, roster: CommonRecovery::roster(&seats), rounds: config.rounds.clone() };
        let child = point(131);
        let mut start = StartReceipt {
            network: h(1),
            genesis: h(2),
            configuration: config.id(),
            assignment,
            authority: Hash64::default(),
            seats,
            commitments: bindings.each_ref().map(CommonDutyKeyBinding::successor_key_commitment),
            registrations: registrations.each_ref().map(Registration::id),
            transaction: h(910),
            block: child.block,
            parent: registrations[3].block,
            policy: config.policy,
            reservations: allocation(&policy, &plan, assignment, child).reservation.id(),
            blue: child.blue_score,
            daa: child.daa_score,
            service_from_daa: child.daa_score,
            service_until_exclusive: 200,
            evidence_until_exclusive: 300,
            exposure_sompi: 100,
            plan,
        };
        start.authority = authority(&start);
        start.structural().unwrap();
        assert_eq!(borsh::to_vec(&start).unwrap().len(), START_BYTES);
        Self { params, genesis, registrations, start, policy }
    }

    fn start_update(&self) -> Qf1TerminalUpdate {
        let s = &self.start;
        let capacity = allocation(&self.policy, &s.plan, s.assignment, point(s.blue));
        direct(s.parent, Action::Start(Box::new(s.clone()), Box::new(capacity)))
    }

    fn legacy_update(&self, parent: Hash64, child: PalwBlockContextV2) -> Qf1TerminalUpdate {
        let plan = &self.start.plan;
        let terms = CommonRecovery {
            genesis: self.start.genesis,
            ruleset: crate::Hash::from_bytes([2; 32]),
            predecessor: h(91),
            generation: 1,
            stable_anchor: h(90),
            valid_from_daa: 100,
            deadline_exclusive_daa: 130,
            plan: plan.clone(),
            seats: self.start.seats,
            terms: CommonRoleTerms {
                next_suite: plan.suite,
                next_schedule: CommonRecovery::schedule(plan),
                service_from_daa: 130,
                service_until_exclusive: 200,
                evidence_until_exclusive: 300,
                exposure_sompi: 100,
                max_candidates: 4,
            },
        };
        let capacity = allocation(&self.policy, plan, terms.assignment(), child);
        let recovery = CommonRecoveryReceipt { block: child.block, parent, terms };
        Qf1TerminalUpdate::CommonRecovery(Box::new(recovery), Box::new(capacity), None)
    }
}

fn assert_active(state: &PalwChainStateV2, f: &Fixture) {
    let s = &f.start;
    validate_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
    let selected = state.tb1_common_direct_start().unwrap().unwrap();
    assert_eq!(selected.authority, s.authority);
    assert_eq!(state.tb1_open_stage_assignments().unwrap(), vec![s.assignment]);
    assert_eq!(state.tb1_stage_reservation(s.assignment).unwrap().unwrap().id(), s.reservations);
    let duty = state.tb1_common_service_duty(s.assignment).unwrap().unwrap();
    assert_eq!((duty.service_until_exclusive, duty.evidence_until_exclusive, duty.exposure_sompi), (200, 300, 100));
    for (i, seat) in s.seats.iter().enumerate() {
        assert!(state.tb1_mining_duty_backed(s.assignment, i, s.daa, |out| (*out == seat.bond.0).then_some(1_000_000)).unwrap());
        assert!(!state.tb1_mining_duty_backed(s.assignment, i, s.daa, |_| None).unwrap());
    }
    let epoch = CommonVssEpoch::from_state(state).unwrap().unwrap();
    assert!(epoch.direct_initial());
    assert_eq!((epoch.assignment, epoch.epoch_number), (s.assignment, 1));
    assert_eq!((epoch.activated_at, epoch.authority_block(), epoch.authority_id), (s.block, Some(s.block), Some(s.authority)));
    assert_eq!(epoch.key_blocks, f.registrations.each_ref().map(|row| row.block));
    assert_eq!(epoch.keys, f.registrations.each_ref().map(|row| row.binding.signing_key));
    assert!(epoch.permits_scheduled_purpose(RecoveryPurpose::Role));
    assert!(!epoch.permits_scheduled_purpose(RecoveryPurpose::Exec));
    assert!(!epoch.permits_scheduled_purpose(RecoveryPurpose::Panel));
    assert!(state.tb1_common_joint_ready(s.assignment).unwrap().is_none());
    // Isolate the new-Job duty predicate. A real offer still needs the
    // selected signed lease, a prepared cycle, funds and all admission checks.
    use crate::palw_fast_final600::{cycle::CycleLeaseV1, permit::owner_key_commitment};
    let mut lease = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().lease;
    lease.version = CycleLeaseV1::RESIDENT;
    lease.network = s.network;
    lease.role_assignment = s.assignment;
    lease.role_epoch = 1;
    lease.source_anchor = s.block;
    lease.operational_keys = epoch.keys.each_ref().map(owner_key_commitment);
    lease.original_service_until_exclusive_daa = s.service_until_exclusive;
    lease.original_evidence_until_exclusive_daa = s.evidence_until_exclusive;
    lease.seal_intents();
    assert!(state.fast_job_authority_active(&lease).unwrap());
    let mut accepted = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().clone();
    accepted.lease = lease;
    accepted.seats = duty.seats;
    let source = point(s.blue);
    assert!(state.retained_initial_job_source(&accepted, &source).unwrap());
    // Moving CURRENT prevents fresh work, but cannot change G1's
    // original assignment, ordered seats, source clock or network.
    let mut later = state.clone();
    let current = crate::palw_tb1::common_role::handover::CURRENT.to_vec();
    later.kernel_route.as_mut().unwrap().aux.insert((TABLE, current), borsh::to_vec(&h(501)).unwrap());
    assert!(!later.fast_job_authority_active(&lease).unwrap());
    let check = |at| later.retained_initial_job_source(&accepted, &at).unwrap();
    assert!(check(source));
    assert!(check(point(s.blue + 4)));
    assert!(!check(PalwBlockContextV2 { block: h(888), ..source }));
    assert!(!check(PalwBlockContextV2 { daa_score: s.daa + 1, ..source }));
    assert!(!check(PalwBlockContextV2 { daa_score: s.service_until_exclusive, ..point(s.blue + 4) }));
    let mut changed = accepted.clone();
    changed.seats.swap(0, 1);
    assert!(!later.retained_initial_job_source(&changed, &source).unwrap());
    changed = accepted.clone();
    changed.lease.network = h(999);
    assert!(!later.retained_initial_job_source(&changed, &source).unwrap());
    changed = accepted.clone();
    changed.lease.operational_keys.swap(0, 1);
    assert!(!later.retained_initial_job_source(&changed, &source).unwrap());
    let stale = CycleLeaseV1 { source_anchor: s.parent, ..lease };
    assert!(!state.fast_job_authority_active(&stale).unwrap());
    lease.operational_keys.swap(0, 1);
    assert!(!state.fast_job_authority_active(&lease).unwrap());
    let role = epoch.round_ref(RecoveryPurpose::Role);
    assert_eq!(CommonVssEpoch::for_role_round(state, role).unwrap().unwrap().authority_id, Some(s.authority));
}

#[test]
fn four_registrations_then_one_direct_start_round_trips_every_delta() {
    let f = Fixture::new();
    let mut state = f.genesis.clone();
    let mut deltas = Vec::new();
    for row in &f.registrations {
        let parent = state.last_point().unwrap().block;
        let update = direct(parent, Action::Seat(Box::new(row.clone())));
        let (next, delta) = transition(&f.params, &state, point(row.blue), update).unwrap();
        assert_eq!(next.tb1_direct_registration(row.binding.seat).unwrap().unwrap().id(), row.id());
        validate_snapshot(next.kernel_route.as_ref().unwrap()).unwrap();
        assert!(next.tb1_common_direct_start().unwrap().is_none());
        assert!(next.tb1_cohort_authority(f.start.assignment).unwrap().is_none());
        assert!(next.tb1_common_duty_keys(f.start.assignment, row.binding.seat).unwrap().is_none());
        assert!(next.tb1_common_service_duty(f.start.assignment).unwrap().is_none());
        assert!(next.tb1_stage_reservation(f.start.assignment).unwrap().is_none());
        assert!(CommonVssEpoch::from_state(&next).unwrap().is_none());
        deltas.push(delta);
        state = next;
    }
    let (started, start_delta) = transition(&f.params, &state, point(f.start.blue), f.start_update()).unwrap();
    assert_active(&started, &f);
    let mut restored = revert_delta_v2(&started, &start_delta, &f.params).unwrap();
    assert_eq!(restored.state_root(), state.state_root());
    assert!(CommonVssEpoch::from_state(&restored).unwrap().is_none());
    for delta in deltas.iter().rev() {
        restored = revert_delta_v2(&restored, delta, &f.params).unwrap();
        validate_snapshot(restored.kernel_route.as_ref().unwrap()).unwrap();
    }
    assert_eq!(restored.state_root(), f.genesis.state_root());
    for delta in &deltas {
        restored = apply_delta_v2(&restored, delta, &f.params).unwrap();
        validate_snapshot(restored.kernel_route.as_ref().unwrap()).unwrap();
        assert!(CommonVssEpoch::from_state(&restored).unwrap().is_none());
    }
    let replayed = apply_delta_v2(&restored, &start_delta, &f.params).unwrap();
    assert_eq!(replayed.state_root(), started.state_root());
    assert_active(&replayed, &f);
    for key in [
        registration(2),
        common_keys_row(f.start.assignment, 1),
        common_key_point_row(f.start.assignment, 0),
        [RECORD, f.start.assignment.as_byte_slice()].concat(),
        START_KEY.to_vec(),
    ] {
        let mut incomplete = replayed.clone();
        let route = incomplete.kernel_route.as_mut().unwrap();
        assert!(route.aux.remove(&(TABLE, key)).is_some());
        assert!(validate_snapshot(route).is_err());
        assert!(!matches!(CommonVssEpoch::from_state(&incomplete), Ok(Some(_))));
    }
}

#[test]
fn w12_selected_capacity_requires_direct_start_and_all_four_registered_keys() {
    use super::super::{position, split_duties};
    use crate::palw_tb1::{
        split_windows::Service,
        stage_capacity::{SelectedPositionBounds, SelectedRangeReader},
    };
    let f = Fixture::new();
    let mut state = f.genesis.clone();
    for row in &f.registrations {
        let seat = direct(state.last_point().unwrap().block, Action::Seat(Box::new(row.clone())));
        state = transition(&f.params, &state, point(row.blue), seat).unwrap().0;
    }
    let s = &f.start;
    let mut started = transition(&f.params, &state, point(s.blue), f.start_update()).unwrap().0;
    let at_start = |ledger: &PalwChainStateV2| {
        SelectedRangeReader::new(ledger)?.upper_at(SelectedPositionBounds {
            blue_min: s.blue, blue_max: s.blue, daa_min: s.daa, daa_max: s.daa,
        })
    };
    // The fixture bills one unit per axis, even on stock rows. A legacy
    // start still holds three exchange slices and three complete stocks.
    assert_eq!(at_start(&started).unwrap(), [6; 6]);
    // A pre-W12 direct row still delegates the outer clock to its caller.
    assert!(started.tb1_split_permits(s.assignment, RecoveryPurpose::Role, Service::Release, s.daa).unwrap());
    let cursor = borsh::to_vec(&(s.genesis, h(1234), s.parent, s.block, 5u64)).unwrap();
    started.kernel_route.as_mut().unwrap().aux.insert((TABLE, position::KEY.to_vec()), cursor);
    assert_eq!(at_start(&started).unwrap(), [4, 4, 4, 4, 4, 6]);
    assert_eq!(started.tb1_stage_reservation(s.assignment).unwrap().unwrap().id(), s.reservations);
    let role = &s.plan.rounds[RecoveryPurpose::Role.ordinal() as usize];
    let (first, end) = (role.release_from_daa, role.deadline_exclusive_daa);
    // All four controls retain the same original window. W12 has no
    // signed KEY05 subwindows to authorize a discount for either phase.
    for service in [Service::ShortFreeze, Service::Release, Service::Certificate, Service::Handover] {
        for purpose in RecoveryPurpose::ORDERED {
            for daa in [first - 1, first, end - 1, end] {
                assert_eq!(
                    started.tb1_split_permits(s.assignment, purpose, service, daa).unwrap(),
                    purpose == RecoveryPurpose::Role && (first..end).contains(&daa)
                );
            }
        }
    }
    let permits_role = |ledger: &PalwChainStateV2| {
        ledger.tb1_split_permits(s.assignment, RecoveryPurpose::Role, Service::Certificate, first)
    };
    let mut missing = started.clone();
    missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, [RECORD, s.assignment.as_byte_slice()].concat()));
    assert!(permits_role(&missing).is_err());
    for key in [registration(2), common_keys_row(s.assignment, 0), common_key_point_row(s.assignment, 3)] {
        let mut corrupted = started.clone();
        assert!(corrupted.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key)).is_some());
        assert!(at_start(&corrupted).is_err());
        assert!(permits_role(&corrupted).is_err());
    }
    let mut mixed = started.clone();
    mixed.kernel_route.as_mut().unwrap().aux.insert((TABLE, split_duties::key(s.assignment, 1)), borsh::to_vec(&h(2345)).unwrap());
    assert!(at_start(&mixed).is_err());
    assert!(permits_role(&mixed).is_err());
    let mut wrong = started.clone();
    wrong.kernel_route.as_mut().unwrap().aux.get_mut(&(TABLE, position::KEY.to_vec())).unwrap()[0] ^= 1;
    assert!(at_start(&wrong).is_err());
    assert!(permits_role(&wrong).is_err());
    started.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, START_KEY.to_vec()));
    assert_eq!(at_start(&started).unwrap(), [6; 6]);
    assert!(!permits_role(&started).unwrap());
    assert!(validate_snapshot(started.kernel_route.as_ref().unwrap()).is_err());
}

#[test]
fn partial_duplicate_stale_and_mixed_generation_one_inputs_cannot_start_service() {
    let mut f = Fixture::new();
    let mut state = f.genesis.clone();
    let child = point(f.start.blue);
    for row in &f.registrations {
        let parent = state.last_point().unwrap().block;
        let mut early = f.start.clone();
        early.parent = parent;
        early.authority = authority(&early);
        let capacity = allocation(&f.policy, &early.plan, early.assignment, child);
        let update = direct(parent, Action::Start(Box::new(early), Box::new(capacity)));
        assert!(transition(&f.params, &state, child, update).is_err());
        let seat = direct(parent, Action::Seat(Box::new(row.clone())));
        state = transition(&f.params, &state, point(row.blue), seat).unwrap().0;
        let mut duplicate = row.clone();
        duplicate.blue += 1;
        duplicate.block = h(duplicate.blue);
        let again = direct(row.block, Action::Seat(Box::new(duplicate.clone())));
        assert!(transition(&f.params, &state, point(duplicate.blue), again).is_err());
        assert!(transition(&f.params, &state, child, f.legacy_update(row.block, child)).is_err());
    }
    let valid = f.start.clone();
    f.start.registrations.swap(0, 3);
    f.start.authority = authority(&f.start);
    assert!(transition(&f.params, &state, child, f.start_update()).is_err());
    f.start = valid.clone();
    f.start.parent = h(999);
    f.start.authority = authority(&f.start);
    assert!(transition(&f.params, &state, child, f.start_update()).is_err());
    f.start = valid;
    let started = transition(&f.params, &state, child, f.start_update()).unwrap().0;
    let later = point(133);
    assert!(transition(&f.params, &started, later, f.legacy_update(child.block, later)).is_err());
    f.start.parent = child.block;
    f.start.block = later.block;
    f.start.blue = later.blue_score;
    f.start.reservations = allocation(&f.policy, &f.start.plan, f.start.assignment, later).reservation.id();
    f.start.authority = authority(&f.start);
    assert!(transition(&f.params, &started, later, f.start_update()).is_err());

    // The same legacy receipt is valid on a branch that did not start
    // registration. A new direct registration cannot overlay that recovery.
    let parent = f.genesis.last_point().unwrap().block;
    let legacy = transition(&f.params, &f.genesis, child, f.legacy_update(parent, child)).unwrap().0;
    let mut row = f.registrations[0].clone();
    row.block = later.block;
    row.blue = later.blue_score;
    let seat = direct(child.block, Action::Seat(Box::new(row)));
    assert!(transition(&f.params, &legacy, later, seat).is_err());
}

#[test]
fn w12_initial_fees_follow_selected_registrations_and_undo() {
    use crate::palw_tb1::direct::funding::from_rows;
    let f = Fixture::new();
    let mut state = f.genesis.clone();
    let payer = f.registrations[0].application.mandate.registration.input;
    for (i, row) in f.registrations.iter().enumerate() {
        let parent = state.last_point().unwrap().block;
        let register = |r| transition(&f.params, &state, point(row.blue), direct(parent, Action::Seat(Box::new(r))));
        if i == 1 {
            let mut reused = row.clone();
            reused.application.mandate.registration.input = payer;
            if let Ok((bad, _)) = register(reused) {
                assert!(from_rows(&bad, 130, 120).is_err());
            }
        }
        let (next, _) = register(row.clone()).unwrap();
        let held = from_rows(&next, 130, 120).unwrap();
        assert_eq!(held.points().len(), i + 1);
        assert_eq!(held.registrations()[i], row.id());
        assert_eq!(held.pending_payer(), (i == 3).then_some(payer));
        assert!(held.selected().is_none());
        assert!(from_rows(&next, 130, 130).unwrap().points().is_empty());
        state = next;
    }
    let (started, delta) = transition(&f.params, &state, point(f.start.blue), f.start_update()).unwrap();
    let held = from_rows(&started, 130, 120).unwrap();
    assert_eq!(held.selected(), Some((payer, f.start.transaction)));
    assert!(held.pending_payer().is_none());
    let restored = revert_delta_v2(&started, &delta, &f.params).unwrap();
    assert_eq!(from_rows(&restored, 130, 120).unwrap().pending_payer(), Some(payer));
    let mut replayed = apply_delta_v2(&restored, &delta, &f.params).unwrap();
    assert_eq!(from_rows(&replayed, 130, 120).unwrap().selected(), held.selected());
    replayed.last_point = Some(point(132));
    assert!(from_rows(&replayed, 130, 120).unwrap().points().is_empty());
}

#[path = "tests/role_capacity.rs"]
mod role_capacity;
