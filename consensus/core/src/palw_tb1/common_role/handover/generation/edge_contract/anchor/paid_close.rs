//! Reopen the funded lanes from the candidate's literal parent. A retained
//! Joint authenticates the cuts; it does not itself authorize a close.
use super::{role_lock, *};
use crate::palw_tb1::{common_role::handover::generation::receipt, vss_public::successor_ready::CommonVssEpoch};

#[allow(clippy::too_many_arguments)]
pub(in crate::palw_tb1) fn check(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    preparation: Hash64,
    parent: Hash64,
    blue: u64,
    daa: u64,
    accepted_exec: Option<Hash64>,
) -> io::Result<()> {
    if !review(params, state, native, epoch, preparation, parent, blue, daa, accepted_exec)? {
        return Err(invalid());
    }
    Ok(())
}

/// Returns false only when this lane has not reached its first eligible
/// edge yet. A missed edge, invalid parent or missing receipt is an error.
#[allow(clippy::too_many_arguments)]
pub fn review(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    preparation: Hash64,
    parent: Hash64,
    blue: u64,
    daa: u64,
    accepted_exec: Option<Hash64>,
) -> io::Result<bool> {
    let joint = state.tb1_common_joint_ready(epoch.assignment)?.ok_or_else(invalid)?;
    let schedule = &epoch.plan.rounds[usize::from(accepted_exec.is_some())];
    if !epoch.has_selected_joint()
        || !joint.matches_common(epoch)
        || joint.block != preparation
        || preparation == parent
        || state.last_point().is_none_or(|p| p.block != parent)
        || daa >= schedule.release_from_daa
        || schedule.release_from_daa >= schedule.deadline_exclusive_daa
        || !native.is_chain_ancestor_of(preparation, parent).map_err(io::Error::other)?
    {
        return Err(invalid());
    }
    receipt::check_edge_origin(params, state, epoch, blue, daa)?;
    let target = if let Some(close) = accepted_exec {
        if state.tb1_exec_close_receipt(close).and_then(|r| r.preparation_for(close)) != Some(preparation)
            || state.tb1_exec_certificate(close).is_none()
            || !native.is_chain_ancestor_of(close, parent).map_err(io::Error::other)?
        {
            return Err(invalid());
        }
        role_lock::Target::Panel(close)
    } else {
        epoch.check_paid_window(params, blue, daa)?;
        let row = state.tb1_stage_reservation(epoch.assignment)?.ok_or_else(invalid)?;
        receipt::check_service_room(params, &row, epoch, blue, daa)?;
        role_lock::Target::Exec
    };
    let p = role_lock::replay_parent(params, state, native, epoch.assignment, target)?;
    let s = p.receipt.selected;
    if s.assignment != epoch.assignment
        || s.generation != epoch.epoch_number
        || Some(s.authority) != epoch.authority_id
        || s.handover_block != epoch.activated_at
        || p.service_cursor.0 != parent
        || p.admission_generation.is_some()
        || !p.book.contains(epoch.assignment.as_bytes())
    {
        return Err(invalid());
    }
    for purpose in [RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
        if p.round(purpose)? != epoch.paid_round(purpose) {
            return Err(invalid());
        }
    }
    let edges = p.service_cursor.1.checked_sub(p.before.prefix().base_edge).ok_or_else(invalid)?;
    let lane = usize::from(accepted_exec.is_some());
    let next = p.progress.preview(edges, parent.as_bytes(), blue, daa).map_err(|_| invalid())?;
    if next[lane] == Some(super::super::Status::Pending) {
        return Ok(false);
    }
    if blue < schedule.vss_and_freeze_blue[5] {
        return Err(invalid());
    }
    let ready = joint.rounds.each_ref().map(|c| c.cut.as_bytes());
    match accepted_exec {
        None => p.progress.exec_slot(edges, parent.as_bytes(), blue, daa, ready),
        Some(close) => p.progress.panel_slot(edges, parent.as_bytes(), blue, daa, ready, close.as_bytes()),
    }
    .map_err(|_| invalid())?;
    Ok(true)
}

/// Local selected-parent observation, never a transferable authorization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExecEdge {
    pub tip: Hash64,
    pub source: Hash64,
    pub preparation: Hash64,
    pub assignment: Hash64,
    pub qualification: Hash64,
    pub tip_daa: u64,
    pub blue: u64,
    pub daa: u64,
    pub due: bool,
}
