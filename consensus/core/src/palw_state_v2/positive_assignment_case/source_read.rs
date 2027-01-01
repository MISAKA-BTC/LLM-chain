//! Read projection of the same authenticated Case replay used by the writer.
//! A snapshot alone is not a live service authorization. Consensus must bind it
//! to its own publication/import generation and current real funding UTXO.
mod candidate;
use super::source::capacity;
use super::*;
use crate::{
    palw_positive_assignment_funds_v2::native_assignment_outpoint_v2,
    palw_positive_source_read_v2::{
        PositiveSourceBasisV2, PositiveSourceChargeV2, PositiveSourcePaymentV2, PositiveSourceReadBoundsV2, PositiveSourceReadErrorV2,
        PositiveSourceUnitBoundsV2, SourceQuantityV2,
    },
    tx::{TransactionOutpoint, UtxoEntry},
};
use misaka_palw_positive_contract::{
    funding::funding_scope,
    identity::RequestId,
    messages::{MinerDataStatus, SourceRequest},
    rows::FundingRow,
};

/// Private construction requires replay of the full rooted native archive.
/// This intentionally does not implement the live `PositiveSourceReadV2` port.
pub struct NativeAssignedSourceSnapshotV2 {
    request: SourceRequest,
    result: MinerResultCommit,
    bounds: PositiveSourceReadBoundsV2,
    units: Vec<(PositiveSourceUnitBoundsV2, MinerDataStatus)>,
    funding: FundingRow,
    _lease: NativeDemandLeaseV1,
}
fn current_locked(funding: &FundingRow) -> Option<u64> {
    crate::palw_positive_assignment_funds_v2::case_cursor_value_v2(funding).ok()
}

impl NativeAssignedSourceSnapshotV2 {
    pub fn request(&self) -> &SourceRequest {
        &self.request
    }
    pub fn result(&self) -> &MinerResultCommit {
        &self.result
    }
    pub fn bounds(&self) -> PositiveSourceReadBoundsV2 {
        self.bounds
    }
    pub fn unit(&self, unit: u64) -> Result<(PositiveSourceUnitBoundsV2, MinerDataStatus), PositiveSourceReadErrorV2> {
        let index =
            unit.checked_sub(self.request.first).and_then(|n| usize::try_from(n).ok()).ok_or(PositiveSourceReadErrorV2::Range)?;
        self.units.get(index).copied().ok_or(PositiveSourceReadErrorV2::Range)
    }
    pub fn funding_outpoint(&self) -> Option<TransactionOutpoint> {
        self.funding.current_outpoint.map(native_assignment_outpoint_v2)
    }
    pub fn funding_utxo_matches(&self, entry: Option<&UtxoEntry>) -> bool {
        matches_case_coin(&self.funding, entry)
    }
}

fn matches_case_coin(funding: &FundingRow, entry: Option<&UtxoEntry>) -> bool {
    if crate::palw_positive_assignment_funds_v2::case_service_position_v2(funding).is_err() {
        return false;
    }
    match (funding.current_outpoint, entry) {
        (None, None) => current_locked(funding) == Some(0),
        (Some(point), Some(entry)) => crate::palw_positive_assignment_funds_v2::case_funding_coin_matches_v2(
            funding,
            native_assignment_outpoint_v2(point),
            entry,
        ),
        _ => false,
    }
}

/// Resolve only accepted op3 requests and literal op4 first receipts. The
/// caller supplies its native selected-parent archive, not a peer journal.
pub fn replay_assigned_source_snapshot_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    request: RequestId,
    result: ResultId,
    now: u64,
) -> Result<NativeAssignedSourceSnapshotV2, PalwStateV2Error> {
    replay_assigned_source_projection_v2(state, backing, request, result, now, None).map(|(read, _)| read)
}

/// Request a unit's accounting from the same replay without changing the
/// duty projection or growing its per-unit allocation.
pub fn replay_assigned_source_projection_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    request: RequestId,
    result: ResultId,
    now: u64,
    inspect: Option<u64>,
) -> Result<(NativeAssignedSourceSnapshotV2, Option<PositiveSourcePaymentV2>), PalwStateV2Error> {
    replay_assigned_source_lookup_v2(state, backing, result, now, Some((request, inspect)))?.ok_or_else(missing)
}

/// An explicit request optionally inspects one unit. With no request, find
/// the oldest still-earned unit under this Result. Only a complete selected
/// replay with no unpaid first response can produce an empty answer.
pub fn replay_assigned_source_lookup_v2(
    state: &PalwChainStateV2,
    backing: &NativeCommittedAssignedCaseV2,
    result: ResultId,
    now: u64,
    lookup: Option<(RequestId, Option<u64>)>,
) -> Result<Option<(NativeAssignedSourceSnapshotV2, Option<PositiveSourcePaymentV2>)>, PalwStateV2Error> {
    if state.last_point().map(|p| p.block) != Some(backing.parent())
        || state.state_root() != backing.parent_state_root()
        || result != backing.pin().result
    {
        return Err(refuse("source read differs from the selected-parent archive"));
    }
    let (assignment, bundle, pin) = rooted_bundle(state, backing.assignment().id())?;
    if &assignment != backing.assignment() || &pin != backing.pin() {
        return Err(refuse("source read archive does not match the rooted Case"));
    }
    let (machine, totals) = replay_assigned_court_and_sources_v2(state, backing, &bundle)?;
    let material = backing.material();
    let schedule = &material.native_preimages.source_policy.work;
    let scan = if lookup.is_none() { u64::try_from(machine.source_responses.len()).map_err(|_| capacity())? } else { 0 };
    let (request, inspect) = match lookup {
        Some(target) => target,
        None => {
            if state.last_point().is_none_or(|p| p.daa_score > now) {
                return Err(refuse("source discovery precedes the selected Case"));
            }
            if schedule.court_operation_work(0, scan, 0, 0).map_err(refuse)? > machine.remaining_work {
                return Err(capacity());
            }
            let Some((id, unit)) = machine.next_source_unit_v2(totals.unpaid_units.units)? else { return Ok(None) };
            (id, Some(unit))
        }
    };
    let ledger = machine.source_ledger.as_ref().ok_or_else(missing)?;
    let retained = ledger.request(request).ok_or_else(missing)?;
    if retained.request.id() != request
        || retained.material.origin.accepted_daa > now
        || ledger.result().id() != result
        || ledger.service() != &bundle.case.service
        || machine.source_requests.get(&request) != Some(retained)
    {
        return Err(refuse("source read lacks its literal accepted request"));
    }
    let request = retained.request;
    let geometry = &machine.source.geometry;
    geometry.validate_request(&request).map_err(refuse)?;
    let NativeRowBody::Funding(funding) = required(state, NativeRowKey::Funding(pin.case))? else {
        return Err(refuse("source read lacks its funded Case"));
    };
    source::payments::cursor::check_head(&funding, &bundle.case, &pin.head)?;
    if funding.consent.scope != funding_scope(ledger.result(), ledger.service(), &funding.basis)
        || funding.basis.schedule != material.native_preimages.case_fees.id()
        || machine.settled_source_fee != funding.fee.paid
    {
        return Err(refuse("source read funding scope differs from original service"));
    }
    let count = request.end.checked_sub(request.first).ok_or_else(capacity)?;
    // Keep the original work ceiling even though replay already classified
    // every first response by its actual selected debit.
    let controls = ledger.quoted_units_v2().checked_add(count).and_then(|n| n.checked_add(scan)).ok_or_else(capacity)?;
    let read_work = schedule.court_operation_work(0, controls, 0, 0).map_err(refuse)?;
    let close_work = machine
        .remaining_work
        .checked_sub(read_work)
        .ok_or_else(|| refuse("source read projection exceeds the original replay work"))?;
    let tariff = material.native_preimages.case_fees;
    let closing::SourceTotals { reserved, paid_units, unpaid_units, outstanding: pending, .. } = totals;
    let unpaid = totals.reconcile(bundle.case.miner_data, ledger.usage().fee, machine.settled_source_fee, funding.fee.remaining)?;
    let mut quote = TirNativeRequestsV1::new();
    quote.exact_v1::<NativeAssignedSourceSnapshotV2>(1).map_err(PalwStateV2Error::NativeResource)?;
    quote.exact_v1::<(PositiveSourceUnitBoundsV2, MinerDataStatus)>(count).map_err(PalwStateV2Error::NativeResource)?;
    let bytes = quote.bytes_v1();
    if machine
        .checker_heap
        .checked_add(machine.candidate_heap)
        .and_then(|n| n.checked_add(bytes))
        .is_none_or(|n| n > machine.available_heap)
    {
        return Err(capacity());
    }
    let lease = reserve_native_pending_requests_v1(bytes).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
    let mut units = Vec::new();
    units.try_reserve_exact(usize::try_from(count).map_err(|_| capacity())?).map_err(|_| capacity())?;
    if units.capacity() as u64 != count {
        return Err(capacity());
    }
    lease.materialized_v1();
    let mut maximum_body = 0;
    for unit in request.first..request.end {
        let bound = geometry.unit_bound(request.kind, unit).map_err(refuse)?;
        let body_bytes = geometry.canonical_opening_bytes_v2(request.kind, unit).map_err(refuse)?;
        maximum_body = maximum_body.max(body_bytes);
        units.push((
            PositiveSourceUnitBoundsV2 { data_bytes: bound.max_data_bytes, body_bytes },
            ledger.status(request.kind, request.source, unit),
        ));
    }
    let work_per_read = schedule.source_preparation_read_work_v2(maximum_body).map_err(refuse)?;
    let payment = if let Some(unit) = inspect {
        if !(request.first..request.end).contains(&unit) {
            return Err(refuse("source payment outside the literal requested range"));
        }
        let quote = ledger.unit_quote_v2(request.kind, request.source, unit).ok_or_else(missing)?;
        let actual = geometry.canonical_opening_bytes_v2(request.kind, unit).map_err(refuse)?;
        if quote.funding_scope != funding.consent.scope
            || quote.schedule != funding.basis.schedule
            || quote.amount != material.native_preimages.case_fees.source_unit_due(actual).map_err(refuse)?
        {
            return Err(refuse("source payment differs from the original funding or geometry"));
        }
        let charge = match (ledger.status(request.kind, request.source, unit), ledger.receipt(request.kind, request.source, unit)) {
            (MinerDataStatus::Pending, None) => PositiveSourceChargeV2::Reserved,
            (MinerDataStatus::Complete, Some(r)) => machine.source_charge_v2(r, quote)?,
            _ => return Err(missing()),
        };
        let (max_relations, max_record_bytes, retained_bytes) = machine.check_service_reserve(&assignment, material)?;
        let basis = PositiveSourceBasisV2 {
            tariff,
            unit_opening_bytes: actual,
            catalog: SourceQuantityV2 { units: material.source.units, opening_bytes: material.source.opening_bytes },
            reserved,
            paid: paid_units,
            unpaid: unpaid_units,
            max_record_bytes,
            max_relations,
            retained_bytes,
            original_locked: funding.initial_locked,
            current_locked: current_locked(&funding).ok_or_else(capacity)?,
            surplus: funding.surplus.remaining,
        };
        let close = machine.services.source_close(state, backing, &bundle, machine.accepted_finish, now, close_work)?;
        let amounts = basis
            .reprice(Hash64::from_bytes(quote.schedule.0), &close)
            .ok_or_else(|| refuse("inconsistent Case source reservation"))?;
        // An overlapping request must point at the same actual first
        // opening. A matching aggregate cannot by itself place the unit
        // in the unpaid set after a debit, rollback or import.
        let group = match charge {
            PositiveSourceChargeV2::Reserved => reserved,
            PositiveSourceChargeV2::Earned { payment: Some(_), .. } => paid_units,
            PositiveSourceChargeV2::Earned { payment: None, .. } => unpaid_units,
        };
        if !basis.includes_unit(group)
            || (amounts.reserved, amounts.unpaid, amounts.paid, amounts.fee_remaining, amounts.unit)
                != (pending, unpaid, machine.settled_source_fee, funding.fee.remaining, quote.amount)
            || reserved.units.checked_add(paid_units.units).and_then(|n| n.checked_add(unpaid_units.units))
                != Some(ledger.quoted_units_v2())
        {
            return Err(refuse("Case totals differ from distinct first-response quantities"));
        }
        Some(PositiveSourcePaymentV2 {
            basis,
            assignment: assignment.id(),
            request,
            result,
            unit,
            original: native_assignment_outpoint_v2(funding.original_outpoint),
            current: funding.current_outpoint.map(native_assignment_outpoint_v2),
            recipient: kaspa_hashes::blake2b_512_address_payload(&assignment.worker_key),
            schedule: quote.schedule,
            amount: quote.amount,
            charge,
            reserved: pending,
            unpaid,
            paid: machine.settled_source_fee,
            fee_remaining: funding.fee.remaining,
            close,
        })
    } else {
        None
    };
    Ok(Some((
        NativeAssignedSourceSnapshotV2 {
            request,
            result: ledger.result().clone(),
            bounds: PositiveSourceReadBoundsV2 {
                source_units: geometry.source_units(request.kind),
                max_unit_bytes: maximum_body,
                work_per_read,
                budget: ledger.service().budget,
                now,
                cutoff: ledger.service().deadline.min(assignment.source_consent.service_before_daa),
            },
            units,
            funding,
            _lease: lease,
        },
        payment,
    )))
}

#[test]
fn live_source_read_and_payment_require_the_same_creation_point_after_rotation() {
    use crate::palw_native_settlement_v1::conditional;
    use misaka_palw_positive_contract::rows::{NativeHash64, NativeOutpoint};
    let (_, _, _, mut funding, ..) = crate::palw_positive_rows_v2::tests::signed_bundle_with_refund(10, true);
    funding.last_settlement = None;
    let owner = funding.consent.refund_payload.0;
    let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&owner);
    let original = funding.funding_origin;
    let first = UtxoEntry::new(35, script.clone(), original.accepted_daa, false);
    assert!(matches_case_coin(&funding, Some(&first)));
    assert!(!matches_case_coin(&funding, None));
    let created = AcceptedOrigin {
        event_ordinal: 0,
        carrier_transaction: NativeHash64([91; 64]),
        accepting_block: NativeHash64([92; 64]),
        accepted_daa: original.accepted_daa + 1,
        accepted_blue_score: original.accepted_blue_score + 1,
        ..original
    };
    let current = NativeOutpoint { transaction: created.carrier_transaction, index: 1 };
    funding.fee.paid = 3;
    funding.fee.remaining -= 3;
    funding.current_outpoint = Some(current);
    funding.last_settlement = Some(source::source_material(created).unwrap());
    let next = UtxoEntry::new(32, script, created.accepted_daa, false);
    let (_, mut tx, mut inputs, _) = crate::palw_positive_assignment_funds_v2::tentative_tests::fixture(
        &[17; misaka_palw_positive_contract::identity::PUBKEY_BYTES],
    );
    let point = native_assignment_outpoint_v2(current);
    let different_index = TransactionOutpoint::new(point.transaction_id, point.index + 1);
    assert!(!crate::palw_positive_assignment_funds_v2::case_funding_coin_matches_v2(&funding, different_index, &next));
    tx.inputs[0].previous_outpoint = point;
    tx.finalize();
    for (coin, ok) in [
        (next.clone(), true),
        (first, false),
        (UtxoEntry { block_daa_score: original.accepted_daa, ..next.clone() }, false),
        (UtxoEntry { is_coinbase: true, ..next.clone() }, false),
    ] {
        assert_eq!(matches_case_coin(&funding, Some(&coin)), ok);
        inputs[0] = coin;
        assert_eq!(conditional::locked_input(&tx, &inputs, point, created, 32, &owner), ok);
    }
    let mut wrong = funding.clone();
    wrong.last_settlement.as_mut().unwrap().digest.0[0] ^= 1;
    assert!(!matches_case_coin(&wrong, Some(&next)));
    wrong = funding.clone();
    wrong.fee.paid -= 1;
    wrong.fee.remaining += 1;
    wrong.capital.remaining -= 1;
    wrong.capital.refunded += 1;
    assert!(!matches_case_coin(&wrong, Some(&next)));
    funding.last_settlement = None;
    assert!(!matches_case_coin(&funding, Some(&next)));
    assert!(!matches_case_coin(&funding, Some(&UtxoEntry { block_daa_score: original.accepted_daa, ..next })));
}
