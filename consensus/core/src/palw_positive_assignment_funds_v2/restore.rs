//! Reconcile A, C and every personal J against the UTXO view at the same
//! selected point. Journal, relay and once-marker validation still owns the
//! payment history. In particular, an absent coin never closes an account.
use super::*;
use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementDebitV1, PalwSettlementOnceRowV1};
use crate::palw_state_v2::{PalwBondKeyV2, PalwChainStateV2};
use std::io;

// Scratch records only for retained original/current cursors. Older
// intermediate inputs are checked while streaming the existing once rows.
enum Cursor {
    Live,
    NeedsDebit,
    Spent,
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

impl SelectedFundingV2 {
    pub fn check_restored_utxos_v2(
        state: &PalwChainStateV2,
        mut selected: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        let mut seen = HashMap::new();
        for row in Self::rows(state, Through::All) {
            let row = row.map_err(|_| invalid("invalid selected Assignment account or role"))?;
            check_row(&row, &mut seen, state, &mut selected)?;
        }
        if seen.is_empty() {
            return Ok(());
        }
        if state.funded_escrows_v1().values().any(|e| e.settled_by.is_none() && seen.contains_key(&e.funding_outpoint)) {
            return Err(invalid("Assignment funding overlaps an escrow"));
        }
        let route = state.kernel_route_state_v1().ok_or_else(|| invalid("missing Assignment route"))?;
        let mut previous = None;
        for ((_, key), bytes) in route
            .aux
            .range((PALW_SETTLEMENT_ONCE_TABLE_V1, Vec::new())..)
            .take_while(|((table, _), _)| *table == PALW_SETTLEMENT_ONCE_TABLE_V1)
        {
            let marker: PalwSettlementOnceRowV1 = borsh::from_slice(bytes).map_err(|_| invalid("invalid settlement marker"))?;
            let PalwSettlementDebitV1::NativeUtxo { outpoint, amount } = marker.debit else { continue };
            marker.validate_v1(key).map_err(invalid)?;
            if amount == 0 || marker.amount != amount || state.last_point().is_none_or(|tip| marker.settled_daa > tip.daa_score) {
                return Err(invalid("invalid native Assignment debit"));
            }
            // Several legs can legitimately spend the same input together.
            match seen.get_mut(&outpoint) {
                Some(Cursor::Live) => return Err(invalid("live Assignment cursor was already debited")),
                Some(Cursor::Spent) => continue,
                Some(slot) => *slot = Cursor::Spent,
                None => {}
            }
            if previous != Some(outpoint) && selected(&outpoint)?.is_some() {
                return Err(invalid("spent Assignment input still present at selected point"));
            }
            previous = Some(outpoint);
        }
        if seen.values().any(|s| matches!(s, Cursor::NeedsDebit)) {
            return Err(invalid("spent Assignment original lacks its native debit"));
        }
        Ok(())
    }
}

fn check_row(
    row: &NativeRowBody,
    seen: &mut HashMap<TransactionOutpoint, Cursor>,
    state: &PalwChainStateV2,
    selected: &mut impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<()> {
    let (original, current, opened, last, initial, remaining, payer, refund) = match row {
        NativeRowBody::AssignmentFunding(a) => (
            a.original_outpoint,
            a.current_outpoint,
            a.funding_origin,
            a.last_settlement,
            a.initial_locked,
            a.remaining(),
            &a.payer_key,
            Some(a.authorization.refund_payload),
        ),
        NativeRowBody::Funding(c) => (
            c.original_outpoint,
            c.current_outpoint,
            c.funding_origin,
            c.last_settlement,
            c.initial_locked,
            case_cursor_value_v2(c),
            &c.payer_key,
            Some(c.consent.refund_payload),
        ),
        NativeRowBody::AssignmentProverFunding(j) => (
            j.original_outpoint,
            j.current_outpoint,
            j.funding_origin,
            j.last_settlement,
            j.initial_locked,
            j.remaining(),
            &j.payer_key,
            None,
        ),
        _ => return Ok(()),
    };
    let amount = remaining.map_err(|_| invalid("Assignment funding balance overflow"))?;
    let owner = kaspa_hashes::blake2b_512_address_payload(payer).as_bytes();
    let at = last.map_or(opened, |payment| payment.origin);
    if refund.is_some_and(|p| p.0 != owner)
        || initial == 0
        || amount > initial
        || (amount != 0) != current.is_some()
        || opened.carrier_transaction != original.transaction
        || state.last_point().is_none_or(|tip| {
            at.accepted_daa > tip.daa_score
                || at.accepted_blue_score > tip.blue_score
                || (at.accepted_blue_score == tip.blue_score
                    && (at.accepting_block.0 != tip.block.as_bytes() || at.accepted_daa != tip.daa_score))
        })
        || current.is_some_and(|p| p.transaction != at.carrier_transaction)
    {
        return Err(invalid("Assignment funding differs from its accepted payer, position or balance"));
    }
    // One retained original and at most one live continuation per source.
    // They must not alias any other purpose, even when both pay the same key.
    let mut claim = |point, status| -> io::Result<()> {
        seen.try_reserve(1).map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "Assignment funding restore capacity"))?;
        if seen.insert(point, status).is_some() || state.bond(&PalwBondKeyV2(point)).is_some() {
            return Err(invalid("Assignment funding outpoint has another owner"));
        }
        Ok(())
    };
    let first = native_assignment_outpoint_v2(original);
    match last {
        None if amount == initial && current == Some(original) => claim(first, Cursor::Live)?,
        Some(payment)
            if amount < initial
                && payment.origin.carrier_transaction != original.transaction
                && relay_origin_precedes_v2(opened, payment.origin) =>
        {
            claim(first, Cursor::NeedsDebit)?
        }
        _ => return Err(invalid("Assignment movement lacks the matching payment origin")),
    }
    if let Some(cursor) = current {
        let point = native_assignment_outpoint_v2(cursor);
        if point != first {
            claim(point, Cursor::Live)?;
        }
        let coin = selected(&point)?.ok_or_else(|| invalid("selected Assignment lock missing from UTXOs"))?;
        if coin.block_daa_score != at.accepted_daa || !conditional::locked_coin(&coin, amount, &owner) {
            return Err(invalid("Assignment lock differs from its selected UTXO"));
        }
    }
    Ok(())
}
