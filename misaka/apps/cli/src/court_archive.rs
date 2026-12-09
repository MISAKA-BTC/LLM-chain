//! Offline backups carry a locally pinned inventory. GC additionally consults an
//! operator node for a positive finalized release. Normal mining never deletes.
use crate::{CliError, CliResult, node::Ctx};
use kaspa_consensus_core::Hash64;
use kaspa_rpc_core::api::rpc::RpcApi;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(clap::Args, Debug)]
pub struct Args {
    #[arg(value_enum)]
    action: Action,
    #[arg(long)]
    claim: Hash64,
    /// Chain genesis whose original journal is being managed.
    #[arg(long)]
    genesis: Hash64,
    /// Operator-owned directory containing the original or Panel journal.
    #[arg(long)]
    directory: PathBuf,
    /// Separate operator-owned backup directory (may be a mounted archive).
    #[arg(long)]
    backup: PathBuf,
    /// Pinned BLAKE2b-512 from save. Required to restore after loss of the original inventory.
    #[arg(long)]
    inventory_digest: Option<String>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum Action {
    Save,
    Restore,
    Gc,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    bytes: u64,
    digest: String,
    duty_journal: Option<String>,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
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

fn hash_copy(source: &mut File, mut out: impl Write) -> io::Result<(u64, String)> {
    let mut h = blake2b_simd::State::new();
    let mut buffer = [0; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        h.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
        total = total.checked_add(n as u64).ok_or_else(|| invalid("archive length overflow"))?;
    }
    Ok((total, h.finalize().to_hex().to_string()))
}
fn check(path: &Path, entry: &Entry) -> io::Result<()> {
    let mut f = regular(path)?;
    if f.metadata()?.len() != entry.bytes || hash_copy(&mut f, io::sink())?.1 != entry.digest {
        return Err(invalid("archive file differs from sealed bytes"));
    }
    Ok(())
}
fn copy_to(source: &Path, dest: &Path, expected: Option<&Entry>) -> io::Result<(u64, String)> {
    let dir = dest.parent().ok_or_else(|| invalid("missing archive directory"))?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    let (bytes, digest) = hash_copy(&mut regular(source)?, tmp.as_file_mut())?;
    if expected.is_some_and(|e| e.bytes != bytes || e.digest != digest) {
        return Err(invalid("backup failed its pinned digest"));
    }
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(dest) {
        Ok(_) => File::open(dir)?.sync_all()?,
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            if hash_copy(&mut regular(dest)?, io::sink())? != (bytes, digest.clone()) {
                return Err(invalid("conflicting archive destination"));
            }
        }
        Err(e) => return Err(e.error),
    }
    Ok((bytes, digest))
}
fn names(claim: Hash64) -> [String; 3] {
    [format!("original-{claim}.tiles"), format!("original-{claim}.jsonl"), format!("panel-{claim}.jsonl")]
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
    if raw.len() > 4096 { return Err(invalid("oversized archive inventory")); }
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

struct Archive {
    dir: PathBuf,
    cold: PathBuf,
    pin: PathBuf,
    claim: Hash64,
    genesis: Hash64,
}
impl Archive {
    fn open(a: &Args) -> io::Result<Self> {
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

    fn lock(&self) -> io::Result<File> {
        use std::os::fd::AsRawFd;
        let file = File::open(&self.dir)?;
        // Operator jobs serialize save/restore/unlink. Producers use immutable
        // noclobber publication, so a new filename is never selected by this GC.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(file)
    }

    fn save(&self) -> io::Result<String> {
        let _guard = self.lock()?;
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

    fn restore(&self, expected: Option<&str>) -> io::Result<()> {
        let _guard = self.lock()?;
        let pin = self.inventory_at(&self.dir)?;
        if let Some(digest) = expected {
            if digest.len() != 128 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(invalid("invalid archive inventory digest"));
            }
            match regular(&pin) {
                Ok(mut file) => {
                    if file.metadata()?.len() > 4096 || !hash_copy(&mut file, io::sink())?.1.eq_ignore_ascii_case(digest) {
                        return Err(invalid("local inventory differs from supplied digest"));
                    }
                }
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
        for e in &self.decode(&inventory_bytes(&pin)?)?.entries {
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

    fn gc(&self) -> io::Result<()> {
        let _guard = self.lock()?;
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
            match check(&path, &e) {
                Ok(()) => fs::remove_file(path)?,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
            }
        }
        File::open(&self.dir)?.sync_all()
    }
}

pub async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let archive = Archive::open(&args).map_err(|e| CliError::generic(e.to_string()))?;
    let action = args.action;
    if let Action::Gc = action {
        let reader = crate::palw_derived::connect(ctx).await?;
        let query = kaspa_rpc_core::GetPalwCourtStateRequest {
            claim_hex: args.claim.to_string(),
            batch_open: "archive-release".into(),
            ..Default::default()
        };
        let reply = reader.client.get_palw_court_state(query).await;
        let _ = reader.client.disconnect().await;
        let r = reply.map_err(|e| CliError::connection(e.to_string()))?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Release {
            kind: String,
            version: u32,
            claim_id: Hash64,
            genesis: Hash64,
            release: bool,
            finalized_anchor: Hash64,
            original_block: Option<Hash64>,
            award_block: Option<Hash64>,
        }
        let view: Release =
            serde_json::from_str(&r.view_json).map_err(|_| CliError::generic("missing authenticated release response"))?;
        if !r.available
            || !r.found
            || view.version != 1
            || view.kind != "palwCourtArchiveRelease"
            || view.genesis != args.genesis
            || view.claim_id != args.claim
            || !view.release
            || view.finalized_anchor == Hash64::default()
            || view.original_block.is_none()
            || view.award_block.is_none()
        {
            return Err(CliError::generic("finalized and current state do not both confirm archive release"));
        }
    }
    let expected = args.inventory_digest;
    let saved_digest = tokio::task::spawn_blocking(move || match action {
        Action::Save => archive.save().map(Some),
        Action::Restore => archive.restore(expected.as_deref()).map(|_| None),
        Action::Gc => archive.gc().map(|_| None),
    })
    .await
    .map_err(|e| CliError::generic(e.to_string()))?
    .map_err(|e| CliError::generic(e.to_string()))?;
    println!("{}", serde_json::json!({"claim":args.claim,"genesis":args.genesis,"operation":format!("{action:?}"),"inventoryDigest":saved_digest}));
    Ok(())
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
    fn conflicting_backup_retains_source_and_restore_rebinds_the_panel_alias() {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let claim = Hash64::from_bytes([1; 64]);
        let genesis = Hash64::from_bytes([2; 64]);
        let a = Archive::open(&Args {
            action: Action::Save,
            claim,
            genesis,
            directory: dirs[0].path().into(),
            backup: dirs[1].path().into(),
            inventory_digest: None,
        })
        .unwrap();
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
        assert!(a.gc().is_err());
        assert!(a.dir.join(&tiles).exists());
        fs::write(&cold_pin, original_pin).unwrap();
        fs::write(a.cold.join(&panel), b"other").unwrap();
        assert!(a.gc().is_err());
        assert!(a.dir.join(&tiles).exists());
        fs::write(a.cold.join(&panel), b"panel").unwrap();
        a.gc().unwrap();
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
