//! Verify the isolated genesis and its release economics using the node's consensus loader.
#[cfg(feature = "private-integration-config")]
fn main() -> Result<(), String> {
    use std::path::Path;

    let args: Vec<_> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [option] if option == "--version") {
        println!("verify-paid-devnet {}", kaspa_utils::git::version_with_commit());
        return Ok(());
    }
    if let [flag, base, base_pin, minimal, minimal_pin] = args.as_slice()
        && flag == "--initial-lease-preview"
    {
        use kaspa_consensus_core::{config::gc2_isolated, palw_gc2::minimal_activation_v1::IsolatedMinimalActivationV1};
        let manifest = gc2_isolated::load_pinned(Path::new(base), base_pin)?;
        let value = IsolatedMinimalActivationV1::load_pinned(Path::new(minimal), minimal_pin)?;
        let mut preview = value.initial_lease_preview(&manifest).map_err(|e| e.to_string())?;
        preview["baseSha256"] = base_pin.as_str().into();
        preview["minimalSha256"] = minimal_pin.as_str().into();
        println!("{preview}");
        return Ok(());
    }
    let [network, manifest, digest, economics, options @ ..] = args.as_slice() else {
        return Err("expected NETWORK MANIFEST SHA256 RELEASE_PROFILE [--common-role-release-v2 FILE SHA256]".into());
    };
    let manifest = kaspa_consensus_core::config::paid_devnet::GenesisManifest::load_pinned(network, Path::new(manifest), digest)?;
    let mut summary = manifest.summary().map_err(|e| e.to_string())?;
    let mut params = manifest.assemble(Path::new(economics))?;
    match options {
        [] => {}
        [flag, path, pin] if flag == "--common-role-release-v2" => {
            params.install_isolated_role_release_v2_file(Path::new(path), pin)?;
            summary["commonRoleReleaseV2"] = serde_json::json!({
                "descriptor": params.palw_common_role_release_v2,
                "inputSha256": pin,
            });
        }
        _ => return Err("expected one --common-role-release-v2 FILE SHA256".into()),
    }
    summary["consensusParamsId"] = params.consensus_params_id().to_string().into();
    summary["consensusScheduleId"] = params.consensus_schedule_id().to_string().into();
    let base = params
        .paid_devnet_manifest()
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
