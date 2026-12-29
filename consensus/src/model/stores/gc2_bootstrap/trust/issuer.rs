//! Publish only an already-verified physical owner to local readers.
//! A stale file alone never grants a signing permit.
use super::{Decision, File, Guard, HEALTHY, Path, Write, companion, fs, invalid, io, read, unavailable};

impl Guard {
    pub(super) fn withdraw_companion(&self) {
        drop(self.companion.lock().unwrap_or_else(|e| e.into_inner()).take());
    }

    pub(super) fn companion_present(&self) -> io::Result<bool> {
        let gate = self.companion.lock().map_err(|_| unavailable("issuer gate unavailable"))?;
        let Some(owner) = gate.as_ref() else { return Ok(true) };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let open = owner.metadata()?;
            let named = fs::symlink_metadata(self.evidence.join(companion::OWNER))?;
            Ok(named.is_file() && named.dev() == open.dev() && named.ino() == open.ino())
        }
        #[cfg(not(unix))]
        {
            let _ = owner;
            Ok(false)
        }
    }

    pub(super) fn check_companion(&self, path: &Path) -> io::Result<bool> {
        let row = read(path)?;
        Ok(row == self.manifest
            || (!self.published.load(std::sync::atomic::Ordering::Acquire)
                && self.manifest.transition(Some(&row))? == Decision::Update))
    }

    pub(super) fn publish_companion(&self) -> io::Result<()> {
        self.check_directory()?;
        let mut gate = self.companion.lock().map_err(|_| unavailable("issuer gate unavailable"))?;
        if self.is_held() {
            return Err(unavailable("issuer is stopped"));
        }
        if gate.is_some() {
            return Ok(());
        }
        // Exclude leaf calls during an independently approved update.
        let marker = File::open(self.evidence.join(HEALTHY))?;
        marker.try_lock().map_err(io::Error::from)?;
        let path = self.evidence.join(companion::OWNER);
        let mut owner = match File::options().read(true).write(true).create_new(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && self.check_companion(&path)? => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if fs::symlink_metadata(&path)?.nlink() != 1 {
                        return Err(invalid("linked issuer record"));
                    }
                }
                File::options().read(true).write(true).open(&path)?
            }
            Err(e) => return Err(e),
        };
        owner.try_lock().map_err(io::Error::from)?;
        let bytes = borsh::to_vec(&self.manifest)?;
        // Avoid rewriting a retained generation on a normal restart.
        if owner.metadata()?.len() == 0 || fs::read(&path)? != bytes {
            owner.set_len(0)?;
            owner.write_all(&bytes)?;
            owner.sync_all()?;
            File::open(&self.evidence)?.sync_all()?;
        }
        if self.is_held() || read(&path)? != self.manifest {
            return Err(unavailable("issuer generation changed during publication"));
        }
        *gate = Some(owner);
        Ok(())
    }
}
