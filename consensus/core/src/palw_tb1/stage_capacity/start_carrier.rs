//! Read-only worker checks for one funded start. The predecessor's certificate
//! and the successor's activation travel in different blocks. Allocation::check
//! prices the latter's duties but does not include the activation transaction.
use super::{Allocation, PalwChainStateV2, Params, Resources, SelectedPositionBounds, SelectedRangeReader, io};
use crate::{
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_tb1::{
        common_role::handover::{
            ScheduleOpening, TAG,
            authorization::{OPENING_BYTES, Statement},
            restart::ledger::{Permit, Record, RestartWindows},
        },
        winner_capacity::funded_control_envelope,
    },
};

fn intervals(start: u64, windows: RestartWindows, first_daa: u64, blue: u64, first_cut: u64) -> Option<[SelectedPositionBounds; 2]> {
    if !windows.valid() {
        return None;
    }
    // Same two-Blue lead as Handover::open. A Blue is not a DAA tick.
    let blue_max = first_cut.checked_sub(2)?;
    let span = |from: u64, end: u64| {
        let daa_min = first_daa.max(start.checked_add(from)?);
        let daa_max = start.checked_add(end)?.checked_sub(1)?;
        (blue <= blue_max && daa_min <= daa_max).then_some(SelectedPositionBounds { blue_min: blue, blue_max, daa_min, daa_max })
    };
    Some([span(0, windows.normal_until_offset)?, span(windows.from_offset, windows.until_offset)?])
}

impl Allocation {
    /// Called only after ledger::admission has authenticated the unconsumed
    /// certificate on this parent. Do not admit a hypothetical future start.
    #[allow(clippy::too_many_arguments)]
    pub fn preview_start(
        params: &Params,
        state: &PalwChainStateV2,
        statement: &Statement,
        opening: &ScheduleOpening,
        row: &Record,
        old_end: u64,
        blue: u64,
        daa: u64,
    ) -> io::Result<bool> {
        let freeze = state.tb1_common_role_freeze(statement.role_round)?.ok_or_else(|| io::Error::other("missing ROLE freeze"))?;
        let selected =
            state.tb1_common_role_assignment(statement.role_round)?.ok_or_else(|| io::Error::other("missing ROLE result"))?;
        if selected.freeze != statement.freeze
            || freeze.id() != selected.freeze
            || row.assignment != selected.freeze
            || row.authority != statement.id()
            || row.service_from != freeze.terms.service_from_daa
            || daa >= row.service_from
        {
            return Ok(false);
        }
        let Some(plan) = opening.selected_plan(state, selected.freeze, &freeze.terms, &selected.seats)? else { return Ok(false) };
        let Some(allocation) = Self::check(params, state, selected.freeze, &plan, blue, daa, freeze.terms.evidence_until_exclusive)?
        else {
            return Ok(false);
        };
        let first_cut = plan.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min()
            .ok_or_else(|| io::Error::other("missing successor TB1 schedule"))?;
        let Some(spans) = intervals(row.service_from, row.windows, old_end, blue, first_cut) else { return Ok(false) };
        allocation.carrier_room(params, state, &spans)
    }

    /// At initial dispatch or replay, price only the actual candidate. The
    /// unused alternative window is not another transaction or payment.
    pub fn start_fits(&self, params: &Params, state: &PalwChainStateV2, permit: &Permit) -> io::Result<bool> {
        let Some(binding) = permit.row.as_deref() else { return Ok(true) }; // earlier contracts
        let (_, row, daa) = binding;
        let blue = self.reservation.accepted_blue;
        if row.assignment != self.reservation.assignment || *daa != self.reservation.accepted_daa {
            return Ok(false);
        }
        self.carrier_room(params, state, &[SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: *daa, daa_max: *daa }])
    }

    fn carrier_room(&self, params: &Params, state: &PalwChainStateV2, spans: &[SelectedPositionBounds]) -> io::Result<bool> {
        let Some(policy) = params.palw_tb1_stage_capacity_policy() else { return Ok(false) };
        if !policy.authenticated_handover || self.reservation.policy != policy.id() {
            return Ok(false);
        }
        let mut room = policy.partition;
        if let Some(schedule) = params.palw_winner_schedule_policy() {
            let Some(remaining) = room.subtract(schedule.schedule_partition) else { return Ok(false) };
            room = remaining;
        }
        let prices = NativeCarriageMassParamsV22::from_consensus_params(params);
        let envelope =
            NativeCarrierEnvelopeV22 { max_payload_bytes: (TAG.len() + 64 + OPENING_BYTES) as u64, ..funded_control_envelope() };
        let mass = prices.non_contextual_envelope(&envelope).map_err(io::Error::other)?;
        if mass.compute_mass.max(mass.transient_mass) > prices.max_block_mass {
            return Ok(false);
        }
        let bytes = mass.transient_mass / prices.transient_byte_to_mass_factor;
        let carrier = Resources([mass.compute_mass, mass.transient_mass, 0, 0, bytes, 0]);
        let mut reader = SelectedRangeReader::new(state)?;
        reader.include(&self.reservation)?;
        let daa = self.reservation.accepted_daa;
        for &span in spans {
            let reserved = Resources(reader.upper_at(span)?);
            let Some(used) = charge(room, reserved, carrier) else { return Ok(false) };
            // Use the live Court occupancy, not a prediction of its release.
            if let Some(shared) = params.palw_shared_winner_mass_at(daa) {
                let cap =
                    params.palw_winner_service_capacity_at(daa).ok_or_else(|| io::Error::other("missing shared Court capacity"))?;
                if !state.tb1_mass_fits_winners(daa, cap, shared, used).map_err(io::Error::other)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

fn charge(room: Resources, reserved: Resources, carrier: Resources) -> Option<[u64; 2]> {
    let free = room.subtract(reserved)?.subtract(carrier)?;
    Some([room.0[0] - free.0[0], room.0[1] - free.0[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certified_start_excludes_the_gap_preserves_old_owners_and_requires_blue_lead() {
        let w = RestartWindows { normal_until_offset: 3, from_offset: 5, until_offset: 8 };
        let [normal, recovery] = intervals(20, w, 21, 15, 17).unwrap();
        assert_eq!((normal.daa_min, normal.daa_max, normal.blue_max), (21, 22, 15));
        assert_eq!((recovery.daa_min, recovery.daa_max), (25, 27));
        assert!(intervals(20, w, 23, 15, 17).is_none());
        assert!(intervals(20, w, 21, 16, 17).is_none());
        assert!(intervals(u64::MAX - 7, w, 0, 1, 4).is_none());
        assert!(intervals(20, RestartWindows { from_offset: 2, ..w }, 21, 15, 17).is_none());
    }

    #[test]
    fn one_start_keeps_prior_mass_and_whole_wire_bytes_with_no_second_charge() {
        let cap = Resources([100, 200, 2, 3, 50, 4]);
        let prior = Resources([80, 120, 2, 3, 20, 4]);
        let tx = Resources([20, 80, 0, 0, 30, 0]);
        for _ in 0..2 {
            assert_eq!(charge(cap, prior, tx), Some([100, 200]));
        }
        for axis in [0, 1, 4] {
            let mut excess = prior;
            excess.0[axis] += 1;
            assert_eq!(charge(cap, excess, tx), None);
        }
        let mut excess = prior;
        excess.0[0] = u64::MAX;
        assert_eq!(charge(cap, excess, tx), None);
    }
}
