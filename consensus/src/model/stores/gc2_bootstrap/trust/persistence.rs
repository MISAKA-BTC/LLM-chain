//! A second incident may arrive after the stopped marker was synced.
//! Keep its own intent until its exact original is durable. Any unfinished
//! file remains unknown to the recovery inventory and blocks handoff.
use super::{File, Guard, Path, PathBuf, Read, Write, fs, invalid, io, mounted, unavailable};
use sha2::{Digest, Sha256};
use std::io::Seek;

pub(super) mod conflict;
mod fault;
#[cfg(test)]
pub(super) use fault::fault_fixture;
pub(super) use fault::{FAULT, check_fault};

pub(super) const INTENT: &str = "pending-v1-";
pub(super) const DATA: &str = "staging-v1-";

pub(super) fn incomplete(name: &str) -> bool {
    name.starts_with(INTENT) || name.starts_with(DATA) || name.starts_with(conflict::RETRY)
}

// A direct distribution update must not strand a stopped VERIFIED
// reader whose only incident is a notice, custody loss or selected fault. This opens
// no authority: the full original and any intent still require replay.
pub(super) fn retained_incident(dir: &Path, prior: super::ManifestV1) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let label = entry.file_name();
        let Some(label) = label.to_str() else { continue };
        let name = label.strip_prefix(INTENT).unwrap_or(label);
        if (name == "lost-custody-v1" || name.starts_with("notice-") || name.starts_with(FAULT))
            && retained_entry(dir, &entry, label, prior)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

// At restart an unrelated directory entry or a staging/retry copy is not
// evidence of the first stop. Reuse the bounded stopped-reader checks.
// A complete intent only preserves the opportunity to recover its exact
// bytes. Approval still requires the full inventory and original replay.
pub(super) fn retained_entry(dir: &Path, entry: &fs::DirEntry, label: &str, prior: super::ManifestV1) -> io::Result<bool> {
    let name = label.strip_prefix(INTENT).unwrap_or(label);
    if !super::review::valid_cause(name) || !entry.file_type()?.is_file() {
        return Ok(false);
    }
    let path = entry.path();
    let mut file = File::open(&path)?;
    mounted::same(&file, &path)?;
    let matches = if name != label {
        private(&file, &path)?;
        let mut digest = [0; 32];
        if file.metadata()?.len() != 32 {
            return Ok(false);
        }
        file.read_exact(&mut digest)?;
        if name == "lost-custody-v1" {
            digest == Pending::new(dir, name, &[&borsh::to_vec(&prior)?])?.digest
        } else {
            digest != [0; 32]
        }
    } else if name == "lost-custody-v1" {
        super::read(&path)? == prior
    } else if let Some(id) = name.strip_prefix("notice-") {
        let id = id.parse().map_err(|_| invalid("invalid notice id"))?;
        match mounted::prefix(&mut file, prior, id, u32::MAX) {
            Ok((size, ..)) => file.stream_position()?.checked_add(u64::from(size)) == Some(file.metadata()?.len()),
            Err(_) => false,
        }
    } else {
        let mut raw = Vec::new();
        (&file).take(4097).read_to_end(&mut raw)?;
        super::review::retained_local_cause(prior, name, &raw)
    };
    mounted::same(&file, &path)?;
    Ok(matches)
}

struct Pending {
    intent: PathBuf,
    data: PathBuf,
    original: PathBuf,
    digest: [u8; 32],
}

struct Reservation {
    pending: Pending,
    intent: Option<File>,
    staged: Option<File>,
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
    fn intent_hash(reason: &str) -> Sha256 {
        Sha256::new().chain_update(reason.as_bytes()).chain_update([0])
    }

    fn new(dir: &Path, reason: &str, pieces: &[&[u8]]) -> io::Result<Self> {
        // Caller supplies only fixed local labels or normalized notice IDs.
        if reason.is_empty() || incomplete(reason) || !reason.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return Err(invalid("invalid safety incident name"));
        }
        let mut hash = Self::intent_hash(reason);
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

    fn stage(&self, guard: &Guard, pieces: &[&[u8]]) -> io::Result<File> {
        let staged = if regular(&self.data)? {
            File::options().read(true).append(true).open(&self.data)?
        } else {
            File::options().read(true).write(true).create_new(true).open(&self.data)?
        };
        self.stage_from(guard, &staged, pieces)?;
        Ok(staged)
    }

    fn stage_from(&self, guard: &Guard, mut staged: &File, pieces: &[&[u8]]) -> io::Result<()> {
        private(staged, &self.data)?;
        staged.rewind()?;
        compare(staged, pieces, true)?;
        staged.sync_all()?;
        guard.check_directory()?;
        private(staged, &self.data)
    }

    fn publish(&self, guard: &Guard, pieces: &[&[u8]]) -> io::Result<()> {
        self.link(&self.stage(guard, pieces)?)
    }

    fn publish_from(&self, guard: &Guard, staged: &File, pieces: &[&[u8]]) -> io::Result<()> {
        self.stage_from(guard, staged, pieces)?;
        self.link(staged)
    }

    fn link(&self, staged: &File) -> io::Result<()> {
        private(staged, &self.data)?;
        // No replacement, including when a second process published first.
        fs::hard_link(&self.data, &self.original)?;
        mounted::same(staged, &self.original)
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

// The factory has not yet proved which database is open. Only inspect
// an interrupted save at this point. Nothing is renamed or appended until
// the stopped, VERIFIED reader independently observes the same conflict.
pub(super) fn staged_conflict(dir: &Path, prior: super::ManifestV1, rejected: super::ManifestV1) -> io::Result<()> {
    if prior == rejected
        || (prior.network, prior.genesis, prior.generation) != (rejected.network, rejected.genesis, rejected.generation)
        || regular(&dir.join(super::HEALTHY))?
    {
        return Err(invalid("staged conflict has no exclusive stopped predecessor"));
    }
    let name = format!("conflicting-manifest-{}", rejected.digest()?);
    let pair = borsh::to_vec(&(prior, rejected))?;
    let pending = Pending::new(dir, &name, &[&pair])?;
    let retry = dir.join(format!("{}{name}", conflict::RETRY));
    if regular(&retry)? {
        // Only reopen the old stopped owner. The independent distribution
        // must be observed again after the factory verifies its database.
        let file = File::open(&retry)?;
        private(&file, &retry)?;
        let complete = conflict::compare_retry(&file, &pair)?;
        private(&file, &retry)?;
        if complete {
            return Ok(());
        }
        // A short retry cannot identify the old reader. Fall through
        // to the complete staged original and its existing intent.
    }
    if regular(&pending.original)? || !regular(&pending.intent)? || !regular(&pending.data)? {
        return Err(unavailable("missing complete interrupted distribution conflict"));
    }
    let intent = File::open(&pending.intent)?;
    intent.try_lock_shared().map_err(io::Error::from)?;
    private(&intent, &pending.intent)?;
    compare(&intent, &[&pending.digest], false)?;
    let bytes = File::open(&pending.data)?;
    private(&bytes, &pending.data)?;
    compare(&bytes, &[&pair], false)?;
    private(&intent, &pending.intent)?;
    private(&bytes, &pending.data)?;
    if regular(&pending.original)? || regular(&dir.join(super::HEALTHY))? {
        return Err(unavailable("distribution conflict changed while opening stopped reader"));
    }
    Ok(())
}

impl Guard {
    // The factory already revoked the companion and stopped the marker.
    // A local writer may still be draining. Never wait under management
    // locks, but retain the exact intent even alongside an earlier cause.
    pub(super) fn record_publication_loss(&self) -> io::Result<()> {
        // A second reader can have withdrawn its issuer without draining
        // the marker. Even the intent-only fallback must exclude handoff.
        let _inventory = self.incident_inventory(super::Inventory::Maintenance)?;
        let raw = borsh::to_vec(&self.manifest)?;
        let Ok(_writer) = self.writers.try_write() else {
            self.check_directory()?;
            let pending = Pending::new(&self.evidence, "lost-custody-v1", &[&raw])?;
            // Never manufacture a missing intent for an existing stage.
            if !regular(&pending.original)? && !regular(&pending.data)? && !regular(&pending.intent)? {
                drop(pending.begin(self, false)?);
            }
            return Err(unavailable("writer active during custody stop"));
        };
        self.persist_stop("lost-custody-v1", &[&raw])?;
        self.custody_loss.store(false, std::sync::atomic::Ordering::Release);
        Ok(())
    }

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

    // A surviving stage cannot replace a missing intent. Record that
    // loss even if a different cause is already durable. A crash after
    // linking the original may leave both names in the directory.
    pub(super) fn unbacked_copy(&self, label: &str) -> io::Result<bool> {
        let Some(name) = label.strip_prefix(DATA).or_else(|| label.strip_prefix(conflict::RETRY)) else { return Ok(false) };
        Ok((name.starts_with(conflict::PAIR) || label.starts_with(DATA) && super::review::valid_cause(name))
            && !regular(&self.evidence.join(format!("{INTENT}{name}")))?
            && !regular(&self.evidence.join(name))?)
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
            || !(reason.starts_with("notice-")
                || reason.starts_with("conflicting-manifest-")
                || reason.starts_with(FAULT)
                || reason == "lost-custody-v1")
        {
            return Err(invalid("not an interrupted local incident"));
        }
        let _inventory = self.incident_inventory(super::Inventory::Maintenance)?;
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

    // The lost-custody envelope contains precisely the pinned old owner.
    // On a cold start the ordinary monitor is not running yet. Complete
    // only an existing intent for that same independently reviewed owner.
    pub(super) fn finish_custody_loss(&self, approved: &str, bytes: u64) -> io::Result<()> {
        use kaspa_consensus_core::config::gc2_input::sha256_reader;
        let raw = borsh::to_vec(&self.manifest)?;
        if bytes != raw.len() as u64 || sha256_reader(raw.as_slice())? != approved {
            return Err(invalid("interrupted custody loss differs from its approved owner"));
        }
        let _inventory = self.incident_inventory(super::Inventory::Maintenance)?;
        let _writer = self.writers.try_write().map_err(|_| unavailable("custody evidence writer active"))?;
        self.check_stopped_owner()?;
        let pending = Pending::new(&self.evidence, "lost-custody-v1", &[&raw])?;
        let intent = pending.begin(self, true)?;
        self.check_stopped_owner()?;
        if !regular(&pending.original)? {
            pending.publish(self, &[&raw])?;
        }
        let original = File::open(&pending.original)?;
        mounted::same(&original, &pending.original)?;
        compare(&original, &[&raw], false)?;
        self.check_stopped_owner()?;
        pending.finish(self, &intent, &original)
    }

    // Without a complete local branch, the cold reader can identify
    // the original observation only from the exact approved envelope
    // opening the prior owner's durable intent. Stream the same bytes
    // into both digests before trusting a branch or allocating the body.
    pub(super) fn pinned_notice_branch(
        &self,
        id: super::Hash64,
        source: &Path,
        (digest, length): (&str, u64),
    ) -> io::Result<super::Hash64> {
        self.check_stopped_owner()?;
        let name = format!("notice-{id}");
        let intent_path = self.evidence.join(format!("{INTENT}{name}"));
        if !regular(&intent_path)? || !regular(source)? {
            return Err(unavailable("missing retained notice intent or approved envelope"));
        }
        let intent = File::open(&intent_path)?;
        intent.try_lock_shared().map_err(io::Error::from)?;
        private(&intent, &intent_path)?;
        let file = File::open(source)?;
        mounted::same(&file, source)?;
        let max_header = borsh::object_length(&self.manifest)? as u64 + 4 * 64 + 73 + 4;
        if length == 0 || length > max_header + u64::from(u32::MAX) || file.metadata()?.len() != length {
            return Err(invalid("mounted notice differs from its approved length"));
        }
        let mut input = (&file).take(length + 1);
        let mut head = vec![0; length.min(max_header) as usize];
        input.read_exact(&mut head)?;
        let mut data = head.as_slice().chain(&mut input);
        let mut raw = Sha256::new();
        let mut saved = Pending::intent_hash(&name);
        let mut buf = [0u8; 8192];
        loop {
            let n = data.read(&mut buf)?;
            if n == 0 {
                break;
            }
            raw.update(&buf[..n]);
            saved.update(&buf[..n]);
        }
        if input.limit() != 1 || file.metadata()?.len() != length || faster_hex::hex_string(&raw.finalize()) != digest {
            return Err(invalid("mounted notice differs from the independently pinned original"));
        }
        compare(&intent, &[&saved.finalize()], false)?;
        private(&intent, &intent_path)?;
        mounted::same(&file, source)?;
        self.check_stopped_owner()?;
        let mut header = head.as_slice();
        let (size, _, branch, _) = mounted::prefix(&mut header, self.manifest, id, u32::MAX)?;
        if (head.len() - header.len()) as u64 + u64::from(size) != length {
            return Err(invalid("approved notice has an incomplete envelope"));
        }
        Ok(branch)
    }

    // The mounted copy supplies only candidate bytes. The original intent
    // must already commit the complete local envelope, and the old reader
    // has to revalidate it before we append even one missing byte.
    pub(super) fn restore_notice_suffix(
        &self,
        id: super::Hash64,
        partial: Option<&File>,
        header: &[u8],
        body: &[u8],
        replay: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let pieces = [header, body];
        let incident = Pending::new(&self.evidence, &format!("notice-{id}"), &pieces)?;
        let saved_len = partial.map(|file| file.metadata().map(|m| m.len())).transpose()?;
        let verify = || {
            self.check_stopped_owner()?;
            if let Some(mut partial) = partial {
                private(partial, &incident.data)?;
                let len = partial.metadata()?.len();
                if Some(len) != saved_len || len >= header.len() as u64 + body.len() as u64 {
                    return Err(invalid("interrupted notice no longer has the observed prefix"));
                }
                let n = usize::try_from(len).map_err(|_| invalid("notice prefix too large"))?;
                partial.rewind()?;
                compare(partial, &[&header[..n.min(header.len())], &body[..n.saturating_sub(header.len())]], false)?;
            } else if regular(&incident.data)? {
                return Err(unavailable("notice staging file appeared during reacquisition"));
            }
            if regular(&incident.original)? {
                return Err(invalid("cannot extend a published notice"));
            }
            incident.begin(self, true)
        };
        let original_intent = verify()?;
        original_intent.unlock()?;
        replay()?;
        let _inventory = self.incident_inventory(super::Inventory::Maintenance)?;
        let _writer = self.writers.try_write().map_err(|_| unavailable("notice writer active"))?;
        self.reviewing(super::review::Progress::Originals);
        let intent = verify()?;
        mounted::same(&original_intent, &incident.intent)?;
        let file = File::options().read(true).append(true).create_new(partial.is_none()).open(&incident.data)?;
        if let Some(partial) = partial {
            private(partial, &incident.data)?;
        }
        incident.publish_from(self, &file, &pieces)?;
        self.check_stopped_owner()?;
        mounted::same(&file, &incident.original)?;
        let original = File::open(&incident.original)?;
        mounted::same(&original, &incident.original)?;
        compare(&original, &pieces, false)?;
        incident.finish(self, &intent, &original)
    }

    fn reserve_stop(&self, reason: &str, pieces: &[&[u8]]) -> io::Result<Reservation> {
        let prepare = || -> io::Result<(Pending, bool)> {
            self.check_directory()?;
            let pending = Pending::new(&self.evidence, reason, pieces)?;
            if !regular(&pending.intent)? {
                if regular(&pending.data)? {
                    return Err(unavailable("missing intent for interrupted safety record"));
                }
                if regular(&pending.original)? {
                    return Ok((pending, true));
                }
            }
            Ok((pending, false))
        };
        let (pending, already_saved) = prepare().inspect_err(|_| {
            self.custody_loss.store(true, std::sync::atomic::Ordering::Release);
        })?;
        if already_saved {
            return Ok(Reservation { pending, intent: None, staged: None });
        }
        let intent = pending.begin(self, false).inspect_err(|_| {
            // If even the intent could not be reserved, the prior incident
            // list is no longer sufficient. Reuse the existing durable
            // custody-loss retry when the same volume becomes writable.
            if !matches!(regular(&pending.intent), Ok(true)) {
                self.custody_loss.store(true, std::sync::atomic::Ordering::Release);
            }
        })?;
        Ok(Reservation { pending, intent: Some(intent), staged: None })
    }

    fn finish_stop(&self, reservation: Reservation, pieces: &[&[u8]]) -> io::Result<bool> {
        self.check_directory()?;
        let Reservation { pending, intent, staged } = reservation;
        let Some(mut intent) = intent else {
            let original = File::open(&pending.original)?;
            mounted::same(&original, &pending.original)?;
            compare(&original, pieces, false)?;
            original.sync_all()?;
            File::open(&self.evidence)?.sync_all()?;
            mounted::same(&original, &pending.original)?;
            self.check_directory()?;
            return Ok(false);
        };
        private(&intent, &pending.intent)?;
        let new = !regular(&pending.original)?;
        if let Some(mut file) = staged {
            // A writer drain can take arbitrarily long. Do not resume a
            // changed stage or open a replacement under the same name.
            intent.rewind()?;
            compare(&intent, &[&pending.digest], false)?;
            private(&file, &pending.data)?;
            file.rewind()?;
            compare(&file, pieces, false)?;
            self.check_directory()?;
            private(&intent, &pending.intent)?;
            pending.link(&file)?;
        } else if new {
            pending.publish(self, pieces)?;
        }
        let original = File::open(&pending.original)?;
        mounted::same(&original, &pending.original)?;
        compare(&original, pieces, false)?;
        pending.finish(self, &intent, &original)?;
        Ok(new)
    }

    pub(super) fn persist_stop(&self, reason: &str, pieces: &[&[u8]]) -> io::Result<bool> {
        self.finish_stop(self.reserve_stop(reason, pieces)?, pieces)
    }

    // Reserve the exact admitted observation, including the local branch
    // and paid reference, before waiting on a previous native writer. The
    // intent lock excludes another save for this cause. The staged bytes
    // remain ineligible for publication until the normal writer drain.
    fn reserve_notice(&self, id: super::Hash64, pieces: &[&[u8]]) -> io::Result<Reservation> {
        let mut reservation = self.reserve_stop(&format!("notice-{id}"), pieces)?;
        if reservation.intent.is_some() && !regular(&reservation.pending.original)? {
            if self.review.is_some() {
                self.reviewing(super::review::Progress::IncompleteOriginal);
            }
            let staged = reservation.pending.stage(self, pieces)?;
            File::open(&self.evidence)?.sync_all()?;
            private(&staged, &reservation.pending.data)?;
            reservation.staged = Some(staged);
        }
        Ok(reservation)
    }

    pub(super) fn stop_notice_original(
        &self,
        id: super::Hash64,
        source: &[u8],
        header: impl FnOnce(u32) -> io::Result<Vec<u8>>,
    ) -> io::Result<bool> {
        let _inventory = match self.incident_inventory(super::Inventory::Notice) {
            Ok(directory) => directory,
            Err(error) => {
                // An authenticated observation without a usable custody
                // directory must never leave either signing path live.
                self.custody_loss.store(true, std::sync::atomic::Ordering::Release);
                self.save_detected_loss()?;
                return Err(error);
            }
        };
        self.stop_with_reservation(
            || {
                let len = u32::try_from(source.len()).map_err(|_| invalid("oversized stop evidence"))?;
                let header = header(len)?;
                let reservation = self.reserve_notice(id, &[&header, source])?;
                Ok((reservation, header))
            },
            |(reservation, header)| {
                // The directory lease excludes a reviewed move, but a
                // replaced physical issuer or marker is never a valid retry.
                self.check_stopped_owner()?;
                self.finish_stop(reservation, &[&header, source])
            },
        )
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::tests::local;
    use super::*;

    #[test]
    fn restart_preserves_an_orphaned_stage_beside_an_earlier_conflict_and_retries_only_with_intent() {
        use super::super::{Hash64, ManifestV1, Ordering};
        let id = Hash64::from_u64_word(77);
        for notice in [true, false] {
            for intent in [true, false] {
                let dir = kaspa_database::utils::get_kaspa_tempdir();
                let guard = local(dir.path());
                guard.seal(true).unwrap();
                guard.publish_companion().unwrap();
                let pin = guard.manifest;
                let rejected = ManifestV1 { expires_ms: pin.expires_ms + 1, ..pin };
                guard.stop_conflict(pin, rejected).unwrap();
                let first = guard.evidence.join(format!("conflicting-manifest-{}", rejected.digest().unwrap()));
                let (name, raw) = if notice {
                    (format!("notice-{id}"), b"partial notice".to_vec())
                } else {
                    (format!("{FAULT}{id}"), borsh::to_vec(&(pin, fault_fixture(pin, 77))).unwrap())
                };
                let pending = Pending::new(&guard.evidence, &name, &[&raw]).unwrap();
                drop(pending.begin(&guard, false).unwrap());
                fs::write(&pending.data, &raw).unwrap();
                if !intent {
                    fs::remove_file(&pending.intent).unwrap();
                }
                drop(guard);

                let reader = local(dir.path());
                reader.held.store(true, Ordering::Release);
                reader.prepare_stopped_reader();
                let loss = reader.evidence.join("lost-custody-v1");
                assert_eq!(fs::read(first).unwrap(), borsh::to_vec(&(pin, rejected)).unwrap());
                if !intent {
                    assert_eq!(fs::read(loss).unwrap(), borsh::to_vec(&pin).unwrap());
                } else {
                    assert!(!loss.exists());
                }
                if intent && !notice {
                    assert_eq!(fs::read(pending.original).unwrap(), raw);
                    assert!(!pending.data.exists() && !pending.intent.exists());
                } else {
                    assert_eq!(fs::read(pending.data).unwrap(), raw);
                    assert_eq!(pending.intent.exists(), intent);
                    assert!(!pending.original.exists());
                }
                assert!(reader.is_held() && reader.permit().is_err());
            }
        }
    }

    #[test]
    fn interrupted_conflict_reopens_only_the_pinned_stopped_owner_and_finishes_after_publication() {
        use super::super::{Input, ManifestV1, companion, idle, open_guard};
        use std::sync::atomic::Ordering;
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let outside = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.published.store(true, Ordering::Release);
        g.mark_stopped().unwrap();
        let prior = g.manifest;
        let rejected = ManifestV1 { expires_ms: prior.expires_ms + 1, ..prior };
        let input = Input {
            manifest: outside.path().join("channel"),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            recovery_review: None,
            recovery_history: Vec::new(),
            notice_archive: None,
        };
        fs::write(&input.manifest, borsh::to_vec(&rejected).unwrap()).unwrap();
        let name = format!("conflicting-manifest-{}", rejected.digest().unwrap());
        let pair = borsh::to_vec(&(prior, rejected)).unwrap();
        let save = Pending::new(&g.evidence, &name, &[&pair]).unwrap();
        let inspect = || idle::for_start(&input, g.release);
        fs::write(&save.data, &pair).unwrap();
        assert!(inspect().is_err());
        let intent = save.begin(&g, false).unwrap();
        assert!(inspect().is_err());
        drop(intent);
        fs::write(&save.data, &pair[1..]).unwrap();
        assert!(inspect().is_err());
        fs::write(&save.data, &pair).unwrap();
        fs::write(&save.intent, [0; 32]).unwrap();
        assert!(inspect().is_err());
        fs::write(&save.intent, save.digest).unwrap();
        let alias = g.evidence.join("alias");
        fs::hard_link(&save.data, &alias).unwrap();
        assert!(inspect().is_err());
        fs::remove_file(alias).unwrap();
        let owner = g.evidence.join(companion::OWNER);
        fs::rename(&owner, g.evidence.join("backup")).unwrap();
        assert!(inspect().is_err());
        fs::rename(g.evidence.join("backup"), &owner).unwrap();
        assert_eq!(inspect().unwrap(), (prior, true));
        assert!(!save.original.exists() && save.intent.exists() && save.data.exists());
        let reader = open_guard(&input, prior, g.release, None, true, None, Vec::new()).unwrap();
        assert!(reader.is_held());
        assert!(reader.permit().is_err());
        assert_eq!(reader.observe_idle().unwrap().0, idle::Observation::Held);
        assert!(!save.original.exists() && save.intent.exists() && save.data.exists());
        reader.prepare_stopped_reader();
        reader.published.store(true, Ordering::Release);
        assert!(reader.observe_idle().is_err()); // the live conflict is still reported
        assert_eq!(fs::read(&save.original).unwrap(), pair);
        assert!(!save.intent.exists() && !save.data.exists());
        assert!(!g.evidence.join("lost-custody-v1").exists());
        assert!(reader.is_held() && reader.permit().is_err());
    }

    #[test]
    fn notice_before_writer_drain_survives_restart_alongside_an_earlier_conflict() {
        use super::super::{Hash64, ManifestV1};
        use std::sync::atomic::Ordering;
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        let active = g.permit().unwrap();
        let prior = g.manifest;
        let rejected = ManifestV1 { expires_ms: 19, ..prior };
        let pair = borsh::to_vec(&(prior, rejected)).unwrap();
        let conflict = format!("conflicting-manifest-{}", rejected.digest().unwrap());
        g.mark_stopped().unwrap();
        // First observation already durable, native signature still draining.
        g.persist_stop(&conflict, &[&pair]).unwrap();
        let h = Hash64::from_u64_word;
        let id = h(14);
        let name = format!("notice-{id}");
        let body = b"G2FAULT3-local".as_slice();
        let header =
            borsh::to_vec(&(prior, id, h(15), None::<(Hash64, u32, u32)>, prior.roots.liabilities, h(16), body.len() as u32)).unwrap();
        let pieces = [header.as_slice(), body];
        let pending = Pending::new(&g.evidence, &name, &pieces).unwrap();
        let reserved = g.reserve_notice(id, &pieces).unwrap();
        assert!(g.writers.try_write().is_err());
        assert_eq!(fs::read(&pending.intent).unwrap(), pending.digest);
        assert_eq!(fs::read(&pending.data).unwrap(), pieces.concat());
        assert!(!pending.original.exists());
        assert!(g.reserve_notice(id, &pieces).is_err());
        drop(reserved);
        drop(active);
        drop(g);

        let reader = local(d.path());
        reader.held.store(true, Ordering::Release);
        reader.prepare_stopped_reader();
        reader.published.store(true, Ordering::Release);
        assert!(reader.permit().is_err());
        assert_eq!(reader.incident_path(&name).unwrap(), (pending.data.clone(), true));
        let source = File::open(&pending.data).unwrap();
        assert!(reader.resume_incident(&name, &source, &[&header, b"other"]).is_err());
        reader.resume_incident(&name, &source, &pieces).unwrap();
        assert_eq!(fs::read(&pending.original).unwrap(), pieces.concat());
        assert!(!pending.data.exists() && !pending.intent.exists());
        assert_eq!(fs::read(reader.evidence.join(&conflict)).unwrap(), pair);
        assert!(!reader.stop_notice_original(id, body, |_| Ok(header.clone())).unwrap());
        assert!(reader.permit().is_err());
    }

    #[test]
    fn notice_waits_for_the_original_issuer_and_cannot_follow_a_replaced_custody_directory() {
        use super::super::{Hash64, companion};
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let active = d.path().join("active");
        fs::create_dir(&active).unwrap();
        let g = local(&active);
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        let id = Hash64::from_u64_word(32);
        let owner = active.join(companion::OWNER);
        let retained = d.path().join("retained");
        let name = format!("notice-{id}");
        let result = g.stop_notice_original(id, b"body", |_| {
            fs::rename(&owner, &retained)?;
            fs::copy(&retained, &owner)?;
            Ok(b"header".to_vec())
        });
        assert!(result.is_err() && g.is_held());
        assert!(!active.join(&name).exists());
        assert_eq!(fs::read(active.join(format!("{DATA}{name}"))).unwrap(), b"headerbody");
        assert!(active.join(format!("{INTENT}{name}")).is_file());
        fs::rename(&retained, &owner).unwrap();
        assert!(g.stop_notice_original(id, b"body", |_| Ok(b"header".to_vec())).unwrap());
        assert!(g.permit().is_err());

        let archive = d.path().join("retired");
        fs::rename(&active, &archive).unwrap();
        fs::create_dir(&active).unwrap();
        let replacement = local(&active);
        replacement.seal(true).unwrap();
        replacement.publish_companion().unwrap();
        assert!(g.stop_notice_original(id, b"body", |_| panic!("retired issuer")).is_err());
        assert_eq!(fs::read(archive.join(&name)).unwrap(), b"headerbody");
        assert_eq!(fs::read_dir(active).unwrap().count(), 2);
        drop(replacement.permit().unwrap());
    }

    #[test]
    fn changed_notice_stage_or_intent_during_drain_cannot_publish_the_original() {
        use super::super::Hash64;
        for changed in ["stage", "intent", "body", "none"] {
            let d = kaspa_database::utils::get_kaspa_tempdir();
            let g = local(d.path());
            g.seal(true).unwrap();
            g.publish_companion().unwrap();
            let id = Hash64::from_u64_word(31);
            let pieces: &[&[u8]] = &[b"header", b"body"];
            let pending = Pending::new(&g.evidence, &format!("notice-{id}"), pieces).unwrap();
            if changed == "none" {
                assert!(g.stop_notice_original(id, pieces[1], |_| Ok(pieces[0].to_vec())).unwrap());
                assert_eq!(fs::read(&pending.original).unwrap(), pieces.concat());
                assert!(!pending.data.exists() && !pending.intent.exists());
            } else {
                g.mark_stopped().unwrap();
                let reservation = g.reserve_notice(id, pieces).unwrap();
                match changed {
                    "stage" => {
                        fs::rename(&pending.data, g.evidence.join("old-stage")).unwrap();
                        fs::write(&pending.data, pieces.concat()).unwrap();
                    }
                    "intent" => fs::write(&pending.intent, [7; 32]).unwrap(),
                    _ => fs::write(&pending.data, b"headerBody").unwrap(),
                }
                assert!(g.finish_stop(reservation, pieces).is_err());
                assert!(!pending.original.exists() && pending.intent.exists());
            }
            assert!(g.permit().is_err());
        }
    }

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
    fn advancing_distribution_keeps_the_exact_interrupted_custody_owner_readable_but_stopped() {
        use super::super::{Input, ManifestV1, companion, idle, open_guard};
        use std::sync::atomic::Ordering;
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let outside = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(d.path());
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.mark_stopped().unwrap();
        let prior = g.manifest;
        let release = g.release;
        let next = ManifestV1 { generation: prior.generation + 1, previous: release.digest, ..prior };
        let input = Input {
            manifest: outside.path().join("channel"),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            recovery_review: None,
            recovery_history: Vec::new(),
            notice_archive: None,
        };
        drop(g);
        fs::write(&input.manifest, borsh::to_vec(&next).unwrap()).unwrap();
        let raw = borsh::to_vec(&prior).unwrap();
        let pending = Pending::new(&input.evidence, "lost-custody-v1", &[&raw]).unwrap();
        fs::write(&pending.intent, [7; 32]).unwrap();
        assert!(idle::for_start(&input, release).is_err());
        fs::write(&pending.intent, pending.digest).unwrap();
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        let reader = open_guard(&input, prior, release, None, true, None, Vec::new()).unwrap();
        assert!(!pending.original.exists() && !pending.data.exists() && pending.intent.exists());
        reader.prepare_stopped_reader();
        reader.published.store(true, Ordering::Release);
        reader.check_custody().unwrap();
        assert_eq!(fs::read(&pending.original).unwrap(), raw);
        assert!(!pending.intent.exists() && reader.is_held() && reader.permit().is_err());
        assert_eq!(idle::for_start(&input, release).unwrap(), (prior, true));
        fs::write(input.evidence.join(companion::OWNER), borsh::to_vec(&next).unwrap()).unwrap();
        assert!(idle::for_start(&input, release).is_err());
    }

    #[test]
    fn a_cold_custody_loss_retry_finishes_only_the_exact_approved_owner_without_enabling_writers() {
        use kaspa_consensus_core::config::gc2_input::sha256_reader;
        for partial in [false, true] {
            let d = kaspa_database::utils::get_kaspa_tempdir();
            let g = local(d.path());
            g.seal(true).unwrap();
            g.publish_companion().unwrap();
            g.mark_stopped().unwrap();
            let raw = borsh::to_vec(&g.manifest).unwrap();
            let pending = Pending::new(&g.evidence, "lost-custody-v1", &[&raw]).unwrap();
            let hash = sha256_reader(raw.as_slice()).unwrap();
            let len = raw.len() as u64;
            drop(g);
            let reader = local(d.path());
            reader.held.store(true, std::sync::atomic::Ordering::Release);
            assert!(reader.finish_custody_loss(&hash, len).is_err());
            assert!(!pending.intent.exists() && !pending.data.exists());
            drop(pending.begin(&reader, false).unwrap());
            if partial {
                fs::write(&pending.data, &raw[..12]).unwrap();
            }
            assert!(reader.finish_custody_loss("other", len).is_err());
            assert!(reader.finish_custody_loss(&hash, len + 1).is_err());
            assert!(pending.intent.exists() && !pending.original.exists());
            #[cfg(unix)]
            {
                let frozen = File::open(&reader.evidence).unwrap();
                frozen.try_lock().unwrap();
                assert_eq!(reader.finish_custody_loss(&hash, len).unwrap_err().kind(), io::ErrorKind::WouldBlock);
                assert!(pending.intent.exists() && !pending.original.exists());
                assert_eq!(pending.data.exists(), partial);
            }
            reader.finish_custody_loss(&hash, len).unwrap();
            assert_eq!(fs::read(&pending.original).unwrap(), raw);
            assert!(!pending.intent.exists() && !pending.data.exists());
            assert!(reader.is_held() && reader.permit().is_err());
        }
    }

    #[test]
    fn a_reacquired_notice_body_requires_the_original_local_references_intent_and_stopped_owner() {
        use super::super::{Hash64, Ordering, companion};
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let before = local(d.path());
        before.seal(true).unwrap();
        before.publish_companion().unwrap();
        before.stop("earlier", b"retained").unwrap();
        let h = Hash64::from_u64_word;
        let id = h(14);
        let name = format!("notice-{id}");
        let body = b"G2FAULT3-full-notice".as_slice();
        let prior = before.manifest;
        let header = |tip, paid| {
            borsh::to_vec(&(prior, id, tip, Some((h(15), 3u32, 4u32)), prior.roots.liabilities, paid, body.len() as u32)).unwrap()
        };
        let original = header(h(16), h(17));
        let pending = Pending::new(&before.evidence, &name, &[&original, body]).unwrap();
        drop(pending.begin(&before, false).unwrap());
        let partial = [original.as_slice(), &body[..9]].concat();
        fs::write(&pending.data, &partial).unwrap();
        drop(before);
        let g = local(d.path());
        g.held.store(true, Ordering::Release);
        g.prepare_stopped_reader();
        g.published.store(true, Ordering::Release);
        let file = File::open(&pending.data).unwrap();
        for wrong in [header(h(18), h(17)), header(h(16), h(19))] {
            assert!(g.restore_notice_suffix(id, Some(&file), &wrong, body, || panic!()).is_err());
        }
        assert!(g.restore_notice_suffix(id, Some(&file), &original, b"G2FAULT3-full-other!", || panic!()).is_err());
        assert!(g.restore_notice_suffix(id, Some(&file), &original, body, || Err(unavailable("history missing"))).is_err());
        assert!(g.restore_notice_suffix(id, Some(&file), &original, body, || { fs::write(&pending.intent, [3; 32]) }).is_err());
        fs::write(&pending.intent, pending.digest).unwrap();
        let saved_intent = g.evidence.join("previous-intent");
        assert!(
            g.restore_notice_suffix(id, Some(&file), &original, body, || {
                fs::rename(&pending.intent, &saved_intent)?;
                fs::write(&pending.intent, pending.digest)
            })
            .is_err()
        );
        fs::rename(saved_intent, &pending.intent).unwrap();
        let path = g.evidence.join(companion::OWNER);
        let saved = g.evidence.join("saved");
        assert!(
            g.restore_notice_suffix(id, Some(&file), &original, body, || {
                fs::rename(&path, &saved)?;
                fs::copy(&saved, &path)?;
                Ok(())
            })
            .is_err()
        );
        fs::rename(&saved, &path).unwrap();
        assert_eq!(fs::read(&pending.data).unwrap(), partial);
        assert!(!pending.original.exists());
        #[cfg(unix)]
        {
            let frozen = File::open(&g.evidence).unwrap();
            frozen.try_lock().unwrap();
            assert_eq!(
                g.restore_notice_suffix(id, Some(&file), &original, body, || Ok(())).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert_eq!(fs::read(&pending.data).unwrap(), partial);
            assert!(pending.intent.exists() && !pending.original.exists());
        }
        g.restore_notice_suffix(id, Some(&file), &original, body, || Ok(())).unwrap();
        assert_eq!(fs::read(&pending.original).unwrap(), [original.as_slice(), body].concat());
        assert_eq!(fs::read(g.evidence.join("earlier")).unwrap(), b"retained");
        assert!(!pending.data.exists() && !pending.intent.exists());
        assert!(g.restore_notice_suffix(id, Some(&file), &original, body, || panic!()).is_err());
        assert!(g.permit().is_err());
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
