//! Keep the first signed packet for an initial miner authorization across
//! restart. The public outbox remains in the existing SignedStage format.
use super::{PaidCheckpoint, SignedStage, check_new_miner_output, error, follow_registration_stage, selected_carriage, worker_sink, submit_saved_using};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
    tx::Transaction,
};
use misaka_cli::paid_hex64::MinerAuthorization;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    os::unix::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}},
    path::{Path, PathBuf},
};

pub(super) mod draft;

fn directory(path: &Path) -> &Path {
    path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

pub(super) fn journal_path(
    output: &Path,
    genesis: Hash64,
    assignment: Hash64,
    miner_path: &Path,
    registration: &[u8],
    miner: &[u8],
    signers: Option<&[u8]>,
    shared_exec: bool,
) -> Result<PathBuf, CliError> {
    let cwd = std::env::current_dir().map_err(error)?;
    let miner_directory = directory(miner_path).canonicalize().map_err(error)?;
    let mut digest = blake2b_simd::State::new();
    digest.update(b"MISAKA/miner/local-registration/v1");
    for field in [
        genesis.as_byte_slice(),
        assignment.as_byte_slice(),
        cwd.as_os_str().as_bytes(),
        miner_directory.as_os_str().as_bytes(),
        registration,
        miner,
        signers.unwrap_or_default(),
    ] {
        digest.update(&(field.len() as u64).to_be_bytes());
        digest.update(field);
    }
    if shared_exec { digest.update(b"shared-exec"); }
    Ok(directory(output).join(format!(".palw-registration-{}.json", digest.finalize().to_hex())))
}

pub(super) struct RegistrationRecord {
    pub(super) stage: SignedStage,
    pub(super) linked: bool,
    file: File,
    length: u64,
}

impl RegistrationRecord {
    pub(super) fn source(&self) -> &'static str {
        if self.linked { "outbox" } else { "retainedJournal" }
    }

    /// Called by the owner of the worker lease after validating the stage.
    pub(super) fn publish(&self, journal: &Path, output: &Path) -> CliResult {
        let expected = self.file.metadata().map_err(error)?;
        if expected.len() != self.length || !same_record(&expected, &journal.symlink_metadata().map_err(error)?) {
            return Err(error("registration journal changed before publication"));
        }
        match fs::hard_link(journal, output) {
            Ok(()) => (),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            Err(e) => return Err(error(e)),
        }
        if !same_record(&expected, &output.symlink_metadata().map_err(error)?) {
            return Err(error("registration output belongs to a different authorization"));
        }
        File::open(directory(output)).and_then(|dir| dir.sync_all()).map_err(error)
    }
}

fn same_record(expected: &fs::Metadata, actual: &fs::Metadata) -> bool {
    actual.is_file() && (actual.dev(), actual.ino(), actual.len()) == (expected.dev(), expected.ino(), expected.len())
}

/// A sealed registration is already a signed job even if a crash preceded
/// its public hard link. The signing worker alone may restore that link.
pub(super) fn sealed_job(
    directory: &Path, genesis: Hash64, assignment: Option<Hash64>, miner: &Path, inputs: &super::MinerInputs, shared: bool,
) -> Result<bool, CliError> {
    Ok(sealed_registration(directory, genesis, assignment, miner, inputs, shared)?.is_some())
}

pub(super) fn sealed_registration(
    directory: &Path, genesis: Hash64, assignment: Option<Hash64>, miner: &Path, inputs: &super::MinerInputs, shared: bool,
) -> Result<Option<SignedStage>, CliError> {
    let output = directory.join("registration.json");
    let Some(assignment) = assignment else {
        check_new_miner_output(&output)?;
        return Ok(None);
    };
    let journal = journal_path(&output, genesis, assignment, miner, &inputs.registration_bytes,
        &inputs.miner_bytes, inputs.signer_bytes.as_deref(), shared)?;
    let Some(record) = inspect(&journal, &output)? else { return Ok(None) };
    if record.stage.genesis != genesis { return Err(error("sealed job belongs to another network")); }
    Ok(Some(record.stage))
}

pub(super) fn restore(journal: &Path, output: &Path) -> Result<Option<SignedStage>, CliError> {
    let Some(record) = inspect(journal, output)? else { return Ok(None) };
    record.publish(journal, output)?;
    Ok(Some(record.stage))
}

/// The caller derives journal from the exact reviewed request and assignment.
/// A read-only follower never publishes, searches for, or replaces this link.
pub(super) fn inspect(journal: &Path, output: &Path) -> Result<Option<RegistrationRecord>, CliError> {
    let file = match fs::OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(journal)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            check_new_miner_output(output)?;
            return Ok(None);
        }
        Err(e) => return Err(error(e)),
    };
    let expected = file.metadata().map_err(error)?;
    const LIMIT: u64 = 64 << 20;
    if !expected.is_file() || expected.len() > LIMIT {
        return Err(error("registration journal is not a bounded regular file"));
    }
    let mut bytes = Vec::new();
    (&file).take(LIMIT + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > LIMIT { return Err(error("registration journal exceeds its bound")); }
    let stage = serde_json::from_slice(&bytes).map_err(error)?;
    if bytes.len() as u64 != expected.len() || !same_record(&expected, &journal.symlink_metadata().map_err(error)?) {
        return Err(error("registration journal changed during inspection"));
    }
    let linked = match output.symlink_metadata() {
        Ok(actual) if same_record(&expected, &actual) => true,
        Ok(_) => return Err(error("registration output belongs to a different authorization")),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(error(e)),
    };
    Ok(Some(RegistrationRecord { stage, linked, file, length: expected.len() }))
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct CertifiedAttempt {
    pub(super) genesis: Hash64,
    pub(super) registration_tx: Hash64,
    pub(super) slot: u64,
    pub(super) close: Hash64,
    pub(super) certificate: Hash64,
}

/// A funded wrapper can change when an EXEC close is assembled. Keep a
/// branch guard shared by all wrappers for the same signed registration slot.
pub(super) fn slot_attempt_id(close: &ExecCloseCarrier<'_>, slot: u64) -> Result<Hash64, CliError> {
    let (_, row) = close.proposed_registration(slot).map_err(|e| error(format!("invalid proposed miner slot: {e:?}")))?;
    let mut digest = blake2b_simd::State::new();
    digest.update(b"MISAKA/miner/certified-registration-key/v1");
    digest.update(&row.key);
    Ok(Hash64::from_bytes(*digest.finalize().as_array()))
}

fn attempt_path(registration: &Path, genesis: Hash64, signed_tx: Hash64, slot: u64) -> PathBuf {
    // Keep the name below the filesystem component limit for 64-byte hashes.
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/miner/certified-attempt/v1");
    hash.update(genesis.as_byte_slice());
    hash.update(signed_tx.as_byte_slice());
    hash.update(&slot.to_be_bytes());
    directory(registration).join(format!(".palw-attempt-{}.json", hash.finalize().to_hex()))
}

// One outcome per registration slot, independent of the outbox name or
// funded EXEC wrapper. Both variants compete for the same noclobber file.
pub(super) fn outcome_path(registration: &Path, genesis: Hash64, slot_id: Hash64, slot: u64) -> PathBuf {
    attempt_path(registration, genesis, slot_id, slot).with_extension("outcome.json")
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Outcome {
    Original(SignedStage),
    Miss(super::MinerTicketMiss),
}

pub(super) fn check_paused(expected: &CertifiedAttempt, slot_id: Hash64, local: Option<&CertifiedAttempt>,
    slot: Option<&CertifiedAttempt>) -> CliResult {
    if slot_id == expected.registration_tx || local != Some(expected)
        || slot != Some(&CertifiedAttempt { registration_tx: slot_id, ..*expected }) {
        return Err(error("paused mining attempt lost its certified binding"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn paused_model_fetch_keeps_both_guards_bound_to_the_same_certificate() {
    let h = Hash64::from_u64_word;
    let a = CertifiedAttempt { genesis:h(1), registration_tx:h(2), slot:3, close:h(4), certificate:h(5) };
    let s = CertifiedAttempt { registration_tx:h(6), ..a };
    check_paused(&a,h(6),Some(&a),Some(&s)).unwrap();
    assert!(check_paused(&a,h(6),Some(&a),None).is_err());
    assert!(check_paused(&a,h(6),None,Some(&s)).is_err());
    assert!(check_paused(&a,h(6),Some(&a),Some(&CertifiedAttempt { certificate:h(7), ..s })).is_err());
    assert!(check_paused(&a,h(6),Some(&a),Some(&CertifiedAttempt { close:h(7), ..s })).is_err());
}

impl CertifiedAttempt {
    pub(super) fn recorded(registration: &Path, genesis: Hash64, signed_tx: Hash64, slot: u64) -> Result<Option<Self>, CliError> {
        let path = attempt_path(registration, genesis, signed_tx, slot);
        let Some(saved) = super::signing_journal::read::<Self>(&path, 4096)? else { return Ok(None) };
        if (saved.genesis, saved.registration_tx, saved.slot) != (genesis, signed_tx, slot) {
            return Err(error("recorded attempt belongs to another registration"));
        }
        Ok(Some(saved))
    }

    // A selected Original must already have both guards. The general
    // check_recorded() also runs before the first reservation, so absence is
    // allowed there but is not evidence of a completed mining attempt.
    pub(super) fn require_recorded(&self, registration: &Path) -> CliResult {
        let path = attempt_path(registration, self.genesis, self.registration_tx, self.slot);
        let saved = super::signing_journal::read::<Self>(&path, 4096)?;
        if saved.as_ref() != Some(self) {
            return Err(error("missing or different certified attempt for selected Original"));
        }
        Ok(())
    }

    // A durable outcome can only follow both reservations. Missing evidence
    // must not be recreated from the branch observed after a restart.
    pub(super) fn require_pair(&self, registration: &Path, slot_id: Hash64) -> CliResult {
        if self.registration_tx == slot_id { return Err(error("attempt guard identifiers coincide")); }
        self.require_recorded(registration)?;
        Self { registration_tx: slot_id, ..*self }.require_recorded(registration)
    }

    // A crash can separate retaining the Ticket from publishing the outbox.
    // Never reconstruct either reservation from the retained result.
    pub(super) fn retained_outcome(&self, registration: &Path, slot_id: Hash64) -> Result<Option<Outcome>, CliError> {
        let path = outcome_path(registration, self.genesis, slot_id, self.slot);
        let Some(outcome) = super::signing_journal::read::<Outcome>(&path, 64 << 20)? else { return Ok(None) };
        self.require_pair(registration, slot_id)?;
        match &outcome {
            Outcome::Original(original) => {
                use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
                let group = original.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>,_>>().map_err(error)?;
                let job = Moe2AwardReference::from_transactions(&group).map_err(|why|error(why.reason()))?;
                let marker = kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG;
                if (original.genesis,job.close,job.slot) != (self.genesis,self.close,self.slot)
                    || group.iter().filter(|tx|tx.payload.starts_with(marker)).count() != 1 {
                    return Err(error("retained Original differs from its certified slot"));
                }
            }
            Outcome::Miss(record) => {
                if (record.genesis,record.registration_tx,record.close,record.certificate,record.slot)
                    != (self.genesis,self.registration_tx,self.close,self.certificate,self.slot) {
                    return Err(error("retained ticket miss differs from its certified slot"));
                }
            }
        }
        Ok(Some(outcome))
    }

    pub(super) fn restore_outcome(&self, registration: &Path, slot_id: Hash64, output: &Path) -> CliResult {
        use super::signing_journal::retain;
        let miss = miss_path(output);
        match self.retained_outcome(registration, slot_id)? {
            Some(Outcome::Original(original)) => {
                check_new_miner_output(&miss)?;
                retain(output, &original, 64 << 20)
            }
            Some(Outcome::Miss(record)) => {
                check_new_miner_output(output)?;
                retain(&miss, &record, 4096)
            }
            None => Ok(()),
        }
    }

    pub(super) fn check_recorded(&self, registration: &Path) -> CliResult {
        if Self::recorded(registration, self.genesis, self.registration_tx, self.slot)?.as_ref().is_some_and(|v| v != self) {
            return Err(error("certified EXEC changed after this registration's mining attempt began"));
        }
        Ok(())
    }

    pub(super) fn reserve(&self, registration: &Path) -> CliResult {
        let path = attempt_path(registration, self.genesis, self.registration_tx, self.slot);
        let dir = directory(&path);
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
        serde_json::to_writer(tmp.as_file_mut(), self).map_err(error)?;
        tmp.as_file().sync_all().map_err(error)?;
        if let Err(e) = tmp.persist_noclobber(&path) {
            if e.error.kind() != ErrorKind::AlreadyExists {
                return Err(error(e));
            }
            self.require_recorded(registration)?;
        }
        File::open(dir).and_then(|dir| dir.sync_all()).map_err(error)
    }
}

// Independent jobs can take turns watching already signed registrations.
// Local scheduling only. Allow a full pass through all three stages and
// three more snapshot reads on churn. Never interrupt a signing operation.
const SIGNED_SCANS_PER_POLL: u8 = 6;

// Only durable packets enter this path. Never return a withheld signature to
// the unsigned queue or infer that a lost outcome permits another attempt.
pub(super) struct SignedTurn {
    journal: PathBuf,
    packet: Hash64,
    following: bool,
    last_wait: Option<(bool, bool)>,
    scans_left: u8,
    guards: Option<(CertifiedAttempt, Hash64)>,
    original: Option<Hash64>,
    pub(super) original_tip: Option<Hash64>,
    pub(super) retry: Option<std::time::Duration>,
    pub(super) has_peer: bool,
}

impl SignedTurn {
    pub(super) fn open(journal: PathBuf, registration: &Path) -> Result<Option<Self>, CliError> {
        let Some(stage) = restore(&journal, registration)? else { return Ok(None) };
        Ok(Some(Self {
            journal, packet: super::signing_journal::digest(&stage)?, following: false, last_wait: None, scans_left: SIGNED_SCANS_PER_POLL,
            guards: None, original: None, original_tip: None, retry: None, has_peer: false,
        }))
    }

    pub(super) fn hold(&mut self, registration: &Path, binding: &CertifiedAttempt, slot_id: Hash64) -> CliResult {
        binding.require_pair(registration, slot_id)?;
        if let Some((saved, id)) = &self.guards {
            if (saved, *id) != (binding, slot_id) {
                return Err(error("independent mining turn changed its certified binding"));
            }
        } else {
            self.guards = Some((CertifiedAttempt { ..*binding }, slot_id));
        }
        Ok(())
    }

    pub(super) fn original(&mut self, stage: &SignedStage) -> CliResult {
        let digest = super::signing_journal::digest(stage)?;
        if self.original.is_some_and(|prior| prior != digest) {
            return Err(error("retained Original changed between independent mining turns"));
        }
        self.original = Some(digest);
        Ok(())
    }

    fn begin_poll(&mut self) {
        self.retry = None;
        self.scans_left = SIGNED_SCANS_PER_POLL;
    }

    // Share one allowance across registration, certificate and Original.
    // The caller requeues this same signed item, including its guards.
    pub(super) fn yield_before_scan(&mut self) -> bool {
        if !self.has_peer { return false; }
        if self.scans_left == 0 {
            self.retry = Some(std::time::Duration::from_millis(20));
            return true;
        }
        self.scans_left -= 1;
        false
    }

    pub(super) fn yield_before_original(&mut self, last_tip: Option<Hash64>) -> bool {
        // If the final permitted scan sent the Original, preserve its
        // duplicate suppression even before the next snapshot is read.
        self.original_tip = last_tip;
        self.yield_before_scan()
    }

    pub(super) async fn poll(
        &mut self, ctx: &Ctx, genesis: Hash64, assignment: Hash64, registration: &Path,
        inputs: &super::MinerInputs, output: &Path, checkpoint: Option<super::PaidCheckpointPin>,
    ) -> CliResult {
        self.begin_poll();
        let stage = restore(&self.journal, registration)?.ok_or_else(|| error("lost signed series registration"))?;
        if stage.genesis != genesis || inputs.route.shared() || super::signing_journal::digest(&stage)? != self.packet {
            return Err(error("independent mining turn lost its pinned registration"));
        }
        if let Some((binding, id)) = &self.guards { binding.require_pair(registration, *id)?; }
        if self.original.is_some() {
            let original = super::signing_journal::read(output, 64 << 20)?
                .ok_or_else(|| error("independent mining turn lost its signed Original"))?;
            self.original(&original)?;
        }
        let node = wallet::connect(ctx).await?;
        super::check_paid_profile(&node).await?;
        let checkpoint = match checkpoint { Some(pin) => Some(pin.open(&node).await?), None => None };
        let result = drive(ctx, &node, stage, super::assignment::Assignment::Exact(assignment), assignment,
            registration, inputs.miner.clone(), output, checkpoint, &inputs.route, true, Some(self)).await;
        let _ = node.client.disconnect().await;
        result
    }
}

pub(super) async fn idle(
    node: &wallet::NodeView, turn: Option<&mut SignedTurn>, delay_ms: u64,
) -> bool {
    let duration = std::time::Duration::from_millis(delay_ms);
    if let Some(turn) = turn.filter(|turn| turn.has_peer) {
        turn.retry = Some(duration);
        let _ = node.client.disconnect().await;
        return true;
    }
    tokio::time::sleep(duration).await;
    false
}

/// This observation describes a saved registration, never permission to
/// sign or resend it. The normal attempt and dispatch guards remain in drive.
pub(super) fn registration_wait(
    assignment: Hash64, signed_tx: Hash64, state_parent: Hash64, state_daa: u64,
    deadline: u64, selected: bool, prepared: Option<Hash64>,
) -> Result<Option<serde_json::Value>, CliError> {
    if selected && let Some(id) = prepared {
        if id != assignment { return Err(error("saved registration differs from the selected preparation")); }
        return Ok(None);
    }
    let reached = state_daa >= deadline;
    Ok(Some(serde_json::json!({
        "outcome":"registration_reconciliation_pending",
        "reason":if selected { "preparation-absent" } else { "assignment-detached" },
        "assignment":assignment,"registrationTx":signed_tx,"stateParent":state_parent,
        "stateDaa":state_daa.to_string(),"deadlineExclusiveDaa":deadline.to_string(),
        "deadlineReached":reached,"newSignatures":0,
        "resumeCondition":if reached { "preserve-original-and-reconcile-expiry" }
            else if selected { "reselect-original-preparation" } else { "reselect-recorded-successor" },
    })))
}

/// Follow the same authorization across submission, certificate polling and
/// re-selection. Standalone historical registration followers have no such
/// selector and retain their original PREPARED decoder.
pub(super) struct RegistrationWatch {
    selector: super::assignment::Assignment,
    assignment: Hash64,
    guarded: bool,
    last_wait: Option<(bool, bool)>,
}

impl RegistrationWatch {
    fn selected(
        &self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, genesis: Hash64, registration: &Path,
    ) -> Result<bool, CliError> {
        let (id, selected) = super::miner_series::registration_binding(
            state, genesis, self.selector, registration, self.guarded,
        )?;
        if id != self.assignment { return Err(error("saved registration differs from its retained assignment")); }
        Ok(selected)
    }

    pub(super) async fn pending(
        &mut self, node: &wallet::NodeView, tip: Hash64,
        view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
        registration: &Path, close: &ExecCloseCarrier<'_>, signed_tx: Hash64,
    ) -> Result<bool, CliError> {
        let selected = self.selected(&view.state, node.params.genesis.hash, registration)?;
        let prepared = view.state.tb1_common_prepared_epoch(close.preparation).map_err(error)?.map(|epoch| epoch.assignment);
        let deadline = close.closure.round.deadline_exclusive_daa;
        let Some(wait) = registration_wait(self.assignment, signed_tx, view.parent, view.parent_daa, deadline, selected, prepared)?
        else {
            self.last_wait = None;
            return Ok(false);
        };
        let reason = (selected, view.parent_daa >= deadline);
        if self.last_wait != Some(reason) && worker_sink(node).await? == tip {
            println!("{wait}");
            self.last_wait = Some(reason);
        }
        Ok(true)
    }
}

pub(super) async fn drive(
    ctx: &Ctx,
    node: &wallet::NodeView,
    stage: SignedStage,
    selector: super::assignment::Assignment,
    assignment: Hash64,
    registration: &Path,
    miner: MinerAuthorization,
    output: &Path,
    checkpoint: Option<PaidCheckpoint>,
    route: &super::ExecDraftRoute,
    guarded: bool,
    mut turn: Option<&mut SignedTurn>,
) -> CliResult {
    if stage.genesis != node.params.genesis.hash {
        return Err(error("saved registration belongs to another genesis"));
    }
    let transactions = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let mut closes = transactions.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = closes.next().ok_or_else(|| error("missing signed registration"))?;
    if closes.next().is_some() {
        return Err(error("ambiguous saved EXEC registration"));
    }
    let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
        .map_err(|e| error(format!("invalid saved EXEC registration: {e:?}")))?;
    let signed_tx = kaspa_consensus_core::hashing::tx::hash(tx);
    let slot_id = slot_attempt_id(&close, miner.slot())?;
    check_outcome_guards(registration, stage.genesis, signed_tx, slot_id, miner.slot())?;
    let mut last_tip = None;
    let mut watch = RegistrationWatch { selector, assignment, guarded, last_wait: turn.as_ref().and_then(|t| t.last_wait) };
    let (tip, view, header) = loop {
        if turn.as_deref_mut().is_some_and(SignedTurn::yield_before_scan) { return Ok(()); }
        let tip = worker_sink(node).await?;
        if last_tip == Some(tip) {
            if let Some(turn) = turn.as_deref_mut().filter(|turn| turn.has_peer) {
                turn.retry = Some(std::time::Duration::from_millis(500));
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            continue;
        }
        let (view, header) = selected_carriage(node, tip).await?;
        if let Some(anchor) = checkpoint {
            anchor.check(node).await?;
            if worker_sink(node).await? != tip { continue; }
        }
        let pending = watch.pending(node, tip, &view, registration, &close, signed_tx).await?;
        if let Some(turn) = turn.as_deref_mut() { turn.last_wait = watch.last_wait; }
        if !pending { break (tip, view, header); }
        if view.parent_daa >= close.closure.round.deadline_exclusive_daa {
            if worker_sink(node).await? != tip { continue; }
            ensure_unattempted(registration, stage.genesis, signed_tx, miner.slot(), output)?;
            if CertifiedAttempt::recorded(registration, stage.genesis, slot_id, miner.slot())?.is_some() {
                return Err(error("saved mining attempt lost its PREPARED assignment"));
            }
            return Err(super::expired_mining_window("preparation_absent", serde_json::json!({"registrationTx":signed_tx,
                "slot":miner.slot(),"stateDaa":view.parent_daa}), &header, view.parent, None, Some(close.closure.round.deadline_exclusive_daa)));
        }
        last_tip = Some(tip);
    };
    let eligible = tip == stage.pinned_block && !turn.as_ref().is_some_and(|t| t.following)
        && CertifiedAttempt::recorded(registration, stage.genesis, signed_tx, miner.slot())?.is_none()
        && CertifiedAttempt::recorded(registration, stage.genesis, slot_id, miner.slot())?.is_none();
    let dispatch = if eligible && route.shared() {
        draft::pending(registration, assignment, miner.slot(), &stage, view.committed_root, node, route)?
    } else { None };
    if eligible && (!route.shared() || dispatch.is_some()) {
        if let Some(anchor) = checkpoint { anchor.check(node).await?; }
        // A reorg back to the signing parent cannot authorize sending a
        // registration again when an outcome survived but its guards did not.
        check_empty_outcome(output)?;
        miner.check_proposed_slot(&node.params, &view.state, &close).map_err(error)?;
        miner.check_registration_funding(&view.state, transactions.iter().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)))
            .map_err(error)?;
        let result = match (route, dispatch) {
            (super::ExecDraftRoute::Individual, None) => submit_saved_using(ctx, &stage, Some(node)).await,
            (super::ExecDraftRoute::ConnectedNode, Some(grant)) =>
                send_exec_draft(node, node, &stage, &transactions, tx, &header, &view.state, &close, miner.slot(), grant).await,
            (super::ExecDraftRoute::Producer(endpoint), Some(grant)) => {
                let producer_ctx = Ctx { rpc: Some(endpoint.clone()), ..ctx.clone() };
                let producer = wallet::connect(&producer_ctx).await?;
                super::check_paid_profile(&producer).await?;
                if let Some(anchor) = checkpoint { anchor.check(&producer).await?; }
                if producer.client.url().as_deref() != Some(misaka_endpoints::wrpc_url(endpoint).as_str()) {
                    return Err(error("shared EXEC producer endpoint differs from its authorization"));
                }
                send_exec_draft(node, &producer, &stage, &transactions, tx, &header, &view.state, &close, miner.slot(), grant).await
            }
            _ => return Err(error("missing shared EXEC dispatch permission")),
        };
        if let Err(e) = result {
            if worker_sink(node).await? == tip {
                return Err(e);
            }
        }
    }
    if let Some(turn) = turn.as_deref_mut() { turn.following = true; }
    let result = follow_registration_stage(ctx, stage, registration, miner, output, checkpoint, route.shared(),
        Some(&mut watch), turn.as_deref_mut()).await;
    if let Some(turn) = turn { turn.last_wait = watch.last_wait; }
    result
}

async fn send_exec_draft(
    node: &wallet::NodeView,
    producer: &wallet::NodeView,
    stage: &SignedStage,
    transactions: &[Transaction],
    carrier: &Transaction,
    header: &kaspa_rpc_core::RpcHeader,
    selected: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    close: &ExecCloseCarrier<'_>,
    slot: u64,
    grant: draft::Dispatch,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::moe2_exec_close::BALLOT_PROGRAM_TAG;
    use kaspa_rpc_core::{RpcTransaction, SubmitPaidExecDraftRequest, api::rpc::RpcApi};
    let programs: Vec<_> = transactions.iter().filter(|tx| tx.payload.starts_with(BALLOT_PROGRAM_TAG)).collect();
    let [program] = programs.as_slice() else { return Err(error("shared EXEC draft requires one signed program")); };
    if stage.pinned_block != header.hash || selected.last_point().map(|point| point.block) != Some(stage.source_parent)
        || stage.genesis != producer.params.genesis.hash
    {
        return Err(error("saved EXEC draft differs from its pinned state parent or genesis"));
    }
    let observer = super::first_exec::Publication::begin(node, stage.pinned_block).await?;
    let remote = if std::ptr::eq(node, producer) { None } else {
        Some(super::first_exec::Publication::begin(producer, stage.pinned_block).await?)
    };
    super::check_saved_producer(producer, stage.expected_producer_peer.as_deref(), stage.pinned_block).await?;
    if remote.is_some() {
        super::selected_carriage_header(producer, stage.pinned_block, stage.source_parent, header.palw_state_root).await?;
    }
    let (blue, daa) = super::lifecycle_inclusion_clock(node, header, carrier).await?;
    super::first_exec::review_saved(node, selected, header, close, blue, daa).await?;
    if super::lifecycle_inclusion_clock(node, header, carrier).await? != (blue, daa)
        || worker_sink(node).await? != stage.pinned_block
    {
        return Err(error("shared EXEC draft candidate changed during budget review"));
    }
    if let Some(window) = &remote {
        if worker_sink(producer).await? != stage.pinned_block {
            return Err(error("shared EXEC producer moved off the reviewed parent"));
        }
        window.check(producer, header).await?;
    }
    observer.check(node, header).await?;
    let row = close.proposed_registration(slot).map_err(|e| error(format!("invalid shared EXEC draft slot: {e:?}")))?.1;
    let request = SubmitPaidExecDraftRequest {
        genesis: stage.genesis, pinned_block: stage.pinned_block, source_parent: stage.source_parent, candidate_daa: daa,
        close: RpcTransaction::from(carrier), program: RpcTransaction::from(*program),
    };
    let connected = || observer.connected(node) && remote.as_ref().is_none_or(|window| window.connected(producer));
    if !connected() {
        return Err(error("shared EXEC connection changed before dispatch"));
    }
    grant.begin()?;
    if !connected() {
        eprintln!("shared EXEC connection changed while recording slot {slot}; following the original registration");
        return Ok(());
    }
    let accepted = match producer.client.submit_paid_exec_draft(request).await {
        Ok(reply) if connected() => reply,
        Err(reason) if connected() && !kaspa_wrpc_client::error::rpc_error_is_transient_transport(&reason) => {
            return Err(error(reason));
        }
        Ok(_) | Err(_) => {
            // The producer may already have received this exact draft. Continue
            // to selected-chain reconciliation without claiming an acceptance.
            eprintln!("shared EXEC dispatch unconfirmed for slot {slot}; following the original registration");
            return Ok(());
        }
    };
    if (accepted.slot, accepted.registration_key) != (slot, Hash64::from_bytes(row.key)) {
        return Err(error("producer acknowledgement differs from the signed EXEC registration"));
    }
    grant.acknowledge()
}

pub(super) fn check_outcome_guards(
    registration: &Path, genesis: Hash64, signed_tx: Hash64, slot_id: Hash64, slot: u64,
) -> CliResult {
    match outcome_path(registration, genesis, slot_id, slot).symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(error(e)),
        Ok(metadata) if !metadata.is_file() => return Err(error("invalid certified slot outcome")),
        Ok(_) => (),
    }
    CertifiedAttempt::recorded(registration, genesis, signed_tx, slot)?
        .ok_or_else(||error("certified slot outcome lost its original attempt"))?
        .require_pair(registration,slot_id)
}

pub(super) fn miss_path(output: &Path) -> PathBuf {
    let mut miss = output.as_os_str().to_owned();
    miss.push(".miss.json");
    PathBuf::from(miss)
}

pub(super) fn check_empty_outcome(output: &Path) -> CliResult {
    check_new_miner_output(output)?;
    check_new_miner_output(&miss_path(output))
}

/// Losing the PREPARED row on a replacement branch cannot authorize another draw.
pub(super) fn ensure_unattempted(registration: &Path, genesis: Hash64, signed_tx: Hash64, slot: u64, output: &Path) -> CliResult {
    let attempt = attempt_path(registration, genesis, signed_tx, slot);
    let miss = miss_path(output);
    for path in [attempt.as_path(), output, miss.as_path()] {
        match fs::symlink_metadata(path) {
            Ok(_) => return Err(error("saved mining attempt lost its PREPARED assignment")),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(error(e)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_inspection_never_publishes_or_accepts_an_unrelated_copy() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("authorized.json");
        let output = root.path().join("registration.json");
        let h = Hash64::from_u64_word;
        let bytes = serde_json::json!({"genesis":h(1),"pinned_block":h(2),"source_parent":h(3),"transactions":[]}).to_string();
        std::fs::write(root.path().join("another.json"), &bytes).unwrap();
        assert!(inspect(&journal, &output).unwrap().is_none());
        std::fs::write(&journal, b"partial").unwrap();
        assert!(inspect(&journal, &output).is_err());
        std::fs::write(&journal, &bytes).unwrap();
        let retained = inspect(&journal, &output).unwrap().unwrap();
        assert_eq!(retained.source(), "retainedJournal");
        assert_eq!(retained.stage.pinned_block, h(2));
        assert!(!output.exists());
        let moved = root.path().join("renamed.json");
        std::fs::rename(&journal, &moved).unwrap();
        std::fs::copy(&moved, &journal).unwrap();
        assert!(retained.publish(&journal, &output).is_err());
        assert!(!output.exists());
        symlink(&journal, &output).unwrap();
        assert!(inspect(&journal, &output).is_err());
        std::fs::remove_file(&output).unwrap();
        std::fs::copy(&journal, &output).unwrap();
        assert!(inspect(&journal, &output).is_err());
        assert!(restore(&journal, &output).is_err());
        std::fs::remove_file(&output).unwrap();
        restore(&journal, &output).unwrap().unwrap();
        assert_eq!(inspect(&journal, &output).unwrap().unwrap().source(), "outbox");
        std::fs::remove_file(&journal).unwrap();
        assert!(inspect(&journal, &output).is_err());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), bytes);
    }

    #[test]
    fn signed_registration_watch_is_read_only_across_submission_and_reselection() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("registration.json");
        let state = kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis();
        let h = Hash64::from_u64_word;
        let mut watch = RegistrationWatch {
            selector: super::super::assignment::Assignment::Successor { successor_of:h(2) },
            assignment:h(3), guarded:true, last_wait:None,
        };
        assert!(watch.selected(&state, h(1), &output).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let name = blake2b_simd::blake2b(b"registration.json").to_hex();
        let path = dir.path().join(format!(".palw-successor-{name}.json"));
        let bytes = serde_json::json!({"genesis":h(1),"predecessor":h(2),"assignment":h(3),"authority":h(4)}).to_string();
        std::fs::write(&path, &bytes).unwrap();
        assert!(!watch.selected(&state, h(1), &output).unwrap());
        watch.assignment = h(5);
        assert!(watch.selected(&state, h(1), &output).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        watch.selector = super::super::assignment::Assignment::Exact(h(5));
        assert!(watch.selected(&state, h(1), &output).unwrap());
        let pin = serde_json::json!({"genesis":h(1),"assignment":h(5),"authority":h(9)});
        std::fs::write(dir.path().join(".follow-on-assignment.json"), pin.to_string()).unwrap();
        assert!(!watch.selected(&state, h(1), &output).unwrap());
        watch.guarded = false;
        assert!(watch.selected(&state, h(1), &output).unwrap());
    }

    #[test]
    fn registration_wait_keeps_the_original_deadline_and_never_authorizes_a_signature() {
        let h = Hash64::from_u64_word;
        let deadline = 9_007_199_254_740_993_u64;
        let observe = |daa, selected, prepared| registration_wait(h(1), h(2), h(3), daa, deadline, selected, prepared);
        let detached = observe(deadline - 1, false, Some(h(4))).unwrap().unwrap();
        assert_eq!(detached["reason"], "assignment-detached");
        assert_eq!(detached["resumeCondition"], "reselect-recorded-successor");
        assert_eq!(detached["registrationTx"], serde_json::json!(h(2)));
        assert_eq!(detached["stateParent"], serde_json::json!(h(3)));
        assert_eq!(detached["stateDaa"], "9007199254740992");
        assert_eq!(detached["deadlineExclusiveDaa"], "9007199254740993");
        assert_eq!(detached["deadlineReached"], false);
        let unprepared = observe(deadline - 1, true, None).unwrap().unwrap();
        assert_eq!(unprepared["reason"], "preparation-absent");
        assert_eq!(unprepared["resumeCondition"], "reselect-original-preparation");
        for selected in [false, true] {
            let expired = observe(deadline, selected, None).unwrap().unwrap();
            assert_eq!(expired["deadlineReached"], true);
            assert_eq!(expired["resumeCondition"], "preserve-original-and-reconcile-expiry");
            assert_eq!(expired["newSignatures"], 0);
        }
        assert!(observe(deadline, true, Some(h(4))).is_err());
        assert!(observe(deadline, true, Some(h(1))).unwrap().is_none());
    }

    fn signed_peer() -> SignedTurn {
        let id = Hash64::from_u64_word;
        SignedTurn {
            journal: PathBuf::from("registration.json"),
            packet: id(1),
            following: true,
            last_wait: None,
            scans_left: SIGNED_SCANS_PER_POLL,
            guards: None,
            original: Some(id(2)),
            original_tip: None,
            retry: None,
            has_peer: true,
        }
    }

    #[test]
    fn selection_churn_shares_one_allowance_across_signed_stages() {
        let mut turn = signed_peer();
        assert!(!turn.yield_before_scan()); // registration
        assert!(!turn.yield_before_scan()); // certificate
        for _ in 2..SIGNED_SCANS_PER_POLL {
            assert!(!turn.yield_before_original(None));
        }
        assert_eq!(turn.retry, None);
        assert!(turn.yield_before_original(None));
        assert_eq!(turn.retry, Some(std::time::Duration::from_millis(20)));
        turn.begin_poll();
        assert_eq!(turn.retry, None);
        for _ in 0..SIGNED_SCANS_PER_POLL {
            assert!(!turn.yield_before_scan());
        }
        assert!(turn.yield_before_scan());
    }

    #[test]
    fn last_scan_keeps_original_tip_and_attempt_guards_across_rotation() {
        let id = Hash64::from_u64_word;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let binding = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        let slot = CertifiedAttempt { registration_tx: id(6), ..binding };
        binding.reserve(&path).unwrap();
        slot.reserve(&path).unwrap();
        let mut turn = signed_peer();
        turn.hold(&path, &binding, id(6)).unwrap();
        turn.scans_left = 0;
        assert!(turn.yield_before_original(Some(id(7))));
        turn.begin_poll();
        assert_eq!(turn.original_tip, Some(id(7)));
        assert_eq!(turn.original, Some(id(2)));
        assert!(turn.following);
        let (held, key) = turn.guards.as_ref().unwrap();
        assert!(held == &binding);
        assert_eq!(*key, id(6));
        std::fs::remove_file(attempt_path(&path, id(1), id(6), 3)).unwrap();
        assert!(held.require_pair(&path, *key).is_err());
    }

    #[test]
    fn last_signed_item_does_not_rotate_into_unsigned_intake() {
        let mut turn = signed_peer();
        turn.has_peer = false;
        for _ in 0..=SIGNED_SCANS_PER_POLL {
            assert!(!turn.yield_before_scan());
            assert!(!turn.yield_before_original(None));
        }
        assert_eq!(turn.retry, None);
    }

    #[test]
    fn selected_attempt_requires_its_own_bounded_regular_record() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let mut attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        assert!(attempt.require_recorded(&path).is_err());
        attempt.reserve(&path).unwrap();
        assert!(attempt.require_recorded(&path).is_ok());
        attempt.certificate = id(6);
        assert!(attempt.require_recorded(&path).is_err());
        let file = attempt_path(&path, id(1), id(2), 3);
        std::fs::rename(&file, tmp.path().join("other")).unwrap();
        std::os::unix::fs::symlink("other", file).unwrap();
        attempt.certificate = id(5);
        assert!(attempt.require_recorded(&path).is_err());
    }

    #[test]
    fn saved_outcome_requires_both_guards_without_repair() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        let slot = CertifiedAttempt { registration_tx: id(6), ..attempt };
        let check = || attempt.require_pair(&path, id(6));
        assert!(check().is_err());
        attempt.reserve(&path).unwrap();
        assert!(check().is_err());
        assert!(!attempt_path(&path, id(1), id(6), 3).exists());
        assert!(attempt.require_pair(&path, id(2)).is_err());
        slot.reserve(&path).unwrap();
        check().unwrap();
        fs::remove_file(attempt_path(&path, id(1), id(2), 3)).unwrap();
        assert!(check().is_err());
        attempt.reserve(&path).unwrap();
        let stale = CertifiedAttempt { certificate: id(7), ..slot };
        fs::write(attempt_path(&path, id(1), id(6), 3), serde_json::to_vec(&stale).unwrap()).unwrap();
        assert!(check().is_err());
    }

    #[test]
    fn restart_recovers_one_ticket_miss_across_outbox_names_only_with_both_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let registration = tmp.path().join("registration.json");
        let h = Hash64::from_u64_word;
        let binding = CertifiedAttempt { genesis:h(1),registration_tx:h(2),slot:3,close:h(4),certificate:h(5) };
        let slot = CertifiedAttempt { registration_tx:h(6),..binding };
        let result = outcome_path(&registration,h(1),h(6),3);
        let miss = super::super::MinerTicketMiss {genesis:h(1), registration_tx:h(2), close:h(4), certificate:h(5),slot:3,ticket:[7;32]};
        super::super::write_new_json(&result,&miss).unwrap();
        let guards = ||check_outcome_guards(&registration,h(1),h(2),h(6),3);
        assert!(guards().is_err());
        binding.reserve(&registration).unwrap();
        assert!(guards().is_err());
        slot.reserve(&registration).unwrap();
        guards().unwrap();
        for name in ["a","b","a"] {
            let out = tmp.path().join(name);
            binding.restore_outcome(&registration,h(6),&out).unwrap();
            assert!(!out.exists());
            assert_eq!(fs::read(miss_path(&out)).unwrap(),fs::read(&result).unwrap());
        }
        let changed = CertifiedAttempt {certificate:h(99), ..binding};
        assert!(changed.restore_outcome(&registration,h(6),&tmp.path().join("c")).is_err());
        assert!(check_outcome_guards(&registration,h(1),h(77),h(6),3).is_err());
        let out = tmp.path().join("conflict");
        fs::write(&out,b"original").unwrap();
        assert!(binding.restore_outcome(&registration,h(6),&out).is_err());
        assert!(!miss_path(&out).exists());
        assert!(super::super::write_new_json(&result,&serde_json::json!({"transactions":[]})).is_err());
    }

    #[test]
    fn original_restart_restores_exact_stage_and_never_overwrites_other_ticket() {
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::qf1_original_carrier::TAG};
        let tmp = tempfile::tempdir().unwrap();
        let registration = tmp.path().join("registration.json");
        let h = Hash64::from_u64_word;
        let binding = CertifiedAttempt { genesis:h(1),registration_tx:h(2),slot:3,close:h(4),certificate:h(5) };
        let slot = CertifiedAttempt { registration_tx:h(6),..binding };
        binding.reserve(&registration).unwrap();
        slot.reserve(&registration).unwrap();
        let result = outcome_path(&registration,h(1),h(6),3);
        let job = Moe2AwardReference {claim:h(7),attempt:[8;32],close:h(4),slot:3,reservation:h(9)};
        let tx = |bytes| kaspa_rpc_core::RpcTransaction::from(&super::super::unsigned_committee_carrier(bytes,None));
        let stage: SignedStage = serde_json::from_value(serde_json::json!({
            "genesis":h(1),"pinned_block":h(11),"source_parent":h(12),"transactions":[tx(TAG.to_vec()),tx(job.encode().to_vec())]
        })).unwrap();
        super::super::write_new_json(&result,&stage).unwrap();
        let out = tmp.path().join("a");
        let Some(Outcome::Original(saved)) = binding.retained_outcome(&registration,h(6)).unwrap() else { panic!() };
        assert_eq!(serde_json::to_vec(&saved).unwrap(), fs::read(&result).unwrap());
        assert!(!out.exists());
        binding.restore_outcome(&registration,h(6),&out).unwrap();
        assert_eq!(fs::read(&out).unwrap(),fs::read(&result).unwrap());
        let other = tmp.path().join("b");
        fs::write(miss_path(&other),b"miss").unwrap();
        assert!(binding.restore_outcome(&registration,h(6),&other).is_err());
        assert!(!other.exists());
        fs::write(&out,b"changed").unwrap();
        assert!(binding.restore_outcome(&registration,h(6),&out).is_err());
        assert_eq!(fs::read(out).unwrap(), b"changed");
    }

    #[test]
    fn stale_miss_and_dangling_original_block_fresh_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let original = tmp.path().join("out.1.json");
        check_empty_outcome(&original).unwrap();
        let miss = tmp.path().join("out.1.json.miss.json");
        fs::write(&miss, []).unwrap();
        assert!(check_empty_outcome(&original).is_err());
        fs::remove_file(miss).unwrap();
        std::os::unix::fs::symlink("missing", &original).unwrap();
        assert!(check_empty_outcome(&original).is_err());
    }

    #[test]
    fn recovery_rejects_indirect_or_oversize_attempts_and_registrations() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        let guard = attempt_path(&path, id(1), id(2), 3);
        let other = tmp.path().join("other");
        fs::write(&other, serde_json::to_vec(&attempt).unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, &guard).unwrap();
        assert!(attempt.check_recorded(&path).is_err());
        assert!(attempt.reserve(&path).is_err());
        fs::remove_file(&guard).unwrap();
        let mut oversized = serde_json::to_vec(&attempt).unwrap();
        oversized.resize(4097, b' ');
        fs::write(&guard, oversized).unwrap();
        assert!(attempt.check_recorded(&path).is_err());
        let journal = tmp.path().join("journal");
        let stage = serde_json::json!({"genesis":id(1),"pinned_block":id(2),"source_parent":id(3),"transactions":[]});
        fs::write(&other, serde_json::to_vec(&stage).unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, &journal).unwrap();
        assert!(restore(&journal, &path).is_err());
        assert!(path.symlink_metadata().is_err());
    }

    #[test]
    fn reorg_cannot_start_a_second_draw_for_the_same_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registered.json");
        let id = Hash64::from_u64_word;
        let mut attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        attempt.reserve(&path).unwrap();
        attempt.reserve(&path).unwrap();
        let saved = CertifiedAttempt::recorded(&path, id(1), id(2), 3).unwrap().unwrap();
        assert_eq!(saved.close, id(4));
        assert_eq!(saved.certificate, id(5));
        let stable_slot = CertifiedAttempt { registration_tx: id(10), ..attempt };
        stable_slot.reserve(&path).unwrap();
        let repackaged = tmp.path().join("repackaged.json");
        assert!(CertifiedAttempt::recorded(&repackaged, id(1), id(11), 3).unwrap().is_none());
        assert!(CertifiedAttempt::recorded(&repackaged, id(1), id(10), 3).unwrap().is_some());
        let replacement_branch = CertifiedAttempt { close: id(12), ..stable_slot };
        assert!(replacement_branch.reserve(&repackaged).is_err());
        assert!(CertifiedAttempt::recorded(&path, id(1), id(2), 4).unwrap().is_none());
        attempt.certificate = id(6);
        assert!(attempt.reserve(&path).is_err());
        attempt.close = id(7);
        assert!(attempt.reserve(&path).is_err());
        attempt.registration_tx = id(8);
        attempt.reserve(&path).unwrap();
    }

    #[test]
    fn missing_preparation_cannot_retire_a_saved_attempt_original_or_miss() {
        let directory = tempfile::tempdir().unwrap();
        let registration = directory.path().join("registration.json");
        let original = directory.path().join("original.json");
        let id = Hash64::from_u64_word;
        let check = || ensure_unattempted(&registration, id(1), id(2), 0, &original);
        check().unwrap();
        for path in [attempt_path(&registration, id(1), id(2), 0), original.clone(), original.with_extension("json.miss.json")] {
            fs::write(&path, []).unwrap();
            assert!(check().is_err());
            fs::remove_file(path).unwrap();
        }
        check().unwrap();
    }

    #[test]
    fn recovery_links_only_the_original_signed_stage() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registered.json");
        let id = Hash64::default();
        let key = |reg: &[u8], miner: &[u8]| journal_path(&path, id, id, &path, reg, miner, None, false).unwrap();
        let journal = key(b"a", b"bc");
        let other = key(b"ab", b"c");
        assert_ne!(journal, other);
        assert!(restore(&journal, &path).unwrap().is_none());
        let stage = serde_json::json!({"genesis":id,"pinned_block":id,"source_parent":id,"transactions":[]});
        fs::write(&journal, serde_json::to_vec(&stage).unwrap()).unwrap();
        assert!(restore(&journal, &path).unwrap().is_some());
        assert!(restore(&journal, &path).unwrap().is_some());
        assert!(restore(&other, &path).is_err());
        fs::write(&other, serde_json::to_vec(&stage).unwrap()).unwrap();
        assert!(restore(&other, &path).is_err());
        fs::remove_file(&path).unwrap();
        assert!(restore(&journal, &path).unwrap().is_some());
        assert_eq!(fs::metadata(path).unwrap().ino(), fs::metadata(journal).unwrap().ino());
    }
}
