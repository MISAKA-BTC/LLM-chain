//! Mainnet accepts a reviewed sequence of public contracts only. The native
//! experiment override surface stays disabled, including inside the P2 parent.
use super::{OverrideParams, Params};
use serde_json::{Value, json};
use std::{fs::File, io::Read, path::Path};

// Same bound as the offline public GC2 export.
const MAX_BYTES: u64 = 4 << 20;

pub fn load(base: Params, path: &Path) -> Result<Params, String> {
    if !base.net.is_mainnet() || base.is_paid_devnet() {
        return Err("Mainnet public activation requires the shipped Mainnet network".into());
    }
    let shipped = super::mainnet_shipped_params();
    if base.net != shipped.net
        || base.genesis.hash != shipped.genesis.hash
        || base.consensus_params_id() != shipped.consensus_params_id()
        || base.consensus_schedule_id() != shipped.consensus_schedule_id()
    {
        return Err("Mainnet activation requires the exact shipped predecessor".into());
    }
    let card = base.mainnet_paid_tb1_profile().ok_or("shipped Mainnet Genesis has no paid TB1 contract")?;
    if !base.autonomous_model_governance_at(card.activation_daa) {
        return Err("Mainnet public activation requires autonomous Genesis governance".into());
    }
    base.validate_palw_v2().map_err(|err| err.to_string())?;
    let bytes = read_file(path).map_err(|err| format!("cannot read Mainnet activation {}: {err}", path.display()))?;
    let input = reviewed_input(&base, &bytes)?;
    let generation = input.palw_tb1_generation.ok_or("missing Mainnet TB1 generation contract")?;
    let configured = base.override_params(input)?.validated_runtime_params()?;
    if configured.mainnet_tb1_generation_profile_at(generation.activation_daa).is_none() {
        return Err("no authorized Mainnet generation handover at the configured boundary".into());
    }
    // The normal startup audit still runs before any holder or writable DB.
    Ok(configured)
}

fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};
    if !path.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "expected a regular file"));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "expected a regular file"));
    }
    let mut raw = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "Mainnet activation exceeds the CLI export bound"));
    }
    Ok(raw)
}

// This is only the file-shape gate. Core checks every predecessor fingerprint,
// generation, activation boundary, assignment, clock and capacity contract.
fn reviewed_input(base: &Params, bytes: &[u8]) -> Result<OverrideParams, String> {
    let input: OverrideParams = serde_json::from_slice(bytes).map_err(|err| err.to_string())?;
    let raw: Value = serde_json::from_slice(bytes).map_err(|err| err.to_string())?;
    let generation = input.palw_tb1_generation.ok_or("Mainnet requires an explicit TB1 generation contract")?;
    if generation.genesis != base.genesis.hash {
        return Err("generation belongs to another Genesis".into());
    }
    // Before Court is installed the offline tool also accepts the exact
    // generation-only document. Do not silently ignore additional fields.
    if raw == json!({"palw_tb1_generation": generation}) {
        return Ok(input);
    }
    let mut expected = OverrideParams::from(base.clone());
    expected.palw_tb1_generation = Some(generation);
    if let Some(stage) = input.palw_public_court {
        if !stage.is_mainnet() || stage.genesis != base.genesis.hash {
            return Err("expected the Mainnet Court contract for this Genesis".into());
        }
        expected.palw_public_court = Some(stage);
    }
    if let Some(p2) = input.palw_public_gc2 {
        let stage = input.palw_public_court.ok_or("Mainnet P2 requires a prior Court")?;
        if !p2.is_mainnet() || p2.adoption_v2.is_none() || p2.manifest.genesis != stage.genesis {
            return Err("expected the staged Mainnet P2 contract".into());
        }
        expected.palw_public_gc2_predecessor = Some(Box::new(expected.clone()));
        expected.palw_public_gc2 = Some(p2);
        expected.palw_exec_schedule = Some(stage.schedule);
        expected.palw_tx_profile = stage.market.map(|market| market.tx);
    }
    if let Some(minimal) = input.palw_public_minimal_gc2 {
        if !minimal.is_mainnet() || minimal.genesis != base.genesis.hash || input.palw_public_gc2.is_none() {
            return Err("Mainnet Minimal requires its original Mainnet P2".into());
        }
        expected.palw_public_minimal_gc2 = Some(minimal);
    }
    if let Some(fence) = input.palw_certified_successor_v4 {
        if input.palw_public_minimal_gc2.is_none() {
            return Err("certified successor V4 requires the original Mainnet Minimal activation".into());
        }
        expected.palw_certified_successor_v4 = Some(fence);
    }
    if raw != serde_json::to_value(&expected).map_err(|err| err.to_string())? {
        return Err("Mainnet accepts only the complete reviewed public contract, without native or T12 overrides".into());
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::{mainnet_shipped_params, palw_t12_shipped_params},
        palw_tb1::common_role::handover::generation::Rules,
    };

    // File shape only. This artificial descriptor has no authorized predecessor
    // and must fail the actual startup path even if the Genesis is funded.
    fn generation(base: &Params) -> Rules {
        Rules {
            prior_params: Default::default(),
            prior_schedule: Default::default(),
            genesis: base.genesis.hash,
            activation_daa: 17,
            blue_after_result: [[0; 6]; 3],
            daa_after_start: [[0; 2]; 3],
            max_shift: 0,
            receipt_calendar: false,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            restart: None,
        }
    }

    #[test]
    fn only_generation_or_exact_export_reaches_core_validation() {
        let base = mainnet_shipped_params();
        let rule = generation(&base);
        let parse = |v: &Value| reviewed_input(&base, &serde_json::to_vec(v).unwrap());
        let one = json!({"palw_tb1_generation": rule});
        assert_eq!(parse(&one).unwrap().palw_tb1_generation, Some(rule));
        let mut full = OverrideParams::from(base.clone());
        full.palw_tb1_generation = Some(rule);
        let exported = serde_json::to_value(full).unwrap();
        assert!(parse(&exported).is_ok());
        for mut v in [one, exported] {
            let original = v.clone();
            v["unknown"] = json!(true);
            assert!(parse(&v).is_err());
            v = original.clone();
            v["skip_proof_of_work"] = json!(!base.skip_proof_of_work);
            assert!(parse(&v).is_err());
            v = original;
            v["palw_public_gc2_predecessor"] = json!({"palw_tb1_generation": rule});
            assert!(parse(&v).is_err());
        }
        assert!(parse(&json!({"palw_tb1_generation": generation(&palw_t12_shipped_params())})).is_err());
        assert!(parse(&json!({})).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn startup_refuses_unapproved_handover_and_unbounded_input() {
        let base = mainnet_shipped_params();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), serde_json::to_vec(&json!({"palw_tb1_generation": generation(&base)})).unwrap()).unwrap();
        assert!(load(base, file.path()).is_err());
        assert!(load(palw_t12_shipped_params(), file.path()).is_err());
        assert!(read_file(file.path()).is_ok());
        file.as_file().set_len(MAX_BYTES + 1).unwrap();
        assert!(read_file(file.path()).is_err());
        assert!(read_file(file.path().parent().unwrap()).is_err());
    }
}
