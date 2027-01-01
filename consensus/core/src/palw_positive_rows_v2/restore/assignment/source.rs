//! The assigned Case has its own coin. Its response payments leave receipt
//! and once rows, not AssignmentSettlement rows. Only enter via a bound Use.
use super::*;
mod chain;
use crate::palw_settlement_once_v1::{
    PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementOnceRowV1,
};
use crate::tx::TransactionOutpoint;

fn literal(m: AcceptedMaterial) -> bool {
    m.origin.event_ordinal == 0 && m.digest.0 == m.origin.carrier_transaction.0
}

// A transaction cannot reappear at another accepted position in the Case.
fn selected_by(at: AcceptedOrigin, last: AcceptedOrigin) -> bool {
    at == last || (at.carrier_transaction != last.carrier_transaction && relay_origin_precedes_v2(at, last))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Paid {
    input: TransactionOutpoint,
    amount: u64,
    id: [u8; 64],
}

fn payment(
    aux: &PositiveAuxRowsV2,
    assignment: AssignmentId,
    r: &ServiceReceiptRow,
    latest: Option<AcceptedMaterial>,
) -> Result<Option<Paid>, PositiveRowErrorV2> {
    let obligation = PalwSettlementObligationV1::assignment_service_v2(assignment, r.response.digest, r.provider);
    let id = obligation.id_v1();
    let bytes = aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, id.to_vec()));
    let Some(event) = r.settlement else {
        return if bytes.is_none() { Ok(None) } else { inconsistent() };
    };
    let wrong = PositiveRowErrorV2::InconsistentLinks;
    let last = latest.ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
    if !literal(event)
        || !relay_origin_precedes_v2(r.response.origin, event.origin)
        || (event != last && !relay_origin_precedes_v2(event.origin, last.origin))
    {
        return inconsistent();
    }
    let marker: PalwSettlementOnceRowV1 =
        borsh::from_slice(bytes.ok_or(PositiveRowErrorV2::MissingRequiredRow)?).map_err(|_| wrong)?;
    marker.validate_v1(&id).map_err(|_| wrong)?;
    let PalwSettlementDebitV1::NativeUtxo { outpoint, amount } = marker.debit else { return inconsistent() };
    if marker.consumer != PalwSettlementConsumerV1::AssignmentNativeUtxo
        || marker.obligation != obligation
        || marker.settled_daa != event.origin.accepted_daa
        || marker.amount != amount
        || amount == 0
        || outpoint.transaction_id.as_bytes() == event.origin.carrier_transaction.0
    {
        return inconsistent();
    }
    Ok(Some(Paid { input: outpoint, amount, id }))
}

// The receipt key is ordered by source and unit. Track the immediately
// preceding *payment* and its output count without a per-payment index.
#[derive(Default)]
struct PriorPayment {
    origin: Option<AcceptedOrigin>,
    input: Option<TransactionOutpoint>,
    outputs: u32,
}

impl PriorPayment {
    fn observe(&mut self, event: AcceptedOrigin, input: TransactionOutpoint) -> Result<(), PositiveRowErrorV2> {
        let old = self.origin;
        observe_debit(&mut self.origin, event)?;
        if old != self.origin {
            self.outputs = 0;
            self.input = None;
        }
        if self.origin == Some(event) {
            if self.input.replace(input).is_some_and(|i| i != input) {
                return inconsistent();
            }
            self.outputs = self.outputs.checked_add(1).ok_or(ContractError::Budget)?;
        }
        Ok(())
    }

    fn continues_into(&self, spent: TransactionOutpoint) -> bool {
        self.origin.is_some_and(|e| {
            spent.transaction_id.as_bytes() == e.carrier_transaction.0 && spent.index == self.outputs && self.input != Some(spent)
        })
    }
}

// One literal response creates one first-unit receipt. A request can cover
// several units, and a spend can settle several receipts, but neither may
// also act as the response or occupy a second selected position. One
// op3 names one kind and source, even when it spans multiple units. A
// complete request range still needs its retained native carriage.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Request(SourceKind, Digest),
    Response,
    Spend,
}

type Event = (AcceptedOrigin, Action);
const _: () = assert!(
    3 * std::mem::size_of::<Event>() + std::mem::size_of::<chain::Debit>()
        <= crate::palw_native_resource_v1::positive_rows::POSITIVE_ROW_ASSIGNMENT_NONCE_INDEX_BYTES_V1
);

fn check_events(events: &mut [Event], use_at: AcceptedOrigin) -> Result<(), PositiveRowErrorV2> {
    events.sort_unstable_by_key(|(at, _)| at.carrier_transaction.0);
    if events.iter().any(|(at, _)| at.carrier_transaction == use_at.carrier_transaction)
        || events.windows(2).any(|w| {
            let (at, kind) = w[0];
            at.carrier_transaction == w[1].0.carrier_transaction && (kind == Action::Response || w[0] != w[1])
        })
    {
        return inconsistent();
    }
    events.sort_unstable_by_key(|(at, _)| (at.accepted_blue_score, at.accepted_tx_ordinal, at.event_ordinal));
    if events.windows(2).any(|w| w[0] != w[1] && !relay_origin_precedes_v2(w[0].0, w[1].0)) {
        return inconsistent();
    }
    Ok(())
}

pub(crate) fn assigned_receipt_count_v2(aux: &PositiveAuxRowsV2, case: CaseId) -> usize {
    let prefix = source_prefix(case);
    aux.range((KERNEL_AUX_TABLE, prefix.clone())..)
        .take_while(|((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(&prefix))
        .count()
}

fn source_prefix(case: CaseId) -> Vec<u8> {
    let mut prefix =
        NativeRowKey::ServiceReceipt { case, kind: SourceKind::ArtifactInventory, source: Digest([0; 64]), unit: 0 }.encode();
    prefix.truncate(prefix.len() - 73);
    prefix
}

// The union material is the latest accepted request for this source,
// not its latest response. Even a fully overlapping request advances it.
// A source without a response still has to be present on the selected cut.
pub(crate) fn check_replayed_unions_v2(
    aux: &PositiveAuxRowsV2,
    u: &AssignmentUseRow,
    last: AcceptedOrigin,
    cutoff: u64,
    expected_units: u64,
    mut original: impl FnMut(SourceKind, Digest) -> Option<SourceUnionRow>,
) -> Result<(u64, u64), PositiveRowErrorV2> {
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let mut requested = 0;
    let mut completed = 0;
    reader.assigned_unions(u, last, cutoff, |row| {
        if original(row.kind, row.source) != Some(row) {
            return inconsistent();
        }
        add(&mut requested, row.requested_units)?;
        add(&mut completed, row.completed_units)?;
        Ok(())
    })?;
    // Keys are unique, all requested counts are positive, and every
    // selected row matched the replay. A deficit thus means missing rows.
    if requested < expected_units {
        return Err(PositiveRowErrorV2::MissingRequiredRow);
    }
    if requested != expected_units {
        return inconsistent();
    }
    Ok((requested, completed))
}

impl Reader<'_> {
    pub(super) fn assigned_unions(
        &mut self,
        u: &AssignmentUseRow,
        last: AcceptedOrigin,
        cutoff: u64,
        mut visit: impl FnMut(SourceUnionRow) -> Result<(), PositiveRowErrorV2>,
    ) -> Result<(), PositiveRowErrorV2> {
        self.visit_case_unions(u.case, |union| {
            let request = union.union.origin;
            if !literal(union.union)
                || union.requested_units == 0
                || request.accepted_daa >= cutoff
                || !relay_origin_precedes_v2(u.origin, request)
                || !selected_by(request, last)
            {
                return inconsistent();
            }
            visit(union)
        })
    }

    pub(super) fn assigned_source_payments(
        &mut self,
        u: &AssignmentUseRow,
        provider: PrincipalId,
        earned: u64,
        last: AcceptedOrigin,
        cutoff: u64,
        carriers: &mut FundingCarriers,
    ) -> Result<(u64, FundingRow), PositiveRowErrorV2> {
        // Only restore lacks the chronological native archive. Size scratch
        // from actual keys, never a remote usage counter or a coin amount.
        let n = assigned_receipt_count_v2(self.aux, u.case);
        add(&mut self.report.reference_reads, u64::try_from(n).map_err(|_| ContractError::Budget)?)?;
        // The latest request may be pending or fully overlap an older
        // duty. In both cases it still occupies one native carrier. Append
        // these first: the 3-Event nonce allowance above covers growth for
        // each union, then the exact additional reservation per receipt.
        let mut events = Vec::new();
        self.assigned_unions(u, last, cutoff, |row| {
            FundingCarriers::append(&mut events, (row.union.origin, Action::Request(row.kind, row.source)))
        })?;
        events.try_reserve_exact(n.checked_mul(3).ok_or(ContractError::Budget)?).map_err(|_| ContractError::Budget)?;
        let mut debits = Vec::new();
        debits.try_reserve_exact(n).map_err(|_| ContractError::Budget)?;
        // Only the logical length is part of replay. Allocators may round
        // capacity up; at most 3 events and one debit follow per receipt.
        let mut unpaid = 0u64;
        let f = self.visit_sources(u, provider, |r, paid| {
            if r.response.origin.accepted_daa >= cutoff
                || !selected_by(r.response.origin, last)
                || r.settlement.is_some_and(|spend| !selected_by(spend.origin, last))
            {
                return inconsistent();
            }
            if paid.is_none() {
                add(&mut unpaid, 1)?;
            }
            events.push((r.duty.origin, Action::Request(r.kind, r.source)));
            events.push((r.response.origin, Action::Response));
            if let Some(Paid { input, amount, id }) = paid {
                carriers.mark(id)?;
                let event = r.settlement.ok_or(PositiveRowErrorV2::MissingRequiredRow)?.origin;
                events.push((event, Action::Spend));
                debits.push(chain::Debit { event, response: r.response.digest, input, amount });
            }
            Ok(())
        })?;
        self.retained_initial(RelayFundingPurposeV2::CaseC, f.original_outpoint, f.funding_origin, f.consent.id().0)?;
        check_events(&mut events, u.origin)?;
        // One journal frame per distinct request, response or partial
        // spend. A union can repeat the duty of several first receipts,
        // and one payment can settle several of them in the same frame.
        let mut frames = 0;
        for group in events.chunk_by(|a, b| a == b) {
            add(&mut frames, 1)?;
            if group[0].1 == Action::Spend {
                carriers.push(group[0].0)?;
            }
        }
        let due = crate::palw_positive_assignment_funds_v2::unpaid_first_source_v2(earned, f.fee.paid, f.fee.remaining, unpaid)
            .ok_or(PositiveRowErrorV2::InconsistentLinks)?;
        if due != 0 && f.current_outpoint.is_none() {
            return inconsistent();
        }
        chain::check(self, u.assignment, &f, &mut debits)?;
        Ok((frames, f))
    }

    fn visit_sources(
        &mut self,
        u: &AssignmentUseRow,
        provider: PrincipalId,
        mut visit: impl FnMut(&ServiceReceiptRow, Option<Paid>) -> Result<(), PositiveRowErrorV2>,
    ) -> Result<FundingRow, PositiveRowErrorV2> {
        use crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2 as point;
        let NativeRowBody::Funding(f) = self.required(NativeRowKey::Funding(u.case))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        if f.funding_origin != u.origin || f.consent.case != u.case {
            return inconsistent();
        }
        let prefix = source_prefix(u.case);
        let aux = self.aux;
        let mut total = 0u64;
        let mut latest_input = None;
        let mut outputs = 0u32;
        let mut latest_paid = 0u64;
        let mut predecessor = PriorPayment::default();
        // All units of a (kind, source) are contiguous in the key range.
        let mut current: Option<SourceUnionRow> = None;
        for ((table, key), bytes) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            add(&mut self.report.reference_reads, 2)?;
            let NativeRowBody::ServiceReceipt(r) = self.decode(key, bytes)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if r.case != u.case
                || r.result != u.result
                || r.provider != provider
                || !literal(r.duty)
                || !literal(r.response)
                || !relay_origin_precedes_v2(u.origin, r.duty.origin)
                || !relay_origin_precedes_v2(r.duty.origin, r.response.origin)
            {
                return inconsistent();
            }
            if current.is_none_or(|row| (row.kind, row.source) != (r.kind, r.source)) {
                current = Some(self.union(u.case, r.kind, r.source)?);
            }
            let union = current.ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
            if r.unit >= union.source_units
                || union.completed_units == 0
                || !literal(union.union)
                || !selected_by(r.duty.origin, union.union.origin)
            {
                return inconsistent();
            }
            let paid = payment(aux, u.assignment, &r, f.last_settlement)?;
            if let Some(Paid { input, amount, .. }) = paid {
                add(&mut total, amount)?;
                if total > f.fee.paid || f.current_outpoint.map(point) == Some(input) {
                    return inconsistent();
                }
                if r.settlement == f.last_settlement {
                    if latest_input.replace(input).is_some_and(|i| i != input) {
                        return inconsistent();
                    }
                    outputs = outputs.checked_add(1).ok_or(ContractError::Budget)?;
                    add(&mut latest_paid, amount)?;
                } else {
                    predecessor.observe(r.settlement.ok_or(PositiveRowErrorV2::MissingRequiredRow)?.origin, input)?;
                }
            }
            visit(&r, paid)?;
        }
        // The current source writer emits one output per paid receipt and
        // then the Case continuation. Foreign change comes after that coin.
        if let Some(input) = latest_input {
            let last = f.last_settlement.ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
            if f.current_outpoint.is_some_and(|p| p.index != outputs || p.transaction != last.origin.carrier_transaction)
                || (input == point(f.original_outpoint) && (predecessor.origin.is_some() || latest_paid != f.fee.paid))
                || (predecessor.origin.is_some() && !predecessor.continues_into(input))
                || (predecessor.origin.is_none()
                    && total == f.fee.paid
                    && input != point(f.original_outpoint)
                    && [f.fee, f.capital, f.surplus].iter().all(|l| l.refunded == 0 && l.burned == 0)
                    && f.capital.paid == 0
                    && f.surplus.paid == 0)
            {
                return inconsistent();
            }
        }
        Ok(f)
    }
}

pub(crate) fn visit_assigned_sources_v2(
    aux: &PositiveAuxRowsV2,
    u: &AssignmentUseRow,
    provider: PrincipalId,
    mut visit: impl FnMut(&ServiceReceiptRow, Option<(TransactionOutpoint, u64)>) -> Result<(), PositiveRowErrorV2>,
) -> Result<(), PositiveRowErrorV2> {
    Reader { aux, report: PositiveRestoreReportV2::default() }
        .visit_sources(u, provider, |r, paid| visit(r, paid.map(|p| (p.input, p.amount))))
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_rows_v2::tests::{d, origin};
    use crate::palw_settlement_once_v1::PALW_SETTLEMENT_ONCE_ROW_VERSION_V1;

    fn event(n: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            digest: d(n),
            origin: AcceptedOrigin {
                carrier_transaction: NativeHash64([n; 64]),
                accepted_tx_ordinal: n.into(),
                event_ordinal: 0,
                ..origin()
            },
        }
    }

    fn requested(case: CaseId, completed: u64) -> SourceUnionRow {
        SourceUnionRow {
            case,
            kind: SourceKind::Input,
            source: d(5),
            source_units: 8,
            requested_units: completed.max(2),
            completed_units: completed,
            union: event(10),
        }
    }

    #[test]
    fn pending_source_union_requires_the_last_literal_request_even_after_an_equal_count_replacement() {
        let u = AssignmentUseRow {
            assignment: AssignmentId(d(1)),
            case: CaseId(d(2)),
            result: ResultId(d(3)),
            origin: event(7).origin,
            binding: event(7),
        };
        let first = requested(u.case, 1);
        let pending = SourceUnionRow { source: d(8), union: event(15), ..requested(u.case, 0) };
        let selected = |rows: &[SourceUnionRow]| -> PositiveAuxRowsV2 {
            rows.iter()
                .map(|row| {
                    let value = NativeRowValue::new(NativeRowBody::SourceUnion(*row)).unwrap();
                    ((KERNEL_AUX_TABLE, value.body.key().encode()), value.encode().unwrap())
                })
                .collect()
        };
        let read = |rows: &[SourceUnionRow], at, cutoff| {
            check_replayed_unions_v2(&selected(rows), &u, event(at).origin, cutoff, 4, |kind, id| {
                [first, pending].into_iter().find(|r| r.kind == kind && r.source == id)
            })
        };
        let cutoff = u.origin.accepted_daa + 1;
        assert_eq!(read(&[pending, first], 15, cutoff).unwrap(), (4, 1));
        assert!(matches!(read(&[first], 20, cutoff), Err(PositiveRowErrorV2::MissingRequiredRow)));
        for wrong in [
            SourceUnionRow { source: d(9), ..pending },
            SourceUnionRow { kind: SourceKind::ArtifactInventory, ..pending },
            SourceUnionRow { union: event(14), ..pending },
            SourceUnionRow { completed_units: 1, ..pending },
        ] {
            assert!(matches!(read(&[first, wrong], 20, cutoff), Err(PositiveRowErrorV2::InconsistentLinks)));
        }
        assert!(read(&[first, pending], 14, cutoff).is_err());
        assert!(read(&[first, pending], 16, cutoff - 1).is_err());
        assert_eq!(read(&[first, pending], 20, cutoff).unwrap(), (4, 1));
    }

    #[test]
    fn assigned_source_restore_checks_unpaid_first_units_before_any_debit() {
        let (_, result, _, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let u = AssignmentUseRow {
            assignment: AssignmentId(d(9)),
            case: f.consent.case,
            result: result.result.id(),
            origin: f.funding_origin,
            binding: AcceptedMaterial { origin: f.funding_origin, digest: d(12) },
        };
        let provider = PrincipalId(d(6));
        let mut aux = PositiveAuxRowsV2::new();
        let write = |body| {
            let row = NativeRowValue::new(body).unwrap();
            ((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap())
        };
        f.last_settlement = None;
        aux.extend([write(NativeRowBody::Funding(f))]);
        let receipt = |unit, response| {
            NativeRowBody::ServiceReceipt(ServiceReceiptRow {
                case: u.case,
                kind: SourceKind::Input,
                source: d(5),
                unit,
                result: u.result,
                duty: event(10),
                response,
                provider,
                bytes: 100,
                additional_work: 1,
                settlement: None,
            })
        };
        let audit = |aux: &PositiveAuxRowsV2, earned, cutoff| {
            Reader { aux, report: PositiveRestoreReportV2::default() }.assigned_source_payments(
                &u,
                provider,
                earned,
                event(20).origin,
                cutoff,
                &mut FundingCarriers::default(),
            )
        };
        let check = |aux: &PositiveAuxRowsV2| audit(aux, 2, u64::MAX);
        aux.extend([write(receipt(1, event(12))), write(receipt(2, event(11)))]);
        assert!(matches!(check(&aux), Err(PositiveRowErrorV2::MissingRequiredRow)));
        for (n, expected) in [(9, None), (10, Some(3)), (11, None), (12, None), (14, Some(4))] {
            aux.extend([write(NativeRowBody::SourceUnion(SourceUnionRow { union: event(n), ..requested(u.case, 2) }))]);
            // A later overlap does not replace either original response
            // duty or occupy its response transaction.
            assert_eq!(check(&aux).ok().map(|(frames, _)| frames), expected);
        }
        check(&aux).unwrap();
        assert!(audit(&aux, 1, u64::MAX).is_err());
        assert!(audit(&aux, 11, u64::MAX).is_err());
        assert!(audit(&aux, 2, event(12).origin.accepted_daa).is_err());
        let mut collision = event(13);
        collision.origin.accepted_tx_ordinal = 12;
        let mut shifted = event(12);
        shifted.origin.accepted_tx_ordinal = 14;
        for bad in [event(12), collision, shifted] {
            aux.extend([write(receipt(2, bad))]);
            assert!(check(&aux).is_err());
            aux.extend([write(receipt(2, event(11)))]);
            check(&aux).unwrap();
        }
    }

    #[test]
    fn pending_union_keeps_its_own_request_position_without_receipts() {
        let (_, result, _, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let u = AssignmentUseRow {
            assignment: AssignmentId(d(9)),
            case: f.consent.case,
            result: result.result.id(),
            origin: f.funding_origin,
            binding: AcceptedMaterial { origin: f.funding_origin, digest: d(12) },
        };
        f.last_settlement = None;
        let first = requested(u.case, 0);
        let next = SourceUnionRow { source: d(6), union: event(11), ..first };
        let check = |other| {
            let mut aux = PositiveAuxRowsV2::new();
            let mut put = |body| {
                let row = NativeRowValue::new(body).unwrap();
                aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
            };
            put(NativeRowBody::Funding(f.clone()));
            put(NativeRowBody::SourceUnion(first));
            put(NativeRowBody::SourceUnion(other));
            Reader { aux: &aux, report: PositiveRestoreReportV2::default() }.assigned_source_payments(
                &u,
                PrincipalId(d(6)),
                0,
                event(12).origin,
                u64::MAX,
                &mut FundingCarriers::default(),
            )
        };
        assert_eq!(check(next).unwrap().0, 2);
        assert!(check(SourceUnionRow { union: first.union, ..next }).is_err());
        assert!(check(SourceUnionRow { kind: SourceKind::ArtifactInventory, ..first }).is_err());
        let mut moved = next;
        moved.union.origin.accepted_tx_ordinal = first.union.origin.accepted_tx_ordinal;
        assert!(check(moved).is_err());
        let mut reused = first.union;
        reused.origin.accepted_tx_ordinal = next.union.origin.accepted_tx_ordinal;
        assert!(check(SourceUnionRow { union: reused, ..next }).is_err());
        check(next).unwrap();
    }

    #[test]
    fn one_source_request_cannot_restore_unpaid_units_from_a_different_inventory() {
        let request = |kind, id| (event(10).origin, Action::Request(kind, d(id)));
        let original = request(SourceKind::Input, 5);
        let check = |other| {
            check_events(
                &mut [(event(12).origin, Action::Response), original, (event(11).origin, Action::Response), other],
                event(8).origin,
            )
        };
        check(original).unwrap();
        assert!(check(request(SourceKind::ArtifactInventory, 5)).is_err());
        assert!(check(request(SourceKind::Input, 6)).is_err());
        check(original).unwrap();
    }

    #[test]
    fn assigned_case_restore_rejects_a_detached_middle_coin_with_the_same_tail_and_total() {
        use crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2 as point;
        let (_, result, _, mut f, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let u = AssignmentUseRow {
            assignment: AssignmentId(d(9)),
            case: f.consent.case,
            result: result.result.id(),
            origin: f.funding_origin,
            binding: AcceptedMaterial { origin: f.funding_origin, digest: d(12) },
        };
        let provider = PrincipalId(d(6));
        let coin = |n, index| NativeOutpoint { transaction: event(n).origin.carrier_transaction, index };
        let insert = |aux: &mut PositiveAuxRowsV2, body| {
            let row = NativeRowValue::new(body).unwrap();
            aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
        };
        let at = |aux: &PositiveAuxRowsV2, last| {
            Reader { aux, report: PositiveRestoreReportV2::default() }.assigned_source_payments(
                &u,
                provider,
                5,
                last,
                u64::MAX,
                &mut FundingCarriers::default(),
            )
        };
        let check = |aux: &PositiveAuxRowsV2| at(aux, event(60).origin);
        let mut aux = PositiveAuxRowsV2::new();
        f.last_settlement = None;
        insert(&mut aux, NativeRowBody::Funding(f.clone()));
        Reader { aux: &aux, report: PositiveRestoreReportV2::default() }
            .assigned_source_payments(&u, provider, 0, u.origin, u64::MAX, &mut FundingCarriers::default())
            .unwrap();
        assert!(check(&aux).is_err());
        insert(&mut aux, NativeRowBody::SourceUnion(requested(u.case, 5)));
        // Receipt key order is deliberately unrelated to accepted spend
        // order. The second payment has two outputs before its continuation.
        let install = |aux: &mut PositiveAuxRowsV2, unit: u8, n: u8, input: NativeOutpoint| {
            let receipt = ServiceReceiptRow {
                case: u.case,
                kind: SourceKind::Input,
                source: d(5),
                unit: u64::from(unit),
                result: u.result,
                duty: event(10),
                response: event(11 + unit),
                provider,
                bytes: 100,
                additional_work: 1,
                settlement: Some(event(n)),
            };
            let obligation = PalwSettlementObligationV1::assignment_service_v2(u.assignment, receipt.response.digest, provider);
            let marker = PalwSettlementOnceRowV1 {
                version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
                obligation,
                consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
                amount: 1,
                debit: PalwSettlementDebitV1::NativeUtxo { outpoint: point(input), amount: 1 },
                settled_daa: event(n).origin.accepted_daa,
            };
            aux.insert((PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec()), borsh::to_vec(&marker).unwrap());
            insert(aux, NativeRowBody::ServiceReceipt(receipt));
        };
        for (unit, n, input) in
            [(4, 30, f.original_outpoint), (0, 40, coin(30, 1)), (3, 40, coin(30, 1)), (2, 50, coin(40, 2)), (1, 60, coin(50, 1))]
        {
            install(&mut aux, unit, n, input);
        }
        f.fee.paid = 5;
        f.fee.remaining -= 5;
        f.last_settlement = Some(event(60));
        f.current_outpoint = Some(coin(60, 1));
        insert(&mut aux, NativeRowBody::Funding(f.clone()));
        // A fully overlapping request still has to be a different
        // transaction from every prior payment, including a middle spend.
        for (n, expected) in [(40, None), (41, Some(11)), (10, Some(10))] {
            insert(&mut aux, NativeRowBody::SourceUnion(SourceUnionRow { union: event(n), ..requested(u.case, 5) }));
            // One original request, five responses and four spends.
            // Only a distinct overlapping request adds another frame.
            assert_eq!(check(&aux).ok().map(|(frames, _)| frames), expected);
        }
        // An otherwise connected chain must end inside this Case journal.
        assert!(at(&aux, event(59).origin).is_err());
        let shifted = AcceptedOrigin { accepted_tx_ordinal: 61, ..event(60).origin };
        assert!(at(&aux, shifted).is_err());
        at(&aux, event(61).origin).unwrap();
        let mut carriers = FundingCarriers::default();
        Reader { aux: &aux, report: PositiveRestoreReportV2::default() }
            .assigned_source_payments(&u, provider, 5, event(60).origin, u64::MAX, &mut carriers)
            .unwrap();
        // Five units occupy four transactions. A conflicting A/J frame
        // must be rejected even for a nonterminal two-unit payment.
        assert_eq!(carriers.events.len(), 4);
        assert_eq!(carriers.once.len(), 5);
        let mut reads = 0;
        carriers.check_markers(&aux, &mut reads).unwrap();
        assert_eq!(reads, 5);
        // Same number and total, but one ID used twice and one unowned.
        carriers.once[0] = carriers.once[1];
        assert!(carriers.check_markers(&aux, &mut reads).is_err());
        carriers.push(event(40).origin).unwrap();
        assert!(carriers.check().is_err());
        check(&aux).unwrap();
        for (unit, n, wrong, right) in [
            (4, 30, coin(25, 1), f.original_outpoint),
            (0, 40, coin(30, 2), coin(30, 1)),
            (2, 50, coin(40, 1), coin(40, 2)),
            (2, 50, coin(30, 1), coin(40, 2)),
        ] {
            install(&mut aux, unit, n, wrong);
            assert!(check(&aux).is_err());
            install(&mut aux, unit, n, right);
            check(&aux).unwrap();
        }
        // Replacing one accepted transaction also changes the next debit.
        install(&mut aux, 4, 31, f.original_outpoint);
        assert!(check(&aux).is_err());
        install(&mut aux, 0, 40, coin(31, 1));
        assert!(check(&aux).is_err());
        install(&mut aux, 3, 40, coin(31, 1));
        check(&aux).unwrap();
        f.fee.paid += 1;
        f.fee.remaining -= 1;
        insert(&mut aux, NativeRowBody::Funding(f));
        assert!(check(&aux).is_err());
    }

    #[test]
    fn previous_case_payment_counts_all_outputs_across_unsorted_source_units() {
        let original = TransactionOutpoint::default();
        let point = |n: u8, index| TransactionOutpoint::new(crate::TransactionId::from_bytes([n; 64]), index);
        let mut prior = PriorPayment::default();
        prior.observe(event(8).origin, original).unwrap();
        prior.observe(event(14).origin, point(11, 1)).unwrap();
        prior.observe(event(11).origin, point(8, 1)).unwrap();
        prior.observe(event(14).origin, point(11, 1)).unwrap();
        assert!(prior.continues_into(point(14, 2)));
        assert!(!prior.continues_into(point(14, 1)));
        assert!(!prior.continues_into(point(11, 2)));
        assert!(prior.observe(event(14).origin, point(11, 2)).is_err());
    }

    #[test]
    fn assigned_source_restore_tracks_the_literal_response_and_debit_across_undo() {
        let id = AssignmentId(d(9));
        let r = ServiceReceiptRow {
            case: CaseId(d(2)),
            kind: SourceKind::Input,
            source: d(5),
            unit: 4,
            result: ResultId(d(3)),
            duty: event(10),
            response: event(11),
            provider: PrincipalId(d(6)),
            bytes: 100,
            additional_work: 1,
            settlement: Some(event(12)),
        };
        let unpaid = ServiceReceiptRow { settlement: None, ..r };
        let mut aux = PositiveAuxRowsV2::new();
        let obligation = PalwSettlementObligationV1::assignment_service_v2(id, r.response.digest, r.provider);
        let outpoint = TransactionOutpoint::default();
        let marker = PalwSettlementOnceRowV1 {
            version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
            obligation,
            consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
            amount: 7,
            debit: PalwSettlementDebitV1::NativeUtxo { outpoint, amount: 7 },
            settled_daa: r.response.origin.accepted_daa,
        };
        let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec());
        assert_eq!(payment(&aux, id, &unpaid, None).unwrap(), None);
        assert!(payment(&aux, id, &r, r.settlement).is_err());
        aux.insert(key.clone(), borsh::to_vec(&marker).unwrap());
        assert_eq!(payment(&aux, id, &r, r.settlement).unwrap(), Some(Paid { input: outpoint, amount: 7, id: obligation.id_v1() }));
        assert!(payment(&aux, id, &unpaid, None).is_err());
        assert!(payment(&aux, id, &r, Some(event(11))).is_err());
        for bad in [
            ServiceReceiptRow { provider: PrincipalId(d(8)), ..r },
            ServiceReceiptRow { response: event(12), ..r },
            ServiceReceiptRow { response: event(7), ..r },
            ServiceReceiptRow { settlement: Some(AcceptedMaterial { digest: d(77), ..event(12) }), ..r },
        ] {
            assert!(payment(&aux, id, &bad, r.settlement).is_err());
        }
        for bad in [
            PalwSettlementOnceRowV1 { amount: 6, ..marker },
            PalwSettlementOnceRowV1 { settled_daa: marker.settled_daa + 1, ..marker },
        ] {
            aux.insert(key.clone(), borsh::to_vec(&bad).unwrap());
            assert!(payment(&aux, id, &r, r.settlement).is_err());
        }
        aux.remove(&key);
        assert_eq!(payment(&aux, id, &unpaid, None).unwrap(), None);
    }
}
