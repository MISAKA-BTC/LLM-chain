//! Selected failure receipts, RFC-0009 §15.5 and RFC-0012 §12.1.
//! The input is rebuilt from the selected pre-sweep originals, never from
//! the receipt being imported. No database or independent spending authority.
use super::*;

/// One selection update, after recording timely decisions and actual payments.
/// An unavailable original is an error at the reader, never an empty prior.
pub struct Input<'a> {
    pub scope: Scope,
    pub plan: &'a Plan,
    pub sources: &'a [Source],
    pub publication: &'a Publications,
    pub case: Hash64,
    pub generation: u64,
    pub point: Position,
    pub prior: &'a BTreeMap<Hash64, Prior>,
    pub unresolved: bool,
}

impl Input<'_> {
    /// Recompute the first terminal transition. The clock may jump from
    /// publication straight past lock; retain the original failure class.
    pub fn derive(&self) -> io::Result<Option<(Publications, Vec<Receipt>)>> {
        if self.prior.len() != self.sources.len() || self.sources.iter().any(|v| !self.prior.contains_key(&v.id)) {
            return Err(invalid());
        }
        let Some((next, terminal)) = self.transition()? else { return Ok(None) };
        if self.unresolved && self.point.ms < next.limits.lock_ms && self.sources.iter().any(|s| s.asset == Asset::Bond) {
            // The publication outcome alone cannot release an unresolved lot.
            return Err(invalid());
        }
        let rows =
            self.plan.close(self.scope, next.claim, self.case, self.generation, self.point, terminal, self.prior, &BTreeSet::new())?;
        Ok(Some((next, rows)))
    }

    fn transition(&self) -> io::Result<Option<(Publications, Failure)>> {
        let mut next = self.publication.clone();
        let s = self.scope;
        next.check()?;
        self.plan.check(self.sources)?;
        if !nonzero(&[
            s.network,
            s.genesis,
            s.profile,
            s.job,
            s.contract,
            s.rules,
            s.input,
            s.manifest,
            s.violations,
            s.verifier,
            s.reservation,
            s.funding,
            s.suppliers,
            s.failure_plan,
            next.claim,
            next.original,
            next.lease,
            self.point.block,
        ]) || next.manifest != s.manifest
            || next.lease != s.suppliers
            || hash(TAG, &self.sources)? != s.funding
            || hash(TAG, self.plan)? != s.failure_plan
            || self.point.ms < next.clock
            || next.clock < next.limits.exec_ms
            || ((self.case == Hash64::default()) != (self.generation == 0))
        {
            return Err(invalid());
        }
        // A failed publication may already be recorded while a timely
        // duty still prevents release. At the first crossing of L only,
        // derive the deferred batch under that original failure class.
        // The source index below still rejects any prior consumption.
        let deferred = self.unresolved
            && next.clock < next.limits.lock_ms
            && self.point.ms >= next.limits.lock_ms
            && self.sources.iter().any(|s| s.asset == Asset::Bond);
        if next.failure.is_some() && !deferred {
            return Ok(None);
        }
        // A later update cannot retroactively decide that a previously
        // successful publication was unresolved at its original lock.
        // An already recorded failure returned above remains a no-op.
        if next.failure.is_none() && next.clock >= next.limits.lock_ms && self.unresolved {
            return Err(invalid());
        }
        if next.g14.is_some_and(|w| !self.point.follows(w.origin))
            || next.certified.is_some_and(|(_, at)| !self.point.follows(at))
            || next.economic.is_some_and(|w| !self.point.follows(w.origin))
        {
            return Err(invalid());
        }
        let Some(terminal) = next.sweep(self.point.ms, self.unresolved)? else { return Ok(None) };
        Ok(Some((next, terminal)))
    }

    /// Reconcile the service side of a deferred, mixed bond close. The
    /// first failure stays fixed. This includes deposits accepted after
    /// that failure and never yields a second spendable service receipt.
    pub(crate) fn deferred_bookings(&self, booked: &BTreeSet<Hash64>, why: Failure) -> io::Result<BookedServices> {
        if self.publication.failure != Some(why) || why == Failure::Inconclusive {
            return Err(invalid());
        }
        let (next, terminal) = self.transition()?.ok_or_else(invalid)?;
        if terminal != why || next.failure != Some(why) {
            return Err(invalid());
        }
        BookedServices::rebuild(self.plan, self.scope, next.claim, self.point, terminal, booked, self.prior).map(|(b, _)| b)
    }

    /// Check the actual first crossing even when an outstanding bond
    /// prevents an entire-plan close. Never insert a partial batch in Index.
    pub(crate) fn first_bookings(&self, booked: &BTreeSet<Hash64>, why: Failure) -> io::Result<BookedServices> {
        let p = self.publication;
        if p.failure.is_some()
            || self.case != Hash64::default()
            || self.generation != 0
            || match why {
                Failure::Inconclusive => p.clock >= p.limits.lock_ms || self.point.ms < p.limits.lock_ms || p.economic.is_none(),
                _ => p.clock > p.limits.publication_ms || self.point.ms <= p.limits.publication_ms,
            }
        {
            return Err(invalid());
        }
        let (next, terminal) = self.transition()?.ok_or_else(invalid)?;
        if terminal != why || next.failure != Some(why) {
            return Err(invalid());
        }
        BookedServices::rebuild(self.plan, self.scope, next.claim, self.point, terminal, booked, self.prior).map(|(b, _)| b)
    }
}

/// Only the dedicated accounts in a mixed inventory. These are observations
/// of already committed deposits, never spendable terminal receipts. No
/// placeholder Priors or dispositions are constructed for missing sources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookedServices {
    pub block: Hash64,
    pub digest: Hash64,
    pub signed: u64,
    pub paid: Vec<u64>,
}

impl BookedServices {
    /// The caller independently obtains booked from the original selected
    /// First records. The paid split comes from the physical payout walk.
    pub fn rebuild(
        plan: &Plan,
        scope: Scope,
        claim: Hash64,
        at: Position,
        why: Failure,
        booked: &BTreeSet<Hash64>,
        prior: &BTreeMap<Hash64, Prior>,
    ) -> io::Result<(Self, Vec<(Hash64, Hash64)>)> {
        let signed = &plan.variants[why as usize];
        plan.check(signed)?;
        if booked.is_empty()
            || booked.len() >= signed.len()
            || booked.len() != prior.len()
            || !nonzero(&[scope.network, scope.genesis, scope.contract, scope.suppliers, claim, at.block])
            || at.group != u32::MAX
            || at.order != u32::MAX
            || hash(TAG, signed)? != scope.funding
            || hash(TAG, plan)? != scope.failure_plan
        {
            return Err(invalid());
        }
        let mut ids = Vec::with_capacity(booked.len());
        let mut paid = Vec::with_capacity(booked.len());
        for grant in signed.iter().filter(|s| booked.contains(&s.id)) {
            let p = *prior.get(&grant.id).ok_or_else(invalid)?;
            if grant.asset != Asset::Service
                || p.burned == 0
                || (p.paid == 0 && p.credited == 0)
                || grant.close(p)? != (Disposition { carried: p.other_obligations, ..Default::default() })
            {
                return Err(invalid());
            }
            let id = hash(b"GC2CRT03/booked-service/v1", &(scope, claim, at, why, grant, p))?;
            ids.push((grant.id, id));
            paid.push(p.paid);
        }
        if ids.len() != booked.len() {
            return Err(invalid());
        }
        let digest = hash(b"GC2CRT03/booked-services/v1", &ids)?;
        Ok((Self { block: at.block, digest, signed: signed.len() as u64, paid }, ids))
    }
}

/// Read-only reconstruction at the first failure, in the order the
/// providers and payers signed. Never used as a debit or a release key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceBatch {
    pub block: Hash64,
    pub digest: Hash64,
    pub paid: Vec<u64>,
}

impl ServiceBatch {
    /// Require an entire claim-level batch, including any non-displayed
    /// sources. Every unit must already be accounted for by the service
    /// ledger. In particular, there must be no second general refund.
    pub fn from_receipts(plan: &Plan, rows: &[Receipt]) -> io::Result<Self> {
        let first = rows.first().ok_or_else(invalid)?;
        let mut ids = Vec::with_capacity(rows.len());
        let mut paid = Vec::with_capacity(rows.len());
        let signed = &plan.variants[first.terminal as usize];
        plan.check(signed)?;
        if signed.len() != rows.len() || hash(TAG, signed)? != first.scope.funding || hash(TAG, plan)? != first.scope.failure_plan {
            return Err(invalid());
        }
        for (r, original) in rows.iter().zip(signed) {
            let p = r.prior;
            if r.scope != first.scope
                || r.claim != first.claim
                || r.terminal != first.terminal
                || r.position != first.position
                || r.position.group != u32::MAX
                || r.position.order != u32::MAX
                || r.case != Hash64::default()
                || r.generation != 0
                || !nonzero(&[r.position.block, r.claim, r.source.id])
                || r.source != *original
                || r.source.asset != Asset::Service
                || p.burned == 0
                || (p.paid == 0 && p.credited == 0)
                || r.result != (Disposition { carried: p.other_obligations, ..Default::default() })
                || r.source.close(p)? != r.result
                || r.id != r.computed_id()?
            {
                return Err(invalid());
            }
            ids.push(r.id);
            paid.push(p.paid);
        }
        Ok(Self { block: first.position.block, digest: hash(b"GC2CRT03/failure-receipts/v1", &ids)?, paid })
    }
}

/// Rebuild this index from the ordered selected prefix. A batch references
/// the same receipts as accounting, with no new independent balance.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Index {
    consumed: BTreeMap<Hash64, Hash64>,
    // Receipt IDs bind the final position, not the publication clock
    // before that update. Keep the exact reversible input in memory.
    tails: Vec<(Hash64, Publications, bool)>,
}

impl Index {
    pub fn get(&self, source: Hash64) -> Option<Hash64> {
        self.consumed.get(&source).copied()
    }

    /// Cold import, archived replay and ordinary append use identical checks.
    /// Validate every source and the entire batch before changing the index.
    pub fn apply(&mut self, selected: &Input<'_>, stored: &[Receipt]) -> io::Result<Publications> {
        let (after, expected) = selected.derive()?.ok_or_else(invalid)?;
        if stored != expected.as_slice() || expected.iter().any(|r| self.consumed.contains_key(&r.source.id)) {
            return Err(invalid());
        }
        let tail = expected.last().ok_or_else(invalid)?.id;
        for r in &expected {
            self.consumed.insert(r.source.id, r.id);
        }
        self.tails.push((tail, selected.publication.clone(), selected.unresolved));
        Ok(after)
    }

    pub fn undo(&mut self, selected: &Input<'_>, after: &Publications) -> io::Result<Publications> {
        let (expected, rows) = selected.derive()?.ok_or_else(invalid)?;
        if *after != expected
            || self.tails.last().is_none_or(|(tail, p, u)| {
                Some(*tail) != rows.last().map(|r| r.id) || p != selected.publication || *u != selected.unresolved
            })
            || rows.iter().any(|r| self.consumed.get(&r.source.id) != Some(&r.id))
        {
            return Err(invalid());
        }
        for r in &rows {
            self.consumed.remove(&r.source.id);
        }
        self.tails.pop();
        Ok(selected.publication.clone())
    }

    /// The selected reader supplies one item per required transition.
    /// Neither a short receipt stream nor an unreferenced tail is valid.
    pub fn restore<'a>(selected: impl IntoIterator<Item = Input<'a>>, stored: &[Vec<Receipt>]) -> io::Result<Self> {
        let mut index = Self::default();
        let mut batches = stored.iter();
        for input in selected {
            index.apply(&input, batches.next().ok_or_else(invalid)?)?;
        }
        if batches.next().is_some() {
            return Err(invalid());
        }
        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn point(ms: u64) -> Position {
        Position { block: id(ms), group: 1, order: 1, ms }
    }
    fn publication() -> Publications {
        let limits = Limits {
            exec_ms: 100,
            latest_g14_ms: 150,
            publication_ms: 200,
            lock_ms: 40_000_000,
            protected_until_ms: 42_000_000,
            retained_until_ms: 42_000_000,
            lease_until_ms: 42_000_000,
            parts: SplitFilingPolicy { from_daa: 0, cases_per_claim: 1, witness_bytes: 64, chunk_bytes: 64, min_fee_per_part: 1 },
            case_receipt_bytes: 1024,
            live_case_bytes: 1024,
            body_and_undo_bytes: 512,
            reserved_history: 100_000_000,
        };
        Publications {
            limits,
            claim: id(71),
            original: id(72),
            manifest: id(73),
            lease: id(74),
            g14: None,
            certified: None,
            economic: None,
            failure: None,
            clock: 100,
        }
    }
    fn source(n: u64, asset: Asset) -> Source {
        Source { id: id(n), asset, opening: 17, cap: 20, owner: id(4), recipient: id(5), currency: id(6), refund: id(7), burn: id(8) }
    }
    fn input<'a>(plan: &'a Plan, p: &'a Publications, prior: &'a BTreeMap<Hash64, Prior>) -> Input<'a> {
        let scope = Scope {
            network: id(1),
            genesis: id(2),
            profile: id(3),
            job: id(4),
            contract: id(5),
            rules: id(6),
            input: id(7),
            manifest: p.manifest,
            violations: id(9),
            verifier: id(10),
            reservation: id(11),
            funding: hash(TAG, &plan.variants[0]).unwrap(),
            suppliers: p.lease,
            failure_plan: hash(TAG, plan).unwrap(),
        };
        Input {
            scope,
            plan,
            sources: &plan.variants[0],
            publication: p,
            case: id(30),
            generation: 1,
            point: point(p.limits.lock_ms),
            prior,
            unresolved: true,
        }
    }

    #[test]
    fn mixed_bookings_keep_the_first_debits_without_closing_a_pending_bond_or_later_grant() {
        let p = publication();
        let mut grants = (100..=133).rev().map(|n| source(n, Asset::Service)).collect::<Vec<_>>();
        grants.insert(1, source(16, Asset::Principal));
        grants.insert(5, source(17, Asset::Bond));
        let plan = Plan { variants: std::array::from_fn(|_| grants.clone()) };
        let mut prior: BTreeMap<_, _> = (101..=133)
            .map(|n| (id(n), Prior { paid: 3, credited: 7, burned: 2, other_obligations: 5, ..Default::default() }))
            .collect();
        let booked = prior.keys().copied().collect::<BTreeSet<_>>();
        let read = |prior: &BTreeMap<_, _>, booked: &BTreeSet<_>| {
            let mut x = input(&plan, &p, prior);
            x.case = Hash64::default();
            x.generation = 0;
            x.point = Position { group: u32::MAX, order: u32::MAX, ..point(p.limits.publication_ms + 1) };
            assert!(x.derive().is_err());
            assert!(x.first_bookings(booked, Failure::Inconclusive).is_err());
            x.first_bookings(booked, Failure::NotCertified)
        };
        let first = read(&prior, &booked).unwrap();
        assert_eq!(first.signed, 36);
        assert_eq!(first.paid, vec![3; 33]);
        let last = prior.remove(&id(101)).unwrap();
        assert!(read(&prior, &booked).is_err());
        for other in [id(100), id(16), id(17), id(999)] {
            prior.insert(other, last);
            assert!(read(&prior, &booked).is_err());
            prior.remove(&other);
        }
        prior.insert(id(101), Prior { credited: 6, ..last });
        assert!(read(&prior, &booked).is_err());
        prior.insert(id(101), Prior { paid: 4, credited: 6, ..last });
        let changed = read(&prior, &booked).unwrap();
        assert_eq!(changed.paid[32], 4);
        assert_ne!(changed.digest, first.digest);
        prior.insert(id(101), last);
        assert_eq!(read(&prior, &booked).unwrap(), first);
    }

    #[test]
    fn service_receipts_bind_every_source_in_signed_order_including_the_hidden_suffix() {
        let p = publication();
        let grants = (100..=132).rev().map(|n| source(n, Asset::Service)).collect::<Vec<_>>();
        let plan = Plan { variants: std::array::from_fn(|_| grants.clone()) };
        let prior = grants
            .iter()
            .map(|s| (s.id, Prior { paid: 3, credited: 7, burned: 2, other_obligations: 5, ..Default::default() }))
            .collect();
        let mut request = input(&plan, &p, &prior);
        request.case = Hash64::default();
        request.generation = 0;
        request.point.group = u32::MAX;
        request.point.order = u32::MAX;
        let (_, rows) = request.derive().unwrap().unwrap();
        let batch = ServiceBatch::from_receipts(&plan, &rows).unwrap();
        assert_eq!(batch.paid, vec![3; 33]);
        assert!(ServiceBatch::from_receipts(&plan, &rows[..32]).is_err());
        let mut swapped = rows.clone();
        swapped.swap(31, 32);
        assert!(ServiceBatch::from_receipts(&plan, &swapped).is_err());
        let mut altered = rows.clone();
        altered[32].prior.paid += 1;
        altered[32].prior.credited -= 1;
        assert!(ServiceBatch::from_receipts(&plan, &altered).is_err());
        altered[32].id = altered[32].computed_id().unwrap();
        assert_ne!(ServiceBatch::from_receipts(&plan, &altered).unwrap().digest, batch.digest);
        let mut refund = rows.clone();
        refund[32].prior.other_obligations = 0;
        refund[32].result = refund[32].source.close(refund[32].prior).unwrap();
        refund[32].id = refund[32].computed_id().unwrap();
        assert!(ServiceBatch::from_receipts(&plan, &refund).is_err());
    }

    #[test]
    fn selected_failure_restores_all_sources_or_none_and_undo_requires_the_same_branch() {
        let p = publication();
        let plan = Plan { variants: std::array::from_fn(|_| vec![source(10, Asset::Service), source(11, Asset::Unissued)]) };
        let mut prior = BTreeMap::from([(id(10), Prior { paid: 1, service_owed: 7, ..Prior::default() })]);
        assert!(input(&plan, &p, &prior).derive().is_err());
        prior.insert(id(11), Prior::default());
        let mut selection = input(&plan, &p, &prior);
        selection.generation = 0;
        assert!(selection.derive().is_err());
        selection.generation = 1;
        selection.point = point(p.limits.publication_ms);
        assert!(selection.derive().unwrap().is_none());
        selection.point = point(p.limits.lock_ms);
        let (after, rows) = selection.derive().unwrap().unwrap();
        assert_eq!(after.failure, Some(Failure::NotCertified));
        assert_eq!((rows[0].result.service_credit, rows[0].result.refund_credit, rows[1].result.release_allowance), (7, 9, 17));
        let mut index = Index::default();
        let mut damaged = rows.clone();
        damaged[1].result.release_allowance -= 1;
        assert!(index.apply(&selection, &damaged).is_err());
        assert_eq!(index, Index::default());
        assert_eq!(index.apply(&selection, &rows).unwrap(), after);
        assert!(index.apply(&selection, &rows).is_err());
        let saved = borsh::to_vec(&rows).unwrap();
        let decoded: Vec<Receipt> = borsh::from_slice(&saved).unwrap();
        assert!(Index::restore([input(&plan, &p, &prior)], &[]).is_err());
        assert!(Index::restore([], std::slice::from_ref(&decoded)).is_err());
        assert_eq!(Index::restore([input(&plan, &p, &prior)], &[decoded]).unwrap(), index);
        selection.point.block = id(90);
        assert!(index.undo(&selection, &after).is_err());
        assert_eq!(index.get(id(10)), Some(rows[0].id));
        selection.point = point(p.limits.lock_ms);
        assert_eq!(index.undo(&selection, &after).unwrap(), p);
        assert_eq!(index, Index::default());
    }

    #[test]
    fn another_lease_or_funding_schedule_cannot_replace_a_failed_publication_on_replay() {
        let p = publication();
        let plan = Plan { variants: std::array::from_fn(|_| vec![source(10, Asset::Principal), source(11, Asset::Unissued)]) };
        let prior = BTreeMap::from([(id(10), Prior::default()), (id(11), Prior::default())]);
        let (after, receipts) = input(&plan, &p, &prior).derive().unwrap().unwrap();
        let mut index = Index::restore([input(&plan, &p, &prior)], std::slice::from_ref(&receipts)).unwrap();
        let mut other = p.clone();
        other.lease = id(98);
        let mut wrong = input(&plan, &p, &prior);
        wrong.publication = &other;
        assert!(wrong.derive().is_err());
        assert!(index.undo(&wrong, &after).is_err());
        assert!(Index::restore([wrong], std::slice::from_ref(&receipts)).is_err());
        let mut changed = input(&plan, &p, &prior);
        changed.scope.funding = id(99);
        assert!(
            plan.close(
                changed.scope,
                p.claim,
                changed.case,
                changed.generation,
                changed.point,
                Failure::NotCertified,
                &prior,
                &BTreeSet::new()
            )
            .is_err()
        );
        assert!(index.undo(&changed, &after).is_err());
        assert_eq!(index.get(id(10)), Some(receipts[0].id));
        assert_eq!(index.undo(&input(&plan, &p, &prior), &after).unwrap(), p);
    }

    #[test]
    fn unresolved_lot_preserves_other_obligations_until_the_original_lock() {
        let mut p = publication();
        p.g14 = Some(p.limits.window(point(105)).unwrap());
        p.certified = Some((id(91), point(110)));
        p.economic = Some(p.limits.window(point(115)).unwrap());
        p.clock = 115;
        let plan = Plan { variants: std::array::from_fn(|_| vec![source(12, Asset::Bond)]) };
        let prior = BTreeMap::from([(id(12), Prior { other_obligations: 5, ..Prior::default() })]);
        let mut selected = input(&plan, &p, &prior);
        selected.point.ms -= 1;
        assert!(selected.derive().unwrap().is_none());
        selected.point.ms += 1;
        let (after, rows) = selected.derive().unwrap().unwrap();
        assert_eq!(after.failure, Some(Failure::Inconclusive));
        assert_eq!(rows[0].result, Disposition { released_principal: 12, carried: 5, ..Disposition::default() });
        assert!(input(&plan, &after, &prior).derive().unwrap().is_none());
    }

    #[test]
    fn missed_publication_defers_unresolved_bond_to_first_lock_without_losing_original_cut() {
        let mut before = publication();
        before.g14 = Some(before.limits.window(point(105)).unwrap());
        before.certified = Some((id(80), point(110)));
        before.clock = 110;
        let missed = before.limits.publication_ms + 1;
        assert_eq!(before.sweep(missed, true).unwrap(), Some(Failure::CertifiedUnsettled));
        let plan = Plan { variants: std::array::from_fn(|_| vec![source(10, Asset::Bond)]) };
        let prior = BTreeMap::from([(id(10), Prior { other_obligations: 3, ..Prior::default() })]);
        let mut batch = input(&plan, &before, &prior);
        batch.point.ms -= 1;
        assert!(batch.derive().unwrap().is_none());
        batch.point.ms += 1;
        let (after, rows) = batch.derive().unwrap().unwrap();
        assert_eq!(
            (rows[0].terminal, rows[0].result.carried, rows[0].result.released_principal),
            (Failure::CertifiedUnsettled, 3, 14)
        );
        assert_eq!(after.certified, before.certified);
        let mut index = Index::restore([input(&plan, &before, &prior)], std::slice::from_ref(&rows)).unwrap();
        assert!(index.apply(&batch, &rows).is_err());
        let mut sibling = before.clone();
        sibling.clock += 1;
        assert!(index.undo(&input(&plan, &sibling, &prior), &after).is_err());
        assert_eq!(index.undo(&batch, &after).unwrap(), before);
        assert!(input(&plan, &after, &prior).derive().unwrap().is_none());
    }

    #[test]
    fn partial_consumption_or_an_unbound_prior_cannot_emit_a_second_failure_suffix() {
        let p = publication();
        let plan = Plan { variants: std::array::from_fn(|_| vec![source(10, Asset::Principal), source(11, Asset::Unissued)]) };
        let prior = BTreeMap::from([(id(10), Prior::default()), (id(11), Prior::default())]);
        let x = input(&plan, &p, &prior);
        let replay = |balances: &BTreeMap<_, _>, used: &[u64]| {
            let keys = used.iter().copied().map(id).collect();
            plan.close(x.scope, p.claim, x.case, x.generation, x.point, Failure::NotCertified, balances, &keys)
        };
        assert_eq!(replay(&prior, &[90]).unwrap().len(), 2);
        assert!(replay(&prior, &[10, 90]).is_err());
        assert!(replay(&prior, &[11]).is_err());
        assert!(replay(&prior, &[10, 11, 90]).unwrap().is_empty());
        let mut changed = prior.clone();
        changed.insert(id(33), Prior::default());
        assert!(replay(&changed, &[]).is_err());
        changed.remove(&id(11));
        assert!(replay(&changed, &[10, 11]).is_err());
        changed.remove(&id(33));
        changed.insert(id(11), Prior { paid: 1, ..Default::default() });
        assert!(replay(&changed, &[10, 11]).is_err());
    }

    #[test]
    fn the_first_lock_cannot_be_reconstructed_from_a_later_unresolved_flag() {
        let mut p = publication();
        p.g14 = Some(p.limits.window(point(105)).unwrap());
        p.certified = Some((id(91), point(110)));
        p.economic = Some(p.limits.window(point(115)).unwrap());
        p.clock = p.limits.lock_ms - 1;
        let plan = Plan { variants: std::array::from_fn(|_| vec![source(10, Asset::Principal)]) };
        let prior = BTreeMap::from([(id(10), Prior::default())]);
        let (_, rows) = input(&plan, &p, &prior).derive().unwrap().unwrap();
        p.clock += 1;
        let mut late = input(&plan, &p, &prior);
        late.point = point(p.clock + 1);
        assert!(late.derive().is_err());
        assert!(Index::restore([late], &[rows]).is_err());
    }
}
