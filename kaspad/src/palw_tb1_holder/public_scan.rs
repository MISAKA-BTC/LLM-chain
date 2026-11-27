//! A page cursor is a scheduling hint. Every request is still checked against the current selected tip.
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Scope {
    pub genesis: Hash64,
    pub points: [TransactionOutpoint; 2],
    pub original: Option<Hash64>,
    pub end_record: bool,
}

#[derive(Serialize, Deserialize)]
struct Page {
    scope: Scope,
    start: Hash64,
    head: Hash64,
    after: Hash64,
    revisit: bool,
}

pub(super) struct PublicScan {
    path: PathBuf,
    reset: bool,
}

impl PublicScan {
    pub fn new(root: &Path) -> Self {
        Self { path: root.join("public-material-page-v1.json"), reset: false }
    }

    pub fn invalidate(&mut self) {
        self.reset = true;
    }

    pub fn resume(
        &mut self,
        scope: Scope,
        tip: Hash64,
        ancestor: impl FnOnce(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<(Hash64, Option<Hash64>, bool)> {
        if self.reset {
            self.clear()?;
            self.reset = false;
        }
        let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((tip, None, false)),
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(2049).read_to_end(&mut bytes)?;
        if bytes.len() <= 2048
            && let Ok(page) = serde_json::from_slice::<Page>(&bytes)
            && page.scope == scope
            && (page.head == tip || ancestor(page.head, tip)?)
        {
            return Ok((page.start, Some(page.after), page.revisit));
        }
        self.clear()?;
        Ok((tip, None, false))
    }

    pub fn advance(&self, scope: Scope, start: Hash64, head: Hash64, after: Option<Hash64>, revisit: bool) -> io::Result<()> {
        let Some(after) = after else { return self.clear() };
        let parent = self.path.parent().expect("holder directory");
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut tmp, &Page { scope, start, head, after, revisit })?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        std::fs::File::open(parent)?.sync_all()
    }

    fn clear(&self) -> io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => std::fs::File::open(self.path.parent().expect("holder directory"))?.sync_all(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_page_resumes_only_on_its_branch_and_funding_scope() {
        let root = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        let scope =
            Scope { genesis: id(1), points: [1, 2].map(|i| TransactionOutpoint::new(id(i), 0)), original: None, end_record: true };
        let open = || PublicScan::new(root.path());
        open().advance(scope, id(2), id(3), Some(id(4)), true).unwrap();
        assert_eq!(open().resume(scope, id(5), |a, b| Ok((a, b) == (id(3), id(5)))).unwrap(), (id(2), Some(id(4)), true));
        assert_eq!(open().resume(scope, id(6), |_, _| Ok(false)).unwrap(), (id(6), None, false));
        open().advance(scope, id(2), id(3), Some(id(4)), false).unwrap();
        assert_eq!(open().resume(Scope { end_record: false, ..scope }, id(3), |_, _| Ok(true)).unwrap(), (id(3), None, false));
        open().advance(scope, id(2), id(3), Some(id(4)), false).unwrap();
        let mut scan = open();
        scan.invalidate();
        assert_eq!(scan.resume(scope, id(3), |_, _| Ok(true)).unwrap(), (id(3), None, false));
    }
}
