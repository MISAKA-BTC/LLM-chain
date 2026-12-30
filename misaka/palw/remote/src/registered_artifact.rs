//! Optional cold acquisition for an admitted class. The operator supplies a JSON policy file via
//! MISAKA_PAID_ARTIFACT_FETCH_CONFIG (helper = absolute palw-evidence binary, providers = provider
//! list or list file, cache_dir = absolute path, max_file_bytes, max_memory_bytes, timeout_seconds).
//! The request and the chain cannot select an executable, provider or cache destination.
mod resident;
use crate::delivery::DeliveryRun;
use kaspa_consensus_core::Hash64;
use misaka_palw_tir_exec::node::TirArtifactV1;
use serde::Deserialize;
use std::{
    error::Error,
    fs::{self, File},
    io::{self, ErrorKind, Read},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
#[derive(Debug)]
pub struct ModelFetchPending(String);
impl std::fmt::Display for ModelFetchPending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl Error for ModelFetchPending {}
impl ModelFetchPending {
    pub fn refresh() -> Self {
        Self("registered model acquired; refreshing selected chain point".into())
    }
}

pub(crate) const POLICY: &str = "MISAKA_PAID_ARTIFACT_FETCH_CONFIG";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    helper: PathBuf,
    providers: String,
    cache_dir: PathBuf,
    max_file_bytes: u64,
    #[serde(default)]
    whole_container: bool,
    max_memory_bytes: u64,
    timeout_seconds: u64,
}

fn local(path: &Path) -> Result<Option<TirArtifactV1>> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(Some(TirArtifactV1::open(path)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[derive(Clone, Copy)]
pub enum FetchStage {
    PaidRegistration,
    RegisteredExecution,
}

impl FetchStage {
    fn label(self) -> &'static str {
        match self {
            Self::PaidRegistration => "paid_registration",
            Self::RegisteredExecution => "registered_execution",
        }
    }
}

pub fn open(path: Option<&Path>, network: Hash64, class: Hash64, root: Hash64) -> Result<(TirArtifactV1, bool)> {
    open_for_stage(path, network, class, root, FetchStage::RegisteredExecution)
}

pub fn open_for_stage(
    path: Option<&Path>,
    network: Hash64,
    class: Hash64,
    root: Hash64,
    stage: FetchStage,
) -> Result<(TirArtifactV1, bool)> {
    open_for_delivery(path, network, class, root, stage, None)
}
fn open_for_delivery(
    path: Option<&Path>,
    network: Hash64,
    class: Hash64,
    root: Hash64,
    stage: FetchStage,
    delivery: Option<&DeliveryRun>,
) -> Result<(TirArtifactV1, bool)> {
    if let Some(meter) = delivery {
        meter.check_asset(network, class, root)?;
    }
    if let Some(path) = path
        && let Some((catalog, _)) = resident::Catalog::read(path)?
    {
        let source = catalog.resolve(network, class, root)?;
        let artifact = TirArtifactV1::open(&source)?;
        if artifact.inventory_root()?.0 != root || artifact.class()?.class_id(&root) != class {
            return Err("resident artifact differs from the selected class or inventory".into());
        }
        return Ok((artifact, false));
    }
    if let Some(path) = path
        && let Some(artifact) = local(path)?
    {
        return Ok((artifact, false));
    }
    read_policy(false)?.0.fetch_with_delivery(network, class, root, stage, delivery)
}

fn read_policy(passive: bool) -> Result<(Policy, Hash64)> {
    let config = std::env::var_os(POLICY).ok_or("registered artifact is missing and no operator fetch policy was configured")?;
    const LIMIT: usize = 64 << 10;
    let mut bytes = Vec::new();
    let file = if passive {
        use std::os::unix::fs::OpenOptionsExt;
        let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(config)?;
        if !file.metadata()?.is_file() {
            return Err("passive model lookup requires a regular policy file".into());
        }
        file
    } else {
        File::open(config)?
    };
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err("registered model fetch policy exceeds byte limit".into());
    }
    let policy: Policy = serde_json::from_slice(&bytes)?;
    Ok((policy, Hash64::from_bytes(*blake2b_simd::blake2b(&bytes).as_array())))
}

/// A resident worker releases its old chain view after a cold fetch. Its next ordinary poll checks the
/// current offer or allocation and the original deadline before starting any numerical work.
pub(crate) fn open_selected(path: &Path, network: Hash64, class: Hash64, root: Hash64) -> io::Result<TirArtifactV1> {
    open_selected_with_delivery(path, network, class, root, None)
}
pub(crate) fn open_selected_with_delivery(
    path: &Path,
    network: Hash64,
    class: Hash64,
    root: Hash64,
    delivery: Option<&DeliveryRun>,
) -> io::Result<TirArtifactV1> {
    let artifact = match open_for_delivery(Some(path), network, class, root, FetchStage::RegisteredExecution, delivery) {
        Ok((artifact, false)) => artifact,
        Ok((_, true)) => return Err(io::Error::new(ErrorKind::WouldBlock, ModelFetchPending::refresh())),
        Err(error) if error.is::<ModelFetchPending>() => return Err(io::Error::new(ErrorKind::WouldBlock, error.to_string())),
        Err(error) => return Err(io::Error::new(ErrorKind::InvalidData, error.to_string())),
    };
    if artifact.class().map_err(io::Error::other)?.class_id(&root) != class
        || artifact.inventory_root().map_err(io::Error::other)?.0 != root
    {
        return Err(io::Error::new(ErrorKind::InvalidData, "local model differs from selected class or inventory"));
    }
    Ok(artifact)
}

/// Read-only mirror of the operator's selected source. An existing explicit
/// file always wins. The cache may only be consulted on NotFound. This
/// lookup grants no authority to use the bytes or to launch a fetch.
pub(crate) struct LocalSelection {
    configured: PathBuf,
    cache: Option<(Policy, Hash64)>,
    catalog: Option<(resident::Catalog, Hash64)>,
}
impl LocalSelection {
    pub(crate) fn read(path: &Path) -> Option<Self> {
        if let Some(catalog) = resident::Catalog::read(path).ok()? {
            return Some(Self { configured: path.to_owned(), cache: None, catalog: Some(catalog) });
        }
        let cache = match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => None,
            Err(error) if error.kind() == ErrorKind::NotFound => Some(read_policy(true).ok()?),
            _ => return None,
        };
        Some(Self { configured: path.to_owned(), cache, catalog: None })
    }

    pub(crate) fn resolve(&self, network: Hash64, class: Hash64, root: Hash64) -> Option<(PathBuf, Option<Hash64>)> {
        if let Some((catalog, identity)) = &self.catalog {
            return Some((catalog.resolve(network, class, root).ok()?, Some(*identity)));
        }
        let Some((policy, identity)) = &self.cache else { return Some((self.configured.clone(), None)) };
        let (dir, name, _) = policy.destination(network, class, root).ok()?;
        let target = dir.join(name);
        let meta = fs::symlink_metadata(&target).ok()?;
        (meta.is_file() && meta.len() != 0 && meta.len() <= policy.max_file_bytes).then_some((target, Some(*identity)))
    }
}

impl Policy {
    fn destination(&self, network: Hash64, class: Hash64, root: Hash64) -> Result<(PathBuf, String, Instant)> {
        if !self.helper.is_absolute()
            || !self.cache_dir.is_absolute()
            || self.providers.trim().is_empty()
            || self.max_file_bytes == 0
            || self.max_memory_bytes == 0
            || self.timeout_seconds == 0
            || self.max_file_bytes >= libc::RLIM_INFINITY
            || self.max_memory_bytes >= libc::RLIM_INFINITY
        {
            return Err("invalid operator policy for registered model acquisition".into());
        }
        let deadline = Instant::now().checked_add(Duration::from_secs(self.timeout_seconds)).ok_or("invalid model fetch timeout")?;
        Ok((self.cache_dir.join(network.to_string()).join(class.to_string()), format!("{root}.palwtir"), deadline))
    }

    #[cfg(test)]
    fn fetch(&self, network: Hash64, class: Hash64, root: Hash64, stage: FetchStage) -> Result<(TirArtifactV1, bool)> {
        self.fetch_with_delivery(network, class, root, stage, None)
    }
    fn fetch_with_delivery(
        &self,
        network: Hash64,
        class: Hash64,
        root: Hash64,
        stage_kind: FetchStage,
        delivery: Option<&DeliveryRun>,
    ) -> Result<(TirArtifactV1, bool)> {
        let (dir, name, deadline) = self.destination(network, class, root)?;
        fs::create_dir_all(&dir)?;
        let target = dir.join(&name);
        if let Some(artifact) = local(&target)? {
            return Ok((artifact, false));
        }
        let lock =
            File::options().read(true).write(true).create(true).truncate(false).open(self.cache_dir.join(".acquisition.lock"))?;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(Duration::from_millis(200)),
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(ModelFetchPending("registered model cache lock is busy".into()).into());
                }
                Err(e) => return Err(e.into()),
            }
        }
        if let Some(artifact) = local(&target)? {
            return Ok((artifact, true));
        }
        let dir = dir.canonicalize()?;
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let volume = disks
            .list()
            .iter()
            .filter(|d| dir.starts_with(d.mount_point()))
            .max_by_key(|d| d.mount_point().components().count())
            .ok_or("cannot measure registered model cache space")?;
        let floor = 12_u64 << 30;
        if volume.available_space().checked_sub(self.max_file_bytes).is_none_or(|remaining| remaining < floor) {
            return Err("insufficient cache space for the bounded registered model download".into());
        }
        let stage = tempfile::tempdir_in(&dir)?;
        self.run_hook(stage.path(), network, class, root, deadline, stage_kind, delivery)?;
        let staged = stage.path().join(name);
        let meta = fs::symlink_metadata(&staged)?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > self.max_file_bytes {
            return Err("registered model hook returned an invalid container file".into());
        }
        let artifact = TirArtifactV1::open(&staged)?;
        if artifact.class()?.class_id(&root) != class || artifact.inventory_root()?.0 != root {
            return Err("downloaded model differs from registered class or inventory".into());
        }
        File::open(&staged)?.sync_all()?;
        fs::hard_link(&staged, &target)?;
        File::open(&dir)?.sync_all()?;
        // Some storage modes reopen tensor ranges by path. Keep the installed path in the returned artifact.
        drop(artifact);
        Ok((TirArtifactV1::open(&target)?, true))
    }

    fn run_hook(
        &self,
        dir: &Path,
        network: Hash64,
        class: Hash64,
        root: Hash64,
        deadline: Instant,
        stage: FetchStage,
        delivery: Option<&DeliveryRun>,
    ) -> Result<()> {
        if Instant::now() >= deadline {
            return Err("registered model acquisition timed out".into());
        }
        let mut cmd = Command::new(&self.helper);
        cmd.env("MISAKA_ARTIFACT_FETCH_STAGE", stage.label());
        let mut drop_arg = std::ffi::OsString::from("drop_dir=");
        drop_arg.push(dir);
        cmd.arg("artifact-hook").arg("--network-domain").arg(network.to_string()).arg("--providers").arg(&self.providers);
        if let Some(meter) = delivery {
            meter.check_asset(network, class, root)?;
            meter.hook(&mut cmd)?;
        }
        if self.whole_container {
            cmd.arg("--max-container-bytes").arg(self.max_file_bytes.to_string());
        }
        cmd.arg(class.to_string()).arg(root.to_string()).arg(drop_arg).stdin(Stdio::null()).stdout(Stdio::null()).process_group(0);
        let file = libc::rlimit { rlim_cur: self.max_file_bytes, rlim_max: self.max_file_bytes };
        #[cfg(not(target_os = "macos"))]
        let memory = libc::rlimit { rlim_cur: self.max_memory_bytes, rlim_max: self.max_memory_bytes };
        // SAFETY: only async-signal-safe setrlimit calls and errno access run in the forked process.
        unsafe {
            cmd.pre_exec(move || {
                if libc::setrlimit(libc::RLIMIT_FSIZE, &file) != 0 {
                    return Err(io::Error::last_os_error());
                }
                #[cfg(not(target_os = "macos"))]
                if libc::setrlimit(libc::RLIMIT_AS, &memory) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        loop {
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(ModelFetchPending(format!("registered model artifact-hook exited with {status}")).into())
                };
            }
            // Darwin refuses RLIMIT_AS even when the inherited limit is infinite.
            #[cfg(target_os = "macos")]
            let over_memory = misaka_palw_tir_exec::node::process_memory::sample_pid(child.id()).is_none_or(|m| {
                ["resident_bytes", "physical_footprint_bytes", "lifetime_peak_physical_footprint_bytes"]
                    .iter()
                    .filter_map(|k| m[*k].as_u64())
                    .max()
                    .is_none_or(|bytes| bytes > self.max_memory_bytes)
            });
            #[cfg(not(target_os = "macos"))]
            let over_memory = false;
            if over_memory || Instant::now() >= deadline {
                // SAFETY: the hook was spawned in its own process group and has not been reaped.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                if over_memory {
                    return Err("registered model hook exceeded or could not measure its memory budget".into());
                }
                return Err(ModelFetchPending("registered model acquisition timed out".into()).into());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_local_model_and_dangling_link_cannot_trigger_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model");
        assert!(local(&path).unwrap().is_none());
        fs::write(&path, b"invalid").unwrap();
        assert!(local(&path).is_err());
        let dangling = dir.path().join("dangling");
        std::os::unix::fs::symlink(dir.path().join("missing"), &dangling).unwrap();
        assert!(local(&dangling).is_err());
    }

    #[test]
    fn cold_hook_observes_its_callers_registration_or_execution_stage() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("stage-helper");
        fs::write(
            &helper,
            r#"#!/bin/sh
for arg do
    case "$arg" in drop_dir=*) dest=${arg#drop_dir=} ;; esac
done
printf '%s' "$MISAKA_ARTIFACT_FETCH_STAGE" > "$dest/observed"
"#,
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let policy = Policy {
            helper,
            providers: "test-provider".into(),
            cache_dir: dir.path().into(),
            max_file_bytes: 1 << 20,
            whole_container: true,
            max_memory_bytes: 1 << 30,
            timeout_seconds: 10,
        };
        let id = Hash64::from_bytes([1; 64]);
        for (stage, expected) in
            [(FetchStage::PaidRegistration, "paid_registration"), (FetchStage::RegisteredExecution, "registered_execution")]
        {
            policy.run_hook(dir.path(), id, id, id, Instant::now() + Duration::from_secs(10), stage, None).unwrap();
            assert_eq!(fs::read_to_string(dir.path().join("observed")).unwrap(), expected);
        }
    }

    #[test]
    fn passive_selection_uses_exact_cache_coordinates_and_never_creates_or_substitutes_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let configured = dir.path().join("worker-model");
        let policy = Policy {
            helper: dir.path().join("unused"),
            providers: "provider".into(),
            cache_dir: dir.path().to_owned(),
            max_file_bytes: 4,
            whole_container: false,
            max_memory_bytes: 1,
            timeout_seconds: 1,
        };
        let h = Hash64::from_u64_word;
        let mut lookup = LocalSelection { configured: configured.clone(), cache: Some((policy, h(5))), catalog: None };
        assert!(lookup.resolve(h(1), h(2), h(3)).is_none());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let target = dir.path().join(h(1).to_string()).join(h(2).to_string()).join(format!("{}.palwtir", h(3)));
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"1234").unwrap();
        assert_eq!(lookup.resolve(h(1), h(2), h(3)), Some((target.clone(), Some(h(5)))));
        for (network, class, root) in [(4, 2, 3), (1, 4, 3), (1, 2, 4)] {
            assert!(lookup.resolve(h(network), h(class), h(root)).is_none());
        }
        fs::write(&configured, b"x").unwrap();
        assert_eq!(LocalSelection::read(&configured).unwrap().resolve(h(1), h(2), h(3)), Some((configured, None)));
        fs::write(&target, b"12345").unwrap();
        assert!(lookup.resolve(h(1), h(2), h(3)).is_none());
        fs::write(&target, b"1234").unwrap();
        lookup.cache.as_mut().unwrap().0.max_memory_bytes = 0;
        assert!(lookup.resolve(h(1), h(2), h(3)).is_none());
    }

    #[test]
    fn unbounded_or_relative_acquisition_policy_is_refused_before_launch() {
        let dir = tempfile::tempdir().unwrap();
        let mut policy = Policy {
            helper: PathBuf::from("palw-evidence"),
            providers: "provider".into(),
            cache_dir: dir.path().to_owned(),
            max_file_bytes: 1,
            whole_container: false,
            max_memory_bytes: 1,
            timeout_seconds: 1,
        };
        let hash = Hash64::from_bytes([9; 64]);
        assert!(policy.fetch(hash, hash, hash, FetchStage::RegisteredExecution).is_err());
        policy.helper = dir.path().join("palw-evidence");
        policy.max_file_bytes = 0;
        assert!(policy.fetch(hash, hash, hash, FetchStage::RegisteredExecution).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[cfg(test)]
#[path = "registered_artifact_hook_test.rs"]
mod hook_test;
