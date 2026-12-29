//! The release part of ordinary startup, before custody, DB selection and I/O by services.
//! No synthetic tip, command to sign, or permission to activate a release is returned.
use super::{Args, Report, configured, evaluate, has_drill_settings, paid_requested};
use serde_json::{Value, json};

fn resolve_release(args: &Args) -> Result<Report, String> {
    if has_drill_settings(args) || args.simnet {
        return Err("offline release check requires ordinary network settings".into());
    }
    #[cfg(feature = "devnet-prealloc")]
    if args.num_prealloc_utxos.is_some() || args.prealloc_address.is_some() {
        return Err("offline release check excludes preallocation".into());
    }
    let config = configured(args, None).map_err(|err| err.to_string())?;
    if config.params.net.is_mainnet() && kaspa_consensus_core::config::premine::MAINNET_PREMINE_CEREMONY_PENDING {
        return Err("Mainnet premine custody ceremony is pending".into());
    }
    crate::gc2_bootstrap::validate_startup_args(args)?;
    crate::gc2_bootstrap::bootstrap_request(
        &config.params,
        args.palw_gc2_bootstrap_inputs.as_deref(),
        args.palw_gc2_bootstrap_inputs_sha256.as_deref(),
        args.palw_gc2_bootstrap_audit_only,
    )?;
    evaluate(args, &config, None)
}

/// Return the actual configured contracts even on a missing paid prerequisite.
/// A true result covers static configuration only. DB audits, worker identity,
/// funds, assignment, executable digest and live selection are separate checks.
pub fn check_release(args: &Args) -> Result<(Value, bool), String> {
    let report = resolve_release(args)?;
    let requested = report.require_requested().is_ok();
    let commit = crate::revision::hash_str();
    let pinned = commit.is_some_and(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit()) && s.bytes().any(|c| c != b'0'));
    let ordinary = !report.isolated
        && !cfg!(feature = "private-integration-config")
        && !cfg!(feature = "devnet-prealloc")
        && !kaspa_core::time::TEST_CLOCK_COMPILED;
    let accepted = pinned && ordinary && requested;
    let output = json!({
        "kind": "offlineReleaseV1",
        "commit": commit, "commitPresent": pinned,
        "arch": std::env::consts::ARCH, "os": std::env::consts::OS,
        "evm": cfg!(feature = "evm"),
        "testClockCompiled": kaspa_core::time::TEST_CLOCK_COMPILED,
        "privateConfigCompiled": cfg!(feature = "private-integration-config"),
        "preallocationCompiled": cfg!(feature = "devnet-prealloc"),
        "network": report.network.to_string(),
        "genesis": report.genesis.to_string(), "params": report.params.to_string(),
        "schedule": report.schedule.to_string(), "isolated": report.isolated,
        "paidRequested": paid_requested(args), "requestedContractsSatisfied": requested,
        "ordinary": ordinary, "staticChecksPassed": accepted,
        "selectionChecked": false, "bootstrapAudited": false, "signingAuthorized": false,
        "checks": report.checks
    });
    Ok((output, accepted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_parser_alone_can_request_offline_mode() {
        let argv = ["kaspad", "--check-release", "--devnet"];
        assert!(Args::parse(argv).is_err());
        let (args, requested) = Args::parse_node(argv).unwrap();
        assert!(requested && args.devnet);
        assert!(!Args::parse_node(["kaspad", "--devnet"]).unwrap().1);
        assert!(Args::parse_node(["kaspad", "--check-release", "--netsuffix=13"]).is_err());
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), "netsuffix = 13\n").unwrap();
        let config = format!("--configfile={}", file.path().display());
        assert!(Args::parse_node(["kaspad", "--check-release", &config]).is_err());
    }

    #[test]
    fn static_report_uses_the_real_release_without_a_selected_tip() {
        for opts in [&["--devnet"][..], &["--testnet", "--netsuffix=10"], &[]] {
            let (mut args, _) = Args::parse_node(["kaspad", "--check-release"].into_iter().chain(opts.iter().copied())).unwrap();
            let config = configured(&args, None).unwrap();
            let (output, accepted) = check_release(&args).unwrap();
            assert_eq!(output["genesis"], config.params.genesis.hash.to_string());
            assert_eq!(output["params"], config.params.consensus_params_id().to_string());
            assert_eq!(output["schedule"], config.params.consensus_schedule_id().to_string());
            assert_eq!(output["requestedContractsSatisfied"], true);
            assert_eq!(output["selectionChecked"], false);
            assert_eq!(output["bootstrapAudited"], false);
            assert_eq!(output["signingAuthorized"], false);
            assert_eq!(output["staticChecksPassed"], accepted);
            if kaspa_core::time::TEST_CLOCK_COMPILED || cfg!(feature = "private-integration-config") {
                assert!(!accepted);
            }
            args.palw_tb1_holder_dir = Some("never-open-this-holder".into());
            let (blocked, accepted) = check_release(&args).unwrap();
            assert!(!accepted);
            assert_eq!(blocked["paidRequested"], true);
            assert_eq!(blocked["requestedContractsSatisfied"], false);
            assert!(!blocked.to_string().contains("never-open-this-holder"));
        }
    }

    #[test]
    fn offline_check_never_substitutes_a_different_release_or_opens_an_inventory() {
        let (mut args, _) = Args::parse_node(["kaspad", "--check-release", "--testnet", "--netsuffix=13"]).unwrap();
        match configured(&args, None) {
            Err(_) => assert!(check_release(&args).is_err()),
            Ok(config) => assert_eq!(resolve_release(&args).unwrap().genesis, config.params.genesis.hash),
        }
        args.devnet = true;
        assert!(check_release(&args).is_err());
        args.testnet = false;
        args.palw_drill_genesis_salt = Some("01".repeat(32));
        assert!(check_release(&args).unwrap_err().contains("ordinary"));
        args.palw_drill_genesis_salt = None;
        args.palw_gc2_bootstrap_inputs = Some("/must-not-be-opened".into());
        assert!(check_release(&args).unwrap_err().contains("explicitly validated public activation"));
    }
}
