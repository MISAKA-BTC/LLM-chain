use super::*;
use crate::{
    Hash64,
    pq_accounts::auth_limits::{Block, Scheme, native_static},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

fn packet(tag: &[u8; 8], len: usize) -> Vec<u8> {
    let mut p = tag.to_vec();
    p.resize(len, 0);
    p
}

fn tx(raw: Vec<u8>) -> Transaction {
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw)
}

fn exact(raw: &[u8], n: u64) {
    let check = |bytes: &[u8]| native_static(&tx(bytes.to_vec()));
    assert_eq!(check(raw).unwrap(), Scheme::MlDsa87.cost().times(n).unwrap());
    assert!(check(&raw[..raw.len() - 1]).is_err());
    let mut tail = raw.to_vec();
    tail.push(0);
    assert!(check(&tail).is_err());
}

#[test]
fn withdrawal_is_not_a_join_and_each_channel_requires_possession() {
    exact(&packet(intent::JOIN, intent::JOIN_LEN), 6);
    exact(&packet(intent::WITHDRAW, intent::WITHDRAW_LEN), 1);
    assert!(price(&packet(intent::JOIN, intent::WITHDRAW_LEN)).is_err());
    for tag in [keys::TAG, keys::SPLIT_TAG, keys::EVENT_TAG, keys::SCHEDULE_TAG] {
        let mut raw = packet(tag, if tag == keys::SCHEDULE_TAG { keys::SCHEDULE_PAYLOAD_LEN } else { keys::PAYLOAD_LEN });
        exact(&raw, 5);
        raw[8 + 64 * 3 + 68] = 4;
        assert!(price(&raw).is_err());
    }
    assert!(price(&packet(keys::SCHEDULE_TAG, keys::PAYLOAD_LEN)).is_err());
}

fn votes(mut p: Vec<u8>, n: u8) -> Vec<u8> {
    for i in 0..n {
        p.push(i);
        p.resize(p.len() + SIG, 0);
    }
    p
}

#[test]
fn predecessor_votes_are_ordered_and_handover_cannot_smuggle_another_certificate() {
    let opening = authorization::OPENING_BYTES;
    exact(&packet(handover::TAG, 8 + 64 + opening), 0);
    let mut freeze = packet(short_freeze::TAG, short_freeze::CERTIFICATE_BYTES - 3 * VOTE);
    for prefix in [packet(authorization::TAG, 8 + opening), freeze.clone()] {
        let mut p = votes(prefix, 3);
        exact(&p, 3);
        let last = p.len() - VOTE;
        p[last] = 1;
        assert!(price(&p).is_err());
        p[last] = 4;
        assert!(price(&p).is_err());
    }
    freeze[8 + 3 * 64] = 3;
    assert!(price(&votes(freeze, 3)).is_err());
    for (tag, size) in [(recovery::TAG, recovery::BODY_LEN), (recovery::KEY_BOUND_TAG, recovery::KEY_BOUND_BODY_LEN)] {
        for n in 2..=5u8 {
            let mut p = packet(tag, 8 + size + 10_520);
            p.push(n);
            let p = votes(p, n);
            if (3..=4).contains(&n) {
                exact(&p, n.into());
            } else {
                assert!(price(&p).is_err());
            }
        }
    }
}

#[test]
fn empty_pinned_intake_and_each_material_are_distinct() {
    let policy = Tb1PanelPolicy {
        candidates: [1, 2, 3].map(|i| (Hash64::from_u64_word(i), 1)),
        seats: 1,
        material_provider: [0; 2592],
        max_originals: 2,
    };
    let mut p = policy.carrier(Hash64::from_u64_word(4), &[]);
    for n in 0..=2 {
        exact(&p, n);
        p.resize(p.len() + 64 + SIG, 0);
    }
    assert!(price(&p).is_err());
}

#[test]
fn repeating_roles_share_one_block_limit_and_replay_from_scratch() {
    let join = tx(packet(intent::JOIN, intent::JOIN_LEN));
    let withdraw = tx(packet(intent::WITHDRAW, intent::WITHDRAW_LEN));
    for _ in 0..2 {
        let mut b = Block::default();
        for _ in 0..48 {
            b.reserve_native(&join).unwrap();
        }
        b.reserve_native(&withdraw).unwrap();
        b.reserve_native(&withdraw).unwrap();
        let before = b.used();
        assert_eq!(before, Scheme::MlDsa87.cost().times(290).unwrap());
        assert!(b.reserve_native(&withdraw).is_err());
        assert_eq!(b.used(), before);
    }
}

fn releases(tag: &[u8; 8], values: &[u8]) -> Vec<u8> {
    let mut p = tag.to_vec();
    p.extend((values.len() as u32).to_be_bytes());
    for &value in values {
        p.extend((4u32 + 3 * 64 + 8 + 3 * 70).to_be_bytes());
        p.extend(64u32.to_be_bytes());
        p.extend([1; 64]);
        p.extend([2; 128]);
        p.extend(0u32.to_be_bytes());
        p.extend(3u32.to_be_bytes());
        for slot in 0..3u32 {
            p.extend(slot.to_be_bytes());
            p.resize(p.len() + 66, 0);
        }
        *p.last_mut().unwrap() = value;
        p.resize(p.len() + SIG, 0);
    }
    p
}

#[test]
fn conflicting_releases_count_both_signatures_and_schedule_needs_its_selected_cut() {
    let state = PalwChainStateV2::genesis();
    for tag in [release::COMMON_BATCH_TAG, b"TB1REL01"] {
        let evidence = |values: &[u8]| [common_conflict::TAG.as_slice(), &releases(tag, values)].concat();
        let mut p = evidence(&[1, 2]);
        exact(&p, 2);
        assert_eq!(conflict_round(&p).unwrap(), Hash64::from_bytes([1; 64]));
        assert_eq!(state.schedule_conflict_has_auth_cut_v1(&p).unwrap(), tag == release::COMMON_BATCH_TAG);
        assert!(price(&evidence(&[1])).is_err());
        assert!(price(&evidence(&[2, 1])).is_err());
        assert!(price(&evidence(&[1, 1])).is_err());
        // Different signed RoundRef in the first row.
        p[8 + 8 + 4 + 4 + 4] = 0;
        assert!(price(&p).is_err());
    }
}
