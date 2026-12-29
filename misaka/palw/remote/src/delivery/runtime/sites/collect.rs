//! Read one closed-window snapshot for each disjoint owner. Reopen the
//! original spent and measurement files, never trust a sum exported by a peer.
use super::*;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observations {
    inventory_blake2b_256: String,
    axes: Vec<Period>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Period {
    axis: Axis,
    layer: String,
    start_ms: u64,
    end_ms: u64,
    lost_units: u64,
    attempted_units: u64,
    stopped_ms: u64,
    evidence: String,
}

fn add(totals: &mut BTreeMap<(String, Axis), u128>, layer: &str, axis: Axis, bytes: u128) -> io::Result<()> {
    let sum = totals.entry((layer.to_owned(), axis)).or_default();
    *sum = sum.checked_add(bytes).ok_or_else(bad)?;
    Ok(())
}

// Return an inclusive upper bin edge, not an exact sample. The overflow
// bin has no finite edge; keep the separately measured maximum.
fn upper_ms(counts: &Value, percentile: u64) -> io::Result<Option<u64>> {
    let counts = counts.as_array().filter(|v| v.len() == 32).ok_or_else(bad)?;
    let mut total = 0u64;
    for n in counts {
        total = total.checked_add(n.as_u64().ok_or_else(bad)?).ok_or_else(bad)?;
    }
    let rank = total.checked_mul(percentile).ok_or_else(bad)?.div_ceil(100);
    if rank == 0 {
        return Err(bad());
    }
    let mut cum = 0;
    for (i, n) in counts.iter().enumerate() {
        cum += n.as_u64().ok_or_else(bad)?;
        if cum >= rank {
            return Ok((i < 31).then_some(1u64 << i));
        }
    }
    Err(bad())
}

#[derive(Default)]
pub(super) struct Combined {
    owners: BTreeSet<String>,
    axes: BTreeMap<(String, Axis), u128>,
    repeats: BTreeMap<(String, Axis), u128>,
    rows: BTreeMap<usize, Value>,
    unknown: u64,
    incomplete: u64,
    over_budget: u64,
    failed: u64,
    without_success: usize,
    late: bool,
}

impl Combined {
    fn append(&mut self, site: &Site, report: Value) -> io::Result<()> {
        if !self.owners.insert(site.id.clone()) {
            return Err(bad());
        }
        let at = report["at_unix_ms"].as_u64().ok_or_else(bad)?;
        if site.shared.plan.transfers.iter().any(|row| row.deadline_ms > at) {
            return Err(io::Error::other("delivery interval is still open"));
        }
        self.append_rows(site, report)
    }

    pub(super) fn append_rows(&mut self, site: &Site, report: Value) -> io::Result<()> {
        let at = report["at_unix_ms"].as_u64().ok_or_else(bad)?;
        self.unknown += report["unknown_attempts"].as_u64().ok_or_else(bad)?;
        self.incomplete += report["incomplete_samples"].as_u64().ok_or_else(bad)?;
        for entry in report["rows"].as_array().ok_or_else(bad)? {
            let mut row = entry.clone();
            let i = usize::try_from(row["index"].as_u64().ok_or_else(bad)?).map_err(|_| bad())?;
            let path = site.shared.paths.get(i).ok_or_else(bad)?;
            let binding = pin(row["binding"].as_str().ok_or_else(bad)?)?;
            if !site.matches(i, path.upload, binding) {
                return Err(bad());
            }
            let transfer = &site.shared.plan.transfers[i];
            let cold = &site.shared.cold[path.cold];
            if row["first_ms"].as_u64().is_some_and(|first| first < transfer.release_ms)
                || row["last_ms"].as_u64().is_some_and(|last| last > at)
            {
                return Err(bad());
            }
            row["duty"] = json!({"site":site.id,"job":cold.job,"role":cold.role,"kind":cold.kind,"offset":path.offset});
            self.late |= row["last_ms"].as_u64().is_some_and(|end| end >= transfer.deadline_ms - transfer.tail_ms);
            let charged = row["charged_attempts"].as_u64().ok_or_else(bad)?;
            let missing = row["unknown"].as_u64().ok_or_else(bad)?;
            let mut successes = 0u64;
            let mut failed = 0u64;
            for c in row["observed"].as_array_mut().ok_or_else(bad)? {
                let samples = c["samples"].as_u64().ok_or_else(bad)?;
                let failures = c["failed"].as_u64().ok_or_else(bad)?;
                successes = successes.checked_add(samples.checked_sub(failures).ok_or_else(bad)?).ok_or_else(bad)?;
                failed = failed.checked_add(failures).ok_or_else(bad)?;
                c["p95_upper_ms"] = json!(upper_ms(&c["latency_ms_pow2"], 95)?);
                c["p99_upper_ms"] = json!(upper_ms(&c["latency_ms_pow2"], 99)?);
                self.over_budget += c["above_plan"].as_u64().ok_or_else(bad)?;
                let layer = c["layer"].as_str().ok_or_else(bad)?;
                let bytes = |key: &str| c[key].as_str().ok_or_else(bad)?.parse::<u128>().map_err(|_| bad());
                let f = bytes("forward_bytes")?;
                let r = bytes("reverse_bytes")?;
                let retry_f = bytes("repeat_forward_bytes")?;
                let retry_r = bytes("repeat_reverse_bytes")?;
                if retry_f > f || retry_r > r {
                    return Err(bad());
                }
                for (totals, send, receive) in [(&mut self.axes, f, r), (&mut self.repeats, retry_f, retry_r)] {
                    add(totals, layer, Axis::Out(transfer.from.clone()), send)?;
                    add(totals, layer, Axis::In(transfer.to.clone()), send)?;
                    add(totals, layer, Axis::In(transfer.from.clone()), receive)?;
                    add(totals, layer, Axis::Out(transfer.to.clone()), receive)?;
                    for link in &transfer.links {
                        add(totals, layer, Axis::Link(link.clone()), send.checked_add(receive).ok_or_else(bad)?)?;
                    }
                }
            }
            if successes.checked_add(failed).and_then(|n| n.checked_add(missing)) != Some(charged) {
                return Err(bad());
            }
            self.failed = self.failed.checked_add(failed).ok_or_else(bad)?;
            self.without_success += usize::from(successes == 0);
            row["failed_attempts"] = json!(failed);
            row["successful_calls"] = json!(successes);
            row["repeated_attempts"] = json!(charged.checked_sub(1).ok_or_else(bad)?);
            if self.rows.insert(i, row).is_some() {
                return Err(bad());
            }
        }
        Ok(())
    }

    // Keep counters from each measurement layer separate. Alias projection
    // is a breakdown of the same observations, never another traffic source.
    fn physical_axes(&self, site: &Site) -> io::Result<Option<Vec<Value>>> {
        let Some(placement) = &site.shared.placement else { return Ok(None) };
        let mut observed = BTreeMap::new();
        let mut repeats = BTreeMap::new();
        let hosts = placement.addresses()?;
        for ((layer, axis), &bytes) in &self.axes {
            let target = match axis {
                Axis::Link(_) => axis.clone(),
                Axis::Out(id) => Axis::Out(hosts.get(id.as_str()).ok_or_else(bad)?.host.clone()),
                Axis::In(id) => Axis::In(hosts.get(id.as_str()).ok_or_else(bad)?.host.clone()),
            };
            let repeated = self.repeats.get(&(layer.clone(), axis.clone())).ok_or_else(bad)?;
            add(&mut observed, layer, target.clone(), bytes)?;
            add(&mut repeats, layer, target, *repeated)?;
        }
        let mut rows = vec![];
        for (key, bytes) in observed {
            let repeated = repeats.get(&key).ok_or_else(bad)?;
            rows.push(json!({"layer":key.0,"axis":key.1,"bytes":bytes.to_string(),"repeat_bytes":repeated.to_string()}));
        }
        Ok(Some(rows))
    }

    fn finish(self, site: &Site, observations: Option<&Path>) -> io::Result<Value> {
        if site.owners.iter().any(|owner| !self.owners.contains(owner)) {
            return Err(bad());
        }
        let start = site.shared.plan.transfers.iter().map(|t| t.release_ms).min().ok_or_else(bad)?;
        let end = site.shared.plan.transfers.iter().map(|t| t.deadline_ms).max().ok_or_else(bad)?;
        let mut periods = BTreeMap::new();
        if let Some(path) = observations {
            let obs: Observations = serde_json::from_slice(&bounded_file(path)?)?;
            if pin(&obs.inventory_blake2b_256)? != site.key {
                return Err(bad());
            }
            for p in obs.axes {
                if p.start_ms != start
                    || p.end_ms != end
                    || p.stopped_ms > end - start
                    || p.attempted_units == 0
                    || p.lost_units > p.attempted_units
                    || p.evidence.trim().is_empty()
                    || periods.insert((p.layer.clone(), p.axis.clone()), p).is_some()
                {
                    return Err(bad());
                }
            }
        }
        let missing = site.shared.paths.len() - self.rows.len();
        // Even a fully measured HTTP refusal is not a completed delivery.
        // A later successful call still does not establish availability.
        let incomplete = self.incomplete != 0
            || self.unknown != 0
            || missing != 0
            || self.late
            || self.over_budget != 0
            || self.without_success != 0;
        let physical = self.physical_axes(site)?;
        let mut axes = vec![];
        let mut missing_periods = 0;
        for (key, bytes) in self.axes {
            let period = periods.remove(&key);
            if period.is_none() {
                missing_periods += 1;
            }
            let observed = if !incomplete && period.is_some() {
                Some((bytes.checked_mul(8000).ok_or_else(bad)? / u128::from(end - start)).to_string())
            } else {
                None
            };
            let retries = self.repeats.get(&key).ok_or_else(bad)?;
            axes.push(json!({"layer":key.0,"axis":key.1,"bytes":bytes.to_string(),"repeat_bytes":retries.to_string(),
                "period":period,"observed_interval_bps":observed}));
        }
        if !periods.is_empty() {
            return Err(bad());
        }
        let mut report = json!({"scope":site.shared.plan.scope,"inventory_blake2b_256":faster_hex::hex_string(&site.key),
            "sites":self.owners,"rows":self.rows.into_values().collect::<Vec<_>>(),"axes":axes,
            "failed_attempts":self.failed,"rows_without_successful_calls":self.without_success + missing,
            "unknown_attempts":self.unknown,"incomplete_samples":self.incomplete,"above_plan":self.over_budget,
            "unexercised_rows":missing,"outside_transfer_window":self.late,"missing_periods":missing_periods,
            "incomplete":incomplete||missing_periods!=0,"availability_confirmed":false,"payment_confirmed":null,"retry_authorized":false});
        if let Some(mut axes) = physical {
            // Alias projection is a single sample over the same interval.
            // Fold unrounded bytes, not the sum of already rounded rates.
            // A missing endpoint period cannot be hidden behind another
            // address on the same host. Never use B_obs as a capacity cap.
            for axis in &mut axes {
                let bytes = axis["bytes"].as_str().ok_or_else(bad)?.parse::<u128>().map_err(|_| bad())?;
                let rate = if incomplete || missing_periods != 0 {
                    None
                } else {
                    Some((bytes.checked_mul(8000).ok_or_else(bad)? / u128::from(end - start)).to_string())
                };
                axis["observed_interval_bps"] = json!(rate);
                axis["start_ms"] = json!(start);
                axis["end_ms"] = json!(end);
            }
            report["physical_axes"] = Value::Array(axes);
        }
        Ok(report)
    }
}

impl DeliveryRun {
    pub(super) fn open_meter(path: &Path) -> io::Result<Self> {
        let resident = serde_json::from_slice::<Document>(&bounded_file(path)?).is_err();
        if !cfg!(unix) && resident {
            return Err(bad());
        }
        Self::open(path, false, false, resident)?.1.ok_or_else(bad)
    }

    pub(super) fn collection_site(&self) -> io::Result<&Site> {
        self.0.site.as_ref().or_else(|| self.0.common.as_ref().map(|joint| &joint.site)).ok_or_else(bad)
    }
    fn collection_usage(&self, job: Option<&str>) -> io::Result<Value> {
        #[cfg(unix)]
        if let Some(joint) = &self.0.common {
            let report = self.usage_for(|i| job.is_none_or(|id| self.0.transfers[i].job == id))?;
            return joint.project(self, report);
        }
        let site = self.collection_site()?;
        self.usage_for(|i| job.is_none_or(|id| site.shared.cold[site.shared.paths[i].cold].job == id))
    }

    /// The arguments are original site document paths, each with its
    /// own usage directory. Never create missing meters during aggregation.
    pub fn collect_sites(paths: &[PathBuf], observations: Option<&Path>) -> io::Result<Value> {
        let (first, rest) = paths.split_first().ok_or_else(bad)?;
        let run = Self::open_meter(first)?;
        let master = run.collection_site()?;
        if paths.len() != master.owners.iter().collect::<BTreeSet<_>>().len() {
            return Err(bad());
        }
        let mut combined = Combined::default();
        combined.append(master, run.collection_usage(None)?)?;
        for path in rest {
            let other = Self::open_meter(path)?;
            let site = other.collection_site()?;
            if site.key != master.key {
                return Err(bad());
            }
            combined.append(site, other.collection_usage(None)?)?;
        }
        combined.finish(master, observations)
    }
}

mod job;
