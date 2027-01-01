//! Local custody and distribution monitoring, with no sync or adoption rights.
use super::{DAY_MS, Duration, Guard, Hash64, Ordering, Params, fs, guard, io, unavailable};

/// The same rejected bytes may remain at the distribution path across
/// restart. Only a complete local conflict pair or the independently
/// pinned old owner can supply a stopped reader. An operator's review
/// request never promotes a distributed successor or an unapproved pin.
pub(super) fn for_start(input: &super::Input, release: super::Release) -> io::Result<(super::ManifestV1, bool)> {
    use super::{File, ManifestV1, Read, invalid};
    let current = match super::read(&input.manifest) {
        Ok(row) if row.check_pins(release, input.operator_digest).is_ok() => return Ok((row, false)),
        Ok(row) => Some(row),
        Err(e) if e.kind() == io::ErrorKind::NotFound && input.manifest.is_absolute() => None,
        Err(e) => return Err(e),
    };
    let mismatch = || invalid("bootstrap distribution differs from independent pins without matching stopped originals");
    if current.is_some_and(|row| row.network != release.network || row.genesis != release.genesis)
        || input.operator_digest != release.digest
    {
        return Err(mismatch());
    }
    let retained = |name: &str, limit: u64| -> io::Result<Vec<u8>> {
        let path = input.evidence.join(name);
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(mismatch());
        }
        let mut bytes = Vec::new();
        let file = File::open(&path)?;
        super::mounted::same(&file, &path)?;
        (&file).take(limit + 1).read_to_end(&mut bytes)?;
        super::mounted::same(&file, &path)?;
        if bytes.len() as u64 > limit {
            return Err(mismatch());
        }
        Ok(bytes)
    };
    if retained("stopped-v1", 64)? != release.genesis.as_byte_slice() {
        return Err(mismatch());
    }
    let Some(current) = current else {
        // No independent source for promotion. The old release and operator
        // pin may still identify one previously published, stopped owner.
        // The factory must match its exact VERIFIED database and full chain.
        if !matches!(fs::symlink_metadata(input.evidence.join(super::HEALTHY)),Err(e) if e.kind()==io::ErrorKind::NotFound) {
            return Err(mismatch());
        }
        let prior = ManifestV1::decode(&retained(super::companion::OWNER, 2048)?)?;
        prior.check_pins(release, input.operator_digest)?;
        return Ok((prior, true));
    };
    if let Some(review) = &input.recovery_review
        && input.evidence.join(super::companion::OWNER).try_exists()?
    {
        // Distribution may have advanced while this node was stopped. Read
        // the old pin solely from original custody. Never rebase evidence on
        // the candidate and never grant signing rights on this path.
        let prior = ManifestV1::decode(&retained(super::companion::OWNER, 2048)?)?;
        prior.check_pins(release, input.operator_digest)?;
        if review.matches_distribution(prior, current)? {
            return Ok((prior, true));
        }
    }
    if !matches!(fs::symlink_metadata(input.evidence.join(super::HEALTHY)), Err(e) if e.kind()==io::ErrorKind::NotFound) {
        return Err(mismatch());
    }
    // An advancing distribution cannot replace the approved old owner or
    // strand its outstanding save. This path can only reopen a held reader.
    // An earlier adopted recovery still requires its archive to reopen.
    // The factory checks that receipt and the old VERIFIED owner separately.
    if input.recovery_review.as_ref().is_none_or(|r| r.archive().is_some()) && current.previous == release.digest {
        let prior = ManifestV1::decode(&retained(super::companion::OWNER, 2048)?)?;
        prior.check_pins(release, input.operator_digest)?;
        if current.generation != prior.generation {
            if current.transition(Some(&prior))? == super::Decision::Update
                && (super::persistence::retained_incident(&input.evidence, prior)?
                    || super::persistence::conflict::retained_pair(&input.evidence, prior)?)
            {
                return Ok((prior, true));
            }
            return Err(mismatch());
        }
    }
    let reason = format!("conflicting-manifest-{}", current.digest()?);
    let pair = match retained(&reason, 4096) {
        Ok(pair) => pair,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Neither the competing source nor the staging file supplies
            // an owner. The factory must also check the original database.
            let prior = ManifestV1::decode(&retained(super::companion::OWNER, 2048)?)?;
            prior.check_pins(release, input.operator_digest)?;
            super::persistence::staged_conflict(&input.evidence, prior, current)?;
            return Ok((prior, true));
        }
        Err(e) => return Err(e),
    };
    let (prior, rejected): (ManifestV1, ManifestV1) = borsh::from_slice(&pair)?;
    prior.check_pins(release, input.operator_digest)?;
    if rejected != current || prior.generation != rejected.generation || pair != borsh::to_vec(&(prior, rejected))? {
        return Err(mismatch());
    }
    Ok((prior, true))
}

/// A failed daily distribution check holds imports, not an otherwise healthy
/// continuous ledger. A verified conflict or lost custody stops issuance too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    Pending,
    Current,
    Missing,
    Candidate(Hash64),
    Held,
}

/// Can only reference the installed, independently checked custody domain.
#[derive(Clone, Copy)]
pub struct Watch(pub(super) &'static Guard);

pub fn watch(params: &Params) -> io::Result<Option<Watch>> {
    Ok(guard(params)?.map(Watch))
}

impl Watch {
    pub fn observe(self) -> io::Result<(Observation, Duration)> {
        self.0.observe_idle()
    }
}

impl Guard {
    pub(super) fn check_directory(&self) -> io::Result<()> {
        let metadata = fs::symlink_metadata(&self.evidence)?;
        if !metadata.is_dir() || self.evidence.canonicalize()? != self.evidence {
            return Err(unavailable("bootstrap custody directory replaced"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let owner = self.evidence_owner.metadata()?;
            if (owner.dev(), owner.ino()) != (metadata.dev(), metadata.ino()) {
                return Err(unavailable("bootstrap custody directory identity changed"));
            }
        }
        Ok(())
    }

    pub(super) fn note_custody_loss(&self) {
        if !self.held.swap(true, Ordering::AcqRel) {
            self.withdraw_companion();
            self.custody_loss.store(true, Ordering::Release);
        }
    }

    pub(super) fn persist_custody_loss(&self) -> io::Result<()> {
        if self.custody_loss.load(Ordering::Acquire) || self.interrupted_custody_loss()? {
            // A transient I/O failure leaves the latch set. Retry only in
            // the same custody directory, never regenerate a healthy marker.
            let _inventory = self.incident_inventory(super::Inventory::Maintenance)?;
            self.stop("lost-custody-v1", &borsh::to_vec(&self.manifest)?)?;
            self.custody_loss.store(false, Ordering::Release);
        }
        Ok(())
    }

    // After the first notice, new evidence belongs in this directory.
    // Check the withdrawn marker and owner rather than expecting a live
    // lease or treating a second notice as loss of custody.
    fn stopped_custody(&self) -> io::Result<()> {
        let _transition = match self.stopping.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
            Err(_) => return Err(unavailable("stopped marker inspection unavailable")),
        };
        self.check_directory()?;
        self.confirm_archives()?;
        let marker = self.evidence.join("stopped-v1");
        let owner = self.evidence.join(super::companion::OWNER);
        if !matches!(fs::symlink_metadata(self.evidence.join(super::HEALTHY)), Err(e) if e.kind()==io::ErrorKind::NotFound)
            || !fs::symlink_metadata(&marker)?.is_file()
            || !self.same_marker(&marker)?
            || !fs::symlink_metadata(&owner)?.is_file()
        {
            return Err(unavailable("missing or replaced stopped marker or issuer"));
        }
        let original = fs::File::open(&owner)?;
        self.remember_issuer(&original)?;
        use super::Read;
        let mut raw = Vec::new();
        (&original).take(2049).read_to_end(&mut raw)?;
        if super::ManifestV1::decode(&raw)? != self.manifest {
            return Err(unavailable("stopped issuer differs from the protected origin"));
        }
        super::mounted::same(&original, &owner)?;
        self.check_directory()
    }

    // A process can die after syncing the stopped marker but before the
    // first incident intent. Do not let a later notice hide that empty
    // interval. This is only called after the factory proved the old owner.
    pub(super) fn prepare_stopped_reader(&self) {
        self.observe_stopped_custody();
        // Do not mutate the directory while enumerating the original
        // inventory. Only queue local intent identifiers, never file bytes.
        let mut interrupted_faults = Vec::new();
        let mut unfinished = false;
        let mut has_original_or_intent = || -> io::Result<bool> {
            self.check_directory()?;
            let mut found = false;
            let mut lost = false;
            for entry in fs::read_dir(&self.evidence)? {
                let entry = entry?;
                let name = entry.file_name();
                if name != super::companion::OWNER && name != "stopped-v1" {
                    let Some(label) = name.to_str() else { continue };
                    // A failed lookup cannot vouch for a copy or supply
                    // the first stop. Still queue other complete saves.
                    lost |= self.unbacked_copy(label).unwrap_or(true);
                    if !found {
                        found = super::persistence::retained_entry(&self.evidence, &entry, label, self.manifest).unwrap_or(false);
                    }
                    if self.corrected.is_none()
                        && let Some(id) =
                            label.strip_prefix(super::persistence::INTENT).and_then(|s| s.strip_prefix(super::persistence::FAULT))
                        && let Ok(block) = id.parse::<Hash64>()
                        && block != Hash64::default()
                        && block.to_string() == id
                    {
                        if interrupted_faults.try_reserve(1).is_ok() {
                            interrupted_faults.push(block);
                        } else {
                            unfinished = true;
                        }
                    }
                }
            }
            self.check_directory()?;
            Ok(found && !lost)
        };
        let inventory = has_original_or_intent();
        if !matches!(inventory, Ok(true)) {
            self.custody_loss.store(true, Ordering::Release);
        }
        if inventory.is_ok() {
            // Do not skip other complete incidents after a short write.
            for block in interrupted_faults {
                unfinished |= self.finish_retained_fault(block).is_err();
            }
        }
        if unfinished {
            // Only the subsequent native read can supply missing bytes.
            self.reviewing(super::review::Progress::IncompleteOriginal);
        }
        // The factory can still own the management lock. Do not wait for
        // old signers or rename a live marker here. Only save an additional
        // incident under an already stopped marker. Any failure keeps the
        // latch for the ordinary monitor and blocks a recovery handoff.
        if self.custody_loss.load(Ordering::Acquire) {
            let save = || -> io::Result<()> {
                let _inventory = self.incident_inventory(super::Inventory::Maintenance)?;
                let _writer = self.writers.try_write().map_err(|_| unavailable("stopped writer still active"))?;
                self.check_directory()?;
                let marker = self.evidence.join("stopped-v1");
                if !self.is_held()
                    || self.published.load(Ordering::Acquire)
                    || !fs::symlink_metadata(&marker)?.is_file()
                    || !self.same_marker(&marker)?
                    || !matches!(fs::symlink_metadata(self.evidence.join(super::HEALTHY)), Err(e) if e.kind()==io::ErrorKind::NotFound)
                {
                    return Err(unavailable("stopped marker is not yet exclusive"));
                }
                self.persist_stop("lost-custody-v1", &[&borsh::to_vec(&self.manifest)?])?;
                self.custody_loss.store(false, Ordering::Release);
                Ok(())
            };
            if let Err(error) = save() {
                kaspa_core::warn!("[gc2-bootstrap] stopped custody evidence pending: {error}");
            }
        }
    }

    fn observe_stopped_custody(&self) {
        if self.stopped_custody().is_err()
            && (self.check_directory().is_err() || super::read(&self.evidence.join("lost-custody-v1")).ok() != Some(self.manifest))
        {
            self.custody_loss.store(true, Ordering::Release);
        }
    }

    pub(super) fn check_custody(&self) -> io::Result<()> {
        if self.published.load(Ordering::Acquire) {
            // A selection veto drops the lease but leaves the original
            // marker in place. Monitor that marker and the archived inputs
            // until a real stop or loss requires stopped-reader custody.
            if self.custody_stopped() {
                self.observe_stopped_custody();
            } else {
                // healthy() latches even on an I/O error. Persist below so a
                // failed inspection does not skip the independent channel.
                let _ = self.healthy(false);
            }
        }
        self.persist_custody_loss()
    }

    pub(super) fn observe_idle(&self) -> io::Result<(Observation, Duration)> {
        // A cold candidate has not yet proved it owns the database. In
        // particular, do not finish a staged conflict from the monitor.
        if !self.published.load(Ordering::Acquire) && self.is_held() {
            return Ok((Observation::Held, Duration::from_millis(DAY_MS)));
        }
        // Do not let a missing marker suppress collection of an independent
        // conflict, or a missing distribution prevent marker inspection.
        let custody = self.check_custody();
        let distribution = self.refresh_distribution(false, u64::MAX, None);
        let retained = self.resume_distributions();
        custody?;
        distribution?;
        retained?;
        let clock = self.clock.lock().map_err(|_| unavailable("bootstrap clock unavailable"))?;
        let state = if self.is_held() {
            Observation::Held
        } else if !self.published.load(Ordering::Acquire) {
            Observation::Pending
        } else if clock.distribution_ok {
            Observation::Current
        } else if let Some(candidate) = clock.candidate {
            Observation::Candidate(candidate)
        } else {
            Observation::Missing
        };
        let left = clock.last_check.map_or(Duration::ZERO, |last| Duration::from_millis(DAY_MS).saturating_sub(last.elapsed()));
        Ok((state, left))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::{companion, tests::local};
    use super::*;
    use kaspa_database::utils::get_kaspa_tempdir;

    #[test]
    fn a_second_notice_after_stop_is_not_custody_loss_but_replacing_the_owner_or_marker_is() {
        for name in [companion::OWNER, "stopped-v1"] {
            for restart in [false, true] {
                let dir = get_kaspa_tempdir();
                let mut guard = local(dir.path());
                guard.seal(true).unwrap();
                guard.publish_companion().unwrap();
                guard.published.store(true, Ordering::Release);
                guard.stop_conflict(guard.manifest, super::super::ManifestV1 { expires_ms: 19, ..guard.manifest }).unwrap();
                if restart {
                    drop(guard);
                    guard = local(dir.path());
                    guard.held.store(true, Ordering::Release);
                    guard.prepare_stopped_reader();
                    guard.published.store(true, Ordering::Release);
                }
                let loss = guard.evidence.join("lost-custody-v1");
                guard.check_custody().unwrap();
                guard.stop("second", b"two").unwrap();
                guard.check_custody().unwrap();
                assert!(!loss.exists());
                let source = guard.evidence.join(name);
                let original = fs::read(&source).unwrap();
                fs::remove_file(&source).unwrap();
                fs::write(&source, original).unwrap();
                assert_eq!(guard.observe_idle().unwrap().0, Observation::Held);
                assert_eq!(fs::read(&loss).unwrap(), borsh::to_vec(&guard.manifest).unwrap());
                assert_eq!(fs::read(guard.evidence.join("second")).unwrap(), b"two");
                assert!(guard.permit().is_err());
            }
        }
    }

    #[test]
    fn a_later_incident_cannot_hide_a_restart_with_only_a_stopped_marker() {
        let dir = get_kaspa_tempdir();
        let g = local(dir.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.mark_stopped().unwrap();
        drop(g);
        let reader = local(dir.path());
        reader.held.store(true, Ordering::Release);
        let prior_permit = fs::File::open(reader.evidence.join("stopped-v1")).unwrap();
        prior_permit.try_lock_shared().unwrap();
        reader.prepare_stopped_reader();
        drop(prior_permit);
        reader.published.store(true, Ordering::Release);
        reader.stop("next", b"later").unwrap();
        assert_eq!(fs::read(reader.evidence.join("lost-custody-v1")).unwrap(), borsh::to_vec(&reader.manifest).unwrap());
        assert_eq!(fs::read(reader.evidence.join("next")).unwrap(), b"later");
        assert!(reader.permit().is_err());
    }

    #[test]
    fn a_foreign_file_torn_intent_or_wrong_original_cannot_fill_a_marker_only_restart() {
        use super::super::{ManifestV1, persistence};
        let block = Hash64::from_u64_word(75);
        for name in [
            "unrelated".to_owned(),
            format!("{}notice-{block}", persistence::INTENT),
            format!("{}{block}", persistence::FAULT),
            format!("notice-{block}"),
        ] {
            let dir = get_kaspa_tempdir();
            let guard = local(dir.path());
            guard.seal(true).unwrap();
            guard.publish_companion().unwrap();
            guard.mark_stopped().unwrap();
            let path = guard.evidence.join(name);
            fs::write(&path, b"incomplete").unwrap();
            drop(guard);

            let reader = local(dir.path());
            reader.held.store(true, Ordering::Release);
            reader.prepare_stopped_reader();
            assert_eq!(fs::read(&path).unwrap(), b"incomplete");
            fs::remove_file(path).unwrap();
            reader.published.store(true, Ordering::Release);
            let pin = reader.manifest;
            reader.stop_conflict(pin, ManifestV1 { expires_ms: pin.expires_ms + 1, ..pin }).unwrap();
            assert_eq!(fs::read(reader.evidence.join("lost-custody-v1")).unwrap(), borsh::to_vec(&pin).unwrap());
            assert!(reader.is_held() && reader.permit().is_err());
        }
    }

    #[test]
    fn failed_second_stop_before_its_intent_is_remembered_after_the_original_mount_returns() {
        let dir = get_kaspa_tempdir();
        let path = dir.path().join("active");
        let offline = dir.path().join("offline");
        fs::create_dir(&path).unwrap();
        let guard = local(&path);
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        guard.published.store(true, Ordering::Release);
        guard.stop("first", b"one").unwrap();
        fs::rename(&path, &offline).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(guard.stop("second", b"two").is_err());
        assert!(guard.custody_loss.load(Ordering::Acquire));
        assert!(fs::read_dir(&path).unwrap().next().is_none());
        fs::remove_dir(&path).unwrap();
        fs::rename(&offline, &path).unwrap();
        guard.check_custody().unwrap();
        assert_eq!(fs::read(path.join("lost-custody-v1")).unwrap(), borsh::to_vec(&guard.manifest).unwrap());
        assert_eq!(fs::read(path.join("first")).unwrap(), b"one");
        assert!(!path.join("second").exists());
        assert!(guard.permit().is_err());
    }
}
