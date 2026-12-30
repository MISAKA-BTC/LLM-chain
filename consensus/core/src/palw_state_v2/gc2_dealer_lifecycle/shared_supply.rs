//! Exact prospective dealer windows share one native marker with Court and TB1.
//! Historical reservations still occupy their complete original interval.
use super::super::{
    PalwChainStateV2,
    gc2_dealer_funding::{FUNDING_KEY, FundingPolicy, FundingRecord},
    palw_court_capacity_fold_v1::gc2_shared_phase::{
        CourtPhaseCalendar, PhaseLoad, PhaseStage, UnitWindow, fits, funded_vss_source_stages, keep_future_court_phase,
        plan_units_in_protected_phases, turn_conflict,
    },
};
use super::{TABLE, conditional, invalid, key, plan2, shared_units};
use crate::{
    Hash64,
    config::params::Params,
    palw_gc2::shared_court_schedule::{UNIT_WIDTH, calendar_for_state, is_shared_id_for_state, supply_for_params, supply_for_state},
    palw_tb1::{stage_capacity::SelectedRangeReader, winner_capacity::gc2_budget::conditional::ConditionalStage},
};
use std::io;

struct HeldWindow {
    first: u64,
    last: u64,
    load: PhaseLoad,
    legacy: bool,
    // Distance from the currently loaded parent to each future source. Older
    // DAA-based consumers conservatively retain the original stage envelope.
    edges: Option<Vec<u64>>,
}
pub(in crate::palw_state_v2) struct DealerCalendar {
    held: Vec<HeldWindow>,
    retained: u64,
    stock_cap: u64,
    pub(in crate::palw_state_v2) remaining: usize,
}

impl DealerCalendar {
    pub(in crate::palw_state_v2) fn load(state: &PalwChainStateV2, exclude: Option<Hash64>) -> io::Result<Self> {
        let supply = supply_for_state(state)?;
        let mut c = Self { held: Vec::new(), retained: 0, stock_cap: supply.retained_bytes, remaining: 65_536 };
        let Some(route) = state.kernel_route() else { return Ok(c) };
        c.retained = plan2::unfunded_authorization_stock(route, exclude)?;
        let mut push = |first: u64, last: u64, load: PhaseLoad, legacy: bool, edges: Option<Vec<u64>>| -> io::Result<()> {
            if first > last || c.held.len() >= 16_384 {
                return Err(invalid("invalid or excessive shared dealer reservation windows"));
            }
            c.held.push(HeldWindow { first, last, load, legacy, edges });
            Ok(())
        };
        for ((_, k), raw) in
            route.aux.range((TABLE, FUNDING_KEY.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(FUNDING_KEY))
        {
            let row: FundingRecord = borsh::from_slice(raw)?;
            let id = row.terms.reservation;
            if &k[FUNDING_KEY.len()..] != id.as_byte_slice() {
                return Err(invalid("shared dealer funding key differs"));
            }
            if exclude == Some(id) {
                continue;
            }
            c.retained = add(c.retained, row.retained_bytes)?;
            for stage in &row.positions {
                for &[first, last] in &stage.daa_windows {
                    push(first, last, PhaseLoad { resources: stage.demand, io: stage.io, transport: stage.transport }, true, None)?;
                }
            }
        }
        let prefix = conditional::PREFIX;
        for ((_, k), _) in route.aux.range((TABLE, prefix.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(prefix)) {
            let id = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid("invalid shared conditional booking key"))?);
            if exclude == Some(id) {
                continue;
            }
            let row = conditional::read(route, id)?.ok_or_else(|| invalid("missing conditional dealer booking"))?;
            if !route.aux.contains_key(&(TABLE, key(FUNDING_KEY, id))) {
                if !is_shared_id_for_state(state, row.policy_id())? {
                    let pending = plan2::read_pending(route, id)?.ok_or_else(|| invalid("missing original dealer funding policy"))?;
                    c.stock_cap = c.stock_cap.min(pending.policy.shared.retained_bytes);
                }
                c.retained = add(
                    c.retained,
                    row.retained_bytes()
                        .checked_sub(plan2::PlanAuthorizationV2::RETAINED_BYTES)
                        .ok_or_else(|| invalid("conditional dealer stock below original authorization"))?,
                )?;
            }
            // A conditional PLAN6 owns paid stock and limited units, but has
            // no reserved future marker. Actual sources compete at dispatch.
            if row.version()==selected_calendar::CLAIM_VERSION { continue; }
            if let Some(remaining) = super::selected_slots::remaining_at_parent(route, id)? {
                for group in remaining.chunk_by(|a,b| a.0 == b.0) {
                    let stage = row.stages().get(usize::from(group[0].0))
                        .ok_or_else(|| invalid("selected dealer row names an unknown stage"))?;
                    if group.len() > usize::from(stage.units) {
                        return Err(invalid("selected dealer row exceeds its signed unit count"));
                    }
                    let edges = group.iter().map(|(_,edge)| *edge).collect();
                    push(stage.earliest, stage.deadline, stage_load(stage), false, Some(edges))?;
                }
                continue;
            }
            let units = shared_units::read(route, id)?;
            let mut starts = units.as_ref().map(|u| u.windows());
            for stage in row.stages() {
                let load = stage_load(stage);
                if let Some(windows) = &mut starts {
                    for _ in 0..stage.units {
                        let (first, last) = windows.next().ok_or_else(|| invalid("missing paid dealer window"))?;
                        push(first, last, load, false, None)?;
                    }
                } else {
                    push(stage.earliest, stage.deadline, load, true, None)?;
                }
            }
        }
        Ok(c)
    }
    pub(in crate::palw_state_v2) fn include_quoted(
        &mut self,
        stages: &[ConditionalStage; 7],
        windows: &[UnitWindow],
        retained: u64,
    ) -> io::Result<()> {
        self.retained = add(self.retained, retained)?;
        for w in windows {
            if self.held.len() >= 16_384 {
                return Err(invalid("projected dealer exceeds shared calendar bound"));
            }
            self.held.push(HeldWindow {
                first: w.first,
                last: w.last,
                load: stage_load(&stages[usize::from(w.stage)]),
                legacy: false,
                edges: None,
            });
        }
        Ok(())
    }
    fn charge(&mut self) -> io::Result<()> {
        self.remaining =
            self.remaining.checked_sub(self.held.len().max(1)).ok_or_else(|| invalid("shared dealer calendar work exceeds bound"))?;
        Ok(())
    }
    fn blocks(&mut self, first: u64, last: u64) -> io::Result<Option<u64>> {
        self.charge()?;
        Ok(self.held.iter().filter(|w| w.first <= last && first <= w.last).map(|w| w.last).max())
    }
    pub(in crate::palw_state_v2) fn court_turn_fits(&mut self, turn: (u8, u8, u64), first: u64, last: u64) -> io::Result<bool> {
        self.charge()?;
        for w in &self.held {
            if w.first > last || w.last < first {
                continue;
            }
            if w.legacy || turn_conflict(turn, w.first, w.last, first, last)?.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// Court verifier work is continuous. At most one valid dealer can own a
    /// marker on a single block. Older simultaneous promised verifier work must
    /// remain additive, so compute the maximum with a closed-interval sweep.
    fn verifier_peak(&mut self, first: u64, last: u64) -> io::Result<u64> {
        self.charge()?;
        let mut events = std::collections::BTreeMap::<u64, i128>::new();
        for w in &self.held {
            if w.first > last || w.last < first {
                continue;
            }
            *events.entry(first.max(w.first)).or_default() += i128::from(w.load.resources[5]);
            if w.last < last {
                *events.entry(w.last + 1).or_default() -= i128::from(w.load.resources[5]);
            }
        }
        let mut peak = 0;
        let mut running = 0;
        for change in events.into_values() {
            running += change;
            peak = peak.max(running);
        }
        u64::try_from(peak).map_err(|_| invalid("reserved dealer verification overflows"))
    }
    pub(in crate::palw_state_v2) fn court_bounds(
        &mut self,
        state: &PalwChainStateV2,
        first: u64,
        last: u64,
        stock: u64,
    ) -> io::Result<(u64, [u64; 2])> {
        let supply = supply_for_state(state)?;
        if self.stock_cap < supply.retained_bytes {
            return Err(invalid("an unconverted predecessor PLAN3 requires its original exclusive Court calendar"));
        }
        let mut tb1 = SelectedRangeReader::new(state)?;
        let upper = tb1.upper(first, last)?;
        check_stock(state, first, self.retained, stock, tb1.upper(first, u64::MAX)?[5], self.stock_cap)?;
        let verifier = add(add(self.verifier_peak(first, last)?, supply.ordinary[5])?, upper[2])?;
        let mass = [add(upper[0], supply.ordinary[2])?, add(upper[1], supply.ordinary[3])?];
        Ok((
            supply.total[5].checked_sub(verifier).ok_or_else(|| invalid("shared verifier supply exhausted"))?,
            [
                supply.total[2].checked_sub(mass[0]).ok_or_else(|| invalid("shared compute Mass exhausted"))?,
                supply.total[3].checked_sub(mass[1]).ok_or_else(|| invalid("shared transient Mass exhausted"))?,
            ],
        ))
    }
}
impl PalwChainStateV2 {
    /// Preserve the original cross-lane rules outside the prospective scope.
    /// For an R12 booking count the proposed TB1 row at every funded dealer
    /// window, and its retained bytes through actual release.
    pub(crate) fn dealer_blocks_tb1(
        &self,
        proposed: &crate::palw_tb1::stage_capacity::Reservation,
        now: u64,
        shared: bool,
    ) -> io::Result<bool> {
        let last = proposed.last_possible_service_daa();
        if !shared {
            return self.gc2_marker_overlaps(now, last);
        }
        let supply = supply_for_state(self)?;
        let dealers = DealerCalendar::load(self, None)?;
        let mut court = CourtPhaseCalendar::from_state(self)?;
        let mut tb1 = SelectedRangeReader::new(self)?;
        tb1.include(proposed)?;
        let peak = tb1.upper(now, u64::MAX)?;
        let (held, assigned) = self.winner_work_material_totals(now).map_err(invalid)?;
        let room = u128::from(dealers.stock_cap);
        let used = held
            .checked_add(assigned)
            .and_then(|n| n.checked_add(u128::from(dealers.retained) + u128::from(peak[5])))
            .ok_or_else(|| invalid("shared TB1 retention overflow"))?;
        if used > room {
            return Ok(true);
        }
        let current = court.load_in_range(now, now)?.load.resources[5];
        if add(add(current, peak[2])?, supply.ordinary[5])? > supply.total[5] {
            return Ok(true);
        }
        let total =
            PhaseLoad { resources: supply.total, io: supply.io_available, transport: supply.transport_available };
        let ordinary = PhaseLoad { resources: supply.ordinary, ..PhaseLoad::default() };
        for w in &dealers.held {
            if w.last < now {
                continue;
            }
            if w.legacy && w.first <= last {
                return Ok(true);
            }
            let low = now.max(w.first);
            let t = if let Some(edges) = &w.edges {
                let first_edge = *edges.first().ok_or_else(|| invalid("empty live selected dealer stage"))?;
                let point = self.last_point().ok_or_else(|| invalid("missing selected TB1 admission parent"))?;
                // All remaining slots are normalized to this parent. Their
                // blue lower bounds increase with edge number, so the first
                // one covers their union. No upper bound on a multiparent
                // semantic edge is inferred from the DAA history.
                let mut reach = crate::palw_gc2::selected_calendar::bounds(point, first_edge, false)?;
                reach.daa_min = low;
                reach.daa_max = w.last;
                tb1.upper_at(reach)?
            } else {
                tb1.upper(low, w.last)?
            };
            let cl = court.load_in_range(low, w.last)?.load;
            let combined = cl.checked_add(PhaseLoad {
                resources: [u64::from(t[0] != 0 || t[1] != 0), 0, t[0], t[1], 0, t[2]],
                io: t[3],
                transport: t[4],
            })?;
            if !fits(total, ordinary, combined, w.load)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
fn add(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b).ok_or_else(|| invalid("shared native supply overflows"))
}
fn stage_load(s: &ConditionalStage) -> PhaseLoad {
    PhaseLoad { resources: s.demand, io: s.io, transport: s.transport }
}

/// Retained R12 terms are exact historical contracts. The prospective capacity
/// descriptor may add stock, while every other supply axis and old demand stays
/// unchanged. Arbitrary smaller supplies are never treated as predecessors.

/// Planning an existing signed policy uses its original phase codec. Actual
/// candidate dispatch below uses the active grid and all immutable Court rows.
fn calendar_for_policy(state: &PalwChainStateV2, policy: &FundingPolicy) -> io::Result<(u8, u64)> {
    use crate::palw_gc2::shared_court_schedule::{policy_id, PERIOD};
    if let Some(public) = state.gc2_public_activation()? {
        return Ok(public.calendar());
    }
    if policy.id()? == policy_id() { return Ok((PERIOD, UNIT_WIDTH)); }
    calendar_for_state(state)
}

fn check_shared_policy(state: &PalwChainStateV2, policy: &FundingPolicy,
    supply: crate::palw_state_v2::gc2_shared_calendar::SharedSupply) -> io::Result<()> {
    use crate::palw_gc2::shared_court_schedule::{policy_id, SHARED_SUPPLY};
    let id = policy.id()?;
    if !is_shared_id_for_state(state, id)? { return Err(invalid("invalid shared dealer funding policy")); }
    if policy.shared == supply { return Ok(()); }
    let historical = state.gc2_capacity()?.is_some() && id == policy_id() && policy.shared == SHARED_SUPPLY;
    let mut original = SHARED_SUPPLY;
    original.retained_bytes = supply.retained_bytes;
    if !historical || original != supply || supply.retained_bytes < SHARED_SUPPLY.retained_bytes {
        return Err(invalid("shared dealer supply differs from exact original or prospective policy"));
    }
    Ok(())
}

/// Physical ceiling for every booking on the selected-edge trial, including
/// the first one. The caller supplies no capacity or retention estimate.
impl PalwChainStateV2 {
    /// Existing GC2 and TB1 stock only. Fast Court accounts for its own
    /// reservations and winner material separately on the same selected state.
    pub(crate) fn fast_job_shared_stock(&self, daa: u64) -> io::Result<(u128, u64)> {
        self.kernel_route().ok_or_else(|| invalid("missing FastJob shared stock ledger"))?;
        let dealers = DealerCalendar::load(self, None)?;
        // DAA and blue progress independently. Preserve all reachable future
        // peaks and open cases, including those beyond the new job's deadline.
        let tb1 = SelectedRangeReader::new(self)?.upper(daa, u64::MAX)?[5];
        let retained = u128::from(dealers.retained)
            .checked_add(u128::from(tb1))
            .ok_or_else(|| invalid("FastJob shared retained byte count overflows"))?;
        Ok((retained, dealers.stock_cap))
    }

    /// Static ceiling for the private genesis inspector. This has no
    /// selected view and must never be used for live admission.
    #[cfg(feature = "private-integration-config")]
    pub fn tb1_preview_ceiling(params: &Params, daa: u64) -> io::Result<[u64; 9]> {
        if !params.is_paid_devnet() {
            return Err(invalid("expected a paid devnet preview"));
        }
        edge_supply(crate::palw_gc2::shared_court_schedule::supply_for_params_at(params, daa), params.max_block_mass, 0, 0, 0)
    }

    pub(crate) fn tb1_edge_supply(&self, params: &Params) -> io::Result<([u64; 9], [u64; 9])> {
        use crate::palw_gc2::shared_court_schedule as shared;
        let daa = self.last_point().ok_or_else(|| invalid("missing TB1 supply point"))?.daa_score;
        let supply = supply_for_state(self)?;
        if !shared::selected(params, daa) {
            use crate::palw_tb1::common_role::handover::generation::Rules;
            if !Rules::ordinary_edge_supply_at(params, daa) {
                return Err(invalid("TB1 supply requires an active shared or private ordinary contract"));
            }
            // The default numerical ceiling is not evidence of the absence
            // of other contracts. Reject stale or mixed GC2 ledger rows.
            self.check_gc2_protocol_profile(None)?;
        }
        if shared::supply_for_params_at(params, daa) != supply
            || calendar_for_state(self)? != shared::calendar_for_params_at(params, daa)
        {
            return Err(invalid("unbound TB1 shared supply"));
        }
        let dealers = DealerCalendar::load(self, None)?;
        let (held, assigned) = self.winner_work_material_totals(daa).map_err(invalid)?;
        // Keep the immutable ceiling separate from transient occupancy.
        // Releasing old stock later must not permanently shrink the book.
        Ok((edge_supply(supply, params.max_block_mass, 0, 0, 0)?,
            edge_supply(supply, params.max_block_mass, held, assigned, dealers.retained)?))
    }
}

fn edge_supply(
    supply: crate::palw_state_v2::gc2_shared_calendar::SharedSupply,
    mass_limit: u64, held: u128, assigned: u128, dealer: u64,
) -> io::Result<[u64; 9]> {
    let mut room = [0; 9];
    if supply.positions == 0 || supply.total[0] != 1 || supply.total[2..=4].iter().any(|&v| v > mass_limit) {
        return Err(invalid("invalid TB1 native limits"));
    }
    for (i, available) in room[..6].iter_mut().enumerate() {
        *available = supply.total[i].checked_sub(supply.ordinary[i]).ok_or_else(|| invalid("ordinary reserve exceeds supply"))?;
    }
    room[6] = supply.io_available;
    room[7] = supply.transport_available;
    let stock = u128::from(supply.retained_bytes).checked_sub(held)
        .and_then(|v| v.checked_sub(assigned)).and_then(|v| v.checked_sub(u128::from(dealer)))
        .ok_or_else(|| invalid("prior obligations exceed retained stock"))?;
    room[8] = u64::try_from(stock).map_err(io::Error::other)?;
    Ok(room)
}

#[test]
fn handover_ceiling_deducts_ordinary_and_held_material_once() {
    let mut supply = crate::palw_state_v2::gc2_shared_calendar::SharedSupply {
        positions: 8, total: [1, 11, 12, 13, 14, 15], ordinary: [0, 1, 2, 3, 4, 5],
        retained_bytes: 20, io_available: 17, transport_available: 18,
    };
    let room = edge_supply(supply, 14, 3, 4, 5).unwrap();
    assert_eq!(room, [1, 10, 10, 10, 10, 10, 17, 18, 8]);
    assert_eq!(edge_supply(supply, 14, 3, 4, 13).unwrap()[8], 0);
    assert!(edge_supply(supply, 14, 3, 4, 14).is_err());
    assert!(edge_supply(supply, 14, u128::MAX, 1, 1).is_err());
    assert!(edge_supply(supply, 13, 0, 0, 0).is_err());
    for i in 0..6 {
        let mut over = supply;
        over.ordinary[i] = over.total[i] + 1;
        assert!(edge_supply(over, 14, 0, 0, 0).is_err());
    }
    supply.total[0] = 2;
    assert!(edge_supply(supply, 14, 0, 0, 0).is_err());
    supply.total[0] = 1;
    supply.positions = 0;
    assert!(edge_supply(supply, 14, 0, 0, 0).is_err());
}

fn check_stock(state: &PalwChainStateV2, now: u64, old: u64, new: u64, tb1: u64, ceiling: u64) -> io::Result<()> {
    let (a, b) = state.winner_work_material_totals(now).map_err(invalid)?;
    let used = a
        .checked_add(b)
        .and_then(|x| x.checked_add(u128::from(old) + u128::from(new) + u128::from(tb1)))
        .ok_or_else(|| invalid("shared retained byte count overflows"))?;
    if new > ceiling {
        return Err(selected_calendar::no_capacity("this reservation alone exceeds the shared retention ceiling"));
    }
    if used > u128::from(ceiling) {
        return Err(selected_calendar::no_capacity("shared retained stock is occupied by active reservations on this parent; review again after a selected state change"));
    }
    Ok(())
}
pub(super) fn plan_units_for(
    state: &PalwChainStateV2,
    accepted: u64,
    exchange_until_blue: u64,
    policy: &FundingPolicy,
    stages: &[ConditionalStage; 7],
    retained: u64,
    exclude: Option<Hash64>,
) -> io::Result<Vec<UnitWindow>> {
    plan_with_court(state, accepted, exchange_until_blue, policy, stages, retained, exclude, None)
}
pub(super) fn plan_with_court(
    state: &PalwChainStateV2,
    accepted: u64,
    exchange_until_blue: u64,
    policy: &FundingPolicy,
    stages: &[ConditionalStage; 7],
    retained: u64,
    exclude: Option<Hash64>,
    projected: Option<(u64, u64, (u8, u8, u64), crate::palw_tb1::winner_capacity::ServiceVector, u64)>,
) -> io::Result<Vec<UnitWindow>> {
    let supply = supply_for_state(state)?;
    let (period, width) = calendar_for_policy(state, policy)?;
    check_shared_policy(state, policy, supply)?;
    if state.gc2_public_activation()?.is_some_and(|a| a.adoption_v2.is_some()) {
        return Err(selected_calendar::no_capacity("public PLAN6 uses conditional service on actual selected candidates; fixed DAA units are unavailable"));
    }
    let mut court = CourtPhaseCalendar::from_state(state)?;
    let additional = if let Some((first, last, turn, rate, stock)) = projected {
        court.include_projected_court(first, last, turn, rate)?;
        stock
    } else {
        0
    };
    let mut other = DealerCalendar::load(state, exclude)?;
    let mut tb1 = SelectedRangeReader::new(state)?;
    check_stock(state, accepted, other.retained, add(retained, additional)?, tb1.upper(accepted, u64::MAX)?[5], other.stock_cap)?;
    let horizon = stages
        .last()
        .unwrap()
        .deadline
        .checked_add(policy.retention_after_certificate_daa)
        .ok_or_else(|| invalid("shared Court horizon overflows"))?;
    let free = court.candidate_mask(accepted, horizon, period, width)?;
    let (eligible, _) =
        keep_future_court_phase(period, width, free, accepted, horizon, other.held.iter().map(|w| (w.first, w.last)))?;
    let specs = stages.map(|s| PhaseStage {
        earliest: s.earliest,
        deadline: s.deadline,
        delay: s.delay,
        units: s.units,
        load: stage_load(&s),
    });
    let point = state.last_point().ok_or_else(|| invalid("missing actual shared dealer parent"))?;
    let specs = funded_vss_source_stages(accepted, point.blue_score, exchange_until_blue, width, &specs)?;
    let total =
        PhaseLoad { resources: supply.total, io: supply.io_available, transport: supply.transport_available };
    let ordinary = PhaseLoad { resources: supply.ordinary, ..PhaseLoad::default() };
    let (_, windows) =
        plan_units_in_protected_phases(accepted, width, supply.positions, &specs, period, eligible, |low, high, own| {
            let old = court.load_in_range(low, high)?;
            if let Some(end) = old.blocked_through {
                return Ok(Some(end));
            }
            if let Some(end) = other.blocks(low, high)? {
                return Ok(Some(end));
            }
            let t = tb1.upper(low, high)?;
            let used = old.load.checked_add(PhaseLoad {
                resources: [u64::from(t[0] != 0 || t[1] != 0), 0, t[0], t[1], 0, t[2]],
                io: t[3],
                transport: t[4],
            })?;
            Ok((!fits(total, ordinary, used, own)?).then_some(high))
        })?;
    Ok(windows)
}
pub(super) fn agreed_windows(
    state: &PalwChainStateV2,
    accepted: u64,
    policy: &FundingPolicy,
    stages: &[ConditionalStage; 7],
    retained: u64,
    exclude: Option<Hash64>,
    prior: &shared_units::BookedUnits,
) -> io::Result<()> {
    let supply = supply_for_state(state)?;
    check_shared_policy(state, policy, supply)?;
    let mut court = CourtPhaseCalendar::from_state(state)?;
    let mut other = DealerCalendar::load(state, exclude)?;
    let mut tb1 = SelectedRangeReader::new(state)?;
    check_stock(state, accepted, other.retained, retained, tb1.upper(accepted, u64::MAX)?[5], other.stock_cap)?;
    let total =
        PhaseLoad { resources: supply.total, io: supply.io_available, transport: supply.transport_available };
    let ordinary = PhaseLoad { resources: supply.ordinary, ..PhaseLoad::default() };
    let mut windows = prior.windows();
    for stage in stages {
        for _ in 0..stage.units {
            let (low, high) = windows.next().ok_or_else(|| invalid("missing signed dealer unit window"))?;
            if low <= accepted {
                return Err(invalid("original dealer unit window already began"));
            }
            let old = court.load_in_range(low, high)?;
            let t = tb1.upper(low, high)?;
            let used = old.load.checked_add(PhaseLoad {
                resources: [u64::from(t[0] != 0 || t[1] != 0), 0, t[0], t[1], 0, t[2]],
                io: t[3],
                transport: t[4],
            })?;
            if old.blocked_through.is_some() || other.blocks(low, high)?.is_some() || !fits(total, ordinary, used, stage_load(stage))?
            {
                return Err(invalid("original shared dealer window no longer fits"));
            }
        }
    }
    Ok(())
}
pub(super) fn native_width(params: &Params, daa: u64) -> io::Result<()> {
    let supply = supply_for_params(params);
    let (_, width) = crate::palw_gc2::shared_court_schedule::calendar_for_params_at(params, daa);
    if params.mergeset_size_limit_history().upper_bound() != width
        || supply.total[2..=4].iter().any(|&x| x > params.max_block_mass)
    {
        return Err(invalid("shared funding ceiling differs from native marker or Mass bounds"));
    }
    Ok(())
}

// PLAN4 shares the source of reservations with the older DAA calendar. The
// older callers see signed DAA envelopes. New allocations normalize every
// live reservation to the current parent, including those with another origin.
use crate::{
    palw_gc2::selected_calendar::{self, SelectedAllocation},
    palw_state_v2::{PalwBlockContextV2, gc2_dealer_funding::StageWindow, gc2_dealer_reader::DealerGrant},
    palw_tb1::common_role::RoleSource,
};

/// Legacy TB1 windows protect freeze, short-freeze, release, publication and
/// predecessor certification in SelectedRangeReader. Keys and the final switch
/// have additional constraints in their native owners. If an opening is only
/// a commitment, preserve every still-possible position until it is opened.
#[path = "role_projection.rs"]
mod role_projection;

struct SuccessorProtection {
    opening_known: bool,
    keys: Option<std::ops::Range<u64>>,
    handover: std::ops::Range<u64>,
    last_handover_blue: u64,
}

impl SuccessorProtection {
    fn read(state: &PalwChainStateV2, epoch: &crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch)
        -> io::Result<Self>
    {
        use crate::palw_tb1::{rebootstrap::RecoveryPurpose, split_windows::Service};
        let round = epoch.round_ref(RecoveryPurpose::Role);
        let role = &epoch.plan.rounds[2];
        let booking = state.tb1_stage_reservation(epoch.assignment)?
            .ok_or_else(|| invalid("current ROLE has no selected reservation"))?;
        let split = booking.split_windows()?;
        let first_selection = match split {
            Some(s) => s.window(RecoveryPurpose::Role, Service::Certificate)
                .ok_or_else(|| invalid("signed ROLE publication window is missing"))?.start,
            None => role.release_from_daa,
        };
        let freeze = state.tb1_common_role_freeze(round)?;
        let selected = state.tb1_common_role_assignment(round)?;
        if let Some(s) = &selected {
            if freeze.as_ref().is_none_or(|f| f.id() != s.freeze || f.round != round) || s.round != round {
                return Err(invalid("selected successor differs from the signed ROLE freeze"));
            }
        }
        let mut pending_keys = selected.is_none();
        if let Some(s) = &selected {
            for (index, seat) in s.seats.iter().enumerate() {
                if let Some(k) = state.tb1_common_duty_keys(s.freeze, index as u8)? {
                    if k.assignment != s.freeze || k.seat != index as u8 || k.bond != seat.bond || k.operator != seat.operator {
                        return Err(invalid("recorded successor key differs from the selected seat"));
                    }
                } else {
                    pending_keys = true;
                }
            }
        }
        // A rolling predecessor authenticates the next schedule without having
        // selected future seats. Reuse its existing successor derivation. The
        // initial generation can have only the committed freeze policy here.
        let mut terms = freeze.as_ref().map(|f| f.terms.clone());
        let mut next = None;
        if let Some(current) = state.tb1_common_handover(round)? {
            if current.assignment != epoch.assignment || current.round() != round {
                return Err(invalid("retained ROLE opening belongs to another generation"));
            }
            let previous = state.tb1_common_role_freeze(current.source_round)?
                .ok_or_else(|| invalid("rolling successor lost its predecessor freeze"))?;
            let (opening, derived) = current.opening.successor(&previous.terms)
                .ok_or_else(|| invalid("invalid precommitted rolling successor"))?;
            if derived.policy_root() != role.freeze_policy
                || terms.as_ref().is_some_and(|t| t.policy_root() != derived.policy_root()) {
                return Err(invalid("rolling successor differs from the signed ROLE policy"));
            }
            terms = Some(derived);
            next = Some(opening);
        }
        let old_end = epoch.plan.rounds.iter().map(|r| r.deadline_exclusive_daa).max()
            .ok_or_else(|| invalid("missing predecessor windows"))?;
        let from = terms.as_ref().map_or(old_end, |t| old_end.max(t.service_from_daa));
        let until = terms.as_ref().map_or(u64::MAX, |t| t.service_until_exclusive);
        let mut end = until;
        let mut last_blue = u64::MAX;
        let opening_known = next.is_some();
        if let Some(opening) = next {
            for r in &opening.rounds {
                end = end.min(r.release_from_daa);
                last_blue = last_blue.min(r.vss_and_freeze_blue[0].checked_sub(2)
                    .ok_or_else(|| invalid("successor VSS cut leaves no handover margin"))?);
            }
        }
        Ok(Self {
            opening_known,
            keys: pending_keys.then_some(first_selection..until), handover: from..end, last_handover_blue: last_blue,
        })
    }

    fn occupies(&self, at: crate::palw_tb1::stage_capacity::SelectedPositionBounds) -> bool {
        let overlap = |r: &std::ops::Range<u64>| r.start < r.end && r.start <= at.daa_max && at.daa_min < r.end;
        self.keys.as_ref().is_some_and(overlap)
            || (at.blue_min <= self.last_handover_blue && overlap(&self.handover))
    }
}

/// Stage 4 requires two independent native owners. The 101 dealer slots
/// include Preparation/Close/Consent but cannot fund Original or G14. A
/// pair already on the selected ledger requires no future transport. No
/// legacy DAA-only row attests two distinct future marker positions for it.
fn check_original_capacity(state: &PalwChainStateV2, grant: &DealerGrant, scan_limit: u32) -> io::Result<()> {
    let manifest = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("missing selected GC2 manifest"))?;
    let route = state.kernel_route().ok_or_else(|| invalid("missing selected Original/G14 registry"))?;
    let prefix = crate::palw_state_v2::gc2_original_receipt::PREFIX;
    for (i, ((_, key), _)) in route.aux.range((TABLE, prefix.to_vec())..)
        .take_while(|((table, k), _)| *table == TABLE && k.starts_with(prefix)).enumerate()
    {
        if i >= scan_limit as usize { return Err(invalid("bounded selected Original/G14 search exhausted")); }
        let claim = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| invalid("invalid selected Original key"))?);
        let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("selected G14 lost its original source"))?;
        if source.work.registration_slot_key != grant.round.slot || source.deadline < grant.round.deadline_exclusive_daa {
            continue;
        }
        source.check_manifest(&manifest)?;
        let receipt = state.gc2_selected_original_receipt(claim)?.ok_or_else(|| invalid("selected Original lost its G14 receipt"))?;
        if receipt.original_block != source.original_block || source.subject.original_id != claim
            || receipt.subject != source.subject.subject_id().map_err(|_| invalid("invalid Original subject"))?
            || receipt.g14_block == source.original_block {
            return Err(invalid("selected Original/G14 prerequisite changes its native claim or source"));
        }
        // The actual Close chooses and verifies its Claim under the native rule.
        return Ok(());
    }
    Err(selected_calendar::no_capacity("Original/G14 require separate branch-qualified source reservations or an existing matching selected receipt"))
}

pub(in crate::palw_state_v2) fn selected_edge_limits(params: &Params, daa: u64) -> io::Result<(u32, Option<u64>)> {
    let profile = params.isolated_gc2_profile_at(daa)
        .filter(|_| crate::palw_gc2::shared_court_schedule::selected(params, daa))
        .ok_or_else(|| invalid("selected marker scheduling requires the active isolated profile"))?;
    native_width(params, daa)?;
    let reads = profile.manifest().history.max_parent_reads;
    let edges = reads.min(profile.manifest().history.max_parent_edges).min(selected_calendar::MAX_SELECTED_EDGES as u32);
    if edges == 0 { return Err(invalid("selected marker ancestry budget is empty")); }
    // Only one permitted raw parent implies the SecurityParent and the
    // GHOSTDAG selected parent necessarily coincide and the mergeset is empty
    // except for the parent. A quiet network does not imply this property.
    Ok((edges, (params.max_block_parents_history().upper_bound() == 1).then_some(1)))
}

impl PalwChainStateV2 {
    #[allow(clippy::too_many_arguments)]
    pub fn quote_selected_dealer_calendar(
        &self, params: &Params, origin: PalwBlockContextV2, parent_edge: u64,
        accepted_daa: u64, grant: &DealerGrant, policy: &FundingPolicy,
        windows: &[StageWindow; 7], exclude: Option<Hash64>, version: u16,
    ) -> io::Result<SelectedAllocation> {
        let (max_edges, edge_step) = selected_edge_limits(params, accepted_daa)?;
        let profile = params.isolated_gc2_profile_at(accepted_daa).ok_or_else(|| invalid("missing isolated dealer contract"))?;
        if grant.round.network != profile.manifest().network || grant.round.genesis != profile.manifest().genesis
            || grant.round.profile != profile.dealer_id() || !profile.active_at(origin.daa_score)
        {
            return Err(invalid("selected calendar grant does not match its isolated profile"));
        }
        let (stages, old_retained) = Self::prospective_dealer_stages_for_version(params, policy, windows, accepted_daa, version)?;
        let retained = conditional::selected_retention(policy, old_retained, version)?;
        plan_selected_stages(self, origin, parent_edge, accepted_daa, grant, policy,
            &stages, retained, max_edges, edge_step, params.max_block_mass, exclude, version)
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::palw_state_v2) fn plan_selected_stages(
    state: &PalwChainStateV2, origin: PalwBlockContextV2, parent_edge: u64, accepted_daa: u64,
    grant: &DealerGrant, policy: &FundingPolicy, stages: &[ConditionalStage; 7], retained: u64,
    max_edges: u32, edge_step: Option<u64>, native_mass_limit: u64, exclude: Option<Hash64>, version: u16,
) -> io::Result<SelectedAllocation> {
    selected_stages(state, origin, parent_edge, accepted_daa, grant, policy, stages, retained, max_edges,
        edge_step, native_mass_limit, exclude, version)
}

/// Funding arrives after PLAN admission. Reopen the original edge identifiers,
/// charging current selected obligations without shifting even a single unit.
#[allow(clippy::too_many_arguments)]
pub(in crate::palw_state_v2) fn check_remaining_selected(
    state: &PalwChainStateV2, origin: PalwBlockContextV2, parent_edge: u64, accepted_daa: u64,
    grant: &DealerGrant, policy: &FundingPolicy, stages: &[ConditionalStage; 7], retained: u64,
    max_edges: u32, edge_step: Option<u64>, native_mass_limit: u64, exclude: Hash64, booked: &SelectedAllocation,
) -> io::Result<()> {
    let route=state.kernel_route().ok_or_else(||invalid("missing conditional funding owner"))?;
    if conditional::read(route,exclude)?.is_none_or(|row|row.version()!=selected_calendar::CLAIM_VERSION) {
        return Err(invalid("GC2 funding has no original conditional reservation"));
    }
    check_selected_layout(state, origin, parent_edge, accepted_daa, grant, policy, stages,
        retained, max_edges, edge_step, native_mass_limit, Some(exclude), booked)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::palw_state_v2) fn check_selected_layout(
    state: &PalwChainStateV2, origin: PalwBlockContextV2, parent_edge: u64, accepted_daa: u64,
    grant: &DealerGrant, policy: &FundingPolicy, stages: &[ConditionalStage; 7], retained: u64,
    max_edges: u32, edge_step: Option<u64>, native_mass_limit: u64, exclude: Option<Hash64>, booked: &SelectedAllocation,
) -> io::Result<()> {
    if booked.origin != origin.block || booked.version != selected_calendar::CLAIM_VERSION {
        return Err(invalid("GC2 acceptance changed the selected origin or contract version"));
    }
    let current = selected_stages(state, origin, parent_edge, accepted_daa, grant, policy, stages, retained,
        max_edges, edge_step, native_mass_limit, exclude, booked.version)?;
    if &current != booked || current.commitment()? != booked.commitment()? {
        return Err(invalid("GC2 funding changes the original selected service or its authority"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn selected_stages(
    state: &PalwChainStateV2, origin: PalwBlockContextV2, parent_edge: u64, accepted_daa: u64,
    grant: &DealerGrant, policy: &FundingPolicy, stages: &[ConditionalStage; 7], retained: u64,
    max_edges: u32, edge_step: Option<u64>, native_mass_limit: u64, exclude: Option<Hash64>, version: u16,
) -> io::Result<SelectedAllocation> {
    use sha3::{Digest, Sha3_512};
    let point = state.last_point().ok_or_else(|| invalid("selected calendar parent is missing"))?;
    let policy_id = policy.id()?;
    let supply = supply_for_state(state)?;
    let (period, width) = calendar_for_policy(state, policy)?;
    let prospective_claim = match version {
        selected_calendar::VERSION => false,
        selected_calendar::CLAIM_VERSION => true,
        _ => return Err(invalid("unknown selected GC2 calendar version")),
    };
    if origin.block == Hash64::default() || (parent_edge == 0) != (origin.block == point.block)
        || parent_edge > u64::from(max_edges) || u64::from(max_edges) > selected_calendar::MAX_SELECTED_EDGES
        || !matches!(edge_step, None | Some(1))
    {
        return Err(invalid("selected dealer calendar scope, origin or native edge bound differs"));
    }
    check_shared_policy(state, policy, supply)?;
    if state.gc2_capacity()?.is_some_and(|c| c.funding_policy_id == policy_id) && !prospective_claim {
        return Err(invalid("prospective capacity requires the original PLAN6 contract"));
    }
    let single = edge_step.is_some();
    let range = selected_calendar::bounds(&origin, parent_edge, single)?;
    if !(range.blue_min..=range.blue_max).contains(&point.blue_score)
        || !(range.daa_min..=range.daa_max).contains(&point.daa_score)
        || accepted_daa < point.daa_score
    {
        return Err(invalid("selected parent coordinates do not fit the authenticated origin"));
    }
    if grant.round.slot == Hash64::default() || grant.exchange_from_blue <= point.blue_score
        || grant.exchange_from_blue >= grant.exchange_until_blue || grant.exchange_until_blue >= grant.round.close_blue_score
        || grant.round.release_from_daa >= grant.round.deadline_exclusive_daa
        || stages.iter().enumerate().any(|(i, s)| {
            let bad_start = if prospective_claim {
                s.earliest != origin.daa_score || s.deadline < accepted_daa
            } else {
                s.earliest <= accepted_daa || i >= 5 && s.earliest < grant.round.release_from_daa
            };
            bad_start || if i < 5 { s.deadline >= grant.round.release_from_daa } else { s.deadline >= grant.round.deadline_exclusive_daa }
        })
    {
        return Err(invalid("selected dealer stages exceed the original exchange or publication contract"));
    }
    let Some(RoleSource::Common(epoch)) = RoleSource::selected(state)? else {
        return Err(invalid("selected dealer calendar lacks the current common ROLE generation"));
    };
    let duty = state.tb1_common_service_duty(epoch.assignment).map_err(io::Error::other)?
        .ok_or_else(|| invalid("missing selected common service duty"))?;
    let authority = epoch.authority_id.ok_or_else(|| invalid("missing authenticated ROLE successor authority"))?;
    if grant.holder_keys != epoch.keys || grant.authority_anchor != epoch.activated_at
        || grant.round.deadline_exclusive_daa > duty.service_until_exclusive
        || !state.tb1_open_stage_assignments()?.contains(&epoch.assignment)
    {
        return Err(invalid("selected dealer stages or seats lie outside the original ROLE duty"));
    }
    if prospective_claim {
        if !state.tb1_event_service(epoch.assignment)? {
            return Err(invalid("conditional GC2 needs an authenticated event TB1 generation"));
        }
        let route = state.kernel_route().ok_or_else(|| invalid("missing conditional dealer ledger"))?;
        let manifest = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("missing isolated conditional dealer manifest"))?;
        let count: u32 = route.aux.get(&(TABLE, super::PLAN_COUNT.to_vec())).map(|v| borsh::from_slice(v)).transpose()?.unwrap_or(0);
        let owner = plan2::slot_reservation(route, grant.round.slot)?;
        match exclude {
            None if count >= manifest.dealer.max_trials => {
                return Err(selected_calendar::no_capacity("isolated dealer trial count reached its signed limit"));
            }
            None if owner.is_some() => return Err(invalid("conditional dealer registration slot already has a plan")),
            Some(id) if owner != Some((id, true)) => {
                return Err(invalid("conditional funding differs from the original registered slot owner"));
            }
            _ => {}
        }
        let reservation = state.tb1_stage_reservation(epoch.assignment)?.ok_or_else(|| invalid("conditional TB1 capacity is missing"))?;
        let panel_close = epoch.plan.rounds[1].vss_and_freeze_blue[5];
        // G14 can only follow the native PANEL short-freeze, release and
        // certificate. These are lower bounds, never allocated positions.
        if !claim_order_possible(point.blue_score, panel_close, grant.round.close_blue_score) {
            return Err(selected_calendar::no_capacity(
                "source has no possible Original before PANEL and G14 after its certificate before GC2 Close",
            ));
        }
        let other = DealerCalendar::load(state, exclude)?;
        let tb1_stock = SelectedRangeReader::new(state)?.upper(accepted_daa, u64::MAX)?[5];
        check_stock(state, accepted_daa, other.retained, retained, tb1_stock, other.stock_cap)?;
        let total =
            PhaseLoad { resources: supply.total, io: supply.io_available, transport: supply.transport_available };
        let ordinary = PhaseLoad { resources: supply.ordinary, ..PhaseLoad::default() };
        for stage in stages {
            if !fits(total, ordinary, PhaseLoad::default(), stage_load(stage))? {
                return Err(selected_calendar::no_capacity("individual signed stage cannot fit beside ordinary processing"));
            }
        }
        let round = &grant.round;
        let authority_terms = (grant.authority_anchor, epoch.epoch_number, epoch.assignment, authority, reservation.id());
        let grant_window = (
            grant.exchange_from_blue,
            grant.exchange_until_blue,
            round.close_blue_score,
            round.release_from_daa,
            round.deadline_exclusive_daa,
        );
        // Commit the selected public calendar alongside the original funding offer.
        // Keep the preimage of every earlier authorization exactly as signed.
        let mut hasher = Sha3_512::new();
        if let Some(activation) = state.gc2_public_activation()?.filter(|a| a.adoption_v2.is_some()) {
            hasher.update(b"MISAKA/testnet-12/GC2/conditional-service-terms/v2");
            hasher.update(activation.id().map_err(|_| invalid("invalid public GC2 activation"))?.as_byte_slice());
        } else {
            hasher.update(b"MISAKA/PALW/GC2/conditional-service-terms/v6");
        }
        let terms = Hash64::from_bytes(
            hasher
                .chain_update(borsh::to_vec(&(
                    (origin.block, origin.blue_score, origin.daa_score),
                    policy_id,
                    stages,
                    native_mass_limit,
                    retained,
                    (round.network, round.genesis, round.profile, round.slot, round.roster_root),
                    authority_terms,
                    grant_window,
                    &grant.holder_keys,
                    &grant.channel_keys,
                ))?)
                .finalize()
                .into(),
        );
        let allocation = SelectedAllocation {
            version,
            origin: origin.block,
            terms,
            units: Vec::new(),
            conditional: Some(selected_calendar::ConditionalQuota { stage_units: stages.map(|s| s.units), original: 1, g14: 1 }),
        };
        allocation.commitment()?;
        return Ok(allocation);
    }
    let successor = SuccessorProtection::read(state, &epoch)?;
    let horizon = stages[6].deadline.checked_add(policy.retention_after_certificate_daa)
        .ok_or_else(|| invalid("selected dealer retention horizon overflows"))?;
    let mut court = CourtPhaseCalendar::from_state(state)?;
    let mut other = DealerCalendar::load(state, exclude)?;
    let mut tb1 = SelectedRangeReader::new(state)?;
    let total = PhaseLoad { resources: supply.total, io: supply.io_available, transport: supply.transport_available };
    let ordinary = PhaseLoad { resources: supply.ordinary, ..PhaseLoad::default() };
    let (role_booking, role_positions) = role_projection::reserve(state, &epoch, &successor, point, parent_edge, single, max_edges, stages[6].deadline,
        |carrier, edge, at| {
            other.charge()?;
            let delta = edge.checked_sub(parent_edge).ok_or_else(|| invalid("ROLE edge before selected parent"))?;
            if other.held.iter().any(|w| match &w.edges {
                Some(edges) => edges.binary_search(&delta).is_ok(),
                None => w.first <= at.daa_max && at.daa_min <= w.last,
            }) || !tb1.role_marker_free(epoch.assignment, carrier.priced_phase(), at)? {
                return Ok(false);
            }
            let prior = court.load_in_range(at.daa_min, at.daa_max)?;
            if prior.blocked_through.is_some() { return Ok(false); }
            let t = tb1.upper_at(at)?;
            // An existing ROLE slice prices this carrier. Preserve the rest of
            // the original row, the ordinary lane and all Court verification.
            // No R13 per-marker vector is signed for a successor key or the
            // final activation packet. Transport bytes alone do not prove fit.
            if carrier.priced_phase().is_none() {
                return Err(selected_calendar::no_capacity(format!("ROLE {carrier:?}: original contract has no independent per-marker resource vector")));
            }
            // R13 checks a funded template's non-contextual Mass. It does
            // not enforce that template's contextual UTXO storage cap on the
            // original carrier. Only the native block limit is guaranteed.
            let bytes = t[1].div_ceil(crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR);
            let priced = PhaseLoad { resources: [1, bytes, t[0], t[1], native_mass_limit, t[2]], io: t[3], transport: t[4] };
            if native_mass_limit > total.resources[4].saturating_sub(ordinary.resources[4]) {
                return Err(selected_calendar::no_capacity(
                    format!("ROLE {carrier:?}: original carrier has no contextual storage Mass bound inside the ordinary reserve")));
            }
            fits(total, ordinary, prior.load, priced)
        })?;
    selected_calendar::check_opening(point, stages[0].earliest, 0)?;
    let stock = tb1.upper(accepted_daa, u64::MAX)?[5];
    check_stock(state, accepted_daa, other.retained, retained, stock, other.stock_cap)?;
    let free = court.candidate_mask(accepted_daa, horizon, period, width)?;
    let (eligible, _) = keep_future_court_phase(period, width, free, accepted_daa, horizon,
        other.held.iter().map(|w| (w.first, w.last)))?;
    let mut available = |edge, range: crate::palw_tb1::stage_capacity::SelectedPositionBounds, load| {
            if role_positions.binary_search_by_key(&edge, |p| p.edge).is_ok() || successor.occupies(range) {
                return Ok(false);
            }
            let low = range.daa_min;
            let high = range.daa_max;
            for phase in 0..period {
                if eligible & (1u16 << phase) == 0
                    && turn_conflict((period, phase, width), low, high, accepted_daa, horizon)?.is_some()
                {
                    return Ok(false);
                }
            }
            other.charge()?;
            if other.held.iter().any(|w| match &w.edges {
                Some(reserved) => edge.checked_sub(parent_edge).is_some_and(|n| reserved.binary_search(&n).is_ok()),
                None => w.first <= high && low <= w.last,
            }) {
                return Ok(false);
            }
            let prior = court.load_in_range(low, high)?;
            if prior.blocked_through.is_some() { return Ok(false); }
            let t = tb1.upper_at(range)?;
            let combined = prior.load.checked_add(PhaseLoad {
                resources: [u64::from(t[0] != 0 || t[1] != 0), 0, t[0], t[1], 0, t[2]],
                io: t[3], transport: t[4],
            })?;
            fits(total, ordinary, combined, load)
        };
    let units=selected_calendar::place(point,parent_edge,single,max_edges,stages,grant.exchange_until_blue,grant.round.close_blue_score,
        |edge,range,stage|available(edge,range,stage_load(stage)))?;
    check_original_capacity(state,grant,max_edges)?;
    // Data derived from the signed allocation (grant authorization, payment
    // budget and reservation ID) is deliberately absent from this preimage.
    let round = &grant.round;
    let terms = Hash64::from_bytes(Sha3_512::new()
        .chain_update(b"MISAKA/PALW/GC2/selected-marker-terms/v4")
        .chain_update(borsh::to_vec(&(
            (origin.block, origin.blue_score, origin.daa_score), policy_id, stages, native_mass_limit,
            (round.network, round.genesis, round.profile, round.slot, round.roster_root),
            (grant.authority_anchor, epoch.epoch_number, epoch.assignment, authority, role_booking, &role_positions),
            (grant.exchange_from_blue, grant.exchange_until_blue, round.close_blue_score, round.release_from_daa, round.deadline_exclusive_daa),
        ))?).finalize().into());
    let allocation = SelectedAllocation { version, origin: origin.block, terms, units, conditional:None };
    allocation.commitment()?;
    Ok(allocation)
}

/// At minimum the PANEL certificate at cut+6 must already belong to
/// the G14 candidate's selected parent, and that G14 must belong to the
/// GC2 Close candidate's selected parent. Worker observation, native
/// acceptance or lack of room can add further edges.
fn claim_order_possible(parent_blue: u64, panel_close: u64, gc2_close: u64) -> bool {
    parent_blue < panel_close && panel_close.checked_add(7).is_some_and(|g14| g14 < gc2_close)
}

type ActualRoom = ([u64; 6], u64, u64);

/// Residual service on this actual next selected header. Conditional
/// obligations have no interval claims on future free markers.
fn actual_room(state: &PalwChainStateV2, blue: u64, daa: u64) -> io::Result<Option<ActualRoom>> {
    actual_room_for(state, blue, daa, None)
}

fn actual_room_for(
    state: &PalwChainStateV2, blue: u64, daa: u64,
    handover: Option<&crate::palw_tb1::carriage_block::budget::HandoverTurn>,
) -> io::Result<Option<ActualRoom>> {
    let supply = supply_for_state(state)?;
    let (period, width) = calendar_for_state(state)?;
    let parent = state.last_point().ok_or_else(|| invalid("missing selected parent for conditional service"))?;
    if blue <= parent.blue_score || daa < parent.daa_score {
        return Ok(None);
    }
    let dealers = DealerCalendar::load(state, None)?;
    if dealers.held.iter().any(|w| match &w.edges {
        Some(edges) => edges.binary_search(&1).is_ok(),
        None => w.first <= daa && daa <= w.last,
    }) {
        return Ok(None);
    }
    let mut court = CourtPhaseCalendar::from_state(state)?;
    let protected = court.load_in_range(daa, daa)?;
    if protected.blocked_through.is_some() {
        return Ok(None);
    }
    // Account for the other phases of the same actual Court cycle. Two
    // already admitted Courts meet the existing counterpart reservation.
    let cycle_end = daa.saturating_add(u64::from(period) * width - 1);
    let free = court.candidate_mask(daa, cycle_end, period, width)?;
    let eligible = match keep_future_court_phase(period, width, free, daa, cycle_end, dealers.held.iter().map(|w| (w.first, w.last))) {
        Ok((mask, _)) => mask,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
        Err(e) => return Err(e),
    };
    let phase = ((daa / width) % u64::from(period)) as u32;
    if eligible & (1u16 << phase) == 0 {
        return Ok(None);
    }
    let bounds = crate::palw_tb1::stage_capacity::SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: daa, daa_max: daa };
    let mut reader = SelectedRangeReader::new(state)?;
    let mut t = reader.upper_at(bounds)?;
    if let Some(turn) = handover {
        // A selected predecessor's HCR already owns its phase-seven rate.
        // Preserve every other funded marker, including overlapping ROLEs.
        if !reader.role_marker_free(turn.assignment(), Some(7), bounds)? {
            return Ok(None);
        }
        t = turn.residual(t)?;
    } else if t[0] != 0 || t[1] != 0 {
        return Ok(None);
    }
    let tb1 = PhaseLoad { resources: [0, 0, t[0], t[1], 0, t[2]], io: t[3], transport: t[4] };
    let used = protected.load.checked_add(tb1)?.checked_add(PhaseLoad { resources: supply.ordinary, ..PhaseLoad::default() })?;
    let mut left = [0; 6];
    for (axis, room) in left.iter_mut().enumerate() {
        let Some(value) = supply.total[axis].checked_sub(used.resources[axis]) else { return Ok(None) };
        *room = value;
    }
    let Some(io) = supply.io_available.checked_sub(used.io) else { return Ok(None) };
    let Some(transport) = supply.transport_available.checked_sub(used.transport) else { return Ok(None) };
    Ok((left[0] > 0).then_some((left, io, transport)))
}

fn fits_actual(room: ActualRoom, demand: PhaseLoad, background: [u64; 2]) -> bool {
    demand.resources.iter().zip(room.0).all(|(need, available)| *need <= available)
        && room.1.checked_sub(demand.io).is_some_and(|left| background[0] <= left)
        && room.2.checked_sub(demand.transport).is_some_and(|left| background[1] <= left)
}

impl PalwChainStateV2 {
    /// Presentation of a service still needs the paid native source, its
    /// actual predecessor receipts, the selected-branch quota and the
    /// one-marker check on the complete candidate.
    pub fn gc2_conditional_service_at(&self, id: Hash64, blue: u64, daa: u64, service: u8) -> io::Result<bool> {
        self.gc2_stage_with_background_at(id, blue, daa, service, [0, 0])
    }

    /// Include the measured ordinary I/O and transport for this exact body.
    /// Outer native validation checks the corresponding ordinary Mass lanes.
    pub fn gc2_stage_with_background_at(&self, id: Hash64, blue: u64, daa: u64, service: u8, background: [u64; 2]) -> io::Result<bool> {
        let Some(route) = self.kernel_route() else { return Ok(false) };
        let Some(book) = conditional::read(route, id)? else { return Ok(false) };
        if book.version() != selected_calendar::CLAIM_VERSION {
            return Ok(false);
        }
        let Some(pending) = plan2::read_pending(route, id)? else { return Err(invalid("missing conditional service grant")) };
        if daa >= pending.grant.round.deadline_exclusive_daa || !route.aux.contains_key(&(TABLE, key(FUNDING_KEY, id))) {
            return Ok(false);
        }
        if service >= 7 {
            return match service {
                7 | 8 => Ok(blue < pending.grant.round.close_blue_score
                    && super::selected_slots::conditional_claim_available(route, id, service)?
                    && super::selected_slots::conditional_claim_within_phase(route, id, daa)?
                    && actual_room(self, blue, daa)?.is_some_and(|r| fits_actual(r, PhaseLoad::default(), background))),
                _ => Err(invalid("unknown conditional service")),
            };
        }
        let stage = book.stage(usize::from(service)).ok_or_else(|| invalid("missing conditional stage"))?;
        if !(stage.earliest..=stage.deadline).contains(&daa) {
            return Ok(false);
        }
        Ok(actual_room(self, blue, daa)?.is_some_and(|room| fits_actual(room, stage_load(&stage), background)))
    }

    /// Exact residuals after all other owners on the selected candidate.
    /// The Original/G14 verifier compares the complete real transaction
    /// group and the signed winner's additional work against this result.
    pub fn gc2_conditional_claim_room(&self, id: Hash64, blue: u64, daa: u64) -> io::Result<Option<([u64; 6], u64, u64)>> {
        let Some(r) = self.kernel_route() else { return Ok(None) };
        let Some(book) = conditional::read(r, id)? else { return Ok(None) };
        if book.version() != selected_calendar::CLAIM_VERSION || !r.aux.contains_key(&(TABLE, key(FUNDING_KEY, id))) {
            return Ok(None);
        }
        let pending = plan2::read_pending(r, id)?.ok_or_else(|| invalid("conditional claim grant disappeared"))?;
        let grant = &pending.grant;
        if blue >= grant.round.close_blue_score || daa >= grant.round.deadline_exclusive_daa
            || !super::selected_slots::conditional_claim_within_phase(r, id, daa)?
        {
            return Ok(None);
        }
        actual_room(self, blue, daa)
    }

    pub(crate) fn tb1_conditional_packet_room(
        &self, blue: u64, daa: u64, demand: [u64; 6], io: u64, transport: u64, background: [u64; 2],
    ) -> io::Result<bool> {
        Ok(actual_room(self, blue, daa)?.is_some_and(|room| fits_actual(room, PhaseLoad { resources: demand, io, transport }, background)))
    }

    pub(crate) fn tb1_handover_packet_room(
        &self, blue: u64, daa: u64, turn: &crate::palw_tb1::carriage_block::budget::HandoverTurn,
        demand: [u64; 6], io: u64, transport: u64,
    ) -> io::Result<bool> {
        Ok(actual_room_for(self, blue, daa, Some(turn))?
            .is_some_and(|room| fits_actual(room, PhaseLoad { resources: demand, io, transport }, [0; 2])))
    }
}

#[cfg(test)]
mod conditional_capacity_tests {
    use super::*;
    #[test]
    fn even_the_earliest_g14_has_a_distinct_source_before_gc2_close() {
        assert!(claim_order_possible(100, 200, 208));
        assert!(!claim_order_possible(100, 200, 207));
        assert!(!claim_order_possible(200, 200, 208));
        assert!(!claim_order_possible(1, u64::MAX - 2, u64::MAX));
    }

    #[test]
    fn fast_job_stock_requires_both_ledgers_and_protects_future_tb1_phases() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        use crate::palw_tb1::{
            rebootstrap::{RecoveryPlan, RecoveryRound},
            stage_capacity::{ACTIVE, Policy, RECORD, Reservation, Resources},
        };
        let h = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        state.last_point = Some(PalwBlockContextV2 { block: h(3), blue_score: 9, daa_score: 10, subsidy: 0 });
        assert!(state.fast_job_shared_stock(10).is_err());
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let cap = supply_for_state(&state).unwrap().retained_bytes;
        assert_eq!(state.fast_job_shared_stock(10).unwrap(), (0, cap));
        assert!(state.fast_job_shared_stock(9).is_err());

        let id = h(4);
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, ACTIVE.to_vec()), borsh::to_vec(&vec![id]).unwrap());
        assert!(state.fast_job_shared_stock(10).is_err());
        let plan = RecoveryPlan {
            suite: h(5), roster: h(6),
            rounds: std::array::from_fn(|_| RecoveryRound {
                vss_and_freeze_blue: [10, 11, 12, 13, 14, 17],
                release_from_daa: 20, deadline_exclusive_daa: 26, freeze_policy: h(7),
            }),
        };
        let policy = Policy {
            partition: Resources([100; 6]), phases: [[Resources([2, 3, 4, 5, 6, 1]); 9]; 3],
            max_open_assignments: 2, short_freeze: false, authenticated_handover: false, original_window: false,
        };
        let row = Reservation::make(&policy, id, &plan, 9, 10, 30, 1).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(RECORD, id)), borsh::to_vec(&row).unwrap());
        // Each of three purposes can hold one blue phase, two future DAA
        // phases and its evidence at once. DAA advancing alone cannot free blue.
        assert_eq!(state.fast_job_shared_stock(10).unwrap(), (12, cap));
        assert_eq!(state.fast_job_shared_stock(26).unwrap(), (6, cap));
        assert_eq!(state.fast_job_shared_stock(30).unwrap(), (3, cap));
        let open = crate::palw_state_v2::bmr1::common_tb1::OPEN_CASE;
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(open, id)), Vec::new());
        assert_eq!(state.fast_job_shared_stock(u64::MAX).unwrap(), (6, cap));
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(FUNDING_KEY, h(8))), Vec::new());
        assert!(state.fast_job_shared_stock(10).is_err());
    }

    #[test]
    fn repeated_daa_can_serve_actual_edges_and_a_protected_turn_can_clear() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let h = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        state.last_point = Some(PalwBlockContextV2 { block: h(3), blue_score: 100, daa_score: 0, subsidy: 0 });
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let room = actual_room(&state, 101, 0).unwrap().unwrap();
        assert_eq!(room.0[0], 1);
        assert_eq!(room.0[3], 400_000);
        assert!(actual_room(&state, 102, 35).unwrap().is_none());
        assert_eq!(actual_room(&state, 103, 40).unwrap().unwrap(), room);
        let fits = |blue, daa, background| {
            state.tb1_conditional_packet_room(blue, daa, room.0, room.1, room.2, background).unwrap()
        };
        assert!(fits(101, 0, [0, 0]));
        assert!(!fits(102, 35, [0, 0]));
        assert!(fits(103, 40, [0, 0]));
        assert!(!fits(103, 40, [1, 0]));
        assert!(!fits(103, 40, [0, 1]));
        assert!(actual_room(&state, 100, 0).unwrap().is_none());
    }

    #[test]
    fn conditional_bandwidth_charges_the_same_candidates_ordinary_transactions() {
        let room = ([1; 6], u64::MAX, 300);
        let packet = PhaseLoad { io: u64::MAX - 5, transport: 240, ..PhaseLoad::default() };
        assert!(fits_actual(room, packet, [5, 60]));
        assert!(!fits_actual(room, packet, [6, 60]));
        assert!(!fits_actual(room, packet, [5, 61]));
        assert!(!fits_actual(room, packet, [u64::MAX, 0]));
        assert!(!fits_actual(room, PhaseLoad::default(), [0, 301]));
    }

    #[test]
    fn native_group_must_fit_all_independent_residual_limits() {
        let room = ([1, 100, 200, 300, 400, 500], 87, 86);
        let demand = PhaseLoad { resources: room.0, io: 87, transport: 86 };
        assert!(fits_actual(room, demand, [0, 0]));
        for axis in 0..6 {
            let mut d = demand;
            d.resources[axis] += 1;
            assert!(!fits_actual(room, d, [0, 0]));
        }
        assert!(!fits_actual(room, PhaseLoad { io: 88, ..demand }, [0, 0]));
        assert!(!fits_actual(room, PhaseLoad { transport: 87, ..demand }, [0, 0]));
    }
}
