//! Keep all output files private until the entire pinned job has succeeded.
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub struct Stage {
    directory: TempDir,
    _lease: File,
    payload: PathBuf,
}

impl Stage {
    pub fn path(&self) -> &Path {
        &self.payload
    }
}

#[cfg(unix)]
pub(super) fn lock(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    // SAFETY: flock takes a live descriptor and retains no borrowed memory.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock { Ok(false) } else { Err(e) }
}

#[cfg(not(unix))]
pub(super) fn lock(_: &File) -> io::Result<bool> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "job lease requires Unix"))
}

#[cfg(unix)]
fn reclaim(parent: &Path, prefix: &str) -> io::Result<()> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    for entry in parent.read_dir()? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with(prefix) {
            continue;
        }
        let dir = entry.path();
        let metadata = match dir.symlink_metadata() {
            Ok(m) if m.is_dir() => m,
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let mut lease = match File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(dir.join("owner-v1")) {
            Ok(lease) => lease,
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => continue,
            Err(e) => return Err(e),
        };
        if !lease.metadata()?.is_file() || !lock(&lease)? {
            continue;
        }
        let mut tag = [0; 24];
        if lease.read_exact(&mut tag).is_ok() && tag == lease_tag(&metadata) {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn lease_tag(metadata: &std::fs::Metadata) -> [u8; 24] {
    use std::os::unix::fs::MetadataExt;
    let mut tag = [0; 24];
    tag[..8].copy_from_slice(b"PALWJOB1");
    tag[8..16].copy_from_slice(&metadata.dev().to_le_bytes());
    tag[16..].copy_from_slice(&metadata.ino().to_le_bytes());
    tag
}

pub fn stage(dest: &Path) -> io::Result<Stage> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "atomic job publication requires macOS or Linux"));
    }
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let name = dest.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let digest = blake2b_simd::blake2b(name.as_encoded_bytes()).to_hex();
    let prefix = format!(".palw-job-{}-", &digest[..32]);
    #[cfg(unix)]
    reclaim(parent, &prefix)?;
    match std::fs::symlink_metadata(dest) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "job destination already exists")),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    let directory = builder.prefix(&prefix).tempdir_in(parent)?;
    // Make the lease discoverable only after taking the lock. No payload
    // can exist before a worker dying here has installed its lease.
    let mut lease = tempfile::NamedTempFile::new_in(directory.path())?;
    #[cfg(unix)]
    std::io::Write::write_all(lease.as_file_mut(), &lease_tag(&directory.path().metadata()?))?;
    if !lock(lease.as_file())? {
        return Err(io::Error::other("cannot lock new job lease"));
    }
    let lease = lease.persist(directory.path().join("owner-v1"))?;
    let payload = directory.path().join("payload");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&payload)?;
    }
    Ok(Stage { directory, _lease: lease, payload })
}

pub fn publish(stage: Stage, dest: &Path, check: impl Fn() -> io::Result<()>) -> io::Result<()> {
    // The payload contains the completed report and (for producers) its Readout.
    // Flush them before making either visible at the public job path.
    for entry in stage.path().read_dir()? {
        check()?;
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            return Err(io::Error::other("unexpected entry in completed job directory"));
        }
        File::open(entry.path())?.sync_all()?;
    }
    File::open(stage.path())?.sync_all()?;
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let destination_parent = File::open(parent)?;
    let staging_parent = File::open(stage.directory.path())?;
    check()?;
    rename_exclusive(stage.path(), dest)?;
    // A failure here is observable after the exclusive rename. Preserve the
    // completed destination so that the caller can inspect or replay it.
    destination_parent
        .sync_all()
        .and_then(|()| staging_parent.sync_all())
        .map_err(|error| io::Error::new(error.kind(), format!("job is published but directory sync failed: {error}")))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_exclusive(src: &Path, dst: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
    // SAFETY: both NUL-terminated path buffers live through the call.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, src.as_ptr(), libc::AT_FDCWD, dst.as_ptr(), libc::RENAME_NOREPLACE)
    };
    if result != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn rename_exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "atomic job publication requires macOS or Linux"))
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn final_cancellation_keeps_synced_files_private_and_allows_retry() {
        let parent = tempfile::tempdir().unwrap();
        let dest = parent.path().join("original");
        let prepare = || {
            let stage = stage(&dest).unwrap();
            std::fs::write(stage.path().join("report.json"), b"{}").unwrap();
            std::fs::write(stage.path().join("readout.i32le"), [1, 2, 3, 4]).unwrap();
            stage
        };
        let checks = Cell::new(0);
        let err = publish(prepare(), &dest, || {
            checks.set(checks.get() + 1);
            if checks.get() == 3 { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(!dest.exists());
        publish(prepare(), &dest, || Ok(())).unwrap();
        assert_eq!(std::fs::read(dest.join("report.json")).unwrap(), b"{}");
        assert_eq!(std::fs::read(dest.join("readout.i32le")).unwrap(), [1, 2, 3, 4]);
    }
}
