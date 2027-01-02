//! Independent, explicitly timed review randomness. The accepted candidate
//! snapshot is fixed before either role's fresh BGW exchange begins.
use crate::{
    Hash64,
    palw_fast_final600::{
        ExecutionRoundRefV2, FastFinalProfileV1, PurposeV2,
        cycle::{CycleLeaseV1, CyclePlanV1},
    },
    palw_minimal_review_v1::{MinimalCandidateSetV1, ReviewRoleV1, digest},
    palw_state_v2::PalwBlockContextV2,
};
use borsh::{BorshDeserialize, BorshSerialize};

/// All values are original signed-profile offsets from the actual candidate
/// freeze clock. There is no implicit timer, production default, or reset on
/// replacement. Phase bounds are inclusive; the following phase starts later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRandomnessPolicyV1 {
    pub version: u16,
    pub exchange_end_ms: u64,
    pub complaints_end_ms: u64,
    pub reveals_end_ms: u64,
    pub consistent_end_ms: u64,
    pub ready_end_ms: u64,
    pub freeze_end_ms: u64,
    pub release_end_ms: u64,
    pub certificate_end_ms: u64,
}
impl ReviewRandomnessPolicyV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        let offsets = self.offsets();
        if self.version != 2 || offsets[0] == 0 || offsets[7] == u64::MAX || offsets.windows(2).any(|w| w[0] >= w[1]) {
            return Err("review randomness requires eight finite explicit increasing phase offsets");
        }
        Ok(())
    }
    pub fn offsets(&self) -> [u64; 8] {
        [
            self.exchange_end_ms,
            self.complaints_end_ms,
            self.reveals_end_ms,
            self.consistent_end_ms,
            self.ready_end_ms,
            self.freeze_end_ms,
            self.release_end_ms,
            self.certificate_end_ms,
        ]
    }
    pub fn absolute(&self, frozen_ms: u64, deadline_ms: u64) -> Result<[u64; 9], &'static str> {
        self.validate()?;
        let mut result = [frozen_ms; 9];
        for (i, offset) in self.offsets().into_iter().enumerate() {
            result[i + 1] = frozen_ms.checked_add(offset).ok_or("review phase clock overflow")?;
        }
        if deadline_ms == u64::MAX || result[8] >= deadline_ms {
            return Err("review randomness exceeds the unchanged original work deadline");
        }
        Ok(result)
    }
}

/// This record lives in a new native row namespace. Existing cycle rows and
/// packet bytes retain their V1 encoding; plan.version=2 identifies this scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ReviewRandomnessScopeV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub claim: Hash64,
    pub original_admission: Hash64,
    pub original_block: Hash64,
    pub offer: Hash64,
    pub candidate_set: Hash64,
    pub lease: Hash64,
    pub cycle_sequence: u64,
    pub frozen_at: PalwBlockContextV2,
    pub frozen_clock_ms: u64,
    pub original_deadline_ms: u64,
    pub original_deadline_daa: u64,
    pub policy: ReviewRandomnessPolicyV1,
}
impl ReviewRandomnessScopeV1 {
    pub fn from_candidate(
        set: &MinimalCandidateSetV1,
        offer: Hash64,
        lease: Hash64,
        sequence: u64,
        frozen_clock_ms: u64,
    ) -> Result<Self, &'static str> {
        set.validate().map_err(|_| "review randomness lacks an authenticated candidate set")?;
        let scope = Self {
            version: 2,
            network: set.source.network,
            profile: set.source.profile,
            claim: set.source.claim,
            original_admission: set.source.original_admission,
            original_block: set.source.original_block,
            offer,
            candidate_set: set.id(),
            lease,
            cycle_sequence: sequence,
            frozen_at: set.frozen_at,
            frozen_clock_ms,
            original_deadline_ms: set.original_deadline_ms,
            original_deadline_daa: set.original_deadline_daa,
            policy: set.policy.randomness,
        };
        scope.validate()?;
        Ok(scope)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 2
            || [
                self.network,
                self.profile,
                self.claim,
                self.original_admission,
                self.original_block,
                self.offer,
                self.candidate_set,
                self.lease,
                self.frozen_at.block,
            ]
            .contains(&Hash64::default())
            || self.original_deadline_daa <= self.frozen_at.daa_score
            || self.original_deadline_daa == u64::MAX
        {
            return Err("review randomness changes its native Original, offer, or finite candidate scope");
        }
        self.bounds()?;
        Ok(())
    }
    pub fn bounds(&self) -> Result<[u64; 9], &'static str> {
        self.policy.absolute(self.frozen_clock_ms, self.original_deadline_ms)
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/randomness-scope/v2", self)
    }
    pub fn context(&self, role: ReviewRoleV1) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/independent-round-context/v2", &(self.id(), role))
    }
    pub fn plan(&self) -> CyclePlanV1 {
        CyclePlanV1 {
            version: 2,
            lease: self.lease,
            cycle_sequence: self.cycle_sequence,
            source_anchor: self.frozen_at.block,
            registration_set: self.candidate_set,
            exec_context: self.context(ReviewRoleV1::G14),
            panel_context: self.context(ReviewRoleV1::GateC),
        }
    }
    pub fn cycle_id(&self) -> Hash64 {
        review_cycle_id(&self.plan())
    }
    pub fn round_refs(&self, lease: &CycleLeaseV1, profile: &FastFinalProfileV1) -> Result<[ExecutionRoundRefV2; 2], &'static str> {
        self.validate()?;
        lease.validate(profile)?;
        let bounds = self.bounds()?;
        if self.lease != lease.id()
            || !lease.admits_sequence(self.cycle_sequence)
            || self.network != lease.network
            || self.profile != lease.profile
            || bounds[8] >= lease.coverage_until_ms
            || self.original_deadline_daa > lease.original_service_until_exclusive_daa
        {
            return Err("review rounds exceed their original finite signed lease");
        }
        Ok([(ReviewRoleV1::G14, PurposeV2::Panel), (ReviewRoleV1::GateC, PurposeV2::GateC)].map(|(role, purpose)| {
            ExecutionRoundRefV2 {
                version: 2,
                network: self.network,
                profile: self.profile,
                role_assignment: lease.role_assignment,
                role_epoch: lease.role_epoch,
                cycle_sequence: self.cycle_sequence,
                purpose,
                source_anchor: self.frozen_at.block,
                context_commitment: self.context(role),
                start_ms: bounds[0],
                end_exclusive_ms: bounds[8].checked_add(1).expect("finite checked certificate bound"),
            }
        }))
    }
}
pub fn review_cycle_id(plan: &CyclePlanV1) -> Hash64 {
    digest(b"MISAKA/PALW/MinimalGC2/accepted-review-cycle/v2", plan)
}

crate::palw_native_resource_v1::native_struct!(ReviewRandomnessPolicyV1;version,exchange_end_ms,complaints_end_ms,reveals_end_ms,consistent_end_ms,ready_end_ms,freeze_end_ms,release_end_ms,certificate_end_ms);
crate::palw_native_resource_v1::wire::wire_struct!(ReviewRandomnessPolicyV1;u16,u64,u64,u64,u64,u64,u64,u64,u64);
crate::palw_native_resource_v1::native_struct!(ReviewRandomnessScopeV1;version,network,profile,claim,original_admission,original_block,offer,candidate_set,lease,cycle_sequence,frozen_at,frozen_clock_ms,original_deadline_ms,original_deadline_daa,policy);
crate::palw_native_resource_v1::wire::wire_struct!(ReviewRandomnessScopeV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u64,PalwBlockContextV2,u64,u64,u64,ReviewRandomnessPolicyV1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_phase_clock_cannot_reset_or_cross_original_deadline() {
        let policy = ReviewRandomnessPolicyV1 {
            version: 2,
            exchange_end_ms: 1,
            complaints_end_ms: 2,
            reveals_end_ms: 3,
            consistent_end_ms: 4,
            ready_end_ms: 5,
            freeze_end_ms: 6,
            release_end_ms: 7,
            certificate_end_ms: 8,
        };
        assert_eq!(policy.absolute(10, 19).unwrap(), [10, 11, 12, 13, 14, 15, 16, 17, 18]);
        assert!(policy.absolute(10, 18).is_err());
        assert!(policy.absolute(u64::MAX - 4, u64::MAX - 1).is_err());
        let mut duplicate = policy;
        duplicate.ready_end_ms = duplicate.consistent_end_ms;
        assert!(duplicate.validate().is_err());
    }
}
