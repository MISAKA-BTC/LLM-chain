//! Reconstruct the terminal delta from the pre-debit account and the
//! same aux140 obligations used by the native writer. No receipt list
//! is carried inside the empty op12 itself.
use super::*;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::{AssignmentLegDebitV2, debit_assignment_leg_v2},
    palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementObligationV1 as Obligation},
    palw_state_v2::checked_assignment_marker_v2,
};
use misaka_palw_positive_contract::{identity::principal, rows::BalanceLeg};

fn drain(leg: BalanceLeg, paid: u64) -> io::Result<(BalanceLeg, u64)> {
    let refunded = leg.remaining.checked_sub(paid).ok_or_else(missing)?;
    let debit = AssignmentLegDebitV2 { paid, refunded, burned: 0 };
    Ok((debit_assignment_leg_v2(leg, debit, 0).map_err(|_| missing())?, refunded))
}

fn marker(view: &PalwStateCarriageVerifiedV1, obligation: Obligation) -> io::Result<Option<&[u8]>> {
    let aux = &view.state.kernel_route_state_v1().ok_or_else(missing)?.aux;
    Ok(aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, obligation.id_v1().to_vec())).map(Vec::as_slice))
}

fn amount(bytes: &[u8], obligation: Obligation, debit: NativeOutpoint, daa: u64) -> Option<u64> {
    let row = checked_assignment_marker_v2(&obligation.id_v1(), bytes, debit, daa)?;
    (row.obligation == obligation).then_some(row.amount)
}

pub(super) struct Lines {
    pub services: Vec<(AcceptedMaterial, u64)>,
    pub refunds: [u64; 3],
    markers: Vec<(Obligation, u64)>,
}

impl Lines {
    pub fn confirm(&self, view: &PalwStateCarriageVerifiedV1, debit: NativeOutpoint, daa: u64) -> io::Result<()> {
        for &(id, expected) in &self.markers {
            let raw = marker(view, id)?.ok_or_else(missing)?;
            if amount(raw, id, debit, daa) != Some(expected) {
                return Err(missing());
            }
        }
        Ok(())
    }
}

pub(super) fn collect(
    before: &PalwStateCarriageVerifiedV1,
    latest: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    old: &AssignmentProverFundingRow,
    final_row: &AssignmentProverFundingRow,
    admission: AcceptedMaterial,
    prior: &[AssignmentSettlementRow],
    event: AcceptedMaterial,
) -> io::Result<Lines> {
    let mut next = Box::new(old.clone());
    let debit = next.current_outpoint.take().ok_or_else(missing)?;
    let (fee, service_return) = drain(old.fee, old.earned_service_due)?;
    let (capital, capital_return) = drain(old.capital, 0)?;
    let (surplus, surplus_return) = drain(old.surplus, 0)?;
    next.fee = fee;
    next.capital = capital;
    next.surplus = surplus;
    next.last_settlement = Some(event);
    next.liability_floor = 0;
    next.earned_service_due = 0;
    if next.as_ref() != final_row {
        return Err(missing());
    }
    let refunds = [service_return, capital_return, surplus_return];
    let mut markers = Vec::with_capacity(5);
    let mut services = Vec::with_capacity(2);
    let provider = principal(&a.assignment.worker_key);
    let service = |proof: AcceptedMaterial| Obligation::assignment_service_v2(old.assignment, proof.digest, provider);
    let daa = event.origin.accepted_daa;
    let mut unpaid = old.earned_service_due;
    if !prior.iter().any(|s| s.receipt == admission) {
        let id = service(admission);
        let n = amount(marker(latest, id)?.ok_or_else(missing)?, id, debit, daa).ok_or_else(missing)?;
        unpaid = unpaid.checked_sub(n).ok_or_else(missing)?;
        markers.push((id, n));
        services.push((admission, n));
    }
    if unpaid > 0 {
        if prior.iter().any(|s| s.receipt != admission) {
            return Err(missing());
        }
        let rows = PositiveRowsV2::new(&before.state);
        let mut receipt = None;
        for ordinal in 1..a.journal.next_ordinal {
            let key = NativeRowKey::AssignmentJournalFrame { assignment: old.assignment, ordinal };
            let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows.read(key).map_err(|_| missing())?.map(|r| r.body) else {
                return Err(missing());
            };
            if frame.header.kind != AssignmentJournalEventKindV2::MetadataReceipt {
                continue;
            }
            let proof = frame.payload;
            let id = service(proof);
            let Some(bytes) = marker(latest, id)? else { continue };
            // Other J accounts may also have retention receipts and markers.
            let Some(n) = amount(bytes, id, debit, daa) else { continue };
            if proof.origin.event_ordinal != 0
                || !assignment_tx_precedes_v2(admission.origin, proof.origin)
                || !assignment_tx_precedes_v2(proof.origin, event.origin)
                || n != unpaid
                || receipt.replace(proof).is_some()
            {
                return Err(missing());
            }
        }
        let proof = receipt.ok_or_else(missing)?;
        markers.push((service(proof), unpaid));
        services.push((proof, unpaid));
    }
    for (i, leg) in [old.fee, old.capital, old.surplus].into_iter().enumerate() {
        if refunds[i] != 0 {
            let id =
                Obligation::assignment_return_v2(old.assignment, old.original_outpoint, 1 + i as u8, old.consent.payer, leg.refunded);
            markers.push((id, refunds[i]));
        }
    }
    for &(id, _) in &markers {
        if marker(before, id)?.is_some() {
            return Err(missing());
        }
    }
    let result = Lines { services, refunds, markers };
    result.confirm(latest, debit, daa)?;
    Ok(result)
}

#[cfg(test)]
#[test]
fn join_full_debits_only_unpaid_service_and_returns_the_remaining_leg() {
    let old = BalanceLeg { initial: 101, paid: 13, burned: 0, refunded: 8, remaining: 80 };
    let (paid, returned) = drain(old, 22).unwrap();
    assert_eq!((paid.paid, paid.refunded, paid.remaining, returned), (35, 66, 0, 58));
    assert_eq!(drain(old, 0).unwrap().1, 80);
    assert!(drain(old, 81).is_err());
    assert!(drain(BalanceLeg { remaining: 79, ..old }, 0).is_err());
}

#[cfg(test)]
#[test]
fn join_full_marker_pins_source_leg_prior_returns_and_actual_cursor() {
    use kaspa_consensus_core::palw_settlement_once_v1::{
        PALW_SETTLEMENT_ONCE_ROW_VERSION_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementOnceRowV1,
    };
    let funding = NativeOutpoint { transaction: NativeHash64([1; 64]), index: 0 };
    let input = NativeOutpoint { transaction: NativeHash64([2; 64]), index: 1 };
    let assignment = AssignmentId(Digest([3; 64]));
    let payer = principal(&[4; PUBKEY_BYTES]);
    let subject = |leg, previous| Obligation::assignment_return_v2(assignment, funding, leg, payer, previous);
    let obligation = subject(2, 6);
    let bytes = borsh::to_vec(&PalwSettlementOnceRowV1 {
        version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        obligation,
        consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
        amount: 17,
        debit: PalwSettlementDebitV1::NativeUtxo { outpoint: native_assignment_outpoint_v2(input), amount: 17 },
        settled_daa: 8,
    })
    .unwrap();
    assert_eq!(amount(&bytes, obligation, input, 8), Some(17));
    assert_eq!(amount(&bytes, subject(1, 6), input, 8), None);
    assert_eq!(amount(&bytes, subject(2, 0), input, 8), None);
    assert_eq!(amount(&bytes, obligation, funding, 8), None);
    assert_eq!(amount(&bytes, obligation, input, 9), None);
}
