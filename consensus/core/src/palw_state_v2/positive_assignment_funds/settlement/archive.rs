//! Cross-check retained op12 events against their *own* native debit in
//! the original accepting delta. The archive loader has already checked
//! membership, the selected parent, Full, populated entries and prefix root.
//! No payment is authorized by this comparison.
use super::*;
use crate::mldsa87_primitives::p2pkh_mldsa87_payload;
use misaka_palw_positive_contract::assignment::rows::AssignmentJournalFrameRow;

// Only mutable balances may differ. A later debit must in turn appear
// in Assignment control history or Case source replay and close the same
// cursor chain. At the last debit the selected row must match byte for byte.
#[inline(never)]
fn retained_funding(key: &[u8], current: &[u8], written: &[u8], at: AcceptedOrigin) -> Result<(), PalwStateV2Error> {
    if current == written {
        return Ok(());
    }
    // An intact earlier receipt does not authorize another account, or
    // a later event that merely restamps the cursor. The earlier debit
    // must still be included in every cumulative counter at the tip.
    let (prior, last, cursor) = match (&native(key, written)?, &native(key, current)?) {
        (NativeRowBody::AssignmentFunding(old), NativeRowBody::AssignmentFunding(new))
            if old.current_outpoint.is_some() && poster_progress(old, new) =>
        {
            (old.last_settlement, new.last_settlement, new.current_outpoint)
        }
        (NativeRowBody::Funding(old), NativeRowBody::Funding(new)) if case_progress(old, new) => {
            (old.last_settlement, new.last_settlement, new.current_outpoint)
        }
        _ => return Err(mismatch()),
    };
    let later = last.ok_or_else(mismatch)?.origin;
    if prior.is_none_or(|m| m.origin != at)
        || later.event_ordinal != 0
        || later.carrier_transaction == at.carrier_transaction
        || cursor.is_some_and(|out| out.transaction != later.carrier_transaction)
        || !crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2(at, later)
    {
        return Err(mismatch());
    }
    Ok(())
}

/// Only the interval beginning at this event's committed checkpoint is
/// admissible. Stop at the very first journal head. Neither a later event
/// nor an earlier payment at the same DAA can supply part of this interval.
pub(in crate::palw_state_v2) fn interval<'a>(
    (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
    delta: &'a PalwStateDeltaV2,
    at: AcceptedOrigin,
    start: u64,
    head: NativeRowKey,
) -> Result<&'a [PalwDeltaEntryV2], PalwStateV2Error> {
    if at.event_ordinal != 0
        || at.accepting_block.0 != delta.point.block.as_bytes()
        || at.accepted_blue_score != delta.point.blue_score
        || at.accepted_daa != delta.point.daa_score
    {
        return Err(mismatch());
    }
    let aux = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let retained = &selected.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let start = usize::try_from(start).map_err(|_| mismatch())?;
    let tail = delta.entries.get(start..).ok_or_else(mismatch)?;
    for (i, entry) in tail.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(new) } = entry else { return Err(mismatch()) };
        // The r1 writer updates a given key at most once per payment.
        // In particular markers must be absent and a response unpaid.
        if key.len() > misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES {
            return Err(mismatch());
        }
        let address = (*table, key.clone());
        if aux.get(&address) != old.as_ref() {
            return Err(mismatch());
        }
        // The receipt and its once marker are immutable. An accepted
        // historical delta alone cannot stand in for either side of this
        // pair at the selected tip. Reuse the bounded prefix lookup key.
        let immutable = match *table {
            PALW_SETTLEMENT_ONCE_TABLE_V1 => true,
            KERNEL_AUX_TABLE => match key_kind(key)? {
                kind @ (NativeRowKey::AssignmentJournalHead(_) | NativeRowKey::JournalHead(_)) => {
                    return (kind == head).then_some(&tail[..=i]).ok_or_else(mismatch);
                }
                NativeRowKey::AssignmentSettlement { .. } | NativeRowKey::ServiceReceipt { .. } => true,
                NativeRowKey::AssignmentFunding(_) | NativeRowKey::Funding(_) => {
                    retained_funding(key, retained.get(&address).ok_or_else(mismatch)?, new, at)?;
                    false
                }
                _ => false,
            },
            crate::palw_positive_certification_v2::POSITIVE_CERTIFICATION_TABLE_V2 => false,
            _ => return Err(mismatch()),
        };
        if immutable && retained.get(&address) != Some(new) {
            return Err(mismatch());
        }
    }
    Err(mismatch())
}

pub(in crate::palw_state_v2) fn output(tx: &Transaction, index: usize, recipient: Digest, value: u64) -> Result<(), PalwStateV2Error> {
    let out = tx.outputs.get(index).ok_or_else(mismatch)?;
    if value == 0 || out.value != value || p2pkh_mldsa87_payload(&out.script_public_key).is_none_or(|p| p.as_bytes() != recipient.0) {
        return Err(mismatch());
    }
    Ok(())
}

impl AssignmentControlBoundaryV2 {
    /// Compare the actual outputs with every original A tranche, including
    /// the single combined refund and the optional continuation. The input
    /// and fee have already been validated at this same archive boundary.
    pub fn check_archived_poster_debit_v2(
        &self,
        (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        frame: AssignmentJournalFrameRow,
        tx: &Transaction,
        populated: &[crate::tx::UtxoEntry],
        result_prefix: Option<&PalwChainStateV2>,
    ) -> Result<(), PalwStateV2Error> {
        self.check_populated_data(tx, populated, self.fee).map_err(|_| mismatch())?;
        if frame.header.kind != AssignmentJournalEventKindV2::Settlement
            || self.origin != frame.header.origin
            || self.assignment != frame.header.assignment
        {
            return Err(mismatch());
        }
        check_preceding_frame(&prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux, &frame)?;
        let entries = interval(
            (prefix, selected),
            delta,
            self.origin,
            self.before_delta_end,
            NativeRowKey::AssignmentJournalHead(self.assignment),
        )?;
        let mut seen = false;
        visit_entries(delta.point, entries, |start, end| {
            if start != 0 || end != entries.len() || seen {
                return Err(mismatch());
            }
            seen = true;
            Ok(())
        })?;
        let [pairs @ .., funding, assignment, journal, _] = entries else { return Err(mismatch()) };
        let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(bytes), .. } = journal else { return Err(mismatch()) };
        if native(key, bytes)? != NativeRowBody::AssignmentJournalFrame(frame) || !seen {
            return Err(mismatch());
        }
        let PalwDeltaEntryV2::KernelRouteRow { key, old: Some(old), new: Some(new), .. } = funding else { return Err(mismatch()) };
        let NativeRowBody::AssignmentFunding(before) = native(key, old)? else { return Err(mismatch()) };
        let NativeRowBody::AssignmentFunding(after) = native(key, new)? else { return Err(mismatch()) };
        let input = populated.first().ok_or_else(mismatch)?;
        let payer = before.authorization.refund_payload;
        if input.is_coinbase
            || input.amount != before.remaining().map_err(|_| mismatch())?
            || p2pkh_mldsa87_payload(&input.script_public_key).is_none_or(|p| p.as_bytes() != payer.0)
            || tx.inputs.first().ok_or_else(mismatch)?.previous_outpoint
                != native_assignment_outpoint_v2(before.current_outpoint.ok_or_else(mismatch)?)
        {
            return Err(mismatch());
        }
        let PalwDeltaEntryV2::KernelRouteRow { key, old: Some(bytes), .. } = assignment else { return Err(mismatch()) };
        let NativeRowBody::Assignment(a) = native(key, bytes)? else { return Err(mismatch()) };
        let case = match a.status {
            misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2::Consumed { case, .. } => Some(case),
            _ => None,
        };
        let mut returned = 0u64;
        let mut index = 0usize;
        for pair in pairs.chunks_exact(2) {
            let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(bytes), .. } = &pair[1] else { return Err(mismatch()) };
            let NativeRowBody::AssignmentSettlement(row) = native(key, bytes)? else { return Err(mismatch()) };
            use AssignmentSettlementLegV2 as Leg;
            if matches!(row.leg, Leg::WorkerPayment | Leg::Refund) {
                // Both tranches of a failed r1 payment must reference the
                // same single accepted Finish, Cancel or Expire.
                let body = (2u16, 1u16, 12u8, self.assignment, case, std::slice::from_ref(&row.receipt));
                if !crate::palw_positive_funding_relay_v2::canonical_equal(&body, tx.payload.get(3..).ok_or_else(mismatch)?) {
                    return Err(mismatch());
                }
            }
            if row.leg == Leg::WorkerPayment {
                let recipient = crate::palw_state_v2::positive_assignment_certification::worker_recipient_at_result_v2(
                    result_prefix.ok_or_else(mismatch)?,
                    a.bundle.terms.worker,
                    &a.worker_key,
                )?;
                if case.is_none() || recipient != row.recipient {
                    return Err(mismatch());
                }
            }
            match row.leg {
                Leg::WorkerPayment | Leg::ServiceFee => {
                    output(tx, index, row.recipient, row.amount)?;
                    index = index.checked_add(1).ok_or_else(mismatch)?;
                }
                Leg::Refund | Leg::CapitalReturn => plus(&mut returned, row.amount)?,
                Leg::Burn => {}
            }
        }
        if returned > 0 {
            output(tx, index, payer, returned)?;
            index = index.checked_add(1).ok_or_else(mismatch)?;
        }
        if let Some(continuation) = after.current_outpoint {
            if continuation.transaction != self.origin.carrier_transaction || usize::try_from(continuation.index).ok() != Some(index) {
                return Err(mismatch());
            }
            output(tx, index, payer, after.remaining().map_err(|_| mismatch())?)?;
            index = index.checked_add(1).ok_or_else(mismatch)?;
        }
        let external = populated.iter().skip(1).try_fold(0u64, |sum, input| sum.checked_add(input.amount)).ok_or_else(mismatch)?;
        let change = tx.outputs.iter().skip(index).try_fold(0u64, |sum, out| sum.checked_add(out.value)).ok_or_else(mismatch)?;
        if change > external {
            return Err(mismatch());
        }
        Ok(())
    }
}
