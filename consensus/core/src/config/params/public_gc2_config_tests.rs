//! Normal public T12 configuration tests. All profiles and coordinates here are
//! synthetic; no test descriptor can authorize a real bootstrap checkpoint.
use super::{OverrideParams, Params, palw_t12_shipped_params};
use crate::{
    Hash64,
    fork_id_v1::fork_id_v1,
    palw_gc2::{
        profile::{ForfeitureRules, MaturityRules},
        public_activation::{PublicActivationV1, fixture_v2 as fixture},
    },
    palw_unified_carrier_and_eligibility_v1::schedule::{NativeRateClockPolicy, SchedulePolicy, allocation, meter::CarrierMeter},
};

fn installed(prior: &Params, activation: PublicActivationV1) -> Params {
    let mut current = prior.clone();
    current.install_public_gc2_profile(activation, prior.clone()).unwrap();
    current.validate_palw_v2().unwrap();
    current
}

fn schedule(at: u64) -> SchedulePolicy {
    SchedulePolicy {
        carrier_meter: CarrierMeter::fixture(),
        rate_clock: NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: 0 },
        history_blocks: 2,
        history_bytes_per_block: 8192,
        activation_daa: at,
        generation: 1,
        purpose_domain: Hash64::from_u64_word(990),
        allocation_policy: allocation::rank_pair_policy_id(),
        plan_anchor: Hash64::from_u64_word(991),
        max_plan_entries: 8,
        schedule_partition: crate::palw_tb1::stage_capacity::Resources([1, 1, 1, 1, 1, 1_048_576]),
        credit_lifetime_daa: 10,
        permit_lifetime_slots: 2,
        publication_lead_slots: 0,
        exec_slot_mask: 0x5555_5555_5555_5555,
        max_schedule_slots: 3,
        max_reservation_changes: 1,
        carrier_network: [1; 32],
        flow_cap: crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1::from_array([100_000; 10]),
    }
}

#[test]
fn public_activation_keeps_predecessor_identity_and_fires_at_its_named_fence() {
    let (prior, activation) = fixture();
    let current = installed(&prior, activation);
    let at = activation.manifest.activation_daa;
    let capability = current.palw_public_gc2.unwrap();
    assert_eq!(current.consensus_identity_id(), prior.consensus_identity_id());
    assert_ne!(current.consensus_params_id(), prior.consensus_params_id());
    assert_ne!(current.consensus_schedule_id(), prior.consensus_schedule_id());
    assert_eq!(fork_id_v1(&current, at - 1).fired, fork_id_v1(&prior, at - 1).fired);
    assert_ne!(fork_id_v1(&current, at).fired, fork_id_v1(&prior, at).fired);
    assert!(current.isolated_gc2_profile_at(at - 1).is_none());
    assert_eq!(current.isolated_gc2_profile_at(at), Some(capability));
    assert!(current.public_gc2_predecessor().unwrap().isolated_gc2_profile().is_none());
    // Normalization is applied to an identity-only clone.
    assert_eq!(current.palw_public_gc2.unwrap().public_activation(), Some(activation));

    let old = serde_json::to_value(OverrideParams::from(prior.clone())).unwrap();
    assert!(old.get("palw_public_gc2").is_none());
    assert!(old.get("palw_public_gc2_predecessor").is_none());
    let shipped = palw_t12_shipped_params();
    assert!(shipped.palw_public_gc2.is_none());
    assert!(shipped.public_gc2_predecessor().is_none());
}

#[test]
fn public_override_roundtrip_preserves_exact_predecessor_and_simultaneous_i17() {
    let (prior, activation) = fixture();
    let i17 = schedule(activation.manifest.activation_daa);
    assert!(prior.palw_schedule_candidate_valid(&i17));
    let mut input = OverrideParams::from(prior.clone());
    input.palw_public_gc2 = Some(activation);
    input.palw_exec_schedule = Some(i17);
    let current = prior.clone().override_params(input).unwrap();
    current.validate_palw_v2().unwrap();
    assert_eq!(current.palw_winner_schedule_policy(), Some(i17));
    assert_eq!(current.public_gc2_predecessor().unwrap().palw_exec_schedule, prior.palw_exec_schedule);

    let encoded = serde_json::to_vec(&OverrideParams::from(current.clone())).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
    assert!(raw["palw_public_gc2"].is_string());
    assert!(raw["palw_public_gc2_predecessor"].is_object());
    let decoded: OverrideParams = serde_json::from_slice(&encoded).unwrap();
    let restored = palw_t12_shipped_params().override_params(decoded).unwrap();
    restored.validate_palw_v2().unwrap();
    assert_eq!(restored.palw_public_gc2, current.palw_public_gc2);
    assert_eq!(restored.palw_winner_schedule_policy(), Some(i17));
    assert_eq!(restored.consensus_params_id(), current.consensus_params_id());
    assert_eq!(restored.consensus_schedule_id(), current.consensus_schedule_id());
    assert_eq!(restored.consensus_identity_id(), current.consensus_identity_id());
    let historical = restored.public_gc2_predecessor().unwrap();
    assert_eq!(historical.consensus_params_id(), prior.consensus_params_id());
    assert_eq!(historical.consensus_schedule_id(), activation.manifest.bootstrap.legacy_schedule);
    assert_eq!(historical.consensus_identity_id(), activation.manifest.bootstrap.legacy_identity);
    assert_eq!(historical.palw_winner_court_clock, prior.palw_winner_court_clock);
    assert!(historical.palw_public_gc2.is_none());
    assert!(historical.public_gc2_predecessor().is_none());
    assert_eq!(restored.palw_winner_court_clock, prior.palw_winner_court_clock);
}

#[test]
fn public_override_rejects_wrong_or_nested_predecessors_without_fallback() {
    let (prior, activation) = fixture();
    let make = |previous: OverrideParams| {
        let mut input = OverrideParams::from(prior.clone());
        input.palw_public_gc2 = Some(activation);
        input.palw_public_gc2_predecessor = Some(Box::new(previous));
        input
    };
    let mut wrong = OverrideParams::from(prior.clone());
    wrong.mass_per_tx_byte = Some(prior.mass_per_tx_byte.checked_add(1).unwrap());
    assert!(prior.clone().override_params(make(wrong)).is_err());

    let mut nested_activation = OverrideParams::from(prior.clone());
    nested_activation.palw_public_gc2 = Some(activation);
    assert!(prior.clone().override_params(make(nested_activation)).is_err());
    let mut nested_predecessor = OverrideParams::from(prior.clone());
    nested_predecessor.palw_public_gc2_predecessor = Some(Box::new(OverrideParams::from(prior.clone())));
    assert!(prior.clone().override_params(make(nested_predecessor)).is_err());

    let mut no_activation = OverrideParams::from(prior.clone());
    no_activation.palw_public_gc2_predecessor = Some(Box::new(OverrideParams::from(prior.clone())));
    assert!(prior.override_params(no_activation).is_err());
}

#[test]
fn installed_public_activation_is_atomic_and_cannot_be_replaced_or_silently_cleared() {
    let (prior, activation) = fixture();
    let current = installed(&prior, activation);
    let before = serde_json::to_vec(&OverrideParams::from(current.clone())).unwrap();
    let mut other = activation;
    other.rules.first_assignment = Hash64::from_u64_word(999);
    other.validate_against_base(&prior).unwrap();

    let mut changed = current.clone();
    assert!(changed.install_public_gc2_profile(other, prior.clone()).is_err());
    assert_eq!(serde_json::to_vec(&OverrideParams::from(changed)).unwrap(), before);
    let mut input = OverrideParams::from(current.clone());
    input.palw_public_gc2 = Some(other);
    assert!(current.clone().override_params(input).is_err());

    let mut carry = OverrideParams::from(current.clone());
    carry.palw_public_gc2 = None;
    carry.palw_public_gc2_predecessor = None;
    let carried = current.clone().override_params(carry).unwrap();
    carried.validate_palw_v2().unwrap();
    assert_eq!(carried.palw_public_gc2, current.palw_public_gc2);
    assert_eq!(carried.consensus_params_id(), current.consensus_params_id());
    assert_eq!(carried.public_gc2_predecessor().unwrap().consensus_params_id(), prior.consensus_params_id());
}

#[test]
fn public_fence_visitor_reports_staged_coordinates_without_mutating_the_capability() {
    let (prior, mut activation) = fixture();
    let at = activation.manifest.activation_daa;
    activation.manifest.maturity =
        Some(MaturityRules { from_daa: at + 10, max_original_depth: 30, max_custody_bytes: 6986, max_progress_bytes: 6630 });
    activation.manifest.forfeiture = Some(ForfeitureRules { version: 1, from_daa: at + 11 });
    let current = installed(&prior, activation);
    let expected = current.palw_public_gc2;
    let mut visited = Vec::new();
    let mut probe = current.clone();
    probe.for_each_fence(&mut |score| {
        visited.push(*score);
        *score = u64::MAX;
    });
    for score in [at, at + 10, at + 11] {
        assert!(visited.contains(&score));
    }
    assert_eq!(probe.palw_public_gc2, expected);
    assert_eq!(current.consensus_identity_id(), prior.consensus_identity_id());
}
