//! Cross-check retained op10–13 controls against their actual writes in
//! the original accepting delta. The archive loader has already checked
//! membership, the selected parent, Full, populated entries and prefix root.
//! No payment is authorized by this comparison.
use super::*;
use crate::palw_native_settlement_v1::conditional;
use crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2;
use misaka_palw_positive_contract::assignment::{funding_relay::RelayFundingPurposeV2, rows::AssignmentJournalFrameRow};

type Aux = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

// The payment changes only the custody binding, never the authorization.
// The original transition and signatures are checked by the respective
// payment owners. Compare the selected bytes even after unrelated events.
// A spent, collected pair may disappear together, never in halves.
pub(in crate::palw_state_v2::positive_assignment_funds) fn retained_relay(
    prefix: &Aux,
    selected: &Aux,
    funding: NativeOutpoint,
    purpose: RelayFundingPurposeV2,
    bound: &[u8],
    live: bool,
) -> Result<(), PalwStateV2Error> {
    let missing = || {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
        )
    };
    let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode());
    let custody = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode());
    let original = prefix.get(&auth).ok_or_else(missing)?;
    match (selected.get(&auth), selected.get(&custody)) {
        (None, None) if !live => Ok(()),
        (Some(a), Some(c)) if a == original && c.as_slice() == bound => Ok(()),
        (Some(_), Some(_)) => Err(mismatch()),
        _ => Err(missing()),
    }
}

// A later spend must see both exact rows installed at the preceding
// debit. If the original images are unavailable, retain the obligation.
pub(in crate::palw_state_v2) fn retained_pair(
    origin: &Aux,
    later: &Aux,
    funding: NativeOutpoint,
    purpose: RelayFundingPurposeV2,
    live: bool,
) -> Result<(), PalwStateV2Error> {
    let key = NativeRowKey::FundingRelayCustody { funding, purpose };
    let bound = origin.get(&(KERNEL_AUX_TABLE, key.encode())).ok_or_else(|| {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
        )
    })?;
    retained_relay(origin, later, funding, purpose, bound, live)
}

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
    let (prior, last, cursor) = match (native(key, written)?, native(key, current)?) {
        (NativeRowBody::AssignmentFunding(old), NativeRowBody::AssignmentFunding(new)) => {
            return (old.last_settlement.is_some_and(|m| m.origin == at)
                && AssignmentFundingProjectionV2::retained_poster_history_v2(&old, &new))
            .then_some(())
            .ok_or_else(mismatch);
        }
        (NativeRowBody::AssignmentProverFunding(old), NativeRowBody::AssignmentProverFunding(new)) => {
            let links = (old.last_settlement, new.last_settlement, new.current_outpoint);
            if old.current_outpoint.is_none() || retained_join(&old, new)? {
                return Err(mismatch());
            }
            links
        }
        (NativeRowBody::Funding(old), NativeRowBody::Funding(new)) if case_progress(&old, &new) => {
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
    let mut rotation = None;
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
                    return (kind == head && rotation.is_none()).then_some(&tail[..=i]).ok_or_else(mismatch);
                }
                NativeRowKey::AssignmentSettlement { .. } | NativeRowKey::ServiceReceipt { .. } => true,
                NativeRowKey::FundingRelayCustody { funding, purpose } => {
                    if old.is_none() || rotation.replace((funding, purpose, new.as_slice())).is_some() {
                        return Err(mismatch());
                    }
                    false
                }
                NativeRowKey::AssignmentFunding(_) | NativeRowKey::AssignmentProverFunding { .. } | NativeRowKey::Funding(_) => {
                    let current = retained.get(&address).ok_or_else(mismatch)?;
                    retained_funding(key, current, new, at)?;
                    if let Some((funding, purpose, bound)) = rotation.take() {
                        retained_relay(aux, retained, funding, purpose, bound, current == new)?;
                    }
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

// At a later tip only a real debit can move this cursor. The grouped
// settlement walk separately reconciles each intervening payout and refund.
#[inline(never)]
pub(in crate::palw_state_v2) fn retained_join(
    original: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
    mut current: misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
) -> Result<bool, PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::reserve_covered_v2;
    if &current == original {
        return Ok(true);
    }
    current.validate_shape().map_err(|_| mismatch())?;
    if original.current_outpoint.is_none()
        || !later_payment(original.funding_origin, original.last_settlement, current.last_settlement)
        || !advances([original.fee, original.capital, original.surplus], [current.fee, current.capital, current.surplus])
        || !reserve_covered_v2(
            original.earned_service_due,
            current.earned_service_due,
            current.fee.paid.checked_sub(original.fee.paid),
        )
        || !reserve_covered_v2(
            original.liability_floor,
            current.liability_floor,
            original.capital.remaining.checked_sub(current.capital.remaining),
        )
    {
        return Err(mismatch());
    }
    current.current_outpoint = original.current_outpoint;
    current.last_settlement = original.last_settlement;
    current.fee = original.fee;
    current.capital = original.capital;
    current.surplus = original.surplus;
    current.earned_service_due = original.earned_service_due;
    current.liability_floor = original.liability_floor;
    (&current == original).then_some(false).ok_or_else(mismatch)
}

// Full spends have separate fixed slots. Neither their order nor a reorg
// may silently substitute an older partial payment or a different journal.
pub(in super::super) fn retained(prefix: &Aux, selected: &Aux, key: (u8, Vec<u8>)) -> Option<()> {
    (prefix.get(&key)? == selected.get(&key)?).then_some(())
}

// The ordinal belongs to (Assignment, leg, party), not to one payer.
// In particular a J service can follow an A service or another J's.
// Compare the actual preceding debit and its once marker, even when the
// accounts are replayed separately and their coins have since rotated.
pub(in super::super) fn check_group(before: &Aux, after: &Aux, selected: &Aux, group: &[AssignmentSettlementRow]) -> Option<()> {
    let first = group.first()?;
    let key = |ordinal| {
        (
            KERNEL_AUX_TABLE,
            NativeRowKey::AssignmentSettlement { assignment: first.assignment, leg: first.leg, party: first.party, ordinal }.encode(),
        )
    };
    // Matching bytes on every image are insufficient if all copies
    // point to a different debit, amount or worker obligation.
    let once = |row: &AssignmentSettlementRow| {
        let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec());
        let marker = marker_data(&key.1, selected.get(&key)?, row).ok()?;
        if row.once.origin != row.origin
            || (row.leg == AssignmentSettlementLegV2::ServiceFee
                && marker.obligation
                    != PalwSettlementObligationV1::assignment_service_v2(row.assignment, row.receipt.digest, row.party))
        {
            return None;
        }
        Some(key)
    };

    // Only the first row can depend on the old tail. A second refund
    // tranche or service in the same carrier has no independent prefix.
    super::check_selected_payment_tail(before, first).ok()?;
    if let Some(ordinal) = first.ordinal.checked_sub(1) {
        let prev = key(ordinal);
        let NativeRowBody::AssignmentSettlement(row) = NativeRowValue::decode(&prev.1, selected.get(&prev)?).ok()?.body else {
            return None;
        };
        for entry in [prev, once(&row)?] {
            retained(before, selected, entry.clone())?;
            retained(after, selected, entry)?;
        }
    }
    let mut previous = None;
    for row in group {
        if row.assignment != first.assignment
            || row.funding != first.funding
            || row.origin != first.origin
            || row.debit != first.debit
            || previous.is_some_and(|p| !crate::palw_positive_assignment_funds_v2::assignment_payment_follows_v2(p, row))
        {
            return None;
        }
        // Each input row was decoded from the selected prefix. Match its
        // original bytes on the first post-spend image, never a later tip.
        for entry in [key(row.ordinal), once(row)?] {
            if before.contains_key(&entry) {
                return None;
            }
            retained(after, selected, entry)?;
        }
        previous = Some(row);
    }
    super::check_payment_tail(after, group.last()?).ok()
}

// A and J share one Assignment journal. Reopen the control at its actual
// pre-payment Use. Neither an eventual Case nor another control's post-state
// can supply a missing payment frame.
#[inline(never)]
pub(in super::super) fn paid_control(
    prior: &PositiveRowsV2<'_>,
    post: &PositiveRowsV2<'_>,
    frame: AssignmentJournalFrameRow,
) -> Option<crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2> {
    let assignment = frame.header.assignment;
    let at = frame.header.origin;
    let key = NativeRowKey::AssignmentJournalFrame { assignment, ordinal: frame.header.ordinal };
    let a = prior.assignment(assignment).ok()?;
    let expected = frame.append_to(Some(&a.journal), a.journal.retention_until_daa).ok()?;
    let mut advanced = a.assignment.clone();
    if advanced.last_event != a.journal.origin
        || !crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(advanced.last_event, at)
    {
        return None;
    }
    advanced.last_event = at;
    if post.read(NativeRowKey::Assignment(assignment)).ok()??.body != NativeRowBody::Assignment(advanced)
        || post.read(NativeRowKey::AssignmentJournalHead(assignment)).ok()??.body != NativeRowBody::AssignmentJournalHead(expected)
        || post.read(key).ok()??.body != NativeRowBody::AssignmentJournalFrame(frame)
        || prior.read(key).ok()?.is_some()
        || post.read(NativeRowKey::AssignmentUse(assignment)).ok()?.map(|v| v.body) != a.use_row.map(NativeRowBody::AssignmentUse)
    {
        return None;
    }
    Some(a)
}

// Service ordinals are dense across A and all J for this worker, even
// when LE key order wraps. Locate the first unused ordinal in the actual
// pre-payment image. Each preceding control could pay at most two units.
// The adjacent row, once keys and actual post-image are checked separately.
fn first_service_ordinal(limit: u64, mut present: impl FnMut(u64) -> bool) -> Option<u64> {
    let (mut lo, mut hi) = (0, limit.checked_mul(2)?);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if present(mid) {
            lo = mid.checked_add(1)?;
        } else {
            hi = mid;
        }
    }
    (!present(lo)).then_some(lo)
}

// Reopen a J even when the prover has retired. Compare the actual payment
// with the first subsequent Assignment prefix and with the retained tip.
// No other J or poster payment can stand in for this coin.
#[inline(never)]
pub(in crate::palw_state_v2) fn join_step(
    (prefix, post, selected): (&PalwChainStateV2, &PalwChainStateV2, &PalwChainStateV2),
    (tx, populated, fee): (&Transaction, &[crate::tx::UtxoEntry], u64),
    frame: &AssignmentJournalFrameRow,
    current: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
) -> Result<misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow, PalwStateV2Error> {
    use misaka_palw_positive_contract::identity::principal;
    let before = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let after = &post.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let tip = &selected.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let id = current.assignment;
    let key = NativeRowKey::AssignmentProverFunding { assignment: id, prover: current.consent.prover };
    let rows = PositiveRowsV2::new(prefix);
    let Some(NativeRowBody::AssignmentProverFunding(old)) = rows.read(key).map_err(|_| mismatch())?.map(|v| v.body) else {
        return Err(mismatch());
    };
    let next = current.current_outpoint.ok_or_else(mismatch)?;
    if frame.header.assignment != id
        || frame.header.kind != AssignmentJournalEventKindV2::Settlement
        || current.last_settlement != Some(frame.payload)
        || frame.header.origin != frame.payload.origin
        || !matches!(next.index, 1 | 2)
    {
        return Err(mismatch());
    }
    check_preceding_frame(before, frame)?;
    let installed = PositiveRowsV2::new(post);
    let a = paid_control(&rows, &installed, *frame).ok_or_else(mismatch)?;
    let Some(NativeRowBody::AssignmentProverFunding(f)) = installed.read(key).map_err(|_| mismatch())?.map(|v| v.body) else {
        return Err(mismatch());
    };
    if &f != current
        || installed.read(NativeRowKey::AssignmentFunding(id)).map_err(|_| mismatch())?.map(|v| v.body)
            != Some(NativeRowBody::AssignmentFunding(a.funding))
    {
        return Err(mismatch());
    }
    let case = a.use_row.map(|u| u.case);
    let party = principal(&a.assignment.worker_key);
    let address = |ordinal| {
        (
            KERNEL_AUX_TABLE,
            NativeRowKey::AssignmentSettlement { assignment: id, leg: AssignmentSettlementLegV2::ServiceFee, party, ordinal }.encode(),
        )
    };
    let first = first_service_ordinal(frame.header.ordinal, |n| before.contains_key(&address(n))).ok_or_else(mismatch)?;
    let read = |ordinal| {
        let key = address(ordinal);
        let NativeRowBody::AssignmentSettlement(row) = native(&key.1, tip.get(&key).ok_or_else(mismatch)?)? else {
            return Err(mismatch());
        };
        crate::palw_positive_rows_v2::restore::check_replayed_join_service_v2(before, &row).map_err(|_| mismatch())?;
        Ok(row)
    };
    let mut lines = [read(first)?; 2];
    if next.index == 2 {
        lines[1] = read(first.checked_add(1).ok_or_else(mismatch)?)?;
        if (lines[0].receipt.origin == old.funding_origin) == (lines[1].receipt.origin == old.funding_origin) {
            return Err(mismatch());
        }
    }
    let group = &lines[..next.index as usize];
    check_group(before, after, tip, group).ok_or_else(mismatch)?;
    let (outpoint, paid) = personal::debit(&old, frame.payload, group, case, tx, populated, fee).ok_or_else(mismatch)?;
    let amount = paid.checked_sub(old.fee.paid).ok_or_else(mismatch)?;
    personal::reconcile(old.clone(), current, amount, outpoint, frame.payload).ok_or_else(mismatch)?;
    Ok(old)
}

// Reuse the forward/undo handover validator. Bound the scan to one
// Assignment, two roles, one fresh J, optional R binding, frame and head.
// No subsequent event may supply a missing row from this checkpoint.
#[inline(never)]
pub(super) fn join_image(
    (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
    delta: &PalwStateDeltaV2,
    start: u64,
    frame: AssignmentJournalFrameRow,
    open: Option<AssignmentRelayOpenV2>,
) -> Result<misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow, PalwStateV2Error> {
    let before = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    let after = &selected.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
    if frame.header.kind != AssignmentJournalEventKindV2::JoinProver {
        return Err(mismatch());
    }
    check_preceding_frame(before, &frame)?;
    let tail = delta.entries.get(usize::try_from(start).map_err(|_| mismatch)?..).ok_or_else(mismatch)?;
    let mut account = None;
    let mut bound = false;
    for (i, entry) in tail.iter().take(7).enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(new) } = entry else {
            return Err(mismatch());
        };
        if key.len() > misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES {
            return Err(mismatch());
        }
        let address = (KERNEL_AUX_TABLE, key.clone());
        if before.get(&address) != old.as_ref() {
            return Err(mismatch());
        }
        let current = || after.get(&address).ok_or_else(mismatch);
        match key_kind(key)? {
            NativeRowKey::Assignment(_) if i < 4 => {}
            NativeRowKey::AssignmentRole { .. } if i < 4 => {
                let NativeRowBody::AssignmentRole(mut role) = native(key, current()?)? else { return Err(mismatch()) };
                // Only the incoming role may have retired in the meantime.
                if old.is_none() {
                    role.retired = false;
                }
                if native(key, new)? != NativeRowBody::AssignmentRole(role) {
                    return Err(mismatch());
                }
            }
            NativeRowKey::AssignmentProverFunding { .. } if i < 4 => {
                let NativeRowBody::AssignmentProverFunding(f) = native(key, new)? else { return Err(mismatch()) };
                let NativeRowBody::AssignmentProverFunding(now) = native(key, current()?)? else { return Err(mismatch()) };
                let live = retained_join(&f, now)?;
                account = Some((f, live));
            }
            NativeRowKey::FundingRelayCustody { funding, purpose: purpose @ RelayFundingPurposeV2::ProverJoin } if i == 4 => {
                let (f, live) = account.as_ref().ok_or_else(mismatch)?;
                let read = |kind: NativeRowKey| {
                    let k = (KERNEL_AUX_TABLE, kind.encode());
                    native(&k.1, before.get(&k).ok_or_else(mismatch)?)
                };
                let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(frame.header.assignment))? else {
                    return Err(mismatch());
                };
                let NativeRowBody::FundingRelayAuthorization(auth) =
                    read(NativeRowKey::FundingRelayAuthorization { funding, purpose })?
                else {
                    return Err(mismatch());
                };
                let NativeRowBody::FundingRelayCustody(mut custody) = native(key, new)? else { return Err(mismatch()) };
                // A cold row scan can only prove coverage past retention.
                // Here the original Open owns the exact refund deadline.
                let end = open.filter(|o| o.material() == a.admission_material).ok_or_else(mismatch)?.refund_before;
                crate::palw_state_v2::check_bound_join_relay_v2(&a, f, &auth, &custody, Some(end)).map_err(|_| mismatch())?;
                custody.binding = None;
                if native(key, old.as_deref().ok_or_else(mismatch)?)? != NativeRowBody::FundingRelayCustody(custody) {
                    return Err(mismatch());
                }
                retained_relay(before, after, funding, purpose, new, *live)?;
                bound = true;
            }
            NativeRowKey::AssignmentJournalFrame { .. } if i == 4 + usize::from(bound) => {
                if current()? != new || native(key, new)? != NativeRowBody::AssignmentJournalFrame(frame) {
                    return Err(mismatch());
                }
            }
            NativeRowKey::AssignmentJournalHead(id) if id == frame.header.assignment && i == 5 + usize::from(bound) => {
                if bound != open.is_some() {
                    return Err(mismatch());
                }
                check_selected_entries(prefix, delta.point, &tail[..=i])?;
                let (f, _) = account.ok_or_else(mismatch)?;
                return Ok(f);
            }
            _ => return Err(mismatch()),
        }
    }
    Err(mismatch())
}

impl AssignmentControlBoundaryV2 {
    /// A selected role and an unspent coin cannot substitute for the
    /// original Full transaction and its accepted handover.
    pub fn check_archived_join_v2(
        &self,
        states: (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        (frame, open): (AssignmentJournalFrameRow, Option<AssignmentRelayOpenV2>),
        tx: &Transaction,
        populated: &[crate::tx::UtxoEntry],
        floor: u64,
    ) -> Result<(), PalwStateV2Error> {
        self.check_populated_data(tx, populated, self.fee).map_err(|_| mismatch())?;
        if self.origin != frame.header.origin || self.assignment != frame.header.assignment {
            return Err(mismatch());
        }
        let funds = join_image(states, delta, self.before_delta_end, frame, open)?;
        if crate::palw_state_v2::positive_assignment::eligible_role_key_v2(states.0, funds.consent.prover, floor)? != &funds.payer_key
        {
            return Err(mismatch());
        }
        crate::palw_positive_assignment_funds_v2::matches_join_funding_tx_v2(&funds, tx).then_some(()).ok_or_else(mismatch)
    }

    /// Preserve the A-only entry point. The common walk below verifies that
    /// this first marker/receipt pair and every further row share the debit.
    pub fn check_archived_poster_debit_v2(
        &self,
        states: (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        frame: AssignmentJournalFrameRow,
        tx: &Transaction,
        populated: &[crate::tx::UtxoEntry],
        result_prefix: Option<&PalwChainStateV2>,
    ) -> Result<(), PalwStateV2Error> {
        let index = usize::try_from(self.before_delta_end).ok().and_then(|n| n.checked_add(1)).ok_or_else(mismatch)?;
        let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, new: Some(raw), .. }) = delta.entries.get(index)
        else {
            return Err(mismatch());
        };
        let NativeRowBody::AssignmentSettlement(row) = native(key, raw)? else { return Err(mismatch()) };
        if row.funding != AssignmentSettlementFundingV2::Poster {
            return Err(mismatch());
        }
        self.check_archived_assignment_debit_v2(states, delta, (frame, None), tx, populated, result_prefix)
    }

    // Reopen exactly one writer interval. A close creates the evidence for
    // a later return but cannot stand in for that return or spend a coin.
    fn financial_interval<'a>(
        &self,
        (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
        delta: &'a PalwStateDeltaV2,
        frame: AssignmentJournalFrameRow,
    ) -> Result<&'a [PalwDeltaEntryV2], PalwStateV2Error> {
        if self.origin != frame.header.origin || self.assignment != frame.header.assignment {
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
        visit_entries(Some(prefix), delta.point, entries, |start, end| {
            if start != 0 || end != entries.len() || seen {
                return Err(mismatch());
            }
            seen = true;
            Ok(())
        })?;
        let [.., journal, _] = entries else { return Err(mismatch()) };
        let PalwDeltaEntryV2::KernelRouteRow { key, new: Some(bytes), .. } = journal else { return Err(mismatch()) };
        if !seen
            || native(key, bytes)? != NativeRowBody::AssignmentJournalFrame(frame)
            || selected.kernel_route_state_v1().ok_or_else(mismatch)?.aux.get(&(KERNEL_AUX_TABLE, key.clone())) != Some(bytes)
        {
            return Err(mismatch());
        }
        Ok(entries)
    }

    pub fn check_archived_assignment_close_v2(
        &self,
        (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        frame: AssignmentJournalFrameRow,
    ) -> Result<(), PalwStateV2Error> {
        use crate::palw_positive_assignment_funds_v2::{assignment_tx_precedes_v2, unused_return_complete_v2};
        if !matches!(frame.header.kind, AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire) {
            return Err(mismatch());
        }
        let entries = self.financial_interval((prefix, selected), delta, frame)?;
        let [PalwDeltaEntryV2::KernelRouteRow { key, new: Some(raw), .. }, _, _] = entries else { return Err(mismatch()) };
        let NativeRowBody::Assignment(mut expected) = native(key, raw)? else { return Err(mismatch()) };
        let rows = PositiveRowsV2::new(selected);
        let used = NativeRowKey::AssignmentUse(self.assignment);
        if PositiveRowsV2::new(prefix).read(used).map_err(|_| mismatch())?.is_some()
            || rows.read(used).map_err(|_| mismatch())?.is_some()
        {
            return Err(mismatch());
        }
        let Some(NativeRowBody::Assignment(now)) =
            rows.read(NativeRowKey::Assignment(self.assignment)).map_err(|_| mismatch())?.map(|r| r.body)
        else {
            return Err(mismatch());
        };
        // A Cancel or Expire never moves A. Only the subsequent r1
        // refund can replace the coin. It preserves both protected legs.
        let account = |reader: &PositiveRowsV2<'_>| {
            let key = NativeRowKey::AssignmentFunding(self.assignment);
            let Some(NativeRowBody::AssignmentFunding(f)) = reader.read(key).map_err(|_| mismatch())?.map(|r| r.body) else {
                return Err(mismatch());
            };
            Ok(f)
        };
        let before = account(&PositiveRowsV2::new(prefix))?;
        let current = account(&rows)?;
        if now.last_event == self.origin {
            if before != current {
                return Err(mismatch());
            }
        } else {
            if !assignment_tx_precedes_v2(self.origin, now.last_event)
                || !AssignmentFundingProjectionV2::at_open(&before)
                || !AssignmentFundingProjectionV2::retained_poster_history_v2(&before, &current)
                || current.last_settlement.map(|m| m.origin) != Some(now.last_event)
                || !unused_return_complete_v2(&current)
                || before.earned_service_due != current.earned_service_due
                || before.liability_floor != current.liability_floor
            {
                return Err(mismatch());
            }
            expected.last_event = now.last_event;
        }
        (now == expected).then_some(()).ok_or_else(mismatch)
    }

    /// Reopen the actual locked input and outputs of one A or J event.
    /// J has only service payments and one mandatory continuation. Neither
    /// the retained delta nor its R2 authorizes a new carrier.
    pub fn check_archived_assignment_debit_v2(
        &self,
        states: (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        control: (AssignmentJournalFrameRow, Option<AssignmentRelayOpenV2>),
        tx: &Transaction,
        populated: &[crate::tx::UtxoEntry],
        result_prefix: Option<&PalwChainStateV2>,
    ) -> Result<(), PalwStateV2Error> {
        self.archived_assignment_projection_v2(states, delta, control, tx, populated, result_prefix).map(|_| ())
    }

    /// Keep only the monetary fields of the verified post-image. The
    /// accepted delta and its signatures can then be released as usual.
    pub fn archived_assignment_projection_v2(
        &self,
        (prefix, selected): (&PalwChainStateV2, &PalwChainStateV2),
        delta: &PalwStateDeltaV2,
        (frame, open): (AssignmentJournalFrameRow, Option<AssignmentRelayOpenV2>),
        tx: &Transaction,
        populated: &[crate::tx::UtxoEntry],
        result_prefix: Option<&PalwChainStateV2>,
    ) -> Result<Option<AssignmentFundingProjectionV2>, PalwStateV2Error> {
        self.check_populated_data(tx, populated, self.fee).map_err(|_| mismatch())?;
        if frame.header.kind != AssignmentJournalEventKindV2::Settlement {
            return Err(mismatch());
        }
        let entries = self.financial_interval((prefix, selected), delta, frame)?;
        let [.., funding, _, _, _] = entries else { return Err(mismatch()) };
        let PalwDeltaEntryV2::KernelRouteRow { key, old: Some(old), new: Some(new), .. } = funding else { return Err(mismatch()) };
        let (payer, current, created, amount, successor, remaining, poster) = match (native(key, old)?, native(key, new)?) {
            (NativeRowBody::AssignmentFunding(before), NativeRowBody::AssignmentFunding(after)) => (
                before.authorization.refund_payload,
                before.current_outpoint,
                before.last_settlement.map_or(before.funding_origin, |s| s.origin),
                before.remaining(),
                after.current_outpoint,
                after.remaining(),
                Some(AssignmentFundingProjectionV2::from(&after)),
            ),
            (NativeRowBody::AssignmentProverFunding(before), NativeRowBody::AssignmentProverFunding(after)) => {
                let [.., binding, _, _, _, _] = entries else { return Err(mismatch()) };
                let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(pending), new: Some(bound) } = binding
                else {
                    return Err(mismatch());
                };
                let aux = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
                crate::palw_positive_rows_v2::restore::check_replayed_custody_v2(
                    aux,
                    key,
                    Some(pending),
                    bound,
                    Some(open.ok_or_else(mismatch)?),
                )
                .map_err(|_| mismatch())?;
                (
                    Digest(kaspa_hashes::blake2b_512_address_payload(&before.payer_key).as_bytes()),
                    before.current_outpoint,
                    before.last_settlement.map_or(before.funding_origin, |s| s.origin),
                    before.remaining(),
                    after.current_outpoint,
                    after.remaining(),
                    None,
                )
            }
            _ => return Err(mismatch()),
        };
        let current = native_assignment_outpoint_v2(current.ok_or_else(mismatch)?);
        if !conditional::locked_input(tx, populated, current, created, amount.map_err(|_| mismatch())?, &payer.0) {
            return Err(mismatch());
        }
        let mut burned = 0u64;
        let mut returned = 0u64;
        let mut spend = conditional::Spend::new(tx);
        let mut first_service = None;
        receipts::posted(tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(mismatch)?, entries, |a, row| {
            use AssignmentSettlementLegV2 as Leg;
            if matches!(row.funding, AssignmentSettlementFundingV2::Prover(_)) {
                let aux = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
                crate::palw_positive_rows_v2::restore::check_replayed_join_service_v2(aux, &row).map_err(|_| mismatch())?;
            } else if row.leg == Leg::ServiceFee {
                let aux = &prefix.kernel_route_state_v1().ok_or_else(mismatch)?.aux;
                crate::palw_positive_rows_v2::restore::check_replayed_poster_service_v2(aux, &row).map_err(|_| mismatch())?;
                poster::check_prefix(aux, &row, first_service.as_ref())?;
                first_service = Some(row);
            }
            if row.leg == Leg::WorkerPayment {
                let recipient = crate::palw_state_v2::positive_assignment_certification::worker_recipient_at_result_v2(
                    result_prefix.ok_or_else(mismatch)?,
                    a.bundle.terms.worker,
                    &a.worker_key,
                )?;
                if !matches!(a.status, misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2::Consumed { .. })
                    || recipient != row.recipient
                {
                    return Err(mismatch());
                }
            }
            match row.leg {
                Leg::WorkerPayment | Leg::ServiceFee => {
                    spend.pay(&row.recipient.0, row.amount).map_err(|_| mismatch())?;
                }
                Leg::Refund | Leg::CapitalReturn => plus(&mut returned, row.amount)?,
                Leg::Burn => plus(&mut burned, row.amount)?,
            }
            Ok(())
        })?;
        let tail = spend.finish(populated.iter().map(|e| e.amount), &payer.0, returned, burned).map_err(|_| mismatch())?;
        let next = tail
            .continuation
            .map(|index| misaka_palw_positive_contract::rows::NativeOutpoint { transaction: self.origin.carrier_transaction, index });
        prefix.check_assignment_debit_points_v2(tx, next)?;
        if successor != next || remaining.map_err(|_| mismatch())? != tail.continued || tail.gross_fee != self.fee {
            return Err(mismatch());
        }
        Ok(poster)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
    use crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable;

    #[test]
    fn retired_service_uses_the_shared_numeric_tail_across_interleaved_accounts() {
        // The actual worker can have an A and many J. The first gap
        // comes from accepted controls, never from a dense Join number.
        for n in [0, 1, 2, 255, 256, 257, 65536] {
            let mut reads = 0;
            let ordinal = first_service_ordinal(32768, |i| {
                reads += 1;
                i < n
            });
            assert_eq!(ordinal, Some(n));
            assert!(reads <= 18);
        }
        assert!(first_service_ordinal(2, |_| true).is_none());
        assert!(first_service_ordinal(u64::MAX, |_| false).is_none());
    }

    #[test]
    fn poster_relay_follows_open_and_the_actual_debit_not_a_later_control_at_the_same_daa() {
        use misaka_palw_positive_contract::rows::NativeHash64;
        let (a, original, tx, _) = journal_fixture();
        assert_eq!(poster_relay_cursor(&a, &original, a.origin).unwrap(), original.current_outpoint);
        let paid = AcceptedOrigin {
            accepting_block: NativeHash64([8; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_daa: 20,
            accepted_blue_score: 20,
            ..a.origin
        };
        let mut next = original.clone();
        next.last_settlement = Some(AcceptedMaterial { origin: paid, digest: Digest([4; 64]) });
        next.current_outpoint = Some(NativeOutpoint { transaction: paid.carrier_transaction, index: 1 });
        next.fee.remaining -= 5;
        next.fee.paid += 5;
        next.earned_service_due = 0;
        let later = AcceptedOrigin { accepted_tx_ordinal: paid.accepted_tx_ordinal + 1, ..paid };
        assert!(poster_progress(&original, &next));
        assert_eq!(poster_relay_cursor(&a, &next, paid).unwrap(), next.current_outpoint);
        for stale in [a.origin, later, AcceptedOrigin { accepting_block: NativeHash64([9; 64]), ..paid }] {
            assert!(poster_relay_cursor(&a, &next, stale).is_err());
        }
        next.current_outpoint = None;
        assert!(poster_relay_cursor(&a, &next, paid).is_err());
        for leg in [&mut next.worker, &mut next.fee, &mut next.capital, &mut next.surplus] {
            leg.refunded = leg.remaining;
            leg.remaining = 0;
        }
        next.worker_reserve = 0;
        next.liability_floor = 0;
        assert_eq!(poster_relay_cursor(&a, &next, paid).unwrap(), None);
        assert!(poster_relay_cursor(&a, &next, later).is_err());
        next.reservation.digest.0[0] ^= 1;
        assert!(poster_relay_cursor(&a, &next, paid).is_err());
    }

    #[test]
    fn selected_rotation_requires_the_literal_authorization_and_bound_image_until_spent() {
        let (_, f, _, _) = journal_fixture();
        let funding = f.original_outpoint;
        for purpose in [RelayFundingPurposeV2::PosterA, RelayFundingPurposeV2::CaseC] {
            let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode());
            let custody = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode());
            let prefix = Aux::from([(auth.clone(), vec![1]), (custody.clone(), vec![2])]);
            let mut selected = prefix.clone();
            let check = |tip: &Aux, live| retained_relay(&prefix, tip, funding, purpose, &[3], live);
            assert!(check(&selected, true).is_err());
            selected.insert(custody.clone(), vec![3]);
            check(&selected, true).unwrap();
            selected.insert(auth.clone(), vec![4]);
            assert!(matches!(check(&selected, false), Err(PalwStateV2Error::DeltaMismatch(_))));
            selected.remove(&auth);
            assert!(matches!(check(&selected, false), Err(PalwStateV2Error::NativeContextUnavailable(HistoryUnavailable))));
            selected.remove(&custody);
            check(&selected, false).unwrap();
            assert!(matches!(check(&selected, true), Err(PalwStateV2Error::NativeContextUnavailable(HistoryUnavailable))));
            assert!(retained_relay(&selected, &selected, funding, purpose, &[3], false).is_err());
        }
    }
}
