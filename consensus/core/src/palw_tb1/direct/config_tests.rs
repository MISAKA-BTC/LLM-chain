use super::*;
use crate::{
    config::params::{DEVNET_PARAMS, MAINNET_PARAMS},
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::common_keys::channel_commitment,
};
use kaspa_hashes::blake2b_512_address_payload;
use libcrux_ml_dsa::ml_dsa_87;

fn h(v: u64) -> Hash64 {
    Hash64::from_u64_word(v)
}
fn config() -> Config {
    Config {
        version: 1,
        generation: 1,
        successor_until_exclusive: 500,
        successor_evidence_until_exclusive: 700,
        policy: h(31),
        suite: h(32),
        open_daa: 21,
        start_until_exclusive: 50,
        service_until_exclusive: 250,
        evidence_until_exclusive: 500,
        exposure_sompi: 100,
        cumulative_cap: 400,
        max_candidates: 8,
        fault_bound: 1,
        common_management: true,
        seats: std::array::from_fn(|i| Seat {
            index: i as u32,
            owner: h(1 + i as u64),
            operator: h(5 + i as u64),
            keys: std::array::from_fn(|k| h(10 + (i * 4 + k) as u64)),
            payer: h(40 + i as u64),
            fee_cap: 100,
        }),
        rounds: std::array::from_fn(|i| RecoveryRound {
            vss_and_freeze_blue: [100, 101, 102, 103, 104, 108 + i as u64],
            release_from_daa: 100 + i as u64 * 32,
            deadline_exclusive_daa: 120 + i as u64 * 32,
            freeze_policy: if i == 1 { super::super::panel_reply_carrier::replay_policy_id(1) } else { h(99 + i as u64) },
        }),
    }
}
fn positions(c: &Config) -> [CommonRoleSeat; 4] {
    std::array::from_fn(|i| CommonRoleSeat {
        operator: c.seats[i].operator,
        bond: PalwBondKeyV2(TransactionOutpoint::new(h(78), c.seats[i].index)),
    })
}
#[test]
fn no_preset_activates_direct_service_or_reorders_the_four_seats() {
    let c = config();
    c.validate().unwrap();
    assert_eq!(borsh::to_vec(&c).unwrap().len(), 2432);
    assert_eq!(
        Config::rules_id().to_string(),
        "3df573c325347207ec35cfe63d6a4e980c259852e73344408bd90aff282c32648a90d03601eff9a3492e779f8095b4b152f8c6db615ef340f6f2e699e2b91d30"
    );
    let seats = positions(&c);
    let assignment = c.assignment_with_plan(h(10), h(11), &seats, &c.plan(&seats));
    assert_ne!(assignment, c.assignment_with_plan(h(11), h(10), &seats, &c.plan(&seats)));
    let mut changed = c.clone();
    changed.seats.swap(1, 2);
    assert_ne!(c.id(), changed.id());
    assert_ne!(c.scope(assignment, 0), changed.scope(assignment, 0));
    assert_ne!(c.scope(assignment, 0), c.scope(assignment, 1));
    assert!(Config::selected(&MAINNET_PARAMS).is_err());
    let mut wrong = DEVNET_PARAMS;
    wrong.palw_tb1_direct = Some(Box::new(c));
    assert!(Config::selected(&wrong).is_err());
    assert!(wrong.palw_tb1_bootstrap_plan_at(u64::MAX - 1).is_none());
    assert!(super::super::common_rebootstrap::authorized_ruleset(&wrong).is_none());
}
#[test]
fn reject_duplicate_members_or_channels_invalid_start_window_and_budget_overflow() {
    for bad in 0..10 {
        let mut c = config();
        match bad {
            0 => c.seats[0].owner = c.seats[2].operator,
            1 => c.seats[2].keys[2] = c.seats[3].keys[0],
            2 => c.seats[3].index = 0,
            3 => c.cumulative_cap -= 1,
            4 => c.seats[1].fee_cap = u64::MAX,
            5 => c.start_until_exclusive = c.open_daa,
            6 => c.rounds[1].freeze_policy = h(1),
            7 => c.service_until_exclusive = c.evidence_until_exclusive,
            8 => c.generation = 2,
            _ => c.seats[2].payer = Hash64::default(),
        }
        assert!(c.validate().is_err(), "{bad}");
    }
}
#[test]
fn direct_seven_proofs_cannot_be_replayed_as_another_seat_or_an_ordinary_intent() {
    let keys: Vec<_> = (1u8..=7).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect();
    let public = |i: usize| -> &[u8; 2592] { keys[i].verification_key.as_slice().try_into().unwrap() };
    let mut c = config();
    let first = &mut c.seats[0];
    first.owner = palw_operator_id_v2(public(0));
    first.operator = palw_operator_id_v2(public(1));
    first.keys = std::array::from_fn(|i| channel_commitment(public(2 + i)));
    first.payer = blake2b_512_address_payload(public(6));
    c.validate().unwrap();
    let seats = positions(&c);
    let assignment = c.assignment_with_plan(h(111), h(222), &seats, &c.plan(&seats));
    let fee = |i| succession::Fee { input: TransactionOutpoint::new(h(98), i), cap: 50 };
    let a = Application {
        scope: c.scope(assignment, 0),
        participant: seats[0],
        keys: c.seats[0].keys,
        mandate: succession::Mandate {
            payer: c.seats[0].payer,
            join: fee(1),
            registration: fee(2),
            total_cap: 100,
            until_exclusive_daa: c.start_until_exclusive,
        },
    };
    check_app(&c, &seats, assignment, 0, &a).unwrap();
    for other in [1, 4, usize::MAX] {
        assert!(check_app(&c, &seats, assignment, other, &a).is_err());
    }
    let body = register_message(&a);
    let mut raw = body.clone();
    for (i, d) in DOMAINS.into_iter().enumerate() {
        if i != 0 {
            raw.extend_from_slice(public(i));
        }
        raw.extend_from_slice(ml_dsa_87::sign(&keys[i].signing_key, &body, d, [7; 32]).unwrap().as_slice());
    }
    assert!(framed(&raw));
    verify_registration_payload(&a, public(0), &raw).unwrap();
    assert!(a.verify_signers(public(0), &raw, succession::domains(false)).is_err());
    assert!(verify_registration_payload(&a, public(0), &raw[..raw.len() - 1]).is_err());
    let mut alternate = a.clone();
    alternate.mandate.total_cap += 1;
    assert!(check_app(&c, &seats, assignment, 0, &alternate).is_err());
    *raw.last_mut().unwrap() ^= 1;
    assert!(verify_registration_payload(&a, public(0), &raw).is_err());
    assert!(framed(&start_payload(assignment, [h(1), h(2), h(3), h(4)])));
}
