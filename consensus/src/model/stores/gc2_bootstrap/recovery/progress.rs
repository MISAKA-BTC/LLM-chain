//! Local startup telemetry, outside both RocksDB generations. Never read by
//! the recovery state machine. A crash can leave an old sample, even one
//! from a different attempt with the same manifest and generation number.
use super::{availability::Wait, Hash64, Params, configured, freshness, invalid, pages::Transfer};
use serde::{Deserialize, Serialize};
use kaspa_consensus_core::errors::consensus::HistoryReadV1;
use crate::pipeline::virtual_processor::VirtualStateProcessor;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "gc2-startup-v1.json";
const MAX: u64 = 4096;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Stage {
    CheckingOwner,
    Opening,
    CheckingPrefix,
    Fetching,
    Reopening,
    CheckingRoots,
    CheckingHistory,
    CheckingMaterials,
    CheckingExecution,
    Switching,
    Retiring,
    AwaitingRpc,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Hold {
    Checkpoint,
    Storage,
    Memory,
    Source,
    InvalidData,
    GenerationChanged,
    Interrupted,
    Continue,
    Unavailable,
}

impl Hold {
    fn history(self) -> Option<HistoryReadV1> {
        Some(match self {
            Self::Checkpoint => return None,
            Self::Memory => HistoryReadV1::Memory,
            Self::Storage => HistoryReadV1::Storage,
            Self::Source => HistoryReadV1::Source,
            Self::GenerationChanged => HistoryReadV1::GenerationChanged,
            Self::InvalidData => HistoryReadV1::InvalidData,
            Self::Interrupted => HistoryReadV1::Interrupted,
            Self::Continue => HistoryReadV1::Continue,
            Self::Unavailable => HistoryReadV1::Unavailable,
        })
    }

    fn from_error(error: &io::Error) -> Self {
        // ConnBuilder retains RocksDB's error behind io::Error::other.
        if error.get_ref().and_then(|cause| cause.downcast_ref::<rocksdb::Error>())
            .is_some_and(|db| matches!(db.kind(), rocksdb::ErrorKind::Corruption | rocksdb::ErrorKind::NotFound)) {
            return Self::InvalidData;
        }
        match VirtualStateProcessor::history_read_kind_v1(error) {
            HistoryReadV1::Continue => Self::Continue,
            HistoryReadV1::Memory => Self::Memory,
            HistoryReadV1::Storage => Self::Storage,
            HistoryReadV1::Source => Self::Source,
            HistoryReadV1::GenerationChanged => Self::GenerationChanged,
            HistoryReadV1::InvalidData => Self::InvalidData,
            HistoryReadV1::Interrupted => Self::Interrupted,
            HistoryReadV1::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sample {
    version: u8,
    network: String,
    genesis: Hash64,
    profile: Hash64,
    block: Hash64,
    manifest_sha256: String,
    attempt: String,
    sequence: u64,
    sampled_at_ms: u64,
    stage: Stage,
    hold: Option<Hold>,
    inventory_pages: u64,
    inventory_bytes: u64,
    resumed_pages: u64,
    local_pages: u64,
    https_pages: u64,
    attempted_reads: u64,
    staged_bytes: u64,
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Sample {
    fn validate(&self) -> io::Result<u64> {
        let bad = || invalid("invalid GC2 startup observation");
        let copied = self.local_pages.checked_add(self.https_pages).ok_or_else(bad)?;
        let total = copied.checked_add(self.resumed_pages).ok_or_else(bad)?;
        if self.version != 1
            || !hex(&self.attempt, 32)
            || !hex(&self.manifest_sha256, 64)
            || self.sequence == 0
            || self.sampled_at_ms == 0
            || self.block == Hash64::default()
            || self.profile == Hash64::default()
            || self.genesis == Hash64::default()
            || !(1..=65536).contains(&self.inventory_pages)
            || total > self.inventory_pages
            || self.inventory_bytes < 9 * self.inventory_pages
            || self.staged_bytes > self.inventory_bytes
            || self.attempted_reads < copied
            || self.staged_bytes < 9 * copied
            || (copied == 0) != (self.staged_bytes == 0)
            || (matches!(self.stage, Stage::CheckingOwner | Stage::Opening) && total != 0)
            || (self.stage == Stage::CheckingPrefix && copied != 0)
            || (total != 0 && total != self.inventory_pages && !matches!(self.stage, Stage::CheckingPrefix | Stage::Fetching))
            || (self.stage == Stage::AwaitingRpc && self.hold.is_some())
        {
            return Err(bad());
        }
        if self.inventory_bytes > self.inventory_pages * (128 << 20)
            || self.staged_bytes > copied * (128 << 20)
            || self.inventory_bytes - self.staged_bytes < (self.inventory_pages - copied) * 9
        {
            return Err(bad());
        }
        Ok(total)
    }
    fn write(&self, root: &Path) -> io::Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > MAX {
            return Err(invalid("oversized GC2 startup observation"));
        }
        let target = root.join(FILE);
        let tmp = root.join(".gc2-startup-v1.next");
        // Only the process holding the management database writer creates
        // these two reserved entries. Never truncate an existing inode.
        for path in [&target, &tmp] {
            match fs::symlink_metadata(path) {
                Ok(m) if m.is_file() && m.len() <= MAX => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                _ => return Err(invalid("unexpected GC2 observation entry")),
            }
            // Do not displace unrelated user data. A crash can leave a
            // partial prefix of our reserved temporary entry.
            let mut old = Vec::new();
            fs::File::open(path)?.take(MAX + 1).read_to_end(&mut old)?;
            if old.len() as u64 > MAX {
                return Err(invalid("oversized GC2 observation entry"));
            }
            if path == &tmp {
                let header = br#"{"version":1,"network":"#;
                if !old.starts_with(header) && !header.starts_with(&old) {
                    return Err(invalid("foreign GC2 temporary entry"));
                }
                fs::remove_file(path)?;
            } else {
                serde_json::from_slice::<Sample>(&old)?.validate()?;
            }
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(tmp, target)?;
        #[cfg(unix)]
        fs::File::open(root)?.sync_all()?;
        Ok(())
    }
}

/// No connection, signing key, database open, resumption or consensus
/// authority. The pin must come from the local operator, never the sample.
pub fn read_startup(root: &Path, params: &Params, pin: &str) -> io::Result<serde_json::Value> {
    if !hex(pin, 64) || !fs::symlink_metadata(root)?.is_dir() {
        return Err(invalid("expected the consensus directory and the locally pinned manifest digest"));
    }
    let path = root.join(FILE);
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() || meta.len() > MAX {
        return Err(invalid("invalid GC2 startup sample file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Err(invalid("oversized GC2 startup sample"));
    }
    let row: Sample = serde_json::from_slice(&bytes)?;
    let done = row.validate()?;
    if row.network != params.net.to_string()
        || row.genesis != params.genesis.hash
        || row.manifest_sha256 != pin
        || params.isolated_gc2_profile().map(|p| p.id()) != Some(row.profile)
    {
        return Err(invalid("GC2 startup scope differs from local network, genesis, profile or manifest"));
    }
    Ok(observation(row, done))
}

fn observation(row: Sample, done: u64) -> serde_json::Value {
    let history = row.hold.and_then(Hold::history);
    let resume = match (row.hold, row.stage) {
        (Some(Hold::Checkpoint), _) => "independentlyAdoptFreshCheckpoint",
        (Some(Hold::Storage), _) => "restoreStorageHeadroom",
        (Some(Hold::Memory), _) => "restoreMemoryHeadroom",
        (Some(Hold::Continue), _) => "continueAtCheckedCursor",
        (Some(Hold::Unavailable), _) => "inspectStartupAvailability",
        (Some(Hold::Source), Stage::CheckingMaterials) => "restoreRequiredCourtSources",
        (Some(Hold::Source), Stage::CheckingHistory) => "restoreAuthenticatedSelectedHistory",
        (Some(Hold::Source), _) => "restorePinnedMirrorAvailability",
        (Some(Hold::InvalidData), _) => "inspectRejectedInventoryAndPinnedSources",
        (Some(Hold::GenerationChanged), _) => "recheckGenerationOwner",
        (None, Stage::AwaitingRpc) => "checkLiveRpc",
        (None, _) => "checkProcessAndLiveRpc",
        (_, Stage::Fetching) => "checkMirrorsAndResumePinnedGeneration",
        (_, Stage::CheckingMaterials) => "restoreRequiredCourtSources",
        (_, Stage::CheckingHistory) => "restoreAuthenticatedSelectedHistory",
        (_, Stage::Retiring) => "recheckRetiredOwner",
        _ => "recheckGenerationAndStartupLog",
    };
    serde_json::json!({"kind":"gc2StartupSample","version":1,"live":false,
        "historyRead":history.map(HistoryReadV1::as_str),"historyResume":history.map(HistoryReadV1::resume_key),
        "synchronizationConfirmed":false,"resume":resume,"checkedPages":done,"sample":row})
}

#[derive(Default, Debug)]
pub(super) struct Retries {
    memory: AtomicU64,
    storage: AtomicU64,
    source: AtomicU64,
}

impl Retries {
    fn record(&self, wait: Wait) {
        let counter = match wait {
            Wait::Memory => &self.memory,
            Wait::Storage => &self.storage,
            Wait::Source => &self.source,
        };
        let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.saturating_add(1)));
    }

    pub(super) fn status(&self) -> serde_json::Value {
        serde_json::json!({
            "memory":self.memory.load(Ordering::Relaxed),
            "storage":self.storage.load(Ordering::Relaxed),
            "source":self.source.load(Ordering::Relaxed)
        })
    }
}

pub(super) fn retry<T, C>(
    context: &mut C,
    mut attempt: impl FnMut(&mut C) -> io::Result<T>,
    mut pause: impl FnMut(&mut C, Wait, Duration) -> io::Result<()>,
) -> io::Result<T> {
    let mut delay = Duration::from_millis(250);
    loop {
        match attempt(context) {
            Err(error) => {
                let Some(wait) = Wait::classify(&error) else { return Err(error) };
                pause(context, wait, delay)?;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
            Ok(value) => return Ok(value),
        }
    }
}

pub(crate) struct Recorder<'a> {
    params: &'a Params,
    root: PathBuf,
    sample: Option<Sample>,
    last: Option<Instant>,
}
impl<'a> Recorder<'a> {
    pub(crate) fn start(root: &Path, params: &'a Params) -> Self {
        let sample = params
            .isolated_gc2_profile()
            .and_then(|profile| {
                let g = configured(profile)?;
                g.check_destination(root).ok()?;
                g.check_config(params, profile).ok()?;
                Some(g)
            })
            .map(|g| Sample {
                version: 1,
                network: params.net.to_string(),
                genesis: params.genesis.hash,
                profile: g.manifest.profile,
                block: g.block(),
                manifest_sha256: g.pin.clone(),
                attempt: format!("{:032x}", rand::random::<u128>()),
                sequence: 0,
                sampled_at_ms: 0,
                stage: Stage::CheckingOwner,
                hold: None,
                inventory_pages: g.manifest.pages.len() as u64,
                inventory_bytes: g.bytes,
                resumed_pages: 0,
                local_pages: 0,
                https_pages: 0,
                attempted_reads: 0,
                staged_bytes: 0,
            });
        let mut this = Self { params, root: root.to_owned(), sample, last: None };
        this.flush();
        this
    }
    fn set_hold(&mut self, hold: Option<Hold>) {
        if let Some(row) = &mut self.sample {
            row.hold = hold;
            self.flush();
        }
    }

    pub(crate) fn note_error(&mut self, error: &io::Error) {
        if self.sample.is_none() { return; }
        let reason = Hold::from_error(error);
        let hold = if reason == Hold::Unavailable && freshness::ready(self.params, true).is_err() {
            Hold::Checkpoint
        } else {
            reason
        };
        self.set_hold(Some(hold));
    }

    // Only for restartable operations, outside management locks and before
    // publication. The original, monotonic adoption deadline bounds waiting.
    // Telemetry failure must never influence authorization or retries.
    pub(crate) fn retry<T>(&mut self, mut attempt: impl FnMut(&mut Self) -> io::Result<T>) -> io::Result<T> {
        // The recorder can also be attached to startup with no adopted
        // generation. There is no checkpoint deadline to authorize a wait.
        if self.params.isolated_gc2_profile().and_then(configured).is_none() {
            return attempt(self);
        }
        let result = retry(self, attempt, Self::pause);
        if let Err(e) = &result {
            self.note_error(e);
        }
        result
    }

    // The normal pause requires a live issuer. A stopped predecessor
    // may repeat only the read phase under the original review deadline.
    // Once the handoff callback starts, its result is final even when the
    // error itself would have qualified for a resource wait.
    pub(in crate::model::stores::gc2_bootstrap) fn retry_stopped_review(
        &mut self,
        check: impl Fn(&Params) -> io::Result<()>,
        mut review: impl FnMut() -> io::Result<io::Result<()>>,
    ) -> io::Result<()> {
        let result = if self.params.isolated_gc2_profile().and_then(configured).is_some() {
            retry(self, |_| review(), |recorder, wait, delay| recorder.pause_checked(wait, delay, &check))
        } else {
            review()
        }.and_then(|completed| completed);
        if let Err(e) = &result {
            self.set_hold(Some(Hold::from_error(e)));
        }
        result
    }

    pub(super) fn pause(&mut self, wait: Wait, delay: Duration) -> io::Result<()> {
        self.pause_checked(wait, delay, |params| freshness::ready(params, true))
    }

    fn pause_checked(&mut self, wait: Wait, delay: Duration, check: impl Fn(&Params) -> io::Result<()>) -> io::Result<()> {
        let Some(generation) = self.params.isolated_gc2_profile().and_then(configured) else {
            return Err(super::unavailable("GC2 recovery lost adopted generation"));
        };
        check(self.params)?;
        generation.retries.record(wait);
        self.set_hold(Some(match wait {
            Wait::Memory => Hold::Memory,
            Wait::Storage => Hold::Storage,
            Wait::Source => Hold::Source,
        }));
        kaspa_core::warn!("GC2 startup waiting for {:?}, retry in {:?}", wait, delay);
        std::thread::sleep(delay);
        check(self.params)?;
        if wait == Wait::Storage && let Some(budget) = kaspa_utils::storage_budget::global() {
            budget.refresh();
        }
        generation.check_destination(&self.root)?;
        check(self.params)?;
        self.set_hold(None);
        Ok(())
    }

    fn flush(&mut self) {
        let Some(row) = &mut self.sample else { return };
        row.sequence = row.sequence.saturating_add(1);
        row.sampled_at_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        if let Err(e) = row.write(&self.root) {
            kaspa_core::warn!("GC2 startup telemetry unavailable: {}", e);
            // A full volume can recover during a bounded storage wait. Keep
            // the one in-memory sample and let the next update republish it.
            if Wait::classify(&e).is_none() {
                self.sample = None;
            }
        }
        self.last = Some(Instant::now());
    }
    pub(crate) fn stage(&mut self, stage: Stage) {
        if let Some(row) = &mut self.sample {
            row.stage = stage;
            self.flush();
        }
    }
    pub(super) fn pages(&mut self, stage: Stage, t: &Transfer) {
        if let Some(row) = &mut self.sample {
            let changed = row.stage != stage;
            row.stage = stage;
            row.resumed_pages = t.resumed_pages as u64;
            row.local_pages = t.local_pages as u64;
            row.https_pages = t.https_pages as u64;
            row.attempted_reads = t.attempted_reads;
            row.staged_bytes = t.staged_bytes;
            if changed || self.last.is_none_or(|last| last.elapsed() >= Duration::from_secs(1)) {
                self.flush();
            }
        }
    }
}
impl Drop for Recorder<'_> {
    fn drop(&mut self) {
        if let Some(row) = &mut self.sample
            && row.stage != Stage::AwaitingRpc
        {
            // Preserve the actual failure. Incidental disk pressure or
            // clock expiry during teardown is never evidence of its cause.
            if row.hold.is_none() {
                row.hold = Some(if freshness::ready(self.params, true).is_err() {
                    Hold::Checkpoint
                } else if std::thread::panicking() {
                    Hold::Interrupted
                } else {
                    Hold::Unavailable
                });
            }
            self.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_holds_resume_until_deadline_without_retrying_corruption_or_owner_change() {
        let mut calls = 0;
        let mut waits = Vec::new();
        let result = retry(&mut calls, |n| {
            *n += 1;
            match *n {
                1 => Err(Wait::Source.error("missing")),
                2 => Err(Wait::Storage.error("disk")),
                3 => Err(Wait::Memory.error("lease")),
                _ => Ok(9),
            }
        }, |_, wait, delay| { waits.push((wait, delay.as_millis())); Ok(()) });
        assert_eq!(result.unwrap(), 9);
        assert_eq!(waits, [(Wait::Source, 250), (Wait::Storage, 500), (Wait::Memory, 1000)]);
        for error in [io::ErrorKind::InvalidData, io::ErrorKind::WouldBlock] {
            assert_eq!(retry(&mut (), |_| Err::<(), _>(error.into()), |_, _, _| panic!("not temporary"))
                .unwrap_err().kind(), error);
        }
        let mut n = 0;
        let expired = retry(&mut n, |n| { *n += 1; Err::<(), _>(Wait::Source.error("offline")) },
            |_, _, _| Err(super::super::unavailable("expired"))).unwrap_err();
        assert_eq!(n, 1);
        assert_eq!(Wait::classify(&expired), None);
    }

    #[test]
    fn stopped_review_waits_for_a_read_but_never_repeats_a_handoff_write() {
        let mut waits = 0;
        let mut reads = 0;
        let result: io::Result<io::Result<()>> = retry(&mut reads, |n| {
            *n += 1;
            match *n {
                1 => Err(Wait::Memory.error("read")),
                2 => Ok(Err(Wait::Storage.error("handoff"))),
                _ => panic!("a write must never be repeated"),
            }
        }, |_, reason, _| {
            assert_eq!(reason, Wait::Memory);
            waits += 1;
            Ok(())
        });
        assert_eq!(Wait::classify(&result.unwrap().unwrap_err()), Some(Wait::Storage));
        assert_eq!((reads, waits), (2, 1));
    }

    fn row() -> Sample {
        let id = Hash64::from_u64_word;
        Sample {
            version: 1,
            network: "devnet-1".into(),
            genesis: id(1),
            profile: id(2),
            block: id(3),
            manifest_sha256: "a".repeat(64),
            attempt: "b".repeat(32),
            sequence: 1,
            sampled_at_ms: 1,
            stage: Stage::Fetching,
            hold: None,
            inventory_pages: 65536,
            inventory_bytes: 65536 * 9,
            resumed_pages: 65534,
            local_pages: 1,
            https_pages: 0,
            attempted_reads: 3,
            staged_bytes: 9,
        }
    }
    #[test]
    fn startup_readout_preserves_history_reason_and_never_claims_live_sync() {
        use kaspa_consensus_core::errors::consensus::ConsensusError;
        for history in [HistoryReadV1::Memory, HistoryReadV1::Storage, HistoryReadV1::Source, HistoryReadV1::Continue,
            HistoryReadV1::GenerationChanged, HistoryReadV1::InvalidData, HistoryReadV1::Interrupted, HistoryReadV1::Unavailable] {
            let error = ConsensusError::History(history, "identical diagnostic".into()).into_history_io_v1();
            let mut r = row();
            r.hold = Some(Hold::from_error(&error));
            let restored: Sample = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
            let doc = observation(restored, r.validate().unwrap());
            assert_eq!(doc["historyRead"], history.as_str());
            assert_eq!(doc["historyResume"], history.resume_key());
            assert_eq!(doc["checkedPages"], 65535);
            assert_eq!(doc["live"], false);
            assert_eq!(doc["synchronizationConfirmed"], false);
        }
        let mut r = row();
        r.hold = Some(Hold::Checkpoint);
        let doc = observation(r, 65535);
        assert!(doc["historyRead"].is_null());
        assert!(doc["historyResume"].is_null());
        assert_eq!(doc["resume"], "independentlyAdoptFreshCheckpoint");
        let bare = io::Error::new(io::ErrorKind::WouldBlock, "invalid data");
        assert_eq!(Hold::from_error(&bare), Hold::Unavailable);
    }

    #[test]
    fn startup_counts_only_durable_pages_and_checks_the_last_page() {
        let mut r = row();
        assert_eq!(r.validate().unwrap(), 65535);
        r.https_pages = 1;
        assert!(r.validate().is_err());
        r.staged_bytes = 18;
        assert_eq!(r.validate().unwrap(), 65536);
        r.resumed_pages += 1;
        assert!(r.validate().is_err());
        r.local_pages = u64::MAX;
        assert!(r.validate().is_err());
    }
    #[test]
    fn last_startup_sample_survives_interruption_and_never_overwrites_foreign_data() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let root = tmp.path();
        let mut r = row();
        r.write(root).unwrap();
        fs::write(root.join(".gc2-startup-v1.next"), b"{").unwrap();
        let file = root.join(FILE);
        let before: Sample = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(before.validate().unwrap(), 65535);
        r.sequence = 2;
        r.hold = Some(Hold::Interrupted);
        r.write(root).unwrap();
        let after: Sample = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(after.hold, Some(Hold::Interrupted));
        assert_eq!(after.sequence, 2);
        fs::write(&file, b"unrelated").unwrap();
        assert!(r.write(root).is_err());
        assert_eq!(fs::read(file).unwrap(), b"unrelated");
    }
}
