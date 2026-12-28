use super::*;
use serde_json::json;

fn inventory(path: &Path, scope: &str) {
    let peak = json!({"connections":1,"ranges":1,"in_flight":50,"ram":60,"io_bytes":100});
    let transfer = |peer: &str, start, end| {
        json!({
            "job":"work","from":peer,"to":"host","links":["shared"],"release_ms":start,"deadline_ms":end,"tail_ms":10,
            "canonical_bytes":40,"framing_and_openings":10,"attempts":2,"peak":peak,
        })
    };
    let rates = json!([{"out":"a"},{"out":"b"},{"in":"host"},{"link":"shared"}])
        .as_array()
        .unwrap()
        .iter()
        .map(|axis| json!({"axis":axis,"cap_bps":1_000_000,"evidence":"fixture"}))
        .collect::<Vec<_>>();
    let limits = json!([{"host":"a"},{"host":"b"},{"host":"host"},{"job":"work"},{"peer":["a","host"]},{"peer":["b","host"]}])
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| json!({"resource":resource,"peak":peak,"wire_bytes":200}))
        .collect::<Vec<_>>();
    let plan = json!({
        "scope":scope,
        "transfers":[transfer("a",100,200),transfer("b",200,300)],
        "rates":rates,"limits":limits,
    });
    fs::write(path, serde_json::to_vec(&plan).unwrap()).unwrap();
}

#[test]
fn metered_delivery_spends_before_io_and_reopens_without_refilling_attempts() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("original");
    inventory(&path, "selected");
    let open = || DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    let run = open();
    let reserve = |run: &DeliveryRun, peer, at, binding| run.reserve_at("work", binding, peer, false, 1, || Ok(at));
    assert!(reserve(&run, "a", 99, [1; 32]).is_err());
    let first = reserve(&run, "a", 100, [1; 32]).unwrap();
    assert_eq!(first.cap, 40);
    assert!(first.check(190).is_err());
    assert!(reserve(&open(), "a", 120, [1; 32]).is_err());
    assert!(reserve(&open(), "b", 201, [1; 32]).is_err());
    drop(first);
    let resumed = open();
    assert!(reserve(&resumed, "a", 110, [2; 32]).is_err());
    assert!(resumed.reserve_at("work", [1; 32], "a", true, 1, || Ok(105)).is_err());
    assert!(resumed.reserve_at("work", [1; 32], "a", false, 41, || Ok(105)).is_err());
    drop(reserve(&resumed, "a", 115, [1; 32]).unwrap());
    assert!(reserve(&open(), "a", 125, [1; 32]).is_err());
    assert!(reserve(&open(), "b", 220, [2; 32]).is_err());
    drop(reserve(&open(), "b", 220, [1; 32]).unwrap());
    assert!(reserve(&resumed, "b", 210, [1; 32]).is_err());
    drop(reserve(&open(), "b", 240, [1; 32]).unwrap());
    assert!(reserve(&open(), "b", 250, [1; 32]).is_err());
}

#[test]
fn changed_scope_or_torn_meter_is_never_fresh_capacity() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("original");
    inventory(&path, "selected");
    assert!(DeliveryRun::prepare(&path, true).unwrap().1.is_none());
    assert!(!tmp.path().join("original.delivery-usage").exists());
    let run = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    let next = |run: &DeliveryRun| run.reserve_at("work", [1; 32], "a", false, 1, || Ok(120));
    drop(next(&run).unwrap());
    inventory(&path, "other-branch");
    assert!(next(&run).is_err());
    assert!(next(&DeliveryRun::prepare(&path, false).unwrap().1.unwrap()).is_err());
    inventory(&path, "selected");
    fs::write(run.directory().join("spent"), b"partial").unwrap();
    assert!(next(&run).is_err());
}

#[test]
fn evidence_directory_attempts_bind_the_claim_and_are_charged_even_for_a_missing_manifest() {
    use crate::evidence::{ClaimRoots, fs::chunk_path};
    use crate::transport::ProviderSpecV1;
    use kaspa_hashes::Hash64;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("original");
    let provider = ProviderSpecV1::Dir(tmp.path().join("provider"));
    let peer = provider.id();
    let id = Hash64::from_bytes([1; 64]);
    let roots = ClaimRoots {
        network_domain: id,
        trace_root: id,
        output_root: id,
        execution_root: id,
        trace_chunk_count: 1,
        retention_deadline: 100,
    };
    let peak = json!({"connections":1,"ranges":1,"in_flight":50,"ram":60,"io_bytes":100});
    let rate = |axis: serde_json::Value| json!({"axis":axis,"cap_bps":1_000_000,"evidence":"fixture"});
    let limit = |resource: serde_json::Value| json!({"resource":resource,"peak":peak,"wire_bytes":100});
    let plan = json!({
        "scope":"same selected branch",
        "transfers":[{"job":id.to_string(),"from":peer,"to":"host","links":[],"release_ms":0,"deadline_ms":u64::MAX-1,"tail_ms":10,
            "canonical_bytes":40,"framing_and_openings":10,"attempts":2,"peak":peak}],
        "rates":[rate(json!({"out":peer})),rate(json!({"in":"host"}))],
        "limits":[limit(json!({"host":peer})),limit(json!({"host":"host"})),limit(json!({"job":id.to_string()})),limit(json!({"peer":[peer,"host"]}))],
    });
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let open =
        |r: &ClaimRoots| DeliveryRun::prepare(&path, false).unwrap().1.unwrap().evidence(std::slice::from_ref(&provider), id, r);
    assert!(open(&roots)[0].manifest_for(&id.to_string()).unwrap().is_none());
    let chunk = chunk_path(Path::new(&peer), id, 0);
    fs::create_dir_all(chunk.parent().unwrap()).unwrap();
    fs::write(&chunk, b"body").unwrap();
    assert!(open(&ClaimRoots { trace_root: Hash64::default(), ..roots })[0].fetch_chunk(id, 0).is_err());
    assert_eq!(open(&roots)[0].fetch_chunk(id, 0).unwrap(), b"body");
    assert!(open(&roots)[0].fetch_chunk(id, 0).is_err());
    let report = DeliveryRun::read_usage(&path).unwrap();
    let received = &report["rows"][0]["observed"][0];
    assert_eq!(received["samples"], 2);
    assert_eq!(received["layer"], "directory_object");
    assert_eq!(received["forward_bytes"], "4");
    assert_eq!(report["unknown_attempts"], 0);
}

#[cfg(unix)]
#[test]
fn metered_retention_extension_keeps_the_old_manifest_until_new_chunks_exist() {
    use crate::evidence::{ClaimRoots, EvidenceManifestV1, fs as store, manifest_id_v1};
    use crate::transport::ProviderSpecV1;
    use kaspa_consensus_core::tx::TransactionOutpoint;
    use kaspa_hashes::Hash64;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("plan");
    let dir = tmp.path().join("provider");
    let provider = ProviderSpecV1::Dir(dir.clone());
    let peer = provider.id();
    let id = Hash64::from_bytes([1; 64]);
    let claim = id.to_string();
    let roots = ClaimRoots {
        network_domain: id,
        trace_root: id,
        output_root: id,
        execution_root: id,
        trace_chunk_count: 1,
        retention_deadline: 101,
    };
    let chunks = vec![vec![1u8; 8]];
    let old = EvidenceManifestV1::build(id, &TransactionOutpoint::new(id, 1), &[0; 32], id, id, id, 1, 100, &chunks);
    let next = EvidenceManifestV1 { retention_until_daa: 101, ..old.clone() };
    let peak = json!({"connections":1,"ranges":1,"in_flight":8192,"ram":8192,"io_bytes":8192});
    let rate = |axis: serde_json::Value| json!({"axis":axis,"cap_bps":1_000_000,"evidence":"fixture"});
    let limit = |resource: serde_json::Value| json!({"resource":resource,"peak":{"connections":2,"ranges":2,"in_flight":16384,"ram":16384,"io_bytes":16384},"wire_bytes":32768});
    let transfer = |from: &str, to: &str| {
        json!({"job":claim,"from":from,"to":to,"links":[],"release_ms":0,"deadline_ms":u64::MAX-1,"tail_ms":10,
        "canonical_bytes":8192,"framing_and_openings":0,"attempts":2,"peak":peak})
    };
    let plan = json!({
        "scope":"same selected branch",
        "transfers":[transfer(&peer,"host"),transfer("host",&peer)],
        "rates":[rate(json!({"out":peer})),rate(json!({"in":"host"})),rate(json!({"in":peer})),rate(json!({"out":"host"}))],
        "limits":[limit(json!({"host":peer})),limit(json!({"host":"host"})),limit(json!({"job":claim})),limit(json!({"peer":[peer,"host"]})),limit(json!({"peer":["host",peer]}))],
    });
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let endpoints = DeliveryRun::prepare(&path, false).unwrap().1.unwrap().evidence(&[provider], id, &roots);
    let local = store::FsProvider::new(&dir);
    let old_path = store::manifest_path(&dir, &claim);
    fs::create_dir_all(old_path.parent().unwrap()).unwrap();
    fs::write(&old_path, borsh::to_vec(&old).unwrap()).unwrap();
    assert!(!endpoints[0].try_reuse_manifest(&claim, &next));
    assert_eq!(local.manifest_for(&claim), Some(old.clone()));
    store::publish(&dir, &claim, &old, &chunks).unwrap();
    assert!(endpoints[0].try_reuse_manifest(&claim, &next));
    assert_eq!(local.manifest_for(&claim), Some(next.clone()));
    for m in [&old, &next] {
        assert_eq!(fs::read(store::chunk_path(&dir, manifest_id_v1(m), 0)).unwrap(), chunks[0]);
    }
}

#[test]
fn observations_follow_retries_handoff_and_unknown_debits_across_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("original");
    inventory(&path, "selected");
    assert!(DeliveryRun::read_usage(&path).is_err());
    assert!(!tmp.path().join("original.delivery-usage").exists());
    let reserve = |peer, at| {
        DeliveryRun::prepare(&path, false).unwrap().1.unwrap().reserve_at("work", [1; 32], peer, false, 1, || Ok(at)).unwrap()
    };
    let sample = |sent, received| {
        let mut m = Measurement::default();
        m.http();
        m.sent = sent;
        m.received = received;
        m
    };
    let active = reserve("a", 100);
    assert!(DeliveryRun::read_usage(&path).is_err());
    active.finish(sample(3, 4), false, 101).unwrap();
    reserve("a", 105).finish(sample(4, 8), true, 121).unwrap();
    // Debit survives interruption and counts against b's remaining attempt.
    drop(reserve("b", 200));
    assert_eq!(DeliveryRun::read_usage(&path).unwrap()["unknown_attempts"], 1);
    assert!(reserve("b", 220).finish(sample(1, 10), true, 290).is_err());
    let report = DeliveryRun::read_usage(&path).unwrap();
    let axis = |key: serde_json::Value| report["axes"].as_array().unwrap().iter().find(|v| v["axis"] == key).unwrap()["bytes"].clone();
    assert_eq!(axis(json!({"out":"a"})), "12");
    assert_eq!(axis(json!({"out":"b"})), "10");
    assert_eq!(axis(json!({"in":"host"})), "22");
    assert_eq!(axis(json!({"out":"host"})), "8");
    assert_eq!(axis(json!({"link":"shared"})), "30");
    let a = &report["rows"][0];
    assert_eq!(a["charged_attempts"], 2);
    assert_eq!(a["reserved_bytes"], "100");
    assert_eq!(a["observed"][0]["failed"], 1);
    assert_eq!(a["observed"][0]["repeat_forward_bytes"], "8");
    let b = &report["rows"][1];
    assert_eq!(b["unknown"], 1);
    assert_eq!(b["remaining_attempts"], 0);
    assert_eq!(b["observed"][0]["failed"], 1);
    assert_eq!(b["observed"][0]["forward_bytes"], "10");
}

#[test]
fn changed_or_truncated_observations_never_replace_a_transfer_or_refill_credit() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("original");
    inventory(&path, "selected");
    let run = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    let reserve = |peer, at| run.reserve_at("work", [1; 32], peer, false, 1, || Ok(at));
    reserve("a", 100).unwrap().finish(Measurement::default(), true, 105).unwrap();
    reserve("b", 205).unwrap().finish(Measurement::default(), true, 210).unwrap();
    let a = run.directory().join("0");
    let b = run.directory().join("1");
    let good = fs::read(&b).unwrap();
    fs::copy(&a, &b).unwrap();
    assert!(run.usage().is_err());
    assert!(reserve("b", 211).is_err());
    fs::write(&b, &good[..good.len() - 1]).unwrap();
    assert!(run.usage().is_err());
    assert!(reserve("b", 212).is_err());
    fs::write(&b, &good).unwrap();
    assert_eq!(run.usage().unwrap()["rows"][1]["remaining_attempts"], 1);
    reserve("b", 215).unwrap().finish(Measurement::default(), true, 220).unwrap();
    assert!(reserve("b", 221).is_err());
}

#[test]
fn curl_counters_distinguish_header_body_and_unobserved_transfers() {
    let mut sample = Measurement::default();
    sample.begin_curl();
    sample.writer(&mut Vec::new(), false).write_all(b"prefix").unwrap();
    sample.end_curl(b"PALW1 0 12 18446744073709551615 2\n");
    assert_eq!((sample.sent, sample.received), (12, 6));
    assert!(sample.incomplete);
    sample.end_curl(b"noise\nPALW1 21 10 42 53\n");
    assert_eq!((sample.sent, sample.received), (21, 95));
    assert!(sample.incomplete);
    let mut get = Measurement::default();
    get.begin_curl();
    get.end_curl(b"PALW1 13 0 4 7\n");
    assert_eq!((get.sent, get.received), (13, 11));
    assert!(!get.incomplete);
}

#[test]
fn http_evidence_keeps_request_and_response_frames_separate_from_body_budget() {
    use crate::evidence::{ClaimRoots, fs::chunk_path};
    use crate::transport::{ProviderSpecV1, server};
    use kaspa_hashes::Hash64;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("peer");
    let id = Hash64::from_bytes([3; 64]);
    let chunk = chunk_path(&root, id, 0);
    fs::create_dir_all(chunk.parent().unwrap()).unwrap();
    fs::write(&chunk, b"body").unwrap();
    let http = server::start("127.0.0.1:0", root, Default::default()).unwrap();
    let peer = http.url();
    let path = tmp.path().join("plan");
    let peak = json!({"connections":1,"ranges":1,"in_flight":4096,"ram":32768,"io_bytes":4096});
    let rate = |axis: serde_json::Value| json!({"axis":axis,"cap_bps":1_000_000,"evidence":"fixture"});
    let limit = |resource: serde_json::Value| json!({"resource":resource,"peak":peak,"wire_bytes":4096});
    let plan = json!({
       "scope":"http1_stream",
       "transfers":[{"job":id.to_string(),"from":peer,"to":"host","links":[],"release_ms":0,"deadline_ms":u64::MAX-1,"tail_ms":10,
            "canonical_bytes":4,"framing_and_openings":4092,"attempts":1,"peak":peak}],
       "rates":[rate(json!({"out":peer})),rate(json!({"in":"host"}))],
       "limits":[limit(json!({"host":peer})),limit(json!({"host":"host"})),limit(json!({"job":id.to_string()})),limit(json!({"peer":[peer,"host"]}))],
    });
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let run = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    let roots = ClaimRoots {
        network_domain: id,
        trace_root: id,
        output_root: id,
        execution_root: id,
        trace_chunk_count: 1,
        retention_deadline: 100,
    };
    assert_eq!(run.evidence(&[ProviderSpecV1::Http(peer)], id, &roots)[0].fetch_chunk(id, 0).unwrap(), b"body");
    http.stop();
    let doc = DeliveryRun::read_usage(&path).unwrap();
    let sample = &doc["rows"][0]["observed"][0];
    assert_eq!(sample["layer"], "http1_stream");
    assert!(sample["forward_bytes"].as_str().unwrap().parse::<u64>().unwrap() > 4);
    assert!(sample["reverse_bytes"].as_str().unwrap().parse::<u64>().unwrap() > 0);
    assert_eq!(sample["above_plan"], 0);
}
