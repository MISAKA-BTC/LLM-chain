use super::super::tests::event;
use super::*;
use misaka_palw_positive_contract::wire::EvidenceHeader;

fn insert(aux: &mut PositiveAuxRowsV2, body: NativeRowBody) {
    let row = NativeRowValue::new(body).unwrap();
    aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
}

type Opening = (PanelWitnessCommit, [u8; PUBKEY_BYTES], u64);

fn fixture() -> (Opening, AssignmentUseRow, CoverageRow, PacketReceiptRow, Vec<u8>) {
    let (_, _, _, _, opening, mut coverage) = crate::palw_positive_rows_v2::tests::signed_bundle();
    let w = opening.witness;
    let binding = AssignmentUseRow {
        assignment: AssignmentId(Digest([1; 64])),
        case: w.case,
        result: w.result,
        origin: event(1).origin,
        binding: event(1),
    };
    let h = EvidenceHeader {
        case: w.case,
        result: w.result,
        witness: w.id(),
        plan: w.plan,
        first_relation: 0,
        relation_count: 1,
        payload_bytes: 3,
    };
    let frame = EvidenceFrame::new(h, &[4, 5, 6], 2048).unwrap();
    let packet = PacketReceiptRow {
        witness: w.id(),
        first_relation: 0,
        frame: frame.id(),
        author: w.author,
        signed_bytes: frame.signed_wire_bytes(),
        origin: event(3).origin,
    };
    coverage.witness = w.id();
    coverage.case = w.case;
    coverage.result = w.result;
    coverage.plan = w.plan;
    coverage.frame_bytes = frame.wire_bytes();
    coverage.signatures = 1;
    coverage.next_relation = 1;
    coverage.mandatory_relations = 1;
    coverage.state = CoverageState::Matched;
    coverage.last_event = event(4).origin;
    let mut body = borsh::to_vec(&(2u16, 1u16, 2u8, frame.encode(2048).unwrap())).unwrap();
    use libcrux_ml_dsa::ml_dsa_87::portable;
    use misaka_palw_positive_contract::identity::EVIDENCE_SIGN_CONTEXT;
    let panel = portable::generate_key_pair([3; 32]);
    let signature = portable::sign(&panel.signing_key, &packet.frame.0.0, EVIDENCE_SIGN_CONTEXT, [4; 32]).unwrap();
    body.extend_from_slice(signature.as_ref());
    ((w, opening.panel_key, 70), binding, coverage, packet, body)
}

#[test]
fn retained_attempt_keeps_the_personal_frame_cutoff_without_shortening_court_finish() {
    let (mut opening, binding, mut coverage, packet, body) = fixture();
    let mut aux = PositiveAuxRowsV2::new();
    let mut work = u64::MAX;
    coverage.last_event.accepted_daa = 61;
    coverage.last_event.accepted_blue_score += 1;
    coverage.last_event.accepting_block.0[0] ^= 1;
    insert(&mut aux, NativeRowBody::Coverage(coverage));
    let mut packets = Packets::new(62);
    opening.2 = 60;
    assert!(packets.open(&aux, opening.clone(), event(2).origin, &mut work).is_err());
    opening.2 = 61;
    packets.open(&aux, opening, event(2).origin, &mut work).unwrap();
    let late =
        AcceptedOrigin { accepted_tx_ordinal: 3, carrier_transaction: packet.origin.carrier_transaction, ..coverage.last_event };
    insert(&mut aux, NativeRowBody::PacketReceipt(PacketReceiptRow { origin: late, ..packet }));
    assert!(packets.frame(&aux, late, &body, 2048, &mut work).is_err());
    insert(&mut aux, NativeRowBody::PacketReceipt(packet));
    packets.frame(&aux, packet.origin, &body, 2048, &mut work).unwrap();
    let finish = borsh::to_vec(&(2u16, 1u16, 5u8, binding.case, binding.result, coverage.witness)).unwrap();
    packets.terminal(&binding, coverage.last_event, &finish).unwrap();
}

#[test]
fn retained_packet_rechecks_the_opening_key_and_signature_even_without_a_receipt() {
    let (w, _, mut c, packet, body) = fixture();
    c.next_relation = 0;
    c.last_event = packet.origin;
    c.state = CoverageState::EndedUnverified;
    let mut aux = PositiveAuxRowsV2::new();
    insert(&mut aux, NativeRowBody::Coverage(c));
    let mut work = u64::MAX;
    let mut p = Packets::new(61);
    let mut swapped = w.clone();
    swapped.1[0] ^= 1;
    p.open(&aux, swapped, event(2).origin, &mut work).unwrap();
    assert!(p.frame(&aux, packet.origin, &body, 2048, &mut work).is_err());
    let mut fresh = Packets::new(61);
    fresh.open(&aux, w, event(2).origin, &mut work).unwrap();
    let mut changed = body.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(fresh.frame(&aux, packet.origin, &changed, 2048, &mut work).is_err());
    assert!(fresh.finish().is_err());
    fresh.frame(&aux, packet.origin, &body, 2048, &mut work).unwrap();
    fresh.finish().unwrap();
}

#[test]
fn retained_exact_frame_reopens_the_packet_before_finish_and_rejects_missing_or_changed_bytes() {
    let (w, b, c, packet, body) = fixture();
    let mut aux = PositiveAuxRowsV2::new();
    insert(&mut aux, NativeRowBody::Coverage(c));
    let end = borsh::to_vec(&(2u16, 1u16, 5u8, b.case, b.result, c.witness)).unwrap();
    let mut p = Packets::new(61);
    let mut work = u64::MAX;
    p.open(&aux, w.clone(), event(2).origin, &mut work).unwrap();
    assert!(p.terminal(&b, c.last_event, &end).is_err());
    assert!(p.frame(&aux, packet.origin, &body, 2048, &mut work).is_err());
    for bad in
        [PacketReceiptRow { origin: event(2).origin, ..packet }, PacketReceiptRow { signed_bytes: packet.signed_bytes + 1, ..packet }]
    {
        insert(&mut aux, NativeRowBody::PacketReceipt(bad));
        assert!(p.frame(&aux, packet.origin, &body, 2048, &mut work).is_err());
    }
    insert(&mut aux, NativeRowBody::PacketReceipt(packet));
    let mut other = body.clone();
    other[body.len() - SIGNATURE_BYTES - 1] ^= 1;
    assert!(p.frame(&aux, packet.origin, &other, 2048, &mut work).is_err());
    assert!(p.frame(&aux, packet.origin, &body, 2048, &mut 0).is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock));
    p.frame(&aux, packet.origin, &body, 2048, &mut work).unwrap();
    assert!(p.frame(&aux, packet.origin, &body, 2048, &mut work).is_err());
    assert!(p.finish().is_err());
    assert!(p.terminal(&b, event(5).origin, &end).is_err());
    p.terminal(&b, c.last_event, &end).unwrap();
    assert_eq!(p.projection(), (ClaimStatus::PositivePassed, WitnessStatus::Complete, Some(c.witness)));
    assert!(p.terminal(&b, c.last_event, &end).is_err());
    assert!(p.open(&aux, w.clone(), event(5).origin, &mut work).is_err());
    p.finish().unwrap();
}

#[test]
fn rejected_frame_keeps_its_charge_without_a_receipt_and_expiry_keeps_the_retired_origin() {
    let (w, b, mut c, packet, body) = fixture();
    let mut aux = PositiveAuxRowsV2::new();
    c.next_relation = 0;
    c.last_event = packet.origin;
    c.state = CoverageState::EndedUnverified;
    let expire = borsh::to_vec(&(2u16, 1u16, 6u8, b.case, b.result)).unwrap();
    let at = AcceptedOrigin { accepted_daa: 61, ..event(5).origin };
    let run = |rows: &PositiveAuxRowsV2, mut work: u64| -> io::Result<u64> {
        let mut p = Packets::new(61);
        p.open(rows, w.clone(), event(2).origin, &mut work)?;
        assert!(p.frame(rows, at, &body, 2048, &mut work).is_err());
        p.frame(rows, packet.origin, &body, 2048, &mut work)?;
        assert!(p.frame(rows, packet.origin, &body, 2048, &mut work).is_err());
        assert!(p.terminal(&b, event(5).origin, &expire).is_err());
        assert_eq!(p.projection(), (ClaimStatus::Pending, WitnessStatus::Rejected, None));
        p.terminal(&b, at, &expire)?;
        assert_eq!(p.projection(), (ClaimStatus::EndedUnverified, WitnessStatus::Rejected, None));
        p.finish()?;
        Ok(work)
    };
    insert(&mut aux, NativeRowBody::Coverage(CoverageRow { signatures: 2, ..c }));
    assert!(run(&aux, u64::MAX).is_err());
    insert(&mut aux, NativeRowBody::Coverage(c));
    let cost = u64::MAX - run(&aux, u64::MAX).unwrap();
    assert_eq!(run(&aux, cost).unwrap(), 0);
    assert_eq!(run(&aux, cost - 1).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    insert(&mut aux, NativeRowBody::PacketReceipt(packet));
    assert!(run(&aux, cost).is_err());
}

#[test]
fn only_a_real_expiry_changes_the_live_attempt_at_the_original_cutoff() {
    let (w, b, mut c, _, _) = fixture();
    let at = AcceptedOrigin { accepted_daa: 61, ..event(4).origin };
    let expiry = borsh::to_vec(&(2u16, 1u16, 6u8, b.case, b.result)).unwrap();
    let mut unopened = Packets::new(61);
    assert_eq!(unopened.projection(), (ClaimStatus::Pending, WitnessStatus::Building, None));
    unopened.terminal(&b, at, &expiry).unwrap();
    assert_eq!(unopened.projection(), (ClaimStatus::EndedUnverified, WitnessStatus::Building, None));
    let mut aux = PositiveAuxRowsV2::new();
    c.state = CoverageState::EndedUnverified;
    c.last_event = at;
    c.frame_bytes = 0;
    c.next_relation = 0;
    c.signatures = 0;
    insert(&mut aux, NativeRowBody::Coverage(c));
    let mut p = Packets::new(61);
    let mut work = u64::MAX;
    assert!(p.open(&aux, w.clone(), at, &mut work).is_err());
    p.open(&aux, w.clone(), event(2).origin, &mut work).unwrap();
    assert!(p.finish().is_err());
    let mut wrong = expiry.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert!(p.terminal(&b, at, &wrong).is_err());
    assert_eq!(p.projection(), (ClaimStatus::Pending, WitnessStatus::Checking, None));
    p.terminal(&b, at, &expiry).unwrap();
    assert_eq!(p.projection(), (ClaimStatus::EndedUnverified, WitnessStatus::Incomplete, None));
    assert!(p.terminal(&b, at, &expiry).is_err());
}
