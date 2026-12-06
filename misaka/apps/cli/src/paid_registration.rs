//! Prepare the fee-funded EXEC close from its selected PREPARED pair.
use crate::paid_hex64::{Funding, fund, read, seed, randomness};
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_model_market_v1::moe2::{
        Moe2WorkerPlan,
        settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    },
    palw_qf1::{self as qf1, private_paid},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        exec_registration::{REGISTRATION_DOMAIN, SignedExecRegistration, input_set_root, registration_key},
        freeze::Tb1MiningClosure,
        qualification::QualifiedExecPanel,
    },
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::{
    exec_input::ExecInputTerms,
    qf1::{Qf1Prompt, Qf1Use},
};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedPanelDirection {
    payload: PathBuf,
    funding: Funding,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hex64Opening {
    preparation_rpc_block: PathBuf,
    preparation_parent_carriage: PathBuf,
    #[serde(default)]
    panel_directions: Vec<SignedPanelDirection>,
    base: PathBuf,
    frame: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationRequest {
    hex64: Option<Hex64Opening>,
    artifact: PathBuf,
    pub tokenizer: PathBuf,
    pub job: PathBuf,
    #[serde(alias = "quote_borsh")]
    quote: Quote,
    pub owner_seed: PathBuf,
    funder_seed: PathBuf,
    pub accepted: Hash64,
    pub parent: Hash64,
    pub beneficiary: Hash64,
    pub accounting: Hash64,
    pub nonce: [u8; 32],
    pub slot: u64,
    pub decode_limit: u32,
    pub max_leaves: u64,
    pub deadline_exclusive: u64,
    close_funding: Funding,
    program_funding: Funding,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Quote {
    Encoded(PathBuf),
    Limits {
        funding_bond: TransactionOutpoint,
        quote_anchor: Hash64,
        valid_from: u64,
        deadline: u64,
        limits: kaspa_consensus_core::palw_model_market_v1::moe2::Moe2QuantityLimits,
        price_limits: kaspa_consensus_core::palw_model_market_v1::moe2::Moe2PriceLimits,
    },
}

/// The preparation header commits to its selected parent's ledger. A vote or
/// market that appeared only later cannot authorize a slot in this preparation.
fn preparation_snapshot(
    params: &Params, opening: &Hex64Opening, preparation: Hash64,
) -> Result<(PalwChainStateV2, u64), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        header::Header, palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2, palw_mode_v2::PalwConsensusMode,
        palw_state_proof_v1::state_root_of_pinned_header_v1, palw_state_v2::PalwStateCarriageV2,
    };
    let rpc: kaspa_rpc_core::RpcBlock = serde_json::from_slice(&read(&opening.preparation_rpc_block, 64 << 20)?)?;
    let info = rpc.verbose_data.ok_or("missing preparation selected parent")?;
    let header: Header = rpc.header.try_into()?;
    let commitment = state_root_of_pinned_header_v1(&header, preparation)?;
    if header.hash != preparation || info.hash != preparation || !info.is_chain_block
        || !header.direct_parents().contains(&info.selected_parent_hash) {
        return Err("preparation RPC header or parent differs from selected block".into());
    }
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&read(&opening.preparation_parent_carriage, 64 << 20)?)?;
    let point = carriage.last_point.ok_or("missing preparation parent state point")?;
    if point.block != info.selected_parent_hash {
        return Err("preparation carriage differs from selected parent".into());
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing PALW state parameters".into()) };
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let state = carriage.into_state_v3(&bundle.state, None, weightless, params.palw_canonical_work_daa())?;
    if PalwCommittedOpeningV2::of(&state, params).is_none_or(|opening| opening.committed_root() != commitment) {
        return Err("preparation parent ledger does not open the preparation header commitment".into());
    }
    Ok((state, header.daa_score))
}

pub fn prepare(
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    close_parent: Hash64,
    path: &std::path::Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected parent")?;
    let request = serde_json::from_slice(&read(path, 64 << 10)?)?;
    if !rounds.exec().registration_open_at(point.blue_score, point.daa_score) {
        return Err("EXEC registration closed at selected parent".into());
    }
    prepare_at_clock(params, state, preparation, rounds, close_parent, point.blue_score, point.daa_score, request)
}

pub async fn prepare_online(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    preparation: Hash64, rounds: &QualifiedExecPanel, tip: &kaspa_rpc_core::RpcHeader, path: &std::path::Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let request: RegistrationRequest = serde_json::from_slice(&read(path, 64 << 10)?)?;
    let (blue, daa) = crate::paid_hex64::candidate_clock(client, params, tip, &request.close_funding).await?;
    if !rounds.exec().accepts_exec_close_at(blue, daa) {
        return Err(format!("candidate blue {blue}, DAA {daa} cannot carry EXEC close at blue {} before release DAA {}",
            rounds.exec().close_blue_score, rounds.exec().release_from_daa).into());
    }
    prepare_at_clock(params, state, preparation, rounds, tip.hash, blue, daa, request)
}

fn prepare_at_clock(
    params: &Params, state: &PalwChainStateV2, preparation: Hash64, rounds: &QualifiedExecPanel,
    close_parent: Hash64, close_blue: u64, close_daa: u64, request: RegistrationRequest,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let decision = state.common_admission_decision(request.accepted).ok_or("missing requested common decision")?;
    let point = state.last_point().ok_or("missing selected parent")?;
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode
        else { return Err("missing paid EXEC Court parameters".into()) };
    if close_daa >= request.deadline_exclusive || rounds.panel().release_from_daa >= request.deadline_exclusive {
        return Err("paid registration deadline must follow the evaluated close and PANEL release start".into());
    }
    let court_limit = bundle.court.max_step_leaf_count();
    if request.max_leaves > court_limit {
        return Err(format!("requested {} trace leaves exceed the Court limit of {}", request.max_leaves, court_limit).into());
    }
    let (difficulty, target) = params.palw_paid_registration_target(close_daa).ok_or("no adopted paid EXEC target")?;
    let ticket_qualified_panel = params.palw_ticket_qualified_panel_active_at(close_daa);
    if ticket_qualified_panel && request.hex64.is_none() {
        return Err("new paid mining registration requires an authorized HEX64 descriptor".into());
    }
    let (class, inventory, descriptor, tokenizer, current) = if request.hex64.is_some() {
        if !kaspa_consensus_core::palw_tb1::mad2_admission::registration::registered_hex64_active(params, close_daa)
            || request.parent != close_parent
        {
            return Err("registered HEX64 requires active admission on the selected network and the pinned close parent".into());
        }
        let class = decision.proposal.model;
        let registered = state.tir_class_v1(&class).ok_or("missing registered TIR class")?;
        (class, decision.proposal.artifact_root, decision.proposal.descriptor, registered.tokenizer_id,
            state.effective_admission_receipt_at_cut(class, close_daa, params.palw_current_protocol_cut())
                .filter(|(block, _)| *block == request.accepted).map(|(_, vote)| vote))
    } else {
        if !params.private_paid_qf1() { return Err("public paid close requires the HEX64 opening".into()); }
        let class = private_paid::CLASS.parse()?;
        (class, private_paid::INVENTORY.parse()?, private_paid::DESCRIPTOR.parse()?, private_paid::TOKENIZER.parse()?,
            state.effective_common_admission(class))
    };
    let quote = match request.quote {
        Quote::Encoded(path) => borsh::from_slice(&read(&path, 4096)?)?,
        Quote::Limits { funding_bond, quote_anchor, valid_from, deadline, limits, price_limits } => Moe2PreDrawQuote {
            funding_bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(funding_bond),
            model: class,
            artifact_root: inventory,
            policy: state.bond_budget().ok_or("missing native bond budget")?.header.policy_digest,
            quote_anchor, valid_from, deadline, limits, price_limits, plan: Moe2WorkerPlan::Moe3Atoms,
        },
    };
    if !decision.yes
        || current.as_ref() != Some(&decision)
        || decision.proposal.descriptor != descriptor
        || decision.proposal.artifact_root != inventory
        || !state.model_mining_authorized_at_cut(class, close_daa, params.palw_current_protocol_cut())
        || (quote.model, quote.artifact_root, quote.plan) != (class, inventory, Moe2WorkerPlan::Moe3Atoms)
        || quote.limits.max_reward == 0
        || quote.deadline < request.deadline_exclusive
        || request.close_funding.point == request.program_funding.point
    {
        return Err("paid QF1 request differs from current admission, bounded funding or fee inputs".into());
    }
    let court_policy = if ticket_qualified_panel {
        kaspa_consensus_core::palw_tb1::winner_clock::registration_terms(
            params, close_daa, request.deadline_exclusive, quote.deadline,
        )?
    } else { None };
    let post_final = params.palw_post_final_policy_at(close_daa).map(|policy| {
        policy.terms(close_daa, court_policy.ok_or("missing post-Final Court clock")?, quote.limits.max_reward)
    }).transpose()?;
    let shared_court = params.palw_post_final_policy_at(close_daa).and_then(|policy| policy.deferred_award)
        .filter(|policy| policy.from_daa <= close_daa);
    let deferred_award = shared_court.map(|policy| {
        policy.signed_terms(params, close_daa, court_policy.ok_or("missing shared Court clock")?,
            post_final.ok_or("missing post-Final terms")?, quote.deadline)
    }).transpose()?;
    if post_final.is_some_and(|terms| rounds.panel().release_from_daa > terms.last_final_daa) {
        return Err("PANEL release starts after the last funded Final".into());
    }
    let mut court_room = if ticket_qualified_panel {
        // Quote all Originals that can still meet the signed Court and funding clocks,
        // including a reward-hold activation between EXEC close and acceptance.
        let deadline_range = court_policy.map(|policy| {
            policy.hard_deadline_window(close_daa, request.deadline_exclusive, quote.deadline)
                .map(|range| (range, range.1 - policy.hard))
                .ok_or("no funded adjudication window for the signed registration")
        }).transpose()?;
        let latest_acceptance = deadline_range.map_or(request.deadline_exclusive - 1, |(_, last)| last);
        let market_floor = kaspa_consensus_core::palw_security_certification_v1::Fow1CertifiedPaymentV1::public_market_clock_floor(
            &bundle.state, latest_acceptance, request.deadline_exclusive,
        ).ok_or("public reward clocks exceed the representable funding horizon")?;
        if quote.deadline < market_floor || quote.deadline == u64::MAX {
            return Err(format!("paid quote deadline {} must cover the MOE3 market clock floor {market_floor} and have a representable expiry",
                quote.deadline).into());
        }
        let mut preview = serde_json::json!({"block":point.block, "evaluatedAtDaa":close_daa, "quoteDeadline":quote.deadline,
            "latestOriginalForQuoteDaa":latest_acceptance,"marketClockFloorDaa":market_floor});
        let room = if let Some(((first_hard, last_hard), _)) = deadline_range {
            // This CLI emits a single signed slot. Reserve its service even if every registered slot wins.
            let room = kaspa_consensus_core::palw_state_v2::timed_winner_court_room(
                state, &bundle.state, class, close_daa, first_hard, last_hard,
            )?;
            preview["hardDeadlineRangeInclusive"] = serde_json::json!([first_hard, last_hard]);
            room
        } else {
            kaspa_consensus_core::palw_state_v2::winner_court_bucket_room(state, &bundle.state, class, close_daa, quote.deadline)?
        };
        preview["roomBeforeRegistration"] = serde_json::json!(room);
        Some(preview)
    } else { None };
    let funder = ml_dsa_87::generate_key_pair(seed(&request.funder_seed)?);
    let bond = state.bond(&quote.funding_bond).ok_or("missing funding bond")?;
    if bond.pubkey.as_slice() != funder.verification_key.as_slice() {
        return Err("funding bond key differs".into());
    }
    let artifact = misaka_palw_tir_exec::node::TirArtifactV1::open(&request.artifact)?;
    let input = read(&request.job, 32 << 10)?;
    let tokenizer_bytes = read(&request.tokenizer, 32 << 20)?;
    let mut panel_directions = Vec::new();
    #[cfg(feature = "private-paid-fixture")]
    let prompt;
    let (decoder, frame, ids);
    let mut winner_material = None;
    let (mode, job_tokens, vocab, max_positions, policy, program) = if let Some(opening) = request.hex64 {
        use kaspa_consensus_core::palw_tb1::{mad2_admission::registration::*, moe2_exec_close::BALLOT_PROGRAM_TAG};
        let prepared_epoch = state.tb1_common_prepared_epoch(preparation)?;
        let short_freeze = match prepared_epoch.as_ref().and_then(|epoch| epoch.capacity_policy) {
            Some(id) => params.palw_tb1_stage_capacity_policy().filter(|p| p.id() == id)
                .ok_or("unrecognized capacity policy at PREPARED")?.short_freeze,
            None => false,
        };
        // A short-freeze vote needs three parent edges, then its certificate
        // takes one block. Batch, publication, Original and PANEL close follow.
        let minimum_gap = if short_freeze { 8 } else { 4 };
        if rounds.panel().close_blue_score.saturating_sub(rounds.exec().close_blue_score) < minimum_gap {
            return Err(format!("paid registration needs at least {minimum_gap} blue scores between EXEC and PANEL closes").into());
        }
        let (prepared, prep_daa) = preparation_snapshot(params, &opening, preparation)?;
        let prep_parent = prepared.last_point().ok_or("missing preparation parent")?.block;
        let prepared_class = prepared.class(&class).ok_or("model was not registered at preparation")?;
        kaspa_consensus_core::palw_tb1::moe2_exec_close::check_quote_window(&quote, prep_parent, prep_daa)?;
        kaspa_consensus_core::palw_tb1::moe2_exec_close::check_registered_quote(&quote, prepared_class.artifact_root, prepared_class.registered_daa)?;
        let cut = params.palw_current_protocol_cut();
        if prepared.effective_admission_receipt_at_cut(class, prep_daa, cut) != Some((request.accepted, decision))
            || !prepared.model_mining_authorized_at_cut(class, prep_daa, cut) || prepared.moe3_market(class).is_none()
            || prepared.bond(&quote.funding_bond).is_none_or(|b| b.pubkey.as_slice() != funder.verification_key.as_slice())
        {
            return Err("decision, mining authorization, MOE3 market or funding key differs at preparation".into());
        }
        if opening.panel_directions.len() > 3 {
            return Err("too many signed directions for the pinned PANEL policy".into());
        }
        let mut inputs = vec![request.close_funding.point, request.program_funding.point];
        for direction in opening.panel_directions {
            if inputs.contains(&direction.funding.point) {
                return Err("PANEL directions require distinct fee inputs".into());
            }
            inputs.push(direction.funding.point);
            panel_directions.push((read(&direction.payload, 16 << 10)?, direction.funding));
        }
        if inputs.iter().any(|&point| state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()) {
            return Err("paid close fees require UTXOs outside registered bonds".into());
        }
        let policy = if let Some(epoch) = prepared_epoch {
            let pinned = state.tb1_prepared_mining_pair(preparation, point.block)?.ok_or("missing common PREPARED")?;
            if !params.palw_tb1_common_roles_active_at(prep_daa) || pinned.commitment() != rounds.commitment() {
                return Err("common PREPARED differs from its authorized epoch".into());
            }
            epoch.plan.rounds[0].freeze_policy.as_bytes()
        } else {
            let recovery = state.tb1_initial_recovery()?.ok_or("missing successor plan")?;
            let policy = recovery.plan.rounds[0].freeze_policy.as_bytes();
            let before = prepared.tb1_initial_recovery()?.ok_or("missing recovery at preparation")?;
            if !state.tb1_qualified_at_preparation(&recovery, preparation, &prepared, rounds)?
                || before.block != recovery.block || !before.matches_paid_rounds(rounds, &policy)
                || !recovery.matches_paid_rounds(rounds, &policy) {
                return Err("selected preparation differs from its successor schedule or Ready cuts".into());
            }
            policy
        };
        if state.moe3_market(class).is_none()
            || !(quote.valid_from..=quote.deadline).contains(&close_daa)
            || kaspa_consensus_core::palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1(&tokenizer_bytes) != tokenizer {
            return Err("successor schedule, model market, quote window or tokenizer mismatch".into());
        }
        let base = read(&opening.base, 1 << 16)?;
        frame = read(&opening.frame, qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES)?;
        let wire = hex64_program_disclosure(&artifact.header().layout, &base, &frame)?;
        open_registered_hex64(&decision.proposal, &prepared, &wire, params, prep_daa)
            .ok_or("checker disclosure differs from the preparation ledger")?;
        decoder = open_registered_hex64(&decision.proposal, state, &wire, params, close_daa)
            .ok_or("checker disclosure differs from the adopted model decision")?;
        artifact.check_weights_unmodified()?;
        if artifact.inventory_root()? != (inventory, decoder.spec.inventory_leaves)
            || artifact.class()?.class_id(&inventory) != class { return Err("artifact differs from the registered model".into()); }
        artifact.check_weights_unmodified()?;
        ids = misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer_bytes)?.encode_without_specials(std::str::from_utf8(&input)?)?;
        if ticket_qualified_panel {
            let registered = state.tir_class_v1(&class).ok_or("missing registered winner program")?;
            winner_material = Some(kaspa_consensus_core::palw_tb1::winner_capacity::check_registered_winner(
                params, &decoder, u32::try_from(ids.len())?, &wire, &registered.program, court_policy,
                params.palw_local_evidence_policy_at(close_daa), params.palw_split_filing_policy_at(close_daa),
            )?);
        }
        let source_digest = Hash64::from_bytes(*blake2b_simd::blake2b(&input).as_array());
        let mode = Qf1Use::RegisteredHex64 { deferred_award, post_final, split_filing_policy: params.palw_split_filing_policy_at(close_daa), local_evidence_policy: params.palw_local_evidence_policy_at(close_daa), court_policy, ticket_qualified_panel, decoder: &decoder, frame: &frame, accepted: request.accepted, source_digest };
        let program = [BALLOT_PROGRAM_TAG.as_slice(), descriptor.as_byte_slice(), wire.as_slice()].concat();
        (mode, ids.as_slice(), decoder.vocab, decoder.max_positions, policy, program)
    } else {
        #[cfg(not(feature = "private-paid-fixture"))]
        return Err("expected a registered HEX64 opening".into());
        #[cfg(feature = "private-paid-fixture")]
        {
        let instance = misaka_palw_sdk::qf1_local::bind(&artifact)?;
        let id = instance.identity();
        if (id.class, id.inventory, id.descriptor, id.tokenizer) != (class, inventory, descriptor, tokenizer) {
            return Err("held real model differs from the isolated paid profile".into());
        }
        prompt = Qf1Prompt::from_registered_tokenizer(&tokenizer_bytes, tokenizer, descriptor, std::str::from_utf8(&input)?, 32 << 20, 32 << 10)?;
        let (layout, metadata): (Vec<u8>, qf1::ReadoutMetadata) = borsh::from_slice(&instance.program_disclosure()?)?;
        let program = kaspa_consensus_core::palw_tb1::moe2_exec_close::ballot_program_payload(descriptor, &borsh::from_slice(&layout)?, &metadata)?;
        (Qf1Use::PrivatePaid { prompt: &prompt, accepted: request.accepted }, prompt.job_tokens(), qf1::VOCAB, qf1::CONTEXT, quote.policy.as_bytes(), program)
        }
    };
    let owner = ml_dsa_87::generate_key_pair(seed(&request.owner_seed)?);
    let terms = ExecInputTerms {
        qf1: Some(mode),
        registration_anchor: preparation,
        candidate_set: rounds.panel().roster_root,
        beneficiary: request.beneficiary.as_bytes(),
        model_root: inventory,
        class_id: class,
        tokenizer,
        job_tokens,
        vocab,
        max_positions,
        decode_tokens: request.decode_limit,
        max_leaves: request.max_leaves,
        nonce: request.nonce,
        policy,
        difficulty: difficulty.as_bytes(),
        target,
        accounting: request.accounting.as_bytes(),
        moe2_quote: Some(quote),
        open_daa: close_daa,
        deadline_exclusive_daa: request.deadline_exclusive,
    };
    let context = terms.registration_preimage(preparation, rounds, &owner.verification_key, max_positions as usize)?;
    let winner_stage_masses = if let Some((bytes, direct)) = winner_material {
        use kaspa_consensus_core::palw_tb1::winner_capacity::winner_contract_stage_masses;
        let clocked = matches!(terms.qf1, Some(Qf1Use::RegisteredHex64 { court_policy: Some(_), .. }));
        if clocked {
            kaspa_consensus_core::palw_tb1::winner_capacity::check_supplier_original_mass(params, context.len(), close_daa)?;
        }
        let tokens = u32::try_from(job_tokens.len())?;
        let stages = winner_contract_stage_masses(params, context.len(), tokens, request.max_leaves, clocked)?;
        if let Some(Qf1Use::RegisteredHex64 { decoder, court_policy: Some(policy), .. }) = terms.qf1 {
            let demand = kaspa_consensus_core::palw_tb1::winner_capacity::winner_service_rate(
                params, context.len(), tokens, request.max_leaves, policy, direct, params.palw_split_filing_policy_at(close_daa),
            )?;
            let capacity = params.palw_winner_service_capacity_at(close_daa).ok_or("no adopted Court service capacity")?;
            let (_, last_hard) = policy.hard_deadline_window(close_daa, request.deadline_exclusive, quote.deadline)
                .ok_or("no funded service window")?;
            let capacity = state.winner_service_room_at(close_blue, close_daa, capacity, params.palw_shared_winner_mass_at(close_daa))?;
            if let Some(shared) = shared_court {
                let (period, width) = shared.marker_calendar(params, policy)?;
                // Same predicate as EXEC close: a shared marker calendar does not
                // add Mass across turns that cannot share a block. Split filing
                // stays available; it is not an exclusive lock.
                state.admit_shared_winner_service(close_daa, last_hard, demand, capacity, period, width)?;
            } else if params.palw_split_filing_policy_at(close_daa).is_some() {
                state.check_exclusive_winner_service_vector(close_daa, last_hard, demand, capacity)?;
            } else {
                state.check_winner_service_vector(close_daa, last_hard, demand, capacity)?;
            }
            let room = court_room.as_mut().ok_or("missing winner Court capacity preview")?;
            let local = params.palw_local_evidence_policy_at(close_daa);
            let applied = decoder.winner_storage_policy(tokens, Some(policy), local)?
                .ok_or("missing Court storage terms for signed registration")?;
            if let Some(terms) = post_final { room["postFinalTerms"] = serde_json::json!(terms); }
            if let Some(terms) = deferred_award { room["deferredAwardTerms"] = serde_json::json!(terms); }
            room["signedClock"] = kaspa_consensus_core::palw_user_views_v1::winner_signed_clock_json(policy);
            room["localEvidencePolicy"] = serde_json::json!(local);
            room["reservedEvidenceBytes"] = serde_json::json!(applied.evidence_bytes);
            if let Some(split) = params.palw_split_filing_policy_at(close_daa) {
                room["splitFilingPolicy"] = serde_json::json!(split);
                room["splitFilingReservedBytes"] = serde_json::json!(split.reserved_bytes()?);
                room["splitFilingTurnsPerClaim"] = serde_json::json!(u64::from(split.cases_per_claim) * u64::from(split.witness_bytes.div_ceil(split.chunk_bytes)));
            }
            room["modelInventoryRoot"] = serde_json::json!(inventory);
            room["serviceDemandPerDaa"] = serde_json::json!(demand);
            room["serviceCapacityPerDaa"] = serde_json::json!(capacity);
        }
        state.check_winner_material_stock(close_daa, std::iter::once(bytes), params.palw_winner_material_stock_at(close_daa))?;
        Some(stages)
    } else { None };
    let key = registration_key(&context);
    // The close hash will only exist after inclusion. Use the pinned parent as
    // a scratch reservation namespace; no resulting reservation ID leaves this preview.
    let funding_preview = if ticket_qualified_panel {
        let (capital, ask) = quote.budget_ask_at(params, state, close_daa)
            .map_err(|reason| format!("paid registration funding terms refused: {reason:?}"))?;
        if post_final.is_some_and(|terms| ask.liability_sompi < u128::from(terms.miner_liability_sompi)) {
            return Err("funding quote does not cover the post-Final Miner liability".into());
        }
        let mut budget = state.bond_budget().ok_or("missing native bond budget")?.clone();
        let policy = &bundle.state.bond_budget().ok_or("missing native budget policy")?.policy;
        let slot = Moe2ExecSlot { registration: key, slot: request.slot, close: close_parent, close_daa: close_daa, quote };
        let epoch = slot.reserve_budget(&mut budget, policy, capital, ask, &mut Vec::new())
            .map_err(|reason| format!("paid registration has insufficient or unavailable budget: {reason:?}"))?;
        Some(serde_json::json!({"block":point.block, "evaluatedAtDaa":close_daa, "allocationEpoch":epoch,
            "rewardSompi":ask.reward_sompi, "minimumLiabilitySompi":ask.liability_sompi.to_string(), "bondCollateralSompi":capital}))
    } else { None };
    let signature = ml_dsa_87::sign(&owner.signing_key, &key, REGISTRATION_DOMAIN, randomness()?).map_err(|_| "owner signature")?;
    let funding_ref = Moe2ExecSlot::consent_ref(key, request.slot);
    let consent = ml_dsa_87::sign(&funder.signing_key, &funding_ref, Moe2ExecSlot::CONSENT_DOMAIN, randomness()?)
        .map_err(|_| "funding signature")?;
    let row = SignedExecRegistration {
        context: &context,
        owner_signature: &signature,
        slot: request.slot,
        funding_ref,
        quote_consent: Some(&consent),
    };
    let root =
        input_set_root(preparation, rounds.commitment(), &[(request.slot, (key, funding_ref))].into()).map_err(|_| "input root")?;
    let closure =
        Tb1MiningClosure { round: *rounds.exec(), qual_root: rounds.exec_qual(), consumer_set_root: root, policy_root: terms.policy };
    let close = ExecCloseCarrier::encode(
        &closure,
        preparation,
        Hash64::from_bytes(rounds.commitment()),
        &[row],
        1,
        params.max_block_mass as usize,
    )
    .map_err(|e| format!("invalid signed paid close: {e:?}, context bytes {}, block mass limit {}", context.len(), params.max_block_mass))?;
    let config = Config::new(params.clone());
    // HEX64 binds request.parent to the reviewed close parent above. Older offline
    // requests retain their explicitly supplied freeze parent.
    let freeze = closure.commitment(request.parent);
    let payees = kaspa_consensus_core::palw_tb1::panel_payee::verify_payloads(
        state, &rounds.exec().chain_id, &freeze, close_daa, panel_directions.iter().map(|(bytes, _)| bytes.as_slice()),
    )?;
    let mut transactions = vec![fund(&config, request.close_funding, close)?, fund(&config, request.program_funding, program)?];
    for (payload, funding) in panel_directions {
        transactions.push(fund(&config, funding, payload)?);
    }
    let mut result = serde_json::json!({"transactions":transactions,"freezeParent":request.parent,"freeze":Hash64::from_bytes(freeze),
        "panelPayees":payees.iter().map(|(actor, bond, payout)| serde_json::json!({"actor":actor,"bond":bond.0,"payout":payout})).collect::<Vec<_>>(),
        "registrationKey":Hash64::from_bytes(key),"fundingConsent":Hash64::from_bytes(funding_ref),"slot":request.slot,"class":class,"descriptor":descriptor});
    result["difficultySnapshot"] = serde_json::json!(difficulty);
    result["targetHex"] = serde_json::json!(faster_hex::hex_string(&target));
    result["ticketQualifiedPanel"] = serde_json::json!(ticket_qualified_panel);
    if let Some(preview) = funding_preview { result["fundingAtParent"] = preview; }
    if let Some(room) = court_room { result["courtBucketAtParent"] = room; }
    if let Some((bytes, _)) = winner_material {
        let (unassigned, assigned) = state.winner_work_material_totals(close_daa)?;
        result["nonContextualMassByStage"] = serde_json::json!(winner_stage_masses.unwrap().map(|(stage, compute, transient)| {
            serde_json::json!({"stage":stage,"computeMass":compute,"transientMass":transient})
        }));
        result["maximumWorkMaterialBytes"] = serde_json::json!(bytes);
        result["workMaterialAtParent"] = serde_json::json!({"block":point.block,"daa":point.daa_score,"evaluatedAtDaa":close_daa,
            "unassignedBytes":unassigned.to_string(),"assignedBytes":assigned.to_string()});
    }
    result["point"] = serde_json::json!(point.block);
    Ok(result)
}
