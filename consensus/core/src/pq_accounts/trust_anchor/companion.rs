//! Read-only participants in the local issuer stop. Never conveys a key,
//! a signing purpose, a release pin, or authority to clear a stop.
use super::{Hash64, ManifestV1, Release, invalid};
use crate::config::{gc2_input::read_pinned_bytes_io, params::Params};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub mod recovery;

pub const OWNER: &str = "issuer-v1";
pub const MARKER: &str = "adopted-v1";

#[derive(Deserialize)]
struct Inventory {
    version: u16,
    adoption: Adoption,
}

#[derive(Deserialize)]
struct Adoption {
    network: String,
    genesis: Hash64,
    profile: Hash64,
    trust: Pinned,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pinned {
    operator_digest: Hash64,
    evidence: PathBuf,
    #[serde(default)]
    recovery_history: Vec<recovery::Record>,
    #[serde(default)]
    recovery_review: Option<recovery::Record>,
}

const BINDING: &str = "gc2-issuer-binding-v1";

struct Binding {
    state: PathBuf,
    root: PathBuf,
    directory: File,
    file: File,
    original: Vec<u8>,
}

impl Binding {
    fn open(state: &Path, reader: &Reader, mode: BindingMode, original: Vec<u8>) -> io::Result<Self> {
        let protected = |path: &Path| reader.recovery.as_ref().is_some_and(|watch| watch.contains(path));
        if mode == BindingMode::Initialize {
            // create_state accepts only a canonical absolute path, so reject
            // reserved archive names before creating even an empty directory.
            if protected(state) {
                return Err(invalid("writer may not initialize inside a recovery archive"));
            }
            create_state(state, &reader.path)?;
        }
        let root = state.canonicalize()?;
        if !root.is_dir() || root.starts_with(&reader.path) || protected(&root) {
            return Err(invalid("separate issuer state directory required"));
        }
        let directory = File::open(&root)?;
        same(&root, &directory)?;
        let path = root.join(BINDING);
        if mode != BindingMode::Existing {
            match File::options().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    f.write_all(&original)?;
                    f.sync_all()?;
                    directory.sync_all()?;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && mode == BindingMode::Attach => (),
                Err(e) => return Err(e),
            }
        }
        let binding = Self { state: state.to_owned(), root, directory, file: regular(&path)?, original };
        binding.check()?;
        Ok(binding)
    }

    // Journal appends change directory timestamps. Pin the directory itself:
    // moving the same association file must not redirect a running writer.
    fn check_directory(&self) -> io::Result<()> {
        if self.state.canonicalize()? != self.root {
            return Err(invalid("local writer directory changed"));
        }
        same(&self.root, &self.directory)
    }

    fn check(&self) -> io::Result<()> {
        self.check_directory()?;
        let path = self.root.join(BINDING);
        let file = regular(&path)?;
        let mut current = Vec::new();
        (&file).take(self.original.len() as u64 + 1).read_to_end(&mut current)?;
        if current != self.original {
            return Err(invalid("local custody binding changed"));
        }
        same(&path, &file)?;
        same(&path, &self.file)?;
        self.check_directory()
    }
}

pub(super) struct Reader {
    path: PathBuf,
    binding: Option<Binding>,
    recovery: Option<recovery::Watch>,
    directory: File,
    owner: File,
    marker: File,
    approved: Release,
    profile: Hash64,
    held: AtomicBool,
}

fn same(path: &Path, file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (here, original) = (fs::symlink_metadata(path)?, file.metadata()?);
        if here.dev() == original.dev() && here.ino() == original.ino() {
            return Ok(());
        }
    }
    Err(invalid("local issuer identity unavailable or changed"))
}

fn regular(path: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("regular local issuer file required"));
    }
    let file = File::open(path)?;
    same(path, &file)?;
    Ok(file)
}

fn read_manifest(file: &File) -> io::Result<ManifestV1> {
    let mut bytes = Vec::new();
    file.take(2049).read_to_end(&mut bytes)?;
    ManifestV1::decode(&bytes)
}

impl Reader {
    fn open(path: PathBuf, approved: Release, profile: Hash64) -> io::Result<Self> {
        if !path.is_absolute() || !path.is_dir() || path.canonicalize()? != path {
            return Err(invalid("independently pinned local custody path required"));
        }
        let owner = regular(&path.join(OWNER))?;
        let directory = File::open(&path)?;
        let marker = regular(&path.join(MARKER))?;
        Ok(Self { path, directory, owner, marker, approved, profile, held: AtomicBool::new(false), binding: None, recovery: None })
    }

    pub(super) fn genesis(&self) -> Hash64 {
        self.approved.genesis
    }

    pub(super) fn check_against(&self, releases: &[Release]) -> io::Result<File> {
        if !matches!(super::unique_release(releases, self.genesis()), Ok(Some(row)) if row == self.approved) {
            self.held.store(true, Ordering::Release);
            return Err(invalid("installed writer differs from the active issuer release"));
        }
        self.check()
    }

    pub(super) fn transfer(&self, held: File, releases: &[Release]) -> io::Result<File> {
        if let Err(error) = same(&self.path.join(MARKER), &held) {
            self.held.store(true, Ordering::Release);
            return Err(error);
        }
        // Keep the original shared lock until the new one is in force.
        let fresh = self.check_against(releases)?;
        drop(held);
        Ok(fresh)
    }

    fn check(&self) -> io::Result<File> {
        if self.held.load(Ordering::Acquire) {
            return Err(invalid("local issuer stopped"));
        }
        let result = self.review().and_then(|(marker, owner)| self.finish(marker, owner));
        if result.is_err() {
            self.held.store(true, Ordering::Release);
        }
        result
    }

    // Both descriptors are private to this acquisition. Rewind the locked
    // originals rather than reopening either name after the archive scan.
    fn check_publication(&self, mut marker: &File, mut owner: &File) -> io::Result<()> {
        marker.rewind()?;
        let mut id = Vec::new();
        marker.take(65).read_to_end(&mut id)?;
        if id != self.approved.genesis.as_byte_slice() {
            return Err(invalid("issuer genesis differs"));
        }
        owner.rewind()?;
        let manifest = read_manifest(owner)?;
        manifest.check_pins(self.approved, self.approved.digest)?;
        if manifest.roots.policy != self.profile {
            return Err(invalid("issuer profile differs"));
        }
        let path = self.path.join(OWNER);
        let marker_path = self.path.join(MARKER);
        same(&self.path, &self.directory)?;
        same(&path, &self.owner)?;
        same(&path, owner)?;
        same(&marker_path, &self.marker)?;
        same(&marker_path, marker)
    }

    fn review(&self) -> io::Result<(File, File)> {
        let marker = regular(&self.path.join(MARKER))?;
        marker.try_lock_shared().map_err(io::Error::from)?;
        self.check_state()?;
        let owner = regular(&self.path.join(OWNER))?;
        self.check_publication(&marker, &owner)?;
        if let Some(recovery) = &self.recovery {
            // A recovered daemon retains a shared owner lock and the
            // exclusive lease named by its verified physical originals.
            // A stale or incomplete inventory cannot use the old protocol.
            owner.try_lock_shared().map_err(io::Error::from)?;
            recovery.confirm()?;
        }
        Ok((marker, owner))
    }

    fn finish(&self, marker: File, owner: File) -> io::Result<File> {
        // Reviewing several generations may take time. Identity alone
        // cannot detect in-place changes to the live publication.
        self.check_state()?;
        self.check_publication(&marker, &owner)?;
        if let Some(recovery) = &self.recovery {
            // A retained approval or payment source may change after the
            // first scan while the daemon still holds the same lease.
            // Recheck the exact inventory before the final lease probe.
            recovery.confirm()?;
            recovery.check_lease()?;
        } else {
            // Only a never-recovered publication holds the owner exclusively.
            match owner.try_lock_shared().map_err(io::Error::from) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                _ => return Err(invalid("issuer no longer holds the publication lease")),
            }
        }
        // Neither lease can undo a concurrent stop.
        same(&self.path, &self.directory)?;
        same(&self.path.join(MARKER), &marker)?;
        same(&self.path.join(OWNER), &owner)?;
        if self.held.load(Ordering::Acquire) {
            return Err(invalid("local issuer stopped"));
        }
        Ok(marker)
    }

    fn check_state(&self) -> io::Result<()> {
        if self.path.canonicalize()? != self.path {
            return Err(invalid("local issuer path changed"));
        }
        for entry in fs::read_dir(&self.path)? {
            let name = entry?.file_name();
            if name != MARKER && name != OWNER {
                return Err(invalid("issuer has unresolved safety evidence"));
            }
        }
        if let Some(binding) = &self.binding {
            binding.check()?;
        }
        Ok(())
    }
}

/// A network-aware client must opt into the exact chain release. A signer
/// sidecar has no network in its wire contract; persist its explicit local
/// association so restarting without arguments cannot bypass the stop.
pub fn attach(params: Option<&Params>, state: &Path, inventory: Option<&Path>, sha256: Option<&str>) -> io::Result<()> {
    attach_inner(params, state, inventory, sha256, BindingMode::Attach)
}

/// A read-only status operation must not create a missing writer binding.
pub fn attach_existing(params: &Params, state: &Path, inventory: Option<&Path>, sha256: Option<&str>) -> io::Result<()> {
    attach_inner(Some(params), state, inventory, sha256, BindingMode::Existing)
}

/// Explicit setup for a dedicated CLI state directory. Verify the pinned
/// issuer and acquire its live lease before creating anything. Ordinary
/// signing and replay must use attach_existing, even after an interruption.
pub fn initialize(params: &Params, state: &Path, inventory: &Path, sha256: &str) -> io::Result<()> {
    attach_inner(Some(params), state, Some(inventory), Some(sha256), BindingMode::Initialize)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BindingMode {
    Attach,
    Existing,
    Initialize,
}

fn create_state(state: &Path, evidence: &Path) -> io::Result<()> {
    let parent = state.parent().filter(|p| p.is_absolute()).ok_or_else(|| invalid("absolute local writer path required"))?;
    let parent = fs::canonicalize(parent)?;
    let leaf = state.file_name().ok_or_else(|| invalid("invalid writer directory name"))?;
    if parent.join(leaf) != state || state.starts_with(evidence) {
        return Err(invalid("separate canonical writer state directory required"));
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(state)?;
    File::open(parent)?.sync_all()
}

fn attach_inner(
    params: Option<&Params>,
    state: &Path,
    inventory: Option<&Path>,
    sha256: Option<&str>,
    mode: BindingMode,
) -> io::Result<()> {
    let binding = state.join(BINDING);
    let expected = params.map(|p| super::checked_release(p.net, p.genesis.hash)).transpose()?.flatten();
    let (path, pin) = match (inventory, sha256) {
        (None, None) if expected.is_none() => {
            return match fs::symlink_metadata(binding) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                _ => Err(invalid("restore the pinned local issuer binding")),
            };
        }
        (Some(path), Some(pin)) => (path, pin),
        _ => return Err(invalid("local signing requires the bootstrap inventory and independent SHA256 pin")),
    };
    let input: Inventory = serde_json::from_slice(&read_pinned_bytes_io(path, pin, 128 << 10)?)?;
    let a = input.adoption;
    let release = super::unique_release(super::RELEASES, a.genesis)?
        .filter(|r| r.network.to_string() == a.network)
        .ok_or_else(|| invalid("no approved issuer release for this network"))?;
    if input.version != 3
        || release.digest != a.trust.operator_digest
        || params.is_some_and(|p| expected != Some(release) || p.consensus_params_id() != release.params)
    {
        return Err(invalid("issuer inventory differs from approved network or operator pin"));
    }
    let mut reader = Reader::open(a.trust.evidence, release, a.profile)?;
    let mut history = a.trust.recovery_history;
    if let Some(current) = a.trust.recovery_review {
        history.push(current);
        reader.recovery = Some(recovery::Watch::for_writer(&reader.path, release, &history)?);
    } else if !history.is_empty() {
        return Err(invalid("missing active recovered issuer record"));
    }
    let _lease = reader.check_against(super::RELEASES)?;
    if super::ISSUER.get().is_some() {
        return Err(invalid("issuer already attached"));
    }
    let bytes = borsh::to_vec(&(release.network, release.genesis, reader.path.as_os_str().as_encoded_bytes()))?;
    reader.binding = Some(Binding::open(state, &reader, mode, bytes)?);
    drop(reader.check_against(super::RELEASES)?);
    super::ISSUER.set(super::Issuer::Companion(reader)).map_err(|_| invalid("issuer already attached"))
}

/// Retain through the synchronous leaf only. Recheck immediately before
/// returning a signed response, submitting a block or publishing a file.
pub fn permit() -> io::Result<Option<File>> {
    match super::ISSUER.get() {
        Some(super::Issuer::Companion(reader)) => reader.check_against(super::RELEASES).map(Some),
        Some(super::Issuer::Node(..)) => Err(invalid("companion cannot replace the installed node issuer")),
        None => Ok(None),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn unconfigured_attachment_is_read_only_and_cannot_bypass_a_retained_binding() {
        let d = tempfile::tempdir().unwrap();
        let state = d.path().join("journal");
        attach(None, &state, None, None).unwrap();
        assert!(!state.exists());
        fs::create_dir(&state).unwrap();
        attach(None, &state, None, None).unwrap();
        assert!(!state.join(BINDING).exists());
        fs::write(state.join(BINDING), b"existing").unwrap();
        assert!(attach(None, &state, None, None).is_err());
        assert_eq!(fs::read(state.join(BINDING)).unwrap(), b"existing");
    }

    #[test]
    fn initial_setup_cannot_repair_an_empty_or_stopped_binding_by_recreation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let state = root.join("writer");
        let evidence = root.join("evidence");
        fs::create_dir(&evidence).unwrap();
        assert!(create_state(&evidence.join("writer"), &evidence).is_err());
        assert!(!evidence.join("writer").exists());
        create_state(&state, &evidence).unwrap();
        assert!(create_state(&state, &evidence).is_err());
        let binding = state.join(BINDING);
        fs::write(&binding, b"original").unwrap();
        assert!(create_state(&state, &evidence).is_err());
        assert_eq!(fs::read(binding).unwrap(), b"original");
    }

    #[test]
    fn interrupted_successor_requires_a_fresh_attachment_and_cannot_revive_the_prior_writer() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().canonicalize().unwrap();
        let marker = path.join(MARKER);
        let owner = path.join(OWNER);
        let staged = path.join("issuer-v1.staging");
        let old = super::super::tests::fixture();
        let new = ManifestV1 { generation: old.generation + 1, previous: old.digest().unwrap(), ..old };
        let attach = |m: ManifestV1| {
            let release = Release {
                network: m.network,
                genesis: m.genesis,
                params: m.params,
                verifier: m.verifier,
                digest: m.digest().unwrap(),
            };
            Reader::open(path.clone(), release, m.roots.policy).unwrap()
        };
        fs::write(&marker, old.genesis.as_byte_slice()).unwrap();
        fs::write(&owner, borsh::to_vec(&old).unwrap()).unwrap();
        let issuer = File::open(&owner).unwrap();
        issuer.try_lock().unwrap();
        let old_reader = attach(old);
        let asleep = attach(old);
        drop(old_reader.check().unwrap());
        fs::write(&staged, borsh::to_vec(&new).unwrap()).unwrap();
        assert!(old_reader.check().is_err());
        assert!(attach(new).check().is_err());
        drop(issuer);
        fs::rename(&staged, &owner).unwrap();
        let interrupted = attach(new);
        assert!(interrupted.check().is_err());
        let replacement = File::open(&owner).unwrap();
        replacement.try_lock().unwrap();
        assert!(interrupted.check().is_err());
        assert!(old_reader.check().is_err());
        assert!(asleep.check().is_err());
        assert!(attach(old).check().is_err());
        drop(attach(new).check().unwrap());
    }

    #[test]
    fn the_same_binding_in_a_new_journal_directory_stops_signing_and_payment_until_reattached() {
        use super::super::{Issuer, acquire};
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let path = root.join("live");
        let state = root.join("journal");
        let saved = root.join("retained");
        fs::create_dir(&path).unwrap();
        let m = super::super::tests::fixture();
        let release =
            Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() };
        fs::write(path.join(MARKER), m.genesis.as_byte_slice()).unwrap();
        fs::write(path.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        let owner = regular(&path.join(OWNER)).unwrap();
        owner.try_lock().unwrap();
        let attach = |mode| {
            let mut reader = Reader::open(path.clone(), release, m.roots.policy).unwrap();
            reader.binding = Some(Binding::open(&state, &reader, mode, b"binding".to_vec()).unwrap());
            Issuer::Companion(reader)
        };
        let signer = attach(BindingMode::Initialize);
        let payer = attach(BindingMode::Existing);
        let permit = |issuer: &Issuer| acquire(Some(issuer), Some(m.genesis), &[release]);
        fs::write(state.join("submitted"), b"already recorded").unwrap();
        drop(permit(&signer).unwrap().unwrap());
        drop(permit(&payer).unwrap().unwrap());
        fs::rename(&state, &saved).unwrap();
        fs::create_dir(&state).unwrap();
        fs::rename(saved.join(BINDING), state.join(BINDING)).unwrap();
        assert!(permit(&signer).is_err());
        assert!(permit(&payer).is_err());
        fs::rename(state.join(BINDING), saved.join(BINDING)).unwrap();
        fs::remove_dir(&state).unwrap();
        fs::rename(&saved, &state).unwrap();
        assert!(permit(&signer).is_err());
        assert!(permit(&payer).is_err());
        drop(permit(&attach(BindingMode::Existing)).unwrap().unwrap());
        assert_eq!(fs::read(state.join("submitted")).unwrap(), b"already recorded");
    }

    #[test]
    fn installed_writers_require_the_exact_current_release_even_for_unscoped_calls() {
        use super::super::{Issuer, acquire};
        let d = tempfile::tempdir().unwrap();
        let path = d.path().canonicalize().unwrap();
        let m = super::super::tests::fixture();
        let release =
            Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() };
        fs::write(path.join(MARKER), m.genesis.as_byte_slice()).unwrap();
        fs::write(path.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        let owner = regular(&path.join(OWNER)).unwrap();
        owner.try_lock().unwrap();
        let attach = || Issuer::Companion(Reader::open(path.clone(), release, m.roots.policy).unwrap());
        for rows in [
            vec![],
            vec![release, release],
            vec![Release { verifier: release.verifier + 1, ..release }],
            vec![Release { params: Default::default(), ..release }],
            vec![Release { digest: m.block, ..release }],
        ] {
            for scope in [None, Some(m.genesis)] {
                let issuer = attach();
                drop(acquire(Some(&issuer), scope, &[release]).unwrap().unwrap());
                assert!(acquire(Some(&issuer), scope, &rows).is_err());
                assert!(acquire(Some(&issuer), scope, &[release]).is_err());
                drop(acquire(Some(&attach()), scope, &[release]).unwrap().unwrap());
            }
        }
    }

    #[test]
    fn live_publication_is_reread_after_review_and_handoff_rechecks_the_stop() {
        use super::super::{Issuer, acquire};
        let d = tempfile::tempdir().unwrap();
        let path = d.path().canonicalize().unwrap();
        let m = super::super::tests::fixture();
        let release =
            Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() };
        let open = || Reader::open(path.clone(), release, m.roots.policy).unwrap();
        fs::write(path.join(MARKER), m.genesis.as_byte_slice()).unwrap();
        fs::write(path.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        let publisher = regular(&path.join(OWNER)).unwrap();
        publisher.try_lock().unwrap();
        for name in [OWNER, MARKER] {
            let reader = open();
            let (marker, owner) = reader.review().unwrap();
            let file = path.join(name);
            let original = fs::read(&file).unwrap();
            let mut changed = original.clone();
            changed[0] ^= 1;
            fs::write(&file, changed).unwrap();
            same(&file, if name == OWNER { &owner } else { &marker }).unwrap();
            assert!(reader.finish(marker, owner).is_err());
            fs::write(file, original).unwrap();
        }
        let issuer = Issuer::Companion(open());
        let permit = || acquire(Some(&issuer), Some(m.genesis), &[release]).unwrap().unwrap();
        let probe = regular(&path.join(MARKER)).unwrap();
        let transferred = permit().transfer(Some(&issuer), &[release]).unwrap();
        assert!(probe.try_lock().is_err());
        drop(transferred);
        let outstanding = permit();
        drop(publisher);
        assert!(outstanding.transfer(Some(&issuer), &[release]).is_err());
        let restarted = regular(&path.join(OWNER)).unwrap();
        restarted.try_lock().unwrap();
        assert!(acquire(Some(&issuer), Some(m.genesis), &[release]).is_err());
        drop(open().check().unwrap());
        probe.try_lock().unwrap();
    }

    #[test]
    fn a_stale_owner_or_replaced_marker_cannot_resume_an_attached_signer() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().canonicalize().unwrap();
        let m = super::super::tests::fixture();
        let release =
            Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() };
        let open = || Reader::open(path.clone(), release, m.roots.policy).unwrap();
        fs::write(path.join(MARKER), m.genesis.as_byte_slice()).unwrap();
        fs::write(path.join(OWNER), borsh::to_vec(&m).unwrap()).unwrap();
        let stale = open();
        assert!(stale.check().is_err());
        let publisher = File::options().read(true).write(true).open(path.join(OWNER)).unwrap();
        publisher.try_lock().unwrap();
        assert!(stale.check().is_err());
        let binding = tempfile::tempdir().unwrap();
        let bound = binding.path().join(BINDING);
        fs::write(&bound, b"original").unwrap();
        let mut reader = open();
        reader.binding = Some(Binding::open(binding.path(), &reader, BindingMode::Existing, b"original".to_vec()).unwrap());
        let scope = super::super::Issuer::Companion(reader);
        let permit = || super::super::acquire(Some(&scope), Some(m.genesis), &[release]);
        drop(permit().unwrap());
        fs::remove_file(&bound).unwrap();
        fs::write(&bound, b"original").unwrap();
        assert!(permit().is_err());
        assert!(super::super::acquire(Some(&scope), None, &[]).is_err());
        let active = open();
        let marker = File::open(path.join(MARKER)).unwrap();
        let permit = active.check().unwrap();
        assert!(marker.try_lock().is_err());
        drop(permit);
        assert!(Reader::open(path.clone(), release, Hash64::default()).unwrap().check().is_err());
        fs::remove_file(path.join(MARKER)).unwrap();
        fs::write(path.join(MARKER), m.genesis.as_byte_slice()).unwrap();
        assert!(active.check().is_err());
        let healthy = open();
        drop(healthy.check().unwrap());
        drop(publisher);
        assert!(healthy.check().is_err());
    }
}
