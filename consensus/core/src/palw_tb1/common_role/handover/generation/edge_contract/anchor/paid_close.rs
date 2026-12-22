//! Reopen the funded lanes from the candidate's literal parent. A retained
//! Joint authenticates the cuts; it does not itself authorize a close.
use super::{role_lock, *};
use crate::palw_tb1::{common_role::handover::generation::receipt, vss_public::successor_ready::CommonVssEpoch};

#[allow(clippy::too_many_arguments)]
pub(in crate::palw_tb1) fn exec(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    preparation: Hash64,
    parent: Hash64,
    blue: u64,
    daa: u64,
) -> io::Result<()> {
    let joint = state.tb1_common_joint_ready(epoch.assignment)?.ok_or_else(invalid)?;
    let schedule = &epoch.plan.rounds[0];
    if !epoch.has_selected_joint()
        || !joint.matches_common(epoch)
        || joint.block != preparation
        || preparation == parent
        || state.last_point().is_none_or(|p| p.block != parent)
        || blue < schedule.vss_and_freeze_blue[5]
        || daa >= schedule.release_from_daa
        || schedule.release_from_daa >= schedule.deadline_exclusive_daa
        || !native.is_chain_ancestor_of(preparation, parent).map_err(io::Error::other)?
    {
        return Err(invalid());
    }
    receipt::check_edge_origin(params, state, epoch, blue, daa)?;
    epoch.check_paid_window(params, blue, daa)?;
    let row = state.tb1_stage_reservation(epoch.assignment)?.ok_or_else(invalid)?;
    receipt::check_service_room(params, &row, epoch, blue, daa)?;
    let p = role_lock::replay_parent(params, state, native, epoch.assignment, role_lock::Target::Exec)?;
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
    p.progress.exec_slot(edges, parent.as_bytes(), blue, daa, joint.rounds.each_ref().map(|c| c.cut.as_bytes())).map_err(|_| invalid())
}
