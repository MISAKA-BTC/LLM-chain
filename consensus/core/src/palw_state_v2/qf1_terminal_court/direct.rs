//! Selected, undoable rows. No start from Genesis loading or a registration.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;

pub(super) fn claimed(state: &PalwChainStateV2) -> bool {
    state.kernel_route.as_ref().is_some_and(|r| {
        r.aux.contains_key(&(TABLE, START_KEY.to_vec())) || (0..4).any(|seat| r.aux.contains_key(&(TABLE, registration(seat))))
    })
}
use crate::palw_tb1::direct::{Action, Registration, StartReceipt, Verified};
use std::io;

pub(super) const START_KEY: &[u8] = b"TB1/direct/selected-start/v1";
const SEAT: &[u8] = b"TB1/direct/registration/v1/";
pub(super) const START_BYTES: usize = 10 * 64 + 4 * 132 + 128 + 3 * 128 + 8 * 64 + 6 * 8;
pub(super) const SEAT_BYTES: usize =
    crate::palw_tb1::common_role::intent::succession::WITHDRAW_LEN - 4627 - 8 + crate::palw_tb1::common_keys::BODY_LEN + 128 + 24;

pub(super) fn seat_key(key: &[u8]) -> bool {
    matches!(key.strip_prefix(SEAT), Some([0..=3]))
}
fn registration(seat: u8) -> Vec<u8> {
    [SEAT, &[seat]].concat()
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent initial TB1 service records")
}

impl PalwChainStateV2 {
    pub fn tb1_direct_registration(&self, seat: u8) -> io::Result<Option<Registration>> {
        if seat >= 4 {
            return Err(invalid());
        }
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, registration(seat)))).map(|raw| borsh::from_slice(raw)).transpose()
    }
    pub fn tb1_common_direct_start(&self) -> io::Result<Option<StartReceipt>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, START_KEY.to_vec()))) else { return Ok(None) };
        let start: StartReceipt = borsh::from_slice(raw)?;
        start.structural()?;
        if self.tb1_common_initial_recovery()?.is_some()
            || self.tb1_initial_recovery()?.is_some()
            || self.tb1_cohort_authority(start.assignment)? != Some(start.authority)
            || self.tb1_initial_successor_keys(start.assignment)? != Some(start.commitments)
        {
            return Err(invalid());
        }
        for i in 0..4 {
            let row = self.tb1_direct_registration(i)?.ok_or_else(invalid)?;
            row.check_identity(start.network, start.assignment, i as usize)?;
            if row.id() != start.registrations[i as usize]
                || row.blue >= start.blue
                || row.daa > start.daa
                || row.binding.successor_key_commitment() != start.commitments[i as usize]
                || start.seats[i as usize] != row.application.participant
                || self.tb1_common_key_point(start.assignment, i)? != Some((row.block, row.blue))
                || self.tb1_common_duty_keys(start.assignment, i)?.as_ref() != Some(&row.binding)
            {
                return Err(invalid());
            }
        }
        Ok(Some(start))
    }
}

pub(super) fn bind(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    selected_parent: Option<Hash64>,
    verified: Verified,
) -> Result<(), PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("stale or repeated direct TB1 service");
    if Some(verified.parent) != selected_parent
        || builder.state.tb1_common_initial_recovery().map_err(|_| bad())?.is_some()
        || builder.state.tb1_initial_recovery().map_err(|_| bad())?.is_some()
        || builder.state.tb1_common_direct_start().map_err(|_| bad())?.is_some()
        || builder.state.tb1_current_common_handover().map_err(|_| bad())?.is_some()
    {
        return Err(bad());
    }
    match verified.action {
        Action::Seat(row) => {
            let seat = row.binding.seat;
            if (row.block, row.blue, row.daa) != (point.block, point.blue_score, point.daa_score)
                || builder.state.tb1_direct_registration(seat).map_err(|_| bad())?.is_some()
            {
                return Err(bad());
            }
            // No common key, duty, Joint Ready, or authority exists yet.
            builder.write_kernel_row_encoded_v1(TABLE, &registration(seat), Some(row.as_ref()))
        }
        Action::Start(receipt, allocation) => {
            let id = receipt.assignment;
            if (receipt.block, receipt.blue, receipt.daa) != (point.block, point.blue_score, point.daa_score)
                || receipt.parent != verified.parent
                || receipt.reservations != allocation.reservation.id()
                || builder.state.tb1_cohort_authority(id).map_err(|_| bad())?.is_some()
                || builder.state.tb1_initial_successor_keys(id).map_err(|_| bad())?.is_some()
            {
                return Err(bad());
            }
            receipt.structural().map_err(|_| bad())?;
            for i in 0..4 {
                let row = builder.state.tb1_direct_registration(i).map_err(|_| bad())?.ok_or_else(bad)?;
                if row.id() != receipt.registrations[i as usize]
                    || builder.state.tb1_common_key_point(id, i).map_err(|_| bad())?.is_some()
                    || builder.state.tb1_common_duty_keys(id, i).map_err(|_| bad())?.is_some()
                {
                    return Err(bad());
                }
                builder.write_kernel_row_encoded_v1(TABLE, &common_key_point_row(id, i), Some(&(row.block, row.blue)))?;
                builder.write_kernel_row_encoded_v1(TABLE, &common_keys_row(id, i), Some(&row.binding))?;
            }
            commit_stage_allocation(builder, point, id, &allocation)?;
            let seats = receipt.seats.map(|s| (s.operator, s.bond));
            super::super::bmr1::common_tb1::bind(
                builder,
                point,
                id,
                &seats,
                receipt.service_until_exclusive,
                receipt.evidence_until_exclusive,
                receipt.exposure_sompi,
            )?;
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(INITIAL_SUCCESSOR_KEYS, id), Some(&receipt.commitments))?;
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(b"TB1COA01", id), Some(&receipt.authority))?;
            builder.write_kernel_row_encoded_v1(TABLE, START_KEY, Some(receipt.as_ref()))?;
            builder.state.tb1_common_direct_start().map_err(|_| bad())?.ok_or_else(bad)?;
            Ok(())
        }
    }
}

pub(super) fn selected(route: &PalwKernelRouteStateV1) -> io::Result<Option<StartReceipt>> {
    let Some(raw) = route.aux.get(&(TABLE, START_KEY.to_vec())) else { return Ok(None) };
    let start: StartReceipt = borsh::from_slice(raw)?;
    start.structural()?;
    if route.aux.contains_key(&(TABLE, COMMON_RECOVERY_KEY.to_vec())) || route.aux.contains_key(&(TABLE, TB1_RECOVERY_KEY.to_vec())) {
        return Err(invalid());
    }
    Ok(Some(start))
}

// Registration can be interrupted at any seat. Only a complete selected
// start may expose an authority, stage allocation or operational keys.
pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    let start = selected(route)?;
    let mut source = start.as_ref().map(|r| (r.network, r.assignment));
    let mut funding = std::collections::HashSet::new();
    let mut members = std::collections::HashSet::new();
    for i in 0..4u8 {
        let Some(raw) = route.aux.get(&(TABLE, registration(i))) else {
            if start.is_some() {
                return Err(invalid());
            }
            continue;
        };
        let row: Registration = borsh::from_slice(raw)?;
        let (network, id) = *source.get_or_insert((row.binding.network, row.binding.assignment));
        row.check_identity(network, id, usize::from(i))?;
        let m = row.application.mandate;
        if network == Hash64::default()
            || id == Hash64::default()
            || !members.insert(row.binding.operator)
            || !funding.insert(m.join.input)
            || !funding.insert(m.registration.input)
            || route.aux.contains_key(&(TABLE, COMMON_RECOVERY_KEY.to_vec()))
            || route.aux.contains_key(&(TABLE, TB1_RECOVERY_KEY.to_vec()))
        {
            return Err(invalid());
        }
        let key = common_keys_row(id, i);
        let point = common_key_point_row(id, i);
        if let Some(receipt) = &start {
            let slot = usize::from(i);
            if receipt.registrations[slot] != row.id()
                || receipt.seats[slot] != row.application.participant
                || receipt.commitments[slot] != row.binding.successor_key_commitment()
                || row.blue >= receipt.blue
                || row.daa > receipt.daa
                || route.aux_row(TABLE, &point) != Some((row.block, row.blue))
                || route.aux_row(TABLE, &key) != Some(row.binding)
            {
                return Err(invalid());
            }
        } else if route.aux.contains_key(&(TABLE, key)) || route.aux.contains_key(&(TABLE, point)) {
            return Err(invalid());
        }
    }
    let Some((_, id)) = source else { return Ok(()) };
    let auth = public_key(handover::authorization::AUTHORITY, id);
    let keys = public_key(INITIAL_SUCCESSOR_KEYS, id);
    let reservation = public_key(stage_capacity::RECORD, id);
    if let Some(receipt) = start {
        let cap: stage_capacity::Reservation = route.aux_row(TABLE, &reservation).ok_or_else(invalid)?;
        if route.aux_row(TABLE, &auth) != Some(receipt.authority)
            || route.aux_row(TABLE, &keys) != Some(receipt.commitments)
            || cap.id() != receipt.reservations
            || cap.assignment != id
            || cap.policy != receipt.policy
            || (cap.accepted_blue, cap.accepted_daa) != (receipt.blue, receipt.daa)
        {
            return Err(invalid());
        }
        cap.check_plan_intervals(&receipt.plan, receipt.evidence_until_exclusive)?;
    } else if [auth, keys, reservation].into_iter().any(|k| route.aux.contains_key(&(TABLE, k))) {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../palw_tb1/direct/tests.rs"]
mod tests;
