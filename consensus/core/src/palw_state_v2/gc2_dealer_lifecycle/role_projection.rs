//! Derive the ordered ROLE opportunities of a joint dealer offer. These are
//! prospective transport reservations. Only the original validators choose
//! the four successors and authorize their keys and handover.
use super::*;
use crate::palw_tb1::{
    rebootstrap::RecoveryPurpose, split_windows::Service, stage_capacity::SelectedPositionBounds,
    vss_public::successor_ready::CommonVssEpoch,
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, borsh::BorshSerialize)]
pub(super) enum Carrier {
    Freeze,
    ShortFreeze,
    ReleaseBatch,
    PublishSelection,
    SuccessorKey(u8),
    AuthorizeSuccessor,
    SwitchGeneration,
}

impl Carrier {
    pub(super) fn priced_phase(self) -> Option<usize> {
        match self {
            Self::Freeze => Some(5),
            Self::ReleaseBatch => Some(6),
            Self::ShortFreeze | Self::PublishSelection | Self::AuthorizeSuccessor => Some(7),
            Self::SuccessorKey(_) | Self::SwitchGeneration => None,
        }
    }
}

#[derive(borsh::BorshSerialize)]
pub(super) struct RolePosition {
    carrier: Carrier,
    pub(super) edge: u64,
}

struct SlotSearch<'a, F> {
    parent: &'a PalwBlockContextV2,
    parent_edge: u64,
    single: bool,
    max_edges: u64,
    service_horizon: u64,
    last_distance: u64,
    positions: Vec<RolePosition>,
    available: F,
}

impl<F: FnMut(Carrier, u64, SelectedPositionBounds) -> io::Result<bool>> SlotSearch<'_, F> {
    fn take(
        &mut self,
        carrier: Carrier,
        window: Range<u64>,
        min_blue: u64,
        max_blue: u64,
        min_distance: u64,
        source_in_window: bool,
    ) -> io::Result<()> {
        let reason = |why: &str| selected_calendar::no_capacity(format!("ROLE {carrier:?}: {why}"));
        // A signed lower bound strictly after the last dealer service is
        // proof of separation, even if no future selected clock is known.
        if window.start > self.service_horizon {
            return Ok(());
        }
        if window.is_empty() || self.parent.daa_score < window.start {
            return Err(reason("the selected-edge clock cannot guarantee opening inside the signed DAA window"));
        }
        if self.parent.daa_score >= window.end {
            return Err(reason("the original DAA window has ended"));
        }
        // Edge one is used to admit the PLAN4 itself. Source-bound stages
        // additionally require their selected parent inside the signed window.
        let first = self.last_distance.checked_add(min_distance).ok_or_else(|| reason("edge overflow"))?.max(2);
        for n in first..=self.max_edges.saturating_sub(self.parent_edge) {
            let at = selected_calendar::bounds(self.parent, n, self.single)?;
            if at.daa_max >= window.end || at.blue_max > max_blue {
                return Err(reason("the selected-edge clock cannot guarantee the native upper cut"));
            }
            let before = selected_calendar::bounds(self.parent, n - 1, self.single)?;
            if at.blue_min < min_blue || (source_in_window && (before.daa_min < window.start || before.daa_max >= window.end)) {
                continue;
            }
            let edge = self.parent_edge + n;
            if (self.available)(carrier, edge, at)? {
                self.positions.push(RolePosition { carrier, edge });
                self.last_distance = n;
                return Ok(());
            }
        }
        Err(reason("no distinct free marker within the authenticated search budget"))
    }
}

pub(super) fn reserve(
    state: &PalwChainStateV2,
    epoch: &CommonVssEpoch,
    protection: &SuccessorProtection,
    parent: &PalwBlockContextV2,
    parent_edge: u64,
    single: bool,
    max_edges: u32,
    service_horizon: u64,
    available: impl FnMut(Carrier, u64, SelectedPositionBounds) -> io::Result<bool>,
) -> io::Result<(Hash64, Vec<RolePosition>)> {
    use crate::palw_tb1::common_role::handover::{ScheduleOpening, authorization};
    let round = epoch.round_ref(RecoveryPurpose::Role);
    let role = &epoch.plan.rounds[2];
    let booking = state.tb1_stage_reservation(epoch.assignment)?.ok_or_else(|| invalid("missing ROLE booking"))?;
    if epoch.capacity_policy != Some(booking.policy) {
        return Err(invalid("ROLE booking and authenticated generation policy differ"));
    }
    let split = booking.split_windows()?;
    let window = |service| match &split {
        Some(s) => s.window(RecoveryPurpose::Role, service).ok_or_else(|| invalid("missing ROLE carrier subwindow")),
        None => Ok(role.release_from_daa..role.deadline_exclusive_daa),
    };
    let mut search = SlotSearch {
        parent,
        parent_edge,
        single,
        max_edges: u64::from(max_edges),
        service_horizon,
        last_distance: 0,
        positions: Vec::with_capacity(10),
        available,
    };
    let closed = state.tb1_common_role_freeze(round)?;
    let selected = state.tb1_common_role_assignment(round)?;
    let close_blue = role.vss_and_freeze_blue[5];
    if selected.is_none() {
        if closed.is_none() {
            // All subsequent carriers depend on this freeze. If its exact
            // blue lies beyond every edge that the entire joint offer can
            // name, none of this generation's ROLE markers can conflict.
            let furthest = selected_calendar::bounds(
                parent,
                u64::from(max_edges).checked_sub(parent_edge).ok_or_else(|| invalid("ROLE origin exceeds selected history budget"))?,
                single,
            )?;
            if close_blue > furthest.blue_max {
                return Ok((booking.id(), Vec::new()));
            }
            search.take(Carrier::Freeze, 0..role.release_from_daa, close_blue, close_blue, 1, false)?;
        }
        if let Some([certificate, close, id]) = state.tb1_short_freeze(round)? {
            if closed.as_ref().is_none_or(|f| f.block != close || f.id() != id || certificate == close) {
                return Err(invalid("ROLE short certificate does not belong to the selected freeze"));
            }
        } else if window(Service::ShortFreeze)?.start <= service_horizon {
            // The original native check walks three GHOSTDAG-selected edges
            // from the carrier parent. Semantic edges imply this only when
            // a block can have exactly one raw parent. The freeze is strictly
            // pre-release, so a parent at release guarantees one DAA of depth.
            if !single {
                return Err(selected_calendar::no_capacity(
                    "ROLE ShortFreeze depth is not implied by the authenticated semantic parent edges",
                ));
            }
            let min_blue = close_blue.checked_add(4).ok_or_else(|| invalid("ROLE short depth overflows"))?;
            search.take(Carrier::ShortFreeze, window(Service::ShortFreeze)?, min_blue, u64::MAX, 1, true)?;
        }
        // Unreferenced batch bodies are not a completed selection in ledger
        // state. Retain an opportunity to carry a batch until the publication
        // actually seals one. Publication must name an ancestral batch.
        search.take(Carrier::ReleaseBatch, window(Service::Release)?, 0, u64::MAX, 1, false)?;
        search.take(Carrier::PublishSelection, window(Service::Certificate)?, 0, u64::MAX, 1, false)?;
    }
    let predecessor = epoch.authority_id.ok_or_else(|| invalid("ROLE predecessor authority is missing"))?;
    let certified = state.tb1_cohort_successor(predecessor)?;
    let mut switch = protection.handover.clone();
    let mut last_blue = protection.last_handover_blue;
    let mut opened = protection.opening_known;
    if let Some([assignment, successor, _]) = certified {
        if selected.as_ref().is_none_or(|s| s.freeze != assignment) || state.tb1_cohort_authority(assignment)? != Some(successor) {
            return Err(invalid("ROLE successor certificate does not belong to the selected result"));
        }
        let stored = state.tb1_cohort_certificate(assignment)?.ok_or_else(|| invalid("missing selected successor certificate"))?;
        let start = stored
            .len()
            .checked_sub(authorization::CERTIFICATE_BYTES)
            .ok_or_else(|| invalid("truncated selected successor certificate"))?;
        let packet = stored[start..].strip_prefix(authorization::TAG).ok_or_else(|| invalid("invalid successor certificate tag"))?;
        let opening: ScheduleOpening = borsh::from_slice(&packet[..authorization::OPENING_BYTES])?;
        let terms = &closed.as_ref().ok_or_else(|| invalid("certified ROLE freeze is missing"))?.terms;
        if opening.successor(terms).is_none() {
            return Err(invalid("certified opening differs from the frozen ROLE commitment"));
        }
        opened = true;
        for next in &opening.rounds {
            switch.end = switch.end.min(next.release_from_daa);
            last_blue = last_blue.min(
                next.vss_and_freeze_blue[0]
                    .checked_sub(2)
                    .ok_or_else(|| invalid("certified successor lacks two VSS edges before startup"))?,
            );
        }
    } else {
        let duty = state
            .tb1_common_service_duty(epoch.assignment)
            .map_err(io::Error::other)?
            .ok_or_else(|| invalid("ROLE predecessor duty expired"))?;
        let mut authorization = window(Service::Handover)?;
        authorization.end = authorization.end.min(duty.service_until_exclusive);
        // Seat ordinals reserve transport only. Until publication there is no
        // future operator, bond or signing authority to put in the offer.
        if let Some(keys) = &protection.keys {
            for seat in 0..4u8 {
                if let Some(s) = &selected
                    && state.tb1_common_duty_keys(s.freeze, seat)?.is_some()
                {
                    continue;
                }
                search.take(Carrier::SuccessorKey(seat), keys.clone(), 0, u64::MAX, 1, false)?;
            }
        }
        if !opened && authorization.start <= service_horizon {
            return Err(selected_calendar::no_capacity("ROLE AuthorizeSuccessor cannot prove the precommitted successor opening"));
        }
        search.take(Carrier::AuthorizeSuccessor, authorization, 0, last_blue, 1, false)?;
    }
    if !opened && switch.start <= service_horizon {
        return Err(selected_calendar::no_capacity("ROLE SwitchGeneration has no authenticated successor opening"));
    }
    search.take(Carrier::SwitchGeneration, switch, 0, last_blue, 1, false)?;
    Ok((booking.id(), search.positions))
}
