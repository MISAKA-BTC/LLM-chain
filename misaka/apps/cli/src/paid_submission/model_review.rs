//! Read-only prerequisites for the registered HEX64 path at one selected state.
//! This is not a receipt, an EXEC admission, or permission to sign.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::mad2_admission::registration,
    palw_tir_container_v1::{palw_tir_bound_container_v1, palw_tir_container_registrant_v1},
};
use serde_json::{Value, json};

pub(crate) fn inspect(
    params: &Params,
    state: &PalwChainStateV2,
    model: Hash64,
    daa: u64,
    disclosure: Option<&[u8]>,
) -> Result<Value, &'static str> {
    let row = state.class(&model).ok_or("unknown model at the selected parent")?;
    let cut = params.palw_current_protocol_cut();
    let tir = state.tir_class_v1(&model);
    let binding = palw_tir_bound_container_v1(state, model);
    let registrant = state.model_registration_key(model).is_some() || palw_tir_container_registrant_v1(state, &model)?.is_some();
    let mining = state.model_mining_authorized_at_cut(model, daa, cut);
    let market = state.moe3_market(model).is_some();
    let receipt = state.effective_admission_receipt_at_cut(model, daa, cut);
    let conflict = receipt.as_ref().is_some_and(|(_, vote)| state.common_admission_conflict(vote.anchor).is_some());
    let yes = receipt.as_ref().filter(|(_, decision)| {
        !conflict && decision.yes && decision.proposal.model == model && decision.proposal.artifact_root == row.artifact_root
    });
    let rules = misaka_palw_sdk::registered_execution::model_rule_read(params, state, model, daa)
        .map_err(|_| "invalid model rule or opening authority at the selected parent")?;
    // A genesis FastJob refers to a selected GenesisWorkV1, never to a
    // synthetic MAD2 vote. Verify it through the native intake rules,
    // including the fixed catalog, profile, selected binding and meter.
    let genesis = state.genesis_work(model).map_err(|_| "invalid selected genesis work")?;
    let initial = params.isolated_genesis_model(model);
    let genesis_id = genesis.as_ref().map(|g| g.id());
    let verified_genesis = match genesis_id {
        Some(id) => state.verified_model_work(params, model, id, daa)
            .map_err(|_| "invalid selected genesis work source")?,
        None => None,
    };
    let active_genesis = verified_genesis.is_some() || initial.is_some_and(|m|
        state.paid_model_input_at(params, model, daa).is_ok_and(|v| v == Some((m.accepted, m.descriptor))));
    let pause = if let Some(g) = &genesis {
        state.model_mining_temporarily_paused_at_cut(model, row.artifact_root, g.id(), g.model.descriptor, daa, cut)
    } else {
        yes.is_some_and(|(accepted, vote)| state.model_mining_temporarily_paused_at_cut(
            model, row.artifact_root, *accepted, vote.proposal.descriptor, daa, cut,
        ))
    };
    let mut missing = Vec::new();
    match rules["ruleSelection"]["paidModel"]["status"].as_str() {
        Some("matched") => {}
        Some("unavailable") => missing.push("NO_CURRENT_PAID_MODEL_INPUT"),
        _ => missing.push("PAID_MODEL_INPUT_UNOBSERVED"),
    }
    let next = &rules["ruleSelection"]["nextJob"];
    if params.palw_fast_final600_at(daa).is_some_and(|p| p.meter.is_some())
        && (next["meterRequired"] != true || next["verifiedModel"].is_null())
    {
        missing.push("CURRENT_MODEL_WORK_UNOBSERVED");
    }
    if !registration::registered_hex64_active(params, daa) {
        missing.push("REGISTERED_HEX64_INACTIVE");
    }
    if tir.is_none() {
        missing.push("NO_REGISTERED_TIR");
    }
    if binding.as_ref().is_none_or(|r| r.bound_daa > daa) {
        missing.push("NO_EFFECTIVE_CONTAINER");
    }
    if !mining {
        missing.push("NO_MINING_AUTHORIZATION");
    }
    if !market {
        missing.push("NO_MOE3_MARKET");
    }
    if conflict {
        missing.push("MODEL_DECISION_CONFLICT");
    }
    if (initial.is_some() || genesis.is_some()) && !active_genesis {
        missing.push("NO_EFFECTIVE_GENESIS_WORK");
    } else if initial.is_none() && genesis.is_none() && yes.is_none() {
        missing.push("NO_EFFECTIVE_MODEL_YES");
    }
    // A supplied file alone must never turn an unverified opening into a match.
    let matched = if let Some(m) = initial {
        disclosure.map(|wire| active_genesis && m.disclosure == wire)
    } else if let Some(g) = &genesis {
        active_genesis.then_some(g).zip(disclosure).map(|(g, wire)| g.program_disclosure.as_slice() == wire)
    } else {
        yes.zip(disclosure).map(|((_, decision), wire)| {
            registration::open_registered_hex64(&decision.proposal, state, wire, params, daa).is_some()
        })
    };
    match (disclosure, matched) {
        (None, _) => missing.push("DISCLOSURE_NOT_SUPPLIED"),
        (_, Some(false)) => missing.push("DISCLOSURE_REJECTED"),
        _ => {}
    }
    Ok(json!({
        "model":model, "atDaa":daa, "artifactRoot":row.artifact_root, "registeredDaa":row.registered_daa,
        "registeredTir":tir.is_some(), "containerBoundDaa":binding.map(|r|r.bound_daa),
        "activeContainerRegistrant":registrant, "miningAuthorized":mining, "marketExists":market,
        "effectiveYesBlock":yes.map(|(block,_)|block), "genesisWorkId":genesis_id.or_else(|| initial.map(|m|m.accepted)),
        "currentConflict":conflict, "currentDecision":rules["currentDecision"], "ruleSelection":rules["ruleSelection"],
        "modelAuthority":misaka_palw_sdk::registered_execution::model_authority(params, daa),
        "genesisRegistrationRef":genesis.as_ref().map(|g|g.registration).or_else(||initial.map(|m|m.registration)),
        "genesisDescriptor":genesis.as_ref().map(|g|g.model.descriptor).or_else(||initial.map(|m|m.descriptor)),
        "genesisKernel":genesis.as_ref().map(|g|g.model.kernel_contract),
        "genesisActivationDaa":genesis.as_ref().map(|g|g.activation_daa.to_string()).or_else(||initial.map(|m|m.from.to_string())),
        "genesisModelGeneration":verified_genesis.as_ref().map(|w|w.generation().to_string()),
        "genesisModelVersion":verified_genesis.as_ref().map(|w|w.model_version()),
        "genesisWorkEligible":active_genesis,"temporarilyPaused":pause,
        "disclosureMatches":matched, "blockers":missing,
        "scope":"Registered HEX64 model inputs at one state. Recheck at preparation and close. No Job, capacity, funding or submission."
    }))
}
