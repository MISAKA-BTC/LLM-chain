//! One accepted v2 Job, its assigned EXEC slot and the resulting Original.
//! All rows come from one already authenticated committed state. Missing
//! source bodies, older profiles and non-observation grant no new work.
use super::{Hash64, JobPhaseV1, Value, bad, io, json};
use kaspa_consensus_core::{palw_minimal_review_v1::ReviewRoleV1, palw_state_v2::PalwChainStateV2};

pub fn selected_duty(
    state: &PalwChainStateV2,
    claim: Hash64,
    close: Hash64,
    slot: u64,
    reservation: Hash64,
) -> io::Result<Option<Value>> {
    let Some(row) = state.minimal_review_original_offer(claim)? else { return Ok(None) };
    let Some(terms) = row.offer.review.as_ref().filter(|_| row.offer.version == 2) else { return Ok(None) };
    let original = kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_observation(state, claim)?
        .ok_or_else(|| bad("accepted Job lacks its original work source"))?;
    if row.phase != (JobPhaseV1::ExecBound { close, slot, reservation })
        || original.execution_anchor() != close
        || original.exec_slot() != slot
        || original.reservation() != reservation
        || state.qf1_original_for_slot(close, slot)?.map(|(id, _)| id) != Some(claim)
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
            || set.original_deadline_ms != terms.original_deadline_ms
            || set.original_deadline_daa != terms.original_deadline_daa
        {
            return Err(bad("selected review differs from the retained Job or deadline"));
        }
    }
    let allocation = state.minimal_review_allocation(claim, ReviewRoleV1::G14)?;
    let g14 = if let Some(a) = &allocation {
        if a.claim != claim
            || a.role != ReviewRoleV1::G14
            || Some(a.candidate_set) != set.as_ref().map(|s| s.id())
            || a.original_deadline_ms != terms.original_deadline_ms
            || a.original_deadline_daa != terms.original_deadline_daa
            || state.minimal_review_allocation_by_id(a.id())?.as_ref() != Some(a)
        {
            return Err(bad("G14 allocation differs from its original selection"));
        }
        Some(json!({"allocation":a.id(),"selectedPanel":a.selected(),
            "approvalRecorded":state.minimal_review_signed_approval(claim,ReviewRoleV1::G14)?.is_some()}))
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
            || a.work_key != work
            || Some(a.allocations[0]) != allocation.as_ref().map(|a| a.id())
    }) || public.is_some_and(|w| w.claim != claim || w.original_block != block || Some(w.approval) != approval.map(|a| a.id()))
        || failure
            .as_ref()
            .is_some_and(|f| f.claim != claim || f.original_block != block || f.offer != row.id() || f.lease != row.offer.lease)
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
        "originalDeadlineDaa":terms.original_deadline_daa.to_string(),"originalDeadlineMs":terms.original_deadline_ms.to_string(),
        "g14":g14,"approval":approval.map(|a|a.id()),"supply":public.map(|w|w.supply),
        "court":court.map(|w|json!({"openedMs":w.opened_ms.map(|v|v.to_string()),"closedMs":w.notice_end_ms.map(|v|v.to_string()),
            "filingEndMs":w.filing_end_ms.map(|v|v.to_string()),"selectedMs":w.selected_ms.to_string(),
            "unresolved":w.unresolved,"terminal":w.terminal})),
        "finalBlock":finality.as_ref().map(|f|f.block()),"failure":failure.as_ref().map(|f|f.id()),
        "workFault":fault.as_ref().map(|f|f.id()),
        "waitReason":(!reason.is_empty()).then_some(reason),"resumeCondition":(!resume.is_empty()).then_some(resume)
    })))
}
