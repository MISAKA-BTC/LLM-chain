//! Candidate tests: compile/run only in the parent-owned integrated build.
use super::*;

fn fixture() -> (tempfile::TempDir, Sink) {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("worker.jsonl");
    let (file, status) = create_outputs(&output).unwrap();
    let settings = Settings {
        version: 1,
        run_id: "fixture".into(),
        node_id: "node-fixture".into(),
        output: output.clone(),
        maximum_bytes: 65536,
        maximum_sessions: 4,
        source_commit: None,
        startup_manifest_sha256: None,
        manual_audit_manifest_sha256: None,
    };
    let session = Arc::new(Session {
        settings,
        id: "fixture-session".into(),
        boot_id: Some("fixture-boot".into()),
        process_id: 123,
        initialized_utc: None,
        binary_sha256: "00".repeat(32),
        binary_file_identity: json!({"fixture":true}),
        config_sha256: "11".repeat(32),
        output_file: output,
        origin: Instant::now(),
    });
    (dir, Sink { session, file, status, written: 0, last_sequence: 0, disabled: false })
}

#[test]
fn runtime_events_cap_retains_a_terminal_and_never_grows_or_overwrites_after_stop() {
    let (_dir, mut sink) = fixture();
    for sequence in 1..100 {
        sink.append(json!({"sequence":sequence,"fixture":"x".repeat(8192)}), sequence).unwrap();
        if sink.disabled {
            break;
        }
    }
    assert!(sink.disabled);
    let path = &sink.session.output_file;
    let before = std::fs::read(path).unwrap();
    assert!(before.len() as u64 <= sink.session.settings.maximum_bytes);
    let records: Vec<Value> = String::from_utf8(before.clone()).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
    assert_eq!(records.last().unwrap()["kind"], "telemetry_stopped");
    assert_eq!(records.last().unwrap()["reason"], "maximum_bytes");
    sink.append(json!({"would_be_a_new_trial":true}), 999).unwrap();
    assert_eq!(std::fs::read(&sink.session.output_file).unwrap(), before);
    let status: Value =
        serde_json::from_slice(&std::fs::read(format!("{}.status.json", sink.session.output_file.display())).unwrap()).unwrap();
    assert_eq!(status["state"], "capacity_exhausted");
    assert_eq!(status["coverage_complete"], false);
}

#[test]
fn runtime_events_never_truncate_a_previous_session_or_follow_output_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let prior = dir.path().join("prior.jsonl");
    std::fs::write(&prior, b"retained prior evidence\n").unwrap();
    assert!(create_outputs(&prior).is_err());
    assert_eq!(std::fs::read(&prior).unwrap(), b"retained prior evidence\n");
    let alias = dir.path().join("alias.jsonl");
    std::os::unix::fs::symlink(&prior, &alias).unwrap();
    assert!(create_outputs(&alias).is_err());
    assert_eq!(std::fs::read(&prior).unwrap(), b"retained prior evidence\n");
}

#[test]
fn runtime_events_active_status_does_not_assert_an_experiment_or_complete_coverage() {
    let (_dir, mut sink) = fixture();
    sink.append(json!({"kind":"fixture"}), 1).unwrap();
    let status: Value =
        serde_json::from_slice(&std::fs::read(format!("{}.status.json", sink.session.output_file.display())).unwrap()).unwrap();
    assert_eq!(status["state"], "active");
    assert_eq!(status["experiment_started"], false);
    assert_eq!(status["coverage_complete"], false);
    assert_eq!(status["last_written_sequence"], "1");
}

#[test]
fn runtime_events_preserve_clock_domains_and_do_not_invent_native_occurrence() {
    let (_dir, sink) = fixture();
    let stamp = Stamp {
        utc: Some("2026-12-10T00:00:00.000000007Z".into()),
        utc_unix_ns: Some("1796860800000000007".into()),
        monotonic_ns: "9".into(),
    };
    let row = sink.session.common("inference_started", stamp, 1);
    assert_eq!(row["utc_unix_ns"], "1796860800000000007");
    assert_eq!(row["monotonic_ns"], "9");
    assert_eq!(row["native_ms"], Value::Null);
    assert_eq!(row["selected_state"], Value::Null);
    assert_eq!(row["experiment_window_authority"], false);
    assert!(row["monotonic_domain"].as_str().unwrap().contains("fixture-boot/process/fixture-session"));
    assert_eq!(utc_text(UNIX_EPOCH - std::time::Duration::from_secs(1)), (None, None));
}

#[test]
fn runtime_events_hashes_the_supplied_executable_bytes_using_sha256() {
    let mut binary = tempfile::tempfile().unwrap();
    binary.write_all(b"abc").unwrap();
    binary.seek(SeekFrom::Start(0)).unwrap();
    assert_eq!(sha256_reader(binary).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn runtime_events_rejects_oversized_record_without_partial_append() {
    let (_dir, mut sink) = fixture();
    let before = sink.file.metadata().unwrap().len();
    assert!(sink.append(json!({"fixture":"x".repeat(MAX_ROW)}), 1).is_err());
    assert_eq!(sink.file.metadata().unwrap().len(), before);
    assert_eq!(sink.last_sequence, 0);
}

#[test]
fn runtime_events_same_config_restart_uses_distinct_names_and_finite_session_stock() {
    let (dir, _sink) = fixture();
    let mut settings = Settings {
        version: 1,
        run_id: "same-run".into(),
        node_id: "same-node".into(),
        output: dir.path().join("events"),
        maximum_bytes: 65536,
        maximum_sessions: 2,
        source_commit: None,
        startup_manifest_sha256: None,
        manual_audit_manifest_sha256: None,
    };
    let (first, mut first_file, _) = create_session_outputs(&settings, "process-one").unwrap();
    first_file.write_all(b"retained first session\n").unwrap();
    let (second, mut second_file, _) = create_session_outputs(&settings, "process-two").unwrap();
    second_file.write_all(b"retained second session\n").unwrap();
    assert_ne!(first, second);
    assert!(create_session_outputs(&settings, "process-three").is_err());
    assert_eq!(std::fs::read(&first).unwrap(), b"retained first session\n");
    assert_eq!(std::fs::read(&second).unwrap(), b"retained second session\n");
    // Collision does not overwrite old evidence even with spare namespace stock.
    settings.maximum_sessions = 3;
    assert!(create_session_outputs(&settings, "process-one").is_err());
    assert_eq!(std::fs::read(&first).unwrap(), b"retained first session\n");
}

#[test]
fn paid_miner_binds_retry_events_to_the_signed_slot_and_full_gc2_work() {
    let hash = |n| Hash64::from_bytes([n; 64]);
    let observe = |job, slot, gc2| {
        paid_miner(
            PaidMinerIdentity { model: hash(11), inventory: hash(12), owner: hash(13), producer: hash(14) },
            hash(0),
            hash(1),
            hash(2),
            job,
            hash(4),
            slot,
            hash(5),
            [6; 32],
            gc2,
        )
    };
    let initial = observe(hash(3), 7, Some((hash(8), hash(9))));
    let retry = observe(hash(3), 7, Some((hash(8), hash(9))));
    let next = observe(hash(10), 8, None);
    assert_ne!(initial.attempt, retry.attempt);
    assert_eq!(initial.identity, retry.identity);
    assert_eq!(initial.identity["model_id"], json!(hash(11)));
    assert_eq!(initial.identity["inventory_root"], json!(hash(12)));
    assert_eq!(initial.identity["owner_id"], json!(hash(13)));
    assert_eq!(initial.identity["producer_id"], json!(hash(14)));
    assert_eq!(initial.identity["job_id"], json!(hash(3)));
    assert_eq!(initial.identity["canonical_attempt"], json!(hash(8)));
    assert_eq!(initial.identity["work_key"], json!(hash(9)));
    assert_eq!(next.identity["exec_slot"], "8");
    assert_ne!(initial.identity["job_id"], next.identity["job_id"]);
    assert!(next.identity["canonical_attempt"].is_null());
}
