//! **The retention janitor: a node's `palw-retention/` is pruned whatever the node was started as.**
//!
//! A producer writes an attempt capture for every block it publishes (~0.8 GB on a graph-v5 class)
//! and a free-prompt capture for every claim it executes; a panel keeps the materials it verified
//! under `foreign/`. The prune used to run only inside the producer's draw loop, so a node started
//! without `--palw-produce` — a panel seat, a producer restarted as one, a node still syncing —
//! kept every file it had, and once a Qwen3.6 draw took a minute instead of eighteen a producer wrote
//! ~30 GB an hour (2026-09-12: C's 387 GB filled in under two hours). A node an operator joins with
//! has a small SSD. So this runs on every ConsensusV2 node, once a minute from startup, with no flag:
//!
//! * **The time rule** ([`crate::palw_producer::retained_capture_prune_due_v1`]): an attempt capture
//!   goes at `--palw-attempt-retention-minutes` (60 by default), a free-prompt capture at 48 h and
//!   never while the chain can still ask about it — past `palw_rcore_plus` that includes a `Final`
//!   claim a data-availability session can still open on (ADR-0152 DA-8; P2-7), until its
//!   `trace_retention_daa`.
//! * **The space rule**: while the volume has less free than [`retention_reserve_bytes_v1`],
//!   unowed attempt captures go oldest first, then unowed foreign copies. Every capture the chain
//!   can still demand is pinned under both rules. A possible future replay does not discharge the
//!   accepted obligation to retain committed material. Insufficient space is reported to the node;
//!   the janitor cannot create space by silently breaking an existing obligation.
//!
//! A capture is classified by its own bytes — `FPC1` opens the free-prompt envelope, anything else is
//! the attempt lane's bare capture — so a capture whose block the chain has not accepted yet, or never
//! will, is classified the same way as one it holds.

mod retire;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kaspa_consensus_core::palw_state_v2::{PalwClaimPhaseV2, PalwClaimSourceV2};
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::{
    info,
    task::service::{AsyncService, AsyncServiceFuture},
    trace, warn,
};
use kaspa_hashes::Hash64;

const PALW_RETENTION: &str = "palw-retention";

/// The floor of the space rule: never let the retention volume's free space fall under 8 GiB …
pub(crate) const PALW_RETENTION_MIN_FREE_BYTES: u64 = 8 << 30;
/// … or under this share of the volume, in permille, whichever is larger.
pub(crate) const PALW_RETENTION_MIN_FREE_PERMILLE: u64 = 50;
/// A `.partial` file is a write in progress; one older than this was abandoned (a crash, an ENOSPC)
/// and is removed.
const PALW_RETENTION_PARTIAL_HORIZON: Duration = Duration::from_secs(3600);
/// How often the janitor looks.
const PALW_RETENTION_PERIOD: Duration = Duration::from_secs(60);
/// The free-prompt capture's envelope magic (`palw_fp_capture_encode_v1`).
const FP_CAPTURE_MAGIC: &[u8; 4] = b"FPC1";
const ATTEMPT_PRESSURE_GRACE_MAGIC: &[u8; 4] = b"APG1";
const ATTEMPT_PRESSURE_GRACE_EXTENSION: &str = "attempt-pressure";
const ATTEMPT_PRESSURE_GRACE_BYTES: usize = 4 + 64 + 64 + 40;

// Lead and rider publications stay registered through their in-process handoff.
// The guard can cross asynchronous submission without holding the mutex.
static RETENTION_PASS: Mutex<()> = Mutex::new(());
static ACTIVE_ATTEMPT_PUBLICATIONS: Mutex<std::collections::BTreeMap<Hash64, usize>> = Mutex::new(std::collections::BTreeMap::new());

pub(crate) struct AttemptPublicationGuard(Hash64);

pub(crate) fn pin_attempt_publication(claim: Hash64) -> AttemptPublicationGuard {
    *ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap().entry(claim).or_default() += 1;
    AttemptPublicationGuard(claim)
}

/// Mirror the panel's live duties in the same registry used by the node
/// janitor. Acquire new pins before retiring the prior duty set.
#[derive(Default)]
pub(crate) struct PanelPins(std::collections::BTreeMap<Hash64, AttemptPublicationGuard>);

impl PanelPins {
    pub(crate) fn insert(&mut self, claim: Hash64) {
        self.0.entry(claim).or_insert_with(|| pin_attempt_publication(claim));
    }
    pub(crate) fn extend(&mut self, claims: impl IntoIterator<Item = Hash64>) {
        for claim in claims {
            self.insert(claim);
        }
    }
    pub(crate) fn replace(&mut self, live: &std::collections::HashSet<Hash64>) {
        self.extend(live.iter().copied());
        self.0.retain(|id, _| live.contains(id));
    }
    pub(crate) fn claims(&self) -> std::collections::HashSet<Hash64> {
        self.0.keys().copied().collect()
    }
}

pub(crate) fn pin_retained_path(path: &Path) -> Option<AttemptPublicationGuard> {
    path.file_stem()?.to_str()?.parse().ok().map(pin_attempt_publication)
}

pub(crate) fn read_retained(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let _reader = pin_retained_path(path.as_ref());
    std::fs::read(path)
}

/// A range reader can outlive the request that opened it. Keep the claim
/// pinned until the backend drops its last Arc, including on cancellation.
pub(crate) struct RetainedReader {
    file: misaka_palw_base0::flat_public_source::Base0OriginalCaptureFileV1,
    _reader: Option<AttemptPublicationGuard>,
}

impl RetainedReader {
    pub(crate) fn open_v1(path: &Path) -> Result<Self, String> {
        let reader = pin_retained_path(path);
        let file = misaka_palw_base0::flat_public_source::Base0OriginalCaptureFileV1::open_v1(path)?;
        Ok(Self { file, _reader: reader })
    }
}

impl kaspa_consensus_core::palw_backend::PalwOriginalCaptureReaderV1 for RetainedReader {
    fn len_v1(&self) -> u64 {
        self.file.len_v1()
    }
    fn read_v1(&self, offset: u64, length: u32) -> Result<Vec<u8>, String> {
        self.file.read_v1(offset, length)
    }
}

impl AttemptPublicationGuard {
    pub(crate) fn claim(&self) -> Hash64 {
        self.0
    }
}

#[cfg(test)]
pub(crate) fn attempt_publication_is_pinned(claim: Hash64) -> bool {
    ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap().contains_key(&claim)
}

impl Drop for AttemptPublicationGuard {
    fn drop(&mut self) {
        let mut active = ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap();
        let count = active.get_mut(&self.0).expect("publication guard must be registered");
        *count -= 1;
        if *count == 0 {
            active.remove(&self.0);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum RetainedPublication {
    Replace,
    PanelReplace,
    KeepExisting,
    DurableReplace,
}

/// Publish complete bytes from a private staging name in the same directory.
/// Callers retain their claim pin for the full write and publication.
pub(crate) fn publish_retained_file(path: &Path, bytes: &[u8], mode: RetainedPublication) -> std::io::Result<bool> {
    publish_retained_file_with_reservation(path, bytes, mode, |size| {
        crate::palw_producer::reserve_panel_write(path, size)
    })
}

fn exact_retained_bytes(file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<bool> {
    use std::io::Read;
    if file.metadata()?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    let mut buffer = [0; 16 * 1024];
    for expected in bytes.chunks(buffer.len()) {
        if let Err(error) = file.read_exact(&mut buffer[..expected.len()]) {
            if error.kind() == std::io::ErrorKind::UnexpectedEof {
                return Ok(false);
            }
            return Err(error);
        }
        if &buffer[..expected.len()] != expected {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn stage_matching_capture(
    builder: &tempfile::Builder<'_, '_>, dir: &Path, name: &std::ffi::OsStr, bytes: &[u8],
) -> Option<tempfile::NamedTempFile> {
    use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt};
    let sibling_dir = if dir.file_name()? == "foreign" { dir.parent()?.to_owned() } else { dir.join("foreign") };
    let source = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(sibling_dir.join(name)).ok()?;
    let meta = source.metadata().ok()?;
    if !meta.is_file() || meta.len() != bytes.len() as u64 {
        return None;
    }
    // Clone first, then verify the independent inode. Concurrent replacements of the source cannot
    // change the staging bytes. Both retention policies use mtime, which hard links would share.
    let mut clone = clone_retained_file(builder, dir, &source).ok()?;
    if !exact_retained_bytes(clone.as_file_mut(), bytes).ok()? {
        return None;
    }
    clone.as_file().set_modified(std::time::SystemTime::now()).ok()?;
    Some(clone)
}

#[cfg(target_os = "macos")]
fn clone_retained_file(
    builder: &tempfile::Builder<'_, '_>, dir: &Path, source: &std::fs::File,
) -> std::io::Result<tempfile::NamedTempFile> {
    use std::{ffi::CString, fs::File, os::fd::AsRawFd, os::unix::ffi::OsStrExt};
    builder.make_in(dir, |path| {
        let dst = CString::new(path.as_os_str().as_bytes())?;
        // The source fd stays open throughout; the exclusive destination is a fresh private staging name.
        if unsafe { libc::fclonefileat(source.as_raw_fd(), libc::AT_FDCWD, dst.as_ptr(), 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        File::open(path).inspect_err(|_| { let _ = std::fs::remove_file(path); })
    })
}

#[cfg(target_os = "linux")]
fn clone_retained_file(
    builder: &tempfile::Builder<'_, '_>, dir: &Path, source: &std::fs::File,
) -> std::io::Result<tempfile::NamedTempFile> {
    use std::os::fd::AsRawFd;
    let clone = builder.tempfile_in(dir)?;
    // FICLONE snapshots file data into the fresh inode, leaving its permissions and retention clock independent.
    if unsafe { libc::ioctl(clone.as_file().as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(clone)
}

fn publish_retained_file_with_reservation<T>(
    path: &Path,
    bytes: &[u8],
    mode: RetainedPublication,
    reserve_foreign: impl FnOnce(u64) -> std::io::Result<T>,
) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind, Write};
    let dir = path.parent().ok_or_else(|| Error::other("retention directory absent"))?;
    let name = path.file_name().ok_or_else(|| Error::other("retention filename absent"))?;
    let _pin = pin_retained_path(path);
    let is_capture = path.extension().is_some_and(|ext| ext == "material")
        && path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.parse::<Hash64>().is_ok());
    let existing = || std::fs::symlink_metadata(path).map(|meta| meta.is_file());
    let check_existing = || {
        let mut file = std::fs::File::open(path)?;
        if is_capture && !exact_retained_bytes(&mut file, bytes)? {
            return Err(Error::new(ErrorKind::InvalidData, "existing claim capture differs from submitted bytes"));
        }
        file.sync_all()?;
        sync_retained_directory(dir)?;
        Ok(false)
    };
    // The producer and replay writers cover replacement staging at their call sites.
    // A foreign capture or answer needs new space only on its first publication.
    let _reservation = if matches!(mode, RetainedPublication::KeepExisting) {
        match existing() {
            Ok(true) => return check_existing(),
            Ok(false) => return Err(Error::new(ErrorKind::AlreadyExists, "retained path is not a regular file")),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Some(reserve_foreign(bytes.len() as u64)?)
    } else if matches!(mode, RetainedPublication::PanelReplace) {
        Some(reserve_foreign(bytes.len() as u64)?)
    } else {
        None
    };
    std::fs::create_dir_all(dir)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(name).suffix(".partial");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let clone = is_capture.then(|| stage_matching_capture(&builder, dir, name, bytes)).flatten();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let clone: Option<tempfile::NamedTempFile> = None;
    let pending = if let Some(clone) = clone {
        clone
    } else {
        let mut pending = builder.tempfile_in(dir)?;
        pending.write_all(bytes)?;
        pending
    };
    pending.as_file().sync_all()?;
    if matches!(mode, RetainedPublication::KeepExisting) {
        return match pending.persist_noclobber(path) {
            Ok(_) => sync_retained_directory(dir).map(|_| true),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists && matches!(existing(), Ok(true)) => check_existing(),
            Err(e) => Err(e.error),
        };
    }
    pending.persist(path).map_err(|e| e.error)?;
    sync_retained_directory(dir)?;
    Ok(true)
}

fn sync_retained_directory(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(dir)?.sync_all()?;
        if let Some(parent) = dir.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::File::open(parent)?.sync_all()?;
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Reuse an exact replay without staging a second copy under storage pressure.
/// Re-sync the file and directory in case an earlier publication failed there.
pub(crate) fn ensure_retained_replay<T>(
    path: &Path,
    bytes: &[u8],
    reserve: impl FnOnce() -> std::io::Result<T>,
) -> std::io::Result<bool> {
    use std::io::ErrorKind;

    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() == bytes.len() as u64 => {
            let snapshot = RetainedFileV1::new(path.to_path_buf(), &meta);
            let mut file = std::fs::File::open(path)?;
            if snapshot.matches(&file.metadata()?) {
                if exact_retained_bytes(&mut file, bytes)? && snapshot.matches(&file.metadata()?) {
                    file.sync_all()?;
                    let dir = path.parent().ok_or_else(|| std::io::Error::other("replay directory absent"))?;
                    sync_retained_directory(dir)?;
                    if std::fs::symlink_metadata(path).is_ok_and(|meta| snapshot.matches(&meta)) {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(meta) if !meta.is_file() => return Err(std::io::Error::other("replay path is not a regular file")),
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let _storage = reserve()?;
    publish_retained_file(path, bytes, RetainedPublication::DurableReplace)
}

/// **The free space the space rule keeps**: `max(8 GiB, 5 % of the volume)`.
pub(crate) fn retention_reserve_bytes_v1(total_bytes: u64) -> u64 {
    RETENTION_MARGIN.bytes(total_bytes)
}

pub(crate) const RETENTION_MARGIN: kaspa_utils::storage_budget::VolumeMargin = kaspa_utils::storage_budget::VolumeMargin {
    minimum: PALW_RETENTION_MIN_FREE_BYTES,
    permille: PALW_RETENTION_MIN_FREE_PERMILLE as u16,
};

/// What one retained claim — its `.material` and `.answer`, or one foreign copy — costs, and what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedClaimV1 {
    pub claim: Hash64,
    pub files: Vec<RetainedFileV1>,
    pub bytes: u64,
    /// The age of the youngest file, or None if any file has unknown age.
    pub age: Option<Duration>,
    pub kind: RetainedKindV1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedFileV1 {
    path: PathBuf,
    bytes: u64,
    version: Option<FileVersion>,
}

#[cfg(unix)]
type FileVersion = (u64, u64, i64, i64);
#[cfg(not(unix))]
type FileVersion = (std::time::SystemTime, std::time::SystemTime);

impl RetainedFileV1 {
    fn version(meta: &std::fs::Metadata) -> Option<FileVersion> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some((meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()))
        }
        #[cfg(not(unix))]
        {
            Some((meta.created().ok()?, meta.modified().ok()?))
        }
    }

    pub(crate) fn new(path: PathBuf, meta: &std::fs::Metadata) -> Self {
        Self { path, bytes: meta.len(), version: Self::version(meta) }
    }

    /// Serialize the final file check with in-process publishers.
    pub(crate) fn unlink_if_current(&self, claim: Option<Hash64>) -> bool {
        let active = ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap();
        if claim.is_some_and(|claim| active.contains_key(&claim)) {
            return false;
        }
        std::fs::symlink_metadata(&self.path).is_ok_and(|meta| self.matches(&meta)) && std::fs::remove_file(&self.path).is_ok()
    }

    fn matches(&self, meta: &std::fs::Metadata) -> bool {
        meta.is_file() && meta.len() == self.bytes && self.version.is_some() && Self::version(meta) == self.version
    }
}

fn attempt_capture_identity(meta: &std::fs::Metadata) -> Option<[u8; 40]> {
    #[cfg(unix)]
    let (dev, ino, ctime, ctime_ns) = RetainedFileV1::version(meta)?;
    #[cfg(unix)]
    let identity = [meta.len(), dev, ino, ctime as u64, ctime_ns as u64];
    #[cfg(not(unix))]
    let identity = {
        let (created, modified) = RetainedFileV1::version(meta)?;
        let epoch = std::time::SystemTime::UNIX_EPOCH;
        let created = created.duration_since(epoch).ok()?;
        let modified = modified.duration_since(epoch).ok()?;
        [meta.len(), created.as_secs(), u64::from(created.subsec_nanos()), modified.as_secs(), u64::from(modified.subsec_nanos())]
    };
    let mut bytes = [0u8; 40];
    for (out, value) in bytes.chunks_exact_mut(8).zip(identity) {
        out.copy_from_slice(&value.to_le_bytes());
    }
    Some(bytes)
}

pub(crate) fn attempt_pressure_grace_disk_quote_v1(material: &Path) -> std::io::Result<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(std::fs::symlink_metadata(material)?.blksize().max(4 << 10))
    }
    #[cfg(not(unix))]
    {
        let _ = material;
        Ok(64 << 10)
    }
}

pub(crate) fn stage_attempt_pressure_grace_v1(
    material: &Path,
    publication: &AttemptPublicationGuard,
    carrier: Hash64,
    material_bytes: u64,
) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(material)?;
    let claim = material.file_stem().and_then(|stem| stem.to_str()).and_then(|stem| stem.parse::<Hash64>().ok());
    if !meta.is_file()
        || meta.len() != material_bytes
        || material_bytes == 0
        || carrier == Hash64::default()
        || material.extension().is_none_or(|ext| ext != "material")
        || claim != Some(publication.claim())
    {
        return Err(std::io::Error::other("the model attempt capture or carrier is not ready for publication"));
    }
    let identity =
        attempt_capture_identity(&meta).ok_or_else(|| std::io::Error::other("the attempt capture identity is unavailable"))?;
    let mut frame = [0; ATTEMPT_PRESSURE_GRACE_BYTES];
    frame[..4].copy_from_slice(ATTEMPT_PRESSURE_GRACE_MAGIC);
    frame[4..68].copy_from_slice(&publication.claim().as_bytes());
    frame[68..132].copy_from_slice(&carrier.as_bytes());
    frame[132..].copy_from_slice(&identity);
    publish_retained_file(&material.with_extension(ATTEMPT_PRESSURE_GRACE_EXTENSION), &frame, RetainedPublication::DurableReplace)
        .map(|_| ())
}

// This is a local pressure grace, never an acceptance witness. A missing or
// damaged sidecar supplies no grace. The claim's native obligation is checked
// separately, and the marker cannot refresh the material's original age.
fn attempt_pressure_grace_v1(row: &RetainedClaimV1, now: std::time::SystemTime, horizon: Duration) -> bool {
    use std::io::Read;
    if row.kind != RetainedKindV1::Attempt || row.age.is_none_or(|age| age >= horizon) {
        return false;
    }
    let Some(material) = row.files.iter().find(|file| file.path.extension().is_some_and(|ext| ext == "material")) else {
        return false;
    };
    let path = material.path.with_extension(ATTEMPT_PRESSURE_GRACE_EXTENSION);
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let Ok(mut file) = options.open(path) else { return false };
    let mut frame = [0; ATTEMPT_PRESSURE_GRACE_BYTES];
    if !file.metadata().is_ok_and(|meta| meta.is_file() && meta.len() == frame.len() as u64)
        || file.read_exact(&mut frame).is_err()
        || !file.read(&mut [0]).is_ok_and(|n| n == 0)
        || &frame[..4] != ATTEMPT_PRESSURE_GRACE_MAGIC
        || frame[4..68] != row.claim.as_bytes()
        || frame[68..132].iter().all(|&byte| byte == 0)
    {
        return false;
    }
    std::fs::symlink_metadata(&material.path).is_ok_and(|meta| {
        material.matches(&meta)
            && attempt_capture_identity(&meta).is_some_and(|identity| frame[132..] == identity)
            && meta.modified().ok().and_then(|at| now.duration_since(at).ok()).is_some_and(|age| age < horizon)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetainedKindV1 {
    /// The capture header could not be read. Keep all files of this claim.
    Unknown,
    /// This node's own attempt capture: re-made by replaying the block's job when a court asks.
    Attempt,
    /// This node's own free-prompt capture (`FPC1`): the one copy anywhere.
    FreePrompt,
    /// A material this seat verified for another producer (`foreign/`): a copy, re-verified by replay.
    Foreign,
}

/// **The chain's view of a retained claim at the tip**, as the prune reads it: its source and phase,
/// and whether R-core's data-availability court can still demand a unit of it — `da_owed`, past
/// `palw_rcore_plus` only: [`kaspa_consensus_core::palw_da_rcore_v1::palw_da_material_owed_v1`]
/// (ADR-0152 DA-8; Phase 2, P2-7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedChainViewV1 {
    pub source: PalwClaimSourceV2,
    pub phase: PalwClaimPhaseV2,
    pub da_owed: bool,
}

/// **Which retained claims go now**, as indexes into `claims`, and how many bytes the space rule still
/// could not free. Pure: `chain` is the claim's view at the tip (`None` = unknown), and
/// `free`/`reserve` are the volume's free bytes and the floor the space rule keeps.
///
/// **P2-7 (ADR-0152 DA-4, DA-7, X7):** past `palw_rcore_plus` a session opens on a `Final` claim too
/// (`FinalRow`: a default is S3, the row burned and `min(25% · C, 3 G)`), so a free-prompt capture —
/// the one copy anywhere — is never due while `da_owed`, whatever its phase; and under the space
/// rule the foreign copies a session can still demand are pinned alongside the producer's own committed capture. A covering signer answers from
/// its copy; potential replay does not replace this accepted retention obligation.
#[allow(dead_code)] // dormant or test-only: kept, not yet wired to a caller in this build
pub(crate) fn retention_prune_plan_v1(
    claims: &[RetainedClaimV1],
    chain: impl Fn(&Hash64) -> Option<RetainedChainViewV1>,
    attempt_horizon: Duration,
    free: u64,
    reserve: u64,
) -> (Vec<usize>, u64) {
    retention_prune_plan_with_material_v1(claims, |row| chain(&row.claim), |_| Ok(false), attempt_horizon, free, reserve)
}

/// The material oracle also covers kernel/provider subjects without native
/// claim rows. Only a successful read can clear a material obligation.
fn retention_prune_plan_with_material_v1(
    claims: &[RetainedClaimV1],
    chain: impl Fn(&RetainedClaimV1) -> Option<RetainedChainViewV1>,
    material_owed: impl Fn(&RetainedClaimV1) -> Result<bool, String>,
    attempt_horizon: Duration,
    free: u64,
    reserve: u64,
) -> (Vec<usize>, u64) {
    plan_retention_for_horizons(claims, chain, |row| GcCheck::unattributed(material_owed(row)), attempt_horizon,
                                crate::palw_producer::PALW_RETENTION_HORIZON, free, reserve, &mut ReclaimInventory::default())
}

// Local pins short-circuit the oracle. Never infer a branch from the pass clock.
enum GcCheck {
    Publication,
    PressureGrace,
    Oracle(Result<kaspa_consensus_core::api::PalwMaterialGcObservationV1, String>),
}

impl GcCheck {
    fn unattributed(result: Result<bool, String>) -> Self {
        Self::Oracle(result.map(|held| (held, None, "unattributed")))
    }

    fn hold(self, i: usize, row: &RetainedClaimV1, inventory: &mut ReclaimInventory, recheck: bool) -> Option<&'static str> {
        if let Some(trace) = inventory.tracked.get_mut(&i) {
            trace.cuts[usize::from(recheck)] = match &self {
                Self::Oracle(Ok((_, cut, source))) => Some((*cut, *source)),
                Self::Oracle(Err(_)) => Some((None, "unavailable")),
                _ => None,
            };
        }
        match self {
            Self::Publication => Some("publication"),
            Self::PressureGrace => Some("pressure_grace"),
            Self::Oracle(Ok((true, _, _))) => Some("oracle_pinned"),
            Self::Oracle(Ok((false, _, _))) => None,
            Self::Oracle(Err(_)) => {
                inventory.pending(row);
                Some("oracle_unavailable")
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_retention_for_horizons(
    claims: &[RetainedClaimV1],
    chain: impl Fn(&RetainedClaimV1) -> Option<RetainedChainViewV1>,
    material_owed: impl Fn(&RetainedClaimV1) -> GcCheck,
    attempt_horizon: Duration,
    free_prompt_horizon: Duration,
    free: u64,
    reserve: u64,
    inventory: &mut ReclaimInventory,
) -> (Vec<usize>, u64) {
    let mut doomed = Vec::new();
    let mut pressure_candidates = Vec::new();
    let mut freed = 0u64;
    for (i, c) in claims.iter().enumerate() {
        if c.age.is_none() {
            inventory.note(i, "unknown_age", "not_run", "kept");
            continue;
        }
        if let Some(reason) = material_owed(c).hold(i, c, inventory, false) {
            inventory.note(i, reason, "not_run", "kept");
            continue;
        }
        let view = chain(c);
        if view.as_ref().is_some_and(|view| view.da_owed) {
            inventory.note(i, "da_owed", "not_run", "kept");
            continue;
        }
        let due = match c.kind {
            RetainedKindV1::Unknown => {
                inventory.note(i, "unknown_kind", "not_run", "kept");
                continue;
            }
            // The attempt lane's bytes say what the claim is, whatever the chain knows yet.
            RetainedKindV1::Attempt => crate::palw_producer::retained_capture_prune_due_v1(
                c.age,
                Some((&PalwClaimSourceV2::Attempt, &PalwClaimPhaseV2::Provisional)),
                attempt_horizon,
            ),
            RetainedKindV1::FreePrompt => crate::palw_producer::capture_due_with_horizons(
                c.age,
                view.as_ref().map(|view| (&view.source, &view.phase)),
                attempt_horizon,
                free_prompt_horizon,
            ),
            // The panel prunes its foreign copies by age as it writes them; here they only yield space.
            RetainedKindV1::Foreign => false,
        };
        if due {
            doomed.push(i);
            freed = freed.saturating_add(c.bytes);
        } else if free < reserve && c.bytes > 0 && c.kind != RetainedKindV1::FreePrompt {
            pressure_candidates.push(i);
        } else {
            inventory.note(i, "not_due", "not_run", "kept");
        }
    }
    inventory.due_by_age = doomed.len();
    // The space rule picks the oldest eligible attempts first, then eligible
    // foreign copies. DA-owed copies were excluded above in both cases.
    let mut short = reserve.saturating_sub(free.saturating_add(freed));
    if short > 0 {
        pressure_candidates.sort_unstable_by_key(|&i| {
            let c = &claims[i];
            (c.kind == RetainedKindV1::Foreign, std::cmp::Reverse(c.age.unwrap_or(Duration::MAX)), i)
        });
        for &i in &pressure_candidates {
            if short == 0 {
                break;
            }
            doomed.push(i);
            short = short.saturating_sub(claims[i].bytes);
        }
    }
    if inventory.samples.is_some() || !inventory.tracked.is_empty() {
        for &i in &pressure_candidates[doomed.len() - inventory.due_by_age..] {
            inventory.note(i, "pressure_not_needed", "not_run", "kept");
        }
    }
    (doomed, short)
}

// A remaining hard link keeps the inode alive. Cloned extents can also be
// shared, so the budget monitor remeasures the volume before resuming intake.
fn unlink_allocation(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(meta) > 1 {
        return 0;
    }
    kaspa_utils::storage_budget::allocated_bytes(meta)
}

// A local capture has at most two names, its material and its answer. If both
// are the only links, the second successful unlink releases the allocation.
fn capture_unlink_allocation(meta: &std::fs::Metadata, _previous: Option<&RetainedFileV1>) -> u64 {
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(meta) == 2 && _previous.is_some_and(|file| file.matches(meta)) {
        return kaspa_utils::storage_budget::allocated_bytes(meta);
    }
    unlink_allocation(meta)
}

const GC_LOG: &str = "kaspad::palw_retention::gc";

// One representative per fixed decision tuple per pass. No path, material,
// raw error or arbitrary extension is ever copied into the diagnostic.
#[derive(Debug)]
struct GcSample {
    index: usize,
    decision: (&'static str, &'static str, &'static str),
    groups: usize,
}

impl GcSample {
    fn line(&self, claims: &[RetainedClaimV1], pass_daa: u64) -> String {
        let row = &claims[self.index];
        let (plan, recheck, outcome) = self.decision;
        let has = |ext: &str| row.files.iter().any(|f| f.path.extension().is_some_and(|s| s == ext));
        format!(
            "gc_sample pass_virtual_daa={pass_daa} branch=unknown sample_claim={} kind={:?} material={} answer={} replay={} \
             plan={plan} recheck={recheck} outcome={outcome} decision_groups={}",
            row.claim, row.kind, has("material"), has("answer"), has("replay"), self.groups,
        )
    }
}

type GcCut = (Option<(Hash64, u64)>, &'static str);

#[derive(Default)]
struct TrackedGc {
    cuts: [Option<GcCut>; 2],
    decision: Option<(&'static str, &'static str, &'static str)>,
    first_unlink_error: Option<std::io::ErrorKind>,
}

impl TrackedGc {
    fn line(&self, row: &RetainedClaimV1, pass_daa: u64) -> String {
        fn at(cut: Option<GcCut>) -> String {
            match cut {
                Some((Some((sink, daa)), source)) => format!("{source}/{sink}/{daa}"),
                Some((None, source)) => format!("{source}/unknown/unknown"),
                None => "not_run".into(),
            }
        }
        let (plan, recheck, outcome) = self.decision.unwrap_or(("unknown", "unknown", "unobserved"));
        let has = |ext: &str| row.files.iter().any(|f| f.path.extension().is_some_and(|s| s == ext));
        format!(
            "gc_claim pass_virtual_daa={pass_daa} claim={} kind={:?} material={} answer={} replay={} \
             plan={plan} plan_cut={} recheck={recheck} recheck_cut={} outcome={outcome} first_unlink_error={:?}",
            row.claim, row.kind, has("material"), has("answer"), has("replay"),
            at(self.cuts[0]), at(self.cuts[1]), self.first_unlink_error,
        )
    }
}

// Optional, bounded diagnostics only. Match by index so a foreign copy
// and the producer's copy cannot overwrite each other's observations.
type GcTargets = (std::collections::BTreeMap<usize, TrackedGc>, std::collections::BTreeSet<Hash64>);

fn tracked_gc(claims: &[RetainedClaimV1], filter: &str) -> Option<GcTargets> {
    const MAX_IDS: usize = 32;
    let mut ids = std::collections::BTreeSet::new();
    for (index, raw) in filter.split(',').enumerate() {
        if index >= MAX_IDS || raw.len() != 128 || !ids.insert(raw.parse::<Hash64>().ok()?) {
            return None;
        }
    }
    let mut missing = ids.clone();
    let mut tracked = std::collections::BTreeMap::new();
    for (index, row) in claims.iter().enumerate() {
        if ids.contains(&row.claim) {
            missing.remove(&row.claim);
            tracked.insert(index, TrackedGc::default());
        }
    }
    Some((tracked, missing))
}

#[derive(Default)]
struct ReclaimInventory {
    pending_groups: usize,
    pending_bytes: u64,
    free_prompt_removed: usize,
    due_by_age: usize,
    samples: Option<Vec<GcSample>>,
    tracked: std::collections::BTreeMap<usize, TrackedGc>,
}

impl ReclaimInventory {
    fn note(&mut self, index: usize, plan: &'static str, recheck: &'static str, outcome: &'static str) {
        let decision = (plan, recheck, outcome);
        if let Some(trace) = self.tracked.get_mut(&index) {
            trace.decision = Some(decision);
        }
        let Some(samples) = &mut self.samples else { return };
        if let Some(sample) = samples.iter_mut().find(|sample| sample.decision == decision) {
            sample.groups += 1;
        } else {
            samples.push(GcSample { index, decision, groups: 1 });
        }
    }

    fn pending(&mut self, row: &RetainedClaimV1) {
        self.pending_groups += 1;
        self.pending_bytes = self.pending_bytes.saturating_add(row.bytes);
    }
}

#[cfg(test)]
fn prune_retained_claims_v1(
    claims: &[RetainedClaimV1],
    doomed: Vec<usize>,
    material_owed: impl Fn(&RetainedClaimV1) -> Result<bool, String>,
) -> (usize, u64) {
    prune_with_inventory(claims, doomed, |row| GcCheck::unattributed(material_owed(row)), &mut ReclaimInventory::default())
}

#[cfg(test)]
fn prune_with_inventory(
    claims: &[RetainedClaimV1],
    doomed: Vec<usize>,
    material_owed: impl Fn(&RetainedClaimV1) -> GcCheck,
    inventory: &mut ReclaimInventory,
) -> (usize, u64) {
    prune_guarded(claims, doomed, material_owed, inventory, |_, _, action| action())
}

fn prune_guarded(
    claims: &[RetainedClaimV1],
    doomed: Vec<usize>,
    material_owed: impl Fn(&RetainedClaimV1) -> GcCheck,
    inventory: &mut ReclaimInventory,
    retire: impl Fn(Option<(Hash64, u64)>, Hash64, &mut dyn FnMut() -> std::io::Result<()>) -> std::io::Result<()>,
) -> (usize, u64) {
    let mut removed = 0usize;
    let mut bytes = 0u64;
    let mut unchanged = Vec::new();
    'claims: for (position, i) in doomed.into_iter().enumerate() {
        let c = &claims[i];
        let plan = if position < inventory.due_by_age { "age_clear" } else { "pressure_clear" };
        if ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap().contains_key(&c.claim) {
            inventory.note(i, plan, "publication", "kept");
            continue;
        }
        let Ok(intent) = retire::Intent::prepare(c) else {
            inventory.pending(c);
            inventory.note(i, plan, "intent_unavailable", "kept");
            continue;
        };
        let check = material_owed(c);
        let selected = match &check {
            GcCheck::Oracle(Ok((_, cut, _))) => *cut,
            _ => None,
        };
        if let Some(reason) = check.hold(i, c, inventory, true) {
            let _ = intent.map(retire::Intent::cancel);
            inventory.note(i, plan, reason, "kept");
            continue;
        }
        let active = ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap();
        if active.contains_key(&c.claim) {
            drop(active);
            let _ = intent.map(retire::Intent::cancel);
            inventory.note(i, plan, "publication", "kept");
            continue;
        }
        // A publication can replace a file and release its guard between the
        // scan and this lock. Discard the old plan for the whole capture.
        unchanged.clear();
        for file in &c.files {
            match std::fs::symlink_metadata(&file.path) {
                Ok(meta) if file.matches(&meta) => unchanged.push((file, meta)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => {
                    inventory.pending(c);
                    drop(active);
                    let _ = intent.map(retire::Intent::cancel);
                    inventory.note(i, plan, "oracle_clear", "metadata_changed_or_unavailable");
                    continue 'claims;
                }
            }
        }
        let mut removed_file = false;
        let mut first_error = None;
        let mut allocated = 0u64;
        let result = retire(selected, c.claim, &mut || {
            let mut previous = None;
            for (file, meta) in unchanged.drain(..) {
                match std::fs::remove_file(&file.path) {
                    Ok(()) => {
                        removed_file = true;
                        allocated = allocated.saturating_add(capture_unlink_allocation(&meta, previous));
                        previous = Some(file);
                        if c.kind != RetainedKindV1::Foreign && file.path.extension().is_some_and(|ext| ext == "material") {
                            let marker = file.path.with_extension(ATTEMPT_PRESSURE_GRACE_EXTENSION);
                            if let Ok(meta) = std::fs::symlink_metadata(&marker)
                                && meta.is_file()
                                && std::fs::remove_file(marker).is_ok()
                            {
                                allocated = allocated.saturating_add(unlink_allocation(&meta));
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        first_error.get_or_insert(e.kind());
                    }
                }
            }
            Ok(())
        });
        drop(active);
        let completion = intent.map(|log| log.finish(result.is_ok() && first_error.is_none() && removed_file, allocated)).transpose();
        if let Err(error) = result.and(completion) {
            first_error.get_or_insert(error.kind());
        } else {
            bytes = bytes.saturating_add(allocated);
        }
        let failed = first_error.is_some();
        if let Some(kind) = first_error {
            inventory.pending(c);
            if let Some(trace) = inventory.tracked.get_mut(&i) {
                trace.first_unlink_error = Some(kind);
            }
            trace!("[{PALW_RETENTION}] cannot prune claim={} error_kind={kind:?}", c.claim);
        } else if removed_file && c.kind == RetainedKindV1::FreePrompt {
            inventory.free_prompt_removed += 1;
        }
        removed += usize::from(removed_file);
        // This reports only the capture files; a grace marker is best-effort.
        let outcome = match (removed_file, failed) {
            (true, false) => "unlinked",
            (true, true) => "partial_failure",
            (false, true) => "unlink_failed",
            (false, false) => "no_file",
        };
        inventory.note(i, plan, "oracle_clear", outcome);
    }
    (removed, bytes)
}

/// The panel has an additional age/count policy. Its physical deletion
/// must use the same instance fence, read pins and intent as pressure GC.
pub(crate) fn retire_foreign(
    claim: Hash64,
    file: RetainedFileV1,
    recheck: impl Fn() -> Result<kaspa_consensus_core::api::PalwMaterialGcObservationV1, String>,
    retire: impl Fn(Option<(Hash64, u64)>, Hash64, &mut dyn FnMut() -> std::io::Result<()>) -> std::io::Result<()>,
) -> bool {
    let row = RetainedClaimV1 { claim, bytes: file.bytes, files: vec![file], age: None, kind: RetainedKindV1::Foreign };
    prune_guarded(&[row], vec![0], |_| GcCheck::Oracle(recheck()), &mut ReclaimInventory::default(), retire).0 == 1
}

type RetentionScan = (Vec<RetainedClaimV1>, Vec<(Option<Hash64>, RetainedFileV1)>);

/// Read `dir` (and `dir/foreign`) into retained claims; `.partial` files older than an hour are
/// returned separately, to be removed.
fn scan_retention_v1(dir: &Path, now: std::time::SystemTime) -> std::io::Result<RetentionScan> {
    let mut own: std::collections::BTreeMap<Hash64, RetainedClaimV1> = std::collections::BTreeMap::new();
    let mut claims = Vec::new();
    let mut abandoned = Vec::new();
    let age_of = |meta: &std::fs::Metadata| meta.modified().ok().map(|t| now.duration_since(t).unwrap_or_default());
    for (sub, foreign) in [(dir.to_path_buf(), false), (dir.join("foreign"), true)] {
        let entries = match std::fs::read_dir(&sub) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let meta = entry.metadata()?;
            if !meta.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            if let Some(claim) = name.strip_suffix(".gc-intent").and_then(|stem| stem.parse().ok()) {
                retire::recover(&path, claim)?;
                continue;
            }
            let age = age_of(&meta);
            if name.ends_with(".partial") {
                if age.is_some_and(|a| a >= PALW_RETENTION_PARTIAL_HORIZON) {
                    let claim = name.split_once('.').and_then(|(stem, _)| stem.parse().ok());
                    if let Some(id) = claim {
                        abandoned.push((Some(id), RetainedFileV1::new(path, &meta)));
                    }
                }
                continue;
            }
            if !foreign
                && path.extension().is_some_and(|ext| ext == ATTEMPT_PRESSURE_GRACE_EXTENSION)
                && let Some(claim) = path.file_stem().and_then(|stem| stem.to_str()).and_then(|stem| stem.parse::<Hash64>().ok())
            {
                let material = path.with_extension("material");
                if std::fs::symlink_metadata(material).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                    abandoned.push((Some(claim), RetainedFileV1::new(path, &meta)));
                }
                continue;
            }
            let (stem, material) = match (name.strip_suffix(".material"), name.strip_suffix(".answer")) {
                (Some(stem), _) => (stem, true),
                (None, Some(stem)) => (stem, false),
                _ if foreign => match name.strip_suffix(".replay") {
                    Some(stem) => (stem, false),
                    None => continue,
                },
                _ => continue,
            };
            let Ok(claim) = stem.parse::<Hash64>() else { continue };
            if foreign {
                claims.push(RetainedClaimV1 {
                    claim,
                    files: vec![RetainedFileV1::new(path, &meta)],
                    bytes: unlink_allocation(&meta),
                    age,
                    kind: RetainedKindV1::Foreign,
                });
                continue;
            }
            let row = own.entry(claim).or_insert(RetainedClaimV1 {
                claim,
                files: Vec::new(),
                bytes: 0,
                age: None,
                kind: RetainedKindV1::Attempt,
            });
            // The claim is as young as its youngest file; every file must have a known age.
            row.age = match (row.files.is_empty(), row.age, age) {
                (true, _, age) => age,
                (false, Some(a), Some(b)) => Some(a.min(b)),
                _ => None,
            };
            if material {
                row.kind = capture_kind(&path);
            }
            row.bytes = row.bytes.saturating_add(capture_unlink_allocation(&meta, row.files.last()));
            row.files.push(RetainedFileV1::new(path, &meta));
        }
    }
    // An `.answer` alone is classified by the chain view later only if it matters; its bytes are
    // small, and it goes with the attempt rule by default — as it always went with its material.
    claims.extend(own.into_values());
    Ok((claims, abandoned))
}

fn capture_kind(path: &Path) -> RetainedKindV1 {
    use std::io::Read;
    let mut head = [0u8; 4];
    match std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)) {
        Err(_) => RetainedKindV1::Unknown,
        Ok(()) if &head == FP_CAPTURE_MAGIC => RetainedKindV1::FreePrompt,
        Ok(()) => RetainedKindV1::Attempt,
    }
}

pub(crate) use kaspa_utils::storage_budget::volume_space as volume_space_v1;

/// **The service.** Registered by the daemon on every ConsensusV2 node, whatever else it runs.
pub struct PalwRetentionJanitor {
    free_prompt_horizon: Duration,
    consensus_manager: Arc<ConsensusManager>,
    dir: PathBuf,
    attempt_horizon: Duration,
    /// `Params::palw_rcore_plus` (`palw_rcore_plus_fence`): past it the DA court's window is read
    /// off the claim's retention, not its phase (P2-7).
    rcore_plus: Option<kaspa_consensus_core::config::params::ForkActivation>,
    shutdown: kaspa_utils::triggers::SingleTrigger,
}

impl PalwRetentionJanitor {
    pub fn new(
        consensus_manager: Arc<ConsensusManager>,
        dir: PathBuf,
        attempt_horizon: Duration,
        rcore_plus: Option<kaspa_consensus_core::config::params::ForkActivation>,
    ) -> Self {
        Self { consensus_manager, dir, attempt_horizon, rcore_plus, free_prompt_horizon: crate::palw_producer::PALW_RETENTION_HORIZON, shutdown: kaspa_utils::triggers::SingleTrigger::default() }
    }

    pub fn for_params(consensus_manager: Arc<ConsensusManager>, dir: PathBuf, attempt_horizon: Duration,
                      params: &kaspa_consensus_core::config::params::Params) -> Self {
        let mut janitor = Self::new(consensus_manager, dir, attempt_horizon, params.palw_rcore_plus_fence());
        janitor.free_prompt_horizon = crate::palw_producer::free_prompt_horizon(params);
        janitor
    }

    /// One pass: scan, plan, remove. Returns what it removed and what the space rule could not free.
    ///
    /// Under a storage budget (`--storage-cap-bytes`, G14) the space rule plans against the budget
    /// instead of the raw volume: `free` is the budget's headroom and the floor is its resume margin
    /// plus whatever the retained material holds above its category budget (a reclaim TARGET — the
    /// plan still pins every capture the chain can demand, so a target it cannot reach is reported,
    /// never met by deleting owed material).
    fn pass(&self) -> (usize, u64, u64) {
        let Ok(_pass) = RETENTION_PASS.try_lock() else { return (0,0,0) };
        let budget = kaspa_utils::storage_budget::global();
        let volume_before = volume_space_v1(&self.dir);
        let (free, reserve) = match budget {
            Some(budget) => {
                use kaspa_utils::storage_budget::StorageCategory;
                let snapshot = budget.snapshot();
                if snapshot.physical_free.is_none() {
                    warn!("[{PALW_RETENTION}] retaining files until a physical free-space measurement is available");
                    return (0, 0, 0);
                }
                let i = StorageCategory::PalwRetained.index();
                let over_target = snapshot.scanned[i].saturating_sub(budget.config().budgets[i]);
                (snapshot.headroom, budget.config().resume_margin_bytes.saturating_add(over_target))
            }
            None => {
                let (free, total) = volume_before.unwrap_or((u64::MAX, 0));
                (free, if total == 0 { 0 } else { retention_reserve_bytes_v1(total) })
            }
        };
        let (removed, allocated, budget_shortfall, free_prompts) = self.pass_with(free, reserve);
        if removed == 0 { return (removed, allocated, budget_shortfall); }
        let free_after = self.report_reclaim(removed, allocated, free_prompts, volume_before.map(|(free, _)| free));
        // Shared extents or concurrent writers can absorb most of an unlink.
        // The physical floor is met only by observed free space on this volume.
        let measured = retire::measured(allocated, volume_before.map(|v| v.0), free_after);
        let short = if let Some(budget) = budget {
            budget.refresh_measurement();
            let now = budget.snapshot();
            let i = kaspa_utils::storage_budget::StorageCategory::PalwRetained.index();
            let over = now.scanned[i].saturating_sub(budget.config().budgets[i]);
            if now.usage_known && now.physical_free.is_some() {
                budget.config().resume_margin_bytes.saturating_add(over).saturating_sub(now.headroom)
            } else {
                reserve
            }
        } else {
            free_after.map_or(reserve, |after| reserve.saturating_sub(after))
        };
        (removed, measured, short)
    }

    /// **The storage budget's reclaimer** (G14): the time rule and abandoned partial writes in
    /// `Obsolete` mode; under pressure, also the space rule for `need` bytes — oldest re-makeable,
    /// UNOWED captures only (`retention_prune_plan_with_material_v1` pins everything the chain can
    /// still demand). Returns the bytes removed.
    pub fn reclaim_for_budget(&self, mode: kaspa_utils::storage_budget::ReclaimMode) -> u64 {
        let Ok(_pass) = RETENTION_PASS.try_lock() else { return 0 };
        let need = crate::storage_capacity::reclaim_need(mode);
        // `free = need, reserve = 2·need` asks the space rule for exactly `need` bytes (0: time rule only).
        let before = volume_space_v1(&self.dir).map(|(free, _)| free);
        let (removed, bytes, _, free_prompts) = self.pass_with(need, need.saturating_mul(2));
        let after = (removed > 0).then(|| self.report_reclaim(removed, bytes, free_prompts, before)).flatten();
        let bytes = retire::measured(bytes, before, after);
        let short = need.saturating_sub(bytes);
        if short > 0 {
            warn!(
                "[{PALW_RETENTION}] the storage budget asked for {need} bytes; {short} bytes of requested allocation remain after pruning eligible files"
            );
        }
        bytes
    }

    fn report_reclaim(&self, removed: usize, allocated: u64, free_prompts: usize, before: Option<u64>) -> Option<u64> {
        let after = volume_space_v1(&self.dir).map(|(free, _)| free);
        if let (Some(before), Some(after)) = (before, after) {
            let daa = self.consensus_manager.consensus().unguarded_session().get_virtual_daa_score();
            info!("[{PALW_RETENTION}] GC removed_groups={removed} unlinked_allocated_bytes={allocated} volume_free_before={before} volume_free_after={after} virtual_daa={daa} free_prompt_removed={free_prompts}");
        } else {
            warn!("[{PALW_RETENTION}] GC removed_groups={removed} unlinked_allocated_bytes={allocated} volume measurement unavailable");
        }
        after
    }

    fn pass_with(&self, free: u64, reserve: u64) -> (usize, u64, u64, usize) {
        let now = std::time::SystemTime::now();
        let (claims, abandoned) = match scan_retention_v1(&self.dir, now) {
            Ok(scan) => scan,
            Err(error) => {
                warn!("[{PALW_RETENTION}] retaining files after incomplete directory scan: {error}");
                return (0, 0, reserve.saturating_sub(free), 0);
            }
        };
        let removed_abandoned = abandoned.iter().filter(|(claim, file)| file.unlink_if_current(*claim)).count();
        let session = self.consensus_manager.consensus().unguarded_session();
        let now_daa = session.get_virtual_daa_score();
        let rcore = self.rcore_plus.is_some_and(|fence| fence.is_active(now_daa));
        // The resident obligation oracle covers DA for all file kinds.
        // Only a free-prompt age decision still needs the legacy claim phase.
        let chain = |row: &RetainedClaimV1| {
            if row.kind != RetainedKindV1::FreePrompt {
                return None;
            }
            session.palw_derived_artifacts_v1(row.claim).map(|(state, _, _)| RetainedChainViewV1 {
                da_owed: rcore && kaspa_consensus_core::palw_da_rcore_v1::palw_da_material_owed_v1(&state, now_daa),
                source: state.source,
                phase: state.phase,
            })
        };
        let mut inventory = ReclaimInventory {
            samples: log::log_enabled!(target: GC_LOG, log::Level::Debug).then(|| Vec::with_capacity(32)),
            ..Default::default()
        };
        if inventory.samples.is_some()
            && let Ok(filter) = std::env::var("MISAKA_PALW_GC_TRACE_CLAIMS")
        {
            match tracked_gc(&claims, &filter) {
                Some((tracked, missing)) => {
                    inventory.tracked = tracked;
                    for claim in missing {
                        log::debug!(target: GC_LOG, "[{PALW_RETENTION}] gc_claim pass_virtual_daa={now_daa} claim={claim} outcome=not_in_scan");
                    }
                }
                None => log::debug!(target: GC_LOG, "[{PALW_RETENTION}] invalid GC trace filter, expected 1..32 distinct Claim IDs"),
            }
        }
        let owed = |row: &RetainedClaimV1| {
            if ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap().contains_key(&row.claim) {
                return GcCheck::Publication;
            }
            if free < reserve && attempt_pressure_grace_v1(row, now, self.attempt_horizon) {
                return GcCheck::PressureGrace;
            }
            GcCheck::Oracle(session.with_consensus_api_v1(|consensus| consensus.palw_material_gc_observed_v1(row.claim, false)))
        };
        let (doomed, _) = plan_retention_for_horizons(
            &claims, chain, owed, self.attempt_horizon, self.free_prompt_horizon, free, reserve, &mut inventory,
        );
        for row in &claims {
            if row.age.is_none() {
                inventory.pending(row);
            }
        }
        let (removed, bytes) = prune_guarded(&claims, doomed, |row| {
            if free < reserve && attempt_pressure_grace_v1(row, std::time::SystemTime::now(), self.attempt_horizon) {
                return GcCheck::PressureGrace;
            }
            // Planning can race a new income hold or DA obligation. The
            // resident oracle checks both rules at the current branch and DAA.
            GcCheck::Oracle(session.with_consensus_api_v1(|consensus| consensus.palw_material_gc_observed_v1(row.claim, true)))
        }, &mut inventory, |cut, claim, action| {
            session.with_consensus_api_v1(|api| {
                self.consensus_manager.try_current_cache_gc_v1(api, || {
                    api.palw_with_material_gc_cut_v1(cut, &[claim], action)
                }).ok_or(std::io::ErrorKind::WouldBlock)?
            })
        });
        // Formatting and logging happen only after the publication locks are released.
        for (index, trace) in &inventory.tracked {
            log::debug!(target: GC_LOG, "[{PALW_RETENTION}] {}", trace.line(&claims[*index], now_daa));
        }
        if let Some(samples) = &inventory.samples {
            for sample in samples {
                log::debug!(target: GC_LOG, "[{PALW_RETENTION}] {}", sample.line(&claims, now_daa));
            }
        }
        if self.free_prompt_horizon != crate::palw_producer::PALW_RETENTION_HORIZON {
            info!("[{PALW_RETENTION}] GC inventory virtual_daa={now_daa} pending_groups={} pending_bytes={} free_prompt_removed={}",
                  inventory.pending_groups, inventory.pending_bytes, inventory.free_prompt_removed);
        }
        (removed + removed_abandoned, bytes, reserve.saturating_sub(free.saturating_add(bytes)), inventory.free_prompt_removed)
    }

    async fn worker(self: &Arc<Self>) {
        info!(
            "[{PALW_RETENTION}] pruning {} every {} s: attempt captures after {} min, free-prompt captures after {} s once \
             the chain is done with them, and oldest re-makeable captures first while the volume has under max(8 GiB, 5 %) free",
            self.dir.display(),
            PALW_RETENTION_PERIOD.as_secs(),
            self.attempt_horizon.as_secs() / 60,
            self.free_prompt_horizon.as_secs()
        );
        loop {
            let (_, _, short) = self.pass();
            if short > 0 {
                warn!(
                    "[{PALW_RETENTION}] the retention volume is still {} MB under its free-space floor: what is left is \
                     free-prompt captures the chain can still ask about, or other data on the volume",
                    short / 1_000_000
                );
            }
            tokio::select! {
                _ = tokio::time::sleep(PALW_RETENTION_PERIOD) => {}
                _ = self.shutdown.listener.clone() => break,
            }
        }
    }
}

impl AsyncService for PalwRetentionJanitor {
    fn ident(self: Arc<Self>) -> &'static str {
        PALW_RETENTION
    }

    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            self.worker().await;
            Ok(())
        })
    }

    fn signal_exit(self: Arc<Self>) {
        trace!("sending an exit signal to {}", PALW_RETENTION);
        self.shutdown.trigger.trigger();
    }

    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            trace!("{} stopped", PALW_RETENTION);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::PalwVoidReasonV2 as R;

    const GIB: u64 = 1 << 30;
    const MIN: Duration = Duration::from_secs(60);

    fn claim(n: u64, kind: RetainedKindV1, bytes: u64, age_min: u64) -> RetainedClaimV1 {
        RetainedClaimV1 { claim: Hash64::from_u64_word(n), files: vec![], bytes, age: Some(MIN * age_min as u32), kind }
    }

    /// **The floor is 8 GiB, or 5 % of a volume big enough for that to be more.**
    #[test]
    fn material_only_kernel_subject_pins_old_own_and_foreign_files_without_a_native_claim() {
        let claims = vec![
            RetainedClaimV1 {
                claim: Hash64::from_u64_word(1),
                files: vec![],
                bytes: 40,
                age: Some(Duration::MAX),
                kind: RetainedKindV1::Attempt,
            },
            RetainedClaimV1 {
                claim: Hash64::from_u64_word(2),
                files: vec![],
                bytes: 30,
                age: Some(Duration::MAX),
                kind: RetainedKindV1::Foreign,
            },
        ];
        let (doomed, short) = retention_prune_plan_with_material_v1(&claims, |_| None, |_| Ok(true), 60 * MIN, 0, 100);
        assert!(doomed.is_empty());
        assert_eq!(short, 100, "owed material cannot satisfy space reclamation");
        let (doomed, short) = retention_prune_plan_with_material_v1(&claims, |_| None, |_| Ok(false), 60 * MIN, 0, 100);
        assert_eq!(doomed, vec![0, 1]);
        assert_eq!(short, 30, "both copies become reclaimable after their exact release");
    }

    #[test]
    fn retention_read_failure_pins_files_during_planning_and_immediately_before_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let mut claims = [
            claim(1, RetainedKindV1::Attempt, 40, 90),
            claim(2, RetainedKindV1::FreePrompt, 20, 5000),
            claim(3, RetainedKindV1::Foreign, 30, 900),
        ];
        for claim in &mut claims {
            let path = dir.path().join(format!("{}.material", claim.claim));
            std::fs::write(&path, vec![0; claim.bytes as usize]).unwrap();
            claim.files.push(RetainedFileV1::new(path.clone(), &std::fs::metadata(path).unwrap()));
        }
        let plan = |owed: fn(&RetainedClaimV1) -> Result<bool, String>| {
            retention_prune_plan_with_material_v1(&claims, |_| None, owed, 60 * MIN, 0, 100)
        };
        let unavailable = |_: &RetainedClaimV1| Err("accepted snapshot unavailable".into());
        let unowed = |_: &RetainedClaimV1| Ok(false);
        assert_eq!(plan(unavailable), (vec![], 100));

        let (doomed, short) = plan(unowed);
        assert_eq!((doomed.as_slice(), short), (&[0, 1, 2][..], 10));
        let mut inventory = ReclaimInventory::default();
        assert_eq!(prune_with_inventory(&claims, doomed, |row| GcCheck::unattributed(unavailable(row)), &mut inventory), (0, 0));
        assert_eq!((inventory.pending_groups, inventory.pending_bytes, inventory.free_prompt_removed), (3, 90, 0));
        assert!(claims.iter().all(|claim| claim.files[0].path.is_file()));

        let (doomed, _) = plan(unowed);
        let newly_owed = |row: &RetainedClaimV1| Ok(row.claim == claims[0].claim);
        let allocated = claims.each_ref().map(|claim| kaspa_utils::storage_budget::disk_usage(&claim.files[0].path));
        let mut inventory = ReclaimInventory::default();
        assert_eq!(prune_with_inventory(&claims, doomed, |row| GcCheck::unattributed(newly_owed(row)), &mut inventory), (2, allocated[1] + allocated[2]));
        assert_eq!((inventory.pending_groups, inventory.pending_bytes, inventory.free_prompt_removed), (0, 0, 1));
        assert!(claims[0].files[0].path.is_file());
        assert_eq!(prune_retained_claims_v1(&claims, vec![0], unowed), (1, allocated[0]));
        assert!(claims.iter().all(|claim| !claim.files[0].path.exists()));
    }

    #[test]
    fn gc_samples_pair_plan_and_recheck_without_repeating_reads_or_exposing_paths() {
        use std::cell::Cell;
        let dir = tempfile::tempdir().unwrap();
        let mut rows = vec![
            claim(9001, RetainedKindV1::Attempt, 10, 90),
            claim(9002, RetainedKindV1::Attempt, 10, 90),
            claim(9003, RetainedKindV1::Foreign, 10, 30),
            claim(9004, RetainedKindV1::Foreign, 10, 10),
            claim(9005, RetainedKindV1::Attempt, 10, 5),
        ];
        for (i, row) in rows.iter_mut().enumerate() {
            let ext = if row.kind == RetainedKindV1::Foreign { "replay" } else { "material" };
            let path = dir.path().join(format!("private-{i}.{ext}"));
            std::fs::write(&path, b"private-material").unwrap();
            row.files.push(RetainedFileV1::new(path.clone(), &std::fs::metadata(path).unwrap()));
        }
        let mut inventory = ReclaimInventory { samples: Some(Vec::new()), ..Default::default() };
        let reads = Cell::new(0);
        let (doomed, short) = plan_retention_for_horizons(
            &rows, |_| None, |row| {
                reads.set(reads.get() + 1);
                if row.claim == rows[4].claim { GcCheck::PressureGrace } else { GcCheck::unattributed(Ok(false)) }
            }, MIN * 60, MIN * 60, 0, 30, &mut inventory,
        );
        assert_eq!((doomed.as_slice(), short, reads.get()), (&[0, 1, 2][..], 0, 5));
        let checks = Cell::new(0);
        let (removed, _) = prune_with_inventory(&rows, doomed, |row| {
            checks.set(checks.get() + 1);
            if row.claim == rows[0].claim {
                GcCheck::unattributed(Ok(true))
            } else if row.claim == rows[1].claim {
                GcCheck::unattributed(Err("private-error".into()))
            } else {
                GcCheck::unattributed(Ok(false))
            }
        }, &mut inventory);
        assert_eq!((removed, checks.get(), inventory.pending_groups), (1, 3, 1));
        assert!(rows.iter().enumerate().all(|(i, row)| row.files[0].path.exists() == (i != 2)));
        let samples = inventory.samples.unwrap();
        assert_eq!(samples.len(), rows.len());
        for (index, expected) in [
            ("age_clear", "oracle_pinned", "kept"),
            ("age_clear", "oracle_unavailable", "kept"),
            ("pressure_clear", "oracle_clear", "unlinked"),
            ("pressure_not_needed", "not_run", "kept"),
            ("pressure_grace", "not_run", "kept"),
        ].into_iter().enumerate() {
            let sample = samples.iter().find(|sample| sample.index == index).unwrap();
            assert_eq!(sample.decision, expected);
            let line = sample.line(&rows, 17);
            assert!(line.contains(&format!("pass_virtual_daa=17 branch=unknown sample_claim={}", rows[index].claim)));
            assert!(line.contains(if rows[index].kind == RetainedKindV1::Foreign { "replay=true" } else { "material=true" }));
            assert!(!line.contains("private"));
        }
    }

    #[test]
    fn gc_targeted_trace_keeps_both_branches_and_separate_copies() {
        let rows = vec![
            claim(9010, RetainedKindV1::Attempt, 10, 90),
            claim(9010, RetainedKindV1::Foreign, 10, 90),
            claim(9011, RetainedKindV1::Attempt, 10, 90),
        ];
        let filter = rows[0].claim.to_string();
        let absent = Hash64::from_u64_word(9012);
        let (tracked, missing) = tracked_gc(&rows, &format!("{filter},{absent}")).unwrap();
        assert_eq!(missing.into_iter().collect::<Vec<_>>(), vec![absent]);
        let mut inventory = ReclaimInventory { tracked, ..Default::default() };
        assert_eq!(inventory.tracked.keys().copied().collect::<Vec<_>>(), vec![0, 1]);
        assert!(tracked_gc(&rows, &format!("{filter},{filter}")).is_none());
        assert!(tracked_gc(&rows, "bad").is_none());
        let excess = (1..=33).map(|n| Hash64::from_u64_word(n).to_string()).collect::<Vec<_>>().join(",");
        assert!(tracked_gc(&rows, &excess).is_none());
        let before = Hash64::from_u64_word(21);
        let after = Hash64::from_u64_word(22);
        let (doomed, short) = plan_retention_for_horizons(
            &rows, |_| None, |_| GcCheck::Oracle(Ok((false, Some((before, 30714)), "clear"))),
            MIN, MIN, 0, 30, &mut inventory,
        );
        assert_eq!((doomed.len(), short), (3, 0));
        let (removed, bytes) = prune_with_inventory(&rows, doomed, |row| {
            if row.kind == RetainedKindV1::Foreign {
                GcCheck::Oracle(Err("private oracle error".into()))
            } else {
                GcCheck::Oracle(Ok((true, Some((after, 30714)), "reversible")))
            }
        }, &mut inventory);
        assert_eq!((removed, bytes, inventory.pending_groups), (0, 0, 1));
        let own = inventory.tracked[&0].line(&rows[0], 30713);
        let foreign = inventory.tracked[&1].line(&rows[1], 30713);
        assert!(own.contains(&format!("plan_cut=clear/{before}/30714")));
        assert!(own.contains(&format!("recheck_cut=reversible/{after}/30714 outcome=kept")));
        assert!(foreign.contains("recheck_cut=unavailable/unknown/unknown outcome=kept"));
        assert!(!foreign.contains("private"));
    }

    #[test]
    fn gc_samples_bound_repeated_holds_and_keep_per_group_accounting() {
        let rows: Vec<_> = (0..1000).map(|n| claim(n, RetainedKindV1::Foreign, 7, 80)).collect();
        let mut inventory = ReclaimInventory { samples: Some(Vec::new()), ..Default::default() };
        let (doomed, short) = plan_retention_for_horizons(
            &rows, |_| panic!("no chain read after unavailable oracle"), |_| GcCheck::unattributed(Err("unavailable".into())),
            MIN, MIN, 0, 500, &mut inventory,
        );
        assert!(doomed.is_empty());
        assert_eq!((short, inventory.pending_groups, inventory.pending_bytes), (500, 1000, 7000));
        let samples = inventory.samples.unwrap();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].groups, 1000);
        assert_eq!(samples[0].decision, ("oracle_unavailable", "not_run", "kept"));
    }

    #[test]
    fn active_lead_publication_keeps_material_through_pressure_reclaim() {
        let dir = tempfile::tempdir().unwrap();
        let mut row = claim(15, RetainedKindV1::Attempt, 3, 0);
        let material = dir.path().join("claim.material");
        // The deletion plan predates the publication. Both guards share the
        // same claim, and an early exit drops only its own guard.
        let first = pin_attempt_publication(row.claim);
        let second = pin_attempt_publication(row.claim);
        std::fs::write(&material, b"new").unwrap();
        row.files.push(RetainedFileV1::new(material.clone(), &std::fs::metadata(&material).unwrap()));
        drop(first);
        assert_eq!(prune_retained_claims_v1(&[row.clone()], vec![0], |_| Ok(false)), (0, 0));
        assert_eq!(std::fs::read(&material).unwrap(), b"new");
        drop(second);
        let allocated = kaspa_utils::storage_budget::disk_usage(&material);
        assert_eq!(prune_retained_claims_v1(&[row], vec![0], |_| Ok(false)), (1, allocated));
    }

    #[test]
    fn durable_attempt_pressure_grace_survives_rescan_but_never_extends_the_existing_age() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(220);
        let carrier = Hash64::from_u64_word(221);
        let material = dir.path().join(format!("{id}.material"));
        let marker = material.with_extension(ATTEMPT_PRESSURE_GRACE_EXTENSION);
        publish_retained_file(&material, b"the exact capture", RetainedPublication::DurableReplace).unwrap();
        assert!(attempt_pressure_grace_disk_quote_v1(&material).unwrap() >= 4 << 10);
        let written = std::fs::metadata(&material).unwrap().modified().unwrap();
        let horizon = 60 * MIN;
        let early = written + 59 * MIN;
        let plan = |rows: &[RetainedClaimV1], now, free, reserve| {
            retention_prune_plan_with_material_v1(
                rows,
                |_| None,
                |row| Ok(free < reserve && attempt_pressure_grace_v1(row, now, horizon)),
                horizon,
                free,
                reserve,
            )
        };
        let (before, _) = scan_retention_v1(dir.path(), early).unwrap();
        let (doomed, _) = plan(&before, early, 0, 1);
        assert_eq!(doomed, vec![0], "legacy or unmarked captures keep their old pressure behavior");

        let pin = pin_attempt_publication(id);
        assert!(stage_attempt_pressure_grace_v1(&material, &pin, carrier, 1).is_err());
        assert!(!marker.exists());
        stage_attempt_pressure_grace_v1(&material, &pin, carrier, 17).unwrap();
        drop(pin);
        assert!(!attempt_publication_is_pinned(id));
        assert_eq!(std::fs::metadata(&marker).unwrap().len(), ATTEMPT_PRESSURE_GRACE_BYTES as u64);
        assert_eq!(
            prune_retained_claims_v1(&before, doomed, |row| Ok(attempt_pressure_grace_v1(row, early, horizon))),
            (0, 0),
            "a pressure plan predating the marker cannot delete its capture"
        );
        let (reopened, _) = scan_retention_v1(dir.path(), early).unwrap();
        assert_eq!(plan(&reopened, early, 0, 1), (vec![], 1));

        let expired = written + horizon;
        let (aged, _) = scan_retention_v1(dir.path(), expired).unwrap();
        assert_eq!(plan(&aged, expired, 0, 0), (vec![0], 0), "the normal time rule is unchanged");
        assert!(!attempt_pressure_grace_v1(&aged[0], expired, horizon));
        let answer = material.with_extension("answer");
        std::fs::write(&answer, b"fresh answer cache").unwrap();
        std::fs::File::open(&answer).unwrap().set_times(std::fs::FileTimes::new().set_modified(early)).unwrap();
        let (with_answer, _) = scan_retention_v1(dir.path(), expired).unwrap();
        assert_eq!(plan(&with_answer, expired, 0, 0), (vec![], 0), "the normal youngest-file age is unchanged");
        let (doomed, _) = plan(&with_answer, expired, 0, 1);
        assert_eq!(doomed, vec![0], "rewriting an answer does not restart the capture's pressure grace");
        assert_eq!(prune_retained_claims_v1(&with_answer, doomed, |_| Ok(false)).0, 1);
        assert!(!material.exists() && !marker.exists() && !answer.exists());
    }

    #[test]
    fn invalid_or_unreadable_attempt_grace_does_not_pin_a_capture_and_orphans_are_reclaimed() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(230);
        let carrier = Hash64::from_u64_word(231);
        let material = dir.path().join(format!("{id}.material"));
        let marker = material.with_extension(ATTEMPT_PRESSURE_GRACE_EXTENSION);
        std::fs::write(&material, b"old").unwrap();
        let pin = pin_attempt_publication(id);
        std::fs::create_dir(&marker).unwrap();
        let now = std::time::SystemTime::now();
        let (rows, _) = scan_retention_v1(dir.path(), now).unwrap();
        assert!(!attempt_pressure_grace_v1(&rows[0], now, MIN));
        assert!(stage_attempt_pressure_grace_v1(&material, &pin, carrier, 3).is_err());
        std::fs::remove_dir(&marker).unwrap();
        std::fs::write(&marker, [0; ATTEMPT_PRESSURE_GRACE_BYTES]).unwrap();
        assert!(!attempt_pressure_grace_v1(&rows[0], now, MIN));
        stage_attempt_pressure_grace_v1(&material, &pin, carrier, 3).unwrap();
        publish_retained_file(&material, b"new", RetainedPublication::DurableReplace).unwrap();
        let later = std::time::SystemTime::now();
        let (replaced, _) = scan_retention_v1(dir.path(), later).unwrap();
        assert!(!attempt_pressure_grace_v1(&replaced[0], later, MIN), "a replacement does not inherit the old marker");
        std::fs::remove_file(&material).unwrap();
        let (rows, orphans) = scan_retention_v1(dir.path(), later).unwrap();
        assert!(rows.is_empty());
        assert_eq!(orphans.len(), 1);
        assert!(!orphans[0].1.unlink_if_current(orphans[0].0), "an active publication owns its marker");
        drop(pin);
        assert!(orphans[0].1.unlink_if_current(orphans[0].0));
        assert!(!marker.exists());
    }

    #[test]
    fn pressure_plan_can_reclaim_other_material_while_a_lead_is_publishing() {
        let active = claim(16, RetainedKindV1::Attempt, 40, 90);
        let other = claim(17, RetainedKindV1::Attempt, 50, 30);
        let _pin = pin_attempt_publication(active.claim);
        let owed = |row: &RetainedClaimV1| Ok(ACTIVE_ATTEMPT_PUBLICATIONS.lock().unwrap().contains_key(&row.claim));
        assert_eq!(retention_prune_plan_with_material_v1(&[active, other], |_| None, owed, 60 * MIN, 0, 40), (vec![1], 0));
    }

    #[test]
    fn pressure_plan_reads_each_eligible_row_once_and_preserves_order() {
        use std::cell::Cell;

        let claims = [
            claim(101, RetainedKindV1::Foreign, 10, 120),
            claim(102, RetainedKindV1::Attempt, 10, 30),
            claim(103, RetainedKindV1::Attempt, 10, 30),
            claim(104, RetainedKindV1::Attempt, 10, 90),
            claim(105, RetainedKindV1::Foreign, 10, 130),
        ];
        let chain_reads = Cell::new(0);
        let obligation_reads = Cell::new(0);
        let chain = |_: &RetainedClaimV1| {
            chain_reads.set(chain_reads.get() + 1);
            None
        };
        let owed = |_: &RetainedClaimV1| {
            obligation_reads.set(obligation_reads.get() + 1);
            Ok(false)
        };
        assert_eq!(retention_prune_plan_with_material_v1(&claims, chain, owed, 60 * MIN, 0, 40), (vec![3, 1, 2, 4], 0));
        assert_eq!((chain_reads.get(), obligation_reads.get()), (claims.len(), claims.len()));
    }

    #[test]
    fn replay_retry_reuses_exact_durable_bytes_without_reserving_space() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("claim.replay");
        let bytes = vec![7; 32 * 1024 + 1];
        let refuse = || Err::<(), _>(std::io::Error::other("storage budget exhausted"));
        assert!(ensure_retained_replay(&path, &bytes, refuse).is_err());
        assert!(!path.exists());
        assert!(ensure_retained_replay(&path, &bytes, || Ok(())).unwrap());
        assert!(!ensure_retained_replay(&path, &bytes, refuse).unwrap());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        let mut different = bytes.clone();
        *different.last_mut().unwrap() ^= 1;
        assert!(ensure_retained_replay(&path, &different, refuse).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(ensure_retained_replay(&path, &different, || Ok(())).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), different);
    }

    #[cfg(unix)]
    #[test]
    fn replay_retry_rejects_symlinks_even_with_matching_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("existing");
        let replay = dir.path().join("claim.replay");
        std::fs::write(&existing, b"matching").unwrap();
        std::os::unix::fs::symlink(&existing, &replay).unwrap();
        assert!(ensure_retained_replay(&replay, b"matching", || Ok(())).is_err());
        assert_eq!(std::fs::read(existing).unwrap(), b"matching");
        assert!(std::fs::symlink_metadata(replay).unwrap().is_symlink());
    }

    #[test]
    fn licensed_replay_is_kept_separately_and_remains_subject_to_claim_gc() {
        let dir = tempfile::tempdir().unwrap();
        let foreign = dir.path().join("foreign");
        let claim = Hash64::from_u64_word(115);
        let material = foreign.join(format!("{claim}.material"));
        let replay = foreign.join(format!("{claim}.replay"));
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(&material, b"legacy truncated capture").unwrap();
        assert!(publish_retained_file(&replay, b"verified replay job", RetainedPublication::DurableReplace).unwrap());
        assert_eq!(std::fs::read(&material).unwrap(), b"legacy truncated capture");
        assert_eq!(std::fs::read(&replay).unwrap(), b"verified replay job");
        let (claims, _) = scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap();
        assert_eq!(claims.len(), 2);
        assert!(claims.iter().all(|row| row.claim == claim && row.kind == RetainedKindV1::Foreign));
        let needed = |row: &RetainedClaimV1| Ok(row.claim == claim);
        assert_eq!(retention_prune_plan_with_material_v1(&claims, |_| None, needed, 60 * MIN, 0, 1), (vec![], 1));
        let (doomed, _) = retention_prune_plan_v1(&claims, |_| None, 60 * MIN, 0, u64::MAX);
        assert_eq!(prune_retained_claims_v1(&claims, doomed, |_| Ok(false)).0, 2);
        assert!(!material.exists() && !replay.exists());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn identical_owned_and_foreign_captures_use_independent_clone_clocks() {
        use std::{fs::{self, File}, os::unix::fs::MetadataExt, time::SystemTime};
        let dir = tempfile::tempdir().unwrap();
        let foreign = dir.path().join("foreign");
        fs::create_dir(&foreign).unwrap();
        let claim = Hash64::from_u64_word(118);
        let name = format!("{claim}.material");
        let own = dir.path().join(&name);
        let other = foreign.join(&name);
        let bytes = [3; 48 * 1024];
        fs::write(&own, bytes).unwrap();
        File::open(&own).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();

        // Also exercise the write fallback on filesystems that do not implement cloning.
        let builder = tempfile::Builder::new();
        match clone_retained_file(&builder, &foreign, &File::open(&own).unwrap()) {
            Ok(_) => {
                let staged = stage_matching_capture(&builder, &foreign, name.as_ref(), &bytes).unwrap();
                assert_ne!(staged.as_file().metadata().unwrap().ino(), fs::metadata(&own).unwrap().ino());
                let different = [4; 48 * 1024];
                assert!(stage_matching_capture(&builder, &foreign, name.as_ref(), &different).is_none());
            }
            Err(e) if matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::ENOTTY | libc::EXDEV | libc::EINVAL)) => {}
            Err(e) => panic!("cannot probe retention volume: {e}"),
        }
        assert!(publish_retained_file(&other, &bytes, RetainedPublication::KeepExisting).unwrap());
        assert!(!publish_retained_file(&other, &bytes, RetainedPublication::KeepExisting).unwrap());
        assert_eq!(publish_retained_file(&other, &[4; 48 * 1024], RetainedPublication::KeepExisting).unwrap_err().kind(),
                   std::io::ErrorKind::InvalidData);
        assert!(fs::metadata(&other).unwrap().modified().unwrap() > fs::metadata(&own).unwrap().modified().unwrap());
        fs::remove_file(&own).unwrap();
        assert_eq!(fs::read(&other).unwrap(), bytes);
        assert!(publish_retained_file(&own, &bytes, RetainedPublication::DurableReplace).unwrap());
        assert!(publish_retained_file(&other, b"replacement", RetainedPublication::Replace).unwrap());
        assert_eq!(fs::read(&own).unwrap(), bytes);
    }

    #[test]
    fn foreign_retention_refusal_precedes_staging_and_keeps_existing_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("foreign/claim.material");
        let refuse = |size| -> std::io::Result<()> {
            assert_eq!(size, 8);
            Err(std::io::Error::other("retention capacity exhausted"))
        };
        let put = || publish_retained_file_with_reservation(&path, b"verified", RetainedPublication::KeepExisting, refuse);
        assert_eq!(put().unwrap_err().to_string(), "retention capacity exhausted");
        assert!(!path.parent().unwrap().exists());
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"original").unwrap();
        assert!(!put().unwrap());
        assert_eq!(std::fs::read(path).unwrap(), b"original");
    }

    #[test]
    fn retained_publishers_never_expose_partial_or_overwrite_a_write_once_copy() {
        use std::sync::Barrier;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("claim.material");
        let start = Barrier::new(8);
        let results = std::thread::scope(|scope| {
            let writers: Vec<_> = (0u8..8)
                .map(|byte| {
                    let (path, start) = (&path, &start);
                    scope.spawn(move || {
                        let bytes = vec![byte; 64 * 1024];
                        start.wait();
                        publish_retained_file(path, &bytes, RetainedPublication::KeepExisting).unwrap().then_some(byte)
                    })
                })
                .collect();
            writers.into_iter().filter_map(|writer| writer.join().unwrap()).collect::<Vec<_>>()
        });
        assert_eq!(results.len(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), vec![results[0]; 64 * 1024]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        assert!(publish_retained_file(&path, b"replacement", RetainedPublication::Replace).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn abandoned_scan_cannot_remove_an_active_or_replaced_stage() {
        let dir = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(113);
        let path = dir.path().join(format!("{claim}.material.partial"));
        std::fs::write(&path, b"old").unwrap();
        let later = std::time::SystemTime::now() + PALW_RETENTION_PARTIAL_HORIZON;
        let (_, abandoned) = scan_retention_v1(dir.path(), later).unwrap();
        let (id, file) = &abandoned[0];
        assert_eq!(*id, Some(claim));

        let pin = pin_attempt_publication(claim);
        assert!(!file.unlink_if_current(*id));
        let pending = dir.path().join("replacement");
        std::fs::write(&pending, b"new").unwrap();
        std::fs::rename(pending, &path).unwrap();
        drop(pin);
        assert!(!file.unlink_if_current(*id));
        assert_eq!(std::fs::read(&path).unwrap(), b"new");

        let later = std::time::SystemTime::now() + PALW_RETENTION_PARTIAL_HORIZON;
        let (_, abandoned) = scan_retention_v1(dir.path(), later).unwrap();
        assert!(abandoned[0].1.unlink_if_current(abandoned[0].0));
        assert!(!path.exists());
    }

    #[test]
    fn a_capture_written_after_scan_start_is_new_for_age_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let before_write = std::time::UNIX_EPOCH;
        let material = dir.path().join(format!("{}.material", Hash64::from_u64_word(112)));
        std::fs::write(material, b"new").unwrap();
        let (claims, _) = scan_retention_v1(dir.path(), before_write).unwrap();
        assert_eq!(claims[0].age, Some(Duration::ZERO));
        assert_eq!(retention_prune_plan_v1(&claims, |_| None, 60 * MIN, 100, 0), (vec![], 0));
    }

    #[test]
    fn incomplete_directory_scan_cannot_authorize_collection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}.material", Hash64::from_u64_word(312)));
        std::fs::write(&path, b"capture").unwrap();
        std::fs::write(dir.path().join("foreign"), b"unexpected regular file").unwrap();
        assert!(scan_retention_v1(dir.path(), std::time::SystemTime::now()).is_err());
        assert!(path.exists());
    }

    #[test]
    fn unreadable_header_or_age_pins_the_capture_group_under_pressure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}.material", Hash64::from_u64_word(311)));
        std::fs::write(&path, b"FPC").unwrap();
        std::fs::write(path.with_extension("answer"), b"answer").unwrap();
        let now = std::time::SystemTime::now() + 5000 * MIN;
        let (mut rows, _) = scan_retention_v1(dir.path(), now).unwrap();
        assert_eq!((rows.len(), rows[0].files.len(), rows[0].kind), (1, 2, RetainedKindV1::Unknown));
        assert_eq!(retention_prune_plan_v1(&rows, |_| None, MIN, 0, 1), (vec![], 1));
        rows[0].kind = RetainedKindV1::Attempt;
        rows[0].age = None;
        assert_eq!(retention_prune_plan_v1(&rows, |_| None, MIN, 0, 1), (vec![], 1));
    }

    #[test]
    fn pressure_plan_cannot_delete_a_capture_replaced_after_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(111);
        let material = dir.path().join(format!("{claim}.material"));
        let answer = dir.path().join(format!("{claim}.answer"));
        std::fs::write(&material, b"old capture").unwrap();
        std::fs::write(&answer, b"answer").unwrap();
        let (claims, _) = scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap();
        let (doomed, _) = retention_prune_plan_v1(&claims, |_| None, 60 * MIN, 0, 9);
        assert_eq!(doomed, vec![0]);

        let pin = pin_attempt_publication(claim);
        let replacement = dir.path().join("replacement");
        std::fs::write(&replacement, b"new").unwrap();
        std::fs::rename(replacement, &material).unwrap();
        drop(pin);
        assert_eq!(prune_retained_claims_v1(&claims, doomed, |_| Ok(false)), (0, 0));
        assert_eq!(std::fs::read(&material).unwrap(), b"new");
        assert_eq!(std::fs::read(&answer).unwrap(), b"answer");
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_retained_link_does_not_report_the_shared_inode_as_freed() {
        let dir = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(313);
        let path = dir.path().join(format!("{claim}.material"));
        std::fs::write(&path, b"retained bytes").unwrap();
        let link = dir.path().join("saved");
        std::fs::hard_link(&path, &link).unwrap();
        let (rows, _) = scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap();
        assert_eq!(rows[0].bytes, 0);
        assert_eq!(retention_prune_plan_v1(&rows, |_| None, 60 * MIN, 0, 1), (vec![], 1));
        assert_eq!(prune_retained_claims_v1(&rows, vec![0], |_| Ok(false)), (1, 0));
        assert_eq!(std::fs::read(link).unwrap(), b"retained bytes");
    }

    #[cfg(unix)]
    #[test]
    fn capture_aliases_count_once_only_when_the_group_owns_both_links() {
        let dir = tempfile::tempdir().unwrap();
        let claim = Hash64::from_u64_word(314);
        let material = dir.path().join(format!("{claim}.material"));
        let answer = material.with_extension("answer");
        std::fs::write(&material, vec![0x55; 65536]).unwrap();
        std::fs::hard_link(&material, &answer).unwrap();
        let saved = dir.path().join("checkpoint");
        std::fs::hard_link(&answer, &saved).unwrap();
        let scan = || scan_retention_v1(dir.path(), std::time::SystemTime::now()).unwrap().0;
        assert_eq!(scan()[0].bytes, 0);
        std::fs::remove_file(saved).unwrap();
        let rows = scan();
        let allocated = kaspa_utils::storage_budget::disk_usage(&material);
        assert!(allocated > 0);
        assert_eq!(rows[0].bytes, allocated);
        let (plan, short) = retention_prune_plan_v1(&rows, |_| None, 60 * MIN, 0, allocated);
        assert_eq!((&plan, short), (&vec![0], 0));
        assert_eq!(prune_retained_claims_v1(&rows, plan.clone(), |_| Ok(true)), (0, 0));
        assert!(material.exists() && answer.exists());
        assert_eq!(prune_retained_claims_v1(&rows, plan, |_| Ok(false)), (1, allocated));
        assert!(!material.exists() && !answer.exists());
    }

    #[test]
    fn retention_reclaim_reports_only_files_it_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut row = claim(1, RetainedKindV1::Attempt, 400, 90);
        let material = dir.path().join("claim.material");
        let missing = dir.path().join("gone.material");
        std::fs::write(&material, b"retained bytes").unwrap();
        std::fs::write(&missing, b"removed by another pass").unwrap();
        for path in [&material, &missing] {
            row.files.push(RetainedFileV1::new(path.clone(), &std::fs::metadata(path).unwrap()));
        }
        std::fs::remove_file(missing).unwrap();
        let allocated = kaspa_utils::storage_budget::disk_usage(&material);
        assert_eq!(prune_retained_claims_v1(&[row.clone()], vec![0], |_| Ok(false)), (1, allocated));
        assert!(!material.exists());
        assert_eq!(prune_retained_claims_v1(&[row], vec![0], |_| Ok(false)), (0, 0));
    }

    #[test]
    fn the_reserve_is_eight_gib_or_five_percent() {
        assert_eq!(retention_reserve_bytes_v1(0), 8 * GIB);
        assert_eq!(retention_reserve_bytes_v1(100 * GIB), 8 * GIB, "5 % of 100 GiB is under the floor");
        assert_eq!(retention_reserve_bytes_v1(1000 * GIB), 50 * GIB, "5 % of a 1 TiB-ish volume");
    }

    /// **With room to spare only the clock prunes; out of room, the oldest attempt captures go first,
    /// then foreign copies, and a free-prompt capture never goes.**
    #[test]
    fn under_its_floor_the_volume_gives_up_attempt_captures_oldest_first_and_never_a_free_prompt_one() {
        let claims = vec![
            claim(1, RetainedKindV1::Attempt, 10 * GIB, 30), // young
            claim(2, RetainedKindV1::Attempt, 10 * GIB, 50), // older, still young
            claim(3, RetainedKindV1::Attempt, 10 * GIB, 90), // past the 60-minute horizon
            claim(4, RetainedKindV1::FreePrompt, 10 * GIB, 5000),
            claim(5, RetainedKindV1::Foreign, 10 * GIB, 100),
        ];
        let live = |_: &Hash64| {
            Some(RetainedChainViewV1 {
                source: PalwClaimSourceV2::FreePrompt { quanta: 1, spent: Default::default() },
                phase: PalwClaimPhaseV2::Provisional,
                da_owed: false,
            })
        };
        // Plenty of room: the clock alone — only the attempt capture past its hour.
        let (doomed, short) = retention_prune_plan_v1(&claims, live, 60 * MIN, 100 * GIB, 8 * GIB);
        assert_eq!((doomed, short), (vec![2], 0));
        // 5 GiB free against an 8 GiB floor: the clock frees 10, which is enough.
        let (doomed, short) = retention_prune_plan_v1(&claims, live, 60 * MIN, 5 * GIB, 8 * GIB);
        assert_eq!((doomed, short), (vec![2], 0));
        // Nothing free against a 25 GiB floor: the expired one, then the oldest attempt, then the young one.
        let (doomed, short) = retention_prune_plan_v1(&claims, live, 60 * MIN, 0, 25 * GIB);
        assert_eq!((doomed, short), (vec![2, 1, 0], 0));
        // Against 45 GiB: every attempt capture and the foreign copy, and 5 GiB still short — the live
        // free-prompt capture is never taken, however full the disk.
        let (doomed, short) = retention_prune_plan_v1(&claims, live, 60 * MIN, 0, 45 * GIB);
        assert_eq!((doomed, short), (vec![2, 1, 0, 4], 5 * GIB));
        // A free-prompt claim the chain is done with goes on the clock (48 h), not on space.
        let done = |_: &Hash64| {
            Some(RetainedChainViewV1 {
                source: PalwClaimSourceV2::FreePrompt { quanta: 1, spent: Default::default() },
                phase: PalwClaimPhaseV2::Voided { voided_daa: 1, reason: R::ReceiptTimeout },
                da_owed: false,
            })
        };
        let (doomed, _) = retention_prune_plan_v1(&claims, done, 60 * MIN, 100 * GIB, 8 * GIB);
        assert_eq!(doomed, vec![2, 3]);
    }

    /// **P2-7 (ADR-0152 DA-8): what R-core's court can still ask for is kept.** Past `palw_rcore_plus`
    /// a `Final` free-prompt claim is still accused (`FinalRow`, whose default is S3), so its capture —
    /// past the 48 h clock and `Final`, which below the fence releases it — stays while `da_owed`, and
    /// goes on the clock once the claim's retention has passed. Space pressure also keeps every owed
    /// own/foreign copy, and reports the remaining deficit.
    #[test]
    fn p2_7_a_capture_the_da_court_can_still_ask_for_is_kept() {
        let fp = PalwClaimSourceV2::FreePrompt { quanta: 1, spent: Default::default() };
        let view =
            |da_owed: bool| RetainedChainViewV1 { source: fp.clone(), phase: PalwClaimPhaseV2::Final { final_daa: 9 }, da_owed };
        let claims = vec![claim(1, RetainedKindV1::FreePrompt, GIB, 5000)];
        let (doomed, _) = retention_prune_plan_v1(&claims, |_: &Hash64| Some(view(true)), 60 * MIN, 100 * GIB, 8 * GIB);
        assert!(doomed.is_empty(), "a Final claim a session can still open on keeps its capture");
        let (doomed, _) = retention_prune_plan_v1(&claims, |_: &Hash64| Some(view(false)), 60 * MIN, 100 * GIB, 8 * GIB);
        assert_eq!(doomed, vec![0], "past its retention (or below the fence) Final releases it at 48 h, as before");
        // The space rule can take the unowed copy, never the older owed one.
        let foreign = vec![claim(2, RetainedKindV1::Foreign, 10 * GIB, 100), claim(3, RetainedKindV1::Foreign, 10 * GIB, 900)];
        let owed = |claim: &Hash64| Some(view(*claim == Hash64::from_u64_word(3)));
        let (doomed, short) = retention_prune_plan_v1(&foreign, owed, 60 * MIN, 0, 5 * GIB);
        assert_eq!((doomed, short), (vec![0], 0), "the unowed copy frees the floor alone");
        let (doomed, short) = retention_prune_plan_v1(&foreign, owed, 60 * MIN, 0, 15 * GIB);
        assert_eq!((doomed, short), (vec![0], 5 * GIB), "space pressure cannot discharge the accepted material obligation");
        let unowed = |_: &Hash64| Some(view(false));
        let (doomed, _) = retention_prune_plan_v1(&foreign, unowed, 60 * MIN, 0, 5 * GIB);
        assert_eq!(doomed, vec![1], "with nothing owed, oldest first as before");
        // Both kinds of owed copy remain pinned. Replayability does not release a signed material duty.
        let attempt = |da_owed: bool| RetainedChainViewV1 {
            source: PalwClaimSourceV2::Attempt,
            phase: PalwClaimPhaseV2::Final { final_daa: 9 },
            da_owed,
        };
        let mixed = vec![claim(4, RetainedKindV1::Foreign, 10 * GIB, 900), claim(5, RetainedKindV1::Foreign, 10 * GIB, 100)];
        let owed_both = |claim: &Hash64| Some(if *claim == Hash64::from_u64_word(4) { view(true) } else { attempt(true) });
        let (doomed, short) = retention_prune_plan_v1(&mixed, owed_both, 60 * MIN, 0, 5 * GIB);
        assert_eq!((doomed, short), (vec![], 5 * GIB), "both committed copies remain owed");
        let (doomed, short) = retention_prune_plan_v1(&mixed, owed_both, 60 * MIN, 0, 15 * GIB);
        assert_eq!((doomed, short), (vec![], 15 * GIB), "neither accepted liability yields to the space rule");
        let own = vec![claim(6, RetainedKindV1::Attempt, 10 * GIB, 5000)];
        let (doomed, short) = retention_prune_plan_v1(&own, |_| Some(attempt(true)), 60 * MIN, 0, 15 * GIB);
        assert_eq!((doomed, short), (vec![], 15 * GIB), "an old own attempt is pinned by both age and pressure");
        let (doomed, short) = retention_prune_plan_v1(&own, |_| Some(attempt(false)), 60 * MIN, 0, 15 * GIB);
        assert_eq!((doomed, short), (vec![0], 5 * GIB), "the same capture yields once its actual obligation ends");
    }

    /// **The directory is read by its bytes and names**: an `FPC1` material is a free-prompt capture, a
    /// bare one an attempt capture with its answer beside it, `foreign/` holds copies, and a `.partial`
    /// older than an hour was abandoned.
    #[test]
    fn the_scan_classifies_by_bytes_and_pairs_material_with_answer() {
        let dir = std::env::temp_dir().join(format!("palw-retention-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("foreign")).unwrap();
        let a = Hash64::from_u64_word(1);
        let f = Hash64::from_u64_word(2);
        let g = Hash64::from_u64_word(3);
        std::fs::write(dir.join(format!("{a}.material")), [1u8, 2, 0, 0, 9]).unwrap();
        std::fs::write(dir.join(format!("{a}.answer")), [7u8; 3]).unwrap();
        std::fs::write(dir.join(format!("{f}.material")), b"FPC1rest").unwrap();
        std::fs::write(dir.join("foreign").join(format!("{g}.material")), [5u8; 6]).unwrap();
        let partial = dir.join(format!("{a}.material.partial"));
        std::fs::write(&partial, [0u8; 2]).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(2 * 3600);
        let (claims, abandoned) = scan_retention_v1(&dir, later).unwrap();
        assert_eq!(abandoned.len(), 1);
        assert_eq!(abandoned[0].0, Some(a));
        assert_eq!(abandoned[0].1.path, partial);
        let by = |c: &Hash64| claims.iter().find(|x| &x.claim == c).cloned().unwrap();
        let held = by(&a);
        let allocated = held.files.iter().map(|f| kaspa_utils::storage_budget::disk_usage(&f.path)).sum::<u64>();
        assert_eq!((held.kind, held.bytes, held.files.len()), (RetainedKindV1::Attempt, allocated, 2));
        assert_eq!(by(&f).kind, RetainedKindV1::FreePrompt);
        assert_eq!(by(&g).kind, RetainedKindV1::Foreign);
        assert!(by(&a).age.is_some_and(|age| age >= Duration::from_secs(7000)), "two hours after the writes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
