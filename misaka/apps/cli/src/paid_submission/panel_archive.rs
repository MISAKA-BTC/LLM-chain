//! Archive handoff for a remote paid miner and the selected PANEL provider.
mod follow;
use super::{
    PaidCheckpointPin, SignedStage, accepted_panel_policy_context, check_paid_profile, error,
    qf1_source_body, selected_carriage, worker_sink,
};
use crate::{
    CliError, CliResult,
    node::Ctx,
    wallet::{self, NodeView},
};
use kaspa_consensus_core::{
    Hash64,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier, panel_policy::public_panel_policy_by_id,
        qf1_terminal_carrier::HistoryWork,
    },
    tx::Transaction,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_cli::paid_hex64::{MinerAuthorization, randomness, seed};
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::{
    ProviderArchiveV1,
    exchange::{self, SelectedArchive},
};
use std::{
    fs::File,
    io,
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::Duration,
};

fn io_error(reason: impl ToString) -> io::Error {
    io::Error::other(reason.to_string())
}

async fn selection(
    node: &NodeView,
    tip: Hash64,
    genesis: Hash64,
    close: Hash64,
    slot: u64,
    claim: Hash64,
    original: Hash64,
) -> Result<SelectedArchive, CliError> {
    if node.params.genesis.hash != genesis {
        return Err(error("archive belongs to another genesis"));
    }
    let (view, header) = selected_carriage(node, tip).await?;
    if !view
        .state
        .qf1_panel_intake_slot_matches(close, slot, claim, original)
    {
        return Err(error("archive differs from the selected PANEL Original"));
    }
    let (receipt, _) = view
        .state
        .read_certified_exec(view.parent, close)
        .map_err(|e| error(format!("archive close is not certified: {e:?}")))?;
    let rounds = view
        .state
        .tb1_prepared_mining_pair(receipt.preparation, view.parent)
        .map_err(error)?
        .ok_or_else(|| error("archive has no qualified PANEL round"))?;
    if header.blue_score >= rounds.panel().close_blue_score {
        return Err(error("archive arrived after PANEL close"));
    }
    let close_body = qf1_source_body(node, &view.state, close).await?;
    let original_body = qf1_source_body(node, &view.state, original).await?;
    let (_, registration, _) =
        ExecCloseCarrier::read_accepted_registration(&close_body, &receipt, slot)
            .map_err(|e| error(format!("archive registration is unavailable: {e:?}")))?;
    let (policy, chain) = accepted_panel_policy_context(&node.params, &view.state, close, header.daa_score)?;
    let provider = public_panel_policy_by_id(&node.params, policy).map_err(error)?;
    let work = HistoryWork::from_original(chain, &view.state, claim, &original_body, &close_body)
        .map_err(error)?
        .ok_or_else(|| error("archive Original no longer has a live material duty"))?;
    Ok(SelectedArchive {
        chain: Hash64::from_bytes(chain),
        work,
        owner_key: registration.owner.to_vec(),
        provider_key: provider.material_provider.to_vec(),
    })
}

pub(super) async fn upload(
    ctx: &Ctx,
    address: SocketAddr,
    mine_request: &Path,
    output: &Path,
    checkpoint: Option<PaidCheckpointPin>,
) -> CliResult {
    let stage: SignedStage = match File::open(output) {
        Ok(file) => serde_json::from_reader(file).map_err(error)?,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(why) => return Err(error(why)),
    };
    let node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    let checkpoint = match checkpoint {
        Some(pin) => Some(pin.open(&node).await?),
        None => None,
    };
    let native = stage
        .transactions
        .into_iter()
        .map(Transaction::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let job = Moe2AwardReference::from_transactions(&native).map_err(|e| error(e.reason()))?;
    let tip = worker_sink(&node).await?;
    if let Some(anchor) = checkpoint {
        anchor.check(&node).await?;
    }
    let (view, _) = selected_carriage(&node, tip).await?;
    let (original, _) = view
        .state
        .qf1_original_receipt(job.claim)
        .ok_or_else(|| error("signed Original is no longer on the selected branch"))?;
    let chosen = selection(
        &node,
        tip,
        stage.genesis,
        job.close,
        job.slot,
        job.claim,
        original,
    )
    .await?;
    let auth = MinerAuthorization::load(mine_request).map_err(error)?;
    let signer = ml_dsa_87::generate_key_pair(auth.archive_owner_seed().map_err(error)?);
    if signer.verification_key.as_slice() != chosen.owner_key.as_slice() || auth.slot() != job.slot
    {
        return Err(error(
            "local archive signer differs from the certified EXEC registration",
        ));
    }
    let directory = mine_request
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    tokio::task::spawn_blocking(move || {
        let manifest = ProviderArchiveV1::from_local(
            &directory,
            stage.genesis,
            job.close,
            job.slot,
            job.claim,
            &chosen.work,
        )?;
        let sign = |data: &[u8], domain: &[u8]| {
            ml_dsa_87::sign(&signer.signing_key, data, domain, randomness()?)
                .map(|sig| sig.as_slice().to_vec())
                .map_err(|_| io_error("owner archive signature failed"))
        };
        let transfer = || {
            let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
            configure_stream(&stream)?;
            exchange::send(
                &mut stream,
                &directory,
                &manifest,
                chosen.chain,
                &chosen.provider_key,
                &sign,
            )
        };
        for backoff in [200, 500, 1_000] {
            match transfer() {
                Err(why) if retryable_transport(&why) => {
                    std::thread::sleep(Duration::from_millis(backoff))
                }
                result => return result,
            }
        }
        transfer()
    })
    .await
    .map_err(error)?
    .map_err(error)
}

pub(crate) async fn serve(
    ctx: &Ctx,
    listen: SocketAddr,
    root: &Path,
    provider_seed: &Path,
    close_authority: Option<&Path>,
) -> CliResult {
    if listen.port() == 0 || (ctx.paid_devnet.is_some() && !listen.ip().is_loopback()) {
        return Err(error(
            "isolated PANEL archive listener requires a numeric loopback address and nonzero port",
        ));
    }
    let node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    let root = root.canonicalize().map_err(error)?;
    let metadata = root.metadata().map_err(error)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(error("PANEL archive root must be private to the provider"));
    }
    let reserve_floor = if ctx.paid_devnet.is_some() {
        12 << 30
    } else {
        0
    };
    let mut close_worker = close_authority
        .map(|path| follow::Worker::open(path, &root, node.params.genesis.hash)).transpose()?;
    let close_root = root.clone();
    let signer = ml_dsa_87::generate_key_pair(seed(provider_seed).map_err(error)?);
    let listener = TcpListener::bind(listen).map_err(error)?;
    listener.set_nonblocking(true).map_err(error)?;
    let runtime = tokio::runtime::Handle::current();
    let stop = Arc::new(AtomicBool::new(false));
    let receiver_stop = stop.clone();
    let mut receiving = tokio::task::spawn_blocking(move || -> CliResult {
        while !receiver_stop.load(Ordering::Relaxed) {
            let (mut stream, _) = match listener.accept() {
                Ok(accepted) => accepted,
                Err(why) if why.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(why) => return Err(error(why)),
            };
            let result = (|| -> io::Result<()> {
                configure_stream(&stream)?;
                let manifest = exchange::read_manifest(&mut stream)?;
                let choose = || {
                    runtime
                        .block_on(async {
                            let tip = worker_sink(&node).await?;
                            selection(
                                &node,
                                tip,
                                manifest.genesis,
                                manifest.close,
                                manifest.slot,
                                manifest.claim,
                                manifest.original_block,
                            )
                            .await
                        })
                        .map_err(|why| io_error(why.msg))
                };
                let authority = choose()?;
                manifest.check_sizes(&authority.work)?;
                let bytes = manifest
                    .journal
                    .bytes
                    .checked_add(manifest.tiles.as_ref().map_or(0, |file| file.bytes))
                    .ok_or_else(|| io_error("PANEL archive storage size overflow"))?;
                let free = kaspa_utils::storage_budget::volume_free_bytes(&root)
                    .ok_or_else(|| io_error("cannot measure provider archive free space"))?;
                if free.saturating_sub(reserve_floor) < bytes {
                    return Err(io_error("insufficient space for a selected PANEL archive"));
                }
                let still_selected = || choose().map(|_| ());
                let sign = |data: &[u8], domain: &[u8]| {
                    ml_dsa_87::sign(&signer.signing_key, data, domain, randomness()?)
                        .map(|sig| sig.as_slice().to_vec())
                        .map_err(|_| io_error("provider archive signature failed"))
                };
                exchange::receive(
                    &mut stream,
                    &root,
                    manifest.clone(),
                    authority,
                    randomness()?,
                    &sign,
                    still_selected,
                )
            })();
            if let Err(why) = result {
                eprintln!("PANEL archive transfer interrupted: {why}");
            }
        }
        Ok(())
    });
    // Selection follows in this existing provider process while large archive
    // transfers stay off the async runtime. Neither side drives a chain clock.
    let watching = async {
        match close_worker.as_mut() {
            Some(worker) => worker.run(ctx, &close_root, provider_seed).await,
            None => std::future::pending::<CliResult>().await,
        }
    };
    let result = tokio::select! {
        result = &mut receiving => return result.map_err(error)?,
        result = watching => result,
    };
    stop.store(true, Ordering::Relaxed);
    let receiver_result = receiving.await.map_err(error)?;
    result.and(receiver_result)
}

fn retryable_transport(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
    )
}

fn configure_stream(stream: &TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(120)))
}
