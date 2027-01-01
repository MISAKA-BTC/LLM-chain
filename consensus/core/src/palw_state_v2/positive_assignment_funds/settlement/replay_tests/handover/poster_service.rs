//! Historical A debits only. The fixture starts from a recorded due and
//! exercises the settlement CAS, without admitting a new service or payment.
use super::*;

// Change the once subject along with the claim. A stale key or missing
// marker must not be the reason a substituted original is refused.
fn replay(prefix: &PositiveAuxRowsV2, mut payment: AssignmentSettlementRow, expected: bool) {
    let obligation = PalwSettlementObligationV1::assignment_service_v2(payment.assignment, payment.receipt.digest, payment.party);
    payment.once = AcceptedMaterial { origin: payment.origin, digest: Digest(obligation.id_v1()) };
    let marker = assignment_marker(obligation, payment.debit, payment.amount, payment.origin.accepted_daa);
    let bytes = borsh::to_vec(&marker).unwrap();
    marker_data(&payment.once.digest.0, &bytes, &payment).unwrap();
    let mut rows = prefix.clone();
    rows.insert((PALW_SETTLEMENT_ONCE_TABLE_V1, payment.once.digest.0.to_vec()), bytes);
    let value = NativeRowValue::new(Body::AssignmentSettlement(payment)).unwrap();
    let key = value.body.key().encode();
    let raw = value.encode().unwrap();
    let check = |aux: &PositiveAuxRowsV2| check_replay_tail(aux, KERNEL_AUX_TABLE, &key, None, Some(&raw));
    assert_eq!(check(&rows).is_ok(), expected, "attach {payment:?}");
    // The reverse CAS checks the same forward pair while both rows exist.
    insert(&mut rows, Body::AssignmentSettlement(payment));
    assert_eq!(check(&rows).is_ok(), expected, "detach {payment:?}");
}

fn charge(rows: &PositiveAuxRowsV2, a: &AssignmentRow) -> AssignmentSettlementRow {
    let key = NativeRowKey::AssignmentFunding(a.id()).encode();
    let Body::AssignmentFunding(f) = native(&key, &rows[&(KERNEL_AUX_TABLE, key.clone())]).unwrap() else { panic!() };
    let origin = AcceptedOrigin {
        accepted_tx_ordinal: a.origin.accepted_tx_ordinal + 2,
        carrier_transaction: NativeHash64([82; 64]),
        ..a.origin
    };
    AssignmentSettlementRow {
        assignment: a.id(),
        funding: AssignmentSettlementFundingV2::Poster,
        leg: AssignmentSettlementLegV2::ServiceFee,
        party: principal(&a.worker_key),
        ordinal: 0,
        debit: f.original_outpoint,
        origin,
        amount: f.earned_service_due,
        receipt: a.admission_material,
        once: AcceptedMaterial { origin, digest: Digest([0; 64]) },
        recipient: Digest(kaspa_hashes::blake2b_512_address_payload(&a.worker_key).as_bytes()),
    }
}

#[test]
fn poster_service_replay_binds_the_original_admission_worker_destination_and_spend_order() {
    let (rows, a, _, head) = open();
    let payment = charge(&rows, &a);
    replay(&rows, payment, true);
    replay(&rows, AssignmentSettlementRow { amount: payment.amount + 1, ..payment }, false);
    let mut missing = rows.clone();
    let first = NativeRowKey::AssignmentJournalFrame { assignment: a.id(), ordinal: 0 };
    missing.remove(&(KERNEL_AUX_TABLE, first.encode())).unwrap();
    replay(&missing, payment, false);
    let mut changed_worker = rows.clone();
    let worker = NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Worker, bond: a.bundle.terms.worker };
    edit(&mut changed_worker, worker, |body| {
        let Body::AssignmentRole(role) = body else { panic!() };
        role.admission.digest.0[0] ^= 1;
    });
    replay(&changed_worker, payment, false);
    let origin = payment.origin;
    let intermediate =
        AcceptedOrigin { accepted_tx_ordinal: origin.accepted_tx_ordinal - 1, carrier_transaction: NativeHash64([81; 64]), ..origin };
    assert_ne!(head.last_frame, a.admission_material.digest);
    for changed in [
        AssignmentSettlementRow { recipient: a.bundle.terms.refund_payload, ..payment },
        AssignmentSettlementRow { party: a.bundle.terms.payer, ..payment },
        AssignmentSettlementRow { debit: NativeOutpoint { index: 1, ..payment.debit }, ..payment },
        AssignmentSettlementRow { receipt: AcceptedMaterial { digest: head.last_frame, ..payment.receipt }, ..payment },
        AssignmentSettlementRow { receipt: AcceptedMaterial { origin: intermediate, ..payment.receipt }, ..payment },
        AssignmentSettlementRow { origin: AcceptedOrigin { event_ordinal: 1, ..a.origin }, ..payment },
        AssignmentSettlementRow { origin: AcceptedOrigin { accepted_tx_ordinal: 0, ..origin }, ..payment },
    ] {
        replay(&rows, changed, false);
    }
}

fn metadata(
    rows: &mut PositiveAuxRowsV2,
    a: &AssignmentRow,
    head: AssignmentJournalHeadRow,
    origin: AcceptedOrigin,
    payment: &AssignmentSettlementRow,
) -> AcceptedMaterial {
    use misaka_palw_positive_contract::assignment::{
        control_material::encode_assignment_metadata_control_v2,
        journal::{AssignmentMetadataPurposeV2, AssignmentMetadataReceiptV2},
    };
    let boundary = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        origin,
        selected_parent: NativeHash64([32; 64]),
        pre_event_root: Digest([33; 64]),
        before_delta_end: 8,
        populated_inputs: Digest([34; 64]),
        input_count: 1,
        fee: 1,
    };
    let receipt = AssignmentMetadataReceiptV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        purpose: if origin.carrier_transaction == head.origin.carrier_transaction {
            AssignmentMetadataPurposeV2::Admission
        } else {
            AssignmentMetadataPurposeV2::FixedMetadataRetention
        },
        provider: payment.party,
        bytes: 1,
        work: 1,
        fee: payment.amount,
        schedule: Digest([35; 64]),
    };
    let payload = encode_assignment_metadata_control_v2(&boundary.canonical_bytes().unwrap(), &receipt, 1024).unwrap();
    let frame = assignment_frame_v2(
        a.id(),
        head.next_ordinal,
        head.last_frame,
        AssignmentJournalEventKindV2::MetadataReceipt,
        origin,
        &payload,
        1024,
    )
    .unwrap();
    let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    insert(rows, Body::Assignment(AssignmentRow { last_event: origin, ..a.clone() }));
    insert(rows, Body::AssignmentJournalFrame(frame));
    insert(rows, Body::AssignmentJournalHead(next));
    frame.payload
}

#[test]
fn poster_retention_replay_requires_the_selected_payload_in_a_separate_prior_transaction() {
    let (mut rows, a, _, head) = open();
    let mut payment = charge(&rows, &a);
    let origin = AcceptedOrigin {
        accepting_block: NativeHash64([78; 64]),
        carrier_block: NativeHash64([79; 64]),
        carrier_transaction: NativeHash64([80; 64]),
        accepted_tx_ordinal: 1,
        event_ordinal: 1,
        accepted_blue_score: a.origin.accepted_blue_score + 1,
        accepted_daa: a.source_consent.budget.retention_until - 1,
    };
    payment.origin =
        AcceptedOrigin { accepted_tx_ordinal: 2, event_ordinal: 0, carrier_transaction: payment.origin.carrier_transaction, ..origin };
    payment.receipt = metadata(&mut rows, &a, head, origin, &payment);
    replay(&rows, payment, true);
    let wrong = AcceptedMaterial { digest: a.admission_material.digest, ..payment.receipt };
    replay(&rows, AssignmentSettlementRow { receipt: wrong, ..payment }, false);
    let nested = AcceptedOrigin { event_ordinal: 2, ..origin };
    replay(&rows, AssignmentSettlementRow { origin: nested, ..payment }, false);
    let premature = AcceptedOrigin { accepted_tx_ordinal: 0, ..payment.origin };
    replay(&rows, AssignmentSettlementRow { origin: premature, ..payment }, false);
}

#[test]
fn poster_retention_replay_cannot_charge_a_secondary_open_or_join_admission() {
    let (mut rows, a, prior, mut head) = open();
    for join in [false, true] {
        if join {
            for entry in handover(&a, &prior, head, 31) {
                let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(after) } = entry else { panic!() };
                assert_eq!(rows.insert((table, key), after), old);
            }
            let key = NativeRowKey::AssignmentJournalHead(a.id()).encode();
            let Body::AssignmentJournalHead(next) = native(&key, &rows[&(KERNEL_AUX_TABLE, key.clone())]).unwrap() else { panic!() };
            head = next;
        }
        let mut prefix = rows.clone();
        let mut payment = charge(&prefix, &a);
        let secondary = AcceptedOrigin { event_ordinal: 1, ..head.origin };
        payment.receipt = metadata(&mut prefix, &a, head, secondary, &payment);
        replay(&prefix, payment, false);
    }
}

// Only the shared worker prefix is under test here. A full J replay
// separately reopens the prover account, custody and its actual Join.
fn join_prefix(
    rows: &mut PositiveAuxRowsV2,
    template: AssignmentSettlementRow,
    prover: NativeOutpoint,
    receipt_at: AcceptedOrigin,
    at: AcceptedOrigin,
) -> AssignmentSettlementRow {
    let receipt = AcceptedMaterial { origin: receipt_at, digest: Digest([41; 64]) };
    let obligation = PalwSettlementObligationV1::assignment_service_v2(template.assignment, receipt.digest, template.party);
    let row = AssignmentSettlementRow {
        ordinal: 1,
        funding: AssignmentSettlementFundingV2::Prover(prover),
        origin: at,
        debit: NativeOutpoint { transaction: receipt_at.carrier_transaction, index: 0 },
        once: AcceptedMaterial { origin: at, digest: Digest(obligation.id_v1()) },
        amount: 1,
        receipt,
        ..template
    };
    insert(rows, Body::AssignmentSettlement(row));
    let marker = assignment_marker(obligation, row.debit, row.amount, at.accepted_daa);
    rows.insert((PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec()), borsh::to_vec(&marker).unwrap());
    row
}

// This is the writer's existing ordinal scan. Keep a J payment by
// the same worker in the middle, and reuse the original prefix on undo.
#[test]
fn poster_writer_counts_only_its_own_earned_units_before_and_during_a_spend() {
    let (mut rows, a, _, _) = open();
    let paid = charge(&rows, &a);
    let key = NativeRowKey::AssignmentFunding(a.id()).encode();
    let Body::AssignmentFunding(mut funds) = native(&key, &rows[&(KERNEL_AUX_TABLE, key.clone())]).unwrap() else { panic!() };
    let at = |n: u8| AcceptedOrigin { accepted_tx_ordinal: u32::from(n), carrier_transaction: NativeHash64([n; 64]), ..a.origin };
    let retention = AssignmentAuthorizedDueV2 {
        source_leg: 1,
        kind: paid.leg,
        party: paid.party,
        recipient: paid.recipient,
        amount: 3,
        receipt: AcceptedMaterial { origin: at(5), digest: Digest([6; 64]) },
    };
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&parent(PositiveAuxRowsV2::new()), &params, false, false, false, false, &extras);
    let check = |b: &mut TransitionBuilder<'_>, f: &AssignmentFundingRow, due: &AssignmentAuthorizedDueV2| {
        b.next_assignment_settlement_ordinal_v2(f, due, at(6))
    };
    let original = rows.clone();
    builder.state.kernel_route.as_mut().unwrap().aux = original.clone();
    assert_eq!(check(&mut builder, &funds, &retention).unwrap(), 0);
    let obligation = PalwSettlementObligationV1::assignment_service_v2(paid.assignment, paid.receipt.digest, paid.party);
    let first = AssignmentSettlementRow {
        amount: 2,
        once: AcceptedMaterial { origin: paid.origin, digest: Digest(obligation.id_v1()) },
        ..paid
    };
    let marker = assignment_marker(obligation, first.debit, first.amount, first.origin.accepted_daa);
    let once_key = (PALW_SETTLEMENT_ONCE_TABLE_V1, first.once.digest.0.to_vec());
    let once_value = borsh::to_vec(&marker).unwrap();
    insert(&mut rows, Body::AssignmentSettlement(first));
    let other = join_prefix(&mut rows, paid, a.bundle.terms.prover, at(2), at(4));
    builder.state.kernel_route.as_mut().unwrap().aux = rows;
    assert!(check(&mut builder, &funds, &retention).is_err());
    let fresh = funds.clone();
    funds.fee.paid = 2;
    funds.fee.remaining -= 2;
    funds.earned_service_due -= 2;
    funds.last_settlement = Some(AcceptedMaterial { origin: first.origin, digest: Digest([13; 64]) });
    funds.current_outpoint = Some(NativeOutpoint { transaction: first.origin.carrier_transaction, index: 1 });
    // Matching accounting totals do not establish a payment. Recover
    // only after the exact consumed input and original amount reappear.
    assert!(check(&mut builder, &funds, &retention).is_err());
    for wrong in [
        assignment_marker(obligation, funds.current_outpoint.unwrap(), first.amount, first.origin.accepted_daa),
        assignment_marker(obligation, first.debit, first.amount + 1, first.origin.accepted_daa),
    ] {
        builder.state.kernel_route.as_mut().unwrap().aux.insert(once_key.clone(), borsh::to_vec(&wrong).unwrap());
        assert!(check(&mut builder, &funds, &retention).is_err());
    }
    builder.state.kernel_route.as_mut().unwrap().aux.insert(once_key.clone(), once_value.clone());
    let other_key = (PALW_SETTLEMENT_ONCE_TABLE_V1, other.once.digest.0.to_vec());
    let saved = builder.state.kernel_route.as_mut().unwrap().aux.remove(&other_key).unwrap();
    assert!(check(&mut builder, &funds, &retention).is_err());
    builder.state.kernel_route.as_mut().unwrap().aux.insert(other_key, saved);
    assert_eq!(check(&mut builder, &funds, &retention).unwrap(), 2);
    let redirected = AssignmentAuthorizedDueV2 { recipient: Digest([76; 64]), ..retention.clone() };
    assert!(check(&mut builder, &funds, &redirected).is_err());
    let again = AssignmentAuthorizedDueV2 { receipt: first.receipt, ..retention.clone() };
    assert!(check(&mut builder, &funds, &again).is_err());
    let over = AssignmentAuthorizedDueV2 { amount: 4, ..retention.clone() };
    assert!(check(&mut builder, &funds, &over).is_err());
    let mut same = original.clone();
    same.insert(once_key, once_value);
    insert(
        &mut same,
        Body::AssignmentSettlement(AssignmentSettlementRow {
            origin: at(6),
            once: AcceptedMaterial { origin: at(6), ..first.once },
            ..first
        }),
    );
    builder.state.kernel_route.as_mut().unwrap().aux = same;
    assert_eq!(check(&mut builder, &fresh, &retention).unwrap(), 1);
    assert!(check(&mut builder, &fresh, &over).is_err());
    builder.state.kernel_route.as_mut().unwrap().aux = original;
    assert_eq!(check(&mut builder, &fresh, &retention).unwrap(), 0);
}

mod history;
