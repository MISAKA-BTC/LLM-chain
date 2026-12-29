//! Read-only participants in the local issuer stop. Never conveys a key,
//! a signing purpose, a release pin, or authority to clear a stop.
use super::{Hash64, ManifestV1, Release, invalid};
use crate::config::{gc2_input::read_pinned_bytes_io, params::Params};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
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

struct Binding {
    path: PathBuf,
    file: File,
    original: Vec<u8>,
}

impl Binding {
    fn check(&self) -> io::Result<()> {
        let file = regular(&self.path)?;
        let mut current = Vec::new();
        (&file).take(self.original.len() as u64 + 1).read_to_end(&mut current)?;
        if current != self.original {
            return Err(invalid("local custody binding changed"));
        }
        same(&self.path, &file)?;
        same(&self.path, &self.file)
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

    pub(super) fn check(&self) -> io::Result<File> {
        if self.held.load(Ordering::Acquire) {
            return Err(invalid("local issuer stopped"));
        }
        let result = self.acquire();
        if result.is_err() {
            self.held.store(true, Ordering::Release);
        }
        result
    }

    fn acquire(&self) -> io::Result<File> {
        let marker_path = self.path.join(MARKER);
        let marker = regular(&marker_path)?;
        marker.try_lock_shared().map_err(io::Error::from)?;
        let mut id = Vec::new();
        (&marker).take(65).read_to_end(&mut id)?;
        if id != self.approved.genesis.as_byte_slice() {
            return Err(invalid("issuer genesis differs"));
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
        let path = self.path.join(OWNER);
        let owner = regular(&path)?;
        let mut bytes = Vec::new();
        (&owner).take(2049).read_to_end(&mut bytes)?;
        let manifest = ManifestV1::decode(&bytes)?;
        manifest.check_pins(self.approved, self.approved.digest)?;
        if manifest.roots.policy != self.profile {
            return Err(invalid("issuer profile differs"));
        }
        same(&self.path, &self.directory)?;
        same(&path, &self.owner)?;
        same(&path, &owner)?;
        same(&marker_path, &self.marker)?;
        same(&marker_path, &marker)?;
        if let Some(recovery) = &self.recovery {
            // A recovered daemon retains a shared owner lock and the
            // exclusive lease named by its verified physical originals.
            // A stale or incomplete inventory cannot use the old protocol.
            owner.try_lock_shared().map_err(io::Error::from)?;
            recovery.check()?;
            same(&marker_path, &marker)?;
            same(&path, &owner)?;
            if self.held.load(Ordering::Acquire) {
                return Err(invalid("recovered issuer stopped"));
            }
            return Ok(marker);
        }
        // Only an ordinary, never-recovered publication takes an
        // exclusive lease on the current issuer.
        match owner.try_lock_shared().map_err(io::Error::from) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && !self.held.load(Ordering::Acquire) => Ok(marker),
            _ => Err(invalid("issuer no longer holds the publication lease")),
        }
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
    let binding = state.join("gc2-issuer-binding-v1");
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
        reader.recovery = Some(recovery::Watch::capture(&reader.path, release.digest, &history)?);
    } else if !history.is_empty() {
        return Err(invalid("missing active recovered issuer record"));
    }
    let _lease = reader.check()?;
    if mode == BindingMode::Initialize {
        if super::ISSUER.get().is_some() {
            return Err(invalid("issuer already attached"));
        }
        create_state(state, &reader.path)?;
    }
    if !state.is_dir() || fs::canonicalize(state)?.starts_with(&reader.path) {
        return Err(invalid("separate issuer state directory required"));
    }
    let bytes = borsh::to_vec(&(release.network, release.genesis, reader.path.as_os_str().as_encoded_bytes()))?;
    if mode != BindingMode::Existing {
        match File::options().write(true).create_new(true).open(&binding) {
            Ok(mut f) => {
                f.write_all(&bytes)?;
                f.sync_all()?;
                File::open(state)?.sync_all()?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && mode == BindingMode::Attach => (),
            Err(e) => return Err(e),
        }
    }
    reader.binding = Some(Binding { file: regular(&binding)?, path: binding, original: bytes });
    drop(reader.check()?);
    super::ISSUER.set(super::Issuer::Companion(reader)).map_err(|_| invalid("issuer already attached"))
}

/// Retain through the synchronous leaf only. Recheck immediately before
/// returning a signed response, submitting a block or publishing a file.
pub fn permit() -> io::Result<Option<File>> {
    match super::ISSUER.get() {
        Some(super::Issuer::Companion(reader)) => reader.check().map(Some),
        Some(super::Issuer::Node(..)) => Err(invalid("companion cannot replace the installed node issuer")),
        None => Ok(None),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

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
        let binding = state.join("gc2-issuer-binding-v1");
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
                network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap(),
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
        let bound = binding.path().join("local-association");
        fs::write(&bound, b"original").unwrap();
        let mut reader = open();
        reader.binding = Some(Binding { file: regular(&bound).unwrap(), path: bound.clone(), original: b"original".to_vec() });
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
