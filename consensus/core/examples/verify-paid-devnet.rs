//! Verify the isolated genesis and its release economics using the node's consensus loader.
#[cfg(feature = "private-integration-config")]
fn main() -> Result<(), String> {
    use kaspa_consensus_core::config::paid_devnet::GenesisManifest;
    use std::path::Path;

    let args: Vec<_> = std::env::args().skip(1).collect();
    let [network, manifest, digest, economics] = args.as_slice() else {
        return Err("expected NETWORK MANIFEST SHA256 RELEASE_PROFILE".into());
    };
    let mut pin = [0; 32];
    if digest.len() != 64 {
        return Err("expected a 64-hex manifest pin".into());
    }
    faster_hex::hex_decode(digest.as_bytes(), &mut pin).map_err(|e| e.to_string())?;
    let manifest = GenesisManifest::load(network.parse().map_err(|e: kaspa_consensus_core::network::NetworkIdError| e.to_string())?, Path::new(manifest), pin)
        .map_err(|e| e.to_string())?;
    let mut summary = manifest.summary().map_err(|e| e.to_string())?;
    let params = manifest.assemble(Path::new(economics))?;
    summary["consensusParamsId"] = params.consensus_params_id().to_string().into();
    summary["consensusScheduleId"] = params.consensus_schedule_id().to_string().into();
    println!("{summary}");
    Ok(())
}
