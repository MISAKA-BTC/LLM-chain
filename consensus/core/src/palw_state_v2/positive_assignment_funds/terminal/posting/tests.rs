//! Exercise the native row writer, not an activation or a synthesized
//! admission. The original keys here are fixture keys, not signatures.
use super::*;
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_positive_assignment_funds_v2::{SelectedFundingV2, native_assignment_outpoint_v2, tentative_tests::journal_fixture},
    tx::UtxoEntry,
};
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentRoleV2,
        rows::{AssignmentRoleAuthorizationV2, AssignmentRoleRow, AssignmentUseRow},
    },
    identity::SIGNATURE_BYTES,
    messages::SourceKind,
    rows::{AcceptedOrigin, NativeHash64},
};

fn state() -> PalwChainStateV2 {
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(PalwKernelRouteStateV1::new(
        palw_kernel_route_policy_v1(Hash64::from_u64_word(7), Hash64::from_u64_word(8)),
        None,
        misaka_palw_kernel::rows::LedgerScalarsV1::default(),
    ));
    state
}
fn params() -> PalwStateParamsV2 {
    PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_settlement_once_from(Some(0))
}
fn at(start: AcceptedOrigin, n: u8) -> AcceptedMaterial {
    source_material(AcceptedOrigin {
        accepted_tx_ordinal: n.into(),
        carrier_transaction: NativeHash64([n; 64]),
        event_ordinal: 0,
        ..start
    })
    .unwrap()
}
fn prepare(a: &Account<'_>, worker: PrincipalId) -> batch::Full {
    let issued = Issued::new();
    let payments = vec![a.distributions(&issued).unwrap()];
    let frozen = batch::Frozen { issued: vec![issued], payments, ordinals: batch::Ordinals::default(), worker };
    frozen.replay(std::slice::from_ref(a), &[], Some((0, at(a.close.origin, 22).origin)), &BTreeMap::new()).unwrap().next.unwrap()
}

// Round-trip the actual native archive type. Locate the original
// transaction without giving the loader its interval or payment lines.
fn reopen_delta(b: &TransitionBuilder<'_>, from: usize, account: &Account<'_>, slot: &batch::Full, changes: &Changes) {
    let point = PalwBlockContextV2 {
        block: Hash64::from_bytes(slot.origin.accepting_block.0),
        daa_score: slot.origin.accepted_daa,
        blue_score: slot.origin.accepted_blue_score,
        subsidy: 0,
    };
    // Each A, C and J below starts with no earlier service payment.
    // Compare the pre-debit reservation to the actual native writer image.
    let services: Vec<_> = account.service.iter().map(|u| (*u, false)).collect();
    let boundary = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: slot.assignment,
        origin: slot.origin,
        selected_parent: NativeHash64([1; 64]),
        pre_event_root: Digest([2; 64]),
        before_delta_end: from as u64,
        populated_inputs: Digest([3; 64]),
        input_count: 1,
        fee: 1,
    };
    let end = b.entries.len() as u64;
    let image = record::Posted::from_checkpoint(slot.clone(), boundary, end).unwrap();
    assert!(record::Posted::from_checkpoint(slot.clone(), boundary, end - 1).is_none());
    assert!(record::Posted::from_checkpoint(slot.clone(), boundary, end + 1).is_none());
    let another = AcceptedOrigin { accepted_tx_ordinal: slot.origin.accepted_tx_ordinal + 1, ..slot.origin };
    assert!(record::Posted::from_checkpoint(slot.clone(), AssignmentControlBoundaryV2 { origin: another, ..boundary }, end).is_none());
    assert_eq!(record::posted_extent(account, &slot.payment, &services), Some(borsh::object_length(&image).unwrap() as u64));
    let original = PalwStateDeltaV2 { point, entries: b.entries.clone() };
    let raw = borsh::to_vec(&original).unwrap();
    let mut delta: PalwStateDeltaV2 = borsh::from_slice(&raw).unwrap();
    assert_eq!(changes.locate(slot, &delta), Some(from..b.entries.len()));
    assert_eq!(record::paid_origin(account, changes.before.clone(), changes.after.clone()), Some(Some(slot.origin)));
    let end = delta.entries.len();
    if let NativeRowBody::Funding(f) = &changes.before {
        for key in [NativeRowKey::Case(f.consent.case), NativeRowKey::JournalHead(f.consent.case)] {
            let encoded = key.encode();
            let insert = delta.entries[..from]
                .iter()
                .find(|row| matches!(row, PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. } if key == &encoded))
                .unwrap()
                .clone();
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = insert.clone() else { unreachable!() };
            delta.entries.push(PalwDeltaEntryV2::KernelRouteRow { table, key, old: new, new: old });
            delta.entries.push(insert);
            assert!(changes.locate(slot, &delta).is_none());
            delta.entries.truncate(end);
        }
    }
    if !changes.responses.is_empty() {
        let response = delta.entries[from..end]
            .iter()
            .find(|e| matches!(e, PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, .. }))
            .unwrap()
            .clone();
        assert_ne!(response, delta.entries[end - 1]);
        delta.entries.push(response);
        assert!(changes.locate(slot, &delta).is_none());
        delta.entries.truncate(end);
    }
    delta.entries.push(delta.entries[from].clone());
    assert!(changes.locate(slot, &delta).is_none());
    delta.entries.truncate(end);
    delta.entries.push(delta.entries[end - 1].clone());
    assert!(changes.locate(slot, &delta).is_none());
    delta.entries.truncate(end);
    delta.point.daa_score += 1;
    assert!(changes.locate(slot, &delta).is_none());
    delta.point = point;
    delta.entries.swap(from, from + 1);
    assert!(changes.locate(slot, &delta).is_none());
    delta.entries.swap(from, from + 1);
    delta.entries.pop();
    assert!(changes.locate(slot, &delta).is_none());
}

// Use the actual paid prefix and the literal transaction/input DATA.
// The fixture supplies no versioned Open or permission for r1 acceptance.
fn check_poster_archive(
    prefix: &PalwChainStateV2,
    tx: &Transaction,
    account: &Account<'_>,
    slot: &batch::Full,
    entries: &[PalwDeltaEntryV2],
    start: usize,
) {
    use crate::palw_native_resource_v1::{NativeChainStateV1, reserve_native_pending_requests_v1};
    let script = tx.outputs[1].script_public_key.clone();
    let inputs = vec![UtxoEntry::new(175, script.clone(), 10, false), UtxoEntry::new(10, script, 10, false)];
    let parent = Hash64::from_u64_word(15);
    let root = prefix.state_root();
    let boundary =
        AssignmentControlBoundaryV2::from_actual_data_v2(slot.assignment, slot.origin, parent, root, start, &inputs, 10).unwrap();
    let owner = std::sync::Arc::new(NativeChainStateV1::try_from_clone_v1(prefix).unwrap());
    let reserve = |n: usize| reserve_native_pending_requests_v1(n as u64).unwrap().unwrap();
    let carrier = NativeAcceptedCaseCarriageV2::from_native_history_v2(
        tx.clone(),
        reserve(std::mem::size_of::<Transaction>()),
        inputs,
        10,
        slot.origin,
        parent,
        reserve(std::mem::size_of::<NativeAcceptedCaseCarriageV2>()),
    )
    .unwrap()
    .with_native_prefix_state_v2(owner, root)
    .unwrap();
    let delta = PalwStateDeltaV2 {
        point: PalwBlockContextV2 {
            block: Hash64::from_bytes(slot.origin.accepting_block.0),
            daa_score: slot.origin.accepted_daa,
            blue_score: slot.origin.accepted_blue_score,
            subsidy: 0,
        },
        entries: entries.to_vec(),
    };
    let interval = start..entries.len();
    let live = record::Posted::from_live_prefix(slot.clone(), boundary, root, start).unwrap();
    let cold = record::Posted::from_checkpoint(slot.clone(), boundary, interval.end as u64).unwrap();
    let forward = record::Posted::from_accepted(slot.clone(), account, &carrier, &delta).unwrap();
    // The same native prefix must seed a private writer for both sorts of
    // recovery. It may not inherit the tip or copy unrelated block entries.
    let params = params();
    let rules =
        PalwOrderedReplayRulesV1 { unavailable_abstains: true, capability_bound: true, uncertified_weightless: true, da_court: true };
    let extras = PalwTransitionExtrasV1::default();
    let heap = crate::palw_native_resource_v1::native_delta_replay_requests_v1(prefix, &delta).unwrap().checked_mul(2).unwrap();
    let expected = &entries[interval.clone()];
    for original in [&forward, &cold] {
        let spend = record::Spend { carrier: &carrier, delta: &delta, original };
        assert!(archive::replay_builder(&spend, &params, rules, &extras, heap - 1).is_err());
        let mut replay = archive::replay_builder(&spend, &params, rules, &extras, heap).unwrap();
        assert_eq!(&replay.state, prefix);
        assert!(replay.entries.is_empty());
        let changes = account.changes(&replay.state, slot).unwrap();
        changes.write_verified(&mut replay, slot, expected, |s| s != prefix).unwrap();
        assert_eq!(replay.entries.as_slice(), expected);
        assert_eq!(carrier.prefix_state().unwrap(), prefix);
        assert!(changes.write_verified(&mut replay, slot, expected, |_| true).is_err());
        changes.undo(&mut replay, slot, expected).unwrap();
        assert_eq!(&replay.state, prefix);
        assert_eq!(carrier.prefix_state().unwrap(), prefix);
    }
    assert_eq!(borsh::to_vec(&live).unwrap(), borsh::to_vec(&cold).unwrap());
    assert_eq!(borsh::to_vec(&cold).unwrap(), borsh::to_vec(&forward).unwrap());
    assert!(record::Posted::from_live_prefix(slot.clone(), boundary, root, start + 1).is_none());
    assert!(record::Posted::from_live_prefix(slot.clone(), boundary, Hash64::from_u64_word(99), start).is_none());
    let mut changed = delta.clone();
    changed.entries.swap(interval.start, interval.start + 1);
    assert!(record::Posted::from_accepted(slot.clone(), account, &carrier, &changed).is_none());
    let matches = |boundary| {
        let original = record::Posted { slot: slot.clone(), boundary, interval: interval.clone() };
        let spend = record::Spend { carrier: &carrier, delta: &delta, original: &original };
        spend.check(slot, &interval)
    };
    assert_eq!(matches(boundary), Some(()));
    assert!(matches(AssignmentControlBoundaryV2 { revision: 0, ..boundary }).is_none());
    assert!(matches(AssignmentControlBoundaryV2 { before_delta_end: start as u64 + 1, ..boundary }).is_none());
    assert!(matches(AssignmentControlBoundaryV2 { pre_event_root: Digest([4; 64]), ..boundary }).is_none());
    assert!(matches(AssignmentControlBoundaryV2 { populated_inputs: Digest([5; 64]), ..boundary }).is_none());
    assert!(matches(AssignmentControlBoundaryV2 { selected_parent: NativeHash64([6; 64]), ..boundary }).is_none());
    assert!(matches(AssignmentControlBoundaryV2 { fee: 9, ..boundary }).is_none());
}

#[test]
fn full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance() {
    let (a, f, tx, auth) = journal_fixture();
    let params = params();
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&state(), &params, false, false, false, false, &extras);
    b.write_assignment_aux_v2(NativeRowBody::Assignment(a.clone())).unwrap();
    b.write_assignment_aux_v2(NativeRowBody::AssignmentRole(worker(&a))).unwrap();
    b.write_assignment_aux_v2(NativeRowBody::AssignmentFunding(f.clone())).unwrap();
    let due = &auth.dues[0];
    let unit = Unit {
        account: f.original_outpoint,
        purpose: 0,
        id: due.receipt.digest,
        party: due.party,
        recipient: due.recipient,
        amount: due.amount,
        proof: due.receipt,
        position: 1,
    };
    let account = Account {
        assignment: a.id(),
        purpose: Purpose::PosterA,
        original: f.original_outpoint,
        current: f.original_outpoint,
        contract: a.bundle.id(),
        reservation: f.reservation,
        liability: f.liability,
        owner: f.authorization.payer,
        refund: f.authorization.refund_payload,
        initial: f.initial_locked,
        legs: [f.worker, f.fee, f.capital, f.surplus],
        service: std::slice::from_ref(&unit),
        burn: [0; 4],
        outcome: Outcome::Failure,
        close: at(a.origin, 20),
    };
    let mut slot = prepare(&account, unit.party);
    slot.origin.carrier_transaction = NativeHash64(tx.id().as_bytes());
    assert_eq!(slot.payment.outputs, vec![(unit.recipient, tx.outputs[0].value), (account.refund, tx.outputs[1].value)]);
    let changes = account.changes(&b.state, &slot).unwrap();
    let original = b.state.clone();
    let origins = |s: &PalwChainStateV2| record::payments(std::slice::from_ref(&account), &original, s);
    assert_eq!(origins(&b.state), Some(vec![]));
    let prior = b.state.state_root();
    let from = b.entries.len();
    let last = slot.lines.last().unwrap();
    let save = b.try_checkpoint().unwrap();
    b.write_assignment_once_v2(last.obligation, slot.input, last.amount, slot.origin.accepted_daa).unwrap();
    let collision = b.state.state_root();
    assert!(changes.write(&mut b, &slot).is_err());
    assert_eq!(collision, b.state.state_root());
    assert_eq!(b.entries.len(), from + 1);
    b.restore(save);
    let script = tx.outputs[1].script_public_key.clone();
    let inputs = [UtxoEntry::new(175, script.clone(), 10, false), UtxoEntry::new(10, script, 10, false)];
    let boundary = AssignmentControlBoundaryV2::from_actual_data_v2(
        slot.assignment,
        slot.origin,
        Hash64::from_u64_word(15),
        prior,
        from,
        &inputs,
        10,
    )
    .unwrap();
    let mut posted = record::Posted::from_live_prefix(slot.clone(), boundary, prior, from).unwrap();
    posted.interval.end += 1;
    assert!(changes.write_posted(&mut b, &posted).is_err());
    assert_eq!(b.state.state_root(), prior);
    assert_eq!(b.entries.len(), from);
    assert_eq!(origins(&b.state), Some(vec![]));
    posted.interval.end -= 1;
    changes.write_posted(&mut b, &posted).unwrap();
    assert_eq!(posted.interval, from..b.entries.len());
    reopen_delta(&b, from, &account, &slot, &changes);
    check_poster_archive(&original, &tx, &account, &slot, &b.entries, from);
    let paid = b.state.state_root();
    assert_eq!(origins(&b.state), Some(vec![(account.original, slot.origin)]));
    let forward = b.entries[from..].to_vec();
    assert_eq!(forward.len(), slot.lines.len() + 1);
    assert!(account.changes(&b.state, &slot).is_none());
    let mut shifted = forward.clone();
    shifted.swap(0, 1);
    assert!(changes.undo(&mut b, &slot, &shifted).is_err());
    assert_eq!(b.state.state_root(), paid);
    let save = b.try_checkpoint().unwrap();
    let NativeRowBody::AssignmentFunding(mut forged) = changes.after.clone() else { unreachable!() };
    forged.last_settlement.as_mut().unwrap().digest.0[0] ^= 1;
    b.write_assignment_aux_v2(NativeRowBody::AssignmentFunding(forged)).unwrap();
    assert!(origins(&b.state).is_none());
    assert!(changes.undo(&mut b, &slot, &forward).is_err());
    b.restore(save);
    changes.undo(&mut b, &slot, &forward).unwrap();
    assert_eq!(prior, b.state.state_root());
    assert_eq!(origins(&b.state), Some(vec![]));
    let point = PalwBlockContextV2 {
        block: Hash64::from_bytes(slot.origin.accepting_block.0),
        daa_score: slot.origin.accepted_daa,
        blue_score: slot.origin.accepted_blue_score,
        subsidy: 0,
    };
    let mut delta = PalwStateDeltaV2 { point, entries: forward.clone() };
    let n = forward.len();
    delta.entries.push(forward[0].clone());
    let archived = record::interval(&delta, slot.origin, 0..n).unwrap();
    let old_len = b.entries.len();
    assert!(record::interval(&delta, slot.origin, n..n).is_none());
    assert!(record::interval(&delta, slot.origin, 0..n + 2).is_none());
    assert!(record::interval(&delta, AcceptedOrigin { accepted_blue_score: point.blue_score + 1, ..slot.origin }, 0..n).is_none());
    let changes = account.changes(&b.state, &slot).unwrap();
    for invalid in [&delta.entries[1..], &delta.entries[..n - 1], &delta.entries[..]] {
        assert!(changes.write_verified(&mut b, &slot, invalid, |_| true).is_err());
    }
    assert!(changes.write_verified(&mut b, &slot, archived, |s| s.state_root() == prior).is_err());
    assert_eq!(prior, b.state.state_root());
    assert_eq!(old_len, b.entries.len());
    changes.write_verified(&mut b, &slot, archived, |s| s.state_root() == paid).unwrap();
    assert_eq!(&b.entries[old_len..], archived);
    assert_eq!(paid, b.state.state_root());
    assert_eq!(origins(&b.state), Some(vec![(account.original, slot.origin)]));
}

fn worker(a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow) -> AssignmentRoleRow {
    let id = a.id();
    AssignmentRoleRow {
        assignment: id,
        role: AssignmentRoleV2::Worker,
        bond: a.bundle.terms.worker,
        key: a.worker_key,
        signature: [0; SIGNATURE_BYTES],
        bundle: a.bundle.id(),
        authorization: AssignmentRoleAuthorizationV2::Initial,
        admission: a.admission_material,
        funding: None,
        lease: a.reservation,
        origin: a.origin,
        retired: false,
    }
}

#[test]
fn full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts() {
    case_interval(true);
}

#[test]
fn full_case_refund_only_requires_an_intact_selected_journal_and_all_original_legs() {
    case_interval(false);
}

fn case_interval(with_responses: bool) {
    let (mut a, ..) = journal_fixture();
    let (_, mut result, mut case, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle_with_refund(10, true);
    a.status = misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2::Consumed { case: case.case, result: case.result };
    result.role_assignment = AcceptedMaterial { origin: a.origin, digest: a.id().0 };
    let head = misaka_palw_positive_contract::rows::JournalHeadRow {
        case: case.case,
        sequence: 9,
        previous: Digest([41; 64]),
        head: Digest([42; 64]),
        history: at(f.funding_origin, 9),
    };
    case.last_event = head.history.origin;
    f.last_settlement = None;
    let id = a.id();
    let params = params();
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&state(), &params, false, false, false, false, &extras);
    let worker = worker(&a);
    let used = AssignmentUseRow {
        assignment: id,
        case: case.case,
        result: case.result,
        origin: f.funding_origin,
        binding: AcceptedMaterial { origin: f.funding_origin, digest: Digest([12; 64]) },
    };
    for body in [
        NativeRowBody::Assignment(a),
        NativeRowBody::AssignmentRole(worker.clone()),
        NativeRowBody::AssignmentUse(used),
        NativeRowBody::Result(result),
        NativeRowBody::JournalHead(head),
        NativeRowBody::Case(case),
        NativeRowBody::Funding(f.clone()),
    ] {
        b.write_assignment_aux_v2(body).unwrap()
    }
    let (party, recipient) = fixed_provider(&b.state.kernel_route_state_v1().unwrap().aux, id).unwrap();
    let mut units = Vec::new();
    if with_responses {
        b.write_assignment_aux_v2(NativeRowBody::SourceUnion(misaka_palw_positive_contract::rows::SourceUnionRow {
            case: case.case,
            kind: SourceKind::Input,
            source: Digest([33; 64]),
            source_units: 3,
            requested_units: 2,
            completed_units: 2,
            union: at(used.origin, 6),
        }))
        .unwrap();
        for (n, unit) in [(7, 2), (8, 1)] {
            let response = at(used.origin, n);
            let row = ServiceReceiptRow {
                case: case.case,
                result: case.result,
                kind: SourceKind::Input,
                source: Digest([33; 64]),
                unit,
                duty: at(used.origin, 6),
                response,
                provider: party,
                bytes: 32,
                additional_work: 1,
                settlement: None,
            };
            b.write_assignment_aux_v2(NativeRowBody::ServiceReceipt(row)).unwrap();
            units.push(Unit {
                account: f.original_outpoint,
                purpose: prior::FIRST_RESPONSE,
                id: response.digest,
                party,
                recipient,
                amount: 3,
                proof: response,
                position: n.into(),
            });
        }
    }
    let empty = BalanceLeg { initial: 0, remaining: 0, burned: 0, paid: 0, refunded: 0 };
    let account = Account {
        assignment: id,
        purpose: Purpose::CaseC,
        original: f.original_outpoint,
        current: f.original_outpoint,
        contract: f.consent.id().0,
        reservation: case.reservation,
        liability: f.liability,
        owner: f.consent.payer,
        refund: f.consent.refund_payload,
        initial: f.initial_locked,
        legs: [empty, f.fee, f.capital, f.surplus],
        service: &units,
        burn: [0; 4],
        outcome: Outcome::Failure,
        close: at(used.origin, 20),
    };
    let slot = prepare(&account, party);
    if !with_responses {
        assert_eq!(slot.payment.outputs, vec![(account.refund, 35)]);
        let changes = account.changes(&b.state, &slot).unwrap();
        let prefix = b.state.clone();
        let first = b.entries.len();
        changes.write(&mut b, &slot).unwrap();
        reopen_delta(&b, first, &account, &slot, &changes);
        let entries = b.entries[first..].to_vec();
        assert_eq!(entries.len(), 4);
        assert!(payments::visit_groups(&entries, |_, _, _| Ok(())).is_err());
        let mut swapped = entries.clone();
        swapped.swap(0, 1);
        let mut altered = slot.clone();
        altered.lines.swap(0, 1);
        assert!(changes.check_entries(&altered, &swapped).is_none());
        let mut diverted = slot.clone();
        diverted.payment.outputs[0].0.0[0] ^= 1;
        assert!(changes.check_entries(&diverted, &entries).is_none());
        let checkpoint = b.try_checkpoint().unwrap();
        let mut shifted = head;
        shifted.history = slot.close;
        b.write_assignment_aux_v2(NativeRowBody::JournalHead(shifted)).unwrap();
        assert!(changes.undo(&mut b, &slot, &entries).is_err());
        b.restore(checkpoint);
        changes.undo(&mut b, &slot, &entries).unwrap();
        assert_eq!(prefix, b.state);
        changes.write_verified(&mut b, &slot, &entries, |_| true).unwrap();
        assert!(changes.write_verified(&mut b, &slot, &entries, |_| true).is_err());
        changes.undo(&mut b, &slot, &entries).unwrap();
        assert_eq!(prefix, b.state);
        return;
    }
    assert_eq!(slot.payment.outputs, vec![(recipient, 3), (recipient, 3), (account.refund, 29)]);
    let save = b.try_checkpoint().unwrap();
    let mut changed = worker;
    changed.key[0] ^= 1;
    b.write_assignment_aux_v2(NativeRowBody::AssignmentRole(changed)).unwrap();
    assert!(account.changes(&b.state, &slot).is_none());
    b.restore(save);
    let changes = account.changes(&b.state, &slot).unwrap();
    assert_eq!(changes.responses.iter().map(|(r, _)| r.unit).collect::<Vec<_>>(), [2, 1]);
    let prior = b.state.state_root();
    let from = b.entries.len();
    check_original(&b.state, f.funding_origin, &account, true);
    changes.write(&mut b, &slot).unwrap();
    check_original(&b.state, slot.origin, &account, false);
    reopen_delta(&b, from, &account, &slot, &changes);
    let forward = b.entries[from..].to_vec();
    // The shared receipt reader accepts this interval only with the
    // reconstructed slot. Appending unrelated rows cannot manufacture
    // a missing ordinary journal tail.
    changes.check_entries(&slot, &forward).unwrap();
    let mut diverted = slot.clone();
    diverted.payment.returned -= 1;
    diverted.payment.burned = 1;
    assert!(changes.check_entries(&diverted, &forward).is_none());
    let mut extended = forward.clone();
    extended.extend_from_slice(&forward[..2]);
    assert!(payments::visit_groups(&extended, |_, _, _| Ok(())).is_err());
    let mut repeated = forward.clone();
    repeated[2..4].clone_from_slice(&forward[..2]);
    assert!(changes.check_entries(&slot, &repeated).is_none());
    // Reorder every projected copy together. A matching total, party,
    // delta and paid receipt vector do not change the accepted order.
    let mut reversed_slot = slot.clone();
    reversed_slot.lines.swap(0, 1);
    let mut reversed = forward.clone();
    reversed[..4].rotate_left(2);
    let mut reversed_changes =
        Changes { before: changes.before.clone(), after: changes.after.clone(), responses: changes.responses.clone() };
    reversed_changes.responses.reverse();
    assert!(reversed_changes.check_entries(&reversed_slot, &reversed).is_none());
    let mut swapped = forward.clone();
    swapped.swap(1, 3);
    assert!(changes.undo(&mut b, &slot, &swapped).is_err());
    changes.undo(&mut b, &slot, &forward).unwrap();
    assert_eq!(prior, b.state.state_root());
    check_original(&b.state, f.funding_origin, &account, true);
    assert!(account.changes(&b.state, &slot).is_some());
}

pub(in super::super) fn retired_join() -> (
    misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    AssignmentRoleRow,
    misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
) {
    use misaka_palw_positive_contract::{
        assignment::{role_actions::AssignmentProverJoinV2, rows::AssignmentProverFundingRow},
        identity::{PUBKEY_BYTES, principal},
    };
    let (a, ..) = journal_fixture();
    let id = a.id();
    let payer_key = [77; PUBKEY_BYTES];
    let owner = principal(&payer_key);
    let event = at(a.origin, 7);
    let prover = NativeOutpoint { transaction: NativeHash64([55; 64]), index: 1 };
    let coin = NativeOutpoint { transaction: event.origin.carrier_transaction, index: 0 };
    let consent = AssignmentProverJoinV2 {
        version: 2,
        revision: 1,
        assignment: id,
        original_bundle: a.bundle.id(),
        case: None,
        prover,
        payer: owner,
        funding_output_index: 0,
        max_fee: 5,
        max_capital: 10,
        max_locked: 20,
        max_attempts: 1,
        max_build_work: 10,
        max_submitted_bytes: 10,
        max_retained_bytes: 10,
        admission_before_daa: a.origin.accepted_daa + 1,
        service_before_daa: a.origin.accepted_daa + 2,
        retention_until_daa: a.bundle.terms.reserve_until_daa,
        cancellation_policy: a.bundle.cancellation_policy,
    };
    let role = AssignmentRoleRow {
        assignment: id,
        role: AssignmentRoleV2::Prover,
        bond: prover,
        key: payer_key,
        signature: [0; SIGNATURE_BYTES],
        bundle: a.bundle.id(),
        authorization: AssignmentRoleAuthorizationV2::Joined(consent),
        admission: event,
        funding: Some(AcceptedMaterial { origin: event.origin, digest: consent.id() }),
        lease: event,
        origin: event.origin,
        retired: true,
    };
    let leg = |n| BalanceLeg { initial: n, remaining: n, paid: 0, refunded: 0, burned: 0 };
    let f = AssignmentProverFundingRow {
        assignment: id,
        consent,
        payer_key,
        payer_signature: [0; SIGNATURE_BYTES],
        funding_origin: event.origin,
        original_outpoint: coin,
        current_outpoint: Some(coin),
        initial_locked: 20,
        fee: leg(5),
        capital: leg(10),
        surplus: leg(5),
        earned_service_due: 2,
        liability_floor: 10,
        reservation: event,
        liability: event,
        last_settlement: None,
    };
    (a, role, f)
}

#[test]
fn retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer() {
    let (a, role, f) = retired_join();
    let id = a.id();
    let coin = f.original_outpoint;
    let event = role.admission;
    let consent = f.consent;
    let prover = consent.prover;
    let owner = consent.payer;
    let refund = Digest(kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes());
    let params = params();
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&state(), &params, false, false, false, false, &extras);
    for body in [
        NativeRowBody::AssignmentRole(worker(&a)),
        NativeRowBody::Assignment(a),
        NativeRowBody::AssignmentRole(role),
        NativeRowBody::AssignmentProverFunding(f.clone()),
    ] {
        b.write_assignment_aux_v2(body).unwrap();
    }
    let (party, recipient) = fixed_provider(&b.state.kernel_route_state_v1().unwrap().aux, id).unwrap();
    let unit = Unit { account: coin, purpose: 0, id: event.digest, party, recipient, amount: 2, proof: event, position: 1 };
    let account = Account {
        assignment: id,
        purpose: Purpose::ProverJoin,
        original: coin,
        current: coin,
        contract: consent.id(),
        reservation: event,
        liability: event,
        owner,
        refund,
        initial: 20,
        legs: [BalanceLeg { initial: 0, remaining: 0, paid: 0, refunded: 0, burned: 0 }, f.fee, f.capital, f.surplus],
        service: std::slice::from_ref(&unit),
        burn: [0; 4],
        outcome: Outcome::Failure,
        close: at(event.origin, 20),
    };
    let slot = prepare(&account, party);
    assert_eq!(slot.payment.outputs, vec![(recipient, 2), (refund, 18)]);
    // Exercise the posting stage after resolving the original J key, without
    // manufacturing a signed R carrier or granting admission in the fixture.
    let key = || NativeRowKey::AssignmentProverFunding { assignment: id, prover };
    let changes = account.project(&b.state, &slot, key()).unwrap();
    let redirected = Unit { party: owner, recipient: refund, ..unit };
    let wrong = Account { service: std::slice::from_ref(&redirected), ..account };
    assert!(wrong.project(&b.state, &prepare(&wrong, party), key()).is_none());
    let prior = b.state.state_root();
    let from = b.entries.len();
    check_original(&b.state, f.funding_origin, &account, true);
    changes.write(&mut b, &slot).unwrap();
    check_original(&b.state, slot.origin, &account, false);
    reopen_delta(&b, from, &account, &slot, &changes);
    let forward = b.entries[from..].to_vec();
    // A standalone J cursor mutation is never an r1 settlement.
    let delta = PalwStateDeltaV2 {
        point: PalwBlockContextV2 {
            block: Hash64::from_bytes(slot.origin.accepting_block.0),
            daa_score: slot.origin.accepted_daa,
            blue_score: slot.origin.accepted_blue_score,
            subsidy: 0,
        },
        entries: vec![forward.last().unwrap().clone()],
    };
    assert!(settlement::check_delta(&delta).is_err());
    assert!(settlement::check_prefix(&b.state, delta.point, &delta.entries).is_err());
    changes.undo(&mut b, &slot, &forward).unwrap();
    assert_eq!(prior, b.state.state_root());
    check_original(&b.state, f.funding_origin, &account, true);
}

fn selected_at(state: &PalwChainStateV2, origin: AcceptedOrigin) -> PalwChainStateV2 {
    let mut restored = state.clone();
    restored.last_point = Some(PalwBlockContextV2 {
        block: Hash64::from_bytes(origin.accepting_block.0),
        daa_score: origin.accepted_daa,
        blue_score: origin.accepted_blue_score,
        subsidy: 0,
    });
    restored
}

fn check_original(state: &PalwChainStateV2, origin: AcceptedOrigin, account: &Account<'_>, live: bool) {
    let restored = selected_at(state, origin);
    let point = native_assignment_outpoint_v2(account.original);
    let locks = SelectedFundingV2::read(&restored).unwrap();
    assert_eq!(locks.positive_case.contains_key(&point) || locks.assignment_prover.contains_key(&point), live);
    let entry = UtxoEntry::new(account.initial, p2pkh_mldsa87_spk(&account.refund.0), origin.accepted_daa, false);
    for present in [false, true] {
        let result = SelectedFundingV2::check_restored_utxos_v2(&restored, |p| {
            assert_eq!(*p, point);
            Ok(present.then(|| entry.clone()))
        });
        assert_eq!(result.is_ok(), live == present, "{result:?}");
    }
}

#[test]
fn selected_assignment_coin_requires_the_original_or_exact_paid_continuation_at_the_same_cut() {
    use crate::palw_positive_assignment_funds_v2::{qualify_assignment_spend_v2, tentative_tests::fixture};
    use misaka_palw_positive_contract::{
        assignment::{
            control_material::{ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2, encode_assignment_control_v2},
            journal::{AssignmentJournalEventKindV2, assignment_frame_v2},
        },
        identity::PUBKEY_BYTES,
    };
    use std::io;
    let (a, tx, entries, auth) = fixture(&[2; PUBKEY_BYTES]);
    let original = tx.inputs[0].previous_outpoint;
    let params = params();
    let extras = PalwTransitionExtrasV1::default();
    let mut b = TransitionBuilder::new(&state(), &params, false, false, false, false, &extras);
    b.write_assignment_aux_v2(NativeRowBody::AssignmentFunding(a.clone())).unwrap();
    let before = selected_at(&b.state, a.funding_origin);
    let check = |s: &PalwChainStateV2, coin: Option<UtxoEntry>| {
        SelectedFundingV2::check_restored_utxos_v2(s, |p| Ok(if *p == original { coin.clone() } else { None }))
    };
    let first = entries[0].clone();
    check(&before, Some(first.clone())).unwrap();
    assert!(check(&before, None).is_err());
    for wrong in [
        UtxoEntry { amount: 174, ..first.clone() },
        UtxoEntry { is_coinbase: true, ..first.clone() },
        UtxoEntry { block_daa_score: 11, ..first.clone() },
        UtxoEntry { script_public_key: p2pkh_mldsa87_spk(&[11; 64]), ..first.clone() },
    ] {
        assert_eq!(check(&before, Some(wrong)).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
    let blocked = SelectedFundingV2::check_restored_utxos_v2(&before, |_| Err(io::ErrorKind::WouldBlock.into()));
    assert_eq!(blocked.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let mut fork = before.clone();
    fork.last_point.as_mut().unwrap().block = Hash64::from_u64_word(333);
    assert!(check(&fork, Some(first.clone())).is_err());

    let plan = qualify_assignment_spend_v2(&a, &auth, &tx, &[175, 10], 20).unwrap();
    let event = AcceptedOrigin {
        accepting_block: NativeHash64([23; 64]),
        carrier_transaction: NativeHash64(tx.id().as_bytes()),
        accepted_daa: 20,
        accepted_blue_score: 20,
        ..a.funding_origin
    };
    let cap = auth.max_frame_bytes;
    let payload = encode_assignment_control_v2(&[9; ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2], &tx.payload[3..], cap).unwrap();
    let frame =
        assignment_frame_v2(a.assignment, 1, Digest([8; 64]), AssignmentJournalEventKindV2::Settlement, event, &payload, cap).unwrap();
    let paid = plan.accepted_funding_row_v2(&frame, &payload).unwrap();
    let intermediate = paid.current_outpoint.unwrap();
    let next = native_assignment_outpoint_v2(intermediate);
    let continuation = UtxoEntry::new(170, first.script_public_key.clone(), event.accepted_daa, false);
    let read = |s: &PalwChainStateV2, stale: bool| {
        SelectedFundingV2::check_restored_utxos_v2(s, |p| {
            Ok(if *p == next {
                Some(continuation.clone())
            } else if stale && *p == original {
                Some(first.clone())
            } else {
                None
            })
        })
    };
    let checkpoint = b.try_checkpoint().unwrap();
    b.write_assignment_aux_v2(NativeRowBody::AssignmentFunding(paid.clone())).unwrap();
    assert!(read(&selected_at(&b.state, event), false).is_err(), "missing original debit");
    let due = &auth.dues[0];
    let obligation = PalwSettlementObligationV1::assignment_service_v2(a.assignment, due.receipt.digest, due.party);
    b.write_assignment_once_v2(obligation, a.original_outpoint, due.amount, event.accepted_daa).unwrap();
    let after = selected_at(&b.state, event);
    read(&after, false).unwrap();
    assert!(SelectedFundingV2::read(&after).unwrap().assignment.contains_key(&next));
    for point in [original, next] {
        use crate::{palw_funded_escrow_v1::PalwFundedEscrowRowV1, palw_positive_assignment_funds_v2::AssignmentFundsErrorV2};
        let mut overlap = after.clone();
        let h = Hash64::from_u64_word;
        let escrow = PalwFundedEscrowRowV1::fresh_v1(h(1), h(2), point, 170, h(3), h(4), 10, 100, true).unwrap();
        overlap.funded_escrows.insert(escrow.contract_id, escrow);
        assert_eq!(SelectedFundingV2::read(&overlap).err(), Some(AssignmentFundsErrorV2::DuplicateLock));
        assert!(read(&overlap, false).is_err());
        overlap.funded_escrows.remove(&h(1));
        assert!(SelectedFundingV2::read(&overlap).is_ok());
        read(&overlap, false).unwrap();
    }
    // The selected tip may advance while this contract stays untouched.
    // Split the five-unit payment into independently keyed legs. Their
    // total and debit score must still describe one spend of the original.
    {
        use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementDebitV1, PalwSettlementOnceRowV1};
        let split = |first_amount, first_daa, second_amount, second_daa| {
            let mut s = after.clone();
            let tip = s.last_point.as_mut().unwrap();
            tip.blue_score += 1;
            tip.daa_score += 1;
            tip.block = Hash64::from_u64_word(91);
            let aux = &mut s.kernel_route.as_mut().unwrap().aux;
            let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec());
            let mut marker: PalwSettlementOnceRowV1 = borsh::from_slice(&aux[&key]).unwrap();
            let refund =
                PalwSettlementObligationV1::assignment_return_v2(a.assignment, a.original_outpoint, 3, a.authorization.payer, 0);
            assert_ne!(obligation.id_v1(), refund.id_v1());
            for (id, amount, daa) in [(obligation, first_amount, first_daa), (refund, second_amount, second_daa)] {
                marker.obligation = id;
                marker.amount = amount;
                marker.debit = PalwSettlementDebitV1::NativeUtxo { outpoint: original, amount };
                marker.settled_daa = daa;
                marker.validate_v1(&id.id_v1()).unwrap();
                aux.insert((PALW_SETTLEMENT_ONCE_TABLE_V1, id.id_v1().to_vec()), borsh::to_vec(&marker).unwrap());
            }
            read(&s, false)
        };
        split(2, 20, 3, 20).unwrap();
        assert!(split(2, 20, 2, 20).is_err());
        assert!(split(2, 19, 3, 19).is_err());
        assert!(split(2, 20, 4, 20).is_err());
        assert!(split(2, 19, 3, 20).is_err());
        assert!(split(2, 9, 3, 9).is_err());
        assert!(split(2, 21, 3, 21).is_err());
    }
    assert!(read(&after, true).is_err());
    assert!(check(&after, None).is_err());

    // A second debit must not resurrect the first continuation even
    // when the original is absent and the latest balance is zero.
    let closed = at(event, 22);
    let mut terminal = paid;
    for (index, leg) in [&mut terminal.worker, &mut terminal.fee, &mut terminal.capital, &mut terminal.surplus].into_iter().enumerate()
    {
        let refund =
            PalwSettlementObligationV1::assignment_return_v2(a.assignment, a.original_outpoint, index as u8, a.authorization.payer, 0);
        b.write_assignment_once_v2(refund, intermediate, leg.remaining, event.accepted_daa).unwrap();
        leg.refunded = leg.remaining;
        leg.remaining = 0;
    }
    terminal.worker_reserve = 0;
    terminal.liability_floor = 0;
    terminal.last_settlement = Some(closed);
    terminal.current_outpoint = None;
    b.write_assignment_aux_v2(NativeRowBody::AssignmentFunding(terminal)).unwrap();
    let final_state = selected_at(&b.state, closed.origin);
    check(&final_state, None).unwrap();
    // Neither a zero balance nor a missing coin proves that the
    // continuation actually paid every leg of the terminal refund.
    {
        use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementDebitV1, PalwSettlementOnceRowV1};
        let refund = PalwSettlementObligationV1::assignment_return_v2(a.assignment, a.original_outpoint, 3, a.authorization.payer, 0);
        let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, refund.id_v1().to_vec());
        let mut broken = final_state.clone();
        let raw = broken.kernel_route.as_mut().unwrap().aux.remove(&key).unwrap();
        assert!(check(&broken, None).is_err());
        let mut last: PalwSettlementOnceRowV1 = borsh::from_slice(&raw).unwrap();
        for (amount, daa) in [(24, 20), (26, 20), (25, 21)] {
            last.amount = amount;
            last.debit = PalwSettlementDebitV1::NativeUtxo { outpoint: next, amount };
            last.settled_daa = daa;
            last.validate_v1(&key.1).unwrap();
            broken.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&last).unwrap());
            let mut later = broken.clone();
            let tip = later.last_point.as_mut().unwrap();
            tip.blue_score += 2;
            tip.daa_score += 2;
            tip.block = Hash64::from_u64_word(92);
            assert!(check(&later, None).is_err());
        }
    }
    assert!(read(&final_state, false).is_err());
    b.restore(checkpoint);
    check(&selected_at(&b.state, event), Some(first.clone())).unwrap();
    assert!(read(&selected_at(&b.state, event), false).is_err());
}
