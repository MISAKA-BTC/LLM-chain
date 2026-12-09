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
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
enum WindowStatusV1 { Complete, ClockUnavailable, HistoryUnavailable, ObservationCapacity }
impl WindowStatusV1 {
    fn reason(self)->Option<TargetHoldReasonV1> {
        match self {
            Self::Complete=>None,
            Self::ClockUnavailable=>Some(TargetHoldReasonV1::ClockUnavailable),
            Self::HistoryUnavailable=>Some(TargetHoldReasonV1::HistoryUnavailable),
            Self::ObservationCapacity=>Some(TargetHoldReasonV1::ObservationCapacity),
        }
    }
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
struct LiveWindow {
    version:u16,
    profile:FastFinalProfileV1,
    lease_source:Hash64,
    snapshot:Hash64,
    last_point:PalwBlockContextV2,
    last_clock_ms:u64,
    winners:BTreeMap<Hash64,NativeWinnerV1>,
    // Unit variants have fixed encoded size. Recording a capacity hold cannot
    // itself need the byte that an already-full reservation does not have.
    status:WindowStatusV1,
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
    pub fn natural_target_current_snapshot(&self)->io::Result<Option<NativeTargetSnapshotV1>> {
        let Some(w)=live(self)? else{return Ok(None)};
        self.natural_target_snapshot(w.snapshot)?.map(Some).ok_or_else(||invalid("live target snapshot absent"))
    }
    pub fn natural_target_status(&self)->io::Result<Option<serde_json::Value>> {
        let Some(w)=live(self)? else{return Ok(None)};
        let s=self.natural_target_snapshot(w.snapshot)?.ok_or_else(||invalid("live target snapshot absent"))?;
        Ok(Some(serde_json::json!({"version":1,"profile":w.profile.id(),"snapshot":w.snapshot,
            "sequence":s.sequence,"windowOpenedMs":s.opened_ms,"lastClockMs":w.last_clock_ms,
            "uniqueAcceptedWinners":w.winners.len(),"historyIncomplete":w.status.reason().is_some(),"hold":w.status.reason(),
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
        if w.profile!=profile||w.status.reason().is_some() {
            return Err(invalid("current native target observation is incomplete or at capacity"));
        }
        let s=self.natural_target_snapshot(w.snapshot)?.ok_or_else(||invalid("target snapshot missing"))?;
        if s.profile!=profile.id()||s.accepted.daa_score>parent.daa_score||s.accepted.blue_score>parent.blue_score {
            return Err(invalid("target snapshot is not an ancestor of the registration state"));
        }
        let model=self.verified_model_work(params,job.class_id,job.accepted_model,daa)?
            .ok_or_else(||invalid("no currently accepted model CCU generation"))?;
        let m=model.model();
        let exact_maximum=model.maximum_job_ccu(self,job)?;
        if m.artifact!=job.model_root||m.descriptor!=job.descriptor||m.tokenizer!=job.tokenizer
            || w_job_max==0||w_job_max!=exact_maximum||w_job_max>m.w_max {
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
        // Existing PostFinalPolicy::terms requires a positive maximum principal.
        // Preserve that native envelope: a zero maximum is an explicit quote
        // refusal, while the actual floor-rounded award may still be zero.
        if terms.reserved_reward==0 {
            return Err(invalid("native post-Final contract requires a positive maximum reward reservation"));
        }
        m.check_economics(&terms)?;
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
        let (_,ask)=job.quote.budget_ask_at(params,self,daa).map_err(|error|io::Error::new(io::ErrorKind::InvalidData,format!("native reward quote rejected: {error:?}")))?;
        if ask.reward_sompi!=given.reserved_reward {
            return Err(invalid("native reservation differs from maximum Job reward"));
        }
        Ok(verified)
    }
}
fn winner_source(state:&PalwChainStateV2,claim:Hash64)->io::Result<Option<NativeWinnerV1>>{
    let observation=state.canonical_original_observation(claim)?;
    winner_source_with_observation(state,claim,observation)
}
fn winner_source_with_observation(state:&PalwChainStateV2,claim:Hash64,
    observation:Option<super::model_ccu::CanonicalOriginalObservationV1>)->io::Result<Option<NativeWinnerV1>>{
    let Some((terms,registration))=state.fast_final_cycle_terms(claim)? else{return Ok(None)};
    let row=state.fast_cycle_offer_for_terms(&terms)?.ok_or_else(||invalid("winner lost frozen job offer"))?;
    let Some(e)=row.offer.job.economics else{return Ok(None)};
    e.validate().map_err(invalid)?;
    let observation=observation.ok_or_else(||invalid("winner lacks its immutable native CCU/clock observation"))?;
    let clock=terms.origin_ms.checked_add(observation.accepted_rate_clock_ms)
        .ok_or_else(||invalid("winner clock overflow"))?;
    let snapshot=state.natural_target_snapshot(e.target_snapshot)?.ok_or_else(||invalid("winner target snapshot absent"))?;
    let source=state.gc2_original_source(claim)?.ok_or_else(||invalid("winner lacks native Original source"))?;
    let original_block=source.original_block;
    if snapshot.target!=e.global_target||snapshot.profile!=terms.profile
        || observation.claim!=claim||observation.accepted.block!=original_block
        || observation.offer!=row.id()||observation.lease!=row.offer.lease
        || observation.target_snapshot!=e.target_snapshot
        || source.original_block!=original_block||source.subject.original_id!=claim
        || state.qf1_original_receipt(claim).map(|r|r.0)!=Some(original_block)
        || source.work.ticket_target!=e.target33()||!e.ticket_wins(&source.subject.ticket).map_err(invalid)?
        || source.work.registration_id!=registration||registration==Hash64::default()
        || !matches!(row.phase,super::fast_jobs::JobPhaseV1::ExecBound{close,slot,..}
            if close==source.work.execution_anchor&&slot==source.work.exec_slot) {
        return Err(invalid("native winner source/registration/target/clock mismatch"));
    }
    Ok(Some(NativeWinnerV1{claim,original_block,registration:source.work.registration_id,
        offer:row.id(),target_snapshot:e.target_snapshot,accepted_clock_ms:clock}))
}
fn frame_size(key:&[u8],value:Option<&[u8]>)->io::Result<u64>{
    value.map_or(Ok(0),|v|u64::try_from(1usize.checked_add(4).and_then(|n|n.checked_add(key.len()))
        .and_then(|n|n.checked_add(4)).and_then(|n|n.checked_add(v.len())).ok_or_else(||invalid("target frame overflow"))?)
        .map_err(io::Error::other))
}
fn write_owned<T:BorshSerialize>(b:&mut TransitionBuilder<'_>,lease:Hash64,k:Vec<u8>,value:&T)->Result<(),PalwStateV2Error>{
    let next=borsh::to_vec(value).map_err(|_|INVALID)?;
    let before=b.state.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,k.clone())));
    let old=frame_size(&k,before.map(Vec::as_slice)).map_err(|_|INVALID)?;
    let new=frame_size(&k,Some(&next)).map_err(|_|INVALID)?;
    let delta=i64::try_from(i128::from(new)-i128::from(old)).map_err(|_|INVALID)?;
    super::fast_cycle::charge_retained_stock(b,lease,delta)?;
    b.write_kernel_row(TABLE,k,Some(next))
}
fn write_live(b:&mut TransitionBuilder<'_>,w:&LiveWindow)->Result<(),PalwStateV2Error>{
    if let Some(old)=live(&b.state).map_err(|_|INVALID)? && old.lease_source!=w.lease_source {
        let raw=borsh::to_vec(&old).map_err(|_|INVALID)?;
        let size=i64::try_from(frame_size(LIVE,Some(&raw)).map_err(|_|INVALID)?).map_err(|_|INVALID)?;
        let next=borsh::to_vec(w).map_err(|_|INVALID)?;
        let next_size=i64::try_from(frame_size(LIVE,Some(&next)).map_err(|_|INVALID)?).map_err(|_|INVALID)?;
        super::fast_cycle::charge_retained_stock(b,old.lease_source,-size)?;
        super::fast_cycle::charge_retained_stock(b,w.lease_source,next_size)?;
        return b.write_kernel_row(TABLE,LIVE.to_vec(),Some(next));
    }
    write_owned(b,w.lease_source,LIVE.to_vec(),w)
}
pub(super) fn retained_bytes(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{
    let Some(route)=&state.kernel_route else{return Ok(0)};
    let mut sum=0u64;
    for ((_,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..).take_while(|((t,k),_)|*t==TABLE&&k.starts_with(PREFIX)) {
        let owner=if k.as_slice()==LIVE {borsh::from_slice::<LiveWindow>(raw)?.lease_source}
            else if k.starts_with(SNAPSHOT){borsh::from_slice::<NativeTargetSnapshotV1>(raw)?.lease_source}
            else{return Err(invalid("unknown target resource row"));};
        if owner==lease{sum=sum.checked_add(frame_size(k,Some(raw))?).ok_or_else(||invalid("target resource overflow"))?;}
    }
    Ok(sum)
}
/// Account the final exact frames before writing any of them. Old live rows
/// can shrink or transfer owners; immutable snapshots never change ownership.
fn can_write(state:&PalwChainStateV2,w:&LiveWindow,s:Option<&NativeTargetSnapshotV1>)->io::Result<bool>{
    let mut changes=BTreeMap::<Hash64,i128>::new();
    if let Some(old)=live(state)? {
        let raw=borsh::to_vec(&old)?;
        *changes.entry(old.lease_source).or_default()-=i128::from(frame_size(LIVE,Some(&raw))?);
    }
    let raw=borsh::to_vec(w)?;
    *changes.entry(w.lease_source).or_default()+=i128::from(frame_size(LIVE,Some(&raw))?);
    if let Some(s)=s {
        if state.fast_cycle_lease(s.lease_source)?.ok_or_else(||invalid("missing target snapshot owner"))?.closed() {
            return Ok(false);
        }
        let k=key(s.id());
        if state.kernel_route.as_ref().is_some_and(|r|r.aux.contains_key(&(TABLE,k.clone()))) {
            return Err(invalid("target snapshot is not an immutable insertion"));
        }
        let raw=borsh::to_vec(s)?;
        *changes.entry(s.lease_source).or_default()+=i128::from(frame_size(&k,Some(&raw))?);
    }
    for (owner,change) in changes {
        if change>0 && !super::fast_cycle::can_grow_retained_stock(state,owner,u64::try_from(change).map_err(io::Error::other)?)? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn funded_state(state:&PalwChainStateV2,w:&LiveWindow,s:Option<&NativeTargetSnapshotV1>)
    ->io::Result<Option<(LiveWindow,Option<NativeTargetSnapshotV1>)>>
{
    let mut owners=vec![w.lease_source];
    owners.extend(state.fast_cycle_leases()?.into_iter()
        .filter(|r|r.profile==w.profile&&r.id()!=w.lease_source).map(|r|r.id()));
    for owner in owners {
        let mut next=w.clone();next.lease_source=owner;
        let snapshot=s.map(|s|{let mut s=s.clone();s.lease_source=owner;next.snapshot=s.id();s});
        if can_write(state,&next,snapshot.as_ref())? {return Ok(Some((next,snapshot)));}
    }
    Ok(None)
}
fn commit_window(b:&mut TransitionBuilder<'_>,w:&LiveWindow,s:Option<&NativeTargetSnapshotV1>)->Result<(),PalwStateV2Error>{
    // Release the old live vector before storing the same observations in the
    // immutable closing snapshot, so the checked final stock is also the peak.
    write_live(b,w)?;
    if let Some(s)=s {write_owned(b,s.lease_source,key(s.id()),s)?;}
    Ok(())
}
/// Runs before Original acceptance on the authenticated ordinary carrier clock.
pub(super) fn advance(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,elapsed:u64)->Result<(),PalwStateV2Error>{
    let Some(mut w)=live(&b.state).map_err(|_|INVALID)? else{
        for lease in b.state.fast_cycle_leases().map_err(|_|INVALID)? {
            let profile=lease.profile;
            let (Some(_),Some(policy))=(profile.economics,profile.retarget) else{continue};
            profile.validate().map_err(|_|INVALID)?;
            let now=profile.origin_ms.checked_add(elapsed).ok_or(INVALID)?;
            let s=NativeTargetSnapshotV1{version:1,profile:profile.id(),policy,lease_source:lease.id(),sequence:0,
                accepted:*point,opened_ms:now,target:policy.initial_target,previous:None,update:None,completed_winners:Vec::new()};
            let w=LiveWindow{version:1,profile,lease_source:lease.id(),snapshot:s.id(),last_point:*point,last_clock_ms:now,
                winners:BTreeMap::new(),status:WindowStatusV1::Complete};
            if can_write(&b.state,&w,Some(&s)).map_err(|_|INVALID)? {return commit_window(b,&w,Some(&s));}
        }
        // No target authority is created without its actual resource owner.
        // Ordinary blocks continue, and quote readers report unavailable.
        return Ok(());
    };
    let now=w.profile.origin_ms.checked_add(elapsed).ok_or(INVALID)?;
    let policy=w.profile.retarget.ok_or(INVALID)?;
    if now<w.last_clock_ms||point.block==w.last_point.block||point.blue_score<=w.last_point.blue_score
        ||point.daa_score<w.last_point.daa_score{return Err(INVALID);}
    let s=b.state.natural_target_snapshot(w.snapshot).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let duration=now.checked_sub(s.opened_ms).ok_or(INVALID)?;
    let previous_clock=w.last_clock_ms;
    w.last_clock_ms=now;w.last_point=*point;
    // A held window may contain Originals at previous_clock. Its half-open
    // interval can close only after that timestamp, even after capacity returns.
    if duration>=policy.observation_window_ms && now>previous_clock {
        let next_sequence=s.sequence.checked_add(1).ok_or(INVALID)?;
        if next_sequence<policy.max_retained_snapshots {
            let measurement=match w.status.reason() {
                Some(reason)=>WindowMeasurementV1::Unavailable(reason),
                None=>WindowMeasurementV1::Complete{elapsed_ms:duration,winners:u32::try_from(w.winners.len()).map_err(|_|INVALID)?},
            };
            let mut update=retarget(&policy,s.target,measurement).map_err(|_|INVALID)?;
            if w.status.reason().is_some() {update.elapsed_ms=duration;update.winners=w.winners.len() as u32;}
            let next=NativeTargetSnapshotV1{version:1,profile:w.profile.id(),policy,lease_source:w.lease_source,sequence:next_sequence,
                accepted:*point,opened_ms:now,target:update.next,previous:Some(w.snapshot),update:Some(update),
                completed_winners:w.winners.values().cloned().collect()};
            let mut next_live=w.clone();next_live.snapshot=next.id();next_live.winners.clear();next_live.status=WindowStatusV1::Complete;
            if let Some((next_live,next))=funded_state(&b.state,&next_live,Some(&next)).map_err(|_|INVALID)? {
                return commit_window(b,&next_live,next.as_ref());
            }
        }
        // The status and coordinates have constant encoded size. A full lease
        // never turns a normal clock advance into a chain-stopping allocation.
        w.status=WindowStatusV1::ObservationCapacity;
    }
    if !can_write(&b.state,&w,None).map_err(|_|INVALID)? {return Err(INVALID);}
    write_live(b,&w)
}
/// Runs only after the same Original and its immutable CCU/clock row were folded.
pub(super) fn record_winner(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,claim:Hash64)->Result<(),PalwStateV2Error>{
    let Some(mut w)=live(&b.state).map_err(|_|INVALID)? else{
        if b.state.fast_final_contract_exists(claim).map_err(|_|INVALID)? {return Err(INVALID);}
        return Ok(());
    };
    let carrier=b.extras.exec_carrier.as_ref().and_then(|r|r.as_ref().ok())
        .filter(|r|r.block()==point.block).ok_or(INVALID)?;
    let now=w.profile.origin_ms.checked_add(carrier.inclusion_window().rate_clock_ms).ok_or(INVALID)?;
    if now!=w.last_clock_ms||w.last_point!=*point{return Err(INVALID);}
    let observation=super::model_ccu::observation_in_block(b,point,claim).map_err(|_|INVALID)?;
    let Some(observation)=winner_source_with_observation(&b.state,claim,observation).map_err(|_|INVALID)? else{return Ok(())};
    if observation.original_block!=point.block||observation.accepted_clock_ms!=now{return Err(INVALID);}
    let policy=w.profile.retarget.ok_or(INVALID)?;
    if w.winners.contains_key(&claim){return Err(INVALID);}
    if w.winners.len()<policy.max_winners_per_window as usize {
        let mut next=w.clone();next.winners.insert(claim,observation);
        if let Some((next,_))=funded_state(&b.state,&next,None).map_err(|_|INVALID)? {
            return write_live(b,&next);
        }
    }
    w.status=WindowStatusV1::ObservationCapacity;
    write_live(b,&w)
}
fn check_window_observations(state:&PalwChainStateV2,profile:&FastFinalProfileV1,
    start:u64,end:u64,winners:&BTreeMap<Hash64,NativeWinnerV1>,complete:bool)->io::Result<()>
{
    let start=start.checked_sub(profile.origin_ms).ok_or_else(||invalid("target observation precedes clock origin"))?;
    let end=end.checked_sub(profile.origin_ms).ok_or_else(||invalid("target observation precedes clock origin"))?;
    let cap=profile.retarget.ok_or_else(||invalid("missing target policy"))?.max_winners_per_window;
    let (observations,more)=state.canonical_originals_between(start,end,cap)?;
    if complete && (more||observations.len()!=winners.len()) {
        return Err(invalid("complete target window omitted accepted Original observations"));
    }
    if complete {
        for observation in observations {
            let actual=winner_source(state,observation.claim)?
                .ok_or_else(||invalid("target observation has no eligible native Original"))?;
            if winners.get(&actual.claim)!=Some(&actual) {
                return Err(invalid("target observation/window indexes disagree"));
            }
        }
    }
    Ok(())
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
    let cursor=route.aux.get(&(TABLE,super::exec_carrier::CURSOR.to_vec()))
        .ok_or_else(||invalid("target observation lost native carrier clock"))?;
    let elapsed=super::exec_carrier::cursor_clock_for_block(cursor,w.last_point.block)?
        .ok_or_else(||invalid("target live point differs from the latest native cursor"))?;
    let tip=state.last_point().ok_or_else(||invalid("target observation lacks selected point"))?;
    if w.last_clock_ms!=w.profile.origin_ms.checked_add(elapsed).ok_or_else(||invalid("target live clock overflow"))?
        ||w.last_point.block==Hash64::default()||w.last_point.blue_score>tip.blue_score||w.last_point.daa_score>tip.daa_score
        ||w.last_point.blue_score==tip.blue_score&&w.last_point!=*tip {
        return Err(invalid("target live clock is not the authenticated selected clock"));
    }
    let mut snapshots=BTreeMap::new();
    for ((table,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..).take_while(|((t,k),_)|*t==TABLE&&k.starts_with(PREFIX)){
        if *table!=TABLE{return Err(invalid("invalid target table"));}
        if k.as_slice()==LIVE{continue;}
        if !k.starts_with(SNAPSHOT)||k.len()!=SNAPSHOT.len()+64{return Err(invalid("unknown target namespace key"));}
        let s:NativeTargetSnapshotV1=borsh::from_slice(raw)?;
        if key(s.id())!=*k||s.version!=1||s.profile!=w.profile.id()||s.policy!=policy
            ||s.accepted.block==Hash64::default()||s.completed_winners.len()>policy.max_winners_per_window as usize
            ||s.accepted.blue_score>w.last_point.blue_score||s.accepted.daa_score>w.last_point.daa_score
            ||s.opened_ms>w.last_clock_ms
            ||s.accepted.blue_score==w.last_point.blue_score&&(s.accepted!=w.last_point||s.opened_ms!=w.last_clock_ms)
            ||snapshots.insert(s.sequence,s).is_some(){return Err(invalid("invalid or duplicate target snapshot"));}
        if snapshots.len()>policy.max_retained_snapshots as usize {return Err(invalid("target history exceeds profile capacity"));}
    }
    let mut previous:Option<&NativeTargetSnapshotV1>=None;
    let mut all_claims=std::collections::BTreeSet::new();
    let mut all_blocks=std::collections::BTreeSet::new();
    for (sequence,s) in &snapshots {
        let owner=state.fast_cycle_lease(s.lease_source)?.ok_or_else(||invalid("target snapshot lost native resource owner"))?;
        if owner.profile!=w.profile||s.opened_ms<owner.accepted_clock_ms||s.accepted.daa_score<owner.accepted_daa
            ||!all_blocks.insert(s.accepted.block) {return Err(invalid("target snapshot resource or accepting point mismatch"));}
        if let Some(p)=previous {
            if *sequence!=p.sequence.checked_add(1).ok_or_else(||invalid("target sequence overflow"))?
                ||s.previous!=Some(p.id())||s.opened_ms<=p.opened_ms
                ||s.accepted.daa_score<p.accepted.daa_score||s.accepted.blue_score<=p.accepted.blue_score {
                return Err(invalid("target snapshots do not form selected history"));
            }
            let update=s.update.ok_or_else(||invalid("target update absent"))?;
            let duration=s.opened_ms-p.opened_ms;
            let incomplete=matches!(update.reason,TargetUpdateReasonV1::Held(TargetHoldReasonV1::ClockUnavailable
                |TargetHoldReasonV1::HistoryUnavailable|TargetHoldReasonV1::ObservationCapacity));
            if matches!(update.reason,TargetUpdateReasonV1::Held(TargetHoldReasonV1::WindowIncomplete)) {
                return Err(invalid("unfinished target window was committed as closed"));
            }
            let measured=if incomplete {
                let TargetUpdateReasonV1::Held(reason)=update.reason else{unreachable!()};
                WindowMeasurementV1::Unavailable(reason)
            }else{WindowMeasurementV1::Complete{elapsed_ms:duration,winners:s.completed_winners.len() as u32}};
            let mut expected=retarget(&policy,p.target,measured).map_err(invalid)?;
            if incomplete {expected.elapsed_ms=duration;expected.winners=s.completed_winners.len() as u32;}
            if duration<policy.observation_window_ms||update!=expected||s.target!=expected.next{
                return Err(invalid("target update does not match complete original observation"));
            }
            let mut last=None;
            let mut observed=BTreeMap::new();
            for winner in &s.completed_winners {
                if last.is_some_and(|id|id>=winner.claim)||!all_claims.insert(winner.claim)
                    ||winner.accepted_clock_ms<p.opened_ms||winner.accepted_clock_ms>=s.opened_ms
                    ||winner_source(state,winner.claim)?.as_ref()!=Some(winner) {
                    return Err(invalid("target window contains duplicate or unauthenticated winner"));
                }
                last=Some(winner.claim);observed.insert(winner.claim,winner.clone());
            }
            check_window_observations(state,&w.profile,p.opened_ms,s.opened_ms,&observed,!incomplete)?;
        }else if *sequence!=0||s.previous.is_some()||s.update.is_some()||!s.completed_winners.is_empty()||s.target!=policy.initial_target{
            return Err(invalid("invalid initial target snapshot"));
        }
        previous=Some(s);
    }
    let current=previous.ok_or_else(||invalid("empty target history"))?;
    if current.id()!=w.snapshot||w.last_clock_ms<current.opened_ms{return Err(invalid("wrong live target snapshot"));}
    for (claim,observation) in &w.winners{
        if *claim!=observation.claim||!all_claims.insert(*claim)||observation.accepted_clock_ms<current.opened_ms
            ||observation.accepted_clock_ms>w.last_clock_ms||winner_source(state,*claim)?.as_ref()!=Some(observation) {
            return Err(invalid("live target window contains unauthenticated or repeated winner"));
        }
    }
    check_window_observations(state,&w.profile,current.opened_ms,
        w.last_clock_ms.checked_add(1).ok_or_else(||invalid("target observation endpoint overflow"))?,
        &w.winners,w.status.reason().is_none())?;
    Ok(())
}
/// Structural replay checks bind every insertion to the same native cursor and
/// delta point. Header validation and the existing authenticated pruning/root
/// import gate are still required; self-consistent rows are not header proofs.
pub(super) fn check_delta(state:&PalwChainStateV2,delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    validate_state(state).map_err(|_|INVALID)?;
    let mut live_changes=Vec::new();
    let mut snapshots=Vec::new();
    for entry in &delta.entries {
        if let PalwDeltaEntryV2::KernelRouteRow{table,key,old,new}=entry &&key.starts_with(PREFIX) {
            if *table!=TABLE{return Err(INVALID);}
            if key.as_slice()==LIVE {
                let before:Option<LiveWindow>=old.as_ref().map(|raw|borsh::from_slice(raw)).transpose().map_err(|_|INVALID)?;
                let after:LiveWindow=borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_|INVALID)?;
                live_changes.push((before,after));
            }else if key.starts_with(SNAPSHOT)&&key.len()==SNAPSHOT.len()+64 {
                if old.is_some(){return Err(INVALID);}
                let s:NativeTargetSnapshotV1=borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_|INVALID)?;
                if self::key(s.id())!=*key||s.accepted!=delta.point{return Err(INVALID);}
                snapshots.push(s);
            }else{return Err(INVALID);}
        }
    }
    if live_changes.is_empty() {return if snapshots.is_empty(){Ok(())}else{Err(INVALID)};}
    if snapshots.len()>1 {return Err(INVALID);}
    let clock=delta.entries.iter().rev().find_map(|entry|match entry {
        PalwDeltaEntryV2::KernelRouteRow{table,key,new,..} if *table==TABLE&&key.as_slice()==super::exec_carrier::CURSOR
            =>Some(new.as_deref()),
        _=>None,
    }).flatten().ok_or(INVALID)?;
    let elapsed=super::exec_carrier::cursor_clock_for_block(clock,delta.point.block).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let first=live_changes.first().ok_or(INVALID)?;
    let final_live=&live_changes.last().ok_or(INVALID)?.1;
    for (before,after) in &live_changes {
        if after.last_point!=delta.point||after.version!=1
            ||after.last_clock_ms!=after.profile.origin_ms.checked_add(elapsed).ok_or(INVALID)?
            ||before.as_ref().is_some_and(|before| before.profile!=after.profile
                ||before.last_clock_ms>after.last_clock_ms||before.last_point.blue_score>after.last_point.blue_score) {
            return Err(INVALID);
        }
    }
    if let Some(snapshot)=snapshots.first() {
        if snapshot.id()!=final_live.snapshot||snapshot.opened_ms!=final_live.last_clock_ms
            ||snapshot.profile!=final_live.profile.id() {return Err(INVALID);}
        if let Some(before)=&first.0 {
            let previous=state.natural_target_snapshot(before.snapshot).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if snapshot.previous!=Some(before.snapshot)||snapshot.sequence!=previous.sequence.checked_add(1).ok_or(INVALID)?
                ||snapshot.completed_winners!=before.winners.values().cloned().collect::<Vec<_>>()
                ||snapshot.accepted.blue_score<=previous.accepted.blue_score {
                return Err(INVALID);
            }
        }else if snapshot.sequence!=0||snapshot.previous.is_some()||!snapshot.completed_winners.is_empty(){return Err(INVALID);}
    }else{
        let before=first.0.as_ref().ok_or(INVALID)?;
        if final_live.snapshot!=before.snapshot||before.winners.iter().any(|(id,v)|final_live.winners.get(id)!=Some(v)){
            return Err(INVALID);
        }
    }
    let mut added=0;
    for (claim,winner) in &final_live.winners {
        let retained=snapshots.is_empty()&&first.0.as_ref().and_then(|w|w.winners.get(claim))==Some(winner);
        if !retained {
            added+=1;
            if winner.original_block!=delta.point.block||winner.accepted_clock_ms!=final_live.last_clock_ms{return Err(INVALID);}
        }
    }
    if added>1{return Err(INVALID);}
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
crate::palw_native_resource_v1::native_enum!(WindowStatusV1;Complete,ClockUnavailable,HistoryUnavailable,ObservationCapacity);
impl NativeWireScanV1 for WindowStatusV1 {
    fn scan_native_wire_v1<R:io::Read>(r:&mut NativeWireReaderV1<R>)->io::Result<NativeWireShapeV1>{
        r.step()?;
        if r.byte()?>3{return Err(invalid("invalid target window status"));}
        Ok(NativeWireShapeV1::default())
    }
}
crate::palw_native_resource_v1::native_struct!(LiveWindow;version,profile,lease_source,snapshot,last_point,last_clock_ms,winners,status);
crate::palw_native_resource_v1::wire::wire_struct!(LiveWindow;u16,FastFinalProfileV1,Hash64,Hash64,PalwBlockContextV2,u64,BTreeMap<Hash64,NativeWinnerV1>,WindowStatusV1);
