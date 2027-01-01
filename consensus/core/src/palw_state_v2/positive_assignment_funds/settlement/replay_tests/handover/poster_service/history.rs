//! Replay recorded charges only. The fixture's starting fee balance
//! and selected metadata frames are not authority to issue a service.
use super::*;
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2},
    tx::{TransactionInput, TransactionOutput},
};
use misaka_palw_positive_contract::assignment::rows::AssignmentJournalFrameRow;

fn recorded() -> (PalwChainStateV2, AssignmentSettlementRow, [AcceptedMaterial; 2]) {
    let (mut rows, a, _, mut head) = open();
    let mut payment = charge(&rows, &a);
    payment.amount = 2;
    let mut state = parent(rows.clone());
    let receipts = [2u8, 3].map(|n| {
        let at = AcceptedOrigin {
            accepted_tx_ordinal: u32::from(n),
            carrier_transaction: NativeHash64([n; 64]),
            event_ordinal: 1,
            ..a.origin
        };
        let receipt = metadata(&mut rows, &a, head, at, &payment);
        for kind in [
            NativeRowKey::Assignment(a.id()),
            NativeRowKey::AssignmentJournalFrame { assignment: a.id(), ordinal: head.next_ordinal },
            NativeRowKey::AssignmentJournalHead(a.id()),
        ] {
            let key = kind.encode();
            let address = (KERNEL_AUX_TABLE, key.clone());
            let old = state.kernel_route.as_ref().unwrap().aux.get(&address).cloned();
            let entry = PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(rows[&address].clone()) };
            apply_delta_entry(&mut state, &entry, false).unwrap();
        }
        head = PositiveRowsV2::new(&state).assignment(a.id()).unwrap().journal;
        receipt
    });
    validate_positive_aux_restore_v2(&state.kernel_route.as_ref().unwrap().aux).unwrap();
    (state, payment, receipts)
}

struct Spend {
    delta: PalwStateDeltaV2,
    boundary: AssignmentControlBoundaryV2,
    frame: AssignmentJournalFrameRow,
    tx: Transaction,
    input: UtxoEntry,
}

impl Spend {
    fn new(prefix: &PalwChainStateV2, first: AssignmentSettlementRow, dues: &[(AcceptedMaterial, u64)]) -> Self {
        let id = first.assignment;
        let rooted = PositiveRowsV2::new(prefix).assignment(id).unwrap();
        let f = rooted.funding;
        let debit = f.current_outpoint.unwrap();
        let head = rooted.journal;
        let payer = p2pkh_mldsa87_spk(&f.authorization.refund_payload.0);
        let remaining = f.remaining().unwrap();
        let spent = dues.iter().map(|(_, n)| *n).sum::<u64>();
        let created = f.last_settlement.map_or(f.funding_origin, |s| s.origin);
        let input = UtxoEntry::new(remaining, payer.clone(), created.accepted_daa, false);
        let mut outputs: Vec<_> =
            dues.iter().map(|(_, n)| TransactionOutput::new(*n, p2pkh_mldsa87_spk(&first.recipient.0))).collect();
        outputs.push(TransactionOutput::new(remaining - spent, payer));
        let mut body = vec![1, 0, 176];
        body.extend(
            borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
                version: 2,
                revision: 1,
                operation: PositiveAssignmentNativeOperationV2::SettleAssignment {
                    assignment: id,
                    case: None,
                    receipts: dues.iter().map(|(receipt, _)| *receipt).collect(),
                },
            })
            .unwrap(),
        );
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(native_assignment_outpoint_v2(debit), vec![], 0, 1)],
            outputs,
            0,
            crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            body,
        );
        let origin = AcceptedOrigin {
            accepted_tx_ordinal: head.origin.accepted_tx_ordinal + 1,
            event_ordinal: 0,
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            ..head.origin
        };
        let boundary = AssignmentControlBoundaryV2::from_actual_data_v2(
            id,
            origin,
            Hash64::from_u64_word(40),
            prefix.state_root(),
            0,
            std::slice::from_ref(&input),
            0,
        )
        .unwrap();
        let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &tx.payload[3..], 16384).unwrap();
        let frame = assignment_frame_v2(
            id,
            head.next_ordinal,
            head.last_frame,
            AssignmentJournalEventKindV2::Settlement,
            origin,
            &payload,
            16384,
        )
        .unwrap();
        let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
        let mut entries = Vec::new();
        for (offset, &(receipt, amount)) in dues.iter().enumerate() {
            let obligation = PalwSettlementObligationV1::assignment_service_v2(id, receipt.digest, first.party);
            let once = AcceptedMaterial { origin, digest: Digest(obligation.id_v1()) };
            let marker = assignment_marker(obligation, debit, amount, origin.accepted_daa);
            entries.push(PalwDeltaEntryV2::KernelRouteRow {
                table: PALW_SETTLEMENT_ONCE_TABLE_V1,
                key: once.digest.0.to_vec(),
                old: None,
                new: Some(borsh::to_vec(&marker).unwrap()),
            });
            entries.push(write(
                None,
                Body::AssignmentSettlement(AssignmentSettlementRow {
                    debit,
                    amount,
                    origin,
                    receipt,
                    once,
                    ordinal: first.ordinal + offset as u64,
                    ..first
                }),
            ));
        }
        let mut after = f.clone();
        after.earned_service_due -= spent;
        after.fee.paid += spent;
        after.fee.remaining -= spent;
        after.last_settlement = Some(frame.payload);
        after.current_outpoint = Some(NativeOutpoint { transaction: origin.carrier_transaction, index: dues.len() as u32 });
        let mut updated = rooted.assignment.clone();
        updated.last_event = origin;
        entries.extend([
            write(Some(Body::AssignmentFunding(f)), Body::AssignmentFunding(after)),
            write(Some(Body::Assignment(rooted.assignment)), Body::Assignment(updated)),
            write(None, Body::AssignmentJournalFrame(frame)),
            write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(next)),
        ]);
        Self { delta: PalwStateDeltaV2 { point: point(origin), entries }, boundary, frame, tx, input }
    }

    fn verify(&self, prefix: &PalwChainStateV2, valid: bool) -> PalwChainStateV2 {
        let tip = self.verify_debit(prefix, valid);
        assert_eq!(validate_positive_aux_restore_v2(&tip.kernel_route.as_ref().unwrap().aux).is_ok(), valid);
        tip
    }

    fn verify_debit(&self, prefix: &PalwChainStateV2, valid: bool) -> PalwChainStateV2 {
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0)
            .unwrap()
            .with_settlement_once_from(Some(0));
        let applied = apply_delta_v2(prefix, &self.delta, &params);
        assert_eq!(applied.is_ok(), valid);
        let replayed = apply_delta_prefix_v2(prefix, &self.delta, self.delta.entries.len(), &params);
        assert_eq!(replayed.is_ok(), valid);
        // For a refused debit present its full claimed post-image to reverse
        // CAS and archive too. A missing endpoint would mask the error.
        let tip = applied.unwrap_or_else(|_| {
            let mut tip = prefix.clone();
            for entry in &self.delta.entries {
                let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(bytes) } = entry else { panic!() };
                assert_eq!(tip.kernel_route.as_mut().unwrap().aux.insert((*table, key.clone()), bytes.clone()).as_ref(), old.as_ref());
            }
            tip
        });
        let checked = self.boundary.check_archived_poster_debit_v2(
            (prefix, &tip),
            &self.delta,
            self.frame,
            &self.tx,
            std::slice::from_ref(&self.input),
            None,
        );
        assert_eq!(checked.is_ok(), valid);
        let undone = revert_delta_v2(&tip, &self.delta, &params);
        assert_eq!(undone.is_ok(), valid);
        if valid {
            assert_eq!(replayed.unwrap().state_root(), tip.state_root());
            assert_eq!(undone.unwrap().state_root(), prefix.state_root());
        }
        tip
    }
}

#[test]
fn poster_split_retention_cannot_be_rebilled_after_rotation_even_with_a_new_once() {
    let (prefix, charge, [retention, another]) = recorded();
    let first = Spend::new(&prefix, charge, &[(retention, 2)]);
    let paid = first.verify(&prefix, true);
    let next = AssignmentSettlementRow { ordinal: 1, ..charge };
    Spend::new(&paid, next, &[(another, 3)]).verify(&paid, false);
    let completion = Spend::new(&paid, next, &[(charge.receipt, 3)]);
    completion.verify(&paid, true);
    let mut torn = paid;
    let old = PalwSettlementObligationV1::assignment_service_v2(charge.assignment, retention.digest, charge.party);
    torn.kernel_route.as_mut().unwrap().aux.remove(&(PALW_SETTLEMENT_ONCE_TABLE_V1, old.id_v1().to_vec())).unwrap();
    completion.verify(&torn, false);
}

#[test]
fn poster_archive_stages_the_first_of_two_outputs_and_refuses_an_ordinal_gap() {
    let (prefix, charge, [retention, _]) = recorded();
    let dues = [(charge.receipt, 3), (retention, 2)];
    Spend::new(&prefix, charge, &dues).verify(&prefix, true);
    let mut missing = Spend::new(&prefix, charge, &dues);
    let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(bytes), .. } = &mut missing.delta.entries[3] else { panic!() };
    let Body::AssignmentSettlement(mut row) = native(key, bytes).unwrap() else { panic!() };
    row.ordinal += 1;
    missing.delta.entries[3] = write(None, Body::AssignmentSettlement(row));
    missing.verify(&prefix, false);
}

// This isolates the A row CAS. The intervening J is only a shared ordinal,
// never a second contribution to A's paid fee or occupied service units.
#[test]
fn poster_replay_reopens_its_fee_total_across_an_intervening_join_ordinal() {
    let (prefix, charge, [retention, _]) = recorded();
    let first = Spend::new(&prefix, charge, &[(retention, 2)]);
    let paid = first.verify(&prefix, true);
    let now = PositiveRowsV2::new(&paid).assignment(charge.assignment).unwrap();
    let mut rows = paid.kernel_route.as_ref().unwrap().aux.clone();
    let at = |ordinal| AcceptedOrigin {
        accepted_tx_ordinal: ordinal,
        carrier_transaction: NativeHash64([ordinal as u8; 64]),
        ..first.boundary.origin
    };
    join_prefix(&mut rows, charge, now.assignment.bundle.terms.prover, at(2), at(5));
    let second =
        AssignmentSettlementRow { ordinal: 2, debit: now.funding.current_outpoint.unwrap(), origin: at(6), amount: 3, ..charge };
    replay(&rows, second, true);
    edit(&mut rows, NativeRowKey::AssignmentFunding(charge.assignment), |body| {
        let Body::AssignmentFunding(f) = body else { panic!() };
        f.fee.paid += 1;
        f.fee.remaining -= 1;
    });
    replay(&rows, second, false);
}

#[test]
fn poster_service_replay_discharges_the_exact_unpaid_amount_at_each_debit() {
    let (prefix, charge, [retention, _]) = recorded();
    let mut first = Spend::new(&prefix, charge, &[(retention, 2)]);
    let paid = first.verify(&prefix, true);
    let mut second = Spend::new(&paid, AssignmentSettlementRow { ordinal: 1, ..charge }, &[(charge.receipt, 3)]);
    second.verify(&paid, true);
    for (spend, before) in [(&mut first, &prefix), (&mut second, &paid)] {
        // Preserve the actual input, outputs, receipt, once key and fee.
        // Only the pre-debit image reveals the revived unit of service.
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old: Some(old), new: Some(new) } = &mut spend.delta.entries[2] else {
            panic!()
        };
        let Body::AssignmentFunding(mut f) = native(key, new).unwrap() else { panic!() };
        let aux = &before.kernel_route.as_ref().unwrap().aux;
        check_replay_tail(aux, *table, key, Some(old), Some(new)).unwrap();
        f.earned_service_due += 1;
        f.validate_shape().unwrap();
        *new = NativeRowValue::new(Body::AssignmentFunding(f)).unwrap().encode().unwrap();
        assert!(check_replay_tail(aux, *table, key, Some(old), Some(new)).is_err());
        spend.verify_debit(before, false);
    }
}

#[test]
fn poster_replay_requires_the_intervening_join_debit_and_worker_marker_on_both_walks() {
    let (prefix, charge, [retention, _]) = recorded();
    let paid = Spend::new(&prefix, charge, &[(retention, 2)]).verify(&prefix, true);
    let now = PositiveRowsV2::new(&paid).assignment(charge.assignment).unwrap();
    let mut rows = paid.kernel_route.as_ref().unwrap().aux.clone();
    let at = |ordinal| AcceptedOrigin {
        accepted_tx_ordinal: ordinal,
        carrier_transaction: NativeHash64([ordinal as u8; 64]),
        ..now.assignment.last_event
    };
    let join = join_prefix(&mut rows, charge, now.assignment.bundle.terms.prover, at(2), at(5));
    let next =
        AssignmentSettlementRow { ordinal: 2, debit: now.funding.current_outpoint.unwrap(), origin: at(6), amount: 3, ..charge };
    replay(&rows, next, true);
    let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, join.once.digest.0.to_vec());
    let saved = rows.remove(&key).unwrap();
    replay(&rows, next, false);
    let obligation = PalwSettlementObligationV1::assignment_service_v2(join.assignment, join.receipt.digest, join.party);
    for wrong in [
        assignment_marker(obligation, next.debit, join.amount, join.origin.accepted_daa),
        assignment_marker(obligation, join.debit, join.amount + 1, join.origin.accepted_daa),
    ] {
        rows.insert(key.clone(), borsh::to_vec(&wrong).unwrap());
        replay(&rows, next, false);
    }
    rows.insert(key, saved);
    for changed in [
        AssignmentSettlementRow { recipient: Digest([93; 64]), ..join },
        AssignmentSettlementRow { receipt: AcceptedMaterial { digest: Digest([43; 64]), ..join.receipt }, ..join },
        AssignmentSettlementRow { receipt: AcceptedMaterial { origin: join.origin, ..join.receipt }, ..join },
    ] {
        insert(&mut rows, Body::AssignmentSettlement(changed));
        replay(&rows, next, false);
    }
    insert(&mut rows, Body::AssignmentSettlement(join));
    replay(&rows, next, true);
}
