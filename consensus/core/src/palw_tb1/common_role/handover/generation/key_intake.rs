//! Selected ROLE result -> bounded protection against fresh FastJob offers.
//! No local pool, peer liveness or score delta participates in this decision.
use super::RoleSource;
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::common_role::{funded, intent},
};
use std::io;

pub(super) const LAST_EDGE: u8 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hold {
    pub assignment: Hash64,
    pub edge: u8,
    /// Bit i is set while the selected seat i has no accepted binding.
    pub pending: u8,
}

impl Hold {
    /// Includes this candidate. One dedicated KEY per protected edge.
    /// This is a capacity bound, never a prediction of actual inclusion.
    pub fn remaining_edges(self) -> u8 {
        (LAST_EDGE + 1).saturating_sub(self.edge)
    }
}

pub fn enabled(params: &Params, daa: u64) -> bool {
    funded::active(params, daa)
        && params.palw_tb1_common_roles_active_at(daa)
        && params.palw_tb1_generation.is_some_and(|r| r.protected_key_intake)
}

fn before_expiry(daa: u64, service_end: u64, role_end: u64) -> bool {
    daa < service_end.min(role_end)
}

fn unavailable() -> io::Error {
    io::Error::other("inconsistent selected TB1 key intake history")
}

// The candidate's parent is the starting point. Edge one observes the
// result. Do not go behind it, even at a pruning boundary.
fn position(mut tip: Hash64, result: Hash64, mut read: impl FnMut(Hash64) -> io::Result<Hash64>) -> io::Result<Option<u8>> {
    if tip == Hash64::default() || result == Hash64::default() {
        return Err(unavailable());
    }
    if tip == result {
        return Ok(None);
    }
    let mut seen = [Hash64::default(); (LAST_EDGE - 1) as usize];
    for edge in 2..=LAST_EDGE {
        seen[usize::from(edge - 2)] = tip;
        tip = read(tip)?;
        if tip == Hash64::default() || seen.contains(&tip) {
            return Err(unavailable());
        }
        if tip == result {
            return Ok(Some(edge));
        }
    }
    Ok(None)
}

/// A half-restored selection is neither a vacant seat nor a usable original.
/// Shared by primary, detached owner, relay and the read-only committee view.
pub fn selected_binding(
    state: &PalwChainStateV2, assignment: Hash64, seat: u8,
) -> io::Result<Option<(crate::palw_tb1::common_keys::CommonDutyKeyBinding, Hash64, u64)>> {
    if seat >= 4 { return Err(unavailable()); }
    let key = state.tb1_common_duty_keys(assignment, seat)?;
    let point = state.tb1_common_key_point(assignment, seat)?;
    let Some((key, block, blue)) = paired(key, point)? else { return Ok(None) };
    if let Some(locked) = state.tb1_role_key_lock(assignment)?
        && !intent::matches(&key, &locked) {
        return Err(unavailable());
    }
    Ok(Some((key, block, blue)))
}

fn paired<T>(key: Option<T>, point: Option<(Hash64, u64)>) -> io::Result<Option<(T, Hash64, u64)>> {
    match (key, point) {
        (None, None) => Ok(None),
        (Some(key), Some((block, blue))) if block != Hash64::default() => Ok(Some((key, block, blue))),
        _ => Err(unavailable()),
    }
}

fn pending_mask(mut recorded: impl FnMut(u8) -> io::Result<bool>) -> io::Result<u8> {
    let mut mask = 0;
    for seat in 0..4u8 {
        if !recorded(seat)? {
            mask |= 1u8 << seat;
        }
    }
    Ok(mask)
}

/// Resolve against the exact selected state used for validation. Missing
/// history is a local error, never evidence that a signed Job broke the rule.
pub fn protected_at(params: &Params, state: &PalwChainStateV2, native: &dyn ConsensusApi, daa: u64) -> io::Result<Option<Hold>> {
    Ok(match window_at(params, state, native, daa)? {
        Some(Window::Active(hold)) => Some(hold),
        Some(Window::Elapsed(_)) | None => None,
    })
}

pub enum Window {
    Active(Hold),
    Elapsed(Hash64),
}

/// Expose exhaustion separately for the committee observer. It never
/// changes the consensus decision or extends an original window.
pub fn window_at(params: &Params, state: &PalwChainStateV2, native: &dyn ConsensusApi, daa: u64) -> io::Result<Option<Window>> {
    if !enabled(params, daa) {
        return Ok(None);
    }
    let Some(source @ RoleSource::Common(_)) = RoleSource::selected(state)? else { return Ok(None) };
    let round = source.round();
    let prior = source.plan_id();
    if daa >= source.schedule().deadline_exclusive_daa {
        return Ok(None);
    }
    let Some(elected) = state.tb1_common_role_assignment(round)? else { return Ok(None) };
    let assignment = elected.freeze;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(unavailable)?;
    // Use the same signed calendar and initial recovery vintage as derive().
    let Some(rules) = super::Rules::selected(params, state, &source, &freeze.terms, daa)? else {
        return Ok(None);
    };
    if freeze.round != round || elected.round != round || freeze.id() != assignment {
        return Err(unavailable());
    }
    let decision = state.tb1_generation_decision(assignment)?.ok_or_else(unavailable)?;
    if decision.rules != rules.id() || decision.predecessor != prior || decision.source != elected.block {
        return Err(unavailable());
    }
    if (1..=8).contains(&decision.refusal) {
        // A recorded refusal never acquires a slot on a later retry.
        return Ok(None);
    }
    if !decision.authorizes_successor(&rules, prior, elected.block) {
        return Err(unavailable());
    }
    let duty = state.tb1_common_service_duty(prior).map_err(io::Error::other)?.ok_or_else(unavailable)?;
    if !before_expiry(daa, duty.service_until_exclusive, source.schedule().deadline_exclusive_daa) {
        return Ok(None);
    }
    let tip = state.last_point().ok_or_else(unavailable)?.block;
    let Some(edge) = position(tip, elected.block, |id| {
        let header = native.get_header(id).map_err(io::Error::other)?;
        if header.hash != id || crate::hashing::header::hash(&header) != id {
            return Err(unavailable());
        }
        let parent = native.get_selected_parent_hash(id).map_err(io::Error::other)?;
        if !header.direct_parents().contains(&parent) {
            return Err(unavailable());
        }
        Ok(parent)
    })?
    else {
        // At the result itself the next edge is observation only. On any
        // later tip without a match in the bounded walk, all four protected
        // opportunities have elapsed. Do not grant another hold.
        return Ok((tip != elected.block).then_some(Window::Elapsed(assignment)));
    };
    let locked = state.tb1_role_key_lock(assignment)?.ok_or_else(unavailable)?;
    let pending = pending_mask(|seat| {
        let selected = &elected.seats[usize::from(seat)];
        match (state.tb1_common_key_point(assignment, seat)?, state.tb1_common_duty_keys(assignment, seat)?) {
            (None, None) => Ok(false),
            (Some((block, _)), Some(key))
                if block != Hash64::default()
                    && key.operator == selected.operator
                    && key.bond == selected.bond
                    && intent::matches(&key, &locked) =>
            {
                Ok(true)
            }
            _ => Err(unavailable()),
        }
    })?;
    Ok((pending != 0).then_some(Window::Active(Hold { assignment, edge, pending })))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }

    #[test]
    fn partial_history_is_never_permission_to_sign_or_relay() {
        assert_eq!(paired::<u8>(None, None).unwrap(), None);
        assert_eq!(paired(Some(2), Some((h(3), 7))).unwrap(), Some((2, h(3), 7)));
        assert!(paired::<u8>(None, Some((h(3), 7))).is_err());
        assert!(paired(Some(2), None).is_err());
        assert!(paired(Some(2), Some((Hash64::default(), 7))).is_err());
    }

    #[test]
    fn protected_capacity_counts_current_edge_once() {
        for (edge, left) in [(2, 4), (4, 2), (5, 1)] {
            assert_eq!(Hold { assignment: h(1), edge, pending: 7 }.remaining_edges(), left);
        }
    }

    #[test]
    fn selected_distance_is_bounded_and_recomputed_after_reorg() {
        for distance in 0..=7u8 {
            let mut left = distance;
            let found = position(h(1 + distance), h(1), |_| {
                left = left.checked_sub(1).expect("read behind result");
                Ok(h(1 + left))
            })
            .unwrap();
            assert_eq!(found, (1..=4).contains(&distance).then_some(distance + 1));
            assert_eq!(distance - left, distance.min(4));
        }
        assert_eq!(position(h(9), h(1), |_| Ok(h(1))).unwrap(), Some(2));
        assert_eq!(position(h(9), h(1), |id| Ok(if id == h(9) { h(8) } else { h(1) })).unwrap(), Some(3));
    }

    #[test]
    fn missing_or_cyclic_history_cannot_release_intake() {
        assert!(position(h(3), h(1), |_| Err(unavailable())).is_err());
        assert!(position(h(3), h(1), |id| Ok(if id == h(3) { h(2) } else { h(3) })).is_err());
        assert!(position(h(3), h(1), |_| Ok(Hash64::default())).is_err());
    }

    #[test]
    fn either_original_deadline_ends_protection_without_extending_the_other() {
        for (service, role) in [(20, 30), (30, 20), (20, 20)] {
            assert!(before_expiry(19, service, role));
            assert!(!before_expiry(20, service, role));
            assert!(!before_expiry(u64::MAX, service, role));
        }
    }

    #[test]
    fn partial_acceptance_and_undo_restore_exact_seats() {
        for recorded in [0u8, 5, 7, 15, 7, 11] {
            assert_eq!(pending_mask(|seat| Ok(recorded & (1 << seat) != 0)).unwrap(), 15 ^ recorded);
        }
        assert!(pending_mask(|seat| if seat == 3 { Err(unavailable()) } else { Ok(true) }).is_err());
    }
}
