use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_tb1::panel_material::MaterialPayment,
    tx::{TransactionInput, TransactionOutput},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> TransactionOutpoint {
    TransactionOutpoint::new(h(n), 0)
}
fn reference() -> Moe2AwardReference {
    Moe2AwardReference { claim: h(1), attempt: [2; 32], close: h(3), slot: 4, reservation: h(5) }
}

fn carrier(inputs: &[u64], change: u64, payload: &[u8]) -> Transaction {
    Transaction::new(
        0,
        inputs.iter().map(|i| TransactionInput::new(point(*i), vec![], 0, 1)).collect(),
        vec![TransactionOutput::new(change, p2pkh_mldsa87_spk(&h(6).as_bytes()))],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload.to_vec(),
    )
}

#[test]
fn supplier_guard_checks_all_inputs_and_the_tip_payment_before_virtual_debit() {
    let tx = carrier(&[10, 11], 95, &[]);
    assert_eq!(held(&tx, |_| Ok(None)).unwrap(), None);
    assert!(matches!(held(&tx, |p|Ok((p==point(11)).then_some(h(1)))),
        Err(TxRuleError::SpendsNonReleasableBond(p)) if p==point(11)));
    assert!(matches!(held(&tx, |_| Err(std::io::ErrorKind::InvalidData.into())), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
    let paid = [11, 12].map(|i| MaterialPayment { input: point(i), transaction: h(i + 100), payer: h(6), fee: 5 });
    assert!(pending_spend(&tx, None).is_ok());
    assert!(pending_spend(&tx, Some(paid)).is_err());
    assert!(pending_spend(&carrier(&[12], 95, &[]), Some(paid)).is_err());
    assert!(pending_spend(&carrier(&[13], 95, &[]), Some(paid)).is_ok());
}

#[test]
fn supplier_legs_require_the_current_side_positive_change_and_individual_fee_caps() {
    let entry = UtxoEntry::new(100, p2pkh_mldsa87_spk(&h(6).as_bytes()), 30, false);
    let check = |tx: &Transaction| payment_leg(tx, &entry, [point(11), point(12)], [5, 8]);
    let reference = reference().encode();
    assert_eq!(check(&carrier(&[11], 95, REPLY_TAG)), Some(0));
    assert_eq!(check(&carrier(&[12], 92, &reference)), Some(1));
    assert_eq!(check(&carrier(&[11], 97, REPLY_TAG)), Some(0));
    for bad in [
        carrier(&[11], 95, &[]),
        carrier(&[11], 95, &reference),
        carrier(&[12], 95, REPLY_TAG),
        carrier(&[13], 95, REPLY_TAG),
        carrier(&[11, 12], 95, REPLY_TAG),
        carrier(&[11], 94, REPLY_TAG),
        carrier(&[12], 91, &reference),
        carrier(&[11], 100, REPLY_TAG),
        carrier(&[11], 0, REPLY_TAG),
    ] {
        assert_eq!(check(&bad), None);
    }
    let mut wrong = carrier(&[11], 95, REPLY_TAG);
    wrong.outputs[0].script_public_key = p2pkh_mldsa87_spk(&h(7).as_bytes());
    wrong.finalize();
    assert_eq!(check(&wrong), None);
}

#[test]
fn supplier_pair_survives_reverse_refill_and_defers_fragments_without_moving_other_fees() {
    // Model the post-validation handoff. These rows exercise selection,
    // not signature verification or admission of a real material request.
    let answer = carrier(&[11], 95, REPLY_TAG);
    let source = carrier(&[12], 92, &reference().encode());
    let other = carrier(&[13], 97, &[]);
    let answer_leg = Leg { parent: h(20), claim: h(1), attempt: [2; 32], reply: true };
    let source_leg = Leg { reply: false, ..answer_leg };
    let mut checked = Checked::from([(source.id(), source_leg)]);
    let mut txs = vec![source.clone(), other.clone()];
    assert!(!complete(&txs, &checked, |_, _, _| true));
    txs.push(answer.clone());
    checked.insert(answer.id(), answer_leg);
    assert!(complete(&txs, &checked, |leg, a, b| leg.claim == h(1) && a.id() == answer.id() && b.id() == source.id()));
    assert!(!complete(&txs, &checked, |_, _, _| false));
    let mut duplicate = txs.clone();
    duplicate.push(source.clone());
    assert!(!complete(&duplicate, &checked, |_, _, _| true));
    assert!(!complete(&txs[1..], &checked, |_, _, _| true));
    for changed in
        [Leg { parent: h(21), ..source_leg }, Leg { claim: h(9), ..source_leg }, Leg { attempt: [8; 32], ..source_leg }, answer_leg]
    {
        checked.insert(source.id(), changed);
        assert!(!complete(&txs, &checked, |_, _, _| true));
    }
    let mut fees = vec![8, 3, 5];
    super::super::template::defer_packet_rows(&mut txs, &mut fees, |tx| checked.contains_key(&tx.id()));
    assert_eq!(txs, vec![other]);
    assert_eq!(fees, vec![3]);
    assert!(complete(&txs, &checked, |_, _, _| false));
}

#[test]
fn refill_reference_for_a_different_supplier_does_not_displace_the_chosen_reply() {
    let answer = carrier(&[11], 95, REPLY_TAG);
    let source = carrier(&[12], 92, &reference().encode());
    let extra = carrier(&[14], 95, &Moe2AwardReference { claim: h(9), ..reference() }.encode());
    let current = Leg { parent: h(20), claim: h(1), attempt: [2; 32], reply: false };
    let checked = Checked::from([
        (source.id(), current),
        (extra.id(), Leg { claim: h(9), ..current }),
        (answer.id(), Leg { reply: true, ..current }),
    ]);
    let mut body = vec![extra, answer, source];
    let mut fees = vec![1, 5, 8];
    let competing = competing_references(&body, &checked).unwrap();
    super::super::template::defer_packet_rows(&mut body, &mut fees, competing);
    assert_eq!(fees, vec![5, 8]);
    assert!(complete(&body, &checked, |_, _, _| true));
}
