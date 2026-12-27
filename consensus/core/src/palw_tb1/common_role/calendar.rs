//! Read an accepted calendar for observation and local scheduling only.
//! A plan can be visible before service starts and after it expires. Never
//! use it as evidence of key ownership, available funds or Joint Ready.
use crate::{
    Hash64,
    palw_state_v2::{PalwChainStateV2, t12_expired},
    palw_tb1::{
        rebootstrap::{RecoveryPlan, RecoveryPurpose},
        vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
    },
};
use std::io;

pub struct SelectedCalendar {
    pub assignment: Hash64,
    pub generation: u64,
    pub block: Hash64,
    pub plan: RecoveryPlan,
}

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected TB1 calendar")
}

impl SelectedCalendar {
    fn handover(state: &PalwChainStateV2, round: Hash64) -> io::Result<Option<Self>> {
        let Some(h) = state.tb1_common_handover(round)? else { return Ok(None) };
        if h.round() != round {
            return Err(missing());
        }
        Ok(Some(Self { assignment: h.assignment, generation: h.epoch_number, block: h.block, plan: h.plan }))
    }

    fn initial(state: &PalwChainStateV2) -> io::Result<Option<Self>> {
        Ok(state.tb1_common_initial_recovery()?.map(|r| Self {
            assignment: r.terms.assignment(),
            generation: r.terms.generation,
            block: r.block,
            plan: r.terms.plan,
        }))
    }

    fn replacement(epoch: CommonVssEpoch) -> Self {
        Self { assignment: epoch.assignment, generation: epoch.epoch_number, block: epoch.activated_at, plan: epoch.plan }
    }

    /// Match the priority of CommonVssEpoch::from_state, but keep G1 visible
    /// during initial key enrollment. A missing or broken selected start is
    /// not permission to reuse the retained G1 calendar.
    pub fn current(state: &PalwChainStateV2) -> io::Result<Option<Self>> {
        if let Some(round) = state.tb1_current_common_handover()? {
            return Self::handover(state, round)?.map(Some).ok_or_else(missing);
        }
        if let Some(epoch) = t12_expired::selected_epoch(state, None)? {
            return Ok(Some(Self::replacement(epoch)));
        }
        Self::initial(state)
    }

    /// Resolve only the assignment requested by the miner. In particular,
    /// an earlier pending job must never inherit the current EXEC deadline.
    pub fn for_assignment(state: &PalwChainStateV2, id: Hash64) -> io::Result<Option<Self>> {
        let round = common_round_ref(id, RecoveryPurpose::Role);
        if let Some(h) = Self::handover(state, round)? {
            return if h.assignment == id { Ok(Some(h)) } else { Err(missing()) };
        }
        if let Some(epoch) = t12_expired::selected_epoch(state, Some(round))? {
            if epoch.assignment != id {
                return Err(missing());
            }
            return Ok(Some(Self::replacement(epoch)));
        }
        Ok(Self::initial(state)?.filter(|r| r.assignment == id))
    }
}
