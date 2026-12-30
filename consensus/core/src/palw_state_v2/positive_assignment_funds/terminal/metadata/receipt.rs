//! Reopen only native journal records. A typed receipt cannot supply the
//! worker, the billable content, a price, or the authority to admit a carrier.
use super::*;
use misaka_palw_positive_contract::assignment::{
    control_material::AssignmentControlViewV2,
    journal::{
        ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalRecordViewV2, AssignmentMetadataPurposeV2, AssignmentMetadataReceiptV2,
    },
    rows::AssignmentJournalFrameRow,
};

fn selected(
    frame: &AssignmentJournalFrameRow,
    raw: &[u8],
    max_payload: u64,
) -> Option<(AssignmentControlBoundaryV2, AssignmentMetadataReceiptV2)> {
    let limit = max_payload.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?;
    let record = AssignmentJournalRecordViewV2::decode(raw, limit).ok()?;
    if frame.header.kind != AssignmentJournalEventKindV2::MetadataReceipt || record.frame() != *frame {
        return None;
    }
    // Do not route these bytes through the operation decoder. It rejects
    // this kind on purpose. Only the writer's typed, bounded DATA applies.
    let view = AssignmentControlViewV2::decode(record.payload(), max_payload).ok()?;
    let boundary = AssignmentControlBoundaryV2::decode(view.boundary()).ok()?;
    if boundary.assignment != frame.header.assignment || boundary.origin != frame.header.origin {
        return None;
    }
    // The journal decoder already checked the fixed schema and revision.
    let receipt = borsh::from_slice::<AssignmentMetadataReceiptV2>(view.inner()).ok()?;
    Some((boundary, receipt))
}

pub(super) fn admission(
    frame: &AssignmentJournalFrameRow,
    receipt: &AssignmentMetadataReceiptV2,
    entry: &Original<'_>,
    unit: &Unit,
) -> Option<()> {
    let measured = &entry.measured;
    let recorded = entry.admission_receipt?;
    let admission = measured.admission.origin;
    let at = recorded.accepted.origin;
    // Only a separately indexed event of the actual registration can
    // describe that registration. Do not accept another transaction's
    // reference or issue another entitlement from this receipt.
    (receipt.purpose == AssignmentMetadataPurposeV2::Admission
        && receipt.assignment == frame.header.assignment
        && receipt.provider == measured.provider
        && receipt.schedule == measured.signed_tariff
        && receipt.bytes == measured.bytes
        && receipt.work == recorded.work
        && receipt.fee == unit.amount
        && unit.purpose == 0
        && unit.account == measured.original
        && unit.party == receipt.provider
        && unit.recipient == measured.recipient
        && unit.proof == measured.admission
        && unit.position == measured.admitted_position
        && recorded.position > unit.position
        && recorded.position == frame.header.ordinal
        && recorded.accepted == frame.payload
        && at.event_ordinal > admission.event_ordinal
        && AcceptedOrigin { event_ordinal: admission.event_ordinal, ..at } == admission)
        .then_some(())
}

pub(super) fn retention(
    frame: &AssignmentJournalFrameRow,
    receipt: &AssignmentMetadataReceiptV2,
    entry: &Original<'_>,
    unit: &Unit,
) -> Option<()> {
    let measured = &entry.measured;
    let confirmation = entry.confirmation.as_ref()?;
    let last = confirmation.parts.last()?;
    // The check position is an Assignment ordinal, independent of how
    // many old controls, partial spends or other joins precede it.
    (receipt.purpose == AssignmentMetadataPurposeV2::FixedMetadataRetention
        && receipt.assignment == frame.header.assignment
        && receipt.provider == measured.provider
        && receipt.schedule == measured.signed_tariff
        && receipt.bytes == measured.retained_bytes
        && receipt.work == confirmation.work
        && receipt.fee == unit.amount
        && unit.purpose == 1
        && unit.account == measured.original
        && unit.party == receipt.provider
        && unit.recipient == measured.recipient
        && unit.id == measured.admission.digest
        && unit.position == measured.check_position
        && unit.position == frame.header.ordinal
        && unit.proof == frame.payload
        && measured.final_check == ServiceEnd::Supplied(unit.proof)
        && last.accepted == unit.proof
        && last.source == unit.account
        && last.manifest == entry.manifest)
        .then_some(())
}

// The selected row binds the envelope and the real pre-event head,
// including its previous frame. A receipt alone never authorizes a fee.
pub(super) fn retained(
    frame: &AssignmentJournalFrameRow,
    record: &NativeCommittedAssignmentRecordV2,
    max_payload: u64,
) -> Option<AssignmentMetadataReceiptV2> {
    let (boundary, receipt) = selected(frame, record.raw(), max_payload)?;
    let carrier = record.carriage();
    let before = carrier.prefix_state().ok()?;
    if boundary.origin != carrier.origin()
        || boundary.selected_parent.0 != carrier.selected_parent().as_bytes()
        || carrier.selected_parent() != before.last_point()?.block
        || boundary.pre_event_root.0 != before.state_root().as_bytes()
    {
        return None;
    }
    boundary.check_populated_data(carrier.transaction(), carrier.entries(), carrier.fee()).ok()?;
    let key = NativeRowKey::AssignmentJournalHead(boundary.assignment);
    let NativeRowBody::AssignmentJournalHead(head) = PositiveRowsV2::new(before).read(key).ok()??.body else {
        return None;
    };
    frame.append_to(Some(&head), head.retention_until_daa).ok()?;
    Some(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::{
        assignment::{control_material::encode_assignment_control_v2, journal::encode_assignment_journal_record_v2},
        identity::PUBKEY_BYTES,
        rows::NativeHash64,
    };

    #[test]
    fn retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units() {
        let (f, ..) = fixture(&[17; PUBKEY_BYTES]);
        let w = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        let fees = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 2,
            per_admission_byte: 3,
            per_retained_byte_daa: 4,
            per_replay_byte: 5,
            per_utxo_write: 6,
            capital_per_retained_byte: 7,
        };
        let mut anchor = f.funding_origin;
        anchor.accepting_block.0[0] ^= 1;
        anchor.accepted_daa = w.check_at;
        anchor.accepted_blue_score += 1;
        let origin = AcceptedOrigin { event_ordinal: 1, carrier_transaction: NativeHash64([9; 64]), ..anchor };
        let boundary = AssignmentControlBoundaryV2 {
            version: 2,
            revision: 1,
            assignment: f.assignment,
            origin,
            selected_parent: f.funding_origin.accepting_block,
            pre_event_root: Digest([1; 64]),
            before_delta_end: 3,
            populated_inputs: Digest([2; 64]),
            input_count: 1,
            fee: 1,
        };
        let receipt = AssignmentMetadataReceiptV2 {
            version: 2,
            revision: 1,
            assignment: f.assignment,
            purpose: AssignmentMetadataPurposeV2::FixedMetadataRetention,
            provider: f.authorization.payer,
            bytes: 1,
            work: 4,
            fee: 60,
            schedule: fees.id(),
        };
        let inner = borsh::to_vec(&receipt).unwrap();
        let envelope = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &inner, 4096).unwrap();
        let frame = assignment_frame_v2(
            f.assignment,
            3,
            Digest([3; 64]),
            AssignmentJournalEventKindV2::MetadataReceipt,
            origin,
            &envelope,
            4096,
        )
        .unwrap();
        let raw = encode_assignment_journal_record_v2(frame.header, &envelope, 4096).unwrap();
        assert_eq!(selected(&frame, &raw, envelope.len() as u64), Some((boundary, receipt)));
        assert!(selected(&frame, &raw, envelope.len() as u64 - 1).is_none());
        assert!(selected(&frame, &raw[..raw.len() - 1], 4096).is_none());
        let mut stale = frame;
        stale.header.previous.0[0] ^= 1;
        assert!(selected(&stale, &raw, 4096).is_none());
        let bare = assignment_frame_v2(f.assignment, 3, frame.header.previous, frame.header.kind, origin, &inner, 4096).unwrap();
        let bare_raw = encode_assignment_journal_record_v2(bare.header, &inner, 4096).unwrap();
        assert!(selected(&bare, &bare_raw, 4096).is_none());

        let part = Part {
            source: f.original_outpoint,
            manifest: Digest([8; 64]),
            anchor: anchor.accepting_block,
            index: 0,
            bytes: b"x",
            accepted: frame.payload,
        };
        let mut entry = Original {
            join: None,
            admission: b"xy",
            admission_receipt: None,
            items: &[b"x"],
            manifest: part.manifest,
            split: &[b"x"],
            measured: Metadata {
                original: f.original_outpoint,
                provider: receipt.provider,
                recipient: f.authorization.refund_payload,
                tariff: &fees,
                signed_tariff: fees.id(),
                admission: f.reservation,
                admitted_position: 0,
                signatures: 1,
                bytes: 2,
                retained_bytes: 1,
                replay: 3,
                writes: 4,
                fee_limit: 108,
                final_check: ServiceEnd::Supplied(frame.payload),
                check_position: 3,
            },
            confirmation: Some(Confirmation {
                before: f.funding_origin,
                first: anchor,
                parts: std::slice::from_ref(&part),
                max_parts: 1,
                work: 4,
            }),
        };
        let (admission, supplied) = entry.measured.earned(w).unwrap();
        let checked = supplied.unwrap();
        let registration = AssignmentMetadataReceiptV2 {
            purpose: AssignmentMetadataPurposeV2::Admission,
            fee: admission.amount,
            bytes: 2,
            work: 1,
            ..receipt
        };
        let registered = AcceptedOrigin { event_ordinal: 1, ..f.funding_origin };
        let event = assignment_frame_v2(
            f.assignment,
            1,
            Digest([4; 64]),
            AssignmentJournalEventKindV2::MetadataReceipt,
            registered,
            &borsh::to_vec(&registration).unwrap(),
            4096,
        )
        .unwrap();
        assert!(super::admission(&event, &registration, &entry, &admission).is_none());
        let paid_once = AdmissionReceipt { position: 1, accepted: event.payload, work: 1 };
        entry.admission_receipt = Some(paid_once);
        super::admission(&event, &registration, &entry, &admission).unwrap();
        let mut other = event;
        other.payload.origin.carrier_transaction.0[0] ^= 1;
        other.header.origin = other.payload.origin;
        entry.admission_receipt = Some(AdmissionReceipt { accepted: other.payload, ..paid_once });
        assert!(super::admission(&other, &registration, &entry, &admission).is_none());
        entry.admission_receipt = Some(paid_once);
        retention(&frame, &receipt, &entry, &checked).unwrap();
        for wrong in [
            AssignmentMetadataReceiptV2 { bytes: 2, ..receipt },
            AssignmentMetadataReceiptV2 { work: 5, ..receipt },
            AssignmentMetadataReceiptV2 { fee: 59, ..receipt },
            AssignmentMetadataReceiptV2 { purpose: AssignmentMetadataPurposeV2::Admission, ..receipt },
            AssignmentMetadataReceiptV2 { schedule: Digest([7; 64]), ..receipt },
        ] {
            assert!(retention(&frame, &wrong, &entry, &checked).is_none());
        }
        let mut shifted = checked;
        shifted.position += 1;
        assert!(retention(&frame, &receipt, &entry, &shifted).is_none());
        shifted = checked;
        shifted.account.index += 1;
        assert!(retention(&frame, &receipt, &entry, &shifted).is_none());
        entry.measured.final_check = ServiceEnd::NotProvided(frame.payload);
        assert!(retention(&frame, &receipt, &entry, &checked).is_none());

        let mut close = frame.payload;
        close.origin.accepting_block.0[0] ^= 2;
        close.origin.accepted_blue_score += 1;
        close.origin.accepted_daa = w.refund_at;
        let empty = BalanceLeg { initial: 0, paid: 0, burned: 0, refunded: 0, remaining: 0 };
        let fee = BalanceLeg { initial: 108, paid: 48, remaining: 60, ..empty };
        let units = [admission, checked];
        let account = Account {
            assignment: f.assignment,
            purpose: Purpose::PosterA,
            original: f.original_outpoint,
            current: f.original_outpoint,
            contract: f.authorization.quote,
            reservation: f.reservation,
            liability: f.liability,
            owner: f.authorization.payer,
            refund: f.authorization.refund_payload,
            initial: 108,
            legs: [empty, fee, empty, empty],
            service: &units,
            burn: [0; 4],
            outcome: Outcome::Failure,
            close,
        };
        assert_eq!(account.unpaid_service(), Some(60));
        assert!(account.distributions(&Issued::new()).is_none());
        let paid = Issued::from([(admission.purpose, admission.id.0)]);
        let payment = account.distributions(&paid).unwrap();
        assert_eq!(payment.outputs, vec![(checked.recipient, 60)]);
        assert_eq!(account.final_legs().unwrap()[1], BalanceLeg { initial: 108, paid: 108, ..empty });
    }
}
