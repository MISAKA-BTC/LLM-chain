//! Provisional Final owner for the actual native dual-replay receipt.
//! The old public accounting view carries the real G14 actor; it does not mint
//! a PanelDraw, a P2 certificate, or settled confirmation Work.
use super::super::{court6h::CourtTerminalKindV1, qf1_terminal_court::PublicFinalReceipt};
use super::*;
use crate::palw_security_certification_v1::Fow1CertificationSubjectV1;

/// This single read can serve the native and public parts of the same
/// Final only while its selected state is immutably borrowed. It cannot
/// be reconstructed from a retained token, or carried across a write.
pub(in crate::palw_state_v2) struct FinalReview<'a> {
    state: &'a PalwChainStateV2,
    approval: VerifiedMinimalApprovalV1,
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn final_review(&self, claim: Hash64) -> io::Result<Option<FinalReview<'_>>> {
        let Some(approval) = self.verified_minimal_approval(claim)? else { return Ok(None) };
        if approval.receipt().claim != claim {
            return Err(invalid("Final approval belongs to a different claim"));
        }
        Ok(Some(FinalReview { state: self, approval }))
    }

    /// An issued award remains in custody. This predicate authorizes only the
    /// original one-time award; it never grants confirmation work or spendable value.
    pub(crate) fn fast_final_provisional_award_allowed(&self, claim: Hash64) -> io::Result<bool> {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        if !self.fast_final_contract_exists(claim)? {
            return Ok(true);
        }
        if !self.fast_final_original_paid(claim)? {
            return Ok(false);
        }
        let Some(review) = self.final_review(claim)? else { return Ok(false) };
        review.unrefuted()
    }
}

fn selected_route(state: &PalwChainStateV2, expected: Hash64, route: &PalwKernelRouteStateV1, claim: Hash64) -> bool {
    expected == claim && state.kernel_route.as_ref().is_some_and(|selected| std::ptr::eq(selected, route))
}

impl FinalReview<'_> {
    pub(in crate::palw_state_v2) fn receipt(&self) -> &MinimalProvisionalApprovalV1 {
        self.approval.receipt()
    }

    /// The window reader may use this evidence only on the same borrowed
    /// route. Neither a claim ID nor equal receipt bytes identify a branch.
    pub(in crate::palw_state_v2) fn approval_on(
        &self,
        route: &PalwKernelRouteStateV1,
        claim: Hash64,
    ) -> io::Result<MinimalProvisionalApprovalV1> {
        if !selected_route(self.state, self.receipt().claim, route, claim) {
            return Err(invalid("Final approval is not from this selected route"));
        }
        Ok(*self.receipt())
    }

    fn unrefuted(&self) -> io::Result<bool> {
        let claim = self.receipt().claim;
        Ok(!self.state.qf1_has_valid_refutation(claim)
            && !self
                .state
                .fast_final_court_terminal_for(claim, Some(self))?
                .is_some_and(|terminal| terminal.kind != CourtTerminalKindV1::ClosedVerified))
    }

    pub(in crate::palw_state_v2) fn public_cut(
        &self,
        subject: &Fow1CertificationSubjectV1,
        daa: u64,
    ) -> io::Result<Option<PublicFinalReceipt>> {
        let state = self.state;
        let claim = subject.source.claim;
        if self.receipt().claim != claim || !state.minimal_final_unmarked(claim) || state.minimal_selected_work(claim)?.is_none() {
            return Ok(None);
        }
        let Some(work) = state.minimal_work_record(claim)? else { return Ok(None) };
        let a = state.minimal_review_allocation(claim, ReviewRoleV1::G14)?.ok_or_else(|| invalid("Final lost real G14 allocation"))?;
        let c =
            work.set.candidates.iter().find(|c| Some(c.panel_id) == a.selected()).ok_or_else(|| invalid("Final G14 signer absent"))?;
        let Some(miner) = subject.producer() else { return Ok(None) };
        let Some(bond) = state.bond(&miner) else { return Ok(None) };
        let actor =
            crate::palw_tb1::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(c.signing_key));
        let source = &work.set.source;
        if source.work_key != subject.work
            || source.model != subject.class
            || source.original_block != self.receipt().original_block
            || state.qf1_original_producer(claim, source.original_block) != Some(miner)
            || !subject.matches_original_receipt(state)
            || (state.fast_final_contract_exists(claim)? && (!state.fast_final_original_paid(claim)? || !self.unrefuted()?))
            || daa > work.set.original_deadline_daa
            || state.fow1_public_original(claim) != Some(source.original_block)
            || crate::palw_tb1::exec_registration::bonded_beneficiary(&miner, bond.payout_payload) != subject.beneficiary
        {
            return Ok(None);
        }
        Ok(Some(PublicFinalReceipt {
            claim,
            approval: self.receipt().accepted.block,
            actor,
            duty: a.id().as_bytes(),
            miner,
            payout: bond.payout_payload,
            final_daa: daa,
        }))
    }
}

impl PalwChainStateV2 {
    /// This is an identity view of actual native evidence, not a legacy vote.
    pub fn minimal_final_replay_identity(&self, claim: Hash64) -> io::Result<Option<([u8; 64], Hash64)>> {
        let Some(work) = self.minimal_work_record(claim)? else { return Ok(None) };
        if self.verified_minimal_approval(claim)?.is_none() {
            return Ok(None);
        }
        let a = self.minimal_review_allocation(claim, ReviewRoleV1::G14)?.ok_or_else(|| invalid("Final lost G14 assignment"))?;
        let c =
            work.set.candidates.iter().find(|c| Some(c.panel_id) == a.selected()).ok_or_else(|| invalid("Final lost G14 actor"))?;
        let actor =
            crate::palw_tb1::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(c.signing_key));
        Ok(Some((a.id().as_bytes(), actor)))
    }
}

#[test]
fn final_review_reuse_requires_the_same_borrowed_route_and_claim() {
    let mut state = PalwChainStateV2::genesis();
    let claim = Hash64::from_u64_word(41);
    let other = Hash64::from_u64_word(42);
    state.kernel_route = Some(PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(claim, other),
        None,
        Default::default(),
    ));
    let route = state.kernel_route.as_ref().unwrap();
    assert!(selected_route(&state, claim, route, claim));
    assert!(!selected_route(&state, claim, route, other));
    // Even a byte-identical restore requires a fresh authenticated read.
    let restored = (*route).clone();
    assert!(!selected_route(&state, claim, &restored, claim));
}
