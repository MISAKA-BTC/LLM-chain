//! Only the direct first assignment of a per-position Genesis has no
//! scheduled paid exchanges. A successor (including a successor of that
//! assignment) still requires its own contract and reservations.
use super::*;
use crate::palw_tb1::{carriage_genesis, direct::Config};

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
        row.direct_network = state.tb1_initial_capacity_network(&row)?;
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
        Ok(())
    }
}
