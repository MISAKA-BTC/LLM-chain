//! RFC-0013 §10 arithmetic and immutable pre-EXEC economic terms.
//!
//! These types validate amounts and bindings, not the authority of a BFT model
//! decision, target update or budget source. Native admission must authenticate
//! those sources before reserving principal. Historical contracts use their
//! original target and reward rules.
use crate::Hash64;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_math::{Uint256, Uint512};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};

pub const VERSION: u16 = 1;
pub const EXPECTED_WIN_INTERVAL_MS: u64 = 600_000;
pub type Target256V1 = [u8; 32];

fn digest(domain: &[u8], value: &impl BorshSerialize) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value).expect("fixed-width economic terms")).finalize().into(),
    )
}
pub fn target_rule_id() -> Hash64 {
    digest(b"MISAKA/MinimalGC2/model-target-rule/v1", &VERSION)
}
pub fn reward_rule_id() -> Hash64 {
    digest(b"MISAKA/MinimalGC2/job-reward-rule/v1", &VERSION)
}

/// All models use the same adopted meter/reference policy, W_unit and cap.
/// No public numeric preset is created here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct MinimalEconomicsPolicyV1 {
    pub version: u16,
    pub meter: Hash64,
    pub reference_job: Hash64,
    pub target_rule: Hash64,
    pub reward_rule: Hash64,
    /// Existing native budget policy; this does not authorize new issuance.
    pub reward_budget_policy: Hash64,
    /// Common reference amount fixed by this budget-profile generation.
    pub base_reward_sompi: u64,
    pub work_unit: u128,
    /// Strictly below 2^256 by construction; all-ones still has a losing ticket.
    pub target_cap: Target256V1,
}
impl MinimalEconomicsPolicyV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != VERSION
            || self.work_unit == 0
            || self.target_cap == [0; 32]
            || [self.meter, self.reference_job, self.reward_budget_policy].contains(&Hash64::default())
            || self.target_rule != target_rule_id()
            || self.reward_rule != reward_rule_id()
        {
            return Err("unknown or incomplete common model economics policy");
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/MinimalGC2/economics-policy/v1", self)
    }
    pub fn budget_snapshot_id(&self, selected_source: Hash64) -> Hash64 {
        digest(b"MISAKA/MinimalGC2/reference-budget-snapshot/v1", &(self.id(), selected_source))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct CanonicalDifficultyRatioV1 {
    pub numerator: u128,
    pub denominator: u128,
}
impl CanonicalDifficultyRatioV1 {
    pub fn derive(w_ref: u128, w_unit: u128) -> Result<Self, &'static str> {
        if w_ref == 0 || w_unit == 0 {
            return Err("reference CCU and common unit must be positive");
        }
        let (mut a, mut b) = (w_ref, w_unit);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Ok(Self { numerator: w_ref / a, denominator: w_unit / a })
    }
    pub fn check(&self, w_ref: u128, w_unit: u128) -> Result<(), &'static str> {
        if *self != Self::derive(w_ref, w_unit)? {
            return Err("model coefficient is not the canonical common-meter ratio");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialStopV1 {
    GlobalTargetZero,
    DerivedTargetZero,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DerivedModelTargetV1 {
    pub target: Target256V1,
    pub cap_reached: bool,
    pub division_rounded: bool,
    pub stopped: Option<TrialStopV1>,
}

/// Multiply before divide using 512 bits. The numerator needs at most 384.
/// The only clipping is the explicit common cap; no saturating arithmetic,
/// intermediate narrowing or floating point participates in the result.
pub fn derive_model_target(
    global: Target256V1,
    cap: Target256V1,
    w_ref: u128,
    w_unit: u128,
) -> Result<DerivedModelTargetV1, &'static str> {
    CanonicalDifficultyRatioV1::derive(w_ref, w_unit)?;
    if cap == [0; 32] {
        return Err("zero common target cap");
    }
    let (numerator, overflow) = Uint512::from(Uint256::from_be_bytes(global)).overflowing_mul(Uint512::from_u128(w_ref));
    if overflow {
        return Err("model target multiplication overflow");
    }
    let denominator = Uint512::from_u128(w_unit);
    let quotient = numerator / denominator;
    let ceiling = Uint512::from(Uint256::from_be_bytes(cap));
    let division_rounded = numerator % denominator != Uint512::ZERO;
    let cap_reached = quotient >= ceiling;
    let bounded = quotient.min(ceiling);
    let target = Uint256::try_from(bounded).map_err(|_| "model target narrowing overflow")?.to_be_bytes();
    let stopped = if global == [0; 32] {
        Some(TrialStopV1::GlobalTargetZero)
    } else if target == [0; 32] {
        Some(TrialStopV1::DerivedTargetZero)
    } else {
        None
    };
    Ok(DerivedModelTargetV1 { target, cap_reached, division_rounded, stopped })
}

/// Native currency amount, floor(R_base * CCU / W_ref). K_m is deliberately not
/// an input. Even a zero monetary amount leaves service and material duties.
pub fn job_reward(r_base: u64, ccu: u128, w_ref: u128) -> Result<u64, &'static str> {
    if ccu == 0 || w_ref == 0 {
        return Err("job and reference CCU must be positive");
    }
    let (product, overflow) = Uint512::from_u64(r_base).overflowing_mul(Uint512::from_u128(ccu));
    if overflow {
        return Err("job reward multiplication overflow");
    }
    let amount = product / Uint512::from_u128(w_ref);
    if amount > Uint512::from_u64(u64::MAX) {
        return Err("job reward exceeds native amount width");
    }
    Ok(amount.as_u64())
}

/// Exact registration fields fixed before any EXEC randomness is disclosed.
/// IDs refer to authenticated selected-history records; decoding nonzero IDs
/// does not prove their existence. The native reader must rederive W_ref/W_max,
/// verify policy and snapshot ancestry, and reserve reserved_reward atomically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenJobEconomicsV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub model_work_profile: Hash64,
    pub model: Hash64,
    pub meter: Hash64,
    pub descriptor: Hash64,
    pub target_snapshot: Hash64,
    pub budget_snapshot: Hash64,
    pub w_ref: u128,
    pub w_max: u128,
    pub w_job_max: u128,
    pub global_target: Target256V1,
    pub target_cap: Target256V1,
    pub model_target: Target256V1,
    pub work_unit: u128,
    pub r_base: u64,
    pub reserved_reward: u64,
}
impl FrozenJobEconomicsV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.validated_target().map(|_| ())
    }
    /// Reconstruct observations from the signed inputs. They have no wire
    /// representation in consensus and cannot change a frozen Ticket.
    pub fn validated_target(&self) -> Result<DerivedModelTargetV1, &'static str> {
        if self.version != VERSION
            || [
                self.network,
                self.profile,
                self.model_work_profile,
                self.model,
                self.meter,
                self.descriptor,
                self.target_snapshot,
                self.budget_snapshot,
            ]
            .contains(&Hash64::default())
            || self.w_ref == 0
            || self.w_ref > self.w_max
            || self.w_job_max == 0
            || self.w_job_max > self.w_max
        {
            return Err("invalid immutable model/Job economic bindings");
        }
        let target = derive_model_target(self.global_target, self.target_cap, self.w_ref, self.work_unit)?;
        if target.stopped.is_some() {
            return Err("zero target stops new economic trials");
        }
        if self.model_target != target.target {
            return Err("registered model target differs from the fixed global snapshot");
        }
        if self.reserved_reward != job_reward(self.r_base, self.w_job_max, self.w_ref)? {
            return Err("Job maximum reward differs from its exact pre-EXEC reservation");
        }
        Ok(target)
    }
    pub fn check_policy(&self, policy: &MinimalEconomicsPolicyV1) -> Result<(), &'static str> {
        self.validate()?;
        policy.validate()?;
        if self.meter != policy.meter
            || self.work_unit != policy.work_unit
            || self.target_cap != policy.target_cap
            || self.r_base != policy.base_reward_sompi
        {
            return Err("Job economics differs from the adopted common policy");
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/MinimalGC2/frozen-job-economics/v1", self)
    }
    pub fn target33(&self) -> [u8; 33] {
        let mut out = [0; 33];
        out[1..].copy_from_slice(&self.model_target);
        out
    }
    pub fn ticket_wins(&self, ticket: &Target256V1) -> Result<bool, &'static str> {
        self.validate()?;
        Ok(ticket < &self.model_target)
    }
    /// Uses already certified actual CCU. This calculation does not grant a
    /// reward, release funds, prove maturity or consume a reservation.
    pub fn actual_reward(&self, actual: u128) -> Result<JobRewardUseV1, &'static str> {
        self.validate()?;
        if actual == 0 || actual > self.w_job_max {
            return Err("actual CCU leaves the original Job envelope");
        }
        let reward = job_reward(self.r_base, actual, self.w_ref)?;
        let unconsumed = self.reserved_reward.checked_sub(reward).ok_or("actual reward exceeds original reservation")?;
        Ok(JobRewardUseV1 { reserved: self.reserved_reward, reward, unconsumed })
    }
    /// A target update cannot mutate a signed trial on retry or restart.
    pub fn check_same_trial(&self, repeated: &Self) -> Result<(), &'static str> {
        self.validate()?;
        repeated.validate()?;
        if self != repeated {
            return Err("retry changes pre-EXEC economic snapshot");
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct JobRewardUseV1 {
    pub reserved: u64,
    pub reward: u64,
    pub unconsumed: u64,
}
crate::palw_native_resource_v1::native_struct!(JobRewardUseV1;reserved,reward,unconsumed);
crate::palw_native_resource_v1::wire::wire_struct!(JobRewardUseV1;u64,u64,u64);

crate::palw_native_resource_v1::native_struct!(MinimalEconomicsPolicyV1;version,meter,reference_job,target_rule,reward_rule,reward_budget_policy,base_reward_sompi,work_unit,target_cap);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalEconomicsPolicyV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,u64,u128,[u8;32]);
crate::palw_native_resource_v1::native_struct!(FrozenJobEconomicsV1;version,network,profile,model_work_profile,model,meter,descriptor,target_snapshot,budget_snapshot,w_ref,w_max,w_job_max,global_target,target_cap,model_target,work_unit,r_base,reserved_reward);
crate::palw_native_resource_v1::wire::wire_struct!(FrozenJobEconomicsV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u128,u128,u128,[u8;32],[u8;32],[u8;32],u128,u64,u64);

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn t(n: u128) -> Target256V1 {
        Uint256::from_u128(n).to_be_bytes()
    }
    fn fixture() -> FrozenJobEconomicsV1 {
        FrozenJobEconomicsV1 {
            version: VERSION,
            network: h(1),
            profile: h(2),
            model_work_profile: h(3),
            model: h(4),
            meter: h(5),
            descriptor: h(6),
            target_snapshot: h(7),
            budget_snapshot: h(8),
            w_ref: 3_000,
            w_max: 10_000,
            w_job_max: 6_000,
            global_target: t(10),
            target_cap: [255; 32],
            model_target: t(30),
            work_unit: 1_000,
            r_base: 100,
            reserved_reward: 200,
        }
    }
    #[test]
    fn target_uses_reference_model_ccu_and_exact_canonical_ratio() {
        assert_eq!(
            CanonicalDifficultyRatioV1::derive(3000, 1000).unwrap(),
            CanonicalDifficultyRatioV1 { numerator: 3, denominator: 1 }
        );
        assert!(CanonicalDifficultyRatioV1 { numerator: 3000, denominator: 1000 }.check(3000, 1000).is_err());
        for (reference, expected) in [(1000, 10), (3000, 30), (10_000, 100)] {
            let d = derive_model_target(t(10), [255; 32], reference, 1000).unwrap();
            assert_eq!(d.target, t(expected));
            assert!(!d.cap_reached);
        }
        let a = fixture();
        let mut b = a;
        b.w_job_max = 1;
        b.reserved_reward = 0;
        assert!(b.validate().is_ok());
        assert_eq!(a.model_target, b.model_target);
    }
    #[test]
    fn target_multiplies_before_dividing_and_reports_cap_and_stops() {
        let d = derive_model_target(t(5), t(100), 3, 2).unwrap();
        assert_eq!(d.target, t(7));
        assert!(d.division_rounded);
        assert_eq!(derive_model_target(t(0), t(100), 1, 1).unwrap().stopped, Some(TrialStopV1::GlobalTargetZero));
        assert_eq!(derive_model_target(t(1), t(100), 1, 2).unwrap().stopped, Some(TrialStopV1::DerivedTargetZero));
        assert!(derive_model_target(t(1), t(0), 1, 1).is_err());
        assert!(derive_model_target(t(1), t(100), 0, 1).is_err());
        let wide = derive_model_target([255; 32], [255; 32], u128::MAX, 1).unwrap();
        assert_eq!(wide.target, [255; 32]);
        assert!(wide.cap_reached);
        let exact = derive_model_target([255; 32], [255; 32], u128::MAX, u128::MAX).unwrap();
        assert_eq!(exact.target, [255; 32]);
        assert!(!exact.division_rounded);
    }
    #[test]
    fn native_reward_is_checked_floor_without_difficulty_double_multiplier() {
        assert_eq!(job_reward(100, 3000, 3000), Ok(100));
        assert_eq!(job_reward(100, 1000, 3000), Ok(33));
        assert_eq!(job_reward(100, 6000, 3000), Ok(200));
        assert_eq!(job_reward(0, 1, 1), Ok(0));
        assert_eq!(job_reward(u64::MAX, u128::MAX, u128::MAX), Ok(u64::MAX));
        assert!(job_reward(u64::MAX, 2, 1).is_err());
        assert!(job_reward(1, 0, 1).is_err());
        assert!(job_reward(1, 1, 0).is_err());
    }
    #[test]
    fn target_equality_loses_and_signed_snapshot_cannot_be_retargeted() {
        let a = fixture();
        assert_eq!(a.ticket_wins(&t(29)), Ok(true));
        assert_eq!(a.ticket_wins(&t(30)), Ok(false));
        assert_eq!(a.ticket_wins(&t(31)), Ok(false));
        assert_eq!(a.target33()[0], 0);
        let mut b = a;
        b.global_target = t(20);
        b.model_target = t(60);
        assert!(b.validate().is_ok());
        assert!(a.check_same_trial(&b).is_err());
        let mut b = a;
        b.target_snapshot = h(9);
        assert!(a.check_same_trial(&b).is_err());
        let mut b = a;
        b.budget_snapshot = h(9);
        assert!(a.check_same_trial(&b).is_err());
        let mut b = a;
        b.model_target = [255; 32];
        assert!(b.validate().is_err());
    }
    #[test]
    fn original_reservation_bounds_every_actual_amount_without_late_mint() {
        let a = fixture();
        assert_eq!(a.actual_reward(3000), Ok(JobRewardUseV1 { reserved: 200, reward: 100, unconsumed: 100 }));
        for ccu in 1..=6000 {
            let use_ = a.actual_reward(ccu).unwrap();
            assert_eq!(use_.reward + use_.unconsumed, use_.reserved);
            assert_eq!(use_.reward, (100 * ccu / 3000) as u64);
        }
        assert!(a.actual_reward(0).is_err());
        assert!(a.actual_reward(6001).is_err());
        let mut b = a;
        b.reserved_reward = 199;
        assert!(b.validate().is_err());
        let mut b = a;
        b.w_job_max = 10_001;
        assert!(b.validate().is_err());
    }
}
