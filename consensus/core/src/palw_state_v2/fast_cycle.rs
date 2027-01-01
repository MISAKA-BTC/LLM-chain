//! Accepted finite repeated-cycle duties. Consent is checked before this module
//! creates real BMR1 lots; a nonzero intent is never treated as funding.
//! The selected native state owns every index, so branch undo restores holds,
//! capacity, case pins and receipts together.
use super::{
    PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwRcoreGateV1, PalwStateV2Error, TransitionBuilder,
    palw_bond_may_take_work_v2,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_fast_final600::{
        ConsensusTimeMs, FastFinalProfileV1,
        cycle::{CycleLeaseV1, verify_consent_at, check_source_unsigned, check_selected_duty, LEASE_TAG},
    },
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_tb1::stage_capacity::Resources,
    palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeSet, io};
mod stock;
mod history;
pub use history::selected_ancestor;

/// Local admission diagnostics only. A held lease remains ineligible.
/// Neither this type nor the worker's retry policy changes the signed fold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LeaseCapacityHold {
    #[error("cycle lease preflight lacks current native work headroom")]
    Work,
    #[error("cycle range or common native capacity already reserved")]
    Range,
    #[error("independent lease cannot hold its own rows and one EXEC/PANEL preparation")]
    Preparation,
    #[error("cycle source cannot reserve the additional owner-authorized amount")]
    Collateral,
}

impl LeaseCapacityHold {
    fn refusal(self) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, self)
    }
}

mod protected;
mod capacity_review;
mod intake_restore;
pub use capacity_review::native_capacity_review_v1;
pub use stock::retained_stock;
pub(super) use stock::first_preparation_stock;
pub use protected::{ReviewCourtStockKindV1, available_retained_stock};
pub(in crate::palw_state_v2) use protected::{check_review_court_stock,check_review_batch_stock,reserve_review_court_stock,consume_review_court_stock,release_review_court_stock};
pub(super) use stock::{charge_retained_rows, charge_retained_stock};

pub const PREFIX: &[u8] = b"FastCycle/v1/";
const LEASE: &[u8] = b"FastCycle/v1/lease/";
const ACTIVE: &[u8] = b"FastCycle/v1/active/";
const INTENT: &[u8] = b"FastCycle/v1/intent/";
const CAPACITY: &[u8] = b"FastCycle/v1/capacity/";
const DUE: &[u8] = b"FastCycle/v1/due/";
const CASE: &[u8] = b"FastCycle/v1/case/";
const PENDING: &[u8] = b"FastCycle/v1/pending/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("inconsistent native FastFinal600 cycle lease");

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn due(lease: &CycleLeaseV1) -> Vec<u8> {
    [
        DUE,
        &lease.coverage_until_ms.to_be_bytes(),
        &lease.original_evidence_until_exclusive_daa.to_be_bytes(),
        lease.id().as_byte_slice(),
    ]
    .concat()
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct FastCycleLeaseReceipt {
    pub lease: CycleLeaseV1,
    pub profile: FastFinalProfileV1,
    pub accepted_block: Hash64,
    pub accepted_daa: u64,
    /// Absolute consensus epoch milliseconds, not elapsed cursor time or DAA.
    pub accepted_clock_ms: u64,
    pub seats: [(Hash64, PalwBondKeyV2); 4],
    pub lot_indices: [u64; 4],
    pub released_seats: u8,
}

impl FastCycleLeaseReceipt {
    pub fn id(&self) -> Hash64 {
        self.lease.id()
    }
    pub fn closed(&self) -> bool {
        self.released_seats == 0x0f
    }
    pub fn elapsed_clock(&self, elapsed_ms: u64) -> io::Result<ConsensusTimeMs> {
        self.profile.consensus_time(elapsed_ms).map_err(invalid)
    }
    fn validate(&self) -> io::Result<()> {
        self.lease.validate(&self.profile).map_err(invalid)?;
        let first_phase =
            self.lease.phases.absolute(self.profile.cycle_start(self.lease.first_sequence).map_err(invalid)?).map_err(invalid)?[0];
        if self.accepted_clock_ms < self.profile.origin_ms || self.accepted_clock_ms > first_phase {
            return Err(invalid("accepted cycle lease lies outside its signed preparation horizon"));
        }
        if self.accepted_block == Hash64::default()
            || self.released_seats > 15
            || self.lot_indices.contains(&0)
            || self.accepted_daa < self.profile.activation_daa
            || self.seats.iter().any(|(owner, _)| *owner == Hash64::default())
            || self.seats.iter().map(|(owner, _)| *owner).collect::<BTreeSet<_>>().len() != 4
            || self.seats.iter().map(|(_, bond)| *bond).collect::<BTreeSet<_>>().len() != 4
        {
            return Err(invalid("invalid accepted cycle lease receipt"));
        }
        Ok(())
    }
}

/// Private fields ensure the fold cannot be asked to reserve a caller-created
/// consent. The native reader authenticated the exact source, old duties and
/// all underlying UTXOs, and checked the common capacity partition.
#[derive(Clone)]
pub struct VerifiedLeaseAdmission {
    expected_parent: Hash64,
    receipt: FastCycleLeaseReceipt,
    available: Resources,
    max_live: u16,
}
impl VerifiedLeaseAdmission {
    pub fn lease(&self) -> &CycleLeaseV1 {
        &self.receipt.lease
    }
    pub fn receipt(&self) -> &FastCycleLeaseReceipt {
        &self.receipt
    }
}

fn add(a: Resources, b: Resources) -> io::Result<Resources> {
    let mut sum = a.0;
    for (out, value) in sum.iter_mut().zip(b.0) {
        *out = out.checked_add(value).ok_or_else(|| invalid("cycle resource total overflow"))?;
    }
    Ok(Resources(sum))
}

/// A conservative peak never borrows capacity from an existing signed plan
/// merely because its DAA/blue clock advances differently from milliseconds.
fn schedule_available(
    policy: &crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
    plans: &[SchedulePlan],
    from_blue: Option<u64>,
) -> io::Result<Resources> {
    if let Some(blue) = from_blue {
        let mut pressure = plan_pressure(plans, blue, u64::MAX)?;
        pressure.0[5] = pressure.0[5].checked_add(policy.history_stock_bytes().ok_or_else(|| invalid("missing history"))?)
            .ok_or_else(|| invalid("history stock overflow"))?;
        return policy.schedule_partition.subtract(pressure).ok_or_else(|| invalid("live SCHEDULE over capacity"));
    }
    let mut used = Resources([0; 6]);
    used.0[5] = policy.history_stock_bytes().ok_or_else(|| invalid("invalid SCHEDULE history stock"))?;
    for plan in plans {
        let mut peak = [0u64; 6];
        for phase in &plan.phase_resources()[..8] {
            for (out, value) in peak.iter_mut().zip(phase.0) {
                *out = (*out).max(value);
            }
        }
        // Retained stock coexists with the phase peak.
        peak[5] = peak[5].checked_add(plan.phase_resources()[8].0[5]).ok_or_else(|| invalid("SCHEDULE retained peak overflow"))?;
        used = add(used, Resources(peak))?;
    }
    policy.schedule_partition.subtract(used).ok_or_else(|| invalid("existing SCHEDULE owns the available cycle capacity"))
}

pub(crate) fn pair_stock_floor() -> u64 { super::fast_vss::independent_stock_floor() }
mod edge_schedule;
use edge_schedule::plan_pressure;
pub(crate) use edge_schedule::{initial_room, initial_lease_room};
pub(crate) use edge_schedule::separate_initial_packet;

fn check_lease_carriage(params: &Params, lease: &CycleLeaseV1, opening: Option<Resources>) -> io::Result<()> {
    use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
    let payload = CycleLeaseV1::PAYLOAD_BYTES as u64;
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let mass = native
        .non_contextual_envelope(&NativeCarrierEnvelopeV22 {
            max_payload_bytes: payload,
            ..crate::palw_tb1::winner_capacity::funded_control_envelope()
        })
        .map_err(io::Error::other)?;
    // Future offer/VSS rows are charged from exact native writer changes.
    // A predicted number of bytes per cycle is not a funding proof.
    let signed = lease.resources.0;
    if let Some(room) = opening {
        // Only a W12 initial lease may separate the one-time eight
        // signatures from the subsequent signed service. All non-Mass
        // floors, actual carrier charges and authorization checks remain.
        let steady = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 {
            max_payload_bytes: crate::palw_tb1::fast_cycle_release::SHORT_PACKET_BYTES as u64,
            ..crate::palw_tb1::winner_capacity::funded_control_envelope()
        }).map_err(io::Error::other)?;
        // Full proof, payload and at least one byte of transaction framing.
        // Exact input count, serialization and state writes are metered again.
        let transport = payload + crate::palw_tb1::carriage_block::BYTES as u64 + 1;
        let covers = |a: &[u64; 6]| a[2] >= 13 && a[3] > transport && a[4] >= transport;
        if !lease.initial_resident() || !params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
            || signed[0] < steady.compute_mass || signed[1] < steady.transient_mass
            || signed[0] > native.max_block_mass || signed[1] > native.max_block_mass
            || !covers(&room.0) || !covers(&signed)
        {
            return Err(invalid("incomplete first packet or signed service envelope"));
        }
    }
    let mut axes = signed;
    if let Some(room) = opening { axes[..2].copy_from_slice(&room.0[..2]); }
    if axes[0] < mass.compute_mass
        || axes[1] < mass.transient_mass
        || axes[0] > native.max_block_mass
        || axes[1] > native.max_block_mass
        || axes[2] < 8
        || axes[3] < payload
        || axes[4] < payload
    {
        return Err(invalid("cycle lease cannot carry and retain its complete native admission"));
    }
    Ok(())
}

pub(super) fn lease_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    id: Hash64,
) -> io::Result<Option<FastCycleLeaseReceipt>> {
    let Some(raw) = route.aux.get(&(TABLE, key(LEASE, id))) else { return Ok(None) };
    let row: FastCycleLeaseReceipt = borsh::from_slice(raw).map_err(|_| invalid("invalid native cycle lease"))?;
    row.validate()?;
    if row.id() != id {
        return Err(invalid("native cycle lease key differs from signed contract"));
    }
    Ok(Some(row))
}

impl PalwChainStateV2 {
    fn fast_cycle_active_ids(&self) -> io::Result<BTreeSet<Hash64>> {
        let mut ids = BTreeSet::new();
        let Some(route) = &self.kernel_route else { return Ok(ids) };
        for ((table, k), raw) in route.aux.range((TABLE, ACTIVE.to_vec())..) {
            if *table != TABLE || !k.starts_with(ACTIVE) {
                break;
            }
            let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid active lease key"))?);
            if id == Hash64::default()
                || !borsh::from_slice::<bool>(raw).map_err(|_| invalid("invalid active lease flag"))?
                || !ids.insert(id)
                || ids.len() > usize::from(crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.max_open_assignments)
            {
                return Err(invalid("unbounded or duplicate active lease index"));
            }
        }
        Ok(ids)
    }

    pub fn fast_cycle_lease(&self, id: Hash64) -> io::Result<Option<FastCycleLeaseReceipt>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(LEASE, id)))) else { return Ok(None) };
        let row: FastCycleLeaseReceipt = borsh::from_slice(raw).map_err(|_| invalid("invalid native cycle lease"))?;
        row.validate()?;
        if row.id() != id {
            return Err(invalid("native cycle lease key differs from signed contract"));
        }
        Ok(Some(row))
    }

    /// Only currently held leases are enumerated. Historical closed receipts
    /// remain directly addressable for audit without growing the worker scan.
    pub fn fast_cycle_leases(&self) -> io::Result<Vec<FastCycleLeaseReceipt>> {
        self.fast_cycle_active_ids()?
            .into_iter()
            .map(|id| {
                let row = self.fast_cycle_lease(id)?.ok_or_else(|| invalid("active cycle lease is missing"))?;
                if row.closed() {
                    return Err(invalid("closed lease remains active"));
                }
                Ok(row)
            })
            .collect()
    }

    pub fn fast_cycle_service_backed(
        &self,
        id: Hash64,
        seat: usize,
        clock: ConsensusTimeMs,
        mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<bool> {
        let Some(row) = self.fast_cycle_lease(id)? else { return Ok(false) };
        let Some(&(owner, bond)) = row.seats.get(seat) else { return Ok(false) };
        if clock.0 < row.accepted_clock_ms || clock.0 >= row.lease.coverage_until_ms || row.released_seats & (1 << seat) != 0 {
            return Ok(false);
        }
        let (Some(backing), Some(lot), Some(source)) = (self.bond(&bond), self.gc2_held_service_lot(id, bond), self.bmr1_source(bond))
        else {
            return Ok(false);
        };
        Ok(backing.operator_id == owner
            && lot.owner == owner
            && lot.index == row.lot_indices[seat]
            && lot.remaining == row.lease.per_seat_exposure_sompi
            && source.owner == owner
            && source.reserved >= lot.remaining
            && source.reserved <= backing.collateral
            && unspent(&bond.0).is_some_and(|amount| amount >= backing.collateral))
    }

    /// At Job intake a selected lease already owns its whole signed slice.
    /// Recheck the remaining calendar without charging that lease again.
    pub(crate) fn fast_job_schedule_room(
        &self, params: &Params, native: &dyn ConsensusApi, daa: u64,
    ) -> io::Result<bool> {
        let policy = params.palw_exec_schedule.ok_or_else(|| invalid("missing Job SCHEDULE"))?;
        let partition = params.palw_tb1_stage_capacity_policy().ok_or_else(|| invalid("missing native TB1 capacity profile"))?;
        let Some(outside) = partition.partition.subtract(policy.schedule_partition) else { return Ok(false) };
        let first = edge_schedule::first_candidate_blue(params, self)?;
        if !edge_schedule::duties_fit(self, outside, first)? { return Ok(false); }
        let parent = self.last_point().ok_or(io::ErrorKind::WouldBlock)?.block;
        let plans = if params.resident_service_v3_active_at(daa) {
            SchedulePlan::read_all_resident(native, &policy, parent)?
        } else {
            if parent != policy.plan_anchor && !native.is_chain_ancestor_of(policy.plan_anchor, parent).map_err(io::Error::other)? {
                return Err(invalid("Job schedule anchor is not in selected history"));
            }
            SchedulePlan::read_all(native, &policy, parent)?
        };
        if plans.is_empty() { return Err(invalid("Job lacks authenticated SCHEDULE plans")); }
        let mut remaining = schedule_available(&policy, &plans, first)?;
        let mut closed = stock::total(self)?;
        for duty in self.fast_cycle_leases()? {
            closed = closed.checked_sub(retained_stock(self,duty.id())?).ok_or_else(||invalid("Job lease stock underflow"))?;
            let Some(next) = remaining.subtract(duty.lease.resources) else { return Ok(false) };
            remaining = next;
        }
        Ok(closed.checked_add(stock::GLOBAL_OVERHEAD).is_some_and(|n| n <= remaining.0[5]))
    }

    fn fast_cycle_resources_fit(&self, lease: &CycleLeaseV1, available: Resources, max_live: u16) -> io::Result<bool> {
        let rows = self.fast_cycle_leases()?;
        if max_live == 0 || rows.len() >= usize::from(max_live) {
            return Ok(false);
        }
        let mut remaining = available;
        let mut closed_stock = stock::total(self)?;
        for row in &rows {
            closed_stock =
                closed_stock.checked_sub(retained_stock(self, row.id())?).ok_or_else(|| invalid("cycle stock total underflow"))?;
        }
        let fixed = closed_stock.checked_add(stock::GLOBAL_OVERHEAD).ok_or_else(|| invalid("cycle fixed stock overflow"))?;
        let Some(stock) = remaining.0[5].checked_sub(fixed) else { return Ok(false) };
        remaining.0[5] = stock;
        for row in rows {
            if row.lease.profile != lease.profile || row.lease.network != lease.network {
                return Ok(false);
            }
            if row.lease.conflicts(lease) {
                return Ok(false);
            }
            let Some(next) = remaining.subtract(row.lease.resources) else { return Ok(false) };
            remaining = next;
        }
        Ok(remaining.subtract(lease.resources).is_some())
    }
}

pub fn verify_admission(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    accepted_block: Hash64,
    accepted_blue: u64,
    accepted_daa: u64,
    payload: &[u8],
    unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> io::Result<VerifiedLeaseAdmission> {
    if payload.len() != CycleLeaseV1::PAYLOAD_BYTES || !payload.starts_with(LEASE_TAG) {
        return Err(invalid("invalid repeated-cycle lease frame"));
    }
    let lease: CycleLeaseV1 = borsh::from_slice(&payload[LEASE_TAG.len()..CycleLeaseV1::SIGNED_BYTES])?;
    project_admission(params, native, state, accepted_block, (accepted_blue, accepted_daa), &lease, Some(payload), unspent)
}

/// Perform the same source/current-duty/funds/capacity admission projection
/// before signing. This cannot create a VerifiedLeaseAdmission for a fold.
pub fn preflight_unsigned(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    lease: &CycleLeaseV1,
    candidate_blue: u64,
    candidate_daa: u64,
    unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> io::Result<()> {
    let placeholder = state.last_point().ok_or_else(|| invalid("cycle lease needs selected native parent"))?.block;
    let projected = project_admission(params, native, state, placeholder, (candidate_blue, candidate_daa), lease, None, unspent)?;
    if projected.receipt.lease.initial_resident() {
        // Already checked by the shared projection, including the market floor.
        return Ok(());
    }
    check_preparation_headroom(state, &projected.receipt)
}

fn initial_pair_fits(state: &PalwChainStateV2, row: &FastCycleLeaseReceipt) -> io::Result<bool> {
    Ok(row.lease.resources.0[5] >= stock::first_preparation_stock(state, row)?)
}

/// Existing signed obligations and historical transitions retain their
/// rules. An initial resident pair also needs this floor at native admission.
fn check_preparation_headroom(state: &PalwChainStateV2, row: &FastCycleLeaseReceipt) -> io::Result<()> {
    if row.lease.independent() && !initial_pair_fits(state, row)? {
        return Err(LeaseCapacityHold::Preparation.refusal());
    }
    Ok(())
}

fn project_admission(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    accepted_block: Hash64,
    scores: (u64, u64),
    lease: &CycleLeaseV1,
    payload: Option<&[u8]>,
    mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> io::Result<VerifiedLeaseAdmission> {
    let point = state.last_point().ok_or_else(|| invalid("cycle lease needs selected native parent"))?;
    let (_, accepted_daa) = scores;
    if !params.admits_new_cycle_version(lease.version, accepted_daa) {
        return Err(invalid("cycle lease version is not active at native acceptance"));
    }
    let profile = params.palw_fast_final600_at(accepted_daa).ok_or_else(|| invalid("inactive native cycle profile"))?;
    let policy = params.palw_exec_schedule.ok_or_else(|| invalid("missing funded cycle carrier policy"))?;
    if accepted_block == Hash64::default() || accepted_daa < point.daa_score {
        return Err(invalid("native cycle carrier differs from signed monotonic profile"));
    }
    // Lease admission and subsequent Job admission must project the same
    // selected child even across equal DAA scores, restart and branch changes.
    let clock = super::fast_jobs::inclusion_clock(params, native, state, &profile)?;
    let lease = *lease;
    let mut source_checked = false;
    let mut check_source = |source: &PalwChainStateV2| -> io::Result<()> {
        if source_checked || source.last_point().is_none_or(|source_point|
            source_point.block != lease.source_anchor || source_point.blue_score > point.blue_score
                || source_point.daa_score > point.daa_score) {
            return Err(invalid("cycle lease source differs from authenticated selected history"));
        }
        if params.palw_tb1_direct.is_some() && lease.initial_resident() {
            // The selected source is immutable. Reading the current clock
            // here would push the floor forward on every retry or restart.
            let source_clock = super::fast_jobs::inclusion_clock(params, native, source, &profile)?;
            let floor = profile.cycle_at(source_clock).and_then(CycleLeaseV1::preparation_floor)
                .ok_or_else(|| invalid("invalid direct TB1 preparation clock"))?;
            if lease.first_sequence < floor {
                return Err(invalid("direct TB1 lease precedes the selected preparation floor"));
            }
        }
        if let Some(payload) = payload {
            if *verify_consent_at(Some(params), &profile, source, clock, payload)?.lease() != lease {
                return Err(invalid("cycle consent differs from projected body"));
            }
        } else {
            check_source_unsigned(Some(params), &profile, source, clock, &lease)?;
        }
        source_checked = true;
        Ok(())
    };
    if lease.source_anchor == point.block {
        check_source(state)?;
    } else {
        if !selected_ancestor(native, lease.version, lease.source_anchor, point.block)? {
            return Err(invalid("cycle lease source is not in selected history"));
        }
        native.palw_tb1_read_schedule_state(point.block, lease.source_anchor, &mut check_source)?;
    }
    if !source_checked { return Err(io::ErrorKind::WouldBlock.into()); }
    // Ownership and service eligibility are still current at inclusion; a
    // historical signature cannot revive a replaced or expired ROLE.
    check_selected_duty(Some(params), Some(scores), &profile, state, clock, &lease)?;
    let duty = state
        .tb1_common_service_duty(lease.role_assignment)
        .map_err(io::Error::other)?
        .ok_or_else(|| invalid("missing original native ROLE duty"))?;
    if lease.per_seat_exposure_sompi < duty.exposure_sompi {
        return Err(invalid("cycle lease weakens the original per-seat responsibility"));
    }
    let mut lot_indices = [0u64; 4];
    for seat in 0..4 {
        if !state.tb1_mining_duty_backed(lease.role_assignment, seat, accepted_daa, &mut unspent).map_err(io::Error::other)? {
            return Err(invalid("original cycle owner duty lacks its real unspent collateral"));
        }
        let (owner, bond) = duty.seats[seat];
        let backing = state.bond(&bond).ok_or_else(|| invalid("missing cycle collateral owner"))?;
        let source = state.bmr1_source(bond).ok_or_else(|| invalid("missing source for the original held duty"))?;
        if payload.is_none() {
            let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                return Err(invalid("cycle lease preflight needs native v2 state parameters"));
            };
            if !palw_bond_may_take_work_v2(backing, bundle.state.min_collateral_sompi)
                || unsigned_current_work_headroom(params, state, &bond, accepted_daa)?
                    < u128::from(lease.per_seat_exposure_sompi) {
                return Err(LeaseCapacityHold::Work.refusal());
            }
        }
        lot_indices[seat] = source.sequence.checked_add(1).ok_or_else(|| invalid("cycle lot index overflow"))?;
        if backing.operator_id != owner
            || source.owner != owner
            || source.funding != bond
        {
            return Err(invalid("cycle source cannot reserve the additional owner-authorized amount"));
        }
        let required = source.reserved.checked_add(lease.per_seat_exposure_sompi)
            .ok_or_else(|| invalid("cycle source cannot reserve the additional owner-authorized amount"))?;
        if required > backing.collateral {
            if payload.is_none() {
                return Err(LeaseCapacityHold::Collateral.refusal());
            }
            return Err(invalid("cycle source cannot reserve the additional owner-authorized amount"));
        }
    }
    let opening = if separate_initial_packet(params, state, &lease)? {
        Some(initial_lease_room(params, state, native, scores.0, accepted_daa, lease.role_assignment)?)
    } else { None };
    check_lease_carriage(params, &lease, opening)?;
    let plans = if lease.resident() {
        SchedulePlan::read_all_resident(native, &policy, point.block)?
    } else {
        if point.block != policy.plan_anchor && !native.is_chain_ancestor_of(policy.plan_anchor, point.block).map_err(io::Error::other)? {
            return Err(invalid("cycle schedule anchor is not in selected history"));
        }
        SchedulePlan::read_all(native, &policy, point.block)?
    };
    if plans.is_empty() {
        return Err(invalid("cycle admission lacks authenticated SCHEDULE plans"));
    }
    let first = edge_schedule::first_candidate_blue(params, state)?;
    let available = schedule_available(&policy, &plans, first)?;
    let stage = params.palw_tb1_stage_capacity_policy().ok_or_else(|| invalid("missing native TB1 capacity profile"))?;
    if first.is_some() {
        let outside = stage.partition.subtract(policy.schedule_partition).ok_or_else(|| invalid("SCHEDULE exceeds TB1 capacity"))?;
        if !edge_schedule::duties_fit(state, outside, first)? {
            if payload.is_none() { return Err(LeaseCapacityHold::Range.refusal()); }
            return Err(invalid("existing TB1 duties exceed the remaining W12 partition"));
        }
    }
    let max_live = stage.max_open_assignments;
    if !state.fast_cycle_resources_fit(&lease, available, max_live)? || state.fast_cycle_lease(lease.id())?.is_some() {
        if payload.is_none() {
            return Err(LeaseCapacityHold::Range.refusal());
        }
        return Err(invalid("cycle range or common native capacity already reserved"));
    }
    let receipt = FastCycleLeaseReceipt {
        lease,
        profile,
        accepted_block,
        accepted_daa,
        accepted_clock_ms: clock.0,
        seats: duty.seats,
        lot_indices,
        released_seats: 0,
    };
    receipt.validate()?;
    if params.t13_market_1_at(accepted_daa) {
        let terms = params.palw_exec_schedule.as_ref().ok_or_else(|| invalid("market TB1 lacks schedule"))?;
        let fits = if let Some(r) = params.palw_tb1_carriage.filter(|r| r.version == crate::palw_tb1::carriage::EDGE_MARKET_VERSION) {
            super::moe3_order::batch::venue::supply::check_selected_lease(state, terms, &receipt, r.id())?;
            initial_pair_fits(state, &receipt)?
        } else {
            let lanes = super::fast_vss::listing::lane_count(terms).ok_or_else(|| invalid("market TB1 capacity missing"))?;
            market_preparation_fits(state, &receipt, lanes)?
        };
        if !fits {
            return Err(if payload.is_none() {
                LeaseCapacityHold::Preparation.refusal()
            } else {
                invalid("market lease lacks its dedicated preparation and publication stock")
            });
        }
    } else if receipt.lease.initial_resident() && !initial_pair_fits(state, &receipt)? {
        // Refuse a signed but unfundable pair before creating any service lot.
        return Err(if payload.is_none() {
            LeaseCapacityHold::Preparation.refusal()
        } else {
            invalid("initial resident lease lacks stock for both unpublished rounds")
        });
    }
    Ok(VerifiedLeaseAdmission { expected_parent: point.block, receipt, available, max_live })
}

// New listing leases coexist with their encoded receipt, service lots,
// indexes and the independent EXEC/PANEL preparation. The ordinary first
// preparation estimate already includes the latter, so count it once.
fn market_preparation_fits(state: &PalwChainStateV2, row: &FastCycleLeaseReceipt, lanes: u16) -> io::Result<bool> {
    if !row.lease.resident() || lanes == 0 {
        return Ok(false);
    }
    let base = stock::first_preparation_stock(state, row)?;
    let floor = super::fast_vss::listing::stock_per_lane()
        .checked_mul(u64::from(lanes))
        .and_then(|bytes| bytes.checked_add(base))
        .ok_or_else(|| invalid("market TB1 stock overflow"))?;
    Ok(row.lease.resources.0[5] >= floor)
}

/// Read only the configured clocks and held-court charge flags needed by the
/// fold's work gate. These extras contain no admission or authority proofs.
/// The signed fold still repeats its exact gate against its in-flight state.
fn unsigned_current_work_headroom(
    params: &Params,
    state: &PalwChainStateV2,
    bond: &PalwBondKeyV2,
    daa: u64,
) -> io::Result<u128> {
    use super::{
        PalwFoldReadV1, PalwTransitionExtrasV1, palw_bond_accuser_reserve_v1,
        palw_bond_committed_checked_v2, palw_bond_off_ceiling_v1, palw_rcore_gate_room_split_of_v1,
    };
    let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("cycle lease preflight needs native v2 state parameters"));
    };
    let backing = state.bond(bond).ok_or_else(|| invalid("cycle lease preflight collateral absent"))?;
    let extras = PalwTransitionExtrasV1 {
        audit_2026_09_23_active: params.palw_audit_2026_09_23_active_at(daa),
        settled_anchor_depth: params.palw_settled_anchor_depth,
        offence_attribution_active: params.palw_offence_attribution_active_at(daa),
        held_context_ladder: params.palw_held_context_active_at(daa).then(|| {
            crate::palw_court_v2::palw_refutation_leaf_cap_v2(&bundle.court, params.palw_court_ladder_active_at(daa))
        }),
        ..Default::default()
    };
    let read = PalwFoldReadV1::outside(state, &bundle.state, &extras);
    let depth = read.second_clock_depth(daa);
    Ok(palw_rcore_gate_room_split_of_v1(
        backing.collateral,
        bundle.state.fp_max_exposure_ratio_permille,
        palw_bond_committed_checked_v2(state, bond, daa, depth, bundle.state.window_court).map_err(io::Error::other)?,
        palw_bond_off_ceiling_v1(state, &bundle.state, bond, daa, depth),
        palw_bond_accuser_reserve_v1(&bundle.state, daa),
        read.accuser_ledger_v1(bond, daa),
        PalwRcoreGateV1::Work,
    ))
}

pub(super) fn bind(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    verified: &VerifiedLeaseAdmission,
) -> Result<(), PalwStateV2Error> {
    let row = &verified.receipt;
    let lease = &row.lease;
    let id = row.id();
    row.validate().map_err(|_| INVALID)?;
    if point.block != row.accepted_block
        || point.daa_score != row.accepted_daa
        || builder.state.last_point().is_none_or(|parent| parent.block != verified.expected_parent)
        || builder.state.fast_cycle_lease(id).map_err(|_| INVALID)?.is_some()
        || !builder.state.fast_cycle_resources_fit(lease, verified.available, verified.max_live).map_err(|_| INVALID)?
    {
        return Err(INVALID);
    }
    if let Some(rules) = builder.extras.tb1_edge_rules.filter(|r| r.per_edge() && lease.initial_resident()) {
        if !builder.state.tb1_first_lease_spent().map_err(|_| INVALID)? {
            let genesis = builder.extras.tb1_edge_genesis.ok_or(INVALID)?;
            let start = builder.state.tb1_common_direct_start().map_err(|_| INVALID)?.ok_or(INVALID)?;
            if start.assignment != lease.role_assignment || start.genesis != genesis
                || start.block == verified.expected_parent || stock::total(&builder.state).map_err(|_| INVALID)? != 0
                || !builder.state.fast_cycle_leases().map_err(|_| INVALID)?.is_empty() {
                return Err(INVALID);
            }
            let number = builder.state.tb1_selected_position(genesis, rules.id()).map_err(|_| INVALID)?
                .checked_add(1).ok_or(INVALID)?;
            let ids = [genesis, rules.id(), start.assignment, start.block, id, point.block];
            builder.write_kernel_row_encoded_v1(TABLE, super::qf1_terminal_court::position::FIRST, Some(&(ids,number)))?;
        }
    }
    for &(owner, bond) in &row.seats {
        let backing = builder.state.bond(&bond).ok_or(INVALID)?;
        if backing.operator_id != owner
            || !palw_bond_may_take_work_v2(backing, builder.params.min_collateral_sompi)
            || builder.gate_room(&bond, point.daa_score, PalwRcoreGateV1::Work)? < u128::from(lease.per_seat_exposure_sompi)
        {
            return Err(INVALID);
        }
    }
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    if route.aux.contains_key(&(TABLE, key(INTENT, lease.funding_intent)))
        || route.aux.contains_key(&(TABLE, key(CAPACITY, lease.capacity_reservation)))
    {
        return Err(INVALID);
    }
    let stock_start = builder.entries.len();
    for (seat, &(_, bond)) in row.seats.iter().enumerate() {
        super::bmr1::common_tb1::reserve_service_seat(builder, id, bond, lease.per_seat_exposure_sompi)?;
        if builder.state.gc2_held_service_lot(id, bond).is_none_or(|lot| lot.index != row.lot_indices[seat]) {
            return Err(INVALID);
        }
    }
    if builder.state.fast_cycle_active_ids().map_err(|_| INVALID)?.contains(&id) {
        return Err(INVALID);
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(LEASE, id), Some(row))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(ACTIVE, id), Some(&true))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(INTENT, lease.funding_intent), Some(&id))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(CAPACITY, lease.capacity_reservation), Some(&id))?;
    builder.write_kernel_row_encoded_v1(TABLE, &due(lease), Some(&id))?;
    stock::initialize(builder, id, stock_start)
}

/// The new cycle conflict route calls this only after authenticating its
/// offence and seat. Old CommonService duties retain their original DAA rows.
pub(super) fn evidence_case(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    seat: u8,
    case: Hash64,
    clock: ConsensusTimeMs,
    open: bool,
) -> Result<(), PalwStateV2Error> {
    let row = builder.state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if seat >= 4
        || case == Hash64::default()
        || row.released_seats & (1 << seat) != 0
        || (open && clock.0 >= row.lease.coverage_until_ms)
    {
        return Err(INVALID);
    }
    let k = [CASE, id.as_byte_slice(), &[seat], case.as_byte_slice()].concat();
    let exists = builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, k.clone()));
    if exists == open {
        return Err(INVALID);
    }
    let start = builder.entries.len();
    builder.write_kernel_row_encoded_v1(TABLE, &k, open.then_some(&case))?;
    charge_retained_rows(builder, id, start)
}

fn pending_cycle_key(id:Hash64,sequence:u64)->Vec<u8>{[PENDING,id.as_byte_slice(),&sequence.to_be_bytes()].concat()}
pub(super) fn pending_cycle_row_growth(state:&PalwChainStateV2,id:Hash64,sequence:u64)->io::Result<u64>{
    let k=pending_cycle_key(id,sequence);
    if state.kernel_route.as_ref().ok_or_else(||invalid("pending cycle lacks native rows"))?.aux.contains_key(&(TABLE,k.clone())){
        return Err(invalid("first Job cannot reopen an existing pending cycle"))
    }
    u64::try_from(9+k.len()+borsh::object_length(&sequence)?).map_err(|_|invalid("pending cycle extent overflow"))
}

/// A cycle cannot disappear from the lease just because a VSS or Final timed
/// out. Its normal terminal path must first close all funded obligations.
pub(super) fn pending_cycle(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    sequence: u64,
    open: bool,
) -> Result<(), PalwStateV2Error> {
    let row = builder.state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if row.closed() || !row.lease.admits_sequence(sequence) {
        return Err(INVALID);
    }
    let k = pending_cycle_key(id,sequence);
    let exists = builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, k.clone()));
    if exists == open {
        return Err(INVALID);
    }
    let start = builder.entries.len();
    builder.write_kernel_row_encoded_v1(TABLE, &k, open.then_some(&sequence))?;
    charge_retained_rows(builder, id, start)
}

fn has_prefix(state: &PalwChainStateV2, prefix: &[u8]) -> Result<bool, PalwStateV2Error> {
    Ok(state
        .kernel_route
        .as_ref()
        .ok_or(INVALID)?
        .aux
        .range((TABLE, prefix.to_vec())..)
        .next()
        .is_some_and(|((table, k), _)| *table == TABLE && k.starts_with(prefix)))
}

/// The active index is bounded at admission. Each transition releases at most
/// one four-seat lease, after BOTH original DAA and the separately signed ms
/// horizon, and only once the new cycle and case indexes are empty.
pub(super) fn sweep(builder: &mut TransitionBuilder<'_>, daa: u64, elapsed_clock_ms: u64) -> Result<(), PalwStateV2Error> {
    let rows = builder.state.fast_cycle_leases().map_err(|_| INVALID)?;
    for mut row in rows {
        let now = row.elapsed_clock(elapsed_clock_ms).map_err(|_| INVALID)?;
        let lease = row.lease;
        if daa < lease.original_evidence_until_exclusive_daa || now.0 < lease.coverage_until_ms {
            continue;
        }
        let id = row.id();
        if has_prefix(&builder.state, &key(PENDING, id))?
            || protected::remaining(&builder.state,id).map_err(|_|INVALID)? != 0 {
            continue;
        }
        // Closing the last lease disables the recurring fee sweep. Preserve
        // outstanding service payments and any still-live release material.
        if lease.resident() && resident_service_outstanding(&builder.state, id)? {
            continue;
        }
        let expected = due(&lease);
        let stored: Option<Hash64> = builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux_row(TABLE, &expected);
        if stored != Some(id) {
            return Err(INVALID);
        }
        let stock_start = builder.entries.len();
        let mut released = false;
        for seat in 0..4u8 {
            if row.released_seats & (1 << seat) != 0 || has_prefix(&builder.state, &[CASE, id.as_byte_slice(), &[seat]].concat())? {
                continue;
            }
            let (owner, bond) = row.seats[usize::from(seat)];
            let lot = builder.state.gc2_held_service_lot(id, bond).ok_or(INVALID)?;
            if lot.remaining > lease.per_seat_exposure_sompi || lot.index != row.lot_indices[usize::from(seat)] {
                return Err(INVALID);
            }
            super::bmr1::common_tb1::release_service_seat(builder, id, owner, bond, lot.remaining)?;
            row.released_seats |= 1 << seat;
            released = true;
        }
        if released {
            builder.write_kernel_row_encoded_v1(TABLE, &key(LEASE, id), Some(&row))?;
        }
        if row.closed() {
            if !builder.state.fast_cycle_active_ids().map_err(|_| INVALID)?.contains(&id) {
                return Err(INVALID);
            }
            builder.write_kernel_row(TABLE, key(ACTIVE, id), None)?;
            builder.write_kernel_row(TABLE, expected, None)?;
        }
        if released {
            charge_retained_rows(builder, id, stock_start)?;
            break;
        }
    }
    Ok(())
}

pub(crate) fn scan_row<R: io::Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if let Some(result) = protected::scan(key, frame) { return result; }
    if let Some(result) = stock::scan(key, frame) {
        return result;
    }
    if key.strip_prefix(ACTIVE).is_some_and(|s| s.len() == 64) {
        return bool::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(LEASE).is_some_and(|s| s.len() == 64) {
        return FastCycleLeaseReceipt::scan_native_wire_v1(frame);
    }
    if [INTENT, CAPACITY].iter().any(|prefix| key.strip_prefix(*prefix).is_some_and(|s| s.len() == 64))
        || key.strip_prefix(DUE).is_some_and(|s| s.len() == 80)
        || key.strip_prefix(CASE).is_some_and(|s| s.len() == 129)
    {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(PENDING).is_some_and(|s| s.len() == 72) {
        return u64::scan_native_wire_v1(frame);
    }
    Err(invalid("unknown native FastCycle row"))
}

crate::palw_native_resource_v1::native_struct!(FastCycleLeaseReceipt; lease,profile,accepted_block,
    accepted_daa,accepted_clock_ms,seats,lot_indices,released_seats);
crate::palw_native_resource_v1::native_struct!(VerifiedLeaseAdmission; expected_parent,receipt,available,max_live);
crate::palw_native_resource_v1::wire::wire_struct!(FastCycleLeaseReceipt;CycleLeaseV1,FastFinalProfileV1,
    Hash64,u64,u64,[(Hash64,PalwBondKeyV2);4],[u64;4],u8);

/// Restore/replay consistency is derived from accepted rows, never repaired by
/// guessing a missing reservation. Compact closed receipts retain their exact
/// lot indexes so a pruned pointer cannot be mistaken for a successful release.
pub(super) fn validate_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let active = state.fast_cycle_active_ids().map_err(|_| INVALID)?;
    let mut found = BTreeSet::new();
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if k.starts_with(ACTIVE) || stock::owned_key(k) || protected::owned_key(k) {
            continue;
        }
        if let Some(suffix) = k.strip_prefix(LEASE) {
            let bytes: [u8; 64] = suffix.try_into().map_err(|_| INVALID)?;
            let id = Hash64::from_bytes(bytes);
            let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            let point = state.last_point().ok_or(INVALID)?;
            let elapsed = state.selected_rate_clock_ms().map_err(|_| INVALID)?.ok_or(INVALID)?;
            if point.daa_score < row.accepted_daa || row.elapsed_clock(elapsed).map_err(|_| INVALID)?.0 < row.accepted_clock_ms {
                return Err(INVALID);
            }
            check_released_horizons(state, &row)?;
            if active.contains(&id) == row.closed() {
                return Err(INVALID);
            }
            if !row.closed() {
                found.insert(id);
            }
            if route.aux_row::<Hash64>(TABLE, &key(INTENT, row.lease.funding_intent)) != Some(id)
                || route.aux_row::<Hash64>(TABLE, &key(CAPACITY, row.lease.capacity_reservation)) != Some(id)
                || route.aux_row::<Hash64>(TABLE, &due(&row.lease)) != (!row.closed()).then_some(id)
            {
                return Err(INVALID);
            }
            for seat in 0..4usize {
                let (owner, bond) = row.seats[seat];
                if row.released_seats & (1 << seat) == 0 {
                    let lot = state.gc2_held_service_lot(id, bond).ok_or(INVALID)?;
                    if lot.index != row.lot_indices[seat] || lot.owner != owner || lot.remaining > row.lease.per_seat_exposure_sompi {
                        return Err(INVALID);
                    }
                } else if !super::bmr1::common_tb1::gc2_closed_service_lot(route, id, bond, owner, row.lot_indices[seat]) {
                    return Err(INVALID);
                }
            }
        } else if let Some(suffix) = k.strip_prefix(INTENT) {
            let id: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if suffix != row.lease.funding_intent.as_byte_slice() {
                return Err(INVALID);
            }
        } else if let Some(suffix) = k.strip_prefix(CAPACITY) {
            let id: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if suffix != row.lease.capacity_reservation.as_byte_slice() {
                return Err(INVALID);
            }
        } else if k.starts_with(DUE) {
            let id: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if row.closed() || *k != due(&row.lease) {
                return Err(INVALID);
            }
        } else if let Some(suffix) = k.strip_prefix(CASE) {
            if suffix.len() != 129 {
                return Err(INVALID);
            }
            let id = Hash64::from_bytes(suffix[..64].try_into().map_err(|_| INVALID)?);
            let seat = suffix[64];
            let case: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if seat >= 4 || row.released_seats & (1 << seat) != 0 || case == Hash64::default() || &suffix[65..] != case.as_byte_slice()
            {
                return Err(INVALID);
            }
        } else if let Some(suffix) = k.strip_prefix(PENDING) {
            if suffix.len() != 72 {
                return Err(INVALID);
            }
            let id = Hash64::from_bytes(suffix[..64].try_into().map_err(|_| INVALID)?);
            let sequence: u64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if row.closed() || !row.lease.admits_sequence(sequence) || suffix[64..] != sequence.to_be_bytes() {
                return Err(INVALID);
            }
        } else {
            return Err(INVALID);
        }
    }
    if found != active {
        return Err(INVALID);
    }
    // A lease-changing delta and a full restore must enforce the same
    // bounded live conflicts as an ordinary delta with no lease changes.
    validate_live(state)?;
    stock::validate_snapshot(state)
}

fn validate_live(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let rows = state.fast_cycle_leases().map_err(|_| INVALID)?;
    if rows.len() > usize::from(crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.max_open_assignments) {
        return Err(INVALID);
    }
    for (index, row) in rows.iter().enumerate() {
        if rows[..index].iter().any(|prior| (row.lease.independent() || prior.lease.independent())
            && row.lease.conflicts(&prior.lease)) { return Err(INVALID); }
        for (seat, &(owner, bond)) in row.seats.iter().enumerate() {
            if row.released_seats & (1 << seat) == 0 {
                let lot = state.gc2_held_service_lot(row.id(), bond).ok_or(INVALID)?;
                if lot.index != row.lot_indices[seat] || lot.owner != owner || lot.remaining > row.lease.per_seat_exposure_sompi {
                    return Err(INVALID);
                }
            } else {
                let route = state.kernel_route.as_ref().ok_or(INVALID)?;
                if !super::bmr1::common_tb1::gc2_closed_service_lot(route, row.id(), bond, owner, row.lot_indices[seat]) {
                    return Err(INVALID);
                }
            }
        }
    }
    Ok(())
}

fn resident_service_outstanding(state: &PalwChainStateV2, lease: Hash64) -> Result<bool, PalwStateV2Error> {
    Ok(state.minimal_review_fees_active_for_lease(lease).map_err(|_| INVALID)?
        || state.fast_vss_active().map_err(|_| INVALID)?.iter().any(|cycle| cycle.plan.lease == lease)
        || state.fast_listing_active().map_err(|_|INVALID)?.iter().any(|cycle|cycle.plan.lease==lease))
}

fn check_released_horizons(state: &PalwChainStateV2, row: &FastCycleLeaseReceipt) -> Result<(), PalwStateV2Error> {
    if row.released_seats == 0 {
        return Ok(());
    }
    let point = state.last_point().ok_or(INVALID)?;
    let elapsed = state.selected_rate_clock_ms().map_err(|_| INVALID)?.ok_or(INVALID)?;
    if point.daa_score < row.lease.original_evidence_until_exclusive_daa
        || row.elapsed_clock(elapsed).map_err(|_| INVALID)?.0 < row.lease.coverage_until_ms
        || (row.lease.resident() && resident_service_outstanding(state, row.id())?)
    {
        return Err(INVALID);
    }
    Ok(())
}

/// Validate the forward meaning of the ordinary journal even on undo. Neither
/// direction may rewrite owner consent, revive a released seat, recycle an
/// intent, or silently drop one half of an index transition.
pub(super) fn check_delta(state: &PalwChainStateV2, delta: &super::PalwStateDeltaV2, revert: bool) -> Result<(), PalwStateV2Error> {
    let mut changed = false;
    for entry in &delta.entries {
        let super::PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if !k.starts_with(PREFIX) {
            continue;
        }
        changed = true;
        if k.starts_with(LEASE) {
            let next: FastCycleLeaseReceipt = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            next.validate().map_err(|_| INVALID)?;
            if *k != key(LEASE, next.id()) {
                return Err(INVALID);
            }
            if let Some(raw) = old {
                let prior: FastCycleLeaseReceipt = borsh::from_slice(raw).map_err(|_| INVALID)?;
                let mut same = prior.clone();
                same.released_seats = next.released_seats;
                if same != next
                    || next.released_seats == prior.released_seats
                    || (next.released_seats | prior.released_seats) != next.released_seats
                {
                    return Err(INVALID);
                }
            } else if next.accepted_block != delta.point.block
                || next.accepted_daa != delta.point.daa_score
                || next.released_seats != 0
            {
                return Err(INVALID);
            }
        } else if k.starts_with(INTENT) || k.starts_with(CAPACITY) {
            if old.is_some() || new.is_none() {
                return Err(INVALID);
            }
            let id: Hash64 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if id == Hash64::default() {
                return Err(INVALID);
            }
        } else if stock::owned_key(k) || protected::owned_key(k) {
            continue;
        } else if k.starts_with(ACTIVE) {
            if k.len() != ACTIVE.len() + 64 || old.is_some() == new.is_some() {
                return Err(INVALID);
            }
            if !borsh::from_slice::<bool>(new.as_ref().or(old.as_ref()).ok_or(INVALID)?).map_err(|_| INVALID)? {
                return Err(INVALID);
            }
        } else if [DUE, CASE, PENDING].iter().any(|prefix| k.starts_with(prefix)) {
            if old.is_some() == new.is_some() {
                return Err(INVALID);
            }
        } else {
            return Err(INVALID);
        }
    }
    stock::check_delta(delta)?;
    protected::check_delta(delta)?;
    if changed {
        validate_state(state)?;
        if revert && state.last_point().map(|p| p.block) != Some(delta.point.block) {
            return Err(INVALID);
        }
    } else {
        validate_live(state)?;
    }
    Ok(())
}

/// Native delta replay may touch BMR1 rows without changing a lease row (for
/// example an actual adverse principal collection). Live holds are therefore
/// checked even on those deltas. Full historical checks run on changed leases.
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &super::PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    let changed = delta.entries.iter().any(|entry| {
        matches!(entry,
        super::PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,..} if key.starts_with(PREFIX))
    });
    if changed {
        validate_state(state)?;
    } else {
        validate_live(state)?;
    }
    if let Some(route) = &state.kernel_route {
        for entry in &delta.entries {
            let super::PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, .. } = entry else { continue };
            if !k.starts_with(LEASE) {
                continue;
            }
            let Some(raw) = route.aux.get(&(TABLE, k.clone())) else { continue };
            let row: FastCycleLeaseReceipt = borsh::from_slice(raw).map_err(|_| INVALID)?;
            check_released_horizons(state, &row)?;
            if state.last_point().is_some_and(|p| p.block == row.accepted_block) {
                let elapsed = state.selected_rate_clock_ms().map_err(|_| INVALID)?.ok_or(INVALID)?;
                if row.elapsed_clock(elapsed).map_err(|_| INVALID)?.0 != row.accepted_clock_ms {
                    return Err(INVALID);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
