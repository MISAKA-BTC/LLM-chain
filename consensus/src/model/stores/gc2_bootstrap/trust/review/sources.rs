//! Bounded by the release-reviewed cause inventory. A local file identity
//! check is only a replay fence, never a commitment or a restoration permit.
use super::*;

use companion::recovery::{Stamp as Entry, stamp as stat};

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
        add(&request.generation)?;
        add(&request.manifest)?;
        // The staged digest can refer explicitly to the distribution file
        // itself. Two different paths are never independent if they alias.
        if source != request.manifest.as_path() {
            add(source)?;
        }
        for cause in record.causes {
            add(&evidence.join(cause.name))?;
        }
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
