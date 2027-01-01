//! Money/signature fixtures only. Private test dues are NOT a native accepted
//! service/P session and never exercise a placeholder positive admission.
use super::*;
use crate::{
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    tx::{PopulatedTransaction, TransactionInput, TransactionOutput},
};
use misaka_palw_positive_contract::{
    assignment::{AssignmentFundingAuthorizationV2, AssignmentId, rows::AssignmentSettlementLegV2},
    identity::{SIGNATURE_BYTES, principal},
    rows::{AcceptedOrigin, NativeHash64},
};

fn origin(transaction: Hash64, daa: u64) -> AcceptedOrigin {
    AcceptedOrigin {
        accepting_block: NativeHash64(Hash64::from_u64_word(daa).as_bytes()),
        carrier_block: NativeHash64(Hash64::from_u64_word(daa + 1000).as_bytes()),
        carrier_transaction: NativeHash64(transaction.as_bytes()),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: daa,
        accepted_blue_score: daa,
    }
}
pub(crate) fn fixture(
    key: &[u8; PUBKEY_BYTES],
) -> (AssignmentFundingRow, Transaction, Vec<UtxoEntry>, AssignmentSpendAuthorizationV2) {
    fixture_for(key, AssignmentId(Digest([4; 64])))
}

fn fixture_for(
    key: &[u8; PUBKEY_BYTES],
    assignment: AssignmentId,
) -> (AssignmentFundingRow, Transaction, Vec<UtxoEntry>, AssignmentSpendAuthorizationV2) {
    let payer = principal(key);
    let refund = Digest(kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&refund.0);
    let original = point(TransactionOutpoint::new(Hash64::from_u64_word(77), 0));
    let funding_origin = origin(Hash64::from_u64_word(77), 10);
    let material = AcceptedMaterial { origin: funding_origin, digest: Digest([3; 64]) };
    let fresh = |n| BalanceLeg { initial: n, paid: 0, refunded: 0, burned: 0, remaining: n };
    let authorization = AssignmentFundingAuthorizationV2 {
        assignment,
        quote: Digest([5; 64]),
        payer,
        funding_output_index: 0,
        refund_payload: refund,
        max_fee: 20,
        max_capital: 30,
        max_reward: 100,
        max_locked: 175,
        admission_expiry: 100,
    };
    let row = AssignmentFundingRow {
        assignment: authorization.assignment,
        authorization,
        payer_key: *key,
        payer_signature: [0; SIGNATURE_BYTES],
        funding_origin,
        original_outpoint: original,
        current_outpoint: Some(original),
        initial_locked: 175,
        worker: fresh(100),
        fee: fresh(20),
        capital: fresh(30),
        surplus: fresh(25),
        worker_reserve: 100,
        earned_service_due: 5,
        liability_floor: 30,
        reservation: material,
        liability: material,
        last_settlement: None,
    };
    let due = AssignmentAuthorizedDueV2 {
        source_leg: 1,
        kind: AssignmentSettlementLegV2::ServiceFee,
        party: principal(&[19; PUBKEY_BYTES]),
        recipient: Digest(kaspa_hashes::blake2b_512_address_payload(&[19; PUBKEY_BYTES]).as_bytes()),
        amount: 5,
        receipt: material,
    };
    let body = crate::palw_positive_court_v2::coordinator::assignment_body::PositiveAssignmentNativeBodyV2 {
        version: 2,
        revision: 1,
        operation:
            crate::palw_positive_court_v2::coordinator::assignment_body::PositiveAssignmentNativeOperationV2::SettleAssignment {
                assignment: row.assignment,
                case: None,
                receipts: vec![material],
            },
    };
    let mut payload = vec![1, 0, 176];
    payload.extend_from_slice(&borsh::to_vec(&body).unwrap());
    let auth = AssignmentSpendAuthorizationV2 {
        before: row.clone(),
        dues: vec![due.clone()],
        protected_after: [100, 0, 30, 0],
        daa: 20,
        max_frame_bytes: 16000,
        max_history_frames: 100,
        payload: payload.clone(),
    };
    let transaction = Transaction::new(
        0,
        vec![
            TransactionInput::new(native_assignment_outpoint_v2(original), vec![], 0, 1),
            TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(88), 0), vec![], 0, 1),
        ],
        vec![
            TransactionOutput::new(5, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&due.recipient.0)),
            TransactionOutput::new(170, spk.clone()),
        ],
        0,
        crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    );
    let entries = vec![UtxoEntry::new(175, spk.clone(), 10, false), UtxoEntry::new(10, spk, 10, false)];
    (row, transaction, entries, auth)
}

#[test]
fn selected_assignment_cursor_cannot_reappear_as_fee_or_change() {
    use crate::palw_native_settlement_v1::conditional;
    let (row, mut tx, entries, _) = fixture(&[17; PUBKEY_BYTES]);
    let current = tx.inputs[0].previous_outpoint;
    let owner = &row.authorization.refund_payload.0;
    assert!(conditional::locked_input(&tx, &entries, current, row.funding_origin, 175, owner));
    assert!(!conditional::locked_input(&tx, &entries, tx.inputs[1].previous_outpoint, row.funding_origin, 175, owner));
    assert!(!conditional::locked_input(&tx, &entries, current, row.funding_origin, 174, owner));
    tx.inputs[1].previous_outpoint = current;
    assert!(!conditional::locked_input(&tx, &entries, current, row.funding_origin, 175, owner));
}

#[test]
fn one_source_splits_refund_continuation_burn_and_external_change_in_order() {
    use crate::palw_native_settlement_v1::conditional::Spend;
    let (row, mut tx, entries, auth) = fixture(&[17; PUBKEY_BYTES]);
    let owner = &row.authorization.refund_payload.0;
    let due = &auth.dues[0].recipient.0;
    let change = |value| TransactionOutput::new(value, entries[0].script_public_key.clone());
    tx.outputs[1].value = 12;
    tx.outputs.extend([change(155), change(8)]);
    let check = |tx: &Transaction, refund, inputs: &[u64]| {
        let mut spend = Spend::new(tx);
        spend.pay(due, 5)?;
        spend.finish(inputs.iter().copied(), owner, refund, 3)
    };
    let inputs = [175, 10];
    let partial = check(&tx, 12, &inputs).unwrap();
    assert_eq!((partial.continuation, partial.continued), (Some(2), 155));
    assert_eq!((partial.external_fee, partial.gross_fee), (2, 5));
    assert!(check(&tx, 12, &[175, u64::MAX]).is_err());
    assert!(check(&tx, 12, &[175]).is_err());
    assert!(check(&tx, 12, &[175, 7]).is_err());
    assert!(check(&tx, 13, &inputs).is_err());
    tx.outputs.swap(1, 2);
    assert!(check(&tx, 12, &inputs).is_err());
    tx.outputs.swap(1, 2);
    tx.outputs[2].script_public_key = tx.outputs[0].script_public_key.clone();
    assert!(check(&tx, 12, &inputs).is_err());
    tx.outputs.remove(2);
    tx.outputs[1].value = 167;
    let closed = check(&tx, 167, &inputs).unwrap();
    assert_eq!((closed.continuation, closed.continued), (None, 0));
    assert_eq!((closed.external_fee, closed.gross_fee), (2, 5));
    tx.outputs[0].value = 0;
    assert!(Spend::new(&tx).pay(due, 0).is_err());
}

#[test]
fn accepted_poster_debit_requires_the_original_lock_and_populated_fee_inputs() {
    let (row, tx, entries, auth) = fixture(&[17; PUBKEY_BYTES]);
    use crate::palw_native_resource_v1::NativeHeapV1;
    let preview = qualify_assignment_spend_v2(&row, &auth, &tx, &[175, 10], 20).unwrap();
    let fields = preview.native_components_v1();
    let mut fees = fields.iter().filter(|f| f.component.ends_with(".external_fee"));
    assert_eq!(fees.next().unwrap().inline_bytes, std::mem::size_of::<u64>() as u64);
    assert!(fees.next().is_none());
    assert_eq!(preview.external_fee.checked_add(preview.burned_now), Some(10));
    let parent = Hash64::from_u64_word(1);
    let carrier = Hash64::from_u64_word(2);
    let accepted = |entries: &[UtxoEntry], fee| preview.clone().with_accepted_utxo_v2(parent, carrier, 1, &tx, entries, fee);
    assert!(accepted(&entries[..1], 0).is_err());
    assert!(accepted(&entries, 9).is_err());
    let mut changed = entries.clone();
    let point = tx.inputs[0].previous_outpoint;
    assert!(poster_funding_coin_matches_v2(&row, point, &entries[0]));
    assert!(!poster_funding_coin_matches_v2(&row, tx.inputs[1].previous_outpoint, &entries[0]));
    changed[0].block_daa_score += 1;
    assert!(!poster_funding_coin_matches_v2(&row, point, &changed[0]));
    assert!(accepted(&changed, 10).is_err());
    changed = entries.clone();
    changed[0].is_coinbase = true;
    assert!(accepted(&changed, 10).is_err());
    changed = entries.clone();
    changed[0].script_public_key = tx.outputs[0].script_public_key.clone();
    assert!(accepted(&changed, 10).is_err());
    changed = entries.clone();
    changed[0].amount -= 1;
    changed[1].amount += 1;
    assert!(accepted(&changed, 10).is_err());
    changed = entries.clone();
    changed[1].amount += 1;
    assert!(accepted(&changed, 11).is_err());
    assert!(!preview.matches_populated_spend_v2(&row, &tx, &[175, 11], 20));
    assert!(qualify_assignment_spend_v2(&row, &auth, &tx, &[175, u64::MAX], 20).is_err());
    let actual = accepted(&entries, 10).unwrap();
    assert!(actual.with_accepted_utxo_v2(parent, carrier, 2, &tx, &entries, 10).is_err());
}

#[test]
fn payer_signed_partial_op12_projects_without_inventing_acceptance() {
    use libcrux_ml_dsa::ml_dsa_87::portable as mldsa;
    let keypair = mldsa::generate_key_pair([17; 32]);
    let key: &[u8; PUBKEY_BYTES] = keypair.verification_key.as_ref();
    let (row, mut transaction, entries, auth) = fixture(key);
    let context = b"kaspa-pq-v2/tx/mldsa87";
    for index in 0..transaction.inputs.len() {
        let hash = calc_mldsa87_signature_hash(
            &PopulatedTransaction::new(&transaction, entries.clone()),
            index,
            SIG_HASH_ALL,
            &Mldsa87SigHashReusedValuesUnsync::new(),
        );
        let signature = mldsa::sign(&keypair.signing_key, hash.as_byte_slice(), context, [index as u8; 32]).unwrap();
        mldsa::verify(&keypair.verification_key, hash.as_byte_slice(), context, &signature).unwrap();
        // Canonical two PUSHDATA2 items: signature+hash type, then native key.
        let mut script = vec![0x4d];
        script.extend_from_slice(&((SIGNATURE_BYTES + 1) as u16).to_le_bytes());
        script.extend_from_slice(signature.as_ref());
        script.push(SIG_HASH_ALL.to_u8());
        script.push(0x4d);
        script.extend_from_slice(&(PUBKEY_BYTES as u16).to_le_bytes());
        script.extend_from_slice(key);
        transaction.inputs[index].signature_script = script;
    }
    assert!(transaction.id_is_current());
    let plan = qualify_assignment_spend_v2(&row, &auth, &transaction, &[175, 10], 20).unwrap();
    assert_eq!((plan.paid_now, plan.continued_now, plan.burned_now), (5, 170, 0));
    assert_eq!((plan.new.worker.remaining, plan.new.fee.remaining, plan.new.capital.remaining), (100, 15, 30));
    assert_eq!(row.last_settlement, None, "the tentative plan did not mutate an accepted row");
    use misaka_palw_positive_contract::assignment::{
        control_material::{ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2, encode_assignment_control_v2},
        journal::assignment_frame_v2,
    };
    let boundary = [9; ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2];
    let inner = &transaction.payload[3..];
    let cap = auth.max_frame_bytes;
    let frame_for = |payload: &[u8]| {
        assignment_frame_v2(
            row.assignment,
            1,
            Digest([8; 64]),
            AssignmentJournalEventKindV2::Settlement,
            origin(transaction.id(), 20),
            payload,
            cap,
        )
    };
    let payload = encode_assignment_control_v2(&boundary, inner, cap).unwrap();
    let frame = frame_for(&payload).unwrap();
    assert_ne!(frame.payload.digest, plan.body_digest);
    let rooted = plan.accepted_funding_row_v2(&frame, &payload).unwrap();
    assert_eq!(rooted.last_settlement, Some(frame.payload));
    let cursor = native_assignment_outpoint_v2(rooted.current_outpoint.unwrap());
    let next = UtxoEntry::new(170, entries[0].script_public_key.clone(), 20, false);
    let matches = |entry: &UtxoEntry, at| conditional::locked_coin(entry, cursor, at, 170, &row.authorization.refund_payload.0);
    assert!(matches(&next, frame.payload.origin));
    assert!(poster_funding_coin_matches_v2(&rooted, cursor, &next));
    assert!(!poster_funding_coin_matches_v2(&rooted, cursor, &UtxoEntry { block_daa_score: 10, ..next.clone() }));
    // A continuation retains the owner but was created by op12, not by F.
    assert!(!matches(&UtxoEntry { block_daa_score: 10, ..next.clone() }, frame.payload.origin));
    assert!(!matches(&next, AcceptedOrigin { carrier_transaction: row.funding_origin.carrier_transaction, ..frame.payload.origin }));

    assert!(qualify_assignment_spend_v2(&rooted, &auth, &transaction, &[170, 10], 20).is_err(), "stale before row cannot spend twice");
    // Both debits can have the same DAA, but the continuation must
    // already exist at the selected transaction position.
    let mut follow = transaction.clone();
    follow.inputs[0].previous_outpoint = cursor;
    follow.outputs[0] = TransactionOutput::new(25, next.script_public_key.clone());
    follow.outputs[1].value = 145;
    follow.finalize();
    let mut release = auth.clone();
    release.before = rooted.clone();
    release.dues[0] = AssignmentAuthorizedDueV2 {
        source_leg: 3,
        kind: AssignmentSettlementLegV2::Refund,
        party: rooted.authorization.payer,
        recipient: rooted.authorization.refund_payload,
        amount: 25,
        receipt: auth.dues[0].receipt,
    };
    release.daa = 19;
    assert!(qualify_assignment_spend_v2(&rooted, &release, &follow, &[170, 10], 19).is_err());
    release.daa = 20;
    let second = qualify_assignment_spend_v2(&rooted, &release, &follow, &[170, 10], 20).unwrap();
    let post = |ordinal| {
        let at = AcceptedOrigin {
            carrier_transaction: NativeHash64(follow.id().as_bytes()),
            accepted_tx_ordinal: ordinal,
            ..frame.header.origin
        };
        let next_frame =
            assignment_frame_v2(row.assignment, 2, frame.header.id(), AssignmentJournalEventKindV2::Settlement, at, &payload, cap)
                .unwrap();
        second.accepted_funding_row_v2(&next_frame, &payload)
    };
    assert!(post(frame.header.origin.accepted_tx_ordinal).is_err());
    assert_eq!(post(frame.header.origin.accepted_tx_ordinal + 1).unwrap().remaining().unwrap(), 145);
    let mut wrong = frame;
    wrong.payload.origin.carrier_transaction = NativeHash64([9; 64]);
    assert!(plan.accepted_funding_row_v2(&wrong, &payload).is_err());
    assert!(plan.accepted_funding_row_v2(&frame_for(inner).unwrap(), inner).is_err());
    // The journal rejects a changed version before the funding check.
    let mut wrong_version = inner.to_vec();
    wrong_version[0] ^= 1;
    let malformed = encode_assignment_control_v2(&boundary, &wrong_version, cap).unwrap();
    assert!(matches!(frame_for(&malformed), Err(ContractError::NonCanonical)));
    // Preserve the op12 header but change the final receipt digest. Even a
    // self-consistent journal frame must match the signed transaction body.
    let mut wrong_receipt = inner.to_vec();
    *wrong_receipt.last_mut().unwrap() ^= 1;
    let wrong_payload = encode_assignment_control_v2(&boundary, &wrong_receipt, cap).unwrap();
    let wrong_frame = frame_for(&wrong_payload).unwrap();
    assert!(matches!(plan.accepted_funding_row_v2(&wrong_frame, &wrong_payload), Err(AssignmentFundsErrorV2::Payload)));
    let mut capped = auth.clone();
    capped.max_frame_bytes = payload.len() as u64 - 1;
    assert!(qualify_assignment_spend_v2(&row, &capped, &transaction, &[175, 10], 20).is_err());
    capped.max_frame_bytes += 1;
    assert!(qualify_assignment_spend_v2(&row, &capped, &transaction, &[175, 10], 20).is_ok());
}

#[test]
fn unconsumed_assignment_refund_preserves_service_and_liability_on_the_continuation() {
    let (row, mut tx, _, fixture_auth) = fixture(&[17; PUBKEY_BYTES]);
    let receipt = fixture_auth.dues[0].receipt;
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&row.authorization.refund_payload.0);
    tx.outputs = vec![TransactionOutput::new(125, spk.clone()), TransactionOutput::new(50, spk)];
    tx.finalize();
    let qualify = |tx: &Transaction| qualify_unconsumed_assignment_refund_v2(row.clone(), receipt, tx, &[175, 10], 20, 16000, 100);
    let plan = qualify(&tx).unwrap();
    assert_eq!((plan.returned_now, plan.continued_now, plan.burned_now, plan.paid_now), (125, 50, 0, 0));
    assert_eq!((plan.new.worker.remaining, plan.new.surplus.remaining), (0, 0));
    assert_eq!((plan.new.fee, plan.new.capital), (row.fee, row.capital));
    assert_eq!((plan.new.earned_service_due, plan.new.liability_floor), (5, 30));
    assert_eq!(plan.new.current_outpoint, Some(point(TransactionOutpoint::new(tx.id(), 1))));
    assert!(plan.matches_cooperative_refund_v2(&row, &tx, &[175, 10], 20));
    assert!(!plan.matches_cooperative_refund_v2(&row, &tx, &[174, 11], 20));
    assert!(!plan.matches_cooperative_refund_v2(&row, &tx, &[175, 10], 21));

    let mut wrong = tx.clone();
    wrong.outputs[0].value += 1;
    wrong.outputs[1].value -= 1;
    wrong.finalize();
    assert!(matches!(qualify(&wrong), Err(AssignmentFundsErrorV2::Output)));
    assert!(!plan.matches_cooperative_refund_v2(&row, &wrong, &[175, 10], 20));
}

#[test]
fn r1_refund_preview_must_not_spend_the_same_principal_after_an_earlier_decision() {
    let (mut row, mut tx, _, auth) = fixture(&[17; PUBKEY_BYTES]);
    let prior = Hash64::from_u64_word(79);
    let input = TransactionOutpoint::new(prior, 1);
    let receipt = auth.dues[0].receipt;
    row.current_outpoint = Some(point(input));
    row.last_settlement = Some(AcceptedMaterial { origin: origin(prior, 15), digest: Digest([11; 64]) });
    tx.inputs[0].previous_outpoint = input;
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&row.authorization.refund_payload.0);
    let preview = |f: &AssignmentFundingRow, amount, retained| {
        let mut tx = tx.clone();
        tx.outputs = vec![TransactionOutput::new(amount, spk.clone()), TransactionOutput::new(retained, spk.clone())];
        tx.finalize();
        f.validate_shape().unwrap();
        qualify_unconsumed_assignment_refund_v2(f.clone(), receipt, &tx, &[amount + retained, 10], 20, 16000, 100)
    };
    row.fee.paid = 5;
    row.fee.remaining -= 5;
    row.earned_service_due = 0;
    let allowed = preview(&row, 125, 45).unwrap();
    assert_eq!(allowed.new.fee, row.fee);
    let mut spent = row.clone();
    spent.worker.paid = 100;
    spent.worker.remaining = 0;
    spent.worker_reserve = 0;
    spent.earned_service_due = spent.fee.remaining;
    assert!(matches!(preview(&spent, 25, 45), Err(AssignmentFundsErrorV2::Due)));
    spent = row.clone();
    spent.surplus.refunded = 1;
    spent.surplus.remaining -= 1;
    assert!(matches!(preview(&spent, 124, 45), Err(AssignmentFundsErrorV2::Due)));
    spent = row.clone();
    spent.capital.refunded = 1;
    spent.capital.remaining -= 1;
    spent.liability_floor -= 1;
    assert!(matches!(preview(&spent, 125, 44), Err(AssignmentFundsErrorV2::Due)));
    assert!(preview(&row, 125, 45).is_ok());
}

#[test]
fn unused_refund_reopens_the_exact_populated_coin_and_external_fee_before_posting() {
    let (row, mut tx, entries, auth) = fixture(&[17; PUBKEY_BYTES]);
    let script = entries[0].script_public_key.clone();
    tx.outputs = [125, 50, 7].map(|value| TransactionOutput::new(value, script.clone())).to_vec();
    tx.finalize();
    let plan = qualify_unconsumed_assignment_refund_v2(row, auth.dues[0].receipt, &tx, &[175, 10], 20, 16000, 100).unwrap();
    plan.check_populated_debit_v2(&tx, &entries, 3).unwrap();
    assert!(plan.check_populated_debit_v2(&tx, &entries, 10).is_err());
    for coin in [
        UtxoEntry::new(175, script.clone(), 11, false),
        UtxoEntry::new(175, script.clone(), 10, true),
        UtxoEntry::new(175, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&[8; 64]), 10, false),
        UtxoEntry::new(174, script, 10, false),
    ] {
        let mut other = entries.clone();
        other[0] = coin;
        assert!(plan.check_populated_debit_v2(&tx, &other, 3).is_err());
    }
}

#[test]
fn unused_refund_binds_the_live_service_lock_before_external_change() {
    let (row, mut tx, entries, auth) = fixture(&[17; PUBKEY_BYTES]);
    let script = entries[0].script_public_key.clone();
    tx.outputs = [125, 50, 7].map(|value| TransactionOutput::new(value, script.clone())).to_vec();
    tx.finalize();
    let qualify =
        |tx: &Transaction| qualify_unconsumed_assignment_refund_v2(row.clone(), auth.dues[0].receipt, tx, &[175, 10], 20, 16000, 100);
    let plan = qualify(&tx).unwrap();
    assert_eq!((plan.external_fee, plan.returned_now, plan.continued_now), (3, 125, 50));
    let next = plan.new.current_outpoint.unwrap();
    assert_eq!(native_assignment_outpoint_v2(next), TransactionOutpoint::new(tx.id(), 1));
    let live = UtxoEntry::new(50, script.clone(), 20, false);
    assert!(matches_funding_continuation_v2(&tx.outputs, next.index, plan.continued_now, Some(&live)));
    assert!(!matches_funding_continuation_v2(&tx.outputs, next.index, plan.continued_now, None));
    assert!(!matches_funding_continuation_v2(&tx.outputs, 0, 125, Some(&UtxoEntry::new(125, script, 20, false))));
    tx.outputs.swap(1, 2);
    tx.finalize();
    assert!(qualify(&tx).is_err());
    assert!(!plan.matches_populated_spend_v2(&row, &tx, &[175, 10], 20));
}

#[test]
fn partial_preview_cannot_erase_other_legs_or_duplicate_a_refund_under_another_receipt() {
    let (row, mut tx, _, mut auth) = fixture(&[17; PUBKEY_BYTES]);
    let qualify =
        |tx: &Transaction, auth: &AssignmentSpendAuthorizationV2| qualify_assignment_spend_v2(&row, auth, tx, &[175, 10], 20);
    qualify(&tx, &auth).unwrap();
    for index in [0, 2] {
        let mut reduced = auth.clone();
        reduced.protected_after[index] -= 1;
        assert!(matches!(qualify(&tx, &reduced), Err(AssignmentFundsErrorV2::ProtectedFloor)));
    }

    // The original five units remain payable even after refunding unused
    // budget. The same combined output can cover two *different* tranches.
    tx.outputs[0].script_public_key = tx.outputs[1].script_public_key.clone();
    tx.finalize();
    auth.protected_after[1] = row.earned_service_due;
    let due = &mut auth.dues[0];
    due.kind = AssignmentSettlementLegV2::Refund;
    due.party = row.authorization.payer;
    due.recipient = row.authorization.refund_payload;
    due.amount = 2;
    let mut other = due.clone();
    other.amount = 3;
    other.receipt.digest = Digest([99; 64]);
    assert_eq!(due.obligation(&row).unwrap(), other.obligation(&row).unwrap());
    auth.dues.push(other);
    assert!(matches!(qualify(&tx, &auth), Err(AssignmentFundsErrorV2::Due)));
    auth.dues[1].source_leg = 3;
    auth.dues[1].receipt = auth.dues[0].receipt;
    let valid = qualify(&tx, &auth).unwrap();
    assert_eq!((valid.returned_now, valid.continued_now, valid.external_fee), (5, 170, 10));
    assert_eq!((valid.new.fee.refunded, valid.new.surplus.refunded, valid.new.earned_service_due), (2, 3, 5));
    auth.protected_after[1] = 4;
    assert!(matches!(qualify(&tx, &auth), Err(AssignmentFundsErrorV2::ProtectedFloor)));
}

#[test]
fn partial_preview_cannot_repeat_a_single_burn_across_fee_and_surplus() {
    let (row, mut tx, _, mut auth) = fixture(&[17; PUBKEY_BYTES]);
    tx.outputs.remove(0);
    tx.finalize();
    auth.protected_after[1] = row.earned_service_due;
    let due = &mut auth.dues[0];
    due.kind = AssignmentSettlementLegV2::Burn;
    due.recipient = Digest([0; 64]);
    due.amount = 2;
    let mut extra = due.clone();
    extra.amount = 3;
    extra.source_leg = 3;
    auth.dues.push(extra);
    let qualify = |auth: &AssignmentSpendAuthorizationV2| qualify_assignment_spend_v2(&row, auth, &tx, &[175, 10], 20);
    assert!(matches!(qualify(&auth), Err(AssignmentFundsErrorV2::Due)));
    auth.dues[1].receipt.digest = Digest([77; 64]);
    let valid = qualify(&auth).unwrap();
    assert_eq!((valid.burned_now, valid.continued_now, valid.external_fee), (5, 170, 10));
}

#[test]
fn tentative_plan_rejects_changed_payload_duplicate_dues_and_unsafe_debit() {
    let (row, transaction, _, auth) = fixture(&[17; PUBKEY_BYTES]);
    let mut changed = transaction.clone();
    changed.payload.push(0);
    changed.finalize();
    assert!(qualify_assignment_spend_v2(&row, &auth, &changed, &[175, 10], 20).is_err());
    let mut double = auth.clone();
    double.dues.push(double.dues[0].clone());
    assert!(qualify_assignment_spend_v2(&row, &double, &transaction, &[175, 10], 20).is_err());
    let mut worker = auth.clone();
    worker.dues[0].source_leg = 0;
    assert!(
        qualify_assignment_spend_v2(&row, &worker, &transaction, &[175, 10], 20).is_err(),
        "service cannot debit worker success reserve"
    );
    assert!(qualify_assignment_spend_v2(&row, &auth, &transaction, &[174, 10], 20).is_err());
    assert!(qualify_assignment_spend_v2(&row, &auth, &transaction, &[175, 10], 21).is_err());
}

#[path = "../../../../misaka/palw/positive-contract/tests/support/assignment.rs"]
mod assignment_fixture;

#[test]
fn archived_assignment_coin_rejects_a_conserving_but_different_initial_split() {
    let (mut funding, _, entries, _) = fixture(&[17; PUBKEY_BYTES]);
    let money = AssignmentMoneyQuoteV2 {
        fee: 20,
        capital: 30,
        usage: AssignmentPhysicalUsageV2 {
            admission_bytes: 1,
            retained_bytes: 1,
            replay_bytes: 2,
            heap_bytes: 1,
            utxo_writes: 1,
            signatures: 3,
        },
        retention_daa: 100,
        fee_schedule: assignment_fixture::d(71),
        reserve_schedule: assignment_fixture::d(72),
        physical_profile: assignment_fixture::d(73),
    };
    let mut bundle = assignment_fixture::bundle();
    bundle.terms.payer = funding.authorization.payer;
    bundle.terms.refund_payload = funding.authorization.refund_payload;
    bundle.quote = money.id();
    bundle.funding.assignment = bundle.terms.id();
    bundle.funding.quote = bundle.quote;
    bundle.funding.payer = bundle.terms.payer;
    bundle.funding.refund_payload = bundle.terms.refund_payload;
    bundle.future_case.assignment = bundle.terms.id();
    bundle.future_case.payer = bundle.terms.payer;
    bundle.future_case.refund_payload = bundle.terms.refund_payload;
    let tx = Transaction::new(
        0,
        vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(90), 0), vec![], 0, 1)],
        vec![TransactionOutput::new(funding.initial_locked, entries[0].script_public_key.clone())],
        0,
        crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        vec![1, 0, 176, 2, 0, 1, 0, 8],
    );
    funding.assignment = bundle.terms.id();
    funding.authorization = bundle.funding;
    funding.funding_origin = origin(tx.id(), 10);
    funding.reservation.origin = funding.funding_origin;
    funding.liability.origin = funding.funding_origin;
    funding.original_outpoint = point(TransactionOutpoint::new(tx.id(), 0));
    funding.current_outpoint = Some(funding.original_outpoint);
    assert_eq!(check_archived_assignment_funding_v2(&bundle, &funding, &tx, &money), Ok(()));

    funding.fee.initial -= 1;
    funding.fee.remaining -= 1;
    funding.surplus.initial += 1;
    funding.surplus.remaining += 1;
    assert!(funding.validate_shape().is_ok());
    assert_eq!(check_archived_assignment_funding_v2(&bundle, &funding, &tx, &money), Err(AssignmentFundsErrorV2::Conservation));
}

/// Build the same monetary example with a shape-valid retained Assignment.
/// The id must already be in the op12 body when its transaction id is taken.
pub(crate) fn journal_fixture()
-> (misaka_palw_positive_contract::assignment::rows::AssignmentRow, AssignmentFundingRow, Transaction, AssignmentSpendAuthorizationV2)
{
    journal_fixture_for([17; PUBKEY_BYTES])
}

pub(crate) fn journal_fixture_for(
    key: [u8; PUBKEY_BYTES],
) -> (misaka_palw_positive_contract::assignment::rows::AssignmentRow, AssignmentFundingRow, Transaction, AssignmentSpendAuthorizationV2)
{
    use assignment_fixture::{bundle, d};
    use misaka_palw_positive_contract::{
        assignment::{
            consents::{AssignmentProverConsentV2, AssignmentSourceConsentV2},
            rows::{AssignmentRow, AssignmentStatusV2},
        },
        messages::AggregateBudget,
        native::ruleset_id,
    };
    let mut b = bundle();
    b.terms.ruleset = ruleset_id(d(31), d(32));
    b.terms.payer = principal(&key);
    b.terms.refund_payload = Digest(kaspa_hashes::blake2b_512_address_payload(&key).as_bytes());
    let assignment = b.terms.id();
    let (funds, tx, _, auth) = fixture_for(&key, assignment);
    b.quote = funds.authorization.quote;
    b.funding = funds.authorization;
    b.future_case.assignment = assignment;
    b.future_case.payer = b.terms.payer;
    b.future_case.refund_payload = b.terms.refund_payload;
    let source = AssignmentSourceConsentV2 {
        version: 2,
        revision: 1,
        assignment,
        worker: b.terms.worker,
        source_catalog: b.source_catalog,
        source_policy: b.terms.source_policy,
        budget: AggregateBudget {
            rounds: 10,
            unique_source_bytes: 10,
            transmitted_bytes: 20,
            additional_work: 10,
            retained_bytes: 10,
            retention_until: 500,
            fee: 20,
            witness_attempts: 2,
        },
        service_before_daa: 450,
    };
    let prover = AssignmentProverConsentV2 {
        version: 2,
        revision: 1,
        assignment,
        prover: b.terms.prover,
        positive_policy: d(32),
        max_attempts: 2,
        max_build_work: 10,
        max_submitted_bytes: 10,
        max_retained_bytes: 10,
        retention_until_daa: 500,
        build_before_daa: 400,
        max_service_fee: 20,
        cancellation_policy: b.cancellation_policy,
    };
    b.source_consent = source.id();
    b.prover_consent = prover.id();
    let origin = funds.funding_origin;
    let row = AssignmentRow {
        bundle: b,
        source_consent: source,
        prover_consent: prover,
        origin,
        worker_key: [19; PUBKEY_BYTES],
        positive_policy: prover.positive_policy,
        assignment_policy: d(33),
        fired_rules: d(31),
        job: d(34),
        input: d(35),
        context: b.job_context,
        registered_metadata: d(36),
        status: AssignmentStatusV2::Open,
        derivation: AcceptedMaterial { origin, digest: d(40) },
        dependencies: AcceptedMaterial { origin, digest: b.terms.empty_dependencies_id() },
        reservation: funds.reservation,
        liability: funds.liability,
        last_event: origin,
        admission_material: AcceptedMaterial { origin, digest: d(84) },
    };
    row.validate_shape().unwrap();
    (row, funds, tx, auth)
}

#[test]
fn relay_keeps_the_entire_original_refund_window_before_rollback() {
    let covers = relay_covers_refund_v2;
    assert!(covers(117, 5, 100, Some(112)));
    assert!(!covers(116, 5, 100, Some(112)));
    assert!(!covers(117, 5, 100, Some(100)));
    assert!(!covers(4, 5, 0, None));
    assert!(!covers(105, 5, 100, None));
    // This pair passes the structural floor only. It cannot fund the spend.
    assert!(covers(106, 5, 100, None));
    assert!(!covers(106, 5, 100, Some(112)));
    assert!(!covers(u64::MAX, 1, u64::MAX - 1, None));
}
