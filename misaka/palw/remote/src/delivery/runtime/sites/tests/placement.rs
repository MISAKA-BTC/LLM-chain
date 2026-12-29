use super::*;

fn physical(owner: &str) -> Value {
    let mut v = inventory(owner);
    let shared = &mut v["shared"];
    let endpoint = |address, host, copies| {
        json!({
            "name":address,"host":host,"destinations":[{"volume":"pool","copies":copies}]
        })
    };
    shared["placement"] = json!({
        "endpoints":[endpoint("a","a",1),endpoint("b","a",1),endpoint("p","p",2)],
        "volumes":[{"id":"pool","evidence":"fixture","capacity":660,"protected":11,"metadata":5,
                    "retained":20,"snapshot":7,"compaction":3,"recovery":4,"pending_release":10}],
        "stored_max":[40,40]
    });
    // A different Job shares the same physical link and the second address
    // of the same receiver. Neither may spend the other's original slots.
    shared["cold"][1]["job"] = json!("another");
    let mut limit = shared["plan"]["limits"][5].clone();
    limit["resource"]["job"] = json!("another");
    shared["plan"]["limits"].as_array_mut().unwrap().push(limit);
    shared["plan"]["rates"][6]["cap_bps"] = json!(20_000);
    v
}

#[test]
fn physical_aliases_and_overlapping_copies_must_fit_the_same_host_and_volume() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("site");
    let v = physical("a");
    save_site(&path, &v);
    let summary = DeliveryRun::inspect_site(&path).unwrap();
    assert_eq!(summary["preflight"]["insufficient"], false);
    let disk = &summary["physical"]["volumes"]["pool"];
    assert_eq!(disk["cold_copies"], 240);
    assert_eq!(disk["simultaneous_work"], 360);
    assert_eq!(disk["protected_and_prior"], 60);
    assert_eq!(disk["total"], 660);
    for reason in ["space", "pending", "copies", "ram", "host", "alias", "evidence", "encoding", "overflow", "link"] {
        let mut wrong = v.clone();
        let shared = &mut wrong["shared"];
        match reason {
            "space" => shared["placement"]["volumes"][0]["capacity"] = json!(659),
            "pending" => shared["placement"]["volumes"][0]["pending_release"] = json!(11),
            "copies" => shared["placement"]["endpoints"][0]["destinations"][0]["copies"] = json!(2),
            "ram" => shared["plan"]["limits"][1]["peak"]["ram"] = json!(119),
            "host" => shared["plan"]["rates"][2]["cap_bps"] = json!(17_777),
            "alias" => shared["placement"]["endpoints"][0]["name"] = json!("b"),
            "evidence" => shared["placement"]["volumes"][0]["evidence"] = json!(""),
            "encoding" => shared["placement"]["stored_max"][0] = json!(39),
            "overflow" => shared["placement"]["stored_max"][0] = json!(u64::MAX),
            _ => shared["plan"]["transfers"][0]["links"] = json!([]),
        }
        let doc: Document = serde_json::from_value(wrong).unwrap();
        if let Ok((report, _)) = Site::validate(doc) {
            assert!(report.insufficient || report.missing_limits, "{reason}");
        }
    }
}

#[test]
fn one_shared_probe_covers_current_and_later_jobs_once_and_keeps_the_original_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("site");
    init(&path, &physical("a"));
    let run = DeliveryRun::open_site(&path).unwrap();
    let (_lock, data, _) = run.read_spent(|| Ok(110)).unwrap();
    let jobs = ["offer", "another"];
    assert_eq!(run.remaining_jobs_until(&data, 110, &jobs, None).unwrap(), 110);
    assert_eq!(run.remaining_jobs_until(&data, 111, &jobs, None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(run.remaining_jobs_until(&data, 110, &["offer", "unknown"], None).is_err());
}

#[test]
fn shared_admission_still_charges_an_unobserved_job_without_host_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("site");
    let mut original = physical("a");
    original["shared"].as_object_mut().unwrap().remove("placement");
    init(&path, &original);
    let run = DeliveryRun::open_site(&path).unwrap();
    let (_lock, data, _) = run.read_spent(|| Ok(110)).unwrap();
    assert_eq!(run.remaining_jobs_until(&data, 110, &["offer"], None).unwrap(), 110);
    assert_eq!(run.remaining_jobs_until(&data, 111, &["offer"], None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn elapsed_common_link_time_cannot_be_spent_by_another_unobserved_job() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("site");
    init(&path, &physical("a"));
    let run = DeliveryRun::open_site(&path).unwrap();
    let check = |at| {
        let (_lock, data, at) = run.read_spent(|| Ok(at))?;
        run.check_remaining(&data, at, Some("offer"), None)
    };
    // Two demands of 100 bytes share 20 kbit/s. The next millisecond
    // cannot fit both originals, despite each one still fitting alone.
    check(110).unwrap();
    assert_eq!(check(111).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(111)).is_err());
    assert_eq!(run.usage().unwrap()["rows"], json!([]));
    drop(run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(110)).unwrap());
    let reopened = DeliveryRun::open_site(&path).unwrap();
    assert!(reopened.reserve_at("m1", [1; 32], "p", false, 1, || Ok(131)).is_err());
    drop(reopened.reserve_at("m1", [1; 32], "p", false, 1, || Ok(130)).unwrap());
    assert!(reopened.reserve_at("m1", [1; 32], "p", false, 1, || Ok(130)).is_err());
}

#[test]
fn live_transfer_still_uses_the_link_until_its_lease_closes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("site");
    let mut v = physical("p");
    for transfer in v["shared"]["paths"].as_array_mut().unwrap() {
        transfer["upload"] = json!(true);
    }
    init(&path, &v);
    let run = DeliveryRun::open_site(&path).unwrap();
    let first = run.reserve_at("m1", [1; 32], "a", true, 1, || Ok(110)).unwrap();
    assert!(run.reserve_at("m2", [2; 32], "b", true, 1, || Ok(111)).is_err());
    drop(first);
    drop(run.reserve_at("m2", [2; 32], "b", true, 1, || Ok(111)).unwrap());
}

#[test]
fn physical_usage_reopens_both_aliases_without_recharging_link_or_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [tmp.path().join("a"), tmp.path().join("b")];
    for (i, (owner, material)) in [("a", "m1"), ("b", "m2")].into_iter().enumerate() {
        init(&paths[i], &physical(owner));
        let run = DeliveryRun::open_site(&paths[i]).unwrap();
        for at in 101..=102 {
            let grant = run.reserve_at(material, [i as u8 + 1; 32], "p", false, 1, || Ok(at)).unwrap();
            let mut m = Measurement::default();
            m.http();
            m.sent = 3;
            m.received = 13;
            grant.finish(m, at == 102, at + 1).unwrap();
        }
    }
    let together = DeliveryRun::collect_sites(&paths, None).unwrap();
    let job = DeliveryRun::job_usage(&paths, "another").unwrap();
    for (report, received, line, repeated) in [(&together, "52", "64", "32"), (&job, "26", "32", "16")] {
        let axes = report["physical_axes"].as_array().unwrap();
        let lookup = |axis: Value| axes.iter().find(|row| row["axis"] == axis).unwrap();
        assert_eq!(lookup(json!({"in":"a"}))["bytes"], received);
        assert_eq!(lookup(json!({"link":"line"}))["bytes"], line);
        assert_eq!(lookup(json!({"link":"line"}))["repeat_bytes"], repeated);
        assert!(!axes.iter().any(|row| row["axis"] == json!({"in":"b"})));
    }
}

#[test]
fn observed_physical_rate_requires_both_alias_periods_and_a_complete_meter() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [tmp.path().join("a"), tmp.path().join("b")];
    for (i, (owner, material)) in [("a", "m1"), ("b", "m2")].into_iter().enumerate() {
        init(&paths[i], &physical(owner));
        let run = DeliveryRun::open_site(&paths[i]).unwrap();
        let grant = run.reserve_at(material, [i as u8 + 1; 32], "p", false, 1, || Ok(101)).unwrap();
        let mut m = Measurement::default();
        m.http();
        m.sent = 3;
        m.received = 26;
        grant.finish(m, true, 102).unwrap();
    }
    let together = DeliveryRun::collect_sites(&paths, None).unwrap();
    let periods = tmp.path().join("periods");
    let mut records: Vec<Value> = together["axes"].as_array().unwrap().iter().map(|row| {
        json!({"layer":row["layer"],"axis":row["axis"],"start_ms":100,"end_ms":200,
               "lost_units":1,"attempted_units":100,"stopped_ms":10,"evidence":"fixture"})
    }).collect();
    for expected in [json!("4160"), Value::Null] {
        let doc = json!({"inventory_blake2b_256":together["inventory_blake2b_256"],"axes":records});
        fs::write(&periods, serde_json::to_vec(&doc).unwrap()).unwrap();
        let observed = DeliveryRun::collect_sites(&paths, Some(&periods)).unwrap();
        let inputs = observed["physical_axes"].as_array().unwrap();
        let alias = inputs.iter().find(|row| row["axis"] == json!({"in":"a"})).unwrap();
        assert_eq!(alias["observed_interval_bps"], expected);
        records.retain(|row| row["axis"] != json!({"in":"b"}));
    }
}

#[cfg(unix)]
#[test]
fn external_consent_needs_every_original_meter_and_unused_turn_at_the_original_deadline() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [tmp.path().join("a"), tmp.path().join("b")];
    let mut document = physical("a");
    let mut plan = document["shared"]["plan"].clone();
    plan["scope"] = json!("external-review-v1/network/profile");
    plan["transfers"][0]["job"] = json!("offer");
    plan["transfers"][1]["job"] = json!("another");
    document["shared"]["cold"][0]["review_offset"] = json!(0);
    let bytes = serde_json::to_vec(&json!({"plan":plan,"turns":[[0,0],null],"cold_bytes":40})).unwrap();
    document["shared"]["external"] = json!({"offer":"offer","booking_blake2b_256":faster_hex::hex_string(&digest(&bytes))});
    for (path, owner) in paths.iter().zip(["a", "b"]) {
        document["site"] = json!(owner);
        fs::write(path.with_extension("reviewed"), &bytes).unwrap();
        init(path, &document);
    }
    let check = |p: &[PathBuf], at| DeliveryRun::check_external_sites_at(p, "offer", &bytes, || Ok(at));
    let original = check(&paths, 110).unwrap();
    for final_at in [109, 111] {
        let calls = std::cell::Cell::new(0usize);
        let result = DeliveryRun::check_external_sites_at(&paths, "offer", &bytes, || {
            calls.set(calls.get() + 1);
            Ok(if calls.get() > paths.len() { final_at } else { 110 })
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(calls.get(), paths.len() + 1);
    }
    let first = DeliveryRun::open_site(&paths[0]).unwrap().directory().join("spent");
    let parked = tmp.path().join("parked");
    let calls = std::cell::Cell::new(0);
    let result = DeliveryRun::check_external_sites_at(&paths, "offer", &bytes, || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            fs::rename(&first, &parked)?;
            fs::copy(&parked, &first)?;
        }
        Ok(110)
    });
    assert!(result.is_err());
    fs::rename(&parked, &first).unwrap();
    assert_eq!(original, check(&paths, 110).unwrap());
    let (guarded, locks) = DeliveryRun::guard_sites_at(&paths, "offer", &bytes, || Ok(110)).unwrap();
    assert_eq!(guarded, original);
    for path in &paths {
        assert!(DeliveryRun::open_site(path).unwrap().read_spent(|| Ok(110)).is_err());
    }
    drop(locks);
    assert_eq!(original.1.len(), 2);
    assert_eq!(original, check(&[paths[1].clone(), paths[0].clone()], 110).unwrap());
    assert!(check(&paths[..1], 110).is_err());
    assert!(check(&[paths[0].clone(), paths[0].clone()], 110).is_err());
    assert!(check(&paths, 111).is_err());
    let ledger = DeliveryRun::open_site(&paths[1]).unwrap().directory().join("spent");
    let saved = fs::read(&ledger).unwrap();
    let prior = tmp.path().join("prior");
    fs::rename(&ledger, &prior).unwrap();
    assert!(check(&paths, 110).is_err());
    fs::write(&ledger, &saved).unwrap();
    assert_ne!(original, check(&paths, 110).unwrap());
    fs::rename(&prior, &ledger).unwrap();
    assert_eq!(original, check(&paths, 110).unwrap());
    let sidecar = paths[1].with_extension("reviewed");
    fs::write(&sidecar, b"torn").unwrap();
    assert!(check(&paths, 110).is_err());
    fs::write(&sidecar, &bytes).unwrap();
    let run = DeliveryRun::open_site(&paths[0]).unwrap();
    let observe = |p: &[PathBuf]| DeliveryRun::observed_external_sites(p, "offer", &bytes);
    assert!(observe(&paths[..1]).is_err());
    assert!(DeliveryRun::observed_external_sites(&paths, "other", &bytes).is_err());
    let lease = run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(110)).unwrap();
    assert!(observe(&paths).is_err());
    drop(lease);
    assert!(check(&paths, 110).is_err());
    let (bound, report) = observe(&paths).unwrap();
    assert_eq!(original, bound);
    assert_eq!(report["unknown_attempts"], 1);
    assert_eq!(report["attempts_unused"], 1);
    assert_eq!(report["windows_closed"], true);
    assert_eq!(report["retry_authorized"], false);
    assert_eq!(report["placement"]["volumes"]["pool"]["total"], 660);
    let mut m = Measurement::default();
    m.received = 12;
    run.reserve_at("m1", [1; 32], "p", false, 1, || Ok(110)).unwrap().finish(m, true, 111).unwrap();
    let (bound, report) = observe(&paths).unwrap();
    assert_eq!(original, bound);
    assert_eq!(report["attempts_charged"], 2);
    assert_eq!(report["attempts_unused"], 0);
    assert_eq!(report["rows"][0]["successful_calls"], 1);
    assert_eq!(report["rows"][0]["unknown"], 1);
    assert_eq!(report["rows"][0]["repeated_attempts"], 1);
    assert!(report["physical_axes"].as_array().unwrap().iter().any(|row| row["repeat_bytes"] == "12"));
    fs::write(&sidecar, b"torn").unwrap();
    assert!(observe(&paths).is_err());
}
