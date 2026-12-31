//! Unsigned calculation under an explicit proposed common meter.
//! The selected ledger authenticates the existing model and decoder; this
//! command cannot adopt the meter or issue a new model-work authority.
use crate::{
    CliError, CliResult, exit,
    node::Ctx,
    palw_user::{emit, text},
    wallet,
};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_canonical_ccu_v1::{
        CanonicalJobGeometryV1, CanonicalMeterPolicyV1, CanonicalWorkVectorV1, CheckedTirMeterV1, ModelWorkProfileV1, VERSION,
    },
    palw_state_v2::PalwChainStateV2,
    palw_tb1::mad2_admission::registration,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

fn fail(why: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, why.to_string())
}

/// The existing public candidate document also contains descriptive metadata.
/// Every field used as an identity or decoder input is authenticated below.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    network: String,
    class_id: Hash64,
    inventory_root: Hash64,
    tokenizer_id: Hash64,
    descriptor: Hash64,
    program_disclosure_hex: String,
}

fn check_definition(
    candidate: &Candidate,
    network: &str,
    model: Hash64,
    artifact: Hash64,
    descriptor: Hash64,
    tokenizer: Hash64,
) -> CliResult {
    if candidate.network != network
        || candidate.class_id != model
        || candidate.inventory_root != artifact
        || candidate.descriptor != descriptor
        || candidate.tokenizer_id != tokenizer
        || [model, artifact, descriptor, tokenizer].contains(&Hash64::default())
    {
        return Err(fail("candidate differs from the selected model, artifact, descriptor or tokenizer"));
    }
    Ok(())
}

fn check_geometry(
    reference: CanonicalJobGeometryV1,
    maximum: CanonicalJobGeometryV1,
    decoder_positions: u32,
    decoder_generated: u32,
) -> CliResult {
    reference.positions().map_err(fail)?;
    if maximum.positions().map_err(fail)? > decoder_positions
        || maximum.generated_tokens > decoder_generated
        || maximum.input_tokens < reference.input_tokens
        || maximum.generated_tokens < reference.generated_tokens
    {
        return Err(fail("proposed maximum does not cover the reference or exceeds the authenticated decoder"));
    }
    Ok(())
}

fn vector(work: &CanonicalWorkVectorV1) -> Value {
    serde_json::json!({
        "arithmetic": work.arithmetic.map(|n| n.to_string()),
        "weightTrafficBytes": work.weight_traffic_bytes.to_string(),
        "kvReadBytes": work.kv_read_bytes.to_string(),
        "kvWriteBytes": work.kv_write_bytes.to_string(),
    })
}

/// The input state is supplied only by the ordinary checked carriage reader.
/// No active-profile test is bypassed: a proposed ModelWorkProfileV1 here is a
/// checked arithmetic value, never a ModelWorkAdmission or native issuer.
fn quote_from_state(
    params: &Params,
    state: &PalwChainStateV2,
    candidate: &Candidate,
    policy: CanonicalMeterPolicyV1,
    maximum: CanonicalJobGeometryV1,
) -> Result<Value, CliError> {
    policy.validate().map_err(fail)?;
    let point = state.last_point().ok_or_else(|| fail("authenticated model state has no exact point"))?;
    let cut = params.palw_current_protocol_cut();
    let (decision_block, decision) = state
        .effective_admission_receipt_at_cut(candidate.class_id, point.daa_score, cut)
        .ok_or_else(|| fail("model has no effective native MAD2 decision at the authenticated state"))?;
    if !decision.yes
        || state.common_admission_conflict(decision.anchor).is_some()
        || !state.model_mining_authorized_at_cut(candidate.class_id, point.daa_score, cut)
    {
        return Err(fail("model lacks a current unconflicted YES and ordinary mining authorization"));
    }
    let proposal = decision.proposal;
    let record = state.tir_class_v1(&proposal.model).ok_or_else(|| fail("selected model has no retained TIR"))?;
    check_definition(
        candidate,
        &params.net.to_string(),
        proposal.model,
        proposal.artifact_root,
        proposal.descriptor,
        record.tokenizer_id,
    )?;
    record.check_program_v1().map_err(fail)?;
    let encoded = &candidate.program_disclosure_hex;
    if encoded.is_empty()
        || !encoded.len().is_multiple_of(2)
        || encoded.len() / 2 > kaspa_consensus_core::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES
    {
        return Err(fail("invalid bounded registered HEX64 disclosure"));
    }
    let mut wire = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded.as_bytes(), &mut wire).map_err(fail)?;
    let decoder = registration::open_registered_hex64(&proposal, state, &wire, params, point.daa_score)
        .ok_or_else(|| fail("candidate decoder does not open the actual selected MAD2 registration"))?;
    check_geometry(policy.reference, maximum, decoder.max_positions, decoder.spec.max_new_tokens)?;
    let meter = CheckedTirMeterV1::compile(record.program.as_ref(), policy).map_err(fail)?;
    let reference_work = meter.work(policy.reference).map_err(fail)?;
    let maximum_work = meter.work(maximum).map_err(fail)?;
    let proposed = ModelWorkProfileV1 {
        version: VERSION,
        network: palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)),
        model: proposal.model,
        artifact: proposal.artifact_root,
        tokenizer: record.tokenizer_id,
        descriptor: proposal.descriptor,
        kernel_contract: proposal.kernel_contract,
        graph: kaspa_consensus_core::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(record.program.as_ref()),
        meter: policy.id(),
        reference_job: policy.reference_job_id(),
        maximum,
        w_ref: reference_work.ccu().map_err(fail)?,
        w_max: maximum_work.ccu().map_err(fail)?,
        work_unit: policy.work_unit,
        target_rule: kaspa_consensus_core::palw_minimal_economics_v1::target_rule_id(),
        reward_rule: kaspa_consensus_core::palw_minimal_economics_v1::reward_rule_id(),
    };
    proposed.validate(&policy).map_err(fail)?;
    let logical_nodes = meter.occurrences().iter().try_fold(0u64, |sum, (block, _)| {
        sum.checked_add(meter.program().blocks[usize::from(*block)].nodes.len() as u64)
            .ok_or_else(|| fail("canonical logical node inventory overflows"))
    })?;
    let live_nodes = meter.occurrences().iter().enumerate().try_fold(0u64, |sum, (occurrence, (block, _))| {
        let count = meter.program().blocks[usize::from(*block)]
            .nodes
            .iter()
            .enumerate()
            .filter(|(node, _)| meter.live_node(occurrence, *node))
            .count() as u64;
        sum.checked_add(count).ok_or_else(|| fail("canonical live node inventory overflows"))
    })?;
    let configured_profile = params.palw_fast_final600_at(point.daa_score);
    let configured_meter = configured_profile.and_then(|profile| profile.meter.map(|m| m.id()));
    let policy_bytes = borsh::to_vec(&policy).map_err(fail)?;
    // Keep each JSON value expansion small while preserving the flat report schema.
    let fields = [
        ("version".to_owned(), serde_json::json!(1)),
        ("policySource".to_owned(), serde_json::json!("proposed")),
        ("nativeAdmissionConfirmed".to_owned(), serde_json::json!(false)),
        ("network".to_owned(), serde_json::json!(proposed.network)),
        ("genesis".to_owned(), serde_json::json!(params.genesis.hash)),
        ("consensusParamsId".to_owned(), serde_json::json!(params.consensus_params_id())),
        ("consensusScheduleId".to_owned(), serde_json::json!(params.consensus_schedule_id())),
        (
            "authenticatedStatePoint".to_owned(),
            serde_json::json!({"block": point.block, "daaScore": point.daa_score, "blueScore": point.blue_score}),
        ),
        (
            "existingModelDecision".to_owned(),
            serde_json::json!({"block": decision_block, "opening": decision.anchor, "generation": proposal.generation,
            "proposalId": proposal.proposal_id, "registrationRef": proposal.registration_ref, "yes": true}),
        ),
        ("model".to_owned(), serde_json::json!(proposed.model)),
        ("artifact".to_owned(), serde_json::json!(proposed.artifact)),
        ("tokenizer".to_owned(), serde_json::json!(proposed.tokenizer)),
        ("descriptor".to_owned(), serde_json::json!(proposed.descriptor)),
        ("kernelContract".to_owned(), serde_json::json!(proposed.kernel_contract)),
        ("graph".to_owned(), serde_json::json!(proposed.graph)),
        ("meterId".to_owned(), serde_json::json!(policy.id())),
        ("canonicalMeterHex".to_owned(), serde_json::json!(faster_hex::hex_string(&policy_bytes))),
        ("referenceJobId".to_owned(), serde_json::json!(policy.reference_job_id())),
        ("referenceContract".to_owned(), serde_json::json!(policy.reference_contract)),
        ("referenceGeometry".to_owned(), serde_json::json!(policy.reference)),
        ("maximumGeometry".to_owned(), serde_json::json!(maximum)),
        ("proposedModelWorkProfileId".to_owned(), serde_json::json!(proposed.id())),
        ("wRef".to_owned(), serde_json::json!(proposed.w_ref.to_string())),
        ("wMax".to_owned(), serde_json::json!(proposed.w_max.to_string())),
        ("workUnit".to_owned(), serde_json::json!(policy.work_unit.to_string())),
        ("referenceWork".to_owned(), serde_json::json!(vector(&reference_work))),
        ("maximumWork".to_owned(), serde_json::json!(vector(&maximum_work))),
        ("targetRule".to_owned(), serde_json::json!(proposed.target_rule)),
        ("rewardRule".to_owned(), serde_json::json!(proposed.reward_rule)),
        ("configuredActiveProfile".to_owned(), serde_json::json!(configured_profile.map(|profile| profile.id()))),
        ("configuredActiveMeter".to_owned(), serde_json::json!(configured_meter)),
        ("matchesConfiguredActiveMeter".to_owned(), serde_json::json!(configured_meter.map(|id| id == policy.id()))),
        (
            "decoderEnvelope".to_owned(),
            serde_json::json!({"frameTokens": decoder.frame_tokens, "maxPositions": decoder.max_positions,
            "maxNewTokens": decoder.spec.max_new_tokens}),
        ),
        (
            "meterResources".to_owned(),
            serde_json::json!({"canonicalProgramBytes": record.program.len(), "occurrences": meter.occurrences().len(),
            "logicalNodes": logical_nodes, "liveLogicalNodes": live_nodes,
            "referencePositions": policy.reference.positions().map_err(fail)?,
            "maximumPositions": maximum.positions().map_err(fail)?,
            "maxProgramBytes": policy.max_program_bytes, "maxLogicalNodes": policy.max_logical_nodes,
            "maxPositions": policy.max_positions, "maxRouteFacts": policy.max_route_facts,
            "maxRouteValues": policy.max_route_values, "maxFactsBytes": policy.max_facts_bytes,
            "maxCcu": policy.max_ccu.to_string()}),
        ),
        (
            "resourceScope".to_owned(),
            serde_json::json!("Checked meter graph and geometry; Court/stock/currency reservations are not quoted."),
        ),
    ];
    Ok(Value::Object(serde_json::Map::from_iter(fields)))
}

pub(crate) async fn run(
    ctx: &Ctx,
    review: crate::paid_submission::ReviewedBlock,
    candidate_path: &Path,
    meter_path: &Path,
    maximum_input_tokens: u32,
    maximum_generated_tokens: u32,
    json: bool,
) -> CliResult {
    let candidate_raw = crate::natural_target::read_bounded(candidate_path, 1 << 20)?;
    let policy_raw = crate::natural_target::read_bounded(meter_path, 64 << 10)?;
    let candidate: Candidate = serde_json::from_slice(&candidate_raw).map_err(fail)?;
    let policy: CanonicalMeterPolicyV1 = serde_json::from_slice(&policy_raw).map_err(fail)?;
    policy.validate().map_err(fail)?;
    let maximum = CanonicalJobGeometryV1 { input_tokens: maximum_input_tokens, generated_tokens: maximum_generated_tokens };
    maximum.positions().map_err(fail)?;
    let node = wallet::connect(ctx).await?;
    let pinned = review.resolve_at(&node).await?;
    if pinned == Hash64::default() {
        return Err(fail("nonzero pinned selected header is required"));
    }
    let result = async {
        let before = node.client.get_block_dag_info().await.map_err(fail)?;
        if before.sink != pinned { return Err(fail("meter quote requires the pinned current selected sink")); }
        let server = node.client.get_server_info().await.map_err(fail)?;
        // This is deliberately the read-only checked reader. A paused clock is
        // reported below; no signing path's synchronized/readiness gate changes.
        let (view, header) = crate::paid_submission::selected_carriage(&node, pinned).await?;
        let point = view.state.last_point().ok_or_else(|| fail("carriage has no authenticated model point"))?;
        if point.block != view.parent || point.daa_score != view.parent_daa {
            return Err(fail("carriage point differs from its authenticated parent"));
        }
        let mut report = quote_from_state(&node.params, &view.state, &candidate, policy, maximum)?;
        if node.client.get_block_dag_info().await.map_err(fail)?.sink != before.sink {
            return Err(fail("selected sink changed during meter quote; pin and quote again"));
        }
        report["committingHeader"] = serde_json::json!({"block": pinned, "daaScore": header.daa_score,
            "blueScore": header.blue_score, "committedRoot": view.committed_root});
        report["authenticatedParentStateRoot"] = view.state_root.to_string().into();
        report["nodeSyncedAtRead"] = server.is_synced.into();
        report["candidateInputSha256"] = faster_hex::hex_string(&Sha256::digest(&candidate_raw)).into();
        report["meterInputSha256"] = faster_hex::hex_string(&Sha256::digest(&policy_raw)).into();
        emit(ctx, json, report, |d| format!(
            "Authenticated model state: {}\nParent state root: {}\nProposed meter: {}\nReference CCU: {}\nMaximum CCU: {}\nModel-work profile (proposed): {}\nUnsigned arithmetic quote; native model admission is not confirmed.\n",
            text(&d["authenticatedStatePoint"]["block"]), text(&d["authenticatedParentStateRoot"]),
            text(&d["meterId"]), text(&d["wRef"]), text(&d["wMax"]), text(&d["proposedModelWorkProfileId"])));
        Ok(())
    }.await;
    let _ = node.client.disconnect().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposed_envelope_cannot_exceed_decoder_or_omit_reference() {
        let reference = CanonicalJobGeometryV1 { input_tokens: 97, generated_tokens: 2 };
        assert!(check_geometry(reference, reference, 98, 2).is_ok());
        assert!(check_geometry(reference, CanonicalJobGeometryV1 { input_tokens: 96, generated_tokens: 2 }, 98, 2).is_err());
        assert!(check_geometry(reference, reference, 97, 2).is_err());
        assert!(check_geometry(reference, reference, 98, 1).is_err());
        assert!(check_geometry(reference, CanonicalJobGeometryV1 { input_tokens: 0, generated_tokens: 2 }, 98, 2).is_err());
    }

    #[test]
    fn candidate_identity_cannot_substitute_a_local_model_or_decoder() {
        let h = Hash64::from_u64_word;
        let candidate = Candidate {
            network: "devnet-1".into(),
            class_id: h(1),
            inventory_root: h(2),
            tokenizer_id: h(3),
            descriptor: h(4),
            program_disclosure_hex: "00".into(),
        };
        assert!(check_definition(&candidate, "devnet-1", h(1), h(2), h(4), h(3)).is_ok());
        assert!(check_definition(&candidate, "testnet-12", h(1), h(2), h(4), h(3)).is_err());
        assert!(check_definition(&candidate, "devnet-1", h(9), h(2), h(4), h(3)).is_err());
        assert!(check_definition(&candidate, "devnet-1", h(1), h(9), h(4), h(3)).is_err());
        assert!(check_definition(&candidate, "devnet-1", h(1), h(2), h(9), h(3)).is_err());
        assert!(check_definition(&candidate, "devnet-1", h(1), h(2), h(4), h(9)).is_err());
    }

    #[test]
    fn quote_command_has_no_signing_or_submission_parameters() {
        use clap::Parser;
        let point = Hash64::from_u64_word(1).to_string();
        let args = vec![
            "misaka",
            "mining",
            "quote-canonical-model-work",
            "--pinned-block",
            &point,
            "--candidate",
            "candidate.json",
            "--meter",
            "proposed-meter.json",
            "--maximum-input-tokens",
            "97",
            "--maximum-generated-tokens",
            "2",
            "--json",
        ];
        assert!(crate::Cli::try_parse_from(args.clone()).is_ok());
        for extra in [
            vec!["--submit"],
            vec!["--funding", "funding.json"],
            vec!["--payer-seed", "payer.seed"],
            vec!["--key-file", "owner.seed"],
            vec!["--request", "request.json"],
            vec!["--output-packet", "packet.json"],
        ] {
            let mut changed = args.clone();
            changed.extend(extra);
            assert!(crate::Cli::try_parse_from(changed).is_err());
        }
    }
}
