//! The op12 header commits the prefix before its accepting block. The
//! selected child commits the actual debit, even after a later rotation.
use super::*;
use kaspa_consensus_core::{
    palw_settlement_once_v1::{
        PALW_SETTLEMENT_ONCE_ROW_VERSION_V1, PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1,
        PalwSettlementObligationV1, PalwSettlementOnceRowV1,
    },
    palw_state_v2::PalwChainStateV2,
};
use misaka_palw_positive_contract::{
    identity::{CaseId, Digest, PrincipalId, ResultId, principal},
    messages::SourceKind,
    rows::{AcceptedMaterial, AcceptedOrigin, BalanceLeg, ServiceReceiptRow},
};

fn material(r: Receipt, carrier: Hash64) -> AcceptedMaterial {
    AcceptedMaterial {
        digest: Digest(r.digest.as_bytes()),
        origin: AcceptedOrigin {
            accepting_block: NativeHash64(r.accepting_block.as_bytes()),
            carrier_block: NativeHash64(carrier.as_bytes()),
            carrier_transaction: NativeHash64(r.transaction.as_bytes()),
            accepted_tx_ordinal: r.tx_ordinal,
            event_ordinal: r.event_ordinal,
            accepted_daa: r.accepted_daa,
            accepted_blue_score: r.accepted_blue_score,
        },
    }
}

pub(super) struct Original {
    key: NativeRowKey,
    result: ResultId,
    provider: PrincipalId,
    duty: AcceptedMaterial,
    response: AcceptedMaterial,
    prior: Option<ServiceReceiptRow>,
    obligation: PalwSettlementObligationV1,
}

fn marker(state: &PalwChainStateV2, obligation: PalwSettlementObligationV1) -> io::Result<Option<&[u8]>> {
    let route = state.kernel_route_state_v1().ok_or_else(held)?;
    Ok(route.aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec())).map(Vec::as_slice))
}

pub(super) fn original(
    state: &PalwChainStateV2,
    report: &Observation,
    delivery: &Delivery,
    assignment: &AssignmentRow,
) -> io::Result<Original> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let Charge::Paid { duty, response, settlement, .. } = s.charge else { return Err(held()) };
    let kind = match delivery.scope.kind {
        SourceScopeKindV2::ArtifactInventory => SourceKind::ArtifactInventory,
        SourceScopeKindV2::Input => SourceKind::Input,
    };
    let key = NativeRowKey::ServiceReceipt {
        case: CaseId(Digest(s.case.as_bytes())),
        kind,
        source: Digest(delivery.scope.source.as_bytes()),
        unit: report.query.unit,
    };
    let provider = principal(&assignment.worker_key);
    let response = material(response, delivery.carrier);
    let obligation = PalwSettlementObligationV1::assignment_service_v2(assignment.id(), response.digest, provider);
    let found = match PositiveRowsV2::new(state).read(key).map_err(|_| held())?.map(|r| r.body) {
        Some(NativeRowBody::ServiceReceipt(row)) => Some(row),
        None => None,
        _ => return Err(held()),
    };
    let prior = unpaid_before(
        found,
        marker(state, obligation)?.is_some(),
        response,
        NativeHash64(settlement.accepting_block.as_bytes()),
        settlement.tx_ordinal,
    )?;
    Ok(Original {
        key,
        result: ResultId(Digest(report.query.result.as_bytes())),
        provider,
        duty: material(duty, delivery.duty_carrier),
        response,
        prior,
        obligation,
    })
}

// A first response in the same accepting block cannot be present in
// its parent. Both readers also reopen the literal op4 independently.
pub(in crate::positive_source::candidate::relay) fn unpaid_before(
    found: Option<ServiceReceiptRow>,
    posted: bool,
    response: AcceptedMaterial,
    block: NativeHash64,
    ordinal: u32,
) -> io::Result<Option<ServiceReceiptRow>> {
    if posted {
        return Err(held());
    }
    let same = response.origin.accepting_block == block;
    match found {
        Some(r) if !same && r.response == response && r.settlement.is_none() => Ok(Some(r)),
        None if same && response.origin.accepted_tx_ordinal < ordinal => Ok(None),
        _ => Err(held()),
    }
}

impl Original {
    fn check(&self, r: ServiceReceiptRow, event: AcceptedMaterial) -> io::Result<()> {
        if NativeRowBody::ServiceReceipt(r).key() != self.key
            || r.result != self.result
            || r.provider != self.provider
            || r.duty != self.duty
            || r.response != self.response
            || r.settlement != Some(event)
            || self.prior.is_some_and(|old| old != (ServiceReceiptRow { settlement: None, ..r }))
        {
            return Err(held());
        }
        Ok(())
    }
}

pub(in crate::positive_source::candidate::relay) fn posted_debit(
    raw: Option<&[u8]>,
    obligation: PalwSettlementObligationV1,
    daa: u64,
) -> io::Result<(TransactionOutpoint, u64)> {
    let row: PalwSettlementOnceRowV1 = borsh::from_slice(raw.ok_or_else(held)?).map_err(|_| held())?;
    let PalwSettlementDebitV1::NativeUtxo { outpoint: debit, amount } = row.debit else { return Err(held()) };
    let expected = PalwSettlementOnceRowV1 {
        version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        obligation,
        consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
        amount,
        debit: PalwSettlementDebitV1::NativeUtxo { outpoint: debit, amount },
        settled_daa: daa,
    };
    if row != expected || amount == 0 {
        return Err(held());
    }
    row.validate_v1(&obligation.id_v1()).map_err(|_| held())?;
    Ok((debit, amount))
}

fn check_marker(
    raw: Option<&[u8]>,
    obligation: PalwSettlementObligationV1,
    debit: TransactionOutpoint,
    amount: u64,
    daa: u64,
) -> io::Result<()> {
    if posted_debit(raw, obligation, daa)? != (debit, amount) {
        return Err(held());
    }
    Ok(())
}

fn spent(mut leg: BalanceLeg, amount: u64, service_limit: u64) -> io::Result<BalanceLeg> {
    leg.validate().map_err(|_| held())?;
    if amount == 0 || leg.burned != 0 || leg.refunded != 0 {
        return Err(held());
    }
    leg.paid = leg.paid.checked_add(amount).ok_or_else(held)?;
    leg.remaining = leg.remaining.checked_sub(amount).filter(|&left| left >= service_limit).ok_or_else(held)?;
    Ok(leg)
}

pub(super) async fn confirm(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    carrier: Hash64,
    prior: &Prior,
    total: u64,
) -> io::Result<()> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let Charge::Paid { settlement, debit, .. } = s.charge else { return Err(held()) };
    let event = material(settlement, carrier);
    let after = Box::pin(after_settlement(client, params, settlement.accepting_block, settlement.accepted_daa)).await?;
    let rows = PositiveRowsV2::new(&after.state);
    let read = |key| rows.read(key).map_err(|_| held())?.map(|row| row.body).ok_or_else(held);
    let original = &prior.receipt;
    let NativeRowBody::ServiceReceipt(r) = read(original.key)? else { return Err(held()) };
    original.check(r, event)?;
    let amounts = s.accounting()?;
    check_marker(marker(&after.state, original.obligation)?, original.obligation, debit, amounts.unit, settlement.accepted_daa)?;

    // Only one op12 can advance this C coin in the
    // block. Its next rotation would need an intervening op14.
    let funding = prior.auth.terms.funding_outpoint;
    let mut expected = prior.funds.clone();
    // Each marker covers one unit. The lock advances once by the whole sum.
    if total < amounts.unit {
        return Err(held());
    }
    expected.fee = spent(expected.fee, total, amounts.service_limit)?;
    expected.current_outpoint = Some(funding);
    expected.last_settlement = Some(event);
    let NativeRowBody::Funding(actual) = read(NativeRowKey::Funding(r.case))? else { return Err(held()) };
    let latest = s.current.ok_or_else(held)?;
    if actual != expected
        || actual.fee.paid > s.paid
        || actual.fee.remaining < s.fee_remaining
        || (latest == native_assignment_outpoint_v2(funding)) != (s.paid == actual.fee.paid)
    {
        return Err(held());
    }
    let purpose = RelayFundingPurposeV2::CaseC;
    let NativeRowBody::FundingRelayAuthorization(auth) = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })? else {
        return Err(held());
    };
    let NativeRowBody::FundingRelayCustody(mut custody) = read(NativeRowKey::FundingRelayCustody { funding, purpose })? else {
        return Err(held());
    };
    custody.check_pair(&auth).map_err(|_| held())?;
    let binding = custody.binding.take().ok_or_else(held)?;
    if auth != prior.auth
        || custody != prior.custody
        || binding.origin != event.origin
        || binding.predecessor != prior.funds.current_outpoint
        || binding.original_funding != prior.funds.original_outpoint
        || binding.original_contract != prior.funds.consent.id().0
    {
        return Err(held());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_settlement_once_v1::PalwSettlementLegV1;

    fn receipt(n: u64) -> AcceptedMaterial {
        let h = Hash64::from_u64_word;
        material(
            Receipt {
                digest: h(n),
                accepting_block: h(10 + n),
                transaction: h(n),
                accepted_daa: n,
                accepted_blue_score: n,
                tx_ordinal: 1,
                event_ordinal: 0,
            },
            h(20 + n),
        )
    }

    #[test]
    fn posting_requires_the_same_first_response_and_accepted_carriers() {
        let due = ServiceReceiptRow {
            case: CaseId(Digest([1; 64])),
            kind: SourceKind::Input,
            source: Digest([2; 64]),
            unit: 0,
            result: ResultId(Digest([3; 64])),
            provider: PrincipalId(Digest([4; 64])),
            duty: receipt(1),
            response: receipt(2),
            bytes: 90,
            additional_work: 1,
            settlement: None,
        };
        let mut expected = Original {
            key: NativeRowBody::ServiceReceipt(due).key(),
            result: due.result,
            provider: due.provider,
            duty: due.duty,
            response: due.response,
            prior: Some(due),
            obligation: PalwSettlementObligationV1::with_party(
                PalwSettlementLegV1::AssignmentServiceFee,
                [5; 64],
                due.provider.0.0,
                0,
            ),
        };
        let event = receipt(3);
        let paid = ServiceReceiptRow { settlement: Some(event), ..due };
        expected.check(paid, event).unwrap();
        assert!(expected.check(due, event).is_err());
        assert!(expected.check(ServiceReceiptRow { bytes: 91, ..paid }, event).is_err());
        assert!(expected.check(paid, receipt(4)).is_err());
        // Intra-block delivery has no parent row. The first accepted
        // request, response and exact source still cannot change.
        expected.prior = None;
        expected.check(paid, event).unwrap();
        let mut other = paid;
        other.response.origin.carrier_block = paid.response.origin.accepting_block;
        assert!(expected.check(other, event).is_err());
        assert!(expected.check(ServiceReceiptRow { kind: SourceKind::ArtifactInventory, ..paid }, event).is_err());
        assert!(expected.check(ServiceReceiptRow { duty: receipt(5), ..paid }, event).is_err());
    }

    #[test]
    fn posted_debit_requires_the_service_marker_for_the_spent_coin() {
        let obligation = PalwSettlementObligationV1::with_party(PalwSettlementLegV1::AssignmentServiceFee, [7; 64], [8; 64], 0);
        let debit = TransactionOutpoint::new(Hash64::from_u64_word(8), 1);
        let row = PalwSettlementOnceRowV1 {
            version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
            obligation,
            consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
            amount: 12,
            debit: PalwSettlementDebitV1::NativeUtxo { outpoint: debit, amount: 12 },
            settled_daa: 23,
        };
        let raw = borsh::to_vec(&row).unwrap();
        let data = Some(raw.as_slice());
        check_marker(data, obligation, debit, 12, 23).unwrap();
        assert_eq!(posted_debit(data, obligation, 23).unwrap(), (debit, 12));
        // The amount paid and the amount withdrawn are both literal.
        let larger = PalwSettlementDebitV1::NativeUtxo { outpoint: debit, amount: 13 };
        let mismatch = borsh::to_vec(&PalwSettlementOnceRowV1 { debit: larger, ..row }).unwrap();
        assert!(posted_debit(Some(mismatch.as_slice()), obligation, 23).is_err());
        assert!(check_marker(None, obligation, debit, 12, 23).is_err());
        assert!(check_marker(data, obligation, TransactionOutpoint::new(debit.transaction_id, 0), 12, 23).is_err());
        assert!(check_marker(data, obligation, debit, 13, 23).is_err());
        assert!(check_marker(data, obligation, debit, 12, 24).is_err());
        assert!(check_marker(data, PalwSettlementObligationV1 { party: [9; 64], ..obligation }, debit, 12, 23).is_err());
    }

    #[test]
    fn one_source_debit_preserves_service_reserve_and_prior_payments() {
        let prior = BalanceLeg { initial: 56, paid: 12, remaining: 44, refunded: 0, burned: 0 };
        assert_eq!(spent(prior, 14, 30).unwrap(), BalanceLeg { paid: 26, remaining: 30, ..prior });
        assert!(spent(prior, 15, 30).is_err());
        assert!(spent(prior, 0, 30).is_err());
        assert!(spent(BalanceLeg { refunded: 1, paid: 11, ..prior }, 14, 30).is_err());
        assert!(spent(BalanceLeg { remaining: u64::MAX, ..prior }, 14, 30).is_err());
    }
}
