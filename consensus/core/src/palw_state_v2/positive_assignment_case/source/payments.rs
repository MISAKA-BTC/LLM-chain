//! Reconcile one accepted op12 in forward write order, including when
//! undoing it. The transaction verifier owns scripts and the service quote.
//! The ephemeral projection identifies its ordered data, never authority.
mod archive;
pub(in crate::palw_state_v2) mod cursor;
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    AssignmentLegDebitV2, case_relay_rotation_reservation_v2, debit_assignment_leg_v2, native_assignment_outpoint_v2,
    relay_origin_precedes_v2,
};
use misaka_palw_positive_contract::native::KERNEL_AUX_TABLE;

fn mismatch() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("Case payment differs from first receipts, debit, successor or journal")
}

pub(super) fn carrier(tx: &crate::tx::Transaction) -> Result<Digest, PalwStateV2Error> {
    let mut state = blake2b_simd::State::new();
    borsh::to_writer(&mut state, tx).map_err(refuse)?;
    Ok(Digest(*state.finalize().as_array()))
}

// Only completed sources are payable here. CaseFeeReserve::new protects
// a positive non-source reserve, so even paying every earned unit cannot
// empty the fee leg. The native ledger also checks the exact outstanding
// reservations and prices. A terminal refund uses check_full_balance.
fn unpaid_sources(funding: &FundingRow, case: &CaseRow) -> Result<u64, PalwStateV2Error> {
    source_floor(case.usage.fee, funding.fee.paid, 0, 0).filter(|unpaid| *unpaid < funding.fee.remaining).ok_or_else(mismatch)
}

// No receipt vector survives preflight. Each entry has an explicit tag
// so a variable-length receipt list cannot absorb the custody suffix.
pub(super) struct Projection {
    digest: blake2b_simd::State,
    unpaid: u64,
}
impl Projection {
    pub(super) fn begin(f: &FundingRow, c: &CaseRow, h: &JournalHeadRow) -> Result<Self, PalwStateV2Error> {
        cursor::check_head(f, c, h)?;
        let unpaid = unpaid_sources(f, c)?;
        let mut state = blake2b_simd::State::new();
        borsh::to_writer(&mut state, &(f, c, h)).map_err(refuse)?;
        Ok(Self { digest: state, unpaid })
    }
    pub(super) fn receipt(&mut self, r: &ServiceReceiptRow, amount: u64) -> Result<(), PalwStateV2Error> {
        let unpaid = self.unpaid.checked_sub(amount).ok_or_else(mismatch)?;
        borsh::to_writer(&mut self.digest, &(1u8, r, amount)).map_err(refuse)?;
        self.unpaid = unpaid;
        Ok(())
    }
    pub(super) fn finish(mut self, custody: Option<&FundingRelayCustodyRowV2>) -> Result<Digest, PalwStateV2Error> {
        borsh::to_writer(&mut self.digest, &(0u8, custody)).map_err(refuse)?;
        Ok(Digest(*self.digest.finalize().as_array()))
    }
}

#[inline(never)]
fn pair<T>(entry: &PalwDeltaEntryV2, extract: fn(NativeRowBody) -> Option<T>) -> Result<(T, T), PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(a), new: Some(b) } = entry else {
        return Err(mismatch());
    };
    let read = |bytes: &[u8]| extract(NativeRowValue::decode(key, bytes).map_err(|_| mismatch())?.body).ok_or_else(mismatch);
    Ok((read(a)?, read(b)?))
}

fn receipt(body: NativeRowBody) -> Option<ServiceReceiptRow> {
    if let NativeRowBody::ServiceReceipt(r) = body { Some(r) } else { None }
}

// The selected native source has exactly one old receipt, one new
// receipt and one literal debit. Neither a receipt alone nor an ordinal
// establishes whether it belongs to an op12 group or a closing slot.
pub(in crate::palw_state_v2) fn paid_pair(
    once: &PalwDeltaEntryV2,
    receipt_entry: &PalwDeltaEntryV2,
    assignment: AssignmentId,
    debit: NativeOutpoint,
    event: AcceptedMaterial,
) -> Result<(ServiceReceiptRow, ServiceReceiptRow, PalwSettlementOnceRowV1), PalwStateV2Error> {
    let PalwDeltaEntryV2::KernelRouteRow { table: PALW_SETTLEMENT_ONCE_TABLE_V1, key, old: None, new: Some(bytes) } = once else {
        return Err(mismatch());
    };
    let marker =
        crate::palw_state_v2::positive_assignment_funds::checked_assignment_marker(key, bytes, debit, event.origin.accepted_daa)
            .ok_or_else(mismatch)?;
    let (r, after) = pair(receipt_entry, receipt)?;
    if r.duty != source_material(r.duty.origin).map_err(|_| mismatch())?
        || !relay_origin_precedes_v2(r.duty.origin, r.response.origin)
        || settle_first_response(r, assignment, marker.obligation, r.response, event).map_err(|_| mismatch())? != after
    {
        return Err(mismatch());
    }
    Ok((r, after, marker))
}

// The live writer checks each response once before the first mutation.
// A cold reader must also reject a repeated response or a second version
// of the very same unit, even if their sum matches the new fee balance.
// Sort only borrowed keys; the payment and its projection keep wire order.
fn unique_pairs(pairs: std::slice::ChunksExact<'_, PalwDeltaEntryV2>) -> Result<(), PalwStateV2Error> {
    if pairs.len() < 2 {
        return Ok(());
    }
    let count = pairs.len();
    let mut quote = TirNativeRequestsV1::new();
    quote.exact_v1::<(&[u8], &[u8])>(u64::try_from(count).map_err(|_| capacity())?).map_err(PalwStateV2Error::NativeResource)?;
    let _lease =
        reserve_native_pending_requests_v1(quote.bytes_v1()).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
    let mut keys = Vec::new();
    keys.try_reserve_exact(count).map_err(|_| capacity())?;
    if keys.capacity() > count {
        return Err(capacity());
    }
    for entries in pairs {
        let [
            PalwDeltaEntryV2::KernelRouteRow { table: PALW_SETTLEMENT_ONCE_TABLE_V1, key: once, .. },
            PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key: row, .. },
        ] = entries
        else {
            return Err(mismatch());
        };
        if once.len() != 64 || row.len() > misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES {
            return Err(mismatch());
        }
        keys.push((once.as_slice(), row.as_slice()));
    }
    keys.sort_unstable_by(|a, b| a.0.cmp(b.0));
    if keys.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(mismatch());
    }
    keys.sort_unstable_by(|a, b| a.1.cmp(b.1));
    if keys.windows(2).any(|w| w[0].1 == w[1].1) {
        return Err(mismatch());
    }
    Ok(())
}

// Only the terminal reader supplies a complete, reconstructed slot
// (including all its refund lines). Never infer one from a missing Case
// head, an exhausted cursor or a zero count of new first responses.
pub(in crate::palw_state_v2) fn check_full_balance(
    before: &FundingRow,
    after: &FundingRow,
    debit: NativeOutpoint,
    event: AcceptedMaterial,
    paid: u64,
    returned: u64,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_positive_assignment_funds_v2::case_cursor_value_v2;
    if !crate::palw_state_v2::positive_assignment_funds::settlement::case_progress(before, after)
        || before.current_outpoint != Some(debit)
        || after.current_outpoint.is_some()
        || after.last_settlement != Some(event)
        || !relay_origin_precedes_v2(before.last_settlement.map_or(before.funding_origin, |m| m.origin), event.origin)
        || paid.checked_add(returned) != Some(case_cursor_value_v2(before).map_err(|_| mismatch())?)
        || before.fee.paid.checked_add(paid) != Some(after.fee.paid)
        || before.capital.paid != after.capital.paid
        || before.surplus.paid != after.surplus.paid
        || before.fee.burned != after.fee.burned
        || before.capital.burned != after.capital.burned
        || before.surplus.burned != after.surplus.burned
    {
        return Err(mismatch());
    }
    Ok(())
}

fn payment(
    entries: &[PalwDeltaEntryV2],
    assignment: AssignmentId,
    provider: PrincipalId,
    case: &CaseRow,
    debit: NativeOutpoint,
    event: AcceptedMaterial,
    projection: &mut Projection,
) -> Result<u64, PalwStateV2Error> {
    let [once, row] = entries else { return Err(mismatch()) };
    let (r, _, marker) = paid_pair(once, row, assignment, debit, event)?;
    if r.case != case.case
        || r.result != case.result
        || r.provider != provider
        || (r.response.origin != case.last_event && !relay_origin_precedes_v2(r.response.origin, case.last_event))
    {
        return Err(mismatch());
    }
    projection.receipt(&r, marker.amount)?;
    Ok(marker.amount)
}

struct Matched {
    head: JournalHeadRow,
    case: CaseRow,
    projection: Digest,
    debit: NativeOutpoint,
    original: NativeOutpoint,
    contract: Digest,
    last: Option<AcceptedMaterial>,
    continuation: Option<NativeOutpoint>,
    rebound: bool,
}

impl Matched {
    fn retained_debit(&self, c: &FundingRelayCustodyRowV2) -> bool {
        self.rebound
            && c.funding_outpoint == self.debit
            && c.purpose == RelayFundingPurposeV2::CaseC
            && crate::palw_state_v2::positive_assignment_funds::settlement::retained_reservation(self.case.reservation, self.last, c)
            && c.binding.is_some_and(|b| {
                b.original_funding == self.original
                    && b.original_contract == self.contract
                    && b.origin.carrier_transaction == self.debit.transaction
                    && relay_origin_precedes_v2(b.origin, self.case.last_event)
            })
    }
}

#[inline(never)]
fn check_group(entries: &[PalwDeltaEntryV2], assignment: AssignmentId, provider: PrincipalId) -> Result<Matched, PalwStateV2Error> {
    let (tail, prefix) = entries.split_last().ok_or_else(mismatch)?;
    let (prior_head, head) = pair(tail, |v| if let NativeRowBody::JournalHead(h) = v { Some(h) } else { None })?;
    // A source debit preserves the Case status, including after expiry.
    // It cannot be the terminal operation that withdraws a P decision.
    let (case_row, rest) = prefix.split_last().ok_or_else(mismatch)?;
    let (prior, case) = pair(case_row, |v| if let NativeRowBody::Case(c) = v { Some(c) } else { None })?;
    let (funds, prefix) = rest.split_last().ok_or_else(mismatch)?;
    let (mut expected, actual) = pair(funds, |v| if let NativeRowBody::Funding(f) = v { Some(f) } else { None })?;
    let origin = case.last_event;
    let event = source_material(origin)?;
    let debit = expected.current_outpoint.ok_or_else(mismatch)?;
    let last = expected.last_settlement;
    if prefix.len() < 2
        || debit.transaction == origin.carrier_transaction
        || case != (CaseRow { last_event: origin, ..prior })
        || !relay_origin_precedes_v2(prior.last_event, origin)
        || !relay_origin_precedes_v2(expected.last_settlement.map_or(expected.funding_origin, |m| m.origin), origin)
        || prior_head.sequence.checked_add(1) != Some(head.sequence)
        || head.previous != prior_head.head
        || head.case != case.case
        || head.history.origin != origin
    {
        return Err(mismatch());
    }
    let mut projection = Projection::begin(&expected, &prior, &prior_head)?;
    let mut total = 0u64;
    let pairs = prefix.chunks_exact(2);
    unique_pairs(pairs.clone())?;
    let pending = pairs.remainder();
    for chunk in pairs {
        total =
            total.checked_add(payment(chunk, assignment, provider, &prior, debit, event, &mut projection)?).ok_or_else(mismatch)?;
    }
    if !crate::palw_state_v2::positive_assignment_funds::settlement::case_progress(&expected, &actual) {
        return Err(mismatch());
    }
    expected.fee =
        debit_assignment_leg_v2(expected.fee, AssignmentLegDebitV2 { paid: total, ..Default::default() }, projection.unpaid)
            .map_err(|_| mismatch())?;
    let remaining = crate::palw_positive_assignment_funds_v2::case_cursor_value_v2(&expected).map_err(|_| mismatch())?;
    expected.current_outpoint = (remaining > 0).then_some(NativeOutpoint {
        transaction: origin.carrier_transaction,
        index: u32::try_from(prefix.len() / 2).map_err(|_| mismatch())?,
    });
    expected.last_settlement = Some(event);
    if actual != expected {
        return Err(mismatch());
    }
    let projection = if let [row] = pending {
        let (mut old, new) = pair(row, |v| if let NativeRowBody::FundingRelayCustody(c) = v { Some(c) } else { None })?;
        let digest = projection.finish(Some(&old))?;
        if old.binding.is_some()
            || !prior_case_relay(old.material.origin, origin)
            || old.purpose != RelayFundingPurposeV2::CaseC
            || Some(old.funding_outpoint) != expected.current_outpoint
        {
            return Err(mismatch());
        }
        old.binding = Some(FundingRelayBindingV2 {
            origin,
            original_funding: expected.original_outpoint,
            predecessor: Some(debit),
            original_contract: expected.consent.id().0,
            reservation: case_relay_rotation_reservation_v2(origin, prior.reservation, old.reservation),
        });
        if new != old {
            return Err(mismatch());
        }
        digest
    } else {
        projection.finish(None)?
    };
    Ok(Matched {
        head,
        case,
        projection,
        debit,
        original: expected.original_outpoint,
        contract: expected.consent.id().0,
        last,
        continuation: expected.current_outpoint,
        rebound: !pending.is_empty(),
    })
}

impl QualifiedCaseSourceSpendV2 {
    pub(in crate::palw_state_v2) fn check_material_v2(
        &self,
        view: CaseJournalRecordView<'_>,
        boundary: &crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2,
        entries: &[PalwDeltaEntryV2],
    ) -> Result<(), PalwStateV2Error> {
        let header = view.header();
        let m = check_group(entries, self.assignment, self.provider)?;
        if boundary.case != header.case
            || boundary.origin != header.origin
            || boundary.origin.accepted_daa != self.daa
            || !self.evidence.matches_boundary(
                boundary.selected_parent,
                boundary.origin,
                boundary.populated_inputs,
                boundary.input_count,
                boundary.fee,
            )
            || header.origin.carrier_transaction.0 != self.transaction.as_bytes()
            || Digest(*blake2b_simd::blake2b(view.payload()).as_array()) != self.full_transaction
            || header.case != m.case.case
            || header.result != m.case.result
            || header.scope != m.case.coverage.scope
            || header.origin != m.case.last_event
            || header.sequence != m.head.sequence
            || header.previous != m.head.previous
            || view.head() != m.head.head
            || view.history() != m.head.history
            || m.projection != self.projection
            || native_assignment_outpoint_v2(m.debit) != self.debit
            || m.continuation.map(native_assignment_outpoint_v2) != self.continuation
        {
            return Err(mismatch());
        }
        Ok(())
    }
}

fn key_kind(key: &[u8]) -> Result<NativeRowKey, PalwStateV2Error> {
    let (_, _, kind): (u16, u16, NativeRowKey) = borsh::from_slice(key).map_err(|_| mismatch())?;
    Ok(kind)
}

// Both Poster and CaseC use AssignmentServiceFee. Poster always writes
// AssignmentSettlement; only CaseC changes an existing first receipt.
pub(in crate::palw_state_v2) fn visit_groups(
    entries: &[PalwDeltaEntryV2],
    mut visit: impl FnMut(usize, usize, &[PalwDeltaEntryV2]) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    let mut start = None;
    let mut previous_end = 0;
    for (i, entry) in entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry else { continue };
        if *table == PALW_SETTLEMENT_ONCE_TABLE_V1 {
            let marker: PalwSettlementOnceRowV1 = borsh::from_slice(new.as_deref().ok_or_else(mismatch)?).map_err(|_| mismatch())?;
            if marker.obligation.leg == crate::palw_settlement_once_v1::PalwSettlementLegV1::AssignmentServiceFee {
                let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new: Some(_) }) = entries.get(i + 1)
                else {
                    return Err(mismatch());
                };
                match key_kind(key)? {
                    NativeRowKey::AssignmentSettlement { .. } if old.is_none() => (),
                    NativeRowKey::ServiceReceipt { .. } if old.is_some() => (),
                    _ => return Err(mismatch()),
                }
            }
            continue;
        }
        if *table != KERNEL_AUX_TABLE || old.is_none() {
            continue;
        }
        match key_kind(key)? {
            NativeRowKey::ServiceReceipt { .. } => {
                start.get_or_insert(i.checked_sub(1).ok_or_else(mismatch)?);
            }
            NativeRowKey::Funding(case) => {
                let first = start.take().ok_or_else(mismatch)?;
                let end = i.checked_add(3).ok_or_else(mismatch)?;
                // Do not annex the first two records after a full payment
                // as a synthetic op12 tail, even for shape-only visitors.
                let updated = |at: usize| {
                    let Some(PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(_), new: Some(_) }) =
                        entries.get(at)
                    else {
                        return Err(mismatch());
                    };
                    key_kind(key)
                };
                if first < previous_end
                    || updated(i + 1)? != NativeRowKey::Case(case)
                    || updated(end - 1)? != NativeRowKey::JournalHead(case)
                {
                    return Err(mismatch());
                }
                visit(first, end, entries.get(first..end).ok_or_else(mismatch)?)?;
                previous_end = end;
            }
            _ => (),
        }
    }
    if start.is_some() {
        return Err(mismatch());
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    check_prefix(state, delta.point, &delta.entries)
}

pub(in crate::palw_state_v2) fn check_prefix(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    visit_groups(entries, |_, _, entries| {
        let (r, _) = pair(entries.get(1).ok_or_else(mismatch)?, receipt)?;
        // A spend requires the committed Case. Result and AssignmentUse
        // precede it and are immutable on either side of this transition.
        let NativeRowBody::Result(result) = required(state, NativeRowKey::Result(r.result))? else { return Err(mismatch()) };
        let id = AssignmentId(result.role_assignment.digest);
        let NativeRowBody::AssignmentUse(link) = required(state, NativeRowKey::AssignmentUse(id))? else { return Err(mismatch()) };
        let a = assignment(state, id)?;
        let m = check_group(entries, id, principal(&a.worker_key))?;
        if m.continuation.is_some() {
            let key = NativeRowKey::FundingRelayCustody { funding: m.debit, purpose: RelayFundingPurposeV2::CaseC };
            let current = PositiveRowsV2::new(state).read(key).map_err(refuse)?;
            // An older rollback package may already have aged out. Its
            // absence cannot distinguish a cooperative payment from R2.
            if let Some(row) = current {
                let NativeRowBody::FundingRelayCustody(c) = row.body else { return Err(mismatch()) };
                if !m.retained_debit(&c) {
                    return Err(mismatch());
                }
            }
        }
        let origin = m.case.last_event;
        if result.role_assignment.origin != a.origin
            || a.status != (AssignmentStatusV2::Consumed { case: r.case, result: r.result })
            || link.result != r.result
            || link.case != r.case
            || link.origin != result.origin
            || m.case.coverage.scope != result.result.scope
            || origin.accepting_block.0 != point.block.as_bytes()
            || origin.accepted_daa != point.daa_score
            || origin.accepted_blue_score != point.blue_score
        {
            return Err(mismatch());
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_settlement_once_v1::{PalwSettlementConsumerV1, PalwSettlementDebitV1};

    fn change(old: NativeRowBody, new: NativeRowBody) -> PalwDeltaEntryV2 {
        assert_eq!(old.key(), new.key());
        PalwDeltaEntryV2::KernelRouteRow {
            table: KERNEL_AUX_TABLE,
            key: old.key().encode(),
            old: Some(NativeRowValue::new(old).unwrap().encode().unwrap()),
            new: Some(NativeRowValue::new(new).unwrap().encode().unwrap()),
        }
    }

    fn rows() -> (Vec<PalwDeltaEntryV2>, AssignmentId, PrincipalId, Digest) {
        let (_, result, prior, mut funding, _, _) = crate::palw_positive_rows_v2::tests::signed_bundle();
        funding.last_settlement = None;
        let id = AssignmentId(result.role_assignment.digest);
        let provider = result.result.miner;
        let debit = funding.current_outpoint.unwrap();
        let material = |n: u8| {
            source_material(AcceptedOrigin {
                carrier_transaction: NativeHash64([n; 64]),
                accepted_tx_ordinal: u32::from(n),
                event_ordinal: 0,
                ..prior.last_event
            })
            .unwrap()
        };
        let mut prior = CaseRow { last_event: material(7).origin, ..prior };
        prior.usage.fee = 4;
        let tx = crate::tx::Transaction::default();
        let event =
            source_material(AcceptedOrigin { carrier_transaction: NativeHash64(tx.id().as_bytes()), ..material(10).origin }).unwrap();
        let previous = JournalHeadRow {
            case: prior.case,
            sequence: 7,
            previous: Digest([15; 64]),
            head: Digest([16; 64]),
            history: AcceptedMaterial { origin: prior.last_event, digest: Digest([17; 64]) },
        };
        let later = JournalHeadRow { history: event, sequence: 8, ..previous };
        assert!(Projection::begin(&funding, &prior, &later).is_err());
        let mut displaced = funding.clone();
        displaced.current_outpoint.as_mut().unwrap().index ^= 1;
        assert!(Projection::begin(&displaced, &prior, &previous).is_err());
        displaced = funding.clone();
        displaced.liability.digest.0[0] ^= 1;
        assert!(Projection::begin(&displaced, &prior, &previous).is_err());
        let mut expected = Projection::begin(&funding, &prior, &previous).unwrap();
        let mut entries = vec![];
        for n in [6u8, 7] {
            let row = ServiceReceiptRow {
                case: prior.case,
                kind: SourceKind::Input,
                source: Digest([33; 64]),
                unit: u64::from(n),
                result: prior.result,
                duty: material(5),
                response: material(n),
                provider,
                bytes: 1024,
                additional_work: 1,
                settlement: None,
            };
            expected.receipt(&row, 2).unwrap();
            let obligation = PalwSettlementObligationV1::assignment_service_v2(id, row.response.digest, provider);
            let marker = PalwSettlementOnceRowV1 {
                version: crate::palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
                obligation,
                consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
                amount: 2,
                settled_daa: event.origin.accepted_daa,
                debit: PalwSettlementDebitV1::NativeUtxo { outpoint: native_assignment_outpoint_v2(debit), amount: 2 },
            };
            entries.push(PalwDeltaEntryV2::KernelRouteRow {
                table: PALW_SETTLEMENT_ONCE_TABLE_V1,
                key: marker.obligation.id_v1().to_vec(),
                old: None,
                new: Some(borsh::to_vec(&marker).unwrap()),
            });
            entries.push(change(
                NativeRowBody::ServiceReceipt(row),
                NativeRowBody::ServiceReceipt(ServiceReceiptRow { settlement: Some(event), ..row }),
            ));
        }
        let mut after = funding.clone();
        after.fee.paid = 4;
        after.fee.remaining = 6;
        after.current_outpoint = Some(NativeOutpoint { transaction: event.origin.carrier_transaction, index: 2 });
        after.last_settlement = Some(event);
        entries.push(change(NativeRowBody::Funding(funding), NativeRowBody::Funding(after)));
        entries.push(change(NativeRowBody::Case(prior), NativeRowBody::Case(CaseRow { last_event: event.origin, ..prior })));
        entries.push(change(
            NativeRowBody::JournalHead(previous),
            NativeRowBody::JournalHead(JournalHeadRow {
                case: prior.case,
                sequence: 8,
                previous: previous.head,
                head: Digest([18; 64]),
                history: AcceptedMaterial { origin: event.origin, digest: Digest([19; 64]) },
            }),
        ));
        (entries, id, provider, expected.finish(None).unwrap())
    }

    #[test]
    fn case_partial_debit_cannot_spend_beyond_the_earned_prefix() {
        let (mut entries, id, provider, _) = rows();
        let (mut before, mut after) = pair(&entries[5], |v| if let NativeRowBody::Case(c) = v { Some(c) } else { None }).unwrap();
        // Both receipts and the balanced successor still agree on 2 + 2.
        // A later delivery cannot retroactively cover the second receipt.
        for earned in [5, 4, 3, 0] {
            before.usage.fee = earned;
            after.usage.fee = earned;
            entries[5] = change(NativeRowBody::Case(before), NativeRowBody::Case(after));
            assert_eq!(check_group(&entries, id, provider).is_ok(), earned >= 4);
        }
    }

    #[test]
    fn case_partial_allowance_excludes_prior_payments_and_preserves_other_services() {
        let (_, _, mut case, mut funding, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        funding.fee.paid = 2;
        funding.fee.remaining -= 2;
        case.usage.fee = 1;
        assert!(unpaid_sources(&funding, &case).is_err());
        case.usage.fee = 2;
        assert_eq!(unpaid_sources(&funding, &case).unwrap(), 0);
        case.usage.fee = 5;
        assert_eq!(unpaid_sources(&funding, &case).unwrap(), 3);
        // Even the tightest accepted source quote leaves a positive
        // non-source reserve before the separate Full transition.
        funding.fee.initial = 6;
        funding.basis.required_fee = 6;
        funding.initial_locked -= 4;
        funding.fee.remaining = 4;
        assert_eq!(unpaid_sources(&funding, &case).unwrap(), 3);
        funding.fee.initial = 5;
        funding.basis.required_fee = 5;
        funding.initial_locked -= 1;
        funding.fee.remaining = 3;
        assert!(unpaid_sources(&funding, &case).is_err());
    }

    #[test]
    fn case_source_replay_reopens_the_original_debit_before_its_successor() {
        let (entries, assignment, provider, _) = rows();
        let mut m = check_group(&entries, assignment, provider).unwrap();
        let origin = AcceptedOrigin { carrier_transaction: m.debit.transaction, accepted_tx_ordinal: 1, ..m.case.last_event };
        m.last = None;
        m.original = m.debit;
        m.case.reservation.origin = origin;
        let mut c = FundingRelayCustodyRowV2 {
            funding_outpoint: m.debit,
            purpose: RelayFundingPurposeV2::CaseC,
            terms: Digest([1; 64]),
            relay_signature: [0; misaka_palw_positive_contract::identity::SIGNATURE_BYTES],
            material: m.case.reservation,
            reservation: m.case.reservation,
            retention_until_daa: 1000,
            binding: Some(FundingRelayBindingV2 {
                origin,
                predecessor: None,
                original_funding: m.original,
                original_contract: m.contract,
                reservation: m.case.reservation,
            }),
        };
        assert!(!m.retained_debit(&c));
        m.rebound = true;
        assert!(m.retained_debit(&c));
        c.binding.as_mut().unwrap().reservation.digest.0[0] ^= 1;
        assert!(!m.retained_debit(&c));
        c.binding.as_mut().unwrap().reservation = m.case.reservation;
        c.binding.as_mut().unwrap().original_funding.index ^= 1;
        assert!(!m.retained_debit(&c));
        c.binding.as_mut().unwrap().original_funding = m.original;
        c.binding.as_mut().unwrap().original_contract.0[0] ^= 1;
        assert!(!m.retained_debit(&c));
    }

    #[test]
    fn case_source_full_carrier_and_populated_boundary_must_match_the_same_payment() {
        use crate::palw_positive_assignment_case_material_v2::AssignmentCaseBoundaryV2;
        use misaka_palw_positive_contract::journal::{CaseJournalAux, CaseJournalEventKind, CaseJournalHeader, CaseJournalRecord};
        let (mut entries, assignment, provider, projection) = rows();
        let m = check_group(&entries, assignment, provider).unwrap();
        let tx = crate::tx::Transaction::default();
        let boundary = AssignmentCaseBoundaryV2 {
            version: 2,
            revision: 1,
            case: m.case.case,
            origin: m.case.last_event,
            selected_parent: NativeHash64([21; 64]),
            pre_event_root: Digest([22; 64]),
            before_delta_end: 0,
            populated_inputs: Digest([23; 64]),
            input_count: 1,
            fee: 2,
        };
        let record = CaseJournalRecord {
            header: CaseJournalHeader {
                version: 2,
                revision: 1,
                scope: m.case.coverage.scope,
                case: m.case.case,
                result: m.case.result,
                sequence: m.head.sequence,
                previous: m.head.previous,
                origin: m.case.last_event,
                kind: CaseJournalEventKind::NativeTransaction,
            },
            payload: borsh::to_vec(&tx).unwrap(),
            aux: vec![CaseJournalAux { material: boundary.material(), preimage: borsh::to_vec(&boundary).unwrap() }],
        };
        let limits = CaseJournalLimits {
            max_record_bytes: 16384,
            max_payload_bytes: 8192,
            max_aux_entries: 1,
            max_aux_preimage_bytes: 4096,
            max_total_preimage_bytes: 16384,
            max_logical_heap_bytes: 32768,
        };
        let raw = record.encode(limits).unwrap();
        let view = CaseJournalRecordView::decode(&raw, limits).unwrap();
        let (before, mut head) = pair(&entries[6], |v| if let NativeRowBody::JournalHead(h) = v { Some(h) } else { None }).unwrap();
        head.history = view.history();
        head.head = view.head();
        entries[6] = change(NativeRowBody::JournalHead(before), NativeRowBody::JournalHead(head));
        let evidence = AssignmentUtxoDebitV2 {
            parent: boundary.selected_parent,
            carrier_block: Some(boundary.origin.carrier_block),
            ordinal: boundary.origin.accepted_tx_ordinal,
            count: 1,
            fee: 2,
            carrier_hash: crate::hashing::tx::hash(&tx),
            inputs: boundary.populated_inputs,
        };
        let qualified = QualifiedCaseSourceSpendV2 {
            assignment,
            provider,
            evidence,
            daa: boundary.origin.accepted_daa,
            projection,
            full_transaction: carrier(&tx).unwrap(),
            transaction: tx.id(),
            debit: native_assignment_outpoint_v2(m.debit),
            continuation: m.continuation.map(native_assignment_outpoint_v2),
        };
        // Native acceptance and the store must see the same two paid
        // responses even when the aggregate and journal head are fixed.
        use crate::palw_state_v2::{PalwBlockContextV2, PositiveAssignmentMaterialOutcomeV2, PositiveCaseAcceptedMaterialV2};
        let accepted = PositiveCaseAcceptedMaterialV2::after_append(&record, raw.clone(), limits, &entries).unwrap();
        let outcome = PositiveAssignmentMaterialOutcomeV2 { records: Vec::new(), case_records: vec![accepted] };
        outcome.check_case_source_utxo_settlements_v2(&entries, &[qualified]).unwrap();
        let at = record.header.origin;
        let mut delta = PalwStateDeltaV2 {
            point: PalwBlockContextV2 {
                block: crate::BlockHash::from_bytes(at.accepting_block.0),
                daa_score: at.accepted_daa,
                blue_score: at.accepted_blue_score,
                subsidy: 0,
            },
            entries: entries.clone(),
        };
        outcome.check_assignment_payment_batch_v2(&delta).unwrap();
        let mut duplicate = delta.clone();
        duplicate.entries.extend_from_slice(&entries);
        assert!(crate::palw_state_v2::positive_assignment_funds::settlement::check_delta(&duplicate).is_err());
        delta.entries[..4].rotate_left(2);
        assert!(outcome.check_assignment_payment_batch_v2(&delta).is_err());
        delta.entries[..4].rotate_right(2);
        outcome.check_assignment_payment_batch_v2(&delta).unwrap();
        delta.point.blue_score += 1;
        assert!(outcome.check_assignment_payment_batch_v2(&delta).is_err());

        let check = |spend: QualifiedCaseSourceSpendV2| spend.check_material_v2(view, &boundary, &entries);
        check(qualified).unwrap();
        let ordinal = evidence.ordinal;
        let mut other = evidence.carrier_block.unwrap();
        other.0[0] ^= 1;
        for altered in [
            AssignmentUtxoDebitV2 { carrier_block: None, ..evidence },
            AssignmentUtxoDebitV2 { ordinal: ordinal ^ 1, ..evidence },
            AssignmentUtxoDebitV2 { carrier_block: Some(other), ..evidence },
            AssignmentUtxoDebitV2 { fee: 3, ..evidence },
            AssignmentUtxoDebitV2 { count: 2, ..evidence },
            AssignmentUtxoDebitV2 { inputs: Digest([24; 64]), ..evidence },
            AssignmentUtxoDebitV2 { parent: NativeHash64([25; 64]), ..evidence },
        ] {
            let spend = QualifiedCaseSourceSpendV2 { evidence: altered, ..qualified };
            assert!(outcome.check_case_source_utxo_settlements_v2(&entries, &[spend]).is_err());
        }
        for changed in [
            QualifiedCaseSourceSpendV2 { daa: qualified.daa ^ 1, ..qualified },
            QualifiedCaseSourceSpendV2 { full_transaction: Digest([26; 64]), ..qualified },
            QualifiedCaseSourceSpendV2 { projection: Digest([27; 64]), ..qualified },
        ] {
            assert!(check(changed).is_err());
        }
    }

    #[test]
    fn case_preview_binds_once_to_the_actual_acceptance_position_and_fee() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
        use misaka_palw_positive_contract::identity::PUBKEY_BYTES;
        let (row, tx, entries, _) = fixture(&[19; PUBKEY_BYTES]);
        let parent = crate::BlockHash::from_u64_word(5);
        let block = crate::BlockHash::from_u64_word(6);
        let evidence = AssignmentUtxoDebitV2::populated(parent, &tx, &entries).unwrap();
        assert_eq!(evidence.fee, 10);
        assert_eq!(evidence.carrier_block, None);
        // Exercise the independent populated carrier comparison only.
        // No test projection grants a Case or a service entitlement.
        let preview = QualifiedCaseSourceSpendV2 {
            assignment: row.assignment,
            provider: row.authorization.payer,
            evidence,
            daa: 20,
            projection: Digest([19; 64]),
            full_transaction: carrier(&tx).unwrap(),
            transaction: tx.id(),
            debit: tx.inputs[0].previous_outpoint,
            continuation: None,
        };
        let at = |s: QualifiedCaseSourceSpendV2, parent, block, n, entries: &[crate::tx::UtxoEntry], fee| {
            s.with_accepted_utxo_v2(parent, block, n, &tx, entries, fee)
        };
        let actual = at(preview, parent, block, 8, &entries, 10).unwrap();
        assert_eq!((actual.evidence.carrier_block, actual.evidence.ordinal), (Some(NativeHash64(block.as_bytes())), 8));
        assert!(at(actual, parent, block, 8, &entries, 10).is_err());
        assert!(at(preview, block, block, 8, &entries, 10).is_err());
        assert!(at(preview, parent, block, 8, &entries, 11).is_err());
        assert!(at(preview, parent, block, 8, &entries[..1], 10).is_err());
        let mut other = entries.clone();
        other[1].block_daa_score ^= 1;
        assert!(at(preview, parent, block, 8, &other, 10).is_err());
        // A new position on replay must be derived from the fresh pass.
        let replacement = at(preview, parent, block, 9, &entries, 10).unwrap();
        assert_ne!(replacement, actual);
        if usize::BITS > 32 {
            assert!(at(preview, parent, block, usize::MAX, &entries, 10).is_err());
        }
    }

    #[test]
    fn case_source_replay_rejects_reused_response_or_unit_even_at_equal_totals() {
        let (entries, id, provider, expected) = rows();
        let check = |rows: &[PalwDeltaEntryV2]| check_group(rows, id, provider).map(|m| m.projection);
        assert_eq!(check(&entries).unwrap(), expected);
        let mut repeated = entries.clone();
        repeated[2..4].clone_from_slice(&entries[..2]);
        assert!(check(&repeated).is_err());
        // Reuse a single response but rekey its receipt as another unit.
        let (first, paid) = pair(&entries[1], receipt).unwrap();
        let (second, paid_second) = pair(&entries[3], receipt).unwrap();
        let rekey = |row: ServiceReceiptRow, unit| NativeRowBody::ServiceReceipt(ServiceReceiptRow { unit, ..row });
        repeated[3] = change(rekey(first, second.unit), rekey(paid, second.unit));
        assert!(check(&repeated).is_err());
        // Two distinct markers cannot pay two versions of one unit either.
        repeated[2] = entries[2].clone();
        repeated[3] = change(rekey(second, first.unit), rekey(paid_second, first.unit));
        assert!(check(&repeated).is_err());

        // The r1 carrier still determines its own literal receipt order.
        repeated.clone_from(&entries);
        repeated[..4].rotate_left(2);
        assert_ne!(check(&repeated).unwrap(), expected);
    }

    #[test]
    fn full_case_refund_after_partial_spend_preserves_all_prior_service_fees() {
        use crate::palw_positive_assignment_funds_v2::case_cursor_value_v2;
        let (entries, id, provider, _) = rows();
        let prior = check_group(&entries, id, provider).unwrap();
        let (_, before) = pair(&entries[4], |v| if let NativeRowBody::Funding(f) = v { Some(f) } else { None }).unwrap();
        let debit = before.current_outpoint.unwrap();
        let event = source_material(AcceptedOrigin {
            carrier_transaction: NativeHash64([72; 64]),
            accepted_tx_ordinal: prior.case.last_event.accepted_tx_ordinal + 1,
            ..prior.case.last_event
        })
        .unwrap();
        let remaining = case_cursor_value_v2(&before).unwrap();
        let mut after = before.clone();
        after.current_outpoint = None;
        after.last_settlement = Some(event);
        for leg in [&mut after.fee, &mut after.capital, &mut after.surplus] {
            leg.refunded += leg.remaining;
            leg.remaining = 0;
        }
        let check = |a: &FundingRow, d, e, n, r| check_full_balance(&before, a, d, e, n, r);
        check(&after, debit, event, 0, remaining).unwrap();
        assert!(check(&after, prior.debit, event, 0, remaining).is_err());
        assert!(check(&after, debit, before.last_settlement.unwrap(), 0, remaining).is_err());
        assert!(check(&after, debit, event, 1, remaining - 1).is_err());
        assert!(check(&after, debit, event, 0, remaining - 1).is_err());
        let mut diverted = after.clone();
        diverted.fee.refunded -= 1;
        diverted.fee.burned += 1;
        assert!(check(&diverted, debit, event, 0, remaining).is_err());
        let drained = change(NativeRowBody::Funding(before), NativeRowBody::Funding(after));
        assert!(visit_groups(&[drained], |_, _, _| Ok(())).is_err());
    }

    #[test]
    fn source_debit_never_rewrites_withdrawal_after_expiry() {
        use misaka_palw_positive_contract::messages::{ClaimStatus, WitnessStatus};
        let (mut entries, id, provider, _) = rows();
        let (mut prior, mut case) = pair(&entries[5], |body| if let NativeRowBody::Case(c) = body { Some(c) } else { None }).unwrap();
        for row in [&mut prior, &mut case] {
            row.status = ClaimStatus::EndedUnverified;
            row.positive_witness = None;
            row.witness_status = WitnessStatus::Incomplete;
        }
        entries[5] = change(NativeRowBody::Case(prior), NativeRowBody::Case(case));
        check_group(&entries, id, provider).unwrap();
        visit_groups(&entries, |_, _, _| Ok(())).unwrap();
        entries.insert(
            6,
            PalwDeltaEntryV2::KernelRouteRow {
                table: crate::palw_positive_certification_v2::POSITIVE_CERTIFICATION_TABLE_V2,
                key: vec![b'P'; 65],
                old: Some(vec![1]),
                new: Some(vec![2]),
            },
        );
        assert!(check_group(&entries, id, provider).is_err());
        assert!(visit_groups(&entries, |_, _, _| Ok(())).is_err());
    }

    #[test]
    fn case_source_payment_checks_equal_value_positions_and_the_entire_balance() {
        let (mut entries, id, provider, expected) = rows();
        let check = |rows: &[PalwDeltaEntryV2]| check_group(rows, id, provider).map(|m| m.projection);
        assert_eq!(check(&entries).unwrap(), expected);
        entries.swap(0, 2);
        assert!(check(&entries).is_err());
        entries.swap(1, 3);
        assert_ne!(check(&entries).unwrap(), expected);
        entries[..4].rotate_left(2);
        assert_eq!(check(&entries).unwrap(), expected);
        let (before, mut after) = pair(&entries[4], |body| if let NativeRowBody::Funding(f) = body { Some(f) } else { None }).unwrap();
        let original = after.clone();
        after.fee.paid -= 1;
        after.fee.remaining += 1;
        entries[4] = change(NativeRowBody::Funding(before.clone()), NativeRowBody::Funding(after));
        assert!(check(&entries).is_err());
        let mut after = original.clone();
        after.current_outpoint.as_mut().unwrap().index = 1;
        entries[4] = change(NativeRowBody::Funding(before.clone()), NativeRowBody::Funding(after));
        assert!(check(&entries).is_err());
        let mut after = original;
        after.liability.digest = Digest([99; 64]);
        entries[4] = change(NativeRowBody::Funding(before), NativeRowBody::Funding(after));
        assert!(check(&entries).is_err());
    }

    #[test]
    fn archived_case_debit_requires_both_selected_receipts_even_after_a_later_spend() {
        use crate::{
            palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
            palw_state_v2::positive_assignment_funds::settlement::archive::interval,
        };
        let (entries, id, provider, _) = rows();
        let m = check_group(&entries, id, provider).unwrap();
        let at = m.case.last_event;
        let delta = PalwStateDeltaV2 {
            point: PalwBlockContextV2 {
                block: crate::BlockHash::from_bytes(at.accepting_block.0),
                daa_score: at.accepted_daa,
                blue_score: at.accepted_blue_score,
                subsidy: 0,
            },
            entries,
        };
        let mut prefix = PalwChainStateV2::genesis();
        prefix.kernel_route = Some(PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(crate::BlockHash::from_u64_word(7), crate::BlockHash::from_u64_word(8)),
            None,
            misaka_palw_kernel::rows::LedgerScalarsV1::default(),
        ));
        let mut selected = prefix.clone();
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(new) } = entry else { unreachable!() };
            if let Some(before) = old {
                prefix.kernel_route.as_mut().unwrap().aux.insert((*table, key.clone()), before.clone());
            }
            selected.kernel_route.as_mut().unwrap().aux.insert((*table, key.clone()), new.clone());
        }
        let check = |tip: &PalwChainStateV2| {
            interval((&prefix, tip), &delta, at, 0, NativeRowKey::JournalHead(m.case.case)).map(|rows| rows.len())
        };
        assert_eq!(check(&selected).unwrap(), delta.entries.len());
        // A later spend is allowed to move the current C coin. Its own
        // interval must be checked separately by the archive reader.
        let (_, mut next) = pair(&delta.entries[4], |v| if let NativeRowBody::Funding(f) = v { Some(f) } else { None }).unwrap();
        let later = source_material(AcceptedOrigin {
            carrier_transaction: NativeHash64([71; 64]),
            accepted_tx_ordinal: at.accepted_tx_ordinal + 1,
            ..at
        })
        .unwrap();
        next.last_settlement = Some(later);
        next.current_outpoint = Some(NativeOutpoint { transaction: later.origin.carrier_transaction, index: 1 });
        next.fee.remaining -= 1;
        next.fee.paid += 1;
        let set = |tip: &mut PalwChainStateV2, row: &FundingRow| {
            tip.kernel_route.as_mut().unwrap().aux.insert(
                (KERNEL_AUX_TABLE, NativeRowKey::Funding(m.case.case).encode()),
                NativeRowValue::new(NativeRowBody::Funding(row.clone())).unwrap().encode().unwrap(),
            );
        };
        let mut torn = selected.clone();
        let mut changed = next.clone();
        changed.fee.remaining += 1;
        changed.fee.paid -= 1;
        set(&mut torn, &changed);
        assert!(check(&torn).is_err());
        changed = next.clone();
        changed.payer_signature[0] ^= 1;
        set(&mut torn, &changed);
        assert!(check(&torn).is_err());
        changed = next.clone();
        changed.current_outpoint.as_mut().unwrap().transaction = at.carrier_transaction;
        set(&mut torn, &changed);
        assert!(check(&torn).is_err());
        // A complete return can follow a partial debit, but may not
        // reverse even one of the two paid first responses.
        changed = next.clone();
        changed.current_outpoint = None;
        for leg in [&mut changed.fee, &mut changed.capital, &mut changed.surplus] {
            leg.refunded += leg.remaining;
            leg.remaining = 0;
        }
        set(&mut torn, &changed);
        assert!(check(&torn).is_ok());
        changed.fee.paid -= 2;
        changed.fee.refunded += 2;
        set(&mut torn, &changed);
        assert!(check(&torn).is_err());
        set(&mut selected, &next);
        assert!(check(&selected).is_ok());
        for entry in &delta.entries[..4] {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, .. } = entry else { unreachable!() };
            let mut torn = selected.clone();
            let aux = &mut torn.kernel_route.as_mut().unwrap().aux;
            let address = (*table, key.clone());
            aux.remove(&address).unwrap();
            if let Some(unpaid) = old {
                aux.insert(address, unpaid.clone());
            }
            assert!(check(&torn).is_err());
        }
    }

    #[test]
    fn archived_case_debit_rejects_equal_price_receipt_swaps_and_wrong_output_script() {
        use crate::palw_positive_court_v2::coordinator::assignment_body::{
            PositiveAssignmentNativeBodyV2, PositiveAssignmentNativeOperationV2,
        };
        let (mut entries, id, provider, _) = rows();
        let m = check_group(&entries, id, provider).unwrap();
        let case = m.case.case;
        let recipient = Digest([33; 64]);
        let receipts = [1, 3].into_iter().map(|i| pair(&entries[i], receipt).unwrap().0.response).collect();
        let body = PositiveAssignmentNativeBodyV2 {
            version: 2,
            revision: 1,
            operation: PositiveAssignmentNativeOperationV2::SettleAssignment { assignment: id, case: Some(case), receipts },
        };
        let mut tx = crate::tx::Transaction::default();
        tx.payload = vec![1, 0, 176];
        tx.payload.extend_from_slice(&borsh::to_vec(&body).unwrap());
        let out = crate::tx::TransactionOutput::new(2, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&recipient.0));
        tx.outputs = vec![out.clone(), out];
        assert_eq!(archive::ordered(&tx, &entries, id, case, recipient).unwrap().paid(), 4);
        entries[..4].rotate_left(2);
        check_group(&entries, id, provider).unwrap();
        assert!(archive::ordered(&tx, &entries, id, case, recipient).is_err());
        entries[..4].rotate_left(2);
        tx.outputs[1].script_public_key = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&[44; 64]);
        assert!(archive::ordered(&tx, &entries, id, case, recipient).is_err());
    }

    #[test]
    fn case_source_replay_never_joins_a_truncated_payment_to_the_next_event() {
        let (entries, id, provider, _) = rows();
        let visit = |rows: &[PalwDeltaEntryV2]| {
            let mut spans = vec![];
            visit_groups(rows, |start, end, event| {
                check_group(event, id, provider)?;
                spans.push((start, end));
                Ok(())
            })?;
            Ok::<_, PalwStateV2Error>(spans)
        };
        assert_eq!(visit(&entries).unwrap(), vec![(0, 7)]);
        for lost in 0..entries.len() {
            let mut truncated = entries.clone();
            truncated.remove(lost);
            assert!(visit(&truncated).is_err());
            truncated.extend_from_slice(&entries);
            assert!(visit(&truncated).is_err());
        }
        assert!(visit(&[]).unwrap().is_empty());
        for end in 1..entries.len() {
            assert!(visit(&entries[..end]).is_err(), "interior Case payment prefix {end}");
        }
        assert!(visit(&entries[4..]).is_err());
    }
}
