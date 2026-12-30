//! Reopen each physical failure cut before detaching its child. The
//! tip's order of paid sources is not a substitute for the accepted
//! prefix, even when the payment totals happen to be identical.
use super::*;
use upload::DepositHistory;

pub(super) struct Inventory {
    scope: court::Scope,
    // Keep the signed carrier identity even for a cut before the first
    // paid filing. Such a cut has no deposit or storage reserve ID.
    publication: Option<(Publications, Hash64)>,
    fixed: court::FailureRecord,
    // Keep the per-source identity only, never another copy of part bodies.
    balances: BTreeMap<Hash64, Hash64>,
}

impl Inventory {
    fn capture(
        book: &Book,
        deposits: &BTreeMap<Hash64, DepositHistory>,
        fixed: court::FailureRecord,
        lock: bool,
        carriers: Hash64,
    ) -> io::Result<Self> {
        let mut balances = BTreeMap::new();
        if book.entries.len() != deposits.len() {
            return Err(invalid());
        }
        for (&case, entry) in &book.entries {
            let source = entry.start.source;
            let d = deposits.get(&source).ok_or_else(invalid)?;
            let prefix = if lock {
                let end = d.at_lock.ok_or_else(invalid)?;
                if !end.released || end != d.current {
                    return Err(invalid());
                }
                end
            } else {
                // A real later First must be absent from the earlier state.
                let Some(first) = d.at_failure else { continue };
                first.check_successor(d.current)?;
                first
            };
            let id = book.service_records(case)?.balance_id(prefix.parts, prefix.released)?;
            if balances.insert(source, id).is_some() {
                return Err(invalid());
            }
        }
        Ok(Self { scope: book.scope, publication: Some((book.times.clone(), carriers)), fixed, balances })
    }

    fn check(&self, at: Observed, book: &Book, actual: &Accounts) -> io::Result<()> {
        // A quiet lock need not rewrite an already closed docket.
        let (mut publication, _) = self.publication.clone().ok_or_else(invalid)?;
        publication.clock = book.times.clock;
        if book.scope != self.scope
            || book.times != publication
            || !Journal::covered(book, at.ms)
            || book.entries.len() != self.balances.len()
            || book.spent.len() != self.balances.len()
            || actual.len() != self.balances.len()
        {
            return Err(invalid());
        }
        book.check_snapshot()?;
        for (&case, e) in &book.entries {
            let source = e.start.source;
            if self.balances.get(&source) != Some(&book.service_records(case)?.current_balance_id()?)
                || actual.get(&source) != Some(&ServiceBalance::derive(book, case)?)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

impl Closing {
    // A signed registration can fail without any publication. Check the
    // native fee and recovery history at the same selected cuts, without
    // synthesizing a filing, a zero service account or a payment.
    pub(in super::super) fn retain_unpublished(
        &mut self,
        row: Selected,
        contract: &Contract,
        fixed: court::FailureRecord,
    ) -> io::Result<()> {
        let mut retain = |at: Observed, last| {
            let item = Inventory { scope: contract.scope, publication: None, fixed, balances: BTreeMap::new() };
            // A newly accepted Original is itself the earliest possible
            // observation, even when its parent was already past T_pub.
            let edge = if at == row.original { self.insert_boundary(at, at.ms)? } else { self.boundary(at, last)? };
            if edge.inventories.insert(row.claim, item).is_some() {
                return Err(invalid());
            }
            Ok(())
        };
        retain(fixed.fixed, contract.limits.publication_ms)?;
        if let Some(lock) = fixed.lock.filter(|p| *p != fixed.fixed) {
            retain(lock, contract.limits.lock_ms.checked_sub(1).ok_or_else(invalid)?)?;
        }
        Ok(())
    }

    pub(super) fn retain_cuts(
        &mut self,
        book: &Book,
        deposits: &BTreeMap<Hash64, DepositHistory>,
        fixed: court::FailureRecord,
        carriers: (Hash64, Hash64),
        prior_miss: bool,
    ) -> io::Result<()> {
        let limits = book.times.limits;
        let claim = book.times.claim;
        let mut retain = |at: Observed, last, lock| {
            let inventory = Inventory::capture(book, deposits, fixed, lock, if lock { carriers.1 } else { carriers.0 })?;
            if self.boundary(at, last)?.inventories.insert(claim, inventory).is_some() {
                return Err(invalid());
            }
            Ok(())
        };
        if !prior_miss && fixed.lock != Some(fixed.fixed) {
            retain(fixed.fixed, limits.publication_ms, false)?;
        }
        if let Some(lock) = fixed.lock {
            // For a skipped clock crossing both thresholds the earlier
            // publication bound still constrains the one actual parent.
            let last = if fixed.fixed == lock && fixed.terminal != Failure::Inconclusive {
                limits.publication_ms
            } else {
                limits.lock_ms.checked_sub(1).ok_or_else(invalid)?
            };
            retain(lock, last, true)?;
        }
        Ok(())
    }
}

impl CourtPaymentAuditV3 {
    /// Check the authenticated child before the native retained owner is
    /// moved into undo. The cursor still has to authenticate the matching
    /// delta, parent and coinbase before crossing this boundary.
    pub fn check_cut_child(&mut self, state: &State) -> io::Result<()> {
        let point = state.last_point().ok_or_else(invalid)?;
        let Some(boundary) = self.closing.edges.get_mut(&point.block) else { return Ok(()) };
        if boundary.checked || boundary.at != Observed::new(point, state)? {
            return Err(invalid());
        }
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        for (&claim, expected) in &boundary.inventories {
            let original = liability::FundingCut::reopen(state, claim)?;
            original.check_retained(expected.scope, expected.fixed, boundary.at)?;
            let journal = read_book(route, claim)?;
            let Some((_, carriers)) = &expected.publication else {
                if journal.is_some() || !self.unpublished.contains_key(&claim) {
                    return Err(invalid());
                }
                continue;
            };
            let j = journal.ok_or_else(invalid)?;
            receipts::check_cut(*carriers, &j.accepted)?;
            expected.check(boundary.at, &j.book, &j.balances)?;
            // Display an empty miss if the tip contains a later First.
            // A claim with no First anywhere has no service report.
            if self.requested == Some(claim) && self.claims.contains(&claim) {
                let id = j.book.service_inventory_id(None)?;
                let inventory = self.inventory.as_mut().ok_or_else(invalid)?;
                if self.at_miss.as_ref().is_some_and(|miss| miss.block == point.block) && inventory.missed.replace(id).is_some() {
                    return Err(invalid());
                }
                if boundary.at.ms >= j.book.times.limits.lock_ms && inventory.locked.replace(id).is_some() {
                    return Err(invalid());
                }
            }
        }
        boundary.checked = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use court::settlement::{Asset, Source};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn sample(block: u64) -> (Book, Book, court::FailureRecord, BTreeMap<Hash64, DepositHistory>) {
        let at = Observed { block: h(93), daa: 8, ms: 2001 };
        let (mut b, p) = upload::test_filing_at(Some(Position { block: h(block), ms: at.ms, group: 0, order: 1 }));
        let grant = Source {
            id: h(23),
            owner: h(22),
            currency: h(26),
            asset: Asset::Service,
            opening: 30,
            recipient: h(31),
            refund: h(27),
            burn: h(29),
            cap: 30,
        };
        let sources = [Source { id: h(66), asset: Asset::Principal, ..grant }, grant, Source { id: h(67), ..grant }];
        let plan = Plan { variants: std::array::from_fn(|_| sources.to_vec()) };
        b.scope.funding = court::hash(court::TAG, &sources.as_slice()).unwrap();
        b.scope.failure_plan = court::hash(court::TAG, &plan).unwrap();
        let mut early = b.clone();
        if block != 93 {
            early.entries.clear();
            early.slots.clear();
            early.spent.clear();
        }
        let fixed = court::FailureRecord {
            fixed: at,
            terminal: Failure::CertifiedUnsettled,
            lock: Some(Observed { block: h(99), daa: 12, ms: b.times.limits.lock_ms }),
            native_fees_at_cut: 0,
            native_fees_after_cut: 0,
            pending_at_cut: u64::from(block == 93),
            inconclusive_at_lock: 0,
            adverse_after_cut: false,
        };
        let end = Position { block: h(98), group: u32::MAX, order: u32::MAX, ms: p.accepted.ms + 1 };
        b.sweep(end, &BTreeMap::from([(p.case, BTreeSet::new())])).unwrap();
        let deposits = b.failure_deposits(&sources, &plan, fixed).unwrap();
        (early, b, fixed, deposits)
    }

    #[test]
    fn published_without_first_reopens_both_empty_deposit_cuts() {
        let (book, later, fixed, _) = sample(94);
        let claim = book.times.claim;
        let mut closing = Closing::default();
        closing.retain_cuts(&book, &BTreeMap::new(), fixed, (h(1), h(1)), false).unwrap();
        let wrong = money::derive(&later).unwrap();
        for at in [fixed.fixed, fixed.lock.unwrap()] {
            let inventory = &closing.edges[&at.block].inventories[&claim];
            inventory.check(at, &book, &Accounts::new()).unwrap();
            assert!(inventory.check(at, &book, &wrong).is_err());
            assert!(inventory.check(at, &later, &wrong).is_err());
        }
        assert!(closing.finish().is_err());
    }

    #[test]
    fn a_later_first_requires_the_empty_selected_miss_even_on_a_tied_clock() {
        let (early, tip, fixed, deposits) = sample(94);
        let mut closing = Closing::default();
        closing.retain_cuts(&tip, &deposits, fixed, (h(1), h(2)), false).unwrap();
        let cut = &closing.edges[&fixed.fixed.block].inventories[&tip.times.claim];
        let lock = &closing.edges[&fixed.lock.unwrap().block].inventories[&tip.times.claim];
        assert_eq!(cut.publication.as_ref().unwrap().1, h(1));
        assert_eq!(lock.publication.as_ref().unwrap().1, h(2));
        cut.check(fixed.fixed, &early, &Accounts::new()).unwrap();
        let prefix = tip.service_inventory_id(Some((fixed.fixed.block, fixed.fixed.ms))).unwrap();
        assert_eq!(early.service_inventory_id(None).unwrap(), prefix);
        assert_ne!(tip.service_inventory_id(None).unwrap(), prefix);
        let (sibling, _, _, _) = sample(93);
        assert!(cut.check(fixed.fixed, &sibling, &money::derive(&sibling).unwrap()).is_err());
        assert!(closing.finish().is_err());
    }

    #[test]
    fn funded_floor_keeps_only_the_later_lock_and_its_provider_inventory() {
        let (early, tip, fixed, deposits) = sample(93);
        let prior = Selected {
            claim: tip.times.claim,
            reservation: h(70),
            original: Observed { block: tip.times.original, daa: 1, ms: 1 },
            work: h(71),
            g14: None,
            certificate: None,
            adverse: None,
            missed: Some((fixed.fixed, fixed.terminal)),
            locked: None,
        };
        let lock = fixed.lock.unwrap();
        let pending = court::FailureRecord { lock: None, ..fixed };
        assert_eq!(retained_failure(&prior, Some(pending)).unwrap(), None);
        assert_eq!(retained_failure(&prior, Some(fixed)).unwrap(), Some(fixed));
        assert!(retained_failure(&prior, None).is_err());
        assert!(retained_failure(&prior, Some(court::FailureRecord { terminal: Failure::NotCertified, ..fixed })).is_err());
        assert_eq!(retained_failure(&Selected { locked: Some(lock), ..prior }, Some(fixed)).unwrap(), None);
        let combined = court::FailureRecord { fixed: lock, pending_at_cut: fixed.inconclusive_at_lock, ..fixed };
        let before = Selected { missed: None, ..prior };
        assert_eq!(retained_failure(&before, Some(combined)).unwrap(), Some(combined));
        let split = Selected { missed: Some((lock, fixed.terminal)), ..before };
        assert!(retained_failure(&split, Some(combined)).is_err());
        assert_eq!(retained_failure(&Selected { locked: Some(lock), ..split }, Some(combined)).unwrap(), None);

        let mut closing = Closing::default();
        closing.retain_cuts(&tip, &deposits, fixed, (h(1), h(2)), prior.missed.is_some()).unwrap();
        assert_eq!(closing.edges.len(), 1);
        assert!(closing.plans.is_empty());
        let edge = &closing.edges[&lock.block];
        assert!(edge.locks.is_empty() && edge.batches.is_empty());
        let end = &edge.inventories[&prior.claim];
        assert_eq!(end.publication.as_ref().unwrap().1, h(2));
        end.check(lock, &tip, &money::derive(&tip).unwrap()).unwrap();
        assert!(end.check(lock, &tip, &money::derive(&early).unwrap()).is_err());
        assert!(closing.finish().is_err());
    }

    #[test]
    fn mixed_grant_reopens_the_original_payee_and_every_held_share_on_the_quiet_lock() {
        let (early, tip, fixed, deposits) = sample(93);
        let miss = Inventory::capture(&tip, &deposits, fixed, false, h(1)).unwrap();
        miss.check(fixed.fixed, &early, &money::derive(&early).unwrap()).unwrap();
        let prefix = tip.service_inventory_id(Some((fixed.fixed.block, fixed.fixed.ms))).unwrap();
        assert_eq!(early.service_inventory_id(None).unwrap(), prefix);
        let mut other = early.clone();
        other.entries.values_mut().next().unwrap().parts[0].fee_recipient = h(600);
        assert!(miss.check(fixed.fixed, &other, &money::derive(&other).unwrap()).is_err());
        let lock = fixed.lock.unwrap();
        let end = Inventory::capture(&tip, &deposits, fixed, true, h(2)).unwrap();
        let mut balances = money::derive(&tip).unwrap();
        end.check(lock, &tip, &balances).unwrap();
        assert!(miss.check(fixed.fixed, &tip, &balances).is_err());
        let reserves = &mut balances.get_mut(&h(23)).unwrap().storage;
        let amount = reserves.remove(&h(31)).unwrap();
        reserves.insert(h(55), amount);
        assert!(end.check(lock, &tip, &balances).is_err());
        let mut sibling = tip.clone();
        let entry = sibling.entries.values_mut().next().unwrap();
        entry.start.refund = h(101);
        sibling.releases.values_mut().next().unwrap().refund = h(101);
        assert!(end.check(lock, &sibling, &money::derive(&sibling).unwrap()).is_err());
    }
}
