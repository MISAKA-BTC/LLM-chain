//! Persist the exact fee-paying signatures before the first RPC send.
pub(crate) mod binding;
pub(crate) mod capital;

use crate::{CliError, CliResult, node::Ctx, exit, wallet};
use kaspa_consensus_core::{Hash64, hashing::tx::hash, tx::Transaction};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedStage {
    genesis: Hash64,
    pinned_block: Hash64,
    source_parent: Hash64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    common_panel_close: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    g14_approval: Option<kaspa_consensus_core::palw_tb1::panel_reply_carrier::G14PacketTerms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    public_final: Option<kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms>,
    transactions: Vec<RpcTransaction>,
}

fn error(reason: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, reason.to_string())
}

pub fn save(path: &Path, pinned_block: Hash64, genesis: Hash64, packet: &serde_json::Value) -> CliResult {
    let result = packet.get("result").unwrap_or(packet);
    let transactions: Vec<RpcTransaction> = serde_json::from_value(result["transactions"].clone()).map_err(error)?;
    if result["outcome"].as_str() == Some("ticket_misses_target") {
        if !transactions.is_empty() {
            return Err(error("a losing ticket cannot carry signed transactions"));
        }
        // An existing file could be mistaken for the result of this attempt.
        return match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(error(e)),
            Ok(_) => Err(error("ticket missed target; output path already belongs to an earlier packet")),
        };
    }
    if transactions.is_empty() {
        return Err(error("signed stage contains no transactions"));
    }
    let source_parent = serde_json::from_value(packet["point"].clone()).map_err(error)?;
    let common_panel_close = packet.get("commonPanelExecClose").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let g14_approval = result.get("g14Approval").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let public_final = result.get("publicFinal").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let stage = SignedStage { genesis, pinned_block, source_parent, common_panel_close, g14_approval, public_final, transactions };
    write_new_json(path, &stage)
}

fn write_new_json(path: &Path, value: &impl Serialize) -> CliResult {
    persist_new(path, |file| serde_json::to_writer(file, value).map_err(error))
}

pub(crate) fn persist_new(path: &Path, write: impl FnOnce(&mut File) -> CliResult) -> CliResult {
    let directory = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(directory).map_err(error)?;
    write(pending.as_file_mut())?;
    pending.as_file().sync_all().map_err(error)?;
    pending.persist_noclobber(path).map_err(error)?;
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)
}

async fn spendable_fee_input(node: &wallet::NodeView, funding: &Path) -> Result<misaka_cli::paid_hex64::Funding, CliError> {
    use misaka_cli::paid_hex64;
    let input: paid_hex64::Funding = serde_json::from_slice(&paid_hex64::read(funding, 64 << 10).map_err(error)?).map_err(error)?;
    let address = kaspa_txscript::extract_script_pub_key_address(&input.output.script_public_key, node.params.prefix()).map_err(error)?;
    let available = wallet::page_all(node, &address).await?;
    if !available.iter().any(|u| u.selectable() && u.outpoint == input.point && u.amount == input.output.value
        && u.entry.script_public_key == input.output.script_public_key && u.entry.block_daa_score == input.accepting_daa) {
        return Err(error("fee input differs from a spendable wallet output"));
    }
    let pending = node.client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(error)?;
    let point = kaspa_rpc_core::RpcTransactionOutpoint::from(input.point);
    if pending.iter().flat_map(|group| group.sending.iter().chain(&group.receiving))
        .any(|entry| entry.transaction.inputs.iter().any(|tx_input| tx_input.previous_outpoint == point)) {
        return Err(error("fee input already spent by a pending transaction"));
    }
    Ok(input)
}

/// Authenticate the pinned state and ensure its committing header is still selected.
pub(crate) async fn selected_carriage(
    node: &wallet::NodeView, pinned: Hash64,
) -> Result<(kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, kaspa_rpc_core::RpcHeader), CliError> {
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pinned)
        .await.map_err(error)?;
    let header = selected_carriage_header(node, pinned, view.parent, view.committed_root).await?;
    Ok((view, header))
}

async fn selected_carriage_header(
    node: &wallet::NodeView, pinned: Hash64, parent: Hash64, committed_root: Hash64,
) -> Result<kaspa_rpc_core::RpcHeader, CliError> {
    let block = node.client.get_block(pinned, false).await.map_err(error)?;
    if block.header.hash != pinned || block.header.palw_state_root != committed_root
        || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == pinned && v.selected_parent_hash == parent) {
        return Err(error("paid operation carriage differs from the pinned selected header"));
    }
    Ok(block.header)
}

pub(crate) async fn check_paid_profile(node: &wallet::NodeView) -> CliResult {
    if !node.client.get_server_info().await.map_err(error)?.is_synced {
        return Err(error("paid operation requires a synchronized node"));
    }
    let status = node.client.get_palw_node_status().await.map_err(error)?;
    if status.genesis_hash != node.params.genesis.hash.to_string()
        || status.consensus_params_id != node.params.consensus_params_id().to_string()
        || status.consensus_schedule_id != node.params.consensus_schedule_id().to_string() {
        return Err(error("running node and paid operation use different consensus profiles; check --override-params-file"));
    }
    Ok(())
}

/// Use the current sink when preparing a funded MAD2 proposal or quorum.
pub(crate) async fn mad2_intake_carriage(
    node: &wallet::NodeView, pinned: Hash64,
) -> Result<(kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, kaspa_rpc_core::RpcHeader), CliError> {
    check_paid_profile(node).await?;
    let carriage = selected_carriage(node, pinned).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("MAD2 packet preparation requires the current selected sink"));
    }
    Ok(carriage)
}

/// Resolve each signed service bond at the same sink as the selected carriage.
async fn check_enrollment_at_sink(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    sink: Hash64, daa: u64, transactions: &[Transaction],
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::mad2_authority;
    let mut values = std::collections::HashMap::new();
    if node.params.public_model_profile_at(daa).is_some() {
        let payload = transactions.iter().find(|tx| tx.payload.starts_with(mad2_authority::BOND_CONSENT_TAG))
            .ok_or_else(|| error("missing signed committee bond consents"))?;
        let points = mad2_authority::consent_outpoints(&payload.payload).ok_or_else(|| error("malformed committee bond consents"))?;
        for batch in points.chunks(64) {
            let outpoints: Vec<_> = batch.iter().map(|point| format!("{}:{}", point.transaction_id, point.index)).collect();
            let read = node.client.get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest {
                reserve_blocks: Vec::new(), outpoints: outpoints.clone(),
            }).await.map_err(error)?;
            if !read.available || read.sink != sink.to_string() || read.outpoints.len() != outpoints.len() {
                return Err(error("unavailable committee bond view at selected sink"));
            }
            for ((point, expected), entry) in batch.iter().zip(outpoints).zip(read.outpoints) {
                if entry.outpoint != expected || !entry.present || values.insert(*point, entry.amount).is_some() {
                    return Err(error("missing or duplicate committee bond UTXO"));
                }
            }
        }
    }
    misaka_cli::mad2_enrollment::check_signed_enrollment(&node.params, state, daa, transactions, |point| values.get(point).copied())
        .map_err(error)
}

pub async fn fund_mad2_service_bonds(ctx: &Ctx, pinned: Hash64, manifest: &Path, signatures: &Path,
    funding: &Path, output: &Path) -> CliResult {
    use kaspa_consensus_core::{config::Config, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
    let node = wallet::connect(ctx).await?;
    let (view, head) = mad2_intake_carriage(&node, pinned).await?;
    let (enrollment, payload) = misaka_cli::mad2_enrollment::service::payload(
        &node.params, &view.state, head.daa_score, manifest, signatures,
    ).map_err(error)?;
    let input = spendable_fee_input(&node, funding).await?;
    misaka_cli::paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
    let amount = input.output.value;
    let transaction = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    // The enrollment body here identifies the roster for validation. Only the real registrant-funded
    // transaction will be included in the enrollment packet.
    let enrollment = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, enrollment);
    check_enrollment_at_sink(&node, &view.state, pinned, head.daa_score, &[enrollment, native.clone()]).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("committee tip changed")); }
    let fee = amount.checked_sub(native.outputs.first().ok_or_else(|| error("missing change"))?.value)
        .ok_or_else(|| error("invalid service bond carrier change"))?;
    write_new_json(output, &transaction)?;
    println!("{}", serde_json::json!({"transactionId":native.id(),"feeSompi":fee,"outputTransaction":output}));
    Ok(())
}

pub async fn fund_mad2_enrollment(
    ctx: &Ctx, pinned: Hash64, manifest: &Path, class: Hash64, expected_container_root: Hash64, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_tir_container_v1::palw_tir_container_registrant_v1};
    use misaka_cli::{mad2_enrollment, paid_hex64};
    if !ctx.paid_network_selected() {
        return Err(error("MAD2 enrollment requires a public network profile"));
    }
    let node = wallet::connect(ctx).await?;
    let (view, head) = mad2_intake_carriage(&node, pinned).await?;
    if !node.params.palw_current_protocol_active_at(head.daa_score) || !node.params.palw_common_admission_active_at(head.daa_score) {
        return Err(error("market migration and common admission must be active before funding"));
    }
    let review = mad2_enrollment::review_at(&node.params, &view.state, head.daa_score, manifest, Some(class)).map_err(error)?;
    if !review.enrollment_ready {
        return Err(error(format!("MAD2 enrollment unavailable: {}", review.report)));
    }
    let bound = kaspa_consensus_core::palw_tir_container_v1::palw_tir_bound_container_v1(&view.state, class)
        .ok_or_else(|| error("model container binding has not been accepted"))?;
    if bound.container_root != expected_container_root {
        return Err(error("selected model container differs from the expected binding"));
    }
    let input = spendable_fee_input(&node, funding).await?;
    paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
    let payer = match palw_tir_container_registrant_v1(&view.state, &class).map_err(error)? {
        Some((_, bond)) => bond.pubkey.as_slice(),
        #[cfg(feature = "paid-devnet")]
        None if view.state.class(&class).is_some_and(|row| row.registrant_bond.is_none()) => {
            node.params.paid_devnet_manifest().and_then(|m| m.model_enrollment_payer(class))
                .ok_or_else(|| error("missing active model registrant"))?
        }
        None => return Err(error("missing active model registrant")),
    };
    let address = kaspa_addresses::Address::new(node.params.prefix(), kaspa_addresses::Version::PubKeyHashMlDsa87,
        &kaspa_hashes::blake2b_512_address_payload(payer).as_bytes());
    if kaspa_txscript::extract_script_pub_key_address(&input.output.script_public_key, node.params.prefix()).map_err(error)? != address
        || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("registrant fee address or selected tip differs"));
    }
    let amount = input.output.value;
    let tx = paid_hex64::fund(&Config::new(node.params.clone()), input, review.payload).map_err(error)?;
    let change = tx.outputs.first().ok_or_else(|| error("missing enrollment change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid enrollment change"))?;
    let id = Transaction::try_from(tx.clone()).map_err(error)?.id();
    let mut transactions = vec![tx];
    transactions.extend(review.bond_consent);
    let native = transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    check_enrollment_at_sink(&node, &view.state, pinned, head.daa_score, &native).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during committee enrollment review"));
    }
    save(output, pinned, node.params.genesis.hash, &serde_json::json!({"point":view.parent,"transactions":transactions}))?;
    println!("{}", serde_json::json!({"transactionId":id,"committeeConsentTransactionId":native.get(1).map(Transaction::id),
        "feeSompi":fee,"payer":address.to_string(),"class":class,"containerRoot":expected_container_root,"pinnedBlock":pinned,"packet":output}));
    Ok(())
}

pub async fn review_tb1_recovery(ctx: &Ctx, pinned: Hash64, approved: Hash64, expected_transaction: Option<Hash64>) -> CliResult {
    use kaspa_consensus_core::palw_tb1::common_rebootstrap;
    let node = wallet::connect(ctx).await?;
    let (view, _) = selected_carriage(&node, pinned).await?;
    let receipt = view.state.tb1_common_initial_recovery().map_err(error)?
        .ok_or_else(|| error("missing initial common recovery receipt"))?;
    let duty = receipt.terms.assignment();
    let keys = view.state.tb1_initial_successor_keys(duty).map_err(error)?
        .ok_or_else(|| error("missing initial successor key commitments"))?;
    let body = borsh::to_vec(&(&receipt.terms, keys)).map_err(error)?;
    if common_rebootstrap::approval_id(common_rebootstrap::KEY_BOUND_DOMAIN, &body) != approved
        || view.state.tb1_cohort_authority(duty).map_err(error)? != Some(approved) {
        return Err(error("selected recovery terms and seat keys differ from the approved assignment"));
    }
    let certificate = view.state.tb1_cohort_certificate(duty).map_err(error)?
        .ok_or_else(|| error("missing initial recovery certificate"))?;
    let block = node.client.get_block(receipt.block, expected_transaction.is_some()).await.map_err(error)?;
    if !block.verbose_data.as_ref().is_some_and(|v| v.is_chain_block && v.hash == receipt.block && v.selected_parent_hash == receipt.parent) {
        return Err(error("recovery receipt differs from the selected chain"));
    }
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    if kaspa_consensus_core::hashing::header::hash(&header) != receipt.block
        || !header.direct_parents().contains(&receipt.parent) {
        return Err(error("recovery receipt differs from the inclusion header"));
    }
    if let Some(expected) = expected_transaction {
        let body = kaspa_consensus_core::block::Block::try_from(block).map_err(error)?;
        kaspa_consensus_core::palw_tb1::verify_accepted_body(&body, receipt.block)
            .map_err(|why| error(format!("invalid recovery block body: {why:?}")))?;
        let mut carriers = body.transactions.iter().filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE);
        let tx = carriers.next().ok_or_else(|| error("recovery block has no lifecycle transaction"))?;
        if carriers.next().is_some() || tx.id() != expected || tx.payload != certificate {
            return Err(error("recovery block differs from the funded transaction or retained certificate"));
        }
    }
    let (authority, _) = common_rebootstrap::key_bound_signed_preview(
        &certificate, &node.params, header.daa_score, header.blue_score,
    ).map_err(error)?;
    if authority != approved { return Err(error("stored predecessor quorum signed a different recovery")); }
    selected_carriage_header(&node, pinned, view.parent, view.committed_root).await?;
    println!("{}", serde_json::json!({
        "approvedAssignment":approved, "dutyAssignment":duty, "successorKeyCommitments":keys,
        "verifiedRecoveryTransaction":expected_transaction, "recoveryBlock":receipt.block, "recoveryDaa":header.daa_score, "recoveryBlue":header.blue_score,
        "pinnedBlock":pinned, "stateParent":view.parent, "palwCommitment":view.committed_root,
    }));
    Ok(())
}

pub async fn fund_tb1_recovery(
    ctx: &Ctx, pinned: Hash64, port: u16, approved: Hash64, certificate: &Path, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_state_v2::PalwBondKeyV2, palw_tb1::common_rebootstrap};
    use misaka_cli::paid_hex64;
    if !ctx.paid_network_selected() {
        return Err(error("initial TB1 recovery funding requires a paid network"));
    }
    let node = wallet::connect(ctx).await?;
    let (view, header) = selected_carriage(&node, pinned).await?;
    let input = spendable_fee_input(&node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() {
        return Err(error("use a separate fee UTXO outside registered bonds"));
    }
    let payload = paid_hex64::read(certificate, common_rebootstrap::MAX_FUNDING_CARRIER_BYTES).map_err(error)?;
    if !payload.starts_with(common_rebootstrap::KEY_BOUND_TAG) {
        return Err(error("initial recovery requires a successor-key-bound certificate"));
    }
    misaka_palw_remote::tb1_exposure::recovery_review::review_common_recovery_funding(
        port, &node.params, pinned, header.daa_score, header.blue_score, &payload, approved,
        input.point, &input.output.script_public_key, input.output.value, input.accepting_daa,
    ).await.map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed before signing the recovery fee"));
    }
    let source = input.point;
    let amount = input.output.value;
    let transaction = paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing recovery fee change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid recovery fee change"))?;
    let packet = serde_json::json!({"point":view.parent,"transactions":[transaction]});
    save(output, pinned, node.params.genesis.hash, &packet)?;
    println!("{}", serde_json::json!({"assignment":approved,"pinnedBlock":pinned,"sourceParent":view.parent,
        "transactionId":native.id(),"fundingOutpoint":source,"feeSompi":fee,"packet":output}));
    Ok(())
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Tb1ReleaseStage { Freeze, Batch, Reference }

pub async fn fund_tb1_release(
    ctx: &Ctx, stage: Tb1ReleaseStage, pinned: Hash64, purpose: &str, close: Hash64, batch_block: Option<Hash64>,
    files: &[std::path::PathBuf], funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::{rebootstrap::RecoveryPurpose, release_batch_carrier::COMMON_BATCH_TAG};
    let node = wallet::connect(ctx).await?;
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pinned).await.map_err(error)?;
    if !node.params.palw_tb1_common_roles_active_at(view.parent_daa) {
        return Err(error("common TB1 duties are inactive"));
    }
    let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or_else(|| error("unknown TB1 purpose"))?;
    if matches!(stage, Tb1ReleaseStage::Reference) != batch_block.is_some() {
        return Err(error("--batch-block is required exclusively for the reference stage"));
    }
    let payload = match stage {
        Tb1ReleaseStage::Freeze => misaka_cli::tb1_release::freeze_payload(&node.params, &view.state, purpose, close, files).map_err(error)?,
        Tb1ReleaseStage::Batch | Tb1ReleaseStage::Reference => {
            let batch = misaka_cli::tb1_release::batch_payload(&node.params, &view.state, purpose, close, files).map_err(error)?;
            if !batch.starts_with(COMMON_BATCH_TAG) { return Err(error("expected a common-duty release batch")); }
            if let Some(id) = batch_block {
                use kaspa_consensus_core::palw_tb1::{
                    publication::{ExecCertificateReference, PanelCertificateReference},
                    release_batch_carrier::matches_common_batch,
                };
                let reference = match purpose {
                    RecoveryPurpose::Exec => ExecCertificateReference { close, batch: id }.encode(),
                    RecoveryPurpose::Panel => PanelCertificateReference { close, batch: id }.encode(),
                    RecoveryPurpose::Role => {
                        use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
                        let source = RoleSource::selected(&view.state).map_err(error)?.ok_or_else(|| error("missing ROLE source"))?;
                        let freeze = view.state.tb1_common_role_freeze(source.round()).map_err(error)?
                            .ok_or_else(|| error("missing ROLE freeze"))?;
                        if freeze.block != close || freeze.round != source.round() {
                            return Err(error("batch does not refer to the selected ROLE freeze"));
                        }
                        [b"TB1CRA01".as_slice(), freeze.ready_cut.as_byte_slice(), id.as_byte_slice()].concat()
                    }
                };
                let mined = node.client.get_block(id, true).await.map_err(error)?;
                if !mined.verbose_data.as_ref().is_some_and(|v| v.is_chain_block && v.hash == id) {
                    return Err(error("release batch is outside the selected chain"));
                }
                let native = kaspa_consensus_core::block::Block::try_from(mined).map_err(error)?;
                if !matches_common_batch(&native, id, &batch) {
                    return Err(error("mined body or coinbase differs from the authenticated batch"));
                }
                let prior = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, id)
                    .await.map_err(error)?;
                let original = misaka_cli::tb1_release::batch_payload(&node.params, &prior.state, purpose, close, files).map_err(error)?;
                if original != batch {
                    return Err(error("batch parent and selected state disagree about the release"));
                }
                reference
            } else {
                batch
            }
        }
    };
    save_tb1_control(&node, &view, pinned, serde_json::json!({"close":close,"purpose":purpose.name()}), payload, funding, output).await
}

pub async fn fund_tb1_epoch_start(
    ctx: &Ctx, pinned: Hash64, successor: Hash64, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::{
        common_role::handover::{Handover, TAG, authorization::Statement},
        stage_capacity::Allocation,
    };
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    if !node.params.palw_tb1_common_roles_active_at(head.daa_score) {
        return Err(error("common TB1 duties are inactive"));
    }
    let (statement, opening) = Statement::certified_opening(&node.params, &view.state, successor).map_err(error)?;
    let mut payload = TAG.to_vec();
    payload.extend_from_slice(statement.role_round.as_byte_slice());
    borsh::to_writer(&mut payload, &opening).map_err(error)?;
    let receipt = Handover::open(&view.state, pinned, view.parent, head.blue_score, head.daa_score, &payload)
        .map_err(error)?.ok_or_else(|| error("successor opening is outside its start window or duty keys differ"))?;
    if receipt.assignment != statement.freeze || receipt.epoch_number != statement.generation {
        return Err(error("selected handover differs from the certified assignment or generation"));
    }
    let duty = view.state.tb1_common_service_duty(receipt.assignment).map_err(error)?
        .ok_or_else(|| error("missing successor duty"))?;
    if Allocation::check(&node.params, &view.state, receipt.assignment, &receipt.plan, head.blue_score,
        head.daa_score, duty.evidence_until_exclusive).map_err(error)?.is_none() {
        return Err(error("successor plan cannot reserve its stage capacity"));
    }
    let review = serde_json::json!({"successorAuthority":successor,"generation":receipt.epoch_number,
        "assignment":receipt.assignment,"sourceRound":receipt.source_round,"successorRound":receipt.round()});
    save_tb1_control(&node, &view, pinned, review, payload, funding, output).await
}

pub async fn fund_tb1_handover(
    ctx: &Ctx, pinned: Hash64, successor: Hash64, certificate: &Path, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::{CERTIFICATE_BYTES, TAG};
    let packet = misaka_cli::paid_hex64::read(certificate, CERTIFICATE_BYTES).map_err(error)?;
    if packet.len() != CERTIFICATE_BYTES || !packet.starts_with(TAG) {
        return Err(error("expected a complete signed common ROLE handover certificate"));
    }
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-handover-preview".into(), key: format!("{pinned}/{}", faster_hex::hex_string(&packet)),
    }).await.map_err(error)?;
    let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
    if !response.available || !response.found || response.now_daa != head.daa_score
        || review["point"] != pinned.to_string() || review["successorAuthority"] != successor.to_string() {
        return Err(error("handover is ineligible or differs from the requested tip or successor"));
    }
    save_tb1_control(&node, &view, pinned, review, packet, funding, output).await
}

pub async fn fund_tb1_role_freeze(ctx: &Ctx, pinned: Hash64, terms: Option<&Path>, funding: &Path, output: &Path) -> CliResult {
    use kaspa_consensus_core::palw_tb1::common_role::{CommonRoleTerms, RoleSource};
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let source = RoleSource::selected(&view.state).map_err(error)?.ok_or_else(|| error("missing selected ROLE source"))?;
    let round = source.round();
    let schedule = source.schedule();
    if !node.params.palw_tb1_common_roles_active_at(head.daa_score)
        || head.blue_score < schedule.vss_and_freeze_blue[4] || head.blue_score >= schedule.vss_and_freeze_blue[5]
        || head.daa_score >= schedule.release_from_daa || view.state.tb1_common_role_freeze(round).map_err(error)?.is_some()
        || view.state.tb1_common_role_assignment(round).map_err(error)?.is_some() {
        return Err(error("selected ROLE round is outside the candidate freeze window or already closed"));
    }
    let terms: CommonRoleTerms = if let Some(path) = terms {
        serde_json::from_slice(&misaka_cli::paid_hex64::read(path, node.params.max_block_mass as usize)
            .map_err(error)?).map_err(error)?
    } else {
        let handover = view.state.tb1_common_handover(round).map_err(error)?
            .ok_or_else(|| error("initial ROLE freeze requires the committed --terms JSON"))?;
        if handover.round() != round || handover.assignment != source.plan_id() {
            return Err(error("selected handover differs from the current ROLE source"));
        }
        let predecessor = view.state.tb1_common_role_freeze(handover.source_round).map_err(error)?
            .ok_or_else(|| error("missing predecessor ROLE freeze"))?;
        if predecessor.round != handover.source_round || predecessor.id() != handover.assignment {
            return Err(error("predecessor freeze differs from the selected assignment"));
        }
        handover.opening.successor(&predecessor.terms)
            .ok_or_else(|| error("invalid selected ROLE continuation"))?.1
    };
    terms.check_candidate_storage(&node.params).map_err(error)?;
    if terms.policy_root() != schedule.freeze_policy {
        return Err(error("ROLE terms differ from the selected freeze policy"));
    }
    let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-successor-ready".into(), key: "ROLE/selected".into(),
    }).await.map_err(error)?;
    if !response.available || !response.found || response.now_daa != head.daa_score {
        return Err(error("ROLE Ready cut unavailable at the pinned DAA"));
    }
    let cut = qualified_ready_cut(&response.view_json, pinned, "ROLE", round)?;
    let mut payload = b"TB1CRF01".to_vec();
    payload.extend_from_slice(cut.as_byte_slice());
    borsh::to_writer(&mut payload, &terms).map_err(error)?;
    save_tb1_control(&node, &view, pinned, serde_json::json!({"readyCut":cut,"round":round,"purpose":"ROLE"}), payload, funding, output).await
}

async fn save_tb1_control(
    node: &wallet::NodeView, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    pinned: Hash64, mut report: serde_json::Value, payload: Vec<u8>, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_state_v2::PalwBondKeyV2};
    let input = spendable_fee_input(node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("fee output is a registered bond or the selected tip changed"));
    }
    let amount = input.output.value;
    let transaction = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing TB1 control change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid TB1 control change"))?;
    save(output, pinned, node.params.genesis.hash, &serde_json::json!({"point":view.parent,"transactions":[transaction]}))?;
    report["pinnedBlock"] = serde_json::json!(pinned);
    report["transactionId"] = serde_json::json!(native.id());
    report["feeSompi"] = serde_json::json!(fee);
    report["packet"] = serde_json::json!(output);
    println!("{report}");
    Ok(())
}

fn qualified_ready_cut(json: &str, tip: Hash64, purpose: &str, round: Hash64) -> Result<Hash64, CliError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Report {
        selected_tip: Hash64,
        purpose: String,
        round_ref: Hash64,
        dealer_quorum_met: bool,
        ready_cut: Hash64,
    }
    let report: Report = serde_json::from_str(json).map_err(error)?;
    if report.selected_tip != tip || report.purpose != purpose || report.round_ref != round || !report.dealer_quorum_met {
        return Err(error(format!("{purpose} Ready quorum unavailable for the selected assignment")));
    }
    Ok(report.ready_cut)
}

/// Only the joint control is funded here. The accepting node reconstructs both cuts.
pub async fn fund_tb1_joint_ready(ctx: &Ctx, pinned: Hash64, assignment: Hash64, funding: &Path, output: &Path) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_state_v2::PalwBondKeyV2,
        palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::{CommonVssEpoch, COMMON_JOINT_TAG}}};
    let node = wallet::connect(ctx).await?;
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pinned)
        .await.map_err(error)?;
    let head = node.client.get_block(pinned, false).await.map_err(error)?.header;
    let epoch = CommonVssEpoch::from_state(&view.state).map_err(error)?.ok_or_else(|| error("missing selected common keys"))?;
    let [exec, panel, _] = &epoch.plan.rounds;
    if head.hash != pinned || head.palw_state_root != view.committed_root || epoch.assignment != assignment
        || !node.params.palw_tb1_common_roles_active_at(head.daa_score)
        || head.blue_score < exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
        || exec.vss_and_freeze_blue[5].saturating_sub(head.blue_score) < 2 || head.daa_score >= exec.release_from_daa {
        return Err(error("joint Ready differs from the selected assignment or its inclusion window"));
    }
    let existing = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-successor-joint-ready".into(), key: pinned.to_string(),
    }).await.map_err(error)?;
    let status: serde_json::Value = serde_json::from_str(&existing.view_json).map_err(error)?;
    if !existing.available || existing.now_daa != head.daa_score || existing.found
        || status["point"] != pinned.to_string() || status.get("jointReady") != Some(&serde_json::Value::Null) {
        return Err(error("joint Ready already recorded or its selected state is unavailable"));
    }
    let mut cuts = Vec::new();
    for purpose in [RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
        let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-successor-ready".into(), key: format!("{}/selected", purpose.name()),
        }).await.map_err(error)?;
        if !response.available || !response.found || response.now_daa != head.daa_score {
            return Err(error(format!("{} Ready unavailable at the pinned DAA", purpose.name())));
        }
        cuts.push(qualified_ready_cut(&response.view_json, pinned, purpose.name(), epoch.round_ref(purpose))?);
    }
    let input = spendable_fee_input(&node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("fee output is a registered bond or the selected tip changed"));
    }
    let amount = input.output.value;
    let payload = [COMMON_JOINT_TAG.as_slice(), assignment.as_byte_slice()].concat();
    let transaction = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing joint Ready change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid joint Ready change"))?;
    let packet = serde_json::json!({"point":view.parent,"transactions":[transaction]});
    save(output, pinned, node.params.genesis.hash, &packet)?;
    println!("{}", serde_json::json!({"assignment":assignment,"execReadyCut":cuts[0],"panelReadyCut":cuts[1],
        "pinnedBlock":pinned,"transactionId":native.id(),"feeSompi":fee,"packet":output}));
    Ok(())
}

pub async fn fund_tb1_vss(
    ctx: &Ctx, pinned: Hash64, purpose: &str, preceding_cut: Hash64, signed_vss: &Path, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_state_v2::PalwBondKeyV2, palw_tb1::{
        rebootstrap::RecoveryPurpose, vss_public::{funding::{check_packet, MAX_PACKET_BYTES}, successor_ready::CommonVssEpoch},
    }};
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    if !node.params.palw_tb1_common_roles_active_at(view.parent_daa) {
        return Err(error("common TB1 duties are inactive"));
    }
    let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or_else(|| error("unknown TB1 purpose"))?;
    let epoch = CommonVssEpoch::from_state(&view.state).map_err(error)?.ok_or_else(|| error("missing common operational keys"))?;
    let payload = misaka_cli::paid_hex64::read(signed_vss, MAX_PACKET_BYTES).map_err(error)?;
    let (dealer, sender, phase) = check_packet(&payload, &epoch, purpose, head.blue_score, pinned, preceding_cut)
        .ok_or_else(|| error("invalid common VSS packet, phase window, signer or preceding cut"))?;
    let cut = node.client.get_block(preceding_cut, false).await.map_err(error)?;
    let expected_blue = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[usize::from(phase)];
    if cut.header.hash != preceding_cut || cut.header.blue_score != expected_blue
        || !cut.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == preceding_cut) {
        return Err(error("VSS packet names a different selected phase boundary"));
    }
    let input = spendable_fee_input(&node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("fee output is a registered bond or the selected tip changed"));
    }
    let amount = input.output.value;
    let tx = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(tx.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing VSS change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid VSS change"))?;
    save(output, pinned, node.params.genesis.hash, &serde_json::json!({"point":view.parent,"transactions":[tx]}))?;
    println!("{}", serde_json::json!({"round":epoch.round_ref(purpose),"purpose":purpose.name(),"precedingCut":preceding_cut,
        "phase":phase,"dealer":dealer,"sender":sender,"transactionId":native.id(),"feeSompi":fee,"packet":output}));
    Ok(())
}

fn panel_policy_context(params: &kaspa_consensus_core::config::params::Params, daa: u64)
    -> Result<(Hash64, [u8; 64]), CliError> {
    let policy = params.palw_tb1_panel_policy_at(daa).ok_or_else(|| error("inactive PANEL policy"))?;
    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(), Some(params.genesis.hash),
    );
    Ok((policy, chain.as_bytes()))
}

async fn selected_panel_intake(
    node: &wallet::NodeView, head: &kaspa_rpc_core::RpcHeader, close: Hash64, daa: u64, packet: Option<&[u8]>,
) -> Result<kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake, CliError> {
    use kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake;
    let exec = node.client.get_block(close, false).await.map_err(error)?.header;
    if exec.hash != close || exec.daa_score > daa { return Err(error("invalid PANEL registration header")); }
    let (policy, _) = panel_policy_context(&node.params, exec.daa_score)?;
    let mut key = format!("{}/{close}/{daa}", head.hash);
    if let Some(bytes) = packet {
        if bytes.is_empty() { return Err(error("empty signed PANEL close")); }
        key.push('/');
        key.push_str(&faster_hex::hex_string(bytes));
    }
    let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-common-panel-intake".into(), key,
    }).await.map_err(error)?;
    if !response.available || !response.found || response.now_daa != head.daa_score {
        return Err(error("selected PANEL intake unavailable"));
    }
    let review: SelectedPanelIntake = serde_json::from_str(&response.view_json).map_err(error)?;
    if review.tip != head.hash || review.tip_daa != head.daa_score || review.close != close
        || review.policy != policy || review.review_daa != daa || review.target_blue <= head.blue_score
        || review.assignments.is_some() != packet.is_some() {
        return Err(error("PANEL intake review differs from the selected header or requested policy"));
    }
    Ok(review)
}

pub async fn review_panel_intake(ctx: &Ctx, pinned: Hash64, close: Hash64) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let head = node.client.get_block(pinned, false).await.map_err(error)?.header;
    if head.hash != pinned { return Err(error("wrong PANEL review header")); }
    let review = selected_panel_intake(&node, &head, close, head.daa_score, None).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("PANEL intake changed")); }
    let originals: Vec<_> = review.rows.into_iter().map(|(slot, claim, row)| serde_json::json!({
        "slot":slot, "claim":claim, "originalBlock":row.original_block, "deadlineDaa":row.deadline,
        "registration":row.registration, "fundingRef":row.funding_ref,
    })).collect();
    println!("{}", serde_json::json!({"pinnedBlock":pinned,"stateParent":pinned,"execClose":close,
        "policy":review.policy,"closeBlueScore":review.target_blue,"originals":originals}));
    Ok(())
}

pub async fn review_g14_claim(ctx: &Ctx, pinned: Hash64, claim: Hash64, require_original: bool, final_marker: Option<Hash64>) -> CliResult {
    use kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome;
    let node = wallet::connect(ctx).await?;
    let (view, _) = selected_carriage(&node, pinned).await?;
    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
    );
    let original = view.state.qf1_original_receipt(claim);
    let admission_daa = if require_original {
        let (block, deadline) = original.ok_or_else(|| error("no Original receipt for this Claim at the selected state parent"))?;
        let rpc = node.client.get_block(block, false).await.map_err(error)?;
        let header = kaspa_consensus_core::header::Header::try_from(&rpc.header).map_err(error)?;
        if kaspa_consensus_core::hashing::header::hash(&header) != block || header.daa_score >= deadline
            || header.daa_score > view.parent_daa {
            return Err(error("Original admission header differs from the receipt or its DAA window"));
        }
        Some(header.daa_score)
    } else {
        None
    };
    let panel = view.state.qf1_bound_panel_draw(chain.as_bytes(), claim, view.parent)
        .map(|draw| serde_json::json!({
            "originalBlock": draw.original_block, "certificate": draw.certificate,
            "duty": Hash64::from_bytes(draw.duty), "selected": draw.selected, "deadlineDaa": draw.deadline,
        }));
    let court = view.state.qf1_court_outcome(claim).map(|outcome| match outcome {
        Qf1CourtOutcome::Pending => "pending",
        Qf1CourtOutcome::Unverified => "unverified",
        Qf1CourtOutcome::Refuted => "refuted",
        Qf1CourtOutcome::ReplayVerified => "replayVerified",
    });
    let final_receipt = if let Some(marker) = final_marker {
        let receipt = view.state.fow1_public_final_receipt(&marker.as_bytes())
            .ok_or_else(|| error("public Final marker has no receipt at the selected state parent"))?;
        if receipt.claim != claim {
            return Err(error("public Final receipt belongs to a different Claim"));
        }
        Some(serde_json::json!({
            "marker": marker, "claim": receipt.claim, "finalDaa": receipt.final_daa,
            "approvalBlock": receipt.approval, "actor": receipt.actor, "duty": Hash64::from_bytes(receipt.duty),
            "minerBond": receipt.miner.0, "payout": receipt.payout,
        }))
    } else {
        None
    };
    selected_carriage_header(&node, pinned, view.parent, view.committed_root).await?;
    println!("{}", serde_json::json!({
        "pinnedBlock": pinned, "stateParent": view.parent, "stateParentDaa": view.parent_daa,
        "palwCommitment": view.committed_root, "parentStateRoot": view.state_root, "claim": claim,
        "original": original.map(|(block, deadline)| serde_json::json!({"block": block, "deadlineDaa": deadline})),
        "originalAdmissionDaa": admission_daa,
        "panel": panel, "approvalBlock": view.state.qf1_panel_approval_block(claim), "courtOutcome": court, "publicFinalReceipt": final_receipt,
    }));
    Ok(())
}

pub async fn prepare_panel_assignments(
    ctx: &Ctx, pinned: Hash64, close: Hash64, materials: &Path, provider_seed: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::panel_policy::{MATERIAL_DOMAIN, public_panel_policy_by_id};
    use libcrux_ml_dsa::ml_dsa_87;
    use misaka_cli::paid_hex64::{randomness, read, seed};
    use std::io::Write;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Material { claim: Hash64, original_block: Hash64, material: Hash64 }

    let node = wallet::connect(ctx).await?;
    let head = node.client.get_block(pinned, false).await.map_err(error)?.header;
    if head.hash != pinned { return Err(error("wrong PANEL signing header")); }
    let (_, chain) = panel_policy_context(&node.params, head.daa_score)?;
    let review = selected_panel_intake(&node, &head, close, head.daa_score, None).await?;
    let policy = public_panel_policy_by_id(&node.params, review.policy).map_err(error)?;
    let intake = review.rows;
    let supplied: Vec<Material> = serde_json::from_slice(&read(materials, 64 << 10).map_err(error)?).map_err(error)?;
    if supplied.len() != intake.len()
        || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("PANEL policy, assignment count or selected tip differs"));
    }
    let signer = ml_dsa_87::generate_key_pair(seed(provider_seed).map_err(error)?);
    if signer.verification_key.as_slice() != policy.material_provider.as_slice() {
        return Err(error("PANEL provider key differs from the selected policy"));
    }
    let mut signatures = Vec::new();
    for (item, (_, claim, row)) in supplied.into_iter().zip(intake) {
        if claim != item.claim || row.original_block != item.original_block || item.material == Hash64::default() {
            return Err(error("material differs from the ordered live Original"));
        }
        let msg = policy.material_message(chain, close, claim, &row, item.material);
        let sig = ml_dsa_87::sign(&signer.signing_key, &msg, MATERIAL_DOMAIN, randomness().map_err(error)?)
            .map_err(|_| error("PANEL material signature failed"))?;
        signatures.push((item.material, sig));
    }
    let rows: Vec<_> = signatures.iter().map(|(material, sig)| (*material, sig)).collect();
    let packet = policy.carrier(close, &rows);
    let target = selected_panel_intake(&node, &head, close, head.daa_score, Some(&packet)).await?.target_blue;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("PANEL intake changed")); }
    let dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
    staged.write_all(&packet).map_err(error)?;
    staged.as_file().sync_all().map_err(error)?;
    staged.persist_noclobber(output).map_err(error)?;
    File::open(dir).and_then(|dir| dir.sync_all()).map_err(error)?;
    println!("{}", serde_json::json!({"execClose":close,"originals":rows.len(),"closeBlueScore":target,"output":output}));
    Ok(())
}

pub async fn fund_panel_close(ctx: &Ctx, pinned: Hash64, signed: &Path, funding: &Path, output: &Path) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_tb1::panel_policy::PANEL_CLOSE_TAG};
    use misaka_cli::paid_hex64;
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let payload = paid_hex64::read(signed, 128 << 10).map_err(error)?;
    let (id, _) = payload.strip_prefix(PANEL_CLOSE_TAG).and_then(|p| p.split_first_chunk::<64>())
        .ok_or_else(|| error("invalid signed common PANEL close"))?;
    let close = Hash64::from_bytes(*id);
    let review = selected_panel_intake(&node, &head, close, head.daa_score, Some(&payload)).await?;
    let target = review.target_blue;
    let assignments = review.assignments.ok_or_else(|| error("missing signed PANEL assignments"))?;
    let input = spendable_fee_input(&node, funding).await?;
    paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("PANEL intake changed")); }
    let tx = paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let packet = serde_json::json!({"point":view.parent,"commonPanelExecClose":close,"assignments":assignments,
        "closeBlueScore":target,"transactions":[tx]});
    save(output, pinned, node.params.genesis.hash, &packet)?;
    println!("{packet}");
    Ok(())
}

pub async fn fund_tb1_ready(
    ctx: &Ctx, pinned: Hash64, purpose: &str, ready: &Path, funding: &Path, output: &Path,
) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pinned)
        .await.map_err(error)?;
    let block = node.client.get_block(pinned, false).await.map_err(error)?;
    let input = spendable_fee_input(&node, funding).await?;
    if block.header.hash != pinned || block.header.palw_state_root != view.committed_root
        || !block.verbose_data.is_some_and(|v| v.hash == pinned && v.is_chain_block && v.selected_parent_hash == view.parent)
        || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("signed Ready requires a current selected sink and its committed parent state"));
    }
    let (blue, daa) = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &block.header, &input).await.map_err(error)?;
    let packet = misaka_cli::paid_hex64::prepare_tb1_ready_at(&node.params, &view.state, blue, daa, purpose, ready, input)
        .map_err(error)?;
    save(output, pinned, node.params.genesis.hash, &packet)?;
    println!("{packet}");
    Ok(())
}

fn schedule_body(path:&Path)->Result<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlanBody,CliError> {
    borsh::from_slice(&misaka_cli::paid_hex64::read(path,16*1024).map_err(error)?).map_err(error)
}

pub async fn prove_schedule_channel(ctx:&Ctx,pinned:Hash64,path:&Path,seat:u8,custody:&Path,output:&Path)->CliResult {
    use std::io::Write;
    let body=schedule_body(path)?;
    let node=wallet::connect(ctx).await?;
    let (view,_)=selected_carriage(&node,pinned).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink!=pinned {return Err(error("SCHEDULE enrollment tip changed"));}
    let proofs=misaka_palw_remote::tb1_exposure::common_keys::sign_schedule_enrollment(&node.params,&view.state,&body,seat,custody).map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink!=pinned {return Err(error("SCHEDULE enrollment tip changed"));}
    persist_new(output,|file|file.write_all(&proofs).map_err(error))?;
    println!("{}",serde_json::json!({"assignment":body.assignment,"seat":seat,"pinnedBlock":pinned,"output":output}));
    Ok(())
}

pub async fn fund_schedule_plan(ctx:&Ctx,pinned:Hash64,path:&Path,proofs:&[std::path::PathBuf],funding:&Path,output:&Path,candidate:Option<&Path>)->CliResult {
    use kaspa_consensus_core::{config::Config,palw_state_v2::PalwBondKeyV2};
    use misaka_palw_remote::tb1_exposure::common_keys::{assemble_schedule_plan,SCHEDULE_ENROLLMENT_BYTES};
    let node=wallet::connect(ctx).await?;
    let (view,head)=selected_carriage(&node,pinned).await?;
    let body=schedule_body(path)?;
    let signatures:Vec<_>=proofs.iter().map(|path|misaka_cli::paid_hex64::read(path,SCHEDULE_ENROLLMENT_BYTES)).collect::<Result<_,_>>().map_err(error)?;
    let rows:[&[u8];4]=signatures.iter().map(Vec::as_slice).collect::<Vec<_>>().try_into().map_err(|_|error("expected four SCHEDULE enrollment packets in seat order"))?;
    let candidate=candidate.map(|path| {
        let bytes=misaka_cli::paid_hex64::read(path,32*1024).map_err(error)?;
        serde_json::from_slice(&bytes).map_err(error)
    }).transpose()?;
    let packet=assemble_schedule_plan(&node.params,candidate.as_ref(),&view.state,head.blue_score,&body,rows).map_err(error)?;
    let input=spendable_fee_input(&node,funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() || node.client.get_block_dag_info().await.map_err(error)?.sink!=pinned {
        return Err(error("SCHEDULE fee input is bonded or the selected tip changed"));
    }
    let tx=misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()),input,packet).map_err(error)?;
    save(output,pinned,node.params.genesis.hash,&serde_json::json!({"point":view.parent,"transactions":[tx]}))?;
    println!("{}",serde_json::json!({"assignment":body.assignment,"round":body.round,"pinnedBlock":pinned,"output":output}));
    Ok(())
}

pub async fn prove_tb1_keys(
    ctx: &Ctx, pinned: Hash64, assignment: Hash64, seat: u8, custody: &Path, output: &Path,
) -> CliResult {
    use std::io::Write;
    let node = wallet::connect(ctx).await?;
    let (view, _) = selected_carriage(&node, pinned).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1 possession signatures require the current sink"));
    }
    let proofs = misaka_palw_remote::tb1_exposure::common_keys::prepare_common_role_key_proofs(
        &node.params, &view.state, assignment, seat, custody,
    ).map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed while preparing TB1 possession signatures"));
    }
    persist_new(output, |file| file.write_all(&proofs).map_err(error))?;
    println!("{}", serde_json::json!({"pinnedBlock":pinned,"assignment":assignment,"seat":seat,"proofBytes":proofs.len(),"output":output}));
    Ok(())
}

pub async fn prepare_tb1_binding(
    ctx: &Ctx, pinned: Hash64, assignment: Hash64, seat: u8, owner: &Path, custody: Option<&Path>, proofs_file: Option<&Path>, owner_journal: Option<&Path>, funding: &Path, destination: &Path,
) -> CliResult {
    use misaka_cli::paid_hex64;
    let node = wallet::connect(ctx).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1 key registration requires the current sink"));
    }
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pinned)
        .await.map_err(error)?;
    let input = spendable_fee_input(&node, funding).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during TB1 key registration review"));
    }
    let packet = match (custody, proofs_file, owner_journal) {
        (Some(keys), None, None) => paid_hex64::prepare_tb1_key_binding(&node.params, &view.state, assignment, seat, owner, keys, input),
        (None, Some(path), Some(journal)) => {
            let proofs = paid_hex64::read(path, misaka_palw_remote::tb1_exposure::common_keys::COMMON_ROLE_KEY_PROOF_BYTES).map_err(error)?;
            paid_hex64::prepare_tb1_key_binding_from_proofs(&node.params, &view.state, assignment, seat, owner, journal, &proofs, input)
        }
        _ => return Err(error("supply --custody or both --proofs-file and --owner-journal")),
    }.map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed while preparing the signed TB1 binding"));
    }
    save(destination, pinned, node.params.genesis.hash, &packet)?;
    println!("{packet}");
    Ok(())
}

pub async fn moe3_source_template(ctx: &Ctx, original_block: Hash64, output_request: Option<&Path>) -> CliResult {
    use kaspa_consensus_core::{block::Block, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_state_v2::moe3_award};
    let node = wallet::connect(ctx).await?;
    let info = node.client.get_block_dag_info().await.map_err(error)?;
    let (view, head) = selected_carriage(&node, info.sink).await?;
    // The selected Original receipt below binds either source of the body to this carriage.
    let original = qf1_source_body(&node, &view.state, original_block).await?;
    let job = Moe2AwardReference::from_transactions(original.transactions.iter()).map_err(|why| error(why.reason()))?;
    if view.state.qf1_original_receipt(job.claim).map(|(block, _)| block) != Some(original_block) {
        return Err(error("source job differs from the selected Original receipt"));
    }
    let genesis = node.params.genesis.hash;
    let producer = view.state.qf1_original_producer(job.claim, original_block)
        .and_then(|key| view.state.bond(&key)).ok_or_else(|| error("missing Original producer payout"))?;
    // A node that ignores the source request returns the ordinary producer script;
    // check_source_subsidy below then rejects that template.
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&producer.payout_payload.as_bytes());
    let address = kaspa_txscript::extract_script_pub_key_address(&script, node.params.prefix()).map_err(error)?;
    // Below a configured cut, a candidate may cross it while the parent
    // remains unchanged. Ask for its actual DAA before encoding the contract.
    let mut expiry_burn = node.params.moe3_market_burn_active(head.daa_score);
    if !expiry_burn && node.params.moe3_market_burn_active(u64::MAX) {
        let ordinary = node.client.get_block_template(address.clone(), Vec::new()).await.map_err(error)?;
        let header = &ordinary.block.header;
        if !ordinary.is_synced || !header.parents_by_level.first().is_some_and(|parents| parents.contains(&info.sink))
            || header.daa_score < head.daa_score || node.client.get_block_dag_info().await.map_err(error)?.sink != info.sink {
            return Err(error("MOE3 source contract requires a synchronized candidate on the pinned sink"));
        }
        expiry_burn = node.params.moe3_market_burn_active(header.daa_score);
    }
    let extra = if view.state.qf1_has_deferred_award(job.claim) {
        moe3_award::deferred_source_template_request(genesis, job)
    } else {
        moe3_award::source_template_request_at(genesis, job, expiry_burn)
    };
    let producer_request = serde_json::json!({"parent":info.sink,"extraData":std::str::from_utf8(&extra).map_err(error)?});
    let template = node.client.get_block_template(address, extra).await.map_err(error)?;
    let block = Block::try_from(template.block.clone()).map_err(error)?;
    if !template.is_synced || !block.header.direct_parents().contains(&info.sink)
        || node.client.get_block_dag_info().await.map_err(error)?.sink != info.sink {
        return Err(error("MOE3 template requires a synchronized node and a current source parent"));
    }
    misaka_cli::paid_hex64::check_source_subsidy(&node.params, &view.state, &block, job).map_err(error)?;
    if let Some(path) = output_request {
        write_new_json(path, &producer_request)?;
    }
    println!("{}", serde_json::json!({"claim":job.claim,"originalBlock":original_block,"sink":info.sink,"producerRequest":producer_request,"template":template}));
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CourtFilingKind {
    PaidSplit,
    SuppliedOpening,
    Parameter,
    VerdictEvidence,
}

fn court_filing_kind(payload: &[u8]) -> Option<CourtFilingKind> {
    use kaspa_consensus_core::palw_tb1::{panel_material::PUBLIC_END_REQUEST_TAG, qf1_terminal_carrier::{PARAMETER_TAG, TAG}};
    if payload.starts_with(kaspa_consensus_core::palw_tb1::split_filing::TAG) { return Some(CourtFilingKind::PaidSplit); }
    if payload.starts_with(PARAMETER_TAG) { return Some(CourtFilingKind::Parameter); }
    if payload.starts_with(TAG) { return Some(CourtFilingKind::VerdictEvidence); }
    payload.strip_prefix(PUBLIC_END_REQUEST_TAG).filter(|body| body.get(64) == Some(&0x83))
        .map(|_| CourtFilingKind::SuppliedOpening)
}

async fn lifecycle_template(node: &wallet::NodeView, tip: Hash64, tx: &Transaction)
    -> Result<kaspa_consensus_core::block::Block, CliError> {
    let change = tx.outputs.first().ok_or_else(|| error("missing funded carrier change output"))?;
    let address = kaspa_txscript::extract_script_pub_key_address(&change.script_public_key, node.params.prefix()).map_err(error)?;
    let template = node.client.get_block_template(address, Vec::new()).await.map_err(error)?;
    let block = kaspa_consensus_core::block::Block::try_from(template.block).map_err(error)?;
    if !template.is_synced || !block.header.direct_parents().contains(&tip) {
        return Err(error("funded carrier requires a synchronized template containing the reviewed tip"));
    }
    Ok(block)
}

/// Read the next inclusion clock from the synchronized template. The DAA
/// score may stay flat even when the candidate's blue score advances.
async fn lifecycle_inclusion_clock(
    node: &wallet::NodeView, tip: &kaspa_rpc_core::RpcHeader, tx: &Transaction,
) -> Result<(u64, u64), CliError> {
    let template = lifecycle_template(node, tip.hash, tx).await?;
    let header = &template.header;
    if header.blue_score <= tip.blue_score || header.daa_score < tip.daa_score {
        return Err(error("lifecycle template clock does not follow the reviewed tip"));
    }
    Ok((header.blue_score, header.daa_score))
}

async fn qf1_source_body(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, hash: Hash64,
) -> Result<kaspa_consensus_core::block::Block, CliError> {
    if let Some(body) = state.qf1_retained_source_body(hash).map_err(error)? {
        return Ok(body);
    }
    let body = node.client.get_block(hash, true).await.map_err(error)?;
    let block = kaspa_consensus_core::block::Block::try_from(body).map_err(error)?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash)
        .map_err(|why| error(format!("invalid QF1 source body: {why:?}")))?;
    Ok(block)
}

pub async fn submit(ctx: &Ctx, path: &Path) -> CliResult {
    let stage: SignedStage = serde_json::from_reader(File::open(path).map_err(error)?).map_err(error)?;
    let node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    if stage.genesis != node.params.genesis.hash {
        return Err(error("signed stage belongs to another genesis"));
    }
    let (view, head) = selected_carriage(&node, stage.pinned_block).await?;
    if view.parent != stage.source_parent {
        return Err(error("signed stage differs from its pinned parent"));
    }
    // Parse the whole group before the first send. RPC accepts individual carriers.
    let native = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    if native.is_empty() || native.iter().any(|tx| tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE) {
        return Err(error("stage has no funded lifecycle group"));
    }
    if native.iter().any(|tx| capital::is_assignment_payload(&tx.payload)) {
        if native.len() != 1 || node.client.get_block_dag_info().await.map_err(error)?.sink != stage.pinned_block {
            return Err(error("capital assignment requires its reviewed sink and a single carrier"));
        }
    }
    use kaspa_consensus_core::palw_tb1::{
        ready_carrier::{COMMON_READY_TAG, check_common_ready_packet_at},
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::CommonVssEpoch,
    };
    use kaspa_consensus_core::palw_tb1::common_keys;
    if let Some(tx) = native.iter().find(|tx| tx.payload.starts_with(common_keys::TAG)) {
        if native.len() != 1 || tx.payload.len() != common_keys::PAYLOAD_LEN {
            return Err(error("TB1 key registration requires one complete binding carrier"));
        }
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let block = lifecycle_template(&node, tip, tx).await?;
        let daa = block.header.daa_score;
        let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-key-binding-preview".into(), key: format!("{tip}/{daa}/{}", faster_hex::hex_string(&tx.payload)),
        }).await.map_err(error)?;
        let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
        if !response.available || !response.found || review["point"] != tip.to_string()
            || review["candidateDaa"].as_u64() != Some(daa) || review["committedRoot"] != block.header.palw_state_root.to_string()
            || node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("signed TB1 key registration differs from the current template state"));
        }
    }
    let mut ready = native.iter().filter(|tx| tx.payload.starts_with(COMMON_READY_TAG)).peekable();
    if let Some(&first_ready) = ready.peek() {
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, header) = selected_carriage(&node, tip).await?;
        let (blue, daa) = lifecycle_inclusion_clock(&node, &header, first_ready).await?;
        if !node.params.palw_tb1_common_roles_active_at(daa) {
            return Err(error("common TB1 duties are inactive at Ready submission"));
        }
        let epoch = CommonVssEpoch::from_state(&live.state).map_err(error)?
            .ok_or_else(|| error("missing selected common TB1 keys for Ready submission"))?;
        for tx in ready {
            if !RecoveryPurpose::ORDERED.into_iter().any(|purpose| {
                check_common_ready_packet_at(&tx.payload, &epoch, purpose, blue).is_some()
            }) {
                return Err(error("signed Ready differs from the selected round, signer or next inclusion window"));
            }
        }
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during Ready review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG;
    if let Some(expected_close) = stage.common_panel_close {
        let [tx] = native.as_slice() else { return Err(error("common PANEL close requires one funded carrier")); };
        if !tx.payload.starts_with(PANEL_CLOSE_TAG) { return Err(error("missing signed PANEL close")); }
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let header = node.client.get_block(tip, false).await.map_err(error)?.header;
        if header.hash != tip { return Err(error("wrong PANEL submission header")); }
        let candidate = lifecycle_template(&node, tip, tx).await?;
        let review = selected_panel_intake(&node, &header, expected_close, candidate.header.daa_score, Some(&tx.payload)).await?;
        review.check_close_template(&candidate.header).map_err(error)?;
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during PANEL close review"));
        }
    }
    use kaspa_consensus_core::palw_tb1::common_rebootstrap;
    if let Some(tx) = native.iter().find(|tx| tx.payload.starts_with(common_rebootstrap::KEY_BOUND_TAG)) {
        if native.len() != 1 {
            return Err(error("initial recovery submission requires one certificate transaction"));
        }
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let header = node.client.get_block(tip, false).await.map_err(error)?.header;
        if header.hash != tip { return Err(error("recovery review header differs from the selected tip")); }
        let block = lifecycle_template(&node, tip, tx).await?;
        let (daa, blue) = (block.header.daa_score, block.header.blue_score);
        let (assignment, packet) = common_rebootstrap::key_bound_signed_preview(
            &tx.payload, &node.params, daa, blue,
        ).map_err(error)?;
        let ruleset = common_rebootstrap::authorized_ruleset(&node.params).ok_or_else(|| error("missing common recovery ruleset"))?;
        let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-common-recovery-preview".into(), key: format!("{tip}/{}/{daa}/{blue}", faster_hex::hex_string(packet)),
        }).await.map_err(error)?;
        let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
        if !response.available || !response.found || response.now_daa != header.daa_score
            || review["point"] != tip.to_string() || review["assignment"] != assignment.to_string()
            || review["committedRoot"] != block.header.palw_state_root.to_string()
            || review["candidateClock"] != serde_json::json!([daa, blue])
            || review["commonRecoveryRuleset"] != ruleset.to_string()
            || node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("signed recovery is no longer eligible at the selected tip"));
        }
    }
    use kaspa_consensus_core::palw_tb1::{exec_close_carrier::{ExecCloseCarrier, EXEC_CLOSE_CARRIER_TAG}, panel_payee};
    let mut closes = native.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    if let Some(tx) = closes.next() {
        if closes.next().is_some() {
            return Err(error("signed stage contains multiple EXEC closes"));
        }
        let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
            .map_err(|e| error(format!("invalid EXEC close: {e:?}")))?;
        let round = &close.closure.round;
        let (blue, daa) = lifecycle_inclusion_clock(&node, &head, tx).await?;
        if !round.accepts_exec_close_at(blue, daa) {
            return Err(error(format!("candidate blue {blue}, DAA {daa} cannot carry this signed EXEC close")));
        }
        let freeze = close.closure.commitment(stage.pinned_block);
        panel_payee::read_close(&view.state, &round.chain_id, &freeze, daa, &native).map_err(error)?;
        if node.client.get_block_dag_info().await.map_err(error)?.sink != stage.pinned_block {
            return Err(error("EXEC close parent changed; review the new freeze before submitting"));
        }
    }
    use kaspa_consensus_core::{palw_state_v2::Qf1TerminalUpdate, palw_tb1::mad2_admission};
    let enrollment = native.iter().find(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_authority::TAG));
    let quorum = native.iter().find(|tx| tx.payload.starts_with(mad2_admission::QUORUM_TAG));
    let proposal = native.iter().find(|tx| tx.payload.starts_with(mad2_admission::PROPOSAL_TAG));
    if let Some(tx) = enrollment {
        let (_, intake_daa) = lifecycle_inclusion_clock(&node, &head, tx).await?;
        check_enrollment_at_sink(&node, &view.state, stage.pinned_block, intake_daa, &native).await?;
        if node.client.get_block_dag_info().await.map_err(error)?.sink != stage.pinned_block {
            return Err(error("committee enrollment requires its reviewed sink"));
        }
    }
    if let Some(tx) = quorum.or(proposal) {
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, header) = selected_carriage(&node, tip).await?;
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        );
        let (_, intake_daa) = lifecycle_inclusion_clock(&node, &header, tx).await?;
        let (_, update) = live.state.common_admission_update(&native, network.as_bytes(), intake_daa, &node.params, |_, _| false)
            .ok_or_else(|| error("MAD2 packet no longer admissible"))?;
        match update {
            Qf1TerminalUpdate::CommonOpening(..) if quorum.is_none() => (),
            Qf1TerminalUpdate::CommonDecision(decision) if quorum.is_some() && native.len() == 1 => {
                if decision.yes {
                    if live.state.common_model_stopped(decision.proposal.model) {
                        return Err(error("model stopped before quorum submission"));
                    }
                    live.state.check_registered_hex64_market(decision.proposal.model).map_err(error)?;
                }
            }
            _ => return Err(error("packet no longer opens a proposal or records its first decision")),
        }
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during MAD2 packet review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_tb1::qf1_original_carrier;
    if let Some(original_tx) = native.iter().find(|tx| tx.payload.starts_with(qf1_original_carrier::TAG)) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        let reference = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?.reference;
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, header) = selected_carriage(&node, tip).await?;
        let close = qf1_source_body(&node, &live.state, reference.close).await?;
        let (blue, daa) = lifecycle_inclusion_clock(&node, &header, original_tx).await?;
        if let Some(contract) = qf1_original_carrier::check_original_submission(&node.params, &live.state, &close, &native, blue, daa)
            .map_err(error)? {
            misaka_cli::paid_hex64::check_submitted_supplier_inputs(&node.client, &node.params, &live.state, contract, tip)
                .await.map_err(error)?;
        }
        let tip_body = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, tip).await.map_err(error)?;
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        );
        if qf1_original_carrier::Qf1OriginalAdmission::tip_carries_slot(&chain.as_bytes(), &live.state, &close, reference.slot, &tip_body) {
            return Err(error("selected tip already carries an Original for this EXEC slot; check its receipt before retrying"));
        }
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during Original review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_tb1::{panel_reply_carrier, panel_mismatch};
    let approval = native.iter().find(|tx| tx.payload.starts_with(panel_reply_carrier::TAG));
    let mismatch = native.iter().find(|tx| tx.payload.starts_with(panel_mismatch::TAG));
    if let Some(terms) = stage.g14_approval {
        let base = if node.params.is_paid_devnet() && native.len() == 3 { &native[..2] } else { native.as_slice() };
        terms.check_group(base).map_err(error)?;
    }
    if let Some(carrier) = approval.or(mismatch) {
        if approval.is_some() && mismatch.is_some() { return Err(error("conflicting G14 approval and mismatch notice")); }
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_state_v2::Qf1CourtOutcome};
        let reference = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?.reference;
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, header) = selected_carriage(&node, tip).await?;
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        ).as_bytes();
        let draw = live.state.qf1_bound_panel_draw(chain, reference.claim, live.parent)
            .ok_or_else(|| error("signed G14 reply has no selected duty"))?;
        if live.state.qf1_original_receipt(reference.claim) != Some((draw.original_block, draw.deadline))
            || live.state.qf1_panel_approval_block(reference.claim).is_some()
            || live.state.qf1_court_outcome(reference.claim) != Some(Qf1CourtOutcome::Pending) {
            return Err(error("G14 reply requires a pending selected Original without approval"));
        }
        let (_, daa) = lifecycle_inclusion_clock(&node, &header, carrier).await?;
        if mismatch.is_some() {
            if live.state.qf1_filing_end(reference.claim).is_none_or(|end| daa >= end) {
                return Err(error("G14 mismatch notice outside the selected Court filing window"));
            }
            let (relation, _) = panel_mismatch::PublishedPanelMismatch::check_notice_group(&draw, &native, daa)
                .ok_or_else(|| error("invalid or expired G14 mismatch notice for the selected duty"))?;
            if live.state.qf1_panel_mismatch_pending(reference.claim, relation) {
                return Err(error("G14 mismatch notice already pending"));
            }
        } else {
            if node.params.is_paid_devnet() && live.state.qf1_bmr1_requires_consent(reference.claim) {
                if native.len() != 3 {
                    return Err(error("G14 approval requires a funded Bond responsibility carrier"));
                }
                kaspa_consensus_core::palw_bmr1_consent::verify(&live.state, &draw, &native).map_err(error)?;
            } else if node.params.is_paid_devnet() && native.len() != 2 {
                return Err(error("unexpected G14 responsibility carrier"));
            }
            let marker = draw.check_reply_group(&native, daa).map_err(error)?;
            let end = live.state.qf1_hard_end(reference.claim).ok_or_else(|| error("missing G14 approval horizon"))?.min(draw.deadline);
            if daa >= end { return Err(error("G14 approval outside the selected Court adjudication window")); }
            // Older packets recorded the original duty deadline. The ledger's earlier hard end applies to both formats.
            if stage.g14_approval.is_some_and(|terms| (terms.deadline_exclusive != end && terms.deadline_exclusive != draw.deadline)
                || terms.marker.as_bytes() != marker) {
                return Err(error("G14 packet marker or deadline differs from the selected duty"));
            }
        }
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during G14 reply review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_tb1::{
        panel_material::{OriginalMaterial, PublicMaterialTerms},
        qf1_terminal_carrier::{ParameterPiece, Qf1TerminalCarrier},
    };
    if let Some((carrier, kind)) = native.iter().find_map(|tx| court_filing_kind(&tx.payload).map(|kind| (tx, kind))) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        let reference = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?.reference;
        if kind != CourtFilingKind::VerdictEvidence || view.state.qf1_deadlines(reference.claim).is_some() {
            let pair: &[Transaction; 2] = native.as_slice().try_into().map_err(|_| error("expected funded Court carrier and reference"))?;
            if kind != CourtFilingKind::VerdictEvidence
                && (pair[0].id() != carrier.id() || pair[1].payload.as_slice() != reference.encode().as_slice()) {
                return Err(error("signed Court group differs from its carrier and Original reference"));
            }
            let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
            let (live, header) = selected_carriage(&node, tip).await?;
            let (_, daa) = lifecycle_inclusion_clock(&node, &header, carrier).await?;
            let receipt = live.state.qf1_original_receipt(reference.claim).ok_or_else(|| error("missing selected Court Original"))?;
            let clock = live.state.qf1_deadlines(reference.claim);
            if clock != view.state.qf1_deadlines(reference.claim)
                || Some(receipt) != view.state.qf1_original_receipt(reference.claim)
                || (kind != CourtFilingKind::VerdictEvidence && !node.params.palw_final_material_validation_at(daa))
                || node.params.palw_tb1_panel_policy_at(daa).is_none()
                || live.state.qf1_court_outcome(reference.claim) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted) {
                return Err(error("signed filing differs from the live Court contract"));
            }
            let original = qf1_source_body(&node, &live.state, receipt.0).await?;
            let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash)).as_bytes();
            if kind != CourtFilingKind::PaidSplit {
                Qf1TerminalCarrier::check_signed_filing_capacity(&node.params, &live.state, reference.claim, &pair[0], &pair[1]).map_err(error)?;
            }
            let eligible = match kind {
                CourtFilingKind::PaidSplit => {
                    let close = qf1_source_body(&node, &live.state, reference.close).await?;
                    let change = carrier.outputs.first().ok_or_else(|| error("missing paid filing change"))?;
                    let address = kaspa_txscript::extract_script_pub_key_address(&change.script_public_key, node.params.prefix()).map_err(error)?;
                    let entries = wallet::page_all(&node, &address).await?;
                    kaspa_consensus_core::palw_tb1::split_filing::can_submit_pair(&node.params, domain, &live.state, daa,
                        &original, &close, pair, |input| entries.iter().find(|e| e.outpoint == *input && e.selectable()).map(|e| e.entry.clone()))
                }
                CourtFilingKind::SuppliedOpening => {
                    let terms = PublicMaterialTerms::selected(&live.state, domain, reference.claim)
                        .ok_or_else(|| error("missing selected public material terms"))?;
                    let material = OriginalMaterial::from_accepted(&original, receipt.0)
                        .map_err(|_| error("invalid selected Original body"))?.ok_or_else(|| error("missing Original commitments"))?;
                    material.supplied_opening_pair_eligible(&live.state, &terms, daa, pair)
                }
                CourtFilingKind::Parameter => {
                    let close = qf1_source_body(&node, &live.state, reference.close).await?;
                    ParameterPiece::can_submit(domain, &live.state, reference, live.parent, daa, &original, &close, &carrier.payload)
                }
                CourtFilingKind::VerdictEvidence => {
                    let close = qf1_source_body(&node, &live.state, reference.close).await?;
                    Qf1TerminalCarrier::checked_history_filing(domain, &live.state, reference.claim,
                        &original, &close, &carrier.payload, &node.params, daa).map_err(error)?.is_some_and(|expected|
                            expected.iter().all(|bytes| pair.iter().any(|tx| tx.payload.as_slice() == bytes.as_slice())))
                }
            };
            if !eligible { return Err(error("Court stage is no longer eligible on the selected branch")); }
            let dag = node.client.get_block_dag_info().await.map_err(error)?;
            if dag.sink != tip || dag.virtual_daa_score != daa {
                return Err(error("Court branch or inclusion clock changed during review; retry the signed stage"));
            }
        }
    }
    use kaspa_consensus_core::palw_tb1::panel_material::{REQUEST_TAG, PUBLIC_END_REQUEST_TAG};
    if let Some(request) = native.iter().find(|tx| tx.payload.starts_with(REQUEST_TAG)
        || tx.payload.starts_with(PUBLIC_END_REQUEST_TAG) && court_filing_kind(&tx.payload).is_none()) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        let (source, reference_tx) = Moe2AwardSource::from_transactions_with_carrier(&native).map_err(|e| error(e.reason()))?;
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, _) = selected_carriage(&node, tip).await?;
        Qf1TerminalCarrier::check_signed_filing_capacity(&node.params, &live.state, source.reference.claim, request, reference_tx).map_err(error)?;
    }
    use kaspa_consensus_core::palw_tb1::panel_material::REPLY_TAG;
    let mut replies = native.iter().filter(|tx| tx.payload.starts_with(REPLY_TAG));
    if let Some(reply) = replies.next() {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        if replies.next().is_some() {
            return Err(error("multiple Court material replies in one signed group"));
        }
        let (actor, _) = reply.payload[REPLY_TAG.len()..].split_first_chunk::<64>().ok_or_else(|| error("missing Court material actor"))?;
        let actor = Hash64::from_bytes(*actor);
        let (source, reference_tx) = Moe2AwardSource::from_transactions_with_carrier(&native).map_err(|e| error(e.reason()))?;
        let reference = source.reference;
        let expected = view.state.qf1_pending_material_case_at(reference.claim, actor, head.daa_score).map_err(error)?
            .ok_or_else(|| error("material request was not pending at the signed stage"))?;
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, header) = selected_carriage(&node, tip).await?;
        Qf1TerminalCarrier::check_signed_filing_capacity(&node.params, &live.state, reference.claim, reply, reference_tx).map_err(error)?;
        let (_, daa) = lifecycle_inclusion_clock(&node, &header, reply).await?;
        let current = live.state.qf1_pending_material_case_at(reference.claim, actor, daa).map_err(error)?
            .ok_or_else(|| error("material request is closed or its reply deadline has passed"))?;
        if current.request_block() != expected.request_block() || current.attempt() != reference.attempt
            || live.state.qf1_original_receipt(reference.claim) != view.state.qf1_original_receipt(reference.claim) {
            return Err(error("material reply differs from the selected request or Original"));
        }
        if !live.state.qf1_check_material_reply_payload(reference.claim, actor, daa, &reply.payload).map_err(error)? {
            return Err(error("signed material opening differs from the selected Trace request"));
        }
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during material reply review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{FINAL_TAG, work_disclosure};
    if let Some(terms) = stage.public_final { terms.check_group(&native).map_err(error)?; }
    if let Some(marker) = native.iter().find(|tx| tx.payload.starts_with(FINAL_TAG)) {
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_tb1::candidate_carriage};
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        let (live, header) = selected_carriage(&node, tip).await?;
        let (_, daa) = lifecycle_inclusion_clock(&node, &header, marker).await?;
        if !node.params.palw_fow1_public_final_active_at(daa)
            || marker.payload.as_slice() != FINAL_TAG
            || candidate_carriage::profile_transition_tag(&native, true, true, node.params.palw_final_material_validation_at(daa)).ok() != Some(Some(FINAL_TAG)) {
            return Err(error("signed group is not an active public Final request"));
        }
        let source = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?;
        let (original, _) = live.state.qf1_original_receipt(source.reference.claim).ok_or_else(|| error("missing Final Original"))?;
        let disclosure = work_disclosure(&native).map_err(error)?;
        let close = qf1_source_body(&node, &live.state, source.reference.close).await?;
        let original = qf1_source_body(&node, &live.state, original).await?;
        let reviewed_marker = misaka_cli::paid_hex64::review_final(&node.params, &live.state, live.parent, daa, source, &close, &original, disclosure)
            .map_err(error)?;
        if let Some(terms) = stage.public_final {
            let current = kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms::from_review(
                &live.state, source.reference, daa, reviewed_marker,
            ).map_err(error)?;
            if current != terms { return Err(error("Final packet differs from the current Court decision or reservation")); }
        }
        if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
            return Err(error("selected tip changed during Final review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_state_v2::moe3_award;
    if let Some(marker) = native.iter().find(|tx| tx.payload.starts_with(moe3_award::TAG)) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::resolve_moe3_award_work;
        if native.len() != 3 || marker.payload.as_slice() != moe3_award::TAG {
            return Err(error("expected the MOE3 award marker, job reference and work disclosure"));
        }
        let job = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?;
        let disclosure = work_disclosure(&native).map_err(error)?;
        let (original_hash, _) = view.state.qf1_original_receipt(job.reference.claim)
            .ok_or_else(|| error("missing MOE3 Original"))?;
        let source = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, stage.pinned_block).await.map_err(error)?;
        let (_, award_daa) = lifecycle_inclusion_clock(&node, &head, marker).await?;
        misaka_cli::paid_hex64::check_moe3_award_window(&node.params, &view.state, &source, job.reference, original_hash, award_daa)
            .map_err(error)?;
        let close = qf1_source_body(&node, &view.state, job.reference.close).await?;
        let original = qf1_source_body(&node, &view.state, original_hash).await?;
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        );
        resolve_moe3_award_work(&chain.as_bytes(), &view.state, job, &close, &original, disclosure)
            .map_err(|why| error(format!("MOE3 disclosure differs from the accepted work: {why:?}")))?;
        if node.client.get_block_dag_info().await.map_err(error)?.sink != stage.pinned_block {
            return Err(error("MOE3 subsidy source is no longer the selected tip"));
        }
    }
    for (wire, expected) in stage.transactions.into_iter().zip(&native) {
        let id = expected.id();
        match node.client.submit_transaction(wire, false).await {
            Ok(actual) if actual == id => (),
            Ok(_) => return Err(error("node returned a different carrier ID")),
            Err(reason) => {
                let live = node.client.get_mempool_entry(id, false, false).await
                    .ok().and_then(|entry| Transaction::try_from(entry.transaction).ok());
                if !live.is_some_and(|tx| hash(&tx) == hash(expected)) {
                    return Err(error(format!("carrier {id}: {reason}")));
                }
            }
        }
    }
    println!("{}", serde_json::json!({"transactionIds":native.iter().map(Transaction::id).collect::<Vec<_>>()}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_supplied_openings_use_the_split_witness_review() {
        use kaspa_consensus_core::palw_tb1::{panel_material::PUBLIC_END_REQUEST_TAG, qf1_terminal_carrier::{PARAMETER_TAG, TAG}};
        let mut request = [PUBLIC_END_REQUEST_TAG.as_slice(), &[0; 64]].concat();
        assert_eq!(court_filing_kind(&request), None);
        for mode in [0x82, 0x83, 0x84] {
            request.push(mode);
            assert_eq!(court_filing_kind(&request), (mode == 0x83).then_some(CourtFilingKind::SuppliedOpening));
            request.pop();
        }
        assert_eq!(court_filing_kind(PARAMETER_TAG), Some(CourtFilingKind::Parameter));
        assert_eq!(court_filing_kind(TAG), Some(CourtFilingKind::VerdictEvidence));
    }

    #[test]
    fn panel_close_submission_retains_its_exec_close_without_changing_old_packets() {
        let hash = Hash64::from_u64_word;
        let legacy = json!({"genesis":hash(1),"pinned_block":hash(2),"source_parent":hash(3),"transactions":[]});
        let mut stage: SignedStage = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(stage.common_panel_close, None);
        assert_eq!(serde_json::to_value(&stage).unwrap(), legacy);
        stage.common_panel_close = Some(hash(4));
        let restored: SignedStage = serde_json::from_value(serde_json::to_value(stage).unwrap()).unwrap();
        assert_eq!(restored.common_panel_close, Some(hash(4)));
    }

    #[test]
    fn joint_ready_requires_the_requested_round_purpose_and_selected_tip() {
        let h = Hash64::from_u64_word;
        let report = json!({"selectedTip":h(1),"roundRef":h(2),"purpose":"EXEC","dealerQuorumMet":true,"readyCut":h(3)});
        assert_eq!(qualified_ready_cut(&report.to_string(), h(1), "EXEC", h(2)).ok(), Some(h(3)));
        for (field, wrong) in [("selectedTip",json!(h(4))), ("roundRef",json!(h(4))), ("purpose",json!("PANEL")),
            ("dealerQuorumMet",json!(false)), ("readyCut",json!(null))] {
            let mut changed = report.clone();
            changed[field] = wrong;
            assert!(qualified_ready_cut(&changed.to_string(), h(1), "EXEC", h(2)).is_err());
        }
    }

    #[test]
    fn a_losing_attempt_does_not_create_a_submission_packet() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stage.json");
        let id = Hash64::default();
        let miss = json!({"point":id,"result":{"outcome":"ticket_misses_target","transactions":[]}});
        assert!(save(&path, id, id, &miss).is_ok());
        assert!(!path.exists());
        assert!(save(&path, id, id, &json!({"point":id,"transactions":[]})).is_err());
        std::fs::write(&path, b"previous packet").unwrap();
        assert!(save(&path, id, id, &miss).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"previous packet");
    }
}
