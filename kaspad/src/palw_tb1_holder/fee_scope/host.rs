//! Cooperative exclusion for mounted, local payer journals. The empty
//! per-user lock inode carries no authority or persisted payment records.
//! Only the original journal can restore a debit. Separate hosts, users and
//! isolated runtime namespaces must have separate funding authorities.
use super::{Hash64, Point};
use std::{
    fs::{File, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

// Byte ranges need not extend the file. A collision must cause contention,
// never alias the accounting keys checked by the in-process index.
pub(super) fn offset(genesis: Hash64, point: Point) -> i64 {
    let mut digest = blake2b_simd::State::new();
    digest.update(b"MISAKA/resident-input-lock/v1");
    digest.update(genesis.as_byte_slice());
    digest.update(point.transaction_id.as_byte_slice());
    digest.update(&point.index.to_le_bytes());
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&digest.finalize().as_bytes()[..8]);
    i64::from_le_bytes(bytes) & (i64::MAX >> 1)
}

pub(super) struct Host {
    path: PathBuf,
    file: File,
    uncertain: AtomicBool,
}

impl Host {
    // One open file description for all live debits. Closing any other
    // descriptor, including a competing initialization, cannot drop its locks.
    pub(super) fn shared() -> io::Result<&'static Self> {
        static SHARED: OnceLock<Host> = OnceLock::new();
        if SHARED.get().is_none() {
            // SAFETY: geteuid takes no arguments and has no error case.
            let uid = unsafe { libc::geteuid() };
            let path = std::env::temp_dir().join(format!(".misaka-resident-debits-{uid}.lock"));
            let _ = SHARED.set(Self::open(path)?);
        }
        let host = SHARED.get().ok_or_else(|| io::Error::other("missing resident payment lock"))?;
        host.verify()?;
        Ok(host)
    }

    fn open(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600)
            .open(&path)?;
        let host = Self { path, file, uncertain: AtomicBool::new(false) };
        host.verify()?;
        Ok(host)
    }

    pub(super) fn verify(&self) -> io::Result<()> {
        let meta = self.file.metadata()?;
        let path = self.path.symlink_metadata()?;
        // SAFETY: geteuid takes no arguments and has no error case.
        let uid = unsafe { libc::geteuid() };
        if self.uncertain.load(Ordering::Acquire)
            || !meta.is_file()
            || meta.uid() != uid
            || meta.mode() & 0o077 != 0
            || meta.nlink() != 1
            || meta.len() != 0
            || (meta.dev(), meta.ino()) != (path.dev(), path.ino())
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "resident payment lock changed or is not private"));
        }
        Ok(())
    }

    #[cfg(all(target_pointer_width = "64", any(target_os = "linux", target_os = "macos")))]
    fn range(&self, start: i64, probe: bool, release: bool) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        // SAFETY: flock is a C record with integer fields. Set all required
        // fields below, leaving l_pid zero as required by OFD locking.
        let mut range: libc::flock = unsafe { std::mem::zeroed() };
        range.l_whence = libc::SEEK_SET as _;
        range.l_start = start;
        range.l_len = 1;
        range.l_type = (if release { libc::F_UNLCK } else { libc::F_WRLCK }) as libc::c_short;
        let command = if probe { libc::F_OFD_GETLK } else { libc::F_OFD_SETLK };
        loop {
            // SAFETY: the file stays open and range is writable for this call.
            if unsafe { libc::fcntl(self.file.as_raw_fd(), command, &mut range) } != -1 {
                return Ok(!probe || range.l_type == libc::F_UNLCK as libc::c_short);
            }
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if !probe && !release && matches!(e.raw_os_error(), Some(libc::EACCES | libc::EAGAIN)) {
                return Ok(false);
            }
            return Err(e);
        }
    }

    #[cfg(not(all(target_pointer_width = "64", any(target_os = "linux", target_os = "macos"))))]
    fn range(&self, _: i64, _: bool, _: bool) -> io::Result<bool> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "resident debits require open file description locks"))
    }

    pub(super) fn busy(&self, start: i64) -> bool {
        !matches!(self.range(start, true, false), Ok(true))
    }

    // Called only for a vacant range in the serialized local index.
    pub(super) fn acquire(&'static self, start: i64) -> io::Result<Lock> {
        if !self.range(start, false, false)? {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "resident input reserved by another process"));
        }
        Ok(Lock { host: self, start })
    }
}

pub(super) struct Lock {
    host: &'static Host,
    start: i64,
}

impl Drop for Lock {
    fn drop(&mut self) {
        if !matches!(self.host.range(self.start, false, true), Ok(true)) {
            self.host.uncertain.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn replaced_or_alias_lock_inode_is_never_a_free_input() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock");
        let host = Host::open(path.clone()).unwrap();
        let alias = dir.path().join("alias");
        symlink(&path, &alias).unwrap();
        assert!(Host::open(alias).is_err());
        let other = dir.path().join("other");
        fs::hard_link(&path, &other).unwrap();
        assert!(host.verify().is_err());
        fs::remove_file(&path).unwrap();
        Host::open(path).unwrap();
        assert!(host.verify().is_err());
    }

    #[test]
    #[cfg(all(target_pointer_width = "64", any(target_os = "linux", target_os = "macos")))]
    fn unrelated_descriptor_close_does_not_release_an_active_range() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock");
        let a = Host::open(path.clone()).unwrap();
        let b = Host::open(path.clone()).unwrap();
        assert!(a.range(123, false, false).unwrap());
        drop(File::open(path).unwrap());
        assert!(b.busy(123));
        assert!(!b.range(123, false, false).unwrap());
        assert!(b.range(124, false, false).unwrap());
        drop(a);
        assert!(!b.busy(123));
        assert!(b.range(123, false, false).unwrap());
    }
}
