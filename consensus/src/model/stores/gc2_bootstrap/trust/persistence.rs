//! A second incident may arrive after the stopped marker was synced.
//! Keep its own intent until its exact original is durable. Any unfinished
//! file remains unknown to the recovery inventory and blocks handoff.
use super::{File, Guard, Path, PathBuf, Read, Write, fs, invalid, io, mounted, unavailable};
use sha2::{Digest, Sha256};
use std::io::Seek;

const INTENT: &str = "pending-v1-";
pub(super) const DATA: &str = "staging-v1-";

pub(super) fn incomplete(name: &str) -> bool {
    name.starts_with(INTENT) || name.starts_with(DATA)
}

struct Pending {
    intent: PathBuf,
    data: PathBuf,
    original: PathBuf,
    digest: [u8; 32],
}

fn regular(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(invalid("unexpected incident file type")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn private(file: &File, path: &Path) -> io::Result<()> {
    mounted::same(file, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let stat = file.metadata()?;
        if stat.is_file() && stat.nlink() == 1 {
            return Ok(());
        }
    }
    Err(invalid("incident staging file aliases a retained original"))
}

// Bounded comparison across the existing header and envelope slices. Only
// a matching durable intent permits appending to an incomplete staging file.
// A final original is always immutable, including an interrupted legacy one.
fn compare(mut file: &File, pieces: &[&[u8]], resume: bool) -> io::Result<()> {
    let expected = pieces
        .iter()
        .try_fold(0u64, |n, piece| n.checked_add(piece.len() as u64))
        .ok_or_else(|| invalid("safety record length overflow"))?;
    let mut remaining = file.metadata()?.len();
    if remaining > expected || (!resume && remaining != expected) {
        return Err(invalid("safety original length differs"));
    }
    let mut scratch = [0; 8192];
    for piece in pieces {
        let n = remaining.min(piece.len() as u64) as usize;
        for part in piece[..n].chunks(scratch.len()) {
            file.read_exact(&mut scratch[..part.len()])?;
            if &scratch[..part.len()] != part {
                return Err(invalid("conflicting safety record; retain both originals"));
            }
        }
        remaining -= n as u64;
        if n < piece.len() {
            file.write_all(&piece[n..])?;
        }
    }
    if remaining != 0 || file.read(&mut scratch[..1])? != 0 || file.metadata()?.len() != expected {
        return Err(invalid("safety record changed during comparison"));
    }
    Ok(())
}

impl Pending {
    fn new(dir: &Path, reason: &str, pieces: &[&[u8]]) -> io::Result<Self> {
        // Caller supplies only fixed local labels or normalized notice IDs.
        if reason.is_empty() || incomplete(reason) || !reason.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return Err(invalid("invalid safety incident name"));
        }
        let mut hash = Sha256::new();
        hash.update(reason.as_bytes());
        hash.update([0]);
        for piece in pieces {
            hash.update(piece);
        }
        Ok(Self {
            intent: dir.join(format!("{INTENT}{reason}")),
            data: dir.join(format!("{DATA}{reason}")),
            original: dir.join(reason),
            digest: hash.finalize().into(),
        })
    }

    fn begin(&self, guard: &Guard, resume_only: bool) -> io::Result<File> {
        let (mut intent, fresh) = if resume_only {
            if !regular(&self.intent)? {
                return Err(unavailable("lost interrupted incident intent"));
            }
            (File::open(&self.intent)?, false)
        } else {
            match File::options().read(true).write(true).create_new(true).open(&self.intent) {
                Ok(file) => (file, true),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && regular(&self.intent)? => (File::open(&self.intent)?, false),
                Err(e) => return Err(e),
            }
        };
        intent.try_lock().map_err(io::Error::from)?;
        private(&intent, &self.intent)?;
        if fresh {
            intent.write_all(&self.digest)?;
        } else {
            compare(&intent, &[&self.digest], false)?;
        }
        intent.sync_all()?;
        guard.check_directory()?;
        File::open(&guard.evidence)?.sync_all()?;
        Ok(intent)
    }

    fn publish(&self, guard: &Guard, pieces: &[&[u8]]) -> io::Result<()> {
        let mut staged = if regular(&self.data)? {
            File::options().read(true).append(true).open(&self.data)?
        } else {
            File::options().read(true).write(true).create_new(true).open(&self.data)?
        };
        private(&staged, &self.data)?;
        staged.rewind()?;
        compare(&staged, pieces, true)?;
        staged.sync_all()?;
        guard.check_directory()?;
        private(&staged, &self.data)?;
        // No replacement, including when a second process published first.
        fs::hard_link(&self.data, &self.original)?;
        mounted::same(&staged, &self.original)
    }

    fn finish(&self, guard: &Guard, mut intent: &File, original: &File) -> io::Result<()> {
        guard.check_directory()?;
        mounted::same(original, &self.original)?;
        private(intent, &self.intent)?;
        original.sync_all()?;
        let directory = File::open(&guard.evidence)?;
        directory.sync_all()?;
        if regular(&self.data)? {
            mounted::same(original, &self.data)?;
            fs::remove_file(&self.data)?;
            directory.sync_all()?;
        }
        guard.check_directory()?;
        mounted::same(original, &self.original)?;
        private(intent, &self.intent)?;
        intent.rewind()?;
        compare(intent, &[&self.digest], false)?;
        fs::remove_file(&self.intent)?;
        directory.sync_all()?;
        guard.check_directory()
    }
}

impl Guard {
    // After restart only the authenticated old owner can reconstruct a
    // local custody-loss original. Its exact bytes still have to match the
    // pending digest in persist_stop. Never reconstruct a missing notice.
    pub(super) fn interrupted_custody_loss(&self) -> io::Result<bool> {
        if !self.is_held() || !regular(&self.evidence.join(format!("{INTENT}lost-custody-v1")))? {
            return Ok(false);
        }
        self.check_directory()?;
        self.manifest.check_pins(self.release, self.operator)?;
        if !self.same_marker(&self.evidence.join("stopped-v1"))?
            || super::read(&self.evidence.join(super::companion::OWNER))? != self.manifest
        {
            return Err(unavailable("missing stopped custody-loss owner"));
        }
        Ok(true)
    }

    // A completed staging file may be the only surviving name after a
    // crash. Only a durable intent permits finishing that existing save.
    pub(super) fn incident_path(&self, reason: &str) -> io::Result<(PathBuf, bool)> {
        let original = self.evidence.join(reason);
        let pending = regular(&self.evidence.join(format!("{INTENT}{reason}")))?;
        if pending && !regular(&original)? {
            return Ok((self.evidence.join(format!("{DATA}{reason}")), true));
        }
        Ok((original, pending))
    }

    pub(super) fn resume_incident(&self, reason: &str, mut source: &File, pieces: &[&[u8]]) -> io::Result<()> {
        if !self.is_held()
            || !(reason.starts_with("notice-") || reason.starts_with("conflicting-manifest-") || reason == "lost-custody-v1")
        {
            return Err(invalid("not an interrupted local incident"));
        }
        self.check_directory()?;
        // The retained worker already owns its bounded history read. Never
        // wait for a writer, and invalidate any previous handoff assessment.
        let _writer = self.writers.try_write().map_err(|_| unavailable("incident writer active"))?;
        self.reviewing(super::review::Progress::Originals);
        let pending = Pending::new(&self.evidence, reason, pieces)?;
        let intent = pending.begin(self, true)?;
        if !regular(&pending.original)? {
            private(source, &pending.data)?;
            source.rewind()?;
            compare(source, pieces, false)?;
            source.sync_all()?;
            private(source, &pending.data)?;
            fs::hard_link(&pending.data, &pending.original)?;
        }
        mounted::same(source, &pending.original)?;
        let original = File::open(&pending.original)?;
        compare(&original, pieces, false)?;
        pending.finish(self, &intent, &original)
    }

    pub(super) fn persist_stop(&self, reason: &str, pieces: &[&[u8]]) -> io::Result<bool> {
        self.check_directory()?;
        let pending = Pending::new(&self.evidence, reason, pieces)?;
        if !regular(&pending.intent)? {
            if regular(&pending.data)? {
                return Err(unavailable("missing intent for interrupted safety record"));
            }
            if regular(&pending.original)? {
                let original = File::open(&pending.original)?;
                mounted::same(&original, &pending.original)?;
                compare(&original, pieces, false)?;
                original.sync_all()?;
                File::open(&self.evidence)?.sync_all()?;
                mounted::same(&original, &pending.original)?;
                self.check_directory()?;
                return Ok(false);
            }
        }
        let intent = pending.begin(self, false).inspect_err(|_| {
            // If even the intent could not be reserved, the prior incident
            // list is no longer sufficient. Reuse the existing durable
            // custody-loss retry when the same volume becomes writable.
            if !matches!(regular(&pending.intent), Ok(true)) {
                self.custody_loss.store(true, std::sync::atomic::Ordering::Release);
            }
        })?;
        let new = !regular(&pending.original)?;
        if new {
            pending.publish(self, pieces)?;
        }
        let original = File::open(&pending.original)?;
        mounted::same(&original, &pending.original)?;
        compare(&original, pieces, false)?;
        pending.finish(self, &intent, &original)?;
        Ok(new)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::tests::local;
    use super::*;

    #[test]
    fn interrupted_second_cause_requires_its_exact_original_without_mutating_the_first() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let cause = "cause-b";
        let pieces: &[&[u8]] = &[b"header", b"body"];
        let saved = Pending::new(d.path(), cause, pieces).unwrap();
        {
            let g = local(d.path());
            g.seal(true).unwrap();
            g.stop("cause-a", b"first").unwrap();
            let intent = saved.begin(&g, false).unwrap();
            assert!(g.stop(cause, b"headerbody").is_err());
            fs::write(&saved.data, b"headerbo").unwrap();
            drop(intent);
        }
        let g = local(d.path());
        assert!(!g.healthy(true).unwrap());
        assert!(g.stop(cause, b"headerbOdy").is_err());
        assert_eq!(fs::read(&saved.data).unwrap(), b"headerbo");
        assert!(!saved.original.exists());
        assert!(saved.intent.is_file());
        assert!(g.stop(cause, b"headerbody").unwrap());
        assert_eq!(fs::read(&saved.original).unwrap(), b"headerbody");
        assert!(!saved.intent.exists() && !saved.data.exists());
        assert_eq!(fs::read(d.path().join("cause-a")).unwrap(), b"first");
        assert!(g.permit().is_err());
        assert!(!g.stop_and_save(|| g.persist_stop(cause, pieces)).unwrap());
        assert!(g.stop(cause, b"different").is_err());
        assert_eq!(fs::read(&saved.original).unwrap(), b"headerbody");
    }

    #[test]
    fn interrupted_publication_retires_only_its_own_intent_without_reannouncing() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.stop("cause-a", b"first").unwrap();
        let cause = Pending::new(d.path(), "cause-b", &[b"second"]).unwrap();
        let other = Pending::new(d.path(), "cause-c", &[b"third"]).unwrap();
        drop(other.begin(&g, false).unwrap());
        let intent = cause.begin(&g, false).unwrap();
        cause.publish(&g, &[b"second"]).unwrap();
        drop(intent);
        let after = local(d.path());
        assert!(!after.stop("cause-b", b"second").unwrap());
        assert!(!cause.data.exists() && !cause.intent.exists());
        assert!(other.intent.is_file());
        assert_eq!(fs::read(cause.original).unwrap(), b"second");
        assert!(after.stop("cause-c", b"third").unwrap());
        assert!(after.is_held());
    }

    #[test]
    fn reopening_an_interrupted_custody_loss_keeps_the_old_owner_stopped() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.stop("cause-a", b"first").unwrap();
        let raw = borsh::to_vec(&g.manifest).unwrap();
        let pending = Pending::new(d.path(), "lost-custody-v1", &[&raw]).unwrap();
        drop(pending.begin(&g, false).unwrap());
        drop(g);
        let after = local(d.path());
        assert!(!after.healthy(true).unwrap());
        after.held.store(true, std::sync::atomic::Ordering::Release);
        assert!(!after.custody_loss.load(std::sync::atomic::Ordering::Acquire));
        assert!(after.interrupted_custody_loss().unwrap());
        after.persist_custody_loss().unwrap();
        assert!(!pending.intent.exists());
        assert_eq!(fs::read(pending.original).unwrap(), raw);
        assert!(after.is_held());
        assert!(after.publish_companion().is_err());
    }

    #[test]
    fn retained_worker_can_finish_only_a_complete_notice_at_the_original_observation() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        let name = format!("notice-{}", super::super::Hash64::from_u64_word(11));
        let entry = Pending::new(&g.evidence, &name, &[b"head", b"body"]).unwrap();
        g.seal(true).unwrap();
        g.stop("cause-a", b"first").unwrap();
        drop(entry.begin(&g, false).unwrap());
        fs::write(&entry.data, b"head").unwrap();
        let (path, resume) = g.incident_path(&name).unwrap();
        assert!(resume);
        let partial = File::open(&path).unwrap();
        assert!(g.resume_incident(&name, &partial, &[b"headbody"]).is_err());
        assert!(!entry.original.exists());
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"headbody").unwrap();
        assert!(g.resume_incident(&name, &partial, &[b"headbody"]).is_err());
        let full = File::open(&path).unwrap();
        assert!(g.resume_incident(&name, &full, &[b"movebody"]).is_err());
        assert!(entry.intent.exists());
        g.resume_incident(&name, &full, &[b"head", b"body"]).unwrap();
        assert_eq!(g.incident_path(&name).unwrap(), (entry.original.clone(), false));
        assert!(g.resume_incident(&name, &full, &[b"headbody"]).is_err());
        assert_eq!(fs::read(entry.original).unwrap(), b"headbody");
        assert!(!entry.intent.exists());
        assert!(g.is_held());
    }

    #[test]
    fn torn_intent_wrong_prefix_and_aliased_staging_do_not_repair_an_original() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.stop("cause-a", b"a").unwrap();
        let entry = Pending::new(d.path(), "cause-b", &[b"ab"]).unwrap();
        let original = d.path().join("cause-a");
        drop(entry.begin(&g, false).unwrap());
        fs::hard_link(&original, &entry.data).unwrap();
        assert!(g.stop("cause-b", b"ab").is_err());
        assert_eq!(fs::read(&original).unwrap(), b"a");
        fs::remove_file(&entry.data).unwrap();
        fs::write(&entry.data, b"x").unwrap();
        assert!(g.stop("cause-b", b"ab").is_err());
        assert_eq!(fs::read(&entry.data).unwrap(), b"x");
        fs::remove_file(&entry.data).unwrap();
        fs::write(&entry.intent, &entry.digest[..8]).unwrap();
        assert!(g.stop("cause-b", b"ab").is_err());
        assert!(!entry.original.exists());
        assert!(entry.intent.exists());
    }
}
