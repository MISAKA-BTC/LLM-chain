//! One durable, crash-resumable staged transfer per selected Original.
use super::{
    ProviderArchiveV1, invalid,
    transport::{ArchiveChunk, ArchivePart, ArchiveReceipt, ArchiveSession, CHUNK_BYTES},
};
use kaspa_consensus_core::{Hash64, palw_tb1::qf1_terminal_carrier::HistoryWork};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

pub struct StagingArchive {
    manifest: ProviderArchiveV1,
    selected: PathBuf,
    staging: PathBuf,
    _lease: File,
}

impl StagingArchive {
    /// The caller first authenticates the registration owner and selected
    /// Original. The root belongs exclusively to this provider's archive service.
    pub fn open(root: &Path, manifest: ProviderArchiveV1, work: &HistoryWork) -> io::Result<Self> {
        manifest.check_sizes(work)?;
        let claim = root.join(manifest.claim.to_string());
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(&claim)?;
        let lease = File::open(&claim)?;
        // SAFETY: the live file owns this descriptor for the whole transfer.
        if unsafe { libc::flock(lease.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let selected = claim.join(manifest.original_block.to_string());
        let staging = claim.join(format!(".staging-{}", manifest.original_block));
        super::super::payload_retirement::require_available(&selected,manifest.claim)?;
        super::super::payload_retirement::require_available(&staging,manifest.claim)?;
        let store = Self {
            manifest,
            selected,
            staging,
            _lease: lease,
        };
        if store.selected.is_dir() {
            store.check_manifest(&store.selected)?;
        } else {
            builder.create(&store.staging)?;
            let path = store.staging.join("manifest.json");
            if path.try_exists()? {
                store.check_manifest(&store.staging)?;
            } else {
                let mut file = tempfile::NamedTempFile::new_in(&store.staging)?;
                serde_json::to_writer(file.as_file_mut(), &store.manifest)?;
                file.as_file().sync_all()?;
                file.persist_noclobber(path).map_err(|e| e.error)?;
                File::open(&store.staging)?.sync_all()?;
                File::open(&claim)?.sync_all()?;
            }
        }
        Ok(store)
    }

    fn check_manifest(&self, directory: &Path) -> io::Result<()> {
        let file = super::super::open(directory, "manifest.json".into())?;
        if !file.metadata()?.is_file() {
            return Err(invalid("invalid provider manifest file"));
        }
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096
            || serde_json::from_slice::<ProviderArchiveV1>(&bytes)? != self.manifest
        {
            return Err(invalid(
                "different archive already reserved for selected Original",
            ));
        }
        Ok(())
    }

    pub fn receipt(&self, session: ArchiveSession) -> io::Result<ArchiveReceipt> {
        let complete = self.selected.is_dir();
        let journal = self.manifest.journal.bytes;
        let tiles = self.manifest.tiles.as_ref().map_or(0, |file| file.bytes);
        Ok(ArchiveReceipt {
            session,
            journal_offset: if complete {
                journal
            } else {
                self.offset(ArchivePart::Journal, journal)?
            },
            tiles_offset: if complete {
                tiles
            } else {
                self.offset(ArchivePart::Tiles, tiles)?
            },
            complete,
        })
    }

    pub fn accept(&self, session: &ArchiveSession, chunk: ArchiveChunk) -> io::Result<()> {
        let end = chunk.check_bounds(session, &self.manifest)?;
        if self.selected.is_dir() {
            return Err(invalid("archive already committed"));
        }
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path(chunk.part))?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() < chunk.offset {
            return Err(invalid("archive offset skips a missing prefix"));
        }
        // A disconnect may leave a partial write. Reusing it is safe only if
        // it exactly matches the signed chunk now being retried.
        let recorded =
            usize::try_from(meta.len().min(end) - chunk.offset).map_err(io::Error::other)?;
        file.seek(SeekFrom::Start(chunk.offset))?;
        let mut prior = vec![0; recorded];
        file.read_exact(&mut prior)?;
        if prior != chunk.bytes[..recorded] {
            return Err(invalid("retry conflicts with existing archive bytes"));
        }
        file.write_all(&chunk.bytes[recorded..])?;
        file.sync_all()?;
        File::open(&self.staging)?.sync_all()
    }

    /// Check before atomic promotion using fresh selected authority supplied by
    /// the receiver. Only this method makes the directory visible to PANEL.
    pub fn finish(
        &self,
        chain: Hash64,
        work: &HistoryWork,
        still_selected: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        super::super::payload_retirement::require_available(&self.selected,self.manifest.claim)?;
        super::super::payload_retirement::require_available(&self.staging,self.manifest.claim)?;
        if self.selected.is_dir() {
            return still_selected();
        }
        self.manifest.validate(&self.staging, chain, work)?;
        still_selected()?;
        std::fs::rename(&self.staging, &self.selected)?;
        self._lease.sync_all()
    }

    fn path(&self, part: ArchivePart) -> PathBuf {
        let extension = match part {
            ArchivePart::Journal => "jsonl",
            ArchivePart::Tiles => "tiles",
        };
        self.staging
            .join(format!("original-{}.{extension}", self.manifest.claim))
    }

    fn offset(&self, part: ArchivePart, maximum: u64) -> io::Result<u64> {
        let meta = match self.path(part).symlink_metadata() {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let len = meta.len();
        if !meta.is_file() || len > maximum {
            return Err(invalid("staged archive prefix is corrupt"));
        }
        if len == maximum {
            return Ok(len);
        }
        Ok(len - (len % CHUNK_BYTES as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::super::ArchiveFile;
    use super::*;

    #[test]
    fn interrupted_chunk_reuses_matching_prefix_and_rejects_a_conflict() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = ProviderArchiveV1 {
            genesis: Hash64::from_u64_word(1),
            close: Hash64::from_u64_word(2),
            slot: 3,
            claim: Hash64::from_u64_word(4),
            original_block: Hash64::from_u64_word(5),
            journal: ArchiveFile {
                bytes: 8,
                digest: Hash64::from_u64_word(6),
            },
            tiles: None,
        };
        let store = StagingArchive {
            manifest: manifest.clone(),
            selected: directory.path().join("selected"),
            staging: directory.path().to_path_buf(),
            _lease: File::open(directory.path()).unwrap(),
        };
        let part = ArchivePart::Journal;
        std::fs::write(store.path(part), b"abc").unwrap();
        let session = ArchiveSession::new(Hash64::from_u64_word(7), &manifest, [8; 32]).unwrap();
        assert_eq!(store.receipt(session.clone()).unwrap().journal_offset, 0);
        let chunk = |bytes: &[u8]| ArchiveChunk {
            session: session.clone(),
            part,
            offset: 0,
            bytes: bytes.to_vec(),
        };
        assert!(store.accept(&session, chunk(b"baddefgh")).is_err());
        assert_eq!(std::fs::read(store.path(part)).unwrap(), b"abc");
        store.accept(&session, chunk(b"abcdefgh")).unwrap();
        assert_eq!(store.receipt(session.clone()).unwrap().journal_offset, 8);
        store.accept(&session, chunk(b"abcdefgh")).unwrap();
        assert_eq!(std::fs::read(store.path(part)).unwrap(), b"abcdefgh");
        assert!(!store.receipt(session).unwrap().complete);
    }
}
