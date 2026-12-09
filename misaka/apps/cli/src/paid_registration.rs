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
        exec_registration::{REGISTRATION_DOMAIN, SignedExecRegistration, registration_key},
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
pub mod p2_opening;
use p2_opening::{Phase, SignedOpening};
use std::path::PathBuf;

/// A Court admission check refused the selected candidate before registration
/// signing. Only a new authenticated candidate can make the worker try again.
#[derive(Debug)]
pub struct CourtCapacityRefusal {
    reason: &'static str,
}

impl CourtCapacityRefusal {
    pub fn reason(&self) -> &'static str { self.reason }
}

impl std::fmt::Display for CourtCapacityRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.reason)
    }
}

impl std::error::Error for CourtCapacityRefusal {}

fn court_capacity_error(reason: &'static str) -> Box<dyn std::error::Error> {
    match reason {
        "winner service compute Mass exhausted"
        | "winner service transient Mass exhausted"
        | "winner service verification capacity exhausted"
        | "no remaining independent Court marker turn"
        | "native Court marker is reserved by another winner slot"
        | "legacy winner still has an exclusive Court marker"
        | "no distinct Court phases meet all slot deadlines"
        | "insufficient winner material stock" => Box::new(CourtCapacityRefusal { reason }),
        _ => reason.into(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedPanelDirection {
    payload: PathBuf,
    funding: Funding,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hex64Opening {
    preparation_rpc_block: Option<PathBuf>,
    preparation_parent_carriage: Option<PathBuf>,
    #[serde(default)]
    panel_directions: Vec<SignedPanelDirection>,
    base: PathBuf,
    frame: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationRequest<P = Hash64> {
    hex64: Option<Hex64Opening>,
    artifact: PathBuf,
    pub tokenizer: PathBuf,
    pub job: PathBuf,
    #[serde(alias = "quote_borsh")]
    quote: Quote,
    pub owner_seed: PathBuf,
    funder_seed: Option<PathBuf>,
    pub accepted: Hash64,
    pub parent: P,
    /// Explicitly retained, pre-EXEC P2 owner signature for this paid slot.
    pub p2_opening: Option<PathBuf>,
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
        quote_anchor: Option<Hash64>,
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
    let rpc: kaspa_rpc_core::RpcBlock = serde_json::from_slice(&read(opening.preparation_rpc_block.as_deref().ok_or("missing preparation block file")?, 64 << 20)?)?;
    let info = rpc.verbose_data.ok_or("missing preparation selected parent")?;
    let header: Header = rpc.header.try_into()?;
    let commitment = state_root_of_pinned_header_v1(&header, preparation)?;
    if header.hash != preparation || info.hash != preparation || !info.is_chain_block
        || !header.direct_parents().contains(&info.selected_parent_hash) {
        return Err("preparation RPC header or parent differs from selected block".into());
    }
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&read(opening.preparation_parent_carriage.as_deref().ok_or("missing preparation carriage file")?, 64 << 20)?)?;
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
    let request: RegistrationRequest = serde_json::from_slice(&read(path, 64 << 10)?)?;
    if !rounds.exec().registration_open_at(point.blue_score, point.daa_score) {
        return Err("EXEC registration closed at selected parent".into());
    }
    prepare_at_clock(params, state, preparation, rounds, close_parent, point.blue_score, point.daa_score, request, None, Phase::AtClose(None))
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
    let opening = p2_opening::selected(client, params, rounds, request.p2_opening.as_deref()).await?;
    prepare_at_clock(params, state, preparation, rounds, tip.hash, blue, daa, request, None, Phase::AtClose(opening.as_ref()))
}

/// Initial authority fixes the assignment at the CLI and preserves all economic limits.
pub struct RegistrationIntent(RegistrationRequest<Option<Hash64>>);

impl RegistrationIntent {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        let request: RegistrationRequest<Option<Hash64>> = serde_json::from_slice(bytes)?;
        if request.funder_seed.is_none() { return Err("automatic close requires funder authorization".into()); }
        let opening = request.hex64.as_ref().ok_or("automatic registration requires a HEX64 opening")?;
        if opening.preparation_rpc_block.is_some() || opening.preparation_parent_carriage.is_some() {
            return Err("automatic registration obtains the PREPARED ledger from the selected node".into());
        }
        Ok(Self(request))
    }

    pub fn job_opening(&self) -> Result<crate::paid_hex64::JobOpening, Box<dyn std::error::Error>> {
        crate::paid_hex64::JobOpening::from_files(&self.0.job, &self.0.tokenizer)
    }

    pub fn inspect_funding(&self, spent: &mut std::collections::HashSet<TransactionOutpoint>) -> Result<Hash64, Box<dyn std::error::Error>> {
        self.0.close_funding.inspect_payer(spent)?;
        self.0.program_funding.inspect_payer(spent)?;
        if let Some(opening) = &self.0.hex64 {
            for direction in &opening.panel_directions { direction.funding.inspect_payer(spent)?; }
        }
        seed(self.0.funder_seed.as_deref().ok_or("paid close requires funder authorization")?)?;
        let owner = ml_dsa_87::generate_key_pair(seed(&self.0.owner_seed)?);
        Ok(kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&owner.verification_key))
    }

    pub fn slot(&self) -> u64 { self.0.slot }
    pub fn deadline(&self) -> u64 { self.0.deadline_exclusive }
    pub fn opening_path(&self) -> Option<&std::path::Path> { self.0.p2_opening.as_deref() }
    pub fn close_fee(&self) -> &Funding { &self.0.close_funding }

    pub fn sign(self, params: &Params, state: &PalwChainStateV2, preparation: Hash64, rounds: &QualifiedExecPanel,
        parent: Hash64, blue: u64, daa: u64, snapshot: (PalwChainStateV2, u64), opening: Option<&SignedOpening>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        if !rounds.exec().accepts_exec_close_at(blue, daa) { return Err("candidate outside signed EXEC close".into()); }
        prepare_at_clock(params, state, preparation, rounds, parent, blue, daa, self.0, Some(snapshot), Phase::AtClose(opening))
    }
}

fn prepare_at_clock<P: Into<Option<Hash64>>>(
    params: &Params, state: &PalwChainStateV2, preparation: Hash64, rounds: &QualifiedExecPanel,
    close_parent: Hash64, close_blue: u64, close_daa: u64, request: RegistrationRequest<P>, snapshot: Option<(PalwChainStateV2, u64)>, phase: Phase,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let p2 = params.isolated_gc2_profile_at(close_daa).filter(|p| p.manifest().version == 2);
    let open_daa = phase.open_daa(p2, preparation, request.slot, close_daa)?;
    let parent = request.parent.into().or_else(|| snapshot.as_ref().map(|_| close_parent))
        .ok_or("missing authorized close parent")?;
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
            || parent != close_parent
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
            quote_anchor: quote_anchor.or_else(|| snapshot.as_ref()?.0.last_point().map(|p| p.block)).ok_or("missing preparation quote anchor")?, valid_from, deadline, limits, price_limits, plan: Moe2WorkerPlan::Moe3Atoms,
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
    if [request.close_funding.point, request.program_funding.point].into_iter().any(|point| state.qf1_supplier_input_reserved(point)) {
        return Err("EXEC registration fee input belongs to an existing supplier response".into());
    }
    let requires_panel_payees = ticket_qualified_panel && quote.limits.max_reward / 20 > 0;
    let court_policy = if ticket_qualified_panel {
        kaspa_consensus_core::palw_tb1::winner_clock::registration_terms_for_opening(
            params, close_daa, open_daa, p2.is_some(), request.deadline_exclusive, quote.deadline,
        )?
    } else { None };
    let post_final = params.palw_post_final_policy_at(close_daa).map(|policy| {
        policy.terms(open_daa, court_policy.ok_or("missing post-Final Court clock")?, quote.limits.max_reward)
    }).transpose()?;
    let shared_court = params.palw_post_final_policy_at(close_daa).and_then(|policy| policy.deferred_award)
        .filter(|policy| policy.from_daa <= close_daa);
    let prepared_epoch = state.tb1_common_prepared_epoch(preparation)?;
    if let Some(epoch) = prepared_epoch.as_ref() {
        epoch.check_paid_window(params, close_blue, close_daa)?;
    }
    let original_capacity_id = prepared_epoch.as_ref().and_then(|epoch| epoch.capacity_policy);
    let deferred_award = shared_court.map(|policy| {
        policy.signed_terms(params, close_daa, court_policy.ok_or("missing shared Court clock")?,
            post_final.ok_or("missing post-Final terms")?, quote.deadline, original_capacity_id)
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
    let funder = match phase {
        Phase::Review(_) => None,
        Phase::AtClose(_) => Some(ml_dsa_87::generate_key_pair(seed(
            request.funder_seed.as_deref().ok_or("paid close requires funder authorization")?,
        )?)),
    };
    let bond = state.bond(&quote.funding_bond).ok_or("missing funding bond")?;
    if funder.as_ref().is_some_and(|f| bond.pubkey.as_slice() != f.verification_key.as_slice()) {
        return Err("funding bond key differs".into());
    }
    let artifact = misaka_palw_tir_exec::node::TirArtifactV1::open(&request.artifact)?;
    let input = read(&request.job, 32 << 10)?;
    let tokenizer_bytes = read(&request.tokenizer, 32 << 20)?;
    let mut panel_directions = Vec::new();
    #[cfg(feature = "private-paid-fixture")]
    let prompt;
    let (mut decoder, frame, ids);
    let gc2_profile = params.isolated_gc2_profile_at(close_daa);
    if gc2_profile.is_some() && request.hex64.is_none() { return Err("GC2 requires a registered numerical model".into()); }
    let mut gc2_base = None;
    let mut winner_material = None;
    let (mode, job_tokens, vocab, max_positions, policy, program) = if let Some(opening) = request.hex64 {
        use kaspa_consensus_core::palw_tb1::{mad2_admission::registration::*, moe2_exec_close::BALLOT_PROGRAM_TAG};
        let short_freeze = match prepared_epoch.as_ref().and_then(|epoch| epoch.capacity_policy) {
            Some(id) => params.palw_tb1_stage_capacity_policy().filter(|p| p.id() == id)
                .ok_or("unrecognized capacity policy at PREPARED")?.short_freeze,
            None => false,
        };
        kaspa_consensus_core::palw_tb1::qualification::check_original_window(
            rounds.exec().close_blue_score, close_daa, rounds.exec().release_from_daa,
            rounds.exec().deadline_exclusive_daa, rounds.panel().close_blue_score, short_freeze,
        )?;
        let (prepared, prep_daa) = match snapshot {
            Some(snapshot) => snapshot,
            None => preparation_snapshot(params, &opening, preparation)?,
        };
        let prep_parent = prepared.last_point().ok_or("missing preparation parent")?.block;
        let prepared_class = prepared.class(&class).ok_or("model was not registered at preparation")?;
        kaspa_consensus_core::palw_tb1::moe2_exec_close::check_quote_window(&quote, prep_parent, prep_daa)?;
        kaspa_consensus_core::palw_tb1::moe2_exec_close::check_registered_quote(&quote, prepared_class.artifact_root, prepared_class.registered_daa)?;
        let cut = params.palw_current_protocol_cut();
        if prepared.effective_admission_receipt_at_cut(class, prep_daa, cut) != Some((request.accepted, decision))
            || !prepared.model_mining_authorized_at_cut(class, prep_daa, cut) || prepared.moe3_market(class).is_none()
            || prepared.bond(&quote.funding_bond).is_none_or(|b| b.pubkey != bond.pubkey)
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
            if state.qf1_supplier_input_reserved(direction.funding.point) {
                return Err("PANEL direction fee input belongs to an existing supplier response".into());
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
        if gc2_profile.is_some() {
            decoder.frame_tokens = kaspa_consensus_core::palw_gc2::runtime::SEED_TOKENS;
            gc2_base = Some(base);
        }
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
        registration_anchor: phase.registration_anchor(preparation),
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
        open_daa,
        deadline_exclusive_daa: request.deadline_exclusive,
    };
    let context = if let Some(profile) = gc2_profile {
        terms.gc2_registration_preimage(profile, preparation, rounds, &owner.verification_key, max_positions as usize,
            &artifact.class()?, gc2_base.as_deref().ok_or("missing GC2 registered base")?)?
    } else { terms.registration_preimage(preparation, rounds, &owner.verification_key, max_positions as usize)? };
    let winner_stage_masses = if let Some((bytes, direct)) = winner_material {
        use kaspa_consensus_core::palw_tb1::winner_capacity;
        let signed = kaspa_consensus_core::palw_gc2::registration::split_wrapper(&context)
            .map_err(|_| "invalid GC2 winner stock contract")?.map(|(_, terms)| terms);
        let bytes = kaspa_consensus_core::palw_gc2::registration::with_fault_stock(bytes, signed)?;
        let clocked = matches!(terms.qf1, Some(Qf1Use::RegisteredHex64 { court_policy: Some(_), .. }));
        let tokens = u32::try_from(job_tokens.len())?;
        if clocked {
            if gc2_profile.is_some() { winner_capacity::check_supplier_original_mass_gc2(params, context.len(), tokens, close_daa)?; }
            else { winner_capacity::check_supplier_original_mass(params, context.len(), close_daa)?; }
        }
        let mut stages = if gc2_profile.is_some() {
            winner_capacity::winner_contract_stage_masses_gc2(params, context.len(), tokens, request.max_leaves, clocked)?
        } else { winner_capacity::winner_contract_stage_masses(params, context.len(), tokens, request.max_leaves, clocked)? }.to_vec();
        if let Some(Qf1Use::RegisteredHex64 { decoder, court_policy: Some(policy), .. }) = terms.qf1 {
            let rate = if gc2_profile.is_some() { winner_capacity::winner_service_rate_gc2 } else { winner_capacity::winner_service_rate };
            let mut demand = rate(params, context.len(), tokens, request.max_leaves, policy, direct, params.palw_split_filing_policy_at(close_daa))?;
            if shared_court.is_some() && params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.original_window && Some(p.id()) == original_capacity_id) {
                stages.extend(demand.include_shared_worker_groups(params, context.len(), tokens)?);
            }
            let capacity = params.palw_winner_service_capacity_at(close_daa).ok_or("no adopted Court service capacity")?;
            let (first_hard, last_hard) = policy.hard_deadline_window(close_daa, request.deadline_exclusive, quote.deadline)
                .ok_or("no funded service window")?;
            let prospective = shared_court.is_some()
                && params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.original_window && Some(p.id()) == original_capacity_id);
            let close_bound = if prospective {
                params.palw_prospective_court_close_bound(&state, close_blue, close_daa)?
            } else { None };
            let partition = if close_bound.is_some() { None } else { params.palw_shared_winner_mass_at(close_daa) };
            let capacity = state.winner_service_room_at(close_blue, close_daa, capacity, partition)?;
            if let Some(shared) = shared_court {
                let (period, width) = shared.marker_calendar(params, policy)?;
                let periodic = if prospective {
                    let stages = kaspa_consensus_core::palw_tb1::winner_capacity::PeriodicCourtStages::from_signed(
                        policy, params.palw_local_evidence_policy_at(close_daa).ok_or("missing local Court bounds")?,
                        params.palw_split_filing_policy_at(close_daa).ok_or("missing split Court bounds")?,
                        post_final.ok_or("missing post-Final terms")?,
                    )?;
                    Some((stages, first_hard))
                } else {
                    None
                };
                if p2.is_some() && kaspa_consensus_core::palw_gc2::shared_court_schedule::selected(params, open_daa) {
                    let phases = state.preview_shared_court_admission(
                        close_blue, close_daa, capacity, bytes, &[(last_hard, demand, period, width)], &[periodic], close_bound,
                    ).map_err(court_capacity_error)?;
                    let room = court_room.as_mut().ok_or("missing winner Court capacity preview")?;
                    room["sharedCourtPhases"] = serde_json::json!(phases);
                    room["newReservedStockBytes"] = serde_json::json!(bytes);
                } else {
                    state.admit_shared_winner_service(close_daa, last_hard, demand, capacity, period, width)
                        .map_err(court_capacity_error)?;
                    if periodic.is_some() {
                        state.plan_court_phases(close_blue, close_daa, period, width, &[periodic], close_bound)
                            .map_err(court_capacity_error)?;
                    }
                }
            } else if params.palw_split_filing_policy_at(close_daa).is_some() {
                state.check_exclusive_winner_service_vector(close_daa, last_hard, demand, capacity)
                    .map_err(court_capacity_error)?;
            } else {
                state.check_winner_service_vector(close_daa, last_hard, demand, capacity)
                    .map_err(court_capacity_error)?;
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
            room["reservedNativeBytesPerMarker"] = serde_json::json!(demand.included_byte_limit());
            room["availableNativeBytesPerMarker"] = serde_json::json!(capacity.included_byte_limit());
            room["serviceDemandPerDaa"] = serde_json::json!(demand);
            room["serviceCapacityPerDaa"] = serde_json::json!(capacity);
        }
        // A pre-fence Original keeps its signed stock limit even if it closes after the fence.
        let stock = params.palw_winner_material_stock_at(close_daa)
            .map(|total| court_policy.map_or(total, |signed| total.min(signed.network_stock_bytes)));
        state.check_winner_material_stock(close_daa, std::iter::once(bytes), stock)
            .map_err(court_capacity_error)?;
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
    let owner_domain = if gc2_profile.is_some() { kaspa_consensus_core::palw_gc2::registration::SIGNATURE_DOMAIN } else { REGISTRATION_DOMAIN };
    let signature = match phase {
        Phase::Review(source) => {
            let disclosure = program.get(8 + 64..).ok_or("missing enrolled model disclosure")?;
            let unsigned = p2_opening::Review::new(source, &context, disclosure)?;
            return Ok(serde_json::to_value(unsigned)?);
        }
        Phase::AtClose(Some(opening)) => opening.verified_signature(&context, &program)?,
        Phase::AtClose(None) => ml_dsa_87::sign(&owner.signing_key, &key, owner_domain, randomness()?)
            .map_err(|_| "owner signature")?,
    };
    let funding_ref = Moe2ExecSlot::consent_ref(key, request.slot);
    let funder = funder.ok_or("paid close requires funder authorization")?;
    let consent = ml_dsa_87::sign(&funder.signing_key, &funding_ref, Moe2ExecSlot::CONSENT_DOMAIN, randomness()?)
        .map_err(|_| "funding signature")?;
    let row = SignedExecRegistration {
        context: &context,
        owner_signature: &signature,
        slot: request.slot,
        funding_ref,
        quote_consent: Some(&consent),
    };
    let mut closure = Tb1MiningClosure {
        round: *rounds.exec(),
        qual_root: rounds.exec_qual(),
        consumer_set_root: [0; 64],
        policy_root: terms.policy,
    };
    let close = ExecCloseCarrier::encode_signed_batch(
        &mut closure,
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
    let freeze = closure.commitment(parent);
    let payees = kaspa_consensus_core::palw_tb1::panel_payee::verify_payloads(
        state, &rounds.exec().chain_id, &freeze, close_daa, panel_directions.iter().map(|(bytes, _)| bytes.as_slice()),
    )?;
    let mut transactions = vec![fund(&config, request.close_funding, close)?, fund(&config, request.program_funding, program)?];
    for (payload, funding) in panel_directions {
        transactions.push(fund(&config, funding, payload)?);
    }
    let mut result = serde_json::json!({"transactions":transactions,"freezeParent":parent,"freeze":Hash64::from_bytes(freeze),
        "panelPayees":payees.iter().map(|(actor, bond, payout)| serde_json::json!({"actor":actor,"bond":bond.0,"payout":payout})).collect::<Vec<_>>(),
        "registrationKey":Hash64::from_bytes(key),"fundingConsent":Hash64::from_bytes(funding_ref),"slot":request.slot,"class":class,"descriptor":descriptor});
    result["difficultySnapshot"] = serde_json::json!(difficulty);
    result["targetHex"] = serde_json::json!(faster_hex::hex_string(&target));
    result["executorActor"] = serde_json::json!(kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&owner.verification_key));
    result["candidateDaa"] = serde_json::json!(close_daa);
    result["requiresPanelPayees"] = serde_json::json!(requires_panel_payees);
    result["ticketQualifiedPanel"] = serde_json::json!(ticket_qualified_panel);
    if let Some(preview) = funding_preview { result["fundingAtParent"] = preview; }
    if let Some(room) = court_room { result["courtBucketAtParent"] = room; }
    if let Some((bytes, _)) = winner_material {
        let (unassigned, assigned) = state.winner_work_material_totals(close_daa)?;
        result["nonContextualMassByStage"] = serde_json::json!(winner_stage_masses.unwrap().into_iter().map(|(stage, compute, transient)| {
            serde_json::json!({"stage":stage,"computeMass":compute,"transientMass":transient,
                "nativeEstimatedBytes":transient / kaspa_consensus_core::constants::TRANSIENT_BYTE_TO_MASS_FACTOR})
        }).collect::<Vec<_>>());
        result["maximumWorkMaterialBytes"] = serde_json::json!(bytes);
        result["workMaterialAtParent"] = serde_json::json!({"block":point.block,"daa":point.daa_score,"evaluatedAtDaa":close_daa,
            "unassignedBytes":unassigned.to_string(),"assignedBytes":assigned.to_string()});
    }
    result["point"] = serde_json::json!(point.block);
    Ok(result)
}

#[cfg(test)]
mod assignment_intent_tests {
    use super::*;

    #[test]
    fn capacity_pressure_is_distinct_from_invalid_court_state() {
        let reason = "winner service verification capacity exhausted";
        let error = court_capacity_error(reason);
        assert_eq!(error.downcast_ref::<CourtCapacityRefusal>().unwrap().reason(), reason);

        let reason = "winner marker phase reserved twice";
        let error = court_capacity_error(reason);
        assert!(error.downcast_ref::<CourtCapacityRefusal>().is_none());
        assert_eq!(error.to_string(), reason);
    }

    #[test]
    fn only_assignment_intent_can_omit_the_close_parent() {
        let id = Hash64::from_u64_word(1);
        let fee = serde_json::json!({"point":TransactionOutpoint::new(id, 3),
            "output":{"value":123,"scriptPublicKey":"000051"},"accepting_daa":9,"payer_seed":"payer","fee_cap":4});
        let mut input = serde_json::json!({"hex64":{"base":"base","frame":"frame"},
            "artifact":"model","tokenizer":"tok","job":"job","quote":"signed-quote","owner_seed":"owner",
            "funder_seed":"funder","accepted":id,"beneficiary":id,"accounting":id,"nonce":vec![1u8; 32],
            "slot":2,"decode_limit":1,"max_leaves":8,"deadline_exclusive":100,"close_funding":fee,"program_funding":fee});
        assert!(serde_json::from_value::<RegistrationRequest>(input.clone()).is_err());
        let discovered = serde_json::from_value::<RegistrationRequest<Option<Hash64>>>(input.clone()).unwrap();
        assert_eq!(discovered.parent, None);
        input["parent"] = serde_json::json!(id);
        assert_eq!(serde_json::from_value::<RegistrationRequest>(input.clone()).unwrap().parent, id);
        assert_eq!(serde_json::from_value::<RegistrationRequest<Option<Hash64>>>(input).unwrap().parent, Some(id));
    }
}
