use super::*;
use crate::palw_state_v2::moe3_order::batch::venue::Policy;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn book() -> Book {
    Book {
        order: h(2),
        burn_only: true,
        market_one: false,
        p: Profile {
            activation_daa: 10,
            max_step_ms: 500,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            mdc: None,
            listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        },
    }
}

fn doc() -> Value {
    let fill = json!({"block":h(5),"taker":h(2),"maker":h(6),"tick":"100","lots":"1","costSompi":"10000",
        "sellerNetSompi":"9025","burnSompi":"975","creatorSompi":"0","tradeSequence":"2","tradeIndex":"0",
        "priceSompi":"9500","buyerCostPerLotSompi":"10000","sellerGrossSompi":"9500","buyerBurnSompi":"500",
        "buyerCreatorSompi":"0","sellerBurnSompi":"475","sellerCreatorSompi":"0","settlement":"settled"});
    let row = json!({"orderId":h(2),"status":"filled","model":h(7),"owner":h(8),"buy":true,"tick":"101","lots":"1",
        "filledLots":"1","lotAtoms":"1","remainingLots":"0","unfilledLots":"0","heldSompi":"0","heldAtoms":"0",
        "releasedSompi":"100","releasedAtoms":"0","priceImprovementSompi":"100","grossSompi":"10000",
        "burnSompi":"500","creatorSompi":"0","feeSompi":"500","sellerNetSompi":null,"priority":"2",
        "expiresMs":null,"deadlineDaa":null,"maxFeeSompi":null,"cancelBlock":null,"cancelTransaction":null,
        "fills":[fill],"settlement":"settled"});
    let point = json!({"block":h(1),"root":h(3),"daa":"18","elapsedMs":"36000001","row":row});
    json!({"kind":SETTLEMENT_VIEW,"version":1,"network":"devnet","genesis":h(10),"consensusParamsId":h(11),
        "consensusScheduleId":h(12),"profileId":h(13),"order":h(2),"tip":h(1),"daa":"18",
        "externalWithdrawalAuthorized":false,"previousAnchor":null,"latest":point,"safe":{"block":h(1),"root":h(3)},
        "settled":point,"comparison":null,"generation":"1","status":"settled"})
}

fn valid(d: &Value, previous: Option<Anchor>) -> bool {
    observation(d, h(1), previous, book()).is_ok()
}

#[test]
fn finality_requires_exact_individual_fills_and_selected_coordinates() {
    let d = doc();
    assert!(valid(&d, None));
    assert!(!valid(&d, Some((h(1), h(3)))));
    assert!(check_order_result(&d, &crate::config::params::DEVNET_PARAMS, h(1), h(2), None).is_err());
    for (path, bad) in [
        ("/externalWithdrawalAuthorized", json!(true)),
        ("/generation", json!("01")),
        ("/tip", json!(h(3))),
        ("/latest/elapsedMs", json!("18446744073709551616")),
        ("/safe/root", json!(h(2))),
        ("/latest/row/fills/0/settlement", json!("provisional")),
        ("/settled/row/fills/0/settlement", json!("unknown")),
        ("/settled/row/fills/0/block", json!(h(9))),
        ("/comparison", json!({})),
    ] {
        let mut changed = d.clone();
        *changed.pointer_mut(path).unwrap() = bad;
        assert!(!valid(&changed, None), "{path}");
    }
    // Two consistently forged copies are still checked against native accounting.
    for (path, bad) in [
        ("/fills/0/tradeSequence", json!("3")),
        ("/fills/0/tradeIndex", json!("1")),
        ("/fills/0/costSompi", json!("10100")),
        ("/fills/0/sellerBurnSompi", json!("476")),
        ("/fills/0/creatorSompi", json!(0)),
        ("/fills/0/maker", json!(h(2))),
        ("/fillsTruncated", json!(true)),
        ("/feeSompi", json!("0500")),
        ("/heldAtoms", json!("1")),
        ("/releasedSompi", json!("0")),
        ("/lotAtoms", json!("340282366920938463463374607431768211456")),
    ] {
        let mut changed = d.clone();
        for k in ["latest", "settled"] {
            if path == "/fillsTruncated" {
                changed[k]["row"]["fillsTruncated"] = bad.clone();
            } else {
                *changed[k]["row"].pointer_mut(path).unwrap() = bad.clone();
            }
        }
        assert!(!valid(&changed, None), "{path}");
    }
}

#[test]
fn previous_anchor_and_removed_legs_are_not_inferred_from_a_missing_order() {
    let mut d = doc();
    let mut old = d["latest"].clone();
    old["block"] = json!(h(21));
    old["root"] = json!(h(22));
    old["row"]["settlement"] = json!("historical");
    old["row"]["fills"][0].as_object_mut().unwrap().remove("settlement");
    let previous = Some((h(21), h(22)));
    d["previousAnchor"] = json!({"block":h(21),"root":h(22)});
    d["comparison"] = json!({"relation":"previous-unavailable","fillComparisonComplete":false});
    assert!(valid(&d, previous));
    d["comparison"]["removedFillIndices"] = json!([0]);
    assert!(!valid(&d, previous));
    for k in ["latest", "settled"] {
        d[k]["row"] = json!({"status":"not-found","settlement":"not-observed"});
    }
    d["status"] = json!("not-observed");
    d["comparison"] = json!({"relation":"off-branch","previous":old,"rowChanged":true,"removedFillIndices":[0],
        "fillComparisonComplete":true,"removedClearingReceipt":null,"currentStatus":"not-found"});
    assert!(valid(&d, previous));
    for (path, bad) in [
        ("/previous/root", json!(h(31))),
        ("/relation", json!("extended")),
        ("/previous/row/settlement", json!("settled")),
        ("/removedFillIndices", json!([])),
        ("/removedFillIndices", json!([0, 0])),
        ("/rowChanged", json!(false)),
        ("/fillComparisonComplete", json!(false)),
        ("/removedClearingReceipt", json!(h(5))),
    ] {
        let mut changed = d.clone();
        *changed["comparison"].pointer_mut(path).unwrap() = bad;
        assert!(!valid(&changed, previous), "{path}");
    }
}

#[test]
fn provisional_and_safety_stop_do_not_grant_external_spend() {
    let mut d = doc();
    d["settled"] = json!({"block":h(9),"root":h(10),"daa":"17","elapsedMs":"36000000",
        "row":{"status":"not-found","settlement":"not-observed"}});
    d["safe"] = json!({"block":h(9),"root":h(10)});
    d["status"] = json!("provisional");
    d["latest"]["row"]["settlement"] = json!("provisional");
    assert!(!valid(&d, None));
    d["latest"]["row"]["fills"][0]["settlement"] = json!("provisional");
    assert!(valid(&d, None));
    for status in ["pending", "safety-stop"] {
        let mut pending = d.clone();
        pending["status"] = json!(status);
        pending.as_object_mut().unwrap().remove("generation");
        assert!(!valid(&pending, None));
        for k in ["latest", "safe", "settled"] {
            pending[k] = Value::Null;
        }
        assert!(valid(&pending, None));
        pending.as_object_mut().unwrap().remove("safe");
        assert!(!valid(&pending, None));
    }
}

#[test]
fn owner_round_sale_keeps_unknown_fee_and_checks_receipt() {
    let (block, model, root) = (h(1), h(7), h(3));
    let receipt = kaspa_hashes::blake2b_512_keyed(
        b"MISAKA/auction/receipt/v1",
        &[block.as_byte_slice().as_slice(), model.as_byte_slice(), &0u64.to_be_bytes(), root.as_byte_slice()].concat(),
    );
    let mut row = json!({"status":"closed","owner":h(8),"buy":false,"lots":"1","filledLots":"1","model":model,
        "orderId":h(2),"remainingLots":"0","unfilledLots":"0","heldSompi":"0","heldAtoms":"0","lotAtoms":"1",
        "expiresMs":null,"deadlineDaa":null,"priceSompi":"9595","grossSompi":"9595","feeScope":"owner-round",
        "feeSompi":null,"burnSompi":null,"creatorSompi":null,"sellerNetSompi":null,"releasedSompi":"0","releasedAtoms":"0",
        "clearing":{"receipt":receipt,"block":block,"model":model,"period":"0","priceSompi":"9595","crossedLots":"2",
            "poolLots":"0","burnSompi":"1969","creatorSompi":"0","inputRoot":root,"fillsRoot":h(9)}});
    assert!(rows::validate(&row, book()).is_ok());
    row["sellerNetSompi"] = json!("9116");
    assert!(rows::validate(&row, book()).is_err());
    row["sellerNetSompi"] = Value::Null;
    row["clearing"]["period"] = json!("1");
    assert!(rows::validate(&row, book()).is_err());
}

#[test]
fn a_resting_order_cannot_gain_taker_fills_or_double_count_a_truncated_prefix() {
    let snapshot = |block, lots, gross, fills:Vec<Value>, truncated| Snapshot {
        anchor:(h(block),h(block+1)), daa:12, elapsed:85, labels:vec![],
        row: json!({"orderId":h(2),"status":"partial","buy":true,"priority":"2","fills":fills,
             "filledLots":lots,"grossSompi":gross,"fillsTruncated":truncated}),
    };
    let leg = |maker,taker,seq,idx| json!({"maker":h(maker),"taker":h(taker),"tradeSequence":seq,
        "tradeIndex":idx,"costSompi":"20000","lots":"2"});
    let prior = leg(6,2,"2","0");
    let base = snapshot(1,"2","20000",vec![prior.clone()],false);
    let good = leg(2,7,"3","0");
    let inserted = leg(7,2,"2","1");
    assert!(snapshot(3,"4","40000",vec![prior.clone(),good.clone()],false).extends(&base).is_ok());
    assert!(snapshot(3,"4","40000",vec![prior.clone(),inserted.clone()],false).extends(&base).is_err());
    assert!(snapshot(3,"4","40000",vec![inserted],true).extends(&base).is_err());
    let partial = snapshot(1,"3","30000",vec![prior.clone()],true);
    assert!(snapshot(3,"4","40000",vec![good.clone()],true).extends(&partial).is_ok());
    assert!(snapshot(3,"4","40000",vec![leg(2,6,"3","0")],true).extends(&partial).is_err());
    assert!(snapshot(3,"4","39999",vec![good.clone()],true).extends(&partial).is_err());
    let mut oversized = good;
    oversized["lots"] = json!("3");
    assert!(snapshot(3,"4","40000",vec![oversized],true).extends(&partial).is_err());
    assert!(snapshot(3,"4","40000",vec![prior],true).extends(&partial).is_ok());
}

#[test]
fn incomplete_display_cannot_assert_removal_or_unproven_protection() {
    let mut d = doc();
    let mut b = book();
    b.p.max_orders = 1;
    b.p.listing.as_mut().unwrap().max_matches = 1;
    let previous = Some((h(21), h(22)));
    d["previousAnchor"] = json!({"block":h(21),"root":h(22)});
    let mut old = d["latest"].clone();
    old["block"] = json!(h(21));
    old["root"] = json!(h(22));
    old["row"]["settlement"] = json!("historical");
    old["row"]["fills"][0].as_object_mut().unwrap().remove("settlement");
    d["comparison"] = json!({"relation":"off-branch","previous":old,"rowChanged":true,"removedFillIndices":[],
        "fillComparisonComplete":false,"removedClearingReceipt":null,"currentStatus":"partial"});
    d["status"] = json!("provisional");
    d["settled"]["block"] = json!(h(9));
    d["safe"]["block"] = json!(h(9));
    d["settled"]["root"] = json!(h(10));
    d["safe"]["root"] = json!(h(10));
    for (point, lots, label) in [("settled", 2u64, "protected-open"), ("latest", 3u64, "provisional")] {
        let row = &mut d[point]["row"];
        row["status"] = json!("partial");
        row["settlement"] = json!(label);
        row["fillsTruncated"] = json!(true);
        row["tick"] = json!("100");
        row["lots"] = json!("4");
        row["filledLots"] = json!(lots.to_string());
        for key in ["remainingLots", "unfilledLots"] {
            row[key] = json!((4 - lots).to_string());
        }
        row["heldSompi"] = json!(((4 - lots) * 10000).to_string());
        row["releasedSompi"] = json!("0");
        row["priceImprovementSompi"] = json!("0");
        row["grossSompi"] = json!((lots * 10000).to_string());
        for key in ["feeSompi", "burnSompi"] {
            row[key] = json!((lots * 500).to_string());
        }
        row["expiresMs"] = json!("40000000");
        row["deadlineDaa"] = json!("50");
        row["maxFeeSompi"] = json!("9999");
    }
    // Reaccepting the same signed transaction on the detached branch
    // keeps four lots at tick 100 even though the displayed fills differ.
    let mut historical = d["settled"]["row"].clone();
    historical["settlement"] = json!("historical");
    historical["fills"][0].as_object_mut().unwrap().remove("settlement");
    d["comparison"]["previous"]["row"] = historical;
    let f = &mut d["latest"]["row"]["fills"][0];
    f["maker"] = json!(h(2));
    f["taker"] = json!(h(15));
    f["tradeSequence"] = json!("3");
    f["settlement"] = json!("unknown");
    assert!(observation(&d, h(1), previous, b).is_ok());
    let mut contradicted = d.clone();
    contradicted["latest"]["row"]["fills"][0] = d["settled"]["row"]["fills"][0].clone();
    contradicted["latest"]["row"]["fills"][0]["block"] = json!(h(777));
    contradicted["latest"]["row"]["fills"][0]["settlement"] = json!("unknown");
    assert!(observation(&contradicted, h(1), previous, b).is_err());
    for status in ["settled", "provisional"] {
        let mut changed = d.clone();
        changed["latest"]["row"]["fills"][0]["settlement"] = json!(status);
        assert!(observation(&changed, h(1), previous, b).is_err());
    }
    d["comparison"]["removedFillIndices"] = json!([0]);
    assert!(observation(&d, h(1), previous, b).is_err());
}

#[test]
fn wallet_contract_matches_network_profile_activation_and_exact_fee_rules() {
    use crate::{
        Hash,
        network::{NetworkId, NetworkType},
    };
    let network = NetworkId::new(NetworkType::Devnet);
    let contract = OrderContract {
        seller_receipts: false,
        network,
        genesis: h(10),
        params: Hash::from_u64_word(11),
        schedule: Hash::from_u64_word(12),
        profile: h(13),
        activation: 18,
        book: book().p,
        burn_only: true,
        market_one: false,
    };
    let encoded = contract.encode().unwrap();
    let loaded = OrderContract::from_trusted_json(&encoded, network).unwrap();
    assert_eq!(loaded.encode().unwrap(), encoded);
    assert_eq!(loaded.seller_payment_rules(17), None);
    assert_eq!(loaded.seller_payment_rules(18), Some((false,true)));
    let mut public = loaded.clone();
    public.seller_receipts = true;
    let text = public.encode().unwrap();
    assert_eq!(OrderContract::from_trusted_json(&text,network).unwrap().seller_payment_rules(18),Some((true,true)));
    assert!(OrderContract::from_trusted_json(&text.replace("market-seller-v1","unknown"),network).is_err());
    assert!(OrderContract::from_trusted_json(&encoded, NetworkId::new(NetworkType::Mainnet)).is_err());
    assert!(OrderContract::from_trusted_json(&" ".repeat(16 * 1024 + 1), network).is_err());
    let mut d = doc();
    d["consensusParamsId"] = json!(contract.params);
    d["consensusScheduleId"] = json!(contract.schedule);
    loaded.check_result(&d, h(1), h(2), None).unwrap();
    for (path, bad) in [
        ("/genesis", json!(h(999))),
        ("/network", json!("mainnet")),
        ("/consensusScheduleId", json!(contract.params)),
        ("/profileId", json!(h(999))),
        ("/latest/row/fills/0/creatorSompi", json!("1")),
        ("/latest/row/fills/0/sellerNetSompi", json!("9007199254740993")),
    ] {
        let mut changed = d.clone();
        *changed.pointer_mut(path).unwrap() = bad;
        assert!(loaded.check_result(&changed, h(1), h(2), None).is_err(), "{path}");
    }
    let mut later = loaded.clone();
    later.activation = 19;
    assert!(later.check_result(&d, h(1), h(2), None).is_err());
    let mut large = contract;
    large.book.lot_atoms = (1u128 << 70) + 123;
    assert_eq!(OrderContract::from_trusted_json(&large.encode().unwrap(), network).unwrap().book, large.book);
}

#[test]
fn known_protected_snapshot_cannot_be_reported_as_unavailable_history() {
    let mut d = doc();
    d["settled"]["block"] = json!(h(9));
    d["safe"]["block"] = json!(h(9));
    d["previousAnchor"] = d["safe"].clone();
    d["comparison"] = json!({"relation":"previous-unavailable","fillComparisonComplete":false});
    assert!(!valid(&d, Some((h(9), h(3)))));
    d["previousAnchor"]["block"] = json!(h(12));
    assert!(valid(&d, Some((h(12), h(3)))));
}

fn with_history(mut d: Value, block: Hash64, root: Hash64, relation: &str) -> Value {
    let mut old = d["latest"].clone();
    old["block"] = json!(block);
    old["root"] = json!(root);
    old["row"]["settlement"] = json!("historical");
    old["row"]["fills"][0].as_object_mut().unwrap().remove("settlement");
    d["previousAnchor"] = json!({"block":block,"root":root});
    d["comparison"] = json!({"relation":relation,"previous":old,"rowChanged":false,"removedFillIndices":[],
        "fillComparisonComplete":true,"removedClearingReceipt":null,"currentStatus":"filled"});
    d
}

#[test]
fn reaccepted_order_preserves_signed_terms_but_not_previous_trade_priority() {
    let previous = Some((h(21), h(22)));
    let mut d = with_history(doc(), h(21), h(22), "off-branch");
    assert!(valid(&d, previous));
    d["comparison"]["previous"]["row"]["priority"] = json!("3");
    d["comparison"]["previous"]["row"]["fills"][0]["tradeSequence"] = json!("3");
    d["comparison"]["rowChanged"] = json!(true);
    d["comparison"]["removedFillIndices"] = json!([0]);
    assert!(valid(&d, previous));
    for field in ["owner", "model", "orderId"] {
        let mut forged = d.clone();
        forged["comparison"]["previous"]["row"][field] = json!(h(99));
        assert!(!valid(&forged, previous));
    }
    d["comparison"]["relation"] = json!("extended");
    d["comparison"]["removedFillIndices"] = json!([]);
    assert!(!valid(&d, previous));
}

#[test]
fn same_anchor_requires_the_original_root_and_identical_historical_row() {
    let previous = Some((h(1), h(3)));
    let d = with_history(doc(), h(1), h(3), "same");
    assert!(valid(&d, previous));
    for (path, value) in [
        ("/comparison/previous/root", json!(h(11))),
        ("/comparison/previous/daa", json!("17")),
        ("/comparison/previous/row/fills/0/block", json!(h(12))),
        ("/comparison/relation", json!("off-branch")),
    ] {
        let mut changed = d.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(!valid(&changed, previous));
    }
}

#[test]
fn retained_ancestors_must_agree_even_when_both_could_extend_to_latest() {
    let mut d = with_history(doc(), h(21), h(22), "extended");
    let previous = Some((h(21), h(22)));
    d["comparison"]["previous"]["daa"] = json!("16");
    d["settled"] = json!({"block":h(9),"root":h(10),"daa":"15","elapsedMs":"36000000",
        "row":{"status":"not-found","settlement":"not-observed"}});
    d["safe"] = json!({"block":h(9),"root":h(10)});
    d["status"] = json!("provisional");
    d["latest"]["row"]["settlement"] = json!("provisional");
    d["latest"]["row"]["fills"][0]["settlement"] = json!("provisional");
    assert!(valid(&d, previous));
    // A terminal row at DAA 16 cannot disappear from the same branch at 17.
    d["settled"]["daa"] = json!("17");
    d["settled"]["elapsedMs"] = json!("36000001");
    assert!(!valid(&d, previous));
}

fn tracked(order: Hash64) -> (OrderContract, Value) {
    use crate::{Hash, network::{NetworkId, NetworkType}};
    let contract = OrderContract {
        seller_receipts: false,
        network: NetworkId::new(NetworkType::Devnet),
        genesis: h(10),
        params: Hash::from_u64_word(11),
        schedule: Hash::from_u64_word(12),
        profile: h(13),
        activation: 10,
        book: book().p,
        burn_only: true,
        market_one: false,
    };
    let mut d = doc();
    d["consensusParamsId"] = json!(contract.params);
    d["consensusScheduleId"] = json!(contract.schedule);
    d["order"] = json!(order);
    for key in ["latest", "settled"] {
        d[key]["row"]["orderId"] = json!(order);
        d[key]["row"]["fills"][0]["taker"] = json!(order);
    }
    (contract, d)
}

fn detached(previous: &Value) -> Value {
    let mut d = previous.clone();
    let mut old = previous["latest"].clone();
    old["row"]["settlement"] = json!("historical");
    old["row"]["fills"][0].as_object_mut().unwrap().remove("settlement");
    d["previousAnchor"] = json!({"block":old["block"],"root":old["root"]});
    d["tip"] = json!(h(21));
    d["safe"] = json!({"block":h(21),"root":h(22)});
    // At the replacement tip both views must have the same clock,
    // even if the previous safe view was one block behind.
    d["latest"]["block"] = json!(h(21));
    d["latest"]["root"] = json!(h(22));
    d["latest"]["row"] = json!({"status":"not-found","settlement":"not-observed"});
    d["settled"] = d["latest"].clone();
    d["status"] = json!("not-observed");
    d["comparison"] = json!({"relation":"off-branch","previous":old,"rowChanged":true,"removedFillIndices":[0],
        "fillComparisonComplete":true,"removedClearingReceipt":null,"currentStatus":"not-found"});
    d
}

#[test]
fn saved_order_checks_the_actual_removed_fill_even_at_the_same_anchor() {
    let (contract, mut d) = tracked(h(2));
    // The initially displayed leg was provisional. Historical views have no
    // per-leg label and must still match the saved native record.
    d["settled"] = json!({"block":h(9),"root":h(10),"daa":"17","elapsedMs":"36000000",
        "row":{"status":"not-found","settlement":"not-observed"}});
    d["safe"] = json!({"block":h(9),"root":h(10)});
    d["status"] = json!("provisional");
    d["latest"]["row"]["settlement"] = json!("provisional");
    d["latest"]["row"]["fills"][0]["settlement"] = json!("provisional");
    let saved = contract.next_checkpoint(h(1), None, None, h(2), &d, None).unwrap().unwrap();
    let prior = Some(saved.anchor());
    let update = |doc: &Value| contract.next_checkpoint(h(21), prior, Some(&saved), h(2), doc, None);
    let mut changed = detached(&d);
    assert_eq!(update(&changed).unwrap().unwrap().anchor(), (h(21), h(22)));
    for field in ["daa", "elapsedMs"] {
        let mut stale = changed.clone();
        stale["settled"][field] = d["settled"][field].clone();
        assert!(update(&stale).is_err());
    }
    changed["comparison"]["previous"]["row"]["fills"][0]["block"] = json!(h(40));
    // A legacy cursor checks coordinates only. The native row is internally
    // valid, but now references a different maker fill block.
    assert!(contract.next_checkpoint(h(21), prior, None, h(2), &changed, None).unwrap().is_some());
    assert!(update(&changed).is_err());
    changed["comparison"] = json!({"relation":"previous-unavailable","fillComparisonComplete":false});
    assert_eq!(update(&changed).unwrap(), None);
    for status in ["pending", "safety-stop"] {
        let mut paused = changed.clone();
        paused.as_object_mut().unwrap().remove("generation");
        paused["status"] = json!(status);
        for key in ["latest", "safe", "settled", "comparison"] {
            paused[key] = Value::Null;
        }
        assert_eq!(update(&paused).unwrap(), None);
    }
}

#[test]
fn replacement_checkpoint_is_ordered_and_requires_one_publication_and_both_histories() {
    let (contract, first) = tracked(h(2));
    let (_, second) = tracked(h(42));
    let saved = contract.next_checkpoint(h(1), None, None, h(2), &first, Some((h(42), &second))).unwrap().unwrap();
    assert!(saved.check_scope(&contract, h(2), None).is_err());
    assert!(saved.check_scope(&contract, h(42), Some(h(2))).is_err());
    let mut other = contract.clone();
    other.activation += 1;
    assert!(saved.check_scope(&other, h(2), Some(h(42))).is_err());
    let next = detached(&first);
    let old = detached(&second);
    let update = |doc: &Value| contract.next_checkpoint(h(21), Some(saved.anchor()), Some(&saved), h(2), &next, Some((h(42), doc)));
    assert!(update(&old).unwrap().is_some());
    for (path, bad) in [
        ("/generation", json!("2")),
        ("/comparison/previous/row/fills/0/block", json!(h(44))),
        ("/comparison/previous/elapsedMs", json!("36000002")),
    ] {
        let mut changed = old.clone();
        *changed.pointer_mut(path).unwrap() = bad;
        contract.check_result(&changed, h(21), h(42), Some(saved.anchor())).unwrap();
        assert!(update(&changed).is_err(), "{path}");
    }
}

#[test]
fn market_one_open_order_requires_original_signed_period_and_dynamic_reference() {
    use crate::palw_state_v2::moe3_order::batch::venue::{MARKET_1_ROUND_BASE, ROUND_BASE};
    let v7 = Book { market_one: true, ..book() };
    let mut row = json!({"status":"open","model":h(7),"owner":h(8),"orderId":h(2),
        "period":MARKET_1_ROUND_BASE.to_string(),"referenceTick":"102","buy":true,"tick":"107","lots":"1",
        "maxFeeSompi":"10000","expiresMs":"900000","deadlineDaa":"20","registered":true,
        "lotAtoms":"1","filledLots":"0","remainingLots":"1","unfilledLots":"1","heldSompi":"10700",
        "heldAtoms":"0","ownerReservedSompi":"10700","ownerReservedModelAtoms":"0",
        "releasedSompi":"0","releasedAtoms":"0","feeSompi":"0"});
    rows::validate(&row, v7).unwrap();
    assert!(rows::validate(&row, book()).is_err());
    row["referenceTick"] = json!("100");
    assert!(rows::validate(&row, v7).is_err());
    row["referenceTick"] = json!("102");
    row["period"] = json!(ROUND_BASE.to_string());
    assert!(rows::validate(&row, v7).is_err());
    row.as_object_mut().unwrap().remove("referenceTick");
    assert!(rows::validate(&row, book()).is_err());
}

#[test]
fn only_the_locally_pinned_order_contract_selects_market_one() {
    let (mut contract, _) = tracked(h(2));
    let old = contract.encode().unwrap();
    assert!(!old.contains("marketRules"));
    contract.market_one = true;
    let text = contract.encode().unwrap();
    let restored = OrderContract::from_trusted_json(&text, contract.network).unwrap();
    assert!(restored.market_one);
    assert_eq!(restored.encode().unwrap(), text);
    assert!(OrderContract::from_trusted_json(&text.replace("T13-MARKET-1", "future"), contract.network).is_err());
    contract.burn_only = false;
    assert!(OrderContract::from_trusted_json(&contract.encode().unwrap(), contract.network).is_err());
}
