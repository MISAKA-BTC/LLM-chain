use super::*;
use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, Policy, ROUND_BASE};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn profile() -> Profile {
    Profile {
        activation_daa: 10,
        max_step_ms: 1000,
        lot_atoms: 3,
        max_tick: 150,
        max_orders: 8,
        max_lots: 50,
        mdc: None,
        listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
    }
}

fn point() -> AssetPoint {
    AssetPoint {
        transaction: h(7),
        signed_hash: h(8),
        source: h(9),
        source_index: 4,
        accepting: h(10),
        committed_by: h(11),
        before_root: h(12),
        after_root: h(13),
        daa: 20,
    }
}

fn order(side: Side) -> Order {
    Order { genesis: h(1), model: h(2), bond: None, deadline: 20, side }
}

fn limit(buy: bool, period: u64, nonce: u64) -> Order {
    order(Side::Limit { buy, period, nonce, lots: 5, tick: 100, max_fee: 9000, expires_ms: 600 })
}

fn open(id: Hash64, buy: bool) -> Value {
    json!({"orderId":id,"model":h(2),"owner":h(3),"status":"open","period":ROUND_BASE,"buy":buy,
        "lots":5,"lotAtoms":"3","tick":100,"maxFeeSompi":9000,"expiresMs":600,"deadlineDaa":20,
        "filledLots":0,"remainingLots":5,"unfilledLots":5,"heldSompi":if buy {50000} else {0},
        "heldAtoms":if buy {"0"} else {"15"},"releasedAtoms":"0","releasedSompi":0})
}

fn partial(id: Hash64) -> Value {
    let mut row = open(id, true);
    row.as_object_mut().unwrap().remove("period");
    for (k, v) in [
        ("status", json!("partial")),
        ("priority", json!(4)),
        ("filledLots", json!(2)),
        ("remainingLots", json!(3)),
        ("unfilledLots", json!(3)),
        ("heldSompi", json!(30000)),
        ("grossSompi", json!(19700)),
        ("priceImprovementSompi", json!(300)),
        ("releasedSompi", json!(300)),
    ] {
        row[k] = v;
    }
    row
}

fn cancellation(target: Hash64) -> Value {
    json!({"orderId":target,"status":"cancelled","cancelBlock":point().accepting,"cancelTransaction":h(7),
        "heldAtoms":"0","heldSompi":0,"remainingLots":0,"releasedAtoms":null,"releasedSompi":null})
}

fn rows(
    post: bool,
    candidates: &BTreeMap<Hash64, Order>,
    next: u64,
    book: Book,
    source: u128,
    dest: u128,
    allowance: u128,
) -> AssetRows {
    let signer = h(3);
    let order = candidates[&h(7)];
    let movement = matches!(order.side, Side::Transfer { .. } | Side::Approve { .. } | Side::TransferFrom { .. })
        .then_some(MovementRows { order, signer, nonce: next, owner_nonce: next, source, destination: Some(dest), allowance });
    AssetRows {
        scope: (signer, order, candidates.clone()),
        root: if post { h(13) } else { h(12) },
        block: if post { h(10) } else { h(6) },
        daa: if post { 20 } else { 19 },
        profile: Some(profile()),
        foreign: ForeignWriters::default(),
        refunds: BTreeMap::new(),
        shared: None,
        action: ActionRows::fixture(order, signer, next, movement),
        book,
        balances: Some(Balances::fixture(next, signer, h(4), source, dest, allowance)),
    }
}

#[test]
fn mixed_approval_transfer_and_sell_need_all_account_rows_and_each_nonce() {
    let group = BTreeMap::from([
        (h(15), order(Side::Approve { spender: h(3), atoms: 20, nonce: 5 })),
        (h(7), order(Side::TransferFrom { owner: h(3), recipient: h(4), atoms: 9, nonce: 6 })),
        (h(5), limit(false, ROUND_BASE, 7)),
        (h(4), order(Side::Transfer { recipient: h(4), atoms: 3, nonce: 8 })),
    ]);
    let high = 1u128 << 100;
    let run = |g: &BTreeMap<Hash64, Order>, dest, allowed, new| {
        let before = rows(false, g, 5, Book(BTreeMap::from([(h(5), json!({"status":"not-found"}))])), high, 0, 0);
        let after = rows(true, g, 9, Book(BTreeMap::from([(h(5), new)])), high - 27, dest, allowed);
        before.compare(after, point()).unwrap()
    };
    let new = open(h(5), false);
    let out = run(&group, 12, 11, new.clone());
    assert_eq!(out["nonceUse"]["consumed"], true);
    let a = &out["assetEffect"];
    assert_eq!(a["effectiveAtoms"], "9");
    assert_eq!(a["allowanceBeforeAtoms"], "20");
    assert_eq!(a["allowanceAfterAtoms"], "11");
    assert_eq!(a["sourceIndex"], 4);
    assert_eq!(a["signedHash"], json!(h(8)));
    assert_eq!(a["nonce"], "6");
    assert!(run(&group, 11, 11, new.clone())["assetEffect"].is_null());
    assert!(run(&group, 12, 20, new.clone())["assetEffect"].is_null());
    assert!(run(&group, 12, 11, open(h(50), false))["assetEffect"].is_null());
    let mut ambiguous = group.clone();
    ambiguous.insert(h(60), limit(false, ROUND_BASE, 6));
    assert!(run(&ambiguous, 12, 11, new)["assetEffect"].is_null());
}

#[test]
fn partial_buy_separates_price_improvement_from_cancellation_refund() {
    let before = Book(BTreeMap::from([(h(7), json!({"status":"not-found"}))]));
    let after = Book(BTreeMap::from([(h(7), partial(h(7)))]));
    let a = before.change(&after, Some(profile()), h(3), limit(true, CONTINUOUS, 5), h(7), point(), &book::Pairs::new()).unwrap();
    assert_eq!((a.reserved_sompi, a.held_sompi, a.improvement, a.filled), (Some(50000), Some(30000), Some(300), Some(6)));
    assert!(a.refund.is_none());

    let prior = Book(BTreeMap::from([(h(20), partial(h(20)))]));
    let cancel = order(Side::Cancel { period: CONTINUOUS, target: h(20), nonce: 6 });
    let mut row = partial(h(20));
    for (k, v) in cancellation(h(20)).as_object().unwrap() {
        row[k.as_str()] = v.clone();
    }
    row["releasedSompi"] = json!(30300);
    row["releasedAtoms"] = json!("0");
    let check = |row| {
        prior.change(&Book(BTreeMap::from([(h(20), row)])), Some(profile()), h(3), cancel, h(7), point(), &book::Pairs::new())
    };
    assert_eq!(check(row.clone()).unwrap().refund, Some(30000));
    for (key, wrong) in [
        ("releasedSompi", json!(30000)),
        ("cancelBlock", json!(h(90))),
        ("cancelTransaction", json!(h(21))),
        ("owner", json!(h(6))),
        ("filledLots", json!(5)),
        ("status", json!("filled")),
    ] {
        let mut bad = row.clone();
        bad[key] = wrong;
        assert!(check(bad).is_none(), "{key}");
    }
}

#[test]
fn replacement_requires_exact_old_open_and_new_order_at_both_roots() {
    let signed = order(Side::Replace {
        target: h(20),
        buy: false,
        period: ROUND_BASE,
        nonce: 5,
        tick: 100,
        lots: 5,
        max_fee: 9000,
        expires_ms: 600,
    });
    let group = BTreeMap::from([(h(7), signed), (h(5), order(Side::Transfer { recipient: h(4), atoms: 4, nonce: 6 }))]);
    let run = |old, new, p| {
        let first = Book(BTreeMap::from([(h(7), json!({"status":"not-found"})), (h(20), old)]));
        let last = Book(BTreeMap::from([(h(7), new), (h(20), cancellation(h(20)))]));
        rows(false, &group, 5, first, 50, 0, 0).compare(rows(true, &group, 7, last, 46, 4, 0), p)
    };
    let old = open(h(20), false);
    let new = open(h(7), false);
    let report = run(old.clone(), new.clone(), point()).unwrap();
    let a = &report["assetEffect"];
    assert_eq!(a["releasedAtoms"], "15");
    assert_eq!(a["reservedAtoms"], "15");
    assert_eq!(a["heldAtoms"], "15");
    assert_eq!(a["cancelledOrderId"], json!(h(20)));
    assert!(run(Value::Null, new.clone(), point()).unwrap()["assetEffect"].is_null());
    assert!(run(old.clone(), Value::Null, point()).unwrap()["assetEffect"].is_null());
    assert!(run(old.clone(), new.clone(), AssetPoint { after_root: h(99), ..point() }).is_none());
    assert!(run(old, new, AssetPoint { source_index: 0, ..point() }).is_none());
}

#[test]
fn full_buy_consumes_the_hold_without_creating_a_cancel_refund() {
    let before = Book(BTreeMap::from([(h(7), json!({"status":"not-found"}))]));
    let mut row = partial(h(7));
    row["status"] = json!("filled");
    row["heldSompi"] = json!(0);
    row["filledLots"] = json!(5);
    row["remainingLots"] = json!(0);
    row["unfilledLots"] = json!(0);
    row["grossSompi"] = json!(49700);
    let after = Book(BTreeMap::from([(h(7), row)]));
    let a = before.change(&after, Some(profile()), h(3), limit(true, CONTINUOUS, 5), h(7), point(), &book::Pairs::new()).unwrap();
    assert_eq!((a.held_sompi, a.filled, a.improvement, a.refund), (Some(0), Some(15), Some(300), None));
}

#[test]
fn delegated_wallet_to_self_changes_allowance_without_moving_atoms() {
    let mut b = Balances::fixture(7, h(3), h(4), 30, 0, 10);
    let tx = order(Side::TransferFrom { owner: h(3), recipient: h(3), atoms: 4, nonce: 7 });
    let a = b.apply(h(3), tx).unwrap();
    assert_eq!((a.effective, a.allowance), (Some(0), Some((10, 6))));
    assert_eq!(*b.wallet(h(3)).unwrap(), 30);
}

#[test]
fn a_mixed_buy_credits_only_a_complete_taker_fill_at_placement() {
    let group = BTreeMap::from([
        (h(5), limit(true, CONTINUOUS, 5)),
        (h(7), order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 6 })),
    ]);
    let run = |taker, block, truncated| {
        let before = Book(BTreeMap::from([(h(5), json!({"status":"not-found"}))]));
        let mut new = partial(h(5));
        new["fills"] = json!([{"block":h(10),"taker":h(5)},{"block":block,"taker":taker}]);
        new["fillsTruncated"] = json!(truncated);
        book::compact_fills(&mut new, h(5));
        let after = Book(BTreeMap::from([(h(5), new)]));
        rows(false, &group, 5, before, 100, 0, 0).compare(rows(true, &group, 7, after, 97, 9, 0), point()).unwrap()
    };
    let verified = run(h(5), h(10), false);
    assert_eq!(verified["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(verified["before"]["sourceAtoms"], "100");
    assert_eq!(verified["after"]["sourceAtoms"], "97");
    assert!(run(h(6), h(10), false)["assetEffect"].is_null());
    assert!(run(h(5), h(11), false)["assetEffect"].is_null());
    assert!(run(h(5), h(10), true)["assetEffect"].is_null());
}

#[test]
fn foreign_credits_do_not_consume_the_signers_nonce_or_validate_a_net_delta() {
    let signed = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 6 });
    let foreign = order(Side::TransferFrom { owner: h(3), recipient: h(41), atoms: 9, nonce: 6 });
    let unrelated = order(Side::Transfer { recipient: h(9), atoms: 9, nonce: 6 });
    assert!(AssetRows::possible_writer(signed, h(3), foreign, Some(h(30))));
    assert!(AssetRows::possible_writer(signed, h(3), unrelated, None));
    assert!(!AssetRows::possible_writer(signed, h(3), unrelated, Some(h(30))));
    let group = BTreeMap::from([(h(7), signed)]);
    let before = rows(false, &group, 6, Book::default(), 100, 0, 0);
    let after = rows(true, &group, 7, Book::default(), 91, 9, 0);
    let report = before.compare_writers(after, point(), true).unwrap();
    assert_eq!(report["nonceUse"]["consumed"], true);
    assert_eq!(report["interferingWriter"], true);
    assert!(report["assetEffect"].is_null());
    assert!(report["confirmed"].is_null());
}

fn stopped(id: Hash64, buy: bool, fills: bool) -> Value {
    let mut row = partial(id);
    row["status"] = json!("self-match-prevented");
    row["buy"] = json!(buy);
    for name in ["expiresMs", "deadlineDaa", "maxFeeSompi"] {
        row[name] = Value::Null;
    }
    row["remainingLots"] = json!(0);
    row["heldSompi"] = json!(0);
    if fills {
        row["takerOnlyBlock"] = json!(point().accepting);
    } else {
        row["unfilledLots"] = json!(5);
        row["filledLots"] = json!(0);
        row["grossSompi"] = json!(0);
    }
    if buy {
        row["releasedSompi"] = json!(if fills { 30300 } else { 50000 });
    } else {
        row["releasedSompi"] = json!(0);
        row["releasedAtoms"] = json!(if fills { "9" } else { "15" });
    }
    if !buy || !fills {
        row["priceImprovementSompi"] = json!(0);
    }
    row
}

#[test]
fn incoming_limit_separates_self_match_release_from_savings_and_cancellation() {
    let run = |buy, row| {
        let group = BTreeMap::from([(h(7), limit(buy, CONTINUOUS, 5))]);
        let before = Book(BTreeMap::from([(h(7), json!({"status":"not-found"}))]));
        let after = Book(BTreeMap::from([(h(7), row)]));
        rows(false, &group, 5, before, 30, 0, 0).compare(rows(true, &group, 6, after, 30, 0, 0), point()).unwrap()["assetEffect"]
            .clone()
    };
    for buy in [true, false] {
        for fills in [true, false] {
            let row = stopped(h(7), buy, fills);
            let effect = run(buy, row.clone());
            assert_eq!(effect["version"], 2);
            assert!(effect["refundSompi"].is_null() && effect["releasedAtoms"].is_null());
            assert_eq!(effect["filledAtoms"], if fills { "6" } else { "0" });
            let release = &effect["placementRelease"];
            if buy {
                assert_eq!(release["returnedSompi"], if fills { "30000" } else { "50000" });
                assert_eq!(release["buyerCostSompi"], if fills { "19700" } else { "0" });
                assert_eq!(effect["priceImprovementSompi"], if fills { "300" } else { "0" });
                assert!(release["returnedAtoms"].is_null());
            } else {
                assert_eq!(release["returnedAtoms"], if fills { "9" } else { "15" });
                assert!(release["returnedSompi"].is_null());
            }
            for (key, wrong) in [
                ("heldSompi", json!(5)),
                ("releasedAtoms", json!("1")),
                ("releasedSompi", json!(300)),
                ("unfilledLots", json!(4)),
                ("cancelTransaction", json!(h(9))),
                ("fillsTruncated", json!(true)),
                ("takerOnlyBlock", json!(h(91))),
                ("owner", json!(h(99))),
                ("priceImprovementSompi", json!(u64::MAX)),
            ] {
                let mut bad = row.clone();
                bad[key] = wrong;
                assert!(run(buy, bad).is_null(), "{key}");
            }
        }
    }
}

#[test]
fn mixed_sell_must_fund_the_full_order_before_reusing_its_unfilled_atoms() {
    let group = BTreeMap::from([
        (h(5), limit(false, CONTINUOUS, 5)),
        (h(7), order(Side::Transfer { recipient: h(4), atoms: 3, nonce: 6 })),
    ]);
    let run = |source, after| {
        let old = Book(BTreeMap::from([(h(5), json!({"status":"not-found"}))]));
        let new = Book(BTreeMap::from([(h(5), stopped(h(5), false, true))]));
        rows(false,&group,5,old,source,0,0).compare(rows(true,&group,7,new,after,3,0),point()).unwrap()["assetEffect"].clone()
    };
    assert_eq!(run(15, 6)["effectiveAtoms"], "3");
    assert!(run(14, 5).is_null());
    assert!(run(15, 5).is_null());
}

fn listing_marker(id: Hash64, closing: Hash64) -> Value {
    let mut row = cancellation(id);
    row["block"] = json!(point().accepting);
    row["cancelTransaction"] = json!(closing);
    row
}

#[test]
fn same_group_listing_close_identifies_both_packets_and_only_one_refund() {
    let run = |placement, buy, period, marker: Value, duplicate, prior| {
        let (opening, closing) = if placement { (h(7), h(8)) } else { (h(5), h(7)) };
        let mut group = BTreeMap::from([
            (opening, limit(buy, ROUND_BASE, 5)),
            (closing, order(Side::Cancel { target: opening, period, nonce: 6 })),
        ]);
        if duplicate {
            group.insert(h(50), limit(buy, ROUND_BASE, 6));
        }
        let mut book = Book::default();
        if prior {
            book.0.insert(opening, json!({"status":"not-found"}));
        }
        let before = rows(false, &group, 5, book, 15, 0, 0);
        let after = rows(true, &group, 7, Book(BTreeMap::from([(opening, marker)])), 15, 0, 0);
        before.compare(after, point()).unwrap()["assetEffect"].clone()
    };
    let marker = listing_marker(h(7), h(8));
    let placement = run(true, true, ROUND_BASE, marker.clone(), false, true);
    assert_eq!(placement["version"], 3);
    assert_eq!(placement["auctionClose"]["transaction"], json!(h(8)));
    assert_eq!(placement["reservedSompi"], "50000");
    assert_eq!(placement["heldSompi"], "0");
    assert_eq!(placement["filledAtoms"], "0");
    assert!(placement["refundSompi"].is_null());
    let cancel = run(false, true, ROUND_BASE, listing_marker(h(5), h(7)), false, true);
    assert_eq!(cancel["refundSompi"], "50000");
    assert!(cancel["reservedSompi"].is_null());
    let sell = run(false, false, ROUND_BASE, listing_marker(h(5), h(7)), false, true);
    assert_eq!(sell["releasedAtoms"], "15");
    assert!(run(true, true, ROUND_BASE, listing_marker(h(7), h(1)), false, true).is_null());
    assert!(run(true, true, ROUND_BASE, marker.clone(), true, true).is_null());
    assert!(run(true, true, ROUND_BASE, marker.clone(), false, false).is_null());
    assert!(run(true, true, ROUND_BASE + 1, marker.clone(), false, true).is_null());
    let mut stale = marker;
    stale["block"] = json!(h(2));
    assert!(run(true, true, ROUND_BASE, stale, false, true).is_null());
}

#[test]
fn mixed_listing_return_is_available_only_after_the_full_reservation() {
    let group = BTreeMap::from([
        (h(5), limit(false, ROUND_BASE, 5)),
        (h(6), order(Side::Cancel { target: h(5), period: ROUND_BASE, nonce: 6 })),
        (h(7), order(Side::Transfer { recipient: h(4), atoms: 3, nonce: 7 })),
    ]);
    let run = |source| {
        let before = rows(false, &group, 5, Book(BTreeMap::from([(h(5), json!({"status":"not-found"}))])), source, 0, 0);
        let after = rows(true, &group, 8, Book(BTreeMap::from([(h(5), listing_marker(h(5), h(6)))])), source - 3, 3, 0);
        before.compare(after, point()).unwrap()["assetEffect"].clone()
    };
    assert_eq!(run(15)["effectiveAtoms"], "3");
    assert!(run(14).is_null());
}

#[test]
fn replacement_then_cancellation_separates_the_two_listing_reservations() {
    let replace = order(Side::Replace {
        target: h(5),
        buy: false,
        period: ROUND_BASE,
        nonce: 6,
        tick: 101,
        lots: 4,
        max_fee: 9000,
        expires_ms: 600,
    });
    let group = BTreeMap::from([
        (h(5), limit(false, ROUND_BASE, 5)),
        (h(7), replace),
        (h(8), order(Side::Cancel { target: h(7), period: ROUND_BASE, nonce: 7 })),
    ]);
    let run = |first_close| {
        let prior = Book(BTreeMap::from([(h(5), json!({"status":"not-found"})), (h(7), json!({"status":"not-found"}))]));
        let end = Book(BTreeMap::from([(h(5), listing_marker(h(5), first_close)), (h(7), listing_marker(h(7), h(8)))]));
        rows(false, &group, 5, prior, 15, 0, 0).compare(rows(true, &group, 8, end, 15, 0, 0), point()).unwrap()["assetEffect"]
            .clone()
    };
    let a = run(h(7));
    assert_eq!(a["cancelledOrderId"], json!(h(5)));
    assert_eq!(a["releasedAtoms"], "15");
    assert_eq!(a["reservedAtoms"], "12");
    assert_eq!(a["heldAtoms"], "0");
    assert_eq!(a["auctionClose"]["transaction"], json!(h(8)));
    assert!(run(h(8)).is_null());
}

fn cross_rows(source: u128) -> (AssetRows, AssetRows) {
    // First, one lot as taker for 9,700. Later a foreign sell gives
    // this same resting buy one more lot at its own 10,000 limit.
    let transfer = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 6 });
    let group = BTreeMap::from([(h(5), limit(true, CONTINUOUS, 5)), (h(7), transfer)]);
    let mut foreign = ForeignWriters::default();
    foreign.observe(transfer, h(3), h(40), limit(false, CONTINUOUS, 6), h(30));
    let prior = Book(BTreeMap::from([(h(5), json!({"status":"not-found"})), (h(40), json!({"status":"not-found"}))]));
    let mut before = rows(false, &group, 5, prior, source, 0, 0);
    let mut buy = partial(h(5));
    let immediate =
        json!({"block":h(10),"taker":h(5),"maker":h(55),"tradeSequence":4,"tradeIndex":0,"lots":1,"tick":97,"costSompi":9700});
    let delayed =
        json!({"block":h(10),"taker":h(40),"maker":h(5),"tradeSequence":5,"tradeIndex":0,"lots":1,"tick":100,"costSompi":10000});
    buy["fills"] = json!([immediate, delayed]);
    let mut sell = partial(h(40));
    for (key, value) in [
        ("owner", json!(h(30))),
        ("buy", json!(false)),
        ("priority", json!(5)),
        ("filledLots", json!(1)),
        ("remainingLots", json!(4)),
        ("unfilledLots", json!(4)),
        ("grossSompi", json!(9500)),
        ("heldSompi", json!(0)),
        ("priceImprovementSompi", json!(0)),
        ("releasedSompi", json!(0)),
        ("heldAtoms", json!("12")),
        ("fills", json!([delayed])),
    ] {
        sell[key] = value;
    }
    let mut budget = 3;
    for (row, id) in [(&mut buy, h(5)), (&mut sell, h(40))] {
        book::retain_links(row, &mut budget);
        book::compact_fills(row, id);
        assert!(row.get("fills").is_none());
    }
    assert_eq!(budget, 0);
    let post = Book(BTreeMap::from([(h(5), buy), (h(40), sell)]));
    let mut after = rows(true, &group, 7, post, source + 6 - 9, 9, 0);
    before.foreign = foreign.clone();
    after.foreign = foreign;
    (before, after)
}

#[test]
fn resting_buy_credits_only_taker_lots_before_a_mixed_transfer() {
    let (first, last) = cross_rows(6);
    let out = first.compare(last, point()).unwrap();
    assert_eq!(out["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(out["before"]["sourceAtoms"], "6");
    assert_eq!(out["after"]["sourceAtoms"], "3");
    assert_eq!(out["nonceUse"]["writers"].as_array().unwrap().len(), 2);
    // 5 + 3 < 9. The final balance is consistent with a payment funded
    // by the later seller, but we have no intermediate transfer position.
    let (first, last) = cross_rows(5);
    assert!(first.compare(last, point()).unwrap()["assetEffect"].is_null());
    let (first, mut last) = cross_rows(6);
    *last.balances.as_mut().unwrap().wallet(h(3)).unwrap() = 6;
    assert!(first.compare(last, point()).unwrap()["assetEffect"].is_null());
}

#[test]
fn mixed_maker_credit_needs_complete_mirrors_and_no_unexplained_writer() {
    let unknown = |(first, last): (AssetRows, AssetRows)| {
        let out = first.compare(last, point()).unwrap();
        assert_eq!(out["interferingWriter"], true);
        assert!(out["assetEffect"].is_null());
    };
    for (field, bad) in [
        ("block", json!(h(11))),
        ("maker", json!(h(6))),
        ("taker", json!(h(41))),
        ("tradeSequence", json!(4)),
        ("tradeIndex", json!(1)),
        ("costSompi", json!(9999)),
        ("lots", json!(2)),
    ] {
        let (first, mut last) = cross_rows(6);
        last.book.0.get_mut(&h(40)).unwrap()["tradeLinks"][0][field] = bad;
        unknown((first, last));
    }
    let (first, mut last) = cross_rows(6);
    last.book.0.remove(&h(40));
    unknown((first, last));
    let (first, mut last) = cross_rows(6);
    last.book.0.get_mut(&h(5)).unwrap()["fillsTruncated"] = json!(true);
    unknown((first, last));
    let (first, mut last) = cross_rows(6);
    let legs = &mut last.book.0.get_mut(&h(5)).unwrap()["tradeLinks"];
    let duplicate = legs[0].clone();
    legs[1] = duplicate;
    unknown((first, last));
    for (id, other, payer) in [
        (h(40), limit(false, CONTINUOUS, 6), h(31)),
        (h(51), order(Side::Transfer { recipient: h(4), atoms: 1, nonce: 6 }), h(42)),
    ] {
        let (mut first, mut last) = cross_rows(6);
        first.foreign.observe(first.scope.1, h(3), id, other, payer);
        last.foreign = first.foreign.clone();
        unknown((first, last));
    }
}

#[test]
fn later_limit_priority_can_establish_a_maker_fill_before_a_transfer() {
    let run = |second_priority, sale_sequence| {
        let (first, last) = cross_rows(5);
        let mut prior = first.book;
        let mut post = last.book;
        let mut group = first.scope.2;
        group.insert(h(51), limit(true, CONTINUOUS, 6));
        group.insert(h(7), order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 7 }));
        prior.0.insert(h(51), json!({"status":"not-found"}));
        let mut new = open(h(51), true);
        new.as_object_mut().unwrap().remove("period");
        new["priority"] = json!(second_priority);
        new["status"] = json!("resting");
        new["priceImprovementSompi"] = json!(0);
        new["grossSompi"] = json!(0);
        post.0.insert(h(51), new);
        post.0.get_mut(&h(40)).unwrap()["priority"] = json!(sale_sequence);
        post.0.get_mut(&h(40)).unwrap()["tradeLinks"][0]["tradeSequence"] = json!(sale_sequence);
        post.0.get_mut(&h(5)).unwrap()["tradeLinks"][1]["tradeSequence"] = json!(sale_sequence);
        let mut a = rows(false, &group, 5, prior, 5, 0, 0);
        let mut b = rows(true, &group, 8, post, 2, 9, 0);
        a.foreign = first.foreign;
        b.foreign = last.foreign;
        a.compare(b, point()).unwrap()["assetEffect"].clone()
    };
    assert_eq!(run(6, 5)["effectiveAtoms"], "9");
    // If the sale followed the second buy, nonce 7 alone cannot place
    // the transfer after that sale. Equal or regressing priorities fail.
    assert!(run(5, 6).is_null());
    assert!(run(5, 5).is_null());
    assert!(run(3, 5).is_null());
}

fn prior_bid_rows() -> (AssetRows, AssetRows) {
    // The buyer takes one lot in a previous block. Only the next three
    // atoms arrive in this acceptance. They finance the ninth atom.
    let (mut first, mut last) = cross_rows(6);
    let mut group = first.scope.2;
    group.remove(&h(5));
    let mut bid = partial(h(5));
    bid["lastPriority"] = json!(4);
    bid["grossSompi"] = json!(9700);
    bid["filledLots"] = json!(1);
    bid["remainingLots"] = json!(4);
    bid["unfilledLots"] = json!(4);
    bid["heldSompi"] = json!(40000);
    first.book.0.insert(h(5), bid);
    last.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][0]["block"] = json!(h(6));
    let mut a = rows(false, &group, 6, first.book, 6, 0, 0);
    let mut b = rows(true, &group, 7, last.book, 0, 9, 0);
    a.foreign = first.foreign;
    b.foreign = last.foreign;
    (a, b)
}

fn with_source(mut pair: (AssetRows, AssetRows), source: Hash64, index: usize) -> (AssetRows, AssetRows) {
    for rows in [&mut pair.0, &mut pair.1] {
        rows.foreign.record_position(h(40), limit(false, CONTINUOUS, 6), Some(h(30)), source, index);
        rows.foreign.record_position(h(7), rows.scope.1, Some(h(3)), point().source, point().source_index as usize);
    }
    pair
}

#[test]
fn resolved_maker_credit_and_unresolved_writer_are_mutually_exclusive() {
    for (index, resolved) in [(3, true), (5, false)] {
        let (before, after) = with_source(prior_bid_rows(), point().source, index);
        let report = before.compare(after, point()).unwrap();
        assert_eq!(report["status"], "nonce-only");
        assert_eq!(report["nonceUse"]["consumed"], true);
        assert_eq!(report.get("interferingWriter").is_none(), resolved);
        assert_eq!(report["assetEffect"].is_object(), resolved);
    }
}

#[test]
fn prior_bid_needs_the_exact_mirrored_suffix_and_a_preceding_sale() {
    let (a, b) = with_source(prior_bid_rows(), h(9), 3);
    let report = a.compare(b, point()).unwrap();
    assert_eq!(report["nonceUse"]["writers"].as_array().unwrap().len(), 1);
    assert_eq!(report["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(report["before"]["sourceAtoms"], "6");
    assert_eq!(report["after"]["sourceAtoms"], "0");
    for (source, index) in [(h(9), 5), (h(9), 4), (h(99), 3), (h(9), 0)] {
        let (a, b) = with_source(prior_bid_rows(), source, index);
        assert!(a.compare(b, point()).unwrap()["assetEffect"].is_null());
    }
    for (key, value) in [
        ("lastPriority", json!(5)),
        ("priority", json!(3)),
        ("heldSompi", json!(39999)),
        ("grossSompi", json!(9701)),
        ("owner", json!(h(30))),
    ] {
        let (mut a, b) = with_source(prior_bid_rows(), h(9), 3);
        a.book.0.get_mut(&h(5)).unwrap()[key] = value;
        assert!(a.compare(b, point()).unwrap()["assetEffect"].is_null());
    }
    let (a, mut b) = with_source(prior_bid_rows(), h(9), 3);
    b.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][0]["block"] = json!(h(10));
    assert!(a.compare(b, point()).unwrap()["assetEffect"].is_null());
}

#[test]
fn same_source_can_order_a_maker_credit_but_merge_duplicates_cannot() {
    let (a, b) = with_source(cross_rows(5), h(9), 3);
    assert_eq!(a.compare(b, point()).unwrap()["assetEffect"]["effectiveAtoms"], "9");
    for id in [h(40), h(7)] {
        let (mut a, mut b) = with_source(cross_rows(5), h(9), 3);
        for rows in [&mut a, &mut b] {
            rows.foreign.observe_position(id, h(88), 1);
        }
        assert!(a.compare(b, point()).unwrap()["assetEffect"].is_null());
    }
}

fn shared_transfer(source: Hash64, index: usize, recipient: Hash64, next: u64, dest: u128) -> (AssetRows, AssetRows) {
    let signed = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 6 });
    let other = order(Side::Transfer { recipient, atoms: 5, nonce: 6 });
    let local = BTreeMap::from([(h(7), signed)]);
    let mut foreign = ForeignWriters::default();
    foreign.observe(signed, h(3), h(40), other, h(30));
    foreign.record_position(h(7), signed, Some(h(3)), h(9), 4);
    foreign.record_position(h(40), other, Some(h(30)), source, index);
    let pair = |post, signer_next, value, received, foreign_next, foreign_value| {
        let mut row = rows(post, &local, signer_next, Book::default(), value, received, 0);
        row.foreign = foreign.clone();
        row.shared = Some(row.balances.clone().unwrap().with_account(h(30), foreign_next, foreign_value, h(30), 0));
        row
    };
    let incoming = recipient == h(3);
    (pair(false, 6, if incoming { 4 } else { 9 }, 0, 6, 12), pair(true, 7, 0, dest, next, 7))
}

#[test]
fn overlapping_credits_need_each_payers_nonce_and_all_wallets() {
    let run = |(a, b): (AssetRows, AssetRows)| a.compare(b, point()).unwrap();
    let result = run(shared_transfer(h(50), 1, h(4), 7, 14));
    assert_eq!(result["assetEffect"]["effectiveAtoms"], "9");
    assert_eq!(result["nonceUse"]["writers"].as_array().unwrap().len(), 1);
    assert!(result.get("interferingWriter").is_none());
    assert!(result["confirmed"].is_null());
    assert_eq!(result["after"]["recipientAtoms"], "14");
    for rows in [shared_transfer(h(50), 1, h(4), 8, 14), shared_transfer(h(50), 1, h(4), 7, 9)] {
        let out = run(rows);
        assert_eq!(out["interferingWriter"], true);
        assert!(out["assetEffect"].is_null());
    }
    let (mut a, mut b) = shared_transfer(h(50), 1, h(4), 7, 14);
    let target = a.scope.1;
    a.foreign.record_position(h(7), target, Some(h(3)), h(60), 1);
    b.foreign = a.foreign.clone();
    assert!(run((a, b))["assetEffect"].is_null());
}

#[test]
fn incoming_funds_require_an_earlier_slot_or_selected_parent() {
    let effect = |source, index| {
        let (a, b) = shared_transfer(source, index, h(3), 7, 9);
        a.compare(b, point()).unwrap()["assetEffect"].clone()
    };
    assert_eq!(effect(h(9), 3)["effectiveAtoms"], "9");
    assert_eq!(effect(h(6), 8)["effectiveAtoms"], "9");
    for (source, index) in [(h(9), 4), (h(9), 5), (h(50), 1)] {
        assert!(effect(source, index).is_null());
    }
}

#[test]
fn delegated_allowance_uses_the_exact_approval_slot() {
    let delegated = order(Side::TransferFrom { owner: h(30), recipient: h(4), atoms: 9, nonce: 6 });
    let approval = order(Side::Approve { spender: h(3), atoms: 12, nonce: 20 });
    let local = BTreeMap::from([(h(7), delegated)]);
    let run = |source, index, left| {
        let mut foreign = ForeignWriters::default();
        foreign.observe(delegated, h(3), h(40), approval, h(30));
        foreign.record_position(h(7), delegated, Some(h(3)), h(9), 4);
        foreign.record_position(h(40), approval, Some(h(30)), source, index);
        let snapshot = |post, next, owner_nonce, held, dest, allowed| {
            let mut r = rows(post, &local, next, Book::default(), held, dest, allowed);
            let m = MovementRows {
                order: delegated,
                signer: h(3),
                nonce: next,
                owner_nonce,
                source: held,
                destination: Some(dest),
                allowance: allowed,
            };
            r.action = ActionRows::fixture(delegated, h(3), next, Some(m));
            r.shared =
                Some(Balances::fixture(next, h(3), h(4), 0, dest, 0).with_account(h(30), owner_nonce, held, h(3), allowed));
            r.foreign = foreign.clone();
            r
        };
        snapshot(false, 6, 20, 10, 0, 11).compare(snapshot(true, 7, 21, 1, 9, left), point()).unwrap()["assetEffect"].clone()
    };
    let first = run(h(9), 2, 3);
    assert_eq!(first["allowanceBeforeAtoms"], "12");
    assert_eq!(first["allowanceAfterAtoms"], "3");
    let later = run(h(9), 7, 12);
    assert_eq!(later["allowanceBeforeAtoms"], "11");
    assert_eq!(later["allowanceAfterAtoms"], "2");
    assert!(run(h(9), 7, 3).is_null());
    assert!(run(h(50), 1, 3).is_null());
}

#[test]
fn incoming_credit_and_listing_hold_need_the_signed_open_order() {
    let transfer = order(Side::Transfer { recipient: h(4), atoms: 9, nonce: 6 });
    let sell = limit(false, ROUND_BASE, 5);
    let credit = order(Side::Transfer { recipient: h(3), atoms: 15, nonce: 8 });
    let local = BTreeMap::from([(h(7), transfer), (h(5), sell)]);
    let run = |index, record| {
        let mut foreign = ForeignWriters::default();
        foreign.observe(transfer, h(3), h(49), credit, h(30));
        foreign.record_position(h(5), sell, Some(h(3)), h(9), 2);
        foreign.record_position(h(7), transfer, Some(h(3)), h(9), 4);
        foreign.record_position(h(49), credit, Some(h(30)), h(9), index);
        let mut a = rows(false, &local, 5, Book(BTreeMap::from([(h(5), json!({"status":"not-found"}))])), 9, 0, 0);
        let mut b = rows(true, &local, 7, Book(BTreeMap::from([(h(5), record)])), 0, 9, 0);
        a.shared = Some(a.balances.take().unwrap().with_account(h(30), 8, 15, h(30), 0));
        b.shared = Some(b.balances.take().unwrap().with_account(h(30), 9, 0, h(30), 0));
        a.foreign = foreign.clone();
        b.foreign = foreign;
        a.compare(b, point()).unwrap()["assetEffect"].clone()
    };
    assert_eq!(run(1, open(h(5), false))["effectiveAtoms"], "9");
    assert!(run(3, open(h(5), false)).is_null());
    assert!(run(1, open(h(50), false)).is_null());
}

// The transfer needs both the three atoms from a resting bid and one
// atom transferred by that same seller after reserving all five lots.
fn mixed_resting_sale(source: Hash64, sale_slot: usize, gift_slot: usize) -> (AssetRows, AssetRows) {
    let (before, after) = prior_bid_rows();
    let local = before.scope.2;
    let mut writers = before.foreign;
    let transfer = local[&h(7)];
    let gift = order(Side::Transfer { recipient: h(3), atoms: 1, nonce: 7 });
    writers.record_position(h(40), limit(false, CONTINUOUS, 6), Some(h(30)), source, sale_slot);
    writers.record_position(h(41), gift, Some(h(30)), source, gift_slot);
    writers.record_position(h(7), transfer, Some(h(3)), point().source, point().source_index as usize);
    writers.observe(transfer, h(3), h(41), gift, h(30));
    let mut first = rows(false, &local, 6, before.book, 5, 0, 0);
    let mut last = rows(true, &local, 7, after.book, 0, 9, 0);
    first.shared = Some(first.balances.take().unwrap().with_account(h(30), 6, 16, h(30), 0));
    last.shared = Some(last.balances.take().unwrap().with_account(h(30), 8, 0, h(30), 0));
    first.foreign = writers.clone();
    last.foreign = writers;
    (first, last)
}

#[test]
fn resting_fill_and_shared_credit_require_both_sides_and_the_complete_seller_interval() {
    for source in [point().source, h(6)] {
        let (a, b) = mixed_resting_sale(source, 2, 3);
        let result = a.compare(b, point()).unwrap();
        assert_eq!(result["assetEffect"]["effectiveAtoms"], "9");
        assert_eq!(result["nonceUse"]["writers"].as_array().unwrap().len(), 1);
        assert!(result.get("interferingWriter").is_none());
    }
    // Same aggregate delta, but either the sale occurs too late, the
    // seller's nonce order is impossible, or the source is unordered.
    for (source, sale, gift) in [(h(9), 5, 6), (h(9), 2, 5), (h(9), 3, 2), (h(9), 2, 2), (h(88), 2, 3)] {
        let (a, b) = mixed_resting_sale(source, sale, gift);
        let result = a.compare(b, point()).unwrap();
        assert_eq!(result["interferingWriter"], true);
        assert!(result["assetEffect"].is_null());
    }
}

#[test]
fn a_lost_mirror_or_mismatched_seller_debit_keeps_the_mixed_delta_unattributed() {
    for case in 0..6 {
        let (mut a, mut b) = mixed_resting_sale(h(9), 2, 3);
        match case {
            0 => b.book.0.get_mut(&h(5)).unwrap()["tradeLinks"][1]["taker"] = json!(h(44)),
            1 => b.book.0.get_mut(&h(40)).unwrap()["heldAtoms"] = json!("15"),
            2 => *a.shared.as_mut().unwrap().wallet(h(30)).unwrap() = 15,
            3 => *b.shared.as_mut().unwrap().wallet(h(30)).unwrap() = 1,
            4 => b.shared = Some(b.shared.take().unwrap().with_account(h(30), 7, 0, h(30), 0)),
            _ => {
                for row in [&mut a, &mut b] {
                    row.foreign.record_position(h(40), limit(false, CONTINUOUS, 6), Some(h(30)), h(8), 1);
                }
            }
        }
        let result = a.compare(b, point()).unwrap();
        assert!(result["assetEffect"].is_null());
        assert_eq!(result["interferingWriter"], true);
    }
}

mod execution;

mod consumed;

#[test]
fn cancellation_lookup_never_hides_a_new_sale_or_its_older_bid() {
    let (sale, bid) = (h(40), h(5));
    let leg = json!({"taker":sale,"maker":bid,"block":point().accepting,"tradeSequence":4,"tradeIndex":0});
    for cancel in [h(1), h(90)] {
        let candidates = BTreeMap::from([
            (cancel, order(Side::Cancel { target: sale, period: CONTINUOUS, nonce: 6 })),
            (h(2), order(Side::Cancel { target: bid, period: CONTINUOUS, nonce: 7 })),
            (sale, limit(false, CONTINUOUS, 8)),
        ]);
        for keep in [true, false] {
            let mut reads = std::collections::BTreeSet::new();
            let book = Book::read_indexed(&candidates, keep, |id| {
                assert!(reads.insert(id));
                Some(json!({"orderId":id,"buy":id==bid,"fills":[leg]}))
            });
            assert_eq!(reads, std::collections::BTreeSet::from([sale,bid]));
            for id in [sale, bid] {
                let row = &book.0[&id];
                assert!(row.get("fills").is_none());
                assert_eq!(row.get("tradeLinks").is_some(), keep);
                if keep { assert_eq!(row["tradeLinks"][0], leg); }
            }
            assert!(book.taker_only(sale, point().accepting));
            assert!(!book.taker_only(bid, point().accepting));
        }
    }
}
