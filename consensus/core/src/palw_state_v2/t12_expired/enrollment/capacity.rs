//! T12 emergency contract only. Review arithmetic, not a new public policy.
//! The four receipts and three markers belong to ONE incident. Before close
//! require room for the entire set. At close charge it inside the new term's
//! PANEL evidence stock, without displacing a single ordinary evidence row.
use super::super::{CONSUMED, origin::START, proposal::RECORD};
use super::*;
use crate::{
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_tb1::stage_capacity::{Policy, Reservation, Resources, SelectedPositionBounds, SelectedRangeReader},
};

const fn row(prefix: &[u8], suffix: usize, value: usize) -> usize {
    1 + 4 + prefix.len() + suffix + 4 + value
}
pub(super) const ROWS: usize =
    4 * row(SEAT, 65, HEADER + PACKET) + row(CONSUMED, 64, 64) + row(RECORD, 64, 8 * 64) + row(START, 64, rows::OPEN_BYTES);
const PART_BYTES: usize = PART.len() + PACKET;
const CLOSE_BYTES: usize = CLOSE.len() + DRAFT + 320;
// Each original also has a bounded, length-prefixed native signed transaction.
const FRAME: usize = 8192;
const STOCK: u64 = (ROWS + 4 * PART_BYTES + CLOSE_BYTES + 5 * FRAME) as u64;
const CANDIDATES: u32 = 3246;
const BOOKING: u64 = 12680;
const BOND_IO: u64 = 16384;

fn covers(policy: &Policy, stock: u64) -> bool {
    if !policy.reserves_generation_booking(CANDIDATES, true, true, BOOKING) {
        return false;
    }
    let mut proof = policy.clone();
    let panel = &mut proof.phases[1][8].0[5];
    let Some(left) = panel.checked_sub(stock) else { return false };
    *panel = left;
    proof.reserves_generation_booking(CANDIDATES, true, true, BOOKING)
}

// One payment check. Up to four restored or incoming packets (five
// authentications each), then an independent recheck of all four on close.
// Count every inspected bond, including inactive or ineligible entries.
// These are logical review units, not a wall-clock or disk benchmark.
fn demand(compute: u64, transient: u64, len: usize, bonds: u64, booked: bool) -> io::Result<Resources> {
    let checks = match len {
        CLOSE_BYTES => 41u64.checked_add(bonds).ok_or_else(invalid)?,
        PART_BYTES if bonds == 0 && !booked => 21,
        _ => return Err(invalid()),
    };
    let bytes = bonds.checked_mul(BOND_IO).and_then(|n| n.checked_add(2 * STOCK)).ok_or_else(invalid)?;
    Ok(Resources([compute, transient, checks, bytes, len as u64, if booked { 0 } else { STOCK }]))
}

fn fits(room: Resources, charge: Resources) -> io::Result<()> {
    room.subtract(charge).map(|_| ()).ok_or_else(invalid)
}

pub(in crate::palw_state_v2::t12_expired) fn preview(
    policy: &Policy,
    room: Resources,
    compute: u64,
    transient: u64,
    len: usize,
) -> io::Result<()> {
    if !covers(policy, STOCK) {
        return Err(invalid());
    }
    // Wallet lower bound only. The selected review adds all bond scans and
    // previously reserved duties before the real carrier can pass.
    fits(room, demand(compute, transient, len, 0, false)?)
}

pub(super) fn carrier(params: &Params, state: &PalwChainStateV2, at: &PalwBlockContextV2, tx: &Transaction) -> io::Result<()> {
    let len = tx.payload.len();
    if borsh::object_length(tx)?.checked_add(4).is_none_or(|n| n > len + FRAME) {
        return Err(invalid());
    }
    check(params, state, at, len, None)
}

pub(in crate::palw_state_v2::t12_expired) fn opening(
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    new: &Reservation,
) -> io::Result<()> {
    check(params, state, at, CLOSE_BYTES, Some(new))
}

fn check(params: &Params, state: &PalwChainStateV2, at: &PalwBlockContextV2, len: usize, new: Option<&Reservation>) -> io::Result<()> {
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
    if !covers(policy, STOCK) {
        return Err(invalid());
    }
    let envelope = NativeCarrierEnvelopeV22 { max_payload_bytes: len as u64, ..funded_control_envelope() };
    let mass =
        NativeCarriageMassParamsV22::from_consensus_params(params).non_contextual_envelope(&envelope).map_err(io::Error::other)?;
    let count = if len == CLOSE_BYTES { state.bonds.len() as u64 } else { 0 };
    let charge = demand(mass.compute_mass, mass.transient_mass, len, count, new.is_some())?;
    let room = available(params, state, at, new)?;
    fits(room, charge)?;
    if len == CLOSE_BYTES && state.bonds.iter().any(|(k, v)| borsh::object_length(&(k, v)).map_or(true, |n| n as u64 > BOND_IO)) {
        return Err(invalid());
    }
    Ok(())
}
// The prior generation retains the entire booked envelope even when its
// holders did not publish. Do not loan back missing or disputed history.
fn available(params: &Params, state: &PalwChainStateV2, at: &PalwBlockContextV2, new: Option<&Reservation>) -> io::Result<Resources> {
    let mut room = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.partition;
    if let Some(policy) = params.palw_winner_schedule_policy() {
        room = room.subtract(policy.schedule_partition).ok_or_else(invalid)?;
    }
    if let Some(shared) = params.palw_shared_winner_mass_at(at.daa_score) {
        if room.0[..2] != shared {
            return Err(invalid());
        }
        let cap = params.palw_winner_service_capacity_at(at.daa_score).ok_or_else(invalid)?;
        let remaining = state.tb1_unlent_mass(at.daa_score, cap, shared).map_err(io::Error::other)?;
        room.0[..2].copy_from_slice(&remaining);
    }
    let mut reader = SelectedRangeReader::new(state)?;
    if let Some(reservation) = new {
        reader.include(reservation)?;
    }
    let used = reader.upper_at(SelectedPositionBounds {
        blue_min: at.blue_score,
        blue_max: at.blue_score,
        daa_min: at.daa_score,
        daa_max: at.daa_score,
    })?;
    room.subtract(Resources(used)).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incident_fits_without_discounting_role_or_mutating_the_policy() {
        let p = crate::palw_state_v2::t12_expired::tests::params();
        let policy = p.palw_tb1_stage_capacity_policy().unwrap();
        let id = policy.id();
        assert_eq!((ROWS, STOCK), (138797, 317793));
        assert!(!policy.reserves_generation_booking(CANDIDATES, true, true, BOOKING + STOCK));
        assert!(covers(policy, STOCK));
        assert_eq!(policy.id(), id);
        assert!(!covers(policy, u64::MAX));
        let mut tight = policy.clone();
        tight.phases[1][8].0[5] = STOCK;
        assert!(!covers(&tight, STOCK));
        let mut short = policy.clone();
        short.partition.0[5] = 3 * 1048576 - 1;
        assert!(!covers(&short, STOCK));
    }

    #[test]
    fn every_dimension_is_binding_including_io_and_unselected_bonds() {
        let seat = demand(52165, 165820, PART_BYTES, 0, false).unwrap();
        let close = demand(20381, 38684, CLOSE_BYTES, 24, false).unwrap();
        assert_eq!(seat.0[2], 21);
        assert_eq!(close.0[2], 65);
        assert_eq!(close.0[3], 2 * STOCK + 24 * BOND_IO);
        for charge in [seat, close] {
            fits(charge, charge).unwrap();
            for i in 0..6 {
                let mut short = charge;
                short.0[i] -= 1;
                assert!(fits(short, charge).is_err());
            }
        }
        let mut booked = close;
        booked.0[5] = 0;
        assert_eq!(booked, demand(20381, 38684, CLOSE_BYTES, 24, true).unwrap());
        assert!(fits(booked, close).is_err());
        assert!(demand(1, 1, PART_BYTES, 0, true).is_err());
        for n in [u64::MAX, u64::MAX / BOND_IO + 1] {
            assert!(demand(1, 1, CLOSE_BYTES, n, false).is_err());
        }
    }
}
