//! A scheduling observation from one completed source search, never a proof,
//! payment instruction, signature permit or count of earned confirmations.
use super::{
    Binding, ConfirmationPurpose, Gc2ConfirmationRequestV1, Gc2ConfirmationSearchV1, Hash64, Uint512,
    follow_on::{FollowOnEstimate, Projection},
    invalid, io,
};
use crate::palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1;

#[derive(Debug)]
pub enum MinimalSourceWatchV1 {
    AwaitingBasis,
    Scanning,
    /// Incomplete local scan. No resource shortfall or purchasing instruction.
    ScanningProjection {
        selected: usize,
        retained: usize,
        after: Option<Hash64>,
    },
    Shortfall(FollowOnEstimate),
    Ready(MinimalReviewRewardQuoteV1),
}

fn projection_limit(budget: u32) -> usize {
    // Local scheduling bound only. Never truncate an inventory and treat
    // the resulting projection as the full set of outstanding work.
    budget.min(64) as usize
}

fn open_at(daa: u64, ms: u64, last_daa: u64, end_ms: u64) -> bool {
    daa <= last_daa && ms < end_ms
}

type Row = (Hash64, Hash64, Hash64, Uint512);

/// Owned only by a local observation. No consensus row, restart credential
/// or monetary proof can be reconstructed from this state.
pub struct MinimalFollowOnCursorV1 {
    binding: Binding,
    award: Hash64,
    work: Hash64,
    keys: Vec<Hash64>,
    next: usize,
    after: Option<Hash64>,
    plan: Projection,
    retained: Option<(super::follow_on::Gap, usize)>,
    memory: Option<super::NativeDemandLeaseV1>,
}

fn matches_page(original: (Binding, Hash64, Hash64, &[Hash64]), current: (Binding, Hash64, Hash64, &[Hash64])) -> bool {
    original == current
}

// Advance only after a complete row, including both ancestry lookups.
// A deferred lookup must retry that row, even when the cursor crossed
// several empty or ineligible records on the same page.
fn visit_pending(
    limit: usize,
    mut visit: impl FnMut(Option<Hash64>) -> io::Result<Option<Hash64>>,
    position: &mut Option<Hash64>,
) -> io::Result<bool> {
    let mut after = *position;
    for _ in 0..limit {
        let Some(id) = visit(after)? else { return Ok(true) };
        if after.is_some_and(|old| id <= old) {
            return Err(invalid("non-advancing selected review cursor"));
        }
        after = Some(id);
        *position = after;
    }
    Ok(false)
}

impl MinimalFollowOnCursorV1 {
    fn new(request: &Gc2ConfirmationRequestV1<'_>, keys: &[Hash64]) -> io::Result<Self> {
        let bytes = keys
            .len()
            .checked_mul(std::mem::size_of::<Hash64>())
            .and_then(|n| n.checked_add(std::mem::size_of::<Self>()))
            .ok_or_else(|| invalid("follow-on monitor workspace overflow"))?;
        let memory = super::reserve_native_pending_requests_v1(bytes as u64).map_err(|e| super::pending(e.to_string()))?;
        let cursor = Self {
            binding: request.binding,
            award: request.award_block(),
            work: request.source.subject.work_key,
            keys: keys.to_vec(),
            next: 0,
            after: None,
            plan: Projection::for_request(request),
            retained: None,
            memory,
        };
        if let Some(owner) = &cursor.memory {
            owner.materialized_v1();
        }
        Ok(cursor)
    }

    fn progress(&self) -> MinimalSourceWatchV1 {
        MinimalSourceWatchV1::ScanningProjection { selected: self.next, retained: self.keys.len(), after: self.after }
    }
}

fn record(plan: &mut Projection, memory: &mut Option<super::NativeDemandLeaseV1>, row: Row) -> io::Result<()> {
    // Work + Attempt uniqueness, row vector growth, and the two temporary
    // sets used in the deterministic depth/weight projection.
    use crate::palw_native_resource_v1::btree_node_envelope_bytes_v1 as node;
    const ROW: usize = 3 * node::<Hash64, ()>() + node::<usize, ()>() + 4 * std::mem::size_of::<(Uint512, Hash64)>();
    plan.add_checked(row.0, row.1, row.2, row.3, || {
        if let Some(owner) = memory.as_mut() {
            owner.grow_pending_memory_v1(ROW as u64).map_err(|e| super::pending(e.to_string()))?;
        }
        Ok(())
    })?;
    if let Some(owner) = memory {
        owner.materialized_v1();
    }
    Ok(())
}

impl Gc2ConfirmationRequestV1<'_> {
    /// Compatibility entry for callers which cannot retain a local cursor.
    pub fn minimal_follow_on_watch(
        &self,
        search: &Gc2ConfirmationSearchV1,
        on_path: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<MinimalSourceWatchV1> {
        match self.minimal_follow_on_page(search, &mut None, on_path)? {
            MinimalSourceWatchV1::ScanningProjection { .. } => Err(io::ErrorKind::WouldBlock.into()),
            observation => Ok(observation),
        }
    }

    /// Continue the *same* completed native sweep. In particular an equal
    /// DAA is not an equal selected state. No partial gap escapes.
    pub fn minimal_follow_on_page(
        &self,
        search: &Gc2ConfirmationSearchV1,
        saved: &mut Option<Box<MinimalFollowOnCursorV1>>,
        mut on_path: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<MinimalSourceWatchV1> {
        if self.binding.purpose != ConfirmationPurpose::MinimalSource {
            return Err(invalid("follow-on observation needs a minimal source request"));
        }
        search.scoped(self.award_block(), self.profile(), self.capacity)?;
        // A repeated work-table discovery can span multiple turns. Its
        // incomplete key prefix must never become a new projection basis.
        if saved.as_ref().is_some_and(|c| {
            !matches_page(
                (c.binding, c.award, c.work, &c.keys),
                (self.binding, self.award_block(), self.source.subject.work_key, search.keys()),
            )
        }) {
            *saved = None;
        }
        if search.has_more() && saved.is_none() {
            return Ok(MinimalSourceWatchV1::Scanning);
        }
        let limit = projection_limit(self.manifest.history.max_parent_reads);
        if limit == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if saved.is_none() {
            *saved = Some(Box::new(MinimalFollowOnCursorV1::new(self, search.keys())?));
        }
        let c = saved.as_deref_mut().ok_or_else(|| invalid("missing follow-on cursor"))?;
        for _ in 0..limit {
            let Some(&key) = c.keys.get(c.next) else { break };
            let item = self.selected_work(key)?.ok_or_else(|| invalid("retained follow-on Work no longer selected"))?;
            let row = (key, item.receipt.attempt, item.execution_anchor(), Uint512::from_le_bytes(item.receipt.weight_le));
            record(&mut c.plan, &mut c.memory, row)?;
            c.next += 1;
        }
        if c.next != c.keys.len() {
            return Ok(c.progress());
        }
        if c.retained.is_none() {
            c.retained = Some(c.plan.snapshot());
        }
        let state = self.parent;
        let done = visit_pending(
            limit,
            |after| {
                let Some(set) = state.minimal_pending_reviews_after(after, 1)?.pop() else { return Ok(None) };
                let claim = set.source.claim;
                if after.is_some_and(|old| claim <= old) {
                    return Err(invalid("non-advancing selected review cursor"));
                }
                if let Some(row) = self.pending_row(&set, &mut on_path)? {
                    record(&mut c.plan, &mut c.memory, row)?;
                }
                Ok(Some(claim))
            },
            &mut c.after,
        )?;
        if !done && c.after.is_some_and(|claim| state.has_pending_review_after(claim)) {
            return Ok(c.progress());
        }
        let finished = *saved.take().ok_or_else(|| invalid("missing complete follow-on cursor"))?;
        let (gap, count) = finished.retained.ok_or_else(|| invalid("missing follow-on basis"))?;
        Ok(MinimalSourceWatchV1::Shortfall(finished.plan.finish(gap, count)))
    }

    fn pending_row(
        &self,
        set: &crate::palw_minimal_review_v1::MinimalCandidateSetV1,
        on_path: &mut impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<Option<Row>> {
        let state = self.parent;
        let claim = set.source.claim;
        if claim == self.claim() || state.moe3_follow_on_resolved(claim)? || state.minimal_work_fault(claim)?.is_some() {
            return Ok(None);
        }
        let job = state.gc2_original_source(claim)?.ok_or_else(|| invalid("active review lost its Original"))?;
        job.check_manifest(&self.manifest)?;
        if job.subject.work_key != set.source.work_key
            || job.original_block != set.source.original_block
            || state.qf1_original_receipt(claim) != Some((job.original_block, job.deadline))
            || job.subject.attempt == self.source.subject.attempt
        {
            return Err(invalid("active follow-on review differs from selected Original"));
        }
        let (_, lease) = state.review_slot_owner(claim)?.ok_or_else(|| invalid("active review lost its lease"))?;
        let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("missing follow-on duty"))?;
        let elapsed = state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
        if !open_at(self.binding.candidate_daa, duty.elapsed_clock(elapsed)?.0, set.original_deadline_daa, set.original_deadline_ms)
            || state.winner_work_material_bytes(job.reservation).unwrap_or_default() == 0
            || state
                .fast_final_court_terminal(claim)?
                .is_some_and(|r| r.kind == crate::palw_state_v2::court6h::CourtTerminalKindV1::ClosedRefuted)
        {
            return Ok(None);
        }
        // The earlier Final must already be visible at the anchor. Two
        // parallel jobs on that anchor still contribute a single depth.
        let anchor = job.work.execution_anchor;
        if !on_path(self.award_block(), anchor)? || !on_path(anchor, self.selected_parent())? {
            return Ok(None);
        }
        let weight = crate::palw_gc2::work_weight(&job.work.ticket_target, &job.subject.ticket)
            .map_err(|_| invalid("ineligible pending follow-on Ticket"))?;
        Ok(Some((job.subject.work_key, job.subject.attempt, anchor, weight)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_review_uses_its_inclusive_daa_and_exclusive_consensus_clock() {
        assert!(open_at(80, 999, 80, 1000));
        assert!(!open_at(81, 999, 80, 1000));
        assert!(!open_at(80, 1000, 80, 1000));
    }

    #[test]
    fn an_unread_route_retries_its_row_after_the_first_sixty_four_and_does_not_buy_a_job() {
        let h = |n| Hash64::from_bytes([n; 64]);
        let mut position = None;
        let mut calls = Vec::new();
        let mut read = |after: Option<Hash64>| {
            let n = after.map_or(1, |old| old.as_bytes()[0] + 1);
            calls.push(n);
            Ok((n <= 130).then(|| h(n)))
        };
        assert!(!visit_pending(64, &mut read, &mut position).unwrap());
        assert_eq!(position, Some(h(64)));
        let error = visit_pending(
            64,
            |after| {
                if after == Some(h(66)) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                read(after)
            },
            &mut position,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(position, Some(h(66)));
        assert!(!visit_pending(64, &mut read, &mut position).unwrap());
        assert_eq!(position, Some(h(130)));
        assert!(visit_pending(64, read, &mut position).unwrap());
        assert_eq!(calls, (1..=131u8).collect::<Vec<_>>());
        assert!(visit_pending(64, |prior| Ok(prior), &mut position).is_err());
        assert_eq!(position, Some(h(130)));
    }

    #[test]
    fn monitor_basis_rejects_extension_same_daa_replacement_and_a_different_completed_sweep() {
        let h = Hash64::from_u64_word;
        let cut = Binding {
            purpose: ConfirmationPurpose::MinimalSource,
            claim: h(1),
            profile: h(2),
            selected_parent: h(3),
            parent_inner_root: h(4),
            candidate: h(3),
            candidate_daa: 77,
            pre_maturity_inner_root: h(4),
        };
        let keys = [h(9), h(10)];
        let old = (cut, h(5), h(6), keys.as_slice());
        assert!(matches_page(old, old));
        for new in [
            Binding { selected_parent: h(7), candidate: h(7), candidate_daa: 78, ..cut },
            Binding { selected_parent: h(8), candidate: h(8), ..cut },
            Binding { parent_inner_root: h(11), ..cut },
            Binding { candidate_daa: 78, ..cut },
        ] {
            assert!(!matches_page(old, (new, h(5), h(6), &keys)));
        }
        assert!(!matches_page(old, (cut, h(5), h(6), &[h(9), h(11)])));
        assert!(!matches_page(old, (cut, h(5), h(7), &keys)));
    }

    #[test]
    fn monitor_cannot_expand_a_small_history_budget() {
        assert_eq!(projection_limit(0), 0);
        assert_eq!(projection_limit(5), 5);
        assert_eq!(projection_limit(u32::MAX), 64);
    }
}
