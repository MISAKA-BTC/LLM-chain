//! Prospective repeated-TB1 consent. A ROLE key opening is not itself consent
//! to these additional duties. This distinct tagged body is authorized by each
//! affected owner and operational key, then requires native dual-horizon holds.
use super::{
    ConsensusTimeMs, EXECUTION_CYCLE_MS, ExecutionRoundRefV2, FastFinalProfileV1, PAYLOAD_EXPIRE_MS, PREPARED_CYCLES_AHEAD, PurposeV2,
};
use crate::{
    Hash64,
    palw_state_v2::{PalwBondStatusV2, PalwChainStateV2},
    palw_tb1::stage_capacity::Resources,
};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};
use std::io;
use crate::config::params::Params;
pub mod certified;

pub const LEASE_TAG: &[u8; 8] = b"TB1CYL01";
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/cycle-lease/owner/v1";
pub const WORKER_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/cycle-lease/worker/v1";
pub const MAX_LEASE_CYCLES: u64 = 1_120;

/// Signed offsets before t0, from the start of the two-cycle preparation span.
/// These are a prospective capacity contract, not measured performance.
/// Phase cuts are inclusive; the following phase starts strictly after its cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparationPhasesV1 {
    pub lead_ms: u64,
    pub exchange_end_ms: u64,
    pub complaints_end_ms: u64,
    pub reveals_end_ms: u64,
    pub consistent_end_ms: u64,
    pub ready_end_ms: u64,
}

impl PreparationPhasesV1 {
    pub const CANDIDATE: Self = Self {
        lead_ms: PREPARED_CYCLES_AHEAD * EXECUTION_CYCLE_MS,
        exchange_end_ms: 180_000,
        complaints_end_ms: 360_000,
        reveals_end_ms: 540_000,
        consistent_end_ms: 720_000,
        ready_end_ms: 900_000,
    };

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.lead_ms != PREPARED_CYCLES_AHEAD * EXECUTION_CYCLE_MS
            || !(0 < self.exchange_end_ms
                && self.exchange_end_ms < self.complaints_end_ms
                && self.complaints_end_ms < self.reveals_end_ms
                && self.reveals_end_ms < self.consistent_end_ms
                && self.consistent_end_ms < self.ready_end_ms
                && self.ready_end_ms < self.lead_ms)
        {
            return Err("invalid finite cycle VSS phase calendar");
        }
        Ok(())
    }

    pub fn absolute(&self, start_ms: u64) -> Result<[u64; 6], &'static str> {
        self.validate()?;
        let preparation = start_ms.checked_sub(self.lead_ms).ok_or("cycle preparation clock underflow")?;
        let at = |offset| preparation.checked_add(offset).ok_or("cycle phase clock overflow");
        Ok([
            preparation,
            at(self.exchange_end_ms)?,
            at(self.complaints_end_ms)?,
            at(self.reveals_end_ms)?,
            at(self.consistent_end_ms)?,
            at(self.ready_end_ms)?,
        ])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleLeaseV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub source_anchor: Hash64,
    pub role_assignment: Hash64,
    pub role_epoch: u64,
    pub first_sequence: u64,
    pub end_sequence_exclusive: u64,
    /// Commitments to the existing selected operational keys, in seat order.
    pub operational_keys: [Hash64; 4],
    pub funding_intent: Hash64,
    pub capacity_reservation: Hash64,
    pub resources: Resources,
    /// A fresh real BMR1 reservation for EACH of the four consenting seats.
    pub per_seat_exposure_sompi: u64,
    pub phases: PreparationPhasesV1,
    pub original_service_until_exclusive_daa: u64,
    pub original_evidence_until_exclusive_daa: u64,
    pub coverage_until_ms: u64,
}

/// The sequence schedule must move forward across ROLE handovers. A gap is
/// allowed (no intake). Within a term several disjoint grants can be prepared
/// in either order. Never consult the current ROLE to interpret an old grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct ResidentIntake {
    first: u64,
    end: u64,
    pub(crate) epoch: u64,
    pub(crate) assignment: Hash64,
}

impl ResidentIntake {
    pub(crate) fn precedes(self, next: Self) -> bool {
        self.end <= next.first
            && self.epoch <= next.epoch
            && (self.epoch == next.epoch) == (self.assignment == next.assignment)
    }
}

impl CycleLeaseV1 {
    pub const INDEPENDENT: u16 = 2;

    pub const RESIDENT: u16 = 3;

    /// Separate owner/worker consent to start preparation at a selected
    /// successor certificate. Never grants Job intake before handover.
    pub const CERTIFIED_SUCCESSOR: u16 = 4;
    pub const fn resident_version(version: u16) -> bool {
        matches!(version, Self::RESIDENT | Self::CERTIFIED_SUCCESSOR)
    }
    pub const fn resident(&self) -> bool { Self::resident_version(self.version) }
    /// The preparation span is two cycles, with two further cycles for
    /// authorization. Never replace the signed lower bound by a moving tip.
    pub const fn preparation_floor(source_sequence: u64) -> Option<u64> {
        source_sequence.checked_add(PREPARED_CYCLES_AHEAD + 2)
    }

    /// The consent covers a new independent pair within the first term.
    pub const fn initial_resident(&self) -> bool {
        self.version == Self::RESIDENT && self.role_epoch == 1
    }
    pub fn independent(&self) -> bool { self.version == Self::INDEPENDENT || self.resident() }

    pub fn owner_domain(&self) -> &'static [u8] {
        match self.version {
            Self::RESIDENT => b"MISAKA/PALW/TB1/resident/owner/v3",
            Self::CERTIFIED_SUCCESSOR => b"MISAKA/PALW/TB1/certified/owner/v4",
            Self::INDEPENDENT => b"MISAKA/PALW/TB1/independent/owner/v2",
            _ => OWNER_DOMAIN,
        }
    }
    pub fn worker_domain(&self) -> &'static [u8] {
        match self.version {
            Self::RESIDENT => b"MISAKA/PALW/TB1/resident/worker/v3",
            Self::CERTIFIED_SUCCESSOR => b"MISAKA/PALW/TB1/certified/worker/v4",
            Self::INDEPENDENT => b"MISAKA/PALW/TB1/independent/worker/v2",
            _ => WORKER_DOMAIN,
        }
    }

    // V2 and V3 have separate half-open intakes. A later cut does not relax
    // the selected Ready, stable freeze, share or publication requirements.
    pub const RESIDENT_CLOSE_LEAD_MS: u64 = 30_000;

    fn independent_cut(version: u16, start: u64) -> Result<u64, &'static str> {
        let lead = match version {
            Self::INDEPENDENT => 60_000,
            Self::RESIDENT | Self::CERTIFIED_SUCCESSOR => Self::RESIDENT_CLOSE_LEAD_MS,
            _ => return Err("no independent intake for this lease version"),
        };
        start.checked_sub(lead).ok_or("independent intake underflow")
    }

    pub fn intake_cut(&self, profile: &FastFinalProfileV1, n: u64) -> Result<u64, &'static str> {
        let start = profile.cycle_start(n)?;
        if self.version == 1 { return Ok(self.phases.absolute(start)?[0]); }
        Self::independent_cut(self.version, start)
    }

    pub fn intake_sequence(profile: &FastFinalProfileV1, clock: ConsensusTimeMs) -> Result<u64, &'static str> {
        Self::intake_sequence_for(Self::INDEPENDENT, profile, clock)
    }

    pub fn intake_sequence_for(version: u16, profile: &FastFinalProfileV1, clock: ConsensusTimeMs) -> Result<u64, &'static str> {
        let current = profile.cycle_at(clock).ok_or("intake before origin")?;
        let next = current.checked_add(1).ok_or("intake sequence overflow")?;
        let cut = Self::independent_cut(version, profile.cycle_start(next)?)?;
        let n = next.checked_add(u64::from(clock.0 >= cut)).ok_or("intake overflow")?;
        profile.cycle_start(n)?;
        Ok(n)
    }

    pub(crate) fn resident_intake(&self) -> Option<ResidentIntake> {
        self.resident().then_some(ResidentIntake {
            first: self.first_sequence,
            end: self.end_sequence_exclusive,
            epoch: self.role_epoch,
            assignment: self.role_assignment,
        })
    }

    pub fn conflicts(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (self.resident_intake(), other.resident_intake()) {
            return !(a.precedes(b) || b.precedes(a));
        }
        (self.independent() || other.independent() || self.role_assignment == other.role_assignment)
            && self.first_sequence < other.end_sequence_exclusive && other.first_sequence < self.end_sequence_exclusive
    }

    pub const WIRE_BYTES: usize = 2 + 10 * 64 + 7 * 8 + 6 * 8 + 6 * 8;
    pub const SIGNED_BYTES: usize = LEASE_TAG.len() + Self::WIRE_BYTES;
    pub const PAYLOAD_BYTES: usize = Self::SIGNED_BYTES + 8 * crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

    pub fn id(&self) -> Hash64 {
        let domain: &[u8] = if self.version == Self::CERTIFIED_SUCCESSOR {
            b"MISAKA/PALW/TB1/certified/lease/v4"
        } else if self.version == Self::RESIDENT {
            b"MISAKA/PALW/TB1/resident/lease/v3"
        } else {
            b"MISAKA/PALW/FastFinal600/cycle-lease/id/v1"
        };
        let mut hash = Sha3_512::new().chain_update(domain);
        if self.resident() {
            hash.update(Self::RESIDENT_CLOSE_LEAD_MS.to_le_bytes());
        }
        hash.update(borsh::to_vec(self).expect("fixed cycle lease"));
        Hash64::from_bytes(hash.finalize().into())
    }

    /// The intent preimage excludes both derived identifiers. Thus owner consent
    /// binds exact amount/resources/scope without a registration self-reference.
    fn intent_id(&self, domain: &[u8]) -> Hash64 {
        let mut body = *self;
        body.funding_intent = Hash64::default();
        body.capacity_reservation = Hash64::default();
        Hash64::from_bytes(
            Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(&body).expect("fixed cycle intent")).finalize().into(),
        )
    }

    pub fn funding_intent_id(&self) -> Hash64 {
        self.intent_id(b"MISAKA/PALW/FastFinal600/cycle-funding-intent/v1")
    }

    pub fn capacity_reservation_id(&self) -> Hash64 {
        self.intent_id(b"MISAKA/PALW/FastFinal600/cycle-capacity-intent/v1")
    }

    pub fn seal_intents(&mut self) {
        self.funding_intent = self.funding_intent_id();
        self.capacity_reservation = self.capacity_reservation_id();
    }

    pub fn validate(&self, profile: &FastFinalProfileV1) -> Result<(), &'static str> {
        profile.validate()?;
        self.phases.validate()?;
        let count = self
            .end_sequence_exclusive
            .checked_sub(self.first_sequence)
            .filter(|n| (1..=MAX_LEASE_CYCLES).contains(n))
            .ok_or("cycle lease is empty or unbounded")?;
        let last = self.first_sequence.checked_add(count - 1).ok_or("cycle lease range overflow")?;
        let last_start = profile.cycle_start(last)?;
        if (self.version != 1 && !self.independent())
            || (self.independent() && (profile.review.is_none() || self.phases != PreparationPhasesV1::CANDIDATE))
            || (self.resident() && self.role_epoch == 0)
            || self.profile != profile.id()
            || self.network != profile.network
            || [self.source_anchor, self.role_assignment, self.funding_intent, self.capacity_reservation].contains(&Hash64::default())
            || self.operational_keys.contains(&Hash64::default())
            || self.operational_keys.iter().copied().collect::<std::collections::BTreeSet<_>>().len() != 4
            || self.resources.0.contains(&0)
            || self.per_seat_exposure_sompi == 0
            || self.funding_intent != self.funding_intent_id()
            || self.capacity_reservation != self.capacity_reservation_id()
            || self.original_service_until_exclusive_daa == 0
            || self.original_service_until_exclusive_daa >= self.original_evidence_until_exclusive_daa
            || self.original_evidence_until_exclusive_daa == u64::MAX
            || last_start.checked_add(PAYLOAD_EXPIRE_MS).is_none_or(|end| end > self.coverage_until_ms)
        {
            return Err("invalid signed repeated-cycle duty or coverage");
        }
        let preparation = self.phases.absolute(profile.cycle_start(self.first_sequence)?)?[0];
        if preparation < profile.origin_ms {
            return Err("cycle preparation precedes the adopted carrier origin");
        }
        Ok(())
    }

    pub fn message(&self) -> Vec<u8> {
        let mut bytes = LEASE_TAG.to_vec();
        bytes.extend(borsh::to_vec(self).expect("fixed cycle lease"));
        bytes
    }

    pub fn admits_sequence(&self, sequence: u64) -> bool {
        (self.first_sequence..self.end_sequence_exclusive).contains(&sequence)
    }
}

/// Returned only after all existing ROLE identities and all eight signatures
/// were checked. This is consent, not evidence that budgets were reserved.
pub struct VerifiedCycleConsent {
    lease: CycleLeaseV1,
}

impl VerifiedCycleConsent {
    pub fn lease(&self) -> &CycleLeaseV1 {
        &self.lease
    }
}

/// Recheck the original duties against a selected state at the actual
/// inclusion clock. This never proves that a signed source is an ancestor.
pub(crate) fn check_selected_duty(
    params: Option<&Params>, admission: Option<(u64, u64)>,
    profile: &FastFinalProfileV1,
    state: &PalwChainStateV2,
    clock: ConsensusTimeMs,
    lease: &CycleLeaseV1,
) -> io::Result<()> {
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
    lease.validate(profile).map_err(invalid)?;
    let point = state.last_point().ok_or_else(|| invalid("cycle lease lacks selected parent"))?;
    if lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
        let params = params.ok_or_else(|| invalid("certified lease requires the selected network parameters"))?;
        certified::check_selected(params, state, lease, admission)?;
    } else {
        let epoch = crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch::from_state(state)?
            .ok_or_else(|| invalid("cycle lease lacks authorized ROLE epoch"))?;
        if epoch.direct_initial() && (!lease.initial_resident() || lease.source_anchor != epoch.activated_at) {
            return Err(invalid("direct TB1 duty requires resident consent from its own selected start"));
        }
        // Standalone consent verification has no network, so it can only
        // verify the message. Native preflight and admission always pass Params.
        if lease.initial_resident() && let Some(params) = params {
            crate::palw_tb1::publication::initial::source_block(state, params, &epoch)?;
        }
        if epoch.assignment != lease.role_assignment || epoch.epoch_number != lease.role_epoch {
            return Err(invalid("cycle lease scope differs from selected ROLE"));
        }
    }
    let duty = state
        .tb1_common_service_duty(lease.role_assignment)
        .map_err(io::Error::other)?
        .ok_or_else(|| invalid("cycle lease lacks funded ROLE duty"))?;
    let first_phase = lease.phases.absolute(profile.cycle_start(lease.first_sequence).map_err(invalid)?).map_err(invalid)?[0];
    if !profile.active_at(point.daa_score)
        || duty.service_until_exclusive != lease.original_service_until_exclusive_daa
        || duty.evidence_until_exclusive != lease.original_evidence_until_exclusive_daa
        || point.daa_score >= duty.service_until_exclusive
        || clock.0 > first_phase
    {
        return Err(invalid("cycle lease scope differs from selected original ROLE duties or preparation deadline"));
    }
    for seat in 0..4 {
        let binding = state.tb1_common_duty_keys(lease.role_assignment, seat as u8)?
            .ok_or_else(|| invalid("missing original ROLE operational key"))?;
        let (operator, bond_key) = duty.seats[seat];
        let bond = state.bond(&bond_key).ok_or_else(|| invalid("cycle lease owner bond is missing"))?;
        if binding.operator != operator || binding.bond != bond_key || bond.operator_id != operator
            || !matches!(bond.status, PalwBondStatusV2::Active)
            || super::permit::owner_key_commitment(&binding.signing_key) != lease.operational_keys[seat] {
            return Err(invalid("cycle lease owner or operational key differs from selected ROLE"));
        }
    }
    Ok(())
}

/// Validate an unsigned proposal at its authenticated source before owners
/// authorize it. The caller must separately recheck current funds/capacity.
pub(crate) fn check_source_unsigned(
    params: Option<&Params>,
    profile: &FastFinalProfileV1,
    state: &PalwChainStateV2,
    clock: ConsensusTimeMs,
    lease: &CycleLeaseV1,
) -> io::Result<()> {
    if state.last_point().is_none_or(|point| point.block != lease.source_anchor) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "cycle lease source state mismatch"));
    }
    check_selected_duty(params, None, profile, state, clock, lease)
}

/// Verify a new scope against its exact already accepted source. Existing
/// KEY06 bytes are never reinterpreted as signatures over this lease.
pub fn verify_consent(
    profile: &FastFinalProfileV1,
    state: &PalwChainStateV2,
    clock: ConsensusTimeMs,
    payload: &[u8],
) -> io::Result<VerifiedCycleConsent> {
    verify_consent_at(None, profile, state, clock, payload)
}

pub(crate) fn verify_consent_at(
    params: Option<&Params>, profile: &FastFinalProfileV1, state: &PalwChainStateV2,
    clock: ConsensusTimeMs, payload: &[u8],
) -> io::Result<VerifiedCycleConsent> {
    use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
    if payload.len() != CycleLeaseV1::PAYLOAD_BYTES || !payload.starts_with(LEASE_TAG) {
        return Err(invalid("invalid repeated-cycle lease frame"));
    }
    let (message, proofs) = payload.split_at(CycleLeaseV1::SIGNED_BYTES);
    let lease: CycleLeaseV1 =
        borsh::from_slice(&message[LEASE_TAG.len()..]).map_err(|_| invalid("invalid repeated-cycle lease encoding"))?;
    check_source_unsigned(params, profile, state, clock, &lease)?;
    let duty = state.tb1_common_service_duty(lease.role_assignment).map_err(io::Error::other)?
        .ok_or_else(|| invalid("cycle lease lacks funded ROLE duty"))?;
    let signature_bytes = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
    for seat in 0..4 {
        let binding = state
            .tb1_common_duty_keys(lease.role_assignment, seat as u8)?
            .ok_or_else(|| invalid("missing original ROLE operational key"))?;
        let (operator, bond_key) = duty.seats[seat];
        let bond = state.bond(&bond_key).ok_or_else(|| invalid("cycle lease owner bond is missing"))?;
        if binding.operator != operator
            || binding.bond != bond_key
            || bond.operator_id != operator
            || !matches!(bond.status, PalwBondStatusV2::Active)
            || super::permit::owner_key_commitment(&binding.signing_key) != lease.operational_keys[seat]
        {
            return Err(invalid("cycle lease owner or operational key differs from selected ROLE"));
        }
        let owner_key: [u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN] =
            bond.pubkey.as_slice().try_into().map_err(|_| invalid("invalid ML-DSA-87 owner key"))?;
        for (key, domain, proof_index) in [(owner_key, lease.owner_domain(), seat * 2), (binding.signing_key, lease.worker_domain(), seat * 2 + 1)] {
            let raw: [u8; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN] = proofs
                [proof_index * signature_bytes..(proof_index + 1) * signature_bytes]
                .try_into()
                .map_err(|_| invalid("invalid cycle consent signature size"))?;
            misaka_pq_auth::ml87::verify_portable(&MLDSA87VerificationKey::new(key), message, domain, &MLDSA87Signature::new(raw))
                .map_err(|_| invalid("invalid ML-DSA-87 cycle duty consent"))?;
        }
    }
    Ok(VerifiedCycleConsent { lease })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CyclePlanV1 {
    pub version: u16,
    pub lease: Hash64,
    pub cycle_sequence: u64,
    pub source_anchor: Hash64,
    pub registration_set: Hash64,
    pub exec_context: Hash64,
    pub panel_context: Hash64,
}

impl CyclePlanV1 {
    pub const INDEPENDENT: u16 = 3;

    pub fn is_execution(&self) -> bool { matches!(self.version, 1 | Self::INDEPENDENT) }

    /// This subprofile is signed by the lease version and its base profile.
    /// registration_set here commits the duty, never the later consumer set.
    pub fn independent(lease: &CycleLeaseV1, n: u64) -> Result<Self, &'static str> {
        if !lease.independent() || !lease.admits_sequence(n) { return Err("outside independent duty"); }
        let id = lease.id();
        let domain: &[u8] = if lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
            b"MISAKA/PALW/TB1/certified/profile/v4"
        } else if lease.version == CycleLeaseV1::RESIDENT {
            b"MISAKA/PALW/TB1/resident/profile/v3"
        } else {
            b"MISAKA/PALW/TB1/independent/profile/v2"
        };
        let context = |purpose: &[u8]| Hash64::from_bytes(Sha3_512::new()
            .chain_update(domain)
            .chain_update(lease.profile.as_byte_slice()).chain_update(id.as_byte_slice())
            .chain_update(n.to_le_bytes()).chain_update(purpose).finalize().into());
        Ok(Self { version: Self::INDEPENDENT, lease: id, cycle_sequence: n, source_anchor: lease.source_anchor,
            registration_set: context(b"duty"), exec_context: context(b"EXEC"), panel_context: context(b"PANEL") })
    }


    pub fn round_refs(&self, lease: &CycleLeaseV1, profile: &FastFinalProfileV1) -> Result<[ExecutionRoundRefV2; 2], &'static str> {
        lease.validate(profile)?;
        let expected = if lease.independent() { Self::independent(lease, self.cycle_sequence)? } else { Self { version: 1, ..*self } };
        if *self != expected
            || self.lease != lease.id()
            || !lease.admits_sequence(self.cycle_sequence)
            || [self.source_anchor, self.registration_set, self.exec_context, self.panel_context].contains(&Hash64::default())
            || self.exec_context == self.panel_context
        {
            return Err("cycle plan differs from its bounded lease or independent context");
        }
        let start_ms = profile.cycle_start(self.cycle_sequence)?;
        let end_exclusive_ms = start_ms.checked_add(EXECUTION_CYCLE_MS).ok_or("cycle end overflow")?;
        let context = |purpose: PurposeV2, fresh: Hash64| {
            Hash64::from_bytes(
                Sha3_512::new()
                    .chain_update(b"MISAKA/PALW/FastFinal600/cycle-context/v1")
                    .chain_update(self.lease.as_byte_slice())
                    .chain_update(self.registration_set.as_byte_slice())
                    .chain_update(purpose.domain())
                    .chain_update(fresh.as_byte_slice())
                    .finalize()
                    .into(),
            )
        };
        Ok([(PurposeV2::Exec, self.exec_context), (PurposeV2::Panel, self.panel_context)].map(|(purpose, fresh)| {
            ExecutionRoundRefV2 {
                version: 2,
                network: lease.network,
                profile: lease.profile,
                role_assignment: lease.role_assignment,
                role_epoch: lease.role_epoch,
                cycle_sequence: self.cycle_sequence,
                purpose,
                source_anchor: self.source_anchor,
                context_commitment: context(purpose, fresh),
                start_ms,
                end_exclusive_ms,
            }
        }))
    }
}

crate::palw_native_resource_v1::native_struct!(PreparationPhasesV1; lead_ms, exchange_end_ms, complaints_end_ms,
    reveals_end_ms, consistent_end_ms, ready_end_ms);
crate::palw_native_resource_v1::native_struct!(CycleLeaseV1; version, network, profile, source_anchor,
    role_assignment, role_epoch, first_sequence, end_sequence_exclusive, operational_keys, funding_intent,
    capacity_reservation, resources, per_seat_exposure_sompi, phases, original_service_until_exclusive_daa,
    original_evidence_until_exclusive_daa, coverage_until_ms);
crate::palw_native_resource_v1::native_struct!(VerifiedCycleConsent; lease);
crate::palw_native_resource_v1::native_struct!(CyclePlanV1; version, lease, cycle_sequence, source_anchor,
    registration_set, exec_context, panel_context);

crate::palw_native_resource_v1::wire::wire_struct!(CyclePlanV1;u16,Hash64,u64,Hash64,Hash64,Hash64,Hash64);
crate::palw_native_resource_v1::wire::wire_struct!(PreparationPhasesV1;u64,u64,u64,u64,u64,u64);
crate::palw_native_resource_v1::wire::wire_struct!(CycleLeaseV1;u16,Hash64,Hash64,Hash64,Hash64,
    u64,u64,u64,[Hash64;4],Hash64,Hash64,[u64;6],u64,PreparationPhasesV1,u64,u64,u64);
