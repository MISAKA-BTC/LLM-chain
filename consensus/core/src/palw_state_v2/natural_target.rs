//! Native selected-history snapshots for natural model targets.
//! The normal fold owns all writers. Arithmetic DTOs and RPC observations do
//! not create target, model or budget authority.
use super::*;
use crate::{
    config::params::Params,
    palw_fast_final600::{FastFinalProfileV1, offer::StaticJobV1},
    palw_minimal_economics_v1::{FrozenJobEconomicsV1, derive_model_target, job_reward},
    palw_natural_target_v1::{NaturalTargetPolicyV1, NaturalTargetUpdateV1, TargetHoldReasonV1,
        TargetUpdateReasonV1, WindowMeasurementV1, retarget},
    palw_native_resource_v1::{NativeHeapV1, NativeCoverageV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest,Sha3_512};
use std::{collections::BTreeMap,io};
pub const PREFIX:&[u8]=b"NaturalTarget/v1/";
const LIVE:&[u8]=b"NaturalTarget/v1/live";
const SNAPSHOT:&[u8]=b"NaturalTarget/v1/snapshot/";
const TABLE:u8=super::qf1_terminal_court::TABLE;
const INVALID:PalwStateV2Error=PalwStateV2Error::DeltaMismatch("invalid native natural-target history");
fn invalid(s:&'static str)->io::Error {io::Error::new(io::ErrorKind::InvalidData,s)}
fn key(id:Hash64)->Vec<u8>{[SNAPSHOT,id.as_byte_slice()].concat()}
fn digest(domain:&[u8],value:&impl BorshSerialize)->Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(domain)
        .chain_update(borsh::to_vec(value).expect("bounded native target value")).finalize().into())
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize,serde::Serialize)]
pub struct NativeWinnerV1 {
    pub claim:Hash64,
    pub original_block:Hash64,
    pub registration:Hash64,
    pub offer:Hash64,
    pub target_snapshot:Hash64,
    pub accepted_clock_ms:u64,
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize,serde::Serialize)]
pub struct NativeTargetSnapshotV1 {
    pub version:u16,
    pub profile:Hash64,
    pub policy:NaturalTargetPolicyV1,
    pub lease_source:Hash64,
    pub sequence:u32,
    pub accepted:PalwBlockContextV2,
    pub opened_ms:u64,
    pub target:[u8;32],
    pub previous:Option<Hash64>,
    pub update:Option<NaturalTargetUpdateV1>,
    pub completed_winners:Vec<NativeWinnerV1>,
}
impl NativeTargetSnapshotV1 {
    pub fn id(&self)->Hash64{digest(b"MISAKA/MinimalGC2/native-target-snapshot/v1",self)}
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
struct LiveWindow {
    version:u16,
    profile:FastFinalProfileV1,
    lease_source:Hash64,
    snapshot:Hash64,
    last_clock_ms:u64,
    winners:BTreeMap<Hash64,NativeWinnerV1>,
    incomplete:bool,
    hold:Option<TargetHoldReasonV1>,
}
fn live(state:&PalwChainStateV2)->io::Result<Option<LiveWindow>> {
    state.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,LIVE.to_vec())))
        .map(|b|borsh::from_slice(b)).transpose()
}
/// A quote contains authenticated model/snapshot bindings, but no spending
/// authorization. Original owners still consent and native admission reserves
/// the exact principal and independent fee input.
#[derive(Clone,Debug)]
pub struct VerifiedJobEconomicsV1 { terms:FrozenJobEconomicsV1 }
impl VerifiedJobEconomicsV1 {
    pub fn terms(&self)->&FrozenJobEconomicsV1{&self.terms}
}
impl PalwChainStateV2 {
    pub fn natural_target_snapshot(&self,id:Hash64)->io::Result<Option<NativeTargetSnapshotV1>> {
        let Some(raw)=self.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,key(id)))) else{return Ok(None)};
        let s:NativeTargetSnapshotV1=borsh::from_slice(raw)?;
        if s.version!=1||s.id()!=id {return Err(invalid("target snapshot identity mismatch"));}
        s.policy.validate().map_err(invalid)?;
        Ok(Some(s))
    }
    pub fn natural_target_status(&self)->io::Result<Option<serde_json::Value>> {
        let Some(w)=live(self)? else{return Ok(None)};
        let s=self.natural_target_snapshot(w.snapshot)?.ok_or_else(||invalid("live target snapshot absent"))?;
        Ok(Some(serde_json::json!({"version":1,"profile":w.profile.id(),"snapshot":w.snapshot,
            "sequence":s.sequence,"windowOpenedMs":s.opened_ms,"lastClockMs":w.last_clock_ms,
            "uniqueAcceptedWinners":w.winners.len(),"historyIncomplete":w.incomplete,"hold":w.hold,
            "globalTarget":s.target,"expectedWinnerIntervalMs":crate::palw_minimal_economics_v1::EXPECTED_WIN_INTERVAL_MS})))
    }
    pub fn quote_fast_job_economics(&self,params:&Params,job:&StaticJobV1,source_anchor:Hash64,
        daa:u64,w_job_max:u128)->io::Result<VerifiedJobEconomicsV1>
    {
        let profile=params.palw_fast_final600_at(daa).ok_or_else(||invalid("inactive model-target profile"))?;
        let policy=profile.economics.ok_or_else(||invalid("missing adopted common reward policy"))?;
        policy.validate().map_err(invalid)?;
        let parent=self.last_point().ok_or_else(||invalid("economic quote lacks selected state"))?;
        if source_anchor!=parent.block||parent.daa_score>daa||job.quote.policy!=policy.reward_budget_policy {
            return Err(invalid("economic quote does not use the authenticated budget source"));
        }
        let w=live(self)?.ok_or_else(||invalid("no native natural-target snapshot"))?;
        if w.profile!=profile||w.incomplete||w.hold==Some(TargetHoldReasonV1::ObservationCapacity) {
            return Err(invalid("current native target observation is incomplete or at capacity"));
        }
        let s=self.natural_target_snapshot(w.snapshot)?.ok_or_else(||invalid("target snapshot missing"))?;
        if s.profile!=profile.id()||s.accepted.daa_score>parent.daa_score||s.accepted.blue_score>parent.blue_score {
            return Err(invalid("target snapshot is not an ancestor of the registration state"));
        }
        let model=self.verified_model_work(params,job.class_id,job.accepted_model,daa)?
            .ok_or_else(||invalid("no currently accepted model CCU generation"))?;
        let m=model.model();
        if m.artifact!=job.model_root||m.descriptor!=job.descriptor||m.tokenizer!=job.tokenizer
            || w_job_max==0||w_job_max>m.w_max||w_job_max!=self.canonical_job_maximum(job,&profile)? {
            return Err(invalid("job differs from its accepted model/maximum CCU"));
        }
        let target=derive_model_target(s.target,policy.target_cap,m.w_ref,policy.work_unit).map_err(invalid)?;
        if target.stopped.is_some(){return Err(invalid("zero target stops new trials"));}
        let terms=FrozenJobEconomicsV1 {version:1,network:profile.network,profile:profile.id(),
            model_work_profile:m.id(),model:m.model,meter:m.meter,descriptor:m.descriptor,
            target_snapshot:s.id(),budget_snapshot:policy.budget_snapshot_id(source_anchor),
            w_ref:m.w_ref,w_max:m.w_max,w_job_max,global_target:s.target,target_cap:policy.target_cap,
            model_target:target.target,work_unit:policy.work_unit,r_base:policy.base_reward_sompi,
            reserved_reward:job_reward(policy.base_reward_sompi,w_job_max,m.w_ref).map_err(invalid)?};
        terms.check_policy(&policy).map_err(invalid)?;
        m.check_economics(&terms)?;
        Ok(VerifiedJobEconomicsV1{terms})
    }
    /// Restore an accepted Job against its original immutable profile and
    /// snapshot. Current target/model generations cannot rewrite its promise.
    pub fn verify_retained_fast_job_economics(
        &self, job:&StaticJobV1, source_anchor:Hash64, accepted:PalwBlockContextV2,
        profile:&FastFinalProfileV1,
    )->io::Result<VerifiedJobEconomicsV1> {
        let terms=job.economics.ok_or_else(||invalid("accepted Job lacks its frozen economics"))?;
        let policy=profile.economics.ok_or_else(||invalid("original Job profile lacks economics"))?;
        terms.check_policy(&policy).map_err(invalid)?;
        job.validate()?;
        if source_anchor==Hash64::default()||accepted.block==Hash64::default()
            ||accepted.block==source_anchor||terms.network!=profile.network||terms.profile!=profile.id()
            ||terms.budget_snapshot!=policy.budget_snapshot_id(source_anchor) {
            return Err(invalid("Job economics differs from its original source/profile"));
        }
        let snapshot=self.natural_target_snapshot(terms.target_snapshot)?
            .ok_or_else(||invalid("accepted Job lost its original target snapshot"))?;
        if snapshot.profile!=profile.id()||Some(snapshot.policy)!=profile.retarget
            ||snapshot.target!=terms.global_target||snapshot.accepted.daa_score>accepted.daa_score
            ||snapshot.accepted.blue_score>accepted.blue_score||snapshot.accepted.block==accepted.block {
            return Err(invalid("Job target snapshot is not from its original selected history"));
        }
        let (model,_)=self.retained_model_work(job.class_id,job.accepted_model,profile)?;
        model.model().check_economics(&terms)?;
        if terms.w_job_max!=self.canonical_job_maximum(job,profile)?
            ||job.quote.policy!=policy.reward_budget_policy
            ||job.quote.limits.max_reward!=terms.reserved_reward {
            return Err(invalid("Job maximum CCU or reward reservation differs from original authority"));
        }
        Ok(VerifiedJobEconomicsV1{terms})
    }

    pub fn verify_fast_job_economics(&self,params:&Params,job:&StaticJobV1,source_anchor:Hash64,daa:u64)
        ->io::Result<VerifiedJobEconomicsV1>
    {
        let given=job.economics.ok_or_else(||invalid("native job lacks signed CCU and target terms"))?;
        let verified=self.quote_fast_job_economics(params,job,source_anchor,daa,given.w_job_max)?;
        verified.terms.check_same_trial(&given).map_err(invalid)?;
        job.validate()?;
        // This existing native quote verifies the real source/model/bond caps;
        // the reference amount alone never grants an issuance or spend right.
        let (_,ask)=job.quote.budget_ask_at(params,self,daa).map_err(|e|io::Error::new(io::ErrorKind::InvalidData,format!("native Job budget quote rejected: {e:?}")))?;
        if ask.reward_sompi!=given.reserved_reward {
            return Err(invalid("native reservation differs from maximum Job reward"));
        }
        Ok(verified)
    }
}
fn winner_source(state:&PalwChainStateV2,claim:Hash64,clock:u64)->io::Result<Option<NativeWinnerV1>>{
    let Some((terms,registration_id))=state.fast_final_cycle_terms(claim)? else{return Ok(None)};
    let row=state.fast_cycle_offer_for_terms(&terms)?.ok_or_else(||invalid("winner lost frozen job offer"))?;
    let Some(e)=row.offer.job.economics else{return Ok(None)};
    e.validate().map_err(invalid)?;
    let snapshot=state.natural_target_snapshot(e.target_snapshot)?.ok_or_else(||invalid("winner target snapshot absent"))?;
    let source=state.gc2_original_source(claim)?.ok_or_else(||invalid("winner lacks native Original source"))?;
    let original_block=source.original_block;
    if snapshot.target!=e.global_target||snapshot.profile!=terms.profile
        || source.work.registration_id!=registration_id||source.subject.original_id!=claim
        || state.qf1_original_receipt(claim).map(|r|r.0)!=Some(original_block)
        || source.work.ticket_target!=e.target33()||!e.ticket_wins(&source.subject.ticket).map_err(invalid)?
        || source.work.registration_id==Hash64::default()
        || !matches!(row.phase,super::fast_jobs::JobPhaseV1::ExecBound{close,slot,..}
            if close==source.work.execution_anchor&&slot==source.work.exec_slot) {
        return Err(invalid("native winner source/registration/target mismatch"));
    }
    Ok(Some(NativeWinnerV1{claim,original_block,registration:source.work.registration_id,
        offer:row.id(),target_snapshot:e.target_snapshot,accepted_clock_ms:clock}))
}
fn write_live(b:&mut TransitionBuilder<'_>,w:&LiveWindow)->Result<(),PalwStateV2Error>{
    b.write_kernel_row_encoded_v1(TABLE,LIVE,Some(w))
}
/// Runs before Original acceptance on the authenticated ordinary carrier clock.
pub(super) fn advance(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,elapsed:u64)->Result<(),PalwStateV2Error>{
    let mut w=if let Some(w)=live(&b.state).map_err(|_|INVALID)?{w}else{
        let leases=b.state.fast_cycle_leases().map_err(|_|INVALID)?;
        let Some(lease)=leases.iter().find(|r|r.profile.economics.is_some()&&r.profile.retarget.is_some()) else{return Ok(())};
        let profile=lease.profile;
        let policy=profile.retarget.ok_or(INVALID)?;
        profile.validate().map_err(|_|INVALID)?;
        let now=profile.origin_ms.checked_add(elapsed).ok_or(INVALID)?;
        let s=NativeTargetSnapshotV1{version:1,profile:profile.id(),policy,lease_source:lease.id(),sequence:0,
            accepted:*point,opened_ms:now,target:policy.initial_target,previous:None,update:None,completed_winners:Vec::new()};
        b.write_kernel_row_encoded_v1(TABLE,&key(s.id()),Some(&s))?;
        LiveWindow{version:1,profile,lease_source:lease.id(),snapshot:s.id(),last_clock_ms:now,
            winners:BTreeMap::new(),incomplete:false,hold:None}
    };
    let now=w.profile.origin_ms.checked_add(elapsed).ok_or(INVALID)?;
    let policy=w.profile.retarget.ok_or(INVALID)?;
    if now<w.last_clock_ms{return Err(INVALID);}
    let s=b.state.natural_target_snapshot(w.snapshot).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let duration=now.checked_sub(s.opened_ms).ok_or(INVALID)?;
    w.last_clock_ms=now;
    if duration>=policy.observation_window_ms {
        let next_sequence=s.sequence.checked_add(1).ok_or(INVALID)?;
        if next_sequence>=policy.max_retained_snapshots {
            w.hold=Some(TargetHoldReasonV1::ObservationCapacity);
            w.incomplete=true;
            return write_live(b,&w);
        }
        let measurement=if w.incomplete {
            WindowMeasurementV1::Unavailable(w.hold.unwrap_or(TargetHoldReasonV1::HistoryUnavailable))
        }else{WindowMeasurementV1::Complete{elapsed_ms:duration,winners:u32::try_from(w.winners.len()).map_err(|_|INVALID)?}};
        let mut update=retarget(&policy,s.target,measurement).map_err(|_|INVALID)?;
        // Retain the real interval and partial count even if authority was
        // unavailable. They are not treated as a complete zero-win window.
        if w.incomplete {update.elapsed_ms=duration;update.winners=u32::try_from(w.winners.len()).map_err(|_|INVALID)?;}
        let next=NativeTargetSnapshotV1{version:1,profile:w.profile.id(),policy,lease_source:w.lease_source,sequence:next_sequence,
            accepted:*point,opened_ms:now,target:update.next,previous:Some(w.snapshot),update:Some(update),
            completed_winners:w.winners.values().cloned().collect()};
        b.write_kernel_row_encoded_v1(TABLE,&key(next.id()),Some(&next))?;
        w.snapshot=next.id();w.winners.clear();w.incomplete=false;w.hold=None;
    }
    write_live(b,&w)
}
/// Runs only after the exact Original was folded in this accepting block.
pub(super) fn record_winner(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,claim:Hash64)->Result<(),PalwStateV2Error>{
    let Some((terms,_))=b.state.fast_final_cycle_terms(claim).map_err(|_|INVALID)? else{return Ok(())};
    let offer=b.state.fast_cycle_offer_for_terms(&terms).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if offer.offer.job.economics.is_none(){return Ok(());}
    let mut w=live(&b.state).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let carrier=b.extras.exec_carrier.as_ref().and_then(|r|r.as_ref().ok())
        .filter(|r|r.block()==point.block).ok_or(INVALID)?;
    let now=w.profile.origin_ms.checked_add(carrier.inclusion_window().rate_clock_ms).ok_or(INVALID)?;
    if now!=w.last_clock_ms{return Err(INVALID);}
    let Some(observation)=winner_source(&b.state,claim,now).map_err(|_|INVALID)? else{return Ok(())};
    if observation.original_block!=point.block{return Err(INVALID);}
    let policy=w.profile.retarget.ok_or(INVALID)?;
    if w.winners.contains_key(&claim){return Err(INVALID);}
    if w.winners.len()>=policy.max_winners_per_window as usize {
        w.incomplete=true;w.hold=Some(TargetHoldReasonV1::ObservationCapacity);
    }else{w.winners.insert(claim,observation);}
    write_live(b,&w)
}
pub(super) fn validate_state(state:&PalwChainStateV2)->io::Result<()> {
    let Some(w)=live(state)? else{
        if state.kernel_route.as_ref().is_some_and(|r|r.aux.keys().any(|(t,k)|*t==TABLE&&k.starts_with(PREFIX))){
            return Err(invalid("orphan target snapshot"));
        }
        return Ok(());
    };
    w.profile.validate().map_err(invalid)?;
    let policy=w.profile.retarget.ok_or_else(||invalid("missing live target policy"))?;
    let lease=state.fast_cycle_lease(w.lease_source)?.ok_or_else(||invalid("target profile lacks original native lease"))?;
    if w.version!=1||lease.profile!=w.profile||w.winners.len()>policy.max_winners_per_window as usize {
        return Err(invalid("target live state differs from its original authority or bounds"));
    }
    let route=state.kernel_route.as_ref().ok_or_else(||invalid("target route absent"))?;
    let mut snapshots=BTreeMap::new();
    for ((table,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..).take_while(|((t,k),_)|*t==TABLE&&k.starts_with(PREFIX)){
        if *table!=TABLE{return Err(invalid("invalid target table"));}
        if k.as_slice()==LIVE{continue;}
        if !k.starts_with(SNAPSHOT)||k.len()!=SNAPSHOT.len()+64{return Err(invalid("unknown target namespace key"));}
        let s:NativeTargetSnapshotV1=borsh::from_slice(raw)?;
        if key(s.id())!=*k||s.version!=1||s.profile!=w.profile.id()||s.policy!=policy||s.lease_source!=w.lease_source
            ||s.accepted.block==Hash64::default()||s.completed_winners.len()>policy.max_winners_per_window as usize
            ||snapshots.insert(s.sequence,s).is_some(){return Err(invalid("invalid or duplicate target snapshot"));}
        if snapshots.len()>policy.max_retained_snapshots as usize {return Err(invalid("target history exceeds profile capacity"));}
    }
    let mut previous:Option<&NativeTargetSnapshotV1>=None;
    for (sequence,s) in &snapshots {
        if let Some(p)=previous {
            if *sequence!=p.sequence.checked_add(1).ok_or_else(||invalid("target sequence overflow"))?
                ||s.previous!=Some(p.id())||s.opened_ms<p.opened_ms
                ||s.accepted.daa_score<p.accepted.daa_score||s.accepted.blue_score<p.accepted.blue_score {
                return Err(invalid("target snapshots do not form selected history"));
            }
            let update=s.update.ok_or_else(||invalid("target update absent"))?;
            let duration=s.opened_ms-p.opened_ms;
            let measured=match update.reason {
                TargetUpdateReasonV1::Held(reason)=>WindowMeasurementV1::Unavailable(reason),
                _=>WindowMeasurementV1::Complete{elapsed_ms:duration,winners:s.completed_winners.len() as u32},
            };
            let mut expected=retarget(&policy,p.target,measured).map_err(invalid)?;
            if matches!(update.reason,TargetUpdateReasonV1::Held(_)){
                expected.elapsed_ms=duration;expected.winners=s.completed_winners.len() as u32;
            }
            if duration<policy.observation_window_ms||update!=expected||s.target!=expected.next{
                return Err(invalid("target update does not match complete original observation"));
            }
            let mut last=None;
            for winner in &s.completed_winners {
                if last.is_some_and(|id|id>=winner.claim)||winner.accepted_clock_ms<p.opened_ms
                    ||winner.accepted_clock_ms>=s.opened_ms
                    ||winner_source(state,winner.claim,winner.accepted_clock_ms)?.as_ref()!=Some(winner) {
                    return Err(invalid("target window contains duplicate or unauthenticated winner"));
                }
                last=Some(winner.claim);
            }
        }else if *sequence!=0||s.previous.is_some()||s.update.is_some()||!s.completed_winners.is_empty()||s.target!=policy.initial_target{
            return Err(invalid("invalid initial target snapshot"));
        }
        previous=Some(s);
    }
    let current=previous.ok_or_else(||invalid("empty target history"))?;
    if current.id()!=w.snapshot||w.last_clock_ms<current.opened_ms{return Err(invalid("wrong live target snapshot"));}
    for (claim,observation) in &w.winners{
        if *claim!=observation.claim||observation.accepted_clock_ms<current.opened_ms||observation.accepted_clock_ms>w.last_clock_ms
            ||winner_source(state,*claim,observation.accepted_clock_ms)?.as_ref()!=Some(observation) {
            return Err(invalid("live target window contains unauthenticated winner"));
        }
    }
    Ok(())
}
pub(super) fn check_delta(state:&PalwChainStateV2,delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    validate_state(state).map_err(|_|INVALID)?;
    for entry in &delta.entries {
        if let PalwDeltaEntryV2::KernelRouteRow{table,key,old,new}=entry
            &&key.starts_with(PREFIX) {
            if *table!=TABLE{return Err(INVALID);}
            if key.as_slice()==LIVE {
                let next:LiveWindow=borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_|INVALID)?;
                next.profile.validate().map_err(|_|INVALID)?;
                let policy=next.profile.retarget.ok_or(INVALID)?;
                if next.version!=1||next.winners.len()>policy.max_winners_per_window as usize {
                    return Err(INVALID);
                }
                if let Some(raw)=old {
                    let prior:LiveWindow=borsh::from_slice(raw).map_err(|_|INVALID)?;
                    if next.profile!=prior.profile||next.lease_source!=prior.lease_source
                        ||next.last_clock_ms<prior.last_clock_ms {
                        return Err(INVALID);
                    }
                }
            } else if key.starts_with(SNAPSHOT) {
                if old.is_some(){return Err(INVALID);}
                let s:NativeTargetSnapshotV1=borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_|INVALID)?;
                if self::key(s.id())!=*key||s.accepted!=delta.point{return Err(INVALID);}
            } else{return Err(INVALID);}
        }
    }
    Ok(())
}
pub(crate) fn scan_row<R:io::Read>(key:&[u8],r:&mut NativeWireReaderV1<R>)->io::Result<NativeWireShapeV1>{
    if key==LIVE {LiveWindow::scan_native_wire_v1(r)}
    else if key.starts_with(SNAPSHOT)&&key.len()==SNAPSHOT.len()+64{NativeTargetSnapshotV1::scan_native_wire_v1(r)}
    else{Err(invalid("unknown natural target row"))}
}
crate::palw_native_resource_v1::native_struct!(NativeWinnerV1;claim,original_block,registration,offer,target_snapshot,accepted_clock_ms);
crate::palw_native_resource_v1::wire::wire_struct!(NativeWinnerV1;Hash64,Hash64,Hash64,Hash64,Hash64,u64);
crate::palw_native_resource_v1::native_struct!(NativeTargetSnapshotV1;version,profile,policy,lease_source,sequence,accepted,opened_ms,target,previous,update,completed_winners);
crate::palw_native_resource_v1::wire::wire_struct!(NativeTargetSnapshotV1;u16,Hash64,NaturalTargetPolicyV1,Hash64,u32,PalwBlockContextV2,u64,[u8;32],Option<Hash64>,Option<NaturalTargetUpdateV1>,Vec<NativeWinnerV1>);
crate::palw_native_resource_v1::native_struct!(LiveWindow;version,profile,lease_source,snapshot,last_clock_ms,winners,incomplete,hold);
crate::palw_native_resource_v1::wire::wire_struct!(LiveWindow;u16,FastFinalProfileV1,Hash64,Hash64,u64,BTreeMap<Hash64,NativeWinnerV1>,bool,Option<TargetHoldReasonV1>);
