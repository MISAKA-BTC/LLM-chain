//! The Court releases its heavy payload independently of the original right
//! to issue. Keep the two committed block locators for local pruning and IBD
//! while the selected ledger still has an unspent, unexpired minimal Job.
//! This projection creates no new native owner, receipt, or source of credit.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OriginalPage {
    Live,
    Retained,
    Inventory,
    Award,
}

// Cheap negative filter for the cached pruning snapshot. Positive rows
// must be resolved on the authenticated state before a pin can be created.
pub(super) fn may_need_source(route: &PalwKernelRouteStateV1, claim: Hash64) -> bool {
    route.aux.contains_key(&(TABLE, [gc2_original_receipt::SOURCE_PREFIX, claim.as_byte_slice()].concat()))
        && !route.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_EXPIRED, claim)))
        && !route.aux.contains_key(&(TABLE, moe3_award::row(b'r', claim.as_byte_slice())))
}

impl PalwChainStateV2 {
    /// At most 64 receipt rows are examined, including filtered rows. A
    /// caller must still recheck the Final, release and candidate deadline.
    pub fn qf1_award_original_page(&self, after: Option<Hash64>) -> io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
        self.qf1_original_page(after, OriginalPage::Award)
    }

    /// Union used by local storage only. Keep Court's original page and
    /// material_required semantics intact for snapshot and terminal checks.
    pub fn qf1_source_inventory_page(&self, after: Option<Hash64>) -> io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
        self.qf1_original_page(after, OriginalPage::Inventory)
    }

    pub fn qf1_award_source_pending(&self, claim: Hash64) -> io::Result<bool> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        if !may_need_source(route, claim) || !self.fast_final_contract_exists(claim)? {
            return Ok(false);
        }
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "pending award differs from its accepted Original");
        let source = self.gc2_original_source(claim)?.ok_or_else(bad)?;
        if source.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
            return Ok(false);
        }
        if self.qf1_original_receipt(claim) != Some((source.original_block, source.deadline))
            || self.qf1_source_close(claim) != Some(source.work.execution_anchor)
            || self.qf1_deadlines(claim).is_none()
        {
            return Err(bad());
        }
        if self.minimal_failed_review(claim)?.is_some()
            || self.qf1_has_valid_refutation(claim)
            || self.fast_final_court_terminal(claim)?.is_some_and(|t| t.kind != court6h::CourtTerminalKindV1::ClosedVerified)
        {
            return Ok(false);
        }
        let offer = fast_jobs::execution::original_source_offer(route, &source)?;
        let exec_end = offer.offer.job.quote.deadline.checked_add(1).ok_or_else(bad)?;
        let end = match self.qf1_deferred_award_window(claim) {
            Some((owner, end)) if owner == source.reservation && end <= exec_end => end,
            Some(_) => return Err(bad()),
            None if route.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_WINDOW, claim))) => return Err(bad()),
            None => exec_end,
        };
        // Begin pinning before Court release. A pruned body must survive
        // even if the very block that closes the Court also drops its extent.
        Ok(self.last_point().ok_or_else(bad)?.daa_score < end)
    }
}
