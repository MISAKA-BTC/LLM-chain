use super::super::{
    notice::{Bounds, FIELDS, Incoming, Notice, PREFIX},
    settlement::{Asset, Plan, Prior, Provider, Source},
};
use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn pos(b: u64, ms: u64) -> Position {
    Position { block: h(b), ms, group: 0, order: 1 }
}
fn limits() -> Limits {
    let mut l = Limits {
        exec_ms: 999,
        latest_g14_ms: 1200,
        publication_ms: 2000,
        lock_ms: 30_000_000,
        protected_until_ms: 31_000_000,
        lease_until_ms: 31_000_000,
        retained_until_ms: 31_000_000,
        parts: SplitFilingPolicy { from_daa: 1, cases_per_claim: 2, witness_bytes: 80, chunk_bytes: 10, min_fee_per_part: 5 },
        case_receipt_bytes: 2048,
        live_case_bytes: 4096,
        body_and_undo_bytes: 512,
        reserved_history: 0,
    };
    l.reserved_history = l.history_bytes().unwrap();
    l
}
fn publication() -> Publication {
    Publication {
        claim: h(4),
        original: h(5),
        manifest: h(6),
        lease: h(7),
        certificate: Hash64::default(),
        supply_start: pos(8, 1000),
        accepted: pos(9, 1200),
    }
}
fn times() -> Publications {
    let p = publication();
    let mut t = Publications {
        limits: limits(),
        claim: p.claim,
        original: p.original,
        manifest: p.manifest,
        lease: p.lease,
        g14: None,
        certified: None,
        economic: None,
        failure: None,
        clock: 999,
    };
    t.publish(p).unwrap();
    t
}
fn scope() -> Scope {
    Scope {
        network: h(1),
        genesis: h(2),
        profile: h(3),
        job: h(4),
        contract: h(5),
        rules: h(6),
        input: h(7),
        manifest: h(6),
        violations: h(9),
        verifier: h(10),
        reservation: h(11),
        funding: h(12),
        suppliers: h(7),
        failure_plan: h(14),
    }
}

#[test]
fn signed_latest_window_is_strict_and_publications_do_not_reset_g14() {
    let mut l = limits();
    l.check().unwrap();
    assert_eq!(l.cases().unwrap(), 2 * 21603);
    assert_eq!(l.upload_span().unwrap(), 7 * PROGRESS);
    l.lock_ms = l.publication_ms + NOTICE + l.upload_span().unwrap() + JUDGMENT + INCLUSION;
    assert!(l.check().is_err());
    l.lock_ms += 1;
    l.check().unwrap();
    l.reserved_history -= 1;
    assert!(l.check().is_err());
    l.publication_ms = u64::MAX;
    assert!(l.check().is_err());
    let mut t = times();
    let g14 = t.g14.unwrap();
    assert!(t.publish(publication()).is_err());
    t.certify(h(21), pos(10, 1300)).unwrap();
    let mut economic = Publication { certificate: h(21), accepted: pos(11, 2000), ..publication() };
    t.publish(economic).unwrap();
    economic.accepted = pos(12, 2000);
    assert!(t.publish(economic).is_err());
    assert_eq!(t.g14, Some(g14));
    assert_eq!(t.economic.unwrap().notice_end, 2000 + NOTICE);
    assert_eq!(t.sweep(2001, false).unwrap(), None);
    let mut missed = times();
    missed.certify(h(21), pos(10, 2000)).unwrap();
    assert_eq!(missed.sweep(2001, false).unwrap(), Some(Failure::CertifiedUnsettled));
    assert_eq!(missed.sweep(limits().lock_ms, true).unwrap(), Some(Failure::CertifiedUnsettled));
    assert_eq!(times().sweep(2001, false).unwrap(), Some(Failure::NotCertified));
}

#[test]
fn native_judgment_never_uses_a_sibling_payee_or_an_unrecorded_storage_failure() {
    let (mut book, last) = prefix();
    let case = last.case;
    let at = Position { group: u32::MAX, order: u32::MAX, ..last.accepted };
    let to = last.fee_recipient;
    book.append(last).unwrap();
    let e = &book.entries[&case];
    e.check_native_judgment(at, to, &BTreeSet::new()).unwrap();
    assert!(e.check_native_judgment(Position { block: h(876), ..at }, to, &BTreeSet::new()).is_err());
    assert!(e.check_native_judgment(Position { order: 1, ..at }, to, &BTreeSet::new()).is_err());
    assert!(e.check_native_judgment(at, h(875), &BTreeSet::new()).is_err());
    assert!(e.check_native_judgment(at, to, &BTreeSet::from([h(31)])).is_err());
}

#[test]
fn a_cut_reopens_the_exact_part_payees_before_the_reserve_was_fixed() {
    let (first, part) = prefix();
    let id = part.case;
    let original = first.service_records(id).unwrap();
    let early = original.current_balance_id().unwrap();
    assert!(original.balance_id(0, false).is_err());
    assert!(original.balance_id(1, true).is_err());
    assert!(original.balance_id(2, false).is_err());
    let mut next = first.clone();
    next.append(part.clone()).unwrap();
    let full = next.service_records(id).unwrap();
    assert_eq!(full.balance_id(1, false).unwrap(), early);
    let later = full.current_balance_id().unwrap();
    assert_ne!(early, later);
    let mut sibling = first.clone();
    sibling.append(Part { fee_recipient: h(701), ..part.clone() }).unwrap();
    let other = sibling.service_records(id).unwrap();
    assert_eq!(other.ids(), full.ids());
    assert_eq!(other.balance_id(1, false).unwrap(), early);
    assert_ne!(other.current_balance_id().unwrap(), later);
    assert_ne!(next.service_inventory_id(None).unwrap(), sibling.service_inventory_id(None).unwrap());
    assert!(next.service_inventory_id(Some((h(15), 2001))).is_err());

    let mut expired = first.clone();
    let at = Position { block: h(702), ms: part.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
    expired.sweep(at, &[(id, BTreeSet::new())].into()).unwrap();
    let restored: Book = borsh::from_slice(&borsh::to_vec(&expired).unwrap()).unwrap();
    let terminal = restored.service_records(id).unwrap();
    assert_eq!(restored.service_inventory_id(None).unwrap(), expired.service_inventory_id(None).unwrap());
    assert_ne!(first.service_inventory_id(None).unwrap(), expired.service_inventory_id(None).unwrap());
    assert_eq!(terminal.balance_id(1, false).unwrap(), early);
    assert_ne!(terminal.current_balance_id().unwrap(), early);
    assert_eq!(terminal.current_balance_id().unwrap(), expired.service_records(id).unwrap().balance_id(1, true).unwrap());
}

#[test]
fn service_ids_keep_earned_delivery_and_separate_the_original_deposit_release_and_storage() {
    let (first, part) = prefix();
    let observe = |book: &Book| {
        let mut rows = Vec::new();
        book.visit_identified_credits(|ids, key, c| {
            rows.push((ids.deposit, key, c));
            Ok(())
        })
        .unwrap();
        rows
    };
    let initial = observe(&first);
    assert_eq!(initial.len(), 1);
    assert!(first.service_records(part.case).unwrap().storage_id(h(31), 5).is_err());
    let close = |block| {
        let mut b = first.clone();
        let at = Position { block: h(block), group: u32::MAX, order: u32::MAX, ms: part.accepted.ms + 1 };
        b.sweep(at, &[(part.case, BTreeSet::new())].into()).unwrap();
        b
    };
    let end = close(80);
    let alt = close(81);
    let restored: Book = borsh::from_slice(&borsh::to_vec(&end).unwrap()).unwrap();
    let rows = observe(&end);
    assert_eq!(rows, observe(&restored));
    assert_eq!(rows[0], initial[0]);
    assert_eq!(rows[0], observe(&alt)[0]);
    assert_ne!(rows[1].1, observe(&alt)[1].1);
    let ids = end.service_records(part.case).unwrap();
    let share = ids.storage_id(h(31), 5).unwrap();
    assert!(ids.storage_id(h(31), 0).is_err());
    assert!(ids.storage_id(h(32), 5).is_err());
    assert!(ids.storage_id(h(31), 4).is_err());
    assert_ne!(share, alt.service_records(part.case).unwrap().storage_id(h(31), 5).unwrap());
    assert!(rows.iter().all(|(_, key, _)| *key != share));
    let mut other = first.clone();
    other.entries.get_mut(&part.case).unwrap().start.refund = h(801);
    assert_ne!(initial[0].0, observe(&other)[0].0);
    assert_ne!(initial[0].1, observe(&other)[0].1);
}

#[test]
fn each_reserved_interval_keeps_the_direct_lane_and_counts_carried_ids_once() {
    let calendar = Calendar { intervals: vec![(0, 9, [10; 9]), (10, 19, [9; 9])], total: [18; 9], direct: [1; 9] };
    let first = Booking { id: h(1), start: 1, end: 11, remaining: [5; 9] };
    let mut second = Booking { id: h(2), start: 10, end: 19, remaining: [3; 9] };
    calendar.check([&first, &first, &second]).unwrap();
    for axis in 0..9 {
        second.remaining[axis] += 1;
        assert!(calendar.check([&first, &second]).is_err());
        second.remaining[axis] -= 1;
    }
    second.id = h(1);
    assert!(calendar.check([&first, &second]).is_err());
}

#[test]
fn terminal_refund_cannot_spend_a_missing_judgment_reserve_or_borrow_from_unaccepted_parts() {
    let q = Quote::new(5, &[5, 7], 1025, 2048, vec![Provider { recipient: h(1), bytes: 2048 }]).unwrap();
    let empty = BTreeSet::new();
    let split = q.release_costs(1, 0, 1024).unwrap();
    assert_eq!((split.remaining, split.unused_delivery, split.unused_judgment, split.unused_storage), (27, 7, 10, 5));
    let f = q.settle_prefix(27, 1, 0, 1024, &empty).unwrap();
    assert_eq!((f.refund, f.storage[&h(1)]), (22, 5));
    for balance in [5, 20, 26, 28, 32, 42] {
        assert!(q.settle_prefix(balance, 1, 0, 1024, &empty).is_err());
    }
    assert!(q.settle_prefix(27, 1, 1, 1024, &empty).is_err());
    assert!(q.settle_prefix(27, 2, 0, 1024, &empty).is_err());
    assert!(q.settle_prefix(20, 2, 1025, 2048, &empty).is_ok());
    assert!(q.settle_prefix(20, 2, 1025, 0, &empty).is_err());
    assert!(q.release_costs(3, 0, 1024).is_err());
}

#[test]
fn storage_rounds_once_and_failed_recipient_share_returns_to_payer() {
    let q =
        Quote::new(5, &[1, 7], 1025, 2048, vec![Provider { recipient: h(1), bytes: 1024 }, Provider { recipient: h(2), bytes: 1024 }])
            .unwrap();
    assert_eq!(q.total().unwrap(), 42);
    let f = q.settle_prefix(20, 2, 1, 1024, &[h(1)].into()).unwrap();
    assert_eq!((f.adjudication, f.refund, f.storage[&h(2)]), (5, 13, 2));
    assert!(!f.storage.contains_key(&h(1)));
    assert!(q.settle_prefix(20, 2, 1026, 1024, &BTreeSet::new()).is_err());
    let mut torn = q;
    torn.storage = 0;
    assert!(torn.settle_prefix(20, 2, 1, 0, &BTreeSet::new()).is_err());
}

#[test]
fn storage_split_keeps_failed_rounding_separate_and_reserves_unproved_service() {
    use settlement::StorageAllocation::*;
    let q = Quote::new(
        5,
        &[5],
        50,
        4096,
        vec![
            Provider { recipient: h(1), bytes: 1024 },
            Provider { recipient: h(2), bytes: 2048 },
            Provider { recipient: h(3), bytes: 1024 },
        ],
    )
    .unwrap();
    let failed = [h(1)].into();
    // 1025 bytes cost ten. Floors are 2,5,2; the low ID gets
    // the last unit even though its own share must then be returned.
    assert_eq!(q.storage_allocation(1025, &failed).unwrap(), [(h(1), Returned(3)), (h(2), Reserved(5)), (h(3), Reserved(2))].into());
    let f = q.settle_prefix(25, 1, 0, 1025, &failed).unwrap();
    assert_eq!(f.refund, 18);
    assert_eq!(f.storage, [(h(2), 5), (h(3), 2)].into());
    assert!(q.settle_prefix(9, 1, 0, 1025, &failed).is_err());
    assert!(q.storage_allocation(4097, &failed).is_err());
    assert!(q.storage_allocation(1025, &[h(4)].into()).is_err());
    assert_eq!(q.storage_allocation(0, &BTreeSet::new()).unwrap()[&h(2)], Zero);
}

#[test]
fn dedicated_storage_survives_failure_without_general_refund_or_new_service_charge() {
    let s = Source {
        id: h(2),
        owner: h(3),
        currency: h(4),
        asset: Asset::Service,
        opening: 30,
        recipient: h(31),
        refund: h(27),
        burn: h(42),
        cap: 30,
    };
    let prior = Prior { paid: 5, credited: 10, burned: 10, other_obligations: 5, ..Default::default() };
    let result = s.close(prior).unwrap();
    assert_eq!(result, settlement::Disposition { carried: 5, ..Default::default() });
    for bad in [
        Prior { other_obligations: 4, ..prior },
        Prior { other_obligations: 6, ..prior },
        Prior { service_owed: 1, ..prior },
        Prior { paid: 6, ..prior },
        Prior { burned: 0, credited: 20, ..prior },
    ] {
        assert!(s.close(bad).is_err());
    }
    assert!(Source { asset: Asset::Principal, ..s }.close(prior).is_err());
}

#[test]
fn failure_dispositions_conserve_sources_and_incremental_forty_percent() {
    let lot = Source {
        id: h(1),
        owner: h(2),
        currency: h(3),
        asset: Asset::Bond,
        opening: 100,
        recipient: h(4),
        refund: h(5),
        burn: h(6),
        cap: 100,
    };
    let prior = Prior {
        burned: 2,
        prior_collected: 2,
        prior_prover: 0,
        collected: 1,
        recovery: Some(h(12)),
        other_obligations: 7,
        ..Default::default()
    };
    let d = lot.close(prior).unwrap();
    assert_eq!((d.prover, d.burn, d.carried, d.released_principal), (1, 0, 7, 90));
    assert!(lot.close(Prior { other_obligations: 98, ..prior }).is_err());
    // A correct rounding accumulator alone cannot make spent collateral
    // available for a second recovery or principal release.
    assert!(lot.close(Prior { burned: 1, ..prior }).is_err());
    assert!(lot.close(Prior { burned: 0, credited: 2, ..prior }).is_err());
    let earlier = Prior { prior_collected: 5, prior_prover: 2, burned: 3, credited: 2, ..Default::default() };
    assert_eq!(lot.close(earlier).unwrap().released_principal, 95);
    assert_eq!(lot.close(Prior { credited: 0, paid: 2, ..earlier }).unwrap().released_principal, 95);
    assert_eq!(lot.close(Prior { credited: 0, burned: 5, ..earlier }).unwrap().released_principal, 95);
    assert!(lot.close(Prior { credited: 0, ..earlier }).is_err());
    let sources = vec![
        lot,
        Source { id: h(7), asset: Asset::Unissued, ..lot },
        Source { id: h(8), asset: Asset::IssuedSuccess, ..lot },
        Source { id: h(9), asset: Asset::Assignment, ..lot },
    ];
    let mut plan = Plan { variants: std::array::from_fn(|_| sources.clone()) };
    let scope = Scope { funding: hash(TAG, &sources).unwrap(), failure_plan: hash(TAG, &plan).unwrap(), ..scope() };
    let mut p: BTreeMap<_, _> = sources.iter().map(|s| (s.id, Prior::default())).collect();
    p.insert(lot.id, prior);
    let close = |used: &BTreeSet<Hash64>| plan.close(scope, h(5), h(6), 1, pos(19, limits().lock_ms), Failure::Inconclusive, &p, used);
    let rows = close(&BTreeSet::new()).unwrap();
    assert_eq!(rows[1].result.release_allowance, 100);
    assert_eq!(rows[2].result.burn, 100);
    assert_eq!(rows[3].result.refund_credit, 100);
    assert!(close(&rows.iter().map(|r| r.source.id).collect()).unwrap().is_empty());
    plan.variants[1].pop();
    assert!(plan.check(&sources).is_err());
}

// Start after the funding and authorization boundary. No test signature,
// candidate payment or synthetic entitlement is accepted by Book::open.
pub(crate) fn prefix() -> (Book, Part) {
    filing_prefix(None)
}

pub(crate) fn filing_prefix(g14_start: Option<Position>) -> (Book, Part) {
    let mut times = times();
    times.certify(h(24), pos(15, 1400)).unwrap();
    if g14_start.is_none() {
        times.publish(Publication { certificate: h(24), accepted: pos(16, 1600), ..publication() }).unwrap();
    }
    let window = times.economic.or(times.g14).unwrap();
    let origin = g14_start.unwrap_or_else(|| pos(20, window.notice_end));
    let data = [b"PALWHCW1".as_slice(), &[0; 12]].concat();
    let violation = Violation {
        genesis: h(2),
        profile: h(3),
        version: *TAG,
        claim: times.claim,
        original: times.original,
        kind: 4,
        position: 0,
        layer: 0,
        node: 0,
        lane: 0,
        commitment: h(25),
    };
    let case = Case { violation, digest: crate::palw_tb1::split_filing::Manifest::digest(&data) };
    let quote = Quote::new(5, &[5, 5], 10, 20, vec![Provider { recipient: h(31), bytes: 20 }]).unwrap();
    let start = Start {
        case,
        claimant: h(21),
        payer: h(22),
        source: h(23),
        refund: h(27),
        prover: h(28),
        slot: 0,
        generation: 1,
        bytes: 20,
        policy: times.limits.parts,
        digests: data.chunks(10).map(|d| hash(TAG, &d.to_vec()).unwrap()).collect(),
        quote,
        booked: Booking { id: h(30), start: 0, end: window.resolve_end, remaining: [50; 9] },
        economic: g14_start.is_none(),
    };
    let first = Part {
        index: 0,
        payer: start.payer,
        generation: 1,
        case,
        origin,
        accepted: origin,
        fee_recipient: h(50),
        data: data[..10].to_vec(),
    };
    let second = Part { index: 1, data: data[10..].to_vec(), accepted: pos(40, origin.ms + PROGRESS), ..first.clone() };
    let mut e = Entry {
        ordinary_source: h(88),
        start,
        origin,
        window,
        upload_end: origin.ms + times.limits.upload_span().unwrap(),
        next_end: origin.ms,
        status: Status::Uploading,
        stored: 0,
        remaining: 20,
        parts: vec![],
        supply_fault: None,
    };
    e.push(first).unwrap();
    let slot = Slot { generation: 1, first_second: origin.ms / 1000, released: None, case };
    times.advance(origin.ms).unwrap();
    (
        Book {
            scope: scope(),
            times,
            slots: [(0, slot)].into(),
            entries: [(case, e)].into(),
            releases: BTreeMap::new(),
            spent: [h(23)].into(),
            resolved: BTreeMap::new(),
        },
        second,
    )
}

#[test]
fn lock_includes_the_crossing_release_but_never_a_tied_sibling_or_an_unreleased_source() {
    let (mut b, p) = prefix();
    let id = p.case;
    let end = b.times.limits.lock_ms;
    let at = Position { block: Hash64::from_u64_word(96), ms: end + 1, group: u32::MAX, order: u32::MAX };
    assert!(b.deposit_at_lock(id, at.block, at.ms).is_err());
    let mut quiet = b.clone();
    let early = Position { block: Hash64::from_u64_word(95), ms: p.accepted.ms + 1, ..at };
    let failed = BTreeMap::from([(id, BTreeSet::new())]);
    quiet.sweep(early, &failed).unwrap();
    let d = quiet.deposit_at_lock(id, at.block, end).unwrap();
    assert_eq!((d.parts, d.due, d.held, d.released), (1, 15, 5, true));
    assert!(quiet.deposit_at_lock(id, at.block, end - 1).is_err());
    b.append(p).unwrap();
    b.sweep(at, &failed).unwrap();
    let d = b.deposit_at_lock(id, at.block, at.ms).unwrap();
    assert_eq!((d.parts, d.due, d.held, d.released), (2, 15, 5, true));
    assert!(b.deposit_at_lock(id, early.block, at.ms).is_err());
    assert!(b.deposit_at_lock(id, at.block, end).is_err());
}

#[test]
fn a_generic_provider_failure_cannot_create_a_native_payment_or_checkpoint_refund() {
    let (first, part) = prefix();
    let id = part.case;
    let at = Position { block: h(95), ms: part.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
    let mut book = first.clone();
    book.sweep(at, &[(id, BTreeSet::from([h(31)]))].into()).unwrap();
    let restored: Book = borsh::from_slice(&borsh::to_vec(&book).unwrap()).unwrap();
    // Generic accounting supports its own evidence owner. This profile
    // cannot use that outcome to transfer the five reserved units.
    let (release, shares) = restored.checked_storage(id).unwrap();
    assert_eq!(release.fees.refund, 15);
    assert_eq!(shares[&h(31)], settlement::StorageAllocation::Returned(5));
    assert!(restored.service_records(id).is_err());
    assert!(restored.service_inventory_id(None).is_err());
    assert!(restored.visit_identified_credits(|_, _, _| panic!("unverified refund")).is_err());
    let lock = restored.times.limits.lock_ms;
    assert!(restored.deposit_at_lock(id, h(96), lock).is_err());

    let mut open = first;
    open.record_supply_failure(id, part.accepted, h(91)).unwrap();
    assert!(open.service_records(id).is_err());
    assert!(open.visit_service_credits(|_| panic!("unsupported obstruction")).is_err());
}

#[test]
fn retired_storage_is_checked_before_the_first_payment_of_a_successor() {
    let (_, book, old) = reused_slot();
    let mut seen = Vec::new();
    book.visit_service_credits(|c| {
        seen.push((c.source, c.purpose));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        seen,
        [(h(101), ServicePurpose::Delivery(0)), (h(23), ServicePurpose::Delivery(0)), (h(23), ServicePurpose::Refund)]
    );
    let mut changed = book;
    let r = changed.releases.get_mut(&old.case).unwrap();
    let held = r.fees.storage.remove(&h(31)).unwrap();
    r.fees.storage.insert(h(32), held);
    assert!(changed.visit_service_credits(|_| panic!("premature successor credit")).is_err());
}

#[test]
fn checkpoint_queue_reopens_the_whole_service_prefix_without_spending_provider_reserves() {
    let (mut book, part) = prefix();
    let id = part.case;
    let initial = DepositAtCut { opening: 30, burned: 10, parts: 1, due: 5, held: 15, released: false };
    let first = part.origin.block;
    let last = part.accepted.block;
    book.append(part).unwrap();
    let at = Position { block: h(95), ms: book.times.limits.lock_ms, group: u32::MAX, order: u32::MAX };
    book.sweep(at, &[(id, BTreeSet::new())].into()).unwrap();
    let book: Book = borsh::from_slice(&borsh::to_vec(&book).unwrap()).unwrap();
    let ready = DepositAtCut { parts: 2, due: 10, held: 10, ..initial };
    let ended = book.deposit_at_lock(id, at.block, at.ms).unwrap();
    assert_eq!((ended.parts, ended.due, ended.held), (2, 15, 5));
    for (at, cut) in [(first, initial), (last, ready), (at.block, ended)] {
        assert_eq!(book.service_created_on(id, at, cut).unwrap(), 5);
        let borrowed = DepositAtCut { due: cut.due + 1, held: cut.held - 1, ..cut };
        assert!(borrowed.balanced());
        assert!(book.service_created_on(id, at, borrowed).is_err());
        let shifted = DepositAtCut { opening: cut.opening + 1, burned: cut.burned + 1, ..cut };
        assert!(shifted.balanced());
        assert!(book.service_created_on(id, at, shifted).is_err());
    }
    assert!(book.service_created_on(id, last, initial).is_err());
    assert!(book.service_created_on(id, at.block, ready).is_err());
    assert!(book.service_created_on(id, at.block, DepositAtCut { parts: 1, ..ended }).is_err());
    assert_eq!(book.service_created_on(id, h(96), ended).unwrap(), 0);
}

#[test]
fn delivery_and_payer_return_remain_distinct_while_storage_is_reserved() {
    let (mut book, next) = prefix();
    let id = next.case;
    let visit = |b: &Book| {
        let mut credits = Vec::new();
        b.visit_service_credits(|credit| { credits.push(credit); Ok(()) }).map(|_| credits)
    };
    let early = visit(&book).unwrap();
    assert_eq!(early.len(), 1);
    assert_eq!(early[0].purpose, ServicePurpose::Delivery(0));
    assert_eq!(early[0].amount, 5);
    let at = Position { block: h(95), ms: next.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
    book.sweep(at, &BTreeMap::from([(id, BTreeSet::new())])).unwrap();
    let rows = visit(&book).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], early[0]);
    let r = &book.releases[&id];
    assert_eq!(rows[1], ServiceCredit { source: r.source, purpose: ServicePurpose::Refund,
        block: at.block, recipient: r.refund, amount: 10 });
    book.releases.get_mut(&id).unwrap().fees.refund += 1;
    assert!(visit(&book).is_err());
}

#[test]
fn exact_last_part_survives_restart_and_a_skipped_clock_does_not_invent_a_verdict() {
    let (mut b, p) = prefix();
    let case = p.case;
    let snapshot = borsh::to_vec(&b).unwrap();
    let mut branch: Book = borsh::from_slice(&snapshot).unwrap();
    for wrong in [
        Part { generation: 2, ..p.clone() },
        Part { origin: pos(55, p.origin.ms), ..p.clone() },
        Part { accepted: pos(40, p.accepted.ms + 1), ..p.clone() },
        Part { payer: h(48), ..p.clone() },
        Part { index: 0, ..p.clone() },
    ] {
        assert!(branch.append(wrong).is_err());
    }
    assert_eq!(branch, b);
    b.append(p.clone()).unwrap();
    branch.append(p.clone()).unwrap();
    assert_eq!(b, branch);
    assert_eq!(b.entries[&case].status, Status::Ready);
    assert!(b.append(p.clone()).is_err());
    let failed = [(case, BTreeSet::new())].into();
    let end = b.entries[&case].window.resolve_end;
    b.sweep(pos(45, end), &failed).unwrap();
    assert_eq!(b.entries[&case].status, Status::Ready);
    b.sweep(pos(46, end + 1), &failed).unwrap();
    assert_eq!(b.entries[&case].status, Status::NoSlashHold);
    assert_eq!(b.slots[&0].released, None);
    b.sweep(pos(47, limits().lock_ms), &failed).unwrap();
    branch.sweep(pos(47, limits().lock_ms), &failed).unwrap();
    assert_eq!(b, branch);
    assert_eq!(b.releases[&case].status, Status::Inconclusive);
    assert_eq!(b.releases[&case].fees.refund, 5);
    assert!(b.resolved.is_empty());
    assert!(b.append(p).is_err());
}

#[test]
fn selected_supply_failure_protects_prefix_and_missing_accounting_does_not_free_slot() {
    let (mut b, p) = prefix();
    let case = p.case;
    let saved = b.clone();
    let late = pos(48, p.accepted.ms + 1);
    assert!(b.sweep(late, &BTreeMap::new()).is_err());
    assert_eq!(saved, b);
    let failed = [(case, BTreeSet::new())].into();
    b.sweep(late, &failed).unwrap();
    assert_eq!(b.releases[&case].status, Status::Abandoned);
    assert_eq!(b.releases[&case].fees.refund, 10);
    let mut protected = saved;
    protected.record_supply_failure(case, p.accepted, h(91)).unwrap();
    protected.sweep(late, &failed).unwrap();
    assert!(protected.releases.is_empty());
    protected.sweep(pos(49, limits().lock_ms), &failed).unwrap();
    assert_eq!(protected.releases[&case].status, Status::Inconclusive);
    assert!(protected.resolved.is_empty());
}

#[test]
fn fault_notice_framing_requires_unique_complete_canonical_material_and_bounded_assembly() {
    let ids: [Hash64; 9] = std::array::from_fn(|i| h(i as u64 + 1));
    let bounds = Bounds { fields: [1; FIELDS] };
    let maximum = bounds.maximum(u32::MAX).unwrap();
    let activation = Activation {
        network: ids[0],
        genesis: ids[1],
        profile: ids[2],
        rules: h(19),
        from_daa: 12,
        checkpoint: ids[4],
        max_notice_bytes: maximum,
    };
    assert!(bounds.maximum(maximum - 1).is_err());
    assert!(Bounds { fields: [u32::MAX; FIELDS] }.maximum(u32::MAX).is_err());
    let mut raw = PREFIX.to_vec();
    borsh::to_writer(&mut raw, &(ids, 1u8, Some((h(91), 3u32, 4u32)))).unwrap();
    for i in 0..FIELDS {
        borsh::to_writer(&mut raw, &vec![i as u8]).unwrap();
    }
    let read = |b: &[u8]| Notice::read(b, activation, bounds).is_ok();
    assert!(read(&raw));
    assert_eq!(raw.len(), maximum as usize);
    assert!(!read(&raw[..raw.len() - 1]));
    let mut other = raw.clone();
    other[8 + 9 * 64] = 2;
    assert!(!read(&other));
    *other.last_mut().unwrap() = 1;
    other[8 + 9 * 64] = 1;
    assert!(!read(&other));
    let mut join = Incoming::new(maximum, 2, u64::from(maximum)).unwrap();
    assert!(join.append(h(1), maximum, 0, &raw[..2]).unwrap().is_none());
    assert!(join.append(h(1), maximum, 0, &raw[..2]).is_err());
    assert!(join.append(h(2), maximum, 0, &raw[..2]).is_err());
    assert!(join.append(h(1), maximum, 3, &raw[3..]).is_err());
    assert_eq!(join.append(h(1), maximum, 2, &raw[2..]).unwrap(), Some(raw));
}

#[test]
fn restored_prefix_must_replay_before_abandonment_refund_or_slot_reuse() {
    let (book, last) = prefix();
    let id = last.case;
    let due = pos(41, last.accepted.ms + 1);
    let failed = [(id, BTreeSet::new())].into();
    let raw = borsh::to_vec(&book).unwrap();
    for mutation in 0..7 {
        let mut restored: Book = borsh::from_slice(&raw).unwrap();
        let e = restored.entries.get_mut(&id).unwrap();
        match mutation {
            0 => e.parts[0].data[0] ^= 1,
            1 => e.parts[0].generation += 1,
            2 => e.parts[0].accepted.block = h(66),
            3 => e.parts[0].payer = h(67),
            4 => e.parts[0].fee_recipient = Hash64::default(),
            5 => e.next_end -= 1,
            _ => restored.spent.clear(),
        }
        let before = restored.clone();
        assert!(restored.sweep(due, &failed).is_err());
        assert_eq!(restored, before);
    }
    let mut restored: Book = borsh::from_slice(&raw).unwrap();
    restored.sweep(due, &failed).unwrap();
    let released = restored.clone();
    restored.sweep(due, &failed).unwrap();
    assert_eq!(restored, released);
    assert_eq!(restored.releases[&id].fees.refund, 10);
    assert_eq!(restored.slots[&0].released, Some(due.block));
}

#[test]
fn selected_c1_survives_absent_or_delayed_first_supply_without_opening_economic_notice() {
    for ms in [1100, 1200] {
        let mut p = times();
        p.g14 = None;
        p.clock = p.limits.exec_ms;
        let at = Position { group: u32::MAX, order: u32::MAX, ..pos(31, ms) };
        p.certify(h(32), at).unwrap();
        p.check_receipts(None, None, false).unwrap();
        let mut missed = p.clone();
        assert_eq!(missed.sweep(2001, false).unwrap(), Some(Failure::CertifiedUnsettled));
        assert_eq!(missed.certified, Some((h(32), at)));
        missed.check_receipts(None, None, false).unwrap();

        let g14 = Publication { supply_start: publication().accepted, ..publication() };
        let economic = Publication { accepted: pos(33, 1500), certificate: h(32), ..g14 };
        assert!(p.publish(economic).is_err());
        assert!(p.publish(Publication { accepted: pos(31, ms), supply_start: pos(31, ms), ..g14 }).is_err());
        p.publish(g14).unwrap();
        assert!(p.economic.is_none());
        p.publish(economic).unwrap();
        p.check_receipts(Some(g14), Some(economic), false).unwrap();
        assert_eq!(p.g14.unwrap().origin, g14.accepted);
        assert_eq!(p.economic.unwrap().origin, economic.accepted);
    }
}

#[test]
fn within_a_block_publication_requires_one_clock_and_ordered_supply_and_approval() {
    let mut p = times();
    let g = p.g14.unwrap().origin;
    let old = p.clone();
    assert!(p.certify(h(32), Position { order: 0, ..g }).is_err());
    assert!(p.certify(h(32), Position { ms: g.ms + 1, ..g }).is_err());
    assert_eq!(p, old);
    let at = Position { order: 2, ..g };
    p.certify(h(32), at).unwrap();
    let accepted = Position { order: 4, ..g };
    let event = Publication { accepted, certificate: h(32), supply_start: Position { order: 3, ..g }, ..publication() };
    let original = p.clone();
    assert!(p.publish(Publication { supply_start: Position { order: 5, ..g }, ..event }).is_err());
    assert!(p.publish(Publication { supply_start: Position { order: 3, ms: g.ms - 1, ..g }, ..event }).is_err());
    assert_eq!(p, original);
    p.publish(event).unwrap();
    p.check().unwrap();
    p.check_receipts(Some(publication()), Some(event), false).unwrap();
    assert!(p.check_receipts(None, Some(event), false).is_err());
    assert!(p.check_receipts(Some(publication()), None, false).is_err());
    assert!(p.check_receipts(Some(publication()), Some(Publication { lease: h(900), ..event }), false).is_err());
    let mut damaged: Publications = borsh::from_slice(&borsh::to_vec(&p).unwrap()).unwrap();
    damaged.certified = Some((h(32), Position { order: 5, ..g }));
    assert!(damaged.check().is_err());
    damaged = p;
    damaged.failure = Some(Failure::NotCertified);
    assert!(damaged.check().is_err());
}

#[test]
fn released_generation_replays_all_charges_and_keeps_ordinary_input_separate() {
    let (mut b, last) = prefix();
    let case = last.case;
    let failed = [(case, BTreeSet::from([h(31)]))].into();
    b.sweep(pos(80, last.accepted.ms + 1), &failed).unwrap();
    let retained = borsh::to_vec(&b).unwrap();
    let valid: Book = borsh::from_slice(&retained).unwrap();
    let release = valid.checked_release(case).unwrap();
    assert_eq!(release.occupation, 10);
    assert_eq!(release.delivery, vec![(last.origin, h(50), 5)]);
    assert_eq!(release.refund, h(27));
    assert_eq!(release.fees.refund, 15);
    assert_eq!(valid.checked_storage(case).unwrap().1[&h(31)], settlement::StorageAllocation::Returned(5));
    assert!(release.fees.storage.is_empty());
    assert_eq!(release.ordinary_source, h(88));
    for variant in 0..8 {
        let mut wrong = valid.clone();
        let r = wrong.releases.get_mut(&case).unwrap();
        match variant {
            0 => r.ordinary_source = r.source,
            1 => r.delivery[0].1 = h(51),
            2 => r.delivery[0].2 += 1,
            3 => r.occupation = 0,
            4 => r.measured_units = 1,
            5 => r.failed.clear(),
            6 => r.refund = h(28),
            _ => r.fees.refund -= 1,
        }
        assert!(wrong.checked_release(case).is_err());
    }
}

#[test]
fn a_balanced_ruling_does_not_authorize_another_native_release_or_adjudicator() {
    let (mut ready, last) = prefix();
    let case = last.case;
    ready.append(last.clone()).unwrap();
    let end = Position { group: u32::MAX, order: u32::MAX, ..last.accepted };
    let to = last.fee_recipient;
    for (at, judge, native) in [
        (end, to, true),
        (last.accepted, to, false),
        (Position { block: h(88), ..end }, to, false),
        (end, h(99), false),
    ] {
        let mut book = ready.clone();
        let units = 2u64;
        let receipt = hash(TAG, &(book.scope, case, last.generation, at, false, judge, units)).unwrap();
        book.release(case, at, Status::Dismissed, Some((receipt, judge, units)), &BTreeSet::new()).unwrap();
        let release = book.checked_release(case).unwrap();
        assert_eq!(release.fees.refund, 0);
        assert_eq!(release.fees.storage[&h(31)], 5);
        assert_eq!(book.entries[&case].check_native_release(release).is_ok(), native);
    }
}

#[test]
fn verdict_charge_matches_measured_units_and_never_replaces_delivery() {
    let (mut book, last) = prefix();
    let case = last.case;
    let before = book.clone();
    book.append(last.clone()).unwrap();
    let ready = book.clone();
    let now = pos(88, last.accepted.ms + 1);
    let judge = h(99);
    let measurement = 2u64;
    let receipt = hash(TAG, &(book.scope, case, last.generation, now, false, judge, measurement)).unwrap();
    book.release(case, now, Status::Dismissed, Some((receipt, judge, measurement)), &BTreeSet::new()).unwrap();
    let r = book.checked_release(case).unwrap();
    assert_eq!(r.fees.adjudication, 5);
    assert_eq!(r.delivery.len(), 2);
    assert_eq!(r.fees.refund, 0);
    let due = book.charges_since(&ready).unwrap();
    let only = &due[&h(23)];
    assert_eq!((only.opening, only.occupation, only.remaining), (10, 0, 0));
    assert!(only.delivery.is_empty());
    assert_eq!(only.terminal.unwrap(), r);
    assert!(book.refunds_since(&ready).unwrap().is_empty());
    let joined = book.charges_since(&before).unwrap();
    assert_eq!(joined[&h(23)].delivery, &[5]);
    assert_eq!(joined[&h(23)].parts[0].accepted, last.accepted);
    assert_eq!(joined[&h(23)].opening, 15);
    assert!(book.charges_since(&book).unwrap().is_empty());
    let mut changed = book.clone();
    changed.releases.get_mut(&case).unwrap().measured_units = 3;
    assert!(changed.checked_release(case).is_err());
    book.releases.get_mut(&case).unwrap().adjudicator = Some(h(100));
    assert!(book.checked_release(case).is_err());
}

#[test]
fn the_last_possible_window_is_only_a_rejection_bound_and_cannot_displace_an_earlier_publication() {
    let limits = limits();
    let exact = limits.window(pos(301, limits.publication_ms)).unwrap();
    let earlier = limits.window(pos(300, limits.latest_g14_ms)).unwrap();
    assert!(limits.within_outer_bound(exact.notice_end, true).unwrap());
    assert!(!limits.within_outer_bound(exact.notice_end + 1, true).unwrap());
    assert!(limits.within_outer_bound(exact.resolve_end, false).unwrap());
    assert!(!limits.within_outer_bound(exact.resolve_end + 1, false).unwrap());
    assert!(!limits.within_outer_bound(limits.lock_ms, false).unwrap());
    assert!(limits.within_outer_bound(earlier.resolve_end + 1, false).unwrap());
    assert_eq!(times().g14.unwrap().resolve_end, earlier.resolve_end);
}

#[test]
fn registered_service_checks_the_whole_grant_before_any_nonrefundable_cost() {
    let (book, part) = prefix();
    let entry = &book.entries[&part.case];
    let s = &entry.start;
    let amount = s.quote.total().unwrap();
    let source = Source {
        id: s.source,
        owner: s.payer,
        currency: h(101),
        asset: Asset::Service,
        opening: amount,
        recipient: h(102),
        refund: s.refund,
        burn: h(103),
        cap: amount,
    };
    let check = |row| s.check_service(&row, entry.ordinary_source, amount);
    check(source).unwrap();
    assert!(s.check_service(&source, s.source, amount).is_err());
    assert!(s.check_service(&source, entry.ordinary_source, entry.remaining).is_err());
    for wrong in [
        Source { opening: amount - 1, ..source },
        Source { cap: amount - 1, ..source },
        Source { owner: s.claimant, ..source },
        Source { refund: h(111), ..source },
        Source { id: h(112), ..source },
        Source { asset: Asset::Bond, ..source },
    ] {
        assert!(check(wrong).is_err());
    }
}

#[test]
fn ordered_last_piece_precedes_sweep_and_only_the_original_branch_has_a_refund() {
    let (before, part) = prefix();
    before.check_snapshot().unwrap();
    let case = part.case;
    let funding = BTreeMap::new();
    let failed = [(case, BTreeSet::new())].into();
    let actions = [UploadRecord::Next(&part)];
    let mut scratch = before.clone();
    let step = UploadStep {
        g14: publication(),
        economic: None,
        records: &actions,
        funding: &funding,
        failed_storage: &failed,
        sweep: court_position_after(part.accepted),
    };
    scratch.replay_upload(&step, |_, _, _, _| unreachable!()).unwrap();
    scratch.check_snapshot().unwrap();
    assert_eq!(scratch.entries[&case].status, Status::Ready);
    assert!(scratch.refunds_since(&before).unwrap().is_empty());

    let mut unpaid = before.clone();
    let jump = UploadStep { records: &[], sweep: pos(42, part.accepted.ms + 1), ..step };
    unpaid.replay_upload(&jump, |_, _, _, _| unreachable!()).unwrap();
    let bytes = borsh::to_vec(&unpaid).unwrap();
    let restored = borsh::from_slice::<Book>(&bytes).unwrap();
    assert_eq!(restored.refunds_since(&before).unwrap()[&h(23)].fees.refund, 10);
    assert!(restored.refunds_since(&unpaid).unwrap().is_empty());
    assert!(restored.refunds_since(&scratch).is_err());
    assert_eq!(before.entries[&case].status, Status::Uploading);
    assert!(!before.spent.contains(&h(88)));
}

fn court_position_after(at: Position) -> Position {
    Position { order: at.order + 1, ..at }
}

#[test]
fn release_restore_rejects_mutable_deadlines_and_orphaned_or_repriced_generations() {
    let (mut book, part) = prefix();
    let id = part.case;
    book.sweep(pos(51, part.accepted.ms + 1), &[(id, BTreeSet::new())].into()).unwrap();
    book.check_snapshot().unwrap();
    for variant in 0..8 {
        let mut wrong = book.clone();
        match variant {
            0 => {
                wrong.entries.get_mut(&id).unwrap().next_end -= 1;
            }
            1 => {
                wrong.entries.get_mut(&id).unwrap().upload_end += 1;
            }
            2 => {
                wrong.entries.get_mut(&id).unwrap().parts[0].data.clear();
            }
            3 => {
                wrong.spent.insert(h(112));
            }
            4 => {
                wrong.slots.remove(&0);
            }
            5 => {
                wrong.slots.get_mut(&0).unwrap().generation += 1;
            }
            6 => {
                wrong.resolved.insert(id.violation, h(56));
            }
            _ => {
                wrong.releases.get_mut(&id).unwrap().fees.refund += 1;
            }
        }
        assert!(wrong.check_snapshot().is_err(), "variant {variant}");
    }
}

#[test]
fn incomplete_storage_evidence_for_a_second_slot_rolls_back_the_whole_sweep() {
    let (mut b, part) = prefix();
    let a = part.case;
    let mut e = b.entries[&a].clone();
    let second = Case { digest: h(999), ..a };
    e.start.case = second;
    e.start.slot = 1;
    e.start.source = h(101);
    e.ordinary_source = h(102);
    e.start.booked.id = h(103);
    e.parts[0].case = second;
    e.origin.order += 1;
    e.parts[0].origin = e.origin;
    e.parts[0].accepted = e.origin;
    b.entries.insert(second, e);
    b.spent.insert(h(101));
    b.slots.insert(1, Slot { case: second, ..b.slots[&0] });
    b.check_snapshot().unwrap();
    let initial = b.clone();
    let mut wrong = initial.clone();
    wrong.entries.get_mut(&second).unwrap().ordinary_source = h(88);
    assert!(wrong.check_snapshot().is_err());
    wrong = initial.clone();
    let e = wrong.entries.get_mut(&second).unwrap();
    e.origin.order -= 1;
    e.parts[0].origin = e.origin;
    e.parts[0].accepted = e.origin;
    assert!(wrong.check_snapshot().is_err());
    let now = pos(50, part.accepted.ms + 1);
    let mut known = BTreeMap::from([(a, BTreeSet::new())]);
    assert!(b.sweep(now, &known).is_err());
    assert_eq!(b, initial);
    known.insert(second, BTreeSet::new());
    b.sweep(now, &known).unwrap();
    assert_eq!(b.refunds_since(&initial).unwrap().len(), 2);
    let closed = b.clone();
    b.sweep(pos(51, now.ms + 3), &known).unwrap();
    let mut delayed = b.clone();
    delayed.releases.get_mut(&second).unwrap().accepted = pos(51, now.ms + 3);
    delayed.slots.get_mut(&1).unwrap().released = Some(h(51));
    // The amount and deadline look valid individually, but the other
    // case proves that the first eligible sweep occurred earlier.
    delayed.checked_release(second).unwrap();
    let raw = borsh::to_vec(&delayed).unwrap();
    assert!(borsh::from_slice::<Book>(&raw).unwrap().check_snapshot().is_err());
    assert!(b.refunds_since(&closed).unwrap().is_empty());
}

#[test]
fn release_recycles_simultaneous_capacity_only_on_the_next_update_and_preserves_ingress() {
    let (mut b, part) = prefix();
    let old = &b.entries[&part.case];
    let due = pos(51, part.accepted.ms + 1);
    let child = pos(52, due.ms);
    let next = Booking { id: h(65), start: child.ms, end: old.window.resolve_end, remaining: [1; 9] };
    let mut limits =
        Calendar { intervals: vec![(0, child.ms - 1, [51; 9]), (child.ms, 31_000_000, [51; 9])], total: [51; 9], direct: [1; 9] };
    let work = b.occupancy().unwrap();
    assert_eq!((work.active, work.unused, work.accepted, work.released), (1, 1, 1, 0));
    assert_eq!((work.fragments_left, work.body_bytes_left, work.retained_bytes), (1, 10, 10));
    assert_eq!((work.pending_verification_units, work.held_fees), (10, 15));
    b.check_capacity(&limits, &[], None, false).unwrap();
    assert!(b.check_capacity(&limits, &[], Some((&next, child)), false).is_err());
    let mut ready = b.clone();
    ready.append(part.clone()).unwrap();
    let work = ready.occupancy().unwrap();
    assert_eq!((work.active, work.fragments_left, work.pending_verification_units, work.held_fees), (1, 0, 10, 10));
    assert!(ready.check_capacity(&limits, &[], Some((&next, child)), false).is_err());
    b.sweep(due, &[(part.case, BTreeSet::new())].into()).unwrap();
    let restored: Book = borsh::from_slice(&borsh::to_vec(&b).unwrap()).unwrap();
    restored.check_snapshot().unwrap();
    let work = restored.occupancy().unwrap();
    assert_eq!((work.active, work.unused, work.accepted, work.released), (0, 2, 1, 1));
    assert_eq!((work.held_fees, work.pending_verification_units, work.retained_bytes), (0, 0, 10));
    assert!(restored.check_capacity(&limits, &[], Some((&next, due)), false).is_err());
    limits.intervals[0].2[1] = 2;
    limits.intervals[1].2[1] = 2;
    limits.total[1] = 3;
    restored.check_capacity(&limits, &[], Some((&next, child)), false).unwrap();
    limits.total[1] = 2;
    assert!(restored.check_capacity(&limits, &[], Some((&next, child)), false).is_err());
    limits.total[1] = 3;
    limits.intervals[0].2[1] = 1;
    assert!(restored.check_capacity(&limits, &[], Some((&next, child)), false).is_err());
    // An independent calendar that starts after the old ingress sees
    // the reusable simultaneous slot, not another historical arrival.
    limits.intervals.remove(0);
    limits.total[1] = 2;
    restored.check_capacity(&limits, &[], Some((&next, child)), true).unwrap();
}

#[test]
fn overdue_prefix_still_holds_capacity_until_sweep_and_is_not_a_completed_snapshot() {
    let (mut b, p) = prefix();
    let cut = pos(52, p.accepted.ms + 1);
    b.times.advance(cut.ms).unwrap();
    assert!(b.check_snapshot().is_err());
    let before = b.occupancy_before_sweep().unwrap();
    assert_eq!((before.active, before.held_fees), (1, 15));
    b.sweep(cut, &[(p.case, BTreeSet::new())].into()).unwrap();
    let after = b.occupancy().unwrap();
    assert_eq!((after.active, after.held_fees, after.released), (0, 0, 1));
}

#[test]
fn first_delivery_and_timeout_refund_are_reconstructed_without_recharging_occupation() {
    let (prefix, last) = prefix();
    let mut empty = prefix.clone();
    empty.entries.clear();
    empty.slots.clear();
    empty.spent.clear();
    let first = prefix.charges_since(&empty).unwrap();
    let paid = &first[&h(23)];
    assert_eq!((paid.opening, paid.occupation, paid.remaining), (30, 10, 15));
    assert_eq!((paid.parts[0].accepted, paid.parts[0].fee_recipient, paid.delivery[0]), (last.origin, h(50), 5));
    assert!(paid.terminal.is_none());
    let mut after = prefix.clone();
    after.sweep(pos(97, last.accepted.ms + 1), &[(last.case, BTreeSet::new())].into()).unwrap();
    let cold: Book = borsh::from_slice(&borsh::to_vec(&after).unwrap()).unwrap();
    let changes = cold.charges_since(&prefix).unwrap();
    assert_eq!(cold.checked_storage(last.case).unwrap().1[&h(31)], settlement::StorageAllocation::Reserved(5));
    let mut damaged = cold.clone();
    damaged.entries.get_mut(&last.case).unwrap().parts[0].data[0] ^= 1;
    assert!(damaged.checked_storage(last.case).is_err());
    let closed = &changes[&h(23)];
    let end = closed.terminal.unwrap();
    assert_eq!((closed.opening, closed.occupation, closed.remaining), (15, 0, 0));
    assert!(closed.parts.is_empty() && closed.delivery.is_empty());
    assert_eq!((end.fees.storage[&h(31)], end.refund, end.fees.refund), (5, h(27), 10));
    assert!(cold.charges_since(&after).unwrap().is_empty());
    assert!(prefix.charges_since(&cold).is_err());
}

#[test]
fn paid_head_rejects_a_different_original_or_commitment_before_any_service_charge() {
    let (b, part) = prefix();
    let s = &b.entries[&part.case].start;
    let v = s.case.violation;
    s.check_original(v.claim, v.original, v.commitment).unwrap();
    assert!(s.check_original(h(99), v.original, v.commitment).is_err());
    assert!(s.check_original(v.claim, h(99), v.commitment).is_err());
    assert!(s.check_original(v.claim, v.original, h(99)).is_err());
    assert!(s.check_original(v.claim, v.original, Hash64::default()).is_err());
}

#[test]
fn historical_receipts_cannot_backdate_a_publication_or_assign_two_clocks_to_one_supply_block() {
    let (mut book, _) = prefix();
    book.entries.clear();
    book.slots.clear();
    book.spent.clear();
    let mut prior = book.clone();
    prior.times = times();
    prior.times.advance(1500).unwrap();
    assert!(book.charges_since(&prior).is_err());
    prior.times = times();
    assert!(book.charges_since(&prior).unwrap().is_empty());
    let economic = Publication { certificate: h(24), accepted: pos(16, 1600), ..publication() };
    book.times.check_receipts(Some(publication()), Some(economic), false).unwrap();
    let wrong = Publication { supply_start: pos(8, 1001), ..economic };
    assert!(book.times.check_receipts(Some(publication()), Some(wrong), false).is_err());
}

#[test]
fn measured_judgment_spends_only_verified_work_and_preserves_the_selected_part_recipient() {
    let (mut book, mut last) = prefix();
    let case = last.case;
    last.fee_recipient = h(75);
    let payee = last.fee_recipient;
    let cut = Position { group: u32::MAX, order: u32::MAX, ..last.accepted };
    book.append(last).unwrap();
    let ready = book.clone();
    for units in [0, 11, u64::MAX] {
        assert!(book.release_measured(case, cut, payee, (true, units), &BTreeSet::new()).is_err());
        assert_eq!(book, ready);
    }
    for refuted in [false, true] {
        let mut decided = ready.clone();
        decided.release_measured(case, cut, payee, (refuted, 7), &BTreeSet::new()).unwrap();
        let receipt = decided.checked_release(case).unwrap();
        assert_eq!(receipt.status, if refuted { Status::Refuted } else { Status::Dismissed });
        assert_eq!(receipt.adjudicator, Some(payee));
        assert_eq!(receipt.measured_units, 7);
        assert_eq!(receipt.fees.adjudication, 5);
        assert_eq!(receipt.fees.storage.get(&h(31)), Some(&5));
        assert_eq!(receipt.fees.refund, 0);
        let mut from_prefix = ready.clone();
        for (at, who, ruling) in [
            (Position { block: h(788), ..cut }, payee, (refuted, 7)),
            (cut, h(789), (refuted, 7)),
            (cut, payee, (!refuted, 7)),
            (cut, payee, (refuted, 8)),
        ] {
            assert!(from_prefix.reopen_judgment(&decided, case, at, who, ruling).is_err());
            assert_eq!(from_prefix, ready);
        }
        let mut detached = ready.clone();
        detached.entries.get_mut(&case).unwrap().parts[0].fee_recipient = h(790);
        assert!(detached.reopen_judgment(&decided, case, cut, payee, (refuted, 7)).is_err());
        from_prefix.reopen_judgment(&decided, case, cut, payee, (refuted, 7)).unwrap();
        assert_eq!(from_prefix, decided);
        let bytes = borsh::to_vec(&decided).unwrap();
        let mut restored: Book = borsh::from_slice(&bytes).unwrap();
        restored.check_snapshot().unwrap();
        assert_eq!(restored.has_selected_refutation().unwrap(), refuted);
        assert!(!ready.has_selected_refutation().unwrap());
        assert!(restored.release_measured(case, cut, payee, (refuted, 7), &BTreeSet::new()).is_err());
        assert_eq!(restored, decided);
        restored.releases.get_mut(&case).unwrap().measured_units = 8;
        assert!(restored.check_snapshot().is_err());
        if refuted {
            assert!(restored.has_selected_refutation().is_err());
        }
    }
}

pub(crate) fn reused_slot() -> (Book, Book, Part) {
    let (mut book, last) = prefix();
    let first = last.case;
    let mut second = book.entries[&first].clone();
    let next = Case { digest: h(993), ..first };
    // The first upload stalled early enough to leave a second admission
    // within the original notice window.
    let old = book.entries.get_mut(&first).unwrap();
    let shift = PROGRESS + 1;
    old.origin.ms -= shift;
    old.parts[0].origin = old.origin;
    old.parts[0].accepted = old.origin;
    old.next_end -= shift;
    old.upload_end -= shift;
    book.slots.get_mut(&0).unwrap().first_second = old.origin.ms / 1000;
    book.times.clock = old.origin.ms;
    book.check_snapshot().unwrap();
    let cut = Position { group: u32::MAX, order: u32::MAX, ..pos(97, second.origin.ms) };
    book.sweep(cut, &[(first, BTreeSet::new())].into()).unwrap();
    let closed = book.clone();

    second.start.case = next;
    second.start.generation = 2;
    second.start.source = h(101);
    second.start.booked.id = h(102);
    second.ordinary_source = h(103);
    second.origin.block = h(98);
    second.parts[0].generation = 2;
    second.parts[0].case = next;
    second.parts[0].origin = second.origin;
    second.parts[0].accepted = second.origin;
    for at in [None, Some(second.origin)] {
        let check = |s: &Start, ordinary| closed.check_open_terms(s, ordinary, second.origin.ms, at);
        check(&second.start, second.ordinary_source).unwrap();
        assert!(check(&second.start, closed.entries[&first].ordinary_source).is_err());
        assert!(check(&second.start, closed.entries[&first].start.source).is_err());
        let mut missing = second.start.clone();
        missing.booked.id = Hash64::default();
        assert!(check(&missing, second.ordinary_source).is_err());
    }
    book.slots.insert(0, Slot { generation: 2, first_second: second.origin.ms / 1000, released: None, case: next });
    book.spent.insert(second.start.source);
    book.entries.insert(next, second);
    (closed, book, last)
}

#[test]
fn reused_slot_restores_both_generations_and_only_the_successor_accrues_new_fees() {
    let (closed, book, last) = reused_slot();
    let first = last.case;
    let old_refund = closed.checked_release(first).unwrap().fees.refund;
    let mut restored: Book = borsh::from_slice(&borsh::to_vec(&book).unwrap()).unwrap();
    let usage = restored.occupancy().unwrap();
    assert_eq!((usage.accepted, usage.active, usage.released), (2, 1, 1));
    assert_eq!(closed.latest_generation(first).unwrap(), 1);
    assert_eq!(restored.latest_generation(first).unwrap(), 2);
    assert_eq!(restored.latest_generation(restored.slots[&0].case).unwrap(), 2);
    let mut stale = restored.clone();
    stale.slots.get_mut(&0).unwrap().generation = 1;
    assert!(stale.latest_generation(first).is_err());
    let charges = restored.charges_since(&closed).unwrap();
    assert_eq!(charges.len(), 1);
    assert_eq!(charges[&h(101)].start.generation, 2);
    assert!(restored.refunds_since(&closed).unwrap().is_empty());
    assert!(restored.append(last).is_err());
    assert_eq!(restored, book);
    assert_eq!(restored.checked_release(first).unwrap().fees.refund, old_refund);

    let mut same = book.clone();
    same.releases.get_mut(&first).unwrap().accepted.block = h(98);
    assert!(same.check_snapshot().is_err());
    let mut missing = book;
    missing.entries.remove(&first);
    missing.releases.remove(&first);
    missing.spent.remove(&h(23));
    assert!(missing.check_snapshot().is_err());
}

fn service_grant(n: u64) -> Source {
    Source {
        id: h(n),
        owner: h(22),
        currency: h(26),
        asset: Asset::Service,
        opening: 30,
        recipient: h(31),
        refund: h(27),
        burn: h(29),
        cap: 30,
    }
}

#[test]
fn mixed_funding_reopens_the_actual_pre_failure_prefix_and_keeps_later_deposits_separate() {
    use crate::palw_state_v2::CourtPointV3;
    let grant = service_grant(23);
    let sources = [Source { id: h(63), asset: Asset::Principal, ..grant }, grant, Source { id: h(64), ..grant }];
    let plan = Plan { variants: std::array::from_fn(|_| sources.to_vec()) };
    let at = CourtPointV3 { block: h(93), daa: 8, ms: 2001 };
    for (block, present) in [(93, true), (94, false)] {
        let (mut b, next) = filing_prefix(Some(pos(block, at.ms)));
        b.scope.funding = hash(TAG, &sources.as_slice()).unwrap();
        b.scope.failure_plan = hash(TAG, &plan).unwrap();
        let mut fixed = FailureRecord {
            fixed: at,
            terminal: Failure::CertifiedUnsettled,
            lock: None,
            native_fees_at_cut: 0,
            native_fees_after_cut: 0,
            pending_at_cut: u64::from(present),
            inconclusive_at_lock: 0,
            adverse_after_cut: false,
        };
        let prefix = borsh::to_vec(&b).unwrap();
        let initial = b.failure_deposits(&sources, &plan, fixed).unwrap();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[&grant.id].at_failure.is_some(), present);
        assert_eq!(initial[&grant.id].current.held, 15);
        let at_end = Position { block: h(98), group: u32::MAX, order: u32::MAX, ms: next.accepted.ms + 1 };
        b.sweep(at_end, &[(next.case, BTreeSet::new())].into()).unwrap();
        fixed.lock = Some(CourtPointV3 { block: h(99), daa: 12, ms: b.times.limits.lock_ms });
        let tail = b.failure_deposits(&sources, &plan, fixed).unwrap();
        let d = tail[&grant.id];
        assert_eq!(d.at_failure, initial[&grant.id].at_failure);
        if let Some(first) = d.at_failure {
            assert_eq!(b.service_created_on(next.case, at.block, first).unwrap(), 5);
        }
        assert_eq!(b.service_created_on(next.case, h(98), d.current).unwrap(), 10);
        assert_eq!(b.service_created_on(next.case, h(99), d.current).unwrap(), 0);
        assert_eq!(d.at_lock, Some(d.current));
        assert_eq!((d.current.due, d.current.held), (15, 5));
        let mut reordered = sources;
        reordered.swap(0, 2);
        let other = Plan { variants: std::array::from_fn(|_| reordered.to_vec()) };
        assert!(b.failure_deposits(&reordered, &other, fixed).is_err());
        b.scope.funding = hash(TAG, &reordered.as_slice()).unwrap();
        assert!(b.failure_deposits(&reordered, &other, fixed).is_err());
        let restored: Book = borsh::from_slice(&prefix).unwrap();
        fixed.lock = None;
        assert_eq!(restored.failure_deposits(&sources, &plan, fixed).unwrap(), initial);
    }
}

#[test]
fn retired_filing_at_miss_and_successor_at_lock_keep_separate_reserves_and_pending_counts() {
    use crate::palw_state_v2::CourtPointV3;
    let sources = [service_grant(23), service_grant(101)];
    let plan = Plan { variants: std::array::from_fn(|_| sources.to_vec()) };
    let miss = CourtPointV3 { block: h(93), daa: 8, ms: 2001 };
    let (mut book, old_part) = filing_prefix(Some(pos(93, miss.ms)));
    book.scope.funding = hash(TAG, &sources.as_slice()).unwrap();
    book.scope.failure_plan = hash(TAG, &plan).unwrap();
    let old = old_part.case;
    let at = Position { group: u32::MAX, order: u32::MAX, ..pos(95, old_part.accepted.ms + 1) };
    book.sweep(at, &[(old, BTreeSet::new())].into()).unwrap();
    let old_id = book.service_records(old).unwrap().storage_id(h(31), 5).unwrap();

    // Reuse the slot on another block at the release clock. Both
    // generations have the same provider and the same storage amount.
    let (mut fresh, mut last) = filing_prefix(Some(pos(96, at.ms)));
    let mut entry = fresh.entries.remove(&old).unwrap();
    let next = Case { violation: Violation { commitment: h(97), ..old.violation }, ..old };
    entry.start.case = next;
    entry.start.generation = 2;
    entry.start.source = h(101);
    entry.start.booked.id = h(102);
    entry.ordinary_source = h(103);
    for part in [&mut entry.parts[0], &mut last] {
        part.case = next;
        part.generation = 2;
    }
    book.slots.insert(0, Slot { generation: 2, first_second: at.ms / 1000, released: None, case: next });
    book.spent.insert(entry.start.source);
    book.entries.insert(next, entry);
    book.append(last).unwrap();
    let lock = CourtPointV3 { block: h(99), daa: 12, ms: book.times.limits.lock_ms };
    let end = Position { group: u32::MAX, order: u32::MAX, ..pos(99, lock.ms) };
    book.sweep(end, &[(next, BTreeSet::new())].into()).unwrap();
    let book: Book = borsh::from_slice(&borsh::to_vec(&book).unwrap()).unwrap();
    book.check_snapshot().unwrap();
    let fixed = FailureRecord {
        fixed: miss,
        terminal: Failure::CertifiedUnsettled,
        lock: Some(lock),
        native_fees_at_cut: 0,
        native_fees_after_cut: 0,
        pending_at_cut: 1,
        inconclusive_at_lock: 1,
        adverse_after_cut: false,
    };
    let reopen = |record| book.failure_deposits(&sources, &plan, record);
    let rows = reopen(fixed).unwrap();
    assert_eq!(rows[&h(23)].at_failure.unwrap().held, 15);
    assert_eq!(rows[&h(101)].at_failure, None);
    assert_eq!(book.releases[&old].fees.refund, 10);
    assert_eq!(book.releases[&next].fees.refund, 5);
    for grant in sources {
        assert_eq!(rows[&grant.id].at_lock.unwrap().held, 5);
    }
    assert_eq!(book.service_records(old).unwrap().storage_id(h(31), 5).unwrap(), old_id);
    assert_ne!(book.service_records(next).unwrap().storage_id(h(31), 5).unwrap(), old_id);
    assert!(reopen(FailureRecord { pending_at_cut: 0, ..fixed }).is_err());
    assert!(reopen(FailureRecord { inconclusive_at_lock: 0, ..fixed }).is_err());
    assert!(reopen(FailureRecord { inconclusive_at_lock: 0, lock: None, ..fixed }).is_err());
    // Additional unanswered material coordinates do not belong to a
    // service deposit and must not alter either refund or reserve.
    assert_eq!(reopen(FailureRecord { pending_at_cut: 3, inconclusive_at_lock: 2, ..fixed }).unwrap(), rows);
}

#[test]
fn published_lock_keeps_material_only_failure_out_of_the_filing_book() {
    use crate::palw_state_v2::CourtPointV3;
    let sources = [service_grant(23)];
    let plan = Plan { variants: std::array::from_fn(|_| sources.to_vec()) };
    for ready in [false, true] {
        let (mut book, part) = prefix();
        book.scope.funding = hash(TAG, &sources.as_slice()).unwrap();
        book.scope.failure_plan = hash(TAG, &plan).unwrap();
        let lock = CourtPointV3 { block: h(99), daa: 12, ms: book.times.limits.lock_ms };
        let case = part.case;
        if ready {
            book.append(part).unwrap();
        }
        let end = Position { group: u32::MAX, order: u32::MAX, ..pos(99, lock.ms) };
        book.sweep(end, &[(case, BTreeSet::new())].into()).unwrap();
        let fixed = FailureRecord {
            fixed: lock,
            terminal: Failure::Inconclusive,
            lock: Some(lock),
            native_fees_at_cut: 0,
            native_fees_after_cut: 0,
            pending_at_cut: 1,
            inconclusive_at_lock: 1,
            adverse_after_cut: false,
        };
        // The aggregate may describe either the unresolved filing or a
        // separate unanswered request alongside an abandoned filing.
        let rows = book.failure_deposits(&sources, &plan, fixed).unwrap();
        assert_eq!(rows[&h(23)].at_failure, rows[&h(23)].at_lock);
        assert_eq!(rows[&h(23)].current.held, 5);
        assert_eq!(book.times.failure, ready.then_some(Failure::Inconclusive));
        book.times.failure = (!ready).then_some(Failure::Inconclusive);
        assert!(book.failure_deposits(&sources, &plan, fixed).is_err());
    }
}

#[test]
fn local_witness_borrows_single_parts_and_preserves_selected_history() {
    use std::borrow::Cow;
    let (mut book, last) = prefix();
    let id = last.case;
    book.append(last).unwrap();
    let history = borsh::to_vec(&book).unwrap();
    let entry = &book.entries[&id];
    let manifest = entry.start.manifest(100).unwrap();
    let raw = entry.local_witness(id, &manifest).unwrap();
    assert!(matches!(raw, Cow::Owned(_)));
    let mut single = entry.clone();
    single.parts.truncate(1);
    single.parts[0].data = raw.into_owned();
    single.start.digests = vec![hash(TAG, &single.parts[0].data).unwrap()];
    let mut one = manifest;
    one.parts = 1;
    assert!(matches!(single.local_witness(id, &one).unwrap(), Cow::Borrowed(_)));
    single.parts[0].data[0] ^= 1;
    assert!(single.local_witness(id, &one).is_err());
    assert!(entry.local_witness(id, &one).is_err());
    assert_eq!(borsh::to_vec(&book).unwrap(), history);
}
