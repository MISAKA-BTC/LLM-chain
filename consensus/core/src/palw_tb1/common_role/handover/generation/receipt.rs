//! Selected-parent receipt calendar. Re-read on every candidate. Do not
//! cache a result across a selected-parent change, a restart or an undo.
use super::{Decision, Hash64, PalwChainStateV2, Params, clock::Point, io};
use crate::palw_tb1::{
    rebootstrap::RecoveryPurpose,
    split_windows::Service,
    stage_capacity::Reservation,
    vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected TB1 receipt calendar")
}

pub fn active(params: &Params, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<bool> {
    let Some(rules) = params.palw_tb1_generation.filter(|r| r.receipt_calendar) else { return Ok(false) };
    Ok(state.tb1_generation_decision(assignment)?.is_some_and(|d| d.rules == rules.id()))
}

fn selected(params: &Params, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<Option<(Decision, Reservation, Point)>> {
    let Some(rules) = params.palw_tb1_generation.filter(|r| r.receipt_calendar) else { return Ok(None) };
    // Initial recovery and historical fixed schedules have no generation decision.
    let Some(decision) = state.tb1_generation_decision(assignment)? else { return Ok(None) };
    if decision.rules != rules.id() {
        return Ok(None);
    }
    let point = state.last_point().ok_or_else(invalid)?;
    let row = state.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
    let round = common_round_ref(assignment, RecoveryPurpose::Role);
    let started = state.tb1_common_handover(round)?.ok_or_else(invalid)?;
    let predecessor_round = common_round_ref(decision.predecessor, RecoveryPurpose::Role);
    let result = state.tb1_common_role_assignment(predecessor_round)?.ok_or_else(invalid)?;
    if decision.restart_enabled() != rules.restart.is_some()
        || row.accepted_daa < rules.activation_daa
        || row.assignment != assignment
        || row.accepted_blue > point.blue_score
        || row.accepted_daa > point.daa_score
        || params.palw_tb1_stage_capacity_policy().is_none_or(|p| p.id() != row.policy || !p.authenticated_handover || !p.short_freeze)
        || !decision.matches_handover(assignment, predecessor_round, &started, &result)?
        || state.tb1_cohort_authority(assignment)?.is_none()
    {
        return Err(invalid());
    }
    Ok(Some((decision, row, Point { blue: point.blue_score, daa: point.daa_score })))
}

/// The successor's signed profile chooses the calendar. Never authorize
/// an old Joint packet for a new profile, even at a coinciding Blue score.
pub fn edge_active(params: &Params, state: &PalwChainStateV2, id: Hash64) -> io::Result<bool> {
    Ok(super::Rules::edge_profile(params).is_some() && active(params, state, id)?)
}

pub(super) fn check_joint_origin(
    params: &Params,
    state: &PalwChainStateV2,
    epoch: &CommonVssEpoch,
    blue: u64,
    daa: u64,
) -> io::Result<()> {
    if state.tb1_common_joint_ready(epoch.assignment)?.is_some() {
        return Err(invalid());
    }
    check_edge_origin(params, state, epoch, blue, daa)
}

pub(super) fn check_edge_origin(
    params: &Params,
    state: &PalwChainStateV2,
    epoch: &CommonVssEpoch,
    blue: u64,
    daa: u64,
) -> io::Result<()> {
    let (_, row, parent) = selected(params, state, epoch.assignment)?.ok_or_else(invalid)?;
    if !edge_active(params, state, epoch.assignment)?
        || epoch.capacity_policy != Some(row.policy)
        || !(Point { blue, daa }).follows(parent)
    {
        return Err(invalid());
    }
    for (seat, block) in epoch.key_blocks.iter().enumerate() {
        let (actual, score) = state.tb1_common_key_point(epoch.assignment, seat as u8)?.ok_or_else(invalid)?;
        if *block != actual || score > row.accepted_blue {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Both the PREPARED carrier and the exact EXEC close run the same check.
/// Native Ready reconstruction verifies both complete, exact selected cuts.
pub fn check_paid(params: &Params, state: &PalwChainStateV2, epoch: &CommonVssEpoch, blue: u64, daa: u64) -> io::Result<()> {
    if state.tb1_common_joint_ready(epoch.assignment)?.is_none() {
        crate::palw_state_v2::t12_expired::check_joint_window(params, state, epoch.assignment, blue, daa)?;
    }
    if edge_active(params, state, epoch.assignment)? && state.tb1_common_joint_ready(epoch.assignment)?.is_none() {
        return Err(invalid());
    }
    epoch.check_paid_window(params, blue, daa)?;
    let Some((decision, row, parent)) = selected(params, state, epoch.assignment)? else { return Ok(()) };
    let [exec, panel, _] = &decision.opening()?.rounds;
    let first_cut = decision.opening()?.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min().unwrap();
    for (seat, block) in epoch.key_blocks.iter().enumerate() {
        let Some((accepted, score)) = state.tb1_common_key_point(epoch.assignment, seat as u8)? else { return Err(invalid()) };
        if accepted != *block || score >= first_cut || score > row.accepted_blue {
            return Err(invalid());
        }
    }
    let ready = state.tb1_common_joint_ready(epoch.assignment)?;
    let point = Point { blue, daa };
    if !point.follows(parent)
        || epoch.capacity_policy != Some(row.policy)
        || ready
            .as_ref()
            .is_some_and(|r| !r.matches_common(epoch) || state.tb1_common_preparation_assignment(r.block) != Some(epoch.assignment))
        || !point.admits_paid(
            ready.is_some(),
            exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4]),
            exec.vss_and_freeze_blue[5],
            panel.vss_and_freeze_blue[5],
            exec.release_from_daa,
        )
    {
        return Err(invalid());
    }
    check_service_room(params, &row, epoch, blue, daa)
}

pub(super) fn check_service_room(params: &Params, row: &Reservation, epoch: &CommonVssEpoch, blue: u64, daa: u64) -> io::Result<()> {
    let [exec, panel, _] = &epoch.plan.rounds;
    if !row.event_linked() {
        let step = params.mergeset_size_limit_history().upper_bound();
        let close = exec.vss_and_freeze_blue[5];
        let deadline = panel.vss_and_freeze_blue[5];
        if row.split_windows()?.is_some()
            && !crate::palw_tb1::split_windows::exec_original_can_precede_panel(
                exec.release_from_daa,
                exec.deadline_exclusive_daa,
                blue,
                daa,
                close,
                deadline,
                step,
            )
        {
            return Err(invalid());
        }
        crate::palw_tb1::qualification::check_short_release_reachable(blue, daa, exec.release_from_daa, deadline, step)?;
        crate::palw_tb1::qualification::check_original_window(
            close,
            daa,
            exec.release_from_daa,
            exec.deadline_exclusive_daa,
            deadline,
            true,
        )?;
    }
    Ok(())
}

/// Local preflight only, before new funding or registration signatures.
/// Do not tighten block acceptance, replay, or the handling of saved drafts.
/// Event-linked and legacy assignments keep their original clocks.
pub fn check_fresh_paid(params: &Params, state: &PalwChainStateV2, epoch: &CommonVssEpoch, blue: u64, daa: u64) -> io::Result<()> {
    check_paid(params, state, epoch, blue, daa)?;
    if !active(params, state, epoch.assignment)? {
        return Ok(());
    }
    let row = state.tb1_stage_reservation(epoch.assignment)?.ok_or_else(invalid)?;
    if row.event_linked() {
        return Ok(());
    }
    let [exec, panel, _] = &epoch.plan.rounds;
    let mut starts = [exec.release_from_daa; 3];
    if let Some(windows) = row.split_windows()? {
        for (start, service) in starts.iter_mut().zip([Service::ShortFreeze, Service::Release, Service::Certificate]) {
            *start = windows.window(RecoveryPurpose::Exec, service).ok_or_else(invalid)?.start;
        }
    }
    super::fresh_intake::check(
        (blue, daa),
        exec.vss_and_freeze_blue[5],
        panel.vss_and_freeze_blue[5],
        starts,
        params.mergeset_size_limit_history().upper_bound(),
        crate::palw_tb1::short_freeze::MIN_SELECTED_EDGES,
    )
}

/// A position can only be used after its prerequisite receipt becomes visible.
/// The existing close selectors bind the requested close ID to the retained
/// qualification. Native depth checks count actual ancestry, even at flat DAA.
pub fn permits(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    purpose: RecoveryPurpose,
    service: Service,
    blue: u64,
    daa: u64,
) -> io::Result<bool> {
    // An untrusted carrier can name a future or refused assignment. That
    // is an ineligible position, not evidence that local history is absent.
    let (decision, row, parent) = match selected(params, state, assignment) {
        Ok(Some(selected)) => selected,
        Ok(None) => return Ok(true),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(false),
        Err(error) => return Err(error),
    };
    let round = common_round_ref(assignment, purpose);
    let schedule = &decision.opening()?.rounds[purpose.ordinal() as usize];
    let close = schedule.vss_and_freeze_blue[5];
    let from = if purpose != RecoveryPurpose::Role && row.event_linked() { row.accepted_daa } else { schedule.release_from_daa };
    let edges = match service {
        Service::ShortFreeze => 4,
        Service::Release => 5,
        Service::Certificate => 6,
        Service::Handover => 7,
    };
    if !(Point { blue, daa }).carrier(parent, close, edges, from, schedule.deadline_exclusive_daa) {
        return Ok(false);
    }
    let frozen = state.tb1_short_freeze(round)?;
    if matches!(service, Service::ShortFreeze) != frozen.is_none() {
        return Ok(false);
    }
    if purpose == RecoveryPurpose::Role {
        let Some(role) = state.tb1_common_role_freeze(round)? else { return Ok(false) };
        return Ok(role.round == round
            && frozen.is_none_or(|[cert, block, id]| cert != block && block == role.block && id == role.id())
            && (matches!(service, Service::Handover) == state.tb1_common_role_assignment(round)?.is_some()));
    }
    let Some(ready) = state.tb1_common_joint_ready(assignment)? else { return Ok(false) };
    if ready.plan != assignment || state.tb1_common_preparation_assignment(ready.block) != Some(assignment) {
        return Ok(false);
    }
    if let Some([cert, block, _]) = frozen {
        let exec = if purpose == RecoveryPurpose::Exec {
            block
        } else {
            let Some(panel) = state.tb1_panel_close(block) else { return Ok(false) };
            panel.exec_close()
        };
        if cert == block || state.tb1_exec_close_receipt(exec).and_then(|r| r.preparation_for(exec)) != Some(ready.block) {
            return Ok(false);
        }
    }
    Ok(true)
}
