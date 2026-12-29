//! A local, short-lived publication lease for an already approved recovery.
//! The name is derived independently by the daemon and the writer. No file
//! in the archive grants authority, supplies a path or clears a stop.
use super::{File, Hash64, MARKER, OWNER, Path, PathBuf, fs, invalid, io, regular, same};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Adoption {
    pub archive: PathBuf,
    pub record_sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub network: String,
    pub record: PathBuf,
    pub sha256: String,
    pub manifest: PathBuf,
    pub generation: PathBuf,
    pub generation_sha256: String,
    pub paid: Hash64,
    pub operator_digest: Hash64,
    pub adopt: Adoption,
}

#[derive(Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub struct Stamp {
    directory: bool,
    dev: u64,
    ino: u64,
    bytes: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    pub fn identity(&self) -> (u64, u64) {
        (self.dev, self.ino)
    }
}

#[cfg(unix)]
pub fn stamp(path: &Path, directory: bool) -> io::Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(path)?;
    let expected = if directory { m.is_dir() } else { m.is_file() };
    if !path.is_absolute() || !expected || (directory && path.canonicalize()? != path) {
        return Err(invalid("invalid recovered writer source"));
    }
    Ok(Stamp {
        directory,
        dev: m.dev(),
        ino: m.ino(),
        bytes: m.len(),
        modified: (m.mtime(), m.mtime_nsec()),
        changed: (m.ctime(), m.ctime_nsec()),
    })
}

#[cfg(not(unix))]
pub fn stamp(_: &Path, _: bool) -> io::Result<Stamp> {
    Err(io::ErrorKind::Unsupported.into())
}

// This is a change detector across local processes, not a substitute for
// checking any original, payment or approved pin on the native reader.
#[derive(Debug)]
pub struct Watch {
    path: PathBuf,
    originals: Vec<(PathBuf, Stamp)>,
    directories: Vec<(PathBuf, usize)>,
    unused: Vec<PathBuf>,
    observed_lease: std::sync::OnceLock<File>,
}

impl Watch {
    pub fn capture(evidence: &Path, digest: Hash64, records: &[Record]) -> io::Result<Self> {
        let last = records.last().ok_or_else(|| invalid("missing current recovery record"))?;
        let mut hash = Sha256::new();
        hash.update(b"local recovered writer v1");
        hash.update(digest.as_byte_slice());
        hash.update(borsh::to_vec(&serde_json::to_vec(records)?)?);
        let mut originals = Vec::new();
        let mut directories = Vec::new();
        let mut unused = Vec::new();
        let mut add = |path: PathBuf, directory: bool| -> io::Result<()> {
            let entry = stamp(&path, directory)?;
            hash.update(borsh::to_vec(&(path.as_os_str().as_encoded_bytes(), &entry))?);
            originals.push((path, entry));
            Ok(())
        };
        add(evidence.to_owned(), true)?;
        add(evidence.join(MARKER), false)?;
        add(evidence.join(OWNER), false)?;
        for input in records {
            let archive = &input.adopt.archive;
            if input.sha256 != input.adopt.record_sha256
                || archive == evidence
                || archive.parent() != evidence.parent()
                || archive.canonicalize()? != *archive
            {
                return Err(invalid("recovery writer archive or record pin differs"));
            }
            for source in [&input.record, &input.generation, &input.manifest] {
                add(source.clone(), false)?;
            }
            // An ordinary successor has retained the exact first issuer.
            let issuer = archive.join(RETAINED);
            match fs::symlink_metadata(&issuer) {
                Ok(_) => add(issuer, false)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => unused.push(issuer),
                Err(e) => return Err(e),
            }
            let dir = archive.join("original");
            add(dir.clone(), true)?;
            let mut entries = fs::read_dir(&dir)?.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>()?;
            directories.push((dir, entries.len()));
            entries.sort_unstable();
            for file in entries {
                add(file, false)?;
            }
        }
        let path = last.adopt.archive.join(format!("writer-v1-{}", faster_hex::hex_string(&hash.finalize())));
        let watch = Self { path, originals, directories, unused, observed_lease: Default::default() };
        watch.confirm()?;
        Ok(watch)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn confirm(&self) -> io::Result<()> {
        for path in &self.unused {
            if !matches!(fs::symlink_metadata(path), Err(e) if e.kind()==io::ErrorKind::NotFound) {
                return Err(invalid("unexpected retained issuer"));
            }
        }
        // Each expected name is pinned below. Detect additional names
        // even when a directory timestamp has coarse resolution.
        for (dir, expected) in &self.directories {
            let mut entries = fs::read_dir(dir)?;
            for _ in 0..*expected {
                entries.next().transpose()?.ok_or_else(|| invalid("missing retained writer source"))?;
            }
            if entries.next().is_some() {
                return Err(invalid("new evidence in a recovered issuer"));
            }
        }
        for (path, expected) in &self.originals {
            if stamp(path, expected.directory)? != *expected {
                return Err(invalid("recovered writer source changed"));
            }
        }
        Ok(())
    }

    pub fn confirm_lease(&self, file: &File) -> io::Result<()> {
        same(&self.path, file)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let stat = file.metadata()?;
            if stat.is_file() && stat.nlink() == 1 && stat.len() == 0 {
                return Ok(());
            }
        }
        Err(invalid("unexpected recovered writer lease"))
    }

    pub(super) fn check(&self) -> io::Result<()> {
        self.confirm()?;
        let lease = regular(&self.path)?;
        self.confirm_lease(&lease)?;
        match lease.try_lock_shared().map_err(io::Error::from) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let observed = self.observed_lease.get_or_init(|| lease);
                self.confirm_lease(observed)
            }
            _ => Err(invalid("recovered publication lease is not live")),
        }
    }
}

pub const RETAINED: &str = "recovered-issuer-v1";

#[cfg(all(test, unix))]
mod tests {
    use super::super::super::{Issuer, Release, acquire, tests::fixture};
    use super::super::Reader;
    use super::*;

    fn record(root: &Path, name: &str) -> Record {
        let m = fixture();
        let archive = root.join(name);
        let old = archive.join("original");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("stopped-v1"), m.genesis.as_byte_slice()).unwrap();
        fs::write(old.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        fs::write(old.join("conflicting-manifest-a"), b"pair").unwrap();
        fs::write(archive.join(RETAINED), borsh::to_vec(&m).unwrap()).unwrap();
        let input = |kind: &str| {
            let path = root.join(format!("{name}-{kind}"));
            fs::write(&path, kind.as_bytes()).unwrap();
            path
        };
        let pin = name.repeat(64);
        Record {
            network: m.network.to_string(),
            record: input("record"),
            manifest: input("manifest"),
            generation: input("generation"),
            sha256: pin.clone(),
            generation_sha256: "c".repeat(64),
            paid: m.block,
            operator_digest: m.digest().unwrap(),
            adopt: Adoption { archive, record_sha256: pin },
        }
    }

    #[test]
    fn recovered_writers_check_every_original_even_before_the_next_daemon_poll() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("live");
        fs::create_dir(&active).unwrap();
        let m = fixture();
        let release =
            Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() };
        fs::write(active.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        fs::write(active.join(MARKER), m.genesis.as_byte_slice()).unwrap();
        let records = [record(&root, "a"), record(&root, "b")];
        let observe = |records: &[Record]| Watch::capture(&active, release.digest, records).unwrap();
        let attach = |records: &[Record]| {
            let mut reader = Reader::open(active.clone(), release, m.roots.policy).unwrap();
            if !records.is_empty() {
                reader.recovery = Some(observe(records));
            }
            Issuer::Companion(reader)
        };
        let permit = |issuer: &Issuer| acquire(Some(issuer), Some(m.genesis), &[release]);
        let watch = observe(&records);
        let owner = regular(&active.join(OWNER)).unwrap();
        owner.try_lock_shared().unwrap();
        let lease = File::create_new(watch.path()).unwrap();
        let stale = attach(&records);
        assert!(permit(&stale).is_err());
        lease.try_lock().unwrap();
        assert!(permit(&stale).is_err());
        assert!(permit(&attach(&[])).is_err());
        assert!(permit(&attach(&records[1..])).is_err());
        let mut other: Vec<Record> = serde_json::from_slice(&serde_json::to_vec(&records).unwrap()).unwrap();
        assert_eq!(observe(&other).path(), watch.path());
        other[0].paid = Hash64::default();
        assert!(permit(&attach(&other)).is_err());
        let signer = attach(&records);
        let payment = attach(&records);
        let held = permit(&signer).unwrap().unwrap();
        let marker = File::open(active.join(MARKER)).unwrap();
        assert!(marker.try_lock().is_err());
        drop(held);
        drop(permit(&payment).unwrap().unwrap());
        // Replace an earlier record by the same bytes. A restarted helper
        // must also fail: the daemon did not lease its new observation.
        let source = &records[0].record;
        fs::rename(source, root.join("saved")).unwrap();
        fs::write(source, b"record").unwrap();
        assert!(watch.confirm().is_err());
        assert!(permit(&signer).is_err());
        assert!(permit(&payment).is_err());
        assert_ne!(watch.path(), observe(&records).path());
        assert!(permit(&attach(&records)).is_err());
        drop(lease);
        marker.try_lock().unwrap();
    }

    #[test]
    fn extra_cause_and_replaced_lease_stop_both_sides_of_custody() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("live");
        fs::create_dir(&active).unwrap();
        fs::write(active.join(OWNER), b"issuer").unwrap();
        fs::write(active.join(MARKER), b"marker").unwrap();
        let records = [record(&root, "a")];
        let watch = Watch::capture(&active, fixture().digest().unwrap(), &records).unwrap();
        let lease = File::create_new(watch.path()).unwrap();
        lease.try_lock().unwrap();
        watch.check().unwrap();
        fs::rename(watch.path(), root.join("orphaned")).unwrap();
        fs::write(watch.path(), b"").unwrap();
        assert!(watch.confirm_lease(&lease).is_err());
        let replacement = File::open(watch.path()).unwrap();
        replacement.try_lock().unwrap();
        assert!(watch.check().is_err());
        fs::write(records[0].adopt.archive.join("original/notice-new"), b"notice").unwrap();
        assert!(watch.confirm().is_err());
        let changed = Watch::capture(&active, fixture().digest().unwrap(), &records).unwrap();
        assert_ne!(watch.path(), changed.path());
        assert!(changed.check().is_err());
    }
}
