//! Reopen the poster's fixed service and worker debits on the same publication
//! as the Join. Do not charge a personal account for an intervening A
//! payment, or infer a transfer from two block balances alone.
use super::*;
use RelayFundingPurposeV2::PosterA;
use misaka_palw_positive_contract::assignment::rows::AssignmentFundingRow;
use relay_history::{Pair, pair_for};

#[inline(never)]
fn cursor(f: &AssignmentFundingRow) -> io::Result<Cursor> {
    if f.authorization.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes() {
        return Err(missing());
    }
    Ok(Cursor {
        debit: f.current_outpoint.ok_or_else(missing)?,
        at: f.last_settlement.map_or(f.funding_origin, |m| m.origin),
        amount: f.remaining().map_err(|_| missing())?,
    })
}

async fn registered(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    row: &AssignmentFundingRow,
) -> io::Result<Pair> {
    let a = PositiveRowsV2::new(&view.state).assignment(row.assignment).map_err(|_| missing())?;
    let (auth, custody) = bound_poster_relay_v2(&view.state, &a.assignment, row).map_err(|_| missing())?;
    selected_pair(params, &auth, &custody, &row.payer_key, view.parent_daa)?;
    let (pin, _) = position(publication, auth.origin)?;
    Box::pin(sponsor::registered_carrier(client, params, pin, &auth, &custody, None)).await?;
    Ok((Box::new(auth), Box::new(custody)))
}

#[allow(clippy::too_many_arguments)]
async fn successor(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    before: &PalwStateCarriageVerifiedV1,
    old: &AssignmentFundingRow,
    next: Cursor,
    open: Option<open::Original>,
) -> io::Result<Option<Pair>> {
    let previous = old.current_outpoint.ok_or_else(missing)?;
    let pending = pair_for(before, next.debit, PosterA)?;
    // Cooperative r1 keeps its original mode. An incomplete pair or
    // missing registration on a relay-backed account never downgrades it.
    let Some((auth, custody)) = pending else {
        if open.is_some() || pair_for(before, previous, PosterA)?.is_some() {
            return Err(missing());
        }
        return Ok(None);
    };
    let t = &auth.terms;
    let at = old.last_settlement.map_or(old.funding_origin, |m| m.origin);
    sponsor::order(at, auth.origin, next.at)?;
    check_registered_at(auth.origin.accepted_daa, next.at.accepted_daa, t.register_before_daa, t.funding_admission_before_daa)?;
    if auth.origin.accepted_daa > before.parent_daa
        || t.funding_outpoint != next.debit
        || t.expected_amount != next.amount
        || auth.payer_key != old.payer_key
        || custody.binding.is_some()
        || !custody.pending_slot_occupied(&auth, next.at.accepted_daa).map_err(|_| missing())?
    {
        return Err(missing());
    }
    let a = PositiveRowsV2::new(&before.state).assignment(old.assignment).map_err(|_| missing())?;
    check_assignment_relay_continuation_account_v2(t, &a.assignment, old, auth.origin).map_err(|_| missing())?;
    let (r, hold) = Box::pin(registered(client, params, publication, before, old)).await?;
    if let Some(o) = open {
        o.relay
            .check_poster_predecessor_v2(&a.assignment, old, t, auth.policy.rollback_margin_daa, &r, &hold)
            .map_err(|_| missing())?;
    }
    check_predecessor_package_v2(t, &r, &hold, &old.payer_key, at, old.remaining().map_err(|_| missing())?).map_err(|_| missing())?;
    Ok(Some((auth, custody)))
}

// Check the selected Result carrier and both surrounding checkpoints.
// An absent bond, changed payout or missing source is inconclusive. Never
// derive the worker payout from the service recipient or a later tip.
async fn worker_destination(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    a: &PositiveAssignmentRowsV2,
    payment: &AssignmentSettlementRow,
) -> io::Result<()> {
    let used = a.use_row.as_ref().ok_or_else(missing)?;
    let (pin, slot) = position(publication, used.origin)?;
    let (carrier, _, _, _) = Box::pin(locate(client, params, pin, &slot, None)).await?;
    if carrier.as_bytes() != used.origin.carrier_block.0 {
        return Err(missing());
    }
    let before = Box::pin(sponsor::required_parent(client, params, &slot)).await?;
    AssignmentControlBoundaryV2::check_retained_worker_bond_v2(&before.state, &a.assignment, payment).map_err(|_| missing())?;
    drop(before);
    let after = Box::new(Box::pin(registration::after_settlement(client, params, slot.accepting_block, slot.accepted_daa)).await?);
    let original = PositiveRowsV2::new(&after.state).assignment(payment.assignment).map_err(|_| missing())?;
    if original.use_row.as_ref() != Some(used)
        || original.assignment.worker_key != a.assignment.worker_key
        || original.assignment.bundle.terms.worker != a.assignment.bundle.terms.worker
    {
        return Err(missing());
    }
    AssignmentControlBoundaryV2::check_retained_worker_bond_v2(&after.state, &a.assignment, payment).map_err(|_| missing())
}

pub(super) async fn check(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    lines: &[AssignmentSettlementRow],
    open: Option<open::Original>,
) -> io::Result<()> {
    let owner = Hash64::from_bytes(a.funding.authorization.refund_payload.0);
    let mut prior: Option<Box<AssignmentFundingRow>> = None;
    for group in lines.chunk_by(|left, right| left.origin == right.origin) {
        let first = group.first().ok_or_else(missing)?;
        if first.leg == AssignmentSettlementLegV2::WorkerPayment {
            Box::pin(worker_destination(client, params, publication, a, first)).await?;
        }
        let unused = first.leg == AssignmentSettlementLegV2::Refund && a.use_row.is_none();
        let mut old = None;
        let (before, frame, next) = Box::pin(debit(client, params, publication, view, a, group, owner, |parent| {
            let row = continuity::read(parent, a.funding.assignment)?;
            if first.leg != AssignmentSettlementLegV2::ServiceFee && !unused {
                AssignmentControlBoundaryV2::check_retained_poster_decision_v2(
                    &parent.state,
                    a.use_row.as_ref().ok_or_else(missing)?,
                    first,
                )
                .map_err(|_| missing())?;
            }
            continuity::adjacent(&a.funding, prior.as_deref(), &row)?;
            let input = cursor(&row)?;
            old = Some(row);
            Ok(input)
        }))
        .await?;
        let old = old.ok_or_else(missing)?;
        rotation::postings(&before, view, group, &frame, false)?;
        let close = if unused {
            Some(Box::pin(unused::check(client, params, publication, &before, view, a, group, &frame)).await?)
        } else {
            None
        };
        let pending = Box::pin(successor(client, params, publication, &before, &old, next, open)).await?;
        drop(before);
        let accepting = Hash64::from_bytes(next.at.accepting_block.0);
        let post;
        let after = if view.parent == accepting {
            view
        } else {
            post = Box::new(Box::pin(registration::after_settlement(client, params, accepting, next.at.accepted_daa)).await?);
            &*post
        };
        rotation::postings(after, view, group, &frame, true)?;
        let posted = continuity::read(after, old.assignment)?;
        let amount = group.iter().try_fold(0u64, |n, row| n.checked_add(row.amount)).ok_or_else(missing)?;
        if first.leg == AssignmentSettlementLegV2::ServiceFee {
            continuity::service(&old, &posted, frame.payload, next.debit, amount)?;
        } else if let Some(close) = close {
            let current = PositiveRowsV2::new(&after.state).assignment(old.assignment).map_err(|_| missing())?;
            if current.use_row.is_some()
                || current.assignment.status != a.assignment.status
                || close::selected(after, &current.journal, first.receipt, Some(first.origin))? != close
            {
                return Err(missing());
            }
            continuity::unused_refund(&old, &posted, frame.payload)?;
        } else {
            AssignmentControlBoundaryV2::check_retained_poster_posting_v2(a.assignment.status, &old, group, &posted)
                .map_err(|_| missing())?;
        }
        if posted.last_settlement != Some(frame.payload) || cursor(&posted)? != next {
            return Err(missing());
        }
        if let Some((auth, mut pending)) = pending {
            let (r, bound) = Box::pin(registered(client, params, publication, after, &posted)).await?;
            if r != auth || bound.binding.is_none_or(|b| b.origin != next.at || b.predecessor != old.current_outpoint) {
                return Err(missing());
            }
            sponsor::installed(&mut pending, &bound)?;
            match pair_for(view, next.debit, PosterA)? {
                Some((current, hold)) if current == r && hold == bound => (),
                None if a.funding.current_outpoint != Some(next.debit) => (),
                _ => return Err(missing()),
            }
        } else if pair_for(after, next.debit, PosterA)?.is_some() {
            return Err(missing());
        }
        prior = Some(posted);
    }
    if a.funding.current_outpoint.is_some() {
        continuity::adjacent(&a.funding, prior.as_deref(), &a.funding)?;
    } else if let Some(posted) = prior {
        // A terminal Full has its own writer and receipts.
        continuity::retained(&posted, posted.last_settlement.ok_or_else(missing)?.origin, &a.funding)?;
    }
    Ok(())
}
