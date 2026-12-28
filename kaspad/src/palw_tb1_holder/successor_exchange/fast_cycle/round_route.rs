//! One lease sequence can contain both the original cycle and a separate
//! review for every admitted claim. The wire purpose is a position within
//! that cycle (EXEC/PANEL or PANEL/Gate C), not a global purpose tag.
use super::{CycleSnapshotV1, Hash64, RoundSnapshotV1, Route, bad};
use kaspa_consensus_core::palw_fast_final600::PurposeV2;
use std::io;

type Round<'a> = (&'a CycleSnapshotV1, &'a RoundSnapshotV1);

impl Route {
    pub(super) fn selected_round<'a>(&self, lease: Hash64, cycles: &'a [CycleSnapshotV1]) -> io::Result<Option<Round<'a>>> {
        if lease != self.lease || self.purpose > 1 {
            return Ok(None);
        }
        let mut selected = None;
        for cycle in cycles.iter().filter(|row| row.sequence == self.sequence) {
            let Some(round) = cycle.rounds.get(usize::from(self.purpose)) else { continue };
            if round.round.id() != self.round {
                continue;
            }
            let purpose = match (cycle.review.is_some(), self.purpose) {
                (false, 0) => PurposeV2::Exec,
                (false, 1) | (true, 0) => PurposeV2::Panel,
                (true, 1) => PurposeV2::GateC,
                _ => unreachable!(),
            };
            let Some(plan) = cycle.plan else { return Err(bad("cycle route lacks its native plan")) };
            let purpose = if let Some(pair)=plan.listing_pair(){
                PurposeV2::Market(pair*2+u16::from(self.purpose))
            }else{purpose};
            let bound = match cycle.review {
                Some(scope) => {
                    let context = if self.purpose == 0 { plan.exec_context } else { plan.panel_context };
                    scope.plan() == plan && round.round.context_commitment == context
                }
                None => plan.is_execution() || plan.listing_pair().is_some(),
            };
            if !bound
                || round.round.cycle_sequence != self.sequence
                || round.round.purpose != purpose
                || plan.lease != lease
                || plan.cycle_sequence != self.sequence
                || round.round.source_anchor != plan.source_anchor
            {
                return Err(bad("cycle route conflicts with its selected round scope"));
            }
            if selected.replace((cycle, round)).is_some() {
                return Err(bad("ambiguous selected round for cycle route"));
            }
        }
        Ok(selected)
    }

    // Only the initial incoming request discovers its Claim from the
    // selected state. Continuations must preserve the original binding,
    // including the absence of a Claim on a preparation round.
    pub(super) fn retained_round<'a>(
        &self,
        lease: Hash64,
        cycles: &'a [CycleSnapshotV1],
        claim: Option<Hash64>,
    ) -> io::Result<Option<Round<'a>>> {
        Ok(self.selected_round(lease, cycles)?.filter(|(cycle, _)| cycle.review.map(|r| r.claim) == claim))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_fast_final600::{ExecutionRoundRefV2, cycle::CyclePlanV1},
        palw_minimal_randomness_v1::{ReviewRandomnessPolicyV1, ReviewRandomnessScopeV1},
        palw_state_v2::PalwBlockContextV2,
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn cycle(claim: Option<u64>) -> CycleSnapshotV1 {
        let review = claim.map(|n| ReviewRandomnessScopeV1 {
            version: 2,
            network: h(1),
            profile: h(2),
            claim: h(n),
            original_admission: h(21),
            original_block: h(22),
            offer: h(23),
            candidate_set: h(24),
            lease: h(3),
            cycle_sequence: 5,
            frozen_at: PalwBlockContextV2 { block: h(10), daa_score: 4, blue_score: 7, subsidy: 0 },
            frozen_clock_ms: 300,
            original_deadline_ms: 500,
            original_deadline_daa: 20,
            policy: ReviewRandomnessPolicyV1 {
                version: 2,
                exchange_end_ms: 10,
                complaints_end_ms: 20,
                reveals_end_ms: 30,
                consistent_end_ms: 40,
                ready_end_ms: 50,
                freeze_end_ms: 60,
                release_end_ms: 70,
                certificate_end_ms: 80,
            },
        });
        let plan = review.map(|r| r.plan()).unwrap_or(CyclePlanV1 {
            version: 1,
            lease: h(3),
            cycle_sequence: 5,
            source_anchor: h(6),
            registration_set: h(7),
            exec_context: h(8),
            panel_context: h(9),
        });
        let purposes = if review.is_some() { [PurposeV2::Panel, PurposeV2::GateC] } else { [PurposeV2::Exec, PurposeV2::Panel] };
        let rounds = purposes
            .into_iter()
            .zip([plan.exec_context, plan.panel_context])
            .map(|(purpose, context_commitment)| {
                let round = ExecutionRoundRefV2 {
                    version: 2,
                    network: h(1),
                    profile: h(2),
                    role_assignment: h(4),
                    role_epoch: 1,
                    cycle_sequence: plan.cycle_sequence,
                    purpose,
                    source_anchor: plan.source_anchor,
                    context_commitment,
                    start_ms: 300,
                    end_exclusive_ms: 381,
                };
                RoundSnapshotV1 {
                    round,
                    public: vec![],
                    ready: vec![],
                    ends: None,
                    freeze: None,
                    short_freeze: None,
                    releases: vec![],
                    certificate: None,
                }
            })
            .collect();
        CycleSnapshotV1 {
            sequence: plan.cycle_sequence,
            review,
            phases_ms: [300, 310, 320, 330, 340, 350],
            plan: Some(plan),
            offers: vec![],
            queue: None,
            accepted: None,
            rounds,
        }
    }

    fn request(row: &CycleSnapshotV1, purpose: u8) -> Route {
        Route {
            lease: h(3),
            sequence: row.sequence,
            purpose,
            round: row.rounds[usize::from(purpose)].round.id(),
            sender: 0,
            recipient: 2,
            cross: super::super::publication::SHORT_ROUTE,
        }
    }

    #[test]
    fn ordinary_and_two_review_cycles_match_every_route_regardless_of_row_order() {
        let mut rows = [cycle(None), cycle(Some(41)), cycle(Some(42))];
        for _ in 0..3 {
            for row in &rows {
                for slot in 0..=1 {
                    let route = request(row, slot);
                    let raw = borsh::to_vec(&route).unwrap();
                    assert_eq!(raw.len(), super::super::ROUTE_BYTES);
                    let wire: Route = borsh::from_slice(&raw).unwrap();
                    let claim = row.review.map(|r| r.claim);
                    let (initial, round) = wire.selected_round(h(3), &rows).unwrap().unwrap();
                    assert!(std::ptr::eq(initial, row));
                    assert_eq!(round.round.id(), route.round);
                    let (resumed, _) = wire.retained_round(h(3), &rows, claim).unwrap().unwrap();
                    assert!(std::ptr::eq(resumed, row));
                }
            }
            rows.rotate_left(1);
        }
    }

    #[test]
    fn saved_reply_never_changes_claim_slot_lease_or_sequence() {
        let rows = [cycle(None), cycle(Some(41)), cycle(Some(42))];
        let key = request(&rows[2], 1);
        for other in [None, Some(h(41))] {
            assert!(key.retained_round(h(3), &rows, other).unwrap().is_none());
        }
        assert!(request(&rows[0], 1).retained_round(h(3), &rows, Some(h(42))).unwrap().is_none());
        assert!(key.selected_round(h(33), &rows).unwrap().is_none());
        for changed in [Route { sequence: 6, ..key }, Route { purpose: 0, ..key }, Route { purpose: 2, ..key }] {
            assert!(changed.selected_round(h(3), &rows).unwrap().is_none());
        }
    }

    #[test]
    fn branch_change_cannot_retarget_a_review_even_with_the_same_claim() {
        let mut rows = [cycle(None), cycle(Some(41))];
        let key = request(&rows[1], 0);
        rows[1].rounds[0].round.source_anchor = h(80);
        assert!(key.retained_round(h(3), &rows, Some(h(41))).unwrap().is_none());
        assert!(key.retained_round(h(3), &rows[..1], Some(h(41))).unwrap().is_none());
    }

    #[test]
    fn altered_claim_cannot_borrow_another_reviews_frozen_context() {
        let mut rows = [cycle(Some(41))];
        let key = request(&rows[0], 0);
        rows[0].review.as_mut().unwrap().claim = h(42);
        assert!(key.selected_round(h(3), &rows).is_err());
        rows[0].plan = rows[0].review.map(|scope| scope.plan());
        assert!(key.retained_round(h(3), &rows, Some(h(42))).is_err());
    }

    #[test]
    fn ambiguous_or_inconsistent_selected_rows_never_choose_the_first() {
        let mut rows = [cycle(Some(41)), cycle(Some(41))];
        let key = request(&rows[0], 0);
        assert!(key.selected_round(h(3), &rows).is_err());
        rows[0].plan.as_mut().unwrap().lease = h(18);
        assert!(key.selected_round(h(3), &rows[..1]).is_err());
        rows[1].review.as_mut().unwrap().cycle_sequence += 1;
        assert!(key.selected_round(h(3), &rows[1..]).is_err());
    }
}
