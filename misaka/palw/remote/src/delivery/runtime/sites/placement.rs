//! Local upper bounds for a common cold inventory. The same source or
//! receiver may have several addresses. Logical budgets remain separate;
//! physical endpoints share a second set of immutable limits. A volume can
//! serve more than one host. No clock or successful transfer releases disk.
use super::*;
mod remaining;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Placement {
    endpoints: Vec<Endpoint>,
    volumes: Vec<Volume>,
    /// Per cold demand: bound both the full fallback and the stored form.
    stored_max: Vec<u64>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Endpoint {
    name: String,
    pub(super) host: String,
    /// One or more actual destinations. A second copy costs a second extent.
    destinations: Vec<Destination>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Destination {
    volume: String,
    copies: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Volume {
    id: String,
    evidence: String,
    capacity: u64,
    protected: u64,
    metadata: u64,
    retained: u64,
    snapshot: u64,
    compaction: u64,
    recovery: u64,
    pending_release: u64,
}

#[derive(Default, Serialize)]
struct Allocation {
    protected_and_prior: u64,
    cold_copies: u64,
    simultaneous_work: u64,
    total: u64,
    capacity: u64,
}

fn plus(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b).ok_or_else(bad)
}

impl Placement {
    pub(super) fn addresses(&self) -> io::Result<BTreeMap<&str, &Endpoint>> {
        let mut addresses = BTreeMap::new();
        for endpoint in &self.endpoints {
            if endpoint.name.trim().is_empty()
                || endpoint.host.trim().is_empty()
                || endpoint.destinations.is_empty()
                || addresses.insert(endpoint.name.as_str(), endpoint).is_some()
            {
                return Err(bad());
            }
            let mut seen = BTreeSet::new();
            if endpoint.destinations.iter().any(|d| d.copies == 0 || !seen.insert(&d.volume)) {
                return Err(bad());
            }
        }
        // A host may reuse its own endpoint name but must not be confused
        // with an address owned by another machine.
        if addresses.values().any(|ep| addresses.get(ep.host.as_str()).is_some_and(|own| own.host != ep.host)) {
            return Err(bad());
        }
        Ok(addresses)
    }

    fn allocations(&self, shared: &Shared) -> io::Result<BTreeMap<String, Allocation>> {
        let addresses = self.addresses()?;
        if self.stored_max.len() != shared.cold.len()
            || self.stored_max.iter().zip(&shared.cold).any(|(&bound, row)| bound < row.bytes)
        {
            return Err(bad());
        }
        let mut use_by_volume = BTreeMap::new();
        for v in &self.volumes {
            let fixed = [v.protected, v.metadata, v.retained, v.snapshot, v.compaction, v.recovery, v.pending_release]
                .into_iter()
                .try_fold(0, plus)?;
            let charge = Allocation { protected_and_prior: fixed, capacity: v.capacity, ..Default::default() };
            if v.id.trim().is_empty()
                || v.evidence.trim().is_empty()
                || v.capacity == 0
                || use_by_volume.insert(v.id.clone(), charge).is_some()
            {
                return Err(bad());
            }
        }
        let mut budget = MAX_INCIDENCES;
        let mut charged = BTreeSet::new();
        let mut used = BTreeSet::new();
        for (t, path) in shared.plan.transfers.iter().zip(&shared.paths) {
            let work = [path.temporary, path.decode, path.assembly, path.resume_index].into_iter().try_fold(0, plus)?;
            // A range completes an existing cold copy. Count the copy once
            // per endpoint and direction, but all concurrently live buffers.
            for (receiver, name) in [(false, &t.from), (true, &t.to)] {
                used.insert(name.as_str());
                let endpoint = addresses.get(name.as_str()).ok_or_else(bad)?;
                let initial = charged.insert((path.cold, receiver, name.as_str()));
                for dest in &endpoint.destinations {
                    budget = budget.checked_sub(1).ok_or_else(bad)?;
                    let allocation = use_by_volume.get_mut(&dest.volume).ok_or_else(bad)?;
                    if initial {
                        let stored = self.stored_max[path.cold].checked_mul(dest.copies).ok_or_else(bad)?;
                        allocation.cold_copies = plus(allocation.cold_copies, stored)?;
                    }
                    // A failed attempt can leave an unfinished staging copy.
                    let temporary =
                        work.checked_mul(dest.copies).and_then(|n| n.checked_mul(u64::from(t.attempts))).ok_or_else(bad)?;
                    allocation.simultaneous_work = plus(allocation.simultaneous_work, temporary)?;
                }
            }
        }
        if used.len() != addresses.len() {
            return Err(bad());
        }
        for allocation in use_by_volume.values_mut() {
            allocation.total = plus(plus(allocation.protected_and_prior, allocation.cold_copies)?, allocation.simultaneous_work)?;
        }
        Ok(use_by_volume)
    }

    fn project(&self, mut plan: Plan) -> io::Result<Report> {
        let addresses = self.addresses()?;
        for t in &mut plan.transfers {
            let from = &addresses.get(t.from.as_str()).ok_or_else(bad)?.host;
            let to = &addresses.get(t.to.as_str()).ok_or_else(bad)?.host;
            if from != to && t.links.is_empty() {
                return Err(bad());
            }
            t.from.clone_from(from);
            t.to.clone_from(to);
        }
        preflight_inner(plan, true).map_err(io::Error::other)
    }

    fn full(&self, shared: &Shared) -> io::Result<Report> {
        let mut plan = shared.plan.clone();
        for (t, path) in plan.transfers.iter_mut().zip(&shared.paths) {
            t.job.clone_from(&shared.cold[path.cold].job);
        }
        self.project(plan)
    }

    pub(super) fn check(&self, shared: &Shared, logical: &mut Report) -> io::Result<()> {
        let physical = self.full(shared)?;
        let volumes = self.allocations(shared)?;
        logical.insufficient |= physical.insufficient || volumes.values().any(|v| v.total > v.capacity);
        logical.missing_limits |= physical.missing_limits;
        logical.missing_observations |= physical.missing_observations;
        logical.transfer_lower_ms = logical.transfer_lower_ms.zip(physical.transfer_lower_ms).map(|(a, b)| a.max(b));
        Ok(())
    }

    pub(super) fn inspect(&self, shared: &Shared) -> io::Result<serde_json::Value> {
        Ok(serde_json::json!({"volumes":self.allocations(shared)?, "preflight":self.full(shared)?}))
    }
}
