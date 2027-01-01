//! Unactivated testnet-12 candidate for pre-VSS SCHEDULE plan disclosure. A
//! profile pins one previously accepted block. Only funded records accepted
//! there can open plans, so replay and signer choice cannot replace the plan.
use super::{SchedulePolicy, SchedulePreparation, ScheduleRound, ScheduleTimingPlan};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        publication::PublicationLimits,
        qualification::Tb1Roster,
        signatures,
        stage_capacity::{self, Resources},
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

const TAG: &[u8; 8] = b"TB1SPL01";
const SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
pub const SEAT_DOMAIN: &[u8] = b"MISAKA/TB1/SCHEDULE/plan-seat/v1";
pub const CHANNEL_DOMAIN: &[u8] = b"MISAKA/TB1/SCHEDULE/plan-channel/v1";

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn digest(label: &[u8], bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(label).chain_update(bytes).finalize().into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ScheduleLimits {
    pub max_span: u64,
    pub max_entries: u32,
    pub max_ready: u32,
    pub max_release_message: u32,
    pub max_matrix_cells: u32,
}

impl ScheduleLimits {
    // The same complete four-dealer cut must fit carriage, the
    // candidate's declared inventory, and first-child qualification.
    pub(crate) const FULL_READY_ROWS: u32 = 4 * 4;

    pub fn publication(self) -> PublicationLimits {
        PublicationLimits {
            records: 4,
            message_bytes: self.max_release_message as usize,
            matrix_cells: self.max_matrix_cells as usize,
        }
    }
}

/// Fixed-width unsigned body. Phase boundaries are inclusive through Ready;
/// release begins at cuts[5] and ends before cuts[6]. The first five resource
/// dimensions are per-block, the last is simultaneously retained stock.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct SchedulePlanBody {
    pub network: Hash64,
    pub carrier_network: [u8; 32],
    pub policy_generation: u64,
    pub suite: Hash64,
    pub generation: u64,
    pub round: u64,
    pub assignment: Hash64,
    pub cohort_authority: Hash64,
    pub roster: Hash64,
    pub reservation_intent: Hash64,
    pub channel_keys: [[u8; 2592]; 4],
    pub cuts: [u64; 7],
    pub evidence_until_exclusive_daa: u64,
    pub phases: [Resources; 9],
    pub limits: ScheduleLimits,
}

impl SchedulePlanBody {
    pub fn signing_statement(&self, seat: u8) -> io::Result<Vec<u8>> {
        if seat >= 4 {
            return Err(invalid("unknown SCHEDULE plan seat"));
        }
        // Delegate this independent channel once per certified cohort. Funding or
        // revising another round does not require a new four-party plan vote.
        borsh::to_vec(&(
            self.network,
            self.carrier_network,
            self.assignment,
            self.cohort_authority,
            self.roster,
            seat,
            &self.channel_keys[usize::from(seat)],
        ))
    }

    fn id(&self) -> io::Result<Hash64> {
        Ok(digest(b"MISAKA/TB1/SCHEDULE/plan/v1", &borsh::to_vec(self)?))
    }

    pub(crate) fn round_opening(&self) -> io::Result<(ScheduleRound, ScheduleTimingPlan)> {
        let id = self.id()?;
        let [exchange_through, complaints_through, reveals_through, ready_after, ready_through, release_from, deadline_exclusive] =
            self.cuts;
        let resources = digest(
            b"MISAKA/TB1/SCHEDULE/resources/v1",
            &borsh::to_vec(&(self.assignment, self.cuts, self.evidence_until_exclusive_daa, self.phases, self.limits))?,
        );
        let timing = ScheduleTimingPlan {
            governing_plan: id,
            resources,
            exchange_through,
            complaints_through,
            reveals_through,
            ready_after,
            ready_through,
            release_from,
            deadline_exclusive,
        };
        let round = ScheduleRound {
            network: self.network,
            suite: self.suite,
            generation: self.generation,
            round: self.round,
            roster: self.roster,
            timing_plan: timing.commitment()?,
        };
        Ok((round, timing))
    }

    /// Checks that survive policy rotation. Older acceptance projections
    /// have no anchor score, so only a recorded score can constrain exchange.
    pub(crate) fn checked_opening(&self, anchor_blue: Option<u64>) -> io::Result<(ScheduleRound, ScheduleTimingPlan)> {
        let (round, timing) = self.round_opening()?;
        let exchange_through = timing.exchange_through;
        let deadline_exclusive = timing.deadline_exclusive;
        if [self.network, self.roster, self.suite, self.assignment, self.cohort_authority, self.reservation_intent].contains(&Hash64::default())
            || anchor_blue.is_some_and(|blue| blue >= exchange_through)
            || self.limits.max_span < deadline_exclusive - exchange_through
            || self.limits.max_entries < self.limits.max_ready
            || self.limits.max_entries < 96
            || self.limits.max_ready < ScheduleLimits::FULL_READY_ROWS
            || self.limits.max_release_message < (4 + 3 * 64 + 8 + 4 * 70)
            || (self.limits.max_matrix_cells as usize)
                < 4 * crate::palw_tb1::reconstruction::matrix_cells(1, 1, 4)
                    .map_err(|_| invalid("invalid four-seat SCHEDULE reconstruction dimensions"))?
            || self.channel_keys.contains(&[0; 2592])
            || self.channel_keys.iter().collect::<BTreeSet<_>>().len() != 4
        {
            return Err(invalid("SCHEDULE plan does not fit the configured clock, roster or limits"));
        }
        Ok((round, timing))
    }

    pub(crate) fn decode_funded(payload: &[u8]) -> io::Result<(Self, &[u8])> {
        let raw = payload.strip_prefix(TAG).ok_or_else(|| invalid("invalid SCHEDULE plan tag"))?;
        let split = raw.len().checked_sub(8 * SIGNATURE_BYTES).ok_or_else(|| invalid("incomplete SCHEDULE plan"))?;
        let (body, votes) = raw.split_at(split);
        Ok((borsh::from_slice(body)?, votes))
    }

    pub fn check_candidate(
        &self,
        policy: &SchedulePolicy,
        anchor_blue: u64,
        mass: &crate::palw_native_carriage_v22::NativeCarriageMassParamsV22,
    ) -> io::Result<()> {
        let plan = SchedulePlan::from_body(self.clone(), Vec::new(), anchor_blue, policy)?;
        plan.check_carriage(mass)?;
        check_plan_calendar(std::slice::from_ref(&plan), anchor_blue, policy)
    }

    pub fn verify_enrollment(
        &self,
        seat: u8,
        key: &MLDSA87VerificationKey,
        seat_signature: &[u8],
        channel_signature: &[u8],
    ) -> io::Result<()> {
        let statement = self.signing_statement(seat)?;
        let channel = MLDSA87VerificationKey::new(self.channel_keys[usize::from(seat)]);
        if !signatures::verify(key, seat_signature, &statement, SEAT_DOMAIN)
            || !signatures::verify(&channel, channel_signature, &statement, CHANNEL_DOMAIN)
        {
            return Err(invalid("SCHEDULE seat delegation or independent channel possession failed"));
        }
        Ok(())
    }

    pub(crate) fn has_enrollment(&self, seat: usize, key: &MLDSA87VerificationKey, packets: &[u8]) -> bool {
        let start = seat * 2 * SIGNATURE_BYTES;
        for batch in packets.chunks_exact(8 * SIGNATURE_BYTES) {
            // One attempted pair per seat, including failed earlier copies.
            // A budget refusal remains sticky even if a plan is skipped.
            if crate::pq_accounts::auth_limits::rechecks::signatures(2).is_err() {
                return false;
            }
            let (seat_vote, channel_vote) = batch[start..start + 2 * SIGNATURE_BYTES].split_at(SIGNATURE_BYTES);
            if self.verify_enrollment(seat as u8, key, seat_vote, channel_vote).is_ok() {
                return true;
            }
        }
        false
    }

    pub fn encode(&self, seat_signatures: [&[u8]; 4], channel_signatures: [&[u8]; 4]) -> io::Result<Vec<u8>> {
        let mut out = TAG.to_vec();
        out.extend_from_slice(&borsh::to_vec(self)?);
        for (seat, channel) in seat_signatures.into_iter().zip(channel_signatures) {
            if seat.len() != SIGNATURE_BYTES || channel.len() != SIGNATURE_BYTES {
                return Err(invalid("invalid SCHEDULE plan signature length"));
            }
            out.extend_from_slice(seat);
            out.extend_from_slice(channel);
        }
        Ok(out)
    }
}

/// The approved anchor, bounded funded acceptance coordinates, and profile
/// partition were checked by read_all. The common service duty and its
/// original registered keys are checked against the actual consuming prefix.
pub struct SchedulePlan {
    body: SchedulePlanBody,
    votes: Vec<u8>,
    round: ScheduleRound,
    timing: ScheduleTimingPlan,
    policy: SchedulePolicy,
    anchor_blue: u64,
    // Local input, never part of the funded wire or its signing preimage.
    // Only an authenticated policy can bind a plan to a common roster.
    tb1_capacity: Option<(Hash64, Resources)>,
}

impl SchedulePlan {
    pub fn round(&self) -> ScheduleRound {
        self.round
    }
    pub fn timing(&self) -> ScheduleTimingPlan {
        self.timing
    }
    pub fn limits(&self) -> ScheduleLimits {
        self.body.limits
    }
    pub(super) fn approved_anchor(&self) -> Hash64 { self.policy.plan_anchor }
    pub fn assignment(&self) -> Hash64 {
        self.body.assignment
    }
    pub fn evidence_until_exclusive_daa(&self) -> u64 {
        self.body.evidence_until_exclusive_daa
    }
    pub fn channel_keys(&self) -> &[[u8; 2592]; 4] {
        &self.body.channel_keys
    }
    pub fn reservation_intent(&self) -> Hash64 { self.body.reservation_intent }
    pub fn phase_resources(&self) -> &[Resources; 9] {
        &self.body.phases
    }

    fn decode(payload: &[u8], anchor_blue: u64, policy: &SchedulePolicy) -> io::Result<Self> {
        let (body, votes) = SchedulePlanBody::decode_funded(payload)?;
        Self::from_body(body, votes.to_vec(), anchor_blue, policy)
    }

    fn from_body(body: SchedulePlanBody, votes: Vec<u8>, anchor_blue: u64, policy: &SchedulePolicy) -> io::Result<Self> {
        let (round, timing) = body.checked_opening(Some(anchor_blue))?;
        if body.carrier_network != policy.carrier_network
            || body.policy_generation != policy.generation
            || u64::from(policy.history_blocks) < timing.deadline_exclusive - timing.exchange_through
            || body.evidence_until_exclusive_daa <= policy.activation_daa
        {
            return Err(invalid("SCHEDULE plan does not fit the configured clock, roster or limits"));
        }
        Ok(Self { body, votes, round, timing, policy: *policy, anchor_blue, tb1_capacity: None })
    }

    // Phase 7 shares the full release interval with phase 6, including
    // for the W12 preflight before the selected plan is available.
    pub(crate) const RELEASE_REFERENCE_BYTES: u64 = 8 + 2 * 64;

    fn carriage_demands(cuts: [u64; 7]) -> [(usize, u64, u64, u64); 7] {
        use crate::palw_tb1::ready_carrier;
        let ready = ready_carrier::READY_PACKET_BYTES as u64;
        let release = 8 + 4 + 4 * (4 + (4 + 3 * 64 + 8 + 4 * 70) + SIGNATURE_BYTES as u64);
        let freeze = super::SCHEDULE_FREEZE_TAG.len() as u64 + 64 + 3 * (1 + SIGNATURE_BYTES as u64);
        let broadcast = 8 + 2 * 64 + 8 + 1 + SIGNATURE_BYTES as u64;
        [
            (1, 48u64, broadcast + 4 + 2 * 66, cuts[1] - cuts[0]),
            (2, 16, broadcast + 4 + 4 * 66, cuts[2] - cuts[1]),
            (3, 16, broadcast, cuts[3] - cuts[2]),
            (4, u64::from(ScheduleLimits::FULL_READY_ROWS), ready, cuts[4] - cuts[3]),
            (5, 1, freeze, 1),
            (6, 1, release, 1),
            (7, 1, Self::RELEASE_REFERENCE_BYTES, 1),
        ]
    }

    fn check_carriage(&self, native: &crate::palw_native_carriage_v22::NativeCarriageMassParamsV22) -> io::Result<()> {
        for (phase, count, bytes, width) in Self::carriage_demands(self.body.cuts) {
            let demand = funded_demand(native, bytes)?;
            let per_block = funded_capacity(self.body.phases[phase], demand);
            if per_block == 0 || count.div_ceil(per_block) > width {
                return Err(invalid("SCHEDULE phase cannot carry its maximum complete funded records"));
            }
        }
        Ok(())
    }

    pub fn read_all(native: &dyn ConsensusApi, policy: &SchedulePolicy, parent: Hash64) -> io::Result<Vec<Self>> {
        Self::read_plans(native, policy, parent, false)
    }

    pub(crate) fn read_all_resident(native: &dyn ConsensusApi, policy: &SchedulePolicy, parent: Hash64) -> io::Result<Vec<Self>> {
        Self::read_plans(native, policy, parent, true)
    }

    fn read_plans(native: &dyn ConsensusApi, policy: &SchedulePolicy, parent: Hash64, resident: bool) -> io::Result<Vec<Self>> {
        if policy.plan_anchor == Hash64::default() {
            return Err(invalid("missing approved SCHEDULE plan anchor"));
        }
        // A retained score does not certify selection. Preserve a missing
        // link as WouldBlock even when the score comes from the header.
        if resident && parent != policy.plan_anchor && !native.palw_gc2_checked_ancestor_v1(policy.plan_anchor, parent)? {
            return Err(invalid("cycle schedule anchor is not in selected history"));
        }
        let anchor_blue = match native.palw_schedule_plan_blue_at(parent, policy.plan_anchor)? {
            Some(blue) => blue,
            None => {
                if !resident && parent != policy.plan_anchor && !native.is_chain_ancestor_of(policy.plan_anchor, parent).map_err(io::Error::other)? {
                    return Ok(Vec::new());
                }
                let header = match native.get_header(policy.plan_anchor) {
                    Err(crate::errors::consensus::ConsensusError::HeaderNotFound(hash))
                        if resident && hash == policy.plan_anchor => return Err(io::ErrorKind::WouldBlock.into()),
                    result => result.map_err(io::Error::other)?,
                };
                if crate::hashing::header::hash(&header) != policy.plan_anchor { return Err(invalid("SCHEDULE plan anchor header differs")); }
                header.blue_score
            }
        };
        let mut remaining = policy.max_plan_entries as usize;
        let plans = Self::collect_plans(policy, anchor_blue, |visit| {
            super::visit_schedule_plan_carriers_at(native, policy.plan_anchor, &mut remaining, |_, tx| visit(tx.payload))
        }, || native.palw_schedule_mass_parameters())?;
        Self::bind_capacity(plans, native.palw_schedule_tb1_capacity())
    }

    // All plans in this approved anchor share one SCHEDULE partition.
    // Bind both the policy ID and the remainder from the same signed
    // profile. Re-evaluate outstanding duties at the consuming prefix.
    fn bind_capacity(mut plans: Vec<Self>, adopted: Option<&stage_capacity::Policy>) -> io::Result<Vec<Self>> {
        if let Some(first) = plans.first() {
            let stage = adopted.ok_or_else(|| invalid("missing adopted SCHEDULE capacity"))?;
            let remaining = stage.partition.subtract(first.policy.schedule_partition)
                .ok_or_else(|| invalid("SCHEDULE exceeds the adopted common partition"))?;
            let binding = stage.authenticated_handover.then(|| (stage.id(), remaining));
            for plan in &mut plans {
                plan.tb1_capacity = binding;
            }
        }
        Ok(plans)
    }

    /// Read-only planning from a selected post-state. Check the whole pinned
    /// calendar, including plans outside the operator's requested windows.
    /// Consumption still requires the holder's live anchor, roster and UTXOs.
    pub fn read_retained(
        state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        params: &crate::config::params::Params,
    ) -> io::Result<Vec<Self>> {
        if policy.plan_anchor == Hash64::default() {
            return Err(invalid("missing approved SCHEDULE plan anchor"));
        }
        let parent = state.last_point().ok_or_else(|| invalid("missing selected SCHEDULE point"))?.block;
        let blue = state.schedule_plan_blue_at(parent, policy.plan_anchor)?
            .ok_or_else(|| invalid("missing selected SCHEDULE anchor"))?;
        let projection = state.retained_schedule_plans(policy.plan_anchor)?
            .ok_or_else(|| invalid("missing funded SCHEDULE plan projection"))?;
        let mass = NativeCarriageMassParamsV22::from_consensus_params(params);
        let plans = Self::from_projection(projection, policy, blue, mass)?;
        Self::bind_capacity(plans, params.palw_tb1_stage_capacity_policy())
    }

    fn from_projection(
        projection: crate::palw_state_v2::exec_carrier::history::ScheduleAcceptance,
        policy: &SchedulePolicy,
        blue: u64,
        mass: NativeCarriageMassParamsV22,
    ) -> io::Result<Vec<Self>> {
        // The scan bound counts every accepted transaction, including the
        // non-plan rows deliberately omitted from the retained payloads.
        if projection.entries > u64::from(policy.max_plan_entries) || projection.rows.len() as u64 > projection.entries {
            return Err(invalid("SCHEDULE acceptance count exceeds plan scan bounds"));
        }
        Self::collect_plans(policy, blue, |visit| {
            for (_, _, _, packet) in projection.rows {
                if !packet.starts_with(TAG) {
                    return Err(invalid("invalid retained SCHEDULE plan tag"));
                }
                visit(&packet)?;
            }
            Ok(())
        }, || Ok(mass))
    }

    fn collect_plans(
        policy: &SchedulePolicy,
        anchor_blue: u64,
        scan: impl FnOnce(&mut dyn FnMut(&[u8]) -> io::Result<()>) -> io::Result<()>,
        mass: impl FnOnce() -> io::Result<NativeCarriageMassParamsV22>,
    ) -> io::Result<Vec<Self>> {
        let mut plans = BTreeMap::<(u64, u64), Self>::new();
        let mut material_bytes = 0u64;
        scan(&mut |payload| {
            if payload.starts_with(TAG) {
                material_bytes = material_bytes
                    .checked_add(payload.len() as u64)
                    .filter(|&bytes| bytes <= policy.schedule_partition.0[5])
                    .ok_or_else(|| invalid("SCHEDULE plan packets exceed reserved stock"))?;
                let plan = Self::decode(payload, anchor_blue, policy)?;
                match plans.entry((plan.body.generation, plan.body.round)) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(plan);
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry) if entry.get().body == plan.body => {
                        // Enrollment signatures may be randomized or retransmitted. Only
                        // the immutable plan body contributes to the round and resource IDs.
                        entry.get_mut().votes.extend_from_slice(&plan.votes);
                    }
                    _ => return Err(invalid("conflicting SCHEDULE plans in approved anchor")),
                }
            }
            Ok(())
        })?;
        let plans: Vec<_> = plans.into_values().collect();
        check_plan_calendar(&plans, anchor_blue, policy)?;
        let native_mass = mass()?;
        for p in &plans {
            p.check_carriage(&native_mass)?;
        }
        Ok(plans)
    }

    pub fn read(
        native: &dyn ConsensusApi,
        policy: &SchedulePolicy,
        parent: Hash64,
        generation: u64,
        round: u64,
    ) -> io::Result<Option<Self>> {
        Ok(Self::read_all(native, policy, parent)?.into_iter().find(|p| p.round.generation == generation && p.round.round == round))
    }

    pub fn check_backing(
        &self,
        state: &PalwChainStateV2,
        mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<bool> {
        let point = state.last_point().ok_or_else(|| invalid("missing selected SCHEDULE duty point"))?;
        for seat in 0..4 {
            if !state.tb1_mining_duty_backed(self.body.assignment, seat, point.daa_score, &mut unspent).map_err(io::Error::other)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn epoch(&self, state: &PalwChainStateV2) -> io::Result<crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch> {
        use crate::palw_tb1::common_role::RoleSource;
        let Some(RoleSource::Common(epoch)) = RoleSource::for_schedule(state, self.body.assignment)? else {
            return Err(invalid("SCHEDULE requires the original common-bond authority"));
        };
        if epoch.epoch_number != self.body.generation
            || epoch.plan.suite != self.body.suite
            || epoch.authority_id != Some(self.body.cohort_authority)
            || !epoch.uses_authenticated_policy(self.tb1_capacity.map(|(id, _)| id))?
        {
            return Err(invalid("SCHEDULE authority differs from authenticated common cohort"));
        }
        Ok(epoch)
    }

    pub fn check_anchor(&self, native: &dyn ConsensusApi, state: &PalwChainStateV2) -> io::Result<()> {
        if !self.epoch(state)?.authenticated_at(native, self.policy.plan_anchor)? {
            return Err(invalid("SCHEDULE plan preceded common seat authorization"));
        }
        Ok(())
    }

    /// The anchor projection must still contain the exact packet sequence
    /// including failed earlier attempts and randomized retransmissions.
    fn matches_retained_votes(&self, rows: &crate::palw_state_v2::exec_carrier::history::ScheduleAcceptance) -> io::Result<bool> {
        if rows.entries > u64::from(self.policy.max_plan_entries) || rows.rows.len() as u64 > rows.entries {
            return Ok(false);
        }
        let mut remaining = self.votes.as_slice();
        for (_, _, _, packet) in &rows.rows {
            let (body, votes) = SchedulePlanBody::decode_funded(packet)?;
            if (body.generation, body.round) != (self.body.generation, self.body.round) { continue; }
            if body != self.body { return Ok(false); }
            let Some(rest) = remaining.strip_prefix(votes) else { return Ok(false) };
            remaining = rest;
        }
        Ok(!self.votes.is_empty() && remaining.is_empty())
    }

    pub(crate) fn has_selected_enrollment_source(&self, state: &PalwChainStateV2, parent: Hash64) -> io::Result<bool> {
        if state.schedule_enrollment_tip(&self.policy)? != Some(parent)
            || state.schedule_plan_blue_at(parent, self.policy.plan_anchor)? != Some(self.anchor_blue) {
            return Ok(false);
        }
        let Some(rows) = state.retained_schedule_plans(self.policy.plan_anchor)? else { return Ok(false) };
        self.matches_retained_votes(&rows)
    }

    fn has_funded_enrollment(&self, state: &PalwChainStateV2, block: Hash64) -> io::Result<bool> {
        Ok(self.has_selected_enrollment_source(state, block)?
            && state.schedule_cut(self.round.round_ref())?.is_none()
            && state.has_enrolled_opening(&self.policy, block, (self.body.generation, self.body.round), self.reservation_intent())?)
    }

    pub fn roster_keys(&self, state: &PalwChainStateV2) -> io::Result<[MLDSA87VerificationKey; 4]> {
        self.checked_keys(state, None)
    }

    fn checked_keys(&self, state: &PalwChainStateV2, first_child_of: Option<Hash64>) -> io::Result<[MLDSA87VerificationKey; 4]> {
        let point = state.last_point().ok_or_else(|| invalid("missing SCHEDULE duty state"))?;
        let epoch = self.epoch(state)?;
        let first = state.tb1_common_duty_keys(self.body.assignment, 0)?.ok_or_else(|| invalid("missing common seat binding"))?;
        if first.network != self.round.network
            || point.daa_score < self.policy.activation_daa
            || state.tb1_cohort_authority(self.body.assignment)? != Some(self.body.cohort_authority)
        {
            return Err(invalid("SCHEDULE common cohort is not authorized in this prefix"));
        }
        let duty = state
            .tb1_common_service_duty(self.body.assignment)
            .map_err(io::Error::other)?
            .ok_or_else(|| invalid("missing SCHEDULE common service duty"))?;
        if point.daa_score >= duty.service_until_exclusive
            || point.daa_score >= self.body.evidence_until_exclusive_daa
            || duty.evidence_until_exclusive < self.body.evidence_until_exclusive_daa
            || duty.exposure_sompi == 0
        {
            return Err(invalid("SCHEDULE duty is outside its original bond term"));
        }
        let (_, partition) = self.tb1_capacity.ok_or_else(|| invalid("unbound SCHEDULE capacity"))?;
        if !stage_capacity::existing_duties_fit(state, partition)? {
            return Err(invalid("existing duties still occupy the proposed SCHEDULE partition"));
        }
        // Only the native first-child checkpoint can consume the enrollment
        // authenticated when this very freeze was funded. Check live duty,
        // cohort, key independence and roster root again in either case.
        let enrolled = match first_child_of {
            Some(block) => self.has_funded_enrollment(state, block)?,
            None => false,
        };
        let channel_ids = self.body.channel_keys.each_ref().map(crate::palw_tb1::common_keys::channel_commitment);
        let mut keys = Vec::with_capacity(4);
        for seat in 0..4 {
            if state.tb1_common_key_point(self.body.assignment, seat as u8)?.is_none_or(|(_, blue)| blue > self.anchor_blue)
                || channel_ids.contains(&crate::palw_tb1::common_keys::channel_commitment(&epoch.keys[seat]))
                || epoch.channels[seat].iter().any(|id| channel_ids.contains(id))
            {
                return Err(invalid("SCHEDULE channel is not independent of the selected duty keys"));
            }
            let signing = MLDSA87VerificationKey::new(epoch.keys[seat]);
            if !enrolled && !self.body.has_enrollment(seat, &signing, &self.votes) {
                return Err(invalid("missing valid SCHEDULE channel enrollment"));
            }
            keys.push(signing);
        }
        let keys: [MLDSA87VerificationKey; 4] = keys.try_into().map_err(|_| invalid("incomplete SCHEDULE common roster"))?;
        let coordinates = Tb1BootstrapPlan::coordinates();
        let root = (Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 })
            .root()
            .map_err(|_| invalid("invalid SCHEDULE roster keys"))?;
        if self.round.roster.as_bytes() != root {
            return Err(invalid("SCHEDULE roster differs from its fixed coordinates and keys"));
        }
        Ok(keys)
    }

    // A borrowed roster is not evidence of enrollment. Compare all four
    // seats in order against the keys authenticated in this invocation.
    fn match_enrolled_keys(verified: &[MLDSA87VerificationKey; 4], roster: Tb1Roster<'_>) -> io::Result<()> {
        if verified.iter().map(|key| key.as_slice()).ne(roster.holder_keys.iter().map(|key| key.as_slice())) {
            return Err(invalid("SCHEDULE roster differs from enrolled keys"));
        }
        Ok(())
    }

    pub fn prepare_on_branch<'a>(
        &self,
        native: &dyn ConsensusApi,
        freeze_block: Hash64,
        state: &PalwChainStateV2,
        roster: Tb1Roster<'a>,
        round_ref: &'a [u8; 64],
    ) -> io::Result<SchedulePreparation<'a>> {
        self.prepare_branch(native, freeze_block, state, roster, round_ref, false)
    }

    pub(super) fn prepare_branch<'a>(
        &self, native: &dyn ConsensusApi, freeze_block: Hash64, state: &PalwChainStateV2,
        roster: Tb1Roster<'a>, round_ref: &'a [u8; 64], first_child: bool,
    ) -> io::Result<SchedulePreparation<'a>> {
        if !native.is_chain_ancestor_of(self.policy.plan_anchor, freeze_block).map_err(io::Error::other)? {
            return Err(invalid("SCHEDULE freeze does not descend from its plan"));
        }
        self.check_anchor(native, state)?;
        Self::match_enrolled_keys(&self.checked_keys(state, first_child.then_some(freeze_block))?, roster)?;
        let limits = self.limits();
        let mut prepared = self.round.prepare_cut(
            native,
            freeze_block,
            state,
            roster,
            round_ref,
            &self.timing,
            None,
            limits.max_span,
            limits.max_entries as usize,
            limits.max_ready as usize,
        )?;
        prepared.plan_anchor = Some(self.policy.plan_anchor);
        Ok(prepared)
    }
}

fn funded_demand(native: &NativeCarriageMassParamsV22, bytes: u64) -> io::Result<Resources> {
    use crate::{palw_native_carriage_v22::NativeCarrierEnvelopeV22, palw_tb1::winner_capacity::funded_control_envelope};
    let mass = native
        .non_contextual_envelope(&NativeCarrierEnvelopeV22 { max_payload_bytes: bytes, ..funded_control_envelope() })
        .map_err(io::Error::other)?;
    Ok(Resources([mass.compute_mass.max(1), mass.transient_mass.max(1), 1, 1, bytes, 0]))
}

fn funded_capacity(room: Resources, demand: Resources) -> u64 {
    [0, 1, 4].into_iter().map(|i| room.0[i] / demand.0[i]).min().unwrap_or(0)
}

fn funded_plan_bytes(body: &SchedulePlanBody) -> io::Result<u64> {
    Ok(borsh::object_length(body)? as u64 + TAG.len() as u64 + 8 * SIGNATURE_BYTES as u64)
}

fn retained_stock(policy: &SchedulePolicy, body: &SchedulePlanBody, copies: u64) -> io::Result<u64> {
    let inventory = crate::palw_state_v2::exec_carrier::round_inventory_stock(policy.max_reservation_changes);
    let slot_bytes = policy.max_schedule_slots.checked_mul(8).ok_or_else(|| invalid("SCHEDULE slot inventory overflow"))?;
    // Retained coordinates (carrier, transaction and index) plus the permanent
    // anchor key/framing. A retransmission occupies its own retained record.
    let per_copy = funded_plan_bytes(body)? + crate::palw_state_v2::exec_carrier::history::ROW_BYTES;
    let packets =
        per_copy.checked_mul(copies).and_then(|n| n.checked_add(160)).ok_or_else(|| invalid("SCHEDULE plan stock overflow"))?;
    let minimum = inventory
        .checked_add(slot_bytes)
        .and_then(|n| n.checked_add(super::checkpoint::CHECKPOINT_STOCK))
        .and_then(|n| n.checked_add(packets))
        .and_then(|n| n.checked_add(470_000 + 20_472 + 3 * (1 + SIGNATURE_BYTES as u64) + 72 + 8))
        .ok_or_else(|| invalid("SCHEDULE retained obligation overflow"))?;
    Ok(minimum)
}

impl SchedulePolicy {
    // Every field has fixed width. Use the same codec for the startup
    // check and the market lane calculation before the anchor exists.
    fn sizing_body(&self) -> SchedulePlanBody {
        SchedulePlanBody {
            network: Hash64::default(),
            carrier_network: self.carrier_network,
            policy_generation: self.generation,
            suite: Hash64::default(),
            generation: 0,
            round: 0,
            assignment: Hash64::default(),
            cohort_authority: Hash64::default(),
            roster: Hash64::default(),
            reservation_intent: Hash64::default(),
            channel_keys: [[0; 2592]; 4],
            cuts: [1, 2, 3, 4, 5, 6, 7],
            evidence_until_exclusive_daa: 0,
            phases: [Resources([0, 0, 1, 1, 1, 0]); 9],
            limits: ScheduleLimits { max_span: 0, max_entries: 0, max_ready: 0, max_release_message: 0, max_matrix_cells: 0 },
        }
    }

    pub(crate) fn minimum_retained_plan_bytes(&self) -> io::Result<u64> {
        retained_stock(self, &self.sizing_body(), 1)
    }

    /// Necessary lower bound for one funded round, before its roster or
    /// anchor exists. The fixed-width sizing body never becomes a plan.
    /// Selected anchors still account for actual phase widths, overlapping
    /// rounds, retransmissions and outstanding duties.
    pub(crate) fn check_minimum_plan_capacity(&self, native: &NativeCarriageMassParamsV22) -> io::Result<()> {
        use crate::palw_state_v2::exec_carrier::history::{FRAME_BYTES, ROW_BYTES};
        let room = u64::from(self.history_bytes_per_block.saturating_sub(FRAME_BYTES));
        let mut body = self.sizing_body();
        // The plan carrier itself must fit a native block at its anchor.
        native.packet_mass(&crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22 {
            max_payload_bytes: funded_plan_bytes(&body)?,
            ..crate::palw_tb1::winner_capacity::funded_control_envelope()
        }).map_err(io::Error::other)?;
        for (phase, count, bytes, _) in SchedulePlan::carriage_demands(body.cuts) {
            let demand = funded_demand(native, bytes)?;
            let mut capacity = funded_capacity(self.schedule_partition, demand).min(count);
            if phase != 7 {
                capacity = capacity.min(room / (ROW_BYTES + bytes));
            }
            if capacity == 0 {
                return Err(invalid("SCHEDULE cannot retain or carry one complete phase record"));
            }
            if phase <= 4 {
                body.cuts[phase] = body.cuts[phase - 1] + count.div_ceil(capacity);
            }
            // Each product is bounded by its partition dimension above.
            body.phases[phase] = demand;
            for axis in [0, 1, 4] {
                body.phases[phase].0[axis] *= capacity;
            }
        }
        body.cuts[5] = body.cuts[4] + ScheduleTimingPlan::MIN_FREEZE_SPAN;
        body.cuts[6] = body.cuts[5] + ScheduleTimingPlan::MIN_RELEASE_SPAN;
        if body.cuts[6] - body.cuts[0] > u64::from(self.history_blocks) {
            return Err(invalid("SCHEDULE ring cannot span one complete funded round"));
        }
        body.phases[8] = Resources([0, 0, 0, 0, 0, retained_stock(self, &body, 1)?]);
        check_calendar_rows([(&body, 1)], 0, self)
    }
}

/// All plans fixed by the anchor share the same carved-out six-dimensional
/// partition. Keep every plan's evidence stock reserved so unresolved cases
/// never release space merely because its original deadline passed.
fn check_plan_calendar(plans: &[SchedulePlan], anchor_blue: u64, policy: &SchedulePolicy) -> io::Result<()> {
    let rows = plans.iter().map(|plan| (&plan.body, (plan.votes.len() / (8 * SIGNATURE_BYTES)).max(1) as u64));
    check_calendar_rows(rows, anchor_blue, policy)
}

fn check_calendar_rows<'a>(
    rows: impl IntoIterator<Item = (&'a SchedulePlanBody, u64)>,
    anchor_blue: u64,
    policy: &SchedulePolicy,
) -> io::Result<()> {
    let mut events = BTreeMap::<u64, [i128; 6]>::new();
    use crate::palw_state_v2::exec_carrier::history::{FRAME_BYTES, ROW_BYTES};
    let mut projected_bytes = BTreeMap::<u64, i128>::new();
    let mut stock = policy.history_stock_bytes().ok_or_else(|| invalid("invalid SCHEDULE history stock allocation"))?;
    for (body, copies) in rows {
        let [exchange, complaint, reveal, consistent, ready, release, end] = body.cuts;
        let bounds = [anchor_blue, exchange + 1, complaint + 1, reveal + 1, consistent + 1, ready + 1, release, end];
        for (phase, axes) in body.phases.iter().take(8).enumerate() {
            let (start, end) = if phase == 7 { (release, end) } else { (bounds[phase], bounds[phase + 1]) };
            if axes.0[2] == 0 || axes.0[3] == 0 || axes.0[4] == 0 {
                return Err(invalid("SCHEDULE phase lacks verification, IO or transport capacity"));
            }
            for (dimension, &value) in axes.0.iter().enumerate() {
                events.entry(start).or_default()[dimension] += i128::from(value);
                events.entry(end).or_default()[dimension] -= i128::from(value);
            }
        }
        for (phase, count, bytes, width) in SchedulePlan::carriage_demands(body.cuts) {
            // The coinbase marker in phase 7 is verified in its own native
            // block. Phases 1–6 share the rolling acceptance projection.
            if phase == 7 { continue; }
            let required = i128::from(count.div_ceil(width) * (ROW_BYTES + bytes));
            *projected_bytes.entry(bounds[phase]).or_default() += required;
            *projected_bytes.entry(bounds[phase + 1]).or_default() -= required;
        }
        let keep = body.phases[8];
        if keep.0[..5] != [0; 5] {
            return Err(invalid("SCHEDULE retention row must contain standing stock only"));
        }
        let minimum = retained_stock(policy, body, copies)?;
        if keep.0[5] < minimum {
            return Err(invalid("SCHEDULE stock cannot retain its plan, VSS and frozen inventory"));
        }
        stock = stock.checked_add(keep.0[5]).ok_or_else(|| invalid("SCHEDULE stock overflow"))?;
    }
    let mut projected = i128::from(FRAME_BYTES);
    for change in projected_bytes.into_values() {
        projected += change;
        if projected > i128::from(policy.history_bytes_per_block) {
            return Err(invalid("SCHEDULE acceptance ring cannot retain complete concurrent funded phase records"));
        }
    }
    let mut current = [0i128; 6];
    current[5] = i128::from(stock);
    if stock > policy.schedule_partition.0[5] {
        return Err(invalid("SCHEDULE retention exceeds the approved partition"));
    }
    for deltas in events.into_values() {
        for i in 0..6 {
            current[i] += deltas[i];
            if current[i] > i128::from(policy.schedule_partition.0[i]) {
                return Err(invalid("overlapping SCHEDULE phases exceed partition"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod retained_tests;
