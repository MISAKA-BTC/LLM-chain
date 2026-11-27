//! Cooperating workers on one local filesystem. The directory lock serializes
//! admission. Each live reservation owns a separately locked descriptor, so
//! process death releases ownership even if its record remains on disk.
use rustix::fs::{FlockOperation, flock};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};

pub(super) struct SharedBudget {
    dir: PathBuf,
    capacity: u64,
    check: Option<super::AdmissionCheck>,
}

impl SharedBudget {
    pub(super) fn open(parent: &Path, capacity: u64, check: Option<super::AdmissionCheck>) -> io::Result<Self> {
        let dir = parent.canonicalize()?.join("pgm1-host-pool-v1");
        match DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            result => result?,
        }
        let meta = dir.symlink_metadata()?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("host pool requires a private local directory owned by this user"));
        }
        let pool = Self { dir, capacity, check };
        let _lock = pool.lock()?;
        let config = pool.dir.join("capacity");
        match File::open(&config) {
            Ok(mut file) => {
                let mut stored = [0; 8];
                if file.metadata()?.len() != 8 {
                    return Err(io::Error::other("invalid host pool configuration"));
                }
                file.read_exact(&mut stored)?;
                if stored != capacity.to_le_bytes() {
                    return Err(io::Error::other("host pool capacity differs from its configuration"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut tmp = NamedTempFile::new_in(&pool.dir)?;
                tmp.write_all(&capacity.to_le_bytes())?;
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

    pub(super) fn reserve(&self, bytes: u64) -> io::Result<NamedTempFile> {
        let _lock = self.lock()?;
        let mut free = self.capacity;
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
                Ok(()) => {
                    // Admission is serialized, so this owner's process died
                    // or dropped the reservation before we acquired the lock.
                    match fs::remove_file(entry.path()) {
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        result => result?,
                    }
                }
                Err(rustix::io::Errno::WOULDBLOCK) => {
                    let mut encoded = [0; 8];
                    file.read_exact(&mut encoded)?;
                    free = free
                        .checked_sub(u64::from_le_bytes(encoded))
                        .ok_or_else(|| io::Error::other("invalid live host reservation"))?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        if bytes > free {
            return Err(io::Error::other(format!(
                "shared TIR host pool requested {bytes} bytes, {free} available of {}",
                self.capacity
            )));
        }
        self.check_wait()?;
        let mut record = Builder::new().prefix("lease-").tempfile_in(&self.dir)?;
        flock(record.as_file(), FlockOperation::LockExclusive)?;
        record.write_all(&bytes.to_le_bytes())?;
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::memory::ProcessMemoryBudget;
    use std::{
        num::NonZeroU64,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    #[test]
    fn cancelled_wait_for_admission_creates_no_lease_and_preserves_existing_owners() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };

        let temp = tempfile::tempdir().unwrap();
        let owner = SharedBudget::open(temp.path(), 11, None).unwrap();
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
        let pool = SharedBudget::open(temp.path(), cap.get(), None).unwrap();
        assert!(SharedBudget::open(temp.path(), 12, None).is_err());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "node::memory::shared_budget::tests::workers_share_capacity_and_recover_after_process_death"])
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
