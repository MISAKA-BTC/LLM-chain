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

#[test]
fn delivery_inspection_and_explicit_resume_never_initialize_missing_or_regressed_usage() {
    use kaspa_hashes::Hash64;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("plan");
    inventory(&path, "booking");
    let h = Hash64::from_u64_word;
    let target = DeliveryTarget::Artifact(h(1), h(2), h(3), None);
    let text = fs::read_to_string(&path).unwrap().replace("\"work\"", &format!("\"{}\"", h(3)));
    fs::write(&path, text).unwrap();
    let inspect = || DeliveryRun::inspect(&path, target);
    assert!(inspect().is_err());
    assert!(DeliveryRun::resume(&path, &"0".repeat(64)).is_err());
    assert!(!tmp.path().join("plan.delivery-usage").exists());
    let first = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    let spent = first.directory().join("spent");
    let empty = fs::read(&spent).unwrap();
    let zero = inspect().unwrap();
    assert_eq!(zero.charged_attempts, "0");
    let charge = |run: &DeliveryRun| run.reserve_at(&h(3).to_string(), target.binding(), "a", false, 1, || Ok(110));
    drop(charge(&first).unwrap());
    let used = inspect().unwrap();
    assert_eq!(used.charged_attempts, "1");
    assert_eq!(used.charged_wire_allowance_bytes, "50");
    assert!(!used.validated_fetch_observed);
    assert!(DeliveryRun::resume(&path, &zero.usage_digest).is_err());
    assert!(DeliveryRun::inspect(&path, DeliveryTarget::Artifact(h(1), h(2), h(3), Some(h(4)))).is_err());
    let resumed = DeliveryRun::resume(&path, &used.usage_digest).unwrap().1;
    fs::write(&spent, &empty).unwrap();
    assert!(charge(&resumed).is_err());
    assert!(charge(&first).is_err());
    assert_eq!(fs::read(&spent).unwrap(), empty);
}

#[cfg(unix)]
#[test]
fn local_verified_fetch_is_distinct_from_attempts_and_survives_provider_loss() {
    use crate::{
        evidence::{ClaimRoots, EvidenceManifestV1, fs as store},
        transport::ProviderSpecV1,
    };
    use kaspa_consensus_core::tx::TransactionOutpoint;
    use kaspa_hashes::Hash64;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("plan");
    let dir = tmp.path().join("source");
    let providers = [ProviderSpecV1::Dir(dir.clone())];
    let peer = providers[0].id();
    let id = Hash64::from_u64_word(2);
    let roots = ClaimRoots {
        network_domain: id,
        trace_root: id,
        output_root: id,
        execution_root: id,
        trace_chunk_count: 1,
        retention_deadline: 100,
    };
    let target = DeliveryTarget::Evidence(id, roots);
    let peak = json!({"connections":1,"ranges":1,"in_flight":8192,"ram":8192,"io_bytes":8192});
    let rates =
        [json!({"out":peer}), json!({"in":"local"})].map(|axis| json!({"axis":axis,"cap_bps":1000000,"evidence":"fixture"}));
    let limits = [json!({"host":peer}), json!({"host":"local"}), json!({"job":id}), json!({"peer":[peer,"local"]})]
        .map(|resource| json!({"resource":resource,"peak":peak,"wire_bytes":40960}));
    let plan = json!({"scope":"fixture","limits":limits,"rates":rates,"transfers":[
        {"job":id,"from":peer,"to":"local","links":[],"release_ms":0,"deadline_ms":u64::MAX-1,"tail_ms":10,
        "canonical_bytes":8192,"framing_and_openings":0,"attempts":5,"peak":peak}]});
    fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
    let run = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    let fetch = || run.fetch_evidence(&providers, id, &roots);
    assert!(fetch().is_err());
    let prior = DeliveryRun::inspect(&path, target).unwrap();
    assert_eq!(prior.charged_attempts, "1");
    assert!(!prior.validated_fetch_observed);
    let chunks = vec![vec![7; 8]];
    let manifest = EvidenceManifestV1::build(id, &TransactionOutpoint::new(id, 1), &[0; 32], id, id, id, 1, 100, &chunks);
    store::publish(&dir, &id.to_string(), &manifest, &chunks).unwrap();
    let (bytes, _, used) = fetch().unwrap();
    assert_eq!(bytes, chunks[0]);
    let used = used.unwrap();
    assert!(used.validated_fetch_observed);
    assert!(used.first_verified_publish_manifest.is_none());
    assert_eq!(used.charged_attempts, "3");
    fs::remove_file(store::manifest_path(&dir, &id.to_string())).unwrap();
    assert!(fetch().is_err());
    let later = DeliveryRun::inspect(&path, target).unwrap();
    assert!(later.validated_fetch_observed);
    assert_eq!(later.charged_attempts, "4");
    assert!(!serde_json::to_string(&later).unwrap().contains(&peer));
    let marker = run.directory().join(format!("verified-fetch-v1-{}", later.binding_digest));
    fs::write(marker, b"partial").unwrap();
    assert!(DeliveryRun::inspect(&path, target).is_err());
    let spent = run.directory().join("spent");
    let before = fs::read(&spent).unwrap();
    let reopened = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
    assert!(reopened.fetch_evidence(&providers, id, &roots).is_err());
    assert_eq!(before, fs::read(&spent).unwrap());
}

#[cfg(unix)]
#[test]
fn publish_receipt_requires_complete_readback_and_does_not_imply_a_fetch_or_current_availability() {
    use crate::evidence::{ClaimRoots, EvidenceManifestV1, fs as store, manifest_id_v1};
    use crate::transport::ProviderSpecV1;
    use kaspa_consensus_core::tx::TransactionOutpoint;
    use kaspa_hashes::Hash64;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("provider");
    let source = tmp.path().join("source");
    let providers = [ProviderSpecV1::Dir(dir.clone())];
    let peer = providers[0].id();
    let id = Hash64::from_u64_word(2);
    let claim = id.to_string();
    let roots = ClaimRoots {
        network_domain: id,
        trace_root: id,
        output_root: id,
        execution_root: id,
        trace_chunk_count: 1,
        retention_deadline: 100,
    };
    let target = DeliveryTarget::Evidence(id, roots);
    let chunks = vec![vec![7; 8]];
    let manifest = EvidenceManifestV1::build(id, &TransactionOutpoint::new(id, 1), &[0; 32], id, id, id, 1, 100, &chunks);
    store::publish(&source, &claim, &manifest, &chunks).unwrap();
    let local = store::FsProvider::new(&source);
    let peak = json!({"connections":1,"ranges":1,"in_flight":8192,"ram":8192,"io_bytes":8192});
    let rates = [json!({"out":peer}), json!({"in":"local"}), json!({"out":"local"}), json!({"in":peer})]
        .map(|axis| json!({"axis":axis,"cap_bps":1000000,"evidence":"fixture"}));
    let limits = [json!({"host":peer}), json!({"host":"local"}), json!({"job":id}), json!({"peer":[peer,"local"]}),json!({"peer":["local",peer]})]
        .map(|resource| json!({"resource":resource,"peak":{"connections":2,"ranges":2,"in_flight":16384,"ram":16384,"io_bytes":16384},"wire_bytes":65536}));
    let transfer = |from: &str, to: &str, attempts: u32| {
        json!({"job":id,"from":from,"to":to,"links":[],"release_ms":0,
        "deadline_ms":u64::MAX-1,"tail_ms":10,"canonical_bytes":8192,"framing_and_openings":0,"attempts":attempts,"peak":peak})
    };
    for read_attempts in [1, 4] {
        let path = tmp.path().join(format!("plan-{read_attempts}"));
        let plan = json!({"scope":"publisher","limits":limits,"rates":rates,"transfers":[
            transfer(&peer,"local",read_attempts),transfer("local",&peer,4)]});
        fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        let run = DeliveryRun::prepare(&path, false).unwrap().1.unwrap();
        let (report, usage) = run.publish_evidence(&providers, id, &manifest, &local).unwrap();
        assert_eq!(report.verified_copies(), if read_attempts == 4 { 1 } else { 0 });
        let saved = usage.unwrap();
        assert!(!saved.validated_fetch_observed);
        assert_eq!(saved.first_verified_publish_manifest, (read_attempts == 4).then(|| manifest_id_v1(&manifest)));
        drop(run);
        fs::remove_file(store::manifest_path(&dir, &claim)).unwrap();
        let after = DeliveryRun::inspect(&path, target).unwrap();
        assert_eq!(after.first_verified_publish_manifest, saved.first_verified_publish_manifest);
        assert_eq!(after.usage_digest, saved.usage_digest);
    }
}
