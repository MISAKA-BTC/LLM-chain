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
