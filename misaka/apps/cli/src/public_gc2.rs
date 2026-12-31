//! Offline assembly of an explicit public T12 activation. This command does
//! not audit databases, install a profile, connect to a node or open a signer.
use crate::{CliError, CliResult, OutputFormat, exit, node::Ctx};
use clap::Subcommand;
use kaspa_consensus_core::{
    Hash64,
    config::params::{OverrideParams, Params},
    network::{NetworkId, NetworkType},
    palw_fast_final600::FastFinalProfileV1,
    palw_gc2::{
        capacity_v1::CapacityAnchorV1,
        profile::{IsolatedGc2Manifest, MAX_MANIFEST_BYTES},
        public_activation::{PublicActivationV1, PublicAdoptionV2, PublicServiceRulesV1},
        public_court_activation_v1::{MAX_BYTES as MAX_COURT_BYTES, PublicCourtActivationV1},
        public_minimal_activation_v1::{MAX_BYTES as MAX_MINIMAL_BYTES, PublicMinimalActivationV1},
    },
    palw_mode_v2::PalwConsensusMode,
    palw_state_carriage_rpc_v1::PALW_CARRIAGE_RPC_MAX_TOTAL_BYTES_V1,
    palw_state_v2::{PalwChainStateV2, PalwStateCarriageV2, gc2_shared_calendar::SharedSupply},
    palw_tb1::winner_clock::Policy as CourtPolicy,
    palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
};

const RULES_BYTES: u64 = 64 << 10;
const OVERRIDE_BYTES: u64 = 4 << 20;

#[derive(Subcommand, Debug)]
pub(crate) enum PublicGc2Cmd {
    /// Estimate one position from explicit competing obligations. Does not reserve capacity.
    MeasureCourt {
        #[arg(long)]
        input: PathBuf,
    },
    /// Encode explicit MSKT12C1 fields against --override-params-file and the audited native parent.
    EncodeCourt {
        /// Strict JSON of the reviewed Court, shared supply, cycle, I17 and predecessor pins.
        #[arg(long)]
        input: PathBuf,
        /// Canonical PALW post-state of the adoption parent, not the state committed by that parent's header.
        #[arg(long)]
        parent_carriage: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Prepare a Court-only predecessor from MSKT12C1 and the exact historical --override-params-file.
    PrepareCourt {
        #[arg(long)]
        descriptor: PathBuf,
        /// Canonical PALW post-state of the adoption parent.
        #[arg(long)]
        parent_carriage: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Prepare a complete prospective override from explicit reviewed inputs.
    /// Global --override-params-file must name the historical configuration.
    Prepare {
        /// Existing canonical GC2 manifest binary; no fields are inferred.
        #[arg(long)]
        manifest: PathBuf,
        /// Strict JSON PublicServiceRules fields, including Court/shared budgets.
        #[arg(long)]
        rules: PathBuf,
        /// Optional explicit independent I17 SchedulePolicy JSON.
        #[arg(long)]
        schedule_policy: Option<PathBuf>,
        /// Required after Court adoption. Supply the new P2 adoption parent's canonical post-state.
        #[arg(long)]
        parent_carriage: Option<PathBuf>,
        /// New complete override JSON. Existing files are never overwritten.
        #[arg(long)]
        out: PathBuf,
    },
    /// Encode explicitly reviewed public Minimal fields as canonical MSKT12M1 bytes.
    EncodeMinimal {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Append a reviewed public Minimal descriptor to its exact public P2 V2 configuration.
    PrepareMinimal {
        /// Canonical MSKT12M1 binary carrying the reviewed pins and original policy.
        #[arg(long)]
        descriptor: PathBuf,
        /// Required on the staged path. Supply the Minimal adoption parent's canonical post-state.
        #[arg(long)]
        parent_carriage: Option<PathBuf>,
        /// New complete override JSON file.
        #[arg(long)]
        out: PathBuf,
    },
    /// Inspect a complete prepared override without a bootstrap audit or activation.
    Inspect {
        #[arg(long)]
        input: PathBuf,
        /// Required for a standalone Court override. Supply its adoption parent's canonical post-state.
        #[arg(long)]
        parent_carriage: Option<PathBuf>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedInput {
    positions: u16,
    total: [u64; 6],
    ordinary: [u64; 6],
    retained_bytes: u64,
    io_available: u64,
    transport_available: u64,
}

impl From<SharedInput> for SharedSupply {
    fn from(v: SharedInput) -> Self {
        Self {
            positions: v.positions,
            total: v.total,
            ordinary: v.ordinary,
            retained_bytes: v.retained_bytes,
            io_available: v.io_available,
            transport_available: v.transport_available,
        }
    }
}

impl From<SharedSupply> for SharedInput {
    fn from(v: SharedSupply) -> Self {
        Self {
            positions: v.positions,
            total: v.total,
            ordinary: v.ordinary,
            retained_bytes: v.retained_bytes,
            io_available: v.io_available,
            transport_available: v.transport_available,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CourtMeasurement {
    shared: SharedInput,
    ordinary_actual: [u64; 6],
    tb1: [u64; 6],
    gc2: [u64; 6],
    court: [u64; 6],
    used_io: u64,
    used_transport: u64,
    used_stock: u64,
    actions: Vec<kaspa_consensus_core::palw_tb1::winner_capacity::court_packing::CourtAction>,
}

impl CourtMeasurement {
    fn evaluate(self, params: &Params) -> Result<Value, CliError> {
        use kaspa_consensus_core::palw_tb1::winner_capacity::{court_packing::measure_group, gc2_budget::PositionSupply};
        let supply = SharedSupply::from(self.shared);
        let installed = params
            .palw_public_court
            .map(|s| s.shared)
            .or_else(|| params.palw_public_gc2.and_then(|p| p.public_activation()).map(|a| a.rules.shared));
        if installed.is_some_and(|s| s != supply) {
            return Err(error("measurement supply differs from the installed public contract"));
        }
        PublicActivationV1::validate_shared_limits(&supply).map_err(|e| error(format!("invalid shared capacity: {e:?}")))?;
        if supply.positions > kaspa_consensus_core::palw_gc2::public_activation::PublicCalendarV2::RULES.max_positions {
            return Err(error("invalid public position count"));
        }
        let free = |limit: u64, used: u64| limit.checked_sub(used).ok_or_else(|| error("existing obligations exceed supply"));
        let position = PositionSupply {
            total: supply.total,
            ordinary: supply.ordinary,
            tb1: self.tb1,
            gc2: self.gc2,
            court: self.court,
            remaining_io: free(supply.io_available, self.used_io)?,
            remaining_transport: free(supply.transport_available, self.used_transport)?,
        };
        let report =
            measure_group(params, &position, self.ordinary_actual, free(supply.retained_bytes, self.used_stock)?, &self.actions)
                .map_err(error)?;
        Ok(json!({
            "diagnosticOnly": true, "reservationGranted": false, "installedSupply": installed.is_some(),
            "scope": "one-position-input-estimate", "params": params.consensus_params_id().to_string(),
            "axes": ["marker","bytes","computeMass","transientMass","storageMass","verification","io","transport","retained"],
            "available": report.available, "demandPerGroup": report.demand, "limits": report.limits,
            "actionsPerGroup": self.actions.len(), "currentMaxGroups": report.current_max,
            "hypotheticalSingleMarkerUpperBound": report.grouped_upper_bound
        }))
    }
}

// OverrideParams serializes this descriptor as framed hex. The offline input
// deliberately exposes every field so that no reservation or pin is inferred.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CourtInput {
    version: u16,
    network: Hash64,
    genesis: Hash64,
    activation_daa: u64,
    adoption_anchor: CapacityAnchorV1,
    prior_params_id: kaspa_hashes::Hash,
    prior_schedule_id: kaspa_hashes::Hash,
    prior_identity_id: kaspa_hashes::Hash,
    recovery_ruleset: kaspa_hashes::Hash,
    court: CourtPolicy,
    shared: SharedInput,
    profile: FastFinalProfileV1,
    schedule: SchedulePolicy,
}

impl From<PublicCourtActivationV1> for CourtInput {
    fn from(v: PublicCourtActivationV1) -> Self {
        Self {
            version: v.version,
            network: v.network,
            genesis: v.genesis,
            activation_daa: v.activation_daa,
            adoption_anchor: v.adoption_anchor,
            prior_params_id: v.prior_params_id,
            prior_schedule_id: v.prior_schedule_id,
            prior_identity_id: v.prior_identity_id,
            recovery_ruleset: v.recovery_ruleset,
            court: v.court,
            shared: v.shared.into(),
            profile: v.profile,
            schedule: v.schedule,
        }
    }
}

fn court_fields(bytes: &[u8]) -> Result<PublicCourtActivationV1, CliError> {
    let v: CourtInput = serde_json::from_slice(bytes).map_err(error)?;
    if serde_json::from_slice::<Value>(bytes).map_err(error)? != serde_json::to_value(&v).map_err(error)? {
        return Err(error("Court input must explicitly match the complete canonical fields"));
    }
    Ok(PublicCourtActivationV1 {
        version: v.version,
        network: v.network,
        genesis: v.genesis,
        activation_daa: v.activation_daa,
        adoption_anchor: v.adoption_anchor,
        prior_params_id: v.prior_params_id,
        prior_schedule_id: v.prior_schedule_id,
        prior_identity_id: v.prior_identity_id,
        recovery_ruleset: v.recovery_ruleset,
        court: v.court,
        shared: v.shared.into(),
        profile: v.profile,
        schedule: v.schedule,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesInput {
    version: u16,
    first_assignment: Hash64,
    predecessor_assignment: Hash64,
    predecessor_generation: u64,
    default_rules_version: u64,
    court: CourtPolicy,
    shared: SharedInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adoption_v2: Option<PublicAdoptionV2>,
}

impl From<RulesInput> for PublicServiceRulesV1 {
    fn from(value: RulesInput) -> Self {
        Self {
            version: value.version,
            first_assignment: value.first_assignment,
            predecessor_assignment: value.predecessor_assignment,
            predecessor_generation: value.predecessor_generation,
            default_rules_version: value.default_rules_version,
            court: value.court,
            shared: value.shared.into(),
        }
    }
}

impl From<PublicServiceRulesV1> for RulesInput {
    fn from(value: PublicServiceRulesV1) -> Self {
        Self {
            version: value.version,
            adoption_v2: None,
            first_assignment: value.first_assignment,
            predecessor_assignment: value.predecessor_assignment,
            predecessor_generation: value.predecessor_generation,
            default_rules_version: value.default_rules_version,
            court: value.court,
            shared: value.shared.into(),
        }
    }
}

fn error(reason: impl std::fmt::Display) -> CliError {
    CliError::new(exit::CONFIG, reason.to_string())
}

fn read_bounded(path: &Path, maximum: u64) -> Result<Vec<u8>, CliError> {
    if !std::fs::metadata(path).map_err(error)?.is_file() {
        return Err(error(format!("{} is not a regular local file", path.display())));
    }
    let file = File::open(path).map_err(error)?;
    if !file.metadata().map_err(error)?.is_file() {
        return Err(error(format!("{} is not a regular local file", path.display())));
    }
    let mut bytes = Vec::new();
    file.take(maximum + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > maximum {
        return Err(error(format!("{} exceeds its {maximum}-byte input bound", path.display())));
    }
    Ok(bytes)
}

fn read_json<T: DeserializeOwned>(path: &Path, maximum: u64) -> Result<(T, Vec<u8>), CliError> {
    let bytes = read_bounded(path, maximum)?;
    let value = serde_json::from_slice(&bytes).map_err(|e| error(format!("{}: {e}", path.display())))?;
    Ok((value, bytes))
}

fn sha256(bytes: &[u8]) -> String {
    faster_hex::hex_string(&Sha256::digest(bytes))
}

fn historical_params(ctx: &Ctx) -> Result<(Params, Option<Value>), CliError> {
    let network = NetworkId::from_str(&ctx.network).map_err(error)?;
    if network != NetworkId::with_suffix(NetworkType::Testnet, 12)
        || ctx.paid_devnet.is_some()
        || ctx.palw_drill_genesis_salt.is_some()
    {
        return Err(error("public GC2 preparation requires ordinary testnet-12 without a drill or paid-devnet profile"));
    }
    // This offline command reads an exact historical file under its own bound.
    // Inspect resolves runtime rules only after applying the complete input.
    let base = Params::from(network);
    let (params, source) = if let Some(path) = ctx.override_params_file.as_deref() {
        let (overrides, bytes) = read_json::<OverrideParams>(path, OVERRIDE_BYTES)?;
        (base.override_params(overrides).map_err(error)?, Some(json!({"path":path, "sha256":sha256(&bytes)})))
    } else {
        (base, None)
    };
    params.validate_palw_v2().map_err(error)?;
    Ok((params, source))
}

fn check_parent(
    prior: &Params,
    path: &Path,
    anchor: CapacityAnchorV1,
    check: impl FnOnce(&PalwChainStateV2) -> std::io::Result<()>,
) -> Result<Value, CliError> {
    let PalwConsensusMode::ConsensusV2(bundle) = &prior.palw_consensus_mode else {
        return Err(error("native PALW consensus is required for adoption"));
    };
    let bytes = read_bounded(path, PALW_CARRIAGE_RPC_MAX_TOTAL_BYTES_V1)?;
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bytes).map_err(error)?;
    if borsh::to_vec(&carriage).map_err(error)? != bytes {
        return Err(error("noncanonical parent carriage"));
    }
    let source = json!({"path":path, "sha256":sha256(&bytes), "anchor":anchor});
    drop(bytes);
    let armed = prior.palw_uncertified_weightless.is_some_and(|a| a.is_active(anchor.daa_score));
    let state =
        carriage.into_state_v3(&bundle.state, Some(anchor.palw_state), armed, prior.palw_canonical_work_daa()).map_err(error)?;
    state.check_moe3_funding_policy(prior).map_err(error)?;
    state.check_gc2_configured_state(prior).map_err(error)?;
    if state.gc2_public_court().map_err(error)? != prior.palw_public_court {
        return Err(error("adoption parent does not carry the exact previous public Court descriptor"));
    }
    if state.tb1_common_initial_recovery().map_err(error)?.is_none() {
        return Err(error("adoption parent lacks initial common ROLE recovery"));
    }
    check(&state).map_err(error)?;
    Ok(source)
}

fn staged_parent(
    prior: &Params,
    path: Option<&Path>,
    anchor: Option<CapacityAnchorV1>,
    check: impl FnOnce(&PalwChainStateV2) -> std::io::Result<()>,
) -> Result<Option<Value>, CliError> {
    match (prior.palw_public_court, path) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(error("--parent-carriage requires an existing public Court predecessor")),
        (Some(_), None) => Err(error("staged activation requires --parent-carriage")),
        (Some(_), Some(path)) => check_parent(prior, path, anchor.ok_or_else(|| error("missing adoption anchor"))?, check).map(Some),
    }
}

fn court_view(stage: PublicCourtActivationV1) -> Result<Value, CliError> {
    Ok(json!({"activationId":stage.id().map_err(error)?, "sha256":sha256(&stage.to_bytes().map_err(error)?),
        "cycleId":stage.profile.id(), "fields":CourtInput::from(stage)}))
}

fn court_report(configured: &Params, artifact: Value, carriage: &Path) -> Result<Value, CliError> {
    let prior = configured.public_court_predecessor().ok_or_else(|| error("missing public Court predecessor"))?;
    let stage = configured.palw_public_court.ok_or_else(|| error("missing public Court descriptor"))?;
    let parent = check_parent(prior, carriage, stage.adoption_anchor, |state| stage.check_adoption_parent(state))?;
    Ok(json!({
        "ok":true, "scope":"offline-public-testnet-12-court-predecessor", "artifact":artifact,
        "publicCourtActivation":court_view(stage)?, "parentCarriageInput":parent,
        "consensusParamsId":configured.consensus_params_id(), "consensusScheduleId":configured.consensus_schedule_id(),
        "consensusIdentityId":configured.consensus_identity_id(),
        "physicalCapacityMeasured":false, "bootstrapAuditPerformed":false, "activationPerformed":false,
        "nodeConnections":0, "privateKeysRead":0, "signaturesCreated":0, "transactionsSubmitted":0,
    }))
}

fn assemble_court(ctx: &Ctx, input: &Path, carriage: &Path, out: &Path, encode: bool) -> CliResult {
    if ctx.override_params_file.is_none() {
        return Err(error("public Court requires --override-params-file naming the exact historical T12 configuration"));
    }
    let (mut prior, previous) = historical_params(ctx)?;
    let raw = read_bounded(input, MAX_COURT_BYTES as u64)?;
    let stage = if encode {
        court_fields(&raw)?
    } else {
        let value = PublicCourtActivationV1::from_bytes(&raw).map_err(error)?;
        if value.to_bytes().map_err(error)? != raw {
            return Err(error("noncanonical MSKT12C1"));
        }
        value
    };
    stage.validate_against_params(&prior).map_err(error)?;
    prior.install_public_court_activation(stage).map_err(error)?;
    let (action, bytes) = if encode {
        ("encode-court", stage.to_bytes().map_err(error)?)
    } else {
        let mut bytes = serde_json::to_vec_pretty(&OverrideParams::from(prior.clone())).map_err(error)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > OVERRIDE_BYTES {
            return Err(error("complete override exceeds the CLI output bound"));
        }
        ("prepare-court", bytes)
    };
    let output = court_report(
        &prior,
        json!({"action":action,"path":out,"sha256":sha256(&bytes),
        "previousConfigInput":previous,"input":{"path":input,"sha256":sha256(&raw)}}),
        carriage,
    )?;
    save_new(out, &bytes)?;
    print_report(ctx, output)
}

fn install(prior: Params, activation: PublicActivationV1, schedule: Option<SchedulePolicy>) -> Result<Params, CliError> {
    if prior.palw_public_gc2.is_some() || prior.public_gc2_predecessor().is_some() {
        return Err(error("prepare needs the historical configuration before public GC2 activation"));
    }
    let mut input = OverrideParams::from(prior.clone());
    input.palw_public_gc2 = Some(activation);
    input.palw_public_gc2_predecessor = Some(Box::new(OverrideParams::from(prior.clone())));
    if let Some(schedule) = schedule {
        input.palw_exec_schedule = Some(schedule);
    }
    let configured = prior.override_params(input).map_err(error)?;
    configured.validate_palw_v2().map_err(error)?;
    Ok(configured)
}

fn save_new(path: &Path, bytes: &[u8]) -> CliResult {
    let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(error)?;
    file.write_all(bytes).map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    file.persist_noclobber(path).map_err(error)?;
    #[cfg(unix)]
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)?;
    Ok(())
}

fn manifest_view(m: &IsolatedGc2Manifest) -> Result<Value, CliError> {
    let bytes = m.to_bytes().map_err(error)?;
    Ok(json!({
        "version":m.version, "network":m.network, "genesis":m.genesis,
        "headerVersion":m.header_version, "activationDaa":m.activation_daa,
        "bootstrap":{
            "block":m.bootstrap.block, "daaScore":m.bootstrap.daa_score, "blueScore":m.bootstrap.blue_score,
            "palwState":m.bootstrap.palw_state, "utxoState":m.bootstrap.utxo_state, "evmState":m.bootstrap.evm_state,
            "effectiveOrder":m.bootstrap.effective_order, "certifiedIndex":m.bootstrap.certified_index,
            "pendingLiabilities":m.bootstrap.pending_liabilities, "retainedMaterial":m.bootstrap.retained_material,
            "legacyIdentity":m.bootstrap.legacy_identity, "legacySchedule":m.bootstrap.legacy_schedule,
        },
        "history":{
            "maxMergeGroups":m.history.max_merge_groups, "maxAcceptedTransactions":m.history.max_accepted_transactions,
            "maxParentReads":m.history.max_parent_reads, "maxParentEdges":m.history.max_parent_edges,
        },
        "certification":{
            "faults":m.certification.faults, "maxPositions":m.certification.max_positions,
            "maxPopulation":m.certification.max_population, "maxReservationsPerPanel":m.certification.max_reservations_per_panel,
            "minimumLiabilityPerPosition":m.certification.minimum_liability_per_position,
            "maxReplayWindowDaa":m.certification.max_replay_window_daa, "maxCertificateBytes":m.certification.max_certificate_bytes,
            "maxCertificatesPerBlock":m.certification.max_certificates_per_block,
            "maxObservedCertificates":m.certification.max_observed_certificates,
        },
        "dealer":{
            "fromDaa":m.dealer.from_daa, "enrollUntilDaa":m.dealer.enroll_until_daa,
            "maxActiveSlots":m.dealer.max_active_slots, "maxTrials":m.dealer.max_trials,
            "capacityPolicy":m.dealer.capacity_policy,
        },
        "confirmationWorkLe":faster_hex::hex_string(&m.confirmation_work_le),
        "confirmationDepth":m.confirmation_depth,
        "maturity":m.maturity.map(|r| json!({
            "fromDaa":r.from_daa, "maxOriginalDepth":r.max_original_depth,
            "maxCustodyBytes":r.max_custody_bytes, "maxProgressBytes":r.max_progress_bytes,
        })),
        "forfeiture":m.forfeiture.map(|r| json!({"version":r.version,"fromDaa":r.from_daa})),
        "canonicalHex":faster_hex::hex_string(&bytes), "sha256":sha256(&bytes),
    }))
}

fn minimal_court_capacity(value: PublicMinimalActivationV1) -> Result<Value, CliError> {
    let court = value.profile.court;
    let [acquisition, filing, decision] = court.marker_counts().map_err(error)?;
    Ok(json!({
        "cycleId":value.profile.id(), "maxJobsPerCycle":value.profile.max_jobs_per_cycle,
        "maxActiveClaims":court.max_active_claims, "networkStockBytes":court.network_stock_bytes,
        "perWorkMaterialCapBytes":court.work_material_cap().map_err(error)?,
        "serviceIntervalMs":court.service_interval_ms,
        "claimServiceIntervalMs":court.claim_service_interval_ms().map_err(error)?,
        "stageOffsetsFromOpeningMs":court.stages(0).map_err(error)?,
        "markersPerClaim":{"acquisition":acquisition,"filing":filing,"decision":decision},
    }))
}

fn report(configured: &Params, artifact: Value) -> Result<Value, CliError> {
    let activation = configured
        .palw_public_gc2
        .and_then(|profile| profile.public_activation())
        .ok_or_else(|| error("configuration has no validated public GC2 activation"))?;
    let prior = configured.public_gc2_predecessor().ok_or_else(|| error("configuration has no explicit historical predecessor"))?;
    let mut rules = RulesInput::from(activation.rules);
    rules.adoption_v2 = activation.adoption_v2;
    let (period, width) = activation.calendar();
    let minimal = configured.palw_public_gc2.and_then(|profile| profile.public_minimal_activation());
    Ok(json!({
        "ok":true, "scope":"offline-public-testnet-12-configuration", "artifact":artifact,
        "consensusParamsId":configured.consensus_params_id(), "consensusScheduleId":configured.consensus_schedule_id(),
        "consensusIdentityId":configured.consensus_identity_id(),
        "predecessor":{
            "consensusParamsId":prior.consensus_params_id(), "consensusScheduleId":prior.consensus_schedule_id(),
            "consensusIdentityId":prior.consensus_identity_id(),
        },
        "activation":activation.view().map_err(error)?,
        "publicCourtActivation":configured.palw_public_court.map(court_view).transpose()?,
        "publicMinimalActivation":minimal.map(|v| v.view()).transpose().map_err(error)?,
        "configuredCapacity":{
            "calendar":{"phaseCount":period,"phaseWidthDaa":width},
            "sharedVectorAxes":["markers","carrierBytes","computeMass","transientMass","storageMass","verificationUnits"],
            "ioBytesPerPosition":rules.shared.io_available,
            "transportBytesPerPosition":rules.shared.transport_available,
            "availabilityBasis":"Re-evaluate residual supply at the candidate position against retained obligations and ordinary reservations.",
            "minimalCourt":minimal.map(minimal_court_capacity).transpose()?,
            "physicalCapacityMeasured":false,
        },
        "manifest":manifest_view(&activation.manifest)?, "rules":rules,
        "schedulePolicy":configured.palw_exec_schedule,
        "bootstrapAuditPerformed":false, "activationPerformed":false,
        "nodeConnections":0, "privateKeysRead":0, "signaturesCreated":0, "transactionsSubmitted":0,
    }))
}

fn print_report(ctx: &Ctx, report: Value) -> CliResult {
    match ctx.output {
        OutputFormat::Json => println!("{}", serde_json::to_string(&report).map_err(error)?),
        OutputFormat::Human => println!("{}", serde_json::to_string_pretty(&report).map_err(error)?),
    }
    Ok(())
}

pub(crate) fn run(ctx: &Ctx, command: PublicGc2Cmd) -> CliResult {
    match command {
        PublicGc2Cmd::MeasureCourt { input } => {
            let (params, source) = historical_params(ctx)?;
            let (case, bytes) = read_json::<CourtMeasurement>(&input, RULES_BYTES)?;
            let mut report = case.evaluate(&params)?;
            report["inputSha256"] = json!(sha256(&bytes));
            report["baseConfigInput"] = json!(source);
            print_report(ctx, report)
        }
        PublicGc2Cmd::EncodeCourt { input, parent_carriage, out } => assemble_court(ctx, &input, &parent_carriage, &out, true),
        PublicGc2Cmd::PrepareCourt { descriptor, parent_carriage, out } => {
            assemble_court(ctx, &descriptor, &parent_carriage, &out, false)
        }
        PublicGc2Cmd::Prepare { manifest, rules, schedule_policy, parent_carriage, out } => {
            if ctx.override_params_file.is_none() {
                return Err(error("prepare requires global --override-params-file naming the exact historical T12 configuration"));
            }
            let (prior, prior_input) = historical_params(ctx)?;
            let manifest_bytes = read_bounded(&manifest, MAX_MANIFEST_BYTES as u64)?;
            let decoded = IsolatedGc2Manifest::from_bytes(&manifest_bytes).map_err(error)?;
            if decoded.to_bytes().map_err(error)? != manifest_bytes {
                return Err(error("manifest is not canonically encoded"));
            }
            let (rules_input, rules_bytes) = read_json::<RulesInput>(&rules, RULES_BYTES)?;
            let schedule = schedule_policy.as_deref().map(|path| read_json::<SchedulePolicy>(path, RULES_BYTES)).transpose()?;
            let schedule_source = schedule.as_ref().map(|(_, bytes)| {
                json!({
                    "path":schedule_policy, "sha256":sha256(bytes),
                })
            });
            let activation = PublicActivationV1 {
                version: rules_input.version,
                manifest: decoded,
                adoption_v2: rules_input.adoption_v2,
                rules: rules_input.into(),
            };
            let parent =
                staged_parent(&prior, parent_carriage.as_deref(), activation.adoption_v2.map(|a| a.adoption_parent), |state| {
                    activation.check_adoption_parent(state)
                })?;
            let configured = install(prior, activation, schedule.map(|(policy, _)| policy))?;
            let mut bytes = serde_json::to_vec_pretty(&OverrideParams::from(configured.clone())).map_err(error)?;
            bytes.push(b'\n');
            if bytes.len() as u64 > OVERRIDE_BYTES {
                return Err(error("complete override exceeds the CLI output bound"));
            }
            let output = report(
                &configured,
                json!({
                    "action":"prepare", "path":out, "sha256":sha256(&bytes), "historicalConfigInput":prior_input,
                    "manifestInput":{"path":manifest,"sha256":sha256(&manifest_bytes)},
                    "rulesInput":{"path":rules,"sha256":sha256(&rules_bytes)},
                    "schedulePolicyInput":schedule_source, "parentCarriageInput":parent,
                }),
            )?;
            save_new(&out, &bytes)?;
            print_report(ctx, output)
        }
        PublicGc2Cmd::EncodeMinimal { input, out } => {
            let fields = read_bounded(&input, MAX_MINIMAL_BYTES as u64)?;
            let value = PublicMinimalActivationV1::from_fields_json(&fields).map_err(error)?;
            let bytes = value.to_bytes().map_err(error)?;
            save_new(&out, &bytes)?;
            print_report(
                ctx,
                json!({"action":"encode-minimal","path":out,"sha256":sha256(&bytes),
                "input":{"path":input,"sha256":sha256(&fields)},"descriptor":value.view().map_err(error)?,
                "bootstrapAuditPerformed":false,"activationPerformed":false}),
            )
        }
        PublicGc2Cmd::PrepareMinimal { descriptor, parent_carriage, out } => {
            if ctx.override_params_file.is_none() {
                return Err(error("prepare-minimal requires the exact public P2 V2 configuration via --override-params-file"));
            }
            let (mut prior, prior_input) = historical_params(ctx)?;
            let input = read_bounded(&descriptor, MAX_MINIMAL_BYTES as u64)?;
            let value = PublicMinimalActivationV1::from_bytes(&input).map_err(error)?;
            let parent = staged_parent(&prior, parent_carriage.as_deref(), Some(value.adoption_anchor), |state| {
                value.check_adoption_parent(state)
            })?;
            prior.install_public_minimal_activation(value).map_err(error)?;
            let mut bytes = serde_json::to_vec_pretty(&OverrideParams::from(prior.clone())).map_err(error)?;
            bytes.push(b'\n');
            if bytes.len() as u64 > OVERRIDE_BYTES {
                return Err(error("complete override exceeds the CLI output bound"));
            }
            let output = report(
                &prior,
                json!({
                    "action":"prepare-minimal","path":out,"sha256":sha256(&bytes),"previousConfigInput":prior_input,
                    "descriptorInput":{"path":descriptor,"sha256":sha256(&input)}, "parentCarriageInput":parent,
                }),
            )?;
            save_new(&out, &bytes)?;
            print_report(ctx, output)
        }
        PublicGc2Cmd::Inspect { input, parent_carriage } => {
            let (base, base_input) = historical_params(ctx)?;
            let (overrides, bytes) = read_json::<OverrideParams>(&input, OVERRIDE_BYTES)?;
            let court_only = overrides.palw_public_court.is_some() && overrides.palw_public_gc2.is_none();
            if !court_only && (overrides.palw_public_gc2.is_none() || overrides.palw_public_gc2_predecessor.is_none()) {
                return Err(error("inspect requires a complete public override with an explicit historical predecessor"));
            }
            let input_value = serde_json::from_slice::<Value>(&bytes).map_err(error)?;
            let configured = base.override_params(overrides).map_err(error)?.validated_runtime_params().map_err(error)?;
            // Compare with the fully resolved export, so ignored keys or a
            // partial overlay cannot masquerade as the prepared complete file.
            if input_value != serde_json::to_value(OverrideParams::from(configured.clone())).map_err(error)? {
                return Err(error("input is not a canonical complete override; prepare it through this command"));
            }
            let artifact = json!({"action":"inspect", "path":input, "sha256":sha256(&bytes), "baseConfigInput":base_input});
            if court_only {
                let path = parent_carriage.ok_or_else(|| error("Court inspection requires --parent-carriage"))?;
                print_report(ctx, court_report(&configured, artifact, &path)?)
            } else {
                if parent_carriage.is_some() {
                    return Err(error("use --parent-carriage with a standalone Court override"));
                }
                print_report(ctx, report(&configured, artifact)?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn court_estimate_accounts_for_competing_stock_and_never_grants_a_reservation() {
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let mut case = json!({
            "shared": {"positions":128,"total":[1,125000,500000,500000,500000,1000000],
                "ordinary":[0,1000,4000,4000,1000,100],"retained_bytes":4096,
                "io_available":1000000,"transport_available":1000000},
            "ordinary_actual":[0,500,0,0,0,0],"tb1":[0,0,0,0,0,0],"gc2":[0,0,0,0,0,0],
            "court":[0,0,0,0,0,0],"used_io":0,"used_transport":0,"used_stock":3072,
            "actions":[{"payload_bytes":128,"storage_mass":[1000,1000],"verification":100,
                "extra_io":128,"extra_transport":128,"retained_bytes":1024}]
        });
        let evaluate = |input: &Value| serde_json::from_value::<CourtMeasurement>(input.clone()).unwrap().evaluate(&params);
        let first = evaluate(&case).unwrap();
        assert_eq!(first["currentMaxGroups"], 1);
        assert_eq!(first["available"][1], 124000);
        assert_eq!(first["available"][8], 1024);
        assert_eq!(first["reservationGranted"], false);
        assert_eq!(first["installedSupply"], false);
        case["gc2"][0] = json!(1);
        assert_eq!(evaluate(&case).unwrap()["hypotheticalSingleMarkerUpperBound"], 0);
        case["gc2"][0] = json!(0);
        case["used_stock"] = json!(3073);
        assert_eq!(evaluate(&case).unwrap()["currentMaxGroups"], 0);
        case["used_stock"] = json!(4097);
        assert!(evaluate(&case).is_err());
        case["actions"][0]["bypass"] = json!(true);
        assert!(serde_json::from_value::<CourtMeasurement>(case).is_err());
    }

    #[test]
    fn court_commands_require_an_explicit_checkpoint() {
        use clap::Parser;

        #[derive(Parser)]
        struct Command {
            #[command(subcommand)]
            action: PublicGc2Cmd,
        }

        for (action, source) in [("encode-court", "--input"), ("prepare-court", "--descriptor")] {
            let args = ["gc2-activation", action, source, "terms", "--out", "output"];
            assert!(Command::try_parse_from(args).is_err());
            let parsed = Command::try_parse_from(args.into_iter().chain(["--parent-carriage", "checkpoint"])).unwrap();
            match parsed.action {
                PublicGc2Cmd::EncodeCourt { parent_carriage, .. } | PublicGc2Cmd::PrepareCourt { parent_carriage, .. } => {
                    assert_eq!(parent_carriage, Path::new("checkpoint"));
                }
                _ => panic!("unexpected Court command"),
            }
        }
    }

    #[test]
    fn parent_check_rejects_observer_json_and_an_unrelated_native_state() {
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("checkpoint");
        let anchor =
            CapacityAnchorV1 { block: Hash64::from_u64_word(1), daa_score: 2, blue_score: 3, palw_state: Hash64::from_u64_word(4) };
        let genesis = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        for bytes in [br#"{"diagnosticOnly":true}"#.to_vec(), borsh::to_vec(&genesis).unwrap()] {
            std::fs::write(&path, bytes).unwrap();
            assert!(check_parent(&params, &path, anchor, |_| panic!("unverified parent reached adoption")).is_err());
        }
    }

    #[test]
    fn shared_budget_json_has_no_omitted_or_unknown_fields() {
        let input = json!({
            "positions":1, "total":[1,2,3,4,5,6], "ordinary":[0,1,1,1,1,1],
            "retained_bytes":7, "io_available":8, "transport_available":9,
        });
        let parsed: SharedInput = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), input);
        let mut missing = input.clone();
        missing.as_object_mut().unwrap().remove("io_available");
        assert!(serde_json::from_value::<SharedInput>(missing).is_err());
        let mut unknown = input;
        unknown["defaults"] = json!(true);
        assert!(serde_json::from_value::<SharedInput>(unknown).is_err());
    }

    #[test]
    fn prepared_config_cannot_replace_an_existing_reviewed_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("override.json");
        save_new(&path, b"original review\n").unwrap();
        assert!(save_new(&path, b"replacement\n").is_err());
        assert_eq!(std::fs::read(path).unwrap().as_slice(), b"original review\n");
    }
}
