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
    open_with_retention(500)
}

fn open_with_retention(retention: u64) -> (PositiveAuxRowsV2, AssignmentRow, AssignmentRoleRow, AssignmentJournalHeadRow) {
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for;
    use AssignmentRoleV2::*;
    let (mut a, mut f, ..) = journal_fixture_for(*ml::generate_key_pair([14; 32]).verification_key.as_ref());
    a.source_consent.budget.retention_until = retention;
    a.bundle.source_consent = a.source_consent.id();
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
    signed_handover(a, current, head, seed, |_| {})
}

fn signed_handover(
    a: &AssignmentRow,
    current: &AssignmentRoleRow,
    head: AssignmentJournalHeadRow,
    seed: u8,
    tune: impl FnOnce(&mut AssignmentProverJoinV2),
) -> Vec<PalwDeltaEntryV2> {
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
    let mut consent = AssignmentProverJoinV2 {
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
    tune(&mut consent);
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
fn restored_live_coin_waits_for_its_selected_open_and_retries_without_moving_the_lock() {
    use crate::palw_positive_assignment_funds_v2::{SelectedFundingV2, native_assignment_outpoint_v2};
    use std::io;
    let (rows, a, ..) = open();
    let mut state = parent(rows);
    state.last_point = Some(point(a.origin));
    let lock = PositiveRowsV2::new(&state).assignment(a.id()).unwrap().funding;
    let original = native_assignment_outpoint_v2(lock.original_outpoint);
    let coin = crate::tx::UtxoEntry::new(
        lock.initial_locked,
        crate::mldsa87_primitives::p2pkh_mldsa87_spk(&lock.authorization.refund_payload.0),
        a.origin.accepted_daa,
        false,
    );
    let reopen = |missing| {
        let mut visits = 0;
        let result = SelectedFundingV2::check_restored_custody_v2(
            &state,
            |p| Ok((*p == original).then(|| coin.clone())),
            |row| {
                let Body::Assignment(retained) = row else { panic!() };
                assert_eq!(retained, &a);
                visits += 1;
                if missing { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) }
            },
        );
        assert_eq!(visits, 1);
        result
    };
    assert_eq!(reopen(true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    reopen(false).unwrap();
    assert_eq!(PositiveRowsV2::new(&state).assignment(a.id()).unwrap().funding, lock);
}

#[test]
fn restore_and_selected_locks_reject_lower_floors_without_a_corresponding_debit() {
    use crate::palw_positive_assignment_funds_v2::SelectedFundingV2;
    let (mut rows, a, prior, head) = open();
    for entry in handover(&a, &prior, head, 31) {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(after) } = entry else { panic!() };
        assert_eq!(rows.insert((table, key), after), old);
    }
    validate_positive_aux_restore_v2(&rows).unwrap();
    let mut state = parent(rows.clone());
    SelectedFundingV2::read(&state).unwrap();
    let poster = NativeRowKey::AssignmentFunding(a.id());
    let prover = NativeOutpoint { transaction: NativeHash64([81; 64]), index: 1 };
    let join = NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover };
    for (key, worker) in [(poster, true), (poster, false), (join, false)] {
        let mut changed = rows.clone();
        edit(&mut changed, key, |row| match row {
            Body::AssignmentFunding(f) if worker => f.worker_reserve -= 1,
            Body::AssignmentFunding(f) => f.liability_floor -= 1,
            Body::AssignmentProverFunding(f) => f.liability_floor -= 1,
            _ => panic!(),
        });
        assert!(validate_positive_aux_restore_v2(&changed).is_err());
        state.kernel_route.as_mut().unwrap().aux = changed;
        assert!(SelectedFundingV2::read(&state).is_err());
        if key == poster {
            assert!(PositiveRowsV2::new(&state).assignment(a.id()).is_err());
        }
    }
    state.kernel_route.as_mut().unwrap().aux = rows;
    SelectedFundingV2::read(&state).unwrap();
    PositiveRowsV2::new(&state).assignment(a.id()).unwrap();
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

fn initial_delta() -> (PalwChainStateV2, PalwStateDeltaV2, AssignmentRow) {
    use AssignmentRoleV2::*;
    let (mut rows, a, ..) = open();
    let id = a.id();
    let t = a.bundle.terms;
    // The common handover fixture already has a service accrual.
    // At initial r1 acceptance there is no paid or accrued service.
    edit(&mut rows, NativeRowKey::AssignmentFunding(id), |body| {
        let Body::AssignmentFunding(f) = body else { panic!() };
        f.earned_service_due = 0;
    });
    let keys = [
        NativeRowKey::AssignmentNonce(t.poster),
        NativeRowKey::Assignment(id),
        NativeRowKey::AssignmentFunding(id),
        NativeRowKey::AssignmentRole { assignment: id, role: Poster, bond: t.poster },
        NativeRowKey::AssignmentRole { assignment: id, role: Worker, bond: t.worker },
        NativeRowKey::AssignmentRole { assignment: id, role: Prover, bond: t.prover },
        NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: 0 },
        NativeRowKey::AssignmentJournalHead(id),
    ];
    let entries = keys
        .into_iter()
        .map(|kind| {
            let key = kind.encode();
            let value = rows.remove(&(KERNEL_AUX_TABLE, key.clone())).unwrap();
            PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(value) }
        })
        .collect();
    assert!(rows.is_empty());
    (parent(rows), PalwStateDeltaV2 { point: point(a.origin), entries }, a)
}

#[test]
fn archived_role_eligibility_uses_the_accepting_prefix_before_later_collateral_changes() {
    use crate::palw_state_v2::{palw_bond_state_from_registration_v2, positive_assignment::eligible_role_key_v2};
    let (mut prefix, _, a) = initial_delta();
    let point = a.bundle.terms.worker;
    let key = PalwBondKeyV2(native_assignment_outpoint_v2(point));
    assert!(eligible_role_key_v2(&prefix, point, 100).is_err());
    prefix.bonds.insert(
        key,
        palw_bond_state_from_registration_v2(&a.worker_key, &a.worker_key, 100, Hash64::default(), 0, Default::default()),
    );
    let mut selected = prefix.clone();
    selected.bonds.get_mut(&key).unwrap().collateral = 99;
    assert_eq!(eligible_role_key_v2(&prefix, point, 100).unwrap(), &a.worker_key);
    assert!(eligible_role_key_v2(&prefix, point, 101).is_err());
    assert!(eligible_role_key_v2(&selected, point, 100).is_err());
}

#[test]
fn open_cannot_omit_a_prior_poster_binding_or_downgrade_half_a_pair() {
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::PosterA;
    let (mut state, delta, _) = initial_delta();
    let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = &delta.entries[2] else { panic!() };
    let Body::AssignmentFunding(f) = native(key, raw).unwrap() else { panic!() };
    let funding = f.original_outpoint;
    let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose: PosterA }.encode());
    let custody = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose: PosterA }.encode());
    let check = |s: &PalwChainStateV2| check_selected_entries(s, delta.point, &delta.entries);
    check(&state).unwrap();
    // Corrupt key-only rows model missing data. None may authorize a
    // legacy Open, including when the other half has also been restored.
    state.kernel_route.as_mut().unwrap().aux.insert(auth.clone(), Vec::new());
    assert!(check(&state).is_err());
    state.kernel_route.as_mut().unwrap().aux.insert(custody, Vec::new());
    assert!(check(&state).is_err());
    state.kernel_route.as_mut().unwrap().aux.remove(&auth);
    assert!(check(&state).is_err());
}

#[test]
fn open_nonce_funding_and_roles_replay_only_as_one_complete_original() {
    use crate::palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2};
    let (state, delta, a) = initial_delta();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let next = apply_delta_v2(&state, &delta, &params).unwrap();
    let tip = PositiveRowsV2::new(&next).assignment(a.id()).unwrap();
    assert_eq!(tip.assignment, a);
    assert_eq!(tip.funding.worker_reserve, a.bundle.terms.worker_reward);
    let prefix = |i| apply_delta_prefix_v2(&state, &delta, i, &params);
    assert_eq!(prefix(0).unwrap().state_root(), state.state_root());
    for i in 1..delta.entries.len() {
        assert!(prefix(i).is_err(), "incomplete Open at {i}");
    }
    assert_eq!(prefix(delta.entries.len()).unwrap().state_root(), next.state_root());
    let undo = revert_delta_v2(&next, &delta, &params).unwrap();
    assert_eq!(undo.state_root(), state.state_root());
    assert_eq!(apply_delta_v2(&undo, &delta, &params).unwrap().state_root(), next.state_root());
    for i in 0..delta.entries.len() {
        let mut missing = delta.clone();
        missing.entries.remove(i);
        assert!(apply_delta_v2(&state, &missing, &params).is_err(), "lost row {i}");
        assert!(revert_delta_v2(&next, &missing, &params).is_err(), "orphan row {i}");
    }
    // A complete row image alone cannot authenticate a role.
    for i in [4, 5] {
        let mut changed = delta.clone();
        mutate(&mut changed.entries[i], |body| {
            let Body::AssignmentRole(role) = body else { panic!() };
            role.signature[0] ^= 1;
        });
        assert!(apply_delta_v2(&state, &changed, &params).is_err());
    }
    let mut later = delta.clone();
    later.entries.push(delta.entries[0].clone());
    assert_eq!(apply_delta_prefix_v2(&state, &later, delta.entries.len(), &params).unwrap().state_root(), next.state_root());
    assert!(apply_delta_v2(&state, &later, &params).is_err());
}

#[test]
fn open_rejects_a_different_nonce_released_floor_or_moved_role_even_at_equal_value() {
    let (state, delta, _) = initial_delta();
    let check = |d: &PalwStateDeltaV2| check_selected_entries(&state, d.point, &d.entries);
    check(&delta).unwrap();
    for index in [0, 2, 3, 4, 5] {
        let mut changed = delta.clone();
        mutate(&mut changed.entries[index], |row| match row {
            Body::AssignmentNonce(n) => n.nonce.next += 1,
            Body::AssignmentFunding(f) => f.liability_floor -= 1,
            Body::AssignmentRole(r) => r.lease.digest.0[0] ^= 1,
            _ => panic!(),
        });
        assert!(check(&changed).is_err());
    }
    for i in 1..6 {
        assert!(check_selected_entries(&state, delta.point, &delta.entries[i..=i]).is_err());
    }
    let mut moved = delta.clone();
    moved.entries.swap(4, 5);
    assert!(check(&moved).is_err());
    let mut next_block = delta.clone();
    next_block.point.block = Hash64::from_u64_word(900);
    assert!(check(&next_block).is_err());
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
fn join_batch_binds_the_signed_carrier_retirement_and_personal_lock_without_a_debit() {
    let (_, a, prior, head) = open();
    let mut entries = handover(&a, &prior, head, 31);
    let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = &entries[3] else { panic!() };
    let Body::AssignmentProverFunding(f) = native(key, raw).unwrap() else { panic!() };
    let (_, _, mut tx, _) = journal_fixture();
    tx.payload = vec![1, 0, 176];
    tx.payload.extend(borsh::to_vec(&(2u16, 1u16, 13u8, &f.consent, &f.payer_signature)).unwrap());
    let payer = kaspa_hashes::blake2b_512_address_payload(&f.payer_key);
    tx.outputs[0] =
        crate::tx::TransactionOutput::new(f.initial_locked, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.as_bytes()));
    tx.finalize();
    let origin = AcceptedOrigin { carrier_transaction: NativeHash64(tx.id().as_bytes()), ..f.funding_origin };
    mutate(&mut entries[0], |body| {
        let Body::Assignment(row) = body else { panic!() };
        row.last_event = origin;
    });
    mutate(&mut entries[2], |body| {
        let Body::AssignmentRole(row) = body else { panic!() };
        row.origin = origin;
        row.lease.origin = origin;
        row.admission.origin = origin;
        row.funding.as_mut().unwrap().origin = origin;
    });
    mutate(&mut entries[3], |body| {
        let Body::AssignmentProverFunding(row) = body else { panic!() };
        row.funding_origin = origin;
        row.original_outpoint.transaction = origin.carrier_transaction;
        row.current_outpoint = Some(row.original_outpoint);
        row.liability.origin = origin;
        row.reservation.origin = origin;
    });
    let boundary = AssignmentControlBoundaryV2::from_actual_data_v2(
        a.id(),
        origin,
        crate::BlockHash::from_u64_word(31),
        crate::Hash64::from_u64_word(8),
        0,
        &[UtxoEntry::new(30, tx.outputs[0].script_public_key.clone(), 5, false)],
        10,
    )
    .unwrap();
    let body = &tx.payload[3..];
    let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), body, 16384).unwrap();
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
    entries[4] = write(None, Body::AssignmentJournalFrame(frame));
    entries[5] = write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(tail));
    let original = (f.fee.initial, f.earned_service_due);
    assert_eq!(check_join_material(&entries, body, Some(&tx)).unwrap(), original);
    assert_eq!(check_join_material(&entries, body, None).unwrap(), original);
    assert!(check_join_material(&entries, &body[..body.len() - 1], None).is_err());
    let mut other = tx.clone();
    other.outputs[0].value -= 1;
    assert!(check_join_material(&entries, body, Some(&other)).is_err());

    let delta = PalwStateDeltaV2 { point: point(origin), entries };
    let mut changed = delta.clone();
    mutate(&mut changed.entries[3], |body| {
        let Body::AssignmentProverFunding(row) = body else { panic!() };
        row.earned_service_due -= 1;
    });
    check_delta(&changed).unwrap();
    PositiveAssignmentMaterialOutcomeV2::check_join_batch_fixture(&tx, frame, &payload, &delta, &changed);

    let unrelated = PalwDeltaEntryV2::KernelRouteRow { table: 1, key: vec![0], old: None, new: Some(vec![1]) };
    let mut separated = delta.clone();
    separated.entries.insert(1, unrelated.clone());
    assert!(check_delta(&separated).is_err());
    let mut adjacent = delta;
    adjacent.entries.insert(0, unrelated);
    let mut spans = Vec::new();
    visit_financial_controls(&adjacent, |first, end| {
        spans.push((first, end));
        Ok(())
    })
    .unwrap();
    assert_eq!(spans, [(1, 7)]);
}

#[test]
fn retained_join_reopens_original_consent_signature_and_position_with_or_without_case() {
    use crate::palw_positive_assignment_funds_v2::matches_retained_join_v2 as matches;
    use misaka_palw_positive_contract::identity::{CaseId, ResultId};
    let (_, a, prior, head) = open();
    for case in [None, Some((CaseId(Digest([17; 64])), ResultId(Digest([18; 64]))))] {
        let entries = signed_handover(&a, &prior, head.clone(), 31, |join| join.case = case);
        let row = |index: usize| {
            let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = &entries[index] else { panic!() };
            native(key, raw).unwrap()
        };
        let Body::AssignmentProverFunding(f) = row(3) else { panic!() };
        let Body::AssignmentJournalFrame(frame) = row(4) else { panic!() };
        let h = frame.header;
        let mut body = borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::JoinAssignmentProver { consent: f.consent, signature: f.payer_signature },
        })
        .unwrap();
        let read = |key| {
            assert_eq!(key, NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover: f.consent.prover });
            Some(Body::AssignmentProverFunding(f.clone()))
        };
        assert!(matches(&h, &body, read));
        use crate::palw_positive_assignment_funds_v2::retained_join_fee_limit_v2 as original_cap;
        assert_eq!(original_cap(&h, &body, read), Some(f.fee.initial));
        use crate::palw_positive_assignment_funds_v2::retained_join_at_use_v2 as replay;
        use misaka_palw_positive_contract::assignment::rows::AssignmentUseRow;
        let at =
            |ordinal, tag| AcceptedOrigin { accepted_tx_ordinal: ordinal, carrier_transaction: NativeHash64([tag; 64]), ..h.origin };
        let binding = |origin| AssignmentUseRow {
            assignment: a.id(),
            case: CaseId(Digest([17; 64])),
            result: ResultId(Digest([18; 64])),
            origin,
            binding: AcceptedMaterial { origin, digest: Digest([7; 64]) },
        };
        let earlier = binding(at(h.origin.accepted_tx_ordinal - 1, 65));
        let later = binding(at(h.origin.accepted_tx_ordinal + 1, 66));
        assert_eq!(replay(&h, &body, None, read).is_some(), case.is_none());
        assert_eq!(replay(&h, &body, Some(&earlier), read).is_some(), case.is_some());
        assert_eq!(replay(&h, &body, Some(&later), read).is_some(), case.is_none());
        assert!(replay(&h, &body, Some(&binding(h.origin)), read).is_none());
        let other = AssignmentUseRow { result: ResultId(Digest([91; 64])), ..earlier };
        assert!(replay(&h, &body, Some(&other), read).is_none());
        let mut later = f.clone();
        later.fee.remaining = 0;
        later.earned_service_due = 0;
        assert_eq!(original_cap(&h, &body, |_| Some(Body::AssignmentProverFunding(later))), Some(f.fee.initial));
        assert!(!matches(&h, &body, |_| None));
        let mut moved = h;
        moved.origin.accepted_tx_ordinal += 1;
        assert!(!matches(&moved, &body, read));
        let mut other = f.clone();
        other.consent.prover.index += 1;
        assert!(!matches(&h, &body, |_| Some(Body::AssignmentProverFunding(other))));
        assert!(!matches(&h, &body[..body.len() - 1], read));
        *body.last_mut().unwrap() ^= 1;
        assert!(!matches(&h, &body, read));
        *body.last_mut().unwrap() ^= 1;
        body.push(0);
        assert!(!matches(&h, &body, read));
    }
}

#[test]
fn personal_coin_reopens_the_literal_join_body_output_and_registered_payer() {
    use crate::palw_positive_assignment_funds_v2::matches_join_funding_tx_v2 as matches;
    let (_, a, prior, head) = open();
    let entries = handover(&a, &prior, head, 31);
    let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = &entries[3] else { panic!() };
    let Body::AssignmentProverFunding(mut f) = native(key, raw).unwrap() else { panic!() };
    let (_, _, mut tx, _) = journal_fixture();
    tx.payload = vec![1, 0, 176];
    tx.payload.extend(
        borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::JoinAssignmentProver { consent: f.consent, signature: f.payer_signature },
        })
        .unwrap(),
    );
    let payer = kaspa_hashes::blake2b_512_address_payload(&f.payer_key);
    tx.outputs[0] =
        crate::tx::TransactionOutput::new(f.initial_locked, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.as_bytes()));
    tx.finalize();
    f.original_outpoint.transaction = NativeHash64(tx.id().as_bytes());
    assert!(matches(&f, &tx));
    let mut changed = f.clone();
    changed.payer_signature[0] ^= 1;
    assert!(!matches(&changed, &tx));
    changed = f.clone();
    changed.initial_locked -= 1;
    assert!(!matches(&changed, &tx));
    changed = f.clone();
    changed.payer_key = a.worker_key;
    assert!(!matches(&changed, &tx));
    tx.payload.push(0);
    tx.finalize();
    f.original_outpoint.transaction = NativeHash64(tx.id().as_bytes());
    assert!(!matches(&f, &tx));
}

#[test]
fn join_archive_preserves_the_original_lease_after_retirement_and_rejects_repriced_service() {
    use crate::palw_state_v2::apply_delta_v2;
    let (rows, a, prior, head) = open();
    let state = parent(rows);
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let delta = PalwStateDeltaV2 { point: point(a.origin), entries: handover(&a, &prior, head, 31) };
    let next = apply_delta_v2(&state, &delta, &params).unwrap();
    let read = |i: usize| {
        let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = &delta.entries[i] else { panic!() };
        native(key, raw).unwrap()
    };
    let Body::Assignment(assignment) = read(0) else { panic!() };
    let Body::AssignmentRole(prover) = read(2) else { panic!() };
    let Body::AssignmentJournalFrame(frame) = read(4) else { panic!() };
    let Body::AssignmentJournalHead(tip) = read(5) else { panic!() };
    let second = PalwStateDeltaV2 { point: delta.point, entries: handover(&assignment, &prover, tip, 32) };
    let later = apply_delta_v2(&next, &second, &params).unwrap();
    let original = archive::join_image((&state, &next), &delta, 0, frame, None).unwrap();
    use crate::palw_state_v2::positive_assignment::prover_history::installed_join;
    let Body::AssignmentRole(retired) = read(1) else { panic!() };
    let selected = AssignmentRoleRow { retired: true, ..prover.clone() };
    let installed = |s: &PalwChainStateV2| installed_join(s, &retired, &selected, &head, &frame);
    assert_eq!(installed(&next).unwrap(), original);
    assert!(installed(&state).is_err());
    assert!(installed(&later).is_err());
    assert!(installed_join(&next, &prior, &selected, &head, &frame).is_err());
    for who in [&retired, &prover] {
        let mut partial = next.clone();
        let key = NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Prover, bond: who.bond };
        edit(&mut partial.kernel_route.as_mut().unwrap().aux, key, |body| {
            let Body::AssignmentRole(r) = body else { panic!() };
            r.retired = !r.retired;
        });
        assert!(installed(&partial).is_err());
    }
    let mut no_lock = next.clone();
    let key = Body::AssignmentProverFunding(original.clone()).key().encode();
    no_lock.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, key));
    assert!(installed(&no_lock).is_err());
    assert_eq!(archive::join_image((&state, &later), &delta, 0, frame, None).unwrap(), original);
    assert!(archive::join_image((&state, &later), &delta, 1, frame, None).is_err());
    assert!(archive::join_image((&next, &later), &delta, 0, frame, None).is_err());
    let mut changed = later.clone();
    edit(&mut changed.kernel_route.as_mut().unwrap().aux, Body::AssignmentProverFunding(original.clone()).key(), |body| {
        let Body::AssignmentProverFunding(f) = body else { panic!() };
        f.earned_service_due -= 1;
    });
    assert!(archive::join_image((&state, &changed), &delta, 0, frame, None).is_err());
    let mut repriced = delta.clone();
    mutate(&mut repriced.entries[3], |body| {
        let Body::AssignmentProverFunding(f) = body else { panic!() };
        f.liability_floor -= 1;
    });
    assert!(archive::join_image((&state, &later), &repriced, 0, frame, None).is_err());
}

#[test]
fn restored_join_cannot_raise_a_signed_work_limit_even_with_matching_role_and_funding() {
    use crate::palw_state_v2::apply_delta_v2;
    let (rows, a, prior, head) = open();
    let state = parent(rows.clone());
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    for changed in 0..=4 {
        let entries = signed_handover(&a, &prior, head, 31, |j| match changed {
            0 => {}
            1 => j.max_attempts = a.prover_consent.max_attempts + 1,
            2 => j.max_build_work = a.prover_consent.max_build_work + 1,
            3 => j.max_submitted_bytes = a.prover_consent.max_submitted_bytes + 1,
            _ => j.max_retained_bytes = a.prover_consent.max_retained_bytes + 1,
        });
        let mut cold = rows.clone();
        for e in &entries {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(after) } = e else { panic!() };
            assert_eq!(cold.insert((*table, key.clone()), after.clone()).as_ref(), old.as_ref());
        }
        let delta = PalwStateDeltaV2 { point: point(a.origin), entries };
        assert_eq!(apply_delta_v2(&state, &delta, &params).is_ok(), changed == 0);
        assert_eq!(validate_positive_aux_restore_v2(&cold).is_ok(), changed == 0);
    }
}

#[test]
fn three_signed_handovers_restore_each_personal_lock_in_all_six_same_daa_orders() {
    use crate::palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2};
    let (rows, a, prior, head) = open();
    let state = parent(rows);
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    for seeds in [[31, 32, 33], [31, 33, 32], [32, 31, 33], [32, 33, 31], [33, 31, 32], [33, 32, 31]] {
        let mut active = prior.clone();
        let mut assignment = a.clone();
        let mut latest = head;
        let mut delta = PalwStateDeltaV2 { point: point(a.origin), entries: Vec::new() };
        let mut cuts = Vec::new();
        for seed in seeds {
            let writes = handover(&assignment, &active, latest, seed);
            for entry in &writes {
                let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = entry else { panic!() };
                match native(key, raw).unwrap() {
                    Body::Assignment(row) => assignment = row,
                    Body::AssignmentRole(role) if !role.retired => active = role,
                    Body::AssignmentJournalHead(next) => latest = next,
                    _ => {}
                }
            }
            delta.entries.extend(writes);
            cuts.push(delta.entries.len());
        }
        let selected = apply_delta_v2(&state, &delta, &params).unwrap();
        for (n, end) in cuts.into_iter().enumerate() {
            let i = n + 1;
            let cut = apply_delta_prefix_v2(&state, &delta, end, &params).unwrap();
            let aux = &cut.kernel_route.as_ref().unwrap().aux;
            assert_eq!(validate_positive_aux_restore_v2(aux).unwrap().signature_checks, 3 + i as u64);
            for (index, seed) in seeds.into_iter().enumerate() {
                let bond = NativeOutpoint { transaction: NativeHash64([seed + 50; 64]), index: 1 };
                let get = |kind: NativeRowKey| {
                    let k = kind.encode();
                    aux.get(&(KERNEL_AUX_TABLE, k.clone())).map(|raw| native(&k, raw).unwrap())
                };
                let role = get(NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Prover, bond });
                let funds = get(NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover: bond });
                if index >= i {
                    assert!(role.is_none() && funds.is_none());
                    continue;
                }
                let Some(Body::AssignmentRole(role)) = role else { panic!() };
                let Some(Body::AssignmentProverFunding(f)) = funds else { panic!() };
                assert_eq!(role.retired, index + 1 < i);
                assert_eq!(f.current_outpoint, Some(NativeOutpoint { transaction: NativeHash64([seed; 64]), index: 0 }));
                assert_eq!((f.remaining().unwrap(), f.earned_service_due, f.liability_floor), (20, 2, 10));
            }
        }
        let restored = revert_delta_v2(&selected, &delta, &params).unwrap();
        assert_eq!(restored.state_root(), state.state_root());
        assert_eq!(apply_delta_v2(&restored, &delta, &params).unwrap().state_root(), selected.state_root());
    }
}

#[test]
fn bind_result_rejects_a_different_payer_or_either_poster_coin_at_registration() {
    use crate::palw_positive_assignment_funds_v2::{distinct_case_source_v2, tentative_tests::journal_fixture_for};
    let key = *ml::generate_key_pair([2; 32]).verification_key.as_ref();
    let (_, mut poster, ..) = journal_fixture_for(key);
    let point = |index| NativeOutpoint { transaction: NativeHash64([92; 64]), index };
    poster.current_outpoint = Some(point(1));
    assert!(distinct_case_source_v2(&poster, &key, point(2)));
    assert!(!distinct_case_source_v2(&poster, &key, point(1)));
    assert!(!distinct_case_source_v2(&poster, &key, poster.original_outpoint));
    let other = *ml::generate_key_pair([3; 32]).verification_key.as_ref();
    assert!(!distinct_case_source_v2(&poster, &other, point(2)));
}

#[test]
fn retained_bind_reopens_the_original_literal_and_signatures_after_both_cursors_move() {
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for;
    use crate::palw_positive_court_v2::coordinator::assignment_body::{
        AssignedResultPayloadV2, PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2,
    };
    use crate::palw_positive_rows_v2::tests::signed_bundle_for_assignment;
    use misaka_palw_positive_contract::assignment::rows::AssignmentUseRow;
    let (mut a, mut poster, ..) = journal_fixture_for(*ml::generate_key_pair([2; 32]).verification_key.as_ref());
    a.worker_key = *ml::generate_key_pair([1; 32]).verification_key.as_ref();
    let (index, mut result, case, mut funds, ..) = signed_bundle_for_assignment(1, true, Some(&a), 2);
    let event = AcceptedOrigin {
        carrier_transaction: funds.original_outpoint.transaction,
        accepted_tx_ordinal: a.origin.accepted_tx_ordinal + 1,
        ..a.origin
    };
    result.origin = event;
    funds.funding_origin = event;
    a.status = AssignmentStatusV2::Consumed { case: index.case, result: index.result };
    let literal = borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
        version: 2,
        revision: 1,
        operation: PositiveAssignmentNativeOperationV2::AdmitAssignedResult {
            assignment: a.id(),
            payload: AssignedResultPayloadV2 {
                result: result.result.clone(),
                miner_signature: result.miner_signature,
                service: case.service,
                basis: funds.basis,
                consent: funds.consent.clone(),
                payer_signature: funds.payer_signature,
            },
        },
    })
    .unwrap();
    let frame =
        assignment_frame_v2(a.id(), 2, Digest([33; 64]), AssignmentJournalEventKindV2::BindResult, event, &literal, 65536).unwrap();
    let used = AssignmentUseRow {
        assignment: a.id(),
        case: index.case,
        result: index.result,
        origin: event,
        binding: AcceptedMaterial { origin: event, digest: frame.header.id() },
    };
    // A later cursor is not a new funding authority. Use the original
    // immutable fields, not the tip coin or the current service status.
    poster.current_outpoint = None;
    funds.current_outpoint = None;
    let check = |u: &AssignmentUseRow, bytes: &[u8], skip: Option<NativeRowKey>| {
        AssignmentControlBoundaryV2::matches_retained_bind_v2(&frame.header, &a, u, bytes, |k| {
            if skip.as_ref() == Some(&k) {
                return None;
            }
            match k {
                NativeRowKey::Result(r) if r == index.result => Some(Body::Result(result.clone())),
                NativeRowKey::Case(c) if c == index.case => Some(Body::Case(case)),
                NativeRowKey::Funding(c) if c == index.case => Some(Body::Funding(funds.clone())),
                NativeRowKey::AssignmentFunding(id) if id == a.id() => Some(Body::AssignmentFunding(poster.clone())),
                _ => None,
            }
        })
    };
    assert!(check(&used, &literal, None));
    for missing in [
        NativeRowKey::Result(index.result),
        NativeRowKey::Case(index.case),
        NativeRowKey::Funding(index.case),
        NativeRowKey::AssignmentFunding(a.id()),
    ] {
        assert!(!check(&used, &literal, Some(missing)));
    }
    assert!(!check(&used, &literal[..69], None));
    let mut altered = literal.clone();
    for n in [4, 5, 69, 69 + borsh::object_length(&result.result).unwrap(), literal.len() - 1] {
        altered[n] ^= 1;
        assert!(!check(&used, &altered, None));
        altered[n] ^= 1;
    }
    altered.push(0);
    assert!(!check(&used, &altered, None));
    let mut stale = used;
    stale.binding.digest.0[0] ^= 1;
    assert!(!check(&stale, &literal, None));
}

#[test]
fn bind_result_reopens_the_original_assignment_and_case_coin_before_replaying_either_edge() {
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for;
    use crate::palw_positive_rows_v2::tests::signed_bundle_for_assignment;
    use misaka_palw_positive_contract::assignment::rows::AssignmentUseRow;
    use misaka_palw_positive_contract::messages::{ClaimStatus, MinerDataStatus, WitnessStatus};
    let (mut a, poster, ..) = journal_fixture_for(*ml::generate_key_pair([2; 32]).verification_key.as_ref());
    a.worker_key = *ml::generate_key_pair([1; 32]).verification_key.as_ref();
    let (index, mut result, mut case, mut funds, ..) = signed_bundle_for_assignment(1, true, Some(&a), 2);
    let payload =
        encode_assignment_open_v2(&[1; 17], &[2, 0, 1, 0, 8, 7], [&[7; 32], &[8; 15]], AssignmentOpenLimitsV2::within_payload(1024))
            .unwrap();
    let opening =
        assignment_frame_v2(a.id(), 0, Digest([0; 64]), AssignmentJournalEventKindV2::Open, a.origin, &payload, 1024).unwrap();
    let head = opening.append_to(None, a.bundle.terms.reserve_until_daa).unwrap();
    let event = AcceptedOrigin {
        carrier_transaction: funds.original_outpoint.transaction,
        accepted_tx_ordinal: a.origin.accepted_tx_ordinal + 1,
        ..a.origin
    };
    result.origin = event;
    case.last_event = event;
    case.status = ClaimStatus::ResultCommitted;
    case.miner_data = MinerDataStatus::NotRequested;
    case.witness_status = WitnessStatus::Building;
    case.positive_witness = None;
    case.usage = Default::default();
    funds.funding_origin = event;
    case.reservation = crate::palw_positive_assignment_material_v2::assigned_case_reservation_v2(&a, event, &case, &funds);
    funds.last_settlement = None;
    let fits = |f: &misaka_palw_positive_contract::rows::FundingRow| {
        crate::palw_positive_assignment_funds_v2::within_original_case_bounds_v2(&a.bundle, &case, f)
    };
    assert!(fits(&funds));
    let mut late = funds.clone();
    late.funding_origin.accepted_daa = late.consent.admission_expiry;
    assert!(!fits(&late));
    let mut extra = funds.clone();
    extra.initial_locked = a.bundle.future_case.max_case_locked + 1;
    assert!(!fits(&extra));
    let frame =
        assignment_frame_v2(a.id(), 1, head.last_frame, AssignmentJournalEventKindV2::BindResult, event, &[2, 0, 1, 0, 9], 1024)
            .unwrap();
    let tail = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    let used = AssignmentUseRow {
        assignment: a.id(),
        case: index.case,
        result: index.result,
        origin: event,
        binding: AcceptedMaterial { origin: event, digest: frame.header.id() },
    };
    let changed = AssignmentRow {
        status: AssignmentStatusV2::Consumed { case: used.case, result: used.result },
        last_event: event,
        ..a.clone()
    };
    let delta = PalwStateDeltaV2 {
        point: point(event),
        entries: vec![
            write(Some(Body::Assignment(a)), Body::Assignment(changed)),
            write(None, Body::AssignmentUse(used)),
            write(None, Body::Result(result)),
            write(None, Body::ClaimIndex(index)),
            write(None, Body::Case(case)),
            write(None, Body::Funding(funds.clone())),
            write(None, Body::AssignmentJournalFrame(frame)),
            write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(tail)),
            write(
                None,
                Body::JournalHead(misaka_palw_positive_contract::rows::JournalHeadRow {
                    case: used.case,
                    sequence: 1,
                    previous: Digest([0; 64]),
                    head: Digest([23; 64]),
                    history: AcceptedMaterial { origin: event, digest: Digest([24; 64]) },
                }),
            ),
        ],
    };
    visit_financial_controls(&delta, |_, _| panic!("binding must not emit a payment")).unwrap();
    let mut wrong_head = delta.clone();
    mutate(wrong_head.entries.last_mut().unwrap(), |r| {
        let Body::JournalHead(h) = r else { panic!() };
        h.history.origin.accepted_tx_ordinal += 1;
    });
    assert!(check_delta(&wrong_head).is_err());
    assert!(check_prefix(&PalwChainStateV2::genesis(), delta.point, &delta.entries[..8]).is_err());
    for i in 0..delta.entries.len() {
        let mut broken = delta.clone();
        broken.entries.remove(i);
        assert!(check_delta(&broken).is_err(), "omitted op9 row {i}");
    }
    // These changes preserve local shape and the sum of every leg.
    for slot in 0..3 {
        let mut broken = delta.clone();
        mutate(&mut broken.entries[5], |r| {
            let Body::Funding(f) = r else { panic!() };
            let leg = match slot {
                0 => &mut f.fee,
                1 => &mut f.capital,
                _ => &mut f.surplus,
            };
            leg.remaining -= 1;
            leg.burned += 1;
        });
        assert!(check_delta(&broken).is_err());
    }
    let mut wrong = delta.clone();
    mutate(&mut wrong.entries[2], |r| {
        let Body::Result(result) = r else { panic!() };
        result.role_assignment.digest.0[0] ^= 1;
    });
    assert!(check_delta(&wrong).is_err());
    let mut wrong = delta.clone();
    mutate(&mut wrong.entries[4], |r| {
        let Body::Case(c) = r else { panic!() };
        c.reservation.digest.0[0] ^= 1;
    });
    assert!(check_delta(&wrong).is_err());
    let mut wrong = delta.clone();
    mutate(&mut wrong.entries[5], |r| {
        let Body::Funding(f) = r else { panic!() };
        f.consent.max_locked += 1;
    });
    assert!(check_delta(&wrong).is_err());
    let mut wrong = delta.clone();
    mutate(&mut wrong.entries[1], |r| {
        let Body::AssignmentUse(u) = r else { panic!() };
        u.binding.digest.0[0] ^= 1;
    });
    assert!(check_delta(&wrong).is_err());
    let mut wrong = delta.clone();
    wrong.point.blue_score += 1;
    assert!(check_delta(&wrong).is_err());
    let mut rows = PositiveAuxRowsV2::new();
    insert(&mut rows, Body::AssignmentJournalHead(head));
    insert(&mut rows, Body::AssignmentJournalFrame(opening));
    insert(&mut rows, Body::AssignmentUse(used));
    insert(&mut rows, Body::Funding(funds));
    assert!(check_selected_frame(&rows, &frame).is_err());
    insert(&mut rows, Body::AssignmentFunding(poster));
    check_selected_frame(&rows, &frame).unwrap();
    rows.remove(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentJournalFrame { assignment: used.assignment, ordinal: 0 }.encode()));
    assert!(check_selected_frame(&rows, &frame).is_err());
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

#[path = "../../../../../tests/support/funding_relay.rs"]
mod relay_probe;

use crate::{
    Hash64, palw_positive_assignment_funds_v2::assignment_relay_rotation_reservation_v2,
    palw_positive_assignment_material_v2::AssignmentRelayOpenV2, palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2,
    palw_state_v2::check_bound_join_relay_v2, tx::TransactionOutpoint,
};
use misaka_palw_positive_contract::assignment::{funding_relay::*, funding_relay_rows::*};

struct PersonalRelay {
    installed: PalwChainStateV2,
    a: AssignmentRow,
    prior: AssignmentRoleRow,
    role: AssignmentRoleRow,
    f: AssignmentProverFundingRow,
    auth: FundingRelayAuthorizationRowV2,
    custody: FundingRelayCustodyRowV2,
    next: FundingRelayTermsV2,
    r2: AcceptedOrigin,
    spend: AcceptedOrigin,
}

#[path = "../../../../../tests/support/positive_assignment.rs"]
mod assignment_probe;
mod metadata;
mod poster_service;
mod rotation;

fn signed_personal_body(terms: FundingRelayTermsV2) -> FundingRelayRegistrationBodyV2 {
    let keys = ml::generate_key_pair([31; 32]);
    let key = *keys.verification_key.as_ref();
    let p = terms.funding_outpoint;
    let template = FundingRelaySignatureTemplateV2::new(
        terms.assignment,
        TransactionOutpoint::new(Hash64::from_bytes(p.transaction.0), p.index),
        terms.expected_amount,
        key,
    )
    .unwrap();
    FundingRelayRegistrationBodyV2 {
        version: 2,
        revision: 1,
        operation: 14,
        terms,
        purpose_signature: *ml::sign(&keys.signing_key, &terms.id().0, FUNDING_RELAY_REGISTER_CONTEXT_V2, [53; 32]).unwrap().as_ref(),
        relay_signature: template.sign(&keys.signing_key, [54; 32]).unwrap(),
    }
}

fn signed_personal_registration(
    terms: FundingRelayTermsV2,
    origin: AcceptedOrigin,
) -> (FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2) {
    personal_rows(signed_personal_body(terms), origin)
}

fn personal_rows(
    body: FundingRelayRegistrationBodyV2,
    origin: AcceptedOrigin,
) -> (FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2) {
    let fence = relay_probe::relay_fence(0);
    let key = *ml::generate_key_pair([31; 32]).verification_key.as_ref();
    let terms = body.terms;
    let fee = fence.fees.registration_quote(&fence.policy, &fence.physical, &terms, origin.accepted_daa).unwrap().fee;
    FundingRelayAuthorizationRowV2::registration_rows(
        &body,
        key,
        origin,
        fence.policy,
        fence.fees,
        fence.physical,
        FundingRelayCarrierFeesV2::new(fee, 0, fee, 0).unwrap(),
    )
    .unwrap()
}

fn personal_relay_prefix() -> PersonalRelay {
    let (mut rows, a, prior, mut head) = open_with_retention(480);
    let at = |tag, ordinal, score| AcceptedOrigin {
        accepting_block: NativeHash64([score; 64]),
        carrier_block: NativeHash64([score; 64]),
        carrier_transaction: NativeHash64([tag; 64]),
        accepted_blue_score: u64::from(score),
        accepted_tx_ordinal: ordinal,
        ..a.origin
    };
    // R after Open at the same DAA. F follows in another accepting block.
    let registration = AcceptedOrigin { accepted_tx_ordinal: 2, carrier_transaction: NativeHash64([20; 64]), ..a.origin };
    let mut before = rows.clone();
    let previous = head;
    head.origin = at(30, 0, 11);
    let mut entries = signed_handover(&a, &prior, head, 31, |join| join.retention_until_daa = 480);
    let PalwDeltaEntryV2::KernelRouteRow { old, .. } = entries.last_mut().unwrap() else { panic!() };
    *old = Some(NativeRowValue::new(Body::AssignmentJournalHead(previous)).unwrap().encode().unwrap());
    for e in entries.iter().cloned() {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, new: Some(after), .. } = e else { panic!() };
        rows.insert((table, key), after);
    }
    let prover = NativeOutpoint { transaction: NativeHash64([81; 64]), index: 1 };
    let read = |key: NativeRowKey| {
        let k = key.encode();
        NativeRowValue::decode(&k, &rows[&(KERNEL_AUX_TABLE, k.clone())]).unwrap().body
    };
    let Body::AssignmentProverFunding(f) = read(NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover }) else {
        panic!()
    };
    let Body::AssignmentRole(role) =
        read(NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Prover, bond: prover })
    else {
        panic!()
    };
    let fence = relay_probe::relay_fence(0);
    let key = role.key;
    let original = f.original_outpoint;
    let terms = FundingRelayTermsV2 {
        version: 2,
        revision: 1,
        contract_network: a.bundle.terms.network,
        contract_ruleset: a.bundle.terms.ruleset,
        assignment: a.id(),
        contract_anchor: a.bundle.terms.branch_anchor,
        relay_ruleset: Digest([5; 64]),
        relay_policy: fence.policy.id(),
        payer_bond: prover,
        payer: f.consent.payer,
        refund_payload: Digest(kaspa_hashes::blake2b_512_address_payload(&key).as_bytes()),
        funding_purpose: RelayFundingPurposeV2::ProverJoin,
        target: RelayTargetV2::InitialProver { prover, join: f.consent.id() },
        funding_outpoint: original,
        expected_amount: 20,
        template: RelayTemplateV2::NativeOp12NoCaseNoReceiptsV1,
        register_before_daa: 100,
        funding_admission_before_daa: 200,
        custody_until_daa: 510,
        metadata_fee_schedule: fence.fees.id(),
        physical_custody_profile: fence.physical.id(),
        max_metadata_fee: 1_000_000_000,
    };
    let (auth, mut custody) = signed_personal_registration(terms, registration);
    let binding = FundingRelayBindingV2 {
        origin: f.funding_origin,
        original_funding: original,
        predecessor: None,
        original_contract: f.consent.id(),
        reservation: f.reservation,
    };
    custody.binding = Some(binding);
    insert(&mut rows, Body::FundingRelayAuthorization(auth.clone()));
    insert(&mut rows, Body::FundingRelayCustody(custody.clone()));
    validate_positive_aux_restore_v2(&rows).unwrap();
    let installed = {
        use crate::palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2};
        let pending = FundingRelayCustodyRowV2 { binding: None, ..custody.clone() };
        insert(&mut before, Body::FundingRelayAuthorization(auth.clone()));
        insert(&mut before, Body::FundingRelayCustody(pending.clone()));
        let state = parent(before);
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
        let mut missing = rows.clone();
        insert(&mut missing, Body::FundingRelayCustody(pending.clone()));
        assert!(validate_positive_aux_restore_v2(&missing).is_err());
        entries.insert(4, write(Some(Body::FundingRelayCustody(pending)), Body::FundingRelayCustody(custody.clone())));
        let delta = PalwStateDeltaV2 { point: point(f.funding_origin), entries };
        let next = apply_delta_v2(&state, &delta, &params).unwrap();
        assert_eq!(&next.kernel_route.as_ref().unwrap().aux, &rows);
        let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. } = &delta.entries[5] else { panic!() };
        let Body::AssignmentJournalFrame(frame) = native(key, raw).unwrap() else { panic!() };
        let mut spans = Vec::new();
        visit_financial_controls(&delta, |first, end| {
            spans.push((first, end));
            Ok(())
        })
        .unwrap();
        assert_eq!(spans, [(0, 7)]);
        let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
        let image = |open| archive::join_image((&state, &next), &delta, 0, frame, open);
        assert_eq!(image(Some(open)).unwrap(), f);
        assert!(image(None).is_err());
        assert!(image(Some(AssignmentRelayOpenV2 { refund_before: 501, ..open })).is_err());
        assert!(image(Some(AssignmentRelayOpenV2 { material: role.admission, ..open })).is_err());
        for cut in 1..delta.entries.len() {
            assert!(apply_delta_prefix_v2(&state, &delta, cut, &params).is_err());
        }
        let undo = revert_delta_v2(&next, &delta, &params).unwrap();
        assert_eq!(undo.state_root(), state.state_root());
        assert_eq!(apply_delta_v2(&undo, &delta, &params).unwrap().state_root(), next.state_root());
        let mut omitted = delta.clone();
        omitted.entries.remove(4);
        assert!(apply_delta_v2(&state, &omitted, &params).is_err());
        assert!(revert_delta_v2(&next, &omitted, &params).is_err());
        assert!(archive::join_image((&state, &next), &omitted, 0, frame, Some(open)).is_err());
        let mut altered = delta.clone();
        mutate(&mut altered.entries[4], |r| {
            let Body::FundingRelayCustody(c) = r else { panic!() };
            c.binding.as_mut().unwrap().reservation.digest.0[0] ^= 1;
        });
        assert!(apply_delta_v2(&state, &altered, &params).is_err());
        assert!(revert_delta_v2(&next, &altered, &params).is_err());
        next
    };
    let mut wrong = custody.clone();
    wrong.binding.as_mut().unwrap().reservation.digest = Digest([99; 64]);
    insert(&mut rows, Body::FundingRelayCustody(wrong));
    assert!(validate_positive_aux_restore_v2(&rows).is_err());

    let spend = at(44, 1, 12);
    let next = FundingRelayTermsV2 {
        funding_outpoint: NativeOutpoint { transaction: spend.carrier_transaction, index: 1 },
        expected_amount: 18,
        target: RelayTargetV2::Continuation {
            original_funding: original,
            predecessor: original,
            parent_spend: spend.carrier_transaction,
            original_contract: f.consent.id(),
        },
        ..terms
    };
    let r2 = at(43, 2, 11);
    PersonalRelay { installed, a, prior, role, f, auth, custody, next, r2, spend }
}

#[test]
fn personal_case_replay_reopens_both_signed_images_at_the_original_rotation_budget() {
    use crate::{
        palw_native_resource_v1::{NativeSnapshotResourceLimitsV1, arm_native_logical_limits_v1},
        palw_positive_assignment_resources_v2::AssignmentWorkScheduleV2,
        palw_state_v2::positive_assignment_case::check_recovered_join_rotation_v2,
    };
    arm_native_logical_limits_v1(Some(NativeSnapshotResourceLimitsV1 { memory_bytes: 64 << 20, database_bytes: 1 << 20 }));
    let PersonalRelay { installed, a, f, next, r2, spend, .. } = personal_relay_prefix();
    let schedule = AssignmentWorkScheduleV2 {
        version: 2,
        revision: 1,
        per_codec_step: 1,
        per_hash_byte: 1,
        per_signature: 20,
        per_element: 1,
        per_term: 1,
        per_io_byte: 1,
        per_control: 1,
    };
    let mut current = f.clone();
    current.fee.paid = 2;
    current.fee.remaining = 3;
    current.earned_service_due = 0;
    current.current_outpoint = Some(next.funding_outpoint);
    current.last_settlement = Some(AcceptedMaterial { origin: spend, digest: Digest([62; 64]) });
    let images = |body| {
        // Rebuild the material digest and both reservations, so the
        // literal pair is consistent even for a wrong signature.
        let (auth, pending) = personal_rows(body, r2);
        let mut bound = pending.clone();
        personal::bind(&mut bound, &f, next.funding_outpoint, spend).unwrap();
        bound.check_pair(&auth).unwrap();
        let mut prefix = installed.clone();
        let rows = &mut prefix.kernel_route.as_mut().unwrap().aux;
        insert(rows, Body::FundingRelayAuthorization(auth));
        insert(rows, Body::FundingRelayCustody(pending));
        let mut post = prefix.clone();
        let rows = &mut post.kernel_route.as_mut().unwrap().aux;
        insert(rows, Body::FundingRelayCustody(bound));
        insert(rows, Body::AssignmentProverFunding(current.clone()));
        (prefix, post)
    };
    let check = |pre: &PalwChainStateV2, post: &PalwChainStateV2, prior, work| {
        check_recovered_join_rotation_v2((pre, post, post), &a, &current, prior, 500, (16 << 20, work), &schedule)
    };
    let (prefix, post) = images(signed_personal_body(next));
    let old = f.original_outpoint;
    let budget = 16 << 20;
    let used = budget - check(&prefix, &post, old, budget).unwrap();
    assert!(used > 2 * schedule.per_signature);
    assert_eq!(check(&prefix, &post, old, used).unwrap(), 0);
    assert!(check(&prefix, &post, old, used - 1).is_err());
    assert!(check(&prefix, &post, next.funding_outpoint, budget).is_err());
    assert!(check(&installed, &post, old, budget).is_err());
    assert!(check(&prefix, &installed, old, budget).is_err());

    // A second service consumes the first R2. Its pre-event state is
    // the witness for the earlier binding after collection at the tip.
    let at = |n: u8| AcceptedOrigin {
        accepting_block: NativeHash64([n; 64]),
        carrier_block: NativeHash64([n; 64]),
        carrier_transaction: NativeHash64([n + 60; 64]),
        accepted_blue_score: u64::from(n),
        ..spend
    };
    let later = at(14);
    let latest = NativeOutpoint { transaction: later.carrier_transaction, index: 1 };
    let terms = FundingRelayTermsV2 {
        funding_outpoint: latest,
        expected_amount: 17,
        target: RelayTargetV2::Continuation {
            original_funding: old,
            predecessor: next.funding_outpoint,
            parent_spend: later.carrier_transaction,
            original_contract: f.consent.id(),
        },
        ..next
    };
    let (auth, mut pending) = signed_personal_registration(terms, at(13));
    let mut second = post.clone();
    let rows = &mut second.kernel_route.as_mut().unwrap().aux;
    insert(rows, Body::FundingRelayAuthorization(auth));
    insert(rows, Body::FundingRelayCustody(pending.clone()));
    personal::bind(&mut pending, &current, latest, later).unwrap();
    let mut last = current.clone();
    last.fee.paid += 1;
    last.fee.remaining -= 1;
    last.current_outpoint = Some(latest);
    last.last_settlement = Some(AcceptedMaterial { origin: later, digest: Digest([63; 64]) });
    assert!(!archive::retained_join(&current, last.clone()).unwrap());
    let mut displaced = last.clone();
    // Both versions follow the Join, but only the real second payment
    // follows the retained first debit.
    displaced.last_settlement.as_mut().unwrap().origin = AcceptedOrigin { carrier_transaction: later.carrier_transaction, ..spend };
    displaced.validate_shape().unwrap();
    assert!(archive::retained_join(&current, displaced).is_err());
    let mut tip = second.clone();
    let rows = &mut tip.kernel_route.as_mut().unwrap().aux;
    insert(rows, Body::FundingRelayCustody(pending));
    insert(rows, Body::AssignmentProverFunding(last.clone()));
    let funding = next.funding_outpoint;
    let purpose = next.funding_purpose;
    for key in [NativeRowKey::FundingRelayAuthorization { funding, purpose }, NativeRowKey::FundingRelayCustody { funding, purpose }] {
        rows.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    }
    let rest =
        check_recovered_join_rotation_v2((&second, &tip, &tip), &a, &last, funding, 500, (16 << 20, used * 2), &schedule).unwrap();
    assert_eq!(rest, used);
    let chain = |installed: &PalwChainStateV2, later: &PalwChainStateV2| {
        check_recovered_join_rotation_v2((&prefix, installed, later), &a, &current, old, 500, (16 << 20, rest), &schedule)
    };
    assert_eq!(chain(&post, &second).unwrap(), 0);
    assert!(chain(&prefix, &second).is_err());
    assert!(chain(&post, &tip).is_err());
    for key in [NativeRowKey::FundingRelayAuthorization { funding, purpose }, NativeRowKey::FundingRelayCustody { funding, purpose }] {
        let mut missing = post.clone();
        missing.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
        assert!(matches!(chain(&missing, &second), Err(PalwStateV2Error::NativeContextUnavailable(_))));
        assert!(matches!(chain(&post, &missing), Err(PalwStateV2Error::NativeContextUnavailable(_))));
    }
    assert_eq!(check(&prefix, &second, old, rest).unwrap(), 0);
    assert!(check(&prefix, &tip, old, rest).is_err());
    for purpose in [true, false] {
        let mut wrong = signed_personal_body(next);
        if purpose {
            wrong.purpose_signature[0] ^= 1;
        } else {
            wrong.relay_signature[0] ^= 1;
        }
        let (before, after) = images(wrong);
        assert!(check(&before, &post, old, budget).is_err());
        assert!(check(&prefix, &after, old, budget).is_err());
        assert!(check(&before, &after, old, budget).is_err());
    }
}

#[test]
fn personal_relay_restore_links_the_signed_join_and_exact_partial_successor() {
    let PersonalRelay { a, prior, role, mut f, auth, custody, next, r2, spend, .. } = personal_relay_prefix();
    let binding = custody.binding.unwrap();
    let original = f.original_outpoint;
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let check = |r: &AssignmentRoleRow, t: &FundingRelayTermsV2, prev: &FundingRelayCustodyRowV2| {
        open.check_join_predecessor_v2(&a, r, &f, t, r2, 10, &auth, prev)
    };
    check(&role, &next, &custody).unwrap();
    let mut short = a.clone();
    short.source_consent.budget.retention_until = 479;
    assert!(check_bound_join_relay_v2(&short, &f, &auth, &custody, Some(500)).is_err());
    assert!(check(&prior, &next, &custody).is_err());
    for amount in [9, 20, 21] {
        assert!(check(&role, &FundingRelayTermsV2 { expected_amount: amount, ..next }, &custody).is_err());
    }
    let mut pending = custody.clone();
    pending.binding = None;
    assert!(check(&role, &next, &pending).is_err());
    assert!(check(&role, &FundingRelayTermsV2 { custody_until_daa: 509, ..next }, &custody).is_err());
    let (auth2, mut hold) = signed_personal_registration(next, r2);
    hold.binding = Some(FundingRelayBindingV2 {
        origin: spend,
        predecessor: Some(original),
        reservation: assignment_relay_rotation_reservation_v2(spend, f.reservation, hold.reservation),
        ..binding
    });
    f.current_outpoint = Some(next.funding_outpoint);
    f.last_settlement = Some(AcceptedMaterial { origin: spend, digest: Digest([55; 64]) });
    f.fee.paid += 2;
    f.fee.remaining -= 2;
    f.earned_service_due = 0;
    f.validate_shape().unwrap();
    check_bound_join_relay_v2(&a, &f, &auth2, &hold, Some(500)).unwrap();
    // Same live package and same remaining value, but one sompi came
    // from capital, surplus or a fee refund instead of earned service.
    for leg in 0..3 {
        let mut invalid = f.clone();
        invalid.fee.paid -= 1;
        invalid.fee.remaining += 1;
        invalid.earned_service_due += 1;
        let released = match leg {
            0 => {
                invalid.liability_floor -= 1;
                &mut invalid.capital
            }
            1 => &mut invalid.surplus,
            _ => &mut invalid.fee,
        };
        released.refunded += 1;
        released.remaining -= 1;
        invalid.validate_shape().unwrap();
        assert_eq!(invalid.remaining().unwrap(), f.remaining().unwrap());
        assert!(check_bound_join_relay_v2(&a, &invalid, &auth2, &hold, Some(500)).is_err());
    }
    f.fee.paid -= 1;
    f.fee.remaining += 1;
    assert!(check_bound_join_relay_v2(&a, &f, &auth2, &hold, Some(500)).is_err());
}

#[test]
fn duplicate_join_payload_gc_reopens_the_terminal_refund_and_every_predecessor() {
    let PersonalRelay { installed, a, role, mut f, auth, custody, next, r2, spend, .. } = personal_relay_prefix();
    let mut snapshot = PalwStateCarriageV2::from_state(&installed);
    assert!(snapshot.drained_join_relay_v2(&auth, &custody).is_none());
    let final_at = AcceptedOrigin {
        accepting_block: NativeHash64([13; 64]),
        carrier_block: NativeHash64([13; 64]),
        carrier_transaction: NativeHash64([78; 64]),
        accepted_blue_score: 13,
        accepted_daa: 490,
        ..spend
    };
    f.current_outpoint = None;
    f.last_settlement = Some(AcceptedMaterial { origin: final_at, digest: Digest(final_at.carrier_transaction.0) });
    f.fee.paid = 2;
    f.fee.remaining -= 2;
    f.earned_service_due = 0;
    f.liability_floor = 0;
    for leg in [&mut f.fee, &mut f.capital, &mut f.surplus] {
        leg.refunded = leg.remaining;
        leg.remaining = 0;
    }
    let original = f.original_outpoint;
    let service = PalwSettlementObligationV1::assignment_service_v2(a.id(), role.admission.digest, principal(&a.worker_key));
    let refund = |index| PalwSettlementObligationV1::assignment_return_v2(a.id(), original, index, f.consent.payer, 0);
    let mark = |snapshot: &mut PalwStateCarriageV2, obligation, input, amount, at: AcceptedOrigin| {
        let row = assignment_marker(obligation, input, amount, at.accepted_daa);
        snapshot
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((PALW_SETTLEMENT_ONCE_TABLE_V1, row.obligation.id_v1().to_vec()), borsh::to_vec(&row).unwrap());
    };
    insert(&mut snapshot.kernel_route.as_mut().unwrap().aux, Body::AssignmentProverFunding(f.clone()));
    assert!(snapshot.drained_join_relay_v2(&auth, &custody).is_none());
    for (index, amount) in [(1, 3), (2, 10), (3, 5)] {
        mark(&mut snapshot, refund(index), original, amount, final_at);
    }
    assert!(snapshot.drained_join_relay_v2(&auth, &custody).is_none());
    mark(&mut snapshot, service, original, 2, final_at);
    let clocks = (final_at, custody.retention_until_daa, auth.policy.rollback_margin_daa);
    assert_eq!(snapshot.drained_join_relay_v2(&auth, &custody), Some(clocks));

    // Same final balances, earlier service debit. Never collect one
    // package based on the other's clock or on a pending successor.
    let (r, mut c) = signed_personal_registration(FundingRelayTermsV2 { custody_until_daa: 520, ..next }, r2);
    let input = next.funding_outpoint;
    mark(&mut snapshot, service, original, 2, spend);
    insert(&mut snapshot.kernel_route.as_mut().unwrap().aux, Body::FundingRelayAuthorization(r.clone()));
    insert(&mut snapshot.kernel_route.as_mut().unwrap().aux, Body::FundingRelayCustody(c.clone()));
    for (index, amount) in [(1, 3), (2, 10), (3, 5)] {
        mark(&mut snapshot, refund(index), input, amount, final_at);
    }
    assert!(snapshot.drained_join_relay_v2(&auth, &custody).is_none());
    c.binding = Some(FundingRelayBindingV2 {
        origin: spend,
        predecessor: Some(original),
        reservation: assignment_relay_rotation_reservation_v2(spend, f.reservation, c.reservation),
        ..custody.binding.unwrap()
    });
    insert(&mut snapshot.kernel_route.as_mut().unwrap().aux, Body::FundingRelayCustody(c.clone()));
    let clocks = Some((final_at, c.retention_until_daa.max(custody.retention_until_daa), clocks.2));
    assert_eq!(snapshot.drained_join_relay_v2(&auth, &custody), clocks);
    assert_eq!(snapshot.drained_join_relay_v2(&r, &c), clocks);
    // Reopen the same closed J through the selected UTXO restore gate.
    // The poster still owns its initial coin. Neither J input remains.
    let reopen = |snapshot: &PalwStateCarriageV2| {
        use crate::palw_positive_assignment_funds_v2::{SelectedFundingV2, native_assignment_outpoint_v2};
        let mut selected = installed.clone();
        selected.kernel_route.as_mut().unwrap().aux = snapshot.kernel_route.as_ref().unwrap().aux.clone();
        selected.last_point = Some(point(final_at));
        let locks = SelectedFundingV2::read(&selected).unwrap();
        SelectedFundingV2::check_restored_utxos_v2(&selected, |p| {
            Ok(locks.assignment.get(p).map(|(poster, _)| {
                assert_eq!(*p, native_assignment_outpoint_v2(poster.original_outpoint));
                crate::tx::UtxoEntry::new(
                    poster.initial_locked,
                    crate::mldsa87_primitives::p2pkh_mldsa87_spk(&poster.authorization.refund_payload.0),
                    poster.funding_origin.accepted_daa,
                    false,
                )
            }))
        })
    };
    reopen(&snapshot).unwrap();
    // Total 20 and latest score 490 are unchanged. R2 requires the
    // first spend to be exactly 2 at its bound position, then 18.
    mark(&mut snapshot, service, original, 3, spend);
    mark(&mut snapshot, refund(1), input, 2, final_at);
    assert!(reopen(&snapshot).is_err());
    mark(&mut snapshot, service, original, 2, spend);
    mark(&mut snapshot, refund(1), input, 3, AcceptedOrigin { accepted_daa: 489, ..final_at });
    assert!(reopen(&snapshot).is_err());
    mark(&mut snapshot, refund(1), input, 3, final_at);
    reopen(&snapshot).unwrap();
    mark(&mut snapshot, refund(1), original, 3, final_at);
    assert!(snapshot.drained_join_relay_v2(&r, &c).is_none());
    mark(&mut snapshot, refund(1), input, 3, final_at);
    mark(&mut snapshot, service, original, 1, spend);
    assert!(snapshot.drained_join_relay_v2(&auth, &custody).is_none());
    mark(&mut snapshot, service, original, 2, spend);
    let old = NativeRowKey::FundingRelayCustody { funding: original, purpose: next.funding_purpose };
    snapshot.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, old.encode()));
    assert!(snapshot.drained_join_relay_v2(&r, &c).is_none());
}

fn personal_registration_delta(terms: FundingRelayTermsV2, at: AcceptedOrigin) -> PalwStateDeltaV2 {
    let (auth, custody) = signed_personal_registration(terms, at);
    PalwStateDeltaV2 {
        point: point(at),
        entries: vec![write(None, Body::FundingRelayAuthorization(auth)), write(None, Body::FundingRelayCustody(custody))],
    }
}

#[test]
fn personal_rotation_selects_only_the_signed_previous_lock_and_never_installs_another_role() {
    use crate::palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2};
    use misaka_palw_positive_contract::assignment::funding_relay_policy::FundingRelayAuxScanBudgetV2;
    let PersonalRelay { installed, a, role, f, next, r2, .. } = personal_relay_prefix();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1::default();
    let fence = relay_probe::relay_fence(0);
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let owner = |state: &PalwChainStateV2, terms: &FundingRelayTermsV2, at, open| {
        let builder = TransitionBuilder::new(state, &params, false, false, false, false, &extras);
        let mut budget = FundingRelayAuxScanBudgetV2::new(&fence.physical).unwrap();
        builder.personal_rotation_key_v2(&a, open, terms, at, fence.policy.rollback_margin_daa, &mut budget)
    };
    assert_eq!(owner(&installed, &next, r2, open).unwrap(), role.key);
    assert!(owner(&installed, &next, f.funding_origin, open).is_err());
    assert!(owner(&installed, &next, r2, AssignmentRelayOpenV2 { refund_before: 501, ..open }).is_err());
    let mut retired = installed.clone();
    let role_key = NativeRowKey::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Prover, bond: role.bond };
    edit(&mut retired.kernel_route.as_mut().unwrap().aux, role_key.clone(), |body| {
        let Body::AssignmentRole(r) = body else { panic!() };
        r.retired = true;
    });
    assert_eq!(owner(&retired, &next, r2, open).unwrap(), role.key);
    retired.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, role_key.encode()));
    assert!(owner(&retired, &next, r2, open).is_err());

    let delta = personal_registration_delta(next, r2);
    let live = apply_delta_v2(&installed, &delta, &params).unwrap();
    assert!(apply_delta_prefix_v2(&installed, &delta, 1, &params).is_err());
    assert!(apply_delta_v2(&live, &delta, &params).is_err());
    let old = &installed.kernel_route.as_ref().unwrap().aux;
    let new = &live.kernel_route.as_ref().unwrap().aux;
    assert_eq!(old.len() + 2, new.len());
    assert!(old.iter().all(|(k, v)| new.get(k) == Some(v)));
    validate_positive_aux_restore_v2(new).unwrap();
    let undo = revert_delta_v2(&live, &delta, &params).unwrap();
    assert_eq!(undo.state_root(), installed.state_root());
    assert_eq!(apply_delta_v2(&undo, &delta, &params).unwrap().state_root(), live.state_root());

    // Re-sign the malformed declarations. Both package signatures can
    // be valid while the proposed R2 does not belong to this current J.
    let mut other = next;
    let RelayTargetV2::Continuation { original_contract, .. } = &mut other.target else { panic!() };
    original_contract.0[0] ^= 1;
    for bad in [other, FundingRelayTermsV2 { expected_amount: 9, ..next }, FundingRelayTermsV2 { expected_amount: 20, ..next }] {
        assert!(owner(&installed, &bad, r2, open).is_err());
        assert!(apply_delta_v2(&installed, &personal_registration_delta(bad, r2), &params).is_err());
    }
}

#[test]
fn pending_join_snapshot_reopens_the_signed_predecessor_and_preserves_competing_outputs() {
    let PersonalRelay { installed, f, next, r2, .. } = personal_relay_prefix();
    let rows = &installed.kernel_route.as_ref().unwrap().aux;
    let append = |rows: &mut PositiveAuxRowsV2, terms, origin| {
        let (auth, hold) = signed_personal_registration(terms, origin);
        insert(rows, Body::FundingRelayAuthorization(auth));
        insert(rows, Body::FundingRelayCustody(hold));
    };
    let mut live = rows.clone();
    append(&mut live, next, r2);
    let mut second = next;
    let RelayTargetV2::Continuation { parent_spend, .. } = &mut second.target else { panic!() };
    *parent_spend = NativeHash64([91; 64]);
    second.funding_outpoint.transaction = *parent_spend;
    let registered =
        AcceptedOrigin { carrier_transaction: NativeHash64([90; 64]), accepted_tx_ordinal: r2.accepted_tx_ordinal + 1, ..r2 };
    append(&mut live, second, registered);
    validate_positive_aux_restore_v2(&live).unwrap();

    let mut other = second;
    let RelayTargetV2::Continuation { original_contract, .. } = &mut other.target else { panic!() };
    original_contract.0[0] ^= 1;
    for bad in [other, FundingRelayTermsV2 { expected_amount: 9, ..second }, FundingRelayTermsV2 { expected_amount: 20, ..second }] {
        let mut changed = live.clone();
        append(&mut changed, bad, registered);
        assert!(validate_positive_aux_restore_v2(&changed).is_err());
    }
    let mut missing = live;
    for key in [
        NativeRowKey::FundingRelayAuthorization { funding: f.original_outpoint, purpose: next.funding_purpose },
        NativeRowKey::FundingRelayCustody { funding: f.original_outpoint, purpose: next.funding_purpose },
    ] {
        assert!(missing.remove(&(KERNEL_AUX_TABLE, key.encode())).is_some());
    }
    assert!(validate_positive_aux_restore_v2(&missing).is_err());
}

#[test]
fn retired_join_competitor_uses_the_original_capital_after_another_partial_debit() {
    let PersonalRelay { a, mut role, mut f, next, r2, spend, .. } = personal_relay_prefix();
    role.retired = true;
    let other = AcceptedOrigin { carrier_transaction: NativeHash64([85; 64]), ..spend };
    f.current_outpoint = Some(NativeOutpoint { transaction: other.carrier_transaction, index: 1 });
    f.last_settlement = Some(AcceptedMaterial { origin: other, digest: Digest([55; 64]) });
    f.fee.paid += 2;
    f.fee.remaining -= 2;
    f.earned_service_due = 0;
    let check = |terms| {
        let (auth, _) = signed_personal_registration(terms, r2);
        AssignmentRelayOpenV2::check_competing_join_rotation_v2(&a, &role, &f, &auth)
    };
    // The losing proposal may exceed the later balance, never the
    // original lock, and cannot spend any capital reserved at Join.
    check(FundingRelayTermsV2 { expected_amount: 19, ..next }).unwrap();
    for amount in [9, 20] {
        assert!(check(FundingRelayTermsV2 { expected_amount: amount, ..next }).is_err());
    }
    let mut wrong = next;
    let RelayTargetV2::Continuation { original_contract, .. } = &mut wrong.target else { panic!() };
    original_contract.0[0] ^= 1;
    assert!(check(wrong).is_err());
}

#[test]
fn personal_rotation_limits_count_pending_by_prover_and_keep_expired_continuations_charged() {
    use crate::palw_state_v2::{apply_delta_v2, revert_delta_v2};
    use misaka_palw_positive_contract::assignment::funding_relay_policy::{FundingRelayAuxScanBudgetV2, FundingRelayPolicyV2};
    let PersonalRelay { installed, next, r2, .. } = personal_relay_prefix();
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let fence = relay_probe::relay_fence(0);
    let delta = personal_registration_delta(next, r2);
    let live = apply_delta_v2(&installed, &delta, &params).unwrap();
    let mut candidate = next;
    candidate.funding_outpoint.transaction = NativeHash64([78; 64]);
    let RelayTargetV2::Continuation { parent_spend, .. } = &mut candidate.target else { panic!() };
    *parent_spend = candidate.funding_outpoint.transaction;
    let room = |state: &PalwChainStateV2, terms: &FundingRelayTermsV2, daa, policy: FundingRelayPolicyV2| {
        let mut budget = FundingRelayAuxScanBudgetV2::new(&fence.physical).unwrap();
        state.check_initial_relay_slots_v2(daa, terms, &policy, &mut budget)
    };
    let personal = FundingRelayPolicyV2 { max_pending_per_prover: 1, ..fence.policy };
    let account = FundingRelayPolicyV2 { max_account_candidates: 1, ..fence.policy };
    let total = FundingRelayPolicyV2 { max_account_continuations: 1, ..fence.policy };
    let now = r2.accepted_daa;
    let end = next.custody_until_daa;
    room(&live, &candidate, now, FundingRelayPolicyV2 { max_pending_per_poster: 1, ..fence.policy }).unwrap();
    assert!(room(&live, &candidate, now, account).is_err());
    assert!(room(&live, &candidate, end - 1, personal).is_err());
    room(&live, &candidate, end, personal).unwrap();
    room(&live, &candidate, end, account).unwrap();
    assert!(room(&live, &candidate, end, total).is_err());
    let mut different = candidate;
    different.assignment.0.0[0] ^= 1;
    assert!(room(&live, &different, now, personal).is_err());
    room(&live, &different, now, account).unwrap();
    let undo = revert_delta_v2(&live, &delta, &params).unwrap();
    for policy in [personal, account, total] {
        room(&undo, &candidate, now, policy).unwrap();
    }
}

// Historical DATA only. The registration uses the original payer's two
// signatures. No script execution or new r1 admission is asserted here.
#[test]
fn personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output() {
    personal_service_replay(false);
}

#[test]
fn personal_service_rejects_a_payer_output_even_with_the_matching_transaction_id_and_r2() {
    personal_service_replay(true);
}

fn personal_service_replay(wrong_recipient: bool) {
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        palw_state_v2::{apply_delta_prefix_v2, apply_delta_v2, revert_delta_v2},
        tx::{TransactionInput, TransactionOutput},
    };
    let PersonalRelay { installed, a, role, f, mut next, r2, mut spend, .. } = personal_relay_prefix();
    let id = a.id();
    let owner = principal(&a.worker_key);
    let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&a.worker_key).as_bytes());
    let payer = kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes();
    let script = p2pkh_mldsa87_spk(&payer);
    let mut body = vec![1, 0, 176];
    body.extend(
        borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::SettleAssignment {
                assignment: id,
                case: None,
                receipts: vec![role.admission],
            },
        })
        .unwrap(),
    );
    let tx = Transaction::new(
        0,
        vec![TransactionInput::new(native_assignment_outpoint_v2(f.original_outpoint), vec![], 0, 1)],
        vec![
            TransactionOutput::new(2, p2pkh_mldsa87_spk(if wrong_recipient { &payer } else { &recipient.0 })),
            TransactionOutput::new(18, script.clone()),
        ],
        0,
        crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        body,
    );
    let populated = [UtxoEntry::new(20, script.clone(), f.funding_origin.accepted_daa, false)];
    spend.carrier_transaction = NativeHash64(tx.id().as_bytes());
    next.funding_outpoint.transaction = spend.carrier_transaction;
    let RelayTargetV2::Continuation { parent_spend, .. } = &mut next.target else { panic!() };
    *parent_spend = spend.carrier_transaction;
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0)
        .unwrap()
        .with_settlement_once_from(Some(0));
    let registration = personal_registration_delta(next, r2);
    let prefix = apply_delta_v2(&installed, &registration, &params).unwrap();
    let rows = PositiveRowsV2::new(&prefix);
    let rooted = rows.assignment(id).unwrap();
    let key = NativeRowKey::FundingRelayCustody { funding: next.funding_outpoint, purpose: next.funding_purpose };
    let Body::FundingRelayCustody(pending) = rows.read(key).unwrap().unwrap().body else { panic!() };
    let mut bound = pending.clone();
    bound.binding = Some(FundingRelayBindingV2 {
        origin: spend,
        original_funding: f.original_outpoint,
        predecessor: f.current_outpoint,
        original_contract: f.consent.id(),
        reservation: assignment_relay_rotation_reservation_v2(spend, f.reservation, pending.reservation),
    });
    let boundary =
        AssignmentControlBoundaryV2::from_actual_data_v2(id, spend, registration.point.block, prefix.state_root(), 0, &populated, 0)
            .unwrap();
    let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &tx.payload[3..], 16384).unwrap();
    let head = rooted.journal;
    let frame =
        assignment_frame_v2(id, head.next_ordinal, head.last_frame, AssignmentJournalEventKindV2::Settlement, spend, &payload, 16384)
            .unwrap();
    let new_head = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    let once = PalwSettlementObligationV1::assignment_service_v2(id, role.admission.digest, owner);
    let marker = assignment_marker(once, f.original_outpoint, 2, spend.accepted_daa);
    let row = AssignmentSettlementRow {
        assignment: id,
        funding: AssignmentSettlementFundingV2::Prover(role.bond),
        leg: AssignmentSettlementLegV2::ServiceFee,
        party: owner,
        ordinal: 0,
        debit: f.original_outpoint,
        origin: spend,
        amount: 2,
        receipt: role.admission,
        once: AcceptedMaterial { origin: spend, digest: Digest(once.id_v1()) },
        recipient,
    };
    let mut after = f.clone();
    after.earned_service_due = 0;
    after.fee.paid = 2;
    after.fee.remaining = 3;
    after.current_outpoint = Some(next.funding_outpoint);
    after.last_settlement = Some(frame.payload);
    let mut updated = rooted.assignment.clone();
    updated.last_event = spend;
    let delta = PalwStateDeltaV2 {
        point: point(spend),
        entries: vec![
            PalwDeltaEntryV2::KernelRouteRow {
                table: PALW_SETTLEMENT_ONCE_TABLE_V1,
                key: once.id_v1().to_vec(),
                old: None,
                new: Some(borsh::to_vec(&marker).unwrap()),
            },
            write(None, Body::AssignmentSettlement(row)),
            write(Some(Body::FundingRelayCustody(pending)), Body::FundingRelayCustody(bound)),
            write(Some(Body::AssignmentProverFunding(f.clone())), Body::AssignmentProverFunding(after.clone())),
            write(Some(Body::Assignment(rooted.assignment)), Body::Assignment(updated)),
            write(None, Body::AssignmentJournalFrame(frame)),
            write(Some(Body::AssignmentJournalHead(head)), Body::AssignmentJournalHead(new_head)),
        ],
    };
    for cut in 1..delta.entries.len() {
        assert!(apply_delta_prefix_v2(&prefix, &delta, cut, &params).is_err(), "incomplete J event at {cut}");
    }
    let tip = apply_delta_v2(&prefix, &delta, &params).unwrap();
    let aux = &tip.kernel_route.as_ref().unwrap().aux;
    validate_positive_aux_restore_v2(aux).unwrap();
    // Restoring a selected image has no predecessor CAS. Keep the paid
    // amount, obligation, debit, party and receipt digest identical while
    // changing only the payout or the claimed position of the service.
    let mut redirected = row;
    redirected.recipient = Digest(payer);
    let mut moved = row;
    moved.receipt.origin = r2;
    for changed in [redirected, moved] {
        let mut altered = aux.clone();
        insert(&mut altered, Body::AssignmentSettlement(changed));
        assert!(validate_positive_aux_restore_v2(&altered).is_err());
        insert(&mut altered, Body::AssignmentSettlement(row));
        validate_positive_aux_restore_v2(&altered).unwrap();
    }
    let now = PositiveRowsV2::new(&tip).assignment(id).unwrap();
    assert_eq!(now.funding, rooted.funding);
    let mut following = now.funding.clone();
    let later =
        AcceptedOrigin { accepted_tx_ordinal: spend.accepted_tx_ordinal + 1, carrier_transaction: NativeHash64([87; 64]), ..spend };
    following.last_settlement = Some(AcceptedMaterial { origin: later, digest: Digest([92; 64]) });
    super::super::rotation::previous_cursor(aux, &now.assignment, &now.funding, &following).unwrap();
    let mut missing_binding = aux.clone();
    missing_binding.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    assert!(super::super::rotation::previous_cursor(&missing_binding, &now.assignment, &now.funding, &following).is_err());
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let archived = |delta: &PalwStateDeltaV2, tx: &Transaction| {
        boundary.check_archived_assignment_debit_v2((&prefix, &tip), delta, (frame, Some(open)), tx, &populated, None)
    };
    boundary.check_populated_data(&tx, &populated, 0).unwrap();
    let payment = (&tx, populated.as_slice(), 0);
    let states = (&prefix, &tip, &tip);
    if wrong_recipient {
        assert!(archive::join_step(states, payment, &frame, &after).is_err());
        assert!(archived(&delta, &tx).is_err());
        return;
    }
    archived(&delta, &tx).unwrap();
    assert_eq!(
        boundary.archived_assignment_projection_v2((&prefix, &tip), &delta, (frame, Some(open)), &tx, &populated, None).unwrap(),
        None
    );
    check_next_service(aux, new_head, next.funding_outpoint, row, marker);
    assert_eq!(archive::join_step(states, payment, &frame, &after).unwrap(), f);
    assert!(archive::join_step((&tip, &tip, &tip), payment, &frame, &after).is_err());
    assert!(archive::join_step(states, (&tx, &populated, 1), &frame, &after).is_err());
    let mut altered = populated.clone();
    altered[0].amount += 1;
    assert!(archive::join_step(states, (&tx, &altered, 0), &frame, &after).is_err());
    for key in [
        (PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec()),
        (KERNEL_AUX_TABLE, Body::AssignmentSettlement(row).key().encode()),
    ] {
        let mut lost = tip.clone();
        lost.kernel_route.as_mut().unwrap().aux.remove(&key).unwrap();
        assert!(archive::join_step((&prefix, &lost, &tip), payment, &frame, &after).is_err());
        assert!(archive::join_step((&prefix, &tip, &lost), payment, &frame, &after).is_err());
    }
    let mut displaced = tip.clone();
    insert(&mut displaced.kernel_route.as_mut().unwrap().aux, Body::AssignmentSettlement(redirected));
    assert!(archive::join_step((&prefix, &displaced, &displaced), payment, &frame, &after).is_err());
    let mut changed = after.clone();
    changed.liability_floor -= 1;
    assert!(archive::join_step(states, payment, &frame, &changed).is_err());
    let mut changed = frame;
    changed.payload.digest.0[0] ^= 1;
    assert!(archive::join_step(states, payment, &changed, &after).is_err());
    for invalid in [
        None,
        Some(AssignmentRelayOpenV2 { refund_before: 501, ..open }),
        Some(AssignmentRelayOpenV2 { material: role.admission, ..open }),
    ] {
        assert!(
            boundary.check_archived_assignment_debit_v2((&prefix, &tip), &delta, (frame, invalid), &tx, &populated, None).is_err()
        );
    }
    assert!(boundary.check_archived_poster_debit_v2((&prefix, &tip), &delta, frame, &tx, &populated, None).is_err());
    let mut torn = tip.clone();
    let frame_key = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: head.next_ordinal };
    torn.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, frame_key.encode())).unwrap();
    assert!(archive::join_step((&prefix, &torn, &tip), payment, &frame, &after).is_err());
    assert!(
        boundary.check_archived_assignment_debit_v2((&prefix, &torn), &delta, (frame, Some(open)), &tx, &populated, None).is_err()
    );
    assert!(apply_delta_v2(&tip, &delta, &params).is_err());
    let recovered = revert_delta_v2(&tip, &delta, &params).unwrap();
    assert_eq!(recovered.state_root(), prefix.state_root());
    assert_eq!(apply_delta_v2(&recovered, &delta, &params).unwrap().state_root(), tip.state_root());
    for index in 0..delta.entries.len() {
        let mut missing = delta.clone();
        missing.entries.remove(index);
        assert!(apply_delta_v2(&prefix, &missing, &params).is_err());
        assert!(revert_delta_v2(&tip, &missing, &params).is_err());
        assert!(archived(&missing, &tx).is_err());
    }
    for index in [1, 2, 3, 4] {
        let mut changed = delta.clone();
        mutate(&mut changed.entries[index], |r| match r {
            Body::AssignmentSettlement(s) => s.recipient.0[0] ^= 1,
            Body::FundingRelayCustody(c) => c.binding.as_mut().unwrap().reservation.digest.0[0] ^= 1,
            Body::AssignmentProverFunding(j) => j.liability_floor -= 1,
            Body::Assignment(a) => a.last_event.accepted_tx_ordinal += 1,
            _ => panic!(),
        });
        assert!(apply_delta_v2(&prefix, &changed, &params).is_err());
        assert!(archived(&changed, &tx).is_err());
    }
    let mut detached = row;
    detached.receipt.digest.0[0] ^= 1;
    assert!(
        crate::palw_positive_rows_v2::restore::check_replayed_join_service_v2(&prefix.kernel_route.as_ref().unwrap().aux, &detached)
            .is_err()
    );
}

// Add a typed journal reference to the actual post-payment image above.
// This checks the debit links only. No carrier admission or new entitlement.
fn check_next_service(
    aux: &PositiveAuxRowsV2,
    head: AssignmentJournalHeadRow,
    debit: NativeOutpoint,
    first: AssignmentSettlementRow,
    marker: PalwSettlementOnceRowV1,
) {
    use misaka_palw_positive_contract::assignment::journal::{AssignmentMetadataPurposeV2, AssignmentMetadataReceiptV2};
    let mut rows = aux.clone();
    let at = |index| AcceptedOrigin {
        accepted_tx_ordinal: first.origin.accepted_tx_ordinal + u32::from(index),
        carrier_transaction: NativeHash64([index; 64]),
        ..first.origin
    };
    let receipt = AssignmentMetadataReceiptV2 {
        version: 2,
        revision: 1,
        assignment: first.assignment,
        purpose: AssignmentMetadataPurposeV2::FixedMetadataRetention,
        provider: first.party,
        bytes: 1,
        work: 1,
        fee: 1,
        schedule: Digest([9; 64]),
    };
    let frame = assignment_frame_v2(
        first.assignment,
        head.next_ordinal,
        head.last_frame,
        AssignmentJournalEventKindV2::MetadataReceipt,
        at(71),
        &borsh::to_vec(&receipt).unwrap(),
        4096,
    )
    .unwrap();
    let updated = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
    insert(&mut rows, Body::AssignmentJournalFrame(frame));
    insert(&mut rows, Body::AssignmentJournalHead(updated));
    let once = PalwSettlementObligationV1::assignment_service_v2(first.assignment, frame.payload.digest, first.party);
    let second = AssignmentSettlementRow {
        debit,
        origin: at(72),
        ordinal: 1,
        receipt: frame.payload,
        amount: 1,
        once: AcceptedMaterial { origin: at(72), digest: Digest(once.id_v1()) },
        ..first
    };
    let check = crate::palw_positive_rows_v2::restore::check_replayed_join_service_v2;
    check(&rows, &second).unwrap();
    let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, first.once.digest.0.to_vec());
    // The worker can receive an intervening payment from a different
    // source. Its ordinal is adjacent, but its amount is irrelevant.
    let mut interleaved = rows.clone();
    let between = AssignmentSettlementRow {
        funding: AssignmentSettlementFundingV2::Poster,
        debit: NativeOutpoint { transaction: NativeHash64([90; 64]), index: 1 },
        origin: at(70),
        ordinal: 1,
        once: AcceptedMaterial { origin: at(70), digest: Digest([91; 64]) },
        ..first
    };
    insert(&mut interleaved, Body::AssignmentSettlement(between));
    check(&interleaved, &AssignmentSettlementRow { ordinal: 2, ..second }).unwrap();
    // The receipt and current coin cannot replace the first actual payment.
    let mut absent = rows.clone();
    absent.remove(&key).unwrap();
    assert!(check(&absent, &second).is_err());
    let admission = AssignmentSettlementRow {
        receipt: first.receipt,
        once: AcceptedMaterial { origin: second.origin, digest: first.once.digest },
        ..second
    };
    assert!(check(&rows, &admission).is_err());
    assert!(check(&absent, &admission).is_err());
    let mut missing = rows.clone();
    let previous = NativeRowKey::AssignmentSettlement {
        assignment: first.assignment,
        party: first.party,
        leg: first.leg,
        ordinal: first.ordinal,
    };
    missing.remove(&(KERNEL_AUX_TABLE, previous.encode())).unwrap();
    assert!(check(&missing, &second).is_err());
    let mut repriced = rows.clone();
    insert(&mut repriced, Body::AssignmentSettlement(AssignmentSettlementRow { amount: 1, ..first }));
    repriced.insert(key.clone(), borsh::to_vec(&assignment_marker(marker.obligation, first.debit, 1, marker.settled_daa)).unwrap());
    assert!(check(&repriced, &second).is_err());
    for wrong in [
        assignment_marker(marker.obligation, first.debit, 1, marker.settled_daa),
        assignment_marker(marker.obligation, first.debit, marker.amount, marker.settled_daa + 1),
        assignment_marker(marker.obligation, debit, marker.amount, marker.settled_daa),
    ] {
        rows.insert(key.clone(), borsh::to_vec(&wrong).unwrap());
        assert!(check(&rows, &second).is_err());
    }
}
