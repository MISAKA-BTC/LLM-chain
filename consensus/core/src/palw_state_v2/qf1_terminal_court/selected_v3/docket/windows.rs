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
            check_tied_requests(row, &j, account)?;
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

// Economic Publish follows the end-of-block certificate. Even on a
// clock plateau, a request at or before that certificate still uses the
// original G14 window. The signed journal also orders carrier blocks
// that have no distinct DAA or clock. Preserve the existing outer bound
// when neither fact orders the two observations.
fn check_tied_requests(row: &Selected, j: &Journal, account: &court::MaterialAccount) -> io::Result<()> {
    let (Some(g14), Some(economic)) = (j.book.times.g14, j.book.times.economic) else { return Ok(()) };
    if economic.resolve_end <= g14.resolve_end {
        return Ok(());
    }
    // A request itself has a notice cutoff, even before a supplier
    // answers. A later publication cannot admit an expired opening.
    let late = || {
        account.duties.values().filter_map(move |d| {
            (d.requested.ms == economic.origin.ms
                && (d.requested.ms > g14.notice_end || d.reply.is_some_and(|p| p.ms > g14.resolve_end)))
            .then_some(d.requested)
        })
    };
    let requests = late().count();
    if requests == 0 {
        return Ok(());
    }
    // A contributor can be off the selected path. Only an observation
    // on the accepting block itself supplies the publication's DAA.
    let publication = economic.origin;
    let accepting_daa = row
        .adverse
        .filter(|(at, _)| at.block == publication.block)
        .map(|(at, _)| at.daa)
        .or_else(|| account.charges.values().find(|fee| fee.block == publication.block).map(|fee| fee.daa));
    let before = |at: Observed| {
        row.certificate.is_some_and(|(cert, _)| at.block == cert.block || at.daa < cert.daa)
            || accepting_daa.is_some_and(|daa| at.daa < daa)
    };
    // One paid block opens all coordinates of the same request. A reply
    // on another coordinate must strictly follow that block. Include its
    // position only if it can order this tie, never an unrelated reply.
    let answers = || {
        account.duties.values().filter_map(move |d| {
            let reply = d.reply?;
            (d.requested.ms == publication.ms && reply.ms == publication.ms).then_some((d.requested.block, reply))
        })
    };
    let count = requests.checked_add(answers().count()).ok_or_else(invalid)?;
    let bytes = count.checked_mul(std::mem::size_of::<Hash64>()).ok_or_else(invalid)?;
    let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(u64::try_from(bytes).map_err(|_| invalid())?)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
    let mut blocks = Vec::new();
    blocks.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
    for request in late() {
        if before(request) {
            return Err(invalid());
        }
        blocks.push(request.block);
    }
    blocks.sort_unstable();
    blocks.dedup();
    let distinct = blocks.len();
    for (request, reply) in answers() {
        if blocks[..distinct].binary_search(&request).is_err() {
            continue;
        }
        if reply.block == publication.block || before(reply) {
            return Err(invalid());
        }
        blocks.push(reply.block);
    }
    if let Some(owner) = lease.as_ref() {
        owner.materialized_v1();
    }
    if blocks.len() > distinct {
        blocks.sort_unstable();
    }
    check_prior_carriers(&blocks, publication, j.accepted.iter().map(|event| (event.at, event.source_block)))
}

fn check_prior_carriers(
    late: &[Hash64],
    publication: Position,
    positions: impl Iterator<Item = (Position, Hash64)>,
) -> io::Result<()> {
    // Contributors are strict ancestors of the accepting block. Only
    // an exact match with a selected material block establishes order.
    // Inspect all groups accepted at Publish, but no later mergeset.
    let mut reached = false;
    for (at, source) in positions {
        if reached && at.block != publication.block {
            break;
        }
        reached = at.block == publication.block;
        if at.ms == publication.ms
            && (!reached && late.binary_search(&at.block).is_ok()
                || source != publication.block && late.binary_search(&source).is_ok())
        {
            return Err(invalid());
        }
    }
    Ok(())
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
    fn supplier_request_tied_to_c1_keeps_its_first_deadline_on_replay() {
        use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let mut j = journal();
        let times = &mut j.book.times;
        let g14 = times.g14.unwrap();
        let economic = times.economic.unwrap();
        let (id, at) = times.certified.as_mut().unwrap();
        at.ms = economic.origin.ms;
        at.group = u32::MAX;
        at.order = u32::MAX;
        let cert = Observed { block: at.block, daa: 5, ms: at.ms };
        let row = Selected {
            claim: times.claim,
            original: Observed { block: times.original, daa: 1, ms: times.limits.exec_ms },
            work: h(42),
            reservation: h(43),
            g14: Some((Observed { block: g14.origin.block, daa: 2, ms: g14.origin.ms }, h(8))),
            certificate: Some((cert, *id)),
            adverse: None,
            locked: None,
            missed: None,
        };
        let check = |request, ms| {
            let mut account = court::MaterialAccount::default();
            account.duties.insert(
                h(50),
                court::MaterialDuty {
                    offence: h(51),
                    bond: PalwBondKeyV2(TransactionOutpoint::new(h(52), 0)),
                    lot: 1,
                    requested: request,
                    deadline_exclusive_daa: 9,
                    reply: Some(Observed { block: h(53), daa: 8, ms }),
                    inconclusive: None,
                },
            );
            let answer = account.duties[&h(50)].reply.unwrap();
            for (tx, at, response) in [(h(60), request, false), (h(61), answer, true)] {
                account.charges.insert(
                    tx,
                    court::MaterialCharge {
                        block: at.block,
                        daa: at.daa,
                        ms: at.ms,
                        response,
                        reference: false,
                        input: TransactionOutpoint::new(h(62), u32::from(response)),
                        payer: h(63),
                        amount: 5,
                    },
                );
            }
            assert_eq!(account.paid().unwrap(), 10);
            let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
            route.aux.insert((TABLE, key(DOCKET, row.claim)), borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap());
            check_observations(&route, &row, j.book.times.limits, &account)
        };
        check(cert, g14.resolve_end).unwrap();
        assert!(check(cert, g14.resolve_end + 1).is_err());
        let earlier = Observed { block: h(54), daa: 4, ..cert };
        assert!(check(earlier, g14.resolve_end + 1).is_err());
        let later = Observed { block: h(55), daa: 6, ..cert };
        check(later, economic.resolve_end).unwrap();
        assert!(check(later, economic.resolve_end + 1).is_err());
    }

    #[test]
    fn only_selected_contributors_through_publication_order_tied_material_blocks() {
        let h = Hash64::from_u64_word;
        let publish = journal().book.times.economic.unwrap().origin;
        let tied = Position { block: h(56), ..publish };
        let prior = (tied, h(57));
        let first = (publish, h(58));
        let last = (Position { order: publish.order + 1, ..publish }, h(59));
        let later = (Position { block: h(60), ..publish }, h(61));
        let check = |block| check_prior_carriers(&[block], publish, [prior, first, last, later].into_iter());
        for earlier in [tied.block, prior.1, first.1, last.1] {
            assert!(check(earlier).is_err());
        }
        for unordered in [publish.block, later.0.block, later.1] {
            check(unordered).unwrap();
        }
    }

    #[test]
    fn a_tied_paid_batch_keeps_the_original_answer_cut_when_one_coordinate_replied_at_publish() {
        use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let j = journal();
        let t = &j.book.times;
        let g14 = t.g14.unwrap();
        let publish = t.economic.unwrap().origin;
        let (id, cert) = t.certified.unwrap();
        let row = Selected {
            claim: t.claim,
            original: Observed { block: t.original, daa: 1, ms: t.limits.exec_ms },
            work: h(42),
            reservation: h(43),
            g14: Some((Observed { block: g14.origin.block, daa: 2, ms: g14.origin.ms }, h(8))),
            certificate: Some((Observed { block: cert.block, daa: 5, ms: cert.ms }, id)),
            adverse: None,
            locked: None,
            missed: None,
        };
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, key(DOCKET, row.claim)), borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap());
        let request = Observed { block: h(70), daa: 6, ms: publish.ms };
        let check = |sibling: bool, reply: Observed, end| {
            let mut account = court::MaterialAccount::default();
            let duty = court::MaterialDuty {
                offence: h(51),
                bond: PalwBondKeyV2(TransactionOutpoint::new(h(52), 0)),
                lot: 1,
                requested: request,
                deadline_exclusive_daa: 10,
                reply: Some(reply),
                inconclusive: None,
            };
            let last = Observed { block: h(73), daa: 9, ms: end };
            let other = if sibling { request } else { Observed { block: h(71), ..request } };
            account.duties.insert(h(50), court::MaterialDuty { reply: Some(last), ..duty });
            account.duties.insert(h(54), court::MaterialDuty { requested: other, ..duty });
            for (at, response) in [(request, false), (other, false), (reply, true), (last, true)] {
                account.charges.insert(
                    at.block,
                    court::MaterialCharge {
                        block: at.block,
                        daa: at.daa,
                        ms: at.ms,
                        response,
                        reference: false,
                        input: TransactionOutpoint::new(at.block, 0),
                        payer: h(74),
                        amount: 5,
                    },
                );
            }
            check_observations(&route, &row, t.limits, &account)
        };
        let at_publish = Observed { block: publish.block, ..request };
        check(true, at_publish, g14.resolve_end).unwrap();
        assert!(check(true, at_publish, g14.resolve_end + 1).is_err());
        // Equal DAA on another batch or a later reply alone proves no order.
        check(false, at_publish, g14.resolve_end + 1).unwrap();
        check(true, Observed { block: h(72), ..at_publish }, g14.resolve_end + 1).unwrap();
        // A higher accepting DAA independently orders the earlier request.
        assert!(check(false, Observed { daa: 7, ..at_publish }, g14.resolve_end + 1).is_err());
    }

    #[test]
    fn unanswered_request_at_c1_cannot_borrow_a_later_publications_notice_window() {
        use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let mut j = journal();
        let t = &mut j.book.times;
        let g14 = t.g14.unwrap();
        let opening = t.economic.unwrap().origin;
        t.limits.publication_ms = g14.notice_end + 1;
        t.limits.lock_ms += g14.notice_end;
        t.limits.protected_until_ms = t.limits.lock_ms;
        t.limits.lease_until_ms = t.limits.lock_ms;
        t.limits.retained_until_ms = t.limits.lock_ms;
        t.limits.reserved_history = t.limits.history_bytes().unwrap();
        let limits = t.limits;
        let row = Selected {
            claim: t.claim,
            original: Observed { block: t.original, daa: 1, ms: t.limits.exec_ms },
            work: h(42),
            reservation: h(43),
            g14: Some((Observed { block: g14.origin.block, daa: 2, ms: g14.origin.ms }, h(8))),
            certificate: None,
            adverse: None,
            locked: None,
            missed: None,
        };
        for ms in [g14.notice_end, g14.notice_end + 1] {
            let publication = Position { ms, ..opening };
            j.economic.as_mut().unwrap().accepted = publication;
            j.book.times.economic = Some(limits.window(publication).unwrap());
            j.book.times.clock = ms;
            let (id, at) = j.book.times.certified.as_mut().unwrap();
            at.ms = ms;
            let cert = Observed { block: at.block, daa: 6, ms };
            let certified = Selected { certificate: Some((cert, *id)), ..row };
            let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
            route.aux.insert((TABLE, key(DOCKET, row.claim)), borsh::to_vec(&borsh::to_vec(&j).unwrap()).unwrap());
            let mut account = court::MaterialAccount::default();
            let duty = court::MaterialDuty {
                offence: h(51),
                bond: PalwBondKeyV2(TransactionOutpoint::new(h(52), 0)),
                lot: 1,
                requested: cert,
                deadline_exclusive_daa: 9,
                reply: None,
                inconclusive: None,
            };
            account.duties.insert(h(50), duty);
            assert_eq!(check_observations(&route, &certified, limits, &account).is_ok(), ms == g14.notice_end);
            account.duties.insert(h(50), court::MaterialDuty { requested: Observed { block: opening.block, ..cert }, ..duty });
            check_observations(&route, &certified, limits, &account).unwrap();
        }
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
