//! Deferred mount of an explicitly declared local gateway. The selected
//! lease ID cannot be known at startup. Keep the directory lock while the
//! node synchronizes and require the normal signed worker policy on mount.
use super::{
    HolderService, Worker, minimal_miner_gateway, minimal_review_gateway,
    successor_exchange::{funding::bounded_packet, retain_once},
};
use kaspa_consensus_core::{
    Hash64,
    config::{gc2_input::sha256_reader, params::Params},
    palw_tb1::direct,
};
use kaspa_core::task::service::AsyncServiceError;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const DECLARED: &str = "direct-gateway-v1.json";
const READY: &str = "direct-gateway-ready-v1";
const MOUNTED: &str = "direct-gateway-installed-v1";
const MINER: [&str; 3] = ["minimal-miner-gateway.json", "minimal-miner-worker.json", "autonomous-minimal-owner-policy-v2.json"];
const REVIEW: [&str; 3] = ["minimal-review-gateway.json", "minimal-review-worker.json", "autonomous-minimal-review-policy-v2.json"];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Declaration {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    seat: u8,
    plan_sha256: String,
}
pub(super) struct Waiting {
    root: PathBuf,
    raw: Vec<u8>,
    miner: bool,
}
fn invalid() -> io::Error {
    io::Error::other("missing, mixed or changed W10 gateway configuration")
}
fn digest(raw: &[u8]) -> io::Result<[u8; 32]> {
    let mut hash = [0; 32];
    faster_hex::hex_decode(sha256_reader(raw)?.as_bytes(), &mut hash).map_err(|_| invalid())?;
    Ok(hash)
}
impl Waiting {
    pub(super) fn name(&self) -> &'static str {
        if self.miner { "palw-minimal-owner" } else { "palw-minimal-review" }
    }
    fn pin(&self) -> io::Result<Option<[u8; 32]>> {
        if bounded_packet(&self.root.join(DECLARED), 4096)?.as_deref() != Some(self.raw.as_slice()) {
            return Err(invalid());
        }
        for name in [
            "direct-holder-v1.json",
            "successor-peers.json",
            "ready-fees.json",
            "common-fees.json",
            "managed-court-archives-v1.json",
            "gc2-panel-gateway.json",
            "role-key-relay-v1.json",
        ]
        .into_iter()
        .chain(if self.miner { REVIEW } else { MINER })
        {
            if self.root.join(name).try_exists()? {
                return Err(invalid());
            }
        }
        let installed = bounded_packet(&self.root.join(MOUNTED), 32)?;
        let Some(ready) = bounded_packet(&self.root.join(READY), 32)? else {
            return if installed.is_none() { Ok(None) } else { Err(invalid()) };
        };
        let mut data = self.raw.clone();
        let files = if self.miner { MINER } else { REVIEW };
        for (file, max) in files.into_iter().zip([4096, 8192, 65536]) {
            let raw = bounded_packet(&self.root.join(file), max)?.ok_or_else(invalid)?;
            data.extend_from_slice(&digest(&raw)?);
        }
        let result = digest(&data)?;
        if ready != result || installed.is_some_and(|old| old != result) {
            return Err(invalid());
        }
        Ok(Some(result))
    }
    fn open(&self, params: &Params) -> io::Result<Worker> {
        let pin = self.pin()?.ok_or_else(invalid)?;
        let worker = if self.miner {
            if !minimal_miner_gateway::Gateway::preflight(&self.root, params)? {
                return Err(invalid());
            }
            Worker::MinimalMiner(minimal_miner_gateway::Gateway::open(&self.root, params)?.ok_or_else(invalid)?)
        } else {
            if !minimal_review_gateway::Gateway::preflight(&self.root, params)? {
                return Err(invalid());
            }
            Worker::Minimal(minimal_review_gateway::Gateway::open(&self.root, params)?.ok_or_else(invalid)?)
        };
        if self.pin()? != Some(pin) {
            return Err(invalid());
        }
        retain_once(&self.root, MOUNTED, &pin)?;
        Ok(worker)
    }
}

pub(super) fn waiting(root: &Path, params: &Params) -> io::Result<Option<Waiting>> {
    if !params.is_paid_devnet() || params.palw_tb1_direct.is_none() {
        return Ok(None);
    }
    let Some(raw) = bounded_packet(&root.join(DECLARED), 4096)? else {
        if root.join(READY).try_exists()? || root.join(MOUNTED).try_exists()? {
            return Err(invalid());
        }
        return Ok(None);
    };
    let decl: Declaration = serde_json::from_slice(&raw)?;
    if direct::Config::selected(params)?.version != direct::AUTHENTICATED
        || decl.version != 1
        || !(4..8).contains(&decl.seat)
        || decl.genesis != params.genesis.hash
        || params.palw_fast_final600.is_none_or(|p| p.id() != decl.profile)
        || decl.plan_sha256.len() != 64
        || !decl.plan_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(invalid());
    }
    let pending = Waiting { root: root.into(), raw, miner: decl.seat == 4 };
    pending.pin()?;
    Ok(Some(pending))
}
pub(super) async fn mount(service: &Arc<HolderService>) -> Result<bool, AsyncServiceError> {
    let marker = match &service.holder.lock().unwrap().worker {
        Worker::WaitingGateway(wait) => wait.root.join(READY),
        _ => return Ok(true),
    };
    let failure = |err: io::Error| AsyncServiceError::Service(format!("direct gateway mount failed: {err}"));
    while !marker.try_exists().map_err(failure)? {
        tokio::select! {
            _=service.shutdown.listener.clone()=>return Ok(false),
            _=tokio::time::sleep(Duration::from_millis(500))=>{}
        }
    }
    let owned = service.clone();
    tokio::task::spawn_blocking(move || {
        let mut holder = owned.holder.lock().map_err(|_| invalid())?;
        let Worker::WaitingGateway(wait) = &holder.worker else { return Err(invalid()) };
        holder.worker = wait.open(&owned.config.params)?;
        Ok(())
    })
    .await
    .map_err(|e| AsyncServiceError::Service(format!("direct gateway interrupted: {e}")))?
    .map_err(failure)?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gateway_requires_all_three_exact_files_and_preserves_installed_pin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let wait = Waiting { root: root.to_owned(), raw: b"plan".to_vec(), miner: true };
        std::fs::write(root.join(DECLARED), &wait.raw).unwrap();
        assert_eq!(wait.pin().unwrap(), None);
        let mut data = wait.raw.clone();
        for file in MINER {
            std::fs::write(root.join(file), file).unwrap();
            data.extend_from_slice(&digest(file.as_bytes()).unwrap());
        }
        let pin = digest(&data).unwrap();
        std::fs::write(root.join(READY), pin).unwrap();
        assert_eq!(wait.pin().unwrap(), Some(pin));
        std::fs::write(root.join(MOUNTED), pin).unwrap();
        std::fs::write(root.join(MINER[1]), b"changed").unwrap();
        assert!(wait.pin().is_err());
        std::fs::remove_file(root.join(READY)).unwrap();
        assert!(wait.pin().is_err());
    }
}
