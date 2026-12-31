//! Bind GC2 dealer reservations to their actual held BMR1 lots, and verify
//! the common Court's completed debit and distribution accounting. This
//! module does not derive guilt or a Court terminal from elapsed time.

use super::{
    PalwBondKeyV2, PalwChainStateV2, PalwStateV2Error, Qf1RecoveryReceipt, TransitionBuilder, bmr1,
    gc2_dealer_funding::{FUNDING_KEY, FundingRecord},
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    palw_bmr1::{Lot, Purpose},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeSet, io};

pub(super) const ORIGINAL_LOTS: &[u8] = b"gc2/dealer-original-liability-lots/v1/";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
struct SeatLot {
    bond: PalwBondKeyV2,
    index: u64,
    owner: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub(super) struct OriginalLots {
    reservation: Hash64,
    seats: [SeatLot; 4],
    principal_per_seat: u64,
    until_daa: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SettledDealerSeat {
    pub bond: PalwBondKeyV2,
    pub owner: Hash64,
    pub lot: u64,
    pub collected: u64,
    pub remaining: u64,
}

/// Called only after the ordinary BMR1 writer has actually taken the four
/// holds. The source index is frozen once, together with the reservation.
pub(super) fn bind_original_dealer_lots(builder: &mut TransitionBuilder<'_>, funding: &FundingRecord) -> Result<(), PalwStateV2Error> {
    let err = PalwStateV2Error::DeltaMismatch("GC2 original dealer liability lot is missing or repeated");
    let reservation = funding.terms.reservation;
    let lot_key = key(ORIGINAL_LOTS, reservation);
    if builder.state.kernel_route.as_ref().is_none_or(|route| route.aux.contains_key(&(TABLE, lot_key.clone()))) {
        return Err(err);
    }
    let mut seats = Vec::with_capacity(funding.terms.bonds.len());
    for bond in funding.terms.bonds {
        let lot = builder.state.gc2_held_service_lot(reservation, bond).ok_or_else(|| err.clone())?;
        if lot.remaining != funding.principal_per_seat {
            return Err(err);
        }
        seats.push(SeatLot { bond: lot.funding, index: lot.index, owner: lot.owner });
    }
    let original = OriginalLots {
        reservation,
        seats: seats.try_into().map_err(|_| err.clone())?,
        principal_per_seat: funding.principal_per_seat,
        until_daa: funding.terms.until_daa,
    };
    builder.write_kernel_row_encoded_v1(TABLE, &lot_key, Some(&original))
}

impl PalwChainStateV2 {
    pub(super) fn gc2_original_dealer_bonds_held_by_court(&self, reservation: Hash64, until: u64) -> io::Result<bool> {
        let route = self.kernel_route.as_ref().ok_or_else(|| invalid("missing GC2 sponsor release court state"))?;
        let lots: OriginalLots =
            route.aux_row(TABLE, &key(ORIGINAL_LOTS, reservation)).ok_or_else(|| invalid("missing GC2 original dealer positions"))?;
        if lots.reservation != reservation || lots.until_daa != until || lots.principal_per_seat == 0 {
            return Err(invalid("GC2 sponsor release changes original dealer positions"));
        }
        Ok(lots.seats.iter().any(|s| self.court_service_holds_bond_v1(&s.bond)))
    }

    /// Check the ordinary receipt for each established offence against this
    /// dealer's original lot. The caller obtains the offence list from the
    /// accepted GC2 Court, including zero recoveries. This read never certifies
    /// that all complaints or supplier obligations have terminated.
    pub fn audit_gc2_dealer_recoveries(
        &self,
        reservation: Hash64,
        now_daa: u64,
        established_offences: &[Vec<Hash64>; 4],
    ) -> io::Result<[SettledDealerSeat; 4]> {
        let route = self.kernel_route.as_ref().ok_or_else(|| invalid("missing native GC2 dealer accounting state"))?;
        let original: OriginalLots =
            route.aux_row(TABLE, &key(ORIGINAL_LOTS, reservation)).ok_or_else(|| invalid("missing original GC2 dealer lots"))?;
        let funded: FundingRecord =
            route.aux_row(TABLE, &key(FUNDING_KEY, reservation)).ok_or_else(|| invalid("missing original GC2 funding receipt"))?;
        if original.reservation != reservation
            || funded.terms.reservation != reservation
            || funded.terms.until_daa != original.until_daa
            || funded.principal_per_seat != original.principal_per_seat
            || now_daa <= original.until_daa
        {
            return Err(invalid("GC2 dealer economic check precedes or differs from the original retention contract"));
        }
        let mut seen = BTreeSet::new();
        let mut seats = Vec::with_capacity(4);
        for ((seat, bond), offences) in original.seats.iter().zip(funded.terms.bonds).zip(established_offences) {
            let lot = self.gc2_held_service_lot(reservation, bond).ok_or_else(|| invalid("GC2 dealer liability lot is missing"))?;
            if seat.bond != bond || seat.index != lot.index || seat.owner != lot.owner {
                return Err(invalid("GC2 dealer liability lot changed after funding"));
            }
            let collected = offences.iter().try_fold(0u64, |total, offence| {
                if !seen.insert(*offence) {
                    return Err(invalid("duplicate GC2 offence or recovery across seats"));
                }
                let receipt = self.qf1_bmr1_recovery(*offence).ok_or_else(|| invalid("GC2 native recovery is not recorded"))?;
                let consumed =
                    self.consumed_offence(offence).ok_or_else(|| invalid("GC2 native recovery lacks its consumed offence"))?;
                if consumed.claim_id != reservation
                    || consumed.accused != bond.0
                    || consumed.collected != receipt.principal_debit
                    || receipt.filing_daa > original.until_daa
                    || !matches_recovery_lot(&receipt, reservation, lot, original.principal_per_seat)
                {
                    return Err(invalid("GC2 native recovery differs from the original lot, deadline or debit"));
                }
                let pending = self.reward_pending(offence).map_or(0, |reward| reward.amount);
                if self.reward_pending(offence).is_some_and(|reward| reward.evidence_id != receipt.evidence)
                    || !recovery_is_accounted(&receipt, pending, bmr1::qf1::service_split(route, reservation)?)
                {
                    return Err(invalid("GC2 native recovery and finder custody do not reconcile"));
                }
                total.checked_add(receipt.principal_debit).ok_or_else(|| invalid("GC2 dealer recovery sum overflows"))
            })?;
            if original.principal_per_seat.checked_sub(collected) != Some(lot.remaining) {
                return Err(invalid("GC2 dealer lot has an unaccounted debit or an omitted recovery"));
            }
            seats.push(SettledDealerSeat { bond, owner: seat.owner, lot: seat.index, collected, remaining: lot.remaining });
        }
        seats.try_into().map_err(|_| invalid("GC2 dealer roster differs from funded seats"))
    }
}

/// Returned principal remains in the original registered bond. The existing
/// BMR1 release removes only this reservation's four liability lots. A prior
/// debit needs its own adjudicated accounting, and cannot use this clean path.
pub(in crate::palw_state_v2) fn release_clean_gc2_dealer_principal(
    builder: &mut TransitionBuilder<'_>,
    reservation: Hash64,
    slot: Hash64,
    until: u64,
    now: u64,
) -> Result<bool, PalwStateV2Error> {
    let fail = || PalwStateV2Error::DeltaMismatch("GC2 clean principal release differs from the original four signed lots");
    let state = &builder.state;
    let route = state.kernel_route.as_ref().ok_or_else(fail)?;
    if route.aux.get(&(TABLE, key(super::gc2_dealer_fold::USED_RESERVATION_PREFIX, reservation))).map(Vec::as_slice)
        != Some(slot.as_byte_slice())
    {
        return Err(fail());
    }
    if now <= until
        || route.aux.contains_key(&(TABLE, key(super::gc2_dealer_reader::ACTIVE_SLOT_PREFIX, slot)))
        || state.tb1_stage_has_open_case(reservation)
        || state.court_service_holds_claim_v1(&reservation)
        || state.qf1_unresolved_post_final_duty(reservation)
    {
        return Ok(false);
    }
    let original: OriginalLots = route.aux_row(TABLE, &key(ORIGINAL_LOTS, reservation)).ok_or_else(fail)?;
    if original.reservation != reservation || original.until_daa != until || original.principal_per_seat == 0 {
        return Err(fail());
    }
    for seat in &original.seats {
        let lot = state.gc2_held_service_lot(reservation, seat.bond).ok_or_else(fail)?;
        if lot.index != seat.index || lot.owner != seat.owner || lot.remaining > original.principal_per_seat {
            return Err(fail());
        }
        if lot.remaining < original.principal_per_seat
            || lot.liability_until.is_some()
            || state.court_service_holds_bond_v1(&seat.bond)
        {
            return Ok(false);
        }
    }
    // The full original balance was independently verified for every exact
    // source before an empty adjudicated-debit set can enter this audit.
    let clean = std::array::from_fn(|_| Vec::new());
    let seats = state.audit_gc2_dealer_recoveries(reservation, now, &clean).map_err(|_| fail())?;
    for seat in seats {
        bmr1::common_tb1::release_service_seat(builder, reservation, seat.owner, seat.bond, seat.remaining)?;
    }
    Ok(true)
}

pub(in crate::palw_state_v2) fn check_closed_gc2_dealer_principal(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    reservation: Hash64,
    until: u64,
) -> io::Result<()> {
    let original: OriginalLots =
        route.aux_row(TABLE, &key(ORIGINAL_LOTS, reservation)).ok_or_else(|| invalid("GC2 terminal lost original lot indices"))?;
    if original.reservation != reservation
        || original.until_daa != until
        || original.principal_per_seat == 0
        || original.seats.iter().any(|s| !bmr1::common_tb1::gc2_closed_service_lot(route, reservation, s.bond, s.owner, s.index))
    {
        return Err(invalid("GC2 terminal has not returned the exact four original dealer positions"));
    }
    Ok(())
}

fn matches_recovery_lot(receipt: &Qf1RecoveryReceipt, reservation: Hash64, lot: Lot, principal: u64) -> bool {
    receipt.claim == reservation
        && receipt.funding == lot.funding
        && receipt.lot == lot.index
        && receipt.opening_sequence <= lot.sequence
        && receipt.cap != 0
        && receipt.cap <= principal
        && receipt.principal_debit <= receipt.cap
        && lot.purpose == Purpose::CommonService
        && [receipt.decision, receipt.case, receipt.evidence_case, receipt.evidence].iter().all(|id| *id != Hash64::default())
}

fn recovery_is_accounted(receipt: &Qf1RecoveryReceipt, pending: u64, split: crate::palw_bmr1::CourtSplit) -> bool {
    // The dealer's offence pairs with one original liability lot and one
    // native debit receipt. Distribution is priced on the actual debit.
    let finder = split.reserve(u128::from(receipt.principal_debit)) as u64;
    receipt.finder_reserve == finder
        && receipt.initial_burn.checked_add(receipt.finder_reserve) == Some(receipt.principal_debit)
        && receipt.awarded.checked_add(receipt.terminal_burn).and_then(|paid| paid.checked_add(pending))
            == Some(receipt.finder_reserve)
        && (receipt.awarded != 0) == receipt.finder_output.is_some()
}

fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

crate::palw_native_resource_v1::native_struct!(OriginalLots; reservation, seats, principal_per_seat, until_daa);
crate::palw_native_resource_v1::native_struct!(SeatLot; bond, index, owner);

#[cfg(test)]
mod tests {
    use super::*;
    fn legacy_accounted(receipt: &Qf1RecoveryReceipt, pending: u64) -> bool {
        recovery_is_accounted(receipt, pending, crate::palw_bmr1::CourtSplit::Legacy49)
    }
    use crate::tx::TransactionOutpoint;

    #[test]
    fn native_recovery_requires_exact_lot_and_accounted_finder_reserve() {
        let id = Hash64::from_u64_word;
        let bond = PalwBondKeyV2(TransactionOutpoint::new(id(1), 0));
        let lot = Lot {
            funding: bond,
            owner: id(2),
            index: 3,
            model: id(4),
            purpose: Purpose::CommonService,
            remaining: 0,
            liability_until: None,
            held: true,
            sequence: 1,
        };
        let mut receipt = Qf1RecoveryReceipt {
            claim: id(4),
            decision: id(5),
            case: id(6),
            evidence_case: id(6),
            evidence: id(7),
            funding: bond,
            lot: 3,
            opening_sequence: 0,
            cap: 100,
            principal_debit: 100,
            finder_reserve: 49,
            initial_burn: 51,
            filing_daa: 15,
            finder_output: None,
            awarded: 0,
            terminal_burn: 0,
        };
        assert!(matches_recovery_lot(&receipt, id(4), lot, 100));
        assert!(!matches_recovery_lot(&receipt, id(4), Lot { index: 4, ..lot }, 100));
        assert!(legacy_accounted(&receipt, 49));
        let current = Qf1RecoveryReceipt { finder_reserve: 40, initial_burn: 60, ..receipt };
        assert!(recovery_is_accounted(&current, 40, crate::palw_bmr1::CourtSplit::Finder40));
        assert!(!legacy_accounted(&current, 40));
        assert!(!legacy_accounted(&receipt, 0));
        receipt.finder_output = Some(id(9));
        receipt.awarded = 49;
        assert!(legacy_accounted(&receipt, 0));
        assert!(!legacy_accounted(&receipt, 49));
        receipt.initial_burn = 50;
        assert!(!legacy_accounted(&receipt, 0));
        receipt.finder_reserve = 50;
        receipt.awarded = 50;
        assert!(!legacy_accounted(&receipt, 0));
    }
}
