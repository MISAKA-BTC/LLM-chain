//! Literal receipt replay only. The rooted row validator separately
//! certifies the funding cursor, global ordinal prefix and once records.
use super::*;
use kaspa_consensus_core::palw_positive_rows_v2::restore::PositiveAuxRowsV2 as Aux;
use misaka_palw_positive_contract::assignment::control_material::encode_assignment_control_v2;

fn add_row(aux: &mut Aux, item: NativeRowBody) {
    let (key, raw) = row(item);
    aux.insert((KERNEL_AUX_TABLE, key), raw);
}

fn service(a: &AssignmentRow, at: u32, ordinal: u64, tag: u8) -> AssignmentSettlementRow {
    AssignmentSettlementRow {
        assignment: a.id(),
        funding: AssignmentSettlementFundingV2::Poster,
        leg: AssignmentSettlementLegV2::ServiceFee,
        party: principal(&a.worker_key),
        ordinal,
        debit: bond(41),
        recipient: d(62),
        amount: 17,
        receipt: material(tag),
        once: AcceptedMaterial { origin: origin(at), digest: d(tag + 1) },
        origin: origin(at),
    }
}

fn check(
    payments: &mut Payments<'_>,
    at: AcceptedOrigin,
    id: AssignmentId,
    case: Option<CaseId>,
    receipts: &[AcceptedMaterial],
) -> StoreResult<()> {
    let boundary = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: id,
        origin: at,
        selected_parent: NativeHash64([88; 64]),
        pre_event_root: d(51),
        before_delta_end: 3,
        populated_inputs: d(52),
        input_count: 2,
        fee: 1,
    };
    let body = borsh::to_vec(&(2u16, 1u16, 12u8, id, case, receipts)).unwrap();
    let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &body, 4096).unwrap();
    let frame = assignment_frame_v2(id, 1, d(17), AssignmentJournalEventKindV2::Settlement, at, &payload, 4096).unwrap();
    let raw = encode_assignment_journal_record_v2(frame.header, &payload, 4096).unwrap();
    retained_control(&AssignmentJournalRecordViewV2::decode(&raw, 4096).unwrap(), payments, |_| panic!("unexpected Join")).map(|_| ())
}

#[test]
fn retained_partial_receipts_follow_numeric_order_and_the_original_use_in_both_directions() {
    let mut a = assignment();
    let id = a.id();
    let case = CaseId(d(90));
    let result = ResultId(d(91));
    a.status = AssignmentStatusV2::Consumed { case, result };
    let mut aux = Aux::new();
    let mut first = service(&a, 5, 255, 31);
    first.funding = AssignmentSettlementFundingV2::Prover(bond(25));
    let second = AssignmentSettlementRow { funding: first.funding, ..service(&a, 5, 256, 32) };
    let later = AssignmentSettlementRow { debit: bond(42), ..service(&a, 7, 257, 33) };
    for line in [second, later, first] {
        add_row(&mut aux, NativeRowBody::AssignmentSettlement(line));
    }
    assert!(Payments::open(&aux, &a, 65536, 65536, PaymentOrder::Export).is_err());
    add_row(
        &mut aux,
        NativeRowBody::AssignmentUse(AssignmentUseRow {
            assignment: id,
            case,
            result,
            origin: origin(6),
            binding: AcceptedMaterial { origin: origin(6), digest: d(9) },
        }),
    );
    let before = [first.receipt, second.receipt];
    let after = [later.receipt];
    let mut send = Payments::open(&aux, &a, 65536, 65536, PaymentOrder::Export).unwrap();
    assert!(check(&mut send, origin(7), id, Some(case), &after).is_err());
    assert!(check(&mut send, origin(5), id, Some(case), &before).is_err());
    assert!(check(&mut send, origin(5), id, None, &[second.receipt, first.receipt]).is_err());
    assert!(check(&mut send, origin(5), id, None, &before[..1]).is_err());
    assert!(check(&mut send, AcceptedOrigin { carrier_transaction: NativeHash64([75; 64]), ..origin(5) }, id, None, &before).is_err());
    check(&mut send, origin(5), id, None, &before).unwrap();
    assert!(check(&mut send, origin(7), id, None, &after).is_err());
    assert!(check(&mut send, origin(7), id, Some(CaseId(d(92))), &after).is_err());
    check(&mut send, origin(7), id, Some(case), &after).unwrap();
    send.finish().unwrap();
    let mut undo = Payments::open(&aux, &a, 65536, 65536, PaymentOrder::Reopen).unwrap();
    check(&mut undo, origin(7), id, Some(case), &after).unwrap();
    assert!(check(&mut undo, origin(7), id, Some(case), &after).is_err());
    check(&mut undo, origin(5), id, None, &before).unwrap();
    undo.finish().unwrap();
}

#[test]
fn retained_refund_has_one_literal_decision_and_cannot_hide_a_second_input_or_orphan_row() {
    let a = assignment();
    let mut aux = Aux::new();
    let first =
        AssignmentSettlementRow { leg: AssignmentSettlementLegV2::Refund, party: a.bundle.terms.payer, ..service(&a, 9, 0, 44) };
    let second = AssignmentSettlementRow { ordinal: 1, once: AcceptedMaterial { origin: first.origin, digest: d(64) }, ..first };
    let proof = first.receipt;
    let read = |rows, heap, work| {
        let mut p = Payments::open(rows, &a, heap, work, PaymentOrder::Reopen)?;
        let cost = (p.heap, p.work);
        assert!(check(&mut p, first.origin, a.id(), None, &[]).is_err());
        assert!(check(&mut p, first.origin, a.id(), None, &[proof, proof]).is_err());
        check(&mut p, first.origin, a.id(), None, &[proof])?;
        p.finish()?;
        Ok::<_, StoreError>(cost)
    };
    add_row(&mut aux, NativeRowBody::AssignmentSettlement(first));
    add_row(&mut aux, NativeRowBody::AssignmentSettlement(second));
    let (heap, work) = read(&aux, 65536, 65536).unwrap();
    assert!(matches!(read(&aux, heap - 1, work), Err(StoreError::LocalResourceUnavailable(_))));
    assert!(matches!(read(&aux, heap, work - 1), Err(StoreError::LocalResourceUnavailable(_))));
    assert_eq!(read(&aux, heap, work).unwrap(), (heap, work));
    assert!(Payments::open(&aux, &a, heap, work, PaymentOrder::Reopen).unwrap().finish().is_err());
    for wrong in [
        AssignmentSettlementRow { debit: bond(99), ..second },
        AssignmentSettlementRow { receipt: material(90), ..second },
        AssignmentSettlementRow { funding: AssignmentSettlementFundingV2::Prover(bond(9)), ..second },
        AssignmentSettlementRow { once: first.once, ..second },
    ] {
        add_row(&mut aux, NativeRowBody::AssignmentSettlement(wrong));
        assert!(read(&aux, 65536, 65536).is_err());
    }
}
