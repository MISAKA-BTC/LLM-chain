//! Match nonempty op12 receipts against the executed rows in payment order.
//! Eligibility, the original decision and the monetary checks remain with
//! the respective accounts. An empty relay body never enters this path.
use super::*;
use crate::palw_positive_funding_relay_v2::canonical_equal;
use misaka_palw_positive_contract::{
    assignment::rows::{AssignmentRow, AssignmentSettlementLegV2 as Leg, AssignmentStatusV2},
    identity::CaseId,
};

// The r1 vector is last. Derive its length from the already bounded
// accepted group. Never allocate from, or iterate by, a wire count.
pub(in crate::palw_state_v2) fn ordered(
    mut body: &[u8],
    assignment: AssignmentId,
    case: Option<CaseId>,
    mut rows: impl ExactSizeIterator<Item = Result<(Leg, AcceptedMaterial), PalwStateV2Error>>,
) -> Result<(), PalwStateV2Error> {
    fn take<T: borsh::BorshSerialize>(rest: &mut &[u8], value: &T) -> Result<(), PalwStateV2Error> {
        let n = borsh::object_length(value).map_err(|_| mismatch())?;
        let (part, tail) = (*rest).split_at_checked(n).ok_or_else(mismatch)?;
        if !canonical_equal(value, part) {
            return Err(mismatch());
        }
        *rest = tail;
        Ok(())
    }
    let n = u32::try_from(rows.len()).map_err(|_| mismatch())?;
    let (first, proof) = rows.next().ok_or_else(mismatch)??;
    // Failed worker and surplus returns share one decision and one
    // output. Equal-price services always need their own literal entries.
    let count = if first == Leg::Refund { 1 } else { n };
    take(&mut body, &(2u16, 1u16, 12u8, assignment, case, count))?;
    take(&mut body, &proof)?;
    for row in rows {
        let (leg, receipt) = row?;
        if first == Leg::Refund {
            if leg != first || receipt != proof || n > 2 {
                return Err(mismatch());
            }
        } else {
            if matches!(first, Leg::WorkerPayment) || matches!(leg, Leg::WorkerPayment | Leg::Refund) {
                return Err(mismatch());
            }
            take(&mut body, &receipt)?;
        }
    }
    body.is_empty().then_some(()).ok_or_else(mismatch)
}

impl AssignmentControlBoundaryV2 {
    /// Compare a checkpoint with the selected worker's payout bond.
    /// This is only a consistency check for observers. The native loader
    /// still requires the executed prefix at Result, including its root.
    pub fn check_retained_worker_bond_v2(
        state: &PalwChainStateV2,
        assignment: &AssignmentRow,
        payment: &AssignmentSettlementRow,
    ) -> Result<(), PalwStateV2Error> {
        let recipient = crate::palw_state_v2::positive_assignment_certification::worker_recipient_at_result_v2(
            state,
            assignment.bundle.terms.worker,
            &assignment.worker_key,
        )?;
        (payment.leg == Leg::WorkerPayment && payment.assignment == assignment.id() && payment.recipient == recipient)
            .then_some(())
            .ok_or_else(mismatch)
    }

    /// Check a nonterminal, consumed r1 A decision against the pre-debit
    /// Case and P. The caller separately checks the literal op12, each
    /// once marker, worker bond and actual outputs. No payment authority.
    pub fn check_retained_poster_decision_v2(
        parent: &PalwChainStateV2,
        used: &misaka_palw_positive_contract::assignment::rows::AssignmentUseRow,
        first: &AssignmentSettlementRow,
    ) -> Result<(), PalwStateV2Error> {
        let a = PositiveRowsV2::new(parent).assignment(first.assignment).map_err(|_| mismatch())?;
        if a.use_row.as_ref() != Some(used)
            || !matches!(a.assignment.status, AssignmentStatusV2::Consumed { .. })
            || first.funding != AssignmentSettlementFundingV2::Poster
            || !matches!(first.leg, Leg::WorkerPayment | Leg::Refund)
        {
            return Err(mismatch());
        }
        check_selected_payment_tail(&parent.kernel_route_state_v1().ok_or_else(mismatch)?.aux, first)
    }

    /// The two checkpoint images must differ by the one selected decision.
    /// For a failed Case the worker and optional surplus have separate
    /// obligations but one literal Finish, input and payer output.
    pub fn check_retained_poster_posting_v2(
        status: AssignmentStatusV2,
        old: &AssignmentFundingRow,
        rows: &[AssignmentSettlementRow],
        posted: &AssignmentFundingRow,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_funds_v2::FailedPosterReturnV2;
        let first = rows.first().ok_or_else(mismatch)?;
        if !matches!(status, AssignmentStatusV2::Consumed { .. })
            || first.assignment != old.assignment
            || Some(first.debit) != old.current_outpoint
            || first.funding != AssignmentSettlementFundingV2::Poster
            || old.worker.remaining != old.worker.initial
            || old.surplus.remaining != old.surplus.initial
            || !AssignmentFundingProjectionV2::retained_poster_history_v2(old, posted)
            || posted.last_settlement.is_none_or(|m| m.origin != first.origin)
            || posted.current_outpoint != Some(NativeOutpoint { transaction: first.origin.carrier_transaction, index: 1 })
        {
            return Err(mismatch());
        }
        check_worker_reserves(status, old, posted)?;
        match first.leg {
            Leg::WorkerPayment if rows.len() == 1 && first.amount > 0 && posted.worker.paid == first.amount => Ok(()),
            Leg::Refund if rows.len() <= 2 => {
                let mut returned = FailedPosterReturnV2::default();
                for row in rows {
                    returned.observe(posted, row).map_err(|_| mismatch())?;
                }
                returned.complete(posted).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
                Ok(())
            }
            _ => Err(mismatch()),
        }
    }

    /// Compare the literal partial op12 with one selected debit. The
    /// Assignment may have been used *after* this payment. Never infer the
    /// payment's Case from the latest status alone. Terminal slots have
    /// their own reader and cannot enter through an empty receipt vector.
    pub fn check_retained_receipts_v2(
        header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
        body: &[u8],
        used: Option<&misaka_palw_positive_contract::assignment::rows::AssignmentUseRow>,
        rows: impl ExactSizeIterator<Item = Option<AssignmentSettlementRow>>,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_funds_v2::{assignment_payment_follows_v2, follows_assignment_use_v2};
        if header.kind != AssignmentJournalEventKindV2::Settlement
            || used.is_some_and(|u| u.assignment != header.assignment || u.binding.origin != u.origin)
        {
            return Err(mismatch());
        }
        let after = follows_assignment_use_v2(used.map(|u| u.origin), header.origin).map_err(|_| mismatch())?;
        let case = used.filter(|_| after).map(|u| u.case);
        let mut previous = None;
        ordered(
            body,
            header.assignment,
            case,
            rows.map(|row| {
                let row = row.ok_or_else(mismatch)?;
                if row.assignment != header.assignment
                    || row.origin != header.origin
                    || row.once.origin != row.origin
                    || row.amount == 0
                    || previous.as_ref().is_some_and(|prior| !assignment_payment_follows_v2(prior, &row))
                {
                    return Err(mismatch());
                }
                if matches!(row.leg, Leg::WorkerPayment | Leg::Refund) {
                    // A pre-Case refund requires the separate selected
                    // Cancel/Expire check. A worker always requires Use.
                    if row.funding != AssignmentSettlementFundingV2::Poster
                        || (row.leg == Leg::WorkerPayment && used.is_none())
                        || used.is_some_and(|u| !crate::palw_positive_assignment_funds_v2::case_decision_in_order_v2(u.origin, &row))
                    {
                        return Err(mismatch());
                    }
                }
                previous = Some(row);
                Ok((row.leg, row.receipt))
            }),
        )
    }
}

pub(in crate::palw_state_v2) fn posted(
    body: &[u8],
    event: &[PalwDeltaEntryV2],
    mut visit: impl FnMut(&AssignmentRow, AssignmentSettlementRow) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    let [pairs @ .., _, change, _, _] = event else { return Err(mismatch()) };
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(old), .. } = change else {
        return Err(mismatch());
    };
    let NativeRowBody::Assignment(a) = native(key, old)? else { return Err(mismatch()) };
    let case = match a.status {
        AssignmentStatusV2::Consumed { case, .. } => Some(case),
        _ => None,
    };
    let id = a.id();
    // The optional binding just before the funding CAS belongs to R2.
    // The delta checker validates its exact transition separately.
    let pairs = pairs.chunks_exact(2);
    if let [entry] = pairs.remainder() {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, .. } = entry else { return Err(mismatch()) };
        if !matches!(key_kind(key)?, NativeRowKey::FundingRelayCustody { .. }) {
            return Err(mismatch());
        }
    }
    ordered(
        body,
        id,
        case,
        pairs.map(|pair| {
            let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(bytes) } = &pair[1] else {
                return Err(mismatch());
            };
            let NativeRowBody::AssignmentSettlement(row) = native(key, bytes)? else { return Err(mismatch()) };
            if row.assignment != id {
                return Err(mismatch());
            }
            visit(&a, row)?;
            Ok((row.leg, row.receipt))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;

    fn literal(id: AssignmentId, case: Option<CaseId>, receipts: &[AcceptedMaterial]) -> Vec<u8> {
        use crate::palw_positive_court_v2::coordinator::assignment_body::{
            PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2,
        };
        borsh::to_vec(&PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::SettleAssignment { assignment: id, case, receipts: receipts.to_vec() },
        })
        .unwrap()
    }

    #[test]
    fn partial_service_reopens_every_literal_receipt_with_its_original_case_and_position() {
        let (a, _, _, auth) = journal_fixture();
        let first = auth.dues[0].receipt;
        let mut second = first;
        second.digest.0[0] ^= 1;
        second.origin.accepted_tx_ordinal += 1;
        let case = Some(CaseId(Digest([19; 64])));
        let mut raw = literal(a.id(), case, &[first, second]);
        let check = |bytes: &[u8], case, list: &[AcceptedMaterial]| {
            ordered(bytes, a.id(), case, list.iter().map(|r| Ok((Leg::ServiceFee, *r))))
        };
        check(&raw, case, &[first, second]).unwrap();
        assert!(check(&raw, None, &[first, second]).is_err());
        assert!(check(&raw, case, &[second, first]).is_err());
        assert!(check(&raw, case, &[first]).is_err());
        assert!(check(&raw, case, &[first, AcceptedMaterial { origin: first.origin, ..second }]).is_err());
        assert!(check(&raw[..raw.len() - 1], case, &[first, second]).is_err());
        raw.push(0);
        assert!(check(&raw, case, &[first, second]).is_err());
        let mut empty = literal(a.id(), case, &[]);
        assert!(check(&empty, case, &[]).is_err());
        let n = empty.len();
        empty[n - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(check(&empty, case, &[first, second]).is_err());
    }

    #[test]
    fn only_the_two_refund_legs_share_a_single_decision_receipt() {
        let (a, _, _, auth) = journal_fixture();
        let decision = auth.dues[0].receipt;
        let raw = literal(a.id(), None, &[decision]);
        let check =
            |bytes: &[u8], leg, receipts: &[AcceptedMaterial]| ordered(bytes, a.id(), None, receipts.iter().map(|r| Ok((leg, *r))));
        check(&raw, Leg::Refund, &[decision]).unwrap();
        check(&raw, Leg::Refund, &[decision; 2]).unwrap();
        assert!(check(&raw, Leg::Refund, &[decision; 3]).is_err());
        assert!(check(&raw, Leg::ServiceFee, &[decision; 2]).is_err());
        let mut shifted = decision;
        shifted.origin.accepted_tx_ordinal += 1;
        assert!(check(&raw, Leg::Refund, &[decision, shifted]).is_err());
        let extra = literal(a.id(), None, &[decision; 2]);
        assert!(check(&extra, Leg::Refund, &[decision; 2]).is_err());
        assert!(check(&extra, Leg::WorkerPayment, &[decision; 2]).is_err());
    }
}
