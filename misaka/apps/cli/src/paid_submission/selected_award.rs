//! Builder handoff from an accepted Final to the funded source and award child.
use super::{SignedStage, worker_sink, checked_source_template, contains_signed_group, error, qf1_source_body, save};
use super::selected_replay::SignedRetry;
use crate::{CliError, CliResult, wallet};
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::{PalwBondKeyV2, minimal_review_fee::MinimalReviewRewardQuoteV1, moe3_award}, tx::Transaction,
};
use misaka_cli::paid_hex64::{AssignmentClaimAuthorization, CandidateTipChanged, SourceAuthority, has_source_subsidy};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

#[path = "reward_observation.rs"]
mod reward_observation;
pub(super) use reward_observation::selected_economics;

/// Resolve only the account whose balance is shown alongside the award.
/// The miner outpoint remains part of the award even for a third-party wallet.
pub(super) fn position_account(
    recipient: Option<Hash64>,
    final_payout: Hash64,
    miner: PalwBondKeyV2,
) -> (Hash64, Option<PalwBondKeyV2>) {
    match recipient {
        Some(owner) => (owner, None),
        None => (final_payout, Some(miner)),
    }
}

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
        // An offer cannot activate the profile or release storage. Preserve
        // both grants until the producer can actually use the request.
        "holding" => !reason.starts_with("G14 BASE cadence:") && !matches!(reason,
            "MOE3 source profile not active" | "retention storage budget paused" | "local attempt retention unavailable"
        ),
        _ => false,
    }
}

fn reconsider_source(
    retry: &mut SignedRetry, peer: Option<&str>, parent: Hash64, result: Option<Offer>, now: std::time::Instant,
) {
    // Unpinned legacy grants have no local producer status. Published,
    // occupied and exhausted slots never get a same-parent offer retry.
    if result.is_none() && peer.is_some() {
        retry.await_source(parent, now);
    }
}

async fn producer_available(node: &wallet::NodeView, expected: &str, parent: Hash64) -> Result<bool, CliError> {
    match SourceAuthority::verify_producer(&node.client, &node.params, expected, parent).await {
        Ok(status) => Ok(source_window(&status.producer_state, &status.producer_reason)),
        Err(e) if e.is::<CandidateTipChanged>() || SourceAuthority::temporarily_unavailable(&*e) => Ok(false),
        Err(e) => Err(error(e)),
    }
}

enum GrantSlot {
    Retained,
    Free(PathBuf),
    Exhausted,
}

// Inspect both limits under the same lock before writing either journal.
// A retained reservation counts even if publication was interrupted.
fn grant_slot(
    directory: &Path, limit: u16, name: impl Fn(u16) -> String, request: &serde_json::Value,
) -> Result<GrantSlot, CliError> {
    for index in 0..limit {
        let grant = directory.join(name(index));
        match File::open(&grant) {
            Ok(file) => {
                if matches_request(file, request)? { return Ok(GrantSlot::Retained); }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(GrantSlot::Free(grant)),
            Err(e) => return Err(error(e)),
        }
    }
    Ok(GrantSlot::Exhausted)
}

// None means the lock is busy. Never queue a publication behind another
// writer using the producer and parent observed before that wait.
fn try_offer(
    authority: &SourceAuthority, genesis: Hash64, reservation: Hash64, parent: Hash64, request: &serde_json::Value,
) -> Result<Option<Offer>, CliError> {
    let directory = File::open(&authority.directory).map_err(error)?;
    loop {
        // SAFETY: directory owns this descriptor until all writes finish.
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 { break; }
        let why = std::io::Error::last_os_error();
        if why.kind() == ErrorKind::WouldBlock { return Ok(None); }
        if why.kind() != ErrorKind::Interrupted { return Err(error(why)); }
    }
    let path = authority.directory.join(format!("{parent}.json"));
    match File::open(&path) {
        Ok(file) => {
            if !matches_request(file, request)? { return Ok(Some(Offer::Occupied)); }
            directory.sync_all().map_err(error)?;
            return Ok(Some(Offer::AlreadyPublished));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(error(e)),
    }
    let session = authority.session_max_requests.map(|limit|
        grant_slot(&authority.directory, limit, |i| format!(".session-{genesis}-{i}.json"), request)
    ).transpose()?;
    if matches!(session, Some(GrantSlot::Exhausted)) { return Ok(Some(Offer::Exhausted)); }
    let job = grant_slot(&authority.directory, authority.max_requests, |i| source_grant_name(genesis, reservation, i), request)?;
    if matches!(job, GrantSlot::Exhausted) { return Ok(Some(Offer::Exhausted)); }
    for slot in session.into_iter().chain([job]) {
        match slot {
            GrantSlot::Retained => directory.sync_all().map_err(error)?,
            GrantSlot::Free(grant) => {
                if !install(&authority.directory, &grant, request)? { return Ok(Some(Offer::Exhausted)); }
            }
            GrantSlot::Exhausted => return Ok(Some(Offer::Exhausted)),
        }
    }
    Ok(Some(if install(&authority.directory, &path, request)? { Offer::Published } else { Offer::Occupied }))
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
    let (request, expected) = match result {
        Err(e) if e.code == crate::exit::NOT_READY => return Ok(None),
        other => other?,
    };
    if expected != claim {
        return Err(error("subsidy template belongs to another claim"));
    }
    // Keep contention retries short. The watcher can reconsider the next
    // selected tip without charging either allowance or extending the grant.
    let mut delays = [10, 30, 100].into_iter();
    loop {
        let grant = authority.clone();
        let packet = request.clone();
        let result = tokio::task::spawn_blocking(move || try_offer(&grant, genesis, reservation, parent, &packet))
            .await.map_err(error)??;
        if result.is_some() { return Ok(result); }
        let Some(ms) = delays.next() else { return Ok(None) };
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        if !available(true).await? { return Ok(None); }
    }
}

// Expiry is a selected release receipt, never an inference from the
// current clock or the absence of an Award. Legacy jobs can have no row.
pub(super) fn selected_release(
    view: &PalwStateCarriageVerifiedV1, job: &Moe2AwardReference,
) -> Result<Option<(u64, u64)>, CliError> {
    let state = &view.state;
    checked_release(state.qf1_expired_award(job.claim), job.reservation, view.parent_daa, || {
        Ok(state.moe3_award_receipt(job.claim).is_some()
            || state.moe3_issued_funding(job.claim).is_some()
            || state.moe3_consumed_slot(job.reservation).map_err(error)?.is_some())
    })
}

fn checked_release(
    receipt: Option<(Hash64, u64, u64)>, reservation: Hash64, parent_daa: u64,
    consumed: impl FnOnce() -> Result<bool, CliError>,
) -> Result<Option<(u64, u64)>, CliError> {
    let Some((owner, expires_at, released)) = receipt else { return Ok(None) };
    if owner != reservation || parent_daa < expires_at || consumed()? {
        return Err(error("unawarded expiry receipt differs from the registered job or its Ticket"));
    }
    Ok(Some((expires_at, released)))
}

// The nominal amount fixes the allocation split. Only the actual
// issuance (plus any fees) enters the Minimal award's funding output.
fn verify_funding(
    job: &Moe2AwardReference,
    nominal: u64,
    original: Option<MinimalReviewRewardQuoteV1>,
    retained: Option<MinimalReviewRewardQuoteV1>,
    funding: Option<moe3_award::IssuedFunding>,
) -> CliResult {
    if original != retained {
        return Err(error("Minimal issuance differs from the original CCU and fee settlement"));
    }
    let required = if let Some(quote) = original {
        quote.validate().map_err(error)?;
        if quote.claim != job.claim || quote.nominal_sompi != nominal || quote.issued_sompi == 0
            || funding.and_then(|f| f.expiry_close_slot) != Some((job.close, job.slot))
        {
            return Err(error("Minimal issuance lacks its exact claim, nominal allocation or funded slot"));
        }
        quote.issued_sompi
    } else {
        nominal
    };
    if funding.is_some_and(|f| f.attempt != job.attempt || f.output_value < required
        || f.expiry_close_slot.is_some_and(|pair| pair != (job.close, job.slot)))
    {
        return Err(error("award receipt differs from issued source funding"));
    }
    Ok(())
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
    let original = state.minimal_review_reward_quote(claim, receipt.coinbase).map_err(error)?;
    let retained = if original.is_some() {
        let native = state.minimal_native_final_receipt(claim).map_err(error)?
            .ok_or_else(|| error("Minimal award lost its native Final"))?;
        if state.moe3_award_receipt(claim).as_ref() != Some(receipt)
            || state.fow1_public_final_receipt(&native.subject().as_bytes()).as_ref() != Some(final_receipt)
            || native.work() != receipt.work
        {
            return Err(error("Minimal award differs from its selected Final or Work"));
        }
        Some(state.checked_minimal_award_issuance(claim).map_err(error)?)
    } else {
        state.moe3_minimal_review_award(claim).map_err(error)?
    };
    verify_funding(job, receipt.coinbase, original, retained.map(|r| r.quote), funding)?;

    if final_receipt.claim != job.claim
        || receipt.reservation != job.reservation
        || receipt.miner != final_receipt.miner
        || !state.moe3_award_owns_consumption(*job, receipt.work).map_err(error)?
        || permit.is_some_and(|(owner, _)| owner != claim)
        || ((state.qf1_winner_trace_descriptor(claim).is_some() || funding.is_some()) && permit.is_none())
    {
        return Err(error("award receipt differs from consumed work, slot or producer"));
    }
    Ok(permit)
}

pub(super) fn check_saved_peer(stage: &SignedStage, expected: Option<&str>) -> CliResult {
    if stage.expected_producer_peer.as_deref() != expected {
        return Err(error("saved award producer differs from the current grant"));
    }
    Ok(())
}

// Only a selected AwardReceipt completes the watch. The submission RPC can
// report a duplicate before the accepting child's state is visible. Preserve
// the signed group and its original acceptance pin across that gap.
fn reconcile_submission(retry: &mut SignedRetry, tip: Hash64, result: CliResult, now: std::time::Instant) -> CliResult {
    match result {
        Err(e) if retry.await_selected(tip, e.code, now) => {
            eprintln!("Award awaiting selected reconciliation: {}", e.msg);
            Ok(())
        }
        result => result,
    }
}

// submit_selected_claim separately reviews this tip and searches for
// acceptance from the first signed source, including a replaced sibling.
fn restore_award_review(packet: &mut serde_json::Value, tip: Hash64, parent: Hash64) -> Result<Hash64, CliError> {
    let result = &packet["result"];
    if result["source"] != serde_json::json!(tip) || result["sourceParent"] != serde_json::json!(parent)
        || packet["point"] != serde_json::json!(parent) {
        return Err(error("award preparation differs from current selected review"));
    }
    let first = &result["firstAwardReview"];
    let source: Hash64 = serde_json::from_value(first["source"].clone()).map_err(error)?;
    let initial: Hash64 = serde_json::from_value(first["parent"].clone()).map_err(error)?;
    if source == Hash64::default() || initial == Hash64::default() || source == initial || (source == tip && initial != parent) {
        return Err(error("invalid first award acceptance review"));
    }
    packet["point"] = serde_json::json!(initial);
    Ok(source)
}

pub(super) fn selected_report(
    view: &PalwStateCarriageVerifiedV1, job: Moe2AwardReference, original: Hash64, tip: Hash64, subject: Hash64,
) -> Result<Option<serde_json::Value>, CliError> {
    let state = &view.state;
    let claim = job.claim;
    let final_receipt = state
        .fow1_public_final_receipt(&subject.as_bytes())
        .filter(|receipt| receipt.claim == claim)
        .ok_or_else(|| error("award attempt has no matching public Final"))?;
    if let Some(receipt) = state.moe3_award_receipt(claim) {
        let permit = verify_receipt(state, &job, &final_receipt, &receipt)?;
        let economics = selected_economics(state, &job, &receipt, view.parent_daa)?;
        return Ok(Some(serde_json::json!({"outcome":"palw_awarded","claim":claim,"finalMarker":subject,"work":receipt.work,
            "execClose":job.close,"originalBlock":original,"awardBlock":receipt.block,"sourceBlock":receipt.source,"slot":job.slot,
            "reservation":job.reservation,"coinbase":receipt.coinbase,"panel":receipt.panel,"bft":receipt.bft,
            "purchase":receipt.purchase,"lpCash":receipt.lp_cash,"liabilityUntil":permit.map(|(_,until)| until),
            "sink":tip,"stateRoot":view.committed_root,"stateParent":view.parent,"innerStateRoot":view.state_root,
            "selectedEconomics":economics})));
    }
    Ok(None)
}

pub(super) async fn follow_tip(
    dispatch: &mut super::selected_replay::Dispatch,
    node: &wallet::NodeView,
    view: &PalwStateCarriageVerifiedV1,
    head: &kaspa_rpc_core::RpcHeader,
    auth: &AssignmentClaimAuthorization,
    claim: Hash64,
    close: Hash64,
    original: Hash64,
    output: &Path,
    saved: &mut Option<SignedStage>,
    retry: &mut SignedRetry,
    review: &super::selected_replay::Review,
    retained: Option<Moe2AwardReference>,
) -> Result<bool, CliError> {
    let state = &view.state;
    let body = qf1_source_body(node, state, original).await?;
    let job = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
    if (job.claim, job.close, job.slot) != (claim, close, auth.slot) || retained.is_some_and(|packet| packet != job) {
        return Err(error("award differs from selected assignment"));
    }
    let Some(subject) = state.qf1_final_attempt_owner_for(job).map_err(error)? else { return Ok(false) };
    if let Some(report) = selected_report(view, job, original, head.hash, subject)? {
        if !review.current(node).await? { return Ok(false); }
        println!("{report}");
        return Ok(true);
    }
    let tip = qf1_source_body(node, state, head.hash).await?;
    let peer = auth.source_authority.as_ref().and_then(|a| a.expected_producer_peer.as_deref());
    let native = if let Some(stage) = saved.as_ref() {
        // After restart a saved group might belong to a different producer.
        // Reject that mismatch before charging a new source request.
        check_saved_peer(stage, peer)?;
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
            if !review.current(node).await? { return Ok(false); }
            println!("{}", serde_json::json!({"outcome":"claim_refuted","claim":claim,"case":case,
                "reservation":job.reservation,"sink":head.hash,"stateAt":view.parent,"stateRoot":view.committed_root}));
            return Ok(true);
        }
        Err(e) => return Err(error(e)),
    }
    // The paid state carried by this tip commits its parent. Derive the
    // exact Work from the signed Original and this worker's disclosure, not
    // the global anchor count. Check before consuming either request grant.
    let immediate = if !state.moe3_requires_immediate_export(claim).map_err(error)? {
        None
    } else {
        use kaspa_consensus_core::{
            palw_attempt_v2::palw_network_domain_v2_for,
            palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
            palw_tb1::qf1_work_carrier::{resolve_moe3_award_work, work_disclosure},
        };
        let chain = palw_network_domain_v2_for(node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash));
        let close_body = qf1_source_body(node, state, close).await?;
        let original_source = Moe2AwardSource::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
        let disclosure = match &native {
            // An interrupted submission retains its exact disclosure, even
            // if the worker no longer has the local tokenizer after restart.
            Some(txs) => work_disclosure(txs).map_err(error)?.to_vec(),
            None => auth.award_disclosure().map_err(error)?,
        };
        let work = resolve_moe3_award_work(&chain.as_bytes(), state, original_source, &close_body, &body, &disclosure)
            .map_err(|why| error(format!("invalid MOE3 source disclosure: {why:?}")))?;
        let subject = work.certification_subject();
        if !subject.moe3_export_ready(state, &node.params, head.daa_score).map_err(error)? {
            return Ok(false);
        }
        Some(subject)
    };
    if !has_source_subsidy(&node.params, state, &tip, job).map_err(error)? {
        if let Some(authority) = &auth.source_authority {
            let parent = head.hash;
            let available = |after_template: bool| async move {
                if !review.current(node).await? { return Ok(false); }
                match authority.expected_producer_peer.as_deref() {
                    Some(peer) => producer_available(node, peer, parent).await,
                    None => Ok(!after_template || worker_sink(node).await? == parent),
                }
            };
            let template = async {
                let (request, candidate, expected) = checked_source_template(node, parent, original).await?;
                if let Some(subject) = immediate
                    && !subject.moe3_export_ready(state, &node.params, candidate.block.header.daa_score).map_err(error)?
                {
                    return Err(CliError::new(crate::exit::NOT_READY, "MOE3 export awaits candidate maturity"));
                }
                Ok((request, expected))
            };
            let result = review_and_offer(authority, node.params.genesis.hash, job.reservation, parent, claim, available, template).await?;
            // A pinned producer can recover without a child on any network.
            // The timer reopens the full review, including the original DAA
            // deadline. A completed offer never schedules a second attempt.
            reconsider_source(retry, peer, parent, result, std::time::Instant::now());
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
        if !review.current(node).await? { return Ok(false); }
        let mut packet = match auth.prepare(&node.client, &node.params, state, head, close, original).await {
            Ok(packet) => packet,
            Err(e) if e.is::<CandidateTipChanged>() || SourceAuthority::temporarily_unavailable(&*e) => return Ok(false),
            Err(e) => return Err(error(e)),
        };
        let pin = restore_award_review(&mut packet, head.hash, view.parent)?;
        save(output, pin, &node.params, &packet)?;
        *saved = Some(dispatch.saved(node)?);
    }
    let submission = saved.as_ref().ok_or_else(|| error("missing funded award packet"))?;
    check_saved_peer(submission, peer)?;
    let Some(result) = dispatch.submit(node, review, view.parent, submission, retry).await? else { return Ok(false) };
    if let Err(e) = reconcile_submission(retry, head.hash, result, std::time::Instant::now()) {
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
    fn selected_position_reads_the_retained_wallet_or_only_the_legacy_bond() {
        let h = Hash64::from_u64_word;
        for index in [0, 1] {
            let bond = PalwBondKeyV2(kaspa_consensus_core::tx::TransactionOutpoint::new(h(1), index));
            assert_eq!(position_account(Some(h(2)), h(3), bond), (h(2), None));
            assert_eq!(position_account(Some(h(3)), h(3), bond), (h(3), None));
            assert_eq!(position_account(None, h(3), bond), (h(3), Some(bond)));
        }
    }

    #[test]
    fn minimal_award_funds_only_authenticated_actual_issuance_and_keeps_legacy_floor() {
        let h = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim:h(1), attempt:[1;32], close:h(2), slot:3, reservation:h(4) };
        let quote = MinimalReviewRewardQuoteV1 {
            version:2, offer:h(5), claim:job.claim, payer:h(6), fee_finalization:h(7), nominal_sompi:100,
            panel_budget_sompi:5, paid_service_sompi:2, reimbursement_sompi:2, unissued_sompi:3, issued_sompi:97,
        };
        let funding = moe3_award::IssuedFunding {
            outpoint:kaspa_consensus_core::tx::TransactionOutpoint::new(h(8), 0), output_value:97, attempt:job.attempt,
            source_daa:50, expiry_close_slot:Some((job.close,job.slot)),
        };
        let check = |retained, source| verify_funding(&job, 100, Some(quote), retained, source);
        assert!(check(Some(quote), Some(funding)).is_ok());
        assert!(check(Some(quote), Some(moe3_award::IssuedFunding {output_value:99, ..funding})).is_ok());
        for wrong in [
            moe3_award::IssuedFunding {output_value:96, ..funding},
            moe3_award::IssuedFunding {expiry_close_slot:None, ..funding},
            moe3_award::IssuedFunding {attempt:[2;32], ..funding},
            moe3_award::IssuedFunding {expiry_close_slot:Some((job.close,4)), ..funding},
        ] {
            assert!(check(Some(quote), Some(wrong)).is_err());
        }
        assert!(check(Some(quote), None).is_err());
        assert!(check(None, Some(funding)).is_err());
        assert!(check(Some(MinimalReviewRewardQuoteV1 {payer:h(9), ..quote}), Some(funding)).is_err());
        assert!(verify_funding(&job, 100, None, Some(quote), Some(funding)).is_err());
        assert!(verify_funding(&job, 100, None, None, Some(funding)).is_err());
        assert!(verify_funding(&job, 100, None, None, Some(moe3_award::IssuedFunding {output_value:100, ..funding})).is_ok());
        assert!(verify_funding(&job, 100, None, None, None).is_ok());
    }

    fn offer(
        authority: &SourceAuthority, genesis: Hash64, reservation: Hash64, parent: Hash64, request: &serde_json::Value,
    ) -> Result<Offer, CliError> {
        try_offer(authority, genesis, reservation, parent, request)?.ok_or_else(|| error("unexpected lock contention"))
    }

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
                    let request = serde_json::json!({"parent":parent,"job":job});
                    let result = try_offer(authority, genesis, job, parent, &request).unwrap();
                    assert!(matches!(result, None | Some(Offer::Published | Offer::Occupied)));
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
    async fn immature_export_consumes_neither_source_grant_even_if_the_producer_is_ready() {
        let dir = tempfile::tempdir().unwrap();
        let grant = SourceAuthority {
            directory: dir.path().to_owned(), expected_producer_peer: None,
            session_max_requests: Some(1), max_requests: 1,
        };
        let [genesis, reservation, parent, claim] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let available = |_| std::future::ready(Ok(true));
        let held = async { Err(CliError::new(crate::exit::NOT_READY, "awaiting maturity")) };
        assert_eq!(review_and_offer(&grant, genesis, reservation, parent, claim, available, held).await.unwrap(), None);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let mature = async { Ok((serde_json::json!({"parent":parent,"claim":claim}), claim)) };
        assert_eq!(review_and_offer(&grant, genesis, reservation, parent, claim, available, mature).await.unwrap(),
                   Some(Offer::Published));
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
    fn resumed_deferred_request_and_exhausted_job_do_not_spend_another_session_slot() {
        let dir = tempfile::tempdir().unwrap();
        let grant = SourceAuthority {
            directory: dir.path().to_owned(), expected_producer_peer: Some("node0".into()),
            session_max_requests: Some(3), max_requests: 1,
        };
        let id = Hash64::from_u64_word;
        let genesis = id(1);
        let first = Moe2AwardReference { claim: id(2), attempt: [3; 32], close: id(4), slot: 1, reservation: id(5) };
        let second = Moe2AwardReference { claim: id(6), slot: 2, reservation: id(7), ..first };
        let request = |parent: Hash64, job| {
            let extra = String::from_utf8(moe3_award::deferred_source_template_request(genesis, job)).unwrap();
            serde_json::json!({"parent":parent,"extraData":extra})
        };
        let session = |index: u16| dir.path().join(format!(".session-{genesis}-{index}.json"));
        let job_slot = |job: Moe2AwardReference| dir.path().join(source_grant_name(genesis, job.reservation, 0));
        // Both reservations survived a restart before the producer file was installed.
        let original = request(id(8), first);
        assert!(install(dir.path(), &session(0), &original).unwrap());
        assert!(install(dir.path(), &job_slot(first), &original).unwrap());
        let publish = |parent, job: Moe2AwardReference| {
            offer(&grant, genesis, job.reservation, parent, &request(parent, job))
        };
        assert_eq!(publish(id(8), first).unwrap(), Offer::Published);
        assert_eq!(publish(id(8), first).unwrap(), Offer::AlreadyPublished);
        let packet: serde_json::Value = serde_json::from_reader(
            File::open(dir.path().join(format!("{}.json", id(8)))).unwrap(),
        ).unwrap();
        assert_eq!(packet, original);
        let extra = packet["extraData"].as_str().unwrap().as_bytes();
        assert_eq!(moe3_award::source_template_reference(genesis, extra).unwrap(), first);
        assert_eq!(publish(id(9), first).unwrap(), Offer::Exhausted);
        assert!(!session(1).exists());
        assert_eq!(publish(id(9), second).unwrap(), Offer::Published);
        assert!(matches_request(File::open(session(1)).unwrap(), &request(id(9), second)).unwrap());
        let damaged = Moe2AwardReference { claim: id(10), slot: 3, reservation: id(11), ..first };
        std::fs::write(job_slot(damaged), b"{").unwrap();
        assert!(publish(id(12), damaged).is_err());
        assert!(!session(2).exists());
        assert!(!dir.path().join(format!("{}.json", id(12))).exists());
    }

    #[tokio::test]
    async fn lock_contention_rechecks_parent_before_reserving_either_grant() {
        let dir = tempfile::tempdir().unwrap();
        let grant = SourceAuthority {
            directory: dir.path().to_owned(), expected_producer_peer: Some("node0".into()),
            session_max_requests: Some(3), max_requests: 3,
        };
        let [genesis, job, parent, claim] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let held = File::open(dir.path()).unwrap();
        // SAFETY: held still owns this descriptor while the other writer retries.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        let checks = std::cell::Cell::new(0);
        let result = review_and_offer(&grant, genesis, job, parent, claim, |after| {
            if after { checks.set(checks.get() + 1); }
            std::future::ready(Ok(checks.get() < 2))
        }, async { Ok((serde_json::json!({"parent":parent,"job":job}), claim)) }).await.unwrap();
        drop(held);
        assert_eq!(result, None);
        assert_eq!(checks.get(), 2);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn inactive_or_paused_producer_preserves_both_grants_through_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let grant = SourceAuthority {
            directory: dir.path().to_owned(), expected_producer_peer: Some("node0".into()),
            session_max_requests: Some(1), max_requests: 1,
        };
        let [genesis, job, parent, claim] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let waiting = "waiting for selected MOE3 source request";
        let attempt = |before: &'static str, after: &'static str| {
            review_and_offer(&grant, genesis, job, parent, claim,
                move |done| std::future::ready(Ok(source_window("holding", if done { after } else { before }))),
                async move {
                    assert_eq!(before, waiting, "held producer reached the template");
                    Ok((serde_json::json!({"parent":parent,"job":job}), claim))
                })
        };
        for reason in ["MOE3 source profile not active", "retention storage budget paused", "local attempt retention unavailable"] {
            assert_eq!(attempt(reason, waiting).await.unwrap(), None);
            assert_eq!(attempt(waiting, reason).await.unwrap(), None);
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        assert_eq!(attempt(waiting, waiting).await.unwrap(), Some(Offer::Published));
        assert_eq!(attempt(waiting, waiting).await.unwrap(), Some(Offer::AlreadyPublished));
        let packet = std::fs::read(dir.path().join(format!("{parent}.json"))).unwrap();
        for key in [source_grant_name(genesis, job, 0), format!(".session-{genesis}-0.json")] {
            assert_eq!(std::fs::read(dir.path().join(key)).unwrap(), packet);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn only_a_pinned_wait_reopens_source_review_and_never_a_signed_send() {
        use std::time::{Duration, Instant};
        let parent = Hash64::from_u64_word(12);
        let now = Instant::now();
        let due = now + Duration::from_secs(5);
        for peer in [None, Some("node0")] {
            for outcome in [None, Some(Offer::Published), Some(Offer::AlreadyPublished), Some(Offer::Occupied), Some(Offer::Exhausted)] {
                let mut retry = SignedRetry::default();
                reconsider_source(&mut retry, peer, parent, outcome, now);
                assert!(!retry.take_due(parent, due));
                assert!(!retry.take_source_due(parent, due - Duration::from_millis(1)));
                assert_eq!(retry.take_source_due(parent, due), peer.is_some() && outcome.is_none());
                assert!(!retry.take_source_due(parent, due));
            }
        }
    }

    #[test]
    fn producer_wait_precedes_parent_reservation() {
        let check = source_window;
        assert!(!check("holding", "G14 BASE cadence: next attempt submission in 1 ms"));
        assert!(!check("disabled", ""));
        assert!(!check("syncing", ""));
        assert!(check("drawing", ""));
        assert!(check("holding", "waiting for selected MOE3 source request"));
        assert!(!check("disabled", "invalid MOE3 source queue"));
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
    fn only_a_selected_unconsumed_release_ends_the_award_wait() {
        let id = Hash64::from_u64_word(1);
        let receipt = Some((id, 20, 100));
        assert_eq!(checked_release(None, id, 30, || unreachable!()).unwrap(), None);
        assert_eq!(checked_release(receipt, id, 20, || Ok(false)).unwrap(), Some((20, 100)));
        assert!(checked_release(receipt, id, 19, || Ok(false)).is_err());
        assert!(checked_release(receipt, Hash64::from_u64_word(2), 20, || Ok(false)).is_err());
        assert!(checked_release(receipt, id, 21, || Ok(true)).is_err());
        assert!(checked_release(receipt, id, 21, || Err(error("invalid Ticket"))).is_err());
    }

    #[test]
    fn signed_award_duplicate_waits_for_the_receipt_without_resending() {
        use crate::exit;
        use std::time::{Duration, Instant};
        let mut retry = SignedRetry::default();
        let tip = Hash64::from_u64_word(9);
        let next = Hash64::from_u64_word(10);
        let now = Instant::now();
        let failure = |code| Err(CliError::new(code, "submission unresolved"));
        reconcile_submission(&mut retry, tip, failure(exit::PAID_SUBMISSION_UNCONFIRMED), now).unwrap();
        assert!(!retry.take_due(next, now + Duration::from_secs(60)));
        assert!(retry.take_due(tip, now + Duration::from_secs(2)));
        reconcile_submission(&mut retry, tip, failure(exit::CONNECTION), now).unwrap();
        reconcile_submission(&mut retry, tip, failure(exit::NOT_READY), now).unwrap();
        assert!(!retry.take_due(tip, now + Duration::from_secs(60)));
        for code in [exit::GENERIC, exit::PAID_WINDOW_EXPIRED] {
            assert_eq!(reconcile_submission(&mut retry, tip, failure(code), now).unwrap_err().code, code);
        }
    }

    #[test]
    fn resumed_award_keeps_original_acceptance_pin_after_source_replacement() {
        let h = Hash64::from_u64_word;
        let make = |source: Hash64, parent: Hash64| serde_json::json!({
            "point":h(8), "result":{"source":h(9),"sourceParent":h(8),
                "firstAwardReview":{"source":source,"parent":parent},"transactions":["a","b","c"]}
        });
        for (source, parent) in [(h(9),h(8)), (h(7),h(8)), (h(3),h(2))] {
            let mut packet = make(source,parent);
            let unchanged = packet["result"].clone();
            assert_eq!(restore_award_review(&mut packet,h(9),h(8)).unwrap(), source);
            assert_eq!(packet["point"], serde_json::json!(parent));
            assert_eq!(packet["result"], unchanged);
        }
        for (source,parent) in [(h(9),h(7)), (h(3),h(3)), (Hash64::default(),h(8)), (h(3),Hash64::default())] {
            assert!(restore_award_review(&mut make(source,parent),h(9),h(8)).is_err());
        }
        assert!(restore_award_review(&mut make(h(3),h(2)),h(10),h(8)).is_err());
    }

    #[test]
    fn saved_award_retains_producer_across_reconnect_and_reads_old_packets() {
        let mut packet = serde_json::json!({
            "genesis": Hash64::from_u64_word(1), "pinned_block": Hash64::from_u64_word(2),
            "source_parent": Hash64::from_u64_word(3), "transactions": []
        });
        let old: SignedStage = serde_json::from_value(packet.clone()).unwrap();
        assert!(old.expected_producer_peer.is_none());
        assert!(check_saved_peer(&old, None).is_ok());
        assert!(check_saved_peer(&old, Some("node0")).is_err());
        assert_eq!(serde_json::to_value(old).unwrap(), packet);
        packet["expected_producer_peer"] = "node0".into();
        let pinned: SignedStage = serde_json::from_value(packet.clone()).unwrap();
        assert_eq!(pinned.expected_producer_peer.as_deref(), Some("node0"));
        assert!(check_saved_peer(&pinned, Some("node0")).is_ok());
        assert!(check_saved_peer(&pinned, Some("node2")).is_err());
        assert!(check_saved_peer(&pinned, None).is_err());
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
