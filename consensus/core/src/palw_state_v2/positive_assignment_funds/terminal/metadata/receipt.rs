//! Reopen only native journal records. A typed receipt cannot supply the
//! worker, the billable content, a price, or the authority to admit a carrier.
use super::*;
use misaka_palw_positive_contract::assignment::{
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
    let (boundary, inner) = AssignmentControlBoundaryV2::checked_inner_v2(&record, max_payload).ok()?;
    // The journal decoder already checked the fixed schema and revision.
    let receipt = borsh::from_slice::<AssignmentMetadataReceiptV2>(inner).ok()?;
    Some((boundary, receipt))
}

impl Metadata<'_> {
    // Derive just the writer's fixed-width DATA. No frame digest, claimed
    // amount or final outcome enters the calculation. The native owner must
    // separately authenticate the admission or all final presentation parts.
    fn receipt_data(
        &self,
        assignment: AssignmentId,
        window: Window,
        purpose: AssignmentMetadataPurposeV2,
        work: u64,
    ) -> Option<AssignmentMetadataReceiptV2> {
        let (admission, retention) = self.priced(window)?;
        let (bytes, fee) = match purpose {
            AssignmentMetadataPurposeV2::Admission => (self.bytes, admission.amount),
            AssignmentMetadataPurposeV2::FixedMetadataRetention => (self.retained_bytes, retention),
        };
        let receipt = AssignmentMetadataReceiptV2 {
            version: misaka_palw_positive_contract::CONTRACT_VERSION,
            revision: misaka_palw_positive_contract::CONTRACT_REVISION,
            assignment,
            purpose,
            provider: self.provider,
            bytes,
            work,
            fee,
            schedule: self.signed_tariff,
        };
        receipt.check_shape(assignment).ok()?;
        Some(receipt)
    }
}

// Compare the entire writer image and the service it describes. An
// admission receipt is a second event of the original carrier, not
// a second payment right. Only retention uses the receipt as its proof.
pub(super) fn check(
    frame: &AssignmentJournalFrameRow,
    receipt: &AssignmentMetadataReceiptV2,
    entry: &Original<'_>,
    unit: &Unit,
    window: Window,
) -> Option<()> {
    let m = &entry.measured;
    if frame.header.kind != AssignmentJournalEventKindV2::MetadataReceipt
        || frame.header.origin != frame.payload.origin
        || unit.account != m.original
        || unit.party != m.provider
        || unit.recipient != m.recipient
        || unit.id != m.admission.digest
        || unit.amount != receipt.fee
    {
        return None;
    }
    let (purpose, work) = match unit.purpose {
        0 => {
            let recorded = entry.admission_receipt?;
            let at = recorded.accepted.origin;
            let admission = m.admission.origin;
            if unit.proof != m.admission
                || unit.position != m.admitted_position
                || recorded.position <= unit.position
                || recorded.position != frame.header.ordinal
                || recorded.accepted != frame.payload
                || at.event_ordinal <= admission.event_ordinal
                || (AcceptedOrigin { event_ordinal: admission.event_ordinal, ..at }) != admission
            {
                return None;
            }
            (AssignmentMetadataPurposeV2::Admission, recorded.work)
        }
        1 => {
            let confirmation = entry.confirmation.as_ref()?;
            let last = confirmation.parts.last()?;
            if unit.position != m.check_position
                || unit.position != frame.header.ordinal
                || unit.proof != frame.payload
                || m.final_check != ServiceEnd::Supplied(unit.proof)
                || last.accepted != unit.proof
                || last.source != unit.account
                || last.manifest != entry.manifest
            {
                return None;
            }
            (AssignmentMetadataPurposeV2::FixedMetadataRetention, confirmation.work)
        }
        _ => return None,
    };
    (m.receipt_data(frame.header.assignment, window, purpose, work)? == *receipt).then_some(())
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
    fn admission_is_priced_before_any_confirmation_and_cannot_spend_the_retention_budget() {
        use AssignmentMetadataPurposeV2::{Admission, FixedMetadataRetention};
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
        let mut m = Metadata {
            original: f.original_outpoint,
            provider: f.authorization.payer,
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
            final_check: ServiceEnd::Pending,
            check_position: 0,
        };
        let data = |m: &Metadata<'_>, work| m.receipt_data(f.assignment, w, Admission, work);
        let admission = data(&m, 11).unwrap();
        assert_eq!((admission.bytes, admission.fee, admission.work), (2, 48, 11));
        assert_eq!(data(&m, 12), Some(AssignmentMetadataReceiptV2 { work: 12, ..admission }));
        let retained = m.receipt_data(f.assignment, w, FixedMetadataRetention, 7).unwrap();
        assert_eq!((retained.bytes, retained.fee), (1, 60));
        // A priced payload alone cannot satisfy the presentation.
        assert!(m.earned(w).is_none());
        m.final_check = ServiceEnd::Unavailable;
        assert_eq!(data(&m, 11), Some(admission));
        assert!(m.earned(w).is_none());
        for bad in [0, u64::MAX] {
            assert!(data(&m, bad).is_none());
            assert!(data(&Metadata { replay: bad, ..m }, 11).is_none());
            assert!(data(&Metadata { writes: bad, ..m }, 11).is_none());
            assert!(data(&Metadata { signatures: bad, ..m }, 11).is_none());
        }
        assert!(data(&Metadata { fee_limit: 107, ..m }, 11).is_none());
        assert!(data(&Metadata { signed_tariff: Digest([3; 64]), ..m }, 11).is_none());
        m.original.transaction.0[0] ^= 1;
        assert!(data(&m, 11).is_none());
    }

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
        let boundary = AssignmentControlBoundaryV2 { origin: registered, ..boundary };
        let generated = entry.measured.receipt_data(f.assignment, w, AssignmentMetadataPurposeV2::Admission, 1).unwrap();
        let envelope =
            encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &borsh::to_vec(&generated).unwrap(), 4096).unwrap();
        let event = assignment_frame_v2(
            f.assignment,
            1,
            Digest([4; 64]),
            AssignmentJournalEventKindV2::MetadataReceipt,
            registered,
            &envelope,
            4096,
        )
        .unwrap();
        let raw = encode_assignment_journal_record_v2(event.header, &envelope, 4096).unwrap();
        assert_eq!(selected(&event, &raw, envelope.len() as u64), Some((boundary, registration)));
        assert!(check(&event, &registration, &entry, &admission, w).is_none());
        let paid_once = AdmissionReceipt { position: 1, accepted: event.payload, work: 1 };
        entry.admission_receipt = Some(paid_once);
        check(&event, &registration, &entry, &admission, w).unwrap();
        // Substituting both the invoice and the payment by the same amount
        // cannot override a single measured byte of the accepted contract.
        let altered = AssignmentMetadataReceiptV2 { fee: registration.fee + 1, ..registration };
        let forged = Unit { amount: altered.fee, ..admission };
        assert!(check(&event, &altered, &entry, &forged, w).is_none());
        let other_id = Unit { id: Digest([1; 64]), ..admission };
        assert!(check(&event, &registration, &entry, &other_id, w).is_none());
        let mut other = event;
        other.payload.origin.carrier_transaction.0[0] ^= 1;
        other.header.origin = other.payload.origin;
        entry.admission_receipt = Some(AdmissionReceipt { accepted: other.payload, ..paid_once });
        assert!(check(&other, &registration, &entry, &admission, w).is_none());
        entry.admission_receipt = Some(paid_once);
        check(&frame, &receipt, &entry, &checked, w).unwrap();
        for wrong in [
            AssignmentMetadataReceiptV2 { bytes: 2, ..receipt },
            AssignmentMetadataReceiptV2 { work: 5, ..receipt },
            AssignmentMetadataReceiptV2 { fee: 59, ..receipt },
            AssignmentMetadataReceiptV2 { purpose: AssignmentMetadataPurposeV2::Admission, ..receipt },
            AssignmentMetadataReceiptV2 { schedule: Digest([7; 64]), ..receipt },
        ] {
            assert!(check(&frame, &wrong, &entry, &checked, w).is_none());
        }
        let mut shifted = checked;
        shifted.position += 1;
        assert!(check(&frame, &receipt, &entry, &shifted, w).is_none());
        shifted = checked;
        shifted.account.index += 1;
        assert!(check(&frame, &receipt, &entry, &shifted, w).is_none());
        entry.measured.final_check = ServiceEnd::NotProvided(frame.payload);
        assert!(check(&frame, &receipt, &entry, &checked, w).is_none());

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
