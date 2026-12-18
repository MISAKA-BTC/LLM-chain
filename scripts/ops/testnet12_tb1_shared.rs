//! Capacity only. Work is charged once per duty, while BMR1 tags the same
//! principal. No real assignment, state transition, owner consent or signing.
use crate::testnet12_mad2_native::check;
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_bmr1::{Purpose, Source},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwChainStateV2, PalwRcoreGateV1::Work, palw_accuser_exposure_v1, palw_bond_accuser_reserve_v1, palw_bond_committed_raw_v1,
        palw_bond_off_ceiling_raw_v1, palw_rcore_gate_room_split_of_v1, palw_rcore_gate_room_v1,
    },
    palw_tb1::{
        common_rebootstrap::authorized_ruleset,
        common_role::{CommonRoleSeat, funded_common_candidates},
    },
    palw_user_views_v1::palw_bond_key_text_v1 as name,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MAD2: u64 = 20_165_333_013;
// Same illustrative amount as testnet12_tb1_initial_review.py, not a policy minimum.
const TB1: u64 = 100_000_000;

pub(super) fn review(p: &Params, state: &PalwChainStateV2, s: &Value, committee: &BTreeSet<String>) -> Value {
    let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
    let policy = &bundle.state;
    let depth = p.palw_settled_anchor_depth;
    let daa = state.last_point().unwrap().daa_score;
    let next = s["cp"]["nowDaa"].as_u64().unwrap();
    assert!(p.palw_tb1_common_roles_active_at(daa) && p.palw_common_recovery_active_at(daa));
    assert!(state.tb1_common_initial_recovery().unwrap().is_none());
    let rules = authorized_ruleset(p).unwrap();
    let raw = include_bytes!("../../docs/evidence/palw/testnet12-tb1-successor-public/candidate-bindings.json");
    check(raw, "232d7121f9c9b378747583e8e104f632a63bb19a039f85c48e8bb1fa7e5ee841");
    check(
        include_bytes!("../../docs/evidence/palw/testnet12-mad2-service-seats-public.json"),
        "d87b7d09654c1cce7e19abb7eafbd4a84a64edbc8129c83cb22c65f5c028b434",
    );
    let roster: Value = serde_json::from_slice(raw).unwrap();
    let coins: BTreeMap<_, _> = s["coins"]["outpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["outpoint"].as_str().unwrap(), c["amount"].as_u64().unwrap()))
        .collect();
    let candidates = |amount| {
        funded_common_candidates(p, state, amount, 4096, |o| coins.get(format!("{}:{}", o.transaction_id, o.index).as_str()).copied())
            .unwrap()
    };
    let pool = candidates(MAD2 + TB1);
    let mut roster_seats = Vec::new();
    let mut keys = Vec::new();
    let mut used = BTreeSet::new();
    let mut last = None;
    let mut seats = Vec::new();
    for (i, row) in roster["seats"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["seat"], i);
        let key = format!("{}:{}", row["transactionId"].as_str().unwrap(), row["index"].as_u64().unwrap());
        assert!(committee.contains(&key) && used.insert(key.clone()));
        let seat = pool.iter().find(|x| name(&x.bond) == key).unwrap();
        assert_eq!(json!(seat.operator), row["operator"]);
        assert!(last.is_none_or(|op| op < seat.operator));
        last = Some(seat.operator);
        roster_seats.push(*seat);
        keys.push(serde_json::from_value::<Hash64>(row["keyCommitment"].clone()).unwrap());
        let k = seat.bond;
        let collateral = state.bond(&k).unwrap().collateral;
        let src =
            state.bmr1_source_checked_v1(k).unwrap().unwrap_or(Source { funding: k, owner: seat.operator, reserved: 0, sequence: 0 });
        let free = collateral.checked_sub(src.reserved).unwrap();
        let mut clocks = Vec::new();
        for t in [daa, next] {
            let committed = palw_bond_committed_raw_v1(state, policy, &k, t, depth);
            let off = palw_bond_off_ceiling_raw_v1(state, policy, &k, t, depth);
            let room = |added: u64| {
                u64::try_from(palw_rcore_gate_room_split_of_v1(
                    collateral,
                    policy.fp_max_exposure_ratio_permille(),
                    committed.checked_add(added.into()).unwrap(),
                    off,
                    palw_bond_accuser_reserve_v1(policy, t),
                    palw_accuser_exposure_v1(state, &k),
                    Work,
                ))
                .unwrap()
            };
            assert_eq!(u128::from(room(0)), palw_rcore_gate_room_v1(state, policy, &k, t, depth, Work));
            let cap = room(0).min(free);
            if t == daa {
                assert!(candidates(cap).contains(seat));
                assert!(!candidates(cap.checked_add(1).unwrap()).contains(seat));
            }
            let mad = (Hash64::from_u64_word(1), MAD2);
            let tb = (Hash64::from_u64_word(2), TB1);
            for order in [[mad, tb], [tb, mad]] {
                let mut funding = src;
                let mut added = 0;
                for (id, value) in order {
                    assert!(room(added) >= value);
                    let (after, lot) = funding.reserve(collateral, id, Purpose::CommonService, value, None).unwrap();
                    assert!(state.bmr1_lot_checked_v1(k, lot.index).unwrap().is_none());
                    assert_eq!((lot.index, lot.owner, lot.funding, lot.remaining), (funding.sequence + 1, seat.operator, k, value));
                    funding = after;
                    added += value;
                }
                assert_eq!(funding.reserved, src.reserved + MAD2 + TB1);
                assert_eq!(funding.sequence, src.sequence + 2);
                assert!(
                    funding.reserve(collateral, Hash64::from_u64_word(3), Purpose::CommonService, free - added + 1, None).is_err()
                );
            }
            let left = room(MAD2 + TB1).min(free - MAD2 - TB1);
            assert_eq!(left, cap - MAD2 - TB1);
            clocks
                .push(json!({"daa":t,"committedSompi":committed,"offCeilingSompi":off,"workRoomSompi":room(0),"remainingSompi":left}));
        }
        seats.push(json!({"tb1Seat":i,"bond":key,"collateralSompi":collateral,"reservedSompi":src.reserved,"sequence":src.sequence,"clocks":clocks}));
    }
    assert_eq!(&used, committee);
    let seats4 = roster_seats.try_into().unwrap();
    let keys4 = keys.try_into().unwrap();
    let baseline = preview(p, state, &coins, seats4, keys4, TestClock::Capacity);
    let paid = preview(p, state, &coins, seats4, keys4, TestClock::Paid);
    let wide = preview(p, state, &coins, seats4, keys4, TestClock::DoubleBlue);
    let compact = preview(p, state, &coins, seats4, keys4, TestClock::Compact);
    let sampled = preview(p, state, &coins, seats4, keys4, TestClock::Sampled);
    let ready = preview(p, state, &coins, seats4, keys4, TestClock::Ready);
    let dense = preview(p, state, &coins, seats4, keys4, TestClock::Dense);
    let lead = preview(p, state, &coins, seats4, keys4, TestClock::Lead);
    json!({"leadPreview":lead,"densePreview":dense,"selectedBodyBounds":body_bounds(p),"readyPreview":ready,"sampledPreview":sampled,"compactPreview":compact,"preview":baseline,"paidPreview":paid,"doubleBluePreview":wide,"ruleset":rules,"mad2Sompi":MAD2,"illustrativeTb1Sompi":TB1,"perSeatSompi":MAD2+TB1,
        "ordersPerClock":2,"seats":seats,"actualReservations":0})
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TestClock {
    Capacity,
    Paid,
    DoubleBlue,
    Compact,
    Sampled,
    Ready,
    Dense,
    Lead,
}

/// Serialization envelopes, not admissible transactions. The body validator
/// requires one coinbase and >= 1 input on each other transaction. With the
/// shipped output-class check even the EVM lock is only 108 bytes.
fn body_bounds(p: &Params) -> Value {
    use kaspa_consensus_core::{
        config::params::PqEnforcementMode,
        constants::TRANSIENT_BYTE_TO_MASS_FACTOR,
        mass::transaction_estimated_serialized_size,
        palw_exec_v2_anchor::PALW_EXEC_V2_ANCHOR_MAX_TRAILER_BYTES,
        palw_execution_lane_v1::PALW_EXEC_MAX_BONDS_PER_MERGESET_V1,
        palw_state_v2::PALW_V2_COINBASE_EXTRA_OUTPUTS_BOUNDED,
        subnets::SUBNETWORK_ID_COINBASE,
        tx::{ScriptPublicKey, Transaction, TransactionInput, TransactionOutput},
    };
    assert!(matches!(p.pq_enforcement, PqEnforcementMode::Consensus));
    assert!(p.palw_validator_payout_bounds_declared());
    assert_eq!((p.max_block_mass, TRANSIENT_BYTE_TO_MASS_FACTOR), (500_000, 4));
    let merges = p.mergeset_size_limit_history().upper_bound();
    let outputs = (2 * merges + 1 + PALW_V2_COINBASE_EXTRA_OUTPUTS_BOUNDED) as usize + PALW_EXEC_MAX_BONDS_PER_MERGESET_V1;
    let payload = p.max_coinbase_payload_len + PALW_EXEC_V2_ANCHOR_MAX_TRAILER_BYTES;
    assert_eq!((merges, outputs, payload), (180, 482, 792));
    let outputs_vec = vec![TransactionOutput::new(1, ScriptPublicKey::from_vec(0, vec![0; 108])); outputs];
    let coin = Transaction::new(0, vec![], outputs_vec, 0, SUBNETWORK_ID_COINBASE, 0, vec![0; payload]);
    let mut tx = Transaction::default();
    tx.inputs.push(TransactionInput::new(Default::default(), vec![], 0, 0));
    assert!(!tx.is_coinbase());
    let base = transaction_estimated_serialized_size(&tx);
    let limit = p.max_block_mass / TRANSIENT_BYTE_TO_MASS_FACTOR;
    let count = (limit / base) as usize;
    let mut body = vec![tx; count + 1];
    body[0] = coin;
    body[1].payload.resize((limit % base) as usize, 0);
    let bytes = borsh::to_vec(&body).unwrap().len();
    assert_eq!((base, count, bytes), (178, 702, 202_272));
    json!({"minimumEstimatedNonCoinbase":base,"maxNonCoinbaseCount":count,"maxOutputScript":108,
        "coinbaseOutputs":outputs,"coinbasePayload":payload,"vectorBorsh":bytes})
}

// Unsigned historical preview only. The synthetic anchor, suite and non-PANEL
// policies are not valid operational inputs. Never emit a request or signature.
fn preview(p: &Params, state: &PalwChainStateV2, coins: &BTreeMap<&str, u64>, seats: [CommonRoleSeat; 4], keys: [Hash64; 4], test_clock: TestClock) -> Value {
    use kaspa_consensus_core::{
        palw_gc2::capacity_v1::CapacityAnchorV1,
        palw_tb1::{
            common_rebootstrap::{CommonRecovery, KEY_BOUND_BODY_LEN, preview_request},
            common_role::CommonRoleTerms,
            mad2_first::FirstEnrollmentV1,
            panel_reply_carrier::replay_policy_id,
            rebootstrap::{RecoveryPlan, RecoveryRound},
        },
        tx::TransactionOutpoint,
    };
    let raw = include_bytes!("../../docs/evidence/palw/testnet12-tb1-predecessor-public.json");
    check(raw, "324b91c4b6117adfd9e7310c2e30d5f4c1cb7d514e0bb174eb502167d7946380");
    let original: Value = serde_json::from_slice(raw).unwrap();
    let manifest: Vec<u8> = original["planBorshHex"]
        .as_str()
        .unwrap()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    assert_eq!(manifest.len(), 10520);
    let pt = state.last_point().unwrap();
    let (d, b) = (pt.daa_score + 1, pt.blue_score + 1);
    let stage = FirstEnrollmentV1::new(
        p,
        d,
        CapacityAnchorV1 { block: pt.block, daa_score: pt.daa_score, blue_score: pt.blue_score, palw_state: state.state_root() },
    )
    .unwrap();
    let mut configured = p.clone();
    configured.install_mad2_first_activation(stage).unwrap();
    assert_eq!(authorized_ruleset(p), authorized_ruleset(&configured));
    let profile = kaspa_consensus_core::palw_tb1::mad2_first::carrier_profile(&configured, d).unwrap();
    assert_eq!(profile.service_bond_sompi, MAD2);
    let overlapping = RecoveryPlan {
        suite: Hash64::from_u64_word(4),
        roster: CommonRecovery::roster(&seats),
        rounds: std::array::from_fn(|i| RecoveryRound {
            vss_and_freeze_blue: [32, 96, 128, 160, 192, [216, 320, 352][i]].map(|offset| b + offset),
            release_from_daa: d + [90, 140, 160][i],
            deadline_exclusive_daa: d + 256,
            freeze_policy: if i == 1 { replay_policy_id(1) } else { Hash64::from_u64_word(5 + i as u64) },
        }),
    };
    // Both axes are added. Keep PANEL publication before EXEC, ROLE
    // publication after EXEC freeze, and DAA release windows disjoint.
    let mut plan = overlapping.clone();
    // Fixed before replay. Compare the capacity-only baseline to a clock
    // with two selected edges per DAA and no assumption of a longer Final window.
    // Compare the same DAA and funding terms at four Blue units per
    // DAA. Only the synthetic offsets change. Never rescale selected scores.
    let paid = test_clock != TestClock::Capacity;
    let scale = if test_clock == TestClock::DoubleBlue { 2 } else { 1 };
    // Shorten only VSS preparation to 64+24+24+24 Blue. Keep every
    // Ready, freeze, DAA, carrier and funding constraint of Paid unchanged.
    // Diagnostic only. On the 31563..31822 trace, 858 Blue per 259
    // DAA suggests about 3.31 Blue per DAA. Place closes at the floors
    // of 195, 204 and 304 times that rate. Do not move release, expiry,
    // Final, funding, complaint or handover DAA bounds.
    let sampled = matches!(test_clock, TestClock::Sampled | TestClock::Ready | TestClock::Dense | TestClock::Lead);
    let schedule = if sampled {
        [
            ([485, 549, 573, 597, 621, 645], 198, 205),
            ([56, 120, 144, 168, 192, 675], 207, 215),
            ([846, 910, 934, 958, 982, 1006], 312, 344),
        ]
    } else if test_clock == TestClock::Compact {
        [
            ([232, 296, 320, 344, 368, 392], 198, 205),
            ([56, 120, 144, 168, 192, 410], 207, 215),
            ([448, 512, 536, 560, 584, 608], 312, 344),
        ]
    } else if paid {
        [
            ([208, 272, 304, 336, 368, 392], 198, 205),
            ([32, 96, 128, 160, 192, 410], 207, 215),
            ([424, 488, 520, 552, 584, 608], 312, 344),
        ]
    } else { [
        ([208, 272, 304, 336, 368, 392], 136, 168),
        ([32, 96, 128, 160, 192, 544], 184, 216),
        ([408, 472, 504, 536, 568, 592], 232, 264),
    ] };
    for (i, (round, (offsets, begin, end))) in plan.rounds.iter_mut().zip(schedule).enumerate() {
        // Same total scan bound. Compare 56/24/24/32 with 64/24/24/24
        // for a full Ready broadcast. Neither case guarantees that all
        // complaint paths fit on a future selected chain.
        let mut offsets = offsets;
        if test_clock == TestClock::Ready {
            for cut in &mut offsets[1..4] {
                *cut -= 8;
            }
        }
        if matches!(test_clock, TestClock::Dense | TestClock::Lead) {
            // Keep Ready, freeze and all DAA terms fixed. Allow 80/28/28/28
            // Blue for 48/16/16/16 distinct records, still one per child.
            // The first successor can only activate at DAA +368. Of the
            // observed 368-DAA spans, the largest used 1347 Blue. Keep
            // two positions after activation, rounding 1347+2-1218 up to 136.
            if test_clock == TestClock::Lead && i == 1 {
                offsets[4] = 136 + 164;
            }
            let end = offsets[4];
            offsets[..4].copy_from_slice(&[end - 164, end - 84, end - 56, end - 28]);
        }
        round.vss_and_freeze_blue = offsets.map(|n| b + n * scale);
        round.release_from_daa = d + begin;
        round.deadline_exclusive_daa = d + end;
    }
    // One observing child and four binding positions strictly before
    // the first VSS cut. Probe both sides of the same native bound.
    let last_blue = plan.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min().unwrap() - 6;
    let mut terms = CommonRoleTerms {
        next_suite: plan.suite,
        next_schedule: CommonRecovery::schedule(&plan),
        service_from_daa: d + 16,
        service_until_exclusive: d + if paid { 368 } else { 288 },
        evidence_until_exclusive: d + 512,
        exposure_sompi: TB1,
        max_candidates: 4,
    };
    let fits = |n| {
        let t = CommonRoleTerms { max_candidates: n, ..terms.clone() };
        t.check_candidate_storage(p).is_ok() && t.check_release_storage_at(p, d).is_ok()
    };
    // The inventory query limit 4096 does not grant an evidence reservation.
    let (mut lo, mut hi) = (4, 4097);
    assert!(fits(lo));
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if fits(mid) { lo = mid } else { hi = mid }
    }
    terms.max_candidates = lo;
    let mut continuation = Value::Null;
    if sampled || test_clock == TestClock::Compact {
        use kaspa_consensus_core::palw_tb1::common_role::handover::ScheduleOpening;
        let mut template = ScheduleOpening { rounds: plan.rounds.clone(), blue_stride: if sampled { 1218 } else { 736 }, daa_stride: 368 };
        template.rounds[2].freeze_policy = Hash64::default();
        let opening = template.next().unwrap();
        let successor = CommonRoleTerms {
            next_schedule: opening.commitment(),
            service_from_daa: d + 368,
            service_until_exclusive: d + 736,
            evidence_until_exclusive: d + 880,
            ..terms.clone()
        };
        let (second, second_terms) = opening.successor(&successor).unwrap();
        assert!(second.successor(&second_terms).is_some());
        assert!(second.successor(&successor).is_none());
        plan.rounds[2].freeze_policy = successor.policy_root();
        terms.next_schedule = CommonRecovery::schedule(&plan);
        let bytes = borsh::to_vec(&opening).unwrap();
        assert_eq!(bytes.len(), 400);
        continuation = json!({
            "originDaa":d, "originBlue":b, "initialPolicies":plan.rounds.each_ref().map(|r| r.freeze_policy),
            "openingHex":bytes.iter().map(|v| format!("{v:02x}")).collect::<String>(),
            "terms":{"next_suite":successor.next_suite,"next_schedule":successor.next_schedule,
                "service_from_daa":successor.service_from_daa,"service_until_exclusive":successor.service_until_exclusive,
                "evidence_until_exclusive":successor.evidence_until_exclusive,"exposure_sompi":successor.exposure_sompi,
                "max_candidates":successor.max_candidates}
        });
    }
    let request = CommonRecovery {
        genesis: p.genesis.hash,
        ruleset: authorized_ruleset(p).unwrap(),
        predecessor: p.palw_tb1_bootstrap_plan_at(d).unwrap(),
        generation: 1,
        stable_anchor: Hash64::from_u64_word(7),
        valid_from_daa: d,
        deadline_exclusive_daa: d + 16,
        plan,
        terms,
        seats,
    };
    let packet = |req: &CommonRecovery| {
        let mut data = borsh::to_vec(req).unwrap();
        data.extend(borsh::to_vec(&keys).unwrap());
        assert_eq!(data.len(), KEY_BOUND_BODY_LEN);
        data.extend(&manifest);
        data
    };
    let input = packet(&request);
    let read = |o: &TransactionOutpoint| coins.get(format!("{}:{}", o.transaction_id, o.index).as_str()).copied();
    let mut ids = BTreeSet::new();
    let latest_open = request.plan.rounds[0].release_from_daa - 1;
    let panel = request.plan.rounds[1].release_from_daa;
    let mut limits = BTreeSet::new();
    for params in [p, &configured] {
        let clock = params.palw_winner_court_clock.unwrap();
        let policy = params.palw_post_final_policy_at(latest_open).unwrap();
        let terms = policy.terms(latest_open, clock, policy.max_reward_sompi).unwrap();
        assert_eq!(panel <= terms.last_final_daa, paid);
        let hard = terms.latest_adjudication_daa(clock).unwrap();
        assert!(terms.fits(latest_open, terms.last_final_daa + 1, hard, clock));
        assert!(!terms.fits(latest_open, terms.last_final_daa, hard, clock));
        assert!(!terms.fits(latest_open, terms.last_final_daa + 1, hard - 1, clock));
        limits.insert((terms.last_final_daa - latest_open, hard - latest_open));
        let mut clash = request.clone();
        clash.plan = overlapping.clone();
        clash.terms.next_schedule = CommonRecovery::schedule(&clash.plan);
        use kaspa_consensus_core::palw_tb1::stage_capacity::{Allocation, AllocationRefusal};
        assert!(matches!(
            Allocation::review(params, state, clash.assignment(), &clash.plan, b, d, clash.terms.evidence_until_exclusive).unwrap(),
            Err(AllocationRefusal::SharedResources)
        ));
        assert!(preview_request(&packet(&clash), params, state, Some((d, b)), read).is_err());
        for clock in [(d, b), (d + 15, last_blue)] {
            if let Err(reason) = kaspa_consensus_core::palw_tb1::stage_capacity::Allocation::review(
                params,
                state,
                request.assignment(),
                &request.plan,
                clock.1,
                clock.0,
                request.terms.evidence_until_exclusive,
            )
            .unwrap()
            {
                panic!("clock {clock:?} with {lo} candidates: {}", reason.reason())
            }
            let (accepted, id) = preview_request(&input, params, state, Some(clock), read).unwrap();
            assert_eq!(accepted.assignment(), request.assignment());
            ids.insert(id);
        }
        for clock in [(d - 1, b), (d + 16, b), (d, b - 1), (d, last_blue + 1)] {
            assert!(preview_request(&input, params, state, Some(clock), read).is_err());
        }
        for seat in seats {
            assert!(preview_request(&input, params, state, Some((d, b)), |o| if *o == seat.bond.0 { None } else { read(o) }).is_err());
        }
        let mut wrong = request.clone();
        wrong.ruleset = Default::default();
        assert!(preview_request(&packet(&wrong), params, state, Some((d, b)), read).is_err());
        let mut wrong = request.clone();
        wrong.terms.max_candidates = 4;
        assert!(preview_request(&packet(&wrong), params, state, Some((d, b)), read).is_err());
        let mut wrong = request.clone();
        wrong.terms.exposure_sompi = u64::MAX;
        assert!(preview_request(&packet(&wrong), params, state, Some((d, b)), read).is_err());
    }
    assert_eq!(ids.len(), 1);
    assert_eq!(limits.len(), 1);
    let (width, hard) = limits.pop_first().unwrap();
    let policy = p.palw_tb1_stage_capacity_policy().unwrap();
    let mut rounds = json!({});
    let mut phases = json!({});
    for (i, purpose) in ["EXEC", "PANEL", "ROLE"].iter().enumerate() {
        let r = &request.plan.rounds[i];
        rounds[*purpose] = json!({"vssAndFreezeBlue":r.vss_and_freeze_blue.map(|x|x-b),
            "releaseFromDaa":r.release_from_daa-d,"deadlineExclusiveDaa":r.deadline_exclusive_daa-d});
        phases[*purpose] = json!(policy.phases[i]);
    }
    let mut result = json!({"paidLimits":{"finalDaa":width,"adjudicationDaa":hard,"panelCanOpenByLatestFinal":paid},
        "serviceUntilExclusive":request.terms.service_until_exclusive-d,"syntheticSchedule":true,"relativeRounds":rounds,"stagePolicy":policy.id(),"phases":phases,"partition":policy.partition,"actualAnchorChecked":false,"sameRulesetAndApprovalId":true,
        "maxCandidatesWithin4096":lo,"profilesChecked":2,"positiveCases":4,"negativeCases":24,"overlapRejected":true});
    if !continuation.is_null() {
        result["continuation"] = continuation;
    }
    result
}
