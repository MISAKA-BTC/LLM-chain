//! Original failure and first lock are independent observations. At L
//! even an idle, already released docket can have different paid amounts.
//! Use the native cursor edge, never the most recent filing or tip clock.
use super::*;
use crate::api::CourtServiceCutV3;
use court::settlement::{
    Disposition, Plan, Prior,
    history::{BookedServices, Input, ServiceBatch},
};
use missed::AtCut;
mod inventory;

#[derive(Default)]
pub(super) struct Closing {
    edges: BTreeMap<Hash64, Boundary>,
    plans: BTreeMap<Hash64, AtFailure>,
    lock: Option<CourtServiceCutV3>,
    display: BTreeMap<usize, CourtSourcePaymentV3>,
}

struct Boundary {
    at: Observed,
    // The last legal parent is T_pub for a miss, L-1 for a lock.
    // Several claims with different deadlines can share one edge.
    last_parent_ms: u64,
    locks: Vec<Hash64>,
    batches: Vec<Hash64>,
    inventories: BTreeMap<Hash64, inventory::Inventory>,
    checked: bool,
}

// Empty books need no per-source counters, but each distinct cut keeps
// the full publication and scope until its selected child is reopened.
pub(super) fn empty_cut_bytes(fixed: court::FailureRecord) -> u64 {
    use crate::palw_native_resource_v1::btree_node_envelope_bytes_v1 as node;
    let cuts = 1 + u64::from(fixed.lock.is_some_and(|lock| lock != fixed.fixed));
    cuts * (node::<Hash64, Boundary>() + node::<Hash64, inventory::Inventory>()) as u64
}

impl Boundary {
    fn check_parent(&self, previous: Observed) -> io::Result<()> {
        if previous.ms > self.last_parent_ms || previous.block == self.at.block || !self.at.follows(previous) {
            return Err(invalid());
        }
        Ok(())
    }
}

// Original signed order and authenticated first-cut membership. A later
// deposit can appear in the current ledger without appearing here.
struct AtFailure {
    booked: BTreeSet<Hash64>,
    scope: court::Scope,
    publication: Publications,
    plan: Plan,
    fixed: court::FailureRecord,
    prior: BTreeMap<Hash64, Prior>,
    before_ms: Option<u64>,
    deferred: Option<Deferred>,
}

struct Deferred {
    booked: BTreeSet<Hash64>,
    prior: BTreeMap<Hash64, Prior>,
    before_ms: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Evidence {
    Complete(ServiceBatch),
    Mixed(BookedServices),
}

impl AtFailure {
    fn check_deferred(&self, deferred: &Deferred) -> io::Result<BookedServices> {
        let lock = self.fixed.lock.ok_or_else(invalid)?;
        let mut p = self.publication.clone();
        p.clock = deferred.before_ms.ok_or_else(invalid)?;
        if self.fixed.inconclusive_at_lock == 0 || lock == self.fixed.fixed || !self.booked.is_subset(&deferred.booked) {
            return Err(invalid());
        }
        liability::check_prior_cut(&self.fixed, lock, p.clock, p.failure, p.limits)?;
        let input = Input {
            scope: self.scope,
            plan: &self.plan,
            sources: &self.plan.variants[0],
            publication: &p,
            case: Hash64::default(),
            generation: 0,
            point: Position { block: lock.block, ms: lock.ms, group: u32::MAX, order: u32::MAX },
            prior: &deferred.prior,
            unresolved: true,
        };
        input.deferred_bookings(&deferred.booked, self.fixed.terminal)
    }

    fn finish(self) -> io::Result<Option<Evidence>> {
        if let Some(deferred) = &self.deferred {
            self.check_deferred(deferred)?;
            // The first valid First may have arrived after publication
            // failed. Do not backdate its receipt into the empty batch.
            if self.booked.is_empty() {
                if !self.prior.is_empty() {
                    return Err(invalid());
                }
                liability::check_prior_cut(
                    &self.fixed,
                    self.fixed.fixed,
                    self.before_ms.ok_or_else(invalid)?,
                    None,
                    self.publication.limits,
                )?;
                return Ok(None);
            }
        }
        self.check().map(Some)
    }

    fn check(mut self) -> io::Result<Evidence> {
        let cut = self.fixed.fixed;
        let previous = self.before_ms.ok_or_else(invalid)?;
        let l = self.publication.limits;
        if match self.fixed.terminal {
            Failure::Inconclusive => previous >= l.lock_ms || cut.ms < l.lock_ms || self.fixed.lock != Some(cut),
            _ => previous > l.publication_ms || cut.ms <= l.publication_ms,
        } {
            return Err(invalid());
        }
        self.publication.clock = previous;
        self.publication.failure = None;
        let input = Input {
            scope: self.scope,
            plan: &self.plan,
            sources: &self.plan.variants[0],
            publication: &self.publication,
            case: Hash64::default(),
            generation: 0,
            point: Position { block: cut.block, ms: cut.ms, group: u32::MAX, order: u32::MAX },
            prior: &self.prior,
            unresolved: self.fixed.pending_at_cut != 0,
        };
        if self.booked.len() != input.sources.len() {
            return input.first_bookings(&self.booked, self.fixed.terminal).map(Evidence::Mixed);
        }
        if self.prior.keys().ne(self.booked.iter()) {
            return Err(invalid());
        }
        let (after, rows) = input.derive()?.ok_or_else(invalid)?;
        if after.failure != Some(self.fixed.terminal) || rows.len() != input.sources.len() {
            return Err(invalid());
        }
        for (r, source) in rows.iter().zip(input.sources) {
            let p = self.prior.get(&source.id).ok_or_else(invalid)?;
            if r.source != *source || r.prior != *p || r.result != (Disposition { carried: p.other_obligations, ..Default::default() })
            {
                return Err(invalid());
            }
        }
        ServiceBatch::from_receipts(&self.plan, &rows).map(Evidence::Complete)
    }
}

fn empty(block: Hash64) -> CourtServiceCutV3 {
    CourtServiceCutV3 { block, sources: 0, paid: 0, queued: 0, visible: Vec::new() }
}

// A missed publication can predate the checkpoint and still acquire
// a later lock. Distinguish the two observations by selected identity,
// including the case where a single block crossed both deadlines.
pub(super) fn retained_failure(prior: &Selected, failure: Option<court::FailureRecord>) -> io::Result<Option<court::FailureRecord>> {
    if prior.missed.is_some_and(|miss| failure.is_none_or(|f| (f.fixed, f.terminal) != miss))
        || prior.locked.is_some() && failure.is_some_and(|f| f.lock != prior.locked)
    {
        return Err(invalid());
    }
    if prior.locked.is_some() {
        return Ok(None);
    }
    if prior.missed.is_some() {
        let f = failure.ok_or_else(invalid)?;
        if f.lock == Some(f.fixed) {
            return Err(invalid());
        }
        if f.lock.is_none() {
            return Ok(None);
        }
    }
    Ok(failure)
}

impl CourtPaymentAuditV3 {
    pub(super) fn prepare_cuts(
        &mut self,
        book: &Book,
        records: &[Carrier],
        contract: &Contract,
        fixed: court::FailureRecord,
        prior_miss: bool,
    ) -> io::Result<()> {
        let claim = book.times.claim;
        let at_lock = fixed.terminal == Failure::Inconclusive;
        if book.scope != contract.scope
            || book.times.limits != contract.limits
            || at_lock && (fixed.lock != Some(fixed.fixed) || book.times.economic.is_none() || fixed.pending_at_cut == 0)
            || !at_lock && book.times.failure != Some(fixed.terminal)
            || fixed.lock.is_some_and(|lock| !lock.follows(fixed.fixed))
        {
            return Err(invalid());
        }
        // Mixed grants use the same signed inventory and the same
        // deposit checks as an all-service close. Reserve temporary
        // encoding and ID-index space for the unbooked sources too.
        let width = borsh::object_length(&contract.failure)? as u64;
        let scratch = (contract.sources.len() as u64).checked_mul(256).and_then(|n| n.checked_add(width)).ok_or_else(invalid)?;
        let _temporary = reserve_native_pending_requests_v1(scratch).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let mut deposits = book.failure_deposits(&contract.sources, &contract.failure, fixed)?;
        let carriers = receipts::cut_carriers(book, records, &deposits)?;
        self.closing.retain_cuts(book, &deposits, fixed, carriers, prior_miss)?;
        // The retained walk verifies actual child balances, carrier
        // prefixes and funding cuts. It cannot classify pre-floor debt
        // as paid or pending, or produce a complete settlement batch.
        if self.pinned {
            return Ok(());
        }
        let limits = book.times.limits;
        let mut booked = BTreeSet::new();
        let last_before_lock = limits.lock_ms.checked_sub(1).ok_or_else(invalid)?;
        for &grant in &contract.sources {
            let source = grant.id;
            let Some(history) = deposits.remove(&source) else { continue };
            let origin = self.sources.get_mut(&source).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            if origin.deposit != history.current {
                return Err(invalid());
            }
            if let Some(d) = history.at_failure {
                if !booked.insert(source) {
                    return Err(invalid());
                }
                if !at_lock {
                    origin.miss = Some(AtCut::new(fixed.fixed.block, d, grant));
                }
            }
            if let Some(lock) = fixed.lock {
                origin.lock = Some(AtCut::new(lock.block, history.at_lock.ok_or_else(invalid)?, grant));
                self.closing.boundary(lock, last_before_lock)?.locks.push(source);
            }
        }
        if !deposits.is_empty() {
            return Err(invalid());
        }
        let deferred = fixed.lock.filter(|lock| {
            *lock != fixed.fixed
                && fixed.inconclusive_at_lock != 0
                && !book.spent.is_empty()
                && contract.sources.iter().any(|s| s.asset == court::settlement::Asset::Bond)
        });
        if !booked.is_empty() || deferred.is_some() {
            // The retained audit lease is sized by actual deposits. Charge
            // the additional mixed schedule through completion, not just
            // while decoding this registration.
            let extra = if booked.len() != contract.sources.len() {
                let mut bytes = scratch;
                if deferred.is_some() {
                    use crate::palw_native_resource_v1::btree_node_envelope_bytes_v1 as node;
                    let unit = node::<Hash64, Prior>() + node::<Hash64, ()>();
                    bytes = book.spent.len().checked_mul(unit).and_then(|n| bytes.checked_add(n as u64)).ok_or_else(invalid)?;
                }
                reserve_native_pending_requests_v1(bytes).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?
            } else {
                None
            };
            let plan = AtFailure {
                booked,
                scope: book.scope,
                publication: book.times.clone(),
                plan: contract.failure.clone(),
                fixed,
                prior: BTreeMap::new(),
                before_ms: None,
                deferred: deferred.map(|_| Deferred { booked: book.spent.clone(), prior: BTreeMap::new(), before_ms: None }),
            };
            if self.closing.plans.insert(claim, plan).is_some() {
                return Err(invalid());
            }
            if let Some(lease) = extra {
                lease.materialized_v1();
                self.leases.push(lease);
            }
            let last = if at_lock { last_before_lock } else { limits.publication_ms };
            self.closing.boundary(fixed.fixed, last)?.batches.push(claim);
            if let Some(lock) = deferred {
                self.closing.boundary(lock, last_before_lock)?.batches.push(claim);
            }
        }
        if self.requested == Some(claim) && !book.entries.is_empty() {
            self.at_miss = (!at_lock).then(|| empty(fixed.fixed.block));
            self.closing.lock = fixed.lock.map(|at| empty(at.block));
        }
        Ok(())
    }
}

impl Closing {
    fn boundary(&mut self, at: Observed, last_parent_ms: u64) -> io::Result<&mut Boundary> {
        if at.ms <= last_parent_ms {
            return Err(invalid());
        }
        self.insert_boundary(at, last_parent_ms)
    }

    fn insert_boundary(&mut self, at: Observed, last_parent_ms: u64) -> io::Result<&mut Boundary> {
        let b = self.edges.entry(at.block).or_insert_with(|| Boundary {
            at,
            last_parent_ms,
            locks: vec![],
            batches: vec![],
            inventories: BTreeMap::new(),
            checked: false,
        });
        if b.at != at {
            return Err(invalid());
        }
        b.last_parent_ms = b.last_parent_ms.min(last_parent_ms);
        Ok(b)
    }

    pub(super) fn cross(
        &mut self,
        point: &Point,
        entries: &[Entry],
        edge: u64,
        sources: &mut BTreeMap<Hash64, Origin>,
    ) -> io::Result<()> {
        let Some(boundary) = self.edges.get(&point.block) else { return Ok(()) };
        if !boundary.checked {
            return Err(invalid());
        }
        let previous = clocks::previous(entries, point, boundary.at)?;
        boundary.check_parent(previous)?;
        let boundary = self.edges.remove(&point.block).ok_or_else(invalid)?;
        for claim in boundary.batches {
            let batch = self.plans.get_mut(&claim).ok_or_else(invalid)?;
            let before = if batch.fixed.fixed == boundary.at {
                &mut batch.before_ms
            } else {
                if batch.fixed.lock != Some(boundary.at) {
                    return Err(invalid());
                }
                &mut batch.deferred.as_mut().ok_or_else(invalid)?.before_ms
            };
            if before.replace(previous.ms).is_some() {
                return Err(invalid());
            }
        }
        for id in boundary.locks {
            let s = sources.get_mut(&id).ok_or_else(invalid)?;
            // A released source has no new credits after the original L.
            // Its outstanding row can still drain at any later edge.
            if s.paid != 0 || s.queued != 0 {
                return Err(invalid());
            }
            s.lock.as_mut().ok_or_else(invalid)?.mark_lock(point.block, edge, s.deposit.due)?;
        }
        Ok(())
    }

    pub(super) fn complete(&mut self, id: Hash64, s: &Origin, index: Option<usize>) -> io::Result<()> {
        if let Some(batch) = self.plans.get_mut(&s.claim) {
            if let Some(deferred) = &mut batch.deferred {
                let lock = s.lock.as_ref().ok_or_else(invalid)?;
                if !deferred.booked.contains(&id) || deferred.prior.insert(id, lock.prior(id, s.paid)?).is_some() {
                    return Err(invalid());
                }
            }
            let chosen = if batch.fixed.terminal == Failure::Inconclusive { &s.lock } else { &s.miss };
            if chosen.is_some() != batch.booked.contains(&id) {
                return Err(invalid());
            }
            if let Some(cut) = chosen
                && batch.prior.insert(id, cut.prior(id, s.paid)?).is_some()
            {
                return Err(invalid());
            }
        }
        if let Some(lock) = &s.lock {
            let line = lock.finish(id, s.paid)?;
            if let Some(miss) = &s.miss {
                let early = miss.finish(id, s.paid)?;
                if early.paid > line.paid || early.paid.checked_add(early.queued).ok_or_else(invalid)? > s.deposit.due {
                    return Err(invalid());
                }
            }
            if let Some(summary) = &mut self.lock {
                summary.sources = summary.sources.checked_add(1).ok_or_else(invalid)?;
                summary.paid = summary.paid.checked_add(u128::from(line.paid)).ok_or_else(invalid)?;
                summary.queued = summary.queued.checked_add(u128::from(line.queued)).ok_or_else(invalid)?;
                if let Some(i) = index
                    && self.display.insert(i, line).is_some()
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    pub(super) fn report(&mut self, count: u64, displayed: usize) -> io::Result<Option<CourtServiceCutV3>> {
        let Some(mut lock) = self.lock.take() else { return Ok(None) };
        if lock.sources != count || self.display.len() != displayed || self.display.keys().copied().ne(0..displayed) {
            return Err(invalid());
        }
        lock.visible = std::mem::take(&mut self.display).into_values().collect();
        Ok(Some(lock))
    }

    pub(super) fn take_batch(&mut self, claim: Hash64) -> io::Result<Option<Evidence>> {
        if !self.edges.is_empty() || self.plans.keys().any(|id| *id != claim) {
            return Err(invalid());
        }
        self.plans.remove(&claim).map_or(Ok(None), AtFailure::finish)
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if !self.edges.is_empty() {
            return Err(invalid());
        }
        for batch in self.plans.into_values() {
            batch.finish()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use court::{
        settlement::{Asset, Source},
        upload::DepositAtCut,
    };

    fn grant(n: u64) -> Source {
        let h = Hash64::from_u64_word;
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
    fn published_claim_reopens_all_original_service_debits_at_the_first_inconclusive_lock() {
        let h = Hash64::from_u64_word;
        let (b, _) = court::upload::test_filing_prefix();
        let plan = Plan { variants: std::array::from_fn(|_| vec![grant(80), grant(23)]) };
        let mut scope = b.scope;
        scope.funding = court::hash(court::TAG, &plan.variants[0]).unwrap();
        scope.failure_plan = court::hash(court::TAG, &plan).unwrap();
        let at = Observed { block: h(92), daa: 12, ms: b.times.limits.lock_ms };
        let batch = || AtFailure {
            booked: [h(23), h(80)].into(),
            scope,
            publication: b.times.clone(),
            plan: plan.clone(),
            fixed: court::FailureRecord {
                fixed: at,
                lock: Some(at),
                terminal: Failure::Inconclusive,
                native_fees_at_cut: 0,
                native_fees_after_cut: 0,
                pending_at_cut: 1,
                inconclusive_at_lock: 1,
                adverse_after_cut: false,
            },
            prior: BTreeMap::from([
                (h(23), Prior { paid: 10, credited: 5, burned: 10, other_obligations: 5, ..Default::default() }),
                (h(80), Prior { paid: 0, credited: 15, burned: 10, other_obligations: 5, ..Default::default() }),
            ]),
            before_ms: Some(at.ms - 1),
            deferred: None,
        };
        let full = |b: AtFailure| match b.check().unwrap() {
            Evidence::Complete(c) => c,
            _ => panic!("expected full batch"),
        };
        let first = full(batch());
        assert_eq!(first.paid, [0, 10]);
        assert_eq!(first.block, at.block);
        assert_eq!(first, full(batch()));
        let mut swapped = batch();
        let a = swapped.prior[&h(23)];
        let b = swapped.prior[&h(80)];
        swapped.prior.insert(h(23), b);
        swapped.prior.insert(h(80), a);
        assert_ne!(first.digest, full(swapped).digest);
        let mut later = batch();
        later.fixed.fixed.block = h(95);
        later.fixed.lock = Some(later.fixed.fixed);
        assert_ne!(first.digest, full(later).digest);
        let mixed = || {
            let mut b = batch();
            for v in &mut b.plan.variants {
                v.insert(1, Source { asset: Asset::Principal, ..grant(72) });
            }
            b.scope.funding = court::hash(court::TAG, &b.plan.variants[0]).unwrap();
            b.scope.failure_plan = court::hash(court::TAG, &b.plan).unwrap();
            b
        };
        let Evidence::Mixed(partial) = mixed().check().unwrap() else { panic!("unbooked principal") };
        assert_eq!(partial.paid, first.paid);
        assert_ne!(partial.digest, first.digest);
        assert_eq!(partial.signed, 3);
        let mut torn = mixed();
        torn.prior.remove(&h(23));
        assert!(torn.check().is_err());
        let mut wrong = batch();
        wrong.prior.remove(&h(23));
        assert!(wrong.check().is_err());
        let mut wrong = batch();
        wrong.prior.get_mut(&h(80)).unwrap().credited -= 1;
        assert!(wrong.check().is_err());
        let mut wrong = batch();
        wrong.before_ms = None;
        assert!(wrong.check().is_err());
        let mut wrong = batch();
        wrong.before_ms = Some(at.ms);
        assert!(wrong.check().is_err());
        let mut wrong = batch();
        wrong.plan.variants.iter_mut().for_each(|v| v.reverse());
        assert!(wrong.check().is_err());
    }

    #[test]
    fn deferred_bond_includes_a_late_first_at_lock_without_rewriting_the_failed_publication() {
        let h = Hash64::from_u64_word;
        let (b, _) = court::upload::test_filing_at(Some(Position { block: h(94), ms: 2001, group: 0, order: 1 }));
        let sources = vec![grant(80), Source { asset: Asset::Bond, ..grant(72) }, grant(23)];
        let plan = Plan { variants: std::array::from_fn(|_| sources.clone()) };
        let mut scope = b.scope;
        scope.funding = court::hash(court::TAG, &sources).unwrap();
        scope.failure_plan = court::hash(court::TAG, &plan).unwrap();
        let lock = Observed { block: h(99), daa: 12, ms: b.times.limits.lock_ms };
        let fixed = court::FailureRecord {
            fixed: Observed { block: h(93), daa: 8, ms: 2001 },
            terminal: Failure::CertifiedUnsettled,
            lock: Some(lock),
            native_fees_at_cut: 0,
            native_fees_after_cut: 0,
            pending_at_cut: 1,
            inconclusive_at_lock: 1,
            adverse_after_cut: false,
        };
        let at_lock = || Deferred {
            booked: [h(23), h(80)].into(),
            prior: BTreeMap::from([
                (h(23), Prior::dedicated(30, 10, 5, 15, 10, 5).unwrap()),
                (h(80), Prior::dedicated(30, 10, 5, 15, 5, 10).unwrap()),
            ]),
            before_ms: Some(lock.ms - 1),
        };
        let batch = || AtFailure {
            booked: [h(80)].into(),
            scope,
            publication: b.times.clone(),
            plan: plan.clone(),
            fixed,
            prior: BTreeMap::from([(h(80), Prior::dedicated(30, 10, 15, 5, 0, 5).unwrap())]),
            before_ms: Some(b.times.limits.publication_ms),
            deferred: Some(at_lock()),
        };
        let late = batch().check_deferred(&at_lock()).unwrap();
        assert_eq!((late.block, late.paid), (lock.block, vec![5, 10]));
        let Evidence::Mixed(early) = batch().finish().unwrap().unwrap() else { panic!("missing original deposit") };
        assert_eq!((early.block, early.paid), (fixed.fixed.block, vec![0]));
        let mut empty = batch();
        empty.booked.clear();
        empty.prior.clear();
        assert!(empty.finish().unwrap().is_none());
        let mut torn = at_lock();
        torn.prior.remove(&h(23));
        assert!(batch().check_deferred(&torn).is_err());
        let mut wrong = at_lock();
        wrong.before_ms = Some(lock.ms);
        assert!(batch().check_deferred(&wrong).is_err());
        let mut paid = at_lock();
        paid.prior.insert(h(72), Prior::default());
        assert!(batch().check_deferred(&paid).is_err());
    }

    #[test]
    fn quiet_lock_separates_a_later_coinbase_from_a_delivery_paid_after_the_miss() {
        let h = Hash64::from_u64_word;
        let mut closing = Closing { lock: Some(empty(h(9))), ..Default::default() };
        let d = DepositAtCut { opening: 30, burned: 10, due: 15, parts: 1, held: 5, released: true };
        let mut miss = AtCut::new(h(3), DepositAtCut { due: 5, held: 15, released: false, ..d }, grant(23));
        let mut lock = AtCut::new(h(9), d, grant(23));
        let balance = ServiceBalance {
            opening: 30,
            occupation_burn: 10,
            held: 15,
            delivery: vec![(Position { block: h(1), ms: 2, group: 1, order: 0 }, h(5), 5)],
            ..Default::default()
        };
        miss.check(h(3), 6, &balance, Some(5)).unwrap();
        miss.credit(Some(4), 5).unwrap();
        assert!(lock.mark_lock(h(10), 2, 15).is_err());
        lock.mark_lock(h(9), 2, 15).unwrap();
        assert!(lock.mark_lock(h(9), 3, 15).is_err());
        lock.credit(Some(1), 10).unwrap();
        lock.credit(Some(4), 5).unwrap();
        let source = Origin { claim: h(4), deposit: d, miss: Some(miss), lock: Some(lock), paid: 15, queued: 0 };
        closing.complete(h(23), &source, Some(0)).unwrap();
        let report = closing.report(1, 1).unwrap().unwrap();
        assert_eq!((report.paid, report.queued), (5, 10));
        assert_eq!(report.visible[0].source, h(23));
        closing.boundary(Observed { block: h(9), daa: 4, ms: 10 }, 9).unwrap();
        assert!(closing.finish().is_err());
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    #[test]
    fn a_late_original_can_share_a_tied_clock_but_never_move_an_existing_claim_boundary() {
        let at = Observed { block: Hash64::from_u64_word(31), daa: 9, ms: 200 };
        let parent = Observed { block: Hash64::from_u64_word(30), daa: 9, ms: 200 };
        let mut closing = Closing::default();
        closing.insert_boundary(at, at.ms).unwrap().check_parent(parent).unwrap();
        closing.boundary(at, 199).unwrap();
        assert!(closing.insert_boundary(at, at.ms).unwrap().check_parent(parent).is_err());
    }

    #[test]
    fn mixed_sources_and_a_quiet_lock_share_only_the_first_crossing_parent() {
        let h = Hash64::from_u64_word;
        let at = Observed { block: h(19), daa: 20, ms: 200 };
        let parent = |ms| Observed { block: h(18), daa: 19, ms };
        for (one, two) in [(199, 100), (100, 199)] {
            let mut closing = Closing::default();
            // No complete batch: the contract also contains an unsettled
            // grant. A single recorded deposit still fixes the boundary.
            closing.boundary(at, one).unwrap();
            let edge = closing.boundary(at, two).unwrap();
            assert!(edge.batches.is_empty());
            edge.check_parent(parent(100)).unwrap();
            assert!(edge.check_parent(parent(101)).is_err());
            assert!(edge.check_parent(parent(199)).is_err());
            assert!(closing.boundary(Observed { ms: 201, ..at }, 100).is_err());
            assert!(closing.finish().is_err());
        }
        let mut only_lock = Closing::default();
        assert!(only_lock.boundary(at, 200).is_err());
        let lock = only_lock.boundary(at, 199).unwrap();
        lock.check_parent(parent(199)).unwrap();
        assert!(lock.check_parent(parent(200)).is_err());
        assert!(lock.check_parent(Observed { block: at.block, ..parent(199) }).is_err());
    }
}
