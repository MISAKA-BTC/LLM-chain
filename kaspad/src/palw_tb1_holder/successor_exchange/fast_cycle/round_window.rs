//! Local scheduling gates only. The native publication and custody readers
//! still check the selected freeze, purpose, service and original deadlines.
use super::{CycleSnapshotV1, FastCycleSnapshotV1, RoundSnapshotV1, authority::Authority};
use kaspa_consensus_core::palw_fast_final600::{EXEC_RELEASE_END_MS, PANEL_READY_END_MS, PurposeV2};

/// Leases retained only for evidence or Court liability stay in the native
/// active index. They no longer own a turn in the private exchange worker.
pub(super) fn service_turn(
    candidate_daa: u64,
    service_until: u64,
    lease: std::ops::Range<u64>,
    authority: std::ops::Range<u64>,
) -> bool {
    candidate_daa < service_until && lease.start.max(authority.start) < lease.end.min(authority.end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Exchange,
    Packets,
    Publication,
}

fn publication_end(purpose: PurposeV2, start: u64, review_end: Option<u64>) -> Option<u64> {
    match (purpose, review_end) {
        (PurposeV2::Exec, None) => start.checked_add(EXEC_RELEASE_END_MS),
        (PurposeV2::Panel, None) => start.checked_add(PANEL_READY_END_MS),
        (PurposeV2::Panel | PurposeV2::GateC, Some(end)) => Some(end),
        _ => None,
    }
}

impl Stage {
    fn at(now: u64, phases: [u64; 6], through: u64, ready: bool, frozen: bool, retained: impl FnOnce() -> bool) -> Option<Self> {
        if now < phases[0] || now > through {
            return None;
        }
        if now <= phases[1] {
            return (!ready && !frozen).then_some(Self::Exchange);
        }
        // A late restart must not claim a new finite round for a dealer
        // exchange it missed. A recorded slot still needs exact revalidation.
        if ready {
            return (frozen && retained()).then_some(Self::Publication);
        }
        (!frozen && now <= phases[5] && retained()).then_some(Self::Packets)
    }

    pub(super) fn selected(
        authority: &Authority,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
    ) -> Option<Self> {
        let now = snapshot.clock.0;
        let daa = snapshot.point.daa_score;
        if daa >= snapshot.lease.lease.original_service_until_exclusive_daa
            || round.certificate.is_some()
            || cycle.plan.is_none()
            || cycle.accepted.as_ref().is_some_and(|s| s.reclaimed_at.is_some() || (s.outcome.is_some() && s.ready().is_none()))
        {
            return None;
        }
        let review_end = if let Some(scope) = &cycle.review {
            if daa >= scope.original_deadline_daa || now >= scope.original_deadline_ms {
                return None;
            }
            Some(scope.bounds().ok()?[8])
        } else {
            None
        };
        let through = if matches!(round.round.purpose,PurposeV2::Market(_)) && review_end.is_none(){
            // Snapshot and native publication_window already apply the
            // capped exchange clock. The raw service limit remains hard.
            snapshot.lease.lease.coverage_until_ms.checked_sub(1)?
        }else{publication_end(round.round.purpose, round.round.start_ms, review_end)?};
        let ready = cycle.accepted.as_ref().is_some_and(|s| s.ready().is_some());
        let lease = snapshot.lease.id();
        let claim = cycle.review.as_ref().map(|s| s.claim);
        let stage = Self::at(now, cycle.phases_ms, through, ready, round.freeze.is_some(), || {
            cycle.accepted.is_some() && authority.has_round_slot(lease, claim, &round.round)
        })?;
        // Do not spend a peer turn fetching openings for a new duty outside
        // this worker's finite scope while earlier reserved rounds can drain.
        if stage == Self::Exchange && !authority.exchange_turn(daa, lease, claim, &round.round) {
            return None;
        }
        Some(stage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PHASES: [u64; 6] = [10, 20, 30, 40, 50, 60];

    #[test]
    fn evidence_only_predecessors_leave_their_turn_to_the_successor() {
        let leases = [(10, 1..3), (12, 3..6), (20, 6..7)];
        let turns = |daa| leases.iter().filter(|(through, scope)| service_turn(daa, *through, scope.clone(), 2..6)).count();
        assert_eq!(turns(9), 2);
        assert_eq!(turns(10), 1);
        assert_eq!(turns(12), 0);
        // Branch recovery can restore the previously active predecessor.
        assert_eq!(turns(9), 2);
    }

    #[test]
    fn missed_exchange_cannot_spend_the_successor_slot_on_restart() {
        let at = |now, ready, frozen, retained| Stage::at(now, PHASES, 100, ready, frozen, || retained);
        assert_eq!(at(9, false, false, false), None);
        assert_eq!(at(10, false, false, false), Some(Stage::Exchange));
        assert_eq!(at(20, false, false, false), Some(Stage::Exchange));
        assert_eq!(at(21, false, false, false), None);
        assert_eq!(at(21, false, false, true), Some(Stage::Packets));
        assert_eq!(at(60, false, false, true), Some(Stage::Packets));
        assert_eq!(at(61, false, false, true), None);
        assert_eq!(at(61, true, false, true), None);
        assert_eq!(at(61, true, true, false), None);
        assert_eq!(at(100, true, true, true), Some(Stage::Publication));
        assert_eq!(at(101, true, true, true), None);
    }

    #[test]
    fn expired_exec_leaves_reserved_panel_and_independent_review_live() {
        let exec = publication_end(PurposeV2::Exec, 100, None).unwrap();
        let panel = publication_end(PurposeV2::Panel, 100, None).unwrap();
        assert!(exec < panel);
        let at = |end| Stage::at(exec + 1, PHASES, end, true, true, || true);
        assert_eq!(at(exec), None);
        assert_eq!(at(panel), Some(Stage::Publication));
        for purpose in [PurposeV2::Panel, PurposeV2::GateC] {
            assert_eq!(at(publication_end(purpose, 100, Some(exec + 1)).unwrap()), Some(Stage::Publication));
        }
        assert_eq!(publication_end(PurposeV2::Exec, 100, Some(panel)), None);
        assert_eq!(publication_end(PurposeV2::GateC, 100, None), None);
        assert_eq!(publication_end(PurposeV2::Panel, u64::MAX, None), None);
    }
}
