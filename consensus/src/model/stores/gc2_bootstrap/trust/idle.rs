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
    let pair = retained(&format!("conflicting-manifest-{}", current.digest()?), 4096)?;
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
            self.stop("lost-custody-v1", &borsh::to_vec(&self.manifest)?)?;
            self.custody_loss.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub(super) fn check_custody(&self) -> io::Result<()> {
        if self.published.load(Ordering::Acquire) && !self.is_held() {
            // healthy() latches even on an I/O error. Persist below so a
            // failed inspection does not skip the other independent check.
            let _ = self.healthy(false);
        }
        self.persist_custody_loss()
    }

    pub(super) fn observe_idle(&self) -> io::Result<(Observation, Duration)> {
        // Do not let a missing marker suppress collection of an independent
        // conflict, or a missing distribution prevent marker inspection.
        let custody = self.check_custody();
        self.refresh_distribution(false, u64::MAX, None)?;
        custody?;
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
