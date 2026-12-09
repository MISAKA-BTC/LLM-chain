//! Immutable native operator identities. Two real signatures prove the
//! declaration; selected roles still require their separate funded enrollment.
use super::{PalwBlockContextV2,PalwChainStateV2,PalwStateDeltaV2,PalwDeltaEntryV2,PalwStateV2Error,TransitionBuilder};
use crate::{
    Hash64, api::ConsensusApi, config::params::Params,
    palw_minimal_operator_v1::{OperatorDeclarationV1,OperatorEnrollmentPolicyV1,SignedOperatorDeclarationV1,VERSION,SIGNATURE_BYTES},
    palw_native_resource_v1::{NativeWireReaderV1,NativeWireScanV1,NativeWireShapeV1},
};
use borsh::{BorshDeserialize,BorshSerialize};
use std::io;
pub const PREFIX:&[u8]=b"MinimalOperator/v1/";
const ROW:&[u8]=b"MinimalOperator/v1/declaration/";
const SCOPE:&[u8]=b"MinimalOperator/v1/scope/";
const LEASE:&[u8]=b"MinimalOperator/v1/lease/";
const TABLE:u8=super::qf1_terminal_court::TABLE;
const INVALID:PalwStateV2Error=PalwStateV2Error::DeltaMismatch("native operator declaration differs");
fn invalid(s:&'static str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn key(prefix:&[u8],id:Hash64)->Vec<u8>{[prefix,id.as_byte_slice()].concat()}
fn scope_prefix(lease:Hash64,model:Hash64,admission:Hash64)->Vec<u8>{
    [SCOPE,lease.as_byte_slice(),model.as_byte_slice(),admission.as_byte_slice()].concat()
}
fn indexes(d:&OperatorDeclarationV1)->[Vec<u8>;2]{
    [[scope_prefix(d.lease,d.model,d.model_admission).as_slice(),d.id().as_byte_slice()].concat(),
     [LEASE,d.lease.as_byte_slice(),d.id().as_byte_slice()].concat()]
}

#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct AcceptedOperatorDeclarationV1 {
    pub declaration:OperatorDeclarationV1,
    pub owner_key:[u8;2592],
    pub owner_signature:[u8;SIGNATURE_BYTES],
    pub operational_signature:[u8;SIGNATURE_BYTES],
    pub policy:OperatorEnrollmentPolicyV1,
    pub accepted:PalwBlockContextV2,
    pub accepted_rate_clock_ms:u64,
    pub parent:Hash64,
}
impl AcceptedOperatorDeclarationV1 {
    pub fn id(&self)->Hash64{self.declaration.id()}
    fn verify(&self)->io::Result<()>{
        self.policy.validate().map_err(invalid)?;
        SignedOperatorDeclarationV1 { declaration:self.declaration.clone(),owner_signature:self.owner_signature,
            operational_signature:self.operational_signature }.verify(&self.owner_key)?;
        if self.accepted.block==Hash64::default() || self.parent==Hash64::default()
            || self.accepted.block==self.parent
            || self.accepted.daa_score<self.declaration.from_daa || self.accepted.daa_score>=self.declaration.until_daa {
            return Err(invalid("operator declaration accepted point differs"));
        }
        Ok(())
    }
}

/// No public constructor or decoder mints native identity authority.
#[derive(Clone,Debug)]
pub struct VerifiedOperatorDeclarationV1 { receipt:AcceptedOperatorDeclarationV1 }
impl VerifiedOperatorDeclarationV1 {
    pub fn receipt(&self)->&AcceptedOperatorDeclarationV1{&self.receipt}
}
#[derive(Clone,Debug)]
pub struct VerifiedOperatorAdmissionV1 { receipt:AcceptedOperatorDeclarationV1 }
impl VerifiedOperatorAdmissionV1 {
    pub fn receipt(&self)->&AcceptedOperatorDeclarationV1{&self.receipt}
}
fn read(state:&PalwChainStateV2,id:Hash64)->io::Result<Option<AcceptedOperatorDeclarationV1>>{
    state.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,key(ROW,id))))
        .map(|raw|borsh::from_slice(raw)).transpose()
}
fn check_links(state:&PalwChainStateV2,row:&AcceptedOperatorDeclarationV1,tip:&PalwBlockContextV2,elapsed:u64)->io::Result<()>{
    row.verify()?;
    let d=&row.declaration;
    let lease=state.fast_cycle_lease(d.lease)?.ok_or_else(||invalid("operator identity lost accepted lease"))?;
    let profile=&lease.profile;
    let review=profile.review.ok_or_else(||invalid("operator identity lacks adopted review"))?;
    let policy=profile.operators.ok_or_else(||invalid("operator identity lacks adopted declaration policy"))?;
    let at=profile.origin_ms.checked_add(row.accepted_rate_clock_ms).ok_or_else(||invalid("operator acceptance clock overflow"))?;
    let vote=state.common_admission_decision(d.model_admission).ok_or_else(||invalid("operator identity lost model decision"))?;
    let bond=state.bond(&d.bond).ok_or_else(||invalid("operator identity lost native Bond owner record"))?;
    let route=state.kernel_route.as_ref().ok_or_else(||invalid("operator identity lacks native route"))?;
    if profile.id()!=d.profile || profile.network!=d.network || policy!=row.policy
        || review.id()!=d.review_policy || review.operator_boundary_policy!=policy.id()
        || !vote.yes || vote.proposal.model!=d.model || vote.proposal.generation!=d.generation
        || bond.pubkey.as_slice()!=row.owner_key || bond.operator_id!=d.bond_owner
        || row.accepted.blue_score>tip.blue_score || row.accepted.daa_score>tip.daa_score
        || row.accepted_rate_clock_ms>elapsed
        || (row.accepted.block==tip.block && (row.accepted!=*tip || row.accepted_rate_clock_ms!=elapsed))
        || lease.accepted_daa>row.accepted.daa_score || lease.accepted_clock_ms>at
        || at<d.from_ms || at>=d.until_ms {
        return Err(invalid("operator identity differs from accepted native source"));
    }
    for k in indexes(d) {
        if route.aux.get(&(TABLE,k)).map(|raw|borsh::from_slice::<Hash64>(raw)).transpose()?!=Some(d.id()){
            return Err(invalid("operator declaration lost exact scope index"));
        }
    }
    Ok(())
}
fn check_historical(state:&PalwChainStateV2,row:&AcceptedOperatorDeclarationV1)->io::Result<()>{
    let tip=state.last_point().ok_or_else(||invalid("operator identity lacks selected tip"))?;
    let elapsed=state.selected_rate_clock_ms()?.ok_or_else(||invalid("operator identity lacks selected clock"))?;
    check_links(state,row,tip,elapsed)
}

impl PalwChainStateV2 {
    /// Immutable past identity, including after the declaration expires.
    /// This never asserts that collateral is still available for a new duty.
    pub fn accepted_operator_declaration(&self,id:Hash64)->io::Result<Option<VerifiedOperatorDeclarationV1>>{
        read(self,id)?.map(|receipt|{
            if receipt.id()!=id{return Err(invalid("operator declaration key differs"));}
            check_historical(self,&receipt)?;
            Ok(VerifiedOperatorDeclarationV1{receipt})
        }).transpose()
    }
    /// Completeness is explicit: true means more than max matching declarations.
    /// The caller must reject an incomplete selection instead of using a subset.
    pub fn operator_declarations(&self,lease:Hash64,model:Hash64,admission:Hash64,max:u32)
        ->io::Result<(Vec<VerifiedOperatorDeclarationV1>,bool)>{
        if max==0{return Err(invalid("zero operator enumeration bound"));}
        let Some(route)=&self.kernel_route else{return Ok((Vec::new(),false))};
        let p=scope_prefix(lease,model,admission);
        let mut result=Vec::new();
        for ((table,k),raw) in route.aux.range((TABLE,p.clone())..) {
            if *table!=TABLE || !k.starts_with(&p){break;}
            let id=Hash64::from_bytes(k[p.len()..].try_into().map_err(|_|invalid("operator scope key length"))?);
            if borsh::from_slice::<Hash64>(raw)?!=id{return Err(invalid("operator scope index differs"));}
            let row=self.accepted_operator_declaration(id)?.ok_or_else(||invalid("orphan operator scope index"))?;
            if row.receipt.declaration.lease!=lease || row.receipt.declaration.model!=model || row.receipt.declaration.model_admission!=admission {
                return Err(invalid("operator scope membership differs"));
            }
            if result.len()>=max as usize{return Ok((result,true));}
            result.push(row);
        }
        Ok((result,false))
    }
    /// Rechecks current live Bond and exact independent signed clock horizons.
    /// The claim-specific role reservation remains the review owner's action.
    pub fn eligible_operator_declaration(&self,id:Hash64,role:u8,model:Hash64,model_admission:Hash64,lease:Hash64,
        at:&PalwBlockContextV2,absolute_ms:u64,deadline_daa:u64,deadline_ms:u64)
        ->io::Result<Option<VerifiedOperatorDeclarationV1>>{
        let Some(v)=self.accepted_operator_declaration(id)? else{return Ok(None)};
        let d=&v.receipt.declaration;
        let Some(bond)=self.bond(&d.bond) else{return Ok(None)};
        let tip=self.last_point().ok_or_else(||invalid("operator eligibility lacks selected tip"))?;
        if d.model!=model || d.model_admission!=model_admission || d.lease!=lease
            || at.blue_score<tip.blue_score || at.daa_score<tip.daa_score
            || v.receipt.accepted.blue_score>=at.blue_score
            || !d.covers(role,at.daa_score,absolute_ms,deadline_daa,deadline_ms)
            || !super::palw_bond_may_take_work_v2(bond,0)
            || !bond.capable_classes.contains(&model)
            || !self.common_model_mining_authorized(model,at.daa_score)
            || self.effective_admission_receipt_at_cut(model,at.daa_score,None)
                .is_none_or(|(accepted,vote)|accepted!=model_admission || !vote.yes) {
            return Ok(None);
        }
        Ok(Some(v))
    }
}
fn lease_rows(state:&PalwChainStateV2,lease:Hash64)->io::Result<Vec<AcceptedOperatorDeclarationV1>>{
    let Some(route)=&state.kernel_route else{return Ok(Vec::new())};
    let p=key(LEASE,lease);
    let mut rows=Vec::new();
    for ((table,k),raw) in route.aux.range((TABLE,p.clone())..) {
        if *table!=TABLE || !k.starts_with(&p){break;}
        let id=Hash64::from_bytes(k[p.len()..].try_into().map_err(|_|invalid("operator lease index length"))?);
        if borsh::from_slice::<Hash64>(raw)?!=id{return Err(invalid("operator lease index differs"));}
        let r=read(state,id)?.ok_or_else(||invalid("operator lease index is orphaned"))?;
        if r.id()!=id || r.declaration.lease!=lease{return Err(invalid("operator lease owner differs"));}
        rows.push(r);
    }
    Ok(rows)
}
fn check_new_scope(state:&PalwChainStateV2,row:&AcceptedOperatorDeclarationV1)->io::Result<()>{
    let d=&row.declaration;
    let rows=lease_rows(state,d.lease)?;
    if rows.len()>=row.policy.max_declarations_per_lease as usize{return Err(invalid("operator declaration capacity exhausted"));}
    for old in rows {
        let o=&old.declaration;
        // One immutable identity per operator/model generation prevents a
        // duplicate declaration from becoming an extra draw candidate.
        if o.model==d.model && o.model_admission==d.model_admission && (o.operator==d.operator || o.bond==d.bond) {
            return Err(invalid("operator scope is already declared"));
        }
        if (o.operator==d.operator || o.bond_owner==d.bond_owner) && o.control_group!=d.control_group {
            return Err(invalid("operator or Bond owner contradicts its control group in this lease"));
        }
    }
    Ok(())
}
pub fn verify_admission(params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,
    point:PalwBlockContextV2,payload:&[u8],mut unspent:impl FnMut(&crate::tx::TransactionOutpoint)->Option<u64>)
    ->io::Result<VerifiedOperatorAdmissionV1>{
    let signed=SignedOperatorDeclarationV1::decode(payload)?;
    let d=&signed.declaration;
    let profile=params.palw_fast_final600_at(point.daa_score).ok_or_else(||invalid("inactive operator profile"))?;
    let policy=profile.operators.ok_or_else(||invalid("operator enrollment policy is absent"))?;
    let review=profile.review.ok_or_else(||invalid("operator review policy is absent"))?;
    let parent=state.last_point().ok_or_else(||invalid("operator admission lacks selected parent"))?;
    let lease=state.fast_cycle_lease(d.lease)?.ok_or_else(||invalid("operator admission lacks native lease"))?;
    let at=super::fast_jobs::inclusion_clock(params,native,state,&profile)?.0;
    let bond=state.bond(&d.bond).ok_or_else(||invalid("operator admission lacks actual Bond"))?;
    let owner_key:[u8;2592]=bond.pubkey.as_slice().try_into().map_err(|_|invalid("Bond key is not MLDSA87"))?;
    signed.verify(&owner_key)?;
    if d.network!=profile.network || d.profile!=profile.id() || d.review_policy!=review.id()
        || review.operator_boundary_policy!=policy.id() || lease.profile!=profile || lease.closed()
        || !d.covers(d.roles,point.daa_score,at,point.daa_score.checked_add(1).ok_or_else(||invalid("operator DAA overflow"))?,
            at.checked_add(1).ok_or_else(||invalid("operator clock overflow"))?)
        || d.from_daa<lease.accepted_daa || d.until_daa>lease.lease.original_evidence_until_exclusive_daa
        || d.from_ms<lease.accepted_clock_ms || d.until_ms>lease.lease.coverage_until_ms
        || !super::palw_bond_may_take_work_v2(bond,params.min_collateral_sompi())
        || !bond.capable_classes.contains(&d.model)
        || bond.operator_id!=d.bond_owner
        || !unspent(&d.bond.0).is_some_and(|amount|amount>=bond.collateral)
        || point.block==Hash64::default() || point.block==parent.block
        || point.blue_score<=parent.blue_score || point.daa_score<parent.daa_score
        || !state.common_model_mining_authorized(d.model,point.daa_score) {
        return Err(invalid("operator admission scope, role or real collateral differs"));
    }
    let (accepted,vote)=state.effective_admission_receipt_at_cut(d.model,point.daa_score,None)
        .ok_or_else(||invalid("operator admission lacks eligible model decision"))?;
    if accepted!=d.model_admission || !vote.yes || vote.proposal.generation!=d.generation {
        return Err(invalid("operator admission model generation differs"));
    }
    let lease_id=d.lease;
    let receipt=AcceptedOperatorDeclarationV1{declaration:signed.declaration,owner_key,
        owner_signature:signed.owner_signature,operational_signature:signed.operational_signature,
        policy,accepted:point,accepted_rate_clock_ms:at.checked_sub(profile.origin_ms)
            .ok_or_else(||invalid("operator clock precedes origin"))?,parent:parent.block};
    receipt.verify()?;
    check_new_scope(state,&receipt)?;
    let growth=row_size(&receipt)?;
    let old=retained_bytes(state,lease_id)?;
    if old.checked_add(growth).is_none_or(|n|n>policy.max_retained_bytes_per_lease)
        || !super::fast_cycle::can_grow_retained_stock(state,lease_id,growth)? {
        return Err(invalid("operator declaration exceeds owned retained capacity"));
    }
    Ok(VerifiedOperatorAdmissionV1{receipt})
}
fn frame(k:&[u8],raw_len:usize)->io::Result<u64>{
    (k.len() as u64).checked_add(raw_len as u64).and_then(|n|n.checked_add(9)).ok_or_else(||invalid("operator stock overflow"))
}
fn row_size(row:&AcceptedOperatorDeclarationV1)->io::Result<u64>{
    let raw=borsh::object_length(row)?;
    indexes(&row.declaration).iter().try_fold(frame(&key(ROW,row.id()),raw)?,|n,k|
        n.checked_add(frame(k,64)?).ok_or_else(||invalid("operator stock overflow")))
}
pub(super) fn bind(builder:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,v:&VerifiedOperatorAdmissionV1)
    ->Result<(),PalwStateV2Error>{
    let row=&v.receipt;
    let d=&row.declaration;
    let carrier=builder.extras.exec_carrier.as_ref().and_then(|r|r.as_ref().ok()).ok_or(INVALID)?;
    if row.accepted!=*point || carrier.block()!=point.block
        || carrier.inclusion_window().rate_clock_ms!=row.accepted_rate_clock_ms
        || builder.state.last_point().is_none_or(|p|p.block!=row.parent)
        || read(&builder.state,row.id()).map_err(|_|INVALID)?.is_some(){
        return Err(INVALID);
    }
    check_new_scope(&builder.state,row).map_err(|_|INVALID)?;
    let bond=builder.state.bond(&d.bond).ok_or(INVALID)?;
    if bond.pubkey.as_slice()!=row.owner_key || bond.operator_id!=d.bond_owner
        || !super::palw_bond_may_take_work_v2(bond,builder.params.min_collateral_sompi)
        || !bond.capable_classes.contains(&d.model){return Err(INVALID);}
    let growth=row_size(row).map_err(|_|INVALID)?;
    if retained_bytes(&builder.state,d.lease).map_err(|_|INVALID)?.checked_add(growth)
        .is_none_or(|n|n>row.policy.max_retained_bytes_per_lease){return Err(INVALID);}
    let start=builder.entries.len();
    builder.write_kernel_row_encoded_v1(TABLE,&key(ROW,row.id()),Some(row))?;
    for k in indexes(d){builder.write_kernel_row_encoded_v1(TABLE,&k,Some(&row.id()))?;}
    super::fast_cycle::charge_retained_rows(builder,d.lease,start)
}
pub(super) fn retained_bytes(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{
    lease_rows(state,lease)?.iter().try_fold(0u64,|n,row|n.checked_add(row_size(row)?).ok_or_else(||invalid("operator stock overflow")))
}

pub(super) fn check_delta(delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    let added=|wanted:&[u8]|delta.entries.iter().find_map(|e|match e{
        PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,old:None,new:Some(raw)} if key==wanted=>Some(raw.as_slice()),_=>None});
    for entry in &delta.entries{
        let PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:k,old,new}=entry else{continue};
        if !k.starts_with(PREFIX){continue;}
        if old.is_some(){return Err(INVALID);}
        let raw=new.as_ref().ok_or(INVALID)?;
        if let Some(id)=k.strip_prefix(ROW){
            let row:AcceptedOperatorDeclarationV1=borsh::from_slice(raw).map_err(|_|INVALID)?;
            row.verify().map_err(|_|INVALID)?;
            if id!=row.id().as_byte_slice() || row.accepted!=delta.point{return Err(INVALID);}
            for index in indexes(&row.declaration){
                if borsh::from_slice::<Hash64>(added(&index).ok_or(INVALID)?).map_err(|_|INVALID)?!=row.id(){return Err(INVALID);}
            }
            let cursor=delta.entries.iter().find_map(|e|match e{
                PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,new:Some(raw),..} if key.as_slice()==super::exec_carrier::CURSOR=>Some(raw.as_slice()),_=>None}).ok_or(INVALID)?;
            if super::exec_carrier::cursor_clock_for_block(cursor,delta.point.block).map_err(|_|INVALID)?
                !=Some(row.accepted_rate_clock_ms){return Err(INVALID);}
        }else if k.starts_with(SCOPE)||k.starts_with(LEASE){
            let id:Hash64=borsh::from_slice(raw).map_err(|_|INVALID)?;
            let row:AcceptedOperatorDeclarationV1=borsh::from_slice(added(&key(ROW,id)).ok_or(INVALID)?).map_err(|_|INVALID)?;
            if !indexes(&row.declaration).contains(k){return Err(INVALID);}
        }else{return Err(INVALID);}
    }
    Ok(())
}
pub(super) fn finish_delta(state:&PalwChainStateV2,delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    if delta.entries.iter().any(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,..} if key.starts_with(PREFIX))){
        validate_restored_state(state)?;
    }
    Ok(())
}
pub(super) fn validate_restored_state(state:&PalwChainStateV2)->Result<(),PalwStateV2Error>{
    let Some(route)=&state.kernel_route else{return Ok(())};
    for ((table,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..){
        if *table!=TABLE || !k.starts_with(PREFIX){break;}
        if let Some(s)=k.strip_prefix(ROW){
            let id=Hash64::from_bytes(s.try_into().map_err(|_|INVALID)?);
            let row=state.accepted_operator_declaration(id).map_err(|_|INVALID)?.ok_or(INVALID)?;
            let rows=lease_rows(state,row.receipt.declaration.lease).map_err(|_|INVALID)?;
            if rows.len()>row.receipt.policy.max_declarations_per_lease as usize
                || retained_bytes(state,row.receipt.declaration.lease).map_err(|_|INVALID)?
                    >row.receipt.policy.max_retained_bytes_per_lease {return Err(INVALID);}
            for other in &rows {
                if other.id()==id{continue;}
                let a=&row.receipt.declaration;let b=&other.declaration;
                if a.model==b.model && a.model_admission==b.model_admission && (a.operator==b.operator||a.bond==b.bond)
                    || (a.operator==b.operator||a.bond_owner==b.bond_owner)&&a.control_group!=b.control_group{return Err(INVALID);}
            }
        }else if k.starts_with(SCOPE)||k.starts_with(LEASE){
            let id:Hash64=borsh::from_slice(raw).map_err(|_|INVALID)?;
            let row=read(state,id).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if !indexes(&row.declaration).contains(k){return Err(INVALID);}
        }else{return Err(INVALID);}
    }
    Ok(())
}
pub(super) fn scan<R:io::Read>(k:&[u8],r:&mut NativeWireReaderV1<R>)->Option<io::Result<NativeWireShapeV1>>{
    if !k.starts_with(PREFIX){return None;}
    Some(if k.starts_with(ROW)&&k.len()==ROW.len()+64 {
        AcceptedOperatorDeclarationV1::scan_native_wire_v1(r)
    }else if k.starts_with(SCOPE)&&k.len()==SCOPE.len()+4*64 || k.starts_with(LEASE)&&k.len()==LEASE.len()+2*64 {
        Hash64::scan_native_wire_v1(r)
    }else{Err(invalid("unknown native operator declaration row"))})
}
crate::palw_native_resource_v1::native_struct!(AcceptedOperatorDeclarationV1;declaration,owner_key,owner_signature,operational_signature,policy,accepted,accepted_rate_clock_ms,parent);
crate::palw_native_resource_v1::wire::wire_struct!(AcceptedOperatorDeclarationV1;OperatorDeclarationV1,[u8;2592],[u8;SIGNATURE_BYTES],[u8;SIGNATURE_BYTES],OperatorEnrollmentPolicyV1,PalwBlockContextV2,u64,Hash64);
crate::palw_native_resource_v1::native_struct!(VerifiedOperatorAdmissionV1;receipt);
crate::palw_native_resource_v1::native_struct!(VerifiedOperatorDeclarationV1;receipt);
#[cfg(test)]mod tests;
