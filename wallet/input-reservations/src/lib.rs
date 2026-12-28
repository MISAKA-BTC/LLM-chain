//! Per-signer EXEC input ownership across processes and unrelated outboxes.
//! Holds contain only digests. Optional local enrollment pins the book path.
//! Network capacity and spending
//! are decided by the native block transition, never by this local journal.
#![cfg(unix)]

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

pub mod shared;
pub mod jobs;
mod wallet;
mod delivery;
pub use delivery::{DeliveryEvidence, PaymentDelivery};
mod index;
pub use index::{RepairReport, repair_links};
mod payment_store;
pub use wallet::{WalletHold, input_key, reserved, root};

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "inconsistent local EXEC input reservation; recover original journal")
}

fn private(path: &Path) -> io::Result<File> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => File::open(path.parent().ok_or_else(invalid)?)?.sync_all()?,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    existing(path)
}

fn existing(path: &Path) -> io::Result<File> {
    let dir = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)?;
    let info = dir.metadata()?;
    if info.mode() & 0o077 != 0 || info.uid() != unsafe { libc::geteuid() } {
        return Err(invalid());
    }
    Ok(dir)
}

fn name(id: &[u8; 64]) -> String {
    use std::fmt::Write;
    id.iter().fold(String::with_capacity(128), |mut s, b| {
        write!(s, "{b:02x}").unwrap();
        s
    })
}

// A short, torn or pending link is also unavailable to ordinary payments.
pub fn occupied(root: &Path, key: &[u8; 64]) -> io::Result<bool> {
    with_book(root, |path| occupied_at(path, key))
}

fn with_book<T: Default>(root: &Path, inspect: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    match root.symlink_metadata() {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => return Err(invalid()),
        Err(e) if e.kind() == ErrorKind::NotFound => return shared::standalone(root).map(|_| T::default()),
        Err(e) => return Err(e),
    }
    let home = existing(root)?;
    shared::lock(&home, libc::LOCK_SH)?;
    let target = shared::target(root)?;
    let path = target.as_ref().map_or(root, |t| t.path.as_path());
    inspect(path)
}

fn occupied_at(path: &Path, key: &[u8; 64]) -> io::Result<bool> {
    if occupied_base(path, key)? {
        return Ok(true);
    }
    match jobs::check_inputs(path, std::slice::from_ref(key), None) {
        Ok(()) => Ok(false),
        Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(true),
        Err(e) => Err(e),
    }
}

fn occupied_base(path: &Path, key: &[u8; 64]) -> io::Result<bool> {
    match path.join(name(key)).symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            Ok(index::occupied(path, key)? || shared::sealed_resident_keys(path, std::slice::from_ref(key))?)
        }
        Err(e) => Err(e),
    }
}

fn record(path: &Path) -> io::Result<Option<(File, [u8; 64])>> {
    let mut file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != 64 || meta.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    let mut id = [0; 64];
    file.read_exact(&mut id)?;
    Ok(Some((file, id)))
}

fn same(file: &File, link: &Path) -> io::Result<bool> {
    let Some((other, _)) = record(link)? else { return Ok(false) };
    let (a, b) = (file.metadata()?, other.metadata()?);
    Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// Keep the ownership check and the signing journal on the same side of
/// the commit boundary. Dropping a preparation leaves only recoverable links.
#[must_use]
pub struct Preparation {
    dir: File,
    _locks: Vec<File>,
    publish: Option<(PathBuf, PathBuf)>,
    fresh_entries: Vec<PathBuf>,
    inventory: Option<(PathBuf, [u8; 64], Vec<[u8; 64]>)>,
}

impl Preparation {
    /// Immediately before linking the new wallet revision, protect the
    /// complete input set from stale pending-link collection. On restart
    /// only the original owner can finish this rename, never a new writer.
    pub fn protect_wallet_save(&mut self) -> io::Result<()> {
        let (pending, _) = self.publish.as_mut().ok_or_else(invalid)?;
        if pending.extension().and_then(|ext| ext.to_str()) != Some("pending") {
            return Err(invalid());
        }
        let saving = pending.with_extension("wallet-saving");
        if record(&saving)?.is_some() {
            return Err(invalid());
        }
        fs::rename(&*pending, &saving)?;
        *pending = saving;
        self.dir.sync_all()?;
        self.protect_set()
    }

    fn protect_set(&mut self) -> io::Result<()> {
        if let Some((path, owner, keys)) = self.inventory.as_ref() {
            index::ensure(path, owner, keys)?;
            self.inventory = None;
        }
        Ok(())
    }

    /// Withdraw only the fresh, unpublished links of a wallet which lost
    /// the revision race. A protected save may already be visible on disk.
    pub fn cancel_unpublished_wallet(self) -> io::Result<()> {
        let (pending, _) = self.publish.ok_or_else(invalid)?;
        if pending.extension().and_then(|ext| ext.to_str()) != Some("pending") || self.fresh_entries.is_empty() {
            return Err(invalid());
        }
        let (file, owner) = record(&pending)?.ok_or_else(invalid)?;
        if pending != pending.with_file_name(format!("{}.pending", name(&owner)))
            || file.metadata()?.nlink() != self.fresh_entries.len() as u64 + 1
            || record(&pending.with_extension("held"))?.is_some()
            || record(&pending.with_extension("wallet-saving"))?.is_some()
        {
            return Err(invalid());
        }
        for entry in &self.fresh_entries {
            if !same(&file, entry)? {
                return Err(invalid());
            }
        }
        for entry in self.fresh_entries {
            fs::remove_file(entry)?;
        }
        self.dir.sync_all()?;
        fs::remove_file(pending)?;
        self.dir.sync_all()
    }

    pub fn commit(mut self) -> io::Result<()> {
        if let Some((pending, committed)) = self.publish.take() {
            fs::rename(pending, committed)?;
        }
        // A previous process may have exited between rename and fsync.
        // Observing a complete set of hard links is not a durability barrier.
        self.dir.sync_all()?;
        self.protect_set()
    }
}

/// Legacy journals predate the shared book and may need their first hold.
/// New journals carry an explicit inventory pin. Never issue a replacement
/// hold for them, even if the entire book has disappeared.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Fresh,
    LegacyReplay,
    Held,
}

impl From<bool> for Mode {
    fn from(resume: bool) -> Self {
        if resume { Self::LegacyReplay } else { Self::Fresh }
    }
}

/// Caller binds the complete sorted key set, candidate, grants and original
/// journal to owner. Keys include every locally signed fee and supplier input.
/// The only commit point is the rename after ALL links are durable. Holding
/// the same shard lock proves that an uncommitted link is from a dead writer.
/// No network, signing or inference work is performed under these locks.
pub fn prepare(root: &Path, owner: [u8; 64], keys: &[[u8; 64]], mode: impl Into<Mode>) -> io::Result<Preparation> {
    if keys.len() > 64 {
        return Err(invalid());
    }
    prepare_set(root, owner, keys, mode.into())
}

/// Verify an already committed set for this specific home. This never
/// reserves, repairs, promotes or publishes a hold, even on an old book.
pub fn verify_held(root: &Path, owner: [u8; 64], keys: &[[u8; 64]]) -> io::Result<()> {
    use kaspa_consensus_core::Hash64;
    if keys.len() > 64 {
        return Err(invalid());
    }
    shared::RequiredHold {
        owner:Hash64::from_bytes(owner), keys:keys.iter().copied().map(Hash64::from_bytes).collect(),
    }.verify(root)
}

fn prepare_set(root: &Path, owner: [u8; 64], keys: &[[u8; 64]], mode: Mode) -> io::Result<Preparation> {
    let home = private(root)?;
    shared::lock(&home, libc::LOCK_SH)?;
    let target = shared::target(root)?;
    let mut grant = if let Some(t) = target {
        let mut grant = prepare_inner(&t.path, t.owner(owner), keys, mode)?;
        grant._locks.push(t.guard);
        grant
    } else {
        prepare_inner(root, owner, keys, mode)?
    };
    grant._locks.push(home);
    Ok(grant)
}

fn prepare_inner(root: &Path, owner: [u8; 64], keys: &[[u8; 64]], mode: Mode) -> io::Result<Preparation> {
    let (dir, locks) = lock_shards(root, keys)?;
    jobs::check_inputs(root, keys, None)?;
    prepare_locked(root, owner, keys, mode, dir, locks)
}

fn lock_shards(root: &Path, keys: &[[u8; 64]]) -> io::Result<(File, Vec<File>)> {
    if keys.is_empty() || keys.len() > 65_536 || keys.windows(2).any(|p| p[0] >= p[1]) {
        return Err(invalid());
    }
    let dir = existing(root)?;
    let mut locks = Vec::new();
    let started = std::time::Instant::now();
    for shard in keys.iter().map(|id| id[0]).collect::<BTreeSet<_>>() {
        let lock = private(&root.join(format!("lock-{shard:02x}")))?;
        // All writers take the same order, never waiting for a network call.
        // SAFETY: lock owns an open descriptor throughout the call and until commit.
        while unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = io::Error::last_os_error();
            if !matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock)
                || started.elapsed() >= std::time::Duration::from_millis(100)
            {
                return Err(error);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        locks.push(lock);
    }
    Ok((dir, locks))
}

fn prepare_locked(
    root: &Path, owner: [u8; 64], keys: &[[u8; 64]], mode: Mode, dir: File, locks: Vec<File>,
) -> io::Result<Preparation> {
    let pending = root.join(format!("{}.pending", name(&owner)));
    let committed = root.join(format!("{}.held", name(&owner)));
    let entries: Vec<_> = keys.iter().map(|id| root.join(name(id))).collect();
    // A wallet may already have durably published its payment revision.
    // Never scavenge these links and never recreate even one of them.
    let saving = pending.with_extension("wallet-saving");
    let protected = record(&saving)?;
    let regular = record(&committed)?;
    let restoring = protected.is_some();
    if record(&pending.with_extension("releasing"))?.is_some() || restoring && (mode != Mode::Held || regular.is_some()) {
        return Err(invalid());
    }
    if let Some((held, id)) = regular.or(protected) {
        if mode == Mode::Fresh
            || id != owner
            || held.metadata()?.nlink() != (keys.len() + 1) as u64
            || record(&pending)?.is_some()
        {
            return Err(invalid());
        }
        for entry in &entries {
            if !same(&held, entry)? {
                return Err(invalid());
            }
        }
        index::ensure(root, &owner, keys)?;
        let publish = restoring.then_some((saving, committed));
        return Ok(Preparation { dir, _locks: locks, publish, fresh_entries: Vec::new(), inventory: None });
    }
    if mode == Mode::Held || index::indexed(root, &owner)? {
        return Err(invalid());
    }
    // An existing authorization has precedence even if its origin was a
    // different parent, or if the original carrier has since been orphaned.
    let mut abandoned = Vec::new();
    for (entry, key) in entries.iter().zip(keys) {
        if index::occupied(root, key)? {
            return Err(io::Error::new(ErrorKind::AlreadyExists, "another reservation holds this input or slot"));
        }
        if let Some((file, id)) = record(entry)? {
            if same(&file, &root.join(format!("{}.held", name(&id))))?
                || same(&file, &root.join(format!("{}.wallet-saving", name(&id))))?
            {
                return Err(io::Error::new(ErrorKind::AlreadyExists, "another paid EXEC already holds this input or slot"));
            }
            if !same(&file, &root.join(format!("{}.pending", name(&id))))? {
                return Err(invalid());
            }
            abandoned.push(entry);
        }
    }
    // One snapshot lookup per proposed set. The initial resident keys
    // cannot be freed by simultaneous loss of primary and index links.
    if shared::sealed_resident_keys(root, keys)? {
        return Err(invalid());
    }
    for entry in abandoned {
        fs::remove_file(entry)?;
    }
    match record(&pending)? {
        Some((file, id)) if id == owner && file.metadata()?.nlink() == 1 => (),
        Some(_) => return Err(invalid()),
        None => {
            // Do not expose a short owner record if power is lost during
            // write. No key link can point to the private staging file.
            let mut file = tempfile::NamedTempFile::new_in(root)?;
            file.write_all(&owner)?;
            file.as_file().sync_all()?;
            file.persist_noclobber(&pending).map_err(|e| e.error)?;
        }
    }
    dir.sync_all()?;
    for entry in &entries {
        fs::hard_link(&pending, entry)?;
    }
    dir.sync_all()?;
    let fresh_entries = if mode == Mode::Fresh { entries } else { Vec::new() };
    let inventory = Some((root.to_owned(), owner, keys.to_vec()));
    Ok(Preparation { dir, _locks: locks, publish: Some((pending, committed)), fresh_entries, inventory })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reserve(root: &Path, owner: [u8; 64], keys: &[[u8; 64]], resume: bool) -> io::Result<()> {
        prepare(root, owner, keys, resume)?.commit()
    }

    #[test]
    fn strict_replay_never_promotes_a_dead_writer_or_rebuilds_a_lost_book() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("book");
        let keys = [[11; 64], [12; 64]];
        let owner = [22; 64];
        assert!(prepare(&root, owner, &keys, Mode::Held).is_err());
        drop(prepare(&root, owner, &keys, Mode::Fresh).unwrap());
        assert!(prepare(&root, owner, &keys, Mode::Held).is_err());
        reserve(&root, owner, &keys, false).unwrap();
        prepare(&root, owner, &keys, Mode::Held).unwrap().commit().unwrap();
        fs::rename(&root, dir.path().join("prior")).unwrap();
        assert!(prepare(&root, owner, &keys, Mode::Held).is_err());
        assert!(!root.join(name(&keys[0])).exists());
        assert!(!root.join(format!("{}.pending", name(&owner))).exists());
    }

    #[test]
    fn competing_workers_have_one_winner_and_no_partial_lock_on_loser() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("common");
        let barrier = std::sync::Barrier::new(2);
        let attempt = |key| {
            barrier.wait();
            reserve(&root, [key; 64], &[[key; 64], [9; 64]], false)
        };
        let (a, b) = std::thread::scope(|s| {
            let t = s.spawn(|| attempt(1));
            let b = attempt(2);
            (t.join().unwrap(), b)
        });
        assert_ne!(a.is_ok(), b.is_ok(), "{a:?}, {b:?}");
        let (winner, loser) = if a.is_ok() { (1, 2) } else { (2, 1) };
        reserve(&root, [8; 64], &[[loser; 64]], false).unwrap();
        let original = [[winner; 64], [9; 64]];
        reserve(&root, [winner; 64], &original, true).unwrap();
        assert!(reserve(&root, [winner; 64], &original, false).is_err());
        assert!(reserve(&root, [winner; 64], &original[..1], true).is_err());
        // Changed parent or output cannot claim a signed source even after a restart.
        assert!(reserve(&root, [7; 64], &original, true).is_err());
    }

    #[test]
    fn interrupted_preparation_releases_only_uncommitted_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("common");
        let owner = [51; 64];
        let keys = [[1; 64], [2; 64]];
        drop(prepare(&root, owner, &keys, false).unwrap());
        reserve(&root, [52; 64], &keys[..1], false).unwrap();
        assert!(reserve(&root, owner, &keys, false).is_err());
        reserve(&root, [53; 64], &keys[1..], false).unwrap();
        assert!(reserve(&root, [54; 64], &[[3; 64], [3; 64]], false).is_err());
    }

    #[test]
    fn missing_commit_or_inconsistent_link_never_permits_rebinding() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("common");
        let owner = [7; 64];
        let keys = [[3; 64], [4; 64]];
        reserve(&root, owner, &keys, false).unwrap();
        fs::remove_file(root.join(format!("{}.held", name(&owner)))).unwrap();
        assert!(reserve(&root, [10; 64], &keys, true).is_err());
        assert!(reserve(&root, owner, &keys, true).is_err());
    }

    #[test]
    fn separate_worker_cannot_take_inflight_or_durable_inputs() {
        const TEST_ROOT: &str = "MISAKA_TEST_EXEC_CHILD_DIR";
        if let Some(path) = std::env::var_os(TEST_ROOT) {
            let err = reserve(Path::new(&path), [12; 64], &[[2; 64], [3; 64]], false).unwrap_err();
            let expected =
                if std::env::var_os("MISAKA_TEST_HELD").is_some() { ErrorKind::AlreadyExists } else { ErrorKind::WouldBlock };
            assert_eq!(err.kind(), expected);
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let pending = prepare(&root, [11; 64], &[[1; 64], [2; 64]], false).unwrap();
        let check = |held| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .arg("separate_worker_cannot_take_inflight_or_durable_inputs")
                .env(TEST_ROOT, &root)
                .env_remove("MISAKA_TEST_HELD");
            if held {
                child.env("MISAKA_TEST_HELD", "1");
            }
            let run = child.output().unwrap();
            assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stdout));
        };
        check(false);
        pending.commit().unwrap();
        check(true);
        reserve(&root, [19; 64], &[[3; 64]], false).unwrap();
    }
}
