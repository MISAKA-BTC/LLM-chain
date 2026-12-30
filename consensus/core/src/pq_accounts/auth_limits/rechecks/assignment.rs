//! A transaction's Case replay and a scheduled replay both read the
//! original P row. Project its shape without performing any authentication.
//! Scheduled work belongs to the accepting block, once per due operation.
use super::{Block, Declaration, Usage, invalid};
use crate::{
    palw_positive_certification_v2::{
        CheckedPositiveProjection, check_positive_certification_result_links_v2, checked_positive_projection_v2,
        positive_certification_row_bytes_v2, positive_subject_key_v2,
    },
    palw_positive_rows_v2::PositiveRowsV2,
    palw_state_v2::PalwChainStateV2,
};
use misaka_palw_positive_contract::{
    identity::{CaseId, Digest, ResultId},
    native::{NativeRowKey, certification_subject},
    rows::{CaseRow, NativeRowBody, ResultRow},
};
use std::io;

fn absent() -> io::Error {
    io::Error::other("selected Assignment certification history missing")
}

fn row(state: &PalwChainStateV2, key: NativeRowKey) -> io::Result<NativeRowBody> {
    Ok(PositiveRowsV2::new(state).read(key).map_err(|_| absent())?.ok_or_else(absent)?.body)
}

fn projection(state: &PalwChainStateV2, subject: Digest) -> io::Result<CheckedPositiveProjection> {
    let raw = positive_certification_row_bytes_v2(state, subject).map_err(|_| absent())?.ok_or_else(absent)?;
    checked_positive_projection_v2(&positive_subject_key_v2(subject), raw, None).map_err(|_| absent())
}

#[derive(Default)]
struct Rechecks {
    votes: u64,
    worker_receipts: u64,
}

impl Rechecks {
    fn selected(state: &PalwChainStateV2, case: &CaseRow, result: &ResultRow, p: &CheckedPositiveProjection) -> io::Result<Self> {
        check_positive_certification_result_links_v2(&p.fixed.header, result, case).map_err(|_| absent())?;
        let NativeRowBody::AssignmentFunding(funding) = row(state, NativeRowKey::AssignmentFunding(p.fixed.header.assignment))? else {
            return Err(absent());
        };
        // check_replayed_worker_receipt_v2 reopens all votes for the
        // failed return or the actual worker debit, independently of
        // any new decision or attestation in this operation.
        let worker_receipts =
            u64::from(funding.worker.refunded != 0 || funding.surplus.refunded != 0) + u64::from(funding.worker.paid != 0);
        // A terminal still needs the actual selected coverage. Its totals
        // cannot replace the literal packets of all prior attempts.
        if let Some(witness) = case.positive_witness {
            let NativeRowBody::Coverage(coverage) = row(state, NativeRowKey::Coverage(witness))? else {
                return Err(absent());
            };
            if coverage.case != case.case || coverage.result != case.result || coverage.witness != witness {
                return Err(absent());
            }
        }
        Ok(Self { votes: u64::from(p.tally.physical_votes), worker_receipts })
    }

    // A new attestation opens all existing votes before insertion.
    // The post-write reader compares the whole authenticated row. The
    // literal new signature is included in each pass of the direct cost.
    fn vote_checks(&self, prefix: u64, worker: bool, attestation: bool) -> io::Result<u64> {
        let sessions = self
            .worker_receipts
            .checked_add(u64::from(worker))
            .and_then(|n| n.checked_add(u64::from(attestation)))
            .ok_or_else(invalid)?;
        self.votes.checked_add(prefix).and_then(|n| n.checked_mul(sessions)).ok_or_else(invalid)
    }
}

// draw_due_positive_cases_v2 and advance_due_positive_cases_v2
// independently require their selected queues to fit the original
// live-case cap. Check before projecting even the first retained row.
fn check_due_limit<T>(mut subjects: impl Iterator<Item = T>, live: usize) -> io::Result<()> {
    if subjects.nth(live).is_some() {
        return Err(invalid());
    }
    Ok(())
}

impl Block {
    /// The accepting body's prospective operations and delayed selected
    /// carriers have independent execution prefixes, in either scan order.
    pub fn begin_assignment_prefix_v2(&mut self) {
        self.assignment_votes.clear();
    }

    /// Optional annex projection sums each member separately, but later
    /// members still see potential appends from earlier members.
    pub fn take_delayed_member_v2(&mut self) -> Self {
        let mut finished = std::mem::take(self);
        self.assignment_votes = std::mem::take(&mut finished.assignment_votes);
        finished
    }

    // Price with the parent P row plus all preceding potential appends.
    // op7 can advance P without advancing the Case journal. Never price
    // only the parent tally for a later worker or attestor in that block.
    pub fn assignment_vote_checks_v2(
        &self,
        state: &PalwChainStateV2,
        case: &CaseRow,
        result: &ResultRow,
        worker: bool,
        attestation: bool,
    ) -> io::Result<u64> {
        let p = projection(state, certification_subject(&result.result))?;
        Rechecks::selected(state, case, result, &p)?.vote_checks(
            self.assignment_votes.get(&case.case).copied().unwrap_or_default(),
            worker,
            attestation,
        )
    }

    pub fn reserve_assignment_extra_v2(&mut self, extra: Usage, append: Option<CaseId>) -> io::Result<()> {
        let next = append
            .map(|case| {
                let n = self.assignment_votes.get(&case).copied().unwrap_or_default();
                n.checked_add(1).map(|n| (case, n)).ok_or_else(invalid)
            })
            .transpose()?;
        self.reserve(extra, Declaration::default())?.finish()?;
        if let Some((case, n)) = next {
            self.assignment_votes.insert(case, n);
        }
        Ok(())
    }

    /// Keep per-transaction headroom while the physical vote prefix
    /// is still known. A rejected strict trial cannot taint an ordinary
    /// trial from the same source. No mutable witnesses cross attempts.
    pub fn note_assignment_strict_v2(&mut self, ordinary: Usage, checks: u64) -> io::Result<()> {
        let more = super::super::Scheme::MlDsa87.cost().times(checks)?;
        let total = self.assignment_strict.add_checked(more)?;
        self.assignment_strict_overflow |= !ordinary.add_checked(more)?.fits(super::super::TX_MAX);
        self.assignment_strict = total;
        Ok(())
    }

    pub(crate) fn reserve_assignment_strict_v2(&mut self) -> io::Result<()> {
        // The sum can exceed TX_MAX. Every constituent was checked at
        // its own position above, so only the block ceiling applies here.
        let next = self.used.add_checked(self.assignment_strict)?;
        if self.assignment_strict_overflow || !next.fits(super::super::BLOCK_MAX) {
            return Err(invalid());
        }
        self.used = next;
        Ok(())
    }

    /// Visit in selected order, before authenticating any bundle. The
    /// processor owns the literal archives and prices them with the same
    /// walker as a transaction. A missing record aborts the entire trial.
    pub fn visit_assignment_maturities_v2<E>(
        state: &PalwChainStateV2,
        daa: u64,
        live: usize,
        map_error: impl Fn(io::Error) -> E,
        mut visit: impl FnMut(CaseId, ResultId, bool, bool) -> Result<(), E>,
    ) -> Result<(), E> {
        let Some(route) = state.kernel_route_state_v1() else { return Ok(()) };
        check_due_limit(route.undrawn_positive_certification_subjects_v2(daa), live).map_err(&map_error)?;
        check_due_limit(route.ready_positive_certification_subjects_v2(daa), live).map_err(&map_error)?;
        for (release, subject) in route
            .ready_positive_certification_subjects_v2(daa)
            .map(|s| (false, s))
            .chain(route.releasable_positive_certification_subjects_v2(daa).take(live).map(|s| (true, s)))
        {
            let p = projection(state, Digest(subject.as_bytes())).map_err(&map_error)?;
            let h = &p.fixed.header;
            let NativeRowBody::Case(case) = row(state, NativeRowKey::Case(h.case)).map_err(&map_error)? else {
                return Err(map_error(absent()));
            };
            if case.case != h.case || case.result != h.result {
                return Err(map_error(absent()));
            }
            visit(case.case, case.result, release, daa >= case.maturity_daa)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Scheme;
    use super::*;

    #[test]
    fn strict_case_replay_obeys_each_transaction_then_the_shared_block_limit() {
        let ml = Scheme::MlDsa87.cost();
        let mut normal = Block::default();
        normal.reserve(ml.times(18).unwrap(), Declaration::default()).unwrap().finish().unwrap();
        normal.note_assignment_strict_v2(ml.times(18).unwrap(), 1).unwrap();
        normal.begin_assignment_prefix_v2();
        let mut retry = normal.clone();
        assert!(retry.reserve_assignment_strict_v2().is_err());
        assert_eq!(normal.used(), ml.times(18).unwrap());
        assert_eq!(retry.used(), normal.used());

        let mut combined = Block::default();
        for _ in 0..4 {
            combined.reserve(ml.times(13).unwrap(), Declaration::default()).unwrap().finish().unwrap();
            combined.note_assignment_strict_v2(ml.times(13).unwrap(), 5).unwrap();
        }
        let mut tight = combined.clone();
        let mut exact = super::super::super::BLOCK_MAX;
        let extra = ml.times(20).unwrap();
        exact.checks -= extra.checks;
        exact.units -= extra.units;
        exact.auth_bytes -= extra.auth_bytes;
        tight.used = exact;
        let mut over = tight.clone();
        over.used.auth_bytes += 1;
        let before = over.used();
        assert!(over.reserve_assignment_strict_v2().is_err());
        assert_eq!(over.used(), before);
        tight.reserve_assignment_strict_v2().unwrap();
        assert_eq!(tight.used(), super::super::super::BLOCK_MAX);
        let mut prefix = super::super::super::ChunkBudget::new(combined.clone());
        prefix.reserve_assignment_strict_v2().unwrap();
        assert_eq!(prefix.into_meter().used(), ml.times(72).unwrap());
        assert_eq!(combined.used(), ml.times(52).unwrap());
    }

    #[test]
    fn selected_draw_and_decision_limits_stop_before_projection() {
        assert!(check_due_limit(0..0, 0).is_ok());
        assert!(check_due_limit(0..1, 0).is_err());
        for queue in [0..3, 4..7] {
            assert!(check_due_limit(queue, 3).is_ok());
        }
        let mut inspected = 0;
        assert!(check_due_limit((0..).inspect(|_| inspected += 1), 3).is_err());
        assert_eq!(inspected, 4);
    }

    #[test]
    fn physical_votes_follow_each_session_and_each_retained_worker_decision() {
        let mut c = Rechecks { votes: 2, worker_receipts: 0 };
        assert_eq!(c.vote_checks(0, false, true).unwrap(), 2);
        assert_eq!(c.vote_checks(1, false, true).unwrap(), 3);
        assert_eq!(c.vote_checks(1, false, false).unwrap(), 0);
        c.worker_receipts = 1;
        assert_eq!(c.vote_checks(1, false, false).unwrap(), 3);
        assert_eq!(c.vote_checks(1, true, false).unwrap(), 6);
        assert_eq!(c.vote_checks(1, false, true).unwrap(), 6);
        c.votes = u64::MAX;
        assert!(c.vote_checks(1, false, true).is_err());
        assert!(c.vote_checks(0, false, true).is_err());
    }

    #[test]
    fn merged_attestations_keep_independent_case_counts_and_atomic_retry_prefixes() {
        let ml = Scheme::MlDsa87.cost();
        let a = CaseId(Digest([1; 64]));
        let b = CaseId(Digest([2; 64]));
        let mut block = Block::default();
        for case in [a, b, a] {
            block.reserve_assignment_extra_v2(ml, Some(case)).unwrap();
        }
        let mut retry = block.clone();
        assert!(retry.reserve_assignment_extra_v2(ml.times(19).unwrap(), Some(a)).is_err());
        assert_eq!(retry.used(), block.used());
        assert_eq!(retry.assignment_votes, block.assignment_votes);
        retry.reserve_assignment_extra_v2(ml, Some(a)).unwrap();
        assert_eq!(retry.assignment_votes[&a], 3);
        assert_eq!(retry.assignment_votes[&b], 1);
        assert_eq!(block.assignment_votes[&a], 2);
        let member = block.take_delayed_member_v2();
        assert_eq!(member.used(), ml.times(3).unwrap());
        assert_eq!(block.used(), Usage::default());
        assert_eq!(block.assignment_votes[&a], 2);
        block.reserve_assignment_extra_v2(ml, Some(a)).unwrap();
        assert_eq!(block.assignment_votes[&a], 3);
        block.begin_assignment_prefix_v2();
        assert!(block.assignment_votes.is_empty());
        assert_eq!(block.used(), ml);
    }
}
