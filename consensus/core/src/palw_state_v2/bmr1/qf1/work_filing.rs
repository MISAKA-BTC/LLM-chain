//! First objective CCU disclosure on the selected branch. The source is
//! authenticated by the carrier input, never by a free-standing address.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource;

#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
pub(super) struct Filing {
    decision: Hash64,
    case: Hash64,
    evidence: Hash64,
    source: Qf1FilingSource,
}
wire_struct!(Filing; Hash64, Hash64, Hash64, Qf1FilingSource);

impl Filing {
    fn matches(self, r: RecoveryReceipt) -> bool {
        self.decision == r.decision && self.decision == r.evidence_case && self.case == r.case && self.evidence == r.evidence
    }
    fn submitted_by(self, payer: Hash64) -> bool {
        self.source.funding.is_some_and(|(_, owner)| owner == payer)
    }
}

fn filing_key_for(claim: Hash64) -> Vec<u8> {
    row(WORK_FILING, claim.as_byte_slice())
}

pub(in crate::palw_state_v2) fn bind_work_filing(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    decision: Hash64,
    case: Hash64,
    evidence: Hash64,
    source: Qf1FilingSource,
) -> Result<(), PalwStateV2Error> {
    // No new writes for legacy contracts, even if disclosed after activation.
    if claim_split(&b.state, claim)? != CourtSplit::Finder40 {
        return Ok(());
    }
    let key = filing_key_for(claim);
    if read::<Filing>(&b.state, key.clone())?.is_some() {
        return Err(INVALID);
    }
    // No authenticated single payer is an explicit outcome. It cannot
    // block collection and cannot be replaced by a later re-submission.
    b.write_kernel_row_encoded_v1(TABLE, &key, Some(&Filing { decision, case, evidence, source }))
}

pub(super) fn submitted_work(
    state: &PalwChainStateV2,
    receipt: RecoveryReceipt,
    payer: Hash64,
) -> Result<Option<bool>, PalwStateV2Error> {
    let Some(filing) = read::<Filing>(state, filing_key_for(receipt.claim))? else { return Ok(None) };
    if filing.case != receipt.case {
        return Ok(None);
    }
    if !filing.matches(receipt) || claim_split(state, receipt.claim)? != CourtSplit::Finder40 {
        return Err(INVALID);
    }
    Ok(Some(filing.submitted_by(payer)))
}

pub(super) fn audit_filings(state: &PalwChainStateV2, route: &PalwKernelRouteStateV1) -> Result<(), PalwStateV2Error> {
    for entry in accounting::records(route, row(WORK_FILING, &[])) {
        let (claim, raw) = entry?;
        let filing: Filing = borsh::from_slice(raw).map_err(|_| INVALID)?;
        let fault = state.minimal_work_fault(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let point = state.minimal_work_fault_decision(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if claim_split(state, claim)? != CourtSplit::Finder40
            || filing.decision != point.block
            || filing.case != fault.id()
            || filing.evidence != fault.evidence
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(super) fn check_receipt(state: &PalwChainStateV2, receipt: RecoveryReceipt) -> Result<(), PalwStateV2Error> {
    let filing = read::<Filing>(state, filing_key_for(receipt.claim))?.ok_or(INVALID)?;
    if !filing.matches(receipt) || (filing.source.funding.is_none() && receipt.awarded != 0) {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::tx::TransactionOutpoint;
    #[test]
    fn first_disclosure_cannot_be_replaced_or_reused_for_another_case() {
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(4), h(5)), None, Default::default()));
        let rule = Finder40Fence { network_domain: h(4), responsibility_profile: h(8), activation_daa: 2 };
        let r = RecoveryReceipt {
            claim: h(6),
            decision: h(7),
            case: h(8),
            evidence: h(9),
            evidence_case: h(7),
            funding: PalwBondKeyV2(TransactionOutpoint::new(h(10), 0)),
            lot: 0,
            opening_sequence: 0,
            cap: 100,
            principal_debit: 10,
            finder_reserve: 4,
            initial_burn: 6,
            filing_daa: 4,
            finder_output: None,
            awarded: 0,
            terminal_burn: 0,
        };
        for (accepted, funded) in [(1, true), (2, false), (2, true)] {
            let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
            bind_court_split(&mut b, h(6), accepted, h(8), Some(rule)).unwrap();
            let source =
                Qf1FilingSource { transaction: h(11), funding: funded.then_some((TransactionOutpoint::new(h(12), 0), h(13))) };
            bind_work_filing(&mut b, h(6), h(7), h(8), h(9), source).unwrap();
            assert!(read::<Filing>(&parent, filing_key_for(h(6))).unwrap().is_none());
            if accepted < 2 {
                assert!(read::<Filing>(&b.state, filing_key_for(h(6))).unwrap().is_none());
                continue;
            }
            let replacement = Qf1FilingSource { transaction: h(15), funding: Some((TransactionOutpoint::new(h(16), 1), h(17))) };
            assert!(bind_work_filing(&mut b, h(6), h(7), h(8), h(9), replacement).is_err());
            assert_eq!(submitted_work(&b.state, r, h(13)).unwrap(), Some(funded));
            assert_eq!(submitted_work(&b.state, r, h(17)).unwrap(), Some(false));
            check_receipt(&b.state, r).unwrap();
            assert!(check_receipt(&b.state, RecoveryReceipt { evidence: h(18), ..r }).is_err());
            assert!(check_receipt(&b.state, RecoveryReceipt { decision: h(19), ..r }).is_err());
            assert!(check_receipt(&b.state, RecoveryReceipt { case: h(20), ..r }).is_err());
            if !funded {
                assert!(check_receipt(&b.state, RecoveryReceipt { awarded: 4, ..r }).is_err());
            }
            assert!(audit_filings(&b.state, b.state.kernel_route.as_ref().unwrap()).is_err());
        }
    }
}
