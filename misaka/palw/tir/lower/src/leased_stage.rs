//! Private work directories with a process-held lease for restart-time reclamation.
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub struct Stage {
    directory: TempDir,
    #[cfg(unix)]
    _lease: File,
    payload: PathBuf,
}

impl Stage {
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }

    pub fn path(&self) -> &Path {
        &self.payload
    }
}

#[cfg(unix)]
pub fn lock(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    // SAFETY: flock takes a live descriptor and retains no borrowed memory.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock { Ok(false) } else { Err(e) }
}

#[cfg(not(unix))]
pub fn lock(_: &File) -> io::Result<bool> {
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
            Err(e)
                if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
                    || e.raw_os_error() == Some(libc::ELOOP) =>
            {
                continue;
            }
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

pub enum Purpose {
    Job,
    Import,
    Chunks,
}

pub fn create(parent: &Path, name: &std::ffi::OsStr, purpose: Purpose) -> io::Result<Stage> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let kind = match purpose {
        Purpose::Job => "job",
        Purpose::Import => "import",
        Purpose::Chunks => "chunks",
    };
    let digest = blake2b_simd::blake2b(name.as_encoded_bytes()).to_hex();
    let prefix = format!(".palw-{kind}-{}-", &digest[..32]);
    #[cfg(unix)]
    reclaim(parent, &prefix)?;
    let directory = builder.prefix(&prefix).tempdir_in(parent)?;
    // Make the lease discoverable only after taking the lock. No payload
    // can exist before a worker dying here has installed its lease.
    #[cfg(unix)]
    let lease = {
        let mut lease = tempfile::NamedTempFile::new_in(directory.path())?;
        std::io::Write::write_all(lease.as_file_mut(), &lease_tag(&directory.path().metadata()?))?;
        if !lock(lease.as_file())? {
            return Err(io::Error::other("cannot lock new stage lease"));
        }
        lease.persist(directory.path().join("owner-v1"))?
    };
    let payload = directory.path().join("payload");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&payload)?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir(&payload)?;
    Ok(Stage {
        directory,
        #[cfg(unix)]
        _lease: lease,
        payload,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn retry_reclaims_abandoned_payload_and_preserves_concurrent_work() {
        let parent = tempfile::tempdir().unwrap();
        let name = std::ffi::OsStr::new("model");
        let create_stage = || create(parent.path(), name, Purpose::Import).unwrap();
        let active = create_stage();
        let abandoned = create_stage();
        std::fs::write(abandoned.path().join("partial"), [0; 1024]).unwrap();
        let Stage { directory, _lease, .. } = abandoned;
        let orphan = directory.into_path();
        drop(_lease);
        let other = create(parent.path(), name, Purpose::Chunks).unwrap();
        assert!(orphan.is_dir());

        // A lookalike with a symlink marker cannot claim the identity of the real directory.
        let lookalike = parent.path().join(format!("{}-other", orphan.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir(&lookalike).unwrap();
        std::os::unix::fs::symlink(orphan.join("owner-v1"), lookalike.join("owner-v1")).unwrap();
        let retry = create_stage();
        assert!(!orphan.exists());
        assert!(active.path().is_dir() && other.path().is_dir() && retry.path().is_dir());
        assert!(lookalike.is_dir());
    }
}
