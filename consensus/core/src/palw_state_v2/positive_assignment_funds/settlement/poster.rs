//! Reconcile A's fixed charges at the original pre-debit cursor. The
//! writer already does this while allocating the shared A/J ordinal.
use super::*;
use crate::palw_positive_assignment_funds_v2::{assignment_payment_follows_v2, assignment_tx_precedes_v2, record_fixed_service_v2};

#[inline(never)]
pub(super) fn check_prefix(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    row: &AssignmentSettlementRow,
    // Archive reads the pre-transaction prefix. CAS already has this
    // output in aux on both walks. Never count the current row on undo.
    staged: Option<&AssignmentSettlementRow>,
) -> Result<(), PalwStateV2Error> {
    let read = |k: NativeRowKey| {
        let address = (KERNEL_AUX_TABLE, k.encode());
        native(&address.1, aux.get(&address).ok_or_else(mismatch)?)
    };
    let id = row.assignment;
    let NativeRowBody::AssignmentFunding(f) = read(NativeRowKey::AssignmentFunding(id))? else { return Err(mismatch()) };
    let NativeRowBody::AssignmentJournalHead(head) = read(NativeRowKey::AssignmentJournalHead(id))? else { return Err(mismatch()) };
    // Frame zero is Open. Each earlier settlement has at most two fixed
    // outputs, plus at most one pending output before this one. Only two
    // A charges per Assignment can reach this scan in a valid history.
    if row.ordinal / 2 >= head.next_ordinal || head.next_ordinal >= u64::from(u32::MAX) {
        return Err(mismatch());
    }
    let mut seen = [false; 2];
    let unit = |seen: &mut [bool; 2], s: &AssignmentSettlementRow| {
        record_fixed_service_v2(seen, f.original_outpoint, s.receipt.origin.carrier_transaction)
    };
    let (mut paid, mut paying) = (0u64, row.amount);
    let first = staged.unwrap_or(row);
    if let Some(prior) = staged {
        if prior.origin != row.origin || !assignment_payment_follows_v2(prior, row) || !unit(&mut seen, prior) {
            return Err(mismatch());
        }
        plus(&mut paying, prior.amount)?;
    }

    // Canonical keys are unique, but LE suffixes are not sorted numerically.
    // Count all lower ordinals in this one worker's prefix, including J;
    // only A contributes to its fee balance or occupies one of its units.
    let mut prefix = NativeRowKey::AssignmentSettlement { assignment: id, leg: row.leg, party: row.party, ordinal: 0 }.encode();
    prefix.truncate(prefix.len() - 8);
    let mut count = 0u64;
    for ((table, key), bytes) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
        if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
            break;
        }
        let NativeRowBody::AssignmentSettlement(prior) = native(key, bytes)? else { return Err(mismatch()) };
        if staged.is_none() && prior == *row {
            continue;
        }
        if count >= first.ordinal
            || prior.ordinal >= first.ordinal
            || (prior.ordinal + 1 == first.ordinal && !assignment_payment_follows_v2(&prior, first))
        {
            return Err(mismatch());
        }
        count += 1;
        if prior.funding != AssignmentSettlementFundingV2::Poster {
            continue;
        }
        if prior.recipient != row.recipient || !unit(&mut seen, &prior) {
            return Err(mismatch());
        }
        validate_assignment_once_reference_v2(aux, &prior).map_err(|_| mismatch())?;
        if prior.origin == row.origin {
            if prior.debit != row.debit {
                return Err(mismatch());
            }
            plus(&mut paying, prior.amount)?;
        } else {
            let last = f.last_settlement.ok_or_else(mismatch)?;
            if prior.debit == row.debit
                || (prior.origin != last.origin && !assignment_tx_precedes_v2(prior.origin, last.origin))
                || !assignment_tx_precedes_v2(last.origin, row.origin)
            {
                return Err(mismatch());
            }
            plus(&mut paid, prior.amount)?;
        }
    }
    if count != first.ordinal || paid != f.fee.paid || paying > f.earned_service_due || !unit(&mut seen, row) {
        return Err(mismatch());
    }
    Ok(())
}
