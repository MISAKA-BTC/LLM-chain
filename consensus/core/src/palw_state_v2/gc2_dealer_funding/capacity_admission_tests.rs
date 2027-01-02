//! Policy admission against the original pinned public P2 configuration.
//! Parent/ROLE authentication is a separate native adoption gate; these tests
//! do not install or advance a chain.
use super::*;
use crate::{
    config::{gc2_isolated, paid_devnet::GenesisManifest},
    palw_gc2::{
        capacity_v1::{self, IsolatedCapacityV1},
        shared_court_schedule,
    },
    palw_tb1::winner_clock::Policy,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const FIXTURE_PIN: &str = "5376134f70099439a2ac8d4d516ff8410d27c3f51f3a096cf1269b940422ca04";

fn original_params() -> Params {
    let dir = PathBuf::from(
        std::env::var_os("MISAKA_P2_OWNER_FIXTURE_DIR")
            .expect("explicit pinned public P2 fixture is required; missing is not skip/pass"),
    );
    let raw = std::fs::read(dir.join("fixture-manifest.json")).unwrap();
    assert_eq!(faster_hex::hex_string(&Sha256::digest(&raw)), FIXTURE_PIN);
    let manifest: Value = serde_json::from_slice(&raw).unwrap();
    for name in ["genesis.borsh", "economics.json", "gc2.borsh"] {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(faster_hex::hex_string(&Sha256::digest(&bytes)), manifest["files"][name].as_str().unwrap());
    }
    let mut params = GenesisManifest::load_pinned(
        manifest["network"].as_str().unwrap(),
        &dir.join("genesis.borsh"),
        manifest["files"]["genesis.borsh"].as_str().unwrap(),
    )
    .unwrap()
    .assemble(&dir.join("economics.json"))
    .unwrap();
    params
        .install_isolated_gc2_profile(
            gc2_isolated::load_pinned(&dir.join("gc2.borsh"), manifest["files"]["gc2.borsh"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
    params
}

fn original_policy() -> FundingPolicy {
    let envelope = NativeCarrierEnvelopeV22 {
        max_payload_bytes: 65_536,
        max_inputs: 2,
        max_outputs: 2,
        max_signature_script_bytes: 8192,
        max_output_script_bytes: 69,
        max_sig_ops: 2,
        max_storage_mass: 100_000,
    };
    let mut shared = shared_court_schedule::SHARED_SUPPLY;
    shared.retained_bytes = 128 * 1024 * 1024;
    let policy = FundingPolicy {
        dealer_principal: 1_778_248_056_000,
        retention_after_certificate_daa: 168_900,
        retained_extra_bytes: 65_536,
        minimum_admission_fee: 250_000,
        fees_per_service_unit: 5_000_000,
        admission: NativeCarrierEnvelopeV22 { max_payload_bytes: 96_000, ..envelope.clone() },
        shared,
        stage: std::array::from_fn(|index| StagePolicy {
            envelope: envelope.clone(),
            units: [48, 16, 16, 16, 3, 1, 1][index],
            after_previous_daa: if index == 0 { 0 } else { 8 },
            verification_units: if index < 5 { 8 } else { 16 },
            io_bytes: 131_072,
            transport_bytes: 131_072,
        }),
    };
    assert_eq!(policy.id().unwrap(), shared_court_schedule::predecessor_id());
    policy
}

fn fixture() -> (Params, Params, FundingPolicy, FundingPolicy, IsolatedCapacityV1) {
    let base = original_params();
    let original = original_policy();
    let profile = base.isolated_gc2_profile().unwrap();
    assert_eq!(original.id().unwrap(), profile.manifest().dealer.capacity_policy);
    let (_, mut capacity) = capacity_v1::fixture();
    capacity.network = profile.manifest().network;
    capacity.genesis = profile.manifest().genesis;
    capacity.base_profile_id = profile.id();
    capacity.adoption_anchor.daa_score = 3000;
    capacity.adoption_anchor.blue_score = 6001;
    capacity.activation_daa = 3001;
    capacity.prior_params_id = base.consensus_params_id();
    capacity.prior_schedule_id = base.consensus_schedule_id();
    capacity.period = 16;
    capacity.rules.shared.retained_bytes = 2 * 1024 * 1024 * 1024;
    capacity.rules.court = Policy {
        from_daa: capacity.activation_daa,
        data: 553_518,
        reexecution: 32_768,
        filing: 92_414,
        adjudication: 966,
        inclusion: 160,
        daa_per_service_unit: 161,
        replay_units_per_daa: 536_479_555,
        hard: 680_402,
        material: 680_524,
        liability: 680_524,
        network_stock_bytes: capacity.rules.shared.retained_bytes,
        ..capacity.rules.court
    };
    let mut proposed = original.clone();
    proposed.shared = capacity.rules.shared;
    capacity.funding_policy_id = proposed.id().unwrap();
    let mut configured = base.clone();
    configured.install_gc2_capacity(capacity).unwrap();
    (base, configured, original, proposed, capacity)
}

#[test]
fn capacity_funding_admission_requires_the_active_exact_descriptor() {
    let (base, configured, _, proposed, capacity) = fixture();
    assert!(selected_profile(&base, capacity.activation_daa, &proposed).is_err());
    assert!(selected_profile(&configured, capacity.activation_daa - 1, &proposed).is_err());
    assert!(selected_profile(&configured, capacity.activation_daa, &proposed).is_ok());
    assert!(selected_profile(&configured, capacity.activation_daa + 1, &proposed).is_ok());
}

#[test]
fn capacity_funding_admission_rejects_changed_canonical_policy() {
    let (_, configured, _, proposed, capacity) = fixture();
    for axis in 0..4 {
        let mut changed = proposed.clone();
        match axis {
            0 => changed.shared.retained_bytes -= 1,
            1 => changed.shared.total[5] -= 1,
            2 => changed.dealer_principal += 1,
            _ => changed.fees_per_service_unit += 1,
        }
        assert!(selected_profile(&configured, capacity.activation_daa, &changed).is_err());
    }
}

#[test]
fn capacity_funding_admission_checks_stock_even_for_matching_policy_id() {
    let (base, _, _, mut proposed, mut capacity) = fixture();
    proposed.shared.retained_bytes -= 1;
    capacity.funding_policy_id = proposed.id().unwrap();
    let mut configured = base.clone();
    configured.install_gc2_capacity(capacity).unwrap();
    let error = selected_profile(&configured, capacity.activation_daa, &proposed).err().unwrap();
    assert_eq!(error.to_string(), "capacity funding policy differs from the adopted shared supply");
    proposed.shared = capacity.rules.shared;
    proposed.fees_per_service_unit = 0;
    capacity.funding_policy_id = proposed.id().unwrap();
    let mut configured = base;
    configured.install_gc2_capacity(capacity).unwrap();
    assert!(selected_profile(&configured, capacity.activation_daa, &proposed).is_err());
}

#[test]
fn capacity_funding_admission_preserves_old_policy_and_enrollment_cutoff() {
    let (_, configured, original, proposed, capacity) = fixture();
    let mut shared = original.clone();
    shared.shared = shared_court_schedule::SHARED_SUPPLY;
    assert_eq!(shared.id().unwrap(), shared_court_schedule::policy_id());
    let cutoff = configured.isolated_gc2_dealer_descriptor().unwrap().enroll_until_daa;
    for policy in [&original, &shared, &proposed] {
        assert!(selected_profile(&configured, capacity.activation_daa, policy).is_ok());
        assert!(selected_profile(&configured, cutoff - 1, policy).is_ok());
        assert!(selected_profile(&configured, cutoff, policy).is_err());
    }
}

#[test]
fn capacity_funding_admission_does_not_change_cohort_authority() {
    let (_, configured, _, proposed, capacity) = fixture();
    assert!(selected_profile(&configured, capacity.activation_daa, &proposed).is_ok());
    let profile = configured.isolated_gc2_profile().unwrap();
    let generation = capacity.rules.predecessor_generation;
    assert_eq!(
        shared_court_schedule::funding_policy_id_for_cohort(
            profile,
            capacity.activation_daa,
            generation,
            capacity.rules.predecessor_assignment
        )
        .unwrap(),
        shared_court_schedule::policy_id()
    );
    assert_eq!(
        shared_court_schedule::funding_policy_id_for_cohort(
            profile,
            capacity.activation_daa,
            generation + 1,
            capacity.rules.first_assignment
        )
        .unwrap(),
        proposed.id().unwrap()
    );
    assert!(
        shared_court_schedule::funding_policy_id_for_cohort(
            profile,
            capacity.activation_daa,
            generation + 1,
            Hash64::from_u64_word(999)
        )
        .is_err()
    );
}
