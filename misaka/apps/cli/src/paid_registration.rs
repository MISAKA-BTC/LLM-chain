//! Prepare the fee-funded EXEC close from its selected PREPARED pair.
pub mod edge;
use crate::paid_hex64::{Funding, fund, randomness, read, seed};
use kaspa_consensus_core::palw_artifact_identity_v1::palw_registered_inventory_root_v1;
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_model_market_v1::moe2::{
        Moe2WorkerPlan,
        settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    },
    palw_qf1 as qf1,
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
use misaka_palw_remote::registered_artifact::{self, FetchStage};
use misaka_palw_remote::tb1_exposure::{exec_input::ExecInputTerms, qf1::Qf1Use};
use serde::Deserialize;
mod award_clock;
mod final_horizon;
pub mod p2_opening;
pub mod template_mass;
use p2_opening::{Phase, SignedOpening};
use std::path::PathBuf;

/// A Court admission check refused the selected candidate before registration
/// signing. Only a new authenticated candidate can make the worker try again.
#[derive(Debug)]
pub struct CourtCapacityRefusal {
    reason: &'static str,
    details: Option<serde_json::Value>,
}

impl CourtCapacityRefusal {
    pub fn reason(&self) -> &'static str {
        self.reason
    }
    pub fn details(&self) -> Option<&serde_json::Value> {
        self.details.as_ref()
    }
}

impl std::fmt::Display for CourtCapacityRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.reason)
    }
}

impl std::error::Error for CourtCapacityRefusal {}

/// A valid parent does not yet contain the allocation for this EXEC close.
#[derive(Debug)]
pub struct AllocationPending;

impl std::fmt::Display for AllocationPending {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("wait for the selected first EXEC allocation at the candidate DAA")
    }
}

impl std::error::Error for AllocationPending {}

/// Require the authenticated allocation to cover both the selected parent and the actual close.
pub fn check_first_exec_parent(
    fence: &kaspa_consensus_core::palw_bond_budget_v1::first_lead::Testnet12Fence,
    budget: Option<&kaspa_consensus_core::palw_bond_budget_v1::PalwBondBudgetStateV1>,
    parent_daa: u64,
    close_daa: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    // reserve_budget checks the book's epoch. A clone of the selected book
    // cannot roll the allocation or establish a new first EXEC checkpoint.
    if close_daa < parent_daa || !fence.exec_checkpoint_matches(parent_daa, budget) {
        return Err("invalid selected first EXEC allocation or stale close clock".into());
    }
    if !fence.exec_checkpoint_matches(close_daa, budget) {
        return Err(Box::new(AllocationPending));
    }
    Ok(())
}

fn court_capacity_error(reason: &'static str) -> Box<dyn std::error::Error> {
    match reason {
        "winner service compute Mass exhausted"
        | "winner service transient Mass exhausted"
        | "winner service verification capacity exhausted"
        | "no remaining independent Court marker turn"
        | "native Court marker is reserved by another winner slot"
        | "legacy winner still has an exclusive Court marker"
        | "no distinct Court phases meet all slot deadlines"
        | "no distinct Court phases preserve the funded dealer pair"
        | "shared stock or ordinary supply exhausted"
        | "shared ordinary and Court verification capacity exhausted"
        | "historical winner still holds unquantified Court service"
        | "GC2 occupies the shared Court marker window"
        | "insufficient winner material stock" => Box::new(CourtCapacityRefusal { reason, details: None }),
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
    artifact: Option<PathBuf>,
    pub tokenizer: PathBuf,
    pub job: PathBuf,
    #[serde(alias = "quote_borsh")]
    quote: Quote,
    pub owner_seed: PathBuf,
    /// Public ML-DSA-87 key used by unsigned admission on a non-P2 contract.
    pub owner_verification_key: Option<String>,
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

fn selected_registration_inventory(state: &PalwChainStateV2, class: Hash64, root: Hash64) -> bool {
    palw_registered_inventory_root_v1(state, &class).is_some_and(|inventory| inventory.hash() == root)
        && state.tir_class_v1(&class).is_some_and(|record| record.facts.class_id == class)
}

impl<P> RegistrationRequest<P> {
    fn declared_owner(&self) -> Result<Option<ml_dsa_87::MLDSA87VerificationKey>, Box<dyn std::error::Error>> {
        self.owner_verification_key
            .as_deref()
            .map(|hex| {
                let mut key = [0u8; 2592];
                if hex.len() != 2 * key.len() {
                    return Err("invalid registration owner verification key length".into());
                }
                faster_hex::hex_decode(hex.as_bytes(), &mut key)?;
                Ok(ml_dsa_87::MLDSA87VerificationKey::new(key))
            })
            .transpose()
    }

    /// Before the narrow close window, acquire only a model actually admitted at this
    /// selected point. The full quote, funding and admission checks still run at close.
    fn warm_model(&self, params: &Params, state: &PalwChainStateV2, daa: u64) -> Result<bool, Box<dyn std::error::Error>> {
        if self.hex64.is_none() || self.artifact.as_ref().is_some_and(|path| path.exists()) {
            return Ok(true);
        }
        Ok(self.open_selected_model(params, state, daa)?.is_some())
    }

    fn open_selected_model(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        daa: u64,
    ) -> Result<Option<(misaka_palw_tir_exec::node::TirArtifactV1, Hash64, Hash64)>, Box<dyn std::error::Error>> {
        let Some(decision) = state.common_admission_decision(self.accepted) else { return Ok(None) };
        let class = decision.proposal.model;
        let inventory = decision.proposal.artifact_root;
        let cut = params.palw_current_protocol_cut();
        if daa >= self.deadline_exclusive
            || !decision.yes
            || !kaspa_consensus_core::palw_tb1::mad2_admission::registration::registered_hex64_active(params, daa)
            || state.effective_admission_receipt_at_cut(class, daa, cut) != Some((self.accepted, decision))
            || !state.model_mining_authorized_at_cut(class, daa, cut)
            || !selected_registration_inventory(state, class, inventory)
        {
            return Ok(None);
        }
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        let (artifact, _) =
            registered_artifact::open_for_stage(self.artifact.as_deref(), network, class, inventory, FetchStage::PaidRegistration)?;
        Ok(Some((artifact, class, inventory)))
    }
}

/// The preparation header commits to its selected parent's ledger. A vote or
/// market that appeared only later cannot authorize a slot in this preparation.
fn preparation_snapshot(
    params: &Params,
    opening: &Hex64Opening,
    preparation: Hash64,
) -> Result<(PalwChainStateV2, u64), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        header::Header, palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2, palw_mode_v2::PalwConsensusMode,
        palw_state_proof_v1::state_root_of_pinned_header_v1, palw_state_v2::PalwStateCarriageV2,
    };
    let rpc: kaspa_rpc_core::RpcBlock =
        serde_json::from_slice(&read(opening.preparation_rpc_block.as_deref().ok_or("missing preparation block file")?, 64 << 20)?)?;
    let info = rpc.verbose_data.ok_or("missing preparation selected parent")?;
    let header: Header = rpc.header.try_into()?;
    let commitment = state_root_of_pinned_header_v1(&header, preparation)?;
    if header.hash != preparation
        || info.hash != preparation
        || !info.is_chain_block
        || !header.direct_parents().contains(&info.selected_parent_hash)
    {
        return Err("preparation RPC header or parent differs from selected block".into());
    }
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&read(
        opening.preparation_parent_carriage.as_deref().ok_or("missing preparation carriage file")?,
        64 << 20,
    )?)?;
    let point = carriage.last_point.ok_or("missing preparation parent state point")?;
    if point.block != info.selected_parent_hash {
        return Err("preparation carriage differs from selected parent".into());
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing PALW state parameters".into());
    };
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let state = carriage.into_state_v3(&bundle.state, None, weightless, params.palw_canonical_work_daa())?;
    if PalwCommittedOpeningV2::of(&state, params).is_none_or(|opening| opening.committed_root() != commitment) {
        return Err("preparation parent ledger does not open the preparation header commitment".into());
    }
    Ok((state, header.daa_score))
}

// Keep historical requests decodable, but refuse fixture input before
// requesting a template or opening any registration material.
fn parse_close_request(params: &Params, bytes: &[u8]) -> Result<RegistrationRequest, Box<dyn std::error::Error>> {
    let request: RegistrationRequest = serde_json::from_slice(bytes)?;
    if request.hex64.is_none() && !(cfg!(feature = "private-paid-fixture") && params.private_paid_qf1()) {
        return Err("public paid close requires the HEX64 opening".into());
    }
    Ok(request)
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
    let request = parse_close_request(params, &read(path, 64 << 10)?)?;
    if !rounds.exec().registration_open_at(point.blue_score, point.daa_score) {
        return Err("EXEC registration closed at selected parent".into());
    }
    prepare_at_clock(
        params,
        state,
        preparation,
        rounds,
        close_parent,
        point.blue_score,
        point.daa_score,
        request,
        None,
        Phase::AtClose(None),
    )
}

pub async fn prepare_online(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    tip: &kaspa_rpc_core::RpcHeader,
    path: &std::path::Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let request = parse_close_request(params, &read(path, 64 << 10)?)?;
    let (mut blue, mut daa) = crate::paid_hex64::candidate_clock(client, params, tip, &request.close_funding).await?;
    if edge::review(client, params, state, preparation, rounds, tip, blue, daa).await?.is_none() {
        return Err(format!(
            "candidate blue {blue}, DAA {daa} cannot carry EXEC close at blue {} before release DAA {}",
            rounds.exec().close_blue_score,
            rounds.exec().release_from_daa
        )
        .into());
    }
    if request.hex64.is_some() && !request.artifact.as_ref().is_some_and(|path| path.exists()) {
        if request.parent != tip.hash
            || daa >= request.deadline_exclusive
            || rounds.panel().release_from_daa >= request.deadline_exclusive
        {
            return Err("registration source or deadline does not permit acquisition at this candidate".into());
        }
        request.warm_model(params, state, daa)?;
        (blue, daa) = crate::paid_hex64::candidate_clock(client, params, tip, &request.close_funding).await?;
        if edge::review(client, params, state, preparation, rounds, tip, blue, daa).await?.is_none() {
            return Err("EXEC close window changed during model acquisition".into());
        }
    }
    let opening = p2_opening::selected(client, params, rounds, request.p2_opening.as_deref()).await?;
    let block = if params.net.to_string() == "testnet-12" {
        Some(crate::paid_hex64::reviewed_candidate_block(client, params, tip, &request.close_funding, false).await?)
    } else {
        None
    };
    let admission = edge::review(client, params, state, preparation, rounds, tip, blue, daa)
        .await?
        .ok_or("EXEC candidate changed before online registration")?;
    // RegisterPaidHex64 creates a new packet and has no retained-result branch.
    prepare_reserved(
        params,
        state,
        preparation,
        rounds,
        tip.hash,
        blue,
        daa,
        request,
        None,
        Phase::AtClose(opening.as_ref()),
        None,
        admission,
        |report, _, context| {
            check_fresh_final(params, state, preparation, rounds, blue, daa, context)?;
            if let Some(block) = &block {
                template_mass::registration(params, block, report, &[])?;
            }
            Ok(None)
        },
    )
}

/// Initial authority fixes the assignment at the CLI and preserves all economic limits.
pub struct RegistrationIntent(RegistrationRequest<Option<Hash64>>);

/// Scoped to one worker and one authorized job. No global cache or file-name-only hits.
pub struct CloseModel {
    genesis: Hash64,
    decision: Hash64,
    path: Option<PathBuf>,
    artifact: misaka_palw_tir_exec::node::TirArtifactV1,
    input: Vec<u8>,
    tokenizer: Vec<u8>,
    tokens: Vec<u32>,
}

impl CloseModel {
    fn check_file(&self) -> Result<(), Box<dyn std::error::Error>> {
        self.artifact.check_weights_unmodified()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let container = self.artifact.container();
            let current = container.path.metadata()?;
            let held = container.tensor_file().descriptor().metadata()?;
            if (current.dev(), current.ino()) != (held.dev(), held.ino()) {
                return Err("registered model file replaced after preloading".into());
            }
        }
        Ok(())
    }
}

impl RegistrationIntent {
    pub fn preload(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        daa: u64,
    ) -> Result<Option<CloseModel>, Box<dyn std::error::Error>> {
        let Some((artifact, class, inventory)) = self.0.open_selected_model(params, state, daa)? else { return Ok(None) };
        artifact.check_weights_unmodified()?;
        if artifact.inventory_root()?.0 != inventory || artifact.class()?.class_id(&inventory) != class {
            return Err("preloaded artifact differs from the selected model".into());
        }
        let input = read(&self.0.job, 32 << 10)?;
        let tokenizer = read(&self.0.tokenizer, 32 << 20)?;
        let tokens = misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer)?
            .encode_without_specials(std::str::from_utf8(&input)?)?;
        let retained = CloseModel {
            genesis: params.genesis.hash,
            decision: self.0.accepted,
            path: self.0.artifact.clone(),
            artifact,
            input,
            tokenizer,
            tokens,
        };
        retained.check_file()?;
        Ok(Some(retained))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        let request: RegistrationRequest<Option<Hash64>> = serde_json::from_slice(bytes)?;
        if request.funder_seed.is_none() {
            return Err("automatic close requires funder authorization".into());
        }
        let opening = request.hex64.as_ref().ok_or("automatic registration requires a HEX64 opening")?;
        if opening.preparation_rpc_block.is_some() || opening.preparation_parent_carriage.is_some() {
            return Err("automatic registration obtains the PREPARED ledger from the selected node".into());
        }
        request.declared_owner()?;
        Ok(Self(request))
    }

    pub fn job_opening(&self) -> Result<crate::paid_hex64::JobOpening, Box<dyn std::error::Error>> {
        crate::paid_hex64::JobOpening::from_files(&self.0.job, &self.0.tokenizer)
    }

    pub fn inspect_funding(
        &self,
        spent: &mut std::collections::HashSet<TransactionOutpoint>,
    ) -> Result<Hash64, Box<dyn std::error::Error>> {
        self.0.close_funding.inspect_payer(spent)?;
        self.0.program_funding.inspect_payer(spent)?;
        if let Some(opening) = &self.0.hex64 {
            for direction in &opening.panel_directions {
                direction.funding.inspect_payer(spent)?;
            }
        }
        seed(self.0.funder_seed.as_deref().ok_or("paid close requires funder authorization")?)?;
        let owner = ml_dsa_87::generate_key_pair(seed(&self.0.owner_seed)?);
        if self.0.declared_owner()?.is_some_and(|key| key.as_slice() != owner.verification_key.as_slice()) {
            return Err("registration public owner differs from its signing authority".into());
        }
        Ok(kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&owner.verification_key))
    }

    pub fn warm_model(&self, params: &Params, state: &PalwChainStateV2, daa: u64) -> Result<bool, Box<dyn std::error::Error>> {
        self.0.warm_model(params, state, daa)
    }

    pub fn slot(&self) -> u64 {
        self.0.slot
    }
    pub fn deadline(&self) -> u64 {
        self.0.deadline_exclusive
    }
    /// Check profile-specific public inputs even while the assignment is pending.
    pub fn check_quote_authority(&self, p2: bool) -> Result<(), Box<dyn std::error::Error>> {
        match (p2, self.opening_path()) {
            (true, None) => Err("P2 quote requires an owner opening output path".into()),
            (false, Some(_)) => Err("ordinary registration cannot use a P2 opening".into()),
            (false, None) if self.0.owner_verification_key.is_none() => {
                Err("ordinary unsigned quote requires owner_verification_key".into())
            }
            _ => Ok(()),
        }
    }

    pub fn opening_path(&self) -> Option<&std::path::Path> {
        self.0.p2_opening.as_deref()
    }
    pub fn close_fee(&self) -> &Funding {
        &self.0.close_funding
    }

    /// Public named fee inputs. Selection and current UTXO checks belong to the
    /// normal caller; this never chooses another coin or opens a payer key.
    pub fn fee_authorizations(&self) -> Vec<&Funding> {
        let mut fees = vec![&self.0.close_funding, &self.0.program_funding];
        if let Some(opening) = &self.0.hex64 {
            fees.extend(opening.panel_directions.iter().map(|row| &row.funding));
        }
        fees
    }

    /// Run the same admission and exact carrier-mass checks as signing, on the
    /// actual close candidate. P2 uses its signed owner opening. Other contracts use the declared public
    /// verification key. Neither path opens an owner, funder or fee-payer seed.
    pub fn quote(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        parent: Hash64,
        blue: u64,
        daa: u64,
        snapshot: (PalwChainStateV2, u64),
        opening: Option<&SignedOpening>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.quote_preloaded(edge::fixed(), params, state, preparation, rounds, parent, blue, daa, snapshot, opening, None)
    }

    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn quote_preloaded(
        self,
        admission: edge::Admission,
        params: &Params,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        parent: Hash64,
        blue: u64,
        daa: u64,
        snapshot: (PalwChainStateV2, u64),
        opening: Option<&SignedOpening>,
        preloaded: Option<&CloseModel>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        admission.check(state, preparation, rounds, parent, blue, daa)?;
        let public_key;
        let phase = match opening {
            Some(opening) => Phase::Inspect(opening),
            None => {
                public_key = self.0.declared_owner()?.ok_or("ordinary unsigned quote requires owner_verification_key")?;
                Phase::InspectOrdinary(&public_key)
            }
        };
        prepare_reserved(
            params,
            state,
            preparation,
            rounds,
            parent,
            blue,
            daa,
            self.0,
            Some(snapshot),
            phase,
            preloaded,
            admission,
            |_, _, _| Ok(None),
        )
    }

    pub fn sign(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        parent: Hash64,
        blue: u64,
        daa: u64,
        snapshot: (PalwChainStateV2, u64),
        opening: Option<&SignedOpening>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.sign_admitted(
            edge::fixed(),
            params,
            state,
            preparation,
            rounds,
            parent,
            blue,
            daa,
            snapshot,
            opening,
            None,
            |_, _, context| {
                check_fresh_final(params, state, preparation, rounds, blue, daa, context)?;
                Ok(None)
            },
        )
    }

    /// Invoked only after unsigned admission, immediately before the first signature.
    /// A retained result must still pass the caller's normal packet validation.
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn sign_reserved(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        parent: Hash64,
        blue: u64,
        daa: u64,
        snapshot: (PalwChainStateV2, u64),
        opening: Option<&SignedOpening>,
        preloaded: Option<&CloseModel>,
        reserve: impl FnOnce(&serde_json::Value) -> Result<Option<serde_json::Value>, Box<dyn std::error::Error>>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.sign_reserved_with_directions(
            params,
            state,
            preparation,
            rounds,
            parent,
            blue,
            daa,
            snapshot,
            opening,
            preloaded,
            |report, _| reserve(report),
        )
    }

    /// The single-miner worker can check already supplied PANEL directions
    /// together with its local signers before reserving the first signature.
    /// The payloads are the exact in-memory inputs used to fund the packet.
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn sign_reserved_with_directions(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        parent: Hash64,
        blue: u64,
        daa: u64,
        snapshot: (PalwChainStateV2, u64),
        opening: Option<&SignedOpening>,
        preloaded: Option<&CloseModel>,
        reserve: impl FnOnce(&serde_json::Value, &[&[u8]]) -> Result<Option<serde_json::Value>, Box<dyn std::error::Error>>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.sign_admitted(
            edge::fixed(),
            params,
            state,
            preparation,
            rounds,
            parent,
            blue,
            daa,
            snapshot,
            opening,
            preloaded,
            |report, retained, _| reserve(report, retained),
        )
    }

    /// Let the miner recheck the exact unsigned Original context before any signing intent.
    /// No placeholder signature or proposed packet is exported.
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn sign_admitted(
        self,
        admission: edge::Admission,
        params: &Params,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        parent: Hash64,
        blue: u64,
        daa: u64,
        snapshot: (PalwChainStateV2, u64),
        opening: Option<&SignedOpening>,
        preloaded: Option<&CloseModel>,
        reserve: impl FnOnce(&serde_json::Value, &[&[u8]], &[u8]) -> Result<Option<serde_json::Value>, Box<dyn std::error::Error>>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        admission.check(state, preparation, rounds, parent, blue, daa)?;
        prepare_reserved(
            params,
            state,
            preparation,
            rounds,
            parent,
            blue,
            daa,
            self.0,
            Some(snapshot),
            Phase::AtClose(opening),
            preloaded,
            admission,
            reserve,
        )
    }
}

/// Local intake only. Called by the fresh branch of the miner's sign_admitted
/// callback after receipt::check_fresh_paid, before reserving inputs or signing.
/// Never call on retained drafts, accepted registrations or outstanding duties.
pub fn check_fresh_final(
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    blue: u64,
    daa: u64,
    context: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::{
        common_role::handover::generation::receipt,
        exec_registration::{ExecRegistration, HEX64_POST_FINAL_DOMAIN},
        qf1_original_carrier::check_winner_horizons,
        rebootstrap::RecoveryPurpose,
        split_windows::Service,
    };
    // Ordinary, immediate-award isolated v4 only. Do not unwrap a distinct
    // contract (including P2) and then apply the inner context's clocks.
    if !params.is_paid_devnet()
        || params.isolated_gc2_profile().is_some()
        || params.palw_public_gc2.is_some()
        || params.palw_fast_final600.is_some()
        || !context.starts_with(HEX64_POST_FINAL_DOMAIN)
    {
        return Ok(());
    }
    let assignment = Hash64::from_bytes(rounds.exec().schedule_id);
    if !receipt::active(params, state, assignment)? {
        return Ok(());
    }
    let reservation = state.tb1_stage_reservation(assignment)?.ok_or("missing selected EXEC reservation")?;
    if reservation.event_linked() {
        return Ok(());
    }
    let epoch = state.tb1_common_prepared_epoch(preparation)?.ok_or("missing selected EXEC preparation")?;
    let row = ExecRegistration::inspect_context(context).map_err(|_| "invalid ordinary EXEC context")?;
    if row.gc2_terms.is_some()
        || row.fast_final.is_some()
        || row.deferred_award.is_some()
        || !row.ticket_qualified_panel
        || row.preparation != preparation
        || row.registration_anchor != preparation
        || row.qualified_rounds != Hash64::from_bytes(rounds.commitment())
        || row.open_daa != daa
        || (!epoch.has_selected_joint() && !rounds.exec().accepts_exec_close_at(blue, daa))
        || blue < rounds.exec().close_blue_score
        || daa >= rounds.exec().release_from_daa
        || epoch.assignment != assignment
        || reservation.assignment != assignment
        || epoch.capacity_policy != Some(reservation.policy)
        || !epoch.requires_short_freeze(params)?
    {
        return Err("ordinary EXEC context differs from the selected candidate or preparation".into());
    }
    let split = reservation.split_windows()?;
    let certificate = |purpose: RecoveryPurpose, round: &kaspa_consensus_core::palw_tb1::freeze::Tb1MiningRound| {
        let plan = &epoch.plan.rounds[purpose.ordinal() as usize];
        if round.schedule_id != assignment.as_bytes()
            || round.close_blue_score != plan.vss_and_freeze_blue[5]
            || round.release_from_daa != plan.release_from_daa
            || round.deadline_exclusive_daa != plan.deadline_exclusive_daa
        {
            return Err("qualified round differs from the selected publication calendar");
        }
        let outer = round.release_from_daa..round.deadline_exclusive_daa;
        match &split {
            None => Ok(outer),
            Some(windows) => windows
                .window(purpose, Service::Certificate)
                .filter(|cut| cut.start >= outer.start && cut.end <= outer.end)
                .ok_or("missing selected TB1 certificate interval"),
        }
    };
    let exec = certificate(RecoveryPurpose::Exec, rounds.exec())?;
    let panel = certificate(RecoveryPurpose::Panel, rounds.panel())?;
    let quote = row.quote.filter(|q| q.plan == Moe2WorkerPlan::Moe3Atoms).ok_or("missing ordinary MOE3 quote")?;
    let clock = row.court_policy.ok_or("missing ordinary G14 clock")?;
    let last_final = row.post_final.ok_or("missing ordinary Final terms")?.last_final_daa;
    if !params.palw_fow1_public_final_active_at(last_final) {
        return Err("Final is inactive throughout the signed window".into());
    }
    // Native Original admission checks the full Court, material and liability
    // horizons. Its earliest possible DAA is the EXEC certificate's lower cut.
    check_winner_horizons(&row, exec.start)?.ok_or("missing funded Original horizon")?;
    let (_, last_hard) =
        clock.hard_deadline_window(daa, row.deadline_exclusive_daa, quote.deadline).ok_or("missing funded G14 window")?;
    final_horizon::check(final_horizon::Candidate {
        blue,
        daa,
        max_daa_step: params.mergeset_size_limit_history().upper_bound(),
        exec_certificate: exec,
        panel_blue: rounds.panel().close_blue_score,
        panel_release: rounds.panel().release_from_daa,
        panel_certificate: panel,
        panel_end: rounds.panel().deadline_exclusive_daa,
        latest_funded_original: last_hard.checked_sub(clock.hard).ok_or("invalid funded Original clock")?,
        hard: clock.hard,
        draw_end: row.deadline_exclusive_daa,
        last_final,
        funded: quote.deadline,
    })
    .map_err(|why| format!("fresh EXEC refused at Blue {blue} DAA {daa} (last Final {last_final}): {why}"))?;
    Ok(())
}

/// Prospective funding evidence for a bonded PostFinal registration. These are
/// retained liability/service bounds, not an earliest market clock or maturity proof.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PostFinalQuoteBounds {
    latest_original_daa: u64,
    last_final_daa: u64,
    last_final_notice_until_daa: u64,
    latest_original_hard_until_daa: u64,
    latest_post_final_adjudication_daa: u64,
    material_until_daa: u64,
    liability_until_daa: u64,
    last_award_daa: Option<u64>,
}

fn post_final_quote_bounds(
    clock: kaspa_consensus_core::palw_tb1::winner_clock::Policy,
    post: kaspa_consensus_core::palw_tb1::exec_registration::PostFinalTerms,
    deferred: Option<kaspa_consensus_core::palw_tb1::exec_registration::DeferredAwardTerms>,
    open: u64,
    close: u64,
    end: u64,
    funded: u64,
) -> Result<PostFinalQuoteBounds, &'static str> {
    use kaspa_consensus_core::palw_tb1::exec_registration::DeferredAwardTerms;
    let invalid = "post-Final quote does not retain its signed Court, material, liability or award bounds";
    if open > close
        || close >= end
        || funded == u64::MAX
        || funded < end
        || post.last_final_daa < close
        || !post.fits(open, end, funded, clock)
    {
        return Err(invalid);
    }
    let first = clock.deadlines(close, end, funded).ok_or(invalid)?;
    let (_, last_hard) = clock.hard_deadline_window(close, end, funded).ok_or(invalid)?;
    // Original intake separately enforces the authenticated last Final. Quote
    // the latest Original permitted by both the Court/funding and Final clocks.
    let latest_original = last_hard.checked_sub(clock.hard).ok_or(invalid)?.min(post.last_final_daa);
    if latest_original < close {
        return Err(invalid);
    }
    let last = clock.deadlines(latest_original, end, funded).ok_or(invalid)?;
    let notice = post.notice_until(post.last_final_daa).ok_or(invalid)?;
    let adjudication = post.latest_adjudication_daa(clock).ok_or(invalid)?;
    if notice > first.notice_until || adjudication > funded || last.material_until > funded || last.liability_until > funded {
        return Err(invalid);
    }
    let last_award = match deferred {
        None => None,
        Some(terms) => {
            if DeferredAwardTerms::from_policy(terms.policy_digest, post, funded, terms.economic_depth) != Some(terms)
                || terms.last_award_at(post, post.last_final_daa) != Some(terms.last_award_daa)
            {
                return Err(invalid);
            }
            Some(terms.last_award_daa)
        }
    };
    Ok(PostFinalQuoteBounds {
        latest_original_daa: latest_original,
        last_final_daa: post.last_final_daa,
        last_final_notice_until_daa: notice,
        latest_original_hard_until_daa: last.hard_until,
        latest_post_final_adjudication_daa: adjudication,
        material_until_daa: last.material_until,
        liability_until_daa: last.liability_until,
        last_award_daa: last_award,
    })
}

/// A first EXEC reservation records a debit marker in the claim's epoch field.
/// Keep the actual allocation epoch in the preview presented to the operator.
fn funding_preview_at_parent(
    block: Hash64,
    close_daa: u64,
    debit_epoch: u64,
    selected_epoch: Option<u64>,
    ask: kaspa_consensus_core::palw_bond_budget_v1::PalwBudgetAskV1,
    capital: u64,
) -> Result<serde_json::Value, &'static str> {
    let dedicated = debit_epoch == u64::MAX;
    let epoch = if dedicated { selected_epoch.ok_or("first EXEC debit lacks an allocation epoch")? } else { debit_epoch };
    let mut preview = serde_json::json!({"block":block, "evaluatedAtDaa":close_daa, "allocationEpoch":epoch,
        "rewardSompi":ask.reward_sompi, "minimumLiabilitySompi":ask.liability_sompi.to_string(), "bondCollateralSompi":capital});
    if dedicated {
        preview["firstExecDebit"] = true.into();
    }
    Ok(preview)
}

fn prepare_at_clock<P: Into<Option<Hash64>>>(
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    close_parent: Hash64,
    close_blue: u64,
    close_daa: u64,
    request: RegistrationRequest<P>,
    snapshot: Option<(PalwChainStateV2, u64)>,
    phase: Phase,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_reserved(
        params,
        state,
        preparation,
        rounds,
        close_parent,
        close_blue,
        close_daa,
        request,
        snapshot,
        phase,
        None,
        edge::fixed(),
        |_, _, _| Ok(None),
    )
}

#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
fn prepare_reserved<P: Into<Option<Hash64>>>(
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    close_parent: Hash64,
    close_blue: u64,
    close_daa: u64,
    request: RegistrationRequest<P>,
    snapshot: Option<(PalwChainStateV2, u64)>,
    phase: Phase,
    preloaded: Option<&CloseModel>,
    admission: edge::Admission,
    reserve: impl FnOnce(&serde_json::Value, &[&[u8]], &[u8]) -> Result<Option<serde_json::Value>, Box<dyn std::error::Error>>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let declared_owner = request.declared_owner()?;
    let p2 = params.isolated_gc2_profile_at(close_daa).filter(|p| p.manifest().version == 2);
    let open_daa = phase.open_daa(p2, preparation, request.slot, close_daa)?;
    if let Some(capacity) = p2.and_then(|profile| profile.capacity_at(open_daa)) {
        let round = rounds.exec();
        let first_generation =
            capacity.rules.predecessor_generation.checked_add(1).ok_or("prospective capacity predecessor generation overflows")?;
        if round.role_epoch < first_generation
            || (round.role_epoch == first_generation && Hash64::from_bytes(round.schedule_id) != capacity.rules.first_assignment)
        {
            return Err(Box::new(CourtCapacityRefusal {
                reason: "new capacity requires its selected unsigned successor cohort",
                details: Some(serde_json::json!({"kind":"capacity-successor-pending","openingDaa":open_daa,
                    "actualGeneration":round.role_epoch,"actualAssignment":Hash64::from_bytes(round.schedule_id),
                    "firstGeneration":first_generation,"firstAssignment":capacity.rules.first_assignment,
                    "newSignatureAllowed":false})),
            }));
        }
    }
    let parent = request.parent.into().or_else(|| snapshot.as_ref().map(|_| close_parent)).ok_or("missing authorized close parent")?;
    let decision = state.common_admission_decision(request.accepted).ok_or("missing requested common decision")?;
    let point = state.last_point().ok_or("missing selected parent")?;
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing paid EXEC Court parameters".into());
    };
    if close_daa >= request.deadline_exclusive || rounds.panel().release_from_daa >= request.deadline_exclusive {
        return Err("paid registration deadline must follow the evaluated close and PANEL release start".into());
    }
    let court_limit = bundle.court.max_step_leaf_count();
    if request.max_leaves > court_limit {
        return Err(format!("requested {} trace leaves exceed the Court limit of {}", request.max_leaves, court_limit).into());
    }
    let (difficulty, target) = params.palw_paid_registration_target(close_daa).ok_or("no adopted paid EXEC target")?;
    let ticket_qualified_panel = params.palw_ticket_qualified_panel_active_at(close_daa);
    if ticket_qualified_panel && let Some(fence) = &params.palw_first_lead_t12 {
        check_first_exec_parent(fence, state.bond_budget(), point.daa_score, close_daa)?;
    }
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
        (
            class,
            decision.proposal.artifact_root,
            decision.proposal.descriptor,
            registered.tokenizer_id,
            state
                .effective_admission_receipt_at_cut(class, close_daa, params.palw_current_protocol_cut())
                .filter(|(block, _)| *block == request.accepted)
                .map(|(_, vote)| vote),
        )
    } else {
        #[cfg(not(feature = "private-paid-fixture"))]
        return Err("expected a registered HEX64 opening".into());
        #[cfg(feature = "private-paid-fixture")]
        {
            use qf1::private_paid;
            if !params.private_paid_qf1() {
                return Err("public paid close requires the HEX64 opening".into());
            }
            let class = private_paid::CLASS.parse()?;
            (
                class,
                private_paid::INVENTORY.parse()?,
                private_paid::DESCRIPTOR.parse()?,
                private_paid::TOKENIZER.parse()?,
                state.effective_common_admission(class),
            )
        }
    };
    let quote = match request.quote {
        Quote::Encoded(path) => borsh::from_slice(&read(&path, 4096)?)?,
        Quote::Limits { funding_bond, quote_anchor, valid_from, deadline, limits, price_limits } => Moe2PreDrawQuote {
            funding_bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(funding_bond),
            model: class,
            artifact_root: inventory,
            policy: state.bond_budget().ok_or("missing native bond budget")?.header.policy_digest,
            quote_anchor: quote_anchor
                .or_else(|| snapshot.as_ref()?.0.last_point().map(|p| p.block))
                .ok_or("missing preparation quote anchor")?,
            valid_from,
            deadline,
            limits,
            price_limits,
            plan: Moe2WorkerPlan::Moe3Atoms,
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
            params,
            close_daa,
            open_daa,
            p2.is_some(),
            request.deadline_exclusive,
            quote.deadline,
        )?
    } else {
        None
    };
    let post_final = params
        .palw_post_final_policy_at(close_daa)
        .map(|policy| policy.terms(open_daa, court_policy.ok_or("missing post-Final Court clock")?, quote.limits.max_reward))
        .transpose()?;
    let shared_court = params
        .palw_post_final_policy_at(close_daa)
        .and_then(|policy| policy.deferred_award)
        .filter(|policy| policy.from_daa <= close_daa);
    let prepared_epoch = state.tb1_common_prepared_epoch(preparation)?;
    if let Some(epoch) = prepared_epoch.as_ref() {
        // A P2 owner review names its pre-close source. Quotes and signed
        // EXEC drafts instead use the actual close candidate and its receipts.
        if epoch.has_selected_joint() && !matches!(phase, Phase::Review(_)) {
            admission.check(state, preparation, rounds, close_parent, close_blue, close_daa)?;
            epoch.check_paid_window(params, close_blue, close_daa)?;
        } else if matches!(phase, Phase::Review(_)) {
            epoch.check_paid_window(params, close_blue, close_daa)?;
        } else {
            kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::check_fresh_paid(
                params, state, epoch, close_blue, close_daa,
            )
            .map_err(|why| format!("EXEC admission refused at Blue {close_blue} DAA {close_daa}: {why}"))?;
        }
    }
    let original_capacity_id = prepared_epoch.as_ref().and_then(|epoch| epoch.capacity_policy);
    let deferred_award = shared_court
        .map(|policy| {
            policy.signed_terms(
                params,
                close_daa,
                court_policy.ok_or("missing shared Court clock")?,
                post_final.ok_or("missing post-Final terms")?,
                quote.deadline,
                original_capacity_id,
            )
        })
        .transpose()?;
    if post_final.is_some_and(|terms| rounds.panel().release_from_daa > terms.last_final_daa) {
        return Err("PANEL release starts after the last funded Final".into());
    }
    let mut court_room = if ticket_qualified_panel {
        // Quote all Originals that can still meet the signed Court and funding clocks,
        // including a reward-hold activation between EXEC close and acceptance.
        let deadline_range = court_policy
            .map(|policy| {
                policy
                    .hard_deadline_window(close_daa, request.deadline_exclusive, quote.deadline)
                    .map(|range| (range, range.1 - policy.hard))
                    .ok_or("no funded adjudication window for the signed registration")
            })
            .transpose()?;
        let latest_acceptance = deadline_range.map_or(request.deadline_exclusive - 1, |(_, last)| last);
        // PostFinal is derived above from the adopted policy and authenticated opening.
        // Its payment keeps the original liability rather than waiting for legacy E + Court.
        let post_final_bounds = post_final
            .map(|post| {
                post_final_quote_bounds(
                    court_policy.ok_or("missing post-Final Court clock")?,
                    post,
                    deferred_award,
                    open_daa,
                    close_daa,
                    request.deadline_exclusive,
                    quote.deadline,
                )
            })
            .transpose()?;
        let market_floor = if post_final_bounds.is_some() {
            None
        } else {
            let market_floor =
                kaspa_consensus_core::palw_security_certification_v1::Fow1CertifiedPaymentV1::public_market_clock_floor(
                    &bundle.state,
                    latest_acceptance,
                    request.deadline_exclusive,
                )
                .ok_or("public reward clocks exceed the representable funding horizon")?;
            if quote.deadline < market_floor || quote.deadline == u64::MAX {
                return Err(format!(
                    "paid quote deadline {} must cover the MOE3 market clock floor {market_floor} and have a representable expiry",
                    quote.deadline
                )
                .into());
            }
            Some(market_floor)
        };
        // The raw Court/funding range is also the native close's capacity reservation.
        // Preserve it here and below. PostFinal's additional intake cap is reported
        // separately in postFinalFundingBounds, not used to weaken that reservation.
        let mut preview = serde_json::json!({"block":point.block, "evaluatedAtDaa":close_daa, "quoteDeadline":quote.deadline,
            "latestOriginalForQuoteDaa":latest_acceptance,"marketClockFloorDaa":market_floor});
        if let Some(bounds) = post_final_bounds {
            preview["postFinalFundingBounds"] = serde_json::json!(bounds);
            if deferred_award.is_none() && p2.is_none() {
                preview["immediateAwardClock"] = award_clock::immediate_award_clock(params, &bundle.state, state, close_daa);
            }
        }
        let room = if let Some(((first_hard, last_hard), _)) = deadline_range {
            // This CLI emits a single signed slot. Reserve its service even if every registered slot wins.
            let room = kaspa_consensus_core::palw_state_v2::timed_winner_court_room(
                state,
                &bundle.state,
                class,
                close_daa,
                first_hard,
                last_hard,
            )?;
            preview["hardDeadlineRangeInclusive"] = serde_json::json!([first_hard, last_hard]);
            room
        } else {
            kaspa_consensus_core::palw_state_v2::winner_court_bucket_room(state, &bundle.state, class, close_daa, quote.deadline)?
        };
        preview["roomBeforeRegistration"] = serde_json::json!(room);
        Some(preview)
    } else {
        None
    };
    let cold;
    let artifact = if let Some(model) = preloaded {
        if request.hex64.is_none()
            || model.genesis != params.genesis.hash
            || model.decision != request.accepted
            || model.path != request.artifact
            || !selected_registration_inventory(state, class, inventory)
        {
            return Err("preloaded model differs from selected registration".into());
        }
        model.check_file()?;
        &model.artifact
    } else if request.hex64.is_some() {
        if !selected_registration_inventory(state, class, inventory) {
            return Err("selected registration class differs from its inventory".into());
        }
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        let (model, acquired) =
            registered_artifact::open_for_stage(request.artifact.as_deref(), network, class, inventory, FetchStage::PaidRegistration)?;
        // A P2 Review is unsigned; its caller reopens its exact selected header before sealing.
        // An actual close or close quote must restart from a fresh candidate after remote I/O.
        if acquired && !matches!(phase, Phase::Review(_)) {
            return Err(crate::paid_hex64::ModelFetchPending::refresh().into());
        }
        cold = model;
        &cold
    } else {
        #[cfg(not(feature = "private-paid-fixture"))]
        return Err("expected a registered HEX64 opening".into());
        #[cfg(feature = "private-paid-fixture")]
        {
            cold = misaka_palw_tir_exec::node::TirArtifactV1::open(
                request.artifact.as_deref().ok_or("private QF1 fixture requires its artifact")?,
            )?;
            &cold
        }
    };
    let funder = match phase {
        Phase::Review(_) | Phase::Inspect(_) | Phase::InspectOrdinary(_) => None,
        Phase::AtClose(_) => Some(ml_dsa_87::generate_key_pair(seed(
            request.funder_seed.as_deref().ok_or("paid close requires funder authorization")?,
        )?)),
    };
    let bond = state.bond(&quote.funding_bond).ok_or("missing funding bond")?;
    if funder.as_ref().is_some_and(|f| bond.pubkey.as_slice() != f.verification_key.as_slice()) {
        return Err("funding bond key differs".into());
    }
    let input = read(&request.job, 32 << 10)?;
    let tokenizer_bytes = read(&request.tokenizer, 32 << 20)?;
    let mut panel_directions = Vec::new();
    #[cfg(feature = "private-paid-fixture")]
    let prompt;
    let (mut decoder, frame, ids);
    let gc2_profile = params.isolated_gc2_profile_at(close_daa);
    if gc2_profile.is_some() && request.hex64.is_none() {
        return Err("GC2 requires a registered numerical model".into());
    }
    let mut gc2_base = None;
    let mut winner_material = None;
    let (mode, job_tokens, vocab, max_positions, policy, program) = if let Some(opening) = request.hex64 {
        use kaspa_consensus_core::palw_tb1::{mad2_admission::registration::*, moe2_exec_close::BALLOT_PROGRAM_TAG};
        let short_freeze = match prepared_epoch.as_ref().and_then(|epoch| epoch.capacity_policy) {
            Some(id) => {
                params
                    .palw_tb1_stage_capacity_policy()
                    .filter(|p| p.id() == id)
                    .ok_or("unrecognized capacity policy at PREPARED")?
                    .short_freeze
            }
            None => false,
        };
        kaspa_consensus_core::palw_tb1::qualification::check_original_window(
            rounds.exec().close_blue_score,
            close_daa,
            rounds.exec().release_from_daa,
            rounds.exec().deadline_exclusive_daa,
            rounds.panel().close_blue_score,
            short_freeze,
        )?;
        let (prepared, prep_daa) = match snapshot {
            Some(snapshot) => snapshot,
            None => preparation_snapshot(params, &opening, preparation)?,
        };
        let prep_parent = prepared.last_point().ok_or("missing preparation parent")?.block;
        let prepared_class = prepared.class(&class).ok_or("model was not registered at preparation")?;
        kaspa_consensus_core::palw_tb1::moe2_exec_close::check_quote_window(&quote, prep_parent, prep_daa)?;
        kaspa_consensus_core::palw_tb1::moe2_exec_close::check_registered_quote(
            &quote,
            prepared_class.artifact_root,
            prepared_class.registered_daa,
        )?;
        let cut = params.palw_current_protocol_cut();
        if prepared.effective_admission_receipt_at_cut(class, prep_daa, cut) != Some((request.accepted, decision))
            || !prepared.model_mining_authorized_at_cut(class, prep_daa, cut)
            || prepared.moe3_market(class).is_none()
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
                || before.block != recovery.block
                || !before.matches_paid_rounds(rounds, &policy)
                || !recovery.matches_paid_rounds(rounds, &policy)
            {
                return Err("selected preparation differs from its successor schedule or Ready cuts".into());
            }
            policy
        };
        if state.moe3_market(class).is_none()
            || !(quote.valid_from..=quote.deadline).contains(&close_daa)
            || kaspa_consensus_core::palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1(&tokenizer_bytes) != tokenizer
        {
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
        if artifact.inventory_root()? != (inventory, decoder.spec.inventory_leaves) || artifact.class()?.class_id(&inventory) != class
        {
            return Err("artifact differs from the registered model".into());
        }
        artifact.check_weights_unmodified()?;
        ids = if let Some(model) = preloaded {
            if model.input != input || model.tokenizer != tokenizer_bytes {
                return Err("job or tokenizer changed after model warmup".into());
            }
            model.tokens.clone()
        } else {
            misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer_bytes)?
                .encode_without_specials(std::str::from_utf8(&input)?)?
        };
        if ticket_qualified_panel {
            let registered = state.tir_class_v1(&class).ok_or("missing registered winner program")?;
            winner_material = Some(kaspa_consensus_core::palw_tb1::winner_capacity::check_registered_winner(
                params,
                &decoder,
                u32::try_from(ids.len())?,
                &wire,
                &registered.program,
                court_policy,
                params.palw_local_evidence_policy_at(close_daa),
                params.palw_split_filing_policy_at(close_daa),
            )?);
        }
        let source_digest = Hash64::from_bytes(*blake2b_simd::blake2b(&input).as_array());
        let mode = Qf1Use::RegisteredHex64 {
            deferred_award,
            post_final,
            split_filing_policy: params.palw_split_filing_policy_at(close_daa),
            local_evidence_policy: params.palw_local_evidence_policy_at(close_daa),
            court_policy,
            ticket_qualified_panel,
            decoder: &decoder,
            frame: &frame,
            accepted: request.accepted,
            source_digest,
        };
        let program = [BALLOT_PROGRAM_TAG.as_slice(), descriptor.as_byte_slice(), wire.as_slice()].concat();
        (mode, ids.as_slice(), decoder.vocab, decoder.max_positions, policy, program)
    } else {
        #[cfg(not(feature = "private-paid-fixture"))]
        return Err("expected a registered HEX64 opening".into());
        #[cfg(feature = "private-paid-fixture")]
        {
            use misaka_palw_remote::tb1_exposure::qf1::Qf1Prompt;
            let instance = misaka_palw_sdk::qf1_local::bind(artifact)?;
            let id = instance.identity();
            if (id.class, id.inventory, id.descriptor, id.tokenizer) != (class, inventory, descriptor, tokenizer) {
                return Err("held real model differs from the isolated paid profile".into());
            }
            prompt = Qf1Prompt::from_registered_tokenizer(
                &tokenizer_bytes,
                tokenizer,
                descriptor,
                std::str::from_utf8(&input)?,
                32 << 20,
                32 << 10,
            )?;
            let (layout, metadata): (Vec<u8>, qf1::ReadoutMetadata) = borsh::from_slice(&instance.program_disclosure()?)?;
            let program = kaspa_consensus_core::palw_tb1::moe2_exec_close::ballot_program_payload(
                descriptor,
                &borsh::from_slice(&layout)?,
                &metadata,
            )?;
            (
                Qf1Use::PrivatePaid { prompt: &prompt, accepted: request.accepted },
                prompt.job_tokens(),
                qf1::VOCAB,
                qf1::CONTEXT,
                quote.policy.as_bytes(),
                program,
            )
        }
    };
    let owner = match phase {
        Phase::Inspect(_) | Phase::InspectOrdinary(_) => None,
        _ => Some(ml_dsa_87::generate_key_pair(seed(&request.owner_seed)?)),
    };
    let owner_public = match phase {
        Phase::InspectOrdinary(key) => key.clone(),
        Phase::Inspect(opening) => {
            let (context, _, _) = opening.parts()?;
            let row = kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration::inspect_context(&context)
                .map_err(|_| "invalid retained P2 owner context")?;
            ml_dsa_87::MLDSA87VerificationKey::new(*row.owner)
        }
        _ => owner.as_ref().ok_or("missing registration owner")?.verification_key.clone(),
    };
    if declared_owner.is_some_and(|expected| expected.as_slice() != owner_public.as_slice()) {
        return Err("registration public owner differs from its original authority".into());
    }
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
        terms.gc2_registration_preimage(
            profile,
            preparation,
            rounds,
            &owner_public,
            max_positions as usize,
            &artifact.class()?,
            gc2_base.as_deref().ok_or("missing GC2 registered base")?,
        )?
    } else {
        terms.registration_preimage(preparation, rounds, &owner_public, max_positions as usize)?
    };
    let mut p2_demand = None;
    let mut reserved_material_bytes = None;
    let winner_stage_masses = if let Some((base_bytes, direct)) = winner_material {
        use kaspa_consensus_core::palw_tb1::winner_capacity;
        let signed = kaspa_consensus_core::palw_gc2::registration::split_wrapper(&context)
            .map_err(|_| "invalid GC2 winner stock contract")?
            .map(|(_, terms)| terms);
        let mut bytes = kaspa_consensus_core::palw_gc2::registration::with_fault_stock(base_bytes, signed)?;
        let clocked = matches!(terms.qf1, Some(Qf1Use::RegisteredHex64 { court_policy: Some(_), .. }));
        let tokens = u32::try_from(job_tokens.len())?;
        if clocked {
            if gc2_profile.is_some() {
                winner_capacity::check_supplier_original_mass_gc2(params, context.len(), tokens, close_daa)?;
            } else {
                winner_capacity::check_supplier_original_mass(params, context.len(), close_daa)?;
            }
        }
        let mut stages = if gc2_profile.is_some() {
            winner_capacity::winner_contract_stage_masses_gc2(params, context.len(), tokens, request.max_leaves, clocked)?
        } else {
            winner_capacity::winner_contract_stage_masses(params, context.len(), tokens, request.max_leaves, clocked)?
        }
        .to_vec();
        if let Some(Qf1Use::RegisteredHex64 { decoder, court_policy: Some(policy), .. }) = terms.qf1 {
            let rate =
                if gc2_profile.is_some() { winner_capacity::winner_service_rate_gc2 } else { winner_capacity::winner_service_rate };
            let mut demand = rate(
                params,
                context.len(),
                tokens,
                request.max_leaves,
                policy,
                direct,
                params.palw_split_filing_policy_at(close_daa),
            )?;
            if shared_court.is_some()
                && params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.original_window && Some(p.id()) == original_capacity_id)
            {
                stages.extend(demand.include_shared_worker_groups(params, context.len(), tokens)?);
            }
            let capacity = params.palw_winner_service_capacity_at(close_daa).ok_or("no adopted Court service capacity")?;
            let (first_hard, last_hard) = policy
                .hard_deadline_window(close_daa, request.deadline_exclusive, quote.deadline)
                .ok_or("no funded service window")?;
            if p2.is_some() && !matches!(phase, Phase::Review(_)) {
                let registration = kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration::inspect_context(&context)
                    .map_err(|_| "invalid P2 unsigned registration context")?;
                let actual_program = program.get(8 + 64..).ok_or("missing P2 program disclosure")?;
                let preview = kaspa_consensus_core::palw_state_v2::gc2_panel_v2::preview_exec_reservation_v2(
                    params,
                    state,
                    close_blue,
                    close_daa,
                    request.slot,
                    &registration,
                    actual_program,
                    rounds.exec(),
                    base_bytes,
                    demand,
                    first_hard,
                    last_hard,
                )
                .map_err(|cause| -> Box<dyn std::error::Error> {
                    if cause.kind() == std::io::ErrorKind::WouldBlock {
                        Box::new(CourtCapacityRefusal {
                            reason: "complete selected P2 demand is not yet available",
                            details: Some(serde_json::json!({"kind":"p2-population-pending", "stateAt":point.block,
                                "stateDaa":point.daa_score,"evaluatedAtDaa":close_daa,"cause":cause.to_string(),
                                "completePopulationVerified":false,"newSignatureAllowed":false})),
                        })
                    } else {
                        Box::new(cause)
                    }
                })?
                .ok_or("P2 demand preview did not select the adopted profile")?;
                // The native owner adds fault storage after all population
                // replays and metadata. Pass base_bytes above to add it once.
                bytes = preview.material_bytes;
                demand = preview.service;
                p2_demand = Some(preview);
            }
            let prospective = shared_court.is_some()
                && params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.original_window && Some(p.id()) == original_capacity_id);
            let close_bound =
                if prospective { params.palw_prospective_court_close_bound(state, close_blue, close_daa)? } else { None };
            let partition = if close_bound.is_some() { None } else { params.palw_shared_winner_mass_at(close_daa) };
            let capacity = state.winner_service_room_at(close_blue, close_daa, capacity, partition)?;
            if let Some(shared) = shared_court {
                let (period, width) = shared.marker_calendar(params, policy)?;
                let periodic = if prospective {
                    let stages = kaspa_consensus_core::palw_tb1::winner_capacity::PeriodicCourtStages::from_signed(
                        policy,
                        params.palw_local_evidence_policy_at(close_daa).ok_or("missing local Court bounds")?,
                        params.palw_split_filing_policy_at(close_daa).ok_or("missing split Court bounds")?,
                        post_final.ok_or("missing post-Final terms")?,
                    )?;
                    Some((stages, first_hard))
                } else {
                    None
                };
                if let Some(room) = court_room.as_mut() {
                    room["nativeAggregateInput"] = serde_json::json!({"candidateBlue":close_blue,"candidateDaa":close_daa,
                        "stockBytes":bytes,"lastHard":last_hard,"service":demand,"period":period,"width":width,
                        "plannedClose":close_bound,"stages":periodic.map(|(s,h)|serde_json::json!({
                            "notice":s.notice,"windows":s.windows,"markers":s.markers,"firstHard":h}))});
                }
                if p2.is_some() && kaspa_consensus_core::palw_gc2::shared_court_schedule::selected(params, open_daa) {
                    let phases = state
                        .preview_shared_court_admission(
                            close_blue,
                            close_daa,
                            capacity,
                            bytes,
                            &[(last_hard, demand, period, width)],
                            &[periodic],
                            close_bound,
                        )
                        .map_err(court_capacity_error)?;
                    let room = court_room.as_mut().ok_or("missing winner Court capacity preview")?;
                    room["sharedCourtPhases"] = serde_json::json!(phases);
                    room["newReservedStockBytes"] = serde_json::json!(bytes);
                } else {
                    state
                        .admit_shared_winner_service(close_daa, last_hard, demand, capacity, period, width)
                        .map_err(court_capacity_error)?;
                    if periodic.is_some() {
                        state
                            .plan_court_phases(close_blue, close_daa, period, width, &[periodic], close_bound)
                            .map_err(court_capacity_error)?;
                    }
                }
            } else if params.palw_split_filing_policy_at(close_daa).is_some() {
                state.check_exclusive_winner_service_vector(close_daa, last_hard, demand, capacity).map_err(court_capacity_error)?;
            } else {
                state.check_winner_service_vector(close_daa, last_hard, demand, capacity).map_err(court_capacity_error)?;
            }
            let room = court_room.as_mut().ok_or("missing winner Court capacity preview")?;
            let local = params.palw_local_evidence_policy_at(close_daa);
            let applied = decoder
                .winner_storage_policy(tokens, Some(policy), local)?
                .ok_or("missing Court storage terms for signed registration")?;
            if let Some(terms) = post_final {
                room["postFinalTerms"] = serde_json::json!(terms);
            }
            if let Some(terms) = deferred_award {
                room["deferredAwardTerms"] = serde_json::json!(terms);
            }
            room["signedClock"] = kaspa_consensus_core::palw_user_views_v1::winner_signed_clock_json(policy);
            room["localEvidencePolicy"] = serde_json::json!(local);
            room["reservedEvidenceBytes"] = serde_json::json!(applied.evidence_bytes);
            if let Some(split) = params.palw_split_filing_policy_at(close_daa) {
                room["splitFilingPolicy"] = serde_json::json!(split);
                room["splitFilingReservedBytes"] = serde_json::json!(split.reserved_bytes()?);
                room["splitFilingTurnsPerClaim"] =
                    serde_json::json!(u64::from(split.cases_per_claim) * u64::from(split.witness_bytes.div_ceil(split.chunk_bytes)));
            }
            room["modelInventoryRoot"] = serde_json::json!(inventory);
            room["reservedNativeBytesPerMarker"] = serde_json::json!(demand.included_byte_limit());
            room["availableNativeBytesPerMarker"] = serde_json::json!(capacity.included_byte_limit());
            room["serviceDemandPerDaa"] = serde_json::json!(demand);
            room["serviceCapacityPerDaa"] = serde_json::json!(capacity);
        }
        reserved_material_bytes = Some(bytes);
        // A pre-fence Original keeps its signed stock limit even if it closes after the fence.
        let stock = params
            .palw_winner_material_stock_at(close_daa)
            .map(|total| court_policy.map_or(total, |signed| total.min(signed.network_stock_bytes)));
        state.check_winner_material_stock(close_daa, std::iter::once(bytes), stock).map_err(|reason| {
            let mut refusal = court_capacity_error(reason);
            if let Some(capacity) = refusal.downcast_mut::<CourtCapacityRefusal>() {
                let totals = state.winner_work_material_totals(close_daa);
                capacity.details = Some(serde_json::json!({"stateAt":point.block,"stateDaa":point.daa_score,
                    "evaluatedAtDaa":close_daa,"requestedBytes":bytes,"limitBytes":stock,
                    "unassignedBytes":totals.as_ref().ok().map(|(n,_)|n.to_string()),
                    "assignedBytes":totals.as_ref().ok().map(|(_,n)|n.to_string()),
                    "retryCondition":"a new authenticated selected state must admit the unchanged original terms"}));
            }
            refusal
        })?;
        Some(stages)
    } else {
        None
    };
    let key = registration_key(&context);
    // The close hash will only exist after inclusion. Use the pinned parent as
    // a scratch reservation namespace; no resulting reservation ID leaves this preview.
    let funding_preview = if ticket_qualified_panel {
        let (capital, ask) = quote
            .budget_ask_at(params, state, close_daa)
            .map_err(|reason| format!("paid registration funding terms refused: {reason:?}"))?;
        if post_final.is_some_and(|terms| ask.liability_sompi < u128::from(terms.miner_liability_sompi)) {
            return Err("funding quote does not cover the post-Final Miner liability".into());
        }
        let mut budget = state.bond_budget().ok_or("missing native bond budget")?.clone();
        let policy = &bundle.state.bond_budget().ok_or("missing native budget policy")?.policy;
        let slot = Moe2ExecSlot { registration: key, slot: request.slot, close: close_parent, close_daa, quote };
        let epoch = slot
            .reserve_budget(&mut budget, policy, capital, ask, &mut Vec::new())
            .map_err(|reason| format!("paid registration has insufficient or unavailable budget: {reason:?}"))?;
        Some(funding_preview_at_parent(point.block, close_daa, epoch, budget.header.allocation.map(|e| e.index), ask, capital)?)
    } else {
        None
    };
    let owner_domain =
        if gc2_profile.is_some() { kaspa_consensus_core::palw_gc2::registration::SIGNATURE_DOMAIN } else { REGISTRATION_DOMAIN };
    if let Phase::Review(source) = phase {
        let disclosure = program.get(8 + 64..).ok_or("missing enrolled model disclosure")?;
        let unsigned = p2_opening::Review::new(source, &context, disclosure)?;
        return Ok(serde_json::to_value(unsigned)?);
    }
    let funding_ref = Moe2ExecSlot::consent_ref(key, request.slot);
    let mut closure = Tb1MiningClosure {
        round: *rounds.exec(),
        qual_root: rounds.exec_qual(),
        consumer_set_root: [0; 64],
        policy_root: terms.policy,
    };
    // The consensus encoder supplies the exact dimensions. These deliberately
    // invalid placeholders are used only by the unsigned native mass quote and
    // are never exposed as a packet or admitted as a signature.
    let placeholder = ml_dsa_87::MLDSA87Signature::new([0; 4627]);
    let public_signature = match phase {
        Phase::AtClose(Some(opening)) | Phase::Inspect(opening) => Some(opening.verified_signature(&context, &program)?),
        _ => None,
    };
    let unsigned_row = SignedExecRegistration {
        context: &context,
        owner_signature: public_signature.as_ref().unwrap_or(&placeholder),
        slot: request.slot,
        funding_ref,
        quote_consent: Some(&placeholder),
    };
    let unsigned_close = ExecCloseCarrier::encode_signed_batch(
        &mut closure,
        preparation,
        Hash64::from_bytes(rounds.commitment()),
        &[unsigned_row],
        1,
        params.max_block_mass as usize,
    )
    .map_err(|e| format!("invalid unsigned paid close dimensions: {e:?}"))?;
    // HEX64 binds request.parent to the reviewed close parent above. Older offline
    // requests retain their explicitly supplied freeze parent.
    let freeze = closure.commitment(parent);
    let payees = kaspa_consensus_core::palw_tb1::panel_payee::verify_payloads(
        state,
        &rounds.exec().chain_id,
        &freeze,
        close_daa,
        panel_directions.iter().map(|(bytes, _)| bytes.as_slice()),
    )?;
    let config = Config::new(params.clone());
    let mut checked_fees = vec![request.close_funding.clone(), request.program_funding.clone()];
    checked_fees.extend(panel_directions.iter().map(|(_, fee)| fee.clone()));
    crate::paid_hex64::check_fee_inputs(state, &checked_fees)?;
    let mut fee_quotes = vec![
        quote_fee(&config, "exec-close", &request.close_funding, &unsigned_close)?,
        quote_fee(&config, "program", &request.program_funding, &program)?,
    ];
    for (payload, funding) in &panel_directions {
        fee_quotes.push(quote_fee(&config, "retained-panel-direction", funding, payload)?);
    }
    let mut report = serde_json::json!({"point":point.block,"freezeParent":parent,"freeze":Hash64::from_bytes(closure.commitment(parent)),
        "registrationKey":Hash64::from_bytes(key),"fundingConsent":Hash64::from_bytes(funding_ref),"slot":request.slot,
        "class":class,"descriptor":descriptor,"candidateBlue":close_blue,"candidateDaa":close_daa,
        "feeQuotes":fee_quotes,"signatures":0,"privateKeyReads":if matches!(phase,Phase::Inspect(_) | Phase::InspectOrdinary(_)){Some(0u8)}else{None},
        "fundsCommitted":false,"difficultySnapshot":difficulty,"targetHex":faster_hex::hex_string(&target),
        "executorActor":kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&owner_public),
        "requiresPanelPayees":requires_panel_payees,"ticketQualifiedPanel":ticket_qualified_panel});
    if let Some(preview) = funding_preview {
        report["fundingAtParent"] = preview;
    }
    if let Some(preview) = p2_demand {
        report["p2ReservationDemand"] = serde_json::to_value(preview)?;
        report["completeP2PopulationVerified"] = serde_json::json!(true);
    }
    report["reservedWorkMaterialBytes"] = serde_json::json!(reserved_material_bytes);
    if let Some(room) = court_room {
        report["courtBucketAtParent"] = room;
    }
    if let Some((bytes, _)) = winner_material {
        let (unassigned, assigned) = state.winner_work_material_totals(close_daa)?;
        report["nonContextualMassByStage"] = serde_json::json!(
            winner_stage_masses
                .unwrap()
                .into_iter()
                .map(|(stage, compute, transient)| {
                    serde_json::json!({"stage":stage,"computeMass":compute,"transientMass":transient,
                "nativeEstimatedBytes":transient / kaspa_consensus_core::constants::TRANSIENT_BYTE_TO_MASS_FACTOR})
                })
                .collect::<Vec<_>>()
        );
        report["maximumWorkMaterialBytes"] = serde_json::json!(bytes);
        report["workMaterialAtParent"] = serde_json::json!({"block":point.block,"daa":point.daa_score,"evaluatedAtDaa":close_daa,
            "unassignedBytes":unassigned.to_string(),"assignedBytes":assigned.to_string()});
    }
    if matches!(phase, Phase::InspectOrdinary(_)) {
        check_fresh_final(params, state, preparation, rounds, close_blue, close_daa, &context)?;
        return Ok(report);
    }
    if let Phase::Inspect(opening) = phase {
        report["p2OpeningDigest"] = serde_json::json!(blake2b_simd::blake2b(&serde_json::to_vec(opening)?).to_hex().to_string());
        return Ok(report);
    }
    if let Some(model) = preloaded {
        model.check_file()?;
    }
    let retained: Vec<_> = panel_directions.iter().map(|(payload, _)| payload.as_slice()).collect();
    if let Some(saved) = reserve(&report, &retained, &context)? {
        return Ok(saved);
    }
    let signature = match phase {
        Phase::Review(_) | Phase::Inspect(_) | Phase::InspectOrdinary(_) => unreachable!("unsigned phases returned before signing"),
        Phase::AtClose(Some(opening)) => opening.verified_signature(&context, &program)?,
        Phase::AtClose(None) => {
            ml_dsa_87::sign(&owner.as_ref().ok_or("missing registration owner")?.signing_key, &key, owner_domain, randomness()?)
                .map_err(|_| "owner signature")?
        }
    };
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
    let close = ExecCloseCarrier::encode_signed_batch(
        &mut closure,
        preparation,
        Hash64::from_bytes(rounds.commitment()),
        &[row],
        1,
        params.max_block_mass as usize,
    )
    .map_err(|e| {
        format!("invalid signed paid close: {e:?}, context bytes {}, block mass limit {}", context.len(), params.max_block_mass)
    })?;
    if closure.commitment(parent) != freeze {
        return Err("signed EXEC changed the reviewed PANEL freeze".into());
    }
    let mut transactions = vec![fund(&config, request.close_funding, close)?, fund(&config, request.program_funding, program)?];
    for (payload, funding) in panel_directions {
        transactions.push(fund(&config, funding, payload)?);
    }
    check_funded_quotes(&transactions, &fee_quotes)?;
    report["transactions"] = serde_json::json!(transactions);
    report["panelPayees"] = serde_json::json!(
        payees
            .iter()
            .map(|(actor, bond, payout)| serde_json::json!({"actor":actor,"bond":bond.0,"payout":payout}))
            .collect::<Vec<_>>()
    );
    report.as_object_mut().expect("registration report object").remove("privateKeyReads");
    report.as_object_mut().expect("registration report object").remove("signatures");
    report["fundsCommitted"] = serde_json::json!(false);
    Ok(report)
}

fn quote_fee(
    config: &Config,
    purpose: &str,
    funding: &Funding,
    payload: &[u8],
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let entry = kaspa_consensus_core::tx::UtxoEntry::new(
        funding.output.value,
        funding.output.script_public_key.clone(),
        funding.accepting_daa,
        false,
    );
    let quote = kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
        config,
        funding.point,
        &entry,
        payload,
        funding.approved_fee_cap(),
        0,
    )?;
    Ok(serde_json::json!({"purpose":purpose,"fundingOutpoint":funding.point,"inputSompi":funding.output.value,
        "acceptingDaa":funding.accepting_daa,"scriptPublicKey":funding.output.script_public_key,"payloadBytes":payload.len(),
        "feeSompi":quote.fee_sompi,"feeCapSompi":funding.approved_fee_cap(),"changeSompi":quote.change_sompi,
        "computeMass":quote.compute_mass,"transientMass":quote.transient_mass,"storageMass":quote.storage_mass}))
}

fn check_funded_quotes(
    transactions: &[kaspa_rpc_core::RpcTransaction],
    quotes: &[serde_json::Value],
) -> Result<(), Box<dyn std::error::Error>> {
    if transactions.len() != quotes.len() {
        return Err("funded registration differs from unsigned fee quote count".into());
    }
    for (tx, quote) in transactions.iter().zip(quotes) {
        let expected: TransactionOutpoint = serde_json::from_value(quote["fundingOutpoint"].clone())?;
        let [input] = tx.inputs.as_slice() else {
            return Err("funded registration changes quoted input count".into());
        };
        let [output] = tx.outputs.as_slice() else {
            return Err("funded registration changes quoted output count".into());
        };
        if TransactionOutpoint::from(input.previous_outpoint) != expected
            || Some(output.value) != quote["changeSompi"].as_u64()
            || Some(tx.payload.len() as u64) != quote["payloadBytes"].as_u64()
            || serde_json::to_value(&output.script_public_key)? != quote["scriptPublicKey"]
        {
            return Err("funded registration differs from exact unsigned carrier fee quote".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod assignment_intent_tests {
    use super::*;

    #[test]
    fn first_exec_quote_waits_for_activation_but_rejects_a_missing_selected_checkpoint() {
        use kaspa_consensus_core::palw_bond_budget_v1::first_lead::{ExecHistory, Testnet12Fence};
        let prior = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let activation_daa = 33_520;
        let fence = Testnet12Fence {
            genesis: prior.genesis.hash,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            activation_daa,
            openings: [None; 7],
            exec_history: Some(ExecHistory {
                through_daa: activation_daa - 1,
                selected_block: Hash64::from_u64_word(1),
                census: Hash64::from_u64_word(2),
                unused_mask: 1,
            }),
        };
        check_first_exec_parent(&fence, None, activation_daa - 1, activation_daa - 1).unwrap();
        let pending = check_first_exec_parent(&fence, None, activation_daa - 1, activation_daa).unwrap_err();
        assert!(pending.is::<AllocationPending>());
        let invalid = check_first_exec_parent(&fence, None, activation_daa, activation_daa + 1).unwrap_err();
        assert!(!invalid.is::<AllocationPending>());
    }

    #[test]
    fn first_exec_preview_reports_real_epoch_without_changing_ordinary_preview() {
        let block = Hash64::from_u64_word(9);
        let ask = kaspa_consensus_core::palw_bond_budget_v1::PalwBudgetAskV1 {
            reward_sompi: 1000,
            liability_sompi: 1200,
            ..Default::default()
        };
        let ordinary = funding_preview_at_parent(block, 68, 2, Some(2), ask, 10_000).unwrap();
        assert_eq!(
            ordinary,
            serde_json::json!({"block":block, "evaluatedAtDaa":68, "allocationEpoch":2,
            "rewardSompi":1000, "minimumLiabilitySompi":"1200", "bondCollateralSompi":10_000})
        );
        let mut first = funding_preview_at_parent(block, 68, u64::MAX, Some(2), ask, 10_000).unwrap();
        assert_eq!(first.as_object_mut().unwrap().remove("firstExecDebit"), Some(serde_json::json!(true)));
        assert_eq!(first, ordinary);
        assert!(funding_preview_at_parent(block, 68, u64::MAX, None, ask, 10_000).is_err());
    }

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

    fn registration_input(id: Hash64) -> serde_json::Value {
        let fee = serde_json::json!({"point":TransactionOutpoint::new(id, 3),
            "output":{"value":123,"scriptPublicKey":"000051"},"accepting_daa":9,"payer_seed":"payer","fee_cap":4});
        serde_json::json!({"hex64":{"base":"base","frame":"frame"},
            "artifact":"model","tokenizer":"tok","job":"job","quote":"signed-quote","owner_seed":"owner",
            "funder_seed":"funder","accepted":id,"beneficiary":id,"accounting":id,"nonce":vec![1u8; 32],
            "slot":2,"decode_limit":1,"max_leaves":8,"deadline_exclusive":100,"close_funding":fee,"program_funding":fee})
    }

    #[test]
    fn one_shot_close_requires_hex64_except_for_explicit_private_fixture() {
        use kaspa_consensus_core::{
            config::params::palw_t12_shipped_params, palw_g14_gates_v1::palw_private_paid_qf1_genesis_for_ids,
        };
        let id = Hash64::from_u64_word(1);
        let mut input = registration_input(id);
        input["parent"] = serde_json::json!(id);
        let mut params = palw_t12_shipped_params();
        assert!(parse_close_request(&params, &serde_json::to_vec(&input).unwrap()).is_ok());
        input.as_object_mut().unwrap().remove("hex64");
        let bytes = serde_json::to_vec(&input).unwrap();
        assert!(serde_json::from_slice::<RegistrationRequest>(&bytes).is_ok());
        assert!(parse_close_request(&params, &bytes).is_err());
        assert!(RegistrationIntent::from_bytes(&bytes).is_err());

        params.genesis = palw_private_paid_qf1_genesis_for_ids(&params.genesis, id, Hash64::from_u64_word(2)).unwrap();
        assert!(params.private_paid_qf1());
        assert_eq!(parse_close_request(&params, &bytes).is_ok(), cfg!(feature = "private-paid-fixture"));
    }

    #[test]
    fn only_assignment_intent_can_omit_the_close_parent() {
        let id = Hash64::from_u64_word(1);
        let mut input = registration_input(id);
        assert!(serde_json::from_value::<RegistrationRequest>(input.clone()).is_err());
        let discovered = serde_json::from_value::<RegistrationRequest<Option<Hash64>>>(input.clone()).unwrap();
        assert_eq!(discovered.parent, None);
        input["parent"] = serde_json::json!(id);
        assert_eq!(serde_json::from_value::<RegistrationRequest>(input.clone()).unwrap().parent, id);
        assert_eq!(serde_json::from_value::<RegistrationRequest<Option<Hash64>>>(input.clone()).unwrap().parent, Some(id));
        assert_eq!(serde_json::from_value::<RegistrationRequest>(input.clone()).unwrap().artifact, Some("model".into()));
        input.as_object_mut().unwrap().remove("artifact");
        assert!(serde_json::from_value::<RegistrationRequest>(input.clone()).unwrap().artifact.is_none());
        let intent = RegistrationIntent::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(intent.0.artifact.is_none());
        assert!(intent.check_quote_authority(false).is_err());
        assert!(intent.check_quote_authority(true).is_err());
        input["owner_verification_key"] = serde_json::json!("ff".repeat(2592));
        let public = RegistrationIntent::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(public.check_quote_authority(false).is_ok());
        input["p2_opening"] = serde_json::json!("future-opening.json");
        let p2 = RegistrationIntent::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(p2.check_quote_authority(false).is_err());
        assert!(p2.check_quote_authority(true).is_ok());
        input["owner_verification_key"] = serde_json::json!("ff");
        assert!(RegistrationIntent::from_bytes(&serde_json::to_vec(&input).unwrap()).is_err());
        // Without a selected MAD2 decision there is no network acquisition or payer-key read.
        assert!(!intent.warm_model(&kaspa_consensus_core::config::params::DEVNET_PARAMS, &PalwChainStateV2::genesis(), 10).unwrap());
        assert!(
            intent.preload(&kaspa_consensus_core::config::params::DEVNET_PARAMS, &PalwChainStateV2::genesis(), 10).unwrap().is_none()
        );
    }

    #[test]
    fn registration_fee_quote_uses_native_dimensions_without_opening_a_payer_key() {
        let dir = tempfile::tempdir().unwrap();
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[3; 64]);
        let authority = |cap| {
            serde_json::from_value::<Funding>(serde_json::json!({
            "point":TransactionOutpoint::new(Hash64::from_u64_word(71),3),
            "output":{"value":10_000_000,"scriptPublicKey":script},"accepting_daa":9,
            "payer_seed":dir.path().join("must-not-be-opened"),"fee_cap":cap}))
            .unwrap()
        };
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let small = quote_fee(&config, "program", &authority(1_000_000), &vec![0; 2000]).unwrap();
        let large = quote_fee(&config, "program", &authority(1_000_000), &vec![0; 3000]).unwrap();
        assert!(large["feeSompi"].as_u64().unwrap() > small["feeSompi"].as_u64().unwrap());
        let fee = small["feeSompi"].as_u64().unwrap();
        assert!(quote_fee(&config, "program", &authority(fee - 1), &vec![0; 2000]).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        assert_eq!(small["inputSompi"].as_u64().unwrap() - small["changeSompi"].as_u64().unwrap(), fee);
    }
}

#[cfg(test)]
mod post_final_quote_bounds_tests {
    use super::post_final_quote_bounds;
    use kaspa_consensus_core::{
        Hash64,
        palw_tb1::{
            exec_registration::{DeferredAwardPolicy, DeferredAwardTerms, PostFinalPolicy, PostFinalTerms},
            winner_clock::Policy,
        },
    };

    const OPEN: u64 = 2781;
    const END: u64 = 171624;
    const FUNDED: u64 = 171745;

    // Public policy values retained by the actual blue-5564/DAA-2781 refusal.
    // No key, signature, transaction, node state or successful Claim is fabricated.
    fn clock() -> Policy {
        Policy {
            from_daa: 1972,
            notice: 320,
            hard: 168778,
            material: 168900,
            liability: 168900,
            data: 140926,
            reexecution: 3520,
            filing: 23502,
            adjudication: 214,
            inclusion: 40,
            daa_per_service_unit: 41,
            replay_units_per_daa: 4994136943,
            network_stock_bytes: 671088640,
            evidence_bytes: 9939228,
            source_body_bytes: 500000,
            max_position_tiles: 20800,
        }
    }

    fn policy() -> PostFinalPolicy {
        PostFinalPolicy {
            from_daa: 40,
            notice_width_daa: 256,
            miner_liability_sompi: 1778248056000,
            panel_liability_sompi: 1778248056000,
            max_reward_sompi: 444562014000,
            deferred_award: Some(DeferredAwardPolicy { from_daa: 40, economic_depth: 30, court_marker_period: 4 }),
        }
    }

    fn post() -> PostFinalTerms {
        policy().terms(OPEN, clock(), policy().max_reward_sompi).unwrap()
    }

    fn award(post: PostFinalTerms) -> DeferredAwardTerms {
        // This unit fixture exercises the cap binding, not a real policy commitment.
        DeferredAwardTerms::from_policy(Hash64::from_u64_word(7), post, FUNDED, 30).unwrap()
    }

    #[test]
    fn actual_5564_bounds_keep_material_liability_and_separate_final_award() {
        let terms = post();
        let checked = post_final_quote_bounds(clock(), terms, Some(award(terms)), OPEN, OPEN, END, FUNDED).unwrap();
        assert_eq!((checked.latest_original_daa, checked.last_final_daa), (2845, 2845));
        assert_eq!((checked.last_final_notice_until_daa, checked.last_award_daa), (3101, Some(3101)));
        assert_eq!(checked.latest_original_hard_until_daa, 171623);
        assert_eq!(checked.latest_post_final_adjudication_daa, 171559);
        assert_eq!((checked.material_until_daa, checked.liability_until_daa), (171745, 171745));
        assert_eq!((END, FUNDED), (171624, 171745));
    }

    #[test]
    fn every_permitted_original_retains_both_native_horizons() {
        let p = clock();
        let checked = post_final_quote_bounds(p, post(), None, OPEN, OPEN, END, FUNDED).unwrap();
        let base = Policy {
            from_daa: 40,
            hard: 165898,
            reexecution: 640,
            replay_units_per_daa: 27467753185,
            network_stock_bytes: 134217728,
            ..p
        };
        let old_end = OPEN + 64 + base.hard + 1;
        for accepted in OPEN..=checked.latest_original_daa {
            let prior = base.deadlines(accepted, old_end, FUNDED).unwrap();
            let current = p.deadlines(accepted, END, FUNDED).unwrap();
            assert_eq!(
                (current.notice_until, current.material_until, current.liability_until),
                (prior.notice_until, prior.material_until, prior.liability_until)
            );
            assert!(current.material_until <= checked.material_until_daa);
            assert!(current.liability_until <= checked.liability_until_daa);
        }
        assert!(p.deadlines(checked.latest_original_daa + 1, END, FUNDED).is_none());
    }

    #[test]
    fn post_final_v4_without_deferred_award_keeps_its_valid_route() {
        let checked = post_final_quote_bounds(clock(), post(), None, OPEN, OPEN, END, FUNDED).unwrap();
        assert_eq!(checked.last_award_daa, None);
        assert_eq!(checked.liability_until_daa, FUNDED);
    }

    #[test]
    fn insufficient_funding_weak_notice_and_invalid_final_terms_are_refused() {
        let terms = post();
        assert!(post_final_quote_bounds(clock(), terms, None, OPEN, OPEN, END, OPEN + 168899).is_err());
        for invalid in [
            PostFinalTerms { miner_liability_sompi: 0, ..terms },
            PostFinalTerms { panel_liability_sompi: 0, ..terms },
            PostFinalTerms { notice_width_daa: 0, ..terms },
            PostFinalTerms { notice_width_daa: 257, ..terms },
            PostFinalTerms { last_final_daa: OPEN - 1, ..terms },
            PostFinalTerms { last_final_daa: OPEN + 65, ..terms },
        ] {
            assert!(post_final_quote_bounds(clock(), invalid, None, OPEN, OPEN, END, FUNDED).is_err());
        }
        assert!(post_final_quote_bounds(clock(), terms, None, OPEN, terms.last_final_daa + 1, END, FUNDED).is_err());
        assert!(post_final_quote_bounds(clock(), terms, None, OPEN + 1, OPEN, END, FUNDED).is_err());
    }

    #[test]
    fn deferred_award_cap_digest_and_positive_depth_remain_bound() {
        let terms = post();
        let cap = award(terms);
        for invalid in [
            DeferredAwardTerms { last_award_daa: cap.last_award_daa + 1, ..cap },
            DeferredAwardTerms { last_award_daa: cap.last_award_daa - 1, ..cap },
            DeferredAwardTerms { economic_depth: 0, ..cap },
            DeferredAwardTerms { policy_digest: Hash64::default(), ..cap },
        ] {
            assert!(post_final_quote_bounds(clock(), terms, Some(invalid), OPEN, OPEN, END, FUNDED).is_err());
        }
    }

    #[test]
    fn exclusive_quote_and_arithmetic_overflow_guards_remain_strict() {
        assert!(post_final_quote_bounds(clock(), post(), None, OPEN, OPEN, END, u64::MAX).is_err());
        assert!(post_final_quote_bounds(clock(), post(), None, OPEN, OPEN, FUNDED + 1, FUNDED).is_err());
        let open = u64::MAX - 80;
        let terms = policy().terms(open, clock(), policy().max_reward_sompi).unwrap();
        assert!(post_final_quote_bounds(clock(), terms, None, open, open, u64::MAX - 1, u64::MAX - 1).is_err());
    }

    #[test]
    fn legacy_floor_still_uses_the_original_expiry_and_reward_hold() {
        use kaspa_consensus_core::{
            config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode,
            palw_security_certification_v1::Fow1CertifiedPaymentV1,
        };
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
        let state = bundle.state.clone().with_reward_liability_horizon_from_daa(Some(100));
        for (accepted, expected) in [(99, END + state.window_court()), (100, END + state.window_court() + 1)] {
            assert_eq!(Fow1CertifiedPaymentV1::public_market_clock_floor(&state, accepted, END), Some(expected));
            assert!(expected > FUNDED);
        }
        assert_eq!(Fow1CertifiedPaymentV1::public_market_clock_floor(&state, 100, u64::MAX), None);
    }

    #[test]
    fn v4_native_reservation_range_and_permissible_intake_remain_distinct() {
        let p = Policy {
            from_daa: 40,
            hard: 165898,
            reexecution: 640,
            replay_units_per_daa: 27467753185,
            network_stock_bytes: 134217728,
            ..clock()
        };
        let adopted = PostFinalPolicy { deferred_award: None, ..policy() };
        let terms = adopted.terms(OPEN, p, adopted.max_reward_sompi).unwrap();
        let (end, funded) = (172000, 172100);
        let reserved = p.hard_deadline_window(OPEN, end, funded).unwrap();
        let raw_latest = reserved.1 - p.hard;
        let checked = post_final_quote_bounds(p, terms, None, OPEN, OPEN, end, funded).unwrap();
        // The unchanged native close and both CLI capacity checks reserve the raw range.
        assert_eq!(reserved, (168679, 169098));
        assert_eq!(raw_latest, 3200);
        // The separate authenticated Final contract limits actual Original intake.
        assert_eq!(checked.latest_original_daa, 2845);
        assert_eq!(checked.latest_original_hard_until_daa, 168743);
        // The signed Original expiry and its liability floor are never shortened.
        assert_eq!((checked.material_until_daa, checked.liability_until_daa), (172000, 171999));
        assert!(checked.latest_original_hard_until_daa < reserved.1);
    }
}
