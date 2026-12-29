use super::*;
use crate::palw_state_v2::fast_vss;

#[test]
fn independent_round_preparation_preflight_matches_ledger_to_one_byte() {
    let (p, parent, mut checked, extras) = fixture();
    check_preparation_headroom(&parent, &checked.receipt).unwrap();
    checked.receipt.lease.version = CycleLeaseV1::INDEPENDENT;
    checked.available.0[5] = 5_000_000;
    checked.receipt.lease.seal_intents();
    let needed = stock::first_preparation_stock(&parent, &checked.receipt).unwrap();
    let floor = fast_vss::independent_stock_floor();
    assert!(needed > floor);
    for budget in [needed - 1, needed] {
        checked.receipt.lease.resources.0[5] = budget;
        checked.receipt.lease.seal_intents();
        let id = checked.receipt.id();
        assert_eq!(check_preparation_headroom(&parent, &checked.receipt).is_ok(), budget == needed);
        // Replay even the undersized historical admission. Only the pre-signing path rejects it.
        let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
        bind(&mut b, &point(121, 121), &checked).unwrap();
        let (prior, _) = finish(b, point(121, 121), 0);
        let actual = retained_stock(&prior, id).unwrap();
        assert_eq!(actual + floor, needed);
        let mut b = TransitionBuilder::new(&prior, &p, false, false, false, false, &extras);
        let elapsed = crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
        fast_vss::advance(&mut b, &point(122, 122), elapsed).unwrap();
        let (after, delta) = finish(b, point(122, 122), elapsed);
        assert_eq!(after.fast_vss_plan(id, 2).unwrap().is_some(), budget == needed);
        assert_eq!(fast_vss::prepared_stock(&after, id).unwrap() > 0, budget == needed);
        assert!(after.fast_cycle_queue(id, 2).unwrap().is_none());
        let replay = apply_delta_v2(&prior, &delta, &p).unwrap();
        assert_eq!(replay.state_root(), after.state_root());
        assert_eq!(revert_delta_v2(&replay, &delta, &p).unwrap().state_root(), prior.state_root());
        println!("preparation budget={budget} admission={actual} floor={floor} required={needed}");
    }
}

#[test]
fn market_lease_charges_live_service_rows_alongside_every_listing_lane() {
    let (_, state, mut checked, _) = fixture();
    let row = &mut checked.receipt;
    row.lease.version = CycleLeaseV1::RESIDENT;
    row.lease.seal_intents();
    let base = stock::first_preparation_stock(&state, row).unwrap();
    let lane = fast_vss::listing::stock_per_lane();
    assert!(base > fast_vss::independent_stock_floor());
    for n in [1u16, 2] {
        let needed = base + u64::from(n) * lane;
        for budget in [fast_vss::independent_stock_floor() + u64::from(n) * lane, needed - 1, needed, needed + 1] {
            row.lease.resources.0[5] = budget;
            row.lease.seal_intents();
            assert_eq!(market_preparation_fits(&state, row, n).unwrap(), budget >= needed);
        }
    }
    assert!(!market_preparation_fits(&state, row, 0).unwrap());
    row.lease.version = CycleLeaseV1::INDEPENDENT;
    assert!(!market_preparation_fits(&state, row, 1).unwrap());
}

// Synthetic selected recovery. All eight private keys stay with the callers.
pub(crate) struct InitialSource {
    pub(crate) params: Params,
    pub(crate) profile: FastFinalProfileV1,
    pub(crate) lease: CycleLeaseV1,
    pub(crate) state: PalwChainStateV2,
    pub(crate) selected: PalwChainStateV2,
    pub(crate) previous_release_daa: u64,
}

pub(crate) fn initial_source(owners: [[u8; 2592]; 4], workers: [[u8; 2592]; 4]) -> InitialSource {
    use crate::palw_tb1::{
        common_rebootstrap::{KEY_BOUND_DOMAIN, approval_id},
        common_role::handover::authorization::AUTHORITY,
        stage_capacity::{Policy, RECORD, Reservation},
    };
    use crate::palw_state_v2::qf1_terminal_court::{COMMON_RECOVERY_KEY, common_key_point_row, common_keys_row};
    use crate::palw_tb1::{
        common_keys::CommonDutyKeyBinding,
        common_rebootstrap::{CommonRecovery, CommonRecoveryReceipt},
        common_role::{CommonRoleSeat, CommonRoleTerms},
        rebootstrap::{RecoveryPlan, RecoveryRound},
    };
    let (p, mut parent, checked, extras) = fixture();
    let profile = checked.receipt.profile;
    let mut lease = checked.receipt.lease;
    parent.kernel_route = Some(crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(70), h(71)),
        None,
        Default::default(),
    ));
    let seats: [CommonRoleSeat; 4] = std::array::from_fn(|i| {
        let bond = checked.receipt.seats[i].1;
        let backing = parent.bonds.get_mut(&bond).unwrap();
        backing.pubkey = owners[i].to_vec();
        let operator = palw_operator_id_v2(&backing.pubkey);
        backing.operator_id = operator;
        backing.payout_payload = operator;
        CommonRoleSeat { operator, bond }
    });
    let plan = RecoveryPlan {
        suite: h(11),
        roster: CommonRecovery::roster(&seats),
        rounds: std::array::from_fn(|i| RecoveryRound {
            vss_and_freeze_blue: [130, 135, 140, 145, 150, 155],
            release_from_daa: 160 + i as u64 * 10,
            deadline_exclusive_daa: 170 + i as u64 * 10,
            freeze_policy: h(300 + i as u64),
        }),
    };
    let mut params = crate::config::params::DEVNET_PARAMS;
    params.palw_fast_final600 = Some(profile);
    params.palw_resident_service_v3 = Some(profile.activation_daa);
    let recovery = CommonRecovery {
        genesis: params.genesis.hash,
        ruleset: crate::Hash::from_bytes([2; 32]),
        predecessor: h(80),
        generation: 1,
        stable_anchor: h(85),
        valid_from_daa: 90,
        deadline_exclusive_daa: 115,
        plan: plan.clone(),
        terms: CommonRoleTerms {
            next_suite: h(11),
            next_schedule: CommonRecovery::schedule(&plan),
            service_from_daa: 115,
            service_until_exclusive: 200,
            evidence_until_exclusive: 300,
            exposure_sompi: 100,
            max_candidates: 4,
        },
        seats,
    };
    let assignment = recovery.assignment();
    lease.role_assignment = assignment;
    lease.role_epoch = 1;
    lease.resources.0[5] = 4_000_000;
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    crate::palw_state_v2::bmr1::common_tb1::bind(
        &mut b,
        &point(116, 114),
        assignment,
        &seats.map(|s| (s.operator, s.bond)),
        200,
        300,
        100,
    )
    .unwrap();
    let mut state = b.state;
    let route = state.kernel_route.as_mut().unwrap();
    route.aux.insert(
        (TABLE, COMMON_RECOVERY_KEY.to_vec()),
        borsh::to_vec(&CommonRecoveryReceipt { block: h(116), parent: h(115), terms: recovery.clone() }).unwrap(),
    );
    let mut commitments = [Hash64::default(); 4];
    for (i, seat) in seats.iter().enumerate() {
        let key: [u8; 2592] = workers[i];
        lease.operational_keys[i] = crate::palw_fast_final600::permit::owner_key_commitment(&key);
        let binding = CommonDutyKeyBinding {
            network: lease.network,
            assignment,
            operator: seat.operator,
            bond: seat.bond,
            seat: i as u8,
            signing_key: key,
            channels: [h(500 + i as u64), h(600 + i as u64), h(700 + i as u64)],
        };
        commitments[i] = binding.successor_key_commitment();
        route.aux.insert((TABLE, common_keys_row(assignment, i as u8)), borsh::to_vec(&binding).unwrap());
        route.aux.insert((TABLE, common_key_point_row(assignment, i as u8)), borsh::to_vec(&(h(119), 119u64)).unwrap());
    }
    let mut selected = state.clone();
    let policy = Policy {
        partition: Resources([100; 6]), phases: [[Resources([1; 6]); 9]; 3], max_open_assignments: 2,
        short_freeze: true, authenticated_handover: true, original_window: false,
    };
    let reservation = Reservation::make(&policy, assignment, &plan, 116, 114, 300, 1).unwrap();
    let key = |prefix: &[u8]| (TABLE, [prefix, assignment.as_byte_slice()].concat());
    let authority = approval_id(KEY_BOUND_DOMAIN, &borsh::to_vec(&(&recovery, &commitments)).unwrap());
    let rows = &mut selected.kernel_route.as_mut().unwrap().aux;
    rows.insert(key(RECORD), borsh::to_vec(&reservation).unwrap());
    rows.insert(key(b"TB1/init-successor-keys/v3/"), borsh::to_vec(&commitments).unwrap());
    rows.insert(key(AUTHORITY), borsh::to_vec(&authority).unwrap());
    lease.version = CycleLeaseV1::RESIDENT;
    lease.seal_intents();
    InitialSource { params, profile, lease, state, selected, previous_release_daa: plan.rounds[0].release_from_daa }
}

// The selected ROLE is a fixture. The lease signature check uses the production reader.
#[test]
fn independent_round_consent_checks_all_eight_signatures_and_original_source() {
    use crate::palw_fast_final600::cycle::{OWNER_DOMAIN, WORKER_DOMAIN, verify_consent};
    use crate::palw_state_v2::qf1_terminal_court::common_keys_row;
    use libcrux_ml_dsa::ml_dsa_87;
    let owners: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 18; 32]));
    let workers: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 28; 32]));
    let InitialSource { params, profile, mut lease, state, selected, previous_release_daa } = initial_source(
        std::array::from_fn(|i| owners[i].verification_key.as_slice().try_into().unwrap()),
        std::array::from_fn(|i| workers[i].verification_key.as_slice().try_into().unwrap()),
    );
    let assignment = lease.role_assignment;
    let clock = ConsensusTimeMs(profile.origin_ms);
    for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::RESIDENT] {
        lease.version = version;
        lease.seal_intents();
        let message = lease.message();
        let signed = |owner_domain: &[u8], worker_domain: &[u8]| {
            let mut payload = message.clone();
            for i in 0..4 {
                for (kp, domain) in [(&owners[i], owner_domain), (&workers[i], worker_domain)] {
                    payload.extend_from_slice(ml_dsa_87::sign(&kp.signing_key, &message, domain, [0; 32]).unwrap().as_slice());
                }
            }
            payload
        };
        let payload = signed(lease.owner_domain(), lease.worker_domain());
        assert_eq!(*verify_consent(&profile, &state, clock, &payload).unwrap().lease(), lease);
        for i in 0..8 {
            let mut modified = payload.clone();
            modified[CycleLeaseV1::SIGNED_BYTES + i * crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN] ^= 1;
            assert!(verify_consent(&profile, &state, clock, &modified).is_err());
        }
        if lease.independent() {
            assert!(verify_consent(&profile, &state, clock, &signed(OWNER_DOMAIN, lease.worker_domain())).is_err());
            assert!(verify_consent(&profile, &state, clock, &signed(lease.owner_domain(), WORKER_DOMAIN)).is_err());
        }
        if version == CycleLeaseV1::RESIDENT {
            use crate::palw_fast_final600::cycle::verify_consent_at;
            use crate::palw_tb1::{
                common_role::handover::authorization::AUTHORITY,
                stage_capacity::RECORD,
            };

            // The eight signatures alone cannot authenticate the selected
            // recovery. Reopen the retained assignment, policy and four keys.
            let check = |branch: &PalwChainStateV2| verify_consent_at(Some(&params), &profile, branch, clock, &payload);
            assert!(check(&state).is_err());
            let mut selected = selected.clone();
            let key = |prefix: &[u8]| (TABLE, [prefix, assignment.as_byte_slice()].concat());
            assert_eq!(*check(&selected).unwrap().lease(), lease);
            assert!(selected.last_point().unwrap().daa_score < previous_release_daa);
            assert!(selected.fast_job_authority_active(&lease).unwrap());
            for missing in [key(RECORD), key(AUTHORITY), (TABLE, common_keys_row(assignment, 3))] {
                let mut incomplete = selected.clone();
                assert!(incomplete.kernel_route.as_mut().unwrap().aux.remove(&missing).is_some());
                assert!(check(&incomplete).is_err());
                assert!(!incomplete.fast_job_authority_active(&lease).unwrap());
            }
            selected.last_point = Some(point(201, lease.original_service_until_exclusive_daa));
            assert!(!selected.fast_job_authority_active(&lease).unwrap());
            let v2 = CycleLeaseV1 { version: CycleLeaseV1::INDEPENDENT, ..lease };
            assert!(verify_consent(&profile, &state, clock, &signed(v2.owner_domain(), lease.worker_domain())).is_err());
            assert!(verify_consent(&profile, &state, clock, &signed(lease.owner_domain(), v2.worker_domain())).is_err());
        }
        let mut other = state.clone();
        other.last_point = Some(point(119, 120));
        assert!(verify_consent(&profile, &other, clock, &payload).is_err());
        other.last_point = Some(point(120, 200));
        assert!(verify_consent(&profile, &other, clock, &payload).is_err());
        let first = lease.phases.absolute(profile.cycle_start(lease.first_sequence).unwrap()).unwrap()[0];
        assert!(verify_consent(&profile, &state, ConsensusTimeMs(first + 1), &payload).is_err());
    }
}

#[test]
fn g1_pair_admission_protects_the_first_joint_preparation_to_one_byte() {
    let (_, state, mut admission, _) = fixture();
    let receipt = &mut admission.receipt;
    receipt.lease.version = CycleLeaseV1::RESIDENT;
    receipt.lease.role_epoch = 1;
    receipt.lease.seal_intents();
    assert!(receipt.lease.initial_resident());
    let floor = stock::first_preparation_stock(&state, receipt).unwrap();
    for bytes in [floor - 1, floor] {
        receipt.lease.resources.0[5] = bytes;
        receipt.lease.seal_intents();
        assert_eq!(initial_pair_fits(&state, receipt).unwrap(), bytes == floor);
        assert_eq!(check_preparation_headroom(&state, receipt).is_ok(), bytes == floor);
    }
}
