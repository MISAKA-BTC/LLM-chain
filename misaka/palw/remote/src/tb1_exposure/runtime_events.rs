//! Optional, bounded occurrence telemetry for the ordinary numerical workers.
//! Nothing in this module grants authority or changes a worker/consensus result.
//! Native receipt clocks are context only; occurrence clocks are never fed back.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_fast_worker_v1::{minimal_review::ReplayWorkV1, producer::ProducerWorkV1},
    palw_tb1::exec_registration::ExecRegistration,
};
use ring::{
    digest::{Context, SHA256},
    rand::{SecureRandom, SystemRandom},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const CONFIG_ENV: &str = "PALW_RUNTIME_EVENTS_CONFIG";
const MAX_ROW: usize = 32768;
const TERMINAL_RESERVE: u64 = 4096;
const MAX_CONFIG: u64 = 16384;
static SINK: OnceLock<Option<Mutex<Sink>>> = OnceLock::new();
static SEQUENCE: AtomicU64 = AtomicU64::new(1);
static ATTEMPTS: AtomicU64 = AtomicU64::new(1);
static DROPPED: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    version: u16,
    run_id: String,
    node_id: String,
    output: PathBuf,
    maximum_bytes: u64,
    maximum_sessions: u32,
    source_commit: Option<String>,
    startup_manifest_sha256: Option<String>,
    manual_audit_manifest_sha256: Option<String>,
}
struct Session {
    settings: Settings,
    id: String,
    boot_id: Option<String>,
    process_id: u32,
    initialized_utc: Option<String>,
    binary_sha256: String,
    binary_file_identity: Value,
    config_sha256: String,
    output_file: PathBuf,
    origin: Instant,
}
struct Sink {
    session: Arc<Session>,
    file: File,
    status: File,
    written: u64,
    last_sequence: u64,
    disabled: bool,
}
fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn diagnostic(state: &str, error_kind: Option<io::ErrorKind>, session: Option<&Session>) {
    // Error bodies and paths may contain private configuration; do not print them.
    let value = json!({"schema":"palw-runtime-events-status-v1","state":state,
        "error_kind":error_kind.map(|e|format!("{e:?}")),
        "pid":std::process::id(),"observer_session_id":session.map(|s|&s.id),
        "run_id":session.map(|s|&s.settings.run_id),"node_id":session.map(|s|&s.settings.node_id),
        "output_basename":session.and_then(|s|s.output_file.file_name().map(|p|p.to_string_lossy().into_owned())),
        "experiment_started":false,"coverage_complete":false});
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "PALW_RUNTIME_TELEMETRY_STATUS {value}");
}
fn is_label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn sha256_reader(mut file: File) -> io::Result<String> {
    if !file.metadata()?.is_file() || file.metadata()?.len() > (2u64 << 30) {
        return Err(invalid("telemetry executable is not a bounded regular file"));
    }
    let mut hash = Context::new(&SHA256);
    let mut buffer = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total = total.checked_add(n as u64).ok_or_else(|| invalid("executable size overflow"))?;
        if total > (2u64 << 30) {
            return Err(invalid("executable grew beyond telemetry hash bound"));
        }
        hash.update(&buffer[..n]);
    }
    Ok(faster_hex::hex_string(hash.finish().as_ref()))
}
#[cfg(target_os = "linux")]
fn boot_identity() -> Option<String> {
    let file = File::open("/proc/sys/kernel/random/boot_id").ok()?;
    let mut text = String::new();
    file.take(129).read_to_string(&mut text).ok()?;
    let text = text.trim();
    (text.len() <= 128 && is_label(text)).then(|| format!("linux:{text}"))
}
#[cfg(target_os = "macos")]
fn boot_identity() -> Option<String> {
    let mut bytes = [0u8; 128];
    let mut size = bytes.len();
    let name = b"kern.bootsessionuuid\0";
    let rc = unsafe { libc::sysctlbyname(name.as_ptr().cast(), bytes.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) };
    if rc != 0 || size == 0 || size > bytes.len() {
        return None;
    }
    let end = bytes[..size].iter().position(|b| *b == 0).unwrap_or(size);
    let value = std::str::from_utf8(&bytes[..end]).ok()?;
    is_label(value).then(|| format!("macos:{value}"))
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn boot_identity() -> Option<String> {
    None
}

struct Stamp {
    utc: Option<String>,
    utc_unix_ns: Option<String>,
    monotonic_ns: String,
}
fn utc_text(time: SystemTime) -> (Option<String>, Option<String>) {
    let Ok(elapsed) = time.duration_since(UNIX_EPOCH) else {
        return (None, None);
    };
    let Ok(seconds) = libc::time_t::try_from(elapsed.as_secs()) else {
        return (None, None);
    };
    let mut broken = std::mem::MaybeUninit::<libc::tm>::uninit();
    let ptr = unsafe { libc::gmtime_r(&seconds, broken.as_mut_ptr()) };
    if ptr.is_null() {
        return (None, Some(elapsed.as_nanos().to_string()));
    }
    let broken = unsafe { broken.assume_init() };
    let text = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:09}Z",
        broken.tm_year + 1900,
        broken.tm_mon + 1,
        broken.tm_mday,
        broken.tm_hour,
        broken.tm_min,
        broken.tm_sec,
        elapsed.subsec_nanos()
    );
    (Some(text), Some(elapsed.as_nanos().to_string()))
}
impl Session {
    fn stamp(&self) -> Stamp {
        // Adjacent, independent clock reads. Neither is derived from native time.
        let monotonic_ns = self.origin.elapsed().as_nanos().to_string();
        let (utc, utc_unix_ns) = utc_text(SystemTime::now());
        Stamp { utc, utc_unix_ns, monotonic_ns }
    }
    fn common(&self, kind: &str, stamp: Stamp, sequence: u64) -> Value {
        json!({"schema":"palw-runtime-events-v1","kind":kind,
            "run_id":self.settings.run_id,"node_id":self.settings.node_id,
            "observer_session_id":self.id,"process_id":self.process_id,
            "boot_id":self.boot_id,
            "process_start_identity":{"process_instance":self.id,"pid":self.process_id,
                "basis":"telemetry-session initialized inside this process; not OS launch time",
                "telemetry_initialized_utc":self.initialized_utc},
            "source_build_sha256":self.binary_sha256,
            "output_basename":self.output_file.file_name().map(|p|p.to_string_lossy().into_owned()),
            "source_build_file_identity":self.binary_file_identity,
            "source_build_basis":if cfg!(target_os="linux"){"running /proc/self/exe handle"}else{"current_exe file at initialization; bind to OS startup manifest"},
            "source_commit":self.settings.source_commit,
            "source_commit_basis":"operator-declared; reconcile with fixed startup manifest",
            "config_sha256":self.config_sha256,
            "evidence_refs":{"startup_manifest_sha256":self.settings.startup_manifest_sha256,
                "manual_audit_manifest_sha256":self.settings.manual_audit_manifest_sha256},
            "event_key":format!("{}:{sequence}",self.id),"observation_seq":sequence.to_string(),
            "utc":stamp.utc,"utc_unix_ns":stamp.utc_unix_ns,
            "monotonic_ns":stamp.monotonic_ns,
            "monotonic_domain":format!("std::Instant/boot/{}/process/{}",self.boot_id.as_deref().unwrap_or("unavailable"),self.id),
            "timestamp_basis":"occurrence","native_ms":Value::Null,
            "dropped_before":DROPPED.load(Ordering::Relaxed).to_string(),
            "experiment_window_authority":false,"native_acceptance_block":Value::Null,
            "selected_state":Value::Null})
    }
}
impl Sink {
    fn status(&mut self, state: &str) -> io::Result<()> {
        let value = json!({"schema":"palw-runtime-events-status-v1","state":state,
            "run_id":self.session.settings.run_id,"node_id":self.session.settings.node_id,
            "observer_session_id":self.session.id,"source_build_sha256":self.session.binary_sha256,
            "output_basename":self.session.output_file.file_name().map(|p|p.to_string_lossy().into_owned()),
            "written_bytes":self.written.to_string(),"last_written_sequence":self.last_sequence.to_string(),
            "dropped_events":DROPPED.load(Ordering::Relaxed).to_string(),
            "maximum_bytes":self.session.settings.maximum_bytes.to_string(),
            "boot_identity_available":self.session.boot_id.is_some(),
            "experiment_started":false,"coverage_complete":false,
            "note":"active is sink health only; reconcile sequence, endpoints, worker lifetimes and experiment window separately"});
        let bytes = serde_json::to_vec(&value)?;
        if bytes.len() > MAX_ROW {
            return Err(invalid("telemetry status exceeds bound"));
        }
        self.status.seek(SeekFrom::Start(0))?;
        self.status.write_all(&bytes)?;
        self.status.write_all(b"\n")?;
        self.status.set_len(bytes.len() as u64 + 1)?;
        self.status.sync_data()
    }
    fn append(&mut self, value: Value, sequence: u64) -> io::Result<()> {
        if self.disabled {
            return Ok(());
        }
        let mut bytes = serde_json::to_vec(&value)?;
        if bytes.len() + 1 > MAX_ROW {
            return Err(invalid("telemetry row exceeds bound"));
        }
        bytes.push(b'\n');
        let next = self.written.checked_add(bytes.len() as u64).ok_or_else(|| invalid("telemetry size overflow"))?;
        if next + TERMINAL_RESERVE > self.session.settings.maximum_bytes {
            self.disabled = true;
            DROPPED.fetch_add(1, Ordering::Relaxed);
            let terminal = json!({"schema":"palw-runtime-events-v1","kind":"telemetry_stopped",
                "observer_session_id":self.session.id,"reason":"maximum_bytes",
                "last_written_sequence":self.last_sequence.to_string(),
                "dropped_events":DROPPED.load(Ordering::Relaxed).to_string(),"coverage_complete":false});
            let mut row = serde_json::to_vec(&terminal)?;
            row.push(b'\n');
            if self.written + row.len() as u64 <= self.session.settings.maximum_bytes {
                self.file.write_all(&row)?;
                self.written += row.len() as u64;
                self.file.sync_data()?;
            }
            self.status("capacity_exhausted")?;
            diagnostic("capacity_exhausted", None, Some(&self.session));
            return Ok(());
        }
        self.file.write_all(&bytes)?;
        self.written = next;
        self.last_sequence = sequence;
        self.file.sync_data()?;
        self.status("active")
    }
}
fn create_outputs(output: &std::path::Path) -> io::Result<(File, File)> {
    let status_path = PathBuf::from(format!("{}.status.json", output.to_string_lossy()));
    // New session, new files. Never append to a prior partial session or truncate a journal.
    let create = |path: &std::path::Path| {
        OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
    };
    let file = create(output)?;
    let status = create(&status_path)?;
    File::open(output.parent().ok_or_else(|| invalid("telemetry output has no parent"))?)?.sync_all()?;
    Ok((file, status))
}
fn create_session_outputs(settings: &Settings, id: &str) -> io::Result<(PathBuf, File, File)> {
    let directory = settings.output.parent().ok_or_else(|| invalid("telemetry prefix has no parent"))?;
    let base = settings.output.file_name().and_then(|p| p.to_str()).ok_or_else(|| invalid("invalid telemetry prefix"))?;
    let namespace = format!("{base}.{}.{}.", settings.run_id, settings.node_id);
    let basename = format!("{namespace}{id}.jsonl");
    if basename.len() > 240 || !is_label(id) {
        return Err(invalid("telemetry session basename exceeds bound"));
    }
    // A finite observational namespace, independent of all signing/ledger locks.
    // Cooperating process restarts reserve a new name under one short kernel lock.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(directory.join(format!("{namespace}sessions.lock")))?;
    if !lock.metadata()?.is_file() {
        return Err(invalid("telemetry session lock is not regular"));
    }
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut sessions = 0u32;
    for (index, entry) in std::fs::read_dir(directory)?.enumerate() {
        if index >= 8192 {
            return Err(invalid("telemetry session directory scan exceeds bound"));
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(&namespace) && name.ends_with(".jsonl") {
            if !entry.file_type()?.is_file() {
                return Err(invalid("unexpected telemetry session artifact"));
            }
            sessions += 1;
            if sessions >= settings.maximum_sessions {
                return Err(invalid("telemetry maximum sessions exhausted"));
            }
        }
    }
    let output = directory.join(basename);
    let (file, status) = create_outputs(&output)?;
    Ok((output, file, status))
}
fn initialize() -> Option<Mutex<Sink>> {
    let Some(path) = std::env::var_os(CONFIG_ENV) else {
        diagnostic("disabled_missing_config", None, None);
        return None;
    };
    let initialized = || -> io::Result<Sink> {
        let config = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
        if !config.metadata()?.is_file() || config.metadata()?.len() > MAX_CONFIG {
            return Err(invalid("invalid bounded telemetry configuration"));
        }
        let mut raw = Vec::new();
        config.take(MAX_CONFIG + 1).read_to_end(&mut raw)?;
        if raw.len() as u64 > MAX_CONFIG {
            return Err(invalid("telemetry configuration grew beyond bound"));
        }
        let settings: Settings = serde_json::from_slice(&raw)?;
        if settings.version != 1
            || !is_label(&settings.run_id)
            || !is_label(&settings.node_id)
            || !settings.output.is_absolute()
            || !(65536..=1u64 << 30).contains(&settings.maximum_bytes)
            || !(1..=1024).contains(&settings.maximum_sessions)
            || settings.source_commit.as_deref().is_some_and(|s| !is_hex(s, 40))
            || settings.startup_manifest_sha256.as_deref().is_some_and(|s| !is_hex(s, 64))
            || settings.manual_audit_manifest_sha256.as_deref().is_some_and(|s| !is_hex(s, 64))
        {
            return Err(invalid("invalid finite telemetry configuration"));
        }
        let executable = if cfg!(target_os = "linux") { PathBuf::from("/proc/self/exe") } else { std::env::current_exe()? };
        let binary = File::open(executable)?;
        let before = binary.metadata()?;
        let binary_sha256 = sha256_reader(binary.try_clone()?)?;
        let after = binary.metadata()?;
        if (before.dev(), before.ino(), before.len(), before.mtime(), before.mtime_nsec())
            != (after.dev(), after.ino(), after.len(), after.mtime(), after.mtime_nsec())
        {
            return Err(invalid("telemetry executable changed during hash"));
        }
        let binary_file_identity = json!({"device":after.dev().to_string(),"inode":after.ino().to_string(),
            "bytes":after.len().to_string(),"mtime_seconds":after.mtime().to_string(),"mtime_ns":after.mtime_nsec().to_string()});
        let config_sha256 = faster_hex::hex_string(ring::digest::digest(&SHA256, &raw).as_ref());
        let mut nonce = [0u8; 16];
        SystemRandom::new().fill(&mut nonce).map_err(|_| invalid("telemetry session entropy unavailable"))?;
        let process_id = std::process::id();
        let id = format!("{process_id}-{}", faster_hex::hex_string(&nonce));
        let initialized_utc = utc_text(SystemTime::now()).0;
        let (output_file, file, status) = create_session_outputs(&settings, &id)?;
        let session = Arc::new(Session {
            settings,
            id,
            boot_id: boot_identity(),
            process_id,
            initialized_utc,
            binary_sha256,
            binary_file_identity,
            config_sha256,
            output_file,
            origin: Instant::now(),
        });
        let mut sink = Sink { session, file, status, written: 0, last_sequence: 0, disabled: false };
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut header = sink.session.common("telemetry_session_started", sink.session.stamp(), sequence);
        header["coverage_complete"] = json!(false);
        header["note"] = json!("worker occurrence evidence only; no experiment start or native acceptance");
        sink.append(header, sequence)?;
        diagnostic("active_session_started", None, Some(&sink.session));
        Ok(sink)
    };
    match initialized() {
        Ok(sink) => Some(Mutex::new(sink)),
        Err(error) => {
            diagnostic("disabled_initialization_failed", Some(error.kind()), None);
            None
        }
    }
}
fn session() -> Option<Arc<Session>> {
    let sink = SINK.get_or_init(initialize).as_ref()?;
    match sink.lock() {
        Ok(sink) if !sink.disabled => Some(Arc::clone(&sink.session)),
        _ => None,
    }
}
fn emit(session: &Session, mut value: Value, kind: &str, stamp: Stamp) {
    let Some(lock) = SINK.get().and_then(Option::as_ref) else {
        return;
    };
    let Ok(mut sink) = lock.try_lock() else {
        SEQUENCE.fetch_add(1, Ordering::Relaxed);
        if DROPPED.fetch_add(1, Ordering::Relaxed) == 0 {
            diagnostic("event_dropped_sink_busy", None, Some(session));
        }
        return;
    };
    if sink.disabled {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // Sequence is append order. The occurrence stamp was captured at the caller,
    // before lock/serialization/storage. Busy drops reserve a visible sequence gap.
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let common = session.common(kind, stamp, sequence);
    if let (Some(target), Some(source)) = (value.as_object_mut(), common.as_object()) {
        target.extend(source.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    if let Err(error) = sink.append(value, sequence) {
        sink.disabled = true;
        DROPPED.fetch_add(1, Ordering::Relaxed);
        let _ = sink.status("io_failed_or_invalid_record");
        diagnostic("io_failed_or_invalid_record", Some(error.kind()), Some(session));
    }
}

/// Public identifiers only. No token inputs, seeds, keys, signatures or error body.
pub struct Observation {
    session: Option<Arc<Session>>,
    identity: Value,
    attempt: String,
}
impl Observation {
    fn new(identity: Value) -> Self {
        let session = session();
        let attempt = ATTEMPTS.fetch_add(1, Ordering::Relaxed).to_string();
        Self { session, identity, attempt }
    }
    /// Relate the finished inference to a derived candidate, before signing or inclusion.
    pub fn paid_ticket(&self, claim: Option<Hash64>) {
        self.event("paid_ticket_evaluated", claim, json!({"qualified":claim.is_some()}), concat!(file!(), "::paid_ticket"));
    }
    pub(super) fn event(&self, kind: &str, claim: Option<Hash64>, details: Value, callsite: &str) {
        let Some(session) = &self.session else {
            return;
        };
        let stamp = session.stamp();
        let mut row = self.identity.clone();
        if self.identity["worker_path"] == "paid_hex64" {
            // CLOCK_MONOTONIC shares an origin across processes on this boot.
            let mut time = std::mem::MaybeUninit::<libc::timespec>::uninit();
            if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, time.as_mut_ptr()) } == 0 {
                let time = unsafe { time.assume_init() };
                let ns = i128::from(time.tv_sec) * 1_000_000_000 + i128::from(time.tv_nsec);
                row["host_monotonic_ns"] = json!(ns.to_string());
            }
        }
        row["attempt_id"] = json!(format!("{}:{}", session.id, self.attempt));
        row["source_callsite"] = json!(callsite);
        if let Some(claim) = claim {
            row["claim_id"] = json!(claim);
        }
        row["details"] = details;
        emit(session, row, kind, stamp);
    }
    pub fn begin<'a>(&'a self, start: &str, end: &'static str, callsite: &'static str) -> Phase<'a> {
        self.event(start, None, json!({"outcome":"started"}), callsite);
        Phase { observation: self, end, callsite, finished: false }
    }
}
pub struct Phase<'a> {
    observation: &'a Observation,
    end: &'static str,
    callsite: &'static str,
    finished: bool,
}
impl Phase<'_> {
    pub fn finish(mut self, outcome: &str, claim: Option<Hash64>, error_kind: Option<io::ErrorKind>) {
        self.finished = true;
        self.observation.event(
            self.end,
            claim,
            json!({"outcome":outcome,
            "error_kind":error_kind.map(|e|format!("{e:?}"))}),
            self.callsite,
        );
    }
}
impl Drop for Phase<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.observation.event(
                self.end,
                None,
                json!({"outcome":if std::thread::panicking(){"panicked"}else{"incomplete"},
                "reason":"scope_exit_without_finish","complete":false}),
                self.callsite,
            );
        }
    }
}
/// Public IDs derived after the worker checks the registration, inventory and producer bond.
pub struct PaidMinerIdentity {
    pub model: Hash64,
    pub inventory: Hash64,
    pub owner: Hash64,
    pub producer: Hash64,
}

/// The paid HEX64 worker binds work to a signed EXEC slot, including on a Ticket miss.
pub fn paid_miner(
    identity: PaidMinerIdentity,
    genesis: Hash64,
    network: Hash64,
    registration: Hash64,
    job: Hash64,
    close: Hash64,
    slot: u64,
    descriptor: Hash64,
    attempt: [u8; 32],
    gc2_work: Option<(Hash64, Hash64)>,
) -> Observation {
    Observation::new(json!({
        "role":"miner", "genesis":genesis, "worker_path":"paid_hex64", "identity_complete":true,
        "model_id":identity.model, "inventory_root":identity.inventory,
        "owner_id":identity.owner, "producer_id":identity.producer,
        "job_id":job, "job_id_basis":"signed_exec_slot_reservation", "network_id":network,
        "registration_id":registration, "execution_anchor":close, "exec_slot":slot.to_string(),
        "descriptor":descriptor, "attempt_label":faster_hex::hex_string(&attempt),
        "canonical_attempt":gc2_work.map(|(attempt, _)|attempt), "work_key":gc2_work.map(|(_, key)|key)
    }))
}
/// One bounded observation per Holder. A dropped observation, restart or
/// subsequent Original cannot synthesize a receipt or change worker state.
pub struct OriginalWatch {
    claim: Hash64,
    offer: Hash64,
    hashes: Vec<Hash64>,
    last_tip: Option<Hash64>,
    receipt: Option<(Hash64, Hash64)>,
    deadline: u64,
}

impl OriginalWatch {
    // A later selected point must still have time under the actual lease,
    // review and Job. The process clock cannot answer this question.
    fn remaining(&self, native: &dyn ConsensusApi, tip: Hash64, candidate: u64) -> io::Result<Option<(u64, u64, u64)>> {
        let mut observed = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            let offer = state.fast_cycle_offer(self.offer)?.ok_or(io::ErrorKind::WouldBlock)?;
            let review = offer.offer.review.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
            let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or(io::ErrorKind::WouldBlock)?;
            let elapsed = state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
            let now = lease.profile.origin_ms.checked_add(elapsed).ok_or(io::ErrorKind::InvalidData)?;
            if point.block == tip
                && offer.id() == self.offer
                && !lease.closed()
                && now < review.original_deadline_ms
                && point.daa_score < review.original_deadline_daa
                && candidate < review.original_deadline_daa.min(self.deadline)
            {
                observed = Some((now, review.original_deadline_ms, review.original_deadline_daa));
            }
            Ok(())
        })?;
        Ok(observed)
    }

    pub fn poll(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> bool {
        use kaspa_consensus_core::hashing::tx::hash;
        if self.last_tip == Some(tip) {
            return false;
        }
        self.last_tip = Some(tip);
        let Ok(Some(block)) = native.palw_qf1_original_block(tip, self.claim) else {
            return self.receipt.is_some() || native.get_virtual_daa_score() >= self.deadline;
        };
        if let Some((original, previous)) = self.receipt {
            if block == original
                && native.is_chain_ancestor_of(previous, tip).unwrap_or(false)
                && let Ok((_, daa)) = native.palw_tb1_candidate_clock(tip)
                && let Ok(Some((now, end_ms, end_daa))) = self.remaining(native, tip, daa)
                && kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch).is_ok()
            {
                Observation::new(json!({"offer_id":self.offer,"role":"miner","worker_path":"original_carriage"})).event(
                    "original_window_open",
                    Some(self.claim),
                    json!({"block":block,"previous":previous,
                        "selected_tip":tip,"candidate_daa":daa,"native_clock_ms":now,
                        "review_end_ms":end_ms,"review_end_daa":end_daa}),
                    concat!(file!(), "::OriginalWatch::poll"),
                );
            }
            return true;
        }
        let Ok(body) = native.get_block(block) else { return false };
        let Ok(parent) = native.get_selected_parent_hash(block) else { return false };
        let mut found = Vec::new();
        for tx in body.transactions.iter() {
            let id = hash(tx);
            if self.hashes.contains(&id) {
                found.push(id);
            }
        }
        if found != self.hashes || kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch).is_err() {
            return false;
        }
        Observation::new(json!({"offer_id":self.offer,"role":"miner","worker_path":"original_carriage"})).event(
            "original_selected",
            Some(self.claim),
            json!({"parent":parent,"block":block,"daa":body.header.daa_score,
                "selected_tip":tip,"signed_hashes":found}),
            concat!(file!(), "::OriginalWatch::poll"),
        );
        self.receipt = Some((block, tip));
        false
    }
}

/// Same-process timestamps only. A checked template is not a selected receipt.
pub fn original_carriage(
    source: Option<(Hash64, Hash64)>,
    parent: Hash64,
    deadline: u64,
    transactions: &[kaspa_consensus_core::tx::Transaction],
) -> Option<OriginalWatch> {
    if transactions.len() != 4 || session().is_none() {
        return None;
    }
    let hashes: Vec<_> = transactions.iter().map(kaspa_consensus_core::hashing::tx::hash).collect();
    let ids: Vec<_> = transactions.iter().map(|tx| tx.id()).collect();
    let identity = json!({"offer_id":source.map(|s|s.0),"role":"miner","worker_path":"original_carriage"});
    Observation::new(identity).event(
        if source.is_some() { "original_funded" } else { "four_carrier_template" },
        source.map(|s| s.1),
        json!({"parent":parent,"deadline_exclusive":deadline,"txids":ids,"signed_hashes":hashes}),
        concat!(file!(), "::original_carriage"),
    );
    source.map(|(offer, claim)| OriginalWatch { offer, claim, hashes, last_tip: None, receipt: None, deadline })
}

pub(super) fn producer(work: &ProducerWorkV1) -> Observation {
    let r = ExecRegistration::inspect_context(&work.context).ok();
    let cycle = r.as_ref().and_then(|r| r.fast_final);
    let offer = &work.offer.offer;
    Observation::new(
        json!({"identity_complete":cycle.is_some(),"job_start_semantics":"numerical worker entry after ordinary admission and authenticated EXEC input",
        "job_id":work.offer.id(),"native_job_id":offer.job.job,"offer_id":work.offer.id(),
        "lease_id":offer.lease,"stream_id":offer.lease,"profile_id":offer.profile,
        "network_id":offer.network,"registration_id":r.as_ref().map(|r|Hash64::from_bytes(r.key)),
        "cycle":offer.cycle_sequence.to_string(),
        "role_epoch":cycle.map(|c|c.role_epoch.to_string()),"role_assignment":cycle.map(|c|c.role_assignment),
        "generation":cycle.map(|c|format!("{}:{}",c.role_epoch,c.role_assignment)),
        "scheduled_native_ms":cycle.map(|c|c.cycle_start_ms.to_string()),
        "offer_accepted_native_ms":work.offer.accepted_clock_ms.to_string(),
        "offer_accepted_block":work.offer.accepted.block,
        "execution_anchor":work.proposal.execution_close,
        "work_key":work.input.work_key(),"canonical_attempt":work.input.canonical_attempt(),
        "claim_id":Value::Null,"allocation_id":Value::Null,"role":"miner"}),
    )
}
pub(super) fn review(native: &dyn ConsensusApi, tip: Hash64, work: &ReplayWorkV1) -> Observation {
    let mut identity = json!({"identity_complete":false,"job_id":Value::Null,"native_job_id":work.history.job,
        "offer_id":Value::Null,"lease_id":Value::Null,"stream_id":Value::Null,"profile_id":Value::Null,
        "network_id":work.context.network_id,"registration_id":work.context.registration_id,
        "cycle":Value::Null,"role_epoch":Value::Null,"role_assignment":Value::Null,"generation":Value::Null,
        "scheduled_native_ms":Value::Null,"offer_accepted_native_ms":Value::Null,"offer_accepted_block":Value::Null,
        "execution_anchor":work.context.execution_anchor,"work_key":work.subject.work_key,
        "canonical_attempt":work.subject.attempt,"claim_id":work.claim,"allocation_id":work.allocation,
        "role":work.role,"original_source_identity":{"claim":work.claim,"block":work.original_block,
            "execution_contract":work.context.original_contract},"identity_read_tip":tip});
    // Only opt-in observation reads this projection. Read failures mark incomplete
    // telemetry; they never replace the already verified replay decision.
    if session().is_some() {
        let mut called = 0u32;
        let result = native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            called += 1;
            let Some(offer) = state.minimal_review_original_offer(work.claim)? else {
                return Ok(());
            };
            let Some(lease) = state.fast_cycle_lease(offer.offer.lease)? else {
                return Ok(());
            };
            let Some(source) = kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_observation(state, work.claim)?
            else {
                return Ok(());
            };
            if source.original_block() != work.original_block
                || source.execution_anchor() != work.context.execution_anchor
                || source.exec_slot() != work.context.exec_slot
                || source.work_key() != work.subject.work_key
                || offer.offer.job.job != work.history.job
                || offer.offer.profile != lease.profile.id()
            {
                return Ok(());
            }
            let scheduled = lease.profile.cycle_start(offer.offer.cycle_sequence).ok();
            if scheduled.is_none() {
                return Ok(());
            }
            identity["job_id"] = json!(offer.id());
            identity["offer_id"] = json!(offer.id());
            identity["lease_id"] = json!(offer.offer.lease);
            identity["stream_id"] = json!(offer.offer.lease);
            identity["profile_id"] = json!(offer.offer.profile);
            identity["cycle"] = json!(offer.offer.cycle_sequence.to_string());
            identity["role_epoch"] = json!(lease.lease.role_epoch.to_string());
            identity["role_assignment"] = json!(lease.lease.role_assignment);
            identity["generation"] = json!(format!("{}:{}", lease.lease.role_epoch, lease.lease.role_assignment));
            identity["scheduled_native_ms"] = json!(scheduled.map(|n| n.to_string()));
            identity["offer_accepted_native_ms"] = json!(offer.accepted_clock_ms.to_string());
            identity["offer_accepted_block"] = json!(offer.accepted.block);
            identity["identity_complete"] = json!(true);
            Ok(())
        });
        if result.is_err() || called != 1 {
            identity["identity_complete"] = json!(false);
            identity["identity_read_error"] = json!("selected identity unavailable");
        }
    }
    Observation::new(identity)
}

#[cfg(test)]
#[path = "runtime_events_tests.rs"]
mod tests;
