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
