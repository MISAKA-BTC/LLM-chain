//! The selected G14 seat follows one common assignment using its local model and fee authority.
use super::{
    SignedStage, worker_sink, read_with_transport_retry, check_paid_profile, contains_signed_group, error, qf1_source_body, save, selected_carriage,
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
use misaka_cli::paid_hex64::{ApprovalClockWait, AssignmentClaimAuthorization, FinalNotReady, worker_timing::WorkerTiming};
use std::{path::Path, time::Duration};

mod dispatch;
mod receipt;
pub(super) mod original;
mod watch;
pub(super) use dispatch::{Dispatch, OriginalAttempt};
pub(super) use watch::Review;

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

/// Only a wait that ended before assignment resolution may be reopened by
/// a local pin. All later stages keep their existing per-tip suppression.
fn revisit_after_pin(waiting: bool, pending: impl FnOnce() -> Result<bool, CliError>) -> Result<bool, CliError> {
    Ok(waiting && !pending()?)
}

// G14, Final and Award reconcile a signed group through the selected
// receipt. Reopen the complete review, never the send alone.
#[derive(Default)]
pub(super) struct SignedRetry {
    tip: Option<Hash64>,
    attempts: usize,
    submitted: Option<Hash64>,
    due: Option<std::time::Instant>,
    // Unsigned, parent-specific source offers do not use the signed retry budget.
    source_due: Option<(Hash64, std::time::Instant)>,
}

impl SignedRetry {
    // Reopening an observation is not a grant to dispatch. Only a new
    // selected tip or a due transport retry can re-enter submission.
    pub(super) fn begin_submission(&mut self, tip: Hash64) -> bool {
        if self.submitted == Some(tip) {
            return false;
        }
        self.submitted = Some(tip);
        self.due = None;
        true
    }

    pub(super) fn await_source(&mut self, tip: Hash64, now: std::time::Instant) {
        self.source_due = Some((tip, now + Duration::from_secs(5)));
    }

    pub(super) fn take_source_due(&mut self, tip: Hash64, now: std::time::Instant) -> bool {
        self.source_due.take_if(|(parent, due)| *parent == tip && now >= *due).is_some()
    }

    pub(super) fn await_selected(&mut self, tip: Hash64, code: i32, now: std::time::Instant) -> bool {
        // A consensus duplicate can precede a committed receipt. Pending
        // Court review has the same disposition. Only a new tip can resolve
        // either case, even if a previous transport retry was scheduled.
        if code == crate::exit::NOT_READY {
            self.due = None;
            return true;
        }
        if !matches!(code, crate::exit::PAID_SUBMISSION_UNCONFIRMED | crate::exit::CONNECTION) {
            return false;
        }
        if self.tip != Some(tip) {
            self.tip = Some(tip);
            self.attempts = 0;
        }
        // After the bounded same-tip budget, keep watching for a new branch
        // or child. Never manufacture another signature or extend the grant.
        self.due = dispatch::DELAYS.get(self.attempts).map(|&s| now + Duration::from_secs(s));
        self.attempts = self.attempts.saturating_add(1);
        true
    }

    pub(super) fn take_due(&mut self, tip: Hash64, now: std::time::Instant) -> bool {
        if self.due.take_if(|due| self.tip == Some(tip) && now >= *due).is_none() {
            return false;
        }
        self.submitted = None;
        true
    }
}

pub(crate) async fn follow(ctx: &Ctx, selector: super::miner_series::follower::Selector,
    auth: AssignmentClaimAuthorization, output: &Path, until: u64) -> CliResult {
    let slot = auth.slot;
    let mut dispatch = Dispatch::open(output, until)?;
    let mut saved = dispatch.load(None)?;
    let mut last_review: Option<Review> = None;
    let mut last_sample = std::time::Instant::now();
    let mut node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    let chain = palw_network_domain_v2_for(node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash)).as_bytes();
    let mut cached_close = None;
    let mut court_handoff = None;
    let mut inspected_duty = None;
    let mut last_tip = None;
    let mut waiting_for_pin = false;
    let mut retry = SignedRetry::default();
    let mut replay_started = None;
    let mut replay_timing = None;
    let mut final_timing = None;
    let mut replay_attempted = saved.is_some();
    let mut final_attempted = saved.is_some();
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
                replay_started = None;
                replay_timing = None;
                final_timing = None;
                replay_attempted = true;
                final_attempted = true;
                continue;
            }
            Err(e) => return Err(e),
        };
        if last_tip == Some(tip) {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if revisit_after_pin(waiting_for_pin, || selector.waiting_for_miner(node.params.genesis.hash))?
                || retry.take_source_due(tip, std::time::Instant::now())
                || (saved.is_some() && retry.take_due(tip, std::time::Instant::now()))
            {
                last_tip = None;
                continue;
            }
            if last_sample.elapsed() < Duration::from_secs(2)
                && last_review.as_ref().is_some_and(|previous| node.client.same_read_session(&previous.session)) {
                continue;
            }
        }
        let next = match Review::open(&node, tip).await {
            Ok(Some(next)) => next,
            Ok(None) => {
                last_tip = None;
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            Err(e) if e.code == crate::exit::CONNECTION => {
                node = reconnect_follower(ctx, &node).await?;
                last_tip = None;
                continue;
            }
            Err(e) => return Err(e),
        };
        last_sample = std::time::Instant::now();
        if let Some(previous) = &last_review {
            let changed = previous.changed(&node, &next);
            if !changed && last_tip == Some(tip) { continue; }
            if changed {
                check_paid_profile(&node).await?;
                saved = dispatch.load(saved.as_ref())?;
                cached_close = None;
                court_handoff = None;
                inspected_duty = None;
                replay_started = None;
                replay_timing = None;
                final_timing = None;
                replay_attempted = true;
                final_attempted = true;
            }
        }
        let review = last_review.insert(next);
        let retained = saved.as_ref().map(|s| watch::Retained::load(s, node.params.genesis.hash, &auth)).transpose()?;
        let (view, head) = match selected_carriage(&node, tip).await {
            Ok(carriage) => carriage,
            Err(e) => {
                if !review.current(&node).await? { last_tip = None; continue; }
                return Err(e);
            }
        };
        if !node.client.same_read_session(&review.session) { last_tip = None; continue; }
        if !review.matches_header(&head) {
            return Err(error("claim review publication differs from its selected header"));
        }
        last_tip = Some(tip);
        // Preserve the original watch bound even on the first restart of a
        // legacy packet. Binding this identity does not grant a dispatch.
        let until = match saved.as_ref() {
            Some(stage) => dispatch.resume(&node, stage, tip)?,
            None => until,
        };
        let mode = receipt::mode(head.daa_score, until, retained.is_some());
        if mode != receipt::Mode::Follow {
            // The stop height bounds actions. A worker that lost its reply
            // may still read an already committed result of this exact job.
            let result = match (mode, retained, saved.as_ref()) {
                (receipt::Mode::ReceiptOnly, Some(packet), Some(stage)) => receipt::recover(
                    &node, &selector, &view, &head, chain, output, packet.job, stage, auth.actor,
                ).await,
                _ => Ok(None),
            };
            if !review.current(&node).await? { last_tip = None; continue; }
            if let Some(stage) = saved.as_ref() { dispatch.recheck(stage)?; }
            let Some(mut report) = result? else {
                return Err(error("assignment watch reached its DAA limit without a matching selected receipt"));
            };
            if let Some(packet) = retained {
                report["execClose"] = serde_json::json!(packet.job.close);
                report["slot"] = serde_json::json!(packet.job.slot);
                report["reservation"] = serde_json::json!(packet.job.reservation);
            }
            report["watchUntilDaa"] = serde_json::json!(until.to_string());
            report["receiptOnly"] = serde_json::json!(true);
            report["stateAt"] = serde_json::json!(view.parent);
            report["stateDaa"] = serde_json::json!(view.parent_daa.to_string());
            report["importEpoch"] = serde_json::json!(review.publication.import_epoch().map(|v| v.to_string()));
            report["virtualGeneration"] = serde_json::json!(review.publication.virtual_generation().map(|v| v.to_string()));
            println!("{report}");
            return Ok(());
        }
        waiting_for_pin = selector.waiting_for_miner(node.params.genesis.hash)?;
        if waiting_for_pin {
            if let Some(packet) = retained && review.current(&node).await? {
                packet.wait("miner-pin-pending", review, until, &view);
            }
            cached_close = None;
            continue;
        }
        let Some(assignment) = selector.resolve(&view.state, node.params.genesis.hash, output)? else {
            if let Some(packet) = retained && review.current(&node).await? {
                packet.wait("assignment-detached", review, until, &view);
            }
            cached_close = None;
            continue;
        };
        cached_close = match exec_close(&node, &view.state, assignment, cached_close).await {
            Ok(close) => close,
            Err(e) if e.code == crate::exit::PAID_WINDOW_EXPIRED => {
                if let Some(packet) = retained {
                    if review.current(&node).await? { packet.wait("exec-close-detached", review, until, &view); }
                    cached_close = None;
                    continue;
                }
                if !review.current(&node).await? { continue; }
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
        let selected = cached_close.map(|close| view.state.qf1_original_for_slot(close, slot))
            .transpose().map_err(error)?.flatten();
        if let Some(packet) = retained
            && let Some(reason) = packet.mismatch(cached_close, selected.as_ref().map(|(claim, _)| *claim)) {
            if review.current(&node).await? { packet.wait(reason, review, until, &view); }
            continue;
        }
        let Some(close) = cached_close else { continue };
        let Some((claim, intake)) = selected else {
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
                if !review.current(&node).await? { continue; }
                println!("{}", serde_json::json!({"outcome":"assignment_closed_without_exec_certificate",
                    "assignment":assignment,"execClose":close,"slot":slot,"stateAt":point.block,"stateDaa":point.daa_score,
                    "deadlineExclusive":schedule.exec().deadline_exclusive_daa,"sink":tip,"stateRoot":view.committed_root}));
                return Ok(());
            }
            let selected = view.state.tb1_common_prepared_epoch(receipt.preparation).map_err(error)?
                .is_some_and(|e| e.has_selected_joint());
            if ((selected && point.daa_score >= schedule.panel().release_from_daa)
                || (!selected && point.blue_score >= schedule.panel().close_blue_score))
                && view.state.qf1_panel_intake(close, point.block).is_some()
            {
                if !review.current(&node).await? { continue; }
                println!("{}", serde_json::json!({"outcome":"intake_closed_without_selected_original",
                    "assignment":assignment,"execClose":close,"slot":slot,"panelCloseBlue":schedule.panel().close_blue_score,
                    "sink":tip,"stateRoot":view.committed_root}));
                return Ok(());
            }
            continue;
        };
        selector.verify_claim(&node, &view, assignment, close, claim, intake.original_block).await?;
        if auth.award && view.state.qf1_expired_award(claim).is_some() {
            let body = qf1_source_body(&node, &view.state, intake.original_block).await?;
            let job = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|why| error(why.reason()))?;
            if (job.claim, job.close, job.slot) != (claim, close, slot) || retained.is_some_and(|packet| packet.job != job) {
                return Err(error("expired award differs from selected assignment"));
            }
            let (expires_at, released) = super::selected_award::selected_release(&view, &job)?
                .ok_or_else(|| error("missing unawarded release receipt"))?;
            if !review.current(&node).await? { continue; }
            println!("{}", serde_json::json!({"outcome":"unawarded_reservation_released","claim":claim,
                "execClose":close,"slot":slot,"reservation":job.reservation,"expiresAt":expires_at,"released":released,
                "sink":tip,"stateAt":view.parent,"stateDaa":view.parent_daa,"stateRoot":view.committed_root}));
            return Ok(());
        }
        let terminal = receipt::terminal(view.state.qf1_court_outcome(claim));
        // An award or Final already selected has its own receipt checks below.
        // Otherwise a closed Court ends only this grant, including for builders
        // which would wait indefinitely for an impossible Final.
        if let Some(reason) = terminal
            && (auth.actor.is_some() || (saved.is_none() && view.state.qf1_post_final_subject(claim).is_none()
                && view.state.moe3_award_receipt(claim).is_none()))
        {
            if let Some(packet) = retained {
                receipt::check_original(&node, &view, packet.job, intake.original_block).await?;
            }
            let receipt = view.state.qf1_first_refutation(claim);
            if !review.current(&node).await? { continue; }
            println!("{}", serde_json::json!({"outcome":reason,"claim":claim,"originalBlock":intake.original_block,
                "decisionBlock":receipt.map(|r| r.decision),"sink":tip,"stateAt":view.parent,"stateRoot":view.committed_root}));
            return Ok(());
        }
        let Some(draw) = view.state.qf1_bound_panel_draw(chain, claim, view.parent) else {
            if view.parent_daa >= intake.deadline {
                if !review.current(&node).await? {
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
                &mut dispatch,
                &node,
                &view,
                &head,
                &auth,
                claim,
                close,
                intake.original_block,
                output,
                &mut saved,
                &mut retry,
                review,
                retained.map(|packet| packet.job),
            )
            .await?
            {
                return Ok(());
            }
            continue;
        }
        let Some(actor) = auth.actor else {
            if follow_final(&mut dispatch, &node, &view, &head, &auth, claim, close, intake.original_block, &draw, output, &mut saved, &mut retry,
                &mut final_timing, &mut final_attempted, review).await? {
                return Ok(());
            }
            continue;
        };
        if draw.selected != [actor] {
            if let Some(packet) = retained {
                if review.current(&node).await? { packet.wait("g14-selection-detached", review, until, &view); }
                continue;
            }
            // A branch switch can replace the draw while approval is still open.
            // Keep the candidate's original local authorization available.
            let point = view.state.last_point().ok_or_else(|| error("missing selected G14 state point"))?;
            let end = view.state.qf1_hard_end(claim).ok_or_else(|| error("missing G14 approval horizon"))?.min(draw.deadline);
            if point.daa_score < end && view.state.qf1_panel_approval_block(claim).is_none() {
                continue;
            }
            if !review.current(&node).await? {
                continue;
            }
            println!(
                "{}",
                serde_json::json!({"outcome":"seat_not_selected","assignment":assignment,"claim":claim,"actor":actor,"sink":tip})
            );
            return Ok(());
        }
        let duty = (claim, intake.original_block, draw.duty);
        if !replay_attempted {
            replay_attempted = true;
            replay_started = WorkerTiming::start().map(|clock| (duty, clock));
        } else if replay_started.as_ref().is_some_and(|(key, _)| *key != duty) {
            replay_started = None;
        }
        if replay_timing.as_ref().is_some_and(|(recorded, _)| *recorded != duty) {
            replay_timing = None;
        }
        if saved.is_none() && inspected_duty != Some(duty) {
            if auth.retained_court_handoff(claim, intake.original_block, &draw.duty).map_err(error)?.is_some() {
                court_handoff = Some(duty);
            }
            inspected_duty = Some(duty);
        }
        if court_handoff == Some(duty) {
            let end = view.state.qf1_hard_end(claim).unwrap_or(draw.deadline);
            // The head's decision becomes visible only in a committed parent.
            if view.parent_daa >= end {
                if !review.current(&node).await? { continue; }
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
                let mut clock = replay_started.take().map(|(_, clock)| clock);
                if !review.current(&node).await? { last_tip = None; continue; }
                let packet = match auth.prepare_timed(&node.client, &node.params, &view.state, &head, close,
                    intake.original_block, clock.as_mut()).await {
                    Ok(packet) => packet,
                    Err(e) if e.is::<misaka_cli::paid_hex64::CandidateTipChanged>() || e.is::<ApprovalClockWait>() => continue,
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
                saved = Some(dispatch.saved(&node)?);
                replay_timing = clock.map(|clock| (duty, clock));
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
                receipt::check_original(&node, &view, job, intake.original_block).await?;
                receipt::check_approval(&node, &view, block, &draw, terms, &native).await?;
            } else {
                if view.state.gc2_conditional_g14_id(claim).map_err(error)?.is_some()
                    && !super::claim_service_ready(&node, &head, "g14", claim).await? {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    last_tip = None;
                    continue;
                }
                let Some(result) = dispatch.submit(&node, review, view.parent, stage, &mut retry).await? else { continue };
                if let Err(e) = result {
                    replay_timing = None;
                    if retry.await_selected(tip, e.code, std::time::Instant::now()) {
                        eprintln!("G14 awaiting selected reconciliation: {}", e.msg);
                        continue;
                    }
                    if worker_sink(&node).await? != tip {
                        continue;
                    }
                    return Err(e);
                }
                if let Some((_, clock)) = replay_timing.as_mut() { clock.submitted(); }
                continue;
            }
        }
        if !review.current(&node).await? {
            continue;
        }
        if let (Some((_, clock)), Some(block)) = (replay_timing.take(), approval) {
            clock.selected("approval", node.params.genesis.hash, claim, intake.original_block, Some(block), tip);
        }
        println!(
            "{}",
            serde_json::json!({"outcome":"g14_approved","assignment":assignment,"claim":claim,"actor":actor,
            "originalBlock":intake.original_block,"approvalBlock":approval,"sink":tip,"stateRoot":view.committed_root})
        );
        return Ok(());
    }
}

// Recheck the saved group on a new tip after a candidate-only G14
// deadline crossing or a pending Final review. Neither permits a send.
pub(super) fn claim_review_error(e: Box<dyn std::error::Error>) -> CliError {
    if e.is::<FinalNotReady>() || e.is::<ApprovalClockWait>() || e.is::<misaka_cli::paid_hex64::CandidateTipChanged>() {
        CliError::new(crate::exit::NOT_READY, e.to_string())
    } else {
        error(e)
    }
}

fn selected_marker(post: Option<Hash64>, attempt: Option<Hash64>) -> Result<Option<Hash64>, CliError> {
    if let Some(expected) = post && attempt != Some(expected) {
        return Err(error("selected Final subject differs from attempt ownership"));
    }
    Ok(attempt)
}

// The committing tip may already carry a different payer's request for
// this exact Original. This only defers local signing/submission for one
// tip. Only the selected parent receipt below can complete the watch.
fn final_in_tip(txs: &[Transaction]) -> Option<Moe2AwardReference> {
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, palw_tb1::qf1_work_carrier::{FINAL_TAG, work_disclosure}};
    let mut requests = txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.as_slice() == FINAL_TAG);
    requests.next()?;
    if requests.next().is_some() { return None; }
    work_disclosure(txs).ok()?;
    Moe2AwardReference::from_transactions(txs).ok()
}

async fn follow_final(
    dispatch: &mut Dispatch,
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
    retry: &mut SignedRetry,
    timing: &mut Option<((Hash64, Hash64, Hash64), WorkerTiming)>,
    attempted: &mut bool,
    review: &Review,
) -> Result<bool, CliError> {
    let state = &view.state;
    let approval = state.qf1_panel_approval_block(claim);
    let timing_key = approval.map(|block| (claim, original, block));
    if timing.as_ref().is_some_and(|(key, _)| Some(*key) != timing_key) {
        *timing = None;
    }
    if !*attempted && saved.is_none() {
        if let Some(key) = timing_key {
            *attempted = true;
            *timing = WorkerTiming::start().map(|clock| (key, clock));
        }
    }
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
        // A saved request is never evidence of acceptance. Use only the
        // selected branch's full attempt owner, including GC2 bindings.
        marker = selected_marker(marker, state.qf1_final_attempt_owner_for(job).map_err(error)?)?;
        if marker.is_some_and(|id| id != terms.marker) {
            return Err(error("selected Final owner differs from the signed marker"));
        }
        if marker.is_some() { receipt::check_original(node, view, job, original).await?; }
    } else {
        // Another authorized watcher may have succeeded. Reconcile GC2 from
        // retained source metadata, including after the bodies were pruned.
        let owner = state.gc2_final_owner_at_slot(claim, original, close, auth.slot).map_err(error)?;
        if owner.is_some() {
            marker = selected_marker(marker, owner)?;
        } else if marker.is_none() && approval.is_some() && !state.qf1_has_post_final_contract(claim)
            && matches!(state.qf1_court_outcome(claim), Some(Qf1CourtOutcome::ReplayVerified))
        {
            // Older contracts do not create a post-Final subject row.
            let body = qf1_source_body(node, state, original).await?;
            let job = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
            if (job.claim, job.close, job.slot) != (claim, close, auth.slot) {
                return Err(error("Final attempt differs from selected assignment"));
            }
            marker = selected_marker(marker, state.qf1_final_attempt_owner_for(job).map_err(error)?)?;
        }
    }
    if let Some(id) = marker {
        let report = receipt::final_report(view, head.hash, claim, original, draw, id)?;
        if !review.current(node).await? {
            return Ok(false);
        }
        if let Some((_, clock)) = timing.take() {
            clock.selected("final", node.params.genesis.hash, claim, original, None, head.hash);
        }
        println!("{report}");
        return Ok(true);
    }
    if matches!(state.qf1_court_outcome(claim), Some(Qf1CourtOutcome::Refuted | Qf1CourtOutcome::Unverified)) {
        return Err(error("selected Court outcome prevents Final"));
    }
    if approval.is_none() {
        if saved.as_ref().and_then(|s| s.public_final).is_some_and(|t| view.parent_daa >= t.deadline_exclusive)
            && review.current(node).await?
        {
            return Err(error("signed Final reservation expired without a selected approval"));
        }
        return Ok(false);
    }
    let tip = qf1_source_body(node, state, head.hash).await?;
    if let Some(candidate) = final_in_tip(&tip.transactions)
        && (candidate.claim, candidate.close, candidate.slot) == (claim, close, auth.slot)
    {
        let body = qf1_source_body(node, state, original).await?;
        let expected = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
        if candidate == expected {
            return Ok(false);
        }
    }
    if !review.current(node).await? {
        return Ok(false);
    }
    if saved.is_none() {
        let packet = match auth.prepare(&node.client, &node.params, state, head, close, original).await {
            Ok(packet) => packet,
            Err(e) if e.is::<FinalNotReady>() || e.is::<misaka_cli::paid_hex64::CandidateTipChanged>() => {
                *timing = None;
                return Ok(false);
            }
            Err(e) => return Err(error(e)),
        };
        save(output, head.hash, &node.params, &packet)?;
        *saved = Some(dispatch.saved(node)?);
    }
    let stage = saved.as_ref().ok_or_else(|| error("missing signed Final"))?;
    let terms = stage.public_final.ok_or_else(|| error("missing Final terms"))?;
    let group = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    if contains_signed_group(&tip.transactions, &group) {
        return Ok(false);
    }
    if head.daa_score >= terms.deadline_exclusive {
        return Err(error("signed Final reservation expired"));
    }
    let Some(result) = dispatch.submit(node, review, view.parent, stage, retry).await? else { return Ok(false) };
    if let Err(e) = result {
        *timing = None;
        if retry.await_selected(head.hash, e.code, std::time::Instant::now()) {
            eprintln!("Final awaiting selected reconciliation: {}", e.msg);
            return Ok(false);
        }
        if worker_sink(node).await? == head.hash {
            return Err(e);
        }
    } else if let Some((_, clock)) = timing.as_mut() {
        clock.submitted();
    }
    Ok(false)
}

#[cfg(test)]
mod short_close_tests {
    use super::*;

    #[test]
    fn same_tip_reconnect_and_republication_cannot_dispatch_or_reset_retry_budget() {
        let tip = Hash64::from_u64_word(1);
        let now = std::time::Instant::now();
        let mut retry = SignedRetry::default();
        assert!(retry.begin_submission(tip));
        for seconds in [2, 5, 15] {
            assert!(retry.await_selected(tip, crate::exit::CONNECTION, now));
            assert!(!retry.begin_submission(tip));
            let due = now + Duration::from_secs(seconds);
            assert!(!retry.take_due(tip, due - Duration::from_millis(1)));
            assert!(retry.take_due(tip, due));
            assert!(retry.begin_submission(tip));
            assert!(!retry.begin_submission(tip));
        }
        assert!(retry.await_selected(tip, crate::exit::PAID_SUBMISSION_UNCONFIRMED, now));
        assert!(!retry.take_due(tip, now + Duration::from_secs(60)));
        assert!(!retry.begin_submission(tip));
        let child = Hash64::from_u64_word(2);
        assert!(retry.begin_submission(child));
        assert!(retry.await_selected(child, crate::exit::NOT_READY, now));
        assert!(!retry.begin_submission(child));
    }

    #[test]
    fn competing_final_is_a_tip_local_wait_and_never_a_receipt() {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, palw_tb1::qf1_work_carrier::{FINAL_TAG, TAG}};
        let h = Hash64::from_u64_word;
        let reference = Moe2AwardReference { claim: h(1), close: h(2), slot: 3, reservation: h(4), attempt: [5; 32] };
        let tx = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let mut tip = vec![tx(FINAL_TAG.to_vec()), tx(reference.encode().to_vec())];
        assert_eq!(final_in_tip(&tip), None);
        tip.push(tx([TAG.as_slice(), &[1]].concat()));
        assert_eq!(final_in_tip(&tip), Some(reference));
        assert_eq!(selected_marker(None, None).unwrap(), None);
        assert_eq!(final_in_tip(&[]), None); // sibling without the competing request
        tip.push(tx(FINAL_TAG.to_vec()));
        assert_eq!(final_in_tip(&tip), None);
        assert_eq!(selected_marker(Some(h(7)), Some(h(7))).unwrap(), Some(h(7)));
    }

    #[test]
    fn final_recovery_uses_selected_ownership_and_defers_only_pending_review() {
        let id = Hash64::from_u64_word;
        assert_eq!(selected_marker(None, None).unwrap(), None);
        assert_eq!(selected_marker(None, Some(id(1))).unwrap(), Some(id(1)));
        assert_eq!(selected_marker(Some(id(1)), Some(id(1))).unwrap(), Some(id(1)));
        assert!(selected_marker(Some(id(1)), None).is_err());
        assert!(selected_marker(Some(id(1)), Some(id(2))).is_err());
        assert_eq!(claim_review_error(Box::new(FinalNotReady)).code, crate::exit::NOT_READY);
        assert_ne!(claim_review_error("invalid disclosure".into()).code, crate::exit::NOT_READY);
    }

    #[test]
    fn g14_late_template_preserves_both_original_approval_bounds() {
        use misaka_cli::paid_hex64::check_approval_clock;
        for (hard, duty) in [(20, 24), (24, 20), (20, 20)] {
            let check = |tip, candidate| check_approval_clock(tip, candidate, hard, duty);
            let pending = check(Some(19), 20).unwrap_err();
            assert!(pending.is::<ApprovalClockWait>());
            assert_eq!(claim_review_error(pending).code, crate::exit::NOT_READY);
            // A later selected child may have the same DAA, including on
            // replay of a saved packet. Neither clock moves the deadline.
            assert_eq!(check(Some(19), 19).unwrap(), 20);
            assert_ne!(claim_review_error(check(Some(20), 19).unwrap_err()).code, crate::exit::NOT_READY);
            for tip in [Some(20), Some(21), None] {
                assert_ne!(claim_review_error(check(tip, 21).unwrap_err()).code, crate::exit::NOT_READY);
            }
        }
    }

    #[test]
    fn unsigned_source_review_is_paced_parent_bound_and_separate_from_submission() {
        let mut retry = SignedRetry::default();
        let now = std::time::Instant::now();
        let tip = Hash64::from_u64_word(1);
        let due = now + Duration::from_secs(5);
        retry.await_source(tip, now);
        assert!(!retry.take_due(tip, due));
        assert!(!retry.take_source_due(tip, due - Duration::from_millis(1)));
        assert!(!retry.take_source_due(Hash64::from_u64_word(2), due));
        assert!(retry.take_source_due(tip, due));
        assert!(!retry.take_source_due(tip, due));
        assert!(retry.await_selected(tip, crate::exit::CONNECTION, due));
        assert!(retry.take_due(tip, due + Duration::from_secs(2)));
    }

    #[test]
    fn g14_and_final_consensus_duplicates_wait_for_a_new_tip_without_resending() {
        let mut retry = SignedRetry::default();
        let now = std::time::Instant::now();
        let tip = Hash64::from_u64_word(1);
        assert!(retry.await_selected(tip, crate::exit::PAID_SUBMISSION_UNCONFIRMED, now));
        assert!(retry.await_selected(tip, crate::exit::NOT_READY, now));
        assert!(!retry.take_due(tip, now + Duration::from_secs(60)));
        assert!(!retry.await_selected(tip, crate::exit::PAID_WINDOW_EXPIRED, now));
        assert!(!retry.await_selected(tip, crate::exit::GENERIC, now));
    }

    #[test]
    fn signed_reconciliation_is_bounded_and_requires_transport_uncertainty() {
        let mut retry = SignedRetry::default();
        let now = std::time::Instant::now();
        let tip = Hash64::from_u64_word(1);
        let other = Hash64::from_u64_word(2);
        assert!(retry.await_selected(tip, crate::exit::NOT_READY, now));
        assert!(!retry.take_due(tip, now + Duration::from_secs(60)));
        for seconds in [2, 5, 15] {
            let due = now + Duration::from_secs(seconds);
            assert!(retry.await_selected(tip, crate::exit::PAID_SUBMISSION_UNCONFIRMED, now));
            assert!(!retry.take_due(other, due));
            assert!(!retry.take_due(tip, now));
            assert!(retry.take_due(tip, due));
            assert!(!retry.take_due(tip, due));
        }
        assert!(retry.await_selected(tip, crate::exit::CONNECTION, now));
        assert!(!retry.take_due(tip, now + Duration::from_secs(60)));
        assert!(retry.await_selected(other, crate::exit::CONNECTION, now));
        assert!(retry.take_due(other, now + Duration::from_secs(2)));
    }

    #[test]
    fn same_tip_reopens_only_the_unsigned_predecessor_wait() {
        assert!(!revisit_after_pin(true, || Ok(true)).unwrap());
        assert!(revisit_after_pin(true, || Ok(false)).unwrap());
        assert!(revisit_after_pin(true, || Err(error("changed authority"))).is_err());
        assert!(!revisit_after_pin(false, || panic!("resolved work cannot be reopened by a pin")).unwrap());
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
