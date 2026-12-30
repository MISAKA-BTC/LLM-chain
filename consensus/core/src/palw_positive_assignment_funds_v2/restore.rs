//! Reconcile A, C and every personal J against the UTXO view at the same
//! selected point. Journal, relay and once-marker validation still owns the
//! payment history. In particular, an absent coin never closes an account.
use super::*;
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementDebitV1, PalwSettlementOnceRowV1};
use crate::palw_state_v2::{PalwBondKeyV2, PalwChainStateV2};
use std::io;

// Admit the cold scratch maps only when they grow. No deletions occur
// during the walk. Keep the previous allocation charged while rehashing.
// Allow for spare buckets, controls and group alignment. This is a local
// memory estimate, independent of the contract tariff and consensus limits.
fn reserve_slots<V>(
    map: &mut HashMap<TransactionOutpoint, V>,
    additional: usize,
    owner: &mut Option<NativeDemandLeaseV1>,
) -> io::Result<()> {
    if map.capacity() - map.len() >= additional {
        return Ok(());
    }
    let retry = || io::Error::new(io::ErrorKind::WouldBlock, "Assignment restore scratch capacity");
    let count = map.len().checked_add(additional).ok_or_else(retry)?;
    let slots = count.max(2).checked_mul(2).and_then(usize::checked_next_power_of_two).ok_or_else(retry)?;
    let stride = std::mem::size_of::<(TransactionOutpoint, V)>().checked_add(1).ok_or_else(retry)?;
    let bytes = slots.checked_mul(stride).and_then(|n| n.checked_add(64)).ok_or_else(retry)?;
    let next = reserve_native_pending_requests_v1(u64::try_from(bytes).map_err(|_| retry())?)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
    map.try_reserve(additional).map_err(|_| retry())?;
    if let Some(lease) = &next {
        lease.materialized_v1();
    }
    *owner = next;
    Ok(())
}

enum Cursor {
    Live { original: TransactionOutpoint, amount: u64 },
    Original { earliest: u64, latest: u64, initial: u64, available: u64, spent_at: Option<u64>, last_known: u64 },
}

// Only retained, bound R2 rows add scratch here. Pending alternatives
// describe no payment. Each edge fixes the coin consumed by one event
// and the signed amount left at its successor. Either adjacent package
// may already have been collected under the original retention policy.
struct Rotation {
    original: TransactionOutpoint,
    incoming: Option<(u64, u64)>, // creation DAA and amount
    outgoing: Option<(u64, u64)>, // spend DAA and continuation amount
    debit: Option<(u64, u64)>,    // all once lines at this input
}

type Rotations = HashMap<TransactionOutpoint, Rotation>;

impl Rotation {
    fn record(
        all: &mut Rotations,
        owner: &mut Option<NativeDemandLeaseV1>,
        state: &PalwChainStateV2,
        custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
    ) -> io::Result<()> {
        use misaka_palw_positive_contract::native::NativeRowKey;
        let Some(binding) = custody.binding else { return Ok(()) };
        let Some(previous) = binding.predecessor else { return Ok(()) };
        let funding = custody.funding_outpoint;
        let key = NativeRowKey::FundingRelayAuthorization { funding, purpose: custody.purpose };
        let auth = crate::palw_positive_rows_v2::PositiveRowsV2::new(state)
            .read(key)
            .map_err(|_| invalid("invalid restored R2 authorization"))?;
        let Some(NativeRowBody::FundingRelayAuthorization(auth)) = auth.map(|row| row.body) else {
            return Err(invalid("missing restored R2 authorization"));
        };
        custody.check_pair(&auth).map_err(|_| invalid("mismatched restored R2 pair"))?;
        let original = native_assignment_outpoint_v2(binding.original_funding);
        let edge = (binding.origin.accepted_daa, auth.terms.expected_amount);
        if previous == funding || binding.original_funding == funding || edge.1 == 0 {
            return Err(invalid("invalid restored R2 cursor"));
        }
        let endpoints = [(native_assignment_outpoint_v2(previous), false), (native_assignment_outpoint_v2(funding), true)];
        let added = endpoints.iter().filter(|(point, _)| !all.contains_key(point)).count();
        reserve_slots(all, added, owner)?;
        for (point, incoming) in endpoints {
            let slot = all.entry(point).or_insert(Self { original, incoming: None, outgoing: None, debit: None });
            let side = if incoming { &mut slot.incoming } else { &mut slot.outgoing };
            if slot.original != original || side.replace(edge).is_some() {
                return Err(invalid("restored R2 has competing sources or successors"));
            }
        }
        Ok(())
    }

    fn charge(&mut self, at: u64, amount: u64) -> io::Result<()> {
        let (daa, total) = self.debit.get_or_insert((at, 0));
        if *daa != at {
            return Err(invalid("one R2 input debited at different scores"));
        }
        *total = total.checked_add(amount).ok_or_else(|| invalid("restored R2 debit overflow"))?;
        Ok(())
    }

    fn reconcile(self, point: TransactionOutpoint, seen: &mut HashMap<TransactionOutpoint, Cursor>) -> io::Result<()> {
        let bad = || invalid("restored R2 debit differs from its original source");
        let live = match seen.get(&point) {
            Some(Cursor::Live { original, amount }) if *original == self.original => Some(*amount),
            Some(Cursor::Original { .. }) if point == self.original => None,
            None => None,
            _ => return Err(bad()),
        };
        let Some(Cursor::Original { earliest, latest, initial, available, last_known, .. }) = seen.get_mut(&self.original) else {
            return Err(bad());
        };
        if let Some(amount) = live {
            return if self.incoming == Some((*latest, amount)) && self.debit.is_none() && self.outgoing.is_none() {
                Ok(())
            } else {
                Err(bad())
            };
        }
        let (daa, paid) = self.debit.ok_or_else(bad)?;
        if daa < *earliest || daa > *latest {
            return Err(bad());
        }
        let input = if point == self.original {
            // The marker walk has already charged the original.
            Some((*earliest, *initial))
        } else {
            *available = available.checked_sub(paid).ok_or_else(bad)?;
            *last_known = (*last_known).max(daa);
            self.incoming
        };
        if self.outgoing.is_some_and(|(at, _)| at != daa) {
            return Err(bad());
        }
        if let Some((created, locked)) = input {
            let left = locked.checked_sub(paid).ok_or_else(bad)?;
            if created > daa || self.outgoing.is_some_and(|(_, remaining)| remaining != left) || (left == 0 && daa != *latest) {
                return Err(bad());
            }
        }
        Ok(())
    }
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

impl SelectedFundingV2 {
    pub fn check_restored_utxos_v2(
        state: &PalwChainStateV2,
        selected: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        Self::check_restored_custody_v2(state, selected, |_| Ok(()))
    }

    /// Cold native owners must reopen retained originals even for a spent A,
    /// an unbound R or an expired contract still present on the selected branch.
    /// Visit once per owner in the existing bounded auxiliary-table walk.
    pub fn check_restored_custody_v2(
        state: &PalwChainStateV2,
        mut selected: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
        mut material: impl FnMut(&NativeRowBody) -> io::Result<()>,
    ) -> io::Result<()> {
        let (mut funding_owner, mut rotation_owner) = (None, None);
        let mut seen = HashMap::new();
        let mut rotations = Rotations::new();
        for row in Self::rows(state, Through::All) {
            let row = row.map_err(|_| invalid("invalid selected Assignment account or role"))?;
            if matches!(&row, NativeRowBody::Assignment(_) | NativeRowBody::FundingRelayCustody(_)) {
                material(&row)?;
            }
            if let NativeRowBody::FundingRelayCustody(custody) = &row {
                Rotation::record(&mut rotations, &mut rotation_owner, state, custody)?;
            }
            check_row(&row, &mut seen, &mut funding_owner, state, &mut selected)?;
        }
        if seen.is_empty() && rotations.is_empty() {
            return Ok(());
        }
        let route = state.kernel_route_state_v1().ok_or_else(|| invalid("missing Assignment route"))?;
        if escrow_overlaps(state, |p| seen.contains_key(p) || rotations.contains_key(p)) {
            return Err(invalid("Assignment funding overlaps an escrow"));
        }
        // Only debits outside retained R2 edges use the legacy aggregate
        // cross-check. Their exact ownership still requires journal replay.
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
            let rotation = rotations.get_mut(&outpoint);
            let retained = rotation.is_some();
            if let Some(edge) = rotation {
                edge.charge(marker.settled_daa, amount)?;
            }
            match seen.get_mut(&outpoint) {
                Some(Cursor::Live { .. }) => return Err(invalid("live Assignment cursor was already debited")),
                Some(Cursor::Original { earliest, latest, available, spent_at, last_known, .. }) => {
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
                    *last_known = marker.settled_daa;
                }
                None => {
                    if state.bond(&PalwBondKeyV2(outpoint)).is_some() {
                        return Err(invalid("spent Assignment continuation overlaps a bond"));
                    }
                    if !retained {
                        continuations =
                            continuations.checked_add(u128::from(amount)).ok_or_else(|| invalid("Assignment debit overflow"))?;
                    }
                }
            }
            if previous != Some(outpoint) && selected(&outpoint)?.is_some() {
                return Err(invalid("spent Assignment input still present at selected point"));
            }
            previous = Some(outpoint);
        }
        for (point, rotation) in rotations {
            rotation.reconcile(point, &mut seen)?;
        }
        let mut last_payment = None;
        for cursor in seen.values() {
            let Cursor::Original { latest, available, spent_at, last_known, .. } = cursor else { continue };
            spent_at.ok_or_else(|| invalid("spent Assignment original lacks its native debit"))?;
            if *available == 0 && last_known != latest {
                return Err(invalid("Assignment debits differ from its last payment"));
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
    let at = position(original, current, opened, last, initial, amount)?;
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

fn position(
    original: NativeOutpoint,
    current: Option<NativeOutpoint>,
    opened: misaka_palw_positive_contract::rows::AcceptedOrigin,
    last: Option<AcceptedMaterial>,
    initial: u64,
    amount: u64,
) -> Result<misaka_palw_positive_contract::rows::AcceptedOrigin, AssignmentFundsErrorV2> {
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
    Ok(at)
}

// Only service payments precede the Full slot on an assigned Case.
// This shape check is independent of the actual coin and receipt walk.
pub(crate) fn case_service_position_v2(
    f: &misaka_palw_positive_contract::rows::FundingRow,
) -> Result<misaka_palw_positive_contract::rows::AcceptedOrigin, AssignmentFundsErrorV2> {
    if f.fee.refunded != 0
        || f.fee.burned != 0
        || f.capital.remaining != f.capital.initial
        || f.surplus.remaining != f.surplus.initial
        || f.last_settlement.is_some() != (f.fee.paid != 0)
        || f.last_settlement.is_some_and(|last| {
            last.origin.event_ordinal != 0
                || last.digest.0 != last.origin.carrier_transaction.0
                || f.current_outpoint.is_some_and(|p| p.index == 0)
        })
    {
        return Err(AssignmentFundsErrorV2::CurrentUtxo);
    }
    position(f.original_outpoint, f.current_outpoint, f.funding_origin, f.last_settlement, f.initial_locked, case_cursor_value_v2(f)?)
}

fn check_row(
    row: &NativeRowBody,
    seen: &mut HashMap<TransactionOutpoint, Cursor>,
    funding_owner: &mut Option<NativeDemandLeaseV1>,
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
        reserve_slots(seen, 1, funding_owner)?;
        if seen.insert(point, status).is_some() || state.bond(&PalwBondKeyV2(point)).is_some() {
            return Err(invalid("Assignment funding outpoint has another owner"));
        }
        Ok(())
    };
    if current != Some(original) {
        claim(
            original,
            Cursor::Original {
                earliest: opened_daa,
                latest: at.accepted_daa,
                initial,
                available: initial - amount,
                spent_at: None,
                last_known: 0,
            },
        )?;
    }
    if let Some(point) = current {
        claim(point, Cursor::Live { original, amount })?;
        let coin = selected(&point)?.ok_or_else(|| invalid("selected Assignment lock missing from UTXOs"))?;
        if !conditional::locked_coin(&coin, point, at, amount, &owner) {
            return Err(invalid("Assignment lock differs from its selected UTXO"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_scratch_failure_keeps_the_existing_owner_and_allows_retry() {
        let mut owner = None;
        let mut slots = Rotations::new();
        reserve_slots(&mut slots, 2, &mut owner).unwrap();
        let prior = owner.as_ref().unwrap().memory_v1();
        let capacity = slots.capacity();
        let error = reserve_slots(&mut slots, usize::MAX, &mut owner).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(slots.capacity(), capacity);
        assert_eq!(owner.as_ref().unwrap().memory_v1(), prior);
        reserve_slots(&mut slots, capacity + 1, &mut owner).unwrap();
        assert!(slots.capacity() > capacity);
        assert!(owner.unwrap().memory_v1() > prior);
    }

    #[test]
    fn retained_rotations_cannot_offset_another_sources_missing_debit() {
        let original = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        let cursor =
            |available| Cursor::Original { earliest: 10, latest: 30, initial: 20, available, spent_at: Some(15), last_known: 15 };
        let mut owners = HashMap::from([(original(1), cursor(18)), (original(2), cursor(17))]);
        let spend = |source, left, amount: u64| {
            let mut slot = Rotation { original: original(source), incoming: Some((15, left)), outgoing: None, debit: None };
            slot.charge(30, 2).unwrap();
            slot.charge(30, amount - 2).unwrap();
            slot
        };
        // Both cuts total 35 and both payment scores are unchanged.
        // Even without the previous package, only 17 belongs to source 2.
        let mut mixed = spend(2, 18, 18);
        mixed.incoming = None;
        mixed.outgoing = Some((30, 1));
        assert!(mixed.reconcile(original(4), &mut owners).is_err());
        assert!(spend(2, 17, 17).reconcile(original(1), &mut owners).is_err());
        spend(1, 18, 18).reconcile(original(3), &mut owners).unwrap();
        spend(2, 17, 17).reconcile(original(4), &mut owners).unwrap();
        assert!(owners.values().all(|v| matches!(v, Cursor::Original { available: 0, last_known: 30, .. })));
    }
}
