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

fn record(id: AssignmentId, at: AcceptedOrigin, kind: AssignmentJournalEventKindV2, body: &[u8]) -> Vec<u8> {
    let boundary = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: id,
        origin: at,
        selected_parent: NativeHash64([88; 64]),
        pre_event_root: d(51),
        before_delta_end: 3,
        populated_inputs: d(52),
        input_count: if kind == AssignmentJournalEventKindV2::Settlement { 2 } else { 1 },
        fee: 1,
    };
    let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), body, 65536).unwrap();
    let frame = assignment_frame_v2(id, 1, d(17), kind, at, &payload, 65536).unwrap();
    encode_assignment_journal_record_v2(frame.header, &payload, 65536).unwrap()
}

fn replay(payments: &mut Payments<'_>, raw: &[u8]) -> StoreResult<()> {
    retained_control(&AssignmentJournalRecordViewV2::decode(raw, 65536).unwrap(), payments, |_| panic!("unexpected Join")).map(|_| ())
}

fn check(
    payments: &mut Payments<'_>,
    at: AcceptedOrigin,
    id: AssignmentId,
    case: Option<CaseId>,
    receipts: &[AcceptedMaterial],
) -> StoreResult<()> {
    let body = borsh::to_vec(&(2u16, 1u16, 12u8, id, case, receipts)).unwrap();
    replay(payments, &record(id, at, AssignmentJournalEventKindV2::Settlement, &body))
}

fn refund(a: &AssignmentRow, close: &[u8], at: AcceptedOrigin) -> AssignmentSettlementRow {
    AssignmentSettlementRow {
        leg: AssignmentSettlementLegV2::Refund,
        party: a.bundle.terms.payer,
        recipient: a.bundle.terms.refund_payload,
        receipt: AssignmentJournalRecordViewV2::decode(close, 65536).unwrap().frame().payload,
        origin: at,
        once: AcceptedMaterial { origin: at, digest: d(45) },
        ..service(a, 9, 0, 44)
    }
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
    send.finish_debits().unwrap();
    assert!(send.finish().is_err()); // receipts alone cannot establish Use
    let mut undo = Payments::open(&aux, &a, 65536, 65536, PaymentOrder::Reopen).unwrap();
    check(&mut undo, origin(7), id, Some(case), &after).unwrap();
    assert!(check(&mut undo, origin(7), id, Some(case), &after).is_err());
    check(&mut undo, origin(5), id, None, &before).unwrap();
    undo.finish_debits().unwrap();
    assert!(undo.finish().is_err());
}

#[test]
fn retained_refund_has_one_literal_decision_and_cannot_hide_a_second_input_or_orphan_row() {
    use misaka_palw_positive_contract::assignment::role_actions::AssignmentCancellationV2;
    let mut a = assignment();
    a.status = AssignmentStatusV2::Cancelled;
    let mut aux = Aux::new();
    let cancellation = AssignmentCancellationV2 {
        assignment: a.id(),
        original_bundle: a.bundle.id(),
        cancellation_policy: a.bundle.cancellation_policy,
        cancel_before_daa: a.bundle.terms.result_before_daa - 10,
    };
    let mut literal = borsh::to_vec(&(2u16, 1u16, 10u8, cancellation)).unwrap();
    // Framing only. Live execution separately authenticates both signatures.
    literal.resize(literal.len() + 2 * SIGNATURE_BYTES, 1);
    let close = record(a.id(), origin(3), AssignmentJournalEventKindV2::Cancel, &literal);
    let first = refund(&a, &close, origin(9));
    let second = AssignmentSettlementRow { ordinal: 1, once: AcceptedMaterial { origin: first.origin, digest: d(64) }, ..first };
    let proof = first.receipt;
    let read = |rows, heap, work| {
        let mut p = Payments::open(rows, &a, heap, work, PaymentOrder::Reopen)?;
        let cost = (p.heap, p.work);
        assert!(check(&mut p, first.origin, a.id(), None, &[]).is_err());
        assert!(check(&mut p, first.origin, a.id(), None, &[proof, proof]).is_err());
        check(&mut p, first.origin, a.id(), None, &[proof])?;
        replay(&mut p, &close)?;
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
        AssignmentSettlementRow { recipient: d(77), ..second },
        AssignmentSettlementRow { receipt: material(90), ..second },
        AssignmentSettlementRow { funding: AssignmentSettlementFundingV2::Prover(bond(9)), ..second },
        AssignmentSettlementRow { once: first.once, ..second },
    ] {
        add_row(&mut aux, NativeRowBody::AssignmentSettlement(wrong));
        assert!(read(&aux, 65536, 65536).is_err());
    }
}

#[test]
fn unused_refund_requires_the_selected_earlier_close_in_both_directions() {
    let mut a = assignment();
    let id = a.id();
    let at = |n| AcceptedOrigin { accepted_daa: a.bundle.terms.result_before_daa, ..origin(n) };
    let literal = borsh::to_vec(&(2u16, 1u16, 11u8, id)).unwrap();
    let close = record(id, at(4), AssignmentJournalEventKindV2::Expire, &literal);
    let paid = refund(&a, &close, at(5));
    let mut aux = Aux::new();
    add_row(&mut aux, NativeRowBody::AssignmentSettlement(paid));
    assert!(Payments::open(&aux, &a, 65536, 65536, PaymentOrder::Export).is_err());
    a.status = AssignmentStatusV2::ExpiredUnconsumed;
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let run = |line: AssignmentSettlementRow| {
            let mut rows = Aux::new();
            add_row(&mut rows, NativeRowBody::AssignmentSettlement(line));
            let mut p = Payments::open(&rows, &a, 65536, 65536, order)?;
            if matches!(order, PaymentOrder::Export) {
                replay(&mut p, &close)?;
            }
            check(&mut p, line.origin, id, None, &[line.receipt])?;
            if matches!(order, PaymentOrder::Reopen) {
                replay(&mut p, &close)?;
            }
            assert!(replay(&mut p, &close).is_err());
            p.finish()
        };
        run(paid).unwrap();
        for wrong in [
            refund(&a, &close, at(3)),
            refund(&a, &close, AcceptedOrigin { carrier_transaction: at(4).carrier_transaction, ..at(5) }),
            AssignmentSettlementRow { receipt: AcceptedMaterial { digest: d(88), ..paid.receipt }, ..paid },
            AssignmentSettlementRow { receipt: AcceptedMaterial { origin: at(2), ..paid.receipt }, ..paid },
            AssignmentSettlementRow { party: principal(&a.worker_key), ..paid },
            AssignmentSettlementRow { leg: AssignmentSettlementLegV2::WorkerPayment, ..paid },
        ] {
            assert!(run(wrong).is_err());
        }
    }
}

#[test]
fn worker_and_failed_case_refunds_need_a_decision_between_binding_and_debit() {
    let mut a = assignment();
    let id = a.id();
    let case = CaseId(d(90));
    let result = ResultId(d(91));
    a.status = AssignmentStatusV2::Consumed { case, result };
    for leg in [AssignmentSettlementLegV2::WorkerPayment, AssignmentSettlementLegV2::Refund] {
        for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
            let run = |decision| {
                let mut rows = Aux::new();
                add_row(
                    &mut rows,
                    NativeRowBody::AssignmentUse(AssignmentUseRow {
                        assignment: id,
                        case,
                        result,
                        origin: origin(4),
                        binding: AcceptedMaterial { origin: origin(4), digest: d(9) },
                    }),
                );
                let mut line = service(&a, 6, 0, 50);
                line.leg = leg;
                line.receipt.origin = origin(decision);
                if leg == AssignmentSettlementLegV2::Refund {
                    line.party = a.bundle.terms.payer;
                    line.recipient = a.bundle.terms.refund_payload;
                }
                add_row(&mut rows, NativeRowBody::AssignmentSettlement(line));
                let mut p = Payments::open(&rows, &a, 65536, 65536, order)?;
                check(&mut p, line.origin, id, Some(case), &[line.receipt])?;
                p.finish_debits()
            };
            run(5).unwrap();
            for wrong in [3, 4, 6, 7] {
                assert!(run(wrong).is_err());
            }
        }
    }
}

#[test]
fn no_payment_can_substitute_for_bind_or_reopen_a_closed_join_slot() {
    let mut a = assignment();
    let id = a.id();
    let mut aux = Aux::new();
    let case = CaseId(d(90));
    let result = ResultId(d(91));
    a.status = AssignmentStatusV2::Consumed { case, result };
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        assert!(Payments::open(&aux, &a, 65536, 65536, order).is_err());
    }
    add_row(
        &mut aux,
        NativeRowBody::AssignmentUse(AssignmentUseRow {
            assignment: id,
            case,
            result,
            origin: origin(4),
            binding: AcceptedMaterial { origin: origin(4), digest: d(31) },
        }),
    );
    let before = a.bundle.terms.result_before_daa;
    let expired = record(
        id,
        AcceptedOrigin { accepted_daa: before, ..origin(7) },
        AssignmentJournalEventKindV2::Expire,
        &borsh::to_vec(&(2u16, 1u16, 11u8, id)).unwrap(),
    );
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        a.status = AssignmentStatusV2::Consumed { case, result };
        let p = Payments::open(&aux, &a, 65536, 65536, order).unwrap();
        assert!(p.finish().is_err());
        a.status = AssignmentStatusV2::ExpiredUnconsumed;
        assert!(Payments::open(&aux, &a, 65536, 65536, order).is_err());
        let empty = Aux::new();
        let mut p = Payments::open(&empty, &a, 65536, 65536, order).unwrap();
        assert_eq!(p.check_join().is_ok(), matches!(order, PaymentOrder::Export));
        replay(&mut p, &expired).unwrap();
        assert_eq!(p.check_join().is_ok(), matches!(order, PaymentOrder::Reopen));
        p.finish().unwrap();
    }
}

// No Case or payment is needed to retain a personal lock. The native
// signature verifier owns authentication; this fixture compares originals.
fn selected_provers(a: &AssignmentRow) -> (Aux, [Vec<u8>; 2]) {
    use misaka_palw_positive_contract::assignment::role_actions::AssignmentProverJoinV2;
    let mut aux = Aux::new();
    let assignment = a.id();
    let initial = AssignmentRoleRow {
        assignment,
        role: AssignmentRoleV2::Prover,
        bond: a.bundle.terms.prover,
        key: [7; PUBKEY_BYTES],
        signature: [8; SIGNATURE_BYTES],
        bundle: a.bundle.id(),
        authorization: AssignmentRoleAuthorizationV2::Initial,
        admission: a.admission_material,
        funding: None,
        lease: a.reservation,
        origin: a.origin,
        retired: true,
    };
    add_row(&mut aux, NativeRowBody::AssignmentRole(initial));
    // Reverse bond order, intervening writer slots and equal clocks.
    let controls = [80u8, 30].map(|tag| {
        let key = [tag; PUBKEY_BYTES];
        let signature = [tag; SIGNATURE_BYTES];
        let at = origin(if tag == 80 { 2 } else { 4 });
        let admission = AcceptedMaterial { origin: at, digest: d(tag) };
        let prover = bond(tag);
        let consent = AssignmentProverJoinV2 {
            version: 2,
            revision: 1,
            assignment,
            original_bundle: a.bundle.id(),
            case: None,
            prover,
            payer: principal(&key),
            funding_output_index: 0,
            max_fee: 5,
            max_capital: 10,
            max_locked: 20,
            max_attempts: 1,
            max_build_work: 10,
            max_submitted_bytes: 10,
            max_retained_bytes: 10,
            admission_before_daa: 100,
            service_before_daa: 150,
            retention_until_daa: 500,
            cancellation_policy: a.bundle.cancellation_policy,
        };
        let leg = |n| BalanceLeg { initial: n, remaining: n, paid: 0, refunded: 0, burned: 0 };
        let coin = NativeOutpoint { transaction: at.carrier_transaction, index: 0 };
        let role = AssignmentRoleRow {
            assignment,
            role: AssignmentRoleV2::Prover,
            bond: prover,
            key,
            signature,
            bundle: a.bundle.id(),
            authorization: AssignmentRoleAuthorizationV2::Joined(consent),
            admission,
            funding: Some(AcceptedMaterial { origin: at, digest: consent.id() }),
            lease: admission,
            origin: at,
            retired: tag == 80,
        };
        let funding = AssignmentProverFundingRow {
            assignment,
            consent,
            payer_key: key,
            payer_signature: signature,
            funding_origin: at,
            original_outpoint: coin,
            current_outpoint: Some(coin),
            initial_locked: 20,
            fee: leg(5),
            capital: leg(10),
            surplus: leg(5),
            earned_service_due: 2,
            liability_floor: 10,
            reservation: admission,
            liability: admission,
            last_settlement: None,
        };
        add_row(&mut aux, NativeRowBody::AssignmentRole(role));
        add_row(&mut aux, NativeRowBody::AssignmentProverFunding(funding));
        let body = borsh::to_vec(&(2u16, 1u16, 13u8, consent, signature)).unwrap();
        record(assignment, at, AssignmentJournalEventKindV2::JoinProver, &body)
    });
    (aux, controls)
}

#[test]
fn archived_joins_reopen_every_unpaid_role_and_lease_in_both_directions() {
    let a = assignment();
    let (aux, controls) = selected_provers(&a);
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let walk = |aux: &Aux, indices: &[usize], frames, work| -> StoreResult<u64> {
            let mut p = Payments::for_history(aux, &a, 65536, work, order, frames, None)?;
            for i in indices {
                let view = AssignmentJournalRecordViewV2::decode(&controls[*i], 65536).unwrap();
                let fee = retained_control(&view, &mut p, |key| {
                    let k = key.encode();
                    decode(&k, aux.get(&(KERNEL_AUX_TABLE, k.clone()))?).ok()
                })?;
                assert_eq!(fee, Some(5));
            }
            let charged = p.work;
            p.finish()?;
            Ok(charged)
        };
        let mut indices = [0, 1];
        if matches!(order, PaymentOrder::Reopen) {
            indices.reverse();
        }
        let cost = walk(&aux, &indices, 5, 1 << 22).unwrap();
        assert_eq!(walk(&aux, &indices, 5, cost).unwrap(), cost);
        assert!(walk(&aux, &indices, 5, cost - 1).is_err());
        assert!(walk(&aux, &indices, 2, cost).is_err());
        assert!(walk(&aux, &indices[..1], 5, cost).is_err());
        assert!(walk(&aux, &[indices[0]; 2], 5, cost).is_err());
        assert!(walk(&aux, &[indices[1], indices[0]], 5, cost).is_err());
        for bond in [a.bundle.terms.prover, bond(80), bond(30)] {
            let key = NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Prover, bond }.encode();
            let mut detached = aux.clone();
            let raw = detached.remove(&(KERNEL_AUX_TABLE, key.clone())).unwrap();
            assert!(walk(&detached, &indices, 5, cost).is_err());
            let NativeRowBody::AssignmentRole(mut r) = decode(&key, &raw).unwrap() else { panic!() };
            r.retired = !r.retired;
            add_row(&mut detached, NativeRowBody::AssignmentRole(r.clone()));
            assert!(walk(&detached, &indices, 5, cost).is_err());
            r.retired = !r.retired;
            r.lease.digest = d(123);
            add_row(&mut detached, NativeRowBody::AssignmentRole(r));
            assert!(walk(&detached, &indices, 5, cost).is_err());
        }
    }
}
