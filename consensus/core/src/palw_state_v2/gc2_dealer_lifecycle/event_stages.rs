//! Selected-state view of the signed, event-opened contract. The parent
//! owns these cuts even while the local worker is offline.
use super::{Hash64, PalwBlockContextV2, PalwChainStateV2};
use std::io;

#[derive(Clone, Copy, Debug)]
pub struct Gc2EventStageState {
    pub version: u16,
    pub closed: [Option<PalwBlockContextV2>; 7],
    pub next_stage: Option<u8>,
    pub source_units: [u16; 7],
    pub paid_units: [u16; 7],
    pub empty_opportunities: [u16; 4],
    pub failed_at: Option<(u8, PalwBlockContextV2)>,
}
impl PalwChainStateV2 {
    /// Only an unexhausted prospective service can accept a new funding or activation.
    pub fn gc2_selected_service_status(&self, reservation: Hash64) -> io::Result<Option<bool>> {
        let Some(route) = self.kernel_route() else { return Ok(None) };
        super::selected_slots::event_service_status(route, reservation)
    }

    pub fn gc2_event_stage_state(&self, reservation: Hash64) -> io::Result<Option<Gc2EventStageState>> {
        let Some(route) = self.kernel_route() else { return Ok(None) };
        super::selected_slots::event_state(self, route, reservation)
    }
}
