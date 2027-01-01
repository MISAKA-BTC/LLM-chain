//! Test the actual selected delta, including the prefix used by the
//! archive. These synthetic rows confer no right to bill either service.
use super::*;
use crate::palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2};
use misaka_palw_positive_contract::assignment::journal::{AssignmentMetadataPurposeV2, AssignmentMetadataReceiptV2};

fn append(delta: &mut PalwStateDeltaV2, a: &AssignmentRow, at: AcceptedOrigin) {
    let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = delta.entries.last().unwrap() else { panic!() };
    let Body::AssignmentJournalHead(head) = native(key, raw).unwrap() else { panic!() };
    let data = AssignmentMetadataReceiptV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        provider: principal(&a.worker_key),
        purpose: if at.carrier_transaction == head.origin.carrier_transaction {
            AssignmentMetadataPurposeV2::Admission
        } else {
            AssignmentMetadataPurposeV2::FixedMetadataRetention
        },
        bytes: 6,
        work: 100,
        fee: 5,
        schedule: Digest([5; 64]),
    };
    let frame = assignment_frame_v2(
        a.id(),
        head.next_ordinal,
        head.last_frame,
        AssignmentJournalEventKindV2::MetadataReceipt,
        at,
        &borsh::to_vec(&data).unwrap(),
        1024,
    )
    .unwrap();
    let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    let image = |last_event| Body::Assignment(AssignmentRow { last_event, ..a.clone() });
    delta.entries.extend([
        write(Some(image(head.origin)), image(at)),
        write(None, Body::AssignmentJournalFrame(frame)),
        write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(next)),
    ]);
}

#[test]
fn same_carrier_receipt_needs_the_open_in_the_same_delta_on_both_walks() {
    let (state, mut delta, a) = initial_delta();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let start = delta.entries.len();
    let open = apply_delta_v2(&state, &delta, &params).unwrap();
    append(&mut delta, &a, AcceptedOrigin { event_ordinal: 1, ..a.origin });
    // A pre-event reconstruction is legal before, never inside, the receipt.
    let before = apply_delta_prefix_v2(&state, &delta, start, &params).unwrap();
    assert_eq!(before.state_root(), open.state_root());
    for cut in start + 1..delta.entries.len() {
        assert!(apply_delta_prefix_v2(&state, &delta, cut, &params).is_err());
    }
    let next = apply_delta_v2(&state, &delta, &params).unwrap();
    let undone = revert_delta_v2(&next, &delta, &params).unwrap();
    assert_eq!(undone.state_root(), state.state_root());
    assert_eq!(apply_delta_v2(&undone, &delta, &params).unwrap().state_root(), next.state_root());
    let detached = &delta.entries[start..];
    assert!(check_selected_entries(&open, delta.point, detached).is_err());
    assert!(check_selected_entries(&next, delta.point, detached).is_err());
}

#[test]
fn independent_retention_event_must_have_its_own_block_and_both_clocks() {
    let (state, opening, a) = initial_delta();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let open = apply_delta_v2(&state, &opening, &params).unwrap();
    let at = AcceptedOrigin {
        accepting_block: NativeHash64([61; 64]),
        carrier_block: NativeHash64([62; 64]),
        carrier_transaction: NativeHash64([63; 64]),
        accepted_tx_ordinal: 1,
        event_ordinal: 1,
        accepted_daa: a.origin.accepted_daa + 1,
        accepted_blue_score: a.origin.accepted_blue_score + 1,
    };
    let mut delta = opening;
    let start = delta.entries.len();
    append(&mut delta, &a, at);
    let event = &delta.entries[start..];
    check_selected_entries(&open, point(at), event).unwrap();
    for wrong in [
        AcceptedOrigin { accepting_block: NativeHash64([66; 64]), ..at },
        AcceptedOrigin { accepted_daa: at.accepted_daa + 1, ..at },
        AcceptedOrigin { accepted_blue_score: at.accepted_blue_score + 1, ..at },
    ] {
        assert!(check_selected_entries(&open, point(wrong), event).is_err());
    }
}
