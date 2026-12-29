//! Durable per-original opt-in for workers. The marker is an identity
//! fence. It never serves as an attempt counter or a chain clock.
use super::*;
use crate::{
    evidence::ClaimRoots,
    transport::{EvidenceProvider, ProviderSpecV1, open_providers_v1},
};
use kaspa_consensus_core::palw_attempt_v2::{PalwAttemptUnsignedV2, attempt_id_v2};
use kaspa_hashes::Hash64;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

pub(super) struct Origin {
    marker: PathBuf,
    id: Hash64,
}

fn regular(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        _ => Err(bad()),
    }
}

impl Origin {
    fn key(&self, inv: &Inventory, file: &File) -> io::Result<[u8; 32]> {
        let held = file.metadata()?;
        let named = regular(&inv.directory.join("spent"))?.ok_or_else(bad)?;
        if !held.is_file() || (held.dev(), held.ino()) != (named.dev(), named.ino()) || !fs::symlink_metadata(&inv.directory)?.is_dir()
        {
            return Err(bad());
        }
        // Preserve the existing archive marker encoding.
        Ok(digest(&borsh::to_vec(&(1u8, self.id, inv.hash, held.dev(), held.ino()))?))
    }
    fn persist(&self, inv: &Inventory, spent: &File) -> io::Result<()> {
        if regular(&self.marker)?.is_none() {
            let parent = self.marker.parent().ok_or_else(bad)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(&self.key(inv, spent)?)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&self.marker).map_err(|e| e.error)?;
            File::open(parent)?.sync_all()?;
        }
        self.verify(inv, spent)?;
        Ok(())
    }

    fn verify(&self, inv: &Inventory, spent: &File) -> io::Result<()> {
        let expected = self.key(inv, spent)?;
        let mut file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.marker)?;
        let m = file.metadata()?;
        let mut bytes = [0; 32];
        if !m.is_file() || m.len() != 32 {
            return Err(bad());
        }
        file.read_exact(&mut bytes)?;
        if bytes != expected || file.read(&mut [0])? != 0 {
            return Err(bad());
        }
        Ok(())
    }
}

impl Site {
    fn capture_routes(&self, specs: &[ProviderSpecV1], actual: Option<(Hash64, [u8; 32])>, spent: &[u8], now: u64) -> io::Result<()> {
        let peers: BTreeSet<_> = specs.iter().map(ProviderSpecV1::id).collect();
        if peers.is_empty() || peers.len() != specs.len() {
            return Err(bad());
        }
        let mut routes = BTreeMap::<Hash64, BTreeSet<(&str, bool)>>::new();
        let mut live = BTreeSet::new();
        for (i, path) in self.shared.paths.iter().enumerate() {
            let row = &self.shared.cold[path.cold];
            let t = &self.shared.plan.transfers[i];
            let off = PREFIX + i * SLOT;
            let used = u32::from_le_bytes(spent[off..off + 4].try_into().unwrap());
            self.validate_used(i, used, &spent[off + 4..off + SLOT])?;
            if used > t.attempts {
                return Err(bad());
            }
            if self.owners[i] != self.id || row.kind != "trace" || row.material != row.job {
                continue;
            }
            let Ok(claim) = row.material.parse::<Hash64>() else { continue };
            let peer = if path.upload { &t.to } else { &t.from };
            if row.material != claim.to_string() || !peers.contains(peer) || actual.is_some_and(|(id, _)| id != claim) {
                continue;
            }
            if actual.is_some_and(|(_, binding)| !self.matches(i, path.upload, binding)) {
                return Err(bad());
            }
            routes.entry(claim).or_default().insert((peer.as_str(), path.upload));
            if used < t.attempts && now < t.deadline_ms - t.tail_ms && (actual.is_none() || now >= t.release_ms) {
                live.insert((claim, peer.as_str(), path.upload));
            }
        }
        // Preserve the existing one-verified-copy threshold. An exhausted
        // peer may not strand another independent complete route.
        if !routes.iter().any(|(id, seen)| {
            seen.len() == peers.len() * 2
                && seen.iter().any(|&(peer, _)| live.contains(&(*id, peer, false)) && live.contains(&(*id, peer, true)))
        }) {
            return Err(bad());
        }
        Ok(())
    }

    pub(in crate::delivery::runtime) fn verify_origin(&self, inv: &Inventory, spent: &File) -> io::Result<()> {
        if let Some(origin) = &self.origin {
            origin.verify(inv, spent)?;
        }
        Ok(())
    }
}

impl DeliveryRun {
    fn attach_origin(
        mut self,
        marker: PathBuf,
        id: Hash64,
        check: impl FnOnce(&Site, &[u8], u64) -> io::Result<()>,
    ) -> io::Result<Self> {
        let origin = Origin { marker, id };
        let (spent, data, at) = self.read_spent(now)?;
        check(self.0.site.as_ref().ok_or_else(bad)?, &data, at)?;
        origin.persist(&self.0, &spent)?;
        Arc::get_mut(&mut self.0).ok_or_else(bad)?.site.as_mut().ok_or_else(bad)?.origin = Some(origin);
        Ok(self)
    }

    /// Pin a previously initialized inventory before the worker starts. A
    /// verified read-back consumes a separate reverse route on the same site.
    pub fn open_capture_worker(state: &Path, path: &Path, providers: &[ProviderSpecV1]) -> io::Result<Self> {
        let run = Self::open_site(path)?;
        let hash = faster_hex::hex_string(&run.0.hash);
        // The configuration fingerprint guards a same-plan meter reset.
        // The per-attempt marker below also persists across plan revisions.
        run.attach_origin(state.join(format!(".capture-plan-v1-{hash}.origin")), Hash64::default(), |site, spent, at| {
            site.capture_routes(providers, None, spent, at)
        })
    }

    pub fn capture_providers(
        run: Option<&Self>,
        state: &Path,
        claim: Hash64,
        attempt: &PalwAttemptUnsignedV2,
        specs: &[ProviderSpecV1],
    ) -> io::Result<Vec<Box<dyn EvidenceProvider>>> {
        if claim != attempt_id_v2(attempt) {
            return Err(bad());
        }
        let marker = state.join(format!(".capture-delivery-v1-{claim}.origin"));
        let Some(run) = run else {
            if regular(&marker)?.is_some() {
                return Err(bad());
            }
            return Ok(open_providers_v1(specs));
        };
        let roots = ClaimRoots {
            network_domain: attempt.network_domain,
            trace_root: attempt.trace_root,
            output_root: attempt.output_root,
            execution_root: attempt.execution_root,
            trace_chunk_count: attempt.trace_chunk_count,
            retention_deadline: attempt.trace_retention_daa,
        };
        let site = run.0.site.as_ref().ok_or_else(bad)?;
        let origin = site.origin.as_ref().ok_or_else(bad)?;
        let (spent, data, at) = run.read_spent(now)?;
        // Reject a stale inventory before pinning the per-attempt origin,
        // not only on the first provider I/O after handing out adapters.
        let binding = DeliveryTarget::Evidence(claim, roots).binding();
        site.capture_routes(specs, Some((claim, binding)), &data, at)?;
        origin.verify(&run.0, &spent)?;
        Origin { marker, id: claim }.persist(&run.0, &spent)?;
        // The ordinary evidence adapter binds the domain, three roots, chunk
        // count and original retention DAA to every actual PUT and GET.
        Ok(run.evidence(specs, claim, &roots))
    }

    pub(super) fn archive_site(directory: &Path, reservation: Hash64) -> io::Result<Option<Self>> {
        let path = directory.join("archive-delivery-v1.json");
        let marker = directory.join(format!(".archive-delivery-v1-{reservation}.origin"));
        if regular(&path)?.is_none() {
            if regular(&marker)?.is_some() {
                return Err(bad());
            }
            return match fs::symlink_metadata(directory.join("archive-delivery-v1.json.delivery-usage")) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
                Ok(_) => Err(bad()),
            };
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
        run.attach_origin(marker, reservation, |_, _, _| Ok(())).map(Some)
    }
}
