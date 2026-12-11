use super::*;
use libcrux_ml_dsa::ml_dsa_87;
use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt};

fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }
fn seed(path: &Path, byte: u8) {
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path).unwrap();
    file.write_all(&[byte; 32]).unwrap();
}
fn worker(root: &Path) -> Worker {
    let params = kaspa_consensus_core::config::params::DEVNET_PARAMS;
    let keys = [ml_dsa_87::generate_key_pair([41; 32]), ml_dsa_87::generate_key_pair([42; 32])]
        .each_ref().map(|k| *k.verification_key.as_ref());
    let channels = std::array::from_fn(|i| common_keys::channel_commitment(
        ml_dsa_87::generate_key_pair([43 + i as u8; 32]).verification_key.as_ref()));
    let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
    let terms = DutyKeyPolicyTermsV1 { version: 1, genesis: params.genesis.hash,
        consensus_params: params.consensus_params_id(), consensus_schedule: params.consensus_schedule_id(),
        profile: h(2), initial_assignment: h(3), initial_authority: h(4),
        owner: kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&keys[0]),
        worker: kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&keys[1]), channels,
        maximum_successor_generations: 2, not_before_daa: 5, expires_daa: 10, drain_until_daa: 20,
        maximum_bindings: 2, maximum_signed_bytes: 2 * width, maximum_retained_bytes: 4 * width,
        maximum_role_exposure_sompi: 100, maximum_service_until_daa: 900, maximum_evidence_until_daa: 1000 };
    Worker { root: root.into(), journal: root.into(), params, id: terms.id().unwrap(), terms, keys, activation: None, intents: Vec::new(),
        role_cursor: 0, role_references: BTreeMap::new() }
}
fn intent(parent: u64, assignment: u64, generation: u16) -> Intent {
    use kaspa_consensus_core::palw_tb1::{common_role::handover::ScheduleOpening, rebootstrap::RecoveryRound};
    let opening = ScheduleOpening { rounds: std::array::from_fn(|i| RecoveryRound {
        vss_and_freeze_blue: [1, 2, 3, 4, 5, 6].map(|n| n + i as u64 * 20),
        release_from_daa: 10 + i as u64 * 20, deadline_exclusive_daa: 20 + i as u64 * 20,
        freeze_policy: h(20 + i as u64) }), blue_stride: 100, daa_stride: 100 };
    let proposal = DefaultScheduleProposal { source_parent: h(6), rules_version: 1, opening };
    Intent { parent_assignment: h(3), parent_authority: h(parent), generation, assignment: h(assignment),
        seat: 0, terms: h(7), proposal: borsh::to_vec(&proposal).unwrap() }
}

#[test]
fn duty_key_restart_replays_the_original_intent_without_replenishing_its_allowance() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = worker(dir.path());
    let original = intent(4, 8, 1);
    assert_eq!(first.reserve_intent(&original, 5).unwrap(), 0);
    let bytes = std::fs::read(dir.path().join(first.name(0, "intent"))).unwrap();
    let mut restarted = worker(dir.path());
    restarted.restore_intents().unwrap();
    assert_eq!(restarted.intents, vec![original.clone()]);
    assert_eq!(restarted.reserve_intent(&original, 19).unwrap(), 0);
    assert_eq!(std::fs::read(dir.path().join(first.name(0, "intent"))).unwrap(), bytes);
    let mut changed = original.clone(); changed.terms = h(999);
    assert!(restarted.reserve_intent(&changed, 6).is_err());
    let mut changed = original.clone(); changed.proposal[0] ^= 1;
    assert!(restarted.reserve_intent(&changed, 6).is_err());
    assert!(restarted.reserve_intent(&intent(9, 10, 2), 10).is_err(), "expiry closes fresh signatures");
    assert_eq!(restarted.reserve_intent(&intent(9, 10, 2), 9).unwrap(), 1);
    assert!(restarted.reserve_intent(&intent(11, 12, 2), 9).is_err(), "restart cannot reset binding count");
    assert!(restarted.reserve_intent(&original, 20).is_err(), "the original drain deadline is exclusive");
}

#[test]
fn duty_key_recovery_refuses_gap_duplicate_predecessor_and_packet_without_intent() {
    for case in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let mut source = worker(dir.path());
        let original = intent(4, 8, 1);
        let bytes = borsh::to_vec(&original).unwrap();
        match case {
            0 => retain_once(dir.path(), &source.name(1, "intent"), &bytes).unwrap(),
            1 => {
                retain_once(dir.path(), &source.name(0, "intent"), &bytes).unwrap();
                retain_once(dir.path(), &source.name(1, "intent"), &bytes).unwrap();
            }
            _ => retain_once(dir.path(), &source.name(0, "packet"), &[1, 2, 3]).unwrap(),
        }
        assert!(source.restore_intents().is_err(), "corrupt journal case {case} cannot authorize signing");
    }
}

#[test]
fn duty_key_runtime_checks_existing_owner_worker_and_every_channel_before_signing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("common-87-keys")).unwrap();
    let paths = ["resident-duty-owner-87.seed", "common-87-keys/common-signing-87.seed",
        "common-87-keys/common-channel-EXEC-87.seed", "common-87-keys/common-channel-PANEL-87.seed",
        "common-87-keys/common-channel-ROLE-87.seed"];
    for (i, name) in paths.iter().enumerate() { seed(&dir.path().join(name), 41 + i as u8); }
    let source = worker(dir.path());
    source.check_local_keys().unwrap();
    for (i, name) in paths.iter().enumerate() {
        seed(&dir.path().join(name), 99);
        assert!(source.check_local_keys().is_err(), "a different existing key is not covered: {name}");
        seed(&dir.path().join(name), 41 + i as u8);
    }
    source.check_local_keys().unwrap();
    std::fs::remove_file(dir.path().join(paths[4])).unwrap();
    assert!(source.check_local_keys().is_err(), "a missing channel key is never regenerated");
    assert!(!dir.path().join(paths[4]).exists());
}

#[test]
fn duty_key_scope_rejects_unknown_native_authority_and_out_of_range_intents() {
    let dir = tempfile::tempdir().unwrap();
    let source = worker(dir.path());
    assert!(source.permitted_generation(&PalwChainStateV2::genesis(), h(3)).is_err(),
        "a local policy cannot manufacture the initial native key authority");
    for generation in [0, 3, u16::MAX] {
        assert!(source.check_shape(&intent(4, 8, generation)).is_err());
    }
    let mut changed = intent(4, 8, 1); changed.seat = 4;
    assert!(source.check_shape(&changed).is_err());
    let mut changed = intent(4, 8, 1); changed.parent_authority = Hash64::default();
    assert!(source.check_shape(&changed).is_err());
    let mut changed = intent(4, 8, 1); changed.proposal.pop();
    assert!(source.check_shape(&changed).is_err());
}

#[test]
fn original_v7_and_schedule_intents_are_disjoint_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut worker = worker(dir.path());
    let scheduled = intent(4, 8, 1);
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..scheduled.clone() };
    assert_eq!(original.wire_format(), (common_keys::TAG, common_keys::PAYLOAD_LEN));
    assert_eq!(scheduled.wire_format(), (common_keys::SCHEDULE_TAG, common_keys::SCHEDULE_PAYLOAD_LEN));
    assert!(worker.check_shape(&original).is_err());
    worker.terms.version = 2;
    assert!(worker.terms.check_finite().is_err());
    worker.terms.profile = worker.params.genesis.hash;
    worker.terms.check_finite().unwrap();
    assert!(worker.check_shape(&scheduled).is_err());
    assert!(worker.check_shape(&Intent { terms: h(7), ..original.clone() }).is_err());
    worker.reserve_intent(&original, 5).unwrap();
    worker.intents.clear();
    worker.restore_intents().unwrap();
    assert_eq!(worker.reserve_intent(&original, 19).unwrap(), 0);
    assert!(worker.reserve_intent(&Intent { assignment: h(9), ..original.clone() }, 19).is_err());
    assert!(worker.reserve_intent(&Intent { parent_authority: h(10), assignment: h(11), ..original }, 19).is_err());
}
