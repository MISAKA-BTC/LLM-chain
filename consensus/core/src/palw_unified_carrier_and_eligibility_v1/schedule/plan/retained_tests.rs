//! Preflight parity. These fixed-size signature placeholders exercise plan
//! decoding and calendar accounting only. They do not authorize a roster.
use super::*;
use crate::{
    config::params::MAINNET_PARAMS,
    palw_claim_admission_difficulty_v1::Cad1FlowVectorV1,
    palw_state_v2::exec_carrier::history::ScheduleAcceptance,
    palw_unified_carrier_and_eligibility_v1::schedule::{NativeRateClockPolicy, allocation, meter::CarrierMeter},
};

const BLUE: u64 = 100;

fn fixture() -> (SchedulePolicy, SchedulePlanBody) {
    let h = Hash64::from_u64_word;
    let cap = 1_000_000_000;
    let policy = SchedulePolicy {
        carrier_meter: CarrierMeter::fixture(),
        rate_clock: NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: 0 },
        history_blocks: 256,
        history_bytes_per_block: 1 << 20,
        activation_daa: 1,
        generation: 2,
        purpose_domain: h(10),
        allocation_policy: allocation::tx_policy_id(100, true).unwrap(),
        plan_anchor: h(11),
        max_plan_entries: 4,
        schedule_partition: Resources([4 * cap, 4 * cap, 2, 4, 4 * cap, 2 * cap]),
        credit_lifetime_daa: 100,
        permit_lifetime_slots: 2,
        publication_lead_slots: 1,
        exec_slot_mask: 0x5555_5555_5555_5555,
        max_schedule_slots: 32,
        max_reservation_changes: 8,
        carrier_network: [1; 32],
        flow_cap: Cad1FlowVectorV1::from_array([100_000; 10]),
    };
    let mut phases = [Resources([cap, cap, 1, 1, cap, 0]); 9];
    // Phase zero fits alone. Concurrent exchange would exceed axis two.
    phases[0].0[2] = 2;
    phases[8] = Resources([0, 0, 0, 0, 0, 1 << 24]);
    let body = SchedulePlanBody {
        network: h(2),
        carrier_network: policy.carrier_network,
        policy_generation: policy.generation,
        suite: h(3),
        generation: 4,
        round: 1,
        assignment: h(5),
        cohort_authority: h(6),
        roster: h(7),
        reservation_intent: h(8),
        channel_keys: [1, 2, 3, 4].map(|v| [v; 2592]),
        cuts: [150, 160, 170, 180, 196, 210, 250],
        evidence_until_exclusive_daa: 9000,
        phases,
        limits: ScheduleLimits { max_span: 128, max_entries: 128, max_ready: 16, max_release_message: 484, max_matrix_cells: 1 << 20 },
    };
    (policy, body)
}

fn mass() -> NativeCarriageMassParamsV22 {
    NativeCarriageMassParamsV22::from_consensus_params(&MAINNET_PARAMS)
}

fn projection(entries: u64, bodies: &[&SchedulePlanBody]) -> ScheduleAcceptance {
    let rows = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let sig = vec![i as u8; SIGNATURE_BYTES];
            let bytes = body.encode([sig.as_slice(); 4], [sig.as_slice(); 4]).unwrap();
            (Hash64::from_u64_word(1), i as u32 + 1, Hash64::from_u64_word(i as u64 + 2), bytes)
        })
        .collect();
    ScheduleAcceptance { entries, rows }
}

#[test]
fn borrowed_conflict_roster_requires_every_enrolled_key_in_the_same_seat() {
    let keys = |seats: [u8; 4]| seats.map(|n| MLDSA87VerificationKey::new([n; 2592]));
    let enrolled = keys([1, 2, 3, 4]);
    let coords = Tb1BootstrapPlan::coordinates();
    let check = |holder_keys: &[MLDSA87VerificationKey]| {
        SchedulePlan::match_enrolled_keys(&enrolled, Tb1Roster { coordinates: &coords, holder_keys, f: 1 })
    };
    check(&keys([1, 2, 3, 4])).unwrap();
    assert!(check(&keys([1, 3, 2, 4])).is_err());
    assert!(check(&keys([1, 2, 3, 5])).is_err());
    assert!(check(&enrolled[..3]).is_err());
}

#[test]
fn enrollment_trials_keep_both_signatures_and_share_the_ready_operation_limit() {
    use crate::pq_accounts::auth_limits::{Block, Scheme, rechecks, with_source_preparation};
    let (_, body) = fixture();
    let key = MLDSA87VerificationKey::new([9; 2592]);
    let invalid = vec![0; 8 * SIGNATURE_BYTES];
    let mut meter = Block::default();
    // The invalid seat signature short-circuits channel verification, but
    // both signatures remain reserved. Four pairs plus ten Ready fit.
    with_source_preparation(Some(&mut meter), || {
        for seat in 0..4 {
            assert!(!body.has_enrollment(seat, &key, &invalid));
        }
        rechecks::signatures(10)
    }).unwrap().unwrap();
    assert_eq!(meter.used(), Scheme::MlDsa87.cost().times(18).unwrap());
    let both = [invalid.as_slice(), invalid.as_slice()].concat();
    let exceeds = with_source_preparation(Some(&mut meter), || {
        rechecks::signatures(15).unwrap();
        assert!(!body.has_enrollment(0, &key, &both));
    });
    assert!(exceeds.is_err());
}

#[test]
fn cold_and_live_plans_share_intrinsic_limits_even_without_an_anchor_score() {
    let (policy, body) = fixture();
    let live = |plan: &SchedulePlanBody| SchedulePlan::from_body(plan.clone(), Vec::new(), BLUE, &policy);
    assert_eq!(body.checked_opening(None).unwrap().0, live(&body).unwrap().round());
    assert!(body.checked_opening(Some(body.cuts[0])).is_err());

    let mut duplicate = body.clone();
    duplicate.channel_keys[3] = duplicate.channel_keys[0];
    let mut too_small = body.clone();
    too_small.limits.max_matrix_cells = 79;
    let mut short = body.clone();
    short.limits.max_span = 99;
    for bad in [duplicate, too_small, short] {
        assert!(live(&bad).is_err());
        assert!(bad.checked_opening(None).is_err());
        assert!(bad.checked_opening(Some(BLUE)).is_err());
    }
}

impl SchedulePlan {
    // Reuse the actual plan reader and its overlapping phase limits in
    // tests which populate the state module's private checkpoint rows.
    pub(crate) fn two_publication_plans_for_tests() -> (SchedulePolicy, Vec<Self>) {
        let (mut policy, first) = fixture();
        policy.schedule_partition.0[2] = 4;
        let next = SchedulePlanBody { round: first.round + 1, reservation_intent: Hash64::from_u64_word(9), ..first.clone() };
        let plans = Self::from_projection(projection(4, &[&next, &first]), &policy, BLUE, mass()).unwrap();
        (policy, plans)
    }
}

#[test]
fn retained_plans_share_the_live_calendar_even_for_different_rounds() {
    let (mut policy, first) = fixture();
    let mut next = first.clone();
    next.round += 1;
    next.reservation_intent = Hash64::from_u64_word(9);
    for body in [&first, &next] {
        body.check_candidate(&policy, BLUE, &mass()).unwrap();
    }
    let history = || projection(4, &[&next, &first]);
    let read = |p: &SchedulePolicy| SchedulePlan::from_projection(history(), p, BLUE, mass());
    let error = read(&policy).err().unwrap();
    assert_eq!(error.to_string(), "overlapping SCHEDULE phases exceed partition");
    policy.schedule_partition.0[2] = 4;
    let plans = read(&policy).unwrap();
    assert_eq!(plans.iter().map(|p| p.round().round).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn scan_bound_charges_omitted_rows_and_retransmissions_keep_all_votes() {
    let (policy, body) = fixture();
    let read = |entries, rows: &[&SchedulePlanBody]| SchedulePlan::from_projection(projection(entries, rows), &policy, BLUE, mass());
    assert!(read(5, &[&body]).is_err());
    assert!(read(1, &[&body, &body]).is_err());
    let plans = read(4, &[&body, &body]).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].votes.len(), 16 * SIGNATURE_BYTES);
    assert_eq!(plans[0].votes[8 * SIGNATURE_BYTES], 1);
    let mut conflict = body.clone();
    conflict.reservation_intent = Hash64::from_u64_word(9);
    assert!(read(2, &[&body, &conflict]).is_err());
}

#[test]
fn enrollment_reuse_binds_the_entire_selected_packet_sequence() {
    let (policy, body) = fixture();
    let mut rows = projection(4, &[&body, &body]);
    let plans = SchedulePlan::from_projection(projection(4, &[&body, &body]), &policy, BLUE, mass()).unwrap();
    let plan = &plans[0];
    assert!(plan.matches_retained_votes(&rows).unwrap());
    rows.rows.swap(0, 1);
    assert!(!plan.matches_retained_votes(&rows).unwrap());
    rows.rows.swap(0, 1);
    *rows.rows[1].3.last_mut().unwrap() ^= 1;
    assert!(!plan.matches_retained_votes(&rows).unwrap());
    rows.rows.pop();
    assert!(!plan.matches_retained_votes(&rows).unwrap());
    let mut other = body.clone();
    other.cohort_authority = Hash64::from_u64_word(88);
    assert!(!plan.matches_retained_votes(&projection(4, &[&other, &other])).unwrap());
}

#[test]
fn native_and_retained_readers_agree_on_scan_cost_and_repeated_plans() {
    struct Native(SchedulePlanBody, u64, stage_capacity::Policy);
    impl ConsensusApi for Native {
        fn palw_schedule_plan_blue_at(&self, _: Hash64, _: Hash64) -> io::Result<Option<u64>> {
            Ok(Some(BLUE))
        }
        fn palw_schedule_plan_acceptance(&self, _: Hash64) -> io::Result<Option<ScheduleAcceptance>> {
            Ok(Some(projection(self.1, &[&self.0, &self.0])))
        }
        fn palw_schedule_tb1_capacity(&self) -> Option<&stage_capacity::Policy> {
            Some(&self.2)
        }
        fn palw_schedule_mass_parameters(&self) -> io::Result<NativeCarriageMassParamsV22> {
            Ok(mass())
        }
    }

    let (policy, body) = fixture();
    for entries in [4, 5] {
        let native = Native(body.clone(), entries, stage_capacity::Policy {
            partition: Resources(policy.schedule_partition.0.map(|n| n + 17)),
            ..stage_capacity::TESTNET12_INITIAL_POLICY
        });
        let live = SchedulePlan::read_all(&native, &policy, Hash64::from_u64_word(42));
        let copy = SchedulePlan::from_projection(projection(entries, &[&body, &body]), &policy, BLUE, mass())
            .and_then(|plans| SchedulePlan::bind_capacity(plans, Some(&native.2)));
        if entries == 5 {
            assert!(live.is_err() && copy.is_err());
        } else {
            let (a, b) = (live.unwrap(), copy.unwrap());
            assert_eq!((a.len(), b.len()), (1, 1));
            assert_eq!(a[0].round(), b[0].round());
            assert_eq!(a[0].votes, b[0].votes);
            assert_eq!(a[0].tb1_capacity, Some((native.2.id(), Resources([17; 6]))));
            assert_eq!(a[0].tb1_capacity, b[0].tb1_capacity);
        }
    }
}

#[test]
fn schedule_charges_each_adopted_axis_once_across_all_rounds() {
    let (policy, _) = SchedulePlan::two_publication_plans_for_tests();
    let bind = |capacity: Option<&stage_capacity::Policy>| {
        let (_, plans) = SchedulePlan::two_publication_plans_for_tests();
        SchedulePlan::bind_capacity(plans, capacity)
    };
    assert!(bind(None).is_err());
    let mut adopted = stage_capacity::Policy {
        partition: policy.schedule_partition,
        ..stage_capacity::TESTNET12_INITIAL_POLICY
    };
    let exact = bind(Some(&adopted)).unwrap();
    assert_eq!(exact.len(), 2);
    assert!(exact.iter().all(|p| p.tb1_capacity == Some((adopted.id(), Resources([0; 6])))));
    for axis in 0..6 {
        adopted.partition = policy.schedule_partition;
        adopted.partition.0[axis] -= 1;
        assert!(bind(Some(&adopted)).is_err(), "missing bound on axis {axis}");
    }
}

#[test]
fn schedule_authority_tracks_signed_policy_even_with_identical_resource_limits() {
    let (mut policy, body) = fixture();
    policy.schedule_partition = Resources([1; 6]);
    let bind = |stage: &stage_capacity::Policy| {
        // Isolate profile binding from the separate phase and wire checks.
        let plan = SchedulePlan::from_body(body.clone(), Vec::new(), BLUE, &policy).unwrap();
        SchedulePlan::bind_capacity(vec![plan], Some(stage)).unwrap().remove(0)
    };
    let legacy = stage_capacity::TESTNET12_INITIAL_POLICY;
    let adopted = stage_capacity::Policy { original_window: true, ..legacy.clone() };
    let old = bind(&legacy);
    let next = bind(&adopted);
    let room = legacy.partition.subtract(policy.schedule_partition).unwrap();
    assert_eq!(old.tb1_capacity, Some((legacy.id(), room)));
    assert_eq!(next.tb1_capacity, Some((adopted.id(), room)));
    assert_ne!(old.tb1_capacity, next.tb1_capacity);
    assert_eq!(old.round(), next.round());
    assert!(bind(&stage_capacity::Policy { authenticated_handover: false, ..legacy }).tb1_capacity.is_none());
}
