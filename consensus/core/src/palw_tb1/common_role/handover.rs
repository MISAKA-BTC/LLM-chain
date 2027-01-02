//! An independently selected successor opens the schedule precommitted by its predecessor.
//! The ROLE policy is derived after opening; the committed template does not contain
//! future roster commitments or nested hashes of infinitely many successor templates.
use super::{CommonRoleSeat, CommonRoleTerms, RoleSource, digest};
use crate::{
    Hash64,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::rebootstrap::{RecoveryPlan, RecoveryPurpose, RecoveryRound},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub mod authorization;
pub mod conditional;
pub mod generation;
pub mod restart;

pub const TAG: &[u8; 8] = b"TB1CHO01";
pub const RECORD: &[u8] = b"TB1/common-handover/v1/";
pub const CURRENT: &[u8] = b"TB1/common-handover-current/v1";

#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct ScheduleOpening {
    pub rounds: [RecoveryRound; 3],
    pub blue_stride: u64,
    pub daa_stride: u64,
}

impl ScheduleOpening {
    fn has_activation_lead(&self, blue: u64, daa: u64) -> bool {
        self.rounds.iter().all(|r| r.vss_and_freeze_blue[0].saturating_sub(blue) >= 2 && daa < r.release_from_daa)
    }

    /// A pending V4 lease and CHO cannot share their lifecycle carrier.
    /// Even if DAA stays constant H must be at least one selected Blue later.
    pub(crate) fn can_follow_lease(&self, lease_blue: u64, first_daa: u64) -> bool {
        lease_blue.checked_add(1).is_some_and(|blue| self.has_activation_lead(blue, first_daa))
    }

    pub fn commitment(&self) -> Hash64 {
        digest(b"MISAKA/TB1/common-role/rolling-schedule/v1", &borsh::to_vec(self).expect("fixed-size schedule"))
    }

    pub fn next(&self) -> Option<Self> {
        if self.blue_stride == 0 {
            return None;
        }
        let mut next = self.clone();
        for round in &mut next.rounds {
            for cut in &mut round.vss_and_freeze_blue {
                *cut = cut.checked_add(self.blue_stride)?;
            }
            round.release_from_daa = round.release_from_daa.checked_add(self.daa_stride)?;
            round.deadline_exclusive_daa = round.deadline_exclusive_daa.checked_add(self.daa_stride)?;
        }
        Some(next)
    }

    pub fn successor(&self, terms: &CommonRoleTerms) -> Option<(Self, CommonRoleTerms)> {
        let next = self.next()?;
        let next_start = terms.service_from_daa.checked_add(self.daa_stride)?;
        if terms.next_schedule != self.commitment()
            || self.rounds[2].freeze_policy != Hash64::default()
            || terms.service_until_exclusive > next_start
            || self.daa_stride == 0
            || self.blue_stride == 0
            || self
                .rounds
                .iter()
                .any(|r| r.release_from_daa <= terms.service_from_daa || r.deadline_exclusive_daa > terms.service_until_exclusive)
            || self.rounds.iter().map(|r| r.vss_and_freeze_blue[5]).max()?
                >= next.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min()?
        {
            return None;
        }
        let next_terms = CommonRoleTerms {
            next_schedule: next.commitment(),
            service_from_daa: next_start,
            service_until_exclusive: terms.service_until_exclusive.checked_add(self.daa_stride)?,
            evidence_until_exclusive: terms.evidence_until_exclusive.checked_add(self.daa_stride)?,
            ..terms.clone()
        };
        Some((next, next_terms))
    }

    pub(crate) fn plan(&self, terms: &CommonRoleTerms, seats: &[CommonRoleSeat; 4]) -> Option<RecoveryPlan> {
        let (_, next_terms) = self.successor(terms)?;
        let mut rounds = self.rounds.clone();
        rounds[2].freeze_policy = next_terms.policy_root();
        let roster = digest(b"MISAKA/TB1/common-role/selected-roster/v1", &borsh::to_vec(seats).ok()?);
        let plan = RecoveryPlan { suite: terms.next_suite, roster, rounds };
        plan.commitments().ok()?;
        Some(plan)
    }

    /// A KEY06 opening becomes eligible only after all four selected owners and
    /// workers have accepted its exact contract. The predecessor certificate
    /// separately authenticates this plan before handover activation.
    pub(crate) fn selected_plan(
        &self,
        state: &PalwChainStateV2,
        assignment: Hash64,
        terms: &CommonRoleTerms,
        seats: &[CommonRoleSeat; 4],
    ) -> io::Result<Option<RecoveryPlan>> {
        if let Some(decision) = state.tb1_generation_decision(assignment)? {
            if decision.rules != terms.next_schedule
                || state.tb1_successor_schedule(assignment)?.is_some()
                || borsh::to_vec(decision.opening()?)? != borsh::to_vec(self)?
            {
                return Ok(None);
            }
            return Ok(generation::plan(self, terms, seats));
        }
        Ok(self.terms_for_assignment(state, assignment, terms)?.and_then(|selected| self.plan(&selected, seats)))
    }

    /// The next generation has no opening until its own ROLE result is accepted.
    pub fn following_terms(
        &self,
        state: &PalwChainStateV2,
        assignment: Hash64,
        terms: &CommonRoleTerms,
    ) -> io::Result<Option<CommonRoleTerms>> {
        if let Some(decision) = state.tb1_generation_decision(assignment)? {
            // A historical decision can survive many rotations. A restart must
            // resume the selected handover, never an earlier retained opening.
            use super::super::vss_public::successor_ready::common_round_ref;
            let round = common_round_ref(assignment, RecoveryPurpose::Role);
            let source = common_round_ref(decision.predecessor, RecoveryPurpose::Role);
            let expected = borsh::to_vec(self)?;
            if state.tb1_current_common_handover()? != Some(round)
                || decision.rules != terms.next_schedule
                || state.tb1_successor_schedule(assignment)?.is_some()
                || borsh::to_vec(decision.opening()?)? != expected
            {
                return Ok(None);
            }
            let Some(receipt) = state.tb1_common_handover(round)? else { return Ok(None) };
            let Some(selected) = state.tb1_common_role_assignment(source)? else { return Ok(None) };
            let Some(next) = generation::next_terms(terms) else { return Ok(None) };
            if receipt.assignment != assignment
                || receipt.source_round != source
                || selected.round != source
                || selected.freeze != assignment
                || selected.block != decision.source
                || receipt.seats != selected.seats
                || receipt.plan.suite != terms.next_suite
                || receipt.plan.rounds[2].freeze_policy != next.policy_root()
                || borsh::to_vec(&receipt.opening)? != expected
            {
                return Ok(None);
            }
            return Ok(Some(next));
        }
        Ok(self.successor_for_assignment(state, assignment, terms)?.map(|(_, terms)| terms))
    }

    /// Derive the next ROLE contract from the actual authenticated opening,
    /// including a KEY06 schedule selected by this assignment.
    pub fn successor_for_assignment(
        &self,
        state: &PalwChainStateV2,
        assignment: Hash64,
        terms: &CommonRoleTerms,
    ) -> io::Result<Option<(Self, CommonRoleTerms)>> {
        Ok(self.terms_for_assignment(state, assignment, terms)?.and_then(|selected| self.successor(&selected)))
    }

    fn terms_for_assignment(
        &self,
        state: &PalwChainStateV2,
        assignment: Hash64,
        terms: &CommonRoleTerms,
    ) -> io::Result<Option<CommonRoleTerms>> {
        let mut selected = terms.clone();
        if let Some(enrolled) = state.tb1_successor_schedule(assignment)? {
            if borsh::to_vec(&enrolled)? != borsh::to_vec(self)? || state.tb1_unanimous_event_intent(assignment)?.is_none() {
                return Ok(None);
            }
            selected.next_schedule = self.commitment();
        }
        Ok(Some(selected))
    }
}

/// An isolated profile opens the first successor schedule committed by the
/// initial recovery. Later openings come from selected handover receipts.
#[cfg(feature = "private-integration-config")]
#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub(crate) struct CourtSchedule {
    pub first_terms: CommonRoleTerms,
    pub first_opening: ScheduleOpening,
    pub protected_successors: u8,
}

#[cfg(feature = "private-integration-config")]
impl CourtSchedule {
    pub const BYTES: usize = 1 + (2 * 64 + 4 * 8 + 4) + (3 * (8 * 8 + 64) + 2 * 8);

    pub fn valid(&self) -> bool {
        (1..=16).contains(&self.protected_successors) && self.first_opening.successor(&self.first_terms).is_some()
    }

    pub fn close_bound(&self, state: &PalwChainStateV2, blue: u64, daa: u64, step: u64) -> io::Result<Option<u64>> {
        let mut proposed = None;
        let opening = if let Some(round) = state.tb1_current_common_handover()? {
            if let Some(selected) = state.tb1_common_role_assignment(round)? {
                proposed = state.tb1_successor_schedule(selected.freeze)?;
            }
            let handover = state
                .tb1_common_handover(round)?
                .filter(|receipt| receipt.round() == round)
                .ok_or_else(|| io::Error::other("missing selected Court schedule handover"))?;
            handover.opening.next().ok_or_else(|| io::Error::other("TB1 schedule exhausted"))?
        } else {
            let recovery = state
                .tb1_common_initial_recovery()?
                .ok_or_else(|| io::Error::other("missing selected first cohort for Court schedule"))?;
            if recovery.terms.plan.rounds[2].freeze_policy != self.first_terms.policy_root() {
                return Err(io::Error::other("initial Court schedule differs from signed ROLE terms"));
            }
            self.first_opening.clone()
        };
        let original = self.bound_from(opening, blue, daa, step)?;
        // An accepted KEY06 row is immutable while the remaining owners and
        // predecessor quorum decide. Preserve both forecasts during enrollment.
        let proposed = proposed.map(|opening| self.bound_from(opening, blue, daa, step)).transpose()?.flatten();
        Ok(original.max(proposed))
    }

    fn bound_from(&self, mut opening: ScheduleOpening, blue: u64, daa: u64, step: u64) -> io::Result<Option<u64>> {
        let mut last = None;
        for generation in 0..self.protected_successors {
            last = last.max(
                opening.rounds[..2]
                    .iter()
                    .filter_map(|round| {
                        super::super::stage_capacity::mining_close_daa_bound(
                            blue,
                            daa,
                            step,
                            round.vss_and_freeze_blue[5],
                            round.release_from_daa,
                        )
                    })
                    .max(),
            );
            if generation + 1 < self.protected_successors {
                opening = opening.next().ok_or_else(|| io::Error::other("TB1 schedule exhausted"))?;
            }
        }
        Ok(last)
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Handover {
    pub epoch_number: u64,
    pub block: Hash64,
    pub parent: Hash64,
    pub source_round: Hash64,
    pub assignment: Hash64,
    pub plan: RecoveryPlan,
    pub seats: [CommonRoleSeat; 4],
    pub opening: ScheduleOpening,
}

impl Handover {
    pub fn round(&self) -> Hash64 {
        super::super::vss_public::successor_ready::common_round_ref(self.assignment, RecoveryPurpose::Role)
    }

    pub fn open(
        state: &PalwChainStateV2,
        block: Hash64,
        parent: Hash64,
        blue: u64,
        daa: u64,
        payload: &[u8],
    ) -> io::Result<Option<Self>> {
        let Some((round, body)) = payload.strip_prefix(TAG).and_then(|p| p.split_first_chunk::<64>()) else { return Ok(None) };
        let source_round = Hash64::from_bytes(*round);
        let Ok(schedule) = borsh::from_slice::<ScheduleOpening>(body) else { return Ok(None) };
        let Some(source) = RoleSource::selected(state)? else { return Ok(None) };
        if source.round() != source_round {
            return Ok(None);
        }
        // Outstanding old EXEC/PANEL/ROLE publication windows retain their original owner.
        let old_end = match &source {
            RoleSource::Legacy(r) => &r.plan,
            RoleSource::Common(e) => &e.plan,
        }
        .rounds
        .iter()
        .map(|r| r.deadline_exclusive_daa)
        .max()
        .unwrap();
        let Some(freeze) = state.tb1_common_role_freeze(source_round)? else { return Ok(None) };
        let Some(selected) = state.tb1_common_role_assignment(source_round)? else { return Ok(None) };
        if selected.round != source_round
            || selected.freeze != freeze.id()
            || daa < old_end
            || daa < freeze.terms.service_from_daa
            || daa >= freeze.terms.service_until_exclusive
            || !schedule.has_activation_lead(blue, daa)
        {
            return Ok(None);
        }
        let Some(plan) = schedule.selected_plan(state, selected.freeze, &freeze.terms, &selected.seats)? else { return Ok(None) };
        // All four selected signers must have established custody before activation.
        let Some(duty) = state.tb1_common_service_duty(selected.freeze).map_err(io::Error::other)? else { return Ok(None) };
        for (i, seat) in selected.seats.iter().enumerate() {
            let Some(key) = state.tb1_common_duty_keys(selected.freeze, i as u8)? else { return Ok(None) };
            if key.assignment != selected.freeze
                || key.seat != i as u8
                || key.operator != seat.operator
                || key.bond != seat.bond
                || duty.seats[i] != (seat.operator, seat.bond)
            {
                return Ok(None);
            }
        }
        let Some(epoch_number) = source.epoch_number().checked_add(1) else { return Ok(None) };
        let receipt = Self {
            epoch_number,
            block,
            parent,
            source_round,
            assignment: selected.freeze,
            plan,
            seats: selected.seats,
            opening: schedule,
        };
        Ok(state.tb1_common_handover(receipt.round())?.is_none().then_some(receipt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening() -> ScheduleOpening {
        let row = RecoveryRound {
            vss_and_freeze_blue: [10, 11, 12, 13, 14, 18],
            release_from_daa: 51,
            deadline_exclusive_daa: 54,
            freeze_policy: Hash64::from_bytes([7; 64]),
        };
        let mut rounds = [row.clone(), row.clone(), row];
        rounds[1].freeze_policy = crate::palw_tb1::panel_reply_carrier::replay_policy_id(1);
        rounds[1].vss_and_freeze_blue[5] = 19;
        rounds[1].release_from_daa = 52;
        rounds[2].freeze_policy = Hash64::default();
        ScheduleOpening { rounds, blue_stride: 20, daa_stride: 10 }
    }

    #[test]
    fn certified_carrier_leaves_a_distinct_handover_before_every_exchange() {
        let mut schedule = opening();
        assert!(schedule.has_activation_lead(8, 50));
        assert!(schedule.can_follow_lease(7, 50));
        assert!(!schedule.can_follow_lease(8, 50));
        assert!(!schedule.can_follow_lease(11, 50));
        assert!(!schedule.can_follow_lease(7, 51));
        assert!(!schedule.can_follow_lease(u64::MAX, 50));
        schedule.rounds[1].vss_and_freeze_blue[0] = 9;
        assert!(!schedule.can_follow_lease(7, 50));
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn court_bound_covers_only_the_committed_successors_and_both_mining_rounds() {
        let first_opening = opening();
        let first_terms = CommonRoleTerms {
            next_suite: Hash64::from_bytes([3; 64]),
            next_schedule: first_opening.commitment(),
            service_from_daa: 50,
            service_until_exclusive: 57,
            evidence_until_exclusive: 75,
            exposure_sompi: 135,
            max_candidates: 10,
        };
        let profile = CourtSchedule { first_terms, first_opening, protected_successors: 2 };
        assert!(profile.valid());
        assert_eq!(borsh::to_vec(&profile).unwrap().len(), CourtSchedule::BYTES);
        assert_eq!(profile.bound_from(profile.first_opening.clone(), 3, 30, 10).unwrap(), Some(61));
        assert_eq!(profile.bound_from(profile.first_opening.clone(), 39, 30, 10).unwrap(), None);
        assert_eq!(profile.bound_from(profile.first_opening.clone(), 3, 62, 10).unwrap(), None);
        assert!(!CourtSchedule { protected_successors: 0, ..profile.clone() }.valid());
        let mut different = profile;
        different.first_opening.rounds[0].release_from_daa += 1;
        assert!(!different.valid());
    }

    #[test]
    fn selected_schedule_preserves_original_upper_bounds_and_predecessor_terms() {
        let original = opening();
        let terms = CommonRoleTerms {
            next_suite: Hash64::from_bytes([3; 64]),
            next_schedule: original.commitment(),
            service_from_daa: 50,
            service_until_exclusive: 57,
            evidence_until_exclusive: 75,
            exposure_sompi: 135,
            max_candidates: 10,
        };
        let unchanged = borsh::to_vec(&terms).unwrap();
        let mut proposed = original.clone();
        for round in &mut proposed.rounds {
            for cut in &mut round.vss_and_freeze_blue {
                *cut += 2;
            }
            round.release_from_daa += 1;
        }
        let validate = |opening: &ScheduleOpening| crate::palw_tb1::split_contract::proposed_role_terms(&original, opening, &terms);
        let effective = validate(&proposed).unwrap();
        assert_eq!(effective.next_schedule, proposed.commitment());
        assert_eq!(borsh::to_vec(&terms).unwrap(), unchanged);
        assert!(original.successor(&terms).is_some());
        assert!(proposed.successor(&terms).is_none());
        assert!(proposed.successor(&effective).is_some());
        for purpose in 0..3 {
            let mut changed = proposed.clone();
            changed.rounds[purpose].deadline_exclusive_daa += 1;
            assert!(validate(&changed).is_err());
            changed = proposed.clone();
            changed.rounds[purpose].release_from_daa = terms.service_from_daa;
            assert!(validate(&changed).is_err());
            changed = proposed.clone();
            changed.rounds[purpose].vss_and_freeze_blue[1] = changed.rounds[purpose].vss_and_freeze_blue[0];
            assert!(validate(&changed).is_err());
            changed = proposed.clone();
            changed.rounds[purpose].freeze_policy = Hash64::from_u64_word(99);
            assert!(validate(&changed).is_err());
        }
        let mut changed = proposed.clone();
        changed.blue_stride += 1;
        assert!(validate(&changed).is_err());
        changed = proposed;
        changed.daa_stride += 1;
        assert!(validate(&changed).is_err());
    }

    #[test]
    fn later_terms_advance_only_the_precommitted_intervals() {
        let first = opening();
        assert_eq!(borsh::to_vec(&first).unwrap().len(), 400);
        let terms = CommonRoleTerms {
            next_suite: Hash64::from_bytes([3; 64]),
            next_schedule: first.commitment(),
            service_from_daa: 50,
            service_until_exclusive: 57,
            evidence_until_exclusive: 75,
            exposure_sompi: 135,
            max_candidates: 10,
        };
        let (next, next_terms) = first.successor(&terms).unwrap();
        assert_eq!(next.rounds[0].vss_and_freeze_blue, [30, 31, 32, 33, 34, 38]);
        assert_eq!(next.rounds[0].deadline_exclusive_daa, 64);
        assert_eq!(next_terms.next_schedule, next.commitment());
        assert_eq!(next_terms.service_from_daa, 60);
        assert_eq!(next_terms.evidence_until_exclusive, 85);
        assert_eq!(next_terms.exposure_sompi, 135);
        assert_eq!(next_terms.max_candidates, 10);
        assert_ne!(terms.policy_root(), next_terms.policy_root());
        assert!(next.successor(&terms).is_none());
        assert!(next.successor(&next_terms).is_some());
        let mut invalid = first.clone();
        invalid.daa_stride = 1;
        assert!(invalid.successor(&CommonRoleTerms { next_schedule: invalid.commitment(), ..terms.clone() }).is_none());
        invalid.daa_stride = u64::MAX;
        assert!(invalid.successor(&CommonRoleTerms { next_schedule: invalid.commitment(), ..terms }).is_none());
    }
}
