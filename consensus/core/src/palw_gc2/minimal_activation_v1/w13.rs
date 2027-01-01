//! Read-only construction of a wallet-position policy for a new isolated W13
//! Genesis. No proposed adoption anchor, replay observation or permit is issued.
use super::{FastFinalProfileV1, Hash64, NativeRateClockPolicy, Params, SchedulePolicy, TxProfile, WALLET_POSITION_VERSION};
use crate::{
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_canonical_ccu_v1::CanonicalMeterPolicyV1,
    palw_minimal_economics_v1::{reward_rule_id, target_rule_id},
    palw_minimal_review_v1::hash_order_rule_id,
    palw_state_v2::moe3_order::{batch::Profile, provisional::MarketLimitsV1},
    palw_tx_profile::RecoveryPolicy,
    palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id,
};
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    contract: String,
    market: Profile,
    schedule: Value,
    profile: Value,
}

fn insert(row: &mut Value, name: &str, value: Value) -> Result<(), String> {
    let fields = row.as_object_mut().ok_or_else(|| format!("missing object for {name}"))?;
    if fields.contains_key(name) {
        return Err(format!("W13 derives {name} from the original terms"));
    }
    fields.insert(name.to_string(), value);
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned + serde::Serialize>(value: Value) -> Result<T, String> {
    let parsed: T = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let encoded = serde_json::to_value(&parsed).map_err(|e| e.to_string())?;
    super::known_json_fields(&value, &encoded).map_err(|e| e.to_string())?;
    Ok(parsed)
}

fn bind(input: Input, network: Hash64, genesis: Hash64) -> Result<(Profile, TxProfile, SchedulePolicy, FastFinalProfileV1), String> {
    let Input { contract, market, mut schedule, mut profile } = input;
    if contract != "W13-MARKET-1-wallet-v8" {
        return Err("expected explicit W13 wallet and T13-MARKET-1 terms".into());
    }
    let tx = TxProfile {
        activation_daa: market.activation_daa,
        permits: TxProfile::MARKET_1_PERMITS,
        provisional: true,
        market: MarketLimitsV1::T13_MARKET_1,
        recovery: RecoveryPolicy::T13_MARKET_1,
        t13_market_1: Some(TxProfile::market_1_book_id(network, genesis, &market)),
        external_lock: None,
        external_payout: None,
    };
    tx.check_market_1_book(network, genesis, &market)?;
    insert(&mut schedule, "purpose_domain", json!(tx.id()))?;
    insert(&mut schedule, "allocation_policy", json!(tx_policy_id(tx.permits, tx.provisional).ok_or("invalid TX permits")?))?;
    let schedule: SchedulePolicy = decode(schedule)?;
    if !tx.matches_schedule(&schedule) || schedule.plan_anchor == Hash64::default() {
        return Err("invalid W13 schedule or missing plan anchor".into());
    }
    let clock = Params::fast_final600_schedule_id(&schedule);
    let meter: CanonicalMeterPolicyV1 = decode(profile["meter"].clone())?;
    meter.validate()?;
    insert(&mut profile, "network", json!(network))?;
    insert(&mut profile, "carrier_policy", json!(clock))?;
    insert(&mut profile["review"], "clock_policy", json!(clock))?;
    insert(&mut profile["review"], "candidate_rules", json!(hash_order_rule_id()))?;
    insert(&mut profile["review"], "operator_boundary_policy", json!(crate::palw_minimal_review_v1::operator::boundary_policy_id()))?;
    insert(&mut profile["review"]["supply"], "probe_rule", json!(crate::palw_minimal_review_v1::supply::probe_rule_id()))?;
    insert(&mut profile["retarget"], "clock_policy", json!(clock))?;
    let economics = &mut profile["economics"];
    insert(economics, "meter", json!(meter.id()))?;
    insert(economics, "reference_job", json!(meter.reference_job_id()))?;
    insert(economics, "target_rule", json!(target_rule_id()))?;
    insert(economics, "reward_rule", json!(reward_rule_id()))?;
    // admitted_resources_policy_id hashes the scope with the class field cleared.
    insert(&mut profile, "job_class", json!(Hash64::default()))?;
    let mut profile: FastFinalProfileV1 = decode(profile)?;
    profile.job_class = profile.admitted_resources_policy_id();
    profile.validate_native_activation()?;
    if profile.activation_daa != tx.activation_daa
        || !matches!(schedule.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms } if origin_ms == profile.origin_ms)
    {
        return Err("different W13 service and market clocks".into());
    }
    Ok((market, tx, schedule, profile))
}

impl Params {
    /// Preview only. The ordinary pinned installer still verifies the exact P2
    /// predecessor, selected adoption parent, capacity and activation boundary.
    pub fn preview_w13_market(&self, raw: &[u8]) -> Result<Value, String> {
        if !self.is_paid_devnet()
            || !self.palw_tb1_carriage.is_some_and(|r| r.reserved_control())
            || self.isolated_gc2_profile().is_some()
            || self.palw_tx_profile.is_some()
            || self.palw_batch_auction.is_some()
            || self.palw_exec_schedule.is_some()
            || self.palw_fast_final600.is_some()
            || self.palw_moe3_market_burn_v2.is_some()
            || raw.is_empty()
            || raw.len() > super::MAX_BYTES
        {
            return Err("expected a bare W13 predecessor and bounded market input".into());
        }
        let input = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
        let network = palw_network_domain_v2_for(self.net.to_string().as_bytes(), Some(self.genesis.hash));
        let (market, tx, schedule, profile) = bind(input, network, self.genesis.hash)?;
        let mut candidate = self.clone();
        candidate.palw_tx_profile = Some(tx);
        candidate.palw_batch_auction = Some(market);
        candidate.palw_moe3_market_burn_v2 = Some(crate::config::params::ForkActivation::new(tx.activation_daa));
        candidate.palw_exec_schedule = Some(schedule);
        candidate.palw_fast_final600 = Some(profile);
        candidate.preflight_market_tx_terms()?;
        if !candidate.schedule_terms_valid(&schedule) {
            return Err("W13 calendar, activation, plan history or partition differs from native limits".into());
        }
        profile.court.check_native_supply(&candidate, tx.activation_daa)?;
        let lanes = crate::palw_state_v2::fast_vss::listing::configured_lanes(
            &schedule,
            self.palw_tb1_carriage.is_some_and(|r| r.market_custody()),
        )
        .ok_or("W13 listing, plan history and independent lease stock do not fit")?;
        let version = WALLET_POSITION_VERSION;
        Ok(json!({
            "policy": {"version": version, "market": market, "release": {"version": 2, "tx": tx,
                "minimal": {"version": version, "activation_daa": tx.activation_daa, "schedule": schedule, "profile": profile}}},
            "execAnnex": {"version": 1, "activation_daa": tx.activation_daa,
                "tx_profile": tx.id(), "schedule_id": profile.carrier_policy},
            "genesis": self.genesis.hash, "genesisTimestampMs": self.genesis.timestamp,
            "listingLanes": lanes, "activationAuthorized": false
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::moe3_order::{batch::mdc::Trial, fixture_market_stage};

    fn request() -> Input {
        let (_, minimal) = super::super::fixture();
        let mut market = fixture_market_stage().market.unwrap().book;
        market.activation_daa = minimal.activation_daa;
        market.mdc = Some(Trial::MAINNET_V4);
        let mut schedule = minimal.schedule;
        schedule.credit_lifetime_daa = 720;
        schedule.permit_lifetime_slots = 63;
        schedule.publication_lead_slots = 2;
        schedule.exec_slot_mask = TxProfile::MARKET_1_EXEC_MASK;
        schedule.max_reservation_changes = 56;
        schedule.max_schedule_slots = 64;
        let mut input =
            Input { contract: "W13-MARKET-1-wallet-v8".into(), market, schedule: json!(schedule), profile: json!(minimal.profile) };
        for (pointer, keys) in [
            ("", &["network", "carrier_policy", "job_class"][..]),
            ("/review", &["candidate_rules", "operator_boundary_policy", "clock_policy"]),
            ("/review/supply", &["probe_rule"]),
            ("/retarget", &["clock_policy"]),
            ("/economics", &["meter", "reference_job", "target_rule", "reward_rule"]),
        ] {
            let row = input.profile.pointer_mut(pointer).unwrap().as_object_mut().unwrap();
            for key in keys {
                row.remove(*key).unwrap();
            }
        }
        for name in ["purpose_domain", "allocation_policy"] {
            input.schedule.as_object_mut().unwrap().remove(name).unwrap();
        }
        input
    }

    #[test]
    fn genesis_rebinds_book_schedule_clocks_and_per_job_profile() {
        let network = Hash64::from_u64_word(1);
        let first = bind(request(), network, Hash64::from_u64_word(2)).unwrap();
        let second = bind(request(), network, Hash64::from_u64_word(3)).unwrap();
        assert_ne!(first.1.id(), second.1.id());
        assert_ne!(first.2.purpose_domain, second.2.purpose_domain);
        assert_ne!(first.3.carrier_policy, second.3.carrier_policy);
        assert_ne!(first.3.job_class, second.3.job_class);
        assert_eq!(first.3.job_class, first.3.admitted_resources_policy_id());
        assert_eq!(first.3.review.unwrap().clock_policy, first.3.retarget.unwrap().clock_policy);
        assert!(first.1.matches_schedule(&first.2));
        assert!(!first.1.matches_schedule(&second.2));
    }

    #[test]
    fn derived_fields_mixed_epochs_and_replaced_mask_are_rejected() {
        for (key, value) in [("purpose_domain", json!(null)), ("activation_daa", json!(9)), ("exec_slot_mask", json!(1))] {
            let mut input = request();
            input.schedule[key] = value;
            assert!(bind(input, Hash64::from_u64_word(1), Hash64::from_u64_word(2)).is_err());
        }
        for key in ["network", "job_class", "carrier_policy", "unknown_field"] {
            let mut input = request();
            input.profile[key] = json!(Hash64::from_u64_word(3));
            assert!(bind(input, Hash64::from_u64_word(1), Hash64::from_u64_word(2)).is_err());
        }
    }
}
