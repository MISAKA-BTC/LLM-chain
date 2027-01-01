//! Selected-history owner for a first, unconsumed A return. No decision,
//! amount, status, payout key or time is supplied by the op12 caller.
use super::*;
use crate::{
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_positive_assignment_funds_v2::{
        AssignmentFundingProjectionV2, AssignmentSpendPlanV2, qualify_unconsumed_assignment_refund_v2,
    },
    palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeOperationV2 as O, decode_assignment_body_v2, scan_assignment_body_v2,
    },
    tx::Transaction,
};
use misaka_palw_positive_contract::assignment::journal::AssignmentJournalRecordViewV2;

/// Reopen a primary operation at its actual pre-event root. The journal
/// payload includes the populated input commitment, not just the signed
/// transaction body. Both the legacy and full close use this comparison.
pub(in crate::palw_state_v2) fn reopen_control(
    record: &NativeCommittedAssignmentRecordV2,
    id: AssignmentId,
    ordinal: u64,
    max: u64,
) -> Result<(AssignmentJournalRecordViewV2<'_>, &[u8]), PalwStateV2Error> {
    use misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2;
    let extent = max.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64).ok_or_else(missing_assignment_history)?;
    let view = AssignmentJournalRecordViewV2::decode(record.raw(), extent).map_err(refusal)?;
    let frame = view.frame();
    let (boundary, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&view, max).map_err(refusal)?;
    let c = record.carriage();
    let prefix = c.prefix_state().map_err(|_| missing_assignment_history())?;
    let tx = c.transaction();
    if frame.header.ordinal != ordinal
        || boundary.origin != c.origin()
        || boundary.origin.event_ordinal != 0
        || boundary.assignment != id
        || boundary.pre_event_root.0 != prefix.state_root().as_bytes()
        || boundary.selected_parent.0 != c.selected_parent().as_bytes()
        || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.payload.strip_prefix(&[1, 0, 176]) != Some(body)
    {
        return Err(refusal("Assignment control differs from the original carrier"));
    }
    boundary.check_populated_data(tx, c.entries(), c.fee()).map_err(refusal)?;
    Ok((view, body))
}

/// Rebuild the join against the prefix immediately before F. A matching
/// present-day key, changed R, or equal balance on another output is not
/// evidence of the original consent. This read cannot create a role or
/// authorize a payment, including when the role has since retired.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_join_carriage(
    rules: &NativeAssignmentRulesV2,
    rows: &PositiveRowsV2<'_>,
    prefix: &PalwChainStateV2,
    a: &AssignmentRow,
    role: &AssignmentRoleRow,
    installed: &AssignmentProverFundingRow,
    tx: &Transaction,
    available: u64,
    check_paid: impl FnOnce(&AssignmentProverFundingRow, u64) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    use super::super::positive_assignment_funds::successor::{join_capital_links, join_refund_before};
    use crate::palw_positive_funding_relay_v2::{FundingRelayBodyErrorV2, verify_funding_relay_package_signatures_v2};
    let require_relay = rules.funding_relay_profile().requires_relay();
    let before = PositiveRowsV2::new(prefix);
    let key = NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover: role.bond };
    let Some(NativeRowBody::AssignmentProverFunding(f)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
        return Err(missing_assignment_history());
    };
    super::super::positive_assignment_funds::settlement::archive::retained_join(installed, f.clone())?;
    let funding = f.original_outpoint;
    let purpose = RelayFundingPurposeV2::ProverJoin;
    if before.read(key).map_err(refusal)?.is_some()
        || prefix.bond(&native_bond(role.bond)).is_none_or(|b| b.pubkey.as_slice() != role.key.as_slice())
        || !crate::palw_positive_assignment_funds_v2::matches_join_funding_tx_v2(&f, tx)
        || (require_relay && f.last_settlement.is_none() && f.current_outpoint != Some(funding))
    {
        return Err(refusal("personal funding or registered key differs at join"));
    }
    if !require_relay {
        return crate::palw_positive_assignment_funds_v2::check_join_owner_v2(a, role, &f).map_err(refusal);
    }
    let end = join_refund_before(
        a.source_consent.budget.retention_until,
        rules.assignment_policy().refund_window_daa,
        a.bundle.terms.reserve_until_daa,
    )
    .ok_or_else(missing_assignment_history)?;
    // Signature ownership stays with the complete archived packages:
    // every rotation below and the initial pair at F, even after retirement.
    join_capital_links(rows, a, end, role, &f).ok_or_else(missing_assignment_history)?;
    if f.last_settlement.is_some() {
        check_paid(&f, end)?;
    }
    let auth_key = NativeRowKey::FundingRelayAuthorization { funding, purpose };
    let custody_key = NativeRowKey::FundingRelayCustody { funding, purpose };
    let prior = before.read(auth_key).map_err(refusal)?.ok_or_else(missing_assignment_history)?;
    if Some(&prior.body) != rows.read(auth_key).map_err(refusal)?.as_ref().map(|v| &v.body) {
        return Err(refusal("join relay authorization changed after registration"));
    }
    let NativeRowBody::FundingRelayAuthorization(auth) = prior.body else { return Err(missing_assignment_history()) };
    let Some(NativeRowBody::FundingRelayCustody(pending)) = before.read(custody_key).map_err(refusal)?.map(|v| v.body) else {
        return Err(missing_assignment_history());
    };
    let Some(NativeRowBody::FundingRelayCustody(mut bound)) = rows.read(custody_key).map_err(refusal)?.map(|v| v.body) else {
        return Err(missing_assignment_history());
    };
    if bound.binding.take().is_none() || bound != pending {
        return Err(refusal("join lost its pending personal relay or reused an occupied binding"));
    }
    let body = pending.registration_body(&auth);
    verify_funding_relay_package_signatures_v2(&body, &role.key, auth.quote.usage.heap_bytes.min(available)).map_err(|err| match err {
        FundingRelayBodyErrorV2::Contract(_) => missing_assignment_history(),
        FundingRelayBodyErrorV2::Native(why) => PalwStateV2Error::NativeResource(why),
    })
}

// Only a local compare-and-swap image. Never persisted, signed or used in
// place of the literal carrier, the original split or the current UTXO.
fn funding_image(row: &AssignmentFundingRow) -> Digest {
    crate::palw_positive_certification_v2::p_hash(b"misaka/positive/assignment/close-local-image/v2", row)
}

pub(super) fn close_status(kind: AssignmentJournalEventKindV2, now: u64, before: u64) -> Result<AssignmentStatusV2, PalwStateV2Error> {
    crate::palw_positive_assignment_funds_v2::unused_close_status_v2(kind, now, before)
        .ok_or_else(|| refusal("not an accepted cancellation or timely expiry"))
}

// The state must be the prefix immediately before this close, including
// on replay after a later bond rotation or retirement.
pub(super) fn authenticate_close(
    prefix: &PalwChainStateV2,
    a: &AssignmentRow,
    f: &AssignmentFundingRow,
    policy: Option<&crate::palw_positive_assignment_resources_v2::AssignmentCancellationPolicyV2>,
    operation: &O,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    match operation {
        O::CancelAssignment { cancellation, poster_signature, worker_signature } => {
            let policy = policy.ok_or_else(missing_assignment_history)?;
            policy.validate().map_err(refusal)?;
            if policy.id() != a.bundle.cancellation_policy {
                return Err(refusal("original cancellation scope"));
            }
            let terms = &a.bundle.terms;
            if prefix.bond(&native_bond(terms.poster)).is_none_or(|bond| bond.pubkey.as_slice() != f.payer_key)
                || prefix.bond(&native_bond(terms.worker)).is_none_or(|bond| bond.pubkey.as_slice() != a.worker_key)
            {
                return Err(refusal("cancellation lacks its original registered roles"));
            }
            cancellation.authenticate_poster(&a.bundle, &f.payer_key, poster_signature, now).map_err(refusal)?;
            cancellation.authenticate_worker(&a.bundle, &a.worker_key, worker_signature, now).map_err(refusal)
        }
        O::ExpireAssignment { assignment } if *assignment == a.id() => Ok(()),
        _ => Err(refusal("terminal control does not close this Assignment")),
    }
}

// The original unused-return path accepts no earlier spend and produces
// at most one worker refund and one surplus refund. Read only one key
// beyond that bound, including alternate parties, funding accounts and legs.
fn exact_unused_payment_count(state: &PalwChainStateV2, id: AssignmentId, expected: usize) -> Result<(), PalwStateV2Error> {
    let route = state.kernel_route_state_v1().ok_or_else(missing_assignment_history)?;
    let prefix = super::super::positive_assignment_funds::settlement_prefix(id);
    if expected > 2
        || route
            .aux
            .range((KERNEL_AUX_TABLE, prefix.clone())..)
            .take_while(|((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(&prefix))
            .take(expected + 1)
            .count()
            != expected
    {
        return Err(refusal("unexpected settlement before or alongside first unused return"));
    }
    Ok(())
}

/// Read-only split at a selected state. Neither the present UTXO nor
/// the original signed controls are authenticated by this projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnusedAssignmentRefundQuoteV2 {
    pub assignment: AssignmentId,
    pub status: AssignmentStatusV2,
    pub debit: crate::tx::TransactionOutpoint,
    pub recipient: crate::Hash64,
    pub worker: u64,
    pub surplus: u64,
    pub returned: u64,
    pub continued: u64,
    pub before_daa: u64,
    pub receipt: misaka_palw_positive_contract::rows::AcceptedMaterial,
}

impl PalwChainStateV2 {
    /// Preflight only. Use the same lookup budget and retained / pending
    /// limits as a first poster continuation at this selected prefix.
    /// The accepting writer rechecks occupancy and the actual admission.
    pub fn check_poster_registration_room_v2(
        &self,
        daa: u64,
        terms: &FundingRelayTermsV2,
        fence: &crate::config::params::PositiveFundingRelayFenceV2,
    ) -> Result<(), PalwStateV2Error> {
        use RelayFundingPurposeV2::{CaseC, PosterA, ProverJoin};
        fence.policy.check_terms(terms, daa).map_err(refusal)?;
        let RelayTargetV2::Continuation { predecessor, .. } = terms.target else {
            return Err(refusal("poster registration must extend an existing deposit"));
        };
        if terms.funding_purpose != PosterA {
            return Err(refusal("not a poster registration"));
        }
        let mut budget = FundingRelayAuxScanBudgetV2::new(&fence.physical).map_err(refusal)?;
        let funding = terms.funding_outpoint;
        for purpose in [PosterA, CaseC, ProverJoin] {
            for key in
                [NativeRowKey::FundingRelayAuthorization { funding, purpose }, NativeRowKey::FundingRelayCustody { funding, purpose }]
            {
                if self.read_relay_occupancy_row_v2(key, &mut budget)?.is_some() {
                    return Err(refusal("successor funding already reserved"));
                }
            }
        }
        // Include the original reads charged before the native slot scan.
        let assignment = terms.assignment;
        for key in [
            NativeRowKey::Assignment(assignment),
            NativeRowKey::AssignmentJournalFrame { assignment, ordinal: 0 },
            NativeRowKey::AssignmentFunding(assignment),
            NativeRowKey::FundingRelayAuthorization { funding: predecessor, purpose: PosterA },
            NativeRowKey::FundingRelayCustody { funding: predecessor, purpose: PosterA },
        ] {
            if self.read_relay_occupancy_row_v2(key, &mut budget)?.is_none() {
                return Err(missing_assignment_history());
            }
        }
        self.check_initial_relay_slots_v2(daa, terms, &fence.policy, &mut budget)
    }

    /// Standalone op14 has no authorized escrow input. Check input zero
    /// too, unlike the partial debit where it is the original locked coin.
    pub fn check_assignment_registration_input_v2(&self, point: crate::tx::TransactionOutpoint) -> Result<(), PalwStateV2Error> {
        self.require_free_assignment_points_v2(std::iter::once(point))
    }
}

impl UnusedAssignmentRefundQuoteV2 {
    /// Reconcile an observed first return with its pre-spend account.
    /// This is not admission. The caller must also authenticate the signed
    /// carrier at the returned position and the selected parent state.
    pub fn posted_return(
        &self,
        state: &PalwChainStateV2,
        before: &crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
        tx: &Transaction,
        entries: &[crate::tx::UtxoEntry; 2],
        fee: u64,
    ) -> Result<AcceptedOrigin, PalwStateV2Error> {
        let rows = PositiveRowsV2::new(state);
        let current = rows.assignment(self.assignment).map_err(refusal)?;
        let last = current.funding.last_settlement.ok_or_else(missing_assignment_history)?;
        let journal = &before.journal;
        let read = |ordinal| {
            let key = NativeRowKey::AssignmentJournalFrame { assignment: self.assignment, ordinal };
            let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
                return Err(missing_assignment_history());
            };
            Ok(frame)
        };
        let closed = read(journal.next_ordinal.checked_sub(1).ok_or_else(missing_assignment_history)?)?;
        closed.validate_shape().map_err(refusal)?;
        let frame = read(journal.next_ordinal)?;
        let mut expected = before.assignment.clone();
        expected.last_event = last.origin;
        let f = &before.funding;
        if before.use_row.is_some()
            || current.use_row.is_some()
            || expected != current.assignment
            || expected.status != self.status
            || !AssignmentFundingProjectionV2::at_open(f)
            || self.debit != crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2(f.original_outpoint)
            || self.worker != f.worker.remaining
            || self.surplus != f.surplus.remaining
            || self.recipient.as_bytes() != f.authorization.refund_payload.0
            || before.assignment.last_event != journal.origin
            || self.receipt.origin != journal.origin
            || self.receipt != closed.payload
            || closed.header.id() != journal.last_frame
            || close_status(closed.header.kind, closed.header.origin.accepted_daa, expected.bundle.terms.result_before_daa)?
                != self.status
            || frame.header.kind != AssignmentJournalEventKindV2::Settlement
            || frame.payload != last
            || frame.append_to(Some(journal), self.before_daa).map_err(refusal)? != current.journal
            || last.origin.carrier_transaction.0 != tx.id().as_bytes()
            || last.origin.event_ordinal != 0
            || self.partial_payload()? != tx.payload
        {
            return Err(refusal("selected payment changed the unused return or its close"));
        }
        super::super::positive_assignment_funds::check_partial_window_v2(self.receipt, last.origin.accepted_daa, self.before_daa)?;
        // Bound the comparison to the observed record and journal length.
        // Only the native writer may apply the original admission limits.
        let plan = qualify_unconsumed_assignment_refund_v2(
            f.clone(),
            self.receipt,
            tx,
            &[entries[0].amount, entries[1].amount],
            last.origin.accepted_daa,
            u64::from(frame.header.payload_bytes),
            u32::try_from(current.journal.next_ordinal).map_err(refusal)?,
        )
        .map_err(refusal)?;
        plan.check_populated_debit_v2(tx, entries, fee).map_err(refusal)?;
        if plan.returned_now != self.returned
            || plan.continued_now != self.continued
            || plan.project_funding_v2(last).map_err(refusal)? != current.funding
        {
            return Err(refusal("selected refund or its protected continuation differs"));
        }
        check_return_postings(state, &plan, last)?;
        Ok(last.origin)
    }

    /// Cooperative return only. The accepted close is the sole receipt.
    /// This can never be the empty Full carrier signed by the relay.
    pub fn partial_payload(&self) -> Result<Vec<u8>, PalwStateV2Error> {
        use crate::palw_positive_court_v2::coordinator::assignment_body::PositiveAssignmentNativeBodyV2;
        let body = PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: O::SettleAssignment { assignment: self.assignment, case: None, receipts: vec![self.receipt] },
        };
        let mut payload = vec![1, 0, 176];
        borsh::to_writer(&mut payload, &body).map_err(refusal)?;
        Ok(payload)
    }

    /// Validate a client draft against this exact selected prefix. This
    /// checks the refund and the retained coin, never grants a signature,
    /// replaces the original control replay or presumes R2 is registered.
    pub fn check_draft(
        &self,
        state: &PalwChainStateV2,
        now: u64,
        tx: &Transaction,
        entries: &[crate::tx::UtxoEntry; 2],
        fee: u64,
    ) -> Result<NativeOutpoint, PalwStateV2Error> {
        use crate::{mldsa87_primitives::p2pkh_mldsa87_payload, palw_native_settlement_v1::conditional};
        if self.continued == 0
            || fee == 0
            || !tx.id_is_current()
            || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.payload != self.partial_payload()?
            || *self != unused_assignment_refund_quote_v2(state, self.assignment, now)?
        {
            return Err(refusal("draft is not the selected cooperative return with a continuation"));
        }
        let funding = PositiveRowsV2::new(state).assignment(self.assignment).map_err(refusal)?.funding;
        let owner = self.recipient.as_bytes();
        if !conditional::locked_input(tx, entries, self.debit, funding.funding_origin, funding.initial_locked, &owner)
            || p2pkh_mldsa87_payload(&entries[1].script_public_key) != Some(self.recipient)
        {
            return Err(refusal("draft requires the original poster coin and a separate owner fee coin"));
        }
        let tail = conditional::Spend::new(tx).finish(entries.iter().map(|e| e.amount), &owner, self.returned, 0).map_err(refusal)?;
        if tail.continued != self.continued
            || tail.continuation != Some(1)
            || tail.external_fee != fee
            || tx.outputs.len() > 3
            || tx.outputs.get(2).is_some_and(|change| change.script_public_key != entries[1].script_public_key)
        {
            return Err(refusal("poster refund, continuation or external change differs"));
        }
        let next = NativeOutpoint { transaction: misaka_palw_positive_contract::rows::NativeHash64(tx.id().as_bytes()), index: 1 };
        state.check_assignment_debit_points_v2(tx, Some(next))?;
        Ok(next)
    }
}

fn check_return_postings(
    state: &PalwChainStateV2,
    plan: &AssignmentSpendPlanV2,
    last: misaka_palw_positive_contract::rows::AcceptedMaterial,
) -> Result<(), PalwStateV2Error> {
    let rows = PositiveRowsV2::new(state);
    let id = plan.old.assignment;
    // In this journal the first return follows only Open, joins and
    // Cancel/Expire. Worker and surplus share one output but must keep
    // separate, consecutive row identities and distinct once markers.
    let route = state.kernel_route_state_v1().ok_or_else(missing_assignment_history)?;
    exact_unused_payment_count(state, id, plan.authorization.dues.len())?;
    for (ordinal, due) in plan.authorization.dues.iter().enumerate() {
        let key = NativeRowKey::AssignmentSettlement { assignment: id, leg: due.kind, party: due.party, ordinal: ordinal as u64 };
        let Some(NativeRowBody::AssignmentSettlement(payment)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
            return Err(missing_assignment_history());
        };
        let once = due.obligation(&plan.old)?;
        if payment.funding != AssignmentSettlementFundingV2::Poster
            || payment.assignment != id
            || payment.ordinal != ordinal as u64
            || payment.leg != due.kind
            || payment.party != due.party
            || payment.once.origin != last.origin
            || payment.origin != last.origin
            || payment.amount != due.amount
            || payment.recipient != due.recipient
            || payment.receipt != due.receipt
            || Some(payment.debit) != plan.old.current_outpoint
            || payment.once.digest.0 != once.id_v1()
        {
            return Err(refusal("unused return does not match the original payment ordinal"));
        }
        super::super::positive_assignment_funds::validate_assignment_once_reference_v2(&route.aux, &payment).map_err(refusal)?;
    }
    Ok(())
}

fn check_first_return(
    state: &PalwChainStateV2,
    f: &AssignmentFundingRow,
    receipt: misaka_palw_positive_contract::rows::AcceptedMaterial,
) -> Result<u64, PalwStateV2Error> {
    use crate::{palw_positive_assignment_funds_v2::poster_return_dues_v2, palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_TABLE_V1};
    // The r1 first-return prefix admits only Open, joins and the
    // decision. No intervening A service or release writer is present.
    if !AssignmentFundingProjectionV2::at_open(f)
        || f.remaining().map_err(refusal)? != f.initial_locked
        || kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes() != f.authorization.refund_payload.0
    {
        return Err(refusal("unused return is not the intact original poster account"));
    }
    exact_unused_payment_count(state, f.assignment, 0)?;
    let route = state.kernel_route_state_v1().ok_or_else(missing_assignment_history)?;
    let mut total = 0u64;
    for due in poster_return_dues_v2(f, receipt) {
        let key = due.obligation(f)?.id_v1();
        if route.aux.contains_key(&(PALW_SETTLEMENT_ONCE_TABLE_V1, key.to_vec())) {
            return Err(refusal("unused return already has a consumed tranche"));
        }
        total = total.checked_add(due.amount).ok_or_else(|| refusal("unused return overflow"))?;
    }
    Ok(total)
}

/// Quote only the r1 cooperative return after a selected Cancel/Expire.
/// A clock crossing, a detached close or an empty op12 is not a receipt.
/// Native execution separately replays the signed Open and every control,
/// the relay, resource reservations and the actual locked coin.
pub fn unused_assignment_refund_quote_v2(
    state: &PalwChainStateV2,
    id: AssignmentId,
    now: u64,
) -> Result<UnusedAssignmentRefundQuoteV2, PalwStateV2Error> {
    use crate::{
        palw_positive_assignment_funds_v2::native_assignment_outpoint_v2,
        palw_positive_rows_v2::{PositiveRowErrorV2, assignment::unused_close_frame_v2},
    };
    let rows = PositiveRowsV2::new(state);
    let rooted = rows.assignment(id).map_err(refusal)?;
    let (a, f, head) = (&rooted.assignment, &rooted.funding, rooted.journal);
    let keys = state.kernel_route_state_v1().ok_or_else(missing_assignment_history)?.aux.len();
    let frame = unused_close_frame_v2(&head, a.origin, keys, |ordinal| {
        let key = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal };
        let value = rows.read(key)?.ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
        match value.body {
            NativeRowBody::AssignmentJournalFrame(frame) => Ok(frame),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    })
    .map_err(refusal)?;
    let receipt = frame.payload;
    let before_daa = head.retention_until_daa;
    if rooted.use_row.is_some()
        || head.assignment != id
        || a.last_event != head.origin
        || close_status(frame.header.kind, receipt.origin.accepted_daa, a.bundle.terms.result_before_daa)? != a.status
    {
        return Err(refusal("missing selected unused return boundary"));
    }
    super::super::positive_assignment_funds::check_partial_window_v2(receipt, now, before_daa)?;
    let returned = check_first_return(state, f, receipt)?;
    if returned == 0 {
        return Err(refusal("no unused compensation or surplus to return"));
    }
    let continued = f.initial_locked.checked_sub(returned).ok_or_else(missing_assignment_history)?;
    if f.fee.remaining.checked_add(f.capital.remaining) != Some(continued) {
        return Err(refusal("unused return would release protected capital or fees"));
    }
    Ok(UnusedAssignmentRefundQuoteV2 {
        assignment: id,
        status: a.status,
        debit: native_assignment_outpoint_v2(f.original_outpoint),
        recipient: crate::Hash64::from_bytes(f.authorization.refund_payload.0),
        worker: f.worker.remaining,
        surplus: f.surplus.remaining,
        returned,
        continued,
        before_daa,
        receipt,
    })
}

// The close changes only the status and journal. Later physical debits
// must preserve the source but may legitimately advance the current coin.
fn close_edge(
    current: &crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
    before: &crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
    after: &crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
    previous: AcceptedOrigin,
    frame: AssignmentJournalFrameRow,
) -> bool {
    let a = &current.assignment;
    before.use_row.is_none()
        && after.use_row.is_none()
        && before.journal.origin == previous
        && before.assignment == (AssignmentRow { status: AssignmentStatusV2::Open, last_event: previous, ..a.clone() })
        && after.assignment == (AssignmentRow { last_event: frame.header.origin, ..a.clone() })
        && before.funding == after.funding
        && inventory::same_poster_source_v2(&before.funding, &current.funding)
        && frame.append_to(Some(&before.journal), current.journal.retention_until_daa).ok() == Some(after.journal)
}

impl NativeAssignmentRulesV2 {
    /// VP supplies only previously accepted controls in physical journal
    /// order. Recheck every prefix and the literal closing operation before
    /// making a bounded, ephemeral capability available to the second fold.
    pub fn with_unconsumed_history_v2(
        mut self,
        state: &PalwChainStateV2,
        id: AssignmentId,
        material: &AssignmentAdmissionMaterialV2,
        open: &NativeAcceptedCaseCarriageV2,
        records: &[NativeCommittedAssignmentRecordV2],
    ) -> Result<Self, PalwStateV2Error> {
        let rows = PositiveRowsV2::new(state);
        let rooted = rows.assignment(id).map_err(refusal)?;
        let history = super::super::positive_assignment_funds::terminal::History::unused(state, &rooted, material, open, records)?;
        let records = history.first_return()?;
        let a = &rooted.assignment;
        let f = &rooted.funding;
        let policy = &material.assignment_policy;
        if self != Self::from_original_material_data_v2(a, material).map_err(refusal)?
            || open.transaction().payload.get(..3) != Some(&[1, 0, 176])
        {
            return Err(refusal("unconsumed return differs from original Open, journal or account"));
        }
        let limits = self.body_limits().map_err(refusal)?;
        let (_, joins) =
            TransitionBuilder::assignment_role_accounts_v2_at(state, a, policy.max_role_candidates, policy.max_prover_joins)?;
        inventory::closing_service_v2(state, a, f, material, open)?;
        let terms = &a.bundle.terms;
        if records.len() != joins as usize + 1 {
            return Err(refusal("pre-Case journal includes an unmatched service, use or prior settlement"));
        }
        // One frame per prior op13, followed by the accepted Cancel or
        // Expire. Compare the complete journal with the independent carrier
        // positions before using the resulting role/account snapshot.
        let decision = rows
            .check_assignment_projection_v2(
                &rooted,
                policy,
                material.native_assignment_journal_storage_limit_v2(),
                records.iter().take(joins as usize).map(|r| Some(r.carriage().origin())),
            )
            .map_err(refusal)?
            .ok_or_else(missing_assignment_history)?;
        let mut previous = a.origin;
        let mut incumbent = prover_history::role_at(&rows, id, terms.prover)?;
        let mut tip = None;
        for (index, record) in records.iter().enumerate() {
            let c = record.carriage();
            let prefix = c.prefix_state().map_err(|_| missing_assignment_history())?;
            let before = PositiveRowsV2::new(prefix).assignment(id).map_err(refusal)?;
            let mut expected = a.clone();
            expected.status = AssignmentStatusV2::Open;
            expected.last_event = previous;
            let tx = c.transaction();
            let ordinal = index as u64 + 1;
            let (view, body) = reopen_control(record, id, ordinal, policy.max_frame_bytes)?;
            let frame = view.frame();
            if before.assignment != expected
                || &before.funding != f
                || before.use_row.is_some()
                || before.journal.next_ordinal != ordinal
                || before.journal.origin != previous
                || tip.is_some_and(|t| t != before.journal)
                || rows.read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal }).map_err(refusal)?.map(|v| v.body)
                    != Some(NativeRowBody::AssignmentJournalFrame(frame))
            {
                return Err(refusal("unconsumed control does not extend its accepted prefix"));
            }
            tip = Some(frame.append_to(Some(&before.journal), rooted.journal.retention_until_daa).map_err(refusal)?);
            previous = c.origin();
            let summary = scan_assignment_body_v2(body, limits).map_err(refusal)?;
            let decode_lease = reserve_native_pending_requests_v1(summary.heap)
                .map_err(PalwStateV2Error::NativeResource)?
                .ok_or_else(missing_assignment_history)?;
            let op = decode_assignment_body_v2(body, limits).map_err(refusal)?.operation;
            decode_lease.materialized_v1();
            let replaces = index + 1 < records.len();
            prover_history::check_incumbent(&incumbent, &PositiveRowsV2::new(prefix), c.origin(), replaces)?;
            if replaces {
                let O::JoinAssignmentProver { consent, signature } = op else {
                    return Err(refusal("pre-close control has no original role"));
                };
                let key = NativeRowKey::AssignmentRole { assignment: id, role: AssignmentRoleV2::Prover, bond: consent.prover };
                let Some(NativeRowBody::AssignmentRole(role)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
                    return Err(missing_assignment_history());
                };
                if role.origin != previous
                    || role.authorization != AssignmentRoleAuthorizationV2::Joined(consent)
                    || role.signature != signature
                    || PositiveRowsV2::new(prefix).read(key).map_err(refusal)?.is_some()
                {
                    return Err(refusal("joined role differs from original consent and prefix"));
                }
                super::super::positive_assignment_funds::successor::selected_work(
                    &before.assignment,
                    &consent,
                    self.positive_policy().max_attempts,
                    None,
                    c.origin(),
                    |_| Err(missing_assignment_history()),
                )?;
                // The cooperative profile also needs the original registered
                // key and F output. Only RequiresR has a prior relay pair.
                let after = records[index + 1].carriage().prefix_state().map_err(|_| missing_assignment_history())?;
                let installed = prover_history::installed_join(after, &incumbent, &role, &before.journal, &frame)?;
                check_join_carriage(
                    &self,
                    &rows,
                    prefix,
                    a,
                    &role,
                    &installed,
                    tx,
                    material.assignment_policy.max_heap_bytes,
                    |_, _| Err(refusal("unused first return cannot follow a personal debit")),
                )?;
                incumbent = role;
                continue;
            }
            let now = previous.accepted_daa;
            if decision != frame
                || tip != Some(rooted.journal)
                || close_status(frame.header.kind, now, a.bundle.terms.result_before_daa)? != a.status
            {
                return Err(refusal("close is not the accepted terminal Assignment control"));
            }
            authenticate_close(prefix, a, f, Some(&material.native_preimages.cancellation), &op, now)?;
            check_first_return(state, f, frame.payload)?;
            self.unconsumed_close = Some(CheckedUnconsumedAssignmentCloseV2 {
                assignment: id,
                original: a.admission_material,
                status: a.status,
                receipt: frame.payload,
                journal_tip: rooted.journal.last_frame,
                funding_image: funding_image(f),
                limits,
                max_frame_bytes: policy.max_frame_bytes,
                max_history_frames: policy.max_history_frames,
                history_storage_limit: material.native_assignment_journal_storage_limit_v2(),
            });
        }
        Ok(self)
    }

    /// A signed extended Open may carry earned payments on either side of
    /// the decision. Never issue a legacy first-return capability here.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::palw_state_v2) fn verify_unused_terminal_v2(
        &self,
        state: &PalwChainStateV2,
        current: &crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
        material: &AssignmentAdmissionMaterialV2,
        records: &[NativeCommittedAssignmentRecordV2],
        decision: &AssignmentJournalFrameRow,
        available: u64,
        remaining: &mut u64,
    ) -> Result<(), PalwStateV2Error> {
        let a = &current.assignment;
        let id = a.id();
        let policy = &material.assignment_policy;
        let ordinal = decision.header.ordinal;
        let now = decision.header.origin.accepted_daa;
        if (material.version, material.revision) == (2, 1)
            || self.original_material() != Some(a.admission_material)
            || current.use_row.is_some()
            || current.journal.next_ordinal.checked_sub(1) != u64::try_from(records.len()).ok()
            || current.journal.next_ordinal > u64::from(policy.max_history_frames)
            || decision.header.assignment != id
            || close_status(decision.header.kind, now, a.bundle.terms.result_before_daa)? != a.status
        {
            return Err(refusal("unused terminal decision differs from its original contract"));
        }
        let index = ordinal.checked_sub(1).and_then(|n| usize::try_from(n).ok()).ok_or_else(missing_assignment_history)?;
        let record = records.get(index).ok_or_else(missing_assignment_history)?;
        let work = &material.native_preimages.source_policy.work;
        let signatures = if decision.header.kind == AssignmentJournalEventKindV2::Cancel { 2 } else { 0 };
        let cost = work.court_operation_work(signatures, 13, 0, 0).map_err(refusal)?;
        let wire = work.court_body_work(record.raw().len() as u64).map_err(refusal)?;
        *remaining = remaining.checked_sub(cost).and_then(|n| n.checked_sub(wire)).ok_or_else(missing_assignment_history)?;
        let (view, body) = reopen_control(record, id, ordinal, policy.max_frame_bytes)?;
        let frame = view.frame();
        if frame != *decision {
            return Err(refusal("unused decision differs from selected physical frame"));
        }
        let incumbent = self.replay_prover_tenures_v2(state, a, material, records, None, available, remaining)?;
        let prefix = record.carriage().prefix_state().map_err(|_| missing_assignment_history())?;
        let post = match records.get(index + 1) {
            Some(r) => r.carriage().prefix_state().map_err(|_| missing_assignment_history())?,
            None => state,
        };
        let rows = PositiveRowsV2::new(prefix);
        let next = PositiveRowsV2::new(post);
        let before = rows.assignment(id).map_err(refusal)?;
        let after = next.assignment(id).map_err(refusal)?;
        let previous = index.checked_sub(1).map_or(a.origin, |i| records[i].carriage().origin());
        let key = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal };
        if rows.read(key).map_err(refusal)?.is_some()
            || next.read(key).map_err(refusal)?.map(|r| r.body) != Some(NativeRowBody::AssignmentJournalFrame(frame))
            || !close_edge(current, &before, &after, previous, frame)
        {
            return Err(refusal("unused close changes the accepted source or another control"));
        }
        prover_history::check_incumbent(&incumbent, &rows, decision.header.origin, false)?;
        let limits = self.body_limits().map_err(refusal)?;
        let scan = scan_assignment_body_v2(body, limits).map_err(refusal)?;
        if scan.heap > available {
            return Err(missing_assignment_history());
        }
        let lease = reserve_native_pending_requests_v1(scan.heap)
            .map_err(PalwStateV2Error::NativeResource)?
            .ok_or_else(missing_assignment_history)?;
        let op = decode_assignment_body_v2(body, limits).map_err(refusal)?.operation;
        lease.materialized_v1();
        authenticate_close(prefix, a, &before.funding, Some(&material.native_preimages.cancellation), &op, now)
    }

    /// Re-open an unused Assignment for the all-account comparison. A
    /// partial return is replayed at its actual predecessor. Never make the
    /// resulting first-return capability available for a second spend.
    pub(in crate::palw_state_v2) fn verify_unused_close_v2(
        self,
        state: &PalwChainStateV2,
        id: AssignmentId,
        material: &AssignmentAdmissionMaterialV2,
        open: &NativeAcceptedCaseCarriageV2,
        records: &[NativeCommittedAssignmentRecordV2],
    ) -> Result<(), PalwStateV2Error> {
        let rows = PositiveRowsV2::new(state);
        let current = rows.assignment(id).map_err(refusal)?;
        let history = super::super::positive_assignment_funds::terminal::History::unused(state, &current, material, open, records)?;
        let Some(last) = current.funding.last_settlement else {
            return self.with_unconsumed_history_v2(state, id, material, open, history.first_return()?).map(|_| ());
        };
        let (spend, controls) = records.split_last().ok_or_else(missing_assignment_history)?;
        let carrier = spend.carriage();
        let prefix = carrier.prefix_state().map_err(|_| missing_assignment_history())?;
        let former = PositiveRowsV2::new(prefix).assignment(id).map_err(refusal)?;
        let checked = self.with_unconsumed_history_v2(prefix, id, material, open, controls)?;
        let mut expected = former.assignment.clone();
        expected.last_event = last.origin;
        let tx = carrier.transaction();
        let (view, _) = reopen_control(spend, id, former.journal.next_ordinal, material.assignment_policy.max_frame_bytes)?;
        let frame = view.frame();
        if current.assignment != expected
            || current.use_row.is_some()
            || frame.header.kind != AssignmentJournalEventKindV2::Settlement
            || frame.payload != last
            || carrier.origin() != last.origin
            || frame.append_to(Some(&former.journal), former.journal.retention_until_daa).map_err(refusal)? != current.journal
            || rows
                .read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: frame.header.ordinal })
                .map_err(refusal)?
                .map(|v| v.body)
                != Some(NativeRowBody::AssignmentJournalFrame(frame))
        {
            return Err(refusal("unused return differs from the selected pre-payment history"));
        }
        let n = carrier.entries().len();
        let bytes =
            n.checked_mul(std::mem::size_of::<u64>()).and_then(|n| u64::try_from(n).ok()).ok_or_else(missing_assignment_history)?;
        let amounts_lease = reserve_native_pending_requests_v1(bytes)
            .map_err(PalwStateV2Error::NativeResource)?
            .ok_or_else(missing_assignment_history)?;
        let mut amounts = Vec::new();
        amounts.try_reserve_exact(n).map_err(|_| missing_assignment_history())?;
        if amounts.capacity() != n {
            return Err(missing_assignment_history());
        }
        amounts.extend(carrier.entries().iter().map(|entry| entry.amount));
        amounts_lease.materialized_v1();
        let plan = checked.qualify_unconsumed_return_v2(prefix, tx, &amounts, last.origin.accepted_daa)?;
        plan.check_populated_debit_v2(tx, carrier.entries(), carrier.fee()).map_err(refusal)?;
        prefix.check_assignment_debit_points_v2(tx, plan.new.current_outpoint)?;
        if plan.accepted_funding_row_v2(&frame, view.payload()).map_err(refusal)? != current.funding {
            return Err(refusal("unused return changed continuation, reserved balances or source"));
        }
        check_return_postings(state, &plan, last)
    }

    pub(in crate::palw_state_v2) fn qualify_unconsumed_return_v2(
        &self,
        state: &PalwChainStateV2,
        tx: &Transaction,
        amounts: &[u64],
        daa: u64,
    ) -> Result<AssignmentSpendPlanV2, PalwStateV2Error> {
        let checked = self.unconsumed_close.ok_or_else(|| refusal("missing authenticated unconsumed close"))?;
        if tx.payload.get(..3) != Some(&[1, 0, 176])
            || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || !tx.id_is_current()
        {
            return Err(refusal("op12 requires the original native envelope"));
        }
        let body = tx.payload.get(3..).ok_or_else(|| refusal("missing op12"))?;
        let summary = scan_assignment_body_v2(body, checked.limits).map_err(refusal)?;
        let decode_lease = reserve_native_pending_requests_v1(summary.heap)
            .map_err(PalwStateV2Error::NativeResource)?
            .ok_or_else(missing_assignment_history)?;
        let O::SettleAssignment { assignment, case: None, receipts } =
            decode_assignment_body_v2(body, checked.limits).map_err(refusal)?.operation
        else {
            return Err(refusal("unconsumed return requires op12 without a Case"));
        };
        decode_lease.materialized_v1();
        let rooted = PositiveRowsV2::new(state).assignment(assignment).map_err(refusal)?;
        let a = &rooted.assignment;
        if assignment != checked.assignment
            || checked.original != a.admission_material
            || self.original_material() != Some(checked.original)
            || a.status != checked.status
            || checked.receipt.origin != a.last_event
            || rooted.journal.last_frame != checked.journal_tip
            || rooted.use_row.is_some()
            || funding_image(&rooted.funding) != checked.funding_image
        {
            return Err(refusal("refund does not match replayed close, current account or original policy"));
        }
        super::super::positive_assignment_funds::check_partial_receipt_v2(
            &receipts,
            checked.receipt,
            daa,
            rooted.journal.retention_until_daa,
        )?;
        TransitionBuilder::check_assignment_next_journal_extent_v2_at(
            state,
            a,
            &rooted.journal,
            self.assignment_policy(),
            checked.history_storage_limit,
            body.len(),
        )?;
        let plan = qualify_unconsumed_assignment_refund_v2(
            rooted.funding,
            checked.receipt,
            tx,
            amounts,
            daa,
            checked.max_frame_bytes,
            checked.max_history_frames,
        )
        .map_err(refusal)?;
        if self.funding_relay_profile().requires_relay() {
            super::super::positive_assignment_case::check_poster_relay_v2(state, daa, a, &plan)?;
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_open_and_derived_case_checker_share_one_physical_cap() {
        assert_eq!(assignment_checker_room_v2(512, 511).unwrap(), 1);
        assert!(assignment_checker_room_v2(512, 512).is_err());
        assert!(assignment_checker_room_v2(512, u64::MAX).is_err());
    }

    #[test]
    fn unused_close_does_not_move_capital_or_replace_the_original_source() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
        use crate::palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2 as Image;
        use misaka_palw_positive_contract::{assignment::journal::AssignmentJournalHeaderV2, rows::AcceptedMaterial};
        let (a, funding, _, _) = journal_fixture();
        let previous = a.origin;
        let at = AcceptedOrigin { accepted_tx_ordinal: previous.accepted_tx_ordinal + 1, ..previous };
        let head = AssignmentJournalHeadRow {
            assignment: a.id(),
            origin: previous,
            next_ordinal: 1,
            last_frame: Digest([7; 64]),
            retention_until_daa: a.bundle.terms.reserve_until_daa,
        };
        let payload = AcceptedMaterial { origin: at, digest: Digest([8; 64]) };
        let frame = AssignmentJournalFrameRow {
            header: AssignmentJournalHeaderV2 {
                version: 2,
                revision: 1,
                assignment: a.id(),
                ordinal: 1,
                previous: head.last_frame,
                kind: AssignmentJournalEventKindV2::Cancel,
                origin: at,
                payload_digest: payload.digest,
                payload_bytes: 10,
            },
            payload,
        };
        let next = frame.append_to(Some(&head), head.retention_until_daa).unwrap();
        let before = Image { assignment: a.clone(), funding: funding.clone(), journal: head, use_row: None };
        let closed = AssignmentRow { status: AssignmentStatusV2::Cancelled, last_event: at, ..a };
        let mut after = Image { assignment: closed.clone(), funding: funding.clone(), journal: next, use_row: None };
        let mut current = Image { assignment: closed, funding, journal: next, use_row: None };
        assert!(close_edge(&current, &before, &after, previous, frame));
        assert!(!close_edge(&current, &before, &after, at, frame));
        after.funding.current_outpoint = None;
        assert!(!close_edge(&current, &before, &after, previous, frame));
        after.funding = before.funding.clone();
        current.funding.original_outpoint.index += 1;
        assert!(!close_edge(&current, &before, &after, previous, frame));
    }

    #[test]
    fn only_original_close_can_return_unused_success_leg_at_cutoff() {
        use AssignmentJournalEventKindV2::*;
        assert!(close_status(Expire, 9, 10).is_err());
        assert!(close_status(Cancel, 10, 10).is_err());
        assert_eq!(close_status(Expire, 10, 10).unwrap(), AssignmentStatusV2::ExpiredUnconsumed);
        assert_eq!(close_status(Cancel, 9, 10).unwrap(), AssignmentStatusV2::Cancelled);
        for kind in [Open, JoinProver, MetadataReceipt, BindResult, Settlement] {
            assert!(close_status(kind, 11, 10).is_err());
        }
    }
}
