//! Historical row replays only. These signed rows do not authorize new
//! Join admissions without the versioned predecessor and catalogue.
use super::*;
use crate::palw_positive_rows_v2::restore::{PositiveAuxRowsV2, validate_positive_aux_restore_v2};
use NativeRowBody as Body;
use libcrux_ml_dsa::ml_dsa_87 as ml;
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentNonceV2, AssignmentRoleV2,
        open_material::{AssignmentOpenLimitsV2, encode_assignment_open_v2},
        role_actions::{ASSIGNMENT_PROVER_JOIN_CONTEXT_V2, AssignmentProverJoinV2},
        rows::{AssignmentNonceRow, AssignmentProverFundingRow, AssignmentRoleAuthorizationV2, AssignmentRoleRow, AssignmentRow},
    },
    identity::principal,
    rows::BalanceLeg,
};

fn insert(rows: &mut PositiveAuxRowsV2, body: Body) {
    let value = NativeRowValue::new(body).unwrap();
    rows.insert((KERNEL_AUX_TABLE, value.body.key().encode()), value.encode().unwrap());
}

fn open() -> (PositiveAuxRowsV2, AssignmentRow, AssignmentRoleRow, AssignmentJournalHeadRow) {
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for;
    use AssignmentRoleV2::*;
    let (mut a, mut f, ..) = journal_fixture_for(*ml::generate_key_pair([14; 32]).verification_key.as_ref());
    let mut rows = PositiveAuxRowsV2::new();
    let t = a.bundle.terms;
    let mut incumbent = None;
    for (role, bond, seed) in [(Poster, t.poster, 14), (Worker, t.worker, 15), (Prover, t.prover, 16)] {
        let keys = ml::generate_key_pair([seed; 32]);
        let signature = *ml::sign(&keys.signing_key, &a.bundle.id().0, role.signing_context(), [seed; 32]).unwrap().as_ref();
        let r = AssignmentRoleRow {
            assignment: a.id(),
            role,
            bond,
            key: *keys.verification_key.as_ref(),
            signature,
            bundle: a.bundle.id(),
            authorization: AssignmentRoleAuthorizationV2::Initial,
            admission: a.admission_material,
            funding: (role == Poster).then_some(a.admission_material),
            lease: a.reservation,
            origin: a.origin,
            retired: false,
        };
        match role {
            Poster => f.payer_signature = signature,
            Worker => a.worker_key = r.key,
            Prover => incumbent = Some(r.clone()),
        }
        insert(&mut rows, Body::AssignmentRole(r));
    }
    insert(
        &mut rows,
        Body::AssignmentNonce(AssignmentNonceRow {
            poster: t.poster,
            nonce: AssignmentNonceV2::default().after_accepting(t.poster_nonce).unwrap(),
        }),
    );
    insert(&mut rows, Body::Assignment(a.clone()));
    insert(&mut rows, Body::AssignmentFunding(f));
    let payload =
        encode_assignment_open_v2(&[1; 17], &[2, 0, 1, 0, 8, 7], [&[7; 32], &[8; 15]], AssignmentOpenLimitsV2::within_payload(1024))
            .unwrap();
    let frame = assignment_frame_v2(a.id(), 0, Digest([0; 64]), AssignmentJournalEventKindV2::Open, a.origin, &payload, 1024).unwrap();
    let head = frame.append_to(None, t.reserve_until_daa).unwrap();
    insert(&mut rows, Body::AssignmentJournalFrame(frame));
    insert(&mut rows, Body::AssignmentJournalHead(head));
    (rows, a, incumbent.unwrap(), head)
}

fn handover(a: &AssignmentRow, current: &AssignmentRoleRow, head: AssignmentJournalHeadRow, seed: u8) -> Vec<PalwDeltaEntryV2> {
    let keys = ml::generate_key_pair([seed; 32]);
    let key = *keys.verification_key.as_ref();
    let origin = AcceptedOrigin {
        carrier_transaction: NativeHash64([seed; 64]),
        accepted_tx_ordinal: head.origin.accepted_tx_ordinal + 1,
        ..head.origin
    };
    let event = AcceptedMaterial { origin, digest: Digest([seed; 64]) };
    let prover = NativeOutpoint { transaction: NativeHash64([seed + 50; 64]), index: 1 };
    let coin = NativeOutpoint { transaction: origin.carrier_transaction, index: 0 };
    let consent = AssignmentProverJoinV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        original_bundle: a.bundle.id(),
        case: None,
        prover,
        payer: principal(&key),
        funding_output_index: 0,
        max_fee: 5,
        max_capital: 10,
        max_locked: 20,
        max_attempts: 1,
        max_build_work: 10,
        max_submitted_bytes: 10,
        max_retained_bytes: 10,
        admission_before_daa: 100,
        service_before_daa: 150,
        retention_until_daa: a.bundle.terms.reserve_until_daa,
        cancellation_policy: a.bundle.cancellation_policy,
    };
    let signature = *ml::sign(&keys.signing_key, &consent.id().0, ASSIGNMENT_PROVER_JOIN_CONTEXT_V2, [seed; 32]).unwrap().as_ref();
    let role = AssignmentRoleRow {
        assignment: a.id(),
        role: AssignmentRoleV2::Prover,
        bond: prover,
        key,
        signature,
        bundle: a.bundle.id(),
        authorization: AssignmentRoleAuthorizationV2::Joined(consent),
        admission: event,
        funding: Some(AcceptedMaterial { origin, digest: consent.id() }),
        lease: event,
        origin,
        retired: false,
    };
    let leg = |n| BalanceLeg { initial: n, remaining: n, paid: 0, refunded: 0, burned: 0 };
    let f = AssignmentProverFundingRow {
        assignment: a.id(),
        consent,
        payer_key: key,
        payer_signature: signature,
        funding_origin: origin,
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
    let payload = borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
        version: 2,
        revision: 1,
        operation: PositiveAssignmentNativeOperationV2::JoinAssignmentProver { consent, signature },
    })
    .unwrap();
    let frame = assignment_frame_v2(
        a.id(),
        head.next_ordinal,
        head.last_frame,
        AssignmentJournalEventKindV2::JoinProver,
        origin,
        &payload,
        16384,
    )
    .unwrap();
    let tail = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    vec![
        write(Some(Body::Assignment(a.clone())), Body::Assignment(AssignmentRow { last_event: origin, ..a.clone() })),
        write(
            Some(Body::AssignmentRole(current.clone())),
            Body::AssignmentRole(AssignmentRoleRow { retired: true, ..current.clone() }),
        ),
        write(None, Body::AssignmentRole(role)),
        write(None, Body::AssignmentProverFunding(f)),
        write(None, Body::AssignmentJournalFrame(frame)),
        write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(tail)),
    ]
}

fn edit(rows: &mut PositiveAuxRowsV2, key: NativeRowKey, change: impl FnOnce(&mut Body)) {
    let bytes = key.encode();
    let mut row = NativeRowValue::decode(&bytes, &rows[&(KERNEL_AUX_TABLE, bytes.clone())]).unwrap();
    change(&mut row.body);
    insert(rows, row.body);
}

#[test]
fn restore_authenticates_each_role_once_and_checks_both_funding_copies() {
    let (mut rows, a, prior, head) = open();
    let check = |rows: &PositiveAuxRowsV2| validate_positive_aux_restore_v2(rows).map(|r| r.signature_checks);
    assert_eq!(check(&rows).unwrap(), 3);
    let delta = handover(&a, &prior, head, 31);
    for e in delta {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(after) } = e else { panic!() };
        assert_eq!(rows.insert((table, key), after), old);
    }
    assert_eq!(check(&rows).unwrap(), 4);
    let poster = NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Poster, bond: a.bundle.terms.poster };
    let prover = NativeOutpoint { transaction: NativeHash64([81; 64]), index: 1 };
    let joined = NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Prover, bond: prover };
    for (account, role) in [
        (NativeRowKey::AssignmentFunding(a.id()), poster),
        (NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover }, joined),
    ] {
        let mut copy = rows.clone();
        edit(&mut copy, account, |row| match row {
            Body::AssignmentFunding(f) => f.payer_signature[0] ^= 1,
            Body::AssignmentProverFunding(f) => f.payer_signature[0] ^= 1,
            _ => panic!(),
        });
        assert!(check(&copy).is_err());
        // Making the two images agree still requires a real signature.
        edit(&mut copy, role, |row| {
            let Body::AssignmentRole(r) = row else { panic!() };
            r.signature[0] ^= 1;
        });
        assert!(check(&copy).is_err());
        copy.remove(&(KERNEL_AUX_TABLE, role.encode()));
        assert!(check(&copy).is_err());
    }
    let mut copy = rows.clone();
    edit(&mut copy, poster, |row| {
        let Body::AssignmentRole(r) = row else { panic!() };
        r.retired = true;
    });
    assert!(check(&copy).is_err());
    assert_eq!(check(&rows).unwrap(), 4);
}

fn parent(rows: PositiveAuxRowsV2) -> PalwChainStateV2 {
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(PalwKernelRouteStateV1::new(
        palw_kernel_route_policy_v1(Hash64::from_u64_word(7), Hash64::from_u64_word(8)),
        None,
        misaka_palw_kernel::rows::LedgerScalarsV1::default(),
    ));
    for ((table, key), value) in rows {
        let entry = PalwDeltaEntryV2::KernelRouteRow { table, key, old: None, new: Some(value) };
        apply_delta_entry(&mut state, &entry, false).unwrap();
    }
    state
}

fn mutate(entry: &mut PalwDeltaEntryV2, change: impl FnOnce(&mut Body)) {
    let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = entry else { panic!() };
    let mut row = NativeRowValue::decode(key, raw).unwrap();
    change(&mut row.body);
    *raw = row.encode().unwrap();
}

fn point(at: AcceptedOrigin) -> PalwBlockContextV2 {
    PalwBlockContextV2 {
        block: Hash64::from_bytes(at.accepting_block.0),
        daa_score: at.accepted_daa,
        blue_score: at.accepted_blue_score,
        subsidy: 0,
    }
}

#[test]
fn join_replay_preserves_retired_duties_and_requires_the_entire_signed_transition() {
    use crate::palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2};
    let (rows, a, prior, head) = open();
    let state = parent(rows);
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let delta = PalwStateDeltaV2 { point: point(a.origin), entries: handover(&a, &prior, head, 31) };
    let n = delta.entries.len();
    let prefix = |i| apply_delta_prefix_v2(&state, &delta, i, &params);
    assert_eq!(prefix(0).unwrap().state_root(), state.state_root());
    for i in 1..n {
        assert!(prefix(i).is_err(), "cut through handover at {i}");
        let mut missing = delta.clone();
        missing.entries.remove(i);
        assert!(check_delta(&missing).is_err());
    }
    let next = apply_delta_v2(&state, &delta, &params).unwrap();
    assert_eq!(prefix(n).unwrap().state_root(), next.state_root());
    assert_eq!(validate_positive_aux_restore_v2(&next.kernel_route.as_ref().unwrap().aux).unwrap().signature_checks, 4);
    let undo = revert_delta_v2(&next, &delta, &params).unwrap();
    assert_eq!(undo.state_root(), state.state_root());
    assert_eq!(apply_delta_v2(&undo, &delta, &params).unwrap().state_root(), next.state_root());
    let mut changed = delta.clone();
    mutate(&mut changed.entries[1], |r| {
        let Body::AssignmentRole(r) = r else { panic!() };
        r.lease.digest.0[0] ^= 1;
    });
    assert!(check_delta(&changed).is_err());
    let mut replaced = delta.clone();
    mutate(&mut replaced.entries[2], |r| {
        let Body::AssignmentRole(r) = r else { panic!() };
        r.signature[0] ^= 1;
    });
    assert!(check_delta(&replaced).is_err());
    mutate(&mut replaced.entries[3], |r| {
        let Body::AssignmentProverFunding(f) = r else { panic!() };
        f.payer_signature[0] ^= 1;
    });
    assert!(apply_delta_v2(&state, &replaced, &params).is_err());
    let mut orphan = state.clone();
    let k = NativeRowKey::AssignmentJournalFrame { assignment: a.id(), ordinal: 0 };
    orphan.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, k.encode()));
    assert!(apply_delta_v2(&orphan, &delta, &params).is_err());
}

#[test]
fn unused_close_replays_only_on_its_original_side_of_the_result_cutoff() {
    use AssignmentJournalEventKindV2::{Cancel, Expire};
    let (rows, a, _, head) = open();
    let cutoff = a.bundle.terms.result_before_daa;
    for (kind, op, status) in [(Cancel, 10u8, AssignmentStatusV2::Cancelled), (Expire, 11, AssignmentStatusV2::ExpiredUnconsumed)] {
        for now in [cutoff - 1, cutoff, cutoff + 1] {
            let at = AcceptedOrigin {
                accepting_block: NativeHash64([66; 64]),
                carrier_block: NativeHash64([67; 64]),
                carrier_transaction: NativeHash64([68; 64]),
                accepted_daa: now,
                accepted_blue_score: a.origin.accepted_blue_score + 1,
                ..a.origin
            };
            let frame = assignment_frame_v2(a.id(), 1, head.last_frame, kind, at, &[2, 0, 1, 0, op], 1024).unwrap();
            let tail = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
            let changed = AssignmentRow { status, last_event: at, ..a.clone() };
            let mut restored = rows.clone();
            insert(&mut restored, Body::Assignment(changed.clone()));
            insert(&mut restored, Body::AssignmentJournalFrame(frame));
            insert(&mut restored, Body::AssignmentJournalHead(tail));
            let mut delta = PalwStateDeltaV2 {
                point: point(at),
                entries: vec![
                    write(Some(Body::Assignment(a.clone())), Body::Assignment(changed)),
                    write(None, Body::AssignmentJournalFrame(frame)),
                    write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(tail)),
                ],
            };
            let valid = (kind == Cancel) == (now < cutoff);
            assert_eq!(check_delta(&delta).is_ok(), valid);
            assert_eq!(validate_positive_aux_restore_v2(&restored).is_ok(), valid);
            delta.entries.pop();
            assert!(check_delta(&delta).is_err());
        }
    }
}
