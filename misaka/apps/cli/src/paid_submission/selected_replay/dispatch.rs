//! One dispatch means one selected-group reconciliation and at most one
//! RPC submission per carrier. A lost process consumes its reservation.
use super::{CliError, CliResult, Hash64, Path, Review, SignedRetry, SignedStage, error, wallet, watch};
use super::super::{signing_journal::{self, digest, read}, submit_selected_claim, write_new_json};
use serde::{Deserialize, Serialize};
use std::{
    fs::File, io, os::fd::AsRawFd, path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) const DELAYS: [u64; 3] = [2, 5, 15];

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    version: u8,
    packet: Hash64,
    endpoint: Hash64,
    until: u64,
    // Before this journal existed the dispatch history at the saved pin
    // and at the first observed tip was unknown. Never infer a fresh send.
    legacy: Option<(Hash64, Hash64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Outcome {
    Reserved,
    Unconfirmed,
    Acknowledged,
    AwaitSelection,
    Rejected,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    scope: Hash64,
    tip: Hash64,
    parent: Hash64,
    attempt: u8,
    outcome: Outcome,
    at_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    value: Record,
    checksum: Hash64,
}

enum Permit {
    Wait(Duration),
    Watch,
    Send(Record),
}

fn now_ms() -> Result<u64, CliError> {
    SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_millis().try_into().map_err(error)
}

fn endpoint(node: &wallet::NodeView) -> Result<Hash64, CliError> {
    let url = node.client.url().filter(|s| !s.is_empty()).ok_or_else(|| error("absent claim destination"))?;
    digest(&("claim-dispatch-v1", url, node.params.genesis.hash, node.params.consensus_params_id().to_string(),
        node.params.consensus_schedule_id().to_string()))
}

pub(in crate::paid_submission) struct Dispatch {
    directory: PathBuf,
    lock: File,
    output: PathBuf,
    binding: Option<Binding>,
    until: u64,
}

impl Dispatch {
    pub(super) fn open(output: &Path, until: u64) -> Result<Self, CliError> {
        let base = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let name = output.file_name().ok_or_else(|| error("missing claim packet name"))?;
        let directory = base.join(format!(".claim-dispatch-{}", digest(&name.as_encoded_bytes())?));
        signing_journal::private_directory(&directory)?;
        let lock = File::open(&directory).map_err(error)?;
        // SAFETY: this worker owns the directory descriptor through every await.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(error(format!("claim packet is already leased: {}", io::Error::last_os_error())));
        }
        let binding: Option<Binding> = read(&directory.join("binding.json"), 4096)?;
        if let Some(bound) = binding {
            if bound.version != 1 {
                return Err(error("retained claim dispatch packet changed"));
            }
            signing_journal::Journal::resume(&directory, bound.packet)?;
        } else if std::fs::read_dir(&directory).map_err(error)?.next().transpose().map_err(error)?.is_some() {
            // A crash after scope creation but before binding cannot have
            // sent anything. Accept only the intact scope and original.
            let stage = watch::read(output, None)?.ok_or_else(|| error("missing claim dispatch packet"))?;
            signing_journal::Journal::resume(&directory, digest(&stage)?)?;
            for entry in std::fs::read_dir(&directory).map_err(error)? {
                if entry.map_err(error)?.file_name() != "scope.json" {
                    return Err(error("claim dispatch history has lost its binding"));
                }
            }
        }
        let log = Self { directory, lock, output: output.to_path_buf(), binding,
            until: binding.map_or(until, |bound| until.min(bound.until)) };
        if binding.is_some() { let _ = log.load(None)?; }
        Ok(log)
    }

    pub(super) fn load(&self, previous: Option<&SignedStage>) -> Result<Option<SignedStage>, CliError> {
        let stage = watch::read(&self.output, previous)?;
        if let Some(bound) = self.binding {
            let original = stage.as_ref().ok_or_else(|| error("claim dispatch journal lost its signed packet"))?;
            if digest(original)? != bound.packet {
                return Err(error("claim dispatch no longer has its signed original"));
            }
        }
        Ok(stage)
    }

    fn bind(&mut self, stage: &SignedStage, destination: Hash64, legacy_tip: Option<Hash64>) -> CliResult {
        let packet = digest(stage)?;
        let proposed = Binding { version: 1, packet, endpoint: destination, until: self.until,
            legacy: legacy_tip.map(|tip| (stage.pinned_block, tip)) };
        if let Some(bound) = self.binding {
            if bound.packet != packet || bound.endpoint != destination {
                return Err(error("claim packet or dispatch destination changed; restore the original endpoint"));
            }
            return Ok(());
        }
        signing_journal::Journal::open(&self.directory, packet)?;
        write_new_json(&self.directory.join("binding.json"), &proposed)?;
        self.binding = Some(proposed);
        Ok(())
    }

    pub(super) fn resume(&mut self, node: &wallet::NodeView, stage: &SignedStage, tip: Hash64) -> Result<u64, CliError> {
        self.bind(stage, endpoint(node)?, Some(tip))?;
        Ok(self.until)
    }

    pub(in crate::paid_submission) fn saved(&mut self, node: &wallet::NodeView) -> Result<SignedStage, CliError> {
        let stage = watch::read(&self.output, None)?.ok_or_else(|| error("signed packet disappeared after save"))?;
        self.bind(&stage, endpoint(node)?, None)?;
        Ok(stage)
    }

    fn path(&self, tip: Hash64) -> PathBuf {
        self.directory.join(format!("{tip}.json"))
    }

    fn store(&self, value: Record) -> CliResult {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.directory).map_err(error)?;
        serde_json::to_writer(tmp.as_file_mut(), &Sealed { value, checksum: digest(&value)? }).map_err(error)?;
        tmp.as_file().sync_all().map_err(error)?;
        tmp.persist(self.path(value.tip)).map_err(error)?;
        self.lock.sync_all().map_err(error)
    }

    fn reserve(&self, tip: Hash64, parent: Hash64, now: u64) -> Result<Permit, CliError> {
        let binding = self.binding.ok_or_else(|| error("claim dispatch lacks an original packet"))?;
        let scope = digest(&binding)?;
        signing_journal::Journal::resume(&self.directory, binding.packet)?;
        if read::<Binding>(&self.directory.join("binding.json"), 4096)? != Some(binding) {
            return Err(error("claim dispatch binding changed"));
        }
        if binding.legacy.is_some_and(|(pin, adopted)| tip == pin || tip == adopted) {
            return Ok(Permit::Watch);
        }
        let prior = read::<Sealed>(&self.path(tip), 4096)?;
        // The first reservation is followed by a no-clobber anchor before
        // any network call. Losing only the mutable record cannot reset it.
        let anchor = self.directory.join(format!("{tip}.started"));
        let original = digest(&(scope, tip, parent))?;
        let started = read::<Hash64>(&anchor, 4096)?;
        if started.is_some_and(|marker| marker != original || prior.is_none())
            || (started.is_none() && prior.is_some_and(|r| r.value.attempt != 1 || r.value.outcome != Outcome::Reserved)) {
            return Err(error("claim dispatch lost its original tip reservation"));
        }
        let attempt = if let Some(Sealed { value, checksum }) = prior {
            if checksum != digest(&value)? || (value.scope, value.tip, value.parent) != (scope, tip, parent)
                || !(1..=4).contains(&value.attempt) {
                return Err(error("claim dispatch record differs from its packet or selected parent"));
            }
            if !matches!(value.outcome, Outcome::Reserved | Outcome::Unconfirmed) {
                return Ok(Permit::Watch);
            }
            let Some(seconds) = DELAYS.get(usize::from(value.attempt) - 1) else { return Ok(Permit::Watch) };
            let due = value.at_ms.checked_add(seconds * 1000).ok_or_else(|| error("invalid claim retry time"))?;
            if now < due {
                // A wall-clock rollback may delay a retry, never restore a slot.
                return Ok(Permit::Wait(Duration::from_millis((due - now).min(15_000))));
            }
            value.attempt + 1
        } else { 1 };
        let next = Record { scope, tip, parent, attempt, outcome: Outcome::Reserved, at_ms: now };
        self.store(next)?;
        signing_journal::retain(&anchor, &original, 4096)?;
        Ok(Permit::Send(next))
    }

    fn complete(&self, record: Record, result: &CliResult, now: u64) -> CliResult {
        let outcome = match result {
            Ok(()) => Outcome::Acknowledged,
            Err(e) if e.code == crate::exit::NOT_READY => Outcome::AwaitSelection,
            Err(e) if matches!(e.code, crate::exit::CONNECTION | crate::exit::PAID_SUBMISSION_UNCONFIRMED) => Outcome::Unconfirmed,
            Err(_) => Outcome::Rejected,
        };
        self.store(Record { outcome, at_ms: record.at_ms.max(now), ..record })
    }

    // A missing result means watch only. Journal failures stop the worker
    // independently of whether a remote submission was acknowledged.
    pub(in crate::paid_submission) async fn submit(&self, node: &wallet::NodeView, review: &Review, parent: Hash64,
        stage: &SignedStage, retry: &mut SignedRetry) -> Result<Option<CliResult>, CliError> {
        let tip = review.tip;
        if !review.current(node).await? || !retry.begin_submission(tip) { return Ok(None); }
        let bound = self.binding.ok_or_else(|| error("missing claim dispatch authority"))?;
        let _ = watch::read(&self.output, Some(stage))?;
        if endpoint(node)? != bound.endpoint || digest(stage)? != bound.packet {
            return Err(error("claim dispatch differs from its signed original or endpoint"));
        }
        let record = match self.reserve(tip, parent, now_ms()?)? {
            Permit::Wait(delay) => {
                eprintln!("Saved claim at {tip} has an unresolved dispatch. Recheck selection in {} ms.", delay.as_millis());
                retry.tip = Some(tip);
                retry.due = Some(Instant::now() + delay);
                return Ok(None);
            }
            Permit::Watch => {
                eprintln!("No further dispatch grant at {tip}. Watching the selected receipt until DAA {}.", self.until);
                return Ok(None);
            }
            Permit::Send(record) => record,
        };
        retry.tip = Some(tip);
        retry.attempts = usize::from(record.attempt) - 1;
        let result = if !review.current(node).await? {
            Err(CliError::new(crate::exit::CONNECTION, "claim publication changed after reservation"))
        } else {
            submit_selected_claim(node, stage, tip, parent).await
        };
        self.complete(record, &result, now_ms()?)?;
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(i: u64) -> Hash64 { Hash64::from_u64_word(i) }

    // Dispatch tests use only an opaque packet identity. Group admission
    // and signature review remain in the production caller.
    fn packet(output: &Path) -> SignedStage {
        let value = serde_json::json!({
            "genesis":h(1), "pinned_block":h(2), "source_parent":h(3), "transactions":[]
        });
        write_new_json(output, &value).unwrap();
        serde_json::from_value(value).unwrap()
    }

    fn send(log: &Dispatch, tip: Hash64, now: u64) -> Record {
        let Permit::Send(record) = log.reserve(tip, h(7), now).unwrap() else { panic!("expected one dispatch") };
        record
    }

    #[test]
    fn reserved_attempt_survives_crash_and_reselection_without_resetting_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("signed.json");
        let mut log = Dispatch::open(&output, 80).unwrap();
        let stage = packet(&output);
        log.bind(&stage, h(4), None).unwrap();
        let a = h(5);
        let b = h(6);
        assert_eq!(send(&log, a, 10_000).attempt, 1);
        // Process lost after fsync, before any acknowledgement was saved.
        drop(log);
        let mut log = Dispatch::open(&output, 100).unwrap();
        log.bind(&stage, h(4), Some(a)).unwrap();
        assert_eq!(log.until, 80);
        assert!(matches!(log.reserve(a, h(7), 9_000).unwrap(), Permit::Wait(_)));
        assert!(matches!(log.reserve(a, h(7), 11_999).unwrap(), Permit::Wait(d) if d == Duration::from_millis(1)));
        assert_eq!(send(&log, b, 12_000).attempt, 1);
        let second = send(&log, a, 12_000);
        assert_eq!(second.attempt, 2);
        let lost = Err(CliError::new(crate::exit::PAID_SUBMISSION_UNCONFIRMED, "missing response"));
        log.complete(second, &lost, 15_000).unwrap();
        drop(log);
        let log = Dispatch::open(&output, 70).unwrap();
        assert_eq!(log.until, 70);
        assert!(matches!(log.reserve(a, h(7), 19_999).unwrap(), Permit::Wait(_)));
        assert_eq!(send(&log, a, 20_000).attempt, 3);
        drop(log);
        let log = Dispatch::open(&output, 80).unwrap();
        assert!(matches!(log.reserve(a, h(7), 34_999).unwrap(), Permit::Wait(_)));
        assert_eq!(send(&log, a, 35_000).attempt, 4);
        drop(log);
        let log = Dispatch::open(&output, 80).unwrap();
        assert_eq!(send(&log, b, 50_000).attempt, 2);
        assert!(matches!(log.reserve(a, h(7), u64::MAX).unwrap(), Permit::Watch));
    }

    #[test]
    fn acknowledged_duplicate_and_nontransport_failure_require_another_tip_after_restart() {
        for result in [
            Ok(()), Err(CliError::new(crate::exit::NOT_READY, "duplicate")),
            Err(CliError::new(crate::exit::PAID_WINDOW_EXPIRED, "closed")),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("signed.json");
            let mut log = Dispatch::open(&output, 80).unwrap();
            log.bind(&packet(&output), h(4), None).unwrap();
            let first = send(&log, h(5), 100);
            log.complete(first, &result, 101).unwrap();
            drop(log);
            let log = Dispatch::open(&output, 80).unwrap();
            assert!(matches!(log.reserve(h(5), h(7), 90_000).unwrap(), Permit::Watch));
            assert_eq!(send(&log, h(6), 90_000).attempt, 1);
        }
    }

    #[test]
    fn legacy_packet_never_implies_unattempted_at_original_or_adopted_tip() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("old.json");
        let old = packet(&output);
        let mut log = Dispatch::open(&output, 50).unwrap();
        log.bind(&old, h(4), Some(h(5))).unwrap();
        assert!(Dispatch::open(&output, 50).is_err());
        drop(log);
        let mut log = Dispatch::open(&output, 50).unwrap();
        assert!(log.bind(&old, h(6), Some(h(8))).is_err());
        log.bind(&old, h(4), Some(h(8))).unwrap();
        for tip in [h(2), h(5)] {
            assert!(matches!(log.reserve(tip, h(7), 500).unwrap(), Permit::Watch));
        }
        assert_eq!(send(&log, h(8), 500).attempt, 1);
    }

    #[test]
    fn missing_or_replaced_tip_record_cannot_restore_the_first_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("signed.json");
        let mut log = Dispatch::open(&output, 50).unwrap();
        log.bind(&packet(&output), h(4), None).unwrap();
        send(&log, h(5), 10);
        send(&log, h(6), 10);
        assert!(log.reserve(h(5), h(8), 20_000).is_err());
        std::fs::copy(log.path(h(6)), log.path(h(5))).unwrap();
        assert!(log.reserve(h(5), h(7), 20_000).is_err());
        std::fs::remove_file(log.path(h(5))).unwrap();
        drop(log);
        let log = Dispatch::open(&output, 50).unwrap();
        assert!(log.reserve(h(5), h(7), 20_000).is_err());
        drop(log);
        std::fs::remove_file(&output).unwrap();
        assert!(Dispatch::open(&output, 50).is_err());
    }
}
