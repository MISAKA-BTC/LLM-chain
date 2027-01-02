//! Read-only first Job input inspection. Build with the same paid Devnet libraries
//! as the staged node. No signing keys, journal access or network operations.
// GenesisManifest::load_pinned validates the entire format, including the
// direct-service configuration following this fixed class in W10 and later.
#[cfg(any(feature = "paid-devnet", test))]
fn matches_opening(manifest: &[u8], opening: &[u8]) -> bool {
    const PREFIX: usize = 85_812;
    const MODEL: usize = 14_002;
    opening.len() == MODEL && manifest.get(PREFIX..PREFIX + MODEL) == Some(opening)
}

#[cfg(not(feature = "paid-devnet"))]
fn main() {
    eprintln!("requires the paid-devnet feature");
    std::process::exit(1);
}

#[cfg(feature = "paid-devnet")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        Hash64,
        config::paid_devnet::GenesisManifest,
        palw_qf1::decoder_spec::DecoderSpec,
        palw_tb1::{mad2_admission::registration::hex64_program_disclosure, winner_capacity::check_registered_winner},
        palw_tir_class_v1::PalwTirClassV1,
        palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1,
    };
    use misaka_palw_base0::tokenizer::QwenTokenizer;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{fs, path::Path};

    let args: Vec<_> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag=="--version") {
        println!("inspect-paid-job native {}", kaspa_utils::git::version_with_commit());
        return Ok(());
    }
    let [network, manifest, pin, economics, state, tokenizer, job] = args.as_slice() else {
        return Err("profile, state, tokenizer and job required".into());
    };
    let s = Path::new(state);
    if network != "devnet-1" {
        return Err("expected devnet-1".into());
    }
    let parsed = GenesisManifest::load_pinned(network, manifest.as_ref(), pin)?;
    let summary = parsed.summary()?;
    let listing = summary.get("deferredListing").or_else(||summary["genesisModels"].get(0)).ok_or("expected a pinned first listing")?;
    let params = parsed.assemble(economics.as_ref())?;
    let model: Value = serde_json::from_slice(&fs::read(s.join("smol-devnet-candidate.json"))?)?;
    let class_id: Hash64 = model["classId"].as_str().ok_or("class")?.parse()?;
    let descriptor: Hash64 = model["descriptor"].as_str().ok_or("descriptor")?.parse()?;
    let opening = fs::read(s.join("smol-genesis-class-opening.borsh"))?;
    let manifest_bytes = fs::read(manifest)?;
    // The consensus loader checks the manifest shape. Bind this second read to
    // the same digest and exact model bytes before decoding any operator input.
    if faster_hex::hex_string(&Sha256::digest(&manifest_bytes)) != *pin
        || !matches_opening(&manifest_bytes, &opening)
        || listing["model"] != class_id.to_string()
        || listing["artifact"] != model["inventoryRoot"]
    {
        return Err("different pinned first listing or opening".into());
    }
    let (inventory, class): (Hash64, PalwTirClassV1) = borsh::from_slice(&opening)?;
    let bytes = fs::read(tokenizer)?;
    let raw = palw_tokenizer_raw_commitment_v1(&bytes);
    if raw != class.tokenizer_id || model["inventoryRoot"] != inventory.to_string() || class.class_id(&inventory) != class_id {
        return Err("tokenizer or inventory mismatch".into());
    }
    let text = fs::read_to_string(job)?;
    let ids = QwenTokenizer::from_json(&bytes)?.encode_without_specials(&text)?;
    let base = fs::read(s.join("smol-base.borsh"))?;
    let frame = fs::read(s.join("smol-frame.borsh"))?;
    let wire = hex64_program_disclosure(&borsh::to_vec(&class.layout)?, &base, &frame)?;
    if model["programDisclosureHex"] != faster_hex::hex_string(&wire) {
        return Err("different program disclosure".into());
    }
    let decoder = DecoderSpec::open_registered(&descriptor.as_bytes(), &base, &frame, class_id, inventory, &class)?;
    let n = ids.len().try_into()?;
    if !decoder.accepts_exec(decoder.vocab, decoder.max_positions, n, decoder.spec.max_new_tokens) {
        return Err("job geometry rejected".into());
    }
    let clock = params.palw_winner_court_clock.ok_or("missing Court clock")?;
    let at = clock.from_daa;
    let (reserve, mass) = check_registered_winner(
        &params,
        &decoder,
        n,
        &wire,
        &class.program,
        Some(clock),
        params.palw_local_evidence_policy_at(at),
        params.palw_split_filing_policy_at(at),
    )?;
    let allocation = params.palw_model_bond_allocation_v1.as_ref().ok_or("missing allocation policy")?;
    let mut report = json!({
        "allocationFromDaa": allocation.activation.daa_score(),
        "allocationEpochDaa": allocation.policy.epoch_daa,
        "seasoningEpochs": allocation.policy.seasoning_epochs,
        "genesis": params.genesis.hash,
        "descriptor": descriptor,
        "class": class_id,
        "tokenizerCommitment": raw,
        "jobTokenIds": ids,
        "frameTokens": decoder.frame_tokens,
        "decodeLimit": decoder.spec.max_new_tokens,
        "maxLeaves": decoder.required_trace_capacity(n, true),
        "winnerReservedBytes": reserve,
        "workMaterialBytes": decoder.maximum_work_material_bytes(n)?,
        "courtPolicyFromDaa": at,
        "directComputeMass": mass.0,
        "directTransientMass": mass.1
    });
    // Keep the original V09 geometry report byte-compatible.
    if summary.get("tb1DirectService").is_some() {
        report["classIdentity"] = json!({
            "graph": class.graph_ir_root(),
            "layout": class.layout_digest(),
            "inventory": inventory,
            "tokenizer": raw,
        });
        report["vocab"] = json!(decoder.vocab);
        report["maxPositions"] = json!(decoder.max_positions);
    }
    println!("{report}");
    Ok(())
}

#[test]
fn opening_is_at_the_genesis_class_position_even_with_trailing_service_terms() {
    let mut manifest = vec![0; 85_812];
    let opening = vec![7; 14_002];
    manifest.extend_from_slice(&opening);
    assert!(matches_opening(&manifest, &opening));
    manifest.extend_from_slice(&[8; 2496]);
    assert!(matches_opening(&manifest, &opening));
    manifest[85_812] ^= 1;
    manifest.extend_from_slice(&opening);
    assert!(!matches_opening(&manifest, &opening));
    assert!(!matches_opening(&manifest[..99_813], &opening));
    assert!(!matches_opening(&manifest, &opening[1..]));
}
