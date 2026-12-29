//! Durable managed Court copies shared by a persistent holder and the CLI.
//! A native release authenticates deletion; this module never runs a node or signs.
use kaspa_consensus_core::{Hash64, api::ConsensusApi, palw_user_views_v1::PalwCourtTargetV1};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
#[path = "managed_archive_gc.rs"]
mod managed_gc;
pub use managed_gc::{GcReceipt, ReleaseProof, VolumeObservation};

#[derive(Clone, Debug)]
pub struct ArchivePaths {
    pub genesis: Hash64,
    pub claim: Hash64,
    pub directory: PathBuf,
    pub backup: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    bytes: u64,
    digest: String,
    duty_journal: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Inventory {
    version: u32,
    genesis: Hash64,
    claim: Hash64,
    entries: Vec<Entry>,
}

fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn regular(path: &Path) -> io::Result<File> {
    let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("expected a regular archive file"));
    }
    Ok(file)
}

fn hash_pinned(source: &mut File, mut out: impl Write, before: &fs::Metadata) -> io::Result<(u64, String)> {
    let mut h = blake2b_simd::State::new();
    let mut buffer = [0; 64 * 1024];
    let mut total = 0u64;
    while total < before.len() {
        let n = (before.len() - total).min(buffer.len() as u64) as usize;
        source.read_exact(&mut buffer[..n])?;
        h.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
        total = total.checked_add(n as u64).ok_or_else(|| invalid("archive length overflow"))?;
    }
    let after = source.metadata()?;
    if (before.len(), before.mtime(), before.mtime_nsec()) != (after.len(), after.mtime(), after.mtime_nsec()) {
        return Err(invalid("archive changed during copy"));
    }
    Ok((total, h.finalize().to_hex().to_string()))
}
fn checked_copy(path: &Path, entry: &Entry) -> io::Result<(File, fs::Metadata)> {
    let mut f = regular(path)?;
    let meta = f.metadata()?;
    if meta.len() != entry.bytes || hash_pinned(&mut f, io::sink(), &meta)?.1 != entry.digest {
        return Err(invalid("archive file differs from sealed bytes"));
    }
    Ok((f, meta))
}

fn check(path: &Path, entry: &Entry) -> io::Result<()> {
    checked_copy(path, entry).map(|_| ())
}

fn still_pinned(path: &Path, before: &fs::Metadata) -> io::Result<()> {
    let now = regular(path)?.metadata()?;
    if (before.dev(), before.ino(), before.len(), before.mtime(), before.mtime_nsec())
        != (now.dev(), now.ino(), now.len(), now.mtime(), now.mtime_nsec())
    {
        return Err(invalid("legacy archive changed before release"));
    }
    Ok(())
}
fn copy_to(source: &Path, dest: &Path, expected: Option<&Entry>) -> io::Result<(u64, String)> {
    let dir = dest.parent().ok_or_else(|| invalid("missing archive directory"))?;
    use kaspa_utils::storage_budget::{LocalVolumeHold, StorageCategory, reserve_global};
    let mut input = regular(source)?;
    let pinned = input.metadata()?;
    if pinned.len() == 0 || expected.is_some_and(|e| e.bytes != pinned.len()) {
        return Err(invalid("archive length differs from expected size"));
    }
    let verify = |mut existing: File, bytes: u64, digest: &str| -> io::Result<()> {
        let saved = existing.metadata()?;
        if (saved.dev(), saved.ino()) == (pinned.dev(), pinned.ino())
            || saved.len() != bytes
            || hash_pinned(&mut existing, io::sink(), &saved)?.1 != digest
        {
            return Err(invalid("conflicting or aliased archive destination"));
        }
        existing.sync_all()?;
        still_pinned(dest, &saved)?;
        still_pinned(source, &pinned)?;
        File::open(dir)?.sync_all()
    };
    // A retry needs no space for another full-sized copy.
    match regular(dest) {
        Ok(existing) => {
            let (bytes, digest) = hash_pinned(&mut input, io::sink(), &pinned)?;
            if expected.is_some_and(|e| e.digest != digest) {
                return Err(invalid("backup failed its pinned digest"));
            }
            verify(existing, bytes, &digest)?;
            return Ok((bytes, digest));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => (),
        Err(err) => return Err(err),
    }
    let charge = pinned.len().checked_add(8192).ok_or_else(|| invalid("archive allocation overflow"))?;
    let mut reservation =
        reserve_global(StorageCategory::PalwRetained, charge).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
    let _local = if let Some(r) = &reservation {
        r.check_fresh_allocation(dir).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        None
    } else {
        Some(LocalVolumeHold::acquire(dir, charge, Default::default())?)
    };
    let mut tmp = NamedTempFile::new_in(dir)?;
    let (bytes, digest) = hash_pinned(&mut input, tmp.as_file_mut(), &pinned)?;
    if expected.is_some_and(|e| e.bytes != bytes || e.digest != digest) {
        return Err(invalid("backup failed its pinned digest"));
    }
    tmp.as_file().sync_all()?;
    still_pinned(source, &pinned)?;
    match tmp.persist_noclobber(dest) {
        Ok(_) => {
            if let Some(r) = &mut reservation {
                r.handoff_retained(charge);
            }
            File::open(dir)?.sync_all()?;
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => verify(regular(dest)?, bytes, &digest)?,
        Err(e) => return Err(e.error),
    }
    Ok((bytes, digest))
}
fn names(claim: Hash64) -> [String; 3] {
    [format!("original-{claim}.tiles"), format!("original-{claim}.jsonl"), format!("panel-{claim}.jsonl")]
}
// Lock the actual extents, including the duty alias, before trusting a
// retirement fence or starting a release. Unrelated claims keep progressing.
// An alias must not try to acquire its own exclusive flock a second time.
fn pin_payloads(dirs: &[&Path], claim: Hash64, mode: libc::c_int) -> io::Result<Vec<File>> {
    use std::os::fd::AsRawFd;
    let mut seen = std::collections::BTreeSet::new();
    let mut pins = vec![];
    for dir in dirs {
        for name in names(claim) {
            let path = dir.join(name);
            let file = match regular(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            let meta = file.metadata()?;
            if seen.insert((meta.dev(), meta.ino())) {
                // SAFETY: pins owns this descriptor until the operation ends.
                if unsafe { libc::flock(file.as_raw_fd(), mode | libc::LOCK_NB) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                pins.push(file);
            }
            still_pinned(&path, &meta)?;
        }
    }
    Ok(pins)
}

pub(super) fn read_payloads(dir: &Path, claim: Hash64) -> io::Result<Vec<File>> {
    let pins = pin_payloads(&[dir], claim, libc::LOCK_SH)?;
    super::payload_retirement::require_available(dir, claim)?;
    if pins.is_empty() {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(pins)
}

/// Acquire before the first network action, including a resumed connection.
/// A remaining alias alone must not authorize spending a journal/tiles slot.
pub(crate) fn pin_upload(dir: &Path, manifest: &super::provider_archive::ProviderArchiveV1) -> io::Result<Vec<File>> {
    let pins = read_payloads(dir, manifest.claim)?;
    let [tiles, journal, _] = names(manifest.claim);
    let required = [(journal, Some(&manifest.journal)), (tiles, manifest.tiles.as_ref())];
    for (name, expected) in required {
        let Some(expected) = expected else { continue };
        let before = regular(&dir.join(name))?.metadata()?;
        if before.len() != expected.bytes
            || !pins.iter().any(|f| f.metadata().is_ok_and(|m| (m.dev(), m.ino()) == (before.dev(), before.ino())))
        {
            return Err(invalid("planned archive extent no longer pinned"));
        }
    }
    Ok(pins)
}

fn valid_duty(name: &str) -> bool {
    name.strip_prefix("g14-")
        .and_then(|s| s.strip_suffix(".jsonl"))
        .is_some_and(|s| s.len() == 128 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
fn duty_alias(dir: &Path, alias: &fs::Metadata) -> io::Result<String> {
    for row in fs::read_dir(dir)? {
        let row = row?;
        let Some(name) = row.file_name().to_str().map(str::to_owned) else { continue };
        if !valid_duty(&name) {
            continue;
        }
        let m = fs::symlink_metadata(row.path())?;
        if m.is_file() && (m.dev(), m.ino()) == (alias.dev(), alias.ino()) {
            return Ok(name);
        }
    }
    Err(invalid("Panel archive has no matching original duty journal"))
}

// The flat v1 name contains two 128-digit hashes and exceeds common
// per-component limits. The v1 inventory bytes and their external pin stay exact.
fn inventory_name(genesis: Hash64, claim: Hash64) -> String {
    let mut hash = blake2b_simd::State::new();
    hash.update(b"misaka/palw/court-archive/inventory-path/v1");
    hash.update(genesis.as_byte_slice());
    hash.update(claim.as_byte_slice());
    format!("archive-{}.json", hash.finalize().to_hex())
}

fn inventory_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    regular(path)?.take(4097).read_to_end(&mut raw)?;
    if raw.len() > 4096 {
        return Err(invalid("oversized archive inventory"));
    }
    Ok(raw)
}

// A volume which supports the historical flat name may already have an
// operator-pinned copy. If both names exist they must identify the same bytes.
fn resolve_inventory(current: PathBuf, old: PathBuf) -> io::Result<PathBuf> {
    let legacy = match inventory_bytes(&old) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ENAMETOOLONG) => return Ok(current),
        Err(e) => return Err(e),
    };
    match inventory_bytes(&current) {
        Ok(bytes) if bytes == legacy => Ok(current),
        Ok(_) => Err(invalid("conflicting current and historical Court archive inventories")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(old),
        Err(e) => Err(e),
    }
}

pub struct Archive {
    dir: PathBuf,
    cold: PathBuf,
    pin: PathBuf,
    claim: Hash64,
    genesis: Hash64,
}
impl Archive {
    pub fn open(a: &ArchivePaths) -> io::Result<Self> {
        let dir = a.directory.canonicalize()?;
        let cold = a.backup.canonicalize()?;
        if dir == cold || !dir.is_dir() || !cold.is_dir() {
            return Err(invalid("expected separate journal and backup directories"));
        }
        let pin = dir.join(inventory_name(a.genesis, a.claim));
        Ok(Self { dir, cold, pin, claim: a.claim, genesis: a.genesis })
    }

    fn inventory_at(&self, dir: &Path) -> io::Result<PathBuf> {
        let name = self.pin.file_name().ok_or_else(|| invalid("missing inventory name"))?;
        resolve_inventory(dir.join(name), dir.join(format!("archive-{}-{}.json", self.genesis, self.claim)))
    }

    fn decode(&self, raw: &[u8]) -> io::Result<Inventory> {
        let inv: Inventory = serde_json::from_slice(raw)?;
        let allowed = names(self.claim);
        let mut seen = std::collections::BTreeSet::new();
        if inv.version != 1
            || inv.claim != self.claim
            || inv.genesis != self.genesis
            || inv.entries.is_empty()
            || inv.entries.len() > 3
        {
            return Err(invalid("incorrect archive identity"));
        }
        for e in &inv.entries {
            if !allowed.contains(&e.name)
                || !seen.insert(&e.name)
                || e.bytes == 0
                || e.digest.len() != 128
                || !e.digest.bytes().all(|b| b.is_ascii_hexdigit())
                || (e.name == allowed[2]) != e.duty_journal.is_some()
                || e.duty_journal.as_deref().is_some_and(|duty| !valid_duty(duty))
            {
                return Err(invalid("invalid sealed archive entry"));
            }
        }
        Ok(inv)
    }

    fn lock(&self) -> io::Result<(File, File)> {
        use std::os::fd::AsRawFd;
        let (first, second) = if self.dir < self.cold { (&self.dir, &self.cold) } else { (&self.cold, &self.dir) };
        let a = File::open(first)?;
        let b = File::open(second)?;
        for file in [&a, &b] {
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok((a, b))
    }

    pub fn save(&self) -> io::Result<String> {
        let _guard = self.lock()?;
        managed_gc::refuse_expired_restore(self)?;
        let pin = self.inventory_at(&self.dir)?;
        let cold_pin = self.inventory_at(&self.cold)?;
        let mut inv = Inventory { version: 1, genesis: self.genesis, claim: self.claim, entries: Vec::new() };
        for (index, name) in names(self.claim).into_iter().enumerate() {
            let hot = self.dir.join(&name);
            let f = match regular(&hot) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let duty_journal = if index == 2 { Some(duty_alias(&self.dir, &f.metadata()?)?) } else { None };
            let (bytes, digest) = copy_to(&hot, &self.cold.join(&name), None)?;
            if bytes == 0 {
                return Err(invalid("empty local archive file"));
            }
            inv.entries.push(Entry { name, bytes, digest, duty_journal });
        }
        if inv.entries.is_empty() {
            return Err(invalid("no archive files for this Claim"));
        }
        let mut tmp = NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer(tmp.as_file_mut(), &inv)?;
        tmp.as_file().sync_all()?;
        match tmp.persist_noclobber(&pin) {
            Ok(_) => File::open(&self.dir)?.sync_all(),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists && self.decode(&inventory_bytes(&pin)?)? == inv => Ok(()),
            Err(e) => Err(e.error),
        }?;
        let (_, digest) = copy_to(&pin, &cold_pin, None)?;
        Ok(digest)
    }

    pub fn restore(&self, expected: Option<&str>) -> io::Result<()> {
        let _guard = self.lock()?;
        managed_gc::refuse_expired_restore(self)?;
        let pin = self.inventory_at(&self.dir)?;
        if let Some(digest) = expected {
            if digest.len() != 128 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(invalid("invalid archive inventory digest"));
            }
            match inventory_bytes(&pin) {
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let raw = inventory_bytes(&self.inventory_at(&self.cold)?)?;
                    if !blake2b_simd::blake2b(&raw).to_hex().as_str().eq_ignore_ascii_case(digest) {
                        return Err(invalid("cold inventory differs from supplied digest"));
                    }
                    self.decode(&raw)?;
                    let mut tmp = NamedTempFile::new_in(&self.dir)?;
                    tmp.write_all(&raw)?;
                    tmp.as_file().sync_all()?;
                    tmp.persist_noclobber(&pin).map_err(|e| e.error)?;
                    File::open(&self.dir)?.sync_all()?;
                }
                Err(e) => return Err(e),
            }
        }
        let raw = inventory_bytes(&pin)?;
        if expected.is_some_and(|digest| !blake2b_simd::blake2b(&raw).to_hex().as_str().eq_ignore_ascii_case(digest)) {
            return Err(invalid("local inventory differs from supplied digest"));
        }
        for e in &self.decode(&raw)?.entries {
            let cold = self.cold.join(&e.name);
            let hot = self.dir.join(&e.name);
            if let Some(duty) = &e.duty_journal {
                let source = self.dir.join(duty);
                copy_to(&cold, &source, Some(e))?;
                match fs::hard_link(&source, &hot) {
                    Ok(()) => File::open(&self.dir)?.sync_all()?,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                        let a = regular(&source)?.metadata()?;
                        let b = regular(&hot)?.metadata()?;
                        if (a.dev(), a.ino()) != (b.dev(), b.ino()) {
                            return Err(invalid("conflicting Panel alias"));
                        }
                    }
                    Err(err) => return Err(err),
                }
            } else {
                copy_to(&cold, &hot, Some(e))?;
            }
        }
        Ok(())
    }

    pub fn gc_legacy(&self, mut release: impl FnMut() -> io::Result<()>) -> io::Result<()> {
        release()?;
        let _guard = self.lock()?;
        let _pins = pin_payloads(&[&self.dir, &self.cold], self.claim, libc::LOCK_EX)?;
        let local = inventory_bytes(&self.inventory_at(&self.dir)?)?;
        let inv = self.decode(&local)?;
        if inventory_bytes(&self.inventory_at(&self.cold)?)? != local {
            return Err(invalid("backup inventory differs from sealed local inventory"));
        }
        for e in &inv.entries {
            check(&self.cold.join(&e.name), e)?;
        }
        for e in inv.entries {
            let path = self.dir.join(&e.name);
            match checked_copy(&path, &e) {
                Ok((_hot, previous)) => {
                    let cold = self.cold.join(&e.name);
                    let (_backup, saved) = checked_copy(&cold, &e)?;
                    release()?;
                    if inventory_bytes(&self.inventory_at(&self.dir)?)? != local
                        || inventory_bytes(&self.inventory_at(&self.cold)?)? != local
                    {
                        return Err(invalid("legacy inventory changed during release"));
                    }
                    still_pinned(&path, &previous)?;
                    still_pinned(&cold, &saved)?;
                    fs::remove_file(path)?;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            }
        }
        File::open(&self.dir)?.sync_all()
    }
}

impl Archive {
    /// Read the already selected/finalized native view in the holder process.
    /// A negative or absent release never creates a local deletion journal.
    pub fn collect_native(&self, consensus: &dyn ConsensusApi) -> io::Result<GcReceipt> {
        self.collect_native_for(consensus, None)
    }

    pub fn collect_native_for(&self, consensus: &dyn ConsensusApi, expected: Option<Hash64>) -> io::Result<GcReceipt> {
        self.collect_with_release(expected, || {
            let (_, json) = consensus
                .palw_court_state_v1(PalwCourtTargetV1::ArchiveRelease { claim: self.claim })?
                .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "native Court release view unavailable"))?;
            let json = json.ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "native Court release not selected"))?;
            let value: serde_json::Value = serde_json::from_str(&json)?;
            if value.get("release").and_then(serde_json::Value::as_bool) != Some(true) {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "native finalized Court release pending"));
            }
            Ok(serde_json::from_value(value)?)
        })
    }

    /// Callers supply the live node read, never a stored response. A
    /// selected/finalized head can advance while a large file is verified.
    pub fn collect_with_release(
        &self,
        expected: Option<Hash64>,
        mut read: impl FnMut() -> io::Result<ReleaseProof>,
    ) -> io::Result<GcReceipt> {
        let proof = read()?;
        if expected.is_some_and(|id| proof.release_id != id) {
            return Err(invalid("managed archive release changed before collection"));
        }
        managed_gc::run_checked(self, proof, read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_pin_names_preserve_scope_and_reopen_legacy_bytes_without_shadowing_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let genesis = Hash64::from_u64_word(1);
        let claim = Hash64::from_u64_word(2);
        let bounded = inventory_name(genesis, claim);
        assert!(bounded.len() <= 255);
        assert_ne!(bounded, inventory_name(claim, genesis));
        assert_ne!(bounded, inventory_name(genesis, genesis));
        let current = dir.path().join(bounded);
        // A short stand-in exercises both-name behavior on NAME_MAX=255 hosts.
        let old = dir.path().join("legacy.json");
        let resolved = || resolve_inventory(current.clone(), old.clone());
        assert_eq!(resolved().unwrap(), current);
        fs::write(&old, b"original bytes").unwrap();
        assert_eq!(resolved().unwrap(), old);
        fs::write(&current, b"original bytes").unwrap();
        assert_eq!(resolved().unwrap(), current);
        fs::write(&current, b"changed").unwrap();
        assert_eq!(resolved().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn existing_backup_is_rechecked_and_reused_without_replacing_inode() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"payload").unwrap();
        fs::hard_link(&a, &b).unwrap();
        assert!(copy_to(&a, &b, None).is_err());
        fs::remove_file(&b).unwrap();
        let content = copy_to(&a, &b, None).unwrap();
        let ino = b.metadata().unwrap().ino();
        assert_eq!(copy_to(&a, &b, None).unwrap(), content);
        assert_eq!(b.metadata().unwrap().ino(), ino);
        fs::write(&b, b"changed").unwrap();
        assert!(copy_to(&a, &b, None).is_err());
        let pinned = a.metadata().unwrap();
        fs::write(&a, b"payload+").unwrap();
        let mut out = Vec::new();
        assert!(hash_pinned(&mut regular(&a).unwrap(), &mut out, &pinned).is_err());
        assert_eq!(out, b"payload");
    }

    #[test]
    fn conflicting_backup_retains_source_and_restore_rebinds_the_panel_alias() {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let claim = Hash64::from_bytes([1; 64]);
        let genesis = Hash64::from_bytes([2; 64]);
        let a =
            Archive::open(&ArchivePaths { claim, genesis, directory: dirs[0].path().into(), backup: dirs[1].path().into() }).unwrap();
        let [tiles, original, panel] = names(claim);
        let duty = format!("g14-{}.jsonl", Hash64::from_bytes([3; 64]));
        fs::write(a.dir.join(&tiles), b"tiles").unwrap();
        fs::write(a.dir.join(&original), b"producer").unwrap();
        fs::write(a.dir.join(&duty), b"panel").unwrap();
        fs::hard_link(a.dir.join(&duty), a.dir.join(&panel)).unwrap();
        let digest = a.save().unwrap();
        let cold_pin = a.inventory_at(&a.cold).unwrap();
        let original_pin = fs::read(&cold_pin).unwrap();
        fs::write(&cold_pin, b"different inventory").unwrap();
        assert!(a.gc_legacy(|| Ok(())).is_err());
        assert!(a.dir.join(&tiles).exists());
        fs::write(&cold_pin, original_pin).unwrap();
        fs::write(a.cold.join(&panel), b"other").unwrap();
        assert!(a.gc_legacy(|| Ok(())).is_err());
        assert!(a.dir.join(&tiles).exists());
        fs::write(a.cold.join(&panel), b"panel").unwrap();
        let mut reads = 0;
        assert!(
            a.gc_legacy(|| {
                reads += 1;
                if reads > 1 {
                    return Err(invalid("release revoked"));
                }
                Ok(())
            })
            .is_err()
        );
        assert_eq!(reads, 2);
        assert!(a.dir.join(&tiles).exists());
        a.gc_legacy(|| Ok(())).unwrap();
        assert!(!a.dir.join(&tiles).exists() && a.dir.join(&duty).exists());
        fs::remove_file(&a.pin).unwrap();
        fs::remove_file(a.dir.join(&duty)).unwrap();
        assert!(a.restore(None).is_err());
        assert!(a.restore(Some(&"f".repeat(128))).is_err());
        assert!(!a.pin.exists());
        a.restore(Some(&digest)).unwrap();
        assert_eq!(fs::read(a.dir.join(tiles)).unwrap(), b"tiles");
        assert_eq!(a.dir.join(duty).metadata().unwrap().ino(), a.dir.join(panel).metadata().unwrap().ino());
    }
}
