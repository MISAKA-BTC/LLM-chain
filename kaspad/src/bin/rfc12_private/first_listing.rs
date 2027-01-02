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

pub(super) fn preview(params: &Params, listing: &Value, input: &str) -> Result<(Value, Option<Value>), String> {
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
    let mut window = None;
    let (from, until) = if params.palw_tb1_carriage.is_some_and(|r| r.version == kaspa_consensus_core::palw_tb1::carriage::RESERVED_MARKET_VERSION) {
        let from = params.palw_tb1_direct.as_ref().ok_or("missing direct service")?.open_daa;
        let profile = params.public_model_profile_at(from).ok_or("inactive direct MAD2 enrollment")?;
        let allocation = params.palw_model_bond_allocation_v1.as_ref().ok_or("missing allocation epoch")?;
        let start = allocation.activation.daa_score();
        let until = start.checked_add(allocation.policy.epoch_daa).ok_or("allocation epoch overflow")?
            .min(profile.service_until_exclusive);
        if from != profile.activation_daa || from < start || from >= until || params.palw_mad2_plan_at(from) != Some(profile.admission_plan) {
            return Err("direct MAD2 service cannot open in the first allocation epoch".into());
        }
        let binding = if params.prebound_paid_fleet() {
            if !params.palw_tir_container_identity_v1_fence().is_some_and(|f| f.is_active(0))
                || !params.palw_common_admission_active_at(from)
            {
                return Err("missing W15 Genesis identity or inactive enrollment".into());
            }
            0
        } else {
            let binding = from.checked_sub(2).ok_or("missing predecessor for Genesis binding")?;
            if !params.palw_tir_container_identity_v1_fence().is_some_and(|f| f.is_active(binding))
                || !params.palw_common_admission_active_at(binding + 1)
                || binding < start
            {
                return Err("Genesis binding cannot precede the funded roster at the original fences".into());
            }
            binding
        };
        window = Some(json!({
            "bindingFromDaa": binding,
            "heartbeatIntervalMs": kaspa_consensus_core::palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS,
            "fromDaa": from, "untilExclusive": until, "serviceUntilExclusive": profile.service_until_exclusive,
            "allocationFromDaa": start, "epochDaa": allocation.policy.epoch_daa, "seasoningEpochs": allocation.policy.seasoning_epochs,
            "serviceBondSompi": profile.service_bond_sompi, "planId": profile.admission_plan, "policy": profile.policy_id,
        }));
        (from, until)
    } else {
        // Original V09/W09 vote interval. Never sample a replacement kernel.
        (12, 732)
    };
    if let Some(initial) = params.isolated_genesis_model(class_id) {
        if initial.descriptor != descriptor || initial.container != container || initial.artifact != inventory_root
            || initial.disclosure != wire.as_slice() {
            return Err("different W15 genesis execution terms".into());
        }
    }
    let kernel = active_kernel(params, from).ok_or("missing first listing kernel")?;
    if (from + 1..until).any(|daa| active_kernel(params, daa) != Some(kernel)) {
        return Err("first listing kernel changes during vote".into());
    }
    Ok((json!({
        "generation": 1, "kernelContract": kernel, "descriptor": descriptor, "artifactRoot": inventory_root,
        "registrationRef": hex64_registration_ref(class_id, inventory_root, container, &wire),
    }), window))
}
