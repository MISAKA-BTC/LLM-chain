//! Historical receipts are not the current outpoint index. In particular a
//! released account must never remove another Job's live lock during replay.
use super::*;
use crate::palw_fast_final600::ORIGINAL_WINDOW_MS;
use crate::palw_state_v2::fast_jobs::{AcceptedJobOfferV1, fee_key};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Original,
    Review,
}

fn owners(state: &PalwChainStateV2, input: TransactionOutpoint) -> io::Result<(Option<Hash64>, Option<Hash64>)> {
    Ok((read(state, fee_key(input))?, read(state, lock_key(input))?))
}

// A public supply probe is an ordinary paid opening. Neither of its
// two debits is a transfer of the Job's dedicated review fee.
pub(in crate::palw_state_v2) fn available_for_probe(state: &PalwChainStateV2, input: TransactionOutpoint) -> io::Result<bool> {
    Ok(owners(state, input)? == (None, None))
}

// Also run against the staged state before the first write. A projection
// against the parent cannot speak for reservations made later in this fold.
pub(in crate::palw_state_v2) fn check_free(state: &PalwChainStateV2, offer: &JobOfferV1) -> io::Result<()> {
    let original = offer.original_fee.input;
    let review = offer.review.as_ref().ok_or_else(|| invalid("independent Job lost review fee"))?.fee_input;
    if original == review || owners(state, original)? != (None, None) || owners(state, review)? != (None, None) {
        return Err(invalid("independent Job fee input already reserved"));
    }
    Ok(())
}

enum Status {
    Held,
    Spent,
    OriginalReleased,
    ReviewReleased(PalwBlockContextV2, u64),
}

// Returns true only for a verified later lock involving an independent
// lease. The caller keeps the original v1-only index semantics otherwise.
fn later_lock(
    state: &PalwChainStateV2,
    old: &AcceptedJobOfferV1,
    kind: Use,
    input: TransactionOutpoint,
    amount: u64,
    status: Status,
) -> io::Result<bool> {
    let (original, review) = owners(state, input)?;
    let prior = old.id();
    let (next, purpose) = match (original, review) {
        (None, None) => return Ok(false),
        (Some(id), None) => (id, Use::Original),
        (None, Some(id)) => (id, Use::Review),
        (Some(_), Some(_)) => return Err(invalid("overlapping Job fee locks")),
    };
    if next == prior {
        if kind != purpose || !matches!(status, Status::Held) {
            return Err(invalid("stale or misdirected Job fee lock"));
        }
        return Ok(false);
    }
    let current = state.fast_cycle_offer(next)?.ok_or_else(|| invalid("fee lock lost its current Job"))?;
    let lease = |id| state.fast_cycle_lease(id)?.ok_or_else(|| invalid("fee lock lost its lease"));
    let before = lease(old.offer.lease)?;
    let after = lease(current.offer.lease)?;
    if !before.lease.independent() && !after.lease.independent() {
        return Ok(false);
    }
    let (release, clock, exclusive) = match status {
        Status::OriginalReleased => {
            let start = before.profile.cycle_start(old.offer.cycle_sequence).map_err(invalid)?;
            (old.accepted, start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or_else(|| invalid("fee clock overflow"))?, true)
        }
        Status::ReviewReleased(point, clock) => (point, clock, false),
        _ => return Err(invalid("Job fee input is still held or already spent")),
    };
    let elapsed = clock.checked_sub(before.profile.origin_ms).ok_or_else(|| invalid("release clock underflow"))?;
    let at = current.accepted_clock_ms.checked_sub(after.profile.origin_ms).ok_or_else(|| invalid("intake clock underflow"))?;
    if at < elapsed
        || (exclusive && at == elapsed)
        || current.accepted.block == release.block
        || current.accepted.blue_score <= release.blue_score
        || current.accepted.daa_score < release.daa_score
        || current.fee_payer != old.fee_payer
    {
        return Err(invalid("fee reassignment predates release or changes payer"));
    }
    match purpose {
        Use::Original => {
            if current.offer.original_fee.input != input
                || current.fee_source_amount != amount
                || current.original_fee_released
                || current.original_fee_paid.is_some()
            {
                return Err(invalid("wrong current Original fee owner"));
            }
        }
        Use::Review => {
            let a = read::<FeeAccount>(state, key(ACCOUNT, next))?.ok_or_else(|| invalid("current review fee account missing"))?;
            if a.offer != next
                || a.lease != current.offer.lease
                || a.accepted != current.accepted
                || a.payer != current.fee_payer
                || a.head != input
                || a.original_input != input
                || a.remaining != amount
                || a.initial_amount != amount
                || a.sequence != 0
                || a.released.value.is_some()
                || current.offer.review.is_none_or(|t| t.fee_input != input)
            {
                return Err(invalid("wrong current review fee owner"));
            }
        }
    }
    Ok(true)
}

pub(in crate::palw_state_v2) fn check_original(state: &PalwChainStateV2, row: &AcceptedJobOfferV1) -> io::Result<()> {
    let input = row.offer.original_fee.input;
    let status = if row.original_fee_released {
        Status::OriginalReleased
    } else if row.original_fee_paid.is_some() {
        Status::Spent
    } else {
        Status::Held
    };
    let expected = matches!(status, Status::Held).then(|| row.id());
    let actual = read::<Hash64>(state, fee_key(input))?;
    if !later_lock(state, row, Use::Original, input, row.fee_source_amount, status)? && actual != expected {
        return Err(invalid("missing or changed Original fee index"));
    }
    Ok(())
}

pub(super) fn check_review(state: &PalwChainStateV2, row: &AcceptedJobOfferV1, a: &FeeAccount) -> io::Result<bool> {
    let status = a.released.value.map_or(Status::Held, |(point, clock)| Status::ReviewReleased(point, clock));
    later_lock(state, row, Use::Review, a.head, a.remaining, status)
}

pub(super) fn check_spent(state: &PalwChainStateV2, row: &AcceptedJobOfferV1, input: TransactionOutpoint) -> io::Result<()> {
    later_lock(state, row, Use::Review, input, 0, Status::Spent).map(drop)
}

#[cfg(test)]
mod tests;
