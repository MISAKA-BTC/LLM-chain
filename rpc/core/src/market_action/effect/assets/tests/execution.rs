use super::*;

fn scheduled_cross(source: Hash64, index: usize, resting: bool) -> (AssetRows, AssetRows) {
    let (mut a, mut b) = cross_rows(3);
    let mut f = a.foreign.clone();
    f.record_position(h(7), a.scope.1, Some(h(3)), h(9), 4);
    f.record_position(h(40), limit(false, CONTINUOUS, 6), Some(h(30)), source, index);
    if resting {
        let local = BTreeMap::from([(h(7), a.scope.1)]);
        // One older fill was already in the starting wallet. Only the
        // second fill for 3 belongs to this acceptance.
        b.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][0]["block"] = json!(h(99));
        a.book.0.remove(&h(5));
        a = rows(false, &local, 6, a.book, 6, 0, 0);
        b = rows(true, &local, 7, b.book, 0, 9, 0);
    } else {
        f.record_position(h(5), a.scope.2[&h(5)], Some(h(3)), h(9), 1);
    }
    a.foreign = f.clone();
    b.foreign = f;
    a.shared = Some(a.balances.clone().unwrap().with_account(h(30), 6, 15, h(30), 0));
    b.shared = Some(b.balances.clone().unwrap().with_account(h(30), 7, 0, h(30), 0));
    (a, b)
}

fn effect((a, b): (AssetRows, AssetRows)) -> Value {
    a.compare(b, point()).unwrap()["assetEffect"].clone()
}

#[test]
fn maker_credit_is_spendable_once_at_the_incoming_ask_slot() {
    for resting in [false, true] {
        assert_eq!(effect(scheduled_cross(h(9), 3, resting))["effectiveAtoms"], "9");
        for (source, index) in [(h(9), 4), (h(9), 5), (h(50), 3)] {
            assert!(effect(scheduled_cross(source, index, resting)).is_null());
        }
    }
    assert_eq!(effect(scheduled_cross(h(6), 8, true))["effectiveAtoms"], "9");
    // A selected-parent sale cannot hit a buy in a subsequent merge body.
    assert!(effect(scheduled_cross(h(6), 8, false)).is_null());
    for (nonce, amount) in [(7, 1), (8, 0)] {
        let (a, mut b) = scheduled_cross(h(9), 3, false);
        b.shared = Some(b.balances.clone().unwrap().with_account(h(30), nonce, amount, h(30), 0));
        assert!(effect((a, b)).is_null());
    }
}

#[test]
fn incomplete_or_different_maker_rows_never_supply_missing_funds() {
    for resting in [false, true] {
        for key in ["tradeLinks", "owner", "tick", "priority"] {
            let (a, mut b) = scheduled_cross(h(9), 3, resting);
            b.book.0.get_mut(&h(5)).unwrap().as_object_mut().unwrap().remove(key);
            assert!(effect((a, b)).is_null());
        }
        let (a, mut b) = scheduled_cross(h(9), 3, resting);
        b.book.0.get_mut(&h(5)).unwrap()["fillsTruncated"] = json!(true);
        assert!(effect((a, b)).is_null());
        let (a, mut b) = scheduled_cross(h(9), 3, resting);
        b.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][1]["taker"] = json!(h(90));
        assert!(effect((a, b)).is_null());
        let (a, mut b) = scheduled_cross(h(9), 3, resting);
        *b.shared.as_mut().unwrap().wallet(h(3)).unwrap() = 3;
        assert!(effect((a, b)).is_null());
    }
}

#[test]
fn foreign_listing_hold_and_release_use_the_recipients_own_interval() {
    let transfer = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 6 });
    let local = BTreeMap::from([(h(7), transfer)]);
    let sell = limit(false, ROUND_BASE, 5);
    let run = |close, marker, start: u128, end| {
        let mut f = ForeignWriters::default();
        f.record_position(h(7), transfer, Some(h(3)), h(9), 4);
        f.observe(transfer, h(3), h(5), sell, h(4));
        f.record_position(h(5), sell, Some(h(4)), h(9), 2);
        if close {
            let cancel = order(Side::Cancel { target: h(5), period: ROUND_BASE, nonce: 6 });
            f.observe(transfer, h(3), h(50), cancel, h(4));
            f.record_position(h(50), cancel, Some(h(4)), h(9), 3);
        }
        let mut a = rows(false, &local, 6, Book(BTreeMap::from([(h(5), json!({"status":"not-found"}))])), 9, start, 0);
        let mut b = rows(true, &local, 7, Book(BTreeMap::from([(h(5), marker)])), 0, end, 0);
        a.foreign = f.clone();
        b.foreign = f;
        a.shared = Some(a.balances.take().unwrap().with_account(h(4), 5, start, h(4), 0));
        b.shared = Some(b.balances.take().unwrap().with_account(h(4), if close { 7 } else { 6 }, end, h(4), 0));
        effect((a, b))
    };
    let mut placed = open(h(5), false);
    placed["owner"] = json!(h(4));
    assert_eq!(run(false, placed, 15, 9)["effectiveAtoms"], "9");
    assert!(run(false, open(h(5), false), 15, 9).is_null());
    assert_eq!(run(true, listing_marker(h(5), h(50)), 15, 24)["effectiveAtoms"], "9");
    assert!(run(true, listing_marker(h(5), h(49)), 15, 24).is_null());
    assert!(run(true, listing_marker(h(5), h(50)), 14, 23).is_null());
}

#[test]
fn independent_ask_in_another_body_may_credit_the_same_recipient() {
    // Two credits commute. Changing the maker to the sender here would
    // require an independent order witness for the debit.
    let (mut a, mut b) = scheduled_cross(h(50), 3, true);
    b.book.0.get_mut(&h(5)).unwrap()["owner"] = json!(h(4));
    a.shared = Some(Balances::fixture(6, h(3), h(4), 9, 0, 0).with_account(h(30), 6, 15, h(30), 0));
    b.shared = Some(Balances::fixture(7, h(3), h(4), 0, 12, 0).with_account(h(30), 7, 0, h(30), 0));
    let local = a.scope.2.clone();
    a.action = rows(false, &local, 6, Book::default(), 9, 0, 0).action;
    b.action = rows(true, &local, 7, Book::default(), 0, 12, 0).action;
    assert_eq!(effect((a, b))["effectiveAtoms"], "9");
}

#[test]
fn reopened_credit_must_precede_debit_in_the_same_selected_acceptance() {
    let scheduled = |accepting, blocks: &[u64]| {
        let (mut a, mut b) = scheduled_cross(h(50), 3, true);
        a.foreign.positions.verified = Some(crate::market_action::sources::CheckedOrder {
            parent: h(6),
            accepting,
            ranks: blocks.iter().enumerate().map(|(i, id)| (h(*id), i)).collect(),
        });
        b.foreign = a.foreign.clone();
        effect((a, b))
    };
    assert_eq!(scheduled(h(10), &[6, 50, 9])["effectiveAtoms"], "9");
    assert!(scheduled(h(10), &[6, 9, 50]).is_null());
    assert!(scheduled(h(10), &[6, 9]).is_null());
    assert!(scheduled(h(44), &[6, 50, 9]).is_null());
}
