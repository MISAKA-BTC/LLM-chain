//! Local fee policy only. Never use this test to discard historical packets.
use crate::palw_tb1::rebootstrap::{RecoveryPlan, RecoveryPurpose};

/// A VSS or Ready packet still needs a later selected block for preparation.
/// DAA may stay flat between children. Only Blue must strictly increase.
pub fn can_fund_public_phase(plan: &RecoveryPlan, purpose: RecoveryPurpose, phase: usize, (blue, daa): (u64, u64)) -> bool {
    let round = &plan.rounds[purpose.ordinal() as usize];
    let scores = &round.vss_and_freeze_blue;
    if phase >= 4 || blue <= scores[phase] || blue > scores[phase + 1] || daa >= round.release_from_daa {
        return false;
    }
    if purpose == RecoveryPurpose::Role {
        return blue < scores[5];
    }
    // Both cuts must be ancestors of joint PREPARED, strictly before EXEC freeze.
    let [exec, panel, _] = &plan.rounds;
    let ready = exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4]);
    daa < exec.release_from_daa && exec.vss_and_freeze_blue[5].saturating_sub(ready) >= 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hash64, palw_tb1::rebootstrap::RecoveryRound};

    fn plan() -> RecoveryPlan {
        let round = |ready, freeze, release| RecoveryRound {
            vss_and_freeze_blue: [10, 20, 30, 40, ready, freeze],
            release_from_daa: release,
            deadline_exclusive_daa: release + 10,
            freeze_policy: Hash64::default(),
        };
        RecoveryPlan {
            suite: Hash64::default(),
            roster: Hash64::default(),
            rounds: [round(50, 54, 100), round(52, 60, 110), round(55, 65, 120)],
        }
    }

    #[test]
    fn public_fee_uses_candidate_blue_and_signed_release() {
        let plan = plan();
        for purpose in RecoveryPurpose::ORDERED {
            let scores = plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
            let release = if purpose == RecoveryPurpose::Role { 120 } else { 100 };
            for phase in 0..4 {
                let eligible = |blue, daa| can_fund_public_phase(&plan, purpose, phase, (blue, daa));
                assert!(!eligible(scores[phase], release - 1));
                assert!(eligible(scores[phase] + 1, release - 1));
                assert!(eligible(scores[phase + 1], release - 1));
                assert!(!eligible(scores[phase + 1] + 1, release - 1));
                assert!(!eligible(scores[phase + 1], release));
            }
            assert!(!can_fund_public_phase(&plan, purpose, usize::MAX, (41, 99)));
        }
    }

    #[test]
    fn panel_needs_joint_room_but_role_keeps_its_own_clock() {
        let mut plan = plan();
        assert!(can_fund_public_phase(&plan, RecoveryPurpose::Panel, 3, (52, 99)));
        plan.rounds[0].vss_and_freeze_blue[5] = 53;
        assert!(!can_fund_public_phase(&plan, RecoveryPurpose::Exec, 0, (20, 99)));
        assert!(!can_fund_public_phase(&plan, RecoveryPurpose::Panel, 3, (52, 99)));
        assert!(can_fund_public_phase(&plan, RecoveryPurpose::Role, 3, (55, 100)));
        plan.rounds[1].vss_and_freeze_blue[4] = u64::MAX;
        assert!(!can_fund_public_phase(&plan, RecoveryPurpose::Panel, 3, (u64::MAX, 99)));
    }
}
