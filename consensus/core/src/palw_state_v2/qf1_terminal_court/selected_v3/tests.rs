//! No credentials, release, accepted funds or historical signature are
//! generated. Operate only on the selected evidence projection.
use super::*;
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_native_resource_v1::NativeWireReaderV1;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn at(b: u64, ms: u64) -> Observed {
    Observed { block: h(b), daa: 7, ms }
}
pub(super) fn limits() -> court::Limits {
    court::Limits {
        exec_ms: 100,
        latest_g14_ms: 200,
        publication_ms: 300,
        lock_ms: 30_000_000,
        protected_until_ms: 31_000_000,
        lease_until_ms: 31_000_000,
        retained_until_ms: 31_000_000,
        parts: crate::palw_tb1::winner_capacity::SplitFilingPolicy {
            from_daa: 5,
            cases_per_claim: 1,
            witness_bytes: 60,
            chunk_bytes: 20,
            min_fee_per_part: 5,
        },
        case_receipt_bytes: 100,
        live_case_bytes: 200,
        body_and_undo_bytes: 100,
        reserved_history: 10_000_000,
    }
}
fn initial() -> Selected {
    Selected {
        reservation: h(2),
        claim: h(3),
        original: at(4, 110),
        work: h(5),
        g14: None,
        certificate: None,
        adverse: None,
        missed: None,
        locked: None,
    }
}
fn delta(p: Observed, keys: Vec<Vec<u8>>) -> PalwStateDeltaV2 {
    PalwStateDeltaV2 {
        point: Point { block: p.block, daa_score: p.daa, blue_score: 11, subsidy: 0 },
        entries: keys.into_iter().map(|key| Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(vec![1]) }).collect(),
    }
}
#[test]
fn retained_origins_are_reopened_on_first_credit_and_same_daa_replacement() {
    let mut row = initial();
    assert!(origin::changed(None, &row));
    let before = row;
    row.advance(at(6, 200), Some((h(6), h(7))), None, None, limits()).unwrap();
    assert!(origin::changed(Some(before), &row));
    let old = row;
    row.advance(at(8, 300), Some((h(6), h(7))), Some(h(9)), None, limits()).unwrap();
    assert!(origin::changed(Some(old), &row));
    let restored = borsh::from_slice::<Selected>(&borsh::to_vec(&row).unwrap()).unwrap();
    assert!(!origin::changed(Some(restored), &row));
    row.certificate = Some((at(10, 300), h(9)));
    assert!(origin::changed(Some(restored), &row));
    assert!(origin::reopen(&State::genesis(), &row).is_err());
}

#[test]
fn same_daa_replay_requires_the_same_g14_first_credit_and_clock() {
    let mut row = initial();
    let p = at(6, 200);
    let g = Some((p.block, h(7)));
    let limits = limits();
    limits.check().unwrap();
    let before = row;
    row.advance(p, g, None, None, limits).unwrap();
    let d = delta(p, vec![super::super::public_key(originals::PREFIX, row.claim)]);
    replay::replay_row(row, Some(before), p, limits, &d).unwrap();
    assert!(replay::replay_row(row, Some(before), at(12, 200), limits, &d).is_err());
    assert!(replay::replay_row(row, Some(before), p, limits, &delta(p, vec![])).is_err());
    let signed = row;
    let accepted = at(8, 300);
    row.advance(accepted, g, Some(h(9)), None, limits).unwrap();
    let paid = delta(accepted, vec![super::super::public_key(credit::WORK, row.work)]);
    replay::replay_row(row, Some(signed), accepted, limits, &paid).unwrap();
    assert!(replay::replay_row(row, Some(signed), at(10, 300), limits, &paid).is_err());
    assert!(replay::replay_row(row, Some(signed), at(8, 301), limits, &paid).is_err());
    let bytes = borsh::to_vec(&row).unwrap();
    let mut restored: Selected = borsh::from_slice(&bytes).unwrap();
    restored.advance(at(11, 301), g, Some(h(9)), None, limits).unwrap();
    assert_eq!(restored.missed, Some((at(11, 301), Failure::CertifiedUnsettled)));
    assert_eq!(restored.certificate, row.certificate);
    assert!(restored.advance(at(12, 302), g, Some(h(27)), None, limits).is_err());
    // Reorg to the pre-credit branch. The new cut cannot inherit C1.
    let mut sibling = signed;
    sibling.advance(at(12, 301), g, None, None, limits).unwrap();
    assert_eq!(sibling.missed, Some((at(12, 301), Failure::NotCertified)));
    assert!(sibling.advance(at(13, 302), g, Some(h(9)), None, limits).is_err());
}
#[test]
fn selected_refutation_keeps_its_owner_and_requires_the_native_receipt() {
    let mut row = initial();
    let p = at(22, 180);
    let receipt = Qf1RefutationReceipt {
        case: h(21),
        decision: p.block,
        verdict_marker: [10; 64],
        filing: crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource { transaction: h(23), funding: None },
    };
    row.advance(p, None, None, Some(receipt), limits()).unwrap();
    let changed = delta(p, vec![super::super::public_key(b"F", row.claim)]);
    replay::replay_row(row, Some(initial()), p, limits(), &changed).unwrap();
    assert!(replay::replay_row(row, Some(initial()), p, limits(), &delta(p, vec![])).is_err());
    assert!(row.advance(at(24, 190), None, None, Some(Qf1RefutationReceipt { decision: h(24), ..receipt }), limits()).is_err());
    assert_eq!(row.adverse, Some((p, receipt)));
}
#[test]
fn orphan_selected_claim_and_damaged_history_are_not_legacy_contracts() {
    let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
    let legacy = super::super::public_key(b"R", h(3));
    route.aux.insert((TABLE, legacy.clone()), borsh::to_vec(&(h(4), 11u64)).unwrap());
    validate_snapshot(&route).unwrap();
    let row = initial();
    let bytes = borsh::to_vec(&row).unwrap();
    let k = key(CLAIM, row.claim);
    let scan = |b: &[u8]| replay::scan(&k, &mut NativeWireReaderV1::new(b, b.len() as u64)).unwrap().is_ok();
    assert!(scan(&bytes));
    assert!(!scan(&bytes[1..]));
    assert!(!scan(&[bytes.as_slice(), &[0]].concat()));
    assert!(replay::scan(&legacy, &mut NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64)).is_none());
    route.aux.insert((TABLE, k), bytes);
    assert!(validate_snapshot(&route).is_err());
}

#[test]
fn a_release_retries_missing_history_without_recording_a_new_supplier_hold() {
    use crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault;
    // The early sweep can see an unmirrored reply. Recheck the same
    // selection after the duty fold, retaining no local retry flag.
    assert!(release_hold(Err(invalid())).unwrap());
    assert!(release_hold(Ok(true)).unwrap());
    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::OutOfMemory] {
        assert!(matches!(release_hold(Err(kind.into())), Err(Error::NativeContextUnavailable(Fault::CapacityUnavailable))));
    }
    assert!(matches!(
        release_hold(Err(io::ErrorKind::NotFound.into())),
        Err(Error::NativeContextUnavailable(Fault::HistoryUnavailable))
    ));
    assert!(!release_hold(Ok(false)).unwrap());

    // A partial response journal must neither fall back to the legacy
    // height-only release nor pass the completed-snapshot check.
    let mut state = State::genesis();
    let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
    let claim = h(9);
    route.aux.insert((TABLE, key(RESPONSE, claim)), vec![]);
    state.kernel_route = Some(route);
    assert!(supplier_lock_open(&state, claim).unwrap());
    assert!(matches!(check_response_restore(&state), Err(Error::DeltaMismatch(_))));
    assert!(!supplier_lock_open(&state, h(10)).unwrap());
}

#[test]
fn missed_cut_fixes_the_whole_signed_schedule_and_preserves_existing_credit() {
    use court::settlement::{Asset, Plan, Source};
    let one = Source {
        id: h(100),
        owner: h(101),
        currency: h(102),
        asset: Asset::Assignment,
        opening: 1,
        recipient: h(103),
        refund: h(104),
        burn: h(105),
        cap: 2,
    };
    let two = Source { id: h(106), asset: Asset::Service, opening: 2, ..one };
    let funds = vec![one, two];
    let mut plan = Plan { variants: std::array::from_fn(|_| funds.clone()) };
    let mut row = initial();
    assert_eq!(liability::fixed(&row, &plan, &funds).unwrap(), None);
    let g = Some((h(21), h(22)));
    row.advance(at(21, 151), g, None, None, limits()).unwrap();
    row.advance(at(23, 200), g, Some(h(24)), None, limits()).unwrap();
    row.advance(at(25, 301), g, Some(h(24)), None, limits()).unwrap();
    let saved = borsh::to_vec(&row).unwrap();
    let mut replay: Selected = borsh::from_slice(&saved).unwrap();
    assert_eq!(liability::fixed(&replay, &plan, &funds).unwrap(), Some(funds.as_slice()));
    replay.missed = Some((at(25, 301), Failure::NotCertified));
    assert!(liability::fixed(&replay, &plan, &funds).is_err());
    plan.variants[Failure::CertifiedUnsettled as usize][1].refund = h(107);
    assert!(liability::fixed(&row, &plan, &funds).is_err());
    plan.variants[Failure::CertifiedUnsettled as usize].pop();
    assert!(liability::fixed(&row, &plan, &funds).is_err());
}

#[test]
fn protected_claim_cannot_open_or_recover_a_legacy_split_even_with_the_same_policy() {
    let row = initial();
    let policy = limits().parts;
    let mut state = State::genesis();
    let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
    let signed = super::super::public_key(super::super::SPLIT_FILING_CONTRACT, row.claim);
    assert!(check_split_projection(&route, row.claim, limits()).is_err());
    route.aux.insert((TABLE, signed), borsh::to_vec(&policy).unwrap());
    check_split_projection(&route, row.claim, limits()).unwrap();
    let mut repriced = limits();
    repriced.parts.min_fee_per_part += 1;
    assert!(check_split_projection(&route, row.claim, repriced).is_err());
    state.kernel_route = Some(route);
    assert!(state.qf1_split_room(row.claim, policy));
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(CLAIM, row.claim)), borsh::to_vec(&row).unwrap());
    assert!(!state.qf1_split_room(row.claim, policy));
    assert!(state.qf1_split_usage(row.claim).is_err());
    assert!(state.qf1_split_next(row.claim, h(42)).is_err());
    let r = state.kernel_route.as_mut().unwrap();
    assert!(!super::super::split_cases::retained(r, row.claim));
    for tag in [b"G14SCAS1", b"G14SPCE1", b"G14SCNT2"] {
        let legacy = (TABLE, super::super::public_key(tag, row.claim));
        r.aux.insert(legacy.clone(), vec![]);
        assert!(super::super::split_cases::retained(r, row.claim));
        assert!(check_split_projection(r, row.claim, limits()).is_err());
        assert!(super::super::split_cases::validate_snapshot(r).is_err());
        r.aux.remove(&legacy);
    }
}

#[test]
fn fixed_material_cost_preserves_cut_identity_and_pending_debt_on_equal_clock_replay() {
    use crate::palw_state_v2::PalwBondKeyV2;
    use crate::tx::TransactionOutpoint;
    let mut row = initial();
    let l = limits();
    let cut = at(13, l.publication_ms + 1);
    let answer = at(14, cut.ms);
    row.advance(cut, None, None, None, l).unwrap();
    let mut account = court::MaterialAccount::default();
    let main = court::MaterialCharge {
        block: cut.block,
        daa: cut.daa,
        ms: cut.ms,
        response: false,
        reference: false,
        input: TransactionOutpoint::new(h(8), 0),
        payer: h(9),
        amount: 7,
    };
    account.charges.insert(h(10), main);
    account.charges.insert(
        h(11),
        court::MaterialCharge { block: answer.block, response: true, input: TransactionOutpoint::new(h(15), 0), amount: 5, ..main },
    );
    account.duties.insert(
        h(20),
        court::MaterialDuty {
            deadline_exclusive_daa: 8,
            offence: h(21),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(22), 0)),
            lot: 3,
            requested: cut,
            reply: Some(answer),
            inconclusive: None,
        },
    );
    let one = liability::reconstruct(&row, l, Some(answer), &account).unwrap().unwrap();
    assert_eq!((one.native_fees_at_cut, one.native_fees_after_cut, one.pending_at_cut), (7, 5, 1));
    assert_eq!(one.terminal, Failure::NotCertified);
    let lock = at(24, l.lock_ms);
    assert!(liability::reconstruct(&row, l, Some(lock), &account).is_err());
    row.advance(lock, None, None, None, l).unwrap();
    let restored = liability::reconstruct(&row, l, Some(lock), &account).unwrap().unwrap();
    assert_eq!(restored, court::FailureRecord { lock: Some(lock), ..one });
    liability::check_prior_cut(&restored, cut, l.publication_ms, None, l).unwrap();
    liability::check_prior_cut(&restored, lock, cut.ms, Some(one.terminal), l).unwrap();
    assert!(liability::check_prior_cut(&restored, lock, l.publication_ms, None, l).is_err());
    assert!(liability::check_prior_cut(&restored, lock, cut.ms, Some(Failure::CertifiedUnsettled), l).is_err());
    assert!(liability::check_prior_cut(&restored, at(25, l.lock_ms), cut.ms, Some(one.terminal), l).is_err());
    account.charges.get_mut(&h(11)).unwrap().ms += 1;
    account.charges.get_mut(&h(11)).unwrap().block = cut.block;
    assert!(liability::reconstruct(&row, l, Some(lock), &account).is_err());
}

#[test]
fn jumping_both_deadlines_requires_one_identical_original_block_for_the_two_cuts() {
    let mut row = initial();
    let l = limits();
    let both = at(19, l.lock_ms + 1);
    row.advance(both, None, None, None, l).unwrap();
    let account = court::MaterialAccount::default();
    assert_eq!(liability::reconstruct(&row, l, Some(both), &account).unwrap().unwrap().lock, Some(both));
    row.locked = Some(at(20, both.ms));
    assert!(liability::reconstruct(&row, l, None, &account).is_err());
}

#[test]
fn only_the_real_cursor_pair_can_cross_the_first_publication_and_lock_boundaries() {
    let l = limits();
    let previous = at(80, l.publication_ms);
    let next = at(81, l.publication_ms + 1);
    let point = |p: Observed| Point { block: p.block, daa_score: p.daa, blue_score: 1, subsidy: 0 };
    let cursor = |p: Observed| borsh::to_vec(&(2u8, p.block, 0u64, p.ms, false)).unwrap();
    let pair = |before, after| {
        vec![
            Entry::LastPoint { old: Some(point(previous)), new: Some(point(next)) },
            Entry::KernelRouteRow {
                table: TABLE,
                key: crate::palw_state_v2::exec_carrier::CURSOR.to_vec(),
                old: Some(cursor(before)),
                new: Some(cursor(after)),
            },
        ]
    };
    let journal = pair(previous, next);
    let raw = borsh::to_vec(&journal).unwrap();
    let mut restored: Vec<Entry> = borsh::from_slice(&raw).unwrap();
    assert_eq!(clocks::previous(&restored, &point(next), next).unwrap(), previous);
    let check = |prior, terminal| clocks::verify_failure_edge(&restored, &point(next), next, prior, terminal);
    check(previous.ms, next.ms).unwrap();
    assert!(check(previous.ms - 1, next.ms).is_err());
    assert!(check(previous.ms, next.ms + 1).is_err());
    assert!(clocks::previous(&restored[..1], &point(next), next).is_err());
    assert!(clocks::previous(&pair(at(79, previous.ms), next), &point(next), next).is_err());
    assert!(clocks::previous(&pair(previous, at(82, next.ms)), &point(next), next).is_err());
    assert!(clocks::previous(&pair(at(80, next.ms + 1), next), &point(next), next).is_err());
    restored.push(journal[1].clone());
    assert!(clocks::previous(&restored, &point(next), next).is_err());

    let mut row = initial();
    row.checked_through(previous, l).unwrap();
    assert!(row.checked_through(next, l).is_err());
    row.advance(next, None, None, None, l).unwrap();
    row.checked_through(at(82, next.ms), l).unwrap();
    assert_eq!(row.missed, Some((next, Failure::NotCertified)));
    assert!(row.checked_through(previous, l).is_err());
    row.checked_through(at(89, l.lock_ms - 1), l).unwrap();
    let lock = at(90, l.lock_ms);
    assert!(row.checked_through(lock, l).is_err());
    row.advance(lock, None, None, None, l).unwrap();
    row.checked_through(lock, l).unwrap();
    row.locked = Some(at(81, l.lock_ms));
    assert!(row.checked_through(lock, l).is_err());
}

#[test]
fn publication_origin_prevents_a_false_miss_but_never_clears_an_older_failure() {
    let l = limits();
    let mut certified = initial();
    let g = Some((h(6), h(7)));
    certified.advance(at(6, 200), g, None, None, l).unwrap();
    certified.advance(at(8, 300), g, Some(h(9)), None, l).unwrap();
    let mut missed = certified;
    let now = at(10, 301);
    missed.advance(now, g, Some(h(9)), None, l).unwrap();
    assert_eq!(missed.missed, Some((now, Failure::CertifiedUnsettled)));
    let mut published = missed;
    published.keep_publication(Some(certified), true).unwrap();
    published.checked_publication(now, l, true).unwrap();
    assert!(published.checked_through(now, l).is_err());
    let restored = borsh::from_slice::<Selected>(&borsh::to_vec(&published).unwrap()).unwrap();
    assert_eq!(restored, certified);
    let lock = at(11, l.lock_ms);
    published.advance(lock, g, Some(h(9)), None, l).unwrap();
    published.keep_publication(Some(restored), true).unwrap();
    published.checked_publication(lock, l, true).unwrap();
    assert!(published.keep_publication(Some(missed), true).is_err());
    assert!(initial().keep_publication(None, true).is_err());
}

#[test]
fn published_lock_closes_only_unresolved_claims_and_never_reclassifies_a_miss() {
    use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    let l = limits();
    let mut row = initial();
    let lock = at(26, l.lock_ms);
    row.locked = Some(lock);
    row.certificate = Some((at(8, 210), h(9)));
    let mut account = court::MaterialAccount::default();
    assert_eq!(liability::lock_failure(&row, &account, true, 0).unwrap(), None);
    let only_case = liability::lock_failure(&row, &account, true, 1).unwrap().unwrap();
    assert_eq!((only_case.terminal, only_case.fixed), (Failure::Inconclusive, lock));
    liability::check_prior_cut(&only_case, lock, l.lock_ms - 1, None, l).unwrap();
    assert!(liability::check_prior_cut(&only_case, lock, l.lock_ms, None, l).is_err());
    account.duties.insert(
        h(20),
        court::MaterialDuty {
            deadline_exclusive_daa: 8,
            offence: h(21),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(22), 0)),
            lot: 3,
            requested: at(23, 270),
            reply: None,
            inconclusive: Some(lock),
        },
    );
    let both = liability::lock_failure(&row, &account, true, 1).unwrap().unwrap();
    assert_eq!((both.pending_at_cut, both.inconclusive_at_lock), (2, 2));
    account.duties.get_mut(&h(20)).unwrap().inconclusive = Some(at(27, l.lock_ms));
    assert!(liability::lock_failure(&row, &account, true, 0).is_err());
    account.duties.get_mut(&h(20)).unwrap().inconclusive = Some(lock);
    let miss = at(24, l.publication_ms + 1);
    row.missed = Some((miss, Failure::CertifiedUnsettled));
    account.failure = liability::reconstruct(&row, l, Some(lock), &account).unwrap();
    let prior = liability::lock_failure(&row, &account, false, 1).unwrap().unwrap();
    assert_eq!((prior.terminal, prior.fixed, prior.inconclusive_at_lock), (Failure::CertifiedUnsettled, miss, 2));
    row.missed = Some((lock, Failure::CertifiedUnsettled));
    account.failure = liability::reconstruct(&row, l, Some(lock), &account).unwrap();
    assert!(liability::lock_failure(&row, &account, false, 1).is_err());
    account.failure.as_mut().unwrap().pending_at_cut += 1;
    assert_eq!(liability::lock_failure(&row, &account, false, 1).unwrap().unwrap().inconclusive_at_lock, 2);
    account.failure.as_mut().unwrap().native_fees_after_cut = 1;
    assert!(liability::lock_failure(&row, &account, false, 1).is_err());
    assert!(liability::lock_failure(&row, &account, true, 1).is_err());
}

#[test]
fn dedicated_service_cannot_appear_again_as_general_refund_or_payment() {
    use court::settlement::Prior;
    let check = |opening, burned, held, credits: &[u64], paid, prior| {
        let at = court::Position { block: h(1), ms: 100, group: 0, order: 1 };
        let balance = docket::ServiceBalance {
            opening,
            occupation_burn: burned,
            delivery: credits.iter().map(|&amount| (at, h(2), amount)).collect(),
            storage: BTreeMap::from([(h(3), held)]),
            refund: Some((h(4), 0)),
            ..Default::default()
        };
        balance.check_prior(paid, prior)
    };
    let prior = Prior { burned: 3, credited: 19, ..Prior::default() };
    check(22, 3, 0, &[4, 5, 10], 0, prior).unwrap();
    let drained = Prior { paid: 4, credited: 15, other_obligations: 5, ..prior };
    check(27, 3, 5, &[4, 5, 10], 4, drained).unwrap();
    assert!(check(27, 3, 5, &[4, 5, 10], 0, drained).is_err());
    assert!(check(27, 3, 4, &[4, 5, 10], 4, drained).is_err());
    for wrong in [
        Prior::default(),
        Prior { credited: 18, ..prior },
        Prior { paid: 1, credited: 18, ..prior },
        Prior { service_owed: 2, ..prior },
        Prior { burned: 4, credited: 18, ..prior },
    ] {
        assert!(check(22, 3, 0, &[4, 5, 10], 0, wrong).is_err());
    }
    assert!(check(22, 3, 0, &[4, 5], 0, prior).is_err());
    assert!(check(22, 3, 0, &[4, u64::MAX, 16], 0, prior).is_err());
}

#[test]
fn custody_and_archive_wait_for_each_inclusive_obligation_without_reopening_notice() {
    let original = limits();
    let later = original.protected_until_ms + 5;
    let last = court::Booking { id: h(55), start: original.exec_ms, end: later + 3, remaining: [1; 9] };
    for l in [
        court::Limits { lease_until_ms: later, ..original },
        court::Limits { retained_until_ms: later, ..original },
    ] {
        l.check().unwrap();
        assert_eq!(l.custody_until_ms(), later);
        assert!(!l.within_outer_bound(later, true).unwrap());
        assert!(!l.past_reservations(later, &[]));
        assert!(l.past_reservations(later + 1, &[]));
        assert!(!l.past_reservations(last.end, std::slice::from_ref(&last)));
        assert!(l.past_reservations(last.end + 1, std::slice::from_ref(&last)));
    }
    let permanent = court::Limits { retained_until_ms: u64::MAX, ..original };
    assert!(!permanent.past_reservations(u64::MAX, &[]));
}
