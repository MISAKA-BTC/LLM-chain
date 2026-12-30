use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_tb1::material_supplier::AttributionPolicy;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn inputs(n: u64) -> Pair {
    [TransactionOutpoint::new(h(n), 0), TransactionOutpoint::new(h(n + 1), 0)]
}
fn at(n: u64) -> Observed {
    Observed { block: h(n), daa: 100, ms: 600 }
}
fn reply(from: u64, to: u64, who: u64) -> Charges {
    let [a, b] = inputs(from);
    ((h(to), a, h(who), 7), Some((h(to + 1), b, h(who), 4)))
}
fn frozen() -> Frozen {
    let terms =
        SupplierTerms { bond: PalwBondKeyV2(inputs(90)[0]), lot: 1, principal: 20, maximum_total_fee: 33, max_until_exclusive: 500 };
    let grant = SupplierFunding {
        attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 2, protected_pair_mass: 400, relay_sompi_per_kg: 2 },
        inputs: inputs(7),
        fees: [7, 4],
        reuse_response_change: true,
    };
    (h(4), [1; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN], terms, grant)
}
fn route() -> Route {
    Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
}

#[test]
fn response_grant_and_later_change_cannot_reuse_the_same_contract_source() {
    let reservation = h(9);
    let mut state = State::genesis();
    let mut r = route();
    let original = inputs(7);
    assert!(state.gc2_court_response_inputs_v3(reservation, original).is_err());
    // Only the reservation index is under test. No signed grant is created.
    r.aux.insert((TABLE, key(REGISTER, reservation)), vec![]);
    state.kernel_route = Some(r);
    for pair in [original, inputs(11)] {
        state.gc2_court_response_inputs_v3(reservation, pair).unwrap();
        assert!(state.gc2_court_response_inputs_v3(reservation, [pair[0]; 2]).is_err());
        for point in pair {
            let k = (TABLE, key(SOURCE, court::accepted::source(point).unwrap()));
            let put = |s: &mut State, id: Hash64| {
                s.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&id).unwrap());
            };
            put(&mut state, reservation);
            assert!(state.gc2_court_response_inputs_v3(reservation, pair).is_err());
            put(&mut state, h(10));
            state.gc2_court_response_inputs_v3(reservation, pair).unwrap();
            state.kernel_route.as_mut().unwrap().aux.remove(&k);
        }
    }
}

#[test]
fn a_paid_material_turn_cannot_consume_another_reservations_source() {
    let mut r = route();
    let point = inputs(7)[0];
    let k = (TABLE, key(SOURCE, court::accepted::source(point).unwrap()));
    separate(&r, InputUse::Paid, point).unwrap();
    r.aux.insert(k.clone(), borsh::to_vec(&h(10)).unwrap());
    // Ownership alone does not prove a spend. A reply actually paying
    // with this output would also consume the other grant's principal.
    separate(&r, InputUse::Assigned(h(9)), point).unwrap();
    assert!(separate(&r, InputUse::Paid, point).is_err());
    separate(&r, InputUse::Paid, TransactionOutpoint::new(point.transaction_id, 1)).unwrap();
    r.aux.remove(&k);
    separate(&r, InputUse::Paid, point).unwrap();
}

#[test]
fn response_pair_replays_by_input_even_at_equal_clocks_and_third_parties_do_not_spend_allowance() {
    let (_, _, terms, grant) = frozen();
    let mut replies = Account::default();
    replies.record_fees(at(15), reply(11, 13, 2), true).unwrap();
    replies.record_fees(at(12), reply(7, 11, 2), true).unwrap();
    replies.record_fees(at(14), reply(40, 50, 99), true).unwrap();
    replies.record_fees(at(31), reply(60, 70, 2), false).unwrap();
    let info = replies.derive(h(2), terms, grant, true).unwrap();
    assert_eq!(info.current, inputs(13));
    assert_eq!((info.remaining, info.supplier_paid, info.third_party_paid), (11, 22, 11));
    let mut sibling = Account::default();
    sibling.record_fees(at(12), reply(7, 11, 2), true).unwrap();
    let prior = sibling.derive(h(2), terms, grant, true).unwrap();
    assert_eq!(prior.current, inputs(11));
    assert_eq!(prior.remaining, 22);
    let mut route = route();
    let claim = h(103);
    for input in info.current {
        route.aux.insert((TABLE, supplier_input_key(input)), borsh::to_vec(&claim).unwrap());
    }
    route.aux.insert((TABLE, public_key(SUPPLIER_FEE_REMAINING, claim)), borsh::to_vec(&info.remaining).unwrap());
    assert!(current(&route, claim, info).is_err());
    route.aux.insert((TABLE, public_key(SUPPLIER_CHANGE, claim)), borsh::to_vec(&info.current).unwrap());
    current(&route, claim, info).unwrap();
    assert!(current(&route, claim, prior).is_err());
    assert!(current(&route, claim, court::ResponseFunding { held: false, ..info }).is_err());
    for point in info.current {
        route.aux.insert((TABLE, supplier_input_key(point)), borsh::to_vec(&h(501)).unwrap());
    }
    assert!(current(&route, claim, info).is_err());
    current(&route, claim, court::ResponseFunding { held: false, ..info }).unwrap();
}

#[test]
fn released_funded_turn_uses_the_change_chain_before_requesting_tied_headers() {
    use crate::palw_state_v2::qf1_terminal_court::{MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_INPUTS};
    let (claim, actor, block) = (h(91), h(92), h(93));
    let (_, _, terms, grant) = frozen();
    let mut account = Account::default();
    account
        .record(
            actor,
            Duty {
                owner: (h(74), terms.bond, terms.lot),
                deadline: 111,
                request: Observed { daa: 95, ..at(73) },
                paid: reply(35, 37, 9),
                reply: None,
                inconclusive: None,
            },
        )
        .unwrap();
    // 33 total, 11 per pair. All three responses are at the same DAA.
    // Reconstruct from the spend chain, regardless of page order.
    for (from, to, id) in [(13, 15, 22), (7, 11, 23), (11, 13, 21)] {
        account.record_fees(at(id), reply(from, to, 2), true).unwrap();
    }
    let mut r = route();
    let scoped = |tag: &[u8; 8]| (TABLE, [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
    r.aux.insert((TABLE, public_key(SUPPLIER_FUNDING, claim)), borsh::to_vec(&grant).unwrap());
    r.aux.insert(scoped(MATERIAL_EMPTY_BLOCK), borsh::to_vec(&(block, 100u64)).unwrap());
    let mut state = State::genesis();
    state.kernel_route = Some(r);
    let mut check = |account: &mut Account, pair| {
        account.receipts.responses = Some(account.derive(h(2), terms, grant, false).unwrap());
        state.kernel_route.as_mut().unwrap().aux.insert(scoped(MATERIAL_FUNDED_INPUTS), borsh::to_vec(&(block, pair)).unwrap());
        account.receipts.released_funded_tie_v3(&state, claim)
    };
    assert_eq!(check(&mut account, grant.inputs).unwrap(), None);
    assert_eq!(check(&mut account, inputs(13)).unwrap(), None);
    assert!(check(&mut account, inputs(15)).is_err());
    // A separate voluntary payment by the supplier can matter only
    // when it crosses the remaining margin.
    account.record_fees(at(24), reply(41, 43, 2), true).unwrap();
    assert_eq!(check(&mut account, inputs(11)).unwrap(), None);
    assert_eq!(check(&mut account, inputs(13)).unwrap(), Some((block, 100)));
}

#[test]
fn funded_turn_reopens_the_signed_allowance_before_a_tied_voluntary_reference_fee() {
    let (_, _, terms, grant) = frozen();
    let mut account = Account::default();
    // The supplier paid the two earlier replies from different inputs.
    // A request by that payer and a third-party response spend no allowance.
    for (block, paid, response) in
        [(30, reply(7, 11, 2), true), (31, reply(40, 50, 2), true), (32, reply(60, 70, 2), false), (33, reply(80, 90, 8), true)]
    {
        account.record_fees(Observed { daa: 99, ..at(block) }, paid, response).unwrap();
    }
    // The reference alone uses the supplier's allowance. Its paired
    // response has another payer and is not a rotation of the grant.
    let mut mixed = reply(100, 110, 8);
    mixed.1.as_mut().unwrap().2 = h(2);
    account.record_fees(at(34), mixed, true).unwrap();
    let info = account.derive(h(2), terms, grant, false).unwrap();
    assert_eq!((info.current, info.supplier_paid, info.remaining), (inputs(11), 26, 7));
    account.receipts.responses = Some(info);
    let check = |before| {
        let mut tied = Some(before);
        account.receipts.check_funded_response_allowance_v3(grant, 100, |block| {
            assert_eq!(block, h(34));
            tied.take().unwrap()
        })
    };
    check(Ok(false)).unwrap(); // 11 left at the observation, 7 at release
    assert!(check(Ok(true)).is_err());
    assert_eq!(check(Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(account.receipts.check_funded_response_allowance_v3(grant, 101, |_| panic!("no tie")).is_err());
    check(Ok(false)).unwrap();
}

#[test]
fn voluntary_excess_never_mints_change_and_a_cyclic_or_reverse_chain_is_rejected() {
    let (_, _, terms, grant) = frozen();
    let mut replies = Account::default();
    let mut high = reply(7, 11, 2);
    high.0.3 = 37;
    replies.record_fees(at(10), high, true).unwrap();
    let info = replies.derive(h(2), terms, grant, true).unwrap();
    assert_eq!((info.remaining, info.supplier_paid, info.current), (0, 41, grant.inputs));
    let mut bad = Account::default();
    bad.record_fees(at(10), reply(7, 11, 2), true).unwrap();
    bad.record_fees(at(12), reply(11, 7, 2), true).unwrap();
    assert!(bad.derive(h(2), terms, grant, true).is_err());
    let mut reverse = Account::default();
    reverse.record_fees(at(10), reply(7, 11, 2), true).unwrap();
    reverse.record_fees(Observed { ms: 599, ..at(12) }, reply(11, 14, 2), true).unwrap();
    assert!(reverse.derive(h(2), terms, grant, true).is_err());
    assert!(reverse.record_fees(at(14), reply(7, 19, 2), true).is_err());
}

#[test]
fn native_response_snapshot_requires_exact_record_size_and_paired_original() {
    let mut state = State::genesis();
    state.kernel_route = Some(route());
    check_response_restore(&state).unwrap();
    let mut r = route();
    let claim = h(8);
    let key = key(RESPONSE, claim);
    let raw = borsh::to_vec(&frozen()).unwrap();
    assert_eq!(raw.len() as u64, court::registration::RESPONSE_RECORD_BYTES);
    let delta = Entry::KernelRouteRow { table: TABLE, key: key.clone(), old: None, new: Some(raw.clone()) };
    assert_eq!(
        (borsh::to_vec(&(TABLE, &key, &raw)).unwrap().len() + borsh::to_vec(&delta).unwrap().len()) as u64,
        court::registration::RESPONSE_HISTORY_BYTES
    );
    let mut reader = NativeWireReaderV1::new(&raw[..], raw.len() as u64);
    replay::scan(&key, &mut reader).unwrap().unwrap();
    assert_eq!(reader.remaining(), 0);
    let n = raw.len() - 1;
    assert!(replay::scan(&key, &mut NativeWireReaderV1::new(&raw[..n], n as u64)).unwrap().is_err());
    r.aux.insert((TABLE, key), raw);
    assert!(validate_snapshot(&r).is_err());
    state.kernel_route = Some(r);
    assert!(check_response_restore(&state).is_err());
    assert!(check_kept_reply(state.kernel_route.as_ref().unwrap(), claim, h(9)).is_err());
}

#[test]
fn grant_mirror_requires_one_creation_of_each_native_source_earlier_in_the_same_delta() {
    let claim = h(6);
    let mut delta = PalwStateDeltaV2 {
        point: Point { block: h(2), daa_score: 10, blue_score: 12, subsidy: 0 },
        entries: [SUPPLIER_TERMS, SUPPLIER_FUNDING, SUPPLIER_FEE_REMAINING]
            .into_iter()
            .map(|tag| Entry::KernelRouteRow { table: TABLE, key: public_key(tag, claim), old: None, new: Some(vec![]) })
            .collect(),
    };
    assert!(!issued_here(&delta, 2, claim));
    assert!(!issued_here(&delta, 3, h(7)));
    assert!(issued_here(&delta, 3, claim));
    delta.entries.push(delta.entries[0].clone());
    assert!(!issued_here(&delta, 4, claim));
}

#[test]
fn restore_counts_only_this_protocols_two_assigned_inputs_and_rejects_lingering_owners() {
    let mut state = route();
    let claim = h(23);
    state.aux.insert((TABLE, key(RESPONSE, claim)), vec![]);
    let put = |r: &mut Route, pair: Pair, owner| {
        for input in pair {
            r.aux.insert((TABLE, supplier_input_key(input)), borsh::to_vec(&owner).unwrap());
        }
    };
    put(&mut state, inputs(11), claim);
    check_owner_count(&state, 1).unwrap();
    put(&mut state, inputs(7), claim);
    assert!(check_owner_count(&state, 1).is_err());
    put(&mut state, inputs(7), h(24));
    check_owner_count(&state, 1).unwrap();
    assert!(check_owner_count(&state, 0).is_err());
    put(&mut state, inputs(11), h(24));
    check_owner_count(&state, 0).unwrap();
}

#[test]
fn response_owner_is_bound_on_either_leg_even_after_release_or_a_partial_handoff() {
    let (_, _, terms, grant) = frozen();
    for first in [true, false] {
        let mut mixed = reply(7, 11, 2);
        let other = if first { &mut mixed.0 } else { mixed.1.as_mut().unwrap() };
        other.2 = h(99);
        let mut damaged = Account::default();
        damaged.record_fees(at(10), mixed, true).unwrap();
        for held in [true, false] {
            assert!(damaged.derive(h(2), terms, grant, held).is_err());
        }
        // The same contribution is lawful from the volunteer's own coin.
        if first {
            mixed.0.1 = inputs(50)[0];
        } else {
            mixed.1.as_mut().unwrap().1 = inputs(50)[1];
        }
        let mut history = Account::default();
        history.record_fees(at(10), mixed, true).unwrap();
        let info = history.derive(h(2), terms, grant, true).unwrap();
        let expected = if first { (4, 7, 29) } else { (7, 4, 26) };
        assert_eq!((info.supplier_paid, info.third_party_paid, info.remaining), expected);
        assert_eq!(info.current, grant.inputs);
        // A single leg did not move the pair. Its actual change remains
        // bound to the payer, even for a subsequent request at equal time.
        let mut next = reply(11, 15, 2);
        if first {
            next.0.2 = h(99);
        } else {
            next.1.as_mut().unwrap().2 = h(99);
        }
        let mut replay = Account::default();
        replay.record_fees(at(13), next, false).unwrap();
        replay.record_fees(at(10), mixed, true).unwrap();
        assert_eq!(replay.derive(h(2), terms, grant, false).unwrap().remaining, info.remaining);
        next.0.2 = h(84);
        history.record_fees(at(13), next, false).unwrap();
        assert!(history.derive(h(2), terms, grant, false).is_err());
    }
}

#[test]
fn material_change_chain_rejects_missing_outputs_and_disconnected_cycles() {
    let (_, _, terms, grant) = frozen();
    let mut history = Account::default();
    history.record_fees(at(10), reply(7, 11, 2), true).unwrap();
    let mut leg = reply(11, 13, 2).0;
    leg.1.index = 1;
    history.record_fees(at(12), (leg, None), true).unwrap();
    assert!(history.derive(h(2), terms, grant, true).is_err());

    let mut cycle = Account::default();
    cycle.record_fees(at(14), reply(30, 40, 99), false).unwrap();
    cycle.record_fees(at(16), reply(40, 30, 99), true).unwrap();
    assert!(cycle.derive(h(2), terms, grant, false).is_err());
}

#[test]
fn funded_empty_turn_requires_change_descended_from_the_frozen_pair_even_after_release() {
    use crate::palw_state_v2::qf1_terminal_court::{
        MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_BLOCK, MATERIAL_FUNDED_INPUTS, REQUEST_TURN,
    };
    let claim = h(70);
    let (_, _, mut terms, grant) = frozen();
    terms.maximum_total_fee = 44;
    let mut account = Account::default();
    let mut r = route();
    // Two opportunities separated by a second handoff. An optional,
    // independently paid response from the same public key is also valid.
    let input_key =
        |actor: Hash64| (TABLE, [MATERIAL_FUNDED_INPUTS.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
    for (n, actor, block, points) in [(100u64, h(71), h(80), inputs(11)), (105, h(72), h(81), inputs(13))] {
        let duty = Duty {
            owner: (h(74), terms.bond, terms.lot),
            deadline: 111,
            request: Observed { daa: 95, ..at(73) },
            paid: reply(35, 37, 9),
            reply: None,
            inconclusive: None,
        };
        account.record(actor, duty).unwrap();
        let scoped = |tag: &[u8; 8]| (TABLE, [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
        r.aux.insert(scoped(REQUEST_TURN), borsh::to_vec(&(n, n + 4)).unwrap());
        r.aux.insert(scoped(MATERIAL_EMPTY_BLOCK), borsh::to_vec(&(block, n)).unwrap());
        r.aux.insert(input_key(actor), borsh::to_vec(&(block, points)).unwrap());
        r.aux.insert(scoped(MATERIAL_FUNDED_BLOCK), borsh::to_vec(&(block, 8u64, 5u64)).unwrap());
    }
    // Import in reverse order. The later response can use the same DAA
    // as the first empty opportunity on another selected block.
    account.record_fees(at(16), reply(11, 13, 2), true).unwrap();
    account.record_fees(Observed { daa: 99, ..at(15) }, reply(40, 50, 2), true).unwrap();
    account.record_fees(Observed { daa: 98, ..at(14) }, reply(7, 11, 2), true).unwrap();
    let released = account.derive(h(2), terms, grant, false).unwrap();
    assert_eq!(released.current, inputs(13));
    assert_eq!((released.supplier_paid, released.remaining), (33, 11));
    let check = |r: &Route, point| observations::check(r, claim, grant, &account, h(2), point);
    let tip = Some(Observed { daa: 120, ..at(95) });
    for point in [None, tip] {
        assert_eq!(check(&r, point).unwrap(), Some(105));
        for bad in [inputs(50), [inputs(11)[0], inputs(13)[1]], [inputs(13)[1], inputs(13)[0]]] {
            let mut other = r.clone();
            other.aux.insert(input_key(h(72)), borsh::to_vec(&(h(81), bad)).unwrap());
            assert!(check(&other, point).is_err());
        }
        assert_eq!(check(&r, point).unwrap(), Some(105));
    }
}

#[test]
fn covered_supplier_keeps_the_original_turn_until_answer_or_sweep_and_never_borrows_a_retry() {
    use crate::palw_state_v2::qf1_terminal_court::{
        COVERED_MATERIAL_SERVICE, MATERIAL_TURN_DUE, REQUEST_RETRY, REQUEST_TURN, SUPPLIER_DEFAULT_DUE,
    };
    let mut r = route();
    let (claim, actor) = (h(71), h(72));
    let origin = frozen();
    let requested = Observed { daa: 94, ..at(73) };
    let mut duty = Duty {
        owner: (h(74), origin.2.bond, origin.2.lot),
        deadline: 106,
        request: requested,
        paid: reply(35, 37, 9),
        reply: None,
        inconclusive: None,
    };
    let due = |n: u64| (TABLE, [MATERIAL_TURN_DUE.as_slice(), &n.to_be_bytes()].concat());
    let scoped = |tag: &[u8; 8]| (TABLE, [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
    let service = (TABLE, public_key(COVERED_MATERIAL_SERVICE, claim));
    let marker = borsh::to_vec(&(claim, actor)).unwrap();
    let retry = borsh::to_vec(&((claim, actor), true)).unwrap();
    let check = |r: &Route, d: Duty, daa| {
        let mut account = Account::default();
        account.record(actor, d)?;
        check_calendar(r, claim, &account.receipts, daa)
    };
    r.aux.insert((TABLE, key(RESPONSE, claim)), borsh::to_vec(&origin).unwrap());
    r.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
    r.aux.insert(scoped(REQUEST_TURN), borsh::to_vec(&(100u64, 105u64)).unwrap());
    r.aux.insert(due(100), borsh::to_vec(&(h(96), actor)).unwrap());
    check(&r, duty, 99).unwrap(); // historical nominal overlap
    r.aux.insert(service.clone(), borsh::to_vec(&(6u64, 1u64, 0u64)).unwrap());
    assert!(check(&r, duty, 99).is_err());
    r.aux.remove(&due(100));
    assert!(check(&r, duty, 99).is_err());
    r.aux.insert(due(100), retry.clone());
    assert!(check(&r, duty, 99).is_err());
    r.aux.insert(due(100), marker.clone());
    check(&r, duty, 99).unwrap();
    check_assessments(&r).unwrap();
    let mut opening = PalwStateDeltaV2 {
        point: Point { block: requested.block, daa_score: requested.daa, blue_score: 229, subsidy: 0 },
        entries: vec![Entry::KernelRouteRow { table: TABLE, key: due(100).1, old: None, new: Some(marker.clone()) }],
    };
    check_edge(&r, &opening).unwrap();
    opening.point.block = h(95);
    assert!(check_edge(&r, &opening).is_err());
    r.aux.insert(due(101), marker.clone());
    assert!(check_assessments(&r).is_err());
    r.aux.remove(&due(101));
    assert!(check(&r, duty, 100).is_err());
    r.aux.remove(&due(100));
    check(&r, duty, 100).unwrap();
    r.aux.insert(scoped(REQUEST_RETRY), borsh::to_vec(&102u64).unwrap());
    assert!(check(&r, duty, 100).is_err());
    r.aux.insert(due(102), retry);
    check(&r, duty, 100).unwrap();
    assert!(check(&r, duty, 102).is_err());
    r.aux.remove(&due(102));
    r.aux.remove(&scoped(REQUEST_RETRY));
    let reminder =
        (TABLE, [SUPPLIER_DEFAULT_DUE.as_slice(), &106u64.to_be_bytes(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
    r.aux.insert(reminder.clone(), borsh::to_vec(&h(87)).unwrap());
    assert!(check(&r, duty, 106).is_err());
    assert!(check(&r, duty, 110).is_err());
    r.aux.remove(&reminder);
    check(&r, duty, 110).unwrap();

    let mut cancel = PalwStateDeltaV2 {
        point: Point { block: h(85), daa_score: 99, blue_score: 239, subsidy: 0 },
        entries: vec![Entry::KernelRouteRow { table: TABLE, key: due(100).1, old: Some(marker), new: None }],
    };
    assert!(check_edge(&r, &cancel).is_err());
    cancel.point.daa_score = 100;
    check_edge(&r, &cancel).unwrap();
    cancel.point.daa_score = 99;
    duty.reply = Some((Observed { daa: 99, ..at(85) }, reply(7, 11, 2)));
    r.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
    check_edge(&r, &cancel).unwrap();
    check(&r, duty, 99).unwrap();
    cancel.point.block = h(86);
    assert!(check_edge(&r, &cancel).is_err());
    cancel.point.block = h(85);
    r.aux.remove(&service);
    assert!(check_edge(&r, &cancel).is_err()); // nominal reservations have no early cancellation
}

#[test]
fn funded_assessment_keeps_the_original_lot_and_retires_without_default_after_a_reply() {
    use crate::palw_state_v2::qf1_terminal_court::{
        MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_BLOCK, MATERIAL_FUNDED_INPUTS, MATERIAL_TURN_DUE, SUPPLIER_DEFAULT_DUE,
    };
    let (claim, actor, now) = (h(80), h(81), at(82));
    let origin = frozen();
    let (_, _, terms, grant) = origin;
    let mut duty = Duty {
        owner: (h(83), terms.bond, terms.lot),
        deadline: 106,
        request: Observed { daa: 95, ..at(84) },
        paid: reply(35, 37, 9),
        reply: None,
        inconclusive: None,
    };
    let scoped = |tag: &[u8; 8]| [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let scheduled = |deadline: u64| {
        [SUPPLIER_DEFAULT_DUE.as_slice(), &deadline.to_be_bytes(), claim.as_byte_slice(), actor.as_byte_slice()].concat()
    };
    let mut r = route();
    for (k, raw) in [
        (key(RESPONSE, claim), borsh::to_vec(&origin).unwrap()),
        (index(claim, actor), borsh::to_vec(&duty).unwrap()),
        (scoped(REQUEST_TURN), borsh::to_vec(&(100u64, 105u64)).unwrap()),
        (public_key(SUPPLIER_FEE_REMAINING, claim), borsh::to_vec(&11u64).unwrap()),
    ] {
        r.aux.insert((TABLE, k), raw);
    }
    let mut edge = PalwStateDeltaV2 {
        point: Point { block: now.block, daa_score: now.daa, blue_score: 234, subsidy: 0 },
        entries: vec![Entry::KernelRouteRow {
            table: TABLE,
            key: [MATERIAL_TURN_DUE.as_slice(), &now.daa.to_be_bytes()].concat(),
            old: Some(borsh::to_vec(&(claim, actor)).unwrap()),
            new: None,
        }],
    };
    let raw = borsh::to_vec(&now.block).unwrap();
    let due = scheduled(duty.deadline);
    for (key, bytes) in [
        (scoped(MATERIAL_EMPTY_BLOCK), borsh::to_vec(&(now.block, now.daa)).unwrap()),
        (scoped(MATERIAL_FUNDED_INPUTS), borsh::to_vec(&(now.block, grant.inputs)).unwrap()),
        (scoped(MATERIAL_FUNDED_BLOCK), borsh::to_vec(&(now.block, 8u64, 5u64)).unwrap()),
        (due.clone(), raw.clone()),
    ] {
        r.aux.insert((TABLE, key.clone()), bytes.clone());
        edge.entries.push(Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(bytes) });
    }
    check_edge(&r, &edge).unwrap();
    check_assessments(&r).unwrap();
    let mut detached = edge.clone();
    detached.entries.drain(1..4);
    assert!(check_edge(&r, &detached).is_err());
    let mut repeated = edge.clone();
    repeated.entries.push(edge.entries.last().unwrap().clone());
    assert!(check_edge(&r, &repeated).is_err());
    for (k, bytes) in [(scheduled(107), raw.clone()), (due.clone(), borsh::to_vec(&h(89)).unwrap())] {
        let mut changed = r.clone();
        changed.aux.insert((TABLE, k), bytes);
        assert!(check_assessments(&changed).is_err());
    }
    // The calendar is retired at the original DAA even if an earlier
    // reply spent the observed pair. Do not debit its successor again.
    duty.reply = Some((Observed { daa: 103, ..at(85) }, reply(7, 11, 2)));
    r.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
    r.aux.insert((TABLE, public_key(SUPPLIER_CHANGE, claim)), borsh::to_vec(&inputs(11)).unwrap());
    check_assessments(&r).unwrap();
    let mut answered = Account::default();
    answered.record(actor, duty).unwrap();
    check_calendar(&r, claim, &answered.receipts, 105).unwrap();
    assert!(check_calendar(&r, claim, &answered.receipts, 106).is_err());
    r.aux.remove(&(TABLE, due.clone()));
    check_calendar(&r, claim, &answered.receipts, 106).unwrap();
    let mut retire = PalwStateDeltaV2 {
        point: Point { block: h(86), daa_score: 105, blue_score: 239, subsidy: 0 },
        entries: vec![Entry::KernelRouteRow { table: TABLE, key: due, old: Some(raw.clone()), new: None }],
    };
    assert!(check_edge(&r, &retire).is_err());
    retire.point.daa_score = 106;
    check_edge(&r, &retire).unwrap();
    retire.point.daa_score = 110;
    check_edge(&r, &retire).unwrap();
    retire.entries.push(Entry::KernelRouteRow { table: TABLE, key: scoped(SUPPLIER_DEFAULT), old: None, new: Some(raw) });
    assert!(check_edge(&r, &retire).is_err());
    duty.owner.2 += 1;
    r.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
    retire.entries.pop();
    assert!(check_edge(&r, &retire).is_err());
}

#[test]
fn supplier_observation_reopens_the_assigned_edge_and_its_own_funded_pair_after_reorg() {
    use crate::palw_state_v2::qf1_terminal_court::{
        MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_BLOCK, MATERIAL_FUNDED_INPUTS, MATERIAL_TURN_DUE, REQUEST_TURN,
    };
    let claim = h(70);
    let actor = h(71);
    let now = at(72);
    let origin = frozen();
    let (_, _, terms, grant) = origin;
    let duty = Duty {
        owner: (h(74), terms.bond, terms.lot),
        deadline: 106,
        request: Observed { daa: 95, ..at(73) },
        paid: reply(35, 37, 9),
        reply: None,
        inconclusive: None,
    };
    let mut account = Account::default();
    account.record(actor, duty).unwrap();
    let mut r = route();
    let scoped = |tag: &[u8; 8]| [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let allowance = public_key(SUPPLIER_FEE_REMAINING, claim);
    let marker = scoped(REQUEST_TURN);
    for (k, v) in [
        (key(RESPONSE, claim), borsh::to_vec(&origin).unwrap()),
        (index(claim, actor), borsh::to_vec(&duty).unwrap()),
        (marker.clone(), borsh::to_vec(&(100u64, 105u64)).unwrap()),
        (allowance.clone(), borsh::to_vec(&11u64).unwrap()),
    ] {
        r.aux.insert((TABLE, k), v);
    }
    let mut edge =
        PalwStateDeltaV2 { point: Point { block: now.block, daa_score: now.daa, blue_score: 234, subsidy: 0 }, entries: vec![] };
    let due = Entry::KernelRouteRow {
        table: TABLE,
        key: [MATERIAL_TURN_DUE.as_slice(), &now.daa.to_be_bytes()].concat(),
        old: Some(borsh::to_vec(&(claim, actor)).unwrap()),
        new: None,
    };
    let funded_turns = |r: &Route| {
        let mut state = State::genesis();
        state.kernel_route = Some(r.clone());
        let mut found = Vec::new();
        state.visit_gc2_funded_turns_v3(|block, daa, payer, points, gross| {
            found.push((block, daa, payer, points, gross));
            Ok(())
        })?;
        let mut scoped = Vec::new();
        state.visit_gc2_claim_funded_turns_v3(claim, |block, daa, payer, points, gross| {
            scoped.push((block, daa, payer, points, gross));
            Ok(())
        })?;
        assert_eq!(scoped, found);
        Ok::<_, io::Error>(found)
    };
    let check = |r: &Route, at| observations::check(r, claim, grant, &account, h(2), Some(at));
    // An unused assignment or a genuinely unfunded empty observation
    // cannot create a supplier debit or a missing two-input obligation.
    assert_eq!(check(&r, now).unwrap(), None);
    r.aux.remove(&(TABLE, marker.clone()));
    assert_eq!(check(&r, now).unwrap(), None);
    r.aux.insert((TABLE, marker.clone()), borsh::to_vec(&(100u64, 106u64)).unwrap());
    assert!(check(&r, now).is_err());
    r.aux.insert((TABLE, marker.clone()), borsh::to_vec(&(100u64, 105u64)).unwrap());
    let append = |r: &mut Route, edge: &mut PalwStateDeltaV2, tag, bytes: Vec<u8>| {
        let key = scoped(tag);
        r.aux.insert((TABLE, key.clone()), bytes.clone());
        edge.entries.push(Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(bytes) });
    };
    append(&mut r, &mut edge, MATERIAL_EMPTY_BLOCK, borsh::to_vec(&(now.block, now.daa)).unwrap());
    assert_eq!(check(&r, now).unwrap(), None);
    assert!(funded_turns(&r).unwrap().is_empty());
    assert!(check_edge(&r, &edge).is_err());
    edge.entries.push(due.clone());
    check_edge(&r, &edge).unwrap();
    edge.entries.pop();
    append(&mut r, &mut edge, MATERIAL_FUNDED_INPUTS, borsh::to_vec(&(now.block, grant.inputs)).unwrap());
    assert!(check(&r, now).is_err());
    append(&mut r, &mut edge, MATERIAL_FUNDED_BLOCK, borsh::to_vec(&(now.block, 8u64, 5u64)).unwrap());
    let payer = kaspa_hashes::blake2b_512_address_payload(&origin.1);
    assert_eq!(funded_turns(&r).unwrap(), [(now.block, now.daa, payer, grant.inputs, [8, 5])]);
    // The scoped lookup may never decode another registration, even
    // when that Claim has its own funded observation prefix.
    let mut unrelated = r.clone();
    unrelated.aux.insert((TABLE, key(RESPONSE, h(99))), vec![0]);
    unrelated.aux.insert((TABLE, public_key(MATERIAL_FUNDED_BLOCK, h(99))), vec![0]);
    let mut single = State::genesis();
    single.kernel_route = Some(unrelated);
    let mut seen = 0;
    single
        .visit_gc2_claim_funded_turns_v3(claim, |_, _, _, _, _| {
            seen += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, 1);
    assert!(single.visit_gc2_funded_turns_v3(|_, _, _, _, _| Ok(())).is_err());
    edge.entries.push(due);
    check_edge(&r, &edge).unwrap();
    for i in 0..4 {
        let mut changed = edge.clone();
        changed.entries.remove(i);
        assert!(check_edge(&r, &changed).is_err());
    }
    let mut retry = edge.clone();
    if let Entry::KernelRouteRow { old, .. } = &mut retry.entries[3] {
        *old = Some(borsh::to_vec(&((claim, actor), true)).unwrap());
    }
    assert!(check_edge(&r, &retry).is_err());
    let mut moved = edge.clone();
    moved.point.block = h(99);
    assert!(check_edge(&r, &moved).is_err());
    let change = (TABLE, public_key(SUPPLIER_CHANGE, claim));
    r.aux.insert(change.clone(), borsh::to_vec(&inputs(50)).unwrap());
    assert!(check_edge(&r, &edge).is_err());
    assert!(check(&r, now).is_err());
    assert_eq!(check(&r, at(80)).unwrap(), Some(100)); // A later handoff is not the observation edge.
    r.aux.remove(&change);
    r.aux.insert((TABLE, allowance.clone()), borsh::to_vec(&10u64).unwrap());
    assert!(check_edge(&r, &edge).is_err());
    r.aux.insert((TABLE, allowance), borsh::to_vec(&11u64).unwrap());
    r.aux.insert((TABLE, marker.clone()), borsh::to_vec(&(101u64, 105u64)).unwrap());
    assert!(check(&r, now).is_err());
    r.aux.insert((TABLE, marker), borsh::to_vec(&(100u64, 105u64)).unwrap());
    check_edge(&r, &edge).unwrap();
    assert_eq!(observations::check(&r, claim, grant, &account, h(2), None).unwrap(), Some(100));
    assert!(observations::check(&r, claim, grant, &Account::default(), h(2), None).is_err());
    let funded = (TABLE, scoped(MATERIAL_FUNDED_INPUTS));
    r.aux.insert(funded, borsh::to_vec(&(now.block, inputs(52))).unwrap());
    assert!(check(&r, at(80)).is_err());
    account.record_fees(Observed { daa: 99, ..at(75) }, reply(7, 52, 2), true).unwrap();
    let check = |r: &Route, at| observations::check(r, claim, grant, &account, h(2), Some(at));
    assert_eq!(check(&r, at(80)).unwrap(), Some(100));
    assert!(observations::check(&r, claim, grant, &account, h(99), None).is_err());
    for invalid in [(h(80), 8u64, 5u64), (now.block, 7, 5), (now.block, 8, 4)] {
        r.aux.insert((TABLE, scoped(MATERIAL_FUNDED_BLOCK)), borsh::to_vec(&invalid).unwrap());
        assert!(check(&r, at(80)).is_err());
        assert!(funded_turns(&r).is_err());
    }
}
