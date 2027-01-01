//! Open -> Join* -> Cancel/Expire -> first A return. The shared op12
//! reader validates the carrier, inputs, outputs, R2 and once rows. Only
//! the decision and source split differ from a failed, consumed Case.
use super::*;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::unused_return_matches_v2, palw_settlement_once_v1::PalwSettlementObligationV1,
    palw_state_v2::unused_assignment_refund_quote_v2,
};
use misaka_palw_positive_contract::identity::PrincipalId;

fn split(
    quote: &UnusedAssignmentRefundQuoteV2,
    original: NativeOutpoint,
    payer: PrincipalId,
    event: AcceptedOrigin,
    group: &[AssignmentSettlementRow],
) -> io::Result<()> {
    let mut rows = group.iter();
    for (ordinal, (source, amount)) in [(0, quote.worker), (3, quote.surplus)].into_iter().filter(|(_, n)| *n > 0).enumerate() {
        let row = rows.next().ok_or_else(missing)?;
        let due = PalwSettlementObligationV1::assignment_return_v2(quote.assignment, original, source, payer, 0);
        if row.ordinal != ordinal as u64
            || row.assignment != quote.assignment
            || row.origin != event
            || row.debit != original
            || row.receipt != quote.receipt
            || row.leg != AssignmentSettlementLegV2::Refund
            || row.funding != AssignmentSettlementFundingV2::Poster
            || row.amount != amount
            || row.party != payer
            || row.recipient.0 != quote.recipient.as_bytes()
            || row.once != (AcceptedMaterial { origin: event, digest: Digest(due.id_v1()) })
        {
            return Err(missing());
        }
    }
    if group.is_empty() || rows.next().is_some() {
        return Err(missing());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn check(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    before: &PalwStateCarriageVerifiedV1,
    selected: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    group: &[AssignmentSettlementRow],
    frame: &AssignmentJournalFrameRow,
) -> io::Result<close::Evidence> {
    let at = frame.header.origin;
    let quote = unused_assignment_refund_quote_v2(&before.state, a.assignment.id(), at.accepted_daa).map_err(|_| missing())?;
    let prior = PositiveRowsV2::new(&before.state).assignment(quote.assignment).map_err(|_| missing())?;
    let closed = close::selected(before, &prior.journal, quote.receipt, None)?.close;
    let evidence = close::selected(selected, &a.journal, quote.receipt, Some(at))?;
    if a.use_row.is_some()
        || a.assignment.status != quote.status
        || prior.journal.retention_until_daa != a.journal.retention_until_daa
        || evidence.close != closed
        || evidence.payment.as_ref() != Some(frame)
        || !unused_return_matches_v2(
            quote.status,
            a.assignment.bundle.terms.result_before_daa,
            &closed,
            group.first().ok_or_else(missing)?,
        )
    {
        return Err(missing());
    }
    frame.append_to(Some(&prior.journal), quote.before_daa).map_err(|_| missing())?;
    split(&quote, prior.funding.original_outpoint, prior.funding.authorization.payer, at, group)?;
    Box::pin(close::reopen_control(client, params, publication, &closed, &prior)).await?;
    Ok(evidence)
}

#[test]
fn joined_unused_close_requires_each_nonempty_source_once_in_payer_order() {
    use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
    let mark = |n: u8| AcceptedOrigin {
        carrier_block: NativeHash64([n; 64]),
        accepting_block: NativeHash64([n + 10; 64]),
        carrier_transaction: NativeHash64([n + 20; 64]),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: u64::from(n),
        accepted_blue_score: u64::from(n),
    };
    let original = NativeOutpoint { transaction: mark(1).carrier_transaction, index: 0 };
    let payer = principal(&[7; PUBKEY_BYTES]);
    let event = mark(4);
    let quote = UnusedAssignmentRefundQuoteV2 {
        assignment: AssignmentId(Digest([8; 64])),
        status: AssignmentStatusV2::Cancelled,
        debit: native_assignment_outpoint_v2(original),
        recipient: Hash64::from_u64_word(9),
        worker: 7,
        surplus: 7,
        returned: 14,
        continued: 11,
        before_daa: 6,
        receipt: AcceptedMaterial { origin: mark(3), digest: Digest([10; 64]) },
    };
    let row = |source, ordinal| {
        let due = PalwSettlementObligationV1::assignment_return_v2(quote.assignment, original, source, payer, 0);
        AssignmentSettlementRow {
            assignment: quote.assignment,
            funding: AssignmentSettlementFundingV2::Poster,
            leg: AssignmentSettlementLegV2::Refund,
            party: payer,
            ordinal,
            debit: original,
            recipient: Digest(quote.recipient.as_bytes()),
            amount: 7,
            receipt: quote.receipt,
            origin: event,
            once: AcceptedMaterial { origin: event, digest: Digest(due.id_v1()) },
        }
    };
    let check = |q, rows: &[AssignmentSettlementRow]| split(&q, original, payer, event, rows);
    let (reward, extra) = (row(0, 0), row(3, 1));
    check(quote, &[reward, extra]).unwrap();
    check(UnusedAssignmentRefundQuoteV2 { surplus: 0, returned: 7, ..quote }, &[reward]).unwrap();
    check(UnusedAssignmentRefundQuoteV2 { worker: 0, returned: 7, ..quote }, &[row(3, 0)]).unwrap();
    assert!(check(quote, &[row(3, 0), row(0, 1)]).is_err());
    assert!(check(quote, &[reward, row(0, 1)]).is_err());
    assert!(check(quote, &[AssignmentSettlementRow { amount: 14, ..reward }]).is_err());
    assert!(check(quote, &[reward, AssignmentSettlementRow { receipt: reward.once, ..extra }]).is_err());
    assert!(check(quote, &[reward, AssignmentSettlementRow { recipient: Digest([4; 64]), ..extra }]).is_err());
}
