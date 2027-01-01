//! At most two personal debits. The owning prover is identified by the
//! original bond, even if a different role is active at the next payment.
use super::super::relay_history::Pair;
use super::*;
use kaspa_consensus_core::palw_positive_assignment_funds_v2::{AssignmentLegDebitV2, debit_assignment_leg_v2};
use misaka_palw_positive_contract::{assignment::rows::AssignmentFundingRow, rows::BalanceLeg};

#[derive(Default)]
pub(super) struct Trace {
    spent: Vec<Pair>,
    // The exact bound pair committed immediately after the last partial.
    installed: Option<(Pair, Box<AssignmentProverFundingRow>, Box<AssignmentFundingRow>)>,
}

// A later receipt may increase the accrued amount. Between two adjacent
// debit observations no other field can change and no claim may vanish.
fn accrued(before: u64, later: u64, paid_units: usize) -> bool {
    match paid_units {
        1 => later >= before,
        // Admission and retention are both spent. There is no third
        // fixed service for this personal account.
        2 => before == 0 && later == 0,
        _ => false,
    }
}

fn same_cursor(mut after: Box<AssignmentProverFundingRow>, later: &AssignmentProverFundingRow, paid_units: usize) -> io::Result<()> {
    if !accrued(after.earned_service_due, later.earned_service_due, paid_units) {
        return Err(missing());
    }
    after.earned_service_due = later.earned_service_due;
    if after.as_ref() != later {
        return Err(missing());
    }
    Ok(())
}

pub(super) fn postings(
    view: &PalwStateCarriageVerifiedV1,
    selected: &PalwStateCarriageVerifiedV1,
    group: &[AssignmentSettlementRow],
    frame: &AssignmentJournalFrameRow,
    paid: bool,
) -> io::Result<()> {
    use kaspa_consensus_core::palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_TABLE_V1;
    let rows = PositiveRowsV2::new(&view.state);
    let aux = &view.state.kernel_route_state_v1().ok_or_else(missing)?.aux;
    // The selected frame must first appear at this debit, even if a
    // different account has already advanced the journal at the tip.
    let key = NativeRowKey::AssignmentJournalFrame { assignment: frame.header.assignment, ordinal: frame.header.ordinal };
    match rows.read(key).map_err(|_| missing())?.map(|r| r.body) {
        Some(NativeRowBody::AssignmentJournalFrame(found)) if paid && &found == frame => (),
        None if !paid => (),
        _ => return Err(missing()),
    }
    tail::retained(view, selected, group, paid)?;
    for line in group {
        let key = NativeRowKey::AssignmentSettlement {
            assignment: line.assignment,
            leg: line.leg,
            party: line.party,
            ordinal: line.ordinal,
        };
        match rows.read(key).map_err(|_| missing())?.map(|r| r.body) {
            Some(NativeRowBody::AssignmentSettlement(found)) if paid && &found == line => {
                validate_assignment_once_reference_v2(aux, line).map_err(|_| missing())?;
            }
            None if !paid && !aux.contains_key(&(PALW_SETTLEMENT_ONCE_TABLE_V1, line.once.digest.0.to_vec())) => (),
            _ => return Err(missing()),
        }
    }
    Ok(())
}

fn service_debit(leg: BalanceLeg, due: u64, amount: u64, index: u32) -> io::Result<(BalanceLeg, u64)> {
    if amount == 0
        || !matches!(index, 1 | 2)
        || (index == 2 && leg.paid != 0)
        || leg.burned != 0
        || leg.refunded != 0
        || due > leg.remaining
    {
        return Err(missing());
    }
    let left = due.checked_sub(amount).ok_or_else(missing)?;
    let next =
        debit_assignment_leg_v2(leg, AssignmentLegDebitV2 { paid: amount, ..Default::default() }, left).map_err(|_| missing())?;
    Ok((next, left))
}

fn protected(capital: BalanceLeg, floor: u64, surplus: BalanceLeg) -> bool {
    floor != 0
        && capital.initial == floor
        && capital.remaining == floor
        && capital.validate().is_ok()
        && surplus.validate().is_ok()
        && surplus.remaining == surplus.initial
}

#[inline(never)]
fn prefix(
    before: &PalwStateCarriageVerifiedV1,
    latest: &AssignmentProverFundingRow,
    cursor: Cursor,
) -> io::Result<Box<AssignmentProverFundingRow>> {
    let old = full::funding(before, latest)?;
    // A new service receipt can accrue between two debits. Take the due
    // from this committed prefix, never from the later account balance.
    let mut expected = Box::new(latest.clone());
    expected.current_outpoint = Some(cursor.debit);
    expected.last_settlement = old.last_settlement;
    expected.fee = old.fee;
    expected.earned_service_due = old.earned_service_due;
    if old != expected
        || old.fee.initial != latest.fee.initial
        || old.last_settlement.map_or(old.funding_origin, |m| m.origin) != cursor.at
        || old.initial_locked.checked_sub(old.fee.paid) != Some(cursor.amount)
        || old.remaining().ok() != Some(cursor.amount)
        || !protected(old.capital, old.liability_floor, old.surplus)
        || (old.last_settlement.is_some() && cursor.debit.index != 1)
    {
        return Err(missing());
    }
    Ok(old)
}

#[inline(never)]
fn successor(
    before: &PalwStateCarriageVerifiedV1,
    old: &AssignmentProverFundingRow,
    open: Option<open::Original>,
    previous: &Pair,
    next: Cursor,
) -> io::Result<Pair> {
    let (auth, custody) = relay_history::pair(before, next.debit)?.ok_or_else(missing)?;
    let t = &auth.terms;
    let created = old.last_settlement.map_or(old.funding_origin, |m| m.origin);
    sponsor::order(created, auth.origin, next.at)?;
    if auth.origin.accepted_daa > before.parent_daa
        || t.funding_outpoint != next.debit
        || t.expected_amount != next.amount
        || t.expected_amount < old.liability_floor
        || auth.payer_key != old.payer_key
        || !custody.pending_slot_occupied(&auth, next.at.accepted_daa).map_err(|_| missing())?
    {
        return Err(missing());
    }
    check_registered_at(auth.origin.accepted_daa, next.at.accepted_daa, t.register_before_daa, t.funding_admission_before_daa)?;
    if let Some(open) = open {
        let rows = PositiveRowsV2::new(&before.state);
        let read = |k| rows.read(k).map_err(|_| missing())?.map(|row| row.body).ok_or_else(missing);
        let assignment = old.assignment;
        let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(assignment))? else { return Err(missing()) };
        let role = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: old.consent.prover };
        let NativeRowBody::AssignmentRole(owner) = read(role)? else { return Err(missing()) };
        open.relay
            .check_join_predecessor_v2(&a, &owner, old, t, auth.origin, auth.policy.rollback_margin_daa, &previous.0, &previous.1)
            .map_err(|_| missing())?;
    } else {
        // Old readers can observe a signed lock, not infer an exclusive
        // refund deadline from the duration of its replacement.
        check_predecessor_package_v2(t, &previous.0, &previous.1, &old.payer_key, created, old.remaining().map_err(|_| missing())?)
            .map_err(|_| missing())?;
    }
    Ok((auth, custody))
}

impl Trace {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn step(
        &mut self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        publication: &PositionPublication,
        before: Box<PalwStateCarriageVerifiedV1>,
        view: &PalwStateCarriageVerifiedV1,
        a: &PositiveAssignmentRowsV2,
        latest: &AssignmentProverFundingRow,
        open: Option<open::Original>,
        cursor: Cursor,
        next: Cursor,
        frame: AssignmentJournalFrameRow,
        group: &[AssignmentSettlementRow],
    ) -> io::Result<()> {
        postings(&before, view, group, &frame, false)?;
        let poster = continuity::read(&before, latest.assignment)?;
        let mut old = prefix(&before, latest, cursor)?;
        let end = open.map(|o| o.relay.refund_before_daa());
        let previous =
            Box::pin(relay_history::read(client, params, publication, &before, &a.assignment, &old, cursor.debit, end)).await?;
        if let Some((pair, prior, posted)) = self.installed.take() {
            continuity::retained(&posted, cursor.at, &poster)?;
            if pair != previous {
                return Err(missing());
            }
            // A subsequent payment implies a single previous unit.
            same_cursor(prior, &old, 1)?;
        }
        let (auth, mut pending) = successor(&before, &old, open, &previous, next)?;
        drop(before);
        let paid = cursor.amount.checked_sub(next.amount).ok_or_else(missing)?;
        (old.fee, old.earned_service_due) = service_debit(old.fee, old.earned_service_due, paid, next.debit.index)?;
        old.current_outpoint = Some(next.debit);
        old.last_settlement = Some(frame.payload);
        let accepting = Hash64::from_bytes(next.at.accepting_block.0);
        let post;
        let after = if view.parent == accepting {
            view
        } else {
            post = Box::new(Box::pin(registration::after_settlement(client, params, accepting, next.at.accepted_daa)).await?);
            &*post
        };
        if after.parent_daa != next.at.accepted_daa || full::funding(after, &old)? != old {
            return Err(missing());
        }
        if view.parent == accepting {
            continuity::across_join(&poster, &a.funding, next.at)?;
        } else {
            let posted = continuity::read(after, latest.assignment)?;
            continuity::across_join(&poster, &posted, next.at)?;
        }
        let bound = relay_history::pair(after, next.debit)?.ok_or_else(missing)?;
        if bound.0 != auth || bound.1.binding.is_none_or(|b| b.origin != next.at || b.predecessor != Some(cursor.debit)) {
            return Err(missing());
        }
        sponsor::installed(&mut pending, &bound.1)?;
        // The following debit (or finish) verifies the signatures and
        // actual registered carrier once, against this exact bound pair.
        postings(after, view, group, &frame, true)?;
        self.installed = Some((bound, old, poster));
        self.spent.push(previous);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn finish(
        self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        publication: &PositionPublication,
        view: &PalwStateCarriageVerifiedV1,
        a: &PositiveAssignmentRowsV2,
        f: &AssignmentProverFundingRow,
        open: Option<open::Original>,
        Charges { personal: lines, poster: posted }: Charges,
    ) -> io::Result<Checked> {
        let current = if let Some((installed, prior, poster)) = self.installed {
            continuity::retained(&poster, prior.last_settlement.ok_or_else(missing)?.origin, &a.funding)?;
            same_cursor(prior, f, lines.len())?;
            let point = f.current_outpoint.ok_or_else(missing)?;
            let end = open.map(|o| o.relay.refund_before_daa());
            let pair = Box::pin(relay_history::read(client, params, publication, view, &a.assignment, f, point, end)).await?;
            if installed != pair {
                return Err(missing());
            }
            Some(pair)
        } else {
            None
        };
        Ok(Checked { lines, poster: posted, current, spent: self.spent })
    }
}

#[test]
fn joined_rotation_preserves_unpaid_service_and_limits_batched_payees() {
    let leg = BalanceLeg { initial: 60, paid: 0, burned: 0, refunded: 0, remaining: 60 };
    let (first, unpaid) = service_debit(leg, 23, 9, 1).unwrap();
    assert_eq!((first.paid, first.remaining, unpaid), (9, 51, 14));
    let (second, left) = service_debit(first, unpaid, 14, 1).unwrap();
    assert_eq!((second, left), service_debit(leg, 23, 23, 2).unwrap());
    assert!(service_debit(first, unpaid, 14, 2).is_err());
    assert!(service_debit(first, unpaid, 15, 1).is_err());
    assert!(service_debit(leg, 23, 23, 3).is_err());
    assert!(service_debit(leg, 61, 23, 1).is_err());
}

#[test]
fn joined_rotation_cannot_release_personal_capital_or_surplus() {
    let original = BalanceLeg { initial: 8, paid: 0, burned: 0, refunded: 0, remaining: 8 };
    let shifted = BalanceLeg { refunded: 1, remaining: 7, ..original };
    assert!(protected(original, 8, original));
    assert!(!protected(shifted, 7, original));
    assert!(!protected(original, 7, original));
    assert!(!protected(original, 8, shifted));
}

#[test]
fn join_service_cannot_reaccrue_after_both_fixed_units_were_paid() {
    assert!(accrued(3, 3, 1));
    assert!(accrued(0, 2, 1));
    assert!(!accrued(3, 2, 1));
    assert!(accrued(0, 0, 2));
    assert!(!accrued(0, 1, 2));
    assert!(!accrued(1, 1, 2));
    assert!(!accrued(0, 0, 3));
}
