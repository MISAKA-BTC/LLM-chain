//! Read-only provider access for a selected Original. Only the dedicated,
//! independently recoverable ordinary node cache can be physically collected.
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
    /// Download and verify the entire journal and tiles against the four selected roots.
    Fetch {
        #[arg(long)]
        provider: SocketAddr,
        #[arg(long)]
        cache_root: PathBuf,
        #[arg(long)]
        max_bytes: u64,
    },
    /// Re-fetch every byte, then recheck both agreed branches before retiring the node's duplicate.
    Collect {
        #[arg(long)]
        provider: SocketAddr,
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

fn serve_one(mut stream: TcpStream, scope: &Selected, dir: &Path, manifest: &ProviderArchiveV1, sign: Signer<'_>) -> io::Result<()> {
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

fn fetch(address: SocketAddr, scope: &Selected, dir: &Path, budget: u64) -> io::Result<ProviderArchiveV1> {
    super::panel_archive::tcp_meter::observe("trace-full-download", scope.genesis, scope.claim, address, configure, |stream, _| {
        fetch_into(stream, scope, dir, budget)
    })
}

fn fetch_into(mut stream: &mut (impl Read + Write), scope: &Selected, dir: &Path, budget: u64) -> io::Result<ProviderArchiveV1> {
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
    if total > budget || kaspa_utils::storage_budget::volume_free_bytes(dir).is_none_or(|free| free < total) {
        return Err(invalid("TRACE exceeds the explicit download budget or available space"));
    }
    let session = ArchiveSession::new(scope.chain, &manifest, nonce)?;
    SignedArchiveMessage::read_frame(&mut stream)?.verify_read_proof(&session, &scope.provider_key)?;
    for (name, n) in files {
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(name))?;
        if io::copy(&mut (&mut stream).take(n), &mut f)? != n {
            return Err(invalid("provider returned incomplete TRACE bytes"));
        }
        f.sync_all()?;
    }
    manifest.validate(dir, scope.chain, &scope.work)?;
    let mut pin = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("manifest.json"))?;
    serde_json::to_writer(&mut pin, &manifest)?;
    pin.sync_all()?;
    File::open(dir)?.sync_all()?;
    Ok(manifest)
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
            match fs::DirBuilder::new().mode(0o700).create(&parent) {
                Ok(()) => {
                    File::open(parent.parent().ok_or_else(|| invalid("missing cache parent"))?)?.sync_all()?;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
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
    fn check_active(&self, scope: &Selected, manifest: &ProviderArchiveV1) -> io::Result<bool> {
        if !Self::exists(&self.active)? {
            return Ok(false);
        }
        let prior = local_manifest(&self.active)?;
        if prior != *manifest {
            return Err(invalid("cached and remote archives differ"));
        }
        Self::managed_files(&self.active, manifest.claim)?;
        prior.validate(&self.active, scope.chain, &scope.work)?;
        Ok(true)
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
    fn apply(&self, stage: &Path, manifest: &ProviderArchiveV1, present: bool, collect: bool) -> io::Result<()> {
        if !collect {
            if !present {
                fs::rename(stage, &self.active)?;
                self._lease.sync_all()?;
            }
            return self.finish_retirement(manifest);
        }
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

pub async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let scope = selected(&node, args.genesis, args.claim).await?;
    let collect = matches!(&args.action, Action::Collect { .. });
    match args.action {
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
            tokio::task::spawn_blocking(move || -> io::Result<()> {
                let manifest = local_manifest(&dir)?;
                scope.check_manifest(&manifest)?;
                manifest.validate(&dir, scope.chain, &scope.work)?;
                let kp = ml_dsa_87::generate_key_pair(secret);
                if kp.verification_key.as_slice() != scope.provider_key {
                    return Err(invalid("TRACE server does not hold the selected provider key"));
                }
                let sign = |data: &[u8], domain: &[u8]| {
                    ml_dsa_87::sign(&kp.signing_key, data, domain, randomness()?)
                        .map(|s| s.as_slice().to_vec())
                        .map_err(|_| invalid("provider read signature failed"))
                };
                let listener = TcpListener::bind(listen)?;
                for stream in listener.incoming() {
                    let stream = stream?;
                    if let Err(e) = serve_one(stream, &scope, &dir, &manifest, &sign) {
                        eprintln!("TRACE read interrupted: {e}");
                    }
                }
                Ok(())
            })
            .await
            .map_err(error)?
            .map_err(error)
        }
        Action::Fetch { provider, cache_root, max_bytes } | Action::Collect { provider, cache_root, max_bytes } => {
            if max_bytes == 0 {
                return Err(error("a positive TRACE download budget is required"));
            }
            let initial = if collect { Some(release(&node, &scope).await?) } else { None };
            let cache = Cache::open(&cache_root, &scope).map_err(error)?;
            let stage = Download::new(&cache, &scope).map_err(error)?;
            let (cache, scope, stage, manifest, present) = tokio::task::spawn_blocking(move || -> io::Result<_> {
                let m = fetch(provider, &scope, stage.path(), max_bytes)?;
                let present = cache.check_active(&scope, &m)?;
                Ok((cache, scope, stage, m, present))
            })
            .await
            .map_err(error)?
            .map_err(error)?;
            let current = selected(&node, args.genesis, args.claim).await?;
            current.check_manifest(&manifest).map_err(error)?;
            if current.chain != scope.chain || current.provider_key != scope.provider_key {
                return Err(error("selected TRACE provider changed"));
            }
            if let Some(first) = initial {
                if release(&node, &current).await? != first {
                    return Err(error("certification changed during provider fetch"));
                }
            }
            let origin = scope.work.original_block;
            let path = cache.active.clone();
            tokio::task::spawn_blocking(move || cache.apply(stage.path(), &manifest, present, collect))
                .await
                .map_err(error)?
                .map_err(error)?;
            println!(
                "{}",
                serde_json::json!({"genesis":args.genesis,"claim":args.claim,"originalBlock":origin,
                "ordinaryCachePresent":!collect,"verifiedCacheAlreadyPresent":present,"path":path,"provider":provider})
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
