//! Necessary lower bounds before choosing a SCHEDULE partition. No clock,
//! future Job, draw or unselected transaction can lift a failed inequality.
mod original;
use super::*;
use crate::{
    palw_fast_final600::cycle::CycleLeaseV1,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_state_v2::fast_vss::listing,
    palw_tb1::{common_role::intent::succession, stage_capacity, winner_capacity::funded_control_envelope},
};
use serde_json::{Value, json};

fn mass_bounds(params: &Params, policy: &Policy, axis: usize) -> io::Result<Value> {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let price = |payload| {
        let envelope = NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..funded_control_envelope() };
        native
            .non_contextual_envelope(&envelope)
            .map(|m| if axis == 0 { m.compute_mass } else { m.transient_mass })
            .map_err(io::Error::other)
    };
    let join = succession::carrier::demand(params, false)?.0[axis];
    let lease = price(CycleLeaseV1::PAYLOAD_BYTES as u64)?;
    // The same complete four-dealer release batch as
    // SchedulePlan::carriage_demands, phase 6.
    let release = price(stage_capacity::gc2_dealer_carrier_minima()[5].1)?;
    let stage = policy.partition.0[axis];
    let schedule_min = lease.checked_add(release).ok_or_else(invalid)?;
    let total_min = join.checked_add(schedule_min).ok_or_else(invalid)?;
    // JOIN is not simultaneous with a lease. The *configured* static
    // split is common, however: JOIN must fit outside the partition
    // (succession::carrier::check), while lease and plan peak must fit
    // inside it (fast_cycle::schedule_available, check_lease_carriage).
    Ok(json!({
        "stage":stage, "join":join, "lease":lease, "planRelease":release,
        "scheduleMinimum":schedule_min, "scheduleMaximum":stage.checked_sub(join),
        "minimum":total_min, "deficit":total_min.saturating_sub(stage),
    }))
}

/// Pre-Minimal W11 has no adopted TX policy. Keep the cost of enabling
/// T13-MARKET-1 separate from the unconditional resident service floor.
pub fn profile_bounds(params: &Params) -> io::Result<Value> {
    crate::palw_tb1::carriage_genesis::check(params)?;
    let config = direct::Config::selected(params)?;
    let rules = params.palw_tb1_carriage.ok_or_else(invalid)?;
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
    let market = params.palw_tx_profile.map(|tx| tx.t13_market_1.is_some());
    let schedule = params.palw_exec_schedule.map(|s| s.schedule_partition.0);
    let lane = listing::stock_per_lane();
    let stock = policy.partition.0[5];
    if rules.per_edge() {
        // These are necessary individual envelopes. Never infer a
        // selected reservation or market custody from Genesis alone.
        let prices = |axis: usize| -> io::Result<Value> {
            let mut bounds = mass_bounds(params, policy, axis)?;
            bounds.as_object_mut().ok_or_else(invalid)?.retain(|key, _|
                matches!(key.as_str(), "stage" | "join" | "lease" | "planRelease"));
            bounds["start"] = json!(succession::carrier::demand(params, true)?.0[axis]);
            let role = &policy.phases[crate::palw_tb1::rebootstrap::RecoveryPurpose::Role.ordinal() as usize];
            bounds["roleRelease"] = json!(role[6].0[axis]);
            bounds["roleCertificate"] = json!(role[7].0[axis]);
            let reference = NativeCarriageMassParamsV22::from_consensus_params(params)
                .non_contextual_envelope(&NativeCarrierEnvelopeV22 {
                    max_payload_bytes: crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan::RELEASE_REFERENCE_BYTES,
                    ..funded_control_envelope()
                }).map_err(io::Error::other)?;
            bounds["planReference"] = json!(if axis == 0 { reference.compute_mass } else { reference.transient_mass });
            let short = NativeCarriageMassParamsV22::from_consensus_params(params)
                .non_contextual_envelope(&NativeCarrierEnvelopeV22 {
                    max_payload_bytes: crate::palw_tb1::fast_cycle_release::SHORT_PACKET_BYTES as u64,
                    ..funded_control_envelope()
                }).map_err(io::Error::other)?;
            bounds["serviceShort"] = json!(if axis == 0 { short.compute_mass } else { short.transient_mass });
            Ok(bounds)
        };
        let mut view = json!({
            "version":rules.version, "genesis":params.genesis.hash, "rulesId":rules.id(), "policy":config.policy,
            "compute":prices(0)?, "transient":prices(1)?, "schedule":schedule, "stage":policy.partition.0,
            "market1":market, "retainedStage":stock, "listingLane":lane, "paidPair":fast_cycle::pair_stock_floor(),
            "originalRecovery":original::recovery(params)?,
        });
        if rules.reserved_control() {
            use crate::palw_fast_final600::EXECUTION_CYCLE_MS;
            use crate::palw_unified_carrier_and_eligibility_v1::schedule::reserved::job_phases;
            // Report offsets relative to S, not a promise of an actual cycle.
            let phases = job_phases(0, EXECUTION_CYCLE_MS, u64::MAX)?;
            view["controlPhases"] = json!(phases.map(|(_, lo, hi, positions)| {
                let delta = |t: u64| t as i64 - EXECUTION_CYCLE_MS as i64;
                (if lo == 0 { None } else { Some(delta(lo)) }, delta(hi), positions)
            }));
        }
        return Ok(view);
    }
    let limit = schedule.map_or(stock, |s| s[5].min(stock));
    Ok(json!({
        "version":1, "genesis":params.genesis.hash, "rulesId":rules.id(), "policy":config.policy,
        "compute":mass_bounds(params,policy,0)?, "transient":mass_bounds(params,policy,1)?, "schedule":schedule,
        "market1":market, "retainedStage":stock, "listingLane":lane,
        "listingDeficit":market.filter(|v| *v).map(|_|lane.saturating_sub(limit)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_partition_bounds_do_not_assume_simultaneous_join_and_lease() {
        let p = &crate::config::params::DEVNET_PARAMS;
        let policy = &stage_capacity::TESTNET12_INITIAL_POLICY;
        assert_eq!(
            mass_bounds(p, policy, 0).unwrap(),
            json!({
                "stage":100000,"join":66834,"lease":56019,"planRelease":38673,
                "scheduleMinimum":94692,"scheduleMaximum":33166,"minimum":161526,"deficit":61526,
            })
        );
        let bound = mass_bounds(p, policy, 1).unwrap();
        assert_eq!(
            bound,
            json!({
                "stage":260000, "join":224496, "lease":181236, "planRelease":111852,
                "scheduleMinimum":293088, "scheduleMaximum":35504, "minimum":517584, "deficit":257584,
            })
        );
        // Even without reserving the ROLE registration, plan + lease
        // exceed the complete stage allocation. This is independent of listing.
        assert!(bound["scheduleMinimum"].as_u64().unwrap() > bound["stage"].as_u64().unwrap());
        assert_eq!(listing::stock_per_lane(), 261_564_576);
    }
}
