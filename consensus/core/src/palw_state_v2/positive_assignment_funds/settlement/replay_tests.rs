//! r1 cooperative refund. Use the actual kernel CAS and its reverse;
//! fixture data is not a substitute for script or Open verification.
use super::*;
use crate::{
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_positive_assignment_funds_v2::{qualify_unconsumed_assignment_refund_v2, tentative_tests::journal_fixture},
    palw_state_v2::apply_delta_entry,
    tx::UtxoEntry,
};
use misaka_palw_positive_contract::{
    assignment::{
        control_material::encode_assignment_control_v2,
        rows::{AssignmentJournalHeadRow, AssignmentStatusV2},
    },
    rows::NativeHash64,
};

fn write(old: Option<NativeRowBody>, new: NativeRowBody) -> PalwDeltaEntryV2 {
    let encode = |body| NativeRowValue::new(body).unwrap().encode().unwrap();
    let key = new.key().encode();
    PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: old.map(encode), new: Some(encode(new)) }
}

#[test]
fn interleaved_poster_history_requires_the_exact_written_reserves_and_tranches() {
    let (_, mut initial, tx, _) = journal_fixture();
    initial.earned_service_due = 0;
    let event = AcceptedMaterial {
        origin: AcceptedOrigin {
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_tx_ordinal: initial.funding_origin.accepted_tx_ordinal + 1,
            ..initial.funding_origin
        },
        digest: Digest([42; 64]),
    };
    let mut paid = initial.clone();
    paid.last_settlement = Some(event);
    paid.current_outpoint = Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: 1 });
    paid.worker.paid = paid.worker.initial;
    paid.worker.remaining = 0;
    paid.worker_reserve = 0;
    paid.validate_shape().unwrap();
    let matches = AssignmentFundingProjectionV2::matches_poster_history_v2;
    let last = Some((event, AssignmentFundingProjectionV2::from(&paid)));
    assert!(matches(&paid, &initial, None));
    assert!(matches(&paid, &paid, last));
    assert!(!matches(&paid, &initial, last));
    assert!(!matches(&paid, &paid, None));
    let mut reduced = initial.clone();
    reduced.liability_floor -= 1;
    assert!(!matches(&paid, &reduced, None));
    // A J payment can intervene. Neither the same event nor the same
    // remaining coin proves the allocation or the signed funding source.
    let mut shifted = paid.clone();
    shifted.worker.paid -= 1;
    shifted.worker.refunded += 1;
    shifted.validate_shape().unwrap();
    assert_eq!(shifted.remaining().unwrap(), paid.remaining().unwrap());
    assert!(!matches(&paid, &shifted, last));
    let mut stale = paid.clone();
    stale.earned_service_due += 1;
    assert!(!matches(&paid, &stale, last));
    let mut foreign = paid.clone();
    foreign.payer_signature[0] ^= 1;
    assert!(!matches(&paid, &foreign, last));
}

#[test]
fn retained_poster_history_tracks_real_spends_in_order_even_at_equal_daa() {
    let (_, mut initial, ..) = journal_fixture();
    initial.earned_service_due = 0;
    let image = |step: u32, tx: u8, paid: u64| {
        let mut f = initial.clone();
        let transaction = NativeHash64([tx; 64]);
        let origin = AcceptedOrigin {
            accepted_tx_ordinal: f.funding_origin.accepted_tx_ordinal + step,
            carrier_transaction: transaction,
            ..f.funding_origin
        };
        f.last_settlement = Some(AcceptedMaterial { origin, digest: Digest([tx; 64]) });
        f.current_outpoint = Some(NativeOutpoint { transaction, index: 1 });
        f.fee.remaining -= paid;
        f.fee.paid = paid;
        f.validate_shape().unwrap();
        f
    };
    let first = image(1, 45, 2);
    let second = image(3, 46, 3);
    let check = AssignmentFundingProjectionV2::retained_poster_history_v2;
    assert!(check(&initial, &initial));
    assert!(check(&initial, &first));
    assert!(check(&first, &first));
    assert!(check(&first, &second));
    assert!(!check(&second, &first));
    assert!(!check(&initial, &image(0, 47, 2)));
    assert!(!check(&first, &image(1, 47, 3)));
    assert!(!check(&first, &image(3, 45, 3)));
    assert!(!check(&first, &image(3, 47, 2)));
    let mut changed = second.clone();
    changed.last_settlement.as_mut().unwrap().origin.event_ordinal = 1;
    assert!(!check(&first, &changed));
    let mut relabeled = second.clone();
    relabeled.fee.paid = 1;
    relabeled.fee.refunded = 2;
    relabeled.validate_shape().unwrap();
    assert!(!check(&first, &relabeled));
    let mut foreign = second.clone();
    foreign.payer_signature[2] ^= 1;
    assert!(!check(&first, &foreign));
}

#[test]
fn worker_payment_and_failed_refund_preserve_their_distinct_r1_reserves() {
    use misaka_palw_positive_contract::identity::{CaseId, ResultId};
    let (_, before, tx, _) = journal_fixture();
    let used = AssignmentStatusV2::Consumed { case: CaseId(Digest([3; 64])), result: ResultId(Digest([4; 64])) };
    let mut paid = before.clone();
    let transaction = NativeHash64(tx.id().as_bytes());
    paid.last_settlement = Some(AcceptedMaterial {
        origin: AcceptedOrigin {
            carrier_transaction: transaction,
            accepted_tx_ordinal: before.funding_origin.accepted_tx_ordinal + 1,
            ..before.funding_origin
        },
        digest: Digest([6; 64]),
    });
    paid.current_outpoint = Some(NativeOutpoint { transaction, index: 1 });
    paid.worker.remaining = 0;
    paid.worker.paid = paid.worker.initial;
    paid.worker_reserve = 0;
    paid.earned_service_due = paid.fee.remaining;
    paid.validate_shape().unwrap();
    check_worker_reserves(used, &before, &paid).unwrap();
    assert!(check_worker_reserves(AssignmentStatusV2::Open, &before, &paid).is_err());
    let mut returned = paid.clone();
    returned.worker.paid = 0;
    returned.worker.refunded = returned.worker.initial;
    returned.surplus.remaining = 0;
    returned.surplus.refunded = returned.surplus.initial;
    returned.earned_service_due = before.earned_service_due;
    returned.validate_shape().unwrap();
    check_worker_reserves(used, &before, &returned).unwrap();
    // Both substitutions conserve all money and pass the general lower
    // bounds. Neither is the projection of this particular r1 decision.
    paid.earned_service_due = before.earned_service_due;
    returned.earned_service_due = returned.fee.remaining;
    for wrong in [paid, returned] {
        wrong.validate_shape().unwrap();
        assert!(poster_progress(&before, &wrong));
        assert!(check_worker_reserves(used, &before, &wrong).is_err());
    }
}

#[test]
fn later_poster_debit_preserves_every_earned_and_returned_tranche() {
    let (_, mut old, ..) = journal_fixture();
    old.surplus.refunded = 5;
    old.surplus.remaining -= 5;
    let mut next = old.clone();
    next.fee.paid += 1;
    next.fee.remaining -= 1;
    next.earned_service_due -= 1;
    assert!(poster_progress(&old, &next));
    assert!(!poster_progress(&next, &next));
    assert!(!poster_progress(&next, &old));
    let mut changed = next.clone();
    changed.surplus.refunded -= 1;
    changed.surplus.burned += 1;
    assert!(!poster_progress(&old, &changed));
    changed = next.clone();
    changed.earned_service_due -= 1;
    assert!(!poster_progress(&old, &changed));
    changed = next.clone();
    changed.reservation.digest.0[0] ^= 1;
    assert!(!poster_progress(&old, &changed));
    changed = next.clone();
    changed.worker.remaining = u64::MAX;
    assert!(!poster_progress(&old, &changed));

    let mut closed = next.clone();
    closed.current_outpoint = None;
    closed.fee.paid += closed.earned_service_due;
    closed.fee.remaining -= closed.earned_service_due;
    closed.worker_reserve = 0;
    closed.earned_service_due = 0;
    closed.liability_floor = 0;
    for leg in [&mut closed.worker, &mut closed.fee, &mut closed.capital, &mut closed.surplus] {
        leg.refunded += leg.remaining;
        leg.remaining = 0;
    }
    assert!(poster_progress(&next, &closed));
    closed.fee.paid -= 1;
    closed.fee.refunded += 1;
    assert!(!poster_progress(&next, &closed));
}

#[test]
fn fee_suffix_and_successor_cannot_reuse_either_end_of_a_rotated_cursor() {
    let (_, mut f, mut tx, _) = journal_fixture();
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(PalwKernelRouteStateV1::new(
        palw_kernel_route_policy_v1(Hash64::from_u64_word(7), Hash64::from_u64_word(8)),
        None,
        misaka_palw_kernel::rows::LedgerScalarsV1::default(),
    ));
    let original = f.original_outpoint;
    let mut receipt = f.reservation;
    receipt.origin.carrier_transaction = NativeHash64([87; 64]);
    receipt.origin.accepted_tx_ordinal += 1;
    let current = NativeOutpoint { transaction: receipt.origin.carrier_transaction, index: 1 };
    f.current_outpoint = Some(current);
    f.last_settlement = Some(receipt);
    f.fee.remaining -= f.earned_service_due;
    f.fee.paid += f.earned_service_due;
    f.earned_service_due = 0;
    apply_delta_entry(&mut state, &write(None, NativeRowBody::AssignmentFunding(f)), false).unwrap();
    tx.inputs[0].previous_outpoint = native_assignment_outpoint_v2(current);
    tx.finalize();
    state.check_assignment_debit_points_v2(&tx, None).unwrap();
    let external = tx.inputs[1].previous_outpoint;
    let (_, _, _, case, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
    let other = case.current_outpoint.unwrap();
    apply_delta_entry(&mut state, &write(None, NativeRowBody::Funding(case)), false).unwrap();
    state.check_assignment_registration_input_v2(external).unwrap();
    state.require_free_positive_points_v2([external].into_iter()).unwrap();
    for locked in [original, current, other] {
        assert!(state.require_free_positive_points_v2([external, native_assignment_outpoint_v2(locked)].into_iter()).is_err());
        assert!(state.check_assignment_registration_input_v2(native_assignment_outpoint_v2(locked)).is_err());
        assert!(state.check_assignment_debit_points_v2(&tx, Some(locked)).is_err());
        let mut extra = tx.inputs[1].clone();
        extra.previous_outpoint = native_assignment_outpoint_v2(locked);
        tx.inputs.push(extra);
        tx.finalize();
        assert!(state.check_assignment_debit_points_v2(&tx, None).is_err());
        tx.inputs.pop();
        assert_eq!(tx.inputs[1].previous_outpoint, external);
    }
}

#[test]
fn expired_poster_refund_replays_both_legs_and_the_same_selected_cursor() {
    let (mut a, mut f, mut tx, limits) = journal_fixture();
    // This prefix has no service receipt. The generic fixture also
    // models earned service, which this r1 first return must reject.
    let with_service = f.clone();
    f.earned_service_due = 0;
    let mut parent = PalwChainStateV2::genesis();
    parent.kernel_route = Some(PalwKernelRouteStateV1::new(
        palw_kernel_route_policy_v1(Hash64::from_u64_word(7), Hash64::from_u64_word(8)),
        None,
        misaka_palw_kernel::rows::LedgerScalarsV1::default(),
    ));
    let block = Hash64::from_u64_word(20);
    let now = a.bundle.terms.result_before_daa;
    let close = AcceptedOrigin {
        accepting_block: NativeHash64(block.as_bytes()),
        carrier_block: NativeHash64([23; 64]),
        carrier_transaction: NativeHash64([24; 64]),
        accepted_tx_ordinal: 1,
        accepted_daa: now,
        accepted_blue_score: 20,
        event_ordinal: 0,
    };
    let body = |operation| borsh::to_vec(&PositiveAssignmentNativeBodyV2 { version: 2, revision: 1, operation }).unwrap();
    let expire = body(PositiveAssignmentNativeOperationV2::ExpireAssignment { assignment: a.id() });
    use misaka_palw_positive_contract::assignment::open_material::{AssignmentOpenLimitsV2, encode_assignment_open_v2};
    let raw =
        encode_assignment_open_v2(&[1; 17], &[2, 0, 1, 0, 8, 7], [&[7; 32], &[8; 15]], AssignmentOpenLimitsV2::within_payload(1024))
            .unwrap();
    let first = assignment_frame_v2(a.id(), 0, Digest([0; 64]), AssignmentJournalEventKindV2::Open, a.origin, &raw, 1024).unwrap();
    let initial = first.append_to(None, a.bundle.terms.reserve_until_daa).unwrap();
    for row in [
        NativeRowBody::Assignment(a.clone()),
        NativeRowBody::AssignmentFunding(f.clone()),
        NativeRowBody::AssignmentJournalFrame(first),
        NativeRowBody::AssignmentJournalHead(initial),
    ] {
        apply_delta_entry(&mut parent, &write(None, row), false).unwrap();
    }
    let opened = parent.clone();
    let closing = AssignmentControlBoundaryV2::from_actual_data_v2(
        a.id(),
        close,
        Hash64::from_u64_word(16),
        opened.state_root(),
        0,
        &[UtxoEntry::new(10, tx.outputs[1].script_public_key.clone(), 10, false)],
        10,
    )
    .unwrap();
    let literal = encode_assignment_control_v2(&closing.canonical_bytes().unwrap(), &expire, 1024).unwrap();
    let end = assignment_frame_v2(a.id(), 1, initial.last_frame, AssignmentJournalEventKindV2::Expire, close, &literal, 1024).unwrap();
    let head = end.append_to(Some(&initial), initial.retention_until_daa).unwrap();
    let old = a.clone();
    a.status = AssignmentStatusV2::ExpiredUnconsumed;
    a.last_event = close;
    use crate::palw_positive_assignment_funds_v2::authenticated_return_close_v2;
    assert!(authenticated_return_close_v2(&end.header, &a, &expire, &f.payer_key));
    assert!(!authenticated_return_close_v2(&end.header, &a, &literal, &f.payer_key));
    let mut changed = expire.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(!authenticated_return_close_v2(&end.header, &a, &changed, &f.payer_key));
    let mut early = end.header;
    early.origin.accepted_daa -= 1;
    assert!(!authenticated_return_close_v2(&early, &a, &expire, &f.payer_key));
    let expiry = PalwStateDeltaV2 {
        point: PalwBlockContextV2 { block, daa_score: now, blue_score: close.accepted_blue_score, subsidy: 0 },
        entries: vec![
            write(Some(NativeRowBody::Assignment(old)), NativeRowBody::Assignment(a.clone())),
            write(None, NativeRowBody::AssignmentJournalFrame(end)),
            write(Some(NativeRowBody::AssignmentJournalHead(initial)), NativeRowBody::AssignmentJournalHead(head)),
        ],
    };
    for entry in &expiry.entries {
        apply_delta_entry(&mut parent, entry, false).unwrap();
    }
    let check_close =
        |tip: &PalwChainStateV2, d: &PalwStateDeltaV2| closing.check_archived_assignment_close_v2((&opened, tip), d, end);
    check_close(&parent, &expiry).unwrap();
    assert!(check_close(&opened, &expiry).is_err());
    let mut displaced = expiry.clone();
    displaced.entries.insert(1, PalwDeltaEntryV2::KernelRouteRow { table: 1, key: vec![1], old: None, new: Some(vec![2]) });
    assert!(check_delta(&displaced).is_err());
    assert!(check_close(&parent, &displaced).is_err());

    let quote = |state: &PalwChainStateV2, daa| crate::palw_state_v2::unused_assignment_refund_quote_v2(state, f.assignment, daa);
    // The clock alone cannot produce a receipt. A retained close is
    // useful for quoting only within the original partial payment window.
    assert!(quote(&opened, now).is_err());
    assert!(quote(&parent, now - 1).is_err());
    assert!(quote(&parent, head.retention_until_daa).is_err());
    let replace_poster = |state: &PalwChainStateV2, funding: &AssignmentFundingRow| {
        let mut changed = state.clone();
        let row = NativeRowValue::new(NativeRowBody::AssignmentFunding(funding.clone())).unwrap();
        changed
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((KERNEL_AUX_TABLE, NativeRowKey::AssignmentFunding(f.assignment).encode()), row.encode().unwrap());
        changed
    };
    let changed = replace_poster(&parent, &with_service);
    assert!(quote(&changed, now).is_err());
    assert!(check_close(&changed, &expiry).is_err());
    let quoted = quote(&parent, now).unwrap();
    assert_eq!(quote(&parent, head.retention_until_daa - 1).unwrap(), quoted);
    assert_eq!((quoted.status, quoted.receipt), (AssignmentStatusV2::ExpiredUnconsumed, end.payload));
    assert_eq!(quoted.debit, native_assignment_outpoint_v2(f.original_outpoint));
    assert_eq!(quoted.recipient.as_bytes(), f.authorization.refund_payload.0);
    assert_eq!((quoted.worker, quoted.surplus, quoted.returned, quoted.continued), (100, 25, 125, 50));
    for key in [first, end].map(|frame| NativeRowBody::AssignmentJournalFrame(frame).key().encode()) {
        let mut torn = parent.clone();
        torn.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, key)).unwrap();
        assert!(quote(&torn, now).is_err());
    }

    // The two eligible legs share one output. Fee and capital stay locked.
    tx.payload.truncate(3);
    tx.payload.extend_from_slice(&body(PositiveAssignmentNativeOperationV2::SettleAssignment {
        assignment: a.id(),
        case: None,
        receipts: vec![end.payload],
    }));
    let payer = tx.outputs[1].script_public_key.clone();
    tx.outputs[0] = crate::tx::TransactionOutput::new(125, payer.clone());
    tx.outputs[1].value = 50;
    tx.finalize();
    let populated = [UtxoEntry::new(175, payer.clone(), 10, false), UtxoEntry::new(10, payer, 10, false)];
    // An unsigned cooperative draft must name the one actual close.
    // The empty Full relay and a receipt with even one changed byte
    // are not interchangeable with it, even with identical outputs.
    assert_eq!(quoted.partial_payload().unwrap(), tx.payload);
    let successor = quoted.check_draft(&parent, now, &tx, &populated, 10).unwrap();
    assert_eq!(native_assignment_outpoint_v2(successor), crate::tx::TransactionOutpoint::new(tx.id(), 1));
    assert!(quoted.check_draft(&parent, now, &tx, &populated, 9).is_err());
    let mut stale = tx.clone();
    *stale.payload.last_mut().unwrap() ^= 1;
    stale.finalize();
    assert!(quoted.check_draft(&parent, now, &stale, &populated, 10).is_err());
    stale.payload = crate::palw_positive_relay_signature_v2::assignment_relay_payload_v2(a.id()).to_vec();
    stale.finalize();
    assert!(quoted.check_draft(&parent, now, &stale, &populated, 10).is_err());
    let mut changed = tx.clone();
    changed.outputs.push(crate::tx::TransactionOutput::new(7, populated[1].script_public_key.clone()));
    changed.finalize();
    assert_ne!(quoted.check_draft(&parent, now, &changed, &populated, 3).unwrap(), successor);
    changed.outputs[2].script_public_key = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&[8; 64]);
    changed.finalize();
    assert!(quoted.check_draft(&parent, now, &changed, &populated, 3).is_err());
    let event = AcceptedOrigin { accepted_tx_ordinal: 2, carrier_transaction: NativeHash64(tx.id().as_bytes()), ..close };
    let selected = Hash64::from_u64_word(16);
    let carrier = Hash64::from_bytes(event.carrier_block.0);
    let cap = limits.max_frame_bytes;
    let plan = qualify_unconsumed_assignment_refund_v2(f.clone(), end.payload, &tx, &[175, 10], now, cap, limits.max_history_frames)
        .unwrap()
        .with_accepted_utxo_v2(selected, carrier, 2, &tx, &populated, 10)
        .unwrap();
    let boundary =
        AssignmentControlBoundaryV2::from_actual_data_v2(a.id(), event, selected, parent.state_root(), 0, &populated, 10).unwrap();
    let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &tx.payload[3..], cap).unwrap();
    let frame = assignment_frame_v2(
        a.id(),
        head.next_ordinal,
        head.last_frame,
        AssignmentJournalEventKindV2::Settlement,
        event,
        &payload,
        cap,
    )
    .unwrap();
    let after = plan.accepted_funding_row_v2(&frame, &payload).unwrap();
    let mut entries = Vec::new();
    for (ordinal, due) in plan.authorization.dues.iter().enumerate() {
        let once = due.obligation(&f).unwrap();
        let marker = assignment_marker(once, f.original_outpoint, due.amount, now);
        entries.push(PalwDeltaEntryV2::KernelRouteRow {
            table: PALW_SETTLEMENT_ONCE_TABLE_V1,
            key: once.id_v1().to_vec(),
            old: None,
            new: Some(borsh::to_vec(&marker).unwrap()),
        });
        entries.push(write(
            None,
            NativeRowBody::AssignmentSettlement(AssignmentSettlementRow {
                assignment: a.id(),
                funding: AssignmentSettlementFundingV2::Poster,
                leg: due.kind,
                party: due.party,
                ordinal: ordinal as u64,
                debit: f.original_outpoint,
                recipient: due.recipient,
                amount: due.amount,
                receipt: due.receipt,
                once: AcceptedMaterial { origin: event, digest: Digest(once.id_v1()) },
                origin: event,
            }),
        ));
    }
    assert_eq!((plan.returned_now, plan.continued_now), (quoted.returned, quoted.continued));
    for entry in &entries {
        // A torn once marker OR payment row alone must suppress a
        // second quote, even while the funding row still appears intact.
        let mut torn = parent.clone();
        apply_delta_entry(&mut torn, entry, false).unwrap();
        assert!(quote(&torn, now).is_err());
    }
    let mut updated = a.clone();
    updated.last_event = event;
    let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    entries.extend([
        write(Some(NativeRowBody::AssignmentFunding(f.clone())), NativeRowBody::AssignmentFunding(after.clone())),
        write(Some(NativeRowBody::Assignment(a)), NativeRowBody::Assignment(updated)),
        write(None, NativeRowBody::AssignmentJournalFrame(frame)),
        write(Some(NativeRowBody::AssignmentJournalHead(head)), NativeRowBody::AssignmentJournalHead(next)),
    ]);
    check_plan(&entries, &plan, &after, event).unwrap();
    let delta = PalwStateDeltaV2 {
        point: PalwBlockContextV2 { block, daa_score: now, blue_score: event.accepted_blue_score, subsidy: 0 },
        entries,
    };
    check_delta(&delta).unwrap();
    // The historical prefix may stop before the refund, or after the
    // complete native event. A marker, tranche or frame alone is not one.
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_settlement_once_from(Some(0));
    let prefix = |n| crate::palw_state_v2::apply_delta_prefix_v2(&parent, &delta, n, &params);
    assert_eq!(prefix(0).unwrap().state_root(), parent.state_root());
    for n in 1..delta.entries.len() {
        assert!(prefix(n).is_err(), "interior payment prefix {n}");
    }
    let confirmed = prefix(delta.entries.len()).unwrap();
    check_close(&confirmed, &expiry).unwrap();
    let rolled_back = crate::palw_state_v2::revert_delta_v2(&parent, &expiry, &params).unwrap();
    assert_eq!(rolled_back.state_root(), opened.state_root());
    let closed_again = crate::palw_state_v2::apply_delta_v2(&rolled_back, &expiry, &params).unwrap();
    assert_eq!(closed_again.state_root(), parent.state_root());
    let replayed = crate::palw_state_v2::apply_delta_v2(&parent, &delta, &params).unwrap();
    assert_eq!(confirmed.state_root(), replayed.state_root());
    let reverted = crate::palw_state_v2::revert_delta_v2(&replayed, &delta, &params).unwrap();
    assert_eq!(reverted.state_root(), parent.state_root());
    let check = |prefix: &PalwChainStateV2, d: &PalwStateDeltaV2, b: AssignmentControlBoundaryV2| {
        b.check_archived_assignment_debit_v2((prefix, &confirmed), d, (frame, None), &tx, &populated, None)
    };
    let before = crate::palw_positive_rows_v2::PositiveRowsV2::new(&parent).assignment(quoted.assignment).unwrap();
    let posted = |state: &PalwChainStateV2, tx: &crate::tx::Transaction, fee| quoted.posted_return(state, &before, tx, &populated, fee);
    assert_eq!(posted(&confirmed, &tx, 10).unwrap(), event);
    assert_eq!(posted(&replayed, &tx, 10).unwrap(), event);
    assert!(posted(&reverted, &tx, 10).is_err());
    assert!(posted(&confirmed, &tx, 9).is_err());
    assert!(posted(&confirmed, &changed, 3).is_err());
    for entry in &delta.entries[..4] {
        let mut torn = confirmed.clone();
        apply_delta_entry(&mut torn, entry, true).unwrap();
        assert!(posted(&torn, &tx, 10).is_err());
    }
    assert!(quote(&confirmed, now).is_err());
    assert!(quoted.check_draft(&confirmed, now, &tx, &populated, 10).is_err());
    assert_eq!(quoted.check_draft(&reverted, now, &tx, &populated, 10).unwrap(), successor);
    assert!(quote(&replayed, now).is_err());
    assert_eq!(quote(&reverted, now).unwrap(), quoted);
    assert!(quote(&rolled_back, now).is_err());
    assert_eq!(quote(&closed_again, now).unwrap(), quoted);
    check(&reverted, &delta, boundary).unwrap();
    let projected =
        boundary.archived_assignment_projection_v2((&reverted, &replayed), &delta, (frame, None), &tx, &populated, None).unwrap();
    assert_eq!(projected, Some(plan.new));
    assert!(AssignmentFundingProjectionV2::matches_poster_history_v2(&after, &after, Some((frame.payload, projected.unwrap()))));
    boundary.check_archived_poster_debit_v2((&parent, &confirmed), &delta, frame, &tx, &populated, None).unwrap();
    // Recommitting a different coin creation point into the populated
    // boundary cannot make it agree with the original selected funding.
    let mut shifted = populated.clone();
    shifted[0].block_daa_score += 1;
    let changed =
        AssignmentControlBoundaryV2::from_actual_data_v2(f.assignment, event, selected, parent.state_root(), 0, &shifted, 10).unwrap();
    changed.check_populated_data(&tx, &shifted, 10).unwrap();
    assert!(changed.check_archived_assignment_debit_v2((&parent, &confirmed), &delta, (frame, None), &tx, &shifted, None).is_err());
    // The accepted block can remain entirely intact while the selected
    // store has lost one of the two refund rows, either marker, or the
    // exact continuation. A pre-payment or reverted tip is not paid.
    let retained = |tip: &PalwChainStateV2| {
        boundary.check_archived_assignment_debit_v2((&parent, tip), &delta, (frame, None), &tx, &populated, None)
    };
    assert!(retained(&reverted).is_err());
    for entry in &delta.entries[..5] {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, .. } = entry else { unreachable!() };
        let mut torn = confirmed.clone();
        let aux = &mut torn.kernel_route.as_mut().unwrap().aux;
        let address = (*table, key.clone());
        aux.remove(&address).unwrap();
        if let Some(before) = old {
            aux.insert(address, before.clone());
        }
        assert!(retained(&torn).is_err());
    }
    let mut moved = after.clone();
    moved.current_outpoint.as_mut().unwrap().index += 1;
    let mut wrong_coin = confirmed.clone();
    wrong_coin.kernel_route.as_mut().unwrap().aux.insert(
        (KERNEL_AUX_TABLE, NativeRowKey::AssignmentFunding(f.assignment).encode()),
        NativeRowValue::new(NativeRowBody::AssignmentFunding(moved)).unwrap().encode().unwrap(),
    );
    assert!(retained(&wrong_coin).is_err());
    // A later time alone must not explain a changed coin. A signed
    // original also cannot be replaced while preserving both receipts.
    let later = AcceptedOrigin { carrier_transaction: NativeHash64([91; 64]), accepted_tx_ordinal: 3, ..event };
    let mut moved = after.clone();
    moved.current_outpoint.as_mut().unwrap().transaction = later.carrier_transaction;
    moved.last_settlement.as_mut().unwrap().origin = later;
    let changed_tip = |account: &AssignmentFundingRow| replace_poster(&confirmed, account);
    check_close(&confirmed, &expiry).unwrap();
    let mut unearned = after.clone();
    unearned.earned_service_due = 1;
    assert!(check_close(&changed_tip(&unearned), &expiry).is_err());
    let mut changed_before = PositiveRowsV2::new(&parent).assignment(f.assignment).unwrap();
    changed_before.funding.earned_service_due = 1;
    assert!(quoted.posted_return(&changed_tip(&unearned), &changed_before, &tx, &populated, 10).is_err());
    assert!(retained(&changed_tip(&moved)).is_err());
    moved.fee.remaining -= 1;
    moved.fee.paid += 1;
    moved.payer_signature[0] ^= 1;
    assert!(retained(&changed_tip(&moved)).is_err());
    assert!(check(&confirmed, &delta, boundary).is_err());
    assert!(check(&parent, &delta, AssignmentControlBoundaryV2 { before_delta_end: 2, ..boundary }).is_err());
    let mut later = delta.clone();
    later.entries.push(delta.entries[0].clone());
    check(&parent, &later, boundary).unwrap();
    assert_eq!(
        crate::palw_state_v2::apply_delta_prefix_v2(&parent, &later, delta.entries.len(), &params).unwrap().state_root(),
        confirmed.state_root()
    );
    assert!(crate::palw_state_v2::revert_delta_v2(&confirmed, &later, &params).is_err());
    // Both replay directions must still see the previous native frame
    // when the new Settlement frame is installed or removed, even if the
    // two head rows and the new payment delta are internally consistent.
    let at = delta.entries.len() - 2;
    let prior_key = (KERNEL_AUX_TABLE, NativeRowKey::AssignmentJournalFrame { assignment: f.assignment, ordinal: 1 }.encode());
    let mut torn = parent.clone();
    torn.kernel_route.as_mut().unwrap().aux.remove(&prior_key).unwrap();
    assert!(check(&torn, &delta, boundary).is_err());
    assert!(check_close(&torn, &expiry).is_err());
    let mut torn = parent.clone();
    for entry in &delta.entries[..at] {
        apply_delta_entry(&mut torn, entry, false).unwrap();
    }
    torn.kernel_route.as_mut().unwrap().aux.remove(&prior_key).unwrap();
    assert!(apply_delta_entry(&mut torn, &delta.entries[at], false).is_err());
    let mut torn = confirmed.clone();
    apply_delta_entry(&mut torn, delta.entries.last().unwrap(), true).unwrap();
    torn.kernel_route.as_mut().unwrap().aux.remove(&prior_key).unwrap();
    assert!(apply_delta_entry(&mut torn, &delta.entries[at], true).is_err());
    let mut state = parent.clone();
    for entry in &delta.entries {
        apply_delta_entry(&mut state, entry, false).unwrap();
    }
    let child_root = state.state_root();
    let funds = PositiveRowsV2::new(&state).assignment(f.assignment).unwrap().funding;
    assert_eq!((funds.worker.refunded, funds.surplus.refunded), (100, 25));
    assert_eq!((funds.fee, funds.capital), (f.fee, f.capital));
    assert_eq!(funds.current_outpoint, Some(NativeOutpoint { transaction: event.carrier_transaction, index: 1 }));
    for entry in delta.entries.iter().rev() {
        apply_delta_entry(&mut state, entry, true).unwrap();
    }
    assert_eq!(state.state_root(), parent.state_root());
    assert_eq!(PositiveRowsV2::new(&state).assignment(f.assignment).unwrap().funding, f);
    assert!(apply_delta_entry(&mut state, &delta.entries[1], false).is_err(), "missing once marker");
    for entry in &delta.entries {
        apply_delta_entry(&mut state, entry, false).unwrap();
    }
    assert_eq!(state.state_root(), child_root);
    retained(&state).unwrap();
    let mut missing = state;
    for entry in delta.entries[5..].iter().rev() {
        apply_delta_entry(&mut missing, entry, true).unwrap();
    }
    missing
        .kernel_route
        .as_mut()
        .unwrap()
        .aux
        .remove(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentJournalFrame { assignment: f.assignment, ordinal: 1 }.encode()));
    assert!(apply_delta_entry(&mut missing, &delta.entries[4], true).is_err(), "lost original Expire on undo");

    for i in 0..4 {
        let mut broken = delta.clone();
        broken.entries.remove(i);
        assert!(check_delta(&broken).is_err());
    }
    let mut orphan = delta.clone();
    orphan.entries.truncate(1);
    assert!(check_delta(&orphan).is_err());
}

// The forward adjacency check is independent of the signature and
// account checks at the real CAS. Exercise both literal writer orders.
#[test]
fn initial_relay_cannot_outlive_a_cut_through_open_or_bind_result() {
    use misaka_palw_positive_contract::assignment::{
        funding_relay::RelayFundingPurposeV2::{CaseC, PosterA},
        funding_relay_rows::{FundingRelayBindingV2, FundingRelayCustodyRowV2},
    };
    let check =
        |purpose, funding, contract, reservation: AcceptedMaterial, prior: Option<PalwDeltaEntryV2>, suffix: [PalwDeltaEntryV2; 2]| {
            let at = reservation.origin;
            let earlier = AcceptedOrigin {
                accepting_block: NativeHash64([75; 64]),
                carrier_transaction: NativeHash64([76; 64]),
                accepted_blue_score: at.accepted_blue_score - 1,
                ..at
            };
            let material = AcceptedMaterial { origin: earlier, digest: Digest([55; 64]) };
            let pending = FundingRelayCustodyRowV2 {
                funding_outpoint: funding,
                purpose,
                terms: Digest([45; 64]),
                relay_signature: [4; misaka_palw_positive_contract::identity::SIGNATURE_BYTES],
                material,
                reservation: material,
                retention_until_daa: 500,
                binding: None,
            };
            let mut bound = pending.clone();
            bound.binding = Some(FundingRelayBindingV2 {
                origin: at,
                original_funding: funding,
                predecessor: None,
                original_contract: contract,
                reservation,
            });
            let entry = write(Some(NativeRowBody::FundingRelayCustody(pending)), NativeRowBody::FundingRelayCustody(bound));
            let point = PalwBlockContextV2 {
                block: Hash64::from_bytes(at.accepting_block.0),
                daa_score: at.accepted_daa,
                blue_score: at.accepted_blue_score,
                subsidy: 0,
            };
            let mut delta = PalwStateDeltaV2 { point, entries: vec![entry] };
            assert!(check_delta(&delta).is_err());
            delta.entries.push(suffix[0].clone());
            assert!(check_delta(&delta).is_err());
            delta.entries.push(suffix[1].clone());
            if let Some(account) = prior {
                assert!(check_delta(&delta).is_err());
                delta.entries.insert(0, account);
            }
            check_delta(&delta).unwrap();
            let last = delta.entries.len() - 1;
            delta.entries.swap(last - 1, last);
            assert!(check_delta(&delta).is_err());
            delta.entries.swap(last - 1, last);
            delta.point.block = Hash64::from_u64_word(222);
            assert!(check_delta(&delta).is_err());
        };
    let (a, f, ..) = journal_fixture();
    use misaka_palw_positive_contract::assignment::open_material::{AssignmentOpenLimitsV2, encode_assignment_open_v2};
    let payload =
        encode_assignment_open_v2(&[1; 17], &[2, 0, 1, 0, 8, 7], [&[7; 32], &[8; 15]], AssignmentOpenLimitsV2::within_payload(1024))
            .unwrap();
    let frame = assignment_frame_v2(a.id(), 0, Digest([0; 64]), AssignmentJournalEventKindV2::Open, a.origin, &payload, 1024).unwrap();
    let head = frame.append_to(None, a.bundle.terms.reserve_until_daa).unwrap();
    check(
        PosterA,
        f.original_outpoint,
        a.bundle.id(),
        a.reservation,
        Some(write(None, NativeRowBody::AssignmentFunding(f))),
        [write(None, NativeRowBody::AssignmentJournalFrame(frame)), write(None, NativeRowBody::AssignmentJournalHead(head))],
    );
    let (_, _, mut case, mut funds, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
    funds.funding_origin.event_ordinal = 0;
    funds.last_settlement = None;
    case.reservation.origin = funds.funding_origin;
    case.last_event = funds.funding_origin;
    case.status = misaka_palw_positive_contract::messages::ClaimStatus::ResultCommitted;
    case.miner_data = misaka_palw_positive_contract::messages::MinerDataStatus::NotRequested;
    case.witness_status = misaka_palw_positive_contract::messages::WitnessStatus::Building;
    case.positive_witness = None;
    case.usage = Default::default();
    check(
        CaseC,
        funds.original_outpoint,
        funds.consent.id().0,
        case.reservation,
        None,
        [write(None, NativeRowBody::Case(case)), write(None, NativeRowBody::Funding(funds))],
    );
}

#[test]
fn case_funding_replay_distinguishes_a_legacy_coin_from_one_half_of_a_relay() {
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::CaseC;
    let (_, _, _, funds, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
    let funding = funds.original_outpoint;
    let row = NativeRowValue::new(NativeRowBody::Funding(funds)).unwrap();
    let key = row.body.key().encode();
    let value = row.encode().unwrap();
    let mut aux = BTreeMap::new();
    let check = |aux: &BTreeMap<_, _>| check_replay_tail(aux, KERNEL_AUX_TABLE, &key, None, Some(&value));
    check(&aux).unwrap();
    for partial in [
        NativeRowKey::FundingRelayAuthorization { funding, purpose: CaseC },
        NativeRowKey::FundingRelayCustody { funding, purpose: CaseC },
    ] {
        let relay = (KERNEL_AUX_TABLE, partial.encode());
        aux.insert(relay.clone(), Vec::new());
        assert!(check(&aux).is_err());
        aux.remove(&relay);
        check(&aux).unwrap();
    }
}

mod handover;

#[test]
fn poster_service_preview_rejects_reinstating_a_paid_unit_or_overdrawing_the_due() {
    use crate::palw_positive_assignment_funds_v2::{
        AssignmentFundsErrorV2, AssignmentSpendAuthorizationV2, qualify_assignment_spend_v2,
    };
    let (_, mut f, tx, mut auth) = journal_fixture();
    let preview = |row: &AssignmentFundingRow, authorization: &AssignmentSpendAuthorizationV2| {
        qualify_assignment_spend_v2(row, authorization, &tx, &[175, 10], 20)
    };
    preview(&f, &auth).unwrap();
    auth.protected_after[1] = 1;
    assert!(matches!(preview(&f, &auth), Err(AssignmentFundsErrorV2::ProtectedFloor)));
    auth.protected_after[1] = 0;
    f.earned_service_due -= 1;
    auth.before = f.clone();
    assert!(matches!(preview(&f, &auth), Err(AssignmentFundsErrorV2::ProtectedFloor)));
}
