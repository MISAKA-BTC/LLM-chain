//! Resolve the existing canonical layout before touching the peer. This
//! adapter is underneath the ordinary manifest/opening validators.
use super::*;
use crate::public_material::{
    artifact_manifest_path, is_material_path, is_public_original_manifest_path, is_public_original_replay_path,
};

enum Identity {
    Artifact { class: Hash64, root: Hash64, kernel: Option<Hash64> },
    Original(Hash64),
}
struct Source {
    gate: Gate,
    spec: ProviderSpecV1,
    id: Identity,
}

pub(super) fn artifact(
    gate: Gate,
    spec: &ProviderSpecV1,
    class: Hash64,
    root: Hash64,
    kernel: Option<Hash64>,
) -> Box<dyn MaterialProvider> {
    Box::new(Source { gate, spec: spec.clone(), id: Identity::Artifact { class, root, kernel } })
}

impl DeliveryRun {
    /// Supply an existing public-original or held-material reader. Each path
    /// carries its own row(s) under a common parent Job. Never mint on a miss.
    pub fn site_material(&self, spec: &ProviderSpecV1, original: Hash64) -> std::io::Result<Box<dyn MaterialProvider>> {
        if !self.is_site() {
            return Err(std::io::Error::other("a metered site inventory is required"));
        }
        Ok(Box::new(Source {
            gate: Gate { run: self.clone(), job: String::new(), binding: [0; 32], peer: spec.id() },
            spec: spec.clone(),
            id: Identity::Original(original),
        }))
    }
}

impl Source {
    fn checked(&self, path: &str) -> Result<Box<dyn MaterialProvider>, ProviderError> {
        let mut gate = self.gate.clone();
        let site = gate.run.0.site.as_ref().or_else(|| gate.run.0.common.as_ref().map(|c| &c.site))
            .ok_or_else(|| refused("missing site inventory"))?;
        let wrong = || refused("material path differs from the original site allocation");
        match &self.id {
            Identity::Artifact { class, root, kernel } => {
                let prefix = format!("artifacts/{root}/");
                let valid = path == artifact_manifest_path(class, root)
                    || path.strip_prefix(&prefix).is_some_and(|name| {
                        name.starts_with("leaf/")
                            || name.strip_prefix("kernel/").is_some_and(|k| kernel.is_none_or(|id| k.starts_with(&format!("{id}/"))))
                    });
                if !is_material_path(path) || !valid || site.material_kind(&root.to_string()) != Some("artifact") {
                    return Err(wrong());
                }
            }
            Identity::Original(original) => {
                let legal = (is_material_path(path) && path.starts_with(&format!("material/{original}/")))
                    || (is_public_original_manifest_path(path) && path == format!("public-manifests-v1/{original}"))
                    || (is_public_original_replay_path(path) && path.starts_with(&format!("public-replay-v1/{original}/")));
                if !legal || site.material_kind(path) != Some("original") {
                    return Err(wrong());
                }
                gate.job = path.to_owned();
                gate.binding = super::super::digest(path.as_bytes());
            }
        }
        Ok(match &self.spec {
            ProviderSpecV1::Dir(dir) => Box::new(Directory(gate, FsProvider::new(dir))),
            ProviderSpecV1::Http(_) => Box::new(gate.http()),
        })
    }
}

impl MaterialProvider for Source {
    fn material_id(&self) -> String {
        self.spec.id()
    }
    fn get(&self, path: &str, max: usize) -> Result<Option<Vec<u8>>, ProviderError> {
        self.checked(path)?.get(path, max)
    }
    fn put(&self, path: &str, bytes: &[u8]) -> Result<(), ProviderError> {
        if !is_material_path(path) {
            return Err(refused("public originals use their existing read-only layout"));
        }
        self.checked(path)?.put(path, bytes)
    }
}
