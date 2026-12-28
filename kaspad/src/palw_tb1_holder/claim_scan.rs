//! Persistent scan offsets only. No cached decision, signature, resource credit
//! or terminal state can be restored from this file. Every poll reads the DAG.
use super::successor_exchange::funding::bounded_packet;
use kaspa_consensus_core::{Hash64, api::ConsensusApi};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Offset {
    scope: Hash64,
    head: Hash64,
    after: Hash64,
}

#[derive(Clone, Copy)]
pub(super) enum Lane {
    Owner,
    Review,
    Panel,
    Supply,
    Fault,
    Final,
    Job,
    Archive,
    Collector,
    Credit,
    ExecClose,
    Award,
}

impl Lane {
    fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Review => "review",
            Self::Panel => "panel",
            Self::Supply => "supply",
            Self::Fault => "fault",
            Self::Final => "final",
            Self::Job => "job",
            Self::Archive => "archive",
            Self::Collector => "collector",
            Self::Credit => "credit",
            Self::Award => "award",
            Self::ExecClose => "exec-close",
        }
    }
    fn file(self) -> String {
        format!("claim-scan-{}-v1.cursor", self.name())
    }

    pub(super) fn resume(self, root: &Path, scope: Hash64, native: &dyn ConsensusApi, tip: Hash64) -> io::Result<Option<Hash64>> {
        self.load(root, scope, tip, |a, b| native.is_chain_ancestor_of(a, b).unwrap_or(false))
    }
    fn load(
        self,
        root: &Path,
        scope: Hash64,
        tip: Hash64,
        ancestor: impl FnOnce(Hash64, Hash64) -> bool,
    ) -> io::Result<Option<Hash64>> {
        let Some(bytes) = bounded_packet(&root.join(self.file()), 1024)? else { return Ok(None) };
        let Ok(offset) = serde_json::from_slice::<Offset>(&bytes) else { return Ok(None) };
        Ok((offset.scope == scope && (offset.head == tip || ancestor(offset.head, tip))).then_some(offset.after))
    }
    pub(super) fn save(self, root: &Path, scope: Hash64, head: Hash64, after: Option<Hash64>) -> io::Result<()> {
        let path = root.join(self.file());
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidData.into()),
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if after.is_none() {
                    return Ok(());
                }
            }
            Err(e) => return Err(e),
        }
        if let Some(after) = after {
            let mut file = tempfile::NamedTempFile::new_in(root)?;
            serde_json::to_writer(&mut file, &Offset { scope, head, after })?;
            file.as_file().sync_all()?;
            file.persist(path).map_err(|e| e.error)?;
        } else {
            std::fs::remove_file(path)?;
        }
        std::fs::File::open(root)?.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_rechecks_scope_and_ancestry_and_wraps_independently() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let h = Hash64::from_u64_word;
        let load = |lane: Lane, scope, tip| lane.load(root, scope, tip, |a, b| a == h(2) && b == h(3)).unwrap();
        Lane::Final.save(root, h(1), h(2), Some(h(4))).unwrap();
        Lane::Supply.save(root, h(1), h(2), Some(h(5))).unwrap();
        Lane::Job.save(root, h(1), h(2), Some(h(6))).unwrap();
        Lane::ExecClose.save(root, h(1), h(2), Some(h(7))).unwrap();
        assert_eq!(load(Lane::ExecClose, h(1), h(3)), Some(h(7)));
        assert_eq!(load(Lane::ExecClose, h(1), h(9)), None);
        assert_eq!(load(Lane::ExecClose, h(8), h(2)), None);
        Lane::ExecClose.save(root, h(1), h(2), None).unwrap();
        assert_eq!(load(Lane::Job, h(1), h(3)), Some(h(6)));
        assert_eq!(load(Lane::Final, h(1), h(2)), Some(h(4)));
        assert_eq!(load(Lane::Final, h(1), h(3)), Some(h(4)));
        assert_eq!(load(Lane::Final, h(6), h(3)), None);
        assert_eq!(load(Lane::Final, h(1), h(7)), None);
        Lane::Final.save(root, h(1), h(2), None).unwrap();
        assert_eq!(load(Lane::Final, h(1), h(2)), None);
        assert_eq!(load(Lane::Supply, h(1), h(2)), Some(h(5)));
    }
}
