//! Assign an existing resident meter to exact rows of the shared inventory.
//! The signed booking stays unchanged. Only its opt-in local Unix schedule
//! carries the common plan. No duplicate counters or substitute clock.
use super::*;
use kaspa_hashes::Hash64;
#[cfg(unix)]
use serde_json::Value;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mapping {
    pub(super) owner: String,
    booking_blake2b_256: String,
    // Common transfer index per native slot, in the original booking order.
    pub(super) rows: Vec<usize>,
}

pub(super) fn delegations(shared: &Shared) -> io::Result<BTreeMap<usize, &str>> {
    let mut by_row = BTreeMap::new();
    let mut owners = BTreeSet::new();
    let mut bookings = BTreeSet::new();
    for m in &shared.residents {
        if m.owner.trim().is_empty() || m.rows.is_empty() || !owners.insert(&m.owner) || !bookings.insert(pin(&m.booking_blake2b_256)?)
        {
            return Err(bad());
        }
        for &i in &m.rows {
            let path = shared.paths.get(i).ok_or_else(bad)?;
            let row = shared.cold.get(path.cold).ok_or_else(bad)?;
            if by_row.insert(i, m.owner.as_str()).is_some()
                || !matches!(row.kind.as_str(), "container" | "artifact")
                || row.review_offset.is_some()
            {
                return Err(bad());
            }
        }
    }
    Ok(by_row)
}

pub(in crate::delivery::runtime) struct Resident {
    pub(in crate::delivery::runtime) site: Site,
    rows: Vec<usize>,
}

impl Resident {
    pub(in crate::delivery::runtime) fn bind(
        document: Document,
        file: &Path,
        booking: [u8; 32],
        plan: &Plan,
        lanes: &[u32],
        turns: &[Option<(u32, u64)>],
        cold_bytes: u64,
    ) -> io::Result<Self> {
        let (report, site) = Site::validate(document)?;
        site.review(file)?;
        if report.insufficient || report.missing_limits || !plan.scope.starts_with("resident-review-v1/") {
            return Err(bad());
        }
        let m = site.shared.residents.iter().find(|m| m.owner == site.id).ok_or_else(bad)?;
        if pin(&m.booking_blake2b_256)? != booking
            || m.rows.len() != plan.transfers.len()
            || turns.len() != m.rows.len()
            || lanes.len() != m.rows.len()
        {
            return Err(bad());
        }
        for (i, &index) in m.rows.iter().enumerate() {
            let path = &site.shared.paths[index];
            let cold = &site.shared.cold[path.cold];
            let mut shared = site.shared.plan.transfers[index].clone();
            shared.job.clone_from(&cold.job);
            if shared != plan.transfers[i] {
                return Err(bad());
            }
            let role = match (lanes[i], turns[i]) {
                (booking::PRODUCER, None) => "producer".to_string(),
                (booking::OWNER, None) => "owner".to_string(),
                (n, Some((turn, offset))) if n == turn && path.offset == offset && cold.bytes == cold_bytes && !path.upload => {
                    format!("review/{turn}")
                }
                _ => return Err(bad()),
            };
            if cold.role != role {
                return Err(bad());
            }
        }
        let rows = m.rows.clone();
        Ok(Self { site, rows })
    }

    pub(in crate::delivery::runtime) fn check_asset(&self, job: &str, network: Hash64, class: Hash64, root: Hash64) -> io::Result<()> {
        let expected = digest(&borsh::to_vec(&(1u8, network, class, root, None::<Hash64>))?);
        let material = root.to_string();
        let mut found = false;
        for &i in &self.rows {
            let path = &self.site.shared.paths[i];
            let cold = &self.site.shared.cold[path.cold];
            if cold.job == job {
                if cold.material != material || self.site.bindings[path.cold] != expected {
                    return Err(bad());
                }
                found = true;
            }
        }
        if !found {
            return Err(bad());
        }
        Ok(())
    }

    /// A new Job cannot count elapsed acquisition time as free capacity.
    pub(in crate::delivery::runtime) fn preflight_job(&self, job: &str, at: u64) -> io::Result<()> {
        self.preflight_jobs(&[job], at)
    }

    // Move all contemplated launches to the same observation time. Testing
    // them one at a time lends the same elapsed link window to every Job.
    pub(in crate::delivery::runtime) fn preflight_jobs(&self, jobs: &[&str], at: u64) -> io::Result<()> {
        let mut plan = self.site.shared.plan.clone();
        for (row, route) in plan.transfers.iter_mut().zip(&self.site.shared.paths) {
            let cold = &self.site.shared.cold[route.cold];
            row.job.clone_from(&cold.job);
            if jobs.contains(&cold.job.as_str()) {
                row.release_ms = row.release_ms.max(at);
            }
        }
        let report = preflight_inner(plan, true).map_err(io::Error::other)?;
        if report.insufficient || report.missing_limits {
            return Err(bad());
        }
        Ok(())
    }

    pub(in crate::delivery::runtime) fn matches(&self, i: usize, upload: bool, offset: Option<u64>, len: u64) -> bool {
        let Some(&index) = self.rows.get(i) else { return false };
        let path = &self.site.shared.paths[index];
        let cold = &self.site.shared.cold[path.cold];
        path.upload == upload
            && match offset {
                Some(first) => cold.kind == "container" && self.site.covers(index, first, len),
                None => cold.kind == "artifact",
            }
    }

    /// Retain the native binding, offer and slot alongside the common
    /// identity. Reject charged rows without the actual selected receipt.
    #[cfg(unix)]
    pub(super) fn project(&self, run: &DeliveryRun, mut report: Value) -> io::Result<Value> {
        let entries = report["rows"].as_array_mut().ok_or_else(bad)?;
        if entries.is_empty() {
            return Ok(report);
        }
        // Reopen one selected offer at a time. Holding all runs would keep
        // a full copy of the common plan per Job in the report process.
        let mut pending = BTreeMap::<String, Vec<usize>>::new();
        for (n, row) in entries.iter().enumerate() {
            pending.entry(row["job"].as_str().ok_or_else(bad)?.to_owned()).or_default().push(n);
        }
        let mut offers = BTreeSet::new();
        for item in fs::read_dir(run.directory())? {
            let item = item?;
            let name = item.file_name();
            let Some(s) = name.to_str().and_then(|n| n.strip_prefix("selected-")) else { continue };
            let offer: Hash64 = s.parse().map_err(|_| bad())?;
            if s != offer.to_string() || !item.file_type()?.is_file() || offers.len() >= self.rows.len() {
                return Err(bad());
            }
            let selected = DeliveryRun::resume_selected(&run.0.plan, offer)?;
            let (job, _) = selected.read_selection()?.ok_or_else(bad)?;
            if selected.0.hash != run.0.hash || !offers.insert(job.clone()) {
                return Err(bad());
            }
            let Some(indices) = pending.remove(&job) else { continue };
            for n in indices {
                let row = &mut entries[n];
                let i = row["index"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?;
                let index = *self.rows.get(i).ok_or_else(bad)?;
                let path = &self.site.shared.paths[index];
                let cold = &self.site.shared.cold[path.cold];
                if row["job"].as_str() != Some(cold.job.as_str()) {
                    return Err(bad());
                }
                selected.check_observed_lane(i, pin(row["binding"].as_str().ok_or_else(bad)?)?)?;
                let mut context = selected.source_duty(*run.0.lanes.get(i).ok_or_else(bad)?)?;
                context["slot"] = serde_json::json!(i);
                context["binding"] = row["binding"].clone();
                row["resident"] = context;
                row["index"] = serde_json::json!(index);
                row["job"] = serde_json::json!(&cold.material);
                row["binding"] = serde_json::json!(faster_hex::hex_string(&self.site.bindings[path.cold]));
            }
        }
        if !pending.is_empty() {
            return Err(bad());
        }
        Ok(report)
    }
}
