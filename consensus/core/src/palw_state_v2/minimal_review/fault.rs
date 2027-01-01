//! Ordinary objective CCU Court receipt and individually funded recovery.
use super::*;
use crate::palw_offence_v1::PalwOffenceKindV1;
use crate::palw_minimal_review_v1::court::{self,WorkFactsCaseV1,WorkFactsFaultReceiptV1,IndividualWorkFaultV1};
pub(super) const FAULT:&[u8]=b"MinimalReview/v2/work-fault/";
#[derive(Clone,Debug,BorshSerialize,BorshDeserialize)]
pub(super) struct FaultRecord {pub lease:Hash64,pub case:WorkFactsCaseV1,pub fault:WorkFactsFaultReceiptV1,
    pub actors:Vec<IndividualWorkFaultV1>,pub accepted:PalwBlockContextV2,pub clock_ms:u64}
// Derive the full set before any debit. Only an actual signed approval
// already present in this selected prefix can add a reviewer's liability.
fn responsible(state:&PalwChainStateV2,proof:&court::VerifiedWorkFactsFaultV1)
    ->io::Result<Vec<court::VerifiedIndividualWorkFaultV1>>{
    let mut actors=vec![court::attribute_native_miner_fault(state,proof)?];
    for role in [ReviewRoleV1::G14,ReviewRoleV1::GateC] {
        if let Some(actor)=court::attribute_native_replay_fault(state,role,proof)?{actors.push(actor);}
    }
    Ok(actors)
}
pub(super) fn verify(params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,point:PalwBlockContextV2,payload:&[u8])->io::Result<FaultRecord>{
    let case=WorkFactsCaseV1::decode(payload)?;
    let work=state.minimal_work_record(case.claim)?.ok_or_else(||invalid("CCU proof has no actual signed Original facts"))?;
    if state.minimal_failed_review(case.claim)?.is_some()||state.minimal_work_fault(case.claim)?.is_some()||state.fast_final_payload_release(case.claim)?.is_some(){return Err(invalid("CCU proof duplicates a judgement or follows native release"));}
    validate_work(state,&work)?;
    let lease=state.fast_cycle_lease(work.lease)?.ok_or_else(||invalid("CCU proof lost original service scope"))?;
    let now=super::super::fast_jobs::inclusion_clock(params,native,state,&lease.profile)?.0;
    let allowed=state.fast_court_window(case.claim)?.is_some_and(|w|
        w.work_facts_open_at(now,point.daa_score,work.set.original_deadline_ms,work.set.original_deadline_daa));
    if !allowed{return Err(invalid("CCU evidence has no timely original or pending public opportunity"));}
    let checked=state.verify_canonical_job_work(params,case.claim,&work.facts)?;
    let proof=court::verify_native_work_facts_fault(state,&checked,&work.facts,&case.evidence)?
        .ok_or_else(||invalid("CCU disclosure does not prove a contradiction"))?;
    let actors=responsible(state,&proof)?.iter().map(|a|*a.receipt()).collect::<Vec<_>>();
    Ok(FaultRecord{lease:work.lease,case,fault:*proof.receipt(),actors,accepted:point,clock_ms:now})
}
impl PalwChainStateV2 {
    pub fn minimal_work_fault(&self,claim:Hash64)->io::Result<Option<WorkFactsFaultReceiptV1>>{
        let Some(route)=&self.kernel_route else{return Ok(None)};
        let Some(row):Option<FaultRecord>=read(route,key(FAULT,claim))? else{return Ok(None)};
        if row.case.claim!=claim||row.fault.source.claim!=claim||row.actors.is_empty()||row.actors.len()>3{
            return Err(invalid("objective CCU Court receipt changes exact source"));
        }Ok(Some(row.fault))
    }
}
pub(super) fn bind(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,row:&FaultRecord,
    source:crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource)->Result<(),PalwStateV2Error>{
    if row.accepted!=*point||b.state.minimal_work_fault(row.case.claim).map_err(|_|INVALID)?.is_some(){return Err(INVALID)}
    let work=b.state.minimal_work_record(row.case.claim).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let checked=b.state.verify_retained_canonical_job_work(row.case.claim,&work.facts).map_err(|_|INVALID)?;
    let proof=court::verify_native_work_facts_fault(&b.state,&checked,&work.facts,&row.case.evidence).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if proof.receipt()!=&row.fault||row.lease!=work.lease
        || admission::context_clock(b,point,work.lease)?!=row.clock_ms
        || b.state.fast_court_window(row.case.claim).map_err(|_|INVALID)?.is_none_or(|w|
            !w.work_facts_open_at(row.clock_ms,point.daa_score,work.set.original_deadline_ms,work.set.original_deadline_daa))
        {return Err(INVALID)}
    let attributed=responsible(&b.state,&proof).map_err(|_|INVALID)?;
    if attributed.iter().map(|a|a.receipt()).ne(row.actors.iter()){return Err(INVALID)}
    super::super::fast_cycle::consume_review_court_stock(b,row.lease,work.offer,super::super::fast_cycle::ReviewCourtStockKindV1::Fault)?;
    super::super::court6h::reserve_court_turn(b,point,row.case.claim)?;
    super::super::bmr1::qf1::bind_work_filing(b,row.case.claim,point.block,row.fault.id(),row.fault.evidence,source)?;
    for actor in &attributed {
        super::super::bmr1::qf1::collect_minimal_work_fault(b,point,actor,row.fault.evidence,point.daa_score)?;
    }
    write(b,row.lease,key(FAULT,row.case.claim),Some(row))?;
    if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE,key(supply::SUPPLY_ACTIVE,row.case.claim))){
        write::<Hash64>(b,row.lease,key(supply::SUPPLY_ACTIVE,row.case.claim),None)?;
    }
    if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE,key(ACTIVE,row.case.claim))){
        write::<Hash64>(b,row.lease,key(ACTIVE,row.case.claim),None)?;
    }
    Ok(())
}

fn check_record(state:&PalwChainStateV2,row:&FaultRecord)->io::Result<()> {
    let work=state.minimal_work_record(row.case.claim)?.ok_or_else(||invalid("retained CCU fault lost actual Original"))?;
    // Reopening a retained fault checks the Miner once for work and
    // again for attribution. Only actual signed replay rows add a role.
    // The stored actors are compared after verification, never trusted
    // to set the count. The inactive path skips this projection.
    let (proof, actors) = crate::pq_accounts::auth_limits::rechecks::minimal::fault(
        work.set.candidates.len(),
        || [ReviewRoleV1::G14, ReviewRoleV1::GateC].map(|role| {
            state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, role_key(REPLAY, row.case.claim, role))))
        }),
        || {
            super::validation::check_work(state, &work)?;
            let checked=state.verify_retained_canonical_job_work(row.case.claim,&work.facts)?;
            let proof=court::verify_native_work_facts_fault(state,&checked,&work.facts,&row.case.evidence)?
                .ok_or_else(||invalid("saved CCU disclosure is not a contradiction"))?;
            let actors=responsible(state,&proof)?.iter().map(|a|*a.receipt()).collect::<Vec<_>>();
            Ok((proof, actors))
        },
    )?;
    if row.case.version!=VERSION || row.accepted.block==Hash64::default() || row.lease!=work.lease || row.fault!=*proof.receipt() || actors!=row.actors
        || row.accepted.blue_score<=work.set.frozen_at.blue_score || row.clock_ms<work.frozen_clock_ms
        || state.last_point().is_none_or(|p|row.accepted.blue_score>p.blue_score){return Err(invalid("retained CCU judgement changes its original evidence or actors"));}
    let window=state.fast_court_window(row.case.claim)?.ok_or_else(||invalid("CCU judgement lost its original contract"))?;
    // A later terminal closes new filings. It cannot erase an earlier
    // timely judgement or retroactively turn a late one into a timely one.
    let timely=match state.fast_public_window(row.case.claim)? {
        None=>row.clock_ms<work.set.original_deadline_ms&&row.accepted.daa_score<=work.set.original_deadline_daa,
        Some(open)=>window.filing_time_in_range(row.clock_ms)
            && super::validation::point_at_or_before(open.opened,row.accepted),
    };
    if !timely || row.clock_ms>window.selected_ms
        || row.accepted.daa_score<work.set.frozen_at.daa_score
        || state.last_point().is_none_or(|tip|!super::validation::point_at_or_before(row.accepted,*tip)
            || (row.accepted.block==tip.block&&row.clock_ms!=window.selected_ms))
        || state.fast_final_court_terminal(row.case.claim)?.is_some_and(|t|
            t.kind!=super::super::court6h::CourtTerminalKindV1::ClosedRefuted||t.closed_ms<row.clock_ms)
        || state.minimal_failed_review(row.case.claim)?.is_some_and(|failed|failed.closed_ms<row.clock_ms
            || !super::validation::point_at_or_before(row.accepted,failed.closed)) {
        return Err(invalid("CCU judgement is outside its original filing or recovery interval"));
    }
    validation::check_terminal_history(state, row.case.claim, row.accepted, row.clock_ms)?;
    let original=state.gc2_original_source(row.case.claim)?.ok_or_else(||invalid("CCU judgement source missing"))?;
    for actor in &actors {
        let offence=super::super::bmr1::qf1::minimal_work_offence_id(actor);
        let receipt=state.qf1_bmr1_recovery(offence).ok_or_else(||invalid("CCU conviction has no actual collection receipt"))?;
        let used=state.consumed_offence(&offence).ok_or_else(||invalid("CCU offence lacks once-only native consumption"))?;
        super::super::bmr1::qf1::check_minimal_work_recovery(state,actor,&receipt).map_err(io::Error::other)?;
        if receipt.claim!=row.case.claim || receipt.decision!=row.accepted.block || receipt.case!=row.fault.id()
            || receipt.evidence_case!=row.accepted.block || receipt.evidence!=row.fault.evidence
            || receipt.funding!=actor.responsibility_source || receipt.lot!=actor.liability_lot
            || receipt.filing_daa!=row.accepted.daa_score || receipt.principal_debit>receipt.cap
            || receipt.finder_reserve!=super::super::bmr1::qf1::claim_split(state,row.case.claim).map_err(io::Error::other)?.reserve(u128::from(receipt.principal_debit)) as u64
            || receipt.initial_burn!=receipt.principal_debit-receipt.finder_reserve
            || used.kind!=PalwOffenceKindV1::CourtConviction || used.accused!=actor.responsibility_source.0
            || used.amount!=receipt.cap || used.collected!=receipt.principal_debit || used.accepted_daa!=row.accepted.daa_score
            || used.execution_root!=original.work.execution_anchor || used.claim_id!=row.case.claim {
            return Err(invalid("CCU judgement does not match its individual native principal debit"));
        }
    }
    Ok(())
}
pub(super) fn row_owner(k:&[u8],raw:&[u8])->io::Result<Option<Hash64>> {
    Ok(if k.starts_with(FAULT){Some(borsh::from_slice::<FaultRecord>(raw)?.lease)}else{None})
}
pub(super) fn scan<R:io::Read>(k:&[u8],r:&mut NativeWireReaderV1<R>)->Option<io::Result<NativeWireShapeV1>> {
    k.starts_with(FAULT).then(||if k.len()==FAULT.len()+64 {FaultRecord::scan_native_wire_v1(r)}else{Err(invalid("invalid CCU judgement key"))})
}
pub(super) fn validate_row(state:&PalwChainStateV2,k:&[u8],raw:&[u8])->io::Result<bool> {
    if !k.starts_with(FAULT){return Ok(false)}
    let row:FaultRecord=borsh::from_slice(raw)?;
    if k!=key(FAULT,row.case.claim){return Err(invalid("CCU judgement key differs"));}
    check_record(state,&row)?;Ok(true)
}
crate::palw_native_resource_v1::native_struct!(FaultRecord;lease,case,fault,actors,accepted,clock_ms);
crate::palw_native_resource_v1::wire::wire_struct!(FaultRecord;Hash64,WorkFactsCaseV1,WorkFactsFaultReceiptV1,Vec<IndividualWorkFaultV1>,PalwBlockContextV2,u64);

impl PalwChainStateV2 {
    // The separate archive walk re-authenticates all signatures. Join one
    // physical debit back to that exact decision without another signature
    // pass or attributing the current replacement's lot to an earlier seat.
    pub(in crate::palw_state_v2) fn minimal_work_debit_actor(
        &self, claim: Hash64, matches: impl Fn(&IndividualWorkFaultV1) -> bool,
    ) -> io::Result<(IndividualWorkFaultV1, PalwBlockContextV2, Hash64)> {
        let route = self.kernel_route.as_ref().ok_or_else(|| invalid("missing CCU Court route"))?;
        let raw = route.aux.get(&(TABLE, key(FAULT, claim))).ok_or_else(|| invalid("missing CCU Court judgement"))?;
        // Skip the variable-length disclosure in place. Only the fixed
        // receipt, the original point and at most three actors are needed.
        let mut reader = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
        Hash64::scan_native_wire_v1(&mut reader)?; // lease
        if reader.short()? != VERSION || Hash64::deserialize_reader(&mut reader)? != claim {
            return Err(invalid("CCU debit changed filing scope"));
        }
        court::WorkFactsEvidenceV1::scan_native_wire_v1(&mut reader)?;
        let fault = WorkFactsFaultReceiptV1::deserialize_reader(&mut reader)?;
        let count = reader.word()?;
        if fault.version != VERSION || fault.source.claim != claim || !(1..=3).contains(&count) {
            return Err(invalid("CCU debit changed actor count or claim"));
        }
        let mut selected = None;
        let decision = fault.id();
        for _ in 0..count {
            let actor = IndividualWorkFaultV1::deserialize_reader(&mut reader)?;
            if actor.version != VERSION || actor.claim != claim || actor.fault != decision {
                return Err(invalid("CCU principal debit changed actor or decision"));
            }
            if matches(&actor) && selected.replace(actor).is_some() {
                return Err(invalid("ambiguous CCU principal debit"));
            }
        }
        let accepted = PalwBlockContextV2::deserialize_reader(&mut reader)?;
        let _clock_ms = u64::deserialize_reader(&mut reader)?;
        if reader.remaining() != 0 || accepted.block == Hash64::default() {
            return Err(invalid("invalid CCU principal debit point"));
        }
        Ok((selected.ok_or_else(|| invalid("unattributed CCU principal debit"))?, accepted, fault.evidence))
    }

    pub(crate) fn minimal_work_fault_reporter_independent(&self,offence:Hash64,claim:Hash64,reporter:PalwBondKeyV2)
        ->io::Result<Option<bool>>{
        let Some(route)=&self.kernel_route else{return Ok(None)};
        let Some(row):Option<FaultRecord>=read(route,key(FAULT,claim))? else{return Ok(None)};
        if !row.actors.iter().any(|a|super::super::bmr1::qf1::minimal_work_offence_id(a)==offence){return Ok(None)}
        self.independent_work_reporter(claim,&row.actors,reporter).map(Some)
    }

    /// Derive the pre-disclosure targets with the same attribution and
    /// independence checks as the eventual signed carrier and reveal.
    pub(in crate::palw_state_v2) fn minimal_work_filing_actors(
        &self, proof:&court::VerifiedWorkFactsFaultV1, reporter:Option<PalwBondKeyV2>,
    )->io::Result<Vec<IndividualWorkFaultV1>> {
        let actors=responsible(self,proof)?.iter().map(|a|*a.receipt()).collect::<Vec<_>>();
        if let Some(who)=reporter
            && !self.independent_work_reporter(proof.receipt().source.claim,&actors,who)? {
            return Ok(Vec::new());
        }
        Ok(actors)
    }

    fn independent_work_reporter(&self,claim:Hash64,actors:&[IndividualWorkFaultV1],reporter:PalwBondKeyV2)
        ->io::Result<bool>{
        let Some(who)=self.bond(&reporter) else{return Ok(false)};
        let Some(group)=self.minimal_operator_control_group(reporter)? else{return Ok(false)};
        let work=self.minimal_work_record(claim)?.ok_or_else(||invalid("CCU reporter lost exact signed work"))?;
        for actor in actors {
            if actor.responsibility_source==reporter || actor.operator==who.operator_id {return Ok(false)}
            let Some(other)=self.bond(&actor.responsibility_source) else{return Ok(false)};
            if other.pubkey==who.pubkey||other.payout_payload==who.payout_payload
                ||self.minimal_operator_control_group(actor.responsibility_source)?==Some(group){return Ok(false)}
            if let Some(candidate)=work.set.candidates.iter().find(|c|c.operator_id==actor.operator) {
                if who.pubkey.as_slice()==candidate.signing_key||who.payout_payload==candidate.payout_payload{return Ok(false)}
            }
        }
        Ok(true)
    }
    /// The exact once-only offences for an already accepted objective proof.
    pub fn minimal_work_fault_decision(&self,claim:Hash64)->io::Result<Option<PalwBlockContextV2>>{
        if self.minimal_work_fault(claim)?.is_none(){return Ok(None)}
        let row:FaultRecord=read(self.kernel_route.as_ref().ok_or_else(||invalid("missing CCU Court route"))?,key(FAULT,claim))?
            .ok_or_else(||invalid("missing CCU Court acceptance"))?;
        if row.accepted.block==Hash64::default(){return Err(invalid("CCU Court has no actual accepting block"))}Ok(Some(row.accepted))
    }
    pub fn minimal_work_fault_offences(&self,claim:Hash64)->io::Result<Vec<Hash64>>{
        let Some(route)=&self.kernel_route else{return Ok(Vec::new())};
        let Some(row):Option<FaultRecord>=read(route,key(FAULT,claim))? else{return Ok(Vec::new())};
        check_record(self,&row)?;
        Ok(row.actors.iter().map(super::super::bmr1::qf1::minimal_work_offence_id).collect())
    }
}

#[cfg(test)]
mod debit_tests;
