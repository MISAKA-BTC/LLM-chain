//! Explicit prospective RateClock Court service. No DAA duration is converted
//! into milliseconds, and no public deployment receives a default policy.
use super::{LocalEvidencePolicy, ServiceVector, SplitFilingPolicy};
use crate::Hash64;
/// Adopted public opportunity; the clock interpretation remains gated by profile.
pub const PUBLIC_CHALLENGE_MS: u64 = 21_600_000;
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FastCourtPolicyV1 {
    pub version: u16,
    pub service_interval_ms: u64,
    pub data_ms: u64,
    pub reexecution_ms: u64,
    pub filing_ms: u64,
    pub adjudication_ms: u64,
    pub inclusion_ms: u64,
    pub replay_units_per_ms: u64,
    pub network_stock_bytes: u64,
    pub evidence_bytes: u64,
    pub source_body_bytes: u64,
    pub max_position_tiles: u32,
    pub local: LocalEvidencePolicy,
    pub split: SplitFilingPolicy,
    pub per_turn: ServiceVector,
    /// Dedicated Court supply, separate from the standing TB1 partition.
    pub aggregate_per_interval: ServiceVector,
    pub max_active_claims: u16,
}
crate::palw_native_resource_v1::wire::wire_struct!(FastCourtPolicyV1;
    u16,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u32,LocalEvidencePolicy,SplitFilingPolicy,u64,u64,u64,u64,u64,u64,u16);
impl crate::palw_native_resource_v1::NativeHeapV1 for FastCourtPolicyV1 {
    fn native_heap_v1(&self, _: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        crate::palw_native_resource_v1::NativeCoverageV1::zero()
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct FastCourtStagesV1 {
    pub notice_end_ms: u64,
    pub data_end_ms: u64,
    pub replay_end_ms: u64,
    pub filing_end_ms: u64,
    pub decision_end_ms: u64,
    pub inclusion_end_ms: u64,
}
impl FastCourtPolicyV1 {
    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/FastCourt/ms-policy/v1")
                .chain_update(borsh::to_vec(self).expect("fixed FastCourt policy"))
                .finalize()
                .into(),
        )
    }
    pub fn claim_service_interval_ms(&self) -> Result<u64, &'static str> {
        self.service_interval_ms
            .checked_mul(u64::from(self.max_active_claims))
            .filter(|n| *n > 0)
            .ok_or("FastCourt round-robin service interval overflow")
    }
    /// A prior offer owns this fixed share before its actual program is closed.
    /// The full native program/all-replay demand must fit; spare fractions are
    /// never converted to an unbounded per-work entitlement.
    pub fn work_material_cap(&self) -> Result<u64, &'static str> {
        self.network_stock_bytes
            .checked_div(u64::from(self.max_active_claims))
            .filter(|n| *n > 0)
            .ok_or("invalid finite per-work Court stock share")
    }
    pub fn marker_counts(&self) -> Result<[u64; 3], &'static str> {
        if !self.local.valid() || !self.split.valid() {
            return Err("invalid signed Court coordinate limits");
        }
        let cases = u64::from(self.local.concurrent_cases);
        let openings = cases.checked_mul(u64::from(self.local.openings_per_case)).ok_or("Court opening count overflow")?;
        let pieces = cases.checked_mul(u64::from(self.local.parameter_pieces_per_case)).ok_or("Court piece count overflow")?;
        let split = u64::from(self.split.cases_per_claim);
        let fragments = split
            .checked_mul(u64::from(self.split.witness_bytes.div_ceil(self.split.chunk_bytes)))
            .ok_or("Court fragment count overflow")?;
        Ok([
            openings.checked_mul(2).ok_or("Court acquisition count overflow")?,
            pieces.checked_add(cases).and_then(|n| n.checked_add(fragments)).ok_or("Court filing count overflow")?,
            cases.checked_add(split).ok_or("Court decision count overflow")?,
        ])
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1
            || [
                self.service_interval_ms,
                self.data_ms,
                self.reexecution_ms,
                self.filing_ms,
                self.adjudication_ms,
                self.inclusion_ms,
                self.replay_units_per_ms,
                self.network_stock_bytes,
                self.evidence_bytes,
                self.source_body_bytes,
                self.per_turn.compute_mass,
                self.per_turn.transient_mass,
                self.per_turn.verification_units,
            ]
            .contains(&0)
            || self.max_position_tiles == 0
            || !(1..=256).contains(&self.max_active_claims)
            || self.per_turn.compute_mass > self.aggregate_per_interval.compute_mass
            || self.per_turn.transient_mass > self.aggregate_per_interval.transient_mass
            || self.per_turn.verification_units > self.aggregate_per_interval.verification_units
        {
            return Err("invalid explicit FastCourt service, stock or rate");
        }
        self.work_material_cap()?;
        let tail = [self.data_ms, self.reexecution_ms, self.filing_ms, self.adjudication_ms, self.inclusion_ms]
            .into_iter()
            .try_fold(0u64, u64::checked_add)
            .ok_or("FastCourt tail overflow")?;
        // These are funded follow-up budgets after a timely public notice.
        // They never shorten the six-hour window or expire an unresolved case.
        PUBLIC_CHALLENGE_MS.checked_add(tail).ok_or("FastCourt follow-up clock overflow")?;
        let count = self.marker_counts()?;
        for (turns, window) in count.into_iter().zip([self.data_ms, self.filing_ms, self.adjudication_ms]) {
            if turns.checked_mul(self.claim_service_interval_ms()?).is_none_or(|n| n > window) {
                return Err("FastCourt serial request, filing or decision turns exceed signed stage");
            }
        }
        if self.reserved_bytes(super::super::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES as u64)? > self.network_stock_bytes {
            return Err("FastCourt retained minimum exceeds network stock");
        }
        Ok(())
    }
    /// Bound the new ms lane by the actual dedicated native Court slice.
    /// Existing Court obligations are subtracted by the selected-state adapter;
    /// this never borrows the TB1 or ordinary ledger protected partition.
    pub fn check_native_supply(&self, params: &crate::config::params::Params, daa: u64) -> Result<(), &'static str> {
        self.validate()?;
        let native = params.palw_winner_service_capacity_at(daa).ok_or("native Court supply unavailable")?;
        let tb1 = params.palw_tb1_stage_capacity_policy().map(|p| p.partition.0).unwrap_or([0; 6]);
        let aggregate = self.aggregate_per_interval;
        if aggregate.compute_mass > native.compute_mass
            || aggregate.transient_mass > native.transient_mass
            || aggregate.verification_units > native.verification_units
            || native.compute_mass >= params.max_block_mass.checked_sub(tb1[0]).ok_or("TB1 compute partition exceeds native mass")?
            || native.transient_mass
                >= params.max_block_mass.checked_sub(tb1[1]).ok_or("TB1 transient partition exceeds native mass")?
        {
            return Err("FastCourt ms supply exceeds residual native Court/ledger capacity");
        }
        Ok(())
    }
    pub fn reserved_bytes(&self, work_material: u64) -> Result<u64, &'static str> {
        self.source_body_bytes
            .checked_mul(2)
            .and_then(|n| n.checked_add(self.evidence_bytes))
            .and_then(|n| n.checked_add(self.split.reserved_bytes().ok()?))
            .and_then(|n| n.checked_add(work_material))
            .ok_or("FastCourt stock size overflow")
    }
    /// Bind the new clock to the finite quantities and original fees actually
    /// accepted with this job. This does not itself extend a native fee lease.
    pub fn check_native_terms(
        &self,
        clock: super::super::winner_clock::Policy,
        local: LocalEvidencePolicy,
        split: SplitFilingPolicy,
        rate: ServiceVector,
    ) -> Result<(), &'static str> {
        self.validate()?;
        if self.local != local
            || self.split != split
            || self.per_turn != rate
            || self.evidence_bytes != clock.evidence_bytes
            || self.source_body_bytes != clock.source_body_bytes
            || self.network_stock_bytes != clock.network_stock_bytes
            || self.max_position_tiles != clock.max_position_tiles
        {
            return Err("FastCourt policy differs from the signed native stock, fees or service vector");
        }
        Ok(())
    }
    /// Latest funded follow-up stages for a notice accepted at the end of the
    /// public window. These service targets do not decide a pending case.
    pub fn stages(&self, opened_ms: u64) -> Result<FastCourtStagesV1, &'static str> {
        self.validate()?;
        let add = |a: u64, b: u64| a.checked_add(b).ok_or("FastCourt stage clock overflow");
        let notice_end_ms = add(opened_ms, PUBLIC_CHALLENGE_MS)?;
        let data_end_ms = add(notice_end_ms, self.data_ms)?;
        let replay_end_ms = add(data_end_ms, self.reexecution_ms)?;
        let filing_end_ms = add(replay_end_ms, self.filing_ms)?;
        let decision_end_ms = add(filing_end_ms, self.adjudication_ms)?;
        let inclusion_end_ms = add(decision_end_ms, self.inclusion_ms)?;
        Ok(FastCourtStagesV1 { notice_end_ms, data_end_ms, replay_end_ms, filing_end_ms, decision_end_ms, inclusion_end_ms })
    }
    pub(crate) fn check_geometry(
        &self,
        trees: [u64; 4],
        bounds: crate::palw_qf1::hex64_history_bounds::WitnessBounds,
    ) -> Result<(), &'static str> {
        self.validate()?;
        let depth = super::opening_depth(u64::from(self.max_position_tiles))?;
        if super::local_evidence::discovery_openings(trees, depth) > u128::from(self.local.openings_per_case)
            || bounds.max_parameter_pieces > u64::from(self.local.parameter_pieces_per_case)
            || bounds.max_inline_bytes > u64::from(self.split.witness_bytes)
        {
            return Err("localized numerical Court exceeds explicit FastCourt coordinates or witness extent");
        }
        let max_depth = trees.into_iter().try_fold(depth, |d, n| super::opening_depth(n).map(|v| d.max(v)))?;
        let cases = u128::from(self.local.concurrent_cases);
        let openings = cases * u128::from(self.local.openings_per_case);
        let pieces = cases * u128::from(self.local.parameter_pieces_per_case);
        let stock = openings * super::super::panel_material::material_reply_max_bytes(max_depth) as u128
            + pieces
                * (crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES as u128
                    + u128::from(super::super::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES));
        if stock > u128::from(self.evidence_bytes) {
            return Err("FastCourt evidence exceeds actual retained stock");
        }
        let limits = &crate::palw_qf1::hex64_history::LIMITS;
        let local = (openings + pieces + cases) * 3 * (u128::from(limits.max_elements) + u128::from(limits.max_terms));
        let full = bounds.full_replay.checked_mul(cases * (depth as u128 + 2)).and_then(|n| n.checked_add(local));
        let budget = u128::from(self.reexecution_ms) * u128::from(self.replay_units_per_ms);
        if full.is_none_or(|n| n > budget) {
            return Err("FastCourt independent replay exceeds its explicit ms budget");
        }
        Ok(())
    }
}

/// Arithmetic fixture only; it is never a network preset or measured capacity.
#[cfg(test)]
pub(crate) fn test_policy() -> FastCourtPolicyV1 {
    FastCourtPolicyV1 {
        version: 1,
        service_interval_ms: 1,
        data_ms: 1000,
        reexecution_ms: 180000,
        filing_ms: 1000,
        adjudication_ms: 1000,
        inclusion_ms: 1000,
        replay_units_per_ms: 1_000_000,
        network_stock_bytes: 1 << 30,
        evidence_bytes: 1 << 20,
        source_body_bytes: 1 << 16,
        max_position_tiles: 1024,
        local: LocalEvidencePolicy {
            from_daa: 1,
            concurrent_cases: 1,
            openings_per_case: 2,
            parameter_pieces_per_case: 1,
            parallel_openings: 1,
        },
        split: SplitFilingPolicy { from_daa: 1, cases_per_claim: 1, witness_bytes: 256, chunk_bytes: 128, min_fee_per_part: 1 },
        per_turn: ServiceVector { compute_mass: 1 << 20, transient_mass: 1 << 20, verification_units: 1_000_000 },
        aggregate_per_interval: ServiceVector { compute_mass: 1 << 24, transient_mass: 1 << 24, verification_units: 16_000_000 },
        max_active_claims: 16,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_window_has_six_hours_and_followup_does_not_shorten_it() {
        let p = test_policy();
        p.validate().unwrap();
        let opened = 1_700_000_000_000;
        let stages = p.stages(opened).unwrap();
        assert_eq!(stages.notice_end_ms - opened, 21_600_000);
        assert!(stages.inclusion_end_ms > stages.notice_end_ms);
        let mut longer = p;
        longer.adjudication_ms = 21_600_000;
        let extended = longer.stages(opened).unwrap();
        assert_eq!(extended.notice_end_ms, stages.notice_end_ms);
        assert!(extended.inclusion_end_ms > stages.inclusion_end_ms);
        assert!(p.stages(u64::MAX - 21_600_000).is_err());
        let mut changed_fee = p;
        changed_fee.split.min_fee_per_part += 1;
        assert_ne!(p.id(), changed_fee.id());
    }
}
