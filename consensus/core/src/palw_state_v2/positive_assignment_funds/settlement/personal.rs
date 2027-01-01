//! Forward images of an already selected J service payment. This is
//! neither an op13 admission nor authority to spend an r1 relay.
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    AssignmentLegDebitV2, assignment_relay_rotation_reservation_v2, assignment_tx_precedes_v2, debit_assignment_leg_v2,
    relay_registered_before_funding_v2, service_belongs_to_interval_v2,
};
use misaka_palw_positive_contract::{
    assignment::{
        funding_relay::RelayFundingPurposeV2::ProverJoin,
        funding_relay_rows::{FundingRelayBindingV2, FundingRelayCustodyRowV2},
        rows::AssignmentProverFundingRow,
    },
    identity::principal,
};

/// Reopen the populated J input, every paid output, the exact op12 list
/// and the single locked remainder. Neither the active prover nor today's
/// UTXO set determines a historical beneficiary or the original fee.
pub(in super::super) fn debit(
    f: &AssignmentProverFundingRow,
    event: AcceptedMaterial,
    group: &[AssignmentSettlementRow],
    case: Option<misaka_palw_positive_contract::identity::CaseId>,
    tx: &Transaction,
    entries: &[crate::tx::UtxoEntry],
    fee: u64,
) -> Option<(NativeOutpoint, u64)> {
    use crate::palw_native_settlement_v1::conditional;
    let current = f.current_outpoint?;
    let at = event.origin;
    let owner = kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes();
    let created = f.last_settlement.map_or(f.funding_origin, |m| m.origin);
    if !assignment_tx_precedes_v2(created, at)
        || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.id().as_bytes() != at.carrier_transaction.0
        || !tx.id_is_current()
        || group.is_empty()
        || group.len() > 2
        || !conditional::locked_input(tx, entries, native_assignment_outpoint_v2(current), created, f.remaining().ok()?, &owner)
    {
        return None;
    }
    let mut spend = conditional::Spend::new(tx);
    for row in group {
        if row.assignment != f.assignment
            || row.origin != at
            || row.once.origin != at
            || row.amount == 0
            || row.debit != current
            || row.leg != AssignmentSettlementLegV2::ServiceFee
            || row.funding != AssignmentSettlementFundingV2::Prover(f.consent.prover)
        {
            return None;
        }
        spend.pay(&row.recipient.0, row.amount).ok()?;
    }
    receipts::ordered(tx.payload.strip_prefix(&[1, 0, 176])?, f.assignment, case, group.iter().map(|row| Ok((row.leg, row.receipt))))
        .ok()?;
    if spend.paid() > f.earned_service_due {
        return None;
    }
    let paid = f.fee.paid.checked_add(spend.paid())?;
    let tail = spend.finish(entries.iter().map(|e| e.amount), &owner, 0, 0).ok()?;
    if tail.gross_fee != fee || tail.continued != f.initial_locked.checked_sub(paid)? {
        return None;
    }
    Some((NativeOutpoint { transaction: at.carrier_transaction, index: tail.continuation? }, paid))
}

/// The terminal service history and the accepted delta use the same
/// debit. No other leg, accrued service, lease or identity may change.
pub(in super::super) fn reconcile(
    mut before: AssignmentProverFundingRow,
    after: &AssignmentProverFundingRow,
    amount: u64,
    next: NativeOutpoint,
    event: AcceptedMaterial,
) -> Option<()> {
    if amount == 0
        || !super::super::successor::service_lock(&before)
        || next.transaction != event.origin.carrier_transaction
        || !matches!(next.index, 1 | 2)
        || (next.index == 2 && before.fee.paid != 0)
        || (before.last_settlement.is_some() && before.current_outpoint?.index != 1)
    {
        return None;
    }
    before.earned_service_due = before.earned_service_due.checked_sub(amount)?;
    before.fee =
        debit_assignment_leg_v2(before.fee, AssignmentLegDebitV2 { paid: amount, ..Default::default() }, before.earned_service_due)
            .ok()?;
    before.current_outpoint = Some(next);
    before.last_settlement = Some(event);
    (&before == after).then_some(())
}

pub(in super::super) fn bind(
    pending: &mut FundingRelayCustodyRowV2,
    old: &AssignmentProverFundingRow,
    next: NativeOutpoint,
    at: AcceptedOrigin,
) -> Option<()> {
    let previous = old.current_outpoint?;
    if pending.binding.is_some()
        || pending.purpose != ProverJoin
        || pending.funding_outpoint != next
        || !relay_registered_before_funding_v2(pending.material.origin, at)
    {
        return None;
    }
    pending.binding = Some(FundingRelayBindingV2 {
        origin: at,
        original_funding: old.original_outpoint,
        predecessor: Some(previous),
        original_contract: old.consent.id(),
        reservation: assignment_relay_rotation_reservation_v2(at, old.reservation, pending.reservation),
    });
    Some(())
}

// Validate the complete interval before accepting even a retained prefix.
// Authentication of the pending R2 and its predecessor is repeated at
// the custody CAS. The service owner still has to reopen each original.
#[inline(never)]
pub(super) fn payment(
    entries: &[PalwDeltaEntryV2],
    before: AssignmentProverFundingRow,
    after: &AssignmentProverFundingRow,
    change: Option<&PalwDeltaEntryV2>,
) -> Result<AcceptedOrigin, PalwStateV2Error> {
    let event = after.last_settlement.ok_or_else(mismatch)?;
    let at = event.origin;
    let (mut a, key, raw) = assignment_change(change)?;
    let previous = a.last_event;
    let created = before.last_settlement.map_or(before.funding_origin, |s| s.origin);
    if a.id() != before.assignment
        || !assignment_tx_precedes_v2(previous, at)
        || !assignment_tx_precedes_v2(created, at)
        || !matches!(entries.len(), 3 | 5)
    {
        return Err(mismatch());
    }
    let owner = principal(&a.worker_key);
    let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&a.worker_key).as_bytes());
    let mut amount = 0;
    let mut last = None;
    let pairs = entries.chunks_exact(2);
    let next = NativeOutpoint { transaction: at.carrier_transaction, index: u32::try_from(pairs.len()).map_err(|_| mismatch())? };
    let [PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key: relay, old: Some(old), new: Some(new) }] = pairs.remainder()
    else {
        return Err(mismatch());
    };
    let NativeRowBody::FundingRelayCustody(mut pending) = native(relay, old)? else { return Err(mismatch()) };
    bind(&mut pending, &before, next, at).ok_or_else(mismatch)?;
    if native(relay, new)? != NativeRowBody::FundingRelayCustody(pending) {
        return Err(mismatch());
    }
    for pair in pairs {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(bytes) } = &pair[1] else {
            return Err(mismatch());
        };
        let NativeRowBody::AssignmentSettlement(row) = native(key, bytes)? else { return Err(mismatch()) };
        if row.assignment != before.assignment
            || row.origin != at
            || row.once.origin != at
            || row.funding != AssignmentSettlementFundingV2::Prover(before.consent.prover)
            || Some(row.debit) != before.current_outpoint
            || row.leg != AssignmentSettlementLegV2::ServiceFee
            || row.party != owner
            || row.recipient != recipient
            || row.amount == 0
            || !service_belongs_to_interval_v2(before.funding_origin, row.receipt.origin, at)
            || last.as_ref().is_some_and(|prior: &AssignmentSettlementRow| {
                !crate::palw_positive_assignment_funds_v2::assignment_payment_follows_v2(prior, &row)
                    || (prior.receipt.origin == before.funding_origin) == (row.receipt.origin == before.funding_origin)
            })
            || marker(pair.first(), &row)?.obligation
                != PalwSettlementObligationV1::assignment_service_v2(row.assignment, row.receipt.digest, row.party)
        {
            return Err(mismatch());
        }
        plus(&mut amount, row.amount)?;
        last = Some(row);
    }
    reconcile(before, after, amount, next, event).ok_or_else(mismatch)?;
    a.last_event = at;
    if native(key, raw)? != NativeRowBody::Assignment(a) {
        return Err(mismatch());
    }
    Ok(previous)
}

// At the frame CAS the funding and R2 writes are already present in
// either direction. One or two service outputs precede the continuation.
// Never scan the set of provers or infer the payer from the active seat.
pub(super) fn at_frame(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    assignment: AssignmentId,
    event: AcceptedMaterial,
) -> Result<(), PalwStateV2Error> {
    let get = |k: NativeRowKey| {
        let addr = (KERNEL_AUX_TABLE, k.encode());
        aux.get(&addr).map(|v| native(&addr.1, v)).transpose()
    };
    let mut found = false;
    for index in 1..=2 {
        let funding = NativeOutpoint { transaction: event.origin.carrier_transaction, index };
        let Some(NativeRowBody::FundingRelayCustody(c)) = get(NativeRowKey::FundingRelayCustody { funding, purpose: ProverJoin })?
        else {
            continue;
        };
        if c.binding.is_none() {
            continue;
        }
        let Some(NativeRowBody::FundingRelayAuthorization(r)) =
            get(NativeRowKey::FundingRelayAuthorization { funding, purpose: ProverJoin })?
        else {
            return Err(mismatch());
        };
        let Some(NativeRowBody::AssignmentProverFunding(f)) =
            get(NativeRowKey::AssignmentProverFunding { assignment, prover: r.terms.payer_bond })?
        else {
            return Err(mismatch());
        };
        let Some(NativeRowBody::Assignment(a)) = get(NativeRowKey::Assignment(assignment))? else { return Err(mismatch()) };
        if found || f.last_settlement != Some(event) || f.current_outpoint != Some(funding) || a.last_event != event.origin {
            return Err(mismatch());
        }
        super::super::successor::check_bound_join_relay_v2(&a, &f, &r, &c, None).map_err(|_| mismatch())?;
        found = true;
    }
    found.then_some(()).ok_or_else(mismatch)
}
