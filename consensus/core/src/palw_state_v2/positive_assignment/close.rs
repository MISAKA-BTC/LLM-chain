//! Selected-history owner for a first, unconsumed A return. No decision,
//! amount, status, payout key or time is supplied by the op12 caller.
use super::*;
use crate::{
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_positive_assignment_funds_v2::{
        AssignmentSpendPlanV2, check_archived_assignment_funding_v2, qualify_unconsumed_assignment_refund_v2,
    },
    palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeOperationV2 as O, decode_assignment_body_v2, scan_assignment_body_v2,
    },
    tx::Transaction,
};
use misaka_palw_positive_contract::assignment::journal::AssignmentJournalRecordViewV2;

/// Rebuild the join against the prefix immediately before F. A matching
/// present-day key, changed R, or equal balance on another output is not
/// evidence of the original consent. This read cannot create a role or
/// authorize a payment, including when the role has since retired.
fn check_join_carriage(
    rows: &PositiveRowsV2<'_>,
    prefix: &PalwChainStateV2,
    a: &AssignmentRow,
    role: &AssignmentRoleRow,
    tx: &Transaction,
) -> Result<(), PalwStateV2Error> {
    use super::super::positive_assignment_funds::successor::selected_join_capital;
    use crate::palw_positive_funding_relay_v2::{FundingRelayBodyErrorV2, verify_funding_relay_package_signatures_v2};
    use misaka_palw_positive_contract::{CONTRACT_REVISION, CONTRACT_VERSION, assignment::funding_relay::FUNDING_RELAY_OPERATION_V2};
    let before = PositiveRowsV2::new(prefix);
    let key = NativeRowKey::AssignmentProverFunding { assignment: a.id(), prover: role.bond };
    let Some(NativeRowBody::AssignmentProverFunding(f)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
        return Err(missing_assignment_history());
    };
    let funding = f.original_outpoint;
    let purpose = RelayFundingPurposeV2::ProverJoin;
    let output = tx.outputs.get(funding.index as usize).ok_or_else(missing_assignment_history)?;
    if before.read(key).map_err(refusal)?.is_some()
        || prefix.bond(&native_bond(role.bond)).is_none_or(|b| b.pubkey.as_slice() != role.key.as_slice())
        || funding.transaction.0 != tx.id().as_bytes()
        || f.current_outpoint != Some(funding)
        || f.last_settlement.is_some()
        || f.initial_locked != output.value
        || crate::mldsa87_primitives::p2pkh_mldsa87_payload(&output.script_public_key)
            != Some(kaspa_hashes::blake2b_512_address_payload(&role.key))
    {
        return Err(refusal("personal funding or registered key differs at join"));
    }
    selected_join_capital(rows, a, role, &f).ok_or_else(missing_assignment_history)?;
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
    let body = FundingRelayRegistrationBodyV2 {
        version: CONTRACT_VERSION,
        revision: CONTRACT_REVISION,
        operation: FUNDING_RELAY_OPERATION_V2,
        terms: auth.terms,
        purpose_signature: auth.purpose_signature,
        relay_signature: pending.relay_signature,
    };
    verify_funding_relay_package_signatures_v2(&body, &role.key, auth.quote.usage.heap_bytes).map_err(|err| match err {
        FundingRelayBodyErrorV2::Contract(_) => missing_assignment_history(),
        FundingRelayBodyErrorV2::Native(why) => PalwStateV2Error::NativeResource(why),
    })
}

// Only a local compare-and-swap image. Never persisted, signed or used in
// place of the literal carrier, the original split or the current UTXO.
fn funding_image(row: &AssignmentFundingRow) -> Digest {
    crate::palw_positive_certification_v2::p_hash(b"misaka/positive/assignment/close-local-image/v2", row)
}

fn close_status(kind: AssignmentJournalEventKindV2, now: u64, before: u64) -> Result<AssignmentStatusV2, PalwStateV2Error> {
    match kind {
        AssignmentJournalEventKindV2::Cancel => Ok(AssignmentStatusV2::Cancelled),
        AssignmentJournalEventKindV2::Expire if now >= before => Ok(AssignmentStatusV2::ExpiredUnconsumed),
        _ => Err(refusal("not an accepted cancellation or timely expiry")),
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
            || f.last_settlement.is_some()
            || f.current_outpoint != Some(f.original_outpoint)
            || f.remaining().map_err(refusal)? != f.initial_locked
        {
            return Err(refusal("unconsumed return differs from original Open, journal or account"));
        }
        exact_unused_payment_count(state, id, 0)?;
        check_poster_open_v2(state, open, a, f)?;
        let raw = &open.transaction().payload[3..];
        material.check_native_open_quote_v2(a, raw).map_err(refusal)?;
        check_archived_assignment_funding_v2(&a.bundle, f, open.transaction(), &material.money).map_err(refusal)?;
        let limits = self.body_limits().map_err(refusal)?;
        let (_, joins) =
            TransitionBuilder::assignment_role_accounts_v2_at(state, a, policy.max_role_candidates, policy.max_prover_joins)?;
        let mut signatures = open_role_signature_bytes_v2(&self, a, raw)?;
        let terms = &a.bundle.terms;
        let prefix = open.prefix_state().map_err(|_| missing_assignment_history())?;
        for (role, bond) in [
            (AssignmentRoleV2::Poster, terms.poster),
            (AssignmentRoleV2::Worker, terms.worker),
            (AssignmentRoleV2::Prover, terms.prover),
        ] {
            let (signature, rest) = signatures.split_at_checked(SIGNATURE_BYTES).ok_or_else(|| refusal("truncated Open signature"))?;
            signatures = rest;
            let key = NativeRowKey::AssignmentRole { assignment: id, role, bond };
            let Some(NativeRowBody::AssignmentRole(original)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
                return Err(missing_assignment_history());
            };
            if original.authorization != AssignmentRoleAuthorizationV2::Initial
                || signature != original.signature.as_slice()
                || prefix.bond(&native_bond(bond)).is_none_or(|b| b.pubkey.as_slice() != original.key)
                || (role == AssignmentRoleV2::Poster && (original.signature != f.payer_signature || original.key != f.payer_key))
            {
                return Err(refusal("Assignment role differs from original Open or bond"));
            }
        }
        if records.len() != joins as usize + 1 {
            return Err(refusal("pre-Case journal includes an unmatched service, use or prior settlement"));
        }
        // One frame per prior op13, followed by the accepted Cancel or
        // Expire. Compare the complete journal with the independent carrier
        // positions before using the resulting role/account snapshot.
        rows.check_assignment_projection_v2(
            &rooted,
            policy,
            material.native_assignment_journal_storage_limit_v2(),
            records.iter().take(joins as usize).map(|r| Some(r.carriage().origin())),
        )
        .map_err(refusal)?;
        let mut previous = a.origin;
        let mut tip = None;
        for (index, record) in records.iter().enumerate() {
            let c = record.carriage();
            let prefix = c.prefix_state().map_err(|_| missing_assignment_history())?;
            let before = PositiveRowsV2::new(prefix).assignment(id).map_err(refusal)?;
            let mut expected = a.clone();
            expected.status = AssignmentStatusV2::Open;
            expected.last_event = previous;
            let view = AssignmentJournalRecordViewV2::decode(record.raw(), record.raw().len() as u64).map_err(refusal)?;
            let frame = view.frame();
            let (boundary, body) =
                AssignmentControlBoundaryV2::native_body_from_record_data_v2(&view, policy.max_frame_bytes).map_err(refusal)?;
            let tx = c.transaction();
            let ordinal = index as u64 + 1;
            if before.assignment != expected
                || &before.funding != f
                || before.use_row.is_some()
                || before.journal.next_ordinal != ordinal
                || before.journal.origin != previous
                || tip.is_some_and(|t| t != before.journal)
                || frame.header.ordinal != ordinal
                || boundary.origin != c.origin()
                || boundary.assignment != id
                || boundary.pre_event_root.0 != prefix.state_root().as_bytes()
                || boundary.selected_parent.0 != c.selected_parent().as_bytes()
                || tx.payload.get(..3) != Some(&[1, 0, 176])
                || tx.payload.get(3..) != Some(body)
                || rows.read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal }).map_err(refusal)?.map(|v| v.body)
                    != Some(NativeRowBody::AssignmentJournalFrame(frame))
            {
                return Err(refusal("unconsumed control does not extend its accepted prefix"));
            }
            boundary.check_populated_data(tx, c.entries(), c.fee()).map_err(refusal)?;
            tip = Some(frame.append_to(Some(&before.journal), rooted.journal.retention_until_daa).map_err(refusal)?);
            previous = c.origin();
            let summary = scan_assignment_body_v2(body, limits).map_err(refusal)?;
            let decode_lease = reserve_native_pending_requests_v1(summary.heap)
                .map_err(PalwStateV2Error::NativeResource)?
                .ok_or_else(missing_assignment_history)?;
            let op = decode_assignment_body_v2(body, limits).map_err(refusal)?.operation;
            decode_lease.materialized_v1();
            if index + 1 < records.len() {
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
                if self.funding_relay_profile().requires_relay() {
                    check_join_carriage(&rows, prefix, a, &role, tx)?;
                }
                continue;
            }
            let now = previous.accepted_daa;
            if tip != Some(rooted.journal) || close_status(frame.header.kind, now, a.bundle.terms.result_before_daa)? != a.status {
                return Err(refusal("close is not the accepted terminal Assignment control"));
            }
            match op {
                O::CancelAssignment { cancellation, poster_signature, worker_signature } => {
                    let policy = &material.native_preimages.cancellation;
                    policy.validate().map_err(refusal)?;
                    if policy.id() != a.bundle.cancellation_policy {
                        return Err(refusal("original cancellation scope"));
                    }
                    // Match the live close against the keys at the exact
                    // accepted control, before a later rotation or retirement.
                    if prefix.bond(&native_bond(terms.poster)).is_none_or(|bond| bond.pubkey.as_slice() != f.payer_key)
                        || prefix.bond(&native_bond(terms.worker)).is_none_or(|bond| bond.pubkey.as_slice() != a.worker_key)
                    {
                        return Err(refusal("cancellation lacks its original registered roles"));
                    }
                    cancellation.authenticate_poster(&a.bundle, &f.payer_key, &poster_signature, now).map_err(refusal)?;
                    cancellation.authenticate_worker(&a.bundle, &a.worker_key, &worker_signature, now).map_err(refusal)?;
                }
                O::ExpireAssignment { assignment } if assignment == id => {}
                _ => return Err(refusal("terminal control does not close this Assignment")),
            }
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
        let view = AssignmentJournalRecordViewV2::decode(spend.raw(), spend.raw().len() as u64).map_err(refusal)?;
        let frame = view.frame();
        let (boundary, raw) =
            AssignmentControlBoundaryV2::native_body_from_record_data_v2(&view, material.assignment_policy.max_frame_bytes)
                .map_err(refusal)?;
        if current.assignment != expected
            || current.use_row.is_some()
            || frame.header.kind != AssignmentJournalEventKindV2::Settlement
            || frame.payload != last
            || carrier.origin() != last.origin
            || boundary.assignment != id
            || boundary.selected_parent.0 != carrier.selected_parent().as_bytes()
            || boundary.pre_event_root.0 != prefix.state_root().as_bytes()
            || tx.payload.get(3..) != Some(raw)
            || frame.append_to(Some(&former.journal), former.journal.retention_until_daa).map_err(refusal)? != current.journal
            || rows
                .read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: frame.header.ordinal })
                .map_err(refusal)?
                .map(|v| v.body)
                != Some(NativeRowBody::AssignmentJournalFrame(frame))
        {
            return Err(refusal("unused return differs from the selected pre-payment history"));
        }
        boundary.check_populated_data(tx, carrier.entries(), carrier.fee()).map_err(refusal)?;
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
        if plan.accepted_funding_row_v2(&frame, view.payload()).map_err(refusal)? != current.funding {
            return Err(refusal("unused return changed continuation, reserved balances or source"));
        }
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
            let once = super::super::positive_assignment_funds::obligation(&plan.old, due)?;
            if payment.funding != AssignmentSettlementFundingV2::Poster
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
    fn only_original_close_can_return_unused_success_leg_at_cutoff() {
        use AssignmentJournalEventKindV2::*;
        assert!(close_status(Expire, 9, 10).is_err());
        assert_eq!(close_status(Expire, 10, 10).unwrap(), AssignmentStatusV2::ExpiredUnconsumed);
        assert_eq!(close_status(Cancel, 9, 10).unwrap(), AssignmentStatusV2::Cancelled);
        for kind in [Open, JoinProver, MetadataReceipt, BindResult, Settlement] {
            assert!(close_status(kind, 11, 10).is_err());
        }
    }
}
