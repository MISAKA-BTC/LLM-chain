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
