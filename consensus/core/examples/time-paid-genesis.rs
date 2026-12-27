//! Measure only the local paid TB1 profile loader used before CLI dispatch.
//! One process per observation. No RPC, keys, signing, or persisted state.
#[cfg(not(feature = "private-integration-config"))]
fn main() -> Result<(), &'static str> {
    Err("private-integration-config required")
}

#[cfg(feature = "private-integration-config")]
fn main() -> Result<(), String> {
    use kaspa_consensus_core::config::paid_devnet::GenesisManifest;
    use std::{path::Path, time::Instant};

    let args: Vec<_> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [option] if option == "--version") {
        println!("time-paid-genesis {}", kaspa_utils::git::version_with_commit());
        return Ok(());
    }
    let [network, file, pin, economics, flag, rules, rules_pin] = args.as_slice() else {
        return Err("expected devnet-1 MANIFEST SHA256 ECONOMICS --tb1-generation-rules FILE SHA256".into());
    };
    if network != "devnet-1" || flag != "--tb1-generation-rules" {
        return Err("only the isolated paid TB1 profile is supported".into());
    }
    let start = Instant::now();
    let manifest = GenesisManifest::load_pinned(network, Path::new(file), pin)?;
    let loaded = Instant::now();
    let mut params = manifest.assemble(Path::new(economics))?;
    let assembled = Instant::now();
    params.install_isolated_tb1_generation_file(Path::new(rules), rules_pin)?;
    params.check_isolated_exec_annex_binding()?;
    let installed = Instant::now();
    let result = serde_json::json!({
        "consensusParamsId": params.consensus_params_id().to_string(),
        "consensusScheduleId": params.consensus_schedule_id().to_string(),
        "loadNs": (loaded - start).as_nanos(),
        "assembleNs": (assembled - loaded).as_nanos(),
        "installAndCheckNs": (installed - assembled).as_nanos(),
    });
    println!("{result}");
    Ok(())
}
