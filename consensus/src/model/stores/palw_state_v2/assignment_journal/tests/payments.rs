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
    let read = |rows: &Aux, heap, work| {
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
    with_retired_limits(a, 10, 500)
}

fn with_retired_limits(a: &AssignmentRow, bytes: u64, until: u64) -> (Aux, [Vec<u8>; 2]) {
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
            max_retained_bytes: if tag == 80 { bytes } else { 10 },
            admission_before_daa: 100,
            service_before_daa: 150,
            retention_until_daa: if tag == 80 { until } else { 500 },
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

fn invoice(
    a: &AssignmentRow,
    at: AcceptedOrigin,
    purpose: AssignmentMetadataPurposeV2,
    fee: u64,
) -> (AssignmentJournalFrameRow, AssignmentMetadataReceiptV2) {
    let r = AssignmentMetadataReceiptV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        purpose,
        provider: principal(&a.worker_key),
        bytes: 5,
        work: 10,
        fee,
        schedule: d(53),
    };
    let bytes = borsh::to_vec(&r).unwrap();
    (assignment_frame_v2(a.id(), 3, d(17), AssignmentJournalEventKindV2::MetadataReceipt, at, &bytes, 4096).unwrap(), r)
}

#[test]
fn retained_paid_writer_data_follows_open_and_the_retired_join_in_either_direction() {
    use AssignmentMetadataPurposeV2::*;
    let a = assignment();
    let (mut aux, _) = selected_provers(&a);
    let open = AssignmentSettlementRow { receipt: a.admission_material, ..service(&a, 7, 0, 51) };
    let join = AssignmentSettlementRow {
        receipt: AcceptedMaterial { origin: origin(2), digest: d(80) },
        funding: AssignmentSettlementFundingV2::Prover(bond(80)),
        amount: 2,
        debit: bond(42),
        ..service(&a, 8, 1, 52)
    };
    for s in [open, join] {
        add_row(&mut aux, NativeRowBody::AssignmentSettlement(s));
    }
    let data = |at, fee| invoice(&a, AcceptedOrigin { event_ordinal: 2, ..origin(at) }, Admission, fee);
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let read = |aux, heap, work| Payments::for_history(aux, &a, heap, work, order, 9, None);
        let mut p = read(&aux, 65536, 1 << 22).unwrap();
        let mut events = [data(1, 17), data(2, 2), data(4, 2)];
        if matches!(order, PaymentOrder::Reopen) {
            events.reverse();
        }
        for (f, r) in events {
            assert_eq!(p.check_metadata_payment(&f, &r).unwrap(), None);
        }
        p.finish_services().unwrap();
        let (heap, work) = (p.heap, p.work);
        assert!(read(&aux, heap - 1, work).is_err());
        assert!(read(&aux, heap, work - 1).is_err());
        // A signed r1 admission does not require a second event.
        read(&aux, heap, work).unwrap().finish_services().unwrap();
        let (f, r) = data(2, 2);
        assert!(p.check_metadata_payment(&f, &r).is_err());
        for (f, r) in [
            data(1, 2),
            data(2, 17),
            invoice(&a, AcceptedOrigin { event_ordinal: 2, carrier_block: NativeHash64([99; 64]), ..origin(2) }, Admission, 2),
            invoice(&a, origin(2), FixedMetadataRetention, 2),
        ] {
            assert!(read(&aux, heap, work).unwrap().check_metadata_payment(&f, &r).is_err());
        }
        let mut wrong = aux.clone();
        add_row(
            &mut wrong,
            NativeRowBody::AssignmentSettlement(AssignmentSettlementRow {
                funding: AssignmentSettlementFundingV2::Prover(bond(30)),
                ..join
            }),
        );
        assert!(read(&wrong, 65536, 1 << 22).is_err());
    }
}

#[test]
fn retired_storage_cannot_borrow_the_next_join_capacity_or_the_poster_clock() {
    let a = assignment();
    let prover = bond(80);
    let (frame, receipt) = invoice(&a, origin(5), AssignmentMetadataPurposeV2::FixedMetadataRetention, 3);
    let paid = AssignmentSettlementRow {
        funding: AssignmentSettlementFundingV2::Prover(prover),
        receipt: frame.payload,
        amount: receipt.fee,
        ..service(&a, 6, 0, 61)
    };
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let read = |bytes, until| -> StoreResult<Option<u64>> {
            let (mut aux, _) = with_retired_limits(&a, bytes, until);
            add_row(&mut aux, NativeRowBody::AssignmentSettlement(paid));
            let mut payments = Payments::for_history(&aux, &a, 65536, 1 << 22, order, 9, None)?;
            payments.check_metadata_payment(&frame, &receipt)
        };
        // The same invoice fits the current seat, but that seat did
        // not fund it. The earlier payer's own signed cap must suffice.
        assert_eq!(read(5, 155).unwrap(), Some(145));
        assert_eq!(read(5, 150).unwrap(), Some(140));
        assert!(read(4, 155).is_err());
    }
}

#[test]
fn retained_paid_storage_requires_one_exact_earlier_writer_payload_before_publication() {
    use AssignmentMetadataPurposeV2::*;
    let a = assignment();
    let (f, r) = invoice(&a, origin(5), FixedMetadataRetention, 17);
    let paid = AssignmentSettlementRow { receipt: f.payload, ..service(&a, 6, 0, 53) };
    let mut aux = Aux::new();
    add_row(&mut aux, NativeRowBody::AssignmentSettlement(paid));
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let read = |aux| Payments::for_history(aux, &a, 65536, 65536, order, 3, None);
        let mut p = read(&aux).unwrap();
        let debit = |p: &mut Payments<'_>| check(p, paid.origin, a.id(), None, &[paid.receipt]);
        if matches!(order, PaymentOrder::Reopen) {
            debit(&mut p).unwrap();
        }
        assert_eq!(p.check_metadata_payment(&f, &r).unwrap(), Some(490));
        if matches!(order, PaymentOrder::Export) {
            debit(&mut p).unwrap();
        }
        p.finish().unwrap();
        let mut missing = read(&aux).unwrap();
        debit(&mut missing).unwrap();
        assert!(missing.finish().is_err());
        let mut changed = aux.clone();
        let outsider = AssignmentSettlementRow { party: principal(&[9; PUBKEY_BYTES]), ..paid };
        let mut misdirected = Aux::new();
        add_row(&mut misdirected, NativeRowBody::AssignmentSettlement(outsider));
        assert!(read(&misdirected).unwrap().check_metadata_payment(&f, &r).is_err());
        let other = AssignmentSettlementRow { amount: 16, ..paid };
        add_row(&mut changed, NativeRowBody::AssignmentSettlement(other));
        assert!(read(&changed).unwrap().check_metadata_payment(&f, &r).is_err());
        let mut duplicate = aux.clone();
        add_row(&mut duplicate, NativeRowBody::AssignmentSettlement(AssignmentSettlementRow { ordinal: 1, ..paid }));
        assert!(read(&duplicate).is_err());
        let early = AssignmentSettlementRow { origin: origin(5), ..paid };
        let mut reversed = Aux::new();
        add_row(&mut reversed, NativeRowBody::AssignmentSettlement(early));
        assert!(read(&reversed).is_err());
        let mut swapped = Aux::new();
        let wrong = AssignmentSettlementRow { receipt: AcceptedMaterial { digest: d(60), ..f.payload }, ..paid };
        add_row(&mut swapped, NativeRowBody::AssignmentSettlement(wrong));
        assert!(read(&swapped).unwrap().check_metadata_payment(&f, &r).is_err());
    }
}

// Exercise the shared live/cold reader on real envelopes, including a
// retired prover. The original op12 bodies still match when only the
// selected amount changes. The writer event must catch that mismatch.
#[test]
fn live_and_cold_payment_walks_bind_retired_invoices_before_an_unused_return() {
    use AssignmentJournalEventKindV2 as Kind;
    let mut a = assignment();
    let id = a.id();
    let (mut aux, [first, second]) = selected_provers(&a);
    a.status = AssignmentStatusV2::ExpiredUnconsumed;
    let poster = AssignmentSettlementRow { receipt: a.admission_material, ..service(&a, 5, 0, 61) };
    let personal = AssignmentSettlementRow {
        receipt: AcceptedMaterial { origin: origin(2), digest: d(80) },
        funding: AssignmentSettlementFundingV2::Prover(bond(80)),
        amount: 2,
        debit: bond(42),
        ..service(&a, 6, 1, 62)
    };
    let writer = |s: AssignmentSettlementRow| {
        let at = AcceptedOrigin { event_ordinal: 1, ..s.receipt.origin };
        let (_, r) = invoice(&a, at, AssignmentMetadataPurposeV2::Admission, s.amount);
        record(id, at, Kind::MetadataReceipt, &borsh::to_vec(&r).unwrap())
    };
    let spend = |s: AssignmentSettlementRow| {
        let body = borsh::to_vec(&(2u16, 1u16, 12u8, id, None::<CaseId>, [s.receipt].as_slice())).unwrap();
        record(id, s.origin, Kind::Settlement, &body)
    };
    let at = AcceptedOrigin { accepted_daa: a.bundle.terms.result_before_daa, ..origin(7) };
    let close = record(id, at, Kind::Expire, &borsh::to_vec(&(2u16, 1u16, 11u8, id)).unwrap());
    let events = [writer(poster), first, writer(personal), second, spend(poster), spend(personal), close];
    let walk = |aux: &Aux, order| -> StoreResult<()> {
        let mut p = Payments::for_history(aux, &a, 65536, 1 << 22, order, events.len() as u64 + 1, None)?;
        let mut invoices = 0;
        for i in 0..events.len() {
            let n = match order {
                PaymentOrder::Export => i,
                PaymentOrder::Reopen => events.len() - 1 - i,
            };
            let view = AssignmentJournalRecordViewV2::decode(&events[n], 65536).unwrap();
            let (limit, data) = retained_event(&view, &mut p, aux, None)?;
            assert_eq!(limit, (n == 1 || n == 3).then_some(5));
            if let Some((boundary, r)) = data {
                assert_eq!(boundary.origin, view.header().origin);
                assert_eq!(r.fee, if n == 0 { poster.amount } else { personal.amount });
                invoices += 1;
            }
        }
        assert_eq!(invoices, 2);
        p.finish()
    };
    add_row(&mut aux, NativeRowBody::AssignmentSettlement(poster));
    let orphan = aux.clone();
    add_row(&mut aux, NativeRowBody::AssignmentSettlement(personal));
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        walk(&aux, order).unwrap();
        assert!(walk(&orphan, order).is_err());
        for bad in [
            AssignmentSettlementRow { amount: 1, ..personal },
            AssignmentSettlementRow { amount: 16, ..poster },
            AssignmentSettlementRow { ordinal: 2, origin: origin(8), ..personal },
        ] {
            let mut changed = aux.clone();
            add_row(&mut changed, NativeRowBody::AssignmentSettlement(bad));
            assert!(walk(&changed, order).is_err());
        }
    }
}

#[test]
fn historical_services_share_only_the_original_sources_fee_across_distinct_writer_positions() {
    use AssignmentMetadataPurposeV2::FixedMetadataRetention as Storage;
    let a = assignment();
    let (base, _) = selected_provers(&a);
    let (one, _) = invoice(&a, origin(5), Storage, 3);
    let (other, _) = invoice(&a, origin(6), Storage, 2);
    let retired = AssignmentSettlementFundingV2::Prover(bond(80));
    let admission = AssignmentSettlementRow {
        funding: retired,
        receipt: AcceptedMaterial { origin: origin(2), digest: d(80) },
        amount: 2,
        ..service(&a, 7, 0, 61)
    };
    let poster = AssignmentSettlementRow { receipt: a.admission_material, debit: bond(42), ..service(&a, 8, 1, 62) };
    let storage =
        AssignmentSettlementRow { funding: retired, receipt: one.payload, debit: bond(43), amount: 3, ..service(&a, 9, 2, 63) };
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let read = |first, last| -> StoreResult<()> {
            let mut aux = base.clone();
            for row in [last, first, poster] {
                add_row(&mut aux, NativeRowBody::AssignmentSettlement(row));
            }
            // This is the pre-callback check. No missing or changed
            // invoice can cause a false positive in the negative cases.
            Payments::for_history(&aux, &a, 65536, 1 << 22, order, 9, None)?;
            Ok(())
        };
        // J uses its entire fee of five. A retains three, which cannot
        // cover a sixth unit from J. A has its own ceiling of twenty.
        read(admission, storage).unwrap();
        assert!(read(AssignmentSettlementRow { amount: 3, ..admission }, storage).is_err());
        assert!(read(AssignmentSettlementRow { receipt: other.payload, ..admission }, storage).is_err());
        let over = AssignmentSettlementRow { funding: AssignmentSettlementFundingV2::Poster, amount: 4, ..storage };
        assert!(read(admission, over).is_err());
    }
}

#[test]
fn service_ordinals_follow_debits_across_sources_including_a_two_receipt_spend() {
    let a = assignment();
    let (base, _) = selected_provers(&a);
    // J's service is paid first despite A's earlier admission. Both
    // A services share the next debit, so must remain in source order
    // inside it even while reopening the archive in reverse.
    let j = AssignmentSettlementRow {
        funding: AssignmentSettlementFundingV2::Prover(bond(80)),
        receipt: AcceptedMaterial { origin: origin(2), digest: d(80) },
        amount: 2,
        ..service(&a, 6, 0, 61)
    };
    let (frame, data) = invoice(&a, origin(5), AssignmentMetadataPurposeV2::FixedMetadataRetention, 17);
    let first = AssignmentSettlementRow { debit: bond(42), amount: 3, receipt: a.admission_material, ..service(&a, 7, 1, 62) };
    let second = AssignmentSettlementRow { debit: bond(42), receipt: frame.payload, ..service(&a, 7, 2, 63) };
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        let walk = |lines: [AssignmentSettlementRow; 3]| -> StoreResult<()> {
            let mut aux = base.clone();
            for s in lines {
                add_row(&mut aux, NativeRowBody::AssignmentSettlement(s));
            }
            let mut p = Payments::for_history(&aux, &a, 65536, 1 << 22, order, 6, None)?;
            let poster = |p: &mut Payments<'_>| check(p, origin(7), a.id(), None, &[first.receipt, second.receipt]);
            if matches!(order, PaymentOrder::Reopen) {
                poster(&mut p)?;
            }
            check(&mut p, origin(6), a.id(), None, &[j.receipt])?;
            if matches!(order, PaymentOrder::Export) {
                poster(&mut p)?;
            }
            assert_eq!(p.check_metadata_payment(&frame, &data)?, Some(490));
            p.finish_services()?;
            p.finish_debits()
        };
        walk([second, first, j]).unwrap();
        for bad in [
            [j, AssignmentSettlementRow { ordinal: 2, ..first }, AssignmentSettlementRow { ordinal: 3, ..second }],
            [
                AssignmentSettlementRow { ordinal: 2, ..j },
                AssignmentSettlementRow { ordinal: 0, ..first },
                AssignmentSettlementRow { ordinal: 1, ..second },
            ],
            [AssignmentSettlementRow { once: AcceptedMaterial { digest: first.once.digest, ..j.once }, ..j }, first, second],
            [AssignmentSettlementRow { debit: first.debit, ..j }, first, second],
        ] {
            assert!(walk(bad).is_err());
        }
    }
}
