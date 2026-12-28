//! A local second node may resume the *same* holder after process death.
//! No timeout promotes a peer. Only the existing kernel lock authorizes
//! opening custody, and all original worker and payer checks still apply.
use super::*;
use kaspa_consensus_core::Hash64;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    duty_keys::{DUTY_KEY_POLICY_FILE, SignedDutyKeyPolicyV1},
    enrollment::{FILE, Mandate, ROLES},
};
use std::{fs::File, path::PathBuf};
use successor_exchange::funding::bounded_packet;

const HOLD: &str = "holder-standby.stop";
const LOCK: &str = ".holder-service.lock";
const PERIOD: Duration = Duration::from_secs(1);

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn parse(spec: &str) -> io::Result<(Hash64, PathBuf)> {
    let (id, path) = spec.split_once('@').ok_or_else(|| invalid("expected ROLE approval ID and absolute custody directory"))?;
    let id: Hash64 = id.parse().map_err(|_| invalid("invalid ROLE approval ID"))?;
    let path = PathBuf::from(path);
    if id == Hash64::default() || !path.is_absolute() || path.parent().is_none() {
        return Err(invalid("standby requires an explicit approval and absolute custody directory"));
    }
    Ok((id, path))
}

// Local kernel ownership is essential. A distributed mount can present
// inconsistent locks during a partition. Unknown filesystems fail closed.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn local_volume(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the borrowed file keeps its descriptor open and fstatfs
    // initializes the output struct on success.
    let stat = unsafe {
        if libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        stat.assume_init()
    };
    #[cfg(target_os = "macos")]
    let local = stat.f_flags & (libc::MNT_LOCAL as u32) != 0;
    #[cfg(target_os = "linux")]
    let local = matches!(stat.f_type as u32, 0xef53 | 0x58465342 | 0x9123683e | 0x2fc12fc1); // ext, XFS, Btrfs, ZFS
    if !local {
        return Err(invalid("standby needs a supported local custody filesystem"));
    }
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn local_volume(_: &File) -> io::Result<()> {
    Err(invalid("unsupported standby host"))
}

fn existing_lock(root: &Path) -> io::Result<File> {
    let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join(LOCK))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(invalid("expected original exclusive holder lock"));
    }
    Ok(file)
}

fn same_file(pin: &File, current: &std::fs::Metadata) -> io::Result<()> {
    let original = pin.metadata()?;
    if (original.dev(), original.ino()) != (current.dev(), current.ino()) {
        return Err(invalid("holder directory or lifetime lock replaced while waiting"));
    }
    Ok(())
}

// Keep both original inodes alive. Opening a new descriptor for each flock
// attempt avoids sharing a lock with the pin or another waiting process.
struct Custody {
    root: PathBuf,
    directory: File,
    lock: File,
}

impl Custody {
    fn pin(root: PathBuf) -> io::Result<Self> {
        if !root.is_absolute() || root.canonicalize()? != root {
            return Err(invalid("standby requires a canonical local path"));
        }
        let directory = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&root)?;
        let lock = existing_lock(&root)?;
        let custody = Self { root, directory, lock };
        custody.check()?;
        Ok(custody)
    }

    fn check(&self) -> io::Result<()> {
        same_file(&self.directory, &self.root.symlink_metadata()?)?;
        let meta = self.root.join(LOCK).symlink_metadata()?;
        if meta.nlink() != 1 {
            return Err(invalid("holder lock must not have aliases"));
        }
        same_file(&self.lock, &meta)
    }

    fn held(&self) -> io::Result<bool> {
        // A broken link is still a stop request, not permission to take over.
        match self.root.join(HOLD).symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn claim(&self) -> io::Result<Option<File>> {
        self.check()?;
        if self.held()? {
            return Ok(None);
        }
        let file = existing_lock(&self.root)?;
        same_file(&self.lock, &file.metadata()?)?;
        match misaka_palw_remote::monetary_material::try_exclusive_lease(&file) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            other => other?,
        }
        self.check()?;
        if self.held()? {
            return Ok(None);
        }
        Ok(Some(file))
    }
}

pub(crate) struct Standby {
    custody: Custody,
    approval: Hash64,
    grant: Mandate,
    routes: Vec<u8>,
    not_before: u64,
}

impl Standby {
    pub(crate) fn check_spec(spec: &str) -> io::Result<()> {
        parse(spec).map(|_| ())
    }

    pub(crate) fn preflight(params: &Params, spec: &str) -> io::Result<()> {
        let (approval, path) = parse(spec)?;
        Self::authority(&path, params, approval)?;
        if !successor_exchange::Exchange::preflight(&path, params)? || path.join("ready-fees.json").try_exists()? {
            return Err(invalid("standby requires a dedicated common holder"));
        }
        Ok(())
    }

    pub(crate) fn root(&self) -> &Path {
        &self.custody.root
    }

    fn routes(root: &Path) -> io::Result<Vec<u8>> {
        bounded_packet(&root.join("successor-peers.json"), 65536)?.ok_or_else(|| invalid("missing standby common peer directory"))
    }

    fn recheck(&self, params: &Params) -> io::Result<()> {
        let (grant, start) = Self::authority(self.root(), params, self.approval)?;
        if grant != self.grant || start != self.not_before || Self::routes(self.root())? != self.routes {
            return Err(invalid("standby approval or peer configuration changed"));
        }
        self.custody.check()
    }

    // Only public documents and existing authority pins are read before
    // takeover. Never provision a missing authority, signing key or journal.
    fn authority(root: &Path, params: &Params, approval: Hash64) -> io::Result<(Mandate, u64)> {
        let read =
            |name: &str, limit| bounded_packet(&root.join(name), limit)?.ok_or_else(|| invalid("missing original standby authority"));
        let grant: Mandate = serde_json::from_slice(&read(FILE, 65536)?)?;
        let duty: SignedDutyKeyPolicyV1 = serde_json::from_slice(&read(DUTY_KEY_POLICY_FILE, 65536)?)?;
        if grant.id()? != approval
            || params.palw_tb1_generation.is_none_or(|r| !r.candidate_intent || r.id() != grant.rules)
            || params.palw_tb1_common_roles_cut().is_none()
            || duty.terms.genesis != params.genesis.hash
            || duty.terms.consensus_params != params.consensus_params_id()
            || duty.terms.consensus_schedule != params.consensus_schedule_id()
            || read("role-intent-key-pool-v1", 64)?.as_slice() != approval.as_byte_slice()
            || read("resident-duty-key-authority-v1", 64)?.as_slice() != grant.duty_policy.as_byte_slice()
            || root.join("role-key-relay-v1.json").try_exists()?
        {
            return Err(invalid("standby must match the existing common holder and pinned generation rules"));
        }
        duty.verify()?;
        grant.scope(&duty.terms)?;
        for role in ROLES {
            grant.verify(role, &read(&format!("role-intent-{role}.approval"), 2592 + 4627)?)?;
        }
        Ok((grant, duty.terms.not_before_daa))
    }

    pub(crate) fn open(params: &Params, spec: &str) -> io::Result<Self> {
        let (approval, path) = parse(spec)?;
        let custody = Custody::pin(path)?;
        local_volume(&custody.directory)?;
        local_volume(&custody.lock)?;
        if custody.directory.metadata()?.dev() != custody.lock.metadata()?.dev() {
            return Err(invalid("standby lock and custody must be on the same volume"));
        }
        let (grant, not_before) = Self::authority(&custody.root, params, approval)?;
        let routes = Self::routes(&custody.root)?;
        Ok(Self { custody, approval, grant, routes, not_before })
    }

    fn restore(&self, params: &Params, daa: u64) -> io::Result<Option<ConfiguredHolder>> {
        if !(self.not_before..self.grant.expires_daa).contains(&daa) {
            return Ok(None);
        }
        let Some(file) = self.custody.claim()? else { return Ok(None) };
        self.recheck(params)?;
        let holder = ConfiguredHolder::open_locked(params, self.root(), file, true)?;
        let Worker::Successor(exchange) = &holder.worker else { return Err(invalid("standby cannot change service type")) };
        exchange.check_standby_scope(&self.grant, daa)?;
        self.custody.check()?;
        if self.custody.held()? {
            return Ok(None);
        }
        Ok(Some(holder))
    }

    pub(crate) fn service(self, manager: Arc<ConsensusManager>, config: Arc<Config>, flow: Arc<FlowContext>) -> StandbyService {
        StandbyService { target: Arc::new(self), manager, config, flow, shutdown: SingleTrigger::default() }
    }
}

pub(crate) struct StandbyService {
    target: Arc<Standby>,
    manager: Arc<ConsensusManager>,
    config: Arc<Config>,
    flow: Arc<FlowContext>,
    shutdown: SingleTrigger,
}

impl StandbyService {
    async fn selected_daa(&self) -> Option<u64> {
        let instance = self.manager.consensus();
        let session = instance.session().await;
        if !self.flow.is_consensus_participation_allowed()
            || !self.flow.hub().has_peers()
            || session.async_is_consensus_in_transitional_ibd_state().await
            || !self.flow.is_nearly_synced(&session).await
        {
            return None;
        }
        session
            .spawn_blocking(|api| {
                let (status, stable) = api.pruning_import_status().ok()?;
                (stable
                    && status.active.is_none()
                    && !status.utxos_started
                    && !status.utxos_imported
                    && !api.is_consensus_in_transitional_ibd_state())
                .then(|| api.get_virtual_daa_score())
            })
            .await
    }

    async fn attempt(&self) -> io::Result<Option<HolderService>> {
        let current = tokio::select! {
            biased;
            _=self.shutdown.listener.clone()=>return Ok(None),
            daa=self.selected_daa()=>daa,
        };
        let Some(daa) = current else { return Ok(None) };
        let target = self.target.clone();
        let config = self.config.clone();
        let Some(holder) =
            tokio::task::spawn_blocking(move || target.restore(&config.params, daa)).await.map_err(io::Error::other)??
        else {
            return Ok(None);
        };
        // Do not retain the lock across a sync wait, or trust the chain
        // observed before journal replay. The worker checks each live duty.
        let Ok(Some(now)) = tokio::time::timeout(Duration::from_secs(2), self.selected_daa()).await else { return Ok(None) };
        let target = self.target.clone();
        let config = self.config.clone();
        let checked = tokio::task::spawn_blocking(move || -> io::Result<Option<ConfiguredHolder>> {
            let Worker::Successor(exchange) = &holder.worker else { return Err(invalid("unexpected standby worker")) };
            exchange.check_standby_scope(&target.grant, now)?;
            target.recheck(&config.params)?;
            if now < target.not_before || target.custody.held()? {
                return Ok(None);
            }
            Ok(Some(holder))
        })
        .await
        .map_err(io::Error::other)??;
        let Some(holder) = checked else { return Ok(None) };
        if self.shutdown.listener.is_triggered() || !self.flow.is_consensus_participation_allowed() || !self.flow.hub().has_peers() {
            return Ok(None);
        }
        let mut service = holder.service(self.manager.clone(), self.config.clone(), self.flow.clone());
        service.shutdown = self.shutdown.clone();
        Ok(Some(service))
    }
}

impl AsyncService for StandbyService {
    fn ident(self: Arc<Self>) -> &'static str {
        "palw-tb1-holder-standby"
    }
    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            kaspa_core::info!("[palw-tb1-standby] waiting for original holder lease approval={}", self.target.approval);
            let mut warning = None;
            loop {
                tokio::select! {biased;
                    _=self.shutdown.listener.clone()=>return Ok(()),
                    _=tokio::time::sleep(PERIOD)=>{}
                }
                match self.attempt().await {
                    Ok(Some(service)) => {
                        if self.shutdown.listener.is_triggered() {
                            return Ok(());
                        }
                        kaspa_core::info!("[palw-tb1-standby] resuming original common holder approval={}", self.target.approval);
                        return Arc::new(service).start().await;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        if warning.is_none_or(|last: Instant| last.elapsed() >= Duration::from_secs(30)) {
                            warn!("[palw-tb1-standby] takeover held: {error}");
                            warning = Some(Instant::now());
                        }
                    }
                }
            }
        })
    }
    fn signal_exit(self: Arc<Self>) {
        self.shutdown.trigger.trigger();
    }
    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn setup() -> (tempfile::TempDir, PathBuf, File) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let primary = ConfiguredHolder::lease_directory(&root).unwrap();
        (temp, root, primary)
    }

    #[test]
    fn original_holder_and_two_waiters_share_one_non_preemptible_lease() {
        let (_dir, root, primary) = setup();
        let a = Custody::pin(root.clone()).unwrap();
        let b = Custody::pin(root.clone()).unwrap();
        for _ in 0..3 {
            assert!(a.claim().unwrap().is_none());
            assert!(b.claim().unwrap().is_none());
        }
        drop(primary);
        let single = a.claim().unwrap().unwrap();
        assert!(b.claim().unwrap().is_none());
        assert_eq!(ConfiguredHolder::lease_directory(&root).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(single);
        let next = b.claim().unwrap().unwrap();
        assert!(a.claim().unwrap().is_none());
        drop(next);
        assert!(ConfiguredHolder::lease_directory(&root).is_ok());
    }

    #[test]
    fn scheduled_outage_and_dangling_stop_inhibit_takeover() {
        let (_dir, root, primary) = setup();
        let target = Custody::pin(root.clone()).unwrap();
        fs::write(root.join(HOLD), []).unwrap();
        drop(primary);
        assert!(target.claim().unwrap().is_none());
        fs::remove_file(root.join(HOLD)).unwrap();
        symlink("missing", root.join(HOLD)).unwrap();
        assert!(target.claim().unwrap().is_none());
        fs::remove_file(root.join(HOLD)).unwrap();
        assert!(target.claim().unwrap().is_some());
    }

    #[test]
    fn never_infer_release_from_lock_replacement_or_disappearance() {
        let (_dir, root, _primary) = setup();
        let target = Custody::pin(root.clone()).unwrap();
        fs::rename(root.join(LOCK), root.join("previous")).unwrap();
        assert!(target.claim().is_err());
        assert!(Custody::pin(root.clone()).is_err());
        assert!(!root.join(LOCK).exists());
        symlink("previous", root.join(LOCK)).unwrap();
        assert!(target.claim().is_err());
        assert!(Custody::pin(root.clone()).is_err());
        fs::remove_file(root.join(LOCK)).unwrap();
        fs::write(root.join(LOCK), []).unwrap();
        assert!(target.claim().is_err());
    }

    #[test]
    fn fail_closed_if_custody_directory_moves_even_with_same_lock() {
        let parent = tempfile::tempdir().unwrap();
        let base = parent.path().canonicalize().unwrap();
        let root = base.join("live");
        let old = base.join("old");
        fs::create_dir(&root).unwrap();
        let primary = ConfiguredHolder::lease_directory(&root).unwrap();
        let target = Custody::pin(root.clone()).unwrap();
        drop(primary);
        fs::rename(&root, &old).unwrap();
        fs::create_dir(&root).unwrap();
        fs::rename(old.join(LOCK), root.join(LOCK)).unwrap();
        assert!(target.claim().is_err());
    }

    #[test]
    fn canonical_approval_and_original_directory_are_mandatory() {
        let id = Hash64::from_u64_word(12);
        assert_eq!(parse(&format!("{id}@/tmp/site@a")).unwrap(), (id, PathBuf::from("/tmp/site@a")));
        for spec in [format!("{id}@relative"), format!("{id}@/"), format!("{}@/tmp/holder", Hash64::default()), id.to_string()] {
            assert!(parse(&spec).is_err());
        }
    }

    // Run this same test in a child process. Its lock is released by kernel
    // process cleanup without running a holder destructor or unlocking by hand.
    #[test]
    fn abrupt_exit_releases_only_the_existing_holder_lease() {
        const CHILD: &str = "MISAKA_STANDBY_TEST_CHILD_ROOT";
        if let Some(path) = std::env::var_os(CHILD) {
            let root = PathBuf::from(path);
            let _owner = ConfiguredHolder::lease_directory(&root).unwrap();
            fs::write(root.join("locked"), []).unwrap();
            for _ in 0..500 {
                if root.join("exit").exists() {
                    std::process::exit(0)
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::process::exit(2);
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let name = module_path!().split_once("::").unwrap().1;
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{name}::abrupt_exit_releases_only_the_existing_holder_lease")])
            .env(CHILD, &root)
            .spawn()
            .unwrap();
        for _ in 0..500 {
            if root.join("locked").exists() || child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(root.join("locked").exists());
        let target = Custody::pin(root.clone()).unwrap();
        assert!(target.claim().unwrap().is_none());
        fs::write(root.join("exit"), []).unwrap();
        assert!(child.wait().unwrap().success());
        assert!(target.claim().unwrap().is_some());
    }
}
