//! Startup only checks available inputs. A successful check is neither a
//! release decision nor evidence of a selected assignment, funds or a win.
use super::*;
use kaspa_consensus_core::{config::Config, palw_mode_v2::PalwConsensusMode, palw_state_v2::PalwConsensusObjectV2};

pub mod readiness;

fn requested_network(args: &Args) -> Result<kaspa_consensus_core::network::NetworkId, String> {
    if [args.testnet, args.devnet, args.simnet].into_iter().filter(|on| *on).count() > 1 {
        return Err("select only one network".into());
    }
    Ok(args.network())
}

// Resolve these before profile installation, including when the caller
// supplies Args directly for enrollment or a startup preflight.
fn has_drill_settings(args: &Args) -> bool {
    args.palw_model_devnet_daa.is_some()
        || args.palw_shard_court_devnet_daa.is_some()
        || args.palw_shard_licensing_devnet_daa.is_some()
        || args.palw_held_context_devnet
        || args.palw_execution_lane_devnet.is_some()
        || args.palw_model_registry_devnet_daa.is_some()
        || args.palw_economic_payout_devnet_daa.is_some()
        || args.palw_work_target_devnet_daa.is_some()
        || args.palw_single_lottery_devnet_daa.is_some()
        || args.palw_verification_v2_devnet_daa.is_some()
        || args.palw_verification_s3_devnet_daa.is_some()
        || args.palw_verification_s2_devnet_daa.is_some()
        || args.palw_readiness_v2_devnet_daa.is_some()
        || args.palw_anchor_clock_devnet_daa.is_some()
        || args.palw_artifact_root_ownership_devnet_daa.is_some()
        || args.palw_canonical_work_devnet_daa.is_some()
        || args.palw_admission_independence_devnet_daa.is_some()
        || args.palw_fp_derived_work_devnet_daa.is_some()
        || args.palw_devnet_floor_only
        || args.palw_improve_evaluate
        || args.palw_tir_shard_declare.is_some()
        || args.palw_vertex_full_refs
        || args.palw_no_artifact_pin
        || !args.palw_drill_kernel_inject.is_empty()
        || args.palw_drill_kernel_flood != 0
        || args.palw_drill_genesis_salt.is_some()
        || args.palw_drill_manifest_ingress.is_some()
        || args.palw_drill_protected_planning.is_some()
        || args.palw_drill_write_keyring.is_some()
        || args.palw_drill_fence_at.is_some()
        || args.palw_drill_fence2_at.is_some()
        || args.palw_drill_fence3_at.is_some()
        || args.palw_drill_model_court_at.is_some()
        || args.palw_drill_capacity_step2_at.is_some()
        || args.palw_drill_capacity_network_room_at.is_some()
        || args.palw_drill_capacity_network_verify_at.is_some()
        || args.palw_drill_capacity_step3_at.is_some()
        || args.palw_drill_capacity_rho100_at.is_some()
        || args.palw_drill_capacity_step4_at.is_some()
        || args.palw_drill_capacity_step5_at.is_some()
        || args.palw_drill_capacity_emission_at.is_some()
        || args.palw_drill_capacity_multi_claim_at.is_some()
        || args.palw_drill_capacity_rho_breaker_at.is_some()
        || args.palw_drill_tir_at.is_some()
        || args.palw_drill_tir2_at.is_some()
        || args.palw_drill_gen_at.is_some()
        || args.palw_drill_useful_work_at.is_some()
        || args.palw_drill_real_submit_delay_s.is_some()
        || args.palw_drill_floor_ignore_policy
        || args.palw_drill_anchor_duty_after_slots.is_some()
        || args.palw_drill_decode_rules_at.is_some()
        || args.palw_drill_fp_v5_at.is_some()
        || args.palw_drill_fp_constraint_at.is_some()
        || args.palw_drill_fp_prefix_at.is_some()
        || args.palw_drill_fp_prefix_inherit_at.is_some()
        || args.palw_drill_fp_tokenizer_at.is_some()
        || args.palw_drill_fp_constraint2_at.is_some()
        || args.palw_drill_adapter_at.is_some()
        || args.palw_drill_held_chunks_at.is_some()
        || args.palw_drill_vertex_at.is_some()
        || args.palw_drill_witness_at.is_some()
        || args.palw_drill_audit_mesh_at.is_some()
        || args.palw_drill_capped_at.is_some()
        || args.palw_drill_class_seating_at.is_some()
        || args.palw_drill_panel_liveness_at.is_some()
        || args.palw_drill_int11_at.is_some()
        || args.palw_drill_int13_at.is_some()
        || args.palw_drill_full_activation_at.is_some()
        || args.palw_drill_improve_at.is_some()
        || args.palw_drill_tir_shard_at.is_some()
        || args.palw_drill_tamper_eval.is_some()
        || args.palw_drill_fence4_at.is_some()
        || args.palw_drill_tamper_leaf.is_some()
        || args.palw_drill_tamper_boundary.is_some()
        || args.palw_drill_tamper_fp_leaf.is_some()
        || args.palw_drill_tamper_tir_frame.is_some()
        || args.palw_drill_challenge_all
        || args.palw_drill_answer_only
        || args.palw_drill_refuse_leaf_evidence
        || args.palw_drill_collude_with.is_some()
        || args.palw_drill_withhold_held_da
        || args.palw_drill_tamper_auto_leaf
        || args.palw_drill_fault.is_some()
        || args.palw_drill_sparse_fault_seed.is_some()
        || args.palw_drill_fp_fault.is_some()
        || args.palw_drill_withhold_all_da
        || !args.palw_drill_extra_seat.is_empty()
        || args.palw_drill_extra_seat_collude_with.is_some()
        || args.palw_drill_vertex_equivocate_at.is_some()
}

pub(super) fn resolve(args: &Args, private: Option<&Config>) -> Result<Params, String> {
    let network = requested_network(args)?;
    if private.is_some() && (args.palw_drill_genesis_salt.is_some() || args.override_params_file.is_some()) {
        return Err("private configuration already supplies the complete release".into());
    }
    if private.is_some_and(|cfg| cfg.params.net != network) {
        return Err("private configuration differs from the requested network".into());
    }
    if network.is_mainnet() || network == kaspa_consensus_core::config::params::t13::NETWORK {
        if private.is_some() || has_drill_settings(args) {
            return Err("public Genesis release cannot use a private configuration or drill".into());
        }
        let base = mainnet_activation::shipped_network(network)?;
        return match &args.override_params_file {
            Some(path) => mainnet_activation::load(base, Path::new(path)),
            None => base.validated_runtime_params(),
        };
    }
    let base = match private {
        Some(config) => config.params.clone(),
        None => mainnet_activation::shipped_network(network)?,
    };
    if args.palw_drill_genesis_salt.is_some() && args.override_params_file.is_some() {
        return Err("a salted Genesis cannot replace a parameter override".into());
    }
    match &args.override_params_file {
        None => Ok(base),
        Some(path) => {
            let raw = fs::read_to_string(path).map_err(|err| format!("cannot read override {path}: {err}"))?;
            let input: OverrideParams = serde_json::from_str(&raw).map_err(|err| format!("invalid override {path}: {err}"))?;
            base.override_params(input)
        }
    }
}

pub(super) fn runtime_config(args: &Args, params: Params) -> Result<Config, String> {
    ConfigBuilder::new(params).adjust_perf_params_to_consensus_params().apply_args(|config| args.apply_to_config(config)).try_build()
}

/// Resolve the release once. Keep private resources, but validate their effective
/// consensus settings through the same path as a command-line profile.
pub(super) fn configured(args: &Args, private: Option<Config>) -> ConfigResult<Config> {
    let params = resolve(args, private.as_ref()).map_err(ConfigError::ConsensusStartup)?;
    validate_resolved_args(args, &params)?;
    let net = params.net;
    let pinned = private.is_some() || params.uses_genesis_contract() || params.palw_public_gc2.is_some() || params.is_paid_devnet();
    let identity = |p: &Params| (p.genesis.hash, p.consensus_params_id(), p.consensus_schedule_id());
    // A compiled T12 PQ cut can extend the supplied history. Only the
    // canonical installer may supply it, never a process option.
    let expected = if pinned && private.is_none() && !params.uses_genesis_contract() {
        Some(identity(&params.clone().validated_runtime_params().map_err(ConfigError::ConsensusStartup)?))
    } else {
        pinned.then(|| identity(&params))
    };
    let config = match private {
        Some(mut cfg) => {
            cfg.params = params;
            args.apply_to_config(&mut cfg);
            // Private Rule E and paid Claim fixtures have already gone through
            // their dedicated factory validators. Only process options may change.
            cfg
        }
        None => runtime_config(args, params).map_err(ConfigError::ConsensusStartup)?,
    };
    if config.params.net != net || expected.is_some_and(|id| id != identity(&config.params)) {
        return Err(ConfigError::ConsensusStartup("runtime arguments changed the reviewed release".into()));
    }
    #[cfg(feature = "devnet-prealloc")]
    let config = {
        let mut config = config;
        if !config.initial_utxo_set.is_empty() {
            mainnet_activation::apply_preallocation(&mut config).map_err(ConfigError::ConsensusStartup)?;
        }
        config
    };
    validate_resolved_args(args, &config.params)?;
    Ok(config)
}

pub(super) fn prepare(args: &Args, config: &Config, app: &Path, enrollment: bool) -> Result<Startup, String> {
    crate::gc2_bootstrap::validate_startup_args(args)?;
    let p = &config.params;
    if enrollment && args.palw_gc2_bootstrap_audit_only {
        return Err("audit-only mode cannot enroll a holder".into());
    }
    let selected = if args.palw_gc2_bootstrap_audit_only {
        None
    } else {
        let db = app.join(p.net.to_prefixed()).join(DEFAULT_DATA_DIR);
        let wal = args.rocksdb_wal_dir.as_deref().map(Path::new);
        MultiConsensusManagementStore::preflight_selection(&db.join(META_DB), &db.join(CONSENSUS_DB), config, wal, enrollment)
            .map_err(|e| e.to_string())?
            .map(|(block, daa, importing)| {
                let (params, schedule) = p.consensus_ids_at_role_cut(daa);
                readiness::Selected { genesis: p.genesis.hash, block, daa, params, schedule, importing }
            })
    };
    if enrollment && selected.is_some_and(|s| s.importing) {
        return Err("wait for a stable executed chain before enrollment".into());
    }
    // Only the live process may install the bootstrap audit. Enrollment
    // validates the same release and history without installing recovery state.
    if enrollment && (args.palw_gc2_bootstrap_inputs.is_some() || args.palw_gc2_bootstrap_inputs_sha256.is_some()) {
        crate::gc2_bootstrap::audit_startup(
            p,
            args.palw_gc2_bootstrap_inputs.as_deref(),
            args.palw_gc2_bootstrap_inputs_sha256.as_deref(),
            true,
        )?;
    }
    if !enrollment
        && crate::gc2_bootstrap::audit_startup(
            p,
            args.palw_gc2_bootstrap_inputs.as_deref(),
            args.palw_gc2_bootstrap_inputs_sha256.as_deref(),
            args.palw_gc2_bootstrap_audit_only,
        )?
    {
        exit(0);
    }
    if !enrollment
        && kaspa_consensus::model::stores::gc2_bootstrap::recovery::using_pinned_generation(p)
        && (args.reset_db || args.palw_verified_resync || config.is_archival || args.rocksdb_wal_dir.is_some())
    {
        return Err(
            "GC2 recovery requires the incumbent DB, pruning and a generation-local WAL without reset or separate resync".into()
        );
    }
    inspect(args, config, app, selected)
}

pub fn enrollment_params(args: &Args) -> Result<Params, String> {
    let config = configured(args, None).map_err(|err| err.to_string())?;
    prepare(args, &config, &get_app_dir_from_args(args), true)?;
    Ok(config.params)
}

fn paid_requested(args: &Args) -> bool {
    // Default paid-ingress support and the deprecated panel/lane flags
    // do not request a duty. The operator must actually supply one.
    args.palw_produce || other_duties(args)
}

fn other_duties(args: &Args) -> bool {
    #[cfg(feature = "private-integration-config")]
    if args.private_extra_tb1_holder_dir.is_some() {
        return true;
    }
    args.palw_moe3_source_only
        || args.palw_exec_realtime
        || args.palw_register_bond
        || args.palw_register_class.is_some()
        || args.palw_producer_bond.is_some()
        || args.palw_kernel_producer
        || args.palw_kernel_register_class.is_some()
        || args.palw_kernel_post_job.is_some()
        || args.palw_tb1_holder_dir.is_some()
        || args.palw_tb1_standby.is_some()
        || args.palw_tb1_duty_transfer.is_some()
        || args.palw_tb1_enroll_dir.is_some()
        || args.palw_court_worker_dir.is_some()
        || !args.palw_public_claim.is_empty()
        || args.palw_challenge
}

#[derive(Debug, Default)]
pub(super) struct Startup {
    /// Fixed before opening the DB. No automatic promotion to paid work.
    pub base_recovery_only: bool,
    pub realtime_exec: bool,
}

// Called only after verifying the funded Mainnet release. A present but
// unreadable, dangling or malformed lineage must never select a new mode.
fn base_only_request(args: &Args, no_genesis_bond: bool, lineage: &Path) -> bool {
    no_genesis_bond
        && args.palw_produce
        && args.palw_fee_outpoint.is_none()
        && !other_duties(args)
        && args.palw_producer_class.is_none()
        && args.palw_riders == 0
        && args.palw_redemption_auth_dir.is_none()
        && args.palw_redemption_providers.is_none()
        && !args.palw_canonical_claims
        && !args.palw_improve_evaluate
        && args.palw_tir_shard_declare.is_none()
        && fs::symlink_metadata(lineage).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn check_identity(args: &Args, config: &Config, app: &Path) -> Result<Startup, String> {
    let p = &config.params;
    let mut startup = Startup::default();
    let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else {
        return Err("paid duties require a funded PALW chain".into());
    };
    let bond = args
        .palw_producer_bond
        .as_deref()
        .map(crate::palw_producer::parse_outpoint)
        .transpose()
        .map_err(|_| "invalid producer bond outpoint")?;
    let fee =
        args.palw_fee_outpoint.as_deref().map(crate::palw_producer::parse_outpoint).transpose().map_err(|_| "invalid fee outpoint")?;
    let initial = &bundle.genesis_objects;
    let no_genesis_bond = kaspa_consensus_core::config::params::palw_genesis_objects_have_no_bond_v1(initial);
    let placeholder = kaspa_consensus_core::config::params::palw_base_coinbase_recovery_bond_outpoint_v1();
    if bond == Some(placeholder) || fee == Some(placeholder) {
        return Err("the BASE recovery placeholder is neither a seat nor a payment input".into());
    }
    if args.palw_produce && bond.is_none() && !no_genesis_bond {
        return Err("production requires --palw-producer-bond for the signing identity".into());
    }
    if (args.palw_register_class.is_some() || args.palw_register_bond) && crate::palw_duties::palw_duty_plan_v1(args, p).panel.is_err()
    {
        return Err("registration requires an eligible panel identity".into());
    }
    if let Some(value) = &args.palw_producer_pay_address {
        let address = kaspa_addresses::Address::try_from(value.as_str()).map_err(|_| "invalid producer pay address")?;
        if address.version != kaspa_addresses::Version::PubKeyHashMlDsa87 || address.prefix != p.prefix() {
            return Err("producer pay address must be ML-DSA-87 P2PKH for this network".into());
        }
    }
    if let Some(class) = &args.palw_producer_class {
        class.parse::<kaspa_consensus_core::Hash64>().map_err(|_| "invalid producer class ID")?;
    }
    if args.palw_produce || args.palw_exec_realtime || args.palw_register_bond || bond.is_some() {
        let path = args.palw_producer_key.as_ref().ok_or("missing --palw-producer-key for the requested duty")?;
        let lineage = palw_panel_state_dir(app, p.net).join("palw-fee-outpoint");
        let previous = if args.palw_produce && fee.is_none() {
            if p.mainnet_paid_tb1_profile().is_some()
                && base_only_request(args, no_genesis_bond, &lineage)
                && std::env::var_os("MISAKA_MOE3_SOURCE_REQUEST").is_none()
                && std::env::var_os("MISAKA_PRIVATE_SOURCE_ONLY").is_none()
            {
                startup.base_recovery_only = true;
                None
            } else {
                let text =
                    fs::read_to_string(lineage).map_err(|_| "production needs --palw-fee-outpoint or a readable fee lineage")?;
                let candidates = crate::palw_panel::palw_fee_lineage_read_v1(&text);
                if candidates.is_empty() {
                    return Err("no usable fee outpoint in the persisted lineage".into());
                }
                Some(candidates)
            }
        } else {
            None
        };
        use kaspa_consensus_core::{config::premine, mldsa87_primitives::p2pkh_mldsa87_payload};
        let outputs = kaspa_consensus::consensus::genesis_initial_utxo_set(config)
            .into_iter()
            .collect::<kaspa_consensus_core::utxo::utxo_collection::UtxoCollection>();
        let genesis_transactions: std::collections::HashSet<_> = outputs.keys().map(|op| op.transaction_id).collect();
        let genesis_tx = |op: &kaspa_consensus_core::tx::TransactionOutpoint| {
            op.transaction_id == premine::premine_txid_for(p.net) || genesis_transactions.contains(&op.transaction_id)
        };
        let reserved = |op: &kaspa_consensus_core::tx::TransactionOutpoint| {
            initial.iter().any(|row| matches!(row, PalwConsensusObjectV2::BondRegistered { bond, .. } if bond.0 == *op))
        };
        if bond.is_some_and(|op| genesis_tx(&op) && !outputs.contains_key(&op)) {
            return Err("unknown Genesis bond outpoint".into());
        }
        let available = |op: &kaspa_consensus_core::tx::TransactionOutpoint| {
            *op != placeholder
                && Some(*op) != bond
                && !reserved(op)
                && (!genesis_tx(op) || outputs.get(op).is_some_and(|e| crate::palw_panel::palw_fee_funding_pays_v1(e.amount)))
        };
        if fee.as_ref().is_some_and(|op| !available(op)) || previous.as_ref().is_some_and(|v| !v.iter().any(available)) {
            return Err("fee outpoint is missing or reserved for collateral".into());
        }
        let seed = kaspa_pq_validator_core::load_validator_seed(path).map_err(|_| "cannot load --palw-producer-key")?;
        let key = kaspa_pq_validator_core::ValidatorKey::from_seed(seed);
        let owner = kaspa_hashes::blake2b_512_address_payload(key.public_key());
        // The selected UTXO set decides which rolling candidate survived
        // reorg. Only rule out statically impossible spends here.
        let possible = |op: &kaspa_consensus_core::tx::TransactionOutpoint| {
            available(op)
                && (!genesis_tx(op)
                    || outputs.get(op).and_then(|entry| p2pkh_mldsa87_payload(&entry.script_public_key)) == Some(owner))
        };
        if fee.is_some_and(|op| !possible(&op)) {
            return Err("fee outpoint is missing, reserved for collateral or belongs to another key".into());
        }
        if previous.is_some_and(|candidates| !candidates.iter().any(possible)) {
            return Err("no usable fee outpoint in the persisted lineage".into());
        }
        for row in initial {
            if let PalwConsensusObjectV2::BondRegistered { bond: id, pubkey, .. } = row {
                if bond == Some(id.0) && pubkey.as_slice() != key.public_key() {
                    return Err("producer key does not own the declared Genesis bond".into());
                }
            }
        }
    }
    Ok(startup)
}

fn inspect(args: &Args, config: &Config, app: &Path, selected: Option<readiness::Selected>) -> Result<Startup, String> {
    let report = readiness::evaluate(args, config, selected)?;
    if let Some(point) = report.point {
        info!(
            "Launch execution tip {} DAA {} transitional {} effective {:?}",
            point.block, point.daa, point.importing, report.effective
        );
    }
    info!(
        "Launch {} genesis {} params {} schedule {} isolated {}",
        report.network, report.genesis, report.params, report.schedule, report.isolated
    );
    for row in &report.checks {
        info!(
            "Launch {:?} {} version {:?} from {:?} required {} {:?}. {}. {}",
            row.stage, row.contract, row.version, row.from_daa, row.required, row.status, row.reason, row.resume
        );
    }
    report.require_requested()?;
    let mut startup = if paid_requested(args) { check_identity(args, config, app)? } else { Startup::default() };
    startup.realtime_exec = args.palw_exec_realtime;
    Ok(startup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fee_can_only_select_the_unseated_base_lane_without_other_duties() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lineage");
        let mut args = Args::default();
        args.palw_produce = true;
        assert!(base_only_request(&args, true, &file));
        assert!(!base_only_request(&args, false, &file));
        args.palw_register_bond = true;
        assert!(!base_only_request(&args, true, &file));
        args.palw_register_bond = false;
        args.palw_moe3_source_only = true;
        assert!(!base_only_request(&args, true, &file));
        args.palw_moe3_source_only = false;
        args.palw_producer_bond = Some("declared".into());
        assert!(!base_only_request(&args, true, &file));
        args.palw_producer_bond = None;
        args.palw_riders = 1;
        assert!(!base_only_request(&args, true, &file));
        args.palw_riders = 0;
        fs::write(&file, "malformed").unwrap();
        assert!(!base_only_request(&args, true, &file));
        let params = resolve(&args, None).unwrap();
        assert!(inspect(&args, &Config::new(params.clone()), dir.path(), None).unwrap_err().contains("funded Genesis"));
    }

    #[test]
    fn hash_only_default_is_readable_but_cannot_start_paid_duties() {
        let mut args = Args::default();
        assert!(!paid_requested(&args));
        let params = resolve(&args, None).unwrap();
        let app = Path::new(".");
        inspect(&args, &Config::new(params.clone()), app, None).unwrap();
        assert!(params.mainnet_paid_tb1_profile().is_none());
        args.palw_exec_realtime = true;
        assert!(inspect(&args, &Config::new(params.clone()), app, None).unwrap_err().contains("funded Genesis"));
        args.palw_exec_realtime = false;
        args.palw_tb1_holder_dir = Some("unused".into());
        assert!(inspect(&args, &Config::new(params.clone()), app, None).is_err());
        assert!(resolve(&args, Some(&Config::new(params.clone()))).is_err());
        args.palw_tb1_holder_dir = None;
        args.palw_tb1_enroll_dir = Some("unused".into());
        assert!(enrollment_params(&args).is_err());
        args.devnet = true;
        assert!(resolve(&args, Some(&Config::new(params))).is_err());
    }
}
