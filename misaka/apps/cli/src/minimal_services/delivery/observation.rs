//! Review mounted counters against a selected Job without reopening its signing grant.
use super::*;
use kaspa_consensus_core::config::params::Params;
use std::collections::BTreeMap;

pub(crate) struct Sample {
    plan: Vec<u8>,
    clocks: BTreeMap<String, u64>,
    report: Value,
}

impl Sample {
    fn follows(&self, old: &Self) -> bool {
        self.report == old.report
            && self.plan == old.plan
            && self.clocks.len() == old.clocks.len()
            && old.clocks.iter().all(|(owner, t)| self.clocks.get(owner).is_some_and(|at| at >= t))
    }
}

impl Consent {
    pub(crate) fn sample(&self, offer: &JobOfferV1) -> Result<Option<Sample>, CliError> {
        let Some(path) = self.path()? else { return Ok(None) };
        if self.delivery_site.is_empty() {
            return Err(fail("usage requires every original mounted site and the reviewed site-set digest"));
        }
        #[cfg(not(unix))]
        {
            let _ = (path, offer);
            Err(fail("mounted site review requires original Unix meters"))
        }
        #[cfg(unix)]
        {
            let (plan, hash) = read_plan(path)?;
            if self.delivery_plan_sha256.as_ref() != Some(&hash) {
                return Err(fail("external review plan differs from the original bytes"));
            }
            let id = offer.id().to_string();
            let (owners, mut report) =
                misaka_palw_remote::delivery::DeliveryRun::observed_external_sites(&self.delivery_site, &id, &plan).map_err(fail)?;
            if self.delivery_sites_sha256.as_ref() != Some(&fingerprint(&id, &hash, &owners)?) {
                return Err(fail("external review owner or meter identity changed"));
            }
            let clocks: BTreeMap<String, u64> = serde_json::from_value(report["at_unix_ms_by_site"].take()).map_err(fail)?;
            if !owners.1.keys().eq(clocks.keys()) {
                return Err(fail("missing site observation clock"));
            }
            Ok(Some(Sample { plan, clocks, report }))
        }
    }

    pub(crate) fn reconcile(
        &self,
        earlier: Sample,
        offer: &JobOfferV1,
        params: &Params,
        accepted: &Value,
        packet: Option<&Path>,
    ) -> Result<Value, CliError> {
        let daa = accepted["acceptedDaa"].as_str().and_then(|s| s.parse::<u64>().ok()).ok_or_else(|| fail("missing accepted DAA"))?;
        let schedule = Schedule::new(params, daa, offer).map_err(fail)?;
        let assessed = schedule.assess(&earlier.plan).map_err(fail)?;
        if assessed.insufficient
            || assessed.missing_limits
            || accepted["offer"] != schedule.job()
            || accepted["originalDeadlineMs"] != schedule.deadline_ms().to_string()
        {
            return Err(fail("review plan does not match the selected Job and its original contract"));
        }
        let now = self.sample(offer)?.ok_or_else(|| fail("external meters unavailable after review"))?;
        if !now.follows(&earlier) {
            return Err(fail("meter, time window or observation changed during selected Job review"));
        }
        let mut report = public_counters(now.report)?;
        if let Some(packet) = packet {
            #[cfg(unix)]
            {
                let tx = job::witness::verify(packet, params, offer, daa, self)?;
                report["signingJournalVerified"] = json!(true);
                report["localTransaction"] = json!(tx);
                report["localTransactionAccepted"] = Value::Null;
            }
            #[cfg(not(unix))]
            {
                let _ = packet;
                return Err(fail("delivery packet verification needs the original Unix journal"));
            }
        }
        report["planSha256"] = json!(self.delivery_plan_sha256);
        report["sitesSha256"] = json!(self.delivery_sites_sha256);
        report["meterOwners"] = json!(now.clocks.len());
        report["sampleUnixMs"] = json!([now.clocks.values().min(), now.clocks.values().max()]);
        report["consensusDeadlineMs"] = json!(schedule.deadline_ms().to_string());
        report["turnCount"] = json!(schedule.turn_count());
        report["missingRateObservations"] = json!(assessed.missing_observations);
        Ok(report)
    }
}

// Keep evidence, owner labels and local names out of the CLI document.
// Transfer numbers refer to the original inventory. Physical axis IDs are
// local to this report and are never evidence of independent ownership.
fn public_counters(mut src: Value) -> Result<Value, CliError> {
    let mut doc = json!({"status":"mounted-counters","clock":"unix-ms","atomicSnapshot":false,
        "deliveryConfirmed":false,"retryAuthorized":false,"paymentConfirmed":null,"signingJournalVerified":false});
    for key in [
        "attempts_charged",
        "attempts_unused",
        "unknown_attempts",
        "failed_attempts",
        "windows_closed",
        "wire_allowance_bytes",
        "charged_wire_allowance_bytes",
        "unexercised_rows",
        "above_plan",
        "rows_without_successful_calls",
        "outside_transfer_window",
        "incomplete_samples",
        "job",
        "inventory_blake2b_256",
    ] {
        doc[key] = src[key].take();
    }
    let mut rows = vec![];
    for row in src["rows"].as_array_mut().ok_or_else(|| fail("missing transfer observations"))? {
        let mut safe = json!({"kind":row["duty"]["kind"],"role":row["duty"]["role"]});
        for key in [
            "index",
            "reservation",
            "charged_attempts",
            "remaining_attempts",
            "successful_calls",
            "failed_attempts",
            "repeated_attempts",
            "unknown",
            "observed",
            "first_ms",
            "last_ms",
        ] {
            safe[key] = row[key].take();
        }
        rows.push(safe);
    }
    let mut axes = vec![];
    let mut names = BTreeMap::new();
    for row in src["physical_axes"].as_array().ok_or_else(|| fail("missing physical axes"))? {
        let (direction, name) = row["axis"].as_object().and_then(|v| v.iter().next()).ok_or_else(|| fail("invalid physical axis"))?;
        let number = names.len();
        let id = *names.entry((direction == "link", name.as_str().ok_or_else(|| fail("missing axis name"))?)).or_insert(number);
        axes.push(
            json!({"axis":id,"direction":direction,"layer":row["layer"],"bytes":row["bytes"],"repeatBytes":row["repeat_bytes"]}),
        );
    }
    let volumes = src["placement"]["volumes"].as_object().ok_or_else(|| fail("missing physical reservations"))?;
    doc["volumeReservations"] = json!(volumes.values().collect::<Vec<_>>());
    doc["transfers"] = Value::Array(rows);
    doc["physicalAxes"] = Value::Array(axes);
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sample_clock_can_advance_across_selected_job_read() {
        let sample = |time, count| Sample {
            plan: vec![2],
            clocks: BTreeMap::from([("owner".to_string(), time)]),
            report: json!({"unknown_attempts":count}),
        };
        let before = sample(30, 1);
        assert!(sample(31, 1).follows(&before));
        assert!(!sample(29, 1).follows(&before));
        assert!(!sample(31, 0).follows(&before));
        let mut changed = sample(31, 1);
        changed.plan.push(1);
        assert!(!changed.follows(&before));
    }

    #[test]
    fn selected_delivery_counters_do_not_publish_inventory_names_or_merge_layers() {
        let src = json!({"rows":[{"index":1,"from":"private","unknown":1,"duty":{"site":"private"}}],
            "physical_axes":[{"axis":{"out":"private"},"bytes":"3","layer":"one"},
                {"axis":{"in":"private"},"bytes":"1","layer":"two"}],
            "placement":{"volumes":{"private":{"capacity":24}}},"unknown_attempts":1});
        let report = public_counters(src).unwrap();
        assert!(!report.to_string().contains("private"));
        assert_eq!(report["physicalAxes"][0]["axis"], report["physicalAxes"][1]["axis"]);
        assert_eq!(report["physicalAxes"][1]["bytes"], "1");
        assert_eq!(report["unknown_attempts"], 1);
        assert_eq!(report["retryAuthorized"], false);
    }
}
