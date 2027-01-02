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

#[test]
fn direct_registration_requires_real_selected_history_and_matching_rules() {
    use crate::{
        api::ConsensusApi,
        block::Block,
        config::genesis::PALW_T12_GENESIS,
        errors::consensus::{ConsensusError, ConsensusResult},
        header::Header,
    };
    use std::sync::Arc;
    struct History(Vec<(Arc<Header>, Hash64)>);
    impl ConsensusApi for History {
        fn get_header(&self, id: Hash64) -> ConsensusResult<Arc<Header>> {
            self.0.iter().find(|(head, _)| head.hash == id).map(|(head, _)| head.clone()).ok_or(ConsensusError::MissingData(id))
        }
        fn get_selected_parent_hash(&self, id: Hash64) -> ConsensusResult<Hash64> {
            self.0.iter().find(|(head, _)| head.hash == id).map(|(_, p)| *p).ok_or(ConsensusError::MissingData(id))
        }
        fn is_chain_ancestor_of(&self, ancestor: Hash64, mut block: Hash64) -> ConsensusResult<bool> {
            while block != ancestor && block != Hash64::default() {
                block = self.get_selected_parent_hash(block)?;
            }
            Ok(block == ancestor)
        }
    }
    let base = Block::from(&PALW_T12_GENESIS);
    let mut history = History(vec![]);
    let mut extend = |parent, blue, daa| {
        let mut head = (*base.header).clone();
        head.blue_score = blue;
        head.daa_score = daa;
        head.parents_by_level = if parent == Hash64::default() { vec![] } else { vec![vec![parent]] }.try_into().unwrap();
        head.finalize();
        let id = head.hash;
        history.0.push((Arc::new(head), parent));
        id
    };
    let origin = extend(Hash64::default(), 4, 4);
    let one = extend(origin, 5, 4);
    let two = extend(one, 6, 4);
    let jumped = extend(one, 18, 6);
    let stalled = extend(two, 7, 4);
    let three = extend(two, 7, 5);
    let four = extend(three, 8, 5);
    let other = extend(origin, 6, 4);
    let mut c = config();
    let legacy = c.id();
    assert!(c.registration_cut(&history, three, origin).is_err());
    c.version = AUTHENTICATED;
    c.validate().unwrap();
    assert_ne!(c.id(), legacy);
    assert_eq!(
        c.registration_rules().to_string(),
        "4ee44936fef167aa3b19b154aca72c147f84bece302bfc69b0b6ffac6fbbd5f0121fea3f5a7e42894e4888feaf2cdd66aca8ecfe7a63b93e5007842cdf69bca2"
    );
    assert!(!c.registration_cut(&history, jumped, origin).unwrap().1);
    assert!(!c.registration_cut(&history, stalled, origin).unwrap().1);
    assert_eq!(c.registration_cut(&history, three, origin).unwrap(), (origin, true));
    assert_eq!(c.registration_cut(&history, four, origin).unwrap(), (one, true));
    assert!(!c.registration_cut(&history, four, other).unwrap().1);
    assert!(c.registration_cut(&history, four, h(500)).is_err());
    history.0[6].1 = other;
    assert!(c.registration_cut(&history, four, origin).is_err());
    c.version = 3;
    assert!(c.validate().is_err());
}

#[test]
fn carriage_is_a_distinct_genesis_contract_and_never_a_w10_extension() {
    use crate::palw_tb1::{
        carriage::Rules,
        carriage_genesis::{check, commitment, decode},
    };
    let mut c = config();
    let r = Rules {
        version: 1,
        origin_ms: 10000,
        interval_ms: 1000,
        slot_limit: 48000,
        order: [2, 0, 1, 3],
        max_faults: 1,
        quorum: 3,
        max_skew_ms: 10,
        signature_ms: 35,
        propagation_ms: 50,
        verification_ms: 20,
    };
    assert_eq!(borsh::to_vec(&r).unwrap().len(), 64);
    assert_eq!(
        r.id().to_string(),
        "1d13c704b34fc451267d193b5e484e4f43a4cd1ba8db8d9bf667b3bde1f39f0d2eca59ccdf3e5020f9e83b7070155f7b0a4c7f90fa96675babbd088ed23f15f9"
    );
    assert!(decode(b"MSKPDW11", &borsh::to_vec(&(&c, r)).unwrap()).is_err());
    c.version = AUTHENTICATED;
    let raw = borsh::to_vec(&(&c, r)).unwrap();
    assert!(decode(b"MSKPDW10", &raw).is_err());
    assert!(decode(b"MSKPDV11", &raw).is_err());
    assert!(decode(b"MSKPDW11", &raw[..2432]).is_err());
    assert_eq!(decode(b"MSKPDW11", &raw).unwrap().1, Some(r));
    assert!(decode(b"MSKPDW12", &raw).is_err());
    for (version, interval_ms, expected) in [
        (2, 1000, "a97b5f7fa04904bcd03bd8f35aa1ae4fb6fbbefbe0e3ec576fc8c9f64b9190ecd17198ba3928e6a25f2464efd5275e222d5d82c75207c3b5abb730ae0e9be543"),
        (3, 2000, "97e511a05701454355a9d895bc2a1cb421d3f7665042b760fb3765e3ca90312b9128ed4253265859226e9c742af16e2013ee1b97496268ac2301bd9cfc08b312"),
    ] {
        let next = Rules { version, interval_ms, ..r };
        let bytes = borsh::to_vec(&(&c, next)).unwrap();
        assert_eq!(next.id().to_string(), expected);
        assert_eq!(decode(b"MSKPDW12", &bytes).unwrap().1, Some(next));
        assert!(decode(b"MSKPDW11", &bytes).is_err());
    }
    for (version, interval_ms, expected) in [
        (4, 1000, "144fecd33a1a22db5a1d08ec36fbf90c9c6cbc7a50448197eb136ff000380f31c23bc27617b8e8dd3990590ab28eada7cc95175e0cf4fc085a91cb2d7bde976e"),
        (4, 2000, "2cb58a8da27eca5f811475266067adfa0707e526eecb2f7c02058aebd551c19e0a8d82063eb9c0411d28a283d25efd8b650796b9ad2afae58b2088dc1dab7256"),
        (5, 1000, "0f329c81414989444286f900435f259a928e288a825d1e084f11ea206aa776c59fb10b6c2f64742c9836059d330d96e31e9ea029dd1704c2969858255a476b39"),
        (5, 2000, "386b4fa3f3fff28e938483befe6b5f0d6a7f9e6f02a45abcba57bcba4afe1fca5aab3701163043ad4ceeee79df4ce6610c1159bc35ee78d0509610798e3615bb"),
    ] {
        let paid = Rules { version, interval_ms, ..r };
        let bytes = borsh::to_vec(&(&c, paid)).unwrap();
        assert!(paid.per_edge() && paid.paid_transport());
        assert_eq!(paid.market_custody(), version == 5);
        assert_eq!(paid.id().to_string(), expected);
        assert_eq!(decode(b"MSKPDW13", &bytes).unwrap().1, Some(paid));
        for legacy in [b"MSKPDW10", b"MSKPDW11", b"MSKPDW12", b"MSKPDV13", b"MSKPDW14"] {
            assert!(decode(legacy, &bytes).is_err());
        }
    }
    let reserved = Rules { version: 6, interval_ms: 1000, ..r };
    let reserved_bytes = borsh::to_vec(&(&c, reserved)).unwrap();
    assert_eq!(decode(b"MSKPDW14", &reserved_bytes).unwrap().1, Some(reserved));
    assert!(decode(b"MSKPDV14", &reserved_bytes).is_err());
    for version in 1..=3 {
        let prior = Rules { version, ..r };
        assert!(!prior.paid_transport());
        assert!(decode(b"MSKPDW13", &borsh::to_vec(&(&c, prior)).unwrap()).is_err());
    }
    assert_eq!(decode(b"MSKPDW10", &raw[..2432]).unwrap().1, None);
    let mut p = DEVNET_PARAMS;
    assert!(p.palw_tb1_carriage.is_none() && MAINNET_PARAMS.palw_tb1_carriage.is_none());
    p.genesis.coinbase_payload = Box::leak([commitment(&r), c.commitment()].concat().into_boxed_slice());
    p.palw_tb1_direct = Some(Box::new(c));
    assert!(check(&p).is_err());
    p.palw_tb1_carriage = Some(r);
    check(&p).unwrap();
    p.palw_tb1_carriage = Some(Rules { interval_ms: 2000, ..r });
    assert!(check(&p).is_err());
}
