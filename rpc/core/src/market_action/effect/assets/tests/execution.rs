use super::*;

fn scheduled_cross(source: Hash64, index: usize, resting: bool) -> (AssetRows, AssetRows) {
    let (mut a, mut b) = if resting { prior_bid_rows() } else { cross_rows(3) };
    let mut f = a.foreign.clone();
    f.record_position(h(7), a.scope.1, Some(h(3)), h(9), 4);
    f.record_position(h(40), limit(false, CONTINUOUS, 6), Some(h(30)), source, index);
    if !resting {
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
    a.book.0.get_mut(&h(5)).unwrap()["owner"] = json!(h(4));
    b.book.0.get_mut(&h(5)).unwrap()["owner"] = json!(h(4));
    a.shared = Some(Balances::fixture(6, h(3), h(4), 9, 0, 0).with_account(h(30), 6, 15, h(30), 0));
    b.shared = Some(Balances::fixture(7, h(3), h(4), 0, 12, 0).with_account(h(30), 7, 0, h(30), 0));
    let local = a.scope.2.clone();
    a.action = rows(false, &local, 6, Book::default(), 9, 0, 0).action;
    b.action = rows(true, &local, 7, Book::default(), 0, 12, 0).action;
    assert_eq!(effect((a, b))["effectiveAtoms"], "9");
}

#[test]
fn shared_resting_credits_require_the_selected_open_bid_and_its_exact_prefix() {
    for case in 0..7 {
        let (mut a, mut b) = scheduled_cross(h(9), 3, true);
        match case {
            0 => { a.book.0.remove(&h(5)); }
            1 => a.book.0.get_mut(&h(5)).unwrap()["owner"] = json!(h(4)),
            2 => a.book.0.get_mut(&h(5)).unwrap()["grossSompi"] = json!(9600),
            3 => a.book.0.get_mut(&h(5)).unwrap()["lastPriority"] = json!(5),
            4 => b.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][0]["block"] = json!(point().accepting),
            5 => b.book.0.get_mut(&h(5)).unwrap()["heldSompi"] = json!(40000),
            _ => {
                // The local wallet by itself would balance. The missing
                // pre-state must not downgrade the check to a local replay.
                a.shared = None;
            }
        }
        assert!(effect((a, b)).is_null());
    }
}

#[test]
fn a_signers_own_sale_can_also_credit_the_transfer_recipient() {
    let run = |start, end, recipient, original| {
        let (mut a, mut b) = prior_bid_rows();
        let transfer = a.scope.1;
        let sale = limit(false, CONTINUOUS, 5);
        let local = BTreeMap::from([(h(7), transfer), (h(40), sale)]);
        let mut f = ForeignWriters::default();
        f.record_position(h(40), sale, Some(h(3)), h(9), 2);
        f.record_position(h(7), transfer, Some(h(3)), h(9), 4);
        assert!(f.positions.overlaps(h(3), &local, false));
        a.book.0.get_mut(&h(5)).unwrap()["owner"] = json!(original);
        b.book.0.get_mut(&h(5)).unwrap()["owner"] = json!(h(4));
        b.book.0.get_mut(&h(40)).unwrap()["owner"] = json!(h(3));
        let mut a = rows(false, &local, 5, a.book, start, 0, 0);
        let mut b = rows(true, &local, 7, b.book, end, recipient, 0);
        for snapshot in [&mut a, &mut b] {
            snapshot.foreign = f.clone();
            snapshot.shared = snapshot.balances.take();
        }
        effect((a, b))
    };
    // 15 reserved for sale, 9 transferred. Buyer also receives one lot
    // worth 3 atoms, not the previous lot already in the old bid history.
    assert_eq!(run(24, 0, 12, h(4))["effectiveAtoms"], "9");
    assert!(run(23, 0, 12, h(4)).is_null());
    assert!(run(24, 0, 9, h(4)).is_null());
    assert!(run(24, 0, 15, h(4)).is_null());
    assert!(run(24, 0, 12, h(30)).is_null());
}

#[test]
fn shared_packets_never_override_an_ambiguous_source_position() {
    for id in [h(7), h(40)] {
        let (mut a, mut b) = scheduled_cross(h(9), 3, true);
        for r in [&mut a, &mut b] {
            r.foreign.observe_position(id, h(88), 1);
        }
        assert!(effect((a, b)).is_null());
    }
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

fn reopen(rows: &mut AssetRows, blocks: &[u64]) {
    rows.foreign.positions.verified = Some(crate::market_action::sources::CheckedOrder {
        parent: h(6),
        accepting: point().accepting,
        ranks: blocks.iter().enumerate().map(|(i, id)| (h(*id), i)).collect(),
    });
}

#[test]
fn reopened_local_application_keeps_rejected_orders_in_the_observation() {
    let run = |extra_nonce, blocks: &[u64], received| {
        let target = order(Side::TransferFrom { owner: h(3), recipient: h(4), atoms: 9, nonce: 6 });
        let approval = order(Side::Approve { spender: h(3), atoms: 20, nonce: 5 });
        let extra = order(Side::Cancel { target: h(82), period: CONTINUOUS, nonce: extra_nonce });
        let local = BTreeMap::from([(h(7), target), (h(51), approval), (h(52), extra)]);
        let mut a = rows(false, &local, 5, Book::default(), 9, 0, 0);
        let mut b = rows(true, &local, 7, Book::default(), 0, received, 11);
        a.foreign.record_position(h(7), target, Some(h(3)), h(9), 4);
        a.foreign.record_position(h(51), approval, Some(h(3)), h(50), 2);
        a.foreign.record_position(h(52), extra, Some(h(3)), h(9), 5);
        if !blocks.is_empty() {
            reopen(&mut a, blocks);
        }
        b.foreign = a.foreign.clone();
        a.compare(b, point())
    };
    // Even nonce 6 cannot be consumed by a priority cancellation before
    // the approval at nonce 5. Keep its original location in the evidence.
    for nonce in [4, 6, 7, u64::MAX] {
        let doc = run(nonce, &[6, 50, 9], 9).unwrap();
        assert_eq!(doc["assetEffect"]["effectiveAtoms"], "9");
        assert_eq!(doc["assetEffect"]["allowanceBeforeAtoms"], "20");
        assert_eq!(doc["assetEffect"]["allowanceAfterAtoms"], "11");
        assert_eq!(doc["nonceUse"]["writers"].as_array().unwrap().len(), 2);
        let trace = doc["nonceUse"]["orderedWriters"].as_array().unwrap();
        assert_eq!(trace.len(), 3);
        assert_eq!(trace[0], json!({"transaction":h(52),"nonce":nonce.to_string(),"source":h(9),
            "sourceIndex":5,"rank":2,"priorityCancel":true,"applied":false}));
    }
    // The transfer preceding its only possible approval contradicts the interval.
    assert!(run(4, &[6, 9, 50], 9).is_none());
    assert!(run(4, &[6, 50, 9], 10).unwrap()["assetEffect"].is_null());
    assert!(run(5, &[6, 50, 9], 9).unwrap()["assetEffect"].is_null());
    assert!(run(4, &[], 9).unwrap()["assetEffect"].is_null());
}

#[test]
fn reopened_maker_credit_survives_only_a_provably_unused_foreign_nonce() {
    let read = |nonce, slot, end, blocks: &[u64], original: bool| {
        let (mut a, mut b) = scheduled_cross(h(50), 3, true);
        if !original {
            a.book.0.remove(&h(40));
        }
        let ask = limit(false, CONTINUOUS, nonce);
        a.foreign.record_position(h(42), ask, Some(h(30)), h(50), slot);
        a.foreign.observe(a.scope.1, h(3), h(42), ask, h(30));
        a.book.0.insert(h(42), json!({"status":"not-found"}));
        b.book.0.insert(h(42), json!({"status":"not-found"}));
        b.shared = Some(b.balances.clone().unwrap().with_account(h(30), end, 0, h(30), 0));
        if !blocks.is_empty() {
            reopen(&mut a, blocks);
        }
        b.foreign = a.foreign.clone();
        // Projection needs the previous bid even with another rejected ask.
        let keys = cross::maker_keys(&b.foreign.positions.orders(), &b.book, point().accepting).unwrap();
        assert_eq!(keys, std::collections::BTreeSet::from([h(5)]));
        a.compare(b, point())
    };
    let run = |nonce, slot, end, blocks: &[u64]| read(nonce, slot, end, blocks, true);
    // At nonce 6, only the verified transition from absent to a filled
    // order identifies the consuming ask. No wallet delta can replace it.
    for n in [5, 6, 7] {
        assert_eq!(run(n, 1, 7, &[6, 50, 9]).unwrap()["assetEffect"]["effectiveAtoms"], "9");
    }
    assert!(read(6, 1, 7, &[6, 50, 9], false).unwrap()["assetEffect"].is_null());
    assert!(run(5, 3, 7, &[6, 50, 9]).is_none());
    assert!(run(5, 1, 8, &[6, 50, 9]).is_none());
    assert!(run(5, 1, 5, &[6, 50, 9]).is_none());
    assert!(run(5, 1, 7, &[6, 9, 50]).unwrap()["assetEffect"].is_null());
    assert!(run(5, 1, 7, &[]).unwrap()["assetEffect"].is_null());
}

#[test]
fn rejected_cancel_cannot_hide_a_resting_or_new_bid_credit() {
    for resting in [false, true] {
        let (mut a, mut b) = scheduled_cross(h(9), 3, resting);
        let cancel = order(Side::Cancel { target: h(5), period: CONTINUOUS, nonce: 4 });
        for row in [&mut a, &mut b] {
            row.scope.2.insert(h(1), cancel);
            row.foreign.record_position(h(1), cancel, Some(h(3)), h(9), 5);
            reopen(row, &[6, 9]);
        }
        let doc = a.compare(b, point()).unwrap();
        assert_eq!(doc["assetEffect"]["effectiveAtoms"], "9");
        assert!(doc["assetEffect"]["refundSompi"].is_null());
    }
}

#[test]
fn skipped_ask_and_priority_cancel_keep_the_exact_maker_credit_and_original_slots() {
    for damaged in [false, true] {
        let (mut a, mut b) = scheduled_cross(h(9), 3, false);
        for row in [&mut a, &mut b] {
            let cancel = order(Side::Cancel { target: h(5), period: CONTINUOUS, nonce: 6 });
            row.scope.2.insert(h(1), cancel);
            row.foreign.record_position(h(1), cancel, Some(h(3)), h(9), 5);
            let rejected = limit(false, CONTINUOUS, 5);
            row.foreign.observe(row.scope.1, h(3), h(42), rejected, h(30));
            row.foreign.record_position(h(42), rejected, Some(h(30)), h(9), 2);
            row.book.0.insert(h(42), json!({"status":"not-found"}));
            if damaged {
                // A second location of a rejected ask must not disappear
                // by removing that ask from the applied orders.
                row.foreign.observe_position(h(42), h(9), 6);
            }
            reopen(row, &[6, 9]);
        }
        let report = a.compare(b, point());
        if damaged {
            assert!(report.is_none());
            continue;
        }
        let doc = report.unwrap();
        assert_eq!(doc["assetEffect"]["effectiveAtoms"], "9");
        assert!(doc["assetEffect"]["refundSompi"].is_null());
        assert!(doc.get("interferingWriter").is_none());
        let trace = doc["nonceUse"]["orderedWriters"].as_array().unwrap();
        assert_eq!(trace.len(), 3);
        for (row, (tx, index, used)) in trace.iter().zip([(1, 5, false), (5, 1, true), (7, 4, true)]) {
            assert_eq!(row["transaction"], json!(h(tx)));
            assert_eq!(row["sourceIndex"], index);
            assert_eq!(row["applied"], used);
        }
    }
}

#[test]
fn foreign_nonce_alternatives_preserve_the_original_sale_and_single_maker_credit() {
    let read = |second, damaged| {
        // The resting bid finances the ninth atom. After selling, either
        // grant could consume the seller's next nonce, never the buyer's.
        let (mut a, mut b) = scheduled_cross(h(9), 3, true);
        b.shared = Some(b.balances.clone().unwrap().with_account(h(30), 8, 0, h(30), 12));
        for row in [&mut a, &mut b] {
            for (id, index, atoms) in [(41, 5, 12), (42, 6, second)] {
                let grant = order(Side::Approve { spender: h(30), atoms, nonce: 7 });
                row.foreign.record_position(h(id), grant, Some(h(30)), h(9), index);
            }
            if damaged == 1 {
                row.foreign.observe_position(h(42), h(9), 7);
            }
            reopen(row, &[6, 9]);
        }
        match damaged {
            2 => b.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][1]["taker"] = json!(h(42)),
            3 => *b.shared.as_mut().unwrap().wallet(h(3)).unwrap() = 3,
            4 => a.shared = None,
            _ => {}
        }
        a.compare_target(b, point())
    };
    let exact = read(12, 0).unwrap();
    assert_eq!(exact["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(exact["nonceUse"]["writers"], json!([{"transaction":h(7),"nonce":"6"}]));
    assert!(exact["nonceUse"].get("orderedWriters").is_none());
    assert!(read(13, 0).unwrap()["assetEffect"].is_null());
    assert!(read(12, 1).is_none());
    for kind in 2..=4 {
        assert!(read(12, kind).unwrap()["assetEffect"].is_null());
    }
}
