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
    review_stage(params, state, native, epoch, close, blue, daa, registration, None)?.ok_or_else(|| io::ErrorKind::WouldBlock.into())
}

use super::super::follow::{self, Limits, Point, Receipt, Seen, Stage};
use crate::palw_tb1::panel_reply_carrier::PanelReplayDuty;

struct Later {
    draw: PanelReplayDuty,
    approval: Option<Hash64>,
    hard_end: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    Legacy,
    BeforeSlot,
    Due(u64),
}

/// The first accepted approval and Final alone use their respective slots.
/// Timing never discharges an existing duty or
/// replaces the signed G14 reply, work, challenge and settlement checks.
#[allow(clippy::too_many_arguments)]
pub fn scheduled(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    close: &crate::block::Block,
    claim: Hash64,
    slot: u64,
    blue: u64,
    daa: u64,
    stage: Stage,
) -> io::Result<Timing> {
    let id = close.hash();
    let Some(row) = state.tb1_exec_close_receipt(id) else { return Ok(Timing::Legacy) };
    let Some(epoch) = state.tb1_common_prepared_epoch(row.preparation)?.filter(|e| e.has_selected_joint()) else {
        return Ok(Timing::Legacy);
    };
    let parent = state.last_point().ok_or_else(invalid)?;
    let chain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let draw = state.qf1_bound_panel_draw(chain.as_bytes(), claim, parent.block).ok_or_else(invalid)?;
    let approval = state.qf1_panel_approval_block(claim);
    if stage == Stage::Original
        || (stage == Stage::Final) != approval.is_some()
        || state.qf1_original_receipt(claim) != Some((draw.original_block, draw.deadline))
        || !state.qf1_panel_intake_slot_matches(id, slot, claim, draw.original_block)
        || state.qf1_source_close(claim).is_some_and(|c| c != id)
    {
        return Err(invalid());
    }
    let (_, registration, _) = state.execution_registration(close, slot)?;
    let later = Later { draw, approval, hard_end: state.qf1_hard_end(claim).ok_or_else(invalid)? };
    review_stage(params, state, native, &epoch, id, blue, daa, &registration, Some(later))
        .map(|edge| edge.map_or(Timing::BeforeSlot, Timing::Due))
}

#[allow(clippy::too_many_arguments)]
fn review_stage(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    close: Hash64,
    blue: u64,
    daa: u64,
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    later: Option<Later>,
) -> io::Result<Option<u64>> {
    let parent = state.last_point().ok_or_else(invalid)?;
    let accepted = state.tb1_exec_close_receipt(close).ok_or_else(invalid)?;
    let certificate = state.tb1_exec_certificate(close).ok_or_else(invalid)?.certificate();
    let joint = state.tb1_common_joint_ready(epoch.assignment)?.ok_or_else(invalid)?;
    if !epoch.has_selected_joint()
        || !joint.matches_common(epoch)
        || joint.block != accepted.preparation
        || params.palw_tb1_generation.and_then(|r| r.follow_plan).is_none()
    {
        return Err(invalid());
    }
    receipt::check_edge_origin(params, state, epoch, blue, daa)?;
    let assignment = epoch.assignment;
    let (ids, base, book, terms, _) = match state.tb1_edge_replay_input(assignment) {
        Ok(row) => row,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            // A later ROLE may have become current. Read the exact booking
            // that authorized Original, then check both batches are still
            // present unchanged in the current cumulative book.
            let original = later.as_ref().ok_or_else(invalid)?.draw.original_block;
            let at = native.get_selected_parent_hash(original).map_err(io::Error::other)?;
            let row = super::initial::at(native, parent.block, at, |prior| prior.tb1_edge_replay_input(assignment))?;
            let owner = row.3.paid.ok_or_else(invalid)?.0;
            state.tb1_require_retained_batches(&row.2, [assignment.as_bytes(), owner])?;
            row
        }
        Err(e) => return Err(e),
    };
    let (owner, exec, panel) = terms.paid.ok_or_else(invalid)?;
    let (slots, _) = book.funded_follow_on(epoch.assignment.as_bytes(), base, terms, owner)?;
    let post = registration.post_final.ok_or_else(invalid)?;
    let quote = registration.quote.ok_or_else(invalid)?;
    let clock = registration.court_policy.ok_or_else(invalid)?;
    let end = registration.deadline_exclusive_daa;
    if registration.gc2_terms.is_some()
        || registration.fast_final.is_some()
        || registration.deferred_award.is_some()
        || !registration.ticket_qualified_panel
        || registration.open_daa < quote.valid_from
        || !(registration.open_daa..end).contains(&daa)
        || !post.fits(registration.open_daa, end, quote.deadline, clock)
    {
        return Err(invalid());
    }
    let prior = cursor::Prior { carrier: ids[2].as_bytes(), child: Some(ids[3].as_bytes()), base };
    let tip = parent.block.as_bytes();
    let read = |bytes| selected_step(native, ids[2], bytes);
    let point = |(edge, daa)| Point { edge, daa };
    let receipt = |[included, observed]: [(u64, u64); 2]| Receipt { included: point(included), observed: point(observed) };
    let exec_id = certificate.as_bytes();
    let (stage, tip, seen, draw_end, hard_end) = if let Some(later) = later {
        let original = later.draw.original_block.as_bytes();
        let panel = later.draw.certificate.as_bytes();
        let (stage, tip, [exec, source, publication], g14) = match later.approval {
            Some(id) => {
                let ([a, b, c, d], tip) =
                    cursor::witnesses(prior, tip, [exec_id, original, panel, id.as_bytes()], slots[2].end, read)?;
                (Stage::Final, tip, [a, b, c], Some(receipt(d)))
            }
            None => {
                let (rows, tip) = cursor::witnesses(prior, tip, [exec_id, original, panel], slots[1].end, read)?;
                (Stage::G14, tip, rows, None)
            }
        };
        let seen = Seen {
            exec_certificate: receipt(exec),
            original: Some(receipt(source)),
            panel_certificate: Some(receipt(publication)),
            g14,
            final_receipt: None,
        };
        (stage, tip, seen, later.draw.deadline, Some(later.hard_end))
    } else {
        let [included, observed, tip] = cursor::observed_at(prior, tip, exec_id, slots[0].end, read)?;
        let seen = Seen {
            exec_certificate: receipt([included, observed]),
            original: None,
            panel_certificate: None,
            g14: None,
            final_receipt: None,
        };
        (Stage::Original, tip, seen, end, None)
    };
    if seen.exec_certificate.included.daa < registration.open_daa || tip.1 != parent.daa_score {
        return Err(invalid());
    }
    let window = |i: usize, service: super::super::Service| {
        let round = &epoch.plan.rounds[i];
        (round.release_from_daa.max(service.lane.release_daa), round.deadline_exclusive_daa.min(service.lane.end_daa))
    };
    let limits = Limits {
        exec: window(0, exec),
        panel: window(1, panel),
        original_end: end,
        draw_end,
        hard_end,
        last_final: post.last_final_daa,
        final_end: end,
    }
    .registered(post.last_final_daa, end, quote.deadline)
    .map_err(|_| invalid())?;
    match follow::check(&slots, stage, point(tip), daa, false, &seen, &limits) {
        // Reject an occupied candidate even if its clock is inside the
        // signed slot. No shift of the end edge or original DAA deadlines.
        // This checks obligations already on the parent. The full candidate
        // must independently pass actual transaction and background limits.
        Ok(edge) => Ok(submission::follow_room(state, &slots, stage, blue, daa, [0; 2])?.then_some(edge)),
        Err(follow::Error::BeforeSlot) => Ok(None),
        Err(_) => Err(invalid()),
    }
}

/// Read-only hint to a remote worker. Never consumed by native acceptance.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct FollowClock {
    pub tip: Hash64,
    pub source: Hash64,
    pub tip_daa: u64,
    pub blue: u64,
    pub daa: u64,
    pub close: Hash64,
    pub slot: u64,
    pub claim: Hash64,
    pub original: Hash64,
    pub panel: Hash64,
    pub approval: Option<Hash64>,
    pub edge: Option<u64>,
}

impl FollowClock {
    pub fn matches(
        &self,
        state: &PalwChainStateV2,
        tip: Hash64,
        job: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        blue: u64,
        daa: u64,
        final_stage: bool,
    ) -> bool {
        (self.tip, self.close, self.slot, self.claim, self.blue, self.daa) == (tip, job.close, job.slot, job.claim, blue, daa)
            && state.last_point().is_some_and(|p| p.block == self.source && p.daa_score <= self.tip_daa)
            && state.qf1_panel_draw(self.claim).is_some_and(|d| {
                d.original == self.claim
                    && d.original_block == self.original
                    && d.certificate == self.panel
                    && state.qf1_original_receipt(self.claim) == Some((self.original, d.deadline))
            })
            && state.qf1_panel_intake_slot_matches(self.close, self.slot, self.claim, self.original)
            && self.approval.is_some() == final_stage
            && self.approval == state.qf1_panel_approval_block(self.claim)
    }
}
