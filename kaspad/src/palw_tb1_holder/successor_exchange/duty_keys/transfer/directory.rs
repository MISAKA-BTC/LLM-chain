//! Public exchange mounts only. All participants must use immutable records,
//! exclusive renames and dedicated directories with trusted writers.
use kaspa_consensus_core::Hash64;
use std::{
    ffi::{CStr, CString},
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn public_name(name: &str) -> io::Result<CString> {
    let id = |s: &str| s.len() == 128 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    let valid = match name.rsplit_once('.') {
        Some((stem, "packet" | "proof")) if stem.starts_with("enroll-") => stem[7..]
            .split_once('-')
            .is_some_and(|(grant, n)| id(grant) && n.parse::<u16>().is_ok_and(|v| v != 0 && v.to_string() == n)),
        Some((stem, "request" | "packet")) => id(stem),
        Some((stem, "schedule")) => stem.strip_prefix("duty-").is_some_and(id),
        _ => false,
    };
    if !valid {
        return Err(invalid("unexpected public exchange record name"));
    }
    CString::new(name).map_err(|_| invalid("invalid exchange name"))
}

fn open_at(parent: libc::c_int, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    // SAFETY: name is NUL-terminated, creation mode is supplied, and a
    // successful openat returns one fresh owned descriptor.
    let fd = unsafe { libc::openat(parent, name.as_ptr(), flags, 0o600 as libc::c_uint) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn walk(path: &Path) -> io::Result<File> {
    if !path.is_absolute() || path.file_name().is_none_or(|name| name != "exchange") {
        return Err(invalid("expected an absolute public exchange directory"));
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY;
    let mut dir = open_at(libc::AT_FDCWD, c"/", flags)?;
    let mut canonical = PathBuf::from("/");
    for part in path.components().skip(1) {
        let Component::Normal(component) = part else { return Err(invalid("noncanonical exchange path")) };
        let name = CString::new(component.as_bytes()).map_err(|_| invalid("invalid exchange path"))?;
        dir = open_at(dir.as_raw_fd(), &name, flags)?;
        canonical.push(component);
    }
    if path.as_os_str() != canonical.as_os_str() {
        return Err(invalid("noncanonical exchange path"));
    }
    Ok(dir)
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

fn entry(dir: &File, name: &CStr) -> io::Result<libc::stat> {
    let mut row = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: dir and name remain live, fstatat initializes row on success.
    if unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), row.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let row = unsafe { row.assume_init() };
    if row.st_mode & libc::S_IFMT != libc::S_IFREG || row.st_nlink != 1 || row.st_size < 0 {
        return Err(invalid("expected a single-link regular exchange record"));
    }
    Ok(row)
}

fn verify_file(row: &libc::stat, opened: &File, size: u64) -> io::Result<()> {
    let meta = opened.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.len() != size
        || row.st_size as u64 != size
        || row.st_dev as u64 != meta.dev()
        || row.st_ino as u64 != meta.ino()
    {
        return Err(invalid("replaced, aliased or invalid exchange record"));
    }
    Ok(())
}

fn verify_entry(dir: &File, name: &CStr, opened: &File, size: u64) -> io::Result<()> {
    verify_file(&entry(dir, name)?, opened, size)
}

fn load(dir: &File, name: &CStr, max: usize) -> io::Result<Option<(File, Vec<u8>)>> {
    let before = match entry(dir, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let size = before.st_size as u64;
    if size > max as u64 {
        return Err(invalid("exchange record exceeds its size limit"));
    }
    let file = open_at(dir.as_raw_fd(), name, libc::O_RDONLY)?;
    verify_file(&before, &file, size)?;
    let revision = || -> io::Result<_> {
        let m = file.metadata()?;
        Ok((m.ctime(), m.ctime_nsec(), m.mtime(), m.mtime_nsec()))
    };
    let stamp = revision()?;
    let mut bytes = Vec::new();
    (&file).take(size + 1).read_to_end(&mut bytes)?;
    verify_entry(dir, name, &file, size)?;
    if bytes.len() as u64 != size || stamp != revision()? {
        return Err(invalid("exchange record changed during read"));
    }
    Ok(Some((file, bytes)))
}

pub(super) struct Directory {
    path: PathBuf,
    dir: File,
    marker: File,
    policy: Hash64,
    // One serial service owns all publication turns. Start dirty because a
    // previous process might have exited after rename but before fsync.
    sync_pending: AtomicBool,
}

impl Directory {
    pub(super) fn open(path: &Path, policy: Hash64) -> io::Result<Self> {
        let dir = walk(path)?;
        let (marker, bytes) = load(&dir, c"policy-id", 64)?.ok_or_else(|| invalid("missing duty exchange policy"))?;
        if bytes.as_slice() != policy.as_byte_slice() {
            return Err(invalid("different public exchange policy"));
        }
        let this = Self { path: path.to_owned(), dir, marker, policy, sync_pending: AtomicBool::new(true) };
        this.check()?;
        Ok(this)
    }

    pub(super) fn sync_pending(&self) -> io::Result<()> {
        if self.sync_pending.load(Ordering::Acquire) {
            self.check()?;
            self.dir.sync_all()?;
            self.check()?;
            self.sync_pending.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub(super) fn check(&self) -> io::Result<()> {
        if !same(&self.dir.metadata()?, &walk(&self.path)?.metadata()?) {
            return Err(invalid("public exchange directory changed"));
        }
        let (marker, bytes) = load(&self.dir, c"policy-id", 64)?.ok_or_else(|| invalid("missing duty exchange policy"))?;
        if self.policy == Hash64::default()
            || bytes.as_slice() != self.policy.as_byte_slice()
            || !same(&self.marker.metadata()?, &marker.metadata()?)
        {
            return Err(invalid("public exchange policy changed"));
        }
        Ok(())
    }

    pub(super) fn distinct(&self, other: &Self) -> io::Result<()> {
        self.check()?;
        other.check()?;
        if same(&self.dir.metadata()?, &other.dir.metadata()?) || self.policy != other.policy {
            return Err(invalid("expected separate public directories for the same policy"));
        }
        Ok(())
    }

    pub(super) fn read(&self, name: &str, max: usize) -> io::Result<Option<Vec<u8>>> {
        let name = public_name(name)?;
        self.check()?;
        let record = load(&self.dir, &name, max)?;
        self.check()?;
        Ok(record.map(|(_, bytes)| bytes))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn publish_new(dir: &File, from: &CStr, to: &CStr) -> io::Result<bool> {
    let fd = dir.as_raw_fd();
    // SAFETY: both names are live NUL-terminated components in the same
    // pinned directory. No fallback to a replacing rename or hard link.
    #[cfg(target_os = "linux")]
    let rc = unsafe { libc::syscall(libc::SYS_renameat2, fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_NOREPLACE) };
    #[cfg(target_os = "macos")]
    let rc = unsafe { libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL) };
    if rc == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::AlreadyExists { Ok(false) } else { Err(error) }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn publish_new(_: &File, _: &CStr, _: &CStr) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}

struct Temporary<'a> {
    dir: &'a File,
    name: CString,
    file: File,
    published: bool,
}

impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        if !self.published
            && let Ok(meta) = self.file.metadata()
            && verify_entry(self.dir, &self.name, &self.file, meta.len()).is_ok()
        {
            // SAFETY: this name is generated only for an exclusively created
            // temporary. Never clean up an exchange record or a changed name.
            unsafe {
                libc::unlinkat(self.dir.as_raw_fd(), self.name.as_ptr(), 0);
            }
        }
    }
}

impl Directory {
    // An error after exclusive rename can leave the original visible.
    // Retry only the identical record. Successful repetition syncs the directory.
    pub(super) fn publish(&self, name: &str, data: &[u8], recheck: impl FnOnce() -> io::Result<()>) -> io::Result<bool> {
        let target = public_name(name)?;
        if data.is_empty() {
            return Err(invalid("empty public exchange record"));
        }
        let created = match self.read(name, data.len())? {
            Some(existing) if existing != data => return Err(invalid("conflicting public exchange record")),
            Some(_) => {
                recheck()?;
                false
            }
            None => {
                let temp = CString::new(format!(".duty-{:032x}", rand::random::<u128>())).expect("ASCII temporary name");
                let file = open_at(self.dir.as_raw_fd(), &temp, libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
                let mut pending = Temporary { dir: &self.dir, file, name: temp, published: false };
                pending.file.write_all(data)?;
                pending.file.sync_all()?;
                recheck()?;
                self.check()?;
                let (staged, bytes) =
                    load(&self.dir, &pending.name, data.len())?.ok_or_else(|| invalid("lost staged exchange record"))?;
                if !same(&staged.metadata()?, &pending.file.metadata()?) || bytes != data {
                    return Err(invalid("staged exchange record changed before publication"));
                }
                // Even a failed remote rename can have an uncertain outcome.
                self.sync_pending.store(true, Ordering::Release);
                pending.published = publish_new(&self.dir, &pending.name, &target)?;
                pending.published
            }
        };
        self.sync_pending.store(true, Ordering::Release);
        self.sync_pending()?;
        if self.read(name, data.len())?.as_deref() != Some(data) {
            return Err(invalid("lost or conflicting public exchange record"));
        }
        Ok(created)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn setup() -> (tempfile::TempDir, PathBuf, Directory) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap().join("exchange");
        fs::create_dir(&path).unwrap();
        let policy = Hash64::from_u64_word(4);
        fs::write(path.join("policy-id"), policy.as_byte_slice()).unwrap();
        let dir = Directory::open(&path, policy).unwrap();
        (root, path, dir)
    }

    #[test]
    fn reopening_retries_the_directory_sync_even_when_every_file_is_present() {
        let (_root, path, dir) = setup();
        let name = format!("{}.packet", "e".repeat(128));
        dir.publish(&name, b"reply", || Ok(())).unwrap();
        assert!(!dir.sync_pending.load(Ordering::Acquire));
        let reopened = Directory::open(&path, dir.policy).unwrap();
        assert!(reopened.sync_pending.load(Ordering::Acquire));
        reopened.sync_pending().unwrap();
        assert!(!reopened.sync_pending.load(Ordering::Acquire));
        assert_eq!(reopened.read(&name, 5).unwrap().unwrap(), b"reply");
    }

    #[test]
    fn only_public_actions_are_read_or_published() {
        let (_root, path, dir) = setup();
        let id = "a".repeat(128);
        for name in [
            format!("duty-{id}.schedule"),
            format!("enroll-{id}-2.proof"),
            format!("enroll-{id}-2.packet"),
            format!("{id}.request"),
            format!("{id}.packet"),
        ] {
            assert_eq!(dir.read(&name, 1).unwrap(), None);
            assert!(dir.publish(&name, b"x", || Ok(())).unwrap());
            assert!(!dir.publish(&name, b"x", || Ok(())).unwrap());
            assert!(dir.publish(&name, b"y", || Ok(())).is_err());
            assert_eq!(dir.read(&name, 1).unwrap().as_deref(), Some(&b"x"[..]));
            assert!(dir.read(&name, 0).is_err());
        }
        for bad in ["policy-id", "worker-mode", "../x", &format!("enroll-{id}-01.proof"), &format!("{id}.intent")] {
            assert!(dir.publish(bad, b"x", || panic!()).is_err());
            assert!(dir.read(bad, 64).is_err());
        }
        assert!(Directory::open(&path, Hash64::from_u64_word(5)).is_err());
        assert!(dir.distinct(&Directory::open(&path, dir.policy).unwrap()).is_err());
    }

    #[test]
    fn concurrent_writer_is_compared_and_failed_callback_leaves_no_record() {
        let (_root, path, dir) = setup();
        let name = format!("{}.packet", "b".repeat(128));
        assert!(dir.publish(&name, b"a", || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        let target = path.join(&name);
        assert!(!dir.publish(&name, b"a", || fs::write(&target, b"a")).unwrap());
        fs::remove_file(&target).unwrap();
        assert!(dir.publish(&name, b"a", || fs::write(&target, b"b")).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"b");
        assert_eq!(fs::read_dir(&path).unwrap().count(), 2);
    }

    #[test]
    fn same_size_change_during_recheck_prevents_publication() {
        let (_root, path, dir) = setup();
        let target = format!("{}.packet", "c".repeat(128));
        assert!(
            dir.publish(&target, b"x", || {
                let stage = fs::read_dir(&path)?
                    .map(Result::unwrap)
                    .find(|entry| entry.file_name().as_bytes().starts_with(b".duty-"))
                    .unwrap();
                fs::write(stage.path(), b"y")
            })
            .is_err()
        );
        assert!(!path.join(&target).exists());
    }

    #[test]
    fn replaced_marker_or_mount_cannot_redirect_publication() {
        let (root, path, dir) = setup();
        let target = format!("{}.request", "a".repeat(128));
        assert!(
            dir.publish(&target, b"a", || {
                fs::rename(path.join("policy-id"), root.path().join("old-marker"))?;
                fs::write(path.join("policy-id"), dir.policy.as_byte_slice())
            })
            .is_err()
        );
        assert!(!path.join(&target).exists());
        let (other, other_path, other_dir) = setup();
        let moved = other.path().join("old-exchange");
        assert!(
            other_dir
                .publish(&target, b"a", || {
                    fs::rename(&other_path, &moved)?;
                    symlink(&path, &other_path)
                })
                .is_err()
        );
        assert!(!moved.join(&target).exists() && !path.join(&target).exists());
        assert!(Directory::open(&other_path, dir.policy).is_err());
    }

    #[test]
    fn reject_symlink_and_multiple_names_before_copying() {
        let (root, path, dir) = setup();
        let source = root.path().join("other");
        fs::write(&source, b"x").unwrap();
        let name = format!("{}.packet", "d".repeat(128));
        let dest = path.join(&name);
        symlink(&source, &dest).unwrap();
        assert!(dir.read(&name, 1).is_err());
        fs::remove_file(&dest).unwrap();
        fs::hard_link(&source, &dest).unwrap();
        assert!(dir.publish(&name, b"x", || panic!()).is_err());
    }
}
