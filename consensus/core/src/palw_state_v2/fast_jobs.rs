//! Prior selected-ledger job offers, exact reward reservations and Original
//! fee locks. A profile fixes the explicit finite number of slots per cycle.
//! VSS and the later EXEC registration consume this receipt, never a local file.
use super::palw_bond_budget_fold_v1::PalwBudgetGrowthV1;
use super::*;
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1};
use crate::{
    api::ConsensusApi,
    config::params::Params,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_bond_budget_v1::{
        PalwBondBudgetMirrorV1, PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetAskV1, PalwBudgetDimV1,
        PalwBudgetOriginV1, PalwBudgetRefusalV1, PalwBudgetVectorV1, PalwBudgetWriteV1,
    },
    palw_fast_final600::{
        ConsensusTimeMs, EXEC_RELEASE_END_MS, FastFinalProfileV1, ORIGINAL_WINDOW_MS, PREPARED_CYCLES_AHEAD,
        offer::{self, JobOfferV1},
    },
    palw_model_market_v1::moe2::settlement::Moe2ExecSlot,
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
    tx::{TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeSet, io};

mod resources;
pub use resources::{JobResourceHoldV1, JobResourcesV1, PreparedJobRoomV1};

pub const PREFIX: &[u8] = b"FastJob/v1/";
pub(super) const OFFER: &[u8] = b"FastJob/v1/offer/";
const QUEUE: &[u8] = b"FastJob/v1/queue/";
const COLLECT: &[u8] = b"FastJob/v1/collect/";
const GLOBAL: &[u8] = b"FastJob/v1/global/";
const ASSIGNED: &[u8] = b"FastJob/v1/independent-job/";
const FUNDING: &[u8] = b"FastJob/v1/funding/";
pub(super) const PUBLIC_CONTRACT: &[u8] = b"FastJob/v1/public-minimal/";
const ACTIVE: &[u8] = b"FastJob/v1/active/";
const FEE_LOCK: &[u8] = b"FastJob/v1/fee-lock/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid selected FastFinal600 job queue");
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn key(p: &[u8], id: Hash64) -> Vec<u8> {
    [p, id.as_byte_slice()].concat()
}
fn queue_key(lease: Hash64, sequence: u64) -> Vec<u8> {
    [QUEUE, lease.as_byte_slice(), &sequence.to_be_bytes()].concat()
}
fn fee_payer(key: &[u8]) -> Hash64 { kaspa_hashes::blake2b_512_address_payload(key) }
pub(super) fn fee_key(input: TransactionOutpoint) -> Vec<u8> {
    [FEE_LOCK, &borsh::to_vec(&input).expect("fixed outpoint")].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FrozenCycleQueueV1 {
    pub version: u16,
    pub lease: Hash64,
    pub profile: Hash64,
    pub source_anchor: Hash64,
    pub accepted_block: Hash64,
    pub registration_set: Hash64,
    pub funding_reservation: Hash64,
    pub resource_envelope: Hash64,
    pub cycle_sequence: u64,
    pub accepted_daa: u64,
    pub accepted_blue: u64,
    pub accepted_clock_ms: u64,
    pub inner_offer_ids: Vec<Hash64>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum JobPhaseV1 {
    Queued,
    ExecBound { close: Hash64, slot: u64, reservation: Hash64 },
    Unexecuted { block: Hash64, clock_ms: u64 },
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AcceptedJobOfferV1 {
    pub offer: JobOfferV1,
    pub accepted: PalwBlockContextV2,
    pub accepted_clock_ms: u64,
    pub reward_reservation: Hash64,
    pub reserved_reward_sompi: u64,
    pub fee_source_amount: u64,
    pub fee_payer: Hash64,
    pub phase: JobPhaseV1,
    /// Set only by ordinary native UTXO acceptance, never by mempool or source
    /// publication. Its exact receipt is retained in the funding submodule.
    pub original_fee_paid: Option<Hash64>,
    pub original_fee_released: bool,
}
impl AcceptedJobOfferV1 {
    pub fn id(&self) -> Hash64 {
        self.offer.id()
    }
    fn validate(&self) -> io::Result<()> {
        if self.accepted.block==Hash64::default()||self.accepted.block==self.offer.source_anchor{
            return Err(invalid("invalid immutable job offer acceptance point"))
        }
        self.validate_terms()
    }
    fn validate_terms(&self)->io::Result<()> {
        if self.reward_reservation != self.offer.reward_reservation()
            || self.reserved_reward_sompi != self.offer.job.quote.limits.max_reward
            || self.fee_source_amount < self.offer.original_fee.maximum_fee
            || self.fee_payer != fee_payer(&self.offer.original_fee.payer_key)
            || self.original_fee_paid == Some(Hash64::default())
            || self.original_fee_paid.is_some() && self.original_fee_released
        {
            return Err(invalid("invalid immutable job offer receipt"));
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct VerifiedJobAdmission {
    controls: Option<crate::palw_unified_carrier_and_eligibility_v1::schedule::reserved::Booking>,
    // Private, ephemeral, bound to receipt.accepted and expected_parent.
    shared_job_capacity: bool,
    expected_parent: Hash64,
    registration_from: u64,
    admission_block: Option<Hash64>,
    receipt: AcceptedJobOfferV1,
    capital: u64,
    ask: PalwBudgetAskV1,
    review_snapshot: Option<crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1>,
    review_fee: Option<super::minimal_review_fee::VerifiedFeeReserveV1>,
}
impl VerifiedJobAdmission {
    pub fn receipt(&self) -> &AcceptedJobOfferV1 {
        &self.receipt
    }
}

pub(super) fn offer_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    id: Hash64,
) -> io::Result<Option<AcceptedJobOfferV1>> {
    let Some(raw) = route.aux.get(&(TABLE, key(OFFER, id))) else { return Ok(None) };
    let row: AcceptedJobOfferV1 = borsh::from_slice(raw)?;
    row.validate()?;
    if row.id() != id {
        return Err(invalid("job row changes signed offer id"));
    }
    Ok(Some(row))
}

impl PalwChainStateV2 {
    fn fast_job_active_ids(&self) -> io::Result<BTreeSet<Hash64>> {
        let Some(route) = &self.kernel_route else { return Ok(BTreeSet::new()) };
        route
            .aux
            .range((TABLE, ACTIVE.to_vec())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE))
            .map(|((_, k), v)| {
                let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid active job key"))?);
                let lease: Hash64 = borsh::from_slice(v)?;
                if self.fast_cycle_offer(id)?.is_none_or(|r| r.offer.lease != lease) {
                    return Err(invalid("active job owner mismatch"));
                }
                Ok(id)
            })
            .collect()
    }
    /// Immutable acceptance-time public contract. Verify isolated pins too,
    /// but never expose one as a public adoption.
    pub fn fast_job_public_contract(&self, id: Hash64) -> io::Result<Option<Hash64>> {
        let stored = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key(PUBLIC_CONTRACT, id))))
            .map(|raw| borsh::from_slice::<Hash64>(raw)).transpose()?;
        let Some(row) = self.fast_cycle_offer(id)? else {
            if stored.is_some() { return Err(invalid("public contract lost its accepted Job")); }
            return Ok(None);
        };
        let descriptor = if row.offer.version == 2 { self.gc2_minimal_contract()? } else { None };
        if stored != offer_contract(descriptor, &row)? { return Err(invalid("Job contract differs from its receipt")); }
        Ok(stored.filter(|_| matches!(descriptor, Some(super::gc2_protocol_profile::MinimalContract::Public(_)))))
    }

    /// A resident lease uses its own two Ready rounds. Inspect the bounded
    /// active lease index, never old receipts or an online committee. The
    /// observation grants no Job and cannot append to an occupied cycle.
    pub(crate) fn first_exec_resident_ready(
        &self, elapsed_ms: u64, blue: u64, daa: u64,
    ) -> io::Result<Option<bool>> {
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        let mut resident = None;
        for duty in self.fast_cycle_leases()? {
            let lease = &duty.lease;
            if !lease.resident() {
                continue;
            }
            resident = Some(false);
            if duty.released_seats != 0 || daa >= lease.original_service_until_exclusive_daa {
                continue;
            }
            let clock = duty.elapsed_clock(elapsed_ms)?;
            if clock.0 < duty.accepted_clock_ms || clock.0 >= lease.coverage_until_ms {
                continue;
            }
            let sequence = CycleLeaseV1::intake_sequence_for(lease.version, &duty.profile, clock).map_err(invalid)?;
            if self.fast_job_window(&duty, sequence, clock, blue, daa)?
                && self.fast_cycle_queue(duty.id(), sequence)?.is_none()
                && collection::global_ids(self, &duty.profile, sequence)?.is_empty()
            {
                return Ok(Some(true));
            }
        }
        Ok(resident)
    }

    /// Fresh assignment, unsigned preflight and selected acceptance. A V4
    /// preparation receipt alone cannot open the Job window.
    pub fn fast_job_window(&self, duty: &super::fast_cycle::FastCycleLeaseReceipt,
        sequence: u64, clock: ConsensusTimeMs, blue: u64, daa: u64) -> io::Result<bool> {
        Ok(self.fast_job_window_terms(duty, sequence, clock, blue, daa)? && self.fast_job_authority_active(&duty.lease)?)
    }

    fn fast_job_window_terms(&self, duty: &super::fast_cycle::FastCycleLeaseReceipt,
        sequence: u64, clock: ConsensusTimeMs, blue: u64, daa: u64) -> io::Result<bool> {
        let lease = &duty.lease;
        if !lease.admits_sequence(sequence) || clock.0 >= lease.intake_cut(&duty.profile, sequence).map_err(invalid)? {
            return Ok(false);
        }
        if !lease.independent() { return Ok(true); }
        if crate::palw_fast_final600::cycle::CycleLeaseV1::intake_sequence_for(lease.version, &duty.profile, clock).map_err(invalid)? != sequence
            || daa >= lease.original_service_until_exclusive_daa { return Ok(false); }
        self.fast_job_ready_for_sequence(duty, sequence, clock, blue, daa, 0..=u64::MAX)
    }

    // Lookahead can inspect a prepared round without opening its intake.
    // The accepting path above always checks the exact live sequence first.
    fn fast_job_ready_for_sequence(&self, duty: &super::fast_cycle::FastCycleLeaseReceipt,
        sequence: u64, clock: ConsensusTimeMs, blue: u64, daa: u64,
        opening: std::ops::RangeInclusive<u64>) -> io::Result<bool> {
        let lease = &duty.lease;
        let Some(ready) = self.fast_vss_ready(duty.id(), sequence)? else { return Ok(false); };
        let refs = crate::palw_fast_final600::cycle::CyclePlanV1::independent(lease, sequence)
            .and_then(|plan| plan.round_refs(lease, &duty.profile)).map_err(invalid)?;
        Ok(ready.lease == duty.id() && ready.cycle_sequence == sequence
            && opening.contains(&ready.accepted.daa_score) && ready.accepted.blue_score < blue && ready.accepted.daa_score <= daa
            && ready.accepted.clock_ms <= clock.0
            && ready.rounds.iter().zip(refs).all(|(q, r)| q.round == r.id()))
    }

    pub fn fast_cycle_offer(&self, id: Hash64) -> io::Result<Option<AcceptedJobOfferV1>> {
        self.kernel_route.as_ref().map(|route| offer_from_route(route, id)).transpose().map(Option::flatten)
    }
    pub fn fast_cycle_offer_for_terms(
        &self,
        terms: &crate::palw_fast_final600::CycleTermsV1,
    ) -> io::Result<Option<AcceptedJobOfferV1>> {
        Ok(self.fast_cycle_offer_and_slot_for_terms(terms)?.map(|(offer, _)| offer))
    }

    /// Resolve both the immutable funding index and the actual frozen slot.
    /// The round source is the signed lease anchor for independent rounds.
    /// The later collection still owns the registration set and slot order.
    fn fast_cycle_offer_and_slot_for_terms(
        &self,
        terms: &crate::palw_fast_final600::CycleTermsV1,
    ) -> io::Result<Option<(AcceptedJobOfferV1, u64)>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(FUNDING, terms.funding_reservation)))) else {
            return Ok(None);
        };
        let id: Hash64 = borsh::from_slice(raw)?;
        let row = self.fast_cycle_offer(id)?.ok_or_else(|| invalid("funding index lost its actual signed offer"))?;
        let lease = self.fast_cycle_lease(row.offer.lease)?.ok_or_else(|| invalid("funded offer lost original lease"))?;
        let queue = self
            .fast_cycle_queue(row.offer.lease, row.offer.cycle_sequence)?
            .ok_or_else(|| invalid("execution terms precede the native preparation freeze"))?;
        if row.reward_reservation != terms.funding_reservation
            || queue.registration_set != terms.registration_set
            || row.offer.profile != terms.profile
            || row.offer.network != terms.network
            || row.offer.cycle_sequence != terms.cycle_sequence
            || row.offer.job.gc2.resource_envelope != terms.resource_envelope
            || (if lease.lease.independent() { lease.lease.source_anchor } else { queue.source_anchor }) != terms.source_anchor
            || lease.lease.role_assignment != terms.role_assignment
            || lease.lease.role_epoch != terms.role_epoch
        {
            return Err(invalid("signed execution terms change the original frozen job authority"));
        }
        let slot = queue.inner_offer_ids.binary_search(&id).ok().and_then(|i| u64::try_from(i).ok())
            .ok_or_else(|| invalid("funded offer has no frozen registration slot"))?;
        Ok(Some((row, slot)))
    }
    pub fn fast_cycle_queue(&self, lease: Hash64, sequence: u64) -> io::Result<Option<FrozenCycleQueueV1>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, queue_key(lease, sequence)))) else {
            return Ok(None);
        };
        let queue: FrozenCycleQueueV1 = borsh::from_slice(raw)?;
        if queue.version != 2 || queue.lease != lease || queue.cycle_sequence != sequence {
            return Err(invalid("invalid native frozen job collection"));
        }
        collection::validate_queue(self, &queue)?;
        Ok(Some(queue))
    }
    /// Bounded by native admission: only offers awaiting EXEC/Original are
    /// enumerated. Compact past receipts never enter the holder polling set.
    pub fn fast_cycle_pending_jobs(&self) -> io::Result<Vec<AcceptedJobOfferV1>> {
        self.fast_job_active_ids()?
            .into_iter()
            .map(|id| self.fast_cycle_offer(id)?.ok_or_else(|| invalid("active job has no signed receipt")))
            .collect()
    }
    pub fn fast_job_locked_fee_outpoints(&self) -> io::Result<Vec<TransactionOutpoint>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        route
            .aux
            .range((TABLE, FEE_LOCK.to_vec())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(FEE_LOCK))
            .map(|((_, k), value)| {
                let point: TransactionOutpoint = borsh::from_slice(&k[FEE_LOCK.len()..])?;
                let id: Hash64 = borsh::from_slice(value)?;
                let row = self.fast_cycle_offer(id)?.ok_or_else(|| invalid("fee lock lost original offer"))?;
                if row.offer.original_fee.input != point || row.original_fee_paid.is_some() || row.original_fee_released {
                    return Err(invalid("fee lock is not the original pending source"));
                }
                Ok(point)
            })
            .collect()
    }
}

/// Same parent-derived clock as ordinary carrier folding. The candidate's own
/// timestamp, a wall clock and its DAA are never substituted for this value.
pub fn inclusion_clock(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    profile: &FastFinalProfileV1,
) -> io::Result<ConsensusTimeMs> {
    let point = state.last_point().ok_or_else(|| invalid("cycle/Job has no selected parent"))?;
    let schedule = params.palw_exec_schedule.ok_or_else(|| invalid("cycle/Job lacks adopted SCHEDULE"))?;
    if !matches!(schedule.rate_clock,NativeRateClockPolicy::SelectedPrefixMonotonicV2{origin_ms} if origin_ms==profile.origin_ms)
        || Params::fast_final600_schedule_id(&schedule) != profile.carrier_policy
    {
        return Err(invalid("cycle/Job clock differs from adopted carrier"));
    }
    let old = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("cycle/Job parent cursor unavailable"))?;
    let header = native.get_header(point.block).map_err(io::Error::other)?;
    if crate::hashing::header::hash(&header) != point.block {
        return Err(invalid("cycle/Job parent header mismatch"));
    }
    let elapsed =
        schedule.rate_clock.fold_elapsed_ms(Some(old), header.timestamp).ok_or_else(|| invalid("cycle/Job clock before origin"))?;
    profile.consensus_time(elapsed).map_err(invalid)
}

/// The native caller supplies the actual parent's UTXOs and an independent
/// locked-input predicate covering responsibility bonds, DNS, GC2 and all
/// other existing reservations. No caller-created receipt is accepted.
pub fn verify_admission(
    params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,point:PalwBlockContextV2,payload:&[u8],
    candidate_spends:impl Fn(&TransactionOutpoint)->bool,
    unspent:impl FnMut(&TransactionOutpoint)->Option<UtxoEntry>,locked:impl FnMut(&TransactionOutpoint)->bool,
)->io::Result<VerifiedJobAdmission>{
    if point.block==Hash64::default()||state.last_point().is_none_or(|p|p.block==point.block){
        return Err(invalid("job admission requires an actual distinct accepting block"))
    }
    let profile=params.palw_fast_final600_at(point.daa_score).ok_or_else(||invalid("inactive job offer profile"))?;
    let body=offer::decode_and_verify(payload,&profile,|bond|state.bond(bond)?.pubkey.as_slice().try_into().ok())?;
    let (receipt,capital,ask,review_snapshot,review_fee)=project_offer(
        params,native,state,point,body,candidate_spends,unspent,locked)?;
    receipt.validate()?;
    let shared_job_capacity = crate::palw_tb1::common_role::handover::generation::shared_job_capacity_at(params, point.daa_score);
    let quote = &receipt.offer.job.quote;
    let registration_from = quote.budget_registration_from(params, point.daa_score).ok_or_else(|| invalid("inactive Job registration"))?;
    let admission_block = state.effective_admission_receipt_at_cut(quote.model, point.daa_score, params.palw_current_protocol_cut())
        .map(|(block, _)| block);
    let controls=control_slots::quote(params,native,state,&receipt.offer,point.daa_score)?;
    let proof=VerifiedJobAdmission{controls,shared_job_capacity,registration_from,admission_block,expected_parent: state.last_point().ok_or_else(||invalid("missing Job parent"))?.block,receipt,capital,ask,review_snapshot,review_fee};
    check_initial_stock(state,&proof)?;
    Ok(proof)
}

/// Only selected-ledger capacity holds are retryable on another pass.
/// Invalid contracts, missing proofs and arithmetic faults remain errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClaimCapacityHold {
    #[error("selected ROLE keys pending: assignment={assignment} edge={edge} seat_mask={pending:#06b}")]
    ElectedKeys { assignment: Hash64, edge: u8, pending: u8 },
    #[error("legacy Court marker held; wait for selected release")]
    Legacy,
    #[error("Court phases full: used={used} limit={limit} need=1; wait for selected release")]
    Count { used: usize, limit: u16 },
    #[error("{scope} shortage: compute={compute} transient={transient} verification={verification}; wait for selected release")]
    Service { scope: &'static str, compute: u64, transient: u64, verification: u64 },
    #[error("insufficient winner material stock: missing={bytes} bytes")]
    Material { bytes: u128 },
    #[error("insufficient shared Court/TB1/GC2 material stock: missing={bytes} bytes")]
    SharedMaterial { bytes: u128 },
    #[error("original lease has no room for protected fault and terminal receipts: lease={lease} retained={retained} review={review}")]
    Lease { lease: Hash64, retained: u64, review: u64 },
    #[error("FastJob reward capacity unavailable: {reason}")]
    Reward { reason: PalwBudgetRefusalV1 },
    #[error("wait for the selected allocation epoch before quoting a FastJob reward")]
    AllocationRoll,
    #[error("review slots full: pending={pending} active={active} limit={limit}")]
    Reviews { pending: u32, active: u32, limit: u32 },
    #[error("independent Job cannot reach both review rounds before its original deadline")]
    ReviewWindow,
}

impl ClaimCapacityHold {
    pub fn into_error(self) -> io::Error {
        io::Error::new(io::ErrorKind::WouldBlock, self)
    }
}

struct RewardReservation {
    dedicated: bool,
    capital: u64,
    claim: Hash64,
    bond: PalwBondKeyV2,
    model: Hash64,
    daa: u64,
    ask: PalwBudgetAskV1,
    origin: PalwBudgetOriginV1,
}

impl RewardReservation {
    fn new(row: &AcceptedJobOfferV1, offer: Hash64, capital: u64, ask: PalwBudgetAskV1) -> Option<Self> {
        let quote = &row.offer.job.quote;
        Some(Self {
            capital,
            dedicated: quote.plan == crate::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms,
            claim: row.reward_reservation,
            bond: quote.funding_bond,
            model: quote.model,
            daa: row.accepted.daa_score,
            ask,
            origin: PalwBudgetOriginV1::FastJobOffer {
                expires_at: quote.deadline.checked_add(1)?,
                offer,
                source_anchor: row.offer.source_anchor,
            },
        })
    }

    fn reserve(
        &self,
        budget: &mut PalwBondBudgetStateV1,
        policy: &PalwBondBudgetPolicyV1,
        writes: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<PalwBudgetVectorV1, PalwBudgetRefusalV1> {
        budget.reserve_quoted_exec(
            policy, self.capital, self.claim, self.bond, self.model, self.daa, self.ask, self.origin, self.dedicated, writes,
        )
    }

    fn preview(&self, budget: &PalwBondBudgetStateV1, mirror: &PalwBondBudgetMirrorV1) -> io::Result<()> {
        if !mirror.active_at(self.daa) || mirror.policy.digest() != budget.header.policy_digest {
            return Err(invalid("inactive or mismatched FastJob budget"));
        }
        // The selected parent cannot attest the next epoch's assignment or income.
        if mirror.allocation_epoch_at(self.daa) != budget.header.allocation.map(|epoch| epoch.index) {
            return Err(ClaimCapacityHold::AllocationRoll.into_error());
        }
        let grant = budget
            .preview_fast_job_reward(self.bond, self.model, self.claim, |scratch| {
                scratch.reserve_exec_candidate(
                    &mirror.policy, self.capital, self.claim, self.bond, self.model, self.daa, self.ask, self.origin, self.dedicated, &mut Vec::new(),
                )
            })
            .map_err(|reason| {
                use PalwBudgetRefusalV1::*;
                match reason {
                    Exhausted { .. } | OpenClaims | LiabilityExceedsCapital | UnsettledWeight | Burst { .. } => {
                        ClaimCapacityHold::Reward { reason }.into_error()
                    }
                    _ => io::Error::new(io::ErrorKind::InvalidData, reason.to_string()),
                }
            })?;
        if grant.reward_sompi != self.ask.reward_sompi {
            let reason = PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward };
            return Err(ClaimCapacityHold::Reward { reason }.into_error());
        }
        Ok(())
    }
}

// Both the single-offer quote and the pending-owner projection must
// start from the same selected pool. Only the accepting fold may create
// the first pool on an activation edge, or roll it into another epoch.
fn selected_job_budget<'p, 's>(
    params: &'p Params,
    state: &'s PalwChainStateV2,
    candidate_daa: u64,
) -> io::Result<(&'s PalwBondBudgetStateV1, &'p PalwBondBudgetMirrorV1)> {
    let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("missing FastJob consensus bundle"));
    };
    let mirror = bundle.state.bond_budget().ok_or_else(|| invalid("missing FastJob budget policy"))?;
    let budget = state.bond_budget().ok_or_else(|| invalid("missing selected FastJob budget"))?;
    let parent = state.last_point().ok_or_else(|| invalid("missing selected Job parent"))?;
    check_parent_allocation(budget, mirror, bundle.state.first_exec_at(candidate_daa), parent.daa_score)?;
    Ok((budget, mirror))
}

fn check_parent_allocation(
    budget: &PalwBondBudgetStateV1,
    mirror: &PalwBondBudgetMirrorV1,
    active: Option<crate::palw_bond_budget_v1::first_exec::Schedule>,
    parent_daa: u64,
) -> io::Result<()> {
    let Some(schedule) = active else { return Ok(()) };
    if !schedule.active_at(parent_daa) {
        return Err(ClaimCapacityHold::AllocationRoll.into_error());
    }
    if !crate::palw_bond_budget_v1::first_exec::current_pool(budget, mirror, parent_daa) {
        return Err(invalid("missing selected first EXEC allocation"));
    }
    Ok(())
}

/// Read-only native funding, reward reservation, Court capacity and exact initial-byte preflight for
/// one prospective Job at its exact selected source. This returns no admission
/// token, reserves no funds and cannot prove a multi-Job or future horizon.
pub fn preflight_unsigned(
    params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,body:&JobOfferV1,
    candidate_blue:u64,candidate_daa:u64,
    unspent:impl FnMut(&TransactionOutpoint)->Option<UtxoEntry>,locked:impl FnMut(&TransactionOutpoint)->bool,
)->io::Result<()>{
    if body.version!=2||body.review.is_none(){return Err(invalid("unsigned minimal preflight requires explicit v2 terms"))}
    let parent=state.last_point().ok_or_else(||invalid("unsigned Job preflight lacks selected parent"))?;
    if candidate_blue<=parent.blue_score||candidate_daa<parent.daa_score{
        return Err(invalid("unsigned Job preflight has stale native candidate clocks"))
    }
    // Zero is a non-authoritative sizing sentinel for the not-yet-existing
    // accepting block. validate() and bind() cannot accept this projection.
    let point=PalwBlockContextV2{block:Hash64::default(),daa_score:candidate_daa,blue_score:candidate_blue,subsidy:0};
    let (row,capital,ask,snapshot,fee)=project_offer(params,native,state,point,body.clone(),|_|false,unspent,locked)
        .map_err(unsigned_hold)?;
    control_slots::quote(params,native,state,body,candidate_daa)?;
    let lease=state.fast_cycle_lease(body.lease)?.ok_or_else(||invalid("Court capacity lease missing"))?;
    let policy=lease.profile.court;
    policy.check_native_terms(body.job.court,body.job.local,body.job.split,policy.per_turn).map_err(invalid)?;
    // Identical configured native slice to PalwTransitionExtrasV1 at acceptance.
    // No signature/admission receipt is synthesized and no capacity is reserved.
    // Shared profiles already checked count, service and both ceilings
    // in project_offer, before free_phase can reject a full book.
    if !crate::palw_tb1::common_role::handover::generation::shared_job_capacity_at(params, point.daa_score) {
        let supply=params.palw_winner_service_capacity_at(point.daa_score)
            .ok_or_else(||invalid("missing actual native Court supply"))?;
        if let Some(hold) = super::court6h::job_capacity_hold(state,point.daa_score,policy,supply).map_err(io::Error::other)? {
            return Err(hold.into_error());
        }
    }
    check_initial_stock_parts(state,&row,snapshot.as_ref(),fee.as_ref()).map_err(unsigned_hold)?;
    let (budget, mirror) = selected_job_budget(params, state, point.daa_score)?;
    RewardReservation::new(&row, row.id(), capital, ask).ok_or_else(|| invalid("FastJob deadline overflow"))?.preview(budget, mirror)
}

// Only unsigned callers may skip a locally unavailable Job. A validator
// must still reject it, never interpret a signed refusal as missing history.
fn unsigned_hold(error: io::Error) -> io::Error {
    match error.get_ref().and_then(|cause| cause.downcast_ref::<ClaimCapacityHold>()).copied() {
        Some(hold) => hold.into_error(),
        None => error,
    }
}

fn project_offer(
    params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,point:PalwBlockContextV2,body:JobOfferV1,
    candidate_spends:impl Fn(&TransactionOutpoint)->bool,
    mut unspent:impl FnMut(&TransactionOutpoint)->Option<UtxoEntry>,mut locked:impl FnMut(&TransactionOutpoint)->bool,
)->io::Result<(AcceptedJobOfferV1,u64,PalwBudgetAskV1,
    Option<crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1>,Option<super::minimal_review_fee::VerifiedFeeReserveV1>)>{
    let parent=state.last_point().ok_or_else(||invalid("job queue lacks native parent"))?;
    let profile=params.palw_fast_final600_at(point.daa_score).ok_or_else(||invalid("inactive job offer profile"))?;
    body.validate(&profile)?;
    // This is the shared unsigned/signed entry point. Existing leases,
    // accepted work and their subsequent transitions do not come through it.
    if let Some(hold) = crate::palw_tb1::common_role::handover::generation::key_intake::protected_at(
        params, state, native, point.daa_score,
    ).map_err(io::Error::other)? {
        return Err(io::Error::new(io::ErrorKind::InvalidData, ClaimCapacityHold::ElectedKeys {
            assignment: hold.assignment, edge: hold.edge, pending: hold.pending,
        }));
    }
    if let Some(hold) = state.fast_job_shared_capacity_hold(params, point.daa_score)? {
        return Err(io::Error::new(io::ErrorKind::InvalidData, hold));
    }
    let lease = state.fast_cycle_lease(body.lease)?.ok_or_else(|| invalid("job queue lacks accepted cycle lease"))?;
    if !lease.review_window_possible(&body, point.daa_score)? {
        return Err(io::Error::new(io::ErrorKind::InvalidData, ClaimCapacityHold::ReviewWindow));
    }
    let public = if body.version == 2 && (params.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash
        || params.palw_public_gc2.is_some()) {
        let descriptor = params.isolated_gc2_profile().and_then(|p| p.public_minimal_activation_at(point.daa_score))
            .ok_or_else(|| invalid("public Minimal Job requires its explicitly activated native contract"))?;
        if params.palw_exec_schedule != Some(descriptor.schedule) || profile != descriptor.profile
            || body.job.gc2.protocol_profile != descriptor.base_profile_id
            || state.gc2_minimal_contract()? != Some(super::gc2_protocol_profile::MinimalContract::Public(descriptor)) {
            return Err(invalid("public Minimal Job parent has a different cycle, schedule or adopted contract"));
        }
        Some(descriptor)
    } else { None };

    let wallet_contract = if public.is_none() && body.version == 2 {
        params.isolated_gc2_profile().and_then(|p| p.minimal_activation_at(point.daa_score))
            .filter(|v| v.credits_miner_wallet()).map(super::gc2_protocol_profile::MinimalContract::Isolated)
    } else { None };
    if wallet_contract.is_some() && state.gc2_minimal_contract()? != wallet_contract {
        return Err(invalid("Wallet Job parent lost the activated contract"));
    }

    // Revalidate the exact signed source through authenticated selected history.
    // A later tip cannot reprice the offer or replace its candidate snapshot;
    // current eligibility, UTXOs and reservations are checked separately below.
    let mut review_snapshot = None;
    let mut source_seen = false;
    let mut check_source = |source: &PalwChainStateV2| -> io::Result<()> {
        if source_seen { return Err(invalid("Job source reader repeated its authenticated state")); }
        let at = source.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if at.block != body.source_anchor || at.blue_score > parent.blue_score || at.daa_score > parent.daa_score {
            return Err(invalid("Job source differs from its signed selected ancestor"));
        }
        // A pre-handover economic snapshot cannot be held for submission
        // after activation. The current parent is checked again below.
        if !source.fast_job_authority_active(&lease.lease)? {
            return Err(invalid("Job source precedes or differs from its activated successor"));
        }
        if let Some(descriptor) = wallet_contract
            && (!descriptor.wallet_at_acceptance(at.daa_score) || source.gc2_minimal_contract()? != wallet_contract)
        {
            return Err(invalid("Wallet Job source does not carry its original contract"));
        }
        if let Some(descriptor) = public {
            if at.daa_score < descriptor.activation_daa
                || source.gc2_minimal_contract()? != Some(super::gc2_protocol_profile::MinimalContract::Public(descriptor)) {
                return Err(invalid("signed public Job source does not carry its exact adopted Minimal contract"));
            }
        }
        if profile.economics.is_some() {
            // Quote validity is evaluated at actual inclusion, just as in
            // the ordinary native quote API. The economic state stays at the
            // immutable source; a parent before valid_from is still valid.
            source.verify_fast_job_economics(params, &body.job, body.source_anchor, point.daa_score)?;
        }
        if body.review.is_some() {
            review_snapshot = Some(super::minimal_review::verify_candidate_snapshot(params, source, &body)?);
        }
        source_seen = true;
        Ok(())
    };
    if body.source_anchor == parent.block { check_source(state)?; }
    else {
        // Preserve WouldBlock for an unavailable retained link on a V3 retry.
        // A known competing branch remains an invalid source.
        let selected = super::fast_cycle::selected_ancestor(native, lease.lease.version, body.source_anchor, parent.block)?;
        if !selected {
            return Err(invalid("Job source anchor is outside selected history"));
        }
        native.palw_tb1_read_schedule_state(parent.block, body.source_anchor, &mut check_source)?;
    }
    if !source_seen { return Err(io::ErrorKind::WouldBlock.into()); }
    if let Some(given) = body.job.economics {
        let current = state.verified_model_work(params, body.job.class_id, body.job.accepted_model, point.daa_score)?
            .ok_or_else(||invalid("offered model is no longer eligible for new intake"))?;
        if given.profile != profile.id() || current.model().id() != given.model_work_profile {
            return Err(invalid("new Job crosses its original model or target generation"));
        }
        state.check_current_fast_job_target(&profile, given.target_snapshot)?;
    }

    let clock = inclusion_clock(params, native, state, &profile)?;
    if params.palw_tb1_carriage.is_some_and(|r| r.reserved_control()) {
        // A Job must survive loss of any single seat. Do not count a
        // spent lot twice or substitute another role's fee for collateral.
        for seat in 0..4 {
            if !state.fast_cycle_service_backed(body.lease, seat, clock, |p| {
                if candidate_spends(p) { None } else { unspent(p).map(|coin| coin.amount) }
            })? {
                return Err(invalid("Job needs all four independent service lots before reservation"));
            }
        }
    }
    let current = profile.cycle_at(clock).ok_or_else(|| invalid("job queue precedes adopted origin"))?;
    let last = current.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| invalid("job lookahead overflow"))?;
    let input = body.original_fee.input;
    let fee = unspent(&input).ok_or_else(|| invalid("job Original fee source is not actually unspent"))?;
    let funding = state.bond(&body.job.quote.funding_bond).ok_or_else(|| invalid("job reward bond is absent"))?;
    let funding_coin = unspent(&body.job.quote.funding_bond.0).ok_or_else(|| invalid("job reward collateral is spent"))?;
    if lease.lease.resident() {
        // The immutable snapshot alone cannot establish that the same Miner
        // still has live collateral at the actual parent.
        let snapshot = review_snapshot.as_ref().ok_or_else(|| invalid("resident Job lacks its Miner snapshot"))?;
        let miner = state.bond(&snapshot.miner_bond).ok_or_else(|| invalid("resident Job lost its Miner bond"))?;
        let input = snapshot.miner_bond.0;
        if candidate_spends(&input) || miner.pubkey.as_slice() != snapshot.miner_signing_key.as_slice()
            || unspent(&input).is_none_or(|coin| coin.amount < miner.collateral)
        {
            return Err(invalid("resident Job Miner collateral is spent or differs from the selected authority"));
        }
    }
    let payer = fee_payer(&body.original_fee.payer_key);
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("job queue lacks native reservation table"))?;
    let global = collection::global_ids(state, &profile, body.cycle_sequence)?;
    if point.daa_score < parent.daa_score
        || point.blue_score <= parent.blue_score
        || lease.closed()
        || lease.lease.profile != profile.id()
        || !lease.lease.admits_sequence(body.cycle_sequence)
        || !state.fast_job_window(&lease, body.cycle_sequence, clock, point.blue_score, point.daa_score)?
        || !params.admits_new_cycle_version(lease.lease.version, point.daa_score)
        || (lease.lease.independent() && (body.version != 2 || !global.is_empty()
            || state.fast_vss_ready(body.lease, body.cycle_sequence)?.is_none_or(|ready|
                !(body.job.earliest_open_daa..=body.job.latest_open_daa).contains(&ready.accepted.daa_score))
            || route.aux.contains_key(&(TABLE, key(ASSIGNED, body.job.id())))))
        || body.cycle_sequence < current
        || body.cycle_sequence > last
        || state.fast_cycle_queue(body.lease, body.cycle_sequence)?.is_some()
        || global.len() as u64 >= profile.max_jobs_per_cycle
        || global.contains(&body.id())
        || global.iter().any(|id| state.fast_cycle_offer(*id).ok().flatten().is_none_or(|r| r.offer.job.id() == body.job.id()))
        || route.aux.contains_key(&(TABLE, fee_key(input)))
        || locked(&input)
        || candidate_spends(&input)
        || state.bond(&PalwBondKeyV2(input)).is_some()
        || fee.amount < body.original_fee.maximum_fee
        || p2pkh_mldsa87_payload(&fee.script_public_key) != Some(payer)
        || fee.is_coinbase && fee.block_daa_score.checked_add(lease.original_fee_maturity(params)).is_none_or(|m| m > point.daa_score)
        || funding_coin.amount < funding.collateral
        || candidate_spends(&body.job.quote.funding_bond.0)
        || params.palw_post_final_policy_at(point.daa_score) != Some(body.job.post_final)
        || state.gc2_protocol_manifest()?.is_none_or(|m| m.contract_id().ok() != Some(body.job.gc2.protocol_profile))
    {
        return Err(invalid("job offer lacks exact finite selected authority, unlocked fees or preparation room"));
    }
    NativeCarriageMassParamsV22::from_consensus_params(params).packet_mass(&body.original_fee.envelope).map_err(io::Error::other)?;
    let (capital, ask) =
        body.job.quote.budget_ask_at(params, state, point.daa_score).map_err(|e| io::Error::other(format!("{e:?}")))?;
    let review_fee = super::minimal_review_fee::prepare_reserve(
        params, state, &body, point, &candidate_spends, &mut unspent, &mut locked,
    )?;
    let receipt = AcceptedJobOfferV1 {
        reward_reservation: body.reward_reservation(),
        reserved_reward_sompi: ask.reward_sompi,
        fee_source_amount: fee.amount,
        fee_payer: payer,
        offer: body,
        accepted: point,
        accepted_clock_ms: clock.0,
        phase: JobPhaseV1::Queued,
        original_fee_paid: None,
        original_fee_released: false,
    };
    receipt.validate_terms()?;
    Ok((receipt,capital,ask,review_snapshot,review_fee))
}

// The immutable contract pin is already charged by initial_stock_parts
// and restored with the Job. A v8 isolated pin carries no public authority.
fn offer_contract(descriptor: Option<super::gc2_protocol_profile::MinimalContract>, row: &AcceptedJobOfferV1) -> io::Result<Option<Hash64>> {
    use super::gc2_protocol_profile::MinimalContract;
    let Some(value) = descriptor else { return Ok(None) };
    if row.offer.version != 2 || row.accepted.daa_score < value.activation_daa
        || matches!(value, MinimalContract::Isolated(_)) && !value.credits_miner_wallet()
    {
        return Ok(None);
    }
    if row.offer.profile != value.profile.id() || row.offer.network != value.network
        || row.offer.job.gc2.protocol_profile != value.base_profile_id {
        return Err(invalid("Job differs from its original cycle or P2 scope"));
    }
    Ok(Some(value.id()?))
}

fn accepted_offer_contract(state: &PalwChainStateV2, row: &AcceptedJobOfferV1) -> io::Result<Option<Hash64>> {
    if row.offer.version != 2 { return Ok(None); }
    offer_contract(state.gc2_minimal_contract()?, row)
}

/// The unsigned preflight and accepting fold must account for the same
/// initial rows before any reward or fee reservation is bound.
fn check_initial_stock(state:&PalwChainStateV2,proof:&VerifiedJobAdmission)->io::Result<()>{
    check_initial_stock_parts(state,&proof.receipt,proof.review_snapshot.as_ref(),proof.review_fee.as_ref())
}
fn check_initial_stock_parts(state:&PalwChainStateV2,row:&AcceptedJobOfferV1,
    snapshot:Option<&crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1>,
    fee:Option<&super::minimal_review_fee::VerifiedFeeReserveV1>)->io::Result<()>{
    let offer=&row.offer;
    if offer.review.is_none(){return Ok(())}
    let duty = state.fast_cycle_lease(offer.lease)?.ok_or_else(||invalid("missing Job lease"))?;
    if duty.lease.independent() {
        super::minimal_review_fee::ownership::check_free(state, offer)?;
    }
    super::minimal_review_fee::check_review_slots(state, Some(&duty))?;
    let (total,initial_review) = initial_stock_parts(state,row,snapshot,fee,true,true)?;
    super::fast_cycle::check_review_court_stock(state,offer.lease,total,initial_review)
}

// The first offer on a lease/sequence pays for the pending-cycle index.
// Snapshots may also be shared. Charge each actual encoded row once.
fn initial_stock_parts(state:&PalwChainStateV2,row:&AcceptedJobOfferV1,
    snapshot:Option<&crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1>,
    fee:Option<&super::minimal_review_fee::VerifiedFeeReserveV1>, first_cycle:bool, first_snapshot:bool)->io::Result<(u64,u64)> {
    let offer=&row.offer;
    let duty = state.fast_cycle_lease(offer.lease)?.ok_or_else(||invalid("missing Job lease"))?;
    let initial_review = match (offer.review.as_ref(),snapshot,fee) {
        (Some(_),Some(snapshot),Some(_)) if first_snapshot => super::minimal_review::candidate_snapshot_row_growth(state,snapshot)?,
        (Some(_),Some(_),Some(_)) | (None,None,None) => 0,
        _ => return Err(invalid("Job lost original review snapshot or fee account")),
    };
    let mut total=initial_review;
    let mut add=|n:u64|->io::Result<()>{total=total.checked_add(n).ok_or_else(||invalid("Job initial stock overflow"))?;Ok(())};
    let frame=|k:Vec<u8>,size:usize|->io::Result<u64>{
        if state.kernel_route.as_ref().ok_or_else(||invalid("Job preflight has no native rows"))?.aux.contains_key(&(TABLE,k.clone())){
            return Err(invalid("Job initial frame already exists"))
        }
        u64::try_from(9+k.len()+size).map_err(|_|invalid("Job initial frame overflow"))
    };
    let id=row.id();
    add(frame(key(OFFER,id),borsh::object_length(row)?)?)?;
    let hash_bytes=borsh::object_length(&id)?;
    if duty.lease.independent() {
        add(frame(key(ASSIGNED,offer.job.id()),hash_bytes)?)?;
    }
    if accepted_offer_contract(state, row)?.is_some() { add(frame(key(PUBLIC_CONTRACT,id),hash_bytes)?)?; }
    for k in [collection::collect_key(offer.lease,offer.cycle_sequence,id),
        collection::global_offer_key(offer.profile,offer.cycle_sequence,id),key(FUNDING,row.reward_reservation),
        fee_key(offer.original_fee.input),key(ACTIVE,id)]{
        add(frame(k,hash_bytes)?)?;
    }
    if let Some(fee) = fee { add(fee.initial_retained_bytes(state)?)?; }
    add(super::court6h::job_capacity_row_growth(state,&row.accepted,offer)?)?;
    if first_cycle && state.fast_cycle_collected_offers(offer.lease,offer.cycle_sequence)?.is_empty(){
        add(super::fast_cycle::pending_cycle_row_growth(state,offer.lease,offer.cycle_sequence)?)?;
    }
    Ok((total,initial_review))
}

/// Charge the exact serialized auxiliary frame against the lease's shared
/// retained-stock reservation before writing it. Deletions refund only that
/// frame, and never the owner's financial or duty reservation.
fn write<T: BorshSerialize>(
    builder: &mut TransitionBuilder<'_>,
    lease: Hash64,
    k: Vec<u8>,
    value: Option<&T>,
) -> Result<(), PalwStateV2Error> {
    let next = value.map(borsh::to_vec).transpose().map_err(|_| INVALID)?;
    let previous = builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k.clone()))).map(Vec::len);
    let size = |v: Option<usize>| -> Result<i64, PalwStateV2Error> {
        v.map_or(Ok(0), |n| i64::try_from(1 + 4 + k.len() + 4 + n).map_err(|_| INVALID))
    };
    let delta = size(next.as_ref().map(Vec::len))?.checked_sub(size(previous)?).ok_or(INVALID)?;
    super::fast_cycle::charge_retained_stock(builder, lease, delta)?;
    builder.write_kernel_row(TABLE, k, next)
}

pub(super) fn bind(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proof: &VerifiedJobAdmission,
) -> Result<(), PalwStateV2Error> {
    let row = &proof.receipt;
    row.validate().map_err(|_| INVALID)?;
    let offer = &row.offer;
    let id = row.id();
    let lease = builder.state.fast_cycle_lease(offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let collected = builder.state.fast_cycle_collected_offers(offer.lease, offer.cycle_sequence).map_err(|_| INVALID)?;
    let first_in_cycle = collected.is_empty();
    let global = collection::global_ids(&builder.state, &lease.profile, offer.cycle_sequence).map_err(|_| INVALID)?;
    if point != &row.accepted
        || builder.state.last_point().is_none_or(|p| p.block != proof.expected_parent)
        || builder.state.fast_cycle_offer(id).map_err(|_| INVALID)?.is_some()
        || builder.state.fast_cycle_queue(offer.lease, offer.cycle_sequence).map_err(|_| INVALID)?.is_some()
        || !lease.review_window_possible(offer, point.daa_score).map_err(|_| INVALID)?
        || (lease.lease.independent() && (!global.is_empty() || offer.version != 2
            || !builder.state.fast_job_window(&lease,offer.cycle_sequence,ConsensusTimeMs(row.accepted_clock_ms),
                point.blue_score,point.daa_score).map_err(|_| INVALID)?
            || builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE,key(ASSIGNED,offer.job.id())))))
        || global.len() as u64 >= lease.profile.max_jobs_per_cycle
        || global.contains(&id)
        || global
            .iter()
            .any(|id| builder.state.fast_cycle_offer(*id).ok().flatten().is_none_or(|r| r.offer.job.id() == offer.job.id()))
        || builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, fee_key(offer.original_fee.input)))
    {
        return Err(INVALID);
    }
    if builder.params.first_exec_at(point.daa_score).is_some() {
        // Other model operations can precede this signed Job in the same
        // transition. Keep the signed decision, bond and price inseparable.
        let quote = &offer.job.quote;
        let cut = builder.extras.current_protocol_cut;
        let decision = builder.state.effective_admission_receipt_at_cut(quote.model, point.daa_score, cut);
        if decision.map(|(block, _)| block) != proof.admission_block
            || quote.budget_ask_at_state(builder.params, proof.registration_from, &builder.state, point.daa_score, cut)
                .map_err(|_| INVALID)? != (proof.capital, proof.ask)
            || !crate::palw_bond_budget_v1::first_exec::current_pool(
                builder.state.bond_budget().ok_or(INVALID)?, builder.params.bond_budget().ok_or(INVALID)?, point.daa_score,
            )
        {
            return Err(INVALID);
        }
    }
    check_initial_stock(&builder.state,proof).map_err(|_|INVALID)?;
    match (&offer.review, &proof.review_snapshot) {
        (None, None) => (),
        (Some(terms), Some(snapshot))
            if terms.candidate_snapshot == snapshot.id() && terms.snapshot_parent == snapshot.parent.block
                && snapshot.lease == offer.lease && snapshot.job_scope == offer.job.id() =>
        {
            super::minimal_review::retain_candidate_snapshot(builder, point, snapshot, proof.expected_parent)?;
        }
        _ => return Err(INVALID),
    }
    let policy = builder.params.bond_budget().ok_or(INVALID)?.policy.clone();
    let reservation = RewardReservation::new(row, id, proof.capital, proof.ask).ok_or(INVALID)?;
    let reserved = builder
        .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, writes| reservation.reserve(budget, &policy, writes))?
        .ok_or(INVALID)?
        .map_err(|why| PalwStateV2Error::BondBudgetRefused(why.to_string()))?;
    if reserved.reward_sompi != row.reserved_reward_sompi {
        return Err(INVALID);
    }
    if let Some(contract) = accepted_offer_contract(&builder.state, row).map_err(|_| INVALID)? {
        write(builder, offer.lease, key(PUBLIC_CONTRACT, id), Some(&contract))?;
    }
    if lease.lease.independent() { write(builder,offer.lease,key(ASSIGNED,offer.job.id()),Some(&id))?; }
    if let Some(booking)=proof.controls {
        if booking.owner!=id || builder.reserved_control.replace(booking).is_some(){return Err(INVALID);}
    }
    write(builder, offer.lease, key(OFFER, id), Some(row))?;
    match (&offer.review, &proof.review_fee) {
        (None, None) => (),
        (Some(_), Some(fee)) => super::minimal_review_fee::bind_reserve(builder, point, fee)?,
        _ => return Err(INVALID),
    }
    super::court6h::reserve_job_capacity(builder, point, offer, proof.shared_job_capacity)?;
    write(builder, offer.lease, collection::collect_key(offer.lease, offer.cycle_sequence, id), Some(&id))?;
    write(builder, offer.lease, collection::global_offer_key(offer.profile, offer.cycle_sequence, id), Some(&id))?;
    write(builder, offer.lease, key(FUNDING, row.reward_reservation), Some(&id))?;
    write(builder, offer.lease, fee_key(offer.original_fee.input), Some(&id))?;
    write(builder, offer.lease, key(ACTIVE, id), Some(&offer.lease))?;
    if first_in_cycle {
        super::fast_cycle::pending_cycle(builder, offer.lease, offer.cycle_sequence, true)?;
    }
    if offer.review.is_some() {
        super::fast_cycle::reserve_review_court_stock(builder,offer.lease,id)?;
    }
    Ok(())
}

/// Called by the authenticated NEW v2 close. Legacy close reservations retain
/// their own path. The caller has already checked the completed registration
/// against this exact queue and independently qualified pair.
pub(super) fn bind_exec(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    offer_id: Hash64,
    slot: &Moe2ExecSlot,
    private_from: u64,
) -> Result<(), PalwStateV2Error> {
    let mut row = builder.state.fast_cycle_offer(offer_id).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let offer = &row.offer;
    let queue = builder.state.fast_cycle_queue(offer.lease, offer.cycle_sequence).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let expected_slot = u64::try_from(queue.inner_offer_ids.binary_search(&offer_id).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
    if !matches!(row.phase, JobPhaseV1::Queued)
        || slot.quote != offer.job.quote
        || slot.close != point.block
        || slot.close_daa != point.daa_score
        || slot.slot != expected_slot
    {
        return Err(INVALID);
    }
    let (_, ask) = slot
        .quote
        .budget_ask_at_state(builder.params, private_from, &builder.state, point.daa_score, builder.extras.current_protocol_cut)
        .map_err(|why| PalwStateV2Error::BondBudgetRefused(format!("{why:?}")))?;
    builder
        .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, writes| {
            budget.adopt_fast_job_offer_v1(row.reward_reservation, offer_id, offer.source_anchor, slot, ask, writes)
        })?
        .ok_or(INVALID)?
        .map_err(|why| PalwStateV2Error::BondBudgetRefused(why.to_string()))?;
    row.phase = JobPhaseV1::ExecBound { close: slot.close, slot: slot.slot, reservation: slot.reservation_key() };
    write(builder, row.offer.lease, key(OFFER, offer_id), Some(&row))
}

/// Missing EXEC and missing Original are terminal failures for this specific
/// job, never successful cycles. Unspent owner money becomes available only
/// after the signed use window; historical reward holds keep their old clocks.
pub(super) fn sweep(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    clock: ConsensusTimeMs,
) -> Result<(), PalwStateV2Error> {
    let ids = builder.state.fast_job_active_ids().map_err(|_| INVALID)?;
    let mut failed_cycles = BTreeSet::new();
    for id in ids {
        let mut row = builder.state.fast_cycle_offer(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let lease = builder.state.fast_cycle_lease(row.offer.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let start = lease.profile.cycle_start(row.offer.cycle_sequence).map_err(|_| INVALID)?;
        let mut changed = false;
        if matches!(row.phase, JobPhaseV1::Queued) && clock.0 > start.checked_add(EXEC_RELEASE_END_MS).ok_or(INVALID)? {
            builder
                .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, writes| {
                    budget.expire_unawarded_exec_reward(&row.reward_reservation, writes)
                })?
                .ok_or(INVALID)?
                .map_err(|why| PalwStateV2Error::BondBudgetRefused(why.to_string()))?;
            row.phase = JobPhaseV1::Unexecuted { block: point.block, clock_ms: clock.0 };
            changed = true;
            failed_cycles.insert((row.offer.lease, row.offer.cycle_sequence));
        }
        if row.original_fee_paid.is_none()
            && !row.original_fee_released
            && clock.0 > start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or(INVALID)?
        {
            // Expiry only releases this Job's own still-held input. Match
            // the same live owner required by the actual Original debit.
            let input = fee_key(row.offer.original_fee.input);
            let owner = builder.state.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, input.clone()))).ok_or(INVALID)?;
            if borsh::from_slice::<Hash64>(owner).map_err(|_| INVALID)? != id { return Err(INVALID); }
            write::<Hash64>(builder, row.offer.lease, input, None)?;
            funding::expire_pending(builder, &row)?;
            row.original_fee_released = true;
            changed = true;
        }
        if changed {
            write(builder, row.offer.lease, key(OFFER, id), Some(&row))?;
            if row.offer.review.is_some() && (row.original_fee_released || matches!(row.phase,JobPhaseV1::Unexecuted{..})) {
                super::fast_cycle::release_review_court_stock(builder,row.offer.lease,id)?;
            }
            super::court6h::release_job_capacity(builder, point, &row.offer)?;
            if !matches!(row.phase, JobPhaseV1::Queued) && (row.original_fee_paid.is_some() || row.original_fee_released) {
                write::<Hash64>(builder, row.offer.lease, key(ACTIVE, id), None)?;
            }
        }
    }
    for (lease, sequence) in failed_cycles {
        if builder
            .state
            .fast_cycle_collected_offers(lease, sequence)
            .map_err(|_| INVALID)?
            .iter()
            .all(|r| matches!(r.phase, JobPhaseV1::Unexecuted { .. }))
        {
            super::fast_cycle::pending_cycle(builder, lease, sequence, false)?;
        }
    }
    Ok(())
}

pub(crate) fn scan_row<R: io::Read>(k: &[u8], reader: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if let Some(shape) = execution::scan_row(k, reader)? { return Ok(shape); }
    if let Some(shape) = funding::scan_row(k, reader)? {
        return Ok(shape);
    }
    if [ACTIVE, PUBLIC_CONTRACT, ASSIGNED].iter().any(|&tag| k.strip_prefix(tag).is_some_and(|v| v.len() == 64)) {
        return Hash64::scan_native_wire_v1(reader);
    }
    if k.strip_prefix(OFFER).is_some_and(|v| v.len() == 64) {
        return AcceptedJobOfferV1::scan_native_wire_v1(reader);
    }
    if k.strip_prefix(QUEUE).is_some_and(|v| v.len() == 72) {
        return FrozenCycleQueueV1::scan_native_wire_v1(reader);
    }
    if k.strip_prefix(GLOBAL).is_some_and(|v| v.len() == 136)
        || k.strip_prefix(COLLECT).is_some_and(|v| v.len() == 136)
        || k.strip_prefix(FEE_LOCK).is_some_and(|v| v.len() == 68)
        || k.strip_prefix(FUNDING).is_some_and(|v| v.len() == 64)
    {
        return Hash64::scan_native_wire_v1(reader);
    }
    Err(invalid("unknown FastJob native row"))
}
crate::palw_native_resource_v1::native_struct!(FrozenCycleQueueV1;version,lease,profile,source_anchor,accepted_block,registration_set,funding_reservation,resource_envelope,cycle_sequence,accepted_daa,accepted_blue,accepted_clock_ms,inner_offer_ids);
crate::palw_native_resource_v1::wire::wire_struct!(FrozenCycleQueueV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u64,u64,u64,u64,Vec<Hash64>);
crate::palw_native_resource_v1::native_enum!(JobPhaseV1;Queued,ExecBound{close,slot,reservation},Unexecuted{block,clock_ms});
impl NativeWireScanV1 for JobPhaseV1 {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        match r.byte()? {
            0 => Ok(NativeWireShapeV1::default()),
            1 => <(Hash64, u64, Hash64)>::scan_native_wire_v1(r),
            2 => <(Hash64, u64)>::scan_native_wire_v1(r),
            _ => Err(invalid("invalid FastJob phase")),
        }
    }
}
crate::palw_native_resource_v1::native_struct!(AcceptedJobOfferV1;offer,accepted,accepted_clock_ms,reward_reservation,reserved_reward_sompi,fee_source_amount,fee_payer,phase,original_fee_paid,original_fee_released);
crate::palw_native_resource_v1::wire::wire_struct!(AcceptedJobOfferV1;JobOfferV1,PalwBlockContextV2,u64,Hash64,u64,u64,Hash64,JobPhaseV1,Option<Hash64>,bool);
crate::palw_native_resource_v1::native_struct!(VerifiedJobAdmission;controls,shared_job_capacity,expected_parent,registration_from,admission_block,receipt,capital,ask,review_snapshot,review_fee);

crate::palw_native_resource_v1::native_struct!(PalwBudgetAskV1;block_units,reward_sompi,final_weight,liability_sompi);

mod collection;
mod intake;
mod authority;
pub(in crate::palw_state_v2) use collection::freeze_due;
mod validation;
pub use validation::retained_bytes;
pub(super) use validation::{check_delta, finish_delta, validate_state};

pub mod funding;
pub(crate) mod control_slots;
pub mod execution;

#[cfg(test)]
mod reward_tests {
    use super::*;
    use crate::palw_bond_budget_v1::{
        PalwHoldViewV1, first_exec, palw_bond_hold_shadow_bond_v1, palw_bond_hold_shadow_claim_v1,
        palw_model_bond_allocation_estimate_v1,
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    pub(super) fn fixture() -> (PalwBondBudgetMirrorV1, PalwBondBudgetStateV1, RewardReservation) {
        let policy = crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1();
        let allocation = palw_model_bond_allocation_estimate_v1();
        let mut budget = PalwBondBudgetStateV1::new(0, &policy);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(100), 1));
        budget.assign(&allocation, bond, &[(h(1), 7000)], 1, 14000, 0, |_| true, &mut vec![]).unwrap();
        budget.roll_epoch_v3(&allocation, 2, 1440, |_| (14000, true), &Default::default(), |_, a| a, &mut vec![]);
        let mirror = PalwBondBudgetMirrorV1 { from_daa: 0, policy, allocation: Some((0, allocation)) };
        let request = RewardReservation {
            dedicated: true,
            capital: crate::constants::MAX_SOMPI,
            claim: h(21),
            bond,
            model: h(1),
            daa: 1441,
            ask: PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() },
            origin: PalwBudgetOriginV1::FastJobOffer { expires_at: 2500, offer: h(42), source_anchor: h(13) },
        };
        (mirror, budget, request)
    }

    fn hold(result: io::Result<()>) -> ClaimCapacityHold {
        let err = result.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        *err.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>().unwrap()
    }

    #[test]
    fn elected_key_hold_is_retryable_only_before_signing() {
        let reason = ClaimCapacityHold::ElectedKeys { assignment: h(21), edge: 5, pending: 8 };
        let signed = io::Error::new(io::ErrorKind::InvalidData, reason);
        assert_eq!(signed.kind(), io::ErrorKind::InvalidData);
        assert_eq!(hold(Err(unsigned_hold(signed))), reason);
        assert_eq!(unsigned_hold(io::Error::other("history unavailable")).kind(), io::ErrorKind::Other);
    }

    #[test]
    fn unsigned_fast_job_requires_full_ordinary_grant_and_current_epoch() {
        let (mirror, mut budget, mut request) = fixture();
        budget.accrue(4, &mut vec![]);
        let before = budget.clone();
        assert_eq!(budget.model_available(&request.model), 4);
        assert_eq!(
            hold(request.preview(&budget, &mirror)),
            ClaimCapacityHold::Reward { reason: PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward } }
        );
        assert_eq!(budget, before);
        let mut writes = Vec::new();
        assert_eq!(request.reserve(&mut budget, &mirror.policy, &mut writes),
            Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward }));
        assert!(writes.is_empty());
        assert_eq!(budget, before);
        budget.accrue(1, &mut vec![]);
        let funded = budget.clone();
        request.daa = 2160;
        assert_eq!(hold(request.preview(&budget, &mirror)), ClaimCapacityHold::AllocationRoll);
        request.daa = 2159;
        request.preview(&budget, &mirror).unwrap();
        let expired = RewardReservation {
            origin: PalwBudgetOriginV1::FastJobOffer { expires_at: request.daa, offer: h(42), source_anchor: h(13) },
            ..request
        };
        assert_eq!(expired.preview(&budget, &mirror).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(budget, funded);
        request.reserve(&mut budget, &mirror.policy, &mut vec![]).unwrap();
        assert_eq!(budget.claim_row(&request.claim).unwrap().model, Some((request.model, 2)));
        assert_eq!(budget.model_available(&request.model), 0);
        assert_eq!(request.preview(&budget, &mirror).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn unsigned_fast_job_previews_first_exec_once_without_spending_or_lending_it() {
        let (mirror, mut budget, mut request) = fixture();
        first_exec::prefunded_listing_for_test(&mut budget, h(8), 5);
        let before = budget.clone();
        assert!(matches!(hold(request.preview(&budget, &mirror)), ClaimCapacityHold::Reward { .. }));
        request.model = h(8);
        request.preview(&budget, &mirror).unwrap();
        request.preview(&budget, &mirror).unwrap();
        assert_eq!(budget, before);
        request.reserve(&mut budget, &mirror.policy, &mut vec![]).unwrap();
        assert_eq!(budget.claim_row(&request.claim).unwrap().model, Some((request.model, u64::MAX)));
        request.claim = h(22);
        let spent = budget.clone();
        assert!(matches!(hold(request.preview(&budget, &mirror)), ClaimCapacityHold::Reward { .. }));
        assert_eq!(budget, spent);
    }

    #[test]
    fn unsigned_and_cumulative_admission_require_the_same_selected_first_pool() {
        use crate::palw_bond_budget_v1::first_lead::Policy;
        let (mirror, mut budget, request) = fixture();
        let card = Policy {
            activation: 0, epoch_daa: 720, epoch_reward_limit: 100, dedicated_leads: 1,
            dedicated_reward: 5, lead_reward: 5, lifetime_daa: 720, budget_digest: mirror.policy.digest(),
        };
        let terms = first_exec::GenesisExec { activation_daa: request.daa, reward_sompi: 5, slots: 2 };
        let active = Some(first_exec::Schedule::Genesis(terms, card));
        check_parent_allocation(&budget, &mirror, None, request.daa - 1).unwrap();
        assert_eq!(hold(check_parent_allocation(&budget, &mirror, active, request.daa - 1)), ClaimCapacityHold::AllocationRoll);
        let err = check_parent_allocation(&budget, &mirror, active, request.daa).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        first_exec::prefunded_listing_for_test(&mut budget, request.model, 5);
        let before = budget.clone();
        check_parent_allocation(&budget, &mirror, active, request.daa).unwrap();
        resources::check_rewards(&budget, &mirror, &[request]).unwrap();
        assert!(check_parent_allocation(&budget, &mirror, active, 2160).is_err());
        assert_eq!(before, budget);
    }

    #[test]
    fn parallel_fast_jobs_cannot_lend_the_same_first_exec_carving_twice() {
        let (mirror, mut budget, mut first) = fixture();
        first_exec::prefunded_listing_for_test(&mut budget, h(8), 5);
        first.model = h(8);
        let mut second = fixture().2;
        second.model = first.model;
        second.claim = h(22);
        second.origin = PalwBudgetOriginV1::FastJobOffer { expires_at: 2500, offer: h(43), source_anchor: h(13) };
        let before = budget.clone();
        first.preview(&budget, &mirror).unwrap();
        second.preview(&budget, &mirror).unwrap();
        let requests = [first, second];
        assert!(matches!(hold(resources::check_rewards(&budget, &mirror, &requests).map(drop)), ClaimCapacityHold::Reward { .. }));
        assert_eq!(budget, before);
        resources::check_rewards(&budget, &mirror, &requests[1..]).unwrap();
        assert_eq!(budget, before);
    }

    #[test]
    fn unsigned_fast_job_checks_first_exec_liability_and_shadow_conflicts() {
        let (mirror, mut budget, mut request) = fixture();
        request.model = h(8);
        first_exec::prefunded_listing_for_test(&mut budget, request.model, 5);
        let liability = palw_bond_hold_shadow_bond_v1(PalwHoldViewV1::Liability, &request.bond);
        budget.bonds.entry(liability).or_default().open_liability_sompi = u128::from(request.capital);
        assert_eq!(
            hold(request.preview(&budget, &mirror)),
            ClaimCapacityHold::Reward { reason: PalwBudgetRefusalV1::LiabilityExceedsCapital }
        );
        budget.bonds.remove(&liability);
        let mut accepted = budget.clone();
        request.reserve(&mut accepted, &mirror.policy, &mut vec![]).unwrap();
        let shadow = palw_bond_hold_shadow_claim_v1(PalwHoldViewV1::Burst, &request.claim);
        budget.claims.insert(shadow, accepted.claims[&shadow]);
        let before = budget.clone();
        assert_eq!(request.preview(&budget, &mirror).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let mut writes = Vec::new();
        assert_eq!(request.reserve(&mut budget, &mirror.policy, &mut writes), Err(PalwBudgetRefusalV1::Duplicate));
        assert!(writes.is_empty());
        assert_eq!(budget, before);
    }

    #[test]
    fn signed_first_exec_same_daa_second_offer_needs_ordinary_room_and_replays_once() {
        let (mirror, mut budget, mut request) = fixture();
        first_exec::prefunded_listing_for_test(&mut budget, request.model, 5);
        assert!(first_exec::current_pool(&budget, &mirror, request.daa));
        assert!(!first_exec::current_pool(&budget, &mirror, 2160));
        let parent = budget.clone();
        let mut writes = Vec::new();
        request.reserve(&mut budget, &mirror.policy, &mut writes).unwrap();
        let first = request.claim;
        let accepted = budget.clone();
        assert_eq!(budget.claim_row(&first).unwrap().model, Some((request.model, u64::MAX)));
        for undo in [true, false] {
            for index in 0..writes.len() {
                let i = if undo { writes.len() - 1 - index } else { index };
                let PalwBudgetWriteV1::Row { table, key, old, new } = &writes[i] else { panic!("unexpected epoch change") };
                budget.apply_row(*table, key, old, new, undo).unwrap();
            }
            assert_eq!(&budget, if undo { &parent } else { &accepted });
        }
        request.claim = h(22);
        request.origin = PalwBudgetOriginV1::FastJobOffer { expires_at: 2500, offer: h(43), source_anchor: h(14) };
        writes.clear();
        assert!(request.reserve(&mut budget, &mirror.policy, &mut writes).is_err());
        assert!(writes.is_empty());
        assert_eq!(budget, accepted);
        assert_eq!(budget.expire_unawarded_exec_reward(&first, &mut writes), Ok(5));
        assert_eq!(budget.expire_unawarded_exec_reward(&first, &mut writes), Ok(0));
        assert_eq!(budget.model_available(&request.model), 0);
        assert_eq!(first_exec::view(&budget, request.model, false).unwrap()["status"], "used");
        budget.accrue(5, &mut writes);
        request.preview(&budget, &mirror).unwrap();
        request.reserve(&mut budget, &mirror.policy, &mut writes).unwrap();
        assert_eq!(budget.claim_row(&request.claim).unwrap().model, Some((request.model, 2)));
        assert_eq!(budget.model_available(&request.model), 0);
    }

    #[test]
    fn ordinary_paid_job_cannot_mix_or_revive_an_unused_first_price() {
        let (mirror, mut budget, mut request) = fixture();
        first_exec::prefunded_listing_for_test(&mut budget, request.model, 5);
        request.ask.reward_sompi = 6;
        request.ask.liability_sompi = 24;
        budget.accrue(1, &mut vec![]);
        let before = budget.clone();
        assert!(request.reserve(&mut budget, &mirror.policy, &mut vec![]).is_err());
        assert_eq!(budget, before);
        budget.accrue(5, &mut vec![]);
        request.reserve(&mut budget, &mirror.policy, &mut vec![]).unwrap();
        assert_eq!(budget.claim_row(&request.claim).unwrap().model, Some((request.model, 2)));
        assert_eq!(first_exec::view(&budget, request.model, false).unwrap()["status"], "used");
        assert_eq!(budget.model_available(&request.model), 0);
        request.claim = h(23);
        request.ask.reward_sompi = 5;
        request.ask.liability_sompi = 20;
        assert!(matches!(hold(request.preview(&budget, &mirror)), ClaimCapacityHold::Reward { .. }));
    }
}

#[cfg(test)]
mod payer_tests {
    use super::*;
    #[test]
    fn original_fee_uses_the_native_address_domain_not_the_raw_key_identifier() {
        let public_key = [17u8; 2592];
        let payer = fee_payer(&public_key);
        assert_ne!(payer, crate::mldsa87_primitives::mldsa87_key_id(&public_key));
        let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.as_bytes());
        assert_eq!(p2pkh_mldsa87_payload(&script), Some(payer));
    }
}
