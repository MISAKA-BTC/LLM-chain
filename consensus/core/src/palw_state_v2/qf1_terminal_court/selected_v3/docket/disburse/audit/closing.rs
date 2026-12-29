//! Original failure and first lock are independent observations. At L
//! even an idle, already released docket can have different paid amounts.
//! Use the native cursor edge, never the most recent filing or tip clock.
use super::*;
use crate::api::CourtServiceCutV3;
use court::settlement::{Disposition, Plan, Prior, history::Input};
use missed::AtCut;

#[derive(Default)]
pub(super) struct Closing {
    edges: BTreeMap<Hash64, Boundary>,
    plans: BTreeMap<Hash64, Complete>,
    lock: Option<CourtServiceCutV3>,
    display: BTreeMap<usize, CourtSourcePaymentV3>,
}

struct Boundary {
    at: Observed,
    locks: Vec<Hash64>,
    batches: Vec<Hash64>,
}

// Only when every signed source was a real dedicated deposit at the
// original cut. A missing debit, a later deposit or an unrelated asset
// cannot be filled in with an empty Prior. Mixed grants remain pending.
struct Complete {
    scope: court::Scope,
    publication: Publications,
    plan: Plan,
    fixed: court::FailureRecord,
    prior: BTreeMap<Hash64, Prior>,
    before_ms: Option<u64>,
}

impl Complete {
    fn check(mut self) -> io::Result<()> {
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
        Ok(())
    }
}

fn empty(block: Hash64) -> CourtServiceCutV3 {
    CourtServiceCutV3 { block, sources: 0, paid: 0, queued: 0, visible: Vec::new() }
}

impl CourtPaymentAuditV3 {
    pub(super) fn prepare_cuts(&mut self, book: &Book, contract: &Contract, fixed: court::FailureRecord) -> io::Result<()> {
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
        let mut grants = BTreeMap::new();
        for grant in &contract.failure.variants[fixed.terminal as usize] {
            if book.spent.contains(&grant.id) && grants.insert(grant.id, grant).is_some() {
                return Err(invalid());
            }
        }
        let deposited = book.booked_at_failure(fixed)?;
        for (&id, entry) in &book.entries {
            let source = entry.start.source;
            let grant = *grants.remove(&source).ok_or_else(invalid)?;
            entry.start.check_service(&grant, entry.ordinary_source, grant.opening)?;
            let origin = self.sources.get_mut(&source).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            if !at_lock {
                let p = fixed.fixed;
                origin.miss = book.deposit_at_publication_miss(id, p.block, p.ms)?.map(|d| AtCut::new(p.block, d, grant));
            }
            if let Some(lock) = fixed.lock {
                let d = book.deposit_at_lock(id, lock.block, lock.ms)?;
                origin.lock = Some(AtCut::new(lock.block, d, grant));
                self.closing.boundary(lock)?.locks.push(source);
            }
            if deposited.contains(&source) != (at_lock || origin.miss.is_some()) {
                return Err(invalid());
            }
        }
        if !grants.is_empty() {
            return Err(invalid());
        }
        if deposited.len() == contract.sources.len() && !deposited.is_empty() {
            let plan = Complete {
                scope: book.scope,
                publication: book.times.clone(),
                plan: contract.failure.clone(),
                fixed,
                prior: BTreeMap::new(),
                before_ms: None,
            };
            if self.closing.plans.insert(claim, plan).is_some() {
                return Err(invalid());
            }
            self.closing.boundary(fixed.fixed)?.batches.push(claim);
        }
        if self.requested == Some(claim) {
            self.at_miss = (!at_lock).then(|| empty(fixed.fixed.block));
            self.closing.lock = fixed.lock.map(|at| empty(at.block));
        }
        Ok(())
    }
}

impl Closing {
    fn boundary(&mut self, at: Observed) -> io::Result<&mut Boundary> {
        let b = self.edges.entry(at.block).or_insert_with(|| Boundary { at, locks: vec![], batches: vec![] });
        if b.at != at {
            return Err(invalid());
        }
        Ok(b)
    }

    pub(super) fn cross(
        &mut self,
        point: &Point,
        entries: &[Entry],
        edge: u64,
        sources: &mut BTreeMap<Hash64, Origin>,
    ) -> io::Result<()> {
        let Some(boundary) = self.edges.remove(&point.block) else { return Ok(()) };
        let previous = clocks::previous(entries, point, boundary.at)?;
        for claim in boundary.batches {
            let batch = self.plans.get_mut(&claim).ok_or_else(invalid)?;
            if batch.before_ms.replace(previous.ms).is_some() {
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
            s.lock.as_mut().ok_or_else(invalid)?.mark_lock(point.block, edge, s.due)?;
        }
        Ok(())
    }

    pub(super) fn complete(&mut self, id: Hash64, s: &Origin, index: Option<usize>) -> io::Result<()> {
        if let Some(batch) = self.plans.get_mut(&s.claim) {
            let chosen = if batch.fixed.terminal == Failure::Inconclusive { &s.lock } else { &s.miss };
            let prior = chosen.as_ref().ok_or_else(invalid)?.prior(id, s.paid)?;
            if batch.prior.insert(id, prior).is_some() {
                return Err(invalid());
            }
        }
        if let Some(lock) = &s.lock {
            let line = lock.finish(id, s.paid)?;
            if let Some(miss) = &s.miss {
                let early = miss.finish(id, s.paid)?;
                if early.paid > line.paid || early.paid.checked_add(early.queued).ok_or_else(invalid)? > s.due {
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

    pub(super) fn finish(self) -> io::Result<()> {
        if !self.edges.is_empty() {
            return Err(invalid());
        }
        for batch in self.plans.into_values() {
            batch.check()?;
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
        let batch = || Complete {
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
        };
        batch().check().unwrap();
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
        let source = Origin { claim: h(4), due: 15, miss: Some(miss), lock: Some(lock), paid: 15, queued: 0 };
        closing.complete(h(23), &source, Some(0)).unwrap();
        let report = closing.report(1, 1).unwrap().unwrap();
        assert_eq!((report.paid, report.queued), (5, 10));
        assert_eq!(report.visible[0].source, h(23));
        closing.boundary(Observed { block: h(9), daa: 4, ms: 10 }).unwrap();
        assert!(closing.finish().is_err());
    }
}
