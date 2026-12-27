//! Read-only preparation and reconciliation on the exact selected responsibility rows.
use super::*;
use crate::{
    palw_bond_budget_v1::{PalwBudgetClaimRowV1, PalwReporterIncomeBindingV1},
    palw_minimal_review_v1::court,
    palw_state_v2::palw_bond_budget_fold_v1::{
        legacy_queue_liability_id_v1, native_reporter_binding_id_v1, reporter_tranche_queue_v1,
    },
    palw_vesting_v1::palw_reporter_payout_key_v1,
};
use std::io;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl PalwChainStateV2 {
    /// Determine precommitment inputs before disclosure. This does not decide
    /// liability, reserve a turn or extend a deadline. The carrier's own clock,
    /// retained facts and signed roles are checked again by the accepting fold.
    pub fn minimal_work_reporter_offences(&self, payload: &[u8]) -> io::Result<Vec<(Hash64, Hash64)>> {
        self.minimal_work_reporter_targets(payload, None)
    }

    pub fn minimal_work_reporter_targets(&self, payload: &[u8], reporter: Option<PalwBondKeyV2>) -> io::Result<Vec<(Hash64, Hash64)>> {
        let case = court::WorkFactsCaseV1::decode(payload)?;
        let claim = case.claim;
        // A disclosure stays independently admissible. Historical WorkFault
        // records had no authenticated submitter and cannot fund this route.
        if claim_split(self, claim).map_err(io::Error::other)? != CourtSplit::Finder40 {
            return Ok(Vec::new());
        }
        let point = self.last_point().ok_or_else(|| invalid("missing selected point"))?;
        let set = self.minimal_review_candidate_set(claim)?.ok_or_else(|| invalid("missing signed candidates"))?;
        if self.minimal_failed_review(claim)?.is_some()
            || self.minimal_work_fault(claim)?.is_some()
            || self.fast_final_payload_release(claim)?.is_some()
            || !self.fast_court_window(claim)?.is_some_and(|w| {
                w.work_facts_open_at(w.selected_ms, point.daa_score, set.original_deadline_ms, set.original_deadline_daa)
            })
        {
            return Err(invalid("no open work-facts opportunity"));
        }
        let facts = self.minimal_review_facts(claim)?.ok_or_else(|| invalid("missing signed execution facts"))?;
        let work = self.verify_retained_canonical_job_work(claim, &facts)?;
        let proof = court::verify_native_work_facts_fault(self, &work, &facts, &case.evidence)?
            .ok_or_else(|| invalid("work facts do not establish a contradiction"))?;
        let evidence = proof.receipt().evidence;
        let actors = self.minimal_work_filing_actors(&proof, reporter)?;
        Ok(actors.iter().map(|actor| (minimal_work_offence_id(actor), evidence)).collect())
    }

    /// Client preflight only. Neither the object gate nor native budget
    /// admission is implied by a successful selected-state read.
    pub fn qf1_reporter_can_reveal(&self, offence: Hash64, reporter: PalwBondKeyV2, salt: &[u8; 32], daa: u64) -> io::Result<bool> {
        let Some(receipt) = self.qf1_bmr1_recovery(offence) else { return Ok(false) };
        let Some(pending) = self.reward_pending(&offence) else { return Ok(false) };
        let Some(conviction) = self.consumed_offence(&offence) else { return Ok(false) };
        if self.last_point().is_none_or(|p| daa < p.daa_score)
            || !pending.accepts_reveals()
            || daa > pending.reveal_until
            || receipt.evidence != pending.evidence_id
            || pending.amount != receipt.finder_reserve
            || pending.amount == 0
            || receipt.claim != conviction.claim_id
            || receipt.funding.0 != conviction.accused
            || reporter.0 == conviction.accused
            || receipt.principal_debit != conviction.collected
            || receipt.awarded != 0
            || receipt.terminal_burn != 0
            || receipt.finder_output.is_some()
        {
            return Ok(false);
        }
        let commitment = palw_reporter_commitment_v1(&offence, &pending.evidence_id, &reporter, salt);
        let Some(committed) = self.reporter_commitment_of(&commitment, &reporter) else { return Ok(false) };
        if committed.reporter != reporter
            || committed.committed_daa >= receipt.filing_daa
            || committed.committed_daa >= conviction.accepted_daa
            || pending.best.is_some_and(|best| (best.committed_daa, best.commitment) <= (committed.committed_daa, commitment))
        {
            return Ok(false);
        }
        Ok(submitted(self, receipt, reporter, conviction.kind).map_err(io::Error::other)?
            && independent(self, offence, receipt.claim, reporter).map_err(io::Error::other)?)
    }

    pub fn qf1_reporter_first_filing(&self, claim: Hash64) -> io::Result<Option<(Hash64, Hash64, u64)>> {
        read(self, row(FILING, claim.as_byte_slice())).map_err(io::Error::other)
    }

    /// The evidence digest in candidate_inputs is over the complete signed
    /// disclosure payload. A caller still has to prove the mismatch using the
    /// same original and close before submitting its fee-bearing commitment.
    pub fn qf1_reporter_terminal_offences(
        &self,
        claim: Hash64,
        payload: &[u8],
        reporter: PalwBondKeyV2,
    ) -> io::Result<Vec<(Hash64, Hash64)>> {
        let carrier = crate::palw_tb1::qf1_terminal_carrier::Qf1TerminalCarrier::decode(payload)
            .map_err(|_| invalid("malformed Court disclosure"))?;
        if self.qf1_original_receipt(claim).is_none_or(|(block, _)| block != carrier.original_block)
            || self.qf1_reporter_first_filing(claim)?.is_some()
        {
            return Err(invalid("disclosure not for a selected unfiled Original"));
        }
        let evidence =
            Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/QF1/evidence/v1").chain_update(payload).finalize().into());
        let mut ids = Vec::new();
        for panel in [false, true] {
            if let Some(offence) = self.qf1_bmr1_offence(claim, panel)
                && self.consumed_offence(&offence).is_none()
                && independent(self, offence, claim, reporter).map_err(io::Error::other)?
            {
                ids.push((offence, evidence));
            }
        }
        Ok(ids)
    }

    /// Finance uses a distinct liability key for migrated awards. Never
    /// reconstruct a missing binding by searching the recipient's address.
    pub fn qf1_reporter_income(&self, offence: Hash64) -> Option<(&PalwReporterIncomeBindingV1, Option<&PalwBudgetClaimRowV1>)> {
        let book = self.bond_budget()?;
        let award = native_reporter_binding_id_v1(offence);
        if let Some(binding) = book.reporter_income.get(&award) {
            return Some((binding, book.claim_row(&award)));
        }
        let queue = palw_reporter_payout_key_v1(&offence);
        Some((book.reporter_income.get(&legacy_queue_liability_id_v1(queue))?, None))
    }

    /// The selected tranche receipt is keyed by prior queued progress. The
    /// queue disappearing alone does not certify payment after pruning.
    pub fn qf1_reporter_tranche_key(offence: Hash64, prior_queued: u64) -> Hash64 {
        reporter_tranche_queue_v1(native_reporter_binding_id_v1(offence), prior_queued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reporter_read_never_invents_an_offence_or_a_missing_income_receipt() {
        let state = PalwChainStateV2::genesis();
        let id = Hash64::from_bytes([1; 64]);
        let reporter = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id, 0));
        assert!(!state.qf1_reporter_can_reveal(id, reporter, &[1; 32], 0).unwrap());
        assert!(state.qf1_reporter_income(id).is_none());
        assert!(state.qf1_reporter_terminal_offences(id, b"QF1", reporter).is_err());
        assert!(state.minimal_work_reporter_offences(b"MNRFLT02").is_err());
        let key = PalwChainStateV2::qf1_reporter_tranche_key;
        assert_ne!(key(id, 0), key(id, 1));
        assert_ne!(key(id, 0), key(Hash64::default(), 0));
    }
}
