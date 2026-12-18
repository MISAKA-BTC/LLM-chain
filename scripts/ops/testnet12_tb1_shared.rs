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
    palw_tb1::{common_rebootstrap::authorized_ruleset, common_role::funded_common_candidates},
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
    json!({"ruleset":rules,"mad2Sompi":MAD2,"illustrativeTb1Sompi":TB1,"perSeatSompi":MAD2+TB1,
        "ordersPerClock":2,"seats":seats,"actualReservations":0})
}
