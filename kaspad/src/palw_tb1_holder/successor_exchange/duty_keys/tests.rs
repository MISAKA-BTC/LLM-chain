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

fn ordinary_params() -> Params {
    let overrides = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"), "/../misaka/apps/dnsseeder/tests/t12-24618.json"
    ))).unwrap();
    kaspa_consensus_core::config::params::palw_t12_shipped_params().override_params(overrides).unwrap()
}

fn ordinary_terms() -> DutyKeyPolicyTermsV1 {
    let params = ordinary_params();
    let mut terms = worker(Path::new(".")).terms;
    terms.version = 3;
    terms.genesis = params.genesis.hash;
    terms.consensus_params = params.consensus_params_id();
    terms.consensus_schedule = params.consensus_schedule_id();
    terms.profile = kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id();
    terms.not_before_daa = 32_101;
    terms.expires_daa = 33_000;
    terms.drain_until_daa = 33_100;
    terms.maximum_service_until_daa = 34_000;
    terms.maximum_evidence_until_daa = 35_000;
    terms
}

#[test]
fn ordinary_t12_policy_binds_both_signatures_to_its_public_scope() {
    use misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::{DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN};
    let terms = ordinary_terms();
    let message = borsh::to_vec(&terms).unwrap();
    let sign = |seed, domain: &[u8]| {
        let key = ml_dsa_87::generate_key_pair([seed; 32]);
        let proof = ml_dsa_87::sign(&key.signing_key, &message, domain, [0; 32]).unwrap();
        (faster_hex::hex_string(key.verification_key.as_slice()), faster_hex::hex_string(proof.as_ref()))
    };
    let (owner_key_hex, owner_signature_hex) = sign(41, DUTY_KEY_OWNER_DOMAIN);
    let (worker_key_hex, worker_signature_hex) = sign(42, DUTY_KEY_WORKER_DOMAIN);
    let mut policy = SignedDutyKeyPolicyV1 { terms, owner_key_hex, worker_key_hex, owner_signature_hex, worker_signature_hex };
    policy.verify().unwrap();
    std::mem::swap(&mut policy.owner_signature_hex, &mut policy.worker_signature_hex);
    assert!(policy.verify().is_err());
    std::mem::swap(&mut policy.owner_signature_hex, &mut policy.worker_signature_hex);
    policy.terms.maximum_role_exposure_sompi += 1;
    assert!(policy.verify().is_err());
    policy.terms.maximum_role_exposure_sompi -= 1;
    policy.terms.version = 1;
    assert!(policy.verify().is_err());
}

#[test]
fn ordinary_t12_rejects_other_networks_profiles_and_reused_keys() {
    let mut params = ordinary_params();
    let terms = ordinary_terms();
    terms.check_finite().unwrap();
    let unconfigured = kaspa_consensus_core::config::params::palw_t12_shipped_params();
    assert!(!ordinary_scope(&unconfigured, terms.profile, terms.not_before_daa));
    assert!(!ordinary_scope(&params, terms.profile, 24_617));
    assert!(ordinary_scope(&params, terms.profile, 24_618));
    check_profile(&params, &terms).unwrap();
    assert!(check_profile(&kaspa_consensus_core::config::params::DEVNET_PARAMS, &terms).is_err());
    for version in [1, 2, 4, 5, 6] {
        let other = DutyKeyPolicyTermsV1 { version, ..terms.clone() };
        assert!(check_profile(&params, &other).is_err());
    }
    let invalid = |other: DutyKeyPolicyTermsV1| assert!(other.check_finite().is_err());
    invalid(DutyKeyPolicyTermsV1 { worker: terms.owner, ..terms.clone() });
    invalid(DutyKeyPolicyTermsV1 { channels: [h(9); 3], ..terms.clone() });
    invalid(DutyKeyPolicyTermsV1 { profile: h(9), ..terms.clone() });
    invalid(DutyKeyPolicyTermsV1 { genesis: h(9), ..terms.clone() });
    invalid(DutyKeyPolicyTermsV1 { maximum_bindings: 3, ..terms.clone() });
    assert!(check_profile(&params, &DutyKeyPolicyTermsV1 { consensus_schedule: kaspa_hashes::Hash::default(), ..terms.clone() }).is_err());
    params.palw_tb1_common_capacity = None;
    assert!(!ordinary_scope(&params, terms.profile, terms.not_before_daa));
}

#[test]
fn mainnet_mandate_uses_public_key02_without_isolated_fees_or_schedules() {
    let mut w = worker(Path::new("."));
    w.terms.version = 5;
    assert!(w.terms.public_key02() && w.original_binding() && w.staged_duty());
    assert!(!w.isolated_generation() && !w.uses_v7_fee_pools());
    assert!(w.check_shape(&intent(4, 8, 1)).is_err());
    assert!(!w.staged_scope(w.terms.not_before_daa));
    assert!(check_profile(&w.params, &w.terms).is_err());
    assert!(w.check_signing_window(w.terms.not_before_daa, false, false).is_err());
}

#[test]
fn scheduled_mainnet_intent_cannot_downgrade_or_refresh_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = worker(dir.path());
    w.terms.version = 6;
    w.id = w.terms.id().unwrap();
    assert!(w.staged_duty() && !w.original_binding() && !w.isolated_generation());
    let scheduled = intent(4, 8, 1);
    let legacy = Intent { terms: Hash64::default(), proposal: vec![], ..scheduled.clone() };
    assert!(w.check_shape(&legacy).is_err());
    assert!(w.check_shape(&scheduled).is_ok());
    assert!(w.check_signing_window(6, false, false).is_err());
    assert!(w.check_signing_window(10, true, false).is_err());
    assert!(w.check_signing_window(10, false, true).is_ok());
    assert!(w.check_signing_window(20, true, true).is_err());
    assert!(check_profile(&w.params, &w.terms).is_err());
    w.reserve_intent(&scheduled, 6).unwrap();
    w.intents.clear();
    w.restore_intents().unwrap();
    let mut other = scheduled.clone();
    other.proposal[0] ^= 1;
    assert!(w.reserve_intent(&other, 7).is_err());
    assert_eq!(w.intents, vec![scheduled]);
}

#[test]
fn scheduled_exchange_pins_proposal_channels_and_original_message() {
    let dir = tempfile::tempdir().unwrap();
    let scheduled = intent(4, 8, 1);
    let body = [7; common_keys::BODY_LEN];
    let prefix = [body.as_slice(), &scheduled.proposal, &[3; 4627]].concat();
    let channels = vec![9; 3 * common_keys::CHANNEL_ROW];
    let mut request = [b"TB1KPF06".as_slice(), &prefix, &channels].concat();
    let mut packet = [common_keys::SCHEDULE_TAG.as_slice(), &prefix, &[4; 4627], &channels].concat();
    assert_eq!(packet.len(), scheduled.wire_format().1);
    let parsed = scheduled.public_request(&request).unwrap();
    assert!(parsed.matches(&packet));
    let path = dir.path().join("message");
    std::fs::write(&path, body).unwrap();
    assert!(parsed.check_journal(&path).is_err());
    std::fs::write(&path, [body.as_slice(), scheduled.terms.as_byte_slice()].concat()).unwrap();
    parsed.check_journal(&path).unwrap();
    for offset in [0, 8, 8 + body.len(), 8 + body.len() + scheduled.proposal.len(), packet.len() - 1] {
        packet[offset] ^= 1;
        assert!(!parsed.matches(&packet));
        packet[offset] ^= 1;
    }
    request[8 + body.len()] ^= 1;
    assert!(scheduled.public_request(&request).is_err());
    request[8 + body.len()] ^= 1;
    request[..8].copy_from_slice(b"TB1KPF01");
    assert!(scheduled.public_request(&request).is_err());
}

#[test]
fn ordinary_t12_resumes_same_key02_only_without_using_isolated_pools() {
    let dir = tempfile::tempdir().unwrap();
    let mut ordinary = worker(dir.path());
    ordinary.params = ordinary_params();
    ordinary.terms = ordinary_terms();
    ordinary.id = ordinary.terms.id().unwrap();
    assert!(ordinary.original_binding());
    assert!(!ordinary.uses_v7_fee_pools());
    let scheduled = intent(4, 8, 1);
    assert!(ordinary.check_shape(&scheduled).is_err());
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..scheduled };
    assert_eq!(original.wire_format().0, b"TB1KEY02");
    assert!(ordinary.reserve_intent(&original, 32_100).is_err());
    assert_eq!(ordinary.reserve_intent(&original, 32_101).unwrap(), 0);
    ordinary.intents.clear();
    ordinary.restore_intents().unwrap();
    assert_eq!(ordinary.reserve_intent(&original, 33_000).unwrap(), 0);
    assert!(ordinary.time(33_000, true).is_err());
    assert!(ordinary.reserve_intent(&Intent { assignment: h(55), ..original.clone() }, 32_102).is_err());
    assert!(ordinary.reserve_intent(&original, 33_100).is_err());
}

fn ordinary_worker(root: &Path) -> Worker {
    let mut source = worker(root);
    source.params = ordinary_params();
    source.terms = ordinary_terms();
    source.id = source.terms.id().unwrap();
    source
}

#[test]
fn ordinary_t12_payer_must_name_this_worker_and_share_a_fresh_daa() {
    let dir = tempfile::tempdir().unwrap();
    let source = ordinary_worker(dir.path());
    let ids = std::collections::HashSet::from([source.id()]);
    let check = |window| source.check_staged_funding(&ids, false, window);
    assert!(check(None).is_err());
    assert!(check(Some(32_000..32_101)).is_err());
    assert!(check(Some(33_000..33_100)).is_err());
    check(Some(32_100..32_102)).unwrap();
    check(Some(32_999..33_100)).unwrap();
    let window = Some(32_101..33_000);
    assert!(source.check_staged_funding(&ids, true, window.clone()).is_err());
    assert!(source.check_staged_funding(&std::collections::HashSet::from([h(9)]), false, window).is_err());
}

#[test]
fn ordinary_t12_unsigned_intent_cannot_reopen_intake_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = ordinary_worker(dir.path());
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..intent(4, 8, 1) };
    let path = dir.path().join(source.name(0, "intent"));
    assert_eq!(source.signing_record(&original, 32_101, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(source.signing_record(&original, 32_101, true).is_err(), "missing keys");
    assert!(!path.exists());
    std::fs::create_dir(dir.path().join("common-87-keys")).unwrap();
    for (i, name) in ["resident-duty-owner-87.seed", "common-87-keys/common-signing-87.seed",
        "common-87-keys/common-channel-EXEC-87.seed", "common-87-keys/common-channel-PANEL-87.seed",
        "common-87-keys/common-channel-ROLE-87.seed"].iter().enumerate() {
        seed(&dir.path().join(name), 41 + i as u8);
    }
    assert!(source.signing_record(&original, 32_101, true).is_err(), "missing storage key");
    assert!(!path.exists());
    seed(&dir.path().join("common-87-keys/storage.key"), 49);
    assert_eq!(source.signing_record(&original, 32_101, true).unwrap(), (0, None));
    let mut restarted = ordinary_worker(dir.path());
    restarted.restore_intents().unwrap();
    assert_eq!(restarted.signing_record(&original, 32_999, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(restarted.signing_record(&original, 32_999, true).unwrap(), (0, None));
    assert!(restarted.signing_record(&original, 33_000, true).is_err());
    assert_eq!(restarted.intents, vec![original.clone()]);
    // Only reopen the recorded bytes here. Native verification still runs in sign().
    let saved = original.quote_packet();
    retain_once(dir.path(), &restarted.name(0, "packet"), &saved).unwrap();
    assert_eq!(restarted.signing_record(&original, 33_099, false).unwrap(), (0, Some(saved)));
    assert!(restarted.signing_record(&original, 33_100, false).is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(restarted.signing_record(&original, 32_999, true).is_err());
    assert!(!path.exists(), "missing journal must not be regenerated");
}

#[test]
fn ordinary_t12_started_key02_requires_the_original_packet_without_reopening_keys() {
    let custody = tempfile::tempdir().unwrap();
    let journal = tempfile::tempdir().unwrap();
    let reopen = || {
        let mut worker = ordinary_worker(custody.path());
        worker.journal = journal.path().into();
        worker.restore_intents().unwrap();
        worker
    };
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..intent(4, 8, 1) };
    let mut first = reopen();
    first.reserve_intent(&original, 32_101).unwrap();
    assert_eq!(reopen().signing_record(&original, 32_102, true).unwrap(), (0, None));

    // Journal boundary only. The quote is never submitted to native verification.
    let packet = original.quote_packet();
    let name = format!("common-role-keys-{}-{}", original.assignment, original.seat);
    retain_once(custody.path(), &name, &packet[8..8 + common_keys::BODY_LEN]).unwrap();
    let mut restarted = reopen();
    let error = restarted.signing_record(&original, 32_102, true).unwrap_err();
    assert!(error.to_string().contains("SigningStateUncertain"));
    assert_eq!(restarted.intents, vec![original.clone()]);
    let other = Intent { seat: 1, ..original.clone() };
    restarted.check_unsigned_public(&other).unwrap();
    assert!(restarted.reserve_intent(&other, 32_102).is_err());

    let path = restarted.name(0, "packet");
    retain_once(journal.path(), &path, &packet).unwrap();
    assert_eq!(reopen().signing_record(&original, 33_099, false).unwrap(), (0, Some(packet)));
    assert!(reopen().signing_record(&original, 33_100, true).is_err());
    std::fs::remove_file(journal.path().join(path)).unwrap();
    assert!(reopen().signing_record(&original, 32_102, true).is_err());
}

#[test]
fn ordinary_t12_owner_checks_the_retained_request_before_signing() {
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    let dir = tempfile::tempdir().unwrap();
    let mut source = ordinary_worker(dir.path());
    let other = ordinary_worker(dir.path());
    let guard = source.lock_public_binding().unwrap();
    assert_eq!(other.lock_public_binding().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    drop(guard);
    assert!(other.lock_public_binding().unwrap().is_some());

    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..intent(4, 8, 1) };
    let index = source.reserve_intent(&original, 32_101).unwrap();
    let binding = CommonDutyKeyBinding {
        network: h(1), assignment: original.assignment, seat: original.seat, operator: h(10),
        bond: PalwBondKeyV2(TransactionOutpoint::new(h(30), 0)),
        signing_key: source.keys[1], channels: source.terms.channels,
    };
    // Exercise the policy and journal part of the guard only. Native
    // possession and selection checks run before it in authorize_proofs.
    let mut request = vec![0; local_keys::COMMON_ROLE_KEY_PROOF_BYTES];
    let retained = borsh::to_vec(&original).unwrap().len() + common_keys::BODY_LEN + request.len() + common_keys::PAYLOAD_LEN;
    assert!(retained <= 2 * common_keys::SCHEDULE_PAYLOAD_LEN);
    request[..8].copy_from_slice(b"TB1KPF01");
    request[8..8 + common_keys::BODY_LEN].copy_from_slice(&borsh::to_vec(&binding).unwrap());
    let check = |b: &CommonDutyKeyBinding| source.check_owner_request(index, &original, b, &request);
    assert!(check(&binding).is_err());
    retain_once(dir.path(), &source.name(index, "request"), &request).unwrap();
    check(&binding).unwrap();
    assert!(check(&CommonDutyKeyBinding { assignment: h(99), ..binding.clone() }).is_err());
    assert!(check(&CommonDutyKeyBinding { seat: 1, ..binding.clone() }).is_err());
    assert!(check(&CommonDutyKeyBinding { signing_key: source.keys[0], ..binding.clone() }).is_err());
    for i in 0..3 {
        let mut changed = binding.clone();
        changed.channels[i] = h(99);
        assert!(check(&changed).is_err());
    }
    let mut changed = request.clone();
    changed[10] ^= 1;
    assert!(source.check_owner_request(index, &original, &binding, &changed).is_err());
    let mut restarted = ordinary_worker(dir.path());
    restarted.restore_intents().unwrap();
    assert!(restarted.signing_record(&original, 32_102, true).is_err(),
        "a request alone must never trigger a second signature");
    retain_once(dir.path(), &source.name(index, "packet"), &original.quote_packet()).unwrap();
    assert!(check(&binding).is_err(), "an existing original closes owner signing");
}

#[test]
fn ordinary_t12_orphan_request_cannot_start_a_new_intent() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = ordinary_worker(dir.path());
    retain_once(dir.path(), &source.name(0, "request"), b"TB1KPF01").unwrap();
    assert!(source.restore_intents().is_err());
    assert!(source.intents.is_empty());
}

#[test]
fn expired_predecessor_keeps_the_original_intent_for_a_selected_reorg() {
    let dir = tempfile::tempdir().unwrap();
    let mut worker = ordinary_worker(dir.path());
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..intent(4, 8, 1) };
    let end = Some(32_460);
    assert_eq!(worker.reserve_intent(&original, 32_101).unwrap(), 0);
    let saved = original.quote_packet();
    retain_once(dir.path(), &worker.name(0, "packet"), &saved).unwrap();
    let mut restarted = ordinary_worker(dir.path());
    restarted.restore_intents().unwrap();
    for (parent, candidate) in [(32_459, 32_460), (32_460, 32_460), (32_461, 32_459)] {
        assert_eq!(Worker::binding_open(end, parent, candidate).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    assert!(restarted.incoming_phase([32_302, 32_310, 32_460], 32_460));
    Worker::binding_open(end, 32_459, 32_459).unwrap();
    assert_eq!(restarted.signing_record(&original, 32_459, false).unwrap(), (0, Some(saved)));
    assert_eq!(restarted.intents, vec![original]);
    Worker::binding_open(None, 32_460, 32_460).unwrap();
}

#[test]
fn ordinary_t12_activation_waits_for_all_predecessor_windows_without_extending_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = ordinary_worker(dir.path());
    let deadlines = [32_302, 32_310, 32_460];
    assert!(!source.incoming_phase(deadlines, 32_459));
    assert!(source.incoming_phase(deadlines, 32_460));
    assert!(!source.incoming_phase([32_461, 32_310, 32_460], 32_460));
    // Only a native builder can authorize the service start and Blue lead.
    assert!(source.incoming_phase(deadlines, 32_469));
    for version in [1, 2] {
        source.terms.version = version;
        assert!(!source.incoming_phase(deadlines, 32_469));
    }
}

#[test]
fn ordinary_t12_incoming_authority_is_bound_to_one_enrolled_successor_seat() {
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    let dir = tempfile::tempdir().unwrap();
    let source = ordinary_worker(dir.path());
    let next = h(9);
    let mut roster: Vec<_> = (0u8..4).map(|seat| CommonDutyKeyBinding {
        network: h(1), assignment: next, seat, operator: h(10 + u64::from(seat)),
        bond: PalwBondKeyV2(TransactionOutpoint::new(h(30), u32::from(seat))),
        signing_key: [seat; 2592], channels: source.terms.channels,
    }).collect();
    assert_eq!(source.incoming_seat(Some(1), next, &roster).unwrap(), None);
    roster[2].signing_key = source.keys[1];
    assert_eq!(source.incoming_seat(Some(1), next, &roster).unwrap(), Some(2));
    assert_eq!(source.incoming_seat(Some(2), next, &roster).unwrap(), Some(2));
    assert_eq!(source.incoming_seat(None, next, &roster).unwrap(), None);
    for generation in [0, 3, u16::MAX] {
        assert!(source.incoming_seat(Some(generation), next, &roster).is_err());
    }
    assert!(source.incoming_seat(Some(1), h(10), &roster).is_err());
    assert!(source.incoming_seat(Some(1), next, &roster[..3]).is_err());
    roster[2].channels.swap(0, 1);
    assert!(source.incoming_seat(Some(1), next, &roster).is_err());
    roster[2].channels = source.terms.channels;
    roster[3].signing_key = source.keys[1];
    assert!(source.incoming_seat(Some(1), next, &roster).is_err());
    roster[3].signing_key = [3; 2592];
    roster.swap(0, 1);
    assert!(source.incoming_seat(Some(1), next, &roster).is_err());
}

#[test]
fn ordinary_t12_changed_candidate_cannot_create_a_binding_intent() {
    use super::super::funding::CandidateGuard;
    struct Moving;
    impl ConsensusApi for Moving {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(9) }
        fn get_virtual_daa_score(&self) -> u64 { 32_150 }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut source = ordinary_worker(dir.path());
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..intent(4, 8, 1) };
    let clock = CandidateGuard::for_packet(original.wire_format().0, Some(8)).unwrap();
    let err = source.sign(&Moving, h(90), 0, &original, true, clock).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(source.intents.is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn six_successor_intents_restore_without_reopening_the_signed_scope() {
    let dir = tempfile::tempdir().unwrap();
    let reopen = || {
        let mut source = ordinary_worker(dir.path());
        let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
        source.terms.maximum_successor_generations = 6;
        source.terms.maximum_bindings = 6;
        source.terms.maximum_signed_bytes = 6 * width;
        source.terms.maximum_retained_bytes = 12 * width;
        source.id = source.terms.id().unwrap();
        source.restore_intents().unwrap();
        source
    };
    let rotation = |generation: u16| Intent {
        parent_assignment: h(99 + u64::from(generation)),
        parent_authority: h(199 + u64::from(generation)),
        generation,
        assignment: h(100 + u64::from(generation)),
        seat: (generation % 4) as u8,
        terms: Hash64::default(),
        proposal: Vec::new(),
    };
    for generation in 1..=6 {
        let next = rotation(generation);
        let index = usize::from(generation - 1);
        let mut current = reopen();
        assert_eq!(current.intents.len(), index);
        assert_eq!(current.reserve_intent(&next, 32_150).unwrap(), index);
        let mut restored = reopen();
        assert_eq!(restored.reserve_intent(&next, 32_150).unwrap(), index);
        let conflict = Intent { seat: (next.seat + 1) % 4, ..next };
        assert!(restored.reserve_intent(&conflict, 32_150).is_err());
    }
    let mut exhausted = reopen();
    assert_eq!(exhausted.intents.len(), 6);
    assert!(exhausted.reserve_intent(&rotation(7), 32_150).is_err());
    assert!(exhausted.reserve_intent(&rotation(6), 33_100).is_err());
}

#[cfg(feature = "private-integration-config")]
#[test]
fn isolated_duty_intent_requires_the_original_packet_even_before_expiry() {
    let dir = tempfile::tempdir().unwrap();
    // Journal-only fixture. No signable policy, native eligibility or elected seat.
    let reopen = || {
        let mut w = worker(dir.path());
        w.terms.version = 4;
        w.terms.profile = kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id();
        w.id = w.terms.id().unwrap();
        w.restore_intents().unwrap();
        w
    };
    let original = Intent { terms: Hash64::default(), proposal: Vec::new(), ..intent(4, 8, 1) };
    let mut first = reopen();
    let index = first.reserve_intent(&original, 5).unwrap();
    let mut restarted = reopen();
    for daa in [6, 10, 20, 7] {
        assert!(restarted.signing_record(&original, daa, true).is_err());
    }
    assert_eq!(restarted.intents, vec![original.clone()]);
    let saved = original.quote_packet();
    let name = first.name(index, "packet");
    retain_once(dir.path(), &name, &saved).unwrap();
    let mut restored = reopen();
    assert_eq!(restored.signing_record(&original, 19, false).unwrap(), (0, Some(saved)));
    assert!(restored.signing_record(&original, 20, true).is_err());
    std::fs::write(dir.path().join(name), b"TB1KEY02").unwrap();
    assert!(restored.signing_record(&original, 7, true).is_err());
}

#[cfg(feature = "private-integration-config")]
#[test]
fn isolated_316_six_role_windows_restore_exactly_six_bindings_through_g7() {
    // Journal and clock boundaries only. Quote bytes never pass native admission.
    let dir = tempfile::tempdir().unwrap();
    let reopen = || {
        let mut w = worker(dir.path());
        let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
        w.terms.version = 4;
        w.terms.profile = kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id();
        w.terms.maximum_successor_generations = 6;
        w.terms.maximum_bindings = 6;
        w.terms.maximum_signed_bytes = 6 * width;
        w.terms.maximum_retained_bytes = 12 * width;
        w.terms.expires_daa = 5 + 7 * 316;
        w.terms.drain_until_daa = w.terms.expires_daa + 144;
        w.terms.maximum_service_until_daa = w.terms.expires_daa;
        w.terms.maximum_evidence_until_daa = w.terms.drain_until_daa;
        w.id = w.terms.id().unwrap();
        w.restore_intents().unwrap();
        w
    };
    for g in 1..=6u16 {
        let n = u64::from(g);
        let end = 5 + n * 316;
        let original = Intent {
            parent_assignment: h(n + 2), parent_authority: h(20 + n), generation: g,
            assignment: h(n + 3), seat: (g % 4) as u8, terms: Hash64::default(), proposal: vec![],
        };
        let mut w = reopen();
        let i = w.reserve_intent(&original, end - 2).unwrap();
        assert_eq!(i, usize::from(g - 1));
        let bytes = original.quote_packet();
        retain_once(dir.path(), &w.name(i, "packet"), &bytes).unwrap();
        let mut restarted = reopen();
        for (selected, candidate) in [(end - 1, end), (end, end), (end + 1, end - 1)] {
            assert!(Worker::binding_open(Some(end), selected, candidate).is_err());
        }
        // The original selected view returns. No extra reservation, changed
        // seat, replacement signature or fresh admission is permitted.
        Worker::binding_open(Some(end), end - 2, end - 1).unwrap();
        assert_eq!(restarted.signing_record(&original, end - 1, false).unwrap(), (i, Some(bytes)));
        let changed = Intent { seat: (original.seat + 1) % 4, ..original };
        assert!(restarted.reserve_intent(&changed, end - 1).is_err());
        assert_eq!(restarted.intents.len(), i + 1);
    }
    let mut w = reopen();
    let extra = Intent { terms: Hash64::default(), proposal: vec![], ..intent(27, 10, 7) };
    assert!(w.reserve_intent(&extra, 5 + 6 * 316).is_err());
    assert_eq!(w.intents.len(), 6);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn scheduled_pending_owner_keeps_the_proposal_and_original_key_proofs_across_restart() {
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let open = || {
        let mut w = worker(root);
        w.terms.version = 6;
        w.id = w.terms.id().unwrap();
        w
    };
    let mut w = open();
    let i = intent(4, 8, 1);
    let slot = w.reserve_intent(&i, 6).unwrap();
    let binding = CommonDutyKeyBinding {
        network: h(9), assignment: i.assignment, seat: i.seat, operator: h(11),
        bond: PalwBondKeyV2(TransactionOutpoint::new(h(12), 0)), signing_key: w.keys[1], channels: w.terms.channels,
    };
    let body: [u8; common_keys::BODY_LEN] = borsh::to_vec(&binding).unwrap().try_into().unwrap();
    let consent = common_keys::BindingConsent::Schedule(i.terms);
    let message = consent.message(&body);
    let signer = ml_dsa_87::generate_key_pair([42; 32]);
    let proof = ml_dsa_87::sign(&signer.signing_key, &message, consent.worker_domain(), [0; 32]).unwrap();
    let mut request = [b"TB1KPF06".as_slice(), &body, &i.proposal, proof.as_slice()].concat();
    for (seed, domain) in [43u8, 44, 45].into_iter().zip(common_keys::CHANNEL_DOMAINS) {
        let pair = ml_dsa_87::generate_key_pair([seed; 32]);
        let signature = ml_dsa_87::sign(&pair.signing_key, &body, domain, [0; 32]).unwrap();
        request.extend_from_slice(pair.verification_key.as_slice());
        request.extend_from_slice(signature.as_slice());
    }
    let pin = format!("common-role-keys-{}-{}", i.assignment, i.seat);
    retain_once(root, &pin, &message).unwrap();
    w.stage_owner(slot, &i, OwnerMode::Local, &request).unwrap();
    drop(w);
    let mut restored = open();
    restored.restore_intents().unwrap();
    let original = restored.pending_owner(slot, &i, OwnerMode::Local).unwrap().unwrap();
    let parsed = i.public_request(&original).unwrap();
    let checked = CommonDutyKeyBinding::verify_possessions_for(parsed.body, parsed.possession, parsed.channels, parsed.consent).unwrap();
    assert_eq!(checked, binding);
    let pending = root.join(restored.name(slot, "owner-pending"));
    let mut wrong = original.clone();
    wrong[8 + common_keys::BODY_LEN] ^= 1;
    std::fs::write(&pending, &wrong).unwrap();
    assert!(open().restore_intents().is_err());
    std::fs::write(&pending, &original).unwrap();
    std::fs::write(root.join(&pin), body).unwrap();
    assert!(open().restore_intents().is_err());
    std::fs::write(root.join(pin), message.as_ref()).unwrap();
    restored.begin_owner(slot, &i, OwnerMode::Local, &original).unwrap();
    restored.check_owner_request(slot, &i, &checked, &original).unwrap();
    assert!(restored.signing_record(&i, 7, true).is_err());
}

#[test]
fn selected_edge_separates_reviewed_public_grants_from_isolated_and_legacy_duties() {
    for version in 1..=7 {
        for public in [false,true] {
            let accepts = |active, installed| Worker::edge_scope(version,public,active,h(9),installed);
            assert_eq!(accepts(true,Some(h(9))),if public { matches!(version,5|6) } else { version==4 });
            assert!(!accepts(false,Some(h(9))));
            assert!(!accepts(true,Some(h(10))));
            assert!(!accepts(true,None));
        }
    }
    assert!(!Worker::edge_scope(6,true,true,Hash64::default(),Some(Hash64::default())));
}

#[test]
fn staged_public_version_alone_cannot_supply_the_selected_authority() {
    struct NoReader;
    impl ConsensusApi for NoReader {
        fn get_virtual_daa_score(&self) -> u64 { 6 }
    }
    let mut w = worker(Path::new("."));
    for version in [5,6] {
        w.terms.version=version;
        assert!(!w.selected_key_authority(&NoReader,h(1),0,&intent(4,8,1),Some(h(9))).unwrap());
    }
}
