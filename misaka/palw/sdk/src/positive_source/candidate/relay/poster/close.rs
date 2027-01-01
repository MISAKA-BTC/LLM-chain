//! Locate the actual unused close and the first cooperative return. A
//! retained refund row by itself does not establish its journal position.
use super::*;
use kaspa_consensus_core::palw_positive_rows_v2::assignment::assignment_frame_carrier_v2;
use misaka_palw_positive_contract::{
    assignment::{control_material::ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2, rows::AssignmentJournalHeadRow},
    rows::AcceptedMaterial,
};

/// The native writer hashes a PC2ACTRL envelope including the pre-event
/// root and delta offset. The transaction only supplies its inner body.
/// Never pretend a hash of that body alone authenticates the boundary.
pub(super) fn inner_extent(frame: &AssignmentJournalFrameRow, body: &[u8]) -> bool {
    body.len().checked_add(ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2) == Some(frame.header.payload_bytes as usize)
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::positive_source::candidate::relay) struct Evidence {
    pub(in crate::positive_source::candidate::relay) close: AssignmentJournalFrameRow,
    pub(super) payment: Option<AssignmentJournalFrameRow>,
}

// Both the payer and a joined observer must authenticate the actual
// Cancel/Expire, never a later settlement which cites the same digest.
pub(super) async fn reopen_control(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    close: &AssignmentJournalFrameRow,
    rooted: &kaspa_consensus_core::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
) -> io::Result<()> {
    let (a, f) = (&rooted.assignment, &rooted.funding);
    super::reopen(client, params, publication, close.header.origin, |tx| {
        tx.payload.strip_prefix(&[1, 0, 176]).is_some_and(|raw| {
            inner_extent(close, raw)
                && kaspa_consensus_core::palw_positive_assignment_funds_v2::authenticated_return_close_v2(
                    &close.header,
                    a,
                    raw,
                    &f.payer_key,
                )
        })
    })
    .await
}

pub(in crate::positive_source::candidate::relay) fn selected(
    view: &PalwStateCarriageVerifiedV1,
    head: &AssignmentJournalHeadRow,
    receipt: AcceptedMaterial,
    payment: Option<AcceptedOrigin>,
) -> io::Result<Evidence> {
    let rows = PositiveRowsV2::new(&view.state);
    let keys = view.state.kernel_route_state_v1().ok_or_else(unavailable)?.aux.len();
    if head.origin.accepted_daa > view.parent_daa {
        return Err(unavailable());
    }
    walk(head, keys, receipt, payment, |ordinal| {
        let key = NativeRowKey::AssignmentJournalFrame { assignment: head.assignment, ordinal };
        match rows.read(key).map_err(|_| unavailable())?.map(|v| v.body) {
            Some(NativeRowBody::AssignmentJournalFrame(frame)) => Ok(frame),
            _ => Err(unavailable()),
        }
    })
}

// Only traverse the suffix not covered by the pre-spend quote's validated
// Open/Join*/close prefix. Compare the exact pair across committed cuts.
fn walk(
    head: &AssignmentJournalHeadRow,
    keys: usize,
    receipt: AcceptedMaterial,
    payment: Option<AcceptedOrigin>,
    mut read: impl FnMut(u64) -> io::Result<AssignmentJournalFrameRow>,
) -> io::Result<Evidence> {
    use AssignmentJournalEventKindV2 as Kind;
    let max = u64::try_from(keys).map_err(|_| unavailable())?.min(u64::from(u32::MAX));
    if head.next_ordinal > max || receipt.origin.event_ordinal != 0 {
        return Err(unavailable());
    }
    let mut expected = head.last_frame;
    let mut following: Option<AssignmentJournalFrameRow> = None;
    for i in (1..head.next_ordinal).rev() {
        let frame = read(i)?;
        frame.validate_shape().map_err(|_| unavailable())?;
        let h = frame.header;
        if h.assignment != head.assignment
            || h.ordinal != i
            || h.id() != expected
            || h.origin.accepted_daa >= head.retention_until_daa
            || match following {
                None => h.origin != head.origin,
                Some(next) => assignment_frame_carrier_v2(&h, &next).is_err(),
            }
        {
            return Err(unavailable());
        }
        match h.kind {
            Kind::Cancel | Kind::Expire => {
                if frame.payload != receipt
                    || following.map(|v| v.header.origin) != payment
                    || following.is_some_and(|v| v.header.kind != Kind::Settlement || v.header.origin.event_ordinal != 0)
                {
                    return Err(unavailable());
                }
                return Ok(Evidence { close: frame, payment: following });
            }
            Kind::Settlement | Kind::MetadataReceipt if payment.is_some() => {}
            _ => return Err(unavailable()),
        }
        following = Some(frame);
        expected = h.previous;
    }
    Err(unavailable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use AssignmentJournalEventKindV2 as Kind;
    use misaka_palw_positive_contract::{
        assignment::{
            AssignmentId,
            control_material::{ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2, encode_assignment_control_v2},
            journal::assignment_frame_v2,
        },
        identity::Digest,
    };

    fn fixture(kind: Kind) -> [AssignmentJournalFrameRow; 3] {
        let id = AssignmentId(Digest([1; 64]));
        let mut previous = Digest([2; 64]);
        [1u8, 2, 3].map(|i| {
            let origin = AcceptedOrigin {
                carrier_block: NativeHash64([10 + i; 64]),
                accepting_block: NativeHash64([20 + i; 64]),
                carrier_transaction: NativeHash64([30 + i; 64]),
                accepted_tx_ordinal: 1,
                event_ordinal: 0,
                accepted_daa: i as u64,
                accepted_blue_score: i as u64,
            };
            let event = if i == 1 { kind } else { Kind::Settlement };
            let op = match event {
                Kind::Expire => 11,
                Kind::Cancel => 10,
                _ => 12,
            };
            let body = encode_assignment_control_v2(&[i; ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2], &[2, 0, 1, 0, op], 1024).unwrap();
            let frame = assignment_frame_v2(id, i as u64, previous, event, origin, &body, 1024).unwrap();
            previous = frame.header.id();
            frame
        })
    }

    fn head(last: AssignmentJournalFrameRow) -> AssignmentJournalHeadRow {
        AssignmentJournalHeadRow {
            assignment: last.header.assignment,
            next_ordinal: last.header.ordinal + 1,
            last_frame: last.header.id(),
            origin: last.header.origin,
            retention_until_daa: 10,
        }
    }

    #[test]
    fn original_poster_receipt_survives_a_later_debit_without_enabling_a_second_first_return() {
        for kind in [Kind::Expire, Kind::Cancel] {
            let frames = fixture(kind);
            let [close, payment, later] = frames;
            let check = |last, expected| walk(&head(last), 4, close.payload, expected, |i| Ok(frames[i as usize - 1]));
            assert_eq!(check(close, None).unwrap().close, close);
            assert!(check(payment, None).is_err());
            assert!(check(later, None).is_err());
            let selected = check(payment, Some(payment.header.origin)).unwrap();
            assert_eq!(selected, check(later, Some(payment.header.origin)).unwrap());
            assert!(check(later, Some(later.header.origin)).is_err());
            assert!(inner_extent(&close, &[0; 5]));
            assert!(!inner_extent(&close, &[0; 6]));
        }
    }

    #[test]
    fn later_storage_record_is_neither_the_original_close_nor_a_new_refund_authority() {
        use misaka_palw_positive_contract::{
            assignment::{
                control_material::encode_assignment_metadata_control_v2,
                journal::{AssignmentMetadataPurposeV2, AssignmentMetadataReceiptV2},
            },
            identity::PrincipalId,
        };
        let [close, payment, tail] = fixture(Kind::Expire);
        let data = AssignmentMetadataReceiptV2 {
            version: 2,
            revision: 1,
            assignment: close.header.assignment,
            purpose: AssignmentMetadataPurposeV2::FixedMetadataRetention,
            provider: PrincipalId(Digest([62; 64])),
            bytes: 1,
            work: 1,
            fee: 1,
            schedule: Digest([63; 64]),
        };
        let payload = encode_assignment_metadata_control_v2(&[9; ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2], &data, 1024).unwrap();
        let metadata =
            assignment_frame_v2(data.assignment, 3, payment.header.id(), Kind::MetadataReceipt, tail.header.origin, &payload, 1024)
                .unwrap();
        let frames = [close, payment, metadata];
        let check = |receipt, expected| walk(&head(metadata), 4, receipt, expected, |i| Ok(frames[i as usize - 1]));
        assert_eq!(check(close.payload, Some(payment.header.origin)).unwrap().close, close);
        assert!(check(close.payload, None).is_err());
        assert!(check(metadata.payload, None).is_err());
        assert!(check(close.payload, Some(metadata.header.origin)).is_err());

        // A secondary Admission is possible only after Open or Join.
        // Rebuild the tip so the carrier rule, not a stale hash, rejects it.
        let mut shared = metadata;
        shared.header.origin = AcceptedOrigin { event_ordinal: 1, ..payment.header.origin };
        shared.payload.origin = shared.header.origin;
        assert!(shared.header.is_receipt_of(payment.header.origin));
        let fork = [close, payment, shared];
        assert!(walk(&head(shared), 4, close.payload, Some(payment.header.origin), |i| Ok(fork[i as usize - 1])).is_err());
    }

    #[test]
    fn poster_history_refuses_incomplete_or_replaced_close_and_payment_frames() {
        let frames = fixture(Kind::Cancel);
        let [close, payment, later] = frames;
        let verify = |frames: &[AssignmentJournalFrameRow], receipt, limit| {
            walk(&head(later), limit, receipt, Some(payment.header.origin), |i| {
                frames.get(i as usize - 1).copied().ok_or_else(unavailable)
            })
        };
        verify(&frames, close.payload, 4).unwrap();
        assert!(verify(&frames, close.payload, 3).is_err());
        assert!(verify(&frames[..2], close.payload, 4).is_err());
        assert!(verify(&frames, payment.payload, 4).is_err());
        let mut changed = frames;
        changed[0].payload.digest = Digest([56; 64]);
        assert!(verify(&changed, close.payload, 4).is_err());
        changed = frames;
        changed[1].header.previous = Digest([57; 64]);
        assert!(verify(&changed, close.payload, 4).is_err());
        changed = frames;
        changed[0].header.kind = Kind::Expire;
        assert!(verify(&changed, close.payload, 4).is_err());
    }
}
