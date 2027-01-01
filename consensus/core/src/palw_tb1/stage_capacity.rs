//! Common TB1 service reservations. Policy slices are per-purpose, per-phase
//! simultaneous resource ceilings within a TB1-only partition. The owner of
//! the partition must separately preserve the existing Court and ledger lanes.
use super::{
    rebootstrap::{RecoveryPlan, RecoveryPurpose},
    split_windows::{Service, SplitWindows, exec_original_can_precede_panel},
};
use crate::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{collections::BTreeMap, io};

mod initial_scope;
mod start_carrier;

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
    /// The Original observation and inclusion bound is signed in the policy domain.
    #[borsh(skip)]
    pub original_window: bool,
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
    original_window: false,
};

/// Authenticated native rates of the isolated original-window contract.
pub(crate) const ORIGINAL_WINDOW_POLICY: Policy = Policy {original_window:true,..TESTNET12_INITIAL_POLICY};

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

/// Necessary minima from the existing four-seat native VSS formats. The
/// isolated GC2 policy supplies calibrated resource prices above these floors.
pub(crate) fn gc2_dealer_carrier_minima() -> [(u16, u64, u64); 7] {
    [
        (PUBLIC_VSS[0].1 as u16, PUBLIC_VSS[0].2, 1),
        (PUBLIC_VSS[1].1 as u16, PUBLIC_VSS[1].2, 1),
        (PUBLIC_VSS[2].1 as u16, PUBLIC_VSS[2].2, 1),
        (PUBLIC_VSS[3].1 as u16, PUBLIC_VSS[3].2, 1),
        (1, 64, 1),
        (1, RELEASE_BATCH_BYTES, 4),
        (1, PUBLICATION_REFERENCE_BYTES, 4),
    ]
}
// Two retained cuts (round, cut, four optional ends and holder masks) and
// the separate PREPARED row (assignment, ROLE round, marker).
const JOINT_READY_STATE_BYTES: u64 = 3 * 64 + 2 * (2 * 64 + 4 * (1 + 2 * 64) + 4) + 3 * 64;
pub const COMMON_ROLE_RELEASE_V2_BYTES: u64 = 207;
const ROLE_FREEZE_BYTES: u64 = 8 + 64 + 2 * 64 + 4 * 8 + 4;

impl Policy {
    /// Exact per-edge reservation for the four public VSS phases and close.
    /// Phase zero (private exchange) and retained material stay on the original
    /// calendar. PANEL's joint control is charged once, to EXEC.
    pub fn successor_demand(
        &self, params: &Params, purpose: RecoveryPurpose, rates: [u64; 4],
    ) -> Option<[[u64; 9]; 5]> {
        use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
        let native = NativeCarriageMassParamsV22::from_consensus_params(params);
        let envelope = super::winner_capacity::funded_control_envelope();
        let stages = &self.phases[purpose.ordinal() as usize];
        let close = match purpose {
            RecoveryPurpose::Exec => JOINT_READY_BYTES,
            RecoveryPurpose::Role => ROLE_FREEZE_BYTES,
            RecoveryPurpose::Panel => 0,
        };
        let mut demand = [[0; 9]; 5];
        for (phase, _, payload) in PUBLIC_VSS.into_iter().chain([(5, 1, close)]) {
            let [compute, transient, work, io, transport, stock] = stages[phase].0;
            let count = if phase == 5 { 1 } else { rates[phase - 1] };
            if count == 0 || work < count || transport < payload.checked_mul(count)? {
                return None;
            }
            let bytes = if payload == 0 {
                0
            } else {
                let mass = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 {
                    max_payload_bytes: payload, ..envelope
                }).ok()?;
                let total = mass.transient_mass.checked_mul(count)?;
                if mass.compute_mass.checked_mul(count)? > compute || total > transient {
                    return None;
                }
                total.checked_div(native.transient_byte_to_mass_factor)?
            };
            // The generic funded envelope quotes only non-contextual mass.
            // Reserve the phase's contextual ceiling once across its carriers;
            // actual input and change still require validation at inclusion.
            let storage = if payload == 0 { 0 } else { compute.max(transient) };
            if storage > native.max_block_mass { return None; }
            demand[phase - 1] = [u64::from(phase == 5), bytes, compute, transient, storage, work, io, transport, stock];
        }
        Some(demand)
    }

    /// A common Blue shift can never repair a VSS slice too short for its carriers.
    /// Check the signed relative widths before a generation profile can be installed.
    pub(crate) fn fits_generation_vss(&self, params: &Params, cuts: &[[u64; 6]; 3]) -> bool {
        use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
        let native = NativeCarriageMassParamsV22::from_consensus_params(params);
        let envelope = super::winner_capacity::funded_control_envelope();
        for (phase, count, payload) in PUBLIC_VSS {
            let Ok(mass) = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..envelope })
                else { return false };
            for (purpose, boundaries) in self.phases.iter().zip(cuts) {
                let slice = purpose[phase].0;
                let slots = (slice[0] / mass.compute_mass.max(1))
                    .min(slice[1] / mass.transient_mass.max(1))
                    .min(slice[4] / payload);
                if slots == 0 || count.div_ceil(slots) > boundaries[phase].saturating_sub(boundaries[phase - 1]) {
                    return false;
                }
            }
        }
        true
    }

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
        self.reserves_public_evidence_with_role_rows(max_candidates, 0)
    }

    /// New opt-in consent is stored in the predecessor's already funded ROLE
    /// evidence reserve. Each of four seats owns one encoded aux row: table,
    /// key length, 8-byte prefix, assignment, seat, value length and digest.
    pub(crate) fn reserves_split_consents(&self, max_candidates: u32) -> bool {
        const FOUR_CONSENT_ROWS: u64 = 4 * (1 + 4 + 8 + 64 + 1 + 4 + 64);
        self.reserves_public_evidence_with_role_rows(max_candidates, FOUR_CONSENT_ROWS)
    }

    const SCHEDULE_ROWS: u64 = 4 * (1 + 4 + 8 + 64 + 1 + 4 + 64)
        + 1 + 4 + 8 + 64 + 4 + super::split_contract::default_schedule::PROPOSAL_BYTES as u64;

    pub(crate) fn reserves_schedule_consents(&self, max_candidates: u32) -> bool {
        self.reserves_public_evidence_with_role_rows(max_candidates, Self::SCHEDULE_ROWS)
    }

    /// Keep the original reservation size. A prospective assignment has to fit
    /// the release index in addition to every retained row its policy allows.
    pub(crate) fn reserves_common_role_release_v2(&self, max_candidates: u32, has_gc2: bool) -> bool {
        // Public GC2 can fund split schedules on the original testnet table
        // even when its isolated original_window flag is false.
        let extra_role = if self.original_window || has_gc2 { Self::SCHEDULE_ROWS } else { 0 };
        self.reserves_public_evidence_with_role_rows(max_candidates, extra_role + COMMON_ROLE_RELEASE_V2_BYTES)
    }

    #[cfg(test)]
    pub(crate) fn reserves_generation(&self, max_candidates: u32, indexed: bool) -> bool {
        self.reserves_generation_with_restart(max_candidates, indexed, false)
    }

    pub(crate) fn reserves_generation_with_restart(&self, max_candidates: u32, indexed: bool, restart: bool) -> bool {
        self.reserves_generation_booking(max_candidates, indexed, restart, 0)
    }

    /// Include the complete framed booking, including carried duties, once.
    pub(crate) fn reserves_generation_booking(&self, max_candidates: u32, indexed: bool, restart: bool, booking: u64) -> bool {
        let receipt = if restart { 1 + 4 + 8 + 64 + 4 + super::common_role::handover::restart::ledger::BYTES as u64 } else { 0 };
        let row = 1 + 4 + 8 + 64 + 4 + super::common_role::handover::generation::BYTES as u64;
        let index = if indexed { COMMON_ROLE_RELEASE_V2_BYTES } else { 0 };
        let Some(extra) = booking.checked_add(row + index + receipt) else { return false };
        self.reserves_public_evidence_with_role_rows(max_candidates, extra)
    }

    fn reserves_public_evidence_with_role_rows(&self, max_candidates: u32, extra_role: u64) -> bool {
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
        let base = key_rows + freeze_row + assignment_row + filings + ROLE_FREEZE_BYTES + super::common_role::handover::authorization::CERTIFICATE_BYTES as u64 + proof as u64;
        let Some(role) = base.checked_add(extra_role) else { return false };
        // All three evidence windows begin at assignment acceptance. Even one
        // assignment must fit its declared reservations in the shared partition.
        let mut remaining = self.partition.0[5];
        for (stages, extra) in self.phases.iter().zip([JOINT_READY_BYTES + JOINT_READY_STATE_BYTES, 0, role]) {
            let retained = stages[8].0[5];
            if common.checked_add(extra).is_none_or(|required| retained < required) || retained > remaining {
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
                .chain_update(if self.original_window { b"MISAKA/TB1/stage-capacity-policy/authenticated-original/v1".as_slice() }
                              else if self.authenticated_handover { b"MISAKA/TB1/stage-capacity-policy/authenticated-handover/v1".as_slice() }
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
    // Derived from W12 Genesis or a selected start, never from the imported
    // reservation bytes. A bare decode always restores the full envelope.
    #[borsh(skip)]
    direct_network: Option<Hash64>,
    // Never import an exclusion from a wire row. Derive it from the
    // authenticated initial contract and the actual selected history.
    #[borsh(skip)]
    direct_role: DirectRole,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DirectRole {
    #[default]
    Combined,
    SeparateMarkers,
    Consumed,
}

impl Reservation {
    /// Check the six stored resource columns without trusting the imported
    /// book's own limit. Native pricing and the other axes require live replay.
    pub(crate) fn matches_successor_slices(&self, purpose: RecoveryPurpose, demand: &[[u64; 9]; 5]) -> bool {
        let stages = &self.windows[purpose.ordinal() as usize];
        demand.iter().zip(&stages[1..=5]).all(|(row, stage)| {
            stage.resources == Resources([row[2], row[3], row[5], row[6], row[7], row[8]])
        })
    }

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

    /// An old split or original row always starts strictly after admission.
    /// The new, unanimously signed EXEC/PANEL encoding keeps the original
    /// outer bounds in lane 7 and marks both lane-6 starts with admission DAA.
    pub fn event_linked(&self) -> bool {
        self.windows[..2].iter().all(|w| w[6].start == self.accepted_daa && w[6].end == w[7].end && w[7].start > self.accepted_daa)
    }

    pub fn event_permits(&self, purpose: RecoveryPurpose, service: Service, blue: u64, daa: u64) -> bool {
        if !self.event_linked() || matches!(purpose, RecoveryPurpose::Role) {
            return false;
        }
        let phases = &self.windows[purpose.ordinal() as usize];
        let offset = match service {
            Service::ShortFreeze => 4,
            Service::Release => 5,
            Service::Certificate => 6,
            Service::Handover => return false,
        };
        self.accepted_daa <= daa
            && daa < phases[7].end
            && phases[5].end.checked_sub(1).and_then(|close| close.checked_add(offset)).is_some_and(|first| blue >= first)
    }

    pub(crate) fn check_event_plan(&self, plan: &RecoveryPlan, evidence_end: u64) -> io::Result<()> {
        let inconsistent = || io::Error::new(io::ErrorKind::InvalidData, "event resource row differs from signed native cuts");
        if !self.event_linked() || self.split_windows()? != Some(SplitWindows::from_rounds(&plan.rounds)?) {
            return Err(inconsistent());
        }
        self.check_plan_intervals(plan, evidence_end)
    }

    /// Common to original, split and event reservations. The batch interval
    /// is checked separately by split_windows against the outer interval.
    pub(crate) fn check_plan_intervals(&self, plan: &RecoveryPlan, evidence_end: u64) -> io::Result<()> {
        let inconsistent = || io::Error::new(io::ErrorKind::InvalidData, "TB1 reservation differs from original service intervals");
        for (lanes, round) in self.windows.iter().zip(&plan.rounds) {
            let mut start = self.accepted_blue;
            for (lane, cut) in lanes[..6].iter().zip(round.vss_and_freeze_blue) {
                let end = cut.checked_add(1).ok_or_else(inconsistent)?;
                if lane.start != start || lane.end != end || start >= end {
                    return Err(inconsistent());
                }
                start = end;
            }
            if (lanes[7].start, lanes[7].end) != (round.release_from_daa, round.deadline_exclusive_daa)
                || (lanes[8].start, lanes[8].end) != (self.accepted_daa, evidence_end)
            {
                return Err(inconsistent());
            }
        }
        Ok(())
    }

    pub(crate) fn event_resources(&self, purpose: RecoveryPurpose, service: Service) -> Option<Resources> {
        let phase = service.stage();
        (self.event_linked() && !matches!(purpose, RecoveryPurpose::Role) && !matches!(service, Service::Handover))
            .then_some(self.windows[purpose.ordinal() as usize][phase].resources)
    }

    /// Signed KEY05 service uses one funded input and one change output, and
    /// caps contextual storage at the larger of the two reserved native Mass
    /// components for that exact purpose and phase.
    pub fn event_carrier_envelope(
        &self,
        purpose: RecoveryPurpose,
        service: Service,
    ) -> Option<crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22> {
        if !self.event_linked() || matches!(purpose, RecoveryPurpose::Role) {
            return None;
        }
        let (phase, payload) = match service {
            Service::ShortFreeze => (7, super::short_freeze::CERTIFICATE_BYTES as u64),
            Service::Release => (6, RELEASE_BATCH_BYTES),
            Service::Certificate => (7, PUBLICATION_REFERENCE_BYTES),
            Service::Handover => return None,
        };
        let rate = self.windows[purpose.ordinal() as usize][phase].resources.0;
        Some(crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22 {
            max_payload_bytes: payload,
            max_storage_mass: rate[0].max(rate[1]),
            ..super::winner_capacity::funded_control_envelope()
        })
    }

    /// Legacy rows reserve the full signed range for both lanes. A new row
    /// commits to the narrower batch range while preserving the original
    /// outer bounds in stage seven. The fixed encoding and legacy row ID stay
    /// valid over replay. Mixed or noncanonical encodings cannot reduce load.
    pub fn split_windows(&self) -> io::Result<Option<SplitWindows>> {
        let outer = self.windows.each_ref().map(|w| (w[7].start, w[7].end));
        let batch = self.windows.each_ref().map(|w| (w[6].start, w[6].end));
        if outer == batch {
            return Ok(None);
        }
        let split = SplitWindows::from_outer(outer)?;
        let event = self.event_linked();
        for (purpose, (start, end)) in RecoveryPurpose::ORDERED.into_iter().zip(batch) {
            if event && !matches!(purpose, RecoveryPurpose::Role) { continue; }
            if split.window(purpose, Service::Release) != Some(start..end) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "noncanonical split TB1 reservation"));
            }
        }
        Ok(Some(split))
    }

    fn bind_signed_split(&mut self, split: &SplitWindows) -> io::Result<()> {
        let outer = self.windows.each_ref().map(|w| (w[7].start, w[7].end));
        if SplitWindows::from_outer(outer)?.ne(split) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "signed TB1 split differs from original round"));
        }
        for (purpose, lanes) in RecoveryPurpose::ORDERED.into_iter().zip(&mut self.windows) {
            let batch = split.window(purpose, Service::Release)
                .ok_or_else(|| io::Error::other("missing signed TB1 release interval"))?;
            (lanes[6].start, lanes[6].end) = (batch.start, batch.end);
        }
        Ok(())
    }

    fn bind_event(&mut self, split: &SplitWindows) -> io::Result<()> {
        self.bind_signed_split(split)?;
        for phases in &mut self.windows[..2] {
            let close = phases[5].end.checked_sub(1).ok_or_else(|| io::Error::other("invalid event freeze cut"))?;
            close.checked_add(7).ok_or_else(|| io::Error::other("event publication overflows blue score"))?;
            phases[6].start = self.accepted_daa;
            phases[6].end = phases[7].end;
        }
        Ok(())
    }

    /// Enumerate the exact physical capacity intervals, retaining phase 8 as
    /// one continuous stock booking even when evidence is subject to a hold.
    fn visit_capacity_windows(&self, mut visit: impl FnMut(RecoveryPurpose, usize, &Window, bool)) -> io::Result<()> {
        let split = self.split_windows()?;
        if self.direct_network.is_some() && (split.is_some() || self.event_linked()) {
            return Err(io::Error::other("direct TB1 start cannot amend KEY05 windows"));
        }
        for (purpose, lanes) in RecoveryPurpose::ORDERED.into_iter().zip(&self.windows) {
            for (phase, lane) in lanes.iter().enumerate() {
                let independent = purpose != RecoveryPurpose::Role && phase < 8;
                let consumed = purpose == RecoveryPurpose::Role && phase == 6 && self.direct_role == DirectRole::Consumed;
                if self.direct_network.is_some() && (independent || consumed) {
                    // Fixed paid rounds are replaced by independent leases.
                    // The selected ROLE election consumed its unique batch,
                    // but phase 7 still owns predecessor certification. Keep
                    // every original stock, interval and unresolved hold.
                    let mut stock = *lane;
                    stock.resources.0[..5].fill(0);
                    visit(purpose, phase, &stock, phase < 6);
                    continue;
                }
                if self.event_linked() && !matches!(purpose, RecoveryPurpose::Role) && matches!(phase,6|7) {
                    // The new service is contingent on an actually free
                    // candidate. Its whole future interval owns no marker.
                    continue;
                }
                if let Some(terms) = &split {
                    if phase == 6 {
                        for (price, interval) in terms.round(purpose).priced_windows() {
                            visit(purpose, price, &Window { start: interval.start, end: interval.end, resources: lanes[price].resources },false);
                        }
                        continue;
                    }
                    if phase == 7 { continue; }
                }
                visit(purpose, phase, lane, phase < 6);
            }
        }
        Ok(())
    }

    /// Same inclusion rule as allocation, without rebuilding the resource totals.
    pub(crate) fn retained_at(&self, blue: u64, daa: u64, pending_case: bool) -> io::Result<bool> {
        let mut live = false;
        self.visit_capacity_windows(|_, phase, row, blue_axis| {
            let min = if blue_axis { blue } else { daa };
            live |= row.retained(phase, min, pending_case);
        })?;
        Ok(live)
    }

    pub(crate) fn last_possible_service_daa(&self) -> u64 {
        self.windows.iter().map(|purpose| purpose[7].end.saturating_sub(1)).max().unwrap_or(0)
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

    /// A future EXEC or PANEL close requires its exact signed blue score and a
    /// DAA strictly before release. With no positive DAA progress guarantee,
    /// both possible DAA intervals begin at the observed DAA.
    pub(crate) fn last_possible_mining_close(&self, blue: u64, daa: u64, max_step: u64) -> Option<u64> {
        if self.direct_network.is_some() { return None; }
        self.windows[..2].iter().filter_map(|stages| {
            mining_close_daa_bound(blue, daa, max_step, stages[5].end.checked_sub(1)?, stages[7].start)
        }).max()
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

    #[cfg(test)]
    pub(crate) fn make(policy: &Policy, assignment: Hash64, plan: &RecoveryPlan, blue: u64, daa: u64, evidence_end: u64, max_daa_step: u64) -> Option<Self> {
        Self::make_for_clock(policy,assignment,plan,blue,daa,evidence_end,max_daa_step,false)
    }

    fn make_for_clock(policy: &Policy, assignment: Hash64, plan: &RecoveryPlan, blue: u64, daa: u64, evidence_end: u64, max_daa_step: u64,event:bool) -> Option<Self> {
        if event {
            let [exec,panel,_]=&plan.rounds;
            if !policy.original_window || !policy.short_freeze || !policy.authenticated_handover
                || exec.vss_and_freeze_blue[5].checked_add(8)? >= panel.vss_and_freeze_blue[5] {
                return None;
            }
        } else if policy.original_window {
            let [exec, panel, _] = &plan.rounds;
            if !policy.short_freeze || !policy.authenticated_handover {
                return None;
            }
            super::qualification::check_short_release_reachable(
                blue, daa, exec.release_from_daa, panel.vss_and_freeze_blue[5], max_daa_step,
            ).ok()?;
            super::qualification::check_original_window(
                exec.vss_and_freeze_blue[5], daa, exec.release_from_daa,
                exec.deadline_exclusive_daa, panel.vss_and_freeze_blue[5], true,
            ).ok()?;
        }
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
        Some(Self { policy: policy.id(), assignment, accepted_blue: blue, accepted_daa: daa, windows, direct_network: None, direct_role: DirectRole::Combined })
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
    peak_from(&events, 0)
}

// Include intervals that straddle the lower bound, but not intervals
// that end at it. Events at one coordinate already contain the net delta.
fn peak_from(events: &BTreeMap<u64, Delta>, first: u64) -> Delta {
    let mut running: Delta = [0; DIMENSIONS];
    let mut peaks = running;
    for (&at, event) in events {
        for i in 0..DIMENSIONS {
            if at > first { peaks[i] = peaks[i].max(running[i]); }
            running[i] += event[i];
        }
    }
    std::array::from_fn(|i| peaks[i].max(running[i]))
}

impl Window {
    fn retained(&self, phase: usize, minimum: u64, pending_case: bool) -> bool {
        self.end > minimum || (phase == 8 && pending_case)
    }
}

#[derive(Clone, Default)]
struct Calendar {
    blue: BTreeMap<u64, Delta>,
    daa: BTreeMap<u64, Delta>,
    // There is just one direct start. Price its two possible marker
    // states against the entire rest of the calendar, never pairing
    // separate owners, generations or clocks as alternatives.
    direct_role: Option<(u64, [Window; 2])>,
}

impl Calendar {
    fn add(&mut self, reservation: &Reservation, blue: u64, daa: u64, pending_case: bool) -> io::Result<bool> {
        self.add_in_range(reservation, SelectedPositionBounds { blue_min: blue, blue_max: u64::MAX, daa_min: daa, daa_max: u64::MAX }, pending_case)
    }

    fn add_in_range(&mut self, reservation: &Reservation, bounds: SelectedPositionBounds, pending_case: bool) -> io::Result<bool> {
        self.add_scoped(reservation, bounds, pending_case, false)
    }

    fn add_scoped(
        &mut self, reservation: &Reservation, bounds: SelectedPositionBounds, pending_case: bool, exchange_booked: bool,
    ) -> io::Result<bool> {
        let mut live = false;
        let separate = reservation.direct_role == DirectRole::SeparateMarkers;
        if separate {
            let role = &reservation.windows[RecoveryPurpose::Role.ordinal() as usize];
            let [batch, control] = [role[6], role[7]];
            if reservation.direct_network.is_none() || self.direct_role.is_some()
                || (batch.start, batch.end) != (control.start, control.end)
                || batch.resources.0[5] != 0 || control.resources.0[5] != 0
            {
                return Err(io::Error::other("invalid W12 exclusive ROLE reservation"));
            }
            // CommonRoleFreeze::from_parent fixes the exact Blue cut.
            // ShortFreeze needs it on an ancestor. Release, selection
            // and handover all require the preceding selected controls.
            // This is a Blue lower bound, never a conversion from DAA.
            let after_freeze = role[5].end;
            if after_freeze <= bounds.blue_max && batch.start <= bounds.daa_max && bounds.daa_min < batch.end {
                self.direct_role = Some((after_freeze, [batch, control].map(|mut row| {
                    row.start = row.start.max(bounds.daa_min);
                    row
                })));
                live = true;
            }
        }
        reservation.visit_capacity_windows(|purpose, phase, row, blue_axis| {
            if exchange_booked && blue_axis && phase != 0 { return; }
            if separate && purpose == RecoveryPurpose::Role && matches!(phase, 6 | 7) { return; }
            let (axis, min, max) = if blue_axis { (&mut self.blue, bounds.blue_min, bounds.blue_max) }
                else { (&mut self.daa, bounds.daa_min, bounds.daa_max) };
            let hold = phase == 8 && pending_case;
            if row.start <= max && row.retained(phase, min, pending_case) {
                add_window(axis, row, min, hold);
                live = true;
            }
        })?;
        Ok(live)
    }

    fn peaks(self) -> Delta {
        let blue = peak_from(&self.blue, 0);
        let daa = peak_from(&self.daa, 0);
        let base: Delta = std::array::from_fn(|i| blue[i] + daa[i]);
        let Some((after_freeze, [batch, control])) = self.direct_role else { return base };
        let later = peak_from(&self.blue, after_freeze);
        // A retry keeps the original DAA interval. In every position
        // check both the marked batch and the unmarked control case,
        // including every other Blue obligation still possible after the
        // freeze. The whole calendar without that turn remains a case too.
        let mut marked = self.daa.clone();
        let mut unmarked = self.daa;
        add_window(&mut marked, &batch, batch.start, false);
        add_window(&mut unmarked, &control, control.start, false);
        let [release, certificate] = [marked, unmarked].map(peak);
        std::array::from_fn(|i| base[i].max(later[i] + release[i]).max(later[i] + certificate[i]))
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
    let mut calendar = Calendar::default();
    for (reservation, pending_case) in rows {
        calendar.add_in_range(reservation, bounds, *pending_case)?;
    }
    let peak = calendar.peaks();
    let mut total = [0u64; DIMENSIONS];
    for (out, value) in total.iter_mut().zip(peak) { *out = value.try_into().map_err(io::Error::other)?; }
    Ok(Resources(total))
}

pub(super) fn mining_close_daa_bound(blue: u64, daa: u64, step: u64, close_blue: u64, release: u64) -> Option<u64> {
    let edges = close_blue.checked_sub(blue).filter(|edges| *edges > 0)?;
    let before_release = release.checked_sub(1)?;
    let last = daa.saturating_add(edges.saturating_mul(step)).min(before_release);
    (last >= daa).then_some(last)
}

pub(crate) fn latest_reserved_mining_close(
    state: &PalwChainStateV2, blue: u64, daa: u64, step: u64,
) -> io::Result<Option<u64>> {
    let mut latest = None;
    for id in state.tb1_open_stage_assignments()? {
        let row = Reservation::selected(state, id)?.ok_or_else(|| io::Error::other("missing TB1 close reservation"))?;
        if row.assignment != id { return Err(io::Error::other("TB1 close reservation identity mismatch")); }
        latest = latest.max(row.last_possible_mining_close(blue, daa, step));
    }
    Ok(latest)
}

/// A bounded snapshot of booked TB1 service used by prospective isolated
/// marker planning. Each range still includes every unresolved blue-clock duty.
pub(crate) struct SelectedRangeReader {
    rows: Vec<(Reservation, bool)>,
    blue: u64,
    daa: u64,
    remaining: usize,
}
impl SelectedRangeReader {
    pub(crate) fn new(state: &PalwChainStateV2) -> io::Result<Self> {
        let point = state.last_point().ok_or_else(|| io::Error::other("missing selected TB1 capacity point"))?;
        let ids = state.tb1_open_stage_assignments()?;
        if ids.len() > usize::from(u16::MAX) || ids.windows(2).any(|pair| pair[0] >= pair[1]) {return Err(io::Error::other("invalid active TB1 reservation index"));}
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let row = Reservation::selected(state, id)?.ok_or_else(|| io::Error::other("missing active TB1 reservation"))?;
            if row.assignment != id { return Err(io::Error::other("invalid TB1 reservation identity")); }
            rows.push((row,state.tb1_stage_has_open_case(id)));
        }
        Ok(Self {rows,blue:point.blue_score,daa:point.daa_score,remaining:65_536})
    }
    pub(crate) fn include(&mut self,row:&Reservation)->io::Result<()> {
        if self.rows.iter().any(|(p,_)|p.assignment==row.assignment) {return Err(io::Error::other("shared TB1 reservation already booked"));}
        self.rows.push((row.clone(),false)); Ok(())
    }
    pub(crate) fn upper(&mut self, low: u64, high: u64) -> io::Result<[u64; 6]> {
        self.upper_at(SelectedPositionBounds { blue_min: self.blue, blue_max: u64::MAX, daa_min: low, daa_max: high })
    }

    /// Preserve every other native marker owner while opening a position
    /// backed by this generation's own ROLE phase.
    pub(crate) fn role_marker_free(
        &mut self, assignment: Hash64, own: Option<usize>, bounds: SelectedPositionBounds,
    ) -> io::Result<bool> {
        self.remaining = self.remaining.checked_sub(self.rows.len().max(1))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "ROLE marker work exceeds the shared calendar bound"))?;
        for (booking, _) in &self.rows {
            let mut busy = false;
            booking.visit_capacity_windows(|purpose, phase, window, blue_axis| {
                if phase == 8 || (window.resources.0[0] == 0 && window.resources.0[1] == 0) { return; }
                if booking.direct_role == DirectRole::SeparateMarkers && purpose == RecoveryPurpose::Role
                    && !blue_axis && bounds.blue_max < booking.windows[purpose.ordinal() as usize][5].end { return; }
                let (low, high) = if blue_axis { (bounds.blue_min, bounds.blue_max) } else { (bounds.daa_min, bounds.daa_max) };
                if window.start > high || low >= window.end { return; }
                // The same generation's own publication carriers are all
                // ordered separately in the joint offer. Its other signed
                // windows continue to protect GC2 admission independently.
                if booking.assignment == assignment && matches!(purpose, RecoveryPurpose::Role)
                    && own.is_some_and(|p| p == phase || (p >= 6 && phase >= 6)) { return; }
                busy = true;
            })?;
            if busy { return Ok(false); }
        }
        Ok(true)
    }

    pub(crate) fn upper_at(&mut self, bounds: SelectedPositionBounds) -> io::Result<[u64; 6]> {
        self.remaining = self.remaining.checked_sub(self.rows.len().max(1))
            .ok_or_else(|| io::Error::other("shared TB1 range calculation bound exceeded"))?;
        if bounds.blue_min < self.blue || bounds.daa_min < self.daa {
            return Err(io::Error::other("shared TB1 range before selected state"));
        }
        Ok(range_upper_bound(&self.rows, bounds)?.0)
    }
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
        let row = Reservation::selected(state, id)?.ok_or_else(|| io::Error::other("missing active TB1 reservation"))?;
        if row.assignment != id { return Err(io::Error::other("invalid TB1 reservation identity")); }
        rows.push((row, state.tb1_stage_has_open_case(id)));
    }
    positions.iter().map(|&bounds| range_upper_bound(&rows, bounds)).collect()
}

/// Capacity still usable by the selected-edge lanes at the signed handover.
/// Keep the original calendar valid independently. The four exchange phases
/// and freeze of this assignment are the same work as the five edge slices.
/// Initial exchange (phase 0), publication, stock and older assignments stay charged.
pub(crate) fn successor_room(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
) -> io::Result<Resources> {
    let invalid = || io::Error::other("inconsistent selected TB1 successor capacity");
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
    let mut room = match params.palw_winner_schedule_policy() {
        Some(schedule) => policy.partition.subtract(schedule.schedule_partition).ok_or_else(invalid)?,
        None => policy.partition,
    };
    let reader = SelectedRangeReader::new(state)?;
    if let Some(shared) = params.palw_shared_winner_mass_at(reader.daa) {
        if room.0[..2] != shared { return Err(invalid()); }
        let cap = params.palw_winner_service_capacity_at(reader.daa).ok_or_else(invalid)?;
        let available = state.tb1_unlent_mass(reader.daa, cap, shared).map_err(io::Error::other)?;
        room.0[..2].copy_from_slice(&available);
    }
    reader.successor_room(assignment, policy.id(), room)
}

impl SelectedRangeReader {
    fn successor_room(&self, assignment: Hash64, policy: Hash64, room: Resources) -> io::Result<Resources> {
        let invalid = || io::Error::other("missing or oversized TB1 successor reservation");
        let mut other = Calendar::default();
        let mut own = None;
        for (row, held) in &self.rows {
            if row.assignment == assignment {
                if own.is_some() || row.policy != policy || row.accepted_blue != self.blue || row.accepted_daa != self.daa {
                    return Err(invalid());
                }
                own = Some((row, *held));
            } else {
                other.add(row, self.blue, self.daa, *held)?;
            }
        }
        let (row, held) = own.ok_or_else(invalid)?;
        // Compare the complete signed envelope as well as the edge offer.
        // A narrower offer cannot make an overbooked original valid.
        let mut full = other.clone();
        full.add(row, self.blue, self.daa, held)?;
        if !full.fits(room) { return Err(invalid()); }
        // At admission only Blue phase zero is active. Keep every
        // original DAA interval and use the same ROLE accounting as full.
        other.add_scoped(row, SelectedPositionBounds {
            blue_min: self.blue, blue_max: u64::MAX, daa_min: self.daa, daa_max: u64::MAX,
        }, held, true)?;
        let mut remaining = room;
        for (free, peak) in remaining.0.iter_mut().zip(other.peaks()) {
            *free = free.checked_sub(peak.try_into().map_err(io::Error::other)?).ok_or_else(invalid)?;
        }
        Ok(remaining)
    }
}

/// Preserve all remaining blue-clock service, without estimating a blue/DAA
/// conversion. Within each clock, half-open disjoint phases use different blocks.
pub(crate) fn future_mass_peak(
    state: &PalwChainStateV2, blue: u64, daa: u64, proposed: Option<&Reservation>,
) -> io::Result<[u64; 2]> {
    let mut calendar = Calendar::default();
    let ids = state.tb1_open_stage_assignments()?;
    if ids.len() > usize::from(u16::MAX) || ids.windows(2).any(|ids| ids[0] >= ids[1]) {
        return Err(io::Error::other("invalid active TB1 reservation index"));
    }
    for id in ids {
        let row = Reservation::selected(state, id)?.ok_or_else(|| io::Error::other("missing active TB1 reservation"))?;
        if row.assignment != id || proposed.is_some_and(|r| r.assignment == id) {
            return Err(io::Error::other("invalid or duplicate TB1 calendar identity"));
        }
        calendar.add(&row, blue, daa, state.tb1_stage_has_open_case(id))?;
    }
    if let Some(row) = proposed { calendar.add(row, blue, daa, false)?; }
    let peak = calendar.peaks();
    Ok([peak[0].try_into().map_err(io::Error::other)?, peak[1].try_into().map_err(io::Error::other)?])
}

/// Check the old selected duties before using the new SCHEDULE partition. A
/// cut may occur while older reservations still occupy some of its capacity.
pub(crate) fn existing_duties_fit(state: &PalwChainStateV2, remaining: Resources) -> io::Result<bool> {
    let point = state.last_point().ok_or_else(|| io::Error::other("missing selected TB1 capacity point"))?;
    let mut calendar = Calendar::default();
    let active = state.tb1_open_stage_assignments()?;
    if active.len() > usize::from(u16::MAX) || active.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(io::Error::other("invalid active TB1 capacity index"));
    }
    for id in active {
        let row = Reservation::selected(state, id)?.ok_or_else(|| io::Error::other("missing selected TB1 capacity row"))?;
        if row.assignment != id { return Err(io::Error::other("selected TB1 capacity identity differs")); }
        calendar.add(&row, point.blue_score, point.daa_score, state.tb1_stage_has_open_case(id))?;
    }
    Ok(calendar.fits(remaining))
}

/// Only the native policy and the already checked public plan are inputs.
/// A duplicate assignment is never a new reservation. History I/O errors
/// are returned to the node separately from an ordinary capacity refusal.
#[derive(Clone)]
pub struct Allocation {
    pub(crate) reservation: Reservation,
    pub(crate) marker_step: Option<u64>,
    pub(crate) shared_supply: bool,
    pub(crate) prior: Vec<Hash64>,
    pub(crate) next: Vec<Hash64>,
}

/// A valid state can refuse a new TB1 reservation for any of these reasons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllocationRefusal {
    PolicyUnavailable,
    InvalidPolicy,
    AlreadyReserved,
    ScheduleInfeasible,
    CarrierCapacity,
    CourtMarkerConflict,
    SharedResources,
    OpenAssignmentLimit,
}

impl AllocationRefusal {
    pub const fn reason(self) -> &'static str {
        match self {
            Self::PolicyUnavailable => "no active TB1 stage capacity policy",
            Self::InvalidPolicy => "TB1 policy cannot cover the required authenticated duties",
            Self::AlreadyReserved => "TB1 assignment already has a reservation",
            Self::ScheduleInfeasible => "TB1 schedule has no feasible reservation window",
            Self::CarrierCapacity => "TB1 carrier exceeds its phase capacity",
            Self::CourtMarkerConflict => "TB1 close conflicts with a reserved Court marker",
            Self::SharedResources => "TB1 and Court obligations exceed the shared resource partition",
            Self::OpenAssignmentLimit => "TB1 open assignment capacity exhausted",
        }
    }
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
        Ok(Self::review(params, state, assignment, plan, blue, daa, evidence_end)?.ok())
    }

    pub fn review(
        params: &Params,
        state: &PalwChainStateV2,
        assignment: Hash64,
        plan: &RecoveryPlan,
        blue: u64,
        daa: u64,
        evidence_end: u64,
    ) -> io::Result<Result<Self, AllocationRefusal>> {
        Self::review_with_proposed_split(params, state, assignment, plan, blue, daa, evidence_end, None)
    }

    /// Evaluate the new opening before any seat signs it. The preview exposes
    /// the proposed reservation for diagnostics; it is not an admission token.
    pub(crate) fn review_new_schedule(
        params: &Params, state: &PalwChainStateV2, assignment: Hash64, plan: &RecoveryPlan,
        blue: u64, daa: u64, evidence_end: u64,
    ) -> io::Result<Result<Reservation, AllocationRefusal>> {
        let windows = SplitWindows::from_rounds(&plan.rounds)?;
        Ok(Self::review_with_proposed_split(
            params, state, assignment, plan, blue, daa, evidence_end, Some(windows),
        )?.map(|allocation| allocation.reservation))
    }

    #[allow(clippy::too_many_arguments)]
    fn review_with_proposed_split(
        params: &Params, state: &PalwChainStateV2, assignment: Hash64, plan: &RecoveryPlan,
        blue: u64, daa: u64, evidence_end: u64, proposed_split: Option<SplitWindows>,
    ) -> io::Result<Result<Self, AllocationRefusal>> {
        use AllocationRefusal::*;
        let Some(policy) = params.palw_tb1_stage_capacity_policy() else { return Ok(Err(PolicyUnavailable)) };
        if policy.authenticated_handover && (!policy.short_freeze || !policy.reserves_verification_work() || !policy.reserves_public_evidence(4)) {
            return Ok(Err(InvalidPolicy));
        }
        if state.tb1_stage_reservation(assignment)?.is_some() {
            return Ok(Err(AlreadyReserved));
        }
        let shared_supply = crate::palw_gc2::shared_court_schedule::selected(params, daa);
        let event = shared_supply
            && (proposed_split.is_some() || state.tb1_unanimous_event_intent(assignment)?.is_some());
        let Some(mut reservation) = Reservation::make_for_clock(
            policy, assignment, plan, blue, daa, evidence_end, params.mergeset_size_limit_history().upper_bound(),event,
        ) else { return Ok(Err(ScheduleInfeasible)) };
        let split = if shared_supply {
            match proposed_split {
                Some(split) => Some(split),
                None => state.tb1_split_for_new_allocation(assignment, &plan.rounds)?,
            }
        } else { None };
        if let Some(split) = split {
            let exec = &plan.rounds[0];
            let panel = &plan.rounds[1];
            if !policy.original_window || !policy.short_freeze || !policy.authenticated_handover
                || !event && !exec_original_can_precede_panel(exec.release_from_daa, exec.deadline_exclusive_daa, blue, daa,
                    exec.vss_and_freeze_blue[5], panel.vss_and_freeze_blue[5], params.mergeset_size_limit_history().upper_bound()) {
                return Ok(Err(ScheduleInfeasible));
            }
            if event {
                reservation.bind_event(&split)?;
            } else {
                reservation.bind_signed_split(&split)?;
            }
        }
        if !reservation.admits_public_carriers(params, policy.partition, policy.authenticated_handover)
            || (policy.short_freeze && !reservation.admits_short_freeze(params))
            || (policy.authenticated_handover && !reservation.admits_handover(params))
        {
            return Ok(Err(CarrierCapacity));
        }
        reservation.bind_initial_scope(params, state, plan, evidence_end)?;
        let mut calendar = Calendar::default();
        let prior = state.tb1_open_stage_assignments()?;
        if prior.windows(2).any(|w| w[0] >= w[1]) || prior.len() > usize::from(u16::MAX) {
            return Err(io::Error::other("invalid TB1 reservation index"));
        }
        let marker_step = policy.original_window.then(|| params.mergeset_size_limit_history().upper_bound());
        if state.dealer_blocks_tb1(&reservation,daa,shared_supply)?
            || marker_step.is_some_and(|step| state.tb1_close_overlaps_material_turn(&reservation, step)) {
            return Ok(Err(CourtMarkerConflict));
        }
        let mut next = Vec::new();
        for &id in &prior {
            let old = Reservation::selected(state, id)?.ok_or_else(|| io::Error::other("missing indexed TB1 reservation"))?;
            if old.assignment != id {
                return Err(io::Error::other("TB1 reservation identity differs"));
            }
            if calendar.add(&old, blue, daa, state.tb1_stage_has_open_case(id))? {
                next.push(id);
            }
        }
        let Err(insert) = next.binary_search(&assignment) else { return Ok(Err(AlreadyReserved)) };
        next.insert(insert, assignment);
        calendar.add(&reservation, blue, daa, false)?;
        let partition = if let Some(schedule) = params.palw_winner_schedule_policy() {
            let Some(remaining) = policy.partition.subtract(schedule.schedule_partition) else { return Ok(Err(SharedResources)) };
            remaining
        } else { policy.partition };
        if let Some(shared_mass) = params.palw_shared_winner_mass_at(daa) {
            let peak = calendar.peaks();
            let capacity = params.palw_winner_service_capacity_at(daa).ok_or_else(|| io::Error::other("missing shared Court capacity"))?;
            let used = [peak[0].try_into().map_err(io::Error::other)?, peak[1].try_into().map_err(io::Error::other)?];
            if !(0..DIMENSIONS).all(|i| peak[i] <= i128::from(partition.0[i]))
                || !state.tb1_mass_fits_winners(daa, capacity, shared_mass, used).map_err(io::Error::other)? { return Ok(Err(SharedResources)); }
        } else if !calendar.fits(partition) { return Ok(Err(SharedResources)); }
        if next.len() > usize::from(policy.max_open_assignments) {
            return Ok(Err(OpenAssignmentLimit));
        }
        Ok(Ok(Self { reservation, marker_step, shared_supply, prior, next }))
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
            original_window: false,
        };
        Reservation::make(&policy, Hash64::default(), &plan, 9, 10, 30, 1).unwrap()
    }

    #[test]
    fn w12_direct_scope_keeps_original_stocks_role_overlap_and_imported_envelope() {
        let mut row = example();
        row.policy = ORIGINAL_WINDOW_POLICY.id();
        for (purpose, phases) in row.windows.iter_mut().zip(ORIGINAL_WINDOW_POLICY.phases) {
            for (slot, rate) in purpose.iter_mut().zip(phases) {
                slot.resources = rate;
            }
        }
        let raw = borsh::to_vec(&row).unwrap();
        assert_eq!(raw.len(), WIRE_BYTES);
        row.direct_network = Some(Hash64::from_u64_word(9));
        assert_eq!(borsh::to_vec(&row).unwrap(), raw);
        let restored: Reservation = borsh::from_slice(&raw).unwrap();
        assert_eq!(row.id(), restored.id());
        assert_eq!(row.last_possible_mining_close(9, 10, 1), None);
        assert_eq!(restored.last_possible_mining_close(9, 10, 1), Some(18));
        let at = |blue, daa| SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: daa, daa_max: daa };
        let price = |blue, daa, held| range_upper_bound(&[(row.clone(), held)], at(blue, daa)).unwrap().0;
        // No inferred split between the two ROLE publication phases.
        assert_eq!(price(18, 20, false), [71_166, 198_984, 4_224, 34_603_008, 131_072, 3_145_728]);
        assert_eq!(price(18, 25, false), price(18, 20, false));
        assert_eq!(price(18, 26, false), [0, 0, 0, 0, 0, 3_145_728]);
        assert_eq!(price(18, 30, false), [0; 6]);
        assert_eq!(price(18, 30, true), [0, 0, 0, 0, 0, 3_145_728]);
        // Check the actual funded W12 service floor even after every
        // Blue-clock exchange has ended. A single possible overlapping
        // DAA must still block that range, including at a repeated DAA.
        use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
        let native = NativeCarriageMassParamsV22::from_consensus_params(&crate::config::params::DEVNET_PARAMS);
        let short = native.non_contextual_envelope(&NativeCarrierEnvelopeV22 {
            max_payload_bytes: crate::palw_tb1::fast_cycle_release::SHORT_PACKET_BYTES as u64,
            ..crate::palw_tb1::winner_capacity::funded_control_envelope()
        }).unwrap();
        let packet = Resources([short.compute_mass, short.transient_mass, 13, 70_000, 70_000, 2_000_000]);
        let mut reader = SelectedRangeReader { rows: vec![(row.clone(), false)], blue: 18, daa: 19, remaining: 10 };
        let mut room = |daa_min, daa_max| {
            let held = reader.upper_at(SelectedPositionBounds { blue_min: 18, blue_max: 100, daa_min, daa_max }).unwrap();
            ORIGINAL_WINDOW_POLICY.partition.subtract(Resources(held)).unwrap()
        };
        assert!(room(19, 19).subtract(packet).is_some());
        for (low, high) in [(19, 20), (20, 20), (25, 26)] {
            let free = room(low, high);
            assert_eq!(short.compute_mass - free.0[0], 3_451);
            assert_eq!(short.transient_mass - free.0[1], 25_284);
            assert!(free.subtract(packet).is_none());
        }
        assert!(room(26, 29).subtract(packet).is_some());
        // The independent Blue and DAA extrema may coincide. An unrelated
        // reservation retains its original traffic and stock in full.
        assert_eq!(price(11, 20, false)[..2], [94_275, 248_580]);
        let legacy = range_upper_bound(&[(restored.clone(), false)], at(11, 20)).unwrap().0;
        let together = range_upper_bound(&[(row.clone(), false), (restored, false)], at(11, 20)).unwrap().0;
        assert_eq!(together, std::array::from_fn(|i| legacy[i] + price(11, 20, false)[i]));
        row.windows[0][6].start = row.accepted_daa;
        row.windows[1][6].start = row.accepted_daa;
        assert!(range_upper_bound(&[(row, false)], at(11, 20)).is_err());
    }

    #[test]
    fn start_projection_charges_each_generation_once_and_keeps_pending_stock() {
        let old = example();
        let mut incoming = old.clone();
        incoming.assignment = Hash64::from_u64_word(2);
        let mut reader = SelectedRangeReader { rows: vec![(old, true)], blue: 9, daa: 10, remaining: 64 };
        reader.include(&incoming).unwrap();
        assert!(reader.include(&incoming).is_err());
        // All three purposes: initial exchange and retained rows, then
        // both publication slices alongside them. A pending case survives.
        let at = |daa| SelectedPositionBounds { blue_min: 9, blue_max: 9, daa_min: daa, daa_max: daa };
        assert_eq!(reader.upper_at(at(19)).unwrap(), [12; DIMENSIONS]);
        assert_eq!(reader.upper_at(at(20)).unwrap(), [24; DIMENSIONS]);
        assert_eq!(reader.upper_at(at(26)).unwrap(), [12; DIMENSIONS]);
        assert_eq!(reader.upper_at(at(30)).unwrap(), [9; DIMENSIONS]);
    }

    #[test]
    fn successor_prices_real_carriers_and_rejects_inflated_rates() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let policy = TESTNET12_INITIAL_POLICY;
        for purpose in RecoveryPurpose::ORDERED {
            let rows = policy.successor_demand(params, purpose, [1; 4]).unwrap();
            for (i, row) in rows.iter().enumerate() {
                let [marker, bytes, compute, transient, storage, work, io, transport, stock] = *row;
                assert_eq!(storage, if bytes == 0 { 0 } else { compute.max(transient) });
                assert_eq!(marker, u64::from(i == 4));
                assert_eq!(bytes == 0, i == 4 && matches!(purpose, RecoveryPurpose::Panel));
                assert_eq!(Resources([compute, transient, work, io, transport, stock]), policy.phases[purpose.ordinal() as usize][i + 1]);
            }
            for i in 0..4 {
                for rate in [0, 2, u64::MAX] {
                    let mut rates = [1; 4];
                    rates[i] = rate;
                    assert!(policy.successor_demand(params, purpose, rates).is_none());
                }
            }
        }
    }

    #[test]
    fn snapshot_matches_each_signed_slice_in_order() {
        let mut row = example();
        let mut demand = [[1; 9]; 5];
        for phase in 0..5 {
            for (axis, column) in [2, 3, 5, 6, 7, 8].into_iter().enumerate() {
                demand[phase][column] += 1;
                assert!(!row.matches_successor_slices(RecoveryPurpose::Role, &demand));
                row.windows[2][phase + 1].resources.0[axis] += 1;
                assert!(row.matches_successor_slices(RecoveryPurpose::Role, &demand));
                assert!(!row.matches_successor_slices(RecoveryPurpose::Exec, &demand));
            }
        }
    }

    #[test]
    fn successor_keeps_exchange_publication_older_owners_and_held_stock() {
        let mut own = example();
        own.assignment = Hash64::from_bytes([1; 64]);
        // Heavy own Ready is covered by the edge lanes, not charged twice.
        own.windows[0][4].resources.0[0] = 11;
        let mut reader = SelectedRangeReader {
            rows: vec![(own.clone(), false)], blue: 9, daa: 10, remaining: 1,
        };
        let room = |r: &SelectedRangeReader, cap| r.successor_room(own.assignment, own.policy, Resources([cap; 6]));
        // 3 initial exchanges, 6 publication and 3 retained. Signed peak is 22.
        assert_eq!(room(&reader, 22).unwrap(), Resources([10; 6]));
        assert!(room(&reader, 21).is_err());
        let mut older = example();
        older.assignment = Hash64::from_bytes([2; 64]);
        reader.rows.push((older, false));
        assert_eq!(room(&reader, 40).unwrap(), Resources([16; 6]));
        for lanes in &mut reader.rows[1].0.windows {
            for window in lanes {
                window.start = 1;
                window.end = 8;
            }
        }
        assert_eq!(room(&reader, 40).unwrap(), Resources([28; 6]));
        reader.rows[1].1 = true;
        assert_eq!(room(&reader, 40).unwrap(), Resources([25; 6]));
        reader.rows.push((own.clone(), false));
        assert!(room(&reader, 40).is_err());
        reader.rows.pop();
        reader.blue += 1;
        assert!(room(&reader, 40).is_err());
        reader.rows.clear();
        assert!(room(&reader, 40).is_err());
    }

    #[test]
    fn generation_five_original_role_windows_keep_every_marker_until_a_new_opening_is_selected() {
        let h = Hash64::from_u64_word;
        let plan = RecoveryPlan {
            suite: h(1), roster: h(2),
            rounds: [
                RecoveryRound {
                    vss_and_freeze_blue: [5522, 5570, 5594, 5618, 5642, 5682],
                    release_from_daa: 2843, deadline_exclusive_daa: 2864, freeze_policy: h(3),
                },
                RecoveryRound {
                    vss_and_freeze_blue: [5370, 5418, 5442, 5466, 5490, 5730],
                    release_from_daa: 2869, deadline_exclusive_daa: 2893, freeze_policy: h(4),
                },
                RecoveryRound {
                    vss_and_freeze_blue: [5734, 5782, 5806, 5830, 5854, 5892],
                    release_from_daa: 2957, deadline_exclusive_daa: 2989, freeze_policy: h(5),
                },
            ],
        };
        let make = |plan: &RecoveryPlan| {
            let mut row = Reservation::make_for_clock(&ORIGINAL_WINDOW_POLICY, h(6), plan, 5302, 2651, 3100, 128, true).unwrap();
            row.bind_event(&SplitWindows::from_rounds(&plan.rounds).unwrap()).unwrap();
            row
        };
        let original = make(&plan);
        for blue in 5735..5893 {
            let bounds = SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: 2867, daa_max: 2867 };
            let used = range_upper_bound(&[(original.clone(), false)], bounds).unwrap();
            assert!(used.0[0] > 0 && used.0[1] > 0);
        }
        let mut proposed = plan.clone();
        for cut in &mut proposed.rounds[2].vss_and_freeze_blue { *cut += 16; }
        let selected = make(&proposed);
        for (blue, service) in [(5734, Service::ShortFreeze), (5735, Service::Release), (5736, Service::Certificate)] {
            let bounds = SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: 2867, daa_max: 2867 };
            let used = range_upper_bound(&[(selected.clone(), false)], bounds).unwrap();
            assert_eq!(&used.0[..2], &[0, 0]);
            assert!(selected.event_permits(RecoveryPurpose::Panel, service, blue, 2867));
        }
        for phase in 1..=5 {
            assert_eq!(selected.windows[2][phase].start, original.windows[2][phase].start + 16);
            assert_eq!(selected.windows[2][phase].end, original.windows[2][phase].end + 16);
            assert_eq!(selected.windows[2][phase].resources, original.windows[2][phase].resources);
        }
        assert_eq!(selected.windows[2][6], original.windows[2][6]);
        assert_eq!(selected.windows[2][7], original.windows[2][7]);
        assert!(ORIGINAL_WINDOW_POLICY.reserves_schedule_consents(4));
    }

    #[test]
    fn mining_close_marker_uses_future_blue_and_exclusive_release() {
        let mut row = example();
        row.windows[1][5].end = 24; // PANEL close blue 23
        row.windows[1][6].start = 35;
        row.windows[1][7].start = 35;
        assert_eq!(row.last_possible_mining_close(15, 18, 1), Some(26));
        assert_eq!(row.last_possible_mining_close(17, 33, 3), Some(34));
        assert_eq!(row.last_possible_mining_close(17, 35, 3), None);
        assert_eq!(row.last_possible_mining_close(23, 18, 3), None);
        assert_eq!(row.last_possible_mining_close(16, 18, u64::MAX), Some(34));
    }

    #[test]
    fn reservation_uses_the_signed_original_window_policy() {
        let round = RecoveryRound {
            vss_and_freeze_blue: [10, 11, 12, 13, 14, 17],
            release_from_daa: 20, deadline_exclusive_daa: 26,
            freeze_policy: Hash64::default(),
        };
        let mut plan = RecoveryPlan {
            suite: Hash64::default(), roster: Hash64::default(),
            rounds: std::array::from_fn(|_| round.clone()),
        };
        let mut policy = TESTNET12_INITIAL_POLICY;
        plan.rounds[1].vss_and_freeze_blue[5] = 25;
        let make = |policy: &Policy, plan: &RecoveryPlan| {
            Reservation::make(policy, Hash64::default(), plan, 9, 10, 30, 1)
        };
        assert!(make(&policy, &plan).is_some());
        policy.original_window = true;
        assert!(make(&policy, &plan).is_none());
        plan.rounds[1].vss_and_freeze_blue[5] += 1;
        assert_eq!(make(&policy, &plan).unwrap().policy, policy.id());
        // The anchor is blue 9, DAA 10. Thirteen edges reach DAA 23,
        // leaving Original exactly at the signed PANEL close of 26.
        plan.rounds[0].release_from_daa = 23;
        assert!(make(&policy, &plan).is_none());
        assert!(make(&TESTNET12_INITIAL_POLICY, &plan).is_some());
        plan.rounds[0].release_from_daa = 22;
        assert!(make(&policy, &plan).is_some());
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
    fn w12_role_keeps_other_clocks_and_holds_across_the_freeze_cut() {
        let row = |start, end, n| Window { start, end, resources: Resources([n, n, n, n, n, 0]) };
        let mut calendar = Calendar::default();
        calendar.direct_role = Some((18, [row(30, 40, 7), row(30, 40, 9)]));
        // The first obligation ends at the cut. An independent obligation
        // straddles it, another starts later and all DAA holds still count.
        add_window(&mut calendar.blue, &row(11, 18, 10), 0, false);
        add_window(&mut calendar.blue, &row(17, 21, 4), 0, false);
        add_window(&mut calendar.blue, &row(20, 22, 3), 0, false);
        let mut held = row(20, 30, 1);
        held.resources.0[5] = 42;
        add_window(&mut calendar.daa, &held, 0, true);
        add_window(&mut calendar.daa, &row(39, 41, 2), 0, false);
        assert_eq!(peak_from(&calendar.blue, 18), [7, 7, 7, 7, 7, 0]);
        assert_eq!(peak_from(&calendar.blue, 21), [3, 3, 3, 3, 3, 0]);
        assert_eq!(peak_from(&calendar.blue, 22), [0; DIMENSIONS]);
        assert_eq!(calendar.clone().peaks(), [19, 19, 19, 19, 19, 42]);
        // A larger early load still dominates. A missing publication
        // cannot be used to discard any pre-freeze obligation.
        add_window(&mut calendar.blue, &row(16, 18, 10), 0, false);
        assert_eq!(calendar.peaks(), [27, 27, 27, 27, 27, 42]);
    }

    #[test]
    fn half_open_boundaries_and_independent_clocks() {
        let row = |start, end| Window { start, end, resources: Resources([5; DIMENSIONS]) };
        let mut calendar = Calendar::default();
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
    fn bounded_peak_sums_only_overlapping_phases_on_each_clock() {
        let mut row = example();
        for window in row.windows.iter_mut().flatten() { window.resources = Resources([0; DIMENSIONS]); }
        let phase = |start, end, value| Window { start, end, resources: Resources([value; DIMENSIONS]) };
        row.windows[0][0] = phase(5, 7, 3);
        row.windows[0][1] = phase(7, 10, 5);
        row.windows[1][6] = phase(20, 23, 7);
        row.windows[1][7] = phase(20, 23, 0);
        row.windows[2][8] = phase(18, 20, 11);
        let rows = [(row, false)];
        let bound = |lo, hi| range_upper_bound(&rows, SelectedPositionBounds {
            blue_min: 5, blue_max: 9, daa_min: lo, daa_max: hi,
        }).unwrap();
        assert_eq!(bound(20, 22), Resources([12; DIMENSIONS]));
        assert_eq!(bound(19, 20), Resources([16; DIMENSIONS]));
        assert_eq!(bound(23, 25), Resources([5; DIMENSIONS]));
    }

    // A real Gen3-shaped input used as a prospective contract fixture. No
    // historical assignment ID or paid duty is converted by this test.
    fn publication_fixture() -> Reservation {
        let mut row = example();
        for (lanes, (start, end)) in row.windows.iter_mut().zip([(2163, 2184), (2189, 2213), (2277, 2309)]) {
            for window in lanes.iter_mut() { window.resources = Resources([0; DIMENSIONS]); }
            lanes[6] = Window { start, end, resources: Resources([0, 111_852, 7, 11, 13, 0]) };
            lanes[7] = Window { start, end, resources: Resources([0, 87_072, 17, 19, 23, 0]) };
            lanes[8] = Window { start: 1970, end: 2374, resources: Resources([0, 0, 0, 0, 0, 97]) };
        }
        row.windows[2][7].resources.0[1] = 87_132;
        row.windows[0][2] = Window { start: 4211, end: 4235, resources: Resources([0, 50_124, 0, 0, 0, 0]) };
        row.windows[0][5].end = 4323;
        row.windows[1][5].end = 4371;
        row
    }

    fn split_fixture(row: &mut Reservation) -> SplitWindows {
        let terms = SplitWindows::from_outer(row.windows.each_ref().map(|w| (w[7].start, w[7].end))).unwrap();
        row.bind_signed_split(&terms).unwrap();
        terms
    }

    #[test]
    fn new_and_original_wire_forms_remain_fixed_and_distinct() {
        let old = publication_fixture();
        let original_bytes = borsh::to_vec(&old).unwrap();
        let original_id = old.id();
        let original: Reservation = borsh::from_slice(&original_bytes).unwrap();
        assert!(original.split_windows().unwrap().is_none());
        assert_eq!(borsh::to_vec(&original).unwrap(), original_bytes);
        assert_eq!(original.id(), original_id);
        let mut new = old.clone();
        let terms = split_fixture(&mut new);
        let bytes = borsh::to_vec(&new).unwrap();
        assert_eq!((bytes.len(), original_bytes.len()), (WIRE_BYTES, WIRE_BYTES));
        assert_ne!(new.id(), original_id);
        let restored: Reservation = borsh::from_slice(&bytes).unwrap();
        assert_eq!(restored.split_windows().unwrap(), Some(terms));
        assert_eq!(restored.id(), new.id());
        assert_eq!(restored.last_possible_mining_close(4321, 2187, 10), Some(2188));
        assert_eq!(old.last_possible_mining_close(4321, 2187, 10), Some(2188));
        assert_eq!(restored.last_possible_service_daa(), 2308);
        let foreign = SplitWindows::from_outer([(2164, 2185), (2189, 2213), (2277, 2309)]).unwrap();
        assert!(new.bind_signed_split(&foreign).is_err());
        assert_eq!(borsh::to_vec(&new).unwrap(), bytes);
    }

    #[test]
    fn event_wire_keeps_legacy_bytes_and_retries_conditional_publication_without_holding_future_markers() {
        let old=publication_fixture();
        let mut ev=old.clone();
        let split=SplitWindows::from_outer(old.windows.each_ref().map(|w|(w[7].start,w[7].end))).unwrap();
        ev.bind_event(&split).unwrap();
        assert!(ev.event_linked() && !old.event_linked());
        assert_eq!(ev.split_windows().unwrap(),Some(split));
        assert_ne!(ev.id(),old.id());
        let bytes=borsh::to_vec(&ev).unwrap();
        assert_eq!(bytes.len(),WIRE_BYTES);
        let restored:Reservation=borsh::from_slice(&bytes).unwrap();
        for purpose in [RecoveryPurpose::Exec,RecoveryPurpose::Panel] {
            let phases=&ev.windows[purpose.ordinal() as usize];
            let close=phases[5].end-1;
            for (service,offset,phase) in [(Service::ShortFreeze,4,7),(Service::Release,5,6),(Service::Certificate,6,7)] {
                assert!(restored.event_permits(purpose,service,close+offset,ev.accepted_daa));
                assert!(!restored.event_permits(purpose,service,close+offset-1,ev.accepted_daa));
                assert!(!restored.event_permits(purpose,service,close+offset,phases[7].end));
                let e=ev.event_carrier_envelope(purpose,service).unwrap();
                assert_eq!((e.max_inputs,e.max_outputs,e.max_sig_ops),(1,1,1));
                assert!(e.max_payload_bytes>0 && e.max_signature_script_bytes>7000 && e.max_output_script_bytes>0);
                assert_eq!(e.max_storage_mass,phases[phase].resources.0[0].max(phases[phase].resources.0[1]));
                assert!(old.event_carrier_envelope(purpose,service).is_none());
            }
        }
        let mut visited=Vec::new();
        ev.visit_capacity_windows(|p,i,w,blue|if p==RecoveryPurpose::Exec && i>=6 && i<=7 {
            visited.push((i,w.start,w.end,blue));
        }).unwrap();
        let close=ev.windows[0][5].end-1;
        assert!(visited.is_empty());
        assert!(ev.event_permits(RecoveryPurpose::Exec,Service::Release,close+25,ev.accepted_daa));
        assert!(!ev.event_permits(RecoveryPurpose::Role,Service::ShortFreeze,close+4,ev.accepted_daa));
        assert!(ev.event_carrier_envelope(RecoveryPurpose::Role,Service::Release).is_none());
        let mut malformed=ev.clone();malformed.windows[1][6]=old.windows[1][6];
        assert!(malformed.split_windows().is_err());
    }

    #[test]
    fn both_capacity_readers_charge_signed_supply_and_preserve_old_overlaps() {
        let old = publication_fixture();
        let mut new = old.clone();
        split_fixture(&mut new);
        let bound = |rows: &[(Reservation, bool)], from, until| {
            range_upper_bound(rows, SelectedPositionBounds {
                blue_min: 4200, blue_max: u64::MAX, daa_min: from, daa_max: until,
            }).unwrap()
        };
        let old_rows = [(old.clone(), false)];
        let new_rows = [(new.clone(), false)];
        assert_eq!(bound(&old_rows, 2166, 2172).0, [0, 249_048, 24, 30, 36, 291]);
        assert_eq!(bound(&new_rows, 2166, 2172).0, [0, 161_976, 7, 11, 13, 291]);
        assert_eq!(bound(&new_rows, 2163, 2165).0, [0, 137_196, 17, 19, 23, 291]);
        assert_eq!(bound(&new_rows, 2173, 2183).0, [0, 137_196, 17, 19, 23, 291]);
        assert_eq!(bound(&new_rows, 2298, 2308).0, [0, 137_256, 17, 19, 23, 291]);
        assert_eq!(bound(&new_rows, 2309, 2373).0, [0, 50_124, 0, 0, 0, 291]);
        assert_eq!(bound(&new_rows, 2163, 2308).0[1] + 100_000 + 219_472, 481_448);
        assert_eq!(bound(&[(old.clone(), false), (new.clone(), false)], 2166, 2172).0[1], 411_024);
        for (row, expected) in [(old, 249_108), (new, 161_976)] {
            let mut calendar = Calendar::default();
            assert!(calendar.add(&row, 4200, 2163, false).unwrap());
            assert_eq!(calendar.peaks()[1], expected);
            let held = bound(&[(row, true)], 2700, 2710);
            assert_eq!(held.0[5], 291);
        }
    }

    #[test]
    fn malformed_or_mixed_split_rows_fail_all_peak_readers() {
        let mut row = publication_fixture();
        split_fixture(&mut row);
        row.windows[1][6].start = row.windows[1][7].start;
        assert!(row.split_windows().is_err());
        let mut calendar = Calendar::default();
        assert!(calendar.add(&row, 4200, 2163, false).is_err());
        assert!(calendar.blue.is_empty() && calendar.daa.is_empty());
        let bounds = SelectedPositionBounds { blue_min: 0, blue_max: u64::MAX, daa_min: 0, daa_max: u64::MAX };
        assert!(range_upper_bound(&[(row, false)], bounds).is_err());
    }

    #[test]
    fn unresolved_duty_retains_stock_and_wire_is_fixed_width() {
        let reservation = example();
        assert_eq!(borsh::to_vec(&reservation).unwrap().len(), WIRE_BYTES);
        assert_ne!(reservation.purpose_commitment(RecoveryPurpose::Exec), reservation.purpose_commitment(RecoveryPurpose::Panel));
        let mut calendar = Calendar::default();
        for (blue, daa) in [(0, 0), (0, 40), (40, 0), (40, 40)] {
            for pending in [false, true] {
                let mut probe = Calendar::default();
                assert_eq!(reservation.retained_at(blue, daa, pending).unwrap(), probe.add(&reservation, blue, daa, pending).unwrap());
            }
        }
        assert!(!calendar.add(&reservation, 40, 40, false).unwrap());
        assert!(calendar.add(&reservation, 40, 40, true).unwrap());
        assert_eq!(peak(calendar.daa), [3; DIMENSIONS]);
    }
}

#[cfg(test)]
mod joint_ready_storage_tests {
    use super::*;
    use crate::palw_tb1::vss_public::successor_ready::{JointReadyReceipt, RetainedReadyCut};

    #[test]
    fn split_consent_charges_four_complete_rows_above_legacy_role_stock() {
        let mut policy = TESTNET12_INITIAL_POLICY;
        let (mut low, mut high) = (0, policy.phases[2][8].0[5]);
        while low < high {
            let middle = low + (high - low) / 2;
            policy.phases[2][8].0[5] = middle;
            if policy.reserves_public_evidence(4) { high = middle; } else { low = middle + 1; }
        }
        let original = low;
        let row = (0u8, vec![0u8; 8 + 64 + 1], vec![0u8; 64]);
        let all_seats = 4 * borsh::to_vec(&row).unwrap().len() as u64;
        assert_eq!(all_seats, 584);
        policy.phases[2][8].0[5] = original;
        assert!(policy.reserves_public_evidence(4));
        assert!(!policy.reserves_split_consents(4));
        policy.phases[2][8].0[5] += all_seats - 1;
        assert!(!policy.reserves_split_consents(4));
        policy.phases[2][8].0[5] += 1;
        assert!(policy.reserves_split_consents(4));
    }

    #[test]
    fn release_index_does_not_spend_legacy_or_successor_storage_twice() {
        for (mut policy, has_gc2) in [
            (TESTNET12_INITIAL_POLICY, false), (TESTNET12_INITIAL_POLICY, true), (ORIGINAL_WINDOW_POLICY, true)
        ] {
            let covered = |p: &Policy| {
                if p.original_window || has_gc2 { p.reserves_schedule_consents(4) } else { p.reserves_public_evidence(4) }
            };
            let (mut low, mut high) = (0, policy.phases[2][8].0[5]);
            while low < high {
                let middle = low + (high - low) / 2;
                policy.phases[2][8].0[5] = middle;
                if covered(&policy) { high = middle; } else { low = middle + 1; }
            }
            policy.phases[2][8].0[5] = low + 206;
            assert!(covered(&policy));
            assert!(!policy.reserves_common_role_release_v2(4, has_gc2));
            policy.phases[2][8].0[5] += 1;
            assert!(policy.reserves_common_role_release_v2(4, has_gc2));
            assert!(!policy.reserves_common_role_release_v2(5, has_gc2));
        }
    }

    #[test]
    fn reserve_both_encoded_rows_when_all_dealers_are_ready() {
        let hash = Hash64::from_u64_word(1);
        let cut = RetainedReadyCut { round: hash, cut: hash, ends: [Some((hash, hash)); 4], holder_masks: [15; 4] };
        let receipt = JointReadyReceipt { block: hash, parent: hash, plan: hash, rounds: [cut.clone(), cut] };
        let rows = borsh::to_vec(&receipt).unwrap().len() + borsh::to_vec(&[hash; 3]).unwrap().len();
        assert_eq!(rows as u64, JOINT_READY_STATE_BYTES);
    }
}
