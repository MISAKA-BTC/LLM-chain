use super::*;
use crate::market_action::sources::CheckedOrder;

fn verified(bodies: &[u64]) -> CheckedOrder {
    CheckedOrder { parent: h(6), accepting: h(10), ranks: bodies.iter().enumerate().map(|(i, &id)| (h(id), i)).collect() }
}

// The same accepted IDs and the same wallet changes. Only the selected
// processing order can rule out one of the two transfers at nonce 6.
fn duplicate(approval_slot: usize, other_slot: usize, authenticated: bool, allowance: u128) -> Option<Value> {
    let approve = order(Side::Approve { spender: h(3), atoms: 20, nonce: 5 });
    let send = order(Side::TransferFrom { owner: h(3), recipient: h(4), atoms: 9, nonce: 6 });
    let candidates = BTreeMap::from([(h(15), approve), (h(7), send), (h(5), send)]);
    let mut f = ForeignWriters::default();
    f.record_position(h(15), approve, Some(h(3)), h(9), approval_slot);
    f.record_position(h(5), send, Some(h(3)), h(9), other_slot);
    f.record_position(h(7), send, Some(h(3)), h(9), 4);
    if authenticated {
        f.positions.verified = Some(verified(&[6, 9]));
    }
    let mut a = rows(false, &candidates, 5, Book::default(), 9, 0, 2);
    let mut b = rows(true, &candidates, 7, Book::default(), 0, 9, allowance);
    a.foreign = f.clone();
    b.foreign = f;
    a.compare(b, point())
}

#[test]
fn only_the_ordered_spend_after_the_approval_consumes_the_allowance() {
    let active = duplicate(3, 2, true, 11).unwrap();
    let n = &active["nonceUse"];
    assert_eq!(n["consumed"], true);
    assert_eq!(n["writers"].as_array().unwrap().len(), 2);
    let sequence = n["orderedWriters"].as_array().unwrap();
    assert_eq!(sequence.len(), 3);
    for (w, (id, nonce, applied, index)) in sequence.iter().zip([(5, "6", false, 2), (15, "5", true, 3), (7, "6", true, 4)]) {
        assert_eq!(
            w,
            &json!({"transaction":h(id),"nonce":nonce,"applied":applied,"source":h(9),
            "sourceIndex":index,"rank":1,"priorityCancel":false})
        );
    }
    assert_eq!(active["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(active["assetEffect"]["allowanceBeforeAtoms"], "20");
    assert_eq!(active["assetEffect"]["allowanceAfterAtoms"], "11");
    assert!(duplicate(3, 2, true, 12).unwrap()["assetEffect"].is_null());
    let loser = duplicate(5, 6, true, 11).unwrap();
    assert!(loser["nonceUse"]["consumed"].is_null());
    assert_eq!(loser["nonceUse"]["orderedWriters"][0]["applied"], false);
    assert_eq!(loser["nonceUse"]["writers"].as_array().unwrap().len(), 3);
    assert!(loser["assetEffect"].is_null());
    for uncertain in [duplicate(1, 2, true, 11), duplicate(3, 2, false, 11)] {
        let value = uncertain.unwrap();
        assert!(value["assetEffect"].is_null());
        assert!(value["nonceUse"]["consumed"].is_null());
        assert!(value["nonceUse"].get("orderedWriters").is_none());
    }
    assert!(duplicate(6, 5, true, 11).is_none());
}

#[test]
fn inactive_foreign_credit_cannot_fund_a_debit_or_hide_an_unexplained_write() {
    for (other_balance, dest, expected) in [(12, 9, true), (7, 9, false), (12, 14, false)] {
        let (mut a, mut b) = shared_transfer(h(50), 1, h(4), 6, dest);
        a.foreign.positions.verified = Some(verified(&[6, 50, 9]));
        b.foreign = a.foreign.clone();
        b.shared = Some(b.balances.clone().unwrap().with_account(h(30), 6, other_balance, h(30), 0));
        let e = a.compare(b, point()).unwrap();
        assert_eq!(e["assetEffect"]["effectiveAtoms"] == "9", expected);
    }
    let (mut a, mut b) = shared_transfer(h(50), 1, h(3), 6, 9);
    a.foreign.positions.verified = Some(verified(&[6, 50, 9]));
    b.foreign = a.foreign.clone();
    b.shared = Some(b.balances.clone().unwrap().with_account(h(30), 6, 12, h(30), 0));
    assert!(a.compare(b, point()).unwrap()["assetEffect"].is_null());
}

// A complete accepted group contains two nonce-5 packets, two nonce-6
// packets and a transfer. Only the listing marker identifies the opening
// and closing IDs. The final wallet balance alone is deliberately neutral
// with respect to the original reservation and release.
fn indexed_group(target: u64, buy: bool, marker: Value, before_balance: u128, competing: bool) -> Option<Value> {
    let mut foreign = ForeignWriters::default();
    let candidates = BTreeMap::from([
        (h(1), limit(buy, ROUND_BASE, 5)),
        (h(2), limit(buy, ROUND_BASE, 5)),
        (h(3), order(Side::Cancel { period: ROUND_BASE, target: h(1), nonce: 6 })),
        (h(4), order(Side::Cancel { period: ROUND_BASE, target: h(1), nonce: 6 })),
        (h(5), order(Side::Transfer { recipient: h(4), atoms: 3, nonce: 7 })),
    ]);
    for (id, &packet) in &candidates {
        let slot = (1..=5).find(|&n| h(n) == *id).unwrap();
        foreign.record_position(*id, packet, Some(h(3)), h(9), slot as usize);
    }
    foreign.positions.verified = Some(verified(&[6, 9]));
    let old = Book(BTreeMap::from([(h(1), json!({"status":"not-found"})), (h(2), json!({"status":"not-found"}))]));
    let mut latest = Book(BTreeMap::from([(h(1), marker)]));
    if competing {
        latest.0.insert(h(2), open(h(2), buy));
    }
    // rows() uses h(7) for its default target. Retain the candidate IDs
    // and select the requested packet for both local state projections.
    let make = |post, next, book, source, dest| {
        let mut group = candidates.clone();
        group.insert(h(7), candidates[&h(target)]);
        let mut view = rows(post, &group, next, book, source, dest, 0);
        view.scope.2.remove(&h(7));
        view.foreign = foreign.clone();
        view
    };
    let p = AssetPoint { transaction: h(target), source_index: target as u32, ..point() };
    let before = make(false, 5, old, before_balance, 0);
    let after = make(true, 8, latest, before_balance - 3, 3);
    before.compare(after, p)
}

#[test]
fn indexed_originals_resolve_listing_ties_and_replay_the_later_debit() {
    let read = |id, buy| indexed_group(id, buy, listing_marker(h(1), h(4)), 15, false).unwrap();
    let placed = read(1, true);
    assert_eq!(placed["assetEffect"]["auctionClose"]["transaction"], json!(h(4)));
    assert_eq!(placed["assetEffect"]["reservedSompi"], "50000");
    assert!(placed["assetEffect"]["refundSompi"].is_null());
    let cancelled = read(4, true);
    assert_eq!(cancelled["assetEffect"]["refundSompi"], "50000");
    assert_eq!(read(4, false)["assetEffect"]["releasedAtoms"], "15");
    let transfer = read(5, false);
    assert_eq!(transfer["assetEffect"]["effectiveAtoms"], "3");
    let sequence = transfer["nonceUse"]["orderedWriters"].as_array().unwrap();
    assert_eq!(sequence[0]["orderRecord"], json!({"kind":"limit","orderId":h(1)}));
    assert_eq!(sequence[3]["orderRecord"], json!({"kind":"cancel","orderId":h(1)}));
    assert_eq!(sequence[2]["applied"], false);
    assert_eq!(sequence[4]["applied"], true);
    let skipped = read(3, true);
    assert!(skipped["assetEffect"].is_null());
    assert!(skipped["nonceUse"]["consumed"].is_null());
    assert_eq!(skipped["nonceUse"]["orderedWriters"][2]["applied"], false);
    // An unexplained opening balance cannot fund the transient hold.
    assert!(indexed_group(5, false, listing_marker(h(1), h(4)), 14, false).unwrap()["assetEffect"].is_null());
    assert!(indexed_group(1, true, listing_marker(h(1), h(4)), 15, true).is_none());
    for row in [json!({"status":"not-found"}), listing_marker(h(1), h(80)), listing_marker(h(2), h(4))] {
        let unresolved = indexed_group(1, true, row, 15, false).unwrap();
        assert!(unresolved["nonceUse"].get("orderedWriters").is_none());
        assert!(unresolved["assetEffect"].is_null());
    }
}

#[test]
fn selected_bid_is_decided_even_when_two_other_transfers_are_not() {
    let read = |winner, enhanced| {
        let a = order(Side::Transfer { recipient: h(23), nonce: 5, atoms: 1 });
        let b = limit(true, ROUND_BASE, 6);
        let group = BTreeMap::from([(h(1), a), (h(2), a), (h(3), b), (h(7), b)]);
        let mut f = ForeignWriters::default();
        for (i, id) in [1, 2, 3, 7].into_iter().enumerate() {
            f.record_position(h(id), group[&h(id)], Some(h(3)), h(9), i + 1);
        }
        f.positions.verified = Some(verified(&[6, 9]));
        let prior = Book(BTreeMap::from([(h(3), json!({"status":"not-found"})), (h(7), json!({"status":"not-found"}))]));
        let now = Book(BTreeMap::from([(h(winner), open(h(winner), true))]));
        let mut first = rows(false, &group, 5, prior, 9, 0, 0);
        let mut last = rows(true, &group, 7, now, 8, 1, 0);
        first.foreign = f.clone();
        last.foreign = f;
        if enhanced { first.compare_target(last, point()) } else { first.compare(last, point()) }.unwrap()
    };
    let previous = read(7, false);
    assert!(previous["nonceUse"].get("orderedWriters").is_none());
    assert!(previous["assetEffect"].is_null());
    let active = read(7, true);
    let writers = &active["nonceUse"]["orderedWriters"];
    assert_eq!(writers[0].get("applied"), Some(&Value::Null));
    assert_eq!(writers[1].get("applied"), Some(&Value::Null));
    assert_eq!(writers[2]["applied"], false);
    assert_eq!(writers[3]["applied"], true);
    assert_eq!(active["assetEffect"]["reservedSompi"], "50000");
    assert_eq!(active["nonceUse"]["writers"].as_array().unwrap().len(), 3);
    let skipped = read(3, true);
    assert_eq!(skipped["nonceUse"]["orderedWriters"][3]["applied"], false);
    assert!(skipped["assetEffect"].is_null());
    assert_eq!(skipped["nonceUse"]["writers"].as_array().unwrap().len(), 4);
}

// Both nonce-5 candidates remain possible. A matching endpoint alone
// must never choose which allowance or credit the target saw.
fn movement_paths(
    entries: &[(u64, Order)], before: (u128,u128,u128), after: (u128,u128,u128), end: u64, enhanced: bool,
) -> Value {
    let local = entries.iter().map(|&(id, o)| (h(id),o)).collect::<BTreeMap<_,_>>();
    let mut f = ForeignWriters::default();
    for (i, &(id, o)) in entries.iter().enumerate() {
        f.record_position(h(id), o, Some(h(3)), h(9), i+1);
    }
    f.positions.verified = Some(verified(&[6,9]));
    let mut a = rows(false, &local, 5, Book::default(), before.0, before.1, before.2);
    let mut b = rows(true, &local, end, Book::default(), after.0, after.1, after.2);
    a.foreign = f.clone();
    b.foreign = f;
    let mut p = point();
    p.source_index = entries.iter().position(|(id,_)| *id == 7).unwrap() as u32 + 1;
    if enhanced { a.compare_target(b,p) } else { a.compare(b,p) }.unwrap()
}

#[test]
fn mandatory_transfer_requires_every_viable_path_and_never_selects_by_the_final_balance() {
    let send = |atoms, nonce| order(Side::Transfer { recipient:h(4), atoms, nonce });
    let read = |second, total, enhanced| movement_paths(
        &[(1,send(3,5)), (2,send(second,5)), (7,send(9,6))],
        (12,0,0), (0,total,0), 7, enhanced,
    );
    let exact = read(3,12,true);
    assert_eq!(exact["assetEffect"]["effectiveAtoms"],"9");
    assert_eq!(exact["nonceUse"]["orderedWriters"][0].get("applied"),Some(&Value::Null));
    assert_eq!(exact["nonceUse"]["orderedWriters"][1].get("applied"),Some(&Value::Null));
    assert_eq!(exact["nonceUse"]["orderedWriters"][2]["applied"],true);
    for doc in [read(3,12,false),read(3,11,true),read(2,12,true),read(4,12,true)] {
        assert!(doc["assetEffect"].is_null());
    }
    // A candidate at nonce 6 before nonce 5 is provably skipped.
    let disputed = movement_paths(&[(8,send(2,6)),(1,send(3,5)),(2,send(3,5)),(7,send(9,6))],
        (12,0,0),(0,12,0),7,true);
    assert_eq!(disputed["assetEffect"]["effectiveAtoms"],"9");
    assert_eq!(disputed["nonceUse"]["orderedWriters"][0]["applied"],false);
}

#[test]
fn overwritten_approvals_can_merge_only_with_the_same_target_result() {
    let set = |atoms,nonce| order(Side::Approve { spender:h(3), atoms, nonce });
    let run = |id, last| movement_paths(&[(1,set(14,5)),(2,set(18,5)),(id,set(20,6)),(last,set(21,7))],
        (0,0,1),(0,0,21),8,true);
    assert!(run(7,4)["assetEffect"].is_null());
    let same = run(4,7);
    assert_eq!(same["assetEffect"]["allowanceBeforeAtoms"],"20");
    assert_eq!(same["assetEffect"]["allowanceAfterAtoms"],"21");
}

#[test]
fn equivalent_approval_paths_do_not_require_enumerating_every_sequence() {
    let set = |atoms,nonce| order(Side::Approve { spender:h(3), atoms, nonce });
    let mut entries = Vec::new();
    for n in 0..31 {
        entries.push((100+n*2, set(1,5+n)));
        entries.push((101+n*2, set(1,5+n)));
    }
    entries.push((7,set(2,36)));
    let same = movement_paths(&entries, (0,0,0),(0,0,2),37,true);
    assert_eq!(same["assetEffect"]["allowanceBeforeAtoms"],"1");
    assert_eq!(same["assetEffect"]["allowanceAfterAtoms"],"2");
}

#[test]
fn interleaved_credit_must_fund_every_possible_order_of_the_debits() {
    let send = |recipient, atoms, nonce| order(Side::Transfer { recipient:h(recipient), atoms, nonce });
    let local = BTreeMap::from([(h(1),send(4,3,5)),(h(2),send(4,3,5)),(h(7),send(4,9,6))]);
    let read = |credit_index, amount| {
        let mut f = ForeignWriters::default();
        for (id, index) in [(1,2),(2,3),(7,4)] {
            f.record_position(h(id),local[&h(id)],Some(h(3)),h(9),index);
        }
        f.record_position(h(33),send(3,12,10),Some(h(30)),h(9),credit_index);
        f.positions.verified = Some(verified(&[6,9]));
        f.conflict = true;
        let mut a = rows(false,&local,5,Book::default(),0,0,0);
        let mut b = rows(true,&local,7,Book::default(),0,12,0);
        a.foreign = f.clone();
        b.foreign = f;
        a.shared = Some(a.balances.take().unwrap().with_account(h(30),10,12,h(30),0));
        b.shared = Some(b.balances.take().unwrap().with_account(h(30),11,amount,h(30),0));
        a.compare_target(b,point()).unwrap()
    };
    let ok = read(1,0);
    assert_eq!(ok["assetEffect"]["effectiveAtoms"],"9");
    assert!(ok.get("interferingWriter").is_none());
    assert!(read(5,0)["assetEffect"].is_null());
    assert!(read(1,1)["assetEffect"].is_null());
}

#[test]
fn movement_projection_merges_before_its_state_bound_and_never_wraps() {
    let set = |atoms,nonce| order(Side::Approve { spender:h(3), atoms, nonce });
    let run = |n: u64| {
        let mut entries = Vec::new();
        for i in 0..n {
            entries.push((100 + i*2, order(Side::Transfer { recipient:h(3), atoms:1, nonce:5+i })));
            entries.push((101 + i*2, order(Side::Transfer { recipient:h(4), atoms:1u128<<i, nonce:5+i })));
        }
        entries.push((7,set(2,5+n)));
        movement_paths(&entries,(u128::MAX,0,0),(u128::MAX,0,2),6+n,true)
    };
    // Even if all self transfers explain the final rows, the other
    // possibilities exceed the state budget and cannot be discarded.
    assert!(run(7)["assetEffect"].is_null());
    let overflow = movement_paths(&[(1,set(1,5)),(2,set(1,5)),
        (7,order(Side::Transfer {recipient:h(4),atoms:1,nonce:6}))],
        (1,u128::MAX,0),(0,0,1),7,true);
    assert!(overflow["assetEffect"].is_null());
}

#[test]
fn foreign_candidates_never_enter_the_local_nonce_report() {
    let send = |recipient, nonce| order(Side::Transfer { recipient: h(recipient), atoms: 9, nonce });
    let local = BTreeMap::from([(h(7), send(4, 5))]);
    let read = |target_only, verified_order, late, opening, closing, serial| {
        let mut f = ForeignWriters::default();
        f.record_position(h(7), local[&h(7)], Some(h(3)), h(9), 4);
        for (id, index) in [(31, 1), (32, late)] {
            f.record_position(h(id), send(3, serial), Some(h(30)), h(9), index);
        }
        if verified_order {
            f.positions.verified = Some(verified(&[6, 9]));
        }
        f.conflict = true;
        let snapshot = |post, next, source, dest, remote, balance| {
            let mut r = rows(post, &local, next, Book::default(), source, dest, 0);
            r.shared = Some(r.balances.take().unwrap().with_account(h(30), remote, balance, h(30), 0));
            r.foreign = f.clone();
            r
        };
        let a = snapshot(false, 5, opening, 0, serial, 9);
        let b = snapshot(true, 6, opening, 9, serial + 1, closing);
        if target_only { a.compare_target(b, point()) } else { a.compare(b, point()) }.unwrap()
    };
    for serial in [5, u64::MAX - 1] {
        for target_only in [true, false] {
            let ok = read(target_only, true, 2, 0, 0, serial);
            assert_eq!(ok["nonceUse"]["writers"], json!([{"transaction":h(7),"nonce":"5"}]));
            assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
            assert!(ok.get("interferingWriter").is_none());
            assert!(read(target_only, true, 5, 0, 0, serial)["assetEffect"].is_null());
            assert_eq!(read(target_only, true, 5, 9, 0, serial)["assetEffect"]["effectiveAtoms"], "9");
            assert!(read(target_only, false, 2, 0, 0, serial)["assetEffect"].is_null());
            assert!(read(target_only, true, 2, 0, 1, serial)["assetEffect"].is_null());
        }
    }
}

// Wallet 3 can send nine only after a credit of five from wallet 30.
// An alternative bid competes with that credit at wallet 30's own nonce.
fn mixed_credit(other: Order, slot: usize, listing_balance: Option<u128>) -> (AssetRows, AssetRows) {
    let target = order(Side::Transfer { recipient:h(4), atoms:9, nonce:6 });
    let credit = order(Side::Transfer { recipient:h(3), atoms:5, nonce:12 });
    let local = BTreeMap::from([(h(7), target)]);
    let mut f = ForeignWriters::default();
    f.record_position(h(7), target, Some(h(3)), h(9), 4);
    let mut packets = vec![(31, 1, other), (32, slot, credit)];
    if listing_balance.is_some() {
        packets.push((33, 3, limit(false, ROUND_BASE, 13)));
        packets.push((34, 5, order(Side::Cancel { target:h(33), period:ROUND_BASE, nonce:14 })));
    }
    for (id, index, packet) in packets {
        f.observe(target, h(3), h(id), packet, h(30));
        f.record_position(h(id), packet, Some(h(30)), h(9), index);
    }
    f.positions.verified = Some(verified(&[6, 9]));
    let make = |post: bool| {
        let absent = json!({"status":"not-found"});
        let mut book = Book(BTreeMap::from([(h(31), absent.clone())]));
        if listing_balance.is_some() {
            book.0.insert(h(33), if post { listing_marker(h(33), h(34)) } else { absent });
        }
        let start = listing_balance.unwrap_or(12);
        let (next, src, dest, remote, balance) = if post {
            (7, 0, 9, if listing_balance.is_some() { 15 } else { 13 }, start - 5)
        } else {
            (6, 4, 0, 12, start)
        };
        let mut r = rows(post, &local, next, book, src, dest, 0);
        r.shared = Some(r.balances.take().unwrap().with_account(h(30), remote, balance, h(30), 0));
        r.foreign = f.clone();
        r
    };
    (make(false), make(true))
}

#[test]
fn foreign_bid_lookup_requires_a_same_payer_tie_and_an_authenticated_plan() {
    let bid = limit(true, ROUND_BASE, 12);
    let credit = order(Side::Transfer { recipient:h(3), atoms:5, nonce:12 });
    for (other, expected) in [(h(30), true), (h(3), false), (h(40), false)] {
        let mut f = ForeignWriters::default();
        f.record_position(h(31), bid, Some(h(30)), h(9), 1);
        f.record_position(h(32), credit, Some(other), h(9), 2);
        assert!(f.positions.competing_bids(h(3)).is_empty());
        f.positions.verified = Some(verified(&[6, 9]));
        assert_eq!(f.positions.competing_bids(h(3)).get(&h(31)), expected.then_some(&bid));
    }
}

#[test]
fn competing_replacement_cannot_reuse_an_indexed_cancel_as_a_failed_bid() {
    let replacement = order(Side::Replace { target:h(50), period:ROUND_BASE, buy:true,
        lots:5, tick:100, max_fee:9000, expires_ms:600, nonce:12 });
    let read = |applied| {
        let (mut a, mut b) = mixed_credit(replacement, 2, None);
        let mut old = open(h(50), true);
        old["owner"] = json!(h(30));
        a.book.0.insert(h(50), old.clone());
        b.book.0.insert(h(50), if applied { listing_marker(h(50), h(31)) } else { old });
        a.refunds.insert(h(31), refund::Rows::fixture(h(6),h(12),h(31),replacement,None));
        b.refunds.insert(h(31), refund::Rows::fixture(h(10),h(13),h(31),replacement,Some((h(30),50_000))));
        a.compare_with_order_steps(b, point()).unwrap()["assetEffect"].clone()
    };
    assert_eq!(read(false)["effectiveAtoms"], "9");
    assert!(read(true).is_null());
}

#[test]
fn foreign_full_refund_identifies_the_earlier_credit_without_importing_its_nonce() {
    let bid = limit(true, ROUND_BASE, 12);
    let due = Some((h(30), 50_000));
    let read = |case, modern: bool| {
        let (mut a, mut b) = mixed_credit(bid, if case == 1 { 5 } else { 2 }, None);
        assert_eq!(a.competing_bids(), BTreeMap::from([(h(31),bid)]));
        let old = if case == 2 { due } else { None };
        let new = match case {
            3 => Some((h(3),50_000)),
            4 => Some((h(30),49_999)),
            5 => None,
            _ => due,
        };
        let root = if case == 6 { h(88) } else { h(13) };
        a.refunds.insert(h(31), refund::Rows::fixture(h(6),h(12),h(31),bid,old));
        b.refunds.insert(h(31), refund::Rows::fixture(h(10),root,h(31),bid,new));
        match case {
            7 => { a.book.0.remove(&h(31)); }
            8 => { b.book.0.remove(&h(31)); }
            9 => { b.book.0.insert(h(31), listing_marker(h(31), h(88))); }
            10 => { a.foreign.positions.verified = None; b.foreign = a.foreign.clone(); }
            11 => { *b.shared.as_mut().unwrap().wallet(h(30)).unwrap() += 1; }
            _ => {}
        }
        if modern { a.compare_with_order_steps(b,point()) } else { a.compare(b,point()) }.unwrap()
    };
    let ok = read(0, true);
    assert_eq!(ok, read(0, false));
    assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(ok["nonceUse"]["writers"], json!([{"transaction":h(7),"nonce":"6"}]));
    assert!(ok["nonceUse"].get("orderedWriters").is_none());
    assert!(ok.get("fundedRefund").is_none());
    for case in 1..=11 {
        assert!(read(case, true)["assetEffect"].is_null(), "case {case}");
    }
}

#[test]
fn mixed_credit_checks_the_entire_foreign_sell_reservation_before_its_release() {
    let bid = limit(true, ROUND_BASE, 12);
    let read = |balance, closing| {
        let (mut a, mut b) = mixed_credit(bid, 2, Some(balance));
        b.book.0.insert(h(33), listing_marker(h(33), h(closing)));
        a.refunds.insert(h(31), refund::Rows::fixture(h(6),h(12),h(31),bid,None));
        b.refunds.insert(h(31), refund::Rows::fixture(h(10),h(13),h(31),bid,Some((h(30),50_000))));
        a.compare_with_order_steps(b, point()).unwrap()["assetEffect"].clone()
    };
    // Twenty minus the credit funds the full fifteen before cancellation.
    // A net zero reservation delta cannot fund an otherwise short sale.
    assert_eq!(read(20,34)["effectiveAtoms"], "9");
    assert!(read(19,34).is_null());
    assert!(read(20,39).is_null());
}

fn competing_close(target: Hash64, replace: bool) -> Order {
    order(if replace {
        Side::Replace { target, period:ROUND_BASE, buy:false, lots:5, tick:100, max_fee:9000, expires_ms:600, nonce:12 }
    } else {
        Side::Cancel { target, period:ROUND_BASE, nonce:12 }
    })
}

#[test]
fn mandatory_listing_close_excludes_another_attempt_but_never_funds_the_earlier_transfer() {
    // 31 and 32 compete for nonce 12. The selected opening 33 and
    // closing 34 consume 13 and 14. Only 34 can release the 15 atoms.
    let read = |case, replace, modern: bool| {
        let (mut a, mut b) = mixed_credit(competing_close(h(33), replace), 2, Some(if case == 1 { 19 } else { 20 }));
        match case {
            2 => { a.book.0.remove(&h(33)); }
            3 => { b.book.0.insert(h(33), listing_marker(h(33), h(77))); }
            4 => { b.book.0.get_mut(&h(33)).unwrap()["cancelBlock"] = json!(h(80)); }
            5 => { a.foreign.positions.verified = None; b.foreign = a.foreign.clone(); }
            6 => { *b.shared.as_mut().unwrap().wallet(h(30)).unwrap() += 15; }
            7 => { b.book.0.remove(&h(31)); }
            8 => { a.book.0.insert(h(31), open(h(31), false)); }
            _ => {}
        }
        if modern { a.compare_with_order_steps(b,point()) } else { a.compare(b,point()) }.unwrap()
    };
    for replace in [false, true] {
        let ok = read(0, replace, true);
        assert_eq!(ok, read(0, replace, false));
        assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
        assert!(ok["assetEffect"]["releasedAtoms"].is_null() && ok["assetEffect"]["refundSompi"].is_null());
        assert!(ok.get("fundedRefund").is_none());
        assert_eq!(ok["nonceUse"]["writers"], json!([{"transaction":h(7),"nonce":"6"}]));
        assert!(ok["nonceUse"].get("orderedWriters").is_none());
        let cases = if replace { 8 } else { 6 };
        for case in 1..=cases {
            assert!(read(case, replace, true)["assetEffect"].is_null(), "replace={replace} case={case}");
        }
    }
}

#[test]
fn surviving_hold_excludes_a_foreign_close_only_on_matching_live_order_rows() {
    let read = |case, replace| {
        let (mut a, mut b) = mixed_credit(competing_close(h(50), replace), if case == 1 { 5 } else { 2 }, None);
        let mut held = open(h(50), false);
        held["owner"] = json!(h(30));
        match case {
            2 => held["owner"] = json!(h(3)),
            3 => held["model"] = json!(h(70)),
            4 => held["orderId"] = json!(h(51)),
            5 => held["heldAtoms"] = json!("14"),
            6 => held = json!({"status":"not-found"}),
            7 => held["period"] = json!(ROUND_BASE + 1),
            _ => {}
        }
        if case != 8 { a.book.0.insert(h(50), held.clone()); }
        if case == 9 { held["expiresMs"] = json!(700); }
        if case != 10 { b.book.0.insert(h(50), held); }
        a.compare_with_order_steps(b,point()).unwrap()
    };
    for replace in [false, true] {
        let ok = read(0, replace);
        assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
        assert!(ok.get("fundedRefund").is_none());
        for case in 1..=10 {
            assert!(read(case, replace)["assetEffect"].is_null(), "replace={replace} case={case}");
        }
    }
}

#[test]
fn prior_cancel_excludes_stale_retry_without_assigning_the_prior_refund() {
    let read = |block, closing, changed| {
        let (mut a, mut b) = mixed_credit(competing_close(h(50), false), 2, None);
        let mut prior = listing_marker(h(50), h(closing));
        prior["block"] = json!(h(block));
        prior["cancelBlock"] = json!(h(block));
        a.book.0.insert(h(50), prior.clone());
        if changed { prior["cancelTransaction"] = json!(h(91)); }
        b.book.0.insert(h(50), prior);
        a.compare_with_order_steps(b, point()).unwrap()
    };
    let ok = read(6, 89, false);
    assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
    assert!(ok["assetEffect"]["releasedAtoms"].is_null() && ok["assetEffect"]["refundSompi"].is_null());
    assert!(ok.get("fundedRefund").is_none());
    for (block, closing, changed) in [(10, 89, false), (6, 31, false), (6, 89, true), (6, 50, false)] {
        assert!(read(block, closing, changed)["assetEffect"].is_null());
    }
}

#[test]
fn foreign_order_expiry_uses_the_accepting_window_and_checked_order_index() {
    let ask = limit(false, ROUND_BASE, 12);
    let read = |deadline, missing, modern: bool| {
        let (a, mut b) = mixed_credit(Order { deadline, ..ask }, 2, None);
        assert!(a.competing_bids().is_empty());
        if missing { b.book.0.remove(&h(31)); }
        if modern { a.compare_with_order_steps(b,point()) } else { a.compare(b,point()) }.unwrap()
    };
    let ok = read(19, false, true);
    assert_eq!(ok, read(19, false, false));
    assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
    assert!(ok.get("fundedRefund").is_none());
    assert!(read(20, false, true)["assetEffect"].is_null());
    assert!(read(19, true, true)["assetEffect"].is_null());
}

#[test]
fn foreign_movement_window_is_checked_at_acceptance_without_borrowing_its_nonce() {
    let local = order(Side::Transfer { recipient:h(4), atoms:9, nonce:6 });
    let credit = order(Side::Transfer { recipient:h(3), atoms:5, nonce:6 });
    let candidates = BTreeMap::from([(h(7), local)]);
    let run = |deadline, verified_order, slot, remote, recipient, windows| {
        let mut f = ForeignWriters::default();
        f.record_position(h(7), local, Some(h(3)), h(9), 4);
        for (id, index, packet) in [
            (h(31), 1, Order { deadline, side:Side::Transfer { recipient:h(3), atoms:6, nonce:6 }, ..credit }),
            (h(32), slot, credit),
        ] {
            f.observe(local, h(3), id, packet, h(30));
            f.record_position(id, packet, Some(h(30)), h(9), index);
        }
        if verified_order { f.positions.verified = Some(verified(&[6, 9])); }
        let snapshot = |post, next, balance, dest, other| {
            let mut r = rows(post, &candidates, next, Book::default(), balance, dest, 0);
            r.shared = Some(r.balances.take().unwrap().with_account(h(30), next, other, h(30), 0));
            r.foreign = f.clone();
            r
        };
        let a = snapshot(false, 6, 4, 0, 12);
        let b = snapshot(true, 7, 0, recipient, remote);
        if windows { a.compare_with_windows(b, point()) } else { a.compare(b, point()) }.unwrap()
    };
    for deadline in [19, 4021, u64::MAX] {
        let result = run(deadline, true, 2, 7, 9, true);
        // A local checkpoint with no writer list reopens through the
        // original view. Its authenticated account result must agree.
        assert_eq!(result, run(deadline, true, 2, 7, 9, false));
        assert_eq!(result["assetEffect"]["effectiveAtoms"], "9");
        assert_eq!(result["nonceUse"]["writers"], json!([{"transaction":h(7),"nonce":"6"}]));
        assert!(result["nonceUse"].get("orderedWriters").is_none());
        for unresolved in [
            run(deadline, false, 2, 7, 9, true),
            run(deadline, true, 5, 7, 9, true), // a later credit cannot fund the debit
            run(deadline, true, 2, 6, 9, true),
            run(deadline, true, 2, 7, 8, true),
        ] {
            assert!(unresolved["assetEffect"].is_null());
        }
    }
    // Both candidates remain live at the inclusive endpoints. The wallet
    // delta alone cannot decide which one supplied the funds.
    for deadline in [20, 4020] {
        assert!(run(deadline, true, 2, 7, 9, true)["assetEffect"].is_null());
    }
}

#[test]
fn foreign_delegation_expiry_recomputes_the_suffix_and_preserves_the_grant() {
    let target = order(Side::Transfer { recipient:h(4), atoms:9, nonce:6 });
    let candidates = BTreeMap::from([(h(7), target)]);
    let delegated = |recipient, nonce| order(Side::TransferFrom { owner:h(30), recipient, atoms:1, nonce });
    let run = |deadline, allowance, remainder, remote, recipient| {
        let mut f = ForeignWriters::default();
        f.record_position(h(7), target, Some(h(3)), h(9), 4);
        // If slot 1 is ineligible, slot 2 also cannot consume the
        // subsequent nonce, even though its own window is live.
        for (index, packet) in [
            (1, Order { deadline, ..delegated(h(3), 20) }),
            (2, order(Side::Transfer { recipient:h(3), atoms:5, nonce:21 })),
            (3, order(Side::Transfer { recipient:h(3), atoms:5, nonce:20 })),
            (5, delegated(h(4), 21)),
        ] {
            let id = h(30 + index as u64);
            f.observe(target, h(3), id, packet, h(30));
            f.record_position(id, packet, Some(h(30)), h(9), index);
        }
        f.positions.verified = Some(verified(&[6, 9]));
        let snapshot = |post, next, balance, dest, nonce, other, allowed| {
            let mut r = rows(post, &candidates, next, Book::default(), balance, dest, 0);
            r.shared = Some(r.balances.take().unwrap().with_account(h(30), nonce, other, h(30), allowed));
            r.foreign = f.clone();
            r
        };
        snapshot(false, 6, 4, 0, 20, 6, allowance)
            .compare_with_windows(snapshot(true, 7, 0, recipient, 22, remote, remainder), point()).unwrap()
    };
    let ok = run(19, 1, 0, 0, 10);
    assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
    assert!(ok["assetEffect"]["allowanceAfterAtoms"].is_null());
    for missing in [
        run(20, 1, 0, 0, 10), // both first packets are eligible
        run(19, 0, 0, 0, 10), // no allowance for the surviving spend
        run(19, 1, 1, 0, 10),
        run(19, 1, 0, 1, 10),
        run(19, 1, 0, 0, 9),
    ] {
        assert!(missing["assetEffect"].is_null());
    }
}

#[test]
fn foreign_approval_overwrite_cannot_hide_different_allowances_at_the_target() {
    let spend = order(Side::TransferFrom { owner: h(30), recipient: h(4), atoms: 9, nonce: 6 });
    let local = BTreeMap::from([(h(7), spend)]);
    let read = |other, deadline| {
        let mut f = ForeignWriters::default();
        f.record_position(h(7), spend, Some(h(3)), h(9), 4);
        for (index, atoms, nonce) in [(1, 12, 20), (2, other, 20), (5, 33, 21)] {
            let mut grant = order(Side::Approve { spender: h(3), atoms, nonce });
            if index == 2 { grant.deadline = deadline; }
            f.record_position(h(30 + index as u64), grant, Some(h(30)), h(9), index);
        }
        f.conflict = true;
        f.positions.verified = Some(verified(&[6, 9]));
        let snapshot = |post, nonce, owner_nonce, source, recipient, allowance| {
            let mut r = rows(post, &local, nonce, Book::default(), source, recipient, allowance);
            let m = MovementRows { order: spend, signer: h(3), nonce, owner_nonce, source, destination: Some(recipient), allowance };
            r.action = ActionRows::fixture(spend, h(3), nonce, Some(m));
            r.shared = Some(Balances::fixture(nonce, h(3), h(4), 0, recipient, 0)
                .with_account(h(30), owner_nonce, source, h(3), allowance));
            r.foreign = f.clone();
            r
        };
        snapshot(false, 6, 20, 10, 0, 0).compare_target(snapshot(true, 7, 22, 1, 9, 33), point()).unwrap()
    };
    assert_eq!(read(12, 20)["assetEffect"]["allowanceAfterAtoms"], "3");
    assert!(read(13, 20)["assetEffect"].is_null());
    assert!(read(8, 20)["assetEffect"].is_null());
    for deadline in [19, 4021] {
        let verified = read(13, deadline);
        assert_eq!(verified["assetEffect"]["allowanceBeforeAtoms"], "12");
        assert_eq!(verified["assetEffect"]["allowanceAfterAtoms"], "3");
        assert_eq!(verified["assetEffect"]["effectiveAtoms"], "9");
    }
}

#[test]
fn competing_payers_match_all_small_credit_and_debit_subsequences() {
    // For every ordering, independently pick one of two debits and one
    // of two credits. Only a debit preceding the target is admissible.
    let send = |recipient, atoms, nonce| order(Side::Transfer { recipient: h(recipient), atoms, nonce });
    let local = BTreeMap::from([(h(1), send(4, 3, 5)), (h(2), send(4, 3, 5)), (h(7), send(4, 9, 6))]);
    for mut code in 0..120usize {
        let mut slots = [1usize, 2, 3, 4, 5];
        for i in (1..5).rev() {
            slots.swap(i, code % (i + 1));
            code /= i + 1;
        }
        let [left, right, first, second, target] = slots;
        let mut f = ForeignWriters::default();
        for (id, index) in [(1, left), (2, right), (7, target)] {
            f.record_position(h(id), local[&h(id)], Some(h(3)), h(9), index);
        }
        for (id, index) in [(31, first), (32, second)] {
            f.record_position(h(id), send(3, 12, 5), Some(h(30)), h(9), index);
        }
        f.positions.verified = Some(verified(&[6, 9]));
        f.conflict = true;
        for opening in [0u128, 2, 3, 11, 12] {
            let mut possible = false;
            let mut safe = true;
            for debit in [left, right].into_iter().filter(|&i| i < target) {
                for credit in [first, second] {
                    possible = true;
                    let mut funds = opening as i32;
                    for i in 1..=5 {
                        funds += if i == credit { 12 } else if i == debit { -3 } else if i == target { -9 } else { 0 };
                        safe &= funds >= 0;
                    }
                }
            }
            let mut a = rows(false, &local, 5, Book::default(), opening, 0, 0);
            let mut b = rows(true, &local, 7, Book::default(), opening, 12, 0);
            a.foreign = f.clone();
            b.foreign = f.clone();
            a.shared = Some(a.balances.take().unwrap().with_account(h(30), 5, 12, h(30), 0));
            b.shared = Some(b.balances.take().unwrap().with_account(h(30), 6, 0, h(30), 0));
            let result = a.compare_target(b, AssetPoint { source_index: target as u32, ..point() });
            assert_eq!(result.is_some(), possible, "{slots:?}");
            if let Some(value) = result {
                assert_eq!(value["assetEffect"]["effectiveAtoms"] == "9", safe, "{slots:?}, opening={opening}");
            }
        }
    }
}


#[test]
fn full_funded_refund_excludes_only_the_unplaced_bid_on_checked_roots() {
    let bid = limit(true, ROUND_BASE, 5);
    let transfer = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 5 });
    let local = BTreeMap::from([(h(7), transfer), (h(12), bid)]);
    let read = |pre: Option<Value>, post: Option<Value>, due, old_due, root, enhanced| {
        let mut f = ForeignWriters::default();
        f.record_position(h(12), bid, Some(h(3)), h(9), 2);
        f.record_position(h(7), transfer, Some(h(3)), h(9), 4);
        f.positions.verified = Some(verified(&[6, 9]));
        let mut a = rows(false, &local, 5, Book::default(), 9, 0, 0);
        let mut b = rows(true, &local, 6, Book::default(), 0, 9, 0);
        if let Some(row) = pre { a.book.0.insert(h(12), row); }
        if let Some(row) = post { b.book.0.insert(h(12), row); }
        a.refunds.insert(h(12), refund::Rows::fixture(h(6), h(12), h(12), bid, old_due));
        b.refunds.insert(h(12), refund::Rows::fixture(h(10), root, h(12), bid, due));
        a.foreign = f.clone();
        b.foreign = f;
        if enhanced { a.compare_target(b, point()) } else { a.compare(b, point()) }.unwrap()
    };
    let absent = || Some(json!({"status":"not-found"}));
    let due = Some((h(3), 50_000));
    let ok = read(absent(), absent(), due, None, h(13), true);
    assert_eq!(ok["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(ok["nonceUse"]["orderedWriters"][0]["refundRecord"]["sompi"], "50000");
    assert_eq!(ok["nonceUse"]["orderedWriters"][0]["applied"], false);
    assert_eq!(ok["nonceUse"]["writers"], json!([{"transaction":h(7),"nonce":"5"}]));
    assert!(ok.get("fundedRefund").is_none());
    for unknown in [
        read(absent(), absent(), due, None, h(13), false),
        read(None, absent(), due, None, h(13), true),
        read(absent(), None, due, None, h(13), true),
        read(absent(), Some(json!({"status":"cancelled"})), due, None, h(13), true),
        read(absent(), Some(json!({"status":"self-match-prevented"})), due, None, h(13), true),
        read(absent(), absent(), due, None, h(88), true),
        read(absent(), absent(), due, due, h(13), true),
        read(absent(), absent(), None, None, h(13), true),
        read(absent(), absent(), Some((h(4), 50_000)), None, h(13), true),
        read(absent(), absent(), Some((h(3), 49_999)), None, h(13), true),
    ] {
        assert!(unknown["assetEffect"].is_null());
        assert!(unknown["nonceUse"]["consumed"].is_null());
        assert!(unknown["nonceUse"].get("orderedWriters").is_none());
    }
}

#[test]
fn acceptance_window_excludes_only_dead_candidates_and_does_not_create_a_refund() {
    let send = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 5 });
    let read = |other: Order, windows: bool, authenticated: bool, before: u128| {
        let group = BTreeMap::from([(h(7), send), (h(15), other)]);
        let mut f = ForeignWriters::default();
        f.record_position(h(15), other, Some(h(3)), h(9), 2);
        f.record_position(h(7), send, Some(h(3)), h(9), 4);
        if authenticated { f.positions.verified = Some(verified(&[6, 9])); }
        let mut a = rows(false, &group, 5, Book::default(), before, 0, 0);
        let mut b = rows(true, &group, 6, Book::default(), 0, 9, 0);
        a.foreign = f.clone();
        b.foreign = f;
        if windows { a.compare_with_windows(b, point()) } else { a.compare_target(b, point()) }.unwrap()
    };
    for (other, kind, reason) in [
        (Order { deadline: 19, ..send }, "transfer", "expired"),
        (Order { deadline: 4021, ..send }, "transfer", "too-long"),
        (Order { deadline: u64::MAX, ..order(Side::Approve { spender: h(3), atoms: 1, nonce: 5 }) }, "approve", "too-long"),
        (Order { deadline: 19, ..limit(true, ROUND_BASE, 5) }, "limit", "expired"),
    ] {
        let result = read(other, true, true, 9);
        let writers = &result["nonceUse"]["orderedWriters"];
        assert_eq!(writers[0]["windowRecord"], json!({"kind":kind,"deadline":other.deadline.to_string(),"reason":reason}));
        assert_eq!(writers[0]["applied"], false);
        assert!(writers[0].get("refundRecord").is_none() && result.get("fundedRefund").is_none());
        assert_eq!(writers[1]["applied"], true);
        assert_eq!(result["assetEffect"]["effectiveAtoms"], "9");
        for old in [read(other, false, true, 9), read(other, true, false, 9), read(other, true, true, 8)] {
            assert!(old["assetEffect"].is_null());
        }
    }
    for other in [send, Order { deadline: 4020, ..send }, Order { deadline: 4021, ..limit(false, ROUND_BASE, 5) }] {
        let result = read(other, true, true, 9);
        assert!(result["nonceUse"]["orderedWriters"].is_null());
        assert!(result["assetEffect"].is_null());
    }
}

#[test]
fn deadline_and_refund_can_jointly_identify_one_of_three_candidates() {
    let bid = limit(true, ROUND_BASE, 5);
    let send = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 5 });
    let stale = Order { deadline: 19, ..send };
    let group = BTreeMap::from([(h(7), send), (h(15), stale), (h(16), bid)]);
    let mut f = ForeignWriters::default();
    for (id, index) in [(h(15), 2), (h(16), 3), (h(7), 4)] {
        f.record_position(id, group[&id], Some(h(3)), h(9), index);
    }
    f.positions.verified = Some(verified(&[6, 9]));
    let book = || Book(BTreeMap::from([(h(16), json!({"status":"not-found"}))]));
    let mut a = rows(false, &group, 5, book(), 9, 0, 0);
    let mut b = rows(true, &group, 6, book(), 0, 9, 0);
    a.foreign = f.clone();
    b.foreign = f;
    a.refunds.insert(h(16), refund::Rows::fixture(h(6), h(12), h(16), bid, None));
    b.refunds.insert(h(16), refund::Rows::fixture(h(10), h(13), h(16), bid, Some((h(3), 50_000))));
    let result = a.compare_with_windows(b, point()).unwrap();
    let writers = &result["nonceUse"]["orderedWriters"];
    assert_eq!(writers[0]["windowRecord"]["reason"], "expired");
    assert_eq!(writers[1]["refundRecord"]["sompi"], "50000");
    assert_eq!(writers[2]["applied"], true);
    assert_eq!(result["assetEffect"]["effectiveAtoms"], "9");
    assert!(result.get("fundedRefund").is_none());
}

// The requested packet always has its own nonce. Its opening and/or
// closing counterpart has a rival, and a separate transfer tie remains.
// Closing and replacement markers are the only evidence of the transient
// holds. The two wallet snapshots deliberately do not encode their size.
fn tied_listing(
    side: Side, buy: bool, proof: bool, first_marker: Hash64, last_marker: Hash64,
    predecessor: bool, version: WriterScope,
) -> Option<Value> {
    let opening = !matches!(side, Side::Limit { .. });
    let closing = !matches!(side, Side::Cancel { .. });
    let mut entries = vec![(7, 4, order(side))];
    let mut before = Book::default();
    let mut after = Book::default();
    if opening {
        entries.extend([(5, 1, limit(buy, ROUND_BASE, 5)), (15, 2, limit(!buy, ROUND_BASE, 5))]);
        if predecessor {
            before.0.insert(h(5), json!({"status":"not-found"}));
        }
        before.0.insert(h(15), json!({"status":"not-found"}));
        after.0.insert(h(5), listing_marker(h(5), first_marker));
        after.0.insert(h(15), json!({"status":"not-found"}));
    }
    if closing {
        let cancel = order(Side::Cancel { period: ROUND_BASE, target: h(7), nonce: 7 });
        entries.extend([(8, 5, cancel), (18, 6, cancel)]);
        before.0.insert(h(7), json!({"status":"not-found"}));
        after.0.insert(h(7), listing_marker(h(7), last_marker));
    }
    let tail = if closing { 8 } else { 7 };
    for id in [21, 22] {
        entries.push((id, id as usize, order(Side::Transfer { recipient: h(4), atoms: 3, nonce: tail })));
    }
    let mut candidates = BTreeMap::new();
    let mut f = ForeignWriters::default();
    for (id, index, packet) in entries {
        candidates.insert(h(id), packet);
        f.record_position(h(id), packet, Some(h(3)), h(9), index);
    }
    if proof { f.positions.verified = Some(verified(&[6, 9])); }
    let mut a = rows(false, &candidates, if opening { 5 } else { 6 }, before, 21, 0, 0);
    let mut b = rows(true, &candidates, tail + 1, after, 18, 3, 0);
    a.foreign = f.clone();
    b.foreign = f;
    a.compare_scope(b, point(), false, version)
}

#[test]
fn replacement_uses_both_indexed_pairs_without_selecting_an_unrelated_transfer() {
    for buy in [true, false] {
        let replace = Side::Replace { period: ROUND_BASE, target: h(5), buy, nonce: 6,
            lots: 4, tick: 101, max_fee: 9000, expires_ms: 600 };
        let inspect = |proof, first, last, prior, scope| {
            tied_listing(replace, buy, proof, h(first), h(last), prior, scope).unwrap()
        };
        let result = inspect(true, 7, 8, true, WriterScope::WithWindows);
        for scope in [WriterScope::Complete, WriterScope::Target] {
            assert_eq!(result, inspect(true, 7, 8, true, scope));
        }
        assert_eq!(result["nonceUse"]["consumed"], true);
        assert_eq!(result["nonceUse"]["writers"].as_array().unwrap().len(), 7);
        assert!(result["nonceUse"].get("orderedWriters").is_none());
        let change = &result["assetEffect"];
        assert_eq!(change["version"], 3);
        assert_eq!(change["cancelledOrderId"], json!(h(5)));
        assert_eq!(change["orderId"], json!(h(7)));
        assert_eq!(change["auctionClose"]["transaction"], json!(h(8)));
        assert_eq!(change["auctionClose"]["nonce"], "7");
        assert_eq!(change["filledAtoms"], "0");
        if buy {
            assert_eq!(change["refundSompi"], "50000");
            assert_eq!(change["reservedSompi"], "40400");
            assert_eq!(change["heldSompi"], "0");
            assert!(change["releasedAtoms"].is_null());
        } else {
            assert_eq!(change["releasedAtoms"], "15");
            assert_eq!(change["reservedAtoms"], "12");
            assert_eq!(change["heldAtoms"], "0");
            assert!(change["refundSompi"].is_null());
        }
        for (proof, first, last, prior) in [(false,7,8,true),(true,90,8,true),(true,7,90,true),(true,7,8,false)] {
            let missing = inspect(proof, first, last, prior, WriterScope::WithWindows);
            assert!(missing["assetEffect"].is_null());
        }
    }
}

#[test]
fn unique_listing_leg_needs_the_exact_adjacent_cancel_marker_for_the_competing_leg() {
    let opening = limit(true, ROUND_BASE, 6).side;
    let closing = Side::Cancel { target:h(5), period:ROUND_BASE, nonce:6 };
    let inspect = |side, first, last| {
        tied_listing(side, true, true, h(first), h(last), true, WriterScope::WithWindows).unwrap()["assetEffect"].clone()
    };
    let placed = inspect(opening, 7, 8);
    assert_eq!(placed["auctionClose"]["transaction"], json!(h(8)));
    assert_eq!(placed["reservedSompi"], "50000");
    assert!(placed["refundSompi"].is_null());
    let closed = inspect(closing, 7, 8);
    assert_eq!(closed["refundSompi"], "50000");
    assert!(closed["reservedSompi"].is_null());
    assert!(inspect(opening, 7, 80).is_null());
    assert!(inspect(closing, 70, 8).is_null());
}

#[test]
fn replacement_steps_distinguish_the_prior_refund_and_the_next_close() {
    let side = Side::Replace { period: ROUND_BASE, target: h(5), buy: true, nonce: 6,
        lots: 4, tick: 101, max_fee: 9000, expires_ms: 600 };
    let inspect = |proof, scope| tied_listing(side, true, proof, h(7), h(8), true, scope).unwrap();
    let out = inspect(true, WriterScope::WithSteps);
    let steps = &out["orderSteps"];
    assert_eq!(steps["settlement"], "provisional");
    let events = steps["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["kind"], "release");
    assert_eq!(events[0]["openingHere"]["transaction"], json!(h(5)));
    assert_eq!(events[0]["sompi"], "50000");
    assert_eq!(events[1]["kind"], "reserve");
    assert_eq!(events[1]["sompi"], "40400");
    assert_eq!(events[2]["closing"]["transaction"], json!(h(8)));
    assert!(events[2].get("refundKey").is_none());
    assert!(inspect(false, WriterScope::WithSteps)["orderSteps"].is_null());
    assert!(inspect(true, WriterScope::WithWindows).get("orderSteps").is_none());
}

#[test]
fn selected_steps_reconcile_the_accepting_block_before_any_later_maker_trades() {
    let reserve=json!({"kind":"reserve","order":h(7),"lots":"4","lotAtoms":"3","tick":"100","buy":true});
    let fill=|maker,taker,seq| json!({"maker":h(maker),"taker":h(taker),"tradeSequence":seq,
        "block":h(10),"tradeIndex":"0","lots":"1","tick":"100","costSompi":"10000","sellerNetSompi":"9500",
        "burnSompi":"500","creatorSompi":"0"});
    let a=fill(6,7,"4");
    let b=fill(7,8,"5");
    let mut later=fill(7,9,"6");
    later["block"]=json!(h(11));
    let event=|mut f:Value| {
        f["kind"]=json!("fill");
        f["tradeIndex"]=json!(0);
        f["taker"]=json!({"transaction":f["taker"]});
        f
    };
    let steps=json!({"accepting":h(10),"sourceAction":{"transaction":h(7)},
        "events":[reserve,event(a.clone()),event(b.clone())]});
    let read=|fills:Vec<Value>, partial| AssetRows::selected_placement_steps(&steps,&json!({"orderId":h(7),
        "lots":"4","lotAtoms":"3","tick":"100","buy":true,"fills":fills,"fillsTruncated":partial}),h(10),h(7));
    assert_eq!(read(vec![a.clone(),b.clone(),later.clone()],false),Some(true));
    assert_eq!(read(vec![b.clone(),later.clone()],true),None);
    assert_eq!(read(vec![b.clone(),later.clone()],false),Some(false));
    assert_eq!(read(vec![b.clone(),a.clone()],true),Some(false));
    assert_eq!(read(vec![a.clone(),later,b.clone()],true),Some(false));
    for field in ["taker","maker","burnSompi","creatorSompi","costSompi","tradeSequence","tradeIndex"] {
        let mut changed=b.clone();
        changed[field]=json!("999");
        assert_eq!(read(vec![a.clone(),changed],true),Some(false));
    }
}

#[test]
fn provisional_fills_require_later_maker_credit_and_exact_fee_and_improvement() {
    let inspect = |index, burn, improvement, maker: Option<(usize, u64, u32)>| {
        let mut row = partial(h(7));
        row["tradeLinks"] = json!([
            {"maker":h(29),"taker":h(7),"tradeSequence":4,"tradeIndex":0,"tick":97,"lots":1,
             "costSompi":9700,"sellerNetSompi":9000,"creatorSompi":0,"burnSompi":burn,"block":h(10)},
            {"maker":h(7),"taker":h(30),"tradeSequence":5,"tradeIndex":0,"tick":100,"lots":1,
             "costSompi":10000,"sellerNetSompi":9500,"creatorSompi":0,"burnSompi":500,"block":h(10)}
        ]);
        row["executionSplit"] = json!({"takerLots":1,"makerLots":1,"postedLots":4,"selfPreventedLots":0,
            "priceImprovementSompi":improvement});
        let o = limit(true, CONTINUOUS, 5);
        let candidates = BTreeMap::from([(h(7),o)]);
        let mut a = rows(false, &candidates, 5, Book::default(), 0, 0, 0);
        let mut b = rows(true, &candidates, 6, Book(BTreeMap::from([(h(7),row)])), 0, 0, 0);
        let mut f = ForeignWriters::default();
        if let Some((slot, owner, tick)) = maker {
            let ask = order(Side::Limit { buy: false, period: CONTINUOUS, nonce: 1, lots: 1, tick, max_fee: 9000, expires_ms: 600 });
            f.record_position(h(29), ask, Some(h(owner)), h(9), slot);
        }
        f.record_position(h(7), o, Some(h(3)), h(9), 4);
        f.record_position(h(30), limit(false, CONTINUOUS, 1), Some(h(66)), h(9), index);
        f.positions.verified = Some(verified(&[6,9]));
        a.foreign = f.clone();
        b.foreign = f;
        a.order_steps(&b, point(), &Amounts { filled: Some(6), improvement: Some(300), ..Default::default() })
    };
    let events = &inspect(5, 700, 300, None).unwrap()["events"];
    assert_eq!(events[1]["priceImprovementSompi"], "300");
    assert_eq!(events[2]["taker"]["sourceIndex"], 5);
    assert_eq!(events[2]["sellerOrder"], json!(h(30)));
    assert!(inspect(5, 700, 300, Some((3, 65, 97))).is_some());
    for maker in [(6, 65, 97), (3, 3, 97), (3, 65, 96)] {
        assert!(inspect(5, 700, 300, Some(maker)).is_none());
    }
    assert!(inspect(3, 700, 300, None).is_none());
    assert!(inspect(5, 701, 300, None).is_none());
    assert!(inspect(5, 700, 301, None).is_none());
}
