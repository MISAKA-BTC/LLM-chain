//! One dispatch means one selected-group reconciliation and at most one
//! RPC submission per carrier. A lost process consumes its reservation.
use super::{CliError, CliResult, Hash64, Path, Review, SignedRetry, SignedStage, error, wallet, watch};
use super::super::{Submission, signing_journal::{self, digest, read}, submit_selected_claim, write_new_json};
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
    fn location(output: &Path) -> Result<PathBuf, CliError> {
        let base = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let name = output.file_name().ok_or_else(|| error("missing claim packet name"))?;
        Ok(base.join(format!(".claim-dispatch-{}", digest(&name.as_encoded_bytes())?)))
    }

    // Unlike open(), this never creates a directory, acquires a send lease,
    // installs a destination or consumes a retry. Only inspect two bounded
    // cuts, without claiming a complete history or exposing endpoint data.
    pub(in crate::paid_submission) fn observed(
        output: &Path, packet: Hash64, signed: (Hash64, Hash64), current: (Hash64, Hash64),
    ) -> Result<Option<serde_json::Value>, CliError> {
        use serde_json::json;
        let dir = Self::location(output)?;
        match dir.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if meta.is_dir() => (),
            _ => return Err(error("invalid dispatch directory")),
        }
        let Some(bound) = read::<Binding>(&dir.join("binding.json"), 4096)? else {
            for entry in std::fs::read_dir(&dir).map_err(error)? {
                if entry.map_err(error)?.file_name() != "scope.json" {
                    return Err(error("unbound dispatch history"));
                }
                signing_journal::Journal::resume(&dir, packet)?;
            }
            return Ok(None);
        };
        if bound.version != 1 || bound.packet != packet || bound.endpoint == Hash64::default()
            || bound.legacy.is_some_and(|(pin,_)| pin != signed.0)
        {
            return Err(error("dispatch binding is not for this signed Original"));
        }
        signing_journal::Journal::resume(&dir, packet)?;
        let scope = digest(&bound)?;
        let at = |(tip,parent): (Hash64,Hash64)| -> Result<_,CliError> {
            let row = read::<Sealed>(&dir.join(format!("{tip}.json")), 4096)?;
            let started = read::<Hash64>(&dir.join(format!("{tip}.started")), 4096)?;
            let Some(Sealed {value,checksum}) = row else {
                if started.is_some() { return Err(error("dispatch anchor lost its reservation")); }
                return Ok(None);
            };
            if checksum != digest(&value)? || (value.scope,value.tip,value.parent) != (scope,tip,parent)
                || !(1..=4).contains(&value.attempt) || bound.legacy.is_some_and(|(pin,adopted)| tip == pin || tip == adopted)
                || match started {
                    Some(anchor) => anchor != digest(&(scope,tip,parent))?,
                    None => value.attempt != 1 || value.outcome != Outcome::Reserved,
                }
            {
                return Err(error("dispatch reservation differs from its original scope or selected parent"));
            }
            Ok(Some(json!({"attempt":value.attempt,"outcome":value.outcome,"anchored":started.is_some()})))
        };
        let saved = at(signed)?;
        let latest = if signed == current { saved.clone() } else { at(current)? };
        Ok(Some(json!({"signedTip":signed.0,"signedParent":signed.1,"signedAttempt":saved,
            "currentTip":current.0,"currentParent":current.1,"currentAttempt":latest,
            "deadlineExclusiveDaa":bound.until.to_string(),"adopted":bound.legacy.is_some()})))
    }

    pub(in crate::paid_submission) fn open(output: &Path, until: u64) -> Result<Self, CliError> {
        let directory = Self::location(output)?;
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

    pub(in crate::paid_submission) fn load(&self, previous: Option<&SignedStage>) -> Result<Option<SignedStage>, CliError> {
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

    // A read-only recovery can publish only while both the retained
    // original and its destination/deadline binding are still intact.
    pub(super) fn recheck(&self, stage: &SignedStage) -> CliResult {
        let bound = self.binding.ok_or_else(|| error("missing claim dispatch binding"))?;
        if read::<Binding>(&self.directory.join("binding.json"), 4096)? != Some(bound) {
            return Err(error("claim dispatch binding changed during receipt recovery"));
        }
        signing_journal::Journal::resume(&self.directory, bound.packet)?;
        let _ = self.load(Some(stage))?;
        Ok(())
    }

    pub(in crate::paid_submission) fn resume(&mut self, node: &wallet::NodeView, stage: &SignedStage, tip: Hash64) -> Result<u64, CliError> {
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

    // CarrierDebit is already covered by the individual member's
    // writer. The early group reservation below needs its own lease.
    fn reserve(&self, tip: Hash64, parent: Hash64, now: u64) -> Result<Permit, CliError> {
        self.reserve_checked(tip, parent, now, || Ok(()))
    }

    fn reserve_checked<G>(&self, tip: Hash64, parent: Hash64, now: u64, check: impl FnOnce() -> Result<G, CliError>)
        -> Result<Permit, CliError> {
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
        let _guard = check()?;
        let next = Record { scope, tip, parent, attempt, outcome: Outcome::Reserved, at_ms: now };
        self.store(next)?;
        signing_journal::retain(&anchor, &original, 4096)?;
        Ok(Permit::Send(next))
    }

    fn check_reservation(&self, record: Record) -> CliResult {
        let bound = self.binding.ok_or_else(|| error("missing carrier dispatch authority"))?;
        let anchor = self.directory.join(format!("{}.started", record.tip));
        let retained: Option<Sealed> = read(&self.path(record.tip), 4096)?;
        let expected = Sealed { value: record, checksum: digest(&record)? };
        if record.outcome != Outcome::Reserved || record.scope != digest(&bound)?
            || read::<Binding>(&self.directory.join("binding.json"), 4096)? != Some(bound)
            || read::<Hash64>(&anchor, 4096)? != Some(digest(&(record.scope, record.tip, record.parent))?)
            || retained != Some(expected)
        {
            return Err(error("signed group lost its exact dispatch reservation"));
        }
        signing_journal::Journal::resume(&self.directory, bound.packet)?;
        Ok(())
    }

    fn complete<T>(&self, record: Record, result: &Result<T, CliError>, now: u64) -> CliResult {
        let outcome = match result {
            Ok(_) => Outcome::Acknowledged,
            Err(e) if e.code == crate::exit::NOT_READY => Outcome::AwaitSelection,
            Err(e) if matches!(e.code, crate::exit::CONNECTION | crate::exit::PAID_SUBMISSION_UNCONFIRMED) => Outcome::Unconfirmed,
            Err(_) => Outcome::Rejected,
        };
        self.check_reservation(record)?;
        self.store(Record { outcome, at_ms: record.at_ms.max(now), ..record })
    }

    fn bind_panel(&mut self, stage: &SignedStage, destination: Hash64, fresh: bool) -> CliResult {
        self.bind(stage, destination, (!fresh).then_some(stage.pinned_block))?;
        self.recheck(stage)
    }

    // One PANEL close is one packet at one pinned parent. Use the same
    // write-ahead debit at the RPC boundary as Original, without nesting
    // the one-shot submitter's retry loop. An old packet has unknown history.
    pub(in crate::paid_submission) async fn panel(
        &mut self, node: &wallet::NodeView, review: &Review, stage: &SignedStage, fresh: bool,
    ) -> Result<Submission, CliError> {
        if stage.pinned_block != review.tip || stage.common_panel_close.is_none() || stage.transactions.len() != 1 {
            return Err(error("provider dispatch differs from the selected PANEL packet"));
        }
        self.bind_panel(stage, endpoint(node)?, fresh)?;
        if self.binding.is_some_and(|bound| bound.legacy.is_some()) {
            return Ok(Submission::DispatchWait(None));
        }
        if !review.current(node).await? { return Ok(Submission::DispatchWait(Some(Duration::from_millis(500)))); }
        let mut attempt = CarrierAttempt::new(self, review, false);
        let result = super::super::submit_connected(node, stage.clone(), true, None, None, Some(&mut attempt)).await;
        attempt.finish(result)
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
        let record = match self.reserve_checked(tip, parent, now_ms()?, || node.writer())? {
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
            // Use this very reservation through every RPC handoff. Opening
            // another attempt here could debit one slot per group member.
            let mut attempt = CarrierAttempt { journal: self, review, debit: CarrierDebit(Some(record)), signed_winner: false };
            submit_selected_claim(node, stage, tip, parent, &mut attempt).await
        };
        self.complete(record, &result, now_ms()?)?;
        Ok(Some(result))
    }
}

// Claim followers carry their existing debit. Original and PANEL can stop
// before the first wire handoff and reserve only at that boundary.
#[derive(Default)]
struct CarrierDebit(Option<Record>);

impl CarrierDebit {
    fn begin(&mut self, journal: &Dispatch, tip: Hash64, parent: Hash64, now: u64)
        -> Result<Option<Submission>, CliError> {
        // The in-memory stage and an intact counter do not make a lost
        // signed packet recoverable. Check the sealed packet on every send.
        journal.load(None)?.ok_or_else(|| error("signed group lost its retained packet"))?;
        if let Some(record) = self.0 {
            if (record.tip, record.parent) != (tip, parent) {
                return Err(error("signed group changed its selected parent mid-dispatch"));
            }
            journal.check_reservation(record)?;
            return Ok(None);
        }
        match journal.reserve(tip, parent, now)? {
            Permit::Watch => Ok(Some(Submission::DispatchWait(None))),
            Permit::Wait(delay) => Ok(Some(Submission::DispatchWait(Some(delay)))),
            Permit::Send(record) => { self.0 = Some(record); Ok(None) }
        }
    }

    fn finish(self, journal: &Dispatch, result: Result<Submission, CliError>, now: u64) -> Result<Submission, CliError> {
        let Some(record) = self.0 else { return result };
        let partial = matches!(&result, Ok(Submission::ReviewPanelClock(_) | Submission::WaitFinalClock));
        if partial {
            // A later carrier lost its admissible candidate. Keep the
            // original clock response for the caller's contract review.
            journal.check_reservation(record)?;
            journal.store(Record { outcome: Outcome::Unconfirmed, at_ms: record.at_ms.max(now), ..record })?;
        } else {
            journal.complete(record, &result, now)?;
        }
        match result {
            Err(e) if matches!(e.code, crate::exit::CONNECTION | crate::exit::PAID_SUBMISSION_UNCONFIRMED) => {
                eprintln!("Signed carrier awaiting selected reconciliation: {}", e.msg);
                let delay = DELAYS.get(usize::from(record.attempt) - 1).map(|&s| Duration::from_secs(s));
                Ok(Submission::DispatchWait(delay))
            }
            Err(e) if e.code == crate::exit::NOT_READY => Ok(Submission::DispatchWait(None)),
            other => other,
        }
    }
}

pub(in crate::paid_submission) struct CarrierAttempt<'a> {
    journal: &'a Dispatch,
    review: &'a Review,
    debit: CarrierDebit,
    pub(in crate::paid_submission) signed_winner: bool,
}

impl<'a> CarrierAttempt<'a> {
    pub(in crate::paid_submission) fn new(journal: &'a Dispatch, review: &'a Review, signed_winner: bool) -> Self {
        Self { journal, review, debit: CarrierDebit::default(), signed_winner }
    }

    pub(in crate::paid_submission) fn started(&self) -> bool {
        self.debit.0.is_some()
    }

    pub(in crate::paid_submission) async fn current(&self, node: &wallet::NodeView) -> Result<bool, CliError> {
        self.review.current(node).await
    }

    pub(in crate::paid_submission) fn before_carrier(&mut self, node: &wallet::NodeView, tip: Hash64, parent: Hash64)
        -> Result<Option<Submission>, CliError> {
        if tip != self.review.tip || !node.client.same_read_session(&self.review.session) {
            return Err(CliError::new(crate::exit::CONNECTION, "signed group review session changed before carrier"));
        }
        let destination = endpoint(node)?;
        if !self.journal.binding.is_some_and(|bound| bound.endpoint == destination) {
            return Err(error("signed group dispatch destination changed"));
        }
        self.debit.begin(self.journal, tip, parent, now_ms()?)
    }

    pub(in crate::paid_submission) fn finish(self, result: Result<Submission, CliError>) -> Result<Submission, CliError> {
        self.debit.finish(self.journal, result, now_ms()?)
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
    fn dispatch_observation_neither_reserves_nor_relabels_a_lost_reply() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("signed.json");
        let stage = packet(&output);
        let id = digest(&stage).unwrap();
        let inspect = |id, parent| Dispatch::observed(&output, id, (h(2),h(3)), (h(5),parent));
        assert!(inspect(id,h(7)).unwrap().is_none());
        assert!(!Dispatch::location(&output).unwrap().exists());
        let mut log = Dispatch::open(&output, 80).unwrap();
        log.bind(&stage, h(4), None).unwrap();
        let saved = send(&log, h(5), 10);
        let first = inspect(id,h(7)).unwrap().unwrap();
        assert!(first["signedAttempt"].is_null());
        assert_eq!(first["currentAttempt"]["outcome"], "Reserved");
        assert_eq!(first["currentAttempt"]["attempt"], 1);
        assert_eq!(first["currentAttempt"]["anchored"], true);
        assert!(inspect(h(8),h(7)).is_err());
        assert!(inspect(id,h(9)).is_err());
        log.complete(saved, &Ok(()), 11).unwrap();
        drop(log);
        let second = inspect(id,h(7)).unwrap().unwrap();
        assert_eq!(second["currentAttempt"]["outcome"], "Acknowledged");
        let journal = Dispatch::location(&output).unwrap();
        std::fs::remove_file(journal.join(format!("{}.json",h(5)))).unwrap();
        assert!(inspect(id,h(7)).is_err());
    }

    #[test]
    fn lost_claim_acknowledgement_is_read_only_after_restart_at_watch_deadline() {
        use super::super::receipt::{mode, Mode};
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("signed.json");
        let mut log = Dispatch::open(&output, 80).unwrap();
        let stage = packet(&output);
        log.bind(&stage, h(4), None).unwrap();
        let _lost = send(&log, h(5), 10_000);
        let reserved = std::fs::read(log.path(h(5))).unwrap();
        drop(log);
        let log = Dispatch::open(&output, 100).unwrap();
        assert_eq!(mode(80, log.until, true), Mode::ReceiptOnly);
        log.recheck(&stage).unwrap();
        assert_eq!(std::fs::read(log.path(h(5))).unwrap(), reserved);
        assert!(!log.path(h(6)).exists());
        std::fs::remove_file(log.directory.join("binding.json")).unwrap();
        assert!(log.recheck(&stage).is_err());
    }

    #[test]
    fn restored_panel_packet_cannot_repeat_an_ack_or_gain_a_legacy_send() {
        for fresh in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("packet.json");
            let mut log = Dispatch::open(&path, 90).unwrap();
            let stage = packet(&path);
            let tip = stage.pinned_block;
            log.bind_panel(&stage, h(4), fresh).unwrap();
            if fresh {
                let mut debit = CarrierDebit::default();
                assert_eq!(debit.begin(&log, tip, stage.source_parent, 10).unwrap(), None);
                debit.finish(&log, Ok(Submission::Complete), 20).unwrap();
            }
            drop(log);
            let mut log = Dispatch::open(&path, 200).unwrap();
            log.bind_panel(&stage, h(4), false).unwrap();
            assert_eq!(log.until, 90);
            assert!(log.bind_panel(&stage, h(5), false).is_err());
            assert!(matches!(log.reserve(tip, stage.source_parent, 90_000).unwrap(), Permit::Watch));
        }
    }

    #[test]
    fn original_preflight_wait_keeps_all_dispatch_slots_across_turns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.json");
        let mut log = Dispatch::open(&path, 90).unwrap();
        log.bind(&packet(&path), h(8), None).unwrap();
        for wait in [Submission::WaitFinalClock, Submission::ReviewPanelClock((17, 23))] {
            let debit = CarrierDebit::default();
            assert!(debit.finish(&log, Ok(wait), 50).is_ok());
            assert!(!log.path(h(5)).exists());
        }
        drop(log);
        let log = Dispatch::open(&path, 90).unwrap();
        assert_eq!(send(&log, h(5), 500).attempt, 1);
    }

    #[test]
    fn predebited_claim_members_share_one_reservation_across_an_interrupted_publication() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("claim.json");
        let mut log = Dispatch::open(&path, 90).unwrap();
        log.bind(&packet(&path), h(8), None).unwrap();
        let first = send(&log, h(5), 50);
        let mut group = CarrierDebit(Some(first));
        for time in [51, 52] {
            assert_eq!(group.begin(&log, h(5), h(7), time).unwrap(), None);
            log.check_reservation(first).unwrap();
        }
        assert!(group.begin(&log, h(5), h(8), 53).is_err());
        let interrupted: CliResult = Err(CliError::new(crate::exit::PAID_SUBMISSION_UNCONFIRMED, "publication changed"));
        log.complete(first, &interrupted, 54).unwrap();
        assert!(group.begin(&log, h(5), h(7), 55).is_err());
        drop(log);
        let log = Dispatch::open(&path, 120).unwrap();
        assert_eq!(log.until, 90);
        assert!(matches!(log.reserve(h(5), h(7), 2053).unwrap(), Permit::Wait(_)));
        let next = send(&log, h(5), 2054);
        assert_eq!(next.attempt, 2);
        // A delayed result must not overwrite the second reservation.
        assert!(log.complete(first, &Ok(()), 2055).is_err());
        log.check_reservation(next).unwrap();
        std::fs::rename(&path, dir.path().join("detached.json")).unwrap();
        let mut retry = CarrierDebit(Some(next));
        assert!(retry.begin(&log, h(5), h(7), 2056).is_err());
        log.check_reservation(next).unwrap();
    }

    #[test]
    fn original_partial_group_keeps_one_debit_after_clock_change_and_restart() {
        for wait in [Submission::WaitFinalClock, Submission::ReviewPanelClock((17, 23))] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("original.json");
            let mut log = Dispatch::open(&path, 90).unwrap();
            log.bind(&packet(&path), h(8), None).unwrap();
            let mut debit = CarrierDebit::default();
            for now in [50, 51] {
                assert_eq!(debit.begin(&log, h(5), h(7), now).unwrap(), None);
                let saved: Sealed = read(&log.path(h(5)), 4096).unwrap().unwrap();
                assert_eq!((saved.value.attempt, saved.value.outcome), (1, Outcome::Reserved));
            }
            assert!(debit.begin(&log, h(6), h(7), 52).is_err());
            debit.finish(&log, Ok(wait), 53).unwrap();
            drop(log);
            let log = Dispatch::open(&path, 90).unwrap();
            let mut next = CarrierDebit::default();
            assert_eq!(next.begin(&log, h(5), h(7), 2052).unwrap(),
                Some(Submission::DispatchWait(Some(Duration::from_millis(1)))));
            assert_eq!(next.begin(&log, h(5), h(7), 2053).unwrap(), None);
            assert_eq!(next.0.unwrap().attempt, 2);
            next.finish(&log, Ok(Submission::Complete), 2054).unwrap();
            assert!(matches!(log.reserve(h(5), h(7), 90_000).unwrap(), Permit::Watch));
        }
    }

    #[test]
    fn original_response_loss_and_duplicate_never_authorize_a_fifth_group() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.json");
        let mut log = Dispatch::open(&path, 90).unwrap();
        log.bind(&packet(&path), h(8), None).unwrap();
        for tip in [h(5), h(6)] {
            for (i, delay) in [Some(2), Some(5), Some(15), None].into_iter().enumerate() {
                let now = i as u64 * 20_000;
                let mut debit = CarrierDebit::default();
                let gate = debit.begin(&log, tip, h(7), now).unwrap();
                if tip == h(6) && i != 0 {
                    assert_eq!(gate, Some(Submission::DispatchWait(None)));
                    continue;
                }
                assert_eq!(gate, None);
                let code = if tip == h(6) { crate::exit::NOT_READY } else { crate::exit::PAID_SUBMISSION_UNCONFIRMED };
                let result = debit.finish(&log, Err(CliError::new(code, "no selected receipt")), now).unwrap();
                let expected = if tip == h(6) { None } else { delay.map(Duration::from_secs) };
                assert_eq!(result, Submission::DispatchWait(expected));
            }
            assert!(matches!(log.reserve(tip, h(7), 99_999).unwrap(), Permit::Watch));
        }
    }

    #[test]
    fn issuer_stop_preserves_the_first_attempt_and_retry_without_blocking_observation() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("signed.json");
        let mut log = Dispatch::open(&output, 80).unwrap();
        let stage = packet(&output);
        log.bind(&stage, h(4), None).unwrap();
        let held = || Err::<(), _>(error("issuer stopped"));
        assert!(log.reserve_checked(h(5), h(7), 10_000, held).is_err());
        assert!(!log.path(h(5)).exists());
        assert_eq!(send(&log, h(5), 10_000).attempt, 1);
        drop(log);
        let log = Dispatch::open(&output, 80).unwrap();
        let reserved = std::fs::read(log.path(h(5))).unwrap();
        assert!(matches!(log.reserve_checked(h(5), h(7), 11_999, held).unwrap(), Permit::Wait(_)));
        assert!(log.reserve_checked(h(5), h(7), 12_000, held).is_err());
        assert_eq!(std::fs::read(log.path(h(5))).unwrap(), reserved);
        assert_eq!(send(&log, h(5), 12_000).attempt, 2);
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
        let lost: CliResult = Err(CliError::new(crate::exit::PAID_SUBMISSION_UNCONFIRMED, "missing response"));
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
