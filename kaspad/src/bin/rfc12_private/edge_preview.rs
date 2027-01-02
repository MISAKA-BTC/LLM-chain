//! Read-only service quotation. The predecessor descriptor is installed
//! only in the inspection process. Nothing here creates a booking.
use kaspa_consensus_core::{
    config::params::Params,
    palw_tb1::{
        common_role::handover::generation::{FollowPlan, edge_contract::anchor::request::ServiceTemplate},
        rebootstrap::{RecoveryPurpose, RecoveryRound},
    },
};

pub(super) fn preview(params: &Params, input: &str) -> Result<serde_json::Value, String> {
    let rules = params.palw_tb1_generation.ok_or("missing isolated TB1 predecessor")?;
    if !params.is_paid_devnet()
        || rules.restart.is_none()
        || !rules.receipt_calendar
        || rules.edge_commitments.is_some()
        || rules.follow_plan.is_some()
        || input.len() > 4096
    {
        return Err("expected an isolated restart-only descriptor and unsigned templates".into());
    }
    let (templates, plan): ([ServiceTemplate; 3], FollowPlan) =
        serde_json::from_str(input).map_err(|e| format!("bad TB1 preview: {e}"))?;
    let policy = params.palw_tb1_stage_capacity_policy().ok_or("missing TB1 stage capacity")?;
    let mut services = Vec::new();
    let mut ids = Vec::new();
    for purpose in RecoveryPurpose::ORDERED {
        let i = purpose.ordinal() as usize;
        // Only relative cuts and the lead survive edge_commitment. The
        // real accepted handover will bind absolute dates and freeze policy.
        let [release_from_daa, deadline_exclusive_daa] = rules.daa_after_start[i];
        let relative = RecoveryRound {
            vss_and_freeze_blue: rules.blue_after_result[i],
            release_from_daa,
            deadline_exclusive_daa,
            freeze_policy: Default::default(),
        };
        let service =
            templates[i].resolve(params, policy, purpose, &relative).map_err(|e| format!("TB1 {} transport: {e}", purpose.name()))?;
        ids.push(service.edge_commitment(purpose).map_err(|e| e.to_string())?);
        services.push(service);
    }
    let partition = match params.palw_winner_schedule_policy() {
        Some(schedule) => policy.partition.subtract(schedule.schedule_partition).ok_or("TB1 partition exhausted")?,
        None => policy.partition,
    };
    let ceiling = kaspa_consensus_core::palw_state_v2::PalwChainStateV2::tb1_preview_ceiling(params, rules.activation_daa)
        .map_err(|e| e.to_string())?;
    let lanes = services.try_into().map_err(|_| "expected three TB1 services")?;
    plan.terms()
        .map_err(|e| e.to_string())?
        .check_capacity(&lanes, partition.0, params.max_block_mass, ceiling)
        .map_err(|e| format!("TB1 service and follow windows: {e:?}"))?;
    Ok(serde_json::json!({"edge_commitments": ids, "follow_plan": plan, "demand": lanes.iter().map(|s| s.demand).collect::<Vec<_>>()}))
}
