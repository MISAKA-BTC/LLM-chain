//! External Job admission to the same explicit inventory as the resident
//! workers. Reopen each owner's original meter in place, never provision a
//! meter at consent. Return identities for the existing local sign journal.
use super::*;
use std::os::unix::fs::MetadataExt;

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
    ) -> io::Result<((String, BTreeMap<String, String>), Vec<File>)> {
        let first = Self::open_meter(paths.first().ok_or_else(bad)?)?;
        let master = first.collection_site()?;
        if master.shared.placement.is_none() || paths.len() != master.owners.iter().collect::<BTreeSet<_>>().len() {
            return Err(bad());
        }
        let mut identities = BTreeMap::new();
        let mut ledgers = BTreeSet::new();
        // Exclude cooperating debits until the full set has been read.
        // try_lock never waits on another holder. This does not lock
        // clocks, files replicated elsewhere or external traffic.
        let mut guards = Vec::with_capacity(paths.len());
        let mut observe = |run: &Self| -> io::Result<()> {
            let site = run.collection_site()?;
            if site.key != master.key || identities.contains_key(&site.id) {
                return Err(bad());
            }
            let (lock, data, at) = run.read_spent(&clock)?;
            site.check_external_site(&run.0.plan, Some((offer, reviewed_bytes)))?;
            // Reviewed turns never belong to native slots (delegations).
            if run.0.site.is_some() {
                for (i, route) in site.shared.paths.iter().enumerate() {
                    let off = PREFIX + i * SLOT;
                    let uses = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
                    site.validate_used(i, uses, &data[off + 4..off + SLOT])?;
                    if uses > site.shared.plan.transfers[i].attempts || (uses != 0 && site.shared.cold[route.cold].job == offer) {
                        return Err(bad());
                    }
                }
            }
            run.check_remaining(&data, at, Some(offer), None)?;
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
            guards.push(lock);
            Ok(())
        };
        observe(&first)?;
        for path in &paths[1..] {
            observe(&Self::open_meter(path)?)?;
        }
        Ok(((faster_hex::hex_string(&master.key), identities), guards))
    }
}
