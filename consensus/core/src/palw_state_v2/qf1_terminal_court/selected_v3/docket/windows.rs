//! The common material and direct lanes have no split-case selector.
//! Reject events outside *all* applicable published windows. This is an
//! upper bound, not evidence of an opening, a filing or an offence.
use super::*;
use court::Window;

mod timeline;

struct Windows {
    g14: Window,
    economic: Option<Window>,
    pending_filings: u64,
    locked_filings: u64,
}

impl Windows {
    fn read(
        route: &Route,
        claim: Hash64,
        limits: court::Limits,
        material: Option<(&Selected, &court::MaterialAccount)>,
    ) -> io::Result<Option<Self>> {
        let Some(j) = read_book(route, claim)? else { return Ok(None) };
        let t = &j.book.times;
        if t.claim != claim || t.limits != limits {
            return Err(invalid());
        }
        let mut pending_filings = 0;
        let mut locked_filings = 0;
        if let Some((row, account)) = material {
            selected::check_dispositions(&j.book, row)?;
            timeline::check(row, &j, account)?;
            if let Some((cut, reason)) = row.missed {
                if t.failure != Some(reason) {
                    return Err(invalid());
                }
                pending_filings = j.book.pending_at_publication_miss(cut.block, cut.ms)?;
            }
            if row.locked.is_some() {
                locked_filings = liability::locked_cases(row, &j.book)?;
            }
            let mut spent = supply::Spent::default();
            spent.append(account)?;
            spent.check(&j.accepted)?;
        }
        // The journal owner checks the accepted carriers and signatures.
        // Recompute both windows here without recharging a signature per duty.
        t.check_receipts(Some(j.g14), j.economic, t.failure == Some(Failure::Inconclusive))?;
        Ok(Some(Self { g14: t.g14.ok_or_else(invalid)?, economic: t.economic, pending_filings, locked_filings }))
    }

    fn applicable(&self, ms: u64) -> Option<Window> {
        // A later publication does not move an earlier request. Equal
        // clocks alone cannot prove which selected block came first; keep
        // the conservative upper bound in the absence of a role selector.
        self.economic.filter(|w| w.origin.ms <= ms).or_else(|| (self.g14.origin.ms <= ms).then_some(self.g14))
    }

    fn check(&self, ms: u64, first: bool) -> io::Result<()> {
        if self.applicable(ms).is_some_and(|w| ms > if first { w.notice_end } else { w.resolve_end }) {
            return Err(invalid());
        }
        Ok(())
    }

    fn duty(&self, requested: u64, reply: Option<u64>) -> io::Result<()> {
        self.check(requested, true)?;
        if let Some(ms) = reply {
            self.check(ms, false)?;
            if ms < requested || self.applicable(requested).is_some_and(|w| ms > w.resolve_end) {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

pub(in super::super) fn check_update(route: &Route, claim: Hash64, limits: court::Limits, ms: u64, first: bool) -> io::Result<()> {
    if let Some(windows) = Windows::read(route, claim, limits, None)? {
        windows.check(ms, first)?;
    }
    Ok(())
}

/// Called after the docket and supplier folds, on selected replay and on
/// cold restore. No local observation can create a publication or replace
/// the independent original DAA, lock and absolute outer-bound checks.
pub(in super::super) fn check_observations(
    route: &Route,
    row: &Selected,
    limits: court::Limits,
    account: &court::MaterialAccount,
) -> io::Result<(bool, u64, u64)> {
    let Some(windows) = Windows::read(route, row.claim, limits, Some((row, account)))? else { return Ok((false, 0, 0)) };
    if let Some((at, _)) = row.adverse {
        windows.check(at.ms, false)?;
    }
    for duty in account.duties.values() {
        windows.duty(duty.requested.ms, duty.reply.map(|at| at.ms))?;
    }
    Ok((windows.economic.is_some(), windows.pending_filings, windows.locked_filings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    // Only the clock projection is exercised here. The full journal
    // owner independently authenticates provider signatures and inputs.
    pub(super) fn journal() -> Journal {
        let (mut book, _) = upload::test_filing_prefix();
        book.entries.clear();
        book.slots.clear();
        book.spent.clear();
        book.times.clock = book.times.economic.unwrap().origin.ms;
        let t = &book.times;
        let accepted = t.g14.unwrap().origin;
        let g14 = Publication {
            claim: t.claim,
            original: t.original,
            certificate: Hash64::default(),
            manifest: t.manifest,
            lease: t.lease,
            supply_start: accepted,
            accepted,
        };
        let lease = Lease {
            manifest: t.manifest,
            until_ms: t.limits.lease_until_ms,
            retained_until_ms: t.limits.retained_until_ms,
            currency: t.claim,
            burn: t.claim,
            providers: vec![],
            quotes: vec![],
        };
        let economic = Some(Publication { certificate: t.certified.unwrap().0, accepted: t.economic.unwrap().origin, ..g14 });
        Journal { lease, g14, economic, book, accepted: vec![], balances: BTreeMap::new() }
    }

    #[test]
    fn selected_windows_replay_from_actual_publications_and_rewind_on_detach() {
        let h = Hash64::from_u64_word;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let mut j = journal();
        let limits = j.book.times.limits;
        let claim = j.book.times.claim;
        let g14 = j.book.times.g14.unwrap();
        let economic = j.book.times.economic.unwrap();
        let restore = |route: &mut Route, journal: &Journal| {
            route.aux.insert((TABLE, key(DOCKET, claim)), borsh::to_vec(&borsh::to_vec(journal).unwrap()).unwrap());
        };
        restore(&mut route, &j);
        for (first, end) in [(true, economic.notice_end), (false, economic.resolve_end)] {
            assert!(limits.within_outer_bound(end + 1, first).unwrap());
            check_update(&route, claim, limits, end, first).unwrap();
            assert!(check_update(&route, claim, limits, end + 1, first).is_err());
        }
        j.book.times.economic.as_mut().unwrap().resolve_end += 1;
        restore(&mut route, &j);
        assert!(check_update(&route, claim, limits, economic.resolve_end, false).is_err());
        j.book.times.economic = None;
        j.book.times.clock = j.book.times.certified.unwrap().1.ms;
        j.economic = None;
        restore(&mut route, &j);
        check_update(&route, claim, limits, g14.notice_end, true).unwrap();
        assert!(check_update(&route, claim, limits, g14.notice_end + 1, true).is_err());
        restore(&mut route, &journal());
        check_update(&route, claim, limits, g14.notice_end + 1, true).unwrap();
    }

    #[test]
    fn a_second_publication_does_not_reopen_earlier_supplier_response_time() {
        let t = journal().book.times;
        let g14 = t.g14.unwrap();
        let economic = t.economic.unwrap();
        let w = Windows { g14, economic: Some(economic), pending_filings: 0, locked_filings: 0 };
        let request = economic.origin.ms - 1;
        assert!(request > g14.origin.ms && g14.resolve_end < economic.resolve_end);
        w.duty(request, Some(g14.resolve_end)).unwrap();
        assert!(w.duty(request, Some(g14.resolve_end + 1)).is_err());
        w.duty(economic.origin.ms + 1, Some(economic.resolve_end)).unwrap();
        assert!(w.duty(economic.origin.ms + 1, Some(economic.resolve_end + 1)).is_err());
        assert!(w.duty(economic.notice_end + 1, None).is_err());
        w.duty(g14.origin.ms - 1, None).unwrap();
    }
}
