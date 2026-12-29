//! RFC-0006. Scheduling a first recovery does not alter consensus fences.
//! A selected score is not elapsed time: different clocks advance independently.
use super::{CommonRecovery, Hash64, PalwChainStateV2, Params};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub from_daa: u64,
    pub deadline_exclusive_daa: u64,
    pub first_exchange_blue: u64,
    pub last_candidate_blue: u64,
    pub remaining_bindings: u64,
    pub spare_blue: u64,
    pub last_candidate_daa: u64,
    pub spare_daa: u64,
}

impl Window {
    fn check(
        from_daa: u64,
        deadline_exclusive_daa: u64,
        first_exchange_blue: u64,
        daa: u64,
        blue: u64,
        remaining_bindings: u64,
        visibility: u64,
    ) -> Result<Self, &'static str> {
        if daa < from_daa {
            return Err("recovery not active at selected position");
        }
        if daa >= deadline_exclusive_daa {
            return Err("recovery DAA window closed");
        }
        // The first exchange cutoff is exclusive. Blue can jump; spare positions
        // are an upper bound, never a guarantee of future inclusion.
        let last_candidate_blue = first_exchange_blue
            .checked_sub(1)
            .and_then(|n| n.checked_sub(remaining_bindings))
            .and_then(|n| n.checked_sub(visibility))
            .ok_or("no Blue positions for pending recovery actions")?;
        let spare_blue = last_candidate_blue.checked_sub(blue).ok_or("insufficient Blue positions for pending recovery actions")?;
        let last_candidate_daa = deadline_exclusive_daa - 1;
        Ok(Self {
            from_daa,
            deadline_exclusive_daa,
            first_exchange_blue,
            last_candidate_blue,
            remaining_bindings,
            spare_blue,
            last_candidate_daa,
            spare_daa: last_candidate_daa - daa,
        })
    }
}

impl CommonRecovery {
    /// This gate applies only to a release that explicitly adopts the
    /// new calendar. Previously accepted contracts replay with their own rules.
    pub(crate) fn check_activation_parent(&self, params: &Params, parent_daa: Option<u64>) -> Result<(), &'static str> {
        if !params.palw_tb1_generation.is_some_and(|r| r.requires_selected_activation(params)) {
            return Ok(());
        }
        let daa = parent_daa.ok_or("missing activation parent")?;
        if !self.parent_within_window(daa)
            || !params.palw_common_recovery_active_at(daa)
            || !params.palw_tb1_common_roles_active_at(daa)
        {
            return Err("recovery requires an active selected parent");
        }
        Ok(())
    }

    fn parent_within_window(&self, daa: u64) -> bool {
        (self.valid_from_daa..self.deadline_exclusive_daa).contains(&daa)
    }

    fn first_exchange_blue(&self) -> u64 {
        self.plan.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min().expect("three purposes")
    }

    /// The recovery carrier itself occupies the candidate slot. One selected
    /// child makes its acceptance visible before pending owner bindings.
    pub fn preview_window(&self, daa: u64, blue: u64) -> Result<Window, &'static str> {
        Window::check(
            self.valid_from_daa,
            self.deadline_exclusive_daa,
            self.first_exchange_blue(),
            daa,
            blue,
            self.seats.len() as u64,
            1,
        )
    }

    /// Only translate the two time axes. Keep each original duration, all
    /// seat and collateral terms, the predecessor and the stable anchor.
    pub fn shifted_unsigned(&self, daa_delta: u64, blue_delta: u64) -> Result<Self, &'static str> {
        if self.terms.next_schedule != Self::schedule(&self.plan) {
            return Err("recovery template schedule mismatch");
        }
        let mut next = self.clone();
        let shift = |n: u64| n.checked_add(daa_delta).ok_or("recovery DAA overflow");
        next.valid_from_daa = shift(self.valid_from_daa)?;
        next.deadline_exclusive_daa = shift(self.deadline_exclusive_daa)?;
        next.terms.service_from_daa = shift(self.terms.service_from_daa)?;
        next.terms.service_until_exclusive = shift(self.terms.service_until_exclusive)?;
        next.terms.evidence_until_exclusive = shift(self.terms.evidence_until_exclusive)?;
        for round in &mut next.plan.rounds {
            round.release_from_daa = shift(round.release_from_daa)?;
            round.deadline_exclusive_daa = shift(round.deadline_exclusive_daa)?;
            for cut in &mut round.vss_and_freeze_blue {
                *cut = cut.checked_add(blue_delta).ok_or("recovery Blue overflow")?;
            }
        }
        next.terms.next_schedule = Self::schedule(&next.plan);
        Ok(next)
    }

    pub(crate) fn translation_of(&self, template: &Self, max_daa: u64, max_blue: u64) -> bool {
        let Some(d) = self.valid_from_daa.checked_sub(template.valid_from_daa) else { return false };
        let Some(b) = self.first_exchange_blue().checked_sub(template.first_exchange_blue()) else { return false };
        d <= max_daa
            && b <= max_blue
            && template.shifted_unsigned(d, b).is_ok_and(|expected| expected.assignment() == self.assignment())
    }
}

/// A future DAA is only a feasibility projection for the predecessor quorum.
/// Payment and submission must use the *actual* selected parent, independently
/// of the candidate header. Call only after verifying the signed packet.
pub fn check_signed_parent(params: &Params, packet: &[u8], parent_daa: u64) -> Result<(), &'static str> {
    if !params.palw_tb1_generation.is_some_and(|r| r.requires_selected_activation(params)) {
        return Ok(());
    }
    let (domain, _) = super::review_body(packet, params)?;
    if domain != super::KEY_BOUND_DOMAIN {
        return Err("calendar requires a key-bound recovery");
    }
    let terms: CommonRecovery = borsh::from_slice(&packet[..super::BODY_LEN]).map_err(|_| "invalid recovery terms")?;
    terms.check_activation_parent(params, Some(parent_daa))
}

/// A bare parent has no evidence of a visibility child. A selected carriage
/// authenticates the parent's post-state with the child's header (op 243).
/// The RPC caller must independently check selection and pin the current sink.
#[derive(Clone, Copy)]
pub enum OwnerView<'a> {
    Local(&'a PalwChainStateV2),
    Carried(&'a crate::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, &'a crate::header::Header),
}

impl<'a> OwnerView<'a> {
    pub fn state(self) -> &'a PalwChainStateV2 {
        match self {
            Self::Local(state) => state,
            Self::Carried(view, _) => &view.state,
        }
    }

    pub fn check(self, params: &Params, assignment: Hash64, seat: u8) -> Result<Option<Window>, &'static str> {
        let position = match self {
            Self::Local(_) => Position::Parent,
            Self::Carried(view, child) => {
                let point = view.state.last_point().ok_or("missing carriage parent")?;
                if point.block != view.parent
                    || point.daa_score != view.parent_daa
                    || child.hash == point.block
                    || crate::hashing::header::hash(child) != child.hash
                    || !child.parents_by_level.get(0).is_some_and(|parents| parents.contains(&point.block))
                    || child.palw_state_root != view.committed_root
                    || crate::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&view.state, params) != view.committed_root
                {
                    return Err("binding carriage differs from its selected header");
                }
                Position::Visible(child.daa_score, child.blue_score)
            }
        };
        check_position(params, self.state(), assignment, seat, position)
    }
}

#[derive(Clone, Copy)]
enum Position {
    Parent,
    Visible(u64, u64),
    Candidate(u64, u64),
}

fn reservation_matches(at_receipt: bool, accepted: (u64, u64), parent: (u64, u64)) -> bool {
    if at_receipt {
        accepted == parent
    } else {
        accepted.0 <= parent.0 && accepted.1 < parent.1
    }
}

impl Position {
    fn clocks(self, parent: (u64, u64), at_receipt: bool, pending: u64) -> Result<(u64, u64, u64), &'static str> {
        if at_receipt && !matches!(self, Self::Visible(..)) {
            return Err("binding requires a selected recovery visibility child");
        }
        let (daa, blue) = match self {
            Self::Parent => return Ok((parent.0, parent.1, pending)),
            Self::Visible(d, b) | Self::Candidate(d, b) => (d, b),
        };
        if blue <= parent.1 || daa < parent.0 {
            return Err("stale binding template");
        }
        // A selected child only reveals acceptance. A future candidate can
        // carry one new binding, so only that candidate reduces the count.
        let remaining = if matches!(self, Self::Candidate(..)) {
            pending.checked_sub(1).ok_or("no pending binding")?
        } else {
            pending
        };
        Ok((daa, blue, remaining))
    }
}

/// Owner preflight. Existing signed recovery deadlines govern *its carrier*,
/// not later key transactions. These have their own service deadline.
pub fn binding_window(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    seat: u8,
    candidate: Option<(u64, u64)>,
) -> Result<Option<Window>, &'static str> {
    let position = candidate.map_or(Position::Parent, |(d, b)| Position::Candidate(d, b));
    check_position(params, state, assignment, seat, position)
}

fn check_position(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8, position: Position,
) -> Result<Option<Window>, &'static str> {
    if !params.uses_genesis_contract() && !params.is_paid_devnet() {
        return Ok(None);
    }
    let Some(receipt) = state.tb1_common_initial_recovery().map_err(|_| "invalid selected recovery")? else { return Ok(None) };
    let t = &receipt.terms;
    if t.assignment() != assignment {
        return Ok(None);
    }
    let point = state.last_point().ok_or("missing recovery parent")?;
    if t.genesis != params.genesis.hash
        || point.daa_score < t.valid_from_daa
        || !params.palw_common_recovery_active_at(point.daa_score)
        || !params.palw_tb1_common_roles_active_at(point.daa_score)
        || state.tb1_cohort_certificate(assignment).map_err(|_| "invalid recovery certificate")?.is_none()
        || usize::from(seat) >= t.seats.len()
    {
        return Err("recovery not accepted and funded at the selected parent");
    }
    let row = state.tb1_stage_reservation(assignment).map_err(|_| "invalid recovery reservation")?
        .ok_or("missing recovery reservation")?;
    if matches!(position, Position::Visible(..))
        && (row.assignment != assignment
            || !reservation_matches(
                receipt.block == point.block,
                (row.accepted_daa, row.accepted_blue),
                (point.daa_score, point.blue_score),
            ))
    {
        return Err("recovery reservation differs from the carried point");
    }
    if params.palw_tb1_generation.is_some_and(|r| r.requires_selected_activation(params)) {
        crate::palw_tb1::common_role::handover::generation::edge_contract::anchor::initial::selected(params, state, assignment)
            .map_err(|_| "signed initial recovery or selected reservation missing")?;
    }
    let mut remaining = 0;
    for i in 0..t.seats.len() as u8 {
        let key = state.tb1_common_duty_keys(assignment, i).map_err(|_| "invalid selected key")?;
        let accepted = state.tb1_common_key_point(assignment, i).map_err(|_| "invalid selected key position")?;
        if key.is_some() != accepted.is_some() {
            return Err("incomplete binding history");
        }
        if key.is_none() {
            remaining += 1;
        } else if i == seat {
            return Err("recovery seat already registered");
        }
    }
    let (daa, blue, remaining) = position.clocks((point.daa_score, point.blue_score), point.block == receipt.block, remaining)?;
    Window::check(t.valid_from_daa, t.terms.service_until_exclusive, t.first_exchange_blue(), daa, blue, remaining, 0).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservation_must_identify_the_recovery_point() {
        let accepted = (74, 94);
        assert!(reservation_matches(true, accepted, accepted));
        assert!(!reservation_matches(false, accepted, accepted));
        assert!(reservation_matches(false, accepted, (74, 95)));
        assert!(!reservation_matches(false, accepted, (73, 96)));
        assert!(!reservation_matches(true, accepted, (75, 94)));
        assert!(!reservation_matches(true, accepted, (74, 95)));
    }

    #[test]
    fn first_visible_child_is_not_a_binding_candidate() {
        let point = (74, 94);
        assert!(Position::Parent.clocks(point, true, 4).is_err());
        assert!(Position::Candidate(74, 95).clocks(point, true, 4).is_err());
        assert_eq!(Position::Visible(74, 95).clocks(point, true, 4), Ok((74, 95, 4)));
        assert_eq!(Position::Candidate(74, 96).clocks((74, 95), false, 4), Ok((74, 96, 3)));
        assert!(Position::Candidate(74, 96).clocks((74, 95), false, 0).is_err());
    }

    #[test]
    fn visibility_uses_both_child_clocks_without_a_free_seat() {
        let check = |d, b| {
            let (d, b, n) = Position::Visible(d, b).clocks((74, 93), true, 4)?;
            Window::check(70, 80, 100, d, b, n, 0)
        };
        assert_eq!(check(79, 95).unwrap().spare_blue, 0);
        for (d, b) in [(80, 94), (74, 96), (73, 94), (74, 93), (74, 92)] {
            assert!(check(d, b).is_err());
        }
    }

    #[test]
    fn only_bounded_translations_preserve_the_incident_and_durations() {
        let mut t: CommonRecovery = borsh::from_slice(&[0; super::super::BODY_LEN]).unwrap();
        t.valid_from_daa = 40;
        t.deadline_exclusive_daa = 60;
        t.terms.next_schedule = CommonRecovery::schedule(&t.plan);
        let shifted = t.shifted_unsigned(7, 15).unwrap();
        assert_eq!(shifted.deadline_exclusive_daa, 67);
        assert!(!shifted.parent_within_window(46));
        assert!(shifted.parent_within_window(47));
        assert!(shifted.parent_within_window(66));
        assert!(!shifted.parent_within_window(67));
        assert_eq!(shifted.plan.rounds[2].release_from_daa, 7);
        assert_eq!(shifted.first_exchange_blue(), 15);
        assert_ne!(t.assignment(), shifted.assignment());
        assert!(shifted.translation_of(&t, 7, 15));
        assert!(!shifted.translation_of(&t, 6, 15));
        assert!(!shifted.translation_of(&t, 7, 14));
        assert!(!t.translation_of(&shifted, 7, 15));
        let mut other = shifted.clone();
        other.terms.exposure_sompi += 1;
        assert!(!other.translation_of(&t, 7, 15));
        let mut changed = shifted.clone();
        changed.plan.rounds[1].vss_and_freeze_blue[1] += 1;
        changed.terms.next_schedule = CommonRecovery::schedule(&changed.plan);
        assert!(!changed.translation_of(&t, 7, 15));
        assert!(shifted.shifted_unsigned(u64::MAX, 0).is_err());
        assert!(shifted.shifted_unsigned(0, u64::MAX).is_err());
    }

    #[test]
    fn deadlines_are_independent_and_slots_count_only_pending_bindings() {
        let check = |d, b, n| Window::check(70, 80, 100, d, b, n, 1);
        assert!(check(69, 94, 4).is_err());
        assert_eq!(check(70, 94, 4).unwrap().spare_blue, 0);
        assert!(check(70, 95, 4).is_err());
        assert_eq!(check(79, 95, 3).unwrap().spare_daa, 0);
        assert!(check(80, 90, 1).is_err());
        assert!(Window::check(1, 2, 4, 1, 0, 4, 1).is_err());
        assert!(Window::check(1, 2, u64::MAX, 1, u64::MAX, 1, 0).is_err());
    }
}
