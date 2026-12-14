//! The selected G14 seat follows one common assignment using its local model and fee authority.
use super::{
    SignedStage, worker_sink, read_with_transport_retry, check_paid_profile, contains_signed_group, error, qf1_source_body, save, selected_carriage, submit_selected_claim,
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::{PalwChainStateV2, Qf1CourtOutcome},
    palw_tb1::rebootstrap::RecoveryPurpose,
    tx::Transaction,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_cli::paid_hex64::{AssignmentClaimAuthorization, FinalNotReady};
use std::{fs::File, path::Path, time::Duration};

/// Short-freeze profiles retain a direct round-to-close index. Other common
/// schedules still bind EXEC to one exact blue score on the selected branch.
pub(super) async fn exec_close(
    node: &wallet::NodeView,
    state: &PalwChainStateV2,
    assignment: Hash64,
    cached: Option<Hash64>,
) -> Result<Option<Hash64>, CliError> {
    let point = state.last_point().ok_or_else(|| error("missing selected claim state"))?;
    let Some(ready) = state.tb1_common_joint_ready(assignment).map_err(error)? else { return Ok(None) };
    let belongs =
        |block| state.tb1_exec_close_receipt(block).is_some_and(|receipt| receipt.preparation_for(block) == Some(ready.block));
    let epoch = state
        .tb1_common_prepared_epoch(ready.block)
        .map_err(error)?
        .filter(|epoch| epoch.assignment == assignment)
        .ok_or_else(|| error("G14 assignment differs from PREPARED"))?;
    if epoch.requires_short_freeze(&node.params).map_err(error)? {
        let round = epoch.round_ref(RecoveryPurpose::Exec);
        return selected_short_close(
            state.tb1_short_freeze(round).map_err(error)?,
            point.daa_score,
            epoch.plan.rounds[RecoveryPurpose::Exec.ordinal() as usize].deadline_exclusive_daa,
            |block| state.tb1_exec_close_receipt(block)
                .filter(|receipt| receipt.preparation_for(block) == Some(ready.block))
                .map(|receipt| Hash64::from_bytes(receipt.freeze_id)),
        );
    }
    if let Some(block) = cached.filter(|block| belongs(*block)) {
        return Ok(Some(block));
    }
    let pair = state
        .tb1_prepared_mining_pair(ready.block, point.block)
        .map_err(error)?
        .ok_or_else(|| error("missing qualified mining pair for G14"))?;
    let target = pair.exec().close_blue_score;
    if point.blue_score < target {
        return Ok(None);
    }
    let mut block = point.block;
    let mut last_blue = None;
    loop {
        let rpc = read_with_transport_retry(|| node.client.get_block(block, false)).await.map_err(error)?;
        let verbose = rpc.verbose_data.ok_or_else(|| error("missing selected close ancestry"))?;
        let blue = rpc.header.blue_score;
        if verbose.hash != block || !verbose.is_chain_block || rpc.header.hash != block || last_blue.is_some_and(|prior| blue >= prior)
        {
            return Err(error("G14 close ancestry changed during discovery"));
        }
        if blue <= target {
            if blue == target && state.tb1_exec_close_receipt(block).is_none() {
                use kaspa_consensus_core::palw_tb1::exec_close_carrier::{carrier_transaction, ExecCloseCarrierError};
                let body = qf1_source_body(node, state, block).await?;
                if !matches!(carrier_transaction(&body.transactions), Err(ExecCloseCarrierError::Missing)) {
                    return Err(error("selected EXEC close carrier and receipt cannot be reconciled"));
                }
            }
            if blue != target || state.tb1_exec_close_receipt(block).is_none() {
                return Err(CliError::new(crate::exit::PAID_WINDOW_EXPIRED, format!("selected branch passed EXEC close blue {target} without this registration")));
            }
            if !belongs(block) { return Err(error("selected EXEC close belongs to another preparation")); }
            return Ok(Some(block));
        }
        last_blue = Some(blue);
        block = verbose.selected_parent_hash;
    }
}

fn selected_short_close(
    record: Option<[Hash64; 3]>,
    daa: u64,
    deadline_exclusive: u64,
    freeze_for_close: impl FnOnce(Hash64) -> Option<Hash64>,
) -> Result<Option<Hash64>, CliError> {
    match record {
        Some([publication, close, freeze]) if publication != close && freeze_for_close(close) == Some(freeze) => Ok(Some(close)),
        Some(_) => Err(error("EXEC freeze differs from its selected close")),
        None if daa < deadline_exclusive => Ok(None),
        None => Err(CliError::new(crate::exit::PAID_WINDOW_EXPIRED, format!("EXEC publication deadline {deadline_exclusive} passed without a selected short freeze"))),
    }
}

/// Only a verified body at the exact PREPARED blue can establish absence.
/// A skipped blue, incomplete RPC page or any retained PANEL row is inconclusive.
fn missing_panel_carrier<'a>(
    target: u64, committed_blue: u64, body_blue: u64, retained: bool,
    mut payloads: impl Iterator<Item = &'a [u8]>,
) -> bool {
    use kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG;
    committed_blue > target && body_blue == target && !retained
        && !payloads.any(|payload| payload.starts_with(PANEL_CLOSE_TAG))
}

/// Diagnostic only. Unavailable history must leave the original watch intact.
/// Search the selected segment from the Original through the committed parent,
/// never the uncommitted head. Require the same sink again before reporting.
async fn missing_panel_close(
    node: &wallet::NodeView, state: &PalwChainStateV2, parent: Hash64, close: Hash64,
    claim: Hash64, original: Hash64, slot: u64,
) -> Option<(Hash64, u64)> {
    let point = state.last_point().filter(|p| p.block == parent)?;
    let receipt = state.tb1_exec_close_receipt(close)?;
    let pair = state.tb1_prepared_mining_pair(receipt.preparation, parent).ok()??;
    let target = pair.panel().close_blue_score;
    if point.blue_score <= target || !state.qf1_panel_intake_slot_matches(close, slot, claim, original)
        || state.qf1_court_outcome(claim) != Some(Qf1CourtOutcome::Pending) || state.qf1_panel_material_pending(claim)
        || state.qf1_panel_draw(claim).is_some() || state.qf1_panel_approval_block(claim).is_some()
        || state.qf1_post_final_subject(claim).is_some() || state.moe3_award_receipt(claim).is_some()
        || state.qf1_expired_award(claim).is_some() || state.tb1_certificate_pair(close).is_some()
    {
        return None;
    }
    let epoch = state.tb1_common_prepared_epoch(receipt.preparation).ok()??;
    if state.tb1_short_freeze(epoch.round_ref(RecoveryPurpose::Panel)).ok()?.is_some() {
        return None;
    }
    let path = node.client.get_virtual_chain_from_block(original, false, None).await.ok()?;
    if !path.removed_chain_block_hashes.is_empty() { return None; }
    let end = path.added_chain_block_hashes.iter().position(|hash| *hash == parent)?;
    let mut segment = &path.added_chain_block_hashes[..end];
    let mut predecessor = original;
    while !segment.is_empty() {
        let mid = segment.len() / 2;
        let block = segment[mid];
        let rpc = node.client.get_block(block, false).await.ok()?;
        let verbose = rpc.verbose_data?;
        let header = kaspa_consensus_core::header::Header::try_from(&rpc.header).ok()?;
        let previous = if mid == 0 { predecessor } else { segment[mid - 1] };
        if !verbose.is_chain_block || verbose.hash != block || rpc.header.hash != block
            || verbose.selected_parent_hash != previous || !header.direct_parents().contains(&previous)
            || kaspa_consensus_core::hashing::header::hash(&header) != block {
            return None;
        }
        match header.blue_score.cmp(&target) {
            std::cmp::Ordering::Less => {
                predecessor = block;
                segment = &segment[mid + 1..];
            }
            std::cmp::Ordering::Greater => segment = &segment[..mid],
            std::cmp::Ordering::Equal => {
                let retained = state.tb1_panel_close(block).is_some() || state.tb1_panel_certificate(block).is_some()
                    || state.tb1_panel_draw_inputs(block).is_some();
                let body = qf1_source_body(node, state, block).await.ok()?;
                kaspa_consensus_core::palw_tb1::verify_accepted_body(&body, block).ok()?;
                if !body.transactions.first()?.is_coinbase() { return None; }
                return missing_panel_carrier(target, point.blue_score, body.header.blue_score, retained,
                    body.transactions.iter().map(|tx| tx.payload.as_slice())).then_some((block, target));
            }
        }
    }
    None
}

pub(super) async fn reconnect_follower(ctx: &Ctx, previous: &wallet::NodeView) -> Result<wallet::NodeView, CliError> {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let candidate = match wallet::connect(ctx).await {
            Ok(candidate) => candidate,
            Err(e) if e.code == crate::exit::CONNECTION => continue,
            Err(e) => return Err(e),
        };
        if candidate.params.genesis.hash != previous.params.genesis.hash
            || candidate.params.consensus_params_id() != previous.params.consensus_params_id()
            || candidate.params.consensus_schedule_id() != previous.params.consensus_schedule_id() {
            return Err(error("reconnected claim worker profile differs from its original authorization"));
        }
        match candidate.client.get_server_info().await {
            Ok(info) if !info.is_synced => continue,
            Err(e) if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&e) => continue,
            Err(e) => return Err(error(e)),
            Ok(_) => (),
        }
        check_paid_profile(&candidate).await?;
        return Ok(candidate);
    }
}

pub(crate) async fn follow(ctx: &Ctx, selector: super::assignment::Assignment, request: &Path, output: &Path, until: u64) -> CliResult {
    let auth = AssignmentClaimAuthorization::load(request).map_err(error)?;
    let slot = auth.slot;
    let mut saved: Option<SignedStage> = match File::open(output) {
        Ok(file) => Some(serde_json::from_reader(file).map_err(error)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(error(e)),
    };
    let mut node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    let chain = palw_network_domain_v2_for(node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash)).as_bytes();
    let mut cached_close = None;
    let mut court_handoff = None;
    let mut inspected_duty = None;
    let mut last_tip = None;
    loop {
        let tip = match worker_sink(&node).await {
            Ok(tip) => tip,
            Err(e) if e.code == crate::exit::CONNECTION => {
                // The previous client exhausted its read retries. Authenticate a fresh
                // connection before examining the saved packet or acting on a new tip.
                node = reconnect_follower(ctx, &node).await?;
                court_handoff = None;
                last_tip = None;
                cached_close = None;
                inspected_duty = None;
                continue;
            }
            Err(e) => return Err(e),
        };
        if last_tip == Some(tip) {
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        let (view, head) = selected_carriage(&node, tip).await?;
        last_tip = Some(tip);
        if head.daa_score >= until {
            return Err(error("assignment watch reached its DAA limit"));
        }
        let Some(assignment) = selector.resolve(&view.state, node.params.genesis.hash, output)? else {
            cached_close = None;
            continue;
        };
        cached_close = match exec_close(&node, &view.state, assignment, cached_close).await {
            Ok(close) => close,
            Err(e) if e.code == crate::exit::PAID_WINDOW_EXPIRED && saved.is_none() => {
                if worker_sink(&node).await? != tip { continue; }
                println!("{}", serde_json::json!({"outcome":"assignment_closed_without_exec","assignment":assignment,
                    "slot":slot,"sink":tip,"stateAt":view.parent,"headerDaa":head.daa_score,"headerBlue":head.blue_score,
                    "reason":e.msg,"nextAction":"end_assignment_watch"}));
                return Ok(());
            }
            Err(e) => {
                if worker_sink(&node).await? != tip {
                    let anchor = read_with_transport_retry(|| node.client.get_block(tip, false)).await.map_err(error)?;
                    if anchor.header.hash == tip && anchor.verbose_data.is_some_and(|v| v.hash == tip && !v.is_chain_block) {
                        cached_close = None;
                        continue;
                    }
                }
                return Err(e);
            }
        };
        let Some(close) = cached_close else { continue };
        let Some((claim, intake)) = view.state.qf1_original_for_slot(close, slot).map_err(error)? else {
            // Both terminal observations use the committed parent. Its child may
            // already contain a certificate that has not reached this view yet.
            let point = view.state.last_point().ok_or_else(|| error("missing committed intake point"))?;
            let receipt = view.state.tb1_exec_close_receipt(close).ok_or_else(|| error("missing selected EXEC close"))?;
            let schedule = view.state.tb1_prepared_mining_pair(receipt.preparation, point.block).map_err(error)?
                .ok_or_else(|| error("missing Original intake schedule"))?;
            let certified = match view.state.read_certified_exec(view.parent, close) {
                Ok(_) => true,
                Err(kaspa_consensus_core::palw_state_v2::CertifiedExecReadError::MissingCertificate { .. }) => false,
                Err(cause) => return Err(error(cause)),
            };
            if super::exec_publication_expired(point.daa_score, schedule.exec().deadline_exclusive_daa, certified)
            {
                if worker_sink(&node).await? != tip { continue; }
                if saved.is_some() {
                    return Err(error("saved claim stage lost its selected EXEC certificate"));
                }
                println!("{}", serde_json::json!({"outcome":"assignment_closed_without_exec_certificate",
                    "assignment":assignment,"execClose":close,"slot":slot,"stateAt":point.block,"stateDaa":point.daa_score,
                    "deadlineExclusive":schedule.exec().deadline_exclusive_daa,"sink":tip,"stateRoot":view.committed_root}));
                return Ok(());
            }
            if point.blue_score >= schedule.panel().close_blue_score
                && view.state.qf1_panel_intake(close, point.block).is_some()
            {
                if worker_sink(&node).await? != tip { continue; }
                if saved.is_some() {
                    return Err(error("signed claim stage lost its selected Original after intake closed"));
                }
                println!("{}", serde_json::json!({"outcome":"intake_closed_without_selected_original",
                    "assignment":assignment,"execClose":close,"slot":slot,"panelCloseBlue":schedule.panel().close_blue_score,
                    "sink":tip,"stateRoot":view.committed_root}));
                return Ok(());
            }
            continue;
        };
        if auth.award && let Some((reservation, expires_at, released)) = view.state.qf1_expired_award(claim) {
            let body = qf1_source_body(&node, &view.state, intake.original_block).await?;
            let job = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|why| error(why.reason()))?;
            if (job.claim, job.close, job.slot, job.reservation) != (claim, close, slot, reservation)
                || view.parent_daa < expires_at || view.state.moe3_award_receipt(claim).is_some()
                || view.state.moe3_consumed_slot(reservation).map_err(error)?.is_some() {
                return Err(error("unawarded expiry receipt differs from the registered job or its Ticket"));
            }
            if worker_sink(&node).await? != tip { continue; }
            println!("{}", serde_json::json!({"outcome":"unawarded_reservation_released","claim":claim,
                "execClose":close,"slot":slot,"reservation":reservation,"expiresAt":expires_at,"released":released,
                "sink":tip,"stateAt":view.parent,"stateDaa":view.parent_daa,"stateRoot":view.committed_root}));
            return Ok(());
        }
        let outcome = view.state.qf1_court_outcome(claim);
        let terminal = match outcome {
            Some(Qf1CourtOutcome::Refuted) => Some("claim_refuted"),
            Some(Qf1CourtOutcome::Unverified) => Some("claim_unverified"),
            _ => None,
        };
        // An award or Final already selected has its own receipt checks below.
        // Otherwise a closed Court ends only this grant, including for builders
        // which would wait indefinitely for an impossible Final.
        if let Some(reason) = terminal
            && (auth.actor.is_some() || (saved.is_none() && view.state.qf1_post_final_subject(claim).is_none()
                && view.state.moe3_award_receipt(claim).is_none()))
        {
            let receipt = view.state.qf1_first_refutation(claim);
            if worker_sink(&node).await? != tip { continue; }
            println!("{}", serde_json::json!({"outcome":reason,"claim":claim,"originalBlock":intake.original_block,
                "decisionBlock":receipt.map(|r| r.decision),"sink":tip,"stateAt":view.parent,"stateRoot":view.committed_root}));
            return Ok(());
        }
        let Some(draw) = view.state.qf1_bound_panel_draw(chain, claim, view.parent) else {
            if saved.is_none() && court_handoff.is_none() && inspected_duty.is_none()
                && let Some((block, blue)) = missing_panel_close(
                    &node, &view.state, view.parent, close, claim, intake.original_block, slot,
                ).await
                && worker_sink(&node).await.ok() == Some(tip) && matches!(output.try_exists(), Ok(false))
            {
                println!("{}", serde_json::json!({"outcome":"assignment_closed_without_panel_close",
                    "assignment":assignment,"claim":claim,"originalBlock":intake.original_block,
                    "execClose":close,"slot":slot,"panelBlue":blue,"selectedBlock":block,
                    "sink":tip,"stateAt":view.parent,"stateDaa":view.parent_daa,"stateRoot":view.committed_root,
                    "intakeDeadline":intake.deadline,"nextAction":"end_assignment_watch"}));
                return Ok(());
            }
            if head.daa_score >= intake.deadline {
                if worker_sink(&node).await? != tip {
                    continue;
                }
                return Err(error(format!("no selected G14 duty for claim {claim} at or after intake deadline {}", intake.deadline)));
            }
            continue;
        };
        if draw.original_block != intake.original_block
            || draw.deadline != intake.deadline
            || draw.selected.len() != 1
            || view.state.tb1_certificate_pair_for_duty(close, &draw).is_none()
        {
            return Err(error("G14 draw differs from certified intake"));
        }
        if auth.award {
            if super::selected_award::follow_tip(
                ctx,
                &node,
                &view,
                &head,
                &auth,
                claim,
                close,
                intake.original_block,
                output,
                &mut saved,
            )
            .await?
            {
                return Ok(());
            }
            continue;
        }
        let Some(actor) = auth.actor else {
            if follow_final(ctx, &node, &view, &head, &auth, claim, close, intake.original_block, &draw, output, &mut saved).await? {
                return Ok(());
            }
            continue;
        };
        if draw.selected != [actor] {
            // A branch switch can replace the draw while approval is still open.
            // Keep the candidate's original local authorization available.
            let point = view.state.last_point().ok_or_else(|| error("missing selected G14 state point"))?;
            let end = view.state.qf1_hard_end(claim).ok_or_else(|| error("missing G14 approval horizon"))?.min(draw.deadline);
            if point.daa_score < end && view.state.qf1_panel_approval_block(claim).is_none() {
                continue;
            }
            if worker_sink(&node).await? != tip {
                continue;
            }
            println!(
                "{}",
                serde_json::json!({"outcome":"seat_not_selected","assignment":assignment,"claim":claim,"actor":actor,"sink":tip})
            );
            return Ok(());
        }
        let duty = (claim, intake.original_block, draw.duty);
        if saved.is_none() && inspected_duty != Some(duty) {
            if auth.retained_court_handoff(claim, intake.original_block, &draw.duty).map_err(error)?.is_some() {
                court_handoff = Some(duty);
            }
            inspected_duty = Some(duty);
        }
        if court_handoff == Some(duty) {
            let end = view.state.qf1_hard_end(claim).unwrap_or(draw.deadline);
            if head.daa_score >= end {
                return Err(error("G14 Court handoff reached its adjudication deadline without a selected refutation"));
            }
            continue;
        }
        let approval = view.state.qf1_panel_approval_block(claim);
        if approval.is_none() {
            let end = view.state.qf1_hard_end(claim).ok_or_else(|| error("missing G14 approval horizon"))?.min(draw.deadline);
            let body = qf1_source_body(&node, &view.state, tip).await?;
            if view.state.qf1_panel_reply_for_candidate(chain, claim, view.parent, &body).is_some() {
                continue;
            }
            if head.daa_score >= end || view.state.qf1_court_outcome(claim) != Some(Qf1CourtOutcome::Pending) {
                return Err(error("G14 duty is closed without an approval receipt"));
            }
            if saved.is_none() {
                let packet = match auth.prepare(&node.client, &node.params, &view.state, &head, close, intake.original_block).await {
                    Ok(packet) => packet,
                    Err(e) if e.is::<misaka_cli::paid_hex64::CandidateTipChanged>() => continue,
                    Err(e) if e.is::<misaka_cli::paid_hex64::ModelFetchPending>() => {
                        eprintln!("{e}");
                        // The local model fetch can finish while the selected tip is unchanged.
                        last_tip = None;
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        continue;
                    }
                    Err(e) if e.is::<misaka_cli::paid_hex64::CourtHandoff>() => {
                        let filing = e.downcast::<misaka_cli::paid_hex64::CourtHandoff>().map_err(error)?;
                        if (filing.claim, filing.original) != (claim, intake.original_block) {
                            return Err(error("G14 Court handoff differs from selected Original"));
                        }
                        court_handoff = Some(duty);
                        let outcome = if filing.terminal_request { "terminal_material_requested_locally" } else { "court_filing_prepared" };
                        println!("{}", serde_json::json!({"outcome":outcome,"claim":claim,
                            "originalBlock":intake.original_block,"handoff":filing.path}));
                        continue;
                    }
                    Err(e) => return Err(error(e)),
                };
                save(output, tip, &node.params, &packet)?;
                saved = Some(serde_json::from_reader(File::open(output).map_err(error)?).map_err(error)?);
            }
        }
        if let Some(stage) = &saved {
            let terms = stage.g14_approval.ok_or_else(|| error("saved packet lacks G14 approval terms"))?;
            let native =
                stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
            let job = Moe2AwardReference::from_transactions(&native).map_err(|why| error(why.reason()))?;
            if stage.genesis != node.params.genesis.hash
                || terms.claim != claim
                || (job.claim, job.close, job.slot) != (claim, close, slot)
                || !(2..=3).contains(&native.len())
            {
                return Err(error("saved G14 packet differs from selected duty"));
            }
            terms.check_group(&native[..2]).map_err(error)?;
            if let Some(block) = approval {
                let body = qf1_source_body(&node, &view.state, block).await?;
                if !contains_signed_group(&body.transactions, &native) {
                    return Err(error("selected approval differs from saved G14 packet"));
                }
            } else {
                if view.state.gc2_conditional_g14_id(claim).map_err(error)?.is_some()
                    && !super::claim_service_ready(&node, &head, "g14", claim).await? {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    last_tip = None;
                    continue;
                }
                if let Err(e) = submit_selected_claim(ctx, stage, tip, view.parent).await {
                    if worker_sink(&node).await? != tip {
                        continue;
                    }
                    return Err(e);
                }
                continue;
            }
        }
        if worker_sink(&node).await? != tip {
            continue;
        }
        println!(
            "{}",
            serde_json::json!({"outcome":"g14_approved","assignment":assignment,"claim":claim,"actor":actor,
            "originalBlock":intake.original_block,"approvalBlock":approval,"sink":tip,"stateRoot":view.committed_root})
        );
        return Ok(());
    }
}

async fn follow_final(
    ctx: &Ctx,
    node: &wallet::NodeView,
    view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    head: &kaspa_rpc_core::RpcHeader,
    auth: &AssignmentClaimAuthorization,
    claim: Hash64,
    close: Hash64,
    original: Hash64,
    draw: &kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelReplayDuty,
    output: &Path,
    saved: &mut Option<SignedStage>,
) -> Result<bool, CliError> {
    let state = &view.state;
    let approval = state.qf1_panel_approval_block(claim);
    let mut marker = state.qf1_post_final_subject(claim);
    if let Some(stage) = saved.as_ref() {
        let terms = stage.public_final.ok_or_else(|| error("saved packet lacks public Final terms"))?;
        let group = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        terms.check_group(&group).map_err(error)?;
        let job = Moe2AwardReference::from_transactions(&group).map_err(|why| error(why.reason()))?;
        if stage.genesis != node.params.genesis.hash
            || terms.claim != claim
            || (job.claim, job.close, job.slot) != (claim, close, auth.slot)
            || marker.is_some_and(|id| id != terms.marker)
        {
            return Err(error("saved Final differs from selected Original"));
        }
        marker = Some(terms.marker);
    }
    if let Some((id, receipt)) = marker.and_then(|id| state.fow1_public_final_receipt(&id.as_bytes()).map(|row| (id, row))) {
        if receipt.claim != claim
            || Some(receipt.approval) != approval
            || receipt.duty != draw.duty
            || draw.selected.as_slice() != [receipt.actor]
            || state.qf1_original_producer(claim, original) != Some(receipt.miner)
        {
            return Err(error("Final receipt differs from the selected approval or producer"));
        }
        if worker_sink(node).await? != head.hash {
            return Ok(false);
        }
        println!(
            "{}",
            serde_json::json!({"outcome":"public_final","claim":claim,"originalBlock":original,
            "approvalBlock":receipt.approval,"finalMarker":id,"finalDaa":receipt.final_daa,"sink":head.hash,"stateRoot":view.committed_root})
        );
        return Ok(true);
    }
    if matches!(state.qf1_court_outcome(claim), Some(Qf1CourtOutcome::Refuted | Qf1CourtOutcome::Unverified)) {
        return Err(error("selected Court outcome prevents Final"));
    }
    if approval.is_none() {
        return Ok(false);
    }
    if saved.is_none() {
        let packet = match auth.prepare(&node.client, &node.params, state, head, close, original).await {
            Ok(packet) => packet,
            Err(e) if e.is::<FinalNotReady>() || e.is::<misaka_cli::paid_hex64::CandidateTipChanged>() => return Ok(false),
            Err(e) => return Err(error(e)),
        };
        save(output, head.hash, &node.params, &packet)?;
        *saved = Some(serde_json::from_reader(File::open(output).map_err(error)?).map_err(error)?);
    }
    let stage = saved.as_ref().ok_or_else(|| error("missing signed Final"))?;
    let terms = stage.public_final.ok_or_else(|| error("missing Final terms"))?;
    let group = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let tip = qf1_source_body(node, state, head.hash).await?;
    if contains_signed_group(&tip.transactions, &group) {
        return Ok(false);
    }
    if head.daa_score >= terms.deadline_exclusive {
        return Err(error("signed Final reservation expired"));
    }
    if let Err(e) = submit_selected_claim(ctx, stage, head.hash, view.parent).await {
        if worker_sink(node).await? == head.hash {
            return Err(e);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod short_close_tests {
    use super::*;

    #[test]
    fn missing_panel_requires_exact_body_and_later_committed_parent() {
        let absent = || [b"coinbase".as_slice(), b"ordinary".as_slice()].into_iter();
        assert!(!missing_panel_carrier(90, 89, 90, false, absent()));
        assert!(!missing_panel_carrier(90, 90, 90, false, absent()));
        assert!(!missing_panel_carrier(90, 91, 89, false, absent()));
        assert!(!missing_panel_carrier(90, 92, 91, false, absent()));
        assert!(missing_panel_carrier(90, 91, 90, false, absent()));
        assert!(!missing_panel_carrier(90, 91, 90, true, absent()));
    }

    #[test]
    fn even_an_unresolved_panel_carrier_prevents_early_exit() {
        use kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG;
        let tagged = [PANEL_CLOSE_TAG.as_slice(), &[0; 64]].concat();
        for payload in [PANEL_CLOSE_TAG.as_slice(), tagged.as_slice()] {
            assert!(!missing_panel_carrier(90, 91, 90, false, [b"coinbase".as_slice(), payload].into_iter()));
        }
    }

    #[test]
    fn waits_for_selected_freeze_until_original_deadline_and_recovers_after_it() {
        let id = Hash64::from_u64_word;
        let absent = |_| panic!("an absent freeze has no close to read");
        assert!(selected_short_close(None, 19, 20, absent).unwrap().is_none());
        assert_eq!(selected_short_close(None, 20, 20, absent).unwrap_err().code, crate::exit::PAID_WINDOW_EXPIRED);
        let record = Some([id(3), id(2), id(1)]);
        let receipt = |close| (close == id(2)).then_some(id(1));
        assert_eq!(selected_short_close(record, 21, 20, receipt).unwrap(), Some(id(2)));
        assert!(selected_short_close(record, 19, 20, |_| None).is_err());
        assert!(selected_short_close(record, 19, 20, |_| Some(id(4))).is_err());
        assert!(selected_short_close(Some([id(2), id(2), id(1)]), 19, 20, receipt).is_err());
    }
}
