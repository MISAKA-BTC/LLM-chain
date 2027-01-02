//! Fund an existing bond-owner signature without access to the bond-owner key.
use super::{error, mad2_intake_carriage, save, spendable_fee_input};
use crate::{CliError, CliResult, bond::parse_outpoint, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    palw_bond_budget_v1::{PALW_CAPITAL_ASSIGNMENT_MLDSA87_CONTEXT_V1, palw_capital_assignment_message_v1},
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBondKeyV2, PalwBondStatusV2, PalwConsensusObjectV2},
    tx::Transaction,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_cli::paid_hex64;
use serde::Deserialize;
use std::path::Path;

/// Fields shared with the published unsigned funding proposal.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Terms {
    network: String,
    registrant_bond: String,
    model_class: Hash64,
    assignment_sompi: u64,
    #[serde(default)]
    continuity: Vec<kaspa_consensus_core::palw_bond_budget_v1::preflight::Target>,
    input: String,
    input_sompi: u64,
    confirmed_daa: u64,
    max_fee_sompi: u64,
    change_address: String,
}

pub(super) fn inspect_terms(bytes: &[u8], network: &str) -> CliResult {
    let terms: Terms = serde_json::from_slice(bytes).map_err(error)?;
    if terms.network != network {
        return Err(error("capital terms network mismatch"));
    }
    crate::bond::parse_outpoint(&terms.registrant_bond)?;
    crate::bond::parse_outpoint(&terms.input)?;
    Ok(())
}

pub(super) fn is_assignment_payload(payload: &[u8]) -> bool {
    payload.get(..2) == Some(PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes().as_slice()) && payload.get(2) == Some(&140)
}

fn check_assignment<'a>(
    object: &'a PalwConsensusObjectV2,
    owner: PalwBondKeyV2,
    expected: &[(Hash64, u64)],
) -> Result<&'a [u8], CliError> {
    let PalwConsensusObjectV2::BondCapitalAssignedV1 { bond, sequence: 1, assignments, signature } = object else {
        return Err(error("expected the bond owner's first capital assignment"));
    };
    if *bond != owner || expected.is_empty() || assignments.as_slice() != expected {
        return Err(error("signed assignment differs from the reviewed bond, model or amount"));
    }
    Ok(signature)
}

async fn selected_view(node: &wallet::NodeView, view: &str, key: String) -> Result<serde_json::Value, CliError> {
    let response = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: view.to_owned(), key })
        .await
        .map_err(error)?;
    if !response.available || !response.found {
        return Err(error(format!("missing selected {view} view")));
    }
    serde_json::from_str(&response.view_json).map_err(error)
}

fn check_tip(
    assignment: &serde_json::Value,
    admission: &serde_json::Value,
    pinned: Hash64,
    terms: &Terms,
    descriptor: Hash64,
    initial: Option<(Hash64, Hash64, Hash64)>,
) -> CliResult {
    let model = &admission["model"];
    let authorized = match initial {
        Some((pinned_descriptor, artifact, container)) =>
            descriptor == pinned_descriptor && model["genesisMarket"] == true
                && model["authorized"] == true && model["stopped"] == false
                && model["registeredTirInventoryRoot"] == artifact.to_string()
                && model["containerBinding"]["containerRoot"] == container.to_string()
                && ["effectiveAdmissionYes", "effectiveAdmissionBlock", "effectiveAdmissionOpening"]
                    .iter().all(|field| model.get(*field).is_some_and(serde_json::Value::is_null)),
        None => model["effectiveAdmissionYes"] == true
            && model["effectiveAdmissionOpening"]["descriptor"] == descriptor.to_string(),
    };
    if model["burnPaused"] == true {
        return Err(error("the selected model has an active burn-pause"));
    }
    if assignment["tipBlock"] != pinned.to_string()
        || admission["selectedBlock"] != pinned.to_string()
        || assignment["bond"] != terms.registrant_bond
        || assignment["bondActive"] != true
        || assignment["assigned"] != false
        || assignment["fence"]["allocationEpoch"].as_u64().is_none()
        || assignment["fence"]["status"] != "active"
        || admission["authorityEnrolled"] != true
        || model["model"] != terms.model_class.to_string()
        || model["miningAuthorized"] != true
        || model["marketExists"] != true
        || !authorized
    {
        return Err(error("selected tip no longer authorizes the reviewed first assignment"));
    }
    Ok(())
}

pub(crate) async fn prepare(
    ctx: &Ctx,
    review: crate::paid_submission::ReviewedBlock,
    terms: &Path,
    descriptor: Hash64,
    object: &Path,
    funding: &Path,
    output: &Path,
) -> CliResult {
    let terms: Terms = serde_json::from_slice(&paid_hex64::read(terms, 64 << 10).map_err(error)?).map_err(error)?;
    if ctx.network != terms.network || ctx.palw_drill_genesis_salt.is_some() {
        return Err(error("capital assignment proposal differs from the public network"));
    }
    let node = wallet::connect(ctx).await?;
    let pinned = review.resolve_at(&node).await?;
    let (view, head) = mad2_intake_carriage(&node, pinned).await?;
    let state = &view.state;
    let model = terms.model_class;
    let bond = PalwBondKeyV2(parse_outpoint(&terms.registrant_bond)?);
    let cut = node.params.palw_current_protocol_cut();
    let daa = head.daa_score;
    let capital_owner = state.class(&model).and_then(|row| {
        #[cfg(feature = "paid-devnet")]
        if row.registrant_bond.is_none() {
            // The manifest assigns its genesis model's material provider to the first mining bond.
            let manifest = node.params.paid_devnet_manifest()?;
            manifest.model_enrollment_payer(model)?;
            return manifest.registry().first().map(|seat| seat.bond);
        }
        row.registrant_bond
    });
    if !node.params.palw_current_protocol_active_at(daa)
        || !match node.params.isolated_genesis_model(model) {
            Some(m) => state.paid_model_input_at(&node.params, model, daa).map_err(error)? == Some((m.accepted, descriptor)),
            None => state.effective_admission_at_cut(model, daa, cut).is_some_and(|d| d.yes && d.proposal.descriptor == descriptor),
        }
        || !state.model_mining_authorized_at_cut(model, daa, cut)
        || state.moe3_market(model).is_none()
        || capital_owner != Some(bond)
    {
        return Err(error("assignment requires the selected registrant, active authorized descriptor and MOE3 market"));
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &node.params.palw_consensus_mode else {
        return Err(error("missing PALW V2"));
    };
    let policy =
        bundle.state.bond_budget().and_then(|mirror| mirror.allocation_at(daa)).ok_or_else(|| error("allocation policy inactive"))?;
    let record = state.bond(&bond).ok_or_else(|| error("missing assignment bond"))?;
    if policy.max_models_per_bond == 0
        || terms.assignment_sompi > record.collateral
        || !matches!(record.status, PalwBondStatusV2::Active)
        || state.bond_budget().and_then(|b| b.assignment_row(&bond)).is_some()
    {
        return Err(error("first assignment requires an active unassigned bond with sufficient collateral"));
    }
    // The pinned header authenticates its parent state. Also inspect the sink itself
    // for a newer assignment, stop, superseding vote or market transition.
    let assignment = selected_view(&node, "capital-assignment", terms.registrant_bond.clone()).await?;
    let admission = selected_view(&node, "mad2-admission", model.to_string()).await?;
    let initial = node.params.isolated_genesis_model(model).map(|m| (m.descriptor, m.artifact, m.container));
    check_tip(&assignment, &admission, pinned, &terms, descriptor, initial)?;
    let bytes = paid_hex64::read(object, 64 << 10).map_err(error)?;
    if bytes.first() != Some(&140) {
        return Err(error("expected capital assignment object"));
    }
    let object = borsh::from_slice(&bytes).map_err(error)?;
    let request = kaspa_consensus_core::palw_bond_budget_v1::preflight::Request {
        bond,
        primary: model,
        amount_sompi: terms.assignment_sompi,
        sequence: 1,
        continuity: terms.continuity.clone(),
    };
    let assignments = crate::bond::capital_vector(&node, pinned, &request, &view, &head).await?;
    let signature = check_assignment(&object, bond, &assignments)?;
    let message = palw_capital_assignment_message_v1(crate::bond::network_domain(&node), &bond, &assignments, 1);
    if !kaspa_txscript::verify_mldsa87_with_context(
        &record.pubkey,
        message.as_byte_slice(),
        signature,
        PALW_CAPITAL_ASSIGNMENT_MLDSA87_CONTEXT_V1,
    )
    .unwrap_or(false)
    {
        return Err(error("invalid bond owner signature for this network"));
    }
    let input = spendable_fee_input(&node, funding).await?;
    let point = parse_outpoint(&terms.input)?;
    let address =
        kaspa_txscript::extract_script_pub_key_address(&input.output.script_public_key, node.params.prefix()).map_err(error)?;
    if input.point != point
        || input.output.value != terms.input_sompi
        || input.accepting_daa != terms.confirmed_daa
        || address.to_string() != terms.change_address
        || terms.max_fee_sompi == 0
    {
        return Err(error("fee input or change address differs from the reviewed terms"));
    }
    paid_hex64::check_fee_inputs(state, std::slice::from_ref(&input)).map_err(error)?;
    if crate::bond::capital_vector(&node, pinned, &request, &view, &head).await? != assignments {
        return Err(error("capital projection changed before fee signature"));
    }
    let payload = PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object };
    let tx = paid_hex64::fund(
        &Config::new(node.params.clone()),
        input.with_fee_ceiling(terms.max_fee_sompi),
        borsh::to_vec(&payload).map_err(error)?,
    )
    .map_err(error)?;
    let fee = terms
        .input_sompi
        .checked_sub(tx.outputs.first().ok_or_else(|| error("missing assignment change"))?.value)
        .ok_or_else(|| error("invalid assignment change"))?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected sink changed while preparing the assignment"));
    }
    let id = Transaction::try_from(tx.clone()).map_err(error)?.id();
    save(output, pinned, &node.params, &serde_json::json!({"point":view.parent,"transactions":[tx]}))?;
    println!(
        "{}",
        serde_json::json!({"transactionId":id,"pinnedBlock":pinned,"model":model,"descriptor":descriptor,
        "sequence":1,"assignedSompi":terms.assignment_sompi,"feeSompi":fee,"seasoningEpochs":policy.seasoning_epochs,"packet":output})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::TransactionOutpoint;

    #[test]
    fn unsigned_funding_evidence_and_selected_tip_must_agree() {
        let terms: Terms =
            serde_json::from_str(include_str!("../../../../../docs/evidence/palw/testnet12-smol-assignment-funding-23792.json"))
                .unwrap();
        assert_eq!((terms.assignment_sompi, terms.max_fee_sompi), (20_165_333_013, 287_337));
        let id = Hash64::from_u64_word;
        let mut row = serde_json::json!({"tipBlock":id(1), "bond":terms.registrant_bond, "bondActive":true,
            "assigned":false, "fence":{"status":"active","allocationEpoch":7}});
        let mut admission = serde_json::json!({"selectedBlock":id(1), "authorityEnrolled":true, "model":{
            "model":terms.model_class,"miningAuthorized":true,"burnPaused":false,"marketExists":true,"effectiveAdmissionYes":true,
            "effectiveAdmissionOpening":{"descriptor":id(2)}
        }});
        assert!(check_tip(&row, &admission, id(1), &terms, id(2), None).is_ok());
        let mut genesis = admission.clone();
        genesis["model"] = serde_json::json!({
            "model":terms.model_class,"miningAuthorized":true,"burnPaused":false,"marketExists":true,
            "genesisMarket":true,"authorized":true,"stopped":false,"registeredTirInventoryRoot":id(3),
            "containerBinding":{"containerRoot":id(4)}, "effectiveAdmissionBlock":null,
            "effectiveAdmissionYes":null,"effectiveAdmissionOpening":null
        });
        let pin = Some((id(2), id(3), id(4)));
        assert!(check_tip(&row, &genesis, id(1), &terms, id(2), pin).is_ok());
        assert!(check_tip(&row, &genesis, id(1), &terms, id(2), None).is_err());
        assert!(check_tip(&row, &genesis, id(1), &terms, id(3), pin).is_err());
        genesis["model"]["effectiveAdmissionYes"] = true.into();
        assert!(check_tip(&row, &genesis, id(1), &terms, id(2), pin).is_err());
        admission["model"]["burnPaused"] = true.into();
        assert!(check_tip(&row, &admission, id(1), &terms, id(2), None).is_err());
        admission["model"]["burnPaused"] = false.into();
        assert!(check_tip(&row, &admission, id(2), &terms, id(2), None).is_err());
        row["assigned"] = true.into();
        assert!(check_tip(&row, &admission, id(1), &terms, id(2), None).is_err());
        row["assigned"] = false.into();
        admission["model"]["miningAuthorized"] = false.into();
        assert!(check_tip(&row, &admission, id(1), &terms, id(2), None).is_err());
    }

    #[test]
    fn detached_assignment_must_match_the_entire_reviewed_vector() {
        let id = Hash64::from_u64_word;
        let owner = PalwBondKeyV2(TransactionOutpoint::new(id(1), 0));
        let object = |sequence, assignments| PalwConsensusObjectV2::BondCapitalAssignedV1 {
            bond: owner,
            sequence,
            assignments,
            signature: vec![3],
        };
        let signed = object(1, vec![(id(2), 7)]);
        assert!(check_assignment(&signed, owner, &[(id(2), 7)]).is_ok());
        assert!(check_assignment(&signed, owner, &[(id(2), 8)]).is_err());
        assert!(check_assignment(&object(1, vec![(id(2), 7), (id(3), 1)]), owner, &[(id(2), 7)]).is_err());
        assert!(check_assignment(&object(2, vec![(id(2), 7)]), owner, &[(id(2), 7)]).is_err());
        let payload = PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object: signed };
        assert!(is_assignment_payload(&borsh::to_vec(&payload).unwrap()));
    }
}
