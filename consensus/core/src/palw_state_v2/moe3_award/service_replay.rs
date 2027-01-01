//! Bind the exact queue additions to the first monetary release. Compare the
//! forward journal on both replay and undo, while the released state exists.
use super::maturity_receipt::{DEBIT, MATURE, custody_opening};
use super::*;

const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("service payout differs from original monetary release");

// At the award tip none of these credits has reached a coinbase.
// The payer can also hold several seats. Each shared balance must cover
// their sum; older, unrelated credits need not be attributed to this award.
fn queued(state: &PalwChainStateV2, shares: impl IntoIterator<Item = (Hash64, u64)>, expected: u64) -> Result<(), PalwStateV2Error> {
    use crate::palw_tb1::mad2_admission::service::MAX_SEATS;
    let mut held = [(Hash64::default(), 0u64); MAX_SEATS + 1];
    let mut count = 0;
    let mut total = 0u64;
    for (payee, amount) in shares {
        if amount == 0 {
            continue;
        }
        total = total.checked_add(amount).ok_or(INVALID)?;
        if let Some((_, sum)) = held[..count].iter_mut().find(|(who, _)| *who == payee) {
            *sum = sum.checked_add(amount).ok_or(INVALID)?;
        } else {
            *held.get_mut(count).ok_or(INVALID)? = (payee, amount);
            count += 1;
        }
    }
    if total != expected
        || held[..count].iter().any(|(who, minimum)| {
            state.pending_payout(&palw_panel_payout_key_v1(who)).is_none_or(|row| row.payload != *who || row.amount < *minimum)
        })
    {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn check_issuance_queue(
    state: &PalwChainStateV2,
    receipt: &AwardReceipt,
    award: &MinimalReviewAwardReceiptV2,
) -> Result<(), PalwStateV2Error> {
    if !state.last_point().is_some_and(|tip| tip.block == receipt.block) {
        return Ok(()); // A later point may already have paid the selected queue.
    }
    let claim = award.quote.claim;
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let funding = state.moe3_issued_funding(claim).ok_or(INVALID)?;
    let plan = issued_income::original_plan(state, route, claim, &funding, receipt).map_err(|_| INVALID)?;
    let reimbursement = (award.quote.payer, award.quote.reimbursement_sompi);
    let debit = market_expiry::ServiceDebit::from_native_award(route, claim, receipt, &funding).map_err(|_| INVALID)?;
    if (debit.service_sompi != 0)
        != state.moe3_due_service_debit().map_err(|_| INVALID)?.is_some_and(|row| row.reference.claim == claim)
    {
        return Err(INVALID);
    }
    queued(state, std::iter::once(reimbursement).chain(plan.iter().flat_map(|p| p.payments(receipt.bft))), debit.service_sompi)
}

// The service input of a Minimal award is spent by the next selected
// block even when the physical payout is delayed by earlier queue keys.
// A fresh award can install a new input only after this one is retired.
pub(in crate::palw_state_v2) fn check_parent_debit(
    parent: &PalwChainStateV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    let Some(route) = parent.kernel_route.as_ref() else { return Ok(()) };
    let Some(raw) = route.aux.get(&(TABLE, market_expiry::SERVICE.to_vec())) else { return Ok(()) };
    let claim = borsh::from_slice::<Hash64>(raw).map_err(|_| INVALID)?;
    let slot = [minimal_review::PREFIX, &[1], claim.as_byte_slice()].concat();
    if !route.aux.contains_key(&(TABLE, slot)) {
        return Ok(()); // Legacy service terms have no reimbursement slot.
    }
    let award = parent.moe3_minimal_review_award(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let receipt = parent.moe3_award_receipt(claim).ok_or(INVALID)?;
    if parent.last_point().is_none_or(|p| p.block != receipt.block)
        || parent.minimal_review_reward_quote(claim, receipt.coinbase).map_err(|_| INVALID)?.as_ref() != Some(&award.quote)
    {
        return Err(INVALID);
    }
    check_issuance_queue(parent, &receipt, &award)?;
    retire(entries, raw)
}

fn retire(entries: &[PalwDeltaEntryV2], raw: &[u8]) -> Result<(), PalwStateV2Error> {
    let mut rows = entries.iter().filter_map(|e| match e {
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key.as_slice() == market_expiry::SERVICE => {
            Some((old.as_deref(), new.as_deref()))
        }
        _ => None,
    });
    if rows.next() != Some((Some(raw), None)) {
        return Err(INVALID);
    }
    if let Some(next) = rows.next() {
        let (None, Some(new)) = next else { return Err(INVALID) };
        if new == raw || borsh::from_slice::<Hash64>(new).is_err() || rows.next().is_some() {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn payouts(entries: &[PalwDeltaEntryV2], shares: impl IntoIterator<Item = (Hash64, u64)>) -> Result<u64, PalwStateV2Error> {
    let mut rows = entries.iter();
    let mut sum = 0u64;
    for (payee, amount) in shares {
        if amount == 0 {
            continue;
        }
        let Some(PalwDeltaEntryV2::Payout { key, old, new: Some(new) }) = rows.next() else { return Err(INVALID) };
        if *key != palw_panel_payout_key_v1(&payee)
            || new.payload != payee
            || old.is_some_and(|r| r.payload != payee)
            || old.map_or(0, |r| r.amount).checked_add(amount) != Some(new.amount)
        {
            return Err(INVALID);
        }
        sum = sum.checked_add(amount).ok_or(INVALID)?;
    }
    // Both writers finish their service run before writing the next
    // custody/market row. No additional payment belongs to this allocation.
    if matches!(rows.next(), Some(PalwDeltaEntryV2::Payout { .. })) {
        return Err(INVALID);
    }
    Ok(sum)
}

pub(in crate::palw_state_v2) fn check(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if !delta.entries.iter().rev().any(|e| matches!(e, PalwDeltaEntryV2::LastPoint { new: Some(_), .. })) {
        return Ok(());
    }
    let mut maturity = None;
    let mut service = None;
    let mut issued = false;
    for (i, e) in delta.entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = e else { continue };
        let immediate = key.strip_prefix(minimal_review::PREFIX).and_then(|k| k.strip_prefix(&[1]));
        let id = if let Some(raw) = key.strip_prefix(DEBIT) {
            let Some((&kind, bytes)) = raw.split_last() else { return Err(INVALID) };
            if kind != 0 {
                continue;
            }
            let claim = Hash64::from_bytes(bytes.try_into().map_err(|_| INVALID)?);
            if old.is_some() || new.is_none() || service.replace(claim).is_some() {
                return Err(INVALID);
            }
            continue;
        } else if let Some(id) = immediate {
            if issued {
                return Err(INVALID);
            }
            issued = true;
            id
        } else if let Some(id) = key.strip_prefix(MATURE) {
            id
        } else {
            continue;
        };
        let claim = Hash64::from_bytes(id.try_into().map_err(|_| INVALID)?);
        let route = state.kernel_route.as_ref().ok_or(INVALID)?;
        if old.is_some() || new.is_none() || route.aux.get(&(TABLE, key.clone())) != new.as_ref() {
            return Err(INVALID);
        }
        let receipt = state.moe3_award_receipt(claim).ok_or(INVALID)?;
        let funding = state.moe3_issued_funding(claim).ok_or(INVALID)?;
        let mut tail = &delta.entries[i + 1..];
        if immediate.is_some() {
            // The placeholder and awarded slot have identical encoded size.
            // No lease growth entry separates it from these payments.
            let (_, daa, award) =
                immediate_custody::ImmediateCustody::open(state, claim, &receipt).map_err(PalwStateV2Error::DeltaMismatch)?;
            if receipt.block != delta.point.block || daa != delta.point.daa_score {
                return Err(INVALID);
            }
            let plan = issued_income::original_plan(state, route, claim, &funding, &receipt).map_err(|_| INVALID)?;
            let reimbursement = (award.quote.payer, award.quote.reimbursement_sompi);
            let shares = std::iter::once(reimbursement).chain(plan.iter().flat_map(|p| p.payments(receipt.bft)));
            let total = payouts(tail, shares)?;
            let debit = market_expiry::ServiceDebit::from_native_award(route, claim, &receipt, &funding)
                .map_err(PalwStateV2Error::DeltaMismatch)?;
            if debit.service_sompi != total {
                return Err(INVALID);
            }
        } else {
            if maturity.is_some() {
                return Err(INVALID);
            }
            let raw = route.aux.get(&(TABLE, row(b'L', id))).ok_or(INVALID)?;
            let locked =
                LockedAward::decode_bounded(raw, MAX_DEFERRED_AWARD_CUSTODY_BYTES).map_err(PalwStateV2Error::DeltaMismatch)?;
            locked.check_service_plan(state, claim, &receipt, &funding).map_err(PalwStateV2Error::DeltaMismatch)?;
            let opening = custody_opening(route, claim, &locked, &receipt, &funding).map_err(PalwStateV2Error::DeltaMismatch)?;
            let point = opening.maturity.ok_or(INVALID)?;
            if point.matured_at != delta.point.block || point.matured_daa != delta.point.daa_score {
                return Err(INVALID);
            }
            if matches!(tail.first(),Some(PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,old:Some(_),new:None})
                if *key==maturity_progress::MaturitySearch::key(claim))
            {
                tail = &tail[1..];
            }
            let total = payouts(tail, locked.service.iter().copied())?;
            maturity = Some((claim, total));
        }
    }
    if maturity.and_then(|(claim, total)| (total > 0).then_some(claim)) != service {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reimbursement_and_repeated_bft_seats_need_their_combined_queue_balance() {
        let h = Hash64::from_u64_word;
        let payer = h(5);
        let other = h(8);
        let key = palw_panel_payout_key_v1(&payer);
        let mut state = PalwChainStateV2::genesis();
        let shares = [(payer, 3), (other, 5), (payer, 2), (payer, 1)];
        state.pending_payouts.insert(palw_panel_payout_key_v1(&other), PalwPayoutV2 { payload: other, amount: 50 });
        assert!(queued(&state, shares, 11).is_err());
        for (amount, payload, ok) in [(5, payer, false), (6, other, false), (6, payer, true), (16, payer, true)] {
            state.pending_payouts.insert(key, PalwPayoutV2 { payload, amount });
            assert_eq!(queued(&state, shares, 11).is_ok(), ok);
        }
        assert!(queued(&state, shares, 10).is_err());
        assert!(queued(&state, [(payer, u64::MAX), (payer, 1)], 0).is_err());
        queued(&PalwChainStateV2::genesis(), [(payer, 0)], 0).unwrap();
    }

    #[test]
    fn selected_service_debit_retires_once_before_a_different_award_reuses_the_slot() {
        let raw = borsh::to_vec(&Hash64::from_u64_word(6)).unwrap();
        let fresh = borsh::to_vec(&Hash64::from_u64_word(7)).unwrap();
        let row = |old, new| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: market_expiry::SERVICE.to_vec(), old, new };
        let close = row(Some(raw.clone()), None);
        let open = row(None, Some(fresh.clone()));
        retire(std::slice::from_ref(&close), &raw).unwrap();
        retire(&[close.clone(), open.clone()], &raw).unwrap();
        assert!(retire(&[], &raw).is_err());
        assert!(retire(&[open, close.clone()], &raw).is_err());
        assert!(retire(&[row(Some(raw.clone()), Some(fresh))], &raw).is_err());
        assert!(retire(&[close.clone(), row(None, Some(raw.clone()))], &raw).is_err());
        assert!(retire(&[close.clone(), close], &raw).is_err());
    }

    #[test]
    fn payout_replay_preserves_each_increment_and_original_destination() {
        let h = Hash64::from_u64_word;
        let entry = |n, old, new| PalwDeltaEntryV2::Payout {
            key: palw_panel_payout_key_v1(&h(n)),
            old: (old != 0).then_some(PalwPayoutV2 { payload: h(n), amount: old }),
            new: Some(PalwPayoutV2 { payload: h(n), amount: new }),
        };
        let shares = [(h(1), 2), (h(2), 0), (h(1), 3)];
        assert_eq!(payouts(&[entry(1, 7, 9), entry(1, 9, 12)], shares).unwrap(), 5);
        assert!(payouts(&[entry(1, 7, 12)], shares).is_err());
        assert!(payouts(&[entry(2, 7, 9), entry(1, 9, 12)], shares).is_err());
        assert!(payouts(&[entry(1, 7, 9), entry(1, 9, 12), entry(1, 12, 15)], shares).is_err());
        assert!(payouts(&[entry(1, u64::MAX, 1)], [(h(1), 2)]).is_err());
    }
}
