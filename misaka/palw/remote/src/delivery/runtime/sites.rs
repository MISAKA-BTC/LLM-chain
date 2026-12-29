//! One explicit cold inventory, partitioned by the process initiating I/O.
//! This is a local planning format. All rows still consume the existing
//! spent file and in-flight locks. No inter-host lease or clock is assumed.
use super::*;
#[cfg(unix)]
mod archive;
mod collect;
mod resident;
pub(super) use resident::Resident;
mod external;
#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    site: String,
    shared: Shared,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    plan: Plan,
    cold: Vec<Cold>,
    paths: Vec<Route>,
    /// Digest of the exact independently reviewed booking, if present.
    external: Option<external::Reviewed>,
    /// Rows charged exclusively to a pre-existing worker ledger.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    residents: Vec<resident::Mapping>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cold {
    job: String,
    role: String,
    kind: String,
    material: String,
    binding: String,
    receiver: String,
    review_offset: Option<u64>,
    bytes: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Route {
    cold: usize,
    offset: u64,
    upload: bool,
    /// Additional simultaneous bytes besides in-flight data.
    decode: u64,
    assembly: u64,
    resume_index: u64,
    read: u64,
    write: u64,
    temporary: u64,
    /// (reserved duration, original absolute local cutoff), in ms.
    verify: (u64, u64),
    replay: (u64, u64),
    assemble: (u64, u64),
    accept_parts: (u64, u64),
    adjudicate: (u64, u64),
    include: (u64, u64),
}

pub(super) struct Site {
    id: String,
    shared: Shared,
    key: [u8; 32],
    owners: Vec<String>,
    bindings: Vec<[u8; 32]>,
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent site, cold inventory, budget or original deadlines")
}

fn pin(hex: &str) -> io::Result<[u8; 32]> {
    let mut out = [0; 32];
    if hex.len() != 64
        || faster_hex::hex_decode(hex.as_bytes(), &mut out).is_err()
        || out == [0; 32]
        || faster_hex::hex_string(&out) != hex
    {
        return Err(bad());
    }
    Ok(out)
}

impl Route {
    fn validate(&self, row: &Transfer) -> io::Result<()> {
        let ram = [row.peak.in_flight, self.decode, self.assembly, self.resume_index];
        let io = [self.read, self.write, self.temporary];
        if row.peak.in_flight < row.canonical_bytes
            || ram.into_iter().try_fold(0u64, u64::checked_add).is_none_or(|n| n > row.peak.ram)
            || io.into_iter().try_fold(0u64, u64::checked_add).is_none_or(|n| n < row.canonical_bytes || n > row.peak.io_bytes)
            || row.tail_ms == 0
            || row.framing_and_openings == 0
            || row.links.iter().collect::<BTreeSet<_>>().len() != row.links.len()
        {
            return Err(bad());
        }
        let mut at = row.deadline_ms.checked_sub(row.tail_ms).ok_or_else(bad)?;
        for (duration, due) in [self.verify, self.replay, self.assemble, self.accept_parts, self.adjudicate, self.include] {
            at = at.checked_add(duration).filter(|end| *end <= due && *end <= row.deadline_ms).ok_or_else(bad)?;
        }
        Ok(())
    }
}

impl Site {
    pub(super) fn pinned(&self, owner: &str, key: [u8; 32]) -> bool {
        self.id == owner && self.key == key
    }

    #[cfg(unix)]
    pub(super) fn container(&self, root: &str) -> io::Result<(&str, [u8; 32])> {
        let mut target = None;
        for (i, path) in self.shared.paths.iter().enumerate() {
            let cold = &self.shared.cold[path.cold];
            if self.owners[i] == self.id && cold.kind == "container" && cold.material == root {
                let candidate = (cold.material.as_str(), self.bindings[path.cold]);
                if target.replace(candidate).is_some_and(|prior| prior != candidate) {
                    return Err(bad());
                }
            }
        }
        target.ok_or_else(bad)
    }

    fn validate(document: Document) -> io::Result<(Report, Self)> {
        let Document { site: id, shared } = document;
        let rows = &shared.plan.transfers;
        if !shared.plan.scope.starts_with("site-delivery-v1/")
            || rows.len() != shared.paths.len()
            || rows.len() > MAX_INCIDENCES / 2
            || shared.cold.is_empty()
            || shared.cold.len() > rows.len()
        {
            return Err(bad());
        }

        let mut coverage = vec![Vec::new(); shared.cold.len()];
        let mut originals = BTreeMap::new();
        let mut demands = BTreeSet::new();
        let mut bindings = vec![];
        for cold in &shared.cold {
            let binding = pin(&cold.binding)?;
            if cold.bytes == 0
                || !matches!(cold.kind.as_str(), "trace" | "artifact" | "original" | "container" | "archive")
                || [&cold.job, &cold.role, &cold.material, &cold.kind, &cold.receiver].iter().any(|s| s.trim().is_empty())
                || !demands.insert((&cold.job, &cold.role, &cold.material, &cold.receiver))
                || originals.insert(&cold.material, (binding, &cold.kind)).is_some_and(|old| old != (binding, &cold.kind))
            {
                return Err(bad());
            }
            bindings.push(binding);
        }
        let delegated = resident::delegations(&shared)?;
        let mut owners = Vec::new();
        let mut projection = shared.plan.clone();
        let mut selectors = BTreeMap::new();
        for (index, (t, path)) in projection.transfers.iter_mut().zip(&shared.paths).enumerate() {
            let cold = shared.cold.get(path.cold).ok_or_else(bad)?;
            path.validate(t)?;
            if cold.kind == "archive"
                && (!path.upload
                    || cold.role != "panel-provider"
                    || path.offset != 0
                    || t.canonical_bytes != cold.bytes
                    || cold.review_offset.is_some())
            {
                return Err(bad());
            }
            if cold.material != t.job || t.to != cold.receiver {
                return Err(bad());
            }
            // A provider call has only a material, a direction and a peer.
            // Never debit another role's row on an ambiguous match.
            let (owner, peer) = if path.upload { (&t.from, &t.to) } else { (&t.to, &t.from) };
            if let Some(native) = delegated.get(&index) {
                // The resident worker selects by original Job and lane. A
                // provider-only caller must never spend this row.
                owners.push((*native).to_owned());
            } else {
                let selector = (owner.clone(), peer.clone(), path.upload, t.job.clone());
                if shared.residents.iter().any(|m| m.owner == *owner)
                    || selectors.insert(selector, path.cold).is_some_and(|n| n != path.cold)
                {
                    return Err(bad());
                }
                owners.push(owner.clone());
            }
            let end = path.offset.checked_add(t.canonical_bytes).filter(|n| *n <= cold.bytes).ok_or_else(bad)?;
            coverage[path.cold].push((path.offset, end));
            // Runtime lookup uses the original artifact/claim. Capacity is
            // shared across all of this Job's materials and replacements.
            t.job.clone_from(&cold.job);
        }
        if !owners.contains(&id) {
            return Err(bad());
        }
        for (ranges, cold) in coverage.iter_mut().zip(&shared.cold) {
            ranges.sort_unstable();
            let mut end = 0;
            for &(start, next) in ranges.iter() {
                if start > end {
                    return Err(bad());
                }
                end = end.max(next);
            }
            if end != cold.bytes {
                return Err(bad());
            }
        }
        let report = preflight_inner(projection, true).map_err(io::Error::other)?;
        let key = digest(&serde_json::to_vec(&shared)?);
        Ok((report, Self { id, shared, key, owners, bindings }))
    }

    pub(super) fn material_kind(&self, material: &str) -> Option<&str> {
        self.shared.cold.iter().find(|item| item.material == material).map(|item| item.kind.as_str())
    }

    #[cfg(unix)]
    pub(super) fn model_source(&self, index: usize, binding: [u8; 32]) -> io::Result<Option<serde_json::Value>> {
        if self.owners[index] != self.id {
            return Ok(None);
        }
        let route = &self.shared.paths[index];
        let cold = &self.shared.cold[route.cold];
        if cold.kind != "container" || !self.matches(index, route.upload, binding) {
            return Err(bad());
        }
        Ok(Some(serde_json::json!({
            "site":self.id, "job":cold.job, "role":cold.role, "offset":route.offset, "upload":route.upload,
        })))
    }

    // A whole-object reservation can cover smaller bounded reads. Two
    // adjacent equal-length ranges are not interchangeable on reconnect.
    pub(super) fn covers(&self, i: usize, first: u64, bytes: u64) -> bool {
        let offset = self.shared.paths[i].offset;
        first
            .checked_sub(offset)
            .and_then(|n| n.checked_add(bytes))
            .is_some_and(|n| n <= self.shared.plan.transfers[i].canonical_bytes)
    }

    pub(super) fn matches(&self, i: usize, upload: bool, binding: [u8; 32]) -> bool {
        let path = &self.shared.paths[i];
        self.owners[i] == self.id && path.upload == upload && self.bindings[path.cold] == binding
    }

    pub(super) fn validate_used(&self, i: usize, used: u32, stored: &[u8]) -> io::Result<()> {
        if used == 0 {
            if stored != [0u8; 32] {
                return Err(bad());
            }
        } else if self.owners[i] != self.id || stored != self.bindings[self.shared.paths[i].cold] {
            return Err(bad());
        }
        Ok(())
    }
}

pub(super) fn load(path: &Path, bytes: &[u8]) -> io::Result<(Report, Vec<Transfer>, Option<Site>)> {
    if let Ok(plan) = serde_json::from_slice::<Plan>(bytes) {
        if plan.scope.starts_with("site-delivery-v1/") {
            return Err(bad());
        }
        let transfers = plan.transfers.clone();
        return Ok((preflight(plan).map_err(io::Error::other)?, transfers, None));
    }
    let (report, site) = Site::validate(serde_json::from_slice(bytes)?)?;
    if site.shared.residents.iter().any(|m| m.owner == site.id) {
        return Err(bad());
    }
    site.review(path)?;
    Ok((report, site.shared.plan.transfers.clone(), Some(site)))
}

impl DeliveryRun {
    /// Remember opt-in outside the mutable plan and its usage directory.
    /// This is a local downgrade guard, never another attempt counter. A
    /// replacement plan cannot hand out new attempts for an old reservation.
    #[cfg(unix)]
    pub fn check_archive_origin(directory: &Path, reservation: kaspa_hashes::Hash64) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let path = directory.join("archive-delivery-v1.json");
        let origin = directory.join(format!(".archive-delivery-v1-{reservation}.origin"));
        let present = match fs::symlink_metadata(&origin) {
            Ok(m) if m.is_file() && m.len() == 32 => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Ok(_) => return Err(bad()),
            Err(e) => return Err(e),
        };
        match fs::symlink_metadata(&path) {
            Err(e) if !present && e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Ok(m) if m.is_file() => {}
            Err(e) => return Err(e),
            Ok(_) => return Err(bad()),
        }
        let run = Self::open_site(&path)?;
        let site = run.0.site.as_ref().ok_or_else(bad)?;
        let job = reservation.to_string();
        if !site.shared.paths.iter().enumerate().any(|(i, route)| {
            let row = &site.shared.cold[route.cold];
            site.owners[i] == site.id && row.job == job && row.kind == "archive"
        }) {
            return Err(bad());
        }
        let (spent, _, _) = run.read_spent(now)?;
        let file = spent.metadata()?;
        let key = digest(&borsh::to_vec(&(1u8, reservation, run.0.hash, file.dev(), file.ino()))?);
        if !present {
            let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
            tmp.write_all(&key)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&origin).map_err(|e| e.error)?;
            File::open(directory)?.sync_all()?;
        }
        if bounded_file(&origin)? != key {
            return Err(bad());
        }
        Ok(())
    }

    /// Inspect the common inventory without creating any counters.
    pub fn inspect_site(path: &Path) -> io::Result<serde_json::Value> {
        let path = path.canonicalize()?;
        let bytes = bounded_file(&path)?;
        let doc = match serde_json::from_slice::<Document>(&bytes) {
            Ok(doc) => doc,
            Err(_) => {
                let (plan, _, _, bound) = booking::load_bound(&path, &bytes)?;
                let worker = preflight(plan).map_err(io::Error::other)?;
                if worker.insufficient || worker.missing_limits {
                    return Err(bad());
                }
                let site = bound.ok_or_else(bad)?.site;
                Document { site: site.id, shared: site.shared }
            }
        };
        let (report, site) = Site::validate(doc)?;
        site.review(&path)?;
        Ok(serde_json::json!({"site":site.id,"inventory_blake2b_256":faster_hex::hex_string(&site.key),
            "owners":site.owners,"preflight":report}))
    }

    pub fn is_site(&self) -> bool {
        self.0.site.is_some()
    }

    pub fn open_site(path: &Path) -> io::Result<Self> {
        Self::open(path, false, false, false)?.1.filter(Self::is_site).ok_or_else(bad)
    }

    /// Explicit provisioning only. No initialisation once any transfer
    /// window has opened, including after local evidence loss.
    pub fn initialize_site(path: &Path, owner: &str, expected: &str) -> io::Result<String> {
        Self::initialize_site_at(path, owner, expected, now)
    }
    pub(super) fn initialize_site_at(
        path: &Path,
        owner: &str,
        expected: &str,
        clock: impl FnOnce() -> io::Result<u64>,
    ) -> io::Result<String> {
        let path = path.canonicalize()?;
        let (_, site) = Site::validate(serde_json::from_slice(&bounded_file(&path)?)?)?;
        let at = clock()?;
        if site.id != owner || site.key != pin(expected)? || site.shared.plan.transfers.iter().any(|t| t.release_ms <= at) {
            return Err(bad());
        }
        site.review(&path)?;
        let (_, run) = Self::open_inner(&path, false, true, false, Some((owner, site.key)))?;
        let run = run.ok_or_else(bad)?;
        Ok(faster_hex::hex_string(&run.0.site.as_ref().ok_or_else(bad)?.key))
    }
}
