//! Cooperating workers on one local filesystem. The directory lock serializes
//! admission. Each live reservation owns a separately locked descriptor, so
//! process death releases ownership even if its record remains on disk.
use super::{HostPriority, SharedHostAdmission};
use rustix::fs::{FlockOperation, flock};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

pub(crate) struct SharedBudget {
    dir: PathBuf,
    capacity: u64,
    pub(crate) admission: SharedHostAdmission,
    check: Option<super::AdmissionCheck>,
}

impl SharedBudget {
    #[cfg(feature = "node")]
    pub(crate) fn open(
        parent: &Path,
        capacity: u64,
        check: Option<super::AdmissionCheck>,
        requested: Option<SharedHostAdmission>,
    ) -> io::Result<Self> {
        Self::open_named(parent, "pgm1-host-pool-v1", capacity, check, requested)
    }

    pub(crate) fn open_named(
        parent: &Path,
        name: &str,
        capacity: u64,
        check: Option<super::AdmissionCheck>,
        requested: Option<SharedHostAdmission>,
    ) -> io::Result<Self> {
        let dir = parent.canonicalize()?.join(name);
        match DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            result => result?,
        }
        let meta = dir.symlink_metadata()?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("host pool requires a private local directory owned by this user"));
        }
        let admission = requested.unwrap_or_default();
        let total = admission.reserved_bytes.iter().try_fold(0u64, |sum, n| sum.checked_add(*n));
        if total.is_none_or(|n| n > capacity) {
            return Err(io::Error::other("host pool priority reserves exceed capacity"));
        }
        let mut pool = Self { dir, capacity, check, admission };
        let _lock = pool.lock()?;
        let config = pool.dir.join("capacity");
        match File::open(&config) {
            Ok(mut file) => {
                let mut stored = [0; 8];
                let len = file.metadata()?.len();
                if len != 8 && len != 40 {
                    return Err(io::Error::other("invalid host pool configuration"));
                }
                file.read_exact(&mut stored)?;
                if stored != capacity.to_le_bytes() {
                    return Err(io::Error::other("host pool capacity differs from its configuration"));
                }
                let mut bands = [0; 3];
                if len == 40 {
                    file.read_exact(&mut stored)?;
                    if &stored != b"PGM1RES1" {
                        return Err(io::Error::other("invalid priority reserve format"));
                    }
                    let mut remaining = capacity;
                    for band in &mut bands {
                        file.read_exact(&mut stored)?;
                        *band = u64::from_le_bytes(stored);
                        remaining =
                            remaining.checked_sub(*band).ok_or_else(|| io::Error::other("invalid host pool priority reserves"))?;
                    }
                    if bands == [0; 3] {
                        return Err(io::Error::other("empty priority reserve configuration"));
                    }
                }
                if requested.is_some() && bands != admission.reserved_bytes {
                    return Err(io::Error::other("host pool priority reserves differ from its configuration"));
                }
                pool.admission.reserved_bytes = bands;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut tmp = NamedTempFile::new_in(&pool.dir)?;
                tmp.write_all(&capacity.to_le_bytes())?;
                if admission.reserved_bytes != [0; 3] {
                    tmp.write_all(b"PGM1RES1")?;
                    for band in admission.reserved_bytes {
                        tmp.write_all(&band.to_le_bytes())?;
                    }
                }
                tmp.persist_noclobber(config)?;
            }
            Err(e) => return Err(e),
        }
        Ok(pool)
    }

    fn check_wait(&self) -> io::Result<()> {
        if let Some(check) = &self.check {
            check().map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn lock(&self) -> io::Result<File> {
        let dir = File::open(&self.dir)?;
        if self.check.is_none() {
            flock(&dir, FlockOperation::LockExclusive)?;
            return Ok(dir);
        }
        loop {
            self.check_wait()?;
            match flock(&dir, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => break,
                Err(rustix::io::Errno::INTR) => continue,
                Err(rustix::io::Errno::WOULDBLOCK) => std::thread::sleep(std::time::Duration::from_millis(5)),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(dir)
    }

    pub(crate) fn reserve(&self, bytes: u64) -> io::Result<NamedTempFile> {
        let _lock = self.lock()?;
        self.reserve_locked(bytes, bytes)
    }

    pub(super) fn grow(&self, lease: &mut Option<NamedTempFile>, additional: u64, total: u64) -> io::Result<()> {
        let _lock = self.lock()?;
        // Admission counts the live old record, so request only the difference. Install the
        // complete replacement and release the old lease before another worker scans the ledger.
        *lease = Some(self.reserve_locked(additional, total)?);
        Ok(())
    }

    fn reserve_locked(&self, bytes: u64, recorded: u64) -> io::Result<NamedTempFile> {
        let protected = self.admission.reserved_bytes != [0; 3];
        let mut used = [0u64; 4];
        for entry in fs::read_dir(&self.dir)? {
            self.check_wait()?;
            let entry = entry?;
            if !entry.file_name().as_encoded_bytes().starts_with(b"lease-") {
                continue;
            }
            let mut file = match File::open(entry.path()) {
                // A normal drop unlinks its own record.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            match flock(&file, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) if self.dir.ends_with("pgm1-retained-pool-v1") && file.metadata()?.nlink() > 1 => {
                    // The generation owns a hard link after its creating worker exits.
                }
                Ok(()) => {
                    match fs::remove_file(entry.path()) {
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        result => result?,
                    }
                    continue;
                }
                Err(rustix::io::Errno::WOULDBLOCK) => (),
                Err(e) => return Err(e.into()),
            }
            let mut encoded = [0; 8];
            file.read_exact(&mut encoded)?;
            let priority = if protected {
                let mut p = [0; 1];
                file.read_exact(&mut p)?;
                usize::from(p[0])
            } else {
                0
            };
            let sum = used.get_mut(priority).ok_or_else(|| io::Error::other("invalid live pool priority"))?;
            *sum = sum.checked_add(u64::from_le_bytes(encoded)).ok_or_else(|| io::Error::other("invalid live reservation"))?;
        }
        // For every priority boundary, cap the total held at or below it.
        // Existing higher-priority allocations already consume their own band.
        let mut free = self.capacity;
        let mut capacity = self.capacity;
        let mut cumulative =
            used.iter().try_fold(0u64, |sum, n| sum.checked_add(*n)).ok_or_else(|| io::Error::other("invalid shared host total"))?;
        for level in (self.admission.priority as usize..=HostPriority::Court as usize).rev() {
            free = free.min(capacity.checked_sub(cumulative).ok_or_else(|| io::Error::other("live host usage exceeds its band"))?);
            if level > 0 {
                cumulative -= used[level];
                capacity -= self.admission.reserved_bytes[level - 1];
            }
        }
        if bytes > free {
            let higher_reserves: u64 = self.admission.reserved_bytes[self.admission.priority as usize..].iter().sum();
            return Err(io::Error::other(super::PoolCapacityError {
                pool: match self.dir.file_name().and_then(|n| n.to_str()) {
                    Some("pgm1-device-pool-v1") => "device",
                    Some("pgm1-scratch-pool-v1") => "scratch",
                    Some("pgm1-retained-pool-v1") => "retained",
                    _ => "host",
                },
                priority: protected.then_some(self.admission.priority),
                requested_bytes: bytes,
                resulting_lease_bytes: recorded,
                available_bytes: free,
                capacity_bytes: self.capacity,
                priority_limit_bytes: self.capacity - higher_reserves,
            }));
        }
        self.check_wait()?;
        let mut record = Builder::new().prefix("lease-").tempfile_in(&self.dir)?;
        flock(record.as_file(), FlockOperation::LockExclusive)?;
        record.write_all(&recorded.to_le_bytes())?;
        if protected {
            record.write_all(&[self.admission.priority as u8])?;
        }
        Ok(record)
    }
}

#[cfg(all(test, feature = "node"))]
mod tests {
    use super::*;
    use crate::node::memory::ProcessMemoryBudget;
    use std::{
        num::NonZeroU64,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    #[test]
    fn priority_bands_preserve_each_duty_and_share_unused_lower_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let policy = |priority| Some(SharedHostAdmission { priority, reserved_bytes: [11, 17, 23] });
        let open = |priority| SharedBudget::open(dir.path(), 100, None, policy(priority)).unwrap();
        let court = open(HostPriority::Court);
        let panel = open(HostPriority::Panel);
        let ongoing = open(HostPriority::Ongoing);
        let new = SharedBudget::open(dir.path(), 100, None, None).unwrap();
        assert_eq!(new.admission.priority, HostPriority::New);
        let court_lease = court.reserve(23).unwrap();
        let new_lease = new.reserve(49).unwrap();
        assert!(new.reserve(1).is_err());
        let ongoing_lease = ongoing.reserve(11).unwrap();
        assert!(ongoing.reserve(1).is_err());
        let panel_lease = panel.reserve(17).unwrap();
        assert!(panel.reserve(1).is_err());
        assert!(court.reserve(1).is_err());
        drop((court_lease, new_lease, ongoing_lease, panel_lease));
        drop(panel.reserve(77).unwrap());
        let err = panel.reserve(78).unwrap_err();
        let refusal = err.get_ref().unwrap().downcast_ref::<crate::shared_pool::PoolCapacityError>().unwrap();
        assert_eq!(refusal.priority, Some(HostPriority::Panel));
        assert_eq!((refusal.resulting_lease_bytes, refusal.available_bytes, refusal.priority_limit_bytes), (78, 77, 77));
        drop(court.reserve(100).unwrap());
        {
            let start = std::sync::Barrier::new(2);
            let contend = || {
                start.wait();
                new.reserve(30)
            };
            // Both results keep their leases until the two admissions finish.
            std::thread::scope(|workers| {
                let one = workers.spawn(contend);
                let two = workers.spawn(contend);
                let held = [one.join().unwrap(), two.join().unwrap()];
                assert_eq!(held.iter().filter(|r| r.is_ok()).count(), 1);
                drop(court.reserve(70).unwrap());
            });
        }
        let mismatched = Some(SharedHostAdmission { priority: HostPriority::Court, reserved_bytes: [11, 18, 22] });
        assert!(SharedBudget::open(dir.path(), 100, None, mismatched).is_err());
        let excessive = Some(SharedHostAdmission { priority: HostPriority::Court, reserved_bytes: [u64::MAX, 1, 0] });
        assert!(SharedBudget::open(dir.path(), 100, None, excessive).is_err());
        let legacy = tempfile::tempdir().unwrap();
        let legacy_pool = SharedBudget::open(legacy.path(), 100, None, None).unwrap();
        assert_eq!(fs::metadata(legacy_pool.dir.join("capacity")).unwrap().len(), 8);
        assert!(SharedBudget::open(legacy.path(), 100, None, policy(HostPriority::Panel)).is_err());
    }

    #[test]
    fn cancelled_wait_for_admission_creates_no_lease_and_preserves_existing_owners() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };

        let temp = tempfile::tempdir().unwrap();
        let owner = SharedBudget::open(temp.path(), 11, None, None).unwrap();
        let existing = owner.reserve(7).unwrap();
        let (polled, polling) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let waiter = SharedBudget::open(
            temp.path(),
            11,
            Some(Arc::new(move || {
                let _ = polled.try_send(());
                if stop.load(Ordering::Acquire) { Err("job stopped") } else { Ok(()) }
            })),
            None,
        )
        .unwrap();
        polling.try_recv().unwrap(); // initialization also checks the control
        std::thread::scope(|scope| {
            let locked = owner.lock().unwrap();
            let (done, result) = mpsc::channel();
            scope.spawn(move || done.send(waiter.reserve(4)).unwrap());
            polling.recv_timeout(Duration::from_secs(5)).unwrap();
            cancelled.store(true, Ordering::Release);
            let outcome = result.recv_timeout(Duration::from_secs(5));
            drop(locked);
            assert_eq!(outcome.unwrap().unwrap_err().to_string(), "job stopped");
        });
        let four = owner.reserve(4).unwrap();
        assert!(owner.reserve(1).is_err());
        drop((existing, four));
        owner.reserve(11).unwrap();
    }

    #[test]
    fn workers_share_capacity_and_recover_after_process_death() {
        const CHILD: &str = "MISAKA_TEST_SHARED_TIR_HOST_DIR";
        let cap = NonZeroU64::new(11).unwrap();
        if let Some(dir) = std::env::var_os(CHILD) {
            let dir = Path::new(&dir);
            let pool = ProcessMemoryBudget::install_shared(cap, dir).unwrap();
            let _lease = pool.reserve("child", 7).unwrap();
            fs::write(dir.join("ready"), []).unwrap();
            let mut byte = [0];
            let _ = io::stdin().read(&mut byte);
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let pool = SharedBudget::open(temp.path(), cap.get(), None, None).unwrap();
        assert!(SharedBudget::open(temp.path(), 12, None, None).is_err());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "shared_pool::ledger::tests::workers_share_capacity_and_recover_after_process_death"])
            .env(CHILD, temp.path())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !temp.path().join("ready").exists() {
            assert!(child.try_wait().unwrap().is_none(), "child exited before acquiring reservation");
            assert!(Instant::now() < deadline, "child never acquired reservation");
            std::thread::sleep(Duration::from_millis(10));
        }
        let four = pool.reserve(4).unwrap();
        assert!(pool.reserve(1).is_err());
        child.kill().unwrap();
        child.wait().unwrap();
        let seven = pool.reserve(7).unwrap();
        assert!(pool.reserve(1).is_err());
        drop((four, seven));
        let _full = pool.reserve(11).unwrap();
    }
}
