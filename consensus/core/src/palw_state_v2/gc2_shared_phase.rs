//! Read the selected Court registrations once before planning a prospective
//! dealer. The native decoder and original ownership/clock checks are shared
//! with ordinary Court admission; the historical booking format stays unchanged.
#[path = "gc2_shared_phase/calendar.rs"]
pub(crate) mod calendar;
#[path = "gc2_shared_phase/planner.rs"]
mod planner;
use super::*;
pub(crate) use planner::{
    PhaseLoad, PhaseStage, UnitWindow, fits, funded_vss_source_stages, gc2_new_court_intersects_dealer, keep_future_court_phase,
    plan_units, plan_units_in_protected_phases, turn_conflict,
};
use std::io;

#[derive(Clone, Copy)]
struct Obligation {
    from: u64,
    through: u64,
    turn: Option<MarkerTurn>,
    rate: ServiceVector,
}

pub(crate) struct CourtRangeLoad {
    pub blocked_through: Option<u64>,
    pub load: PhaseLoad,
}

pub(crate) struct CourtPhaseCalendar {
    parent_daa: u64,
    obligations: Vec<Obligation>,
    remaining_work: usize,
    public_position_limit: Option<usize>,
}

impl CourtPhaseCalendar {
    pub(crate) fn from_state(state: &PalwChainStateV2) -> io::Result<Self> {
        let parent_daa = state.last_point().ok_or_else(|| io::Error::other("shared Court calendar has no selected point"))?.daa_score;
        let public = PublicCourtSearch::selected(state).map_err(io::Error::other)?;
        let remaining_work = public.as_ref().map_or(planner::MAX_PHASE_WORK, |b| b.work);
        let mut result =
            Self { parent_daa, obligations: Vec::new(), remaining_work, public_position_limit: public.map(|b| b.positions) };
        let Some(route) = state.kernel_route.as_ref() else { return Ok(result) };
        // The snapshot decoder also examines marker and owner rows. Bound those
        // scans before allocating its validation scratch.
        for tag in [WINNER_SERVICE_VECTOR, WINNER_MARKER_TURN, CLAIM_MARKER_TURN, WINNER_SERVICE_WINDOW, WINNER_STOCK_SLOT] {
            let count = rows(route, tag).take(result.remaining_work + 1).count();
            result.charge(count)?;
        }
        validate_service_vector_snapshot_with_budget(route, &mut result.remaining_work).map_err(io::Error::other)?;
        for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
            let (deadline, id) = identity(key).map_err(io::Error::other)?;
            let (close, hard, compute_mass, transient_mass, verification_units) = read_row(raw, deadline).map_err(io::Error::other)?;
            if close > parent_daa {
                return Err(io::Error::other("existing Court reservation starts after selected state"));
            }
            let owner = checked_owner(route, deadline, id, close, hard).map_err(io::Error::other)?;
            let through = if owner.is_some_and(|id| state.qf1_unresolved_post_final_duty(id)) { u64::MAX } else { hard };
            if through >= parent_daa {
                let turn = route
                    .aux
                    .get(&(TABLE, marker_turn_key(deadline, id)))
                    .map(|raw| read_marker_turn(raw))
                    .transpose()
                    .map_err(io::Error::other)?;
                result.obligations.push(Obligation {
                    from: close,
                    through,
                    turn,
                    rate: ServiceVector { compute_mass, transient_mass, verification_units },
                });
            }
        }
        // Historical rows without a quantified vector hold the entire marker.
        for tag in [WINNER_SERVICE_WINDOW, WINNER_STOCK_SLOT] {
            for (key, raw) in rows(route, tag) {
                if requires_service_vector(key, raw) {
                    continue;
                }
                let (funded, _) = identity(key).map_err(io::Error::other)?;
                let through = if tag == WINNER_SERVICE_WINDOW {
                    decode_service_window(key, raw).map_err(io::Error::other)?.1
                } else if let Some(claim) = decode_winner_slot_owner(key, raw).map_err(io::Error::other)? {
                    let clock_key = [CLOCKS.as_slice(), claim.as_byte_slice()].concat();
                    let clock: Deadlines =
                        route.aux_row(TABLE, &clock_key).ok_or_else(|| io::Error::other("historical Court clock missing"))?;
                    if state.qf1_unresolved_post_final_duty(claim) {
                        u64::MAX
                    } else {
                        let due = [HARD_DUE.as_slice(), &clock.hard_until.to_be_bytes(), claim.as_byte_slice()].concat();
                        if !route.aux.contains_key(&(TABLE, due)) {
                            continue;
                        }
                        clock.hard_until
                    }
                } else {
                    funded
                };
                if through >= parent_daa {
                    result.obligations.push(Obligation { from: parent_daa, through, turn: None, rate: ServiceVector::default() });
                }
            }
        }
        Ok(result)
    }

    /// Mask for a prospective Court that cannot share a still-live earlier
    /// turn. Older equal-width periods occupy every congruent new phase; an
    /// incompatible width or unquantified legacy owner remains exclusive.
    pub(crate) fn candidate_mask(&mut self, first: u64, last: u64, period: u8, width: u64) -> io::Result<u16> {
        if first < self.parent_daa || first > last || !(2..=16).contains(&period) || width == 0 {
            return Err(io::Error::other("invalid prospective Court horizon or turn"));
        }
        self.charge(self.obligations.len().max(1))?;
        if let Some(limit) = self.public_position_limit {
            if self.obligations.iter().filter(|row| row.from <= last && row.through >= first).count() >= limit {
                return Ok(0);
            }
            let mut mask =
                calendar::available_in_range(period, width, first, last, &mut self.remaining_work).map_err(io::Error::other)?;
            for row in &self.obligations {
                let lo = first.max(row.from);
                let hi = last.min(row.through);
                if lo > hi {
                    continue;
                }
                let Some(turn) = row.turn else { return Ok(0) };
                calendar::subtract_occupied(&mut mask, period, width, turn, lo, hi, &mut self.remaining_work)
                    .map_err(io::Error::other)?;
            }
            return Ok(mask);
        }
        let mut mask = u16::MAX >> (16 - period);
        for row in &self.obligations {
            if row.through < first || row.from > last {
                continue;
            }
            let Some(turn) = row.turn else { return Ok(0) };
            if turn.2 != width {
                return Ok(0);
            }
            if turn_conflict(turn, first, last, row.from, row.through)?.is_some() {
                mask &= !calendar::blocked_mask(period, width, turn).map_err(io::Error::other)?;
            }
        }
        Ok(mask)
    }

    /// Simulate a validated prospective Court in an in-memory joint quote.
    /// This never installs an obligation or supplies a signed owner.
    pub(crate) fn include_projected_court(
        &mut self,
        first: u64,
        last: u64,
        turn: (u8, u8, u64),
        rate: ServiceVector,
    ) -> io::Result<()> {
        if turn.1 >= turn.0 || rate.compute_mass == 0 || rate.transient_mass == 0 || rate.verification_units == 0 {
            return Err(io::Error::other("invalid projected Court turn or service rate"));
        }
        let free = self.candidate_mask(first, last, turn.0, turn.2)?;
        if free & (1u16 << turn.1) == 0 {
            return Err(io::Error::other("projected Court phase is already held"));
        }
        self.charge(1)?;
        self.obligations.push(Obligation { from: first, through: last, turn: Some(turn), rate });
        Ok(())
    }

    fn charge(&mut self, work: usize) -> io::Result<()> {
        self.remaining_work =
            self.remaining_work.checked_sub(work).ok_or_else(|| io::Error::other("shared Court calculation bound exceeded"))?;
        Ok(())
    }

    /// Past-deadline unresolved obligations remain held. All live verification
    /// rates add even when marker turns differ. Compute/transient Mass share
    /// only with phases intersecting this interval, using the same upper bound
    /// as ordinary Court. An unquantified obligation blocks the full interval.
    pub(crate) fn load_in_range(&mut self, first: u64, last: u64) -> io::Result<CourtRangeLoad> {
        if first < self.parent_daa || first > last {
            return Err(io::Error::other("invalid future Court interval"));
        }
        self.charge(self.obligations.len().max(1))?;
        let add = |a: u64, b: u64| a.checked_add(b).ok_or_else(|| io::Error::other("existing Court load overflows"));
        let mut load = PhaseLoad::default();
        let mut phased = [0u64; 2];
        let mut blocked = None;
        for row in &self.obligations {
            if row.from > last || row.through < first {
                continue;
            }
            load.resources[5] = add(load.resources[5], row.rate.verification_units)?;
            let blocker = if let Some(turn) = row.turn {
                let hit = turn_conflict(turn, first, last, row.from, row.through)?;
                if hit.is_some() {
                    phased[0] = phased[0].max(row.rate.compute_mass);
                    phased[1] = phased[1].max(row.rate.transient_mass);
                }
                hit
            } else {
                load.resources[2] = add(load.resources[2], row.rate.compute_mass)?;
                load.resources[3] = add(load.resources[3], row.rate.transient_mass)?;
                Some(row.through)
            };
            blocked = blocked.max(blocker);
        }
        load.resources[0] = u64::from(blocked.is_some());
        load.resources[2] = add(load.resources[2], phased[0])?;
        load.resources[3] = add(load.resources[3], phased[1])?;
        Ok(CourtRangeLoad { blocked_through: blocked, load })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    fn state_at(daa: u64) -> PalwChainStateV2 {
        let id = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        state.last_point = Some(PalwBlockContextV2 { block: id(3), blue_score: daa + 1, daa_score: daa, subsidy: 0 });
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default()));
        state
    }

    #[test]
    fn r12_reads_selected_court_rows_and_preserves_the_whole_bonded_turn() {
        let mut state = state_at(4);
        let id = Hash64::from_u64_word(5);
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, service_window_key(205, id)), borsh::to_vec(&(180u64, 200u64, true)).unwrap());
        route.aux.insert((TABLE, vector_key(205, id)), borsh::to_vec(&(4u64, 200u64, 3u64, 5u64, 7u64)).unwrap());
        let turn: MarkerTurn = (4, 1, 10);
        // The earliest live notice can need phase 1 before the booked last-notice placement.
        let terms = PeriodicCourtStages { notice: 49, windows: [50, 10, 45, 45], markers: [1, 1, 1] };
        // Choose a hard due compatible with all signed tails.
        route.aux.insert((TABLE, service_window_key(205, id)), borsh::to_vec(&(200u64, 200u64, true)).unwrap());
        route.aux.insert((TABLE, marker_turn_key(205, id)), borsh::to_vec(&(turn, terms)).unwrap());
        let mut cal = CourtPhaseCalendar::from_state(&state).unwrap();
        let hit = cal.load_in_range(10, 19).unwrap();
        assert_eq!(hit.blocked_through, Some(19));
        assert_eq!(hit.load.resources, [1, 0, 3, 5, 0, 7]);
        let free = cal.load_in_range(20, 29).unwrap();
        assert_eq!(free.blocked_through, None);
        assert_eq!(free.load.resources, [0, 0, 0, 0, 0, 7]);
        assert_eq!(cal.load_in_range(201, 210).unwrap().load, PhaseLoad::default());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, vector_key(205, id)));
        assert!(CourtPhaseCalendar::from_state(&state).is_err());
    }

    #[test]
    fn prospective_phase_reader_preserves_old_four_phase_and_adds_all_verification() {
        let old_rate = ServiceVector { compute_mass: 3, transient_mass: 5, verification_units: 7 };
        let new_rate = ServiceVector { compute_mass: 4, transient_mass: 6, verification_units: 11 };
        let mut calendar = CourtPhaseCalendar {
            parent_daa: 4,
            obligations: vec![Obligation { from: 4, through: 200, turn: Some((4, 1, 10)), rate: old_rate }],
            remaining_work: planner::MAX_PHASE_WORK,
            public_position_limit: None,
        };
        assert_eq!(calendar.candidate_mask(4, 200, 8, 10).unwrap(), 0b1101_1101);
        assert!(calendar.include_projected_court(4, 200, (8, 5, 10), new_rate).is_err());
        calendar.include_projected_court(4, 200, (8, 2, 10), new_rate).unwrap();
        assert_eq!(calendar.candidate_mask(4, 200, 8, 10).unwrap(), 0b1101_1001);
        // DAA 50 is the old phase's second turn in the enlarged cycle.
        let old = calendar.load_in_range(50, 59).unwrap();
        assert_eq!(old.blocked_through, Some(59));
        assert_eq!(old.load.resources, [1, 0, 3, 5, 0, 18]);
        let new = calendar.load_in_range(20, 29).unwrap();
        assert_eq!(new.blocked_through, Some(29));
        assert_eq!(new.load.resources, [1, 0, 4, 6, 0, 18]);
        assert_eq!(calendar.load_in_range(201, 210).unwrap().load, PhaseLoad::default());
    }

    #[test]
    fn r12_keeps_unresolved_legacy_court_after_hard_and_releases_only_on_resolution() {
        let mut state = state_at(20);
        let id = Hash64::from_u64_word(4);
        let claim = Hash64::from_u64_word(7);
        let clock = Deadlines {
            accepted: 5,
            notice_until: 6,
            hard_until: 9,
            material_until: 12,
            liability_until: 16,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        };
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, stock_slot(18, id)), borsh::to_vec(&(Some(claim), true)).unwrap());
        route.aux.insert((TABLE, vector_key(18, id)), borsh::to_vec(&(4u64, 9u64, 3u64, 5u64, 7u64)).unwrap());
        route.aux.insert((TABLE, [CLOCKS.as_slice(), claim.as_byte_slice()].concat()), borsh::to_vec(&clock).unwrap());
        route.aux.insert(
            (TABLE, [CLAIM_SERVICE_RATE.as_slice(), claim.as_byte_slice()].concat()),
            borsh::to_vec(&ServiceVector { compute_mass: 3, transient_mass: 5, verification_units: 7 }).unwrap(),
        );
        let pending = (TABLE, [b"G14MPND1".as_slice(), claim.as_byte_slice()].concat());
        route.aux.insert(pending.clone(), borsh::to_vec(&1u64).unwrap());
        let mut held = CourtPhaseCalendar::from_state(&state).unwrap();
        assert_eq!(held.load_in_range(9_000, 9_009).unwrap().blocked_through, Some(u64::MAX));
        state.kernel_route.as_mut().unwrap().aux.insert(pending, borsh::to_vec(&0u64).unwrap());
        let mut released = CourtPhaseCalendar::from_state(&state).unwrap();
        assert_eq!(released.load_in_range(9_000, 9_009).unwrap().load, PhaseLoad::default());
    }
}
