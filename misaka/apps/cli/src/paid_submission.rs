//! Persist the exact fee-paying signatures before the first RPC send.
#[cfg(unix)]
pub(crate) mod role_intent;
#[cfg(unix)]
pub(crate) mod direct;
pub(crate) mod binding;
mod model_review;
mod reviewed_pin;
#[cfg(unix)]
pub(crate) mod model_stop;
pub(crate) mod model_metadata;
mod tb1_binding_journal;
mod mad2_first_journal;
pub(crate) use reviewed_pin::ReviewedBlock;
pub(crate) mod capital;
pub(crate) mod falcon;
pub(crate) mod input_inspection;
pub(crate) mod panel_directions;
mod payee_session;
pub(crate) mod selected_replay;
mod selected_award;
pub(crate) mod continuous_awards;
mod registration_resume;
mod miner_signing;
mod candidate_view;
mod carrier_history;
pub(crate) mod signing_journal;
pub(crate) mod producer_exec;
pub(crate) mod assignment;
pub(crate) mod miner_series;
mod ordinary_capacity;
mod first_exec;
mod admission;
mod grant_book;
pub(crate) use grant_book::shared::{Command as PaymentBook, run as payment_book};
pub(crate) mod grant_inventory;
pub(crate) mod manual_job;
mod follow_on;
pub(crate) mod panel_archive;
#[cfg(unix)]
pub(crate) mod trace_cache;
pub(crate) mod gc2_plan;
pub(crate) mod gc2_deal;
pub(crate) mod gc2_panel;
pub(crate) mod gc2_court;
pub(crate) mod source_payment;

use crate::{CliError, CliResult, node::Ctx, exit, wallet};
use kaspa_consensus_core::{Hash64, hashing::tx::hash, tx::Transaction};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use misaka_cli::paid_hex64::{PanelClockWait, original_window::{FinalClockWait, IntakeEnd}};
use misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry;
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedStage {
    genesis: Hash64,
    pinned_block: Hash64,
    source_parent: Hash64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_producer_peer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    common_panel_close: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    g14_approval: Option<kaspa_consensus_core::palw_tb1::panel_reply_carrier::G14PacketTerms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    public_final: Option<kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_admission: Option<kaspa_consensus_core::palw_canonical_ccu_v1::admission::ModelAdmissionPacketTermsV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fresh_commitment: Option<Hash64>,
    transactions: Vec<RpcTransaction>,
}

fn error(reason: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, reason.to_string())
}

/// A paid registration or a work group with its reference must fit in one block. The
/// node still checks each storage commitment against the selected UTXOs.
fn check_work_group_mass(params: &kaspa_consensus_core::config::params::Params, group: &[Transaction]) -> CliResult {
    use kaspa_consensus_core::{mass::MassCalculator, palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
    use kaspa_consensus_core::palw_tb1::exec_close_carrier::EXEC_CLOSE_CARRIER_TAG;
    if !group.iter().any(|tx| Moe2AwardReference::is_carrier(tx) || tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG)
        || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_authority::TAG)
        || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_authority::BOND_CONSENT_TAG)
        || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_admission::registration::CANDIDATE_TAG)
        || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_admission::control::SCOPED_TAG)
        || tx.payload.starts_with(kaspa_consensus_core::palw_canonical_ccu_v1::admission::TAG)) { return Ok(()); }
    let calculator = MassCalculator::new_with_consensus_params(params);
    let mut inputs = std::collections::HashSet::new();
    let mut totals = [0u64; 3];
    for tx in group {
        if tx.inputs.iter().any(|input| !inputs.insert(input.previous_outpoint)) {
            return Err(error("paid work group spends one fee input twice"));
        }
        let mass = calculator.calc_non_contextual_masses(tx);
        if mass.max().max(tx.mass()) > kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS {
            return Err(error("paid work carrier exceeds standard transaction Mass"));
        }
        for ((sum, value), axis) in totals.iter_mut().zip([mass.compute_mass, mass.transient_mass, tx.mass()])
            .zip(["compute", "transient", "storage"]) {
            *sum = sum.checked_add(value).ok_or_else(|| error(format!("paid group {axis} Mass overflow")))?;
            if *sum > params.max_block_mass {
                return Err(error(format!("paid group {axis} Mass {sum} exceeds block limit {}", params.max_block_mass)));
            }
        }
    }
    Ok(())
}

/// The saved marker and the two signed carriers travel together. Native admission
/// rechecks the authority, generation, signature and active kernel at intake.
fn check_fresh_group(
    params: &kaspa_consensus_core::config::params::Params, native: &[Transaction], marker: Option<Hash64>,
    review_daa: Option<u64>, conflicting_stage: bool,
) -> CliResult {
    use kaspa_consensus_core::{palw_tb1::mad2_admission::{AdmissionProposal, PROPOSAL_TAG, registration},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
    let has_candidate = native.iter().any(|tx| tx.payload.starts_with(registration::CANDIDATE_TAG));
    if !has_candidate && marker.is_none() { return Ok(()); }
    if marker.is_none_or(|hash| hash == Hash64::default()) || conflicting_stage || native.len() != 2 {
        return Err(error("fresh TIR stage requires its reviewed commitment and exactly two dedicated carriers"));
    }
    for (tx, tag) in native.iter().zip([PROPOSAL_TAG, registration::CANDIDATE_TAG]) {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !tx.payload.starts_with(tag)
            || tx.inputs.len() != 1 || tx.inputs[0].signature_script.is_empty() || !tx.id_is_current()
        {
            return Err(error("fresh TIR stage changes proposal order, disclosure or signed funding"));
        }
    }
    let proposal: AdmissionProposal = borsh::from_slice(&native[0].payload[PROPOSAL_TAG.len()..]).map_err(error)?;
    let object = registration::decode_candidate(&native[1].payload[registration::CANDIDATE_TAG.len()..], params)
        .ok_or_else(|| error("invalid bounded fresh TIR disclosure"))?;
    let daa = review_daa.ok_or_else(|| error("fresh TIR stage lacks its native review clock"))?;
    if !params.palw_common_admission_active_at(daa) || !params.palw_current_protocol_active_at(daa)
        || params.public_model_profile_at(daa).is_some_and(|profile| profile.policy_id != proposal.policy)
        || daa >= proposal.deadline_exclusive || proposal.deadline_exclusive == u64::MAX
    {
        return Err(error("inactive fresh TIR policy or invalid proposal deadline"));
    }
    let kernel = registration::active_kernel(params, daa).ok_or_else(|| error("inactive TIR kernel"))?;
    let identity_matches = if params.bondless_model_registration() {
        kaspa_consensus_core::palw_tb1::mad2_admission::identity::matches(&proposal, &object)
    } else {
        matches!(&object, kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, .. }
            if admission.signature.len() == kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN)
    };
    if !identity_matches || !proposal.matches_registration(&object, kernel) {
        return Err(error("model proposal differs from the signed disclosure"));
    }
    Ok(())
}

pub fn save(path: &Path, pinned_block: Hash64, params: &kaspa_consensus_core::config::params::Params, packet: &serde_json::Value) -> CliResult {
    let result = packet.get("result").unwrap_or(packet);
    let transactions: Vec<RpcTransaction> = serde_json::from_value(result["transactions"].clone()).map_err(error)?;
    if result["outcome"].as_str() == Some("direct_verified") {
        if !transactions.is_empty() || path.try_exists().map_err(error)? {
            return Err(error("private Court reads cannot carry transactions or reuse a packet path"));
        }
        return Ok(());
    }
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
    let native = transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    check_work_group_mass(params, &native)?;
    let source_parent = serde_json::from_value(packet["point"].clone()).map_err(error)?;
    let common_panel_close = packet.get("commonPanelExecClose").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let g14_approval = result.get("g14Approval").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let public_final = result.get("publicFinal").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let model_admission: Option<kaspa_consensus_core::palw_canonical_ccu_v1::admission::ModelAdmissionPacketTermsV1> =
        result.get("modelAdmission").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    let fresh_commitment: Option<Hash64> = result.get("freshCommitment").cloned().map(serde_json::from_value).transpose().map_err(error)?;
    check_fresh_group(params, &native, fresh_commitment, result["reviewDaa"].as_u64(),
        common_panel_close.is_some() || g14_approval.is_some() || public_final.is_some() || model_admission.is_some())?;
    if let Some(marker) = fresh_commitment {
        if pinned_block == source_parent || pinned_block == Hash64::default() || source_parent == Hash64::default() {
            return Err(error("fresh TIR proposal lacks its pinned block and reviewed parent"));
        }
        let reviewed: Hash64 = serde_json::from_value(result["commitment"].clone()).map_err(error)?;
        if marker != reviewed { return Err(error("fresh TIR marker differs from reviewed native opening")); }
    }
    let has_canonical = native.iter().any(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_canonical_ccu_v1::admission::TAG));
    if has_canonical != model_admission.is_some() {
        return Err(error("canonical model stage requires its typed reviewed admission terms"));
    }
    if let Some(terms) = model_admission {
        if common_panel_close.is_some() || g14_approval.is_some() || public_final.is_some() {
            return Err(error("canonical model stage conflicts with another signed stage"));
        }
        let daa = result["reviewDaa"].as_u64().ok_or_else(|| error("canonical model stage lacks its native review clock"))?;
        terms.check_group(params, &native, daa).map_err(error)?;
        let marker: Hash64 = serde_json::from_value(result["commitment"].clone()).map_err(error)?;
        if marker != terms.commitment { return Err(error("canonical model marker differs from reviewed native opening")); }
    }
    let expected_producer_peer: Option<String> = result.get("expectedProducerPeer")
        .cloned().map(serde_json::from_value).transpose().map_err(error)?.flatten();
    let stage = SignedStage { genesis: params.genesis.hash, pinned_block, source_parent, common_panel_close, expected_producer_peer,
        g14_approval, public_final, model_admission, fresh_commitment, transactions };
    write_new_json(path, &stage)
}

pub(crate) fn write_new_json(path: &Path, value: &impl Serialize) -> CliResult {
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
    check_spendable_fee_input(node, &input).await?;
    Ok(input)
}

async fn check_spendable_fee_input(node: &wallet::NodeView, input: &misaka_cli::paid_hex64::Funding) -> CliResult {
    match fee_input_hold(node, input).await? {
        Some(reason) => Err(error(reason)),
        None => Ok(()),
    }
}

async fn fee_input_hold(node: &wallet::NodeView, input: &misaka_cli::paid_hex64::Funding) -> Result<Option<&'static str>, CliError> {
    Ok(fee_inputs_hold(node, std::slice::from_ref(input)).await?.map(|(_, reason)| reason))
}

/// One wallet page walk and mempool lookup per payer script in this candidate.
/// The caller rechecks the synchronized parent and template after this review.
pub(crate) async fn fee_inputs_hold(
    node: &wallet::NodeView, fees: &[misaka_cli::paid_hex64::Funding],
) -> Result<Option<(kaspa_consensus_core::tx::TransactionOutpoint, &'static str)>, CliError> {
    fee_inputs_hold_with_start(node,fees,None).await
}

// Only a direct setup caller can supply the authenticated four-seat
// registration inventory. Other wallet actions always require selectable.
async fn fee_inputs_hold_with_start(
    node: &wallet::NodeView, fees: &[misaka_cli::paid_hex64::Funding],
    start: Option<&kaspa_consensus_core::palw_tb1::direct::funding::Holds>,
) -> Result<Option<(kaspa_consensus_core::tx::TransactionOutpoint, &'static str)>, CliError> {
    for (index, first) in fees.iter().enumerate() {
        let script = &first.output.script_public_key;
        if fees[..index].iter().any(|fee| &fee.output.script_public_key == script) { continue; }
        let address = kaspa_txscript::extract_script_pub_key_address(script, node.params.prefix()).map_err(error)?;
        let available = wallet::page_all(node, &address).await?;
        let pending = node.client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(error)?;
        for input in fees[index..].iter().filter(|fee| &fee.output.script_public_key == script) {
            let owns_start = start.is_some_and(|h| fees.len()==1 && h.pending_payer()==Some(input.point));
            if !available.iter().any(|u| (if owns_start { u.mature && u.reserved && !u.bonded } else { u.selectable() })
                && u.outpoint == input.point && u.amount == input.output.value
                && u.entry.script_public_key == input.output.script_public_key && u.entry.block_daa_score == input.accepting_daa) {
                return Ok(Some((input.point, "fee input differs from a spendable wallet output")));
            }
            let point = kaspa_rpc_core::RpcTransactionOutpoint::from(input.point);
            if pending.iter().flat_map(|group| group.sending.iter().chain(&group.receiving))
                .any(|entry| entry.transaction.inputs.iter().any(|tx_input| tx_input.previous_outpoint == point)) {
                return Ok(Some((input.point, "fee input already spent by a pending transaction")));
            }
        }
    }
    Ok(None)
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
    let block = read_with_transport_retry(|| node.client.get_block(pinned, false)).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    if block.header.hash != pinned || block.header.palw_state_root != committed_root
        || kaspa_consensus_core::hashing::header::hash(&header) != pinned
        || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == pinned && v.selected_parent_hash == parent) {
        return Err(error("paid operation carriage differs from the pinned selected header"));
    }
    Ok(block.header)
}

pub(crate) async fn check_paid_profile(node: &wallet::NodeView) -> CliResult {
    if !read_with_transport_retry(|| node.client.get_server_info()).await.map_err(error)?.is_synced {
        return Err(error("paid operation requires a synchronized node"));
    }
    let status = read_with_transport_retry(|| node.client.get_palw_node_status()).await.map_err(error)?;
    if status.genesis_hash != node.params.genesis.hash.to_string()
        || status.consensus_params_id != node.params.consensus_params_id().to_string()
        || status.consensus_schedule_id != node.params.consensus_schedule_id().to_string() {
        return Err(error("running node and paid operation use different consensus profiles; check --override-params-file"));
    }
    if let Some(profile) = node.params.palw_public_gc2 {
        let response = read_with_transport_retry(|| node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "gc2-profile-v1".into(), key: String::new(),
        })).await.map_err(error)?;
        let view: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
        let expected = profile.public_activation().ok_or_else(|| error("missing installed public GC2 activation"))?
            .view().map_err(error)?;
        if !response.available || !response.found || view["version"] != 1
            || view["genesis"] != node.params.genesis.hash.to_string()
            || view["profileId"] != profile.id().to_string()
            || view["publicActivation"] != expected {
            return Err(error("running node and paid operation use different public GC2 activations; check --override-params-file"));
        }
    }
    if node.params.is_paid_devnet() {
        let response = read_with_transport_retry(|| node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "isolated-gc2-profile-v1".into(), key: String::new(),
        })).await.map_err(error)?;
        let view: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
        let expected = node.params.isolated_gc2_profile().map(|p| p.id().to_string());
        if !response.available || response.found != expected.is_some() || view["version"] != 1
            || view["genesis"] != node.params.genesis.hash.to_string()
            || view["profileId"] != serde_json::json!(expected) {
            return Err(error("running node and paid operation use different isolated GC2 profiles; check --gc2-isolated-profile"));
        }
    }
    Ok(())
}

fn check_review_request(models: &[Hash64], disclosure: Option<&Path>) -> CliResult {
    if models.is_empty() || models.iter().collect::<std::collections::BTreeSet<_>>().len() != models.len() {
        return Err(error("paid model review requires distinct class IDs"));
    }
    if disclosure.is_some() && models.len() != 1 {
        return Err(error("a HEX64 disclosure requires exactly one class ID"));
    }
    Ok(())
}

pub(crate) async fn review_paid_model(
    ctx: &Ctx, reviewed: ReviewedBlock, models: &[Hash64], disclosure: Option<&Path>,
) -> CliResult {
    check_review_request(models, disclosure)?;
    let wire = disclosure.map(|path| misaka_cli::paid_hex64::read(
        path, kaspa_consensus_core::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES,
    )).transpose().map_err(error)?;
    let node = wallet::connect(ctx).await?;
    let session = node.client.begin_observation("paid-model-review").ok_or_else(|| error("model review read limit reached"))?;
    let pinned = reviewed.resolve_at(&node).await?;
    check_paid_profile(&node).await?;
    let cut = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, pinned).await.map_err(error)?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    if worker_sink(&node).await? != pinned || cut.selected_daa().is_some_and(|daa| daa != head.daa_score) {
        return Err(error("paid model review requires the current selected sink"));
    }
    // Emit only after every requested model was checked against this same state.
    let mut rows = models.iter().map(|id| {
        model_review::inspect(&node.params, &view.state, *id, head.daa_score, wire.as_deref()).map_err(error)
    }).collect::<Result<Vec<_>, _>>()?;
    let mut report = serde_json::json!({
        "kind":"paid-model-review-v1","readOnly":true,"network":node.params.net.to_string(),
        "genesis":node.params.genesis.hash,"freshSignatureAllowed":false,
        "pinnedBlock":pinned, "selectedParent":view.parent, "parentDaa":view.parent_daa,
        "stateRoot":view.state_root, "committedRoot":view.committed_root,
    });
    if rows.len() == 1 {
        report["inputs"] = rows.pop().expect("one inspected class");
    } else {
        report["models"] = serde_json::Value::Array(rows);
    }
    let after = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, pinned).await.map_err(error)?;
    if cut != after || worker_sink(&node).await? != pinned || !node.client.same_read_session(&session) {
        return Err(error("selected publication changed during paid model review"));
    }
    report["importEpoch"] = serde_json::json!(cut.import_epoch().map(|v| v.to_string()));
    report["virtualGeneration"] = serde_json::json!(cut.virtual_generation().map(|v| v.to_string()));
    report["selectedDaa"] = serde_json::json!(head.daa_score.to_string());
    println!("{report}");
    Ok(())
}

/// Use the current sink when preparing a funded MAD2 proposal or quorum.
pub(crate) async fn mad2_intake_carriage(
    node: &wallet::NodeView, pinned: Hash64,
) -> Result<(kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, kaspa_rpc_core::RpcHeader), CliError> {
    check_paid_profile(node).await?;
    let carriage = selected_carriage(node, pinned).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error(MAD2_CURRENT_SINK));
    }
    Ok(carriage)
}

type CommitteeValues = std::collections::HashMap<kaspa_consensus_core::tx::TransactionOutpoint, u64>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommitteeRead {
    BeforeFeeSignature,
    SignedPacket,
}

const MAD2_CURRENT_SINK: &str = "MAD2 packet preparation requires the current selected sink";

fn check_committee_read(phase: CommitteeRead, available: bool, same_sink: bool, complete: bool) -> CliResult {
    // Only a well-formed response from a different sink before the fee signer
    // can use the setup worker's existing bounded, unsigned retry path.
    if !available || !complete || !same_sink {
        if available && complete && !same_sink && phase == CommitteeRead::BeforeFeeSignature {
            return Err(error(MAD2_CURRENT_SINK));
        }
        return Err(error("unavailable committee bond view at selected sink"));
    }
    Ok(())
}

/// Fetch the exact roster's collateral at the reviewed sink. Keep these
/// amounts local to this invocation and still verify the actual signed packet.
async fn committee_values_at_sink(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    sink: Hash64, daa: u64, consent: Option<&[u8]>, phase: CommitteeRead,
) -> Result<CommitteeValues, CliError> {
    use kaspa_consensus_core::palw_tb1::mad2_authority;
    use misaka_cli::mad2_enrollment::reviewed_enrollment_profile;
    let mut values = std::collections::HashMap::new();
    if reviewed_enrollment_profile(&node.params, state, daa).map_err(error)?.is_some() {
        let payload = consent.ok_or_else(|| error("missing signed committee bond consents"))?;
        let points = mad2_authority::consent_outpoints(payload).ok_or_else(|| error("malformed committee bond consents"))?;
        for batch in points.chunks(64) {
            let outpoints: Vec<_> = batch.iter().map(|point| format!("{}:{}", point.transaction_id, point.index)).collect();
            let read = node.client.get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest {
                reserve_blocks: Vec::new(), outpoints: outpoints.clone(),
            }).await.map_err(error)?;
            check_committee_read(phase, read.available, read.sink == sink.to_string(), read.outpoints.len() == outpoints.len())?;
            for ((point, expected), entry) in batch.iter().zip(outpoints).zip(read.outpoints) {
                if entry.outpoint != expected || !entry.present || values.insert(*point, entry.amount).is_some() {
                    return Err(error("missing or duplicate committee bond UTXO"));
                }
            }
        }
    }
    Ok(values)
}

// Submission independently reopens the signed packet and its live collateral.
// It must never report a pre-signature retry after a packet exists.
async fn check_enrollment_at_sink(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    sink: Hash64, daa: u64, transactions: &[Transaction],
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::mad2_authority;
    let consent = transactions.iter().find(|tx| tx.payload.starts_with(mad2_authority::BOND_CONSENT_TAG))
        .map(|tx| tx.payload.as_ref());
    let values = committee_values_at_sink(node, state, sink, daa, consent, CommitteeRead::SignedPacket).await?;
    misaka_cli::mad2_enrollment::check_signed_enrollment(&node.params, state, daa, transactions, |point| values.get(point).copied())
        .map_err(error)
}

// The enrollment verifier needs lifecycle payloads and fee outpoints, not fee signatures.
fn unsigned_committee_carrier(payload: Vec<u8>, fee: Option<kaspa_consensus_core::tx::TransactionOutpoint>) -> Transaction {
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
    let inputs = fee.into_iter().map(|point| TransactionInput::new(point, vec![], 0, 0)).collect();
    Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

// The sink authenticates the reviewed state, but a fee signature is for
// a future carrier. Keep the sink checks and also enforce the template's
// actual DAA, including a flat DAA or an exclusive service boundary.
fn recheck_committee_clock(
    sink_daa: u64, candidate_daa: u64, check: impl FnOnce(u64) -> CliResult,
) -> CliResult {
    if candidate_daa < sink_daa {
        return Err(error("committee template precedes reviewed sink"));
    }
    if candidate_daa == sink_daa { return Ok(()); }
    check(candidate_daa)
}

fn check_committee_tip(pinned: Hash64, candidate: u64, sink: Hash64, virtual_daa: u64) -> CliResult {
    if sink != pinned { return Err(error(MAD2_CURRENT_SINK)); }
    if virtual_daa != candidate {
        return Err(error("committee inclusion clock changed before fee signature"));
    }
    Ok(())
}

async fn recheck_committee_before_funding(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    head: &kaspa_rpc_core::RpcHeader, input: &misaka_cli::paid_hex64::Funding,
    carriers: &[Transaction], values: &CommitteeValues,
) -> CliResult {
    use misaka_cli::paid_hex64::{candidate_clock, CandidateTipChanged};
    let (_, daa) = candidate_clock(&node.client, &node.params, head, input).await
        .map_err(|why| if why.is::<CandidateTipChanged>() { error(MAD2_CURRENT_SINK) } else { error(why) })?;
    recheck_committee_clock(head.daa_score, daa, |candidate| {
        misaka_cli::mad2_enrollment::check_signed_enrollment(
            &node.params, state, candidate, carriers, |point| values.get(point).copied(),
        ).map_err(error)
    })?;
    let dag = node.client.get_block_dag_info().await.map_err(error)?;
    check_committee_tip(head.hash, daa, dag.sink, dag.virtual_daa_score)
}

// A post-signature RPC failure must not be classified as a pre-signature retry.
async fn check_first_after_funding(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    head: &kaspa_rpc_core::RpcHeader, fee: &misaka_cli::paid_hex64::Funding, group: &[Transaction],
) -> Result<u64, CliError> {
    check_spendable_fee_input(node, fee).await?;
    let (_, daa) = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, head, fee).await
        .map_err(|why| error(format!("first fee retained; candidate unavailable after signature: {why}")))?;
    check_enrollment_at_sink(node, state, head.hash, daa, group).await?;
    let dag = node.client.get_block_dag_info().await.map_err(error)?;
    if dag.sink != head.hash || dag.virtual_daa_score != daa {
        return Err(error("first fee retained; tip or candidate clock changed after signature"));
    }
    Ok(daa)
}

pub(crate) async fn sign_mad2_service_bond(
    ctx: &Ctx, review: ReviewedBlock, manifest: &Path, slot: u32, approved: Hash64, owner: &Path,
) -> Result<misaka_cli::mad2_enrollment::service::SignedConsent, CliError> {
    use misaka_cli::mad2_enrollment::service;
    let node = wallet::connect(ctx).await?;
    let pin = review.resolve_at(&node).await?;
    let (view, head) = mad2_intake_carriage(&node, pin).await?;
    let Some(first) = mad2_first_journal::First::at(&node.params, pin, view.parent, head.daa_score)? else {
        let _writer = node.writer()?;
        return service::sign(&node.params, &view.state, head.daa_score, manifest, slot, approved, owner).map_err(error);
    };
    let prepared = service::prepare_consent(&node.params, &view.state, head.daa_score, manifest, slot, approved, owner)
        .map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pin { return Err(error(MAD2_CURRENT_SINK)); }
    let saved = { let _writer = node.writer()?; first.owner(owner, slot, approved, &prepared)? };
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pin {
        return Err(error("committee tip changed; original owner consent retained, no export"));
    }
    let _writer = node.writer()?;
    Ok(saved)
}

pub async fn fund_mad2_service_bonds(ctx: &Ctx, review: ReviewedBlock, manifest: &Path, signatures: &Path,
    funding: &Path, output: &Path) -> CliResult {
    use kaspa_consensus_core::config::Config;
    let node = wallet::connect(ctx).await?;
    let pinned = review.resolve_at(&node).await?;
    let (view, head) = mad2_intake_carriage(&node, pinned).await?;
    let (enrollment, payload) = misaka_cli::mad2_enrollment::service::payload(
        &node.params, &view.state, head.daa_score, manifest, signatures,
    ).map_err(error)?;
    let input = spendable_fee_input(&node, funding).await?;
    misaka_cli::paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
    let amount = input.output.value;
    let values = committee_values_at_sink(&node, &view.state, pinned, head.daa_score, Some(&payload), CommitteeRead::BeforeFeeSignature).await?;
    let carriers = [unsigned_committee_carrier(enrollment, None), unsigned_committee_carrier(payload, Some(input.point))];
    misaka_cli::mad2_enrollment::check_signed_enrollment(
        &node.params, &view.state, head.daa_score, &carriers, |point| values.get(point).copied(),
    ).map_err(error)?;
    recheck_committee_before_funding(&node, &view.state, &head, &input, &carriers, &values).await?;
    let first = mad2_first_journal::First::at(&node.params, pinned, view.parent, head.daa_score)?;
    let [enrollment, consent] = carriers;
    let (transaction, _) = mad2_first_journal::fund(
        first.as_ref(), &Config::new(node.params.clone()), funding, input.clone(), consent.payload,
        mad2_first_journal::Payment::Consent { enrollment: enrollment.payload.clone() },
    )?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("committee tip changed")); }
    let fee = amount.checked_sub(native.outputs.first().ok_or_else(|| error("missing change"))?.value)
        .ok_or_else(|| error("invalid service bond carrier change"))?;
    if first.is_some() {
        check_first_after_funding(&node, &view.state, &head, &input, &[enrollment, native.clone()]).await?;
    }
    write_new_json(output, &transaction)?;
    println!("{}", serde_json::json!({"transactionId":native.id(),"feeSompi":fee,"outputTransaction":output}));
    Ok(())
}

pub async fn fund_mad2_enrollment(
    ctx: &Ctx, review: ReviewedBlock, manifest: &Path, class: Hash64, expected_container_root: Hash64, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_tir_container_v1::palw_tir_container_registrant_v1};
    use misaka_cli::{mad2_enrollment, paid_hex64};
    if !ctx.paid_network_selected() {
        return Err(error("MAD2 enrollment requires a public network profile"));
    }
    let node = wallet::connect(ctx).await?;
    let pinned = review.resolve_at(&node).await?;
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
    if kaspa_txscript::extract_script_pub_key_address(&input.output.script_public_key, node.params.prefix()).map_err(error)? != address {
        return Err(error("registrant fee address or selected tip differs"));
    }
    let consent = review.bond_consent.as_ref().map(|tx| tx.payload.as_slice());
    let values = committee_values_at_sink(&node, &view.state, pinned, head.daa_score, consent, CommitteeRead::BeforeFeeSignature).await?;
    let mut carriers = vec![unsigned_committee_carrier(review.payload.clone(), Some(input.point))];
    if let Some(consent) = &review.bond_consent {
        carriers.push(Transaction::try_from(consent.clone()).map_err(error)?);
    }
    mad2_enrollment::check_signed_enrollment(
        &node.params, &view.state, head.daa_score, &carriers, |point| values.get(point).copied(),
    ).map_err(error)?;
    let first = mad2_first_journal::First::at(&node.params, pinned, view.parent, head.daa_score)?;
    if first.is_some() {
        let companion = carriers.get(1).ok_or_else(|| error("missing signed first consent"))?;
        mad2_first_journal::check_companion(&node, &view.state, companion).await?;
    }
    recheck_committee_before_funding(&node, &view.state, &head, &input, &carriers, &values).await?;
    let consent_id = carriers.get(1).map(Transaction::id);
    let amount = input.output.value;
    let (tx, handoff) = mad2_first_journal::fund(
        first.as_ref(), &Config::new(node.params.clone()), funding, input.clone(), review.payload,
        mad2_first_journal::Payment::Enrollment { class, container: expected_container_root, consent: carriers.into_iter().nth(1) },
    )?;
    let change = tx.outputs.first().ok_or_else(|| error("missing enrollment change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid enrollment change"))?;
    let id = Transaction::try_from(tx.clone()).map_err(error)?.id();
    let mut transactions = vec![tx];
    transactions.extend(review.bond_consent);
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during committee enrollment review"));
    }
    if let Some(guard) = handoff {
        let native = transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        check_work_group_mass(&node.params, &native)?;
        let [_, companion] = native.as_slice() else { return Err(error("missing first enrollment fee pair")); };
        mad2_first_journal::check_companion(&node, &view.state, companion).await?;
        let daa = check_first_after_funding(&node, &view.state, &head, &input, &native).await?;
        guard.seal()?;
        let dag = node.client.get_block_dag_info().await.map_err(error)?;
        if dag.sink != pinned || dag.virtual_daa_score != daa {
            return Err(error("selected tip changed after first enrollment handoff reservation; no export"));
        }
    }
    save(output, pinned, &node.params, &serde_json::json!({"point":view.parent,"transactions":transactions}))?;
    println!("{}", serde_json::json!({"transactionId":id,"committeeConsentTransactionId":consent_id,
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
    ctx: &Ctx, reviewed: ReviewedBlock, port: u16, approved: Hash64, certificate: &Path, funding: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_state_v2::PalwBondKeyV2, palw_tb1::common_rebootstrap};
    use misaka_cli::paid_hex64;
    if !ctx.paid_network_selected() {
        return Err(error("initial TB1 recovery funding requires a paid network"));
    }
    let node = wallet::connect(ctx).await?;
    let pinned = reviewed_pin::receive(reviewed.pinned_block, reviewed.pinned_block_file.as_deref(), std::time::Duration::from_secs(60)).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("funding tip or header clock changed"));
    }
    let (view, header) = selected_carriage(&node, pinned).await?;
    let input = spendable_fee_input(&node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() {
        return Err(error("use a separate fee UTXO outside registered bonds"));
    }
    let payload = paid_hex64::read(certificate, common_rebootstrap::MAX_FUNDING_CARRIER_BYTES).map_err(error)?;
    if !payload.starts_with(common_rebootstrap::KEY_BOUND_TAG) {
        return Err(error("initial recovery requires a successor-key-bound certificate"));
    }
    use misaka_palw_remote::tb1_exposure::recovery_review::{checked_recovery_template, reviewed_recovery_funding};
    let reviewed_candidate = reviewed_recovery_funding(
        port, &node.params, pinned, header.daa_score, header.blue_score, &payload, approved,
        input.point, &input.output.script_public_key, input.output.value, input.accepting_daa,
    ).await.map_err(error)?;
    // The independent review may span several index pages. Look for a new
    // competing spend and compare the actual template on the paying node.
    check_spendable_fee_input(&node, &input).await?;
    let address = kaspa_txscript::extract_script_pub_key_address(&input.output.script_public_key, node.params.prefix()).map_err(error)?;
    let template = node.client.get_block_template(address, Vec::new()).await.map_err(error)?;
    let current = worker_dag(&node).await?;
    if checked_recovery_template(&header, &current, &template).map_err(error)? != reviewed_candidate {
        return Err(error("recovery candidate changed before signing the fee"));
    }
    let source = input.point;
    let amount = input.output.value;
    let transaction = paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing recovery fee change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid recovery fee change"))?;
    let packet = serde_json::json!({"point":view.parent,"transactions":[transaction]});
    save(output, pinned, &node.params, &packet)?;
    println!("{}", serde_json::json!({"assignment":approved,"pinnedBlock":pinned,"sourceParent":view.parent,
        "transactionId":native.id(),"fundingOutpoint":source,"feeSompi":fee,"packet":output}));
    Ok(())
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Tb1ReleaseStage { Freeze, Batch, Reference }

async fn review_tb1_event_publication(node: &wallet::NodeView, tip: Hash64,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose, stage: Tb1ReleaseStage,
    close: Hash64, source: Option<Hash64>, files: &[std::path::PathBuf]) -> Result<Vec<u8>, CliError> {
    use kaspa_consensus_core::palw_tb1::{short_freeze::CERTIFICATE_BYTES, release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES};
    let (kind, cap) = match stage {
        Tb1ReleaseStage::Freeze if files.len() == 1 || files.len() == 3 => ("freeze", CERTIFICATE_BYTES),
        Tb1ReleaseStage::Batch if (3..=4).contains(&files.len()) => ("batch", MAX_SUCCESSOR_PACKET_BYTES),
        Tb1ReleaseStage::Reference if (3..=4).contains(&files.len()) => ("reference", MAX_SUCCESSOR_PACKET_BYTES),
        _ => return Err(error("invalid number of signed TB1 publication packets")),
    };
    let mut key = format!("{tip}/{}/{kind}/{close}/{}", purpose.name(), source.map_or_else(|| "-".into(), |h| h.to_string()));
    let mut packets = Vec::with_capacity(files.len());
    for path in files {
        let bytes = misaka_cli::paid_hex64::read(path, cap).map_err(error)?;
        key.push('/');
        key.push_str(&faster_hex::hex_string(&bytes));
        packets.push(bytes);
    }
    let response = read_with_transport_retry(|| node.client.get_palw_fence_schedule(
        kaspa_rpc_core::GetPalwFenceScheduleRequest { view: "tb1-event-publication-review-v5".into(), key: key.clone() },
    )).await.map_err(error)?;
    let max = CERTIFICATE_BYTES.max(12 + 4 * (4 + MAX_SUCCESSOR_PACKET_BYTES));
    if !response.available || !response.found || response.view_json.len() > 1024 + 2 * max {
        return Err(error("native KEY05 publication is unavailable for this candidate"));
    }
    let row: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
    let encoded = row["payload"].as_str().ok_or_else(|| error("missing native TB1 payload"))?;
    if row["version"] != 5 || row["point"] != tip.to_string() || row["close"] != close.to_string()
        || encoded.is_empty() || encoded.len() % 2 != 0 || encoded.len() > 2 * max {
        return Err(error("native TB1 publication review differs from the selected close"));
    }
    let mut bytes = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(error)?;
    if matches!(stage, Tb1ReleaseStage::Freeze) {
        kaspa_consensus_core::palw_tb1::short_freeze::ShortFreeze::authenticate_event_votes(
            &node.params, state, purpose, close, &packets, &bytes).map_err(error)?;
    } else {
        kaspa_consensus_core::palw_tb1::release_batch_carrier::authenticate_event_batch(
            &node.params, state, purpose, close, &packets, &bytes).map_err(error)?;
    }
    Ok(bytes)
}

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
    let exec = match purpose {
        RecoveryPurpose::Exec => Some(close),
        RecoveryPurpose::Panel => view.state.tb1_panel_close(close).map(|p| p.exec_close()),
        RecoveryPurpose::Role => None,
    };
    let assignment = exec.and_then(|block| view.state.tb1_exec_close_receipt(block)?.preparation_for(block))
        .and_then(|prep| view.state.tb1_common_preparation_assignment(prep));
    let event = assignment.map(|id| view.state.tb1_event_service(id)).transpose().map_err(error)?.unwrap_or(false);
    let event_payload = if event {
        Some(review_tb1_event_publication(&node, pinned, &view.state, purpose, stage, close, batch_block, files).await?)
    } else { None };
    let payload = match stage {
        Tb1ReleaseStage::Freeze if event => event_payload.ok_or_else(|| error("missing native KEY05 freeze"))?,
        Tb1ReleaseStage::Freeze => misaka_cli::tb1_release::freeze_payload(&node.params, &view.state, purpose, close, files).map_err(error)?,
        Tb1ReleaseStage::Batch | Tb1ReleaseStage::Reference => {
            use kaspa_consensus_core::palw_tb1::split_windows::Service;
            let service = if batch_block.is_some() { Service::Certificate } else { Service::Release };
            let batch = match event_payload {
                Some(batch) => batch,
                None => misaka_cli::tb1_release::batch_payload_at(&node.params, &view.state, purpose, close, files, service, view.parent_daa).map_err(error)?,
            };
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
                let original = if event {
                    misaka_cli::tb1_release::batch_payload_at_point(&node.params, &prior.state, purpose, close, files,
                        native.header.blue_score, native.header.daa_score)
                } else {
                    misaka_cli::tb1_release::batch_payload_at(&node.params, &prior.state, purpose, close, files, Service::Release, native.header.daa_score)
                }.map_err(error)?;
                if original != batch {
                    return Err(error("batch parent and selected state disagree about the release"));
                }
                reference
            } else {
                batch
            }
        }
    };
    let input = spendable_fee_input(&node, funding).await?;
    save_tb1_control(&node, &view, pinned, serde_json::json!({"close":close,"purpose":purpose.name()}), payload, input, None, output).await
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
    let input = spendable_fee_input(&node, funding).await?;
    let (blue, daa) = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
    let receipt = Handover::open(&view.state, Hash64::default(), pinned, blue, daa, &payload)
        .map_err(error)?.ok_or_else(|| error("successor opening is outside its start window or duty keys differ"))?;
    if receipt.assignment != statement.freeze || receipt.epoch_number != statement.generation {
        return Err(error("selected handover differs from the certified assignment or generation"));
    }
    let duty = view.state.tb1_common_service_duty(receipt.assignment).map_err(error)?
        .ok_or_else(|| error("missing successor duty"))?;
    if Allocation::check(&node.params, &view.state, receipt.assignment, &receipt.plan, blue,
        daa, duty.evidence_until_exclusive).map_err(error)?.is_none() {
        return Err(error("successor plan cannot reserve its stage capacity"));
    }
    let review = serde_json::json!({"successorAuthority":successor,"generation":receipt.epoch_number,
        "assignment":receipt.assignment,"sourceRound":receipt.source_round,"successorRound":receipt.round()});
    save_tb1_control(&node, &view, pinned, review, payload, input, Some((&head, (blue, daa))), output).await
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
    let input = spendable_fee_input(&node, funding).await?;
    let clock = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
    let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-handover-preview".into(), key: format!("{pinned}/{}", faster_hex::hex_string(&packet)),
    }).await.map_err(error)?;
    let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
    if !response.available || !response.found || response.now_daa != head.daa_score
        || review["point"] != pinned.to_string() || review["successorAuthority"] != successor.to_string() {
        return Err(error("handover is ineligible or differs from the requested tip or successor"));
    }
    save_tb1_control(&node, &view, pinned, review, packet, input, Some((&head, clock)), output).await
}

pub async fn fund_tb1_role_freeze(ctx: &Ctx, pinned: Hash64, terms: Option<&Path>, funding: &Path, output: &Path) -> CliResult {
    use kaspa_consensus_core::palw_tb1::common_role::{CommonRoleTerms, RoleSource};
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let source = RoleSource::selected(&view.state).map_err(error)?.ok_or_else(|| error("missing selected ROLE source"))?;
    let round = source.round();
    let schedule = source.schedule();
    let input = spendable_fee_input(&node, funding).await?;
    let clock = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
    if !node.params.palw_tb1_common_roles_active_at(clock.1)
        || !schedule.accepts_role_freeze_at(clock.0, clock.1)
        || view.state.tb1_common_role_freeze(round).map_err(error)?.is_some()
        || view.state.tb1_common_role_assignment(round).map_err(error)?.is_some() {
        return Err(error("selected ROLE round cannot freeze in the next candidate or already closed"));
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
        handover.opening.following_terms(&view.state, handover.assignment, &predecessor.terms).map_err(error)?
            .ok_or_else(|| error("invalid selected ROLE continuation"))?
    };
    terms.check_candidate_storage(&node.params).map_err(error)?;
    terms.check_release_storage_at(&node.params, clock.1).map_err(error)?;
    if terms.policy_root() != schedule.freeze_policy {
        return Err(error("ROLE terms differ from the selected freeze policy"));
    }
    let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-successor-ready".into(), key: "ROLE/selected".into(),
    }).await.map_err(error)?;
    if !response.available || !response.found || response.now_daa != head.daa_score {
        return Err(error("ROLE Ready cut unavailable at the pinned DAA"));
    }
    kaspa_consensus_core::palw_tb1::common_role::intent::check_quorum(&node.params,&view.state,&source,&terms,clock.1).map_err(error)?;
    let cut = qualified_ready_cut(&response.view_json, pinned, "ROLE", round)?;
    let mut payload = b"TB1CRF01".to_vec();
    payload.extend_from_slice(cut.as_byte_slice());
    borsh::to_writer(&mut payload, &terms).map_err(error)?;
    save_tb1_control(&node, &view, pinned, serde_json::json!({"readyCut":cut,"round":round,"purpose":"ROLE"}), payload,
        input, Some((&head, clock)), output).await
}

fn check_tb1_fee_clock(pinned: Hash64, header: Hash64, reviewed: (u64, u64), current: (u64, u64)) -> CliResult {
    if header != pinned || current != reviewed {
        return Err(error("TB1 candidate changed before fee signature or transmission"));
    }
    Ok(())
}

async fn save_tb1_control(
    node: &wallet::NodeView, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    pinned: Hash64, mut report: serde_json::Value, payload: Vec<u8>, input: misaka_cli::paid_hex64::Funding,
    reviewed: Option<(&kaspa_rpc_core::RpcHeader, (u64, u64))>, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::{config::Config, palw_state_v2::PalwBondKeyV2};
    if let Some((header, clock)) = reviewed {
        let current = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, header, &input).await.map_err(error)?;
        check_tb1_fee_clock(pinned, header.hash, clock, current)?;
        report["candidateBlue"] = serde_json::json!(clock.0);
        report["candidateDaa"] = serde_json::json!(clock.1);
    }
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("fee output is a registered bond or the selected tip changed"));
    }
    let amount = input.output.value;
    let entry = kaspa_consensus_core::tx::UtxoEntry::new(amount, input.output.script_public_key.clone(), input.accepting_daa, false);
    let transaction = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    if kaspa_consensus_core::palw_tb1::common_role::intent::is_control(&native.payload) {
        let (_, (_, daa)) = reviewed.ok_or_else(|| error("missing ROLE candidate clock"))?;
        kaspa_consensus_core::palw_tb1::common_role::funded::check_payment(&node.params, daa, &native, &entry, true).map_err(error)?;
    }
    let change = native.outputs.first().ok_or_else(|| error("missing TB1 control change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid TB1 control change"))?;
    save(output, pinned, &node.params, &serde_json::json!({"point":view.parent,"transactions":[transaction]}))?;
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
        palw_tb1::{common_role::handover::generation::receipt, rebootstrap::RecoveryPurpose,
            vss_public::successor_ready::{CommonVssEpoch, COMMON_JOINT_TAG}}};
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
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
    let (blue, daa) = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
    if blue >= exec.vss_and_freeze_blue[5] || daa >= exec.release_from_daa {
        return Err(error("joint Ready candidate reaches EXEC close or release"));
    }
    if receipt::active(&node.params, &view.state, assignment).map_err(error)? {
        // The committee read above is at the tip. Its committed carriage is
        // one edge older and must also describe an unprepared assignment.
        if view.state.tb1_common_joint_ready(assignment).map_err(error)?.is_some() {
            return Err(error("joint Ready already present in the committed parent"));
        }
        receipt::check_fresh_paid(&node.params, &view.state, &epoch, blue, daa).map_err(|why| error(format!(
            "joint Ready refused before fee signature at Blue {blue} DAA {daa}, EXEC Blue {} release DAA {}: {why}",
            exec.vss_and_freeze_blue[5], exec.release_from_daa)))?;
        let current = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
        check_tb1_fee_clock(pinned, head.hash, (blue, daa), current)?;
    }
    let amount = input.output.value;
    let payload = [COMMON_JOINT_TAG.as_slice(), assignment.as_byte_slice()].concat();
    let transaction = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(transaction.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing joint Ready change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid joint Ready change"))?;
    let packet = serde_json::json!({"point":view.parent,"transactions":[transaction]});
    save(output, pinned, &node.params, &packet)?;
    println!("{}", serde_json::json!({"assignment":assignment,"execReadyCut":cuts[0],"panelReadyCut":cuts[1],
        "pinnedBlock":pinned,"transactionId":native.id(),"feeSompi":fee,"packet":output}));
    Ok(())
}

async fn check_selected_vss_cut(node: &wallet::NodeView, preceding_cut: Hash64, expected_blue: u64) -> CliResult {
    let cut = node.client.get_block(preceding_cut, false).await.map_err(error)?;
    if cut.header.hash != preceding_cut || cut.header.blue_score != expected_blue
        || !cut.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == preceding_cut) {
        return Err(error("VSS packet names a different selected phase boundary"));
    }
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
    let expected_blue = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[usize::from(phase)];
    check_selected_vss_cut(&node, preceding_cut, expected_blue).await?;
    let input = spendable_fee_input(&node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("fee output is a registered bond or the selected tip changed"));
    }
    let clock = misaka_cli::paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
    if !node.params.palw_tb1_common_roles_active_at(clock.1)
        || !kaspa_consensus_core::palw_tb1::vss_public::funding::can_fund_public_phase(&epoch.plan, purpose, phase.into(), clock)
        || worker_sink(&node).await? != pinned {
        return Err(error("VSS candidate or selected tip changed outside the preparation window"));
    }
    let amount = input.output.value;
    let tx = misaka_cli::paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let native = Transaction::try_from(tx.clone()).map_err(error)?;
    let change = native.outputs.first().ok_or_else(|| error("missing VSS change"))?.value;
    let fee = amount.checked_sub(change).ok_or_else(|| error("invalid VSS change"))?;
    save(output, pinned, &node.params, &serde_json::json!({"point":view.parent,"transactions":[tx]}))?;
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

fn accepted_panel_policy_context(
    params: &kaspa_consensus_core::config::params::Params,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, close: Hash64, review_daa: u64,
) -> Result<(Hash64, [u8; 64]), CliError> {
    if state.tb1_exec_close_receipt(close).and_then(|receipt| receipt.preparation_for(close)).is_none() {
        return Err(error("PANEL policy requires the original EXEC close in committed history"));
    }
    let (scheduled, chain) = panel_policy_context(params, review_daa)?;
    let policy = kaspa_consensus_core::palw_tb1::panel_policy::panel_policy_for_accepted_exec(state, close, scheduled);
    Ok((policy, chain))
}

async fn selected_panel_intake(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    head: &kaspa_rpc_core::RpcHeader, close: Hash64, daa: u64, packet: Option<&[u8]>,
) -> Result<kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake, CliError> {
    use kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake;
    let (policy, _) = accepted_panel_policy_context(&node.params, state, close, daa)?;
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
    let prep = state.tb1_exec_close_receipt(close).and_then(|r| r.preparation_for(close))
        .ok_or_else(|| error("missing local PANEL preparation"))?;
    let epoch = state.tb1_common_prepared_epoch(prep).map_err(error)?
        .ok_or_else(|| error("missing local PANEL epoch"))?;
    let panel = &epoch.plan.rounds[1];
    if epoch.has_selected_joint() != review.edge.is_some()
        || review.edge.is_some_and(|e| e.floor != panel.vss_and_freeze_blue[5] || e.blue <= head.blue_score
            || e.daa < head.daa_score || e.daa >= panel.release_from_daa || (daa != head.daa_score && daa != e.daa)
            || (e.due && e.blue < e.floor) || review.target_blue != if e.due {e.blue} else {e.floor})
        || (review.edge.is_none() && (review.target_blue <= head.blue_score || review.target_blue != panel.vss_and_freeze_blue[5])) {
        return Err(error("PANEL response differs from original prepared calendar"));
    }
    if review.tip != head.hash || review.tip_daa != head.daa_score || review.close != close
        || review.policy != policy || review.review_daa != daa
        || review.assignments.is_some() != packet.is_some() {
        return Err(error("PANEL intake review differs from the selected header or requested policy"));
    }
    Ok(review)
}

pub async fn review_panel_intake(ctx: &Ctx, pinned: Hash64, close: Hash64) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let review = selected_panel_intake(&node, &view.state, &head, close, head.daa_score, None).await?;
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
    let court_receipts = misaka_palw_sdk::paid_court::selected_court(&view.state, claim).map_err(error)?;
    selected_carriage_header(&node, pinned, view.parent, view.committed_root).await?;
    println!("{}", serde_json::json!({
        "pinnedBlock": pinned, "stateParent": view.parent, "stateParentDaa": view.parent_daa,
        "palwCommitment": view.committed_root, "parentStateRoot": view.state_root, "claim": claim,
        "courtReceipts":court_receipts,
        "original": original.map(|(block, deadline)| serde_json::json!({"block": block, "deadlineDaa": deadline})),
        "originalAdmissionDaa": admission_daa,
        "panel": panel, "approvalBlock": view.state.qf1_panel_approval_block(claim), "courtOutcome": court, "publicFinalReceipt": final_receipt,
    }));
    Ok(())
}

use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::ProviderArchiveV1;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PanelMaterial { claim: Hash64, original_block: Hash64, material: Hash64 }

async fn validate_panel_archive(
    node: &wallet::NodeView, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    head: &kaspa_rpc_core::RpcHeader, close: Hash64, slot: u64, claim: Hash64, original: Hash64,
    directory: &Path, manifest: ProviderArchiveV1,
) -> Result<PanelMaterial, CliError> {
    use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork;
    if manifest.genesis != node.params.genesis.hash || manifest.close != close || manifest.slot != slot
        || manifest.claim != claim || manifest.original_block != original
        || !view.state.qf1_panel_intake_slot_matches(close, slot, claim, original) {
        return Err(error("material manifest differs from the selected PANEL intake"));
    }
    let (_, chain) = panel_policy_context(&node.params, head.daa_score)?;
    let close_body = qf1_source_body(node, &view.state, close).await?;
    let origin = qf1_source_body(node, &view.state, original).await?;
    let work = HistoryWork::from_original(chain, &view.state, claim, &origin, &close_body)
        .map_err(error)?.ok_or_else(|| error("selected Original material is unavailable"))?;
    let directory = directory.to_path_buf();
    let material = tokio::task::spawn_blocking(move || {
        manifest.validate(&directory, Hash64::from_bytes(chain), &work)?;
        Ok::<_, std::io::Error>(manifest.commitment())
    }).await.map_err(error)?.map_err(error)?;
    Ok(PanelMaterial { claim, original_block: original, material })
}

pub async fn prepare_panel_assignments(
    ctx: &Ctx, pinned: Hash64, close: Hash64, materials: Option<&Path>, received: Option<&Path>, provider_seed: &Path, output: &Path,
) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let review = selected_panel_intake(&node, &view.state, &head, close, head.daa_score, None).await?;
    let supplied = if let Some(directory) = received {
        let mut supplied = Vec::with_capacity(review.rows.len());
        for (slot, claim, row) in &review.rows {
            let directory = directory.join(claim.to_string()).join(row.original_block.to_string());
            let bytes = misaka_cli::paid_hex64::read(&directory.join("manifest.json"), 4096).map_err(error)?;
            let manifest = serde_json::from_slice(&bytes).map_err(error)?;
            supplied.push(validate_panel_archive(&node, &view, &head, close, *slot, *claim, row.original_block,
                &directory, manifest).await?);
        }
        supplied
    } else {
        let path = materials.ok_or_else(|| error("PANEL preparation requires received archives or an external commitment list"))?;
        serde_json::from_slice(&misaka_cli::paid_hex64::read(path, 64 << 10).map_err(error)?).map_err(error)?
    };
    sign_panel_assignments(&node, &view, &head, close, review, supplied, provider_seed, output).await
}

async fn sign_panel_assignments(
    node: &wallet::NodeView, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    head: &kaspa_rpc_core::RpcHeader, close: Hash64,
    review: kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake,
    supplied: Vec<PanelMaterial>, provider_seed: &Path, output: &Path,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::panel_policy::{MATERIAL_DOMAIN, public_panel_policy_by_id};
    use libcrux_ml_dsa::ml_dsa_87;
    use misaka_cli::paid_hex64::{randomness, seed};
    use std::io::Write;
    let pinned = head.hash;
    let (_, chain) = panel_policy_context(&node.params, head.daa_score)?;
    let policy = public_panel_policy_by_id(&node.params, review.policy).map_err(error)?;
    review.require_due().map_err(error)?;
    if let Some(edge) = review.edge {
        let fresh = selected_panel_intake(node, &view.state, head, close, edge.daa, None).await?;
        if fresh.edge != Some(edge) || fresh.rows != review.rows || fresh.committed_root != review.committed_root
            || fresh.policy != review.policy {
            return Err(error("selected PANEL candidate changed before signing"));
        }
    }
    let intake = review.rows;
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
        let _writer = node.writer()?;
        let sig = ml_dsa_87::sign(&signer.signing_key, &msg, MATERIAL_DOMAIN, randomness().map_err(error)?)
            .map_err(|_| error("PANEL material signature failed"))?;
        signatures.push((item.material, sig));
    }
    let rows: Vec<_> = signatures.iter().map(|(material, sig)| (*material, sig)).collect();
    let packet = policy.carrier(close, &rows);
    let checked = selected_panel_intake(node, &view.state, head, close, head.daa_score, Some(&packet)).await?;
    checked.require_due().map_err(error)?;
    if checked.edge != review.edge { return Err(error("PANEL clock changed while signing")); }
    let target = checked.target_blue;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("PANEL intake changed")); }
    let _writer = node.writer()?;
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
    let review = selected_panel_intake(&node, &view.state, &head, close, head.daa_score, Some(&payload)).await?;
    review.require_due().map_err(error)?;
    let target = review.target_blue;
    let assignments = review.assignments.ok_or_else(|| error("missing signed PANEL assignments"))?;
    let input = spendable_fee_input(&node, funding).await?;
    paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned { return Err(error("PANEL intake changed")); }
    if let Some(edge) = review.edge {
        let fresh = selected_panel_intake(&node, &view.state, &head, close, edge.daa, Some(&payload)).await?;
        if fresh.edge != Some(edge) || fresh.committed_root != review.committed_root || fresh.assignments.as_ref() != Some(&assignments) {
            return Err(error("PANEL selected clock or intake changed before fee signing"));
        }
    }
    let _writer = node.writer()?;
    let tx = paid_hex64::fund(&Config::new(node.params.clone()), input, payload).map_err(error)?;
    let packet = serde_json::json!({"point":view.parent,"commonPanelExecClose":close,"assignments":assignments,
        "closeBlueScore":target,"transactions":[tx]});
    save(output, pinned, &node.params, &packet)?;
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
    save(output, pinned, &node.params, &packet)?;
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
    let (view,head)=selected_carriage(&node,pinned).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink!=pinned {return Err(error("SCHEDULE enrollment tip changed"));}
    // The enrollment keys come from the committed parent. Check the
    // creation boundary at the pinned header, which can already be newer.
    kaspa_consensus_core::pq_accounts::auth_limits::check_schedule_creation(&node.params, head.daa_score).map_err(error)?;
    let proofs = {
        let _writer = node.writer()?;
        misaka_palw_remote::tb1_exposure::common_keys::sign_schedule_enrollment(&node.params,&view.state,&body,seat,custody).map_err(error)?
    };
    if node.client.get_block_dag_info().await.map_err(error)?.sink!=pinned {return Err(error("SCHEDULE enrollment tip changed"));}
    let _writer = node.writer()?;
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
    let auth = kaspa_consensus_core::pq_accounts::auth_limits::check_schedule_creation(&node.params, head.daa_score).map_err(error)?;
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
    save(output,pinned,&node.params,&serde_json::json!({"point":view.parent,"transactions":[tx]}))?;
    println!("{}",serde_json::json!({"assignment":body.assignment,"round":body.round,"pinnedBlock":pinned,"output":output,"scheduleQualification":auth}));
    Ok(())
}

async fn check_split_binding_origin(node: &wallet::NodeView, pinned: Hash64) -> CliResult {
    let anchor = kaspa_consensus_core::palw_tb1::split_contract::history_anchor(&node.params);
    let block = node.client.get_block(anchor, false).await.map_err(error)?;
    if block.header.hash != anchor || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == anchor)
        || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1 split contract requires its adopted ancestor and the current selected sink"));
    }
    Ok(())
}

fn successor_proposal(path: &Path) -> Result<kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal, CliError> {
    use kaspa_consensus_core::palw_tb1::split_contract::default_schedule::PROPOSAL_BYTES;
    let bytes = misaka_cli::paid_hex64::read(path, PROPOSAL_BYTES).map_err(error)?;
    if bytes.len() != PROPOSAL_BYTES { return Err(error("default successor proposal has a different wire extent")); }
    borsh::from_slice(&bytes).map_err(error)
}

fn default_successor_required(
    node: &wallet::NodeView, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    assignment: Hash64,
) -> Result<bool, CliError> {
    let daa = state.last_point().ok_or_else(|| error("missing TB1 state point"))?.daa_score;
    kaspa_consensus_core::palw_tb1::split_contract::default_schedule::required_for_assignment(
        &node.params, state, assignment, daa,
    ).map_err(error)
}

struct ReviewedSuccessorProposal {
    proposal: kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal,
    terms: Hash64,
    details: serde_json::Value,
    source: Option<kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1>,
}

/// Reopen the proposal source through a selected child that authenticates its state.
/// The adopted history limits bound header reads; a changed chain never permits signing.
async fn successor_proposal_source(
    node: &wallet::NodeView, pinned: Hash64, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    assignment: Hash64, proposal: &kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal,
) -> Result<Option<kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1>, CliError> {
    let point = state.last_point().ok_or_else(|| error("missing successor proposal state"))?;
    if point.block == proposal.source_parent || state.tb1_successor_proposal(assignment).map_err(error)?.is_some() { return Ok(None); }
    let profile = node.params.isolated_gc2_profile_at(point.daa_score).ok_or_else(|| error("missing successor history profile"))?;
    let limits = profile.manifest().history;
    let mut cursor = pinned;
    let mut previous_blue = u64::MAX;
    for _ in 0..limits.max_parent_reads.min(limits.max_parent_edges) {
        let block = read_with_transport_retry(|| node.client.get_block(cursor, false)).await.map_err(error)?;
        let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
        let selected = block.verbose_data.as_ref().filter(|v| v.is_chain_block && v.hash == cursor)
            .ok_or_else(|| error("successor proposal source left the selected chain"))?;
        if block.header.hash != cursor || kaspa_consensus_core::hashing::header::hash(&header) != cursor
            || header.blue_score >= previous_blue || !header.direct_parents().contains(&selected.selected_parent_hash) {
            return Err(error("successor proposal ancestry has an invalid header or parent"));
        }
        if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION {
            let bound = kaspa_consensus_core::palw_gc2::header::PinnedGc2Header::read(profile, &header, cursor)
                .map_err(|why| error(format!("successor proposal ancestry header binding: {why:?}")))?;
            if bound.declared_security_parent() != selected.selected_parent_hash {
                return Err(error("successor proposal ancestry differs from the authenticated SecurityParent"));
            }
        }
        if selected.selected_parent_hash == proposal.source_parent {
            let (source, _) = selected_carriage(node, cursor).await?;
            if source.parent != proposal.source_parent || source.state.last_point().map(|p| p.block) != Some(proposal.source_parent) {
                return Err(error("successor proposal source differs from authenticated carriage"));
            }
            return Ok(Some(source));
        }
        previous_blue = header.blue_score;
        cursor = selected.selected_parent_hash;
    }
    Err(error("successor proposal source exceeds the adopted bounded history review; no signature was made"))
}

async fn checked_successor_proposal_terms(
    node: &wallet::NodeView, pinned: Hash64, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    assignment: Hash64,
    requested: Option<&kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal>,
) -> Result<ReviewedSuccessorProposal, CliError> {
    use kaspa_consensus_core::palw_tb1::split_contract::{self, default_schedule::{DefaultScheduleProposal, PROPOSAL_BYTES}};
    let point = state.last_point().ok_or_else(|| error("missing TB1 state point"))?;
    let requested_bytes = requested.map(borsh::to_vec).transpose().map_err(error)?;
    let key = match &requested_bytes {
        Some(bytes) => format!("{pinned}/{assignment}/{}", faster_hex::hex_string(bytes)),
        None => format!("{pinned}/{assignment}"),
    };
    let response = read_with_transport_retry(|| node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
        view: "tb1-successor-proposal-v6".into(), key: key.clone(),
    })).await.map_err(error)?;
    let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
    if !response.available || !response.found || response.now_daa != point.daa_score
        || review["point"] != pinned.to_string() || review["statePoint"] != point.block.to_string()
        || review["assignment"] != assignment.to_string() {
        return Err(error("default successor proposal differs from the native selected-parent view"));
    }
    let encoded = review["proposalHex"].as_str().filter(|s| s.len() == 2 * PROPOSAL_BYTES)
        .ok_or_else(|| error("native successor proposal has a different wire extent"))?;
    let mut bytes = [0; PROPOSAL_BYTES];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(error)?;
    if requested_bytes.as_ref().is_some_and(|expected| expected.as_slice() != bytes.as_slice()) {
        return Err(error("native review changed the previously reviewed successor proposal"));
    }
    let proposal: DefaultScheduleProposal = borsh::from_slice(&bytes).map_err(error)?;
    let source = successor_proposal_source(node, pinned, state, assignment, &proposal).await?;
    let details = split_contract::proposal_signing_terms_details(
        &node.params, state, assignment, point.daa_score, &proposal, source.as_ref().map(|view| &view.state),
    ).map_err(error)?;
    let terms: Hash64 = details["termsId"].as_str().ok_or_else(|| error("missing successor terms digest"))?.parse().map_err(error)?;
    if review["terms"] != details || node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("default successor proposal differs from deterministic derivation or selected tip changed"));
    }
    Ok(ReviewedSuccessorProposal { proposal, terms, details, source })
}

pub async fn review_tb1_key_terms(
    ctx: &Ctx, pinned: Hash64, assignment: Hash64, event_service: bool, output_proposal: Option<&Path>, funding: Option<&Path>,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::split_contract;
    use std::io::Write;
    let node = wallet::connect(ctx).await?;
    let (view, _) = selected_carriage(&node, pinned).await?;
    let daa = view.state.last_point().ok_or_else(|| error("missing TB1 state point"))?.daa_score;
    check_split_binding_origin(&node, pinned).await?;
    let default = default_successor_required(&node, &view.state, assignment)?;
    if default && event_service { return Err(error("new successor duties require the profile's default proposal")); }
    let reviewed = if default { Some(checked_successor_proposal_terms(&node, pinned, &view.state, assignment, None).await?) } else { None };
    let (terms, details) = if let Some(reviewed) = &reviewed {
        (reviewed.terms, reviewed.details.clone())
    } else if event_service {
        (split_contract::event_signing_terms(&node.params, &view.state, assignment, daa).map_err(error)?,
         split_contract::event_signing_terms_details(&node.params, &view.state, assignment, daa).map_err(error)?)
    } else {
        (split_contract::signing_terms(&node.params, &view.state, assignment, daa).map_err(error)?,
         split_contract::signing_terms_details(&node.params, &view.state, assignment, daa).map_err(error)?)
    };
    let binding_funding = if let Some(path) = funding {
        let input = spendable_fee_input(&node, path).await?;
        Some(misaka_cli::paid_hex64::quote_selected_tb1_key_binding(&node.params, &view.state, assignment, &input, reviewed.is_some()).map_err(error)?)
    } else { None };
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during unsigned binding review"));
    }
    if let Some(path) = output_proposal {
        let proposal = reviewed.as_ref().ok_or_else(|| error("this historical contract has no default successor proposal"))?;
        let bytes = borsh::to_vec(&proposal.proposal).map_err(error)?;
        persist_new(path, |file| file.write_all(&bytes).map_err(error))?;
    }
    println!("{}", serde_json::json!({"pinnedBlock":pinned,"statePoint":view.parent,"assignment":assignment,
        "splitTerms":terms,"terms":details,"defaultSchedule":default,
        "successorProposal":output_proposal,"bindingFunding":binding_funding,
        "proposalHex":reviewed.as_ref().map(|r| borsh::to_vec(&r.proposal).map(|b| faster_hex::hex_string(&b))).transpose().map_err(error)?,
        "successorScheduleCommitment":reviewed.as_ref().map(|r| r.proposal.opening.commitment()),
        "eventService":event_service || default,
        "consent": if default { "All four new seats and the predecessor quorum authenticate the same derived proposal and source." }
        else if event_service { "All four new seats bind identical EXEC/PANEL terms. The predecessor quorum authorizes that event contract." }
        else { "The original contract and its previously adopted service terms remain in force." }}));
    Ok(())
}

pub async fn prove_tb1_keys(
    ctx: &Ctx, pinned: Hash64, assignment: Hash64, seat: u8, custody: &Path, output: &Path,
    split_terms: Option<Hash64>, proposal_path: Option<&Path>, funding: Option<&Path>,
) -> CliResult {
    let requested = proposal_path.map(successor_proposal).transpose()?;
    let node = wallet::connect(ctx).await?;
    let (view, header) = selected_carriage(&node, pinned).await?;
    let child = kaspa_consensus_core::header::Header::try_from(&header).map_err(error)?;
    kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::OwnerView::Carried(&view, &child)
        .check(&node.params, assignment, seat).map_err(error)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1 possession signatures require the current sink"));
    }
    let default = default_successor_required(&node, &view.state, assignment)?;
    if split_terms.is_some() || default { check_split_binding_origin(&node, pinned).await?; }
    let reviewed = if requested.is_some() || default {
        let reviewed = checked_successor_proposal_terms(&node, pinned, &view.state, assignment, requested.as_ref()).await?;
        if split_terms != Some(reviewed.terms) { return Err(error("default successor proposal requires its explicitly reviewed terms digest")); }
        Some(reviewed)
    } else { None };
    if funding.is_none() && (reviewed.is_some() || (
        kaspa_consensus_core::palw_tb1::common_role::funded::active(&node.params, view.state.last_point().ok_or_else(||error("missing selected ROLE state"))?.daa_score)
        && view.state.tb1_role_key_lock(assignment).map_err(error)?.is_some()
    )) {
        return Err(error("scheduled or bounded ROLE proofs require --funding before the signature journal is locked"));
    }
    let binding_funding = if let Some(path) = funding {
        let input = spendable_fee_input(&node, path).await?;
        Some(misaka_cli::paid_hex64::quote_selected_tb1_key_binding(&node.params, &view.state, assignment, &input, reviewed.is_some()).map_err(error)?)
    } else { None };
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during binding fee preflight; no signature was made"));
    }
    // No RPC or await between creating all four signatures and fsync.
    let proof_bytes = tb1_binding_journal::retain_possessions(output, || {
        misaka_palw_remote::tb1_exposure::common_keys::prepare_common_role_key_proofs_with_proposal(
            &node.params, &view.state, assignment, seat, custody, split_terms,
            reviewed.as_ref().map(|r| &r.proposal), reviewed.as_ref().and_then(|r| r.source.as_ref()).map(|s| &s.state),
        ).map_err(error)
    })?;
    let current = node.client.get_block_dag_info().await.map_err(|e| error(format!(
        "TB1 possession signatures saved but selected tip check failed ({e}). Recheck the original without signing again"
    )))?;
    if current.sink != pinned {
        return Err(error("selected tip changed. TB1 possession signatures saved. Recheck the original without signing again"));
    }
    println!("{}", serde_json::json!({"pinnedBlock":pinned,"assignment":assignment,"seat":seat,"proofBytes":proof_bytes,
        "splitTerms":split_terms,"bindingFunding":binding_funding,"successorScheduleCommitment":reviewed.as_ref().map(|r| r.proposal.opening.commitment()),"output":output}));
    Ok(())
}

pub async fn prepare_tb1_binding(
    ctx: &Ctx, pinned: Option<Hash64>, pin_file: Option<&Path>, assignment: Hash64, seat: u8, owner: &Path, custody: Option<&Path>,
    proofs_file: Option<&Path>, owner_journal: Option<&Path>, funding: &Path, destination: &Path,
    split_terms: Option<Hash64>, proposal_path: Option<&Path>,
) -> CliResult {
    use misaka_cli::paid_hex64;
    use misaka_palw_remote::tb1_exposure::common_keys::{COMMON_ROLE_KEY_PROOF_BYTES, SCHEDULE_ROLE_KEY_PROOF_BYTES};
    let requested = proposal_path.map(successor_proposal).transpose()?;
    let node = wallet::connect(ctx).await?;
    let pinned = reviewed_pin::receive(pinned, pin_file, std::time::Duration::from_secs(60)).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1_PIN_STALE_BEFORE_SIGNING: TB1 key registration requires the current sink"));
    }
    let (view, header) = selected_carriage(&node, pinned).await?;
    let child = kaspa_consensus_core::header::Header::try_from(&header).map_err(error)?;
    kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::OwnerView::Carried(&view, &child)
        .check(&node.params, assignment, seat).map_err(error)?;
    let input = spendable_fee_input(&node, funding).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1_PIN_STALE_BEFORE_SIGNING: selected tip changed during TB1 key registration review"));
    }
    let default = default_successor_required(&node, &view.state, assignment)?;
    if split_terms.is_some() || default { check_split_binding_origin(&node, pinned).await?; }
    let reviewed = if requested.is_some() || default {
        let reviewed = checked_successor_proposal_terms(&node, pinned, &view.state, assignment, requested.as_ref()).await?;
        if split_terms != Some(reviewed.terms) { return Err(error("default successor proposal requires its explicitly reviewed terms digest")); }
        Some(reviewed)
    } else { None };
    let proposal = reviewed.as_ref().map(|r| &r.proposal);
    let source = reviewed.as_ref().and_then(|r| r.source.as_ref()).map(|s| &s.state);
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1_PIN_STALE_BEFORE_SIGNING: selected tip changed before TB1 key binding"));
    }
    // Pin the immutable request before authorizing either the duty or the fee.
    // A moved sink must leave the signed transaction recoverable without a second signature.
    let (directory, proofs) = match (custody, proofs_file, owner_journal) {
        (Some(keys), None, None) => (keys, None),
        (None, Some(path), Some(journal)) => {
            let limit = if proposal.is_some() { SCHEDULE_ROLE_KEY_PROOF_BYTES } else { COMMON_ROLE_KEY_PROOF_BYTES };
            (journal, Some(paid_hex64::read(path, limit).map_err(error)?))
        }
        _ => return Err(error("supply --custody or both --proofs-file and --owner-journal")),
    };
    let stage = directory.join(format!("funded-tb1-key-{assignment}-{seat}"));
    let request = serde_json::json!({
        "version": 1, "genesis": node.params.genesis.hash, "block": pinned, "parent": view.parent,
        "assignment": assignment, "seat": seat, "owner": owner, "terms": split_terms,
        "proposal": proposal.map(|p| p.opening.commitment()),
        "proofs": proofs.as_ref().map(signing_journal::digest).transpose()?,
        "input": input.point, "output": input.output, "daa": input.accepting_daa, "cap": input.approved_fee_cap()
    });
    let packet = tb1_binding_journal::retain(&stage, &request, || {
        paid_hex64::prepare_carried_tb1_key_binding(
            &node.params, &view, &child, assignment, seat, owner, directory, proofs.as_deref(), input, split_terms, proposal, source,
        ).map_err(error)
    })?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed after TB1 signing; funded binding retained in its signing journal; no submission"));
    }
    save(destination, pinned, &node.params, &packet)?;
    println!("{packet}");
    Ok(())
}

pub async fn moe3_source_template(ctx: &Ctx, original_block: Hash64, output_request: Option<&Path>) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let sink = node.client.get_block_dag_info().await.map_err(error)?.sink;
    let (producer_request, template, claim) = checked_source_template(&node, sink, original_block).await?;
    if let Some(path) = output_request { write_new_json(path, &producer_request)?; }
    println!("{}", serde_json::json!({"claim":claim,"originalBlock":original_block,"sink":sink,"producerRequest":producer_request,"template":template}));
    Ok(())
}

async fn checked_source_template(node: &wallet::NodeView, sink: Hash64, original_block: Hash64)
    -> Result<(serde_json::Value, kaspa_rpc_core::GetBlockTemplateResponse, Hash64), CliError> {
    use kaspa_consensus_core::{block::Block, palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
    use kaspa_consensus_core::palw_state_v2::moe3_award;
    let (view, head) = selected_carriage(node, sink).await?;
    // The selected Original receipt below binds either source of the body to this carriage.
    let original = qf1_source_body(node, &view.state, original_block).await?;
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
        let ordinary = claim_template(node, sink, address.clone(), Vec::new()).await?;
        let header = &ordinary.block.header;
        if !ordinary.is_synced || !header.parents_by_level.first().is_some_and(|parents| parents.contains(&sink))
            || header.daa_score < head.daa_score || node.client.get_block_dag_info().await.map_err(error)?.sink != sink {
            return Err(error("MOE3 source contract requires a synchronized candidate on the pinned sink"));
        }
        expiry_burn = node.params.moe3_market_burn_active(header.daa_score);
    }
    let extra = if view.state.qf1_has_deferred_award(job.claim) {
        moe3_award::deferred_source_template_request(genesis, job)
    } else {
        moe3_award::source_template_request_at(genesis, job, expiry_burn)
    };
    let producer_request = serde_json::json!({"parent":sink,"extraData":std::str::from_utf8(&extra).map_err(error)?});
    let template = claim_template(node, sink, address, extra).await?;
    let block = Block::try_from(template.block.clone()).map_err(error)?;
    if !template.is_synced || !block.header.direct_parents().contains(&sink)
        || node.client.get_block_dag_info().await.map_err(error)?.sink != sink {
        return Err(error("MOE3 template requires a synchronized node and a current source parent"));
    }
    misaka_cli::paid_hex64::check_source_subsidy(&node.params, &view.state, &block, job).map_err(error)?;
    Ok((producer_request, template, job.claim))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CourtFilingKind {
    PaidSplit,
    RetainedOpening,
    SuppliedOpening,
    Parameter,
    VerdictEvidence,
}

fn court_filing_kind(payload: &[u8]) -> Option<CourtFilingKind> {
    use kaspa_consensus_core::palw_tb1::{panel_material::PUBLIC_END_REQUEST_TAG, qf1_terminal_carrier::{PARAMETER_TAG, TAG}};
    if payload.starts_with(kaspa_consensus_core::palw_tb1::split_filing::TAG) { return Some(CourtFilingKind::PaidSplit); }
    if payload.starts_with(PARAMETER_TAG) { return Some(CourtFilingKind::Parameter); }
    if payload.starts_with(TAG) { return Some(CourtFilingKind::VerdictEvidence); }
    match payload.strip_prefix(PUBLIC_END_REQUEST_TAG)?.get(64)? {
        0x82 | 0x84 => Some(CourtFilingKind::RetainedOpening),
        0x83 => Some(CourtFilingKind::SuppliedOpening),
        _ => None,
    }
}

// These are the only paid claim groups whose members must all travel
// together through the ordinary submission path. References and disclosures
// are shared with other transitions and cannot identify the group alone.
fn claim_group_marker(payload: &[u8]) -> bool {
    use kaspa_consensus_core::{palw_state_v2::moe3_award, palw_tb1::{panel_reply_carrier, qf1_work_carrier}};
    payload.starts_with(panel_reply_carrier::TAG) || payload == qf1_work_carrier::FINAL_TAG || payload == moe3_award::TAG
}

async fn claim_template(node: &wallet::NodeView, tip: Hash64, address: kaspa_addresses::Address, extra: Vec<u8>)
    -> Result<kaspa_rpc_core::GetBlockTemplateResponse, CliError> {
    let mut attempt = 0;
    loop {
        match node.client.get_block_template(address.clone(), extra.clone()).await {
            Ok(template) => return Ok(template),
            Err(reason) => {
                let Some(ms) = misaka_cli::paid_hex64::claim_template_retry_ms(&reason, attempt) else { return Err(error(reason)) };
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                // A changed sink requires a fresh duty and deadline review by
                // the follower using the saved packet and original acceptance pin.
                if worker_sink(node).await? != tip { return Err(error(reason)); }
            }
        }
    }
}

// The three single-carrier reviews below rely on the candidate state and
// clock. A same-sink merge can change either while fee checks are in flight.
async fn reviewed_tb1_template(
    node: &wallet::NodeView, head: &kaspa_rpc_core::RpcHeader, tx: &Transaction,
) -> Result<(kaspa_consensus_core::block::Block, misaka_palw_remote::tb1_exposure::recovery_review::RecoveryCandidate), CliError> {
    use misaka_palw_remote::tb1_exposure::recovery_review::RecoveryCandidate;
    let tip = head.hash;
    let block = lifecycle_template(node, tip, tx).await?;
    let dag = worker_dag(node).await?;
    let h = &block.header;
    let checked = RecoveryCandidate::checked(
        (tip, head.daa_score, head.blue_score), (dag.sink, dag.virtual_daa_score, &dag.virtual_parent_hashes),
        h.direct_parents(), h.daa_score, h.blue_score, h.palw_state_root,
    ).map_err(error)?;
    Ok((block, checked))
}

async fn lifecycle_template(node: &wallet::NodeView, tip: Hash64, tx: &Transaction)
    -> Result<kaspa_consensus_core::block::Block, CliError> {
    let change = tx.outputs.first().ok_or_else(|| error("missing funded carrier change output"))?;
    let address = kaspa_txscript::extract_script_pub_key_address(&change.script_public_key, node.params.prefix()).map_err(error)?;
    let template = if claim_group_marker(&tx.payload) {
        claim_template(node, tip, address, Vec::new()).await?
    } else {
        node.client.get_block_template(address, Vec::new()).await.map_err(error)?
    };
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
    let body = read_with_transport_retry(|| node.client.get_block(hash, true)).await.map_err(error)?;
    let block = kaspa_consensus_core::block::Block::try_from(body).map_err(error)?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash)
        .map_err(|why| error(format!("invalid QF1 source body: {why:?}")))?;
    Ok(block)
}

/// A retained packet may outlive the branch on which its fee inputs were
/// selected. Only the matching two-carrier reply can use reserved change.
fn check_reserved_supplier_spends(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, native: &[Transaction],
) -> CliResult {
    use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
    use kaspa_consensus_core::palw_tb1::panel_material::REPLY_TAG;
    if !native.iter().flat_map(|tx| &tx.inputs).any(|input| state.qf1_supplier_input_reserved(input.previous_outpoint)) {
        return Ok(());
    }
    let (source, reference) = Moe2AwardSource::from_transactions_with_carrier(native).map_err(|err| error(err.reason()))?;
    let reply = native.iter().find(|tx| tx.payload.starts_with(REPLY_TAG))
        .ok_or_else(|| error("signed fee input is now reserved for a Court response"))?;
    let claim = source.reference.claim;
    let funding = state.qf1_current_supplier_reply_funding(claim).ok_or_else(|| error("selected Claim lacks its input pair or remaining fee authority"))?;
    if native.len() != 2 || [reply, reference].iter().zip(funding.inputs).any(|(tx, point)|
        !matches!(tx.inputs.as_slice(), [input] if input.previous_outpoint == point)) {
        return Err(error("signed supplier packet differs from its current input pair or remaining fee authority"));
    }
    Ok(())
}

pub(crate) fn check_miner_registration_packet(
    params: &kaspa_consensus_core::config::params::Params, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, miner: &misaka_cli::paid_hex64::MinerAuthorization,
    packet: &serde_json::Value,
) -> CliResult {
    let wire: Vec<RpcTransaction> = serde_json::from_value(packet["transactions"].clone()).map_err(error)?;
    use kaspa_consensus_core::palw_tb1::exec_close_carrier::{ExecCloseCarrier, EXEC_CLOSE_CARRIER_TAG};
    let mut closes = wire.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = closes.next().ok_or_else(|| error("missing registration close for miner preflight"))?;
    if closes.next().is_some() { return Err(error("multiple registration closes in miner preflight")); }
    let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), params.max_block_mass as usize)
        .map_err(|e| error(format!("invalid registration close: {e:?}")))?;
    miner.check_proposed_slot(params, state, &close).map_err(error)?;
    let inputs = wire.into_iter().flat_map(|tx| tx.inputs).map(|input| input.previous_outpoint.into());
    miner.check_registration_funding(state, inputs).map_err(error)
}

pub(crate) fn check_new_miner_output(path: &Path) -> CliResult {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(error(e)),
        Ok(_) => Err(error("miner output exists; inspect and retry the saved signed packet")),
    }
}

pub async fn mine_assignment(
    ctx: &Ctx, assignment: assignment::Assignment, request: &Path, mine_request: &Path, registration_output: &Path, original_output: &Path, panel_signers: Option<&Path>,
) -> CliResult {
    let inputs = MinerInputs::load(request, mine_request, panel_signers)?;
    mine_authorized_assignment(ctx, assignment, mine_request, registration_output, original_output, inputs, None, None, None, None).await
}

enum ExecDraftRoute {
    Individual,
    ConnectedNode,
    Producer(String),
}

impl ExecDraftRoute {
    fn shared(&self) -> bool {
        !matches!(self, Self::Individual)
    }
}

struct MinerInputs {
    registration_bytes: Vec<u8>,
    miner_bytes: Vec<u8>,
    signer_bytes: Option<Vec<u8>>,
    intent: misaka_cli::paid_registration::RegistrationIntent,
    miner: misaka_cli::paid_hex64::MinerAuthorization,
    signers: Option<Vec<panel_directions::Signer>>,
    route: ExecDraftRoute,
}

fn checked_miner_job(intent: &misaka_cli::paid_registration::RegistrationIntent, miner: &misaka_cli::paid_hex64::MinerAuthorization)
    -> Result<misaka_cli::paid_hex64::JobOpening, CliError> {
    let opening = intent.job_opening().map_err(error)?;
    if miner.job_opening().map_err(error)? != opening {
        return Err(error("registered job or tokenizer differs from miner authority"));
    }
    Ok(opening)
}

impl MinerInputs {
    fn load(request: &Path, mine_request: &Path, panel_signers: Option<&Path>) -> Result<Self, CliError> {
        use misaka_cli::{paid_hex64::{read, MinerAuthorization}, paid_registration::RegistrationIntent};
        let registration_bytes = read(request, 64 << 10).map_err(error)?;
        let miner_bytes = read(mine_request, 64 << 10).map_err(error)?;
        let signer_bytes = panel_signers.map(|path| read(path, 64 << 10)).transpose().map_err(error)?;
        let intent = RegistrationIntent::from_bytes(&registration_bytes).map_err(error)?;
        let miner = MinerAuthorization::from_bytes(mine_request, &miner_bytes).map_err(error)?;
        let signers = signer_bytes.as_deref().map(panel_directions::from_bytes).transpose()?;
        if intent.slot() != miner.slot() { return Err(error("miner and registration authorize different slots")); }
        Ok(Self { registration_bytes, miner_bytes, signer_bytes, intent, miner, signers, route: ExecDraftRoute::Individual })
    }
}

/// Joint Ready is not the source of the EXEC deadline. Use only the accepted
/// schedule for this assignment, even if another cohort is already current.
fn selected_unready_exec(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    parent: Hash64,
    assignment: Hash64,
) -> Result<Option<kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound>, CliError> {
    use kaspa_consensus_core::palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::common_round_ref};
    let role = common_round_ref(assignment, RecoveryPurpose::Role);
    let plan = if let Some(handover) = state.tb1_common_handover(role).map_err(error)? {
        if handover.assignment != assignment || handover.round() != role {
            return Err(error("unprepared EXEC handover differs from the selected assignment"));
        }
        handover.plan
    } else if let Some(initial) = state.tb1_common_initial_recovery().map_err(error)?
        .filter(|receipt| receipt.terms.assignment() == assignment)
    {
        initial.terms.plan
    } else {
        return Ok(None);
    };
    if state.last_point().map(|p| p.block) != Some(parent) {
        return Err(error("unprepared EXEC state differs from the selected parent"));
    }
    let [exec, _, _] = plan.rounds;
    Ok(Some(exec))
}

fn check_unready_exec_window(
    exec: &kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound, blue: u64, daa: u64, receipt_calendar: bool,
) -> CliResult {
    // Match Tb1MiningRound::registration_open_at without inventing a qualified pair.
    // PAID_WINDOW_EXPIRED advances miner_series to the next job. Missing
    // Joint Ready at the original close must instead stop the whole series.
    if blue >= exec.vss_and_freeze_blue[5] || daa >= exec.release_from_daa {
        return Err(error("selected EXEC registration window closed without joint Ready"));
    }
    // The committing header itself may contain Joint Ready not yet visible
    // in the carriage. Even that earliest receipt needs registration and close.
    if receipt_calendar && exec.vss_and_freeze_blue[5] - blue < 2 {
        return Err(error("missing committed joint Ready leaves no registration edge before the exact EXEC close"));
    }
    Ok(())
}

fn expired_mining_window(stage: &str, source: serde_json::Value, header: &kaspa_rpc_core::RpcHeader,
                         state_at: Hash64, blue_limit: Option<u64>, daa_limit: Option<u64>) -> CliError {
    println!("{}", serde_json::json!({"outcome":"paid_window_expired","stage":stage,"source":source,
        "sink":header.hash,"stateAt":state_at,"headerBlue":header.blue_score,"headerDaa":header.daa_score,
        "blueLimit":blue_limit,"daaLimit":daa_limit,"nextAction":"next_authorized_assignment"}));
    CliError::new(exit::PAID_WINDOW_EXPIRED, format!("selected {stage} window expired"))
}

/// A reconnected endpoint must still serve this worker's authorized profile.
async fn worker_dag(node: &wallet::NodeView) -> Result<kaspa_rpc_core::GetBlockDagInfoResponse, CliError> {
    let mut attempts = 0;
    let dag = read_with_transport_retry(|| {
        attempts += 1;
        node.client.get_block_dag_info()
    }).await.map_err(|e| {
        if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&e) {
            CliError::connection(e.to_string())
        } else {
            error(e)
        }
    })?;
    if attempts > 1 { check_paid_profile(node).await?; }
    Ok(dag)
}

async fn worker_sink(node: &wallet::NodeView) -> Result<Hash64, CliError> {
    Ok(worker_dag(node).await?.sink)
}

async fn worker_view(node: &wallet::NodeView) -> Result<candidate_view::View, CliError> {
    let dag = worker_dag(node).await?;
    Ok(candidate_view::View::new(dag.sink, dag.virtual_daa_score, dag.virtual_parent_hashes))
}

async fn fee_template(
    node: &wallet::NodeView, fee: &misaka_cli::paid_hex64::Funding,
) -> Result<kaspa_consensus_core::block::Block, CliError> {
    let address = kaspa_txscript::extract_script_pub_key_address(&fee.output.script_public_key, node.params.prefix()).map_err(error)?;
    let template = read_with_transport_retry(|| node.client.get_block_template(address.clone(), Vec::new())).await.map_err(error)?;
    if !template.is_synced { return Err(error("paid close requires a synchronized template")); }
    kaspa_consensus_core::block::Block::try_from(template.block).map_err(error)
}

async fn exec_candidate(
    node: &wallet::NodeView, head: &kaspa_rpc_core::RpcHeader, fee: &misaka_cli::paid_hex64::Funding,
    observed: &candidate_view::View,
) -> Result<Option<candidate_view::Exec>, CliError> {
    Ok(exec_template(node, head, fee, observed).await?.map(|(candidate, _)| candidate))
}

async fn exec_template(
    node: &wallet::NodeView, head: &kaspa_rpc_core::RpcHeader, fee: &misaka_cli::paid_hex64::Funding,
    observed: &candidate_view::View,
) -> Result<Option<(candidate_view::Exec, kaspa_consensus_core::block::Block)>, CliError> {
    let block = match fee_template(node, fee).await {
        Ok(block) => block,
        Err(_) if worker_view(node).await? != *observed => return Ok(None),
        Err(e) => return Err(e),
    };
    let current = worker_view(node).await?;
    Ok(observed.exec((head.hash, head.blue_score, head.daa_score), &block.header, &current)
        .map(|candidate| (candidate, block)))
}

/// A selected state opening authenticated against the operator's checkpoint hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaidCheckpointPin {
    hash: Hash64,
    daa: Option<u64>,
}

impl std::str::FromStr for PaidCheckpointPin {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (daa, hash) = match text.split_once(':') {
            Some((daa, hash)) => (Some(daa.parse().map_err(|_| "invalid paid checkpoint DAA")?), hash),
            None => (None, text),
        };
        let hash = hash.parse().map_err(|_| "invalid paid checkpoint block hash")?;
        Ok(Self { hash, daa })
    }
}

impl PaidCheckpointPin {
    fn check_daa(self, observed: u64) -> CliResult {
        if self.daa.is_some_and(|expected| expected != observed) {
            return Err(error("pinned paid checkpoint DAA differs from its authenticated block"));
        }
        Ok(())
    }

    async fn open(self, node: &wallet::NodeView) -> Result<PaidCheckpoint, CliError> {
        let (view, header) = selected_carriage(node, self.hash).await?;
        self.check_daa(header.daa_score)?;
        Ok(PaidCheckpoint { hash: self.hash, parent: view.parent, state_root: view.committed_root })
    }
}

#[derive(Clone, Copy)]
struct PaidCheckpoint {
    hash: Hash64,
    parent: Hash64,
    state_root: Hash64,
}

impl PaidCheckpoint {
    async fn check(self, node: &wallet::NodeView) -> CliResult {
        selected_carriage_header(node, self.hash, self.parent, self.state_root).await?;
        Ok(())
    }
}

async fn mine_authorized_assignment(
    ctx: &Ctx, selector: assignment::Assignment, mine_request: &Path, registration_output: &Path, original_output: &Path, inputs: MinerInputs, series: Option<(Hash64, &mut std::collections::HashSet<Hash64>, Option<PaidCheckpointPin>)>,
    guard: Option<&follow_on::JobGuard>,
    mut paused_inputs: Option<&mut Option<(MinerInputs, std::time::Duration)>>,
    previous: Option<&(miner_series::selected_final::Previous, u64)>,
) -> CliResult {
    if registration_output == original_output { return Err(error("registration and Original require distinct packet paths")); }
    let MinerInputs { registration_bytes, miner_bytes, signer_bytes, intent, miner, mut signers, route } = inputs;
    let shared_exec = route.shared();
    if let assignment::Assignment::Eligible { accepted, .. } = selector
        && (previous.is_none() || shared_exec || intent.accepted_model_decision() != accepted)
    {
        return Err(error("allocation-dependent mining requires the second authorized individual Job"));
    }
    let mut node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    if series.as_ref().is_some_and(|(id, _, _)| *id != node.params.genesis.hash) { return Err(error("miner series genesis mismatch")); }
    let checkpoint = match series.as_ref().and_then(|(_, _, checkpoint)| *checkpoint) {
        Some(pin) => Some(pin.open(&node).await?),
        None => None,
    };
    let mut series = series;
    let mut model = None;
    let mut poll_ms = 500;
    let started = std::time::Instant::now();
    let mut journal = None;
    let mut inputs_checked = false;
    let mut last_view = None;
    let mut prepared = None;
    let mut reserved_parent = None;
    let mut deferred = None;
    loop {
        if let Some((assignment, reason, delay_ms)) = deferred.take() {
            let slot = paused_inputs.as_deref_mut().ok_or_else(|| error("unsigned job lacks an independent peer"))?;
            if guard.is_none() || reserved_parent.is_some() || selector != assignment::Assignment::Exact(assignment) {
                return Err(error("cannot defer a dependent or reserved miner registration"));
            }
            // Do not carry model, template, selected snapshot or a warm
            // signing process into the next turn. Preserve all input pins.
            if let Some(group) = signers.as_deref_mut() { panel_directions::drop_warm_sessions(group); }
            println!("{}", serde_json::json!({"outcome":"independent_job_deferred","assignment":assignment,
                "reason":reason,"retryAfterMs":delay_ms,"deadlineExclusiveDaa":intent.deadline(),"newSignatures":0}));
            let _ = node.client.disconnect().await;
            *slot = Some((MinerInputs { registration_bytes, miner_bytes, signer_bytes, intent, miner, signers, route },
                std::time::Duration::from_millis(delay_ms)));
            return Ok(());
        }
        let observed = worker_view(&node).await?;
        let tip = observed.tip;
        // A role's signed opening, PLAN/DEAL or public fee grant can arrive
        // without a new block. Watch missing paths only, at most twice a
        // second, before repeating the expensive selected-state checks.
        if last_view.as_ref() == Some(&observed) && !guard.map(follow_on::JobGuard::records_arrived).transpose()?.unwrap_or(false) {
            tokio::time::sleep(std::time::Duration::from_millis(poll_ms)).await;
            continue;
        }
        let (view, head) = selected_carriage(&node, tip).await?;
        if let Some(anchor) = checkpoint {
            anchor.check(&node).await?;
            if worker_sink(&node).await? != tip { continue; }
        }
        last_view = Some(observed.clone());
        // Never consume the optional second binding while the first Final is
        // detached or ordinary funding is still pending. Signed or reserved
        // packets already have a binding and keep their original recovery path.
        if let assignment::Assignment::Eligible { accepted, .. } = selector
            && selector.recorded_identity(node.params.genesis.hash, registration_output)?.is_none()
        {
            check_new_miner_output(registration_output)?;
            registration_resume::check_empty_outcome(original_output)?;
            if head.daa_score >= intent.deadline() {
                if worker_sink(&node).await? != tip { continue; }
                return Err(expired_mining_window("successor", serde_json::json!(selector), &head,
                    view.parent, None, Some(intent.deadline())));
            }
            let Some((first, slot)) = previous else { return Err(error("missing previous Job")) };
            if !first.ordinary_budget(&node.params, &view.state, accepted, head.daa_score, intent.quoted_reward().map_err(error)?)
                || selector.quote_eligible(&view.state, &node.params)?.is_none()
                || !first.selected(&node, &view.state, *slot).await?
                || worker_sink(&node).await? != tip
            {
                continue;
            }
        }
        let Some(assignment) = selector.resolve_retained(&view.state, &node.params, registration_output)? else {
            if let Some(saved) = selector.recorded_successor(node.params.genesis.hash, registration_output)? {
                let path = registration_resume::journal_path(registration_output, node.params.genesis.hash, saved,
                    mine_request, &registration_bytes, &miner_bytes, signer_bytes.as_deref(), shared_exec)?;
                if let Some(stage) = registration_resume::restore(&path, registration_output)? {
                    if let Some((_, seen, _)) = series.take() && !seen.insert(saved) {
                        return Err(error("two miner series entries resolve to the same certified assignment"));
                    }
                    return registration_resume::drive(ctx, &node, stage, selector, saved, registration_output, miner, original_output, checkpoint, &route, guard.is_some(), None).await;
                }
            }
            // A lost successor must not retire a previously saved outcome.
            check_new_miner_output(registration_output)?;
            registration_resume::check_empty_outcome(original_output)?;
            if let Some(guard) = guard {
                if guard.at_parent(&node, &view, &head, None, true).await? == follow_on::Decision::Stop {
                    return Ok(());
                }
            }
            if head.daa_score >= intent.deadline() {
                if worker_sink(&node).await? != tip { continue; }
                return Err(expired_mining_window("successor", serde_json::json!(selector), &head, view.parent, None, Some(intent.deadline())));
            }
            prepared = None;
            continue;
        };
        if journal.is_none() {
            if let Some((_, seen, _)) = series.take() && !seen.insert(assignment) {
                return Err(error("two miner series entries resolve to the same certified assignment"));
            }
            journal = Some(registration_resume::journal_path(registration_output, node.params.genesis.hash, assignment,
                mine_request, &registration_bytes, &miner_bytes, signer_bytes.as_deref(), shared_exec)?);
        }
        let journal = journal.as_deref().expect("initialized registration journal");
        if let Some(stage) = registration_resume::restore(journal, registration_output)? {
            return registration_resume::drive(ctx, &node, stage, selector, assignment, registration_output, miner, original_output, checkpoint, &route, guard.is_some(), None).await;
        }
        registration_resume::check_empty_outcome(original_output)?;
        if reserved_parent.is_none() {
            reserved_parent = miner_signing::Registration::retained_parent(journal)?;
        }
        let ready = view.state.tb1_common_joint_ready(assignment).map_err(error)?;
        if ready.is_none()
            && let Some(exec) = selected_unready_exec(&view.state, view.parent, assignment)?
            && let Err(expired) = check_unready_exec_window(&exec, head.blue_score, head.daa_score,
                reserved_parent.is_none() && kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::active(
                    &node.params, &view.state, assignment).map_err(error)?)
        {
            if worker_sink(&node).await? != tip { continue; }
            println!("{}", serde_json::json!({"outcome":"paid_window_expired","stage":"joint_ready","source":assignment,
                "sink":tip,"stateAt":view.parent,"headerBlue":head.blue_score,"headerDaa":head.daa_score,
                "blueLimit":exec.vss_and_freeze_blue[5],"daaLimit":exec.release_from_daa,"reason":expired.msg,"nextAction":"stop"}));
            return Err(expired);
        }
        if let Some(guard) = guard { guard.record_assignment(&view.state, assignment)?; }
        if head.daa_score >= intent.deadline() {
            if worker_sink(&node).await? != tip { continue; }
            return Err(expired_mining_window("registration", serde_json::json!(assignment), &head, view.parent, None, Some(intent.deadline())));
        }
        if reserved_parent.is_some_and(|parent| parent != tip) {
            if let Some(ready) = &ready
                && let Some(pair) = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
                && !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&pair,head.blue_score,head.daa_score).map_err(error)?
            {
                if worker_sink(&node).await? != tip { continue; }
                return Err(expired_mining_window("exec_close", serde_json::json!(assignment), &head, view.parent,
                    Some(pair.exec().close_blue_score), Some(pair.exec().release_from_daa)));
            }
            // The completed base packet may resume if its parent is selected
            // again. Its authorization remains consumed on every other parent.
            continue;
        }
        // Restored packets and already reserved signatures keep their original duties.
        // A new registration needs the Final on this exact selected parent, even after a reorg.
        if reserved_parent.is_none() && let Some((first, slot)) = previous
            && !first.selected(&node, &view.state, *slot).await?
        {
            if let Some(ready) = &ready
                && let Some(pair) = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
                && !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&pair,head.blue_score,head.daa_score).map_err(error)?
            {
                if worker_sink(&node).await? != tip { continue; }
                return Err(expired_mining_window("previous_final", serde_json::json!(assignment), &head, view.parent,
                    Some(pair.exec().close_blue_score), Some(pair.exec().release_from_daa)));
            }
            continue;
        }
        // This callback exists only before signing and only for an explicit
        // overlap grant. A replay or reserved packet keeps its original turn.
        let can_defer = miner_series::unsigned_turn(selector, assignment, paused_inputs.is_some(), guard.is_some(), reserved_parent);
        let mut defer = |reason: &'static str, delay_ms: u64| {
            if can_defer { deferred = Some((assignment, reason, delay_ms)); }
            can_defer
        };
        let mut paused = None;
        if reserved_parent.is_none() {
            paused = intent.paused_model(&node.params, &view.state, head.daa_score);
            // Reopening at the tip cannot repair an ineligible PREPARED
            // snapshot. Scope this observation to the exact selected block.
            if paused.is_none() && let Some(ready) = &ready {
                if prepared.as_ref().map(|(block, _)| *block) != Some(ready.block) {
                    let (snapshot, header) = selected_carriage(&node, ready.block).await?;
                    if snapshot.parent != ready.parent { return Err(error("joint Ready parent differs from PREPARED ledger")); }
                    prepared = Some((ready.block, (snapshot.state, header.daa_score)));
                }
                if let Some((_, (state, daa))) = &prepared {
                    paused = intent.paused_model(&node.params, state, *daa);
                }
            }
        }
        if let Some(paused) = paused {
            // Stop applies to new intake only. Signed registrations and
            // in-progress signing journals have already taken their own path.
            if let Some(ready) = &ready
                && let Some(pair) = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
                && !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&pair,head.blue_score,head.daa_score).map_err(error)?
            {
                if worker_sink(&node).await? != tip { continue; }
                return Err(expired_mining_window("exec_close", serde_json::json!(assignment), &head, view.parent,
                    Some(pair.exec().close_blue_score), Some(pair.exec().release_from_daa)));
            }
            if let Some(guard) = guard && guard.stop_while_paused(&node, &view, tip).await? { return Ok(()); }
            if worker_sink(&node).await? != tip { continue; }
            if let Some(group) = signers.as_deref_mut() { panel_directions::drop_warm_sessions(group); }
            inputs_checked = false;
            println!("{}", serde_json::json!({"outcome":"model_intake_paused","model":paused,"assignment":assignment,
                "stateAt":view.parent,"deadlineExclusiveDaa":intent.deadline(),"newSignatures":0,
                "deferredToIndependentJob":can_defer}));
            if defer("model-paused", 500) { continue; }
            // Discard the old preload and check all bindings again at resume.
            model = None;
            poll_ms = 500;
            continue;
        }
        if can_defer && ready.is_none() {
            // A role file for an unprepared assignment may still point at
            // a different selected generation. No new signature is possible.
            // Keep watching the target without asking its peers to wait for
            // opening, payment, model or capacity checks for this assignment.
            if let Some(guard) = guard && guard.stop_while_paused(&node, &view, tip).await? { return Ok(()); }
            defer("joint-ready", 500);
            continue;
        }
        let fresh_admission = if let Some(guard) = guard {
            guard.at_parent(&node, &view, &head, Some(assignment), true).await?
        } else {
            follow_on::Decision::Admit
        };
        if fresh_admission == follow_on::Decision::Stop { return Ok(()); }
        if fresh_admission == follow_on::Decision::Wait && ready.is_some() && reserved_parent.is_none() {
            // Missing role records, fee shortages and holds must not start
            // heavy model verification or a payee process. Keep checking the
            // registration deadline even if those prerequisites never arrive.
            if let Some(ready) = &ready {
                if view.state.tb1_common_preparation_assignment(ready.block) != Some(assignment) {
                    return Err(error("joint Ready differs from the selected common PREPARED assignment"));
                }
                let pair = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
                    .ok_or_else(|| error("missing qualified pair for selected common PREPARED"))?;
                if !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&pair,head.blue_score,head.daa_score).map_err(error)? {
                    if worker_sink(&node).await? != tip { continue; }
                    return Err(expired_mining_window("exec_close", serde_json::json!(assignment), &head, view.parent,
                        Some(pair.exec().close_blue_score), Some(pair.exec().release_from_daa)));
                }
                poll_ms = if pair.exec().close_blue_score.saturating_sub(head.blue_score) <= 4 { 20 } else { 500 };
            }
            if !defer("parent-prerequisites", poll_ms) {
                // The final peer in the queue can be waiting on a released
                // wallet hold or a service record at this exact same tip.
                last_view = None;
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            continue;
        }
        if !inputs_checked {
            checked_miner_job(&intent, &miner)?;
            if let Some(ref mut group) = signers {
                panel_directions::warm(group, journal).await?;
                eprintln!("miner native payee setup finished after {} ms", started.elapsed().as_millis());
            }
            inputs_checked = true;
        }
        if model.is_none() {
            match intent.preload(&node.params, &view.state, head.daa_score) {
                Ok(Some(checked)) => {
                    model = Some(checked);
                    eprintln!("miner inventory verified after {} ms", started.elapsed().as_millis());
                }
                Ok(None) => {
                    // The current admission may still be pending. Do not open
                    // keys or the model after the only eligible EXEC parent.
                    if let Some(ready) = &ready
                        && let Some(pair) = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
                        && !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&pair,head.blue_score,head.daa_score).map_err(error)?
                    {
                        if worker_sink(&node).await? != tip { continue; }
                        return Err(expired_mining_window("exec_close", serde_json::json!(assignment), &head, view.parent,
                            Some(pair.exec().close_blue_score), Some(pair.exec().release_from_daa)));
                    }
                    defer("model-admission", 500);
                    continue;
                }
                Err(e) if e.is::<misaka_cli::paid_hex64::ModelFetchPending>() => {
                    eprintln!("{e}");
                    if defer("model-download", 1000) { continue; }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    last_view = None;
                    continue;
                }
                Err(e) => return Err(error(e)),
            }
            if worker_sink(&node).await? != tip { continue; }
        }
        let Some(ready) = ready else { prepared = None; continue };
        if view.state.tb1_common_preparation_assignment(ready.block) != Some(assignment) {
            return Err(error("joint Ready differs from the selected common PREPARED assignment"));
        }
        let rounds = view.state.tb1_prepared_mining_pair(ready.block, view.parent).map_err(error)?
            .ok_or_else(|| error("missing qualified pair for selected common PREPARED"))?;
        if !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&rounds,head.blue_score,head.daa_score).map_err(error)? {
            if worker_sink(&node).await? != tip { continue; }
            return Err(expired_mining_window("exec_close", serde_json::json!(assignment), &head, view.parent,
                Some(rounds.exec().close_blue_score), Some(rounds.exec().release_from_daa)));
        }
        // A single block can be shorter than the normal 500 ms poll. Only
        // accelerate near this assignment's close; never predict the candidate clock.
        poll_ms = if rounds.exec().close_blue_score.saturating_sub(head.blue_score) <= 4 { 20 } else { 500 };
        if fresh_admission == follow_on::Decision::Wait { continue; }
        if prepared.as_ref().map(|(block, _)| *block) != Some(ready.block) {
            let (snapshot, header) = selected_carriage(&node, ready.block).await?;
            if snapshot.parent != ready.parent { return Err(error("joint Ready parent differs from PREPARED ledger")); }
            prepared = Some((ready.block, (snapshot.state, header.daa_score)));
        }
        let Some(candidate) = exec_candidate(&node, &head, intent.close_fee(), &observed).await? else {
            // A cached template can lag the new virtual parents. Retry at
            // the normal cadence even if the next DAG sample is identical.
            if defer("exec-candidate", poll_ms) { continue; }
            last_view = None;
            tokio::time::sleep(std::time::Duration::from_millis(poll_ms)).await;
            continue;
        };
        let (blue, daa) = candidate.clock;
        let Some(admission) = misaka_cli::paid_registration::edge::review(&node.client, &node.params,
            &view.state, ready.block, &rounds, &head, blue, daa).await.map_err(error)? else {
            defer("registration-edge", poll_ms);
            continue;
        };
        if let Some(anchor) = checkpoint {
            anchor.check(&node).await?;
            if worker_sink(&node).await? != tip { continue; }
        }
        // A series can remain connected across many maturity boundaries.
        // exec_candidate verified the synchronized virtual DAA and parent set.
        node.virtual_daa = daa;
        if reserved_parent.is_none() && intent.paused_model(&node.params, &view.state, daa).is_some() {
            if defer("candidate-model-paused", 500) { continue; }
            model = None;
            prepared = None;
            continue;
        }
        if reserved_parent.is_none() {
            // Every new registration, including a single Job, must leave its
            // Original, supplier replies and collateral independently usable.
            let mut points: Vec<_> = intent.fee_authorizations().iter().map(|fee| fee.point).collect();
            for signer in signers.iter_mut().flatten() {
                if signer.funding_pin().is_none() { signer.reserve_funding()?; }
                points.push(signer.read_funding()?.0.point);
            }
            miner.check_registration_funding(&view.state, points).map_err(error)?;
        }
        // Follow-on jobs apply this check together with their custody guard.
        // Never require an already signed replay to spend fresh wallet inputs.
        if guard.is_none() && reserved_parent.is_none() {
            let fees: Vec<_> = follow_on::authorized_fees(&intent, &miner, signers.as_deref())?
                .into_iter().map(|(_, fee)| fee).collect();
            misaka_cli::paid_hex64::check_fee_inputs(&view.state, &fees).map_err(error)?;
            let mut unpaid: Vec<_> = fees.iter().map(|fee| fee.point).collect();
            unpaid.extend(miner.public_funding().map_err(error)?.replies.into_iter().flatten());
            let held = if admission::has_reservation(&view.state, &unpaid).map_err(error)? {
                // The native check is over the whole set. Do not attribute
                // a group conflict to a particular input without evidence.
                Some((None, "a fee or supplier response is reserved on the selected branch"))
            } else if let Some(point) = follow_on::response_hold(&node, &view.state, &miner).await? {
                Some((Some(point), "supplier bond or response input unavailable"))
            } else {
                fee_inputs_hold(&node, &fees).await?.map(|(point, why)| (Some(point), why))
            };
            if worker_view(&node).await? != observed { continue; }
            if let Some((point, reason)) = held {
                println!("{}", serde_json::json!({"outcome":"job_funding_pending","assignment":assignment,
                    "point":point,"sink":tip,"candidateDaa":daa,"reason":reason,
                    "resumeCondition":"same approved input selectable on the synchronized parent",
                    "newSignatures":0}));
                // A mempool reservation may clear at an unchanged parent.
                last_view = None;
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                continue;
            }
        }
        let accepted_clock = std::time::Instant::now();
        eprintln!("EXEC candidate parent={tip} blue={blue} daa={daa} after {} ms", started.elapsed().as_millis());
        let (_, snapshot) = prepared.take().ok_or_else(|| error("missing PREPARED ledger"))?;
        let request = misaka_cli::paid_registration::RegistrationIntent::from_bytes(&registration_bytes).map_err(error)?;
        let opening = misaka_cli::paid_registration::p2_opening::selected(
            &node.client, &node.params, &rounds, request.opening_path(),
        ).await.map_err(error)?;
        let mut deferred_peers = None;
        if let Some(guard) = guard {
            let opening = opening.as_ref().ok_or_else(|| error("follow-on requires its retained original P2 opening"))?;
            let unsigned = misaka_cli::paid_registration::RegistrationIntent::from_bytes(&registration_bytes)
                .map_err(error)?
                .quote_preloaded(admission, &node.params, &view.state, ready.block, &rounds, tip, blue, daa, snapshot.clone(), Some(opening), model.as_ref());
            let unsigned = match unsigned {
                Ok(quote) => quote,
                Err(e) if e.is::<misaka_cli::paid_registration::AllocationPending>() => {
                    eprintln!("{e}");
                    defer("capital-allocation", poll_ms);
                    continue;
                }
                Err(e) if e.is::<misaka_cli::paid_hex64::ModelFetchPending>() => {
                    eprintln!("{e}");
                    if defer("model-download", 1000) { continue; }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    last_view = None;
                    continue;
                }
                Err(refusal) => {
                    if let Some(capacity) = refusal.downcast_ref::<misaka_cli::paid_registration::CourtCapacityRefusal>() {
                        println!("{}", serde_json::json!({
                            "outcome":"court_capacity_refused", "stage":"unsigned_exec_registration",
                            "assignment":assignment, "slot":intent.slot(), "sink":tip,
                            "stateAt":view.parent, "candidateBlue":blue, "candidateDaa":daa,
                            "reason":capacity.reason(), "nativeCapacity":capacity.details(),
                            "privateKeyReads":0, "signatures":0,
                            "nextAction":"wait for native capacity with unchanged signed policy and fee grants"
                        }));
                        defer("court-capacity", poll_ms);
                        continue;
                    }
                    return Err(error(refusal));
                }
            };
            match guard.before_sign(&node, &view, &head, assignment, &unsigned).await? {
                follow_on::SignReview::Stop => return Ok(()),
                follow_on::SignReview::Wait => {
                    // Wallet reservations can clear without a new DAG tip.
                    if defer("pre-signature-prerequisites", 500) { continue; }
                    last_view = None;
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    continue;
                }
                follow_on::SignReview::Admit(peers) => deferred_peers = Some(peers),
            }
            if worker_view(&node).await? != observed {
                defer("changed-candidate", poll_ms);
                continue;
            }
        }
        miner.check_supplier_sequence(&node.params, &view.state, daa).map_err(error)?;
        if let Some(ref mut group) = signers { panel_directions::check_sessions(group)?; }
        let mut pin = serde_json::json!({"genesis":node.params.genesis.hash, "assignment":assignment, "preparation":ready.block,
            "parent":tip, "stateAt":view.parent, "root":view.committed_root, "blue":blue, "daa":daa,
            "slot":intent.slot(), "opening":signing_journal::digest(&opening)?});
        // Opening lookup and follow-on review can span a merge. Do not
        // consume a reservation for a candidate that already disappeared.
        let Some((_, template)) = exec_template(&node, &head, intent.close_fee(), &observed).await?
            .filter(|(fresh, _)| *fresh == candidate) else {
            if defer("changed-template", poll_ms) { continue; }
            last_view = None;
            tokio::time::sleep(std::time::Duration::from_millis(poll_ms)).await;
            continue;
        };
        // No grant or signing record can be opened against a peer omission
        // that stopped being valid during template or wallet reads.
        if let Some(peers) = &deferred_peers { peers.check()?; }
        let grants = signers.iter_mut().flatten().map(panel_directions::Signer::reserve_funding)
            .collect::<Result<Vec<_>, _>>()?;
        miner_signing::Registration::bind_panel(journal, &mut pin, &grants, reserved_parent.is_some())?;
        let draft_destination = if shared_exec {
            registration_resume::draft::bind(journal, &mut pin, &node, &route, reserved_parent.is_some())?
        } else { None };
        let mut reserved = None;
        if admission.selected() && misaka_cli::paid_registration::edge::review(&node.client, &node.params,
            &view.state, ready.block, &rounds, &head, blue, daa).await.map_err(error)? != Some(admission) {
            if defer("changed-registration-edge", poll_ms) { continue; }
            last_view = None;
            continue;
        }
        let mut signing_lease = None;
        let packet_result = request.sign_admitted(admission, &node.params, &view.state, ready.block, &rounds, tip, blue, daa,
            snapshot, opening.as_ref(), model.as_ref(), |report, retained, context| {
                if reserved_parent.is_none() {
                    // Recheck the actual unsigned registration before touching the
                    // fee inventory or opening a new signing journal. A retained
                    // packet stays subject to its original replay obligations.
                    misaka_cli::paid_registration::check_fresh_final(
                        &node.params, &view.state, ready.block, &rounds, blue, daa, context,
                    )?;
                    let actors = miner.check_unsigned_slot(&node.params, &view.state, context)?;
                    // The assembling producer prices shared drafts as an entire batch.
                    if !shared_exec {
                        let extra = follow_on::panel_fee_quotes(&node, &view, signers.as_deref()).map_err(|e| e.msg)?;
                        follow_on::check_quote_group_mass(&node.params, report, &extra).map_err(|e| e.msg)?;
                        misaka_cli::paid_registration::template_mass::registration(&node.params, &template, report, &extra)?;
                        if node.params.isolated_gc2_profile_at(daa).is_none()
                            && report["requiresPanelPayees"].as_bool() == Some(true)
                        {
                            panel_directions::check_before_registration(
                                &node.params, &view.state, daa, report, &rounds.exec().chain_id, retained,
                                signers.as_deref().unwrap_or_default(), actors,
                            ).map_err(|e| e.msg)?;
                        }
                    }
                }
                if let Some(peers) = &deferred_peers {
                    peers.check_report(report).map_err(|e| e.msg)?;
                }
                let fees = follow_on::authorized_fees(&intent, &miner, signers.as_deref()).map_err(|e| e.msg)?;
                if reserved_parent.is_none() {
                    signing_lease = Some(node.writer().map_err(|e| e.msg)?);
                }
                let c1 = match guard {
                    Some(guard) => guard.reserve_c1_input(journal, &mut pin, reserved_parent.is_some()).map_err(|e| e.msg)?,
                    None => None,
                };
                let stock = miner.public_funding()?;
                let inventory = signing_journal::digest(&(
                    node.params.consensus_params_id(), node.params.consensus_schedule_id(),
                    node.params.isolated_gc2_profile().map(|p| p.id()),
                    fees.iter().map(|(role, fee)| (role, fee.point, fee.accepting_daa, fee.approved_fee_cap(), &fee.output))
                        .collect::<Vec<_>>(),
                    stock.replies, stock.reply_ceiling, c1,
                )).map_err(|e| e.msg)?;
                let mode = miner_signing::Registration::bind_inventory(journal, &mut pin, inventory, reserved_parent.is_some())
                    .map_err(|e| e.msg)?;
                let inputs = fees.into_iter().map(|(_, fee)| fee.point).chain(stock.replies.into_iter().flatten()).chain(c1);
                let prepared = grant_inventory::prepare(node.params.genesis.hash, journal, assignment, Some(intent.slot()),
                    (&pin, report), inputs, mode).map_err(|e| e.msg)?;
                let (stage, saved) = miner_signing::Registration::reserve(journal, &pin, report).map_err(|e| e.msg)?;
                prepared.commit()?;
                if saved.is_none() && signing_lease.is_none() {
                    return Err("a retained registration cannot open a fresh signing stage".into());
                }
                reserved = Some(stage);
                Ok(saved)
            });
        drop(signing_lease);
        let mut packet = match packet_result {
            Ok(packet) => packet,
            Err(e) if e.is::<misaka_cli::paid_registration::template_mass::Occupied>() => {
                // No signing reservation was opened. A mempool change can
                // free this same candidate, even without a DAG change.
                println!("{}", serde_json::json!({"outcome":"exec_template_occupied","reason":e.to_string(),
                    "assignment":assignment,"sink":tip,"candidateBlue":blue,"candidateDaa":daa,"newSignatures":0}));
                if reserved.is_none() && defer("template-mass", poll_ms) { continue; }
                last_view = None;
                tokio::time::sleep(std::time::Duration::from_millis(poll_ms)).await;
                continue;
            }
            Err(e) if e.is::<misaka_cli::paid_registration::AllocationPending>() => {
                eprintln!("{e}");
                if reserved.is_none() { defer("capital-allocation", poll_ms); }
                continue;
            }
            Err(e) if e.is::<misaka_cli::paid_hex64::ModelFetchPending>() => {
                eprintln!("{e}");
                if reserved.is_none() && defer("model-download", 1000) { continue; }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                last_view = None;
                continue;
            }
            Err(refusal) => {
                let Some(capacity) = refusal.downcast_ref::<misaka_cli::paid_registration::CourtCapacityRefusal>() else {
                    return Err(error(refusal));
                };
                println!("{}", serde_json::json!({
                    "outcome": "court_capacity_refused", "stage": "exec_registration", "reason": capacity.reason(),
                    "source": {"assignment": assignment, "slot": intent.slot(), "preparation": ready.block},
                    "sink": tip, "stateAt": view.parent, "candidateBlue": blue, "candidateDaa": daa,
                    "blueLimit": rounds.exec().close_blue_score, "daaLimit": rounds.exec().release_from_daa,
                    "nextAction": "wait_for_selected_parent"
                }));
                // The normal loop revalidates the checkpoint and window on a
                // different selected parent. A refusal is not an expiry.
                if reserved.is_none() { defer("court-capacity", poll_ms); }
                continue;
            }
        };
        let stages = reserved.ok_or_else(|| error("missing miner signing reservation"))?.complete(&packet)?;
        eprintln!("EXEC registration retained {} ms after candidate", accepted_clock.elapsed().as_millis());
        reserved_parent = Some(tip);
        if signers.is_some() && worker_sink(&node).await? != tip {
            last_view = None;
            continue;
        }
        if let Some(group) = signers.take() {
            let pins: Vec<_> = group.iter().map(panel_directions::Signer::funding_pin).collect();
            if let panel_directions::Attachment::SelectedTipChanged(why) =
                panel_directions::attach_journaled(&node, &view.state, assignment, tip, blue, daa, &mut packet, group, Some(&stages)).await?
            {
                eprintln!("{}", why.msg);
                signers = Some(panel_directions::retry(
                    signer_bytes.as_deref().ok_or_else(|| error("missing PANEL retry authorization"))?, &pins,
                )?);
                inputs_checked = false;
                last_view = None;
                continue;
            }
            eprintln!("EXEC payee group retained {} ms after candidate", accepted_clock.elapsed().as_millis());
        }
        check_miner_registration_packet(&node.params, &view.state, &miner, &packet)?;
        if !shared_exec && packet["requiresPanelPayees"].as_bool() == Some(true) {
            let actors = miner.mining_actors(&view.state).map_err(error)?;
            panel_directions::check_coverage(&node.params, daa, &packet, actors)?;
        }
        if let Some(destination) = draft_destination && !journal.try_exists().map_err(error)? {
            registration_resume::draft::prepare(registration_output, node.params.genesis.hash, assignment,
                intent.slot(), tip, view.parent, view.committed_root, destination, &packet)?;
        }
        if let Err(e) = save(journal, tip, &node.params, &packet) {
            // A concurrent invocation with the same authorization may have sealed its packet first.
            if !journal.try_exists().map_err(error)? { return Err(e); }
        }
        let stage = registration_resume::restore(journal, registration_output)?
            .ok_or_else(|| error("signed registration journal missing after save"))?;
        return registration_resume::drive(ctx, &node, stage, selector, assignment, registration_output, miner, original_output, checkpoint, &route, guard.is_some(), None).await;
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MinerTicketMiss {
    genesis: Hash64,
    registration_tx: Hash64,
    close: Hash64,
    certificate: Hash64,
    slot: u64,
    ticket: [u8; 32],
}

impl MinerTicketMiss {
    fn read(path: &Path) -> Result<Option<Self>, CliError> {
        signing_journal::read(path, 4096)
    }
}

/// Follow one locally signed EXEC registration through the ordinary paid miner.
pub async fn follow_registration(ctx: &Ctx, registration: &Path, authorization: misaka_cli::paid_hex64::MinerAuthorization, output: &Path, shared_exec: bool) -> CliResult {
    let stage = signing_journal::read(registration, 64 << 20)?.ok_or_else(||error("missing signed registration"))?;
    follow_registration_stage(ctx, stage, registration, authorization, output, None, shared_exec, None, None).await
}

fn exec_publication_expired(committed_daa: u64, deadline_exclusive: u64, has_certificate: bool) -> bool {
    !has_certificate && committed_daa >= deadline_exclusive
}

async fn follow_registration_stage(ctx: &Ctx, stage: SignedStage, registration: &Path, authorization: misaka_cli::paid_hex64::MinerAuthorization, output: &Path, checkpoint: Option<PaidCheckpoint>, shared_exec: bool,
    mut watch: Option<&mut registration_resume::RegistrationWatch>,
    mut turn: Option<&mut registration_resume::SignedTurn>,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier};
    use misaka_cli::paid_hex64::{fetch_authenticated_body, mine_selected_registration_timed};

    let mut saved: Option<SignedStage> = signing_journal::read(output, 64 << 20)?;
    let node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    if stage.genesis != node.params.genesis.hash {
        return Err(error("registration belongs to another genesis"));
    }
    let group = stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let mut closes = group.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = closes.next().ok_or_else(|| error("registration packet lacks EXEC close"))?;
    if closes.next().is_some() { return Err(error("ambiguous EXEC close in registration packet")); }
    let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
        .map_err(|e| error(format!("invalid signed EXEC close: {e:?}")))?;
    let freeze = close.closure.commitment(stage.pinned_block);
    let signed_hash = hash(tx);
    let slot = authorization.slot();
    let slot_id = registration_resume::slot_attempt_id(&close, slot)?;
    let outcome = registration_resume::outcome_path(registration, stage.genesis, slot_id, slot);
    registration_resume::check_outcome_guards(registration,stage.genesis,signed_hash,slot_id,slot)?;
    let miss_file = registration_resume::miss_path(output);
    let miss_path = miss_file.as_path();
    let mut last_tip = None;
    let mut waiting_attempt = None;
    let mut timing_start = None;
    let mut timed_attempt = false;
    'selected: loop {
        if turn.as_deref_mut().is_some_and(registration_resume::SignedTurn::yield_before_scan) {
            let _ = node.client.disconnect().await;
            return Ok(());
        }
        let tip = worker_sink(&node).await?;
        if last_tip == Some(tip) {
            if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
            continue;
        }
        let (view, header) = selected_carriage(&node, tip).await?;
        if let Some(anchor) = checkpoint {
            anchor.check(&node).await?;
            if worker_sink(&node).await? != tip { continue; }
        }
        let pending = match watch.as_deref_mut() {
            Some(watch) => watch.pending(&node, tip, &view, registration, &close, signed_hash).await?,
            None => false,
        };
        let pair = if pending { None } else { view.state.tb1_prepared_mining_pair(close.preparation, view.parent).map_err(error)? };
        let Some(rounds) = pair else {
            if view.parent_daa >= close.closure.round.deadline_exclusive_daa {
                if worker_sink(&node).await? != tip { continue; }
                registration_resume::ensure_unattempted(registration, stage.genesis, signed_hash, slot, output)?;
                if registration_resume::CertifiedAttempt::recorded(registration, stage.genesis, slot_id, slot)?.is_some() {
                    return Err(error("saved mining attempt lost its PREPARED assignment"));
                }
                return Err(expired_mining_window("preparation_absent", serde_json::json!({"registrationTx":signed_hash,
                    "slot":authorization.slot(),"stateDaa":view.parent_daa}), &header, view.parent, None,
                    Some(close.closure.round.deadline_exclusive_daa)));
            }
            last_tip = Some(tip);
            continue;
        };
        let selected = misaka_cli::paid_hex64::original_window::selected_epoch(&view.state, close.preparation).map_err(error)?;
        let window_closed = !selected && header.blue_score.saturating_add(1) >= rounds.panel().close_blue_score;
        let local_attempt = registration_resume::CertifiedAttempt::recorded(registration, stage.genesis, signed_hash, slot)?;
        let slot_attempt = registration_resume::CertifiedAttempt::recorded(registration, stage.genesis, slot_id, slot)?;
        if let Some(attempt) = waiting_attempt.as_ref() {
            registration_resume::check_paused(attempt, slot_id, local_attempt.as_ref(), slot_attempt.as_ref())?;
        }
        let recorded = slot_attempt.as_ref().or(local_attempt.as_ref());
        let mut indexed = None;
        let mut short_freeze_required = false;
        if let Some(epoch) = view.state.tb1_common_prepared_epoch(close.preparation).map_err(error)? {
            let round = epoch.round_ref(kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose::Exec);
            short_freeze_required = epoch.requires_short_freeze(&node.params).map_err(error)?;
            indexed = view.state.tb1_short_freeze(round).map_err(error)?.map(|[_, block, _]| block);
        }
        let children = match (recorded, indexed) {
            (Some(attempt), Some(block)) if attempt.close != block => return Err(error("selected freeze replaced the recorded EXEC close")),
            (Some(attempt), _) => vec![attempt.close],
            (_, Some(block)) => vec![block],
            (None, None) if short_freeze_required => Vec::new(),
            (None, None) => {
                let parent = read_with_transport_retry(|| node.client.get_block(stage.pinned_block, false)).await.map_err(error)?;
                let verbose = parent.verbose_data.ok_or_else(|| error("registration parent lacks DAG data"))?;
                if !verbose.is_chain_block || verbose.hash != stage.pinned_block {
                    return Err(error("registration freeze parent left the selected chain"));
                }
                verbose.children_hashes
            }
        };
        let mut matched_binding = false;
        for child in children {
            use kaspa_consensus_core::palw_state_v2::CertifiedExecReadError;
            let (receipt, cert) = match view.state.read_certified_exec(view.parent, child) {
                Ok(pair) => pair,
                Err(CertifiedExecReadError::MissingClose { .. } | CertifiedExecReadError::MissingCertificate { .. }) => continue,
                Err(cause) => return Err(error(cause)),
            };
            if receipt.selected_parent() != stage.pinned_block
                || receipt.preparation_for(child) != Some(close.preparation)
                || (!shared_exec && receipt.freeze_id != freeze) { continue; }
            let observed = misaka_cli::paid_hex64::worker_timing::WorkerTiming::start();
            let body = match view.state.qf1_retained_source_body(child).map_err(error)? {
                Some(body) => body,
                None => fetch_authenticated_body(&node.client, child).await.map_err(error)?,
            };
            if shared_exec {
                let selected = ExecCloseCarrier::from_block(&body, usize::from(u16::MAX), node.params.max_block_mass as usize)
                    .map_err(|e| error(format!("invalid selected EXEC carrier: {e:?}")))?;
                if !selected.contains_signed_slot(&close, slot) { continue; }
            } else if !contains_signed_group(&body.transactions, &group) {
                continue;
            }
            let (_, registered, _) = ExecCloseCarrier::read_accepted_registration(&body, &receipt, slot)
                .map_err(|e| error(format!("invalid registered miner slot: {e:?}")))?;
            let binding = registration_resume::CertifiedAttempt { genesis: stage.genesis, registration_tx: signed_hash,
                slot, close: child, certificate: cert.certificate() };
            let timing_key = (child, cert.certificate());
            if !timed_attempt {
                timed_attempt = true;
                timing_start = observed.map(|clock| (timing_key, clock));
            } else if timing_start.as_ref().is_some_and(|(first, _)| *first != timing_key) {
                timing_start = None;
            }
            let slot_binding = registration_resume::CertifiedAttempt { registration_tx: slot_id, ..binding };
            binding.check_recorded(registration)?;
            slot_binding.check_recorded(registration)?;
            binding.restore_outcome(registration,slot_id,output)?;
            if saved.is_none() { saved = signing_journal::read(output,64 << 20)?; }
            let miss = MinerTicketMiss::read(miss_path)?;
            if saved.is_some() || miss.is_some() {
                binding.require_pair(registration, slot_id)?;
            } else if local_attempt.is_some() && slot_attempt.is_none() {
                // A registration with no outcome may predate the stable slot guard.
                slot_binding.reserve(registration)?;
            }
            matched_binding = true;
            if let Some(miss) = miss {
                if saved.is_some() { return Err(error("both a signed Original and a ticket miss exist for this output")); }
                if (miss.genesis, miss.registration_tx, miss.close, miss.certificate, miss.slot)
                    != (stage.genesis, signed_hash, child, cert.certificate(), slot)
                    || registered.ticket_qualifies(&miss.ticket).map_err(error)? {
                    return Err(error("saved ticket miss does not match the selected mining attempt"));
                }
                println!("{}", serde_json::json!({"outcome":"ticket_misses_target","record":miss}));
                return Ok(());
            }
            if let Some(original) = saved {
                let group = original.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
                let reference = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::from_transactions(&group)
                    .map_err(|e| error(e.reason()))?;
                if (original.genesis, reference.close, reference.slot) != (stage.genesis, child, slot) {
                    return Err(error("saved Original differs from this registration"));
                }
                if let Some(turn) = turn.as_deref_mut() {
                    turn.hold(registration, &binding, slot_id)?;
                    turn.original(&original)?;
                }
                return follow_original_stage(ctx, output, None, original, Some((cert.certificate(), registered.deadline_exclusive_daa)), checkpoint, None, turn).await;
            }
            if registered.ticket_qualified_panel {
                let end = IntakeEnd::for_contract(selected, header.blue_score, header.daa_score, rounds.panel().close_blue_score,
                    registered.post_final.map(|terms| terms.last_final_daa));
                if let Some(end) = end {
                    // The committed receipt can lag the tip by one block.
                    // An occupied slot without its saved group needs recovery.
                    let tip_body = qf1_source_body(&node, &view.state, tip).await?;
                    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                        node.params.net.to_string().as_bytes(), Some(stage.genesis));
                    if tip_has_original(&chain.as_bytes(), &view.state, &body, slot, &tip_body, registered.gc2_terms.is_some()) {
                        last_tip = Some(tip);
                        continue 'selected;
                    }
                    require_empty_intake(&view, child, slot)?;
                    if worker_sink(&node).await? != tip { continue 'selected; }
                    registration_resume::check_empty_outcome(output)?;
                    let (blue, daa) = end.limits();
                    return Err(expired_mining_window("original", serde_json::json!({"registrationTx":signed_hash,"slot":slot}),
                        &header, view.parent, blue, daa));
                }
            }
            if window_closed { break; }
            if let Some(anchor) = checkpoint {
                anchor.check(&node).await?;
                if worker_sink(&node).await? != tip { continue 'selected; }
            }
            if registered.gc2_terms.is_some() {
                let identity = Hash64::from_bytes(kaspa_consensus_core::palw_model_market_v1::moe2::settlement::
                    Moe2ExecSlot::consent_ref(registered.key, slot));
                if !claim_service_ready(&node, &header, "original", identity).await? {
                    if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                    last_tip = None;
                    continue 'selected;
                }
            }
            if shared_exec {
                authorization.check_proposed_slot(&node.params, &view.state, &close).map_err(error)?;
            }
            // Do not reserve a fresh mining attempt on an unpaid close. A
            // resumed signed outcome has already returned above. Preparation
            // rechecks this independently for the direct CLI and after I/O.
            if waiting_attempt.is_none() {
                use misaka_cli::paid_hex64::exec_payment::{self, Payment};
                let payment = exec_payment::observe(&node.client, &node.params, &view.state, &body, tip).await.map_err(error)?;
                if payment != Payment::Accepted {
                    eprintln!("{}", payment.reason());
                    last_tip = (payment == Payment::Incomplete).then_some(tip);
                    if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                    continue 'selected;
                }
            }
            let mut timing = timing_start.take().map(|(_, clock)| clock);
            if waiting_attempt.is_some() {
                // Both reservations were durably synced by this worker. Never
                // re-create a missing journal or overwrite a changed binding.
                binding.require_pair(registration, slot_id)?;
            } else {
                slot_binding.reserve(registration)?;
                binding.reserve(registration)?;
            }
            if let Some(turn) = turn.as_deref_mut() { turn.hold(registration, &binding, slot_id)?; }
            let original_deadline = registered.deadline_exclusive_daa;
            let packet = match mine_selected_registration_timed(&node.client, &node.params, &view.state, authorization.clone(), &header, body, timing.as_mut()).await {
                Ok(packet) => packet,
                Err(e) if e.is::<misaka_cli::paid_hex64::CandidateTipChanged>() => {
                    if let Some(turn) = turn.as_deref_mut().filter(|turn| turn.has_peer) {
                        turn.retry = Some(std::time::Duration::from_millis(20));
                        let _ = node.client.disconnect().await;
                        return Ok(());
                    }
                    waiting_attempt = Some(binding);
                    last_tip = None;
                    continue 'selected;
                }
                Err(e) if e.is::<misaka_cli::paid_hex64::exec_payment::PaymentHold>() => {
                    eprintln!("{e}");
                    waiting_attempt = Some(binding);
                    last_tip = None;
                    if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                    continue 'selected;
                }
                Err(e) if e.is::<misaka_cli::paid_hex64::MiningTemporarilyPaused>() || e.is::<PanelClockWait>() || e.is::<FinalClockWait>() => {
                    waiting_attempt = Some(binding);
                    // Keep the certified binding. The template clock can move
                    // even while the selected sink remains unchanged.
                    if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                    last_tip = None;
                    continue 'selected;
                }
                Err(e) if e.is::<misaka_cli::paid_hex64::ModelFetchPending>() => {
                    waiting_attempt = Some(binding);
                    eprintln!("{e}");
                    if registration_resume::idle(&node, turn.as_deref_mut(), 1000).await { return Ok(()); }
                    last_tip = None;
                    continue 'selected;
                }
                Err(e) => return Err(error(e)),
            };
            binding.require_pair(registration, slot_id)?;
            registration_resume::check_empty_outcome(output)?;
            save(&outcome, tip, &node.params, &packet)?;
            if packet["result"]["outcome"].as_str() == Some("ticket_misses_target") {
                let mut ticket = [0; 32];
                let encoded = packet["result"]["ticket"].as_str().ok_or_else(|| error("missing miner ticket"))?;
                faster_hex::hex_decode(encoded.as_bytes(), &mut ticket).map_err(error)?;
                let miss = MinerTicketMiss { genesis: stage.genesis, registration_tx: signed_hash, close: child,
                    certificate: cert.certificate(), slot, ticket };
                write_new_json(&outcome, &miss)?;
                binding.restore_outcome(registration,slot_id,output)?;
                println!("{packet}");
                return Ok(());
            }
            binding.restore_outcome(registration,slot_id,output)?;
            let original = signing_journal::read(output,64 << 20)?.ok_or_else(||error("missing retained Original"))?;
            if let Some(turn) = turn.as_deref_mut() { turn.original(&original)?; }
            // Capture the destination while this worker still owns the
            // newly installed outcome, before reconnecting or yielding.
            let mut dispatch = selected_replay::Dispatch::open(output, original_deadline)?;
            let _ = dispatch.load(Some(&original))?;
            let _ = dispatch.saved(&node)?;
            return follow_original_stage(ctx, output, Some(dispatch), original, Some((cert.certificate(), original_deadline)), checkpoint, timing, turn).await;
        }
        // A funded registration cannot produce a Ticket after the original
        // EXEC publication window closes without a certified registration.
        if exec_publication_expired(view.parent_daa, rounds.exec().deadline_exclusive_daa, matched_binding) {
            if worker_sink(&node).await? != tip { continue; }
            if recorded.is_some() || saved.is_some() || MinerTicketMiss::read(miss_path)?.is_some() {
                return Err(error("past EXEC publication deadline with an unreconciled recorded attempt"));
            }
            return Err(expired_mining_window("exec_publication", serde_json::json!({"registrationTx":signed_hash,
                "slot":authorization.slot(),"stateDaa":view.parent_daa}), &header, view.parent, None,
                Some(rounds.exec().deadline_exclusive_daa)));
        }
        if window_closed {
            if (recorded.is_some() && !matched_binding) || saved.is_some() || MinerTicketMiss::read(miss_path)?.is_some() {
                return Err(error("saved miner outcome could not be reconciled with its selected registration"));
            }
            if worker_sink(&node).await? != tip { continue; }
            return Err(expired_mining_window("original", serde_json::json!({"registrationTx":signed_hash,"slot":authorization.slot()}),
                &header, view.parent, Some(rounds.panel().close_blue_score), None));
        }
        last_tip = Some(tip);
    }
}

fn contains_signed_group(block: &[Transaction], expected: &[Transaction]) -> bool {
    let mut missing: std::collections::HashSet<_> = expected.iter().map(hash).collect();
    if missing.is_empty() || missing.len() != expected.len() { return false; }
    for tx in block {
        missing.remove(&hash(tx));
        if missing.is_empty() { return true; }
    }
    false
}

/// Drive a saved Original until the selected parent's receipt authenticates the
/// exact signed group. A tip body can already carry it one header before that.
pub async fn follow_original(ctx: &Ctx, path: &Path) -> CliResult {
    let stage = signing_journal::read(path, 64 << 20)?.ok_or_else(|| error("missing signed Original"))?;
    follow_original_stage(ctx, path, None, stage, None, None, None, None).await
}

/// Only the post-tip native state can price a conditional claim. A carriage opened by
/// the tip authenticates its parent and can lag a newly accepted predecessor by one block.
async fn claim_service_ready(node: &wallet::NodeView, header: &kaspa_rpc_core::RpcHeader,
    kind: &str, subject: Hash64) -> Result<bool, CliError> {
    use misaka_palw_sdk::state_carriage_rpc::{Gc2FenceView, gc2_fence_view};
    let view = match kind {
        "original" => Gc2FenceView::Original { registration_slot: subject },
        "g14" => Gc2FenceView::G14 { claim: subject },
        _ => return Err(error("unknown conditional claim service")),
    };
    if worker_sink(node).await? != header.hash { return Ok(false); }
    let response = gc2_fence_view(&node.client, header.hash, view).await.map_err(error)?;
    if !response.available { return Ok(false); }
    if response.view_json.len() > 2048 || response.now_daa != header.daa_score {
        return Err(error("conditional claim query returned an inconsistent clock or oversized response"));
    }
    let row: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
    if row["version"] != 6 || row["point"] != header.hash.to_string() || row["key"] != subject.to_string()
        || row["kind"] != kind || row["candidateBlue"].as_u64().is_none_or(|n| n <= header.blue_score)
        || row["candidateDaa"].as_u64().is_none_or(|n| n < header.daa_score) {
        return Err(error("conditional claim query differs from the selected job"));
    }
    if !response.found {
        if !row["reservation"].is_null() { return Err(error("unexpected conditional claim reservation")); }
        return Ok(true);
    }
    let _: Hash64 = row["reservation"].as_str().ok_or_else(|| error("missing conditional reservation"))?.parse().map_err(error)?;
    if !row["open"].as_bool().ok_or_else(|| error("missing conditional claim status"))? {
        return closed_claim_service(kind, header.hash, worker_sink(node).await?);
    }
    row["free"].as_bool().ok_or_else(|| error("missing conditional claim capacity"))
}

// A stale close must not persist expired.json. All three followers re-read
// the selected receipt on Ok(false), including G14 and saved Originals.
fn closed_claim_service(kind: &str, reviewed: Hash64, observed: Hash64) -> Result<bool, CliError> {
    if reviewed != observed { return Ok(false); }
    Err(CliError::new(exit::PAID_WINDOW_EXPIRED,
        format!("conditional {kind} reservation closed before receipt on selected tip {reviewed}")))
}

fn paused_original_producer(
    native: &[Transaction], state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    beneficiary: Hash64, consent: &[u8; 64],
) -> Result<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2, &'static str> {
    kaspa_consensus_core::palw_tb1::exec_registration::original_producer(native, state, beneficiary, consent)?
        .ok_or("missing winner producer consent")
}

// The selected receipt and current tip body were checked by the follower.
// A negative result still needs the full submission review.
fn paused_original(
    params: &kaspa_consensus_core::config::params::Params, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    registration: &kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration<'_>,
    job: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    close_daa: u64, chain: &[u8; 64], native: &[Transaction], original: &Transaction, clock: (u64, u64),
    panel_wait: Option<PanelClockWait>,
    hint: Option<(kaspa_consensus_core::palw_tb1::qf1_original_carrier::clock::Review, Hash64)>,
) -> Result<bool, &'static str> {
    use kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot;
    use kaspa_consensus_core::palw_tb1::{
        exec_registration::producer_consent_message,
        qf1_original_carrier::{Qf1OriginalAdmission, Qf1OriginalCarrier, check_winner_funding, signing_id},
    };
    let (blue, daa) = clock;
    let producer = || {
        let carrier = Qf1OriginalCarrier::decode(&original.payload).map_err(|_| "invalid saved Original")?;
        let claim = signing_id(chain, &registration.key, job.slot, &job.attempt, carrier.body);
        let slot = Moe2ExecSlot { registration: registration.key, slot: job.slot, close: job.close,
            close_daa, quote: registration.quote.ok_or("missing Original funding quote")? };
        job.check_execution_slot(claim, job.attempt, &slot)?;
        let consent = producer_consent_message(chain, &registration.key, job.slot);
        paused_original_producer(native, state, registration.beneficiary, &consent)
    };
    if let Some(wait) = panel_wait {
        let terms = kaspa_consensus_core::palw_tb1::qf1_original_carrier::winner_packet_terms(chain, native)?;
        if terms != (job.claim, registration.deadline_exclusive_daa) {
            return Err("saved winner differs from its signed claim or deadline");
        }
        wait.review_winner(params, state, registration, job, close_daa, producer)?;
        return Ok(true);
    }
    if let Some((review, tip)) = hint {
        review.verify_hint(state, tip, job.close, job.slot, blue, daa)?;
    } else {
        Qf1OriginalAdmission::check_certified_slot_open(state, job.close, job.slot, blue)?;
    }
    misaka_cli::paid_hex64::paused_winner(params, state, registration, job.close, daa, || {
        check_winner_funding(job, state, daa, registration, close_daa)?;
        producer()
    })
}

fn tip_has_original(
    chain: &[u8; 64], state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    close: &kaspa_consensus_core::block::Block, slot: u64, tip: &kaspa_consensus_core::block::Block, gc2: bool,
) -> bool {
    kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalAdmission::tip_carries_slot(chain, state, close, slot, tip)
        || (gc2 && misaka_cli::paid_hex64::gc2_tip_mentions_slot(tip, close.hash(), slot))
}

fn require_empty_intake(
    view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, close: Hash64, slot: u64,
) -> CliResult {
    if view.state.qf1_panel_intake(close, view.parent).is_none()
        || view.state.qf1_original_for_slot(close, slot).map_err(error)?.is_some() {
        return Err(error("cannot establish empty selected intake for the expired Original"));
    }
    Ok(())
}

fn detached_original_exec(
    cause: &kaspa_consensus_core::palw_state_v2::CertifiedExecReadError, close: Hash64, parent: Hash64,
    committed_daa: u64, deadline_exclusive: u64,
) -> Option<&'static str> {
    use kaspa_consensus_core::palw_state_v2::CertifiedExecReadError::*;
    if committed_daa >= deadline_exclusive { return None; }
    match cause {
        MissingClose { close: id, tip } if (*id, *tip) == (close, parent) => Some("exec-close-not-visible"),
        MissingCertificate { close: id, tip } if (*id, *tip) == (close, parent) => Some("exec-certificate-not-visible"),
        _ => None,
    }
}

async fn follow_original_stage(ctx: &Ctx, output: &Path, installed: Option<selected_replay::Dispatch>,
    stage: SignedStage, registered_certificate: Option<(Hash64, u64)>, checkpoint: Option<PaidCheckpoint>,
    mut timing: Option<misaka_cli::paid_hex64::worker_timing::WorkerTiming>,
    mut turn: Option<&mut registration_resume::SignedTurn>,
) -> CliResult {
    use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource};
    use self::selected_replay::original;
    use kaspa_consensus_core::palw_tb1::qf1_original_carrier::{Qf1OriginalAdmission, TAG};

    let mut node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    if stage.genesis != node.params.genesis.hash { return Err(error("Original belongs to another genesis")); }
    let native = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    if native.iter().filter(|tx| tx.payload.starts_with(TAG)).count() != 1 {
        return Err(error("expected one signed Original carrier"));
    }
    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        node.params.net.to_string().as_bytes(), Some(stage.genesis),
    );
    let source = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?;
    let job = source.reference;
    let signed_deadline = original::signed_deadline(&chain.as_bytes(), &native, job)?;
    let certified = registered_certificate.map(|(cert, _)| cert);
    let deadline = original::review_deadline(signed_deadline, registered_certificate.map(|(_, end)| end))?;
    let Some(review) = original::initial_review(ctx, &mut node, &stage, job, certified,
        deadline, turn.as_deref_mut()).await? else { return Ok(()) };
    let (receipt, certificate) = review.state.read_certified_exec(review.parent, job.close)
        .map_err(|e| error(format!("Original review lacks its certified EXEC: {e:?}")))?;
    let close = qf1_source_body(&node, &review.state, job.close).await?;
    let (context, registration, _) = kaspa_consensus_core::palw_tb1::exec_close_carrier::ExecCloseCarrier::read_accepted_registration(
        &close, &receipt, job.slot,
    ).map_err(|e| error(format!("invalid Original registration: {e:?}")))?;
    original::check_context(source.registration_context(), context, signed_deadline, registration.deadline_exclusive_daa)?;
    if signed_deadline.is_some() && registration.quote.is_some() {
        source.open_registration(close.header.daa_score).map_err(|why| error(why.reason()))?
            .ok_or_else(|| error("signed Original lacks its EXEC reservation context"))?;
    }
    let gc2 = registration.gc2_terms.is_some();
    let registered_slot = Hash64::from_bytes(kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2ExecSlot::consent_ref(registration.key, job.slot));
    let expected_attempt = if gc2 {
        let signed = native.iter().find(|tx| tx.payload.starts_with(TAG)).ok_or_else(|| error("missing GC2 Original"))?;
        let carrier = kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier::decode(&signed.payload)
            .map_err(|_| error("invalid signed GC2 Original"))?;
        // Every submission re-derives this full-width binding on the current native EXEC
        // certificate. A selected receipt instead authenticates these exact transaction bytes.
        let binding = carrier.gc2.ok_or_else(|| error("signed GC2 Original has no work binding"))?.binding;
        kaspa_consensus_core::palw_gc2::container_attempt_label(binding.attempt)
    } else { kaspa_consensus_core::palw_qf1::attempt(context, &certificate.beacon_seed()).map_err(error)? };
    if certified.is_some_and(|expected| certificate.certificate() != expected)
        || deadline.is_some_and(|end| end != registration.deadline_exclusive_daa) || expected_attempt != job.attempt {
        return Err(error("signed Original differs from the certified EXEC attempt"));
    }
    let needs_panel_intake = registration.ticket_qualified_panel;
    let mut dispatch = match installed {
        Some(dispatch) => dispatch,
        None => selected_replay::Dispatch::open(output, registration.deadline_exclusive_daa)?,
    };
    let _ = dispatch.load(Some(&stage))?;
    drop(review);
    let mut last_tip = turn.as_deref_mut().and_then(|turn| turn.original_tip.take());
    let mut previous: Option<selected_replay::Review> = None;
    let mut last_sample = std::time::Instant::now();
    loop {
        if turn.as_deref_mut().is_some_and(|t| t.yield_before_original(last_tip)) {
            let _ = node.client.disconnect().await;
            return Ok(());
        }
        let tip = match worker_sink(&node).await {
            Ok(tip) => tip,
            Err(e) if e.code == exit::CONNECTION => {
                if turn.as_ref().is_some_and(|turn| turn.has_peer)
                    && registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                node = selected_replay::reconnect_follower(ctx, &node).await?;
                last_tip = None;
                timing = None;
                continue;
            }
            Err(e) => return Err(e),
        };
        if last_tip == Some(tip) && previous.is_some() && last_sample.elapsed() < std::time::Duration::from_secs(2) {
            if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
            continue;
        }
        let next = match selected_replay::Review::open(&node, tip).await {
            Ok(Some(next)) => next,
            Ok(None) => {
                if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                last_tip = None;
                continue;
            }
            Err(e) if e.code == exit::CONNECTION => {
                if turn.as_ref().is_some_and(|turn| turn.has_peer)
                    && registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                node = selected_replay::reconnect_follower(ctx, &node).await?;
                last_tip = None;
                timing = None;
                continue;
            }
            Err(e) => return Err(e),
        };
        last_sample = std::time::Instant::now();
        if let Some(prior) = &previous {
            let changed = prior.changed(&node, &next);
            if !changed && last_tip == Some(tip) { continue; }
            if changed { timing = None; }
        }
        let selected_review = previous.insert(next);
        dispatch.resume(&node, &stage, tip)?;
        if let Some(anchor) = checkpoint {
            anchor.check(&node).await?;
            if worker_sink(&node).await? != tip { continue; }
        }
        let (live, header) = match selected_carriage(&node, tip).await {
            Ok(live) => live,
            Err(e) => {
                if !selected_review.current(&node).await? { last_tip = None; continue; }
                return Err(e);
            }
        };
        if !selected_review.matches_header(&header) { return Err(error("Original publication differs from the selected header")); }
        let _ = dispatch.load(Some(&stage))?;
        let (live_receipt, selected) = match live.state.read_certified_exec(live.parent, job.close) {
            Ok(pair) => pair,
            Err(cause) => {
                if !selected_review.current(&node).await? { last_tip = None; continue; }
                let Some(reason) = detached_original_exec(&cause, job.close, live.parent, live.parent_daa,
                    registration.deadline_exclusive_daa) else {
                    return Err(error(format!("Original lost its certified EXEC: {cause}; retain signed packet and attempt guards")));
                };
                eprintln!("{}", serde_json::json!({"outcome":"original_reconciliation_pending","reason":reason,
                    "claim":job.claim,"slot":job.slot,"execClose":job.close,"certificate":certificate.certificate(),
                    "sink":tip,"stateParent":live.parent,"stateRoot":live.committed_root,"stateDaa":live.parent_daa.to_string(),
                    "deadlineExclusiveDaa":registration.deadline_exclusive_daa.to_string(),"newSignatures":0,
                    "resumeCondition":"reselect-original-exec-certificate"}));
                timing = None;
                last_tip = Some(tip);
                continue;
            }
        };
        if selected.certificate() != certificate.certificate() { return Err(error("Original EXEC certificate changed")); }
        if let Some((block, deadline)) = live.state.qf1_original_receipt(job.claim) {
            let original = qf1_source_body(&node, &live.state, block).await?;
            if (needs_panel_intake && !live.state.qf1_panel_intake_slot_matches(job.close, job.slot, job.claim, block))
                || !contains_signed_group(&original.transactions, &native)
                || Moe2AwardReference::from_transactions(original.transactions.iter()).ok() != Some(job) {
                return Err(error("selected claim receipt differs from signed Original group"));
            }
            if !selected_review.current(&node).await? { last_tip = None; continue; }
            if let Some(clock) = timing.take() {
                clock.selected("original", stage.genesis, job.claim, block, Some(block), tip);
            }
            println!("{}", serde_json::json!({"outcome":"original_included","claim":job.claim,"originalBlock":block,
                "execClose":job.close,"slot":job.slot,"certificate":selected.certificate(),"deadline":deadline,
                "sink":tip,"selectedParent":live.parent,"stateRoot":live.committed_root}));
            return Ok(());
        }
        let body = qf1_source_body(&node, &live.state, tip).await?;
        if !tip_has_original(&chain.as_bytes(), &live.state, &close, job.slot, &body, gc2) {
            let selected = misaka_cli::paid_hex64::original_window::selected_epoch(&live.state, live_receipt.preparation).map_err(error)?;
            let panel_close = if needs_panel_intake {
                let rounds = live.state.tb1_prepared_mining_pair(live_receipt.preparation, live.parent).map_err(error)?
                    .ok_or_else(|| error("missing Original intake schedule"))?;
                if let Some(end) = IntakeEnd::for_contract(selected, header.blue_score, header.daa_score, rounds.panel().close_blue_score,
                    registration.post_final.map(|terms| terms.last_final_daa)) {
                    require_empty_intake(&live, job.close, job.slot)?;
                    if !selected_review.current(&node).await? { last_tip = None; continue; }
                    let (blue, daa) = end.limits();
                    return Err(expired_mining_window("signed_original", serde_json::json!({"claim":job.claim,"close":job.close,"slot":job.slot}),
                        &header, live.parent, blue, daa));
                }
                (!selected).then_some(rounds.panel().close_blue_score)
            } else { None };
            let hint = if selected {
                let review = misaka_cli::paid_hex64::original_window::review(&node.client, &live.state, &header, job.close, job.slot, None).await;
                if worker_sink(&node).await? != tip { continue; }
                let review = review.map_err(error)?;
                if !review.due { last_tip = Some(tip); continue; }
                Some(review)
            } else {
                Qf1OriginalAdmission::check_certified_slot_open(&live.state, job.close, job.slot, header.blue_score.saturating_add(1))
                    .map_err(error)?;
                None
            };
            // A closed GC2 service reservation remains terminal even during a pause.
            let service_ready = !gc2 || claim_service_ready(&node, &header, "original", registered_slot).await?;
            let review_pause = |clock, panel_wait: Option<PanelClockWait>| {
                if panel_wait.is_some() { check_reserved_supplier_spends(&live.state, &native)?; }
                let original = native.iter().find(|tx| tx.payload.starts_with(TAG)).ok_or_else(|| error("missing Original"))?;
                paused_original(&node.params, &live.state, &registration, job, close.header.daa_score,
                    &chain.as_bytes(), &native, original, clock, panel_wait, hint.map(|r| (r, tip))).map_err(error)
            };
            let paused = if needs_panel_intake && (live.state.common_model_stopped(registration.class_id)
                || live.state.retirement_review(registration.class_id).is_some_and(|review| review.active(header.daa_score))) {
                let original = native.iter().find(|tx| tx.payload.starts_with(TAG)).ok_or_else(|| error("missing Original"))?;
                let clock = lifecycle_inclusion_clock(&node, &header, original).await;
                if worker_sink(&node).await? != tip { continue; }
                let clock = clock?;
                FinalClockWait::needed(header.daa_score, clock.1, registration.post_final.map(|terms| terms.last_final_daa))
                    || review_pause(clock, panel_close.and_then(|close| PanelClockWait::new(header.blue_score, clock, close)))?
            } else { false };
            if paused || !service_ready {
                // Keep the original packet, certificate and acceptance pin.
                // Reopen the receipt before every wait or send, even at this tip.
                if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                last_tip = None;
                continue;
            }
            // A receipt can be read after old review data disappears. Sending
            // still requires the exact review or its authenticated sibling.
            if let Some(reason) = original::history_wait(&node, &stage, tip, signed_deadline.is_some()).await? {
                if !selected_review.current(&node).await? { last_tip = None; continue; }
                if live.parent_daa >= registration.deadline_exclusive_daa {
                    return Err(error(format!("{reason}: signed Original expired without a recoverable review; preserve all records")));
                }
                eprintln!("{}", serde_json::json!({"outcome":"original_reconciliation_pending","reason":reason,
                    "claim":job.claim,"execClose":job.close,"slot":job.slot,"reviewBlock":stage.pinned_block,
                    "reviewParent":stage.source_parent,"certificate":certificate.certificate(),
                    "sink":tip,"stateParent":live.parent,"stateRoot":live.committed_root,
                    "stateDaa":live.parent_daa.to_string(),"deadlineExclusiveDaa":registration.deadline_exclusive_daa.to_string(),
                    "newSignatures":0,"resumeCondition":"restore-authenticated-original-review-or-selected-receipt"}));
                if registration_resume::idle(&node, turn.as_deref_mut(), 1000).await { return Ok(()); }
                last_tip = None;
                continue;
            }
            if !selected_review.current(&node).await? { last_tip = None; continue; }
            let mut attempt = selected_replay::CarrierAttempt::new(&dispatch, selected_review, signed_deadline.is_some());
            let result = submit_selected_packet(&node, &stage, tip, live.parent, panel_close, &mut attempt).await;
            match attempt.finish(result) {
                Ok(Submission::DispatchWait(wait)) => {
                    timing = None;
                    if let Some(delay) = wait {
                        // A sibling job keeps its own scan allowance and can
                        // advance before this Original is eligible again.
                        let delay_ms = delay.as_millis().clamp(1, 500) as u64;
                        if registration_resume::idle(&node, turn.as_deref_mut(), delay_ms).await { return Ok(()); }
                        last_tip = None;
                        continue;
                    }
                }
                Ok(Submission::Complete) => {
                    if let Some(clock) = timing.as_mut() { clock.submitted(); }
                }
                Ok(Submission::WaitFinalClock) => {
                    if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                    last_tip = None;
                    continue;
                }
                Ok(Submission::ReviewPanelClock(clock)) => {
                    if worker_sink(&node).await? != tip { continue; }
                    let wait = panel_close.and_then(|close| PanelClockWait::new(header.blue_score, clock, close))
                        .ok_or_else(|| error("candidate differs from the reviewed PANEL window"))?;
                    review_pause(clock, Some(wait))?;
                    if registration_resume::idle(&node, turn.as_deref_mut(), 500).await { return Ok(()); }
                    last_tip = None;
                    continue;
                }
                Err(e) => {
                    timing = None;
                    if worker_sink(&node).await? != tip { continue; }
                    return Err(e);
                }
            }
        }
        last_tip = Some(tip);
    }
}

pub async fn submit(ctx: &Ctx, path: &Path) -> CliResult {
    let stage = serde_json::from_reader(File::open(path).map_err(error)?).map_err(error)?;
    submit_stage(ctx, stage, false).await
}

#[derive(Debug, PartialEq, Eq)]
enum Submission {
    Complete,
    ReviewPanelClock((u64, u64)),
    WaitFinalClock,
    DispatchWait(Option<std::time::Duration>),
}

impl Submission {
    fn require_complete(self) -> CliResult {
        match self {
            Self::Complete => Ok(()),
            Self::DispatchWait(_) => Err(CliError::new(exit::NOT_READY, "waiting for the signed Original receipt")),
            Self::WaitFinalClock => Err(CliError::new(exit::NOT_READY, FinalClockWait.to_string())),
            Self::ReviewPanelClock(_) => Err(CliError::new(exit::NOT_READY, "candidate reached PANEL close")),
        }
    }
}

async fn submit_selected_claim(
    node: &wallet::NodeView, stage: &SignedStage, tip: Hash64, parent: Hash64,
    attempt: &mut selected_replay::CarrierAttempt<'_>,
) -> CliResult {
    // The follower durably reserved one attempt. Never nest the ordinary
    // transport retry loop inside it. Retain the original acceptance pin.
    let mut current = stage.clone();
    current.pinned_block = tip;
    current.source_parent = parent;
    submit_connected(node, current, true, Some(stage), None, Some(attempt)).await?.require_complete()
}

// Only an Original follower provides the PANEL close from this selected
// parent. Other stages retain the ordinary bounded submission policy.
async fn submit_selected_packet(
    node: &wallet::NodeView, stage: &SignedStage, tip: Hash64, parent: Hash64, panel_close: Option<u64>,
    attempt: &mut selected_replay::CarrierAttempt<'_>,
) -> Result<Submission, CliError> {
    let mut current = stage.clone();
    current.pinned_block = tip;
    current.source_parent = parent;
    // Revalidate against the live tip, but search acceptance from the original
    // signature review. Replacing both pins loses already accepted carriers.
    let mut delays = [250, 500, 1000].into_iter();
    loop {
        let result = submit_connected(node, current.clone(), true, Some(stage), panel_close, Some(&mut *attempt)).await;
        // A clock or read failure before the first wire handoff retains the
        // ordinary bounded review loop. Never nest retries after a debit.
        if !attempt.started() && matches!(&result, Err(e) if e.code == exit::PAID_SUBMISSION_UNCONFIRMED)
            && let Some(ms) = delays.next()
        {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            if !attempt.current(node).await? {
                return Ok(Submission::DispatchWait(Some(std::time::Duration::from_millis(500))));
            }
            continue;
        }
        return result;
    }
}

async fn submit_saved_stage(ctx: &Ctx, stage: &SignedStage) -> CliResult {
    submit_saved_using(ctx, stage, None).await
}

async fn submit_saved_using(ctx: &Ctx, stage: &SignedStage, first: Option<&wallet::NodeView>) -> CliResult {
    submit_saved_from(ctx, stage, first, None, None).await?.require_complete()
}

async fn submit_saved_from(
    ctx: &Ctx, stage: &SignedStage, mut first: Option<&wallet::NodeView>, review: Option<&SignedStage>,
    panel_close: Option<u64>,
) -> Result<Submission, CliError> {
    let mut delays = [250, 500, 1000].into_iter();
    loop {
        // First send may share the authenticated connection. Transport retries
        // still reconnect, revalidate the profile and submit exactly the saved bytes.
        let result = match first.take() {
            Some(node) => submit_connected(node, stage.clone(), true, review, panel_close, None).await,
            None => {
                let node = wallet::connect(ctx).await?;
                submit_connected(&node, stage.clone(), true, review, panel_close, None).await
            }
        };
        match result {
            Err(e) if e.code == exit::PAID_SUBMISSION_UNCONFIRMED => {
                let Some(ms) = delays.next() else { return Err(e) };
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            }
            other => return other,
        }
    }
}

async fn submit_stage(ctx: &Ctx, stage: SignedStage, require_pinned_tip: bool) -> CliResult {
    let node = wallet::connect(ctx).await?;
    submit_connected(&node, stage, require_pinned_tip, None, None, None).await?.require_complete()
}

// A node can evict a carrier from its mempool before the accepting child
// becomes visible. Only a selected acceptance *after* this review can clear
// that uncertainty. A transaction ID omits signatures and storage mass.
// The RPC limits both added blocks and merged blocks per page. Cap local
// work per attempt and retain only block hashes and one matching ID set.
const MAX_CARRIER_PAGES: usize = 64;

struct CarrierScan {
    cursor: Hash64,
    sink: Hash64,
    seen: std::collections::HashSet<Hash64>,
    selected: Option<(Hash64, kaspa_rpc_core::RpcAcceptedTransactionIds)>,
    pages: usize,
}

fn carrier_unconfirmed(reason: &'static str) -> CliError {
    CliError::new(exit::PAID_SUBMISSION_UNCONFIRMED, reason)
}

impl CarrierScan {
    fn new(pin: Hash64, sink: Hash64) -> Self {
        Self { cursor: pin, sink, seen: [pin].into(), selected: None, pages: 0 }
    }

    fn advance(&mut self, page: kaspa_rpc_core::GetVirtualChainFromBlockResponse, ids: &[Hash64]) -> CliResult {
        if !page.removed_chain_block_hashes.is_empty() {
            return Err(error("carrier review block or page cursor left the selected chain"));
        }
        let added = page.added_chain_block_hashes;
        if added.len() != page.accepted_transaction_ids.len() {
            return Err(error("incomplete selected carrier acceptance groups"));
        }
        if added.is_empty() && self.cursor != self.sink {
            return Err(carrier_unconfirmed("selected carrier path stopped before the pinned sink"));
        }
        for (block, group) in added.into_iter().zip(page.accepted_transaction_ids) {
            if self.cursor == self.sink {
                return Err(carrier_unconfirmed("selected carrier path advanced beyond the pinned sink"));
            }
            if !self.seen.insert(block) || group.accepting_block_hash != block {
                return Err(error("repeated block or mismatched carrier acceptance group on selected path"));
            }
            if group.accepted_transaction_ids.iter().any(|id| ids.contains(id)) {
                if self.selected.is_some() || ids.iter().any(|id| group.accepted_transaction_ids.iter().filter(|x| *x == id).count() > 1) {
                    return Err(error("duplicate or split selected carrier acceptance"));
                }
                self.selected = Some((self.cursor, group));
            }
            self.cursor = block;
        }
        self.pages += 1;
        if self.pages >= MAX_CARRIER_PAGES && self.cursor != self.sink {
            return Err(carrier_unconfirmed("selected carrier path exceeds the reconciliation page budget"));
        }
        Ok(())
    }
}

// A live pending member suppresses a repeat wire handoff only. It never
// proves selected acceptance or authorizes filling a partial selected group.
fn check_pending_member(expected: &Transaction, entry: kaspa_rpc_core::RpcMempoolEntry) -> CliResult {
    kaspa_rpc_core::mempool_observation::PoolObservation::signed(expected, Ok(entry))
        .map(|_| ())
        .map_err(|cause| CliError::rpc(&cause, error(&cause)))
}

// The older wRPC transport flattens a transaction miss into RpcSubsystem.
// That lookup supplies no positive evidence. A structured fault, including
// a halted or recovering node, must not be treated as an ordinary miss.
fn pending_lookup_failure(id: Hash64, reason: kaspa_rpc_core::RpcError) -> CliResult {
    use kaspa_rpc_core::error::{DiagnosticCode, RpcError};
    match &reason {
        RpcError::TransactionNotFound(missing) if *missing == id => Ok(()),
        RpcError::RpcSubsystem(_) => Ok(()),
        _ if reason.diagnostic().is_some_and(|d| d.code == DiagnosticCode::Unsupported) => Ok(()),
        _ => Err(CliError::rpc(&reason, error(&reason))),
    }
}

// Legacy peers may flatten either a refusal or prior acceptance into one
// message. Its spelling must never grant a transport replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CarrierRecovery {
    Transport,
    Observe,
    SelectedOnly,
}

fn carrier_recovery(id: Hash64, reason: &kaspa_rpc_core::RpcError) -> Result<CarrierRecovery, CliError> {
    use kaspa_rpc_core::error::{DiagnosticCode, RpcError};
    match reason {
        _ if kaspa_wrpc_client::error::rpc_error_is_transient_transport(reason) => Ok(CarrierRecovery::Transport),
        RpcError::RejectedTransaction(actual, _) if *actual == id => Ok(CarrierRecovery::Observe),
        RpcError::RpcSubsystem(_) => Ok(CarrierRecovery::Observe),
        _ if reason.diagnostic().is_some_and(|d| d.code == DiagnosticCode::AlreadyConsumed) => Ok(CarrierRecovery::SelectedOnly),
        _ => Err(CliError::rpc(reason, error(format!("carrier {id}: {reason}")))),
    }
}

impl CarrierRecovery {
    fn unresolved(self, id: Hash64, pin: Hash64, reason: &kaspa_rpc_core::RpcError) -> CliError {
        let code = if self == Self::Transport { exit::PAID_SUBMISSION_UNCONFIRMED } else { exit::NOT_READY };
        CliError::rpc(reason, CliError::new(code, format!("carrier {id} submission unconfirmed after {pin}: {reason}")))
    }
}

fn interrupted_review(started: bool) -> Result<Submission, CliError> {
    if started {
        return Err(carrier_unconfirmed("signed group review interrupted between carriers"));
    }
    Ok(Submission::DispatchWait(Some(std::time::Duration::from_millis(500))))
}

fn signed_carrier_in_source(txs: &[Transaction], expected: &Transaction) -> Result<bool, CliError> {
    let mut found = false;
    for tx in txs.iter().filter(|tx| tx.id() == expected.id()) {
        if tx != expected || found {
            return Err(error(format!("ambiguous or different signed carrier {} in selected source", expected.id())));
        }
        found = true;
    }
    Ok(found)
}

// A selected acceptance group may merge several source blocks. Each claim group needs
// all signed members in one body as well as one committed accepted-ID set.
fn signed_members_in_source(txs: &[Transaction], expected: &[Transaction]) -> Result<usize, CliError> {
    let mut count = 0;
    for tx in expected {
        count += usize::from(signed_carrier_in_source(txs, tx)?);
    }
    Ok(count)
}

fn check_claim_group_acceptance(expected: &[Transaction], accepted: &[Hash64], together: usize, sink_stable: bool) -> CliResult {
    if !sink_stable {
        return Err(CliError::new(exit::PAID_SUBMISSION_UNCONFIRMED, "selected tip moved during claim group reconciliation"));
    }
    let ids = expected.iter().map(Transaction::id).collect::<std::collections::HashSet<_>>();
    // A reviewed Original can carry producer and supplier consent. Do
    // not expand the shape of any G14, Final, Court or award group.
    let supplied_original = expected.len() == 4
        && expected[0].payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG)
        && kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::is_carrier(&expected[1]);
    if (!(2..=3).contains(&expected.len()) && !supplied_original) || ids.len() != expected.len() {
        return Err(error("invalid signed claim group"));
    }
    if !ids.iter().all(|id| accepted.iter().filter(|other| *other == id).count() == 1) || together != expected.len() {
        return Err(error(format!("partial or split selected claim group acceptance for {}. Preserve the signed group and check its receipt", expected[0].id())));
    }
    Ok(())
}

fn checked_carrier_header(
    block: kaspa_rpc_core::RpcBlock, parent: Hash64, accepting: Hash64, selected: bool,
) -> Result<(kaspa_consensus_core::header::Header, kaspa_rpc_core::RpcBlockVerboseData), CliError> {
    use kaspa_consensus_core::header::Header;
    let header = Header::try_from(&block.header).map_err(error)?;
    let verbose = block.verbose_data.ok_or_else(|| error("carrier acceptance lacks selected context"))?;
    let parent_matches = if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION {
        header.gc2_extension.security_parent == parent
    } else {
        header.direct_parents().contains(&parent)
    };
    if block.header.hash != accepting || kaspa_consensus_core::hashing::header::hash(&header) != accepting
        || verbose.hash != accepting || verbose.is_chain_block != selected || verbose.selected_parent_hash != parent || !parent_matches
    {
        return Err(error("carrier accepting header differs from selected path"));
    }
    Ok((header, verbose))
}

// A follower signed against the parent's authenticated state. If only its
// committing child was replaced, include the sibling's entire acceptance
// group in the scan, even when the sibling is the new sink.
fn replace_review_child(
    scan: &mut CarrierScan, page: &mut kaspa_rpc_core::GetVirtualChainFromBlockResponse,
    parent: Hash64, old: kaspa_rpc_core::RpcBlock, sibling: kaspa_rpc_core::RpcBlock,
) -> CliResult {
    let pin = scan.cursor;
    let child = page.added_chain_block_hashes.first().copied().ok_or_else(|| error("missing selected review sibling"))?;
    if scan.pages != 0 || page.removed_chain_block_hashes != [pin] || parent == pin || child == pin
        || child == parent || pin == scan.sink || parent == scan.sink {
        return Err(error("claim review lost more than its committing child"));
    }
    let (old, _) = checked_carrier_header(old, parent, pin, false)?;
    let (new, _) = checked_carrier_header(sibling, parent, child, true)?;
    use kaspa_consensus_core::palw_state_proof_v1::state_root_of_pinned_header_v1;
    let root = state_root_of_pinned_header_v1(&old, pin).map_err(|_| error("missing original claim review state"))?;
    if state_root_of_pinned_header_v1(&new, child).ok() != Some(root) {
        return Err(error("claim review siblings commit different parent states"));
    }
    scan.cursor = parent;
    scan.seen.insert(parent);
    page.removed_chain_block_hashes.clear();
    Ok(())
}

async fn selected_carrier_accepted(
    node: &wallet::NodeView, pin: Hash64, expected: &[Transaction], review_parent: Option<Hash64>,
) -> Result<bool, CliError> {
    use kaspa_consensus_core::merkle::chained_accepted_id_root;
    let first = expected.first().ok_or_else(|| error("empty carrier reconciliation"))?;
    let session = node.client.read_session();
    let current = || {
        if !node.client.same_read_session(&session) {
            return Err(carrier_unconfirmed("carrier connection changed during selected-history review"));
        }
        Ok(())
    };
    let dag = worker_dag(node).await?;
    let sink = dag.sink;
    let publication = carrier_history::publication(node, sink, dag.virtual_daa_score).await?;
    current()?;
    let mut selected_origin = None;
    let read_error = |why: kaspa_rpc_core::RpcError| {
        if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&why) {
            CliError::new(exit::PAID_SUBMISSION_UNCONFIRMED, format!("carrier {} acceptance unreadable: {why}", first.id()))
        } else {
            CliError::rpc(&why, error(&why))
        }
    };
    let ids = expected.iter().map(Transaction::id).collect::<Vec<_>>();
    let mut scan = CarrierScan::new(pin, sink);
    loop {
        let cursor = scan.cursor;
        let mut page = read_with_transport_retry(|| node.client.get_virtual_chain_from_block(cursor, true, Some(0)))
            .await.map_err(read_error)?;
        current()?;
        let first_added = page.added_chain_block_hashes.first().copied();
        if first_added.is_some() {
            // Validate the actual detached path before replace_review_child
            // rewrites the local cursor to the common reviewed parent.
            use kaspa_rpc_core::{RpcDataVerbosityLevel, market_action::ActionCheckpoint};
            let details = read_with_transport_retry(|| node.client.get_virtual_chain_from_block_v2(
                cursor, Some(RpcDataVerbosityLevel::Low), Some(0),
            )).await.map_err(read_error)?;
            current()?;
            ActionCheckpoint::verify_history_page(&node.client, cursor, &page, &details, None).await.map_err(read_error)?;
            current()?;
            if let Some(place) = carrier_history::origin(&details.chain_block_accepted_transactions, expected)?
                && selected_origin.replace(place).is_some()
            {
                return Err(error("repeated selected carrier origin across acceptance pages"));
            }
        }
        if let (Some(parent), Some(child)) = (review_parent, first_added)
            && cursor == pin && page.removed_chain_block_hashes == [pin]
        {
            let old = read_with_transport_retry(|| node.client.get_block(pin, false)).await.map_err(read_error)?;
            let sibling = read_with_transport_retry(|| node.client.get_block(child, false)).await.map_err(read_error)?;
            replace_review_child(&mut scan, &mut page, parent, old, sibling)?;
        }
        scan.advance(page, &ids)?;
        // The page verifier checked the first edge, including continuations.
        current()?;
        if scan.cursor == sink { break; }
        if worker_sink(node).await? != sink {
            return Err(carrier_unconfirmed("selected tip moved between carrier pages"));
        }
    }
    let Some((parent, group)) = scan.selected else {
        if selected_origin.is_some() { return Err(error("inconsistent carrier acceptance pages")); }
        carrier_history::recheck(node, &publication, dag.virtual_daa_score).await?;
        current()?;
        return Ok(false);
    };
    let accepting = group.accepting_block_hash;
    let (_, recorded_source) = selected_origin.filter(|(block, _)| *block == accepting)
        .ok_or_else(|| error("carrier acceptance has no matching source detail"))?;
    let block = read_with_transport_retry(|| node.client.get_block(accepting, false)).await.map_err(read_error)?;
    let (header, verbose) = checked_carrier_header(block, parent, accepting, true)?;
    let mut sources = verbose.merge_set_blues_hashes;
    sources.extend(verbose.merge_set_reds_hashes);
    sources.push(parent);
    sources.sort_unstable();
    sources.dedup();
    if sources.len() as u64 > node.params.mergeset_size_limit_history().upper_bound() {
        return Err(error("carrier acceptance exceeds the merge set limit"));
    }
    let mut together = 0;
    for source in sources {
        let body = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, source).await
            .map_err(|why| match why.downcast::<kaspa_rpc_core::RpcError>() {
                Ok(rpc) => read_error(*rpc),
                Err(other) => error(other),
            })?;
        if source == parent && chained_accepted_id_root(body.header.accepted_id_merkle_root, group.accepted_transaction_ids.clone())
            != header.accepted_id_merkle_root
        {
            return Err(error("carrier acceptance differs from the committed accepted ID root"));
        }
        // The same signed carrier may be propagated in several merged blocks.
        // Every occurrence of this ID must be byte-identical.
        let matches = signed_members_in_source(&body.transactions, expected)?;
        if source == recorded_source { together = matches; }
        current()?;
    }
    carrier_history::recheck(node, &publication, dag.virtual_daa_score).await?;
    current()?;
    let stable = worker_sink(node).await? == sink;
    current()?;
    if expected.len() > 1 {
        check_claim_group_acceptance(expected, &group.accepted_transaction_ids, together, stable)?;
    } else if !stable || together != 1 {
        return Err(carrier_unconfirmed("selected carrier lacks a stable authenticated source"));
    }
    Ok(true)
}

// Keep the one-shot submission JSON contract. A follower that recovered an
// already accepted group waits silently for its selected lifecycle receipt.
fn submission_report(group: &[Transaction], recovered_by_follower: bool) -> Option<serde_json::Value> {
    (!recovered_by_follower).then(|| serde_json::json!({"transactionIds":group.iter().map(Transaction::id).collect::<Vec<_>>() }))
}

fn await_panel_clock(
    reviewed_tip: Hash64, sink: Hash64, tip_blue: u64, clock: (u64, u64), panel_close: Option<u64>,
) -> bool {
    reviewed_tip == sink && panel_close.and_then(|close| PanelClockWait::new(tip_blue, clock, close)).is_some()
}

// G14, Final and Court reviews are bound to the selected state and candidate DAA.
// Blue may advance independently. Never substitute the quote expiry here.
fn check_claim_send_clock(reviewed: (Hash64, u64), template_daa: u64, current: (Hash64, u64)) -> CliResult {
    if reviewed.1 != template_daa || reviewed != current {
        return Err(carrier_unconfirmed("G14, Final or Court parent or DAA changed before submission; reconcile the saved signed group"));
    }
    Ok(())
}

fn check_original_send_clock(
    reviewed_tip: Hash64, reviewed_clock: (u64, u64), sink: Hash64, clock: (u64, u64),
) -> CliResult {
    if sink != reviewed_tip {
        return Err(error("selected tip changed before Original submission; recheck the signed packet"));
    }
    if clock != reviewed_clock {
        // The same sink may acquire a new candidate. Re-enter the bounded
        // saved-packet review rather than continuing a partially sent group.
        return Err(carrier_unconfirmed("Original inclusion clock changed; recheck the signed packet"));
    }
    Ok(())
}

async fn check_saved_producer(node: &wallet::NodeView, peer: Option<&str>, tip: Hash64) -> CliResult {
    if let Some(peer) = peer {
        misaka_cli::paid_hex64::SourceAuthority::verify_producer(&node.client, &node.params, peer, tip)
            .await.map_err(|e| {
                if misaka_cli::paid_hex64::SourceAuthority::temporarily_unavailable(&*e) {
                    CliError::new(exit::PAID_SUBMISSION_UNCONFIRMED, e.to_string())
                } else { error(e) }
            })?;
    }
    Ok(())
}

fn public_phase_packet(tx: &Transaction) -> bool {
    use kaspa_consensus_core::palw_tb1::{ready_carrier::COMMON_READY_TAG, vss_public::COMMON_TAG};
    tx.payload.starts_with(COMMON_READY_TAG) || tx.payload.starts_with(COMMON_TAG)
}

// Check the entire pending group before the first RPC send. A saved packet
// may outlive its original selected cut or the joint preparation deadline.
async fn review_public_phases(
    node: &wallet::NodeView, tip: Hash64, pending: &[&Transaction],
) -> Result<Option<(kaspa_rpc_core::RpcHeader, (u64, u64))>, CliError> {
    use kaspa_consensus_core::palw_tb1::{
        ready_carrier::{COMMON_READY_TAG, check_common_ready_packet_at},
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::CommonVssEpoch,
    };
    use kaspa_consensus_core::palw_tb1::vss_public::funding::{can_fund_public_phase, check_packet};
    let Some(first) = pending.first() else { return Ok(None) };
    let (live, header) = selected_carriage(node, tip).await?;
    let clock = lifecycle_inclusion_clock(node, &header, first).await?;
    if !node.params.palw_tb1_common_roles_active_at(clock.1) {
        return Err(error("common TB1 duties are inactive at submission"));
    }
    let epoch = CommonVssEpoch::from_state(&live.state).map_err(error)?
        .ok_or_else(|| error("missing selected common TB1 keys for public phase submission"))?;
    for tx in pending {
        if tx.payload.starts_with(COMMON_READY_TAG) {
            if !RecoveryPurpose::ORDERED.into_iter().any(|purpose| {
                can_fund_public_phase(&epoch.plan, purpose, 3, clock)
                    && check_common_ready_packet_at(&tx.payload, &epoch, purpose, clock.0).is_some()
            }) {
                return Err(error("signed Ready differs from the selected round, signer or preparation window"));
            }
        } else {
            let cut = tx.payload.get(72..136).and_then(|v| v.try_into().ok()).map(Hash64::from_bytes)
                .ok_or_else(|| error("missing signed VSS phase cut"))?;
            let expected = RecoveryPurpose::ORDERED.into_iter().find_map(|purpose| {
                let (_, _, phase) = check_packet(&tx.payload, &epoch, purpose, header.blue_score, tip, cut)?;
                can_fund_public_phase(&epoch.plan, purpose, phase.into(), clock)
                    .then(|| epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[usize::from(phase)])
            }).ok_or_else(|| error("signed VSS differs from the selected round, signer or preparation window"))?;
            check_selected_vss_cut(node, cut, expected).await?;
        }
    }
    if worker_sink(node).await? != tip {
        return Err(error("selected tip changed during public phase review"));
    }
    Ok(Some((header, clock)))
}

async fn submit_connected(
    node: &wallet::NodeView, stage: SignedStage, require_pinned_tip: bool, review: Option<&SignedStage>,
    panel_close: Option<u64>, mut carrier_attempt: Option<&mut selected_replay::CarrierAttempt<'_>>,
) -> Result<Submission, CliError> {
    check_saved_producer(node, stage.expected_producer_peer.as_deref(), stage.pinned_block).await?;
    check_paid_profile(node).await?;
    if stage.genesis != node.params.genesis.hash {
        return Err(error("signed stage belongs to another genesis"));
    }
    let exec_publication = if stage.transactions.iter().any(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG)) {
        Some(first_exec::Publication::begin(node, stage.pinned_block).await?)
    } else { None };
    let (view, head) = selected_carriage(&node, stage.pinned_block).await?;
    if view.parent != stage.source_parent {
        return Err(error("signed stage differs from its pinned parent"));
    }
    // Parse the whole group before the first send. RPC accepts individual carriers.
    let native = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    if native.is_empty() || native.iter().any(|tx| tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE) {
        return Err(error("stage has no funded lifecycle group"));
    }
    mad2_first_journal::reject_individual_send(&node.params, &native)?;
    check_work_group_mass(&node.params, &native)?;
    check_fresh_group(&node.params, &native, stage.fresh_commitment, Some(head.daa_score),
        stage.common_panel_close.is_some() || stage.g14_approval.is_some() || stage.public_final.is_some() || stage.model_admission.is_some())?;
    let has_canonical = native.iter().any(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_canonical_ccu_v1::admission::TAG));
    if has_canonical != stage.model_admission.is_some()
        || (stage.model_admission.is_some() && (stage.common_panel_close.is_some() || stage.g14_approval.is_some() || stage.public_final.is_some()))
    {
        return Err(error("canonical model stage is missing its typed scope or conflicts with another stage"));
    }
    if native.iter().any(|tx| capital::is_assignment_payload(&tx.payload)) {
        if native.len() != 1 || worker_sink(&node).await? != stage.pinned_block {
            return Err(error("capital assignment requires its reviewed sink and a single carrier"));
        }
    }
    let mut reviewed_tb1 = None;
    #[cfg(unix)]
    if let Some(tx) = native.iter().find(|tx| kaspa_consensus_core::palw_tb1::direct::is_control(&tx.payload)) {
        if native.len()!=1 || worker_sink(node).await? != stage.pinned_block || stage.source_parent != view.parent {
            return Err(error("direct TB1 service needs one exact carrier at its selected parent"));
        }
        let (block, checked) = reviewed_tb1_template(node, &head, tx).await?;
        direct::review_signed(node, &view.state, stage.pinned_block, (block.header.blue_score, block.header.daa_score), tx).await?;
        reviewed_tb1 = Some((checked, head.clone()));
    }
    use kaspa_consensus_core::palw_tb1::common_role::intent;
    if let Some(tx) = native.iter().find(|tx| intent::is_control(&tx.payload)) {
        if native.len()!=1 || tx.inputs.is_empty() || worker_sink(node).await? != stage.pinned_block {
            return Err(error("ROLE consent requires a single funded carrier at its selected parent"));
        }
        let (block,checked)=reviewed_tb1_template(node,&head,tx).await?;
        intent::review_packet(&node.params,&view.state,block.header.blue_score,block.header.daa_score,&tx.payload).map_err(error)?;
        reviewed_tb1=Some((checked,head.clone()));
    }
    use kaspa_consensus_core::palw_tb1::common_keys;
    if let Some(tx) = native.iter().find(|tx| common_keys::is_binding(&tx.payload)) {
        let expected_len = if tx.payload.starts_with(common_keys::SCHEDULE_TAG) {
            common_keys::SCHEDULE_PAYLOAD_LEN
        } else {
            common_keys::PAYLOAD_LEN
        };
        if native.len() != 1 || tx.payload.len() != expected_len {
            return Err(error("TB1 key registration requires one complete binding carrier"));
        }
        let tip = worker_sink(&node).await?;
        let header = node.client.get_block(tip, false).await.map_err(error)?.header;
        if header.hash != tip { return Err(error("wrong TB1 binding review header")); }
        let (block, checked) = reviewed_tb1_template(node, &header, tx).await?;
        reviewed_tb1 = Some((checked, header.clone()));
        let daa = block.header.daa_score;
        let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-key-binding-preview".into(), key: if node.params.uses_genesis_contract() || node.params.is_paid_devnet() {
                format!("{tip}/{daa}/{}/{}", block.header.blue_score, faster_hex::hex_string(&tx.payload))
            } else {
                format!("{tip}/{daa}/{}", faster_hex::hex_string(&tx.payload))
            },
        }).await.map_err(error)?;
        let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
        if !response.available || !response.found || review["point"] != tip.to_string()
            || ((node.params.uses_genesis_contract() || node.params.is_paid_devnet())
                && review["candidateBlue"].as_u64() != Some(block.header.blue_score))
            || review["candidateDaa"].as_u64() != Some(daa) || review["committedRoot"] != block.header.palw_state_root.to_string()
            || worker_sink(&node).await? != tip {
            return Err(error("signed TB1 key registration differs from the current template state"));
        }
    }
    use kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG;
    if let Some(expected_close) = stage.common_panel_close {
        let [tx] = native.as_slice() else { return Err(error("common PANEL close requires one funded carrier")); };
        if !tx.payload.starts_with(PANEL_CLOSE_TAG) { return Err(error("missing signed PANEL close")); }
        let tip = worker_sink(&node).await?;
        let (view, header) = selected_carriage(&node, tip).await?;
        let (candidate, checked) = reviewed_tb1_template(node, &header, tx).await?;
        reviewed_tb1 = Some((checked, header.clone()));
        let review = selected_panel_intake(&node, &view.state, &header, expected_close, candidate.header.daa_score, Some(&tx.payload)).await?;
        review.check_close_template(&candidate.header).map_err(error)?;
        if worker_sink(&node).await? != tip {
            return Err(error("selected tip changed during PANEL close review"));
        }
    }
    use kaspa_consensus_core::palw_tb1::common_rebootstrap;
    if let Some(tx) = native.iter().find(|tx| tx.payload.starts_with(common_rebootstrap::KEY_BOUND_TAG)) {
        if native.len() != 1 {
            return Err(error("initial recovery submission requires one certificate transaction"));
        }
        let tip = worker_sink(&node).await?;
        let header = node.client.get_block(tip, false).await.map_err(error)?.header;
        if header.hash != tip { return Err(error("recovery review header differs from the selected tip")); }
        let (block, checked) = reviewed_tb1_template(node, &header, tx).await?;
        reviewed_tb1 = Some((checked, header.clone()));
        let (daa, blue) = (block.header.daa_score, block.header.blue_score);
        let (assignment, packet) = common_rebootstrap::key_bound_signed_preview(
            &tx.payload, &node.params, daa, blue,
        ).map_err(error)?;
        common_rebootstrap::calendar::check_signed_parent(&node.params, packet, header.daa_score).map_err(error)?;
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
            || worker_sink(&node).await? != tip {
            return Err(error("signed recovery is no longer eligible at the selected tip"));
        }
    }
    use kaspa_consensus_core::palw_tb1::{exec_close_carrier::{ExecCloseCarrier, EXEC_CLOSE_CARRIER_TAG}, panel_payee};
    let mut closes = native.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG)).peekable();
    let exec_group = closes.peek().is_some();
    let mut exec_review = None;
    if let Some(tx) = closes.next() {
        if closes.next().is_some() {
            return Err(error("signed stage contains multiple EXEC closes"));
        }
        producer_exec::check_exec_inputs(
            native.iter().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)), &Default::default(),
        )?;
        let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
            .map_err(|e| error(format!("invalid EXEC close: {e:?}")))?;
        let round = &close.closure.round;
        let (blue, daa) = lifecycle_inclusion_clock(&node, &head, tx).await?;
        first_exec::review_saved(node, &view.state, &head, &close, blue, daa).await?;
        exec_review = Some((tx, (blue, daa)));
        let freeze = close.closure.commitment(stage.pinned_block);
        panel_payee::read_close(&view.state, &round.chain_id, &freeze, daa, &native).map_err(error)?;
        if worker_sink(&node).await? != stage.pinned_block {
            return Err(error("EXEC close parent changed; review the new freeze before submitting"));
        }
    }
    use kaspa_consensus_core::{palw_state_v2::Qf1TerminalUpdate, palw_tb1::mad2_admission};
    let enrollment = native.iter().find(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_authority::TAG));
    let quorum = native.iter().find(|tx| tx.payload.starts_with(mad2_admission::QUORUM_TAG));
    let proposal = native.iter().find(|tx| tx.payload.starts_with(mad2_admission::PROPOSAL_TAG));
    if stage.model_admission.is_some() && (proposal.is_none() || quorum.is_some() || enrollment.is_some()) {
        return Err(error("canonical model packet must open exactly its reviewed proposal"));
    }
    if let Some(tx) = enrollment {
        let (_, intake_daa) = lifecycle_inclusion_clock(&node, &head, tx).await?;
        check_enrollment_at_sink(&node, &view.state, stage.pinned_block, intake_daa, &native).await?;
        if worker_sink(&node).await? != stage.pinned_block {
            return Err(error("committee enrollment requires its reviewed sink"));
        }
    }
    if let Some(tx) = quorum.or(proposal) {
        let tip = worker_sink(&node).await?;
        let (live, header) = selected_carriage(&node, tip).await?;
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        );
        let (_, intake_daa) = lifecycle_inclusion_clock(&node, &header, tx).await?;
        if let Some(terms) = stage.model_admission { terms.check_group(&node.params, &native, intake_daa).map_err(error)?; }
        let (marker, update) = live.state.common_admission_update(&native, network.as_bytes(), intake_daa, &node.params, |state, object| {
            stage.fresh_commitment.is_some() && mad2_admission::registration::verify_candidate_signature(&node.params, state, object, network,
                |pk, msg, sig, ctx| kaspa_txscript::verify_mldsa87_with_context(pk, msg, sig, ctx).unwrap_or(false)).is_ok()
        }).ok_or_else(|| error("MAD2 packet no longer admissible"))?;
        if let Some(expected) = stage.fresh_commitment {
            if expected.as_bytes() != marker || !matches!(&update,
                Qf1TerminalUpdate::CommonOpening(_, mad2_admission::registration::RegistrationOpening::NewRegistration
                    | mad2_admission::registration::RegistrationOpening::HfProposal { .. }))
            {
                return Err(error("fresh TIR marker or registration changed at the actual native intake parent"));
            }
        }
        if stage.model_admission.is_some_and(|terms| terms.commitment.as_bytes() != marker) {
            return Err(error("canonical model marker changed at the actual native intake parent"));
        }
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
        if worker_sink(&node).await? != tip {
            return Err(error("selected tip changed during MAD2 packet review; retry the signed packet"));
        }
    }
    use kaspa_consensus_core::palw_tb1::qf1_original_carrier;
    let original_review = if let Some(original_tx) = native.iter().find(|tx| tx.payload.starts_with(qf1_original_carrier::TAG)) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        let reference = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?.reference;
        let tip = worker_sink(&node).await?;
        let (live, header) = selected_carriage(&node, tip).await?;
        let close = qf1_source_body(&node, &live.state, reference.close).await?;
        let (blue, daa) = lifecycle_inclusion_clock(&node, &header, original_tx).await?;
        if panel_close.is_some() && tip != stage.pinned_block {
            return Err(error("selected tip changed before Original review; recheck the signed packet"));
        }
        let receipt = live.state.tb1_exec_close_receipt(reference.close).ok_or_else(|| error("missing selected EXEC close"))?;
        let (_, registration, _) = kaspa_consensus_core::palw_tb1::exec_close_carrier::ExecCloseCarrier::read_accepted_registration(
            &close, &receipt, reference.slot).map_err(|_| error("invalid selected EXEC registration"))?;
        let last_final = registration.post_final.map(|terms| terms.last_final_daa);
        if panel_close.is_some() && FinalClockWait::needed(header.daa_score, daa, last_final) {
            return Ok(Submission::WaitFinalClock);
        }
        if await_panel_clock(stage.pinned_block, tip, header.blue_score, (blue, daa), panel_close) {
            return Ok(Submission::ReviewPanelClock((blue, daa)));
        }
        let gc2 = registration.gc2_terms.is_some();
        if gc2 {
            let original = qf1_original_carrier::Qf1OriginalCarrier::decode(&original_tx.payload)
                .map_err(|_| error("invalid saved GC2 Original"))?;
            let annex = original.gc2.as_ref().filter(|annex| annex.job_tokens.is_some())
                .ok_or_else(|| error("new GC2 Original requires its exact O2 prompt opening"))?;
            if native.len() != 4 { return Err(error("GC2 Original requires its complete saved four-transaction packet")); }
            let bytes = borsh::to_vec(&native).map_err(error)?;
            let key = format!("{tip}/{blue}/{daa}/{}", faster_hex::hex_string(&bytes));
            let response = read_with_transport_retry(|| node.client.get_palw_fence_schedule(
                kaspa_rpc_core::GetPalwFenceScheduleRequest { view: "gc2-original-review-v1".into(), key: key.clone() },
            )).await.map_err(error)?;
            if !response.available || !response.found || response.now_daa != header.daa_score || response.view_json.len() > 4096 {
                return Err(error("native GC2 packet review is unavailable at the pinned parent"));
            }
            let review: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
            let hashes: Vec<_> = native.iter().map(hash).collect();
            if review["version"] != 1 || review["point"] != tip.to_string()
                || review["candidateBlue"].as_u64() != Some(blue) || review["candidateDaa"].as_u64() != Some(daa)
                || review["claim"] != reference.claim.to_string() || review["canonicalAttempt"] != annex.binding.attempt.to_string()
                || review["signedTransactions"] != serde_json::json!(hashes) {
                return Err(error("native GC2 review differs from the exact saved signatures or selected context"));
            }
            // This preflight does not certify work. The same bytes go through
            // ordinary per-transaction submission and native block admission.
        } else if let Some(contract) = if misaka_cli::paid_hex64::original_window::selected_epoch(&live.state, receipt.preparation).map_err(error)? {
            let review = misaka_cli::paid_hex64::original_window::review(
                &node.client, &live.state, &header, reference.close, reference.slot, Some((blue, daa)),
            ).await.map_err(error)?;
            if !review.due { return Ok(Submission::WaitFinalClock); }
            review.packet(&node.params, &live.state, tip, &close, &native, blue, daa).map_err(error)?
        } else {
            qf1_original_carrier::check_original_submission(&node.params, &live.state, &close, &native, blue, daa).map_err(error)?
        } {
            misaka_cli::paid_hex64::check_submitted_supplier_inputs(&node.client, &node.params, &live.state, contract, tip)
                .await.map_err(error)?;
        }
        let tip_body = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, tip).await.map_err(error)?;
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        );
        if qf1_original_carrier::Qf1OriginalAdmission::tip_carries_slot(&chain.as_bytes(), &live.state, &close, reference.slot, &tip_body)
            || (gc2 && misaka_cli::paid_hex64::gc2_tip_mentions_slot(&tip_body, reference.close, reference.slot)) {
            return Err(error("selected tip already carries an Original for this EXEC slot; check its receipt before retrying"));
        }
        if worker_sink(&node).await? != tip {
            return Err(error("selected tip changed during Original review; retry the signed packet"));
        }
        Some((header, original_tx, (blue, daa), last_final))
    } else {
        None
    };
    use kaspa_consensus_core::palw_tb1::{panel_reply_carrier, panel_mismatch};
    let approval = native.iter().find(|tx| tx.payload.starts_with(panel_reply_carrier::TAG));
    let mismatch = native.iter().find(|tx| tx.payload.starts_with(panel_mismatch::TAG));
    if stage.g14_approval.is_some() && approval.is_none() {
        return Err(error("G14 approval packet lacks its signed reply"));
    }
    let mut claim_review = None;
    if let Some(carrier) = approval.or(mismatch) {
        if approval.is_some() && mismatch.is_some() { return Err(error("conflicting G14 approval and mismatch notice")); }
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_state_v2::Qf1CourtOutcome};
        let reference = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?.reference;
        let tip = worker_sink(&node).await?;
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
        let (blue, daa) = lifecycle_inclusion_clock(&node, &header, carrier).await?;
        let mut booked_blue = None;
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
            if live.state.qf1_bmr1_requires_consent(reference.claim) {
                if native.len() != 3 {
                    return Err(error("G14 approval requires a funded Bond responsibility carrier"));
                }
                kaspa_consensus_core::palw_bmr1_consent::verify(&live.state, &draw, &native).map_err(error)?;
            } else if native.len() != 2 {
                return Err(error("unexpected G14 responsibility carrier"));
            }
            if let Some(terms) = stage.g14_approval {
                terms.check_group(&native[..2]).map_err(error)?;
            }
            let end = misaka_cli::paid_hex64::check_approval_clock(
                Some(header.daa_score), daa,
                live.state.qf1_hard_end(reference.claim).ok_or_else(|| error("missing G14 approval horizon"))?, draw.deadline,
            ).map_err(selected_replay::claim_review_error)?;
            let marker = draw.check_reply_group(&native, daa).map_err(error)?;
            // Older packets recorded the original duty deadline. The ledger's earlier hard end applies to both formats.
            if stage.g14_approval.is_some_and(|terms| (terms.deadline_exclusive != end && terms.deadline_exclusive != draw.deadline)
                || terms.marker.as_bytes() != marker) {
                return Err(error("G14 packet marker or deadline differs from the selected duty"));
            }
            if misaka_cli::paid_hex64::original_window::require_follow(&live.state, Some((&node.client, &header)),
                reference, blue, daa, false).await.map_err(selected_replay::claim_review_error)? {
                booked_blue = Some(blue);
            }
        }
        if worker_sink(&node).await? != tip {
            return Err(error("selected tip changed during G14 reply review; retry the signed packet"));
        }
        claim_review = Some((header, carrier, daa, booked_blue));
    }
    use kaspa_consensus_core::palw_tb1::{
        panel_material::{OriginalMaterial, PublicMaterialTerms},
        qf1_terminal_carrier::{ParameterPiece, Qf1TerminalCarrier},
    };
    let mut court_pair = false;
    if let Some((carrier, kind)) = native.iter().find_map(|tx| court_filing_kind(&tx.payload).map(|kind| (tx, kind))) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        let reference = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?.reference;
        if kind != CourtFilingKind::VerdictEvidence || view.state.qf1_deadlines(reference.claim).is_some() {
            let pair: &[Transaction; 2] = native.as_slice().try_into().map_err(|_| error("expected funded Court carrier and reference"))?;
            if !matches!(kind, CourtFilingKind::VerdictEvidence | CourtFilingKind::RetainedOpening)
                && (pair[0].id() != carrier.id() || pair[1].payload.as_slice() != reference.encode().as_slice()) {
                return Err(error("signed Court group differs from its carrier and Original reference"));
            }
            let tip = worker_sink(&node).await?;
            let (live, header) = selected_carriage(&node, tip).await?;
            let (_, daa) = lifecycle_inclusion_clock(&node, &header, carrier).await?;
            let receipt = live.state.qf1_original_receipt(reference.claim).ok_or_else(|| error("missing selected Court Original"))?;
            let clock = live.state.qf1_deadlines(reference.claim);
            if clock != view.state.qf1_deadlines(reference.claim)
                || Some(receipt) != view.state.qf1_original_receipt(reference.claim)
                || live.state.fast_public_window(reference.claim).map_err(error)? != view.state.fast_public_window(reference.claim).map_err(error)?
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
                CourtFilingKind::RetainedOpening => {
                    let other = if pair[0].id() == carrier.id() { &pair[1] } else { &pair[0] };
                    misaka_palw_sdk::paid_court::retained_request_eligible(
                        &node.params, &live.state, reference.claim, &original, daa, &carrier.payload, &other.payload,
                    ).map_err(error)?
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
            if claim_review.is_some() { return Err(error("conflicting Court and G14 groups")); }
            claim_review = Some((header, carrier, daa, None));
            court_pair = true;
        }
    }
    use kaspa_consensus_core::palw_tb1::panel_material::{REQUEST_TAG, PUBLIC_END_REQUEST_TAG};
    if let Some(request) = native.iter().find(|tx| tx.payload.starts_with(REQUEST_TAG)
        || tx.payload.starts_with(PUBLIC_END_REQUEST_TAG) && court_filing_kind(&tx.payload).is_none()) {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        let (source, reference_tx) = Moe2AwardSource::from_transactions_with_carrier(&native).map_err(|e| error(e.reason()))?;
        let tip = worker_sink(&node).await?;
        let (live, _) = selected_carriage(&node, tip).await?;
        Qf1TerminalCarrier::check_signed_filing_capacity(&node.params, &live.state, source.reference.claim, request, reference_tx).map_err(error)?;
    }
    use kaspa_consensus_core::palw_tb1::panel_material::REPLY_TAG;
    let mut replies = native.iter().filter(|tx| tx.payload.starts_with(REPLY_TAG));
    if let Some(reply) = replies.next() {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        if replies.next().is_some() || native.len() != 2 || claim_review.is_some() {
            return Err(error("expected one Court material reply and its reference"));
        }
        let (actor, _) = reply.payload[REPLY_TAG.len()..].split_first_chunk::<64>().ok_or_else(|| error("missing Court material actor"))?;
        let actor = Hash64::from_bytes(*actor);
        let (source, reference_tx) = Moe2AwardSource::from_transactions_with_carrier(&native).map_err(|e| error(e.reason()))?;
        let reference = source.reference;
        let expected = view.state.qf1_pending_material_case_at(reference.claim, actor, head.daa_score).map_err(error)?
            .ok_or_else(|| error("material request was not pending at the signed stage"))?;
        let tip = worker_sink(&node).await?;
        let (live, header) = selected_carriage(&node, tip).await?;
        Qf1TerminalCarrier::check_signed_filing_capacity(&node.params, &live.state, reference.claim, reply, reference_tx).map_err(error)?;
        let (_, daa) = lifecycle_inclusion_clock(&node, &header, reply).await?;
        let current = live.state.qf1_pending_material_case_at(reference.claim, actor, daa).map_err(error)?
            .ok_or_else(|| error("material request is closed or its reply deadline has passed"))?;
        if current.request_block() != expected.request_block() || current.attempt() != reference.attempt
            || live.state.qf1_original_receipt(reference.claim) != view.state.qf1_original_receipt(reference.claim)
            || live.state.fast_public_window(reference.claim).map_err(error)? != view.state.fast_public_window(reference.claim).map_err(error)? {
            return Err(error("material reply differs from the selected request or Original"));
        }
        if !live.state.qf1_check_material_reply_payload(reference.claim, actor, daa, &reply.payload).map_err(error)? {
            return Err(error("signed material opening differs from the selected Trace request"));
        }
        let dag = worker_dag(&node).await?;
        if dag.sink != tip || dag.virtual_daa_score != daa {
            return Err(error("selected tip or inclusion clock changed during material reply review; retry the signed packet"));
        }
        claim_review = Some((header, reply, daa, None));
        court_pair = true;
    }
    use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{FINAL_TAG, work_disclosure};
    if let Some(terms) = stage.public_final { terms.check_group(&native).map_err(error)?; }
    if let Some(marker) = native.iter().find(|tx| tx.payload.starts_with(FINAL_TAG)) {
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_tb1::candidate_carriage};
        let tip = worker_sink(&node).await?;
        let (live, header) = selected_carriage(&node, tip).await?;
        let (blue, daa) = lifecycle_inclusion_clock(&node, &header, marker).await?;
        if !node.params.palw_fow1_public_final_active_at(daa)
            || marker.payload.as_slice() != FINAL_TAG
            || candidate_carriage::profile_transition_tag(&native, true, true, node.params.palw_final_material_validation_at(daa)).ok() != Some(Some(FINAL_TAG)) {
            return Err(error("signed group is not an active public Final request"));
        }
        let source = Moe2AwardSource::from_transactions(&native).map_err(|e| error(e.reason()))?;
        let (original, _) = live.state.qf1_original_receipt(source.reference.claim).ok_or_else(|| error("missing Final Original"))?;
        let disclosure = work_disclosure(&native).map_err(error)?;
        let (close, original) = tokio::join!(
            qf1_source_body(&node, &live.state, source.reference.close),
            qf1_source_body(&node, &live.state, original),
        );
        let (close, original) = (close?, original?);
        let reviewed_marker = misaka_cli::paid_hex64::review_final(&node.params, &live.state, live.parent, daa, source, &close, &original, disclosure)
            .map_err(selected_replay::claim_review_error)?;
        if let Some(terms) = stage.public_final {
            let current = kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms::from_review(
                &live.state, source.reference, daa, reviewed_marker,
            ).map_err(error)?;
            if current != terms { return Err(error("Final packet differs from the current Court decision or reservation")); }
        }
        if worker_sink(&node).await? != tip {
            return Err(error("selected tip changed during Final review; retry the signed packet"));
        }
        if claim_review.is_some() {
            return Err(error("G14 and Final require separate reviewed groups"));
        }
        let booked = misaka_cli::paid_hex64::original_window::require_follow(&live.state, Some((&node.client, &header)),
            source.reference, blue, daa, true).await.map_err(selected_replay::claim_review_error)?;
        claim_review = Some((header, marker, daa, booked.then_some(blue)));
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
        let work = resolve_moe3_award_work(&chain.as_bytes(), &view.state, job, &close, &original, disclosure)
            .map_err(|why| error(format!("MOE3 disclosure differs from the accepted work: {why:?}")))?;
        if !work.certification_subject().moe3_export_ready(&view.state, &node.params, award_daa).map_err(error)? {
            return Err(CliError::new(exit::NOT_READY, "MOE3 export awaits reward and settled-anchor maturity"));
        }
        if worker_sink(&node).await? != stage.pinned_block {
            return Err(error("MOE3 subsidy source is no longer the selected tip"));
        }
    }
    let tip = worker_sink(&node).await?;
    if original_review.as_ref().is_some_and(|(header, ..)| header.hash != tip) {
        return Err(error("selected tip changed between Original and fee review; recheck the signed packet"));
    }
    if tip == stage.pinned_block {
        check_reserved_supplier_spends(&view.state, &native)?;
    } else {
        let (current, _) = selected_carriage(&node, tip).await?;
        check_reserved_supplier_spends(&current.state, &native)?;
    }
    if worker_sink(&node).await? != tip {
        return Err(error("selected tip changed during fee reservation review; retry the signed packet"));
    }
    for tx in &native {
        use kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::selected_history;
        // A saved PLAN4 presented before adoption is an opaque fee-paying payload on the predecessor.
        // The authenticated pinned header must be its signed parent, and its source template must recognize it.
        if !selected_history::recognizes(&node.params, &view.state, head.daa_score, &tx.payload).map_err(error)? {
            return Err(error("signed selected calendar is outside the active rule at its pinned source parent"));
        }
        use kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::plan2;
        let public_plan = plan2::is_plan_payload(&tx.payload)
            && node.params.palw_public_gc2.and_then(|p| p.public_activation()).is_some_and(|a| a.adoption_v2.is_some());
        if public_plan && plan2::selected_packet_version(&tx.payload) != Some(plan2::EVENT_VERSION) {
            return Err(error("new public P2 V2 admission requires PLAN6"));
        }
        if let Some(parent)=view.state.gc2_admission_source_parent(&tx.payload).map_err(error)? {
            let template=lifecycle_template(&node,tip,tx).await?;
            if !selected_history::recognizes(&node.params, &view.state, template.header.daa_score, &tx.payload).map_err(error)? {
                return Err(error("signed selected calendar is outside the active rule at its source template"));
            }
            if native.len()!=1 || parent!=stage.pinned_block || tip!=parent || template.header.gc2_extension.security_parent!=parent
                || worker_sink(&node).await?!=parent {return Err(error("GC2 signed admission parent changed before submission"));}
            if public_plan {
                gc2_plan::review_public_submission(node, parent, &tx.payload, template.header.blue_score, template.header.daa_score).await?;
            }
        }
    }
    // Active P2 carriers must retain their reviewed sink. Earlier opaque
    // payload semantics and all existing native admission checks are preserved.
    for tx in &native {
        use kaspa_consensus_core::palw_gc2::panel_v2::{ENROLLMENT_TAG_V2, PanelEnrollmentV2};
        if tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            && node.params.isolated_gc2_profile_at(head.daa_score)
                .is_some_and(|profile| profile.manifest().version == 2)
            && tx.payload.starts_with(ENROLLMENT_TAG_V2)
        {
            let packet = PanelEnrollmentV2::decode(&tx.payload).map_err(error)?;
            let bond = packet.terms.bond.0;
            if native.iter().flat_map(|other| &other.inputs)
                .any(|input| input.previous_outpoint == bond)
            {
                return Err(error("P2 carrier group spends its responsibility Bond"));
            }
            gc2_panel::check_native_backing_at_sink(
                &node, &view.state, stage.pinned_block, head.daa_score, bond,
            ).await?;
        }
    }
    if require_pinned_tip && tip != stage.pinned_block {
        return Err(error("worker submission requires its reviewed selected tip"));
    }
    // A proposal and its reviewed disclosure carriers must reach the same block.
    // Individual RPC acceptance provides no atomic group guarantee, so these
    // exact reviewed bytes use the existing operator-local heartbeat path.
    if stage.fresh_commitment.is_some() {
        return Err(error("fresh TIR admission requires atomic inclusion. Use the saved packet as MISAKA_HEARTBEAT_MAD2_PACKET and observe the native opening receipt"));
    }
    if stage.model_admission.is_some() {
        return Err(error("canonical model admission cannot use individual transaction RPC submission; use mining prepare-mad2-model-proposal --output-packet with the exact .json path configured as MISAKA_HEARTBEAT_MAD2_PACKET on the heartbeat node, then observe its native opening receipt; do not submit the three carriers separately"));
    }
    // Never fill in missing claim group members after a partial selected spend.
    // Reconcile once before the first send, including retries of the original pin.
    let followed_original = carrier_attempt.is_some() && original_review.is_some();
    let atomic_group = followed_original || court_pair || native.iter().any(|tx| claim_group_marker(&tx.payload));
    let acceptance_pin = review.unwrap_or(&stage).pinned_block;
    let sibling_review = followed_original && carrier_attempt.as_ref().is_some_and(|attempt| attempt.signed_winner);
    let review_parent = review.filter(|saved| sibling_review || (atomic_group
        && saved.genesis == kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash
        && !node.params.is_paid_devnet() && node.params.isolated_gc2_profile().is_none()
        && (saved.g14_approval.is_some() != saved.public_final.is_some())))
        .map(|saved| saved.source_parent);
    let report = |recovered| {
        if let Some(value) = submission_report(&native, recovered && require_pinned_tip) {
            println!("{value}");
        }
        Ok(Submission::Complete)
    };
    if atomic_group {
        if selected_carrier_accepted(node, acceptance_pin, &native, review_parent).await? {
            return report(true);
        }
        if worker_sink(node).await? != tip {
            return Err(error("selected tip changed during claim group reconciliation"));
        }
    }
    // Inspect every member before sending any. In particular, a pending
    // support transaction with a different witness must stop the first
    // member too. Neither a miss nor an unsupported legacy lookup grants
    // a send: the original review, deadline and reservation still apply.
    let mut live_members = std::collections::HashSet::new();
    if let Some(attempt) = carrier_attempt.as_deref() {
        for expected in &native {
            match node.client.get_mempool_entry(expected.id(), false, false).await {
                Ok(entry) => {
                    check_pending_member(expected, entry)?;
                    live_members.insert(expected.id());
                }
                Err(reason) if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&reason) => {
                    return interrupted_review(attempt.started());
                }
                Err(reason) => pending_lookup_failure(expected.id(), reason)?,
            }
        }
        if !attempt.current(node).await? { return interrupted_review(attempt.started()); }
    }
    let mut pending = Vec::new();
    for tx in native.iter().filter(|tx| public_phase_packet(tx)) {
        if !atomic_group && acceptance_pin != stage.pinned_block
            && selected_carrier_accepted(node, acceptance_pin, std::slice::from_ref(tx), None).await? {
            continue;
        }
        pending.push(tx);
    }
    let phase_review = review_public_phases(node, tip, &pending).await?;
    for (wire, expected) in stage.transactions.into_iter().zip(&native) {
        let id = expected.id();
        // A watcher may be one selected header ahead of its PALW receipt.
        // Reconcile each previously accepted carrier before any repeat send.
        if !atomic_group && acceptance_pin != stage.pinned_block {
            if selected_carrier_accepted(node, acceptance_pin, std::slice::from_ref(expected), None).await? { continue; }
            if worker_sink(node).await? != stage.pinned_block {
                return Err(error("selected tip changed during carrier reconciliation"));
            }
        }
        if exec_group {
            if let Some((carrier, reviewed)) = exec_review
                && lifecycle_inclusion_clock(node, &head, carrier).await? != reviewed
            {
                return Err(carrier_unconfirmed("EXEC inclusion clock changed after budget review; preserve the signed group"));
            }
            let sink = worker_sink(node).await?;
            if sink != stage.pinned_block {
                return Err(error(format!("EXEC parent {} moved to {sink} before carrier {id}; preserve the signed group", stage.pinned_block)));
            }
        }
        if let Some((header, original_tx, reviewed_clock, last_final)) = &original_review {
            // Every carrier, including fee/support carriers, relies on the
            // Original's reviewed candidate. Reconciliation may have taken time.
            let clock = lifecycle_inclusion_clock(node, header, original_tx).await?;
            let sink = worker_sink(node).await?;
            if panel_close.is_some() && sink == header.hash && FinalClockWait::needed(header.daa_score, clock.1, *last_final) {
                return Ok(Submission::WaitFinalClock);
            }
            if await_panel_clock(header.hash, sink, header.blue_score, clock, panel_close) {
                return Ok(Submission::ReviewPanelClock(clock));
            }
            check_original_send_clock(header.hash, *reviewed_clock, sink, clock)?;
        }
        check_saved_producer(node, stage.expected_producer_peer.as_deref(), stage.pinned_block).await?;
        if public_phase_packet(expected) {
            let (header, reviewed) = phase_review.as_ref().ok_or_else(|| error("previous public packet acceptance changed"))?;
            if !pending.iter().any(|tx| std::ptr::eq(*tx, expected)) {
                return Err(error("public packet acceptance changed during reconciliation"));
            }
            let clock = lifecycle_inclusion_clock(node, header, expected).await?;
            check_tb1_fee_clock(header.hash, worker_sink(node).await?, *reviewed, clock)?;
        }
        if let Some((reviewed, header)) = &reviewed_tb1 {
            if header.hash != tip { return Err(error("TB1 fee review used a different selected tip")); }
            let (_, current) = reviewed_tb1_template(node, header, expected).await?;
            if &current != reviewed {
                return Err(error("TB1 candidate changed before submission; review the saved carrier again"));
            }
        }
        // Recheck every member, including support transactions. A partial
        // group must return through selected-carrier reconciliation on retry.
        if let Some((header, marker, reviewed_daa, booked_blue)) = &claim_review {
            let (blue, current_daa) = lifecycle_inclusion_clock(node, header, marker).await?;
            if booked_blue.is_some_and(|expected| expected != blue) {
                return Err(carrier_unconfirmed("reserved Blue changed before send; reconcile the saved group"));
            }
            // The virtual clock can advance without a sink change after template retrieval.
            let dag = worker_dag(node).await?;
            check_claim_send_clock((header.hash, *reviewed_daa), current_daa, (dag.sink, dag.virtual_daa_score))?;
        }
        if let Some(publication) = &exec_publication {
            publication.check(node, &head).await?;
        }
        // Check after the last awaited clock, mempool and peer reads. A
        // reconnect or same-tip republication invalidates even a matching
        // DAA, including between G14, Final and award support members.
        if let Some(attempt) = carrier_attempt.as_deref()
            && !attempt.current(node).await? {
            return interrupted_review(attempt.started());
        }
        if live_members.contains(&id) { continue; }
        // Reconciliation is read-only. Only an actual handoff takes a new
        // lease, including every retry and support member of the same group.
        let writer = node.writer().map_err(|reason| {
            if carrier_attempt.as_deref().is_some_and(|a| a.started()) {
                CliError::new(exit::PAID_SUBMISSION_UNCONFIRMED, reason.msg)
            } else {
                reason
            }
        })?;
        if let Some(attempt) = carrier_attempt.as_deref_mut()
            && let Some(wait) = attempt.before_carrier(node, tip, view.parent)? {
            return Ok(wait);
        }
        match writer.submit(wire).await {
            Ok(actual) if actual == id => (),
            Ok(_) if carrier_attempt.is_some() => return Err(carrier_unconfirmed("Carrier response ID differs; recheck the signed group")),
            Ok(_) => return Err(error("node returned a different carrier ID")),
            Err(reason) => {
                let recovery = carrier_recovery(id, &reason)?;
                if recovery != CarrierRecovery::SelectedOnly {
                    match read_with_transport_retry(|| node.client.get_mempool_entry(id, false, false)).await {
                        Ok(entry) => {
                            check_pending_member(expected, entry)?;
                            continue;
                        }
                        Err(why) if kaspa_wrpc_client::error::rpc_error_is_transient_transport(&why) => (),
                        Err(why) => pending_lookup_failure(id, why)?,
                    }
                }
                // Every iteration is read-only. Only an actual transport
                // interruption may return to the bounded replay policy.
                let mut delays = [250, 500, 1000].into_iter();
                loop {
                    let members = if atomic_group { native.as_slice() } else { std::slice::from_ref(expected) };
                    match selected_carrier_accepted(node, acceptance_pin, members, review_parent).await {
                        Ok(true) if atomic_group => return report(true),
                        Ok(true) => break,
                        Ok(false) => (),
                        Err(e) if recovery != CarrierRecovery::Transport && e.code == exit::PAID_SUBMISSION_UNCONFIRMED => (),
                        Err(e) => return Err(e),
                    }
                    let Some(ms) = delays.next() else {
                        return Err(recovery.unresolved(id, acceptance_pin, &reason));
                    };
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                }
            }
        }
    }
    report(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conditional_close_expires_only_on_the_reviewed_sink() {
        let tip = Hash64::from_bytes([1; 64]);
        let other = Hash64::from_bytes([2; 64]);
        for kind in ["original", "g14"] {
            assert!(!closed_claim_service(kind, tip, other).unwrap());
            assert_eq!(closed_claim_service(kind, tip, tip).unwrap_err().code, exit::PAID_WINDOW_EXPIRED);
        }
    }

    #[test]
    fn signed_original_waits_only_for_its_own_missing_exec_before_deadline() {
        use kaspa_consensus_core::palw_state_v2::CertifiedExecReadError::*;
        let h = Hash64::from_u64_word;
        let (close, tip) = (h(1), h(2));
        for (cause, expected) in [
            (MissingClose { close, tip }, Some("exec-close-not-visible")),
            (MissingCertificate { close, tip }, Some("exec-certificate-not-visible")),
            (MissingCertificate { close: h(3), tip }, None),
            (MissingClose { close, tip: h(3) }, None),
            (CertificateWithoutClose { close, tip }, None),
            (FreezeMismatch { close, tip }, None),
            (InvalidCertificateRow { close, tip }, None),
        ] {
            assert_eq!(detached_original_exec(&cause, close, tip, 9, 10), expected);
            assert_eq!(detached_original_exec(&cause, close, tip, 10, 10), None);
        }
    }

    #[test]
    fn signed_original_revisits_candidate_close_without_reporting_a_send() {
        let tip = Hash64::from_bytes([1; 64]);
        let moved = Hash64::from_bytes([2; 64]);
        let close = Some(100);
        // A later carrier can encounter a different candidate under the same tip.
        assert!(!await_panel_clock(tip, tip, 98, (99, 1), close));
        assert!(await_panel_clock(tip, tip, 98, (100, 2), close));
        assert_eq!(Submission::ReviewPanelClock((100, 2)).require_complete().unwrap_err().code, exit::NOT_READY);
        assert!(!await_panel_clock(tip, tip, 98, (99, 2), close));
        assert!(!await_panel_clock(tip, tip, 99, (100, 2), close));
        assert!(!await_panel_clock(tip, tip, 98, (100, 2), None));
        assert!(!await_panel_clock(tip, moved, 98, (100, 2), close));
        assert_eq!(check_original_send_clock(tip, (99, 1), moved, (100, 1)).unwrap_err().code, exit::GENERIC);
        assert_eq!(check_original_send_clock(tip, (99, 1), tip, (99, 2)).unwrap_err().code,
            exit::PAID_SUBMISSION_UNCONFIRMED);
    }

    #[test]
    fn paused_original_requires_one_valid_producer_consent() {
        use kaspa_consensus_core::{palw_state_v2::PalwChainStateV2, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
        let state = PalwChainStateV2::genesis();
        let review = |group: &[Transaction]| paused_original_producer(group, &state, Hash64::default(), &[0; 64]);
        let carrier = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, b"FOW1PR01".to_vec());
        assert_eq!(review(&[]), Err("missing winner producer consent"));
        assert!(review(std::slice::from_ref(&carrier)).is_err());
        assert!(review(&[carrier.clone(), carrier]).is_err());
    }

    #[test]
    fn claim_send_rechecks_parent_and_candidate_even_after_first_member() {
        let parent = Hash64::from_bytes([1; 64]);
        let other = Hash64::from_bytes([2; 64]);
        let reviewed = (parent, 1553);
        assert!(check_claim_send_clock(reviewed, 1553, reviewed).is_ok());
        for template in [1552, 1554] {
            assert_eq!(check_claim_send_clock(reviewed, template, reviewed).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
        }
        for changed in [(parent, 1554), (parent, 1552), (other, 1553)] {
            assert_eq!(check_claim_send_clock(reviewed, 1553, changed).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
        }
    }

    #[test]
    fn original_send_keeps_reviewed_tip_and_both_candidate_clocks() {
        let tip = Hash64::from_bytes([1; 64]);
        let other = Hash64::from_bytes([2; 64]);
        let clock = (127, 98);
        assert!(check_original_send_clock(tip, clock, tip, clock).is_ok());
        assert_eq!(check_original_send_clock(tip, clock, other, clock).unwrap_err().code, exit::GENERIC);
        for changed in [(128, 98), (127, 99), (126, 98), (127, 97)] {
            assert_eq!(check_original_send_clock(tip, clock, tip, changed).unwrap_err().code,
                exit::PAID_SUBMISSION_UNCONFIRMED);
        }
    }

    #[test]
    fn claim_group_marker_excludes_shared_supporting_and_unrelated_carriers() {
        use kaspa_consensus_core::{palw_state_v2::moe3_award, palw_tb1::{panel_reply_carrier, qf1_work_carrier}};
        assert!(claim_group_marker(&[panel_reply_carrier::TAG.as_slice(), &[1]].concat()));
        assert!(claim_group_marker(qf1_work_carrier::FINAL_TAG));
        assert!(claim_group_marker(moe3_award::TAG));
        for tag in [b"MOE2REF1", b"MOE2REF2", b"G14LOT01", qf1_work_carrier::TAG, b"TB1OTHER"] {
            assert!(!claim_group_marker(tag));
        }
    }

    #[test]
    fn claim_template_retry_is_bounded_and_specific_to_missing_history() {
        use misaka_cli::paid_hex64::claim_template_retry_ms;
        use kaspa_rpc_core::error::RpcError;
        let message = "local native context unavailable; virtual resolution was not completed: own bootstrap selected-chain history is unavailable";
        let history = RpcError::RpcSubsystem(message.into());
        assert_eq!([0, 1, 2, 3].map(|i| claim_template_retry_ms(&history, i)), [Some(50), Some(100), Some(200), None]);
        assert_eq!(claim_template_retry_ms(&RpcError::General(message.into()), 0), None);
        assert_eq!(claim_template_retry_ms(&RpcError::RpcSubsystem(format!("carrier rejected: {message}")), 0), None);
        assert_eq!(claim_template_retry_ms(&RpcError::RpcSubsystem(message.replace(
            "own bootstrap selected-chain history is unavailable", "own native store/context is unreadable")), 0), None);
    }

    #[test]
    fn tb1_fee_review_is_bound_to_tip_and_both_candidate_clocks() {
        let tip = Hash64::from_u64_word(41);
        let reviewed = (3172, 1599);
        assert!(check_tb1_fee_clock(tip, tip, reviewed, reviewed).is_ok());
        for changed in [(3171, 1599), (3173, 1599), (3172, 1600)] {
            assert!(check_tb1_fee_clock(tip, tip, reviewed, changed).is_err());
        }
        assert!(check_tb1_fee_clock(tip, Hash64::from_u64_word(42), reviewed, reviewed).is_err());
    }

    #[test]
    fn committee_funding_rechecks_the_actual_template_before_fee_signature() {
        // These callers already validated the sink. A new blue can have the same DAA.
        assert!(recheck_committee_clock(28713, 28713, |_| panic!("duplicate review")).is_ok());
        assert!(recheck_committee_clock(28713, 28712, |_| panic!("regression")).is_err());
        let review = |daa| if daa < 28714 { Ok(()) } else { Err(error("expired")) };
        assert!(recheck_committee_clock(28711, 28713, review).is_ok());
        for candidate in [28714, 28716] {
            assert_eq!(recheck_committee_clock(28713, candidate, review).unwrap_err().msg, "expired");
        }
    }

    #[test]
    fn committee_signature_requires_the_same_sink_and_template_clock() {
        let pin = Hash64::from_u64_word(1);
        assert!(check_committee_tip(pin, 28713, pin, 28713).is_ok());
        for later in [28712, 28714] {
            assert_ne!(check_committee_tip(pin, 28713, pin, later).unwrap_err().msg, MAD2_CURRENT_SINK);
        }
        assert_eq!(check_committee_tip(pin, 28713, Hash64::from_u64_word(2), 28713).unwrap_err().msg, MAD2_CURRENT_SINK);
    }

    #[test]
    fn committee_retry_is_only_for_a_stale_complete_read_before_fee_signing() {
        for phase in [CommitteeRead::BeforeFeeSignature, CommitteeRead::SignedPacket] {
            for available in [false, true] {
                for same in [false, true] {
                    for complete in [false, true] {
                        let result = check_committee_read(phase, available, same, complete);
                        assert_eq!(result.is_ok(), available && same && complete);
                        let retry = result.is_err_and(|err| err.code == exit::GENERIC && err.msg == MAD2_CURRENT_SINK);
                        assert_eq!(retry, phase == CommitteeRead::BeforeFeeSignature && available && !same && complete);
                    }
                }
            }
        }
    }

    #[test]
    fn missing_joint_ready_stops_the_series_at_either_original_exec_limit() {
        use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound;
        let exec = RecoveryRound {
            vss_and_freeze_blue: [2650, 2700, 2750, 2800, 2850, 2962],
            release_from_daa: 1483,
            deadline_exclusive_daa: 1510,
            freeze_policy: Hash64::default(),
        };
        assert!(check_unready_exec_window(&exec, 2961, 1482, false).is_ok());
        // Same DAA on distinct edges. The header at 2960 may itself carry
        // joint Ready. At 2961 the old contract may still proceed, the new one cannot.
        assert!(check_unready_exec_window(&exec, 2960, 1482, true).is_ok());
        let short = check_unready_exec_window(&exec, 2961, 1482, true).unwrap_err();
        assert_eq!(short.code, exit::GENERIC);
        assert!(short.msg.contains("no registration edge"));
        assert!(check_unready_exec_window(&exec, 2960, 1483, true).is_err());
        for (blue, daa) in [(2962, 1482), (2961, 1483), (2962, 1483), (2963, 1484)] {
            let refusal = check_unready_exec_window(&exec, blue, daa, false).unwrap_err();
            assert_eq!(refusal.code, exit::GENERIC);
            assert_ne!(refusal.code, exit::PAID_WINDOW_EXPIRED);
        }
    }

    #[test]
    fn exec_publication_expiry_uses_the_committed_parent_and_preserves_late_discovery() {
        assert!(!exec_publication_expired(19, 20, false));
        assert!(exec_publication_expired(20, 20, false));
        assert!(!exec_publication_expired(20, 20, true));
        assert!(!exec_publication_expired(25, 20, true));
    }

    #[test]
    fn carrier_recovery_requires_a_unique_selected_acceptance_after_review() {
        use kaspa_rpc_core::{GetVirtualChainFromBlockResponse, RpcAcceptedTransactionIds};
        let [pin, parent, tip, id] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let group = |block, ids| RpcAcceptedTransactionIds { accepting_block_hash: block, accepted_transaction_ids: ids };
        let mut chain = GetVirtualChainFromBlockResponse::new(vec![], vec![parent, tip],
            vec![group(parent, vec![]), group(tip, vec![id])]);
        let check = |path: &GetVirtualChainFromBlockResponse| {
            let mut scan = CarrierScan::new(pin, tip);
            scan.advance(path.clone(), &[id]).map(|()| scan.selected.map(|(p, group)| (p, group.accepting_block_hash)))
        };
        assert_eq!(check(&chain).unwrap(), Some((parent, tip)));
        assert_eq!(CarrierScan::new(pin, parent).advance(chain.clone(), &[id]).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
        chain.accepted_transaction_ids[1].accepted_transaction_ids.clear();
        assert_eq!(check(&chain).unwrap(), None);
        chain.accepted_transaction_ids[1].accepted_transaction_ids = vec![id, id];
        assert!(check(&chain).is_err());
        chain.accepted_transaction_ids[1] = group(parent, vec![id]);
        assert!(check(&chain).is_err());
        chain.accepted_transaction_ids[1] = group(tip, vec![id]);
        chain.removed_chain_block_hashes.push(pin);
        assert!(check(&chain).is_err());
    }

    fn carrier_page(block: Hash64, ids: &[Hash64]) -> kaspa_rpc_core::GetVirtualChainFromBlockResponse {
        kaspa_rpc_core::GetVirtualChainFromBlockResponse::new(vec![], vec![block], vec![kaspa_rpc_core::RpcAcceptedTransactionIds {
            accepting_block_hash: block, accepted_transaction_ids: ids.to_vec(),
        }])
    }

    #[test]
    fn g14_and_final_restart_scans_the_replacement_child_of_the_reviewed_parent() {
        use kaspa_consensus_core::{header::Header, pow_layer0::POW_ALGO_ID_PALW_EXEC_V3};
        use kaspa_rpc_core::{RpcBlock, RpcBlockVerboseData};
        let [parent, root, other, a, b] = [1, 2, 3, 4, 5].map(Hash64::from_u64_word);
        let block = |parent, root, selected| {
            let mut header = Header::from_precomputed_hash(Hash64::default(), vec![parent]);
            header.pow_algo_id = POW_ALGO_ID_PALW_EXEC_V3;
            header.palw_state_root = root;
            header.nonce = if selected { 1 } else { 0 };
            header.finalize();
            let verbose = RpcBlockVerboseData {
                hash: header.hash, selected_parent_hash: parent, is_chain_block: selected,
                blue_score: 0, difficulty: 1.0, transaction_ids: vec![], is_header_only: false,
                children_hashes: vec![], merge_set_blues_hashes: vec![], merge_set_reds_hashes: vec![],
                palw_merge_view: None, block_kind: String::new(), lane_class: String::new(), exec: None,
            };
            RpcBlock { header: header.into(), transactions: vec![], verbose_data: Some(verbose), evm_payload: vec![] }
        };
        let old = block(parent, root, false);
        let sibling = block(parent, root, true);
        let pin = old.header.hash;
        let child = sibling.header.hash;
        let check = |old: RpcBlock, new: RpcBlock, removed: Vec<Hash64>, ids: &[Hash64]| {
            let mut scan = CarrierScan::new(pin, new.header.hash);
            let mut page = carrier_page(new.header.hash, ids);
            page.removed_chain_block_hashes = removed;
            replace_review_child(&mut scan, &mut page, parent, old, new)?;
            scan.advance(page, &[a, b])?;
            Ok::<_, CliError>(scan.selected.map(|(p, group)| (p, group.accepting_block_hash, group.accepted_transaction_ids)))
        };
        for ids in [vec![], vec![a], vec![a, b]] {
            // Keep a partial spend visible for the ordinary complete-group rejection.
            let matched = check(old.clone(), sibling.clone(), vec![pin], &ids).unwrap();
            assert_eq!(matched, (!ids.is_empty()).then_some((parent, child, ids)));
        }
        assert!(check(old.clone(), sibling.clone(), vec![pin], &[a, a]).is_err());
        assert!(check(old.clone(), sibling.clone(), vec![pin, parent], &[]).is_err());
        assert!(check(old.clone(), block(other, root, true), vec![pin], &[]).is_err());
        assert!(check(old.clone(), block(parent, other, true), vec![pin], &[]).is_err());
        let mut stale = sibling.clone();
        stale.verbose_data.as_mut().unwrap().is_chain_block = false;
        assert!(check(old.clone(), stale, vec![pin], &[]).is_err());
        let mut forged = old;
        forged.header.nonce += 2;
        assert!(check(forged, sibling, vec![pin], &[]).is_err());
    }

    #[test]
    fn carrier_recovery_keeps_the_matching_parent_across_pages() {
        let [pin, middle, tip, id] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        for (first, last, matched) in [
            (vec![id], vec![], Some((pin, middle))),
            (vec![], vec![id], Some((middle, tip))),
            (vec![], vec![], None),
        ] {
            let mut scan = CarrierScan::new(pin, tip);
            scan.advance(carrier_page(middle, &first), &[id]).unwrap();
            assert_eq!(scan.cursor, middle);
            scan.advance(carrier_page(tip, &last), &[id]).unwrap();
            assert_eq!(scan.cursor, tip);
            assert_eq!(scan.selected.map(|(p, g)| (p, g.accepting_block_hash)), matched);
        }
    }

    #[test]
    fn carrier_recovery_rejects_cross_page_conflicts_and_gaps_even_after_a_match() {
        let [pin, middle, tip, id, sibling] = [1, 2, 3, 4, 5].map(Hash64::from_u64_word);
        let mut removed = carrier_page(tip, &[]);
        removed.removed_chain_block_hashes.push(middle);
        let mut incomplete = carrier_page(tip, &[]);
        incomplete.accepted_transaction_ids.clear();
        for page in [removed, incomplete, carrier_page(pin, &[]), carrier_page(middle, &[]),
                     carrier_page(tip, &[id]), carrier_page(tip, &[sibling])] {
            let mut scan = CarrierScan::new(pin, tip);
            scan.advance(carrier_page(middle, &[id]), &[id, sibling]).unwrap();
            assert!(scan.advance(page, &[id, sibling]).is_err());
        }
    }

    #[test]
    fn carrier_recovery_stops_on_stalled_or_exhausted_pages() {
        let [pin, tip, id] = [1, 2, 3].map(Hash64::from_u64_word);
        let empty = kaspa_rpc_core::GetVirtualChainFromBlockResponse::new(vec![], vec![], vec![]);
        CarrierScan::new(pin, pin).advance(empty.clone(), &[id]).unwrap();
        let mut scan = CarrierScan::new(pin, tip);
        assert_eq!(scan.advance(empty, &[id]).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
        for page in 1..MAX_CARRIER_PAGES {
            scan.advance(carrier_page(Hash64::from_u64_word(10 + page as u64), &[]), &[id]).unwrap();
        }
        assert_eq!(scan.advance(carrier_page(id, &[id]), &[id]).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
    }

    #[test]
    fn carrier_recovery_checks_signatures_and_mass_even_when_id_matches() {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
        let signed = |byte| Transaction::new(0, vec![TransactionInput::new(Default::default(), vec![byte], 0, 1)],
            vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![7]);
        let expected = signed(1);
        assert!(signed_carrier_in_source(&[signed(1)], &expected).unwrap());
        assert!(!signed_carrier_in_source(&[], &expected).unwrap());
        assert_eq!(expected.id(), signed(2).id());
        assert!(signed_carrier_in_source(&[signed(2)], &expected).is_err());
        let changed = signed(1);
        changed.set_mass(1);
        assert_eq!(expected.id(), changed.id());
        assert!(signed_carrier_in_source(&[changed], &expected).is_err());
    }

    #[test]
    fn publication_loss_before_debit_waits_but_partial_dispatch_requires_reconciliation() {
        assert_eq!(interrupted_review(false).unwrap(), Submission::DispatchWait(Some(std::time::Duration::from_millis(500))));
        assert_eq!(interrupted_review(true).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
    }

    #[test]
    fn carrier_recovery_is_typed_and_never_promotes_a_legacy_refusal_to_transport() {
        use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let id = Hash64::from_u64_word(12);
        let other = Hash64::from_u64_word(13);
        let local_timeout = crate::wallet::writer::unresolved_submission();
        assert_eq!(carrier_recovery(id, &local_timeout).unwrap(), CarrierRecovery::Observe);
        for text in ["was already accepted by the consensus", "timeout", "halted", ""] {
            for refusal in [RpcError::RpcSubsystem(text.into()), RpcError::RejectedTransaction(id, text.into())] {
                let mode = carrier_recovery(id, &refusal).unwrap();
                assert_eq!(mode, CarrierRecovery::Observe);
                assert_eq!(mode.unresolved(id, other, &refusal).code, exit::NOT_READY);
            }
            assert!(carrier_recovery(id, &RpcError::RejectedTransaction(other, text.into())).is_err());
            let typed = |code| RpcError::Diagnostic(Box::new(RpcDiagnostic::new(code, RetryClass::Never, text.into())));
            let consumed = typed(DiagnosticCode::AlreadyConsumed);
            let mode = carrier_recovery(id, &consumed).unwrap();
            assert_eq!(mode, CarrierRecovery::SelectedOnly);
            assert_eq!(mode.unresolved(id, other, &consumed).diagnostic.unwrap().code, DiagnosticCode::AlreadyConsumed);
            for code in [DiagnosticCode::Halted, DiagnosticCode::Conflict, DiagnosticCode::Corrupt, DiagnosticCode::OutsideWindow] {
                assert_eq!(carrier_recovery(id, &typed(code)).unwrap_err().diagnostic.unwrap().code, code);
            }
        }
        let timeout = RpcError::ClientRequestTimeout;
        assert_eq!(carrier_recovery(id, &timeout).unwrap().unresolved(id, other, &timeout).code, exit::PAID_SUBMISSION_UNCONFIRMED);
    }

    #[test]
    fn typed_mempool_fault_preserves_the_cause_and_stops_the_group() {
        use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let id = Hash64::from_u64_word(12);
        assert!(pending_lookup_failure(id, RpcError::TransactionNotFound(id)).is_ok());
        assert!(pending_lookup_failure(id, RpcError::TransactionNotFound(Hash64::from_u64_word(13))).is_err());
        assert!(pending_lookup_failure(id, RpcError::NotImplemented).is_ok());
        for code in [DiagnosticCode::Halted, DiagnosticCode::Corrupt, DiagnosticCode::NativeUnavailable, DiagnosticCode::Conflict] {
            let detail = RpcDiagnostic::new(code, RetryClass::AfterRecovery, "read paused".into());
            let failure = pending_lookup_failure(id, RpcError::Diagnostic(Box::new(detail))).unwrap_err();
            assert_eq!(failure.diagnostic.unwrap().code, code);
        }
    }

    #[test]
    fn pending_carrier_suppresses_only_an_identical_member_and_never_proves_selection() {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
        let member = |byte, payload| Transaction::new(0,
            vec![TransactionInput::new(Default::default(), vec![byte], 0, 1)],
            vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![payload]);
        let first = member(1, 7);
        let entry = |tx: &Transaction| kaspa_rpc_core::RpcMempoolEntry::new(0, kaspa_rpc_core::RpcTransaction::from(tx), false);
        check_pending_member(&first, entry(&member(1, 7))).unwrap();
        let mass = member(1, 7);
        mass.set_mass(2);
        for different in [mass, member(2, 7), member(1, 8)] {
            assert!(check_pending_member(&first, entry(&different)).is_err());
        }
        let group = [first, member(2, 8)];
        assert!(check_claim_group_acceptance(&group, &[group[0].id()], 2, true).is_err());
    }

    #[test]
    fn claim_group_acceptance_requires_one_authenticated_source_and_one_accepted_set() {
        use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
        let tx = |marker| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![marker]);
        let group = [tx(1), tx(2), tx(3)];
        let ids = group.each_ref().map(Transaction::id);
        assert_eq!(submission_report(&group, false), Some(json!({"transactionIds":ids})));
        assert_eq!(submission_report(&group, true), None);
        let members = |body: &[Transaction]| signed_members_in_source(body, &group).unwrap();
        let complete = members(&[tx(3), tx(4), tx(1), tx(2)]);
        assert!(check_claim_group_acceptance(&group, &ids, complete, true).is_ok());
        assert!(check_claim_group_acceptance(&group[..2], &ids[..2], 2, true).is_ok());
        for partial in [&ids[..1], &ids[1..], &ids[..2]] {
            assert!(check_claim_group_acceptance(&group, partial, complete, true).is_err());
        }
        let split = members(&group[..1]).max(members(&group[1..]));
        assert!(check_claim_group_acceptance(&group, &ids, split, true).is_err());
        assert_eq!(check_claim_group_acceptance(&group, &ids[..1], split, false).unwrap_err().code, exit::PAID_SUBMISSION_UNCONFIRMED);
        assert!(check_claim_group_acceptance(&group, &[ids[0], ids[1], ids[2], ids[2]], complete, true).is_err());
        assert!(signed_members_in_source(&[tx(1), tx(1)], &group).is_err());
        let changed = tx(3);
        changed.set_mass(1);
        assert!(signed_members_in_source(&[tx(1), tx(2), changed], &group).is_err());
    }

    #[test]
    fn original_supplier_acceptance_never_authorizes_filling_in_missing_members() {
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
            palw_tb1::qf1_original_carrier, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
        let h = Hash64::from_u64_word;
        let reference = Moe2AwardReference { claim:h(1), close:h(2), slot:3, reservation:h(4), attempt:[5;32] };
        let tx = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let group = [tx(qf1_original_carrier::TAG.to_vec()), tx(reference.encode().to_vec()), tx(vec![3]), tx(vec![4])];
        let ids = group.each_ref().map(Transaction::id);
        for n in [3, 4] {
            let expected = &group[..n];
            assert!(check_claim_group_acceptance(expected, &ids[..n], n, true).is_ok());
            for missing in 0..n {
                let mut partial = ids[..n].to_vec();
                partial.remove(missing);
                assert!(check_claim_group_acceptance(expected, &partial, n, true).is_err());
            }
            assert!(check_claim_group_acceptance(expected, &ids[..n], n-1, true).is_err());
            assert!(check_claim_group_acceptance(expected, &ids[..n], n, false).is_err());
        }
        let unrelated = [tx(vec![1]), tx(vec![2]), tx(vec![3]), tx(vec![4])];
        assert!(check_claim_group_acceptance(&unrelated, &unrelated.each_ref().map(Transaction::id), 4, true).is_err());
    }

    #[test]
    fn selected_original_requires_every_distinct_signed_carrier() {
        use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
        let tx = |marker| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![marker]);
        let block = [tx(3), tx(2), tx(1)];
        assert!(contains_signed_group(&block, &[tx(1), tx(3)]));
        assert!(!contains_signed_group(&block, &[tx(1), tx(4)]));
        assert!(!contains_signed_group(&block, &[tx(1), tx(1)]));
        assert!(!contains_signed_group(&block, &[]));
    }

    #[test]
    fn retained_batches_and_ranges_are_requoted_separately_from_supplied_openings() {
        use kaspa_consensus_core::palw_tb1::{panel_material::PUBLIC_END_REQUEST_TAG, qf1_terminal_carrier::{PARAMETER_TAG, TAG}};
        let mut request = [PUBLIC_END_REQUEST_TAG.as_slice(), &[0; 64]].concat();
        assert_eq!(court_filing_kind(&request), None);
        for (mode, expected) in [
            (1, None), (2, None), (0x80, None), (0x82, Some(CourtFilingKind::RetainedOpening)),
            (0x83, Some(CourtFilingKind::SuppliedOpening)), (0x84, Some(CourtFilingKind::RetainedOpening)),
        ] {
            request.push(mode);
            assert_eq!(court_filing_kind(&request), expected);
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
        assert_eq!(stage.model_admission, None);
        assert_eq!(serde_json::to_value(&stage).unwrap(), legacy);
        stage.common_panel_close = Some(hash(4));
        let restored: SignedStage = serde_json::from_value(serde_json::to_value(stage).unwrap()).unwrap();
        assert_eq!(restored.common_panel_close, Some(hash(4)));
    }


    #[test]
    fn review_rejects_duplicate_models_and_ambiguous_disclosures_before_io() {
        let h = Hash64::from_u64_word;
        let file = Some(Path::new("disclosure.bin"));
        assert!(check_review_request(&[], None).is_err());
        assert!(check_review_request(&[h(1), h(2), h(1)], None).is_err());
        assert!(check_review_request(&[h(1), h(2)], file).is_err());
        assert!(check_review_request(&[h(1)], file).is_ok());
        assert!(check_review_request(&[h(1), h(2)], None).is_ok());
    }

    #[test]
    fn canonical_model_packet_metadata_roundtrips_without_changing_legacy_bytes() {
        use kaspa_consensus_core::palw_canonical_ccu_v1::admission::ModelAdmissionPacketTermsV1;
        let h = Hash64::from_u64_word;
        let legacy = json!({"genesis":h(1),"pinned_block":h(2),"source_parent":h(3),"transactions":[]});
        let mut stage: SignedStage = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(&stage).unwrap(), legacy);
        let terms = ModelAdmissionPacketTermsV1 { version: 1, profile: h(4), commitment: h(5) };
        stage.model_admission = Some(terms);
        let mut encoded = serde_json::to_value(&stage).unwrap();
        assert_eq!(serde_json::from_value::<SignedStage>(encoded.clone()).unwrap().model_admission, Some(terms));
        encoded["model_admission"]["uncheckedCarrier"] = json!(true);
        assert!(serde_json::from_value::<SignedStage>(encoded).is_err());
    }

    #[test]
    fn fresh_tir_stage_requires_dedicated_carriers_and_a_reviewed_marker() {
        use kaspa_consensus_core::{config::params::TESTNET_PARAMS, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            palw_tb1::mad2_admission::{PROPOSAL_TAG, registration::{CANDIDATE_TAG, HEX64_TAG}}};
        let h = Hash64::from_u64_word;
        let legacy = json!({"genesis":h(1),"pinned_block":h(2),"source_parent":h(3),"transactions":[]});
        let mut stage: SignedStage = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(stage.fresh_commitment, None);
        assert_eq!(serde_json::to_value(&stage).unwrap(), legacy);
        stage.fresh_commitment = Some(h(4));
        let encoded = serde_json::to_value(&stage).unwrap();
        assert_eq!(encoded["fresh_commitment"], json!(h(4)));
        assert_eq!(serde_json::from_value::<SignedStage>(encoded).unwrap().fresh_commitment, Some(h(4)));

        let tx = |tag: &[u8]| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, tag.to_vec());
        let params = TESTNET_PARAMS;
        let registered = [tx(PROPOSAL_TAG), tx(HEX64_TAG)];
        assert!(check_fresh_group(&params, &registered, None, None, false).is_ok());
        assert!(check_fresh_group(&params, &registered, Some(h(4)), Some(1), false).is_err());
        let group = [tx(PROPOSAL_TAG), tx(CANDIDATE_TAG)];
        assert!(check_fresh_group(&params, &group, None, Some(1), false).is_err());
        assert!(check_fresh_group(&params, &group, Some(h(4)), Some(1), true).is_err());
        assert!(check_fresh_group(&params, &group[1..], Some(h(4)), Some(1), false).is_err());
        group[1].set_mass(kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS + 1);
        assert!(check_work_group_mass(&params, &group).is_err());
    }

    #[test]
    fn canonical_model_group_mass_is_checked_before_saving() {
        use kaspa_consensus_core::{config::params::TESTNET_PARAMS, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            palw_canonical_ccu_v1::admission::TAG};
        let params = TESTNET_PARAMS;
        use kaspa_consensus_core::palw_tb1::mad2_authority;
        for tag in [TAG.as_slice(), mad2_authority::TAG.as_slice(), mad2_authority::BOND_CONSENT_TAG.as_slice()] {
            let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, tag.to_vec());
            tx.set_mass(kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS + 1);
            assert!(check_work_group_mass(&params, &[tx]).is_err());
        }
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
    fn funded_reference_group_fits_each_native_block_axis_before_saving() {
        use kaspa_consensus_core::{config::params::TESTNET_PARAMS, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
        let params = TESTNET_PARAMS;
        let reference = Moe2AwardReference { claim: Hash64::default(), attempt: [0; 32], close: Hash64::default(),
            slot: 1, reservation: Hash64::default() };
        let make = |bytes| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes);
        let group = [make(reference.encode().to_vec()), make(b"TB1MREP1".to_vec())];
        let standard = kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS;
        group[0].set_mass(standard + 1);
        assert!(check_work_group_mass(&params, &group).is_err());
        group[0].set_mass(standard);
        group[1].set_mass(params.max_block_mass - standard);
        assert!(check_work_group_mass(&params, &group).is_ok());
        group[1].set_mass(params.max_block_mass - standard + 1);
        assert!(check_work_group_mass(&params, &group).is_err());
        let close = make(kaspa_consensus_core::palw_tb1::exec_close_carrier::EXEC_CLOSE_CARRIER_TAG.to_vec());
        close.set_mass(standard);
        assert!(check_work_group_mass(&params, &[close, group[1].clone()]).is_err());
        let packet = json!({"point":Hash64::default(),"transactions":group.iter().map(RpcTransaction::from).collect::<Vec<_>>()});
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("too-large.json");
        assert!(save(&path, Hash64::default(), &params, &packet).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn a_losing_attempt_does_not_create_a_submission_packet() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stage.json");
        let id = Hash64::default();
        let miss = json!({"point":id,"result":{"outcome":"ticket_misses_target","transactions":[]}});
        assert!(save(&path, id, &kaspa_consensus_core::config::params::TESTNET_PARAMS, &miss).is_ok());
        assert!(!path.exists());
        assert!(save(&path, id, &kaspa_consensus_core::config::params::TESTNET_PARAMS, &json!({"point":id,"transactions":[]})).is_err());
        std::fs::write(&path, b"previous packet").unwrap();
        assert!(save(&path, id, &kaspa_consensus_core::config::params::TESTNET_PARAMS, &miss).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"previous packet");
    }
}
