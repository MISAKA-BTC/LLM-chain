use super::*;
use kaspa_consensus_core::{config::genesis::PALW_T12_GENESIS, palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY};

fn terms() -> DutyKeyPolicyTermsV1 {
    let h = Hash64::from_u64_word;
    let width = kaspa_consensus_core::palw_tb1::common_keys::SCHEDULE_PAYLOAD_LEN as u64;
    DutyKeyPolicyTermsV1 {
        version: 4,
        genesis: h(1),
        consensus_params: kaspa_hashes::Hash::from_bytes([2; 32]),
        consensus_schedule: kaspa_hashes::Hash::from_bytes([3; 32]),
        profile: TESTNET12_INITIAL_POLICY.id(),
        initial_assignment: h(4),
        initial_authority: h(5),
        owner: h(6),
        worker: h(7),
        channels: [h(8), h(9), h(10)],
        maximum_successor_generations: 3,
        not_before_daa: 141,
        expires_daa: 2100,
        drain_until_daa: 2200,
        maximum_bindings: 3,
        maximum_signed_bytes: 3 * width,
        maximum_retained_bytes: 6 * width,
        maximum_role_exposure_sompi: 100,
        maximum_service_until_daa: 2300,
        maximum_evidence_until_daa: 2500,
    }
}

#[test]
fn isolated_and_public_duties_are_disjoint() {
    let mut t = terms();
    assert_eq!(t.check_finite().is_ok(), cfg!(feature = "private-tb1-generation"));
    assert!(t.check_isolated_generation(&kaspa_consensus_core::config::params::DEVNET_PARAMS, 141).is_err());
    t.version = 3;
    assert!(t.check_finite().is_err());
    t.genesis = PALW_T12_GENESIS.hash;
    t.check_finite().unwrap();
    t.version = 4;
    assert!(t.check_finite().is_err());
    t.version = 5;
    assert!(t.check_finite().is_err());
}

#[test]
fn mainnet_key02_needs_separate_keys_and_a_matching_paid_chain() {
    let mut t = terms();
    t.version = 5;
    t.profile = Hash64::from_u64_word(101);
    assert!(t.public_key02());
    t.check_finite().unwrap();
    for p in [kaspa_consensus_core::config::params::MAINNET_PARAMS, kaspa_consensus_core::config::params::DEVNET_PARAMS] {
        let mut unconfigured = t.clone();
        unconfigured.genesis = p.genesis.hash;
        unconfigured.consensus_params = p.consensus_params_id();
        unconfigured.consensus_schedule = p.consensus_schedule_id();
        assert!(unconfigured.check_mainnet_generation(&p, t.not_before_daa).is_err());
    }
    assert!(DutyKeyPolicyTermsV1 { worker: t.owner, ..t.clone() }.check_finite().is_err());
    assert!(DutyKeyPolicyTermsV1 { channels: [t.channels[0]; 3], ..t.clone() }.check_finite().is_err());
    assert!(DutyKeyPolicyTermsV1 { version: 4, ..t.clone() }.check_finite().is_err());
    assert!(DutyKeyPolicyTermsV1 { version: 7, ..t }.check_finite().is_err());
}

#[test]
fn scheduled_duty_cannot_reuse_the_key02_grant_or_an_unconfigured_profile() {
    let mut v6 = terms();
    v6.version = 6;
    v6.profile = Hash64::from_u64_word(101);
    let v5 = DutyKeyPolicyTermsV1 { version: 5, ..v6.clone() };
    assert_ne!(v6.id().unwrap(), v5.id().unwrap());
    assert!(v6.public_binding() && !v6.public_key02());
    assert!(DutyKeyPolicyTermsV1 { genesis: PALW_T12_GENESIS.hash, ..v6.clone() }.check_finite().is_err());
    assert!(DutyKeyPolicyTermsV1 { worker: v6.owner, ..v6.clone() }.check_finite().is_err());
    assert!(DutyKeyPolicyTermsV1 { channels: [v6.channels[0]; 3], ..v6.clone() }.check_finite().is_err());
    for p in [kaspa_consensus_core::config::params::MAINNET_PARAMS, kaspa_consensus_core::config::params::DEVNET_PARAMS] {
        v6.genesis = p.genesis.hash;
        v6.consensus_params = p.consensus_params_id();
        v6.consensus_schedule = p.consensus_schedule_id();
        assert!(v6.check_mainnet_schedule(&p, v6.not_before_daa).is_err());
        assert!(v6.check_mainnet_generation(&p, v6.not_before_daa).is_err());
    }
}

#[cfg(feature = "private-tb1-generation")]
#[test]
#[ignore = "requires an independently pinned paid devnet manifest and generation rules"]
fn isolated_duty_requires_two_signers_and_its_active_generation() {
    use kaspa_consensus_core::{config::paid_devnet::GenesisManifest, mldsa87_primitives::mldsa87_key_id};
    let path = |name| std::path::PathBuf::from(std::env::var_os(name).unwrap());
    let mut params =
        GenesisManifest::load_pinned("devnet-1", &path("TB1_TEST_MANIFEST"), &std::env::var("TB1_TEST_MANIFEST_SHA256").unwrap())
            .unwrap()
            .assemble(&path("TB1_TEST_ECONOMICS"))
            .unwrap();
    let mut t = terms();
    t.genesis = params.genesis.hash;
    t.consensus_params = params.consensus_params_id();
    t.consensus_schedule = params.consensus_schedule_id();
    assert!(t.check_isolated_generation(&params, t.not_before_daa).is_err());
    params.install_isolated_tb1_generation_file(&path("TB1_TEST_RULES"), &std::env::var("TB1_TEST_RULES_SHA256").unwrap()).unwrap();
    let cut = params.palw_tb1_generation.unwrap().activation_daa;
    t.not_before_daa = cut;
    assert!(t.check_isolated_generation(&params, cut).is_err());
    t.consensus_params = params.consensus_params_id();
    assert!(t.check_isolated_generation(&params, cut).is_err());
    t.consensus_schedule = params.consensus_schedule_id();
    assert!(t.check_isolated_generation(&params, cut - 1).is_err());
    let owner = ml_dsa_87::generate_key_pair([61; 32]);
    let worker = ml_dsa_87::generate_key_pair([62; 32]);
    t.owner = mldsa87_key_id(owner.verification_key.as_slice());
    t.worker = mldsa87_key_id(worker.verification_key.as_slice());
    t.check_isolated_generation(&params, cut).unwrap();
    for invalid in [
        DutyKeyPolicyTermsV1 { worker: t.owner, ..t.clone() },
        DutyKeyPolicyTermsV1 { channels: [t.channels[0]; 3], ..t.clone() },
        DutyKeyPolicyTermsV1 { maximum_retained_bytes: t.maximum_retained_bytes - 1, ..t.clone() },
        DutyKeyPolicyTermsV1 { not_before_daa: cut - 1, ..t.clone() },
    ] {
        assert!(invalid.check_isolated_generation(&params, cut).is_err());
    }
    let message = borsh::to_vec(&t).unwrap();
    let owner_sig = ml_dsa_87::sign(&owner.signing_key, &message, DUTY_KEY_OWNER_DOMAIN, [0; 32]).unwrap();
    let worker_sig = ml_dsa_87::sign(&worker.signing_key, &message, DUTY_KEY_WORKER_DOMAIN, [0; 32]).unwrap();
    let signed = SignedDutyKeyPolicyV1 {
        terms: t,
        owner_key_hex: faster_hex::hex_string(owner.verification_key.as_slice()),
        worker_key_hex: faster_hex::hex_string(worker.verification_key.as_slice()),
        owner_signature_hex: faster_hex::hex_string(owner_sig.as_ref()),
        worker_signature_hex: faster_hex::hex_string(worker_sig.as_ref()),
    };
    let mut restored: SignedDutyKeyPolicyV1 = serde_json::from_slice(&serde_json::to_vec(&signed).unwrap()).unwrap();
    restored.verify().unwrap();
    restored.terms.check_isolated_generation(&params, cut).unwrap();
    restored.terms.maximum_bindings -= 1;
    assert!(restored.verify().is_err());
}
