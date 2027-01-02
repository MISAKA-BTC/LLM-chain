//! Adopted natural-win retarget formula. Deployment values are explicit.
//! A calculated result is not an authenticated native target snapshot.
use crate::{
    Hash64,
    palw_minimal_economics_v1::{EXPECTED_WIN_INTERVAL_MS, Target256V1},
    palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_math::{Uint256, Uint512};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};

pub const VERSION: u16 = 1;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct NaturalTargetPolicyV1 {
    pub version: u16,
    pub clock_policy: Hash64,
    pub observation_window_ms: u64,
    pub minimum_target: Target256V1,
    pub initial_target: Target256V1,
    pub maximum_target: Target256V1,
    /// Rational lower and upper ratios of next/current, in lowest terms.
    pub decrease_numerator: u64,
    pub decrease_denominator: u64,
    pub increase_numerator: u64,
    pub increase_denominator: u64,
    /// Native observation stores each unique accepted Original once.
    pub max_winners_per_window: u32,
    /// Finite retained history. Capacity exhaustion holds the target with a reason.
    pub max_retained_snapshots: u32,
}
fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
impl NaturalTargetPolicyV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != VERSION
            || self.clock_policy == Hash64::default()
            || self.observation_window_ms == 0
            || self.observation_window_ms == u64::MAX
            || self.maximum_target == [0; 32]
            || self.minimum_target > self.maximum_target
            || (self.initial_target != [0; 32]
                && (self.initial_target < self.minimum_target || self.initial_target > self.maximum_target))
            || self.decrease_numerator == 0
            || self.decrease_denominator == 0
            || self.decrease_numerator > self.decrease_denominator
            || self.increase_denominator == 0
            || self.increase_numerator < self.increase_denominator
            || gcd(self.decrease_numerator, self.decrease_denominator) != 1
            || gcd(self.increase_numerator, self.increase_denominator) != 1
            || self.max_winners_per_window == 0
            || self.max_retained_snapshots < 2
        {
            return Err("retarget requires explicit canonical finite policy terms");
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/MinimalGC2/natural-retarget/v1")
                .chain_update(borsh::to_vec(self).expect("fixed retarget policy"))
                .finalize()
                .into(),
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub enum TargetHoldReasonV1 {
    ClockUnavailable,
    HistoryUnavailable,
    WindowIncomplete,
    ObservationCapacity,
    ExplicitZeroTarget,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub enum TargetUpdateReasonV1 {
    ObservedWinners,
    NoWinners,
    Held(TargetHoldReasonV1),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct NaturalTargetUpdateV1 {
    pub previous: Target256V1,
    pub next: Target256V1,
    pub elapsed_ms: u64,
    pub winners: u32,
    pub reason: TargetUpdateReasonV1,
    pub clamped_low: bool,
    pub clamped_high: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMeasurementV1 {
    Complete { elapsed_ms: u64, winners: u32 },
    Unavailable(TargetHoldReasonV1),
}
fn held(current: Target256V1, elapsed_ms: u64, winners: u32, why: TargetHoldReasonV1) -> NaturalTargetUpdateV1 {
    NaturalTargetUpdateV1 {
        previous: current,
        next: current,
        elapsed_ms,
        winners,
        reason: TargetUpdateReasonV1::Held(why),
        clamped_low: false,
        clamped_high: false,
    }
}
fn wide(v: Target256V1) -> Uint512 {
    Uint512::from(Uint256::from_be_bytes(v))
}
fn narrow(v: Uint512) -> Result<Target256V1, &'static str> {
    Ok(Uint256::try_from(v).map_err(|_| "target result cannot fit canonical 256 bits")?.to_be_bytes())
}
fn scaled(current: Uint512, n: u64, d: u64, ceil: bool) -> Result<Uint512, &'static str> {
    if d == 0 {
        return Err("zero target ratio denominator");
    }
    let (p, overflow) = current.overflowing_mul(Uint512::from_u64(n));
    if overflow {
        return Err("target ratio multiplication overflow");
    }
    let d = Uint512::from_u64(d);
    let q = p / d;
    if ceil && p % d != Uint512::ZERO {
        let (q, overflow) = q.overflowing_add(Uint512::from_u64(1));
        if overflow {
            return Err("target ratio ceiling overflow");
        }
        Ok(q)
    } else {
        Ok(q)
    }
}
/// N>0: floor(T * L / (600000*N)); N==0: the configured increase bound.
/// Global bounds and rational step bounds apply after the wide calculation.
/// Missing evidence holds the prior target; no interval is removed or reset.
pub fn retarget(
    policy: &NaturalTargetPolicyV1,
    current: Target256V1,
    measurement: WindowMeasurementV1,
) -> Result<NaturalTargetUpdateV1, &'static str> {
    policy.validate()?;
    if current != [0; 32] && (current < policy.minimum_target || current > policy.maximum_target) {
        return Err("current target is outside its original policy");
    }
    let (elapsed_ms, winners) = match measurement {
        WindowMeasurementV1::Unavailable(why) => return Ok(held(current, 0, 0, why)),
        WindowMeasurementV1::Complete { elapsed_ms, winners } => (elapsed_ms, winners),
    };
    if current == [0; 32] {
        return Ok(held(current, elapsed_ms, winners, TargetHoldReasonV1::ExplicitZeroTarget));
    }
    if elapsed_ms < policy.observation_window_ms {
        return Ok(held(current, elapsed_ms, winners, TargetHoldReasonV1::WindowIncomplete));
    }
    if winners > policy.max_winners_per_window {
        return Ok(held(current, elapsed_ms, winners, TargetHoldReasonV1::ObservationCapacity));
    }
    let current_wide = wide(current);
    let low = scaled(current_wide, policy.decrease_numerator, policy.decrease_denominator, true)?.max(wide(policy.minimum_target));
    let high = scaled(current_wide, policy.increase_numerator, policy.increase_denominator, false)?.min(wide(policy.maximum_target));
    if low > high {
        return Err("retarget bounds have no common value");
    }
    let (raw, reason) = if winners == 0 {
        (scaled(current_wide, policy.increase_numerator, policy.increase_denominator, false)?, TargetUpdateReasonV1::NoWinners)
    } else {
        let (p, overflow) = current_wide.overflowing_mul(Uint512::from_u64(elapsed_ms));
        if overflow {
            return Err("retarget elapsed multiplication overflow");
        }
        let denominator = Uint512::from_u64(EXPECTED_WIN_INTERVAL_MS) * Uint512::from_u64(u64::from(winners));
        (p / denominator, TargetUpdateReasonV1::ObservedWinners)
    };
    Ok(NaturalTargetUpdateV1 {
        previous: current,
        next: narrow(raw.max(low).min(high))?,
        elapsed_ms,
        winners,
        reason,
        clamped_low: raw < low,
        clamped_high: raw > high,
    })
}

crate::palw_native_resource_v1::native_struct!(NaturalTargetPolicyV1;version,clock_policy,observation_window_ms,
    minimum_target,initial_target,maximum_target,decrease_numerator,decrease_denominator,increase_numerator,
    increase_denominator,max_winners_per_window,max_retained_snapshots);
crate::palw_native_resource_v1::wire::wire_struct!(NaturalTargetPolicyV1;u16,Hash64,u64,[u8;32],[u8;32],[u8;32],u64,u64,u64,u64,u32,u32);
crate::palw_native_resource_v1::native_enum!(TargetHoldReasonV1;ClockUnavailable,HistoryUnavailable,WindowIncomplete,ObservationCapacity,ExplicitZeroTarget);
crate::palw_native_resource_v1::native_enum!(TargetUpdateReasonV1;ObservedWinners,NoWinners,Held(f0));
crate::palw_native_resource_v1::native_struct!(NaturalTargetUpdateV1;previous,next,elapsed_ms,winners,reason,clamped_low,clamped_high);
impl NativeWireScanV1 for TargetHoldReasonV1 {
    fn scan_native_wire_v1<R: std::io::Read>(r: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
        r.step()?;
        if r.byte()? > 4 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid target hold reason"));
        }
        Ok(NativeWireShapeV1::default())
    }
}
impl NativeWireScanV1 for TargetUpdateReasonV1 {
    fn scan_native_wire_v1<R: std::io::Read>(r: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
        r.step()?;
        match r.byte()? {
            0 | 1 => Ok(NativeWireShapeV1::default()),
            2 => TargetHoldReasonV1::scan_native_wire_v1(r),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid target update reason")),
        }
    }
}
crate::palw_native_resource_v1::wire::wire_struct!(NaturalTargetUpdateV1;[u8;32],[u8;32],u64,u32,TargetUpdateReasonV1,bool,bool);

#[cfg(test)]
mod tests {
    use super::*;
    fn t(n: u128) -> Target256V1 {
        Uint256::from_u128(n).to_be_bytes()
    }
    fn policy() -> NaturalTargetPolicyV1 {
        NaturalTargetPolicyV1 {
            version: 1,
            clock_policy: Hash64::from_u64_word(1),
            observation_window_ms: 3_600_000,
            minimum_target: t(1),
            initial_target: t(120),
            maximum_target: [255; 32],
            decrease_numerator: 1,
            decrease_denominator: 2,
            increase_numerator: 2,
            increase_denominator: 1,
            max_winners_per_window: 100_000,
            max_retained_snapshots: 1024,
        }
    }
    fn update(n: u32, l: u64) -> NaturalTargetUpdateV1 {
        retarget(&policy(), t(120), WindowMeasurementV1::Complete { elapsed_ms: l, winners: n }).unwrap()
    }
    #[test]
    fn complete_window_formula_adjusts_only_future_target() {
        assert_eq!(update(6, 3_600_000).next, t(120));
        assert_eq!(update(3, 3_600_000).next, t(240));
        assert_eq!(update(12, 3_600_000).next, t(60));
        assert_eq!(update(7, 3_600_000).next, t(102));
        assert_eq!(update(6, 7_200_000).next, t(240));
    }
    #[test]
    fn zero_wins_and_extreme_counts_are_bounded_without_omitting_time() {
        let zero = update(0, 3_600_000);
        assert_eq!(zero.next, t(240));
        assert_eq!(zero.reason, TargetUpdateReasonV1::NoWinners);
        let low = update(100_000, 3_600_000);
        assert_eq!(low.next, t(60));
        assert!(low.clamped_low);
        let high = update(1, u64::MAX);
        assert_eq!(high.next, t(240));
        assert!(high.clamped_high);
        let mut p = policy();
        p.maximum_target = t(180);
        assert_eq!(retarget(&p, t(120), WindowMeasurementV1::Complete { elapsed_ms: 3_600_000, winners: 0 }).unwrap().next, t(180));
    }
    #[test]
    fn no_evidence_or_incomplete_window_never_changes_the_snapshot() {
        for reason in [TargetHoldReasonV1::ClockUnavailable, TargetHoldReasonV1::HistoryUnavailable] {
            let v = retarget(&policy(), t(120), WindowMeasurementV1::Unavailable(reason)).unwrap();
            assert_eq!(v.next, t(120));
            assert_eq!(v.reason, TargetUpdateReasonV1::Held(reason));
        }
        assert_eq!(update(0, 3_599_999).reason, TargetUpdateReasonV1::Held(TargetHoldReasonV1::WindowIncomplete));
        assert_eq!(update(100_001, 3_600_000).reason, TargetUpdateReasonV1::Held(TargetHoldReasonV1::ObservationCapacity));
    }
    #[test]
    fn wide_targets_rounding_and_zero_stop_are_exact() {
        let mut p = policy();
        p.initial_target = [255; 32];
        let full = retarget(&p, [255; 32], WindowMeasurementV1::Complete { elapsed_ms: u64::MAX, winners: 1 }).unwrap();
        assert_eq!(full.next, [255; 32]);
        assert!(full.clamped_high);
        p.minimum_target = t(0);
        let zero = retarget(&p, t(0), WindowMeasurementV1::Complete { elapsed_ms: 3_600_000, winners: 0 }).unwrap();
        assert_eq!(zero.next, t(0));
        assert_eq!(zero.reason, TargetUpdateReasonV1::Held(TargetHoldReasonV1::ExplicitZeroTarget));
        p.decrease_numerator = 2;
        p.decrease_denominator = 3;
        let v = retarget(&p, t(5), WindowMeasurementV1::Complete { elapsed_ms: 3_600_000, winners: 100_000 }).unwrap();
        assert_eq!(v.next, t(4)); // ceil(5 * 2 / 3) preserves the maximum decrease.
        p.increase_denominator = 0;
        assert!(p.validate().is_err());
        p = policy();
        p.increase_numerator = 4;
        p.increase_denominator = 2;
        assert!(p.validate().is_err());
    }
}
