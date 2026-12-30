//! Structural replay for the assigned v2 r1 Case escrow. The only writer
//! after BindResult in this profile is apply_case_source_settlement_v2.
//! Unassigned Cases do not enter this reader. A new payment class needs
//! its own matching reader before it can share this account.
use super::super::payments::Account;
use super::*;
use crate::palw_positive_assignment_funds_v2::case_cursor_value_v2;

#[derive(Clone, Copy)]
pub(super) struct Debit {
    pub event: AcceptedOrigin,
    pub response: Digest,
    pub input: TransactionOutpoint,
    pub amount: u64,
}

// A ServiceReceipt cannot be an Assignment. Its reserved nonce-index
// node is unused throughout restore. The vector borrows only this term,
// never the active decoder workspace or the typed row itself.
const _: () = assert!(
    std::mem::size_of::<Debit>() <= crate::palw_native_resource_v1::positive_rows::POSITIVE_ROW_ASSIGNMENT_NONCE_INDEX_BYTES_V1
);

use crate::palw_positive_rows_v2::restore::funding_relay::retained_rotation;
use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2;

pub(super) fn check(
    reader: &mut Reader<'_>,
    assignment: AssignmentId,
    f: &FundingRow,
    debits: &mut [Debit],
) -> Result<(), PositiveRowErrorV2> {
    if (f.consent.version, f.consent.revision) != (2, 1)
        || f.fee.refunded != 0
        || f.fee.burned != 0
        || f.capital.remaining != f.capital.initial
        || f.surplus.remaining != f.surplus.initial
    {
        return inconsistent();
    }
    // The once key is shared across all receipts for this Assignment and
    // provider. The same response may never stand for two different units.
    debits.sort_unstable_by_key(|d| d.response.0);
    if debits.windows(2).any(|w| w[0].response == w[1].response) {
        return inconsistent();
    }
    // A transaction may back several units, never two accepted events.
    debits.sort_unstable_by_key(|d| d.event.carrier_transaction.0);
    if debits.windows(2).any(|w| w[0].event.carrier_transaction == w[1].event.carrier_transaction && w[0].event != w[1].event) {
        return inconsistent();
    }
    // This is only a candidate order. Check clock consistency and actual
    // precedence at every boundary, including ties on sibling blocks.
    debits.sort_unstable_by_key(|d| (d.event.accepted_blue_score, d.event.accepted_tx_ordinal, d.event.event_ordinal));
    let account = Account {
        funded: f.funding_origin,
        original: f.original_outpoint,
        initial: f.initial_locked,
        current: f.current_outpoint,
        remaining: case_cursor_value_v2(f)?,
        last: f.last_settlement.map(|m| m.origin),
    };
    let totals = account.replay(
        debits,
        |d| d.event,
        |d| {
            let input = NativeOutpoint { transaction: NativeHash64(d.input.transaction_id.as_bytes()), index: d.input.index };
            (input, AssignmentSettlementLegV2::ServiceFee, d.amount)
        },
        |output, previous, event, remaining| {
            retained_rotation(
                reader,
                assignment,
                output,
                previous,
                event,
                remaining,
                (RelayFundingPurposeV2::CaseC, f.original_outpoint),
            )
        },
    )?;
    if totals.service > f.fee.initial || totals.service != f.fee.paid || f.last_settlement.is_some_and(|m| !literal(m)) {
        return inconsistent();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2 as point;
    use crate::palw_positive_rows_v2::restore::funding_relay::bound_at;
    use crate::palw_positive_rows_v2::tests::{d, origin, signed_bundle};
    use misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayBindingV2;

    #[test]
    fn retained_case_rotation_matches_its_local_predecessor_and_then_remaining_value() {
        let prior = NativeOutpoint { transaction: NativeHash64([14; 64]), index: 3 };
        let event = AcceptedOrigin { carrier_transaction: NativeHash64([18; 64]), ..origin() };
        let binding = FundingRelayBindingV2 {
            origin: event,
            original_funding: NativeOutpoint { transaction: NativeHash64([8; 64]), index: 0 },
            predecessor: Some(prior),
            original_contract: d(2),
            reservation: AcceptedMaterial { origin: event, digest: d(9) },
        };
        assert!(bound_at(binding, prior, event, 21, 21));
        assert!(!bound_at(binding, prior, event, 20, 21));
        assert!(!bound_at(binding, prior, event, 0, 0));
        assert!(!bound_at(binding, binding.original_funding, event, 21, 21));
        let sibling = AcceptedOrigin { accepting_block: NativeHash64([44; 64]), ..event };
        assert!(!bound_at(binding, prior, sibling, 21, 21));
    }

    #[test]
    fn case_replay_shares_a_single_spend_across_units_and_requires_the_literal_tip() {
        let (_, _, _, mut f, ..) = signed_bundle();
        let aux = PositiveAuxRowsV2::new();
        let run = |account: &FundingRow, rows: &mut [Debit]| {
            check(&mut Reader { aux: &aux, report: PositiveRestoreReportV2::default() }, AssignmentId(d(42)), account, rows)
        };
        f.last_settlement = None;
        run(&f, &mut []).unwrap();
        let event =
            AcceptedOrigin { carrier_transaction: NativeHash64([10; 64]), accepted_tx_ordinal: 10, event_ordinal: 0, ..origin() };
        let first = Debit { event, response: d(31), input: point(f.original_outpoint), amount: 2 };
        let mut rows = [first, Debit { response: d(32), amount: 3, ..first }];
        f.last_settlement = Some(AcceptedMaterial { origin: event, digest: Digest(event.carrier_transaction.0) });
        f.fee.paid = 5;
        f.fee.remaining -= 5;
        f.current_outpoint = Some(NativeOutpoint { transaction: event.carrier_transaction, index: 2 });
        run(&f, &mut rows).unwrap();
        assert!(run(&f, &mut []).is_err());
        f.current_outpoint.as_mut().unwrap().index = 1;
        assert!(run(&f, &mut rows).is_err());
        f.current_outpoint.as_mut().unwrap().index = 2;
        f.last_settlement.as_mut().unwrap().digest = d(99);
        assert!(run(&f, &mut rows).is_err());
    }

    #[test]
    fn source_chain_distinguishes_same_clock_spends_and_rejects_duplicate_once_identity() {
        let (_, _, _, mut f, ..) = signed_bundle();
        let assignment = AssignmentId(d(42));
        let first =
            AcceptedOrigin { carrier_transaction: NativeHash64([10; 64]), accepted_tx_ordinal: 10, event_ordinal: 0, ..origin() };
        let last = AcceptedOrigin { carrier_transaction: NativeHash64([11; 64]), accepted_tx_ordinal: 11, ..first };
        let mut rows = [
            Debit {
                event: last,
                response: d(32),
                input: point(NativeOutpoint { transaction: first.carrier_transaction, index: 1 }),
                amount: 2,
            },
            Debit { event: first, response: d(31), input: point(f.original_outpoint), amount: 3 },
        ];
        f.last_settlement = Some(AcceptedMaterial { origin: last, digest: Digest(last.carrier_transaction.0) });
        f.current_outpoint = Some(NativeOutpoint { transaction: last.carrier_transaction, index: 1 });
        f.fee.paid = 5;
        f.fee.remaining -= 5;
        let aux = PositiveAuxRowsV2::new();
        let run =
            |rows: &mut [Debit]| check(&mut Reader { aux: &aux, report: PositiveRestoreReportV2::default() }, assignment, &f, rows);
        run(&mut rows).unwrap();
        assert_eq!(rows[0].event, first);
        let mut repeated = rows;
        repeated[1].response = repeated[0].response;
        assert!(run(&mut repeated).is_err());
        let mut sibling = rows;
        sibling[0].event.accepting_block = NativeHash64([77; 64]);
        assert!(run(&mut sibling).is_err());
        let mut reused = rows;
        reused[0].event.carrier_transaction = last.carrier_transaction;
        assert!(run(&mut reused).is_err());
        let mut shifted = rows;
        shifted[0].amount = u64::MAX;
        assert!(run(&mut shifted).is_err());
    }
}
