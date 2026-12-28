//! The unbound fee account owns one review slot before Work exists. Work
//! admission binds that account and adds its active row in the same delta.
use super::*;
use crate::palw_state_v2::{
    fast_cycle::FastCycleLeaseReceipt,
    fast_jobs::{ClaimCapacityHold, JobPhaseV1},
    minimal_review,
};

pub(in crate::palw_state_v2) fn check_review_slots(
    state: &PalwChainStateV2,
    proposed: Option<&FastCycleLeaseReceipt>,
) -> io::Result<()> {
    check_review_batch(state, proposed, u32::from(proposed.is_some()))
}

pub(in crate::palw_state_v2) fn check_review_batch(
    state: &PalwChainStateV2,
    proposed: Option<&FastCycleLeaseReceipt>,
    additional: u32,
) -> io::Result<()> {
    let mut required = proposed.is_some_and(|duty| duty.lease.independent());
    // Keep legacy-only history on its original admission rules. The original
    // evidence and coverage cuts outlive every unbound review on the lease.
    if !required && !state.fast_cycle_leases()?.iter().any(|duty| duty.lease.independent()) {
        return Ok(());
    }
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing review reservation table"))?;
    let mut limit = match proposed {
        Some(duty) => duty.profile.review.ok_or_else(|| invalid("missing proposed review policy"))?.max_active_reviews,
        None => u32::MAX,
    };
    let mut pending = 0u32;
    for ((table, k), raw) in route.aux.range((TABLE, ACTIVE.to_vec())..) {
        if *table != TABLE || !k.starts_with(ACTIVE) {
            break;
        }
        let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid review reservation key"))?);
        let account = read::<FeeAccount>(state, key(ACCOUNT, id))?.ok_or_else(|| invalid("review reservation lost fee account"))?;
        if account.offer != id || account.lease != borsh::from_slice::<Hash64>(raw)? || account.released.value.is_some() {
            return Err(invalid("inconsistent review reservation owner"));
        }
        if let Some(claim) = account.claim.value {
            if state.review_slot_owner(claim)? != Some((id, account.lease)) {
                return Err(invalid("review reservation has no matching Work"));
            }
            // Active Work is counted below. Unpaid fees can outlive the review.
            continue;
        }
        let row = state.fast_cycle_offer(id)?.ok_or_else(|| invalid("pending review lost Job"))?;
        if row.offer.lease != account.lease || row.accepted != account.accepted || row.offer.review.is_none() {
            return Err(invalid("pending review changes Job or lease"));
        }
        if row.original_fee_released || matches!(row.phase, JobPhaseV1::Unexecuted { .. }) {
            continue;
        }
        let duty = state.fast_cycle_lease(account.lease)?.ok_or_else(|| invalid("pending review lost lease"))?;
        required |= duty.lease.independent();
        limit = limit.min(duty.profile.review.ok_or_else(|| invalid("pending review lost policy"))?.max_active_reviews);
        pending = pending.checked_add(1).ok_or_else(|| invalid("pending review count overflow"))?;
    }
    if required {
        let (active, limit) = minimal_review::active_load(state, limit)?;
        let used = pending.checked_add(active).ok_or_else(|| invalid("review slot count overflow"))?;
        if used > limit || additional > limit - used {
            return Err(io::Error::new(io::ErrorKind::InvalidData, ClaimCapacityHold::Reviews { pending, active, limit }));
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn bound_review_claim(state: &PalwChainStateV2, offer: Hash64) -> io::Result<Option<Hash64>> {
    let account = read::<FeeAccount>(state, key(ACCOUNT, offer))?.ok_or_else(|| invalid("review lost fee account"))?;
    Ok(account.claim.value)
}

#[cfg(test)]
mod tests;
