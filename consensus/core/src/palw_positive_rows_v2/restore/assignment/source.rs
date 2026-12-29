//! The assigned Case has its own coin. Its response payments leave receipt
//! and once rows, not AssignmentSettlement rows. Only enter via a bound Use.
use super::*;
use crate::palw_settlement_once_v1::{
    PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementOnceRowV1,
};
use crate::tx::TransactionOutpoint;

fn literal(m: AcceptedMaterial) -> bool {
    m.origin.event_ordinal == 0 && m.digest.0 == m.origin.carrier_transaction.0
}

fn payment(
    aux: &PositiveAuxRowsV2,
    assignment: AssignmentId,
    r: &ServiceReceiptRow,
    latest: Option<AcceptedMaterial>,
) -> Result<Option<(TransactionOutpoint, u64)>, PositiveRowErrorV2> {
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
    Ok(Some((outpoint, amount)))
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

impl Reader<'_> {
    pub(super) fn assigned_source_payments(&mut self, u: &AssignmentUseRow, provider: PrincipalId) -> Result<(), PositiveRowErrorV2> {
        self.visit_sources(u, provider, |_, _| Ok(()))
    }

    fn visit_sources(
        &mut self,
        u: &AssignmentUseRow,
        provider: PrincipalId,
        mut visit: impl FnMut(&ServiceReceiptRow, Option<(TransactionOutpoint, u64)>) -> Result<(), PositiveRowErrorV2>,
    ) -> Result<(), PositiveRowErrorV2> {
        use crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2 as point;
        let NativeRowBody::Funding(f) = self.required(NativeRowKey::Funding(u.case))? else {
            return Err(PositiveRowErrorV2::WrongRowKind);
        };
        if f.funding_origin != u.origin || f.consent.case != u.case {
            return inconsistent();
        }
        let mut prefix =
            NativeRowKey::ServiceReceipt { case: u.case, kind: SourceKind::ArtifactInventory, source: Digest([0; 64]), unit: 0 }
                .encode();
        prefix.truncate(prefix.len() - 73);
        let aux = self.aux;
        let mut total = 0u64;
        let mut latest_input = None;
        let mut outputs = 0u32;
        let mut latest_paid = 0u64;
        let mut predecessor = PriorPayment::default();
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
            let paid = payment(aux, u.assignment, &r, f.last_settlement)?;
            if let Some((input, amount)) = paid {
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
        Ok(())
    }
}

pub(crate) fn visit_assigned_sources_v2(
    aux: &PositiveAuxRowsV2,
    u: &AssignmentUseRow,
    provider: PrincipalId,
    visit: impl FnMut(&ServiceReceiptRow, Option<(TransactionOutpoint, u64)>) -> Result<(), PositiveRowErrorV2>,
) -> Result<(), PositiveRowErrorV2> {
    Reader { aux, report: PositiveRestoreReportV2::default() }.visit_sources(u, provider, visit)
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
        assert_eq!(payment(&aux, id, &r, r.settlement).unwrap(), Some((outpoint, 7)));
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
