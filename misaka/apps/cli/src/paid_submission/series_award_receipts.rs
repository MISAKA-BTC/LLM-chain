//! Verify receipts for the local paid series without signing or relying on worker logs.
use super::super::{
    PaidCheckpointPin, SignedStage, check_paid_profile, contains_signed_group, error, qf1_source_body, selected_carriage, worker_sink,
};
use super::{ArchiveBinding, ArchiveDelivery, JobGuard, MinerInputs, Series, follow_on, registration_resume, signing_journal};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    hashing::tx::hash,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
    palw_tb1::qf1_original_carrier::TAG,
    tx::Transaction,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use serde_json::{Value, json};
use std::{collections::HashSet, os::unix::fs::MetadataExt, path::Path};

fn check_authority(saved: &Value, genesis: Hash64, manifest: Hash64, count: usize) -> CliResult {
    if saved["version"] != 1
        || saved["genesis"] != json!(genesis)
        || saved["manifest"] != json!(manifest)
        || saved["cwd"] != json!(std::env::current_dir().map_err(error)?)
        || saved["jobs"].as_array().map(Vec::len) != Some(count)
    {
        return Err(error("reward inspection differs from the retained miner series authority"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(id: u64) -> Hash64 {
        Hash64::from_u64_word(id)
    }

    #[test]
    fn reward_authority_rejects_a_different_manifest_genesis_or_job_count() {
        let mut saved = json!({"version":1,"genesis":h(1),"manifest":h(2),
            "cwd":std::env::current_dir().unwrap(),"jobs":[{},{}]});
        assert!(check_authority(&saved, h(1), h(2), 2).is_ok());
        assert!(check_authority(&saved, h(1), h(3), 2).is_err());
        assert!(check_authority(&saved, h(3), h(2), 2).is_err());
        assert!(check_authority(&saved, h(1), h(2), 1).is_err());
        saved["cwd"] = Value::Null;
        assert!(check_authority(&saved, h(1), h(2), 2).is_err());
    }

    #[test]
    fn reward_series_distinguishes_shared_close_from_repeated_work() {
        let first = Moe2AwardReference { claim: h(1), reservation: h(2), close: h(3), slot: 0, attempt: [1; 32] };
        let second = Moe2AwardReference { claim: h(4), reservation: h(5), slot: 1, attempt: [2; 32], ..first };
        let pair = |job, assignment| {
            let mut seen = Seen::default();
            assert!(seen.record(first, h(6)).is_ok());
            seen.record(job, assignment)
        };
        assert!(pair(second, h(7)).is_ok());
        assert!(pair(first, h(7)).is_err());
        assert!(pair(Moe2AwardReference { claim: first.claim, ..second }, h(7)).is_err());
        assert!(pair(Moe2AwardReference { reservation: first.reservation, ..second }, h(7)).is_err());
        assert!(pair(Moe2AwardReference { slot: first.slot, ..second }, h(7)).is_err());
        assert!(pair(second, h(6)).is_err());
    }

    #[test]
    fn reward_inspection_never_restores_or_accepts_a_replaced_registration() {
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("journal.json");
        let output = root.path().join("registration.json");
        let stage = json!({"genesis":h(1),"pinned_block":h(2),"source_parent":h(3),"transactions":[]});
        std::fs::write(&journal, serde_json::to_vec(&stage).unwrap()).unwrap();
        assert!(read_registration(&journal, &output).is_err());
        assert!(!output.exists());
        std::fs::copy(&journal, &output).unwrap();
        assert!(read_registration(&journal, &output).is_err());
        std::fs::remove_file(&output).unwrap();
        std::fs::hard_link(&journal, &output).unwrap();
        assert!(read_registration(&journal, &output).is_ok());
    }

    #[test]
    fn missing_original_is_not_a_claim_or_a_confirmed_miss() {
        assert_eq!(missing_status(false, false, false).ok(), Some("missingOriginal"));
        assert_eq!(missing_status(true, false, false).ok(), Some("missRecorded"));
        assert_eq!(missing_status(false, true, false).ok(), Some("expiryRecorded"));
        assert!(missing_status(true, true, false).is_err());
        assert!(missing_status(false, false, true).is_err());
    }
}

#[derive(Default)]
struct Seen {
    claims: HashSet<Hash64>,
    reservations: HashSet<Hash64>,
    slots: HashSet<(Hash64, u64)>,
    assignments: HashSet<Hash64>,
}

impl Seen {
    fn record(&mut self, job: Moe2AwardReference, assignment: Hash64) -> CliResult {
        if !self.claims.insert(job.claim) {
            return Err(error("duplicate paid Claim in reward series"));
        }
        if !self.reservations.insert(job.reservation) {
            return Err(error("duplicate paid reservation in reward series"));
        }
        if !self.slots.insert((job.close, job.slot)) {
            return Err(error("duplicate paid EXEC slot in reward series"));
        }
        if !self.assignments.insert(assignment) {
            return Err(error("duplicate resolved assignment in reward series"));
        }
        Ok(())
    }
}

// The miner publishes registration.json as a hard link. Never call restore()
// during inspection: a missing link must remain missing.
pub(super) fn read_registration(journal: &Path, output: &Path) -> Result<SignedStage, CliError> {
    let expected = journal.symlink_metadata().map_err(error)?;
    let actual = output.symlink_metadata().map_err(error)?;
    if !expected.is_file() || !actual.is_file() || (expected.dev(), expected.ino()) != (actual.dev(), actual.ino()) {
        return Err(error("reward registration does not belong to this miner authorization"));
    }
    signing_journal::read(journal, 64 << 20)?.ok_or_else(|| error("missing reward registration journal"))
}

fn missing_status(miss: bool, expired: bool, archive_pending: bool) -> Result<&'static str, CliError> {
    if archive_pending || (miss && expired) {
        return Err(error("inconsistent local outcomes for missing paid Original"));
    }
    // File presence alone does not authenticate a loss or an expired window.
    Ok(if miss {
        "missRecorded"
    } else if expired {
        "expiryRecorded"
    } else {
        "missingOriginal"
    })
}

async fn check_reward_peer(node: &wallet::NodeView, expected: Option<&str>) -> CliResult {
    if let Some(peer) = expected {
        if peer.is_empty() || node.client.get_info().await.map_err(error)?.p2p_id != peer {
            return Err(error("paid reward endpoint differs from the reviewed observer"));
        }
    }
    Ok(())
}

/// Re-read every local signed Original at a stable selected point. Missing
/// receipts stay pending so a previous positive observation cannot hide a reorg.
pub(super) async fn inspect(
    ctx: &Ctx,
    series: &Series,
    base: &Path,
    manifest: Hash64,
    outbox: &Path,
    checkpoint: PaidCheckpointPin,
    expected_peer: Option<&str>,
) -> CliResult {
    let authority = signing_journal::read::<Value>(&outbox.join("miner-series-authority.json"), 1 << 20)?;
    if let Some(saved) = &authority {
        check_authority(saved, series.genesis, manifest, series.assignments.len())?;
    }
    let node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    check_reward_peer(&node, expected_peer).await?;
    if node.params.genesis.hash != series.genesis {
        return Err(error("paid reward view differs from the authorized genesis"));
    }
    let anchor = checkpoint.open(&node).await?;
    let tip = worker_sink(&node).await?;
    let (view, _) = selected_carriage(&node, tip).await?;
    let mut results: Vec<Value> = Vec::new();
    let mut jobs = Vec::new();
    let mut prior = Vec::new();
    let mut seen = Seen::default();
    for (index, authorization) in series.assignments.iter().enumerate() {
        let directory = outbox.join(authorization.assignment.directory_name());
        let path = directory.join("original.json");
        let pin = JobGuard::recorded_assignment(&directory, series.genesis)?;
        let archive = signing_journal::read::<ArchiveBinding>(&ArchiveDelivery::intent_path(&directory), 4096)?;
        let miss = directory.join("original.json.miss.json").try_exists().map_err(error)?;
        let expired = directory.join("expired.json").try_exists().map_err(error)?;
        let present = match path.symlink_metadata() {
            Ok(metadata) if metadata.is_file() => true,
            Ok(_) => return Err(error("paid Original is not a regular file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(error(e)),
        };
        if !present {
            if pin.is_some() {
                let selector = authorization.assignment.resolve(index, &prior)?;
                super::checked_assignment(&view.state, series.genesis, selector, &directory.join("registration.json"), pin.as_ref())?;
            }
            let status = missing_status(miss, expired, archive.is_some())?;
            jobs.push(json!({"index":index,"selector":authorization.assignment,"status":status}));
            prior.push(pin);
            continue;
        }
        if miss {
            return Err(error("both a paid Original and a ticket miss exist"));
        }
        let saved = authority.as_ref().ok_or_else(|| error("paid Original lacks its miner series authority"))?;
        let selector = authorization.assignment.resolve(index, &prior)?;
        let registration = directory.join("registration.json");
        let assignment = super::checked_assignment(&view.state, series.genesis, selector, &registration, pin.as_ref())?;
        prior.push(pin);
        let miner = base.join(&authorization.mine_request);
        let signers = authorization.panel_signers.as_ref().map(|p| base.join(p));
        // Parse the public requests only. Do not inspect funding, open keys or
        // call the miner's mutating assignment resolver.
        let inputs = MinerInputs::load(&base.join(&authorization.request), &miner, signers.as_deref())?;
        if saved["jobs"][index] != super::job_binding(authorization.assignment, &miner, &inputs, authorization.panel_archive_provider)?
        {
            return Err(error("reward request differs from the retained job authorization"));
        }
        let bytes = misaka_cli::paid_hex64::read(&path, 64 << 20).map_err(error)?;
        let digest = follow_on::sha(&bytes);
        if let Some(saved) = archive {
            let provider = authorization.panel_archive_provider.ok_or_else(|| error("unexpected reward archive provider"))?;
            let expected = ArchiveBinding {
                version: 1,
                genesis: series.genesis,
                manifest,
                assignment: selector,
                provider,
                original_sha256: digest.clone(),
            };
            if saved != expected {
                return Err(error("reward Original differs from the retained archive binding"));
            }
        }
        let stage: SignedStage = serde_json::from_slice(&bytes).map_err(error)?;
        if stage.genesis != series.genesis {
            return Err(error("saved Original belongs to another genesis"));
        }
        let original_group =
            stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        if original_group.iter().filter(|tx| tx.payload.starts_with(TAG)).count() != 1 {
            return Err(error("expected one Original carrier in the retained paid result"));
        }
        let job = Moe2AwardReference::from_transactions(&original_group).map_err(|e| error(e.reason()))?;
        seen.record(job, assignment)?;
        if job.slot != inputs.miner.slot() {
            return Err(error("reward Original uses another authorized slot"));
        }
        let journal = registration_resume::journal_path(
            &registration,
            series.genesis,
            assignment,
            &miner,
            &inputs.registration_bytes,
            &inputs.miner_bytes,
            inputs.signer_bytes.as_deref(),
            authorization.shared_exec,
        )?;
        let signed = read_registration(&journal, &registration)?;
        let group = signed.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let mut closes = group.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
        let tx = closes.next().ok_or_else(|| error("missing reward EXEC registration"))?;
        if closes.next().is_some() || signed.genesis != series.genesis {
            return Err(error("ambiguous reward EXEC registration or wrong genesis"));
        }
        let registration_tx = hash(tx);
        let attempt = registration_resume::CertifiedAttempt::recorded(&registration, series.genesis, registration_tx, job.slot)?
            .ok_or_else(|| error("paid Original lacks a retained certified attempt"))?;
        if attempt.close != job.close {
            return Err(error("reward Original belongs to another certified EXEC"));
        }
        let limit = node.params.max_block_mass as usize;
        let proposed = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), limit)
            .map_err(|e| error(format!("invalid reward EXEC registration: {e:?}")))?;
        let slot_id = registration_resume::slot_attempt_id(&proposed, job.slot)?;
        let slot_attempt = registration_resume::CertifiedAttempt { registration_tx: slot_id, ..attempt };
        if expected_peer.is_some() {
            attempt.require_recorded(&registration)?;
            slot_attempt.require_recorded(&registration)?;
        } else {
            // Historical single-series diagnostics predate the slot guard.
            slot_attempt.check_recorded(&registration)?;
        }
        let mut observation = json!({"index":index,"selector":authorization.assignment,"assignment":assignment,
            "originalSha256":digest,"claim":job.claim,"reservation":job.reservation,"close":job.close,
            "slot":job.slot,"registrationTxHash":registration_tx,"certificate":attempt.certificate,"expiryRecorded":expired});
        let Some((original, _)) = view.state.qf1_original_receipt(job.claim) else {
            observation["status"] = json!("awaitingOriginal");
            jobs.push(observation);
            results.push(json!({"claim": job.claim, "status": "awaitingOriginal"}));
            continue;
        };
        let (receipt, certificate) = view.state.read_certified_exec(view.parent, job.close).map_err(error)?;
        if receipt.selected_parent() != signed.pinned_block || receipt.preparation_for(job.close) != Some(proposed.preparation)
            || view.state.tb1_common_preparation_assignment(proposed.preparation) != Some(assignment)
            || certificate.certificate() != attempt.certificate
            // Old certificates have no intake index. Still check the selected
            // receipt and identical signed Original and EXEC bodies below.
            || (view.state.qf1_panel_intake(job.close, view.parent).is_some()
                && !view.state.qf1_panel_intake_slot_matches(job.close, job.slot, job.claim, original))
        {
            return Err(error("selected paid reward differs from its assignment, slot or certified registration"));
        }
        let close = qf1_source_body(&node, &view.state, job.close).await?;
        let matches = if authorization.shared_exec {
            ExecCloseCarrier::from_block(&close, usize::from(u16::MAX), limit)
                .map_err(|e| error(format!("invalid selected reward EXEC: {e:?}")))?
                .contains_signed_slot(&proposed, job.slot)
        } else {
            receipt.freeze_id == proposed.closure.commitment(signed.pinned_block) && contains_signed_group(&close.transactions, &group)
        };
        if !matches {
            return Err(error("selected EXEC does not contain the authorized registration"));
        }
        let body = qf1_source_body(&node, &view.state, original).await?;
        if !contains_signed_group(&body.transactions, &original_group)
            || Moe2AwardReference::from_transactions(body.transactions.iter()).ok() != Some(job)
        {
            return Err(error("selected Original differs from this miner's saved group"));
        }
        // Display the full-width GC2 identity only after the saved group has a
        // selected receipt and its immutable source reauthenticates the body.
        // Public work proposals and local journal labels cannot fill these fields.
        let carrier = kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier::from_block(&body)
            .map_err(|_| error("selected Original carrier is malformed"))?;
        let final_marker = view.state.qf1_final_attempt_owner_for(job).map_err(error)?;
        let finalized = final_marker
            .map(|id| {
                view.state
                    .fow1_public_final_receipt(&id.as_bytes())
                    .filter(|receipt| receipt.claim == job.claim)
                    .ok_or_else(|| error("selected Final differs from this paid Claim"))
            })
            .transpose()?;
        let gc2_execution = if carrier.gc2.is_some() {
            use kaspa_consensus_core::palw_tb1::{
                exec_registration::ExecRegistrationProfile, qf1_original_carrier::authenticate_certified_original,
            };
            let source = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource::from_transactions(
                body.transactions.iter(),
            )
            .map_err(|why| error(why.reason()))?;
            let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                node.params.net.to_string().as_bytes(),
                Some(node.params.genesis.hash),
            );
            let (carrier, registration, _, _) =
                authenticate_certified_original(&chain.as_bytes(), &view.state, source, &close, &body).map_err(error)?;
            let terms = registration.gc2_terms.ok_or_else(|| error("GC2 selected body lacks its original registration"))?;
            let annex = carrier.gc2.as_ref().ok_or_else(|| error("GC2 selected body lacks its full-width binding"))?;
            let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile else {
                return Err(error("GC2 selected body has no registered decoder"));
            };
            let g14 = view.state.gc2_selected_original_receipt(job.claim).map_err(error)?;
            if g14.is_some_and(|g| g.original_block != original || g.execution_context != annex.binding.execution_context)
                || finalized.as_ref().is_some_and(|r| g14.is_none_or(|g| g.g14_block != r.approval))
            {
                return Err(error("G14 or Final belongs to a different selected Original"));
            }
            json!({"ticket":faster_hex::hex_string(carrier.ticket()),"g14Block":g14.map(|g|g.g14_block),
                "g14Approval":g14.map(|g|g.g14_approval),"finalMarker":final_marker,
                "finalDaa":finalized.as_ref().map(|r|r.final_daa.to_string()),
                "protocolProfile":terms.protocol_profile,"modelClass":registration.class_id,"modelRoot":registration.model_root,
                "decoder":descriptor,"canonicalAttempt":annex.binding.attempt,"executionContext":annex.binding.execution_context,
                "workKey":annex.binding.work_key,"inputSeedBits":512})
        } else {
            Value::Null
        };
        if let Some((expires_at, released)) = super::super::selected_award::selected_release(&view, &job)? {
            observation["status"] = json!("unawardedReservationReleased");
            jobs.push(observation);
            results.push(json!({"claim":job.claim, "originalBlock":original, "status":"unawardedReservationReleased",
                "reservation":job.reservation, "expiresAt":expires_at.to_string(), "releasedSompi":released.to_string(),
                "gc2Execution":gc2_execution}));
            continue;
        }
        let Some(receipt) = view.state.moe3_award_receipt(job.claim) else {
            observation["status"] = json!("awaitingAward");
            jobs.push(observation);
            results
                .push(json!({"claim": job.claim, "originalBlock": original, "status": "awaitingAward", "gc2Execution":gc2_execution}));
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
                    if p.root != view.state_root {
                        return Err(error("POSITION view differs from selected Claim state root"));
                    }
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
        } else {
            None
        };
        observation["status"] = json!("awarded");
        jobs.push(observation);
        results.push(json!({
            "gc2Reward": gc2_reward, "gc2Settlement":settlement,
            "claim": job.claim, "originalBlock": original, "status": "awarded", "awardBlock": receipt.block,
            "payout": finalized.payout, "positionAtoms": receipt.miner_atoms.to_string(),
            "awardSompi": receipt.coinbase.to_string(), "marketTerminal": receipt.market_terminal, "gc2Execution":gc2_execution,
        }));
    }
    anchor.check(&node).await?;
    check_reward_peer(&node, expected_peer).await?;
    if worker_sink(&node).await? != tip {
        return Err(error("selected tip changed during paid reward confirmation"));
    }
    println!(
        "{}",
        json!({"genesis": series.genesis, "sink": tip, "stateRoot": view.committed_root, "stateParent":view.parent,
            "stateParentDaa":view.parent_daa.to_string(),"innerStateRoot":view.state_root,"claims": results,
            "seriesManifest":manifest,"seriesAuthorityPresent":authority.is_some(),"seriesJobs":jobs,
            "profileChecked":true,"isolatedGc2Profile":node.params.isolated_gc2_profile().map(|profile| profile.id()),
            "activeInputProfile":if node.params.isolated_gc2_profile_at(view.parent_daa).is_some() { "gc2-byte64-v1" } else { "original-contract" }})
    );
    Ok(())
}
