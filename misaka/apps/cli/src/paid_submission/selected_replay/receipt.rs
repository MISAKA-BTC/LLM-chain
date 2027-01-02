//! Selected claim results survive the local worker stop height. This
//! module has no dispatch authority, funding request or signing operation.
use super::{CliError, Hash64, Moe2AwardReference, Path, SignedStage, Transaction,
    contains_signed_group, error, exec_close, qf1_source_body, selected_marker, wallet};
use super::super::{miner_series::follower::Selector, selected_award};
use kaspa_consensus_core::{palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1 as View,
    palw_state_v2::Qf1CourtOutcome, palw_tb1::panel_reply_carrier::{G14PacketTerms, PanelReplayDuty}};
use serde_json::{Value, json};

pub(super) fn final_report(
    view: &View, tip: Hash64, claim: Hash64, original: Hash64, draw: &PanelReplayDuty, id: Hash64,
) -> Result<Value, CliError> {
    let state = &view.state;
    let approval = state.qf1_panel_approval_block(claim);
    let receipt = state.fow1_public_final_receipt(&id.as_bytes()).ok_or_else(|| error("Final owner missing selected receipt"))?;
    if receipt.claim != claim
        || receipt.final_daa > view.parent_daa
        || Some(receipt.approval) != approval
        || receipt.duty != draw.duty
        || draw.selected.as_slice() != [receipt.actor]
        || state.qf1_original_producer(claim, original) != Some(receipt.miner)
    {
        return Err(error("Final receipt differs from the selected approval or producer"));
    }
    Ok(json!({"outcome":"public_final","claim":claim,"originalBlock":original,
        "approvalBlock":receipt.approval,"finalMarker":id,"finalDaa":receipt.final_daa,"sink":tip,"stateRoot":view.committed_root}))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Follow,
    ReceiptOnly,
    Stop,
}

pub(super) fn mode(head: u64, until: u64, retained: bool) -> Mode {
    if head < until { Mode::Follow }
    else if retained { Mode::ReceiptOnly }
    else { Mode::Stop }
}

fn check_original_job(job: Moe2AwardReference, selected: Moe2AwardReference) -> Result<(), CliError> {
    if selected != job { return Err(error("saved claim differs from the selected Original attempt or reservation")); }
    Ok(())
}

pub(super) async fn check_original(
    node: &wallet::NodeView, view: &View, job: Moe2AwardReference, original: Hash64,
) -> Result<(), CliError> {
    // If the bodies were pruned, only a retained full-width GC2 source
    // can authenticate both the Original location and the full reference.
    let state = &view.state;
    if let Some(owner) = state.gc2_final_owner_at_slot(job.claim, original, job.close, job.slot).map_err(error)? {
        if state.qf1_final_attempt_owner_for(job).map_err(error)? != Some(owner) {
            return Err(error("selected GC2 source differs from retained Final owner"));
        }
        return Ok(());
    }
    let body = qf1_source_body(node, state, original).await?;
    let selected = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
    check_original_job(job, selected)
}

pub(super) fn terminal(outcome: Option<Qf1CourtOutcome>) -> Option<&'static str> {
    match outcome {
        Some(Qf1CourtOutcome::Refuted) => Some("claim_refuted"),
        Some(Qf1CourtOutcome::Unverified) => Some("claim_unverified"),
        _ => None,
    }
}

fn on_time(terms: G14PacketTerms, marker: Hash64, accepted: u64, hard_end: u64, duty_end: u64) -> bool {
    let Ok(end) = misaka_cli::paid_hex64::check_approval_clock(None, accepted, hard_end, duty_end) else { return false };
    // Older packets recorded the duty end even if the Court clock was earlier.
    terms.marker == marker && (terms.deadline_exclusive == end || terms.deadline_exclusive == duty_end)
}

pub(super) async fn check_approval(
    node: &wallet::NodeView, view: &View, block: Hash64, draw: &PanelReplayDuty,
    terms: G14PacketTerms, group: &[Transaction],
) -> Result<(), CliError> {
    let body = qf1_source_body(node, &view.state, block).await?;
    let hard_end = view.state.qf1_hard_end(terms.claim).ok_or_else(|| error("missing G14 approval horizon"))?;
    let accepted = body.header.daa_score;
    let marker = Hash64::from_bytes(draw.check_reply_group(group, accepted).map_err(error)?);
    if draw.original != terms.claim || accepted > view.parent_daa || !contains_signed_group(&body.transactions, group)
        || !on_time(terms, marker, accepted, hard_end, draw.deadline) {
        return Err(error("selected approval differs from saved G14 packet, marker or deadline"));
    }
    Ok(())
}

pub(super) async fn recover(
    node: &wallet::NodeView, selector: &Selector, view: &View, head: &kaspa_rpc_core::RpcHeader,
    chain: [u8; 64], output: &Path, job: Moe2AwardReference, stage: &SignedStage, actor: Option<Hash64>,
) -> Result<Option<Value>, CliError> {
    let state = &view.state;
    let genesis = node.params.genesis.hash;
    let detached = |reason: &str| error(format!(
        "claim {} not reconciled at watch limit ({reason}); preserve the original and restore its selected history", job.claim
    ));
    if selector.waiting_for_miner(genesis)? { return Err(detached("miner-pin-pending")); }
    let assignment = selector.resolve(state, &node.params, output)?.ok_or_else(|| detached("assignment-detached"))?;
    if exec_close(node, state, assignment, Some(job.close)).await? != Some(job.close) {
        return Err(detached("exec-close-detached"));
    }
    let (claim, intake) = state.qf1_original_for_slot(job.close, job.slot).map_err(error)?
        .filter(|(claim, _)| *claim == job.claim).ok_or_else(|| detached("original-detached"))?;
    let original = intake.original_block;
    selector.verify_claim(node, view, assignment, job.close, claim, original).await?;
    check_original(node, view, job, original).await?;
    // Retained::load already checks the authorized operation, signer peer,
    // network and signed group before this read-only pass.
    let award = stage.g14_approval.is_none() && stage.public_final.is_none();
    if award && let Some((expires_at, released)) = selected_award::selected_release(view, &job)? {
        return Ok(Some(json!({"outcome":"unawarded_reservation_released","claim":claim,
            "execClose":job.close,"slot":job.slot,"reservation":job.reservation,"expiresAt":expires_at,"released":released,
            "sink":head.hash,"stateRoot":view.committed_root})));
    }
    if actor.is_some() && let Some(reason) = terminal(state.qf1_court_outcome(claim)) {
        let decision = state.qf1_first_refutation(claim).map(|r| r.decision);
        return Ok(Some(json!({"outcome":reason,"claim":claim,"originalBlock":original,
            "decisionBlock":decision,"sink":head.hash,"stateRoot":view.committed_root})));
    }
    let draw = state.qf1_bound_panel_draw(chain, claim, view.parent).ok_or_else(|| detached("g14-draw-unavailable"))?;
    if draw.original_block != original || draw.deadline != intake.deadline || draw.selected.len() != 1
        || state.tb1_certificate_pair_for_duty(job.close, &draw).is_none() {
        return Err(error("recovered G14 draw differs from certified intake"));
    }
    if let Some(terms) = stage.g14_approval {
        let Some(actor) = actor else { return Err(error("missing retained G14 actor")) };
        if terms.claim != claim || draw.selected.as_slice() != [actor] { return Err(detached("g14-selection-detached")); }
        let Some(block) = state.qf1_panel_approval_block(claim) else { return Ok(None) };
        let group = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        check_approval(node, view, block, &draw, terms, &group).await?;
        return Ok(Some(json!({"outcome":"g14_approved","assignment":assignment,"claim":claim,"actor":actor,
            "originalBlock":original,"approvalBlock":block,"sink":head.hash,"stateRoot":view.committed_root})));
    }
    let Some(id) = selected_marker(state.qf1_post_final_subject(claim),
        state.qf1_final_attempt_owner_for(job).map_err(error)?)? else { return Ok(None) };
    let report = final_report(view, head.hash, claim, original, &draw, id)?;
    if let Some(terms) = stage.public_final {
        if terms.claim != claim || terms.marker != id { return Err(error("recovered Final differs from signed marker")); }
        return Ok(Some(report));
    }
    // A matching Final does not establish an award. Only the selected
    // economic receipt and its consumption permit can complete this role.
    selected_award::selected_report(view, job, original, head.hash, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovered_g14_uses_inclusion_clock_and_preserves_earlier_hard_end() {
        let h = Hash64::from_u64_word;
        for deadline_exclusive in [50, 60] {
            let terms = G14PacketTerms { claim: h(1), marker: h(2), deadline_exclusive };
            assert!(on_time(terms, h(2), 49, 50, 60));
            assert!(!on_time(terms, h(2), 50, 50, 60));
            assert!(!on_time(terms, h(3), 49, 50, 60));
            assert!(!on_time(G14PacketTerms { deadline_exclusive: 51, ..terms }, h(2), 49, 50, 60));
        }
        assert_eq!(terminal(Some(Qf1CourtOutcome::Refuted)), Some("claim_refuted"));
        assert_eq!(terminal(Some(Qf1CourtOutcome::Unverified)), Some("claim_unverified"));
        assert_eq!(terminal(Some(Qf1CourtOutcome::Pending)), None);
    }

    #[test]
    fn stopped_claim_watcher_can_only_read_a_retained_result() {
        for (head, until, saved, expected) in [
            (19, 20, false, Mode::Follow), (19, 20, true, Mode::Follow),
            (20, 20, false, Mode::Stop), (21, 20, false, Mode::Stop),
            (20, 20, true, Mode::ReceiptOnly), (21, 20, true, Mode::ReceiptOnly),
            (u64::MAX, u64::MAX, true, Mode::ReceiptOnly),
        ] {
            assert_eq!(mode(head, until, saved), expected);
        }
    }

    #[test]
    fn late_result_requires_the_whole_original_reference() {
        let h = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: h(1), close: h(2), slot: 3, reservation: h(4), attempt: [5; 32] };
        assert!(check_original_job(job, job).is_ok());
        for selected in [
            Moe2AwardReference { claim: h(6), ..job }, Moe2AwardReference { close: h(6), ..job },
            Moe2AwardReference { slot: 6, ..job }, Moe2AwardReference { reservation: h(6), ..job },
            Moe2AwardReference { attempt: [6; 32], ..job },
        ] {
            assert!(check_original_job(job, selected).is_err());
        }
    }
}
