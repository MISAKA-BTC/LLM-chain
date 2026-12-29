use super::*;
use serde_json::json;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn write_plan(path: &Path) {
    let job = format!("{}/0", h(3));
    let producer = format!("producer/{job}");
    let transfer = |job: &str, from: &str, to: &str| {
        json!({
            "job":job,"from":from,"to":to,"links":["common"],"release_ms":1,"deadline_ms":u64::MAX-1,
            "tail_ms":10,"canonical_bytes":70,"framing_and_openings":10,"attempts":1,
            "peak":{"connections":1,"ranges":1,"in_flight":70,"ram":90,"io_bytes":100},
        })
    };
    let rate = |axis: serde_json::Value| json!({"axis":axis,"evidence":"fixture","cap_bps":1_000_000});
    let limit = |resource: serde_json::Value| json!({"resource":resource,"wire_bytes":320,"peak":{"connections":4,"ranges":4,"in_flight":280,"ram":360,"io_bytes":400}});
    let inventory = json!({
        "plan":{"scope":format!("resident-review-v1/{}/{}",h(1),h(2)),
            "transfers":[transfer(&producer,"provider","producer"),transfer(&producer,"producer","provider"),
                transfer(&job,"provider","seat-a"),transfer(&job,"provider","seat-b")],
            "rates":[rate(json!({"out":"provider"})),rate(json!({"out":"producer"})),rate(json!({"in":"producer"})),
                rate(json!({"in":"provider"})),rate(json!({"in":"seat-a"})),rate(json!({"in":"seat-b"})),rate(json!({"link":"common"}))],
            "limits":[limit(json!({"job":job})),limit(json!({"job":producer})),limit(json!({"host":"provider"})),
                limit(json!({"host":"producer"})),limit(json!({"host":"seat-a"})),limit(json!({"host":"seat-b"})),
                limit(json!({"peer":["provider","seat-a"]})),limit(json!({"peer":["provider","seat-b"]})),
                limit(json!({"peer":["provider","producer"]})),limit(json!({"peer":["producer","provider"]}))]},
        "turns":[null,null,[0,0],[1,0]],"cold_bytes":70,
    });
    let bytes = serde_json::to_vec(&inventory).unwrap();
    let windows = json!({"booking_blake2b_256":faster_hex::hex_string(&digest(&bytes)), "unix_ms":vec![(1u64,u64::MAX-2);4]});
    fs::write(path, &bytes).unwrap();
    fs::write(booking::schedule(path), serde_json::to_vec(&windows).unwrap()).unwrap();
}

fn selected(root: &Path) -> (DeliveryRun, Selected) {
    let path = root.join(PLAN);
    write_plan(&path);
    let run = DeliveryRun::resident(root, true).unwrap().unwrap();
    let original = Original {
        owner: run.owner().unwrap(),
        offer: h(7),
        genesis: h(1),
        network: h(4),
        class: h(5),
        model: h(6),
        template: h(3),
        ordinal: 0,
        span: 1,
    };
    run.check_slot(&original, true).unwrap();
    retain_once(root, PIN, &original.owner).unwrap();
    retain_once(root, &original.name(), &original.bytes().unwrap()).unwrap();
    (run, Selected { original, execution: [1; 32], child: h(8) })
}

#[test]
fn native_delivery_cannot_spend_a_forecast_or_reset_on_different_exec_or_model() {
    let holder = tempfile::tempdir().unwrap();
    let root = holder.path();
    let path = root.join(PLAN);
    let (run, selected) = selected(root);
    let reopen = || DeliveryRun::resume_selected(&path, h(7));
    assert!(reopen().is_err());
    run.seal(&selected).unwrap();
    assert!(run.seal(&Selected { child: h(10), ..selected.clone() }).is_err());
    assert!(run.seal(&Selected { execution: [2; 32], ..selected.clone() }).is_err());
    assert!(DeliveryRun::resume_selected(&path, h(8)).is_err());
    let meter = reopen().unwrap();
    assert!(meter.check_asset(h(4), h(5), h(9)).is_err());
    meter.check_asset(h(4), h(5), h(6)).unwrap();
    let denied = |_: &mut Measurement| -> Result<(), Box<dyn std::error::Error>> { panic!("unexpected I/O") };
    assert!(meter.container("provider", false, 71, denied).is_err());
    assert!(meter.container::<()>("provider", false, 70, |_| Err("connection lost".into())).is_err());
    assert!(reopen().unwrap().container("provider", false, 70, denied).is_err());
    reopen()
        .unwrap()
        .container("provider", true, 70, |m| {
            m.sent = 11;
            m.received = 3;
            Ok(())
        })
        .unwrap();
    let report = reopen().unwrap().usage().unwrap();
    let put = &report["rows"][1]["observed"][0];
    assert_eq!(put["forward_bytes"], "11");
    assert_eq!(put["reverse_bytes"], "3");
    assert!(meter.container("provider", true, 1, denied).is_err());
    assert!(run.check_slot(&selected.original, true).is_err());
    fs::rename(run.directory().join("spent"), run.directory().join("old")).unwrap();
    assert!(reopen().is_err());
    assert!(DeliveryRun::resident(root, true).is_err());
    assert!(!run.directory().join("spent").exists());
}

#[test]
fn selected_review_debits_only_its_own_turn_and_rechecks_four_roots() {
    let holder = tempfile::tempdir().unwrap();
    let root = holder.path();
    let (run, selected) = selected(root);
    run.seal(&selected).unwrap();
    let reopen = || DeliveryRun::resume_selected(&root.join(PLAN), h(7)).unwrap();
    let subject = CertificationSubject {
        attempt: h(9),
        work_key: h(10),
        original_id: h(11),
        roots: [h(12); 4],
        counts: [1; 4],
        ticket: [0; 32],
    };
    let writer = reopen();
    assert!(writer.subject(&subject, false).is_err());
    writer.subject(&subject, true).unwrap();
    for i in 0..4 {
        let mut changed = subject;
        changed.roots[i] = h(13);
        assert!(writer.subject(&changed, false).is_err());
    }
    assert!(reopen().resume_reader(0).is_err());
    for lane in [0, 1] {
        let bytes = reader_bytes(selected.binding(), lane, &subject, Some(h(14 + u64::from(lane)))).unwrap();
        retain_once(run.directory(), &writer.lane_name(lane).unwrap(), &bytes).unwrap();
        let reader = reopen().resume_reader(lane).unwrap();
        reader
            .container("provider", false, 70, |m| {
                m.received = 42;
                Ok(())
            })
            .unwrap();
        assert!(reopen().resume_reader(lane).unwrap().container::<()>("provider", false, 1, |_| panic!("turn crossed")).is_err());
    }
    writer.container("provider", false, 70, |_| Ok(())).unwrap();
    let report = reopen().usage().unwrap();
    assert_eq!(report["offer"], h(7).to_string());
    assert_eq!(report["rows"][1]["lane"], 0);
    assert_eq!(report["rows"][2]["lane"], 1);
    assert!(report["axes"].as_array().unwrap().iter().any(|a| a["axis"] == json!({"link":"common"}) && a["bytes"] == "84"));
    for lane in [0, 1] {
        let report = reopen().resume_reader(lane).unwrap().model_sources(h(4), h(5), h(6)).unwrap();
        assert_eq!(report["rows"].as_array().unwrap().len(), 1);
        let row = &report["rows"][0];
        assert_eq!(row["context"]["lane"], lane);
        assert_eq!(row["from"], "provider");
        assert_eq!(row["to"], if lane == 0 { "seat-a" } else { "seat-b" });
        assert_eq!(row["charged_attempts"], 1);
        assert_eq!(row["observed"][0]["forward_bytes"], "42");
    }
    let producer = reopen().model_sources(h(4), h(5), h(6)).unwrap();
    assert_eq!(producer["rows"].as_array().unwrap().len(), 2);
    assert_eq!(producer["rows"][1]["charged_attempts"], 0);
    assert_eq!(producer["rows"][1]["remaining_attempts"], 1);
    assert!(reopen().model_sources(h(4), h(5), h(16)).is_err());
    let open = reopen().resume_reader(0).unwrap();
    fs::write(run.directory().join("original-".to_owned() + &h(7).to_string()), b"torn").unwrap();
    assert!(open.check_asset(h(4), h(5), h(6)).is_err());
    assert!(reopen().usage().is_err());
}

#[test]
fn a_review_booking_never_implicitly_supplies_a_unix_clock() {
    let holder = tempfile::tempdir().unwrap();
    let root = holder.path();
    let path = root.join(PLAN);
    write_plan(&path);
    let windows = booking::schedule(&path);
    let saved = root.join("paused");
    fs::rename(&windows, &saved).unwrap();
    assert!(DeliveryRun::resident(root, true).unwrap().is_none());
    assert!(DeliveryRun::resume_selected(&path, h(7)).is_err());
    fs::rename(&saved, &windows).unwrap();
    let raw = fs::read(&path).unwrap();
    let mut changed = raw.clone();
    changed.push(b' ');
    assert!(booking::load(&path, &changed).is_err());
    let bad = json!({"booking_blake2b_256":faster_hex::hex_string(&digest(&raw)), "unix_ms":vec![(1u64,10u64);4]});
    fs::write(&windows, serde_json::to_vec(&bad).unwrap()).unwrap();
    assert!(DeliveryRun::resident(root, true).is_err());
}
