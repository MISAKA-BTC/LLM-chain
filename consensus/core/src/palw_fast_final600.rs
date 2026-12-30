//! Candidate contracts for 600s starts and a mean natural win interval of 600s.
//!
//! Parsing a contract grants no authority. Native acceptance still requires an
//! adopted profile, independently accepted TB1 rounds and existing resource and
//! funding reservations. No public preset enables this profile.
use crate::Hash64;
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};

pub mod cycle;
pub mod offer;
pub mod panel;
pub mod permit;
pub mod registration;
#[cfg(test)]
mod tests;

pub const PROFILE_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/600s/profile/v1";
/// Adopted start cadence. Natural winners are observed separately; zero or
/// multiple winners per cycle are valid and no maximum Final gap is promised.
pub const EXECUTION_CYCLE_MS: u64 = 600_000;
pub const MEAN_NATURAL_WIN_INTERVAL_MS: u64 = crate::palw_minimal_economics_v1::EXPECTED_WIN_INTERVAL_MS;
pub const PUBLIC_REFUTATION_WINDOW_MS: u64 = 21_600_000;
pub const CLOCK_OBSERVATION_ERROR_MS: u64 = 15_000;
pub const EXEC_RELEASE_END_MS: u64 = 30_000;
pub const INFERENCE_BUDGET_MS: u64 = 180_000;
pub const ORIGINAL_WINDOW_MS: [u64; 2] = [210_000, 240_000];
pub const PANEL_READY_END_MS: u64 = 270_000;
pub const G14_REEXECUTION_BUDGET_MS: u64 = 180_000;
pub const G14_READY_END_MS: u64 = 480_000;
pub const FINAL_WINDOW_MS: [u64; 2] = [480_000, 510_000];
pub const NOTICE_WIDTH_MS: u64 = 14_430_000;
pub const COURT_HARD_END_MS: u64 = 19_800_000;
pub const MARKET_END_MS: u64 = 20_100_000;
pub const RELEASE_END_MS: u64 = 21_000_000;
pub const PHYSICAL_GC_END_MS: u64 = 21_570_000;
pub const PAYLOAD_EXPIRE_MS: u64 = 21_600_000;
pub const PREPARED_CYCLES_AHEAD: u64 = 2;
/// The implemented native path supports these explicit policy versions only.
/// This checks configuration completeness, not the authority of any Job, TB1
/// certificate, supplied opening or source proof; their native issuers still
/// authenticate each action against its original selected-state contract.
pub fn native_activation_ready(profile: &FastFinalProfileV1) -> Result<(), &'static str> {
    profile.validate()?;
    let (Some(_), Some(_), Some(_), Some(review)) =
        (profile.economics, profile.meter, profile.retarget, profile.review)
    else {
        return Err("MinimalGC2 activation requires CCU, target and complete review policies");
    };
    if review.candidate_rules != crate::palw_minimal_review_v1::hash_order_rule_id()
        || review.response_timeout_ms == u64::MAX
        || (review.max_replacements > 0 && review.replacement_fee_cap_sompi.contains(&0))
    {
        return Err("MinimalGC2 activation requires the implemented candidate order and finite funded replacement policy");
    }
    let probe_service = u64::from(review.supply.probes_per_tree).checked_mul(4)
        .and_then(|n| n.checked_mul(profile.court.claim_service_interval_ms().ok()?))
        .ok_or("MinimalGC2 initial supply service bound overflows")?;
    if probe_service >= review.supply.startup_timeout_ms {
        return Err("MinimalGC2 initial supply cannot fit its explicit protected service interval");
    }
    // The certificates overlap. Each role's actual response windows,
    // including every funded replacement, precede the supply startup.
    let first_supply = crate::palw_state_v2::minimal_review::review_supply_end(&review, profile.origin_ms)
        .ok_or("MinimalGC2 review and initial supply clocks overflow")?;
    profile.court.stages(first_supply)?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_native_profile() -> FastFinalProfileV1 { tests::profile() }

/// Deliberately distinct from DAA, blue score and a local wall clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(transparent)]
pub struct ConsensusTimeMs(pub u64);

/// Candidate deployment commitments for natural model-target trials.
/// Legacy signed Ticket targets retain their own contract path.
/// Exact service clocks and consumer activation require adopted policies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct FastFinalProfileV1 {
    pub network: Hash64,
    pub activation_daa: u64,
    pub origin_ms: u64,
    pub capacity_commitment: Hash64,
    pub carrier_policy: Hash64,
    pub job_class: Hash64,
    pub max_payload_bytes: u64,
    pub court: crate::palw_tb1::winner_capacity::fast_court::FastCourtPolicyV1,
    pub economics: Option<crate::palw_minimal_economics_v1::MinimalEconomicsPolicyV1>,
    pub meter: Option<crate::palw_canonical_ccu_v1::CanonicalMeterPolicyV1>,
    pub retarget: Option<crate::palw_natural_target_v1::NaturalTargetPolicyV1>,
    pub max_jobs_per_cycle: u64,
    pub review: Option<crate::palw_minimal_review_v1::MinimalReviewPolicyV1>,
}

impl FastFinalProfileV1 {
    /// Explicit opt-in for a new profile. A fixed model ID remains a singleton.
    /// The policy commitment is never an actual model ID in a Job or EXEC.
    /// Keep the concrete class in both signed bodies, and authenticate it
    /// independently at source, intake and EXEC via the selected model record.
    pub fn admitted_classes_policy_id(&self) -> Hash64 {
        let mut scope = *self;
        scope.job_class = Hash64::default();
        crate::palw_canonical_ccu_v1::digest(b"MISAKA/PALW/FastFinal600/admitted-classes/v1", &scope)
    }

    /// New explicit profile only. The cycle reserves the common capacity,
    /// while every Job also commits its own geometry and actual quote limits.
    pub fn admitted_resources_policy_id(&self) -> Hash64 {
        let mut scope = *self;
        scope.job_class = Hash64::default();
        crate::palw_canonical_ccu_v1::digest(b"MISAKA/PALW/FastFinal600/admitted-classes/v2", &scope)
    }

    pub fn uses_job_resources(&self) -> bool {
        self.job_class == self.admitted_resources_policy_id()
    }

    pub fn uses_admitted_classes(&self) -> bool {
        self.job_class == self.admitted_classes_policy_id() || self.uses_job_resources()
    }

    /// Structural check only. This must never substitute for verified_model_work.
    pub fn permits_job_class(&self, class: Hash64) -> bool {
        if class == Hash64::default() { return false; }
        if self.uses_admitted_classes() {
            class != self.job_class && self.validate_native_activation().is_ok()
        } else {
            class == self.job_class
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        self.court.validate()?;
        if let Some(policy) = self.economics {
            policy.validate()?;
        }
        if let Some(policy) = self.review {
            policy.validate()?;
            if policy.clock_policy != self.carrier_policy { return Err("review clock differs from the adopted schedule"); }
        }
        if let Some(meter) = self.meter { meter.validate()?; }
        if let Some(retarget) = self.retarget {
            retarget.validate()?;
            if retarget.clock_policy != self.carrier_policy { return Err("retarget clock differs from the adopted schedule"); }
        }
        match (self.economics, self.meter, self.retarget) {
            (Some(e),Some(m),Some(_)) if e.meter == m.id() && e.reference_job == m.reference_job_id()
                && e.work_unit == m.work_unit => {},
            (None,None,None) => {},
            _ => return Err("incomplete or inconsistent common CCU/target profile"),
        }
        if [self.network, self.capacity_commitment, self.carrier_policy, self.job_class].contains(&Hash64::default())
            || self.activation_daa == 0
            || self.activation_daa == u64::MAX
            || self.max_payload_bytes == 0
            || self.max_jobs_per_cycle == 0
            || self.origin_ms.checked_add(PAYLOAD_EXPIRE_MS).is_none()
        {
            return Err("invalid FastFinal600 profile commitments or finite limits");
        }
        Ok(())
    }

    /// Activation requires every explicitly adopted new contract policy.
    /// Incomplete profiles may still be decoded for inspection and old test
    /// vectors, but cannot authorize any native Job or monetary effect.
    pub fn validate_native_activation(&self) -> Result<(), &'static str> {
        native_activation_ready(self)
    }

    pub fn id(&self) -> Hash64 {
        let fixed =
            [EXECUTION_CYCLE_MS, MEAN_NATURAL_WIN_INTERVAL_MS, PUBLIC_REFUTATION_WINDOW_MS, PREPARED_CYCLES_AHEAD];
        let mut hash =
            Sha3_512::new().chain_update(PROFILE_DOMAIN).chain_update(borsh::to_vec(self).expect("fixed-width MinimalGC2 profile"));
        for value in fixed {
            hash.update(value.to_le_bytes());
        }
        Hash64::from_bytes(hash.finalize().into())
    }

    pub fn active_at(&self, daa: u64) -> bool {
        self.validate_native_activation().is_ok() && daa >= self.activation_daa
    }

    pub fn cycle_start(&self, sequence: u64) -> Result<u64, &'static str> {
        self.validate()?;
        sequence
            .checked_mul(EXECUTION_CYCLE_MS)
            .and_then(|delta| self.origin_ms.checked_add(delta))
            .ok_or("FastFinal600 cycle clock overflow")
    }

    /// Convert an authenticated SCHEDULE cursor exactly once. A DAA,
    /// selected-edge count or local wall time is never an elapsed cursor.
    pub(crate) fn consensus_time(&self, elapsed_ms: u64) -> Result<ConsensusTimeMs, &'static str> {
        self.origin_ms.checked_add(elapsed_ms).map(ConsensusTimeMs).ok_or("FastFinal600 absolute clock overflow")
    }

    pub fn cycle_at(&self, clock: ConsensusTimeMs) -> Option<u64> {
        self.validate().ok()?;
        clock.0.checked_sub(self.origin_ms).map(|elapsed| elapsed / EXECUTION_CYCLE_MS)
    }

    pub fn preparation_range(&self, clock: ConsensusTimeMs) -> Option<std::ops::RangeInclusive<u64>> {
        let current = self.cycle_at(clock)?;
        Some(current..=current.checked_add(PREPARED_CYCLES_AHEAD)?)
    }
}

/// Purpose has its own domain. It is never encoded by replacing a cycle number
/// with an ordinal of EXEC, PANEL, ROLE or Gate C.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub enum PurposeV2 {
    Exec,
    Panel,
    Role,
    GateC,
    Market(u16),
}

impl PurposeV2 {
    pub fn domain(self) -> &'static [u8] {
        match self {
            Self::Exec => b"EXEC",
            Self::Panel => b"PANEL",
            Self::Role => b"ROLE",
            Self::GateC => b"GC2",
            Self::Market(_) => b"T13-MARKET-1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionRoundRefV2 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub role_assignment: Hash64,
    pub role_epoch: u64,
    pub cycle_sequence: u64,
    pub purpose: PurposeV2,
    pub source_anchor: Hash64,
    pub context_commitment: Hash64,
    pub start_ms: u64,
    pub end_exclusive_ms: u64,
}

impl ExecutionRoundRefV2 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 2 || matches!(self.purpose, PurposeV2::Market(i) if i >= 2560)
            || [self.network, self.profile, self.role_assignment, self.source_anchor, self.context_commitment]
                .contains(&Hash64::default())
            || self.start_ms >= self.end_exclusive_ms
        {
            return Err("invalid independent execution round reference");
        }
        Ok(())
    }

    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/TB1/execution-round/v2")
                .chain_update(borsh::to_vec(self).expect("fixed-width execution round"))
                .chain_update(self.purpose.domain())
                .finalize()
                .into(),
        )
    }

    pub fn check_cycle(&self, terms: &CycleTermsV1, purpose: PurposeV2) -> Result<(), &'static str> {
        self.validate()?;
        terms.validate()?;
        if self.network != terms.network
            || self.profile != terms.profile
            || self.role_assignment != terms.role_assignment
            || self.role_epoch != terms.role_epoch
            || self.cycle_sequence != terms.cycle_sequence
            || self.purpose != purpose
            || self.source_anchor != terms.source_anchor
            || self.start_ms != terms.cycle_start_ms
            || self.end_exclusive_ms != terms.cycle_start_ms.checked_add(EXECUTION_CYCLE_MS).ok_or("cycle clock overflow")?
            || match purpose {
                PurposeV2::Exec => self.id() != terms.exec_round,
                PurposeV2::Panel => self.id() != terms.panel_round,
                _ => true,
            }
        {
            return Err("round differs from signed execution cycle");
        }
        Ok(())
    }
}

/// Immutable fields signed before any honest EXEC share is released.
/// Registration admission must authenticate all referenced ledger records;
/// nonzero identifiers alone never establish a reservation or a TB1 release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleTermsV1 {
    pub version: u16,
    pub profile: Hash64,
    pub network: Hash64,
    pub origin_ms: u64,
    pub cycle_sequence: u64,
    pub cycle_start_ms: u64,
    pub role_assignment: Hash64,
    pub role_epoch: u64,
    /// Independent RoundRefV2 IDs, not the old native mining-round hash.
    pub exec_round: Hash64,
    pub panel_round: Hash64,
    /// Round source fixed before EXEC. Legacy plans bind the frozen queue
    /// parent and independent plans bind the earlier signed lease parent.
    pub source_anchor: Hash64,
    /// Root over immutable inner job offers, excluding these outer wrappers.
    pub registration_set: Hash64,
    /// Prior funded intent; the eventual native close reservation has its own ID.
    pub funding_reservation: Hash64,
    pub resource_envelope: Hash64,
    pub job_class: Hash64,
    pub max_payload_bytes: u64,
    pub court_policy: Hash64,
}

impl CycleTermsV1 {
    pub const WIRE_BYTES: usize = 2 + 11 * 64 + 5 * 8;

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1
            || self.max_payload_bytes == 0
            || [
                self.profile,
                self.network,
                self.role_assignment,
                self.exec_round,
                self.panel_round,
                self.source_anchor,
                self.registration_set,
                self.funding_reservation,
                self.resource_envelope,
                self.job_class,
                self.court_policy,
            ]
            .contains(&Hash64::default())
            || self.exec_round == self.panel_round
            || self.cycle_sequence.checked_mul(EXECUTION_CYCLE_MS).and_then(|delta| self.origin_ms.checked_add(delta))
                != Some(self.cycle_start_ms)
        {
            return Err("invalid signed FastFinal600 cycle");
        }
        self.calendar()?;
        Ok(())
    }

    pub fn check_profile(&self, profile: &FastFinalProfileV1, accepted_daa: u64) -> Result<(), &'static str> {
        self.validate()?;
        profile.validate()?;
        if !profile.active_at(accepted_daa)
            || self.profile != profile.id()
            || self.network != profile.network
            || self.origin_ms != profile.origin_ms
            || !profile.permits_job_class(self.job_class)
            || self.max_payload_bytes > profile.max_payload_bytes
            || self.resource_envelope != profile.capacity_commitment
            || self.court_policy != profile.court.id()
        {
            return Err("signed FastFinal600 cycle differs from adopted profile");
        }
        Ok(())
    }

    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/FastFinal600Court6h/cycle/v1")
                .chain_update(borsh::to_vec(self).expect("fixed-width execution cycle"))
                .finalize()
                .into(),
        )
    }

    /// The common carrier cursor stores elapsed milliseconds. Signed cycle
    /// deadlines use absolute timestamps; this is the only explicit conversion.
    pub fn absolute_clock(&self, elapsed_ms: u64) -> Result<ConsensusTimeMs, &'static str> {
        self.origin_ms.checked_add(elapsed_ms).map(ConsensusTimeMs).ok_or("FastFinal600 absolute clock overflow")
    }

    pub fn calendar(&self) -> Result<CycleCalendarV1, &'static str> {
        CycleCalendarV1::new(self.cycle_start_ms)
    }
}

/// Retained draft schedule while callers migrate to separately signed service
/// deadlines. It is not the adopted public-window clock and is not included in
/// the new profile identity. New minimal-review acceptance must not use it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleCalendarV1 {
    pub start_ms: u64,
    pub exec_release_end_ms: u64,
    pub original_start_ms: u64,
    pub original_end_ms: u64,
    pub panel_ready_end_ms: u64,
    pub g14_ready_end_ms: u64,
    pub final_start_ms: u64,
    pub final_end_ms: u64,
    pub court_hard_end_ms: u64,
    pub market_end_ms: u64,
    pub release_end_ms: u64,
    pub physical_gc_end_ms: u64,
    pub payload_expire_ms: u64,
}

impl CycleCalendarV1 {
    pub fn new(start_ms: u64) -> Result<Self, &'static str> {
        let at = |offset| start_ms.checked_add(offset).ok_or("FastFinal600 deadline overflow");
        Ok(Self {
            start_ms,
            exec_release_end_ms: at(EXEC_RELEASE_END_MS)?,
            original_start_ms: at(ORIGINAL_WINDOW_MS[0])?,
            original_end_ms: at(ORIGINAL_WINDOW_MS[1])?,
            panel_ready_end_ms: at(PANEL_READY_END_MS)?,
            g14_ready_end_ms: at(G14_READY_END_MS)?,
            final_start_ms: at(FINAL_WINDOW_MS[0])?,
            final_end_ms: at(FINAL_WINDOW_MS[1])?,
            court_hard_end_ms: at(COURT_HARD_END_MS)?,
            market_end_ms: at(MARKET_END_MS)?,
            release_end_ms: at(RELEASE_END_MS)?,
            physical_gc_end_ms: at(PHYSICAL_GC_END_MS)?,
            payload_expire_ms: at(PAYLOAD_EXPIRE_MS)?,
        })
    }

    pub fn accepts_original(&self, clock: ConsensusTimeMs) -> bool {
        (self.original_start_ms..=self.original_end_ms).contains(&clock.0)
    }

    pub fn accepts_final(&self, clock: ConsensusTimeMs) -> bool {
        (self.final_start_ms..=self.final_end_ms).contains(&clock.0)
    }

    pub fn notice_end_ms(&self, final_ms: u64) -> Result<u64, &'static str> {
        if !self.accepts_final(ConsensusTimeMs(final_ms)) {
            return Err("Final outside signed FastFinal600 window");
        }
        final_ms.checked_add(NOTICE_WIDTH_MS).ok_or("FastFinal600 notice overflow")
    }
}

/// Prefix clock fold. The caller supplies the previous clock from the exact
/// selected-parent state, never from the current virtual tip or local time.
/// This prevents a regressing timestamp from reopening an elapsed window.
pub fn advance_clock(previous: ConsensusTimeMs, selected_parent_timestamp_ms: u64) -> ConsensusTimeMs {
    ConsensusTimeMs(previous.0.max(selected_parent_timestamp_ms))
}

crate::palw_native_resource_v1::native_struct!(CycleTermsV1; version, profile, network, origin_ms, cycle_sequence,
    cycle_start_ms, role_assignment, role_epoch, exec_round, panel_round, source_anchor, registration_set,
    funding_reservation, resource_envelope, job_class, max_payload_bytes, court_policy);
crate::palw_native_resource_v1::wire::wire_struct!(CycleTermsV1; u16, Hash64, Hash64, u64, u64, u64,
    Hash64, u64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, u64, Hash64);

crate::palw_native_resource_v1::native_struct!(FastFinalProfileV1; network, activation_daa, origin_ms,
    capacity_commitment, carrier_policy, job_class, max_payload_bytes, court, economics, meter, retarget, max_jobs_per_cycle, review);
crate::palw_native_resource_v1::wire::wire_struct!(FastFinalProfileV1; Hash64,u64,u64,Hash64,Hash64,Hash64,u64,
    crate::palw_tb1::winner_capacity::fast_court::FastCourtPolicyV1,
    Option<crate::palw_minimal_economics_v1::MinimalEconomicsPolicyV1>,
    Option<crate::palw_canonical_ccu_v1::CanonicalMeterPolicyV1>,Option<crate::palw_natural_target_v1::NaturalTargetPolicyV1>,
    u64,Option<crate::palw_minimal_review_v1::MinimalReviewPolicyV1>);
