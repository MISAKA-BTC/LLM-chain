//! Read-only checks for explicitly requested holder, Court and resident duties.
//! The selected producer, authority and available coins are checked again
//! by their own workers. An old Final-only holder needs none of this.
use super::successor_exchange::funding::bounded_packet;
use crate::args::Args;
use kaspa_consensus_core::{Hash64, config::params::Params, palw_mode_v2::PalwConsensusMode};
use std::{io, path::Path};

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

/// u64::MAX queries the configured capability only. The accepting DAA is
/// checked by the worker again when a duty becomes actionable.
pub(crate) fn enrollment_plan(params: &Params, root: &Path) -> io::Result<super::Tb1BootstrapPlan> {
    if params.palw_tb1_common_roles_cut().is_some() {
        return Err(invalid("common TB1 duty uses the selected common Bond roster"));
    }
    let plan: super::Tb1BootstrapPlan = super::read_configuration(&root.join("plan.borsh"))?;
    if super::holder_plan_at(params, u64::MAX) != Some(plan.id()) {
        return Err(invalid("holder plan differs from node genesis"));
    }
    Ok(plan)
}

pub(crate) fn court(params: &Params, root: &Path) -> io::Result<()> {
    super::managed_gc::Controller::preflight(root, params)?;
    super::ReadyFees::<()>::read_plan(root)?.ok_or_else(|| invalid("missing Court funding"))?.preflight(params, true)
}

pub(crate) fn holder(args: &Args, params: &Params, root: &Path) -> Result<(), &'static str> {
    if params.palw_tb1_common_roles_cut().is_none()
        && super::holder_plan_at(params, u64::MAX).is_none()
        && params.isolated_gc2_profile().is_none()
    {
        return Err("no native TB1 duty configured for this genesis");
    }
    if super::direct_gateway::waiting(root, params).map_err(|_| "invalid direct gateway scope")?.is_some() {
        return Ok(());
    }
    // The shell of a W10 Holder has no signer, exchange or funding worker.
    // The complete ordinary preflight is run again before the first mount.
    if super::direct_pending::waiting(root, params).map_err(|_| "invalid direct Holder resource reservation")?.is_some() {
        return Ok(());
    }
    if super::successor_exchange::KeyRelay::preflight(root, params).map_err(|_| "invalid elected KEY relay authority")? {
        return Ok(());
    }
    super::managed_gc::Controller::preflight(root, params).map_err(|_| "invalid managed archive capacity or directory layout")?;
    let fees = super::ReadyFees::<()>::read_plan(root).map_err(|_| "invalid holder fee inputs, resource limits or task settings")?;
    let exchange = super::successor_exchange::Exchange::preflight(root, params).map_err(|_| "invalid common holder settings or peer scope")?;
    let miner = super::minimal_miner_gateway::Gateway::preflight(root, params).map_err(|_| "invalid minimal owner worker or policy")?;
    let review = super::minimal_review_gateway::Gateway::preflight(root, params).map_err(|_| "invalid minimal review worker or policy")?;
    let panel = super::gc2_panel_gateway::Gateway::preflight(root, params).map_err(|_| "invalid GC2 panel worker or policy")?;
    if [exchange, miner, review, panel, fees.is_some()].into_iter().filter(|configured| *configured).count() > 1 {
        return Err("independent holder duties require separate custody directories");
    }
    let publication = inspect(args, params, root).map_err(|_| "resident publication requires matching genesis, profile, exchange and local services")?;
    if exchange {
        return super::successor_exchange::funding::preflight(root, params, publication).map_err(|_| "invalid common funding or operation policy");
    }
    if miner || review || panel {
        return Ok(());
    }
    if params.palw_tb1_common_roles_cut().is_some() || super::holder_plan_at(params, u64::MAX).is_none() {
        return Err("common holder requires successor peers or a configured independent duty");
    }
    if let Some(plan) = &fees {
        plan.preflight(params, false).map_err(|_| "holder authority differs from the selected PANEL or fee plan")?;
        if plan.material_only_genesis.is_some() {
            return Ok(());
        }
    } else if params.palw_fast_final600.is_some() {
        return Err("FastFinal600 holder requires funded operation authority");
    }
    let plan = enrollment_plan(params, root).map_err(|_| "bootstrap holder requires its configured plan")?;
    if let Some(panel) = fees.as_ref().and_then(|f| f.panel_close.as_ref())
        && super::holder_panel_policy_at(params, plan.rounds[0][1]) != Some(panel.policy.id())
    {
        return Err("bootstrap PANEL policy differs from configured schedule");
    }
    let peers = super::VssExchange::read_peers(root).map_err(|_| "invalid bootstrap VSS peers")?;
    if peers.is_none() && fees.as_ref().is_some_and(|f| f.requires_exchange()) {
        return Err("funded bootstrap publication requires VSS peers");
    }
    Ok(())
}

// Retain only the service inputs used by inspect/check_services during a
// delayed mount. Never retain unrelated daemon credentials in Holder state.
pub(super) fn launch_services(args: &Args) -> Args {
    let mut service = Args::default();
    service.palw_produce = args.palw_produce;
    service.palw_producer_key.clone_from(&args.palw_producer_key);
    service.palw_producer_bond.clone_from(&args.palw_producer_bond);
    service.palw_producer_class.clone_from(&args.palw_producer_class);
    service.palw_heartbeat_miner_address.clone_from(&args.palw_heartbeat_miner_address);
    service.palw_riders = args.palw_riders;
    service
}

fn check_services(args: &Args, base: Hash64, queue: &Path, legacy: bool) -> io::Result<()> {
    if !args.palw_produce
        || args.palw_producer_key.as_ref().is_none_or(|s| s.trim().is_empty())
        || args.palw_riders != 0
        || legacy
        || args.palw_producer_class.as_ref().is_some_and(|class| class.parse::<Hash64>().ok() != Some(base))
    {
        return Err(invalid("resident Award requires the ordinary local BASE producer, its signing key and zero riders"));
    }
    if args.palw_heartbeat_miner_address.as_ref().is_none_or(|s| s.trim().is_empty()) {
        return Err(invalid("resident Award requires the local heartbeat publisher"));
    }
    if !queue.symlink_metadata()?.is_dir() {
        return Err(invalid("resident Award requires a producer queue directory"));
    }
    Ok(())
}

fn inspect(args: &Args, params: &Params, root: &Path) -> io::Result<Option<Hash64>> {
    let Some((cfg, id)) = super::successor_exchange::Exchange::publication(root, params)? else { return Ok(None) };
    if bounded_packet(&root.join("successor-peers.json"), 65536)?.is_none() {
        return Err(invalid("resident Award requires the configured common holder exchange"));
    }
    if cfg.award_limits().is_none() {
        return Ok(Some(id));
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("resident Award requires an adopted PALW profile"));
    };
    if args.palw_producer_bond.is_none()
        && !kaspa_consensus_core::config::params::palw_genesis_objects_have_no_bond_v1(&bundle.genesis_objects)
    {
        return Err(invalid("resident Award producer lacks its required bond"));
    }
    if params.palw_heartbeat_lane_fence().is_none()
        || params.palw_common_admission_v1_fence().is_none()
    {
        return Err(invalid("resident Award lacks the configured heartbeat, profile or common admission schedule"));
    }
    let path = std::env::var_os("MISAKA_MOE3_SOURCE_REQUEST")
        .filter(|p| !p.is_empty())
        .ok_or_else(|| invalid("resident Award lacks MISAKA_MOE3_SOURCE_REQUEST"))?;
    check_services(args, bundle.base_class_id, Path::new(&path), std::env::var_os("MISAKA_PRIVATE_SOURCE_ONLY").is_some())?;
    Ok(Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn court_preflight_binds_genesis_and_unique_inputs_before_reading_seeds() {
        let root = tempfile::tempdir().unwrap();
        let p = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let input = Hash64::from_u64_word(31);
        let write = |genesis: Hash64, second: u32, cap: u64| {
            let spec = serde_json::json!({
                "maximum_fee_sompi": cap, "material_only_genesis": genesis,
                "outpoints": [[null,null,null,null],[null,null,null,null]],
                "panel_material": {
                    "public_request": true, "history_filing_directory": "history",
                    "outpoints": [format!("{input}:0"), format!("{input}:{second}")]
                }
            });
            std::fs::write(root.path().join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
        };
        write(p.genesis.hash, 1, 100);
        court(&p, root.path()).unwrap();
        for (genesis, index, cap) in [(input, 1, 100), (p.genesis.hash, 0, 100), (p.genesis.hash, 1, 0)] {
            write(genesis, index, cap);
            assert!(court(&p, root.path()).is_err());
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn managed_archive_limits_and_disjoint_roots_are_checked_without_retaining_authority() {
        let root = tempfile::tempdir().unwrap();
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        for name in ["archive", "backup", "archive/nested"] {
            std::fs::create_dir(root.path().join(name)).unwrap();
        }
        for (backup, live, expected) in [("backup", 1, true), ("archive/nested", 1, false), ("backup", 3, false)] {
            let plan = serde_json::json!({
                "version": 1, "genesis": params.genesis.hash,
                "maximum_total_claims": 2, "maximum_live_claims": live, "maximum_payload_bytes_per_claim": 1024,
                "pairs": [{"directory": "archive", "backup": backup}]
            });
            std::fs::write(root.path().join("managed-court-archives-v1.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
            let ready = super::super::managed_gc::Controller::preflight(root.path(), &params);
            assert_eq!(matches!(ready, Ok(true)), expected);
            assert!(!root.path().join("managed-court-archive-authority-v1").exists());
        }
    }

    #[test]
    fn incomplete_resident_job_cannot_create_a_holder_lease_or_journal() {
        let root = tempfile::tempdir().unwrap();
        let p = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let args = Args::default();
        std::fs::write(root.path().join("successor-peers.json"), br#"{"listen":"127.0.0.1:9100","endpoints":{}}"#).unwrap();
        holder(&args, &p, root.path()).unwrap();
        std::fs::write(root.path().join("resident-job-template-v2.borsh"), [0]).unwrap();
        assert!(holder(&args, &p, root.path()).is_err());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn bootstrap_enrollment_rejects_a_foreign_plan_before_loading_identity() {
        let root = tempfile::tempdir().unwrap();
        let p = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let plan = super::super::Tb1BootstrapPlan {
            isolation: Hash64::from_u64_word(7), holder_keys: [[0; 2592]; 4],
            exchange_blue: 1, complaint_blue: 2, reveal_blue: 3, consistent_blue: 4, ready_blue: 5,
            rounds: [[6, 7, 8], [9, 10, 11]],
        };
        std::fs::write(root.path().join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
        let error = super::super::enroll_tb1_holder(&p, root.path()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn direct_mount_rechecks_the_producer_and_heartbeat_from_launch() {
        let dir = tempfile::tempdir().unwrap();
        let base = Hash64::from_u64_word(1);
        let mut args = Args::default();
        args.palw_produce = true;
        args.palw_producer_key = Some("owner".into());
        args.palw_producer_bond = Some(format!("{base}:0"));
        args.palw_heartbeat_miner_address = Some("address".into());
        args.palw_producer_class = Some(base.to_string());
        args.palw_riders = 0;
        let launch = launch_services(&args);
        assert_eq!(launch.palw_producer_bond, args.palw_producer_bond);
        check_services(&launch, base, dir.path(), false).unwrap();
        assert!(check_services(&launch, Hash64::from_u64_word(2), dir.path(), false).is_err());
        args.palw_riders = 1;
        assert!(check_services(&launch_services(&args), base, dir.path(), false).is_err());
        args.palw_riders = 0;
        args.palw_heartbeat_miner_address = None;
        assert!(check_services(&launch_services(&args), base, dir.path(), false).is_err());
    }

    #[test]
    fn no_grant_can_make_a_missing_or_incompatible_producer_ready() {
        let dir = tempfile::tempdir().unwrap();
        let base = Hash64::from_u64_word(1);
        let mut args = Args::default();
        assert!(check_services(&args, base, dir.path(), false).is_err());
        args.palw_produce = true;
        args.palw_producer_key = Some("key".into());
        assert!(check_services(&args, base, dir.path(), false).is_err());
        args.palw_heartbeat_miner_address = Some("address".into());
        check_services(&args, base, dir.path(), false).unwrap();
        assert!(check_services(&args, base, dir.path(), true).is_err());
        let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        assert!(check_services(&args, base, file.path(), false).is_err());
        args.palw_riders = 1;
        assert!(check_services(&args, base, dir.path(), false).is_err());
        args.palw_riders = 0;
        args.palw_producer_class = Some(Hash64::from_u64_word(2).to_string());
        assert!(check_services(&args, base, dir.path(), false).is_err());
    }
}
