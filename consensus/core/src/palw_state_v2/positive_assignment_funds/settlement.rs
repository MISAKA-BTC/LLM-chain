//! Check the original forward write order even when undoing a block.
//! This is an accounting check. It cannot establish service eligibility or
//! release a remaining duty on the strength of an empty receipt list.
use super::*;
pub(in crate::palw_state_v2) mod archive;
mod handover;
pub(in crate::palw_state_v2) use handover::check_join_material;
mod open;
use crate::palw_positive_assignment_funds_v2::AssignmentFundingProjectionV2;
pub(super) mod personal;
mod poster;
pub(in crate::palw_state_v2) mod receipts;
#[cfg(test)]
mod replay_tests;
mod rotation;
use misaka_palw_positive_contract::rows::AcceptedOrigin;
pub(in crate::palw_state_v2) use rotation::poster_package;

/// Reopen the current A, C or personal J reservation before consuming the cursor.
/// check_pair binds the pending package, but only the original account
/// and its last selected spend determine the bound reservation.
pub(in crate::palw_state_v2) fn retained_reservation(
    original: AcceptedMaterial,
    last: Option<AcceptedMaterial>,
    custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
) -> bool {
    reservation_at(original, last.map(|m| m.origin), custody)
}

// A rollback package is checked at its own historical debit, which may
// precede the live cursor by more than one payment.
pub(super) fn reservation_at(
    original: AcceptedMaterial,
    last: Option<AcceptedOrigin>,
    custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
) -> bool {
    use crate::palw_positive_assignment_funds_v2::{assignment_relay_rotation_reservation_v2, case_relay_rotation_reservation_v2};
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2 as Purpose;
    let Some(binding) = custody.binding else { return false };
    let Some(spend) = last else {
        return binding.predecessor.is_none() && binding.origin == original.origin && binding.reservation == original;
    };
    if binding.predecessor.is_none() || binding.origin != spend {
        return false;
    }
    let expected = match custody.purpose {
        // A and J are Assignment accounts. For J the original is the
        // personal lease and the pending material commits to ProverJoin.
        Purpose::PosterA | Purpose::ProverJoin => assignment_relay_rotation_reservation_v2(spend, original, custody.reservation),
        Purpose::CaseC => case_relay_rotation_reservation_v2(spend, original, custody.reservation),
    };
    binding.reservation == expected
}

fn mismatch() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("Assignment settlement debit, account, or receipt differs")
}

fn native(key: &[u8], bytes: &[u8]) -> Result<NativeRowBody, PalwStateV2Error> {
    Ok(NativeRowValue::decode(key, bytes).map_err(|_| mismatch())?.body)
}

fn key_kind(key: &[u8]) -> Result<NativeRowKey, PalwStateV2Error> {
    let (_, _, kind): (u16, u16, NativeRowKey) = borsh::from_slice(key).map_err(|_| mismatch())?;
    Ok(kind)
}

/// Compare two positions of the same funding cursor in forward order.
/// This may span several payments. Conservation in each snapshot alone
/// would allow reversing a refund and calling it a payment on the next one.
pub(super) fn advances<const N: usize>(
    before: [misaka_palw_positive_contract::rows::BalanceLeg; N],
    after: [misaka_palw_positive_contract::rows::BalanceLeg; N],
) -> bool {
    let mut consumed = false;
    for (old, new) in before.into_iter().zip(after) {
        if old.validate().is_err()
            || new.validate().is_err()
            || old.initial != new.initial
            || old.paid > new.paid
            || old.refunded > new.refunded
            || old.burned > new.burned
        {
            return false;
        }
        consumed |= old.remaining > new.remaining;
    }
    consumed
}

impl AssignmentFundingProjectionV2 {
    // The writer installs these exact reserves at Open. An untouched coin
    // alone would also admit a reduced liability floor or invented service.
    pub(in crate::palw_state_v2) fn at_open(row: &AssignmentFundingRow) -> bool {
        row.last_settlement.is_none()
            && row.current_outpoint == Some(row.original_outpoint)
            && row.worker_reserve == row.worker.initial
            && row.liability_floor == row.capital.initial
            && row.earned_service_due == 0
    }

    /// Reconcile two decoded observations, possibly separated by other
    /// accounts' payments. This cannot stand in for the intervening receipts,
    /// transaction outputs or proof that either observation was selected.
    pub fn retained_poster_history_v2(old: &AssignmentFundingRow, new: &AssignmentFundingRow) -> bool {
        if old.validate_shape().is_err() || new.validate_shape().is_err() {
            return false;
        }
        if old == new {
            return true;
        }
        old.current_outpoint.is_some()
            && later_payment(old.funding_origin, old.last_settlement, new.last_settlement)
            && poster_progress(old, new)
    }

    /// Compare an r1 pre-debit image (or the selected tip) with the last
    /// actual A write. A personal J never advances the poster's balance.
    /// The selected source has already been checked against the signed Open.
    pub fn matches_poster_history_v2(
        selected: &AssignmentFundingRow,
        row: &AssignmentFundingRow,
        prior: Option<(AcceptedMaterial, Self)>,
    ) -> bool {
        super::super::positive_assignment::inventory::same_poster_source_v2(selected, row)
            && match prior {
                None => Self::at_open(row),
                Some((event, image)) => row.last_settlement == Some(event) && Self::from(row) == image,
            }
    }
}

// A later tip may consume the last coin entirely. Its actual debit
// must still follow the previous payment, not just the original funding.
fn later_payment(funded: AcceptedOrigin, prior: Option<AcceptedMaterial>, next: Option<AcceptedMaterial>) -> bool {
    use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2;
    let Some(later) = next.map(|p| p.origin) else { return false };
    later.event_ordinal == 0
        && assignment_tx_precedes_v2(funded, later)
        && prior.is_none_or(|p| assignment_tx_precedes_v2(p.origin, later))
}

/// Identify the control which created the selected A output. Validate
/// the zero-balance case too, before omitting its successor lookup.
pub(in crate::palw_state_v2) fn poster_relay_cursor(
    a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    current: &AssignmentFundingRow,
    creator: AcceptedOrigin,
) -> Result<Option<NativeOutpoint>, PalwStateV2Error> {
    current.validate_shape().map_err(|_| mismatch())?;
    if !super::super::positive_assignment::matches_poster_open_v2(a, current)
        || creator != current.last_settlement.map_or(a.origin, |s| s.origin)
    {
        return Err(mismatch());
    }
    Ok(current.current_outpoint)
}

pub(in crate::palw_state_v2) fn poster_progress(old: &AssignmentFundingRow, new: &AssignmentFundingRow) -> bool {
    crate::palw_state_v2::positive_assignment::inventory::same_poster_source_v2(old, new)
        && advances([old.worker, old.fee, old.capital, old.surplus], [new.worker, new.fee, new.capital, new.surplus])
        && crate::palw_positive_assignment_funds_v2::poster_reserves_preserved_v2(
            old,
            new.worker,
            new.fee,
            new.capital,
            [new.worker_reserve, new.earned_service_due, new.liability_floor],
        )
}

/// While C still has a continuation, r1 only moves the original response
/// fees. A terminal payment can also return the other legs. Its dedicated
/// owner still has to prove every entitlement and the actual carrier.
pub(in crate::palw_state_v2) fn case_progress(
    old: &misaka_palw_positive_contract::rows::FundingRow,
    new: &misaka_palw_positive_contract::rows::FundingRow,
) -> bool {
    use crate::palw_positive_assignment_funds_v2::case_cursor_value_v2;
    let Some(event) = new.last_settlement else { return false };
    old.current_outpoint.is_some_and(|p| p.transaction != event.origin.carrier_transaction)
        && old.original_outpoint == new.original_outpoint
        && old.initial_locked == new.initial_locked
        && old.consent == new.consent
        && old.basis == new.basis
        && old.funding_origin == new.funding_origin
        && old.payer_key == new.payer_key
        && old.payer_signature == new.payer_signature
        && old.liability == new.liability
        && advances([old.fee, old.capital, old.surplus], [new.fee, new.capital, new.surplus])
        && crate::palw_state_v2::positive_assignment_case::source::source_material(event.origin).ok() == Some(event)
        && case_cursor_value_v2(new).is_ok_and(|n| (n != 0) == new.current_outpoint.is_some())
        && new.current_outpoint.is_none_or(|out| {
            out.transaction == event.origin.carrier_transaction
                && out.index != 0
                && old.fee.burned == new.fee.burned
                && old.fee.refunded == new.fee.refunded
                && old.capital == new.capital
                && old.surplus == new.surplus
        })
}

/// At both attach and detach the adjacent earlier row is still retained.
/// Use numeric keys rather than the lexicographic order of LE ordinals.
/// The caller checks the presence/absence of the exact touched row by CAS.
pub(super) fn check_payment_tail(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    row: &AssignmentSettlementRow,
) -> Result<(), PalwStateV2Error> {
    let key = |ordinal| {
        (
            KERNEL_AUX_TABLE,
            NativeRowKey::AssignmentSettlement { assignment: row.assignment, leg: row.leg, party: row.party, ordinal }.encode(),
        )
    };
    if aux.contains_key(&key(row.ordinal.checked_add(1).ok_or_else(mismatch)?)) {
        return Err(mismatch());
    }
    if let Some(n) = row.ordinal.checked_sub(1) {
        let k = key(n);
        let NativeRowBody::AssignmentSettlement(prev) = native(&k.1, aux.get(&k).ok_or_else(mismatch)?)? else {
            return Err(mismatch());
        };
        if !crate::palw_positive_assignment_funds_v2::assignment_payment_follows_v2(&prev, row) {
            return Err(mismatch());
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_replay_tail(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    table: u8,
    key: &[u8],
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> Result<(), PalwStateV2Error> {
    if table != KERNEL_AUX_TABLE {
        return Ok(());
    }
    match (key_kind(key)?, old) {
        // The original opening is immutable; an undo still presents the
        // forward (None, Some) pair. Leave independent pruning to its owner.
        (NativeRowKey::Witness(_), Some(_)) if new.is_some() => return Err(mismatch()),
        (NativeRowKey::Witness(_), None) => {
            let NativeRowBody::Witness(row) = native(key, new.ok_or_else(mismatch)?)? else { return Err(mismatch()) };
            return crate::palw_positive_rows_v2::restore::check_replayed_witness_v2(aux, &row).map_err(|_| mismatch());
        }
        (NativeRowKey::AssignmentRole { .. }, None) => {
            return handover::check_role(aux, key, new.ok_or_else(mismatch)?);
        }
        (NativeRowKey::FundingRelayCustody { .. }, _) => {
            return crate::palw_positive_rows_v2::restore::check_replayed_custody_v2(aux, key, old, new.ok_or_else(mismatch)?, None)
                .map_err(|_| {
                    PalwStateV2Error::DeltaMismatch("funding relay registration or binding disagrees with selected custody")
                });
        }
        (NativeRowKey::Funding(_), None) => {
            let NativeRowBody::Funding(funds) = native(key, new.ok_or_else(mismatch)?)? else { return Err(mismatch()) };
            return crate::palw_positive_rows_v2::restore::check_replayed_case_funding_v2(aux, &funds).map_err(|_| mismatch());
        }
        (NativeRowKey::Funding(_), Some(before)) => {
            return crate::palw_state_v2::positive_assignment_case::source::payments::cursor::replay(aux, key, before, new);
        }
        (NativeRowKey::AssignmentFunding(id), Some(before)) => return rotation::replay(aux, id, key, before, new),
        (NativeRowKey::AssignmentJournalFrame { .. }, None) => {
            let NativeRowBody::AssignmentJournalFrame(frame) = native(key, new.ok_or_else(mismatch)?)? else {
                return Err(mismatch());
            };
            return check_selected_frame(aux, &frame);
        }
        (NativeRowKey::AssignmentSettlement { .. }, _) => {}
        _ => return Ok(()),
    }
    let (None, Some(bytes)) = (old, new) else { return Err(mismatch()) };
    let NativeRowBody::AssignmentSettlement(row) = native(key, bytes)? else { return Err(mismatch()) };
    // This pair has the same order for apply and undo. The marker was
    // already installed on apply and is still installed on undo.
    if row.funding == AssignmentSettlementFundingV2::Poster || row.leg == AssignmentSettlementLegV2::ServiceFee {
        let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec());
        marker_data(&key.1, aux.get(&key).ok_or_else(mismatch)?, &row)?;
    }
    if matches!(row.funding, AssignmentSettlementFundingV2::Prover(_)) && row.leg == AssignmentSettlementLegV2::ServiceFee {
        crate::palw_positive_rows_v2::restore::check_replayed_join_service_v2(aux, &row).map_err(|_| mismatch())?;
    }
    check_selected_payment_tail(aux, &row)?;
    if row.funding == AssignmentSettlementFundingV2::Poster && row.leg == AssignmentSettlementLegV2::ServiceFee {
        poster::check_prefix(aux, &row, None)?;
    }
    Ok(())
}

// At the r1 Settlement frame, the writer has already moved the funding
// cursor and has not yet moved the journal head. On reverse replay it has
// just restored that head. Check the actual adjacent frame in both states:
// comparing two heads in the supplied delta cannot establish its presence.
#[inline(never)]
pub(super) fn check_selected_frame(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    frame: &misaka_palw_positive_contract::assignment::rows::AssignmentJournalFrameRow,
) -> Result<(), PalwStateV2Error> {
    use AssignmentJournalEventKindV2 as Kind;
    match frame.header.kind {
        Kind::Cancel | Kind::Expire => {
            if aux.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(frame.header.assignment).encode())) {
                return Err(mismatch());
            }
            return check_preceding_frame(aux, frame);
        }
        Kind::BindResult => {
            handover::check_case_source(aux, frame)?;
            return check_preceding_frame(aux, frame);
        }
        Kind::JoinProver | Kind::MetadataReceipt => return check_preceding_frame(aux, frame),
        Kind::Settlement => {}
        _ => return Ok(()),
    }
    let key = (KERNEL_AUX_TABLE, NativeRowKey::AssignmentFunding(frame.header.assignment).encode());
    let NativeRowBody::AssignmentFunding(funds) = native(&key.1, aux.get(&key).ok_or_else(mismatch)?)? else {
        return Err(mismatch());
    };
    if funds.last_settlement != Some(frame.payload) {
        personal::at_frame(aux, frame.header.assignment, frame.payload)?;
    }
    check_preceding_frame(aux, frame)
}

// The archive's pre-event prefix has not posted the debit yet. It must
// nevertheless contain exactly the predecessor required by the writer.
fn check_preceding_frame(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    frame: &misaka_palw_positive_contract::assignment::rows::AssignmentJournalFrameRow,
) -> Result<(), PalwStateV2Error> {
    let read = |key: NativeRowKey| {
        let key = (KERNEL_AUX_TABLE, key.encode());
        native(&key.1, aux.get(&key).ok_or_else(mismatch)?)
    };
    let id = frame.header.assignment;
    let NativeRowBody::AssignmentJournalHead(head) = read(NativeRowKey::AssignmentJournalHead(id))? else {
        return Err(mismatch());
    };
    let ordinal = head.next_ordinal.checked_sub(1).ok_or_else(mismatch)?;
    let NativeRowBody::AssignmentJournalFrame(previous) = read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })?
    else {
        return Err(mismatch());
    };
    if head.last_frame != previous.header.id() || head.origin != previous.header.origin {
        return Err(mismatch());
    }
    frame.append_to(Some(&head), head.retention_until_daa).map_err(|_| mismatch())?;
    Ok(())
}

// The writer appends payment rows before advancing the account, Assignment
// and journal. Reverse replay removes those three changes first. Both walks
// therefore see the same pre-payment header here, even for a same-block close.
#[inline(never)]
pub(super) fn check_selected_payment_tail(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    row: &AssignmentSettlementRow,
) -> Result<(), PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
    check_payment_tail(aux, row)?;
    if row.leg == AssignmentSettlementLegV2::ServiceFee && row.funding == AssignmentSettlementFundingV2::Poster {
        return crate::palw_positive_rows_v2::restore::check_replayed_poster_service_v2(aux, row).map_err(|_| mismatch());
    }
    if !matches!(row.leg, AssignmentSettlementLegV2::WorkerPayment | AssignmentSettlementLegV2::Refund) {
        return Ok(());
    }
    if row.funding != AssignmentSettlementFundingV2::Poster {
        return if row.leg == AssignmentSettlementLegV2::WorkerPayment { Err(mismatch()) } else { Ok(()) };
    }
    let read = |key: NativeRowKey| {
        let k = (KERNEL_AUX_TABLE, key.encode());
        native(&k.1, aux.get(&k).ok_or_else(mismatch)?)
    };
    let id = row.assignment;
    let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(id))? else { return Err(mismatch()) };
    let NativeRowBody::AssignmentFunding(f) = read(NativeRowKey::AssignmentFunding(id))? else { return Err(mismatch()) };
    if Some(row.debit) != f.current_outpoint
        || f.assignment != id
        || !crate::palw_positive_assignment_funds_v2::WorkerFundingStageV2::Pending.matches(&f)
    {
        return Err(mismatch());
    }
    if let AssignmentStatusV2::Consumed { case, result } = a.status {
        use crate::palw_positive_certification_v2::{
            POSITIVE_CERTIFICATION_TABLE_V2, check_worker_debit_decision_v2, positive_certification_key_v2,
        };
        use misaka_palw_positive_contract::{identity::principal, native::certification_subject};
        let NativeRowBody::AssignmentUse(u) = read(NativeRowKey::AssignmentUse(id))? else { return Err(mismatch()) };
        let NativeRowBody::Result(r) = read(NativeRowKey::Result(result))? else { return Err(mismatch()) };
        let NativeRowBody::Case(c) = read(NativeRowKey::Case(case))? else { return Err(mismatch()) };
        let subject = certification_subject(&r.result);
        let key = (POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2(subject));
        let raw = aux.get(&key).ok_or_else(mismatch)?;
        let p = crate::palw_state_v2::positive_assignment_certification::settlement_decision_v2(subject, raw, row.origin).map_err(
            |error| match error {
                PalwStateV2Error::NativeResource(_) => error,
                _ => mismatch(),
            },
        )?;
        let success = row.leg == AssignmentSettlementLegV2::WorkerPayment;
        if (u.case, u.result, u.assignment, u.origin) != (case, result, id, r.origin)
            || r.role_assignment != (AcceptedMaterial { origin: a.origin, digest: id.0 })
            || r.miner_key != a.worker_key
            || r.dependencies != a.dependencies
            || p.header.assignment != id
            || p.header.worker != a.bundle.terms.worker
            || p.header.worker_gain != a.bundle.terms.worker_reward
            || (success
                && (row.party != principal(&a.worker_key)
                    || row.amount != f.worker.remaining
                    || row.amount != a.bundle.terms.worker_reward
                    || row.ordinal != 0))
            || (!success && (row.party != f.authorization.payer || row.recipient != f.authorization.refund_payload))
        {
            return Err(mismatch());
        }
        // r1 returns both the failed worker leg and the optional surplus
        // against the same accepted Finish. Neither a later decision nor
        // an unused Cancel/Expire is evidence for these debits.
        return check_worker_debit_decision_v2(&p, &r, &c, row.receipt, row.origin, success).map_err(|_| mismatch());
    }
    if !AssignmentFundingProjectionV2::at_open(&f) || !crate::palw_positive_assignment_funds_v2::unused_tranche_matches_v2(&f, row) {
        return Err(mismatch());
    }
    check_unused_tail(aux, row, a.status, a.bundle.terms.result_before_daa, a.last_event)
}

fn check_unused_tail(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    row: &AssignmentSettlementRow,
    status: misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2,
    before: u64,
    last_event: AcceptedOrigin,
) -> Result<(), PalwStateV2Error> {
    let read = |key: NativeRowKey| {
        let k = (KERNEL_AUX_TABLE, key.encode());
        native(&k.1, aux.get(&k).ok_or_else(mismatch)?)
    };
    let id = row.assignment;
    let NativeRowBody::AssignmentJournalHead(head) = read(NativeRowKey::AssignmentJournalHead(id))? else { return Err(mismatch()) };
    let ordinal = head.next_ordinal.checked_sub(1).ok_or_else(mismatch)?;
    let NativeRowBody::AssignmentJournalFrame(close) = read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })? else {
        return Err(mismatch());
    };
    if head.last_frame != close.header.id()
        || head.origin != last_event
        || head.origin != close.header.origin
        || head.retention_until_daa == u64::MAX
        || row.origin.accepted_daa >= head.retention_until_daa
        || aux.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(id).encode()))
        || !crate::palw_positive_assignment_funds_v2::unused_return_matches_v2(status, before, &close, row)
    {
        return Err(mismatch());
    }
    Ok(())
}

/// Each UTXO output has already been checked by the transaction verifier.
/// Match that independently derived list by position, including actual
/// destination and material, before admitting the native writer's rows.
pub(in crate::palw_state_v2) fn check_plan(
    entries: &[PalwDeltaEntryV2],
    plan: &AssignmentSpendPlanV2,
    expected: &AssignmentFundingRow,
    origin: AcceptedOrigin,
) -> Result<(), PalwStateV2Error> {
    let n = plan.authorization.dues.len().checked_mul(2).ok_or_else(mismatch)?;
    let pairs = entries.get(..n).ok_or_else(mismatch)?;
    // One funding CAS, Assignment, frame and head. Only a bound R2 may
    // stand between the final paid pair and these four writes.
    let tail = entries.get(n..).ok_or_else(mismatch)?;
    if n == 0 || !matches!(tail.len(), 4 | 5) {
        return Err(mismatch());
    }
    let [rotation @ .., funding, assignment, _, _] = tail else { return Err(mismatch()) };
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(old), new: Some(new) } = funding else {
        return Err(mismatch());
    };
    if !poster_progress(&plan.old, expected)
        || !matches!(native(key, old)?, NativeRowBody::AssignmentFunding(row) if row == plan.old)
        || !matches!(native(key, new)?, NativeRowBody::AssignmentFunding(row) if &row == expected)
    {
        return Err(mismatch());
    }
    assignment_advance(Some(assignment), rotation.first(), &plan.old, expected, origin)?;
    for (pair, due) in pairs.chunks_exact(2).zip(&plan.authorization.dues) {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new } = &pair[1] else {
            return Err(mismatch());
        };
        let NativeRowBody::AssignmentSettlement(row) = native(key, new.as_deref().ok_or_else(mismatch)?)? else {
            return Err(mismatch());
        };
        let paid = marker(pair.first(), &row)?;
        if old.is_some()
            || row.assignment != plan.old.assignment
            || row.funding != AssignmentSettlementFundingV2::Poster
            || row.origin != origin
            || Some(row.debit) != plan.old.current_outpoint
            || row.leg != due.kind
            || row.amount != due.amount
            || row.party != due.party
            || row.recipient != due.recipient
            || row.receipt != due.receipt
            || paid.obligation != due.obligation(&plan.old)?
        {
            return Err(mismatch());
        }
    }
    Ok(())
}

fn marker(previous: Option<&PalwDeltaEntryV2>, row: &AssignmentSettlementRow) -> Result<PalwSettlementOnceRowV1, PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: PALW_SETTLEMENT_ONCE_TABLE_V1, key, old: None, new: Some(bytes) }) = previous
    else {
        return Err(mismatch());
    };
    marker_data(key, bytes, row)
}

fn marker_data(key: &[u8], bytes: &[u8], row: &AssignmentSettlementRow) -> Result<PalwSettlementOnceRowV1, PalwStateV2Error> {
    let m = checked_assignment_marker(key, bytes, row.debit, row.origin.accepted_daa).ok_or_else(mismatch)?;
    if key != row.once.digest.0.as_slice() || m.amount != row.amount {
        return Err(mismatch());
    }
    Ok(m)
}

#[derive(Default)]
pub(super) struct Paid {
    paid: [u64; 4],
    refunds: [u64; 4],
    burned: u64,
    paid_outputs: u32,
    fixed_units: [bool; 2],
}

fn plus(total: &mut u64, amount: u64) -> Result<(), PalwStateV2Error> {
    *total = total.checked_add(amount).ok_or_else(mismatch)?;
    Ok(())
}

impl Paid {
    pub(super) fn record(
        &mut self,
        old: &AssignmentFundingRow,
        row: AssignmentSettlementRow,
        m: PalwSettlementOnceRowV1,
    ) -> Result<(), PalwStateV2Error> {
        use AssignmentSettlementLegV2 as Leg;
        let source_leg = match row.leg {
            Leg::WorkerPayment => 0,
            Leg::ServiceFee => {
                // The once key binds the receipt digest, not its ordered origin.
                // Reopen the original funding interval on both delta walks.
                if !crate::palw_positive_assignment_funds_v2::record_fixed_service_v2(
                    &mut self.fixed_units,
                    old.original_outpoint,
                    row.receipt.origin.carrier_transaction,
                ) || !crate::palw_positive_assignment_funds_v2::service_belongs_to_interval_v2(
                    old.funding_origin,
                    row.receipt.origin,
                    row.origin,
                ) {
                    return Err(mismatch());
                }
                1
            }
            Leg::Burn => {
                // The burn subject commits to its receipt; the actual source
                // split comes from the four before/after account balances.
                plus(&mut self.burned, row.amount)?;
                0
            }
            Leg::Refund | Leg::CapitalReturn => {
                if row.party != old.authorization.payer || row.recipient != old.authorization.refund_payload {
                    return Err(mismatch());
                }
                let leg = PalwSettlementObligationV1::assignment_return_source_v2(
                    old.assignment,
                    old.original_outpoint,
                    row.party,
                    row.leg,
                    [old.worker, old.fee, old.capital, old.surplus].map(|l| l.refunded),
                    row.once.digest,
                )
                .ok_or_else(mismatch)?;
                if self.refunds[leg as usize] != 0 {
                    return Err(mismatch());
                }
                self.refunds[leg as usize] = row.amount;
                leg
            }
        };
        let due = AssignmentAuthorizedDueV2 {
            source_leg,
            kind: row.leg,
            party: row.party,
            recipient: row.recipient,
            amount: row.amount,
            receipt: row.receipt,
        };
        due.debit().map_err(|_| mismatch())?;
        if m.obligation != due.obligation(old)? || due.receipt.origin.accepted_daa > row.origin.accepted_daa {
            return Err(mismatch());
        }
        if matches!(row.leg, Leg::WorkerPayment | Leg::ServiceFee) {
            self.paid_outputs = self.paid_outputs.checked_add(1).ok_or_else(mismatch)?;
            plus(&mut self.paid[source_leg as usize], row.amount)?;
        }
        Ok(())
    }

    pub(super) fn reconcile(self, old: &AssignmentFundingRow, new: &AssignmentFundingRow) -> Result<(), PalwStateV2Error> {
        let mut burned = 0;
        for (i, (before, after)) in [old.worker, old.fee, old.capital, old.surplus]
            .into_iter()
            .zip([new.worker, new.fee, new.capital, new.surplus])
            .enumerate()
        {
            if before.initial != after.initial
                || after.paid.checked_sub(before.paid) != Some(self.paid[i])
                || after.refunded.checked_sub(before.refunded) != Some(self.refunds[i])
            {
                return Err(mismatch());
            }
            plus(&mut burned, after.burned.checked_sub(before.burned).ok_or_else(mismatch)?)?;
        }
        // Every direct payment has one output. All refund legs share
        // one output before the continuation, then foreign change follows.
        let index = self.paid_outputs.checked_add(u32::from(self.refunds.iter().any(|n| *n != 0))).ok_or_else(mismatch)?;
        if !crate::palw_positive_assignment_funds_v2::r1_service_reserve_v2(old, new.fee.paid, new.earned_service_due)
            || new.current_outpoint.is_some_and(|p| p.index != index)
            || burned != self.burned
            || !poster_progress(old, new)
        {
            return Err(mismatch());
        }
        Ok(())
    }
}

fn assignment_change(
    entry: Option<&PalwDeltaEntryV2>,
) -> Result<(misaka_palw_positive_contract::assignment::rows::AssignmentRow, &[u8], &[u8]), PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(old), new: Some(new) }) = entry else {
        return Err(mismatch());
    };
    let NativeRowBody::Assignment(expected) = native(key, old)? else { return Err(mismatch()) };
    Ok((expected, key, new))
}

// Check one nonempty r1 op12 in isolation. The fee and capital are
// separate from the worker decision. A later service or a terminal Full
// has its own originals and cannot be folded into this checkpoint.
fn check_worker_reserves(
    status: misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2,
    before: &AssignmentFundingRow,
    after: &AssignmentFundingRow,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::{WorkerFundingStageV2, r1_worker_reserves_v2, unused_return_complete_v2};
    use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2 as Status;
    let success = after.worker.paid != before.worker.paid;
    let returned = before.worker.refunded != after.worker.refunded || before.surplus.refunded != after.surplus.refunded;
    match status {
        Status::Cancelled | Status::ExpiredUnconsumed => {
            if !AssignmentFundingProjectionV2::at_open(before) || !unused_return_complete_v2(after) {
                return Err(mismatch());
            }
        }
        _ if !success && !returned => return Ok(()),
        Status::Consumed { .. } => {}
        Status::Open => return Err(mismatch()),
    }
    let stage = if success { WorkerFundingStageV2::Paid } else { WorkerFundingStageV2::Returned };
    if success == returned
        || !WorkerFundingStageV2::Pending.matches(before)
        || !stage.matches(after)
        || before.fee != after.fee
        || before.capital != after.capital
        || before.worker.initial != after.worker.initial
        || before.surplus.initial != after.surplus.initial
        || [after.worker_reserve, after.earned_service_due, after.liability_floor, 0] != r1_worker_reserves_v2(before, success)
    {
        return Err(mismatch());
    }
    Ok(())
}

/// Funding, Assignment, frame and head form a single contiguous write.
/// A payment can only advance last_event on the retained Assignment.
#[inline(never)]
fn assignment_advance(
    entry: Option<&PalwDeltaEntryV2>,
    rotation: Option<&PalwDeltaEntryV2>,
    funding: &AssignmentFundingRow,
    after: &AssignmentFundingRow,
    event: AcceptedOrigin,
) -> Result<AcceptedOrigin, PalwStateV2Error> {
    let (mut expected, key, new) = assignment_change(entry)?;
    let previous = expected.last_event;
    if expected.id() != funding.assignment
        || expected.bundle.funding != funding.authorization
        || expected.bundle.terms.worker_reward != funding.worker.initial
        || expected.origin != funding.funding_origin
        || expected.reservation != funding.reservation
        || expected.liability != funding.liability
        || !crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2(previous, event)
    {
        return Err(mismatch());
    }
    check_worker_reserves(expected.status, funding, after)?;
    if let Some(entry) = rotation {
        rotation::transition(entry, &expected, funding, after)?;
    }
    expected.last_event = event;
    if native(key, new)? != NativeRowBody::Assignment(expected) {
        return Err(mismatch());
    }
    Ok(previous)
}

// The reverse check matters on detach too. Dropping the entire payment
// group except its marker must not consume an otherwise unpaid claim.
// CaseC uses the same service leg but replaces a first-response receipt.
fn marker_owner(
    key: &[u8],
    old: Option<&[u8]>,
    new: Option<&[u8]>,
    following: Option<&PalwDeltaEntryV2>,
) -> Result<(), PalwStateV2Error> {
    if let Some(bytes) = old {
        let prior: PalwSettlementOnceRowV1 = borsh::from_slice(bytes).map_err(|_| mismatch())?;
        if prior.consumer == PalwSettlementConsumerV1::AssignmentNativeUtxo {
            return Err(mismatch());
        }
    }
    let Some(bytes) = new else { return Ok(()) };
    let marker: PalwSettlementOnceRowV1 = borsh::from_slice(bytes).map_err(|_| mismatch())?;
    marker.validate_v1(key).map_err(|_| mismatch())?;
    if marker.consumer != PalwSettlementConsumerV1::AssignmentNativeUtxo {
        return Ok(());
    }
    if old.is_some() || marker.amount == 0 {
        return Err(mismatch());
    }
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(_) }) = following else {
        return Err(mismatch());
    };
    match key_kind(key)? {
        NativeRowKey::AssignmentSettlement { .. } if old.is_none() => Ok(()),
        NativeRowKey::ServiceReceipt { .. } if old.is_some() && marker.obligation.leg == PalwSettlementLegV1::AssignmentServiceFee => {
            Ok(())
        }
        _ => Err(mismatch()),
    }
}

#[cfg(test)]
pub(in crate::palw_state_v2) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    visit_financial_controls(delta, |_, _| Ok(()))
}

/// Visit each complete handover, close or debit on native execution,
/// persistence, attach and detach. The interval includes the first
/// control write or once marker through the replacement journal head.
/// Scratch space is independent of the number of dues.
pub(in crate::palw_state_v2) fn visit_financial_controls(
    delta: &PalwStateDeltaV2,
    visit: impl FnMut(usize, usize) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    visit_entries(None, delta.point, &delta.entries, visit)
}

/// A retained executed prefix ends *between* native events. An incomplete
/// payment cannot be its last event, even if all the rows so far match the
/// supplied root. The unapplied suffix may contain further payments or
/// unavailable originals. It is deliberately not an input here.
pub(in crate::palw_state_v2) fn check_prefix(
    parent: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    check_selected_entries(parent, point, entries)?;
    crate::palw_state_v2::positive_assignment_case::source::payments::check_prefix(parent, point, entries)
}

// A binding cannot stand alone at the end of an executed prefix. For
// an initial C the actual coin and Case follow the binding, in contrast
// to A where the account is already present at the custody CAS.
#[inline(never)]
fn binding_span(
    point: PalwBlockContextV2,
    key: &[u8],
    new: &[u8],
    prefix: &[PalwDeltaEntryV2],
    suffix: &[PalwDeltaEntryV2],
    assignment_payment: bool,
) -> Result<(), PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::{CaseC, PosterA, ProverJoin};
    let NativeRowBody::FundingRelayCustody(c) = native(key, new)? else { return Err(mismatch()) };
    let b = c.binding.ok_or_else(mismatch)?;
    if b.origin.accepting_block.0 != point.block.as_bytes()
        || b.origin.accepted_daa != point.daa_score
        || b.origin.accepted_blue_score != point.blue_score
        || b.origin.event_ordinal != 0
    {
        return Err(mismatch());
    }
    let fresh = |i: usize| {
        let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(value) }) = suffix.get(i)
        else {
            return Err(mismatch());
        };
        native(key, value)
    };
    match (c.purpose, b.predecessor) {
        (PosterA, None) => {
            let NativeRowBody::AssignmentJournalFrame(frame) = fresh(0)? else { return Err(mismatch()) };
            // Open installs the account and then its role rows. A
            // different assignment at the same position is not this Open.
            let mut prior = prefix.iter().rev();
            loop {
                let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) }) = prior.next()
                else {
                    return Err(mismatch());
                };
                match key_kind(key)? {
                    NativeRowKey::AssignmentRole { assignment, .. } if assignment == frame.header.assignment => continue,
                    NativeRowKey::AssignmentFunding(id) if id == frame.header.assignment => {
                        let NativeRowBody::AssignmentFunding(f) = native(key, raw)? else { return Err(mismatch()) };
                        if f.funding_origin != b.origin
                            || f.original_outpoint != b.original_funding
                            || f.current_outpoint != Some(c.funding_outpoint)
                            || f.reservation != b.reservation
                            || f.last_settlement.is_some()
                        {
                            return Err(mismatch());
                        }
                        break;
                    }
                    _ => return Err(mismatch()),
                }
            }
            if frame.header.kind != AssignmentJournalEventKindV2::Open || frame.header.origin != b.origin {
                return Err(mismatch());
            }
        }
        (CaseC, None) => {
            let NativeRowBody::Case(case) = fresh(0)? else { return Err(mismatch()) };
            let NativeRowBody::Funding(f) = fresh(1)? else { return Err(mismatch()) };
            if case.last_event != b.origin
                || case.reservation != b.reservation
                || case.case != f.consent.case
                || f.funding_origin != b.origin
                || f.original_outpoint != b.original_funding
                || f.current_outpoint != Some(c.funding_outpoint)
                || f.last_settlement.is_some()
                || f.consent.id().0 != b.original_contract
            {
                return Err(mismatch());
            }
        }
        (PosterA | CaseC | ProverJoin, Some(_)) => {
            let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(_), new: Some(_) }) = suffix.first()
            else {
                return Err(mismatch());
            };
            match (c.purpose, key_kind(key)?) {
                (PosterA, NativeRowKey::AssignmentFunding(_)) if assignment_payment => {}
                (ProverJoin, NativeRowKey::AssignmentProverFunding { .. }) if assignment_payment => {}
                (CaseC, NativeRowKey::Funding(_)) => {}
                _ => return Err(mismatch()),
            }
        }
        (ProverJoin, None) => {
            // Only the original signed handover can consume the pending R.
            // Handover::finish checks the two roles and the complete lease.
            let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) }) = prefix.last()
            else {
                return Err(mismatch());
            };
            let NativeRowBody::AssignmentProverFunding(f) = native(key, raw)? else { return Err(mismatch()) };
            let NativeRowBody::AssignmentJournalFrame(frame) = fresh(0)? else { return Err(mismatch()) };
            if assignment_payment
                || frame.header.kind != AssignmentJournalEventKindV2::JoinProver
                || frame.header.assignment != f.assignment
                || frame.header.origin != b.origin
                || f.funding_origin != b.origin
                || f.original_outpoint != c.funding_outpoint
                || f.original_outpoint != b.original_funding
                || f.reservation != b.reservation
                || f.consent.id() != b.original_contract
            {
                return Err(mismatch());
            }
        }
    }
    Ok(())
}

/// The retained material and the delta must describe the same append.
/// Both directions use the original forward image, including the old
/// retention bound. An initial head can only belong to Open.
pub(in crate::palw_state_v2) fn check_frame_head(
    frame: &misaka_palw_positive_contract::assignment::rows::AssignmentJournalFrameRow,
    entry: &PalwDeltaEntryV2,
) -> Result<Option<AcceptedOrigin>, PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(raw) } = entry else { return Err(mismatch()) };
    let head = |raw: &[u8]| match native(key, raw)? {
        NativeRowBody::AssignmentJournalHead(h) => Ok(h),
        _ => Err(mismatch()),
    };
    let prior = old.as_deref().map(head).transpose()?;
    let next = head(raw)?;
    if prior.as_ref().is_some_and(|head| !crate::palw_positive_assignment_funds_v2::assignment_control_follows_v2(head.origin, frame))
        || frame.append_to(prior.as_ref(), next.retention_until_daa).map_err(|_| mismatch())? != next
    {
        return Err(mismatch());
    }
    Ok(prior.map(|h| h.origin))
}

#[inline(never)]
fn check_join_pair(
    state: &PalwChainStateV2,
    key: &[u8],
    raw: &[u8],
    following: Option<&PalwDeltaEntryV2>,
) -> Result<(), PalwStateV2Error> {
    let NativeRowBody::AssignmentProverFunding(f) = native(key, raw)? else {
        return Err(mismatch());
    };
    use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin;
    check_binding_presence(state, f.original_outpoint, ProverJoin, following)
}

fn check_binding_presence(
    state: &PalwChainStateV2,
    funding: NativeOutpoint,
    purpose: misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2,
    following: Option<&PalwDeltaEntryV2>,
) -> Result<(), PalwStateV2Error> {
    let aux = &state.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let auth = NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode();
    let custody = NativeRowKey::FundingRelayCustody { funding, purpose }.encode();
    let present = aux.contains_key(&(KERNEL_AUX_TABLE, auth));
    let binds = matches!(following, Some(PalwDeltaEntryV2::KernelRouteRow {
                        table: KERNEL_AUX_TABLE, key, old: Some(_), new: Some(_)
                    }) if key == &custody);
    if present != binds || aux.contains_key(&(KERNEL_AUX_TABLE, custody)) != binds {
        return Err(mismatch());
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_selected_entries(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    visit_entries(Some(state), point, entries, |_, _| Ok(()))
}

// A new witness precedes its initial coverage. A successfully checked
// relation similarly precedes the update, while failed frames and Finish
// need no new packet. No such payment evidence is a standalone prefix.
#[inline(never)]
fn check_coverage_step(entries: &[PalwDeltaEntryV2], i: usize, lead: Option<usize>) -> Result<(), PalwStateV2Error> {
    let [
        PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(raw) },
        PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key: ck, old: Some(_), new: Some(updated) },
        ..,
    ] = &entries[i..]
    else {
        return Err(mismatch());
    };
    let NativeRowBody::Coverage(c) = native(key, raw)? else { return Err(mismatch()) };
    let NativeRowBody::Case(case) = native(ck, updated)? else { return Err(mismatch()) };
    if (c.case, c.result, c.plan, c.mandatory_relations, c.last_event)
        != (case.case, case.result, case.coverage.plan, case.coverage.mandatory_relations, case.last_event)
    {
        return Err(mismatch());
    }
    let first = if let Some(bytes) = old {
        let NativeRowBody::Coverage(prior) = native(key, bytes)? else { return Err(mismatch()) };
        if prior.next_relation == c.next_relation {
            return if lead.is_none() { Ok(()) } else { Err(mismatch()) };
        }
        if prior.next_relation.checked_add(1) != Some(c.next_relation) {
            return Err(mismatch());
        }
        Some(prior.next_relation)
    } else {
        None
    };
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(raw) }) =
        lead.filter(|n| n.checked_add(1) == Some(i)).and_then(|n| entries.get(n))
    else {
        return Err(mismatch());
    };
    match (first, native(key, raw)?) {
        (None, NativeRowBody::Witness(w))
            if w.origin == c.last_event
                && w.witness.id() == c.witness
                && w.witness.case == c.case
                && w.witness.result == c.result
                && c.next_relation == 0 =>
        {
            Ok(())
        }
        (Some(n), NativeRowBody::PacketReceipt(r)) if (r.witness, r.first_relation, r.origin) == (c.witness, n, c.last_event) => {
            Ok(())
        }
        _ => Err(mismatch()),
    }
}

// A request, first delivery, witness or Finish advances the same Case
// cursor as an op12 debit. A prefix ending in the middle of that write
// must never be the basis of a later payment or handover.
#[inline(never)]
fn case_step(entries: &[PalwDeltaEntryV2], payment: bool) -> Result<(AcceptedOrigin, usize), PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2;
    use crate::palw_positive_certification_v2::{
        POSITIVE_CERTIFICATION_TABLE_V2, check_withdrawal_change_v2, positive_case_ends_certification_v2 as ended,
    };
    let pair = |index: usize| {
        let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(a), new: Some(b) }) = entries.get(index)
        else {
            return Err(mismatch());
        };
        Ok((native(key, a)?, native(key, b)?))
    };
    let (NativeRowBody::Case(prior), NativeRowBody::Case(case)) = pair(0)? else { return Err(mismatch()) };
    let at = case.last_event;
    if prior.result != case.result || !assignment_tx_precedes_v2(prior.last_event, at) {
        return Err(mismatch());
    }
    let mut end = 1;
    let mut source = false;
    if ended(&prior) && !ended(&case) {
        return Err(mismatch());
    }
    let withdraw = !ended(&prior) && ended(&case);
    match entries.get(end) {
        Some(PalwDeltaEntryV2::KernelRouteRow { table: POSITIVE_CERTIFICATION_TABLE_V2, key, old: Some(old), new: Some(new) })
            if !payment && withdraw =>
        {
            check_withdrawal_change_v2(&prior, &case, key, old, new).map_err(|_| mismatch())?;
            end += 1;
        }
        _ if withdraw => return Err(mismatch()),
        Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(raw) })
            if !payment && matches!(key_kind(key)?, NativeRowKey::SourceUnion { .. }) =>
        {
            source = true;
            let NativeRowBody::SourceUnion(union) = native(key, raw)? else { return Err(mismatch()) };
            let previous = old
                .as_deref()
                .map(|row| match native(key, row)? {
                    NativeRowBody::SourceUnion(u) => Ok(u),
                    _ => Err(mismatch()),
                })
                .transpose()?;
            end += 1;
            let receipt = if let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(row) }) =
                entries.get(end)
            {
                let NativeRowBody::ServiceReceipt(first) = native(key, row)? else { return Err(mismatch()) };
                end += 1;
                Some(first)
            } else {
                None
            };
            crate::palw_state_v2::positive_assignment_materials::check_source_change(&prior, &case, previous, union, receipt)?;
        }
        _ => {}
    }
    // A Court frame can advance its own wire/attempt counters. It
    // cannot accrue source debt by omitting the whole source group.
    if !source
        && (case.usage.fee != prior.usage.fee
            || case.usage.rounds != prior.usage.rounds
            || case.usage.unique_source_bytes != prior.usage.unique_source_bytes)
    {
        return Err(mismatch());
    }
    let (NativeRowBody::JournalHead(old), NativeRowBody::JournalHead(head)) = pair(end)? else { return Err(mismatch()) };
    if head.case != case.case
        || old.history.origin != prior.last_event
        || head.history.origin != at
        || old.sequence.checked_add(1) != Some(head.sequence)
        || head.previous != old.head
    {
        return Err(mismatch());
    }
    Ok((at, end))
}

fn visit_entries(
    state: Option<&PalwChainStateV2>,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
    mut visit: impl FnMut(usize, usize) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    let mut start = None;
    let mut pending = None;
    // Both accounts use the same op12. A transaction cannot consume
    // two accounts, even when they have independent journal heads.
    let mut expected_head = None;
    let mut opening = None;
    let mut join = handover::Handover::default();
    let mut bind_at = None;
    let mut registration = None;
    let mut work_lead = None;
    let mut case_debit = None;
    let mut case_head = None;
    let mut prior_ordinal = None;
    let mut observe = |origin: AcceptedOrigin, receipt_parent: Option<AcceptedOrigin>| {
        if origin.accepting_block.0 != point.block.as_bytes()
            || origin.accepted_daa != point.daa_score
            || origin.accepted_blue_score != point.blue_score
            || (receipt_parent.is_none() && origin.event_ordinal != 0)
        {
            return Err(mismatch());
        }
        // check_frame_head already requires an exact secondary event
        // or an independent later transaction. Only the latter consumes
        // another accepted ordinal. Both must belong to this block.
        if receipt_parent.is_some_and(|p| p.carrier_transaction == origin.carrier_transaction) {
            if prior_ordinal != Some(origin.accepted_tx_ordinal) {
                return Err(mismatch());
            }
            return Ok(());
        }
        if prior_ordinal.is_some_and(|at| origin.accepted_tx_ordinal <= at) {
            return Err(mismatch());
        }
        prior_ordinal = Some(origin.accepted_tx_ordinal);
        Ok(())
    };
    for (i, entry) in entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry else { continue };
        if *table == crate::palw_positive_certification_v2::POSITIVE_CERTIFICATION_TABLE_V2
            && key.first() == Some(&b'P')
            && case_head.is_none()
        {
            for raw in [old, new].into_iter().flatten() {
                crate::palw_positive_certification_v2::check_nonterminal_p_change_v2(raw).map_err(|_| mismatch())?;
            }
        }
        if *table == PALW_SETTLEMENT_ONCE_TABLE_V1 {
            marker_owner(key, old.as_deref(), new.as_deref(), entries.get(i + 1))?;
            continue;
        }
        if *table != KERNEL_AUX_TABLE {
            continue;
        }
        match key_kind(key)? {
            NativeRowKey::AssignmentNonce(_) => {
                if opening.is_some() || join.incomplete() || start.is_some() || pending.is_some() {
                    return Err(mismatch());
                }
                opening = Some(i.checked_add(open::frame_offset(state, &entries[i..])?).ok_or_else(mismatch)?);
            }
            NativeRowKey::Assignment(_) | NativeRowKey::AssignmentFunding(_)
                if old.is_none() && state.is_some() && opening.is_none() =>
            {
                return Err(mismatch());
            }
            // The raw owner writes exactly two adjacent rows for each
            // registration. Never expose half a pair at a prefix boundary.
            NativeRowKey::FundingRelayAuthorization { funding, purpose } => {
                let (None, Some(bytes)) = (old, new) else { return Err(mismatch()) };
                let NativeRowBody::FundingRelayAuthorization(auth) = native(key, bytes)? else { return Err(mismatch()) };
                observe(auth.origin, None)?;
                if registration.replace((i.checked_add(1).ok_or_else(mismatch)?, funding, purpose)).is_some() {
                    return Err(mismatch());
                }
            }
            NativeRowKey::FundingRelayCustody { funding, purpose } if old.is_none() => {
                if new.is_none() || registration.take() != Some((i, funding, purpose)) {
                    return Err(mismatch());
                }
            }
            NativeRowKey::FundingRelayCustody { .. } if new.is_none() => return Err(mismatch()),
            NativeRowKey::AssignmentSettlement { .. } => {
                if old.is_some() || new.is_none() || pending.is_some() {
                    return Err(mismatch());
                }
                start.get_or_insert(i);
            }
            NativeRowKey::FundingRelayCustody { .. } => {
                binding_span(point, key, new.as_deref().ok_or_else(mismatch)?, &entries[..i], &entries[i + 1..], start.is_some())?;
            }
            NativeRowKey::Funding(case) if old.is_some() => {
                let NativeRowBody::Funding(after) = native(key, new.as_deref().ok_or_else(mismatch)?)? else {
                    return Err(mismatch());
                };
                let at = after.last_settlement.ok_or_else(mismatch)?.origin;
                if case_debit.replace((i.checked_add(1).ok_or_else(mismatch)?, case, at)).is_some() {
                    return Err(mismatch());
                }
            }
            NativeRowKey::Witness(_) | NativeRowKey::PacketReceipt { .. } => {
                if old.is_some() || new.is_none() || work_lead.replace(i).is_some() {
                    return Err(mismatch());
                }
            }
            NativeRowKey::Coverage(_) => check_coverage_step(entries, i, work_lead.take())?,
            NativeRowKey::Case(case) if old.is_some() => {
                let (at, offset) = case_step(&entries[i..], case_debit.is_some())?;
                if case_debit.take().is_some_and(|d| d != (i, case, at))
                    || case_head.replace(i.checked_add(offset).ok_or_else(mismatch)?).is_some()
                {
                    return Err(mismatch());
                }
                observe(at, None)?;
            }
            NativeRowKey::JournalHead(_) => {
                if case_head.take() != Some(i) {
                    return Err(mismatch());
                }
            }
            NativeRowKey::SourceUnion { .. } if case_head.is_none() => return Err(mismatch()),
            NativeRowKey::ServiceReceipt { .. } if old.is_none() && case_head.is_none() => return Err(mismatch()),
            NativeRowKey::AssignmentProverFunding { assignment, .. } if old.is_some() => {
                if opening.is_some() || join.incomplete() || pending.is_some() {
                    return Err(mismatch());
                }
                let from = start.take().and_then(|n| n.checked_sub(1)).ok_or_else(mismatch)?;
                let NativeRowBody::AssignmentProverFunding(before) = native(key, old.as_deref().ok_or_else(mismatch)?)? else {
                    return Err(mismatch());
                };
                let NativeRowBody::AssignmentProverFunding(after) = native(key, new.as_deref().ok_or_else(mismatch)?)? else {
                    return Err(mismatch());
                };
                let event = after.last_settlement.ok_or_else(mismatch)?;
                observe(event.origin, None)?;
                let previous = personal::payment(&entries[from..i], before, &after, entries.get(i + 1))?;
                pending = Some((assignment, event, previous, i + 2, from));
            }
            NativeRowKey::AssignmentUse(_) => {
                let from = i.checked_sub(1).ok_or_else(mismatch)?;
                if bind_at.replace(from).is_some() || opening.is_some() || pending.is_some() || start.is_some() {
                    return Err(mismatch());
                }
            }
            kind @ (NativeRowKey::Assignment(_)
            | NativeRowKey::AssignmentRole { .. }
            | NativeRowKey::AssignmentProverFunding { .. }) => {
                // R must precede F by an accepting block. On either edge
                // its two keys survive this handover. An omitted binding
                // must not make an R-backed F look like a legacy Join.
                if matches!(kind, NativeRowKey::AssignmentProverFunding { .. })
                    && let Some(state) = state
                {
                    check_join_pair(state, key, new.as_deref().ok_or_else(mismatch)?, entries.get(i + 1))?;
                }
                join.observe(kind, entry, state.is_none() || opening.is_some())?;
            }
            NativeRowKey::AssignmentFunding(id) if old.is_some() => {
                let first = start.take().ok_or_else(mismatch)?;
                let NativeRowBody::AssignmentFunding(before) = native(key, old.as_deref().ok_or_else(mismatch)?)? else {
                    return Err(mismatch());
                };
                let NativeRowBody::AssignmentFunding(after) = native(key, new.as_deref().ok_or_else(mismatch)?)? else {
                    return Err(mismatch());
                };
                let event = after.last_settlement.ok_or_else(mismatch)?;
                observe(event.origin, None)?;
                if before.current_outpoint.is_none()
                    || !later_payment(before.funding_origin, before.last_settlement, after.last_settlement)
                {
                    return Err(mismatch());
                }
                // The only writer emits consecutive (once, settlement)
                // pairs, then at most one R2 binding, before moving A.
                let from = first.checked_sub(1).ok_or_else(mismatch)?;
                let mut pairs = entries[from..i].chunks_exact(2);
                let mut paid = Paid::default();
                let mut returned = None;
                for pair in pairs.by_ref() {
                    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(bytes) } = &pair[1]
                    else {
                        return Err(mismatch());
                    };
                    let NativeRowBody::AssignmentSettlement(row) = native(key, bytes)? else { return Err(mismatch()) };
                    if row.funding != AssignmentSettlementFundingV2::Poster
                        || row.assignment != id
                        || row.origin != event.origin
                        || Some(row.debit) != before.current_outpoint
                    {
                        return Err(mismatch());
                    }
                    if row.leg == AssignmentSettlementLegV2::Refund {
                        returned
                            .get_or_insert_with(crate::palw_positive_assignment_funds_v2::FailedPosterReturnV2::default)
                            .observe(&before, &row)
                            .map_err(|_| mismatch())?;
                    }
                    paid.record(&before, row, marker(pair.first(), &row)?)?;
                }
                if let Some(group) = returned {
                    group.complete(&after).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
                }
                paid.reconcile(&before, &after)?;
                let previous = assignment_advance(entries.get(i + 1), pairs.remainder().first(), &before, &after, event.origin)?;
                if pending.replace((id, event, previous, i + 2, from)).is_some() {
                    return Err(mismatch());
                }
            }
            NativeRowKey::AssignmentJournalHead(id) => {
                if expected_head.take() != Some((i, id)) {
                    return Err(mismatch());
                }
            }
            NativeRowKey::AssignmentJournalFrame { assignment, .. } => {
                if old.is_some() || expected_head.replace((i.checked_add(1).ok_or_else(mismatch)?, assignment)).is_some() {
                    return Err(mismatch());
                }
                let NativeRowBody::AssignmentJournalFrame(frame) = native(key, new.as_deref().ok_or_else(mismatch)?)? else {
                    return Err(mismatch());
                };
                if frame.header.kind == AssignmentJournalEventKindV2::Open && (state.is_some() || opening.is_some()) {
                    if opening.take() != Some(i) {
                        return Err(mismatch());
                    }
                    observe(frame.header.origin, None)?;
                }
                let group = std::mem::take(&mut join);
                if group.pending() && frame.header.kind != AssignmentJournalEventKindV2::JoinProver {
                    return Err(mismatch());
                }
                let prior = check_frame_head(&frame, entries.get(i + 1).ok_or_else(mismatch)?)?;
                if frame.header.kind == AssignmentJournalEventKindV2::BindResult {
                    // The Case owner persists the op9 material. Count its
                    // native position once, without emitting a payment.
                    observe(frame.header.origin, None)?;
                    let from = bind_at.take().ok_or_else(mismatch)?;
                    // The op9 carrier owns both journal heads. There is
                    // no executable checkpoint between the two writes.
                    let at = i.checked_add(2).ok_or_else(mismatch)?;
                    if case_head.replace(at).is_some() || prior != Some(group.bind(&frame, &entries[from..i], entries.get(at))?) {
                        return Err(mismatch());
                    }
                    continue;
                }
                if bind_at.is_some() {
                    return Err(mismatch());
                }
                if frame.header.kind == AssignmentJournalEventKindV2::MetadataReceipt {
                    let previous = prior.ok_or_else(mismatch)?;
                    observe(frame.header.origin, Some(previous))?;
                    crate::palw_state_v2::positive_assignment_materials::metadata::check_metadata_group(
                        &frame,
                        previous,
                        entries,
                        i.checked_sub(1).ok_or_else(mismatch)?,
                    )?;
                    continue;
                }
                let (previous, interval) = match frame.header.kind {
                    AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire => {
                        observe(frame.header.origin, None)?;
                        let from = i.checked_sub(1).ok_or_else(mismatch)?;
                        (group.close(&frame, &entries[from])?, from)
                    }
                    AssignmentJournalEventKindV2::JoinProver => {
                        observe(frame.header.origin, None)?;
                        group.finish(&frame, &entries[..i])?
                    }
                    AssignmentJournalEventKindV2::Settlement => {
                        let (id, event, previous, at, from) = pending.take().ok_or_else(mismatch)?;
                        if (assignment, frame.payload, i) != (id, event, at) {
                            return Err(mismatch());
                        }
                        (previous, from)
                    }
                    _ => continue,
                };
                if prior != Some(previous) {
                    return Err(mismatch());
                }
                visit(interval, i.checked_add(2).ok_or_else(mismatch)?)?;
            }
            _ => {}
        }
    }
    if opening.is_some()
        || bind_at.is_some()
        || work_lead.is_some()
        || case_debit.is_some()
        || case_head.is_some()
        || expected_head.is_some()
        || join.incomplete()
        || registration.is_some()
        || start.is_some()
        || pending.is_some()
    {
        return Err(mismatch());
    }
    Ok(())
}

#[cfg(test)]
mod ordinal_tests {
    use super::*;
    use misaka_palw_positive_contract::{identity::PUBKEY_BYTES, rows::NativeHash64};

    fn item(n: u64, tx: u8) -> AssignmentSettlementRow {
        let (f, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::fixture(&[7; PUBKEY_BYTES]);
        let mut origin = f.funding_origin;
        origin.accepted_tx_ordinal = u32::from(tx);
        origin.carrier_transaction = NativeHash64([tx; 64]);
        let debit = NativeOutpoint { transaction: NativeHash64([tx - 1; 64]), index: 0 };
        let mut id = [0; 64];
        id[..8].copy_from_slice(&n.to_le_bytes());
        AssignmentSettlementRow {
            assignment: f.assignment,
            funding: AssignmentSettlementFundingV2::Poster,
            leg: AssignmentSettlementLegV2::Refund,
            party: f.authorization.payer,
            ordinal: n,
            debit,
            origin,
            amount: 1,
            receipt: f.reservation,
            recipient: f.authorization.refund_payload,
            once: AcceptedMaterial { origin, digest: Digest(id) },
        }
    }
    fn encode(row: AssignmentSettlementRow) -> ((u8, Vec<u8>), Vec<u8>) {
        let v = NativeRowValue::new(NativeRowBody::AssignmentSettlement(row)).unwrap();
        ((KERNEL_AUX_TABLE, v.body.key().encode()), v.encode().unwrap())
    }
    #[test]
    fn unused_refund_replays_the_same_selected_close_across_undo_and_replacement() {
        use misaka_palw_positive_contract::assignment::rows::{AssignmentJournalHeadRow, AssignmentStatusV2 as Status};
        let mut payment = item(0, 12);
        let id = payment.assignment;
        let close = item(0, 11).origin;
        let at = close.accepted_daa;
        let store = |body| {
            let v = NativeRowValue::new(body).unwrap();
            ((KERNEL_AUX_TABLE, v.body.key().encode()), v.encode().unwrap())
        };
        for (kind, op, status) in [
            (AssignmentJournalEventKindV2::Cancel, 10u8, Status::Cancelled),
            (AssignmentJournalEventKindV2::Expire, 11u8, Status::ExpiredUnconsumed),
        ] {
            let frame = assignment_frame_v2(id, 1, Digest([8; 64]), kind, close, &[2, 0, 1, 0, op], 1024).unwrap();
            payment.receipt = frame.payload;
            let head = AssignmentJournalHeadRow {
                assignment: id,
                next_ordinal: 2,
                last_frame: frame.header.id(),
                origin: close,
                retention_until_daa: at + 1,
            };
            let (fk, fv) = store(NativeRowBody::AssignmentJournalFrame(frame));
            let (hk, hv) = store(NativeRowBody::AssignmentJournalHead(head));
            let mut aux = BTreeMap::from([(fk.clone(), fv), (hk, hv)]);
            let cutoff = if status == Status::Cancelled { at + 1 } else { at };
            assert_eq!(check_unused_tail(&aux, &payment, status, at, close).is_ok(), status == Status::ExpiredUnconsumed);
            check_unused_tail(&aux, &payment, status, cutoff, close).unwrap();
            assert_eq!(check_unused_tail(&aux, &payment, status, at + 1, close).is_ok(), status == Status::Cancelled);
            assert!(check_unused_tail(&aux, &payment, Status::Open, at, close).is_err());
            let (key, value) = encode(payment);
            aux.insert(key.clone(), value);
            check_unused_tail(&aux, &payment, status, cutoff, close).unwrap();
            aux.remove(&key).unwrap();
            let mut altered = payment;
            altered.receipt.digest = Digest([99; 64]);
            assert!(check_unused_tail(&aux, &altered, status, cutoff, close).is_err());
            altered = payment;
            altered.origin = close;
            assert!(check_unused_tail(&aux, &altered, status, cutoff, close).is_err());
            altered = payment;
            altered.origin.accepting_block = NativeHash64([93; 64]);
            assert!(check_unused_tail(&aux, &altered, status, cutoff, close).is_err());
            altered.origin.accepted_blue_score += 1;
            altered.origin.accepted_daa += 1;
            assert!(check_unused_tail(&aux, &altered, status, cutoff, close).is_err());
            let used = (KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(id).encode());
            aux.insert(used.clone(), vec![]);
            assert!(check_unused_tail(&aux, &payment, status, cutoff, close).is_err());
            aux.remove(&used);
            aux.remove(&fk);
            assert!(check_unused_tail(&aux, &payment, status, cutoff, close).is_err());
            let replacement = assignment_frame_v2(id, 1, Digest([9; 64]), kind, close, &[2, 0, 1, 0, op, 1], 1024).unwrap();
            aux.extend([store(NativeRowBody::AssignmentJournalFrame(replacement))]);
            let mut revised = payment;
            revised.receipt = replacement.payload;
            assert!(check_unused_tail(&aux, &revised, status, cutoff, close).is_err());
            aux.extend([store(NativeRowBody::AssignmentJournalHead(AssignmentJournalHeadRow {
                last_frame: replacement.header.id(),
                ..head
            }))]);
            assert!(check_unused_tail(&aux, &payment, status, cutoff, close).is_err());
            check_unused_tail(&aux, &revised, status, cutoff, close).unwrap();
        }
    }

    #[test]
    fn unused_refund_keeps_original_tranche_order_and_all_reserved_funds() {
        use crate::palw_positive_assignment_funds_v2::{
            tentative_tests::fixture, unused_return_complete_v2, unused_tranche_matches_v2,
        };
        let (mut f, ..) = fixture(&[7; PUBKEY_BYTES]);
        let tranche = |n, leg, amount| {
            let mut s = item(n, 12);
            s.debit = f.original_outpoint;
            s.amount = amount;
            s.once.digest =
                Digest(PalwSettlementObligationV1::assignment_return_v2(f.assignment, f.original_outpoint, leg, s.party, 0).id_v1());
            s
        };
        let reward = tranche(0, 0, 100);
        let surplus = tranche(1, 3, 25);
        assert!(unused_tranche_matches_v2(&f, &reward));
        assert!(unused_tranche_matches_v2(&f, &surplus));
        for bad in [tranche(0, 3, 25), tranche(1, 0, 100), tranche(0, 0, 99), tranche(1, 3, 26), tranche(2, 3, 25)] {
            assert!(!unused_tranche_matches_v2(&f, &bad));
        }
        let mut other = reward;
        other.debit.index += 1;
        assert!(!unused_tranche_matches_v2(&f, &other));
        let mut only = f.clone();
        only.worker.initial = 0;
        assert!(unused_tranche_matches_v2(&only, &tranche(0, 3, 25)));
        assert!(!unused_tranche_matches_v2(&only, &surplus));
        f.last_settlement = Some(reward.once);
        f.worker.refunded = 100;
        f.worker.remaining = 0;
        assert!(!unused_return_complete_v2(&f));
        f.surplus.refunded = 25;
        f.surplus.remaining = 0;
        assert!(unused_return_complete_v2(&f));
        f.capital.refunded = 1;
        f.capital.remaining -= 1;
        assert!(!unused_return_complete_v2(&f));
    }

    #[test]
    fn worker_return_uses_original_coin_and_leg_instead_of_shared_ordinal() {
        use crate::palw_positive_assignment_funds_v2::{first_poster_return_v2, tentative_tests::fixture};
        let (f, ..) = fixture(&[7; PUBKEY_BYTES]);
        let mut p = item(257, 12);
        let marker = |coin, leg, cursor| {
            Digest(PalwSettlementObligationV1::assignment_return_v2(f.assignment, coin, leg, f.authorization.payer, cursor).id_v1())
        };
        for (coin, leg, cursor) in [(p.debit, 0, 0), (f.original_outpoint, 3, 0), (f.original_outpoint, 0, 1)] {
            p.once.digest = marker(coin, leg, cursor);
            assert!(!first_poster_return_v2(&f, &p, 0));
        }
        p.once.digest = marker(f.original_outpoint, 0, 0);
        assert!(first_poster_return_v2(&f, &p, 0));
        p.funding = AssignmentSettlementFundingV2::Prover(p.debit);
        assert!(!first_poster_return_v2(&f, &p, 0));
    }

    #[test]
    fn failed_return_requires_both_legs_of_one_finish_even_across_ordinal_rollover() {
        use crate::palw_positive_assignment_funds_v2::{FailedPosterReturnV2, tentative_tests::fixture};
        let (mut f, ..) = fixture(&[7; PUBKEY_BYTES]);
        for leg in [&mut f.worker, &mut f.surplus] {
            leg.refunded = leg.initial;
            leg.remaining = 0;
        }
        let make = |n, source, amount| {
            let mut p = item(n, 12);
            p.amount = amount;
            p.once.digest = Digest(
                PalwSettlementObligationV1::assignment_return_v2(f.assignment, f.original_outpoint, source, p.party, 0).id_v1(),
            );
            p
        };
        let w = make(255, 0, f.worker.initial);
        let extra = make(256, 3, f.surplus.initial);
        let check = |rows: &[AssignmentSettlementRow]| {
            let mut group = FailedPosterReturnV2::default();
            for row in rows {
                group.observe(&f, row)?;
            }
            group.complete(&f)
        };
        assert!(check(&[extra, w]).unwrap().is_some());
        assert!(check(&[w, extra]).unwrap().is_some());
        assert!(check(&[extra]).is_err());
        assert!(check(&[w, w]).is_err());
        assert!(check(&[w]).is_err());
        for other in [
            AssignmentSettlementRow { receipt: AcceptedMaterial { digest: Digest([43; 64]), ..extra.receipt }, ..extra },
            AssignmentSettlementRow { amount: extra.amount - 1, ..extra },
            AssignmentSettlementRow { debit: item(256, 13).debit, ..extra },
            AssignmentSettlementRow { ordinal: 257, ..extra },
            AssignmentSettlementRow {
                origin: item(256, 13).origin,
                once: AcceptedMaterial { origin: item(256, 13).origin, ..extra.once },
                ..extra
            },
        ] {
            assert!(check(&[other, w]).is_err());
        }
    }

    #[test]
    fn consumed_poster_debits_cannot_replay_without_the_selected_use_and_decision() {
        use misaka_palw_positive_contract::{
            assignment::rows::AssignmentStatusV2,
            identity::{CaseId, ResultId, principal},
        };
        let (mut a, f, _, _) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        let id = a.id();
        a.status = AssignmentStatusV2::Consumed { case: CaseId(Digest([8; 64])), result: ResultId(Digest([9; 64])) };
        let worker = principal(&a.worker_key);
        let mut aux = BTreeMap::new();
        for body in [NativeRowBody::Assignment(a), NativeRowBody::AssignmentFunding(f.clone())] {
            let value = NativeRowValue::new(body).unwrap();
            aux.insert((KERNEL_AUX_TABLE, value.body.key().encode()), value.encode().unwrap());
        }
        for success in [false, true] {
            let mut payment = item(0, 12);
            payment.assignment = id;
            payment.party = if success { worker } else { f.authorization.payer };
            payment.recipient = f.authorization.refund_payload;
            payment.debit = f.current_outpoint.unwrap();
            payment.amount = f.worker.remaining;
            if success {
                payment.leg = AssignmentSettlementLegV2::WorkerPayment;
            }
            let (key, bytes) = encode(payment);
            assert!(check_payment_tail(&aux, &payment).is_ok());
            assert!(check_selected_payment_tail(&aux, &payment).is_err());
            assert!(check_replay_tail(&aux, key.0, &key.1, None, Some(&bytes)).is_err());
            aux.insert(key.clone(), bytes.clone());
            assert!(check_replay_tail(&aux, key.0, &key.1, None, Some(&bytes)).is_err());
            aux.remove(&key);
        }
    }

    #[test]
    fn shared_payment_sequence_survives_numeric_rollover_revert_and_new_branch() {
        let before = item(255, 11);
        let (key, value) = encode(before);
        let mut aux = BTreeMap::from([(key, value), encode(item(254, 10))]);
        check_payment_tail(&aux, &before).unwrap();
        let mut next = item(256, 12);
        next.funding = AssignmentSettlementFundingV2::Prover(before.debit);
        let (key, value) = encode(next);
        check_replay_tail(&aux, key.0, &key.1, None, Some(&value)).unwrap();
        assert!(check_replay_tail(&aux, key.0, &key.1, Some(&value), None).is_err());
        assert!(check_payment_tail(&aux, &item(257, 13)).is_err());
        aux.insert(key.clone(), value.clone());
        assert!(check_payment_tail(&aux, &before).is_err());
        check_replay_tail(&aux, key.0, &key.1, None, Some(&value)).unwrap();
        aux.remove(&key).unwrap();
        check_payment_tail(&aux, &before).unwrap();
        check_payment_tail(&aux, &item(256, 14)).unwrap();
        assert!(check_payment_tail(&aux, &item(256, 10)).is_err());
    }

    #[test]
    fn a_second_debit_cannot_relocate_the_first_carrier_or_increment_its_event() {
        let first = item(1, 11);
        let aux = BTreeMap::from([encode(first)]);
        let mut next = item(2, 12);
        next.funding = AssignmentSettlementFundingV2::Prover(first.debit);
        check_payment_tail(&aux, &next).unwrap();
        let mut repeated = next;
        repeated.origin.carrier_transaction = first.origin.carrier_transaction;
        repeated.once.origin = repeated.origin;
        assert!(check_payment_tail(&aux, &repeated).is_err());
        for carrier in [first.origin.carrier_transaction, next.origin.carrier_transaction] {
            repeated.origin = first.origin;
            repeated.origin.event_ordinal += 1;
            repeated.origin.carrier_transaction = carrier;
            repeated.once.origin = repeated.origin;
            assert!(check_payment_tail(&aux, &repeated).is_err());
        }
    }

    #[test]
    fn tranches_at_one_event_require_one_input_and_distinct_once_records() {
        let first = item(0, 11);
        let (key, value) = encode(first);
        let aux = BTreeMap::from([(key, value)]);
        let same = item(1, 11);
        check_payment_tail(&aux, &same).unwrap();
        for changed in [
            AssignmentSettlementRow { debit: item(2, 12).debit, ..same },
            AssignmentSettlementRow { once: first.once, ..same },
            AssignmentSettlementRow { funding: AssignmentSettlementFundingV2::Prover(first.debit), ..same },
            AssignmentSettlementRow { leg: AssignmentSettlementLegV2::CapitalReturn, ..same },
        ] {
            assert!(check_payment_tail(&aux, &changed).is_err());
        }
    }
}
