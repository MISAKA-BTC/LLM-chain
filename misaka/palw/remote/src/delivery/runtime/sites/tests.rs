use super::*;
use serde_json::{Value, json};
mod placement;

fn inventory(site: &str) -> Value {
    let peak = json!({"connections":1,"ranges":1,"in_flight":40,"ram":60,"io_bytes":80});
    let limit = json!({"connections":2,"ranges":2,"in_flight":80,"ram":120,"io_bytes":160});
    let transfer = |material: &str, to: &str| {
        json!({"job":material,"from":"p","to":to,
        "links":["line"],"release_ms":100,"deadline_ms":200,"tail_ms":10,
        "canonical_bytes":40,"framing_and_openings":10,"attempts":2,"peak":peak})
    };
    let rates = json!([{"out":"p"},{"in":"p"},{"in":"a"},{"out":"a"},{"in":"b"},{"out":"b"},{"link":"line"}])
        .as_array()
        .unwrap()
        .iter()
        .map(|axis| json!({"axis":axis,"cap_bps":1_000_000,"evidence":"fixture"}))
        .collect::<Vec<_>>();
    let limits = json!([{"host":"p"},{"host":"a"},{"host":"b"},{"peer":["p","a"]},{"peer":["p","b"]},{"job":"offer"}])
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| json!({"resource":resource,"wire_bytes":200,"peak":limit}))
        .collect::<Vec<_>>();
    let cold = |material: &str, receiver: &str, role: &str, kind: &str, byte: u8| {
        json!({
            "job":"offer","material":material,"receiver":receiver,"role":role,"kind":kind,"bytes":40,
            "binding":faster_hex::hex_string(&[byte;32])
        })
    };
    let path = |i: usize| {
        json!({"cold":i,"offset":0,"upload":false,"decode":10,"assembly":7,"resume_index":3,
        "read":40,"write":30,"temporary":10,"verify":[1,191],"replay":[2,193],"assemble":[1,194],
        "accept_parts":[1,195],"adjudicate":[2,197],"include":[3,200]})
    };
    json!({"site":site,"shared":{
        "plan":{"scope":"site-delivery-v1/fixture","transfers":[transfer("m1","a"),transfer("m2","b")],"rates":rates,"limits":limits},
        "cold":[cold("m1","a","review/0","trace",1),cold("m2","b","review/1","artifact",2)],
        "paths":[path(0),path(1)]}})
}
fn save_site(path: &Path, document: &Value) -> String {
    fs::write(path, serde_json::to_vec(document).unwrap()).unwrap();
    DeliveryRun::inspect_site(path).unwrap()["inventory_blake2b_256"].as_str().unwrap().to_owned()
}
fn init(path: &Path, document: &Value) -> String {
    let key = save_site(path, document);
    let site = document["site"].as_str().unwrap();
    assert!(DeliveryRun::prepare(path, false).is_err());
    assert!(DeliveryRun::initialize_site_at(path, site, &key, || Ok(100)).is_err());
    DeliveryRun::initialize_site_at(path, site, &key, || Ok(99)).unwrap();
    assert!(DeliveryRun::initialize_site_at(path, site, &key, || Ok(99)).is_err());
    key
}

#[test]
fn site_debits_match_original_and_exclude_foreign_slots_after_restart() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("first");
    let b = temp.path().join("second");
    let key = init(&a, &inventory("a"));
    assert_eq!(key, init(&b, &inventory("b")));
    let first = DeliveryRun::open_site(&a).unwrap();
    assert!(first.reserve_at("m2", [2; 32], "p", false, 1, || Ok(120)).is_err());
    assert!(first.reserve_at("m1", [2; 32], "p", false, 1, || Ok(120)).is_err());
    assert!(first.reserve_at("m1", [1; 32], "p", true, 1, || Ok(120)).is_err());
    let attempt = |run: &DeliveryRun| run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(120));
    drop(attempt(&first).unwrap());
    let run = DeliveryRun::open_site(&a).unwrap();
    let mut m = Measurement::default();
    m.received = 12;
    attempt(&run).unwrap().finish(m, true, 121).unwrap();
    assert!(attempt(&first).is_err());
    let repeated = DeliveryRun::collect_sites(&[a.clone(), b.clone()], None).unwrap();
    assert_eq!(repeated["unknown_attempts"], 1);
    assert_eq!(repeated["unexercised_rows"], 1);
    assert_eq!(repeated["rows"][0]["observed"][0]["repeat_forward_bytes"], "12");
    assert_eq!(repeated["incomplete"], true);
    assert!(DeliveryRun::collect_sites(&[a.clone(), a.clone()], None).is_err());
    assert!(DeliveryRun::collect_sites(&[a.clone()], None).is_err());
    fs::write(first.directory().join("spent"), b"torn").unwrap();
    assert!(DeliveryRun::collect_sites(&[a, b], None).is_err());
}

#[test]
fn reverse_traffic_does_not_borrow_unused_forward_credit() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("host");
    init(&path, &inventory("a"));
    let run = DeliveryRun::open_site(&path).unwrap();
    let grant = run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(120)).unwrap();
    let mut m = Measurement::default();
    m.http();
    m.sent = 11;
    m.received = 1;
    assert!(grant.finish(m, true, 121).is_err());
    let report = run.usage().unwrap();
    assert_eq!(report["rows"][0]["observed"][0]["above_plan"], 1);
    assert!(DeliveryRun::open_site(&path).unwrap().reserve_at("m1", [1; 32], "p", false, 1, || Ok(122)).is_err());
}

#[test]
fn reopened_transfer_cannot_reuse_time_before_the_latest_completion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("site");
    init(&path, &inventory("a"));
    let spend = |at| DeliveryRun::open_site(&path).unwrap().reserve_at("m1", [1; 32], "p", false, 1, || Ok(at));
    spend(101).unwrap().finish(Measurement::default(), true, 160).unwrap();
    assert!(spend(125).is_err());
    assert_eq!(DeliveryRun::read_usage(&path).unwrap()["rows"][0]["remaining_attempts"], 1);
    assert!(spend(190).is_err());
    drop(spend(160).unwrap());
    assert_eq!(DeliveryRun::read_usage(&path).unwrap()["unknown_attempts"], 1);
}

#[test]
fn all_site_paths_preserve_physical_and_sequential_budgets() {
    let assess = |v: &Value| Site::validate(serde_json::from_value(v.clone()).unwrap());
    let good = inventory("a");
    let report = assess(&good).unwrap().0;
    assert!(!report.insufficient && !report.missing_limits);
    for field in ["decode", "assembly", "resume_index", "temporary", "offset"] {
        let mut v = good.clone();
        v["shared"]["paths"][1][field] = json!(11);
        assert!(assess(&v).is_err());
    }
    let mut v = good.clone();
    v["shared"]["paths"][0]["accept_parts"] = json!([1, 194]);
    assert!(assess(&v).is_err());
    let mut v = good.clone();
    v["shared"]["cold"][0]["bytes"] = json!(41);
    assert!(assess(&v).is_err());
    let mut v = good.clone();
    v["shared"]["plan"]["limits"][5]["wire_bytes"] = json!(199);
    assert!(assess(&v).unwrap().0.insufficient);
    let mut v = good.clone();
    v["shared"]["plan"]["limits"][0]["peak"]["in_flight"] = json!(79);
    assert!(assess(&v).unwrap().0.insufficient);
    let mut v = good;
    v["shared"]["plan"]["rates"][1]["cap_bps"] = json!(0);
    assert!(assess(&v).unwrap().0.insufficient);
}

#[test]
fn job_snapshot_keeps_disjoint_owner_debits_failed_retries_and_idle_allowance() {
    let temp = tempfile::tempdir().unwrap();
    let paths = [temp.path().join("a"), temp.path().join("b")];
    for (path, name) in paths.iter().zip(["a", "b"]) {
        init(path, &inventory(name));
    }
    let read = || DeliveryRun::job_usage(&paths, "offer");
    assert!(DeliveryRun::job_usage(&paths[..1], "offer").is_err());
    assert!(DeliveryRun::job_usage(&paths, "unrelated").is_err());
    assert!(DeliveryRun::job_usage(&[paths[0].clone(), paths[0].clone()], "offer").is_err());
    let initial = read().unwrap();
    assert_eq!(initial["attempts_unused"], 4);
    assert_eq!(initial["wire_allowance_bytes"], "200");
    let one = || DeliveryRun::open_site(&paths[0]).unwrap().reserve_at("m1", [1; 32], "p", false, 8, || Ok(125)).unwrap();
    let in_flight = one();
    assert!(read().is_err());
    drop(in_flight);
    let interrupted = read().unwrap();
    assert_eq!(interrupted["attempts_charged"], 1);
    assert_eq!(interrupted["unknown_attempts"], 1);
    assert_eq!(interrupted["charged_wire_allowance_bytes"], "50");
    let mut refusal = Measurement::default();
    refusal.http();
    refusal.received = 29;
    refusal.sent = 7;
    refusal.rejected = true;
    one().finish(refusal, true, 140).unwrap();
    let original = fs::read(DeliveryRun::open_site(&paths[0]).unwrap().directory().join("spent")).unwrap();
    let snapshot = read().unwrap();
    let entry = &snapshot["rows"][0];
    assert_eq!(entry["repeated_attempts"], 1);
    assert_eq!(entry["successful_calls"], 0);
    assert_eq!(entry["failed_attempts"], 1);
    assert_eq!(entry["unknown"], 1);
    assert_eq!(entry["remaining_attempts"], 0);
    assert_eq!(entry["reservation"]["end_ms"], 190);
    assert_eq!(snapshot["rows"][1]["remaining_attempts"], 2);
    assert_eq!(snapshot["rows_without_successful_calls"], 2);
    assert_eq!(snapshot["attempts_unused"], 2);
    assert_eq!(snapshot["charged_wire_allowance_bytes"], "100");
    assert_eq!(snapshot["retry_authorized"], false);
    assert!(
        snapshot["axes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|axis| axis["axis"] == json!({"link":"line"}) && axis["bytes"] == "36" && axis["repeat_bytes"] == "36")
    );
    assert_eq!(original, fs::read(DeliveryRun::open_site(&paths[0]).unwrap().directory().join("spent")).unwrap());
}

#[test]
fn shared_link_counts_each_receiver_and_reverse_once_with_period_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let mut paths = vec![];
    let mut key = String::new();
    for (index, owner) in ["a", "b"].into_iter().enumerate() {
        let path = temp.path().join(owner);
        key = init(&path, &inventory(owner));
        let run = DeliveryRun::open_site(&path).unwrap();
        let request = run.reserve_at(&format!("m{}", index + 1), [index as u8 + 1; 32], "p", false, 1, || Ok(110)).unwrap();
        let mut m = Measurement::default();
        m.http();
        m.received = 30;
        m.sent = 5;
        request.finish(m, true, 111).unwrap();
        paths.push(path);
    }
    let without = DeliveryRun::collect_sites(&paths, None).unwrap();
    assert_eq!(without["incomplete"], true);
    let axes = without["axes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!({
                "axis":row["axis"],"layer":"http1_stream","start_ms":100,"end_ms":200,
                "lost_units":1,"attempted_units":100,"stopped_ms":10,"evidence":"fixture"
            })
        })
        .collect::<Vec<_>>();
    let periods = temp.path().join("periods");
    let write = |entries: &[Value]| {
        fs::write(&periods, serde_json::to_vec(&json!({"inventory_blake2b_256":key,"axes":entries})).unwrap()).unwrap()
    };
    write(&axes);
    paths.reverse();
    let report = DeliveryRun::collect_sites(&paths, Some(&periods)).unwrap();
    assert_eq!(report["incomplete"], false);
    let total = |axis: Value| report["axes"].as_array().unwrap().iter().find(|row| row["axis"] == axis).unwrap();
    assert_eq!(total(json!({"link":"line"}))["bytes"], "70");
    assert_eq!(total(json!({"out":"p"}))["bytes"], "60");
    assert_eq!(total(json!({"in":"p"}))["observed_interval_bps"], "800");
    let mut changed = axes.clone();
    changed[0]["start_ms"] = json!(101);
    write(&changed);
    assert!(DeliveryRun::collect_sites(&paths, Some(&periods)).is_err());
}

#[test]
fn external_cold_booking_checked_again_before_each_use() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("site");
    let mut v = inventory("a");
    let mut plan = v["shared"]["plan"].clone();
    plan["scope"] = json!("external-review-v1/network/profile");
    for i in 0usize..2 {
        plan["transfers"][i]["job"] = json!("offer");
        plan["transfers"][i]["release_ms"] = json!(i * 100 + 800);
        plan["transfers"][i]["deadline_ms"] = json!(i * 100 + 900);
        v["shared"]["cold"][i]["review_offset"] = json!(0);
    }
    let bytes = serde_json::to_vec(&json!({"plan":plan,"turns":[[0,0],[1,0]],"cold_bytes":40})).unwrap();
    v["shared"]["external"] = json!({"offer":"offer","booking_blake2b_256":faster_hex::hex_string(&digest(&bytes))});
    let reviewed = temp.path().join("site.reviewed");
    fs::write(&reviewed, &bytes).unwrap();
    let key = init(&path, &v);
    assert_eq!(DeliveryRun::check_external_site(&path, "offer", &bytes).unwrap(), key);
    assert!(DeliveryRun::check_external_site(&path, "other", &bytes).is_err());
    let run = DeliveryRun::open_site(&path).unwrap();
    fs::write(&reviewed, b"unrelated").unwrap();
    let attempt = || run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(130));
    assert!(attempt().is_err());
    fs::write(&reviewed, &bytes).unwrap();
    drop(attempt().unwrap());
    let mut v = v;
    v["shared"]["plan"]["transfers"][1]["attempts"] = json!(3);
    fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(DeliveryRun::check_external_site(&path, "offer", &bytes).is_err());
}

#[test]
fn provider_charges_real_directory_publication_and_original_replay_by_path() {
    use crate::{public_material::artifact_leaf_path, transport::ProviderSpecV1};
    use kaspa_hashes::Hash64;
    fn rewrite(v: &mut Value, key: &str, new: &str) {
        match v {
            Value::Array(values) => values.iter_mut().for_each(|v| rewrite(v, key, new)),
            Value::Object(map) => map.values_mut().for_each(|v| rewrite(v, key, new)),
            Value::String(value) if value.as_str() == key => *value = new.to_owned(),
            _ => {}
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let id = Hash64::from_bytes([2; 64]);
    let source = tmp.path().join("origin");
    let dest = tmp.path().join("other");
    let peer = ProviderSpecV1::Dir(source.clone());
    let receiver = ProviderSpecV1::Dir(dest.clone());
    let input = format!("public-replay-v1/{id}/prompt");
    fs::create_dir_all(source.join(&input).parent().unwrap()).unwrap();
    fs::write(source.join(&input), b"observed").unwrap();
    let mut v = inventory("a");
    rewrite(&mut v, "p", &peer.id());
    rewrite(&mut v, "b", &receiver.id());
    rewrite(&mut v, "m1", &input);
    rewrite(&mut v, "m2", &id.to_string());
    v["shared"]["cold"][0]["kind"] = json!("original");
    v["shared"]["cold"][0]["binding"] = json!(faster_hex::hex_string(&digest(input.as_bytes())));
    let binding = digest(&borsh::to_vec(&(1u8, id, id, id, None::<Hash64>)).unwrap());
    v["shared"]["cold"][1]["binding"] = json!(faster_hex::hex_string(&binding));
    v["shared"]["paths"][1]["upload"] = json!(true);
    for i in 0usize..2 {
        v["shared"]["plan"]["transfers"][i]["deadline_ms"] = json!(u64::MAX);
        for key in ["verify", "replay", "assemble", "accept_parts", "adjudicate", "include"] {
            v["shared"]["paths"][i][key][1] = json!(u64::MAX);
        }
    }
    let a = tmp.path().join("first");
    let p = tmp.path().join("second");
    let key = init(&a, &v);
    v["site"] = json!(peer.id());
    assert_eq!(key, init(&p, &v));
    let reader = DeliveryRun::open_site(&a).unwrap().site_material(&peer, id).unwrap();
    assert!(reader.get(&format!("public-replay-v1/{id}/tokenizer"), 40).is_err());
    assert_eq!(reader.get(&input, 40).unwrap().unwrap(), b"observed");
    let writer = DeliveryRun::open_site(&p).unwrap().artifact(&[receiver], id, id, id, None);
    assert!(writer[0].put(&artifact_leaf_path(&Hash64::default(), 0), b"no").is_err());
    let leaf = artifact_leaf_path(&id, 0);
    writer[0].put(&leaf, b"saved").unwrap();
    assert_eq!(fs::read(dest.join(leaf)).unwrap(), b"saved");
    for (path, expected) in [(&a, "8"), (&p, "5")] {
        let report = DeliveryRun::read_usage(path).unwrap();
        assert_eq!(report["rows"][0]["charged_attempts"], 1);
        assert_eq!(report["rows"][0]["observed"][0]["forward_bytes"], expected);
    }
    // A provider returning a clean "missing" is still a consumed,
    // unsuccessful call, not an additional confirmed delivery.
    fs::rename(source.join(&input), tmp.path().join("offline")).unwrap();
    assert!(reader.get(&input, 40).unwrap().is_none());
    let during = DeliveryRun::job_usage(&[a.clone(), p.clone()], "offer").unwrap();
    assert_eq!(during["windows_closed"], false);
    assert_eq!(during["failed_attempts"], 1);
    assert_eq!(during["rows"][0]["successful_calls"], 1);
    assert_eq!(during["rows"][0]["remaining_attempts"], 0);
    assert_eq!(during["rows"][1]["duty"]["upload"], true);
    assert!(DeliveryRun::collect_sites(&[a, p], None).is_err());
}

#[cfg(unix)]
#[test]
fn independent_container_sources_reopen_only_the_exact_model_and_original_peers() {
    use kaspa_hashes::Hash64;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("site");
    let h = Hash64::from_u64_word;
    let binding = |model| digest(&borsh::to_vec(&(1u8, h(1), h(2), model, None::<Hash64>)).unwrap());
    let mut plan = inventory("p");
    for i in 0usize..2 {
        let root = h(3 + i as u64);
        plan["shared"]["plan"]["transfers"][i]["job"] = json!(root.to_string());
        plan["shared"]["plan"]["transfers"][i]["deadline_ms"] = json!(u64::MAX);
        plan["shared"]["cold"][i]["material"] = json!(root.to_string());
        plan["shared"]["cold"][i]["kind"] = json!("container");
        plan["shared"]["cold"][i]["binding"] = json!(faster_hex::hex_string(&binding(root)));
        plan["shared"]["paths"][i]["upload"] = json!(true);
        for key in ["verify", "replay", "assemble", "accept_parts", "adjudicate", "include"] {
            plan["shared"]["paths"][i][key][1] = json!(u64::MAX);
        }
    }
    init(&path, &plan);
    let reopen = || DeliveryRun::open_site(&path).unwrap();
    let mut split = plan.clone();
    split["shared"]["cold"].as_array_mut().unwrap().truncate(1);
    split["shared"]["cold"][0]["bytes"] = json!(80);
    split["shared"]["paths"][1]["cold"] = json!(0);
    split["shared"]["paths"][1]["offset"] = json!(40);
    let row = split["shared"]["plan"]["transfers"][0].clone();
    split["shared"]["plan"]["transfers"][1] = row;
    let split_path = tmp.path().join("split");
    init(&split_path, &split);
    let segmented = DeliveryRun::open_site(&split_path).unwrap();
    let first = reopen();
    let asset = [h(1), h(2), h(3)];
    let deny = |_: &mut Measurement| -> Result<(), Box<dyn std::error::Error>> { panic!("invalid source reached I/O") };
    assert!(segmented.container_for(asset, "a", true, (39, 2), deny).is_err());
    assert!(segmented.container_for(asset, "a", true, (u64::MAX, 2), deny).is_err());
    segmented
        .container_for(asset, "a", true, (40, 40), |m| {
            m.sent = 40;
            Ok(())
        })
        .unwrap();
    let slots = segmented.model_sources(h(1), h(2), h(3)).unwrap();
    assert_eq!(slots["rows"][0]["charged_attempts"], 0);
    assert_eq!(slots["rows"][1]["charged_attempts"], 1);
    assert_eq!(slots["rows"][1]["context"]["offset"], 40);
    assert!(first.container_for(asset, "b", true, (0, 1), deny).is_err());
    assert!(first.container_for([h(1), h(12), h(3)], "a", true, (0, 1), deny).is_err());
    // Interrupted before telemetry. Hold another model open while
    // rereading this one; a global measurement scan would see a busy slot.
    drop(first.reserve_at(&h(3).to_string(), binding(h(3)), "a", true, 40, now).unwrap());
    let other = first.reserve_at(&h(4).to_string(), binding(h(4)), "b", true, 40, now).unwrap();
    let before = reopen().model_sources(h(1), h(2), h(3)).unwrap();
    assert_eq!(before["unknown_attempts"], 1);
    assert_eq!(before["rows"][0]["remaining_attempts"], 1);
    assert_eq!(before["rows"][0]["to"], "a");
    assert_eq!(before["rows"].as_array().unwrap().len(), 1);
    assert!(reopen().model_sources(h(1), h(2), h(4)).is_err());
    drop(other);
    reopen()
        .container_for(asset, "a", true, (0, 40), |m| {
            m.sent = 32;
            Ok(())
        })
        .unwrap();
    let after = reopen().model_sources(h(1), h(2), h(3)).unwrap();
    assert_eq!(after["rows"][0]["repeated_attempts"], 1);
    assert_eq!(after["rows"][0]["observed"][0]["repeat_forward_bytes"], "32");
    assert_eq!(after["rows"][0]["remaining_attempts"], 0);
    assert_eq!(after["unknown_attempts"], 1);
    assert_eq!(after["retryAuthorized"], false);
    assert!(reopen().container_for(asset, "a", true, (0, 1), deny).is_err());
    assert_eq!(reopen().model_sources(h(1), h(2), h(4)).unwrap()["rows"][0]["to"], "b");
}

#[cfg(unix)]
#[test]
fn archive_reconnect_keeps_selected_reservation_peer_and_exact_stream_debits() {
    use crate::tb1_exposure::exec_input::opening_journal::provider_archive::{ArchiveFile, ProviderArchiveV1};
    use kaspa_hashes::Hash64;
    let id = Hash64::from_u64_word;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("archive-delivery-v1.json");
    let reservation = id(1);
    let chain = id(2);
    let provider = b"fixture";
    let peer: std::net::SocketAddr = "127.0.0.1:8080".parse().unwrap();
    let archive = ProviderArchiveV1 {
        genesis: id(3),
        close: id(4),
        slot: 1,
        claim: id(5),
        original_block: id(6),
        journal: ArchiveFile { bytes: 30, digest: id(7) },
        tiles: Some(ArchiveFile { bytes: 10, digest: id(8) }),
    };
    let binding = digest(&borsh::to_vec(&(2u8, chain, reservation, archive.commitment(), digest(provider))).unwrap());
    let input = inventory("p")
        .to_string()
        .replace(r#""a""#, &json!(peer.to_string()).to_string())
        .replace(r#""offer""#, &json!(reservation.to_string()).to_string())
        .replace(r#""m1""#, &json!(archive.commitment().to_string()).to_string());
    let mut v: Value = serde_json::from_str(&input).unwrap();
    v["shared"]["cold"][0]["kind"] = json!("archive");
    v["shared"]["cold"][0]["role"] = json!("panel-provider");
    v["shared"]["cold"][0]["binding"] = json!(faster_hex::hex_string(&binding));
    v["shared"]["paths"][0]["upload"] = json!(true);
    for i in 0usize..2 {
        v["shared"]["plan"]["transfers"][i]["deadline_ms"] = json!(u64::MAX);
        for key in ["verify", "replay", "assemble", "accept_parts", "adjudicate", "include"] {
            v["shared"]["paths"][i][key][1] = json!(u64::MAX);
        }
    }
    let attempt =
        |job, a: &ProviderArchiveV1, key: &[u8], address| DeliveryRun::archive_attempt(directory.path(), job, a, chain, key, address);
    let start = || attempt(reservation, &archive, provider, peer);
    // No plan preserves the existing exchange. Once supplied, a missing
    // meter or an absent plan after provisioning must stop new attempts.
    drop(start().unwrap());
    let journal = directory.path().join(format!("original-{}.jsonl", archive.claim));
    let tiles = directory.path().join(format!("original-{}.tiles", archive.claim));
    fs::write(&journal, [0; 30]).unwrap();
    fs::write(&tiles, [0; 10]).unwrap();
    save_site(&path, &v);
    assert!(start().is_err());
    init(&path, &v);
    let displaced = directory.path().join("displaced");
    fs::rename(&path, &displaced).unwrap();
    assert!(start().is_err());
    fs::rename(&displaced, &path).unwrap();
    assert!(attempt(id(10), &archive, provider, peer).is_err());
    assert!(attempt(reservation, &archive, b"other", peer).is_err());
    assert!(attempt(reservation, &archive, provider, "127.0.0.1:8090".parse().unwrap()).is_err());
    let mut moved = archive.clone();
    moved.original_block = id(9);
    assert!(attempt(reservation, &moved, provider, peer).is_err());

    let check = || DeliveryRun::check_archive_origin(directory.path(), reservation);
    check().unwrap();
    let usage = directory.path().join("archive-delivery-v1.json.delivery-usage");
    let moved_usage = directory.path().join("moved-usage");
    fs::rename(&path, &displaced).unwrap();
    fs::rename(&usage, &moved_usage).unwrap();
    assert!(check().is_err());
    // Direct callers and a plan lost after preflight cannot bypass the fence.
    assert!(start().is_err());
    fs::rename(&displaced, &path).unwrap();
    fs::rename(&moved_usage, &usage).unwrap();
    check().unwrap();
    let pinned = DeliveryRun::archive_site(directory.path(), reservation).unwrap().unwrap();
    let spent = usage.join("spent");
    let saved = usage.join("first-spent");
    fs::rename(&spent, &saved).unwrap();
    fs::copy(&saved, &spent).unwrap();
    assert!(pinned.reserve_at(&archive.commitment().to_string(), binding, &peer.to_string(), true, 40, now).is_err());
    assert!(start().is_err());
    fs::rename(&saved, &spent).unwrap();
    fs::write(&tiles, [0; 9]).unwrap();
    assert!(start().is_err());
    fs::write(&tiles, [0; 10]).unwrap();
    let retired = directory.path().join(format!("fast600-expired-{}.json", archive.claim));
    fs::write(&retired, b"torn").unwrap();
    assert!(start().is_err());
    fs::rename(retired, directory.path().join("bad-fence")).unwrap();
    assert_eq!(DeliveryRun::read_usage(&path).unwrap()["rows"][0]["charged_attempts"], 0);
    let first = start().unwrap();
    // GC cannot acquire the payload exclusively during connection setup.
    let probe = File::open(&journal).unwrap();
    assert!(matches!(probe.try_lock(), Err(TryLockError::WouldBlock)));
    assert!(start().is_err());
    drop(first); // interrupted before the TCP connection, no measurement
    probe.try_lock().unwrap();
    assert!(start().is_err());
    drop(probe);
    let mut resumed = start().unwrap();
    let mut io = io::Cursor::new(vec![0u8; 12]);
    {
        let mut frames = resumed.stream(&mut io);
        let mut buf = [0; 11];
        assert_eq!(frames.read(&mut buf).unwrap(), 10);
        assert!(frames.read(&mut buf).is_err());
        assert_eq!(frames.write(&[1; 41]).unwrap(), 40);
        assert!(frames.write(&[2]).is_err());
    }
    assert!(resumed.finish::<()>(Err(io::ErrorKind::UnexpectedEof.into())).is_err());
    assert!(start().is_err());
    let report = DeliveryRun::read_usage(&path).unwrap();
    let row = &report["rows"][0];
    assert_eq!(row["charged_attempts"], 2);
    assert_eq!(row["unknown"], 1);
    assert_eq!(row["remaining_attempts"], 0);
    let sample = &row["observed"][0];
    assert_eq!(sample["layer"], "archive_stream");
    assert_eq!(sample["repeat_forward_bytes"], "40");
    assert_eq!(sample["repeat_reverse_bytes"], "10");
    assert_eq!(sample["failed"], 1);
    assert!(report["axes"].as_array().unwrap().iter().all(|a| a["layer"] == "archive_stream"));
}

#[cfg(unix)]
#[test]
fn worker_capture_publication_and_readback_keep_original_retention_and_used_routes() {
    use crate::transport::{ProviderSpecV1, publish_attempt_capture_v1};
    use kaspa_consensus_core::{
        palw_attempt_v2::{PalwAttemptUnsignedV2, attempt_id_v2},
        tx::TransactionOutpoint,
    };
    use kaspa_hashes::Hash64;
    let h = Hash64::from_u64_word;
    let attempt = PalwAttemptUnsignedV2 {
        version: 2,
        network_domain: h(1),
        challenge: h(2),
        class_id: h(3),
        executor_bond: TransactionOutpoint::new(h(4), 1),
        executor_pubkey: vec![],
        operator_id: h(5),
        artifact_root: h(6),
        trace_root: h(7),
        output_root: h(8),
        pwu: 1,
        trace_manifest_root: h(9),
        trace_chunk_count: 1,
        trace_retention_daa: 600,
        execution_root: h(10),
    };
    let claim = attempt_id_v2(&attempt);
    let binding = digest(&borsh::to_vec(&(0u8, claim, h(1), h(7), h(8), h(10), 1u32, 600u64)).unwrap());
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("site");
    let peer = tempfile::tempdir().unwrap();
    let specs = [ProviderSpecV1::Dir(peer.path().to_path_buf())];
    let name = specs[0].id();
    let input = inventory("p").to_string()
        .replace(r#""a""#, &json!(name).to_string())
        .replace(r#""offer""#, &json!(claim.to_string()).to_string());
    let mut plan: Value = serde_json::from_str(&input).unwrap();
    let shared = &mut plan["shared"];
    shared["plan"]["limits"][4]["resource"] = json!({"peer":[name, "p"]});
    for item in shared["plan"]["limits"].as_array_mut().unwrap() {
        item["wire_bytes"] = json!(80000);
        item["peak"] = json!({"connections":2,"ranges":2,"in_flight":8192,"ram":16384,"io_bytes":16384});
    }
    for i in 0..2usize {
        let (from, to) = if i == 0 { ("p", name.as_str()) } else { (name.as_str(), "p") };
        let t = &mut shared["plan"]["transfers"][i];
        t["job"] = json!(claim.to_string());
        t["from"] = json!(from);
        t["to"] = json!(to);
        t["canonical_bytes"] = json!(4096);
        // Publication probes for a reusable manifest, then writes and
        // reads back both manifest and chunk through these same rows.
        t["attempts"] = json!(if i == 0 { 2 } else { 3 });
        t["deadline_ms"] = json!(u64::MAX);
        t["peak"] = json!({"connections":1,"ranges":1,"in_flight":4096,"ram":8192,"io_bytes":8192});
        let row = &mut shared["cold"][i];
        row["material"] = json!(claim.to_string());
        row["kind"] = json!("trace");
        row["receiver"] = json!(to);
        row["binding"] = json!(faster_hex::hex_string(&binding));
        row["bytes"] = json!(4096);
        let route = &mut shared["paths"][i];
        route["upload"] = json!(i == 0);
        route["read"] = json!(4096);
        for key in ["verify", "replay", "assemble", "accept_parts", "adjudicate", "include"] {
            route[key][1] = json!(u64::MAX);
        }
    }
    let stale_path = state.path().join("stale");
    let mut stale = plan.clone();
    for row in stale["shared"]["cold"].as_array_mut().unwrap() {
        row["binding"] = json!(faster_hex::hex_string(&[17; 32]));
    }
    init(&stale_path, &stale);
    let stale_run = DeliveryRun::open_capture_worker(state.path(), &stale_path, &specs).unwrap();
    assert!(DeliveryRun::capture_providers(Some(&stale_run), state.path(), claim, &attempt, &specs).is_err());
    assert!(!state.path().join(format!(".capture-delivery-v1-{claim}.origin")).exists());
    assert_eq!(DeliveryRun::read_usage(&stale_path).unwrap()["rows"], json!([]));
    init(&path, &plan);
    let open = || DeliveryRun::open_capture_worker(state.path(), &path, &specs);
    assert!(DeliveryRun::open_capture_worker(state.path(), &path, &[]).is_err());
    let run = open().unwrap();
    let providers = |run: Option<&DeliveryRun>, a: &PalwAttemptUnsignedV2| {
        DeliveryRun::capture_providers(run, state.path(), claim, a, &specs)
    };
    let mut other = attempt.clone();
    other.trace_retention_daa += 1;
    assert!(providers(Some(&run), &other).is_err());
    assert!(DeliveryRun::capture_providers(Some(&run), state.path(), attempt_id_v2(&other), &other, &specs).is_err());
    let original = providers(Some(&run), &attempt).unwrap();
    assert!(providers(None, &attempt).is_err());
    let refs = original.iter().map(Box::as_ref).collect::<Vec<_>>();
    let report = publish_attempt_capture_v1(&attempt, b"capture", &refs).unwrap();
    assert_eq!(report.verified_copies(), 1);
    let usage = DeliveryRun::read_usage(&path).unwrap();
    assert_eq!(usage["rows"][0]["charged_attempts"], 2);
    assert_eq!(usage["rows"][1]["charged_attempts"], 3);
    assert!(open().is_err());
    assert!(providers(Some(&run), &attempt).is_err());
}
