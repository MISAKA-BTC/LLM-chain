//! Offline assembly of an explicit public T12 activation. This command does
//! not audit databases, install a profile, connect to a node or open a signer.
use crate::{CliError, CliResult, OutputFormat, exit, node::Ctx};
use clap::Subcommand;
use kaspa_consensus_core::{
    Hash64,
    config::params::{OverrideParams, Params},
    network::{NetworkId, NetworkType},
    palw_gc2::{
        profile::{IsolatedGc2Manifest, MAX_MANIFEST_BYTES},
        public_minimal_activation_v1::{PublicMinimalActivationV1, MAX_BYTES as MAX_MINIMAL_BYTES},
        public_activation::{PublicActivationV1, PublicAdoptionV2, PublicServiceRulesV1},
    },
    palw_state_v2::gc2_shared_calendar::SharedSupply,
    palw_tb1::winner_clock::Policy as CourtPolicy,
    palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::File, io::{Read, Write}, path::{Path, PathBuf}, str::FromStr};

const RULES_BYTES: u64 = 64 << 10;
const OVERRIDE_BYTES: u64 = 4 << 20;

#[derive(Subcommand, Debug)]
pub(crate) enum PublicGc2Cmd {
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
        /// New complete override JSON file.
        #[arg(long)]
        out: PathBuf,
    },
    /// Inspect a complete prepared override without a bootstrap audit or activation.
    Inspect {
        #[arg(long)]
        input: PathBuf,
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
            shared: SharedSupply {
                positions: value.shared.positions, total: value.shared.total, ordinary: value.shared.ordinary,
                retained_bytes: value.shared.retained_bytes, io_available: value.shared.io_available,
                transport_available: value.shared.transport_available,
            },
        }
    }
}

impl From<PublicServiceRulesV1> for RulesInput {
    fn from(value: PublicServiceRulesV1) -> Self {
        Self {
            version: value.version, adoption_v2: None, first_assignment: value.first_assignment,
            predecessor_assignment: value.predecessor_assignment,
            predecessor_generation: value.predecessor_generation,
            default_rules_version: value.default_rules_version, court: value.court,
            shared: SharedInput {
                positions: value.shared.positions, total: value.shared.total, ordinary: value.shared.ordinary,
                retained_bytes: value.shared.retained_bytes, io_available: value.shared.io_available,
                transport_available: value.shared.transport_available,
            },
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

fn normal_params(ctx: &Ctx) -> Result<(Params, Option<Value>), CliError> {
    let network = NetworkId::from_str(&ctx.network).map_err(error)?;
    if network != NetworkId::with_suffix(NetworkType::Testnet, 12)
        || ctx.paid_devnet.is_some() || ctx.palw_drill_genesis_salt.is_some()
    {
        return Err(error("public GC2 preparation requires ordinary testnet-12 without a drill or paid-devnet profile"));
    }
    // Reuse the ordinary base constructor without its unbounded file reader.
    // This command reads the exact historical file once under its own bound.
    let mut base_ctx = ctx.clone();
    base_ctx.override_params_file = None;
    let (base, salt) = crate::wallet::chain_params(&base_ctx, network)?;
    if salt.is_some() { return Err(error("public GC2 cannot use a drill genesis")); }
    let (params, source) = if let Some(path) = ctx.override_params_file.as_deref() {
        let (overrides, bytes) = read_json::<OverrideParams>(path, OVERRIDE_BYTES)?;
        (base.override_params(overrides).map_err(error)?,
            Some(json!({"path":path, "sha256":sha256(&bytes)})))
    } else { (base, None) };
    params.validate_palw_v2().map_err(error)?;
    Ok((params, source))
}

fn install(
    prior: Params, activation: PublicActivationV1, schedule: Option<SchedulePolicy>,
) -> Result<Params, CliError> {
    if prior.palw_public_gc2.is_some() || prior.public_gc2_predecessor().is_some() {
        return Err(error("prepare needs the historical configuration before public GC2 activation"));
    }
    let mut input = OverrideParams::from(prior.clone());
    input.palw_public_gc2 = Some(activation);
    input.palw_public_gc2_predecessor = Some(Box::new(OverrideParams::from(prior.clone())));
    if let Some(schedule) = schedule { input.palw_exec_schedule = Some(schedule); }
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
    let activation = configured.palw_public_gc2.and_then(|profile| profile.public_activation())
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
        PublicGc2Cmd::Prepare { manifest, rules, schedule_policy, out } => {
            if ctx.override_params_file.is_none() {
                return Err(error("prepare requires global --override-params-file naming the exact historical T12 configuration"));
            }
            let (prior, prior_input) = normal_params(ctx)?;
            let manifest_bytes = read_bounded(&manifest, MAX_MANIFEST_BYTES as u64)?;
            let decoded = IsolatedGc2Manifest::from_bytes(&manifest_bytes).map_err(error)?;
            if decoded.to_bytes().map_err(error)? != manifest_bytes {
                return Err(error("manifest is not canonically encoded"));
            }
            let (rules_input, rules_bytes) = read_json::<RulesInput>(&rules, RULES_BYTES)?;
            let schedule = schedule_policy.as_deref().map(|path| read_json::<SchedulePolicy>(path, RULES_BYTES)).transpose()?;
            let schedule_source = schedule.as_ref().map(|(_, bytes)| json!({
                "path":schedule_policy, "sha256":sha256(bytes),
            }));
            let activation = PublicActivationV1 { version:rules_input.version, manifest:decoded, adoption_v2: rules_input.adoption_v2, rules:rules_input.into() };
            let configured = install(prior, activation, schedule.map(|(policy, _)| policy))?;
            let mut bytes = serde_json::to_vec_pretty(&OverrideParams::from(configured.clone())).map_err(error)?;
            bytes.push(b'\n');
            if bytes.len() as u64 > OVERRIDE_BYTES { return Err(error("complete override exceeds the CLI output bound")); }
            let output = report(&configured, json!({
                "action":"prepare", "path":out, "sha256":sha256(&bytes), "historicalConfigInput":prior_input,
                "manifestInput":{"path":manifest,"sha256":sha256(&manifest_bytes)},
                "rulesInput":{"path":rules,"sha256":sha256(&rules_bytes)},
                "schedulePolicyInput":schedule_source,
            }))?;
            save_new(&out, &bytes)?;
            print_report(ctx, output)
        }
        PublicGc2Cmd::EncodeMinimal { input, out } => {
            let fields = read_bounded(&input, MAX_MINIMAL_BYTES as u64)?;
            let value = PublicMinimalActivationV1::from_fields_json(&fields).map_err(error)?;
            let bytes = value.to_bytes().map_err(error)?;
            save_new(&out, &bytes)?;
            print_report(ctx, json!({"action":"encode-minimal","path":out,"sha256":sha256(&bytes),
                "input":{"path":input,"sha256":sha256(&fields)},"descriptor":value.view().map_err(error)?,
                "bootstrapAuditPerformed":false,"activationPerformed":false}))
        }
        PublicGc2Cmd::PrepareMinimal { descriptor, out } => {
            if ctx.override_params_file.is_none() {
                return Err(error("prepare-minimal requires the exact public P2 V2 configuration via --override-params-file"));
            }
            let (mut prior, prior_input) = normal_params(ctx)?;
            let input = read_bounded(&descriptor, MAX_MINIMAL_BYTES as u64)?;
            let value = PublicMinimalActivationV1::from_bytes(&input).map_err(error)?;
            prior.install_public_minimal_activation(value).map_err(error)?;
            let mut bytes = serde_json::to_vec_pretty(&OverrideParams::from(prior.clone())).map_err(error)?;
            bytes.push(b'\n');
            if bytes.len() as u64 > OVERRIDE_BYTES { return Err(error("complete override exceeds the CLI output bound")); }
            let output = report(&prior, json!({
                "action":"prepare-minimal","path":out,"sha256":sha256(&bytes),"previousConfigInput":prior_input,
                "descriptorInput":{"path":descriptor,"sha256":sha256(&input)},
            }))?;
            save_new(&out, &bytes)?;
            print_report(ctx, output)
        }
        PublicGc2Cmd::Inspect { input } => {
            let (base, base_input) = normal_params(ctx)?;
            let (overrides, bytes) = read_json::<OverrideParams>(&input, OVERRIDE_BYTES)?;
            if overrides.palw_public_gc2.is_none() || overrides.palw_public_gc2_predecessor.is_none() {
                return Err(error("inspect requires a complete public override with an explicit historical predecessor"));
            }
            let input_value = serde_json::from_slice::<Value>(&bytes).map_err(error)?;
            let configured = base.override_params(overrides).map_err(error)?;
            configured.validate_palw_v2().map_err(error)?;
            // Compare with the fully resolved export, so ignored keys or a
            // partial overlay cannot masquerade as the prepared complete file.
            if input_value != serde_json::to_value(OverrideParams::from(configured.clone())).map_err(error)? {
                return Err(error("input is not a canonical complete override; prepare it through this command"));
            }
            print_report(ctx, report(&configured, json!({
                "action":"inspect", "path":input, "sha256":sha256(&bytes), "baseConfigInput":base_input,
            }))?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_budget_json_has_no_omitted_or_unknown_fields() {
        let input = json!({
            "positions":1, "total":[1,2,3,4,5,6], "ordinary":[0,1,1,1,1,1],
            "retained_bytes":7, "io_available":8, "transport_available":9,
        });
        let parsed: SharedInput = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), input);
        let mut missing = input.clone(); missing.as_object_mut().unwrap().remove("io_available");
        assert!(serde_json::from_value::<SharedInput>(missing).is_err());
        let mut unknown = input; unknown["defaults"] = json!(true);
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
