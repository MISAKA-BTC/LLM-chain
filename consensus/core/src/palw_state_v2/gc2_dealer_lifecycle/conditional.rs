//! A PLAN3 reservation protects possible service throughout its signed DAA ranges.
use super::super::{gc2_dealer_funding::FundingPolicy, gc2_shared_calendar::ExistingGc2Capacity};
use super::*;
use crate::{
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::{
        stage_capacity::{self, SelectedPositionBounds},
        winner_capacity::gc2_budget::{
            CarrierStage, PositionSupply,
            conditional::{self, ConditionalStage},
        },
    },
};

pub(in crate::palw_state_v2) const PREFIX: &[u8] = b"gc2/dealer-conditional-capacity/v3/";
#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_state_v2) struct ConditionalBooking {
    version: u16,
    profile: Hash64,
    reservation: Hash64,
    policy: Hash64,
    source: Hash64,
    sponsor: Hash64,
    retained_bytes: u64,
    stages: [ConditionalStage; 7],
}
pub(super) fn selected_retention(policy: &FundingPolicy, legacy_total: u64, version: u16) -> io::Result<u64> {
    let old = super::shared_units::BookedUnits::retained_bytes_for(policy)?;
    let extra = if version == plan2::EVENT_VERSION { super::selected_slots::CLAIM_RETENTION } else { 0 };
    legacy_total
        .checked_sub(old)
        .and_then(|n| n.checked_add(super::selected_slots::RETAINED_BYTES))
        .and_then(|n| n.checked_add(extra))
        .ok_or_else(|| invalid("selected calendar storage reservation overflows"))
}
impl ConditionalBooking {
    const WIRE_BYTES: usize = 2 + 5 * 64 + 8 + 7 * (3 * 8 + 2 + 6 * 8 + 2 * 8);
    const ROW_BYTES: u64 = (1 + 4 + PREFIX.len() + 64 + 4 + Self::WIRE_BYTES) as u64;
    fn retention(policy: &FundingPolicy, stock: u64) -> io::Result<u64> {
        let publication =
            super::super::gc2_dealer_publication::publication_retained_bytes(std::array::from_fn(|i| policy.stage[i].units))?;
        let payments = super::super::gc2_dealer_publication::payment::payment_retained_bytes(policy)?;
        let units = super::shared_units::BookedUnits::retained_bytes_for(policy)?;
        stock
            .checked_add(units)
            .and_then(|n| n.checked_add(plan2::PlanAuthorizationV2::RETAINED_BYTES))
            .and_then(|n| n.checked_add(Self::ROW_BYTES))
            .and_then(|n| n.checked_add(publication))
            .and_then(|n| n.checked_add(payments))
            .ok_or_else(|| invalid("PLAN3 retention overflows"))
    }
    pub(super) fn version(&self) -> u16 {
        self.version
    }
    pub(super) fn policy_id(&self) -> Hash64 {
        self.policy
    }
    pub(super) fn stages(&self) -> &[ConditionalStage; 7] {
        &self.stages
    }
    pub fn retained_bytes(&self) -> u64 {
        self.retained_bytes
    }
    pub(in crate::palw_state_v2) fn sponsor(&self) -> Hash64 {
        self.sponsor
    }
    pub(in crate::palw_state_v2) fn stage(&self, i: usize) -> Option<ConditionalStage> {
        self.stages.get(i).copied()
    }

    pub(super) fn for_plan(
        params: &Params,
        state: &PalwChainStateV2,
        point: &PalwBlockContextV2,
        plan: &DealerPlan,
        opening: &plan2::PlanAuthorizationV2,
        fees: u64,
    ) -> io::Result<(Self, Option<super::shared_units::BookedUnits>)> {
        let pending = &plan.funding;
        let policy = &pending.policy;
        let (required, stock) = policy.original_service_quote()?;
        if fees < required || !plan2::uses_conditional_funding(opening.version) {
            return Err(invalid("PLAN3 conditional service is unfunded"));
        }
        let mut stages = Vec::with_capacity(7);
        for (i, (window, row)) in plan.terms.stages.iter().zip(&policy.stage).enumerate() {
            if i < 5 && window.deadline_daa >= pending.grant.round.release_from_daa
                || i >= 5
                    && (opening.version != crate::palw_gc2::selected_calendar::CLAIM_VERSION
                        && window.earliest_daa < pending.grant.round.release_from_daa
                        || window.deadline_daa >= pending.grant.round.deadline_exclusive_daa)
            {
                return Err(invalid("PLAN3 stage exceeds its original publication interval"));
            }
            stages.push(CarrierStage {
                envelope: &row.envelope,
                earliest_daa: window.earliest_daa,
                deadline_daa: window.deadline_daa,
                after_previous_daa: row.after_previous_daa,
                units: row.units,
                verification: row.verification_units,
                io: row.io_bytes,
                transport: row.transport_bytes,
            });
        }
        let retention = Self::retention(policy, stock)?;
        let selected = plan2::uses_selected_funding(opening.version);
        let retention = if selected { selected_retention(policy, retention, opening.version)? } else { retention };
        let booking = Self {
            version: opening.version,
            profile: opening.protocol_profile,
            reservation: plan.terms.reservation,
            policy: plan.terms.capacity_policy,
            source: opening.packet_commitment,
            sponsor: kaspa_hashes::blake2b_512_address_payload(&plan.sponsor),
            retained_bytes: retention,
            stages: conditional::derive_for_version(params, point.daa_score, &stages, policy.shared.positions, opening.version)?,
        };
        if selected {
            return Ok((booking, None));
        }
        if crate::palw_gc2::shared_court_schedule::is_shared_id_for_state(state, booking.policy)? {
            super::shared_supply::native_width(params, point.daa_score)?;
            let planned = super::shared_supply::plan_units_for(
                state,
                point.daa_score,
                pending.grant.exchange_until_blue,
                policy,
                &booking.stages,
                retention,
                None,
            )?;
            let mut windows: [Vec<[u64; 2]>; 7] = Default::default();
            for w in planned {
                windows[usize::from(w.stage)].push([w.first, w.last]);
            }
            let units = super::shared_units::BookedUnits::new(
                opening,
                policy,
                &booking.stages,
                crate::palw_gc2::shared_court_schedule::UNIT_WIDTH,
                &windows,
            )?;
            return Ok((booking, Some(units)));
        }
        booking.check_supply(params, state, policy)?;
        Ok((booking, None))
    }

    pub(in crate::palw_state_v2) fn check_funding(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        point: &PalwBlockContextV2,
        terms: &FundingTerms,
        policy: &FundingPolicy,
        fees: u64,
    ) -> io::Result<()> {
        if self.reservation != terms.reservation
            || self.policy != policy.id()?
            || fees < policy.original_service_quote()?.0
            || self.stages.iter().zip(&terms.stages).any(|(s, w)| {
                (s.earliest, s.deadline) != (w.earliest_daa, w.deadline_daa)
                    || if self.version == crate::palw_gc2::selected_calendar::CLAIM_VERSION {
                        point.daa_score < w.earliest_daa || point.daa_score > w.deadline_daa
                    } else {
                        w.earliest_daa <= point.daa_score
                    }
            })
        {
            return Err(invalid("PLAN3 funding changes its original conditional reservation"));
        }
        if plan2::uses_selected_funding(self.version) {
            // The caller checked the signed allocation on the actual funding parent.
            return Ok(());
        }
        if crate::palw_gc2::shared_court_schedule::is_shared_id(self.policy) {
            super::shared_supply::native_width(params, point.daa_score)?;
            let route = state.kernel_route().ok_or_else(|| invalid("missing shared dealer state"))?;
            let units = super::shared_units::read(route, self.reservation)?.ok_or_else(|| invalid("missing shared dealer units"))?;
            return super::shared_supply::agreed_windows(
                state,
                point.daa_score,
                policy,
                &self.stages,
                self.retained_bytes,
                Some(self.reservation),
                &units,
            );
        }
        self.check_supply(params, state, policy)
    }

    fn check_supply(&self, params: &Params, state: &PalwChainStateV2, policy: &FundingPolicy) -> io::Result<()> {
        let point = state.last_point().ok_or_else(|| invalid("PLAN3 native parent unavailable"))?;
        let shared = policy.shared;
        let (registered, assigned) = state.winner_work_material_totals(point.daa_score).map_err(invalid)?;
        let court_stock = registered
            .checked_add(assigned)
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| invalid("PLAN3 Court stock overflows"))?;
        let (court, court_marker) = state.gc2_legacy_court_load(point.daa_score).map_err(invalid)?;
        for window in &self.stages {
            let low = window.earliest;
            let high = window.deadline;
            let other = state.gc2_capacity_with_pending_exclusion(low, high, Some(self.reservation))?;
            let tb1 = stage_capacity::selected_position_upper_bounds(
                state,
                &[SelectedPositionBounds { blue_min: point.blue_score, blue_max: u64::MAX, daa_min: low, daa_max: high }],
            )?
            .first()
            .ok_or_else(|| invalid("PLAN3 shared TB1 bounds unavailable"))?
            .0;
            let supply = PositionSupply {
                total: shared.total,
                ordinary: shared.ordinary,
                tb1: [u64::from(tb1[0] != 0 || tb1[1] != 0), 0, tb1[0], tb1[1], 0, tb1[2]],
                court: [u64::from(court_marker), 0, court.compute_mass, court.transient_mass, 0, court.verification_units],
                gc2: other.resources,
                remaining_io: shared
                    .io_available
                    .checked_sub(tb1[3])
                    .and_then(|n| n.checked_sub(other.io))
                    .ok_or_else(|| invalid("PLAN3 I/O exhausted"))?,
                remaining_transport: shared
                    .transport_available
                    .checked_sub(tb1[4])
                    .and_then(|n| n.checked_sub(other.transport))
                    .ok_or_else(|| invalid("PLAN3 transport exhausted"))?,
            };
            let mut own = ExistingGc2Capacity::default();
            self.add_load(low, high, None, &mut own)?;
            conditional::check_supply(params, &supply, own.resources, own.io, own.transport)?;
            let stock = other
                .retained_bytes
                .checked_add(self.retained_bytes)
                .and_then(|n| n.checked_add(tb1[5]))
                .and_then(|n| n.checked_add(court_stock))
                .ok_or_else(|| invalid("PLAN3 stock overflows"))?;
            if stock > shared.retained_bytes {
                return Err(invalid("PLAN3 retained stock exhausted"));
            }
        }
        Ok(())
    }

    fn add_load(
        &self,
        low: u64,
        high: u64,
        booked: Option<&super::shared_units::BookedUnits>,
        out: &mut ExistingGc2Capacity,
    ) -> io::Result<()> {
        for (i, stage) in self.stages.iter().enumerate() {
            if !booked.map_or_else(|| stage.overlaps(low, high), |u| u.overlaps_stage(i, low, high)) {
                continue;
            }
            for (sum, amount) in out.resources.iter_mut().zip(stage.demand) {
                *sum = add(*sum, amount)?;
            }
            out.io = add(out.io, stage.io)?;
            out.transport = add(out.transport, stage.transport)?;
        }
        Ok(())
    }
}
impl PalwChainStateV2 {
    /// Prospective service and retention quote for the exact signed stage
    /// bounds, independently of subsequent sponsor signatures and funded UTXOs.
    pub fn preview_shared_dealer_plan(
        &self,
        params: &Params,
        policy: &FundingPolicy,
        windows: &[crate::palw_state_v2::gc2_dealer_funding::StageWindow; 7],
        accepted_daa: u64,
        exchange_until_blue: u64,
    ) -> io::Result<Vec<(u8, u16, u64, u64)>> {
        if !crate::palw_gc2::shared_court_schedule::selected(params, accepted_daa) {
            return Err(invalid("shared dealer calendar is inactive"));
        }
        super::shared_supply::native_width(params, accepted_daa)?;
        let (stages, retained) = Self::prospective_dealer_stages(params, policy, windows, accepted_daa)?;
        Ok(super::shared_supply::plan_units_for(self, accepted_daa, exchange_until_blue, policy, &stages, retained, None)?
            .into_iter()
            .map(|w| (w.stage, w.unit, w.first, w.last))
            .collect())
    }
    pub(super) fn prospective_dealer_stages(
        params: &Params,
        policy: &FundingPolicy,
        windows: &[crate::palw_state_v2::gc2_dealer_funding::StageWindow; 7],
        accepted_daa: u64,
    ) -> io::Result<([ConditionalStage; 7], u64)> {
        Self::prospective_dealer_stages_for_version(params, policy, windows, accepted_daa, plan2::CONDITIONAL_VERSION)
    }
    pub(super) fn prospective_dealer_stages_for_version(
        params: &Params,
        policy: &FundingPolicy,
        windows: &[crate::palw_state_v2::gc2_dealer_funding::StageWindow; 7],
        accepted_daa: u64,
        version: u16,
    ) -> io::Result<([ConditionalStage; 7], u64)> {
        let carriers: Vec<_> = windows
            .iter()
            .zip(&policy.stage)
            .map(|(w, p)| CarrierStage {
                envelope: &p.envelope,
                earliest_daa: w.earliest_daa,
                deadline_daa: w.deadline_daa,
                after_previous_daa: p.after_previous_daa,
                units: p.units,
                verification: p.verification_units,
                io: p.io_bytes,
                transport: p.transport_bytes,
            })
            .collect();
        let stages = conditional::derive_for_version(params, accepted_daa, &carriers, policy.shared.positions, version)?;
        let retained = ConditionalBooking::retention(policy, policy.original_service_quote()?.1)?;
        Ok((stages, retained))
    }
    /// Independently evaluate the two arrival orders on one immutable selected state.
    /// A quote has no fee lock, authenticated stage publication, or state effect.
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn preview_shared_dealer_and_court(
        &self,
        params: &Params,
        policy: &FundingPolicy,
        windows: &[crate::palw_state_v2::gc2_dealer_funding::StageWindow; 7],
        accepted_daa: u64,
        exchange_until_blue: u64,
        close_blue: u64,
        close_daa: u64,
        last_hard: u64,
        rate: crate::palw_tb1::winner_capacity::ServiceVector,
        limit: crate::palw_tb1::winner_capacity::ServiceVector,
        stock: u64,
        staged: Option<(crate::palw_tb1::winner_capacity::PeriodicCourtStages, u64)>,
        planned_close: Option<u64>,
        dealer_first: bool,
    ) -> io::Result<(u8, u64, Vec<(u8, u16, u64, u64)>)> {
        use crate::palw_gc2::shared_court_schedule;
        // The funding policy names the original resource generation, even if
        // a retained pre-activation quote is rechecked after the new boundary.
        let (period, width) = if self.gc2_public_activation()?.is_none() && policy.id()? == shared_court_schedule::policy_id() {
            (shared_court_schedule::PERIOD, shared_court_schedule::UNIT_WIDTH)
        } else {
            shared_court_schedule::calendar_for_params_at(params, accepted_daa)
        };
        if !crate::palw_gc2::shared_court_schedule::selected(params, accepted_daa)
            || !crate::palw_gc2::shared_court_schedule::selected(params, close_daa)
        {
            return Err(invalid("shared calendar is inactive"));
        }
        super::shared_supply::native_width(params, accepted_daa)?;
        let (stages, retained) = Self::prospective_dealer_stages(params, policy, windows, accepted_daa)?;
        let mut other = super::shared_supply::DealerCalendar::load(self, None)?;
        let slots = [(last_hard, rate, period, width)];
        let (turn, units) = if dealer_first {
            let planned =
                super::shared_supply::plan_units_for(self, accepted_daa, exchange_until_blue, policy, &stages, retained, None)?;
            other.include_quoted(&stages, &planned, retained)?;
            let turn = self
                .preview_court_with_dealer(close_blue, close_daa, limit, stock, &slots, &[staged], planned_close, &mut other)
                .map_err(invalid)?[0];
            (turn, planned)
        } else {
            let turn = self
                .preview_court_with_dealer(close_blue, close_daa, limit, stock, &slots, &[staged], planned_close, &mut other)
                .map_err(invalid)?[0];
            let planned = super::shared_supply::plan_with_court(
                self,
                accepted_daa,
                exchange_until_blue,
                policy,
                &stages,
                retained,
                None,
                Some((close_daa, last_hard, turn, rate, stock)),
            )?;
            (turn, planned)
        };
        Ok((turn.1, retained, units.into_iter().map(|w| (w.stage, w.unit, w.first, w.last)).collect()))
    }
}
fn add(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b).ok_or_else(|| invalid("PLAN3 shared resource total overflows"))
}
pub(in crate::palw_state_v2) fn read(route: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<ConditionalBooking>> {
    let Some(raw) = route.aux.get(&(TABLE, key(PREFIX, id))) else { return Ok(None) };
    if raw.len() != ConditionalBooking::WIRE_BYTES {
        return Err(invalid("invalid PLAN3 booking extent"));
    }
    let row: ConditionalBooking = borsh::from_slice(raw)?;
    let pending = plan2::read_pending(route, id)?.ok_or_else(|| invalid("orphan PLAN3 booking"))?;
    let opening = plan2::opening(route, &pending)?.ok_or_else(|| invalid("PLAN3 booking lacks original authorization"))?;
    let retention = ConditionalBooking::retention(&pending.policy, pending.policy.original_service_quote()?.1)?;
    let retention = if plan2::uses_selected_funding(opening.version) {
        selected_retention(&pending.policy, retention, opening.version)?
    } else {
        retention
    };
    if !plan2::uses_conditional_funding(opening.version)
        || row.version != opening.version
        || row.profile != opening.protocol_profile
        || row.sponsor == Hash64::default()
        || row.reservation != id
        || row.source != opening.packet_commitment
        || row.policy != pending.policy.id()?
        || retention != row.retained_bytes
        || row.stages.iter().zip(&pending.policy.stage).any(|(s, p)| {
            s.units != p.units
                || s.delay != p.after_previous_daa
                || s.earliest > s.deadline
                || s.io != p.io_bytes
                || s.transport != p.transport_bytes
                || s.demand[0] != 1
                || s.demand[4] != p.envelope.max_storage_mass
                || s.demand[5] != p.verification_units
        })
    {
        return Err(invalid("PLAN3 booking differs from original authorization or policy"));
    }
    Ok(Some(row))
}
pub(in crate::palw_state_v2) fn add_existing(
    route: &PalwKernelRouteStateV1,
    low: u64,
    high: u64,
    exclude: Option<Hash64>,
    out: &mut ExistingGc2Capacity,
) -> io::Result<()> {
    for ((_, k), _) in route.aux.range((TABLE, PREFIX.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(PREFIX)) {
        let id = Hash64::from_bytes(k[PREFIX.len()..].try_into().map_err(|_| invalid("invalid PLAN3 booking key"))?);
        let booking = read(route, id)?.ok_or_else(|| invalid("PLAN3 booking disappeared"))?;
        if Some(id) == exclude {
            continue;
        }
        // The legacy reader cannot express a selected-parent edge. Charge the entire signed stage if it may overlap.
        let units = if !plan2::uses_selected_funding(booking.version)
            && crate::palw_gc2::shared_court_schedule::is_shared_id(booking.policy)
        {
            Some(super::shared_units::read(route, id)?.ok_or_else(|| invalid("missing funded shared dealer units"))?)
        } else {
            None
        };
        if booking.version != plan2::EVENT_VERSION {
            booking.add_load(low, high, units.as_ref(), out)?;
        }
        if !route.aux.contains_key(&(TABLE, key(FUNDING_KEY, id))) {
            // The ongoing plan index already accounts for its authorization row.
            let stock = booking
                .retained_bytes
                .checked_sub(plan2::PlanAuthorizationV2::RETAINED_BYTES)
                .ok_or_else(|| invalid("PLAN3 pending stock below authorization"))?;
            out.retained_bytes = add(out.retained_bytes, stock)?;
        }
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(ConditionalBooking; version,profile,reservation,policy,source,sponsor,retained_bytes,stages);
crate::palw_native_resource_v1::wire::wire_struct!(ConditionalBooking;u16,Hash64,Hash64,Hash64,Hash64,Hash64,u64,[ConditionalStage;7]);
