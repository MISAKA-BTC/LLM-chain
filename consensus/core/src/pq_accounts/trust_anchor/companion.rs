//! Read-only participants in the local issuer stop. Never conveys a key,
//! a signing purpose, a release pin, or authority to clear a stop.
use super::{Hash64, ManifestV1, Release, invalid};
use crate::config::{gc2_input::read_pinned_bytes_io, params::Params};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

pub const OWNER: &str = "issuer-v1";
pub const MARKER: &str = "adopted-v1";
static ATTACHED: OnceLock<Reader> = OnceLock::new();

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
}

struct Reader {
    path: PathBuf,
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
        Ok(Self { path, directory, owner, marker, approved, profile, held: AtomicBool::new(false) })
    }

    fn check(&self) -> io::Result<File> {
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
        // Only the live daemon holds an exclusive publication lease. A
        // stale file from a crashed daemon is never enough.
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
    let binding = state.join("gc2-issuer-binding-v1");
    let expected = params.and_then(|p| super::approved_release(p.net, p.genesis.hash));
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
    let release = super::RELEASES
        .iter()
        .copied()
        .find(|r| r.network.to_string() == a.network && r.genesis == a.genesis)
        .ok_or_else(|| invalid("no approved issuer release for this network"))?;
    if input.version != 3
        || release.digest != a.trust.operator_digest
        || params.is_some_and(|p| expected != Some(release) || p.consensus_params_id() != release.params)
    {
        return Err(invalid("issuer inventory differs from approved network or operator pin"));
    }
    let reader = Reader::open(a.trust.evidence, release, a.profile)?;
    let _lease = reader.check()?;
    if !state.is_dir() || fs::canonicalize(state)?.starts_with(&reader.path) {
        return Err(invalid("separate issuer state directory required"));
    }
    let bytes = borsh::to_vec(&(release.network, release.genesis, reader.path.as_os_str().as_encoded_bytes()))?;
    match File::options().write(true).create_new(true).open(&binding) {
        Ok(mut f) => {
            f.write_all(&bytes)?;
            f.sync_all()?;
            File::open(state)?.sync_all()?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let mut stored = Vec::new();
            regular(&binding)?.take(bytes.len() as u64 + 1).read_to_end(&mut stored)?;
            if stored != bytes {
                return Err(invalid("issuer scope changed"));
            }
        }
        Err(e) => return Err(e),
    }
    ATTACHED.set(reader).map_err(|_| invalid("issuer already attached"))
}

/// Retain through the synchronous leaf only. Recheck immediately before
/// returning a signed response, submitting a block or publishing a file.
pub fn permit() -> io::Result<Option<File>> {
    ATTACHED.get().map(Reader::check).transpose()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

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
