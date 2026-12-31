//! Native bootstrap reader shared by normal public and isolated nodes. Inputs contain paths and content pins.
//! Actual bytes are read from each of the four predecessor DB and journal directories.
use kaspa_consensus::model::stores::gc2_bootstrap::{self, AuditReport, InventoryEvent, Source};
use kaspa_consensus_core::{
    Hash64,
    config::{
        gc2_input::{read_pinned_bytes, sha256_reader},
        params::Params,
    },
    palw_gc2::profile::Gc2Profile,
};
#[cfg(unix)]
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::ProviderArchiveV1;
use serde::Deserialize;
use std::{cell::RefCell, io::Write};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Inputs {
    #[serde(default)]
    inventory_report: Option<PathBuf>,
    version: u16,
    journal_baseline: PathBuf,
    journal_baseline_sha256: String,
    sources: [Source; 4],
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Baseline {
    checkpoint: Point,
    verified_peers: usize,
    journals: BTreeMap<String, Vec<Entry>>,
}
#[derive(Deserialize)]
struct Point {
    block: Hash64,
    genesis: Hash64,
    params: String,
    schedule: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: PathBuf,
    bytes: u64,
    sha256: String,
}
fn bad(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
fn visit(root: &Path, dir: &Path, seen: &mut BTreeSet<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            visit(root, &path, seen)?
        } else if ty.is_file() {
            let rel = path.strip_prefix(root).map_err(bad)?;
            if !seen.insert(rel.to_owned()) {
                return Err(bad("duplicate journal path"));
            }
        } else {
            return Err(bad("source journal contains a link or unsupported file"));
        }
    }
    Ok(())
}
#[cfg(test)]
fn verify_journal(root: &Path, rows: &[Entry]) -> io::Result<()> {
    journal_files(root, rows, |_, _, _| Ok(()))
}
fn journal_files(
    root: &Path,
    rows: &[Entry],
    mut emit: impl FnMut(&Path, &'static str, serde_json::Value) -> io::Result<()>,
) -> io::Result<()> {
    let mut failures = 0usize;
    let mut files = BTreeSet::new();
    let scan = root
        .canonicalize()
        .and_then(|p| if p == root { visit(root, root, &mut files) } else { Err(bad("noncanonical journal root")) });
    if let Err(e) = scan {
        failures += 1;
        emit(root, "unavailable", serde_json::json!({"error":e.to_string()}))?;
    }
    if rows.is_empty() {
        return Err(bad("original baseline has no signing journal files"));
    }
    let mut expected = BTreeSet::new();
    for row in rows {
        let safe = row.path.components().all(|p| matches!(p, Component::Normal(_))) && !row.path.as_os_str().is_empty();
        let check = (|| -> io::Result<(u64, String)> {
            if !safe || !expected.insert(row.path.clone()) {
                return Err(bad("invalid or duplicate original journal path"));
            }
            files.remove(&row.path);
            let path = root.join(&row.path);
            if path.canonicalize()? != path {
                return Err(bad("original journal file is noncanonical"));
            }
            let file = fs::File::open(&path)?;
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err(bad("journal member is not a regular file"));
            }
            Ok((meta.len(), sha256_reader(file)?))
        })();
        let (status, observed) = match check {
            Ok((size, digest)) => {
                let ok = size == row.bytes && digest == row.sha256;
                (if ok { "verified" } else { "invalid" }, serde_json::json!({"bytes":size,"sha256":digest}))
            }
            Err(e) => (
                if e.kind() == io::ErrorKind::NotFound { "missing" } else { "unavailable" },
                serde_json::json!({"error":e.to_string()}),
            ),
        };
        if status != "verified" {
            failures += 1;
        }
        emit(&row.path, status, serde_json::json!({"expectedBytes":row.bytes,"expectedSha256":row.sha256,"observed":observed}))?;
    }
    for extra in files {
        failures += 1;
        emit(&extra, "unexpected", serde_json::Value::Null)?;
    }
    if failures == 0 { Ok(()) } else { Err(bad(format!("{failures} original journal checks failed"))) }
}
/// New files only. Without a named destination the existing aggregate JSON stays
/// on stdout and the versioned per-obligation stream goes to stderr.
enum Output {
    File(fs::File),
    Stderr(io::Stderr),
}
impl Output {
    fn emit(&mut self, event: &InventoryEvent) -> io::Result<()> {
        let dest: &mut dyn Write = match self {
            Self::File(f) => f,
            Self::Stderr(s) => s,
        };
        serde_json::to_writer(&mut *dest, event)?;
        dest.write_all(b"\n")?;
        if event.class == "inventoryComplete" {
            dest.flush()?;
            if let Self::File(f) = self {
                f.sync_all()?;
            }
        }
        Ok(())
    }
}
pub fn audit(configured: &Params, profile: Gc2Profile, path: &Path, pin: &str, activate: bool) -> Result<Vec<AuditReport>, String> {
    let legacy = if let Some(activation) = profile.public_activation() {
        activation.validate_current(configured).map_err(|why| format!("invalid public bootstrap configuration: {why:?}"))?;
        configured.public_gc2_predecessor().ok_or("missing exact public predecessor")?
    } else {
        configured
    };
    let raw = read_pinned_bytes(path, pin, 128 << 10)?;
    let input: Inputs = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    if input.version != 1 {
        return Err("unknown four-DB inventory version".into());
    }
    let output = RefCell::new(match &input.inventory_report {
        Some(path) => Output::File(
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| format!("create inventory report {}: {e}", path.display()))?,
        ),
        None => Output::Stderr(io::stderr()),
    });
    let prior = (|| -> Result<Baseline, String> {
        let raw = read_pinned_bytes(&input.journal_baseline, &input.journal_baseline_sha256, 64 << 20)?;
        let prior: Baseline = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        if prior.verified_peers != 4
            || prior.journals.len() != 4
            || prior.checkpoint.block != profile.manifest().bootstrap.block
            || prior.checkpoint.genesis != legacy.genesis.hash
            || prior.checkpoint.params != legacy.consensus_params_id().to_string()
            || prior.checkpoint.schedule != legacy.consensus_schedule_id().to_string()
        {
            return Err("signing journal baseline differs from original four-DB checkpoint/schedule".into());
        }
        Ok(prior)
    })();
    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        legacy.net.to_string().as_bytes(),
        Some(legacy.genesis.hash),
    );
    gc2_bootstrap::audit_four_with_inventory(
        configured,
        profile,
        &input.sources,
        activate,
        |index, dir, checkpoint| {
            let prior = prior.as_ref().map_err(bad)?;
            let entries = prior.journals.get(&(index + 1).to_string()).ok_or_else(|| bad("original journal inventory missing"))?;
            journal_files(dir, entries, |path, status, observed| {
                output.borrow_mut().emit(&InventoryEvent {
                    version: 1,
                    database: index + 1,
                    class: "journalMember",
                    subject: Some(checkpoint),
                    status,
                    source: serde_json::json!({"directory":dir,"member":path}),
                    observed,
                })
            })
        },
        |index, dir, genesis, close, slot, claim, work| {
            let record = |class, status, source, observed| {
                output.borrow_mut().emit(&InventoryEvent {
                    version: 1,
                    database: index + 1,
                    class,
                    subject: Some(claim),
                    status,
                    source,
                    observed,
                })
            };
            for (class, name) in [
                ("qf1OpeningJournal", Some(format!("original-{claim}.jsonl"))),
                ("qf1OpeningTiles", work.local_cache_until.map(|_| format!("original-{claim}.tiles"))),
            ] {
                let Some(name) = name else {
                    continue;
                };
                let path = dir.join(name);
                let (status, found) = match fs::symlink_metadata(&path) {
                    Ok(m) => ("located", serde_json::json!({"bytes":m.len(),"regularFile":m.is_file()})),
                    Err(e) => (
                        if e.kind() == io::ErrorKind::NotFound { "missing" } else { "unavailable" },
                        serde_json::json!({"error":e.to_string()}),
                    ),
                };
                record(
                    class,
                    status,
                    serde_json::json!({"path":path,"sourceClose":close,"slot":slot,"counts":work.counts,"roots":work.roots,
                    "originalBlock":work.original_block,"localCacheUntil":work.local_cache_until}),
                    found,
                )?;
            }
            if dir.canonicalize()? != dir {
                return Err(bad("provider archive is not at the specified canonical location"));
            }
            #[cfg(unix)]
            {
                let archive = ProviderArchiveV1::from_local(dir, genesis, close, slot, claim, work)?;
                archive.validate(dir, chain, work)?;
                record(
                    "qf1VerifiedArchiveFiles",
                    "verified",
                    serde_json::json!({"directory":dir,"close":close,"slot":slot}),
                    serde_json::json!({
                "journalBytes":archive.journal.bytes,"journalDigest":archive.journal.digest,
                "tileBytes":archive.tiles.as_ref().map(|r|r.bytes),"tileDigest":archive.tiles.as_ref().map(|r|r.digest)}),
                )?;
                Ok(archive.commitment())
            }
            #[cfg(not(unix))]
            {
                let _ = (chain, genesis);
                Err(io::Error::new(io::ErrorKind::Unsupported, "verifying provider custody requires Unix"))
            }
        },
        &mut crate::palw_panel::gc2_predecessor_capture::OriginalCaptureReader,
        |event| output.borrow_mut().emit(&event),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_bootstrap_refuses_drill_before_any_key_export() {
        for requested in 0..3 {
            let mut public = crate::args::Args::default();
            match requested {
                0 => public.palw_gc2_bootstrap_inputs = Some("/tmp/reviewed-input.json".into()),
                1 => public.palw_gc2_bootstrap_inputs_sha256 = Some("aa".repeat(32)),
                _ => public.palw_gc2_bootstrap_audit_only = true,
            }
            assert!(validate_startup_args(&public).is_ok());
            let mut salt = public.clone();
            salt.palw_drill_genesis_salt = Some("01".repeat(32));
            assert!(validate_startup_args(&salt).is_err());
            let mut export = public;
            export.palw_drill_write_keyring = Some("/tmp/existing-drill-export".into());
            assert!(validate_startup_args(&export).is_err());
        }
        let mut ordinary_drill = crate::args::Args::default();
        ordinary_drill.palw_drill_genesis_salt = Some("01".repeat(32));
        ordinary_drill.palw_drill_write_keyring = Some("/tmp/existing-drill-export".into());
        assert!(validate_startup_args(&ordinary_drill).is_ok());
    }

    #[test]
    fn four_db_audit_requires_exact_original_journal_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("saved"), b"abc").unwrap();
        let row = Entry { path: "saved".into(), bytes: 3, sha256: sha256_reader(&b"abc"[..]).unwrap() };
        assert!(verify_journal(&root, std::slice::from_ref(&row)).is_ok());
        fs::write(root.join("saved"), b"abd").unwrap();
        assert!(verify_journal(&root, std::slice::from_ref(&row)).is_err());
        fs::write(root.join("saved"), b"abc").unwrap();
        fs::write(root.join("new"), b"").unwrap();
        assert!(verify_journal(&root, std::slice::from_ref(&row)).is_err());
    }

    #[test]
    fn every_missing_changed_and_unexpected_journal_member_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("changed"), b"bad").unwrap();
        fs::write(root.join("extra"), b"bytes").unwrap();
        let rows: Vec<_> = ["first", "second", "changed"]
            .iter()
            .map(|path| Entry { path: PathBuf::from(*path), bytes: 3, sha256: sha256_reader(&b"abc"[..]).unwrap() })
            .collect();
        let mut observed = BTreeMap::new();
        assert!(
            journal_files(&root, &rows, |p, status, _| {
                observed.insert(p.to_owned(), status);
                Ok(())
            })
            .is_err()
        );
        for name in ["first", "second"] {
            assert_eq!(observed.get(Path::new(name)), Some(&"missing"));
        }
        assert_eq!(observed.get(Path::new("changed")), Some(&"invalid"));
        assert_eq!(observed.get(Path::new("extra")), Some(&"unexpected"));
    }
}

/// Reject a mixed public audit/drill invocation before the existing drill
/// preflight can export keys or exit successfully without doing this audit.
pub(crate) fn validate_startup_args(args: &crate::args::Args) -> Result<(), String> {
    let requested = args.palw_gc2_bootstrap_inputs.is_some()
        || args.palw_gc2_bootstrap_inputs_sha256.is_some()
        || args.palw_gc2_bootstrap_audit_only;
    if requested && (args.palw_drill_genesis_salt.is_some() || args.palw_drill_write_keyring.is_some()) {
        return Err("public GC2 bootstrap inputs/audit cannot be combined with drill genesis or keyring export".into());
    }
    Ok(())
}

/// Normal startup owns the bootstrap proof in the same process that will open
/// consensus. Neither an earlier report nor another process can install it.
/// Returns true only after a requested read-only inventory has completed.
pub(crate) fn audit_startup(params: &Params, input: Option<&str>, pin: Option<&str>, audit_only: bool) -> Result<bool, String> {
    let profile = params.isolated_gc2_profile().filter(|p| p.public_activation_id().is_some());
    let Some(profile) = profile else {
        if input.is_some() || pin.is_some() || audit_only {
            return Err("public GC2 bootstrap inputs require an explicitly validated public activation".into());
        }
        return Ok(false);
    };
    let (Some(input), Some(pin)) = (input, pin) else {
        return Err("configured public GC2 activation requires both bootstrap inputs and their SHA256 pin in this node process".into());
    };
    let reports = audit(params, profile, Path::new(input), pin, !audit_only)?;
    kaspa_core::info!(
        "public GC2 predecessor inventory completed for {} independent native databases; activation proof installed: {}",
        reports.len(),
        !audit_only
    );
    Ok(audit_only)
}
