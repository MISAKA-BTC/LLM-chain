//! Optional local fee authority attached to the existing archive provider.
//! This introduces no consensus rule or deadline. Every action is bounded by
//! the selected PREPARED, original PANEL close and unchanged signed outbox.
use super::super::{
    SignedStage, assignment::Assignment, candidate_view::View, check_paid_profile, contains_signed_group, error,
    fund_panel_close, qf1_source_body, read_with_transport_retry, selected_carriage, selected_panel_intake, selected_replay,
    PanelMaterial, sign_panel_assignments, signing_journal, Submission, validate_panel_archive, fee_template, worker_sink, worker_view,
    write_new_json,
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    tx::{Transaction, TransactionOutpoint},
};
use kaspa_rpc_core::{RpcHeader, api::rpc::RpcApi};
use misaka_cli::paid_hex64::Funding;
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::{payload_retirement, provider_archive::ProviderArchiveV1};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt}},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_AUTHORITIES: usize = 64;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authority {
    genesis: Hash64,
    entries: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    assignment: Assignment,
    funding: PathBuf,
    /// A local stop condition. It cannot extend any selected contract window.
    watch_until_daa: u64,
}

impl Authority {
    fn validate(&self, genesis: Hash64) -> CliResult {
        if self.genesis != genesis || self.entries.is_empty() || self.entries.len() > MAX_AUTHORITIES {
            return Err(error("invalid PANEL provider authority genesis or extent"));
        }
        let mut assignments = HashSet::new();
        for grant in &self.entries {
            if grant.watch_until_daa == 0 || grant.funding.as_os_str().is_empty()
                || !assignments.insert(grant.assignment)
            {
                return Err(error("duplicate or invalid PANEL provider assignment authority"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    genesis: Hash64,
    assignment: Hash64,
    pinned_block: Hash64,
    source_parent: Hash64,
    exec_close: Hash64,
    panel_blue: u64,
    release_daa: u64,
    watch_until_daa: u64,
    funding_digest: Hash64,
    fee_point: TransactionOutpoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SigningPlan {
    version: u8,
    binding: Binding,
    params: kaspa_hashes::Hash,
    consensus_schedule: kaspa_hashes::Hash,
    isolated_profile: Option<Hash64>,
    parent_blue: u64,
    parent_daa: u64,
    policy: Hash64,
    provider_key: Hash64,
    archives: PathBuf,
    materials: Vec<(Hash64, Hash64, Hash64)>,
}

fn provider_journal(directory: &Path, had_binding: bool, plan: &SigningPlan) -> Result<signing_journal::Journal, CliError> {
    let path = directory.join("signing-plan.json");
    if had_binding && read_json::<SigningPlan>(&path, 64 << 10)?.is_none() {
        return Err(error("protected stop: legacy PANEL binding has no staged signing journal and its packet is incomplete; retain assignments and recover the original funded packet; no automatic re-signing"));
    }
    signing_journal::retain(&path, plan, 64 << 10)?;
    let binding = signing_journal::digest(plan)?;
    if had_binding { signing_journal::Journal::resume(&directory.join("signing"), binding) }
    else { signing_journal::Journal::open(&directory.join("signing"), binding) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    bytes: u64,
    digest: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Deadline {
    LocalWatch,
    PanelClose,
    PanelRelease,
    ExecPublication,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum Progress {
    AwaitingAssignment,
    AwaitingExec,
    AwaitingCertificate,
    AwaitingPanelWindow { close_blue: u64 },
    MaterialIncomplete { missing_archives: usize },
    SubmissionUnconfirmed { transaction: Hash64 },
    Submitted { transaction: Hash64 },
    AwaitingSelectedReceipt { transaction: Hash64 },
    BodyObserved { block: Hash64 },
    AcceptanceUnobserved { close_blue: u64 },
    Selected { block: Hash64, transaction: Hash64 },
    Reorganized { original_parent: Hash64, current_tip: Hash64 },
    DeadlineExpired { deadline: Deadline },
    Blocked { reason: String },
}

impl Progress {
    fn repoll(&self) -> bool {
        matches!(self, Self::MaterialIncomplete { .. } | Self::SubmissionUnconfirmed { .. }
            | Self::Blocked { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Before,
    Due,
    Expired(Deadline),
}

fn candidate_due(parent: (u64, u64), next: (u64, u64), close: u64, release: u64, until: u64) -> bool {
    next.0 > parent.0 && next.1 >= parent.1 && next.0 == close && next.1 < release && next.1 < until
}

// An old cached template after a same-sink merge is a retryable read
// failure. AwaitingPanelWindow would sleep until another DAG change.
fn panel_window(
    observed: &View, selected: (Hash64, u64, u64), header: &kaspa_consensus_core::header::Header,
    close: u64, release: u64, until: u64,
) -> Result<bool, CliError> {
    if !observed.matches_template(selected, header) {
        return Err(error("PANEL template does not follow the observed virtual parents and clock"));
    }
    Ok(candidate_due((selected.1, selected.2), (header.blue_score, header.daa_score), close, release, until))
}

// Only expiration is final here. Parent + 1 is a sorting hint, never
// authority to sign or submit. The template can advance by more than one.
fn opening_hint(selected: bool, blue: u64, daa: u64, floor: u64, release: u64, until: u64) -> Window {
    if !selected { return window_hint(blue, daa, floor, release, until); }
    if daa >= release { Window::Expired(Deadline::PanelRelease) }
    else if daa >= until { Window::Expired(Deadline::LocalWatch) }
    else if blue.saturating_add(1) >= floor { Window::Due }
    else { Window::Before }
}

fn window_hint(blue: u64, daa: u64, close_blue: u64, release_daa: u64, until: u64) -> Window {
    // The contract takes precedence even if an operator gives a later watch limit.
    if daa >= release_daa {
        Window::Expired(Deadline::PanelRelease)
    } else if blue >= close_blue {
        Window::Expired(Deadline::PanelClose)
    } else if daa >= until {
        Window::Expired(Deadline::LocalWatch)
    } else if blue.checked_add(1) == Some(close_blue) {
        Window::Due
    } else {
        Window::Before
    }
}

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(blake2b_simd::blake2b(bytes).as_bytes().try_into().expect("512-bit digest"))
}

fn regular_bytes(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, CliError> {
    let file = match OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
    {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(error(why)),
    };
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(error("invalid PANEL provider journal extent"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > limit { return Err(error("oversized PANEL provider journal")); }
    Ok(Some(bytes))
}

fn read_json<T: DeserializeOwned>(path: &Path, limit: usize) -> Result<Option<T>, CliError> {
    regular_bytes(path, limit)?.map(|bytes| serde_json::from_slice(&bytes).map_err(error)).transpose()
}

fn private_directory(path: &Path) -> CliResult {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {
            if let Some(parent) = path.parent() { File::open(parent).and_then(|f| f.sync_all()).map_err(error)?; }
        }
        Err(why) if why.kind() == io::ErrorKind::AlreadyExists => (),
        Err(why) => return Err(error(why)),
    }
    let metadata = path.symlink_metadata().map_err(error)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(error("PANEL provider outbox must be a private directory"));
    }
    Ok(())
}

fn lease(directory: &Path) -> Result<File, CliError> {
    // Same crash-released directory lease used by the retained End store and
    // court archive. Publication below reuses persist_new's noclobber + fsync.
    let file = File::open(directory).map_err(error)?;
    // SAFETY: the returned File owns this descriptor for the worker's lifetime.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(error(io::Error::last_os_error()));
    }
    Ok(file)
}

fn retain<T: Serialize + DeserializeOwned + PartialEq>(path: &Path, expected: &T) -> CliResult {
    match read_json::<T>(path, 64 << 10)? {
        Some(actual) if actual == *expected => Ok(()),
        Some(_) => Err(error("PANEL provider retained authority or signed bytes changed")),
        None => write_new_json(path, expected),
    }
}

fn sealed(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, CliError> {
    let stamp = path.with_extension(format!("{}.seal", path.extension().and_then(|v| v.to_str()).unwrap_or("")));
    let bytes = regular_bytes(path, limit)?;
    if let Some(bytes) = &bytes {
        retain(&stamp, &Seal { bytes: bytes.len() as u64, digest: digest(bytes) })?;
    } else if regular_bytes(&stamp, 4096)?.is_some() {
        return Err(error("sealed PANEL provider packet disappeared"));
    }
    Ok(bytes)
}

struct Row {
    selector: Assignment,
    funding: PathBuf,
    funding_digest: Hash64,
    fee_point: TransactionOutpoint,
    until: u64,
    directory: PathBuf,
    binding: Option<Binding>,
    last_progress: Option<Progress>,
    verified: HashMap<Hash64, VerifiedArchive>,
}

#[derive(Eq, PartialEq)]
struct ArchiveAuthority {
    genesis: Hash64,
    policy: Hash64,
    close: Hash64,
    slot: u64,
    original: Hash64,
    registration: Hash64,
    funding: Hash64,
    deadline: u64,
    cache_until: Option<u64>,
}

struct VerifiedArchive {
    authority: ArchiveAuthority,
    manifest: Hash64,
    material: PanelMaterial,
    files: Vec<ArchiveExtent>,
}

struct ArchiveExtent {
    path: PathBuf,
    handle: File,
    stamp: ArchiveStamp,
    directory: bool,
}

#[derive(Eq, PartialEq)]
struct ArchiveStamp {
    identity: (u64, u64),
    bytes: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl ArchiveStamp {
    fn read(meta: fs::Metadata, directory: bool) -> Option<Self> {
        (if directory { meta.is_dir() } else { meta.is_file() }).then(|| Self {
            identity: (meta.dev(), meta.ino()), bytes: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()), changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }
}

impl ArchiveExtent {
    fn open(path: PathBuf, bytes: Option<u64>) -> Result<Self, CliError> {
        let directory = bytes.is_none();
        let handle = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path).map_err(error)?;
        let stamp = ArchiveStamp::read(handle.metadata().map_err(error)?, directory)
            .filter(|stamp| bytes.is_none_or(|bytes| stamp.bytes == bytes))
            .ok_or_else(|| error("PANEL archive differs from its declared extent"))?;
        Ok(Self { path, handle, stamp, directory })
    }

    fn unchanged(&self) -> bool {
        let held = self.handle.metadata().ok().and_then(|meta| ArchiveStamp::read(meta, self.directory));
        let named = self.path.symlink_metadata().ok().and_then(|meta| ArchiveStamp::read(meta, self.directory));
        held.as_ref() == Some(&self.stamp) && named.as_ref() == Some(&self.stamp)
    }
}

pub(super) struct Worker {
    genesis: Hash64,
    rows: Vec<Row>,
    _lease: File,
}

fn prepared_grants(path: &Path, genesis: Hash64) -> Result<Vec<(Grant, PathBuf, Hash64, TransactionOutpoint)>, CliError> {
    let authority: Authority = read_json(path, 64 << 10)?
        .ok_or_else(|| error("missing PANEL provider close authority"))?;
    authority.validate(genesis)?;
    let base = path.parent().unwrap_or(Path::new("."));
    // Validate every fee before opening any output or starting the listener.
    let mut spent = HashSet::new();
    let mut prepared = Vec::new();
    for grant in authority.entries {
        let funding = base.join(&grant.funding);
        let bytes = regular_bytes(&funding, 64 << 10)?
            .ok_or_else(|| error("missing authorized PANEL fee"))?;
        let fee: Funding = serde_json::from_slice(&bytes).map_err(error)?;
        fee.inspect_payer(&mut spent).map_err(error)?;
        prepared.push((grant, funding, digest(&bytes), fee.point));
    }
    Ok(prepared)
}

pub(super) fn inspect_authority(path: &Path, genesis: Hash64) -> CliResult {
    prepared_grants(path, genesis).map(|_| ())
}

// Scheduling hints only. A missing pair or stale binding must still be reviewed by step().
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    Due,
    Live,
    Unresolved,
    Observe,
}

// A different selected successor suspends this grant only. An existing
// funded packet cannot create a new successor pin after a restart.
fn provider_assignment(
    selector: Assignment, bound: Option<&Binding>, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    params: &kaspa_consensus_core::config::params::Params, packet: &Path,
) -> Result<Option<Hash64>, CliError> {
    let genesis = params.genesis.hash;
    if let Some(binding) = bound {
        let selected = match selector {
            Assignment::Exact(id) => Some(id),
            Assignment::Successor { .. } | Assignment::Eligible { .. } => {
                let prior = selector.retained_successor(state, genesis, packet)?
                    .ok_or_else(|| error("bound PANEL worker lost its successor authorization"))?;
                if prior.assignment != binding.assignment { return Err(error("PANEL successor differs from signed binding")); }
                prior.selected.then_some(prior.assignment)
            }
        };
        if selected.is_some_and(|id| id != binding.assignment) {
            return Err(error("PANEL assignment differs from the saved grant"));
        }
        return Ok(selected);
    }
    selector.resolve_retained(state, params, packet)
}

fn priority(assignment: Option<Hash64>, binding: Option<&Binding>, tip: Hash64, timing: Option<Window>) -> Priority {
    if binding.is_some_and(|b| b.pinned_block != tip || Some(b.assignment) != assignment)
        || matches!(timing, Some(Window::Expired(_)))
    {
        Priority::Observe
    } else if assignment.is_none() {
        Priority::Unresolved
    } else if timing == Some(Window::Due) {
        Priority::Due
    } else {
        Priority::Live
    }
}

fn observed_new_tip(progress: &Progress, tip: Hash64) -> bool {
    matches!(progress, Progress::Reorganized { current_tip, .. } if *current_tip != tip)
}

const POLL_INTERVAL: Duration = Duration::from_millis(500);

async fn wait_for_receipt(completed: &tokio::sync::Notify, poll: Duration) -> bool {
    tokio::time::timeout(poll, completed.notified()).await.is_ok()
}

impl Worker {
    pub(super) fn open(path: &Path, root: &Path, genesis: Hash64) -> Result<Self, CliError> {
        let prepared = prepared_grants(path, genesis)?;
        let directory = root.join(".panel-close");
        private_directory(&directory)?;
        let guard = lease(&directory)?;
        let mut rows = Vec::new();
        for (grant, funding, funding_digest, fee_point) in prepared {
            let dir = directory.join(grant.assignment.directory_name());
            private_directory(&dir)?;
            let binding: Option<Binding> = read_json(&dir.join("binding.json"), 4096)?;
            if let Some(binding) = &binding {
                if binding.genesis != genesis || binding.funding_digest != funding_digest
                    || binding.fee_point != fee_point || binding.watch_until_daa != grant.watch_until_daa
                {
                    return Err(error("saved PANEL provider binding differs from its fee authority"));
                }
            } else if regular_bytes(&dir.join("assignments.borsh"), 128 << 10)?.is_some()
                || regular_bytes(&dir.join("packet.json"), 512 << 10)?.is_some()
            {
                return Err(error("PANEL provider signed outbox has no retained authority"));
            }
            rows.push(Row {
                selector: grant.assignment, funding, funding_digest, fee_point,
                until: grant.watch_until_daa, directory: dir, binding,
                last_progress: None, verified: HashMap::new(),
            });
        }
        Ok(Self { genesis, rows, _lease: guard })
    }

    pub(super) async fn run(
        &mut self, ctx: &Ctx, root: &Path, provider_seed: &Path, completed: &tokio::sync::Notify,
    ) -> CliResult {
        let mut node = wallet::connect(ctx).await?;
        check_paid_profile(&node).await?;
        if node.params.genesis.hash != self.genesis { return Err(error("PANEL provider profile changed")); }
        let mut last_view = None;
        let mut last_publication: Option<selected_replay::Review> = None;
        let mut last_sample = Instant::now();
        let mut repoll = true;
        let mut last_warning = None::<Instant>;
        let mut immediate = true;
        loop {
            if !immediate && wait_for_receipt(completed, POLL_INTERVAL).await {
                repoll = true;
            }
            immediate = false;
            let observed = match worker_view(&node).await {
                Ok(observed) => observed,
                Err(why) if why.code == crate::exit::CONNECTION => {
                    node = selected_replay::reconnect_follower(ctx, &node).await?;
                    last_view = None;
                    continue;
                }
                Err(why) => return Err(why),
            };
            let tip = observed.tip;
            let unchanged = last_view.as_ref() == Some(&observed) && !repoll;
            if unchanged && last_sample.elapsed() < Duration::from_secs(2) { continue; }
            let mut last_probe = Instant::now();
            let result = async {
                let publication = selected_replay::Review::open(&node, tip).await?
                    .ok_or_else(|| error("PANEL publication is still synchronizing"))?;
                let changed = last_publication.as_ref().is_none_or(|old| old.changed(&node, &publication));
                last_sample = Instant::now();
                if unchanged && !changed { return Ok(()); }
                if changed {
                    check_paid_profile(&node).await?;
                    for row in &mut self.rows {
                        row.verified.clear();
                        row.last_progress = None;
                    }
                }
                let publication = last_publication.insert(publication);
                let (view, head) = selected_carriage(&node, tip).await?;
                if !publication.matches_header(&head) || !publication.current(&node).await? {
                    return Err(error("PANEL publication changed during intake review"));
                }
                // Resolve the entire finite authority set before any row signs.
                let mut seen = HashSet::new();
                let mut resolved = Vec::with_capacity(self.rows.len());
                for row in &self.rows {
                    let assignment = provider_assignment(row.selector, row.binding.as_ref(), &view.state,
                        &node.params, &row.directory.join("packet.json"))?;
                    if assignment.is_some_and(|id| !seen.insert(id)) {
                        return Err(error("two PANEL provider grants resolve to the same assignment"));
                    }
                    resolved.push(assignment);
                }
                // All selectors and collisions were checked together. Use the same
                // selected state to order work, without changing the grant order on disk.
                let mut schedule = self.rows.iter_mut().zip(resolved).collect::<Vec<_>>();
                schedule.sort_by_cached_key(|(row, assignment)| {
                    let timing = if let Some(binding) = &row.binding {
                        Some(window_hint(head.blue_score, head.daa_score, binding.panel_blue, binding.release_daa, row.until))
                    } else {
                        assignment.and_then(|id| view.state.tb1_common_joint_ready(id).ok().flatten())
                            .and_then(|ready| view.state.tb1_common_prepared_epoch(ready.block).ok().flatten())
                            .map(|epoch| opening_hint(epoch.has_selected_joint(), head.blue_score, head.daa_score,
                                epoch.plan.rounds[1].vss_and_freeze_blue[5], epoch.plan.rounds[1].release_from_daa, row.until))
                    };
                    priority(*assignment, row.binding.as_ref(), tip, timing)
                });
                repoll = false;
                for (row, assignment) in schedule {
                    let progress = match row.step(ctx, &node, &view, &head, &observed, assignment, root, provider_seed, publication).await {
                        Ok(progress) => progress,
                        Err(why) => Progress::Blocked { reason: why.msg },
                    };
                    // Keep verified descriptors only while this grant still needs its
                    // close signature. Completed or superseded grants must not keep
                    // retired archive extents alive on disk through open descriptors.
                    if !matches!(progress, Progress::AwaitingPanelWindow { .. } | Progress::MaterialIncomplete { .. }) {
                        row.verified.clear();
                    }
                    repoll |= progress.repoll();
                    // Old signed parents can legitimately report Reorganized every
                    // poll. Only a change *during this pass* warrants an immediate retry.
                    immediate = observed_new_tip(&progress, tip);
                    if !immediate && (matches!(&progress, Progress::Blocked { .. }) || last_probe.elapsed() >= POLL_INTERVAL) {
                        immediate = worker_sink(&node).await.is_ok_and(|now| now != tip);
                        last_probe = Instant::now();
                    }
                    if row.last_progress.as_ref() != Some(&progress) {
                        if !publication.current(&node).await? {
                            return Err(error("PANEL publication changed before reporting provider progress"));
                        }
                        println!("{}", serde_json::json!({"worker":"panel_provider","assignment":assignment,
                            "tip":tip,"result":progress}));
                        row.last_progress = Some(progress);
                    }
                    if immediate {
                        repoll = true;
                        break;
                    }
                }
                Ok::<_, CliError>(())
            }.await;
            match result {
                Ok(()) => last_view = Some(observed),
                Err(why) => {
                    last_view = None;
                    immediate = worker_sink(&node).await.is_ok_and(|now| now != tip);
                    if last_warning.is_none_or(|at| at.elapsed() >= Duration::from_secs(30)) {
                        eprintln!("PANEL provider observation blocked: {}", why.msg);
                        last_warning = Some(Instant::now());
                    }
                }
            }
        }
    }
}

impl Row {
    // Reuse the normal submission check before opening a signing intent.
    // A transient miss on the current template does not expire the parent.
    async fn due_review(
        &self, node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1, head: &RpcHeader,
        observed: &View, close: Hash64, blue: u64, release: u64, signed: Option<&[u8]>, check_room: bool,
    ) -> Result<Option<kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake>, CliError> {
        let bytes = unchanged_fee(&self.funding, self.funding_digest)?;
        let fee: Funding = serde_json::from_slice(&bytes).map_err(error)?;
        let block = fee_template(node, &fee).await?;
        let header = &block.header;
        let selected = (head.hash, head.blue_score, head.daa_score);
        if !panel_window(observed, selected, header, blue, release, self.until)? {
            return Ok(None);
        }
        let review = selected_panel_intake(node, &view.state, head, close, header.daa_score, signed).await?;
        review.check_close_template(header).map_err(error)?;
        if check_room && node.params.net.to_string() == "testnet-12" {
            // The same carrier encoder and fixed-width signatures give
            // the exact payload length. Only the signed bytes may be funded.
            let placeholder;
            let payload = match signed {
                Some(bytes) => bytes,
                None => {
                    let policy = kaspa_consensus_core::palw_tb1::panel_policy::public_panel_policy_by_id(&node.params, review.policy)
                        .map_err(error)?;
                    let signature = libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature::new([0; 4627]);
                    placeholder = policy.carrier(close, &vec![(Hash64::default(), &signature); review.rows.len()]);
                    placeholder.as_slice()
                }
            };
            misaka_cli::paid_registration::template_mass::carrier(&node.params, &block, &fee, payload, &[], &[])
                .map_err(error)?;
        }
        if worker_view(node).await? != *observed {
            return Err(error("PANEL virtual parents or clock changed during intake review"));
        }
        Ok(Some(review))
    }

    async fn step(
        &mut self, ctx: &Ctx, node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1,
        head: &RpcHeader, observed: &View, assignment: Option<Hash64>, archives: &Path, provider_seed: &Path,
        publication: &selected_replay::Review,
    ) -> Result<Progress, CliError> {
        unchanged_fee(&self.funding, self.funding_digest)?;
        let packet_path = self.directory.join("packet.json");
        let signed_path = self.directory.join("assignments.borsh");
        if let Some(plan) = read_json::<SigningPlan>(&self.directory.join("signing-plan.json"), 64 << 10)? {
            if plan.version != 1 || plan.params != node.params.consensus_params_id()
                || plan.consensus_schedule != node.params.consensus_schedule_id()
                || plan.isolated_profile != node.params.isolated_gc2_profile().map(|profile| profile.id())
                || self.binding.as_ref().is_some_and(|binding| *binding != plan.binding)
            {
                return Err(error("saved PANEL signing plan differs from its original binding or consensus profile"));
            }
        }
        if let Some(binding) = self.binding.clone() {
            if assignment != Some(binding.assignment) {
                self.verified.clear();
                return Ok(Progress::Reorganized { original_parent: binding.pinned_block, current_tip: head.hash });
            }
            let signed = sealed(&signed_path, 128 << 10)?;
            let packet = sealed(&packet_path, 512 << 10)?;
            if let Some(packet) = packet {
                let stage: SignedStage = serde_json::from_slice(&packet).map_err(error)?;
                let signed = signed.as_deref().ok_or_else(|| error("funded PANEL packet lost its signed assignments"))?;
                let native = validate_stage(&binding, &stage, signed)?;
                if let Some(progress) = observe_saved(node, view, head, &binding, &native).await? {
                    return Ok(progress);
                }
                // Completed legacy and new packets share this exact-byte path.
                // No signer, provider key, new plan or funding call is required.
                if head.hash == binding.pinned_block {
                    match window_hint(head.blue_score, head.daa_score, binding.panel_blue, binding.release_daa, self.until) {
                        Window::Expired(deadline) => return Ok(Progress::DeadlineExpired { deadline }),
                        Window::Before | Window::Due => (),
                    }
                    if self.due_review(node, view, head, observed, binding.exec_close, binding.panel_blue, binding.release_daa, Some(signed), false).await?.is_none() {
                        return Ok(Progress::AwaitingPanelWindow { close_blue: binding.panel_blue });
                    }
                    if worker_sink(node).await? != head.hash {
                        return Ok(Progress::Reorganized { original_parent: binding.pinned_block, current_tip: worker_sink(node).await? });
                    }
                    return self.submit_completed(node, publication, &stage, &native, false).await;
                }
            }
            if head.hash != binding.pinned_block {
                let old = read_with_transport_retry(|| node.client.get_block(binding.pinned_block, false)).await.map_err(error)?;
                if old.header.hash != binding.pinned_block
                    || !old.verbose_data.is_some_and(|v| v.hash == binding.pinned_block && v.is_chain_block)
                {
                    return Ok(Progress::Reorganized { original_parent: binding.pinned_block, current_tip: head.hash });
                }
                return Ok(match window_hint(head.blue_score, head.daa_score, binding.panel_blue, binding.release_daa, self.until) {
                    Window::Expired(deadline) => Progress::DeadlineExpired { deadline },
                    _ => Progress::Reorganized { original_parent: binding.pinned_block, current_tip: head.hash },
                });
            }
        }
        let Some(assignment) = assignment else {
            return Ok(if head.daa_score >= self.until {
                Progress::DeadlineExpired { deadline: Deadline::LocalWatch }
            } else { Progress::AwaitingAssignment });
        };
        let close = match selected_replay::exec_close(node, &view.state, assignment, self.binding.as_ref().map(|v| v.exec_close)).await {
            Ok(Some(close)) => close,
            Ok(None) => return Ok(if head.daa_score >= self.until {
                Progress::DeadlineExpired { deadline: Deadline::LocalWatch }
            } else { Progress::AwaitingExec }),
            Err(why) if why.code == crate::exit::PAID_WINDOW_EXPIRED => {
                return Ok(Progress::DeadlineExpired { deadline: Deadline::ExecPublication });
            }
            Err(why) => return Err(why),
        };
        let receipt = view.state.tb1_exec_close_receipt(close).ok_or_else(|| error("missing provider EXEC receipt"))?;
        let rounds = view.state.tb1_prepared_mining_pair(receipt.preparation, view.parent).map_err(error)?
            .ok_or_else(|| error("missing provider PREPARED mining pair"))?;
        let panel = rounds.panel();
        let selected = view.state.tb1_common_prepared_epoch(receipt.preparation).map_err(error)?
            .is_some_and(|epoch| epoch.has_selected_joint());
        if let Window::Expired(deadline) = opening_hint(selected, head.blue_score, head.daa_score, panel.close_blue_score, panel.release_from_daa, self.until) {
            self.verified.clear();
            return Ok(Progress::DeadlineExpired { deadline });
        }
        if view.state.tb1_exec_certificate(close).is_none() {
            self.verified.clear();
            return Ok(Progress::AwaitingCertificate);
        }
        let review = selected_panel_intake(node, &view.state, head, close, head.daa_score, None).await?;
        if review.edge.map_or(review.target_blue, |e| e.floor) != panel.close_blue_score { return Err(error("provider close differs from selected PREPARED")); }
        if review.rows.len() > kaspa_consensus_core::palw_tb1::panel_policy::MAX_ORIGINALS {
            return Err(error("PANEL provider intake exceeds archive verification capacity"));
        }
        self.verified.retain(|claim, entry| entry.authority.close == close && entry.authority.policy == review.policy
            && review.rows.iter().any(|(_, admitted, row)| admitted == claim && row.original_block == entry.authority.original));
        let already_signed = sealed(&signed_path, 128 << 10)?.is_some();
        let mut missing = 0;
        let mut materials = Vec::with_capacity(review.rows.len());
        let mut supplied = Vec::with_capacity(review.rows.len());
        for (slot, claim, row) in &review.rows {
            let directory = archives.join(claim.to_string()).join(row.original_block.to_string());
            let Some(bytes) = regular_bytes(&directory.join("manifest.json"), 4096)? else {
                self.verified.remove(claim);
                missing += 1;
                continue;
            };
            let manifest_digest = digest(&bytes);
            materials.push((*claim, row.original_block, manifest_digest));
            if already_signed { continue; }
            payload_retirement::require_available(&directory, *claim).map_err(error)?;
            if !view.state.qf1_panel_intake_slot_matches(close, *slot, *claim, row.original_block) {
                self.verified.remove(claim);
                missing += 1;
                continue;
            }
            if !view.state.qf1_material_required_at_tip(*claim).map_err(error)? {
                self.verified.remove(claim);
                return Err(error("selected Original no longer has a live material duty"));
            }
            let authority = ArchiveAuthority {
                genesis: node.params.genesis.hash, policy: review.policy, close, slot: *slot,
                original: row.original_block, registration: row.registration, funding: row.funding_ref, deadline: row.deadline,
                cache_until: view.state.qf1_local_evidence_policy(*claim).and_then(|_| view.state.qf1_hard_end(*claim)),
            };
            if let Some(entry) = self.verified.get(claim)
                && entry.authority == authority && entry.manifest == manifest_digest
                && entry.files.iter().all(ArchiveExtent::unchanged)
            {
                supplied.push(entry.material);
                continue;
            }
            self.verified.remove(claim);
            let manifest: ProviderArchiveV1 = serde_json::from_slice(&bytes).map_err(error)?;
            let mut files = vec![ArchiveExtent::open(directory.clone(), None)?];
            for (suffix, file) in [("jsonl", Some(&manifest.journal)), ("tiles", manifest.tiles.as_ref())] {
                if let Some(file) = file {
                    files.push(ArchiveExtent::open(directory.join(format!("original-{claim}.{suffix}")), Some(file.bytes))?);
                }
            }
            // No durable signing intent exists while payloads are being read.
            let material = validate_panel_archive(node, view, head, close, *slot, *claim, row.original_block,
                &directory, manifest).await?;
            if !files.iter().all(ArchiveExtent::unchanged)
                || regular_bytes(&directory.join("manifest.json"), 4096)?.as_deref() != Some(bytes.as_slice())
            {
                return Err(error("PANEL archive changed during verification"));
            }
            self.verified.insert(*claim, VerifiedArchive { authority, manifest: manifest_digest, material, files });
            supplied.push(material);
        }
        if missing != 0 { return Ok(Progress::MaterialIncomplete { missing_archives: missing }); }
        if review.edge.is_some_and(|e| !e.due) {
            return Ok(Progress::AwaitingPanelWindow { close_blue: panel.close_blue_score });
        }
        let target = review.target_blue;
        let Some(candidate) = self.due_review(node, view, head, observed, close, target, panel.release_from_daa, None, !already_signed && self.binding.is_none()).await? else {
            return Ok(Progress::AwaitingPanelWindow { close_blue: panel.close_blue_score });
        };
        if candidate.edge != review.edge || candidate.policy != review.policy || candidate.rows != review.rows || candidate.committed_root != review.committed_root {
            return Err(error("PANEL candidate differs from the archived intake"));
        }

        if worker_sink(node).await? != head.hash {
            return Ok(Progress::Reorganized { original_parent: head.hash, current_tip: worker_sink(node).await? });
        }
        if !already_signed {
            for (claim, original, manifest_digest) in &materials {
                let directory = archives.join(claim.to_string()).join(original.to_string());
                payload_retirement::require_available(&directory, *claim).map_err(error)?;
                if !self.verified.get(claim).is_some_and(|entry| entry.files.iter().all(ArchiveExtent::unchanged))
                    || regular_bytes(&directory.join("manifest.json"), 4096)?.is_none_or(|bytes| digest(&bytes) != *manifest_digest)
                {
                    self.verified.remove(claim);
                    return Err(error("PANEL archive changed before signing"));
                }
            }
        }
        let expected = Binding {
            genesis: node.params.genesis.hash, assignment, pinned_block: head.hash, source_parent: view.parent,
            exec_close: close, panel_blue: target, release_daa: panel.release_from_daa,
            watch_until_daa: self.until, funding_digest: self.funding_digest, fee_point: self.fee_point,
        };
        let policy = kaspa_consensus_core::palw_tb1::panel_policy::public_panel_policy_by_id(&node.params, review.policy).map_err(error)?;
        let plan = SigningPlan {
            version:1, binding:expected.clone(), params:node.params.consensus_params_id(),
            consensus_schedule:node.params.consensus_schedule_id(),
            isolated_profile:node.params.isolated_gc2_profile().map(|profile| profile.id()),
            parent_blue:head.blue_score, parent_daa:head.daa_score, policy:review.policy,
            provider_key:digest(&policy.material_provider), archives:archives.canonicalize().map_err(error)?, materials,
        };
        // Public plan precedes the binding and every intent. A legacy incomplete
        // binding cannot be retroactively classified as an unstarted signer.
        if !publication.current(node).await? { return Err(error("PANEL publication changed before signing")); }
        let journal = provider_journal(&self.directory, self.binding.is_some(), &plan)?;
        retain(&self.directory.join("binding.json"), &expected)?;
        self.binding = Some(expected.clone());
        if !already_signed {
            match journal.begin::<Vec<u8>>("assignments", &plan, 768 << 10)? {
                signing_journal::Step::Saved(bytes) => {
                    super::super::persist_new(&signed_path, |file| file.write_all(&bytes).map_err(error))?;
                }
                signing_journal::Step::Fresh(pending) => {
                    sign_panel_assignments(node, view, head, close, review, supplied, provider_seed, &signed_path).await?;
                    let bytes = regular_bytes(&signed_path, 128 << 10)?.ok_or_else(|| error("signed PANEL output was not retained"))?;
                    pending.complete(&bytes)?;
                }
            }
        }
        let signed = sealed(&signed_path, 128 << 10)?.ok_or_else(|| error("missing prepared PANEL assignments"))?;
        let mut fresh = false;
        if sealed(&packet_path, 512 << 10)?.is_none() {
            let Some(funding_review) = self.due_review(node, view, head, observed, close, target, panel.release_from_daa, Some(&signed), true).await? else {
                return Ok(Progress::AwaitingPanelWindow { close_blue: panel.close_blue_score });
            };
            if funding_review.edge != candidate.edge || funding_review.review_daa != candidate.review_daa || funding_review.committed_root != candidate.committed_root
                || funding_review.policy != candidate.policy || funding_review.rows != candidate.rows || worker_sink(node).await? != head.hash {
                return Err(error("PANEL candidate changed before funding"));
            }
            let request = serde_json::json!({"plan":signing_journal::digest(&plan)?,"assignments":digest(&signed),
                "funding":self.funding_digest,"fee":self.fee_point});
            if !publication.current(node).await? { return Err(error("PANEL publication changed before funding")); }
            match journal.begin::<SignedStage>("funding", &request, 768 << 10)? {
                signing_journal::Step::Saved(stage) => write_new_json(&packet_path, &stage)?,
                signing_journal::Step::Fresh(pending) => {
                    fund_panel_close(ctx, head.hash, &signed_path, &self.funding, &packet_path).await?;
                    let stage: SignedStage = read_json(&packet_path, 512 << 10)?
                        .ok_or_else(|| error("funded PANEL output was not retained"))?;
                    pending.complete(&stage)?;
                    fresh = true;
                }
            }
        }
        let packet = sealed(&packet_path, 512 << 10)?.ok_or_else(|| error("missing funded PANEL packet"))?;
        let stage: SignedStage = serde_json::from_slice(&packet).map_err(error)?;
        let native = validate_stage(&expected, &stage, &signed)?;
        self.submit_completed(node, publication, &stage, &native, fresh).await
    }

    async fn submit_completed(
        &self, node: &wallet::NodeView, publication: &selected_replay::Review,
        stage: &SignedStage, native: &[Transaction], fresh: bool,
    ) -> Result<Progress, CliError> {
        let transaction = native.first().ok_or_else(|| error("completed PANEL packet has no transaction"))?.id();
        let mut dispatch = selected_replay::Dispatch::open(&self.directory.join("packet.json"), self.until)?;
        provider_result(transaction, dispatch.panel(node, publication, stage, fresh).await?)
    }
}

fn provider_result(transaction: Hash64, result: Submission) -> Result<Progress, CliError> {
    match result {
        Submission::Complete => Ok(Progress::Submitted { transaction }),
        Submission::DispatchWait(Some(_)) => Ok(Progress::SubmissionUnconfirmed { transaction }),
        Submission::DispatchWait(None) => Ok(Progress::AwaitingSelectedReceipt { transaction }),
        _ => Err(error("unexpected Original clock response to PANEL submission")),
    }
}

fn unchanged_fee(path: &Path, expected: Hash64) -> Result<Vec<u8>, CliError> {
    let bytes = regular_bytes(path, 64 << 10)?.ok_or_else(|| error("authorized PANEL fee disappeared"))?;
    if digest(&bytes) != expected { return Err(error("authorized PANEL fee file changed")); }
    Ok(bytes)
}

fn validate_stage(binding: &Binding, stage: &SignedStage, signed: &[u8]) -> Result<Vec<Transaction>, CliError> {
    let native = stage.transactions.iter().cloned().map(Transaction::try_from)
        .collect::<Result<Vec<_>, _>>().map_err(error)?;
    let [tx] = native.as_slice() else { return Err(error("provider outbox must contain one PANEL transaction")); };
    let payload_close = tx.payload.strip_prefix(kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG)
        .and_then(|bytes| bytes.first_chunk::<64>()).copied().map(Hash64::from_bytes);
    if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || payload_close != Some(binding.exec_close) || stage.genesis != binding.genesis || stage.pinned_block != binding.pinned_block
        || stage.source_parent != binding.source_parent || stage.common_panel_close != Some(binding.exec_close)
        || stage.g14_approval.is_some() || stage.public_final.is_some()
        || tx.payload != signed || !matches!(tx.inputs.as_slice(), [input] if input.previous_outpoint == binding.fee_point)
    {
        return Err(error("saved PANEL transaction differs from its original authority or signatures"));
    }
    Ok(native)
}

fn selected_receipt(receipt_close: Option<Hash64>, close: Hash64, body_matches: bool) -> bool {
    receipt_close == Some(close) && body_matches
}

/// The close is valid only as a direct selected child of the signed parent.
enum CloseLookup {
    Block(Hash64),
    ChildOf(Hash64),
}

fn close_lookup(binding: &Binding, head: (Hash64, u64), committed_parent: Option<(Hash64, u64)>) -> Option<CloseLookup> {
    if head.1 < binding.panel_blue { return None; }
    if head.1 == binding.panel_blue { return Some(CloseLookup::Block(head.0)); }
    if let Some((parent, blue)) = committed_parent && blue == binding.panel_blue {
        return Some(CloseLookup::Block(parent));
    }
    Some(CloseLookup::ChildOf(binding.pinned_block))
}

async fn observe_saved(
    node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1, head: &RpcHeader,
    binding: &Binding, native: &[Transaction],
) -> Result<Option<Progress>, CliError> {
    let parent = view.state.last_point().map(|point| (point.block, point.blue_score));
    let Some(lookup) = close_lookup(binding, (head.hash, head.blue_score), parent) else { return Ok(None); };
    let block = match lookup {
        CloseLookup::Block(block) => block,
        CloseLookup::ChildOf(signed_parent) => {
            // Start at the signed parent. The first addition identifies its selected
            // child even when the provider has been offline for many response pages.
            let parent = read_with_transport_retry(|| node.client.get_block(signed_parent, false)).await.map_err(error)?;
            let verbose = parent.verbose_data.ok_or_else(|| error("missing provider pinned parent ancestry"))?;
            if parent.header.hash != binding.pinned_block || verbose.hash != binding.pinned_block {
                return Err(error("provider pinned parent response differs from its hash"));
            }
            if !verbose.is_chain_block {
                return Ok(Some(Progress::Reorganized { original_parent: binding.pinned_block, current_tip: head.hash }));
            }
            let path = read_with_transport_retry(|| node.client.get_virtual_chain_from_block(signed_parent, false, None))
                .await.map_err(error)?;
            if !path.removed_chain_block_hashes.is_empty() {
                return Ok(Some(Progress::Reorganized { original_parent: binding.pinned_block, current_tip: head.hash }));
            }
            let Some(child) = path.added_chain_block_hashes.first() else {
                return Ok(Some(Progress::AcceptanceUnobserved { close_blue: binding.panel_blue }));
            };
            *child
        }
    };
    let rpc = read_with_transport_retry(|| node.client.get_block(block, false)).await.map_err(error)?;
    let verbose = rpc.verbose_data.ok_or_else(|| error("missing selected provider close ancestry"))?;
    let header = kaspa_consensus_core::header::Header::try_from(&rpc.header).map_err(error)?;
    if kaspa_consensus_core::hashing::header::hash(&header) != block || verbose.hash != block || !verbose.is_chain_block {
        return Err(error("provider close ancestry changed"));
    }
    if header.blue_score != binding.panel_blue || verbose.selected_parent_hash != binding.pinned_block
        || !header.direct_parents().contains(&binding.pinned_block)
    {
        return Ok(None);
    }
    let body = qf1_source_body(node, &view.state, block).await?;
    let body_matches = contains_signed_group(&body.transactions, native);
    let receipt_close = view.state.tb1_panel_close(block).and_then(|receipt| receipt.exec_close_for(block));
    if worker_sink(node).await? != head.hash {
        return Err(error("selected tip changed during provider acceptance review"));
    }
    if selected_receipt(receipt_close, binding.exec_close, body_matches) {
        return Ok(Some(Progress::Selected { block, transaction: native[0].id() }));
    }
    if body_matches && receipt_close.is_none() {
        return Ok(Some(Progress::BodyObserved { block }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_provider_repolls_only_unresolved_dispatch_and_never_calls_it_selected() {
        let tx = Hash64::from_u64_word(8);
        let ack = provider_result(tx, Submission::Complete).unwrap();
        let wait = provider_result(tx, Submission::DispatchWait(Some(Duration::from_secs(2)))).unwrap();
        let observing = provider_result(tx, Submission::DispatchWait(None)).unwrap();
        assert_eq!(ack, Progress::Submitted { transaction: tx });
        assert_eq!(observing, Progress::AwaitingSelectedReceipt { transaction: tx });
        assert!(!ack.repoll() && !observing.repoll() && wait.repoll());
        assert!(provider_result(tx, Submission::WaitFinalClock).is_err());
    }

    #[test]
    fn verified_archive_extent_rejects_mutation_and_same_size_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let payload = directory.path().join("payload");
        fs::write(&payload, b"original").unwrap();
        let verified = ArchiveExtent::open(payload.clone(), Some(8)).unwrap();
        assert!(verified.unchanged());

        let replacement = directory.path().join("replacement");
        fs::write(&replacement, b"original").unwrap();
        fs::rename(replacement, &payload).unwrap();
        assert!(!verified.unchanged());

        let verified = ArchiveExtent::open(payload.clone(), Some(8)).unwrap();
        fs::write(&payload, b"longer payload").unwrap();
        assert!(!verified.unchanged());
    }

    fn binding() -> Binding {
        let id = Hash64::from_u64_word;
        Binding {
            genesis: id(1), assignment: id(2), pinned_block: id(3), source_parent: id(4),
            exec_close: id(5), panel_blue: 20, release_daa: 15, watch_until_daa: 30,
            funding_digest: id(6), fee_point: TransactionOutpoint { transaction_id: id(7), index: 0 },
        }
    }

    #[test]
    fn provider_cannot_pin_a_replacement_successor_after_signing() {
        let dir = tempfile::tempdir().unwrap();
        let packet = dir.path().join("packet.json");
        let state = kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis();
        let binding = binding();
        let params = crate::paid_submission::assignment::test_params(binding.genesis);
        let next = Assignment::Successor { successor_of: Hash64::from_u64_word(9) };
        assert_eq!(provider_assignment(next, None, &state, &params, &packet).unwrap(), None);
        assert!(provider_assignment(next, Some(&binding), &state, &params, &packet).is_err());
        let exact = Assignment::Exact(binding.assignment);
        assert_eq!(provider_assignment(exact, Some(&binding), &state, &params, &packet).unwrap(), Some(binding.assignment));
        assert!(provider_assignment(Assignment::Exact(Hash64::default()), Some(&binding), &state,
            &params, &packet).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn due_and_live_grants_precede_saved_observations() {
        let b = binding();
        let assignment = Some(b.assignment);
        let tip = b.pinned_block;
        let due = priority(assignment, None, tip, Some(Window::Due));
        let live = priority(assignment, None, tip, Some(Window::Before));
        assert_eq!(due, priority(assignment, Some(&b), tip, Some(Window::Due)));
        assert!(due < live);
        assert!(live < priority(assignment, Some(&b), b.source_parent, Some(Window::Due)));
        assert!(live < priority(None, None, tip, None));
        assert!(live < priority(assignment, None, tip, Some(Window::Expired(Deadline::PanelClose))));
    }

    #[test]
    fn stale_saved_parent_does_not_force_a_retry_loop() {
        let b = binding();
        let progress = Progress::Reorganized { original_parent: b.source_parent, current_tip: b.pinned_block };
        assert!(!observed_new_tip(&progress, b.pinned_block));
        assert!(observed_new_tip(&progress, b.source_parent));
    }

    #[tokio::test]
    async fn receipts_during_review_coalesce_into_one_immediate_pass() {
        let completed = tokio::sync::Notify::new();
        completed.notify_one();
        completed.notify_one();
        assert!(wait_for_receipt(&completed, Duration::ZERO).await);
        assert!(!wait_for_receipt(&completed, Duration::ZERO).await);
    }

    #[test]
    fn authority_rejects_other_genesis_and_repeated_assignments() {
        let id = Hash64::from_u64_word;
        let mut authority = Authority { genesis: id(1), entries: vec![Grant {
            assignment: Assignment::Exact(id(2)), funding: PathBuf::from("fee.json"), watch_until_daa: 30,
        }] };
        assert!(authority.validate(id(1)).is_ok());
        assert!(authority.validate(id(3)).is_err());
        authority.entries.push(Grant {
            assignment: Assignment::Exact(id(2)), funding: PathBuf::from("other.json"), watch_until_daa: 40,
        });
        assert!(authority.validate(id(1)).is_err());
    }

    #[test]
    fn distinct_assignments_cannot_spend_the_same_authorized_fee() {
        use libcrux_ml_dsa::ml_dsa_87;
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        let seed_path = dir.path().join("payer.seed");
        fs::write(&seed_path, [42u8; 32]).unwrap();
        let key = ml_dsa_87::generate_key_pair([42; 32]);
        let owner = kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_ref());
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&owner.as_bytes());
        let fee = serde_json::json!({
            "point": TransactionOutpoint::new(id(7), 0),
            "output": {"value": 1_000_000, "scriptPublicKey": script},
            "accepting_daa": 1, "payer_seed": seed_path, "fee_cap": 100_000,
        });
        fs::write(dir.path().join("fee.json"), serde_json::to_vec(&fee).unwrap()).unwrap();
        let authority = serde_json::json!({"genesis": id(1), "entries": [
            {"assignment": id(2), "funding": "fee.json", "watch_until_daa": 20},
            {"assignment": id(3), "funding": "fee.json", "watch_until_daa": 30},
        ]});
        let authority_path = dir.path().join("authority.json");
        fs::write(&authority_path, serde_json::to_vec(&authority).unwrap()).unwrap();
        let rejected = Worker::open(&authority_path, dir.path(), id(1)).err().unwrap();
        assert_eq!(rejected.msg, "initial authorizations reuse one fee input");
        assert!(!dir.path().join(".panel-close").exists());
    }

    #[test]
    fn fee_file_mutation_cannot_replace_the_initial_authority() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fee.json");
        fs::write(&path, b"initial authority bytes").unwrap();
        let expected = digest(b"initial authority bytes");
        unchanged_fee(&path, expected).unwrap();
        fs::write(&path, b"changed fee output or ceiling").unwrap();
        assert!(unchanged_fee(&path, expected).is_err());
    }

    #[test]
    fn restart_retains_original_parent_fee_and_window_without_replacing_journal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("binding.json");
        let original = binding();
        retain(&path, &original).unwrap();
        let bytes = fs::read(&path).unwrap();
        retain(&path, &original).unwrap();
        let reopened: Binding = read_json(&path, 4096).unwrap().unwrap();
        assert_eq!(reopened, original);
        for changed in [
            Binding { pinned_block: Hash64::from_u64_word(8), ..original.clone() },
            Binding { exec_close: Hash64::from_u64_word(8), ..original.clone() },
            Binding { funding_digest: Hash64::from_u64_word(8), ..original.clone() },
            Binding { release_daa: 40, ..original.clone() },
        ] {
            assert!(retain(&path, &changed).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn sealed_signatures_reject_changed_or_missing_bytes_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assignments.borsh");
        fs::write(&path, b"original signed bytes").unwrap();
        assert_eq!(sealed(&path, 128).unwrap().unwrap(), b"original signed bytes");
        assert_eq!(sealed(&path, 128).unwrap().unwrap(), b"original signed bytes");
        fs::write(&path, b"replacement signatures").unwrap();
        assert!(sealed(&path, 128).is_err());
        fs::remove_file(&path).unwrap();
        assert!(sealed(&path, 128).is_err());
    }

    #[test]
    fn stale_panel_template_after_same_sink_merge_requires_a_retry() {
        use kaspa_consensus_core::header::Header;
        let [tip, side] = [1, 2].map(Hash64::from_u64_word);
        let head = (tip, 18, 10);
        let before = View::new(tip, 10, vec![tip]);
        let after = View::new(tip, 10, vec![side, tip]);
        let mut cached = Header::from_precomputed_hash(Hash64::default(), vec![tip]);
        cached.blue_score = 19;
        cached.daa_score = 10;
        assert!(!panel_window(&before, head, &cached, 20, 15, 30).unwrap());
        let failure = panel_window(&after, head, &cached, 20, 15, 30).unwrap_err();
        assert!(Progress::Blocked { reason: failure.msg }.repoll());
        assert!(panel_window(&after, head, &cached, 19, 15, 30).is_err());
        let mut fresh = Header::from_precomputed_hash(Hash64::default(), vec![tip, side]);
        fresh.blue_score = 20;
        fresh.daa_score = 10;
        assert!(panel_window(&after, head, &fresh, 20, 15, 30).unwrap());
        assert!(!panel_window(&after, head, &fresh, 19, 15, 30).unwrap());
    }

    #[test]
    fn panel_checks_the_actual_merge_clock_before_signing_funding_or_retry() {
        assert!(candidate_due((131_035, 32_129), (131_037, 32_130), 131_037, 32_131, 32_135));
        assert!(candidate_due((18, 10), (20, 10), 20, 15, 30));
        assert!(candidate_due((19, 10), (20, 11), 20, 15, 30));
        for next in [(19, 10), (21, 10), (20, 9), (20, 15)] {
            assert!(!candidate_due((18, 10), next, 20, 15, 30));
        }
        assert!(!candidate_due((19, 10), (20, 11), 20, 15, 11));
        assert!(!candidate_due((20, 10), (20, 11), 20, 15, 30));
    }

    #[test]
    fn operator_watch_limit_never_extends_the_selected_panel_contract() {
        assert_eq!(opening_hint(true, 30, 10, 20, 15, 30), Window::Due);
        assert_eq!(opening_hint(false, 30, 10, 20, 15, 30), Window::Expired(Deadline::PanelClose));
        assert_eq!(opening_hint(true, 30, 15, 20, 15, 30), Window::Expired(Deadline::PanelRelease));
        assert_eq!(opening_hint(true, 30, 10, 20, 15, 10), Window::Expired(Deadline::LocalWatch));
        assert_eq!(window_hint(18, 10, 20, 15, 30), Window::Before);
        assert_eq!(window_hint(19, 10, 20, 15, 30), Window::Due);
        assert_eq!(window_hint(20, 10, 20, 15, u64::MAX), Window::Expired(Deadline::PanelClose));
        assert_eq!(window_hint(19, 15, 20, 15, u64::MAX), Window::Expired(Deadline::PanelRelease));
        assert_eq!(window_hint(19, 10, 20, 15, 10), Window::Expired(Deadline::LocalWatch));
    }

    #[test]
    fn a_late_provider_restart_locates_the_child_of_its_original_signed_parent() {
        let saved = binding();
        let id = Hash64::from_u64_word;
        let target = saved.panel_blue;
        assert!(close_lookup(&saved, (id(80), target - 1), None).is_none());
        assert!(matches!(close_lookup(&saved, (id(81), target), None), Some(CloseLookup::Block(h)) if h == id(81)));
        assert!(matches!(close_lookup(&saved, (id(82), target + 1), Some((id(81), target))),
            Some(CloseLookup::Block(h)) if h == id(81)));
        assert!(matches!(close_lookup(&saved, (id(90), target + 5000), Some((id(89), target + 4999))),
            Some(CloseLookup::ChildOf(h)) if h == saved.pinned_block));
    }

    #[test]
    fn body_observation_and_wrong_receipt_are_not_selected_acceptance() {
        let close = Hash64::from_u64_word(1);
        assert!(!selected_receipt(None, close, true));
        assert!(!selected_receipt(Some(Hash64::from_u64_word(2)), close, true));
        assert!(!selected_receipt(Some(close), close, false));
        assert!(selected_receipt(Some(close), close, true));
    }

    #[test]
    fn provider_outbox_has_one_live_writer_and_reopens_after_release() {
        let dir = tempfile::tempdir().unwrap();
        let first = lease(dir.path()).unwrap();
        assert!(lease(dir.path()).is_err());
        drop(first);
        assert!(lease(dir.path()).is_ok());
    }

    fn signing_plan() -> SigningPlan {
        let id = Hash64::from_u64_word;
        SigningPlan {
            version:1, binding:binding(), params:kaspa_hashes::Hash::from_bytes([8;32]), consensus_schedule:kaspa_hashes::Hash::from_bytes([9;32]), isolated_profile:Some(id(10)),
            parent_blue:19, parent_daa:10, policy:id(11), provider_key:id(12),
            archives:PathBuf::from("/original/archives"), materials:vec![(id(13), id(14), id(15))],
        }
    }

    #[test]
    fn legacy_provider_binding_or_assignments_cannot_be_upgraded_to_a_fresh_signer() {
        let dir = tempfile::tempdir().unwrap();
        let plan = signing_plan();
        retain(&dir.path().join("binding.json"), &plan.binding).unwrap();
        for has_assignments in [false, true] {
            if has_assignments { fs::write(dir.path().join("assignments.borsh"), b"old signed assignments").unwrap(); }
            let why = provider_journal(dir.path(), true, &plan).err().unwrap();
            assert!(why.msg.contains("legacy PANEL binding"));
            assert!(!dir.path().join("signing-plan.json").exists());
            assert!(!dir.path().join("signing").exists());
        }
        assert_eq!(fs::read(dir.path().join("assignments.borsh")).unwrap(), b"old signed assignments");
    }

    #[test]
    fn provider_restart_keeps_completed_assignments_and_allows_only_an_unstarted_fee_stage() {
        let dir = tempfile::tempdir().unwrap();
        let plan = signing_plan();
        let journal = provider_journal(dir.path(), false, &plan).unwrap();
        retain(&dir.path().join("binding.json"), &plan.binding).unwrap();
        let signing_journal::Step::<Vec<u8>>::Fresh(pending) = journal.begin("assignments", &plan, 8192).unwrap()
            else { panic!("fresh"); };
        let bytes = vec![9u8, 2, 255, 7];
        fs::write(dir.path().join("assignments.borsh"), &bytes).unwrap();
        pending.complete(&bytes).unwrap(); // Fault: completed assignments, fee signing not yet started.
        drop(journal);
        let reopened = provider_journal(dir.path(), true, &plan).unwrap();
        let signing_journal::Step::<Vec<u8>>::Saved(restored) = reopened.begin("assignments", &plan, 8192).unwrap()
            else { panic!("must reuse original signature"); };
        assert_eq!(restored, bytes);
        let request = serde_json::json!({"plan":signing_journal::digest(&plan).unwrap(),"signed":digest(&restored)});
        let signing_journal::Step::<Vec<u8>>::Fresh(fee) = reopened.begin("funding", &request, 8192).unwrap()
            else { panic!("fee was never started"); };
        drop(fee); // The process may have signed: restart must stop here.
        assert!(provider_journal(dir.path(), true, &plan).unwrap().begin::<Vec<u8>>("funding", &request, 8192).is_err());
        let signing_journal::Step::<Vec<u8>>::Saved(restored) = reopened.begin("assignments", &plan, 8192).unwrap()
            else { panic!("assignment remains completed"); };
        assert_eq!(restored, bytes);
    }

    #[test]
    fn provider_partial_restart_cannot_move_parent_clock_profile_material_or_key() {
        let dir = tempfile::tempdir().unwrap();
        let plan = signing_plan();
        provider_journal(dir.path(), false, &plan).unwrap();
        let bytes = fs::read(dir.path().join("signing-plan.json")).unwrap();
        let mut changes = Vec::new();
        let mut change = plan.clone(); change.binding.pinned_block = Hash64::from_u64_word(16); changes.push(change);
        let mut change = plan.clone(); change.parent_daa += 1; changes.push(change);
        let mut change = plan.clone(); change.isolated_profile = None; changes.push(change);
        let mut change = plan.clone(); change.materials[0].2 = Hash64::from_u64_word(17); changes.push(change);
        let mut change = plan.clone(); change.provider_key = Hash64::from_u64_word(18); changes.push(change);
        let mut change = plan.clone(); change.binding.release_daa += 1; changes.push(change);
        for changed in changes {
            assert!(provider_journal(dir.path(), true, &changed).is_err());
            assert_eq!(fs::read(dir.path().join("signing-plan.json")).unwrap(), bytes);
        }
    }

}
