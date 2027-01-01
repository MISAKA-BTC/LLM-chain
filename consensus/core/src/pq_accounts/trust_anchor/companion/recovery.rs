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
    archives: Vec<(PathBuf, File)>,
    originals: Vec<(PathBuf, Stamp)>,
    directories: Vec<(PathBuf, usize)>,
    unused: Vec<PathBuf>,
    observed_lease: std::sync::OnceLock<File>,
}

impl Watch {
    /// Both the verified publisher and each freshly attached writer must
    /// derive the lease from the same complete, ordered lineage. This is
    /// only a local consistency check. The daemon still verifies approvals,
    /// native history and payments before it can issue a live lease.
    pub fn for_writer(evidence: &Path, release: super::Release, records: &[Record]) -> io::Result<Self> {
        use super::super::Decision;
        use crate::config::gc2_input::parse_pin;
        use std::{collections::BTreeSet, io::Read};
        let watch = Self::capture(evidence, release.digest, records)?;
        let read = |path: &Path| super::read_manifest(&regular(path)?);
        let mut marker = Vec::new();
        regular(&evidence.join(MARKER))?.take(65).read_to_end(&mut marker)?;
        if marker != release.genesis.as_byte_slice() {
            return Err(invalid("recovered issuer marker differs from the active genesis"));
        }
        let mut publisher = regular(&evidence.join(OWNER))?;
        let mut terminal = super::read_manifest(&publisher)?;
        terminal.check_pins(release, release.digest)?;
        let mut pins = BTreeSet::new();
        let mut archives = BTreeSet::new();
        for record in records.iter().rev() {
            let archive = &record.adopt.archive;
            parse_pin(&record.generation, &record.generation_sha256)?;
            if !pins.insert(parse_pin(&record.record, &record.sha256)?)
                || !archives.insert(archive)
                || record.network != release.network.to_string()
                || record.paid == Hash64::default()
            {
                return Err(invalid("missing or repeated recovery writer input"));
            }
            let original = archive.join("original");
            let predecessor = regular(&original.join(OWNER))?;
            let stopped = super::read_manifest(&predecessor)?;
            let target = read(&record.manifest)?;
            let mut genesis = Vec::new();
            regular(&original.join("stopped-v1"))?.take(65).read_to_end(&mut genesis)?;
            if genesis != release.genesis.as_byte_slice()
                || !matches!(fs::symlink_metadata(original.join(MARKER)), Err(e) if e.kind()==io::ErrorKind::NotFound)
                || target.network != release.network
                || target.genesis != release.genesis
                || [stopped.params, target.params] != [release.params; 2]
                || target.digest()? != record.operator_digest
                || target.transition(Some(&stopped))? != Decision::Update
                || terminal.generation < target.generation
                || terminal.generation == target.generation && terminal != target
            {
                return Err(invalid("recovered writer does not match its stopped predecessor or terminal issuer"));
            }
            // Ordinary updates can intervene between two recoveries. The
            // first corrected issuer is then retained under its own name.
            let retained = archive.join(RETAINED);
            if terminal == target {
                // A pre-commit interruption may leave a second name, but
                // it must still identify this very same first issuer.
                if retained.try_exists()? {
                    same(&retained, &publisher)?;
                }
            } else {
                if read(&retained)? != target {
                    return Err(invalid("missing first corrected writer after normal update"));
                }
                // Inspect the actual edge when the corrected issuer is
                // the immediate predecessor. For a longer interval only
                // the publisher can walk the management history. Reject
                // contradictory endpoints before probing its live lease.
                if target.generation.checked_add(1) == Some(terminal.generation) {
                    if terminal.transition(Some(&target))? != Decision::Update {
                        return Err(invalid("unexpected recovered writer transition"));
                    }
                } else {
                    if terminal.previous == Hash64::default() || terminal.previous == target.digest()? {
                        return Err(invalid("missing intermediate recovered writer generation"));
                    }
                    terminal.check_protected_point(&target)?;
                }
            }
            publisher = predecessor;
            terminal = stopped;
        }
        watch.confirm()?;
        Ok(watch)
    }

    fn capture(evidence: &Path, digest: Hash64, records: &[Record]) -> io::Result<Self> {
        let last = records.last().ok_or_else(|| invalid("missing current recovery record"))?;
        let mut hash = Sha256::new();
        hash.update(b"local recovered writer v1");
        hash.update(digest.as_byte_slice());
        hash.update(borsh::to_vec(&serde_json::to_vec(records)?)?);
        let mut archives = Vec::new();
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
        // A stop can arrive between native replay and lease publication.
        // A scan of the active directory also detects a pre-existing extra
        // name, which sampling its timestamps alone cannot distinguish.
        directories.push((evidence.to_owned(), 2));
        for input in records {
            let archive = &input.adopt.archive;
            if input.sha256 != input.adopt.record_sha256
                || archive == evidence
                || archive.parent() != evidence.parent()
                || archive.canonicalize()? != *archive
            {
                return Err(invalid("recovery writer archive or record pin differs"));
            }
            // Publishing creates an empty lease in the current archive.
            // Pin the directory independently of its mutable timestamps.
            let directory = File::open(archive)?;
            same(archive, &directory)?;
            archives.push((archive.clone(), directory));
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
        let watch = Self { path, archives, originals, directories, unused, observed_lease: Default::default() };
        watch.confirm()?;
        Ok(watch)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn contains(&self, path: &Path) -> bool {
        self.archives.iter().any(|(archive, _)| path.starts_with(archive))
    }

    fn confirm_archives(&self) -> io::Result<()> {
        for (path, directory) in &self.archives {
            if path.canonicalize()? != *path {
                return Err(invalid("recovered writer archive path changed"));
            }
            same(path, directory)?;
        }
        Ok(())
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
        self.confirm_archives()
    }

    pub fn confirm_lease(&self, file: &File) -> io::Result<()> {
        self.confirm_archives()?;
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

    #[cfg(test)]
    fn check(&self) -> io::Result<()> {
        self.confirm()?;
        self.check_lease()
    }

    pub(super) fn check_lease(&self) -> io::Result<()> {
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
    fn fresh_writer_checks_each_corrected_generation_across_normal_updates_and_restops() {
        use super::super::ManifestV1;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("live");
        fs::create_dir(&active).unwrap();
        let next = |old: ManifestV1| ManifestV1 { generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
        let first = fixture();
        let corrected = next(first);
        let stopped = next(corrected);
        let current = ManifestV1 { verifier: stopped.verifier + 1, ..next(stopped) };
        let release = Release {
            network: current.network,
            genesis: current.genesis,
            params: current.params,
            verifier: current.verifier,
            digest: current.digest().unwrap(),
        };
        let write = |path: &Path, m: ManifestV1| fs::write(path, borsh::to_vec(&m).unwrap()).unwrap();
        fs::write(active.join(MARKER), current.genesis.as_byte_slice()).unwrap();
        write(&active.join(OWNER), current);
        let mut records = [record(&root, "a"), record(&root, "b")];
        write(&records[0].manifest, corrected);
        write(&records[0].adopt.archive.join(RETAINED), corrected);
        records[0].operator_digest = corrected.digest().unwrap();
        write(&records[1].adopt.archive.join("original").join(OWNER), stopped);
        write(&records[1].manifest, current);
        fs::remove_file(records[1].adopt.archive.join(RETAINED)).unwrap();
        records[1].operator_digest = release.digest;
        let observe = |rows: &[Record]| Watch::for_writer(&active, release, rows);
        let watch = observe(&records).unwrap();
        assert!(watch.check().is_err());
        let pending = records[1].adopt.archive.join(RETAINED);
        write(&pending, current);
        assert!(observe(&records).is_err());
        fs::remove_file(&pending).unwrap();
        fs::hard_link(active.join(OWNER), &pending).unwrap();
        assert!(observe(&records).is_ok());
        fs::remove_file(&pending).unwrap();
        records.swap(0, 1);
        assert!(observe(&records).is_err());
        records.swap(0, 1);
        records[0].operator_digest = release.digest;
        assert!(observe(&records).is_err());
        records[0].operator_digest = corrected.digest().unwrap();
        let retained = records[0].adopt.archive.join(RETAINED);
        write(&retained, stopped);
        assert!(observe(&records).is_err());
        write(&retained, corrected);
        let marker = records[0].adopt.archive.join("original/stopped-v1");
        fs::write(&marker, current.block.as_byte_slice()).unwrap();
        assert!(observe(&records).is_err());
        fs::write(&marker, current.genesis.as_byte_slice()).unwrap();
        let watch = observe(&records).unwrap();
        let owner = regular(&active.join(OWNER)).unwrap();
        owner.try_lock_shared().unwrap();
        let lease = File::create_new(watch.path()).unwrap();
        lease.try_lock().unwrap();
        let mut reader = Reader::open(active.clone(), release, current.roots.policy).unwrap();
        reader.recovery = Some(observe(&records).unwrap());
        drop(reader.check_against(&[release]).unwrap());
        fs::write(marker, b"missing").unwrap();
        assert!(reader.check_against(&[release]).is_err());
    }

    #[test]
    fn recovered_writer_checks_the_normal_successor_and_later_protected_endpoints() {
        use super::super::ManifestV1;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("live");
        fs::create_dir(&active).unwrap();
        let next = |old: ManifestV1| ManifestV1 { generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
        let corrected = next(fixture());
        let mut row = record(&root, "a");
        row.operator_digest = corrected.digest().unwrap();
        let raw = borsh::to_vec(&corrected).unwrap();
        fs::write(&row.manifest, &raw).unwrap();
        fs::write(row.adopt.archive.join(RETAINED), &raw).unwrap();
        fs::write(active.join(MARKER), corrected.genesis.as_byte_slice()).unwrap();
        let records = [row];
        let observe = |terminal: ManifestV1| {
            fs::write(active.join(OWNER), borsh::to_vec(&terminal).unwrap()).unwrap();
            let pin = Release {
                network: terminal.network,
                genesis: terminal.genesis,
                params: terminal.params,
                verifier: terminal.verifier,
                digest: terminal.digest().unwrap(),
            };
            Watch::for_writer(&active, pin, &records)
        };
        let ordinary = next(corrected);
        assert!(observe(ordinary).is_ok());
        assert!(observe(ManifestV1 { previous: corrected.previous, ..ordinary }).is_err());
        let later = next(ordinary);
        assert!(observe(later).is_ok());
        for bad in [
            ManifestV1 { previous: Hash64::default(), ..later },
            ManifestV1 { previous: corrected.digest().unwrap(), ..later },
            ManifestV1 { position: corrected.position - 1, ..later },
            ManifestV1 { block: Hash64::from_u64_word(80), ..later },
            ManifestV1 { issued_ms: corrected.issued_ms - 1, ..later },
            ManifestV1 { rate_clock_ms: corrected.rate_clock_ms - 1, ..later },
            ManifestV1 { daa: corrected.daa - 1, ..later },
        ] {
            assert!(observe(bad).is_err());
        }
        let advanced = ManifestV1 {
            position: later.position + 1,
            block: Hash64::from_u64_word(80),
            rate_clock_ms: later.rate_clock_ms + 1,
            ..later
        };
        assert!(observe(advanced).is_ok());
    }

    #[test]
    fn live_lease_cannot_complete_a_writer_review_after_replacing_the_pinned_generation() {
        use super::super::ManifestV1;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let active = root.join("active");
        fs::create_dir(&active).unwrap();
        let previous = fixture();
        let current = ManifestV1 { generation: previous.generation + 1, previous: previous.digest().unwrap(), ..previous };
        let release = Release {
            network: current.network,
            genesis: current.genesis,
            params: current.params,
            verifier: current.verifier,
            digest: current.digest().unwrap(),
        };
        let mut retained = record(&root, "a");
        retained.operator_digest = release.digest;
        fs::remove_file(retained.adopt.archive.join(RETAINED)).unwrap();
        fs::write(&retained.manifest, borsh::to_vec(&current).unwrap()).unwrap();
        fs::write(active.join(OWNER), borsh::to_vec(&current).unwrap()).unwrap();
        fs::write(active.join(MARKER), current.genesis.as_byte_slice()).unwrap();
        let rows = [retained];
        let watch = || Watch::for_writer(&active, release, &rows).unwrap();
        let publisher = regular(&active.join(OWNER)).unwrap();
        publisher.try_lock_shared().unwrap();
        let daemon = watch();
        let lease = File::create_new(daemon.path()).unwrap();
        lease.try_lock().unwrap();
        let mut reader = Reader::open(active.clone(), release, current.roots.policy).unwrap();
        reader.recovery = Some(watch());
        drop(reader.check_against(&[release]).unwrap());
        let (marker, owner) = reader.review().unwrap();
        let generation = &rows[0].generation;
        fs::rename(generation, root.join("retained-generation")).unwrap();
        fs::write(generation, b"generation").unwrap();
        daemon.confirm_lease(&lease).unwrap();
        assert!(reader.finish(marker, owner).is_err());
        assert!(reader.check_against(&[release]).is_err());
    }

    #[test]
    fn stopped_signer_and_payment_bindings_require_fresh_readers_and_the_same_recovered_lease() {
        use super::super::{BINDING, Binding, BindingMode, ManifestV1};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("live");
        let prior = fixture();
        let current = ManifestV1 { generation: prior.generation + 1, previous: prior.digest().unwrap(), ..prior };
        let release = |m: ManifestV1| Release {
            network: m.network,
            genesis: m.genesis,
            params: m.params,
            verifier: m.verifier,
            digest: m.digest().unwrap(),
        };
        let write = |m: ManifestV1| {
            fs::create_dir(&active).unwrap();
            fs::write(active.join(MARKER), m.genesis.as_byte_slice()).unwrap();
            fs::write(active.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        };
        let states = [root.join("signer"), root.join("payment")];
        let binding = borsh::to_vec(&(prior.network, prior.genesis, active.as_os_str().as_encoded_bytes())).unwrap();
        let bind = |state: &Path, m: ManifestV1, mode, watch| {
            let mut reader = Reader::open(active.clone(), release(m), m.roots.policy).unwrap();
            reader.recovery = watch;
            reader.binding = Some(Binding::open(state, &reader, mode, binding.clone()).unwrap());
            Issuer::Companion(reader)
        };
        let permit = |writer: &Issuer, m: ManifestV1| acquire(Some(writer), Some(m.genesis), &[release(m)]);
        write(prior);
        let first = regular(&active.join(OWNER)).unwrap();
        first.try_lock().unwrap();
        let old = states.each_ref().map(|s| bind(s, prior, BindingMode::Initialize, None));
        let originals = states.each_ref().map(|s| regular(&s.join(BINDING)).unwrap());
        for writer in &old {
            drop(permit(writer, prior).unwrap().unwrap());
        }
        drop(first);
        fs::rename(active.join(MARKER), active.join("stopped-v1")).unwrap();
        for writer in &old {
            assert!(permit(writer, prior).is_err());
        }
        // Model the two directories after the factory's approved cold handoff.
        let mut row = record(&root, "a");
        let archive = &row.adopt.archive;
        fs::remove_file(archive.join(RETAINED)).unwrap();
        fs::rename(archive.join("original"), root.join("unused-fixture")).unwrap();
        fs::rename(&active, archive.join("original")).unwrap();
        write(current);
        row.operator_digest = current.digest().unwrap();
        fs::write(&row.manifest, borsh::to_vec(&current).unwrap()).unwrap();
        let rows = [row];
        let watch = || Watch::for_writer(&active, release(current), &rows).unwrap();
        let daemon = watch();
        let owner = regular(&active.join(OWNER)).unwrap();
        owner.try_lock_shared().unwrap();
        let lease = File::create_new(daemon.path()).unwrap();
        let premature = bind(&states[0], current, BindingMode::Existing, Some(watch()));
        assert!(permit(&premature, current).is_err());
        lease.try_lock().unwrap();
        assert!(permit(&premature, current).is_err());
        let fresh = states.each_ref().map(|s| bind(s, current, BindingMode::Existing, Some(watch())));
        for i in 0..2 {
            assert!(permit(&old[i], prior).is_err());
            assert!(permit(&bind(&states[i], current, BindingMode::Existing, None), current).is_err());
            drop(permit(&fresh[i], current).unwrap().unwrap());
            same(&states[i].join(BINDING), &originals[i]).unwrap();
        }
        let asleep = states.each_ref().map(|s| bind(s, current, BindingMode::Existing, Some(watch())));
        for writer in &asleep {
            drop(permit(writer, current).unwrap().unwrap());
        }
        drop(lease);
        for writer in &fresh {
            assert!(permit(writer, current).is_err());
        }

        // A cold replay of exactly the same owner and inventory has the
        // same lease name. The previously bound readers must not revive,
        // including both writers that missed the entire outage.
        fs::remove_file(daemon.path()).unwrap();
        assert!(watch().check().is_err());
        let replacement = File::create_new(daemon.path()).unwrap();
        replacement.try_lock().unwrap();
        for i in 0..2 {
            assert!(permit(&fresh[i], current).is_err());
            assert!(permit(&asleep[i], current).is_err());
            let resumed = bind(&states[i], current, BindingMode::Existing, Some(watch()));
            drop(permit(&resumed, current).unwrap().unwrap());
            same(&states[i].join(BINDING), &originals[i]).unwrap();
        }
    }

    #[test]
    fn a_writer_cannot_initialize_or_recreate_its_binding_in_any_recovery_archive() {
        use super::super::{BINDING, Binding, BindingMode};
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
        let mut reader = Reader::open(active.clone(), release, m.roots.policy).unwrap();
        reader.recovery = Some(Watch::capture(&active, release.digest, &records).unwrap());
        for row in &records {
            let archive = &row.adopt.archive;
            let state = archive.join("original/journal");
            assert!(Binding::open(&state, &reader, BindingMode::Initialize, vec![1]).is_err());
            assert!(!state.exists());
            for path in [archive.clone(), archive.join("original")] {
                assert!(Binding::open(&path, &reader, BindingMode::Attach, vec![1]).is_err());
                assert!(!path.join(BINDING).exists());
            }
        }
        reader.recovery.as_ref().unwrap().confirm().unwrap();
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
        drop(held.transfer(Some(&signer), &[release]).unwrap());
        let outstanding = permit(&payment).unwrap().unwrap();
        // Replace an earlier record by the same bytes. A restarted helper
        // must also fail: the daemon did not lease its new observation.
        let source = &records[0].record;
        fs::rename(source, root.join("saved")).unwrap();
        fs::write(source, b"record").unwrap();
        assert!(watch.confirm().is_err());
        assert!(outstanding.transfer(Some(&payment), &[release]).is_err());
        assert!(permit(&signer).is_err());
        assert!(permit(&payment).is_err());
        assert_ne!(watch.path(), observe(&records).path());
        assert!(permit(&attach(&records)).is_err());
        drop(lease);
        marker.try_lock().unwrap();
    }

    #[test]
    fn the_same_live_lease_cannot_authorize_a_replaced_archive() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("live");
        fs::create_dir(&active).unwrap();
        fs::write(active.join(OWNER), b"issuer").unwrap();
        fs::write(active.join(MARKER), b"marker").unwrap();
        let records = [record(&root, "a"), record(&root, "b")];
        let watch = Watch::capture(&active, fixture().digest().unwrap(), &records).unwrap();
        let lease = File::create_new(watch.path()).unwrap();
        lease.try_lock().unwrap();
        watch.check().unwrap();
        for input in &records {
            let archive = &input.adopt.archive;
            let saved = root.join("saved");
            fs::rename(archive, &saved).unwrap();
            fs::create_dir(archive).unwrap();
            for entry in fs::read_dir(&saved).unwrap() {
                let entry = entry.unwrap();
                fs::rename(entry.path(), archive.join(entry.file_name())).unwrap();
            }
            same(watch.path(), &lease).unwrap();
            assert!(watch.confirm_lease(&lease).is_err());
            assert!(watch.check().is_err());
            for entry in fs::read_dir(archive).unwrap() {
                let entry = entry.unwrap();
                fs::rename(entry.path(), saved.join(entry.file_name())).unwrap();
            }
            fs::remove_dir(archive).unwrap();
            fs::rename(saved, archive).unwrap();
        }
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
