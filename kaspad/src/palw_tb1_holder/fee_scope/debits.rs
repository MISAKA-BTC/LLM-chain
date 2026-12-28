//! Ordinary input grants may overlap. Actual debits from mounted payer
//! journals may not. The selected consensus fold still arbitrates other nodes.
mod recovery;
mod shared;
mod source;
use super::{Hash64, HashMap, LazyLock, Mutex, Point, host, io};
pub(in crate::palw_tb1_holder) use recovery::{Append, Attachments, Image};
pub(in crate::palw_tb1_holder) use shared::Group;
use std::{
    fs::File,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Eq, PartialEq)]
struct Owner {
    directory: (u64, u64),
    action: Hash64,
    binding: Hash64,
}

struct Debit {
    input: (Hash64, Point),
    owner: Owner,
    refs: usize,
    _lock: host::Lock,
}

type Table = HashMap<i64, Debit>;
static ACTIVE: LazyLock<Mutex<Table>> = LazyLock::new(Default::default);

// Keep the original directory alive. A new journal installed under the
// same name must not inherit the old directory's exact-reload exemption.
struct Root {
    path: PathBuf,
    _pin: File,
    id: (u64, u64),
}

impl Root {
    fn verify(&self) -> io::Result<()> {
        let meta = self.path.metadata()?;
        if !meta.is_dir() || (meta.dev(), meta.ino()) != self.id {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "resident debit journal directory changed"));
        }
        Ok(())
    }
}

pub(in crate::palw_tb1_holder) struct Debits {
    genesis: Hash64,
    root: Arc<Root>,
    held: HashMap<Point, Owner>,
    shared: Option<shared::Shared>,
    standalone_home: Option<PathBuf>,
    standalone_policy: Option<Hash64>,
}

// Unit fixtures must not register temporary payer roots in the real
// wallet inventory. Multi-home tests supply their own explicit homes.
pub(in crate::palw_tb1_holder) fn reservation_home(_root: &Path) -> io::Result<PathBuf> {
    #[cfg(test)]
    { Ok(_root.join(".test-resident-home")) }
    #[cfg(not(test))]
    { misaka_input_reservations::root() }
}

impl Debits {
    pub(in crate::palw_tb1_holder) fn new(genesis: Hash64, root: &Path) -> io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK).open(root)?;
        let meta = file.metadata()?;
        if !meta.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let root = Arc::new(Root { path: root.into(), _pin: file, id: (meta.dev(), meta.ino()) });
        Ok(Self { genesis, root, held: HashMap::new(), shared: None, standalone_home: None, standalone_policy: None })
    }

    pub(in crate::palw_tb1_holder) fn connect(
        &mut self,
        policy: Hash64,
        restore: impl FnOnce() -> io::Result<Vec<Group>>,
    ) -> io::Result<()> {
        self.root.verify()?;
        let home = reservation_home(&self.root.path)?;
        let mut restored = Some(restore);
        self.shared = shared::Shared::open(&home, &self.root.path, self.genesis, policy, || {
            restored.take().ok_or(io::ErrorKind::InvalidData)?()
        })?;
        if self.shared.is_none() {
            let _guard = misaka_input_reservations::shared::resident_guard(&home, &self.root.path)?;
            let groups = restored.take().ok_or(io::ErrorKind::InvalidData)?()?;
            if !groups.is_empty() {
                let mut ledger = misaka_input_reservations::jobs::Ledger::open(&home, self.genesis)?;
                for group in groups {
                    ledger.pin_inputs(group.record, &group.job_inputs())?;
                }
            }
            self.standalone_policy = Some(policy);
            self.standalone_home = Some(home);
        }
        self.root.verify()
    }

    // Enrollment requires a quiescent cutover. Never let a stale
    // standalone worker resume after its home has joined a book.
    fn check_mode(&self) -> io::Result<()> {
        self.root.verify()?;
        if let Some(home) = &self.standalone_home
            && misaka_input_reservations::shared::Membership::open(home)?.is_some()
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "reload resident payments after shared enrollment"));
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn directory(&self) -> &Path {
        &self.root.path
    }

    pub(in crate::palw_tb1_holder) fn verify(&self, action: Hash64) -> io::Result<()> {
        self.check_mode()?;
        if let Some(book) = &self.shared {
            book.verify(action)?;
        }
        Ok(())
    }

    // The outbox can re-submit a retained signed carrier long after
    // startup. Recheck its complete hold without granting any new input.
    pub(in crate::palw_tb1_holder) fn check_send(
        &self,
        tx: &kaspa_consensus_core::tx::Transaction,
        binding: impl Fn(Hash64, Hash64) -> io::Result<Hash64>,
    ) -> io::Result<()> {
        let mut seen = std::collections::BTreeSet::new();
        for input in &tx.inputs {
            if let Some(owner) = self.held.get(&input.previous_outpoint) {
                self.check_mode()?;
                crate::palw_tb1_holder::successor_exchange::funding::action_journal::require_original(
                    &self.root.path,
                    owner.action,
                    binding(owner.action, owner.binding)?,
                    tx,
                )?;
                if let Some(book) = &self.shared {
                    book.verify_once(owner.action, &mut seen)?;
                } else {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn book_group(
        &mut self,
        group: Group,
        bytes: &[u8],
        attachments: Attachments,
    ) -> io::Result<Append> {
        self.check_mode()?;
        let append = Append::prepare(self, &group, bytes, attachments)?;
        let fresh: Vec<_> = group.inputs.iter().map(|r| r.0).filter(|p| !self.held.contains_key(p)).collect();
        self.book(group.inputs.iter().copied())?;
        if let Some(home) = &self.standalone_home {
            let result = misaka_input_reservations::jobs::Ledger::open(home, self.genesis)
                .and_then(|mut ledger| ledger.pin_inputs_with(group.record, &group.job_inputs(), || append.stage()));
            if let Err(error) = result {
                let policy = self.standalone_policy.ok_or(io::ErrorKind::InvalidData)?;
                if !self.root.path.join(recovery::name(policy)).try_exists()? {
                    self.release_local(fresh);
                }
                return Err(error);
            }
        } else if let Some(book) = &mut self.shared
            && let Err(error) = book.publish(&group, &append)
        {
            // If a private image exists the committed outcome can be unknown.
            // Hold the local inputs until the original state is reconciled.
            if !self.root.path.join(recovery::name(book.policy)).try_exists()? {
                self.release_local(fresh);
            }
            return Err(error);
        }
        self.check_mode()?;
        Ok(append)
    }

    pub(in crate::palw_tb1_holder) fn busy(&self, point: Point, action: Hash64) -> bool {
        self.probe(action)(point)
    }

    pub(in crate::palw_tb1_holder) fn probe(&self, action: Hash64) -> impl Fn(Point) -> bool + use<> {
        let home = self.standalone_home.clone().or_else(|| self.shared.as_ref().map(|s| s.home.clone()));
        let prior = self.payment_probe(action);
        let genesis = self.genesis;
        move |point| prior(point) || home.as_ref().is_some_and(|dir| {
            misaka_input_reservations::jobs::busy(dir, genesis, point, action).unwrap_or(true)
        })
    }

    // Only the Job intake/Original scheduler may ignore its own temporary
    // exclusion here. The exact owner is checked under the Job ledger lock
    // and again at the actual payer commit.
    pub(in crate::palw_tb1_holder) fn payment_probe(&self, action: Hash64) -> impl Fn(Point) -> bool + use<> {
        let (genesis, root) = (self.genesis, self.root.clone());
        let member = self.shared.as_ref().map(|s| s.member.clone());
        let pending = self.shared.as_ref().and_then(|s| {
            let pin = source::read(&root.path, s.policy, s.next()).ok()??;
            if pin.0 != action {
                return None;
            }
            let grant = misaka_input_reservations::shared::Membership::source_hold(genesis, s.policy, s.next(), pin).ok()?;
            s.member.hold(&grant, true).ok()?;
            Some(pin.1)
        });
        move |point| {
            if root.verify().is_err() {
                return true;
            }
            let Ok(host) = host::Host::shared() else { return true };
            let offset = host::offset(genesis, point);
            {
                let Ok(table) = ACTIVE.lock() else { return true };
                if let Some(debit) = table.get(&offset) {
                    return debit.input != (genesis, point) || debit.owner.directory != root.id || debit.owner.action != action;
                }
            }
            host.busy(offset)
                || pending != Some(point)
                    && member.as_ref().is_some_and(|m| {
                        misaka_input_reservations::input_key(genesis, point).and_then(|key| m.resident_busy(key)).unwrap_or(true)
                    })
        }
    }

    // Keep even a failed journal write pinned until reload. Reopening the
    // exact journal shares its lock. Do not expose a partial group to a
    // caller, including on a failed restore after a process restart.
    pub(in crate::palw_tb1_holder) fn book(&mut self, inputs: impl IntoIterator<Item = (Point, Hash64, Hash64)>) -> io::Result<()> {
        self.root.verify()?;
        let mut fresh = std::collections::BTreeMap::new();
        for (point, action, binding) in inputs {
            let owner = Owner { directory: self.root.id, action, binding };
            if self.held.get(&point) == Some(&owner) {
                continue;
            }
            if self.held.contains_key(&point) || fresh.insert(host::offset(self.genesis, point), (point, owner)).is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "resident debit repeats, aliases or changes an input"));
            }
        }
        if fresh.is_empty() && self.held.is_empty() {
            return Ok(());
        }
        self.held.try_reserve(fresh.len()).map_err(io::Error::other)?;
        let host = host::Host::shared()?;
        let mut table = ACTIVE.lock().map_err(|_| io::Error::other("resident debit index poisoned"))?;
        table.try_reserve(fresh.len()).map_err(io::Error::other)?;
        // Declared after the mutex guard so any error releases every staged
        // OFD lock before another local operation can reuse the same range.
        let mut staged = Vec::new();
        staged.try_reserve_exact(fresh.len()).map_err(io::Error::other)?;
        for (offset, (point, owner)) in fresh {
            let input = (self.genesis, point);
            let new = match table.get(&offset) {
                Some(debit) if debit.input == input && debit.owner == owner && debit.refs < usize::MAX => None,
                Some(_) => return Err(io::Error::new(io::ErrorKind::WouldBlock, "resident input held by another payment")),
                None => Some(Debit { input, owner, refs: 1, _lock: host.acquire(offset)? }),
            };
            staged.push((offset, point, owner, new));
        }
        host.verify()?;
        self.root.verify()?;
        for (offset, point, owner, new) in staged {
            match new {
                Some(debit) => {
                    table.insert(offset, debit);
                }
                None => table.get_mut(&offset).expect("checked live debit").refs += 1,
            }
            self.held.insert(point, owner);
        }
        Ok(())
    }
}

impl Debits {
    fn release_local(&mut self, points: Vec<Point>) {
        let Ok(mut table) = ACTIVE.lock() else { return };
        for point in points {
            if self.held.remove(&point).is_none() {
                continue;
            }
            let offset = host::offset(self.genesis, point);
            if let Some(debit) = table.get_mut(&offset) {
                debit.refs -= 1;
                if debit.refs == 0 {
                    table.remove(&offset);
                }
            }
        }
    }
}

impl Drop for Debits {
    fn drop(&mut self) {
        self.release_local(self.held.keys().copied().collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_journals_contend_as_whole_groups_and_reopen_only_exact_debits() {
        let h = Hash64::from_u64_word;
        let point = |i| Point::new(h(551), i);
        let row = |i| (point(i), h(10), h(11));
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let mut first = Debits::new(h(552), a.path()).unwrap();
        let mut second = Debits::new(h(552), b.path()).unwrap();
        let mut reopened = Debits::new(h(552), a.path()).unwrap();
        first.book([row(0), row(1)]).unwrap();
        assert_eq!(second.book([row(2), row(1)]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!first.busy(point(2), h(19)));
        assert!(reopened.book([(point(1), h(10), h(12))]).is_err());
        reopened.book([row(0), row(1)]).unwrap();
        drop(first);
        assert!(second.busy(point(1), h(10)));
        second.book([row(2)]).unwrap();
        drop(reopened);
        second.book([row(1)]).unwrap();
    }

    #[test]
    fn replacement_root_cannot_inherit_or_extend_live_debits() {
        let h = Hash64::from_u64_word;
        let a = tempfile::tempdir().unwrap();
        let root = a.path().join("journal");
        std::fs::create_dir(&root).unwrap();
        let mut original = Debits::new(h(872), &root).unwrap();
        let row = (Point::new(h(873), 0), h(17), h(18));
        original.book([row]).unwrap();
        let probe = original.probe(row.1);
        std::fs::rename(&root, a.path().join("old")).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert!(probe(row.0));
        assert!(original.book([row]).is_err());
        let mut other = Debits::new(h(872), &root).unwrap();
        assert_eq!(other.book([row]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    #[cfg(all(target_pointer_width = "64", any(target_os = "linux", target_os = "macos")))]
    fn independent_process_refuses_duplicate_debits_and_restores_after_exit() {
        use std::{fs, process, time::Duration};
        const CHILD: &str = "MISAKA_TEST_DEBIT_PROCESS_ROOT";
        let h = Hash64::from_u64_word;
        let row = |index| (Point::new(h(875), index), h(19), h(20));
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            let mut owner = Debits::new(h(874), &root).unwrap();
            owner.book([row(0)]).unwrap();
            fs::write(root.join("held"), []).unwrap();
            for _ in 0..500 {
                if root.join("exit").exists() {
                    process::exit(0);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            process::exit(2);
        }
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let name = module_path!().split_once("::").unwrap().1;
        let mut child = process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{name}::independent_process_refuses_duplicate_debits_and_restores_after_exit")])
            .env(CHILD, a.path())
            .spawn()
            .unwrap();
        for _ in 0..500 {
            if a.path().join("held").exists() || child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(a.path().join("held").exists());
        let mut other = Debits::new(h(874), b.path()).unwrap();
        assert!(other.busy(row(0).0, row(0).1));
        assert_eq!(other.book([row(1), row(0)]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!other.busy(row(1).0, h(21)));
        other.book([row(1)]).unwrap();
        Debits::new(h(876), b.path()).unwrap().book([row(0)]).unwrap();
        fs::write(a.path().join("exit"), []).unwrap();
        assert!(child.wait().unwrap().success());
        let mut restored = Debits::new(h(874), a.path()).unwrap();
        restored.book([row(0)]).unwrap();
        assert_eq!(other.book([row(0)]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
