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

/// Only the booked PostFinal path may replace the legacy PANEL Blue cut.
/// Rebuild both receipt points from the literal parent. Missing native
/// history must reach the caller separately from a missed reservation.
pub(in crate::palw_tb1) fn original(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    close: Hash64,
    blue: u64,
    daa: u64,
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
) -> io::Result<u64> {
    use super::super::follow::{self, Limits, Point, Receipt, Seen, Stage};
    let parent = state.last_point().ok_or_else(invalid)?;
    let accepted = state.tb1_exec_close_receipt(close).ok_or_else(invalid)?;
    let certificate = state.tb1_exec_certificate(close).ok_or_else(invalid)?.certificate();
    let joint = state.tb1_common_joint_ready(epoch.assignment)?.ok_or_else(invalid)?;
    if !epoch.has_selected_joint() || !joint.matches_common(epoch)
        || joint.block != accepted.preparation
        || params.palw_tb1_generation.and_then(|r| r.follow_plan).is_none()
    {
        return Err(invalid());
    }
    receipt::check_edge_origin(params, state, epoch, blue, daa)?;
    let (ids, base, book, terms, _) = state.tb1_edge_replay_input(epoch.assignment)
        .map_err(|e| if e.kind() == io::ErrorKind::WouldBlock { invalid() } else { e })?;
    let (owner, exec, panel) = terms.paid.ok_or_else(invalid)?;
    let (slots, _) = book.funded_follow_on(epoch.assignment.as_bytes(), base, terms, owner)?;
    let post = registration.post_final.ok_or_else(invalid)?;
    let quote = registration.quote.ok_or_else(invalid)?;
    let clock = registration.court_policy.ok_or_else(invalid)?;
    let end = registration.deadline_exclusive_daa;
    if registration.gc2_terms.is_some() || registration.fast_final.is_some()
        || registration.deferred_award.is_some() || !registration.ticket_qualified_panel
        || registration.open_daa < quote.valid_from || !(registration.open_daa..end).contains(&daa)
        || !post.fits(registration.open_daa, end, quote.deadline, clock)
    {
        return Err(invalid());
    }
    let [included, observed, tip] = cursor::observed_at(
        cursor::Prior { carrier: ids[2].as_bytes(), child: Some(ids[3].as_bytes()), base },
        parent.block.as_bytes(), certificate.as_bytes(), slots[0].end,
        |bytes| selected_step(native, ids[2], bytes),
    )?;
    if included.1 < registration.open_daa || tip.1 != parent.daa_score {
        return Err(invalid());
    }
    let point = |(edge, daa)| Point { edge, daa };
    let seen = Seen {
        exec_certificate: Receipt { included: point(included), observed: point(observed) },
        original: None, panel_certificate: None, g14: None, final_receipt: None,
    };
    let window = |i: usize, service: super::super::Service| {
        let round = &epoch.plan.rounds[i];
        (round.release_from_daa.max(service.lane.release_daa), round.deadline_exclusive_daa.min(service.lane.end_daa))
    };
    let limits = Limits {
        exec: window(0, exec), panel: window(1, panel),
        original_end: end, draw_end: end, hard_end: None, last_final: post.last_final_daa, final_end: end,
    }.registered(post.last_final_daa, end, quote.deadline).map_err(|_| invalid())?;
    follow::check(&slots, Stage::Original, point(tip), daa, false, &seen, &limits).map_err(|e| match e {
        follow::Error::BeforeSlot => io::ErrorKind::WouldBlock.into(),
        _ => invalid(),
    })
}
