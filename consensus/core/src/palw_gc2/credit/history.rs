//! RFC-0015 score over authenticated SecurityParent links. A caller supplies
//! a single validated header view and the profile's checkpoint and read budget.
use super::{CertifiedCreditIndex, Hash64, Uint512};
use crate::palw_gc2::SecurityAnchorOrder;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub enum HistoryError<E> {
    ParentRead(E),
    MissingParent(Hash64),
    ParentCycle(Hash64),
    ReadBudgetExceeded,
    ScoreOverflow,
    InvalidConfirmation,
    UncreditedHead(Hash64),
}

impl CertifiedCreditIndex {
    /// Confirm only by positive-credit anchors on the same authenticated
    /// SecurityParent path. Uncredited blocks contribute neither depth nor work.
    /// The explicitly adopted bootstrap remains the lower checkpoint.
    pub fn confirmation_frontier<E>(
        &self,
        head: Hash64,
        bootstrap: Hash64,
        required_work: Uint512,
        required_depth: u32,
        max_parent_reads: usize,
        mut security_parent: impl FnMut(Hash64) -> Result<Option<Hash64>, E>,
    ) -> Result<Hash64, HistoryError<E>> {
        if required_work == Uint512::ZERO || required_depth == 0 {
            return Err(HistoryError::InvalidConfirmation);
        }
        if head != bootstrap && self.own(head) == Uint512::ZERO {
            return Err(HistoryError::UncreditedHead(head));
        }
        let mut cursor = head;
        let mut candidate = None;
        let mut descendants = 0u32;
        let mut descendant_work = Uint512::ZERO;
        let mut seen = BTreeSet::new();
        let mut remaining = max_parent_reads;
        loop {
            if !seen.insert(cursor) { return Err(HistoryError::ParentCycle(cursor)); }
            // A threshold is provisional until the remaining suffix reaches
            // the adopted bootstrap. Match the incremental virtual walk.
            if cursor == bootstrap { return Ok(candidate.unwrap_or(bootstrap)); }
            let own = self.own(cursor);
            if own != Uint512::ZERO {
                if candidate.is_none() && descendants >= required_depth && descendant_work >= required_work {
                    candidate = Some(cursor);
                }
                let (sum, overflow) = descendant_work.overflowing_add(own);
                if overflow { return Err(HistoryError::ScoreOverflow); }
                descendant_work = sum;
                descendants = descendants.checked_add(1).ok_or(HistoryError::ScoreOverflow)?;
            }
            remaining = remaining.checked_sub(1).ok_or(HistoryError::ReadBudgetExceeded)?;
            cursor = security_parent(cursor).map_err(HistoryError::ParentRead)?.ok_or(HistoryError::MissingParent(cursor))?;
        }
    }

    /// Score the bootstrap anchor and every uniquely credited anchor. Results
    /// are derived from this index so that later evidence supporting an ancestor
    /// also contributes to its descendants. Never return a partial winner.
    pub fn secure_head<E>(
        &self,
        bootstrap: Hash64,
        max_parent_reads: usize,
        mut security_parent: impl FnMut(Hash64) -> Result<Option<Hash64>, E>,
    ) -> Result<SecurityAnchorOrder, HistoryError<E>> {
        let mut best = SecurityAnchorOrder { anchor: bootstrap, score: self.own(bootstrap) };
        let mut scores = BTreeMap::from([(bootstrap, best.score)]);
        let mut remaining = max_parent_reads;
        for (&anchor, &own) in &self.own {
            if own == Uint512::ZERO || anchor == bootstrap {
                continue;
            }
            let mut path = Vec::new();
            let mut seen = BTreeSet::new();
            let mut cursor = anchor;
            let mut score = loop {
                if let Some(score) = scores.get(&cursor) {
                    break *score;
                }
                if !seen.insert(cursor) {
                    return Err(HistoryError::ParentCycle(cursor));
                }
                remaining = remaining.checked_sub(1).ok_or(HistoryError::ReadBudgetExceeded)?;
                path.push(cursor);
                cursor = security_parent(cursor).map_err(HistoryError::ParentRead)?.ok_or(HistoryError::MissingParent(cursor))?;
            };
            for ancestor in path.into_iter().rev() {
                let (sum, overflow) = score.overflowing_add(self.own(ancestor));
                if overflow {
                    return Err(HistoryError::ScoreOverflow);
                }
                scores.insert(ancestor, sum);
                score = sum;
            }
            let candidate = SecurityAnchorOrder { anchor, score };
            if candidate.compare(&best).is_gt() {
                best = candidate;
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(word: u64) -> Hash64 {
        Hash64::from_u64_word(word)
    }

    #[test]
    fn secure_head_changes_only_for_the_verified_original() {
        use crate::palw_gc2::{attestation::tests::verified_credit_fixture, credit::CreditError};

        let bootstrap = id(1);
        let anchor = id(2);
        let next = id(3);
        let (work, subject, certificate) = verified_credit_fixture(anchor, 1, id(11), false);
        let (next_work, next_subject, next_certificate) = verified_credit_fixture(next, 2, id(12), false);
        let head = |index: &CertifiedCreditIndex| {
            let parents = BTreeMap::from([(anchor, bootstrap), (next, anchor)]);
            let winner = index.secure_head(bootstrap, 2, |block| Ok::<_, ()>(parents.get(&block).copied())).unwrap();
            (winner.anchor, winner.score)
        };
        let mut index = CertifiedCreditIndex::default();
        assert_eq!(head(&index), (bootstrap, Uint512::ZERO));
        index.apply(&certificate, &work, &subject).unwrap().unwrap();
        assert_eq!(index.apply(&certificate, &next_work, &next_subject), Err(CreditError::OriginalMismatch));
        assert_eq!(head(&index), (anchor, Uint512::from(1u64)));

        let undo = index.apply(&next_certificate, &next_work, &next_subject).unwrap().unwrap();
        assert_eq!(index.apply(&next_certificate, &next_work, &next_subject), Ok(None));
        assert_eq!(head(&index), (next, Uint512::from(2u64)));
        index.undo(&undo).unwrap();
        assert_eq!(head(&index), (anchor, Uint512::from(1u64)));
    }

    #[test]
    fn parallel_winners_credit_only_their_execution_anchors_and_never_multiply_depth() {
        use crate::palw_gc2::attestation::tests::verified_credit_fixture;

        let bootstrap = id(1);
        let common = id(2);
        let provisional = id(3);
        let first = id(10);
        let child = id(50);
        let mut parents = BTreeMap::from([(common, bootstrap), (provisional, common), (child, first)]);
        let mut base = CertifiedCreditIndex::default();
        let (work, subject, cert) = verified_credit_fixture(common, 1, id(1000), false);
        base.apply(&cert, &work, &subject).unwrap().unwrap();
        let (later, later_subject, later_cert) = verified_credit_fixture(child, 2, id(1001), false);

        // The signed fixture gives each distinct slot and numerical input one unit of work.
        // Reuse the same certificates for duplicate delivery, reversed arrival and undo.
        for siblings in [false, true] {
            let winners: Vec<_> = (0..32u64)
                .map(|i| {
                    let anchor = if siblings { id(10 + i) } else { first };
                    parents.insert(anchor, provisional);
                    verified_credit_fixture(anchor, 3 + i, id(1002 + i), false)
                })
                .collect();
            let read = |hash| Ok::<_, ()>(parents.get(&hash).copied());
            let head = |index: &CertifiedCreditIndex| index.secure_head(bootstrap, parents.len(), read).unwrap();
            let frontier = |index: &CertifiedCreditIndex, tip, weight: u64, depth| {
                index.confirmation_frontier(tip, bootstrap, Uint512::from(weight), depth, parents.len(), read).unwrap()
            };
            for count in [2, 4, 8, 16, 32] {
                let batch = &winners[..count];
                let mut index = base.clone();
                let mut reverse = base.clone();
                let mut undos = Vec::new();
                for (work, subject, cert) in batch {
                    undos.push(index.apply(cert, work, subject).unwrap().unwrap());
                    assert_eq!(index.apply(cert, work, subject), Ok(None));
                }
                for (work, subject, cert) in batch.iter().rev() {
                    reverse.apply(cert, work, subject).unwrap().unwrap();
                }
                assert_eq!(index.root().unwrap(), reverse.root().unwrap());
                let per_branch = if siblings { 1 } else { count as u64 };
                for (work, _, _) in batch {
                    assert_eq!(index.own(work.execution_anchor), Uint512::from(per_branch));
                }
                let best = head(&index);
                let expected = batch.iter().map(|(w, _, _)| w.execution_anchor)
                    .max_by(|a, b| a.as_byte_slice().cmp(b.as_byte_slice())).unwrap();
                assert_eq!((best.anchor, best.score), (expected, Uint512::from(1 + per_branch)));
                assert_eq!(head(&reverse), best);
                assert_eq!(frontier(&index, best.anchor, per_branch, 1), common);
                assert_eq!(frontier(&index, best.anchor, per_branch + 1, 1), bootstrap);
                assert_eq!(frontier(&index, best.anchor, 1, 2), bootstrap);

                // A real credited descendant adds exactly one step on its own branch.
                let undo = index.apply(&later_cert, &later, &later_subject).unwrap().unwrap();
                assert_eq!(head(&index), SecurityAnchorOrder { anchor: child, score: Uint512::from(2 + per_branch) });
                assert_eq!(frontier(&index, child, per_branch + 1, 2), common);
                assert_eq!(frontier(&index, child, 1, 3), bootstrap);
                index.undo(&undo).unwrap();
                assert_eq!(head(&index), best);
                for undo in undos.iter().rev() {
                    index.undo(undo).unwrap();
                }
                assert_eq!(index, base);
            }
        }
    }

    #[test]
    fn sums_shared_history_once_per_candidate_through_uncredited_parents() {
        let bootstrap = id(1);
        let mut index = CertifiedCreditIndex::default();
        let parents = BTreeMap::from([(id(2), bootstrap), (id(3), id(2)), (id(4), id(3)), (id(5), id(2)), (id(6), id(5))]);
        let mut reads = BTreeSet::new();
        let mut read = |anchor| {
            assert!(reads.insert(anchor));
            Ok::<_, ()>(parents.get(&anchor).copied())
        };
        assert_eq!(index.secure_head(bootstrap, 0, &mut read).unwrap().anchor, bootstrap);
        for (anchor, weight) in [(2, 5), (4, 2), (5, 3)] {
            index.own.insert(id(anchor), Uint512::from(weight as u64));
        }
        let best = index.secure_head(bootstrap, 4, read).unwrap();
        assert_eq!((best.anchor, best.score), (id(5), Uint512::from(8u64)));
        assert!(!reads.contains(&id(6)));
        index.own.insert(id(4), Uint512::from(3u64));
        let best = index.secure_head(bootstrap, 4, |h| Ok::<_, ()>(parents.get(&h).copied())).unwrap();
        let expected = [id(4), id(5)].into_iter().max_by(|a, b| a.as_byte_slice().cmp(b.as_byte_slice())).unwrap();
        assert_eq!(best.anchor, expected);
    }

    #[test]
    fn unresolved_history_and_overflow_do_not_yield_a_winner() {
        let mut index = CertifiedCreditIndex::default();
        index.own.insert(id(2), Uint512::from(1u64));
        assert_eq!(index.secure_head(id(1), 0, |_| Ok::<_, ()>(None)), Err(HistoryError::ReadBudgetExceeded));
        assert_eq!(index.secure_head(id(1), 1, |_| Ok::<_, ()>(None)), Err(HistoryError::MissingParent(id(2))));
        assert_eq!(index.secure_head(id(1), 1, |_| Err("unavailable")), Err(HistoryError::ParentRead("unavailable")));
        assert_eq!(index.secure_head(id(1), 1, |a| Ok::<_, ()>(Some(a))), Err(HistoryError::ParentCycle(id(2))));
        index.own.insert(id(1), Uint512::MAX);
        assert_eq!(index.secure_head(id(1), 1, |_| Ok::<_, ()>(Some(id(1)))), Err(HistoryError::ScoreOverflow));
    }
    #[test]
    fn confirmation_threshold_does_not_hide_a_missing_or_cyclic_suffix() {
        let mut index = CertifiedCreditIndex::default();
        for anchor in [id(3), id(2)] { index.own.insert(anchor, Uint512::from(1u64)); }
        let check = |last, limit| index.confirmation_frontier(id(3), id(1), Uint512::from(1u64), 1, limit,
            |at| Ok::<_, ()>(if at == id(3) { Some(id(2)) } else { last }));
        assert_eq!(check(None, 2), Err(HistoryError::MissingParent(id(2))));
        assert_eq!(check(Some(id(3)), 2), Err(HistoryError::ParentCycle(id(3))));
        assert_eq!(check(Some(id(1)), 1), Err(HistoryError::ReadBudgetExceeded));
        assert_eq!(check(Some(id(1)), 2), Ok(id(2)));
    }

    #[test]
    fn confirmation_counts_distinct_positive_anchors_and_later_work_only() {
        let bootstrap=id(1);
        let parents=BTreeMap::from([(id(2),bootstrap),(id(3),id(2)),(id(4),id(3)),(id(5),id(4)),(id(6),id(5))]);
        let mut index=CertifiedCreditIndex::default();
        for (anchor,weight) in [(2,100u64),(4,2),(6,3)] {index.own.insert(id(anchor),Uint512::from(weight));}
        let frontier=|index:&CertifiedCreditIndex,work,depth| index.confirmation_frontier(id(6),bootstrap,Uint512::from(work),depth,5,
            |hash| Ok::<_,()>(parents.get(&hash).copied()));
        assert_eq!(frontier(&index,5u64,2),Ok(id(2)));
        assert_eq!(frontier(&index,6u64,2),Ok(bootstrap)); // own work at 2 cannot confirm itself
        assert_eq!(frontier(&index,3u64,1),Ok(id(4)));
        assert_eq!(frontier(&index,1u64,3),Ok(bootstrap)); // zero-credit 3 and 5 add no depth
        index.own.insert(id(6),Uint512::from(30u64));
        assert_eq!(frontier(&index,1u64,2),Ok(id(2))); // many certificates at one anchor still one depth
        assert_eq!(index.confirmation_frontier(id(5),bootstrap,Uint512::from(1u64),1,5,|_|Ok::<_,()>(None)),
            Err(HistoryError::UncreditedHead(id(5))));
        assert_eq!(index.confirmation_frontier(id(6),bootstrap,Uint512::from(1u64),2,0,|_|Ok::<_,()>(None)),
            Err(HistoryError::ReadBudgetExceeded));
    }

}
