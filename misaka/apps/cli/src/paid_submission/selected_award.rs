//! Builder handoff from an accepted Final to the funded source and award child.
use super::{SignedStage, worker_sink, checked_source_template, contains_signed_group, error, qf1_source_body, save, submit_selected_claim};
use crate::{CliError, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::moe3_award, tx::Transaction,
};
use misaka_cli::paid_hex64::{AssignmentClaimAuthorization, CandidateTipChanged, SourceAuthority, has_source_subsidy};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    path::Path,
};

fn matches_request(file: File, request: &serde_json::Value) -> Result<bool, CliError> {
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > 4096 {
        return Err(error("oversize producer source request"));
    }
    Ok(serde_json::from_slice::<serde_json::Value>(&bytes).map_err(error)? == *request)
}

/// A successful installation always follows the directory sync, including when a
/// concurrent writer or a previous process already installed the same record.
fn install(directory: &Path, path: &Path, request: &serde_json::Value) -> Result<bool, CliError> {
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(error)?;
    serde_json::to_writer(file.as_file_mut(), request).map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    let matches = match file.persist_noclobber(path) {
        Ok(_) => true,
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
            matches_request(File::open(path).map_err(error)?, request)?
        }
        Err(e) => return Err(error(e)),
    };
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)?;
    Ok(matches)
}

fn source_grant_name(genesis: Hash64, reservation: Hash64, index: u16) -> String {
    let mut key = blake2b_simd::State::new();
    key.update(b"MISAKA/producer/source-allowance/v1");
    key.update(genesis.as_byte_slice());
    key.update(reservation.as_byte_slice());
    format!(".source-{}-{index}.json", key.finalize().to_hex())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Published,
    AlreadyPublished,
    Occupied,
    Exhausted,
}

// This is a scheduling hint only. The actual G14 BASE cadence is enforced
// with the producer's monotonic clock. Other holds (notably model opportunity)
// may require a funded source request before the producer can draw.
fn source_window(state: &str, reason: &str) -> bool {
    match state {
        "drawing" => true,
        "holding" => !reason.starts_with("G14 BASE cadence:"),
        _ => false,
    }
}

async fn producer_available(node: &wallet::NodeView, expected: &str, parent: Hash64) -> Result<bool, CliError> {
    match SourceAuthority::verify_producer(&node.client, &node.params, expected, parent).await {
        Ok(status) => Ok(source_window(&status.producer_state, &status.producer_reason)),
        Err(e) if e.is::<CandidateTipChanged>() || SourceAuthority::temporarily_unavailable(&*e) => Ok(false),
        Err(e) => Err(error(e)),
    }
}

// Caller holds the directory lock. A crash before publication must never
// release a slot or charge a second slot for the same immutable request.
fn reserve(
    directory: &Path, lock: &File, limit: u16, name: impl Fn(u16) -> String, request: &serde_json::Value,
) -> Result<bool, CliError> {
    for index in 0..limit {
        let grant = directory.join(name(index));
        match File::open(&grant) {
            Ok(file) => {
                if matches_request(file, request)? {
                    lock.sync_all().map_err(error)?;
                    return Ok(true);
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return install(directory, &grant, request),
            Err(e) => return Err(error(e)),
        }
    }
    Ok(false)
}

fn offer(authority: &SourceAuthority, genesis: Hash64, reservation: Hash64, parent: Hash64, request: &serde_json::Value) -> Result<Offer, CliError> {
    // Independent builders share the producer's parent file. Serialize the two
    // no-clobber writes so the losing job keeps its allowance for the next tip.
    // The producer still reads completed files without taking this lock.
    let directory = File::open(&authority.directory).map_err(error)?;
    loop {
        // SAFETY: directory owns this descriptor until both writes finish.
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX) } == 0 { break; }
        let why = std::io::Error::last_os_error();
        if why.kind() != ErrorKind::Interrupted { return Err(error(why)); }
    }
    let path = authority.directory.join(format!("{parent}.json"));
    match File::open(&path) {
        Ok(file) => return Ok(if matches_request(file, request)? { Offer::AlreadyPublished } else { Offer::Occupied }),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(error(e)),
    }
    if let Some(limit) = authority.session_max_requests {
        if !reserve(&authority.directory, &directory, limit, |i| format!(".session-{genesis}-{i}.json"), request)? {
            return Ok(Offer::Exhausted);
        }
    }
    if !reserve(&authority.directory, &directory, authority.max_requests, |i| source_grant_name(genesis, reservation, i), request)? {
        return Ok(Offer::Exhausted);
    }
    Ok(if install(&authority.directory, &path, request)? { Offer::Published } else { Offer::Occupied })
}

/// Template construction can outlive the selected parent. Recheck even
/// on a template error so stale results cannot consume an allowance.
async fn review_and_offer<F, T>(
    authority: &SourceAuthority, genesis: Hash64, reservation: Hash64, parent: Hash64, claim: Hash64,
    available: impl Fn(bool) -> F, template: T,
) -> Result<Option<Offer>, CliError>
where
    F: std::future::Future<Output = Result<bool, CliError>>,
    T: std::future::Future<Output = Result<(serde_json::Value, Hash64), CliError>>,
{
    if !available(false).await? { return Ok(None); }
    let result = template.await;
    if !available(true).await? { return Ok(None); }
    let (request, expected) = result?;
    if expected != claim {
        return Err(error("subsidy template belongs to another claim"));
    }
    let grant = authority.clone();
    tokio::task::spawn_blocking(move || offer(&grant, genesis, reservation, parent, &request))
        .await.map_err(error)?.map(Some)
}

pub(super) fn verify_receipt(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    job: &Moe2AwardReference,
    final_receipt: &kaspa_consensus_core::palw_state_v2::PublicFinalReceipt,
    receipt: &moe3_award::AwardReceipt,
) -> Result<Option<(Hash64, u64)>, CliError> {
    let claim = job.claim;
    receipt.check_conservation().map_err(error)?;
    let permit = state.moe3_consumed_slot(job.reservation).map_err(error)?;
    let funding = state.moe3_issued_funding(claim);
    if let Some(funded) = funding.as_ref() {
        if funded.attempt != job.attempt
            || funded.output_value < receipt.coinbase
            || funded.expiry_close_slot.is_some_and(|pair| pair != (job.close, job.slot))
        {
            return Err(error("award receipt differs from issued source funding"));
        }
    }

    if receipt.reservation != job.reservation
        || receipt.miner != final_receipt.miner
        || !state.moe3_award_owns_consumption(*job, receipt.work).map_err(error)?
        || permit.is_some_and(|(owner, _)| owner != claim)
        || ((state.qf1_winner_trace_descriptor(claim).is_some() || funding.is_some()) && permit.is_none())
    {
        return Err(error("award receipt differs from consumed work, slot or producer"));
    }
    Ok(permit)
}

pub(super) async fn follow_tip(
    ctx: &Ctx,
    node: &wallet::NodeView,
    view: &PalwStateCarriageVerifiedV1,
    head: &kaspa_rpc_core::RpcHeader,
    auth: &AssignmentClaimAuthorization,
    claim: Hash64,
    close: Hash64,
    original: Hash64,
    output: &Path,
    saved: &mut Option<SignedStage>,
) -> Result<bool, CliError> {
    let state = &view.state;
    let body = qf1_source_body(node, state, original).await?;
    let job = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
    if (job.claim, job.close, job.slot) != (claim, close, auth.slot) {
        return Err(error("award differs from selected assignment"));
    }
    let Some(subject) = state.qf1_final_attempt_owner_for(job).map_err(error)? else { return Ok(false) };
    let final_receipt = state
        .fow1_public_final_receipt(&subject.as_bytes())
        .filter(|receipt| receipt.claim == claim)
        .ok_or_else(|| error("award attempt has no matching public Final"))?;
    if let Some(receipt) = state.moe3_award_receipt(claim) {
        let permit = verify_receipt(state, &job, &final_receipt, &receipt)?;
        if worker_sink(node).await? != head.hash {
            return Ok(false);
        }
        println!(
            "{}",
            serde_json::json!({"outcome":"palw_awarded","claim":claim,"finalMarker":subject,"work":receipt.work,
            "execClose":close,"originalBlock":original,"awardBlock":receipt.block,"sourceBlock":receipt.source,"slot":auth.slot,
            "reservation":job.reservation,"coinbase":receipt.coinbase,"panel":receipt.panel,"bft":receipt.bft,
            "purchase":receipt.purchase,"lpCash":receipt.lp_cash,"liabilityUntil":permit.map(|(_,until)| until),
            "sink":head.hash,"stateRoot":view.committed_root})
        );
        return Ok(true);
    }
    let tip = qf1_source_body(node, state, head.hash).await?;
    let native = if let Some(stage) = saved.as_ref() {
        let txs = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        if stage.genesis != node.params.genesis.hash
            || txs.len() != 3
            || txs[0].payload.as_slice() != moe3_award::TAG
            || Moe2AwardReference::from_transactions(&txs).ok() != Some(job)
        {
            return Err(error("saved award packet differs from authorized work"));
        }
        Some(txs)
    } else {
        None
    };
    if native.as_ref().is_some_and(|group| contains_signed_group(&tip.transactions, group))
        || (tip.transactions.iter().any(|tx| tx.payload.as_slice() == moe3_award::TAG)
            && Moe2AwardReference::from_transactions(tip.transactions.iter()).ok() == Some(job))
    {
        return Ok(false);
    }
    match state.moe3_funding_status(job, head.daa_score, node.params.palw_current_protocol_cut()) {
        Ok(accepted) if accepted == original => (),
        Ok(_) => return Err(error("source request points at a different Original")),
        Err(moe3_award::FundingError::Reservation(ErrorKind::WouldBlock, _) | moe3_award::FundingError::Halted) => return Ok(false),
        // The selected header can reach expiry before its committed parent
        // contains the release receipt. Wait for that receipt to report release.
        Err(moe3_award::FundingError::Reservation(ErrorKind::TimedOut, _)) if state.qf1_has_deferred_award(claim) => return Ok(false),
        Err(moe3_award::FundingError::Refuted(case)) => {
            if worker_sink(node).await? != head.hash { return Ok(false); }
            println!("{}", serde_json::json!({"outcome":"claim_refuted","claim":claim,"case":case,
                "reservation":job.reservation,"sink":head.hash,"stateAt":view.parent,"stateRoot":view.committed_root}));
            return Ok(true);
        }
        Err(e) => return Err(error(e)),
    }
    if !has_source_subsidy(&node.params, state, &tip, job).map_err(error)? {
        if let Some(authority) = &auth.source_authority {
            let parent = head.hash;
            let available = |after_template: bool| async move {
                match authority.expected_producer_peer.as_deref() {
                    Some(peer) => producer_available(node, peer, parent).await,
                    None => Ok(!after_template || worker_sink(node).await? == parent),
                }
            };
            let template = async {
                let (request, _, expected) = checked_source_template(node, parent, original).await?;
                Ok((request, expected))
            };
            let result = review_and_offer(authority, node.params.genesis.hash, job.reservation, parent, claim, available, template).await?;
            let outcome = match result {
                Some(Offer::Published) => Some("source_request_published"),
                Some(Offer::Occupied) => Some("source_request_parent_occupied"),
                Some(Offer::Exhausted) => Some("source_request_allowance_exhausted"),
                None | Some(Offer::AlreadyPublished) => None,
            };
            if let Some(outcome) = outcome {
                println!("{}", serde_json::json!({"outcome":outcome,"claim":claim,
                    "reservation":job.reservation,"sink":parent,"stateAt":view.parent,"headerDaa":head.daa_score,
                    "nextAction":"watch_for_funded_source"}));
            }
        }
        return Ok(false);
    }
    if saved.is_none() {
        let packet = match auth.prepare(&node.client, &node.params, state, head, close, original).await {
            Ok(packet) => packet,
            Err(e) if e.is::<CandidateTipChanged>() || SourceAuthority::temporarily_unavailable(&*e) => return Ok(false),
            Err(e) => return Err(error(e)),
        };
        save(output, head.hash, &node.params, &packet)?;
        *saved = Some(serde_json::from_reader(File::open(output).map_err(error)?).map_err(error)?);
    }
    let submission = saved.as_ref().ok_or_else(|| error("missing funded award packet"))?;
    let peer = auth.source_authority.as_ref().and_then(|a| a.expected_producer_peer.as_deref());
    if submission.expected_producer_peer.as_deref() != peer {
        return Err(error("saved award producer differs from the current grant"));
    }
    if let Err(e) = submit_selected_claim(ctx, submission, head.hash, view.parent).await {
        if worker_sink(node).await? == head.hash {
            return Err(e);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod source_grant_tests {
    use super::*;

    #[test]
    fn occupied_grants_preserve_contents_and_stop_at_the_first_invalid_record() {
        let dir = tempfile::tempdir().unwrap();
        let authority = SourceAuthority { directory: dir.path().to_owned(), expected_producer_peer: None, session_max_requests: None, max_requests: 3 };
        let [genesis, job, parent, old_parent] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let grant = |index| dir.path().join(source_grant_name(genesis, job, index));
        let first = serde_json::to_vec(&serde_json::json!({"parent":old_parent})).unwrap();
        std::fs::write(grant(0), &first).unwrap();
        let request = serde_json::json!({"parent":parent});
        let public = dir.path().join(format!("{parent}.json"));
        for invalid in [b"{".to_vec(), vec![b' '; 4097]] {
            std::fs::write(grant(1), &invalid).unwrap();
            assert!(offer(&authority, genesis, job, parent, &request).is_err());
            assert_eq!(std::fs::read(grant(0)).unwrap(), first);
            assert_eq!(std::fs::read(grant(1)).unwrap(), invalid);
            assert!(!grant(2).exists());
            assert!(!public.exists());
        }
    }

    #[test]
    fn competing_builders_keep_the_losing_jobs_allowance() {
        let dir = tempfile::tempdir().unwrap();
        let authority = SourceAuthority { directory: dir.path().to_owned(), expected_producer_peer: None, session_max_requests: None, max_requests: 1 };
        let [genesis, first, second, parent, next] = [1, 2, 3, 4, 5].map(Hash64::from_u64_word);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|threads| {
            for job in [first, second] {
                let authority = &authority;
                let barrier = &barrier;
                threads.spawn(move || {
                    barrier.wait();
                    offer(authority, genesis, job, parent, &serde_json::json!({"parent":parent,"job":job})).unwrap();
                });
            }
        });
        let published: serde_json::Value =
            serde_json::from_reader(File::open(dir.path().join(format!("{parent}.json"))).unwrap()).unwrap();
        let winner: Hash64 = serde_json::from_value(published["job"].clone()).unwrap();
        let loser = if winner == first { second } else { first };
        assert!(dir.path().join(source_grant_name(genesis, winner, 0)).is_file());
        assert!(!dir.path().join(source_grant_name(genesis, loser, 0)).exists());
        assert_eq!(offer(&authority, genesis, loser, next, &serde_json::json!({"parent":next,"job":loser})).unwrap(), Offer::Published);
    }

    #[test]
    fn resumed_offer_honours_parent_and_shared_allowance() {
        let dir = tempfile::tempdir().unwrap();
        let authority = SourceAuthority { directory: dir.path().to_owned(), expected_producer_peer: None, session_max_requests: None, max_requests: 1 };
        let [genesis, job, parent, next, other] = [1, 2, 3, 4, 5].map(Hash64::from_u64_word);
        let req = |id, claim| serde_json::json!({"parent":id,"extraData":claim});
        let request = req(parent, job);
        // Recreate the state left after the allowance was reserved but before the producer could see it.
        assert!(source_grant_name(genesis, job, u16::MAX).len() <= 255);
        let grant = dir.path().join(source_grant_name(genesis, job, 0));
        assert!(install(dir.path(), &grant, &request).unwrap());
        assert_eq!(offer(&authority, genesis, job, parent, &request).unwrap(), Offer::Published);
        assert_eq!(offer(&authority, genesis, job, parent, &request).unwrap(), Offer::AlreadyPublished);
        assert_eq!(offer(&authority, genesis, other, parent, &req(parent, other)).unwrap(), Offer::Occupied);
        assert!(!dir.path().join(source_grant_name(genesis, other, 0)).exists());
        let first: serde_json::Value =
            serde_json::from_reader(File::open(dir.path().join(format!("{parent}.json"))).unwrap()).unwrap();
        assert_eq!(first, request);
        assert_eq!(offer(&authority, genesis, job, next, &req(next, job)).unwrap(), Offer::Exhausted);
        offer(&authority, genesis, other, next, &req(next, other)).unwrap();
    }

    #[tokio::test]
    async fn cooldown_moved_parent_and_replaced_peer_consume_no_grant() {
        let dir = tempfile::tempdir().unwrap();
        let grant = SourceAuthority {
            directory: dir.path().to_owned(), expected_producer_peer: Some("node0".into()),
            session_max_requests: Some(3), max_requests: 3,
        };
        let [genesis, job, parent, claim] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let attempt = |before: bool, after: Result<bool, &'static str>| {
            review_and_offer(&grant, genesis, job, parent, claim,
                move |done| std::future::ready(if done { after.map_err(error) } else { Ok(before) }),
                async move {
                    assert!(before, "template requested during BASE cooldown");
                    Ok((serde_json::json!({"parent":parent,"job":job}), claim))
                })
        };
        assert_eq!(attempt(false, Ok(true)).await.unwrap(), None);
        assert_eq!(attempt(true, Ok(false)).await.unwrap(), None);
        assert!(attempt(true, Err("peer changed")).await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        assert_eq!(attempt(true, Ok(true)).await.unwrap(), Some(Offer::Published));
    }

    #[test]
    fn two_jobs_share_a_durable_session_limit() {
        let dir = tempfile::tempdir().unwrap();
        let grant = SourceAuthority {
            directory: dir.path().to_owned(), expected_producer_peer: Some("node0".into()),
            session_max_requests: Some(3), max_requests: 3,
        };
        let [genesis, a, b, first, second, third, fourth] = [1, 2, 3, 4, 5, 6, 7].map(Hash64::from_u64_word);
        let req = |parent, job| serde_json::json!({"parent":parent,"job":job});
        let publish = |parent, job| offer(&grant, genesis, job, parent, &req(parent, job)).unwrap();
        let slot = dir.path().join(format!(".session-{genesis}-0.json"));
        assert!(install(dir.path(), &slot, &req(first, a)).unwrap());
        assert_eq!(publish(first, a), Offer::Published);
        assert_eq!(publish(first, b), Offer::Occupied);
        assert_eq!(publish(second, b), Offer::Published);
        assert_eq!(publish(third, a), Offer::Published);
        assert_eq!(publish(second, b), Offer::AlreadyPublished);
        assert_eq!(publish(fourth, b), Offer::Exhausted);
        assert!(!dir.path().join(format!("{fourth}.json")).exists());
        assert!(!dir.path().join(source_grant_name(genesis, b, 1)).exists());
    }

    #[test]
    fn producer_wait_precedes_parent_reservation() {
        let check = source_window;
        assert!(!check("holding", "G14 BASE cadence: next attempt submission in 1 ms"));
        assert!(!check("disabled", ""));
        assert!(!check("syncing", ""));
        assert!(check("drawing", ""));
        assert!(check("holding", "model block opportunity"));
    }

    #[test]
    fn funded_award_requires_same_synced_producer_even_during_cooldown() {
        let params = &kaspa_consensus_core::config::params::MAINNET_PARAMS;
        let status = kaspa_rpc_core::GetPalwNodeStatusResponse {
            genesis_hash: params.genesis.hash.to_string(),
            consensus_params_id: params.consensus_params_id().to_string(),
            consensus_schedule_id: params.consensus_schedule_id().to_string(),
            producer_state: "holding".into(),
            producer_reason: "G14 BASE cadence: next attempt submission in 1 ms".into(),
            ..Default::default()
        };
        let check = |s, peer, synced| SourceAuthority::check_producer(params, s, "node0", peer, synced);
        assert!(!source_window(&status.producer_state, &status.producer_reason));
        assert!(check(&status, "node0", true).is_ok());
        assert!(check(&status, "node2", true).is_err());
        assert!(SourceAuthority::temporarily_unavailable(&*check(&status, "node0", false).unwrap_err()));
        assert!(!SourceAuthority::temporarily_unavailable(&*check(&status, "node2", false).unwrap_err()));
        assert!(SourceAuthority::check_producer(params, &status, "", "", true).is_err());
        let changed = kaspa_rpc_core::GetPalwNodeStatusResponse {
            consensus_schedule_id: String::new(), ..status.clone()
        };
        assert!(check(&changed, "node0", true).is_err());
    }

    #[test]
    fn saved_award_retains_producer_across_reconnect_and_reads_old_packets() {
        let mut packet = serde_json::json!({
            "genesis": Hash64::from_u64_word(1), "pinned_block": Hash64::from_u64_word(2),
            "source_parent": Hash64::from_u64_word(3), "transactions": []
        });
        let old: SignedStage = serde_json::from_value(packet.clone()).unwrap();
        assert!(old.expected_producer_peer.is_none());
        assert_eq!(serde_json::to_value(old).unwrap(), packet);
        packet["expected_producer_peer"] = "node0".into();
        let pinned: SignedStage = serde_json::from_value(packet.clone()).unwrap();
        assert_eq!(pinned.expected_producer_peer.as_deref(), Some("node0"));
        assert_eq!(serde_json::to_value(pinned).unwrap(), packet);
    }

    #[test]
    fn source_peer_pin_keeps_old_grants_readable() {
        let old: SourceAuthority = serde_json::from_str(r#"{"directory":"source","max_requests":3}"#).unwrap();
        assert!(old.expected_producer_peer.is_none());
        let new: SourceAuthority = serde_json::from_str(
            r#"{"directory":"source","max_requests":3,"expected_producer_peer":"node0"}"#,
        ).unwrap();
        assert_eq!(new.expected_producer_peer.as_deref(), Some("node0"));
    }
}
