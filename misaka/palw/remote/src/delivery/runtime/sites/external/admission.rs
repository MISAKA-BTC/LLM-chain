//! External Job admission to the same explicit inventory as the resident
//! workers. Reopen each owner's original meter in place, never provision a
//! meter at consent. Return identities for the existing local sign journal.
use super::*;
use serde_json::Value;
use std::os::unix::fs::MetadataExt;

type Owners = (String, BTreeMap<String, String>);

impl DeliveryRun {
    /// Call after Schedule::assess of the same raw bytes. Repeat immediately
    /// before signing and sending and compare the complete returned pair.
    /// The paths must be the actual mounted meters, not exported summaries.
    /// No chain clock, holder independence or atomic distributed lock implied.
    pub fn check_external_sites(
        paths: &[PathBuf],
        offer: &str,
        reviewed_bytes: &[u8],
    ) -> io::Result<(String, BTreeMap<String, String>)> {
        Self::guard_external_sites(paths, offer, reviewed_bytes).map(|(binding, _)| binding)
    }

    /// Observe all original owners after admission, including charged,
    /// interrupted or expired transfers. The binding must still be compared
    /// with the original local pins. This read grants no retry or release.
    pub fn observed_external_sites(paths: &[PathBuf], offer: &str, reviewed_bytes: &[u8]) -> io::Result<(Owners, Value)> {
        let (binding, _guards, report) = Self::read_sites_at(paths, offer, reviewed_bytes, now, false)?;
        Ok((binding, report))
    }

    /// Retain the checked meters through the local signing or dispatch
    /// transition. Release before any network call. The guard grants no I/O.
    pub fn guard_external_sites(
        paths: &[PathBuf],
        offer: &str,
        reviewed_bytes: &[u8],
    ) -> io::Result<((String, BTreeMap<String, String>), impl Send + 'static)> {
        Self::guard_sites_at(paths, offer, reviewed_bytes, now)
    }

    #[cfg(test)]
    pub(in crate::delivery::runtime::sites) fn check_external_sites_at(
        paths: &[PathBuf],
        offer: &str,
        reviewed_bytes: &[u8],
        clock: impl Fn() -> io::Result<u64>,
    ) -> io::Result<(String, BTreeMap<String, String>)> {
        Self::guard_sites_at(paths, offer, reviewed_bytes, clock).map(|(binding, _)| binding)
    }

    pub(in crate::delivery::runtime::sites) fn guard_sites_at(
        paths: &[PathBuf],
        offer: &str,
        reviewed_bytes: &[u8],
        clock: impl Fn() -> io::Result<u64>,
    ) -> io::Result<(Owners, Vec<File>)> {
        let (binding, guards, _) = Self::read_sites_at(paths, offer, reviewed_bytes, clock, true)?;
        Ok((binding, guards))
    }

    fn read_sites_at(
        paths: &[PathBuf],
        offer: &str,
        reviewed_bytes: &[u8],
        clock: impl Fn() -> io::Result<u64>,
        admission: bool,
    ) -> io::Result<(Owners, Vec<File>, Value)> {
        let first = Self::open_meter(paths.first().ok_or_else(bad)?)?;
        let master = first.collection_site()?;
        if master.shared.placement.is_none() || paths.len() != master.owners.iter().collect::<BTreeSet<_>>().len() {
            return Err(bad());
        }
        let mut usage = collect::Combined::default();
        let mut observed = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let mut ledgers = BTreeSet::new();
        // Exclude cooperating debits until the full set has been read.
        // try_lock never waits on another holder. This does not lock
        // clocks, files replicated elsewhere or external traffic.
        let mut guards = Vec::with_capacity(paths.len());
        let mut pinned = Vec::with_capacity(paths.len());
        let mut last_read = 0;
        let mut latest_start = u64::MAX;
        let mut observe = |run: &Self| -> io::Result<()> {
            let site = run.collection_site()?;
            if site.key != master.key || identities.contains_key(&site.id) {
                return Err(bad());
            }
            let (lock, data, at) = run.read_spent(&clock)?;
            site.check_external_site(&run.0.plan, Some((offer, reviewed_bytes)))?;
            // Reviewed turns never belong to native slots (delegations).
            if admission && run.0.site.is_some() {
                for (i, route) in site.shared.paths.iter().enumerate() {
                    let off = PREFIX + i * SLOT;
                    let uses = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    site.validate_used(i, uses, &data[off + 4..off + SLOT])?;
                    if uses > site.shared.plan.transfers[i].attempts || (uses != 0 && site.shared.cold[route.cold].job == offer) {
                        return Err(bad());
                    }
                }
            }
            if admission {
                if at < last_read {
                    return Err(bad());
                }
                last_read = at;
                latest_start = latest_start.min(run.remaining_until(&data, at, Some(offer), None)?);
            } else {
                // Reviewed slots cannot be delegated to resident meters.
                // Other Job owners still need an original spent file and
                // a valid binding. Do not reenter resume_selected under
                // their debit locks or project native slots as review turns.
                let local = run.0.site.is_some();
                if !local && run.0.transfers.iter().any(|row| row.job == offer) {
                    return Err(bad());
                }
                let report = run.usage_held(&data, at, |i| local && site.shared.cold[site.shared.paths[i].cold].job == offer)?;
                usage.append_rows(site, report)?;
                observed.insert(site.id.clone(), at);
            }
            let held = lock.metadata()?;
            let named = fs::symlink_metadata(run.directory().join("spent"))?;
            let id = (held.dev(), held.ino());
            if !held.is_file()
                || !named.is_file()
                || !fs::symlink_metadata(run.directory())?.is_dir()
                || id != (named.dev(), named.ino())
                || !ledgers.insert(id)
            {
                return Err(bad());
            }
            // Mutable counters are not part of the identity. Other Jobs
            // keep running and their remaining work is reassessed above.
            let owner = digest(&borsh::to_vec(&(run.0.hash, run.0.plan.as_os_str().as_encoded_bytes(), id))?);
            identities.insert(site.id.clone(), faster_hex::hex_string(&owner));
            pinned.push((run.directory().to_owned(), id));
            guards.push(lock);
            Ok(())
        };
        observe(&first)?;
        for path in &paths[1..] {
            observe(&Self::open_meter(path)?)?;
        }
        // A lock protects the opened file, not the name. A later site
        // may take time to read, or an earlier ledger may be replaced.
        for (directory, id) in pinned {
            let named = fs::symlink_metadata(directory.join("spent"))?;
            if !named.is_file() || (named.dev(), named.ino()) != id || !fs::symlink_metadata(&directory)?.is_dir() {
                return Err(bad());
            }
        }
        let report = if admission {
            let final_at = clock()?;
            if !(last_read..=latest_start).contains(&final_at) {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "shared capacity changed while acquiring site meters"));
            }
            Value::Null
        } else {
            let mut report = Self::project_job(master, offer, usage, observed)?;
            report["placement"] = master.shared.placement.as_ref().ok_or_else(bad)?.inspect(&master.shared)?;
            report
        };
        Ok(((faster_hex::hex_string(&master.key), identities), guards, report))
    }
}
