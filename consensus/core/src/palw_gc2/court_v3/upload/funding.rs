//! Reconcile the signed failure inventory before enumerating any refunds.
//! Only selected First records supply a dedicated deposit. A later First
//! cannot complete an earlier batch, even if both clocks read the same.
use super::*;
use settlement::{Plan, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepositHistory {
    pub at_failure: Option<DepositAtCut>,
    pub at_lock: Option<DepositAtCut>,
    pub current: DepositAtCut,
}

impl DepositAtCut {
    /// Project one selected deposit from its original debit and its accepted parts.
    pub(crate) fn current(opening: u64, e: &Entry, released: Option<&Release>) -> io::Result<Self> {
        let held = match released {
            Some(r) => r.fees.storage.values().copied().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?,
            None => e.remaining,
        };
        let burned = e.start.quote.occupation()?;
        let mut due = e
            .start
            .quote
            .delivery
            .get(..e.parts.len())
            .ok_or_else(invalid)?
            .iter()
            .copied()
            .try_fold(0u64, u64::checked_add)
            .ok_or_else(invalid)?;
        if let Some(r) = released {
            due = due.checked_add(r.fees.adjudication).and_then(|n| n.checked_add(r.fees.refund)).ok_or_else(invalid)?;
        }
        Ok(Self { opening, burned, due, parts: e.parts.len(), held, released: released.is_some() })
    }

    /// A credit may move from queued to paid without changing its dedicated
    /// balance. A release fixes all fees, including the provider reserve.
    pub fn check_successor(self, next: Self) -> io::Result<()> {
        for d in [self, next] {
            if d.parts == 0 || d.burned == 0 || d.due == 0 || !d.released && d.held == 0 || !d.balanced() {
                return Err(invalid());
            }
        }
        if self.opening != next.opening
            || self.burned != next.burned
            || self.released && self != next
            || self.parts > next.parts
            || self.due > next.due
            || self.parts < next.parts && self.due == next.due
            || !next.released && self.parts == next.parts && self != next
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Book {
    /// Caller authenticates the selected registration and failure edge.
    /// Require the entire signed order, including sources not in this book.
    /// Returning only the deposits avoids inventing priors for other assets.
    pub fn failure_deposits(
        &self,
        original: &[Source],
        plan: &Plan,
        fixed: FailureRecord,
    ) -> io::Result<BTreeMap<Hash64, DepositHistory>> {
        plan.check(original)?;
        let p = fixed.fixed;
        let lock = fixed.lock;
        let limits = self.times.limits;
        let at_lock = fixed.terminal == Failure::Inconclusive;
        if hash(TAG, &original)? != self.scope.funding
            || hash(TAG, plan)? != self.scope.failure_plan
            || self.times.manifest != self.scope.manifest
            || self.times.lease != self.scope.suppliers
            || p.block == Hash64::default()
            || p.ms <= limits.publication_ms
            || at_lock && (lock != Some(p) || fixed.pending_at_cut == 0)
            || lock.is_some_and(|l| {
                l.block == Hash64::default() || l.ms < limits.lock_ms || l.ms < p.ms || l.daa < p.daa || l.block == p.block && l != p
            })
            || p.ms >= limits.lock_ms && lock != Some(p)
            || lock == Some(p) && (fixed.pending_at_cut != fixed.inconclusive_at_lock || fixed.native_fees_after_cut != 0)
            || lock.is_none() && fixed.inconclusive_at_lock != 0
        {
            return Err(invalid());
        }
        let earlier = self.booked_at_failure(fixed)?;
        let mut selected = BTreeMap::new();
        for (&id, entry) in &self.entries {
            if selected.insert(entry.start.source, (id, entry)).is_some() {
                return Err(invalid());
            }
        }
        // FailureRecord also counts unanswered material requests. Only
        // consume the filing portion here, once per dedicated source,
        // including any generation no longer visible in the live slots.
        let mut pending = fixed.pending_at_cut;
        let mut unresolved = fixed.inconclusive_at_lock;
        let mut deposits = BTreeMap::new();
        for grant in original {
            let Some((id, e)) = selected.remove(&grant.id) else { continue };
            e.start.check_service(grant, e.ordinary_source, grant.opening)?;
            let locked = lock.map(|l| self.deposit_at_lock(id, l.block, l.ms)).transpose()?;
            let initial = if at_lock { locked } else { self.deposit_at_publication_miss(id, p.block, p.ms)? };
            if initial.is_some() != earlier.contains(&grant.id) {
                return Err(invalid());
            }
            // Both cut readers have already replayed every accepted part,
            // including any release after a missed publication.
            let released = self.releases.get(&id);
            let inconclusive = released.filter(|r| r.status == Status::Inconclusive);
            // A single selected step may cross both deadlines. Its
            // inconclusive release frees a slot but resolves no dispute.
            if initial.is_some_and(|d| !d.released || inconclusive.is_some()) {
                pending = pending.checked_sub(1).ok_or_else(invalid)?;
            }
            if let Some(r) = inconclusive {
                if lock.map(|l| (l.block, l.ms)) != Some((r.accepted.block, r.accepted.ms)) {
                    return Err(invalid());
                }
                unresolved = unresolved.checked_sub(1).ok_or_else(invalid)?;
            }
            let current = DepositAtCut::current(grant.opening, e, released)?;
            initial.unwrap_or(current).check_successor(current)?;
            if locked.is_some_and(|d| d != current || !d.released) {
                return Err(invalid());
            }
            deposits.insert(grant.id, DepositHistory { at_failure: initial, at_lock: locked, current });
        }
        // A published claim can be inconclusive solely because a
        // material request is outstanding. Only unresolved filings set
        // the book's own failure marker after successful publication.
        let held_cases = unresolved != fixed.inconclusive_at_lock;
        if !selected.is_empty()
            || deposits.len() != self.spent.len()
            || at_lock && self.times.failure != held_cases.then_some(Failure::Inconclusive)
        {
            return Err(invalid());
        }
        Ok(deposits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn later_delivery_and_release_only_consume_the_original_held_balance() {
        let first = DepositAtCut { opening: 42, burned: 10, due: 5, parts: 1, held: 27, released: false };
        let next = DepositAtCut { due: 12, parts: 2, held: 20, ..first };
        let final_row = DepositAtCut { due: 27, held: 5, released: true, ..next };
        first.check_successor(next).unwrap();
        next.check_successor(final_row).unwrap();
        final_row.check_successor(final_row).unwrap();
        for bad in [
            DepositAtCut { parts: 2, ..first },
            DepositAtCut { parts: 1, ..next },
            DepositAtCut { burned: 11, held: 19, ..next },
            DepositAtCut { held: 21, ..next },
        ] {
            assert!(first.check_successor(bad).is_err());
        }
        assert!(next.check_successor(first).is_err());
        assert!(final_row.check_successor(DepositAtCut { due: 28, held: 4, ..final_row }).is_err());
    }
}
