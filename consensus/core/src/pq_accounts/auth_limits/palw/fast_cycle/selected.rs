//! Only the accepting block reopens these selected originals. A later
//! mergeset occurrence does not execute the admission a second time.
use super::*;
use crate::{
    palw_state_v2::PalwChainStateV2,
    pq_accounts::auth_limits::{Declaration, Scheme, TX_MAX, native_static, rechecks::minimal::Admission},
};

fn additional(candidates: usize, miner: bool, approvals: usize) -> io::Result<u64> {
    let seats = candidates
        .checked_mul(2)
        .and_then(|n| n.checked_add(usize::from(miner)))
        .and_then(|n| n.checked_add(approvals))
        .ok_or_else(invalid)?;
    u64::try_from(seats).map_err(|_| invalid())
}

/// Payload-only quote. The accepting block must also check the exact input
/// with reserve_minimal_review_tx before opening an optional finder payment.
pub fn minimal_review_rechecks(state: Option<&PalwChainStateV2>, payload: &[u8]) -> io::Result<u64> {
    selected_rechecks(state, payload, false).map(|(cost, _)| cost)
}

impl crate::pq_accounts::auth_limits::Block {
    pub fn minimal_review_tx_rechecks(state: Option<&PalwChainStateV2>, tx: &crate::tx::Transaction) -> io::Result<u64> {
        selected_rechecks(state, &tx.payload, super::super::qf1::all_payer(tx)).map(|(cost, _)| cost)
    }

    /// Run only at accepting-block admission. A delayed source must not
    /// grant a second set of prepaid checks to the current candidate.
    pub fn reserve_minimal_review_tx(&mut self, state: Option<&PalwChainStateV2>, tx: &crate::tx::Transaction) -> io::Result<()> {
        let (checks, plan) = selected_rechecks(state, &tx.payload, super::super::qf1::all_payer(tx))
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let Some(plan) = plan else { return Ok(()) };
        let extra = Scheme::MlDsa87.cost().times(checks)?;
        let subtotal = native_static(tx)?.add_checked(extra)?;
        if !subtotal.fits(TX_MAX) {
            return Err(invalid());
        }
        self.reserve(extra, Declaration::default())?.finish()?;
        self.review_source = Some((subtotal, plan));
        Ok(())
    }
}

fn selected_rechecks(state: Option<&PalwChainStateV2>, payload: &[u8], has_payer: bool) -> io::Result<(u64, Option<Admission>)> {
    let (claim, miner, fault, role) = match payload.first_chunk::<8>() {
        Some(review::miner::MINER_ADMISSION_TAG) => (review::miner::MinimalMinerAdmissionV1::claim_hint(payload)?, false, false, None),
        Some(review::APPROVAL_TAG) => {
            let approval = review::decode_approval(payload)?.0;
            (approval.claim, true, false, Some(approval.role))
        }
        Some(review::court::WORK_FAULT_TAG) => (fault_claim(payload)?, false, true, None),
        _ => return Ok((0, None)),
    };
    let state = state.ok_or(io::ErrorKind::WouldBlock)?;
    // A premature trigger has no work to reopen. Once selected work
    // exists, its source and snapshot cannot disappear into a zero quote.
    let work = if miner || fault {
        let Some(work) = state.minimal_review_candidate_set(claim)? else { return Ok((0, None)) };
        Some(work)
    } else {
        None
    };
    let Some(terms) = state.minimal_review_original_offer(claim)?.and_then(|o| o.offer.review) else {
        return if work.is_some() { Err(invalid()) } else { Ok((0, None)) };
    };
    let frozen = state.minimal_review_candidate_snapshot(terms.candidate_snapshot)?.ok_or_else(invalid)?;
    let mut roles = [false; 2];
    if let Some(role) = role {
        roles[role.index()] = true;
    }
    let mut approvals = 0;
    if let Some(work) = work {
        if work.candidates != frozen.candidates || work.source.claim != claim {
            return Err(invalid());
        }
        if fault {
            for role in [review::ReviewRoleV1::G14, review::ReviewRoleV1::GateC] {
                if state.minimal_review_signed_approval(claim, role)?.is_some() {
                    approvals += 1;
                    roles[role.index()] = true;
                }
            }
        }
    }
    let receipts = additional(frozen.candidates.len(), miner, approvals)?;
    let payer = fault && has_payer && state.minimal_review_finder_uses_payer(claim)?;
    let checks = receipts.checked_add(u64::from(payer)).ok_or_else(invalid)?;
    Ok((checks, Some(Admission { candidates: frozen.candidates.len(), attribute_miner: fault, roles })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_trigger_and_frozen_signers_share_the_transaction_and_block_limits() {
        use crate::{
            pq_accounts::auth_limits::{Block, Scheme},
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::Transaction,
        };
        let case = review::court::WorkFactsCaseV1 {
            version: 2,
            claim: Hash64::from_u64_word(9),
            evidence: review::court::WorkFactsEvidenceV1::InteriorEos { opening: vec![1] },
        };
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, case.encode().unwrap());
        let mut meter = Block::default();
        meter.reserve_native(&tx).unwrap();
        let before = meter.used();
        assert!(meter.reserve_ml_recheck(&tx, additional(8, false, 1).unwrap()).is_err());
        assert_eq!(meter.used(), before);
        meter.reserve_ml_recheck(&tx, additional(7, false, 2).unwrap()).unwrap();
        assert_eq!(meter.used(), Scheme::MlDsa87.cost().times(18).unwrap());
    }

    #[test]
    fn original_enrollment_and_repeated_miner_are_separate_from_the_fresh_trigger() {
        assert_eq!(additional(2, false, 0).unwrap(), 4);
        assert_eq!(additional(2, true, 0).unwrap(), 5);
        assert_eq!(additional(2, false, 2).unwrap(), 6);
        assert!(additional(usize::MAX, true, 1).is_err());
        assert_eq!(minimal_review_rechecks(None, release::CERTIFICATE_TAG).unwrap(), 0);
        assert!(minimal_review_rechecks(None, review::APPROVAL_TAG).is_err());
    }
}
