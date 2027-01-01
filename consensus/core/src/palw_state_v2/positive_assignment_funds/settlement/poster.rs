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
    let mut checked = Paid::default();
    let mut paying = 0u64;
    let mut proposed = row.amount;
    let first = staged.unwrap_or(row);
    if let Some(prior) = staged {
        if prior.origin != row.origin
            || !assignment_payment_follows_v2(prior, row)
            || !record_fixed_service_v2(&mut checked.fixed_units, f.original_outpoint, prior.receipt.origin.carrier_transaction)
        {
            return Err(mismatch());
        }
        plus(&mut proposed, prior.amount)?;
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
        checked.prior_service(aux, &f, prior, row.origin, row.recipient, &mut paying)?;
    }
    if count != first.ordinal {
        return Err(mismatch());
    }
    checked.proposed(&f, row.receipt, proposed, paying)
}

// Share the two fixed units and the pre-debit balance between native
// ordinal allocation, archive staging and both directions of the CAS.
// The selected row already has its once record. An unposted output
// must instead be checked by its own enclosing checkpoint.
impl Paid {
    pub(in super::super) fn prior_service(
        &mut self,
        aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
        f: &AssignmentFundingRow,
        prior: AssignmentSettlementRow,
        at: AcceptedOrigin,
        recipient: Digest,
        paying: &mut u64,
    ) -> Result<(), PalwStateV2Error> {
        if prior.assignment != f.assignment
            || prior.recipient != recipient
            || prior.once.origin != prior.origin
            || prior.leg != AssignmentSettlementLegV2::ServiceFee
        {
            return Err(mismatch());
        }
        let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, prior.once.digest.0.to_vec());
        let marker = marker_data(&key.1, aux.get(&key).ok_or_else(mismatch)?, &prior)?;
        if let AssignmentSettlementFundingV2::Prover(_) = prior.funding {
            // A and J have the same service beneficiary and ordinal space.
            // A missing J debit cannot justify skipping an ordinal, but a
            // valid J debit must not reduce A's fee or occupy its units.
            if marker.obligation
                != PalwSettlementObligationV1::assignment_service_v2(prior.assignment, prior.receipt.digest, prior.party)
                || prior.debit == f.original_outpoint
                || Some(prior.debit) == f.current_outpoint
                || !assignment_tx_precedes_v2(f.funding_origin, prior.receipt.origin)
                || !assignment_tx_precedes_v2(prior.receipt.origin, prior.origin)
                || !assignment_tx_precedes_v2(prior.origin, at)
            {
                return Err(mismatch());
            }
            return Ok(());
        }
        self.record(f, prior, marker)?;
        if prior.origin == at {
            if Some(prior.debit) != f.current_outpoint {
                return Err(mismatch());
            }
            // A prior output of the same transaction has not yet reduced
            // the selected fee balance. Count it against this payment.
            return plus(paying, prior.amount);
        }
        let last = f.last_settlement.ok_or_else(mismatch)?;
        if Some(prior.debit) == f.current_outpoint
            || (prior.origin != last.origin && !assignment_tx_precedes_v2(prior.origin, last.origin))
            || !assignment_tx_precedes_v2(last.origin, at)
        {
            return Err(mismatch());
        }
        Ok(())
    }

    pub(in super::super) fn proposed(
        &mut self,
        f: &AssignmentFundingRow,
        receipt: AcceptedMaterial,
        amount: u64,
        paying: u64,
    ) -> Result<(), PalwStateV2Error> {
        if amount == 0
            || self.paid[1].checked_sub(paying) != Some(f.fee.paid)
            || paying.checked_add(amount).is_none_or(|n| n > f.earned_service_due)
            || !record_fixed_service_v2(&mut self.fixed_units, f.original_outpoint, receipt.origin.carrier_transaction)
        {
            return Err(mismatch());
        }
        Ok(())
    }
}
