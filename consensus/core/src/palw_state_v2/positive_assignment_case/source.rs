//! Accepted-prefix replay of assigned source openings and first receipt facts.
use super::*;
use crate::{
    palw_native_resource_v1::typed::BTreeNodeEnvelopeV1,
    palw_positive_assignment_funds_v2::{AssignmentFundsErrorV2, AssignmentUtxoDebitV2},
    palw_positive_assignment_resources_v2::AssignmentWorkScheduleV2,
    palw_positive_court_v2::coordinator::assignment_body::AssignmentBodySummaryV2,
    palw_positive_court_v2::coordinator::native_body::{
        PositiveNativeBodyV2, PositiveNativeOperationV2, SOURCE_RESPONSE_BODY_OVERHEAD_V2,
    },
    palw_positive_source_geometry_v2::TirSourceGeometryV2,
    palw_positive_source_read_v2::SourceQuantityV2,
    palw_positive_source_v2::{
        NativeSourceContextV2, NativeSourceLedgerV2, PreparedSourceUpdateV2, RetainedSourceRequestV2, SourceErrorV2,
        SourceEventCostV2, SourceRequestEventV2, SourceResponseEventV2, SourceServiceFeeV2, history::NativeSourceHistoryV2,
    },
};
use misaka_palw_positive_contract::{
    assignment::{
        funding_relay::{FundingRelayRegistrationBodyV2, RelayFundingPurposeV2, RelayTargetV2},
        funding_relay_rows::{FundingRelayBindingV2, FundingRelayCustodyRowV2},
    },
    funding::{SourceFeeDeltaIntent, funding_scope},
    identity::{FundingScopeId, RequestId, principal},
    messages::{MinerServiceContract, SourceKind},
    rows::{FundingRow, MAX_NATIVE_KEY_BYTES, NativeHash64, NativeOutpoint, NativeRowValue, ServiceReceiptRow},
};

struct AssignedSourceContextV2<'a> {
    geometry: &'a TirSourceGeometryV2,
    fees: &'a crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2,
    scope: FundingScopeId,
    expected_events: usize,
    material: AcceptedMaterial,
    cost: SourceEventCostV2,
}

impl NativeSourceContextV2 for AssignedSourceContextV2<'_> {
    fn history_complete(
        &self,
        result: &MinerResultCommit,
        history: &NativeSourceHistoryV2,
        next: &AcceptedMaterial,
    ) -> Result<(), SourceErrorV2> {
        if result.id() != self.geometry.result_id() || history.entries().len() != self.expected_events || *next != self.material {
            return Err(SourceErrorV2::History);
        }
        Ok(())
    }

    fn service_fee(
        &self,
        result: &MinerResultCommit,
        _service: &MinerServiceContract,
        kind: SourceKind,
        source: Digest,
        unit: u64,
        data_bytes: u64,
    ) -> Result<SourceServiceFeeV2, SourceErrorV2> {
        if result.id() != self.geometry.result_id()
            || source != self.geometry.source_root(kind)
            || data_bytes != self.geometry.unit_bound(kind, unit)?.max_data_bytes
        {
            return Err(SourceErrorV2::Binding);
        }
        let bytes = self.geometry.canonical_opening_bytes_v2(kind, unit)?;
        let amount = self.fees.source_unit_due(bytes).map_err(|_| SourceErrorV2::Budget)?;
        Ok(SourceServiceFeeV2 { amount, schedule: self.fees.id(), funding_scope: self.scope })
    }

    fn request(
        &self,
        _result: &MinerResultCommit,
        _service: &MinerServiceContract,
        event: &SourceRequestEventV2<'_>,
    ) -> Result<SourceEventCostV2, SourceErrorV2> {
        if event.material != self.material || self.cost.service_fee != 0 {
            return Err(SourceErrorV2::Binding);
        }
        Ok(self.cost)
    }

    fn response(
        &self,
        _result: &MinerResultCommit,
        _service: &MinerServiceContract,
        event: &SourceResponseEventV2<'_>,
    ) -> Result<SourceEventCostV2, SourceErrorV2> {
        if event.material != self.material {
            return Err(SourceErrorV2::Binding);
        }
        Ok(self.cost)
    }
}

pub(super) struct CheckedAssignedSourceResponseV2 {
    fee: SourceFeeDeltaIntent,
    duty: AcceptedMaterial,
    data_bytes: u64,
    payment: Option<(AcceptedMaterial, NativeOutpoint, u32)>,
}

// The output ordinal fits the existing alignment padding of the native
// replay index. Keep the charged heap identical on the native profile.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    std::mem::size_of::<Option<(AcceptedMaterial, NativeOutpoint)>>()
        == std::mem::size_of::<Option<(AcceptedMaterial, NativeOutpoint, u32)>>()
);

/// One bounded pass over the authenticated first-response map. Its key
/// is a digest, not acceptance order. Never order by DAA alone or use a
/// caller's overlapping request to identify the actual op4 duty.
fn earliest_unpaid<'a>(
    rows: impl Iterator<Item = &'a CheckedAssignedSourceResponseV2>,
) -> Option<&'a CheckedAssignedSourceResponseV2> {
    rows.filter(|row| row.payment.is_none()).min_by_key(|row| {
        let at = row.fee.accepted_response.origin;
        (at.accepted_blue_score, at.accepted_tx_ordinal, at.event_ordinal)
    })
}

impl CheckedAssignedSourceResponseV2 {
    fn charge(
        &self,
        receipt: &ServiceReceiptRow,
        quote: SourceServiceFeeV2,
    ) -> Result<crate::palw_positive_source_read_v2::PositiveSourceChargeV2, PalwStateV2Error> {
        let fee = &self.fee;
        if receipt.settlement.is_some()
            || receipt.duty != self.duty
            || receipt.response != fee.accepted_response
            || receipt.provider != fee.provider
            || receipt.result != fee.result
            || receipt.bytes != self.data_bytes
            || fee.receipt_key != NativeRowBody::ServiceReceipt(*receipt).key()
            || fee.schedule != quote.schedule
            || fee.funding_scope != quote.funding_scope
            || fee.amount == 0
            || fee.amount != quote.amount
        {
            return Err(refuse("source unit differs from its first reserved price or original"));
        }
        Ok(crate::palw_positive_source_read_v2::PositiveSourceChargeV2::Earned {
            duty: self.duty,
            response: fee.accepted_response,
            payment: self.payment.map(|(accepted, point, index)| {
                use crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2;
                crate::palw_positive_source_read_v2::PositiveSourceTransferV2 {
                    accepted,
                    debit: native_assignment_outpoint_v2(point),
                    output: native_assignment_outpoint_v2(NativeOutpoint { transaction: accepted.origin.carrier_transaction, index }),
                }
            }),
        })
    }

    fn matches_selected(
        &self,
        original: &ServiceReceiptRow,
        r: &ServiceReceiptRow,
        debit: Option<(crate::tx::TransactionOutpoint, u64)>,
    ) -> bool {
        let fee = &self.fee;
        original.settlement.is_none()
            && *original == (ServiceReceiptRow { settlement: None, ..*r })
            && fee.receipt_key == (NativeRowKey::ServiceReceipt { case: r.case, kind: r.kind, source: r.source, unit: r.unit })
            && fee.result == r.result
            && fee.provider == r.provider
            && fee.accepted_response == r.response
            && self.duty == r.duty
            && self.data_bytes == r.bytes
            && r.settlement == self.payment.map(|(event, _, _)| event)
            && debit
                == self
                    .payment
                    .map(|(_, point, _)| (crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2(point), fee.amount))
    }
}

/// After case_at_assignment_close_v2 has replayed and priced every
/// actual G14 opening, rejoin a selected first receipt to its exact slot
/// in that same archive. No second Court replay or response index.
pub(in crate::palw_state_v2) fn closing_source_due_v2(
    backing: &NativeCommittedAssignedCaseV2,
    position: u64,
    receipt: &ServiceReceiptRow,
) -> Option<u64> {
    use crate::palw_positive_court_v2::coordinator::native_body::scan_native_body_v2;
    let record = backing.records().get(usize::try_from(position).ok()?)?;
    let c = record.carriage();
    if position == 0
        || receipt.case != backing.pin().case
        || receipt.result != backing.pin().result
        || source_material(c.origin()).ok()? != receipt.response
    {
        return None;
    }
    let original = backing.material();
    let limits = case_replay_body_limits_v2(&original.positive_policy);
    let body = scan_native_body_v2(c.transaction().payload.get(3..)?, limits).ok()?;
    if body.kind != 4 || body.opaque_bytes == 0 {
        return None;
    }
    original.native_preimages.case_fees.source_unit_due(body.opaque_bytes).ok()
}

impl NativeAssignedCourtV2 {
    /// Called only after the entire replay and selected receipt/debit census.
    pub(super) fn next_source_unit_v2(&self, unpaid: u64) -> Result<Option<(RequestId, u64)>, PalwStateV2Error> {
        let Some(row) = earliest_unpaid(self.source_responses.values()) else {
            return if unpaid == 0 { Ok(None) } else { Err(missing()) };
        };
        let NativeRowKey::ServiceReceipt { case, kind, source, unit } = row.fee.receipt_key else { return Err(missing()) };
        let ledger = self.source_ledger.as_ref().ok_or_else(missing)?;
        let body = ledger.history().resolve(&row.fee.accepted_response).map_err(refuse)?;
        let (id, _) = crate::palw_positive_source_v2::history::response_body_data(case, body).map_err(refuse)?;
        let duty = ledger.request(id).ok_or_else(missing)?;
        if unpaid == 0
            || duty.material != row.duty
            || duty.request.case != case
            || duty.request.kind != kind
            || duty.request.source != source
            || !(duty.request.first..duty.request.end).contains(&unit)
            || ledger.receipt(kind, source, unit).is_none_or(|r| r.response != row.fee.accepted_response)
        {
            return Err(refuse("next source payment differs from the selected first response"));
        }
        Ok(Some((id, unit)))
    }

    pub(super) fn source_charge_v2(
        &self,
        receipt: &ServiceReceiptRow,
        quote: crate::palw_positive_source_v2::SourceServiceFeeV2,
    ) -> Result<crate::palw_positive_source_read_v2::PositiveSourceChargeV2, PalwStateV2Error> {
        let r = self.source_responses.get(&receipt.response.digest).ok_or_else(missing)?;
        r.charge(receipt, quote)
    }

    /// Intermediate prefixes checked each literal spend. Compare the final
    /// selected rows as well, including receipts untouched by the last event.
    pub(super) fn check_selected_source_receipts_v2(
        &self,
        state: &PalwChainStateV2,
        a: &AssignmentRow,
        rooted: &PositiveRowBundleV2,
        prices: &crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2,
    ) -> Result<closing::SourceTotals, PalwStateV2Error> {
        use crate::palw_positive_rows_v2::{
            PositiveRowErrorV2,
            restore::{check_replayed_unions_v2, visit_assigned_sources_v2},
        };
        let NativeRowBody::AssignmentUse(u) = required(state, NativeRowKey::AssignmentUse(a.id()))? else {
            return Err(refuse("missing source Use"));
        };
        if u.case != rooted.case.case || u.result != rooted.case.result || u.origin != rooted.result.origin {
            return Err(refuse("source Use differs from selected Result"));
        }
        let ledger = self.source_ledger.as_ref();
        if ledger.is_some_and(|l| {
            l.result() != &rooted.result.result
                || l.service() != &rooted.case.service
                || l.usage().fee != rooted.case.usage.fee
                || rooted.funding.consent.scope != funding_scope(l.result(), l.service(), &rooted.funding.basis)
        }) {
            return Err(refuse("different source totals or funding scope"));
        }
        let route = state.kernel_route_state_v1().ok_or_else(missing)?;
        let mut count = 0usize;
        let mut paid = 0u64;
        let mut earned = 0u64;
        let mut paid_units = SourceQuantityV2::default();
        let mut unpaid_units = SourceQuantityV2::default();
        let cutoff = a.source_consent.service_before_daa.min(rooted.case.service.deadline);
        let (requested, completed) = check_replayed_unions_v2(
            &route.aux,
            &u,
            rooted.case.last_event,
            cutoff,
            ledger.map_or(0, NativeSourceLedgerV2::quoted_units_v2),
            |kind, source| ledger?.source_union(kind, source),
        )
        .map_err(required_row_error)?;
        let wrong = PositiveRowErrorV2::InconsistentLinks;
        visit_assigned_sources_v2(&route.aux, &u, self.original_service.provider, |r, debit| {
            let accepted = self.source_responses.get(&r.response.digest).ok_or(wrong)?;
            let ledger = ledger.ok_or(wrong)?;
            let original = ledger.receipt(r.kind, r.source, r.unit).ok_or(wrong)?;
            let price = ledger.unit_quote_v2(r.kind, r.source, r.unit).ok_or(wrong)?;
            accepted.charge(original, price).map_err(|_| wrong)?;
            let bytes = self.source.geometry.canonical_opening_bytes_v2(r.kind, r.unit).map_err(|_| wrong)?;
            if price.amount != prices.source_unit_due(bytes).map_err(|_| wrong)?
                || !accepted.matches_selected(original, r, debit)
                || r.response.origin.accepted_daa >= cutoff
                || accepted.fee.schedule != rooted.funding.basis.schedule
                || accepted.fee.funding_scope != rooted.funding.consent.scope
            {
                return Err(wrong);
            }
            count = count.checked_add(1).ok_or(wrong)?;
            earned = earned.checked_add(price.amount).ok_or(wrong)?;
            if let Some((_, amount)) = debit {
                paid = paid.checked_add(amount).ok_or(wrong)?;
                paid_units.add(bytes).ok_or(wrong)?;
            } else {
                unpaid_units.add(bytes).ok_or(wrong)?;
            }
            Ok(())
        })
        .map_err(required_row_error)?;
        // Each selected receipt key maps to exactly one checked first
        // response. The native map cannot contain the same key twice.
        if count < self.source_responses.len() {
            return Err(missing());
        }
        let remaining = rooted.funding.fee.remaining;
        let pending = self.source_ledger.as_ref().map_or(0, |ledger| ledger.pending_fee_v2());
        crate::palw_positive_assignment_funds_v2::unpaid_first_source_v2(earned, paid, remaining, unpaid_units.units)
            .ok_or_else(|| refuse("unpaid first responses exceed selected C funding"))?;
        if count != self.source_responses.len()
            || paid != self.settled_source_fee
            || paid != rooted.funding.fee.paid
            || earned != rooted.case.usage.fee
            || earned.checked_add(pending).is_none_or(|total| total > rooted.case.service.budget.fee)
            || self.fee_reserve.after_payment(earned, paid, 0, pending).is_none_or(|reserved| reserved > remaining)
            || rooted.funding.current_outpoint.is_none()
        {
            return Err(refuse("selected Case source totals differ from replay"));
        }
        let totals = closing::SourceTotals {
            requested,
            completed,
            paid_units,
            unpaid_units,
            earned,
            reserved: self.source_reserve.pending_quantity()?,
            outstanding: pending,
        };
        if prices.id() != rooted.funding.basis.schedule {
            return Err(refuse("selected source tariff differs from BindResult"));
        }
        totals.check_prices(prices, paid)?;
        totals.reconcile(rooted.case.miner_data, rooted.case.usage.fee, paid, remaining)?;
        Ok(totals)
    }
}

pub(in crate::palw_state_v2) fn source_material(origin: AcceptedOrigin) -> Result<AcceptedMaterial, PalwStateV2Error> {
    if origin.event_ordinal != 0 {
        return Err(refuse("source operation must be the literal transaction event"));
    }
    Ok(AcceptedMaterial { origin, digest: Digest(origin.carrier_transaction.0) })
}

/// A paid response is the original first receipt with only its settlement
/// field advanced. Share the comparison between partial spends, archived
/// replay and the dedicated full-payment slot.
pub(in crate::palw_state_v2) fn settle_first_response(
    mut original: ServiceReceiptRow,
    assignment: AssignmentId,
    obligation: PalwSettlementObligationV1,
    response: AcceptedMaterial,
    material: AcceptedMaterial,
) -> Result<ServiceReceiptRow, PalwStateV2Error> {
    if original.settlement.is_some()
        || original.response != response
        || response != source_material(response.origin)?
        || material != source_material(material.origin)?
        || !crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2(response.origin, material.origin)
        || obligation != PalwSettlementObligationV1::assignment_service_v2(assignment, response.digest, original.provider)
    {
        return Err(refuse("payment differs from its unpaid first response"));
    }
    original.settlement = Some(material);
    Ok(original)
}

pub(super) fn capacity() -> PalwStateV2Error {
    PalwStateV2Error::NativeContextUnavailable(crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable)
}

impl NativeAssignedCourtV2 {
    fn admit_source_index_entry_v2<K, V>(&mut self, body_heap: u64) -> Result<(), PalwStateV2Error> {
        let mut quote = TirNativeRequestsV1::new();
        quote.exact_v1::<BTreeNodeEnvelopeV1<K, V>>(1).map_err(PalwStateV2Error::NativeResource)?;
        let request_heap = quote.bytes_v1();
        let heap = self.checker_heap.checked_add(request_heap).ok_or_else(capacity)?;
        if heap.checked_add(self.candidate_heap).and_then(|n| n.checked_add(body_heap)).is_none_or(|n| n > self.available_heap) {
            return Err(capacity());
        }
        self._lease.grow_memory_v1(request_heap).map_err(PalwStateV2Error::NativeResource)?;
        self.checker_heap = heap;
        Ok(())
    }

    /// Prepare only after the native role/opening checks. Use the same
    /// bounded source ledger for accepted history and the current candidate.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_assigned_source_update_v2(
        &mut self,
        state: &PalwChainStateV2,
        assignment: &AssignmentRow,
        material: &AssignmentAdmissionMaterialV2,
        prior: &CaseRow,
        origin: AcceptedOrigin,
        body: &PositiveNativeBodyV2,
        raw: &[u8],
        body_heap: u64,
        (request_key, response): (Option<[u8; PUBKEY_BYTES]>, Option<&CheckedAssignedSourceResponseV2>),
        work_before: u64,
    ) -> Result<Option<PreparedSourceUpdateV2>, PalwStateV2Error> {
        let source = &material.native_preimages.source_policy;
        let (controls, opening_hash_bytes, opening_heap) = match &body.operation {
            PositiveNativeOperationV2::SourceRequest { request, .. } => {
                (request.end.checked_sub(request.first).ok_or_else(capacity)?, 0, 0)
            }
            PositiveNativeOperationV2::SourceResponse { request, response: opening, .. } if response.is_some() => {
                let duty = &self.source_requests.get(request).ok_or_else(missing)?.request;
                let controls = duty.end.checked_sub(duty.first).and_then(|n| n.checked_add(32)).ok_or_else(capacity)?;
                (controls, 32 * 128, (opening.len() as u64).checked_mul(3).ok_or_else(capacity)?)
            }
            _ => return Ok(None),
        };
        let wire_work = (raw.len() as u64).checked_add(opening_hash_bytes).ok_or_else(capacity)?;
        let ledger_work = source.work.court_body_work(wire_work).map_err(refuse)?;
        let metered_roles = source.work.court_operation_work(u64::from(request_key.is_some()), controls, 0, 0).map_err(refuse)?;
        let visited =
            self.source_ledger.as_ref().map_or(0, NativeSourceLedgerV2::quoted_units_v2).checked_add(controls).ok_or_else(capacity)?;
        let projection_work = source.work.court_operation_work(0, visited, 0, 0).map_err(refuse)?;
        self.remaining_work = self
            .remaining_work
            .checked_sub(ledger_work)
            .and_then(|n| n.checked_sub(metered_roles))
            .and_then(|n| n.checked_sub(projection_work))
            .ok_or_else(|| refuse("source ledger replay work cap"))?;
        let additional_work = work_before.checked_sub(self.remaining_work).ok_or_else(capacity)?;

        let NativeRowBody::Funding(funding) = required(state, NativeRowKey::Funding(prior.case))? else {
            return Err(refuse("source event has no funded Case"));
        };
        if funding.current_outpoint.is_none()
            || funding.consent.scope != funding_scope(self.court.result(), &prior.service, &funding.basis)
            || funding.basis.schedule != material.native_preimages.case_fees.id()
        {
            return Err(refuse("source event funding scope and fee schedule"));
        }
        let mut limits = source.limits();
        limits.max_history_bytes = limits.max_history_bytes.min(prior.service.budget.retained_bytes);
        let bytes = if self.source_ledger.is_none() {
            NativeSourceLedgerV2::replay_heap_requests_v2(limits).map_err(PalwStateV2Error::NativeResource)?
        } else {
            0
        };
        let heap = self.checker_heap.checked_add(bytes).ok_or_else(capacity)?;
        if heap
            .checked_add(self.candidate_heap)
            .and_then(|n| n.checked_add(body_heap))
            .and_then(|n| n.checked_add(opening_heap))
            .is_none_or(|n| n > self.available_heap)
        {
            return Err(capacity());
        }
        let opening_lease = if opening_heap == 0 {
            None
        } else {
            Some(reserve_native_pending_requests_v1(opening_heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?)
        };
        if self.source_ledger.is_none() {
            self._lease.grow_memory_v1(bytes).map_err(PalwStateV2Error::NativeResource)?;
            self.checker_heap = heap;
            self.source_ledger = Some(
                NativeSourceLedgerV2::new(self.court.result().clone(), prior.service, Default::default(), limits).map_err(refuse)?,
            );
        }
        let ledger = self.source_ledger.as_mut().ok_or_else(missing)?;
        let used = ledger.usage();
        if (used.rounds, used.unique_source_bytes, used.fee) != (prior.usage.rounds, prior.usage.unique_source_bytes, prior.usage.fee)
        {
            return Err(refuse("source counters differ from the replayed ledger"));
        }
        ledger.refresh_case_usage(prior).map_err(refuse)?;
        let accepted = source_material(origin)?;
        let context = AssignedSourceContextV2 {
            geometry: &self.source.geometry,
            fees: &material.native_preimages.case_fees,
            scope: funding.consent.scope,
            expected_events: self.source_requests.len().checked_add(self.source_responses.len()).ok_or_else(capacity)?,
            material: accepted,
            cost: SourceEventCostV2 {
                additional_work,
                // The ordinary carrier pays its independent native wire/mass.
                outer_carrier_bytes: 0,
                cutoff: prior.service.deadline.min(assignment.source_consent.service_before_daa),
                service_fee: response.map_or(0, |checked| checked.fee.amount),
            },
        };
        let update = match &body.operation {
            PositiveNativeOperationV2::SourceRequest { request, requester, signature } => {
                let key = request_key.as_ref().ok_or_else(missing)?;
                ledger.prepare_request(
                    context.geometry,
                    &context,
                    SourceRequestEventV2 {
                        request: *request,
                        requester: *requester,
                        key,
                        signature,
                        material: accepted,
                        native_body: raw,
                    },
                )
            }
            PositiveNativeOperationV2::SourceResponse { request, .. } => {
                let checked = response.ok_or_else(missing)?;
                ledger.prepare_response(
                    context.geometry,
                    &context,
                    SourceResponseEventV2 {
                        request: *request,
                        provider: checked.fee.provider,
                        material: accepted,
                        native_body: raw,
                        g14_data_range: (SOURCE_RESPONSE_BODY_OVERHEAD_V2, raw.len() as u64),
                    },
                )
            }
            _ => return Err(refuse("non-source operation in source update")),
        }
        .map_err(refuse)?;
        if let Some(lease) = opening_lease.as_ref() {
            lease.materialized_v1();
        }
        if let Some(checked) = response
            && update.fee_intent() != Some(&checked.fee)
        {
            return Err(refuse("replayed source fee differs from the checked native opening"));
        }
        let empty = misaka_palw_positive_contract::reservations::RemainingCapacity {
            transmitted_bytes: 0,
            additional_work: 0,
            retained_bytes: 0,
        };
        let max_visited = context
            .geometry
            .source_units(SourceKind::ArtifactInventory)
            .checked_add(context.geometry.source_units(SourceKind::Input))
            .ok_or_else(capacity)?
            .min(source.max_responses);
        let mut native = case_replay_body_limits_v2(&material.positive_policy);
        native.max_body_bytes = native.max_body_bytes.min(limits.max_native_body_bytes);
        let journal = super::super::positive_assignment_materials::assigned_journal_limits(&material.positive_policy, 1);
        let (outstanding, frames, journal_bytes) = ledger
            .try_fold_pending_after_v2(&update, (empty, 0u64, 0u64), |(mut total, frames, retained), unit| {
                let opening = context.geometry.canonical_opening_bytes_v2(unit.kind, unit.unit)?;
                let add = |a: u64, b: u64| a.checked_add(b).ok_or(SourceErrorV2::Budget);
                // Validate each pending quote while reserving its actual response.
                // Later debits and close consume this same projection.
                if unit.fee.schedule != funding.basis.schedule
                    || unit.fee.funding_scope != context.scope
                    || unit.fee.amount != context.fees.source_unit_due(opening).map_err(|_| SourceErrorV2::Budget)?
                {
                    return Err(SourceErrorV2::Binding);
                }
                let (body, record) = pending_response_extent(opening, native, journal)?;
                let schedule = &source.work;
                let scan = add(source.max_units_per_request.min(context.geometry.source_units(unit.kind)), 32)?;
                let initial = schedule.court_body_work(body).map_err(|_| SourceErrorV2::Budget)?;
                let opening_work = schedule.court_body_work(add(opening, 32 * 128)?).map_err(|_| SourceErrorV2::Budget)?;
                let replay_work = schedule.court_body_work(add(body, 32 * 128)?).map_err(|_| SourceErrorV2::Budget)?;
                let controls = add(add(scan, scan)?, add(max_visited, scan)?)?;
                let scan_work = schedule.court_operation_work(0, controls, 0, 0).map_err(|_| SourceErrorV2::Budget)?;
                total.transmitted_bytes = add(total.transmitted_bytes, body)?;
                total.retained_bytes = add(total.retained_bytes, body)?;
                total.additional_work = add(total.additional_work, add(add(initial, opening_work)?, add(replay_work, scan_work)?)?)?;
                Ok((total, add(frames, 1)?, add(retained, record)?))
            })
            .map_err(refuse)?;
        let (events, bytes) = if update.changes_case() { (1, raw.len() as u64) } else { (0, 0) };
        let history = ledger.history();
        if (history.entries().len() as u64)
            .checked_add(events)
            .and_then(|n| n.checked_add(frames))
            .is_none_or(|n| n > limits.max_history_events)
            || history
                .retained_bytes()
                .checked_add(bytes)
                .and_then(|n| n.checked_add(outstanding.retained_bytes))
                .is_none_or(|n| n > limits.max_history_bytes)
        {
            return Err(refuse("source history must retain capacity for its outstanding responses"));
        }
        self.source_reserve = AssignedSourceJournalReserveV2 { frames, bytes: journal_bytes, capacity: outstanding };
        let pending = ledger.pending_fee_after_v2(&update).map_err(refuse)?;
        if self.settled_source_fee != funding.fee.paid
            || self
                .fee_reserve
                .after_payment(update.usage().fee, self.settled_source_fee, 0, pending)
                .is_none_or(|required| required > funding.fee.remaining)
        {
            return Err(refuse("outstanding source duties and unpaid first receipts exceed Case escrow"));
        }
        Ok(Some(update))
    }

    pub(super) fn apply_replayed_source_update_v2(
        &mut self,
        after: &PalwChainStateV2,
        update: PreparedSourceUpdateV2,
    ) -> Result<(), PalwStateV2Error> {
        let case = update.case_row().ok_or_else(missing)?;
        let union = update.union().ok_or_else(missing)?;
        let source_key = NativeRowKey::SourceUnion { case: union.case, kind: union.kind, source: union.source };
        if !update.changes_case()
            || required(after, NativeRowKey::Case(case.case))? != NativeRowBody::Case(*case)
            || required(after, source_key)? != NativeRowBody::SourceUnion(*union)
        {
            return Err(refuse("committed Case or source union differs from native replay"));
        }
        if let (Some(receipt), Some(intent)) = (update.receipt(), update.fee_intent())
            && required(after, intent.receipt_key)? != NativeRowBody::ServiceReceipt(*receipt)
        {
            return Err(refuse("committed first receipt differs from native replay"));
        }
        self.source_ledger.as_mut().ok_or_else(missing)?.apply(update).map_err(refuse)
    }

    pub(super) fn remember_source_response_v2(
        &mut self,
        material: &AssignmentAdmissionMaterialV2,
        checked: CheckedAssignedSourceResponseV2,
        body_heap: u64,
    ) -> Result<(), PalwStateV2Error> {
        let id = checked.fee.accepted_response.digest;
        if self.source_responses.contains_key(&id)
            || self.source_responses.len() as u64 >= material.native_preimages.source_policy.max_responses
        {
            return Err(refuse("duplicate or over-budget first source response"));
        }
        self.admit_source_index_entry_v2::<Digest, CheckedAssignedSourceResponseV2>(body_heap)?;
        self.source_responses.insert(id, checked);
        Ok(())
    }

    /// Call only after the literal request and its role were authenticated.
    pub(super) fn remember_source_request_v2(
        &mut self,
        material: &AssignmentAdmissionMaterialV2,
        origin: AcceptedOrigin,
        body: &PositiveNativeBodyV2,
        body_heap: u64,
    ) -> Result<(), PalwStateV2Error> {
        let PositiveNativeOperationV2::SourceRequest { request, requester, .. } = &body.operation else { return Ok(()) };
        let id = request.id();
        if self.source_requests.contains_key(&id) {
            return Err(refuse("duplicate source request changed the rooted journal"));
        }
        if self.source_requests.len() as u64 >= material.native_preimages.source_policy.max_requests {
            return Err(refuse("source request history exceeds original cap"));
        }
        let material = source_material(origin)?;
        self.admit_source_index_entry_v2::<RequestId, RetainedSourceRequestV2>(body_heap)?;
        self.source_requests.insert(id, RetainedSourceRequestV2 { request: *request, requester: *requester, material });
        Ok(())
    }

    /// Decode the real G14 opening using the earlier signed request. Bind the
    /// first receipt to the original worker duty and C funding scope.
    pub(super) fn check_source_response_v2(
        &mut self,
        state: &PalwChainStateV2,
        assignment: &AssignmentRow,
        material: &AssignmentAdmissionMaterialV2,
        prior: &CaseRow,
        origin: AcceptedOrigin,
        body: &PositiveNativeBodyV2,
        body_heap: u64,
    ) -> Result<Option<CheckedAssignedSourceResponseV2>, PalwStateV2Error> {
        let PositiveNativeOperationV2::SourceResponse { case, request, response } = &body.operation else {
            return Err(refuse("expected source response"));
        };
        let response_material = source_material(origin)?;
        let duty = self.source_requests.get(request).ok_or_else(|| refuse("source response has no earlier accepted request"))?;
        let result = self.court.result();
        let source = &material.native_preimages.source_policy;
        if *case != prior.case
            || *case != result.case_id()
            || prior.result != result.id()
            || prior.service.id() != result.service_contract
            || duty.request.contract != prior.service.id()
            || origin.accepted_daa >= prior.service.deadline.min(assignment.source_consent.service_before_daa)
            || (response.len() as u64)
                .checked_add(SOURCE_RESPONSE_BODY_OVERHEAD_V2)
                .is_none_or(|bytes| bytes > source.max_native_body_bytes)
        {
            return Err(refuse("source response differs from the accepted Case duty"));
        }

        // Charge the canonical range scan and up to 32 Merkle steps before
        // the G14 decoder allocates or hashes any opening.
        let bytes = response.len() as u64;
        let hash_work = source.work.court_body_work(bytes.checked_add(32 * 128).ok_or_else(capacity)?).map_err(refuse)?;
        let controls = duty.request.end.checked_sub(duty.request.first).and_then(|n| n.checked_add(32)).ok_or_else(capacity)?;
        let range_work = source.work.court_operation_work(0, controls, 0, 0).map_err(refuse)?;
        let work = hash_work.checked_add(range_work).ok_or_else(capacity)?;
        self.remaining_work = self.remaining_work.checked_sub(work).ok_or_else(|| refuse("source opening replay work"))?;
        let heap = bytes
            .checked_mul(3)
            .and_then(|n| n.checked_add((2 * size_of::<misaka_palw_positive_contract::rows::NativeRowValue>()) as u64))
            .ok_or_else(capacity)?;
        if self
            .available_heap
            .checked_sub(self.checker_heap)
            .and_then(|n| n.checked_sub(self.candidate_heap))
            .and_then(|n| n.checked_sub(body_heap))
            .is_none_or(|n| heap > n)
        {
            return Err(capacity());
        }
        let owner = reserve_native_pending_requests_v1(heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
        let (unit, opening) = self.source.geometry.decode_g14_response_v2(&duty.request, response).map_err(refuse)?;
        owner.materialized_v1();
        let (data_bytes, opening_bytes) = opening.sizes().map_err(refuse)?;
        let canonical_bytes = self.source.geometry.canonical_opening_bytes_v2(duty.request.kind, unit).map_err(refuse)?;
        if opening_bytes != canonical_bytes {
            return Err(refuse("source opening extent differs from the canonical unit price"));
        }
        let key = NativeRowKey::ServiceReceipt { case: *case, kind: duty.request.kind, source: duty.request.source, unit };
        let provider = self.original_service.provider;
        if let Some(value) = PositiveRowsV2::new(state).read(key).map_err(refuse)? {
            let NativeRowBody::ServiceReceipt(ServiceReceiptRow { result: received, bytes, provider: payee, .. }) = value.body else {
                return Err(refuse("source receipt key/value"));
            };
            if received != prior.result || bytes != data_bytes || payee != provider {
                return Err(refuse("source retransmission differs from first receipt"));
            }
            return Ok(None);
        }
        let NativeRowBody::Funding(funding) = required(state, NativeRowKey::Funding(*case))? else {
            return Err(refuse("missing source response funding"));
        };
        let schedule = &material.native_preimages.case_fees;
        let fee = schedule.source_unit_due(canonical_bytes).map_err(refuse)?;
        let schedule = schedule.id();
        let scope = funding_scope(result, &prior.service, &funding.basis);
        if funding.current_outpoint.is_none()
            || funding.consent.scope != scope
            || funding.consent.case != *case
            || funding.consent.id().0 != prior.service.funding_consent
            || funding.basis.schedule != schedule
            || funding.fee.remaining < fee
            || prior.usage.fee.checked_add(fee).is_none_or(|n| n > prior.service.budget.fee)
        {
            return Err(refuse("source response fee exceeds the original C funding and service limits"));
        }
        Ok(Some(CheckedAssignedSourceResponseV2 {
            fee: SourceFeeDeltaIntent {
                receipt_key: key,
                result: prior.result,
                funding_scope: scope,
                schedule,
                provider,
                amount: fee,
                accepted_response: response_material,
            },
            duty: duty.material,
            data_bytes,
            payment: None,
        }))
    }
}

// Do not take a duty whose canonical answer cannot be carried or
// retained under the very same limits used when the answer arrives.
fn pending_response_extent(
    opening: u64,
    native: crate::palw_positive_court_v2::coordinator::native_body::NativeBodyLimitsV2,
    limits: misaka_palw_positive_contract::journal::CaseJournalLimits,
) -> Result<(u64, u64), SourceErrorV2> {
    use crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2;
    let body = opening.checked_add(SOURCE_RESPONSE_BODY_OVERHEAD_V2).ok_or(SourceErrorV2::Budget)?;
    if opening == 0 || opening > native.max_opaque_bytes || body > native.max_body_bytes {
        return Err(SourceErrorV2::Budget);
    }
    let bytes = usize::try_from(body).map_err(|_| SourceErrorV2::Budget)?;
    let quote = limits.quote_lengths(bytes, std::iter::once(ASSIGNED_CASE_BOUNDARY_BYTES_V2)).map_err(|_| SourceErrorV2::Budget)?;
    Ok((body, quote.record_bytes))
}

impl AssignedSourceJournalReserveV2 {
    // pending_response_extent charges exactly one fixed native header per
    // opening. Neither that header nor journal framing earns a service fee.
    fn pending_quantity(&self) -> Result<SourceQuantityV2, PalwStateV2Error> {
        let headers = self.frames.checked_mul(SOURCE_RESPONSE_BODY_OVERHEAD_V2).ok_or_else(capacity)?;
        let body = self.capacity.transmitted_bytes;
        let opening_bytes = body.checked_sub(headers).ok_or_else(capacity)?;
        if self.capacity.retained_bytes != body || opening_bytes < self.frames || (self.frames == 0 && body != 0) {
            return Err(refuse("invalid pending source body reservation"));
        }
        Ok(SourceQuantityV2 { units: self.frames, opening_bytes })
    }
}

pub(in crate::palw_state_v2) mod payments;

// Preview requires the external archive check before UTXO application.
// Fold checks that same read against live rows. Replay instead checks the
// original accepted prefix and exact after-image, never today's pending R.
enum SourcePaymentPhaseV2<'a> {
    Preview,
    Fold(&'a PositiveAssignmentRawActionV2),
    Replay(AcceptedOrigin),
}

use crate::palw_positive_assignment_funds_v2::relay_registered_before_funding_v2 as prior_case_relay;

use crate::palw_positive_assignment_funds_v2::matches_funding_continuation_v2;

struct CaseSourcePaymentV2 {
    projection: Digest,
    funding: misaka_palw_positive_contract::rows::FundingRow,
    debit: NativeOutpoint,
    source_paid: u64,
    successor: Option<PendingCaseRelaySuccessorV2>,
}

struct PendingCaseRelaySuccessorV2 {
    custody: FundingRelayCustodyRowV2,
    predecessor: NativeOutpoint,
    original_funding: NativeOutpoint,
    original_contract: Digest,
    _lease: NativeDemandLeaseV1,
}

impl PendingCaseRelaySuccessorV2 {
    fn bind(mut self, origin: AcceptedOrigin, case_reservation: AcceptedMaterial) -> (FundingRelayCustodyRowV2, NativeDemandLeaseV1) {
        let reservation = crate::palw_positive_assignment_funds_v2::case_relay_rotation_reservation_v2(
            origin,
            case_reservation,
            self.custody.reservation,
        );
        self.custody.binding = Some(FundingRelayBindingV2 {
            origin,
            original_funding: self.original_funding,
            predecessor: Some(self.predecessor),
            original_contract: self.original_contract,
            reservation,
        });
        (self.custody, self._lease)
    }
}
use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementObligationV1, PalwSettlementOnceRowV1};

/// Residual floor for the C fee leg only. Unperformed requested units
/// remain reserved; payment of one receipt cannot release any other one.
/// Rebuilt from the authenticated BindResult quote, never the possibly
/// larger spending limit. Admission, record and relation headroom remains
/// reserved throughout r1. It confers no claim on any such fee.
#[derive(Clone, Copy)]
pub(super) struct CaseFeeReserve {
    catalog: u64,
    other: u64,
}

impl CaseFeeReserve {
    pub(super) fn new(quote: u64, catalog: u64) -> Result<Self, PalwStateV2Error> {
        let other = quote.checked_sub(catalog).filter(|v| *v != 0).ok_or_else(|| refuse("missing Case service reserve"))?;
        Ok(Self { catalog, other })
    }

    // At a retained r1 checkpoint only source units can have consumed
    // fees. Even unrequested catalog headroom is still part of this lock.
    fn intact(self, earned: u64, paid: u64, remaining: u64) -> bool {
        self.catalog
            .checked_sub(earned)
            .and_then(|headroom| self.after_payment(earned, paid, 0, headroom))
            .is_some_and(|needed| needed <= remaining)
    }

    pub(super) fn covers_services(self, measured: u64) -> bool {
        measured <= self.other
    }

    fn after_payment(self, earned: u64, paid: u64, outgoing: u64, pending: u64) -> Option<u64> {
        // The catalog is a lifetime ceiling, including already paid units.
        if earned.checked_add(pending)? > self.catalog {
            return None;
        }
        source_floor(earned, paid, outgoing, pending)?.checked_add(self.other)
    }
}

/// Reprice the original dimensions, including all attempts and the relay
/// tail. A larger payer limit or an equal total across legs is insufficient.
pub(in crate::palw_state_v2) fn retained_fee_reserve(
    m: &AssignmentAdmissionMaterialV2,
    a: &AssignmentRow,
    c: &CaseRow,
    f: &FundingRow,
) -> bool {
    let attempts = m.positive_policy.max_attempts;
    let source = &m.source;
    let Some(relations) = c.coverage.mandatory_relations.checked_mul(u64::from(attempts)) else { return false };
    let Ok((records, retention)) = crate::palw_positive_assignment_horizon_v2::case_record_and_retention_v2(
        &a.source_consent,
        &m.positive_policy,
        &m.funding_relay,
        m.job.exact_decode_tokens,
    ) else {
        return false;
    };
    let Ok((quote, catalog)) =
        m.native_preimages.case_fees.quote_counts(source.units, source.opening_bytes, relations, records, retention)
    else {
        return false;
    };
    f.basis.source_catalog == source.digest
        && c.service.source_catalog == source.digest
        && c.service.budget.witness_attempts == attempts
        && c.service.budget.fee >= catalog
        && f.basis.schedule == quote.schedule
        && quote.covered_by(f.basis.required_fee, f.basis.required_capital)
        && quote.covered_by(f.fee.initial, f.capital.remaining)
        && CaseFeeReserve::new(quote.fee, catalog).is_ok_and(|reserve| reserve.intact(c.usage.fee, f.fee.paid, f.fee.remaining))
}

pub(super) fn source_floor(earned: u64, paid: u64, outgoing: u64, pending: u64) -> Option<u64> {
    earned.checked_sub(paid)?.checked_sub(outgoing)?.checked_add(pending)
}

fn source_fee_obligation_v2(assignment: AssignmentId, fee: &SourceFeeDeltaIntent) -> PalwSettlementObligationV1 {
    PalwSettlementObligationV1::assignment_service_v2(assignment, fee.accepted_response.digest, fee.provider)
}

// The receipt vector stays live through the independent R2 lookup.
// Spending a Case coin must leave a replayable history and enough work
// for every previously accepted response, even at an exact budget edge.
struct SourcePaymentRoom {
    heap: u64,
    receipts: u64,
}

fn reserve_payment_body(
    schedule: &AssignmentWorkScheduleV2,
    reserve: &AssignedSourceJournalReserveV2,
    summary: AssignmentBodySummaryV2,
    (inputs, outputs): (usize, usize),
    work: &mut u64,
    heap: u64,
) -> Result<SourcePaymentRoom, PalwStateV2Error> {
    if summary.kind != 12 || summary.receipt_entries == 0 {
        return Err(refuse("Case source payment requires a nonempty op12"));
    }
    let heap = heap.checked_sub(summary.heap).ok_or_else(capacity)?;
    let controls = summary
        .receipt_entries
        .checked_mul(4)
        .and_then(|n| n.checked_add(inputs as u64))
        .and_then(|n| n.checked_add(outputs as u64))
        .ok_or_else(capacity)?;
    let body = schedule.court_body_work(summary.canonical_bytes).map_err(refuse)?;
    let rows = schedule.court_operation_work(0, controls, 0, 0).map_err(refuse)?;
    let left = work
        .checked_sub(body)
        .and_then(|n| n.checked_sub(rows))
        .ok_or_else(|| refuse("source settlement exceeds the remaining Case work"))?;
    reserve.protect_work(left)?;
    *work = left;
    Ok(SourcePaymentRoom { heap, receipts: summary.receipt_entries })
}

impl NativeAssignedCourtV2 {
    fn reserve_source_payment(
        &mut self,
        material: &AssignmentAdmissionMaterialV2,
        summary: AssignmentBodySummaryV2,
        tx: &crate::tx::Transaction,
        inputs: usize,
    ) -> Result<SourcePaymentRoom, PalwStateV2Error> {
        if tx.payload.len().checked_sub(3).map(|n| n as u64) != Some(summary.canonical_bytes) || tx.inputs.len() != inputs {
            return Err(refuse("Case source payment differs from the scanned carrier"));
        }
        let heap = self
            .available_heap
            .checked_sub(self.checker_heap)
            .and_then(|n| n.checked_sub(self.candidate_heap))
            .ok_or_else(capacity)?;
        reserve_payment_body(
            &material.native_preimages.source_policy.work,
            &self.source_reserve,
            summary,
            (inputs, tx.outputs.len()),
            &mut self.remaining_work,
            heap,
        )
    }

    fn qualify_case_relay_successor_v2(
        &mut self,
        state: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        funding: &FundingRow,
        (prior, continuation, continuation_amount): (&CaseRow, Option<NativeOutpoint>, u64),
        (daa, phase): (u64, SourcePaymentPhaseV2<'_>),
        remaining_heap: u64,
    ) -> Result<Option<PendingCaseRelaySuccessorV2>, PalwStateV2Error> {
        use crate::palw_positive_funding_relay_v2::{FundingRelayBodyErrorV2, verify_funding_relay_package_signatures_v2};
        let Some((minimum_service_cutoff, remaining)) = self.relay_envelope else {
            return Ok(None);
        };
        let mut quote = TirNativeRequestsV1::new();
        quote.exact_v1::<NativeRowValue>(3).map_err(PalwStateV2Error::NativeResource)?;
        quote.exact_v1::<FundingRelayRegistrationBodyV2>(1).map_err(PalwStateV2Error::NativeResource)?;
        quote.exact_v1::<u8>((2 * MAX_NATIVE_KEY_BYTES) as u64).map_err(PalwStateV2Error::NativeResource)?;
        let scratch = quote.bytes_v1();
        let signature_heap = remaining_heap.checked_sub(scratch).ok_or_else(capacity)?;
        let _lease = reserve_native_pending_requests_v1(scratch).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
        // Reopen the current bound pair before reading the pending pair.
        // Reuse the same row buffers and the original source-work budget.
        let predecessor = funding.current_outpoint.ok_or_else(missing)?;
        let assignment = backing.assignment();
        let aux = &state.kernel_route_state_v1().ok_or_else(missing)?.aux;
        if !payments::cursor::bound(aux, assignment, prior, funding, None, Some(minimum_service_cutoff)).map_err(refuse)? {
            return Err(refuse("Case payment lost its current bound relay"));
        }
        // Exhaustion still consumes the selected relay but needs no R2 slot.
        let Some(point) = continuation else { return Ok(None) };
        let remaining = remaining.checked_sub(1).ok_or_else(|| refuse("Case successor exceeds the original continuation capacity"))?;
        let rows = PositiveRowsV2::new(state);
        let purpose = RelayFundingPurposeV2::CaseC;
        let Some(NativeRowBody::FundingRelayAuthorization(auth)) =
            rows.read(NativeRowKey::FundingRelayAuthorization { funding: point, purpose }).map_err(refuse)?.map(|row| row.body)
        else {
            return Err(refuse("Case continuation needs an accepted successor relay"));
        };
        let NativeRowBody::FundingRelayCustody(custody) =
            required(state, NativeRowKey::FundingRelayCustody { funding: point, purpose })?
        else {
            return Err(missing());
        };
        let original_contract = funding.consent.id().0;
        custody.check_pair(&auth).map_err(refuse)?;
        crate::palw_positive_assignment_funds_v2::check_case_relay_continuation_account_v2(
            &auth.terms,
            assignment,
            funding,
            auth.origin,
        )
        .map_err(refuse)?;
        let accepted = match phase {
            SourcePaymentPhaseV2::Preview => None,
            SourcePaymentPhaseV2::Replay(origin) => Some(origin),
            SourcePaymentPhaseV2::Fold(action) => {
                if action.selected_parent() != backing.parent()
                    || !matches_funding_continuation_v2(
                        &action.transaction().outputs,
                        point.index,
                        continuation_amount,
                        action.current_output(),
                    )
                {
                    return Err(refuse("Case continuation absent from this selected parent's composed UTXO"));
                }
                let fees = action
                    .case_relay_fees_v2(custody.reservation, &auth.physical)
                    .ok_or_else(|| refuse("missing matching Case successor registration in the selected parent"))?;
                if auth.carrier_charge_material(fees).ok() != Some(auth.metadata_charge) {
                    return Err(missing());
                }
                Some(action.origin())
            }
        };
        if custody.binding.is_some()
            || auth.terms.funding_outpoint != point
            || !matches!(auth.terms.target, RelayTargetV2::Continuation { parent_spend, .. } if parent_spend == point.transaction)
            || auth.payer_key != funding.payer_key
            || auth.terms.expected_amount != continuation_amount
            || auth.origin.accepted_daa > daa
            || accepted.is_some_and(|at| at.accepted_daa != daa || !prior_case_relay(auth.origin, at))
            || daa >= auth.terms.funding_admission_before_daa
            || !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
                custody.covered_until_daa(&auth),
                auth.policy.rollback_margin_daa,
                assignment.source_consent.budget.retention_until,
                Some(minimum_service_cutoff),
            )
        {
            return Err(refuse("successor relay differs from the literal Case continuation or custody horizon"));
        }
        let body = custody.registration_body(&auth);
        let schedule = &backing.material().native_preimages.source_policy.work;
        let row_work = schedule.court_body_work(scratch).map_err(refuse)?;
        let signature_work = schedule.court_operation_work(2, 2, 0, 0).map_err(refuse)?;
        self.remaining_work = self
            .remaining_work
            .checked_sub(row_work)
            .and_then(|n| n.checked_sub(signature_work))
            .ok_or_else(|| refuse("Case successor relay replay work cap"))?;
        verify_funding_relay_package_signatures_v2(&body, &auth.payer_key, signature_heap.min(auth.quote.usage.heap_bytes)).map_err(
            |why| match why {
                FundingRelayBodyErrorV2::Native(why) => PalwStateV2Error::NativeResource(why),
                FundingRelayBodyErrorV2::Contract(why) => refuse(why),
            },
        )?;
        self.relay_envelope = Some((minimum_service_cutoff, remaining));
        Ok(Some(PendingCaseRelaySuccessorV2 {
            custody,
            predecessor,
            original_funding: funding.original_outpoint,
            original_contract,
            _lease,
        }))
    }

    /// Preflight op12 against the unique first receipts and actual current
    /// input. The enclosing writer owns the spend, updates and journal.
    fn qualify_case_source_payment_v2(
        &mut self,
        state: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        prior: &CaseRow,
        carriage: (&crate::tx::Transaction, &[crate::tx::UtxoEntry], u64),
        assignment: AssignmentId,
        receipts: &[AcceptedMaterial],
        (room, daa, phase): (SourcePaymentRoom, u64, SourcePaymentPhaseV2<'_>),
    ) -> Result<CaseSourcePaymentV2, PalwStateV2Error> {
        use crate::{
            palw_native_settlement_v1::conditional,
            palw_positive_assignment_funds_v2::{
                AssignmentLegDebitV2, case_cursor_value_v2, debit_assignment_leg_v2, native_assignment_outpoint_v2,
            },
        };
        let (tx, entries, carrier_fee) = carriage;
        if backing.assignment().id() != assignment
            || receipts.len() as u64 != room.receipts
            || receipts.len() as u64 > backing.material().native_preimages.source_policy.max_responses
        {
            return Err(refuse("source settlement has the wrong Assignment or receipt extent"));
        }
        let NativeRowBody::Funding(mut funding) = required(state, NativeRowKey::Funding(prior.case))? else {
            return Err(refuse("missing Case funding for settlement"));
        };
        // The archive pin belongs to the final selected prefix. Earlier
        // payments have their own pre-event journal and receipt order.
        let head = if matches!(&phase, SourcePaymentPhaseV2::Replay(_)) {
            let NativeRowBody::JournalHead(head) = required(state, NativeRowKey::JournalHead(prior.case))? else {
                return Err(refuse("source settlement pre-event journal"));
            };
            head
        } else {
            backing.pin().head
        };
        let mut projection = payments::Projection::begin(&funding, prior, &head)?;
        let debit = funding.current_outpoint.ok_or_else(missing)?;
        let point = native_assignment_outpoint_v2(debit);
        let locked = case_cursor_value_v2(&funding).map_err(|_| refuse("Case lock overflow"))?;
        if !conditional::locked_input(
            tx,
            entries,
            point,
            funding.last_settlement.map_or(funding.funding_origin, |s| s.origin),
            locked,
            &funding.consent.refund_payload.0,
        ) {
            return Err(refuse("settlement must spend the exact current Case UTXO"));
        }

        let provider = self.original_service.provider;
        let payee = self.original_service.recipient;
        let route = state.kernel_route_state_v1().ok_or_else(missing)?;
        let mut quote = TirNativeRequestsV1::new();
        quote.exact_v1::<BTreeNodeEnvelopeV1<Digest, ()>>(receipts.len() as u64).map_err(PalwStateV2Error::NativeResource)?;
        quote.exact_v1::<u8>(64).map_err(PalwStateV2Error::NativeResource)?;
        // The Assignment and its worker are read successively. The worker
        // key is the larger of the two and both lookups precede the loop.
        let role_key = NativeRowKey::AssignmentRole {
            assignment,
            role: misaka_palw_positive_contract::assignment::AssignmentRoleV2::Worker,
            bond: backing.assignment().bundle.terms.worker,
        };
        let key_bytes = borsh::object_length(&(2u16, 1u16, &role_key)).map_err(refuse)?;
        quote.exact_v1::<u8>(key_bytes as u64).map_err(PalwStateV2Error::NativeResource)?;
        let bytes = quote.bytes_v1();
        if bytes > room.heap {
            return Err(capacity());
        }
        let _scratch = reserve_native_pending_requests_v1(bytes).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
        if super::super::positive_assignment_funds::fixed_provider(&route.aux, assignment) != Some((provider, payee)) {
            return Err(refuse("source payment does not belong to the original selected worker"));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut spend = conditional::Spend::new(tx);
        for supplied in receipts {
            let checked =
                self.source_responses.get(&supplied.digest).ok_or_else(|| refuse("settlement receipt absent from Case replay"))?;
            let fee = &checked.fee;
            if fee.accepted_response != *supplied
                || fee.result != prior.result
                || fee.funding_scope != funding.consent.scope
                || fee.schedule != funding.basis.schedule
                || fee.provider != provider
                || !seen.insert(supplied.digest)
            {
                return Err(refuse("settlement receipt differs from its unique recovered duty"));
            }
            let NativeRowBody::ServiceReceipt(rooted) = required(state, fee.receipt_key)? else {
                return Err(refuse("settlement receipt is missing"));
            };
            let ledger = self.source_ledger.as_ref().ok_or_else(missing)?;
            let original = ledger.receipt(rooted.kind, rooted.source, rooted.unit).ok_or_else(missing)?;
            let price = ledger.unit_quote_v2(rooted.kind, rooted.source, rooted.unit).ok_or_else(missing)?;
            let charge = checked.charge(original, price)?;
            let obligation = source_fee_obligation_v2(assignment, fee);
            if !matches!(charge, crate::palw_positive_source_read_v2::PositiveSourceChargeV2::Earned { payment: None, .. })
                || *original != rooted
                || rooted.settlement.is_some()
                || rooted.response != *supplied
                || rooted.result != fee.result
                || rooted.provider != provider
                || rooted.duty != checked.duty
                || rooted.bytes != checked.data_bytes
                || route.aux.contains_key(&(PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec()))
                || spend.pay(&payee.0, fee.amount).is_err()
            {
                return Err(refuse("source receipt already paid or actual payment output differs"));
            }
            projection.receipt(&rooted, fee.amount)?;
        }
        let total = spend.paid();
        if total > funding.fee.remaining {
            return Err(refuse("source settlement exceeds remaining Case fees"));
        }
        let tail = spend
            .finish(entries.iter().map(|e| e.amount), &funding.consent.refund_payload.0, 0, 0)
            .map_err(|_| refuse("source settlement must preserve the remaining Case lock and ordinary change"))?;
        let continuation = tail.continued;
        if tail.external_fee != carrier_fee {
            return Err(refuse("Case funds cannot sponsor unrelated outputs or carrier fees"));
        }
        let ledger = self.source_ledger.as_ref().ok_or_else(missing)?;
        if self.settled_source_fee != funding.fee.paid || ledger.usage().fee != prior.usage.fee {
            return Err(refuse("source receipts differ from the current Case fee history"));
        }
        let protected = self
            .fee_reserve
            .after_payment(ledger.usage().fee, self.settled_source_fee, total, ledger.pending_fee_v2())
            .ok_or_else(|| refuse("inconsistent source obligations after partial settlement"))?;
        let remaining_fee =
            debit_assignment_leg_v2(funding.fee, AssignmentLegDebitV2 { paid: total, ..Default::default() }, protected)
                .map_err(refuse)?;
        let next = tail.continuation.map(|index| misaka_palw_positive_contract::rows::NativeOutpoint {
            transaction: misaka_palw_positive_contract::rows::NativeHash64(tx.id().as_bytes()),
            index,
        });
        drop(seen);
        drop(_scratch);
        let successor =
            self.qualify_case_relay_successor_v2(state, backing, &funding, (prior, next, continuation), (daa, phase), room.heap)?;
        funding.current_outpoint = next;
        funding.fee = remaining_fee;
        self.source_reserve.protect_work(self.remaining_work)?;
        let projection = projection.finish(successor.as_ref().map(|s| &s.custody))?;
        Ok(CaseSourcePaymentV2 { projection, funding, debit, successor, source_paid: total })
    }

    pub(super) fn replay_case_source_payment_v2(
        &mut self,
        backing: &NativeCommittedAssignedCaseV2,
        prefix: &PalwChainStateV2,
        after: &PalwChainStateV2,
        prior: &CaseRow,
        carriage: &NativeAcceptedCaseCarriageV2,
    ) -> Result<(AcceptedMaterial, u32), PalwStateV2Error> {
        use crate::palw_positive_court_v2::coordinator::assignment_body::{
            PositiveAssignmentNativeOperationV2, decode_assignment_body_v2,
        };
        let original = backing.material();
        let rules = NativeAssignmentRulesV2::from_original_material_data_v2(backing.assignment(), original).map_err(refuse)?;
        let raw = carriage.transaction().payload.get(3..).ok_or_else(missing)?;
        let limits = rules.body_limits().map_err(refuse)?;
        let summary =
            crate::palw_positive_court_v2::coordinator::assignment_body::scan_assignment_body_v2(raw, limits).map_err(refuse)?;
        let room = self.reserve_source_payment(original, summary, carriage.transaction(), carriage.entries().len())?;
        let decode_lease =
            reserve_native_pending_requests_v1(summary.heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
        let body = decode_assignment_body_v2(raw, limits).map_err(refuse)?;
        decode_lease.materialized_v1();
        let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } = body.operation else {
            return Err(refuse("Case settlement journal requires the literal op12"));
        };
        if case != prior.case {
            return Err(refuse("settlement journal names a different Case"));
        }
        let mut payment = self.qualify_case_source_payment_v2(
            prefix,
            backing,
            prior,
            (carriage.transaction(), carriage.entries(), carriage.fee()),
            assignment,
            &receipts,
            (room, carriage.origin().accepted_daa, SourcePaymentPhaseV2::Replay(carriage.origin())),
        )?;
        if let Some(successor) = payment.successor.take() {
            let (expected, _lease) = successor.bind(carriage.origin(), prior.reservation);
            let key = NativeRowKey::FundingRelayCustody { funding: expected.funding_outpoint, purpose: expected.purpose };
            if required(after, key)? != NativeRowBody::FundingRelayCustody(expected) {
                return Err(refuse("Case successor relay was not bound atomically with the historical payment"));
            }
        }
        let material = source_material(carriage.origin())?;
        payment.funding.last_settlement = Some(material);
        let mut expected_case = *prior;
        expected_case.last_event = carriage.origin();
        let paid = payment.source_paid;
        if required(after, NativeRowKey::Funding(case))? != NativeRowBody::Funding(payment.funding)
            || required(after, NativeRowKey::Case(case))? != NativeRowBody::Case(expected_case)
        {
            return Err(refuse("replayed source payment differs from the committed Case or funding rows"));
        }
        let route = after.kernel_route_state_v1().ok_or_else(missing)?;
        for (index, supplied) in receipts.iter().enumerate() {
            let checked = self.source_responses.get_mut(&supplied.digest).ok_or_else(missing)?;
            let fee = &checked.fee;
            let NativeRowBody::ServiceReceipt(original) = required(prefix, fee.receipt_key)? else {
                return Err(refuse("missing pre-payment source receipt"));
            };
            let obligation = source_fee_obligation_v2(assignment, fee);
            let expected = settle_first_response(original, assignment, obligation, *supplied, material)?;
            let id = obligation.id_v1();
            let recorded = route.aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, id.to_vec())).ok_or_else(missing)?;
            let marker: PalwSettlementOnceRowV1 = borsh::from_slice(recorded).map_err(refuse)?;
            marker.validate_v1(&id).map_err(refuse)?;
            if checked.payment.is_some()
                || required(after, fee.receipt_key)? != NativeRowBody::ServiceReceipt(expected)
                || marker
                    != crate::palw_state_v2::positive_assignment_funds::assignment_marker(
                        obligation,
                        payment.debit,
                        fee.amount,
                        carriage.origin().accepted_daa,
                    )
            {
                return Err(refuse("source settlement receipt or once marker differs from replay"));
            }
            // qualify_case_source_payment_v2 checked this exact output against
            // the receipt at this index before the committed rows were read.
            checked.payment = Some((material, payment.debit, u32::try_from(index).map_err(refuse)?));
        }
        self.settled_source_fee = self.settled_source_fee.checked_add(paid).ok_or_else(capacity)?;
        Ok((material, u32::try_from(receipts.len()).map_err(refuse)?))
    }
}

impl TransitionBuilder<'_> {
    pub(in crate::palw_state_v2) fn apply_case_source_settlement_v2(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        assignment: AssignmentId,
        case: CaseId,
        receipts: &[AcceptedMaterial],
        summary: AssignmentBodySummaryV2,
    ) -> Result<(), PalwStateV2Error> {
        if !self.params.settlement_once_active_at(ctx.daa_score) {
            return Err(refuse("actual settlement-once owner is dormant"));
        }
        let (backing, mut machine, mut prior) = self.prepare_case_subject_v2(action, case, None)?;
        let origin = action.origin();
        let room = machine.reserve_source_payment(backing.material(), summary, action.transaction(), action.entries().len())?;
        let mut payment = machine.qualify_case_source_payment_v2(
            &self.state,
            backing,
            &prior,
            (action.transaction(), action.entries(), action.fee()),
            assignment,
            receipts,
            (room, ctx.daa_score, SourcePaymentPhaseV2::Fold(action)),
        )?;
        let material = source_material(origin)?;
        payment.funding.last_settlement = Some(material);
        self.state.check_assignment_debit_points_v2(action.transaction(), payment.funding.current_outpoint)?;
        let journal = self.prepare_assigned_case_journal_v2(
            backing,
            misaka_palw_positive_contract::journal::CaseJournalEventKind::NativeTransaction,
            &machine.source_reserve,
        )?;
        // The active raw op12 owns the enclosing checkpoint, including every
        // once marker, source receipt, funding row and retained journal entry.
        for supplied in receipts {
            let checked = machine.source_responses.get(&supplied.digest).ok_or_else(missing)?;
            let fee = &checked.fee;
            let obligation = source_fee_obligation_v2(assignment, fee);
            let NativeRowBody::ServiceReceipt(original) = required(&self.state, fee.receipt_key)? else {
                return Err(refuse("source payment lost its actual receipt"));
            };
            let receipt = settle_first_response(original, assignment, obligation, *supplied, material)?;
            self.write_assignment_once_v2(obligation, payment.debit, fee.amount, ctx.daa_score)?;
            self.write_assignment_aux_v2(NativeRowBody::ServiceReceipt(receipt))?;
        }
        prior.last_event = origin;
        if let Some(successor) = payment.successor.take() {
            let (custody, _lease) = successor.bind(origin, prior.reservation);
            self.write_assignment_aux_v2(NativeRowBody::FundingRelayCustody(custody))?;
        }
        self.write_assignment_aux_v2(NativeRowBody::Funding(payment.funding))?;
        self.write_assignment_aux_v2(NativeRowBody::Case(prior))?;
        self.write_prepared_assigned_case_journal_v2(journal)
    }
}

/// The exact Case settlement validated from rooted history and populated
/// inputs. The ordinary script check and the accepted-event fold still run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualifiedCaseSourceSpendV2 {
    assignment: AssignmentId,
    provider: PrincipalId,
    evidence: AssignmentUtxoDebitV2,
    daa: u64,
    projection: Digest,
    full_transaction: Digest,
    transaction: crate::TransactionId,
    debit: crate::tx::TransactionOutpoint,
    continuation: Option<crate::tx::TransactionOutpoint>,
}
impl crate::palw_native_resource_v1::NativeHeapV1 for QualifiedCaseSourceSpendV2 {
    fn native_heap_v1(&self, _: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        crate::palw_native_resource_v1::NativeCoverageV1::zero()
    }
}
impl QualifiedCaseSourceSpendV2 {
    pub fn matches_v2(&self, transaction: &crate::tx::Transaction, entries: &[crate::tx::UtxoEntry]) -> bool {
        transaction.id() == self.transaction
            && transaction.id_is_current()
            && crate::hashing::tx::hash(transaction) == self.evidence.carrier_hash
            && crate::palw_positive_assignment_case_material_v2::assigned_case_inputs_id_v2(transaction.id(), entries)
                == Ok(self.evidence.inputs)
    }

    /// A qualified candidate has no accepted position. Bind the actual
    /// populated spend only after the native UTXO pass has accepted it.
    pub fn with_accepted_utxo_v2(
        mut self,
        parent: crate::BlockHash,
        carrier_block: crate::BlockHash,
        ordinal: usize,
        transaction: &crate::tx::Transaction,
        entries: &[crate::tx::UtxoEntry],
        fee: u64,
    ) -> Result<Self, AssignmentFundsErrorV2> {
        if !self.matches_v2(transaction, entries) {
            return Err(AssignmentFundsErrorV2::Input);
        }
        self.evidence = self.evidence.accepted(parent, carrier_block, ordinal, fee)?;
        Ok(self)
    }

    pub fn debit_v2(&self) -> crate::tx::TransactionOutpoint {
        self.debit
    }
    pub fn continuation_v2(&self) -> Option<crate::tx::TransactionOutpoint> {
        self.continuation
    }
}

pub fn qualify_case_source_spend_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    transaction: &crate::tx::Transaction,
    entries: &[crate::tx::UtxoEntry],
    daa: u64,
) -> Result<QualifiedCaseSourceSpendV2, PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2;
    use crate::palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeOperationV2, decode_assignment_body_v2, scan_assignment_body_v2,
    };
    if transaction.payload.get(..3) != Some(&[1, 0, 176])
        || transaction.payload.get(7) != Some(&12)
        || transaction.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || !transaction.id_is_current()
        || state.state_root() != backing.parent_state_root()
    {
        return Err(refuse("Case spend differs from the actual selected-parent funding or carrier"));
    }
    let assignment = backing.assignment();
    let rules = NativeAssignmentRulesV2::from_original_material_data_v2(assignment, backing.material()).map_err(refuse)?;
    let limits = rules.body_limits().map_err(refuse)?;
    let raw = &transaction.payload[3..];
    let summary = scan_assignment_body_v2(raw, limits).map_err(refuse)?;
    let decode_lease =
        reserve_native_pending_requests_v1(summary.heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
    let body = decode_assignment_body_v2(raw, limits).map_err(refuse)?;
    decode_lease.materialized_v1();
    let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment: supplied, case: Some(case), receipts } = body.operation
    else {
        return Err(refuse("Case spend must name its Case"));
    };
    if supplied != assignment.id() || case != backing.pin().case {
        return Err(refuse("Case spend names a different Assignment or Case"));
    }
    let (_, bundle, pin) = backing.anchor().reopen(state, supplied)?;
    if pin != *backing.pin() {
        return Err(missing());
    }
    let evidence = AssignmentUtxoDebitV2::populated(backing.parent(), transaction, entries).map_err(refuse)?;
    let mut machine = replay_assigned_court_history_v2(state, backing, &bundle)?;
    let room = machine.reserve_source_payment(backing.material(), summary, transaction, entries.len())?;
    let payment = machine.qualify_case_source_payment_v2(
        state,
        backing,
        &bundle.case,
        (transaction, entries, evidence.fee),
        supplied,
        &receipts,
        (room, daa, SourcePaymentPhaseV2::Preview),
    )?;
    super::super::positive_assignment_materials::check_case_append_v2(
        backing,
        &machine.source_reserve,
        borsh::object_length(transaction).map_err(refuse)?,
    )?;
    Ok(QualifiedCaseSourceSpendV2 {
        assignment: supplied,
        provider: principal(&assignment.worker_key),
        evidence,
        daa,
        projection: payment.projection,
        full_transaction: payments::carrier(transaction)?,
        transaction: transaction.id(),
        debit: native_assignment_outpoint_v2(payment.debit),
        continuation: payment.funding.current_outpoint.map(native_assignment_outpoint_v2),
    })
}

#[cfg(test)]
mod selected_source_tests {
    use super::*;
    use misaka_palw_positive_contract::identity::{CaseId, PrincipalId, ResultId};

    #[test]
    fn reserved_source_price_excludes_each_native_header_and_all_journal_framing() {
        let mut reserve = AssignedSourceJournalReserveV2::EMPTY;
        assert_eq!(reserve.pending_quantity().unwrap(), SourceQuantityV2::default());
        let body = 2 * SOURCE_RESPONSE_BODY_OVERHEAD_V2 + 91 + 73;
        reserve.frames = 2;
        reserve.bytes = body + 512;
        reserve.capacity.transmitted_bytes = body;
        reserve.capacity.retained_bytes = body;
        assert_eq!(reserve.pending_quantity().unwrap(), SourceQuantityV2 { units: 2, opening_bytes: 164 });
        reserve.capacity.retained_bytes -= 1;
        assert!(reserve.pending_quantity().is_err());
        reserve.capacity.transmitted_bytes = 2 * SOURCE_RESPONSE_BODY_OVERHEAD_V2;
        reserve.capacity.retained_bytes = reserve.capacity.transmitted_bytes;
        assert!(reserve.pending_quantity().is_err());
        reserve.frames = u64::MAX;
        assert!(reserve.pending_quantity().is_err());
    }

    #[test]
    fn pending_source_duty_must_fit_the_actual_answer_and_its_prefix_material_before_acceptance() {
        use crate::palw_positive_assignment_case_material_v2::ASSIGNED_CASE_BOUNDARY_BYTES_V2;
        use crate::palw_positive_court_v2::coordinator::native_body::NativeBodyLimitsV2;
        use misaka_palw_positive_contract::journal::{CaseJournalAux, CaseJournalLimits};
        let opening = 91;
        let body = opening + SOURCE_RESPONSE_BODY_OVERHEAD_V2;
        let extent = body + super::super::super::positive_assignment_materials::ASSIGNED_CASE_FOLLOWUP_RECORD_OVERHEAD_V2 as u64;
        let total = body + ASSIGNED_CASE_BOUNDARY_BYTES_V2 as u64;
        let native = NativeBodyLimitsV2 { max_body_bytes: body, max_opaque_bytes: opening, max_exact_relations: 1, max_signatures: 2 };
        let journal = CaseJournalLimits {
            max_record_bytes: extent,
            max_payload_bytes: body,
            max_aux_entries: 1,
            max_aux_preimage_bytes: ASSIGNED_CASE_BOUNDARY_BYTES_V2 as u64,
            max_total_preimage_bytes: total,
            max_logical_heap_bytes: total + size_of::<CaseJournalAux>() as u64,
        };
        assert_eq!(pending_response_extent(opening, native, journal).unwrap(), (body, extent));
        assert!(pending_response_extent(0, native, journal).is_err());
        assert!(pending_response_extent(u64::MAX, native, journal).is_err());
        assert!(pending_response_extent(opening, NativeBodyLimitsV2 { max_opaque_bytes: opening - 1, ..native }, journal).is_err());
        assert!(pending_response_extent(opening, NativeBodyLimitsV2 { max_body_bytes: body - 1, ..native }, journal).is_err());
        for short in [
            CaseJournalLimits { max_record_bytes: extent - 1, ..journal },
            CaseJournalLimits { max_total_preimage_bytes: total - 1, ..journal },
            CaseJournalLimits { max_logical_heap_bytes: journal.max_logical_heap_bytes - 1, ..journal },
        ] {
            assert!(pending_response_extent(opening, native, short).is_err());
        }
    }

    #[test]
    fn source_payment_reserves_the_literal_op12_body_and_response_work_before_any_debit() {
        use crate::palw_positive_court_v2::coordinator::assignment_body::{
            AssignmentBodyLimitsV2, PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2, encode_assignment_body_v2,
            scan_assignment_body_v2,
        };
        let schedule = AssignmentWorkScheduleV2 {
            version: 2,
            revision: 1,
            per_codec_step: 2,
            per_hash_byte: 3,
            per_signature: 7,
            per_element: 1,
            per_term: 1,
            per_io_byte: 1,
            per_control: 11,
        };
        let limits = AssignmentBodyLimitsV2 {
            max_body_bytes: 4096,
            max_layout_bytes: 4096,
            max_layout_entries: 1,
            max_settlement_receipts: 2,
            max_outer_signatures: 3,
            max_decode_heap: 4 * 1024 * 1024,
        };
        let mut held = AssignedSourceJournalReserveV2::EMPTY;
        held.capacity.additional_work = 73;
        let (_, _, case, funding, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let response = |n| AcceptedMaterial {
            origin: AcceptedOrigin { carrier_transaction: NativeHash64([n; 64]), ..funding.funding_origin },
            digest: Digest([n; 64]),
        };
        for n in 0..=2u8 {
            let body = PositiveAssignmentNativeBodyV2 {
                version: 2,
                revision: 1,
                operation: PositiveAssignmentNativeOperationV2::SettleAssignment {
                    assignment: AssignmentId(Digest([7; 64])),
                    case: Some(case.case),
                    receipts: (1..=n).map(response).collect(),
                },
            };
            let raw = encode_assignment_body_v2(&body, limits).unwrap();
            let summary = scan_assignment_body_v2(&raw, limits).unwrap();
            assert!(canonical_equal(&body, &raw));
            assert!(!canonical_equal(&body, &raw[..raw.len() - 1]));
            let outputs = usize::from(n) + 2;
            let debit = 5 * raw.len() as u64 + 11 * (1 + 4 * u64::from(n) + 2 + outputs as u64);
            let required = debit + held.capacity.additional_work;
            let reserve = |work: &mut u64, heap| reserve_payment_body(&schedule, &held, summary, (2, outputs), work, heap);
            let mut remaining = required;
            assert!(reserve(&mut remaining, summary.heap - 1).is_err());
            assert_eq!(remaining, required);
            if n == 0 {
                assert!(reserve(&mut remaining, summary.heap).is_err());
                continue;
            }
            let room = reserve(&mut remaining, summary.heap + 17).unwrap();
            assert_eq!((remaining, room.heap, room.receipts), (73, 17, u64::from(n)));
            let mut short = required - 1;
            assert!(reserve(&mut short, summary.heap + 17).is_err());
            assert_eq!(short, required - 1);
            let mut overflow = u64::MAX;
            let oversized = AssignmentBodySummaryV2 { canonical_bytes: u64::MAX, ..summary };
            assert!(reserve_payment_body(&schedule, &held, oversized, (2, outputs), &mut overflow, summary.heap).is_err());
            assert_eq!(overflow, u64::MAX);
        }
    }

    #[test]
    fn case_source_rotation_uses_the_output_after_all_receipts_and_an_unspent_lock() {
        use crate::tx::{ScriptPublicKey, TransactionOutput, UtxoEntry};
        let service = ScriptPublicKey::from_vec(0, vec![1]);
        let payer = ScriptPublicKey::from_vec(0, vec![2]);
        let outputs = [
            TransactionOutput::new(3, service.clone()),
            TransactionOutput::new(7, service.clone()),
            TransactionOutput::new(7, payer.clone()),
        ];
        let remaining = UtxoEntry::new(7, payer.clone(), 4, false);
        assert!(matches_funding_continuation_v2(&outputs, 2, 7, Some(&remaining)));
        assert!(!matches_funding_continuation_v2(&outputs, 1, 7, Some(&remaining)));
        assert!(!matches_funding_continuation_v2(&outputs[..2], 2, 7, Some(&remaining)));
        assert!(!matches_funding_continuation_v2(&outputs, 2, 7, None));
        assert!(!matches_funding_continuation_v2(&outputs, 2, 8, Some(&remaining)));
        for changed in
            [UtxoEntry::new(7, service, 4, false), UtxoEntry::new(7, payer.clone(), 4, true), UtxoEntry::new(6, payer, 4, false)]
        {
            assert!(!matches_funding_continuation_v2(&outputs, 2, 7, Some(&changed)));
        }
    }

    #[test]
    fn case_cursor_replays_only_first_response_spends_between_court_events() {
        let (_, _, _, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let event = AcceptedMaterial {
            origin: AcceptedOrigin {
                carrier_transaction: NativeHash64([88; 64]),
                event_ordinal: 0,
                accepted_tx_ordinal: f.funding_origin.accepted_tx_ordinal + 1,
                ..f.funding_origin
            },
            digest: Digest([88; 64]),
        };
        f.last_settlement = None;
        let original = f.clone();
        assert!(matches_source_cursor(&f, &original, 0, None));
        f.last_settlement = Some(event);
        f.current_outpoint = Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: 2 });
        f.fee.remaining -= 4;
        f.fee.paid += 4;
        let payment = Some((event, 2));
        assert!(matches_source_cursor(&f, &original, 4, payment));
        assert!(!matches_source_cursor(&f, &original, 4, None));
        assert!(!matches_source_cursor(&f, &original, 4, Some((event, 1))));
        assert!(!matches_source_cursor(&original, &original, 4, payment));
        let mut other = f.clone();
        other.liability.digest.0[0] ^= 1;
        assert!(!matches_source_cursor(&other, &original, 4, payment));
        other = f.clone();
        other.capital.remaining -= 1;
        other.capital.refunded += 1;
        assert!(!matches_source_cursor(&other, &original, 4, payment));
        other = f.clone();
        other.fee.paid -= 1;
        other.fee.remaining += 1;
        assert!(!matches_source_cursor(&other, &original, 4, payment));
        other = f;
        other.last_settlement.as_mut().unwrap().origin.accepting_block.0[0] ^= 1;
        assert!(!matches_source_cursor(&other, &original, 4, payment));
    }

    #[test]
    fn source_debits_keep_other_case_services_and_never_restore_spent_catalog_capacity() {
        let reserve = CaseFeeReserve::new(32, 23).unwrap();
        assert_eq!(reserve.after_payment(0, 0, 0, 0), Some(9));
        assert_eq!(reserve.after_payment(15, 4, 6, 8), Some(22));
        assert_eq!(reserve.after_payment(15, 10, 0, 8), Some(22));
        assert_eq!(reserve.after_payment(23, 10, 13, 0), Some(9));
        assert_eq!(reserve.after_payment(23, 23, 0, 1), None);
        assert_eq!(reserve.after_payment(15, 4, 12, 8), None);
        assert_eq!(reserve.after_payment(u64::MAX, u64::MAX, 0, 1), None);
        assert!(CaseFeeReserve::new(23, 23).is_err());
        assert!(CaseFeeReserve::new(22, 23).is_err());
        let edge = CaseFeeReserve::new(u64::MAX, u64::MAX - 1).unwrap();
        assert_eq!(edge.after_payment(1, 0, 0, u64::MAX - 2), Some(u64::MAX));
    }

    #[test]
    fn retained_case_reprices_each_leg_and_protects_unrequested_catalog_after_partial_debit() {
        use crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2;
        let prices = AssignmentCaseFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 2,
            per_source_unit: 3,
            per_source_opening_byte: 4,
            per_checked_relation: 5,
            per_record_byte: 6,
            capital_per_retained_byte: 7,
        };
        let (quote, catalog) = prices.quote_counts(2, 9, 4, 8, 10).unwrap();
        assert_eq!((catalog, quote.fee, quote.capital), (42, 112, 70));
        assert!(quote.covered_by(112, 70));
        assert!(quote.covered_by(113, 71));
        assert!(!quote.covered_by(111, 71));
        assert!(!quote.covered_by(113, 69));
        let reserve = CaseFeeReserve::new(quote.fee, catalog).unwrap();
        assert!(reserve.intact(27, 19, 93));
        assert!(!reserve.intact(27, 19, 92));
        assert!(!reserve.intact(18, 19, 93));
        assert!(!reserve.intact(43, 19, 999));
        assert!(reserve.intact(42, 42, 70));
        assert!(prices.quote_counts(2, 9, 4, u64::MAX, 10).is_err());
        assert!(prices.quote_counts(2, 9, 4, 8, u64::MAX).is_err());
    }

    #[test]
    fn case_partial_payment_reserves_unpaid_first_units_and_outstanding_duties() {
        use crate::palw_positive_assignment_funds_v2::{AssignmentLegDebitV2, debit_assignment_leg_v2};
        use misaka_palw_positive_contract::rows::BalanceLeg;
        let protected = source_floor(15, 4, 6, 8).unwrap();
        assert_eq!(protected, 13);
        let spend = |remaining| {
            debit_assignment_leg_v2(
                BalanceLeg { initial: remaining + 4, paid: 4, remaining, burned: 0, refunded: 0 },
                AssignmentLegDebitV2 { paid: 6, ..Default::default() },
                protected,
            )
        };
        assert_eq!(spend(19).unwrap().remaining, 13);
        assert!(spend(18).is_err());
        assert_eq!(source_floor(15, 10, 0, 8), Some(13));
        assert_eq!(source_floor(15, 4, 0, 8), Some(19));
        assert_eq!(source_floor(15, 4, 11, 8), Some(8));
        assert_eq!(source_floor(15, 4, 12, 8), None);
        assert_eq!(source_floor(15, 16, 0, 0), None);
        assert_eq!(source_floor(u64::MAX, 0, 0, 1), None);
    }

    #[test]
    fn next_first_response_tracks_accepted_order_payment_and_detach_at_equal_daa() {
        let at = |n: u8, blue, ordinal| AcceptedMaterial {
            digest: Digest([n; 64]),
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([blue as u8; 64]),
                carrier_block: NativeHash64([19; 64]),
                carrier_transaction: NativeHash64([n; 64]),
                accepted_tx_ordinal: ordinal,
                event_ordinal: 0,
                accepted_daa: 5,
                accepted_blue_score: blue,
            },
        };
        let first = |unit, accepted_response| CheckedAssignedSourceResponseV2 {
            fee: SourceFeeDeltaIntent {
                receipt_key: NativeRowKey::ServiceReceipt {
                    case: CaseId(Digest([1; 64])),
                    kind: SourceKind::Input,
                    source: Digest([2; 64]),
                    unit,
                },
                result: ResultId(Digest([3; 64])),
                funding_scope: FundingScopeId(Digest([4; 64])),
                schedule: Digest([5; 64]),
                provider: PrincipalId(Digest([6; 64])),
                amount: 7,
                accepted_response,
            },
            duty: at(20, 6, 1),
            data_bytes: 18,
            payment: None,
        };
        let mut rows = [first(0, at(1, 8, 1)), first(1, at(2, 7, 4)), first(2, at(3, 7, 3))];
        let next = |items: &[CheckedAssignedSourceResponseV2]| earliest_unpaid(items.iter()).map(|r| r.fee.accepted_response);
        let paid = Some((at(9, 9, 1), NativeOutpoint { transaction: NativeHash64([11; 64]), index: 1 }, 0));
        assert_eq!(next(&rows), Some(at(3, 7, 3)));
        rows[2].payment = paid;
        assert_eq!(next(&rows), Some(at(2, 7, 4)));
        rows[1].payment = paid.map(|(m, p, _)| (m, p, 1));
        assert_eq!(next(&rows), Some(at(1, 8, 1)));
        rows[0].payment = paid.map(|(m, p, _)| (m, p, 2));
        assert_eq!(next(&rows), None);
        for row in &mut rows {
            row.payment = None
        }
        assert_eq!(next(&rows), Some(at(3, 7, 3)));
        assert_eq!(next(&[]), None);
    }

    #[test]
    fn case_source_replay_rejects_equal_value_reassignment_and_stale_payment_after_detach() {
        let event = |n: u8| AcceptedMaterial {
            digest: Digest([n; 64]),
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([1; 64]),
                carrier_block: NativeHash64([2; 64]),
                carrier_transaction: NativeHash64([n; 64]),
                accepted_tx_ordinal: n.into(),
                event_ordinal: 0,
                accepted_daa: 5,
                accepted_blue_score: 7,
            },
        };
        let registered = event(6).origin;
        let debit = AcceptedOrigin { accepting_block: NativeHash64([3; 64]), accepted_blue_score: 8, ..event(9).origin };
        assert!(prior_case_relay(registered, debit));
        assert!(!prior_case_relay(registered, event(9).origin));
        assert!(!prior_case_relay(registered, AcceptedOrigin { accepted_blue_score: 7, ..debit }));
        assert!(!prior_case_relay(registered, AcceptedOrigin { accepted_daa: 4, ..debit }));
        assert!(!prior_case_relay(registered, AcceptedOrigin { carrier_transaction: registered.carrier_transaction, ..debit }));
        let r = ServiceReceiptRow {
            case: CaseId(Digest([2; 64])),
            kind: SourceKind::Input,
            source: Digest([4; 64]),
            unit: 0,
            result: ResultId(Digest([5; 64])),
            duty: event(6),
            response: event(7),
            provider: PrincipalId(Digest([8; 64])),
            bytes: 17,
            additional_work: 14,
            settlement: Some(event(9)),
        };
        let input = NativeOutpoint { transaction: NativeHash64([3; 64]), index: 1 };
        let mut checked = CheckedAssignedSourceResponseV2 {
            fee: SourceFeeDeltaIntent {
                receipt_key: NativeRowBody::ServiceReceipt(r).key(),
                result: r.result,
                funding_scope: FundingScopeId(Digest([9; 64])),
                schedule: Digest([10; 64]),
                provider: r.provider,
                amount: 9,
                accepted_response: r.response,
            },
            duty: r.duty,
            data_bytes: r.bytes,
            payment: Some((event(9), input, 1)),
        };
        let point = crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2(input);
        let unpaid = ServiceReceiptRow { settlement: None, ..r };
        let assignment = AssignmentId(Digest([41; 64]));
        let obligation = source_fee_obligation_v2(assignment, &checked.fee);
        let post = |row, response, material| settle_first_response(row, assignment, obligation, response, material);
        assert_eq!(post(unpaid, event(7), event(9)).unwrap(), r);
        assert!(post(r, event(7), event(9)).is_err());
        assert!(post(unpaid, event(8), event(9)).is_err());
        assert!(post(unpaid, event(7), event(7)).is_err());
        assert!(post(unpaid, event(7), AcceptedMaterial { digest: event(8).digest, ..event(9) }).is_err());
        let paid = Some((point, 9));
        use crate::palw_positive_source_read_v2::PositiveSourceChargeV2::Earned;
        let quote = SourceServiceFeeV2 { schedule: checked.fee.schedule, funding_scope: checked.fee.funding_scope, amount: 9 };
        let transfer = crate::palw_positive_source_read_v2::PositiveSourceTransferV2 {
            accepted: event(9),
            debit: point,
            output: crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2(NativeOutpoint {
                transaction: event(9).origin.carrier_transaction,
                index: 1,
            }),
        };
        assert_eq!(checked.charge(&unpaid, quote).unwrap(), Earned { duty: r.duty, response: r.response, payment: Some(transfer) });
        assert!(checked.charge(&r, quote).is_err());
        assert!(checked.charge(&unpaid, SourceServiceFeeV2 { amount: 8, ..quote }).is_err());
        assert!(checked.charge(&unpaid, SourceServiceFeeV2 { schedule: Digest([7; 64]), ..quote }).is_err());
        assert!(checked.charge(&unpaid, SourceServiceFeeV2 { funding_scope: FundingScopeId(Digest([7; 64])), ..quote }).is_err());
        assert!(checked.matches_selected(&unpaid, &r, paid));
        for other in [
            ServiceReceiptRow { unit: 1, ..r },
            ServiceReceiptRow { additional_work: 15, ..r },
            ServiceReceiptRow { duty: event(5), ..r },
            ServiceReceiptRow { response: event(8), ..r },
            ServiceReceiptRow { settlement: Some(event(10)), ..r },
            ServiceReceiptRow { provider: PrincipalId(Digest([11; 64])), ..r },
        ] {
            assert!(!checked.matches_selected(&unpaid, &other, paid));
        }
        assert!(!checked.matches_selected(&unpaid, &r, Some((point, 8))));
        assert!(!checked.matches_selected(&unpaid, &r, Some((crate::tx::TransactionOutpoint { index: 0, ..point }, 9))));
        assert!(!checked.matches_selected(&unpaid, &unpaid, None));
        checked.payment = None;
        assert_eq!(checked.charge(&unpaid, quote).unwrap(), Earned { duty: r.duty, response: r.response, payment: None });
        assert!(checked.matches_selected(&unpaid, &unpaid, None));
        assert!(!checked.matches_selected(&unpaid, &r, paid));
    }
}
