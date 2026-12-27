//! Local choice for the single optional SCHEDULE marker. No publication,
//! reservation or eligibility is inferred from a place in this queue.
use super::{PublicationTiming, SchedulePlan, SchedulePolicy};
use crate::{Hash64, palw_state_v2::PalwChainStateV2, palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1};
use std::io;

#[derive(Clone, Copy)]
struct Opportunity {
    control: u64,
    clock: u64,
    next: Option<(u64, u64)>,
    lead: u64,
}

impl Opportunity {
    fn open(policy: &SchedulePolicy, elapsed: u64, closed: Option<u64>) -> Option<Self> {
        let control = policy.control_slot(elapsed)?;
        if control <= closed? {
            return None;
        }
        // Control validation requires the header to open an EXEC slot
        // beyond the next control. Use that same minimum timestamp, not
        // control+1, when estimating whether a later opportunity can fit.
        let next = policy.next_publication_turn(control, elapsed);
        Some(Self { control, clock: elapsed / UAI1_CARRIER_SLOT_MS_V1, next, lead: policy.publication_lead_slots })
    }

    // The next protected slot is only an optimistic lower bound. In
    // particular it does not predict a Blue increment or a wall time.
    fn rank(self, freeze: u64, first: u64, end_blue: u64) -> Option<(bool, u64, u64)> {
        let admits = |(control, clock)| {
            PublicationTiming { freeze_signed_slot: freeze, publication_signed_slot: control, publication_clock_slot: clock }
                .admits(first, self.lead)
        };
        if !admits((self.control, self.clock)) {
            return None;
        }
        Some((self.next.is_some_and(admits), end_blue, first))
    }
}

impl SchedulePolicy {
    // The freeze carrier's *own* timestamp sets the minimum elapsed
    // time at its child. A run of protected slots can close several
    // indices at once before that child can publish.
    fn next_publication_turn(&self, control: u64, elapsed: u64) -> Option<(u64, u64)> {
        let stamp = self.next_control_timestamp(control)?;
        let floor = self.rate_clock.fold_elapsed_ms(Some(elapsed), stamp)?;
        Some((self.control_slot(floor)?, floor / UAI1_CARRIER_SLOT_MS_V1))
    }

    /// Local lower bound for an unsigned TX reservation. No authority
    /// to freeze, publish or consume is inferred from a positive answer.
    /// A later actual timestamp, Blue jump or missing votes may still
    /// prevent publication. The historical acceptance rules are unchanged.
    pub fn reservation_lead_fits(&self, control: u64, elapsed_ms: u64, first: u64) -> bool {
        if self.exec_slot(control) || first <= elapsed_ms / UAI1_CARRIER_SLOT_MS_V1 {
            return false;
        }
        let Some((signed, clock)) = self.next_publication_turn(control, elapsed_ms) else { return false };
        PublicationTiming { freeze_signed_slot: control, publication_signed_slot: signed, publication_clock_slot: clock }
            .admits(first, self.publication_lead_slots)
    }

    /// Input order is the bounded (generation, round) order from read_all.
    /// Keep only indices, not copies of enrolled rosters and signatures.
    /// A missing cut is normal before qualification. An unreadable row
    /// must never be interpreted as a valid alternative opening.
    pub fn publication_order(
        &self,
        plans: &[SchedulePlan],
        state: &PalwChainStateV2,
        parent: Hash64,
        elapsed_ms: u64,
        blue: u64,
        daa: u64,
    ) -> io::Result<Vec<usize>> {
        let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
        if plans.len() > self.max_plan_entries as usize || state.last_point().is_none_or(|point| point.block != parent) {
            return Err(invalid("SCHEDULE publication plans exceed limit or differ from parent"));
        }
        let Some(turn) = Opportunity::open(self, elapsed_ms, state.exec_slot_cursor()) else { return Ok(Vec::new()) };
        let mut queue = Vec::new();
        for (index, plan) in plans.iter().enumerate() {
            let timing = plan.timing();
            if !(timing.release_from..timing.deadline_exclusive).contains(&blue) || daa >= plan.evidence_until_exclusive_daa() {
                continue;
            }
            let round = plan.round();
            let Some((block, freeze)) = state.pending_schedule_freeze(round.generation, round.round)? else { continue };
            if block == parent || state.schedule_certificate_block(round.generation, round.round)?.is_some() {
                continue;
            }
            let Some(cut) = state.schedule_cut(round.round_ref())? else { continue };
            if cut.freeze != block
                || cut.anchor != self.plan_anchor
                || cut.assignment != plan.assignment()
                || (cut.generation, cut.round) != (round.generation, round.round)
                || cut.evidence_end != plan.evidence_until_exclusive_daa()
                || (cut.release_from, cut.release_end) != (timing.release_from, timing.deadline_exclusive)
            {
                return Err(invalid("SCHEDULE publication qualification differs from selected plan"));
            }
            if let Some(priority) = turn.rank(cut.freeze_slot, freeze.first_slot, timing.deadline_exclusive) {
                queue.push((priority, index));
            }
        }
        queue.sort_unstable();
        Ok(queue.into_iter().map(|(_, index)| index).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turn() -> Opportunity {
        Opportunity { control: 11, clock: 12, next: Some((13, 14)), lead: 3 }
    }

    #[test]
    fn next_turn_counts_the_required_exec_slot_after_control() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy {
            exec_slot_mask: 0x5555_5555_5555_5555,
            publication_lead_slots: 3,
            permit_lifetime_slots: 2,
            ..activation.schedule
        };
        let t = Opportunity::open(&policy, 12_999, Some(10)).unwrap();
        assert_eq!(t.next, Some((13, 14)));
        assert_eq!(t.rank(9, 16, 22), Some((false, 22, 16)));
        assert_eq!(t.rank(9, 17, 22), Some((true, 22, 17)));
        assert!(Opportunity::open(&policy, 12_999, Some(11)).is_none());
        assert!(Opportunity::open(&policy, 12_999, None).is_none());
    }

    #[test]
    fn reservation_requires_a_distinct_publishable_turn_after_freeze() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let mut policy = SchedulePolicy {
            exec_slot_mask: (1 << 9) | (1 << 10) | (1 << 11) | (1 << 14),
            publication_lead_slots: 2,
            permit_lifetime_slots: 4,
            ..activation.schedule
        };
        // At 11.999 the freeze signs at 8. Controls 12 and 13
        // precede the first eligible work slot at 14.
        assert_eq!(policy.next_publication_turn(8, 11_999), Some((13, 14)));
        assert!(!policy.reservation_lead_fits(8, 11_999, 15));
        assert!(policy.reservation_lead_fits(8, 11_999, 16));
        assert!(!policy.reservation_lead_fits(9, 11_999, 16));
        policy.publication_lead_slots = 0;
        assert!(!policy.reservation_lead_fits(8, 11_999, 13));
        assert!(policy.reservation_lead_fits(8, 11_999, 14));
        policy.publication_lead_slots = u64::MAX;
        assert!(!policy.reservation_lead_fits(8, 11_999, u64::MAX));
    }

    #[test]
    fn long_exec_run_needs_a_second_control_across_the_mask_boundary() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let mut policy = SchedulePolicy {
            exec_slot_mask: !1u64,
            permit_lifetime_slots: 64,
            publication_lead_slots: 2,
            ..activation.schedule
        };
        assert_eq!(policy.next_publication_turn(64, 127_999), Some((128, 129)));
        assert!(!policy.reservation_lead_fits(64, 127_999, 130));
        assert!(policy.reservation_lead_fits(64, 127_999, 131));
        assert!(!policy.reservation_lead_fits(u64::MAX - 63, 0, u64::MAX));
        policy.exec_slot_mask = 0;
        assert!(!policy.reservation_lead_fits(64, 127_999, 131));
    }

    #[test]
    fn late_round_does_not_mask_last_admissible_publication() {
        let t = turn();
        assert_eq!(t.rank(9, 14, 20), None);
        assert_eq!(t.rank(9, 15, 21), Some((false, 21, 15)));
        assert_eq!(t.rank(11, 15, 22), None);
        assert_eq!(t.rank(12, 16, 22), None);
    }

    #[test]
    fn last_control_opportunity_then_blue_then_slot_then_plan_order() {
        let t = turn();
        let mut ready: Vec<_> = [(19, 22), (18, 22), (15, 30), (19, 21), (18, 22), (14, 18)]
            .into_iter()
            .enumerate()
            .filter_map(|(i, (first, end))| Some((t.rank(7, first, end)?, i)))
            .collect();
        ready.sort_unstable();
        assert_eq!(ready.into_iter().map(|(_, i)| i).collect::<Vec<_>>(), [2, 3, 1, 4, 0]);
    }

    #[test]
    fn publication_and_use_are_distinct_even_without_a_lead() {
        let t = Opportunity { lead: 0, ..turn() };
        assert!(t.rank(10, 11, 30).is_none());
        assert_eq!(t.rank(10, 13, 30), Some((false, 30, 13)));
        assert!(Opportunity { clock: 10, ..t }.rank(8, 20, 30).is_none());
        assert!(Opportunity { clock: u64::MAX, ..turn() }.rank(8, u64::MAX, 30).is_none());
    }
}
