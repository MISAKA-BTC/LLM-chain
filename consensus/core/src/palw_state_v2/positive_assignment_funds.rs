//! Current-prefix money derivation and the same native checkpoint's settlement
//! writer. A persisted pass, caller boolean or arbitrary provider trait cannot
//! create the authenticated P/service/liability replay session.
pub(super) mod retained;
pub(super) mod settlement;
pub(super) mod successor;
pub(super) mod terminal;
pub use terminal::NativeAssignmentFullHistoryV2;

use super::*;
use crate::tx::Transaction;
use crate::{
    palw_positive_assignment_funds_v2::{AssignmentAuthorizedDueV2, AssignmentSpendPlanV2, native_assignment_outpoint_v2},
    palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2, scan_assignment_body_v2,
    },
    palw_positive_rows_v2::PositiveRowsV2,
    palw_settlement_once_v1::{
        PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementLegV1,
        PalwSettlementObligationV1, PalwSettlementOnceRowV1, palw_settlement_subject_v1,
    },
};
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId,
        journal::{AssignmentJournalEventKindV2, assignment_frame_v2},
        rows::{AssignmentFundingRow, AssignmentSettlementFundingV2, AssignmentSettlementLegV2, AssignmentSettlementRow},
    },
    identity::{Digest, PrincipalId},
    native::{KERNEL_AUX_TABLE, NativeRowKey},
    rows::{AcceptedMaterial, NativeOutpoint, NativeRowBody, NativeRowValue},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignmentMoneyOwnerErrorV2 {
    CurrentFunding,
}
fn refused(why: impl std::fmt::Debug) -> PalwStateV2Error {
    PalwStateV2Error::KernelRouteRefused(format!("Assignment money: {why:?}"))
}

/// Recheck a first return against the exact selected-parent history.
/// Consumed A and distinct C accounts have Case-specific replay owners.
pub fn qualify_rooted_assignment_candidate_v2(
    state: &PalwChainStateV2,
    transaction: &Transaction,
    input_amounts: &[u64],
    now: u64,
    rules: &NativeAssignmentRulesV2,
) -> Result<AssignmentSpendPlanV2, PalwStateV2Error> {
    rules.qualify_unconsumed_return_v2(state, transaction, input_amounts, now)
}

/// Mirror the exclusive retention bound of AssignmentJournalFrameRow::append_to
/// in both UTXO preview and the writer. A relay with no receipt cannot assert
/// that service, capital or an unpaid obligation has ended.
pub(super) fn check_partial_receipt_v2(
    supplied: &[AcceptedMaterial],
    accepted: AcceptedMaterial,
    now: u64,
    retention_until: u64,
) -> Result<(), PalwStateV2Error> {
    if supplied != [accepted] {
        return Err(refused("partial op12 requires the exact accepted receipt in its original journal window"));
    }
    check_partial_window_v2(accepted, now, retention_until)
}

pub(super) fn check_partial_window_v2(accepted: AcceptedMaterial, now: u64, retention_until: u64) -> Result<(), PalwStateV2Error> {
    if now < accepted.origin.accepted_daa || now >= retention_until || retention_until == u64::MAX {
        return Err(refused("partial op12 requires the exact accepted receipt in its original journal window"));
    }
    Ok(())
}

fn source_leg(row: &AssignmentFundingRow, leg: u8) -> Result<misaka_palw_positive_contract::rows::BalanceLeg, PalwStateV2Error> {
    [row.worker, row.fee, row.capital, row.surplus].get(leg as usize).copied().ok_or_else(|| refused("unknown source leg"))
}

impl PalwSettlementObligationV1 {
    fn assignment_worker_v2(assignment: AssignmentId, worker: PrincipalId) -> Self {
        Self::with_party(
            PalwSettlementLegV1::AssignmentWorkerPayment,
            palw_settlement_subject_v1(b"assignment-worker/v2", &[&assignment.0.0]),
            worker.0.0,
            0,
        )
    }

    /// Recompute the service subject from an authenticated response. This
    /// does not establish performance, recipient eligibility or payment.
    pub fn assignment_service_v2(assignment: AssignmentId, response: Digest, provider: PrincipalId) -> Self {
        Self::with_party(
            PalwSettlementLegV1::AssignmentServiceFee,
            palw_settlement_subject_v1(b"assignment-service/v2", &[&assignment.0.0, &response.0]),
            provider.0.0,
            0,
        )
    }

    /// The cursor is denominated in returned sompi for one original
    /// funding leg, independent of the account's current UTXO or row key.
    pub fn assignment_return_v2(
        assignment: AssignmentId,
        original: NativeOutpoint,
        source: u8,
        party: PrincipalId,
        returned: u64,
    ) -> Self {
        let leg = if source == 2 { PalwSettlementLegV1::AssignmentCapitalReturn } else { PalwSettlementLegV1::AssignmentRefund };
        let subject = palw_settlement_subject_v1(
            b"assignment-return/v2",
            &[&assignment.0.0, &original.transaction.0, &original.index.to_le_bytes(), &[source]],
        );
        Self::with_party(leg, subject, party.0.0, returned)
    }

    /// Resolve a return against the four cursors *before* this spend.
    /// Several legs share one payment output, never a cursor advanced by
    /// another row from the same transaction.
    pub(crate) fn assignment_return_source_v2(
        assignment: AssignmentId,
        original: NativeOutpoint,
        party: PrincipalId,
        leg: AssignmentSettlementLegV2,
        before: [u64; 4],
        once: Digest,
    ) -> Option<u8> {
        use AssignmentSettlementLegV2::{CapitalReturn, Refund};
        (0..4u8).find(|&source| {
            leg == (if source == 2 { CapitalReturn } else { Refund })
                && Self::assignment_return_v2(assignment, original, source, party, before[source as usize]).id_v1() == once.0
        })
    }
}

/// Native key prefix for all settlement rows belonging to one Assignment.
pub fn settlement_prefix(id: AssignmentId) -> Vec<u8> {
    let mut prefix = NativeRowKey::AssignmentSettlement {
        assignment: id,
        leg: AssignmentSettlementLegV2::WorkerPayment,
        party: PrincipalId(Digest([0; 64])),
        ordinal: 0,
    }
    .encode();
    // Suffix: leg (u8), principal (64 bytes), ordinal (u64).
    prefix.truncate(prefix.len() - 73);
    prefix
}

impl AssignmentAuthorizedDueV2 {
    /// Service/worker/burn identity is independent of which funding account pays
    /// it. Refund tranches instead bind the original actual coin and previous
    /// refunded quantity. No caller-chosen settlement-row ordinal resets the once.
    pub(crate) fn obligation(&self, row: &AssignmentFundingRow) -> Result<PalwSettlementObligationV1, PalwStateV2Error> {
        use AssignmentSettlementLegV2 as L;
        let (leg, subject, ordinal) = match self.kind {
            L::WorkerPayment => return Ok(PalwSettlementObligationV1::assignment_worker_v2(row.assignment, self.party)),
            L::ServiceFee => {
                return Ok(PalwSettlementObligationV1::assignment_service_v2(row.assignment, self.receipt.digest, self.party));
            }
            L::Burn => (
                PalwSettlementLegV1::AssignmentContractualBurn,
                palw_settlement_subject_v1(b"assignment-burn/v2", &[&row.assignment.0.0, &self.receipt.digest.0]),
                0,
            ),
            L::CapitalReturn | L::Refund => {
                let returned = source_leg(row, self.source_leg)?.refunded;
                if (self.kind == L::CapitalReturn) != (self.source_leg == 2) {
                    return Err(refused("return does not match its original funding leg"));
                }
                return Ok(PalwSettlementObligationV1::assignment_return_v2(
                    row.assignment,
                    row.original_outpoint,
                    self.source_leg,
                    self.party,
                    returned,
                ));
            }
        };
        Ok(PalwSettlementObligationV1::with_party(leg, subject, self.party.0.0, ordinal))
    }
}

// Canonical aux140 projection shared by the checkpoint writer, retained
// partial payments and the all-account closure. A marker never grants the
// underlying entitlement; the caller must first authenticate the due.
pub(super) fn assignment_marker(
    obligation: PalwSettlementObligationV1,
    debit: NativeOutpoint,
    amount: u64,
    now: u64,
) -> PalwSettlementOnceRowV1 {
    PalwSettlementOnceRowV1 {
        version: crate::palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        obligation,
        consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
        amount,
        debit: PalwSettlementDebitV1::NativeUtxo { outpoint: native_assignment_outpoint_v2(debit), amount },
        settled_daa: now,
    }
}

/// Check the shared aux140 projection for an A, C or J debit. Callers
/// must independently match the original obligation, amount and payment.
pub fn checked_assignment_marker(key: &[u8], bytes: &[u8], debit: NativeOutpoint, daa: u64) -> Option<PalwSettlementOnceRowV1> {
    let marker: PalwSettlementOnceRowV1 = borsh::from_slice(bytes).ok()?;
    marker.validate_v1(key).ok()?;
    (marker.amount != 0 && marker == assignment_marker(marker.obligation, debit, marker.amount, daa)).then_some(marker)
}

impl TransitionBuilder<'_> {
    // Called only inside the enclosing native settlement checkpoint.
    pub(super) fn write_assignment_once_v2(
        &mut self,
        obligation: PalwSettlementObligationV1,
        debit: NativeOutpoint,
        amount: u64,
        now: u64,
    ) -> Result<(), PalwStateV2Error> {
        let m = assignment_marker(obligation, debit, amount, now);
        if amount == 0
            || self.settle_once_v1(now, m.obligation, m.consumer, m.amount, m.debit)?
                != super::palw_settlement_once_fold_v1::PalwSettleOnceV1::First
        {
            return Err(refused("settlement is zero, dormant, refused or already consumed"));
        }
        Ok(())
    }

    /// Called inside the raw op12 interleaving checkpoint after ordinary native
    /// UTXO/script validation. The raw input is rescanned and requalified using
    /// this builder's CURRENT state; a previous preview is never consumed as a
    /// receipt. No standalone payout queue or minted balance is created.
    pub(super) fn settle_positive_assignment_raw_funds_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        body: &PositiveAssignmentNativeBodyV2,
    ) -> Result<(), PalwStateV2Error> {
        let tx = action.transaction();
        let origin = action.origin();
        if origin.accepting_block.0 != ctx.block.as_bytes()
            || origin.accepted_daa != ctx.daa_score
            || origin.accepted_blue_score != ctx.blue_score
            || origin.carrier_transaction.0 != tx.id().as_bytes()
        {
            return Err(refused("settlement does not have the actual accepted native origin"));
        }
        let limits = action.rules().body_limits().map_err(refused)?;
        let literal_body = tx.payload.get(3..).ok_or_else(|| refused("missing exact op12 payload"))?;
        // The dispatcher's bounded decode is still live. Compare its canonical
        // bytes without allocating a second copy of every accepted receipt.
        let summary = scan_assignment_body_v2(literal_body, limits).map_err(refused)?;
        if !crate::palw_positive_funding_relay_v2::canonical_equal(body, literal_body) {
            return Err(refused("raw op12 body changed"));
        }
        if let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } = &body.operation
            && let Some(NativeRowBody::Funding(funding)) =
                PositiveRowsV2::new(&self.state).read(NativeRowKey::Funding(*case)).map_err(refused)?.map(|row| row.body)
            && funding.current_outpoint.is_some_and(|point| {
                tx.inputs.first().is_some_and(|input| input.previous_outpoint == native_assignment_outpoint_v2(point))
            })
        {
            return self.apply_case_source_settlement_v2(ctx, action, *assignment, *case, receipts, summary);
        }
        if self.native_writers_tracking_v1() {
            let mut quote = native_writers::NativeWriteQuoteV1::new("Assignment settlement input amount workspace");
            quote.exact::<u64>(action.entries().len() as u64)?;
            self.admit_native_write_v1(quote)?;
        }
        let amounts: Vec<u64> = action.entries().iter().map(|entry| entry.amount).collect();
        let plan = match &body.operation {
            PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } => {
                self.qualify_replayed_worker_payment_v2(ctx, action, *assignment, *case, receipts, &amounts)?
            }
            PositiveAssignmentNativeOperationV2::SettleAssignment { case: None, .. } => {
                qualify_rooted_assignment_candidate_v2(&self.state, tx, &amounts, ctx.daa_score, action.rules())?
            }
            _ => return Err(refused("expected Assignment settlement")),
        };
        self.commit_authorized_assignment_spend_v2(ctx, action, &plan)
    }

    fn next_assignment_settlement_ordinal_v2(
        &mut self,
        funds: &AssignmentFundingRow,
        due: &AssignmentAuthorizedDueV2,
        origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
    ) -> Result<u64, PalwStateV2Error> {
        use crate::palw_positive_assignment_funds_v2::record_fixed_service_v2;
        let (id, leg, party) = (funds.assignment, due.kind, due.party);
        let mut units = [false; 2];
        let (mut previous, mut paying) = (0u64, due.amount);
        if self.native_writers_tracking_v1() {
            let mut quote = native_writers::NativeWriteQuoteV1::new("Assignment settlement ordinal prefix keys");
            quote.exact::<u8>(2 * 142)?;
            self.admit_native_write_v1(quote)?;
        }
        let mut prefix = NativeRowKey::AssignmentSettlement { assignment: id, leg, party, ordinal: 0 }.encode();
        prefix.truncate(prefix.len() - 8);
        let route = self.state.kernel_route.as_ref().ok_or_else(|| refused("missing kernel route"))?;
        let (mut next, mut count) = (0u64, 0u64);
        for ((table, key), bytes) in
            route.aux.range((std::ops::Bound::Included((KERNEL_AUX_TABLE, prefix.clone())), std::ops::Bound::Unbounded))
        {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            let NativeRowBody::AssignmentSettlement(row) = NativeRowValue::decode(key, bytes).map_err(refused)?.body else {
                return Err(refused("wrong settlement row kind"));
            };
            if row.assignment != id || row.leg != leg || row.party != party {
                return Err(refused("different settlement sequence"));
            }
            // The ordinal spans A and all J. Reuse this scan to reconcile
            // A alone, including earlier outputs of the current carrier.
            if leg == AssignmentSettlementLegV2::ServiceFee && row.funding == AssignmentSettlementFundingV2::Poster {
                if !record_fixed_service_v2(&mut units, funds.original_outpoint, row.receipt.origin.carrier_transaction) {
                    return Err(refused("repeated fixed service in poster history"));
                }
                let total = if row.origin == origin { &mut paying } else { &mut previous };
                *total = total.checked_add(row.amount).ok_or_else(|| refused("poster service sum overflow"))?;
            }
            next = next.max(row.ordinal.checked_add(1).ok_or_else(|| refused("settlement ordinal exhausted"))?);
            count = count.checked_add(1).ok_or_else(|| refused("settlement count exhausted"))?;
        }
        // Key bytes are little-endian. Iteration order is not payment order.
        // The canonical keys are unique, so count == max + 1 excludes holes.
        if count != next {
            return Err(refused("missing settlement predecessor"));
        }
        if leg == AssignmentSettlementLegV2::ServiceFee
            && (previous != funds.fee.paid
                || paying > funds.earned_service_due
                || !record_fixed_service_v2(&mut units, funds.original_outpoint, due.receipt.origin.carrier_transaction))
        {
            return Err(refused("poster service already paid or inconsistent with the selected fee balance"));
        }
        Ok(next)
    }

    fn commit_authorized_assignment_spend_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        plan: &AssignmentSpendPlanV2,
    ) -> Result<(), PalwStateV2Error> {
        let origin = action.origin();
        let tx = action.transaction();
        let id = plan.old.assignment;
        let rooted = PositiveRowsV2::new(&self.state).assignment(id).map_err(refused)?;
        if rooted.funding != plan.old || plan.transaction != tx.id() || plan.daa != ctx.daa_score {
            return Err(refused("settlement CAS or actual transaction changed"));
        }
        plan.check_populated_debit_v2(tx, action.entries(), action.fee()).map_err(refused)?;
        if !self.params.settlement_once_active_at(ctx.daa_score) {
            return Err(refused("actual settlement-once owner is dormant"));
        }
        let rules = action.rules();
        let policy = rules.assignment_policy();
        if rules.original_material() != Some(rooted.assignment.admission_material)
            || plan.authorization.max_frame_bytes != policy.max_frame_bytes
            || plan.authorization.max_history_frames != policy.max_history_frames
        {
            return Err(refused("settlement differs from the original journal policy"));
        }
        let storage_limit =
            rules.original_history_storage_limit_v2().ok_or_else(|| refused("original settlement history budget unavailable"))?;
        self.check_assignment_next_journal_extent_v2(
            &rooted.assignment,
            &rooted.journal,
            policy,
            storage_limit,
            tx.payload[3..].len(),
        )?;
        let payload = self.encode_assignment_control_payload_v2(id, &tx.payload[3..], plan.authorization.max_frame_bytes)?;
        let frame = assignment_frame_v2(
            id,
            rooted.journal.next_ordinal,
            rooted.journal.last_frame,
            AssignmentJournalEventKindV2::Settlement,
            origin,
            &payload,
            plan.authorization.max_frame_bytes,
        )
        .map_err(refused)?;
        let new = plan.accepted_funding_row_v2(&frame, &payload).map_err(refused)?;
        self.state.check_assignment_debit_points_v2(tx, new.current_outpoint)?;
        let successor = self.bind_poster_successor_v2(ctx, action, &rooted.assignment, plan)?;
        let checkpoint = self.try_checkpoint()?;
        let result = (|| {
            for due in &plan.authorization.dues {
                let obligation = due.obligation(&plan.old)?;
                self.write_assignment_once_v2(
                    obligation,
                    plan.old.current_outpoint.ok_or_else(|| refused("drained before debit"))?,
                    due.amount,
                    ctx.daa_score,
                )?;
                let ordinal = self.next_assignment_settlement_ordinal_v2(&plan.old, due, origin)?;
                let row = AssignmentSettlementRow {
                    assignment: id,
                    funding: AssignmentSettlementFundingV2::Poster,
                    leg: due.kind,
                    party: due.party,
                    ordinal,
                    debit: plan.old.current_outpoint.ok_or_else(|| refused("missing actual debit"))?,
                    recipient: due.recipient,
                    amount: due.amount,
                    receipt: due.receipt,
                    once: AcceptedMaterial { origin, digest: Digest(obligation.id_v1()) },
                    origin,
                };
                let key = NativeRowKey::AssignmentSettlement { assignment: id, leg: due.kind, party: due.party, ordinal };
                if PositiveRowsV2::new(&self.state).read(key).map_err(refused)?.is_some() {
                    return Err(refused("settlement key already exists"));
                }
                let route = self.state.kernel_route.as_ref().ok_or_else(|| refused("missing kernel route"))?;
                settlement::check_selected_payment_tail(&route.aux, &row)?;
                self.write_assignment_aux_v2(NativeRowBody::AssignmentSettlement(row))?;
            }
            if let Some((custody, _lease)) = successor {
                self.write_assignment_aux_v2(NativeRowBody::FundingRelayCustody(custody))?;
            }
            self.write_assignment_aux_v2(NativeRowBody::AssignmentFunding(new))?;
            let mut assignment = rooted.assignment;
            assignment.last_event = origin;
            self.write_assignment_aux_v2(NativeRowBody::Assignment(assignment))?;
            let route = self.state.kernel_route.as_ref().ok_or_else(|| refused("missing kernel route"))?;
            settlement::check_selected_frame(&route.aux, &frame)?;
            self.append_assignment_frame_v2(frame, rooted.journal.retention_until_daa)?;
            self.emit_assignment_material_v2(&frame, &payload, plan.authorization.max_frame_bytes)
        })();
        if result.is_err() {
            self.restore(checkpoint);
        }
        result
    }
}

// The initial source role owns fixed service fees. The J payer can be a
// different person. Retirement never transfers a completed unit to the
// successor. Role and signature authentication remain the journal owner's job.
pub(super) fn fixed_provider(aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>, assignment: AssignmentId) -> Option<(PrincipalId, Digest)> {
    use misaka_palw_positive_contract::assignment::AssignmentRoleV2;
    let read = |key: NativeRowKey| {
        let key = (KERNEL_AUX_TABLE, key.encode());
        Some(NativeRowValue::decode(&key.1, aux.get(&key)?).ok()?.body)
    };
    let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(assignment))? else { return None };
    let key = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Worker, bond: a.bundle.terms.worker };
    let NativeRowBody::AssignmentRole(worker) = read(key)? else { return None };
    crate::palw_positive_assignment_funds_v2::fixed_service_provider_v2(&a, &worker)
}

/// Validate the original payer and role on every selected J reference.
/// A later replacement never becomes the debtor for an earlier seat.
/// This structural check leaves eligibility and pricing to the accepted
/// contract. In particular, it does not impose §11 fee terms on an old J.
fn joined_account(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    f: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
) -> Option<()> {
    use misaka_palw_positive_contract::assignment::AssignmentRoleV2;
    let read = |key: NativeRowKey| {
        let key = (KERNEL_AUX_TABLE, key.encode());
        Some(NativeRowValue::decode(&key.1, aux.get(&key)?).ok()?.body)
    };
    let assignment = f.assignment;
    let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(assignment))? else { return None };
    let key = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: f.consent.prover };
    let NativeRowBody::AssignmentRole(role) = read(key)? else { return None };
    crate::palw_positive_assignment_funds_v2::check_join_owner_v2(&a, &role, f).ok()
}

/// Restore checks the exact aux140 marker referenced by each settlement. It
/// does not derive entitlement or certify the historical service/P execution.
pub fn validate_assignment_once_reference_v2(
    aux: &BTreeMap<(u8, Vec<u8>), Vec<u8>>,
    row: &AssignmentSettlementRow,
) -> Result<(), AssignmentMoneyOwnerErrorV2> {
    let bytes =
        aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec())).ok_or(AssignmentMoneyOwnerErrorV2::CurrentFunding)?;
    let marker = checked_assignment_marker(&row.once.digest.0, bytes, row.debit, row.origin.accepted_daa)
        .ok_or(AssignmentMoneyOwnerErrorV2::CurrentFunding)?;
    let expected = match row.leg {
        AssignmentSettlementLegV2::WorkerPayment => PalwSettlementLegV1::AssignmentWorkerPayment,
        AssignmentSettlementLegV2::ServiceFee => PalwSettlementLegV1::AssignmentServiceFee,
        AssignmentSettlementLegV2::CapitalReturn => PalwSettlementLegV1::AssignmentCapitalReturn,
        AssignmentSettlementLegV2::Refund => PalwSettlementLegV1::AssignmentRefund,
        AssignmentSettlementLegV2::Burn => PalwSettlementLegV1::AssignmentContractualBurn,
    };
    let funding_key = match row.funding {
        AssignmentSettlementFundingV2::Poster => NativeRowKey::AssignmentFunding(row.assignment),
        AssignmentSettlementFundingV2::Prover(prover) => NativeRowKey::AssignmentProverFunding { assignment: row.assignment, prover },
    };
    let encoded = funding_key.encode();
    let funding = aux.get(&(KERNEL_AUX_TABLE, encoded.clone())).ok_or(AssignmentMoneyOwnerErrorV2::CurrentFunding)?;
    let funding = NativeRowValue::decode(&encoded, funding).map_err(|_| AssignmentMoneyOwnerErrorV2::CurrentFunding)?;
    let (original, legs, payer, refund) = match funding.body {
        NativeRowBody::AssignmentFunding(f) if row.funding == AssignmentSettlementFundingV2::Poster => {
            (f.original_outpoint, [f.worker, f.fee, f.capital, f.surplus], f.authorization.payer, f.authorization.refund_payload)
        }
        NativeRowBody::AssignmentProverFunding(f) => {
            if row.funding != AssignmentSettlementFundingV2::Prover(f.consent.prover)
                || row.leg == AssignmentSettlementLegV2::WorkerPayment
                || joined_account(aux, &f).is_none()
                || !crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2(f.funding_origin, row.origin)
                || (row.leg == AssignmentSettlementLegV2::ServiceFee
                    && !crate::palw_positive_assignment_funds_v2::service_belongs_to_interval_v2(
                        f.funding_origin,
                        row.receipt.origin,
                        row.origin,
                    ))
            {
                return Err(AssignmentMoneyOwnerErrorV2::CurrentFunding);
            }
            let zero = misaka_palw_positive_contract::rows::BalanceLeg { initial: 0, paid: 0, refunded: 0, burned: 0, remaining: 0 };
            let refund = Digest(kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes());
            (f.original_outpoint, [zero, f.fee, f.capital, f.surplus], f.consent.payer, refund)
        }
        _ => return Err(AssignmentMoneyOwnerErrorV2::CurrentFunding),
    };
    let subject_ok = match row.leg {
        AssignmentSettlementLegV2::WorkerPayment => {
            marker.obligation == PalwSettlementObligationV1::assignment_worker_v2(row.assignment, row.party)
        }
        AssignmentSettlementLegV2::ServiceFee => {
            marker.obligation == PalwSettlementObligationV1::assignment_service_v2(row.assignment, row.receipt.digest, row.party)
        }
        AssignmentSettlementLegV2::Burn => {
            marker.obligation.subject
                == palw_settlement_subject_v1(b"assignment-burn/v2", &[&row.assignment.0.0, &row.receipt.digest.0])
                && marker.obligation.ordinal == 0
        }
        AssignmentSettlementLegV2::CapitalReturn | AssignmentSettlementLegV2::Refund => {
            if row.party != payer || row.recipient != refund {
                return Err(AssignmentMoneyOwnerErrorV2::CurrentFunding);
            }
            (0u8..4).any(|source| {
                marker.obligation
                    == PalwSettlementObligationV1::assignment_return_v2(
                        row.assignment,
                        original,
                        source,
                        row.party,
                        marker.obligation.ordinal,
                    )
                    && marker.obligation.ordinal.checked_add(row.amount).is_some_and(|n| n <= legs[source as usize].refunded)
            })
        }
    };
    if !subject_ok {
        return Err(AssignmentMoneyOwnerErrorV2::CurrentFunding);
    }
    if row.once.origin != row.origin
        || marker.obligation.leg != expected
        || marker.obligation.party != row.party.0.0
        || marker.amount != row.amount
    {
        return Err(AssignmentMoneyOwnerErrorV2::CurrentFunding);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::rows::{AcceptedOrigin, NativeHash64};

    #[test]
    fn partial_op12_does_not_turn_empty_receipts_or_expiry_into_liability_release() {
        let receipt = AcceptedMaterial {
            digest: Digest([7; 64]),
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([1; 64]),
                carrier_block: NativeHash64([2; 64]),
                carrier_transaction: NativeHash64([3; 64]),
                accepted_tx_ordinal: 2,
                event_ordinal: 0,
                accepted_daa: 11,
                accepted_blue_score: 10,
            },
        };
        let mut other = receipt;
        other.origin.accepting_block = NativeHash64([4; 64]);
        let check = |receipts: &[AcceptedMaterial], now| check_partial_receipt_v2(receipts, receipt, now, 20);
        for now in [11, 19] {
            check(&[receipt], now).unwrap();
            assert!(check(&[], now).is_err());
            assert!(check(&[other], now).is_err());
            assert!(check(&[receipt, receipt], now).is_err());
        }
        for now in [10, 20, u64::MAX] {
            assert!(check(&[receipt], now).is_err());
            assert!(check(&[], now).is_err());
        }
    }
}
