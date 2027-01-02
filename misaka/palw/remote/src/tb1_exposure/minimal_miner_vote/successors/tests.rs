use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn fixture(owner_key: &MLDSA87VerificationKey) -> (Params, MinimalMinerSettingsV2, Vec<u8>, MinerSuccessorTermsV3) {
    let params = kaspa_consensus_core::config::params::DEVNET_PARAMS;
    let owner = kaspa_hashes::blake2b_512_address_payload(owner_key.as_slice());
    let raw = serde_json::to_vec(&serde_json::json!({
        "version": 2, "genesis": params.genesis.hash, "profile": h(2), "owner": owner,
        "leases": [h(3)], "ownerSeed": "owner.seed", "model": "model.gguf"
    }))
    .unwrap();
    let cfg = serde_json::from_slice(&raw).unwrap();
    let terms = MinerSuccessorTermsV3 {
        version: 3,
        genesis: params.genesis.hash,
        consensus_params: params.consensus_params_id(),
        consensus_schedule: params.consensus_schedule_id(),
        profile: h(2),
        owner,
        worker_configuration: worker_configuration_id(&raw),
        not_before_daa: 10,
        expires_daa: 30,
        scope: SuccessorScopeV3 {
            initial_assignment: h(4),
            initial_authority: h(5),
            maximum_successor_generations: 2,
            first_sequence: 10,
            end_sequence_exclusive: 20,
        },
    };
    (params, cfg, raw, terms)
}

#[test]
fn miner_extension_requires_a_fresh_signature_and_active_v4_fence() {
    let key = ml_dsa_87::generate_key_pair([17; 32]);
    let (params, cfg, raw, mut terms) = fixture(&key.verification_key);
    let sign = |t: &MinerSuccessorTermsV3| SignedMinerSuccessorsV3 {
        terms: t.clone(), verification_key_hex: hex(key.verification_key.as_slice()),
        signature_hex: hex(ml_dsa_87::sign(&key.signing_key, &borsh::to_vec(t).unwrap(), MINER_SUCCESSOR_DOMAIN, [0; 32]).unwrap().as_slice()),
    };
    let mut old = sign(&terms);
    old.terms.version = 4;
    assert!(old.verify(&key.verification_key).is_err());
    terms.version = 4;
    let signed = sign(&terms);
    signed.verify(&key.verification_key).unwrap();
    assert!(signed.terms.check_context(&params, &cfg, &raw, 11).is_err());
    terms.version = 5;
    assert!(terms.validate().is_err());
}

#[test]
fn successor_permission_requires_the_original_owner_and_exact_signed_scope() {
    let key = ml_dsa_87::generate_key_pair([9; 32]);
    let (_, _, _, terms) = fixture(&key.verification_key);
    let signature = ml_dsa_87::sign(&key.signing_key, &borsh::to_vec(&terms).unwrap(), MINER_SUCCESSOR_DOMAIN, [0; 32]).unwrap();
    let signed = SignedMinerSuccessorsV3 {
        terms,
        verification_key_hex: hex(key.verification_key.as_slice()),
        signature_hex: hex(signature.as_slice()),
    };
    signed.verify(&key.verification_key).unwrap();
    let decoded: SignedMinerSuccessorsV3 = serde_json::from_slice(&serde_json::to_vec(&signed).unwrap()).unwrap();
    decoded.verify(&key.verification_key).unwrap();
    let mut wider = signed.clone();
    wider.terms.scope.maximum_successor_generations += 1;
    assert!(wider.verify(&key.verification_key).is_err(), "changing the finite native lineage invalidates the owner signature");
    let other = ml_dsa_87::generate_key_pair([10; 32]);
    assert!(signed.verify(&other.verification_key).is_err(), "a different Original owner cannot reuse this grant");
    let mut wrong_domain = signed.clone();
    wrong_domain.signature_hex = hex(ml_dsa_87::sign(
        &key.signing_key,
        &borsh::to_vec(&signed.terms).unwrap(),
        b"MISAKA/not-the-miner-successor-policy",
        [0; 32],
    )
    .unwrap()
    .as_slice());
    assert!(wrong_domain.verify(&key.verification_key).is_err());
}

#[test]
fn successor_permission_cannot_rewrite_the_old_worker_configuration_or_deadline() {
    let key = ml_dsa_87::generate_key_pair([11; 32]);
    let (params, cfg, raw, terms) = fixture(&key.verification_key);
    terms.check_context(&params, &cfg, &raw, 10).unwrap();
    terms.check_context(&params, &cfg, &raw, 29).unwrap();
    assert!(terms.check_context(&params, &cfg, &raw, 9).is_err());
    assert!(terms.check_context(&params, &cfg, &raw, 30).is_err());
    let mut rewritten = raw.clone();
    rewritten.push(b' ');
    let same_settings: MinimalMinerSettingsV2 = serde_json::from_slice(&rewritten).unwrap();
    assert!(
        terms.check_context(&params, &same_settings, &rewritten, 10).is_err(),
        "even a semantically identical rewrite must not create a new worker budget identity"
    );
    let mut unbounded = terms.clone();
    unbounded.expires_daa = u64::MAX;
    assert!(unbounded.validate().is_err());
    let mut another_worker = terms.clone();
    another_worker.worker_configuration = h(99);
    assert!(another_worker.check_context(&params, &cfg, &raw, 10).is_err());
}

#[test]
fn scope_pin_survives_restart_and_refuses_expansion_under_the_same_worker_journal() {
    let key = ml_dsa_87::generate_key_pair([12; 32]);
    let (_, _, _, terms) = fixture(&key.verification_key);
    let directory = tempfile::tempdir().unwrap();
    let permission = Permission { message: borsh::to_vec(&terms).unwrap(), terms: terms.clone() };
    permission.pin(directory.path()).unwrap();
    let restarted = Permission { message: borsh::to_vec(&terms).unwrap(), terms: terms.clone() };
    restarted.pin(directory.path()).unwrap();
    let mut wider = terms;
    wider.scope.end_sequence_exclusive += 1;
    let changed = Permission { message: borsh::to_vec(&wider).unwrap(), terms: wider };
    assert!(changed.pin(directory.path()).is_err(), "restarting or replacing a sidecar cannot reset its scope journal");
    restarted.pin(directory.path()).unwrap();
}
