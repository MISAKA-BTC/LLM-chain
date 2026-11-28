use std::{
    fs::{self, File},
    io,
    path::Path,
};
pub(super) const GENERATION_PREFIX: &str = "qf1-original-v1-";
pub(super) const PENDING_MANIFEST: &str = ".qf1-pending-manifest-v1";

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn generation_handle(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)
}

/// Reclaim abandoned private generations in a trusted, locally managed parent.
/// The writer locks the directory before creating the pending manifest. A sealed
/// manifest always takes precedence, including after a crash during publication.
pub fn recover_retained_generations(parent: &Path) -> io::Result<u64> {
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    return Err(io::Error::other("TRACE storage reservation unavailable"));
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::fs::{FlockOperation, flock};
        let mut reclaimed = 0;
        'candidates: for entry in fs::read_dir(parent)? {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().starts_with(GENERATION_PREFIX) || !entry.file_type()?.is_dir() {
                continue;
            }
            let path = entry.path();
            let pending = path.join(PENDING_MANIFEST);
            if !pending.try_exists()? {
                continue;
            }
            let guard = match generation_handle(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            match flock(&guard, FlockOperation::NonBlockingLockExclusive) {
                Err(rustix::io::Errno::WOULDBLOCK) => continue,
                result => result?,
            }
            // Both names can briefly exist when publishing without clobbering.
            match path.join("manifest").symlink_metadata() {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            match pending.symlink_metadata() {
                Ok(meta) if meta.is_file() => {}
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
            // Preserve unrecognized contents. Remove the ownership marker last
            // so another startup can finish after a crash during reclamation.
            let mut payloads = Vec::new();
            for item in fs::read_dir(&path)? {
                let item = item?;
                let name = item.file_name();
                let name = name.to_string_lossy();
                if name == PENDING_MANIFEST || (name == super::super::super::storage::RETAINED_LEASE && item.file_type()?.is_file()) {
                    continue;
                }
                let level = name.strip_prefix("level-").and_then(|n| n.parse::<u8>().ok());
                if !item.file_type()?.is_file()
                    || !(matches!(&*name, "records" | "offsets" | "values")
                        || level.is_some_and(|h| h < 64 && name == format!("level-{h}")))
                {
                    continue 'candidates;
                }
                payloads.push(item.path());
            }
            for file in payloads {
                fs::remove_file(file)?;
            }
            guard.sync_all()?;
            // Return the generation's quota only after its payloads have been removed.
            match fs::remove_file(path.join(super::super::super::storage::RETAINED_LEASE)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                result => result?,
            }
            fs::remove_file(pending)?;
            fs::remove_dir(&path)?;
            reclaimed += 1;
        }
        if reclaimed > 0 {
            File::open(parent)?.sync_all()?;
        }
        Ok(reclaimed)
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::super::{Plan, RunControl, Writer};
    use super::*;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    fn writer(parent: &Path) -> Writer {
        let mut plan = Plan::new(parent, 65536, 1024, 1, 8, 72).unwrap();
        plan.reserve(&parent.join("quota"), plan.file_bytes.try_into().unwrap(), &RunControl::new(None)).unwrap();
        Writer::open(plan, &[1], &RunControl::new(None)).unwrap()
    }

    #[test]
    fn killed_writer_releases_only_unsealed_generation() {
        const CHILD_DIR: &str = "MISAKA_TEST_QF1_CRASH_PARENT";
        if let Some(parent) = std::env::var_os(CHILD_DIR) {
            let _writer = writer(Path::new(&parent));
            // Tell the parent that opening and preallocation have completed.
            println!("READY");
            std::io::stdout().flush().unwrap();
            std::io::stdin().read_exact(&mut [0]).expect("parent should kill this process");
            return;
        }
        let parent = tempfile::tempdir().unwrap();
        fs::create_dir(parent.path().join("quota")).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "node::qf1::trace::archive::recovery::tests::killed_writer_releases_only_unsealed_generation",
                "--nocapture",
            ])
            .env(CHILD_DIR, parent.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::BufRead;
        let ready = io::BufReader::new(child.stdout.take().unwrap()).lines().any(|line| line.unwrap().contains("READY"));
        // Always reap before asserting any conditions in the parent.
        let live = recover_retained_generations(parent.path());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready);
        assert_eq!(live.unwrap(), 0);
        let stale = parent
            .path()
            .read_dir()
            .unwrap()
            .map(Result::unwrap)
            .find(|e| e.file_name().to_string_lossy().starts_with(GENERATION_PREFIX))
            .unwrap()
            .path();
        let bytes = fs::read(stale.join(super::super::super::super::storage::RETAINED_LEASE)).unwrap();
        let cap = u64::from_le_bytes(bytes.try_into().unwrap());
        let pool = crate::shared_pool::ledger::SharedBudget::open_named(
            &parent.path().join("quota"),
            "pgm1-retained-pool-v1",
            cap,
            None,
            None,
        )
        .unwrap();
        assert!(pool.reserve(1).is_err());
        assert!(stale.join("records").is_file());

        // A sealed generation may still have a pending name after interruption
        // during atomic publication. Even a damaged manifest must be preserved.
        let sealed = parent.path().join(format!("{GENERATION_PREFIX}sealed"));
        fs::create_dir(&sealed).unwrap();
        fs::write(sealed.join(PENDING_MANIFEST), []).unwrap();
        fs::write(sealed.join("manifest"), b"keep").unwrap();
        let unknown = parent.path().join(format!("{GENERATION_PREFIX}unknown"));
        fs::create_dir(&unknown).unwrap();
        fs::write(unknown.join(PENDING_MANIFEST), []).unwrap();
        fs::write(unknown.join("foreign"), b"keep").unwrap();

        assert_eq!(recover_retained_generations(parent.path()).unwrap(), 1);
        assert!(!stale.exists());
        pool.reserve(cap).unwrap();
        assert_eq!(fs::read(sealed.join("manifest")).unwrap(), b"keep");
        assert_eq!(fs::read(unknown.join("foreign")).unwrap(), b"keep");
        assert_eq!(recover_retained_generations(parent.path()).unwrap(), 0);
    }
}
