use super::*;
use serde_json::{Value, json};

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
    assert!(DeliveryRun::collect_sites(&[a, p], None).is_err());
}
