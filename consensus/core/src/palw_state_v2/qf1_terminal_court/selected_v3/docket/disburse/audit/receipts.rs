//! Reopen the actual First and the actual release once per source during
//! the existing selected reverse walk. A release with no refund or judgment
//! has no payout leg at all. Its retained custody obligations still matter.
use super::*;
use sha3::{Digest, Sha3_512};
use upload::ServiceIds;

// Local to the reverse walk. No new receipt ID or payment authority.
// Stream each canonical carrier once, including provider approvals,
// contributing blocks and input identities. Clone the hash state at the
// parent boundary, never the signed lease or the part bodies.
fn fingerprints(prefix: &[Carrier], added: &[Carrier]) -> io::Result<(Hash64, Hash64)> {
    let mut hash = Sha3_512::new();
    for row in prefix {
        borsh::to_writer(&mut hash, row)?;
    }
    let prior = Hash64::from_bytes(hash.clone().finalize().into());
    for row in added {
        borsh::to_writer(&mut hash, row)?;
    }
    Ok((prior, Hash64::from_bytes(hash.finalize().into())))
}

// Each checked First or Next accounts for exactly one part. The original
// miss may have just the signed G14 publication, even when a later First
// has the same clock. The lock covers every accepted delivery. Neither
// cut can acquire a new publication after the original deadline.
pub(super) fn cut_carriers(
    book: &Book,
    records: &[Carrier],
    deposits: &BTreeMap<Hash64, upload::DepositHistory>,
) -> io::Result<(Hash64, Hash64)> {
    let publications = 1 + usize::from(book.times.economic.is_some());
    let (mut early, mut full) = (publications, publications);
    for d in deposits.values() {
        early = early.checked_add(d.at_failure.map_or(0, |p| p.parts)).ok_or_else(invalid)?;
        full = full.checked_add(d.current.parts).ok_or_else(invalid)?;
    }
    if book.times.g14.is_none() || full != records.len() {
        return Err(invalid());
    }
    let (prefix, later) = records.split_at_checked(early).ok_or_else(invalid)?;
    fingerprints(prefix, later)
}

pub(super) fn check_cut(expected: Hash64, selected: &[Carrier]) -> io::Result<()> {
    if fingerprints(&[], selected)?.1 != expected {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Receipts {
    deposits: BTreeMap<Hash64, ServiceIds>,
    reserves: BTreeSet<Hash64>,
    carriers: BTreeMap<Hash64, Hash64>,
}

impl Receipts {
    pub(super) fn register(&mut self, source: Hash64, ids: ServiceIds) -> io::Result<()> {
        if self.deposits.insert(source, ids).is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    // Use the same authenticated publication and First as the selected
    // funding reader. The reserve identifier commits to the individual
    // payee and amount on this exact release, not to service performance.
    pub(super) fn bind_storage(
        &mut self,
        book: &Book,
        records: &[Carrier],
        balances: &Accounts,
        sources: &BTreeMap<Hash64, Origin>,
    ) -> io::Result<()> {
        visit_holds(book, records, balances, None, |row| {
            let source = row.entry.start.source;
            let ids = self.deposits.get(&source).ok_or_else(invalid)?;
            let origin = sources.get(&source).ok_or_else(invalid)?;
            if origin.claim != book.times.claim
                || origin.deposit != row.balance
                || ids.deposit != row.deposit_id
                || ids.terminal != Some(row.release_id)
                || !self.reserves.insert(row.reserve_id)
            {
                return Err(invalid());
            }
            Ok(())
        })?;
        if self.carriers.insert(book.times.claim, fingerprints(&[], records)?.1).is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    // A matching balance or provider share does not establish which
    // publication and delivery transactions survived a slot handoff.
    // Stop at the first deposit: the earlier publication can be outside
    // the payment walk and is already bound by the selected prefix.
    pub(super) fn rewind_carriers(
        &mut self,
        block: Hash64,
        claim: Hash64,
        before: Option<&Journal>,
        after: &Journal,
    ) -> io::Result<()> {
        if after.book.entries.is_empty() {
            return if self.carriers.contains_key(&claim) { Err(invalid()) } else { Ok(()) };
        }
        // A carrier fingerprint does not include the cached lease and
        // receipts consumed by the next First. Check the parent too,
        // even when the first deposit ends this payment walk.
        after.check_storage_receipts()?;
        if let Some(parent) = before {
            parent.check_storage_receipts()?;
        }
        let expected = self.carriers.get_mut(&claim).ok_or_else(invalid)?;
        let prefix = before.map_or(&[][..], |j| j.accepted.as_slice());
        let added = after.accepted.strip_prefix(prefix).ok_or_else(invalid)?;
        let (prior, next) = fingerprints(prefix, added)?;
        if *expected != next || added.iter().any(|c| !matches!(c.record, Record::Publish(..)) && c.at.block != block) {
            return Err(invalid());
        }
        if before.is_some_and(|j| !j.book.entries.is_empty()) {
            *expected = prior;
        } else {
            if prefix.iter().any(|c| !matches!(c.record, Record::Publish(..))) {
                return Err(invalid());
            }
            self.carriers.remove(&claim);
        }
        Ok(())
    }

    // A slot number is reusable, its provider account is not. At a
    // successor First the previous release must already be in the parent
    // and still be outstanding in this reverse walk. This also covers
    // quiet releases, equal clocks and a release with no payout leg.
    fn check_predecessor(&self, before: Option<&Book>, after: &Book, balances: &Accounts, entry: &upload::Entry) -> io::Result<()> {
        let s = &entry.start;
        if after.latest_generation(s.case)? != s.generation {
            return Err(invalid());
        }
        let Some((parent, old)) = before.and_then(|b| Some((b, b.slots.get(&s.slot)?))) else {
            return if s.generation == 1 { Ok(()) } else { Err(invalid()) };
        };
        let release = parent.releases.get(&old.case).ok_or_else(invalid)?;
        if parent.latest_generation(old.case)? != old.generation
            || old.generation.checked_add(1) != Some(s.generation)
            || entry.origin.ms / 1000 <= old.first_second
            || release.slot != s.slot
            || release.generation != old.generation
            || old.released != Some(release.accepted.block)
            || release.accepted.block == entry.origin.block
            || release.accepted.ms > entry.origin.ms
            || release.source == s.source
            || self.deposits.get(&release.source) != Some(&parent.service_ids(old.case)?)
            || balances.get(&release.source).is_none_or(|b| b.refund.is_none() || b.storage != release.fees.storage)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn rewind(&mut self, block: Hash64, before: Option<&Book>, after: &Book, balances: &Accounts) -> io::Result<()> {
        if let Some(parent) = before {
            // A continuation can change the held balance without opening
            // or closing a deposit. Retain the signed split, the ordinary
            // input and every earlier part, including retired generations.
            after.check_retained_prefix(parent)?;
        }
        if after.entries.len() != balances.len() {
            return Err(invalid());
        }
        for (&case, e) in &after.entries {
            let previous = before.and_then(|b| b.entries.get(&case));
            let first = previous.is_none();
            let added = e.parts.get(previous.map_or(0, |p| p.parts.len())..).ok_or_else(invalid)?;
            let release = after.releases.get(&case).filter(|_| before.is_none_or(|b| !b.releases.contains_key(&case)));
            if e.supply_fault.is_some() || added.iter().any(|p| p.accepted.block != block) {
                return Err(invalid());
            }
            if !first && added.is_empty() && release.is_none() {
                continue;
            }
            if first {
                self.check_predecessor(before, after, balances, e)?;
            }
            let source = e.start.source;
            let pending = self.deposits.get_mut(&source).ok_or_else(invalid)?;
            let records = after.service_records(case)?;
            let actual = records.ids();
            let balance = balances.get(&source).ok_or_else(invalid)?;
            if *pending != actual
                || first && e.origin.block != block
                || release.is_some_and(|r| r.accepted.block != block)
                || *balance != ServiceBalance::derive(after, case)?
            {
                return Err(invalid());
            }
            if let Some(release) = release {
                // Only unused capacity goes back on the payer's existing
                // refund leg. Every positive hold must reopen exactly once
                // even on a quiet release with no coinbase credit.
                let split = e.start.quote.release_costs(e.parts.len(), release.measured_units, e.stored)?;
                let refund = split
                    .unused_delivery
                    .checked_add(split.unused_judgment)
                    .and_then(|n| n.checked_add(split.unused_storage))
                    .ok_or_else(invalid)?;
                if balance.refund != Some((e.start.refund, refund)) || balance.retained()? != split.storage {
                    return Err(invalid());
                }
                for (&provider, &amount) in &balance.storage {
                    if amount > 0 && !self.reserves.remove(&records.storage_id(provider, amount)?) {
                        return Err(invalid());
                    }
                }
                pending.terminal = None;
            }
            if first {
                if pending.terminal.is_some() {
                    return Err(invalid());
                }
                self.deposits.remove(&source);
            }
        }
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if !self.deposits.is_empty() || !self.reserves.is_empty() || !self.carriers.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }

    // At the authenticated boundary every older deposit, terminal and
    // reserve still awaiting its incoming edge must be present exactly
    // once. None of these matches implies payment or forfeiture.
    pub(super) fn pinned(&mut self, book: &Book, records: &[Carrier], balances: &Accounts) -> io::Result<()> {
        let digest = self.carriers.remove(&book.times.claim).ok_or_else(invalid)?;
        check_cut(digest, records)?;
        for (&case, entry) in &book.entries {
            if self.deposits.remove(&entry.start.source) != Some(book.service_ids(case)?) {
                return Err(invalid());
            }
        }
        visit_holds(book, records, balances, None, |row| {
            if !self.reserves.remove(&row.reserve_id) {
                return Err(invalid());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_failed_provider_set_cannot_redirect_a_native_hold_even_if_the_share_rounds_to_zero() {
        use court::settlement::Provider;
        let h = Hash64::from_u64_word;
        let (mut first, part) = upload::test_filing_prefix();
        let e = first.entries.get_mut(&part.case).unwrap();
        let q = &mut e.start.quote;
        q.providers = vec![Provider { recipient: h(31), bytes: q.storage - 1 }, Provider { recipient: h(32), bytes: 1 }];
        let at = terminal_position(h(91), part.accepted.ms + 1);
        let release = |failed| {
            let mut book = first.clone();
            book.sweep(at, &BTreeMap::from([(part.case, failed)])).unwrap();
            book
        };
        let current = release(BTreeSet::new());
        let balance = ServiceBalance::derive(&current, part.case).unwrap();
        assert_eq!(balance.storage, BTreeMap::from([(h(31), 5), (h(32), 0)]));
        for (provider, extra) in [(h(31), 5), (h(32), 0)] {
            let changed = release(BTreeSet::from([provider]));
            let r = changed.checked_release(part.case).unwrap();
            // The arithmetic alone is consistent. Neither outcome is
            // an authenticated storage record in the native profile.
            assert_eq!(r.fees.refund, balance.refund.unwrap().1 + extra);
            assert!(money::derive(&changed).is_err());
        }
    }

    fn reserved_filing() -> (Book, Part, [Carrier; 3]) {
        use court::{accepted::Announcement, settlement::Provider};
        let h = Hash64::from_u64_word;
        let (mut first, part) = upload::test_filing_prefix();
        let claim = first.times.claim;
        let e = first.entries.get_mut(&part.case).unwrap();
        let s = &mut e.start;
        s.quote.storage = 2048;
        s.booked.remaining[7] = 2048;
        e.remaining += 5;
        // The payer refund and the delivery use the same destinations
        // as two provider accounts. Neither pays that provider's hold.
        s.quote.providers = vec![
            Provider { recipient: s.refund, bytes: 1024 },
            Provider { recipient: e.parts[0].fee_recipient, bytes: 1023 },
            Provider { recipient: h(51), bytes: 1 },
        ];
        let providers: Vec<_> = s.quote.providers.iter().map(|p| p.recipient).collect();
        let approvals = providers.iter().map(|&actor| upload::Approval { actor, signature: vec![1] }).collect();
        let source = s.source;
        let to = e.parts[0].fee_recipient;
        // Synthetic markers enter after signature validation, as in the
        // storage reader. They cannot authorize a transaction.
        let carrier = Carrier {
            profile: first.scope.profile,
            source_daa: 1,
            source_block: h(60),
            tx: h(61),
            at: e.origin,
            actor: s.payer,
            ordinary: e.ordinary_source,
            receiver: to,
            locked: Some((source, s.quote.total().unwrap())),
            record: Record::First(
                s.clone(),
                [s.claimant, s.payer].map(|actor| upload::Approval { actor, signature: vec![3] }).into(),
                e.parts[0].data.clone(),
            ),
            authenticated_input: None,
        };
        let announcement = Announcement {
            claim,
            original: first.times.original,
            g14: h(45),
            lease: Lease {
                manifest: first.times.manifest,
                until_ms: first.times.limits.lease_until_ms,
                retained_until_ms: first.times.limits.retained_until_ms,
                currency: h(26),
                burn: h(29),
                providers,
                quotes: vec![(s.bytes, s.quote.clone())],
            },
            economic: Some((h(24), first.times.g14.unwrap().origin)),
        };
        first.scope.suppliers = announcement.lease.commitment().unwrap();
        first.times.lease = first.scope.suppliers;
        let publication = Carrier {
            at: e.window.origin,
            tx: h(62),
            locked: None,
            record: Record::Publish(announcement, approvals),
            ..carrier.clone()
        };
        let mut start = publication.clone();
        start.tx = h(63);
        start.at = first.times.g14.unwrap().origin;
        let Record::Publish(a, signatures) = &mut start.record else { unreachable!() };
        a.economic = None;
        for signature in signatures {
            signature.signature = vec![2];
        }
        (first, part, [start, publication, carrier])
    }

    fn journal(book: &Book, balances: &Accounts, records: &[Carrier]) -> Journal {
        let claim = book.times.claim;
        let Record::Publish(a, _) = &records[0].record else { unreachable!() };
        let accepted = book.times.g14.unwrap().origin;
        let g14 = Publication {
            claim,
            original: book.times.original,
            certificate: Hash64::default(),
            manifest: book.times.manifest,
            lease: book.times.lease,
            supply_start: accepted,
            accepted,
        };
        let economic =
            Publication { certificate: book.times.certified.unwrap().0, accepted: book.times.economic.unwrap().origin, ..g14 };
        Journal {
            lease: a.lease.clone(),
            g14,
            economic: Some(economic),
            book: book.clone(),
            accepted: records.to_vec(),
            balances: balances.clone(),
        }
    }

    #[test]
    fn first_preflight_binds_the_full_signed_price_even_with_equal_deposits() {
        let (book, part, records) = reserved_filing();
        let before = money::derive(&book).unwrap();
        let selected = journal(&book, &before, &records);
        let mut start = book.entries[&part.case].start.clone();
        let amount = start.quote.total().unwrap();
        let grant = court::settlement::Source {
            id: start.source,
            owner: start.payer,
            currency: selected.lease.currency,
            asset: court::settlement::Asset::Service,
            opening: amount,
            recipient: start.quote.providers[0].recipient,
            refund: start.refund,
            burn: selected.lease.burn,
            cap: amount,
        };
        selected.check_price(&grant, &start).unwrap();
        assert!(selected.check_price(&court::settlement::Source { currency: grant.burn, ..grant }, &start).is_err());
        start.quote.providers[0].bytes -= 1;
        start.quote.providers[1].bytes += 1;
        assert_eq!(start.quote.total().unwrap(), amount);
        assert!(selected.check_price(&grant, &start).is_err());
    }

    #[test]
    fn inconclusive_material_release_waits_for_its_selected_lock_and_original_failure() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_state_v2::qf1_terminal_court::selected_v3::{CLAIM, Failure, Selected, release_hold, split_pending};
        let h = Hash64::from_u64_word;
        let (book, part, records) = reserved_filing();
        let claim = book.times.claim;
        let source = book.entries[&part.case].start.source;
        let mut closed = journal(&book, &money::derive(&book).unwrap(), &records);
        closed.accepted.push(continuation(&records[2], &part));
        closed.book.append(part).unwrap();
        let at = Observed { block: h(120), daa: 4, ms: book.times.limits.lock_ms };
        closed.finish(at).unwrap();
        assert_eq!(closed.book.times.failure, Some(Failure::Inconclusive));
        assert_eq!(closed.balances[&source].retained().unwrap(), 5);
        assert_eq!(closed.balances[&source].refund.unwrap().1, 10);
        let row = Selected {
            claim,
            original: Observed { block: book.times.original, daa: 1, ms: book.times.limits.exec_ms },
            reservation: h(45),
            work: h(46),
            certificate: book.times.certified.map(|(id, p)| (Observed { block: p.block, daa: 2, ms: p.ms }, id)),
            g14: None,
            adverse: None,
            missed: None,
            locked: Some(at),
        };
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let raw = borsh::to_vec(&borsh::to_vec(&closed).unwrap()).unwrap();
        route.aux.insert((TABLE, key(DOCKET, claim)), raw);
        assert!(release_hold(split_pending(&route, claim)).unwrap());
        let mut held = |selected: Selected| {
            route.aux.insert((TABLE, key(CLAIM, claim)), borsh::to_vec(&selected).unwrap());
            release_hold(split_pending(&route, claim)).unwrap()
        };
        assert!(held(Selected { locked: None, ..row }));
        assert!(held(Selected { locked: Some(Observed { block: h(121), ..at }), ..row }));
        assert!(held(Selected { original: Observed { block: h(122), ..row.original }, ..row }));
        assert!(held(Selected { missed: Some((at, Failure::CertifiedUnsettled)), ..row }));
        assert!(!held(row));
        assert!(held(Selected { locked: None, ..row }));
        assert!(!held(row));
    }

    #[test]
    fn original_supply_start_and_provider_lease_gate_both_refund_and_material_unlock() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_state_v2::qf1_terminal_court::selected_v3::{release_hold, split_pending};
        let h = Hash64::from_u64_word;
        let (book, part, records) = reserved_filing();
        let claim = book.times.claim;
        let source = book.entries[&part.case].start.source;
        let cut = Observed { block: h(124), daa: 4, ms: part.accepted.ms + 1 };
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let mut held = |j: &Journal| {
            let raw = borsh::to_vec(&borsh::to_vec(j).unwrap()).unwrap();
            route.aux.insert((TABLE, key(DOCKET, claim)), raw);
            release_hold(split_pending(&route, claim)).unwrap()
        };
        let open = journal(&book, &money::derive(&book).unwrap(), &records);
        let mut closed = open.clone();
        closed.finish(cut).unwrap();
        for change in 0..4 {
            let alter = |j: &mut Journal| match change {
                0 => j.lease.retained_until_ms -= 1,
                1 => j.lease.providers[2] = h(132),     // zero share, still a provider
                2 => j.g14.supply_start.block = h(133), // same clock, different acceptance
                _ => j.economic.as_mut().unwrap().supply_start.block = h(134),
            };
            let mut prior = open.clone();
            alter(&mut prior);
            assert!(prior.finish(cut).is_err());
            let mut detached = closed.clone();
            alter(&mut detached);
            assert_eq!(detached.accepted, closed.accepted);
            assert_eq!(detached.balances, closed.balances);
            assert!(held(&detached));
            assert!(!held(&closed));
        }
        assert_eq!(closed.balances[&source].refund.unwrap().1, 15);
        assert_eq!(closed.balances[&source].retained().unwrap(), 5);
    }

    #[test]
    fn a_mid_block_sweep_cannot_unlock_custody_or_fund_a_native_refund_after_restore() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_state_v2::qf1_terminal_court::selected_v3::{release_hold, split_pending};
        let h = Hash64::from_u64_word;
        let (first, part, records) = reserved_filing();
        let claim = first.times.claim;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let mut selected = journal(&first, &money::derive(&first).unwrap(), &records);
        selected.finish(Observed { block: h(130), daa: 4, ms: part.accepted.ms + 1 }).unwrap();
        let cut = selected.book.releases[&part.case].accepted;
        let mut misplaced = selected.clone();
        misplaced.book.releases.get_mut(&part.case).unwrap().accepted.order -= 1;
        // Generic fee arithmetic still balances with the original
        // payer refund, service charges and individual reserves.
        let release = misplaced.book.checked_release(part.case).unwrap();
        assert_eq!(release.fees, selected.book.releases[&part.case].fees);
        assert_eq!(misplaced.balances, selected.balances);
        assert!(money::derive(&misplaced.book).is_err());
        assert!(visit_holds(&misplaced.book, &records, &misplaced.balances, Some(cut), |_| panic!("misplaced hold")).is_err());
        for (j, held) in [(&selected, false), (&misplaced, true), (&selected, false)] {
            let raw = borsh::to_vec(&borsh::to_vec(j).unwrap()).unwrap();
            route.aux.insert((TABLE, key(DOCKET, claim)), raw);
            assert_eq!(release_hold(split_pending(&route, claim)).unwrap(), held);
        }
    }

    #[test]
    fn material_unlock_requires_the_selected_provider_handoff_and_keeps_the_reserve() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_state_v2::qf1_terminal_court::selected_v3::{release_hold, split_pending};
        let h = Hash64::from_u64_word;
        let (book, part, records) = reserved_filing();
        let claim = book.times.claim;
        let source = book.entries[&part.case].start.source;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let mut held = |j: &Journal| {
            let raw = borsh::to_vec(&borsh::to_vec(j).unwrap()).unwrap();
            route.aux.insert((TABLE, key(DOCKET, claim)), raw);
            release_hold(split_pending(&route, claim)).unwrap()
        };
        let open = journal(&book, &money::derive(&book).unwrap(), &records);
        assert!(held(&open));
        let mut closed = open.clone();
        let ms = part.accepted.ms + 1;
        assert!(ms < book.times.limits.lock_ms);
        closed.finish(Observed { block: h(130), daa: 4, ms }).unwrap();
        assert_eq!(closed.balances[&source].retained().unwrap(), 5);
        assert!(!held(&closed));
        // All of these variants have the same number of release receipts.
        let mut missing = closed.clone();
        missing.balances.remove(&source);
        assert!(held(&missing));
        let mut redirected = closed.clone();
        redirected.balances.get_mut(&source).unwrap().refund.as_mut().unwrap().0 = h(131);
        assert!(held(&redirected));
        let mut switched = closed.clone();
        let shares = &mut switched.balances.get_mut(&source).unwrap().storage;
        let providers = &book.entries[&part.case].start.quote.providers;
        *shares.get_mut(&providers[0].recipient).unwrap() -= 1;
        *shares.get_mut(&providers[1].recipient).unwrap() += 1;
        assert_eq!(switched.balances[&source].deposit().unwrap(), closed.balances[&source].deposit().unwrap());
        assert!(held(&switched));
        let mut incomplete = closed.clone();
        assert_eq!(incomplete.balances.get_mut(&source).unwrap().storage.remove(&providers[2].recipient), Some(0));
        assert!(held(&incomplete));
        let mut detached = closed.clone();
        detached.accepted.remove(0);
        assert!(held(&detached));
        // Restore, undo, then reselect the very same handoff.
        assert!(!held(&closed));
        assert!(held(&open));
        assert!(!held(&closed));
    }

    fn continuation(first: &Carrier, part: &Part) -> Carrier {
        let h = Hash64::from_u64_word;
        let mut next = first.clone();
        next.at = part.accepted;
        next.actor = part.payer;
        next.receiver = part.fee_recipient;
        next.ordinary = h(118);
        next.tx = h(119);
        next.locked = None;
        next.record = Record::Next {
            case: part.case,
            generation: part.generation,
            index: part.index,
            origin: part.origin,
            data: part.data.clone(),
        };
        next
    }

    #[test]
    fn retired_first_uses_only_output_zero_and_an_actually_disclosed_input() {
        use crate::{palw_tb1::qf1_terminal_carrier::Qf1FilingSource, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let (mut book, part, mut records) = reserved_filing();
        let first = &mut records[2];
        let input = TransactionOutpoint::new(h(112), 4);
        let fee = TransactionOutpoint::new(h(113), 2);
        let source = court::accepted::source(input).unwrap();
        let Record::First(start, ..) = &mut first.record else { unreachable!() };
        book.spent.remove(&start.source);
        book.spent.insert(source);
        book.entries.get_mut(&part.case).unwrap().start.source = source;
        start.source = source;
        first.locked = Some((source, start.quote.total().unwrap()));
        let deposit = TransactionOutpoint::new(first.tx, 0);
        let mut next = continuation(first, &part);
        next.ordinary = court::accepted::source(fee).unwrap();
        let filing = |event: &Carrier, outpoint| Qf1RefutationReceipt {
            case: event.at.block,
            decision: event.at.block,
            verdict_marker: [1; 64],
            filing: Qf1FilingSource { transaction: event.tx, funding: Some((outpoint, event.actor)) },
        };
        let first_paid = filing(first, input);
        let confused = filing(first, fee);
        let next_paid = filing(&next, fee);
        let mut j = journal(&book, &money::derive(&book).unwrap(), &records);
        let inspect = |j: &Journal, receipt| {
            let mut points = vec![];
            retired::visit(
                j,
                receipt,
                |_| Ok(None),
                |p| {
                    points.push(p);
                    Ok(())
                },
            )?;
            Ok::<_, io::Error>(points)
        };
        assert_eq!(inspect(&j, None).unwrap(), vec![deposit]);
        assert_eq!(inspect(&j, Some(first_paid)).unwrap(), vec![deposit, input]);
        assert!(inspect(&j, Some(confused)).is_err());
        assert_eq!(inspect(&j, Some(next_paid)).unwrap(), vec![deposit]);
        assert_eq!(
            retired::visit(&j, None, |_| Ok(None), |_| Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        let check = |receipt, result: io::Result<Option<TransactionOutpoint>>| {
            let mut original = Some(result);
            let mut points = vec![];
            retired::visit(
                &j,
                receipt,
                |carrier| {
                    if !matches!(&carrier.record, Record::First(..)) {
                        return Ok(None);
                    }
                    assert_eq!(carrier, &j.accepted[2]);
                    original.take().unwrap()
                },
                |p| {
                    points.push(p);
                    Ok(())
                },
            )?;
            Ok::<_, io::Error>(points)
        };
        assert_eq!(check(None, Ok(Some(input))).unwrap(), vec![deposit, input]);
        assert_eq!(check(Some(first_paid), Ok(Some(input))).unwrap(), vec![deposit, input]);
        assert!(check(None, Ok(Some(fee))).is_err());
        assert!(check(Some(confused), Ok(Some(input))).is_err());
        assert_eq!(check(None, Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        j.book.append(part).unwrap();
        j.accepted.push(next);
        assert_eq!(inspect(&j, Some(next_paid)).unwrap(), vec![deposit, fee]);
        j.accepted.remove(2);
        assert!(inspect(&j, None).is_err());
    }

    #[test]
    fn retired_publish_and_next_reopen_each_ordinary_input_once_even_without_a_ruling() {
        use crate::{palw_tb1::qf1_terminal_carrier::Qf1FilingSource, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let (mut book, part, mut records) = reserved_filing();
        let points = [0, 1, 2].map(|index| TransactionOutpoint::new(h(80), index));
        records[0].ordinary = court::accepted::source(points[0]).unwrap();
        records[1].ordinary = court::accepted::source(points[1]).unwrap();
        let deposit = TransactionOutpoint::new(records[2].tx, 0);
        let mut next = continuation(&records[2], &part);
        next.ordinary = court::accepted::source(points[2]).unwrap();
        let paid = Qf1RefutationReceipt {
            case: next.at.block,
            decision: next.at.block,
            verdict_marker: [1; 64],
            filing: Qf1FilingSource { transaction: next.tx, funding: Some((points[2], next.actor)) },
        };
        book.append(part).unwrap();
        let mut j = journal(&book, &money::derive(&book).unwrap(), &records);
        j.accepted.push(next);
        let inspect = |receipt, last: io::Result<Option<TransactionOutpoint>>| {
            let mut last = Some(last);
            let mut retired = vec![];
            retired::visit(
                &j,
                receipt,
                |carrier| match &carrier.record {
                    Record::Publish(a, _) => Ok(Some(points[usize::from(a.economic.is_some())])),
                    Record::First(..) => Ok(None),
                    Record::Next { .. } => last.take().unwrap(),
                },
                |point| {
                    retired.push(point);
                    Ok(())
                },
            )?;
            Ok::<_, io::Error>(retired)
        };
        let all = vec![points[0], points[1], deposit, points[2]];
        assert_eq!(inspect(None, Ok(Some(points[2]))).unwrap(), all);
        assert_eq!(inspect(Some(paid), Ok(Some(points[2]))).unwrap(), all);
        assert_eq!(inspect(Some(paid), Ok(None)).unwrap(), all);
        assert_eq!(inspect(None, Ok(None)).unwrap(), all[..3]);
        assert!(inspect(None, Ok(Some(points[0]))).is_err());
        assert_eq!(inspect(None, Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn missing_next_holds_the_delivery_and_lock_refund_until_the_exact_carrier_reopens() {
        let h = Hash64::from_u64_word;
        let (mut book, part, records) = reserved_filing();
        let id = part.case;
        let source = book.entries[&id].start.source;
        let before = money::derive(&book).unwrap();
        let next = continuation(&records[2], &part);
        let last = Observed { block: part.accepted.block, daa: 3, ms: part.accepted.ms };
        let lock = Observed { block: h(120), daa: 4, ms: book.times.limits.lock_ms };
        book.append(part).unwrap();
        let reopen = |tail: &[Carrier], at| {
            let mut j = journal(&book, &before, &records);
            j.accepted.extend_from_slice(tail);
            j.finish(at)?;
            Ok::<_, io::Error>(j)
        };
        assert!(reopen(&[], last).is_err());
        assert!(reopen(&[], lock).is_err());
        assert!(reopen(&[next.clone(), next.clone()], lock).is_err());
        for i in 0..8 {
            let mut wrong = next.clone();
            let Record::Next { generation, index, origin, data, .. } = &mut wrong.record else { unreachable!() };
            match i {
                0 => *generation += 1,
                1 => *index = 0,
                2 => origin.block = h(121),
                3 => data[0] ^= 1,
                4 => wrong.receiver = h(122),
                5 => wrong.actor = h(123),
                6 => wrong.locked = records[2].locked,
                _ => wrong.at.ms += 1,
            }
            assert!(reopen(&[wrong], lock).is_err());
        }
        let full = reopen(std::slice::from_ref(&next), last).unwrap();
        assert_eq!(full.balances[&source].delivery.len(), 2);
        assert_eq!(full.balances[&source].refund, None);
        let mut credits = Vec::new();
        visit(&before, &full.balances, invalid, |id, to, n, role| {
            credits.push((id, to, n, role));
            Ok(())
        })
        .unwrap();
        assert_eq!(credits, [(source, next.receiver, 5, ServicePurpose::Delivery(1))]);
        credits.clear();
        let closed = reopen(&[next], lock).unwrap();
        visit(&full.balances, &closed.balances, invalid, |id, to, n, role| {
            credits.push((id, to, n, role));
            Ok(())
        })
        .unwrap();
        let recipient = book.entries[&id].start.refund;
        assert_eq!(credits, [(source, recipient, 10, ServicePurpose::Refund)]);
        assert_eq!(closed.balances[&source].retained().unwrap(), 5);
        let frame = borsh::to_vec(&closed).unwrap();
        let restored: Journal = borsh::from_slice(&frame).unwrap();
        restored.book.check_delivery_carriers(&restored.accepted).unwrap();
        let truncated = &restored.accepted[..restored.accepted.len() - 1];
        assert!(visit_holds(&restored.book, truncated, &restored.balances, None, |_| panic!("incomplete history")).is_err());
    }

    #[test]
    fn writer_checks_the_signed_storage_split_before_posting_an_abandonment_refund() {
        let h = Hash64::from_u64_word;
        let (first, part, records) = reserved_filing();
        let before = money::derive(&first).unwrap();
        let source = first.entries[&part.case].start.source;
        let refund = first.entries[&part.case].start.refund;
        let cut = Observed { block: h(91), daa: 3, ms: part.accepted.ms + 1 };
        let mut correct = journal(&first, &before, &records);
        correct.finish(cut).unwrap();
        let balance = &correct.balances[&source];
        assert_eq!(balance.refund, Some((refund, 15)));
        assert_eq!(balance.retained().unwrap(), 5);
        let mut missing = journal(&first, &before, &records);
        missing.accepted.pop();
        assert!(missing.finish(cut).is_err());
        let mut repriced = journal(&first, &before, &records);
        for publication in &mut repriced.accepted[..2] {
            let Record::Publish(a, _) = &mut publication.record else { unreachable!() };
            let q = &mut a.lease.quotes[0].1;
            q.providers[0].bytes -= 1;
            q.providers[1].bytes += 1;
            assert_eq!(q.total().unwrap(), before[&source].opening);
        }
        assert!(repriced.finish(cut).is_err());
        let mut redirected = correct.balances.clone();
        redirected.get_mut(&source).unwrap().refund = Some((h(99), 15));
        let at = terminal_position(cut.block, cut.ms);
        assert!(visit_holds(&correct.book, &records, &redirected, Some(at), |_| Ok(())).is_err());
        visit_holds(&correct.book, &records, &correct.balances, Some(Position { block: h(92), ..at }), |_| panic!("old release"))
            .unwrap();
    }

    #[test]
    fn first_delivery_reopens_the_registered_lease_and_original_approvers_before_release() {
        let h = Hash64::from_u64_word;
        let (book, part, records) = reserved_filing();
        let before = money::derive(&book).unwrap();
        let cut = Observed { block: part.origin.block, daa: 2, ms: part.origin.ms };
        let mut selected = journal(&book, &before, &records);
        selected.finish(cut).unwrap();
        assert!(selected.book.releases.is_empty());
        assert_eq!(selected.balances, before);
        let bytes = borsh::to_vec(&selected).unwrap();
        for mutation in 0..6 {
            let mut changed: Journal = borsh::from_slice(&bytes).unwrap();
            match mutation {
                0 => {
                    // Both original statements still agree, including their
                    // price and provider shares, but name a different currency.
                    changed.lease.currency = h(90);
                    for pubrow in &mut changed.accepted[..2] {
                        let Record::Publish(a, _) = &mut pubrow.record else { unreachable!() };
                        a.lease.currency = h(90);
                    }
                }
                1 => changed.book.times.lease = h(90),
                2 => changed.accepted.swap(1, 2),
                _ => {
                    let Record::First(_, approvals, _) = &mut changed.accepted[2].record else { unreachable!() };
                    match mutation {
                        3 => approvals.swap(0, 1),
                        4 => approvals.truncate(1),
                        _ => approvals[1].actor = h(90),
                    }
                }
            }
            assert!(changed.finish(cut).is_err());
        }
    }

    #[test]
    fn writer_reopens_the_same_signed_provider_at_supply_start_and_economic_publication() {
        let h = Hash64::from_u64_word;
        let (first, part, records) = reserved_filing();
        let before = money::derive(&first).unwrap();
        let cut = Observed { block: h(91), daa: 3, ms: part.accepted.ms + 1 };
        let mut selected = journal(&first, &before, &records);
        selected.finish(cut).unwrap();
        let restored: Journal = borsh::from_slice(&borsh::to_vec(&selected).unwrap()).unwrap();
        let mut held = Vec::new();
        visit_holds(&restored.book, &restored.accepted, &restored.balances, None, |row| {
            let [start, publication] = row.publication_origins();
            assert_eq!((start.0, start.2), (records[0].at, records[0].tx));
            assert_eq!((publication.0, publication.2), (records[1].at, records[1].tx));
            assert_eq!(row.start_approval.actor, row.provider.recipient);
            assert_eq!(row.approval.actor, row.provider.recipient);
            assert_eq!(row.start_approval.signature, [2]);
            assert_eq!(row.approval.signature, [1]);
            assert_eq!(row.start_announcement.lease, row.announcement.lease);
            held.push((row.provider_index, row.amount));
            Ok(())
        })
        .unwrap();
        assert_eq!(held, [(0, 3), (1, 2)]);
        let mut missing = journal(&first, &before, &records[1..]);
        assert!(missing.finish(cut).is_err());
        for mutation in 0..8 {
            let mut changed = records.clone();
            let Record::Publish(a, approvals) = &mut changed[0].record else { unreachable!() };
            match mutation {
                0 => approvals.swap(0, 1),
                // The final provider receives zero after rounding, but
                // remains a signer of the original coverage interval.
                1 => approvals[2].actor = h(99),
                2 => a.g14 = h(99),
                3 => a.lease.retained_until_ms -= 1,
                4 => a.lease.currency = h(99),
                5 => changed[0].at.order += 1,
                // A consistent replacement roster at the same price
                // is not the roster signed at the other endpoint.
                6 => {
                    a.lease.providers[0] = h(26);
                    a.lease.quotes[0].1.providers[0].recipient = h(26);
                    approvals[0].actor = h(26);
                }
                _ => changed.swap(0, 1),
            }
            assert!(journal(&first, &before, &changed).finish(cut).is_err());
            assert!(visit_holds(&restored.book, &changed, &restored.balances, None, |_| panic!("unbound provider")).is_err());
        }
    }

    #[test]
    fn post_custody_audit_cannot_reenter_a_live_claim_or_reuse_its_provider_deposit() {
        let h = Hash64::from_u64_word;
        let (mut book, part, records) = reserved_filing();
        let claim = book.times.claim;
        let at = terminal_position(h(91), part.accepted.ms + 1);
        book.sweep(at, &BTreeMap::from([(part.case, BTreeSet::new())])).unwrap();
        let amounts = money::derive(&book).unwrap();
        let register = || {
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(claim, &amounts, |_| Ok(0)).unwrap();
            audit.legs.get_or_insert_with(legs::Audit::default).include(&book, false, &mut audit.receipts).unwrap();
            audit.receipts.bind_storage(&book, &records, &amounts, &audit.sources).unwrap();
            audit
        };
        // The live and post-custody scans use one physical queue walk.
        // An overlapping owner or source invalidates the whole observation.
        assert!(register().register(claim, &amounts, |_| panic!("duplicate claim")).is_err());
        assert!(register().register(h(99), &amounts, |_| panic!("duplicate deposit")).is_err());
        let mut replay = register();
        assert!(replay.receipts.bind_storage(&book, &records, &amounts, &replay.sources).is_err());
        let fresh = register();
        assert_eq!(fresh.receipts.reserves.len(), 2);
        assert_eq!((fresh.paid, fresh.queued), (0, 0));
        assert!(fresh.finish().is_err()); // Still missing the selected payment edges.
    }

    #[test]
    fn a_first_on_the_checkpoint_must_still_cover_its_delivery_and_never_exposes_full_totals() {
        let (first, part, records) = reserved_filing();
        let balances = money::derive(&first).unwrap();
        let block = first.entries[&part.case].origin.block;
        let recipient = first.entries[&part.case].parts[0].fee_recipient;
        let key = palw_panel_payout_key_v1(&recipient);
        let start = |amount| {
            let mut audit = CourtPaymentAuditV3::after_funded_checkpoint();
            audit.register(first.times.claim, &balances, |_| Ok(amount)).unwrap();
            audit.legs.get_or_insert_with(legs::Audit::default).include(&first, false, &mut audit.receipts).unwrap();
            audit.receipts.bind_storage(&first, &records, &balances, &audit.sources).unwrap();
            audit
        };
        assert!(start(0).pinned_book(&first, &records, block).is_err());
        assert!(start(4).pinned_book(&first, &records, block).is_err());
        let mut covered = start(13);
        covered.pinned_book(&first, &records, block).unwrap();
        assert_eq!(covered.recipients[&key].1.remaining, 8);
        assert!(covered.finish().is_err());
        // An earlier First has no attributable payment at this point.
        let mut older = start(0);
        older.pinned_book(&first, &records, Hash64::from_u64_word(92)).unwrap();
        assert_eq!((older.completed, older.paid, older.queued), (0, 0, 0));
        older.complete().unwrap();
    }

    #[test]
    fn pinned_refund_reopens_the_old_deposit_without_counting_its_delivery_drain() {
        use crate::palw_state_v2::PalwPayoutV2;
        let h = Hash64::from_u64_word;
        let (first, part, records) = reserved_filing();
        let claim = first.times.claim;
        let entry = &first.entries[&part.case];
        let source = entry.start.source;
        let recipient = entry.parts[0].fee_recipient;
        let refund = entry.start.refund;
        let at = terminal_position(h(91), part.accepted.ms + 1);
        let mut end = first.clone();
        end.sweep(at, &[(part.case, BTreeSet::new())].into()).unwrap();
        let before = money::derive(&first).unwrap();
        let after = money::derive(&end).unwrap();
        let frame = |book, amounts| borsh::to_vec(&borsh::to_vec(&journal(book, amounts, &records)).unwrap()).unwrap();
        let close = Entry::KernelRouteRow {
            table: TABLE,
            key: key(DOCKET, claim),
            old: Some(frame(&first, &before)),
            new: Some(frame(&end, &after)),
        };
        let refund_row = Entry::Payout {
            key: palw_panel_payout_key_v1(&refund),
            old: None,
            new: Some(PalwPayoutV2 { payload: refund, amount: 15 }),
        };
        let drain = Entry::Payout {
            key: palw_panel_payout_key_v1(&recipient),
            old: Some(PalwPayoutV2 { payload: recipient, amount: 5 }),
            new: None,
        };
        let point = Point { block: at.block, daa_score: 3, blue_score: 3, subsidy: 0 };
        let setup = || {
            let mut audit = CourtPaymentAuditV3::after_funded_checkpoint();
            audit.register(claim, &after, |to| Ok(if to == refund { 15 } else { 0 })).unwrap();
            audit.legs.get_or_insert_with(legs::Audit::default).include(&end, false, &mut audit.receipts).unwrap();
            audit.receipts.bind_storage(&end, &records, &after, &audit.sources).unwrap();
            audit
        };
        let rewind = || {
            let mut audit = setup();
            audit.rewind(&point, &[drain.clone(), refund_row.clone(), close.clone()], Some((h(88), Some(1)))).unwrap();
            audit
        };
        let first_block = entry.origin.block;
        assert!(setup().pinned_book(&first, &records, first_block).is_err());
        assert!(setup().rewind(&point, &[drain.clone(), close.clone()], Some((h(88), Some(1)))).is_err());
        let mut changed = records.clone();
        changed[2].tx = h(99);
        assert!(rewind().pinned_book(&first, &changed, first_block).is_err());
        let mut audit = rewind();
        let s = &audit.sources[&source];
        assert_eq!((s.paid, s.queued), (0, 15));
        assert_eq!(audit.recipients[&palw_panel_payout_key_v1(&recipient)].1.remaining, 5);
        assert_eq!(audit.completed, 0);
        audit.pinned_book(&first, &records, first_block).unwrap();
        assert_eq!(audit.recipients[&palw_panel_payout_key_v1(&recipient)].1.remaining, 0);
        assert!(audit.finish().is_err()); // Never treat the interval as a full ledger.
        let mut restored = rewind();
        restored.pinned_book(&first, &records, first_block).unwrap();
        restored.complete().unwrap();
        let mut at_floor = setup();
        assert!(at_floor.receipts.reserves.pop_first().is_some());
        assert!(at_floor.pinned_book(&end, &records, at.block).is_err());
        let mut unchanged = setup();
        unchanged.pinned_book(&end, &records, at.block).unwrap();
        unchanged.complete().unwrap();
    }

    #[test]
    fn selected_refund_reopens_unused_storage_but_never_consumes_a_signed_provider_hold() {
        let h = Hash64::from_u64_word;
        let (first, part, records) = reserved_filing();
        let claim = first.times.claim;
        let e = &first.entries[&part.case];
        let start = e.origin.block;
        let refund = e.start.refund;
        let source = e.start.source;
        let to = e.parts[0].fee_recipient;
        let mut end = first.clone();
        let at = Position { block: h(91), ms: part.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
        end.sweep(at, &[(part.case, BTreeSet::new())].into()).unwrap();
        let before = money::derive(&first).unwrap();
        let after = money::derive(&end).unwrap();
        assert_eq!(after[&source].storage, BTreeMap::from([(refund, 3), (to, 2), (h(51), 0)]));
        assert_eq!(after[&source].refund, Some((refund, 15))); // 5 each for unused delivery, judgment and storage
        let setup = |rows: &[Carrier]| -> io::Result<CourtPaymentAuditV3> {
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(claim, &after, |payee| Ok(if payee == refund { 15 } else { 0 }))?;
            audit.legs.get_or_insert_with(legs::Audit::default).include(&end, false, &mut audit.receipts)?;
            audit.receipts.bind_storage(&end, rows, &after, &audit.sources)?;
            Ok(audit)
        };
        // The original amount cannot move between the two providers,
        // even when both are also payees on this release.
        let mut swapped = after.clone();
        let allocations = &mut swapped.get_mut(&source).unwrap().storage;
        allocations.insert(refund, 2);
        allocations.insert(to, 3);
        assert_eq!(swapped[&source].deposit().unwrap(), after[&source].deposit().unwrap());
        assert!(visit_holds(&end, &records, &swapped, None, |_| Ok(())).is_err());
        assert!(setup(&records[1..]).is_err());
        let mut changed = records.clone();
        let Record::Publish(_, signatures) = &mut changed[0].record else { unreachable!() };
        signatures.swap(0, 1);
        assert!(setup(&changed).is_err());
        let mut missing = setup(&records).unwrap();
        assert!(missing.receipts.reserves.pop_first().is_some());
        assert!(missing.receipts.rewind(at.block, Some(&first), &end, &after).is_err());
        let mut audit = setup(&records).unwrap();
        assert_eq!(audit.receipts.reserves.len(), 2);
        // Use the real framed docket and adjacent queue rows. A
        // delivery drain precedes the refund on this very same edge.
        let framed =
            |book: &Book, balances: &Accounts| borsh::to_vec(&borsh::to_vec(&journal(book, balances, &records)).unwrap()).unwrap();
        let update = |old, new| Entry::KernelRouteRow { table: TABLE, key: key(DOCKET, claim), old, new: Some(new) };
        let credit = |payload, amount| Entry::Payout {
            key: palw_panel_payout_key_v1(&payload),
            old: None,
            new: Some(crate::palw_state_v2::PalwPayoutV2 { payload, amount }),
        };
        let initial = framed(&first, &before);
        let close = update(Some(initial.clone()), framed(&end, &after));
        let drain = Entry::Payout {
            key: palw_panel_payout_key_v1(&to),
            old: Some(crate::palw_state_v2::PalwPayoutV2 { payload: to, amount: 5 }),
            new: None,
        };
        let point = Point { block: at.block, daa_score: 3, blue_score: 3, subsidy: 0 };
        assert!(setup(&records).unwrap().rewind(&point, &[drain.clone(), close.clone()], Some((h(90), Some(3)))).is_err());
        audit.rewind(&point, &[drain, credit(refund, 15), close], Some((h(90), Some(3)))).unwrap();
        let opening = Point { block: start, daa_score: 2, blue_score: 2, subsidy: 0 };
        audit.rewind(&opening, &[credit(to, 5), update(None, initial)], None).unwrap();
        assert_eq!(audit.finish_claim(claim).unwrap(), (1, 5, 15));
    }

    #[test]
    fn a_publish_only_cut_preserves_provider_approvals_before_a_later_first_at_the_same_clock() {
        let h = Hash64::from_u64_word;
        let start = Position { block: h(94), ms: 2001, group: 0, order: 1 };
        let (mut book, part) = upload::test_filing_at(Some(start));
        let (_, _, [mut publish, _, mut first]) = reserved_filing();
        let entry = &book.entries[&part.case];
        let s = &entry.start;
        // Post-admission markers only, as in reserved_filing.
        let Record::Publish(a, signatures) = &mut publish.record else { unreachable!() };
        a.lease.providers = vec![s.quote.providers[0].recipient];
        a.lease.quotes = vec![(s.bytes, s.quote.clone())];
        signatures.truncate(1);
        signatures[0].actor = a.lease.providers[0];
        book.scope.suppliers = a.lease.commitment().unwrap();
        book.times.lease = book.scope.suppliers;
        first.at = start;
        first.locked = Some((s.source, s.quote.total().unwrap()));
        let Record::First(original, _, _) = &mut first.record else { unreachable!() };
        *original = s.clone();
        let records = [publish, first];
        book.check_delivery_carriers(&records).unwrap();
        let current = upload::DepositAtCut::current(s.quote.total().unwrap(), entry, None).unwrap();
        let expected = |block| {
            let at_failure = book.deposit_at_publication_miss(part.case, block, start.ms).unwrap();
            let d = upload::DepositHistory { current, at_failure, at_lock: None };
            cut_carriers(&book, &records, &BTreeMap::from([(s.source, d)])).unwrap()
        };
        let (initial, later) = expected(h(93));
        assert_eq!(expected(start.block), (later, later));
        check_cut(initial, &records[..1]).unwrap();
        check_cut(later, &records).unwrap();
        assert!(check_cut(initial, &records).is_err());
        assert!(check_cut(initial, &[]).is_err());
        let mut sibling = records.clone();
        let Record::Publish(_, approvals) = &mut sibling[0].record else { unreachable!() };
        approvals[0].signature[0] ^= 1;
        assert!(check_cut(initial, &sibling[..1]).is_err());
        assert!(check_cut(later, &sibling).is_err());
        let mut empty = book.clone();
        empty.entries.clear();
        empty.slots.clear();
        empty.spent.clear();
        empty.check_delivery_carriers(&records[..1]).unwrap();
        assert_eq!(cut_carriers(&empty, &records[..1], &BTreeMap::new()).unwrap(), (initial, initial));
        assert!(cut_carriers(&empty, &[], &BTreeMap::new()).is_err());
    }

    #[test]
    fn open_storage_rewind_preserves_both_signed_statements_even_for_a_zero_share() {
        let (first, part, records) = reserved_filing();
        let claim = first.times.claim;
        let opening = journal(&first, &money::derive(&first).unwrap(), &records);
        let mut ready = opening.clone();
        ready.accepted.push(continuation(&records[2], &part));
        ready.book.append(part.clone()).unwrap();
        ready.finish(Observed { block: part.accepted.block, daa: 3, ms: part.accepted.ms }).unwrap();
        assert!(ready.book.releases.is_empty());
        let setup = || {
            let mut audit = Receipts::default();
            audit.bind_storage(&ready.book, &ready.accepted, &ready.balances, &BTreeMap::new()).unwrap();
            audit
        };
        // The Book, the pending amount and even the signer list match.
        // A different approval cannot take the selected statement's place.
        for i in 0..2 {
            let mut old = opening.clone();
            let mut new = ready.clone();
            for j in [&mut old, &mut new] {
                let Record::Publish(_, approvals) = &mut j.accepted[i].record else { unreachable!() };
                approvals[2].signature[0] ^= 1;
            }
            assert!(new.accepted.starts_with(&old.accepted));
            assert!(setup().rewind_carriers(part.accepted.block, claim, Some(&old), &new).is_err());
        }
        // The same carriers also have to support the stored custody
        // terms in both directions. A failed join must leave the cursor
        // usable with the restored original pair.
        let mut audit = setup();
        let mut old = opening.clone();
        old.lease.until_ms -= 1;
        assert!(audit.rewind_carriers(part.accepted.block, claim, Some(&old), &ready).is_err());
        let mut missing = opening.clone();
        missing.economic = None;
        assert!(audit.rewind_carriers(part.accepted.block, claim, Some(&missing), &ready).is_err());
        let mut changed = ready.clone();
        changed.economic.as_mut().unwrap().supply_start.block = part.origin.block;
        assert!(audit.rewind_carriers(part.accepted.block, claim, Some(&opening), &changed).is_err());
        audit.rewind_carriers(part.accepted.block, claim, Some(&opening), &ready).unwrap();
        assert!(setup().finish().is_err());
        audit.rewind_carriers(part.origin.block, claim, None, &opening).unwrap();
        audit.finish().unwrap();
    }

    #[test]
    fn continuation_reopens_the_same_provider_terms_before_rewinding_the_delivery_credit() {
        let h = Hash64::from_u64_word;
        let (first, part, records) = reserved_filing();
        let case = part.case;
        let claim = first.times.claim;
        let source = first.entries[&case].start.source;
        let opening = journal(&first, &money::derive(&first).unwrap(), &records);
        let mut ready = opening.clone();
        ready.accepted.push(continuation(&records[2], &part));
        ready.book.append(part.clone()).unwrap();
        ready.finish(Observed { block: part.accepted.block, daa: 3, ms: part.accepted.ms }).unwrap();
        let mut closed = ready.clone();
        let lock = Observed { block: h(120), daa: 4, ms: first.times.limits.lock_ms };
        closed.finish(lock).unwrap();
        let (payer, refund) = closed.balances[&source].refund.unwrap();
        assert_eq!(refund, 10);
        assert_eq!(closed.balances[&source].retained().unwrap(), 5);
        let frame = |j: &Journal| borsh::to_vec(&borsh::to_vec(j).unwrap()).unwrap();
        let edge = |old: Option<&Journal>, new: &Journal| Entry::KernelRouteRow {
            table: TABLE,
            key: key(DOCKET, claim),
            old: old.map(frame),
            new: Some(frame(new)),
        };
        let point = |block, n| Point { block, daa_score: n, blue_score: n, subsidy: 0 };
        let credit = |payload, old, amount| {
            let row = |amount| crate::palw_state_v2::PalwPayoutV2 { payload, amount };
            Entry::Payout { key: palw_panel_payout_key_v1(&payload), old: (old > 0).then(|| row(old)), new: Some(row(amount)) }
        };
        let setup = || {
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(claim, &closed.balances, |_| Ok(10)).unwrap();
            audit.legs.get_or_insert_with(legs::Audit::default).include(&closed.book, false, &mut audit.receipts).unwrap();
            audit.receipts.bind_storage(&closed.book, &closed.accepted, &closed.balances, &audit.sources).unwrap();
            let release = edge(Some(&ready), &closed);
            audit.rewind(&point(lock.block, 4), &[credit(payer, 0, refund), release], None).unwrap();
            audit
        };
        let next = |audit: &mut CourtPaymentAuditV3, parent: &Journal, child: &Journal| {
            audit.rewind(&point(part.accepted.block, 3), &[credit(part.fee_recipient, 5, 10), edge(Some(parent), child)], None)
        };
        let mut other = ready.clone();
        other.accepted.last_mut().unwrap().source_block = h(152);
        assert!(next(&mut setup(), &opening, &other).is_err());
        let mut absent = opening.clone();
        absent.accepted.pop();
        assert!(next(&mut setup(), &absent, &ready).is_err());
        let mut changed = opening.clone();
        let terms = &mut changed.book.entries.get_mut(&case).unwrap().start.quote.providers;
        terms[0].bytes -= 1;
        terms[1].bytes += 1;
        assert_eq!(money::derive(&changed.book).unwrap(), opening.balances);
        assert!(next(&mut setup(), &changed, &ready).is_err());
        // Even mutually consistent endpoints cannot reopen a different
        // funding pair from the First already bound by the terminal book.
        let mut other_parent = opening.clone();
        let mut other_child = ready.clone();
        for j in [&mut other_parent, &mut other_child] {
            j.book.entries.get_mut(&case).unwrap().ordinary_source = h(123);
        }
        other_child.book.check_retained_prefix(&other_parent.book).unwrap();
        assert!(next(&mut setup(), &other_parent, &other_child).is_err());
        let mut detached = ready.clone();
        detached.book.entries.get_mut(&case).unwrap().parts[1].accepted.block = h(121);
        assert!(next(&mut setup(), &opening, &detached).is_err());
        let mut audit = setup();
        next(&mut audit, &opening, &ready).unwrap();
        audit.rewind(&point(part.origin.block, 2), &[credit(part.fee_recipient, 0, 5), edge(None, &opening)], None).unwrap();
        assert_eq!(audit.finish_claim(claim).unwrap(), (1, 0, 20));
    }

    #[test]
    fn a_release_must_reopen_its_provider_split_even_if_the_payer_and_total_match() {
        let h = Hash64::from_u64_word;
        let (first, part) = court::upload::test_filing_prefix();
        let mut end = first.clone();
        let at = Position { block: h(700), group: u32::MAX, order: u32::MAX, ms: part.accepted.ms + 1 };
        end.sweep(at, &BTreeMap::from([(part.case, BTreeSet::new())])).unwrap();
        let opened = first.entries[&part.case].origin.block;
        let key = first.entries[&part.case].start.source;
        let start = money::derive(&first).unwrap();
        let closing = money::derive(&end).unwrap();
        let setup = || {
            let mut r = Receipts::default();
            let records = end.service_records(part.case).unwrap();
            r.register(key, records.ids()).unwrap();
            for (&provider, &amount) in &closing[&key].storage {
                if amount != 0 {
                    r.reserves.insert(records.storage_id(provider, amount).unwrap());
                }
            }
            r
        };
        let mut valid = setup();
        valid.rewind(at.block, Some(&first), &end, &closing).unwrap();
        valid.rewind(opened, None, &first, &start).unwrap();
        valid.finish().unwrap();
        let mut skip = setup();
        assert!(skip.rewind(opened, None, &first, &start).is_err());
        assert!(setup().rewind(h(701), Some(&first), &end, &closing).is_err());
        let mut changed = closing.clone();
        let shares = &mut changed.get_mut(&key).unwrap().storage;
        let amount = shares.values().copied().sum::<u64>();
        assert!(amount > 0);
        shares.clear();
        shares.insert(h(999), amount);
        assert!(setup().rewind(at.block, Some(&first), &end, &changed).is_err());
        let mut different = end.clone();
        different.entries.get_mut(&part.case).unwrap().start.refund = h(991);
        different.releases.get_mut(&part.case).unwrap().refund = h(991);
        let other = money::derive(&different).unwrap();
        assert!(setup().rewind(at.block, Some(&first), &different, &other).is_err());
        let mut repeated = setup();
        repeated.rewind(at.block, Some(&first), &end, &closing).unwrap();
        assert!(repeated.rewind(at.block, Some(&first), &end, &closing).is_err());
    }

    #[test]
    fn reused_first_reopens_the_previous_generation_provider_reserve_on_the_parent() {
        let h = Hash64::from_u64_word;
        let (parent, next, last) = court::upload::test_reused_slot();
        let old = &parent.entries[&last.case];
        let block = next.entries[&next.slots[&0].case].origin.block;
        let balances = money::derive(&next).unwrap();
        let setup = || {
            let mut receipts = Receipts::default();
            for (&case, e) in &next.entries {
                receipts.register(e.start.source, next.service_ids(case).unwrap()).unwrap();
            }
            receipts
        };
        let mut valid = setup();
        valid.rewind(block, Some(&parent), &next, &balances).unwrap();
        assert_eq!(valid.deposits.len(), 1);
        assert_eq!(valid.deposits[&old.start.source], parent.service_ids(last.case).unwrap());
        let mut changed = balances.clone();
        let shares = &mut changed.get_mut(&old.start.source).unwrap().storage;
        let held = shares.remove(&h(31)).unwrap();
        shares.insert(h(56), held);
        assert!(setup().rewind(block, Some(&parent), &next, &changed).is_err());
        let mut early = parent.clone();
        early.slots.get_mut(&0).unwrap().released = None;
        assert!(setup().rewind(block, Some(&early), &next, &balances).is_err());
        let mut detached = setup();
        detached.deposits.get_mut(&old.start.source).unwrap().terminal = None;
        assert!(detached.rewind(block, Some(&parent), &next, &balances).is_err());
    }
}
