//! Publish only an already-verified physical owner to local readers.
//! A stale file alone never grants a signing permit.
use super::{Decision, File, Guard, HEALTHY, Path, Write, companion, fs, invalid, io, read, unavailable};

#[derive(Debug)]
pub(super) struct Publication {
    // Drop the external publication lease before releasing the issuer.
    recovery: Option<(companion::recovery::Watch, File)>,
    owner: File,
}

impl Publication {
    fn recovered(owner: File, evidence: &Path, release: super::Release, records: &[companion::recovery::Record]) -> io::Result<Self> {
        // Do not open a lease which only the node can use. In particular,
        // a retained copy of the first issuer is not its original inode.
        super::mounted::same(&owner, &evidence.join(companion::OWNER))?;
        let watch = companion::recovery::Watch::for_writer(evidence, release, records)?;
        let path = watch.path();
        // The same independently verified history derives the same name
        // after restart. Re-locking the old inode would silently reattach
        // a writer which slept through withdrawal. Under the exclusive
        // marker, replace only a detached, empty, single-link lease. No
        // record, approval or binding can be reconstructed from this name.
        let lease = match File::create_new(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && fs::symlink_metadata(path)?.is_file() => {
                let retired = File::open(path)?;
                retired.try_lock().map_err(io::Error::from)?;
                watch.confirm()?;
                watch.confirm_lease(&retired)?;
                fs::remove_file(path)?;
                // Keep the old inode open through creation. An interruption
                // without a lease leaves both old and new writers blocked.
                File::create_new(path)?
            }
            Err(e) => return Err(e),
        };
        watch.confirm_lease(&lease)?;
        lease.try_lock().map_err(io::Error::from)?;
        // An old or incomplete inventory looks for an exclusive owner.
        // It must fail even if a companion starts after an archive loss.
        // Explicitly release while the marker is still exclusive. Do
        // not rely on converting a live lock on the same descriptor.
        owner.unlock()?;
        owner.try_lock_shared().map_err(io::Error::from)?;
        let publication = Publication { recovery: Some((watch, lease)), owner };
        publication.confirm()?;
        Ok(publication)
    }

    fn confirm(&self) -> io::Result<()> {
        if let Some((watch, lease)) = &self.recovery {
            watch.confirm()?;
            watch.confirm_lease(lease)?;
        }
        Ok(())
    }
}

fn sync_directory(path: &Path) -> io::Result<()> {
    let directory = File::open(path)?;
    super::mounted::same(&directory, path)?;
    directory.sync_all()?;
    super::mounted::same(&directory, path)
}

impl Guard {
    // The caller excludes marker readers and holds the installed owner
    // exclusively. Only a verified archive can select this publication.
    fn publication(&self, owner: File) -> io::Result<Publication> {
        let Some(current) = &self.archived else {
            if !self.history.is_empty() {
                return Err(invalid("cannot publish a partial recovery history"));
            }
            return self.issue_installed(owner, None, sync_directory);
        };
        self.confirm_archives()?;
        let records = self.history.iter().chain([current]).map(|archive| archive.writer_record()).collect::<io::Result<Vec<_>>>()?;
        let publication = self.issue_installed(owner, Some((&current.target, &records)), sync_directory)?;
        self.confirm_archives()?;
        Ok(publication)
    }

    // A restart can see the installed name even if the previous process
    // never finished syncing the rename. Complete both directory barriers
    // under the exclusive marker, including on a retry of the same owner.
    // A live lease recheck never comes through this cold publication path.
    fn issue_installed(
        &self,
        owner: File,
        recovered: Option<(&super::ManifestV1, &[companion::recovery::Record])>,
        mut sync: impl FnMut(&Path) -> io::Result<()>,
    ) -> io::Result<Publication> {
        let Some((target, records)) = recovered else {
            // First adoption already synced the directory before VERIFIED.
            if self.manifest.previous != super::Hash64::default() {
                sync(&self.evidence)?;
            }
            return Ok(Publication { recovery: None, owner });
        };
        let record = records.last().ok_or_else(|| invalid("missing recovery writer record"))?;
        // The handoff moved an entire directory. Later generations only
        // moved the pending owner out of that same recovery archive.
        let destination = if *target == self.manifest {
            self.evidence.parent().ok_or_else(|| invalid("missing custody parent"))?
        } else {
            self.evidence.as_path()
        };
        sync(destination)?;
        sync(&record.adopt.archive)?;
        Publication::recovered(owner, &self.evidence, self.release, records)
    }

    /// Pin the actual issuer before publishing it, or on first inspection
    /// of an already stopped owner after restart. A cloned descriptor would
    /// keep the old publication lock alive after withdraw_companion().
    pub(super) fn remember_issuer(&self, owner: &File) -> io::Result<()> {
        if self.retained_issuer.get().is_none() {
            let _ = self.check_known_issuer()?;
        }
        self.retain_issuer(owner)
    }

    fn retain_issuer(&self, owner: &File) -> io::Result<()> {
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
        let Some(publication) = gate.as_ref() else {
            // A live native writer may never outlast the publication
            // observed by companions, even on the very first generation.
            return Ok(!self.published.load(super::Ordering::Acquire) || self.is_held());
        };
        publication.confirm()?;
        let owner = &publication.owner;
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
        // Pin the cold owner separately: the archived successor may
        // still be pending, and must not replace this file during replay.
        if self.retained_issuer.get().is_none() && self.observed_issuer.get().is_none() {
            if !fs::symlink_metadata(path)?.is_file() {
                return Ok(false);
            }
            let identity = File::open(path)?;
            super::mounted::same(&identity, path)?;
            let row = read(path)?;
            if row != self.manifest && (!allow_prior || self.manifest.transition(Some(&row))? != Decision::Update) {
                return Ok(false);
            }
            super::mounted::same(&identity, path)?;
            let _ = self.observed_issuer.set((identity, row));
        }
        let Some(row) = self.check_known_issuer()? else { return Ok(false) };
        Ok(row == self.manifest || (allow_prior && self.manifest.transition(Some(&row))? == Decision::Update))
    }

    pub(super) fn check_known_issuer(&self) -> io::Result<Option<super::ManifestV1>> {
        let (identity, expected) = match (self.retained_issuer.get(), self.observed_issuer.get()) {
            (Some(installed), _) => (installed, self.manifest),
            (None, Some((file, prior))) => (file, *prior),
            (None, None) => return Ok(None),
        };
        let path = self.evidence.join(companion::OWNER);
        super::mounted::same(identity, &path)?;
        if read(&path)? != expected {
            return Err(invalid("observed issuer changed before publication"));
        }
        super::mounted::same(identity, &path)?;
        Ok(Some(expected))
    }

    // Only the factory's verified owner can save a loss detected before
    // the publication gate. A preliminary inventory scan stays read-only.
    pub(super) fn seal_publication(&self) -> io::Result<()> {
        if self.published.load(super::Ordering::Acquire) {
            return self.recheck_live_custody();
        }
        // The predecessor can be intact while the committed successor
        // or an archived payment original is missing. Preserve that first
        // failed observation, even if the file subsequently reappears.
        let result = self.confirm_prepared_custody().and_then(|()| {
            if !self.companion_present()? {
                return Err(unavailable("issuer lease changed before publication"));
            }
            Ok(())
        });
        if result.is_err() && !self.is_held() {
            self.note_custody_loss();
            self.save_detected_loss()?;
        }
        result
    }

    // Only a first adoption without a committed HEAD may create an owner.
    // Sync the original before the VERIFIED batch. Keep the marker exclusive
    // until the owner lock drops: no companion can interpret preparation as
    // publication, and no node permit is installed here.
    pub(super) fn prepare_initial_issuer(&self) -> io::Result<()> {
        let gate = self.companion.lock().map_err(|_| unavailable("issuer gate unavailable"))?;
        if gate.is_some()
            || self.is_held()
            || self.published.load(super::Ordering::Acquire)
            || self.archived.is_some()
            || !self.history.is_empty()
            || self.manifest.transition(None)? != Decision::First
        {
            return Err(invalid("only an unpublished first adoption may prepare the issuer"));
        }
        self.check_directory()?;
        let path = self.evidence.join(HEALTHY);
        let marker = File::open(&path)?;
        marker.try_lock().map_err(io::Error::from)?;
        super::mounted::same(&marker, &path)?;
        if !self.inspect_marker_files(false, false)? {
            return Err(unavailable("custody changed before issuer preparation"));
        }
        let owner = self.install_owner(true)?;
        owner.sync_all()?;
        File::open(&self.evidence)?.sync_all()?;
        self.remember_issuer(&owner)?;
        if self.is_held() || !self.inspect_marker_files(false, false)? {
            return Err(unavailable("custody changed before committing the first issuer"));
        }
        super::mounted::same(&marker, &path)?;
        drop(owner);
        Ok(())
    }

    pub(super) fn check_import_issuer(&self, prior: super::ManifestV1, decision: Decision) -> io::Result<()> {
        let owner = self.check_known_issuer()?.ok_or_else(|| unavailable("existing adoption lacks its original issuer"))?;
        // An update has not committed. Only a resumed, already committed
        // switch can still have its direct predecessor under the live name.
        if owner != prior && (decision != Decision::Resume || prior.transition(Some(&owner))? != Decision::Update) {
            return Err(invalid("issuer differs from the protected management head"));
        }
        Ok(())
    }

    // The management reader has already verified the unchanged physical
    // owner. A missing original is a stop, never a retry of first adoption.
    pub(super) fn check_committed_issuer(&self) -> io::Result<()> {
        if !self.is_held() && self.check_import_issuer(self.manifest, Decision::Resume).is_err() {
            self.note_custody_loss();
            self.save_detected_loss()?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn publish_companion(&self) -> io::Result<()> {
        if self.manifest.previous == super::Hash64::default() && self.retained_issuer.get().is_none() {
            self.prepare_initial_issuer()?;
        }
        self.publish_checked_companion(|| Ok(()))
    }

    pub(super) fn publish_writer(&self, confirm: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        self.publish_with(|owner| self.publication(owner), confirm)
    }

    fn publish_with(
        &self,
        issue: impl FnOnce(File) -> io::Result<Publication>,
        confirm: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        use super::super::recovery::availability::Wait;
        use super::Ordering;

        // A cold owner can be pending after a temporary refusal at the
        // lease or selected read, never after a partial install. Recheck
        // custody under the same marker before returning to the factory,
        // which retries the full binding under its original deadline.
        let mut rechecked = false;
        self.publish_under_marker(issue, confirm, &mut rechecked).inspect_err(|error| {
            let temporary = rechecked && matches!(Wait::classify(error), Some(Wait::Memory | Wait::Storage));
            if self.published.load(Ordering::Acquire) {
                self.withdraw_writer();
            } else if !temporary || self.is_held() {
                self.held.store(true, Ordering::Release);
                self.withdraw_companion();
            }
        })
    }

    #[cfg(test)]
    pub(super) fn publish_checked_companion(&self, confirm: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        self.publish_under_marker(|owner| self.publication(owner), confirm, &mut false)
    }

    fn publish_under_marker(
        &self,
        issue: impl FnOnce(File) -> io::Result<Publication>,
        confirm: impl FnOnce() -> io::Result<()>,
        rechecked: &mut bool,
    ) -> io::Result<()> {
        let mut gate = self.companion.lock().map_err(|_| unavailable("issuer gate unavailable"))?;
        if self.is_held() {
            return Err(unavailable("issuer is stopped"));
        }
        // A seal can be lost before we even enter the selected-history
        // callback. Withdraw the live owner before releasing any marker,
        // including a byte-identical replacement. A reader of the genuine
        // marker merely contends for the lock and is not a custody loss.
        let marker_path = self.evidence.join(HEALTHY);
        let marker = match self.check_directory().and_then(|()| File::open(&marker_path)) {
            Ok(file) => file,
            Err(error) => return self.publication_loss(gate, None, error),
        };
        let lock = marker.try_lock();
        let authenticated = super::mounted::same(&marker, &marker_path).and_then(|()| {
            if !self.same_marker(&marker_path)? {
                return Err(unavailable("bootstrap signing marker changed"));
            }
            Ok(())
        });
        if let Err(error) = authenticated {
            return self.publication_loss(gate, None, error);
        }
        let custody = |publication: Option<&Publication>| -> io::Result<()> {
            if !self.inspect_marker_files(false, false)? {
                return Err(unavailable("bootstrap custody changed during publication"));
            }
            if let Some(publication) = publication {
                self.remember_issuer(&publication.owner)?;
                publication.confirm()?;
            }
            super::mounted::same(&marker, &marker_path)
        };
        // Recheck the physical successor before replacing its incumbent.
        // Even a busy marker cannot conceal a changed prepared original.
        if gate.is_none()
            && let Err(error) = self.confirm_prepared_custody()
        {
            if self.is_held() {
                // A normal stop has already revoked the issuer.
                return Err(error);
            }
            return self.publication_loss(gate, lock.is_ok().then_some(&marker), error);
        }
        if let Err(busy) = lock {
            // A concurrent reader cannot conceal a lost payment original.
            // It still owns a shared marker, so defer its drain to idle.
            if let Some(current) = gate.as_ref()
                && let Err(error) = custody(Some(current))
            {
                return self.publication_loss(gate, None, error);
            }
            return Err(busy.into());
        }
        // Keep the actual lease local until every check succeeds. Even
        // rechecking a live publication excludes leaf calls. On failure the
        // lease must drop before the marker unlocks.
        let publication = match gate.take() {
            Some(current) => current,
            None => {
                let owner = self.install_owner(false)?;
                match issue(owner) {
                    Ok(publication) => publication,
                    Err(error) => {
                        // The old lease may already be unlinked. Do not
                        // reinstate it or ignore a concurrent archive loss.
                        if let Err(loss) = custody(None) {
                            return self.publication_loss(gate, Some(&marker), loss);
                        }
                        *rechecked = true;
                        return Err(error);
                    }
                }
            }
        };
        let verified = custody(Some(&publication)).and_then(|()| {
            // A selected read can wait on the database. Never let a stale
            // selection hide simultaneous loss of a required original.
            let selection = confirm();
            custody(Some(&publication))?;
            Ok(selection)
        });
        match verified {
            Ok(selection) => {
                *rechecked = true;
                selection?;
            }
            Err(error) => {
                drop(publication);
                return self.publication_loss(gate, Some(&marker), error);
            }
        }
        if self.is_held() {
            return Err(unavailable("issuer stopped during selected history check"));
        }
        *gate = Some(publication);
        // An external writer can observe the lease as soon as the marker
        // unlocks. Publish the matching local reader before that boundary.
        self.published.store(true, super::Ordering::Release);
        drop(marker);
        Ok(())
    }

    fn publication_loss(
        &self,
        mut gate: std::sync::MutexGuard<'_, Option<Publication>>,
        exclusive: Option<&File>,
        error: io::Error,
    ) -> io::Result<()> {
        self.held.store(true, super::Ordering::Release);
        self.custody_loss.store(true, super::Ordering::Release);
        drop(gate.take());
        drop(gate);
        // The factory can hold management locks. Revoke first and never
        // wait for a writer here. Keep the existing retry latch if the stop
        // record cannot yet be made durable.
        if exclusive.is_some() {
            self.mark_stopped()?;
            self.record_publication_loss()?;
        } else {
            self.save_detected_loss()?;
        }
        Err(error)
    }

    // Caller holds the exclusive marker and the local companion gate.
    fn install_owner(&self, first: bool) -> io::Result<File> {
        // Companions require an exclusive owner for a regular publication.
        // Even a displaced marker must not turn preparation into permission.
        let lock = |file: &File| if first { file.try_lock_shared() } else { file.try_lock() };
        let path = self.evidence.join(companion::OWNER);
        let prior = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && self.check_companion(&path, !first)? => {
                let f = File::open(&path)?;
                lock(&f).map_err(io::Error::from)?;
                super::mounted::same(&f, &path)?;
                let prior = self.check_known_issuer()?.ok_or_else(|| invalid("missing checked issuer"))?;
                Some((f, prior))
            }
            Err(e)
                if first
                    && e.kind() == io::ErrorKind::NotFound
                    && self.archived.is_none()
                    && self.observed_issuer.get().is_none()
                    && self.retained_issuer.get().is_none() =>
            {
                None
            }
            _ => return Err(invalid("invalid or unreadable previous issuer")),
        };
        let owner = match prior {
            Some((f, prior)) if prior == self.manifest => f,
            Some((f, _)) if self.archived.is_some() => {
                super::mounted::same(&f, &path)?;
                self.archived.as_ref().ok_or_else(|| invalid("missing recovery archive"))?.install_successor(&path, self.manifest)?
            }
            Some((f, _)) if self.pending_issuer.get().is_some() => self.install_local_successor(&f)?,
            previous => {
                // The existing generation is never truncated. Interrupted
                // staging leaves an unknown file and therefore a hold.
                let staged = self.evidence.join("issuer-v1.staging");
                let mut f = File::options().read(true).write(true).create_new(true).open(&staged)?;
                lock(&f).map_err(io::Error::from)?;
                f.write_all(&borsh::to_vec(&self.manifest)?)?;
                f.sync_all()?;
                super::mounted::same(&f, &staged)?;
                if let Some((previous, _)) = previous {
                    super::mounted::same(&previous, &path)?;
                    let _ = self.check_known_issuer()?;
                    fs::rename(&staged, &path)?;
                } else {
                    // A genuine first install cannot overwrite a different
                    // owner that appeared while the new file was syncing.
                    fs::hard_link(&staged, &path)?;
                    fs::remove_file(&staged)?;
                }
                // The caller syncs the directory before the first commit
                // or, for a successor, before granting a cold lease.
                f
            }
        };
        if self.is_held() || read(&path)? != self.manifest {
            return Err(unavailable("issuer generation changed during publication"));
        }
        // The checked direct-successor rename above is the only place
        // where the first observed physical issuer can change.
        self.retain_issuer(&owner)?;
        Ok(owner)
    }
}

#[cfg(all(test, unix))]
#[test]
fn cold_writer_waits_for_a_fresh_selected_read_without_granting_either_lease() {
    use super::super::recovery::availability::Wait;
    use super::{Ordering, tests::local};
    for wait in [Wait::Memory, Wait::Storage] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(dir.path());
        q.seal(true).unwrap();
        q.prepare_initial_issuer().unwrap();
        let owner = File::open(q.evidence.join(companion::OWNER)).unwrap();
        let refused = || {
            if wait == Wait::Memory {
                let denied = kaspa_database::prelude::StoreError::LocalResourceUnavailable("selected row".into());
                Err(crate::consensus::reader_store_io_error(denied))
            } else {
                Err(io::ErrorKind::StorageFull.into())
            }
        };
        let error = q.publish_writer(refused).unwrap_err();
        assert_eq!(Wait::classify(&error), Some(wait));
        assert!(!q.is_held() && !q.published.load(Ordering::Acquire));
        assert!(q.permit().is_err());
        owner.try_lock().unwrap();
        owner.unlock().unwrap();

        q.seal_publication().unwrap();
        let mut rechecked = false;
        q.publish_writer(|| {
            rechecked = true;
            Ok(())
        })
        .unwrap();
        assert!(rechecked && owner.try_lock_shared().is_err());
        drop(q.permit().unwrap());

        // The same refusal after activation revokes the live owner.
        assert!(q.publish_writer(refused).is_err());
        assert!(q.is_held() && q.permit().is_err());
        owner.try_lock().unwrap();
    }
}

#[cfg(all(test, unix))]
#[test]
fn cold_writer_never_treats_a_changed_selection_or_lost_original_as_resource_pressure() {
    use super::super::recovery::availability::{Wait, generation_changed};
    use super::tests::local;
    for lost in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(dir.path());
        q.seal(true).unwrap();
        q.prepare_initial_issuer().unwrap();
        let error = q.publish_writer(|| {
            if lost {
                fs::write(q.evidence.join("another-stop"), b"retained")?;
                return Err(Wait::Memory.error("selected row temporarily unavailable"));
            }
            Err(generation_changed("selected generation advanced"))
        });
        assert!(error.is_err() && q.is_held());
        assert!(q.permit().is_err() && q.companion.lock().unwrap().is_none());
        if lost {
            assert!(q.evidence.join("lost-custody-v1").is_file());
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn changed_selection_before_unlock_never_grants_a_local_or_companion_writer() {
    use super::{Ordering, tests::local};
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(d.path());
    guard.seal(true).unwrap();
    guard.prepare_initial_issuer().unwrap();
    let marker = File::open(guard.evidence.join(HEALTHY)).unwrap();
    let path = guard.evidence.join(companion::OWNER);
    let mut inspected = false;
    let changed = guard.publish_checked_companion(|| {
        inspected = true;
        assert!(marker.try_lock_shared().is_err());
        assert!(File::open(&path)?.try_lock_shared().is_err());
        assert!(!guard.published.load(Ordering::Acquire));
        Err(unavailable("selection changed after installation"))
    });
    assert!(inspected && changed.is_err());
    assert!(!guard.published.load(Ordering::Acquire));
    assert!(guard.companion.lock().unwrap().is_none());
    assert!(guard.permit().is_err());
    marker.try_lock_shared().unwrap();
    File::open(&path).unwrap().try_lock().unwrap();
    drop(marker);

    // Restart with the physical owner already in place. A fresh match
    // must still precede both permits, even after the failed attempt.
    let reopened = local(d.path());
    reopened
        .publish_checked_companion(|| {
            assert!(!reopened.published.load(Ordering::Acquire));
            Ok(())
        })
        .unwrap();
    assert!(File::open(&path).unwrap().try_lock_shared().is_err());
    drop(reopened.permit().unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn changed_custody_during_selection_blocks_both_first_publication_and_live_recheck_after_restart() {
    use super::tests::local;
    for live in [false, true] {
        for name in [HEALTHY, companion::OWNER, "another-stop"] {
            let dir = kaspa_database::utils::get_kaspa_tempdir();
            let root = dir.path().join("active");
            fs::create_dir(&root).unwrap();
            let guard = local(&root);
            guard.seal(true).unwrap();
            guard.prepare_initial_issuer().unwrap();
            if live {
                guard.publish_companion().unwrap();
            }
            let marker = File::open(root.join(HEALTHY)).unwrap();
            let changed = root.join(name);
            let mut checked = false;
            let result = guard.publish_checked_companion(|| {
                checked = true;
                assert!(marker.try_lock_shared().is_err());
                if name == "another-stop" {
                    fs::write(&changed, b"retained")?;
                    // A simultaneous selection failure cannot hide the new cause.
                    return Err(unavailable("selected history changed"));
                }
                let displaced = dir.path().join("displaced");
                fs::rename(&changed, &displaced)?;
                fs::copy(displaced, &changed)?;
                Ok(())
            });
            assert!(checked && result.is_err());
            assert!(guard.is_held() && guard.companion.lock().unwrap().is_none());
            assert!(!root.join(HEALTHY).exists());
            assert!(root.join("stopped-v1").is_file());
            assert_eq!(fs::read(root.join("lost-custody-v1")).unwrap(), borsh::to_vec(&guard.manifest).unwrap());
            if name == "another-stop" {
                assert_eq!(fs::read(&changed).unwrap(), b"retained");
            }
            assert!(guard.permit().is_err());
            assert!(!local(&root).healthy(true).unwrap());
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn active_writer_defers_only_the_custody_record_and_never_the_stop() {
    use super::{Ordering, tests::local};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let q = local(dir.path());
    q.seal(true).unwrap();
    q.publish_companion().unwrap();
    let marker = File::open(q.evidence.join(HEALTHY)).unwrap();
    q.publish_checked_companion(|| {
        assert!(marker.try_lock_shared().is_err());
        Ok(())
    })
    .unwrap();
    let active = q.permit().unwrap();
    let other = q.evidence.join("another-stop");
    assert!(q.publish_checked_companion(|| fs::write(&other, b"retained")).is_err());
    assert!(q.is_held() && q.custody_loss.load(Ordering::Acquire));
    assert!(q.evidence.join("stopped-v1").is_file());
    File::open(q.evidence.join(companion::OWNER)).unwrap().try_lock().unwrap();
    assert!(q.interrupted_custody_loss().unwrap());
    drop(active);
    drop(q);
    // A restart must recover this cause even with a different stop
    // already present and no in-memory latch remaining.
    let q = local(dir.path());
    q.held.store(true, Ordering::Release);
    q.prepare_stopped_reader();
    q.published.store(true, Ordering::Release);
    q.check_custody().unwrap();
    assert_eq!(fs::read(other).unwrap(), b"retained");
    assert_eq!(fs::read(q.evidence.join("lost-custody-v1")).unwrap(), borsh::to_vec(&q.manifest).unwrap());
    assert!(!q.interrupted_custody_loss().unwrap());
    assert!(q.permit().is_err());
}

#[cfg(all(test, unix))]
fn recovered_fixture(root: &Path) -> (Guard, [companion::recovery::Record; 1]) {
    use super::tests::local;
    let active = root.join("current");
    let archive = root.join("prior");
    let old = archive.join("original");
    fs::create_dir(&active).unwrap();
    fs::create_dir_all(&old).unwrap();
    let mut q = local(&active);
    let prior = q.manifest;
    q.manifest.generation += 1;
    q.manifest.previous = prior.digest().unwrap();
    q.operator = q.manifest.digest().unwrap();
    q.release.digest = q.operator;
    q.seal(true).unwrap();
    fs::write(active.join(companion::OWNER), borsh::to_vec(&q.manifest).unwrap()).unwrap();
    q.publish_companion().unwrap();
    q.withdraw_companion();
    let pin = "a".repeat(64);
    let record = companion::recovery::Record {
        network: q.manifest.network.to_string(),
        manifest: root.join("manifest"),
        record: root.join("paid"),
        generation: root.join("generation"),
        sha256: pin.clone(),
        generation_sha256: "b".repeat(64),
        paid: q.manifest.block,
        operator_digest: q.operator,
        adopt: companion::recovery::Adoption { archive, record_sha256: pin },
    };
    fs::write(&record.manifest, borsh::to_vec(&q.manifest).unwrap()).unwrap();
    fs::write(&record.record, b"payments").unwrap();
    fs::write(&record.generation, b"export").unwrap();
    fs::write(old.join("stopped-v1"), q.manifest.genesis.as_byte_slice()).unwrap();
    fs::write(old.join(companion::OWNER), borsh::to_vec(&prior).unwrap()).unwrap();
    (q, [record])
}

#[cfg(all(test, unix))]
#[test]
fn publisher_refuses_a_copied_retained_issuer_or_an_extra_stop_before_creating_the_writer_lease() {
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let (q, records) = recovered_fixture(&root);
    let marker = File::open(q.evidence.join(HEALTHY)).unwrap();
    marker.try_lock().unwrap();
    let owner = q.evidence.join(companion::OWNER);
    let archive = &records[0].adopt.archive;
    let retained = archive.join(companion::recovery::RETAINED);
    let publish = || {
        let file = File::open(&owner).unwrap();
        file.try_lock().unwrap();
        Publication::recovered(file, &q.evidence, q.release, &records)
    };
    fs::copy(&owner, &retained).unwrap();
    assert!(publish().is_err());
    fs::remove_file(&retained).unwrap();
    fs::hard_link(&owner, &retained).unwrap();
    let pending = q.evidence.join("lost-custody-v1");
    fs::write(&pending, b"unresolved").unwrap();
    assert!(publish().is_err());
    assert_eq!(fs::read_dir(archive).unwrap().count(), 2);
    fs::remove_file(pending).unwrap();
    let published = publish().unwrap();
    let client = companion::recovery::Watch::for_writer(&q.evidence, q.release, &records).unwrap();
    let reader = File::open(client.path()).unwrap();
    assert!(reader.try_lock_shared().is_err());
    drop(published);
    reader.try_lock_shared().unwrap();
}

#[cfg(all(test, unix))]
#[test]
fn cold_recovery_retries_both_rename_barriers_before_publishing_the_same_owner() {
    use super::{Ordering, tests::local};
    for successor in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let (previous, records) = recovered_fixture(&root);
        let target = previous.manifest;
        let mut guard = local(&previous.evidence);
        guard.release = previous.release;
        guard.manifest = target;
        drop(previous);
        let archive = &records[0].adopt.archive;
        let live = guard.evidence.join(companion::OWNER);
        if successor {
            fs::rename(&live, archive.join(companion::recovery::RETAINED)).unwrap();
            guard.manifest.generation += 1;
            guard.manifest.previous = target.digest().unwrap();
            fs::write(&live, borsh::to_vec(&guard.manifest).unwrap()).unwrap();
        }
        guard.operator = guard.manifest.digest().unwrap();
        guard.release.digest = guard.operator;
        assert!(guard.healthy(true).unwrap());
        let watch = companion::recovery::Watch::for_writer(&guard.evidence, guard.release, &records).unwrap();
        let marker = File::open(guard.evidence.join(HEALTHY)).unwrap();
        let owner = File::open(&live).unwrap();
        let destination = if successor { &guard.evidence } else { &root };
        let expected = [destination.clone(), archive.clone()];
        for fail_at in [1, 2, 0] {
            guard.seal_publication().unwrap();
            let mut synced = Vec::new();
            let mut selected = false;
            let result = guard.publish_with(
                |installed| {
                    guard.issue_installed(installed, Some((&target, &records)), |path| {
                        assert!(marker.try_lock_shared().is_err() && owner.try_lock_shared().is_err());
                        assert!(!watch.path().exists());
                        synced.push(path.to_owned());
                        if synced.len() == fail_at {
                            return Err(io::ErrorKind::StorageFull.into());
                        }
                        sync_directory(path)
                    })
                },
                || {
                    selected = true;
                    super::mounted::same(&owner, &live)
                },
            );
            assert!(!guard.is_held());
            super::mounted::same(&owner, &live).unwrap();
            if fail_at != 0 {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::StorageFull);
                assert_eq!(synced.as_slice(), &expected[..fail_at]);
                assert!(!selected && !guard.published.load(Ordering::Acquire));
                assert!(!watch.path().exists() && guard.permit().is_err());
                owner.try_lock().unwrap();
                owner.unlock().unwrap();
            } else {
                result.unwrap();
                assert_eq!(synced.as_slice(), &expected[..]);
                assert!(selected && File::open(watch.path()).unwrap().try_lock_shared().is_err());
                drop(guard.permit().unwrap());
            }
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_detached_recovery_lease_waits_for_storage_without_reactivating_the_old_writer() {
    use super::{Ordering, tests::local};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let root = dir.path().canonicalize().unwrap();
    let (previous, records) = recovered_fixture(&root);
    let mut guard = local(&previous.evidence);
    guard.manifest = previous.manifest;
    guard.operator = previous.operator;
    guard.release = previous.release;
    drop(previous);
    assert!(guard.healthy(true).unwrap());
    let watch = companion::recovery::Watch::for_writer(&guard.evidence, guard.release, &records).unwrap();
    let marker = File::open(guard.evidence.join(HEALTHY)).unwrap();
    let owner = File::open(guard.evidence.join(companion::OWNER)).unwrap();
    let retired = File::create_new(watch.path()).unwrap();
    let refused = guard.publish_with(
        |_installed| {
            assert!(marker.try_lock_shared().is_err() && owner.try_lock_shared().is_err());
            retired.try_lock().map_err(io::Error::from)?;
            watch.confirm_lease(&retired)?;
            fs::remove_file(watch.path())?;
            retired.unlock()?;
            Err(io::ErrorKind::StorageFull.into())
        },
        || panic!("a failed lease cannot reach selected publication"),
    );
    assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::StorageFull);
    assert!(!guard.is_held() && !guard.published.load(Ordering::Acquire));
    assert!(guard.permit().is_err() && guard.companion.lock().unwrap().is_none());
    assert!(!watch.path().exists());
    owner.try_lock().unwrap();
    owner.unlock().unwrap();
    guard.seal_publication().unwrap();
    let mut selected = false;
    guard
        .publish_with(
            |installed| Publication::recovered(installed, &guard.evidence, guard.release, &records),
            || {
                assert!(marker.try_lock_shared().is_err());
                selected = true;
                Ok(())
            },
        )
        .unwrap();
    assert!(selected && watch.confirm_lease(&retired).is_err());
    retired.try_lock_shared().unwrap();
    assert!(File::open(watch.path()).unwrap().try_lock_shared().is_err());
    drop(guard.permit().unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn lease_refusal_cannot_hide_a_changed_original_or_turn_an_unknown_hold_into_a_retry() {
    use super::tests::local;
    for lost in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.prepare_initial_issuer().unwrap();
        let refusal = guard.publish_with(
            |_installed| {
                if lost {
                    fs::write(guard.evidence.join("new-stop"), b"retained")?;
                    return Err(io::ErrorKind::QuotaExceeded.into());
                }
                Err(io::ErrorKind::WouldBlock.into())
            },
            || panic!("a failed lease cannot publish"),
        );
        assert!(refusal.is_err() && guard.is_held());
        assert!(guard.permit().is_err() && guard.companion.lock().unwrap().is_none());
        if lost {
            assert_eq!(fs::read(guard.evidence.join("new-stop")).unwrap(), b"retained");
            assert!(guard.evidence.join("lost-custody-v1").is_file());
            assert!(!local(dir.path()).healthy(true).unwrap());
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn recovered_cold_publication_rotates_only_an_idle_empty_lease_and_preserves_live_rechecks() {
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let (q, records) = recovered_fixture(&root);
    let active = root.join("current");
    let marker = File::open(active.join(HEALTHY)).unwrap();
    let publish = || {
        let owner = File::open(active.join(companion::OWNER)).unwrap();
        owner.try_lock().unwrap();
        Publication::recovered(owner, &active, q.release, &records)
    };
    marker.try_lock().unwrap();
    let watch = companion::recovery::Watch::for_writer(&active, q.release, &records).unwrap();
    let first = publish().unwrap();
    let asleep = File::open(watch.path()).unwrap();
    assert!(asleep.try_lock_shared().is_err());
    drop(first);
    asleep.try_lock_shared().unwrap();
    assert!(publish().is_err());
    watch.confirm_lease(&asleep).unwrap();
    asleep.unlock().unwrap();

    let alias = root.join("alias");
    fs::hard_link(watch.path(), &alias).unwrap();
    assert!(publish().is_err());
    super::mounted::same(&asleep, &alias).unwrap();
    fs::remove_file(alias).unwrap();
    fs::write(watch.path(), b"unknown").unwrap();
    assert!(publish().is_err());
    assert_eq!(fs::read(watch.path()).unwrap(), b"unknown");
    fs::write(watch.path(), b"").unwrap();

    let replacement = publish().unwrap();
    assert!(watch.confirm_lease(&asleep).is_err());
    asleep.try_lock_shared().unwrap();
    let live = File::open(watch.path()).unwrap();
    assert!(live.try_lock_shared().is_err());
    *q.companion.lock().unwrap() = Some(replacement);
    marker.unlock().unwrap();
    q.publish_checked_companion(|| Ok(())).unwrap();
    watch.confirm_lease(&live).unwrap();
    assert!(live.try_lock_shared().is_err());
    drop(q.permit().unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn losing_the_paid_original_inside_the_native_recheck_revokes_the_recovered_lease_before_unlock() {
    use super::tests::local;
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let (q, records) = recovered_fixture(&root);
    let active = root.join("current");
    let owner = File::open(active.join(companion::OWNER)).unwrap();
    let marker = File::open(active.join(HEALTHY)).unwrap();
    marker.try_lock().unwrap();
    owner.try_lock().unwrap();
    *q.companion.lock().unwrap() = Some(Publication::recovered(owner, &active, q.release, &records).unwrap());
    marker.unlock().unwrap();
    let watch = companion::recovery::Watch::for_writer(&active, q.release, &records).unwrap();
    let observer = File::open(watch.path()).unwrap();
    let result = q.publish_checked_companion(|| {
        assert!(observer.try_lock_shared().is_err());
        assert!(marker.try_lock_shared().is_err());
        fs::rename(root.join("paid"), root.join("missing"))
    });
    assert!(result.is_err());
    observer.try_lock_shared().unwrap();
    fs::rename(root.join("missing"), root.join("paid")).unwrap();
    assert!(q.is_held() && q.permit().is_err());
    assert!(active.join("lost-custody-v1").is_file());
    assert!(!local(&active).healthy(true).unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn paid_original_loss_before_or_during_replay_or_final_permit_survives_restoration_and_restart() {
    use super::tests::local;
    for stage in ["before", "during", "seal", "permit", "busy", "busy-entry", "companion"] {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let root = d.path().canonicalize().unwrap();
        let (q, records) = recovered_fixture(&root);
        let active = root.join("current");
        let marker = File::open(active.join(HEALTHY)).unwrap();
        marker.try_lock().unwrap();
        let owner = File::open(active.join(companion::OWNER)).unwrap();
        owner.try_lock().unwrap();
        *q.companion.lock().unwrap() = Some(Publication::recovered(owner, &active, q.release, &records).unwrap());
        drop(marker);
        let watch = companion::recovery::Watch::for_writer(&active, q.release, &records).unwrap();
        let observer = File::open(watch.path()).unwrap();
        assert!(observer.try_lock_shared().is_err());
        let busy = stage.starts_with("busy").then(|| q.permit().unwrap());
        let companion = (stage == "companion").then(|| {
            let file = File::open(active.join(HEALTHY)).unwrap();
            file.try_lock_shared().unwrap();
            file
        });
        q.ready(false, u64::MAX, None).unwrap();
        let lose = || fs::rename(root.join("paid"), root.join("missing"));
        if stage != "during" {
            lose().unwrap();
        }
        let result = match stage {
            "before" => q.review_with_custody(|| panic!("missing payment original reached selected replay")),
            "during" => q.review_with_custody(|| {
                lose()?;
                Err(unavailable("selection changed"))
            }),
            "seal" => q.seal(false),
            "busy-entry" => q.permit().map(drop),
            _ => q.final_permit().map(drop),
        };
        assert!(result.is_err());
        observer.try_lock_shared().unwrap();
        fs::rename(root.join("missing"), root.join("paid")).unwrap();
        assert!(q.is_held() && active.join("stopped-v1").is_file());
        assert_eq!(q.interrupted_custody_loss().unwrap(), busy.is_some());
        assert_eq!(q.custody_loss.load(super::Ordering::Acquire), busy.is_some() || companion.is_some());
        assert!(q.permit().is_err());
        drop(busy);
        drop(companion);
        q.check_custody().unwrap();
        assert!(!q.custody_loss.load(super::Ordering::Acquire));
        assert_eq!(fs::read(active.join("lost-custody-v1")).unwrap(), borsh::to_vec(&q.manifest).unwrap());
        assert!(q.permit().is_err());
        drop(q);
        assert!(!local(&active).healthy(true).unwrap());
    }
}

#[cfg(all(test, unix))]
#[test]
fn loss_of_a_recovered_payment_source_withdraws_the_lease_and_persists_the_stop() {
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let (q, records) = recovered_fixture(&root);
    let active = root.join("current");
    // Exercise the local publication boundary with synthetic metadata.
    // No approval table is populated and no signer operation is performed.
    let attached = companion::recovery::Watch::for_writer(&active, q.release, &records).unwrap();
    let path = attached.path().to_owned();
    let owner = File::open(active.join(companion::OWNER)).unwrap();
    let marker = File::open(active.join(HEALTHY)).unwrap();
    marker.try_lock().unwrap();
    owner.try_lock().unwrap();
    *q.companion.lock().unwrap() = Some(Publication::recovered(owner, &active, q.release, &records).unwrap());
    drop(marker);
    let old_protocol = File::open(active.join(companion::OWNER)).unwrap();
    old_protocol.try_lock_shared().unwrap();
    drop(old_protocol);
    let observer = File::open(path).unwrap();
    assert!(observer.try_lock_shared().is_err());
    drop(q.permit().unwrap());
    fs::rename(root.join("paid"), root.join("missing")).unwrap();
    assert!(q.permit().is_err());
    observer.try_lock_shared().unwrap();
    assert!(q.is_held());
    assert!(active.join("lost-custody-v1").exists());
    assert!(!active.join(HEALTHY).exists());
    fs::rename(root.join("missing"), root.join("paid")).unwrap();
    assert!(q.publish_companion().is_err());
    assert!(!super::tests::local(&active).healthy(true).unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn losing_the_marker_between_seal_and_publication_survives_restoration_and_restart() {
    use super::tests::local;
    for live in [false, true] {
        for replace in [false, true] {
            let dir = kaspa_database::utils::get_kaspa_tempdir();
            let root = dir.path().join("active");
            fs::create_dir(&root).unwrap();
            let guard = local(&root);
            guard.seal(true).unwrap();
            if live {
                guard.publish_companion().unwrap();
            }
            guard.seal(false).unwrap();
            let marker = root.join(HEALTHY);
            let original = dir.path().join("original");
            fs::rename(&marker, &original).unwrap();
            if replace {
                fs::copy(&original, &marker).unwrap();
            }
            assert!(guard.publish_checked_companion(|| panic!("lost marker reached selection")).is_err());
            assert!(guard.is_held() && guard.companion.lock().unwrap().is_none());
            assert_eq!(fs::read(root.join("lost-custody-v1")).unwrap(), borsh::to_vec(&guard.manifest).unwrap());
            if live {
                File::open(root.join(companion::OWNER)).unwrap().try_lock().unwrap();
            } else {
                assert!(!root.join(companion::OWNER).exists());
            }
            fs::rename(original, marker).unwrap();
            assert!(guard.permit().is_err());
            drop(guard);
            assert!(!local(&root).healthy(true).unwrap());
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_busy_reader_cannot_mask_lost_recovery_payments_before_publication() {
    use super::{Ordering, tests::local};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let root = dir.path().canonicalize().unwrap();
    let (guard, records) = recovered_fixture(&root);
    let active = root.join("current");
    let marker = File::open(active.join(HEALTHY)).unwrap();
    marker.try_lock().unwrap();
    let owner = File::open(active.join(companion::OWNER)).unwrap();
    owner.try_lock().unwrap();
    let publication = Publication::recovered(owner, &active, guard.release, &records).unwrap();
    *guard.companion.lock().unwrap() = Some(publication);
    marker.unlock().unwrap();
    let watch = companion::recovery::Watch::for_writer(&active, guard.release, &records).unwrap();
    let lease = File::open(watch.path()).unwrap();
    marker.try_lock_shared().unwrap();
    assert!(guard.publish_checked_companion(|| panic!("reader still holds marker")).is_err());
    assert!(!guard.is_held() && !active.join("lost-custody-v1").exists());
    assert!(lease.try_lock_shared().is_err());

    fs::rename(root.join("paid"), root.join("missing")).unwrap();
    assert!(guard.publish_checked_companion(|| panic!("payment original missing")).is_err());
    assert!(guard.is_held() && guard.custody_loss.load(Ordering::Acquire));
    lease.try_lock_shared().unwrap();
    assert!(active.join("stopped-v1").is_file());
    assert_eq!(fs::read(active.join("lost-custody-v1")).unwrap(), borsh::to_vec(&guard.manifest).unwrap());
    fs::rename(root.join("missing"), root.join("paid")).unwrap();
    drop(marker);
    guard.check_custody().unwrap();
    assert!(!guard.custody_loss.load(Ordering::Acquire));
    assert!(guard.permit().is_err());
    drop(guard);
    assert!(!local(&active).healthy(true).unwrap());
}

#[cfg(all(test, unix))]
#[test]
fn a_lost_or_copied_cold_issuer_cannot_be_recreated_on_either_side_of_the_final_seal() {
    use super::tests::local;
    for before_seal in [true, false] {
        for copy in [false, true] {
            let dir = kaspa_database::utils::get_kaspa_tempdir();
            let active = dir.path().join("active");
            fs::create_dir(&active).unwrap();
            let original = local(&active);
            original.seal(true).unwrap();
            original.publish_companion().unwrap();
            drop(original);

            let reopened = local(&active);
            assert!(reopened.healthy(true).unwrap());
            if !before_seal {
                reopened.seal_publication().unwrap();
            }
            let owner = active.join(companion::OWNER);
            let displaced = dir.path().join("displaced");
            fs::rename(&owner, &displaced).unwrap();
            if copy {
                fs::copy(&displaced, &owner).unwrap();
            }
            let result = if before_seal {
                reopened.seal_publication()
            } else {
                reopened.publish_checked_companion(|| panic!("lost issuer reached selected replay"))
            };
            assert!(result.is_err() && reopened.is_held());
            assert_eq!(owner.exists(), copy);
            assert!(!active.join("issuer-v1.staging").exists());
            assert!(active.join("stopped-v1").is_file());
            assert_eq!(fs::read(active.join("lost-custody-v1")).unwrap(), borsh::to_vec(&reopened.manifest).unwrap());
            fs::rename(displaced, owner).unwrap();
            assert!(reopened.permit().is_err());
            drop(reopened);
            assert!(!local(&active).healthy(true).unwrap());
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn only_the_checked_successor_installation_may_replace_a_cold_predecessor() {
    use super::tests::local;
    for rewrite in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let previous = local(dir.path());
        previous.seal(true).unwrap();
        previous.publish_companion().unwrap();
        let protected = previous.manifest;
        let mut next = local(dir.path());
        next.manifest.generation += 1;
        next.manifest.previous = previous.operator;
        next.operator = next.manifest.digest().unwrap();
        next.release.digest = next.operator;
        drop(previous);

        let owner = next.evidence.join(companion::OWNER);
        let old = File::open(&owner).unwrap();
        assert!(next.healthy(true).unwrap());
        next.check_import_issuer(protected, Decision::Update).unwrap();
        next.check_import_issuer(next.manifest, Decision::Resume).unwrap();
        next.seal_publication().unwrap();
        if rewrite {
            // Even the exact next manifest is not a checked installation.
            fs::write(&owner, borsh::to_vec(&next.manifest).unwrap()).unwrap();
            super::mounted::same(&old, &owner).unwrap();
            assert!(next.publish_checked_companion(|| panic!("rewritten predecessor reached selection")).is_err());
            assert!(next.is_held() && next.evidence.join("lost-custody-v1").is_file());
            assert!(next.permit().is_err());
        } else {
            let unsynced = next.publish_with(
                |installed| {
                    next.issue_installed(installed, None, |path| {
                        assert_eq!(path, next.evidence.as_path());
                        Err(io::ErrorKind::StorageFull.into())
                    })
                },
                || panic!("unsynced local owner reached selection"),
            );
            assert_eq!(unsynced.unwrap_err().kind(), io::ErrorKind::StorageFull);
            assert!(!next.is_held() && next.permit().is_err());
            let installed = File::open(&owner).unwrap();
            assert!(super::mounted::same(&old, &owner).is_err());
            next.seal_publication().unwrap();
            let refused = next.publish_with(|_installed| Err(io::ErrorKind::OutOfMemory.into()), || panic!("lease unavailable"));
            assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
            assert!(!next.is_held() && next.permit().is_err());
            next.seal_publication().unwrap();
            next.publish_writer(|| super::mounted::same(&installed, &owner)).unwrap();
            assert_eq!(next.check_known_issuer().unwrap(), Some(next.manifest));
            assert!(next.check_import_issuer(protected, Decision::Update).is_err());
            next.check_import_issuer(next.manifest, Decision::Resume).unwrap();
            next.seal_publication().unwrap();
            drop(next.permit().unwrap());
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn first_issuer_preparation_survives_interruption_without_granting_a_writer() {
    use super::{Ordering, tests::local};
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let guard = local(dir.path());
    guard.seal(true).unwrap();
    guard.prepare_initial_issuer().unwrap();
    let path = guard.evidence.join(companion::OWNER);
    let original = File::open(&path).unwrap();
    let idle = |q: &Guard| {
        assert!(!q.published.load(Ordering::Acquire));
        assert!(q.companion.lock().unwrap().is_none());
        assert!(q.permit().is_err());
        let marker = File::open(q.evidence.join(HEALTHY)).unwrap();
        marker.try_lock_shared().unwrap();
        let owner = File::open(&path).unwrap();
        owner.try_lock_shared().unwrap();
        super::mounted::same(&original, &path).unwrap();
    };
    idle(&guard);
    drop(guard);

    // Retrying the first batch must reuse the same physical file.
    let retry = local(dir.path());
    retry.seal(true).unwrap();
    retry.prepare_initial_issuer().unwrap();
    idle(&retry);
    drop(retry);

    // A durable batch followed by an interruption reopens that file
    // only after the complete selected-history confirmation.
    let committed = local(dir.path());
    assert!(committed.healthy(false).unwrap());
    committed.check_committed_issuer().unwrap();
    idle(&committed);
    committed.seal_publication().unwrap();
    committed.publish_checked_companion(|| Ok(())).unwrap();
    super::mounted::same(&original, &path).unwrap();
    assert!(original.try_lock_shared().is_err());
    drop(committed.permit().unwrap());
    assert!(committed.prepare_initial_issuer().is_err());
}

#[cfg(all(test, unix))]
#[test]
fn an_issuer_lost_before_the_first_restart_scan_cannot_be_minted_again() {
    use super::tests::local;
    for published in [false, true] {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let active = dir.path().join("active");
        fs::create_dir(&active).unwrap();
        let guard = local(&active);
        guard.seal(true).unwrap();
        guard.prepare_initial_issuer().unwrap();
        if published {
            guard.publish_checked_companion(|| Ok(())).unwrap();
        }
        drop(guard);
        let path = active.join(companion::OWNER);
        let missing = dir.path().join("missing");
        fs::rename(&path, &missing).unwrap();

        let reopened = local(&active);
        assert!(reopened.healthy(true).unwrap());
        assert!(reopened.healthy(false).unwrap());
        reopened.check_committed_issuer().unwrap();
        assert!(reopened.is_held() && !path.exists());
        assert!(active.join("stopped-v1").is_file());
        assert_eq!(fs::read(active.join("lost-custody-v1")).unwrap(), borsh::to_vec(&reopened.manifest).unwrap());
        assert!(reopened.prepare_initial_issuer().is_err());
        assert!(reopened.publish_checked_companion(|| panic!("missing owner reached publication")).is_err());
        assert!(!path.exists());
        fs::rename(&missing, &path).unwrap();
        assert!(reopened.permit().is_err());
        assert!(!local(&active).healthy(true).unwrap());
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_committed_selection_veto_releases_the_recovered_companion_lease_and_never_reuses_it() {
    let d = kaspa_database::utils::get_kaspa_tempdir();
    let root = d.path().canonicalize().unwrap();
    let (q, records) = recovered_fixture(&root);
    let current = root.join("current");
    let owner = File::open(current.join(companion::OWNER)).unwrap();
    owner.try_lock().unwrap();
    let publisher = Publication::recovered(owner, &current, q.release, &records).unwrap();
    *q.companion.lock().unwrap() = Some(publisher);
    let watch = companion::recovery::Watch::for_writer(&current, q.release, &records).unwrap();
    let reader = File::open(watch.path()).unwrap();
    // Abandoned preparation is not publication. Both original writer
    // classes remain live until the selected view is actually committed.
    drop(q.veto(None, || Err(io::ErrorKind::WouldBlock.into())));
    assert!(reader.try_lock_shared().is_err());
    let in_flight = q.permit().unwrap();
    let veto = q.veto(None, || Err(io::ErrorKind::WouldBlock.into())).unwrap();
    assert_eq!(veto.withdraw().kind(), io::ErrorKind::WouldBlock);
    reader.try_lock_shared().unwrap();
    drop(in_flight);
    assert!(q.permit().is_err());
    assert!(q.veto(None, || panic!("a new selection cannot reissue the lease")).is_none());
    assert!(q.publish_checked_companion(|| Ok(())).is_err());
    // A read failure alone is neither lost custody nor a consensus fault.
    assert_eq!(q.observe_idle().unwrap().0, super::idle::Observation::Held);
    assert!(q.permit().is_err());
    assert!(current.join(HEALTHY).exists());
    assert!(!current.join("lost-custody-v1").exists());
    // A later proven fault still has to persist its stop before restart.
    let fault = super::persistence::fault_fixture(q.manifest, 62);
    drop(q.veto(Some(fault), || panic!()).unwrap().withdraw());
    assert!(current.join(format!("{}{}", super::persistence::FAULT, fault.accepting_block())).is_file());
    assert!(q.same_marker(&current.join("stopped-v1")).unwrap());
}
