//! Read-only projection for the isolated first MAD2 vote. This does not validate
//! admission, grant a vote, or install the proposed registration.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES,
    palw_tb1::mad2_admission::registration::{active_kernel, hex64_registration_ref},
};
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Candidate {
    class_id: Hash64,
    inventory_root: Hash64,
    descriptor: Hash64,
    container: Hash64,
    program_disclosure_hex: String,
}

pub(super) fn preview(params: &Params, listing: &Value, input: &str) -> Result<Value, String> {
    let candidate: Candidate = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let Candidate { class_id, inventory_root, descriptor, container, program_disclosure_hex } = candidate;
    if !params.is_paid_devnet() || *listing != json!({"model": class_id, "artifact": inventory_root}) {
        return Err("expected the deferred genesis model and inventory".into());
    }
    let hex = program_disclosure_hex.as_bytes();
    if !(16..=2 * MAX_PROGRAM_DISCLOSURE_BYTES).contains(&hex.len()) || hex.len() % 2 != 0 {
        return Err("invalid HEX64 disclosure length".into());
    }
    let mut wire = vec![0; hex.len() / 2];
    faster_hex::hex_decode(hex, &mut wire).map_err(|e| e.to_string())?;
    // Fixed isolated first vote interval [12, 732). Never sample a replacement kernel.
    let kernel = active_kernel(params, 12).ok_or("missing first listing kernel")?;
    if (13..732).any(|daa| active_kernel(params, daa) != Some(kernel)) {
        return Err("first listing kernel changes during vote".into());
    }
    Ok(json!({
        "generation": 1, "kernelContract": kernel, "descriptor": descriptor, "artifactRoot": inventory_root,
        "registrationRef": hex64_registration_ref(class_id, inventory_root, container, &wire),
    }))
}
