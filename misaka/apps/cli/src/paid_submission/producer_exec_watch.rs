//! A finite set of operator-authorized shared EXEC closes, driven by selected state.
//! The usual assembler, funded submission and receipts remain the only work path.
use super::{assemble_stages, DraftInbox, ExecCloseCarrier};
use super::super::{
    assignment::Assignment, check_paid_profile, contains_signed_group, error, panel_directions,
    qf1_source_body, selected_carriage, signing_journal, submit_saved_stage, worker_sink, write_new_json,
    PaidCheckpoint, PaidCheckpointPin, SignedStage,
};
use crate::{CliError, CliResult, exit, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_tb1::{exec_close_carrier::carrier_transaction, panel_policy::MAX_ORIGINALS, rebootstrap::RecoveryPurpose},
    tx::{Transaction, TransactionOutpoint},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_cli::paid_hex64::{Funding, read, exec_payment::{self, Payment}};
use misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_GRANTS: usize = 64; // Local operator input budget, not a consensus limit.
const MAX_CLOSE_CHILDREN: usize = 64; // A missing index never permits an unbounded DAG walk.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    genesis: Hash64,
    entries: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    assignment: Assignment,
    expected_drafts: usize,
    funding: PathBuf,
    panel_signers: PathBuf,
    /// A local stop condition; it cannot extend an on-chain close or release deadline.
    watch_until_daa: u64,
}

impl Manifest {
    fn validate(&self) -> CliResult {
        if !(1..=MAX_GRANTS).contains(&self.entries.len()) {
            return Err(error("EXEC manifest requires one to 64 finite grants"));
        }
        let mut assignments = HashSet::new();
        for grant in &self.entries {
            if !assignments.insert(grant.assignment) {
                return Err(error("EXEC manifest repeats an assignment"));
            }
            if !(2..=MAX_ORIGINALS).contains(&grant.expected_drafts) || grant.watch_until_daa == 0 {
                return Err(error("EXEC grant has an invalid draft count or local watch limit"));
            }
        }
        Ok(())
    }
}

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}

fn optional_json<T: DeserializeOwned>(path: &Path, cap: usize) -> Result<Option<T>, CliError> {
    let mut file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(e)),
    };
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.len() > cap as u64 {
        return Err(error("EXEC outbox entry is not a bounded regular file"));
    }
    let mut bytes = Vec::new();
    file.by_ref().take(cap as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > cap { return Err(error("EXEC outbox entry exceeds its byte budget")); }
    serde_json::from_slice(&bytes).map(Some).map_err(error)
}

/// Existing journals are compared, never overwritten or treated as a fresh grant.
fn pin_json(path: &Path, expected: &impl Serialize) -> CliResult {
    let expected = serde_json::to_value(expected).map_err(error)?;
    if optional_json::<serde_json::Value>(path, 1 << 20)?.is_none() {
        if let Err(e) = write_new_json(path, &expected) {
            if !path.try_exists().map_err(error)? { return Err(e); }
        }
    }
    if optional_json::<serde_json::Value>(path, 1 << 20)?.as_ref() != Some(&expected) {
        return Err(error(format!("EXEC outbox authorization or selected binding changed: {}", path.display())));
    }
    Ok(())
}

struct Inputs {
    funding: PathBuf,
    signers: PathBuf,
    fee: TransactionOutpoint,
    panel_fees: HashSet<TransactionOutpoint>,
    signer_digest: Hash64,
    digest: Hash64,
}

pub(super) fn direct_inputs(
    funding: &Path, signers: &Path,
) -> Result<(Hash64, Funding, Vec<panel_directions::Signer>), CliError> {
    let (inputs, fee, group) = Inputs::snapshot(
        funding.canonicalize().map_err(error)?, signers.canonicalize().map_err(error)?, None,
    )?;
    Ok((inputs.digest, fee, group))
}

impl Inputs {
    fn load(grant: &Grant, base: &Path, spent: &mut HashSet<TransactionOutpoint>) -> Result<Self, CliError> {
        let funding = base.join(&grant.funding).canonicalize().map_err(error)?;
        let signers = base.join(&grant.panel_signers).canonicalize().map_err(error)?;
        let (inputs, fee, group) = Self::snapshot(funding, signers, None)?;
        fee.inspect_payer(spent).map_err(error)?;
        for signer in group {
            signer.inspect_funding(spent)?;
        }
        Ok(inputs)
    }

    // Keep the v1 digest of canonical paths and raw bytes. Derive the payer
    // pins from those very same bytes, before inspecting any signing key.
    fn snapshot(
        funding: PathBuf, signers: PathBuf, expected_signers: Option<Hash64>,
    ) -> Result<(Self, Funding, Vec<panel_directions::Signer>), CliError> {
        let fee_bytes = read(&funding, 64 << 10).map_err(error)?;
        let fee: Funding = serde_json::from_slice(&fee_bytes).map_err(error)?;
        let signer_bytes = read(&signers, 64 << 10).map_err(error)?;
        let signer_digest = digest(&signer_bytes);
        if expected_signers.is_some_and(|expected| expected != signer_digest) {
            return Err(error("EXEC signer authorization changed after reservation"));
        }
        // Validate the bounded signer list before following any grant paths.
        panel_directions::from_bytes(&signer_bytes)?;
        // Signer funding paths retain the existing CLI's working-directory semantics.
        #[derive(Deserialize)]
        struct FeePath { funding: PathBuf }
        let paths: Vec<FeePath> = serde_json::from_slice(&signer_bytes).map_err(error)?;
        let mut files = vec![(funding.clone(), digest(&fee_bytes)), (signers.clone(), signer_digest)];
        let mut pins = Vec::new();
        let mut panel_fees = HashSet::new();
        for path in paths {
            let path = path.funding.canonicalize().map_err(error)?;
            let bytes = read(&path, 64 << 10).map_err(error)?;
            let payment: Funding = serde_json::from_slice(&bytes).map_err(error)?;
            if payment.point == fee.point || !panel_fees.insert(payment.point) {
                return Err(error("shared EXEC repeats a producer or PANEL fee input"));
            }
            pins.push(Some(signing_journal::digest(&bytes)?));
            files.push((path, digest(&bytes)));
        }
        let group = panel_directions::retry(&signer_bytes, &pins)?;
        let digest = digest(&serde_json::to_vec(&files).map_err(error)?);
        Ok((Self { funding, signers, fee: fee.point, panel_fees, signer_digest, digest }, fee, group))
    }

    fn approved(&self) -> Result<(Funding, Vec<panel_directions::Signer>), CliError> {
        let (current, fee, group) = Self::snapshot(self.funding.clone(), self.signers.clone(), Some(self.signer_digest))?;
        if current.digest != self.digest {
            return Err(error("EXEC fee or signer authorization changed after reservation"));
        }
        Ok((fee, group))
    }

    fn check_unchanged(&self) -> CliResult {
        self.approved().map(|_| ())
    }

    // A legacy outbox may already contain signatures made after a grant
    // changed. Preserve the packet but never send it under another reservation.
    fn check_panel_inputs(&self, inputs: impl IntoIterator<Item = TransactionOutpoint>) -> CliResult {
        let mut pending = self.panel_fees.clone();
        for point in inputs {
            if !pending.remove(&point) {
                return Err(error("saved EXEC repeats or replaces a reserved PANEL fee input"));
            }
        }
        if !pending.is_empty() {
            return Err(error("saved EXEC omits a reserved PANEL fee input"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Schedule {
    assignment: Hash64,
    preparation: Hash64,
    round: Hash64,
    round_ref: Hash64,
    qualified: Hash64,
    close_blue: u64,
    release_daa: u64,
    deadline_daa: u64,
}

impl Schedule {
    fn binds(&self, close: &ExecCloseCarrier<'_>) -> bool {
        close.preparation == self.preparation
            && Hash64::from_bytes(close.closure.round.id()) == self.round
            && close.qualified_rounds == self.qualified
            && close.closure.round.close_blue_score == self.close_blue
            && close.closure.round.release_from_daa == self.release_daa
            && close.closure.round.deadline_exclusive_daa == self.deadline_daa
    }

    fn registration_closed(&self, blue: u64, daa: u64) -> bool {
        blue >= self.close_blue || daa >= self.release_daa
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    genesis: Hash64,
    assignment: Hash64,
    grant_digest: Hash64,
    parent: Hash64,
    state_parent: Hash64,
    preparation: Hash64,
    freeze: Hash64,
    carrier: Hash64,
    fee: TransactionOutpoint,
    slots: Vec<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssemblyPlan {
    version: u8,
    params: kaspa_hashes::Hash,
    consensus_schedule: kaspa_hashes::Hash,
    isolated_profile: Option<Hash64>,
    blue: u64,
    daa: u64,
    watch_until_daa: u64,
    attempt: Attempt,
    stages: Vec<SignedStage>,
}

pub(super) struct AssemblyGrant<'a> {
    schedule: &'a Schedule,
    inputs: &'a Inputs,
    pub(super) reserved: &'a HashSet<TransactionOutpoint>,
    attempt_path: &'a Path,
    plan_path: &'a Path,
    original: Option<&'a AssemblyPlan>,
    pub(super) watch_until_daa: u64,
}

impl AssemblyGrant<'_> {
    // Version 2 always journals the producer intent before committing
    // inventory. A crash with just the plan and scope is still unsigned.
    // Once a completed fee exists, lost holds may never be reconstructed.
    pub(super) fn inventory_mode(&self) -> Result<super::super::grant_book::Mode, CliError> {
        use super::super::grant_book::Mode;
        let Some(plan) = self.original else { return Ok(Mode::Fresh) };
        if plan.version == 1 { return Ok(Mode::LegacyReplay); }
        if plan.version != 2 { return Err(error("unknown shared EXEC assembly plan version")); }
        let dir = self.attempt_path.with_file_name("signing");
        let reserved = optional_json::<Attempt>(self.attempt_path, 8192)?.is_some();
        if !reserved && !dir.try_exists().map_err(error)? { return Ok(Mode::Fresh); }
        for entry in fs::read_dir(&dir).map_err(error)? {
            if entry.map_err(error)?.file_name() == "scope.json" { continue; }
            if !reserved { return Err(error("protected stop: shared EXEC signing stages lost their attempt")); }
            signing_journal::Journal::resume(&dir, signing_journal::digest(plan)?)?;
            for part in ["intent", "completed"] {
                let file = dir.join(format!("producer-fee.{part}.json"));
                if !file.symlink_metadata().map_err(error)?.is_file() {
                    return Err(error("protected stop: incomplete shared EXEC producer fee"));
                }
            }
            // The exact request and result must still pass Journal::inspect.
            return Ok(Mode::Held);
        }
        Ok(Mode::Fresh)
    }

    pub(super) fn assignment(&self) -> Hash64 { self.schedule.assignment }

    pub(super) fn approved(&self) -> Result<(Funding, Vec<panel_directions::Signer>), CliError> {
        self.inputs.approved()
    }

    pub(super) fn clock(&self, current: (u64, u64)) -> Result<(u64, u64), CliError> {
        if self.original.is_some_and(|plan| (plan.blue, plan.daa) != current) {
            return Err(error("protected stop: unfinished EXEC has a different original candidate clock; preserve its freeze and signing stages"));
        }
        Ok(current)
    }

    pub(super) fn reserve(
        &self, params: &kaspa_consensus_core::config::params::Params,
        parent: Hash64, state_parent: Hash64, close: &ExecCloseCarrier<'_>,
        payload: &[u8], fee: TransactionOutpoint, slots: &[u64], blue: u64, daa: u64,
        stages: &[SignedStage],
    ) -> Result<signing_journal::Journal, CliError> {
        if !self.schedule.binds(close) || fee != self.inputs.fee {
            return Err(error("EXEC assembly differs from the authorized schedule or fee"));
        }
        self.inputs.check_unchanged()?;
        let attempt = Attempt {
            genesis:params.genesis.hash, assignment:self.schedule.assignment, grant_digest:self.inputs.digest,
            parent, state_parent, preparation:close.preparation, freeze:Hash64::from_bytes(close.closure.commitment(parent)),
            carrier:digest(payload), fee, slots:slots.to_vec(),
        };
        let reserved = optional_json::<Attempt>(self.attempt_path, 8192)?.is_some();
        if reserved && optional_json::<AssemblyPlan>(self.plan_path, 4 << 20)?.is_none()
        {
            return Err(error("protected stop: legacy EXEC attempt has no staged signing plan; recover its original completed packet"));
        }
        let plan = AssemblyPlan {
            version:self.original.map_or(2, |plan|plan.version),
            params:params.consensus_params_id(), consensus_schedule:params.consensus_schedule_id(),
            isolated_profile:params.isolated_gc2_profile().map(|profile| profile.id()), blue, daa,
            watch_until_daa:self.watch_until_daa, attempt:attempt.clone(), stages:stages.to_vec(),
        };
        // This public-input snapshot is durable before the grant or any signer is reserved.
        signing_journal::retain(self.plan_path, &plan, 4 << 20)?;
        let directory = self.attempt_path.parent().ok_or_else(|| error("EXEC attempt has no directory"))?;
        let binding = signing_journal::digest(&plan)?;
        let journal = if reserved {
            signing_journal::Journal::resume(&directory.join("signing"), binding)?
        } else {
            signing_journal::Journal::open(&directory.join("signing"), binding)?
        };
        pin_json(self.attempt_path, &attempt)?;
        Ok(journal)
    }

    pub(super) fn publish(
        &self, output: &Path, parent: Hash64, params: &kaspa_consensus_core::config::params::Params,
        packet: &serde_json::Value,
    ) -> CliResult {
        let ready = self.attempt_path.with_file_name("exec-ready.json");
        // Both files are noclobber/fsynced. A crash between them needs no signer.
        super::super::save(&ready, parent, params, packet)?;
        signing_journal::publish_exact(&ready, output, 2 << 20)
    }
}

fn check_plan(
    plan: &AssemblyPlan, attempt: Option<&Attempt>, schedule: &Schedule, inputs: &Inputs,
    params: &kaspa_consensus_core::config::params::Params, until: u64,
) -> CliResult {
    if !matches!(plan.version, 1 | 2) || plan.params != params.consensus_params_id()
        || plan.consensus_schedule != params.consensus_schedule_id()
        || plan.isolated_profile != params.isolated_gc2_profile().map(|profile| profile.id())
        || plan.watch_until_daa != until || plan.attempt.genesis != params.genesis.hash
        || plan.attempt.assignment != schedule.assignment || plan.attempt.preparation != schedule.preparation
        || plan.attempt.grant_digest != inputs.digest || plan.attempt.fee != inputs.fee
        || attempt.is_some_and(|attempt| *attempt != plan.attempt)
        || !(2..=MAX_ORIGINALS).contains(&plan.stages.len())
        || plan.stages.iter().any(|stage| (stage.genesis, stage.pinned_block, stage.source_parent)
            != (plan.attempt.genesis, plan.attempt.parent, plan.attempt.state_parent))
    {
        return Err(error("EXEC signing plan differs from its original profile, grant, parent or signed drafts"));
    }
    Ok(())
}

fn packet_program_inputs(
    stage: &SignedStage, reserved: &HashSet<TransactionOutpoint>,
) -> Result<HashSet<TransactionOutpoint>, CliError> {
    let programs = stage.transactions.iter().filter(|tx| tx.payload.starts_with(super::BALLOT_PROGRAM_TAG));
    super::check_exec_inputs(programs.flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint.into())), reserved)
}

// A reorg may reopen an earlier unsigned window while a later grant already
// has a signed packet or a partial journal. Reserve both before the first job.
fn retained_program_inputs(
    directory: &Path, reserved: &HashSet<TransactionOutpoint>,
) -> Result<HashSet<TransactionOutpoint>, CliError> {
    for name in ["exec.json", "exec-ready.json"] {
        if let Some(stage) = optional_json::<SignedStage>(&directory.join(name), 2 << 20)? {
            return packet_program_inputs(&stage, reserved);
        }
    }
    let Some(plan) = optional_json::<AssemblyPlan>(&directory.join("assembly-plan.json"), 4 << 20)? else {
        return Ok(HashSet::new());
    };
    let drafts = plan.stages.into_iter().flat_map(|stage| stage.transactions)
        .filter(|tx| tx.payload.starts_with(super::BALLOT_PROGRAM_TAG))
        .map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let mut programs = std::collections::BTreeMap::new();
    for tx in &drafts {
        super::select_program(&mut programs, tx)?;
    }
    super::check_exec_inputs(programs.values().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)), reserved)
}

fn restore_packet(
    packet: &Path, attempt: &Attempt, schedule: &Schedule, inputs: &Inputs, node: &wallet::NodeView,
    reserved: &HashSet<TransactionOutpoint>,
) -> Result<SignedStage, CliError> {
    let stage: SignedStage = optional_json(packet, 2 << 20)?
        .ok_or_else(|| error("EXEC signing was interrupted before its packet was saved; no automatic re-signing is authorized"))?;
    let native = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let carrier = carrier_transaction(&native).map_err(|e| error(format!("saved EXEC carrier: {e:?}")))?;
    let close = ExecCloseCarrier::decode(&carrier.payload, MAX_ORIGINALS, node.params.max_block_mass as usize)
        .map_err(|e| error(format!("saved EXEC close: {e:?}")))?;
    if (stage.genesis, stage.pinned_block, stage.source_parent) != (attempt.genesis, attempt.parent, attempt.state_parent)
        || stage.genesis != node.params.genesis.hash || attempt.assignment != schedule.assignment
        || attempt.grant_digest != inputs.digest || attempt.fee != inputs.fee
        || stage.common_panel_close.is_some() || stage.g14_approval.is_some() || stage.public_final.is_some()
        || !schedule.binds(&close) || close.preparation != attempt.preparation
        || Hash64::from_bytes(close.closure.commitment(stage.pinned_block)) != attempt.freeze
        || digest(&carrier.payload) != attempt.carrier
        || carrier.inputs.len() != 1 || carrier.inputs[0].previous_outpoint != attempt.fee
        || close.registration_count() != attempt.slots.len()
        || attempt.slots.iter().any(|slot| close.proposed_registration(*slot).is_err())
    {
        return Err(error("saved EXEC packet differs from its immutable authorization and freeze"));
    }
    let mut panel_inputs = Vec::new();
    for tx in &native {
        if tx.subnetwork_id != super::SUBNETWORK_ID_PALW_LIFECYCLE {
            return Err(error("saved shared EXEC contains a non-lifecycle transaction"));
        }
        if std::ptr::eq(tx, carrier) || tx.payload.starts_with(super::BALLOT_PROGRAM_TAG) { continue; }
        if !tx.payload.starts_with(super::panel_payee::TAG) {
            return Err(error("unexpected transaction in saved shared EXEC"));
        }
        let [input] = tx.inputs.as_slice() else {
            return Err(error("saved EXEC requires one fee input per PANEL carrier"));
        };
        panel_inputs.push(input.previous_outpoint);
    }
    inputs.check_panel_inputs(panel_inputs)?;
    packet_program_inputs(&stage, reserved)?;
    Ok(stage)
}

async fn accepted_close(
    node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1, schedule: &Schedule,
    attempt: &Attempt, stage: &SignedStage, completed: Option<Hash64>, tip: Hash64,
) -> Result<Option<(Hash64, Payment)>, CliError> {
    let indexed = view.state.tb1_short_freeze(schedule.round_ref).map_err(error)?.map(|[_, block, _]| block);
    let mut candidates = Vec::new();
    if let Some(block) = completed { candidates.push(block); }
    if let Some(block) = indexed {
        if !candidates.contains(&block) { candidates.push(block); }
    } else {
        // Native-finality profiles have no short-freeze index. Bound the old
        // registration-parent lookup and fail with a cause instead of scanning the DAG.
        let parent = read_with_transport_retry(|| node.client.get_block(attempt.parent, false)).await.map_err(error)?;
        let verbose = parent.verbose_data.ok_or_else(|| error("saved EXEC parent lacks DAG metadata"))?;
        if verbose.hash != attempt.parent { return Err(error("EXEC parent RPC hash mismatch")); }
        if verbose.children_hashes.len() > MAX_CLOSE_CHILDREN {
            return Err(error("EXEC parent child lookup exceeds the local bound; preserve the outbox for indexed receipt recovery"));
        }
        for child in verbose.children_hashes {
            if !candidates.contains(&child) { candidates.push(child); }
        }
    }
    let native = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    for block in candidates {
        let Some(receipt) = view.state.tb1_exec_close_receipt(block) else { continue };
        if receipt.selected_parent() != attempt.parent || receipt.preparation_for(block) != Some(attempt.preparation)
            || Hash64::from_bytes(receipt.freeze_id) != attempt.freeze {
            continue;
        }
        let body = qf1_source_body(node, &view.state, block).await?;
        if !contains_signed_group(&body.transactions, &native) {
            return Err(error("selected EXEC receipt does not authenticate the saved signed group"));
        }
        for slot in &attempt.slots {
            ExecCloseCarrier::read_accepted_registration(&body, &receipt, *slot)
                .map_err(|e| error(format!("selected EXEC registration: {e:?}")))?;
        }
        let payment = exec_payment::observe(&node.client, &node.params, &view.state, &body, tip).await.map_err(error)?;
        return Ok(Some((block, payment)));
    }
    Ok(None)
}

fn status(last: &mut Option<(Hash64, &'static str)>, tip: Hash64, assignment: Assignment, reason: &'static str) {
    if *last != Some((tip, reason)) {
        println!("{}", serde_json::json!({"outcome":"shared_exec_waiting","reason":reason,"assignment":assignment,"sink":tip}));
        *last = Some((tip, reason));
    }
}

async fn run_grant(
    ctx: &Ctx, node: &mut wallet::NodeView, grant: &Grant, inputs: &Inputs, inbox: &Path, directory: &Path,
    checkpoint: Option<PaidCheckpoint>, resolved: &mut HashSet<Hash64>, observed: &mut [Observed],
    reserved: &HashSet<TransactionOutpoint>,
) -> CliResult {
    let packet = directory.join("exec.json");
    let attempt_path = directory.join("attempt.json");
    let plan_path = directory.join("assembly-plan.json");
    let ready_path = directory.join("exec-ready.json");
    let schedule_path = directory.join("schedule.json");
    let completion_path = directory.join("accepted.json");
    let mut schedule: Option<Schedule> = optional_json(&schedule_path, 4096)?;
    let mut attempt: Option<Attempt> = optional_json(&attempt_path, 8192)?;
    let completed: Option<Hash64> = optional_json(&completion_path, 1024)?;
    if (attempt.is_some() && schedule.is_none()) || (completed.is_some() && attempt.is_none())
        || (packet.try_exists().map_err(error)? && attempt.is_none()) {
        return Err(error("incomplete or foreign EXEC outbox binding"));
    }
    let plan: Option<AssemblyPlan> = optional_json(&plan_path, 4 << 20)?;
    if let Some(plan) = &plan {
        let schedule = schedule.as_ref().ok_or_else(|| error("EXEC signing plan has no original schedule"))?;
        check_plan(plan, attempt.as_ref(), schedule, inputs, &node.params, grant.watch_until_daa)?;
    }
    let mut saved = match (&attempt, &schedule) {
        (Some(attempt), Some(schedule)) => {
            if optional_json::<SignedStage>(&packet, 2 << 20)?.is_some() {
                Some(restore_packet(&packet, attempt, schedule, inputs, node, reserved)?)
            } else if optional_json::<SignedStage>(&ready_path, 2 << 20)?.is_some() {
                // A completed stage is copied verbatim at the signature level, with no
                // parent refresh, fee bump, signer call or fresh grant.
                let stage = restore_packet(&ready_path, attempt, schedule, inputs, node, reserved)?;
                signing_journal::publish_exact(&ready_path, &packet, 2 << 20)?;
                Some(stage)
            } else if plan.is_some() {
                None
            } else {
                return Err(error("protected stop: legacy EXEC attempt has no completed packet or staged signing plan; recover its original completed bytes"));
            }
        }
        _ => {
            if optional_json::<SignedStage>(&ready_path, 2 << 20)?.is_some() {
                return Err(error("completed EXEC staging file has no original signing reservation"));
            }
            None
        }
    };
    if let Some(stage) = &saved {
        pin_json(&directory.join("packet-seal.json"), &digest(&serde_json::to_vec(stage).map_err(error)?))?;
    }
    let mut registered = schedule.as_ref().map(|schedule| schedule.assignment);
    if let Some(assignment) = registered {
        if !resolved.insert(assignment) { return Err(error("two EXEC grants resolve to the same saved assignment")); }
    }
    let mut cached = None;
    let mut last_status = None;
    let mut last_submission: Option<(Hash64, Instant)> = None;
    loop {
        let tip = worker_sink(node).await?;
        if cached.as_ref().is_none_or(|(known, _, _)| *known != tip) {
            check_paid_profile(node).await?;
            let (view, header) = selected_carriage(node, tip).await?;
            if let Some(anchor) = checkpoint { anchor.check(node).await?; }
            if worker_sink(node).await? != tip { continue; }
            audit_observed(node, &view, header.daa_score, tip, observed).await?;
            cached = Some((tip, view, header));
        }
        let (_, view, header) = cached.as_ref().ok_or_else(|| error("missing selected EXEC view"))?;
        let selected = grant.assignment.resolve(&view.state, node.params.genesis.hash, &packet)?;
        let mut live_schedule = false;
        if let Some(assignment) = selected {
            if schedule.as_ref().is_some_and(|schedule| schedule.assignment != assignment) {
                return Err(error("selected EXEC assignment replaced the saved authorization"));
            }
            if registered != Some(assignment) {
                if !resolved.insert(assignment) { return Err(error("two EXEC grants resolve to the same assignment")); }
                registered = Some(assignment);
            }
            if let Some(ready) = view.state.tb1_common_joint_ready(assignment).map_err(error)? {
                let epoch = view.state.tb1_common_prepared_epoch(ready.block).map_err(error)?
                    .filter(|epoch| epoch.assignment == assignment)
                    .ok_or_else(|| error("EXEC Ready differs from its authenticated PREPARED assignment"))?;
                let rounds = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
                    .ok_or_else(|| error("missing qualified rounds for the authorized EXEC"))?;
                let expected = Schedule {
                    assignment, preparation: ready.block, round: Hash64::from_bytes(rounds.exec().id()),
                    round_ref: epoch.round_ref(RecoveryPurpose::Exec), qualified: Hash64::from_bytes(rounds.commitment()),
                    close_blue: rounds.exec().close_blue_score, release_daa: rounds.exec().release_from_daa,
                    deadline_daa: rounds.exec().deadline_exclusive_daa,
                };
                pin_json(&schedule_path, &expected)?;
                schedule = Some(expected);
                live_schedule = true;
            }
        }
        if let (Some(schedule), Some(attempt), Some(stage)) = (&schedule, &attempt, &saved) {
            if let Some((close, payment)) = accepted_close(node, view, schedule, attempt, stage, completed, tip).await? {
                if worker_sink(node).await? != tip { continue; }
                if completed.is_some_and(|prior| prior != close) {
                    return Err(error("selected EXEC close replaced the previously observed receipt; preserve the original freeze"));
                }
                if payment != Payment::Accepted {
                    status(&mut last_status, tip, grant.assignment, payment.reason());
                    if header.daa_score >= grant.watch_until_daa || view.parent_daa >= schedule.deadline_daa {
                        return Err(error(format!("{} at EXEC observation deadline; preserve the signed packet", payment.reason())));
                    }
                    // A selected close awaiting payment history may never
                    // fall through into the submission branch.
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                pin_json(&completion_path, &close)?;
                println!("{}", serde_json::json!({"outcome":"shared_exec_accepted","assignment":schedule.assignment,
                    "close":close,"freeze":attempt.freeze,"slots":attempt.slots,"sink":tip,"stateAt":view.parent,
                    "stateRoot":view.committed_root,"finalized":false,"watchUntilDaa":grant.watch_until_daa}));
                return Ok(());
            }
            if view.parent_daa >= schedule.deadline_daa {
                return Err(error("saved EXEC has no matching selected receipt at its original publication deadline"));
            }
            if tip == stage.pinned_block && selected == Some(schedule.assignment) && live_schedule
                && header.daa_score < grant.watch_until_daa
                && !schedule.registration_closed(header.blue_score, header.daa_score) {
                if last_submission.is_none_or(|(parent, at)| parent != tip || at.elapsed() >= Duration::from_secs(5)) {
                    inputs.check_unchanged()?;
                    if let Some(anchor) = checkpoint { anchor.check(node).await?; }
                    if let Err(e) = submit_saved_stage(ctx, stage).await {
                        if e.code == exit::PAID_SUBMISSION_UNCONFIRMED {
                            status(&mut last_status, tip, grant.assignment, "submission_unconfirmed_reobserving_exact_packet");
                        } else if e.code == exit::CONNECTION || worker_sink(node).await? == tip {
                            return Err(e);
                        }
                    }
                    last_submission = Some((tip, Instant::now()));
                }
                status(&mut last_status, tip, grant.assignment, "awaiting_selected_exec_receipt");
            } else {
                status(&mut last_status, tip, grant.assignment, "original_freeze_not_current_waiting_for_receipt");
            }
        } else if let Some(schedule) = &schedule {
            if live_schedule && schedule.registration_closed(header.blue_score, header.daa_score) {
                if worker_sink(node).await? != tip { continue; }
                if attempt.is_some() || plan.is_some() {
                    return Err(error("protected stop: unfinished EXEC reached its original registration deadline; retain its one-time grant and stages"));
                }
                println!("{}", serde_json::json!({"outcome":"shared_exec_expired","reason":"unsigned_registration_window_closed",
                    "assignment":schedule.assignment,"preparation":schedule.preparation,"closeBlue":schedule.close_blue,
                    "releaseDaa":schedule.release_daa,"sink":tip,"stateAt":view.parent}));
                return Ok(());
            }
            if live_schedule && selected == Some(schedule.assignment) && header.daa_score < grant.watch_until_daa {
                let stages = if let Some(plan) = &plan {
                    // An overwritten/current inbox cannot replace the reserved freeze.
                    (plan.attempt.parent == tip).then(|| plan.stages.clone())
                } else if let Some(data) = optional_json::<DraftInbox>(inbox, 2 << 20)? {
                    if data.genesis != node.params.genesis.hash { return Err(error("EXEC inbox genesis differs from the manifest")); }
                    (data.pinned_block == tip && data.drafts.len() >= grant.expected_drafts)
                        .then(|| data.drafts.into_values().collect())
                } else { None };
                if let Some(stages) = stages {
                        inputs.check_unchanged()?;
                        if let Some(anchor) = checkpoint { anchor.check(node).await?; }
                        let guard = AssemblyGrant { schedule, inputs, reserved, attempt_path: &attempt_path,
                            plan_path:&plan_path, original:plan.as_ref(), watch_until_daa:grant.watch_until_daa };
                        let result = assemble_stages(node, tip, stages,
                            &inputs.funding, &inputs.signers, &packet, Some(&guard)).await;
                        if let Ok(super::Assembly::Wait(reason)) = &result {
                            // V2 can have a durable plan but no producer intent. Preserve that
                            // exact plan and retry the funding review within its original window.
                            if !plan.as_ref().is_some_and(|p|p.version==2)
                                && (plan.is_some() || attempt.is_some() || attempt_path.try_exists().map_err(error)?
                                    || plan_path.try_exists().map_err(error)?) {
                                return Err(error("protected stop: shared EXEC wait cannot replace a saved signing plan"));
                            }
                            status(&mut last_status, tip, grant.assignment, *reason);
                            // A pending spend can disappear at an unchanged parent.
                            // Re-enter the original schedule and watch limits.
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            continue;
                        }
                        if let Err(e) = result {
                            // Before a durable plan, a moving parent is a wait. A retained
                            // plan or reservation never authorizes a replacement freeze.
                            if !attempt_path.try_exists().map_err(error)? && !plan_path.try_exists().map_err(error)?
                                && worker_sink(node).await? != tip { continue; }
                            return Err(e);
                        }
                        let stored: Attempt = optional_json(&attempt_path, 8192)?
                            .ok_or_else(|| error("missing EXEC attempt journal after assembly"))?;
                        let stage = restore_packet(&packet, &stored, schedule, inputs, node, reserved)?;
                        pin_json(&directory.join("packet-seal.json"), &digest(&serde_json::to_vec(&stage).map_err(error)?))?;
                        attempt = Some(stored);
                        saved = Some(stage);
                        continue;
                }
                status(&mut last_status, tip, grant.assignment,
                    if plan.is_some() { "original_freeze_not_current_retaining_partial_signatures" }
                    else { "waiting_for_authorized_signed_drafts" });
            } else {
                status(&mut last_status, tip, grant.assignment, "waiting_for_original_prepared_assignment");
            }
        } else {
            status(&mut last_status, tip, grant.assignment, "waiting_for_authorized_prepared_assignment");
        }
        if header.daa_score >= grant.watch_until_daa {
            return Err(error("EXEC local watch limit reached; signatures and source deadlines remain unchanged"));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

struct Observed {
    schedule: Schedule,
    attempt: Attempt,
    stage: SignedStage,
    close: Hash64,
    watch_until_daa: u64,
    present: bool,
}

/// Continue checking earlier receipts while a later authorized assignment waits.
/// Loss of the old receipt never authorizes a replacement freeze or another spend.
async fn audit_observed(
    node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1, daa: u64, tip: Hash64, observed: &mut [Observed],
) -> CliResult {
    for observation in observed {
        let current = accepted_close(node, view, &observation.schedule, &observation.attempt,
            &observation.stage, Some(observation.close), tip).await?;
        if current.is_some_and(|(close, _)| close != observation.close) {
            return Err(error("observed EXEC receipt was replaced by another close; retain the original outbox"));
        }
        if let Some((_, payment @ (Payment::HistoryUnavailable | Payment::SelectionChanged | Payment::WaitingForChild))) = current {
            // A missing read cannot revoke an earlier observation, nor can it
            // count as the successful last observation of the entire session.
            if daa >= observation.watch_until_daa && worker_sink(node).await? == tip {
                return Err(error(format!("{} at EXEC watch limit; keep the original grant", payment.reason())));
            }
            continue;
        }
        let present = current == Some((observation.close, Payment::Accepted));
        if present != observation.present {
            println!("{}", serde_json::json!({"outcome":"shared_exec_observation_changed","assignment":observation.schedule.assignment,
                "close":observation.close,"present":present,"finalized":false,"sink":tip,
                "watchUntilDaa":observation.watch_until_daa}));
            observation.present = present;
        }
        if !present && daa >= observation.watch_until_daa {
            return Err(error("EXEC watch limit reached while its previously observed receipt is absent; no replacement was authorized"));
        }
    }
    Ok(())
}

async fn watch_observed(
    node: &wallet::NodeView, observed: &mut [Observed], checkpoint: Option<PaidCheckpoint>,
) -> CliResult {
    let mut last = None;
    loop {
        let tip = worker_sink(node).await?;
        if last != Some(tip) {
            check_paid_profile(node).await?;
            let (view, header) = selected_carriage(node, tip).await?;
            if let Some(anchor) = checkpoint { anchor.check(node).await?; }
            if worker_sink(node).await? != tip { continue; }
            audit_observed(node, &view, header.daa_score, tip, observed).await?;
            if worker_sink(node).await? != tip { continue; }
            if observed.iter().all(|entry| header.daa_score >= entry.watch_until_daa) {
                println!("{}", serde_json::json!({"outcome":"shared_exec_watch_complete","sink":tip,
                    "observed":observed.len(),"finalized":false}));
                return Ok(());
            }
            last = Some(tip);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn run_session(
    ctx: &Ctx, manifest_bytes: &[u8], manifest: &Manifest, inputs: &[Inputs], inbox: &Path,
    root: &Path, checkpoint_pin: Option<PaidCheckpointPin>, mut reserved: HashSet<TransactionOutpoint>,
) -> CliResult {
    let mut node = wallet::connect(ctx).await?;
    let result = async {
        check_paid_profile(&node).await?;
        if node.params.genesis.hash != manifest.genesis { return Err(error("EXEC manifest belongs to another genesis")); }
        pin_json(&root.join("authorization.json"), &serde_json::json!({
            "version":1, "genesis":manifest.genesis, "params":node.params.consensus_params_id(),
            "schedule":node.params.consensus_schedule_id(), "manifest":digest(manifest_bytes),
            "grants":inputs.iter().map(|input| input.digest).collect::<Vec<_>>(),
            "cwd":std::env::current_dir().map_err(error)?, "inbox":inbox,
            "checkpoint":checkpoint_pin.map(|pin| serde_json::json!({"hash":pin.hash,"daa":pin.daa}))
        }))?;
        let checkpoint = match checkpoint_pin { Some(pin) => Some(pin.open(&node).await?), None => None };
        let mut resolved = HashSet::new();
        let mut observed = Vec::new();
        let mut pending = Vec::with_capacity(manifest.entries.len());
        for grant in &manifest.entries {
            let points = retained_program_inputs(&root.join(grant.assignment.directory_name()), &reserved)?;
            reserved.extend(points.iter().copied());
            pending.push(points);
        }
        for ((grant, inputs), own) in manifest.entries.iter().zip(inputs).zip(pending) {
            // Only this grant may resume its own retained inputs.
            for point in own { reserved.remove(&point); }
            let directory = root.join(grant.assignment.directory_name());
            fs::create_dir_all(&directory).map_err(error)?;
            File::open(root).and_then(|parent| parent.sync_all()).map_err(error)?;
            run_grant(ctx, &mut node, grant, inputs, inbox, &directory, checkpoint, &mut resolved, &mut observed, &reserved).await?;
            if let Some(close) = optional_json::<Hash64>(&directory.join("accepted.json"), 1024)? {
                let schedule = optional_json(&directory.join("schedule.json"), 4096)?
                    .ok_or_else(|| error("observed EXEC has no original schedule"))?;
                let attempt = optional_json(&directory.join("attempt.json"), 8192)?
                    .ok_or_else(|| error("observed EXEC has no original freeze"))?;
                let stage = restore_packet(&directory.join("exec.json"), &attempt, &schedule, inputs, &node, &reserved)?;
                let programs = packet_program_inputs(&stage, &reserved)?;
                reserved.extend(programs);
                observed.push(Observed { schedule, attempt, stage, close, watch_until_daa:grant.watch_until_daa, present:true });
            }
        }
        watch_observed(&node, &mut observed, checkpoint).await
    }.await;
    // Some shared readers retain a textual error. An observed disconnected
    // transport permits a reconnect, never acceptance or a replacement signature.
    let result = result.map_err(|e: CliError| {
        if !node.client.is_connected() { CliError::new(exit::CONNECTION, e.msg) } else { e }
    });
    let _ = node.client.disconnect().await;
    result
}

pub(crate) async fn run_manifest(
    ctx: &Ctx, manifest: &Path, inbox: &Path, outbox: &Path, checkpoint: Option<PaidCheckpointPin>,
) -> CliResult {
    let bytes = read(manifest, 64 << 10).map_err(error)?;
    let manifest_data: Manifest = serde_json::from_slice(&bytes).map_err(error)?;
    manifest_data.validate()?;
    let base = manifest.parent().unwrap_or(Path::new("."));
    let root = outbox.canonicalize().map_err(error)?;
    if !root.is_dir() { return Err(error("EXEC outbox must be an existing directory")); }
    let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join(".assembler.lock")).map_err(error)?;
    // SAFETY: lock owns this descriptor for the lifetime of the finite worker.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(error("another EXEC worker owns this outbox"));
    }
    let mut spent = HashSet::new();
    let inputs = manifest_data.entries.iter().map(|grant| Inputs::load(grant, base, &mut spent))
        .collect::<Result<Vec<_>, _>>()?;
    loop {
        match run_session(ctx, &bytes, &manifest_data, &inputs, inbox, &root, checkpoint, spent.clone()).await {
            Err(e) if e.code == exit::CONNECTION => {
                println!("{}", serde_json::json!({"outcome":"shared_exec_reconnecting","reason":e.msg,
                    "nextAction":"recheck_profile_checkpoint_and_original_outbox"}));
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fee_file(path: &Path, point: TransactionOutpoint, cap: u64) {
        fs::write(path, serde_json::to_vec(&serde_json::json!({
            "point":point, "output":{"value":1000,"scriptPublicKey":"000051"},
            "accepting_daa":3, "payer_seed":"DO-NOT-OPEN", "fee_cap":cap
        })).unwrap()).unwrap();
    }

    #[test]
    fn exec_preserves_v1_grant_and_pins_panel_input_through_assembly() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let producer = root.join("producer");
        let first = root.join("first");
        let next = root.join("next");
        let link = root.join("panel-fee");
        let signers = root.join("signers");
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        fee_file(&producer, point(1), 20);
        fee_file(&first, point(2), 20);
        fee_file(&next, point(3), 20);
        symlink(&first, &link).unwrap();
        fs::write(&signers, serde_json::to_vec(&serde_json::json!([{
            "program":"DO-NOT-RUN", "actor":Hash64::from_u64_word(4), "bond":point(5), "funding":link
        }])).unwrap()).unwrap();

        let (inputs, _, initial) = Inputs::snapshot(producer.clone(), signers.clone(), None).unwrap();
        let v1 = [&producer, &signers, &first].map(|path| (path, digest(&fs::read(path).unwrap())));
        assert_eq!(inputs.digest, digest(&serde_json::to_vec(&v1).unwrap()));
        let (fee, assembly) = inputs.approved().unwrap();
        assert_eq!(fee.point, point(1));
        assert_eq!(assembly[0].read_funding().unwrap().0.point, point(2));

        // A following grant now occupies the same alias. The old canonical
        // file still exists, so checking only its stored path would pass.
        fs::remove_file(&link).unwrap();
        symlink(&next, &link).unwrap();
        assert!(inputs.check_unchanged().is_err());
        assert!(initial[0].read_funding().is_err());
        assert!(assembly[0].read_funding().is_err());
        fs::remove_file(&link).unwrap();
        symlink(&first, &link).unwrap();
        fee_file(&first, point(2), 21);
        assert!(assembly[0].read_funding().is_err());
        fee_file(&first, point(2), 20);
        inputs.check_unchanged().unwrap();
        fee_file(&producer, point(1), 21);
        assert!(inputs.approved().is_err());
        fee_file(&producer, point(2), 20);
        assert!(Inputs::snapshot(producer, signers, None).is_err());
    }

    #[test]
    fn exec_resume_requires_every_reserved_panel_input_exactly_once() {
        let (_, _, mut inputs, _) = plan_fixture();
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        inputs.panel_fees = HashSet::from([point(1), point(2)]);
        inputs.check_panel_inputs([point(2), point(1)]).unwrap();
        assert!(inputs.check_panel_inputs([point(1)]).is_err());
        assert!(inputs.check_panel_inputs([point(1), point(1)]).is_err());
        assert!(inputs.check_panel_inputs([point(1), point(3)]).is_err());
    }

    #[test]
    fn finite_grants_reject_duplicate_authorities_and_unbounded_drafts() {
        let id = Hash64::from_u64_word(1);
        let entry = |count| serde_json::json!({"assignment":id,"expected_drafts":count,
            "funding":"fee.json","panel_signers":"signers.json","watch_until_daa":30});
        let manifest = |entries| serde_json::from_value::<Manifest>(serde_json::json!({"genesis":id,"entries":entries})).unwrap();
        assert!(manifest(vec![entry(2)]).validate().is_ok());
        assert!(manifest(vec![entry(2), entry(2)]).validate().is_err());
        assert!(manifest(vec![entry(1)]).validate().is_err());
        assert!(manifest(vec![entry(MAX_ORIGINALS + 1)]).validate().is_err());
        assert!(manifest(Vec::<serde_json::Value>::new()).validate().is_err());
    }

    #[test]
    fn outbox_binding_does_not_replace_parent_freeze_or_fee_grant() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("binding.json");
        let original = serde_json::json!({"parent":1,"freeze":2,"fee":3,"grant":4,"assignment":5});
        pin_json(&path, &original).unwrap();
        pin_json(&path, &original).unwrap();
        for field in ["parent", "freeze", "fee", "grant", "assignment"] {
            let mut changed = original.clone();
            changed[field] = serde_json::json!(6);
            assert!(pin_json(&path, &changed).is_err());
            assert_eq!(optional_json::<serde_json::Value>(&path, 4096).unwrap(), Some(original.clone()));
        }
    }

    #[test]
    fn registration_window_keeps_blue_and_daa_as_separate_bounds() {
        let id = Hash64::default();
        let schedule = Schedule { assignment:id, preparation:id, round:id, round_ref:id, qualified:id,
            close_blue:50, release_daa:30, deadline_daa:40 };
        assert!(!schedule.registration_closed(49, 29));
        assert!(schedule.registration_closed(50, 29));
        assert!(schedule.registration_closed(49, 30));
    }

    fn plan_fixture() -> (kaspa_consensus_core::config::params::Params, Schedule, Inputs, AssemblyPlan) {
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let id = Hash64::from_u64_word;
        let schedule = Schedule { assignment:id(1), preparation:id(2), round:id(5), round_ref:id(6), qualified:id(7),
            close_blue:50, release_daa:30, deadline_daa:40 };
        let inputs = Inputs { funding:PathBuf::from("fee.json"), signers:PathBuf::from("signers.json"),
            fee:TransactionOutpoint::new(id(8), 0), panel_fees:HashSet::new(), signer_digest:id(7), digest:id(9) };
        let attempt = Attempt {
            genesis:params.genesis.hash, assignment:schedule.assignment, grant_digest:inputs.digest,
            parent:id(3), state_parent:id(4), preparation:schedule.preparation, freeze:id(10),
            carrier:id(11), fee:inputs.fee, slots:vec![1, 2],
        };
        // Public-input binding fixture only; empty bodies are never passed to
        // assemble_stages or treated as valid registrations/consensus evidence.
        let stage = SignedStage { genesis:params.genesis.hash, pinned_block:attempt.parent, source_parent:attempt.state_parent,
            expected_producer_peer: None, common_panel_close:None, g14_approval:None, public_final:None, model_admission:None, fresh_commitment:None, transactions:Vec::new() };
        let plan = AssemblyPlan { version:1, params:params.consensus_params_id(), consensus_schedule:params.consensus_schedule_id(),
            isolated_profile:params.isolated_gc2_profile().map(|profile| profile.id()), blue:49, daa:29, watch_until_daa:35,
            attempt, stages:vec![stage.clone(), stage] };
        (params, schedule, inputs, plan)
    }

    fn program(descriptor: u8, point: TransactionOutpoint) -> kaspa_rpc_core::RpcTransaction {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
        let mut payload = super::super::BALLOT_PROGRAM_TAG.to_vec();
        payload.extend_from_slice(&[descriptor; 64]);
        let input = TransactionInput::new(point, Vec::new(), 0, 0);
        kaspa_rpc_core::RpcTransaction::from(&Transaction::new(
            0, vec![input], Vec::new(), 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload,
        ))
    }

    #[test]
    fn fresh_shared_exec_checks_program_witness_but_a_saved_plan_keeps_its_original() {
        let point = TransactionOutpoint::new(Hash64::from_u64_word(8), 0);
        let mut wire = program(1, point);
        let first = Transaction::try_from(wire.clone()).unwrap();
        wire.inputs[0].signature_script = vec![1];
        let changed = Transaction::try_from(wire).unwrap();
        assert_eq!(first.id(), changed.id());
        let mut programs = std::collections::BTreeMap::new();
        let select = super::super::select_program;
        let descriptor = select(&mut programs, &first).unwrap();
        let check = super::super::check_program_witnesses;
        assert!(check(&programs, &[vec![first.clone(), first.clone()]]).is_ok());
        assert!(check(&programs, &[vec![first.clone()], vec![changed.clone()]]).is_err());
        assert!(check(&programs, &[vec![changed.clone()], vec![first.clone()]]).is_err());
        assert!(select(&mut programs, &changed).is_ok());
        assert!(std::ptr::eq(programs[&descriptor], &first));
    }

    #[test]
    fn exec_pending_plan_reserves_only_canonical_program_inputs_before_other_jobs() {
        let (_, _, _, mut plan) = plan_fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assembly-plan.json");
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        let a = program(1, point(1));
        let b = program(1, point(2));
        let (selected, unused) = if Transaction::try_from(a.clone()).unwrap().id() < Transaction::try_from(b.clone()).unwrap().id() {
            (point(1), point(2))
        } else { (point(2), point(1)) };
        plan.stages[0].transactions = vec![a];
        plan.stages[1].transactions = vec![b];
        fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        let reserved = retained_program_inputs(dir.path(), &HashSet::from([unused])).unwrap();
        assert_eq!(reserved, HashSet::from([selected]));
        assert!(retained_program_inputs(dir.path(), &HashSet::from([selected])).is_err());
        plan.stages[1].transactions = vec![program(2, point(1))];
        fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
        assert!(retained_program_inputs(dir.path(), &HashSet::new()).is_err());
    }

    #[test]
    fn exec_ready_and_published_packets_cannot_reuse_other_jobs_or_repeat_inputs() {
        let (_, _, inputs, mut plan) = plan_fixture();
        let dir = tempfile::tempdir().unwrap();
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        let mut stage = plan.stages.pop().unwrap();
        let future_panel = point(9);
        let fixed = HashSet::from([inputs.fee, future_panel]);
        for name in ["exec-ready.json", "exec.json"] {
            let path = dir.path().join(name);
            for conflict in [inputs.fee, future_panel, point(1)] {
                stage.transactions = vec![program(1, point(1)), program(2, conflict)];
                fs::write(&path, serde_json::to_vec(&stage).unwrap()).unwrap();
                assert!(retained_program_inputs(dir.path(), &fixed).is_err());
            }
            stage.transactions = vec![program(1, point(1)), program(2, point(2))];
            fs::write(&path, serde_json::to_vec(&stage).unwrap()).unwrap();
            let prior = retained_program_inputs(dir.path(), &fixed).unwrap();
            assert_eq!(prior, HashSet::from([point(1), point(2)]));
            assert!(packet_program_inputs(&stage, &prior).is_err());
            stage.transactions = vec![program(1, point(3))];
            assert!(packet_program_inputs(&stage, &prior).is_ok());
        }
    }

    #[test]
    fn exec_partial_restart_binds_original_profile_grant_and_signed_drafts() {
        let (params, schedule, mut inputs, plan) = plan_fixture();
        check_plan(&plan, Some(&plan.attempt), &schedule, &inputs, &params, 35).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assembly-plan.json");
        signing_journal::retain(&path, &plan, 4 << 20).unwrap();
        let original = fs::read(&path).unwrap();
        let mut replacement = plan.clone();
        replacement.attempt.parent = Hash64::from_u64_word(99);
        replacement.stages[0].pinned_block = replacement.attempt.parent;
        assert!(check_plan(&replacement, Some(&plan.attempt), &schedule, &inputs, &params, 35).is_err());
        assert!(signing_journal::retain(&path, &replacement, 4 << 20).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        let mut replacement = plan.clone(); replacement.isolated_profile = Some(Hash64::from_u64_word(98));
        assert!(check_plan(&replacement, None, &schedule, &inputs, &params, 35).is_err());
        assert!(check_plan(&plan, None, &schedule, &inputs, &params, 36).is_err());
        inputs.digest = Hash64::from_u64_word(97);
        assert!(check_plan(&plan, None, &schedule, &inputs, &params, 35).is_err());
    }

    #[test]
    fn interrupted_manifest_plan_never_restores_an_ambiguous_signing_intent() {
        use super::super::super::grant_book::Mode;
        let (params, schedule, inputs, mut plan) = plan_fixture();
        let dir = tempfile::tempdir().unwrap();
        let attempt_path = dir.path().join("attempt.json");
        let plan_path = dir.path().join("assembly-plan.json");
        let reserved = HashSet::from([inputs.fee]);
        let request = serde_json::json!({"fee":inputs.fee,"payload":plan.attempt.carrier});
        let grant = AssemblyGrant { schedule:&schedule, inputs:&inputs, reserved:&reserved, attempt_path:&attempt_path,
            plan_path:&plan_path, original:Some(&plan), watch_until_daa:35 };
        assert!(grant.inventory_mode().unwrap()==Mode::LegacyReplay);
        plan.version = 2;
        check_plan(&plan, Some(&plan.attempt), &schedule, &inputs, &params, 35).unwrap();
        let grant = AssemblyGrant { schedule:&schedule, inputs:&inputs, reserved:&reserved, attempt_path:&attempt_path,
            plan_path:&plan_path, original:Some(&plan), watch_until_daa:35 };
        assert!(grant.inventory_mode().unwrap()==Mode::Fresh);
        let journal = signing_journal::Journal::open(&dir.path().join("signing"),signing_journal::digest(&plan).unwrap()).unwrap();
        pin_json(&attempt_path,&plan.attempt).unwrap();
        assert!(grant.inventory_mode().unwrap()==Mode::Fresh);
        drop(journal.begin::<kaspa_rpc_core::RpcTransaction>("producer-fee",&request,512 << 10).unwrap());
        assert!(grant.inventory_mode().is_err());
        plan.version = 3;
        assert!(check_plan(&plan, None, &schedule, &inputs, &params, 35).is_err());
    }

    #[test]
    fn exec_partial_restart_cannot_refresh_its_candidate_clock_or_original_deadline() {
        let (_, schedule, inputs, plan) = plan_fixture();
        let dir = tempfile::tempdir().unwrap();
        let attempt_path = dir.path().join("attempt.json");
        let plan_path = dir.path().join("assembly-plan.json");
        let reserved = HashSet::from([inputs.fee]);
        let grant = AssemblyGrant { schedule:&schedule, inputs:&inputs, reserved:&reserved, attempt_path:&attempt_path,
            plan_path:&plan_path, original:Some(&plan), watch_until_daa:35 };
        assert_eq!(grant.clock((49, 29)).unwrap(), (49, 29));
        assert!(grant.clock((50, 29)).is_err());
        assert!(grant.clock((49, 30)).is_err());
        assert!(schedule.registration_closed(50, 29));
        assert!(schedule.registration_closed(49, 30));
        assert!(!attempt_path.exists());
    }

}
