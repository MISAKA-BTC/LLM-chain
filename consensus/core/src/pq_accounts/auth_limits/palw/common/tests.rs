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
fn schedule_enrollment_and_freeze_use_different_quorums() {
    let body = 6 * 64 + 32 + 3 * 8 + 4 * 2592 + 7 * 8 + 8 + 9 * 6 * 8 + 8 + 4 * 4;
    exact(&packet(b"TB1SPL01", 8 + body + 8 * SIG), 8);
    assert!(price(&packet(b"TB1SPL01", 8 + body + 7 * SIG)).is_err());
    let base = packet(crate::palw_unified_carrier_and_eligibility_v1::schedule::SCHEDULE_FREEZE_TAG, 8 + 64);
    let mut freeze = votes(base.clone(), 3);
    exact(&freeze, 3);
    freeze[72 + VOTE] = 0;
    assert!(price(&freeze).is_err());
    assert!(price(&votes(base, 4)).is_err());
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

#[test]
fn unqualified_schedule_conflict_skips_funding_without_using_the_next_fee_allowance() {
    let state = PalwChainStateV2::genesis();
    let packet = |tag: &[u8; 8]| [common_conflict::TAG.as_slice(), &releases(tag, &[1, 2])].concat();
    let mut quote = Block::default();
    let schedule = packet(b"TB1REL01");
    assert!(!quote.preview_conflict_fee_v1(&state, &schedule).unwrap());
    assert!(!quote.preview_conflict_fee_v1(&state, &schedule[..schedule.len() - 1]).unwrap());
    assert_eq!(quote.used(), Default::default());
    assert!(quote.preview_conflict_fee_v1(&state, &packet(release::COMMON_BATCH_TAG)).unwrap());
    assert_eq!(quote.used(), Scheme::MlDsa87.cost().times(3).unwrap());
}

#[test]
fn published_certificate_reopens_every_release_without_repricing_the_inputs() {
    for (tag, common) in [(publication::EXEC_CERTIFICATE_TAG, false), (publication::PANEL_CERTIFICATE_TAG, true)] {
        let trigger = tx(packet(tag, 8 + 2 * 64));
        exact(&trigger.payload, 0);
        let rows = [tx(releases(if common { release::COMMON_BATCH_TAG } else { b"TB1REL01" }, &[1, 2, 3]))];
        let mut b = Block::default();
        b.reserve_native(&trigger).unwrap();
        assert!(b.reserve_published_releases_v1(&trigger, &[], common).is_err());
        assert!(b.reserve_published_releases_v1(&trigger, &rows, !common).is_err());
        b.reserve_published_releases_v1(&trigger, &rows, common).unwrap();
        assert_eq!(b.used(), Scheme::MlDsa87.cost().times(3).unwrap());
        let join = tx(packet(intent::JOIN, intent::JOIN_LEN));
        for _ in 0..47 {
            b.reserve_native(&join).unwrap();
        }
        b.reserve_published_releases_v1(&trigger, &rows, common).unwrap();
        let before = b.used();
        assert_eq!(before.checks, 288);
        assert!(b.reserve_published_releases_v1(&trigger, &rows, common).is_err());
        assert_eq!(b.used(), before);
    }
}

#[test]
fn only_the_current_input_signatures_and_reopened_release_rows_share_the_transaction_limit() {
    use crate::tx::{TransactionInput, TransactionOutpoint};
    let mut fields = Vec::new();
    for size in [SIG + 1, super::super::KEY] {
        fields.push(0x4d);
        fields.extend((size as u16).to_le_bytes());
        fields.resize(fields.len() + size, 0);
    }
    let payer = |i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(17), i), fields.clone(), 0, 1);
    let mut published = tx(releases(release::COMMON_BATCH_TAG, &[1, 2, 3]));
    published.inputs.push(payer(99));
    let rows = [published];
    for n in [15, 16] {
        let mut trigger = tx(packet(publication::PANEL_CERTIFICATE_TAG, 8 + 2 * 64));
        trigger.inputs = (0..n).map(payer).collect();
        let mut b = Block::default();
        b.reserve_native(&trigger).unwrap();
        assert_eq!(b.reserve_published_releases_v1(&trigger, &rows, true).is_ok(), n == 15);
        assert_eq!(b.used().checks, if n == 15 { 18 } else { 16 });
    }
}
