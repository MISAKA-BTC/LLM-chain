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
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

pub struct StagingArchive {
    manifest: ProviderArchiveV1,
    selected: PathBuf,
    staging: PathBuf,
    _lease: File,
    // Shared with managed archive GC, and retained across a staging rename.
    generation: File,
}

fn directory(path: &Path) -> io::Result<File> {
    File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(invalid("non-directory provider generation")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn exclusive(path: &Path) -> io::Result<File> {
    let file = directory(path)?;
    // SAFETY: the file owns the descriptor for the lifetime of the lock.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

impl StagingArchive {
    /// The caller first authenticates the registration owner and selected
    /// Original. The root belongs exclusively to this provider's archive service.
    pub fn open(root: &Path, manifest: ProviderArchiveV1, work: &HistoryWork) -> io::Result<Self> {
        manifest.check_sizes(work)?;
        let claim = root.join(manifest.claim.to_string());
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(&claim)?;
        let lease = exclusive(&claim)?;
        File::open(root)?.sync_all()?;
        let selected = claim.join(manifest.original_block.to_string());
        let staging = claim.join(format!(".staging-{}", manifest.original_block));
        let published = exists(&selected)?;
        if published && exists(&staging)? {
            return Err(invalid("conflicting selected and staged provider generations"));
        }
        if !published {
            builder.create(&staging)?;
        }
        let generation = exclusive(if published { &selected } else { &staging })?;
        let store = Self { manifest, selected, staging, _lease: lease, generation };
        store.available()?;
        if published {
            store.recover_missing()?;
        } else {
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

    fn available(&self) -> io::Result<()> {
        for path in [&self.selected, &self.staging] {
            super::super::payload_retirement::require_available(path, self.manifest.claim)?;
        }
        Ok(())
    }

    fn pinned(&self, path: &Path) -> io::Result<()> {
        let expected = self.generation.metadata()?;
        let actual = path.symlink_metadata()?;
        if !actual.is_dir() || (expected.dev(), expected.ino()) != (actual.dev(), actual.ino()) {
            return Err(invalid("provider generation replaced during transfer"));
        }
        self.available()
    }

    /// Only a standalone, originally promoted upload can return to staging.
    /// Leave unrelated duties, managed inventories and shared files in place.
    /// Never overwrite conflicting bytes to turn an invalid archive into a match.
    fn recover_missing(&self) -> io::Result<()> {
        self.pinned(&self.selected)?;
        self.check_manifest(&self.selected)?;
        let journal = format!("original-{}.jsonl", self.manifest.claim);
        let tiles = format!("original-{}.tiles", self.manifest.claim);
        let mut missing = false;
        for (name, file) in [(&journal, Some(&self.manifest.journal)), (&tiles, self.manifest.tiles.as_ref())] {
            let Some(file) = file else { continue };
            match self.selected.join(name).symlink_metadata() {
                Ok(meta) if meta.is_file() && meta.len() == file.bytes => (),
                Ok(_) => return Err(invalid("conflicting published provider extent")),
                Err(err) if err.kind() == io::ErrorKind::NotFound => missing = true,
                Err(err) => return Err(err),
            }
        }
        if !missing {
            return Ok(());
        }
        for entry in std::fs::read_dir(&self.selected)? {
            let entry = entry?;
            let name = entry.file_name();
            let meta = entry.metadata()?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(invalid("managed or shared provider generation requires explicit restore"));
            }
            if name == "manifest.json" {
                continue;
            }
            let file = if name == journal.as_str() {
                Some(&self.manifest.journal)
            } else if name == tiles.as_str() {
                self.manifest.tiles.as_ref()
            } else {
                None
            };
            let file = file.ok_or_else(|| invalid("unexpected provider object prevents automatic restore"))?;
            super::verify_file(&self.selected, name.to_string_lossy().into_owned(), file, file.bytes)?;
        }
        self.pinned(&self.selected)?;
        if exists(&self.staging)? {
            return Err(invalid("provider repair already staged"));
        }
        std::fs::rename(&self.selected, &self.staging)?;
        self._lease.sync_all()
    }

    /// Reopening a directory is not evidence of possession. Validate the
    /// journal, tiles and selected commitments before repeating a complete ACK.
    pub(super) fn initial_receipt(&self, session: ArchiveSession, work: &HistoryWork) -> io::Result<ArchiveReceipt> {
        let receipt = self.receipt(session)?;
        if receipt.complete {
            self.manifest.validate(&self.selected, receipt.session.chain, work)?;
            self.check_manifest(&self.selected)?;
            self.pinned(&self.selected)?;
        }
        Ok(receipt)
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
        if session.archive != self.manifest.commitment() || session.nonce == [0; 32] {
            return Err(invalid("provider receipt differs from archive session"));
        }
        let complete = exists(&self.selected)?;
        self.pinned(if complete { &self.selected } else { &self.staging })?;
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
        self.pinned(&self.staging)?;
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path(chunk.part))?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() < chunk.offset {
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
        if exists(&self.selected)? {
            self.pinned(&self.selected)?;
            self.check_manifest(&self.selected)?;
            self.manifest.validate(&self.selected, chain, work)?;
            still_selected()?;
            return self.pinned(&self.selected);
        }
        self.pinned(&self.staging)?;
        self.check_manifest(&self.staging)?;
        self.manifest.validate(&self.staging, chain, work)?;
        still_selected()?;
        self.pinned(&self.staging)?;
        if exists(&self.selected)? {
            return Err(invalid("provider destination already exists"));
        }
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

    fn missing_tiles(root: &Path) -> StagingArchive {
        let selected = root.join("published");
        std::fs::create_dir(&selected).unwrap();
        let h = Hash64::from_u64_word;
        let claim = h(3);
        let name = format!("original-{claim}.jsonl");
        std::fs::write(selected.join(&name), b"retained").unwrap();
        let journal = super::super::exchange::local_file(&selected, name, 8).unwrap();
        let manifest = ProviderArchiveV1 {
            genesis: h(1),
            close: h(2),
            slot: 7,
            claim,
            original_block: h(4),
            journal,
            tiles: Some(ArchiveFile { bytes: 9, digest: h(8) }),
        };
        std::fs::write(selected.join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        let generation = exclusive(&selected).unwrap();
        StagingArchive { manifest, selected, staging: root.join("pending"), _lease: exclusive(root).unwrap(), generation }
    }

    #[test]
    fn provider_reopen_keeps_verified_prefix_and_requests_missing_tiles() {
        let base = tempfile::tempdir().unwrap();
        let store = missing_tiles(base.path());
        let session = ArchiveSession::new(Hash64::from_u64_word(1), &store.manifest, [7; 32]).unwrap();
        assert!(exclusive(&store.selected).is_err());
        store.recover_missing().unwrap();
        assert!(!store.selected.exists());
        let receipt = store.receipt(session.clone()).unwrap();
        assert!(!receipt.complete);
        assert_eq!((receipt.journal_offset, receipt.tiles_offset), (8, 0));
        let mut other = session;
        other.archive = Hash64::from_u64_word(9);
        assert!(store.receipt(other).is_err());
    }

    #[test]
    fn provider_reopen_refuses_changed_sibling_shared_copy_and_retirement_fence() {
        let base = tempfile::tempdir().unwrap();
        let store = missing_tiles(base.path());
        let path = store.selected.join(format!("original-{}.jsonl", store.manifest.claim));
        let alias = base.path().join("other-owner");
        std::fs::hard_link(&path, &alias).unwrap();
        assert!(store.recover_missing().is_err());
        std::fs::remove_file(alias).unwrap();
        std::fs::write(&path, b"modified").unwrap();
        assert!(store.recover_missing().is_err());
        std::fs::write(&path, b"retained").unwrap();
        let marker = super::super::super::payload_retirement::filename(store.manifest.claim);
        std::fs::write(store.selected.join(marker), b"interrupted").unwrap();
        assert!(store.recover_missing().is_err());
        assert!(!store.staging.exists());
        assert_eq!(std::fs::read(path).unwrap(), b"retained");
    }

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
            generation: File::open(directory.path()).unwrap(),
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
