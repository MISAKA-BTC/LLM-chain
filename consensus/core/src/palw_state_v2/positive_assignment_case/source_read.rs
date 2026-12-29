//! Read projection of the same authenticated Case replay used by the writer.
//! A snapshot alone is not a live service authorization. Consensus must bind it
//! to its own publication/import generation and current real funding UTXO.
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
    match (funding.current_outpoint, entry, current_locked(funding)) {
        (None, None, Some(0)) => true,
        (Some(point), Some(entry), Some(amount)) => {
            let created = funding.last_settlement.map_or(funding.funding_origin, |s| s.origin);
            crate::palw_native_settlement_v1::conditional::locked_coin(
                entry,
                native_assignment_outpoint_v2(point),
                created,
                amount,
                &funding.consent.refund_payload.0,
            )
        }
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
    let machine = replay_assigned_court_history_v2(state, backing, &bundle)?;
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
    let material = backing.material();
    if funding.consent.scope != funding_scope(ledger.result(), ledger.service(), &funding.basis)
        || funding.basis.schedule != material.native_preimages.case_fees.id()
        || machine.settled_source_fee != funding.fee.paid
    {
        return Err(refuse("source read funding scope differs from original service"));
    }
    let count = request.end.checked_sub(request.first).ok_or_else(capacity)?;
    let schedule = &material.native_preimages.source_policy.work;
    // One pass over the deduplicated reservation keys, including completed
    // keys. Price the canonical bytes, not the maximum from the catalog.
    let controls = ledger.quoted_units_v2().checked_add(count).ok_or_else(capacity)?;
    if schedule.court_operation_work(0, controls, 0, 0).map_err(refuse)? > machine.remaining_work {
        return Err(refuse("source read projection exceeds the original replay work"));
    }
    let tariff = material.native_preimages.case_fees;
    let mut reserved = SourceQuantityV2::default();
    let mut paid_units = SourceQuantityV2::default();
    let mut unpaid_units = SourceQuantityV2::default();
    let mut pending = 0u64;
    for ((kind, source, unit), price, receipt) in ledger.first_quotes_v2() {
        if receipt.is_none() {
            pending = pending.checked_add(price.amount).ok_or_else(capacity)?;
        }
        if inspect.is_none() {
            continue;
        }
        let bytes = geometry.canonical_opening_bytes_v2(kind, unit).map_err(refuse)?;
        if price.schedule != funding.basis.schedule
            || price.funding_scope != funding.consent.scope
            || price.amount != tariff.source_unit_due(bytes).map_err(refuse)?
        {
            return Err(refuse("source unit differs from its original tariff"));
        }
        // The original receipt has no payment marker. Resolve payment from
        // the checked spend index even if the paid output is already spent.
        let group = if let Some(r) = receipt {
            if (r.kind, r.source, r.unit) != (kind, source, unit) {
                return Err(refuse("different first response"));
            }
            match machine.source_charge_v2(r, price)? {
                PositiveSourceChargeV2::Earned { payment: Some(_), .. } => &mut paid_units,
                PositiveSourceChargeV2::Earned { payment: None, .. } => &mut unpaid_units,
                PositiveSourceChargeV2::Reserved => return Err(missing()),
            }
        } else {
            &mut reserved
        };
        group.add(bytes).ok_or_else(capacity)?;
    }
    let unpaid = source::source_floor(ledger.usage().fee, machine.settled_source_fee, 0, 0).ok_or_else(capacity)?;
    if pending != ledger.pending_fee_v2()
        || ledger.usage().fee != bundle.case.usage.fee
        || pending.checked_add(unpaid).is_none_or(|due| due > funding.fee.remaining)
        || (pending != 0 || unpaid != 0) && funding.current_outpoint.is_none()
    {
        return Err(refuse("source read duties exceed the actual remaining Case escrow"));
    }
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
        let (max_record_bytes, retained_bytes) = crate::palw_positive_assignment_horizon_v2::case_record_and_retention_v2(
            &assignment.source_consent,
            &material.positive_policy,
            &material.funding_relay,
            material.job.exact_decode_tokens,
        )
        .map_err(refuse)?;
        let basis = PositiveSourceBasisV2 {
            tariff,
            unit_opening_bytes: actual,
            catalog: SourceQuantityV2 { units: material.source.units, opening_bytes: material.source.opening_bytes },
            reserved,
            paid: paid_units,
            unpaid: unpaid_units,
            max_record_bytes,
            max_relations: funding
                .basis
                .mandatory_relations
                .checked_mul(u64::from(material.positive_policy.max_attempts))
                .ok_or_else(capacity)?,
            retained_bytes,
            original_locked: funding.initial_locked,
            current_locked: current_locked(&funding).ok_or_else(capacity)?,
            surplus: funding.surplus.remaining,
        };
        let close = machine.services.source_close(state, backing, &bundle, machine.accepted_finish, now)?;
        let amounts = basis
            .reprice(Hash64::from_bytes(quote.schedule.0), &close)
            .ok_or_else(|| refuse("inconsistent Case source reservation"))?;
        if (amounts.reserved, amounts.unpaid, amounts.paid, amounts.fee_remaining, amounts.unit)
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
    Ok((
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
    ))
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
    funding.last_settlement = Some(AcceptedMaterial { origin: created, digest: Digest([93; 64]) });
    let next = UtxoEntry::new(32, script, created.accepted_daa, false);
    let (_, mut tx, mut inputs, _) = crate::palw_positive_assignment_funds_v2::tentative_tests::fixture(
        &[17; misaka_palw_positive_contract::identity::PUBKEY_BYTES],
    );
    let point = native_assignment_outpoint_v2(current);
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
    funding.last_settlement = None;
    assert!(!matches_case_coin(&funding, Some(&next)));
    assert!(!matches_case_coin(&funding, Some(&UtxoEntry { block_daa_score: original.accepted_daa, ..next })));
}
