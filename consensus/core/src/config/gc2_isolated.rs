//! Explicit, size-bounded operator pin for prospective rules on an existing
//! paid genesis. Reading this file neither connects nor activates any network.
use crate::palw_gc2::profile::{IsolatedGc2Manifest, MAX_MANIFEST_BYTES};
use std::path::Path;
pub use super::gc2_input::{read_pinned_bytes, sha256_reader};

pub fn load_pinned(path: &Path, digest: &str) -> Result<IsolatedGc2Manifest, String> {
    let bytes = read_pinned_bytes(path, digest, MAX_MANIFEST_BYTES)?;
    IsolatedGc2Manifest::from_bytes(&bytes).map_err(|e| e.to_string())
}

/// Inspection only. Nodes and paid operations still load pinned binary manifests.
pub fn inspect_initial_terms(path: &Path, digest: &str) -> Result<IsolatedGc2Manifest, String> {
    parse_initial_terms(&read_pinned_bytes(path, digest, 32 * 1024)?)
}

fn parse_initial_terms(bytes: &[u8]) -> Result<IsolatedGc2Manifest, String> {
    let proposed: IsolatedGc2Manifest = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let annex = proposed.exec_annex.ok_or("initial P2 proposal requires an EXEC annex")?;
    crate::palw_state_v2::moe3_award::gc2_confirmation::validate_minimal_source_activation_v1(&proposed, annex.activation_daa)
        .map_err(|e| e.to_string())?;
    Ok(proposed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn initial_terms_roundtrip_matches_the_binary_profile_and_rejects_missing_or_extra_terms() {
        let m = *crate::palw_gc2::profile::fixture_exec_annex_profile().manifest();
        macro_rules! fields {
            ($value:expr, $($key:ident),+) => {{
                let v = $value;
                json!({ $( (stringify!($key)): v.$key ),+ })
            }};
        }
        let mut input = fields!(m, version, genesis, network, header_version, activation_daa, confirmation_depth);
        input["confirmation_work_le"] = json!(m.confirmation_work_le.as_slice());
        input["bootstrap"] = fields!(m.bootstrap, block, daa_score, blue_score, palw_state, utxo_state, evm_state,
            effective_order, certified_index, pending_liabilities, retained_material, legacy_identity, legacy_schedule);
        input["history"] = fields!(m.history, max_merge_groups, max_accepted_transactions, max_parent_reads, max_parent_edges);
        input["certification"] = fields!(m.certification, faults, max_positions, max_population, max_reservations_per_panel,
            minimum_liability_per_position, max_replay_window_daa, max_certificate_bytes, max_certificates_per_block, max_observed_certificates);
        input["dealer"] = fields!(m.dealer, from_daa, enroll_until_daa, max_active_slots, max_trials, capacity_policy);
        input["maturity"] = fields!(m.maturity.unwrap(), from_daa, max_original_depth, max_custody_bytes, max_progress_bytes);
        input["forfeiture"] = json!(null);
        input["exec_annex"] = fields!(m.exec_annex.unwrap(), version, activation_daa, tx_profile, schedule_id);
        let parse = |row: &serde_json::Value| parse_initial_terms(&serde_json::to_vec(row).unwrap());
        assert_eq!(parse(&input).unwrap().to_bytes().unwrap(), m.to_bytes().unwrap());
        for path in ["/exec_annex", "/maturity", "/confirmation_work_le", "/bootstrap/block", "/dealer/capacity_policy"] {
            let mut broken = input.clone();
            *broken.pointer_mut(path).unwrap() = json!(null);
            assert!(parse(&broken).is_err(), "{path}");
        }
        let mut short = input.clone();
        short["confirmation_work_le"].as_array_mut().unwrap().pop();
        assert!(parse(&short).is_err());
        input["history"]["extra"] = json!(true);
        assert!(parse(&input).is_err());
    }
}
