//! Local template preference only. No approximate cuts or synthetic clocks.
use kaspa_consensus_core::{
    Hash64, palw_clock_cursor_v1::PalwClockStepV1, palw_state_v2::PalwChainStateV2, palw_tb1::rebootstrap::RecoveryPlan,
};

/// Read only the selected, already accepted plan. In particular a pending
/// recovery in the mempool, an expired cohort and an incomplete successor
/// index cannot supply a replacement schedule.
pub(super) fn selected_plan(state: &PalwChainStateV2) -> Option<RecoveryPlan> {
    match state.tb1_current_common_handover().ok()? {
        Some(round) => {
            let receipt = state.tb1_common_handover(round).ok()??;
            (receipt.round() == round).then_some(receipt.plan)
        }
        None => Some(state.tb1_common_initial_recovery().ok()??.terms.plan),
    }
}

/// A cut that a child would land on is already safe. A cut at or below
/// the parent cannot be repaired by changing the next template.
pub(super) fn skipped_cut(plan: &RecoveryPlan, parent: u64, child: u64, daa: u64) -> Option<u64> {
    let exec = &plan.rounds[0];
    let mut first = None;
    for (i, round) in plan.rounds.iter().enumerate() {
        if daa >= round.release_from_daa || daa >= round.deadline_exclusive_daa {
            continue;
        }
        for (phase, &cut) in round.vss_and_freeze_blue.iter().enumerate() {
            // Both preparation transcripts must feed JointReady before
            // EXEC release and strictly before the EXEC close.
            if i < 2 && phase < 5 && (daa >= exec.release_from_daa || parent >= exec.vss_and_freeze_blue[5]) {
                continue;
            }
            if parent < cut && cut < child {
                first = Some(first.map_or(cut, |old: u64| old.min(cut)));
            }
        }
    }
    first
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Step {
    pub sink: Hash64,
    pub blue: u64,
    pub daa: u64,
    pub clock: PalwClockStepV1,
}

impl Step {
    pub(super) fn preserves(self, full: Step, parent: u64, cut: u64) -> bool {
        self.sink == full.sink
            && self.daa == full.daa
            && self.clock == full.clock
            && parent.checked_add(1) == Some(self.blue)
            && self.blue <= cut
            && cut < full.blue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound;

    fn plan() -> RecoveryPlan {
        let round = |start, release| RecoveryRound {
            vss_and_freeze_blue: [start, start + 10, start + 20, start + 30, start + 40, start + 50],
            release_from_daa: release,
            deadline_exclusive_daa: release + 10,
            freeze_policy: Hash64::from_u64_word(1),
        };
        RecoveryPlan {
            suite: Hash64::from_u64_word(2),
            roster: Hash64::from_u64_word(3),
            rounds: [round(110, 60), round(100, 80), round(200, 120)],
        }
    }

    #[test]
    fn exact_arrivals_are_kept_and_only_strict_crossings_are_deferred() {
        let plan = plan();
        for round in &plan.rounds {
            for &cut in &round.vss_and_freeze_blue {
                assert_eq!(skipped_cut(&plan, cut - 1, cut, 40), None);
                assert_eq!(skipped_cut(&plan, cut - 1, cut + 1, 40), Some(cut));
                assert_eq!(skipped_cut(&plan, cut, cut + 1, 40), None);
            }
        }
        assert_eq!(skipped_cut(&plan, 99, 145, 40), Some(100));
        assert_eq!(skipped_cut(&plan, 251, u64::MAX, 40), None);
    }

    #[test]
    fn joint_preparation_ends_at_exec_release_but_role_has_its_own_clock() {
        let plan = plan();
        assert_eq!(skipped_cut(&plan, 99, 101, 59), Some(100));
        assert_eq!(skipped_cut(&plan, 99, 101, 60), None);
        assert_eq!(skipped_cut(&plan, 149, 151, 65), Some(150));
        assert_eq!(skipped_cut(&plan, 149, 151, 80), None);
        assert_eq!(skipped_cut(&plan, 249, 251, 119), Some(250));
        assert_eq!(skipped_cut(&plan, 249, 251, 120), None);
    }

    #[test]
    fn a_narrower_view_cannot_move_the_sink_daa_or_clock_grant() {
        let full = Step { sink: Hash64::from_u64_word(1), blue: 103, daa: 42, clock: Default::default() };
        let one = Step { blue: 100, ..full };
        assert!(one.preserves(full, 99, 100));
        for other in [
            Step { sink: Hash64::default(), ..one },
            Step { blue: 101, ..one },
            Step { daa: 41, ..one },
            Step { clock: PalwClockStepV1 { granted: true, ..one.clock }, ..one },
            Step { clock: PalwClockStepV1 { attempt_ticks: true, ..one.clock }, ..one },
        ] {
            assert!(!other.preserves(full, 99, 100));
        }
        assert!(!one.preserves(full, u64::MAX, 100));
        assert!(!one.preserves(full, 99, 103));
    }
}
