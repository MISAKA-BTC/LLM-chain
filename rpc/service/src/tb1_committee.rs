use kaspa_consensus_core::{Hash64, palw_tb1::bootstrap::Tb1BootstrapPlan};
use serde_json::Value;
pub(crate) mod edge;
mod generation;
pub(crate) mod maintenance;
pub(crate) use generation::{observed as observed_generation, policy as selection_policy, status as generation_status};
mod timing;
use timing::timing;

pub(crate) fn plan_timing(encoded: &str, pinned: Option<Hash64>, chain: Hash64, blue: u64, daa: u64) -> Result<Option<Value>, String> {
    if encoded.is_empty() {
        return Ok(None);
    }
    // The pinned bootstrap codec consists entirely of fixed-size fields:
    // isolation digest, four ML-DSA verification keys, five Blue cuts, two triples.
    const PLAN_BYTES: usize = 64 + 4 * 2592 + 5 * 8 + 2 * 3 * 8;
    if encoded.len() != PLAN_BYTES * 2 {
        return Err("expected the fixed-length public Borsh TB1 bootstrap plan as hex".into());
    }
    let mut bytes = vec![0u8; PLAN_BYTES];
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(|e| e.to_string())?;
    let plan: Tb1BootstrapPlan = borsh::from_slice(&bytes).map_err(|e| e.to_string())?;
    if Some(plan.id()) != pinned {
        return Err("TB1 bootstrap plan does not match the active pin".into());
    }
    let [exec, _] = plan.rounds(chain.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Some(timing(blue, daa, plan.ready_blue, exec.release_from_daa, exec.deadline_exclusive_daa)))
}
