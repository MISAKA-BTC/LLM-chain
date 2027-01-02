//! Read-only worker projection. Only the signed terms and the selected
//! ledger determine demand. No local record is a VerifiedJobAdmission.
//! The accepting fold reopens its own ordered prefix in bind().
use super::*;
mod prepared;
use crate::{
    palw_state_v2::{fast_cycle, minimal_review_fee},
    palw_tb1::{stage_capacity, winner_capacity::ServiceVector},
};
pub use prepared::PreparedJobRoomV1;
use std::collections::{BTreeMap, HashSet};

/// Candidate-specific observations, valid only for the caller's checked
/// parent, import epoch, publication generation and exact pending set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobResourcesV1 {
    /// Exact absolute slots for the holder's checked selected parent.
    pub control_slots: Vec<u64>,
    pub parent: Hash64,
    pub state_root: Hash64,
    pub candidate_blue: u64,
    pub candidate_daa: u64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub sequence: u64,
    pub model: Hash64,
    pub bond: PalwBondKeyV2,
    pub reward_sompi: u64,
    pub liability_sompi: u128,
    /// Distinct unaccepted owners including the candidate, in booking order.
    pub proposed: Vec<Hash64>,
    /// Candidate's own increment. These are separate axes, not additive.
    pub court_service: ServiceVector,
    pub winner_material_bytes: u64,
    pub initial_lease_bytes: u64,
    pub initial_review_bytes: u64,
    /// TB1 is already charged against its own partition. Never subtract
    /// this again from the winner slice or the signed cycle allocation.
    pub selected_tb1: stage_capacity::Resources,
    /// Signed offer and single ordinary funding witness. Contextual
    /// storage Mass still belongs to the specific worker UTXO quote.
    pub carrier: stage_capacity::Resources,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JobResourceHoldV1 {
    #[error("signed Job carrier exceeds the selected service slice for {lease}: need={need:?}, available={available:?}")]
    Carrier { lease: Hash64, need: [u64; 6], available: [u64; 6] },
    #[error("the active TB1 calendar or SCHEDULE partition cannot retain the selected obligations")]
    Schedule,
    #[error("wait for a new selected Job window for {offer}")]
    Window { offer: Hash64 },
    #[error("selected ledger already owns Job {offer}")]
    Selected { offer: Hash64 },
    #[error("pending Job already owns an input or independent slot for {offer}")]
    Conflict { offer: Hash64 },
    #[error("insufficient live service collateral for lease {lease}")]
    ServiceCollateral { lease: Hash64 },
    #[error("insufficient selected collateral or fee source for offer {offer}")]
    Funding { offer: Hash64 },
}
impl JobResourceHoldV1 {
    fn wait(self) -> io::Error {
        io::Error::new(io::ErrorKind::WouldBlock, self)
    }
}

// Native offers are the sole lifecycle transaction of their accepting
// block. Check one packet against its own per-block slice. Distinct future
// blocks never add their transient Mass to this one. Retention is cumulative.
fn carrier_demand(params: &Params, body: &JobOfferV1) -> io::Result<stage_capacity::Resources> {
    use crate::{mldsa87_primitives::MLDSA87_SIGNATURE_LEN, palw_native_carriage_v22::NativeCarrierEnvelopeV22};
    let payload =
        body.message()?.len().checked_add(3 * MLDSA87_SIGNATURE_LEN).ok_or_else(|| invalid("Job carrier length overflow"))? as u64;
    let envelope =
        NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..crate::palw_tb1::winner_capacity::funded_control_envelope() };
    let masses =
        NativeCarriageMassParamsV22::from_consensus_params(params).non_contextual_envelope(&envelope).map_err(io::Error::other)?;
    // Three offer consents plus the funding input. The lease codec
    // accounts for I/O and transport in payload bytes.
    Ok(stage_capacity::Resources([masses.compute_mass, masses.transient_mass, 3 + envelope.max_sig_ops, payload, payload, 0]))
}

// A signed Job in an old V3 duty cannot open a fresh slot after handover.
// Already accepted Jobs are removed from this projection first. V4 uses
// fast_job_window, including its native certificate and selected handover.
fn current_intake(state: &PalwChainStateV2, duty: &fast_cycle::FastCycleLeaseReceipt) -> io::Result<bool> {
    use crate::{
        palw_fast_final600::{cycle::CycleLeaseV1, permit::owner_key_commitment},
        palw_tb1::vss_public::successor_ready::CommonVssEpoch,
    };
    if duty.lease.version != CycleLeaseV1::RESIDENT {
        return Ok(true);
    }
    let Some(active) = CommonVssEpoch::from_state(state)? else { return Ok(false) };
    Ok(active.assignment == duty.lease.role_assignment
        && active.epoch_number == duty.lease.role_epoch
        && active.authority_id.is_some()
        && active.authority_id == state.tb1_cohort_authority(active.assignment)?
        && active.keys.iter().zip(&duty.lease.operational_keys).all(|(key, expected)| owner_key_commitment(key) == *expected))
}

fn unselected<'a>(
    candidate: &'a JobOfferV1,
    pending: &'a [JobOfferV1],
    mut selected: impl FnMut(Hash64) -> io::Result<Option<AcceptedJobOfferV1>>,
) -> io::Result<Vec<&'a JobOfferV1>> {
    candidate.signature_domains()?;
    let target = candidate.id();
    let mut seen = BTreeMap::new();
    let mut owners = Vec::new();
    for body in pending.iter().chain(std::iter::once(candidate)) {
        body.signature_domains()?;
        let id = body.id();
        if let Some(previous) = seen.insert(id, body) {
            if previous != body {
                return Err(invalid("same Job identifier has different terms"));
            }
            continue;
        }
        if let Some(accepted) = selected(id)? {
            if accepted.offer != *body {
                return Err(invalid("selected Job changes retained contract"));
            }
            if id == target {
                return Err(JobResourceHoldV1::Selected { offer: id }.wait());
            }
        } else if id != target {
            owners.push(body);
        }
    }
    owners.push(candidate);
    Ok(owners)
}

// An unavailable registration or reduced backing can change on a fork.
// Unknown policy, arithmetic and ledger errors must not release a reservation.
fn stale_quote(error: &crate::palw_model_market_v1::moe2::settlement::Moe2SettlementError) -> bool {
    use crate::palw_model_market_v1::moe2::settlement::Moe2SettlementError::*;
    matches!(error, ModelBurnPaused | UnknownRegistration)
}

fn open_window(body: &JobOfferV1, daa: u64) -> bool {
    (body.job.quote.valid_from..=body.job.quote.deadline).contains(&daa) && daa < body.job.deadline_exclusive_daa
}

#[derive(Default)]
struct LeaseStock {
    bytes: u64,
    review: u64,
    jobs: u64,
}
impl LeaseStock {
    fn add(&mut self, bytes: u64, review: u64) -> io::Result<()> {
        let overflow = || invalid("parallel Job stock overflow");
        let next = Self {
            bytes: self.bytes.checked_add(bytes).ok_or_else(overflow)?,
            review: self.review.checked_add(review).ok_or_else(overflow)?,
            jobs: self.jobs.checked_add(1).ok_or_else(overflow)?,
        };
        *self = next;
        Ok(())
    }
}

#[derive(Default)]
struct Round {
    jobs: BTreeSet<Hash64>,
    independent: bool,
}

impl Round {
    fn insert(&mut self, job: Hash64, independent: bool, occupied: usize, limit: u64) -> bool {
        let Some(used) = occupied.checked_add(self.jobs.len()) else { return false };
        if self.independent || (independent && used != 0) || used as u64 >= limit || !self.jobs.insert(job) {
            return false;
        }
        self.independent = independent;
        true
    }
}

#[derive(Default)]
struct Batch {
    rounds: BTreeMap<u64, Round>,
    control: BTreeSet<u64>,
    independent: BTreeSet<Hash64>,
    inputs: HashSet<TransactionOutpoint>,
    cycles: BTreeSet<(Hash64, u64)>,
    snapshots: BTreeSet<Hash64>,
    stock: BTreeMap<Hash64, LeaseStock>,
    rewards: Vec<RewardReservation>,
    proposed: Vec<Hash64>,
}

impl Batch {
    fn reserve_control(&mut self, offer:Hash64, slots:&[u64])->io::Result<()> {
        if slots.windows(2).any(|p|p[0]>=p[1]) || slots.iter().any(|s|self.control.contains(s)) {
            return Err(JobResourceHoldV1::Conflict {offer}.wait());
        }
        self.control.extend(slots.iter().copied());
        Ok(())
    }

    fn reserve_slot(
        &mut self,
        state: &PalwChainStateV2,
        duty: &fast_cycle::FastCycleLeaseReceipt,
        body: &JobOfferV1,
    ) -> io::Result<()> {
        let sequence = body.cycle_sequence;
        let job = body.job.id();
        let occupied = collection::global_ids(state, &duty.profile, sequence)?.len();
        let independent = duty.lease.independent();
        if !self.rounds.entry(sequence).or_default().insert(job, independent, occupied, duty.profile.max_jobs_per_cycle)
            || independent && !self.independent.insert(job)
            || !self.inputs.insert(body.original_fee.input)
            || body.review.is_some_and(|r| !self.inputs.insert(r.fee_input))
        {
            return Err(JobResourceHoldV1::Conflict { offer: body.id() }.wait());
        }
        Ok(())
    }
}

fn charge_quote(preview: &mut PalwBondBudgetStateV1, mirror: &PalwBondBudgetMirrorV1, request: &RewardReservation) -> io::Result<()> {
    request.preview(preview, mirror)?;
    let grant = request.reserve(preview, &mirror.policy, &mut Vec::new()).map_err(|e| io::Error::other(e.to_string()))?;
    if grant.reward_sompi != request.ask.reward_sompi {
        return Err(invalid("Job reward differs from its checked projection"));
    }
    Ok(())
}

pub(super) fn check_rewards(
    budget: &PalwBondBudgetStateV1,
    mirror: &PalwBondBudgetMirrorV1,
    requests: &[RewardReservation],
) -> io::Result<PalwBondBudgetStateV1> {
    // Preserve the debited projection for the unsigned capacity estimate.
    // The last real request is the candidate, after every pending owner.
    let mut preview = budget.fast_job_projection(requests.iter().map(|r| (r.bond, r.model, r.claim)));
    for request in requests {
        charge_quote(&mut preview, mirror, request)?;
    }
    Ok(preview)
}

fn supported_seat_mask(
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    duty: &fast_cycle::FastCycleLeaseReceipt,
    clock: ConsensusTimeMs,
) -> io::Result<u8> {
    // Fast-cycle SHORT requires three authenticated votes from four seats.
    // Service lots were funded at lease acceptance, never again per Job.
    let mut backed = 0u8;
    for (index, (_, bond)) in duty.seats.iter().enumerate() {
        let coin = native.get_checked_virtual_utxo_entry_v1(bond.0)?;
        if coin.is_some()
            && native.get_checked_selected_utxo_entry_v1(bond.0)? == coin
            && state.fast_cycle_service_backed(duty.id(), index, clock, |p| {
                coin.as_ref().filter(|_| *p == bond.0).map(|coin| coin.amount)
            })?
        {
            backed |= 1 << index;
        }
    }
    Ok(backed)
}

fn check_worker_stock(state: &PalwChainStateV2, lease: Hash64, stock: &LeaseStock, independent: bool) -> io::Result<()> {
    let review = if independent { prepared::review_baseline(state, lease, stock)?.review } else { stock.review };
    fast_cycle::check_review_batch_stock(state, lease, stock.bytes, review, stock.jobs)
}

fn check_batch_stock(state: &PalwChainStateV2, batch: &Batch) -> io::Result<()> {
    let mut proposed = None;
    for (&lease, stock) in &batch.stock {
        let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("proposed Job lost its lease"))?;
        if duty.profile.review.is_some() {
            // The review writer protects independent VSS and listing
            // publications even before the first proposed Job. Keep the
            // raw batch unchanged for the separate follow-on projection.
            check_worker_stock(state, lease, stock, duty.lease.independent()).map_err(unsigned_hold)?;
            if proposed.is_none() || duty.lease.independent() {
                proposed = Some(duty);
            }
        } else {
            let available = fast_cycle::available_retained_stock(state, lease)?;
            if stock.bytes > available {
                return Err(ClaimCapacityHold::Lease { lease, retained: stock.bytes - available, review: 0 }.into_error());
            }
        }
    }
    if let Some(duty) = proposed {
        // Every admitted proposal has the current profile. Selected owners
        // keep their own limits, including the stricter older review ceiling.
        let additional = u32::try_from(batch.proposed.len()).map_err(io::Error::other)?;
        minimal_review_fee::check_review_batch(state, Some(&duty), additional).map_err(unsigned_hold)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Evaluate earlier pending owners first, then exactly one candidate.
    /// The caller keeps its reservation fence, validates the candidate clocks
    /// and rechecks the import epoch/generation around this entire read.
    /// Off-branch and expired proposals are omitted for this read only.
    /// No clock authorizes deleting a payment or dropping a selected duty.
    pub fn check_fast_job_resources_v1(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        candidate_blue: u64,
        candidate_daa: u64,
        candidate: &JobOfferV1,
        pending: &[JobOfferV1],
    ) -> io::Result<JobResourcesV1> {
        self.check_fast_job_resources_with_room_v1(params, native, candidate_blue, candidate_daa, candidate, pending, None)
    }

    /// Optionally inspect subsequent prepared rounds on the identical read
    /// and reservation prefix. Only the outer result governs this admission.
    pub fn check_fast_job_resources_with_room_v1(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        candidate_blue: u64,
        candidate_daa: u64,
        candidate: &JobOfferV1,
        pending: &[JobOfferV1],
        room: Option<&mut io::Result<PreparedJobRoomV1>>,
    ) -> io::Result<JobResourcesV1> {
        let parent = self.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if candidate_blue <= parent.blue_score || candidate_daa < parent.daa_score || native.get_sink() != parent.block {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        candidate.signature_domains()?;
        let target = candidate.id();
        let profile = params.palw_fast_final600_at(candidate_daa).ok_or_else(|| JobResourceHoldV1::Window { offer: target }.wait())?;
        let clock = inclusion_clock(params, native, self, &profile)?;
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err(invalid("missing FastJob consensus bundle"));
        };
        let (budget, mirror) = selected_job_budget(params, self, candidate_daa)?;
        let (lock_parent, _, locks) = native.palw_locked_bond_outpoints_with_point_v1().map_err(io::Error::other)?;
        if lock_parent != parent.block {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let locked: HashSet<_> = locks.into_iter().collect();
        if !self.fast_job_schedule_room(params, native, candidate_daa)? {
            return Err(JobResourceHoldV1::Schedule.wait());
        }
        let point = PalwBlockContextV2 { block: Hash64::default(), daa_score: candidate_daa, blue_score: candidate_blue, subsidy: 0 };
        // Before the shared cut, prospective_book still needs a free phase.
        // Surface a typed shortage before asking it to size the native rows.
        if !crate::palw_tb1::common_role::handover::generation::shared_job_capacity_at(params, candidate_daa)
            && let Some(hold) = self.fast_job_batch_capacity_hold(params, candidate_daa, 1)?
        {
            return Err(hold.into_error());
        }
        let sequence = profile.cycle_at(clock).ok_or_else(|| JobResourceHoldV1::Window { offer: target }.wait())?;
        let through = sequence.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| invalid("Job lookahead overflow"))?;
        let mut batch = Batch::default();
        let mut candidate_stock = None;
        let mut control_slots = Vec::new();
        for body in unselected(candidate, pending, |id| self.fast_cycle_offer(id))? {
            let id = body.id();
            let current = id == target;
            let window = JobResourceHoldV1::Window { offer: id };
            if body.profile != profile.id()
                || body.network != profile.network
                || !(sequence..=through).contains(&body.cycle_sequence)
                || !(body.job.quote.valid_from..=body.job.quote.deadline).contains(&candidate_daa)
                || (current && !open_window(body, candidate_daa))
            {
                if current {
                    return Err(window.wait());
                }
                continue;
            }
            body.validate(&profile)?;
            let Some(duty) = self.fast_cycle_lease(body.lease)? else {
                if current {
                    return Err(window.wait());
                }
                continue;
            };
            if duty.closed()
                || duty.profile != profile
                || !params.admits_new_cycle_version(duty.lease.version, candidate_daa)
                || !duty.review_window_possible(body, candidate_daa)?
                || (current && !current_intake(self, &duty)?)
                || (duty.lease.independent()
                    && self.fast_vss_ready(body.lease, body.cycle_sequence)?.is_none_or(|ready| {
                        !(body.job.earliest_open_daa..=body.job.latest_open_daa).contains(&ready.accepted.daa_score)
                    }))
                || self.fast_cycle_queue(body.lease, body.cycle_sequence)?.is_some()
                || !self.fast_job_window(&duty, body.cycle_sequence, clock, candidate_blue, candidate_daa)?
                || !fast_cycle::selected_ancestor(native, duty.lease.version, body.source_anchor, parent.block)?
            {
                if current {
                    return Err(window.wait());
                }
                continue;
            }
            let occupied = collection::global_ids(self, &profile, body.cycle_sequence)?;
            let mut duplicate = false;
            for earlier in &occupied {
                let selected = self.fast_cycle_offer(*earlier)?.ok_or_else(|| invalid("global Job slot has no accepted owner"))?;
                duplicate |= selected.offer.job.id() == body.job.id();
            }
            if duplicate
                || occupied.len() as u64 >= profile.max_jobs_per_cycle
                || duty.lease.independent()
                    && (!occupied.is_empty()
                        || self
                            .kernel_route
                            .as_ref()
                            .ok_or_else(|| invalid("Job intake lost native rows"))?
                            .aux
                            .contains_key(&(TABLE, key(ASSIGNED, body.job.id()))))
            {
                if current {
                    return Err(JobResourceHoldV1::Conflict { offer: id }.wait());
                }
                continue;
            }
            if current && let Some(booking) = super::control_slots::quote(params,native,self,body,candidate_daa)? {
                control_slots = booking.slots()?;
            }
            let carrier = carrier_demand(params, body)?;
            // Do not retire earlier signed owners because a local worker
            // would now decline to originate the same operation. Only a
            // fresh candidate needs the extra transport and live seat gates.
            if current && duty.lease.resources.subtract(carrier).is_none() {
                return Err(
                    JobResourceHoldV1::Carrier { lease: body.lease, need: carrier.0, available: duty.lease.resources.0 }.wait()
                );
            }
            let backed = if current { supported_seat_mask(self, native, &duty, clock)? } else { 0 };
            let required = if params.palw_tb1_carriage.is_some_and(|r| r.reserved_control()) { 4 } else { 3 };
            if current && backed.count_ones() < required {
                return Err(JobResourceHoldV1::ServiceCollateral { lease: body.lease }.wait());
            }
            // Job offers do not transfer the live funding bond. A known
            // removal or reassignment invalidates just this proposal.
            if locked.contains(&body.original_fee.input)
                || body
                    .review
                    .is_some_and(|r| locked.contains(&r.fee_input) || (duty.lease.resident() && self.bond(&r.miner_bond).is_none()))
                || self
                    .bond(&body.job.quote.funding_bond)
                    .is_none_or(|bond| !crate::palw_state_v2::palw_bond_may_take_work_v2(bond, bundle.state.min_collateral_sompi()))
            {
                if current {
                    return Err(JobResourceHoldV1::Funding { offer: id }.wait());
                }
                continue;
            }
            if !current && let Err(error) = body.job.quote.budget_ask_at(params, self, candidate_daa) {
                if stale_quote(&error) {
                    continue;
                }
                return Err(io::Error::other(format!("pending FastJob quote: {error:?}")));
            }
            if !current && let Some(economic) = body.job.economics {
                if candidate.job.economics.is_some_and(|c| c.target_snapshot != economic.target_snapshot)
                    || self
                        .verified_model_work(params, body.job.class_id, body.job.accepted_model, candidate_daa)?
                        .is_none_or(|work| work.model().id() != economic.model_work_profile)
                {
                    continue;
                }
            }
            let mut missing = false;
            let mut read_error = None;
            let projected = project_offer(
                params,
                native,
                self,
                point,
                body.clone(),
                |_| false,
                |input| {
                    let read = || -> io::Result<Option<UtxoEntry>> {
                        let coin = native.get_checked_virtual_utxo_entry_v1(*input)?;
                        if duty.lease.resident() && native.get_checked_selected_utxo_entry_v1(*input)? != coin {
                            return Ok(None);
                        }
                        let maturity = if *input == body.original_fee.input {
                            Some(duty.original_fee_maturity(params))
                        } else if body.review.is_some_and(|review| review.fee_input == *input) {
                            Some(params.coinbase_spend_maturity())
                        } else {
                            None
                        };
                        if let (Some(entry), Some(wait)) = (coin.as_ref(), maturity) {
                            if entry.is_coinbase && entry.block_daa_score.checked_add(wait).is_none_or(|m| m > candidate_daa) {
                                return Ok(None);
                            }
                        }
                        Ok(coin)
                    };
                    let result = read().unwrap_or_else(|e| {
                        read_error = Some(e);
                        None
                    });
                    missing |= result.is_none();
                    result
                },
                |input| locked.contains(input),
            );
            if let Some(e) = read_error {
                return Err(e);
            }
            if missing {
                if current {
                    return Err(JobResourceHoldV1::Funding { offer: id }.wait());
                }
                continue;
            }
            let (row, capital, ask, snapshot, fee) = projected.map_err(unsigned_hold)?;
            if duty.lease.independent() {
                minimal_review_fee::ownership::check_free(self, body)?;
            }
            let reward = RewardReservation::new(&row, id, capital, ask).ok_or_else(|| invalid("FastJob deadline overflow"))?;
            if !current {
                // A branch can lose a single bond's remaining allocation,
                // or a single lease's stock. Only a typed native shortage
                // excludes that proposal. Corrupt data never frees room.
                if let Err(e) = reward.preview(budget, mirror) {
                    if matches!(
                        e.get_ref().and_then(|e| e.downcast_ref::<ClaimCapacityHold>()),
                        Some(ClaimCapacityHold::Reward { .. })
                    ) {
                        continue;
                    }
                    return Err(e);
                }
                if let Err(e) = check_initial_stock_parts(self, &row, snapshot.as_ref(), fee.as_ref()) {
                    if matches!(e.get_ref().and_then(|e| e.downcast_ref::<ClaimCapacityHold>()), Some(ClaimCapacityHold::Lease { .. }))
                    {
                        continue;
                    }
                    return Err(unsigned_hold(e));
                }
            }
            // Retained local owners that are still admissible after a
            // branch change consume their selected turns before the new Job.
            // Never carry an old parent's extra control mask into this view.
            if current && params.is_paid_split_genesis() {
                batch.reserve_control(id, &control_slots)?;
            } else if !current && params.is_paid_split_genesis()
                && let Some(booking) = super::control_slots::quote(params,native,self,body,candidate_daa)? {
                batch.reserve_control(id, &booking.slots()?)?;
            }
            batch.reserve_slot(self, &duty, body)?;
            batch.proposed.push(id);
            if batch.proposed.len() > usize::from(profile.court.max_active_claims) {
                return Err(
                    ClaimCapacityHold::Count { used: batch.proposed.len() - 1, limit: profile.court.max_active_claims }.into_error()
                );
            }
            let first_cycle = batch.cycles.insert((body.lease, body.cycle_sequence));
            let first_snapshot = snapshot.as_ref().is_none_or(|s| batch.snapshots.insert(s.id()));
            let (bytes, review) = initial_stock_parts(self, &row, snapshot.as_ref(), fee.as_ref(), first_cycle, first_snapshot)?;
            batch.stock.entry(body.lease).or_default().add(bytes, review)?;
            if current {
                candidate_stock = Some((bytes, review, reward.ask, carrier, backed, snapshot));
            }
            batch.rewards.push(reward);
        }
        if let Some(hold) = self.fast_job_batch_capacity_hold(params, candidate_daa, batch.proposed.len())? {
            return Err(hold.into_error());
        }
        check_batch_stock(self, &batch)?;
        let mut projected_budget = check_rewards(budget, mirror, &batch.rewards)?;
        let bounds = stage_capacity::SelectedPositionBounds {
            blue_min: candidate_blue,
            blue_max: candidate_blue,
            daa_min: candidate_daa,
            daa_max: candidate_daa,
        };
        let selected_tb1 = stage_capacity::selected_position_upper_bounds(self, &[bounds])?
            .pop()
            .ok_or_else(|| invalid("missing TB1 capacity projection"))?;
        if native.get_sink() != parent.block {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (initial_lease_bytes, initial_review_bytes, ask, carrier, backed, snapshot) =
            candidate_stock.ok_or_else(|| invalid("missing candidate projection"))?;
        if let Some(room) = room {
            *room = batch
                .prepared_room(
                    self,
                    params,
                    candidate,
                    clock,
                    point,
                    backed,
                    initial_lease_bytes,
                    initial_review_bytes,
                    snapshot.as_ref(),
                )
                .and_then(|room| prepared::with_rewards(room, budget, &mut projected_budget, mirror, &batch.rewards));
        }
        Ok(JobResourcesV1 {
            control_slots,
            parent: parent.block,
            state_root: self.state_root(),
            candidate_blue,
            candidate_daa,
            offer: target,
            lease: candidate.lease,
            sequence: candidate.cycle_sequence,
            model: candidate.job.class_id,
            bond: candidate.job.quote.funding_bond,
            reward_sompi: ask.reward_sompi,
            liability_sompi: ask.liability_sompi,
            proposed: batch.proposed,
            court_service: profile.court.per_turn,
            winner_material_bytes: profile.court.work_material_cap().map_err(invalid)?,
            initial_lease_bytes,
            initial_review_bytes,
            selected_tb1,
            carrier,
        })
    }
}

#[cfg(test)]
mod tests;
