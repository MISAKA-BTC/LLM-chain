//! Native independent G14/Gate-C enrollment, assignments and accepted results.
//! All new authority is tied to an actual naturally winning Original, its
//! exact paid admission, immutable CCU receipt and real co-signed identities.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_minimal_review_v1::*;
use crate::palw_minimal_review_v1::enrollment::*;
use crate::palw_canonical_ccu_v1::{CanonicalJobSourceV1,WorkAccountingBindingV1};
use crate::palw_security_certification_v1::Fow1CertificationSubjectV1;
use borsh::{BorshDeserialize,BorshSerialize};
use std::io;
pub const PREFIX:&[u8]=b"MinimalReview/v1/";
const ENROLL:&[u8]=b"MinimalReview/v1/enrollment/";
const DECL:&[u8]=b"MinimalReview/v1/declaration/";
const SET:&[u8]=b"MinimalReview/v1/set/";
const ALLOCATION:&[u8]=b"MinimalReview/v1/allocation/";
const CURRENT:&[u8]=b"MinimalReview/v1/current/";
const VOTE:&[u8]=b"MinimalReview/v1/vote/";
const DUAL:&[u8]=b"MinimalReview/v1/approval/";
const FINAL:&[u8]=b"MinimalReview/v1/final/";
const BATCH:&[u8]=b"MinimalReview/v1/batch/";
const ACTIVE:&[u8]=b"MinimalReview/v1/active/";
const TABLE:u8=super::qf1_terminal_court::TABLE;
const INVALID:PalwStateV2Error=PalwStateV2Error::DeltaMismatch("native minimal review authority differs");
mod admission;
mod finality;
mod rows;
pub mod funding;
pub use admission::{VerifiedMinimalReviewUpdateV1,verify_update};
pub(super) use admission::bind;
pub use finality::VerifiedMinimalFinalV1;
pub(super) use finality::bind_final;

fn key(p:&[u8],id:Hash64)->Vec<u8>{[p,id.as_byte_slice()].concat()}
fn pair_key(p:&[u8],a:Hash64,b:Hash64)->Vec<u8>{[p,a.as_byte_slice(),b.as_byte_slice()].concat()}
fn role_key(p:&[u8],claim:Hash64,role:ReviewRoleV1)->Vec<u8>{[p,claim.as_byte_slice(),&[role.index() as u8]].concat()}
fn batch_key(lease:Hash64,sequence:u64)->Vec<u8>{[BATCH,lease.as_byte_slice(),&sequence.to_be_bytes()].concat()}
fn read<T:BorshDeserialize>(s:&PalwChainStateV2,k:Vec<u8>)->io::Result<Option<T>>{
    s.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,k))).map(|v|borsh::from_slice(v)).transpose()
}
fn from_route<T:BorshDeserialize>(r:&PalwKernelRouteStateV1,k:Vec<u8>)->io::Result<Option<T>>{
    r.aux.get(&(TABLE,k)).map(|v|borsh::from_slice(v)).transpose()
}
fn parent_point(s:&PalwChainStateV2)->io::Result<PalwBlockContextV2>{
    s.last_point().copied().ok_or_else(||invalid("minimal review has no authenticated selected point"))
}
fn selected_absolute(s:&PalwChainStateV2,origin:u64)->io::Result<u64>{
    origin.checked_add(s.selected_rate_clock_ms()?.ok_or_else(||invalid("minimal review has no native clock"))?)
        .ok_or_else(||invalid("minimal review clock overflow"))
}
fn write<T:BorshSerialize>(b:&mut TransitionBuilder<'_>,lease:Hash64,k:Vec<u8>,value:Option<&T>)->Result<(),PalwStateV2Error>{
    let start=b.entries.len();
    b.write_kernel_row_encoded_v1(TABLE,&k,value)?;
    super::fast_cycle::charge_retained_rows(b,lease,start)
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalOriginalScopeV1 {
    pub source:CanonicalJobSourceV1,
    pub accounting:WorkAccountingBindingV1,
    pub statement:Hash64,
    pub model_decision:Hash64,
    pub lease:Hash64,
    pub offer:Hash64,
    pub cycle_sequence:u64,
    pub original_admission:Hash64,
    pub review:MinimalReviewTermsV1,
    pub policy:MinimalReviewPolicyV1,
    pub accepted:PalwBlockContextV2,
    pub accepted_ms:u64,
    pub enrollment_end_ms:u64,
    pub miner_operator:Hash64,
    pub miner_bond_owner:Hash64,
    pub miner_control_group:Hash64,
    pub producer:PalwBondKeyV2,
    pub result_commitment:Hash64,
}
impl MinimalOriginalScopeV1 {
    pub fn id(&self)->Hash64{digest(b"MISAKA/PALW/MinimalGC2/native-original-review-scope/v2",self)}
    fn selected(&self,commitment:Hash64)->SelectedMinimalWorkV1{
        let s=self.source;
        SelectedMinimalWorkV1{version:VERSION,network:s.network,profile:s.profile,original_admission:self.original_admission,
            claim:s.claim,original_block:s.original_block,registration_id:s.registration_id,model:s.model,
            review_policy:self.policy.id(),review_candidates:commitment,review_terms:self.review,
            work_key:s.work_key,execution_contract:s.execution_contract,four_roots:s.four_roots,
            result_commitment:self.result_commitment,miner_operator:self.miner_operator,work:self.accounting,accepted:self.accepted}
    }
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalEnrollmentReceiptV1{
    pub signed:SignedMinimalClaimEnrollmentV1,
    pub accepted:PalwBlockContextV2,
    pub accepted_ms:u64,
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalAllocationReceiptV1{
    pub allocation:MinimalAllocationV1,
    pub enrollment:Hash64,
    pub fee_reservation:Hash64,
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalVoteReceiptV1{
    pub payload:Vec<u8>,
    pub accepted:PalwBlockContextV2,
    pub accepted_ms:u64,
    pub payment:Hash64,
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
struct DualReceiptV1{
    approval:MinimalProvisionalApprovalV1,
    accepted_ms:u64,
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct FrozenReviewBatchV1{
    pub version:u16,
    pub profile:Hash64,
    pub lease:Hash64,
    pub sequence:u64,
    pub sets:Vec<(Hash64,Hash64)>,
    pub accepted:PalwBlockContextV2,
    pub intake_closed_ms:u64,
}
impl FrozenReviewBatchV1{
    pub fn id(&self)->Hash64{digest(b"MISAKA/PALW/MinimalGC2/complete-review-batch/v2",self)}
}

/// This token can only be obtained from the native reader. Raw saved rows or
/// two unrelated signatures do not create it.
#[derive(Clone,Debug)]
pub struct VerifiedMinimalApprovalV1{receipt:MinimalProvisionalApprovalV1}
impl VerifiedMinimalApprovalV1{
    pub fn receipt(&self)->&MinimalProvisionalApprovalV1{&self.receipt}
}
/// Public opportunity and all timely obligations have completed on this exact
/// selected state. Monetary maturity/certification/once rules remain separate.
#[derive(Clone,Debug)]
pub struct VerifiedMinimalPublicCompletionV1{
    approval:VerifiedMinimalApprovalV1,
    final_receipt:VerifiedMinimalFinalV1,
    source:CanonicalJobSourceV1,
    accounting:WorkAccountingBindingV1,
    window:super::court6h::PublicWindowReceiptV1,
    checked_at:PalwBlockContextV2,
}
impl VerifiedMinimalPublicCompletionV1{
    pub fn approval(&self)->&VerifiedMinimalApprovalV1{&self.approval}
    pub fn final_receipt(&self)->&VerifiedMinimalFinalV1{&self.final_receipt}
    pub fn source(&self)->&CanonicalJobSourceV1{&self.source}
    pub fn accounting(&self)->WorkAccountingBindingV1{self.accounting}
    pub fn window(&self)->&super::court6h::PublicWindowReceiptV1{&self.window}
    pub fn checked_at(&self)->PalwBlockContextV2{self.checked_at}
}

impl PalwChainStateV2{
    pub fn minimal_review_original(&self,claim:Hash64)->io::Result<Option<MinimalOriginalScopeV1>>{
        let Some(accepted)=self.canonical_accepted_job_work(claim)? else{return Ok(None)};
        let source=self.gc2_original_source(claim)?.ok_or_else(||invalid("minimal review lost native Original"))?;
        let (terms,registration)=self.fast_final_cycle_terms(claim)?.ok_or_else(||invalid("minimal review lacks signed cycle"))?;
        let offer=self.fast_cycle_offer_for_terms(&terms)?.ok_or_else(||invalid("minimal review lost funded offer"))?;
        let lease=self.fast_cycle_lease(offer.offer.lease)?.ok_or_else(||invalid("minimal review lost original lease"))?;
        let policy=lease.profile.review.ok_or_else(||invalid("minimal review policy is absent"))?;
        policy.validate().map_err(invalid)?;
        let review=offer.offer.job.review.ok_or_else(||invalid("minimal review lacks original signed deadlines"))?;
        review.validate().map_err(invalid)?;
        let declaration=self.accepted_operator_declaration(review.miner_declaration)?
            .ok_or_else(||invalid("minimal Miner lacks real co-signed identity"))?;
        let identity=&declaration.receipt().declaration;
        let producer=self.qf1_original_producer(claim,source.original_block)
            .ok_or_else(||invalid("minimal Miner has no actual native producer Bond"))?;
        let accepted_ms=lease.profile.origin_ms.checked_add(accepted.observation.accepted_rate_clock_ms)
            .ok_or_else(||invalid("Original acceptance clock overflow"))?;
        let enrollment_end_ms=accepted_ms.checked_add(policy.candidate_enrollment_ms)
            .ok_or_else(||invalid("Original enrollment deadline overflow"))?;
        if accepted.review!=review || accepted.source.profile!=terms.profile
            || accepted.source.registration_id!=registration || accepted.source.registration_id!=source.work.registration_id
            || accepted.observation.offer!=offer.id() || accepted.observation.lease!=lease.id()
            || identity.profile!=terms.profile || identity.lease!=lease.id() || identity.model!=accepted.source.model
            || identity.model_admission!=accepted.model_decision || identity.review_policy!=policy.id()
            || identity.bond!=producer || identity.roles&crate::palw_minimal_operator_v1::MINER==0
            || enrollment_end_ms>=review.deadline_ms
            || accepted.observation.accepted.daa_score>=review.deadline_daa
            || !self.fast_job_original_payment_matches(offer.id(),claim)?
        {return Err(invalid("minimal Original changes actual funding, CCU, identity or review horizon"));}
        let original_admission=digest(b"MISAKA/PALW/MinimalGC2/actual-original-admission/v2",
            &(accepted.source,accepted.statement,accepted.observation.accepted,offer.id()));
        let result_commitment=digest(b"MISAKA/PALW/MinimalGC2/actual-result/v2",
            &(source.subject.counts[1],source.subject.roots[1],source.subject.counts[2],source.subject.roots[2]));
        Ok(Some(MinimalOriginalScopeV1{
            source:accepted.source,accounting:accepted.work,statement:accepted.statement,model_decision:accepted.model_decision,
            lease:lease.id(),offer:offer.id(),cycle_sequence:offer.offer.cycle_sequence,original_admission,review,policy,
            accepted:accepted.observation.accepted,accepted_ms,enrollment_end_ms,
            miner_operator:identity.operator,miner_bond_owner:identity.bond_owner,miner_control_group:identity.control_group,
            producer,result_commitment,
        }))
    }
    pub fn minimal_review_candidate_set(&self,claim:Hash64)->io::Result<Option<MinimalCandidateSetV1>>{
        let Some(set)=read::<MinimalCandidateSetV1>(self,key(SET,claim))? else{return Ok(None)};
        rows::check_set(self,&set)?;
        Ok(Some(set))
    }
    pub fn minimal_review_g14_candidates(&self,claim:Hash64)->io::Result<Option<Vec<MinimalCandidateV1>>>{
        Ok(self.minimal_review_candidate_set(claim)?.map(|s|s.candidates.into_iter().filter(|c|c.role_mask&1!=0).collect()))
    }
    pub fn minimal_review_enrollment(&self,claim:Hash64,id:Hash64)->io::Result<Option<MinimalEnrollmentReceiptV1>>{
        let Some(row)=read::<MinimalEnrollmentReceiptV1>(self,pair_key(ENROLL,claim,id))? else{return Ok(None)};
        if row.signed.enrollment.id()!=id || row.signed.enrollment.claim!=claim{return Err(invalid("enrollment row identity differs"));}
        rows::check_enrollment(self,&row)?;
        Ok(Some(row))
    }
    pub fn minimal_review_allocations(&self,claim:Hash64)->io::Result<[Option<MinimalAllocationReceiptV1>;2]>{
        let mut out=[None,None];
        for role in [ReviewRoleV1::G14,ReviewRoleV1::GateC]{
            if let Some(id)=read::<Hash64>(self,role_key(CURRENT,claim,role))?{
                let row=read::<MinimalAllocationReceiptV1>(self,key(ALLOCATION,id))?.ok_or_else(||invalid("missing selected role allocation"))?;
                if row.allocation.id()!=id || row.allocation.claim!=claim || row.allocation.role!=role{
                    return Err(invalid("current role pointer changes assignment"));
                }
                rows::check_allocation(self,&row)?;
                out[role.index()]=Some(row);
            }
        }
        Ok(out)
    }
    pub fn minimal_review_vote(&self,allocation:Hash64)->io::Result<Option<MinimalVoteReceiptV1>>{
        let Some(row)=read::<MinimalVoteReceiptV1>(self,key(VOTE,allocation))? else{return Ok(None)};
        rows::check_vote(self,allocation,&row)?;
        Ok(Some(row))
    }
    pub fn minimal_review_batch(&self,lease:Hash64,sequence:u64)->io::Result<Option<FrozenReviewBatchV1>>{
        let Some(batch)=read::<FrozenReviewBatchV1>(self,batch_key(lease,sequence))? else{return Ok(None)};
        rows::check_batch(self,&batch)?;
        Ok(Some(batch))
    }
    pub fn verified_minimal_approval(&self,claim:Hash64)->io::Result<Option<VerifiedMinimalApprovalV1>>{
        let Some(row)=read::<DualReceiptV1>(self,key(DUAL,claim))? else{return Ok(None)};
        rows::check_approval(self,&row)?;
        Ok(Some(VerifiedMinimalApprovalV1{receipt:row.approval}))
    }
    pub fn verified_minimal_public_completion(&self,claim:Hash64)->io::Result<Option<VerifiedMinimalPublicCompletionV1>>{
        let Some(approval)=self.verified_minimal_approval(claim)? else{return Ok(None)};
        let Some(final_receipt)=self.verified_minimal_final(claim)? else{return Ok(None)};
        let Some(window)=self.fast_public_window(claim)? else{return Ok(None)};
        let scope=self.minimal_review_original(claim)?.ok_or_else(||invalid("completed review lost actual Original"))?;
        let lease=self.fast_cycle_lease(scope.lease)?.ok_or_else(||invalid("completed review lost immutable profile"))?;
        let now=selected_absolute(self,lease.profile.origin_ms)?;
        if now<window.closed_ms || window.approval!=approval.receipt().id()
            || self.fast_payload_pins(claim)?.is_none_or(|p|p.required())
            || self.qf1_has_valid_refutation(claim)
        {return Ok(None);}
        Ok(Some(VerifiedMinimalPublicCompletionV1{
            approval,final_receipt,source:scope.source,accounting:scope.accounting,window,checked_at:parent_point(self)?,
        }))
    }
}

/// Route-only structural reader used while restoring the Court owner. The
/// completed-state pass additionally verifies actual CCU/identity/funding rows.
pub(super) fn approval_from_route(route:&PalwKernelRouteStateV1,claim:Hash64)->io::Result<Option<MinimalProvisionalApprovalV1>>{
    rows::approval_from_route(route,claim)
}
pub(super) fn check_delta(delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{rows::check_delta(delta)}
pub(super) fn validate_restored_state(state:&PalwChainStateV2)->Result<(),PalwStateV2Error>{
    rows::validate_state(state).map_err(|_|INVALID)
}
pub(super) fn finish_delta(state:&PalwChainStateV2,_delta:&PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    rows::validate_state(state).map_err(|_|INVALID)
}
pub(super) fn retained_bytes(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{rows::retained_bytes(state,lease)}
pub(crate) fn scan<R:io::Read>(k:&[u8],r:&mut crate::palw_native_resource_v1::NativeWireReaderV1<R>)
    ->io::Result<crate::palw_native_resource_v1::NativeWireShapeV1>{rows::scan(k,r)}
