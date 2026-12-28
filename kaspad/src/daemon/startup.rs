//! Startup only checks available inputs. A successful check is neither a
//! release decision nor evidence of a selected assignment, funds or a win.
use super::*;
use kaspa_consensus_core::{
    config::{Config, params::try_mainnet_shipped_params},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::PalwConsensusObjectV2,
};

pub(super) fn resolve(args: &Args, private: Option<&Config>) -> Result<Params, String> {
    let network = args.network();
    if private.is_some_and(|cfg| cfg.params.net != network) {
        return Err("private configuration differs from the requested network".into());
    }
    if network.is_mainnet() {
        if private.is_some() || args.palw_drill_genesis_salt.is_some() || args.palw_drill_write_keyring.is_some() {
            return Err("Mainnet cannot use a private configuration or drill".into());
        }
        let base = try_mainnet_shipped_params()?;
        return match &args.override_params_file {
            Some(path) => mainnet_activation::load(base, Path::new(path)),
            None => base.validated_runtime_params(),
        };
    }
    let base = private.map(|config| config.params.clone()).unwrap_or_else(|| network.into());
    if private.is_none() && args.palw_drill_genesis_salt.is_none() && args.override_params_file.is_none() {
        kaspa_consensus_core::config::params::startup_genesis::verify_shipped(&base)?;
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

/// The enrollment command exits before create_core. Resolve its contract
/// before it can open any holder keys, journal or release outbox.
pub fn enrollment_params(args: &Args) -> Result<Params, String> {
    let params = resolve(args, None)?;
    validate_resolved_args(args, &params).map_err(|err| err.to_string())?;
    let config = runtime_config(args, params)?;
    inspect(args, &config.params, &get_app_dir_from_args(args))?;
    Ok(config.params)
}

fn paid_requested(args: &Args) -> bool {
    // Default paid-ingress support and the deprecated panel/lane flags
    // do not request a duty. The operator must actually supply one.
    args.palw_produce
        || args.palw_moe3_source_only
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

fn check_identity(args: &Args, p: &Params, app: &Path) -> Result<(), String> {
    let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else {
        return Err("paid duties require a funded PALW chain".into());
    };
    let bond = args.palw_producer_bond.as_deref().map(crate::palw_producer::parse_outpoint).transpose()?;
    let fee = args.palw_fee_outpoint.as_deref().map(crate::palw_producer::parse_outpoint).transpose()?;
    let initial = &bundle.genesis_objects;
    if args.palw_produce && bond.is_none() && !kaspa_consensus_core::config::params::palw_genesis_objects_have_no_bond_v1(initial) {
        return Err("production requires --palw-producer-bond for the signing identity".into());
    }
    if (args.palw_register_class.is_some() || args.palw_register_bond) && crate::palw_duties::palw_duty_plan_v1(args, p).panel.is_err()
    {
        return Err("registration requires an eligible panel identity".into());
    }
    if args.palw_produce || args.palw_exec_realtime || args.palw_register_bond || bond.is_some() {
        let path = args.palw_producer_key.as_ref().ok_or("missing --palw-producer-key for the requested duty")?;
        let seed = kaspa_pq_validator_core::load_validator_seed(path).map_err(|_| "cannot load --palw-producer-key")?;
        let key = kaspa_pq_validator_core::ValidatorKey::from_seed(seed);
        use kaspa_consensus_core::{config::premine, mldsa87_primitives::p2pkh_mldsa87_payload};
        let outputs = premine::genesis_premine_utxos_for(p.net);
        let genesis = premine::premine_txid_for(p.net);
        if bond.is_some_and(|op| op.transaction_id == genesis && !outputs.contains_key(&op)) {
            return Err("unknown Genesis bond outpoint".into());
        }
        let owner = kaspa_hashes::blake2b_512_address_payload(key.public_key());
        // The selected UTXO set decides which rolling candidate survived
        // reorg. Only rule out statically impossible spends here.
        let possible = |op: &kaspa_consensus_core::tx::TransactionOutpoint| {
            op.transaction_id != genesis
                || (outputs.get(op).and_then(|entry| p2pkh_mldsa87_payload(&entry.script_public_key)) == Some(owner)
                    && !initial.iter().any(|row| matches!(row, PalwConsensusObjectV2::BondRegistered { bond, .. } if bond.0 == *op)))
        };
        if let Some(op) = fee {
            if !possible(&op) {
                return Err("Genesis fee outpoint is missing, locked or belongs to another key".into());
            }
        } else if args.palw_produce {
            let path = palw_panel_state_dir(app, p.net).join("palw-fee-outpoint");
            let previous = fs::read_to_string(path).map_err(|_| "production needs --palw-fee-outpoint or a readable fee lineage")?;
            if !crate::palw_panel::palw_fee_lineage_read_v1(&previous).iter().any(possible) {
                return Err("no usable fee outpoint in the persisted lineage".into());
            }
        }
        for row in initial {
            if let PalwConsensusObjectV2::BondRegistered { bond: id, pubkey, .. } = row {
                if bond == Some(id.0) && pubkey.as_slice() != key.public_key() {
                    return Err("producer key does not own the declared Genesis bond".into());
                }
            }
        }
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
    Ok(())
}

pub(super) fn inspect(args: &Args, p: &Params, app: &Path) -> Result<(), String> {
    if !p.net.is_mainnet() {
        return Ok(());
    }
    let history = mainnet_activation::history(p)?;
    let Some(card) = p.mainnet_paid_tb1_profile() else {
        let missing = "Mainnet paid PALW unavailable. Supply a reviewed funded Genesis with collateral, duty keys, TIR openings, FIRSTL01, TB1 and MAD2MP02 before requesting paid duties";
        if paid_requested(args) {
            return Err(missing.into());
        }
        info!("{missing}. Starting the hash-only profile.");
        return Ok(());
    };
    let mut needs = Vec::new();
    if let Some(g) = p.palw_tb1_generation {
        if !g.receipt_calendar {
            needs.push("TB1 receipt calendar");
        }
        if g.restart.is_none() {
            needs.push("TB1 restart windows");
        }
        if !g.shared_job_capacity {
            needs.push("shared Job capacity");
        }
        if !g.protected_key_intake {
            needs.push("protected ROLE key intake");
        }
    } else {
        needs.push("TB1 generation");
    }
    if p.palw_public_court.is_none() {
        needs.push("public Court");
    }
    if p.palw_public_gc2.is_none() {
        needs.push("P2 with resident independent rounds");
    }
    let minimal = p.palw_public_gc2.and_then(|gc2| gc2.public_minimal_activation());
    if minimal.is_none() {
        needs.push("Minimal GC2");
    }
    if p.palw_tx_profile.is_none() {
        needs.push("market and POSITION terms");
    }
    if !p
        .palw_public_gc2
        .and_then(|gc2| gc2.public_activation())
        .is_some_and(|a| a.version == kaspa_consensus_core::palw_gc2::public_activation::MAINNET_MDC_VERSION)
    {
        needs.push("MDC-24 opening history and Court recovery policy");
    }
    if p.evm_pq_launch.is_none() {
        needs.push("Falcon launch");
    }
    let exec = minimal.is_some_and(|m| p.realtime_exec_active_at(m.activation_daa));
    if !exec {
        needs.push("approved EXEC v2, TX schedule and Minimal annex");
    }
    info!(
        "Mainnet Genesis {} paid TB1 cut {}. Reviewed activation stages {}. Selected duties and funds require live validation",
        p.genesis.hash,
        card.activation_daa,
        history.len()
    );
    if !needs.is_empty() {
        info!("Mainnet unconfigured stages: {}. Supply the corresponding approved release or activation history", needs.join(", "));
    }
    if args.palw_exec_realtime && (!exec || crate::palw_duties::palw_duty_plan_v1(args, p).round_lane.is_err()) {
        return Err("realtime EXEC requires a bonded lane, public EXEC v2, a validated market schedule and Minimal EXEC annex".into());
    }
    if args.palw_moe3_source_only && (!args.palw_produce || p.palw_fast_final600.is_none()) {
        return Err("MOE3 source production requires --palw-produce and a reviewed FastFinal600 schedule".into());
    }
    if args.palw_court_worker_dir.is_some() && p.palw_tb1_panel_policy_at(u64::MAX).is_none() {
        return Err("public Court service requires a reviewed Panel policy".into());
    }
    if paid_requested(args) {
        check_identity(args, p, app)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_only_default_is_readable_but_cannot_start_paid_duties() {
        let mut args = Args::default();
        assert!(!paid_requested(&args));
        let params = resolve(&args, None).unwrap();
        let app = Path::new(".");
        inspect(&args, &params, app).unwrap();
        assert!(params.mainnet_paid_tb1_profile().is_none());
        args.palw_exec_realtime = true;
        assert!(inspect(&args, &params, app).unwrap_err().contains("funded Genesis"));
        args.palw_exec_realtime = false;
        args.palw_tb1_holder_dir = Some("unused".into());
        assert!(inspect(&args, &params, app).is_err());
        assert!(resolve(&args, Some(&Config::new(params.clone()))).is_err());
        args.palw_tb1_holder_dir = None;
        args.palw_tb1_enroll_dir = Some("unused".into());
        assert!(enrollment_params(&args).is_err());
        args.devnet = true;
        assert!(resolve(&args, Some(&Config::new(params))).is_err());
    }
}
