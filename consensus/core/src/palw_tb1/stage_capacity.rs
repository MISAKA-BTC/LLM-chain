//! Common TB1 service reservations. Policy slices are per-purpose, per-phase
//! simultaneous resource ceilings within a TB1-only partition. The owner of
//! the partition must separately preserve the existing Court and ledger lanes.
use super::rebootstrap::RecoveryPlan;
use crate::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeMap, io};

// EXEC, PANEL, ROLE; within each: exchange, complaint, reveal, consistency,
// Ready, freeze, release, certificate/terminal, retained material and journal.
const PHASES: usize = 9;
const DIMENSIONS: usize = 6;
pub(super) const POLICY_BYTES: usize = (1 + 3 * PHASES) * DIMENSIONS * 8 + 2;
pub const RECORD: &[u8] = b"TB1/stage-capacity/v1/";
pub const ACTIVE: &[u8] = b"TB1/stage-capacity-active/v1";
pub const WIRE_BYTES: usize = 64 * 2 + 8 * 2 + 3 * PHASES * (16 + DIMENSIONS * 8);

/// Compute Mass, transient Mass, verifier work, I/O bytes, transport bytes, retained bytes.
/// First five columns are per-block service slices; the last is simultaneous stock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct Resources(pub [u64; DIMENSIONS]);

impl Resources {
    pub fn subtract(self, reserved: Self) -> Option<Self> {
        let mut result = self.0;
        for (available, value) in result.iter_mut().zip(reserved.0) { *available = available.checked_sub(value)?; }
        Some(Self(result))
    }
}

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct Policy {
    pub partition: Resources,
    pub phases: [[Resources; PHASES]; 3],
    pub max_open_assignments: u16,
    /// Selected by the profile hash domain; the historic resource table encoding is unchanged.
    #[borsh(skip)]
    pub short_freeze: bool,
    #[borsh(skip)]
    pub authenticated_handover: bool,
}

/// RFC-0006 testnet-12 initial recovery. The activation cut and base params ID
/// are configured separately after adoption of the public boundary.
pub const TESTNET12_INITIAL_POLICY: Policy = Policy {
    partition: Resources([100_000, 260_000, 16_384, 134_217_728, 4_194_304, 9_437_184]),
    phases: [
        // EXEC
        [
            Resources([0, 0, 128, 1_048_576, 1_048_576, 0]),
            Resources([23_109, 49_596, 128, 1_048_576, 65_536, 0]),
            Resources([23_241, 50_124, 128, 1_048_576, 65_536, 0]),
            Resources([22_973, 49_052, 128, 1_048_576, 65_536, 0]),
            Resources([23_040, 49_320, 128, 1_048_576, 65_536, 0]),
            Resources([18_273, 30_252, 8_192, 67_108_864, 65_536, 0]),
            Resources([38_673, 111_852, 128, 1_048_576, 65_536, 0]),
            Resources([32_478, 87_072, 128, 1_048_576, 65_536, 0]),
            Resources([0, 0, 0, 0, 0, 1_048_576]),
        ],
        // PANEL
        [
            Resources([0, 0, 128, 1_048_576, 1_048_576, 0]),
            Resources([23_109, 49_596, 128, 1_048_576, 65_536, 0]),
            Resources([23_241, 50_124, 128, 1_048_576, 65_536, 0]),
            Resources([22_973, 49_052, 128, 1_048_576, 65_536, 0]),
            Resources([23_040, 49_320, 128, 1_048_576, 65_536, 0]),
            Resources([0, 0, 128, 1_048_576, 65_536, 0]),
            Resources([38_673, 111_852, 128, 1_048_576, 65_536, 0]),
            Resources([32_478, 87_072, 128, 1_048_576, 65_536, 0]),
            Resources([0, 0, 0, 0, 0, 1_048_576]),
        ],
        // ROLE
        [
            Resources([0, 0, 128, 1_048_576, 1_048_576, 0]),
            Resources([23_109, 49_596, 128, 1_048_576, 65_536, 0]),
            Resources([23_241, 50_124, 128, 1_048_576, 65_536, 0]),
            Resources([22_973, 49_052, 128, 1_048_576, 65_536, 0]),
            Resources([23_040, 49_320, 128, 1_048_576, 65_536, 0]),
            Resources([18_437, 30_908, 4_096, 33_554_432, 65_536, 0]),
            Resources([38_673, 111_852, 128, 1_048_576, 65_536, 0]),
            Resources([32_493, 87_132, 4_096, 33_554_432, 65_536, 0]),
            Resources([0, 0, 0, 0, 0, 1_048_576]),
        ],
    ],
    max_open_assignments: 3,
    short_freeze: true,
    authenticated_handover: true,
};

const VSS_ENVELOPE: u64 = 8 + 64 + 64 + 4 + 4 + 1 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN as u64;
const PUBLIC_VSS: [(usize, u64, u64); 4] = [
    (1, 48, VSS_ENVELOPE + 4 + 2 * 66),
    (2, 16, VSS_ENVELOPE + 4 + 4 * 66),
    (3, 16, VSS_ENVELOPE),
    (4, 16, 8 + super::ready_carrier::READY_MESSAGE_BYTES as u64 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN as u64),
];

// Four holder signatures over four dealer shares in one maximum release batch.
const RELEASE_MESSAGE_BYTES: u64 = 4 + 3 * 64 + 4 + 4 + 4 * (4 + 66);
const RELEASE_BATCH_BYTES: u64 = 8 + 4 + 4 * (4 + RELEASE_MESSAGE_BYTES + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN as u64);
const PUBLICATION_REFERENCE_BYTES: u64 = 8 + 2 * 64;
const JOINT_READY_BYTES: u64 = 8 + 64;
// Two retained cuts (round, cut, four optional ends and holder masks) and
// the separate PREPARED row (assignment, ROLE round, marker).
const JOINT_READY_STATE_BYTES: u64 = 3 * 64 + 2 * (2 * 64 + 4 * (1 + 2 * 64) + 4) + 3 * 64;
const ROLE_FREEZE_BYTES: u64 = 8 + 64 + 2 * 64 + 4 * 8 + 4;

impl Policy {
    /// A signature or reconstruction cannot be covered by a zero-work reservation.
    /// The positive weights and per-block budgets still require profile calibration.
    pub(crate) fn reserves_verification_work(&self) -> bool {
        // The joint Ready carrier in EXEC phase 5 rechecks both selected Ready histories.
        self.partition.0[2] > 0 && self.phases[0][5].0[2] > 0 && self.phases.iter().all(|phases| {
            [0, 1, 2, 3, 4, 6, 7].into_iter().all(|phase| phases[phase].0[2] > 0)
        })
    }

    /// Each purpose retains its distinct canonical public VSS records through its evidence window.
    /// ROLE also owns the initial certificate, four key commitments and authority ID.
    pub(crate) fn reserves_public_evidence(&self, max_candidates: u32) -> bool {
        let vss: u64 = PUBLIC_VSS.iter().map(|&(_, count, bytes)| count * bytes).sum();
        let proof = 8 + super::common_rebootstrap::KEY_BOUND_BODY_LEN + 10520 + 1 + 4 * 4628 + 4 + 4 * 64 + 64;
        let common = vss + super::short_freeze::CERTIFICATE_BYTES as u64 + RELEASE_BATCH_BYTES + PUBLICATION_REFERENCE_BYTES;
        // At most one common service conflict filing per seat across the assignment. Include the case
        // reference, acceptance block, transaction ID and length-prefixed signed payload.
        let filings = 4 * (3 * 64 + 4 + super::release_batch_carrier::common_conflict::MAX_PAYLOAD as u64);
        // The accepted freeze stores the complete candidate list; the assignment retains four selected seats.
        let seat = 64 + 64 + 4;
        let freeze_row = 5 * 64 + 1 + 164 + 4 + u64::from(max_candidates) * seat;
        let assignment_row = 4 * 64 + 4 * seat;
        // The four operators share one roster across the three purposes.
        // Each seat has its own binding row and (accepting block, blue score) row.
        let key_rows = 4 * (super::common_keys::BODY_LEN as u64 + 64 + 8);
        let role = key_rows + freeze_row + assignment_row + filings + ROLE_FREEZE_BYTES + super::common_role::handover::authorization::CERTIFICATE_BYTES as u64 + proof as u64;
        // All three evidence windows begin at assignment acceptance. Even one
        // assignment must fit its declared reservations in the shared partition.
        let mut remaining = self.partition.0[5];
        for (stages, extra) in self.phases.iter().zip([JOINT_READY_BYTES + JOINT_READY_STATE_BYTES, 0, role]) {
            let retained = stages[8].0[5];
            if retained < common + extra || retained > remaining {
                return false;
            }
            remaining -= retained;
        }
        true
    }

    pub fn id(&self) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(if self.authenticated_handover { b"MISAKA/TB1/stage-capacity-policy/authenticated-handover/v1".as_slice() }
                              else if self.short_freeze { b"MISAKA/TB1/stage-capacity-policy/short-freeze/v1".as_slice() }
                              else { b"MISAKA/TB1/stage-capacity-policy/v1".as_slice() })
                .chain_update(borsh::to_vec(self).expect("fixed TB1 capacity profile"))
                .finalize()
                .into(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Window {
    start: u64,
    end: u64,
    resources: Resources,
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Reservation {
    pub assignment: Hash64,
    pub policy: Hash64,
    pub accepted_blue: u64,
    pub accepted_daa: u64,
    windows: [[Window; PHASES]; 3],
}

impl Reservation {
    pub fn id(&self) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/TB1/stage-reservation/v1")
                .chain_update(borsh::to_vec(self).expect("fixed TB1 reservation"))
                .finalize()
                .into(),
        )
    }

    pub fn purpose_commitment(&self, purpose: super::rebootstrap::RecoveryPurpose) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/TB1/stage-reservation-purpose/v1")
                .chain_update(self.id().as_byte_slice())
                .chain_update(purpose.ordinal().to_le_bytes())
                .finalize()
                .into(),
        )
    }

    /// Necessary lower bounds for the public carriers of one four-seat VSS
    /// exchange. A selected blue score can contain at most one selected block.
    /// Scores may skip; this check cannot guarantee delivery by the deadline.
    fn admits_public_carriers(&self, params: &Params, partition: Resources, reserve_transport: bool) -> bool {
        use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
        let native = NativeCarriageMassParamsV22::from_consensus_params(params);
        if partition.0[..2].iter().any(|&limit| limit > native.max_block_mass) {
            return false;
        }
        let envelope = super::winner_capacity::funded_control_envelope();
        let publication = [(6, 1, RELEASE_BATCH_BYTES), (7, 1, PUBLICATION_REFERENCE_BYTES)];
        for (phase, count, payload) in PUBLIC_VSS.into_iter().chain(publication) {
            let Ok(mass) = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..envelope })
                else { return false };
            for purpose in &self.windows {
                let window = &purpose[phase];
                let per_block = (window.resources.0[0] / mass.compute_mass.max(1))
                    .min(window.resources.0[1] / mass.transient_mass.max(1));
                let per_block = if reserve_transport { per_block.min(window.resources.0[4] / payload) } else { per_block };
                // Release and certificate each require one indivisible carrier.
                // Do not convert DAA windows to a count of selected blocks.
                if per_block == 0 || (phase <= 4 && count.div_ceil(per_block) > window.end - window.start) {
                    return false;
                }
            }
        }
        // The joint Ready receipt occupies the EXEC freeze slice after both
        // Ready cuts. The independent ROLE freeze carries the roster terms.
        // Each transaction needs its entire Mass in one block of its own slice.
        for (purpose, payload) in [(super::rebootstrap::RecoveryPurpose::Exec, JOINT_READY_BYTES),
                                   (super::rebootstrap::RecoveryPurpose::Role, ROLE_FREEZE_BYTES)] {
            let Ok(mass) = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..envelope })
                else { return false };
            let slice = self.windows[purpose.ordinal() as usize][5].resources;
            if mass.compute_mass > slice.0[0] || mass.transient_mass > slice.0[1] || (reserve_transport && payload > slice.0[4]) {
                return false;
            }
        }
        true
    }

    /// The vote carrier is accepted after close and before release shares.
    /// Phase 5 ends at close. Phase 7 covers certificates in the signed DAA window.
    fn admits_short_freeze(&self, params: &Params) -> bool {
        use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
        let payload = super::short_freeze::CERTIFICATE_BYTES as u64;
        let envelope = NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..super::winner_capacity::funded_control_envelope() };
        let Ok(mass) = NativeCarriageMassParamsV22::from_consensus_params(params).non_contextual_envelope(&envelope) else {
            return false;
        };
        self.windows.iter().all(|purpose| {
            let slice = purpose[7].resources.0;
            mass.compute_mass <= slice[0] && mass.transient_mass <= slice[1] && payload <= slice[4]
        })
    }

    fn admits_handover(&self, params: &Params) -> bool {
        use super::common_role::handover::authorization::CERTIFICATE_BYTES;
        use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
        let payload = CERTIFICATE_BYTES as u64;
        let role = &self.windows[2];
        let slice = role[7].resources.0;
        let envelope = NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..super::winner_capacity::funded_control_envelope() };
        let Ok(mass) = NativeCarriageMassParamsV22::from_consensus_params(params).non_contextual_envelope(&envelope) else {
            return false;
        };
        mass.compute_mass <= slice[0] && mass.transient_mass <= slice[1] && payload <= slice[4]
    }

    fn make(policy: &Policy, assignment: Hash64, plan: &RecoveryPlan, blue: u64, daa: u64, evidence_end: u64) -> Option<Self> {
        let blank = Window { start: 0, end: 0, resources: Resources([0; DIMENSIONS]) };
        let mut windows = [[blank; PHASES]; 3];
        for (p, round) in plan.rounds.iter().enumerate() {
            let cuts = round.vss_and_freeze_blue;
            if blue >= cuts[0]
                || cuts.windows(2).any(|w| w[0] >= w[1])
                || daa >= round.release_from_daa
                || round.release_from_daa >= round.deadline_exclusive_daa
                || round.deadline_exclusive_daa > evidence_end
            {
                return None;
            }
            for (phase, row) in windows[p].iter_mut().enumerate() {
                let (start, end) = match phase {
                    0 => (blue, cuts[0].checked_add(1)?),
                    1..=4 => (cuts[phase - 1].checked_add(1)?, cuts[phase].checked_add(1)?),
                    // The interval between Ready and freeze also carries the joint preparation control.
                    5 => (cuts[4].checked_add(1)?, cuts[5].checked_add(1)?),
                    6 | 7 => (round.release_from_daa, round.deadline_exclusive_daa),
                    8 => (daa, evidence_end),
                    _ => unreachable!(),
                };
                let resources = policy.phases[p][phase];
                if resources.0.iter().all(|&n| n == 0) || (phase == 8 && resources.0[5] == 0) {
                    return None;
                }
                *row = Window { start, end, resources };
            }
        }
        Some(Self { policy: policy.id(), assignment, accepted_blue: blue, accepted_daa: daa, windows })
    }
}

type Delta = [i128; DIMENSIONS];

fn add_window(events: &mut BTreeMap<u64, Delta>, row: &Window, now: u64, hold: bool) {
    let start = row.start.max(now);
    if !hold && start >= row.end {
        return;
    }
    for (i, &value) in row.resources.0.iter().enumerate() {
        events.entry(start).or_default()[i] += i128::from(value);
        if !hold {
            events.entry(row.end).or_default()[i] -= i128::from(value);
        }
    }
}

fn peak(events: BTreeMap<u64, Delta>) -> Delta {
    let mut running = [0; DIMENSIONS];
    let mut peaks = running;
    for event in events.values() {
        for i in 0..DIMENSIONS {
            running[i] += event[i];
            peaks[i] = peaks[i].max(running[i]);
        }
    }
    peaks
}

struct Calendar {
    blue: BTreeMap<u64, Delta>,
    daa: BTreeMap<u64, Delta>,
}

impl Calendar {
    fn add(&mut self, reservation: &Reservation, blue: u64, daa: u64, pending_case: bool) -> bool {
        let mut live = false;
        for stages in &reservation.windows {
            for (phase, row) in stages.iter().enumerate() {
                let (axis, now) = if phase < 6 { (&mut self.blue, blue) } else { (&mut self.daa, daa) };
                let hold = phase == 8 && pending_case;
                if row.end > now || hold {
                    add_window(axis, row, now, hold);
                    live = true;
                }
            }
        }
        live
    }

    fn peaks(self) -> Delta {
        let blue = peak(self.blue);
        let daa = peak(self.daa);
        std::array::from_fn(|i| blue[i] + daa[i])
    }

    fn fits(self, partition: Resources) -> bool {
        self.peaks().into_iter().zip(partition.0).all(|(used, cap)| used <= i128::from(cap))
    }
}

/// Inclusive conservative bounds for one future selected position. These
/// bounds must come from an adopted policy; a blue score is not an ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SelectedPositionBounds {
    pub blue_min: u64,
    pub blue_max: u64,
    pub daa_min: u64,
    pub daa_max: u64,
}

fn range_upper_bound(
    rows: &[(Reservation, bool)], bounds: SelectedPositionBounds,
) -> io::Result<Resources> {
    if bounds.blue_min > bounds.blue_max || bounds.daa_min > bounds.daa_max {
        return Err(io::Error::other("invalid TB1 selected-position bounds"));
    }
    let mut total = [0u64; DIMENSIONS];
    for (reservation, pending_case) in rows {
        for stages in &reservation.windows {
            for (phase, row) in stages.iter().enumerate() {
                let (min, max) = if phase < 6 { (bounds.blue_min, bounds.blue_max) } else { (bounds.daa_min, bounds.daa_max) };
                let held = phase == 8 && *pending_case;
                if row.start <= max && (held || row.end > min) {
                    for (sum, amount) in total.iter_mut().zip(row.resources.0) {
                        *sum = sum.checked_add(amount).ok_or_else(|| io::Error::other("TB1 range capacity overflow"))?;
                    }
                }
            }
        }
    }
    Ok(Resources(total))
}

/// Upper bounds selected TB1 obligations for each candidate position, without
/// correlating blue and DAA clocks or discounting simultaneously possible
/// phases. The supplied bounds must be justified by the caller's policy.
pub(crate) fn selected_position_upper_bounds(
    state: &PalwChainStateV2, positions: &[SelectedPositionBounds],
) -> io::Result<Vec<Resources>> {
    if positions.len() > 16_384 { return Err(io::Error::other("too many TB1 position bounds")); }
    let point = state.last_point().ok_or_else(|| io::Error::other("missing selected TB1 capacity point"))?;
    if positions.iter().any(|p| p.blue_min < point.blue_score || p.daa_min < point.daa_score) {
        return Err(io::Error::other("TB1 position before selected state"));
    }
    let ids = state.tb1_open_stage_assignments()?;
    if ids.len() > usize::from(u16::MAX) || ids.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(io::Error::other("invalid active TB1 reservation index"));
    }
    if ids.len().checked_mul(positions.len()).is_none_or(|work| work > 65_536) {
        return Err(io::Error::other("TB1 position calculation too large"));
    }
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        let row = state.tb1_stage_reservation(id)?.ok_or_else(|| io::Error::other("missing active TB1 reservation"))?;
        if row.assignment != id { return Err(io::Error::other("invalid TB1 reservation identity")); }
        rows.push((row, state.tb1_stage_has_open_case(id)));
    }
    positions.iter().map(|&bounds| range_upper_bound(&rows, bounds)).collect()
}

/// Preserve all remaining blue-clock service, without estimating a blue/DAA
/// conversion. Within each clock, half-open disjoint phases use different blocks.
pub(crate) fn future_mass_peak(
    state: &PalwChainStateV2, blue: u64, daa: u64, proposed: Option<&Reservation>,
) -> io::Result<[u64; 2]> {
    let mut calendar = Calendar { blue: BTreeMap::new(), daa: BTreeMap::new() };
    let ids = state.tb1_open_stage_assignments()?;
    if ids.len() > usize::from(u16::MAX) || ids.windows(2).any(|ids| ids[0] >= ids[1]) {
        return Err(io::Error::other("invalid active TB1 reservation index"));
    }
    for id in ids {
        let row = state.tb1_stage_reservation(id)?.ok_or_else(|| io::Error::other("missing active TB1 reservation"))?;
        if row.assignment != id || proposed.is_some_and(|r| r.assignment == id) {
            return Err(io::Error::other("invalid or duplicate TB1 calendar identity"));
        }
        calendar.add(&row, blue, daa, state.tb1_stage_has_open_case(id));
    }
    if let Some(row) = proposed { calendar.add(row, blue, daa, false); }
    let peak = calendar.peaks();
    Ok([peak[0].try_into().map_err(io::Error::other)?, peak[1].try_into().map_err(io::Error::other)?])
}

/// Check the old selected duties before using the new SCHEDULE partition. A
/// cut may occur while older reservations still occupy some of its capacity.
pub(crate) fn existing_duties_fit(state: &PalwChainStateV2, remaining: Resources) -> io::Result<bool> {
    let point = state.last_point().ok_or_else(|| io::Error::other("missing selected TB1 capacity point"))?;
    let mut calendar = Calendar { blue: BTreeMap::new(), daa: BTreeMap::new() };
    let active = state.tb1_open_stage_assignments()?;
    if active.len() > usize::from(u16::MAX) || active.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(io::Error::other("invalid active TB1 capacity index"));
    }
    for id in active {
        let row = state.tb1_stage_reservation(id)?.ok_or_else(|| io::Error::other("missing selected TB1 capacity row"))?;
        if row.assignment != id { return Err(io::Error::other("selected TB1 capacity identity differs")); }
        calendar.add(&row, point.blue_score, point.daa_score, state.tb1_stage_has_open_case(id));
    }
    Ok(calendar.fits(remaining))
}

/// Only the native policy and the already checked public plan are inputs.
/// A duplicate assignment is never a new reservation. History I/O errors
/// are returned to the node separately from an ordinary capacity refusal.
#[derive(Clone)]
pub struct Allocation {
    pub(crate) reservation: Reservation,
    pub(crate) prior: Vec<Hash64>,
    pub(crate) next: Vec<Hash64>,
}

impl Allocation {
    pub fn check(
        params: &Params,
        state: &PalwChainStateV2,
        assignment: Hash64,
        plan: &RecoveryPlan,
        blue: u64,
        daa: u64,
        evidence_end: u64,
    ) -> io::Result<Option<Self>> {
        let Some(policy) = params.palw_tb1_stage_capacity_policy() else { return Ok(None) };
        if (policy.authenticated_handover && (!policy.short_freeze || !policy.reserves_verification_work() || !policy.reserves_public_evidence(4))) || state.tb1_stage_reservation(assignment)?.is_some() {
            return Ok(None);
        }
        let Some(reservation) = Reservation::make(policy, assignment, plan, blue, daa, evidence_end) else { return Ok(None) };
        if !reservation.admits_public_carriers(params, policy.partition, policy.authenticated_handover) || (policy.short_freeze && !reservation.admits_short_freeze(params)) { return Ok(None); }
        if policy.authenticated_handover && !reservation.admits_handover(params) { return Ok(None); }
        let mut calendar = Calendar { blue: BTreeMap::new(), daa: BTreeMap::new() };
        let prior = state.tb1_open_stage_assignments()?;
        if prior.windows(2).any(|w| w[0] >= w[1]) || prior.len() > usize::from(u16::MAX) {
            return Err(io::Error::other("invalid TB1 reservation index"));
        }
        let mut next = Vec::new();
        for &id in &prior {
            let old = state.tb1_stage_reservation(id)?.ok_or_else(|| io::Error::other("missing indexed TB1 reservation"))?;
            if old.assignment != id {
                return Err(io::Error::other("TB1 reservation identity differs"));
            }
            if calendar.add(&old, blue, daa, state.tb1_stage_has_open_case(id)) {
                next.push(id);
            }
        }
        let Err(insert) = next.binary_search(&assignment) else { return Ok(None) };
        next.insert(insert, assignment);
        calendar.add(&reservation, blue, daa, false);
        let partition = if let Some(schedule) = params.palw_winner_schedule_policy() {
            let Some(remaining) = policy.partition.subtract(schedule.schedule_partition) else { return Ok(None) };
            remaining
        } else { policy.partition };
        if let Some(shared_mass) = params.palw_shared_winner_mass_at(daa) {
            let peak = calendar.peaks();
            let capacity = params.palw_winner_service_capacity_at(daa).ok_or_else(|| io::Error::other("missing shared Court capacity"))?;
            let used = [peak[0].try_into().map_err(io::Error::other)?, peak[1].try_into().map_err(io::Error::other)?];
            if !(0..DIMENSIONS).all(|i| peak[i] <= i128::from(partition.0[i]))
                || !state.tb1_mass_fits_winners(daa, capacity, shared_mass, used).map_err(io::Error::other)? { return Ok(None); }
        } else if !calendar.fits(partition) { return Ok(None); }
        Ok((next.len() <= usize::from(policy.max_open_assignments)).then_some(Self {
            reservation,
            prior,
            next,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::rebootstrap::{RecoveryPurpose, RecoveryRound};
    use super::*;

    fn example() -> Reservation {
        let round = RecoveryRound {
            vss_and_freeze_blue: [10, 11, 12, 13, 14, 17],
            release_from_daa: 20,
            deadline_exclusive_daa: 26,
            freeze_policy: Hash64::default(),
        };
        let plan =
            RecoveryPlan { suite: Hash64::default(), roster: Hash64::default(), rounds: std::array::from_fn(|_| round.clone()) };
        let policy = Policy {
            partition: Resources([100; DIMENSIONS]),
            phases: [[Resources([1; DIMENSIONS]); PHASES]; 3],
            max_open_assignments: 2,
            short_freeze: false,
            authenticated_handover: false,
        };
        Reservation::make(&policy, Hash64::default(), &plan, 9, 10, 30).unwrap()
    }

    #[test]
    fn ready_records_must_fit_as_whole_carriers_on_the_signed_blue_clock() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let cap = Resources([params.max_block_mass; DIMENSIONS]);
        let mut plan = example();
        for phases in &mut plan.windows {
            for window in phases.iter_mut() {
                window.resources = cap;
                window.end = window.start + 64;
            }
        }
        assert!(plan.admits_public_carriers(params, cap, false));
        let ready = &mut plan.windows[0][4];
        ready.resources.0[1] = 49_320; // 29,964 + 4 * 4,839 = one Ready.
        ready.end = ready.start + 15;
        assert!(!plan.admits_public_carriers(params, cap, false));
        plan.windows[0][4].end += 1;
        assert!(plan.admits_public_carriers(params, cap, false));
        plan.windows[0][4].resources.0[1] -= 1;
        assert!(!plan.admits_public_carriers(params, cap, false));
    }

    #[test]
    fn control_carriers_fit_their_own_freeze_slice() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let cap = Resources([params.max_block_mass; DIMENSIONS]);
        let mut reservation = example();
        for window in reservation.windows.iter_mut().flatten() {
            window.resources = cap;
            window.end = window.start + 64;
        }
        for (purpose, bytes) in [(RecoveryPurpose::Exec, 72), (RecoveryPurpose::Role, 236)] {
            let index = purpose.ordinal() as usize;
            let required = 29_964 + 4 * bytes;
            reservation.windows[index][5].resources.0[1] = required - 1;
            assert!(!reservation.admits_public_carriers(params, cap, false));
            reservation.windows[index][5].resources.0[1] = required;
            assert!(reservation.admits_public_carriers(params, cap, false));
        }
    }

    #[test]
    fn handover_profile_reserves_wire_bytes_for_each_complete_public_carrier() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let cap = Resources([params.max_block_mass; DIMENSIONS]);
        let mut reservation = example();
        for window in reservation.windows.iter_mut().flatten() {
            window.resources = cap;
            window.end = window.start + 64;
        }
        // Eight blue scores for 16 Ready records need two complete payloads per block.
        let ready = &mut reservation.windows[1][4];
        ready.end = ready.start + 8;
        ready.resources.0[4] = 2 * 4839;
        assert!(reservation.admits_public_carriers(params, cap, true));
        reservation.windows[1][4].resources.0[4] -= 1;
        assert!(!reservation.admits_public_carriers(params, cap, true));
        assert!(reservation.admits_public_carriers(params, cap, false));
        reservation.windows[1][4].resources = cap;
        reservation.windows[2][5].resources.0[4] = 235;
        assert!(!reservation.admits_public_carriers(params, cap, true));
    }

    #[test]
    fn short_freeze_needs_a_whole_post_close_certificate_in_each_purpose() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let mut reservation = example();
        let required = [32_478, 87_072, 0, 0, 14_277, 0];
        for stages in &mut reservation.windows {
            stages[7].resources = Resources(required);
        }
        assert!(reservation.admits_short_freeze(params));
        for purpose in 0..3 {
            for dimension in [0, 1, 4] {
                reservation.windows[purpose][7].resources.0[dimension] -= 1;
                assert!(!reservation.admits_short_freeze(params));
                reservation.windows[purpose][7].resources.0[dimension] += 1;
            }
        }
    }

    #[test]
    fn half_open_boundaries_and_independent_clocks() {
        let row = |start, end| Window { start, end, resources: Resources([5; DIMENSIONS]) };
        let mut calendar = Calendar { blue: BTreeMap::new(), daa: BTreeMap::new() };
        add_window(&mut calendar.blue, &row(10, 13), 0, false);
        add_window(&mut calendar.blue, &row(13, 16), 0, false);
        add_window(&mut calendar.daa, &row(200, 220), 0, false);
        assert!(!calendar.fits(Resources([9; DIMENSIONS])));
        let mut events = BTreeMap::new();
        add_window(&mut events, &row(10, 13), 0, false);
        add_window(&mut events, &row(13, 16), 0, false);
        assert_eq!(peak(events), [5; DIMENSIONS]);
        let mut events = BTreeMap::new();
        add_window(&mut events, &row(10, 14), 0, false);
        add_window(&mut events, &row(13, 16), 0, false);
        assert_eq!(peak(events), [10; DIMENSIONS]);
    }

    #[test]
    fn unresolved_duty_retains_stock_and_wire_is_fixed_width() {
        let reservation = example();
        assert_eq!(borsh::to_vec(&reservation).unwrap().len(), WIRE_BYTES);
        assert_ne!(reservation.purpose_commitment(RecoveryPurpose::Exec), reservation.purpose_commitment(RecoveryPurpose::Panel));
        let mut calendar = Calendar { blue: BTreeMap::new(), daa: BTreeMap::new() };
        assert!(!calendar.add(&reservation, 40, 40, false));
        assert!(calendar.add(&reservation, 40, 40, true));
        assert_eq!(peak(calendar.daa), [3; DIMENSIONS]);
    }
}

#[cfg(test)]
mod joint_ready_storage_tests {
    use super::*;
    use crate::palw_tb1::vss_public::successor_ready::{JointReadyReceipt, RetainedReadyCut};

    #[test]
    fn reserve_both_encoded_rows_when_all_dealers_are_ready() {
        let hash = Hash64::from_u64_word(1);
        let cut = RetainedReadyCut { round: hash, cut: hash, ends: [Some((hash, hash)); 4], holder_masks: [15; 4] };
        let receipt = JointReadyReceipt { block: hash, parent: hash, plan: hash, rounds: [cut.clone(), cut] };
        let rows = borsh::to_vec(&receipt).unwrap().len() + borsh::to_vec(&[hash; 3]).unwrap().len();
        assert_eq!(rows as u64, JOINT_READY_STATE_BYTES);
    }
}
