//! Archive handoff for a remote paid miner and the selected PANEL provider.
mod follow;
pub(super) mod tcp_meter;
pub(super) fn inspect_authority(path: &Path, genesis: Hash64) -> CliResult { follow::inspect_authority(path, genesis) }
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
    transport::{ArchiveSession, SignedArchiveMessage},
};
use std::{
    fs::File,
    future::Future,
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

/// Overlap two reads while reporting failures in the same order as serial reads.
async fn read_archive_bodies<T, E>(
    close: impl Future<Output = Result<T, E>>,
    original: impl Future<Output = Result<T, E>>,
) -> Result<(T, T), E> {
    tokio::pin!(close, original);
    tokio::select! {
        biased;
        close_result = &mut close => Ok((close_result?, original.await?)),
        original_result = &mut original => Ok((close.await?, original_result?)),
    }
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
    let (receipt, _) = view
        .state
        .read_certified_exec(view.parent, close)
        .map_err(|e| error(format!("archive close is not certified: {e:?}")))?;
    let rounds = view
        .state
        .tb1_prepared_mining_pair(receipt.preparation, view.parent)
        .map_err(error)?
        .ok_or_else(|| error("archive has no qualified PANEL round"))?;
    let panel = rounds.panel();
    if header.blue_score >= panel.close_blue_score || header.daa_score >= panel.release_from_daa {
        return Err(super::expired_mining_window("panel_archive", serde_json::json!({
            "close":close, "slot":slot, "claim":claim, "original":original
        }), &header, view.parent, Some(panel.close_blue_score), Some(panel.release_from_daa)));
    }
    if !view
        .state
        .qf1_panel_intake_slot_matches(close, slot, claim, original)
    {
        return Err(error("archive differs from the selected PANEL Original"));
    }
    // Both block hashes are fixed by this view. Overlap the independent
    // reads when the node has to supply their authenticated bodies.
    let (close_body, original_body) = read_archive_bodies(
        qf1_source_body(node, &view.state, close),
        qf1_source_body(node, &view.state, original),
    ).await?;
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

/// Exact signed response to the first completed transfer. This is historical
/// evidence only. A fresh selected view governs every subsequent delivery.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct DeliveryProof {
    archive: Hash64,
    chain: Hash64,
    nonce: [u8; 32],
    frame: Vec<u8>,
}

impl DeliveryProof {
    fn check(&self, chain: Hash64, manifest: &ProviderArchiveV1, provider: &[u8]) -> io::Result<()> {
        if self.chain != chain || self.archive != manifest.commitment() || self.frame.len() > 8192 {
            return Err(io_error("different PANEL archive delivery authority"));
        }
        let mut bytes = self.frame.as_slice();
        let session = ArchiveSession::new(chain, manifest, self.nonce)?;
        let message = SignedArchiveMessage::read_frame(&mut bytes)?;
        if !bytes.is_empty() || !message.verify_receipt(&session, manifest, provider)?.complete {
            return Err(io_error("missing complete PANEL archive receipt"));
        }
        Ok(())
    }
}

pub(super) async fn upload(
    ctx: &Ctx,
    address: SocketAddr,
    mine_request: &Path,
    output: &Path,
    checkpoint: Option<PaidCheckpointPin>,
    prior: Option<&DeliveryProof>,
) -> Result<DeliveryProof, CliError> {
    let stage: SignedStage = serde_json::from_reader(File::open(output).map_err(error)?).map_err(error)?;
    let mut node = wallet::connect(ctx).await?;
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
    let chain = chosen.chain;
    let provider_key = chosen.provider_key;
    let owner_key = chosen.owner_key;
    let local = directory.clone();
    let manifest = tokio::task::spawn_blocking(move || ProviderArchiveV1::from_local(
        &local, stage.genesis, job.close, job.slot, job.claim, &chosen.work,
    )).await.map_err(error)?.map_err(error)?;
    // A reorg may bind the same signed Original to a different source
    // block. Never reuse evidence across archive commitments.
    if let Some(saved) = prior.filter(|p| p.archive == manifest.commitment() && p.chain == chain) {
        saved.check(chain, &manifest, &provider_key).map_err(error)?;
    }
    let signer = Arc::new(signer);
    loop {
        let local = directory.clone();
        let provider = provider_key.clone();
        let archive = manifest.clone();
        let key = signer.clone();
        let transfer = tokio::task::spawn_blocking(move || {
            let sign = |data: &[u8], domain: &[u8]| {
                ml_dsa_87::sign(&key.signing_key, data, domain, randomness()?)
                    .map(|sig| sig.as_slice().to_vec())
                    .map_err(|_| io_error("owner archive signature failed"))
            };
            tcp_meter::observe(
                "miner-provider-upload",
                archive.genesis,
                archive.claim,
                address,
                configure_stream,
                |stream, initial| {
                    exchange::send_with_proof(stream, &local, &archive, chain, &provider, &sign, |receipt| {
                        *initial = Some(serde_json::json!({
                            "journalOffset":receipt.journal_offset, "tilesOffset":receipt.tiles_offset, "complete":receipt.complete,
                        }));
                    })
                },
            )
        })
        .await
        .map_err(error)?;
        let completed = match transfer {
            Err(why) if retryable_transport(&why) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                None
            }
            Err(why) => return Err(error(why)),
            Ok(proof) => Some(proof),
        };
        let tip = match worker_sink(&node).await {
            Ok(tip) => tip,
            Err(why) if why.code == crate::exit::CONNECTION => {
                node = super::selected_replay::reconnect_follower(ctx, &node).await?;
                worker_sink(&node).await?
            }
            Err(why) => return Err(why),
        };
        if let Some(anchor) = checkpoint { anchor.check(&node).await?; }
        let current = selection(&node, tip, manifest.genesis, manifest.close, manifest.slot,
                                manifest.claim, manifest.original_block).await?;
        if current.chain != chain || current.provider_key != provider_key || current.owner_key != owner_key {
            return Err(error("archive delivery differs from original selected authority"));
        }
        if let Some((nonce, frame)) = completed {
            let proof = DeliveryProof { archive: manifest.commitment(), chain, nonce, frame };
            proof.check(chain, &manifest, &current.provider_key).map_err(error)?;
            return Ok(proof);
        }
    }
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
    let receiver_ctx = ctx.clone();
    // A single permit covers every completed transfer since the last pass.
    // The worker still authenticates the selected intake and all archive bytes.
    let completed = Arc::new(tokio::sync::Notify::new());
    let receipt_wake = completed.clone();
    let mut receiving = tokio::task::spawn_blocking(move || -> CliResult {
        let mut node = node;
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
                // A restarted Node can leave the receiver holding a disconnected client.
                // Reopen its original endpoint and verify the profile before signing a challenge.
                if let Err(why) = runtime.block_on(worker_sink(&node)) {
                    if why.code != crate::exit::CONNECTION { return Err(io_error(why.msg)); }
                    let replacement = runtime.block_on(wallet::connect(&receiver_ctx)).map_err(|e| io_error(e.msg))?;
                    runtime.block_on(check_paid_profile(&replacement)).map_err(|e| io_error(e.msg))?;
                    if replacement.params.genesis.hash != node.params.genesis.hash
                        || replacement.params.consensus_params_id() != node.params.consensus_params_id()
                        || replacement.params.consensus_schedule_id() != node.params.consensus_schedule_id() {
                        return Err(io_error("reconnected archive provider profile changed"));
                    }
                    node = replacement;
                }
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
                let initial = (
                    authority.chain,
                    authority.owner_key.clone(),
                    authority.provider_key.clone(),
                    authority.work.original_block,
                    authority.work.job,
                    authority.work.roots,
                    authority.work.counts,
                );
                let still_selected = || {
                    let next = choose()?;
                    let current = (
                        next.chain,
                        next.owner_key,
                        next.provider_key,
                        next.work.original_block,
                        next.work.job,
                        next.work.roots,
                        next.work.counts,
                    );
                    if current != initial {
                        return Err(io_error("selected PANEL archive authority changed during transfer"));
                    }
                    Ok(())
                };
                let sign = |data: &[u8], domain: &[u8]| {
                    ml_dsa_87::sign(&signer.signing_key, data, domain, randomness()?)
                        .map(|sig| sig.as_slice().to_vec())
                        .map_err(|_| io_error("provider archive signature failed"))
                };
                let check_capacity = |remaining| {
                    let free = kaspa_utils::storage_budget::volume_free_bytes(&root)
                        .ok_or_else(|| io_error("cannot measure provider archive free space"))?;
                    if free.checked_sub(reserve_floor).is_none_or(|space| space < remaining) {
                        return Err(io_error("insufficient space for the remaining selected PANEL archive"));
                    }
                    Ok(())
                };
                check_capacity(0)?;
                exchange::receive_with_capacity(
                    &mut stream,
                    &root,
                    manifest.clone(),
                    authority,
                    randomness()?,
                    &sign,
                    still_selected,
                    check_capacity,
                )
            })();
            match result {
                Ok(()) => receipt_wake.notify_one(),
                Err(why) => eprintln!("PANEL archive transfer interrupted: {why}"),
            }
        }
        Ok(())
    });
    // Selection follows in this existing provider process while large archive
    // transfers stay off the async runtime. Neither side drives a chain clock.
    let watching = async {
        match close_worker.as_mut() {
            Some(worker) => worker.run(ctx, &close_root, provider_seed, &completed).await,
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

#[cfg(test)]
mod tests {
    use super::read_archive_bodies;
    use std::{
        cell::Cell,
        future::{Future, pending, poll_fn, ready},
        task::{Context, Poll, Waker},
    };

    #[test]
    fn archived_ack_must_be_complete_and_bound_to_the_original_and_provider() {
        use super::{ArchiveSession, DeliveryProof, Hash64, ProviderArchiveV1, SignedArchiveMessage, io_error, ml_dsa_87};
        use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::{
            ArchiveFile, transport::ArchiveReceipt,
        };
        let h = Hash64::from_u64_word;
        let mut manifest = ProviderArchiveV1 {
            genesis: h(1),
            close: h(2),
            slot: 3,
            claim: h(4),
            original_block: h(5),
            journal: ArchiveFile { bytes: 8, digest: h(6) },
            tiles: None,
        };
        let chain = h(7);
        let session = ArchiveSession::new(chain, &manifest, [8; 32]).unwrap();
        let provider = ml_dsa_87::generate_key_pair([1; 32]);
        let key = provider.verification_key.as_slice();
        let sign = |bytes: &[u8], domain: &[u8]| {
            ml_dsa_87::sign(&provider.signing_key, bytes, domain, [2; 32])
                .map(|sig| sig.as_slice().to_vec())
                .map_err(|_| io_error("test signing"))
        };
        for complete in [false, true] {
            let receipt = ArchiveReceipt { session: session.clone(), journal_offset: 8, tiles_offset: 0, complete };
            let mut frame = Vec::new();
            SignedArchiveMessage::receipt(&receipt, &sign).unwrap().write_frame(&mut frame).unwrap();
            let proof = DeliveryProof { archive: manifest.commitment(), chain, nonce: session.nonce, frame };
            let raw = serde_json::to_vec(&proof).unwrap();
            assert!(raw.len() <= 48 << 10);
            let restored: DeliveryProof = serde_json::from_slice(&raw).unwrap();
            assert_eq!(restored.check(chain, &manifest, key).is_ok(), complete);
            assert!(restored.check(chain, &manifest, ml_dsa_87::generate_key_pair([3; 32]).verification_key.as_slice()).is_err());
            let old = manifest.original_block;
            manifest.original_block = h(9);
            assert!(restored.check(chain, &manifest, key).is_err());
            manifest.original_block = old;
        }
    }

    #[tokio::test]
    async fn archive_bodies_overlap_and_keep_serial_result_order() {
        let mut cx = Context::from_waker(Waker::noop());
        let close_ready = Cell::new(false);
        let original_read = Cell::new(false);
        let close = || poll_fn(|_| {
            if close_ready.get() { Poll::Ready(Ok::<_, &str>(1)) } else { Poll::Pending }
        });
        let original = || async {
            original_read.set(true);
            Ok(2)
        };
        let serial = async { Ok((close().await?, original().await?)) };
        let mut serial = std::pin::pin!(serial);
        assert_eq!(serial.as_mut().poll(&mut cx), Poll::Pending);
        assert!(!original_read.get());

        let mut overlap = std::pin::pin!(read_archive_bodies(close(), original()));
        assert_eq!(overlap.as_mut().poll(&mut cx), Poll::Pending);
        assert!(original_read.get());
        close_ready.set(true);
        let baseline = serial.as_mut().poll(&mut cx);
        assert_eq!(baseline, Poll::Ready(Ok((1, 2))));
        assert_eq!(overlap.as_mut().poll(&mut cx), baseline);
    }

    #[tokio::test]
    async fn archive_close_error_takes_precedence_and_cancels_pending_original() {
        let mut cx = Context::from_waker(Waker::noop());
        let fail_close = Cell::new(false);
        let close = || poll_fn(|_| {
            if fail_close.get() { Poll::Ready(Err::<u8, _>("close")) } else { Poll::Pending }
        });
        let mut both_fail = std::pin::pin!(read_archive_bodies(close(), ready(Err("original"))));
        assert_eq!(both_fail.as_mut().poll(&mut cx), Poll::Pending);
        fail_close.set(true);
        assert_eq!(both_fail.as_mut().poll(&mut cx), Poll::Ready(Err("close")));
        assert_eq!(read_archive_bodies(ready(Ok(1)), ready(Err("original"))).await, Err("original"));

        struct DropRead<'a>(&'a Cell<bool>);
        impl Drop for DropRead<'_> {
            fn drop(&mut self) { self.0.set(true); }
        }
        fail_close.set(false);
        let dropped = Cell::new(false);
        let original = async {
            let _guard = DropRead(&dropped);
            pending::<Result<u8, &str>>().await
        };
        let mut early_close = std::pin::pin!(read_archive_bodies(close(), original));
        assert_eq!(early_close.as_mut().poll(&mut cx), Poll::Pending);
        assert!(!dropped.get());
        fail_close.set(true);
        assert_eq!(early_close.as_mut().poll(&mut cx), Poll::Ready(Err("close")));
        assert!(dropped.get());
    }
}
