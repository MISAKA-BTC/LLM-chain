//! Existing Unix-ms transfer inventory only. A debit precedes provider I/O.
//! A durable read receipt is a historical observation of the entire validated
//! fetch, never a statement about present availability or a consensus clock.
use super::*;
use crate::{
    evidence::{ClaimRoots, EvidenceManifestV1, FetchReport, ManifestLimits},
    public_material::{FetchedArtifactV1, fetch_artifact_v1},
    transport::{EvidenceProvider, ProviderSpecV1, PublishReportV1, fetch_claim_material_any, publish_from_provider_v1},
};
use kaspa_hashes::Hash64;

#[derive(Clone, Copy)]
pub enum DeliveryTarget {
    Evidence(Hash64, ClaimRoots),
    Artifact(Hash64, Hash64, Hash64, Option<Hash64>),
}
impl DeliveryTarget {
    fn job(self) -> String {
        match self {
            Self::Evidence(claim, _) => claim,
            Self::Artifact(_, _, root, _) => root,
        }
        .to_string()
    }
    // Preserve the deployed provider's byte encoding, including the optional
    // kernel and original retention deadline. A job string alone cannot bind it.
    pub(super) fn binding(self) -> [u8; 32] {
        let bytes = match self {
            Self::Evidence(claim, r) => borsh::to_vec(&(
                0u8,
                claim,
                r.network_domain,
                r.trace_root,
                r.output_root,
                r.execution_root,
                r.trace_chunk_count,
                r.retention_deadline,
            )),
            Self::Artifact(network, class, root, kernel) => borsh::to_vec(&(1u8, network, class, root, kernel)),
        };
        digest(&bytes.expect("fixed delivery identity"))
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryUsage {
    pub job: String,
    pub plan_digest: String,
    pub usage_digest: String,
    pub binding_digest: String,
    pub last_inventory_debit_unix_ms: Option<String>,
    pub charged_attempts: String,
    pub unused_attempts: String,
    pub charged_wire_allowance_bytes: String,
    pub validated_fetch_observed: bool,
    /// May refer to a pre-existing verified destination. Never add its
    /// length to transfer counters or infer that a body was downloaded.
    pub verified_container_digest: Option<Hash64>,
    pub resident_lane: Option<String>,
    /// First manifest seen during a full verified publisher read-back.
    /// No current provider identity, copy count or permission is implied.
    pub first_verified_publish_manifest: Option<Hash64>,
    pub slots: Vec<SlotUse>,
    #[serde(skip)]
    pub scope: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotUse {
    pub index: usize,
    pub charged: u32,
    pub unused: u32,
    pub unmeasured_attempts: u32,
    /// None means the measurement lease was busy. An empty array means
    /// no durable sample was observed, even for a charged attempt.
    pub observed: Option<Vec<serde_json::Value>>,
    pub release_unix_ms: String,
    pub transfer_end_exclusive_unix_ms: String,
}

fn refuse(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn regular(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(refuse("expected a regular delivery record"));
    }
    Ok(())
}
fn uses(data: &[u8], index: usize) -> u32 {
    let off = PREFIX + index * SLOT;
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}

impl Inventory {
    // The spent file lock serializes this update with the persistent debit.
    // A checkpoint may advance concurrently on another reader, but none of
    // its prior uses can disappear or change identity after reopening.
    pub(super) fn advance_floor(&self, data: &[u8]) -> io::Result<()> {
        let mut floor = self.floor.lock().map_err(|_| refuse("delivery usage comparison interrupted"))?;
        if !floor.is_empty() {
            let time = |v: &[u8]| u64::from_le_bytes(v[32..PREFIX].try_into().unwrap());
            if time(data) < time(&floor)
                || (0..self.transfers.len()).any(|i| {
                    let off = PREFIX + i * SLOT;
                    let prior = uses(&floor, i);
                    uses(data, i) < prior || (prior > 0 && floor[off + 4..off + SLOT] != data[off + 4..off + SLOT])
                })
            {
                return Err(refuse("delivery counters or binding regressed since the retained checkpoint"));
            }
        }
        floor.clear();
        floor.extend_from_slice(data);
        Ok(())
    }

    pub(super) fn read_spent(&self, write: bool) -> io::Result<(File, Vec<u8>)> {
        if !fs::symlink_metadata(&self.directory)?.is_dir() {
            return Err(refuse("missing original usage directory"));
        }
        let path = self.directory.join("spent");
        regular(&path)?;
        let mut file = File::options().read(true).write(write).open(path)?;
        if write {
            file.try_lock().map_err(io::Error::from)?
        } else {
            file.try_lock_shared().map_err(io::Error::from)?
        }
        regular(&self.plan)?;
        let raw = bounded_file(&self.plan)?;
        let hash = if self.lanes.is_empty() { digest(&raw) } else { booking::hash(&self.plan, &raw)? };
        if hash != self.hash {
            return Err(refuse("delivery scope or plan changed"));
        }
        let mut data = vec![0; PREFIX + self.transfers.len() * SLOT];
        let mut sum = [0; 32];
        file.read_exact(&mut data)?;
        file.read_exact(&mut sum)?;
        if file.read(&mut [0])? != 0 || digest(&data) != sum || data[..32] != self.hash {
            return Err(refuse("delivery usage checksum or original plan mismatch"));
        }
        let mut jobs = std::collections::BTreeMap::new();
        for (i, t) in self.transfers.iter().enumerate() {
            let count = uses(&data, i);
            let off = PREFIX + i * SLOT;
            let key = &data[off + 4..off + SLOT];
            if count > t.attempts
                || (count == 0) != (key == [0u8; 32])
                || count > 0 && jobs.insert(&t.job, key).is_some_and(|old| old != key)
            {
                return Err(refuse("inconsistent delivery counter or material binding"));
            }
        }
        self.advance_floor(&data)?;
        Ok((file, data))
    }
    fn report(&self, job: String, binding: [u8; 32], data: &[u8]) -> io::Result<DeliveryUsage> {
        let mut charged = 0u64;
        let mut unused = 0u64;
        let mut wire = 0u128;
        let mut slots = vec![];
        for (i, t) in self.transfers.iter().enumerate().filter(|(_, t)| t.job == job) {
            if !self.lanes.is_empty() && self.lanes[i] != self.lane {
                continue;
            }
            let count = uses(data, i);
            let off = PREFIX + i * SLOT;
            let (unmeasured_attempts, observed) = if count > 0 {
                let path = self.directory.join(i.to_string());
                regular(&path)?;
                if data[off + 4..off + SLOT] != binding {
                    return Err(refuse("charged material differs from requested identity"));
                }
                let mut file = File::open(path)?;
                match file.try_lock_shared() {
                    Ok(()) => {
                        let totals = usage::Totals::load(&mut file, self.hash, i, binding, count)?;
                        let (missing, rows) = totals.observation(count)?;
                        (missing, Some(rows))
                    }
                    Err(TryLockError::WouldBlock) => (count, None),
                    Err(e) => return Err(e.into()),
                }
            } else {
                (0, Some(Vec::new()))
            };
            charged += u64::from(count);
            unused += u64::from(t.attempts - count);
            wire += u128::from(count) * (u128::from(t.canonical_bytes) + u128::from(t.framing_and_openings));
            slots.push(SlotUse {
                index: i,
                charged: count,
                unused: t.attempts - count,
                unmeasured_attempts,
                observed,
                release_unix_ms: t.release_ms.to_string(),
                transfer_end_exclusive_unix_ms: (t.deadline_ms - t.tail_ms).to_string(),
            });
        }
        if slots.is_empty() {
            return Err(refuse("delivery inventory does not contain this job"));
        }
        let at = u64::from_le_bytes(data[32..PREFIX].try_into().unwrap());
        Ok(DeliveryUsage {
            job,
            plan_digest: faster_hex::hex_string(&self.hash),
            usage_digest: faster_hex::hex_string(&digest(data)),
            binding_digest: faster_hex::hex_string(&binding),
            scope: self.scope.clone(),
            slots,
            charged_attempts: charged.to_string(),
            unused_attempts: unused.to_string(),
            charged_wire_allowance_bytes: wire.to_string(),
            last_inventory_debit_unix_ms: (at != 0).then(|| at.to_string()),
            validated_fetch_observed: false,
            verified_container_digest: None,
            resident_lane: (!self.lanes.is_empty()).then(|| match self.lane {
                booking::PRODUCER => "producer".to_string(),
                booking::OWNER => "owner".to_string(),
                n => n.to_string(),
            }),
            first_verified_publish_manifest: None,
        })
    }
}

enum Observation {
    Inspect,
    Fetch,
    Published(Hash64),
    #[cfg(unix)]
    Container(Hash64),
}

impl DeliveryRun {
    /// The retained digest covers all counters in the shared inventory.
    pub fn resume(path: &Path, expected: &str) -> io::Result<(Report, Self)> {
        let (report, run) = Self::open(path, false, false, false)?;
        let run = run.ok_or_else(|| refuse("insufficient or unknown delivery capacity"))?;
        run.check_usage(expected)?;
        Ok((report, run))
    }
    pub fn check_usage(&self, expected: &str) -> io::Result<()> {
        let (_lock, data) = self.0.read_spent(false)?;
        if faster_hex::hex_string(&digest(&data)) != expected {
            return Err(refuse("delivery usage differs from the saved checkpoint"));
        }
        Ok(())
    }
    pub fn observe_usage(&self, target: DeliveryTarget) -> io::Result<DeliveryUsage> {
        self.snapshot(target, Observation::Inspect)
    }
    /// Never create a usage directory, acquire a transfer slot or refill a
    /// budget during a status read. Slot indices identify rows without paths.
    pub fn inspect(path: &Path, target: DeliveryTarget) -> io::Result<DeliveryUsage> {
        let (_, run) = Self::open(path, false, false, false)?;
        run.ok_or_else(|| refuse("original inventory lacks capacity bounds"))?.snapshot(target, Observation::Inspect)
    }
    #[cfg(unix)]
    pub(crate) fn record_verified_container(
        &self,
        network: Hash64,
        class: Hash64,
        root: Hash64,
        file: Hash64,
    ) -> io::Result<DeliveryUsage> {
        if self.0.selected.is_none() {
            return Err(refuse("selected container inventory required"));
        }
        self.snapshot(DeliveryTarget::Artifact(network, class, root, None), Observation::Container(file))
    }
    fn snapshot(&self, target: DeliveryTarget, observation: Observation) -> io::Result<DeliveryUsage> {
        let inv = &self.0;
        let (_guard, data) = inv.read_spent(!matches!(observation, Observation::Inspect))?;
        let slot = (target.job(), target.binding());
        #[cfg(unix)]
        let slot = match target {
            DeliveryTarget::Artifact(network, class, root, _) => self.asset_slot(network, class, root)?.unwrap_or(slot),
            DeliveryTarget::Evidence(..) if !inv.lanes.is_empty() => {
                return Err(refuse("resident schedule requires the selected artifact"));
            }
            _ => slot,
        };
        let mut report = inv.report(slot.0, slot.1, &data)?;
        report.validated_fetch_observed = self
            .marker(target, &report, "verified-fetch-v1", 0, matches!(observation, Observation::Fetch).then_some(&[][..]))?
            .is_some();
        #[cfg(unix)]
        if inv.selected.is_some() && matches!(target, DeliveryTarget::Artifact(_, _, _, None)) {
            let file = match observation {
                Observation::Container(h) => Some(h.as_bytes()),
                _ => None,
            };
            if let Some(bytes) = self.marker(target, &report, "verified-container-v1", 64, file.as_ref().map(|v| &v[..]))? {
                report.verified_container_digest =
                    Some(Hash64::from_bytes(bytes.try_into().map_err(|_| refuse("invalid container digest"))?));
            }
        }
        if matches!(target, DeliveryTarget::Evidence(..)) {
            let manifest = match observation {
                Observation::Published(id) => Some(id.as_bytes()),
                _ => None,
            };
            if let Some(bytes) = self.marker(target, &report, "verified-publish-v1", 64, manifest.as_ref().map(|v| &v[..]))? {
                report.first_verified_publish_manifest =
                    Some(Hash64::from_bytes(bytes.try_into().map_err(|_| refuse("invalid manifest id"))?));
            }
        }
        Ok(report)
    }

    // Under the same spent lock, maintain a separate first observation for
    // each operation. A crash after debit but before read-back proves neither.
    fn marker(
        &self,
        target: DeliveryTarget,
        report: &DeliveryUsage,
        name: &str,
        size: usize,
        write: Option<&[u8]>,
    ) -> io::Result<Option<Vec<u8>>> {
        let inv = &self.0;
        // Resident rows share one execution binding, but verified reads
        // belong to one producer or reader and one optional kernel pin.
        let suffix = if inv.lanes.is_empty() {
            String::new()
        } else {
            format!("-{}-{}", inv.lane, faster_hex::hex_string(&target.binding()))
        };
        let path = inv.directory.join(format!("{name}-{}{suffix}", report.binding_digest));
        let mut receipt = name.as_bytes().to_vec();
        receipt.extend_from_slice(&inv.hash);
        receipt.extend_from_slice(&target.binding());
        if !inv.lanes.is_empty() {
            receipt.extend_from_slice(report.binding_digest.as_bytes());
            receipt.extend_from_slice(&inv.lane.to_le_bytes());
        }
        let prefix = receipt.len();
        for slot in &report.slots {
            receipt.extend_from_slice(&slot.charged.to_le_bytes());
        }
        let counter_end = receipt.len();
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => {
                let old = bounded_file(&path)?;
                let end = counter_end + size;
                if old.len() != end + 32 || old[..prefix] != receipt[..prefix] || old[end..] != digest(&old[..end]) {
                    return Err(refuse("different or incomplete local delivery receipt"));
                }
                let mut any = false;
                for (slot, raw) in report.slots.iter().zip(old[prefix..counter_end].chunks_exact(4)) {
                    let prior = u32::from_le_bytes(raw.try_into().unwrap());
                    if prior > slot.charged {
                        return Err(refuse("delivery counters precede the verified operation"));
                    }
                    any |= prior > 0;
                }
                if !any {
                    return Err(refuse("delivery receipt without charged transfers"));
                }
                Ok(Some(old[counter_end..end].to_vec()))
            }
            Ok(_) => Err(refuse("invalid local delivery record")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let Some(payload) = write else { return Ok(None) };
                if payload.len() != size || report.slots.iter().all(|s| s.charged == 0) {
                    return Err(refuse("invalid verified delivery receipt or missing charges"));
                }
                receipt.extend_from_slice(payload);
                let mut f = File::options().write(true).create_new(true).open(&path)?;
                save(&mut f, &receipt)?;
                File::open(&inv.directory)?.sync_all()?;
                Ok(Some(payload.to_vec()))
            }
            Err(e) => Err(e),
        }
    }

    /// Retain the ordinary per-provider result even if local observation
    /// fails after publication. Never infer a retry from a missing marker.
    pub fn publish_evidence(
        &self,
        specs: &[ProviderSpecV1],
        claim: Hash64,
        manifest: &EvidenceManifestV1,
        source: &dyn EvidenceProvider,
    ) -> Result<(PublishReportV1, io::Result<DeliveryUsage>), String> {
        let roots = ClaimRoots {
            network_domain: manifest.network_domain,
            trace_root: manifest.trace_root,
            output_root: manifest.output_root,
            execution_root: manifest.execution_root,
            trace_chunk_count: manifest.trace_chunk_count,
            retention_deadline: manifest.retention_until_daa,
        };
        let target = DeliveryTarget::Evidence(claim, roots);
        self.snapshot(target, Observation::Inspect).map_err(|e| e.to_string())?;
        let opened = self.evidence(specs, claim, &roots);
        let providers: Vec<_> = opened.iter().map(|p| p.as_ref()).collect();
        let published = publish_from_provider_v1(&claim.to_string(), manifest, source, &providers)?;
        let observation =
            if published.verified_copies() > 0 { Observation::Published(published.manifest_id) } else { Observation::Inspect };
        let usage = self.snapshot(target, observation);
        Ok((published, usage))
    }

    /// Confirm the manifest and every leaf locally. The separate kernel
    /// binding verdict and the presence of a saved container remain distinct.
    pub fn fetch_artifact(
        &self,
        specs: &[ProviderSpecV1],
        network: Hash64,
        class: Hash64,
        root: Hash64,
        kernel: Option<Hash64>,
    ) -> Result<(FetchedArtifactV1, io::Result<DeliveryUsage>), String> {
        let target = DeliveryTarget::Artifact(network, class, root, kernel);
        self.snapshot(target, Observation::Inspect).map_err(|e| e.to_string())?;
        let opened = self.artifact(specs, network, class, root, kernel);
        let providers: Vec<_> = opened.iter().map(|p| p.as_ref()).collect();
        let fetched = fetch_artifact_v1(&providers, network, class, root, kernel, class).map_err(|e| e.to_string())?;
        let usage = self.snapshot(target, Observation::Fetch);
        Ok((fetched, usage))
    }
    pub fn fetch_evidence(
        &self,
        specs: &[ProviderSpecV1],
        claim: Hash64,
        roots: &ClaimRoots,
    ) -> Result<(Vec<u8>, FetchReport, io::Result<DeliveryUsage>), String> {
        let target = DeliveryTarget::Evidence(claim, *roots);
        self.snapshot(target, Observation::Inspect).map_err(|e| e.to_string())?;
        let opened = self.evidence(specs, claim, roots);
        let providers: Vec<_> = opened.iter().map(|p| p.as_ref()).collect();
        let (bytes, report) = fetch_claim_material_any(&providers, &claim.to_string(), roots, &ManifestLimits::default(), claim)
            .map_err(|e| e.to_string())?;
        let usage = self.snapshot(target, Observation::Fetch);
        Ok((bytes, report, usage))
    }
}
