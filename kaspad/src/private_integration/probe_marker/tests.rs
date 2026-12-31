use super::*;

/// These are only file-protocol fixtures. No test creates a native-startup
/// witness or claims that synthetic fingerprints authorize P2/MIN adoption.
fn file_protocol_fixture() -> ManifestPair {
    let params = kaspa_consensus_core::config::params::DEVNET_PARAMS;
    let prior = private_probe_manifest(&Config::new(params.clone()));
    let next_params = Hash::from_bytes([71; 32]);
    let mut next = prior.clone();
    next["consensusParamsId"] = serde_json::json!(next_params);
    ManifestPair {
        pins: TransitionPinsV1 {
            activation: Hash64::from_u64_word(91),
            genesis: params.genesis.hash,
            prior_params: params.consensus_params_id(),
            prior_schedule: params.consensus_schedule_id(),
            prior_identity: params.consensus_identity_id(),
            next_params,
            next_schedule: Hash::from_bytes([72; 32]),
            next_identity: params.consensus_identity_id(),
        },
        prior,
        next,
    }
}

fn write_prior(directory: &Path, manifests: &ManifestPair) -> Vec<u8> {
    // Preserve pre-existing formatting as exact bytes in the immutable receipt.
    let raw = format!(" \n{}\n", serde_json::to_string_pretty(&manifests.prior).unwrap()).into_bytes();
    fs::write(directory.join(PRIVATE_PROBE_MARKER_V1), &raw).unwrap();
    raw
}

fn read_receipt(directory: &Path) -> TransitionIntentV1 {
    serde_json::from_slice(&fs::read(directory.join(INTENT_FILE)).unwrap()).unwrap()
}

#[test]
fn exact_whole_manifest_transition_retains_old_bytes_and_unrelated_files() {
    let directory = tempfile::tempdir().unwrap();
    let expected = file_protocol_fixture();
    let old = write_prior(directory.path(), &expected);
    let sentinel = directory.path().join("unrelated-journal-sentinel");
    fs::write(&sentinel, b"unchanged").unwrap();
    let plan = inspect_files(directory.path(), &expected).unwrap();
    assert!(!directory.path().join(INTENT_FILE).exists());
    assert!(!directory.path().join(LOCK_FILE).exists());
    commit_file_plan(plan).unwrap();
    let intent = read_receipt(directory.path());
    assert_eq!(intent.prior_marker.as_bytes(), old);
    assert_eq!(intent.prior_marker_sha256, digest(&old).unwrap());
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), intent.next_marker.as_bytes());
    assert_eq!(manifest(intent.next_marker.as_bytes()).unwrap(), expected.next);
    assert_ne!(manifest(intent.next_marker.as_bytes()).unwrap(), expected.prior); // Old binary's exact gate refuses.
    assert_eq!(fs::read(sentinel).unwrap(), b"unchanged");
}

#[test]
fn every_unintended_manifest_change_is_refused_before_any_durable_intent() {
    let expected = file_protocol_fixture();
    let mut cases = Vec::new();
    for (key, value) in [
        ("genesis", serde_json::json!("another-genesis")),
        ("skipProofOfWork", serde_json::json!(true)),
        ("saltId", serde_json::json!("another-salt")),
        ("population", serde_json::json!({"count": 4})),
        ("canonicalWorkDaa", serde_json::json!(999)),
        ("unrecognizedPolicy", serde_json::json!(true)),
    ] {
        let mut value_changed = expected.prior.clone();
        value_changed[key] = value;
        cases.push(value_changed);
    }
    let mut missing = expected.prior.clone();
    missing.as_object_mut().unwrap().remove("releaseApproval");
    cases.push(missing);
    for changed in cases {
        let directory = tempfile::tempdir().unwrap();
        let raw = serde_json::to_vec(&changed).unwrap();
        fs::write(directory.path().join(PRIVATE_PROBE_MARKER_V1), &raw).unwrap();
        assert!(inspect_files(directory.path(), &expected).is_err());
        assert!(!directory.path().join(INTENT_FILE).exists());
        assert!(!directory.path().join(LOCK_FILE).exists());
        assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), raw);
    }
}

#[test]
fn intent_before_replace_is_resumed_and_completed_restart_is_byte_idempotent() {
    let directory = tempfile::tempdir().unwrap();
    let expected = file_protocol_fixture();
    let old = write_prior(directory.path(), &expected);
    let plan = inspect_files(directory.path(), &expected).unwrap();
    retain_intent(directory.path(), &plan.intent).unwrap(); // Simulated crash after durable intent.
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), old);
    let receipt_before = fs::read(directory.path().join(INTENT_FILE)).unwrap();
    commit_file_plan(inspect_files(directory.path(), &expected).unwrap()).unwrap();
    let marker_before = fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap();
    commit_file_plan(inspect_files(directory.path(), &expected).unwrap()).unwrap();
    assert_eq!(fs::read(directory.path().join(INTENT_FILE)).unwrap(), receipt_before);
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), marker_before);

    let mut other = expected.clone();
    other.pins.activation = Hash64::from_u64_word(92);
    assert!(inspect_files(directory.path(), &other).is_err());
    let args = Args { appdir: Some(directory.path().to_string_lossy().into_owned()), ..Args::default() };
    let legacy = Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS);
    assert!(preflight_minimal_transition_v1(&args, &legacy).is_err());
}

#[test]
fn missing_current_marker_requires_the_same_valid_durable_intent() {
    let directory = tempfile::tempdir().unwrap();
    let expected = file_protocol_fixture();
    fs::write(directory.path().join("unrelated-journal-sentinel"), b"unchanged").unwrap();
    assert!(inspect_files(directory.path(), &expected).is_err());
    write_prior(directory.path(), &expected);
    let plan = inspect_files(directory.path(), &expected).unwrap();
    retain_intent(directory.path(), &plan.intent).unwrap();
    fs::remove_file(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap();
    commit_file_plan(inspect_files(directory.path(), &expected).unwrap()).unwrap();
    assert_eq!(manifest(&fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap()).unwrap(), expected.next);
}

#[test]
fn malformed_changed_receipt_or_third_marker_cannot_replace_existing_metadata() {
    let expected = file_protocol_fixture();
    for mode in 0..6 {
        let directory = tempfile::tempdir().unwrap();
        write_prior(directory.path(), &expected);
        let plan = inspect_files(directory.path(), &expected).unwrap();
        retain_intent(directory.path(), &plan.intent).unwrap();
        match mode {
            0 => fs::write(directory.path().join(INTENT_FILE), b"{broken").unwrap(),
            1 => {
                let mut intent = plan.intent.clone();
                intent.prior_marker_sha256 = "wrong".into();
                fs::write(directory.path().join(INTENT_FILE), serde_json::to_vec(&intent).unwrap()).unwrap();
            }
            2 => {
                let mut intent: Value = serde_json::from_slice(&fs::read(directory.path().join(INTENT_FILE)).unwrap()).unwrap();
                intent["unrecognizedAuthority"] = serde_json::json!(true);
                fs::write(directory.path().join(INTENT_FILE), serde_json::to_vec(&intent).unwrap()).unwrap();
            }
            3 | 4 => {
                let mut intent = plan.intent.clone();
                let endpoint = if mode == 3 { &mut intent.prior_marker } else { &mut intent.next_marker };
                let mut changed = manifest(endpoint.as_bytes()).unwrap();
                changed["skipProofOfWork"] = serde_json::json!(true);
                *endpoint = serde_json::to_string(&changed).unwrap();
                intent.prior_marker_sha256 = digest(intent.prior_marker.as_bytes()).unwrap();
                intent.next_marker_sha256 = digest(intent.next_marker.as_bytes()).unwrap();
                fs::write(directory.path().join(INTENT_FILE), serde_json::to_vec(&intent).unwrap()).unwrap();
            }
            _ => fs::write(directory.path().join(PRIVATE_PROBE_MARKER_V1), b"{}").unwrap(),
        }
        let before_marker = fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap();
        let before_receipt = fs::read(directory.path().join(INTENT_FILE)).unwrap();
        assert!(commit_file_plan(plan).is_err());
        assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), before_marker);
        assert_eq!(fs::read(directory.path().join(INTENT_FILE)).unwrap(), before_receipt);
    }
}

#[test]
fn changed_prior_bytes_after_native_preparation_are_detected_without_intent() {
    let directory = tempfile::tempdir().unwrap();
    let expected = file_protocol_fixture();
    write_prior(directory.path(), &expected);
    let plan = inspect_files(directory.path(), &expected).unwrap();
    let reformatted = serde_json::to_vec(&expected.prior).unwrap();
    fs::write(directory.path().join(PRIVATE_PROBE_MARKER_V1), &reformatted).unwrap();
    assert!(commit_file_plan(plan).is_err());
    assert!(!directory.path().join(INTENT_FILE).exists());
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), reformatted);
}

#[test]
fn cooperating_concurrent_same_transition_keeps_one_immutable_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let expected = file_protocol_fixture();
    let prior = write_prior(directory.path(), &expected);
    let first = inspect_files(directory.path(), &expected).unwrap();
    let second = inspect_files(directory.path(), &expected).unwrap();
    let one = std::thread::spawn(move || commit_file_plan(first));
    let two = std::thread::spawn(move || commit_file_plan(second));
    one.join().unwrap().unwrap();
    two.join().unwrap().unwrap();
    let intent = read_receipt(directory.path());
    assert_eq!(intent.prior_marker.as_bytes(), prior);
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), intent.next_marker.as_bytes());
}

#[test]
fn legacy_config_without_intent_retains_the_existing_exact_marker_path() {
    let directory = tempfile::tempdir().unwrap();
    let args = Args { appdir: Some(directory.path().to_string_lossy().into_owned()), ..Args::default() };
    let config = Config::new(kaspa_consensus_core::config::params::DEVNET_PARAMS);
    assert!(!preflight_minimal_transition_v1(&args, &config).unwrap());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    super::super::pin_owned_probe_directory(&args, &config).unwrap();
    let before = fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap();
    assert!(!preflight_minimal_transition_v1(&args, &config).unwrap());
    super::super::pin_owned_probe_directory(&args, &config).unwrap();
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), before);
    assert!(!directory.path().join(INTENT_FILE).exists());
}

#[test]
fn already_new_manifest_without_its_original_transition_intent_is_not_an_initialization_path() {
    let directory = tempfile::tempdir().unwrap();
    let expected = file_protocol_fixture();
    let raw = serde_json::to_vec_pretty(&expected.next).unwrap();
    fs::write(directory.path().join(PRIVATE_PROBE_MARKER_V1), &raw).unwrap();
    assert!(inspect_files(directory.path(), &expected).is_err());
    assert_eq!(fs::read(directory.path().join(PRIVATE_PROBE_MARKER_V1)).unwrap(), raw);
    assert!(!directory.path().join(INTENT_FILE).exists());
}
