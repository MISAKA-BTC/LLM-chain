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
