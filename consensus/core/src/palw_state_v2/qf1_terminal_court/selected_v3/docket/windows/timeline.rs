//! A block with only a material request or reply need not have an upload
//! carrier. Its selected clock still proves that a deadline was crossed.
//! This is a consistency check only. No missing observation establishes
//! obstruction, performance, default or a new payee.
use super::*;

// The first blocks at or beyond two due times must coincide if either
// block crossed both boundaries. Ordinary events at the same millisecond
// have no such first-block semantics.
fn compatible(due: u64, release: Position, also_due: bool, first: Observed) -> bool {
    !also_due || first.ms < due || (release.block, release.ms) == (first.block, first.ms)
}

pub(super) fn check(row: &Selected, journal: &Journal, account: &court::MaterialAccount) -> io::Result<()> {
    let book = &journal.book;
    let limits = book.times.limits;
    let points = [
        Some(row.original),
        row.g14.map(|p| p.0),
        row.certificate.map(|p| p.0),
        row.adverse.map(|p| p.0),
        row.missed.map(|p| p.0),
        row.locked,
    ];
    // A grouped request can cover many coordinates. Use its actual native
    // debit once; a second, reference debit must agree on the same clock.
    let count = account.charges.len().checked_add(points.len()).ok_or_else(invalid)?;
    let bytes = count.checked_mul(std::mem::size_of::<Observed>()).ok_or_else(invalid)?;
    let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(u64::try_from(bytes).map_err(|_| invalid())?)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
    let mut events = Vec::new();
    events.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
    events.extend(points.into_iter().flatten());
    events.extend(account.charges.values().map(|p| Observed { block: p.block, daa: p.daa, ms: p.ms }));
    if let Some(owner) = lease.as_ref() {
        owner.materialized_v1();
    }
    events.sort_unstable_by_key(|p| p.block);
    events.dedup();
    if events.windows(2).any(|w| w[0].block == w[1].block) {
        return Err(invalid());
    }
    let skipped = |ms: u64| {
        row.missed.is_some_and(|(at, _)| ms > limits.publication_ms && ms < at.ms)
            || row.locked.is_some_and(|at| ms >= limits.lock_ms && ms < at.ms)
    };
    let check_clock = |p: Position| -> io::Result<()> {
        if events.binary_search_by_key(&p.block, |e| e.block).is_ok_and(|i| events[i].ms != p.ms) || skipped(p.ms) {
            return Err(invalid());
        }
        Ok(())
    };
    for event in &journal.accepted {
        check_clock(event.at)?;
    }
    for release in book.releases.values() {
        check_clock(release.accepted)?;
    }
    events.sort_unstable_by_key(|p| (p.ms, p.daa));
    if events.windows(2).any(|w| w[0].daa > w[1].daa) || events.iter().any(|e| skipped(e.ms)) {
        return Err(invalid());
    }
    for (id, r) in &book.releases {
        if r.status != Status::Abandoned {
            continue;
        }
        let due = book.entries.get(id).and_then(|e| e.next_end.checked_add(1)).ok_or_else(invalid)?;
        let first = events.partition_point(|p| p.ms < due);
        if events.get(first).is_some_and(|p| p.ms < r.accepted.ms)
            || row.locked.is_some_and(|at| !compatible(due, r.accepted, r.accepted.ms >= limits.lock_ms, at))
            || row.missed.is_some_and(|(at, _)| !compatible(due, r.accepted, r.accepted.ms > limits.publication_ms, at))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn abandoned(delay: u64) -> (Selected, Journal, u64) {
        let mut journal = super::super::tests::journal();
        let (mut book, part) = upload::test_filing_prefix();
        let end = book.entries[&part.case].next_end;
        let at = Position { block: h(100), ms: end.checked_add(delay).unwrap(), group: u32::MAX, order: u32::MAX };
        book.sweep(at, &[(part.case, BTreeSet::new())].into()).unwrap();
        assert_eq!(book.releases[&part.case].status, Status::Abandoned);
        let row = Selected {
            claim: book.times.claim,
            original: Observed { block: book.times.original, daa: 1, ms: book.times.limits.exec_ms },
            work: h(42),
            reservation: h(43),
            g14: None,
            certificate: None,
            adverse: None,
            locked: None,
            missed: None,
        };
        journal.book = book;
        (row, journal, end)
    }

    fn charge(n: u64, ms: u64, response: bool) -> court::MaterialCharge {
        court::MaterialCharge {
            block: h(n),
            daa: 6,
            ms,
            payer: h(66),
            amount: 13,
            input: TransactionOutpoint::new(h(67), 0),
            reference: false,
            response,
        }
    }

    #[test]
    fn quiet_published_lock_carries_a_material_only_failure_and_preserves_the_paid_request() {
        use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_state_v2::PalwBondKeyV2};
        let (mut row, _, _) = abandoned(1);
        let j = super::super::tests::journal();
        let limits = j.book.times.limits;
        let lock = Observed { block: h(94), daa: 10, ms: limits.lock_ms };
        row.g14 = Some((Observed { block: h(9), daa: 2, ms: 1200 }, h(8)));
        row.certificate = Some((Observed { block: h(15), daa: 4, ms: 1400 }, h(24)));
        row.locked = Some(lock);
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, key(DOCKET, row.claim)), borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap());
        let mut account = court::MaterialAccount::default();
        let paid = charge(60, 1700, false);
        account.charges.insert(h(52), paid);
        account.duties.insert(
            h(61),
            court::MaterialDuty {
                offence: h(62),
                bond: PalwBondKeyV2(TransactionOutpoint::new(h(63), 0)),
                lot: 1,
                requested: Observed { block: paid.block, daa: paid.daa, ms: paid.ms },
                deadline_exclusive_daa: 9,
                reply: None,
                inconclusive: Some(lock),
            },
        );
        for tip in [Some(lock), None, Some(Observed { block: h(95), daa: 11, ..lock })] {
            liability::current(&route, &row, limits, tip, &mut account).unwrap();
            let failure = account.failure.unwrap();
            assert_eq!((failure.fixed, failure.terminal), (lock, Failure::Inconclusive));
            assert_eq!((failure.pending_at_cut, failure.inconclusive_at_lock), (1, 1));
            assert_eq!((failure.native_fees_at_cut, failure.native_fees_after_cut), (paid.amount, 0));
        }
        let duty = account.duties.get_mut(&h(61)).unwrap();
        duty.inconclusive = None;
        assert!(liability::current(&route, &row, limits, Some(lock), &mut account).is_err());
        account.duties.get_mut(&h(61)).unwrap().reply = Some(Observed { block: h(70), daa: 7, ms: 1800 });
        liability::current(&route, &row, limits, Some(lock), &mut account).unwrap();
        assert!(account.failure.is_none());
    }

    #[test]
    fn selected_miss_recounts_g14_filings_at_the_first_block_even_after_release_and_undo() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let (mut row, _, _) = abandoned(1);
        let cut = Observed { block: h(93), daa: 8, ms: 2001 };
        row.g14 = Some((Observed { block: h(9), daa: 2, ms: 1200 }, h(8)));
        row.certificate = Some((Observed { block: h(15), daa: 4, ms: 1400 }, h(24)));
        row.missed = Some((cut, Failure::CertifiedUnsettled));
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        for (block, ms, expected) in [(91, 2000, 1), (93, 2001, 1), (94, 2001, 0), (95, 2002, 0)] {
            let mut journal = super::super::tests::journal();
            let origin = Position { block: h(block), ms, group: 0, order: 1 };
            let (mut book, last) = upload::test_filing_at(Some(origin));
            let at = Position { block: cut.block, ms: cut.ms, group: u32::MAX, order: u32::MAX };
            if ms <= 2001 {
                book.sweep(at, &BTreeMap::new()).unwrap();
            }
            journal.economic = None;
            journal.book = book;
            let prefix = journal.clone();
            let end = Position { block: h(100), ms: last.accepted.ms + 1, ..at };
            journal.book.sweep(end, &[(last.case, BTreeSet::new())].into()).unwrap();
            assert_eq!(journal.book.pending_at_publication_miss(end.block, end.ms).is_ok(), ms == 2000);
            for j in [&prefix, &journal, &prefix] {
                let bytes = borsh::to_vec(&borsh::to_vec(j).unwrap()).unwrap();
                route.aux.insert((TABLE, key(DOCKET, row.claim)), bytes);
                let mut account = court::MaterialAccount::default();
                liability::current(&route, &row, j.book.times.limits, None, &mut account).unwrap();
                let failure = account.failure.unwrap();
                assert_eq!(failure.pending_at_cut, expected);
                assert_eq!(j.book.booked_at_failure(failure).unwrap().len() as u64, expected);
                let mut missing = j.book.clone();
                missing.spent.clear();
                assert!(missing.booked_at_failure(failure).is_err());
            }
            journal.book.releases.clear();
            assert!(journal.book.pending_at_publication_miss(cut.block, cut.ms).is_err());
        }
    }

    #[test]
    fn sparse_carriers_do_not_hide_a_material_only_update_before_abandonment() {
        let (row, journal, end) = abandoned(4);
        let mut account = court::MaterialAccount::default();
        for response in [false, true] {
            for (block, ms, valid) in [
                (81, end, true),
                (81, end + 1, false),
                (81, end + 4, true),
                (81, end + 5, true),
                (100, end + 4, true),
                (100, end + 5, false),
            ] {
                account.charges.insert(h(40), charge(block, ms, response));
                assert_eq!(check(&row, &journal, &account).is_ok(), valid);
            }
        }
        account.charges.clear();
        check(&row, &journal, &account).unwrap();
    }

    #[test]
    fn a_jump_across_both_boundaries_has_one_selected_sweep_even_at_tied_clocks() {
        let (mut row, mut journal, _) = abandoned(1);
        let lock = journal.book.times.limits.lock_ms;
        let (mut b, part) = upload::test_filing_prefix();
        let at = Position { block: h(12), ms: lock, group: u32::MAX, order: u32::MAX };
        b.sweep(at, &[(part.case, BTreeSet::new())].into()).unwrap();
        journal.book = b;
        let account = court::MaterialAccount::default();
        row.locked = Some(Observed { block: h(12), daa: 7, ms: lock });
        check(&row, &journal, &account).unwrap();
        row.locked.as_mut().unwrap().block = h(13);
        assert!(check(&row, &journal, &account).is_err());
    }

    #[test]
    fn restored_windows_recheck_the_native_source_of_a_hold_and_the_first_known_cut() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let (row, mut journal, end) = abandoned(4);
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let mut account = court::MaterialAccount::default();
        let mut restore = |j: &Journal, account: &court::MaterialAccount| {
            let bytes = borsh::to_vec(&borsh::to_vec(j).unwrap()).unwrap();
            route.aux.insert((TABLE, key(DOCKET, row.claim)), bytes);
            check_observations(&route, &row, j.book.times.limits, account)
        };
        assert_eq!(restore(&journal, &account).unwrap(), (true, 0, 0));
        account.charges.insert(h(91), charge(78, end + 1, true));
        assert!(restore(&journal, &account).is_err());
        let (mut b, p) = upload::test_filing_prefix();
        b.record_supply_failure(p.case, p.accepted, h(87)).unwrap();
        journal.book = b;
        account.charges.clear();
        assert!(restore(&journal, &account).is_err());
        journal.book = upload::test_filing_prefix().0;
        assert_eq!(restore(&journal, &account).unwrap(), (true, 0, 0));
    }

    #[test]
    fn shared_reference_must_have_the_same_material_clock_and_daa() {
        let (row, journal, end) = abandoned(1);
        let mut account = court::MaterialAccount::default();
        let main = charge(89, end, false);
        account.charges.insert(h(40), main);
        let mut reference = court::MaterialCharge { reference: true, input: TransactionOutpoint::new(h(68), 0), ..main };
        account.charges.insert(h(41), reference);
        check(&row, &journal, &account).unwrap();
        reference.daa += 1;
        account.charges.insert(h(41), reference);
        assert!(check(&row, &journal, &account).is_err());
        reference.daa = main.daa;
        reference.ms += 1;
        account.charges.insert(h(41), reference);
        assert!(check(&row, &journal, &account).is_err());
    }
}
