//! Consumer boundary for RFC-0006 §6.2 and RFC-0014 §3. These are native
//! verification inputs. The TB1 suite owns the wire codec and publication gate.
pub mod allocation;
pub mod checkpoint;
mod publication_order;
pub mod meter;
mod plan;
pub use plan::{CHANNEL_DOMAIN, SEAT_DOMAIN, SchedulePlan, SchedulePlanBody, ScheduleLimits};
mod receipt;
pub use receipt::{PublishedSchedule, ScheduleSlotAuthority};
pub mod history;
use crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1;
use serde::{Deserialize, Serialize};
use crate::{Hash64, palw_state_v2::PalwBondKeyV2};

/// Candidate native clock. The variant and epoch are committed by the
/// network profile before use. No shipped network selects this rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub enum NativeRateClockPolicy {
    SelectedParentTimestampV1 { origin_ms: u64 },
    /// Max of the selected prefix's retained clock and the next selected
    /// parent timestamp. Reorg replay restores the branch-local clock row.
    SelectedPrefixMonotonicV2 { origin_ms: u64 },
}

impl NativeRateClockPolicy {
    pub fn origin_ms(self) -> u64 {
        match self {
            Self::SelectedParentTimestampV1 { origin_ms } | Self::SelectedPrefixMonotonicV2 { origin_ms } => origin_ms,
        }
    }

    /// Raw timestamp conversion. The V2 native reader must additionally fold
    /// the exact selected-prefix clock with fold_elapsed_ms before using it.
    pub fn elapsed_ms(self, selected_parent_timestamp_ms: u64) -> Option<u64> {
        selected_parent_timestamp_ms.checked_sub(self.origin_ms())
    }

    pub fn fold_elapsed_ms(self, previous_elapsed_ms: Option<u64>, selected_parent_timestamp_ms: u64) -> Option<u64> {
        let raw = self.elapsed_ms(selected_parent_timestamp_ms)?;
        Some(match self {
            Self::SelectedParentTimestampV1 { .. } => raw,
            Self::SelectedPrefixMonotonicV2 { .. } => previous_elapsed_ms.map_or(raw, |previous| previous.max(raw)),
        })
    }
}

/// Shipped only with an adopted common carrier profile. A winner profile
/// can operate independently while the schedule suite is pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulePolicy {
    pub carrier_meter: meter::CarrierMeter,
    pub rate_clock: NativeRateClockPolicy,
    pub history_blocks: u32,
    pub history_bytes_per_block: u32,
    pub activation_daa: u64,
    pub generation: u64,
    pub purpose_domain: Hash64,
    pub allocation_policy: Hash64,
    pub plan_anchor: Hash64,
    pub max_plan_entries: u32,
    pub schedule_partition: crate::palw_tb1::stage_capacity::Resources,
    pub credit_lifetime_daa: u64,
    pub permit_lifetime_slots: u64,
    pub publication_lead_slots: u64,
    /// Repeat over 64 global slots. Clear bits reserve capacity for Court and control.
    pub exec_slot_mask: u64,
    pub max_schedule_slots: u64,
    pub max_reservation_changes: u32,
    pub carrier_network: [u8; 32],
    pub flow_cap: Cad1FlowVectorV1,
}

impl SchedulePolicy {
    /// Convert a signed EXEC round to its global SCHEDULE slot. The start
    /// of a round is relative to genesis, not to the rate clock origin.
    /// This coordinate alone grants no permit or selected-clock eligibility.
    pub fn exec_round_slot(&self, genesis_ms: u64, round: u64) -> Option<u64> {
        let offset = round.checked_mul(crate::palw_execution_lane_v1::PALW_EXEC_ROUND_MS)?;
        let stamp = genesis_ms.checked_add(offset)?;
        Some(self.rate_clock.elapsed_ms(stamp)? / super::UAI1_CARRIER_SLOT_MS_V1)
    }

    pub fn exec_slot(&self, slot: u64) -> bool {
        self.exec_slot_mask & (1u64 << (slot % 64)) != 0
    }

    pub fn control_slot(&self, elapsed_ms: u64) -> Option<u64> {
        let current = elapsed_ms / super::UAI1_CARRIER_SLOT_MS_V1;
        (current.saturating_sub(self.permit_lifetime_slots.min(63))..=current).rev().find(|&s| !self.exec_slot(s))
    }

    /// A full calendar cycle must allow a producer at the old physical
    /// anchor to merge beside the next protected carrier within its lifetime.
    pub fn calendar_can_progress(&self) -> bool {
        let width = super::UAI1_CARRIER_SLOT_MS_V1;
        let origin_ms = self.rate_clock.origin_ms();
        (64u64..128).all(|slot| self.control_slot(slot * width).is_some()) &&
            (64u64..128).filter(|&slot| self.exec_slot(slot)).all(|slot| {
                self.control_slot(slot * width).and_then(|control| self.next_control_timestamp(control))
                    .and_then(|stamp| stamp.checked_sub(origin_ms)).is_some_and(|after|
                        (after / width).saturating_sub(slot) <= self.permit_lifetime_slots)
            })
    }

    /// Enumerate real PXE2 rounds in the still-open gap between the physical
    /// signing anchor's clock and the next accepting control slot. The latest
    /// protected slot precedes at most 63 consecutive EXEC slots.
    pub fn signing_rounds(&self, genesis: u64, anchor_ms: u64, accepting_ms: u64, closed: Option<u64>) -> Option<Vec<u64>> {
        let origin_ms = self.rate_clock.origin_ms();
        let width = super::UAI1_CARRIER_SLOT_MS_V1;
        let accepting = self.control_slot(accepting_ms)?;
        let anchor_slot = anchor_ms / width;
        let first = closed?.checked_add(1)?.max(anchor_slot.saturating_sub(63))
            .max((accepting_ms / width).saturating_sub(self.permit_lifetime_slots))
            .max(anchor_slot.saturating_sub(self.permit_lifetime_slots));
        let mut rounds = Vec::new();
        for slot in first..=anchor_slot.min(accepting.checked_sub(1)?) {
            if !self.exec_slot(slot) { continue; }
            let start = origin_ms.checked_add(slot.checked_mul(width)?)?;
            let round = start.saturating_sub(genesis).div_ceil(width);
            if genesis.checked_add(round.checked_mul(width)?)?.checked_sub(origin_ms)? / width == slot {
                rounds.push(round);
            }
        }
        Some(rounds)
    }

    /// The selected control header must open a fresh protected slot for its
    /// successor, even if no EXEC permit has been issued.
    pub fn next_control_timestamp(&self, slot: u64) -> Option<u64> {
        let next = (1..=64).filter_map(|n| slot.checked_add(n)).find(|&s| !self.exec_slot(s))?;
        let origin_ms = self.rate_clock.origin_ms();
        // Open an EXEC slot after the next protected turn as well. A signer
        // hangs its block from the parent of the sink, so both positions must
        // be visible at the original signing anchor.
        let executable = (1..=64).filter_map(|n| next.checked_add(n)).find(|&s| self.exec_slot(s))?;
        origin_ms.checked_add(executable.checked_mul(super::UAI1_CARRIER_SLOT_MS_V1)?)
    }
}

/// The canonical freeze, completed before publication of the independent secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleFreeze {
    pub network: Hash64,
    pub carrier_network: [u8; 32],
    pub policy_generation: u64,
    pub generation: u64,
    pub round: u64,
    pub roster: Hash64,
    pub purpose_domain: Hash64,
    pub credit_set: Hash64,
    pub reservation: Hash64,
    pub allocation_policy: Hash64,
    pub first_slot: u64,
    pub end_slot_exclusive: u64,
}

impl ScheduleFreeze {
    /// RFC-0014 §3. Bind the authenticated allocation to the frozen inputs.
    /// Different subsets certifying the same seed must produce the same ID.
    pub fn schedule_id(&self, freeze_block: Hash64, seed: &[u8; 32], allocation_root: Hash64) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        let freeze = borsh::to_vec(self).expect("fixed-width SCHEDULE freeze");
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/PALW/SCHEDULE/id/v1")
            .chain_update(freeze).chain_update(freeze_block.as_byte_slice())
            .chain_update(seed).chain_update(allocation_root.as_byte_slice()).finalize().into())
    }
}

/// Pre-VSS commitment opening for the SCHEDULE reader's blue-score windows.
/// The governing plan commits the other stages, activation and stability policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ScheduleTimingPlan {
    pub governing_plan: Hash64,
    pub resources: Hash64,
    pub exchange_through: u64,
    pub complaints_through: u64,
    pub reveals_through: u64,
    pub ready_after: u64,
    pub ready_through: u64,
    pub release_from: u64,
    pub deadline_exclusive: u64,
}

impl ScheduleTimingPlan {
    const AFTER_SIGNING_TIP: u64 = 3;
    pub(crate) const MIN_FREEZE_SPAN: u64 = 3 + Self::AFTER_SIGNING_TIP;
    pub(crate) const MIN_RELEASE_SPAN: u64 = 4;

    // After the signing tip: one block carries the quorum, another accepts
    // it, and stability must strictly precede the first release score.
    fn has_freeze_vote_room(&self, tip_blue: u64) -> bool {
        self.release_from.saturating_sub(tip_blue) >= Self::AFTER_SIGNING_TIP
    }

    fn permits_freeze(&self, close: u64, accepted: u64) -> bool {
        self.ready_through <= close && close < accepted && accepted < self.release_from
    }

    pub fn commitment(&self) -> std::io::Result<Hash64> {
        use sha3::{Digest, Sha3_512};
        if !(self.exchange_through < self.complaints_through && self.complaints_through < self.reveals_through
            && self.reveals_through < self.ready_after && self.ready_after < self.ready_through
            && self.release_from.saturating_sub(self.ready_through) >= Self::MIN_FREEZE_SPAN
            && self.deadline_exclusive.saturating_sub(self.release_from) >= Self::MIN_RELEASE_SPAN) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "SCHEDULE timing cannot fit freeze confirmation and publication"));
        }
        Ok(Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/timing/v2")
            .chain_update(borsh::to_vec(self)?).finalize().into()))
    }
}

/// Independent TB1 round identity for the pending SCHEDULE suite. The suite
/// and timing-plan IDs must be read from the authenticated pre-VSS plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleRound {
    pub network: Hash64,
    pub suite: Hash64,
    pub generation: u64,
    pub round: u64,
    pub roster: Hash64,
    pub timing_plan: Hash64,
}

/// Ready and VSS records replayed through the exact selected block that froze the credit set.
pub struct SchedulePreparation<'a> {
    freeze: ScheduleFreeze,
    freeze_block: Hash64,
    qualification: crate::palw_tb1::qualification::Tb1Qualification<'a>,
    needs_approved_plan: bool,
    plan_anchor: Option<Hash64>,
}

impl<'a> SchedulePreparation<'a> {
    pub fn qualification(&self) -> &crate::palw_tb1::qualification::Tb1Qualification<'a> {
        &self.qualification
    }

    fn at_freeze(&self, freeze: &ScheduleFreeze, block: Hash64) -> std::io::Result<&crate::palw_tb1::qualification::Tb1Qualification<'a>> {
        if self.freeze_block != block || &self.freeze != freeze || (self.needs_approved_plan && self.plan_anchor.is_none()) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "SCHEDULE preparation differs from the selected reservation freeze"));
        }
        Ok(&self.qualification)
    }
}

// Qualification and the holder's price check use the same selected
// acceptance records and blue-score interval, including pruned sources.
fn visit_ready_rows(
    native: &dyn crate::api::ConsensusApi, mut header: std::sync::Arc<crate::header::Header>,
    timing: &ScheduleTimingPlan, round_ref: &[u8; 64], remaining: &mut usize,
    mut visit: impl FnMut(crate::palw_tb1::qualification::Tb1Ready<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    while header.blue_score > timing.ready_after {
        if header.blue_score <= timing.ready_through {
            visit_schedule_carriers(native, header.hash, remaining, |tx| {
                if let Some(row) = crate::palw_tb1::ready_carrier::decode_ready(&tx.payload, header.blue_score)
                    && row.round_ref == round_ref {
                    visit(row)?;
                }
                Ok(())
            })?;
        }
        let prev = native.get_selected_parent_hash(header.hash).map_err(Error::other)?;
        let prior = native.get_header(prev).map_err(Error::other)?;
        if prior.hash != prev || prior.blue_score >= header.blue_score {
            return Err(Error::new(ErrorKind::InvalidData, "invalid SCHEDULE Ready ancestry"));
        }
        header = prior;
    }
    Ok(())
}

impl SchedulePlan {
    /// New funding only. Check selected VSS attempts and the minimum
    /// remaining Ready work. Do not assume a future successful signature.
    /// A missing history is a retry, not zero.
    pub(crate) fn first_child_may_fit(
        &self, native: &dyn crate::api::ConsensusApi, parent: Hash64, parent_blue: u64, blue: u64,
        repeated: Option<crate::pq_accounts::auth_limits::ReadCost>,
        keys: &[libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey; 4],
    ) -> std::io::Result<bool> {
        use std::io::{Error, ErrorKind};
        let timing = self.timing();
        let limits = self.limits();
        let fits = |checks| crate::pq_accounts::auth_limits::ReadCost::schedule_cut_fits(repeated, checks);
        if !fits(9) { return Ok(false); }
        let header = native.get_header(parent).map_err(Error::other)?;
        if header.hash != parent || header.blue_score != parent_blue || parent_blue >= blue {
            return Err(ErrorKind::WouldBlock.into());
        }
        let mut remaining = limits.max_entries as usize;
        let mut rows = 0u64;
        let mut holders = [0u8; 4];
        visit_ready_rows(native, header, &timing, &self.round().round_ref().as_bytes(), &mut remaining, |row| {
            rows += 1; // bounded by the selected blue interval and scan budget
            if row.dealer_slot < 4 && row.holder_slot < 4 {
                holders[row.dealer_slot] |= 1 << row.holder_slot;
            }
            Ok(())
        })?;
        // resolve_set needs three dealers with three distinct holders
        // each. Already recorded duplicates cost work but add no support.
        let mut missing = holders.map(|bits| 3u64.saturating_sub(u64::from(bits.count_ones())));
        missing.sort_unstable();
        let needed = missing[..3].iter().sum::<u64>();
        if blue > timing.ready_through && needed != 0 { return Ok(false); }
        let ready = rows + needed;
        if ready > u64::from(limits.max_ready) || !fits(ready) { return Ok(false); }
        // A freeze is at or after ready_through. All earlier VSS boundaries
        // must already be covered by the parent. These are the live keys
        // just authenticated during validation of this very opening.
        if parent_blue < timing.ready_after { return Ok(false); }
        let coordinates = crate::palw_tb1::bootstrap::Tb1BootstrapPlan::coordinates();
        let roster = crate::palw_tb1::qualification::Tb1Roster { coordinates: &coordinates, holder_keys: keys, f: 1 };
        crate::palw_tb1::vss_public::schedule_vss_may_fit(
            native, parent, roster, &self.round().round_ref().as_bytes(),
            [timing.exchange_through, timing.complaints_through, timing.reveals_through, timing.ready_after],
            limits.max_span, &mut remaining, |attempts| fits(ready + attempts),
        )
    }
}

impl ScheduleRound {
    pub fn round_ref(&self) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/round/v1")
            .chain_update(self.network.as_byte_slice()).chain_update(self.suite.as_byte_slice())
            .chain_update(self.generation.to_be_bytes()).chain_update(self.round.to_be_bytes())
            .chain_update(self.roster.as_byte_slice()).chain_update(self.timing_plan.as_byte_slice())
            .finalize().into())
    }

    /// Read canonical acceptance positions from this instance (active or IBD
    /// staging). A Ready carried in a merge block counts at its accepting
    /// selected block, and a body entry without acceptance does not count.
    pub fn prepare_on_branch<'a>(
        &self, native: &dyn crate::api::ConsensusApi, freeze_block: Hash64, state: &crate::palw_state_v2::PalwChainStateV2,
        roster: crate::palw_tb1::qualification::Tb1Roster<'a>, round_ref: &'a [u8; 64], timing: &ScheduleTimingPlan,
        dealers: &'a [usize], max_span: u64, max_entries: usize, max_ready: usize,
    ) -> std::io::Result<SchedulePreparation<'a>> {
        self.prepare_cut(native, freeze_block, state, roster, round_ref, timing, Some(dealers), max_span, max_entries, max_ready)
    }

    fn prepare_cut<'a>(
        &self, native: &dyn crate::api::ConsensusApi, freeze_block: Hash64,
        state: &crate::palw_state_v2::PalwChainStateV2,
        roster: crate::palw_tb1::qualification::Tb1Roster<'a>, round_ref: &'a [u8; 64],
        timing: &ScheduleTimingPlan, dealers: Option<&'a [usize]>,
        max_span: u64, max_entries: usize, max_ready: usize,
    ) -> std::io::Result<SchedulePreparation<'a>> {
        use crate::palw_tb1::{qualification::{Tb1PreparationCut, Tb1Ready, Tb1Qualification}, ready_carrier};
        use std::io::{Error, ErrorKind};
        let invalid = |msg| Error::new(ErrorKind::InvalidData, msg);
        let after = timing.ready_after;
        let deadline = timing.ready_through;
        if round_ref != &self.round_ref().as_bytes() || roster.root().map_err(|_| invalid("invalid SCHEDULE roster"))? != self.roster.as_bytes()
            || self.timing_plan != timing.commitment()? || roster.f != 1 || roster.coordinates.len() != 4 {
            return Err(invalid("inconsistent SCHEDULE preparation inputs"));
        }
        let (sealed_at, freeze) = state.pending_schedule_freeze(self.generation, self.round)?
            .ok_or_else(|| invalid("missing pending SCHEDULE reservation at freeze"))?;
        if state.last_point().map(|point| point.block) != Some(freeze_block) || sealed_at != freeze_block
            || freeze.tb1_round_ref(self.suite, self.timing_plan) != self.round_ref() {
            return Err(invalid("SCHEDULE preparation requires the accepted freeze state on this branch"));
        }
        let header = native.get_header(freeze_block).map_err(Error::other)?;
        let observed_through = header.blue_score;
        if header.hash != freeze_block || observed_through < deadline || observed_through - timing.exchange_through > max_span {
            return Err(invalid("selected prefix does not cover bounded SCHEDULE Ready window"));
        }
        let mut remaining = max_entries;
        let dealer_ends = crate::palw_tb1::vss_public::schedule_dealer_ends(native, freeze_block, roster, round_ref,
            [timing.exchange_through, timing.complaints_through, timing.reveals_through, after], max_span, &mut remaining)?;
        let mut records = Vec::new();
        visit_ready_rows(native, header, timing, round_ref, &mut remaining, |row| {
            if records.len() >= max_ready { return Err(invalid("SCHEDULE Ready rows exceed budget")); }
            // Reserve before copying the retained signature. Even duplicate
            // and ineligible rows keep their reservation.
            crate::pq_accounts::auth_limits::rechecks::signatures(1)?;
            records.push((row.dealer_slot, row.holder_slot, row.position, row.end, row.signature.to_vec()));
            Ok(())
        })?;
        let ready: Vec<_> = records.iter().map(|(dealer, holder, position, end, signature)| Tb1Ready {
            round_ref, dealer_slot: *dealer, holder_slot: *holder, position: *position, end: *end, signature,
        }).collect();
        let cut = Tb1PreparationCut { round_ref, deadline_position: deadline, observed_through, dealer_ends: &dealer_ends, ready: &ready };
        let qualification = Tb1Qualification::resolve_set(roster, round_ref, timing.resources.as_bytes(), dealers, &cut, max_ready, ready_carrier::READY_MESSAGE_BYTES)
            .map_err(|_| invalid("invalid selected SCHEDULE qualification"))?;
        let needs_approved_plan = state.frozen_exec_inventory(&freeze, freeze_block)?.is_some();
        Ok(SchedulePreparation { freeze, freeze_block, qualification, needs_approved_plan, plan_anchor: None })
    }

}

impl ScheduleFreeze {
    fn tb1_round_ref(&self, suite: Hash64, timing_plan: Hash64) -> Hash64 {
        ScheduleRound { network: self.network, suite, generation: self.generation, round: self.round,
            roster: self.roster, timing_plan }.round_ref()
    }

    pub fn tb1_freeze_id(&self, round: Hash64, qualification: &[u8; 64], block: Hash64) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/freeze/v1")
            .chain_update(round.as_byte_slice()).chain_update(qualification).chain_update(block.as_byte_slice())
            .chain_update(borsh::to_vec(self).expect("fixed-width SCHEDULE freeze")).finalize().into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleSeed {
    reconstructed: ReconstructedSeed,
    selected_parent: Hash64,
    signed_anchor: Hash64,
    certificate_block: Hash64,
    certificate_id: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReconstructedSeed {
    bytes: [u8; 32],
    round: Hash64,
    qualification: [u8; 64],
    freeze_id: Hash64,
}

/// SCHEDULE v1 freeze votes are distinct from mining and ROLE approvals.
pub const SCHEDULE_FREEZE_DOMAIN: &[u8] = b"MISAKA/TB1/SCHEDULE/short-freeze/v1";
pub const SCHEDULE_FREEZE_TAG: &[u8; 8] = b"TB1SFS01";

type FreezeKeys = [libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey; 4];

/// Verify a single reply before caching it in the holder. Aggregation
/// still validates the complete selected roster and freeze independently.
pub fn valid_schedule_vote(keys: &FreezeKeys, freeze: Hash64, seat: usize, vote: &[u8]) -> bool {
    vote.len() == crate::palw_tb1::short_freeze::VOTE_BYTES && usize::from(vote[0]) == seat
        && keys.get(seat).is_some_and(|key| crate::palw_tb1::signatures::verify(
            key, &vote[1..], freeze.as_byte_slice(), SCHEDULE_FREEZE_DOMAIN))
}

/// Combine votes received for this prepared roster. Invalid peer input does
/// not prevent three other seats from completing the same statement.
pub fn schedule_freeze_packet(
    keys: &FreezeKeys, freeze: Hash64, votes: [Option<&[u8]>; 4],
) -> Option<Vec<u8>> {
    let mut packet = SCHEDULE_FREEZE_TAG.to_vec();
    packet.extend_from_slice(freeze.as_byte_slice());
    let mut valid = 0;
    for (seat, vote) in votes.into_iter().enumerate() {
        if let Some(vote) = vote.filter(|v| valid_schedule_vote(keys, freeze, seat, v)) {
            packet.extend_from_slice(vote);
            valid += 1;
            if valid == 3 { return Some(packet); }
        }
    }
    None
}

fn verify_schedule_freeze_packet(keys: &FreezeKeys, freeze: Hash64, packet: &[u8]) -> std::io::Result<()> {
    use crate::palw_tb1::short_freeze::VOTE_BYTES;
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid SCHEDULE freeze quorum");
    let votes = packet.strip_prefix(SCHEDULE_FREEZE_TAG.as_slice())
        .and_then(|bytes| bytes.strip_prefix(freeze.as_byte_slice()))
        .filter(|bytes| bytes.len() == 3 * VOTE_BYTES).ok_or_else(invalid)?;
    // The lookup, candidate reconstruction and final publication each
    // authenticate the selected quorum. Debit the complete group even on
    // an early invalid vote or a rejected candidate in the same scan.
    crate::pq_accounts::auth_limits::rechecks::signatures(3)?;
    let mut previous = None;
    for vote in votes.chunks_exact(VOTE_BYTES) {
        let seat = usize::from(vote[0]);
        if previous.is_some_and(|last| last >= seat) || !valid_schedule_vote(keys, freeze, seat, vote) {
            return Err(invalid());
        }
        previous = Some(seat);
    }
    Ok(())
}

impl ScheduleRound {
    pub fn freeze_vote_id(
        &self, native: &dyn crate::api::ConsensusApi, tip: Hash64, state: &crate::palw_state_v2::PalwChainStateV2,
        freeze: &ScheduleFreeze, block: Hash64, timing: &ScheduleTimingPlan,
        prepared: &SchedulePreparation<'_>,
    ) -> std::io::Result<Hash64> {
        use std::io::{Error, ErrorKind};
        let prepared = prepared.at_freeze(freeze, block)?;
        let round = self.round_ref();
        if timing.commitment()? != self.timing_plan || freeze.tb1_round_ref(self.suite, self.timing_plan) != round
            || prepared.round_ref() != round.as_byte_slice()
            || prepared.roster_root().map_err(|_| Error::new(ErrorKind::InvalidData, "invalid SCHEDULE signing roster"))? != self.roster.as_bytes()
            || state.last_point().is_none_or(|point| point.block != tip)
            || !state.has_pending_schedule_freeze(freeze, block) {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE vote differs from selected freeze or preparation"));
        }
        let header = native.get_header(tip).map_err(Error::other)?;
        if !timing.has_freeze_vote_room(header.blue_score) || native.get_header(block).map_err(Error::other)?.blue_score < timing.ready_through {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE freeze approval outside preparation window"));
        }
        crate::palw_tb1::short_freeze::check_selected_depth(native, block, tip)?;
        Ok(freeze.tb1_freeze_id(round, &prepared.root(), block))
    }
}

/// Acceptance coordinates of a funded freeze certificate on the selected branch.
#[derive(Clone, Copy)]
pub struct ScheduleStability {
    pub accepted_in: Hash64,
    pub carrier: Hash64,
    pub transaction: Hash64,
}

fn verified_schedule_body(native: &dyn crate::api::ConsensusApi, carrier: Hash64) -> std::io::Result<crate::block::Block> {
    use crate::palw_native_resource_v1::NativeDecodeErrorV1;
    use std::io::{Error, ErrorKind};
    let body = match native.get_block(carrier) {
        Err(crate::errors::consensus::ConsensusError::BlockNotFound(_)) => native.palw_qf1_source_body(carrier),
        result => result,
    }.map_err(Error::other)?;
    crate::palw_tb1::verify_accepted_body(&body, carrier).map_err(|err| match err {
        NativeDecodeErrorV1::Decode(()) => Error::new(ErrorKind::InvalidData, "SCHEDULE block body commitment mismatch"),
        NativeDecodeErrorV1::Resource(reason) => Error::other(reason.to_string()),
    })?;
    Ok(body)
}

/// Recover an authenticated prefix of the selected parent body. The only
/// provable prefixes here are its coinbase alone and its complete body.
fn retained_schedule_acceptance(
    native: &dyn crate::api::ConsensusApi, accepting: Hash64, max_entries: usize,
) -> std::io::Result<(crate::block::Block, usize)> {
    use std::io::{Error, ErrorKind};
    if max_entries == 0 {
        return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE acceptance scan exceeds budget"));
    }
    let header = native.get_header(accepting).map_err(Error::other)?;
    let parent = native.get_selected_parent_hash(accepting).map_err(Error::other)?;
    if crate::hashing::header::hash(&header) != accepting || !header.direct_parents().contains(&parent) {
        return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE accepting header or selected parent differs"));
    }
    let body = verified_schedule_body(native, parent)?;
    let coinbase = body.transactions.first().filter(|tx| tx.is_coinbase() && tx.id_is_current())
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing selected parent coinbase"))?;
    let parent_root = body.header.accepted_id_merkle_root;
    if crate::merkle::chained_accepted_id_root(parent_root, vec![coinbase.id()]) == header.accepted_id_merkle_root {
        return Ok((body, 1));
    }
    // With one direct parent there are no merge siblings. When every
    // transaction was accepted, the native writer preserves body order.
    // An ID commitment alone cannot attribute duplicate IDs across merge bodies.
    if header.direct_parents().len() != 1 || body.transactions.len() < 2 {
        return Err(Error::new(ErrorKind::NotFound, "SCHEDULE requires the pruned acceptance index for this block"));
    }
    let count = body.transactions.len();
    if count > max_entries {
        return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE acceptance scan exceeds budget"));
    }
    let bytes = count.checked_next_power_of_two()
        .and_then(|n| n.checked_mul(2 * size_of::<Option<Hash64>>()))
        .and_then(|nodes| nodes.checked_add(count.checked_mul(size_of::<Hash64>())?))
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "SCHEDULE acceptance tree exceeds address space"))?;
    let _lease = crate::palw_native_resource_v1::reserve_native_requests_v1(bytes as u64)
        .map_err(|reason| Error::other(reason.to_string()))?;
    if !body.transactions.iter().all(|tx| tx.id_is_current()) {
        return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE parent contains a stale transaction ID"));
    }
    let ids = body.transactions.iter().map(|tx| tx.id()).collect();
    if crate::merkle::chained_accepted_id_root(parent_root, ids) != header.accepted_id_merkle_root {
        return Err(Error::new(ErrorKind::NotFound, "SCHEDULE parent body does not open the complete acceptance set"));
    }
    Ok((body, count))
}

pub(crate) struct SchedulePayload<'a> {
    id: Hash64,
    pub(crate) payload: &'a [u8],
}

impl SchedulePayload<'_> {
    pub(crate) fn id(&self) -> Hash64 { self.id }
}

/// Visit funded lifecycle records in native acceptance order at this selected block.
pub(crate) fn visit_schedule_carriers(
    native: &dyn crate::api::ConsensusApi, accepting: Hash64, remaining: &mut usize,
    mut visit: impl FnMut(SchedulePayload<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    visit_schedule_carriers_at(native, accepting, remaining, |_, tx| visit(tx))
}

fn visit_schedule_plan_carriers_at(
    native: &dyn crate::api::ConsensusApi, anchor: Hash64, remaining: &mut usize,
    mut visit: impl FnMut(Hash64, SchedulePayload<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if let Some(history) = native.palw_schedule_plan_acceptance(anchor)? {
        let count = usize::try_from(history.entries).map_err(std::io::Error::other)?;
        *remaining = remaining.checked_sub(count).ok_or_else(|| std::io::Error::other("SCHEDULE anchor exceeds scan budget"))?;
        for (source, _, id, bytes) in &history.rows { visit(*source, SchedulePayload { id: *id, payload: bytes })?; }
        return Ok(());
    }
    visit_schedule_carriers_at(native, anchor, remaining, visit)
}

fn visit_schedule_carriers_at(
    native: &dyn crate::api::ConsensusApi, accepting: Hash64, remaining: &mut usize,
    mut visit: impl FnMut(Hash64, SchedulePayload<'_>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if let Some(history) = native.palw_schedule_acceptance(accepting)? {
        let count = usize::try_from(history.entries).map_err(Error::other)?;
        *remaining = remaining.checked_sub(count)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "SCHEDULE acceptance scan exceeds budget"))?;
        for (carrier, _, id, payload) in &history.rows {
            visit(*carrier, SchedulePayload { id: *id, payload })?;
        }
        return Ok(());
    }
    let acceptance = match native.get_block_acceptance_data(accepting) {
        Err(crate::errors::consensus::ConsensusError::MissingData(hash)) if hash == accepting => {
            let (body, count) = retained_schedule_acceptance(native, accepting, *remaining)?;
            *remaining -= count;
            for tx in body.transactions.iter().take(count).skip(1) {
                if tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && !tx.inputs.is_empty() {
                    visit(body.hash(), SchedulePayload { id: tx.id(), payload: &tx.payload })?;
                }
            }
            return Ok(());
        }
        result => result.map_err(Error::other)?,
    };
    for group in acceptance.iter().filter(|group| !group.accepted_transactions.is_empty()) {
        *remaining = remaining.checked_sub(group.accepted_transactions.len())
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "SCHEDULE acceptance scan exceeds budget"))?;
        // The native acceptance writer records index zero for the selected parent's
        // validated coinbase. A coinbase-only group cannot contain a funded lifecycle
        // record, even when its original block body has already been pruned.
        if matches!(group.accepted_transactions.as_slice(), [entry] if entry.index_within_block == 0) {
            continue;
        }
        let body = verified_schedule_body(native, group.block_hash)?;
        for entry in &group.accepted_transactions {
            let tx = body.transactions.get(entry.index_within_block as usize)
                .filter(|tx| tx.id() == entry.transaction_id)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "SCHEDULE acceptance differs from body"))?;
            if tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && !tx.inputs.is_empty() {
                visit(body.hash(), SchedulePayload { id: tx.id(), payload: &tx.payload })?;
            }
        }
    }
    Ok(())
}

/// Resolve the funded lifecycle transaction from native acceptance, then
/// verify the full body before reading the signed payload at that index.
fn accepted_publication(
    native: &dyn crate::api::ConsensusApi, carrier: Hash64, accepting: Hash64, transaction: Hash64,
) -> std::io::Result<(u32, Vec<u8>)> {
    use std::io::{Error, ErrorKind};
    let invalid = |message| Error::new(ErrorKind::InvalidData, message);
    if let Some(history) = native.palw_schedule_acceptance(accepting)? {
        let mut rows = history.rows.into_iter().filter(|(block, _, id, _)| *block == carrier && *id == transaction);
        let (_, index, _, payload) = rows.next().ok_or_else(|| invalid("missing retained SCHEDULE publication"))?;
        if rows.next().is_some() { return Err(invalid("ambiguous retained SCHEDULE publication")); }
        return Ok((index, payload));
    }
    let (body, index) = match native.get_block_acceptance_data(accepting) {
        Ok(acceptance) => {
            let mut entries = acceptance.iter().filter(|group| group.block_hash == carrier)
                .flat_map(|group| &group.accepted_transactions).filter(|entry| entry.transaction_id == transaction);
            let index = entries.next().ok_or_else(|| invalid("missing accepted SCHEDULE publication"))?.index_within_block as usize;
            if entries.next().is_some() { return Err(invalid("ambiguous SCHEDULE publication")); }
            (verified_schedule_body(native, carrier)?, index)
        }
        Err(crate::errors::consensus::ConsensusError::MissingData(hash)) if hash == accepting => {
            // A single publication lookup covers at most this one native block.
            let (body, count) = retained_schedule_acceptance(native, accepting, usize::MAX)?;
            if body.hash() != carrier { return Err(invalid("SCHEDULE publication carrier differs from selected parent")); }
            let mut positions = body.transactions.iter().take(count).enumerate().filter(|(_, tx)| tx.id() == transaction);
            let (index, _) = positions.next().ok_or_else(|| invalid("missing accepted SCHEDULE publication"))?;
            if positions.next().is_some() { return Err(invalid("ambiguous SCHEDULE publication")); }
            (body, index)
        }
        Err(error) => return Err(Error::other(error)),
    };
    let tx = body.transactions.get(index).ok_or_else(|| invalid("missing SCHEDULE publication body entry"))?;
    if tx.id() != transaction || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE || tx.inputs.is_empty() {
        return Err(invalid("SCHEDULE publication differs from accepted funded carrier"));
    }
    Ok((index.try_into().map_err(Error::other)?, tx.payload.clone()))
}

impl ScheduleStability {
    fn verified_id(
        &self, native: &dyn crate::api::ConsensusApi, freeze: &ScheduleFreeze, block: Hash64,
        round: Hash64, prepared: &SchedulePreparation<'_>,
    ) -> std::io::Result<Hash64> {
        use std::io::{Error, ErrorKind};
        let prepared = prepared.at_freeze(freeze, block)?;
        if prepared.round_ref() != round.as_byte_slice()
            || prepared.roster_root().map_err(|_| Error::new(ErrorKind::InvalidData, "invalid SCHEDULE roster"))? != freeze.roster.as_bytes() {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE qualification differs from freeze"));
        }
        let id = freeze.tb1_freeze_id(round, &prepared.root(), block);
        self.verify(native, block, id, prepared.roster())?;
        Ok(id)
    }

    /// Custody-side gate, checked before any share packet can leave its holder.
    pub fn release_id(
        &self, native: &dyn crate::api::ConsensusApi, tip: Hash64, state: &crate::palw_state_v2::PalwChainStateV2,
        freeze: &ScheduleFreeze, block: Hash64, suite: Hash64, timing: &ScheduleTimingPlan,
        prepared: &SchedulePreparation<'_>,
    ) -> std::io::Result<Hash64> {
        use std::io::{Error, ErrorKind};
        let round = freeze.tb1_round_ref(suite, timing.commitment()?);
        let blue = native.get_header(tip).map_err(Error::other)?.blue_score;
        if state.last_point().is_none_or(|p| p.block != tip) || !state.has_pending_schedule_freeze(freeze, block)
            || !native.is_chain_ancestor_of(self.accepted_in, tip).map_err(Error::other)?
            || !timing.permits_freeze(native.get_header(block).map_err(Error::other)?.blue_score,
                native.get_header(self.accepted_in).map_err(Error::other)?.blue_score)
            || blue < timing.release_from || timing.deadline_exclusive.saturating_sub(blue) < ScheduleTimingPlan::MIN_RELEASE_SPAN {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE share release outside certified selected window"));
        }
        self.verified_id(native, freeze, block, round, prepared)
    }

    fn verify(
        &self, native: &dyn crate::api::ConsensusApi, freeze_block: Hash64, freeze_id: Hash64,
        roster: crate::palw_tb1::qualification::Tb1Roster<'_>,
    ) -> std::io::Result<()> {
        use crate::palw_tb1::short_freeze;
        use std::io::{Error, ErrorKind};
        let invalid = |message| Error::new(ErrorKind::InvalidData, message);
        if roster.f != 1 || roster.holder_keys.len() != 4 {
            return Err(invalid("SCHEDULE v1 requires the fixed four-seat roster"));
        }
        let prepared_keys = roster.holder_keys.try_into().map_err(|_| invalid("invalid SCHEDULE roster length"))?;
        let predecessor = native.get_selected_parent_hash(self.carrier).map_err(Error::other)?;
        short_freeze::check_selected_depth(native, freeze_block, predecessor)?;
        if self.carrier == self.accepted_in || !native.is_chain_ancestor_of(self.carrier, self.accepted_in).map_err(Error::other)? {
            return Err(invalid("SCHEDULE freeze certificate outside selected history"));
        }
        let (_, payload) = accepted_publication(native, self.carrier, self.accepted_in, self.transaction)?;
        verify_schedule_freeze_packet(prepared_keys, freeze_id, &payload)
    }
}

/// Coordinates resolved from the selected plan and its accepted release batch.
pub struct ScheduleBatch<'a> {
    pub freeze: &'a ScheduleFreeze,
    pub freeze_block: Hash64,
    pub stability: ScheduleStability,
    pub suite: Hash64,
    pub timing: ScheduleTimingPlan,
    pub carrier: Hash64,
    pub batch_tx: Hash64,
    pub accepting: Hash64,
}

/// Reconstructed certificate marker scoped to the template that requested it.
pub struct ScheduleTemplateMarker {
    parent: Hash64,
    blue_score: u64,
    marker: [u8; 64],
}

impl ScheduleTemplateMarker {
    pub fn for_candidate(&self, parent: Hash64, blue_score: u64) -> Option<&[u8; 64]> {
        (self.parent == parent && self.blue_score == blue_score).then_some(&self.marker)
    }
}

impl ScheduleBatch<'_> {
    /// Build the marker against the selected parent of a candidate template.
    /// The producer cannot obtain an authenticated ScheduleSeed from this API.
    pub fn template_marker(
        &self, native: &dyn crate::api::ConsensusApi, template_parent: Hash64, candidate_blue: u64,
        prepared: &SchedulePreparation<'_>, limits: crate::palw_tb1::publication::PublicationLimits,
    ) -> std::io::Result<ScheduleTemplateMarker> {
        let (marker, _) = self.reconstruct(native, template_parent, candidate_blue, prepared, limits)?;
        Ok(ScheduleTemplateMarker { parent: template_parent, blue_score: candidate_blue, marker })
    }

    /// Authenticate the certificate at signing and again on the accepting branch.
    pub fn published_seed(
        &self, native: &dyn crate::api::ConsensusApi, parent: Hash64, signed_anchor: Hash64, certificate_block: Hash64,
        prepared: &SchedulePreparation<'_>, limits: crate::palw_tb1::publication::PublicationLimits,
    ) -> std::io::Result<ScheduleSeed> {
        use std::io::{Error, ErrorKind};
        if certificate_block != parent && !native.is_chain_ancestor_of(certificate_block, parent).map_err(Error::other)? {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE certificate outside reader prefix"));
        }
        if signed_anchor != parent && !native.is_chain_ancestor_of(signed_anchor, parent).map_err(Error::other)? {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE signed anchor outside accepting prefix"));
        }
        if signed_anchor != parent && signed_anchor != certificate_block
            && !native.is_chain_ancestor_of(certificate_block, signed_anchor).map_err(Error::other)? {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE certificate outside signed anchor prefix"));
        }
        let blue = native.get_header(certificate_block).map_err(Error::other)?.blue_score;
        let predecessor = native.get_selected_parent_hash(certificate_block).map_err(Error::other)?;
        let (marker, seed) = self.reconstruct(native, predecessor, blue, prepared, limits)?;
        if !native.palw_coinbase_commits_to(self.freeze.network.as_bytes(), certificate_block, &marker).map_err(Error::other)? {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE certificate commitment missing"));
        }
        Ok(ScheduleSeed { reconstructed: seed, selected_parent: parent, signed_anchor, certificate_block, certificate_id: Hash64::from_bytes(marker) })
    }

    fn reconstruct(
        &self, native: &dyn crate::api::ConsensusApi, template_parent: Hash64, certificate_at: u64,
        prepared: &SchedulePreparation<'_>, limits: crate::palw_tb1::publication::PublicationLimits,
    ) -> std::io::Result<([u8; 64], ReconstructedSeed)> {
        let Self { freeze, freeze_block, stability, suite, timing, carrier, batch_tx, accepting } = *self;
        let stable_block = stability.accepted_in;
        let timing_plan = timing.commitment()?;
        let ScheduleTimingPlan { release_from, deadline_exclusive, .. } = timing;
        use crate::palw_tb1::{
            releases::{Tb1ReleaseContext, Tb1ReleaseCut},
        };
        use std::io::{Error, ErrorKind};
        let invalid = |msg| Error::new(ErrorKind::InvalidData, msg);
        let path = [freeze_block, stable_block, carrier, accepting];
        for blocks in path.windows(2) {
            if blocks[0] == blocks[1] || !native.is_chain_ancestor_of(blocks[0], blocks[1]).map_err(Error::other)? {
                return Err(invalid("SCHEDULE release coordinates are outside the selected prefix"));
            }
        }
        if accepting != template_parent && !native.is_chain_ancestor_of(accepting, template_parent).map_err(Error::other)? {
            return Err(invalid("SCHEDULE batch outside certificate template prefix"));
        }
        let score = |block| native.get_header(block).map(|header| header.blue_score).map_err(Error::other);
        if certificate_at <= score(template_parent)? || !(release_from..deadline_exclusive).contains(&certificate_at) {
            return Err(invalid("SCHEDULE certificate outside its generation window"));
        }
        let closed_at = score(freeze_block)?;
        let stable_at = score(stable_block)?;
        if !timing.permits_freeze(closed_at, stable_at) {
            return Err(invalid("SCHEDULE freeze outside committed Ready and release bounds"));
        }
        let (_, payload) = accepted_publication(native, carrier, accepting, batch_tx)?;
        let carrier_parent = native.get_selected_parent_hash(carrier).map_err(Error::other)?;
        if score(carrier_parent)? < release_from
            || !(release_from..deadline_exclusive).contains(&score(carrier)?) {
            return Err(invalid("invalid SCHEDULE release carrier or publication window"));
        }
        let round = freeze.tb1_round_ref(suite, timing_plan);
        let freeze_id = stability.verified_id(native, freeze, freeze_block, round, prepared)?;
        let prepared = prepared.qualification();
        let qualification = prepared.root();
        let round_bytes = round.as_bytes();
        let context = Tb1ReleaseContext { round_ref: &round_bytes, qual_root: qualification, freeze_id: freeze_id.as_bytes() };
        let cut = Tb1ReleaseCut { context, closed_at, stable_at,
            release_from, deadline_exclusive, certificate_at };
        let accepted_position = score(accepting)?;
        let (marker, bytes) = reconstruct_release(&cut, prepared, &payload, batch_tx, accepted_position, limits)?;
        Ok((marker, ReconstructedSeed { bytes, round, qualification, freeze_id }))
    }
}

fn reconstruct_release(
    cut: &crate::palw_tb1::releases::Tb1ReleaseCut<'_>, prepared: &crate::palw_tb1::qualification::Tb1Qualification<'_>,
    payload: &[u8], batch_tx: Hash64, accepted_position: u64, limits: crate::palw_tb1::publication::PublicationLimits,
) -> std::io::Result<([u8; 64], [u8;32])> {
    use crate::palw_tb1::{publication::certificate_commitment, release_batch_carrier::decode_release_batch, releases::{Tb1ReleaseSet, Tb1SignedRelease}};
    let invalid = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
    let records = decode_release_batch(payload, limits.records, limits.message_bytes)
        .map_err(|_| invalid("invalid SCHEDULE release batch encoding"))?;
    // ScheduleLimits::publication bounds the structural decoder to four
    // rows. Count one signature per holder message before building the
    // release set, including retransmissions and rows it may later drop.
    crate::pq_accounts::auth_limits::rechecks::signatures(records.len())?;
    let releases = records.iter().enumerate().map(|(i, retained)| {
        let signed = retained.view();
        (i, Tb1SignedRelease { row: signed.row, accepted_position, signature: signed.signature.as_slice() })
    }).collect();
    let set = Tb1ReleaseSet::new(cut, prepared, &releases, limits.records, limits.message_bytes)
        .map_err(|_| invalid("invalid SCHEDULE release cut"))?;
    let certificate = set.assemble(limits.matrix_cells).map_err(|_| invalid("incomplete SCHEDULE release quorum"))?;
    let marker = certificate_commitment(batch_tx, &certificate)?;
    let bytes = *set.verify_seed(&certificate).map_err(|_| invalid("invalid SCHEDULE certificate"))?.as_bytes();
    Ok((marker, bytes))
}

impl ScheduleSeed {
    pub(crate) fn allocation_coordinates(&self) -> (Hash64, Hash64) {
        (self.reconstructed.round, self.reconstructed.freeze_id)
    }

    /// Coinbase commitment authenticated on the selected certificate block.
    pub fn certificate_id(&self) -> Hash64 {
        self.certificate_id
    }

    pub fn for_publication(&self, selected_parent: Hash64, signed_anchor: Hash64, freeze: &ScheduleFreeze, block: Hash64, certificate_block: Hash64, certificate_id: Hash64) -> Option<&[u8; 32]> {
        let seed = &self.reconstructed;
        (self.selected_parent == selected_parent && self.signed_anchor == signed_anchor
            && self.certificate_block == certificate_block && self.certificate_id == certificate_id
            && seed.freeze_id == freeze.tb1_freeze_id(seed.round, &seed.qualification, block)).then_some(&seed.bytes)
    }

    #[cfg(test)]
    pub(crate) fn fixture(selected_parent: Hash64, signed_anchor: Hash64, freeze: &ScheduleFreeze, block: Hash64, certificate_block: Hash64, certificate_id: Hash64, bytes: [u8; 32]) -> Self {
        let round = freeze.tb1_round_ref(Hash64::default(), Hash64::default());
        let qualification = [0; 64];
        Self { reconstructed: ReconstructedSeed { bytes, round, qualification, freeze_id: freeze.tb1_freeze_id(round, &qualification, block) }, selected_parent, signed_anchor, certificate_block, certificate_id }
    }
}

/// Identifies the exact signed consumer and use of a frozen credit.
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ScheduledSpend {
    pub work: Hash64,
    pub producer: PalwBondKeyV2,
    pub slot: u64,
    pub schedule_id: Hash64,
    pub signed_anchor: Hash64,
    pub signed_round: u64,
    pub permit_index: u16,
    pub header: [u8; 32],
    pub purpose: ExecPurpose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub enum ExecPurpose { Transactions, Slice }

/// Slots read from the authenticated freeze and publication carriers on the selected branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicationTiming {
    pub freeze_signed_slot: u64,
    pub publication_signed_slot: u64,
    pub publication_clock_slot: u64,
}

impl PublicationTiming {
    pub fn admits(self, first_slot: u64, lead: u64) -> bool {
        self.freeze_signed_slot < self.publication_signed_slot
            && self.publication_signed_slot < first_slot
            && self.publication_signed_slot <= self.publication_clock_slot
            && self.publication_clock_slot.checked_add(lead).is_some_and(|earliest| earliest <= first_slot)
    }
}

/// Implemented by the common TB1 provider using its own certificate type.
/// The implementation must authenticate purpose and roster at the freeze,
/// verify publication in both the signed anchor and accepting selected-parent history,
/// verify the unique schedule ID at the signed coordinates and recompute the assigned
/// spend under the committed allocation policy. An unavailable historical
/// opening must propagate as an error, including during IBD.
pub trait ScheduleAuthority {
    type Publication;
    type Error;
    /// Authenticate the publication and derive the sole TX permit (if any) from
    /// its frozen allocation at the producer's signed template anchor.
    fn verify_assignment(
        &self, parent: Hash64, anchor: Hash64, round: u64, certificate_block: Hash64,
        publication: &Self::Publication, policy: &SchedulePolicy,
    ) -> Result<Option<crate::palw_state_v2::exec_carrier::PlannedPermit>, Self::Error>;
    fn verify_spend(
        &self, selected_parent: Hash64, certificate_block: Hash64,
        publication: &Self::Publication, spend: &ScheduledSpend,
    ) -> Result<VerifiedScheduleSpend, Self::Error>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedScheduleSpend {
    pub timing: PublicationTiming,
    pub schedule_id: Hash64,
    pub freeze: ScheduleFreeze,
    pub selected_parent: Hash64,
    pub certificate_block: Hash64,
    pub freeze_block: Hash64,
    pub certificate_id: Hash64,
    pub seed: ScheduleSeed,
    pub allocation_root: Hash64,
    pub spend: ScheduledSpend,
}

#[derive(Debug)]
pub enum ScheduleSpendError<E> {
    Publication(E),
    Binding,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_round_slot_uses_the_signed_start_before_flooring_for_either_clock() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        for rate_clock in [
            NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: 1_500 },
            NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: 1_500 },
        ] {
            let policy = SchedulePolicy { rate_clock, ..activation.schedule };
            assert_eq!(policy.exec_round_slot(499, 1), None);
            assert_eq!(policy.exec_round_slot(500, 1), Some(0));
            assert_eq!(policy.exec_round_slot(1_499, 1), Some(0));
            assert_eq!(policy.exec_round_slot(1_500, 1), Some(1));
            assert_eq!(policy.exec_round_slot(3_501, 0), Some(2));
        }
    }

    #[test]
    fn exec_round_slot_rejects_timestamp_overflow_before_subtracting_the_origin() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let mut policy = activation.schedule;
        policy.rate_clock = NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: 0 };
        let last = u64::MAX / 1_000;
        assert_eq!(policy.exec_round_slot(0, last), Some(last));
        assert_eq!(policy.exec_round_slot(0, last + 1), None);
        policy.rate_clock = NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: u64::MAX - 999 };
        assert_eq!(policy.exec_round_slot(u64::MAX - 1_000, 1), Some(0));
        assert_eq!(policy.exec_round_slot(u64::MAX - 999, 1), None);
    }

    #[test]
    fn offset_signing_rounds_map_back_to_the_exact_slots_between_control_turns() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy {
            rate_clock: NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: 1_500 },
            exec_slot_mask: !1,
            permit_lifetime_slots: 63,
            ..activation.schedule
        };
        let rounds = policy.signing_rounds(501, 63_999, 64_000, Some(0)).unwrap();
        assert!(rounds.into_iter().map(|round| policy.exec_round_slot(501, round)).eq((1u64..=63).map(Some)));
    }

    #[test]
    fn schedule_history_requires_the_body_committed_at_the_requested_hash() {
        use crate::{api::ConsensusApi, block::Block, config::genesis::PALW_T12_GENESIS, errors::consensus::ConsensusResult};
        struct History(Block);
        impl ConsensusApi for History {
            fn get_block(&self, _: Hash64) -> ConsensusResult<Block> { Ok(self.0.clone()) }
        }
        let block = Block::from(&PALW_T12_GENESIS);
        let hash = block.hash();
        assert!(verified_schedule_body(&History(block.clone()), hash).is_ok());
        let missing = Block::from_arcs(block.header.clone(), Vec::<crate::tx::Transaction>::new());
        assert_eq!(missing.hash(), hash);
        assert!(matches!(verified_schedule_body(&History(missing), hash), Err(e) if e.kind() == std::io::ErrorKind::InvalidData));
        assert!(verified_schedule_body(&History(block), Hash64::default()).is_err());
    }

    #[test]
    fn pruned_schedule_body_requires_an_authenticated_retained_copy() {
        use crate::{api::ConsensusApi, block::Block, config::genesis::PALW_T12_GENESIS,
            errors::consensus::{ConsensusError, ConsensusResult}};

        struct Pruned(Block);
        impl ConsensusApi for Pruned {
            fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> { Err(ConsensusError::BlockNotFound(hash)) }
            fn palw_qf1_source_body(&self, _: Hash64) -> ConsensusResult<Block> { Ok(self.0.clone()) }
        }
        let block = Block::from(&PALW_T12_GENESIS);
        let hash = block.hash();
        let missing_transactions = Block::from_arcs(block.header.clone(), Vec::<crate::tx::Transaction>::new());
        assert!(verified_schedule_body(&Pruned(block), hash).is_ok());
        assert!(matches!(verified_schedule_body(&Pruned(missing_transactions), hash),
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData));
    }

    #[test]
    fn fee_preview_skips_full_ready_and_failed_enrollment_copies_before_selecting_a_sibling() {
        use crate::{
            api::ConsensusApi, block::Block, config::genesis::PALW_T12_GENESIS, errors::consensus::ConsensusResult, header::Header,
            palw_state_v2::exec_carrier::history::{PayloadRow, ScheduleAcceptance},
            palw_tb1::{qualification::{Tb1Ready, Tb1VssEnd}, ready_carrier::encode_ready},
            pq_accounts::auth_limits::{Block as AuthBlock, ReadMark, Scheme, rechecks::signatures, with_source_preparation},
        };
        use std::{io, sync::Arc};
        use crate::{
            palw_tb1::{bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster, vss_public::{VssBroadcast, schedule_dealer_ends, vss_broadcast_message}},
            trusted::ExternalGhostdagData,
        };
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
        struct History(Vec<PayloadRow>, Vec<PayloadRow>);
        impl ConsensusApi for History {
            fn get_header(&self, hash: Hash64) -> ConsensusResult<Arc<Header>> {
                let mut header = (*Block::from(&PALW_T12_GENESIS).header).clone();
                header.hash = hash;
                header.blue_score = [150, 160, 170, 180, 195].into_iter().find(|&b| hash == Hash64::from_u64_word(b)).unwrap();
                Ok(Arc::new(header))
            }
            fn get_selected_parent_hash(&self, hash: Hash64) -> ConsensusResult<Hash64> {
                let score = self.get_header(hash)?.blue_score;
                Ok(Hash64::from_u64_word(if score == 195 { 180 } else { score - 10 }))
            }
            fn get_ghostdag_data(&self, hash: Hash64) -> ConsensusResult<ExternalGhostdagData> {
                let head = self.get_header(hash)?;
                Ok(ExternalGhostdagData {
                    blue_score: head.blue_score, blue_work: head.blue_work, selected_parent: self.get_selected_parent_hash(hash)?,
                    mergeset_blues: Vec::new(), mergeset_reds: Vec::new(), blues_anticone_sizes: Default::default(),
                })
            }
            fn palw_schedule_acceptance(&self, hash: Hash64) -> io::Result<Option<ScheduleAcceptance>> {
                let rows = if hash == Hash64::from_u64_word(195) { self.0.clone() }
                    else if hash == Hash64::from_u64_word(160) { self.1.clone() } else { Vec::new() };
                Ok(Some(ScheduleAcceptance { entries: rows.len() as u64, rows }))
            }
        }
        let (_, plans) = SchedulePlan::two_publication_plans_for_tests();
        let h = Hash64::from_u64_word;
        let mut history = History(Vec::new(), Vec::new());
        let keys = std::array::from_fn(|_| MLDSA87VerificationKey::new([0; 2592]));
        let packet = |plan: &SchedulePlan, dealer, holder| encode_ready(&Tb1Ready {
            round_ref: &plan.round().round_ref().as_bytes(), dealer_slot: dealer, holder_slot: holder,
            position: 195, end: Tb1VssEnd { transcript_root: [3; 64], end_anchor: [4; 64] },
            signature: &[7; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
        }).unwrap();
        for (index, n) in [4, 3].into_iter().enumerate() {
            for d in 0..n {
                for hld in 0..n {
                    let id = history.0.len() as u32;
                    history.0.push((h(7), id, h(100 + u64::from(id)), packet(&plans[index], d, hld)));
                }
            }
        }
        let quote_with = |history: &History, index: usize, blue, attempts, repeat: bool| {
            let mut block = AuthBlock::default();
            let result = with_source_preparation(Some(&mut block), || {
                signatures(1).unwrap(); // opening payer belongs to the earlier operation
                let mark = ReadMark::current().unwrap();
                signatures(attempts).unwrap();
                plans[index].first_child_may_fit(history, h(195), 195, blue, repeat.then_some(mark.since().unwrap()), &keys)
            }).unwrap().unwrap();
            assert_eq!(block.used(), Scheme::MlDsa87.cost().times(1 + attempts as u64).unwrap());
            result
        };
        let quote = |history: &History, index, blue, attempts| quote_with(history, index, blue, attempts, true);
        let coordinates = Tb1BootstrapPlan::coordinates();
        let mut bad = vss_broadcast_message(&plans[0].round().round_ref().as_bytes(), 0, 1, h(150),
            VssBroadcast::Complaint { peer: 2, row_at_peer: coordinates[0], column_at_peer: coordinates[1] });
        bad.extend_from_slice(&[0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN]);
        // Each failed complaint reaches verification again. It cannot spend
        // the opening's payer budget or leak into the sibling round.
        for count in 1..=3u32 {
            history.1.push((h(9), count, h(600 + u64::from(count)), bad.clone()));
            let offered = quote_with(&history, 0, 197, 8, false);
            assert_eq!(offered, count <= 2);
            assert!(quote(&history, 1, 197, 8));
            let mut replay = AuthBlock::default();
            let result = with_source_preparation(Some(&mut replay), || {
                let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
                let mut remaining = plans[0].limits().max_entries as usize;
                let _ = schedule_dealer_ends(&history, h(195), roster, &plans[0].round().round_ref().as_bytes(),
                    [150, 160, 170, 180], plans[0].limits().max_span, &mut remaining).unwrap();
                let _ = signatures(16);
            });
            assert_eq!(result.is_ok(), offered);
            let charged = if offered { u64::from(count) + 16 } else { 0 };
            assert_eq!(replay.used(), Scheme::MlDsa87.cost().times(charged).unwrap());
        }
        history.1.clear();
        assert!(quote_with(&history, 0, 197, 8, false)); // retained enrollment leaves room for all 16
        assert_eq!((0..2).find(|&i| quote(&history, i, 197, 8)), Some(1));
        assert!(!quote(&history, 1, 197, 10));
        history.0.push((h(8), 1, h(501), packet(&plans[1], 1, 1)));
        assert!(quote(&history, 1, 197, 8)); // 8 + 10, not 9 + 10
        history.0.push((h(8), 2, h(502), packet(&plans[1], 1, 1)));
        assert!(!quote(&history, 1, 197, 8));
        history.0.truncate(24); // eight distinct rows for the second plan
        assert!(!quote(&history, 1, 197, 8)); // deadline skipped
        assert!(quote(&history, 1, 196, 8)); // a final Ready is still possible
    }

    #[test]
    fn schedule_phase_scans_share_the_entry_budget_and_verify_acceptance_before_filtering() {
        use crate::{acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
            api::ConsensusApi, block::Block, config::genesis::PALW_T12_GENESIS, errors::consensus::ConsensusResult};
        use std::sync::Arc;
        struct History(Block, AcceptanceData);
        impl ConsensusApi for History {
            fn get_block(&self, _: Hash64) -> ConsensusResult<Block> { Ok(self.0.clone()) }
            fn get_block_acceptance_data(&self, _: Hash64) -> ConsensusResult<Arc<AcceptanceData>> {
                Ok(Arc::new(self.1.clone()))
            }
        }
        let block = Block::from(&PALW_T12_GENESIS);
        let hash = block.hash();
        let entry = AcceptedTxEntry { transaction_id: block.transactions[0].id(), index_within_block: 0 };
        let mut history = History(block, vec![MergesetBlockAcceptanceData { block_hash: hash, accepted_transactions: vec![entry] }]);
        let mut remaining = 1;
        visit_schedule_carriers(&history, hash, &mut remaining, |_| unreachable!("coinbase must never supply a SCHEDULE record")).unwrap();
        assert_eq!(remaining, 0);
        assert!(visit_schedule_carriers(&history, hash, &mut remaining, |_| Ok(())).is_err());
        history.1[0].accepted_transactions[0].index_within_block = u32::MAX;
        remaining = 1;
        assert!(visit_schedule_carriers(&history, hash, &mut remaining, |_| Ok(())).is_err());
    }

    #[test]
    fn pruned_schedule_acceptance_requires_the_committed_set_and_unambiguous_order() {
        use crate::{acceptance_data::AcceptanceData, api::ConsensusApi, block::Block, config::genesis::PALW_T12_GENESIS,
            errors::consensus::{ConsensusError, ConsensusResult}, header::Header};
        use std::sync::Arc;
        struct Pruned { parent: Block, accepting: Header }
        impl ConsensusApi for Pruned {
            fn get_block_acceptance_data(&self, hash: Hash64) -> ConsensusResult<Arc<AcceptanceData>> {
                Err(ConsensusError::MissingData(hash))
            }
            fn get_header(&self, _: Hash64) -> ConsensusResult<Arc<Header>> { Ok(Arc::new(self.accepting.clone())) }
            fn get_selected_parent_hash(&self, _: Hash64) -> ConsensusResult<Hash64> { Ok(self.parent.hash()) }
            fn get_block(&self, _: Hash64) -> ConsensusResult<Block> { Ok(self.parent.clone()) }
        }
        let parent = Block::from(&PALW_T12_GENESIS);
        let mut accepting = (*parent.header).clone();
        accepting.parents_by_level = vec![vec![parent.hash()]].try_into().unwrap();
        let coinbase = parent.transactions[0].id();
        let root = parent.header.accepted_id_merkle_root;
        accepting.accepted_id_merkle_root = crate::merkle::chained_accepted_id_root(root, vec![coinbase]);
        accepting.finalize();
        let mut history = Pruned { parent, accepting };
        let mut remaining = 1;
        visit_schedule_carriers(&history, history.accepting.hash, &mut remaining, |_| unreachable!()).unwrap();
        assert_eq!(remaining, 0);
        assert!(visit_schedule_carriers(&history, history.accepting.hash, &mut remaining, |_| unreachable!()).is_err());
        history.accepting.accepted_id_merkle_root = crate::merkle::chained_accepted_id_root(root, vec![coinbase, Hash64::default()]);
        history.accepting.finalize();
        remaining = 2;
        assert_eq!(visit_schedule_carriers(&history, history.accepting.hash, &mut remaining, |_| unreachable!())
            .unwrap_err().kind(), std::io::ErrorKind::NotFound);

        let mut transactions = vec![history.parent.transactions[0].clone()];
        for index in [2, 1] {
            let mut tx = transactions[0].clone();
            tx.subnetwork_id = crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
            tx.inputs.push(crate::tx::TransactionInput::new(crate::tx::TransactionOutpoint::new(coinbase, index), vec![], 0, 0));
            tx.finalize();
            transactions.push(tx);
        }
        let ids: Vec<_> = transactions.iter().map(|tx| tx.id()).collect();
        let mut parent = (*history.parent.header).clone();
        parent.hash_merkle_root = crate::merkle::calc_hash_merkle_root(transactions.iter());
        parent.finalize();
        history.parent = Block::new(parent, transactions);
        history.accepting.parents_by_level = vec![vec![history.parent.hash()]].try_into().unwrap();
        history.accepting.accepted_id_merkle_root = crate::merkle::chained_accepted_id_root(root, ids.clone());
        history.accepting.finalize();
        remaining = ids.len();
        let mut seen = Vec::new();
        visit_schedule_carriers(&history, history.accepting.hash, &mut remaining, |tx| { seen.push(tx.id()); Ok(()) }).unwrap();
        assert_eq!(seen.as_slice(), &ids[1..]);
        let carrier = history.parent.hash();
        let accepting = history.accepting.hash;
        let (index, payload) = accepted_publication(&history, carrier, accepting, ids[2]).unwrap();
        assert_eq!(payload, history.parent.transactions[index as usize].payload);
        assert_eq!(index, 2);
        assert!(accepted_publication(&history, accepting, accepting, ids[2]).is_err());
        assert!(accepted_publication(&history, carrier, accepting, coinbase).is_err());
        assert_eq!(remaining, 0);

        history.accepting.accepted_id_merkle_root = crate::merkle::chained_accepted_id_root(root, ids[..2].to_vec());
        history.accepting.finalize();
        remaining = ids.len();
        assert!(visit_schedule_carriers(&history, history.accepting.hash, &mut remaining, |_| unreachable!()).is_err());
        assert_eq!(remaining, ids.len());
        assert!(accepted_publication(&history, carrier, history.accepting.hash, ids[1]).is_err());
        history.accepting.parents_by_level = vec![vec![history.parent.hash(), Hash64::from_u64_word(1)]].try_into().unwrap();
        history.accepting.accepted_id_merkle_root = crate::merkle::chained_accepted_id_root(root, ids);
        history.accepting.finalize();
        assert!(visit_schedule_carriers(&history, history.accepting.hash, &mut remaining, |_| unreachable!()).is_err());
    }

    #[test]
    fn schedule_phase_scans_charge_coinbase_and_require_the_body_for_other_entries() {
        use crate::{acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
            api::ConsensusApi, block::Block, config::genesis::PALW_T12_GENESIS, errors::consensus::ConsensusResult};
        use std::sync::Arc;
        struct History(AcceptanceData, std::sync::atomic::AtomicUsize);
        impl ConsensusApi for History {
            fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
                self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Err(crate::errors::consensus::ConsensusError::BlockNotFound(hash))
            }
            fn palw_qf1_source_body(&self, hash: Hash64) -> ConsensusResult<Block> {
                Err(crate::errors::consensus::ConsensusError::BlockNotFound(hash))
            }
            fn get_block_acceptance_data(&self, _: Hash64) -> ConsensusResult<Arc<AcceptanceData>> {
                Ok(Arc::new(self.0.clone()))
            }
        }
        let block = Block::from(&PALW_T12_GENESIS);
        let hash = block.hash();
        let entry = AcceptedTxEntry { transaction_id: block.transactions[0].id(), index_within_block: 0 };
        let mut history = History(vec![MergesetBlockAcceptanceData { block_hash: hash, accepted_transactions: vec![entry] }], 0.into());
        let mut remaining = 1;
        visit_schedule_carriers(&history, hash, &mut remaining, |_| unreachable!("coinbase must never supply a SCHEDULE record")).unwrap();
        assert_eq!(remaining, 0);
        assert!(visit_schedule_carriers(&history, hash, &mut remaining, |_| Ok(())).is_err());
        assert_eq!(history.1.load(std::sync::atomic::Ordering::Relaxed), 0);
        history.0[0].accepted_transactions[0].index_within_block = u32::MAX;
        remaining = 1;
        assert!(visit_schedule_carriers(&history, hash, &mut remaining, |_| Ok(())).is_err());
        assert_eq!(history.1.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn freeze_quorum_skips_a_bad_peer_and_rejects_repeated_seats() {
        use libcrux_ml_dsa::ml_dsa_87;
        let freeze = Hash64::from_bytes([7; 64]);
        let pairs = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let keys = pairs.each_ref().map(|pair| ml_dsa_87::MLDSA87VerificationKey::new(pair.verification_key.as_slice().try_into().unwrap()));
        let votes: [Vec<u8>; 4] = std::array::from_fn(|seat| {
            let signature = ml_dsa_87::sign(&pairs[seat].signing_key, freeze.as_byte_slice(), SCHEDULE_FREEZE_DOMAIN, [0; 32]).unwrap();
            [[seat as u8].as_slice(), signature.as_slice()].concat()
        });
        let mut rows = votes.each_ref().map(|v| Some(v.as_slice()));
        rows[0] = Some(&[]);
        let packet = schedule_freeze_packet(&keys, freeze, rows).unwrap();
        verify_schedule_freeze_packet(&keys, freeze, &packet).unwrap();
        use crate::pq_accounts::auth_limits::{Block as AuthBlock, Scheme, with_source_preparation};
        let mut prefix = AuthBlock::default();
        with_source_preparation(Some(&mut prefix), || verify_schedule_freeze_packet(&keys, freeze, &packet)).unwrap().unwrap();
        assert_eq!(prefix.used(), Scheme::MlDsa87.cost().times(3).unwrap());
        assert!(verify_schedule_freeze_packet(&keys, Hash64::default(), &packet).is_err());
        rows[1] = None;
        assert!(schedule_freeze_packet(&keys, freeze, rows).is_none());
        let mut repeated = packet;
        let start = SCHEDULE_FREEZE_TAG.len() + 64;
        repeated[start..start + votes[2].len()].copy_from_slice(&votes[2]);
        assert!(verify_schedule_freeze_packet(&keys, freeze, &repeated).is_err());
        // Invalid candidates skipped by the search keep their reservation.
        with_source_preparation(Some(&mut prefix), || verify_schedule_freeze_packet(&keys, freeze, &repeated).ok()).unwrap();
        assert_eq!(prefix.used(), Scheme::MlDsa87.cost().times(6).unwrap());
    }

    #[test]
    fn release_window_and_ready_capacity_are_committed_before_vss() {
        let plan = ScheduleTimingPlan { governing_plan: Hash64::from_bytes([1; 64]), resources: Hash64::from_bytes([2; 64]),
            exchange_through: 0, complaints_through: 1, reveals_through: 2, ready_after: 4, ready_through: 6, release_from: 14, deadline_exclusive: 19 };
        let commitment = plan.commitment().unwrap();
        for changed in [ScheduleTimingPlan { ready_after: 3, ..plan }, ScheduleTimingPlan { ready_through: 7, ..plan },
            ScheduleTimingPlan { release_from: 13, ..plan }, ScheduleTimingPlan { deadline_exclusive: 20, ..plan },
            ScheduleTimingPlan { resources: Hash64::default(), ..plan }, ScheduleTimingPlan { governing_plan: Hash64::default(), ..plan }] {
            assert_ne!(commitment, changed.commitment().unwrap());
        }
        assert!(ScheduleTimingPlan { reveals_through: plan.ready_after, ..plan }.commitment().is_err());
        assert_ne!(commitment, ScheduleTimingPlan { reveals_through: 3, ..plan }.commitment().unwrap());
        assert!(ScheduleTimingPlan { release_from: 11, ..plan }.commitment().is_err());
        assert!(ScheduleTimingPlan { release_from: 12, ..plan }.commitment().is_ok());
        assert!(plan.permits_freeze(6, 13));
        assert!(!plan.permits_freeze(5, 13));
        assert!(!plan.permits_freeze(6, 14));
        assert!(!plan.permits_freeze(7, 7));
        assert!(plan.has_freeze_vote_room(11));
        assert!(!plan.has_freeze_vote_room(12));
        assert!(!plan.has_freeze_vote_room(u64::MAX));
        assert!(ScheduleTimingPlan { ready_through: u64::MAX, ..plan }.commitment().is_err());
        assert!(ScheduleTimingPlan { deadline_exclusive: 17, ..plan }.commitment().is_err());
        assert!(ScheduleTimingPlan { deadline_exclusive: 18, ..plan }.commitment().is_ok());
    }

    #[test]
    fn template_marker_is_scoped_to_the_selected_parent_and_candidate_score() {
        let parent = Hash64::from_bytes([1; 64]);
        let candidate = ScheduleTemplateMarker { parent, blue_score: 10, marker: [2; 64] };
        assert_eq!(candidate.for_candidate(parent, 10), Some(&[2; 64]));
        assert!(candidate.for_candidate(Hash64::default(), 10).is_none());
        assert!(candidate.for_candidate(parent, 11).is_none());
    }

    #[test]
    fn schedule_preparation_round_is_known_before_credit_freeze() {
        let id = |byte| Hash64::from_bytes([byte; 64]);
        let round = ScheduleRound {
            network: id(1), suite: id(2), generation: 3, round: 4, roster: id(5), timing_plan: id(6),
        };
        assert_eq!(round.round_ref(), "86bb2004a2fe1a3b7502f647377c9451b9c341484e64aea9a61c16c14c9a9926d082391a7ee4a153d3526c4b08a1e42e30be8dfdfe6b0be88fc5fb8a8d3964fa".parse::<Hash64>().unwrap());
        assert_ne!(ScheduleRound { timing_plan: id(7), ..round }.round_ref(), round.round_ref());
    }
}
