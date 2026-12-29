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
    let target = DeliveryTarget::Artifact(h(4), h(5), h(6), None);
    meter.check_observed_child(h(1), h(8)).unwrap();
    assert!(meter.check_observed_child(h(1), h(12)).is_err());
    assert!(meter.check_observed_child(h(2), h(8)).is_err());
    let zero = meter.observe_usage(target).unwrap();
    assert_eq!(zero.resident_lane.as_deref(), Some("producer"));
    assert_eq!(zero.charged_attempts, "0");
    assert!(meter.observe_usage(DeliveryTarget::Artifact(h(4), h(5), h(9), None)).is_err());
    let denied = |_: &mut Measurement| -> Result<(), Box<dyn std::error::Error>> { panic!("unexpected I/O") };
    assert!(meter.container("provider", false, 71, denied).is_err());
    assert!(meter.container::<()>("provider", false, 70, |_| Err("connection lost".into())).is_err());
    assert!(reopen().unwrap().container("provider", false, 70, denied).is_err());
    assert!(reopen().unwrap().check_usage(&zero.usage_digest).is_err());
    let lost = reopen().unwrap().observe_usage(target).unwrap();
    assert_eq!(lost.charged_attempts, "1");
    assert!(!lost.validated_fetch_observed && lost.verified_container_digest.is_none());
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
        let target = DeliveryTarget::Artifact(h(4), h(5), h(6), None);
        let before = reader.observe_usage(target).unwrap();
        assert_eq!(before.charged_attempts, "0");
        assert_eq!(before.resident_lane, Some(lane.to_string()));
        assert!(before.verified_container_digest.is_none());
        reader
            .container("provider", false, 70, |m| {
                m.received = 42;
                Ok(())
            })
            .unwrap();
        let file = h(20 + u64::from(lane));
        reader.record_verified_container(h(4), h(5), h(6), file).unwrap();
        let after = reopen().resume_reader(lane).unwrap().observe_usage(target).unwrap();
        assert_eq!(after.charged_attempts, "1");
        assert_eq!(after.verified_container_digest, Some(file));
        assert_eq!(after.slots.len(), 1);
        assert_eq!(after.slots[0].unmeasured_attempts, 0);
        assert_eq!(after.slots[0].observed.as_ref().unwrap()[0]["forward_bytes"], "42");
        assert!(!after.validated_fetch_observed);
        assert!(reopen().observe_usage(target).unwrap().verified_container_digest.is_none());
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
        assert_eq!(row["context"]["subject"]["allocation"], h(14 + u64::from(lane)).to_string());
        assert_eq!(row["context"]["subject"]["original"], subject.original_id.to_string());
        assert!(row["context"]["payment_confirmed"].is_null());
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
fn common_plan_reopens_all_native_slots_without_a_second_debit_and_requires_selected_receipts() {
    let holder = tempfile::tempdir().unwrap();
    let root = holder.path();
    let file = root.join(PLAN);
    write_plan(&file);
    let raw = fs::read(&file).unwrap();
    let pin = faster_hex::hex_string(&digest(&raw));
    let mut common: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let job = format!("{}/0", h(3));
    let material = h(6).to_string();
    let binding = faster_hex::hex_string(&digest(&borsh::to_vec(&(1u8, h(4), h(5), h(6), None::<Hash64>)).unwrap()));
    let plan = &mut common["plan"];
    plan["scope"] = json!("site-delivery-v1/test");
    for host in ["seat-a", "seat-b"] {
        plan["rates"].as_array_mut().unwrap().push(json!({"axis":{"out":host},"evidence":"fixture","cap_bps":1000000}));
    }
    let mut cold = vec![];
    let mut paths = vec![];
    for (i, row) in plan["transfers"].as_array_mut().unwrap().iter_mut().enumerate() {
        row["job"] = json!(material);
        row["release_ms"] = json!(100);
        row["deadline_ms"] = json!(200);
        cold.push(json!({"kind":"container","job":job,"role":(["producer","producer","review/0","review/1"][i]),
            "material":material,"binding":binding,"receiver":row["to"],"bytes":70}));
        paths.push(json!({"cold":i,"offset":0,"upload":i==1,"decode":0,"assembly":0,"resume_index":0,
            "read":70,"write":0,"temporary":0,"verify":[1,191],"replay":[2,193],"assemble":[1,194],
            "accept_parts":[1,195],"adjudicate":[2,197],"include":[3,200]}));
    }
    let mut external = plan["transfers"][2].clone();
    external["job"] = json!(h(11).to_string());
    plan["transfers"].as_array_mut().unwrap().push(external);
    for limit in plan["limits"].as_array_mut().unwrap() {
        limit["wire_bytes"] = json!(400);
        limit["peak"] = json!({"connections":5,"ranges":5,"in_flight":350,"ram":450,"io_bytes":500});
    }
    let mut route = paths[2].clone();
    route["cold"] = json!(4);
    paths.push(route);
    cold.push(json!({"kind":"trace","job":job,"role":"external","material":h(11).to_string(),
        "receiver":"seat-a","bytes":70,"binding":faster_hex::hex_string(&[11;32])}));
    let document = json!({"site":"native","shared":{"plan":plan,"cold":cold,"paths":paths,
        "residents":[{"owner":"native","booking_blake2b_256":pin,"rows":[0,1,2,3]}]}});
    let mirrored = root.join("duplicate");
    fs::write(&mirrored, serde_json::to_vec(&document).unwrap()).unwrap();
    let key = DeliveryRun::inspect_site(&mirrored).unwrap()["inventory_blake2b_256"].as_str().unwrap().to_string();
    assert!(DeliveryRun::initialize_site_at(&mirrored, "native", &key, || Ok(90)).is_err());
    assert!(!root.join("duplicate.delivery-usage").exists());
    let other = root.join("other-site");
    let mut other_document = document.clone();
    other_document["site"] = json!("seat-a");
    fs::write(&other, serde_json::to_vec(&other_document).unwrap()).unwrap();
    DeliveryRun::initialize_site_at(&other, "seat-a", &key, || Ok(90)).unwrap();
    let remote = DeliveryRun::open_site(&other).unwrap();
    let mut trace = Measurement::default();
    trace.received = 17;
    remote.reserve_at(&h(11).to_string(), [11; 32], "provider", false, 70, || Ok(111)).unwrap().finish(trace, true, 112).unwrap();
    let windows = json!({"booking_blake2b_256":pin,"unix_ms":vec![(100,200);4],"common":document});
    let install = |v: &serde_json::Value| fs::write(booking::schedule(&file), serde_json::to_vec(v).unwrap()).unwrap();
    let mut bad = windows.clone();
    bad["common"]["shared"]["residents"][0]["rows"] = json!([0, 1, 1, 3]);
    install(&bad);
    assert!(booking::load(&file, &raw).is_err());
    let mut bad = windows.clone();
    bad["unix_ms"][0][1] = json!(199);
    install(&bad);
    assert!(booking::load(&file, &raw).is_err());
    install(&windows);
    assert_eq!(DeliveryRun::inspect_site(&file).unwrap()["inventory_blake2b_256"], key);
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
    let selected = Selected { original, execution: [1; 32], child: h(8) };
    retain_once(root, PIN, &selected.original.owner).unwrap();
    run.seal(&selected).unwrap();
    // Reopening a signed Job must still bind the material before any
    // selected execution exists. This path does not refresh elapsed windows.
    run.check_slot(&selected.original, false).unwrap();
    for n in 0..3 {
        let mut other = selected.original.clone();
        match n {
            0 => other.network = h(20),
            1 => other.class = h(21),
            _ => other.model = h(22),
        }
        assert!(run.check_slot(&other, false).is_err());
    }
    let producer = DeliveryRun::resume_selected(&file, h(7)).unwrap();
    assert!(producer.0.common.as_ref().unwrap().preflight_job(&job, 190).is_err());
    let charge = || producer.reserve_range_at(&job, selected.binding(), "provider", false, (Some(0), 70), || Ok(110));
    let mut sample = Measurement::default();
    sample.received = 37;
    charge().unwrap().finish(sample, true, 111).unwrap();
    assert!(charge().is_err());
    assert!(DeliveryRun::collect_sites(std::slice::from_ref(&file), None).is_err());
    let snapshot = DeliveryRun::collect_sites(&[other.clone(), file.clone()], None).unwrap();
    assert!(snapshot["axes"].as_array().unwrap().iter().any(|a| a["axis"] == json!({"link":"common"}) && a["bytes"] == "54"));
    assert_eq!(snapshot["rows"][0]["resident"]["offer"], h(7).to_string());
    assert_eq!(snapshot["rows"][0]["resident"]["span"], 1);
    assert_eq!(snapshot["rows"][0]["charged_attempts"], 1);
    assert_eq!(snapshot["rows"][0]["observed"][0]["forward_bytes"], "37");
    assert_eq!(snapshot["unexercised_rows"], 3);
    assert!(snapshot["payment_confirmed"].is_null());
    let paths = [file.clone(), other.clone()];
    let live = DeliveryRun::job_usage(&paths, &job).unwrap();
    assert_eq!(live["rows"][0]["resident"]["offer"], h(7).to_string());
    assert_eq!(live["rows"][0]["duty"]["job"], job);
    assert_eq!(live["rows"][4]["duty"]["site"], "seat-a");
    assert_eq!(live["attempts_charged"], 2);
    assert_eq!(live["attempts_unused"], 3);
    assert_eq!(live["charged_wire_allowance_bytes"], "160");
    // The return direction alone exceeds the original 10 bytes even
    // though the combined observation fits the gross 80-byte allowance.
    let upload = producer.reserve_range_at(&job, selected.binding(), "provider", true, (Some(0), 70), || Ok(120)).unwrap();
    let mut reply = Measurement::default();
    reply.sent = 20;
    reply.received = 11;
    assert!(upload.finish(reply, true, 121).is_err());
    let late = DeliveryRun::job_usage(&paths, &job).unwrap();
    assert_eq!(late["above_plan"], 1);
    assert_eq!(late["rows"][1]["failed_attempts"], 1);
    assert_eq!(late["rows"][1]["successful_calls"], 0);
    assert_eq!(late["attempts_charged"], 3);
    assert!(DeliveryRun::collect_sites(&[file.clone(), file.clone()], None).is_err());
    fs::rename(run.directory().join(Selected::name(h(7))), root.join("displaced")).unwrap();
    assert!(DeliveryRun::job_usage(&paths, &job).is_err());
    assert!(DeliveryRun::collect_sites(&[file, other], None).is_err());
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

#[test]
fn projecting_a_later_transfer_requires_the_pinned_plan_without_spending_or_initializing() {
    let holder = tempfile::tempdir().unwrap();
    let root = holder.path();
    let path = root.join(PLAN);
    let project = |bytes: &[u8], later: &[u64]| DeliveryRun::resident_delivery_room(root, bytes, h(3), 0, later);
    assert_eq!(project(&[], &[1]).unwrap(), None);
    write_plan(&path);
    let booking = fs::read(&path).unwrap();
    assert!(project(&booking, &[1]).is_err());
    assert!(!root.join(PIN).exists());
    let (run, _) = selected(root);
    let before = fs::read(run.directory().join("spent")).unwrap();
    assert_eq!(project(&booking, &[1]).unwrap(), Some(vec![]));
    assert!(project(&booking, &[0]).is_err());
    assert!(project(&booking, &[4, 4]).is_err());
    assert!(project(&booking, &[5, 4]).is_err());
    assert!(project(&booking, &(1..=17).collect::<Vec<_>>()).is_err());
    let mut changed = booking;
    changed.push(b' ');
    assert!(project(&changed, &[1]).is_err());
    assert_eq!(fs::read(run.directory().join("spent")).unwrap(), before);
}

#[test]
fn previous_unspent_turns_outside_the_forecast_still_share_the_resident_link() {
    let holder = tempfile::tempdir().unwrap();
    let path = holder.path().join(PLAN);
    write_plan(&path);
    let mut booking: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let prior = format!("{}/100", h(3));
    let current = format!("{}/0", h(3));
    for t in &mut booking["plan"]["transfers"].as_array_mut().unwrap()[2..] {
        t["job"] = json!(prior);
    }
    booking["plan"]["limits"][1]["resource"]["job"] = json!(prior);
    let bytes = serde_json::to_vec(&booking).unwrap();
    let windows = json!({"booking_blake2b_256":faster_hex::hex_string(&digest(&bytes)), "unix_ms":vec![(1,110);4]});
    fs::write(&path, &bytes).unwrap();
    fs::write(booking::schedule(&path), serde_json::to_vec(&windows).unwrap()).unwrap();
    let run = DeliveryRun::resident(holder.path(), true).unwrap().unwrap();
    let (_lock, data, _) = run.read_spent(|| Ok(97)).unwrap();
    // All four unpaid rows take ceil(320 * 8000 / 1_000_000) = 3 ms.
    // The current two alone would fit the final 2 ms before the tail.
    assert_eq!(run.remaining_until(&data, 97, Some(&current), None).unwrap(), 97);
    assert_eq!(run.remaining_until(&data, 98, Some(&current), None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn future_windows_recheck_every_lane_and_shared_deadline_at_one_meter_read() {
    let holder = tempfile::tempdir().unwrap();
    let path = holder.path().join(PLAN);
    write_plan(&path);
    let (mut plan, _, _) = booking::load(&path, &fs::read(&path).unwrap()).unwrap();
    // Keep two transfers for today's Job. The later Job has two more.
    let next = format!("{}/9", h(3));
    for transfer in &mut plan.transfers[2..] {
        transfer.job = next.clone();
        transfer.deadline_ms = 110;
    }
    let limit = plan.limits.iter_mut().find(|l| l.resource == Resource::Job(format!("producer/{}/0", h(3)))).unwrap();
    limit.resource = Resource::Job(next);
    let mut data = vec![0; PREFIX + plan.transfers.len() * SLOT];
    let project = |data: &[u8], at| super::projection::project(plan.clone(), data, at, h(3), 0, &[7, 9]);
    // Two 80-byte rows at 1Mbit/s fit 2 ms but not 1 ms on their common link.
    assert_eq!(project(&data, 98).unwrap(), vec![9]);
    assert!(project(&data, 99).is_err());
    assert!(project(&data, 100).unwrap().is_empty());
    data[PREFIX + 3 * SLOT] = 1;
    assert!(project(&data, 98).unwrap().is_empty());
    data[32..PREFIX].copy_from_slice(&99u64.to_le_bytes());
    assert!(project(&data, 98).is_err());
    data[PREFIX] = 1;
    assert!(project(&data, 100).is_err());
}
