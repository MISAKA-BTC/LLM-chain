//! Optional cold acquisition for an admitted class. The operator supplies a JSON policy file via
//! MISAKA_PAID_ARTIFACT_FETCH_CONFIG (helper = absolute palw-evidence binary, providers = provider
//! list or list file, cache_dir = absolute path, max_file_bytes, max_memory_bytes, timeout_seconds).
//! The request and the chain cannot select an executable, provider or cache destination.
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

const POLICY: &str = "MISAKA_PAID_ARTIFACT_FETCH_CONFIG";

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
    if let Some(path) = path
        && let Some(artifact) = local(path)?
    {
        return Ok((artifact, false));
    }
    let config = std::env::var_os(POLICY).ok_or("registered artifact is missing and no operator fetch policy was configured")?;
    const LIMIT: usize = 64 << 10;
    let mut bytes = Vec::new();
    File::open(config)?.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err("registered model fetch policy exceeds byte limit".into());
    }
    let policy: Policy = serde_json::from_slice(&bytes)?;
    policy.fetch(network, class, root, stage)
}

/// A resident worker releases its old chain view after a cold fetch. Its next ordinary poll checks the
/// current offer or allocation and the original deadline before starting any numerical work.
pub(crate) fn open_selected(path: &Path, network: Hash64, class: Hash64, root: Hash64) -> io::Result<TirArtifactV1> {
    let artifact = match open(Some(path), network, class, root) {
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

// RLIM_INFINITY is not u64::MAX on every supported Unix platform.
fn finite_byte_limit(bytes: u64) -> bool {
    (1..libc::RLIM_INFINITY).contains(&bytes)
}

impl Policy {
    fn fetch(&self, network: Hash64, class: Hash64, root: Hash64, stage_kind: FetchStage) -> Result<(TirArtifactV1, bool)> {
        if !self.helper.is_absolute()
            || !self.cache_dir.is_absolute()
            || self.providers.trim().is_empty()
            || !finite_byte_limit(self.max_file_bytes)
            || !finite_byte_limit(self.max_memory_bytes)
            || self.timeout_seconds == 0
        {
            return Err("invalid operator policy for registered model acquisition".into());
        }
        let deadline = Instant::now().checked_add(Duration::from_secs(self.timeout_seconds)).ok_or("invalid model fetch timeout")?;
        let dir = self.cache_dir.join(network.to_string()).join(class.to_string());
        fs::create_dir_all(&dir)?;
        let name = format!("{root}.palwtir");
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
        self.run_hook(stage.path(), network, class, root, deadline, stage_kind)?;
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

    fn run_hook(&self, dir: &Path, network: Hash64, class: Hash64, root: Hash64, deadline: Instant, stage: FetchStage) -> Result<()> {
        if Instant::now() >= deadline {
            return Err("registered model acquisition timed out".into());
        }
        let mut cmd = Command::new(&self.helper);
        cmd.env("MISAKA_ARTIFACT_FETCH_STAGE", stage.label());
        let mut drop_arg = std::ffi::OsString::from("drop_dir=");
        drop_arg.push(dir);
        cmd.arg("artifact-hook").arg("--network-domain").arg(network.to_string()).arg("--providers").arg(&self.providers);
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
    fn byte_limits_must_be_positive_and_strictly_below_infinity() {
        assert!(!finite_byte_limit(0));
        assert!(finite_byte_limit(1));
        assert!(finite_byte_limit(libc::RLIM_INFINITY - 1));
        assert!(!finite_byte_limit(libc::RLIM_INFINITY));
        assert!(!finite_byte_limit(u64::MAX));
    }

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
            policy.run_hook(dir.path(), id, id, id, Instant::now() + Duration::from_secs(10), stage).unwrap();
            assert_eq!(fs::read_to_string(dir.path().join("observed")).unwrap(), expected);
        }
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
