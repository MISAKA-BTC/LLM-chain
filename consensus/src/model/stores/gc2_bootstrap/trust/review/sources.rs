//! Bounded by the release-reviewed cause inventory. A local file identity
//! check is only a replay fence, never a commitment or a restoration permit.
use super::*;

use companion::recovery::{Stamp as Entry, stamp as stat};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Sources(Vec<Entry>);

impl Sources {
    pub(super) fn capture(guard: &Guard, request: &Request, record: &Approved<'_>) -> io::Result<Self> {
        guard.check_directory()?;
        let identity = stat(&guard.evidence, true)?;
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
        add(&guard.evidence.join("stopped-v1"))?;
        add(&guard.evidence.join(companion::OWNER))?;
        add(&request.record)?;
        add(&request.generation)?;
        add(&request.manifest)?;
        // The staged digest can refer explicitly to the distribution file
        // itself. Two different paths are never independent if they alias.
        if guard.source != request.manifest {
            add(&guard.source)?;
        }
        for cause in record.causes {
            if !valid_cause(cause.name) {
                return Err(invalid("invalid retained cause name"));
            }
            add(&guard.evidence.join(cause.name))?;
        }
        if identity != stat(&guard.evidence, true)? {
            return Err(super::super::unavailable("recovery evidence changed during enumeration"));
        }
        items.push(identity);
        Ok(Self(items))
    }

    pub(super) fn confirm_directory(&self, guard: &Guard) -> io::Result<()> {
        if self.0.last() != Some(&stat(&guard.evidence, true)?) {
            return Err(super::super::unavailable("stopped issuer received new evidence"));
        }
        Ok(())
    }

    pub(super) fn confirm(&self, guard: &Guard, request: &Request, record: &Approved<'_>) -> io::Result<()> {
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
