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

// Only an individual CCU collection has this consumed-offence/receipt
// pair. The aggregate Court contract and other BMR1 collectors do not
// enter this run. All actors are written by one synchronous bind().
#[derive(Default)]
pub(in crate::palw_state_v2) struct WorkDisclosure {
    filing: Option<(Hash64, Filing)>,
    claim: Option<Hash64>,
    offences: [Hash64; 3],
    used: usize,
}

fn filing_claim(key: &[u8]) -> Result<Option<Hash64>, PalwStateV2Error> {
    let Some(id) = key.strip_prefix(PREFIX).and_then(|k| k.strip_prefix(&[WORK_FILING])) else { return Ok(None) };
    Ok(Some(Hash64::from_bytes(id.try_into().map_err(|_| INVALID)?)))
}

// Read the child even on detach. A later journal must never substitute
// another payer or promote a disclosure with no authenticated funding.
pub(super) fn check_selected(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entry: &PalwDeltaEntryV2,
) -> Result<(), PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { return Ok(()) };
    let Some(claim) = filing_claim(key)? else { return Ok(()) };
    let bytes = new.as_ref().ok_or(INVALID)?;
    if old.is_some()
        || state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key.clone()))) != Some(bytes)
        || claim_split(state, claim)? != CourtSplit::Finder40
        || borsh::from_slice::<Filing>(bytes).map_err(|_| INVALID)?.decision != point.block
    {
        return Err(INVALID);
    }
    Ok(())
}

impl WorkDisclosure {
    pub(in crate::palw_state_v2) fn observe(
        &mut self,
        entry: &PalwDeltaEntryV2,
        prior: Option<&PalwDeltaEntryV2>,
    ) -> Result<(), PalwStateV2Error> {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { return Ok(()) };
        if let Some(claim) = filing_claim(key)? {
            if old.is_some() || self.used != 0 || self.filing.is_some() {
                return Err(INVALID);
            }
            let record = borsh::from_slice(new.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            self.filing = Some((claim, record));
            return Ok(());
        }
        let Some(PalwDeltaEntryV2::ConsumedOffence { key: id, old: None, new: Some(mark) }) = prior else { return Ok(()) };
        if mark.kind != PalwOffenceKindV1::CourtConviction || *key != recovery_key(*id) {
            return Ok(());
        }
        let receipt: RecoveryReceipt = borsh::from_slice(new.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
        if old.is_some()
            || mark.claim_id != receipt.claim
            || self.claim.is_some_and(|claim| claim != receipt.claim)
            || self.filing.is_some_and(|(claim, record)| claim != receipt.claim || !record.matches(receipt))
            || self.offences[..self.used].contains(id)
        {
            return Err(INVALID);
        }
        self.claim = Some(receipt.claim);
        *self.offences.get_mut(self.used).ok_or(INVALID)? = *id;
        self.used += 1;
        Ok(())
    }

    pub(in crate::palw_state_v2) fn judgment(
        &mut self,
        claim: Hash64,
        offences: impl Iterator<Item = Hash64>,
    ) -> Result<(), PalwStateV2Error> {
        if self.claim != Some(claim) || self.offences[..self.used].iter().copied().ne(offences) {
            return Err(INVALID);
        }
        *self = Self::default();
        Ok(())
    }

    pub(in crate::palw_state_v2) fn finish(self) -> Result<(), PalwStateV2Error> {
        if self.filing.is_some() || self.used != 0 {
            return Err(INVALID);
        }
        Ok(())
    }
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
            let entry = b.entries.last().unwrap();
            let point = PalwBlockContextV2 { block: r.decision, daa_score: r.filing_daa, blue_score: 3, subsidy: 0 };
            check_selected(&b.state, point, entry).unwrap();
            assert!(check_selected(&b.state, PalwBlockContextV2 { block: h(222), ..point }, entry).is_err());
            let mut rewritten = entry.clone();
            let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut rewritten else { panic!() };
            *old = new.clone();
            assert!(check_selected(&b.state, point, &rewritten).is_err());
            let replacement = Qf1FilingSource { transaction: h(15), funding: Some((TransactionOutpoint::new(h(16), 1), h(17))) };
            assert!(bind_work_filing(&mut b, h(6), h(7), h(8), h(9), replacement).is_err());
            let mut changed = b.state.clone();
            let other = Filing { decision: r.decision, case: r.case, evidence: r.evidence, source: replacement };
            changed.kernel_route.as_mut().unwrap().aux.insert((TABLE, filing_key_for(r.claim)), borsh::to_vec(&other).unwrap());
            assert!(check_selected(&changed, point, b.entries.last().unwrap()).is_err());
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

    #[test]
    fn direct_disclosure_pairs_all_individual_debits_before_the_same_judgment() {
        use crate::palw_state_v2::PalwDeltaEntryV2 as Entry;
        let h = Hash64::from_u64_word;
        let claim = h(1);
        let record =
            Filing { decision: h(2), case: h(3), evidence: h(4), source: Qf1FilingSource { transaction: h(5), funding: None } };
        let filing =
            Entry::KernelRouteRow { table: TABLE, key: filing_key_for(claim), old: None, new: Some(borsh::to_vec(&record).unwrap()) };
        let step = |trace: &mut WorkDisclosure, n, evidence| {
            let id = h(n);
            let funding = PalwBondKeyV2(TransactionOutpoint::new(h(n + 10), 0));
            let mark = Entry::ConsumedOffence {
                key: id,
                old: None,
                new: Some(PalwConsumedOffenceV1 {
                    kind: PalwOffenceKindV1::CourtConviction,
                    accused: funding.0,
                    amount: 100,
                    collected: 0,
                    accepted_daa: 4,
                    execution_root: h(8),
                    claim_id: claim,
                }),
            };
            let receipt = RecoveryReceipt {
                claim,
                decision: h(2),
                evidence_case: h(2),
                case: h(3),
                evidence,
                funding,
                lot: 1,
                opening_sequence: 0,
                cap: 100,
                principal_debit: 0,
                finder_reserve: 0,
                initial_burn: 0,
                filing_daa: 4,
                finder_output: None,
                awarded: 0,
                terminal_burn: 0,
            };
            let debit =
                Entry::KernelRouteRow { table: TABLE, key: recovery_key(id), old: None, new: Some(borsh::to_vec(&receipt).unwrap()) };
            trace.observe(&debit, Some(&mark))
        };
        for original in [None, Some(&filing)] {
            let mut trace = WorkDisclosure::default();
            if let Some(row) = original {
                trace.observe(row, None).unwrap();
            }
            step(&mut trace, 10, h(4)).unwrap();
            assert!(trace.observe(&filing, None).is_err());
            assert!(step(&mut trace, 10, h(4)).is_err());
            step(&mut trace, 11, h(4)).unwrap();
            assert!(trace.judgment(claim, [h(10)].into_iter()).is_err());
            assert!(trace.judgment(claim, [h(11), h(10)].into_iter()).is_err());
            assert!(trace.judgment(h(99), [h(10), h(11)].into_iter()).is_err());
            trace.judgment(claim, [h(10), h(11)].into_iter()).unwrap();
            trace.finish().unwrap();
        }
        let mut detached = WorkDisclosure::default();
        detached.observe(&filing, None).unwrap();
        assert!(step(&mut detached, 10, h(99)).is_err());
        assert!(detached.finish().is_err());
    }
}
