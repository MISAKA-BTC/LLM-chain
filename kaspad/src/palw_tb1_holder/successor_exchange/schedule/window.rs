//! Local fee preflight. A funded packet is bound to the phase in which the
//! holder authenticated it. Never infer a fresh window from a file name.
use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleTimingPlan;

#[derive(Clone, Copy)]
pub(super) struct Window {
    parent: u64,
    end_exclusive: u64,
    evidence_until: u64,
}

impl Window {
    pub(super) fn at(timing: ScheduleTimingPlan, parent: u64, evidence_until: u64) -> Option<Self> {
        if parent < timing.exchange_through {
            return None;
        }
        let end_exclusive = if parent < timing.ready_through {
            // Public VSS and Ready are read by acceptance score, through
            // the inclusive end of the source phase. The carrier must
            // leave one later selected position for that acceptance.
            [timing.complaints_through, timing.reveals_through, timing.ready_after, timing.ready_through]
                .into_iter()
                .find(|&through| parent < through)?
        } else if parent < timing.release_from {
            // The freeze certificate must be accepted strictly before release.
            timing.release_from.checked_sub(1)?
        } else {
            // A release batch needs a later acceptance and then a later
            // certificate. Both must precede the exclusive publication cut.
            timing.deadline_exclusive.checked_sub(2)?
        };
        Some(Self { parent, end_exclusive, evidence_until })
    }

    pub(super) fn permits(self, blue: u64, daa: u64) -> bool {
        self.parent < blue && blue < self.end_exclusive && daa < self.evidence_until
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::Hash64;

    fn timing() -> ScheduleTimingPlan {
        ScheduleTimingPlan {
            governing_plan: Hash64::from_bytes([1; 64]),
            resources: Hash64::from_bytes([2; 64]),
            exchange_through: 10,
            complaints_through: 16,
            reveals_through: 21,
            ready_after: 29,
            ready_through: 39,
            release_from: 49,
            deadline_exclusive: 56,
        }
    }

    #[test]
    fn blue_jump_cannot_move_a_public_message_to_the_next_phase() {
        assert!(Window::at(timing(), 9, 500).is_none());
        for (parent, through) in [(10, 16), (16, 21), (21, 29), (29, 39)] {
            let window = Window::at(timing(), parent, 500).unwrap();
            assert!(!window.permits(parent, 100));
            assert!(window.permits(through - 1, 499));
            assert!(!window.permits(through, 499));
            assert!(!window.permits(through + 1, 499));
            assert!(!window.permits(through - 1, 500));
            assert!(!Window::at(timing(), through - 1, 500).unwrap().permits(through, 499));
        }
    }

    #[test]
    fn freeze_and_release_keep_their_distinct_remaining_positions() {
        let freeze = Window::at(timing(), 46, 500).unwrap();
        assert!(freeze.permits(47, 499));
        assert!(!freeze.permits(48, 499));
        assert!(!freeze.permits(50, 499));
        let batch = Window::at(timing(), 49, 500).unwrap();
        assert!(batch.permits(53, 499));
        assert!(!batch.permits(54, 499));
        assert!(!batch.permits(53, 500));
        assert!(!Window::at(timing(), u64::MAX, 500).unwrap().permits(0, 1));
    }

    #[test]
    fn canceled_session_cannot_reuse_a_payment_at_the_same_tip() {
        use super::super::Worker;
        let mut worker = Worker::new(None, std::sync::Arc::new(tokio::sync::Notify::new()));
        let tip = Hash64::from_bytes([7; 64]);
        let seat = Hash64::from_bytes([8; 64]);
        worker.view = Some((tip, 3));
        worker.packets.insert((seat, "test".to_owned()), (Window::at(timing(), 29, 500).unwrap(), vec![42]));
        assert_eq!(worker.payable_packet(tip, 3, seat, "test", 38, 499), Some(vec![42]));
        assert_eq!(worker.payable_packet(tip, 4, seat, "test", 38, 499), None);
        assert_eq!(worker.payable_packet(tip, 3, seat, "test", 39, 499), None);
        assert_eq!(worker.payable_packet(tip, 3, seat, "test", 38, 500), None);
        worker.cancel_sessions();
        assert_eq!(worker.payable_packet(tip, 3, seat, "test", 38, 499), None);
        assert!(worker.packets.is_empty());
    }
}
