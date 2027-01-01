//! Check complete fee operations, including intermediate change locks which
//! can disappear again in the same block. The ledger checks each old value
//! against its predecessor. Snapshot validation checks Job terms and awards.
use super::finalization::FINAL;
use super::*;
use crate::palw_state_v2::moe3_award::minimal_review as award;

struct Row<'a> {
    index: usize,
    key: &'a [u8],
    old: Option<&'a [u8]>,
    new: Option<&'a [u8]>,
}

fn decode<T: BorshDeserialize>(raw: Option<&[u8]>) -> Result<T, PalwStateV2Error> {
    borsh::from_slice(raw.ok_or(INVALID)?).map_err(|_| INVALID)
}

impl Row<'_> {
    fn expect<T: BorshDeserialize + Eq>(&self, k: Vec<u8>, old: Option<&T>, new: Option<&T>) -> Result<(), PalwStateV2Error> {
        let matches = |raw: Option<&[u8]>, expected: Option<&T>| match expected {
            None => raw.is_none(),
            Some(value) => decode::<T>(raw).is_ok_and(|v| &v == value),
        };
        if self.key != k || !matches(self.old, old) || !matches(self.new, new) {
            return Err(INVALID);
        }
        Ok(())
    }
}

type CheckedRow<'a> = Result<Row<'a>, PalwStateV2Error>;

fn next<'a>(rows: &mut impl Iterator<Item = CheckedRow<'a>>) -> CheckedRow<'a> {
    rows.next().ok_or(INVALID)?
}

pub(in crate::palw_state_v2) fn check_fee_entries(
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    // Admission and release resize retained stock. Its own journal rows
    // can separate fee rows; never search past the supplied prefix.
    let mut rows = entries.iter().enumerate().filter_map(|(index, e)| {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = e else { return None };
        if !key.starts_with(PREFIX) {
            return None;
        }
        Some(if *table != TABLE { Err(INVALID) } else { Ok(Row { index, key, old: old.as_deref(), new: new.as_deref() }) })
    });
    while let Some(row) = rows.next() {
        let row = row?;
        if row.key.starts_with(ACCOUNT) {
            let a: FeeAccount = decode(row.new)?;
            if row.key != key(ACCOUNT, a.offer) {
                return Err(INVALID);
            }
            if row.old.is_none() {
                admission(&a, point, &mut rows)?;
            } else {
                // Binding the first claim is the only independent account write.
                let mut prior: FeeAccount = decode(row.old)?;
                if prior.paid != PaidIndex::default()
                    || prior.claim.value.is_some()
                    || a.claim.value.is_none()
                    || prior.released.value.is_some()
                    || prior.sequence != 0
                {
                    return Err(INVALID);
                }
                prior.claim = a.claim.clone();
                if prior != a {
                    return Err(INVALID);
                }
            }
        } else if row.key.starts_with(award::PREFIX) {
            // A standalone placeholder must have been consumed by admission.
            // At issuance no intervening operation may see it as released.
            let bound = next(&mut rows)?;
            if row.new.is_some() || bound.old.is_some() || bound.index != row.index + 1 {
                return Err(INVALID);
            }
            award::check_binding(point, (row.key, row.old.ok_or(INVALID)?), (bound.key, bound.new.ok_or(INVALID)?))
                .map_err(|_| INVALID)?;
        } else if row.key.starts_with(LOCK) {
            let following = next(&mut rows)?;
            if following.key.starts_with(LOCK) {
                let receipt = next(&mut rows)?;
                let account = next(&mut rows)?;
                debit(point, row, following, receipt, account)?;
            } else {
                release(point, row, following, next(&mut rows)?)?;
            }
        } else if row.key.starts_with(FINAL) {
            let prior: MinimalReviewFeeFinalizationV1 = decode(row.old)?;
            let seal: MinimalReviewFeeFinalizationV1 = decode(row.new)?;
            if row.key != key(FINAL, prior.offer)
                || prior.version != 2
                || prior.finalized
                || prior.point != slots::empty_point()
                || prior.paid_service_sompi != 0
                || prior.payment_root != Hash64::default()
                || !seal.finalized
                || seal.point != point
                || seal.version != prior.version
                || seal.offer != prior.offer
                || seal.lease != prior.lease
                || seal.cutoff_daa != prior.cutoff_daa
            {
                return Err(INVALID);
            }
        } else {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn admission<'a>(
    a: &FeeAccount,
    point: PalwBlockContextV2,
    rows: &mut impl Iterator<Item = CheckedRow<'a>>,
) -> Result<(), PalwStateV2Error> {
    if a.accepted != point
        || a.claim.value.is_some()
        || a.released.value.is_some()
        || a.head != a.original_input
        || a.remaining == 0
        || a.remaining != a.initial_amount
        || a.service_paid != 0
        || a.transaction_fees != 0
        || a.sequence != 0
        || a.paid != PaidIndex::default()
        || [a.offer, a.lease].contains(&Hash64::default())
    {
        return Err(INVALID);
    }
    next(rows)?.expect(key(ACTIVE, a.offer), None, Some(&a.lease))?;
    next(rows)?.expect(lock_key(a.head), None, Some(&a.offer))?;
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        next(rows)?.expect(payment_key(a.offer, role), None, Some(&PaymentSlot::new(a.offer, a.lease, role)))?;
    }
    let row = next(rows)?;
    let f: MinimalReviewFeeFinalizationV1 = decode(row.new)?;
    if row.old.is_some() || row.key != key(FINAL, a.offer) || f != finalization::initial(a, f.cutoff_daa) {
        return Err(INVALID);
    }
    let reservation = next(rows)?;
    let (offer, lease, _) = award::reserved(reservation.key, reservation.new.ok_or(INVALID)?).map_err(|_| INVALID)?;
    if reservation.old.is_some() || (offer, lease) != (a.offer, a.lease) {
        return Err(INVALID);
    }
    Ok(())
}

fn debit(
    point: PalwBlockContextV2,
    spent: Row<'_>,
    change: Row<'_>,
    receipt: Row<'_>,
    account: Row<'_>,
) -> Result<(), PalwStateV2Error> {
    // These four fixed-size writes have zero net growth. Nothing else
    // may observe, or reuse, the head between removal and replacement.
    if change.index != spent.index + 1 || receipt.index != change.index + 1 || account.index != receipt.index + 1 {
        return Err(INVALID);
    }
    let slot: PaymentSlot = decode(receipt.new)?;
    slot.validate().map_err(|_| INVALID)?;
    let o = &slot.payment.opening;
    let mut a: FeeAccount = decode(account.old)?;
    if !slot.paid
        || slot.payment.accepted != point
        || !history::later(a.accepted, point)
        || receipt.key != payment_key(a.offer, slot.role)
        || decode::<PaymentSlot>(receipt.old)? != PaymentSlot::new(a.offer, a.lease, slot.role)
        || o.source_index == 0
        || o.source.subsidy != 0
        || o.source.block == point.block
        || o.source.blue_score >= point.blue_score
        || [o.transaction, o.transaction_hash, o.entry_hash, o.source.block, point.block].contains(&Hash64::default())
    {
        return Err(INVALID);
    }
    spent.expect(lock_key(o.input), Some(&a.offer), None)?;
    change.expect(lock_key(o.change), None, Some(&a.offer))?;
    payment::advance_account(&mut a, o)?;
    if account.key != key(ACCOUNT, a.offer) || decode::<FeeAccount>(account.new)? != a {
        return Err(INVALID);
    }
    Ok(())
}

fn release(point: PalwBlockContextV2, lock: Row<'_>, active: Row<'_>, account: Row<'_>) -> Result<(), PalwStateV2Error> {
    let mut prior: FeeAccount = decode(account.old)?;
    let a: FeeAccount = decode(account.new)?;
    prior.paid.validate().map_err(|_| INVALID)?;
    if account.key != key(ACCOUNT, prior.offer)
        || prior.paid.len() != prior.sequence as usize
        || prior.released.value.is_some()
        || !history::later(prior.accepted, point)
        || a.released.value.is_none_or(|(_, clock)| clock == 0)
        || !history::release_delta(&prior, &a, point)
    {
        return Err(INVALID);
    }
    lock.expect(lock_key(prior.head), Some(&prior.offer), None)?;
    active.expect(key(ACTIVE, prior.offer), Some(&prior.lease), None)?;
    prior.released = a.released.clone();
    if prior != a {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
