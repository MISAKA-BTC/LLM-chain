//! Bind the exact queue additions to the first monetary release. Compare the
//! forward journal on both replay and undo, while the released state exists.
use super::maturity_receipt::{DEBIT, MATURE, custody_opening};
use super::*;

const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("service payout differs from original monetary release");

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
