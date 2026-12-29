//! RFC 0019 §6. Compare freshly verified local projections, never caller
//! supplied JSON. Node-local publication counters are not cross-peer clocks.
use super::*;
#[path = "peers/credits.rs"]
mod credits;
use kaspa_utils::networking::PeerId;

#[path = "claim_progress.rs"]
mod claim_progress;

struct Observer {
    id: PeerId,
    endpoint: String,
}

fn observer(id: &str, endpoint: &str) -> Result<Observer, CliError> {
    let id = id.parse::<PeerId>().map_err(|_| error("expected a P2P UUID for each reward reader"))?;
    let url = misaka_endpoints::wrpc_url(endpoint);
    let host = url.strip_prefix("wss://").or_else(|| url.strip_prefix("ws://")).unwrap_or_default();
    if id == PeerId::default()
        || host.is_empty()
        || host.starts_with('/')
        || host.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '?' | '#' | '\\'))
    {
        return Err(error("expected a nonempty peer and a public wRPC endpoint without credentials"));
    }
    Ok(Observer { id, endpoint: url })
}

fn observers(primary: Option<&str>, endpoint: Option<&str>, additional: &[String]) -> Result<[Observer; 3], CliError> {
    let [second, third] = additional else {
        return Err(error("specify exactly two additional reward peers"));
    };
    let parse = |s: &str| {
        let (id, endpoint) = s.split_once('=').ok_or_else(|| error("expected PEER=ENDPOINT"))?;
        observer(id, endpoint)
    };
    let peers = [observer(primary.unwrap_or_default(), endpoint.unwrap_or_default())?, parse(second)?, parse(third)?];
    for (i, peer) in peers.iter().enumerate() {
        if peers[..i].iter().any(|p| p.id == peer.id || p.endpoint == peer.endpoint) {
            return Err(error("reward comparison requires three distinct P2P identities and endpoints"));
        }
    }
    Ok(peers)
}

fn same(rows: [&Value; 3], fields: &[&str]) -> bool {
    fields.iter().all(|&k| !rows[0][k].is_null() && rows[1][k] == rows[0][k] && rows[2][k] == rows[0][k])
}

fn published(row: &Value) -> bool {
    ["importEpoch", "virtualGeneration"]
        .iter()
        .all(|&k| row[k].as_str().is_some_and(|s| s.parse::<u64>().is_ok_and(|n| n.to_string() == s)))
}

fn section(rows: [&Value; 3]) -> &'static str {
    if rows.iter().any(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty)) {
        "unobserved"
    } else if rows[0] == rows[1] && rows[0] == rows[2] {
        "sameObservation"
    } else {
        "differentObservation"
    }
}

// Applied only after each local projection has passed the publication
// checks. Keep the counters in the original individual reports.
fn without_local_counters(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.remove("importEpoch");
            map.remove("virtualGeneration");
            for value in map.values_mut() {
                without_local_counters(value);
            }
        }
        Value::Array(rows) => {
            for row in rows {
                without_local_counters(row);
            }
        }
        _ => (),
    }
}

fn compare_service(rows: [&Value; 3]) -> &'static str {
    if rows.iter().all(|s| s.is_null()) {
        return "notRequested";
    }
    if !same(rows, &["recipient"])
        || rows.iter().any(|s| {
            s["status"] != "observed" || !published(s) || !s["verifiedPayments"].as_array().is_some_and(|a| !a.is_empty())
        })
    {
        return "unobserved";
    }
    if !same(rows, &["selectedBlock", "selectedDaa", "nativePostStateRoot"]) {
        return "differentSnapshot";
    }
    let mut normalized = rows.map(Value::clone);
    for v in &mut normalized {
        without_local_counters(v);
    }
    section(normalized.each_ref())
}

// A matching local miss marker on three readers of the same outbox
// supplies no independent slot evidence. Compare only signed registrations
// whose selected bodies and intake index were actually available.
fn compare_attempts(rows: [&Value; 3]) -> &'static str {
    let observations = rows.map(|report| {
        let mut selected = Vec::new();
        for job in report["seriesJobs"].as_array()? {
            if !job["claim"].is_null() || job["registrationTxHash"].is_null() && job["status"] != "missRecorded" {
                continue;
            }
            let attempt = &job["certifiedAttempt"];
            let slot = &attempt["selectedSlot"];
            if slot["intakeObserved"] != true || attempt["parent"] != report["stateParent"]
                || attempt["stateRoot"] != report["innerStateRoot"] || attempt["parentDaa"] != report["stateParentDaa"]
                || attempt["registrationTxHash"] != job["registrationTxHash"] || job["assignmentReconciled"] != true
            {
                return None;
            }
            selected.push(json!({"index":job["index"],"attempt":attempt}));
        }
        Some(Value::Array(selected))
    });
    match &observations {
        [Some(a), Some(b), Some(c)] => section([a,b,c]),
        _ => "unobserved",
    }
}

// Full peer agreement at today's tip cannot replace observation of the
// deposits that existed at the first missed publication. The SDK checks
// each signed fee and the complete prefix before emitting this section.
fn cut_rows_complete(account: &Value, cases: &[Value], history: &Value) -> Option<()> {
    let lock = history.get("atLock");
    let miss = history.get("atMiss");
    let needs_lock = !account["locked"].is_null() && !account["failureSources"].is_null();
    if needs_lock != lock.is_some() || account["missed"].is_null() != miss.is_none() {
        return None;
    }
    if let Some(v) = lock {
        let deadline = cut_amount(&account["lockMs"])?.checked_sub(1)?;
        check_cut(&account["locked"], deadline, cases, v, history, true)?;
    }
    if let Some(v) = miss {
        let current = lock.unwrap_or(history);
        check_cut(&account["missed"], cut_amount(&account["publicationMs"])?, cases, v, current, false)?;
        if lock.is_some_and(|l| l["block"] == v["block"] && l != v) {
            return None;
        }
    }
    Some(())
}

fn cut_amount(v: &Value) -> Option<u64> {
    let s = v.as_str()?;
    s.parse::<u64>().ok().filter(|n| n.to_string() == s)
}

fn check_cut(point: &Value, deadline: u64, cases: &[Value], cut: &Value, history: &Value, lock: bool) -> Option<()> {
    let block = point["block"].as_str()?;
    let number = cut_amount;
    let at = number(&point["ms"])?;
    let rows = cut["visibleSources"].as_array()?;
    if at <= deadline || cut["block"] != block || cut["sourceCount"] != rows.len().to_string()
        || lock && rows.len() != cases.len() {
        return None;
    }
    let through = |id: &Value, ms: &Value| {
        let t = number(ms)?;
        let same = id.as_str()? == block;
        if same && t != at || t > deadline && t < at {
            return None;
        }
        Some(same || t <= deadline)
    };
    let current = history["visibleSources"].as_array()?;
    if current.len() != cases.len() {
        return None;
    }
    let mut rows = rows.iter();
    let columns = ["paidSompi", "queuedSompi", "heldSompi", "reservedSompi"];
    let mut totals = [0u128; 4];
    for (case, now) in cases.iter().zip(current) {
        let started = through(&case["firstBlock"], &case["firstMs"])?;
        let delivered = through(&case["lastBlock"], &case["lastMs"])?;
        let end = &case["outcome"];
        let closed = !end.is_null() && through(&end["block"], &end["ms"])?;
        if now["source"] != case["source"] || closed && !delivered || delivered && !started || lock && !closed {
            return None;
        }
        if !started {
            continue;
        }
        let row = rows.next()?;
        let parts = row["partCount"].as_u64()?;
        let n = case["partCount"].as_u64()?;
        // Later physical drains can change paid/queued at L, never
        // the already released account or any of its provider shares.
        if lock && row.get("balanceId") != case.get("balanceId") {
            return None;
        }
        if row["source"] != case["source"] || parts == 0 || parts > n || (parts == n) != delivered {
            return None;
        }
        let paid = number(&row["paidSompi"])?;
        let due = paid.checked_add(number(&row["queuedSompi"])?)?;
        let actual = number(&now["paidSompi"])?;
        let held = number(&row["heldSompi"])?;
        let storage = number(&row["reservedSompi"])?;
        if paid > actual || due == 0 || due > actual.checked_add(number(&now["queuedSompi"])?)? {
            return None;
        }
        if closed {
            if held != 0 || storage != number(&end["reservedSompi"])? || due != actual.checked_add(number(&now["queuedSompi"])?)? {
                return None;
            }
        } else {
            let delivery = number(&case["deliverySompi"])?;
            if held == 0 || storage != 0 || due > delivery || (due == delivery) != delivered {
                return None;
            }
        }
        let mut balance = number(&case["burnSompi"])?;
        for (key,total) in columns.iter().zip(&mut totals) {
            let v = number(&row[*key])?;
            balance = balance.checked_add(v)?;
            *total = total.checked_add(u128::from(v))?;
        }
        if balance != number(&case["depositSompi"])? {
            return None;
        }
    }
    (rows.next().is_none() && columns.iter().zip(totals).all(|(key,total)|cut[*key]==total.to_string())).then_some(())
}

// Only a complete original order can bind pending sources and deposits
// together. The open-first order is intentionally different from it.
fn funding_complete(account: &Value) -> Option<()> {
    let inventory = &account["failureSources"];
    let order = &inventory["fundingAtCut"];
    let rows = order["rows"].as_array()?;
    let n = cut_amount(&inventory["sourceCount"])?;
    if n == 0 || n > 32 || n != rows.len() as u64 {
        return None;
    }
    let filings = &account["publication"]["filings"];
    let mut used = std::collections::BTreeSet::new();
    if !filings.is_null() {
        for case in filings["cases"].as_array()? {
            if !used.insert(case["source"].as_str()?) {
                return None;
            }
        }
    }
    let booked = used.len() as u64;
    let mut early = std::collections::BTreeSet::new();
    if account["missed"].is_null() {
        early.clone_from(&used);
    } else if booked > 0 {
        for row in filings["totals"]["history"]["atMiss"]["visibleSources"].as_array()? {
            let source = row["source"].as_str()?;
            if !used.contains(source) || !early.insert(source) {
                return None;
            }
        }
    }
    let mut pending = inventory["sources"].as_array()?.iter();
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        let id = row["source"].as_str()?;
        let status = if early.contains(id) {
            "deposited"
        } else if used.contains(id) {
            "laterDeposit"
        } else {
            if pending.next()?["source"] != id {
                return None;
            }
            "pending"
        };
        if id.is_empty() || !seen.insert(id) || row["status"] != status {
            return None;
        }
    }
    (pending.next().is_none() && used.is_subset(&seen)
        && cut_amount(&inventory["bookedCount"])? == booked
        && cut_amount(&inventory["pendingCount"])? == n.checked_sub(booked)?
        && cut_amount(&order["deposited"])? == early.len() as u64
        && cut_amount(&order["laterDeposits"])? == booked.checked_sub(early.len() as u64)?).then_some(())
}

// Only the transport copy loses the per-node publication checksum.
// Keep the ordered receipt IDs and the digest of the entire native batch.
fn full_batch(account:&Value,h:&Value)->Option<()> {
    let inventory=&account["failureSources"];
    let order=&inventory["fundingAtCut"];
    if inventory.is_null() || order["deposited"]=="0" {
        return (h.get("failureBatch").is_none() && h.get("bookedServices").is_none()).then_some(());
    }
    let (batch,entries)=if order["deposited"]!=inventory["sourceCount"] {
        let b=&h["bookedServices"];
        if h.get("failureBatch").is_some() || b["signedCount"]!=inventory["sourceCount"] || b["sourceCount"]!=order["deposited"] {
            return None;
        }
        (b,"entries")
    } else {
        if h.get("bookedServices").is_some() {return None;}
        (&h["failureBatch"],"receipts")
    };
    let receipts=batch[entries].as_array()?;
    let grants=order["rows"].as_array()?.iter().filter(|g|g["status"]=="deposited");
    let mut seen=std::collections::BTreeSet::new();
    (batch.get("summary").is_none() && batch["digest"].is_string()
        && batch["block"].is_string() && batch["block"]==inventory["fixed"]["block"]
        && !receipts.is_empty() && receipts.len() as u64==cut_amount(&order["deposited"])?
        && receipts.iter().map(|r|&r["source"]).eq(grants.map(|g|&g["source"]))
        && receipts.iter().all(|r|r["id"].as_str().is_some_and(|id|!id.is_empty()&&seen.insert(id.to_owned())))).then_some(())
}

fn fee_histories(account:&Value)->bool {
    let ordinary=&account["ordinaryHistory"];
    let material=&account["materialHistory"];
    let checked=|v:&Value| v.get("virtualGeneration").is_none()&&v.get("importEpoch").is_none();
    (if account["ordinaryBasis"].is_null(){ordinary.is_null()}else{
        checked(ordinary)&&ordinary["basis"].is_string()&&ordinary["basis"]==account["ordinaryBasis"]["id"]
            && ordinary["counts"]==account["ordinaryBasis"]["counts"]
    }) && (if account["materialBasis"].is_null(){material.is_null()}else{
        checked(material)&&material["basis"]==account["materialBasis"]
            && material["paidSompi"]==account["paidSompi"]&&material["count"]==account["chargeCount"]
    })
}

// "complete" on the material account covers coordinates and their fees
// only. The docket, recovery journal and original funding each have their
// own display bound. A legacy aggregate cannot confirm source attribution.
fn court_rows_complete(account: &Value) -> bool {
    fn all(view: &Value, count: &str, rows: &str) -> bool {
        view[rows].as_array().is_some_and(|list| view[count] == list.len().to_string())
    }
    let failure_due = !account["missed"].is_null()
        || account["inconclusiveCount"].as_str().is_some_and(|n| n != "0");
    if account["complete"] != true || !fee_histories(account)
        || failure_due && account["failureSources"].is_null()
        || !account["recoveries"].is_null() && (!all(&account["recoveries"], "count", "entries") || credits::reporter(&account["recoveries"]).is_none())
        || !account["failureSources"].is_null()
            && (funding_complete(account).is_none() || !all(&account["failureSources"], "pendingCount", "sources")
                || !account["locked"].is_null() && account["locked"] == account["failureSources"]["fixed"]
                    && (account["failureSources"]["pendingAtCut"] != account["inconclusiveCount"]
                        || account["failureSources"]["nativeFeesAfterCutSompi"] != "0")
                || account["failureSources"]["pendingAtCut"].as_str()
                    .is_none_or(|s| s.parse::<u64>().ok().is_none_or(|n| n.to_string() != s)))
    {
        return false;
    }
    if account["publication"].is_null() {
        return true;
    }
    let f = &account["publication"]["filings"];
    if !all(f, "caseCount", "cases") {
        return false;
    }
    let Some(cases) = f["cases"].as_array() else { return false };
    if cases.is_empty() {
        return true;
    }
    let history = &f["totals"]["history"];
    let Some(sources) = history["visibleSources"].as_array() else { return false };
    f["totals"]["settlement"] == "selectedHistory"
        && history["sourceCount"] == f["caseCount"]
        && history.get("importEpoch").is_none() && history.get("virtualGeneration").is_none()
        && sources.len() == cases.len()
        && cut_rows_complete(account, cases, history).is_some()
        && full_batch(account,history).is_some()
        && account["failureSources"].is_null() == (history.get("atMiss").is_none() && history.get("atLock").is_none())
        && credits::complete(cases,sources,history).is_some()
        && cases.iter().zip(sources).all(|(case, line)| {
            case["source"].is_string() && line["source"] == case["source"]
                && (case["outcome"].is_null() || all(&case["outcome"], "providerCount", "providers"))
        })
}

// Compare each Claim independently. Equal prefixes and totals still leave
// undisplayed coordinates unknown. A legacy peer cannot supply a zero row.
fn court_supply(rows: [&Value; 3]) -> Vec<Value> {
    fn selected<'a>(report: &'a Value, claim: &str) -> Option<&'a Value> {
        let mut jobs = report["seriesJobs"].as_array()?.iter().filter(|j| j["claim"] == claim);
        let job = jobs.next()?;
        let mut claims = report["claims"].as_array()?.iter().filter(|r| r["claim"] == claim);
        let row = claims.next()?;
        let duty = &job["claimDuties"];
        let account = &duty["courtV3"];
        if jobs.next().is_some() || claims.next().is_some()
            || duty["stateParent"] != report["stateParent"] || duty["stateRoot"] != report["stateRoot"]
            || duty["stateDaa"] != report["stateParentDaa"] || duty["claim"] != claim || account["claim"] != claim
            || !job["originalBlock"].is_string() || duty["originalBlock"] != job["originalBlock"]
            || account["original"]["block"] != job["originalBlock"] || row["originalBlock"] != job["originalBlock"]
            || !job["reservation"].is_string() || duty["reservation"] != job["reservation"]
            || account["reservation"] != job["reservation"] || !account["work"].is_string()
            || account["work"] != row["gc2Execution"]["workKey"] || !account["complete"].is_boolean()
        {
            return None;
        }
        Some(account)
    }
    let claims: std::collections::BTreeSet<_> = rows.into_iter()
        .flat_map(|r| r["seriesJobs"].as_array().into_iter().flatten())
        .filter_map(|job| job["claim"].as_str()).collect();
    claims.into_iter().map(|claim| {
        let status = match rows.map(|report| selected(report, claim)) {
            [Some(a), Some(b), Some(c)] if a != b || a != c => "differentObservation",
            [Some(a), Some(_), Some(_)] if court_rows_complete(a) => "sameObservation",
            [Some(_), Some(_), Some(_)] => "sameVisibleRowsAndTotals",
            _ => "unobserved",
        };
        json!({"claim":claim,"status":status})
    }).collect()
}

// These counters are local to one operator. Drop them only in a copy
// after checking the exact report which supplied the historical amounts.
fn normalize_history(job: &mut Value, report: &Value) {
    let claim = job["claim"].clone();
    let pinned=|h:&Value|published(h) && h["claim"] == claim
        && [("importEpoch","importEpoch"), ("virtualGeneration","virtualGeneration"), ("genesis","genesis"),
            ("tip","sink"), ("parent","stateParent"), ("parentDaa","stateParentDaa"), ("committedRoot","stateRoot")]
            .iter().all(|&(observed, expected)| !h[observed].is_null() && h[observed] == report[expected]);
    for path in ["/claimDuties/courtV3/recoveries/reporterHistory","/claimDuties/courtV3/ordinaryHistory","/claimDuties/courtV3/materialHistory"] {
        if let Some(h)=job.pointer_mut(path) && pinned(h) {
            without_local_counters(h);
        }
    }
    let Some(f) = job.pointer_mut("/claimDuties/courtV3/publication/filings") else { return };
    let item = &f["totals"]["history"];
    if f["totals"]["settlement"] == "selectedHistory" && pinned(item) && item["sourceCount"] == f["caseCount"] {
        let field=if item.get("bookedServices").is_some() {"bookedServices"} else {"failureBatch"};
        if let Some(batch)=item.get(field) {
            let Some(summary)=misaka_palw_sdk::resident_job::court_failure_display_v3(item) else {return};
            if batch["summary"]!=summary {return;}
            if let Some(fields)=f["totals"]["history"][field].as_object_mut() {fields.remove("summary");}
        }
        without_local_counters(&mut f["totals"]["history"]);
    }
}

fn compare(rows: [&Value; 3]) -> Value {
    let scope = "verifiedSeriesObservationsOnly";
    let wait = |status: &str| json!({"scope":scope,"status":status,"resumeCondition":"repeat-three-pinned-reads"});
    if rows.iter().any(|r| !published(r) || r["profileChecked"] != true) {
        return wait("publicationUnavailable");
    }
    if !same(
        rows,
        &[
            "genesis",
            "seriesManifest",
            "activeInputProfile",
            "sink",
            "stateParent",
            "stateParentDaa",
            "stateRoot",
            "innerStateRoot",
        ],
    ) || rows[1..].iter().any(|r| r["isolatedGc2Profile"] != rows[0]["isolatedGc2Profile"])
    {
        return wait("differentSnapshot");
    }
    // Opening the decoder consumes local resources. Preserve this result
    // in each original report, outside the cross-peer ledger comparison.
    let comparable = rows.map(|row| {
        let mut copy = json!({"seriesJobs":row["seriesJobs"],"claims":row["claims"],"stateParent":row["stateParent"],
            "stateParentDaa":row["stateParentDaa"],"innerStateRoot":row["innerStateRoot"],"stateRoot":row["stateRoot"]});
        // Local transport outcomes may advance between peer reads. Each
        // report retains its own copy, independently of selected consensus.
        for job in copy["seriesJobs"].as_array_mut().into_iter().flatten() {
            if let Some(fields) = job.as_object_mut() { fields.remove("localDispatch"); }
            normalize_history(job, row);
        }
        for (key,path) in [("seriesJobs","/certifiedAttempt/selectedSlot/executionContract"),("claims","/gc2Execution/executionContract")] {
            for item in copy[key].as_array_mut().into_iter().flatten() {
                if let Some(c) = item.pointer_mut(path).and_then(Value::as_object_mut) {
                    c.remove("nativeReopen");
                }
            }
        }
        copy
    });
    let ledger = comparable.each_ref();
    let mut jobs = ledger.map(|r| r["seriesJobs"].clone());
    for list in &mut jobs {
        // Service milestones may be from a later selected payment block.
        // Only compare those in the independent UTXO section.
        for job in list.as_array_mut().into_iter().flatten() {
            if let Some(m) = job["milestones"].as_object_mut() {
                m.remove("service");
            }
        }
    }
    let observations = |field: &str| {
        let values = ledger.map(|r| {
            let values: Vec<_> = r["claims"]
                .as_array()?
                .iter()
                .map(|claim| {
                    let observation = &claim["gc2Execution"][field];
                    observation.is_object().then(|| json!({"claim":claim["claim"],"observation":observation}))
                })
                .collect::<Option<_>>()?;
            Some(Value::Array(values))
        });
        match &values {
            [Some(a), Some(b), Some(c)] => section([a, b, c]),
            _ => "unobserved",
        }
    };
    let target = if rows.iter().all(|r| r["targetConfigured"] == false) {
        "notRequested"
    } else if !same(rows, &["targetIdentity"]) {
        "unobserved"
    } else {
        section(rows.map(|r| &r["target"]))
    };
    json!({"scope":scope,"status":"sameSnapshot","modelRegistry":observations("registryAtParent"),
        "executionContracts":observations("executionContract"),"certifiedAttempts":compare_attempts(ledger),
        "jobsAndDuties":section(jobs.each_ref()),"courtSupply":court_supply(ledger),
        "claimProgress":claim_progress::by_claim(rows),
        "claimsAndRewards":section(ledger.map(|r| &r["claims"])),"followOnTarget":target,
        "servicePayments":compare_service(rows.map(|r| &r["serviceIncome"]))})
}

pub(in crate::paid_submission::miner_series) async fn inspect(
    ctx: &Ctx,
    series: &Series,
    manifest_path: &Path,
    manifest: Hash64,
    manifest_sha256: &str,
    outbox: &Path,
    checkpoint: PaidCheckpointPin,
    primary: Option<&str>,
    additional: &[String],
    recipient: Option<Hash64>,
    successors: &[String],
) -> CliResult {
    if additional.is_empty() {
        let report = inspect_one(
            ctx,
            series,
            manifest_path,
            manifest,
            manifest_sha256,
            outbox,
            checkpoint,
            primary,
            recipient,
            successors,
        )
        .await?;
        println!("{report}");
        return Ok(());
    }
    let peers = observers(primary, ctx.rpc.as_deref(), additional)?;
    let read = |i: usize| {
        let peer = &peers[i];
        let mut local = (*ctx).clone();
        local.rpc = Some(peer.endpoint.clone());
        let id = peer.id.to_string();
        Box::pin(async move {
            let mut report = inspect_one(
                &local,
                series,
                manifest_path,
                manifest,
                manifest_sha256,
                outbox,
                checkpoint,
                Some(&id),
                recipient,
                successors,
            )
            .await
            .map_err(|mut cause| {
                cause.msg = format!("reward observer {id}: {}", cause.msg);
                cause
            })?;
            report["observerPeer"] = json!(id);
            Ok::<_, CliError>(report)
        })
    };
    let (a, b, c) = tokio::join!(read(0), read(1), read(2));
    let reports = [a?, b?, c?];
    let comparison = compare(reports.each_ref());
    let result = json!({"kind":"paid-series-three-peer-v1","readOnly":true,"spendingAuthorized":false,
        "manifestSha256":manifest_sha256,"checkpoint":checkpoint.hash,"comparison":comparison,"observers":reports,
        "observationScope":{"pinnedRpcPeers":reports.len(),"independentNodeCount":null,"activeWatcherCount":null,
            "selectedVerifierCount":null,"quorumReached":null}});
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_readers_require_distinct_identities_and_explicit_targets() {
        let a = "00000000-0000-4000-8000-000000000001";
        let b = "00000000-0000-4000-8000-000000000002";
        let c = "00000000-0000-4000-8000-000000000003";
        let check = |x: &str, y: &str| observers(Some(a), Some("a:1"), &[x.into(), y.into()]).is_ok();
        let second = format!("{b}=b:2");
        assert!(check(&second, &format!("{c}=wss://c:3/rpc")));
        for invalid in [
            format!("{a}=c:3"),
            format!("{b}=c:3"),
            format!("{c}=ws://a:1"),
            format!("{c}=wss://secret@c:3"),
            format!("{c}="),
            format!("{c}=https://c:3"),
        ] {
            assert!(!check(&second, &invalid));
        }
        assert!(observers(Some(a), Some("a:1"), &[second]).is_err());
    }

    fn report(n: u64) -> Value {
        json!({"profileChecked":true,"importEpoch":n.to_string(),"virtualGeneration":(n+5).to_string(),
            "genesis":"g","sink":"tip","seriesManifest":"m","activeInputProfile":"p",
            "stateParent":"parent","stateParentDaa":"9007199254740994","stateRoot":"a","innerStateRoot":"b",
            "seriesJobs":[{"index":0,"claim":"c","milestones":{"duty":{"work":"w"},"service":{"importEpoch":n.to_string()}}}],
            "claims":[{"claim":"c","gc2Execution":{"registryAtParent":{"stopped":false}}}],
            "serviceIncome":{"recipient":"r","status":"observed","selectedBlock":"later","selectedDaa":"9007199254740996",
                "nativePostStateRoot":"u","importEpoch":n.to_string(),"virtualGeneration":(n+7).to_string(),
                "verifiedPayments":[{"incomeId":"i","sourceLive":true,"importEpoch":n.to_string()}]}})
    }

    #[test]
    fn local_submission_changes_do_not_turn_three_ledger_reads_into_votes() {
        let mut c = report(3);
        let expected = compare([&report(1),&report(2),&c]);
        c["seriesJobs"][0]["localDispatch"] = json!({"currentAttempt":{"outcome":"Reserved"}});
        assert_eq!(compare([&report(1),&report(2),&c]), expected);
    }

    #[test]
    fn equal_material_prefixes_do_not_confirm_hidden_duties_or_a_withdrawn_original() {
        let mut a = report(1);
        let mut b = report(2);
        let mut c = report(3);
        let key = "/seriesJobs/0/claimDuties/courtV3";
        for r in [&mut a, &mut b, &mut c] {
            r["seriesJobs"][0]["reservation"] = json!("reservation");
            r["seriesJobs"][0]["originalBlock"] = json!("original");
            r["claims"][0]["originalBlock"] = json!("original");
            r["claims"][0]["gc2Execution"]["workKey"] = json!("work");
            r["seriesJobs"][0]["claimDuties"] = json!({"stateParent":"parent","stateDaa":"9007199254740994",
                "stateRoot":"a","claim":"c","reservation":"reservation","originalBlock":"original",
                "courtV3":{"claim":"c","work":"work","reservation":"reservation","original":{"block":"original"},
                    "paidSompi":"9007199254740993","complete":false}});
        }
        let status = |other: &Value| compare([&a, &b, other])["courtSupply"][0]["status"].clone();
        assert_eq!(status(&c), "sameVisibleRowsAndTotals");
        c.pointer_mut(key).unwrap()["paidSompi"] = json!("9007199254740992");
        assert_eq!(status(&c), "differentObservation");
        c["seriesJobs"][0]["claimDuties"]["stateRoot"] = json!("previous");
        assert_eq!(status(&c), "unobserved");
        c["seriesJobs"][0]["claimDuties"] = Value::Null;
        assert_eq!(status(&c), "unobserved");
        a.pointer_mut(key).unwrap()["complete"] = json!(true);
        assert_eq!(court_supply([&a, &a, &a])[0]["status"], "sameObservation");
        let with_cash = |n: u64| {
            let mut row = a.clone();
            row["importEpoch"] = json!(n.to_string());
            row["virtualGeneration"] = json!((n+5).to_string());
            row.pointer_mut(key).unwrap()["publication"] = json!({"filings":{"caseCount":"1","totals":{
                "settlement":"selectedHistory","history":{"sourceCount":"1","claim":"c","genesis":"g",
                    "tip":"tip","parent":"parent","committedRoot":"a","parentDaa":"9007199254740994",
                    "importEpoch":n.to_string(),"virtualGeneration":(n+5).to_string(),"paidSompi":"2","queuedSompi":"3"}}}});
            row
        };
        let mut third = with_cash(3);
        let joined = |r: &Value| compare([&with_cash(1), &with_cash(2), r])["courtSupply"][0]["status"].clone();
        assert_eq!(joined(&third), "sameVisibleRowsAndTotals");
        let cash = format!("{key}/publication/filings/totals/history");
        third.pointer_mut(&cash).unwrap()["virtualGeneration"] = json!("9");
        assert_eq!(joined(&third), "differentObservation");
        third.pointer_mut(&cash).unwrap()["virtualGeneration"] = json!("8");
        third.pointer_mut(&cash).unwrap()["queuedSompi"] = json!("2");
        third.pointer_mut(&cash).unwrap()["paidSompi"] = json!("3");
        assert_eq!(joined(&third), "differentObservation");
        a["claims"][0]["originalBlock"] = Value::Null;
        assert_eq!(court_supply([&a, &a, &a])[0]["status"], "unobserved");
    }

    #[test]
    fn three_equal_finder_totals_need_local_publication_checks_and_exact_tranches() {
        let report=json!({"importEpoch":"4","virtualGeneration":"3","genesis":"g","sink":"s","stateParent":"p","stateParentDaa":"7","stateRoot":"r"});
        let mut job=json!({"claim":"c","claimDuties":{"courtV3":{"complete":true,"recoveries":{
            "count":"1","entries":[{}],"totals":{"awarded":"8","unqueued":"1","paid":"3","queued":"2","unconfirmed":"2"},
            "reporterHistory":{"importEpoch":"4","virtualGeneration":"3","genesis":"g","tip":"s","parent":"p","parentDaa":"7",
             "committedRoot":"r","claim":"c","basis":"11".repeat(64),"history":"12".repeat(64),"fundedSompi":"8",
             "redeemedSompi":"7","tranches":"2","paidSompi":"5","queuedSompi":"2"}
        }}}});
        let mut old=report.clone();
        old["importEpoch"]=json!("5");
        normalize_history(&mut job,&old);
        assert!(!court_rows_complete(&job["claimDuties"]["courtV3"]));
        normalize_history(&mut job,&report);
        let record=&mut job["claimDuties"]["courtV3"];
        assert!(court_rows_complete(record));
        for (name,v) in [("fundedSompi","9"),("tranches","1"),("paidSompi","6"),("redeemedSompi","5")] {
            let mut changed=record.clone();
            changed["recoveries"]["reporterHistory"][name]=json!(v);
            assert!(!court_rows_complete(&changed));
        }
    }

    #[test]
    fn mixed_sources_require_the_original_deposits_in_order_and_exclude_later_grants() {
        let account=json!({"failureSources":{"fixed":{"block":"b"},"sourceCount":"4",
            "fundingAtCut":{"deposited":"2","rows":[{"status":"pending","source":"n"},{"status":"deposited","source":"d"},
            {"status":"laterDeposit","source":"x"},{"status":"deposited","source":"a"}]}}});
        let mut history=json!({"bookedServices":{"block":"b","digest":"f","signedCount":"4","sourceCount":"2",
            "entries":[{"source":"d","id":"1"},{"source":"a","id":"2"}]}});
        assert!(full_batch(&account,&history).is_some());
        for value in ["n","x","d"] {
            let mut stale=history.clone();
            stale["bookedServices"]["entries"][1]["source"]=json!(value);
            assert!(full_batch(&account,&stale).is_none());
        }
        history["failureBatch"]=json!({});
        assert!(full_batch(&account,&history).is_none());
        assert!(full_batch(&account,&json!({})).is_none());
    }

    #[test]
    fn comparison_drops_only_checked_local_counters_and_keeps_failure_receipts(){
        let h=|n:u8|format!("{n:02x}").repeat(64);
        let prepare=|n:u64,stale:bool|{
            let report=json!({"importEpoch":n.to_string(),"virtualGeneration":"9","genesis":h(1),"sink":h(2),"stateParent":h(4),"stateParentDaa":"11","stateRoot":h(3)});
            let pins=json!({"importEpoch":n.to_string(),"virtualGeneration":"9","genesis":h(1),"tip":h(2),"parent":h(4),"parentDaa":"11","committedRoot":h(3),"claim":h(10)});
            let mut history=pins.clone();
            history["inventory"]=json!({"missed":h(91)});
            history["sourceCount"]=json!("1");
            history["atMiss"]=json!({"block":h(61),"sourceCount":"1","paidSompi":"0","queuedSompi":"6"});
            history["failureBatch"]=json!({"block":h(61),"digest":h(92),"receipts":[{"source":h(53),"id":h(93)}]});
            let checksum=misaka_palw_sdk::resident_job::court_failure_display_v3(&history).unwrap();
            history["failureBatch"]["summary"]=json!(checksum);
            if stale {history["failureBatch"]["receipts"][0]["id"]=json!(h(94));}
            let mut job=json!({"claim":h(10),"claimDuties":{"courtV3":{"ordinaryHistory":pins,"materialHistory":pins,
                "publication":{"filings":{"caseCount":"1","totals":{"settlement":"selectedHistory","history":history}}}}}});
            normalize_history(&mut job,&report);
            job["claimDuties"]["courtV3"].clone()
        };
        let a=prepare(5,false);
        assert_eq!(a,prepare(6,false));
        let read=|v:&Value|v["publication"]["filings"]["totals"]["history"].clone();
        assert_eq!(read(&a)["failureBatch"]["receipts"][0]["id"],h(93));
        assert!(read(&a)["failureBatch"].get("summary").is_none());
        assert!(published(&read(&prepare(6,true))));
    }

    #[test]
    fn matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries() {
        let mut a = json!({"complete":true,"missed":{"block":"m","ms":"11"},"publicationMs":"10","publication":{"filings":{
            "caseCount":"1","cases":[{"source":"s","partCount":1,"totalParts":1,"burnSompi":"1","refundTo":"p","firstBlock":"a","deliverySompi":"3",
                "depositSompi":"6","heldSompi":"0","firstMs":"1","lastMs":"1","lastBlock":"a",
                "failureBalance":{"atCut":{"partCount":1,"creditsSompi":"3","heldSompi":"2","reservedSompi":"0"},"subsequentCreditsSompi":"1"},
                "outcome":{"providerCount":"1","block":"d","ms":"11","measuredUnits":"0","reservedSompi":"1",
                    "billing":{"minimumSompi":"1","storageBytes":"2","storedBytes":"2","verificationUnits":"1",
                        "unusedDeliverySompi":"0","unusedAdjudicationSompi":"1","unusedStorageSompi":"0","extraUnits":"0"},
                    "providers":[{"actor":"r","reservedBytes":"2","reservedSompi":"1"}],"refundSompi":"1","adjudicationSompi":"0"}}],
            "totals":{"settlement":"selectedHistory","history":{"sourceCount":"1","paidSompi":"3","queuedSompi":"1",
                "atMiss":{"block":"m","sourceCount":"1","paidSompi":"0","queuedSompi":"3","heldSompi":"2","reservedSompi":"0",
                    "visibleSources":[{"source":"s","partCount":1,"paidSompi":"0","queuedSompi":"3","heldSompi":"2","reservedSompi":"0"}]},
                "serviceCredits":{"count":"2","delivery":{"paidSompi":"3","queuedSompi":"0"},
                    "adjudication":{"paidSompi":"0","queuedSompi":"0"},"refund":{"paidSompi":"0","queuedSompi":"1"},
                    "rows":[{"source":"s","recipient":"r","block":"a","purpose":"delivery","partIndex":0,"amountSompi":"3",
                        "drain":{"block":"b","transactionId":"t","outputIndex":0,"valueSompi":"9"}},
                        {"source":"s","recipient":"p","block":"d","purpose":"refund","partIndex":null,"amountSompi":"1","drain":null}]},
                "visibleSources":[{"source":"s","paidSompi":"3","queuedSompi":"1"}]}}
        }},"recoveries":{"count":"1","totals":{"awarded":"0"},"entries":[{}]},"failureSources":{"pendingCount":"0","pendingAtCut":"1","sources":[],
            "sourceCount":"1","bookedCount":"1","fundingAtCut":{"deposited":"1","laterDeposits":"0",
                "rows":[{"source":"s","status":"deposited"}]}}});
        let f = &mut a["publication"]["filings"];
        f["totals"]["history"]["inventory"]=json!({"current":"09".repeat(64),"missed":"10".repeat(64),"locked":null});
        f["cases"][0]["balanceId"]=json!("07".repeat(64));
        f["cases"][0]["failureBalance"]["atCut"]["balanceId"]=json!("08".repeat(64));
        f["totals"]["history"]["visibleSources"][0]["balanceId"]=json!("07".repeat(64));
        f["totals"]["history"]["atMiss"]["visibleSources"][0]["balanceId"]=json!("08".repeat(64));
        f["cases"][0]["depositId"]=json!("01".repeat(64));
        f["cases"][0]["outcome"]["releaseId"]=json!("02".repeat(64));
        f["cases"][0]["outcome"]["providers"][0]["reserveId"]=json!("03".repeat(64));
        let rows = &mut f["totals"]["history"]["serviceCredits"]["rows"];
        for i in 0..2 {
            rows[i]["depositId"]=json!("01".repeat(64));
            rows[i]["creditId"]=json!(if i==0 {"04".repeat(64)} else {"05".repeat(64)});
        }
        assert!(!court_rows_complete(&a));
        a["failureSources"]["fixed"]=json!({"block":"m","ms":"11"});
        a["publication"]["filings"]["totals"]["history"]["failureBatch"]=json!({"block":"m","digest":"11".repeat(64),
            "receipts":[{"source":"s","id":"12".repeat(64)}]});
        assert!(court_rows_complete(&a));
        for (path, value) in [
            ("/publication/filings/totals/history/paidSompi",json!("4")),
            ("/publication/filings/totals/history/queuedSompi",json!("0")),
            ("/publication/filings/cases/0/heldSompi",json!("1")),
            ("/publication/filings/totals/history/failureBatch/receipts/0/source",json!("other")),
            ("/publication/filings/totals/history/failureBatch/block",json!("later")),
            ("/publication/filings/totals/history/inventory", Value::Null),
            ("/publication/filings/totals/history/inventory/missed", Value::Null),
            ("/publication/filings/totals/history/inventory/locked", json!("09".repeat(64))),
            ("/publication/filings/totals/history/visibleSources/0/balanceId", json!("08".repeat(64))),
            ("/publication/filings/totals/history/atMiss/visibleSources/0/balanceId", json!("07".repeat(64))),
            ("/publication/filings/cases/0/failureBalance/atCut/balanceId", Value::Null),
            ("/publication/filings/totals/history/serviceCredits/rows/1/depositId", json!("06".repeat(64))),
            ("/publication/filings/totals/history/serviceCredits/rows/1/creditId", json!("04".repeat(64))),
            ("/publication/filings/cases/0/outcome/providers/0/reserveId", json!("05".repeat(64))),
            ("/publication/filings/cases/0/outcome/releaseId", Value::Null),
            ("/publication/filings/caseCount",json!("2")),
            ("/publication/filings/totals/history/serviceCredits",Value::Null),
            ("/publication/filings/totals/history/serviceCredits/count",json!("1")),
            ("/publication/filings/totals/history/serviceCredits/rows/0/drain/outputIndex",Value::Null),
            ("/publication/filings/totals/history/serviceCredits/rows/0/drain/valueSompi",json!("2")),
            ("/publication/filings/cases/0/failureBalance/atCut",Value::Null),
            ("/publication/filings/cases/0/failureBalance/subsequentCreditsSompi",json!("0")),
            ("/publication/filings/cases/0/outcome/providerCount",json!("2")),
            ("/publication/filings/cases/0/outcome/providers/0/reservedBytes",json!("1")),
            ("/publication/filings/cases/0/outcome/billing",Value::Null),
            ("/publication/filings/cases/0/outcome/billing/unusedStorageSompi",json!("1")),
            ("/publication/filings/cases/0/outcome/billing/extraUnits",json!("1")),
            ("/publication/filings/totals/history/visibleSources/0/source",json!("other")),
            ("/publication/filings/totals/history/visibleSources",Value::Null),
            ("/recoveries/count",json!("2")),
            ("/failureSources/fundingAtCut",Value::Null),
            ("/failureSources/fundingAtCut/rows/0/status",json!("laterDeposit")),
            ("/failureSources/fundingAtCut/laterDeposits",json!("1")),
            ("/failureSources/pendingCount",json!("1")),
            ("/failureSources/pendingAtCut",Value::Null),
            ("/failureSources/pendingAtCut",json!("01")),
        ] {
            let mut truncated = a.clone();
            *truncated.pointer_mut(path).unwrap() = value;
            assert!(!court_rows_complete(&truncated), "{path}");
        }
        let mut legacy = a.clone();
        legacy["failureSources"] = Value::Null;
        legacy["missed"] = json!({"reason":"notCertified"});
        assert!(!court_rows_complete(&legacy));
        legacy["missed"] = Value::Null;
        legacy["inconclusiveCount"] = json!("1");
        assert!(!court_rows_complete(&legacy));
        let mut jump = a.clone();
        jump["locked"] = json!({"block":"b","ms":"11","daa":"9"});
        jump["failureSources"]["fixed"] = jump["locked"].clone();
        jump["failureSources"]["nativeFeesAfterCutSompi"] = json!("0");
        jump["inconclusiveCount"] = json!("2");
        assert!(!court_rows_complete(&jump));
        jump["inconclusiveCount"] = json!("1");
        // A legacy current-only view cannot certify past payouts at L.
        assert!(!court_rows_complete(&jump));
        jump["failureSources"]["nativeFeesAfterCutSompi"] = json!("1");
        assert!(!court_rows_complete(&jump));
        a["publication"]["filings"]["totals"]["history"]["importEpoch"] = json!("1");
        assert!(!court_rows_complete(&a));
    }

    #[test]
    fn equal_current_payments_without_the_original_cut_do_not_complete_peer_accounting() {
        let a=json!({"missed":{"block":"cut","ms":"12"},"publicationMs":"10"});
        let cases=json!([{"source":"new","firstMs":"12","firstBlock":"later","lastBlock":"later","lastMs":"12"},
            {"source":"old","firstMs":"10","firstBlock":"first","lastBlock":"later","lastMs":"12",
            "partCount":2,"deliverySompi":"7","burnSompi":"10","depositSompi":"30"}]);
        let valid=|h:&Value|cut_rows_complete(&a,cases.as_array().unwrap(),h).is_some();
        assert!(!valid(&json!({})));
        let mut history=json!({"visibleSources":[{"source":"new"},{"source":"old","paidSompi":"0","queuedSompi":"7"}],
            "atMiss":{"block":"cut","sourceCount":"1","paidSompi":"0","queuedSompi":"5",
            "heldSompi":"15","reservedSompi":"0","visibleSources":[{"source":"old","partCount":1,"paidSompi":"0","queuedSompi":"5",
                "heldSompi":"15","reservedSompi":"0"}]}});
        assert!(valid(&history));
        let mut tied = cases.clone();
        tied[1]["lastBlock"] = json!("cut");
        assert!(cut_rows_complete(&a,tied.as_array().unwrap(),&history).is_none());
        let mut backdated = history.clone();
        {
            let r = &mut backdated["atMiss"];
            r["paidSompi"] = json!("5");
            r["queuedSompi"] = json!("0");
            r["visibleSources"][0]["paidSompi"] = json!("5");
            r["visibleSources"][0]["queuedSompi"] = json!("0");
        }
        assert!(!valid(&backdated));
        history["atMiss"]["visibleSources"][0]["source"]=json!("new");
        assert!(!valid(&history));
        history["atMiss"]["visibleSources"][0]["source"]=json!("old");
        history["atMiss"]["paidSompi"]=json!("05");
        assert!(!valid(&history));
    }

    #[test]
    fn signed_funding_prefix_cannot_hide_a_later_deposit_or_reorder_pending_grants() {
        let mut a = json!({"missed":{},"failureSources":{"sourceCount":"4","bookedCount":"2","pendingCount":"2",
            "sources":[{"source":"a"},{"source":"b"}],"fundingAtCut":{"deposited":"1","laterDeposits":"1","rows":[
                {"source":"old","status":"deposited"},{"source":"a","status":"pending"},
                {"source":"late","status":"laterDeposit"},{"source":"b","status":"pending"}]}},
            "publication":{"filings":{"cases":[{"source":"late"},{"source":"old"}],
                "totals":{"history":{"atMiss":{"visibleSources":[{"source":"old"}]}}}}}});
        assert!(funding_complete(&a).is_some());
        a["failureSources"]["sources"].as_array_mut().unwrap().reverse();
        assert!(funding_complete(&a).is_none());
        a["failureSources"]["sources"].as_array_mut().unwrap().reverse();
        a["publication"]["filings"]["totals"]["history"]["atMiss"]["visibleSources"][0]["source"] = json!("late");
        assert!(funding_complete(&a).is_none());
    }

    #[test]
    fn lock_comparison_requires_the_complete_released_prefix_even_on_a_quiet_edge() {
        let mut a = json!({"locked":{"block":"L","ms":"20"},"lockMs":"20","failureSources":{}});
        let cases = json!([{"source":"old","firstMs":"10","firstBlock":"first","lastBlock":"first","lastMs":"10",
            "partCount":1,"deliverySompi":"5","burnSompi":"10","depositSompi":"30",
            "outcome":{"block":"release","ms":"14","reservedSompi":"5"}}]);
        let mut history = json!({"visibleSources":[{"source":"old","paidSompi":"15","queuedSompi":"0"}],
            "atLock":{"block":"L","sourceCount":"1","paidSompi":"5","queuedSompi":"10","heldSompi":"0","reservedSompi":"5",
                "visibleSources":[{"source":"old","partCount":1,"paidSompi":"5","queuedSompi":"10","heldSompi":"0","reservedSompi":"5"}]}});
        let valid = |a:&Value,h:&Value| cut_rows_complete(a,cases.as_array().unwrap(),h).is_some();
        assert!(valid(&a,&history));
        a["missed"] = json!({"block":"earlier","ms":"12"});
        a["publicationMs"] = json!("11");
        assert!(!valid(&a,&history));
        history["atMiss"] = json!({"block":"earlier","sourceCount":"1","paidSompi":"0","queuedSompi":"5",
            "heldSompi":"15","reservedSompi":"0","visibleSources":[{"source":"old","partCount":1,"paidSompi":"0","queuedSompi":"5",
            "heldSompi":"15","reservedSompi":"0"}]});
        assert!(valid(&a,&history));
        history["atLock"]["visibleSources"][0]["balanceId"] = json!("07".repeat(64));
        assert!(!valid(&a,&history));
        history["atLock"]["visibleSources"][0].as_object_mut().unwrap().remove("balanceId");
        history["atLock"]["block"] = json!("later");
        assert!(!valid(&a,&history));
    }

    #[test]
    fn three_local_markers_cannot_replace_selected_attempt_evidence() {
        let mut a=report(1);
        a["seriesJobs"]=json!([{"index":0,"registrationTxHash":"r","assignmentReconciled":true,"status":"missRecorded"}]);
        assert_eq!(compare([&a,&a,&a])["certifiedAttempts"], "unobserved");
        a["seriesJobs"][0]["certifiedAttempt"]=json!({"parent":a["stateParent"],"parentDaa":a["stateParentDaa"],
            "stateRoot":a["innerStateRoot"],"registrationTxHash":"r","selectedSlot":{"intakeObserved":true,"ticketHex":"01"}});
        assert_eq!(compare([&a,&a,&a])["certifiedAttempts"], "sameObservation");
        let mut b=a.clone();
        b["seriesJobs"][0]["certifiedAttempt"]["selectedSlot"]["ticketHex"]=json!("02");
        assert_eq!(compare([&a,&b,&a])["certifiedAttempts"], "differentObservation");
        b["seriesJobs"][0]["certifiedAttempt"]["selectedSlot"]["intakeObserved"]=json!(false);
        assert_eq!(compare([&a,&b,&a])["certifiedAttempts"], "unobserved");
        b["seriesJobs"][0]["certifiedAttempt"]["selectedSlot"]=Value::Null;
        assert_eq!(compare([&b,&b,&b])["certifiedAttempts"], "unobserved");
    }

    #[test]
    fn matching_registry_does_not_substitute_for_the_original_execution_rule() {
        let mut a = report(1);
        let mut b = report(2);
        let mut c = report(3);
        for row in [&mut a, &mut b] {
            row["claims"][0]["gc2Execution"]["executionContract"] = json!({"rule":"old"});
        }
        assert_eq!(compare([&a, &b, &c])["executionContracts"], "unobserved");
        c["claims"][0]["gc2Execution"]["executionContract"] = json!({"rule":"new"});
        let different = compare([&a, &b, &c]);
        assert_eq!(different["modelRegistry"], "sameObservation");
        assert_eq!(different["executionContracts"], "differentObservation");
        c["claims"][0]["gc2Execution"]["executionContract"]["rule"] = json!("old");
        assert_eq!(compare([&a, &b, &c])["executionContracts"], "sameObservation");
        c["claims"][0]["gc2Execution"]["executionContract"]["nativeReopen"] = json!({"status":"workspaceUnavailable"});
        let compared = compare([&a, &b, &c]);
        assert_eq!(compared["executionContracts"], "sameObservation");
        assert_eq!(compared["claimsAndRewards"], "sameObservation");
        assert_eq!(c["claims"][0]["gc2Execution"]["executionContract"]["nativeReopen"]["status"], "workspaceUnavailable");
    }

    #[test]
    fn peer_clocks_are_local_and_service_may_advance_independently_of_the_award() {
        let (a, b, mut c) = (report(1), report(2), report(3));
        let check = |third: &Value| compare([&a, &b, third]);
        let same = check(&c);
        for key in ["claimsAndRewards", "jobsAndDuties", "modelRegistry", "servicePayments"] {
            assert_eq!(same[key], "sameObservation");
        }
        c["serviceIncome"]["verifiedPayments"][0]["sourceLive"] = json!(false);
        assert_eq!(check(&c)["servicePayments"], "differentObservation");
        c["serviceIncome"]["nativePostStateRoot"] = json!("other");
        assert_eq!(check(&c)["servicePayments"], "differentSnapshot");
        assert_eq!(check(&c)["jobsAndDuties"], "sameObservation");
        c["claims"][0]["gc2Execution"]["registryAtParent"] = Value::Null;
        assert_eq!(check(&c)["modelRegistry"], "unobserved");
        c["seriesJobs"][0]["milestones"]["duty"]["work"] = json!("other");
        assert_eq!(check(&c)["jobsAndDuties"], "differentObservation");
        for field in ["genesis", "sink", "stateParent", "stateParentDaa", "stateRoot", "innerStateRoot", "seriesManifest"] {
            let mut moved = c.clone();
            moved[field] = json!("other");
            assert_eq!(check(&moved)["status"], "differentSnapshot");
            assert!(check(&moved).get("claimsAndRewards").is_none());
        }
        c["virtualGeneration"] = Value::Null;
        assert_eq!(check(&c)["status"], "publicationUnavailable");
    }
}
