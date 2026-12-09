//! Verify receipts for the local paid series without signing or relying on worker logs.
use super::super::{
    PaidCheckpointPin, SignedStage, check_paid_profile, contains_signed_group, error, qf1_source_body,
    selected_carriage, worker_sink,
};
use super::Series;
use crate::{CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::qf1_original_carrier::TAG, tx::Transaction,
};
use serde_json::{Value, json};
use std::path::Path;

/// Re-read every local signed Original at a stable selected point. Missing
/// receipts stay pending so a previous positive observation cannot hide a reorg.
pub(super) async fn inspect(
    ctx: &Ctx,
    series: &Series,
    outbox: &Path,
    checkpoint: PaidCheckpointPin,
) -> CliResult {
    let node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    if node.params.genesis.hash != series.genesis {
        return Err(error(
            "paid reward view differs from the authorized genesis",
        ));
    }
    let anchor = checkpoint.open(&node).await?;
    let tip = worker_sink(&node).await?;
    let (view, _) = selected_carriage(&node, tip).await?;
    let mut results: Vec<Value> = Vec::new();
    for authorization in &series.assignments {
        let directory = outbox.join(authorization.assignment.directory_name());
        let path = directory.join("original.json");
        if !path.try_exists().map_err(error)? {
            continue;
        }
        let stage: SignedStage =
            serde_json::from_slice(&misaka_cli::paid_hex64::read(&path, 64 << 20).map_err(error)?)
                .map_err(error)?;
        if stage.genesis != series.genesis {
            return Err(error("saved Original belongs to another genesis"));
        }
        let original_group = stage
            .transactions
            .into_iter()
            .map(Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        if original_group
            .iter()
            .filter(|tx| tx.payload.starts_with(TAG))
            .count()
            != 1
        {
            return Err(error(
                "expected one Original carrier in the retained paid result",
            ));
        }
        let job = Moe2AwardReference::from_transactions(&original_group)
            .map_err(|e| error(e.reason()))?;
        let Some((original, _)) = view.state.qf1_original_receipt(job.claim) else {
            results.push(json!({"claim": job.claim, "status": "awaitingOriginal"}));
            continue;
        };
        let body = qf1_source_body(&node, &view.state, original).await?;
        if !contains_signed_group(&body.transactions, &original_group) {
            return Err(error(
                "selected Original differs from this miner's saved group",
            ));
        }
        // Display the full-width GC2 identity only after the saved group has a
        // selected receipt and its immutable source reauthenticates the body.
        // Public work proposals and local journal labels cannot fill these fields.
        let carrier = kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier::from_block(&body)
            .map_err(|_| error("selected Original carrier is malformed"))?;
        let final_marker = view.state.qf1_final_attempt_owner_for(job).map_err(error)?;
        let finalized = final_marker.map(|id| view.state.fow1_public_final_receipt(&id.as_bytes())
            .filter(|receipt| receipt.claim == job.claim)
            .ok_or_else(|| error("selected Final differs from this paid Claim"))).transpose()?;
        let gc2_execution = if carrier.gc2.is_some() {
            use kaspa_consensus_core::palw_tb1::{qf1_original_carrier::authenticate_certified_original, exec_registration::ExecRegistrationProfile};
            let close = qf1_source_body(&node, &view.state, job.close).await?;
            let source = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource::from_transactions(body.transactions.iter())
                .map_err(|why| error(why.reason()))?;
            let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash));
            let (carrier, registration, _, _) = authenticate_certified_original(&chain.as_bytes(), &view.state, source, &close, &body)
                .map_err(error)?;
            let terms = registration.gc2_terms.ok_or_else(|| error("GC2 selected body lacks its original registration"))?;
            let annex = carrier.gc2.as_ref().ok_or_else(|| error("GC2 selected body lacks its full-width binding"))?;
            let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile
                else { return Err(error("GC2 selected body has no registered decoder")); };
            let g14 = view.state.gc2_selected_original_receipt(job.claim).map_err(error)?;
            if g14.is_some_and(|g| g.original_block != original || g.execution_context != annex.binding.execution_context)
                || finalized.as_ref().is_some_and(|r| g14.is_none_or(|g| g.g14_block != r.approval)) {
                return Err(error("G14 or Final belongs to a different selected Original"));
            }
            json!({"ticket":faster_hex::hex_string(carrier.ticket()),"g14Block":g14.map(|g|g.g14_block),
                "g14Approval":g14.map(|g|g.g14_approval),"finalMarker":final_marker,
                "finalDaa":finalized.as_ref().map(|r|r.final_daa.to_string()),
                "protocolProfile":terms.protocol_profile,"modelClass":registration.class_id,"modelRoot":registration.model_root,
                "decoder":descriptor,"canonicalAttempt":annex.binding.attempt,"executionContext":annex.binding.execution_context,
                "workKey":annex.binding.work_key,"inputSeedBits":512})
        } else { Value::Null };
        let Some(receipt) = view.state.moe3_award_receipt(job.claim) else {
            results.push(
                json!({"claim": job.claim, "originalBlock": original, "status": "awaitingAward", "gc2Execution":gc2_execution}),
            );
            continue;
        };
        let finalized = finalized.ok_or_else(|| error("selected award lacks this Original's Final"))?;
        super::super::selected_award::verify_receipt(&view.state, &job, &finalized, &receipt)?;
        let gc2_reward = view.state.moe3_gc2_award_observation(job.claim).map_err(error)?;
        if gc2_execution.is_null() == gc2_reward.is_some() {
            return Err(error("reward evidence and selected Original disagree on the contract version"));
        }
        let settlement = if gc2_reward.is_some() {
            let custody = view.state.moe3_deferred_custody_view(job.claim).map_err(error)?;
            let pos = match view.state.moe3_position_view(receipt.model, finalized.payout, finalized.payout, Some(receipt.miner)) {
                Ok(p) => {
                    let reserve = p.market.effective_reserve().map_err(|e| error(format!("invalid POSITION ledger: {e:?}")))?;
                    if p.root != view.state_root { return Err(error("POSITION view differs from selected Claim state root")); }
                    Some(json!({"ownerAtoms":p.balance.to_string(), "reserveSompi":p.market.real_cash.to_string(),
                        "effectiveReserveSompi":reserve.to_string(),"inventoryAtoms":p.market.inventory.to_string(),
                        "holderAtoms":p.market.holders.to_string(),"retiredAtoms":p.market.retired.to_string(),"issuedAtoms":p.market.issued.to_string()}))
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied) => None,
                Err(e) => return Err(error(e)),
            };
            let retention = view.state.gc2_trace_retention(job.claim, view.parent_daa).map_err(error)?;
            Some(json!({"ticketConsumed":true, "sourceBlock":receipt.source, "marketTerminalBlock":receipt.market_terminal,
                "maturityBlock":custody.as_ref().and_then(|c|c.maturity).map(|m|m.block),
                "maturityDaa":custody.as_ref().and_then(|c|c.maturity).map(|m|m.daa.to_string()),
                "serviceDebitSompi":custody.as_ref().and_then(|c|c.service).map(|d|d.debit.to_string()),
                "marketReserveDebitSompi":custody.as_ref().and_then(|c|c.market_reserve).map(|d|d.debit.to_string()),
                "grossAtoms":receipt.gross_atoms.to_string(),"lpAtoms":receipt.lp_atoms.to_string(),"minerAtoms":receipt.miner_atoms.to_string(),
                "position":pos,"traceCertifiedBlock":retention.and_then(|r|r.certified_block),
                "traceCertifiedDaa":retention.and_then(|r|r.certified_daa).map(|d|d.to_string()),
                "traceUntilExclusiveDaa":retention.and_then(|r|r.until_exclusive_daa).map(|d|d.to_string())}))
        } else { None };
        results.push(json!({
            "gc2Reward": gc2_reward, "gc2Settlement":settlement,
            "claim": job.claim, "originalBlock": original, "status": "awarded", "awardBlock": receipt.block,
            "payout": finalized.payout, "positionAtoms": receipt.miner_atoms.to_string(),
            "awardSompi": receipt.coinbase.to_string(), "marketTerminal": receipt.market_terminal, "gc2Execution":gc2_execution,
        }));
    }
    anchor.check(&node).await?;
    if worker_sink(&node).await? != tip {
        return Err(error(
            "selected tip changed during paid reward confirmation",
        ));
    }
    println!(
        "{}",
        json!({"genesis": series.genesis, "sink": tip, "stateRoot": view.committed_root, "stateParent":view.parent,
            "stateParentDaa":view.parent_daa.to_string(),"innerStateRoot":view.state_root,"claims": results,
            "profileChecked":true,"isolatedGc2Profile":node.params.isolated_gc2_profile().map(|profile| profile.id()),
            "activeInputProfile":if node.params.isolated_gc2_profile_at(view.parent_daa).is_some() { "gc2-byte64-v1" } else { "original-contract" }})
    );
    Ok(())
}
