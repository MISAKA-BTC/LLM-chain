//! Endpoint adapters are installed only for an explicitly metered run.
//! Keep the ordinary root, manifest, read-back and chunk validators.
use super::{DeliveryRun, Grant, Measurement, digest, now};
use crate::{
    evidence::{
        ChunkProvider, ChunkReadError, ClaimRoots, EvidenceManifestV1, ManifestLimits, ProviderError,
        fs::{self, FsProvider},
    },
    public_material::MaterialProvider,
    transport::{CurlHttp, EvidenceProvider, HttpProvider, HttpResponse, HttpTransport, MANIFEST_MAX_BYTES, ProviderSpecV1, StdHttp},
};
use kaspa_hashes::Hash64;
use std::sync::Arc;
mod site_material;

#[derive(Clone)]
struct Gate {
    run: DeliveryRun,
    job: String,
    binding: [u8; 32],
    peer: String,
}

fn refused(e: impl ToString) -> ProviderError {
    ProviderError(e.to_string())
}
impl Gate {
    fn call<T>(
        &self,
        upload: bool,
        minimum: u64,
        op: impl FnOnce(&Grant, &mut Measurement) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let grant = self.run.reserve_at(&self.job, self.binding, &self.peer, upload, minimum, now).map_err(refused)?;
        let mut m = Measurement::default();
        let out = op(&grant, &mut m);
        grant.finish(m, out.is_ok(), now().map_err(refused)?).map_err(refused)?;
        out
    }
    fn http(&self) -> HttpProvider {
        HttpProvider::with_transport(self.peer.clone(), Arc::new(self.clone()))
    }
}

impl HttpTransport for Gate {
    fn request(&self, method: &str, url: &str, body: Option<&[u8]>, maximum: usize) -> Result<HttpResponse, String> {
        if !url.strip_prefix(&self.peer).is_some_and(|tail| tail.starts_with('/'))
            || !matches!((method, body), ("GET", None) | ("PUT", Some(_)))
        {
            return Err("request outside the metered provider".into());
        }
        let bytes = body.map_or(0, |b| b.len());
        self.call(body.is_some(), bytes as u64, |grant, m| {
            let cap = if body.is_some() { grant.reply_cap } else { grant.cap };
            if cap == 0 {
                return Err(refused("no reply allowance in the original plan"));
            }
            let result = if url.starts_with("https://") {
                CurlHttp::default().measured(method, url, body, maximum.min(cap), Some(m))
            } else {
                StdHttp::default().measured(method, url, body, maximum.min(cap), m)
            }
            .map_err(refused)?;
            m.rejected = !(200..300).contains(&result.status);
            Ok(result)
        })
        .map_err(|e| e.0)
    }
}

struct Directory(Gate, FsProvider);
impl MaterialProvider for Directory {
    fn material_id(&self) -> String {
        self.1.material_id()
    }
    fn get(&self, path: &str, max: usize) -> Result<Option<Vec<u8>>, ProviderError> {
        self.0.call(false, 1, |g, m| {
            let result = self.1.get(path, max.min(g.cap))?;
            m.received = result.as_ref().map_or(0, |v| v.len() as u64);
            m.rejected = result.is_none();
            Ok(result)
        })
    }
    fn put(&self, path: &str, bytes: &[u8]) -> Result<(), ProviderError> {
        self.0.call(true, bytes.len() as u64, |_, sample| {
            self.1.put(path, bytes)?;
            sample.sent = bytes.len() as u64;
            Ok(())
        })
    }
}
impl ChunkProvider for Directory {
    fn provider_id(&self) -> &str {
        self.1.provider_id()
    }
    fn fetch_chunk(&self, id: Hash64, index: u32) -> Result<Vec<u8>, ProviderError> {
        self.0.call(false, 1, |g, m| {
            let bytes = self
                .1
                .fetch_chunk_expected(id, index, g.cap.min(ManifestLimits::default().max_chunk_bytes as usize) as u32)
                .map_err(refused)?;
            m.received = bytes.len() as u64;
            Ok(bytes)
        })
    }
    fn fetch_chunk_expected(&self, id: Hash64, index: u32, len: u32) -> Result<Vec<u8>, ChunkReadError> {
        let grant = self.0.run.reserve_at(&self.0.job, self.0.binding, &self.0.peer, false, u64::from(len), now).map_err(refused)?;
        let out = self.1.fetch_chunk_expected(id, index, len);
        let mut m = Measurement::default();
        if let Ok(bytes) = &out {
            m.received = bytes.len() as u64;
        }
        grant.finish(m, out.is_ok(), now().map_err(refused)?).map_err(refused)?;
        out
    }
}
impl EvidenceProvider for Directory {
    fn manifest_for(&self, claim: &str) -> Result<Option<EvidenceManifestV1>, ProviderError> {
        self.0.call(false, 1, |g, m| {
            let path = fs::manifest_path(&self.1.root, claim);
            match fs::read_bounded_file(&path, g.cap.min(MANIFEST_MAX_BYTES)) {
                Ok(bytes) => {
                    m.received = bytes.len() as u64;
                    borsh::from_slice(&bytes).map(Some).map_err(refused)
                }
                Err(fs::BoundedFileError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    m.rejected = true;
                    Ok(None)
                }
                Err(e) => Err(refused(e)),
            }
        })
    }
    fn put_chunk(&self, id: Hash64, index: u32, bytes: &[u8]) -> Result<(), ProviderError> {
        self.0.call(true, bytes.len() as u64, |_, sample| {
            self.1.put_chunk(id, index, bytes)?;
            sample.sent = bytes.len() as u64;
            Ok(())
        })
    }
    fn put_manifest(&self, claim: &str, m: &EvidenceManifestV1) -> Result<(), ProviderError> {
        self.0.call(true, borsh::object_length(m).map_err(refused)? as u64, |_, sample| {
            self.1.put_manifest(claim, m)?;
            sample.sent = borsh::object_length(m).map_err(refused)? as u64;
            Ok(())
        })
    }
    fn try_reuse_manifest(&self, claim: &str, m: &EvidenceManifestV1) -> bool {
        let Ok(Some(old)) = self.manifest_for(claim) else { return false };
        if !fs::is_retention_extension(old, m) {
            return false;
        }
        let Ok(size) = borsh::object_length(m) else { return false };
        // A later horizon changes the manifest ID. The ordinary directory
        // writer must verify and link the old chunks under that ID first.
        self.0
            .call(true, size as u64, |grant, sample| {
                let installed = fs::try_extend_provider_manifest(
                    &self.1.root,
                    claim,
                    m,
                    &ManifestLimits::default(),
                    |_| Ok(()),
                    || grant.check(now()?),
                )
                .map_err(refused)?;
                if installed {
                    sample.sent = size as u64;
                }
                sample.rejected = !installed;
                Ok(installed)
            })
            .unwrap_or(false)
    }
    fn list_redemptions(&self) -> Result<Vec<String>, ProviderError> {
        Err(refused("outside evidence plan"))
    }
    fn get_redemption(&self, _: &str) -> Result<Option<Vec<u8>>, ProviderError> {
        Err(refused("outside evidence plan"))
    }
    fn put_redemption(&self, _: &str, _: &[u8]) -> Result<(), ProviderError> {
        Err(refused("outside evidence plan"))
    }
}

impl DeliveryRun {
    pub fn evidence(&self, specs: &[ProviderSpecV1], claim: Hash64, roots: &ClaimRoots) -> Vec<Box<dyn EvidenceProvider>> {
        let binding = digest(
            &borsh::to_vec(&(
                0u8,
                claim,
                roots.network_domain,
                roots.trace_root,
                roots.output_root,
                roots.execution_root,
                roots.trace_chunk_count,
                roots.retention_deadline,
            ))
            .expect("fixed claim identity"),
        );
        specs
            .iter()
            .filter(|_| self.0.site.as_ref().is_none_or(|site| site.material_kind(&claim.to_string()) == Some("trace")))
            .map(|spec| -> Box<dyn EvidenceProvider> {
                let gate = Gate { run: self.clone(), job: claim.to_string(), binding, peer: spec.id() };
                match spec {
                    ProviderSpecV1::Dir(path) => Box::new(Directory(gate, FsProvider::new(path))),
                    ProviderSpecV1::Http(_) => Box::new(gate.http()),
                }
            })
            .collect()
    }
    pub fn artifact(
        &self,
        specs: &[ProviderSpecV1],
        network: Hash64,
        class: Hash64,
        root: Hash64,
        kernel: Option<Hash64>,
    ) -> Vec<Box<dyn MaterialProvider>> {
        let binding = digest(&borsh::to_vec(&(1u8, network, class, root, kernel)).expect("fixed artifact identity"));
        let job = root.to_string();
        #[cfg(unix)]
        let (job, binding) = match self.asset_slot(network, class, root) {
            Ok(Some(slot)) => slot,
            Ok(None) => (job, binding),
            Err(_) => return Vec::new(),
        };
        if self.0.common.is_some() && kernel.is_some() {
            // The common worker forecast binds the native model only.
            return Vec::new();
        }
        specs
            .iter()
            .map(|spec| -> Box<dyn MaterialProvider> {
                let gate = Gate { run: self.clone(), job: job.clone(), binding, peer: spec.id() };
                if self.is_site() || self.0.common.is_some() {
                    return site_material::artifact(gate, spec, class, root, kernel);
                }
                match spec {
                    ProviderSpecV1::Dir(path) => Box::new(Directory(gate, FsProvider::new(path))),
                    ProviderSpecV1::Http(_) => Box::new(gate.http()),
                }
            })
            .collect()
    }
}
