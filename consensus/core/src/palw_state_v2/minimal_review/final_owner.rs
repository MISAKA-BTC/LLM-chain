//! Provisional Final owner for the actual native dual-replay receipt.
//! The old public accounting view carries the real G14 actor; it does not mint
//! a PanelDraw, a P2 certificate, or settled confirmation Work.
use super::*;
impl PalwChainStateV2 {
    pub(crate) fn minimal_public_final_cut(
        &self,
        subject: &crate::palw_security_certification_v1::Fow1CertificationSubjectV1,
        daa: u64,
    ) -> io::Result<Option<super::super::qf1_terminal_court::PublicFinalReceipt>> {
        let claim = subject.source.claim;
        let Some(work) = self.minimal_work_record(claim)? else { return Ok(None) };
        let Some(approval) = self.verified_minimal_approval(claim)? else { return Ok(None) };
        let a = self.minimal_review_allocation(claim, ReviewRoleV1::G14)?.ok_or_else(|| invalid("Final lost real G14 allocation"))?;
        let c =
            work.set.candidates.iter().find(|c| Some(c.panel_id) == a.selected()).ok_or_else(|| invalid("Final G14 signer absent"))?;
        let Some(miner) = subject.producer() else { return Ok(None) };
        let Some(bond) = self.bond(&miner) else { return Ok(None) };
        let actor =
            crate::palw_tb1::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(c.signing_key));
        let source = &work.set.source;
        if source.work_key != subject.work
            || source.model != subject.class
            || source.original_block != approval.receipt().original_block
            || self.qf1_original_producer(claim, source.original_block) != Some(miner)
            || !subject.matches_original_receipt(self)
            || !self.fast_final_provisional_award_allowed(claim)?
            || daa > work.set.original_deadline_daa
            || self.fow1_public_original(claim) != Some(source.original_block)
            || crate::palw_tb1::exec_registration::bonded_beneficiary(&miner, bond.payout_payload) != subject.beneficiary
        {
            return Ok(None);
        }
        Ok(Some(super::super::qf1_terminal_court::PublicFinalReceipt {
            claim,
            approval: approval.receipt().accepted.block,
            actor,
            duty: a.id().as_bytes(),
            miner,
            payout: bond.payout_payload,
            final_daa: daa,
        }))
    }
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
