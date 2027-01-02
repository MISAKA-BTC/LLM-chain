//! Conservative cross-lane reader of native GC2 prepared service.
//! The ordinary writers query DAA ranges rather than guessing the selected
//! chain ordinal from blue score.

use super::{
    PalwChainStateV2,
    gc2_dealer_funding::{FundingPolicy, FundingRecord, FundingTerms},
    gc2_dealer_reader::DealerGrant,
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    config::params::Params,
    palw_native_resource_v1::NativeRetainedV1,
    palw_tb1::{
        stage_capacity,
        winner_capacity::gc2_budget::{PositionSupply, SelectedCalendar},
    },
    tx::{TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeSet, io};

/// This preauthorization can only be retained by the versioned GC2 admission
/// owner after checking the dedicated grant, funded source and isolated policy.
pub const PENDING_FUNDING: &[u8] = b"gc2/native-pending-funding/v1/";
pub const SERVICE_FEE_LOCK: &[u8] = b"gc2/native-service-fee-lock/v1/";

/// Pinned shared slice. The adopter sets ordinary traffic and stock budgets
/// explicitly. No shipped profile contributes values to this policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct SharedSupply {
    pub positions: u16,
    pub total: [u64; 6],
    pub ordinary: [u64; 6],
    /// Dedicated GC2 retention partition, after ordinary and legacy stock.
    pub retained_bytes: u64,
    pub io_available: u64,
    pub transport_available: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct PendingFunding {
    pub grant: DealerGrant,
    pub policy: FundingPolicy,
    pub payment_budget: Hash64,
    pub until_daa: u64,
    pub fee_inputs: Vec<TransactionOutpoint>,
}

pub struct NativeCalendar {
    // Keep the decode/clone budget with the plan through the last funding check.
    pub prepared: NativeRetainedV1<PendingFunding>,
    parent: Hash64,
    maximum_daa_step: u64,
    stock: u64,
    fees: u64,
    positions: Vec<PositionSupply>,
}

impl NativeCalendar {
    pub fn selected(&self) -> SelectedCalendar<'_> {
        SelectedCalendar {
            parent: self.parent,
            // The native DAA clock may repeat or skip. A positive floor cannot
            // be taken from the descriptor or inferred from observed speed.
            min_daa_per_block: 0,
            max_daa_per_block: self.maximum_daa_step,
            retained_bytes_available: self.stock,
            funded_service: self.prepared.payment_budget,
            service_fee_budget: self.fees,
            positions: &self.positions,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExistingGc2Capacity {
    pub resources: [u64; 6],
    pub io: u64,
    pub transport: u64,
    pub retained_bytes: u64,
}

impl PalwChainStateV2 {
    pub fn gc2_dealer_grants_ready_to_activate(&self, params: &Params, blue: u64, daa: u64) -> io::Result<Vec<DealerGrant>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let limits = params.isolated_gc2_dealer_descriptor();
        let Some(limits) = limits.filter(|limits| (limits.from_daa..limits.enroll_until_daa).contains(&daa)) else {
            return Ok(Vec::new());
        };
        let mut ready = Vec::new();
        for (index, ((_, key), raw)) in route
            .aux
            .range((TABLE, PENDING_FUNDING.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(PENDING_FUNDING))
            .enumerate()
        {
            if index >= limits.max_trials as usize {
                return Err(invalid("selected GC2 pending grants exceed isolated trial budget"));
            }
            let selected: PendingFunding = borsh::from_slice(raw)?;
            super::gc2_dealer_lifecycle::plan2::opening(route, &selected)?;
            let grant = selected.grant;
            if &key[PENDING_FUNDING.len()..] != grant.reserved_capacity.as_byte_slice() {
                return Err(invalid("selected GC2 pending grant differs from its reservation reference"));
            }
            if blue >= grant.exchange_from_blue
                || daa >= grant.round.release_from_daa
                || !self.gc2_dealer_funding_ready(grant.round.slot, grant.reserved_capacity)
            {
                continue;
            }
            ready.push(grant);
        }
        Ok(ready)
    }

    /// Resolve the policy opening and grant from the selected immutable
    /// authorization, then recheck every service outpoint in the candidate's
    /// normal UTXO view. Missing authorization or locks never create supply.
    pub fn gc2_native_calendar(
        &self,
        params: &Params,
        parent: Hash64,
        terms: &FundingTerms,
        mut unspent: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> io::Result<NativeCalendar> {
        if self.last_point().is_none_or(|point| point.block != parent) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "GC2 shared calendar parent unavailable"));
        }
        let route = self.kernel_route.as_ref().ok_or_else(|| invalid("GC2 native calendar unavailable"))?;
        // Keep the bounded pending-plan lease alive through UTXO and calendar checks.
        let prepared = super::gc2_dealer_lifecycle::plan2::read_pending(route, terms.reservation)?
            .ok_or_else(|| invalid("selected GC2 fee and capacity authorization unavailable"))?;
        let plan = super::gc2_dealer_lifecycle::plan2::opening(route, &prepared)?;
        if plan.is_none_or(|p| !super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(p.version)) && terms.parent != parent {
            return Err(invalid("GC2 funding terms name a different selected parent"));
        }
        if prepared.grant.round.authorization != terms.grant
            || prepared.grant.reserved_capacity != terms.reservation
            || prepared.policy.id()? != terms.capacity_policy
            || prepared.payment_budget != terms.payment_budget
            || prepared.fee_inputs.is_empty()
            || prepared.fee_inputs.len() > 64
        {
            return Err(invalid("GC2 selected capacity or fee authorization differs"));
        }
        let mut seen = BTreeSet::new();
        let fees = prepared.fee_inputs.iter().try_fold(0u64, |amount, outpoint| {
            let entry = unspent(outpoint).ok_or_else(|| invalid("GC2 reserved service outpoint unavailable"))?;
            verify_fee_lock(route, outpoint, prepared.payment_budget)?;
            if !seen.insert(super::PalwBondKeyV2(*outpoint)) || terms.bonds.iter().any(|bond| bond.0 == *outpoint) {
                return Err(invalid("GC2 service budget repeats or changes a selected funding input"));
            }
            amount.checked_add(entry.amount).ok_or_else(|| invalid("GC2 funded service budget overflow"))
        })?;

        self.project_gc2_native_calendar(params, parent, prepared, fees)
    }

    pub(super) fn project_gc2_native_calendar(
        &self,
        params: &Params,
        parent: Hash64,
        prepared: NativeRetainedV1<PendingFunding>,
        fees: u64,
    ) -> io::Result<NativeCalendar> {
        let point = self
            .last_point()
            .filter(|point| point.block == parent)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 shared calendar parent unavailable"))?;
        let policy = prepared.policy.shared;
        let maximum_daa_step = params.mergeset_size_limit_history().upper_bound();
        if policy.positions == 0 || policy.positions > 16_384 || maximum_daa_step == 0 || policy.total[0] != 1 {
            return Err(invalid("invalid GC2 adopted shared calendar bounds"));
        }
        if crate::palw_gc2::shared_court_schedule::is_shared_id_for_state(self, prepared.policy.id()?)? {
            if !crate::palw_gc2::shared_court_schedule::selected(params, point.daa_score)
                || policy != crate::palw_gc2::shared_court_schedule::supply_for_state(self)?
            {
                return Err(invalid("shared dealer policy outside isolated calendar"));
            }
            // This authorized conditional PLAN3 books exact marker windows, with no speculative future ordinals.
            // Its DEAL2 check reopens and charges those original windows and all actual retained stock.
            return Ok(NativeCalendar {
                prepared,
                parent,
                maximum_daa_step,
                stock: policy.retained_bytes,
                fees,
                positions: Vec::new(),
            });
        }
        let tb1 = stage_capacity::future_mass_peak(self, point.blue_score, point.daa_score, None)?;
        let (court, court_markers) = self.gc2_legacy_court_load(point.daa_score).map_err(invalid)?;
        let horizon = u64::from(policy.positions)
            .checked_mul(maximum_daa_step)
            .and_then(|delta| point.daa_score.checked_add(delta))
            .ok_or_else(|| invalid("GC2 selected DAA projection overflow"))?;
        let gc2 = self.gc2_capacity_with_pending_exclusion(point.daa_score, horizon, Some(prepared.grant.reserved_capacity))?;
        let stock = policy.retained_bytes.checked_sub(gc2.retained_bytes).ok_or_else(|| invalid("GC2 retained stock exhausted"))?;

        let mut positions = Vec::with_capacity(usize::from(policy.positions));
        for _ in 0..policy.positions {
            // Older marker schedules do not identify these selected ordinals.
            // Conservatively treat a possible earlier obligation as occupying
            // the marker. Distinct protected axes remain separately accounted.
            let old_marker = u64::from(court_markers || tb1 != [0; 2]);
            let gc2_marker = u64::from(gc2.resources[0] != 0);
            let mut total = policy.total;
            let mut ordinary = policy.ordinary;
            if old_marker != 0 || gc2_marker != 0 {
                total[0] = 0;
                ordinary[0] = 0;
            }
            positions.push(PositionSupply {
                total,
                ordinary,
                tb1: [0, 0, tb1[0], tb1[1], 0, 0],
                court: [0, 0, court.compute_mass, court.transient_mass, 0, court.verification_units],
                gc2: [0, gc2.resources[1], gc2.resources[2], gc2.resources[3], gc2.resources[4], gc2.resources[5]],
                remaining_io: policy
                    .io_available
                    .checked_sub(gc2.io)
                    .ok_or_else(|| invalid("GC2 outstanding I/O exceeds native budget"))?,
                remaining_transport: policy
                    .transport_available
                    .checked_sub(gc2.transport)
                    .ok_or_else(|| invalid("GC2 outstanding transport exceeds native budget"))?,
            });
        }
        Ok(NativeCalendar { prepared, parent, maximum_daa_step, stock, fees, positions })
    }

    pub fn gc2_native_locked_fee_outpoints(&self) -> io::Result<Vec<TransactionOutpoint>> {
        let mut locked = Vec::new();
        let Some(route) = &self.kernel_route else { return Ok(locked) };
        for ((_, key), raw) in route
            .aux
            .range((TABLE, SERVICE_FEE_LOCK.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(SERVICE_FEE_LOCK))
        {
            let budget: Hash64 = borsh::from_slice(raw)?;
            if budget == Hash64::default() {
                return Err(invalid("GC2 native fee lock has no reservation"));
            }
            locked.push(borsh::from_slice(&key[SERVICE_FEE_LOCK.len()..])?);
        }
        Ok(locked)
    }

    pub fn gc2_capacity_in_daa_range(&self, from: u64, until_inclusive: u64) -> io::Result<ExistingGc2Capacity> {
        self.gc2_capacity_with_pending_exclusion(from, until_inclusive, None)
    }

    pub(super) fn gc2_capacity_with_pending_exclusion(
        &self,
        from: u64,
        until_inclusive: u64,
        exclude_pending: Option<Hash64>,
    ) -> io::Result<ExistingGc2Capacity> {
        if from > until_inclusive {
            return Err(invalid("invalid GC2 shared-capacity interval"));
        }
        let mut load = ExistingGc2Capacity::default();
        let Some(route) = &self.kernel_route else { return Ok(load) };
        load.retained_bytes = super::gc2_dealer_lifecycle::plan2::unfunded_authorization_stock(route, exclude_pending)?;
        use super::gc2_dealer_funding::FUNDING_KEY;
        for ((_, key), raw) in route
            .aux
            .range((TABLE, FUNDING_KEY.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(FUNDING_KEY))
        {
            let row: FundingRecord = borsh::from_slice(raw)?;
            if &key[FUNDING_KEY.len()..] != row.terms.reservation.as_byte_slice() {
                return Err(invalid("GC2 retained capacity does not match its native key"));
            }
            // Loss of admission time by itself does not settle the original
            // evidence liability. The terminal path will retire this stock.
            load.retained_bytes = add(load.retained_bytes, row.retained_bytes)?;
            for stage in &row.positions {
                if stage.daa_windows.iter().any(|&[low, high]| low <= until_inclusive && high >= from) {
                    for (total, needed) in load.resources.iter_mut().zip(stage.demand) {
                        *total = add(*total, needed)?;
                    }
                    load.io = add(load.io, stage.io)?;
                    load.transport = add(load.transport, stage.transport)?;
                }
            }
        }
        super::gc2_dealer_lifecycle::conditional::add_existing(route, from, until_inclusive, exclude_pending, &mut load)?;
        Ok(load)
    }

    /// Legacy bookings cannot claim a possible GC2 marker position. Treat
    /// uncertain overlaps conservatively when projecting ordinary obligations.
    pub(crate) fn gc2_marker_overlaps(&self, from: u64, until_inclusive: u64) -> io::Result<bool> {
        Ok(self.gc2_capacity_in_daa_range(from, until_inclusive)?.resources[0] != 0)
    }
}

/// Before funding, each original input is held for exactly its signed budget.
pub(super) fn verify_fee_lock(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    outpoint: &TransactionOutpoint,
    budget: Hash64,
) -> io::Result<()> {
    if budget == Hash64::default()
        || route.aux.get(&(TABLE, fee_lock_key(outpoint)?)).map(Vec::as_slice) != Some(budget.as_byte_slice())
    {
        return Err(invalid("GC2 reserved service input differs from its original payment budget"));
    }
    Ok(())
}

pub fn fee_lock_key(outpoint: &TransactionOutpoint) -> io::Result<Vec<u8>> {
    Ok([SERVICE_FEE_LOCK, &borsh::to_vec(outpoint)?].concat())
}

fn add(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b).ok_or_else(|| invalid("GC2 aggregate service budget overflow"))
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

crate::palw_native_resource_v1::native_struct!(PendingFunding; grant, policy, payment_budget, until_daa, fee_inputs);
crate::palw_native_resource_v1::native_struct!(SharedSupply; positions, total, ordinary, retained_bytes, io_available, transport_available);
