//! Only the direct first assignment of a per-position Genesis has no
//! scheduled paid exchanges. A successor (including a successor of that
//! assignment) still requires its own contract and reservations.
use super::*;
use crate::palw_tb1::{
    carriage_genesis, common_role::intent, direct::{Config, StartReceipt}, vss_public::successor_ready::common_round_ref,
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent W12 direct TB1 capacity binding")
}

impl Reservation {
    /// Rebuild the scope even after handover. A raw row or a registration
    /// without the actual selected start never confers the exemption.
    pub(super) fn selected(state: &PalwChainStateV2, id: Hash64) -> io::Result<Option<Self>> {
        let Some(mut row) = state.tb1_stage_reservation(id)? else { return Ok(None) };
        if row.assignment != id {
            return Err(invalid());
        }
        if let Some(start) = state.tb1_initial_capacity_start(&row)? {
            row.direct_network = Some(start.network);
            row.bind_role_markers(state)?;
            if consumed_role_batch(state, &start)? {
                row.direct_role = DirectRole::Consumed;
            }
        }
        Ok(Some(row))
    }

    pub(crate) fn direct_capacity_network(&self) -> Option<Hash64> {
        self.direct_network
    }

    /// Registration preflight and actual START must quote the same scope.
    /// Neither creates an active reservation. The native START fold checks
    /// the four selected registrations again before persisting the quote.
    pub(super) fn bind_initial_scope(
        &mut self,
        params: &Params,
        state: &PalwChainStateV2,
        plan: &RecoveryPlan,
        evidence_end: u64,
    ) -> io::Result<()> {
        let Some(rules) = params.palw_tb1_carriage.filter(|r| r.per_edge()) else { return Ok(()) };
        if state.tb1_common_direct_start()?.is_some() {
            return Ok(());
        }
        carriage_genesis::check(params)?;
        let config = Config::selected(params)?;
        let seats = config.resolve(params)?;
        let expected = config.reviewed_plan(params, &seats)?;
        let network = params.palw_fast_final600_at(self.accepted_daa).ok_or_else(invalid)?.network;
        if self.assignment != config.assignment_with_plan(network, params.genesis.hash, &seats, &expected) {
            return Ok(());
        }
        if network == Hash64::default()
            || self.policy != config.policy
            || evidence_end != config.evidence_until_exclusive
            || !(config.open_daa..config.start_until_exclusive).contains(&self.accepted_daa)
            || !params.resident_service_v3_active_at(self.accepted_daa)
            || !params.palw_tb1_common_roles_active_at(self.accepted_daa)
            || !params.palw_tb1_generation.is_some_and(|r| self.accepted_daa >= r.activation_daa)
            || borsh::to_vec(&expected)? != borsh::to_vec(plan)?
            || self.split_windows()?.is_some()
            || self.event_linked()
            || state.tb1_common_initial_recovery()?.is_some()
            || state.tb1_initial_recovery()?.is_some()
            || state.tb1_current_common_handover()?.is_some()
        {
            return Err(invalid());
        }
        state.tb1_selected_position(params.genesis.hash, rules.id())?;
        self.check_plan_intervals(&expected, evidence_end)?;
        self.direct_network = Some(network);
        self.bind_role_markers(state)
    }

    // Called only after checking the Genesis-bound plan or reconstructing
    // its selected START, keys, original intervals and reservation ID.
    // signed_successor_rows requires a committed batch marker. The native
    // ROLE controls require a separate turn: short before batch, CRA naming
    // an ancestral batch, HCR after the selected CRA and successor keys.
    // Retransmissions may still use any eligible edge in the original window.
    fn bind_role_markers(&mut self, state: &PalwChainStateV2) -> io::Result<()> {
        if self.policy != ORIGINAL_WINDOW_POLICY.id() {
            return Ok(());
        }
        // A Decision could select the successor's edge-based ROLE lock.
        // Only the initial, fixed-Blue freeze proves the ordering used here.
        if state.tb1_generation_decision(self.assignment)?.is_some()
            || self.direct_network.is_none_or(|id| id == Hash64::default())
            || self.windows.iter().zip(ORIGINAL_WINDOW_POLICY.phases)
                .any(|(lanes, prices)| lanes.iter().zip(prices).any(|(lane, price)| lane.resources != price))
        {
            return Err(invalid());
        }
        self.direct_role = DirectRole::SeparateMarkers;
        Ok(())
    }
}

/// Only the ordinary TB1CRA01 fold consumes the batch. It authenticates
/// the ancestral publication against this freeze, elects four seats and
/// binds their new duty. Re-read that transition on the selected branch.
/// A short certificate, an unreferenced batch or a local worker result
/// cannot free the reservation. No spending or storage right changes.
fn consumed_role_batch(state: &PalwChainStateV2, start: &StartReceipt) -> io::Result<bool> {
    let role = &start.plan.rounds[RecoveryPurpose::Role.ordinal() as usize];
    let point = state.last_point().ok_or_else(invalid)?;
    if !(role.release_from_daa..role.deadline_exclusive_daa).contains(&point.daa_score) {
        return Ok(false);
    }
    let round = common_round_ref(start.assignment, RecoveryPurpose::Role);
    let Some(result) = state.tb1_common_role_assignment(round)? else { return Ok(false) };
    // LastPoint still names the parent during the fold. Keep the original
    // reservation through the inclusion block and wait for a selected child.
    if point.block == result.parent || point.block == result.block {
        return Ok(false);
    }
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(invalid)?;
    let [short, close, id] = state.tb1_short_freeze(round)?.ok_or_else(invalid)?;
    let decision = state.tb1_generation_decision(result.freeze)?.ok_or_else(invalid)?;
    let duty = state.tb1_common_service_duty(result.freeze).map_err(|_| invalid())?.ok_or_else(invalid)?;
    let terms = &freeze.terms;
    let path = [close, short, result.parent, result.block];
    if path.iter().enumerate().any(|(i, h)| *h == Hash64::default() || path[..i].contains(h))
        || freeze.round != round || result.round != round || close != freeze.block
        || id != freeze.id() || result.freeze != id || terms.policy_root() != role.freeze_policy
        || point.blue_score <= role.vss_and_freeze_blue[5]
        || terms.service_from_daa != start.service_until_exclusive
        || decision.source != result.block || decision.predecessor != start.assignment || decision.rules != terms.next_schedule
        || duty.seats != result.seats.map(|seat| (seat.operator, seat.bond))
        || duty.service_until_exclusive != terms.service_until_exclusive
        || duty.evidence_until_exclusive != terms.evidence_until_exclusive
        || duty.exposure_sompi != terms.exposure_sompi
        || result.seats.iter().any(|seat| !freeze.candidates.contains(seat))
    {
        return Err(invalid());
    }
    intent::verify_elected_lock(state, &result)?;
    Ok(true)
}
