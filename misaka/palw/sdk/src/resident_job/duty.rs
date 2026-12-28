//! One accepted v2 Job, its assigned EXEC slot and the resulting Original.
//! All rows come from one already authenticated committed state. Missing
//! source bodies, older profiles and non-observation grant no new work.
use super::{Hash64, JobPhaseV1, Value, bad, io, json};
use kaspa_consensus_core::{
    palw_minimal_review_v1::{ReviewRoleV1, ReplayVerdictV1, verify_approval},
    palw_state_v2::{PalwChainStateV2, minimal_review::MinimalFailureKindV1},
};

fn failure_kind(kind: MinimalFailureKindV1) -> &'static str {
    match kind {
        MinimalFailureKindV1::UnapprovedDeadline => "unapproved-deadline",
        MinimalFailureKindV1::ObjectiveFalseCcu => "objective-false-ccu",
        MinimalFailureKindV1::SupplyNotEstablished => "supply-not-established",
    }
}

/// Use the same selected clock for the Claim and any assigned review.
/// A Claim need not have a minimal-review Job or an open notice yet.
pub fn selected_court_clock(w: kaspa_consensus_core::palw_state_v2::court6h::FastCourtWindowV1) -> Value {
    json!({"openedMs":w.opened_ms.map(|v|v.to_string()),"closedMs":w.notice_end_ms.map(|v|v.to_string()),
            "dataEndMs":w.data_end_ms.map(|v|v.to_string()),"replayEndMs":w.replay_end_ms.map(|v|v.to_string()),
            "serviceTargetMs":w.service_target_ms.map(|v|v.to_string()),"noticed":w.noticed,
            "filingEndMs":w.filing_end_ms.map(|v|v.to_string()),"selectedMs":w.selected_ms.to_string(),
            "unresolved":w.unresolved,"terminal":w.terminal})
}

pub fn selected_duty(
    state: &PalwChainStateV2,
    claim: Hash64,
    close: Hash64,
    slot: u64,
    reservation: Hash64,
) -> io::Result<Option<Value>> {
    let Some(row) = state.minimal_review_original_offer(claim)? else { return Ok(None) };
    let Some(terms) = row.offer.review.as_ref().filter(|_| row.offer.version == 2) else { return Ok(None) };
    // Use the retained candidate snapshot. Recomputing it from today's
    // operators would substitute another cycle after a role rotation.
    let snapshot = state.minimal_review_candidate_snapshot(terms.candidate_snapshot)?
        .ok_or_else(|| bad("selected Job lacks its retained candidate snapshot"))?;
    terms.check_policy(&snapshot.policy)?;
    if snapshot.network != row.offer.network || snapshot.profile != row.offer.profile
        || snapshot.lease != row.offer.lease || snapshot.job_scope != row.offer.job.id()
        || snapshot.parent.block != row.offer.source_anchor || terms.snapshot_parent != snapshot.parent.block
        || snapshot.model != row.offer.job.class_id || snapshot.execution_contract != row.offer.job.gc2.rule
        || snapshot.miner_bond != terms.miner_bond || snapshot.miner_owner_key != row.offer.job.owner
        || snapshot.original_deadline_daa != terms.original_deadline_daa || snapshot.original_deadline_ms != terms.original_deadline_ms
    {
        return Err(bad("selected candidate snapshot changed the accepted Job, owner or deadlines"));
    }
    let original = kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_observation(state, claim)?
        .ok_or_else(|| bad("accepted Job lacks its original work source"))?;
    if row.phase != (JobPhaseV1::ExecBound { close, slot, reservation })
        || original.execution_anchor() != close
        || original.exec_slot() != slot
        || original.reservation() != reservation
        || state.qf1_original_for_slot(close, slot)?.map(|(id, row)| (id, row.original_block))
            != Some((claim, original.original_block()))
    {
        return Err(bad("Job and Claim differ in selected EXEC slot or reservation"));
    }
    let block = original.original_block();
    let work = original.work_key();
    let set = state.minimal_review_candidate_set(claim)?;
    if let Some(set) = &set {
        set.validate()?;
        if set.source.claim != claim
            || set.source.work_key != work
            || set.source.original_block != block
            || set.source.profile != row.offer.profile
            || set.source.model != row.offer.job.class_id
            || set.policy.id() != terms.policy || set.commitment() != snapshot.commitment()
            || set.source.miner_operator != snapshot.miner_operator || set.miner_control_group != snapshot.miner_control_group
            || set.original_deadline_ms != terms.original_deadline_ms
            || set.original_deadline_daa != terms.original_deadline_daa
        {
            return Err(bad("selected review differs from the retained Job or deadline"));
        }
    }
    let allocation = state.minimal_review_allocation(claim, ReviewRoleV1::G14)?;
    let signed = state.minimal_review_signed_approval(claim, ReviewRoleV1::G14)?;
    let g14 = if let Some(a) = &allocation {
        let selected = set.as_ref().ok_or_else(|| bad("G14 assignment has no selected candidates"))?;
        if a.claim != claim
            || a.role != ReviewRoleV1::G14
            || a.candidate_set != selected.id() || a.original_admission != selected.source.original_admission
            || a.original_deadline_ms != terms.original_deadline_ms
            || a.original_deadline_daa != terms.original_deadline_daa
            || state.minimal_review_allocation_by_id(a.id())?.as_ref() != Some(a)
        {
            return Err(bad("G14 allocation differs from its original selection"));
        }
        // A lone role statement can precede the aggregate receipt. Do
        // not report its presence until bound to this exact selected seat.
        let statement = if let Some(bytes) = signed.as_ref() {
            let seat = selected.candidates.iter().find(|c| Some(c.panel_id) == a.selected())
                .ok_or_else(|| bad("recorded G14 approval has no selected seat"))?;
            let approval = verify_approval(bytes, &seat.signing_key)?;
            if !approval.matches_source(&selected.source) || approval.role != ReviewRoleV1::G14
                || approval.allocation != a.id() || approval.panel_id != seat.panel_id
                || approval.selected_position != a.position || approval.operator_id != seat.operator_id
                || approval.verdict != ReplayVerdictV1::Matches
            {
                return Err(bad("G14 statement differs from selected assignment or work"));
            }
            Some(approval.id())
        } else { None };
        Some(json!({"allocation":a.id(),"selectedPanel":a.selected(),
            "approvalRecorded":statement.is_some(),"statement":statement}))
    } else if signed.is_some() {
        return Err(bad("G14 statement without selected assignment"));
    } else {
        None
    };
    let verified = state.verified_minimal_approval(claim)?;
    let approval = verified.as_ref().map(|v| v.receipt());
    let public = state.fast_public_window(claim)?;
    let court = state.fast_court_window(claim)?;
    let finality = state.minimal_native_final_receipt(claim)?;
    let failure = state.minimal_failed_review(claim)?;
    let fault = state.minimal_work_fault(claim)?;
    if approval.is_some_and(|a| {
        a.claim != claim
            || a.original_block != block
            || a.work_key != work || a.model != row.offer.job.class_id || a.profile != row.offer.profile
            || Some(a.allocations[0]) != allocation.as_ref().map(|a| a.id())
    }) || public.is_some_and(|w| w.claim != claim || w.original_block != block || w.profile != row.offer.profile
            || Some(w.approval) != approval.map(|a| a.id()))
        || court.is_some_and(|w| w.profile != row.offer.profile)
        || fault.as_ref().is_some_and(|f| set.as_ref().is_none_or(|s|
            f.source != s.source.accounting_source() || f.work != s.source.work))
        || failure
            .as_ref()
            .is_some_and(|f| f.claim != claim || f.original_block != block || f.offer != row.id() || f.lease != row.offer.lease
                || f.snapshot != terms.candidate_snapshot)
        || finality.as_ref().is_some_and(|f| f.claim() != claim || f.work() != work || approval.is_none())
    {
        return Err(bad("review, supply or Final crossed the original Job identity"));
    }
    let (reason, resume) = if failure.is_some() || fault.is_some() {
        ("review-terminal", "retain-original-and-reconcile-liabilities")
    } else if court.is_some_and(|w| w.unresolved) {
        ("court-unresolved", "await-selected-court-resolution")
    } else if set.is_none() {
        ("work-admission", "await-selected-owner-work")
    } else if allocation.as_ref().and_then(|a| a.selected()).is_none() {
        ("g14-selection", "await-selected-allocation")
    } else if approval.is_none() {
        ("review-approval", "await-original-contract-approval")
    } else if public.is_none() {
        ("supply-unobserved", "await-selected-material-receipt")
    } else if finality.is_none() {
        ("final-unobserved", "await-selected-final")
    } else if court.is_some_and(|w| w.public_open()) {
        ("public-window", "recheck-original-public-deadline")
    } else {
        ("", "")
    };
    Ok(Some(json!({
        "offer":row.id(),"job":row.offer.job.id(),"claim":claim,"originalBlock":block,"work":work,
        "lease":row.offer.lease,"sequence":row.offer.cycle_sequence.to_string(),"candidateSnapshot":terms.candidate_snapshot,
        "close":close,"slot":slot.to_string(),"reservation":reservation,
        "originalDeadlineDaa":terms.original_deadline_daa.to_string(),"originalDeadlineMs":terms.original_deadline_ms.to_string(),
        "g14":g14,"approval":approval.map(|a|a.id()),"supply":public.map(|w|w.supply),
        "court":court.map(selected_court_clock),
        "finalBlock":finality.as_ref().map(|f|f.block()),"failure":failure.as_ref().map(|f|f.id()),
        "failureKind":failure.as_ref().map(|f|failure_kind(f.kind)),
        "failureDaa":failure.as_ref().map(|f|f.closed.daa_score.to_string()),
        "failureMs":failure.as_ref().map(|f|f.closed_ms.to_string()),
        "workFault":fault.as_ref().map(|f|f.id()),
        "waitReason":(!reason.is_empty()).then_some(reason),"resumeCondition":(!resume.is_empty()).then_some(resume)
    })))
}
