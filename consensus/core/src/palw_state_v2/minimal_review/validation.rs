//! Immutable native evidence is checked during ordinary replay and IBD.
use super::*;
use super::super::bmr1::minimal_review as lots;

pub(super) fn validate_work(state:&PalwChainStateV2,row:&ReviewRecord)->io::Result<()> {
    crate::pq_accounts::auth_limits::rechecks::minimal::work(row.set.candidates.len(), || check_work(state,row))
}

// The stored approval reopens the same work and both signed roles in
// one operation. Enter once so the inner work does not reserve twice.
pub(super) fn validate_approved_work(
    state: &PalwChainStateV2, row: &ReviewRecord, route: &PalwKernelRouteStateV1, stored: &ApprovalRecord,
) -> io::Result<[MinimalAllocationV1; 2]> {
    crate::pq_accounts::auth_limits::rechecks::minimal::approved(row.set.candidates.len(), || {
        check_work(state,row)?;
        check_saved_approval(route,row,stored)
    })
}

// The fault reader prepays both work and attribution before entering here.
pub(super) fn check_work(state:&PalwChainStateV2,row:&ReviewRecord)->io::Result<()> {
    row.set.validate()?;
    let snapshot=state.minimal_review_candidate_snapshot(row.snapshot)?.ok_or_else(||invalid("review lost candidate snapshot"))?;
    let lease=snapshot::check_retained_snapshot(state,&snapshot)?;
    if !review_fits(lease.lease.version,&snapshot.policy,row.frozen_clock_ms,snapshot.original_deadline_ms,
        row.set.frozen_at.daa_score,snapshot.original_deadline_daa) {
        return Err(invalid("retained review exceeds its original admission window"));
    }
    let offer=state.fast_cycle_offer(row.offer)?.ok_or_else(||invalid("review lost signed Job"))?;
    let terms=offer.offer.review.as_ref().ok_or_else(||invalid("review source is a legacy Job"))?;
    let original=state.gc2_original_source(row.set.source.claim)?.ok_or_else(||invalid("review lost natural Original"))?;
    let checked=state.verify_retained_canonical_job_work(row.set.source.claim,&row.facts)?;
    let statement=miner::verify_miner_work(&row.miner_signed,&offer.offer.job.owner)?;
    statement.check_node_work(&checked)?;
    let source=&row.set.source;
    if row.lease!=snapshot.lease || row.lease!=offer.offer.lease || row.snapshot!=terms.candidate_snapshot
        || offer.offer.job.id()!=snapshot.job_scope || offer.offer.job.owner!=snapshot.miner_owner_key
        || snapshot.parent.block!=terms.snapshot_parent
        || snapshot.miner_bond!=terms.miner_bond || snapshot.miner_operator!=source.miner_operator
        || snapshot.model!=source.model || snapshot.execution_contract!=source.execution_contract
        || snapshot.network!=source.network || snapshot.profile!=source.profile || snapshot.policy!=row.set.policy
        || snapshot.commitment()!=source.review_candidates || snapshot.candidates!=row.set.candidates
        || snapshot.miner_control_group!=row.set.miner_control_group || snapshot.original_deadline_ms!=row.set.original_deadline_ms
        || snapshot.original_deadline_daa!=row.set.original_deadline_daa || row.frozen_clock_ms>=row.set.original_deadline_ms
        || row.frozen_clock_ms==0 || source.accounting_source()!=*checked.source() || source.work!=checked.binding()
        || !statement.matches_source(source) || statement.result_commitment!=source.claim
        || source.accepted.block!=original.original_block || source.accepted.subsidy!=0
        || snapshot.parent.blue_score>=source.accepted.blue_score
        || source.original_admission!=digest(b"MISAKA/PALW/MinimalGC2/native-original-admission/v2",&(original,offer.id(),snapshot.id(),statement.id()))
        || state.qf1_original_producer(source.claim,source.original_block)!=Some(snapshot.miner_bond)
    {return Err(invalid("retained review changes native Original, signer, facts or pre-EXEC scope"));}
    Ok(())
}
pub(super) fn validate_allocation(state:&PalwChainStateV2,work:&ReviewRecord,a:&MinimalAllocationV1)->io::Result<()> {
    let set=&work.set;
    let randomness=state.minimal_review_randomness(set.source.claim,a.role,set.id())?.ok_or_else(||invalid("allocation lacks independent TB1 certificate"))?;
    let exclude=if a.role==ReviewRoleV1::GateC {
        let g=state.minimal_review_allocation(a.claim,ReviewRoleV1::G14)?.ok_or_else(||invalid("Gate C lost prior G14"))?;
        Some(set.candidates.iter().find(|c|Some(c.panel_id)==g.selected()).ok_or_else(||invalid("G14 source missing"))?.control_group)
    }else{None};
    let c=set.candidates.iter().find(|c|Some(c.panel_id)==a.selected()).ok_or_else(||invalid("allocation candidate missing"))?;
    if a.version!=VERSION || a.accepted.block==Hash64::default() || a.claim!=set.source.claim || a.original_admission!=set.source.original_admission
        || a.candidate_set!=set.id() || a.randomness!=randomness || a.ordered_candidates!=candidate_order(set,&randomness,exclude)?
        || a.position>set.policy.max_replacements || a.accepted.block==randomness.accepted.block
        || !point_at_or_before(randomness.accepted, a.accepted) || a.original_deadline_ms!=set.original_deadline_ms
        || a.original_deadline_daa!=set.original_deadline_daa || a.accepted.daa_score>set.original_deadline_daa
        || c.liability_sompi[a.role.index()]<set.policy.role_liability_sompi[a.role.index()]
        || c.fee_cap_sompi[a.role.index()]<if a.position==0{set.policy.role_fee_cap_sompi[a.role.index()]}else{set.policy.replacement_fee_cap_sompi[a.role.index()]}
    {return Err(invalid("retained role assignment changes independent selection or bounds"));}
    lots::check(state,a,c,set.policy.role_liability_sompi[a.role.index()])?;
    Ok(())
}
fn row_owner(route:&PalwKernelRouteStateV1,k:&[u8],raw:&[u8])->io::Result<Hash64>{
    if let Some(owner)=supply::row_owner(k,raw)? {return Ok(owner);}
    if let Some(owner)=fault::row_owner(k,raw)? {return Ok(owner);}
    if let Some(owner)=failure::row_owner(k,raw)? {return Ok(owner);}
    if k.starts_with(SNAPSHOT){Ok(borsh::from_slice::<MinimalCandidateSnapshotV1>(raw)?.lease)}
    else if k.starts_with(WORK){Ok(borsh::from_slice::<ReviewRecord>(raw)?.lease)}
    else if k.starts_with(ALLOCATION){Ok(borsh::from_slice::<AllocationRecord>(raw)?.lease)}
    else if k.starts_with(REPLAY){Ok(borsh::from_slice::<ReplayRecord>(raw)?.lease)}
    else if k.starts_with(APPROVED){Ok(borsh::from_slice::<ApprovalRecord>(raw)?.lease)}
    else if k.starts_with(ACTIVE){borsh::from_slice(raw)}
    else if k.starts_with(CURRENT){let id:Hash64=borsh::from_slice(raw)?;
        Ok(read::<AllocationRecord>(route,key(ALLOCATION,id))?.ok_or_else(||invalid("current pointer lost allocation"))?.lease)
    }else{Err(invalid("unknown native minimal review row"))}
}
pub fn retained_bytes(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{
    let Some(route)=&state.kernel_route else{return Ok(0)};let mut sum=0u64;
    for ((table,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..){
        if *table!=TABLE || !k.starts_with(PREFIX){break;}
        if row_owner(route,k,raw)?==lease {sum=sum.checked_add(u64::try_from(9+k.len()+raw.len()).map_err(|_|invalid("review stock overflow"))?).ok_or_else(||invalid("review stock overflow"))?;}
    }Ok(sum)
}
pub(crate) fn scan_row<R:io::Read>(k:&[u8],r:&mut NativeWireReaderV1<R>)->io::Result<NativeWireShapeV1>{
    if let Some(shape)=supply::scan(k,r){return shape;}
    if let Some(shape)=fault::scan(k,r){return shape;}
    if let Some(shape)=failure::scan(k,r){return shape;}
    let exact=|p:&[u8],n:usize|k.strip_prefix(p).is_some_and(|s|s.len()==n);
    if exact(SNAPSHOT,64){MinimalCandidateSnapshotV1::scan_native_wire_v1(r)}
    else if exact(WORK,64){ReviewRecord::scan_native_wire_v1(r)}
    else if exact(ALLOCATION,64){AllocationRecord::scan_native_wire_v1(r)}
    else if exact(REPLAY,65){ReplayRecord::scan_native_wire_v1(r)}
    else if exact(APPROVED,64){ApprovalRecord::scan_native_wire_v1(r)}
    else if exact(ACTIVE,64)||exact(CURRENT,65){Hash64::scan_native_wire_v1(r)}
    else{Err(invalid("unknown or malformed minimal review native row"))}
}
pub(in crate::palw_state_v2) fn restored_pointer_count(route:&PalwKernelRouteStateV1)->io::Result<u64>{
    let mut count=0u64;
    for ((t,k),raw) in route.aux.range((TABLE,ALLOCATION.to_vec())..){
        if *t!=TABLE || !k.starts_with(ALLOCATION){break;}
        let row:AllocationRecord=borsh::from_slice(raw)?;
        if *k!=key(ALLOCATION,row.allocation.id()){return Err(invalid("allocation lot key changed"));}
        let work=work_from_route(route,row.allocation.claim)?.ok_or_else(||invalid("lot lost Original"))?;
        let c=work.set.candidates.iter().find(|c|Some(c.panel_id)==row.allocation.selected()).ok_or_else(||invalid("lot candidate missing"))?;
        if lots::check_route(route,&row.allocation,c,work.set.policy.role_liability_sompi[row.allocation.role.index()])?.held {
            count=count.checked_add(1).ok_or_else(||invalid("review pointer count overflow"))?;
        }
    }Ok(count)
}

// Blue strictly increases on this selected history. DAA and absolute
// consensus time may plateau. Equal Blue requires the very same point.
pub(in crate::palw_state_v2) fn point_at_or_before(first: PalwBlockContextV2, last: PalwBlockContextV2) -> bool {
    first.block != Hash64::default() && last.block != Hash64::default()
        && (first == last || (first.block != last.block && first.blue_score < last.blue_score && first.daa_score <= last.daa_score))
}

/// A step consumed from the parent must precede the accepting block.
/// Both DAA and the absolute lease clock may stay unchanged across blocks.
pub(super) fn prior_step(first: PalwBlockContextV2, first_ms: u64, next: PalwBlockContextV2, next_ms: u64) -> bool {
    first.block != next.block && first_ms <= next_ms && point_at_or_before(first, next)
}

/// The latest pointer is checked against the whole replacement chain by
/// validate_restored_state. Include unsigned assignments too: they still
/// own liability lots even when no replay ever arrived.
pub(super) fn check_terminal_history(
    state: &PalwChainStateV2, claim: Hash64, end: PalwBlockContextV2, end_ms: u64,
) -> io::Result<()> {
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing terminal review route"))?;
    let through = |point, ms| point_at_or_before(point, end) && ms <= end_ms
        && (point.block != end.block || ms == end_ms);
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        if let Some((seat, allocated_ms)) = state.minimal_review_allocation_with_clock(claim, role)?
            && !through(seat.accepted, allocated_ms)
        {
            return Err(invalid("role allocation follows the terminal review decision"));
        }
        // Replay and fault carriers are mutually exclusive. An expired
        // review also cannot take a new replay at its closing point.
        if let Some(replay) = read::<ReplayRecord>(route, role_key(REPLAY, claim, role))?
            && !prior_step(replay.accepted, replay.accepted_ms, end, end_ms)
        {
            return Err(invalid("review closure lacks a preceding replay"));
        }
    }
    // advance() may issue approval before a same-block Court decision.
    if let Some(approval) = read::<ApprovalRecord>(route, key(APPROVED, claim))?
        && !through(approval.receipt.accepted, approval.clock_ms)
    {
        return Err(invalid("review approval follows the terminal decision"));
    }
    Ok(())
}

pub(super) fn review_is_live(now: u64, deadline: u64, daa: u64, last_daa: u64, approved: bool, fault: bool) -> bool {
    now < deadline && daa <= last_daa && !approved && !fault
}

pub(in crate::palw_state_v2) fn validate_restored_state(state:&PalwChainStateV2)->Result<(),PalwStateV2Error>{
    let Some(route)=&state.kernel_route else{return Ok(())};
    if route.aux.keys().any(|(_,k)|k.starts_with(LEGACY_PREFIX)){return Err(INVALID);}
    let at=state.last_point().copied();let mut active=0usize;let mut active_limit=u32::MAX;let mut profiles=std::collections::BTreeMap::new();
    let mut history=std::collections::BTreeMap::<(Hash64,usize),Vec<AllocationRecord>>::new();
    for ((table,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..){
        if *table!=TABLE || !k.starts_with(PREFIX){break;}
        let mut reader=NativeWireReaderV1::new(raw.as_slice(),raw.len() as u64);
        scan_row(k,&mut reader).map_err(|_|INVALID)?;
        if reader.remaining()!=0{return Err(INVALID);}
        if supply::validate_row(route,k,raw).map_err(|_|INVALID)? {continue;}
        if fault::validate_row(state,k,raw).map_err(|_|INVALID)? {continue;}
        if failure::validate_row(state,k,raw).map_err(|_|INVALID)? {continue;}
        if k.starts_with(SNAPSHOT){
            let row:MinimalCandidateSnapshotV1=borsh::from_slice(raw).map_err(|_|INVALID)?;
            if *k!=key(SNAPSHOT,row.id()){return Err(INVALID)}
            snapshot::check_retained_snapshot(state,&row).map_err(|_|INVALID)?;
            profiles.insert(row.lease,row.policy);
        }else if k.starts_with(WORK){
            let row:ReviewRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            if *k!=key(WORK,row.set.source.claim) || at.is_none_or(|p|!point_at_or_before(row.set.frozen_at,p)) || row.set.frozen_at.daa_score>row.set.original_deadline_daa{return Err(INVALID)}
            validate_work(state,&row).map_err(|_|INVALID)?;
            let duty = state.fast_cycle_lease(row.lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
            if duty.lease.independent() {
                let claim = row.set.source.claim;
                let clock = duty.elapsed_clock(state.selected_rate_clock_ms().map_err(|_| INVALID)?.ok_or(INVALID)?)
                    .map_err(|_| INVALID)?;
                // The inverse matters too. A stale ACTIVE row after expiry
                // would keep capacity reserved and wake a retired worker.
                let needs_slot = review_is_live(clock.0, row.set.original_deadline_ms,
                    at.ok_or(INVALID)?.daa_score, row.set.original_deadline_daa,
                    route.aux.contains_key(&(TABLE, key(APPROVED, claim))),
                    state.minimal_work_fault(claim).map_err(|_| INVALID)?.is_some());
                if super::super::minimal_review_fee::bound_review_claim(state, row.offer).map_err(|_| INVALID)? != Some(claim)
                    || needs_slot != route.aux.contains_key(&(TABLE, key(ACTIVE, claim))) {
                    return Err(INVALID);
                }
            }
        }else if k.starts_with(ALLOCATION){
            let row:AllocationRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            let work=state.minimal_work_record(row.allocation.claim).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if *k!=key(ALLOCATION,row.allocation.id()) || row.lease!=work.lease || row.allocated_ms>=work.set.original_deadline_ms
                || row.allocated_ms < work.frozen_clock_ms || row.allocation.accepted.daa_score > work.set.original_deadline_daa
                || !point_at_or_before(work.set.frozen_at,row.allocation.accepted)
                || at.is_none_or(|p|!point_at_or_before(row.allocation.accepted,p)){return Err(INVALID)}
            validate_allocation(state,&work,&row.allocation).map_err(|_|INVALID)?;
            history.entry((row.allocation.claim,row.allocation.role.index())).or_default().push(row);
        }else if k.starts_with(REPLAY){
            let row:ReplayRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            let work=state.minimal_work_record(row.claim).map_err(|_|INVALID)?.ok_or(INVALID)?;
            let a=state.minimal_review_allocation(row.claim,row.role).map_err(|_|INVALID)?.ok_or(INVALID)?;
            let c=work.set.candidates.iter().find(|c|Some(c.panel_id)==a.selected()).ok_or(INVALID)?;
            let signed=verify_approval(&row.signed,&c.signing_key).map_err(|_|INVALID)?;
            let allocated:AllocationRecord=read(route,key(ALLOCATION,a.id())).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if row.accepted.block==Hash64::default()||row.accepted_ms>=work.set.original_deadline_ms
                ||full_response_end(allocated.allocated_ms,work.set.policy.response_timeout_ms,work.set.original_deadline_ms)
                    .is_none_or(|end|row.accepted_ms>=end)
                ||*k!=role_key(REPLAY,row.claim,row.role)||row.lease!=work.lease||row.allocation!=a.id()
                || signed.role!=row.role||signed.allocation!=a.id()||signed.panel_id!=c.panel_id||signed.operator_id!=c.operator_id
                ||signed.selected_position!=a.position||!signed.matches_source(&work.set.source)||signed.verdict!=ReplayVerdictV1::Matches
                || !prior_step(a.accepted, allocated.allocated_ms, row.accepted, row.accepted_ms)
                ||row.accepted.daa_score>work.set.original_deadline_daa||at.is_none_or(|p|!point_at_or_before(row.accepted,p)){return Err(INVALID)}
        }else if k.starts_with(APPROVED){
            let row:ApprovalRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            if *k!=key(APPROVED,row.receipt.claim)||at.is_none_or(|p|!point_at_or_before(row.receipt.accepted,p)){return Err(INVALID)}
            state.verified_minimal_approval(row.receipt.claim).map_err(|_|INVALID)?.ok_or(INVALID)?;
        }else if k.starts_with(ACTIVE){
            let claim=Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_|INVALID)?);
            let work=state.minimal_work_record(claim).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if borsh::from_slice::<Hash64>(raw).map_err(|_|INVALID)?!=work.lease || route.aux.contains_key(&(TABLE,key(APPROVED,claim)))
                || route.aux.contains_key(&(TABLE,key(failure::FAILED,claim)))
                || state.minimal_work_fault(claim).map_err(|_|INVALID)?.is_some(){return Err(INVALID)}
            active=active.checked_add(1).ok_or(INVALID)?;
            active_limit=active_limit.min(work.set.policy.max_active_reviews);
        }else if k.starts_with(CURRENT){
            let id:Hash64=borsh::from_slice(raw).map_err(|_|INVALID)?;
            let row:AllocationRecord=read(route,key(ALLOCATION,id)).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if *k!=role_key(CURRENT,row.allocation.claim,row.allocation.role){return Err(INVALID)}
        }else{return Err(INVALID)}
    }
    for ((claim,role),mut rows) in history {
        rows.sort_by_key(|r|r.allocation.position);
        let work=state.minimal_work_record(claim).map_err(|_|INVALID)?.ok_or(INVALID)?;
        for (i,row) in rows.iter().enumerate(){
            if row.previous!=i.checked_sub(1).map(|j|rows[j].allocation.id())
                ||admission::scheduled_position(state,&work,row.allocation.role,i.checked_sub(1).map(|j|&rows[j]),row.allocation.accepted,row.allocated_ms)
                    .map_err(|_|INVALID)?!=Some(row.allocation.position){return Err(INVALID)}
            if i>0 {
                let prior=&rows[i-1];
                check_replacement_scope(&work.set.policy,&prior.allocation,&row.allocation).map_err(|_|INVALID)?;
                if row.allocated_ms<prior.allocated_ms.checked_add(work.set.policy.response_timeout_ms).ok_or(INVALID)? {return Err(INVALID)}
            }
        }
        let role=if role==0{ReviewRoleV1::G14}else{ReviewRoleV1::GateC};
        if state.minimal_review_allocation(claim,role).map_err(|_|INVALID)?.map(|a|a.id())!=rows.last().map(|r|r.allocation.id()){return Err(INVALID)}
    }
    if active>active_limit as usize{return Err(INVALID)}
    for (lease,policy) in profiles {
        if retained_bytes(state,lease).map_err(|_|INVALID)?>policy.max_retained_bytes{return Err(INVALID)}
    }
    Ok(())
}
/// Replay must enforce the same parent-state hold as advance and
/// verify_admission. A same-block verdict may change the child state.
/// Use the restored parent for undo too, never today's tip or a live RPC.
pub(in crate::palw_state_v2) fn check_parent(
    parent: &PalwChainStateV2, delta: &PalwStateDeltaV2,
) -> Result<(), PalwStateV2Error> {
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, new: Some(_), .. } = entry else { continue };
        // Each assignment creates or replaces CURRENT. No untrusted value
        // needs to be deserialized before the native shape and size checks.
        let bytes = if let Some(id) = k.strip_prefix(APPROVED) {
            id
        } else if let Some(role) = k.strip_prefix(CURRENT).or_else(|| k.strip_prefix(REPLAY)) {
            if role.len() != 65 { return Err(INVALID); }
            &role[..64]
        } else {
            continue;
        };
        let claim = Hash64::from_bytes(bytes.try_into().map_err(|_| INVALID)?);
        if parent.minimal_replay_on_hold(claim).map_err(|_| INVALID)?
            || !parent.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, key(ACTIVE, claim))))
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_delta(delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    use super::super::bmr1::qf1::{WorkDisclosure, minimal_work_offence_id};
    let mut timing=super::super::court6h::DeltaTime::default();
    let mut disclosure = WorkDisclosure::default();
    for (index, entry) in delta.entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow{table,key:k,old,new}=entry else{continue};
        disclosure.observe(entry, delta.entries[..index].last())?;
        if *table==TABLE && k.starts_with(b"fast600/") {
            if let Some(raw)=new {timing.observe(delta.point,k,raw)?;}
            continue;
        }
        if k.starts_with(LEGACY_PREFIX){return Err(INVALID)}
        if !k.starts_with(PREFIX){continue;}
        if *table!=TABLE{return Err(INVALID)}
        for raw in [old,new].into_iter().flatten(){
            let mut reader=NativeWireReaderV1::new(raw.as_slice(),raw.len() as u64);
            scan_row(k,&mut reader).map_err(|_|INVALID)?;
            if reader.remaining()!=0{return Err(INVALID)}
        }
        if k.starts_with(ACTIVE)||k.starts_with(supply::SUPPLY_ACTIVE){if old.is_some()==new.is_some(){return Err(INVALID)};continue;}
        if k.starts_with(CURRENT){if new.is_none() || old==new{return Err(INVALID)};continue;}
        if old.is_some()||new.is_none(){return Err(INVALID)}
        let raw=new.as_ref().ok_or(INVALID)?;
        let (point,ms) = if k.starts_with(WORK) {
            let row:ReviewRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.set.frozen_at,row.frozen_clock_ms)
        } else if k.starts_with(ALLOCATION) {
            let row:AllocationRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.allocation.accepted,row.allocated_ms)
        } else if k.starts_with(REPLAY) {
            let row:ReplayRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.accepted,row.accepted_ms)
        } else if k.starts_with(APPROVED) {
            let row:ApprovalRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.receipt.accepted,row.clock_ms)
        } else if k.starts_with(supply::PROBE) {
            let row:supply::ProbeRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.accepted,row.clock_ms)
        } else if k.starts_with(supply::READY) {
            let row:supply::NativeSupplyStartV1=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.opened,row.opened_ms)
        } else if k.starts_with(fault::FAULT) {
            let row:fault::FaultRecord=borsh::from_slice(raw).map_err(|_|INVALID)?;
            disclosure.judgment(row.case.claim, row.actors.iter().map(minimal_work_offence_id))?;
            (row.accepted,row.clock_ms)
        } else if k.starts_with(failure::FAILED) {
            let row:failure::FailedMinimalReviewV1=borsh::from_slice(raw).map_err(|_|INVALID)?;
            (row.closed,row.closed_ms)
        } else { continue };
        if point!=delta.point {return Err(INVALID)}
        timing.require(ms)?;
    }
    disclosure.finish()?;
    timing.finish()
}
pub(in crate::palw_state_v2) fn finish_delta(state:&PalwChainStateV2,delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    if delta.entries.iter().any(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow{key,..} if key.starts_with(PREFIX))) {
        validate_restored_state(state)?;
        super::super::minimal_review_fee::check_review_slots(state, None).map_err(|_| INVALID)?;
    }Ok(())
}


#[cfg(test)]
mod chronology_tests {
    use super::*;
    #[test]
    fn selected_history_allows_daa_plateaus_but_not_peer_blocks_at_one_blue_score() {
        let h = Hash64::from_u64_word;
        let p = PalwBlockContextV2 { block: h(1), blue_score: 10, daa_score: 22, subsidy: 3 };
        let next = PalwBlockContextV2 { block: h(2), blue_score: 12, ..p };
        assert!(point_at_or_before(p, p));
        assert!(point_at_or_before(p, next));
        assert!(!point_at_or_before(next, p));
        assert!(!point_at_or_before(p, PalwBlockContextV2 { block: h(2), ..p }));
        assert!(!point_at_or_before(p, PalwBlockContextV2 { daa_score: 21, ..next }));
        assert!(!point_at_or_before(p, PalwBlockContextV2 { blue_score: 13, ..p }));
    }
}
