//! Verify the isolated genesis and its release economics using the node's consensus loader.
#[cfg(feature = "private-integration-config")]
fn main() -> Result<(), String> {
    use std::path::Path;

    let args: Vec<_> = std::env::args().skip(1).collect();
    let [network, manifest, digest, economics] = args.as_slice() else {
        return Err("expected NETWORK MANIFEST SHA256 RELEASE_PROFILE".into());
    };
    let manifest = kaspa_consensus_core::config::paid_devnet::GenesisManifest::load_pinned(network, Path::new(manifest), digest)?;
    let mut summary = manifest.summary().map_err(|e| e.to_string())?;
    let params = manifest.assemble(Path::new(economics))?;
    summary["consensusParamsId"] = params.consensus_params_id().to_string().into();
    summary["consensusScheduleId"] = params.consensus_schedule_id().to_string().into();
    let base = params.paid_devnet_manifest()
        .and_then(|manifest| manifest.predecessor_params())
        .ok_or("missing authenticated recovery terms")?;
    summary["predecessorParamsId"] = base.to_string().into();
    if summary["shortCourtProfile"] == true {
        let daa = params.palw_deferred_award_fence().ok_or("missing short Court fence")?.daa_score();
        let clock = params.palw_winner_court_clock.ok_or("missing short Court clock")?;
        let post_final = params.palw_post_final_policy_at(daa).ok_or("missing short Court post-Final policy")?;
        summary["courtTiming"] = serde_json::json!({ "court_clock": clock, "post_final": post_final });
    }
    println!("{summary}");
    Ok(())
}
