//! Explicit read-only verification against the selected provider.
//! No observer copy is promoted. Only the old, separately leased ordinary
//! cache may be retired, after the two original chain checks.
use super::{accepted_panel_policy_context, error, qf1_source_body, selected_carriage, worker_sink};
use crate::{
    CliError, CliResult,
    node::Ctx,
    wallet::{self, NodeView},
};
use kaspa_consensus_core::{
    Hash64,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
    palw_tb1::{panel_policy::public_panel_policy_by_id, qf1_terminal_carrier::HistoryWork},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87;
use misaka_cli::paid_hex64::{randomness, seed};
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::payload_retirement;
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::{
    ProviderArchiveV1, exchange,
    transport::{ArchiveSession, SignedArchiveMessage, Signer},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(clap::Args, Debug)]
pub struct Args {
    #[arg(long)]
    genesis: Hash64,
    #[arg(long)]
    claim: Hash64,
    #[command(subcommand)]
    action: Action,
}
#[derive(clap::Subcommand, Debug)]
enum Action {
    /// Serve the promoted archive read-only to independent observers. No owner key is required to fetch.
    Serve {
        #[arg(long)]
        listen: SocketAddr,
        /// The regular PANEL upload receiver's completed archive root.
        #[arg(long)]
        received_material_dir: PathBuf,
        #[arg(long)]
        provider_seed: PathBuf,
    },
    /// Serve only authenticated ranges from the provider's existing journal.
    ServeOpenings {
        #[arg(long)]
        listen: SocketAddr,
        #[arg(long)]
        material_dir: PathBuf,
        #[arg(long)]
        provider_seed: PathBuf,
        /// Serve as the selected Original Miner's registered Bond signer.
        #[arg(long)]
        miner: bool,
        /// Locally authenticated artifact for regenerating unretained tiles.
        #[arg(long)]
        model: Option<PathBuf>,
    },
    /// Check the selected provider's complete reply in private temporary space.
    Verify {
        #[arg(long, required = true)]
        provider: Vec<SocketAddr>,
        #[arg(long)]
        scratch_dir: PathBuf,
        #[arg(long)]
        max_bytes: u64,
    },
    /// Re-fetch every byte, then recheck both agreed branches before retiring the node's duplicate.
    Collect {
        /// Repeat for alternate endpoints of the same selected provider.
        #[arg(long, required = true)]
        provider: Vec<SocketAddr>,
        #[arg(long)]
        cache_root: PathBuf,
        #[arg(long)]
        max_bytes: u64,
    },
}

fn invalid(reason: impl ToString) -> io::Error {
    io::Error::other(reason.to_string())
}

struct Selected {
    chain: Hash64,
    genesis: Hash64,
    close: Hash64,
    slot: u64,
    claim: Hash64,
    work: HistoryWork,
    provider_key: Vec<u8>,
}

async fn selected(node: &NodeView, genesis: Hash64, claim: Hash64) -> Result<Selected, CliError> {
    if node.params.genesis.hash != genesis {
        return Err(error("TRACE archive genesis mismatch"));
    }
    let (view, head) = selected_carriage(node, worker_sink(node).await?).await?;
    let (original, _) = view.state.qf1_original_receipt(claim).ok_or_else(|| error("missing selected Original"))?;
    let block = qf1_source_body(node, &view.state, original).await?;
    let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| error(e.reason()))?;
    if source.reference.claim != claim {
        return Err(error("TRACE Original names a different claim"));
    }
    let close = source.reference.close;
    let slot = source.reference.slot;
    let exec = qf1_source_body(node, &view.state, close).await?;
    let (policy, chain) = accepted_panel_policy_context(&node.params, &view.state, close, head.daa_score)?;
    let provider_key = public_panel_policy_by_id(&node.params, policy).map_err(error)?.material_provider.to_vec();
    let work = HistoryWork::for_gc2_trace_archive_v3(chain, &view.state, claim, &block, &exec)
        .map_err(|e| error(format!("cannot authenticate signed TRACE contract: {e:?}")))?
        .ok_or_else(|| error("selected Original has no adopted TRACE contract"))?;
    Ok(Selected { chain: Hash64::from_bytes(chain), genesis, close, slot, claim, work, provider_key })
}

impl Selected {
    fn recheck(&self, current: &Self, manifest: &ProviderArchiveV1) -> io::Result<()> {
        current.check_manifest(manifest)?;
        if current.chain != self.chain
            || current.provider_key != self.provider_key
            || current.work.job != self.work.job
            || current.work.counts != self.work.counts
            || current.work.roots != self.work.roots
            || current.work.descriptor != self.work.descriptor
            || current.work.local_cache_until != self.work.local_cache_until
        {
            return Err(invalid("selected TRACE contract changed"));
        }
        Ok(())
    }

    fn check_manifest(&self, manifest: &ProviderArchiveV1) -> io::Result<()> {
        if (manifest.genesis, manifest.close, manifest.slot, manifest.claim, manifest.original_block)
            != (self.genesis, self.close, self.slot, self.claim, self.work.original_block)
            || manifest.tiles.is_none()
        {
            return Err(invalid("TRACE manifest does not match the selected complete Original"));
        }
        manifest.check_sizes(&self.work)
    }
}
fn names(manifest: &ProviderArchiveV1) -> io::Result<[(String, u64); 2]> {
    Ok([
        (format!("original-{}.jsonl", manifest.claim), manifest.journal.bytes),
        (format!("original-{}.tiles", manifest.claim), manifest.tiles.as_ref().ok_or_else(|| invalid("missing TRACE tiles"))?.bytes),
    ])
}
fn regular(path: &Path) -> io::Result<File> {
    let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("expected a regular TRACE file"));
    }
    Ok(file)
}
fn local_manifest(dir: &Path) -> io::Result<ProviderArchiveV1> {
    let mut bytes = Vec::new();
    regular(&dir.join("manifest.json"))?.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(invalid("oversized TRACE manifest"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}
fn configure(stream: &TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    stream.set_write_timeout(Some(Duration::from_secs(20)))
}
const REQUEST: &[u8; 8] = b"T12TRCE1";

fn serve_one(
    mut stream: TcpStream,
    scope: &Selected,
    dir: &Path,
    manifest: &ProviderArchiveV1,
    sign: Signer<'_>,
    recheck: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    configure(&stream)?;
    let mut id = [0; 8];
    stream.read_exact(&mut id)?;
    if &id != REQUEST {
        return Err(invalid("unknown TRACE read"));
    }
    for expected in [scope.genesis, scope.claim, scope.work.original_block] {
        let mut supplied = [0; 64];
        stream.read_exact(&mut supplied)?;
        if supplied != expected.as_bytes() {
            return Err(invalid("unserved TRACE scope"));
        }
    }
    let mut nonce = [0; 32];
    stream.read_exact(&mut nonce)?;
    let session = ArchiveSession::new(scope.chain, manifest, nonce)?;
    // Coordinate with the exclusive upload and GC leases. An old process
    // must not serve from a withdrawn scope after a restart or a detach.
    let _guard = serving_lease(dir, manifest)?;
    recheck()?;
    let proof = SignedArchiveMessage::read_proof(&session, sign)?;
    let json = serde_json::to_vec(manifest)?;
    if json.len() > 4096 {
        return Err(invalid("oversized TRACE manifest"));
    }
    stream.write_all(&(json.len() as u16).to_be_bytes())?;
    stream.write_all(&json)?;
    proof.write_frame(&mut stream)?;
    for (name, n) in names(manifest)? {
        let f = regular(&dir.join(name))?;
        if f.metadata()?.len() != n || io::copy(&mut f.take(n), &mut stream)? != n {
            return Err(invalid("provider archive extent changed"));
        }
    }
    Ok(())
}

fn serving_lease(dir: &Path, manifest: &ProviderArchiveV1) -> io::Result<File> {
    let guard = File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir)?;
    // SAFETY: the live file owns the descriptor for the entire read.
    if unsafe { libc::flock(guard.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    payload_retirement::require_available(dir, manifest.claim)?;
    if local_manifest(dir)? != *manifest {
        return Err(invalid("TRACE provider manifest changed"));
    }
    for (name, size) in names(manifest)? {
        if regular(&dir.join(name))?.metadata()?.len() != size {
            return Err(invalid("TRACE provider extent changed"));
        }
    }
    Ok(guard)
}

fn check_sources(providers: &[SocketAddr], isolated: bool) -> io::Result<()> {
    if !(1..=8).contains(&providers.len())
        || providers
            .iter()
            .enumerate()
            .any(|(i, p)| p.port() == 0 || (isolated && !p.ip().is_loopback()) || providers[..i].contains(p))
    {
        return Err(invalid("expected one to eight distinct TRACE endpoints, loopback only for paid Devnet"));
    }
    Ok(())
}

// The byte allowance covers all provider attempts, including a truncated or
// conflicting stream. Each candidate must supply a complete authenticated
// copy. Never combine bytes signed for different manifests.
fn copy_extent(reader: &mut impl Read, writer: &mut impl Write, size: u64, budget: &mut u64) -> io::Result<()> {
    if size > *budget {
        return Err(invalid("TRACE payload budget exhausted"));
    }
    let mut source = reader.take(size);
    let copied = io::copy(&mut source, writer);
    *budget -= size - source.limit();
    if copied? != size {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "provider returned incomplete TRACE bytes"));
    }
    Ok(())
}

fn fetch(address: SocketAddr, scope: &Selected, dir: &Path, budget: &mut u64) -> io::Result<ProviderArchiveV1> {
    super::panel_archive::tcp_meter::observe("trace-full-download", scope.genesis, scope.claim, address, configure, |stream, _| {
        fetch_into(stream, scope, dir, budget)
    })
}

fn fetch_into(mut stream: &mut (impl Read + Write), scope: &Selected, dir: &Path, budget: &mut u64) -> io::Result<ProviderArchiveV1> {
    let nonce = randomness()?;
    stream.write_all(REQUEST)?;
    for id in [scope.genesis, scope.claim, scope.work.original_block] {
        stream.write_all(id.as_byte_slice())?;
    }
    stream.write_all(&nonce)?;
    let manifest = exchange::read_manifest(&mut stream)?;
    scope.check_manifest(&manifest)?;
    let files = names(&manifest)?;
    let total = files[0].1.checked_add(files[1].1).ok_or_else(|| invalid("TRACE cache extent overflow"))?;
    if total > *budget || kaspa_utils::storage_budget::volume_free_bytes(dir).is_none_or(|free| free < total) {
        return Err(invalid("TRACE exceeds the explicit download budget or available space"));
    }
    let session = ArchiveSession::new(scope.chain, &manifest, nonce)?;
    SignedArchiveMessage::read_frame(&mut stream)?.verify_read_proof(&session, &scope.provider_key)?;
    for (name, n) in files {
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(name))?;
        copy_extent(&mut stream, &mut f, n, budget)?;
        f.sync_all()?;
    }
    manifest.validate(dir, scope.chain, &scope.work)?;
    Ok(manifest)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CacheStatus {
    Absent,
    Verified,
    Incomplete,
}

struct Cache {
    parent: PathBuf,
    active: PathBuf,
    retired: PathBuf,
    _lease: File,
}

impl Cache {
    fn open(base: &Path, scope: &Selected) -> io::Result<Self> {
        let mut parent = base.canonicalize()?;
        for component in ["gc2-ordinary-node-trace-v1".to_owned(), scope.genesis.to_string(), scope.claim.to_string()] {
            parent.push(component);
            // Legacy collection cannot create a new cache or an active generation.
            let meta = fs::symlink_metadata(&parent)?;
            if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
                return Err(invalid("TRACE cache must be a private directory"));
            }
        }
        let lease = File::open(&parent)?;
        // All cache clients acquire this lease before touching the published
        // directory. The provider archive and miner journals are outside it.
        if unsafe { libc::flock(lease.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let active = parent.join(scope.work.original_block.to_string());
        let retired = parent.join(format!(".retired-{}", scope.work.original_block));
        if !Self::exists(&active)? && !Self::exists(&retired)? {
            return Err(invalid("no legacy TRACE generation to collect"));
        }
        Ok(Self { parent, active, retired, _lease: lease })
    }
    fn exists(path: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => Ok(true),
            Ok(_) => Err(invalid("cache destination is not a directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
    fn managed_files(path: &Path, claim: Hash64) -> io::Result<Vec<PathBuf>> {
        let journal = format!("original-{claim}.jsonl");
        let tiles = format!("original-{claim}.tiles");
        let mut result = Vec::new();
        for row in fs::read_dir(path)? {
            let row = row?;
            let n = row.file_name();
            if !row.file_type()?.is_file() || !(n == "manifest.json" || n == journal.as_str() || n == tiles.as_str()) {
                return Err(invalid("unexpected object in ordinary TRACE cache"));
            }
            result.push(row.path());
        }
        Ok(result)
    }
    fn check_active(&self, scope: &Selected, manifest: &ProviderArchiveV1) -> io::Result<CacheStatus> {
        if !Self::exists(&self.active)? {
            return Ok(CacheStatus::Absent);
        }
        let prior = local_manifest(&self.active)?;
        if prior != *manifest {
            return Err(invalid("cached and remote archives differ"));
        }
        let files = Self::managed_files(&self.active, manifest.claim)?;
        if files.len() != 3 {
            self.missing_files(manifest)?;
            return Ok(CacheStatus::Incomplete);
        }
        prior.validate(&self.active, scope.chain, &scope.work)?;
        Ok(CacheStatus::Verified)
    }

    fn missing_files(&self, manifest: &ProviderArchiveV1) -> io::Result<Vec<String>> {
        let mut missing = Vec::new();
        for ((name, bytes), expected) in names(manifest)?
            .into_iter()
            .zip([&manifest.journal, manifest.tiles.as_ref().ok_or_else(|| invalid("missing TRACE tiles"))?])
        {
            let path = self.active.join(&name);
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() && exchange::local_file(&self.active, name.clone(), bytes)? == *expected => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push(name),
                Err(e) => return Err(e),
                _ => return Err(invalid("cached TRACE sibling differs from verified archive")),
            }
        }
        Ok(missing)
    }
    fn finish_retirement(&self, manifest: &ProviderArchiveV1) -> io::Result<()> {
        if !Self::exists(&self.retired)? {
            return Ok(());
        }
        for p in Self::managed_files(&self.retired, manifest.claim)? {
            fs::remove_file(p)?;
        }
        fs::remove_dir(&self.retired)?;
        self._lease.sync_all()
    }
    fn retire(&self, manifest: &ProviderArchiveV1, present: bool) -> io::Result<()> {
        self.finish_retirement(manifest)?;
        if present {
            fs::rename(&self.active, &self.retired)?;
            self._lease.sync_all()?;
            self.finish_retirement(manifest)?;
        }
        Ok(())
    }
}

/// Fixed private staging name lets the next holder of the claim lease
/// remove incomplete downloads left by a process crash.
struct Download {
    dir: PathBuf,
    claim: Hash64,
    _lease: File,
}
impl Download {
    fn new(cache: &Cache, scope: &Selected) -> io::Result<Self> {
        let dir = cache.parent.join(format!(".download-{}", scope.work.original_block));
        let draft = Self { dir, claim: scope.claim, _lease: cache._lease.try_clone()? };
        draft.clean()?;
        fs::DirBuilder::new().mode(0o700).create(&draft.dir)?;
        Ok(draft)
    }
    fn clean(&self) -> io::Result<()> {
        if !Cache::exists(&self.dir)? {
            return Ok(());
        }
        for p in Cache::managed_files(&self.dir, self.claim)? {
            fs::remove_file(p)?;
        }
        fs::remove_dir(&self.dir)
    }
    fn path(&self) -> &Path {
        &self.dir
    }
}
impl Drop for Download {
    fn drop(&mut self) {
        let _ = self.clean();
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    kind: String,
    version: u32,
    genesis: Hash64,
    claim_id: Hash64,
    finalized_anchor: Hash64,
    ordinary_trace_cache_release: bool,
    cache_original_block: Option<Hash64>,
    trace_retention: Option<serde_json::Value>,
    finalized_trace_retention: Option<serde_json::Value>,
}

async fn release(node: &NodeView, scope: &Selected) -> Result<serde_json::Value, CliError> {
    let response = node
        .client
        .get_palw_court_state(kaspa_rpc_core::GetPalwCourtStateRequest {
            claim_hex: scope.claim.to_string(),
            batch_open: "archive-release".into(),
            ..Default::default()
        })
        .await
        .map_err(error)?;
    let v: Release = serde_json::from_str(&response.view_json).map_err(error)?;
    if !response.found
        || !response.available
        || v.kind != "palwCourtArchiveRelease"
        || v.version != 1
        || v.genesis != scope.genesis
        || v.claim_id != scope.claim
        || v.finalized_anchor == Hash64::default()
        || !v.ordinary_trace_cache_release
        || v.cache_original_block != Some(scope.work.original_block)
        || v.trace_retention != v.finalized_trace_retention
    {
        return Err(error("current and finalized status do not release this ordinary TRACE cache"));
    }
    v.trace_retention.ok_or_else(|| error("release omitted the signed original TRACE clock"))
}

fn temporary_check<T>(base: &Path, verify: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    // Unique directory, never an existing Claim path supplied by the caller.
    let scratch = tempfile::Builder::new().prefix(".trace-check-").permissions(fs::Permissions::from_mode(0o700)).tempdir_in(base)?;
    let result = verify(scratch.path());
    scratch.close()?;
    result
}

async fn selected_direct(
    node: &NodeView,
    genesis: Hash64,
    claim: Hash64,
    miner: bool,
) -> Result<misaka_cli::paid_hex64::court_direct::Source, CliError> {
    if node.params.genesis.hash != genesis {
        return Err(error("different direct Court genesis"));
    }
    let (view, _) = selected_carriage(node, worker_sink(node).await?).await?;
    let (original, _) = view.state.qf1_original_receipt(claim).ok_or_else(|| error("missing selected Original"))?;
    let block = qf1_source_body(node, &view.state, original).await?;
    let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| error(e.reason()))?;
    if source.reference.claim != claim {
        return Err(error("wrong direct Court Claim"));
    }
    let exec = qf1_source_body(node, &view.state, source.reference.close).await?;
    use misaka_cli::paid_hex64::court_direct::Source;
    let selected = if miner { Source::selected_miner } else { Source::selected };
    selected(&node.params, &view.state, claim, &block, &exec).map_err(error)
}

pub async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let node = wallet::connect(ctx).await?;
    super::check_paid_profile(&node).await?;
    if let Action::ServeOpenings { listen, material_dir, provider_seed, model, miner } = args.action {
        if listen.port() == 0 || (ctx.paid_devnet.is_some() && !listen.ip().is_loopback()) {
            return Err(error("isolated Court provider requires loopback and a nonzero port"));
        }
        let source = selected_direct(&node, args.genesis, args.claim, miner).await?;
        let secret = seed(&provider_seed).map_err(error)?;
        let runtime = tokio::runtime::Handle::current();
        return tokio::task::spawn_blocking(move || -> io::Result<()> {
            let kp = ml_dsa_87::generate_key_pair(secret);
            if kp.verification_key.as_slice() != source.provider {
                return Err(invalid("wrong selected Court provider"));
            }
            let sign = |data: &[u8], domain: &[u8]| {
                let _writer = misaka_cli::writer::lease(&node.params)?;
                ml_dsa_87::sign(&kp.signing_key, data, domain, randomness()?)
                    .map(|s| s.as_slice().to_vec())
                    .map_err(|_| invalid("Court provider signature failed"))
            };
            let current = || {
                let now = runtime.block_on(selected_direct(&node, args.genesis, args.claim, miner)).map_err(|e| invalid(e.msg))?;
                if now.scope != source.scope {
                    return Err(invalid("selected Court supply changed"));
                }
                Ok(())
            };
            for stream in TcpListener::bind(listen)?.incoming() {
                let mut stream = stream?;
                configure(&stream)?;
                if let Err(e) = source.serve(&mut stream, &material_dir, model.as_deref(), &sign, &current) {
                    eprintln!("direct opening interrupted: {e}");
                }
            }
            Ok(())
        })
        .await
        .map_err(error)?
        .map_err(error);
    }
    let scope = selected(&node, args.genesis, args.claim).await?;
    match args.action {
        Action::ServeOpenings { .. } => unreachable!(),
        Action::Serve { listen, received_material_dir, provider_seed } => {
            if listen.port() == 0 || (ctx.paid_devnet.is_some() && !listen.ip().is_loopback()) {
                return Err(error("isolated TRACE listener requires loopback and a nonzero port"));
            }
            let dir = received_material_dir
                .canonicalize()
                .map_err(error)?
                .join(scope.claim.to_string())
                .join(scope.work.original_block.to_string());
            let secret = seed(&provider_seed).map_err(error)?;
            let runtime = tokio::runtime::Handle::current();
            let receiver_ctx = ctx.clone();
            let signing_params = node.params.clone();
            let mut node = node;
            tokio::task::spawn_blocking(move || -> io::Result<()> {
                let manifest = local_manifest(&dir)?;
                scope.check_manifest(&manifest)?;
                manifest.validate(&dir, scope.chain, &scope.work)?;
                let kp = ml_dsa_87::generate_key_pair(secret);
                if kp.verification_key.as_slice() != scope.provider_key {
                    return Err(invalid("TRACE server does not hold the selected provider key"));
                }
                let sign = |data: &[u8], domain: &[u8]| {
                    let _writer = misaka_cli::writer::lease(&signing_params)?;
                    ml_dsa_87::sign(&kp.signing_key, data, domain, randomness()?)
                        .map(|s| s.as_slice().to_vec())
                        .map_err(|_| invalid("provider read signature failed"))
                };
                let listener = TcpListener::bind(listen)?;
                for stream in listener.incoming() {
                    let stream = stream?;
                    let current = || {
                        let latest = match runtime.block_on(selected(&node, scope.genesis, scope.claim)) {
                            Err(why) if why.code == crate::exit::CONNECTION => {
                                let replacement = runtime.block_on(wallet::connect(&receiver_ctx)).map_err(|e| invalid(e.msg))?;
                                if replacement.params.genesis.hash != node.params.genesis.hash
                                    || replacement.params.consensus_params_id() != node.params.consensus_params_id()
                                    || replacement.params.consensus_schedule_id() != node.params.consensus_schedule_id()
                                {
                                    return Err(invalid("reconnected TRACE provider profile changed"));
                                }
                                runtime.block_on(super::check_paid_profile(&replacement)).map_err(|e| invalid(e.msg))?;
                                node = replacement;
                                runtime.block_on(selected(&node, scope.genesis, scope.claim))
                            }
                            result => result,
                        }
                        .map_err(|e| invalid(e.msg))?;
                        scope.recheck(&latest, &manifest)
                    };
                    if let Err(e) = serve_one(stream, &scope, &dir, &manifest, &sign, current) {
                        eprintln!("TRACE read interrupted: {e}");
                    }
                }
                Ok(())
            })
            .await
            .map_err(error)?
            .map_err(error)
        }
        Action::Verify { provider, scratch_dir, max_bytes } => {
            check_sources(&provider, ctx.paid_devnet.is_some()).map_err(error)?;
            if max_bytes == 0 {
                return Err(error("a positive TRACE verification budget is required"));
            }
            let (scope, manifest, address, transferred) = tokio::task::spawn_blocking(move || -> io::Result<_> {
                let mut budget = max_bytes;
                let mut last = None;
                for address in provider {
                    match temporary_check(&scratch_dir, |dir| fetch(address, &scope, dir, &mut budget)) {
                        Ok(m) => return Ok((scope, m, address, max_bytes - budget)),
                        Err(e) => {
                            last = Some(e);
                            if budget == 0 {
                                break;
                            }
                        }
                    }
                }
                Err(last.unwrap_or_else(|| invalid("no usable TRACE endpoint")))
            })
            .await
            .map_err(error)?
            .map_err(error)?;
            super::check_paid_profile(&node).await?;
            let current = selected(&node, args.genesis, args.claim).await?;
            scope.recheck(&current, &manifest).map_err(error)?;
            println!(
                "{}",
                serde_json::json!({"genesis":args.genesis,"claim":args.claim,
                "originalBlock":scope.work.original_block,"provider":address,
                "receivedPayloadBytes":transferred.to_string(),"verified":true})
            );
            Ok(())
        }
        Action::Collect { provider, cache_root, max_bytes } => {
            check_sources(&provider, ctx.paid_devnet.is_some()).map_err(error)?;
            if max_bytes == 0 {
                return Err(error("a positive TRACE download budget is required"));
            }
            let initial = release(&node, &scope).await?;
            let cache = Cache::open(&cache_root, &scope).map_err(error)?;
            let (cache, scope, stage, manifest, status, provider, transferred) =
                tokio::task::spawn_blocking(move || -> io::Result<_> {
                    let mut budget = max_bytes;
                    let mut last = None;
                    for address in provider {
                        let stage = Download::new(&cache, &scope)?;
                        match fetch(address, &scope, stage.path(), &mut budget) {
                            Ok(m) => {
                                let present = cache.check_active(&scope, &m)?;
                                return Ok((cache, scope, stage, m, present, address, max_bytes - budget));
                            }
                            Err(e) => {
                                last = Some(e);
                                if budget == 0 {
                                    break;
                                }
                            }
                        }
                    }
                    Err(last.unwrap_or_else(|| invalid("no usable TRACE endpoint")))
                })
                .await
                .map_err(error)?
                .map_err(error)?;
            super::check_paid_profile(&node).await?;
            let current = selected(&node, args.genesis, args.claim).await?;
            scope.recheck(&current, &manifest).map_err(error)?;
            if release(&node, &current).await? != initial {
                return Err(error("certification changed during provider fetch"));
            }
            let origin = scope.work.original_block;
            let path = cache.active.clone();
            tokio::task::spawn_blocking(move || {
                stage.clean()?;
                cache.retire(&manifest, status != CacheStatus::Absent)
            })
            .await
            .map_err(error)?
            .map_err(error)?;
            println!(
                "{}",
                serde_json::json!({"genesis":args.genesis,"claim":args.claim,"originalBlock":origin,
                "ordinaryCachePresent":false,"verifiedCacheAlreadyPresent":status == CacheStatus::Verified,
                "path":path,"provider":provider,
                "receivedPayloadBytes":transferred.to_string()})
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::ArchiveFile;

    #[test]
    fn ordinary_trace_cannot_be_published_by_the_cli() {
        use clap::Subcommand;
        assert!(!Action::has_subcommand("fetch"));
        for name in ["verify", "serve", "serve-openings", "collect"] {
            assert!(Action::has_subcommand(name));
        }
    }

    #[test]
    fn serve_openings_requires_explicit_miner_selection() {
        use clap::{FromArgMatches, Subcommand};
        let mut args = vec!["test", "serve-openings", "--listen", "127.0.0.1:23801", "--material-dir", "journal", "--provider-seed", "seed"];
        for expected in [false, true] {
            if expected {
                args.push("--miner");
            }
            let matches = Action::augment_subcommands(clap::Command::new("test")).try_get_matches_from(args.iter().copied()).unwrap();
            assert!(matches!(Action::from_arg_matches(&matches).unwrap(), Action::ServeOpenings { miner, .. } if miner == expected));
        }
    }

    #[test]
    fn trace_failover_carries_the_remaining_budget_and_rejects_invalid_endpoints() {
        let mut left = 8;
        assert_eq!(copy_extent(&mut &b"abc"[..], &mut io::sink(), 5, &mut left).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(left, 5);
        assert!(copy_extent(&mut &b"abcdef"[..], &mut io::sink(), 6, &mut left).is_err());
        copy_extent(&mut &b"abcde"[..], &mut io::sink(), 5, &mut left).unwrap();
        assert_eq!(left, 0);
        let first = "127.0.0.1:8080".parse().unwrap();
        let second = "[::1]:8081".parse().unwrap();
        let external = "192.0.2.1:9000".parse().unwrap();
        assert!(check_sources(&[first, second], true).is_ok());
        assert!(check_sources(&[first, external], true).is_err());
        assert!(check_sources(&[first, first], false).is_err());
        assert!(check_sources(&[], false).is_err());
    }

    #[test]
    fn observer_verification_discards_partial_and_verified_bytes() {
        let base = tempfile::tempdir().unwrap();
        let pinned = base.path().join("retained-original");
        fs::write(&pinned, b"retained").unwrap();
        for complete in [true, false] {
            let result = temporary_check(base.path(), |stage| {
                fs::write(stage.join("original.jsonl"), b"temporary")?;
                fs::hard_link(&pinned, stage.join("shared"))?;
                if complete { Ok(()) } else { Err(invalid("incomplete")) }
            });
            assert_eq!(result.is_ok(), complete);
            assert_eq!(fs::read_dir(base.path()).unwrap().count(), 1);
            assert_eq!(fs::read(&pinned).unwrap(), b"retained");
        }
    }

    #[test]
    fn incomplete_legacy_cache_never_repairs_or_replaces_siblings() {
        let base = tempfile::tempdir().unwrap();
        let parent = base.path();
        let cache = Cache {
            parent: parent.into(),
            active: parent.join("active"),
            retired: parent.join("retired"),
            _lease: File::open(parent).unwrap(),
        };
        fs::create_dir(&cache.active).unwrap();
        let stage = parent.join("verified");
        fs::create_dir(&stage).unwrap();
        let key = Hash64::from_u64_word;
        let claim = key(4);
        let journal = format!("original-{claim}.jsonl");
        let tiles = format!("original-{claim}.tiles");
        fs::write(stage.join(&journal), b"abc").unwrap();
        fs::write(stage.join(&tiles), b"xyz").unwrap();
        let manifest = ProviderArchiveV1 {
            genesis: key(1),
            close: key(2),
            slot: 3,
            claim,
            original_block: key(5),
            journal: exchange::local_file(&stage, journal.clone(), 3).unwrap(),
            tiles: Some(exchange::local_file(&stage, tiles.clone(), 3).unwrap()),
        };
        for dir in [&cache.active, &stage] {
            fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        }
        fs::write(cache.active.join(&journal), b"bad").unwrap();
        assert!(cache.missing_files(&manifest).is_err());
        assert!(!cache.active.join(&tiles).exists());
        fs::write(cache.active.join(&journal), b"abc").unwrap();
        assert_eq!(cache.missing_files(&manifest).unwrap(), vec![tiles.clone()]);
        assert!(!cache.active.join(&tiles).exists());
    }

    #[test]
    fn trace_reader_cannot_overlap_retirement_or_reuse_withdrawn_material() {
        let dir = tempfile::tempdir().unwrap();
        let key = Hash64::from_u64_word;
        let file = ArchiveFile { bytes: 3, digest: key(7) };
        let manifest = ProviderArchiveV1 {
            genesis: key(1),
            close: key(2),
            slot: 3,
            claim: key(4),
            original_block: key(5),
            journal: file.clone(),
            tiles: Some(file),
        };
        fs::write(dir.path().join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        for (name, _) in names(&manifest).unwrap() {
            fs::write(dir.path().join(name), b"abc").unwrap();
        }
        let held = serving_lease(dir.path(), &manifest).unwrap();
        let other = File::open(dir.path()).unwrap();
        assert_ne!(unsafe { libc::flock(other.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        drop(held);
        fs::write(dir.path().join(payload_retirement::filename(manifest.claim)), b"interrupted").unwrap();
        assert!(serving_lease(dir.path(), &manifest).is_err());
    }

    #[test]
    fn interrupted_retirement_only_reaps_exact_ordinary_claim_files() {
        let base = tempfile::tempdir().unwrap();
        let key = Hash64::from_u64_word;
        let file = ArchiveFile { bytes: 3, digest: key(7) };
        let manifest = ProviderArchiveV1 {
            genesis: key(1),
            close: key(2),
            slot: 3,
            claim: key(4),
            original_block: key(5),
            journal: file.clone(),
            tiles: Some(file),
        };
        let cache = Cache {
            parent: base.path().into(),
            active: base.path().join("ordinary"),
            retired: base.path().join("retired"),
            _lease: File::open(base.path()).unwrap(),
        };
        fs::create_dir(&cache.retired).unwrap();
        let panel = cache.retired.join("g14-duty.jsonl");
        fs::write(&panel, b"shared evidence").unwrap();
        let journal = cache.retired.join(names(&manifest).unwrap()[0].0.clone());
        fs::write(&journal, b"ordinary").unwrap();
        assert!(cache.finish_retirement(&manifest).is_err());
        assert!(journal.exists() && panel.exists());
        let provider = base.path().join("provider-copy");
        fs::hard_link(&journal, &provider).unwrap();
        fs::remove_file(panel).unwrap();
        cache.finish_retirement(&manifest).unwrap();
        cache.finish_retirement(&manifest).unwrap();
        assert!(!cache.retired.exists());
        assert_eq!(fs::read(provider).unwrap(), b"ordinary");
    }
}
