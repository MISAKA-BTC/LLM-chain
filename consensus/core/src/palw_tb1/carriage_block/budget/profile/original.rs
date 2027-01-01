//! Necessary lower bound for a *recovery* source. A later child, a
//! cooldown or another header on the selected prefix can only worsen it.
//! Never confer an ordinary position based on this calculation.
use super::*;
use crate::{
    palw_fast_final600::{ConsensusTimeMs, CycleCalendarV1},
    palw_tx_profile::RecoveryPolicy,
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
};

fn bounds(recovery: RecoveryPolicy, origin: u64, start: u64, installed: bool) -> io::Result<Value> {
    let calendar = CycleCalendarV1::new(start).map_err(|_| invalid())?;
    let prefix = calendar.original_start_ms;
    let clock = NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: origin };
    let previous = prefix.checked_sub(origin).ok_or_else(invalid)?;
    // No prior recovery, a short burst, and a full burst. Only the
    // minimum is a necessary bound. It need not be attainable.
    if !recovery.valid() {
        return Err(invalid());
    }
    let earliest = |count| -> io::Result<u64> {
        let mut history = (0..count).map(|_| prefix);
        recovery.earliest(prefix, || Ok::<_, io::Error>(history.next()))?.ok_or_else(invalid)
    };
    let idle = earliest(0)?;
    let burst = earliest(1)?;
    let stamp = idle.min(burst);
    let elapsed = clock.fold_elapsed_ms(Some(previous), stamp).ok_or_else(invalid)?;
    let debit = origin.checked_add(elapsed).ok_or_else(invalid)?;
    let end = calendar.original_end_ms;
    Ok(json!({
        "installed":installed, "fromMs":prefix-start, "throughMs":end-start,
        "idleMs":idle-prefix, "burstMs":burst-prefix,
        "cooldownMs":earliest(recovery.burst_limit)?-prefix,
        "earliestDebitMs":debit-start, "shortageMs":debit.saturating_sub(end),
        "withinWindow":calendar.accepts_original(ConsensusTimeMs(debit)),
    }))
}

pub(super) fn recovery(params: &Params) -> io::Result<Value> {
    match (params.palw_tx_profile, params.palw_fast_final600.as_ref()) {
        (Some(tx), Some(profile)) => {
            let policy = params.palw_exec_schedule.as_ref().ok_or_else(invalid)?;
            if !tx.matches_schedule(policy) || policy.rate_clock.origin_ms() != profile.origin_ms
                || Params::fast_final600_schedule_id(policy) != profile.carrier_policy
            {
                return Err(invalid());
            }
            bounds(tx.recovery, profile.origin_ms, profile.origin_ms, true)
        }
        // Bare Genesis has no approved TX source. Report the specified
        // comparison policy as conditional, even when a market is planned.
        _ => bounds(RecoveryPolicy::T13_MARKET_1, 0, 0, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w12_recovery_source_and_native_debit_use_different_parents() {
        let policy = RecoveryPolicy::T13_MARKET_1;
        let view = bounds(policy, 50_000, 1_250_000, true).unwrap();
        assert_eq!(view["earliestDebitMs"], 330_000);
        assert_eq!(view["shortageMs"], 90_000);
        assert_eq!(view["cooldownMs"], 180_000);
        assert_eq!(view["withinWindow"], false);
        assert_eq!(recovery(&crate::config::params::DEVNET_PARAMS).unwrap()["installed"], false);
        assert!(bounds(policy, 0, u64::MAX, false).is_err());
    }

    #[test]
    fn w12_recovery_bound_is_inclusive_and_considers_both_burst_and_idle() {
        let policy = RecoveryPolicy::T13_MARKET_1;
        for delay in [29_999, 30_000, 30_001] {
            for p in [RecoveryPolicy { interval_ms: delay, ..policy }, RecoveryPolicy { idle_ms: delay, ..policy }] {
                let view = bounds(p, 10, 10, true).unwrap();
                assert_eq!(view["withinWindow"], delay <= 30_000);
                assert_eq!(view["shortageMs"], delay.saturating_sub(30_000));
            }
        }
        let one = RecoveryPolicy { burst_limit: 1, interval_ms: 20_000, ..policy };
        assert_eq!(bounds(one, 10, 10, true).unwrap()["shortageMs"], 90_000);
    }
}
