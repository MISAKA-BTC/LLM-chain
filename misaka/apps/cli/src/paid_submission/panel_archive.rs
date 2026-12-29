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

// In a selected joint epoch the scheduled Blue is a floor, not a
// deadline. The accepted Original and PANEL release still cap transfer.
fn archive_expired(
    selected: bool, blue: u64, daa: u64, panel_blue: u64, release: u64, original_end: u64, closed: bool,
) -> bool {
    closed || (!selected && blue >= panel_blue) || daa >= release.min(original_end)
}

/// A descendant can advance while reading both signed bodies. Keep the
/// exact committing header selected and reject an import, reconnect or
/// republication at the same tip. Check the optional pin even on expiry.
pub(super) async fn confirm_selection(
    node: &NodeView,
    session: &kaspa_wrpc_client::client::ReadSession,
    before: &kaspa_rpc_core::market_position::PositionPublication,
    view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    checkpoint: Option<super::PaidCheckpoint>,
) -> CliResult {
    if let Some(anchor) = checkpoint { anchor.check(node).await?; }
    let tip = before.selected_block();
    let current = worker_sink(node).await?;
    let after = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, current).await.map_err(error)?;
    super::selected_carriage_header(node, tip, view.parent, view.committed_root).await?;
    if before.import_epoch() != after.import_epoch() || (current == tip && before != &after)
        || misaka_palw_sdk::resident_job::checked_import(&node.client, &node.params).await.map_err(error)? != before.import_epoch()
        || !node.client.same_read_session(session)
    {
        return Err(error("archive publication changed during selected Original review"));
    }
    Ok(())
}

async fn selection(
    node: &NodeView,
    tip: Hash64,
    genesis: Hash64,
    close: Hash64,
    slot: u64,
    claim: Hash64,
    original: Hash64,
    signed: Option<&[Transaction]>,
    checkpoint: Option<super::PaidCheckpoint>,
) -> Result<SelectedArchive, CliError> {
    if node.params.genesis.hash != genesis {
        return Err(error("archive belongs to another genesis"));
    }
    let session = node.client.read_session();
    let before = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip).await.map_err(error)?;
    let (view, header) = selected_carriage(node, tip).await?;
    if before.selected_daa().is_some_and(|daa| daa != header.daa_score) {
        return Err(error("archive publication differs from the selected header"));
    }
    let check_publication = || confirm_selection(node, &session, &before, &view, checkpoint);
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
    let epoch = view.state.tb1_common_prepared_epoch(receipt.preparation).map_err(error)?
        .ok_or_else(|| error("missing prepared PANEL contract for archive"))?;
    let selected = epoch.has_selected_joint();
    let (_, intake) = view.state.qf1_original_for_slot(close, slot).map_err(error)?
        .filter(|(id, row)| *id == claim && row.original_block == original)
        .ok_or_else(|| error("archive differs from the selected PANEL Original"))?;
    let closed = view.state.tb1_certificate_pair(close).is_some();
    if archive_expired(selected, header.blue_score, header.daa_score, panel.close_blue_score,
        panel.release_from_daa, intake.deadline, closed) {
        check_publication().await?;
        return Err(super::expired_mining_window("panel_archive", serde_json::json!({
            "close":close, "slot":slot, "claim":claim, "original":original, "panelCertified":closed
        }), &header, view.parent, (!selected).then_some(panel.close_blue_score), Some(panel.release_from_daa.min(intake.deadline))));
    }
    // Both block hashes are fixed by this view. Overlap the independent
    // reads when the node has to supply their authenticated bodies.
    let (close_body, original_body) = read_archive_bodies(
        qf1_source_body(node, &view.state, close),
        qf1_source_body(node, &view.state, original),
    ).await?;
    if let Some(group) = signed {
        check_original(group, &original_body.transactions, close, slot, claim)?;
    }
    let (_, registration, _) =
        ExecCloseCarrier::read_accepted_registration(&close_body, &receipt, slot)
            .map_err(|e| error(format!("archive registration is unavailable: {e:?}")))?;
    let (policy, chain) = accepted_panel_policy_context(&node.params, &view.state, close, header.daa_score)?;
    let provider = public_panel_policy_by_id(&node.params, policy).map_err(error)?;
    // At and beyond the old fixed edge a positive check of the live
    // intake is mandatory. Missing roots are not a proof of closure.
    if selected && header.blue_score >= panel.close_blue_score {
        let (_, floor, rows) = kaspa_consensus_core::palw_tb1::panel_policy::common_panel_intake(
            &view.state, view.parent, chain, close, provider.clone(), header.blue_score, header.daa_score,
        ).map_err(error)?;
        if floor != panel.close_blue_score || !rows.iter().any(|(s, c, row)| (*s, *c, row) == (slot, claim, &intake)) {
            return Err(error("archive no longer matches the selected joint PANEL intake"));
        }
    }
    let work = HistoryWork::from_original(chain, &view.state, claim, &original_body, &close_body)
        .map_err(error)?
        .ok_or_else(|| error("archive Original no longer has a live material duty"))?;
    check_publication().await?;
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

fn check_original(
    group: &[Transaction], body: &[Transaction], close: Hash64, slot: u64, claim: Hash64,
) -> CliResult {
    let reference = Moe2AwardReference::from_transactions(group).map_err(|why| error(why.reason()))?;
    if (reference.close, reference.slot, reference.claim) != (close, slot, claim)
        || group.iter().filter(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG)).count() != 1
        || !super::contains_signed_group(body, group)
        || Moe2AwardReference::from_transactions(body).ok() != Some(reference)
    {
        return Err(error("PANEL archive differs from the signed Original or selected group"));
    }
    Ok(())
}

fn archive_original(path: &Path, expected_digest: &str) -> Result<SignedStage, CliError> {
    let bytes = super::signing_journal::read_bytes(path, 64 << 20)?
        .ok_or_else(|| error("missing archive Original"))?;
    if super::follow_on::sha(&bytes) != expected_digest {
        return Err(error("archive Original changed after the delivery was queued"));
    }
    serde_json::from_slice(&bytes).map_err(error)
}

pub(super) async fn upload(
    ctx: &Ctx,
    address: SocketAddr,
    mine_request: &Path,
    output: &Path,
    expected_digest: &str,
    checkpoint: Option<PaidCheckpointPin>,
    prior: Option<&DeliveryProof>,
) -> Result<DeliveryProof, CliError> {
    let stage = archive_original(output, expected_digest)?;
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
        Some(&native),
        checkpoint,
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
    let work = (chosen.work.original_block, chosen.work.job, chosen.work.roots, chosen.work.counts);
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
    // Hashing local material, retry waits and the transfer itself can each
    // outlive a selection. Check before the first transfer and after each one.
    let mut completed = None;
    loop {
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
                                manifest.claim, manifest.original_block, Some(&native), checkpoint).await?;
        manifest.check_sizes(&current.work).map_err(error)?;
        if current.chain != chain || current.provider_key != provider_key || current.owner_key != owner_key
            || (current.work.original_block, current.work.job, current.work.roots, current.work.counts) != work
        {
            return Err(error("archive delivery differs from original selected authority"));
        }
        if let Some((nonce, frame)) = completed {
            let proof = DeliveryProof { archive: manifest.commitment(), chain, nonce, frame };
            proof.check(chain, &manifest, &current.provider_key).map_err(error)?;
            return Ok(proof);
        }
        let local = directory.clone();
        let provider = provider_key.clone();
        let archive = manifest.clone();
        let key = signer.clone();
        let signing_params = node.params.clone();
        let transfer = tokio::task::spawn_blocking(move || {
            misaka_palw_remote::delivery::DeliveryRun::check_archive_origin(&local, job.reservation)?;
            let sign = |data: &[u8], domain: &[u8]| {
                let _writer = misaka_cli::writer::lease(&signing_params)?;
                ml_dsa_87::sign(&key.signing_key, data, domain, randomness()?)
                    .map(|sig| sig.as_slice().to_vec())
                    .map_err(|_| io_error("owner archive signature failed"))
            };
            let mut attempt = misaka_palw_remote::delivery::DeliveryRun::archive_attempt(
                &local, job.reservation, &archive, chain, &provider, address,
            )?;
            let result = tcp_meter::observe(
                "miner-provider-upload",
                archive.genesis,
                archive.claim,
                address,
                configure_stream,
                |stream, initial| {
                    let mut frames = attempt.stream(stream);
                    exchange::send_with_proof(&mut frames, &local, &archive, chain, &provider, &sign, |receipt| {
                        *initial = Some(serde_json::json!({
                            "journalOffset":receipt.journal_offset, "tilesOffset":receipt.tiles_offset, "complete":receipt.complete,
                        }));
                    })
                },
            );
            attempt.finish(result)
        })
        .await
        .map_err(error)?;
        completed = match transfer {
            Err(why) if retryable_transport(&why) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                None
            }
            Err(why) => return Err(error(why)),
            Ok(proof) => Some(proof),
        };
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
                                None,
                                None,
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
                    let _writer = misaka_cli::writer::lease(&node.params)?;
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
    use super::{archive_expired, read_archive_bodies};
    use std::{
        cell::Cell,
        future::{Future, pending, poll_fn, ready},
        task::{Context, Poll, Waker},
    };

    #[test]
    fn archive_floor_is_not_expiry_but_release_original_end_and_certification_still_stop() {
        for (selected, blue, daa, original_end, closed, expired) in [
            (false, 9, 19, 25, false, false), (false, 10, 19, 25, false, true),
            (true, 10, 19, 25, false, false), (true, 11, 19, 25, false, false),
            (true, 11, 20, 25, false, true), (true, 11, 19, 19, false, true),
            (true, 11, 19, 25, true, true), (false, 9, 19, 25, true, true),
        ] {
            assert_eq!(archive_expired(selected, blue, daa, 10, 20, original_end, closed), expired);
        }
    }

    #[test]
    fn archive_requires_the_original_group_after_provider_wait_or_reselection() {
        use super::{Hash64, Moe2AwardReference, check_original};
        use crate::paid_submission::unsigned_committee_carrier;
        use kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG;

        let h = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim:h(1), attempt:[2;32], close:h(3), slot:4, reservation:h(5) };
        let group = [
            unsigned_committee_carrier(TAG.to_vec(), None),
            unsigned_committee_carrier(job.encode().to_vec(), None),
        ];
        let verify = |body: &[_]| check_original(&group, body, job.close, job.slot, job.claim);
        verify(&group).unwrap();
        assert!(verify(&group[1..]).is_err());
        let mut replaced = group.clone();
        replaced[0] = unsigned_committee_carrier([TAG.as_slice(), &[1]].concat(), None);
        assert!(verify(&replaced).is_err());
        replaced = group.clone();
        replaced[1] = unsigned_committee_carrier(Moe2AwardReference { reservation:h(6), ..job }.encode().to_vec(), None);
        assert!(verify(&replaced).is_err());
        assert!(check_original(&group, &group, job.close, job.slot + 1, job.claim).is_err());
        assert!(check_original(&group, &group, job.close, job.slot, h(7)).is_err());
        verify(&group).unwrap();
    }

    #[test]
    fn archive_reads_the_digest_bound_stage_once_and_rejects_replacement() {
        use super::{Hash64, archive_original};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.json");
        let h = Hash64::from_u64_word;
        let original = |parent| serde_json::to_vec(&serde_json::json!({
            "genesis":h(1),"pinned_block":h(2),"source_parent":h(parent),"transactions":[]
        })).unwrap();
        let digest = crate::paid_submission::follow_on::sha(&original(3));
        assert!(archive_original(&path, &digest).is_err());
        std::fs::write(&path, original(3)).unwrap();
        assert_eq!(archive_original(&path, &digest).unwrap().source_parent, h(3));
        std::fs::write(&path, original(4)).unwrap();
        assert!(archive_original(&path, &digest).is_err());
    }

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
