//! One miner's finite authorizations. Other participants follow selected state independently.
use super::{assignment::Assignment, follow_on::{self, AssignmentPin, JobGuard, RoleInputs, Target}, MinerInputs, PaidCheckpointPin, error, mine_authorized_assignment, registration_resume, signing_journal};
use crate::{CliResult, node::Ctx};
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const MAX_ASSIGNMENTS: usize = 4096;

#[path = "series_panel_funding.rs"]
mod panel_funding;

#[path = "miner_series/recovery.rs"]
mod recovery;

#[path = "miner_series/turns.rs"]
mod turns;

#[path = "miner_series/selected_final.rs"]
pub(super) mod selected_final;

#[path = "series_follower.rs"]
pub(crate) mod follower;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Series {
    genesis: Hash64,
    assignments: Vec<Job>,
    follow_on: Option<follow_on::Goal>,
}

// The bound is an operator input/memory limit, never a protocol Work target.
const MAX_SERIES_JOBS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum SeriesAssignment {
    Selected(Assignment),
    Prior { successor_of_job: usize },
}

impl SeriesAssignment {
    fn directory_name(self) -> String {
        match self { Self::Selected(a)=>a.directory_name(), Self::Prior{successor_of_job}=>format!("successor-of-job-{successor_of_job}") }
    }
    pub(super) fn resolve(self, index:usize, prior:&[Option<AssignmentPin>]) -> Result<Assignment,crate::CliError> {
        match self {
            Self::Selected(a)=>Ok(a),
            Self::Prior{successor_of_job} if successor_of_job<index => prior.get(successor_of_job).and_then(Option::as_ref)
                .map(|pin|Assignment::Successor{successor_of:pin.authority})
                .ok_or_else(||error(format!("job {index} requires job {successor_of_job}'s actual retained selected assignment; no future cohort is inferred"))),
            Self::Prior{..}=>Err(error("successor_of_job must name a strictly earlier job")),
        }
    }
}

/// A quote must not treat a different branch's successor as the miner's
/// current job. Neither this probe nor capacity inspection may create a pin.
pub(super) enum QuotedAssignment {
    Current(Option<Hash64>),
    Detached(Hash64),
}

impl SeriesAssignment {
    /// Only an explicit assignment or a recorded successor can name a
    /// registration journal. Never guess using the current network edge.
    fn retained_selector(
        self, index: usize, prior: &[Option<AssignmentPin>], genesis: Hash64, registration: &Path, required: bool,
    ) -> Result<Option<Assignment>, crate::CliError> {
        let selector = match self.resolve(index, prior) {
            Ok(selector) => selector,
            Err(_) if !required && matches!(self, Self::Prior { successor_of_job } if successor_of_job < index) => return Ok(None),
            Err(e) => return Err(e),
        };
        if !matches!(selector, Assignment::Exact(_))
            && selector.recorded_successor(genesis, registration)?.is_none()
        {
            if required { return Err(error("retained miner job lacks its successor binding")); }
            return Ok(None);
        }
        Ok(Some(selector))
    }

    pub(super) fn quote_assignment(
        self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, params: &kaspa_consensus_core::config::params::Params,
        index: usize, prior: &[Option<AssignmentPin>], directory: &Path, pin: Option<&AssignmentPin>,
    ) -> Result<QuotedAssignment, crate::CliError> {
        let genesis = params.genesis.hash;
        let selector = match self.resolve(index, prior) {
            Ok(selector) => selector,
            Err(_) if matches!(self, Self::Prior { successor_of_job } if successor_of_job < index) => {
                return Ok(match pin {
                    Some(pin) => QuotedAssignment::Detached(pin.assignment),
                    None => QuotedAssignment::Current(None),
                });
            }
            Err(e) => return Err(e),
        };
        let registration = directory.join("registration.json");
        if pin.is_some() || selector.recorded_successor(genesis, &registration)?.is_some() {
            let (id, selected) = award_receipts::retained_assignment(state, genesis, selector, &registration, pin)?;
            return Ok(if selected { QuotedAssignment::Current(Some(id)) } else { QuotedAssignment::Detached(id) });
        }
        let selected = match selector {
            Assignment::Exact(id) => Some(id),
            Assignment::Eligible { .. } => {
                if registration.try_exists().map_err(error)? {
                    return Err(error("saved registration lacks its eligible successor binding"));
                }
                selector.quote_eligible(state, params)?
            }
            Assignment::Successor { successor_of } => {
                if registration.try_exists().map_err(error)? {
                    return Err(error("saved series registration lacks its successor binding"));
                }
                let Some([id, authority, _]) = state.tb1_cohort_successor(successor_of).map_err(error)?
                    else { return Ok(QuotedAssignment::Current(None)) };
                if state.tb1_cohort_authority(id).map_err(error)? != Some(authority) {
                    return Err(error("quoted successor and assignment authority disagree"));
                }
                Some(id)
            }
        };
        Ok(QuotedAssignment::Current(selected))
    }
}

// Only the versioned overlap authority and independently named
// assignments allow a later job to start before an unsigned paused one.
// Legacy serial grants and successor chains retain manifest order.
pub(super) fn independent_jobs(version: Option<u8>, assignments: impl Iterator<Item=SeriesAssignment>) -> bool {
    version == Some(1) && assignments.into_iter().all(|id| matches!(id, SeriesAssignment::Selected(Assignment::Exact(_))))
}

/// The caller supplies a return slot only for a versioned series of
/// independent, fixed assignments with another job still in the queue.
pub(super) fn unsigned_turn(
    selector: Assignment, selected: Hash64, peer: bool, guarded: bool, retained_parent: Option<Hash64>,
) -> bool {
    peer && guarded && retained_parent.is_none() && selector == Assignment::Exact(selected)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    assignment: SeriesAssignment,
    request: PathBuf,
    mine_request: PathBuf,
    panel_signers: Option<PathBuf>,
    #[serde(default)]
    shared_exec: bool,
    producer_rpc: Option<String>,
    panel_archive_provider: Option<std::net::SocketAddr>,
    role_inputs: Option<RoleInputs>,
}

impl Series {
    fn validate(&self, isolated_devnet: bool) -> CliResult {
        let max_assignments = if self.follow_on.is_some() { MAX_SERIES_JOBS } else { MAX_ASSIGNMENTS };
        if self.assignments.is_empty() || self.assignments.len() > max_assignments {
            return Err(error(format!("miner series requires one to {max_assignments} explicit job authorizations")));
        }
        if let Some(goal) = &self.follow_on {
            goal.funding_total(self.assignments.len())?;
        }
        let mut seen = HashSet::new();
        for (index,job) in self.assignments.iter().enumerate() {
            if let SeriesAssignment::Prior{successor_of_job}=job.assignment {
                if self.follow_on.is_none() || successor_of_job>=index {return Err(error("relative successor requires a bounded follow-on goal and a strictly earlier job"));}
            }
            if self.follow_on.is_some() {
                if job.shared_exec {return Err(error("follow-on uses independently authorized Individual jobs"));}
                job.role_inputs.as_ref().ok_or_else(||error("follow-on job omits its normal owner/Panel/PLAN6 funding prerequisites"))?.validate()?;
            }
            if let Some(endpoint) = &job.producer_rpc {
                if !job.shared_exec || endpoint.trim().is_empty() {
                    return Err(error("a producer RPC requires shared EXEC and a nonempty endpoint"));
                }
                if isolated_devnet && !crate::node::paid_devnet_rpc_is_loopback(endpoint) {
                    return Err(error("isolated paid Devnet requires a numeric loopback producer RPC"));
                }
            }
            if let Some(endpoint) = job.panel_archive_provider
                && (endpoint.port() == 0 || (isolated_devnet && !endpoint.ip().is_loopback()))
            {
                return Err(error("isolated PANEL archive upload requires numeric loopback and a nonzero port"));
            }
            if !seen.insert(job.assignment) {
                return Err(error("miner series repeats an assignment"));
            }
        }
        Ok(())
    }
}

fn archive_outcome(path: &Path, binding: &serde_json::Value) -> Result<Option<serde_json::Value>, crate::CliError> {
    let Some(saved) = signing_journal::read::<serde_json::Value>(path, 4096)? else { return Ok(None) };
    if saved.get("binding") != Some(binding) || !matches!(saved["outcome"].as_str(),
        Some("archive_delivered" | "archive_window_expired")) {
        return Err(error("recorded archive outcome differs from its signed Original or provider"));
    }
    Ok(Some(saved))
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveBinding {
    version: u8,
    genesis: Hash64,
    manifest: Hash64,
    assignment: Assignment,
    provider: std::net::SocketAddr,
    original_sha256: String,
}

struct ArchiveDelivery {
    miner: PathBuf,
    directory: PathBuf,
    binding: ArchiveBinding,
    // Only an expired, fixed assignment may enter the delivery queue
    // without a durable archive intent. It still needs selected evidence.
    recheck: Option<ExpiredRegistration>,
}

struct ExpiredRegistration {
    journal: PathBuf,
    pending: bool,
    slot: u64,
    shared: bool,
}

pub(super) fn recorded_job_expiry(
    directory: &Path, genesis: Hash64, manifest: Hash64, assignment: Assignment,
) -> Result<bool, crate::CliError> {
    recorded_expiry(&directory.join("expired.json"), &mining_expiry(genesis, manifest, assignment))
}

fn independent_archive(
    directory: &Path, genesis: Hash64, manifest: Hash64, assignment: Assignment, follow_on: bool,
) -> Result<Option<Hash64>, crate::CliError> {
    let Assignment::Exact(id) = assignment else { return Ok(None) };
    if follow_on { return Ok(None); }
    Ok(recorded_job_expiry(directory, genesis, manifest, assignment)?.then_some(id))
}

fn mining_expiry(genesis: Hash64, manifest: Hash64, assignment: Assignment) -> serde_json::Value {
    serde_json::json!({"version":1, "genesis":genesis, "manifest":manifest, "assignment":assignment,
        "outcome":"window_expired", "countsAsMissingCycle":true})
}

fn recorded_expiry(path: &Path, expected: &serde_json::Value) -> Result<bool, crate::CliError> {
    let Some(saved) = signing_journal::read::<serde_json::Value>(path, 4096)? else { return Ok(false) };
    if &saved != expected { return Err(error("expired miner authority changed")); }
    Ok(true)
}

impl ArchiveDelivery {
    fn intent_path(directory: &Path) -> PathBuf {
        directory.join("archive-pending.json")
    }

    async fn original_digest(directory: &Path) -> Result<String, crate::CliError> {
        let original = directory.join("original.json");
        tokio::task::spawn_blocking(move || {
            let bytes = signing_journal::read_bytes(&original, 64 << 20)?
                .ok_or_else(|| error("archive Original disappeared"))?;
            Ok(follow_on::sha(&bytes))
        }).await.map_err(error)?
    }

    fn retain(&self) -> CliResult {
        signing_journal::retain(&Self::intent_path(&self.directory), &self.binding, 4096)
    }

    fn record(
        directory: PathBuf, miner: PathBuf, genesis: Hash64, manifest: Hash64,
        assignment: Assignment, provider: std::net::SocketAddr, original_sha256: String,
    ) -> Result<Self, crate::CliError> {
        let delivery = Self {
            miner, directory, recheck: None,
            binding: ArchiveBinding { version: 1, genesis, manifest, assignment, provider, original_sha256 },
        };
        delivery.retain()?;
        Ok(delivery)
    }

    fn restore(
        directory: PathBuf, miner: PathBuf, genesis: Hash64, manifest: Hash64,
        assignment: Assignment, provider: std::net::SocketAddr,
    ) -> Result<Option<Self>, crate::CliError> {
        let Some(binding) = signing_journal::read::<ArchiveBinding>(&Self::intent_path(&directory), 4096)? else {
            return Ok(None);
        };
        if (binding.version, binding.genesis, binding.manifest, binding.assignment, binding.provider)
            != (1, genesis, manifest, assignment, provider)
        {
            return Err(error("recorded archive duty differs from the authorized miner job"));
        }
        Ok(Some(Self { miner, directory, binding, recheck: None }))
    }

    // Expiry prevents another mining attempt. A later reorg can still select the
    // signed group and make its separate, original archive duty observable.
    async fn recover(
        directory: &Path, miner: &Path, genesis: Hash64, manifest: Hash64, assignment: Assignment,
        provider: std::net::SocketAddr, pending: bool,
        selected: impl std::future::Future<Output = Result<Option<String>, crate::CliError>>,
    ) -> Result<Option<Self>, crate::CliError> {
        let expired = recorded_job_expiry(directory, genesis, manifest, assignment)?;
        let prior = if pending {
            Some(Self::restore(directory.to_owned(), miner.to_owned(), genesis, manifest, assignment, provider)?
                .ok_or_else(|| error("recorded archive duty disappeared"))?)
        } else { None };
        let selected = selected.await?;
        if recorded_job_expiry(directory, genesis, manifest, assignment)? != expired {
            return Err(error("mining expiry changed while recovering archive duty"));
        }
        if let Some(saved) = &prior { saved.check_retained()?; }
        let Some(digest) = selected else {
            if pending {
                println!("{}", serde_json::json!({"outcome":"archive_selection_pending","assignment":assignment,
                    "resumeCondition":"reconcile-same-selected-original","newSignatures":0}));
            }
            return Ok(None);
        };
        if let Some(saved) = prior {
            if saved.binding.original_sha256 != digest {
                return Err(error("selected archive differs from its retained Original digest"));
            }
            return Ok(Some(saved));
        }
        Self::record(directory.to_owned(), miner.to_owned(), genesis, manifest, assignment, provider, digest).map(Some)
    }

    // Never recreate a missing prior handoff from an RPC answer. The
    // archive can wait behind another transfer while the miner continues.
    fn check_retained(&self) -> CliResult {
        let saved = signing_journal::read::<ArchiveBinding>(&Self::intent_path(&self.directory), 4096)?;
        if saved.as_ref() != Some(&self.binding) {
            return Err(error("recorded archive duty changed or disappeared"));
        }
        Ok(())
    }

    async fn confirm_expired(
        &self, selected: impl std::future::Future<Output = Result<Option<String>, crate::CliError>>,
    ) -> Result<bool, crate::CliError> {
        let b = &self.binding;
        let pending = self.recheck.as_ref().is_some_and(|r| r.pending);
        if pending { self.check_retained()?; }
        let selected = selected.await?;
        if pending { self.check_retained()?; }
        if !recorded_job_expiry(&self.directory, b.genesis, b.manifest, b.assignment)? {
            return Err(error("expired archive lost its original mining outcome"));
        }
        let Some(digest) = selected else {
            println!("{}", serde_json::json!({"outcome":"archive_selection_pending","assignment":b.assignment,
                "resumeCondition":"reconcile-same-selected-original","newSignatures":0}));
            return Ok(false);
        };
        if digest != b.original_sha256 {
            return Err(error("reselected archive differs from the queued signed Original"));
        }
        if !pending { self.retain()?; }
        Ok(true)
    }

    async fn deliver(self, ctx: &Ctx, checkpoint: Option<PaidCheckpointPin>) -> CliResult {
        if let Some(recheck) = &self.recheck {
            let selected = selected_archive_original(ctx, &self.directory, self.binding.genesis, self.binding.assignment,
                recheck.slot, recheck.shared, |_| Ok(recheck.journal.clone()), checkpoint);
            if !self.confirm_expired(selected).await? { return Ok(()); }
        }
        self.check_retained()?;
        if Self::original_digest(&self.directory).await? != self.binding.original_sha256 {
            return Err(error("recorded archive duty differs from the signed Original bytes"));
        }
        let binding = serde_json::to_value(&self.binding).map_err(error)?;
        let receipt_path = self.directory.join("archive-delivery.json");
        // A previous selected receipt is history, not today's delivery. Keep
        // the original immutable outcome and one bounded signed proof. A
        // restored live window still needs a fresh provider confirmation.
        let saved = archive_outcome(&receipt_path, &binding)?;
        let proof_path = self.directory.join("archive-first-ack-v1.json");
        let prior = signing_journal::read(&proof_path, 48 << 10)?;
        let original = self.directory.join("original.json");
        let outcome =
            match super::panel_archive::upload(ctx, self.binding.provider, &self.miner, &original,
                &self.binding.original_sha256, checkpoint, prior.as_ref()).await {
                Ok(proof) => {
                    if prior.is_none() {
                        signing_journal::retain(&proof_path, &proof, 48 << 10)?;
                    }
                    "archive_delivered"
                }
                Err(why) if why.code == crate::exit::PAID_WINDOW_EXPIRED => "archive_window_expired",
                Err(why) => return Err(why),
            };
        let receipt = serde_json::json!({"binding":binding, "outcome":outcome});
        if saved.is_none() {
            signing_journal::retain(&receipt_path, &receipt, 4096)?;
        }
        println!("{}", receipt);
        Ok(())
    }
}

/// A process can stop after Original submission and before recording the
/// archive handoff. Authenticate it without driving or signing any miner job.
async fn selected_archive_original(
    ctx: &Ctx, directory: &Path, genesis: Hash64, selector: Assignment, slot: u64, shared: bool,
    journal_path: impl Fn(Hash64) -> Result<PathBuf, crate::CliError>, checkpoint: Option<PaidCheckpointPin>,
) -> Result<Option<String>, crate::CliError> {
    use kaspa_consensus_core::{
        hashing::tx::hash, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier}, tx::Transaction,
    };
    let output = directory.join("original.json");
    let bytes = signing_journal::read_bytes(&output, 64 << 20)?
        .ok_or_else(|| error("missing archive Original"))?;
    let stage: super::SignedStage = serde_json::from_slice(&bytes).map_err(error)?;
    let native = stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let job = Moe2AwardReference::from_transactions(&native).map_err(|why| error(why.reason()))?;
    let node = crate::wallet::connect(ctx).await?;
    let session = node.client.read_session();
    super::check_paid_profile(&node).await?;
    if stage.genesis != genesis || node.params.genesis.hash != genesis || job.slot != slot {
        return Err(error("saved archive Original differs from the series genesis or slot"));
    }
    let anchor = match checkpoint { Some(pin) => Some(pin.open(&node).await?), None => None };
    let registration = directory.join("registration.json");
    let tip = super::worker_sink(&node).await?;
    let before = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip).await.map_err(error)?;
    let (view, header) = super::selected_carriage(&node, tip).await?;
    if before.selected_daa().is_some_and(|daa| daa != header.daa_score) {
        return Err(error("archive recovery publication differs from the selected header"));
    }
    if let Some(anchor) = anchor { anchor.check(&node).await?; }
    // A negative observation must pass the same closing checks as a
    // selected Original, including when the assignment was detached.
    let check_publication = || super::panel_archive::confirm_selection(&node, &session, &before, &view, anchor);
    // Reopening an Original must never pin a replacement cohort after
    // reorg. Read only the successor authorized by the original worker.
    let Some((block, _)) = view.state.qf1_original_receipt(job.claim) else {
        check_publication().await?;
        return Ok(None);
    };
    let pin = JobGuard::recorded_assignment(directory, genesis)?;
    let (assignment, selected) =
        award_receipts::retained_assignment(&view.state, genesis, selector, &registration, pin.as_ref())?;
    if !selected {
        check_publication().await?;
        return Ok(None);
    }
    let (receipt, certificate) = view.state.read_certified_exec(view.parent, job.close).map_err(error)?;
    if receipt.preparation_for(job.close).and_then(|block| view.state.tb1_common_preparation_assignment(block)) != Some(assignment) {
        return Err(error("selected archive Original differs from its authorized assignment"));
    }
    let journal = journal_path(assignment)?;
    let registration_stage = registration_resume::restore(&journal, &registration)?
        .ok_or_else(|| error("saved archive Original lacks its signed registration"))?;
    let signed = registration_stage.transactions.into_iter().map(Transaction::try_from)
        .collect::<Result<Vec<_>, _>>().map_err(error)?;
    let mut closes = signed.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let close = closes.next().ok_or_else(|| error("missing signed archive EXEC registration"))?;
    if closes.next().is_some() || registration_stage.genesis != genesis
        || registration_stage.pinned_block != receipt.selected_parent()
    {
        return Err(error("saved archive registration differs from the selected EXEC"));
    }
    let attempt = registration_resume::CertifiedAttempt::recorded(&registration, genesis, hash(close), job.slot)?
        .ok_or_else(|| error("saved archive Original lacks its certified miner attempt"))?;
    if (attempt.close, attempt.certificate) != (job.close, certificate.certificate()) {
        return Err(error("saved archive Original differs from the certified miner attempt"));
    }
    let limit = node.params.max_block_mass as usize;
    let proposed = ExecCloseCarrier::decode(&close.payload, usize::from(u16::MAX), limit)
        .map_err(|e| error(format!("invalid saved archive registration: {e:?}")))?;
    attempt.require_pair(&registration, registration_resume::slot_attempt_id(&proposed, job.slot)?)?;
    let selected = super::qf1_source_body(&node, &view.state, job.close).await?;
    if shared {
        let carrier = ExecCloseCarrier::from_block(&selected, usize::from(u16::MAX), limit)
            .map_err(|e| error(format!("invalid shared archive close: {e:?}")))?;
        if !carrier.contains_signed_slot(&proposed, job.slot) {
            return Err(error("selected shared EXEC lacks the signed archive slot"));
        }
    } else if receipt.freeze_id != proposed.closure.commitment(registration_stage.pinned_block)
        || !super::contains_signed_group(&selected.transactions, &signed) {
        return Err(error("selected EXEC differs from the signed archive registration"));
    }
    ExecCloseCarrier::read_accepted_registration(&selected, &receipt, job.slot)
        .map_err(|e| error(format!("unaccepted archive registration: {e:?}")))?;
    let original = super::qf1_source_body(&node, &view.state, block).await?;
    if !view.state.qf1_panel_intake_slot_matches(job.close, job.slot, job.claim, block)
        || !super::contains_signed_group(&original.transactions, &native)
        || Moe2AwardReference::from_transactions(original.transactions.iter()).ok() != Some(job)
    {
        return Err(error("selected archive receipt differs from the signed Original group"));
    }
    // EXEC may have extended the branch while we read the two bodies.
    // Recheck selection of the exact committed state, not tip equality.
    check_publication().await?;
    Ok(Some(follow_on::sha(&bytes)))
}

async fn with_archive_deliveries<Mine, Mining, Deliver, Delivery, Observation>(
    jobs: usize,
    mine: Mine,
    mut deliver: Deliver,
    mut observe_target: impl FnMut() -> Observation,
) -> CliResult
where
    Mine: FnOnce(tokio::sync::mpsc::Sender<ArchiveDelivery>) -> Mining,
    Mining: std::future::Future<Output = CliResult>,
    Deliver: FnMut(ArchiveDelivery) -> Delivery + Send + 'static,
    Delivery: std::future::Future<Output = CliResult> + 'static,
    Observation: std::future::Future<Output = CliResult>,
{
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<ArchiveDelivery>(jobs);
    // The CLI's current-thread runtime can be blocked by synchronous inference.
    // Keep transfer progress independent of synchronous inference. A slow
    // provider may occupy one transfer, while another serves the next job.
    let archive = tokio::task::spawn_blocking(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(error)?;
        let tasks = tokio::task::LocalSet::new();
        tasks.block_on(&runtime, async move {
            const MAX_ACTIVE_PROVIDERS: usize = 2;
            let mut pending = std::collections::VecDeque::<ArchiveDelivery>::new();
            // A failed task cannot return its provider. Keep ownership here
            // until join so a panic releases only that transfer's slot.
            let mut active = std::collections::HashMap::<tokio::task::Id, (std::net::SocketAddr, PathBuf)>::new();
            let mut transfers = tokio::task::JoinSet::new();
            let mut input_open = true;
            let mut result = Ok(());
            loop {
                while active.len() < MAX_ACTIVE_PROVIDERS {
                    let Some(index) = pending.iter().position(|job| {
                        !active.values().any(|(provider, _)| *provider == job.binding.provider)
                    }) else { break };
                    let job = pending.remove(index).expect("queued archive index");
                    let provider = job.binding.provider;
                    let directory = job.directory.clone();
                    let task = transfers.spawn_local(deliver(job));
                    active.insert(task.id(), (provider, directory));
                }
                if !input_open && transfers.is_empty() {
                    break;
                }
                tokio::select! {
                    next = receiver.recv(), if input_open => match next {
                        Some(job) => pending.push_back(job),
                        None => input_open = false,
                    },
                    Some(completed) = transfers.join_next_with_id(), if !transfers.is_empty() => {
                        let (id, outcome) = match completed {
                            Ok(joined) => joined,
                            Err(why) => (why.id(), Err(error(why))),
                        };
                        let (_, directory) = active.remove(&id).ok_or_else(|| error("missing PANEL archive task binding"))?;
                        if let Err(why) = outcome {
                            eprintln!("PANEL archive delivery failed for {}: {}", directory.display(), why.msg);
                            result = result.and(Err(why));
                        }
                    }
                }
            }
            result
        })
    });
    let mining = Box::pin(mine(sender)).await;
    // The finite authorizations must be exhausted before observing the
    // target. A slow or failed provider must not suppress that observation.
    // The archive runtime keeps draining, and every duty still counts.
    let concurrent = mining.is_ok() && !archive.is_finished();
    let observation = if mining.is_ok() { observe_target().await } else { Ok(()) };
    let archived = archive.await.map_err(error)?;
    mining.and(archived).and(observation)?;
    // The selected branch can change while the final delivery is pending.
    // Keep the original post-drain check before returning success.
    if concurrent { observe_target().await?; }
    Ok(())
}

fn reserve_job_inputs(
    series: &mut HashSet<TransactionOutpoint>, job: HashSet<TransactionOutpoint>,
) -> Result<Vec<TransactionOutpoint>, crate::CliError> {
    if !series.is_disjoint(&job) { return Err(error("finite series reuses a funding input across jobs")); }
    let mut points: Vec<_> = job.into_iter().collect();
    points.sort_by_key(|p| (p.transaction_id, p.index));
    series.extend(points.iter().copied());
    Ok(points)
}

#[path = "series_award_receipts.rs"]
mod award_receipts;
pub(super) mod selected_miss;

/// Use the same local authority check in the running miner and in the
/// read-only reward inspection. A standalone miner has no series sidecar.
pub(super) fn registration_binding(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, genesis: Hash64,
    selector: Assignment, registration: &Path, guarded: bool,
) -> Result<(Hash64, bool), crate::CliError> {
    let pin = if guarded {
        let directory = registration.parent().ok_or_else(|| error("registration lacks a series directory"))?;
        JobGuard::recorded_assignment(directory, genesis)?
    } else { None };
    award_receipts::retained_assignment(state, genesis, selector, registration, pin.as_ref())
}

/// Read the same successor record as Assignment::resolve without creating it.
/// Every retained pin, including a job with no Original, is checked before it
/// can be used as the predecessor of another job.
fn checked_assignment(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, genesis: Hash64,
    selector: Assignment, registration: &Path, pin: Option<&AssignmentPin>,
) -> Result<Hash64, crate::CliError> {
    let (assignment, selected) = award_receipts::retained_assignment(state, genesis, selector, registration, pin)?;
    if !selected { return Err(error("retained assignment is not on the selected branch")); }
    Ok(assignment)
}

fn check_assignment_pin(pin: &AssignmentPin, assignment: Hash64, authority: Option<Hash64>) -> CliResult {
    if pin.assignment != assignment || Some(pin.authority) != authority {
        return Err(error("retained job pin differs from selected assignment or authority"));
    }
    Ok(())
}

fn job_binding(
    assignment: SeriesAssignment, miner: &Path, inputs: &MinerInputs, provider: Option<std::net::SocketAddr>,
) -> Result<serde_json::Value, crate::CliError> {
    Ok(serde_json::json!({
        "assignment": assignment, "minerPath": miner, "provider": provider,
        "registration": signing_journal::digest(&inputs.registration_bytes)?,
        "miner": signing_journal::digest(&inputs.miner_bytes)?,
        "signers": inputs.signer_bytes.as_ref().map(signing_journal::digest).transpose()?
    }))
}

/// Never repair permissions on an existing job. Create new directories with
/// no group/other access even when the launcher's umask would allow it.
fn prepare_job_directory(path: &Path) -> CliResult {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {
            // An unusually restrictive mask can remove owner bits as well.
            let meta = path.symlink_metadata().map_err(error)?;
            if !meta.is_dir() { return Err(error("new miner job directory was replaced")); }
            if meta.permissions().mode() & 0o777 != 0o700 {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(error)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(error(e)),
    }
    follower::directory_id(path)?;
    Ok(())
}

fn require_manifest_pin(bytes: &[u8], pin: Option<&str>) -> CliResult {
    if pin.is_some_and(|expected| !expected.eq_ignore_ascii_case(&follow_on::sha(bytes))) {
        return Err(error("paid manifest differs from the reviewed SHA-256"));
    }
    Ok(())
}

fn target_binding(manifest_sha256: &str, genesis: Hash64, target: Option<&Target>) -> Result<serde_json::Value, crate::CliError> {
    Ok(serde_json::json!({"manifestSha256":manifest_sha256,"genesis":genesis,
        "target":target.map(Target::identity),"workingDirectory":std::env::current_dir().map_err(error)?}))
}

pub(crate) async fn run(
    ctx: &Ctx, manifest: &Path, manifest_sha256: Option<&str>, after_selected_final: bool, outbox: &Path, inspect_authority: bool, inspect_rewards: bool, expected_reward_peer: Option<&str>,
    compare_reward_peer: &[String], service_recipient: Option<Hash64>, service_successor: &[String], quote_only: bool,
    checkpoint: Option<PaidCheckpointPin>,
) -> CliResult {
    let bytes = misaka_cli::paid_hex64::read(manifest, 4 << 20).map_err(error)?;
    require_manifest_pin(&bytes, manifest_sha256)?;
    let series: Series = serde_json::from_slice(&bytes).map_err(error)?;
    series.validate(ctx.paid_devnet.is_some())?;
    if quote_only && (inspect_authority || inspect_rewards) {return Err(error("unsigned quote is separate from key-authority and reward inspection"));}
    let base = manifest.parent().unwrap_or(Path::new("."));
    if !inspect_rewards && (service_recipient.is_some() || !service_successor.is_empty()) {
        return Err(error("service income is available only during read-only reward inspection"));
    }
    if !compare_reward_peer.is_empty() && (!inspect_rewards || manifest_sha256.is_none()) {
        return Err(error("three-peer comparison requires a pinned read-only reward inspection"));
    }
    if inspect_rewards {
        let checkpoint = checkpoint.ok_or_else(|| error("reward review requires an authorized checkpoint"))?;
        return award_receipts::inspect(ctx, &series, manifest, signing_journal::digest(&bytes)?, &follow_on::sha(&bytes),
            outbox, checkpoint, expected_reward_peer, compare_reward_peer, service_recipient, service_successor).await;
    }
    let root = outbox.canonicalize().map_err(error)?;
    let allocation_target = series.assignments.iter().find_map(|job| match job.assignment {
        SeriesAssignment::Selected(Assignment::Eligible { accepted, .. }) => Some(accepted),
        _ => None,
    });
    if allocation_target.is_some() && !after_selected_final {
        return Err(error("allocation-dependent mining requires an ordered series"));
    }
    let previous = if after_selected_final {
        manifest_sha256.ok_or_else(|| error("ordered series needs the reviewed manifest digest"))?;
        Some(selected_final::sequence(&series, &root)?)
    } else {
        None
    };
    if series.assignments.iter().any(|job| matches!(job.assignment, SeriesAssignment::Prior { .. })) {
        follower::directory_id(&root)?;
    }
    // Reject insecure retained jobs before archive recovery, authority
    // inspection or a signature for an earlier job. No creation in preflight.
    for job in &series.assignments {
        let directory = root.join(job.assignment.directory_name());
        match directory.symlink_metadata() {
            Ok(_) => { follower::directory_id(&directory)?; }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(error(e)),
        }
    }
    let funding_limit = series.follow_on.as_ref().map(|goal| goal.funding_total(series.assignments.len())).transpose()?.flatten();
    let target=series.follow_on.as_ref().map(|goal|Target::load(base,&root,series.genesis,goal)).transpose()?;
    let binding = target_binding(&follow_on::sha(&bytes), series.genesis, target.as_deref())?;
    if !quote_only && !inspect_authority && target.is_some() {
        super::signing_journal::retain(&root.join(".follow-on-series.json"),&binding,16<<10)?;
    }
    let manifest_digest = signing_journal::digest(&bytes)?;
    let mut panel_grants = panel_funding::Inventory::default();
    let mut pending = Vec::new();
    let mut unique_inputs=HashSet::new();
    let mut quoted_funding=Vec::new();
    let mut role_funding_files=Vec::new();
    let mut collateral=HashSet::new();
    let mut originals=Vec::new();
    let mut capacity_jobs=Vec::new();
    for (index,job) in series.assignments.into_iter().enumerate() {
        let miner = base.join(&job.mine_request);
        let request=base.join(&job.request);
        let signers = job.panel_signers.as_ref().map(|path| base.join(path));
        let mut inputs = MinerInputs::load(&request, &miner, signers.as_deref())?;
        if allocation_target.is_some_and(|accepted| inputs.intent.accepted_model_decision() != accepted) {
            return Err(error("both ordered Jobs must use the same approved model decision"));
        }
        if job.shared_exec && signers.is_some() {
            return Err(error("PANEL payee directions for a shared EXEC belong to the producer"));
        }
        inputs.route = match job.producer_rpc {
            Some(endpoint) => super::ExecDraftRoute::Producer(endpoint),
            None if job.shared_exec => super::ExecDraftRoute::ConnectedNode,
            None => super::ExecDraftRoute::Individual,
        };
        panel_grants.reserve(index, inputs.signers.as_deref_mut())?;
        if (quote_only || inspect_authority) && inputs.signers.is_some() {
            panel_funding::check_retained(&root.join(job.assignment.directory_name()), series.genesis, job.assignment, &miner, &inputs)?;
        }
        if target.is_some() && let Some(role)=&job.role_inputs {
            collateral.extend(inputs.signers.iter().flatten().map(|signer| signer.bond));
            collateral.extend(inputs.miner.protected_bonds().map_err(error)?);
            collateral.extend(role.dealer_bonds);
            originals.push(root.join(job.assignment.directory_name()).join("original.json"));
            role_funding_files.extend(role.funding_files(base).into_iter().map(|path|(index,path)));
        }
        if target.is_some() || quote_only {
            capacity_jobs.push(follow_on::CapacityJob::new(job.assignment,root.join(job.assignment.directory_name()),
                request.clone(),miner.clone(),signers.clone(),&inputs)?);
        }
        let guard=match (&target,job.role_inputs) {
            (Some(target),Some(role))=>Some(JobGuard::new(target.clone(),index,base,&root.join(job.assignment.directory_name()),
                role,&request,&miner,signers.as_deref(),&inputs)?),
            _=>None,
        };
        if target.is_some() || quote_only {
            let fees=follow_on::public_fees(&inputs)?;
            follow_on::reserve_public_inputs(fees.iter().map(|(_,fee)|fee),
                follow_on::supplier_response_inputs(&inputs)?,&mut unique_inputs)?;
            if quote_only {
                quoted_funding.push(fees.iter().map(|(p,f)|follow_on::fee_description(p,f)).collect::<Vec<_>>());
            }
        }
        pending.push((job.assignment, miner, inputs, job.panel_archive_provider,guard));
    }
    // Reject replaced grants before opening any payer key. The writer
    // repeats this comparison under the outbox lease before signing.
    panel_grants.check(&root, manifest_digest, false)?;
    if quote_only {
        panel_grants.check_bonds(&unique_inputs)?;
        // A later job can spend an earlier job's producer/supplier bond, or
        // vice versa. Compare only after collecting the complete series.
        for (_,_,inputs,_,_) in &pending {
            inputs.miner.check_protected_bonds(&unique_inputs).map_err(error)?;
        }
    }
    let series_funding=target.as_ref().map(|_|follow_on::SeriesFunding::new(unique_inputs,role_funding_files,collateral,originals));
    if let Some(funding)=&series_funding {
        // During normal execution, restore signed duties before checking future
        // jobs' mutable public prerequisites. The fresh guard checks the same inventory.
        if quote_only || inspect_authority {funding.check()?;}
        for (_,_,_,_,guard) in &mut pending {
            if let Some(guard)=guard {guard.bind_series_funding(funding.clone());}
        }
    }
    let mut capacity_jobs=Some(capacity_jobs);
    let series_capacity=target.as_ref().map(|_|follow_on::SeriesCapacity::new(series.genesis,manifest_digest,capacity_jobs.take().unwrap_or_default()));
    if let Some(capacity)=&series_capacity {
        for (_,_,_,_,guard) in &mut pending {
            if let Some(guard)=guard { guard.bind_series_capacity(capacity.clone()); }
        }
    }
    if quote_only {
        let node=crate::wallet::connect(ctx).await?;
        let session = node.client.read_session();
        super::check_paid_profile(&node).await?;
        let import = misaka_palw_sdk::resident_job::checked_import(&node.client, &node.params).await.map_err(error)?;
        if node.params.genesis.hash!=series.genesis {return Err(error("series quote genesis differs"));}
        let anchor=match checkpoint {Some(pin)=>Some(pin.open(&node).await?),None=>None};
        let tip=super::worker_sink(&node).await?;
        let publication = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip)
            .await.map_err(error)?;
        let (view,head)=super::selected_carriage(&node,tip).await?;
        let series_capacity=series_capacity.or_else(|| node.params.isolated_gc2_profile_at(head.daa_score)
            .filter(|profile|profile.manifest().version==2)
            .map(|_|follow_on::SeriesCapacity::new(series.genesis,manifest_digest,capacity_jobs.take().unwrap_or_default())));
        let mut ordinary=series_capacity.is_none().then(super::ordinary_capacity::Review::new);
        let mut jobs=Vec::new();let mut prior=Vec::new();
        for (index,(selector,miner,inputs,_,guard)) in pending.iter().enumerate() {
            let directory=root.join(selector.directory_name());
            let retained=JobGuard::recorded_assignment(&directory,series.genesis)?;
            let (resolved, detached) = match selector.quote_assignment(
                &view.state, &node.params, index, &prior, &directory, retained.as_ref(),
            )? {
                QuotedAssignment::Current(id) => (id, None),
                QuotedAssignment::Detached(id) => (None, Some(id)),
            };
            let prerequisites=match guard {
                Some(g) if detached.is_none()=>g.prerequisites(&node,&view,&head,resolved,false).await?.1,
                _=>serde_json::Value::Null,
            };
            let signed = registration_resume::sealed_job(&directory, series.genesis, resolved.or(detached), miner,
                inputs, inputs.route.shared())?;
            let registration_quote=if let Some(id) = detached {
                serde_json::json!({"status":if signed {"retained-registration-requires-normal-resume"} else {"awaiting-selected-allocation"},
                    "retainedAssignment":id,"reason":"assignment-detached","resumeCondition":"reselect-recorded-successor",
                    "freshSignatureAllowed":false})
            } else if signed {
                serde_json::json!({"status":"retained-registration-requires-normal-resume","freshSignatureAllowed":false})
            } else {follow_on::registration_quote(&node,&view,&head,resolved,inputs).await?};
            if let Some(review)=&mut ordinary {review.observe(&node,&view,&head,inputs,&registration_quote).await?;}
            jobs.push(serde_json::json!({"job":index,"assignment":selector,"selectedAssignment":resolved,
                "retainedAssignment":retained.as_ref().map(|pin|pin.assignment),"prerequisites":prerequisites,"slot":inputs.intent.slot(),
                "funding":quoted_funding[index],"deadlineExclusiveDaa":inputs.intent.deadline(),
                "registrationQuote":registration_quote}));
            prior.push(retained.filter(|_| detached.is_none()));
        }
        let capacity=match series_capacity {
            Some(capacity)=>{
                let report = capacity.evaluate(&node,&view,&head,None).await?.report;
                super::ordinary_capacity::check_reopened_quotes(&jobs, &report)?;
                report
            },
            None=>ordinary.ok_or_else(||error("missing ordinary series capacity inspection"))?.finish(&node,&view,&head)?,
        };
        let target = match target {
            Some(t) => Some(award_receipts::observe_target(&node, &view, &t, base, &root, &binding).await.map_err(error)?),
            None => None,
        };
        if let Some(anchor)=anchor {anchor.check(&node).await?;}
        let independent_inputs=match (&series_funding, &series.follow_on) {
            (Some(funding),Some(goal)) if view.state.moe3_deferred_custody_view(goal.claim).map_err(error)?.is_some() => {
                Some(funding.independent(&view.state,goal.claim)?.len())
            }
            (Some(funding),_)=>{funding.check()?;None}
            _=>None,
        };
        // Panel-direction grants are read from separate files. Do not return
        // a quote if those public inputs changed during the RPC reads.
        for ((_,_,inputs,_,_),expected) in pending.iter().zip(&quoted_funding) {
            let current=follow_on::public_fees(inputs)?;
            if current.iter().map(|(p,f)|follow_on::fee_description(p,f)).ne(expected.iter().cloned()) {
                return Err(error("public fee authorization changed during finite-series quote"));
            }
        }
        // Inputs for later jobs and their capacity review may involve
        // remote I/O. The sink alone misses a changed side parent or a
        // withdrawn close at the same DAA.
        let observed = super::worker_view(&node).await?;
        for (job, (_, _, inputs, _, _)) in jobs.iter().zip(&pending) {
            let quote = &job["registrationQuote"];
            if quote["status"] == "native-unsigned-admission-quote" {
                let current = super::exec_candidate(&node, &head, inputs.intent.close_fee(), &observed).await?;
                if current.is_none_or(|candidate| candidate.observation(&observed) != quote["candidateObservation"]) {
                    return Err(error("EXEC candidate changed during finite-series quote; refresh the series"));
                }
            }
        }
        let after = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip)
            .await.map_err(error)?;
        publication.check_again(&after, head.daa_score, node.virtual_daa).map_err(error)?;
        if publication.import_epoch() != import
            || misaka_palw_sdk::resident_job::checked_import(&node.client, &node.params).await.map_err(error)? != import
            || super::worker_sink(&node).await? != tip
            || misaka_cli::paid_hex64::read(manifest, 4 << 20).map_err(error)? != bytes
            || !node.client.same_read_session(&session)
        {
            return Err(error("selected tip, publication, connection or authorization changed during finite-series quote"));
        }
        println!("{}",serde_json::json!({"outcome":"finite_series_unsigned_preflight","candidateObservationVersion":1,"genesis":series.genesis,
            "sink":tip,"stateParent":view.parent,"stateParentDaa":view.parent_daa,"manifest":binding,
            "importEpoch":import.map(|n|n.to_string()),"virtualGeneration":publication.virtual_generation().map(|n|n.to_string()),
            "target":target,"inputsOutsideTargetCustodyAndBonds":independent_inputs,
            "walletAvailability":"requires-fresh-pre-sign-review","fundingLimitSompi":funding_limit,"jobs":jobs,"capacity":capacity,"privateKeyReads":0,"signatures":0,"submitted":false}));
        return Ok(());
    }
    // Reserve all named fee inputs as one finite authority before any job can
    // sign. A duplicate in a later job must fail before the first job starts.
    let mut all_sources = HashSet::new();
    let mut jobs = Vec::new();
    for (assignment, _, inputs, _, _) in &pending {
        let mut spent = HashSet::new();
        let owner = inputs.intent.inspect_funding(&mut spent).map_err(error)?;
        for signer in inputs.signers.iter().flatten() { signer.inspect_funding(&mut spent)?; }
        let producer = inputs.miner.inspect_funding(owner, &mut spent).map_err(error)?;
        let opening = super::checked_miner_job(&inputs.intent, &inputs.miner)?;
        let points = reserve_job_inputs(&mut all_sources, spent)?;
        if inspect_authority {
            #[cfg(feature = "paid-devnet")]
            let eligible_replay_actors = ctx.paid_devnet.as_ref().map(|params| -> Result<Vec<Hash64>, crate::CliError> {
                if params.genesis.hash != series.genesis { return Err(error("miner series differs from the configured genesis")); }
                let manifest = params.paid_devnet_manifest().ok_or_else(|| error("missing paid genesis manifest"))?;
                Ok(manifest.panel().candidates.into_iter().map(|(actor, _)| actor)
                    .filter(|actor| *actor != owner && *actor != producer).collect())
            }).transpose()?;
            #[cfg(not(feature = "paid-devnet"))]
            let eligible_replay_actors: Option<Vec<Hash64>> = None;
            let job = serde_json::json!({"assignment":assignment,"slot":inputs.miner.slot(),"fundingInputs":points,
                "jobOpening":opening,"executorActor":owner,"producerActor":producer,"eligibleReplayActors":eligible_replay_actors});
            jobs.push(job);
        }
    }
    panel_grants.check_bonds(&all_sources)?;
    for (_, _, inputs, _, _) in &pending {
        inputs.miner.check_protected_bonds(&all_sources).map_err(error)?;
    }
    if inspect_authority {
        println!("{}", serde_json::json!({"genesis":series.genesis,"authorizedJobs":pending.len(),"jobs":jobs}));
        return Ok(());
    }
    let lease = fs::File::open(&root).map_err(error)?;
    misaka_palw_remote::monetary_material::try_exclusive_lease(&lease)
        .map_err(|why| error(format!("another miner series owns this outbox: {why}")))?;
    for (selector, miner, inputs, _, _) in &pending {
        panel_funding::check_retained(&root.join(selector.directory_name()), series.genesis, *selector, miner, inputs)?;
    }
    let bindings = pending.iter().map(|(assignment, miner, inputs, provider, _)| {
        job_binding(*assignment, miner, inputs, *provider)
    }).collect::<Result<Vec<_>, crate::CliError>>()?;
    let mut authority = serde_json::json!({"version":1, "genesis":series.genesis,
            "manifest":manifest_digest, "jobs":bindings, "cwd":std::env::current_dir().map_err(error)?});
    if after_selected_final {
        authority["afterSelectedFinal"] = serde_json::json!(true);
    }
    signing_journal::retain(&root.join("miner-series-authority.json"), &authority, 1 << 20)?;
    let previous = previous.map(|job| (job, pending[0].2.miner.slot()));
    panel_grants.check(&root, manifest_digest, true)?;
    let has_target = target.is_some();
    let independent = independent_jobs(series.follow_on.as_ref().and_then(|goal| goal.pipeline_version),
        pending.iter().map(|row| row.0));
    let archive_ctx = Ctx::clone(ctx);
    with_archive_deliveries(pending.len(), |archives| async move {
        // Resolve durable archive duties before resuming the serial Miner
        // loop, so an older registration wait cannot prevent their recovery.
        let mut recovered = HashSet::new();
        let mut recorded_prior = Vec::with_capacity(pending.len());
        let mut expired_at_start = HashSet::new();
        let mut resolved = HashSet::new();
        for (index, (selector, miner, inputs, provider, _)) in pending.iter().enumerate() {
            let dir = root.join(selector.directory_name());
            let recorded = ArchiveDelivery::intent_path(&dir).try_exists().map_err(error)?;
            // Resolve retained outcomes before the expiry skip, archive
            // queue and follow-on funding review. Never reopen a signer.
            let visible = recorded || dir.join("registration.json").try_exists().map_err(error)?
                || dir.join("original.json").try_exists().map_err(error)?
                || dir.join("original.json.miss.json").try_exists().map_err(error)?;
            // A crash can hide both registration and result links before
            // an earlier sibling monopolizes the serial worker. Recover every
            // locally identifiable job under the lease before the first poll.
            let expiry = dir.join("expired.json").try_exists().map_err(error)?;
            if expiry {
                let assignment = selector.resolve(index, &recorded_prior)?;
                let expired = recorded_job_expiry(&dir, series.genesis, manifest_digest, assignment)?;
                if expired { expired_at_start.insert(index); }
            }
            let pin = JobGuard::recorded_assignment(&dir, series.genesis)?;
            if let Some(assignment) = selector.retained_selector(index, &recorded_prior, series.genesis,
                &dir.join("registration.json"), visible || pin.is_some())? {
                recovery::recover(&dir, series.genesis, assignment, miner, inputs, visible)?;
            }
            if recorded || (provider.is_some() && dir.join("original.json").try_exists().map_err(error)?) {
                let provider = provider.ok_or_else(|| error("recorded archive duty has no authorized provider"))?;
                let assignment = selector.resolve(index, &recorded_prior)?;
                let shared = inputs.route.shared();
                let slot = inputs.miner.slot();
                let journal = |id| registration_resume::journal_path(&dir.join("registration.json"), series.genesis, id, miner,
                    &inputs.registration_bytes, &inputs.miner_bytes, inputs.signer_bytes.as_deref(), shared);
                // An expired job can never mine again. Checking whether its
                // Original reappeared is an independent archive duty. Use the
                // existing per-provider slots, without another miner or signer.
                if let Some(id) = independent_archive(&dir, series.genesis, manifest_digest, assignment, has_target)? {
                    let original_sha256 = ArchiveDelivery::original_digest(&dir).await?;
                    let delivery = ArchiveDelivery {
                        directory: dir.clone(), miner: miner.clone(),
                        binding: ArchiveBinding { version: 1, genesis: series.genesis, manifest: manifest_digest,
                            assignment, provider, original_sha256 },
                        recheck: Some(ExpiredRegistration { journal: journal(id)?, pending: recorded, slot, shared }),
                    };
                    if recorded { delivery.check_retained()?; }
                    if !resolved.insert(id) { return Err(error("duplicate expired archive assignment")); }
                    archives.try_send(delivery).map_err(error)?;
                } else {
                    let selected = selected_archive_original(ctx, &dir, series.genesis, assignment, slot, shared, journal, checkpoint);
                    if let Some(delivery) = ArchiveDelivery::recover(
                        &dir, miner, series.genesis, manifest_digest, assignment, provider, recorded, selected,
                    ).await? {
                        archives.try_send(delivery).map_err(error)?;
                        recovered.insert(index);
                    }
                }
            }
            recorded_prior.push(pin);
        }
        let mut prior=Vec::new();
        // A signed duty can have a short remaining window, especially after
        // restart. Poll retained registrations first, without admitting a new
        // spend while another signed packet is awaiting reconciliation.
        let mut signed = Vec::new();
        let mut intake = Vec::new();
        for (index, row) in pending.into_iter().enumerate() {
            if independent {
                let (selector, miner, inputs, _, _) = &row;
                let SeriesAssignment::Selected(Assignment::Exact(id)) = *selector else {
                    return Err(error("independent job lacks an exact assignment"));
                };
                let dir = root.join(selector.directory_name());
                let registration = dir.join("registration.json");
                if !recorded_expiry(&dir.join("expired.json"), &mining_expiry(series.genesis, manifest_digest, Assignment::Exact(id)))? {
                    let journal = registration_resume::journal_path(&registration, series.genesis, id, miner,
                        &inputs.registration_bytes, &inputs.miner_bytes, inputs.signer_bytes.as_deref(), inputs.route.shared())?;
                    if let Some(turn) = registration_resume::SignedTurn::open(journal, &registration)? {
                        if !resolved.insert(id) { return Err(error("duplicate signed series assignment")); }
                        signed.push((index, row, Some(turn)));
                        continue;
                    }
                }
            }
            intake.push((index, row, None));
        }
        let mut queue = turns::Turns::new(signed);
        let mut intake = Some(intake);
        loop {
            if !queue.has_peer() {
                let Some(items) = intake.take() else { break };
                queue = turns::Turns::new(items);
            }
            let Some((index,(selector, miner, inputs, provider,guard),mut signed_turn)) = queue.next().await else { break };
            let dir = root.join(selector.directory_name());
            prepare_job_directory(&dir)?;
            fs::File::open(&root).and_then(|parent| parent.sync_all()).map_err(error)?;
            let output = dir.join("original.json");
            let assignment=match selector.resolve(index,&prior) {
                Ok(assignment)=>assignment,
                Err(e) if has_target => {
                    super::check_new_miner_output(&dir.join("registration.json"))?;
                    registration_resume::check_empty_outcome(&output)?;
                    println!("{}",serde_json::json!({"outcome":"follow_on_prerequisite_unavailable","job":index,
                        "reason":e.msg,"assignment":selector,"newSignatures":0}));
                    prior.push(None);continue;
                }
                Err(e)=>return Err(e),
            };
            let failure_path = dir.join("expired.json");
            let expected_failure = mining_expiry(series.genesis, manifest_digest, assignment);
            if recorded_expiry(&failure_path, &expected_failure)? {
                println!("{}", expected_failure);
                prior.push(JobGuard::recorded_assignment(&dir, series.genesis)?);
                continue;
            }
            if expired_at_start.contains(&index) {
                return Err(error("expired miner job lost its original mining outcome"));
            }
            let mut paused = None;
            let result = if let Some(turn) = signed_turn.as_mut() {
                let Assignment::Exact(id) = assignment else { return Err(error("retained job lost its exact assignment")); };
                turn.has_peer = queue.has_peer();
                let result = turn.poll(ctx, series.genesis, id, &dir.join("registration.json"), &inputs, &output, checkpoint).await;
                if let Some(delay) = turn.retry {
                    result?;
                    queue.defer((index, (selector, miner, inputs, provider, guard), signed_turn), delay);
                    continue;
                }
                result
            } else {
                mine_authorized_assignment(
                    ctx,
                    assignment,
                    &miner,
                    &dir.join("registration.json"),
                    &output,
                    inputs,
                    Some((series.genesis, &mut resolved, checkpoint)),
                    guard.as_ref(),
                    (independent && queue.has_peer()).then_some(&mut paused),
                    previous.as_ref().filter(|_| index == 1),
                )
                .await
            };
            if let Some((inputs, retry_after)) = paused {
                result?;
                let Assignment::Exact(id) = assignment else { return Err(error("paused job lost its explicit assignment")); };
                if !resolved.remove(&id) { return Err(error("paused job lost its series reservation")); }
                queue.defer((index,(selector,miner,inputs,provider,guard),None), retry_after);
                continue;
            }
            if let Err(e) = result {
                if e.code == crate::exit::PAID_WINDOW_EXPIRED {
                    signing_journal::retain(&failure_path, &expected_failure, 4096)?;
                    prior.push(JobGuard::recorded_assignment(&dir,series.genesis)?);continue;
                }
                return Err(e);
            }
            prior.push(JobGuard::recorded_assignment(&dir,series.genesis)?);
            if let Some(provider) = provider && !recovered.contains(&index) && output.try_exists().map_err(error)? {
                let digest = ArchiveDelivery::original_digest(&dir).await?;
                let delivery = ArchiveDelivery::record(
                    dir, miner, series.genesis, manifest_digest, assignment, provider, digest,
                )?;
                archives.try_send(delivery).map_err(error)?;
            }
        }
        Ok(())
    }, move |job| {
        let archive_ctx = archive_ctx.clone();
        async move { job.deliver(&archive_ctx, checkpoint).await }
    }, || async {
        if let Some(target) = &target { target.finish(ctx, checkpoint).await?; }
        Ok(())
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_probes_only_the_exact_or_bound_job_even_without_public_links() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("registration.json");
        let h = Hash64::from_u64_word;
        let exact = SeriesAssignment::Selected(Assignment::Exact(h(2)));
        assert_eq!(exact.retained_selector(0, &[], h(1), &output, false).unwrap(), Some(Assignment::Exact(h(2))));
        let next = SeriesAssignment::Prior { successor_of_job:0 };
        assert!(next.retained_selector(1, &[None], h(1), &output, false).unwrap().is_none());
        assert!(next.retained_selector(1, &[None], h(1), &output, true).is_err());
        let prior = [Some(serde_json::from_value(serde_json::json!({
            "genesis":h(1),"assignment":h(2),"authority":h(3)
        })).unwrap())];
        assert!(next.retained_selector(1, &prior, h(1), &output, false).unwrap().is_none());
        assert!(next.retained_selector(1, &prior, h(1), &output, true).is_err());
        let name = blake2b_simd::blake2b(b"registration.json").to_hex();
        let binding = dir.path().join(format!(".palw-successor-{name}.json"));
        let bytes = serde_json::json!({"genesis":h(1),"predecessor":h(3),"assignment":h(4),"authority":h(5)}).to_string();
        std::fs::write(&binding, &bytes).unwrap();
        assert_eq!(next.retained_selector(1, &prior, h(1), &output, false).unwrap(),
            Some(Assignment::Successor { successor_of:h(3) }));
        assert!(next.retained_selector(1, &prior, h(6), &output, false).is_err());
        assert!(!output.exists());
        assert_eq!(std::fs::read_to_string(&binding).unwrap(), bytes);
    }

    #[test]
    fn capacity_quote_cannot_substitute_a_successor_or_pin_it_before_mining() {
        let tmp = tempfile::tempdir().unwrap();
        let directory = tmp.path();
        let state = kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis();
        let h = Hash64::from_u64_word;
        let selector = SeriesAssignment::Selected(Assignment::Successor { successor_of:h(2) });
        let quote = || selector.quote_assignment(&state, &crate::paid_submission::assignment::test_params(h(1)), 0, &[], directory, None);
        assert!(matches!(quote().unwrap(), QuotedAssignment::Current(None)));
        assert_eq!(std::fs::read_dir(directory).unwrap().count(), 0);
        std::fs::write(directory.join("registration.json"), b"signed").unwrap();
        assert!(quote().is_err());
        let name = blake2b_simd::blake2b(b"registration.json").to_hex();
        let binding = directory.join(format!(".palw-successor-{name}.json"));
        let bytes = serde_json::json!({"genesis":h(1),"predecessor":h(2),"assignment":h(3),"authority":h(4)}).to_string();
        std::fs::write(&binding, &bytes).unwrap();
        assert!(matches!(quote().unwrap(), QuotedAssignment::Detached(id) if id == h(3)));
        let next = SeriesAssignment::Prior { successor_of_job:0 };
        assert!(matches!(next.quote_assignment(&state, &crate::paid_submission::assignment::test_params(h(1)), 1, &[None], directory, None).unwrap(),
            QuotedAssignment::Current(None)));
        assert_eq!(std::fs::read_to_string(&binding).unwrap(), bytes);
    }

    #[test]
    fn series_pin_checks_the_consumed_bytes_and_preserves_unpinned_cli() {
        let pin = follow_on::sha(b"reviewed");
        require_manifest_pin(b"reviewed", Some(&pin.to_uppercase())).unwrap();
        assert!(require_manifest_pin(b"changed", Some(&pin)).is_err());
        assert!(require_manifest_pin(b"reviewed", Some("")).is_err());
        require_manifest_pin(b"original", None).unwrap();
    }

    #[test]
    fn paused_job_can_yield_only_in_an_explicit_independent_pipeline() {
        let exact = |n| SeriesAssignment::Selected(Assignment::Exact(Hash64::from_u64_word(n)));
        let ids = [exact(1),exact(2)];
        assert!(independent_jobs(Some(1), ids.into_iter()));
        assert!(!independent_jobs(None, ids.into_iter()));
        assert!(!independent_jobs(Some(2), ids.into_iter()));
        assert!(!independent_jobs(Some(1), [exact(1),SeriesAssignment::Prior { successor_of_job:0 }].into_iter()));
        let successor = Assignment::Successor { successor_of: Hash64::from_u64_word(7) };
        assert!(!independent_jobs(Some(1), [exact(1),SeriesAssignment::Selected(successor)].into_iter()));
    }

    #[test]
    fn a_short_job_never_releases_a_saved_signature_or_another_assignment() {
        let h = Hash64::from_u64_word;
        let job = Assignment::Exact(h(1));
        assert!(unsigned_turn(job, h(1), true, true, None));
        assert!(!unsigned_turn(job, h(1), false, true, None));
        assert!(!unsigned_turn(job, h(1), true, false, None));
        assert!(!unsigned_turn(job, h(2), true, true, None));
        assert!(!unsigned_turn(Assignment::Successor { successor_of: h(2) }, h(1), true, true, None));
        for parent in [h(1), h(2)] {
            assert!(!unsigned_turn(job, h(1), true, true, Some(parent)));
        }
    }

    #[test]
    fn checkpoint_enforces_the_configured_daa_and_retains_hash_only_cli_input() {
        let hash = Hash64::default();
        let legacy: PaidCheckpointPin = hash.to_string().parse().unwrap();
        let studio: PaidCheckpointPin = format!("34:{hash}").parse().unwrap();
        assert_eq!(legacy.hash, studio.hash);
        assert!(legacy.check_daa(35).is_ok());
        assert!(studio.check_daa(34).is_ok());
        assert!(studio.check_daa(35).is_err());
        assert!(format!("bad:{hash}").parse::<PaidCheckpointPin>().is_err());
    }

    #[test]
    fn resumed_archive_outcome_binds_the_original_and_provider() {
        let dir = tempfile::tempdir().unwrap();
        let binding = serde_json::json!({"originalSha256":"digest","provider":"127.0.0.1:1234"});
        for outcome in ["archive_delivered", "archive_window_expired", "awaiting_panel"] {
            let path = dir.path().join(outcome);
            assert_eq!(archive_outcome(&path, &binding).unwrap(), None);
            let receipt = serde_json::json!({"binding":binding, "outcome":outcome});
            signing_journal::retain(&path, &receipt, 4096).unwrap();
            if outcome == "awaiting_panel" { assert!(archive_outcome(&path, &binding).is_err()); }
            else { assert_eq!(archive_outcome(&path, &binding).unwrap(), Some(receipt)); }
            let other = serde_json::json!({"originalSha256":"other","provider":"127.0.0.1:1234"});
            assert!(archive_outcome(&path, &other).is_err());
        }
    }

    fn archive_job(directory: PathBuf) -> ArchiveDelivery {
        ArchiveDelivery {
            miner: PathBuf::from("miner"),
            directory, recheck: None,
            binding: ArchiveBinding {
                version: 1,
                genesis: Hash64::default(),
                manifest: Hash64::default(),
                assignment: Assignment::Exact(Hash64::default()),
                provider: "127.0.0.1:1234".parse().unwrap(),
                original_sha256: follow_on::sha(b"original"),
            },
        }
    }

    #[tokio::test]
    async fn a_pending_archive_does_not_block_the_next_miner_job() {
        let (started, archive_started) = std::sync::mpsc::channel();
        let (advanced, miner_advanced) = tokio::sync::oneshot::channel();
        let (next_delivered, delivered) = tokio::sync::oneshot::channel();
        let mut first_archive = Some((started, miner_advanced));
        let mut next_delivered = Some(next_delivered);
        let timeout = std::time::Duration::from_secs(5);
        let result = tokio::time::timeout(timeout, with_archive_deliveries(
            2,
            |queue| async move {
                assert_eq!(queue.max_capacity(), 2);
                assert!(queue.try_send(archive_job(PathBuf::from("first"))).is_ok());
                // Deliberately block the Miner runtime as synchronous inference does.
                archive_started.recv_timeout(timeout).unwrap();
                let mut second = archive_job(PathBuf::from("second"));
                second.binding.provider.set_port(1235);
                assert!(queue.try_send(second).is_ok());
                tokio::time::timeout(timeout, delivered).await.unwrap().unwrap();
                advanced.send(()).unwrap();
                Ok(())
            },
            move |job| {
                let first = first_archive.take();
                let next = first.is_none().then(|| next_delivered.take().unwrap());
                async move {
                    if let Some((started, miner_advanced)) = first {
                        assert_eq!(job.directory, Path::new("first"));
                        started.send(()).unwrap();
                        miner_advanced.await.unwrap();
                        return Err(error("first archive failed"));
                    }
                    assert_eq!(job.directory, Path::new("second"));
                    next.unwrap().send(()).unwrap();
                    Ok(())
                }
            },
            || std::future::ready(Ok(())),
        )).await.expect("both worker paths must progress");
        assert_eq!(result.unwrap_err().msg, "first archive failed");
    }

    #[tokio::test]
    async fn target_observation_starts_after_mining_while_archive_is_still_pending() {
        let (started, waiting) = tokio::sync::oneshot::channel();
        let (observed, resume) = tokio::sync::oneshot::channel();
        let mut observed = Some(observed);
        let mut handoff = Some((started, resume));
        let mined = std::cell::Cell::new(false);
        let miner_flag = &mined;
        let timeout = std::time::Duration::from_secs(5);
        let result = tokio::time::timeout(timeout, with_archive_deliveries(
            1,
            |queue| async move {
                assert!(queue.try_send(archive_job(PathBuf::from("pending"))).is_ok());
                waiting.await.unwrap();
                miner_flag.set(true);
                Ok(())
            },
            move |_| {
                let (started, resume) = handoff.take().unwrap();
                async move {
                    started.send(()).unwrap();
                    resume.await.unwrap();
                    Err(error("archive duty still failed"))
                }
            },
            || {
                assert!(mined.get());
                observed.take().unwrap().send(()).unwrap();
                std::future::ready(Ok(()))
            },
        )).await.expect("observing the target must not wait for the provider");
        assert_eq!(result.unwrap_err().msg, "archive duty still failed");
    }

    #[tokio::test]
    async fn concurrent_delivery_cannot_return_success_from_a_stale_target() {
        let (release, receiver) = tokio::sync::oneshot::channel();
        let mut release = Some(release);
        let mut receiver = Some(receiver);
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), with_archive_deliveries(
            1,
            |queue| async move {
                assert!(queue.try_send(archive_job(PathBuf::from("pending"))).is_ok());
                Ok(())
            },
            move |_| {
                let wait = receiver.take().unwrap();
                async move { wait.await.map_err(error) }
            },
            || std::future::ready(match release.take() {
                Some(signal) => signal.send(()).map_err(|_| error("delivery lost")),
                None => Err(error("target left selected branch")),
            }),
        )).await.expect("recheck after successful delivery");
        assert_eq!(result.unwrap_err().msg, "target left selected branch");
    }

    #[tokio::test]
    async fn a_failed_miner_does_not_enter_the_exhausted_authorizations_watch() {
        let result = with_archive_deliveries(
            1,
            |_| async { Err(error("miner stopped")) },
            |_| async { panic!("no archive queued") },
            || async { panic!("the series did not finish mining") },
        ).await;
        assert_eq!(result.unwrap_err().msg, "miner stopped");
    }

    #[cfg(panic = "unwind")]
    #[tokio::test]
    async fn archive_task_panic_releases_its_provider_and_preserves_queued_peers() {
        let (done, mut receipts) = tokio::sync::mpsc::unbounded_channel();
        let timeout = std::time::Duration::from_secs(5);
        let result = tokio::time::timeout(timeout, with_archive_deliveries(
            3,
            |queue| async move {
                assert!(queue.try_send(archive_job(PathBuf::from("failed"))).is_ok());
                assert!(queue.try_send(archive_job(PathBuf::from("same"))).is_ok());
                let mut other = archive_job(PathBuf::from("other"));
                other.binding.provider.set_port(1235);
                assert!(queue.try_send(other).is_ok());
                Ok(())
            },
            move |job| {
                let done = done.clone();
                async move {
                    if job.directory == Path::new("failed") { panic!("archive task stopped"); }
                    done.send(job.directory).unwrap();
                    Ok(())
                }
            },
            || std::future::ready(Ok(())),
        )).await.expect("remaining archive slots must drain");
        assert!(result.unwrap_err().msg.contains("archive task stopped"));
        let mut completed = vec![receipts.try_recv().unwrap(), receipts.try_recv().unwrap()];
        completed.sort();
        assert_eq!(completed, vec![PathBuf::from("other"), PathBuf::from("same")]);
        assert!(receipts.try_recv().is_err());
    }

    #[tokio::test]
    async fn expired_archive_reconciliation_leaves_the_miner_free_until_selection() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let mut job = archive_job(path.to_owned());
        let b = &job.binding;
        let expiry = mining_expiry(b.genesis, b.manifest, b.assignment);
        let marker = path.join("expired.json");
        let intent = ArchiveDelivery::intent_path(path);
        assert_eq!(independent_archive(path, b.genesis, b.manifest, b.assignment, false).unwrap(), None);
        signing_journal::retain(&marker, &expiry, 4096).unwrap();
        assert_eq!(independent_archive(path, b.genesis, b.manifest, b.assignment, false).unwrap(), Some(Hash64::default()));
        assert_eq!(independent_archive(path, b.genesis, b.manifest, b.assignment, true).unwrap(), None);
        assert_eq!(independent_archive(path, b.genesis, b.manifest,
            Assignment::Successor { successor_of: Hash64::default() }, false).unwrap(), None);
        assert!(independent_archive(path, b.genesis, Hash64::from_u64_word(1), b.assignment, false).is_err());
        job.recheck = Some(ExpiredRegistration { journal: path.join("journal"), pending: false, slot: 7, shared: false });

        let (waiting, observed) = tokio::sync::oneshot::channel();
        let (advance, advanced) = tokio::sync::oneshot::channel();
        let mut signal = Some((waiting, advanced));
        let duration = std::time::Duration::from_secs(5);
        let result = tokio::time::timeout(duration, with_archive_deliveries(2,
            |queue| async move {
                assert!(queue.try_send(job).is_ok());
                observed.await.unwrap();
                assert!(!ArchiveDelivery::intent_path(path).exists());
                // The miner can advance without a selected archive receipt.
                advance.send(()).unwrap();
                Ok(())
            },
            move |delivery| {
                let (waiting, advanced) = signal.take().unwrap();
                async move {
                    assert!(delivery.recheck.is_some());
                    assert!(delivery.confirm_expired(async {
                        waiting.send(()).unwrap();
                        advanced.await.unwrap();
                        Ok(Some(follow_on::sha(b"original")))
                    }).await?);
                    Ok(())
                }
            },
            || std::future::ready(Ok(())),
        )).await.expect("archive reconciliation must not block the miner");
        result.unwrap();
        assert!(intent.exists());
        assert!(recorded_expiry(&marker, &expiry).unwrap());
    }

    #[tokio::test]
    async fn expired_pending_delivery_requires_the_same_intent_across_selection() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let mut job = archive_job(path.to_owned());
        let b = &job.binding;
        let marker = path.join("expired.json");
        let intent = ArchiveDelivery::intent_path(path);
        signing_journal::retain(&marker, &mining_expiry(b.genesis, b.manifest, b.assignment), 4096).unwrap();
        job.retain().unwrap();
        let saved = fs::read(&intent).unwrap();
        job.recheck = Some(ExpiredRegistration { journal: path.join("journal"), pending: true, slot: 7, shared: false });
        assert_eq!(independent_archive(path, b.genesis, b.manifest, b.assignment, false).unwrap(), Some(Hash64::default()));
        assert!(!job.confirm_expired(async { Ok(None) }).await.unwrap());
        assert!(job.confirm_expired(async { Ok(Some(follow_on::sha(b"other"))) }).await.is_err());
        assert!(job.confirm_expired(async { Ok(Some(b.original_sha256.clone())) }).await.unwrap());
        assert_eq!(fs::read(&intent).unwrap(), saved);
        assert!(job.confirm_expired(async {
            fs::remove_file(&intent).unwrap();
            Ok(Some(b.original_sha256.clone()))
        }).await.is_err());
        assert!(!intent.exists());
    }

    #[tokio::test]
    async fn expired_archive_never_records_an_absent_changed_or_uncertain_original() {
        let root = tempfile::tempdir().unwrap();
        let job = archive_job(root.path().to_owned());
        let b = &job.binding;
        let marker = root.path().join("expired.json");
        signing_journal::retain(&marker, &mining_expiry(b.genesis, b.manifest, b.assignment), 4096).unwrap();
        assert!(!job.confirm_expired(async { Ok(None) }).await.unwrap());
        assert!(job.confirm_expired(async { Err(error("missing selected history")) }).await.is_err());
        assert!(job.confirm_expired(async { Ok(Some(follow_on::sha(b"replacement"))) }).await.is_err());
        fs::remove_file(&marker).unwrap();
        assert!(job.confirm_expired(async { Ok(Some(b.original_sha256.clone())) }).await.is_err());
        assert!(!ArchiveDelivery::intent_path(root.path()).exists());
    }

    #[tokio::test]
    async fn expired_mining_preserves_a_reselected_original_archive_duty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let original = path.join("original.json");
        fs::write(&original, b"signed").unwrap();
        let genesis = Hash64::from_u64_word(1);
        let manifest = Hash64::from_u64_word(2);
        let assignment = Assignment::Exact(Hash64::from_u64_word(3));
        let provider = "127.0.0.1:1234".parse().unwrap();
        let expiry = path.join("expired.json");
        let expected = mining_expiry(genesis, manifest, assignment);
        signing_journal::retain(&expiry, &expected, 4096).unwrap();
        let saved = fs::read(&expiry).unwrap();
        let miner = Path::new("miner");
        let attempt = |result| ArchiveDelivery::recover(
            path, miner, genesis, manifest, assignment, provider, false, std::future::ready(result),
        );
        assert!(attempt(Ok(None)).await.unwrap().is_none());
        assert!(attempt(Err(error("mismatched receipt"))).await.is_err());
        assert!(!ArchiveDelivery::intent_path(path).exists());
        let digest = follow_on::sha(b"signed");
        let duty = attempt(Ok(Some(digest.clone()))).await.unwrap().unwrap();
        assert_eq!(duty.binding.original_sha256, digest);
        let restart = |result| ArchiveDelivery::recover(
            path, miner, genesis, manifest, assignment, provider, true, std::future::ready(result),
        );
        assert!(restart(Ok(None)).await.unwrap().is_none());
        assert!(restart(Ok(Some(follow_on::sha(b"other")))).await.is_err());
        let restored = restart(Ok(Some(digest.clone()))).await.unwrap().unwrap();
        assert_eq!(restored.binding, duty.binding);
        assert_eq!(fs::read(&original).unwrap(), b"signed");
        assert_eq!(fs::read(&expiry).unwrap(), saved);
        assert!(recorded_expiry(&expiry, &expected).unwrap());
    }

    #[tokio::test]
    async fn changed_expiry_while_reviewing_archive_cannot_reopen_or_create_a_duty() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let job = archive_job(path.to_owned());
        let b = &job.binding;
        let expiry = path.join("expired.json");
        signing_journal::retain(&expiry, &mining_expiry(b.genesis, b.manifest, b.assignment), 4096).unwrap();
        let result = ArchiveDelivery::recover(path, &job.miner, b.genesis, b.manifest,
            b.assignment, b.provider, false, async {
                fs::remove_file(&expiry).unwrap();
                Ok(Some(b.original_sha256.clone()))
            }).await;
        assert!(result.is_err());
        assert!(!ArchiveDelivery::intent_path(path).exists());
    }

    #[tokio::test]
    async fn expired_archive_requires_the_same_authority_before_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let genesis = Hash64::from_u64_word(1);
        let assignment = Assignment::Exact(Hash64::from_u64_word(2));
        let path = dir.path();
        signing_journal::retain(&path.join("expired.json"),
            &mining_expiry(genesis, Hash64::from_u64_word(3), assignment), 4096).unwrap();
        for pending in [false, true] {
            let result = ArchiveDelivery::recover(path, Path::new("miner"), genesis, Hash64::from_u64_word(4),
                assignment, "127.0.0.1:1234".parse().unwrap(), pending,
                async { panic!("invalid expiry must prevent selected-state lookup") }).await;
            assert_eq!(result.err().unwrap().msg, "expired miner authority changed");
        }
        assert!(!ArchiveDelivery::intent_path(path).exists());
    }

    #[tokio::test]
    async fn pending_archive_is_restored_from_its_immutable_job_binding() {
        let directory = tempfile::tempdir().unwrap();
        let provider = "127.0.0.1:1234".parse().unwrap();
        let restore = |provider| ArchiveDelivery::restore(
            directory.path().to_owned(), PathBuf::from("miner"),
            Hash64::default(), Hash64::default(), Assignment::Exact(Hash64::default()), provider,
        );
        fs::write(directory.path().join("original.json"), b"original").unwrap();
        assert!(restore(provider).unwrap().is_none());
        // Record the verified bytes before either enqueue or delivery.
        ArchiveDelivery::record(
            directory.path().to_owned(), PathBuf::from("miner"), Hash64::default(), Hash64::default(),
            Assignment::Exact(Hash64::default()), provider, follow_on::sha(b"original"),
        ).unwrap();
        let restored = restore(provider).unwrap().unwrap();
        assert_eq!(ArchiveDelivery::original_digest(&restored.directory).await.unwrap(), restored.binding.original_sha256);
        assert!(restore("127.0.0.1:4321".parse().unwrap()).is_err());
        assert!(archive_outcome(
            &restored.directory.join("archive-delivery.json"),
            &serde_json::to_value(&restored.binding).unwrap()
        ).unwrap().is_none());
    }

    #[test]
    fn separate_producer_is_an_explicit_shared_exec_transport() {
        let id = Hash64::default();
        let valid = |shared, endpoint, isolated| {
            let job = serde_json::json!({"assignment":id,"request":"request","mine_request":"mine","shared_exec":shared,"producer_rpc":endpoint});
            serde_json::from_value::<Series>(serde_json::json!({"genesis":id,"assignments":[job]})).unwrap().validate(isolated).is_ok()
        };
        assert!(valid(true, "127.0.0.1:38130", true));
        assert!(!valid(false, "127.0.0.1:38130", true));
        assert!(!valid(true, " ", false));
        assert!(valid(true, "[::1]:38130", true));
        assert!(!valid(true, "localhost:38130", true));
        assert!(!valid(true, "192.0.2.1:38130", true));
        assert!(!valid(true, "127.0.0.1:0", true));
        assert!(valid(true, "192.0.2.1:38130", false));
    }

    #[test]
    fn inspection_lists_only_each_jobs_inputs_and_rejects_cross_job_reuse() {
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(i), 0);
        let mut series = HashSet::new();
        assert_eq!(reserve_job_inputs(&mut series, [point(2), point(1)].into()).unwrap(), vec![point(1), point(2)]);
        assert_eq!(reserve_job_inputs(&mut series, [point(3)].into()).unwrap(), vec![point(3)]);
        assert!(reserve_job_inputs(&mut series, [point(2), point(4)].into()).is_err());
        assert_eq!(series, HashSet::from([point(1), point(2), point(3)]));
    }

    #[test]
    fn series_rejects_repeated_assignment_even_with_another_request() {
        let id = Hash64::default();
        let parse = |jobs| serde_json::from_value::<Series>(serde_json::json!({"genesis":id,"assignments":jobs})).unwrap();
        let job = |assignment, request| serde_json::json!({"assignment":assignment,"request":request,"mine_request":"mine.json"});
        assert!(parse(vec![]).validate(false).is_err());
        assert!(parse(vec![job(id, "a"), job(id, "b")]).validate(false).is_err());
        assert!(parse(vec![job(id, "a"), job(Hash64::from_u64_word(1), "b")]).validate(false).is_ok());
    }

    #[test]
    fn miner_creates_private_job_directories_and_never_repairs_existing_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let path = root.join("job");
        let mode = || path.symlink_metadata().unwrap().permissions().mode() & 0o777;
        prepare_job_directory(&path).unwrap();
        assert_eq!(mode(), 0o700);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        prepare_job_directory(&path).unwrap();
        assert_eq!(mode(), 0o750);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o770)).unwrap();
        assert!(prepare_job_directory(&path).is_err());
        assert_eq!(mode(), 0o770);
        let alias = root.join("alias");
        symlink(&path, &alias).unwrap();
        assert!(prepare_job_directory(&alias).is_err());
        assert_eq!(mode(), 0o770);
    }

    #[test]
    fn missing_original_cannot_lend_another_jobs_selected_authority() {
        let id = Hash64::from_u64_word;
        let pin: AssignmentPin = serde_json::from_value(serde_json::json!({
            "genesis":id(1),"assignment":id(2),"authority":id(3)
        })).unwrap();
        assert!(check_assignment_pin(&pin, id(2), Some(id(3))).is_ok());
        assert!(check_assignment_pin(&pin, id(4), Some(id(3))).is_err());
        assert!(check_assignment_pin(&pin, id(2), Some(id(4))).is_err());
        assert!(check_assignment_pin(&pin, id(2), None).is_err());
    }

    #[test]
    fn future_jobs_require_a_recorded_prior_assignment_and_cannot_cycle() {
        let next=SeriesAssignment::Prior{successor_of_job:0};
        assert!(next.resolve(0,&[]).is_err());
        assert!(next.resolve(1,&[None]).is_err());
        assert!(SeriesAssignment::Prior{successor_of_job:2}.resolve(1,&[None]).is_err());
        assert_eq!(next.directory_name(),"successor-of-job-0");
        let raw=serde_json::json!({"successor_of_job":0,"successor_of":Hash64::from_u64_word(9)});
        assert!(serde_json::from_value::<SeriesAssignment>(raw).is_err());
    }

    #[test]
    fn job_budget_is_finite_without_redefining_confirmation_work() {
        let roles = RoleInputs {
            owner_grant: "owner.json".into(), panel_specs: vec!["panel.json".into()],
            plan_draft: "plan.json".into(), policy: "policy.json".into(),
            service_funding: vec!["service.json".into()], plan_funding: "plan-fee.json".into(),
            deal_funding: "deal-fee.json".into(), plan_packet: "plan-packet.json".into(),
            deal_packet: "deal-packet.json".into(), ordinary_c1_funding: "ordinary.json".into(),
            dealer_bonds: std::array::from_fn(|i| kaspa_consensus_core::tx::TransactionOutpoint::new(
                Hash64::from_u64_word(i as u64 + 100), 0)),
        };
        let series = |count: usize, follow_on: bool| Series {
            genesis: Hash64::from_u64_word(1),
            assignments: (0..count).map(|i| Job {
                assignment: SeriesAssignment::Selected(Assignment::Exact(Hash64::from_u64_word(i as u64 + 1))),
                request: "public-request.json".into(), mine_request: "public-miner.json".into(),
                panel_signers: None, shared_exec: false, producer_rpc: None, panel_archive_provider: None,
                role_inputs: follow_on.then(|| roles.clone()),
            }).collect(),
            follow_on: follow_on.then(|| follow_on::Goal {
                original: "retained-original.json".into(), claim: Hash64::from_u64_word(2),
                until_daa: 1000, require_exec_credit: false, funding_limits_sompi: None, pipeline_version: None,
            }),
        };
        // Exercise the real follow-on branch with otherwise valid public
        // prerequisites. Omitting the goal selects the legacy 4096-job bound.
        let mut bounded = series(2, true);
        bounded.follow_on.as_mut().unwrap().pipeline_version = Some(1);
        assert!(bounded.validate(true).is_err());
        bounded.follow_on.as_mut().unwrap().funding_limits_sompi = Some(vec![100, 200]);
        bounded.follow_on.as_mut().unwrap().pipeline_version = Some(2);
        assert!(bounded.validate(true).is_err());
        bounded.follow_on.as_mut().unwrap().pipeline_version = Some(1);
        bounded.validate(true).unwrap();
        for invalid in [vec![100], vec![0, 200], vec![1, u64::MAX]] {
            bounded.follow_on.as_mut().unwrap().funding_limits_sompi = Some(invalid);
            assert!(bounded.validate(true).is_err());
        }
        assert!(series(MAX_SERIES_JOBS, true).validate(false).is_ok());
        let error = series(MAX_SERIES_JOBS + 1, true).validate(false).unwrap_err();
        assert!(error.msg.contains("one to 64 explicit job authorizations"));
        assert!(series(MAX_ASSIGNMENTS, false).validate(false).is_ok());
        assert!(series(MAX_ASSIGNMENTS + 1, false).validate(false).is_err());
    }
}
