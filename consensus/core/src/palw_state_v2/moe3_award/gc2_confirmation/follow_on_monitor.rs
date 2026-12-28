//! A scheduling observation from one completed source search, never a proof,
//! payment instruction, signature permit or count of earned confirmations.
use super::{
    ConfirmationPurpose, Gc2ConfirmationRequestV1, Gc2ConfirmationSearchV1, Hash64, Uint512,
    follow_on::{FollowOnEstimate, Projection},
    invalid, io,
};
use crate::palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1;

#[derive(Debug)]
pub enum MinimalSourceWatchV1 {
    AwaitingBasis,
    Scanning,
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

impl Gc2ConfirmationRequestV1<'_> {
    /// Only the monitor calls this after selected_confirmation_v1 has
    /// re-opened every retained key and exhausted the current receipt page.
    pub fn minimal_follow_on_watch(
        &self,
        search: &Gc2ConfirmationSearchV1,
        mut on_path: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<MinimalSourceWatchV1> {
        if self.binding.purpose != ConfirmationPurpose::MinimalSource {
            return Err(invalid("follow-on observation needs a minimal source request"));
        }
        search.scoped(self.award_block(), self.profile(), self.capacity)?;
        if search.has_more() {
            return Ok(MinimalSourceWatchV1::Scanning);
        }
        let limit = projection_limit(self.manifest.history.max_parent_reads);
        if search.keys().len() > limit {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut plan = Projection::for_request(self);
        for &key in search.keys() {
            let item = self.selected_work(key)?.ok_or_else(|| invalid("retained follow-on Work no longer selected"))?;
            plan.add(key, item.receipt.attempt, item.execution_anchor(), Uint512::from_le_bytes(item.receipt.weight_le))?;
        }
        let (gap, count) = plan.snapshot();
        let state = self.parent;
        let mut after = None;
        for index in 0..=limit {
            // Read one active set at a time, never a vector of every seat
            // and key in the network. A missing page must not imply a gap.
            let Some(set) = state.minimal_pending_reviews_after(after, 1)?.pop() else {
                return Ok(MinimalSourceWatchV1::Shortfall(plan.finish(gap, count)));
            };
            if index == limit {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let claim = set.source.claim;
            if after.is_some_and(|old| claim <= old) {
                return Err(invalid("non-advancing selected review cursor"));
            }
            after = Some(claim);
            if claim == self.claim() || state.moe3_follow_on_resolved(claim)? || state.minimal_work_fault(claim)?.is_some() {
                continue;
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
            if !open_at(
                self.binding.candidate_daa,
                duty.elapsed_clock(elapsed)?.0,
                set.original_deadline_daa,
                set.original_deadline_ms,
            ) || state.winner_work_material_bytes(job.reservation).unwrap_or_default() == 0
                || state
                    .fast_final_court_terminal(claim)?
                    .is_some_and(|r| r.kind == crate::palw_state_v2::court6h::CourtTerminalKindV1::ClosedRefuted)
            {
                continue;
            }
            // The earlier Final must already be visible at the anchor. Two
            // parallel jobs on that anchor still contribute a single depth.
            let anchor = job.work.execution_anchor;
            if !on_path(self.award_block(), anchor)? || !on_path(anchor, self.selected_parent())? {
                continue;
            }
            let weight = crate::palw_gc2::work_weight(&job.work.ticket_target, &job.subject.ticket)
                .map_err(|_| invalid("ineligible pending follow-on Ticket"))?;
            plan.add(job.subject.work_key, job.subject.attempt, anchor, weight)?;
        }
        Err(io::ErrorKind::WouldBlock.into())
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
    fn monitor_cannot_expand_a_small_history_budget() {
        assert_eq!(projection_limit(0), 0);
        assert_eq!(projection_limit(5), 5);
        assert_eq!(projection_limit(u32::MAX), 64);
    }
}
