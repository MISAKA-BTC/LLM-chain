//! The A account can advance between two selected receipts, but no J
//! payment writes it. Use the already opened block checkpoints. They do
//! not expose an intermediate state between two carriers in one block.
use super::*;
use kaspa_consensus_core::palw_positive_assignment_funds_v2::{
    AssignmentFundingProjectionV2 as Projection, assignment_tx_precedes_v2,
};
use misaka_palw_positive_contract::assignment::{AssignmentId, rows::AssignmentFundingRow};

// PositiveRowsV2::assignment already checks the row shape and the Open
// source. Also pin the last writer to the side of the cut being observed.
pub(in crate::positive_source::candidate::relay) fn visible(
    view: &PalwStateCarriageVerifiedV1,
    row: &AssignmentFundingRow,
) -> io::Result<()> {
    let point = view.state.last_point().ok_or_else(missing_history)?;
    let writer = row.last_settlement.map_or(row.funding_origin, |m| m.origin);
    let on_cut = if writer.accepting_block.0 == point.block.as_bytes() {
        writer.accepted_daa == point.daa_score && writer.accepted_blue_score == point.blue_score
    } else {
        writer.accepted_daa <= point.daa_score && writer.accepted_blue_score < point.blue_score
    };
    if point.block != view.parent
        || point.daa_score != view.parent_daa
        || writer.event_ordinal != 0
        || !on_cut
        || match row.last_settlement {
            Some(m) => !assignment_tx_precedes_v2(row.funding_origin, m.origin),
            None => !Projection::matches_poster_history_v2(row, row, None),
        }
    {
        return Err(unavailable());
    }
    Ok(())
}

#[inline(never)]
pub(super) fn read(view: &PalwStateCarriageVerifiedV1, id: AssignmentId) -> io::Result<Box<AssignmentFundingRow>> {
    let row = Box::new(PositiveRowsV2::new(&view.state).assignment(id).map_err(|_| unavailable())?.funding);
    visible(view, &row)?;
    Ok(row)
}

// On a concurrent A write the block endpoints cannot establish which
// intermediate A image the J debit observed. Do not certify that interval.
pub(super) fn across_join(old: &AssignmentFundingRow, new: &AssignmentFundingRow, at: AcceptedOrigin) -> io::Result<()> {
    let writer = old.last_settlement.map_or(old.funding_origin, |m| m.origin);
    if old != new || !writer.in_earlier_block_than(at) {
        return Err(unavailable());
    }
    Ok(())
}

// A progressed image must postdate the entire earlier observation, not
// just the most recent A transaction named by that observation.
pub(in crate::positive_source::candidate::relay) fn retained(
    old: &AssignmentFundingRow,
    at: AcceptedOrigin,
    new: &AssignmentFundingRow,
) -> io::Result<()> {
    if !Projection::retained_poster_history_v2(old, new)
        || (old != new && new.last_settlement.is_none_or(|m| !at.in_earlier_block_than(m.origin)))
    {
        return Err(unavailable());
    }
    Ok(())
}

// All A debits have been enumerated. Intervening J payments cannot
// change any A leg, its last writer or its current continuation.
pub(super) fn adjacent(
    selected: &AssignmentFundingRow,
    prior: Option<&AssignmentFundingRow>,
    before: &AssignmentFundingRow,
) -> io::Result<()> {
    let previous = match prior {
        Some(row) => Some((row.last_settlement.ok_or_else(unavailable)?, Projection::from(row))),
        None => None,
    };
    Projection::matches_poster_history_v2(selected, before, previous).then_some(()).ok_or_else(unavailable)
}

// A single selected service op12 can reduce only the fee balance and
// the amount earned but still unpaid. Later service, the worker decision
// and the dedicated closing slot are distinct journal intervals.
pub(super) fn service(
    old: &AssignmentFundingRow,
    posted: &AssignmentFundingRow,
    event: misaka_palw_positive_contract::rows::AcceptedMaterial,
    next: NativeOutpoint,
    paid: u64,
) -> io::Result<()> {
    use kaspa_consensus_core::palw_positive_assignment_funds_v2::{AssignmentLegDebitV2, debit_assignment_leg_v2};
    if paid == 0
        || next.transaction != event.origin.carrier_transaction
        || !matches!(next.index, 1 | 2)
        || (next.index == 2 && old.fee.paid != 0)
        || posted.last_settlement != Some(event)
        || !Projection::retained_poster_history_v2(old, posted)
    {
        return Err(unavailable());
    }
    let mut expected = Projection::from(old);
    expected.earned_service_due = old.earned_service_due.checked_sub(paid).ok_or_else(unavailable)?;
    expected.fee = debit_assignment_leg_v2(old.fee, AssignmentLegDebitV2 { paid, ..Default::default() }, expected.earned_service_due)
        .map_err(|_| unavailable())?;
    expected.current_outpoint = Some(next);
    (Projection::from(posted) == expected).then_some(()).ok_or_else(unavailable)
}

// Unused r1 returns have no Case. They release only worker and surplus
// from the intact Open. The first return keeps all fee and liability
// capital in output one, even when both refunds share output zero.
pub(super) fn unused_refund(
    old: &AssignmentFundingRow,
    posted: &AssignmentFundingRow,
    event: misaka_palw_positive_contract::rows::AcceptedMaterial,
) -> io::Result<()> {
    if !Projection::matches_poster_history_v2(posted, old, None)
        || !Projection::retained_poster_history_v2(old, posted)
        || posted.last_settlement != Some(event)
    {
        return Err(unavailable());
    }
    let mut expected = Projection::from(old);
    for leg in [&mut expected.worker, &mut expected.surplus] {
        leg.refunded = leg.initial;
        leg.remaining = 0;
    }
    expected.worker_reserve = 0;
    expected.current_outpoint = Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: 1 });
    (Projection::from(posted) == expected).then_some(()).ok_or_else(unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::{
        assignment::AssignmentFundingAuthorizationV2,
        identity::{Digest, principal},
        rows::{AcceptedMaterial, BalanceLeg},
    };

    fn mark(n: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([n; 64]),
                carrier_block: NativeHash64([n + 10; 64]),
                carrier_transaction: NativeHash64([n + 20; 64]),
                accepted_tx_ordinal: 1,
                event_ordinal: 0,
                accepted_daa: 14,
                accepted_blue_score: u64::from(n),
            },
            digest: Digest([n + 30; 64]),
        }
    }

    fn refund() -> AssignmentFundingRow {
        let assignment = AssignmentId(Digest([7; 64]));
        let payer_key = [5; PUBKEY_BYTES];
        let intact = |n| BalanceLeg { initial: n, remaining: n, paid: 0, refunded: 0, burned: 0 };
        let at = mark(2);
        AssignmentFundingRow {
            assignment,
            authorization: AssignmentFundingAuthorizationV2 {
                assignment,
                payer: principal(&payer_key),
                quote: Digest([6; 64]),
                funding_output_index: 0,
                refund_payload: Digest(kaspa_hashes::blake2b_512_address_payload(&payer_key).as_bytes()),
                max_fee: 10,
                max_capital: 4,
                max_reward: 7,
                max_locked: 21,
                admission_expiry: 80,
            },
            payer_key,
            payer_signature: [1; SIGNATURE_BYTES],
            funding_origin: mark(1).origin,
            original_outpoint: NativeOutpoint { transaction: mark(1).origin.carrier_transaction, index: 0 },
            current_outpoint: Some(NativeOutpoint { transaction: at.origin.carrier_transaction, index: 1 }),
            initial_locked: 21,
            worker: BalanceLeg { refunded: 7, remaining: 0, ..intact(7) },
            fee: intact(10),
            capital: intact(4),
            surplus: intact(0),
            worker_reserve: 0,
            earned_service_due: 0,
            liability_floor: 4,
            reservation: mark(1),
            liability: mark(1),
            last_settlement: Some(at),
        }
    }

    #[test]
    fn joined_unused_return_keeps_original_fee_and_capital_until_full() {
        for extra in [0, 3] {
            let mut returned = refund();
            returned.initial_locked += extra;
            returned.authorization.max_locked += extra;
            returned.surplus.initial = extra;
            returned.surplus.refunded = extra;
            let mut old = returned.clone();
            old.current_outpoint = Some(old.original_outpoint);
            old.last_settlement = None;
            old.worker.remaining = 7;
            old.worker.refunded = 0;
            old.worker_reserve = 7;
            old.surplus.remaining = extra;
            old.surplus.refunded = 0;
            unused_refund(&old, &returned, mark(2)).unwrap();
            assert!(unused_refund(&old, &returned, mark(3)).is_err());
            assert!(unused_refund(&returned, &returned, mark(2)).is_err());
            let mut changed = returned.clone();
            changed.worker.refunded = 0;
            changed.worker.paid = 7;
            assert!(unused_refund(&old, &changed, mark(2)).is_err());
            let mut changed = returned.clone();
            changed.fee.remaining -= 1;
            changed.fee.refunded += 1;
            assert!(unused_refund(&old, &changed, mark(2)).is_err());
            returned.liability_floor -= 1;
            assert!(unused_refund(&old, &returned, mark(2)).is_err());
        }
    }

    #[test]
    fn joined_poster_decision_keeps_capital_and_requires_both_return_sources() {
        use kaspa_consensus_core::{palw_settlement_once_v1::PalwSettlementObligationV1, palw_state_v2::AssignmentControlBoundaryV2};
        use misaka_palw_positive_contract::{
            assignment::rows::{
                AssignmentSettlementFundingV2, AssignmentSettlementLegV2, AssignmentSettlementRow, AssignmentStatusV2,
            },
            identity::{CaseId, ResultId},
        };
        let status = AssignmentStatusV2::Consumed { case: CaseId(Digest([11; 64])), result: ResultId(Digest([12; 64])) };
        let mut returned = refund();
        returned.initial_locked += 3;
        returned.authorization.max_locked += 3;
        returned.surplus.initial = 3;
        returned.surplus.refunded = 3;
        let mut old = returned.clone();
        old.current_outpoint = Some(old.original_outpoint);
        old.last_settlement = None;
        old.worker.remaining = 7;
        old.worker.refunded = 0;
        old.worker_reserve = 7;
        old.surplus.remaining = 3;
        old.surplus.refunded = 0;
        let party = old.authorization.payer;
        let row = |source, ordinal, amount| {
            let due = PalwSettlementObligationV1::assignment_return_v2(old.assignment, old.original_outpoint, source, party, 0);
            AssignmentSettlementRow {
                assignment: old.assignment,
                funding: AssignmentSettlementFundingV2::Poster,
                leg: AssignmentSettlementLegV2::Refund,
                party,
                ordinal,
                debit: old.original_outpoint,
                recipient: old.authorization.refund_payload,
                amount,
                receipt: mark(1),
                origin: mark(2).origin,
                once: AcceptedMaterial { origin: mark(2).origin, digest: Digest(due.id_v1()) },
            }
        };
        let check = |rows: &[AssignmentSettlementRow], next: &AssignmentFundingRow| {
            AssignmentControlBoundaryV2::check_retained_poster_posting_v2(status, &old, rows, next)
        };
        let (reward, extra) = (row(0, 255, 7), row(3, 256, 3));
        check(&[reward, extra], &returned).unwrap();
        assert!(check(&[reward], &returned).is_err());
        assert!(check(&[reward, reward], &returned).is_err());
        assert!(check(&[reward, AssignmentSettlementRow { receipt: mark(3), ..extra }], &returned).is_err());
        let mut paid = returned.clone();
        paid.worker.refunded = 0;
        paid.worker.paid = 7;
        paid.surplus = old.surplus;
        paid.earned_service_due = 10;
        let worker = AssignmentSettlementRow { leg: AssignmentSettlementLegV2::WorkerPayment, ordinal: 0, ..reward };
        check(&[worker], &paid).unwrap();
        adjacent(&paid, None, &old).unwrap();
        adjacent(&paid, Some(&paid), &paid).unwrap();
        assert!(adjacent(&paid, None, &paid).is_err());
        assert!(adjacent(&paid, Some(&returned), &paid).is_err());
        assert!(check(&[worker, worker], &paid).is_err());
        assert!(check(&[reward, extra], &paid).is_err());
        paid.liability_floor -= 1;
        assert!(check(&[worker], &paid).is_err());
    }

    #[test]
    fn poster_service_reopens_the_exact_fee_and_worker_reserves_before_and_after_a_join() {
        let mut old = refund();
        old.worker.paid = old.worker.initial;
        old.worker.refunded = 0;
        old.earned_service_due = old.fee.remaining;
        let pay = |prior: &AssignmentFundingRow, event: AcceptedMaterial, amount: u64, index: u32| {
            let mut posted = prior.clone();
            let next = NativeOutpoint { transaction: event.origin.carrier_transaction, index };
            posted.fee.paid += amount;
            posted.fee.remaining -= amount;
            posted.earned_service_due -= amount;
            posted.current_outpoint = Some(next);
            posted.last_settlement = Some(event);
            service(prior, &posted, event, next, amount).unwrap();
            posted
        };
        let first = pay(&old, mark(3), 3, 1);
        across_join(&first, &first, mark(4).origin).unwrap();
        let second = pay(&first, mark(5), 7, 1);
        let combined = pay(&old, mark(5), 10, 2);
        assert_eq!(second.fee, combined.fee);
        let next = second.current_outpoint.unwrap();
        assert!(service(&first, &second, mark(5), next, 6).is_err());
        assert!(service(&first, &combined, mark(5), combined.current_outpoint.unwrap(), 7).is_err());
        let mut wrong = first.clone();
        wrong.worker.paid -= 1;
        wrong.worker.refunded += 1;
        wrong.validate_shape().unwrap();
        assert!(service(&old, &wrong, mark(3), first.current_outpoint.unwrap(), 3).is_err());
        let mut released = first.clone();
        released.liability_floor -= 1;
        released.validate_shape().unwrap();
        assert!(service(&old, &released, mark(3), first.current_outpoint.unwrap(), 3).is_err());
    }

    #[test]
    fn poster_service_cannot_reinstate_a_paid_unit_inside_the_same_receipt() {
        let mut old = refund();
        old.earned_service_due = 4;
        let event = mark(3);
        let next = NativeOutpoint { transaction: event.origin.carrier_transaction, index: 1 };
        let mut posted = old.clone();
        posted.fee.paid = 4;
        posted.fee.remaining -= 4;
        posted.earned_service_due = 0;
        posted.current_outpoint = Some(next);
        posted.last_settlement = Some(event);
        service(&old, &posted, event, next, 4).unwrap();
        posted.earned_service_due = 1;
        posted.validate_shape().unwrap();
        assert!(Projection::retained_poster_history_v2(&old, &posted));
        assert!(service(&old, &posted, event, next, 4).is_err());
    }

    #[test]
    fn personal_debit_does_not_reclassify_the_poster_refund_or_release_reserves() {
        let old = refund();
        let at = mark(4).origin;
        across_join(&old, &old, at).unwrap();
        retained(&old, at, &old).unwrap();
        let mut shifted = old.clone();
        shifted.worker.refunded -= 1;
        shifted.worker.paid += 1;
        let mut released = old.clone();
        released.liability_floor -= 1;
        let mut invented = old.clone();
        invented.earned_service_due += 1;
        for altered in [shifted, released, invented] {
            altered.validate_shape().unwrap();
            assert_eq!(old.remaining(), altered.remaining());
            assert!(across_join(&old, &altered, at).is_err());
            assert!(retained(&old, at, &altered).is_err());
        }
    }

    #[test]
    fn later_poster_debit_must_follow_the_observed_join_even_at_equal_daa() {
        let old = refund();
        let join = mark(4).origin;
        let next = |n| {
            let mut f = old.clone();
            f.fee.paid += 1;
            f.fee.remaining -= 1;
            f.current_outpoint = Some(NativeOutpoint { transaction: mark(n).origin.carrier_transaction, index: 1 });
            f.last_settlement = Some(mark(n));
            f
        };
        retained(&old, join, &next(5)).unwrap();
        assert!(retained(&old, join, &next(3)).is_err());
        assert!(retained(&old, join, &next(4)).is_err());
        assert!(across_join(&old, &next(5), join).is_err());
        let mut fork = next(5);
        fork.payer_signature[0] ^= 1;
        assert!(retained(&old, join, &fork).is_err());
    }
}
