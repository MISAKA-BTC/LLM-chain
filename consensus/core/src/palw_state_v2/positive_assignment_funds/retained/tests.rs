use super::*;
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionInput, TransactionOutput},
};
use misaka_palw_positive_contract::{
    assignment::control_material::encode_assignment_control_v2, identity::ResultId, rows::NativeHash64,
};

pub(super) fn event(n: u8) -> AcceptedMaterial {
    source_material(AcceptedOrigin {
        accepting_block: NativeHash64([1; 64]),
        carrier_block: NativeHash64([2; 64]),
        carrier_transaction: NativeHash64([n; 64]),
        accepted_tx_ordinal: n.into(),
        event_ordinal: 0,
        accepted_daa: 60,
        accepted_blue_score: 95,
    })
    .unwrap()
}

pub(super) fn receipt(n: u8, settlement: Option<AcceptedMaterial>) -> ServiceReceiptRow {
    ServiceReceiptRow {
        case: binding().case,
        result: binding().result,
        kind: misaka_palw_positive_contract::messages::SourceKind::Input,
        source: Digest([17; 64]),
        unit: 0,
        duty: event(1),
        response: event(n),
        provider: PrincipalId(Digest([9; 64])),
        bytes: 4,
        additional_work: 1,
        settlement,
    }
}

fn binding() -> AssignmentUseRow {
    AssignmentUseRow {
        assignment: AssignmentId(Digest([10; 64])),
        case: CaseId(Digest([11; 64])),
        result: ResultId(Digest([12; 64])),
        origin: event(1).origin,
        binding: event(1),
    }
}

#[test]
fn retained_result_recomputes_the_original_control_digest_from_case_bytes() {
    let u = binding();
    let c = AssignmentCaseBoundaryV2 {
        version: 2,
        revision: 1,
        case: u.case,
        origin: u.origin,
        selected_parent: NativeHash64([22; 64]),
        pre_event_root: Digest([23; 64]),
        before_delta_end: 17,
        populated_inputs: Digest([24; 64]),
        input_count: 3,
        fee: 8,
    };
    let mut body = vec![2, 0, 1, 0, 9];
    body.extend_from_slice(&u.assignment.0.0);
    let bytes = c.assignment_control_v2(u.assignment).canonical_bytes().unwrap();
    let payload = encode_assignment_control_v2(&bytes, &body, 8192).unwrap();
    let h = assignment_frame_v2(u.assignment, 1, Digest([31; 64]), AssignmentJournalEventKindV2::BindResult, u.origin, &payload, 8192)
        .unwrap()
        .header;
    assert!(matches_bind(&h, c, &body));
    for other in [
        AssignmentCaseBoundaryV2 { fee: 9, ..c },
        AssignmentCaseBoundaryV2 { input_count: 2, ..c },
        AssignmentCaseBoundaryV2 { populated_inputs: Digest([26; 64]), ..c },
        AssignmentCaseBoundaryV2 { selected_parent: NativeHash64([25; 64]), ..c },
        AssignmentCaseBoundaryV2 { before_delta_end: 18, ..c },
        AssignmentCaseBoundaryV2 { pre_event_root: Digest([27; 64]), ..c },
    ] {
        assert!(!matches_bind(&h, other, &body));
    }
    assert!(!matches_bind(&h, c, &body[..body.len() - 1]));
    body[8] ^= 1;
    assert!(!matches_bind(&h, c, &body));
}

fn pay(input: NativeOutpoint, responses: &[AcceptedMaterial], outputs: &[(u64, u8)]) -> Transaction {
    let u = binding();
    let mut payload = vec![1, 0, 176];
    payload.extend(
        borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::SettleAssignment {
                assignment: u.assignment,
                case: Some(u.case),
                receipts: responses.to_vec(),
            },
        })
        .unwrap(),
    );
    Transaction::new(
        0,
        vec![TransactionInput::new(native_assignment_outpoint_v2(input), vec![1, 2], 0, 1)],
        outputs.iter().map(|&(amount, key)| TransactionOutput::new(amount, p2pkh_mldsa87_spk(&[key; 64]))).collect(),
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    )
}

fn replay(before: &Balance, tx: &Transaction, at: u8, rows: &[(u8, u64)], receipts: usize) -> io::Result<Balance> {
    let raw = borsh::to_vec(tx).unwrap();
    let mut origin = event(at).origin;
    origin.carrier_transaction = NativeHash64(tx.id().as_bytes());
    let event_at = source_material(origin).unwrap();
    let mut responses: Vec<Response> = rows
        .iter()
        .map(|&(id, amount)| Response {
            receipt: receipt(id, Some(event_at)),
            seen: true,
            debit: Some((native_assignment_outpoint_v2(before.point.unwrap()), amount)),
        })
        .collect();
    payment(
        before,
        &mut responses,
        &binding(),
        origin,
        Digest([8; 64]),
        Digest([9; 64]),
        carrier::parse(&raw).ok_or_else(different)?,
        receipts,
    )
}

#[test]
fn retained_case_follows_each_literal_output_and_paid_input_on_a_daa_plateau() {
    let first = NativeOutpoint { transaction: binding().origin.carrier_transaction, index: 3 };
    let initial = Balance { point: Some(first), amount: 35, last: None };
    let tx = pay(first, &[event(3), event(2)], &[(4, 9), (3, 9), (28, 8)]);
    let next = replay(&initial, &tx, 4, &[(2, 3), (3, 4)], 2).unwrap();
    assert_eq!(next.amount, 28);
    let point = next.point.unwrap();
    assert_eq!(point, NativeOutpoint { transaction: NativeHash64(tx.id().as_bytes()), index: 2 });
    let tx2 = pay(point, &[event(5)], &[(2, 9), (26, 8)]);
    let final_state = replay(&next, &tx2, 6, &[(5, 2)], 1).unwrap();
    assert_eq!(final_state.amount, 26);
    assert_eq!(final_state.point.unwrap().index, 1);
    assert!(replay(&next, &tx2, 4, &[(5, 2)], 1).is_err());
    assert!(replay(&initial, &tx2, 6, &[(5, 2)], 1).is_err());
    assert!(replay(&next, &tx, 6, &[(2, 3), (3, 4)], 2).is_err());
}

#[test]
fn retained_case_rejects_repeated_receipts_reordered_amounts_and_diverted_change() {
    let first = NativeOutpoint { transaction: binding().origin.carrier_transaction, index: 3 };
    let before = Balance { point: Some(first), amount: 35, last: None };
    let wrong = [
        pay(first, &[event(2), event(2)], &[(3, 9), (3, 9), (29, 8)]),
        pay(first, &[event(3), event(2)], &[(3, 9), (4, 9), (28, 8)]),
        pay(first, &[event(2), event(3)], &[(3, 9), (4, 7), (28, 8)]),
        pay(first, &[event(2), event(3)], &[(3, 9), (4, 9), (28, 7)]),
        pay(first, &[event(2), event(3)], &[(3, 9), (4, 9), (27, 8)]),
        pay(first, &[event(2), event(3)], &[(3, 9), (4, 9)]),
    ];
    for tx in wrong {
        assert!(replay(&before, &tx, 4, &[(2, 3), (3, 4)], 2).is_err());
    }
    let mut valid = pay(first, &[event(2), event(3)], &[(3, 9), (4, 9), (28, 8)]);
    let raw = borsh::to_vec(&valid).unwrap();
    assert_eq!(retained_case_transaction_v2(&raw), Some((valid.payload.as_slice(), &valid.id().as_bytes())));
    assert!(retained_case_transaction_v2(&raw[..raw.len() - 1]).is_none());
    valid.inputs.push(valid.inputs[0].clone());
    assert!(replay(&before, &valid, 4, &[(2, 3), (3, 4)], 2).is_err());
}

#[test]
fn retained_transaction_recomputes_each_input_output_and_change_before_trusting_cached_id() {
    use crate::tx::ScriptPublicKey;
    let first = NativeOutpoint { transaction: binding().origin.carrier_transaction, index: 3 };
    let mut tx = pay(first, &[event(2)], &[(3, 9), (28, 8)]);
    let mut external = tx.inputs[0].clone();
    external.previous_outpoint.index += 1;
    external.sequence = u64::MAX;
    tx.inputs.push(external);
    tx.outputs.push(TransactionOutput::new(7, ScriptPublicKey::from_vec(2, vec![8; 257])));
    tx.version = 1;
    tx.lock_time = 57;
    tx.gas = 31;
    tx.finalize();
    let check = |t: &Transaction| {
        let raw = borsh::to_vec(t).unwrap();
        assert_eq!(retained_case_transaction_v2(&raw).is_some(), t.id_is_current());
    };
    check(&tx);
    // These fields belong to other checks, not the non-coinbase ID.
    tx.inputs[1].signature_script = vec![42; 4097];
    tx.inputs[0].sig_op_count += 1;
    tx.set_mass(29);
    assert!(tx.id_is_current());
    check(&tx);
    let changes: [fn(&mut Transaction); 10] = [
        |t| t.version ^= 1,
        |t| t.inputs[0].previous_outpoint.index ^= 8,
        |t| t.inputs[1].previous_outpoint.index ^= 8,
        |t| t.inputs[1].sequence ^= 1,
        |t| t.outputs[0].value += 1,
        |t| t.outputs[1].script_public_key = p2pkh_mldsa87_spk(&[11; 64]),
        |t| t.outputs[2].value += 1,
        |t| t.lock_time += 1,
        |t| t.gas ^= 2,
        |t| t.payload.push(0),
    ];
    for change in changes {
        let mut stale = tx.clone();
        change(&mut stale);
        assert!(!stale.id_is_current());
        check(&stale);
        stale.finalize();
        check(&stale);
    }
    let mut raw = borsh::to_vec(&tx).unwrap();
    *raw.last_mut().unwrap() ^= 1;
    assert!(retained_case_transaction_v2(&raw).is_none());
}

#[test]
fn retained_case_prices_first_responses_once_including_unpaid_units() {
    let input = native_assignment_outpoint_v2(NativeOutpoint { transaction: binding().origin.carrier_transaction, index: 1 });
    let mut paid = Response { receipt: receipt(2, Some(event(4))), debit: Some((input, 8)), seen: false };
    let mut unpaid = Response { receipt: receipt(3, None), debit: None, seen: false };
    let mut left = 14;
    assert!(paid.price(event(2), 9, &mut left).is_err());
    assert!(paid.price(event(3), 8, &mut left).is_err());
    paid.price(event(2), 8, &mut left).unwrap();
    assert!(paid.price(event(2), 8, &mut left).is_err());
    assert!(unpaid.price(event(3), 7, &mut left).is_err());
    assert_eq!(left, 6);
    unpaid.price(event(3), 6, &mut left).unwrap();
    assert_eq!(left, 0);
}

#[test]
fn retained_p_pin_follows_the_matched_finish_not_a_later_payment() {
    let finish = event(4);
    let witness = WitnessId(Digest([11; 64]));
    let pin = PositiveCertificationFinalV2 { origin: finish.origin, witness, material: finish };
    check_retained_finish(pin, finish, witness).unwrap();
    assert!(check_retained_finish(pin, event(5), witness).is_err());
    assert!(check_retained_finish(pin, AcceptedMaterial { digest: event(5).digest, ..finish }, witness).is_err());
    assert!(check_retained_finish(pin, finish, WitnessId(Digest([12; 64]))).is_err());
    assert!(check_retained_finish(PositiveCertificationFinalV2 { origin: event(5).origin, ..pin }, finish, witness).is_err());
}
