use super::*;
use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn at(edge: u64) -> Position {
    Position { daa: 10 + edge, blue: 100 + edge, edge }
}

fn roster(n: u64) -> Roster {
    Roster {
        round: id(1),
        freeze: id(2),
        ranked: (1..=n)
            .map(|i| CommonRoleSeat { operator: id(i), bond: PalwBondKeyV2(TransactionOutpoint::new(id(100 + i), 0)) })
            .collect(),
        windows: (1..=3).map(|i| Window { open: at(10 * i), close: at(10 * i + 10) }).collect(),
    }
}

fn register(r: &Roster, slot: u8, rank: usize, edge: u64) -> Registration {
    Registration { slot, seat: r.ranked[rank], keys: id(200 + rank as u64), accepted: at(edge), block: id(300 + edge) }
}

#[test]
fn release_ranks_all_frozen_candidates_and_keys_once() {
    let mut candidates = roster(8).ranked;
    candidates.sort_by_key(|c| c.operator);
    let round = Hash64::from_bytes([1; 64]);
    let freeze = Hash64::from_bytes([2; 64]);
    let seed = Tb1BeaconSeed::from_retained(std::array::from_fn(|i| i as u8));
    let keys: Vec<_> = (1..=8).map(|i| std::array::from_fn(|j| id(i * 4 + j as u64))).collect();
    let draw = |rows: &[CommonRoleSeat]| Roster::draw(round, freeze, &seed, rows, roster(8).windows);
    let order = draw(&candidates).unwrap();
    let key_order = order.ranked_keys(&candidates, &keys).unwrap();
    for (i, source) in [3, 2, 1, 5, 7, 6, 4, 0].into_iter().enumerate() {
        assert_eq!(order.ranked[i], candidates[source]);
        assert_eq!(key_order[i], intent::key_id(&keys[source]));
    }
    let root = order.commitment(&key_order).unwrap();
    let mut changed = order.clone();
    changed.ranked.swap(6, 7);
    assert_ne!(root, changed.commitment(&key_order).unwrap());
    changed = order.clone();
    changed.windows[2].close.edge += 1;
    assert_ne!(root, changed.commitment(&key_order).unwrap());
    let mut changed_keys = key_order.clone();
    changed_keys.swap(5, 6);
    assert_ne!(root, order.commitment(&changed_keys).unwrap());
    assert!(order.commitment(&key_order[..7]).is_err());
    let mut aligned = keys.clone();
    aligned[7][3] = keys[0][1];
    assert!(order.ranked_keys(&candidates, &aligned).is_err());
    assert!(draw(&candidates[..3]).is_err());
    candidates.swap(0, 1);
    assert!(draw(&candidates).is_err());
    candidates.swap(0, 1);
    candidates[7].bond = candidates[0].bond;
    assert!(draw(&candidates).is_err());
}

#[test]
fn all_vacancy_patterns_follow_seat_order_not_arrival_order() {
    let r = roster(8);
    let keys: Vec<_> = (200..208).map(id).collect();
    for mask in 0u8..16 {
        let mut rows = Vec::new();
        let mut ranks = [0, 1, 2, 3];
        let mut next = 4;
        for slot in 0..4u8 {
            if mask & (1 << slot) == 0 {
                rows.push(register(&r, slot, slot as usize, 10 + u64::from(slot)));
            } else {
                ranks[slot as usize] = next;
                next += 1;
            }
        }
        let before = r.replay_bound(Some(at(19)), &rows, &keys).unwrap();
        assert_eq!(before.ranks, [0, 1, 2, 3]);
        assert_eq!(before.next_reserve, 4);
        let opened = r.replay_bound(Some(at(20)), &rows, &keys).unwrap();
        assert_eq!(opened.ranks, ranks);
        assert_eq!(opened.next_reserve, next);
        assert_eq!(opened.vacancies.len(), mask.count_ones() as usize);
        for slot in (0..4u8).rev() {
            if mask & (1 << slot) != 0 {
                rows.push(register(&r, slot, ranks[slot as usize] as usize, 23 - u64::from(slot)));
            }
        }
        let done = r.replay_bound(Some(at(23)), &rows, &keys).unwrap();
        assert_eq!(done.status, Status::Complete);
        assert_eq!(done.ranks, ranks);
        assert_eq!(done.registered.map(|v| v.unwrap().seat), ranks.map(|i| r.ranked[i as usize]));
        rows.reverse();
        let reopened = Roster::try_from_slice(&borsh::to_vec(&r).unwrap()).unwrap();
        assert_eq!(reopened.replay_bound(Some(at(90)), &rows, &keys).unwrap(), done);
        rows.push(register(&r, 0, 4, 30));
        assert!(r.replay(Some(at(30)), &rows).is_err());
    }
}

#[test]
fn only_the_current_reserve_may_accept_and_old_candidates_cannot_return() {
    let r = roster(6);
    let base = [register(&r, 0, 0, 10), register(&r, 1, 1, 16), register(&r, 3, 3, 19)];
    let check = |rank, edge| {
        let mut rows = base.to_vec();
        rows.push(register(&r, 2, rank, edge));
        r.replay(Some(at(40)), &rows)
    };
    assert!(check(2, 9).is_err());
    assert!(check(2, 20).is_err());
    assert!(check(4, 19).is_err());
    assert!(check(5, 21).is_err());
    assert_eq!(check(4, 20).unwrap().ranks, [0, 1, 4, 3]);
    assert!(check(4, 30).is_err());
    let next = check(5, 30).unwrap();
    assert_eq!(next.ranks, [0, 1, 5, 3]);
    assert_eq!(next.vacancies, [Vacancy { slot: 2, rank: 2, window: 0 }, Vacancy { slot: 2, rank: 4, window: 1 },]);
    assert_eq!(r.replay(Some(at(30)), &base).unwrap().status, Status::Waiting(2));
    assert_eq!(r.replay(Some(at(40)), &base).unwrap().status, Status::Exhausted);
    assert_eq!(roster(5).replay(Some(at(30)), &base).unwrap().status, Status::Exhausted);
    assert_eq!(roster(7).replay(Some(at(20)), &[]).unwrap().status, Status::Exhausted);
}

#[test]
fn unstable_conflicting_or_unbound_history_is_never_a_vacancy() {
    let r = roster(6);
    let a = register(&r, 0, 0, 10);
    let b = register(&r, 1, 1, 11);
    let keys: Vec<_> = (200..206).map(id).collect();
    assert!(r.replay(None, &[]).is_err());
    assert!(r.replay(Some(at(10)), &[a, b]).is_err());
    assert!(r.replay(Some(at(20)), &[a, a]).is_err());
    for bad in [
        Registration { accepted: a.accepted, ..b },
        Registration { block: a.block, ..b },
        Registration { block: Hash64::default(), ..b },
        Registration { keys: a.keys, ..b },
        Registration { keys: id(99), ..b },
        Registration { accepted: Position { blue: a.accepted.blue, ..b.accepted }, ..b },
        Registration { slot: 4, ..b },
    ] {
        assert!(r.replay_bound(Some(at(20)), &[a, bad], &keys).is_err());
    }
}

#[test]
fn all_three_clock_bounds_apply_even_if_other_scores_stall() {
    let mut r = roster(8);
    let w = r.windows[0];
    assert!(w.contains(w.open));
    for at_limit in
        [Position { daa: w.close.daa, ..w.open }, Position { blue: w.close.blue, ..w.open }, Position { edge: w.close.edge, ..w.open }]
    {
        assert!(w.expired(at_limit));
        assert!(!w.contains(at_limit));
        assert!(!r.windows[1].contains(at_limit));
    }
    r.windows[1].open = at(19);
    assert!(r.replay(Some(at(30)), &[]).is_err());
    r.windows[1].open = at(30);
    assert!(r.replay(Some(at(30)), &[]).is_err());
}

#[test]
fn selected_index_separates_a_missing_receipt_from_a_proven_vacancy() {
    let r = roster(6);
    let transition = id(400);
    let keys: Vec<_> = (200..206).map(id).collect();
    let empty = r.registration_root(transition, &keys, &[]).unwrap();
    assert!(r.reopen(transition, &keys, &[], Hash64::default(), Some(at(20))).is_err());
    assert!(r.reopen(transition, &keys, &[], empty, None).is_err());
    assert_eq!(r.reopen(transition, &keys, &[], empty, Some(at(20))).unwrap().status, Status::Exhausted);
    let mut rows = [register(&r, 0, 0, 10), register(&r, 1, 1, 12), register(&r, 3, 3, 18)];
    let root = r.registration_root(transition, &keys, &rows).unwrap();
    assert_ne!(root, empty);
    let open = |slice: &[Registration], tip: u64| r.reopen(transition, &keys, slice, root, Some(at(tip)));
    assert!(open(&rows[..2], 20).is_err());
    assert!(open(&[], 20).is_err());
    assert!(open(&rows, 17).is_err());
    assert_eq!(open(&rows, 19).unwrap().next_reserve, 4);
    assert_eq!(open(&rows, 20).unwrap().next_reserve, 5);
    rows.reverse();
    assert_eq!(r.registration_root(transition, &keys, &rows).unwrap(), root);
    assert!(r.reopen(id(401), &keys, &rows, root, Some(at(20))).is_err());
    let mut branch = rows;
    branch[0].block = id(500);
    assert!(open(&branch, 20).is_err());
    let mut changed = r.clone();
    changed.freeze = id(501);
    assert!(changed.reopen(transition, &keys, &rows, root, Some(at(20))).is_err());
    let mut switched = keys.clone();
    switched.swap(4, 5);
    assert!(r.reopen(transition, &switched, &rows, root, Some(at(20))).is_err());
    let mut completed = rows.to_vec();
    completed.push(register(&r, 2, 4, 22));
    assert!(open(&completed, 23).is_err());
    let new_root = r.registration_root(transition, &keys, &completed).unwrap();
    assert!(r.reopen(transition, &keys, &rows, new_root, Some(at(24))).is_err());
    assert_eq!(r.reopen(transition, &keys, &completed, new_root, Some(at(24))).unwrap().status, Status::Complete);
}
