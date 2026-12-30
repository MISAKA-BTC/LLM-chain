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
    Original { earliest: u64, latest: u64, available: u64, spent_at: Option<u64> },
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
        if escrow_overlaps(state, |p| seen.contains_key(p)) {
            return Err(invalid("Assignment funding overlaps an escrow"));
        }
        let route = state.kernel_route_state_v1().ok_or_else(|| invalid("missing Assignment route"))?;
        // At this selected cut original inputs already have individual
        // budgets. Account for the remaining native debits (spent
        // continuations) without retaining a second outpoint index.
        // The journal walk still binds every leg to its particular owner.
        let mut continuations = 0u128;
        let mut last_debit = None;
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
            last_debit = last_debit.max(Some(marker.settled_daa));
            // Several legs can legitimately spend the same input together.
            match seen.get_mut(&outpoint) {
                Some(Cursor::Live) => return Err(invalid("live Assignment cursor was already debited")),
                Some(Cursor::Original { earliest, latest, available, spent_at }) => {
                    if marker.settled_daa < *earliest || marker.settled_daa > *latest {
                        return Err(invalid("original Assignment debit outside the funding history"));
                    }
                    // Later payments can use a continuation. The first input
                    // cannot account for more than the cumulative reduction.
                    *available = available.checked_sub(amount).ok_or_else(|| invalid("Assignment original overdrawn"))?;
                    if let Some(first) = spent_at {
                        if *first != marker.settled_daa {
                            return Err(invalid("one Assignment input debited at different scores"));
                        }
                        continue;
                    }
                    *spent_at = Some(marker.settled_daa);
                }
                None => {
                    if state.bond(&PalwBondKeyV2(outpoint)).is_some() {
                        return Err(invalid("spent Assignment continuation overlaps a bond"));
                    }
                    continuations =
                        continuations.checked_add(u128::from(amount)).ok_or_else(|| invalid("Assignment debit overflow"))?;
                }
            }
            if previous != Some(outpoint) && selected(&outpoint)?.is_some() {
                return Err(invalid("spent Assignment input still present at selected point"));
            }
            previous = Some(outpoint);
        }
        let mut last_payment = None;
        for cursor in seen.values() {
            let Cursor::Original { latest, available, spent_at, .. } = cursor else { continue };
            let first = spent_at.ok_or_else(|| invalid("spent Assignment original lacks its native debit"))?;
            if *available == 0 && first != *latest {
                return Err(invalid("single Assignment debit differs from its last payment"));
            }
            last_payment = last_payment.max(Some(*latest));
            continuations =
                continuations.checked_sub(u128::from(*available)).ok_or_else(|| invalid("missing Assignment continuation debit"))?;
        }
        if continuations != 0 || last_payment != last_debit {
            return Err(invalid("Assignment native debits differ from selected funding history"));
        }
        Ok(())
    }
}

pub(super) struct FundingCursor<'a> {
    pub(super) original: TransactionOutpoint,
    pub(super) current: Option<TransactionOutpoint>,
    opened_daa: u64,
    at: misaka_palw_positive_contract::rows::AcceptedOrigin,
    initial: u64,
    amount: u64,
    payer: &'a [u8; PUBKEY_BYTES],
    refund: Option<Digest>,
}

// Reuse the accepted row on both paths. The in-block preview does not
// yet have a committed tip or a populated UTXO for every continuation.
pub(super) fn funding_cursor(row: &NativeRowBody) -> Result<Option<FundingCursor<'_>>, AssignmentFundsErrorV2> {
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
        _ => return Ok(None),
    };
    let amount = remaining?;
    let at = last.map_or(opened, |payment| payment.origin);
    if initial == 0
        || amount > initial
        || (amount != 0) != current.is_some()
        || opened.carrier_transaction != original.transaction
        || current.is_some_and(|p| p.transaction != at.carrier_transaction)
        || match last {
            None => amount != initial || current != Some(original),
            Some(_) => amount == initial || at.carrier_transaction == original.transaction || !relay_origin_precedes_v2(opened, at),
        }
    {
        return Err(AssignmentFundsErrorV2::CurrentUtxo);
    }
    Ok(Some(FundingCursor {
        original: native_assignment_outpoint_v2(original),
        current: current.map(native_assignment_outpoint_v2),
        opened_daa: opened.accepted_daa,
        at,
        initial,
        amount,
        payer,
        refund,
    }))
}

fn check_row(
    row: &NativeRowBody,
    seen: &mut HashMap<TransactionOutpoint, Cursor>,
    state: &PalwChainStateV2,
    selected: &mut impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<()> {
    let Some(FundingCursor { original, current, opened_daa, at, initial, amount, payer, refund }) =
        funding_cursor(row).map_err(|_| invalid("Assignment movement differs from its payment origin or balance"))?
    else {
        return Ok(());
    };
    let owner = kaspa_hashes::blake2b_512_address_payload(payer).as_bytes();
    if refund.is_some_and(|p| p.0 != owner)
        || state.last_point().is_none_or(|tip| {
            at.accepted_daa > tip.daa_score
                || at.accepted_blue_score > tip.blue_score
                || (at.accepted_blue_score == tip.blue_score
                    && (at.accepting_block.0 != tip.block.as_bytes() || at.accepted_daa != tip.daa_score))
        })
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
    if current != Some(original) {
        claim(
            original,
            Cursor::Original { earliest: opened_daa, latest: at.accepted_daa, available: initial - amount, spent_at: None },
        )?;
    }
    if let Some(point) = current {
        claim(point, Cursor::Live)?;
        let coin = selected(&point)?.ok_or_else(|| invalid("selected Assignment lock missing from UTXOs"))?;
        if !conditional::locked_coin(&coin, point, at, amount, &owner) {
            return Err(invalid("Assignment lock differs from its selected UTXO"));
        }
    }
    Ok(())
}
