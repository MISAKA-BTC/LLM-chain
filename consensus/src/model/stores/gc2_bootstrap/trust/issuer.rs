//! Publish only an already-verified physical owner to local readers.
//! A stale file alone never grants a signing permit.
use super::{Decision, File, Guard, HEALTHY, Path, Write, companion, fs, invalid, io, read, unavailable};

impl Guard {
    /// Pin the actual issuer before publishing it, or on first inspection
    /// of an already stopped owner after restart. A cloned descriptor would
    /// keep the old publication lock alive after withdraw_companion().
    pub(super) fn remember_issuer(&self, owner: &File) -> io::Result<()> {
        let path = self.evidence.join(companion::OWNER);
        super::mounted::same(owner, &path)?;
        if let Some(archive) = &self.archived {
            archive.published_owner(&path)?;
        }
        if let Some((_, original)) = &self.corrected {
            super::mounted::same(original, &path)?;
        }
        if self.retained_issuer.get().is_none() {
            let identity = File::open(&path)?;
            super::mounted::same(&identity, &path)?;
            super::mounted::same(owner, &path)?;
            let _ = self.retained_issuer.set(identity);
        }
        super::mounted::same(self.retained_issuer.get().ok_or_else(|| unavailable("missing retained issuer"))?, &path)?;
        super::mounted::same(owner, &path)
    }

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

    pub(super) fn check_companion(&self, path: &Path, allow_prior: bool) -> io::Result<bool> {
        let row = read(path)?;
        Ok(row == self.manifest || (allow_prior && self.manifest.transition(Some(&row))? == Decision::Update))
    }

    pub(super) fn publish_companion(&self) -> io::Result<()> {
        self.check_directory()?;
        let mut gate = self.companion.lock().map_err(|_| unavailable("issuer gate unavailable"))?;
        if self.is_held() {
            return Err(unavailable("issuer is stopped"));
        }
        if let Some(owner) = gate.as_ref() {
            return self.remember_issuer(owner);
        }
        // Exclude leaf calls during an independently approved update.
        let marker = File::open(self.evidence.join(HEALTHY))?;
        marker.try_lock().map_err(io::Error::from)?;
        let marker_path = self.evidence.join(HEALTHY);
        super::mounted::same(&marker, &marker_path)?;
        if !self.same_marker(&marker_path)? {
            return Err(unavailable("bootstrap signing marker changed"));
        }
        let path = self.evidence.join(companion::OWNER);
        let prior = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && self.check_companion(&path, true)? => {
                let f = File::open(&path)?;
                f.try_lock().map_err(io::Error::from)?;
                Some(f)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.archived.is_none() => None,
            _ => return Err(invalid("invalid or unreadable previous issuer")),
        };
        let owner = match prior {
            Some(f) if read(&path)? == self.manifest => f,
            Some(f) if self.archived.is_some() => {
                super::mounted::same(&f, &path)?;
                self.archived.as_ref().ok_or_else(|| invalid("missing recovery archive"))?.install_successor(&path, self.manifest)?
            }
            _ => {
                // The existing generation is never truncated. Interrupted
                // staging leaves an unknown file and therefore a hold.
                let staged = self.evidence.join("issuer-v1.staging");
                let mut f = File::options().read(true).write(true).create_new(true).open(&staged)?;
                f.try_lock().map_err(io::Error::from)?;
                f.write_all(&borsh::to_vec(&self.manifest)?)?;
                f.sync_all()?;
                fs::rename(&staged, &path)?;
                File::open(&self.evidence)?.sync_all()?;
                f
            }
        };
        if self.is_held() || read(&path)? != self.manifest {
            return Err(unavailable("issuer generation changed during publication"));
        }
        self.remember_issuer(&owner)?;
        super::mounted::same(&marker, &marker_path)?;
        *gate = Some(owner);
        Ok(())
    }
}
