//! Bounded by the release-reviewed cause inventory. A local file identity
//! check is only a replay fence, never a commitment or a restoration permit.
use super::*;

use companion::recovery::{Stamp as Entry, stamp as stat};

// The corrected reader opens the predecessor before saving any interrupted
// cause. At that point a complete Sources inventory does not exist yet.
// Bind the stop, owner, distribution and independent record across decoding,
// without treating this partial set as authorization for replay or adoption.
pub(super) fn with_cold_inputs<T>(
    evidence: &Path,
    source: &Path,
    request: &Request,
    inspect: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let directory = stat(evidence, true)?;
    let snapshot = || collect_files(evidence, source, request, None);
    let before = snapshot()?;
    let result = inspect()?;
    if before != snapshot()? || directory != stat(evidence, true)? || evidence.join(super::super::HEALTHY).try_exists()? {
        return Err(super::super::unavailable("stopped recovery inputs changed during independent review"));
    }
    Ok(result)
}

fn collect_files(evidence: &Path, source: &Path, request: &Request, full: Option<&Approved<'_>>) -> io::Result<Vec<Entry>> {
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    let mut add = |path: &Path| -> io::Result<()> {
        let entry = stat(path, false)?;
        if !seen.insert(entry.identity()) {
            return Err(invalid("distinct recovery originals alias the same file"));
        }
        items.push(entry);
        Ok(())
    };
    add(&evidence.join("stopped-v1"))?;
    add(&evidence.join(companion::OWNER))?;
    add(&request.record)?;
    if full.is_some() {
        add(&request.generation)?;
    }
    add(&request.manifest)?;
    // The staged digest can refer explicitly to the distribution file
    // itself. Two different paths are never independent if they alias.
    if source != request.manifest.as_path() {
        add(source)?;
    }
    if let Some(record) = full {
        for cause in record.causes {
            add(&evidence.join(cause.name))?;
        }
    }
    Ok(items)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Sources {
    directory: Entry,
    files: Vec<Entry>,
}

impl Sources {
    pub(super) fn capture(guard: &Guard, request: &Request, record: &Approved<'_>) -> io::Result<Self> {
        guard.check_directory()?;
        let identity = stat(&guard.evidence, true)?;
        // A durable intent can precede the final name. Do not mistake an
        // interrupted save for an unrelated missing external input.
        for cause in record.causes {
            if !valid_cause(cause.name) {
                return Err(invalid("invalid retained cause name"));
            }
            if guard.incident_path(cause.name)?.1 {
                guard.reviewing(Progress::IncompleteOriginal);
                return Err(super::super::unavailable("finish the retained incident before freezing recovery sources"));
            }
        }
        Self::collect(&guard.evidence, identity, &guard.source, request, record)
    }

    fn collect(evidence: &Path, directory: Entry, source: &Path, request: &Request, record: &Approved<'_>) -> io::Result<Self> {
        let items = collect_files(evidence, source, request, Some(record))?;
        if directory != stat(evidence, true)? {
            return Err(super::super::unavailable("recovery evidence changed during enumeration"));
        }
        Ok(Self { directory, files: items })
    }

    // Renaming the stopped directory can change its ctime. Its physical
    // identity and every file stamp (including external payments) must
    // survive. On an interrupted move the reader is already at the archive
    // and even the directory stamp must still match.
    pub(super) fn confirm_archived(&self, guard: &Guard, request: &Request, record: &Approved<'_>, original: &Path) -> io::Result<()> {
        #[cfg(unix)]
        super::super::mounted::same(&guard.evidence_owner, original)?;
        let directory = stat(original, true)?;
        if !guard.is_held()
            || request.archive().map(|path| path.join("original")).as_deref() != Some(original)
            || self.directory.identity() != directory.identity()
            || original == guard.evidence.as_path() && self.directory != directory
        {
            return Err(invalid("stopped issuer moved outside its approved archive"));
        }
        let archived = Self::collect(original, directory, &guard.source, request, record)?;
        if archived.files != self.files {
            return Err(super::super::unavailable("recovery originals changed during custody move"));
        }
        archived.confirm_inventory(guard, record, original)
    }

    pub(super) fn confirm_directory(&self, guard: &Guard, record: &Approved<'_>) -> io::Result<()> {
        guard.check_directory()?;
        self.confirm_inventory(guard, record, &guard.evidence)
    }

    fn confirm_inventory(&self, guard: &Guard, record: &Approved<'_>, evidence: &Path) -> io::Result<()> {
        // A new stop can arrive between replay and the writer drain. A
        // directory stamp alone cannot detect it on a coarse clock. Bound
        // the rescan by the approved count and reject the first extra name.
        let mut required = BTreeSet::from(["stopped-v1", companion::OWNER]);
        for cause in record.causes {
            if !valid_cause(cause.name) || !required.insert(cause.name) {
                return Err(invalid("duplicate or unknown cause in retained inventory"));
            }
        }
        for entry in fs::read_dir(evidence)? {
            let entry = entry?;
            let file = entry.file_name();
            let name = file.to_str().ok_or_else(|| invalid("unexpected recovery evidence name"))?;
            if super::super::persistence::incomplete(name) {
                guard.reviewing(Progress::IncompleteOriginal);
                return Err(super::super::unavailable("unfinished stop during recovery review"));
            }
            if !entry.file_type()?.is_file() || !required.remove(name) {
                guard.reviewing(Progress::Originals);
                return Err(invalid("new or unrelated evidence after recovery review"));
            }
        }
        if !required.is_empty() {
            guard.reviewing(Progress::Originals);
            return Err(super::super::unavailable("missing retained recovery evidence"));
        }
        if self.directory != stat(evidence, true)? {
            return Err(super::super::unavailable("stopped issuer received new evidence"));
        }
        // A nonblocking save can have deferred a new local cause while
        // the review held the directory. Its absence on disk is insufficient.
        guard.check_pending_custody()
    }

    pub(super) fn confirm(&self, guard: &Guard, request: &Request, record: &Approved<'_>) -> io::Result<()> {
        self.confirm_directory(guard, record)?;
        if *self != Self::capture(guard, request, record)? {
            return Err(super::super::unavailable("recovery sources changed during selected replay"));
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn cold_review_retries_on_changed_originals_before_the_full_inventory_is_available() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let dir = temp.path().canonicalize().unwrap();
        let evidence = dir.join("retained");
        fs::create_dir(&evidence).unwrap();
        let request = Request {
            network: "fixture".into(),
            record: dir.join("record"),
            sha256: "fixture".into(),
            manifest: dir.join("manifest"),
            generation: dir.join("not-yet-mounted"),
            generation_sha256: "fixture".into(),
            paid: Hash64::from_u64_word(1),
            operator_digest: Hash64::from_u64_word(2),
            adopt: None,
        };
        let owner = evidence.join(companion::OWNER);
        let marker = evidence.join("stopped-v1");
        let source = dir.join("distribution");
        for file in [&marker, &owner, &request.record, &request.manifest, &source] {
            fs::write(file, b"original").unwrap();
        }
        let inspect = || with_cold_inputs(&evidence, &source, &request, || Ok(()));
        inspect().unwrap();
        for file in [&request.record, &request.manifest, &source, &owner, &marker] {
            let changed = with_cold_inputs(&evidence, &source, &request, || {
                let replacement = dir.join("replacement");
                fs::write(&replacement, b"original")?;
                fs::rename(replacement, file)
            });
            assert_eq!(changed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            inspect().unwrap();
        }
        // Same inode and length, changed in place while the reader decoded
        // the pinned bytes. Use a distinct mtime even on a coarse clock.
        let rewritten = with_cold_inputs(&evidence, &source, &request, || {
            fs::write(&request.record, b"modified")?;
            fs::File::open(&request.record)?.set_modified(std::time::UNIX_EPOCH)
        });
        assert_eq!(rewritten.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        fs::write(&request.record, b"original").unwrap();
        inspect().unwrap();
        fs::remove_file(&source).unwrap();
        fs::hard_link(&request.manifest, &source).unwrap();
        assert!(inspect().is_err());
        with_cold_inputs(&evidence, &request.manifest, &request, || Ok(())).unwrap();
    }

    #[test]
    fn replacement_with_identical_contents_changes_physical_generation() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let dir = temp.path().canonicalize().unwrap();
        let file = dir.join("generation");
        fs::write(&file, b"same").unwrap();
        let old = stat(&file, false).unwrap();
        fs::rename(&file, dir.join("previous")).unwrap();
        fs::write(&file, b"same").unwrap();
        assert_ne!(old, stat(&file, false).unwrap());
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(dir.join("previous"), &file).unwrap();
        assert!(stat(&file, false).is_err());
    }
}
