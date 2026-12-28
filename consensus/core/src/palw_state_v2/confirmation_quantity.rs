//! Purchasing observation up to the original threshold. Only selected, still
//! eligible successors can offset demand. This never grants release authority.
use crate::Hash64;
use kaspa_math::Uint512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationQuantity {
    pub required_depth: u64,
    /// Distinct anchors, capped at required_depth.
    pub certified_depth: u64,
    pub missing_depth: u64,
    /// None on G14, whose original policy has no GC2 weight threshold.
    pub work: Option<ConfirmationWork>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationWork {
    pub required_le_hex: Hash64,
    /// Full-width authenticated weight up to the required amount.
    pub certified_le_hex: Hash64,
    pub missing_le_hex: Hash64,
}

impl ConfirmationQuantity {
    pub(super) fn g14(required_depth: u64, certified: u64) -> Self {
        let certified_depth = required_depth.min(certified);
        Self { required_depth, certified_depth, missing_depth: required_depth - certified_depth, work: None }
    }

    pub(super) fn gc2(required_depth: u32, missing_depth: u32, required: Uint512, missing: Uint512) -> Self {
        // Both remainders are outputs of the same bounded, positive-only
        // selection pass. Do not re-run the selection on a different branch.
        Self {
            required_depth: required_depth.into(),
            certified_depth: (required_depth - missing_depth).into(),
            missing_depth: missing_depth.into(),
            work: Some(ConfirmationWork {
                required_le_hex: Hash64::from_bytes(required.to_le_bytes()),
                certified_le_hex: Hash64::from_bytes((required - missing).to_le_bytes()),
                missing_le_hex: Hash64::from_bytes(missing.to_le_bytes()),
            }),
        }
    }

    /// Independent thresholds. Check the selected tip and all other economic
    /// gates again before consuming the result.
    pub fn needs_follow_on(&self) -> bool {
        self.missing_depth != 0 || self.work.is_some_and(|w| w.missing_le_hex != Hash64::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g14_depth_shortfall_never_creates_a_gc2_work_requirement() {
        let q = ConfirmationQuantity::g14(3, 1);
        assert_eq!((q.missing_depth, q.work, q.needs_follow_on()), (2, None, true));
        assert!(!ConfirmationQuantity::g14(3, 4).needs_follow_on());
    }

    #[test]
    fn gc2_follow_on_keeps_full_width_work_separate_from_anchor_depth() {
        let mut high = [0; 64];
        high[63] = 1;
        let weight = Uint512::from_le_bytes(high);
        let count_short = ConfirmationQuantity::gc2(2, 1, weight, Uint512::ZERO);
        assert_eq!(count_short.work.unwrap().certified_le_hex, Hash64::from_bytes(high));
        assert!(count_short.needs_follow_on());
        let work_short = ConfirmationQuantity::gc2(2, 0, weight, Uint512::from(1u64));
        assert_eq!(work_short.missing_depth, 0);
        assert_eq!(work_short.work.unwrap().missing_le_hex, Hash64::from_bytes(Uint512::from(1u64).to_le_bytes()));
        assert!(work_short.needs_follow_on());
        assert!(!ConfirmationQuantity::gc2(2, 0, weight, Uint512::ZERO).needs_follow_on());
    }
}

/// Source of a scheduling observation. A deferred award uses its own signed
/// award and quote limits even after both have elapsed. A minimal source is
/// still pre-issuance and must pass the current reservation checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationContext {
    pub claim: Hash64,
    pub selected_parent: Hash64,
    pub selected_daa: u64,
    pub original_block: Hash64,
    pub original_deadline_daa: u64,
    pub reservation: Hash64,
    pub work: Hash64,
    pub quote_deadline_daa: u64,
    pub reservation_expires_at: Option<u64>,
    pub last_award_daa: Option<u64>,
    pub award_block: Option<Hash64>,
    /// The original G14 archive holds the Attempt label and Work owner.
    /// Never expand a historical label into a GC2 Ticket or Attempt key.
    pub attempt_label: [u8; 32],
    pub gc2: Option<ConfirmationTicket>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationTicket {
    pub profile: Hash64,
    pub attempt: Hash64,
    pub execution_anchor: Hash64,
    pub exec_slot: u64,
    pub ticket: [u8; 32],
}

impl super::PalwChainStateV2 {
    /// Reopen the same source at the pinned tip. Call on every pass, including
    /// restart or a same-DAA switch. An observation never survives an unknown
    /// parent, unresolved Court, loss of certification or expired reservation.
    pub fn moe3_confirmation_context(&self, claim: Hash64, selected_parent: Hash64) -> std::io::Result<Option<ConfirmationContext>> {
        use std::io::ErrorKind::{InvalidData, WouldBlock};
        let point = self.last_point().filter(|p| p.block == selected_parent).ok_or(WouldBlock)?;
        let Some((original_block, original_deadline_daa)) = self.qf1_original_receipt(claim) else {
            return if self.qf1_original_recorded(claim) { Err(InvalidData.into()) } else { Ok(None) };
        };
        if !self.qf1_confirmation_clear(claim)? || self.qf1_expired_award(claim).is_some() {
            return Ok(None);
        }
        let source = self.gc2_original_source(claim)?;
        let gc2 = if let Some(s) = &source {
            if (s.original_block, s.deadline) != (original_block, original_deadline_daa) || s.subject.original_id != claim {
                return Err(InvalidData.into());
            }
            if !crate::palw_gc2::registration::funds_court_fault(s.version)
                || self.gc2_consensus_fault_receipt(s.work.protocol_profile)?.is_some()
            {
                return Ok(None);
            }
            let Some(own) = self.gc2_confirmation_receipt(s.subject.work_key)? else { return Ok(None) };
            if own.original != claim || own.attempt != s.subject.attempt || own.execution_anchor != s.work.execution_anchor {
                return Err(InvalidData.into());
            }
            Some(ConfirmationTicket {
                profile: s.work.protocol_profile,
                attempt: s.subject.attempt,
                ticket: s.subject.ticket,
                execution_anchor: s.work.execution_anchor,
                exec_slot: s.work.exec_slot,
            })
        } else {
            None
        };

        if let Some(award) = self.confirmation_award(claim)? {
            let Some(view) = self.moe3_deferred_custody_view(claim).map_err(|_| InvalidData)? else { return Ok(None) };
            if view.phase != super::moe3_award::DeferredCustodyPhase::Locked
                || view.worker_forfeiture.is_some()
                || view.maturity.is_some()
                || !self.qf1_v5_release_court_ready(claim, point.daa_score).map_err(|_| InvalidData)?
            {
                return Ok(None);
            }
            let route = self.kernel_route.as_ref().ok_or(InvalidData)?;
            let terms = super::qf1_terminal_court::deferred_award_contract(route, claim).ok_or(InvalidData)?;
            let funding = self.moe3_issued_funding(claim).ok_or(InvalidData)?;
            // GC2 ownership includes the full source reservation, Work and
            // Attempt checks in consumption_matches_source.
            if !self.confirmation_owners_match(claim, &award, &funding)? {
                return Err(InvalidData.into());
            }
            return Ok(Some(ConfirmationContext {
                claim,
                selected_parent,
                selected_daa: point.daa_score,
                original_block,
                original_deadline_daa,
                reservation: award.reservation,
                work: award.work,
                quote_deadline_daa: award.deadline,
                reservation_expires_at: None,
                last_award_daa: Some(terms.last_award_daa),
                award_block: Some(award.block),
                attempt_label: funding.attempt,
                gc2,
            }));
        }

        let Some(s) = source else { return Ok(None) };
        let Some(offer) = self.minimal_review_original_offer(claim)? else { return Ok(None) };
        let Some(finality) = self.minimal_native_final_receipt(claim)? else { return Ok(None) };
        let reference = crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference {
            claim,
            attempt: crate::palw_gc2::container_attempt_label(s.subject.attempt),
            close: s.work.execution_anchor,
            slot: s.work.exec_slot,
            reservation: s.reservation,
        };
        // A restored slot alone does not make a settled attempt reusable.
        if self.moe3_work_consumed(s.subject.work_key) || reference.check_parent_unspent(self).is_err() {
            return Err(InvalidData.into());
        }
        let row = match reference.reservation_status(self, point.daa_score) {
            Ok(row) => row,
            Err((std::io::ErrorKind::TimedOut | std::io::ErrorKind::AlreadyExists, _)) => return Ok(None),
            Err((kind, reason)) => return Err(std::io::Error::new(kind, reason)),
        };
        let crate::palw_bond_budget_v1::PalwBudgetOriginV1::FastExecBound { expires_at, .. } = row.origin else {
            return Err(InvalidData.into());
        };
        let expiry = match self.qf1_deferred_award_window(claim) {
            Some((owner, end)) if owner == s.reservation => end.min(expires_at),
            Some(_) => return Err(InvalidData.into()),
            None => expires_at,
        };
        if offer.offer.version != 2
            || offer.offer.review.is_none()
            || finality.work() != s.subject.work_key
            || self.minimal_review_fee_finalization(offer.id())?.is_none()
            || point.daa_score > offer.offer.job.quote.deadline
        {
            return Ok(None);
        }
        Ok(Some(ConfirmationContext {
            claim,
            selected_parent,
            selected_daa: point.daa_score,
            original_block,
            original_deadline_daa,
            reservation: s.reservation,
            work: s.subject.work_key,
            quote_deadline_daa: offer.offer.job.quote.deadline,
            reservation_expires_at: Some(expiry),
            last_award_daa: None,
            award_block: None,
            attempt_label: crate::palw_gc2::container_attempt_label(s.subject.attempt),
            gc2,
        }))
    }
}

impl ConfirmationContext {
    /// Compare the unsigned observation with the reference in the original
    /// signed Group before planning a minimal, pre-issuance follow-on. The
    /// Original was already accepted; its exclusive input window is not a
    /// second deadline for subsequent confirmations.
    pub fn matches_unissued(
        &self,
        reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        tip: Hash64,
        candidate_daa: u64,
    ) -> bool {
        self.selected_parent == tip
            && self.award_block.is_none()
            && self.last_award_daa.is_none()
            && self.reservation_expires_at.is_some_and(|end| candidate_daa < end)
            && (self.selected_daa..=self.quote_deadline_daa).contains(&candidate_daa)
            && self.claim == reference.claim
            && self.reservation == reference.reservation
            && self.attempt_label == reference.attempt
            && self.gc2.is_some_and(|t| {
                t.execution_anchor == reference.close
                    && t.exec_slot == reference.slot
                    && crate::palw_gc2::container_attempt_label(t.attempt) == reference.attempt
            })
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;

    #[test]
    fn minimal_context_requires_the_signed_slot_and_preserves_the_last_quote_daa() {
        let h = Hash64::from_u64_word;
        let attempt = crate::palw_gc2::container_attempt_label(h(2));
        let job = Moe2AwardReference { claim: h(1), attempt, close: h(4), slot: 5, reservation: h(6) };
        let context = ConfirmationContext {
            claim: job.claim,
            selected_parent: h(7),
            selected_daa: 20,
            original_block: h(8),
            original_deadline_daa: 15,
            reservation: job.reservation,
            work: h(9),
            quote_deadline_daa: 21,
            reservation_expires_at: Some(22),
            last_award_daa: None,
            award_block: None,
            attempt_label: attempt,
            gc2: Some(ConfirmationTicket {
                profile: h(10),
                attempt: h(2),
                execution_anchor: job.close,
                exec_slot: job.slot,
                ticket: [11; 32],
            }),
        };
        assert!(!context.matches_unissued(job, h(7), 19));
        assert!(context.matches_unissued(job, h(7), 20));
        assert!(context.matches_unissued(job, h(7), 21));
        assert!(!context.matches_unissued(job, h(7), 22));
        assert!(!context.matches_unissued(job, h(12), 20));
        for other in [
            Moe2AwardReference { slot: 6, ..job },
            Moe2AwardReference { claim: h(13), ..job },
            Moe2AwardReference { close: h(14), ..job },
            Moe2AwardReference { reservation: h(15), ..job },
            Moe2AwardReference { attempt: [16; 32], ..job },
        ] {
            assert!(!context.matches_unissued(other, h(7), 20));
        }
        let earlier = ConfirmationContext { reservation_expires_at: Some(21), ..context };
        assert!(!earlier.matches_unissued(job, h(7), 21));
        let issued = ConfirmationContext { award_block: Some(h(17)), ..context };
        assert!(!issued.matches_unissued(job, h(7), 21));
    }
}
