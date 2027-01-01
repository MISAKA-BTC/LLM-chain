//! Versioned nominal/actual issuance receipt. Its fixed slot is reserved by
//! the signed Job; binding rekeys the same bytes and creates no second mint.
use super::*;
use crate::{palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1,
    palw_native_resource_v1::{NativeWireScanV1,NativeWireReaderV1,NativeWireShapeV1}};
use std::{io,collections::BTreeMap};
pub(crate) const PREFIX:&[u8]=b"MinimalReviewFee/v2/award/";
#[derive(Clone,Debug,PartialEq,Eq,borsh::BorshSerialize,borsh::BorshDeserialize)]
pub struct MinimalReviewAwardReceiptV2 {
    pub version:u16,pub source:Hash64,pub block:Hash64,pub work:Hash64,pub reservation:Hash64,
    pub quote:MinimalReviewRewardQuoteV1,
}
#[derive(Clone,Debug,PartialEq,Eq,borsh::BorshSerialize,borsh::BorshDeserialize)]
struct Slot {offer:Hash64,lease:Hash64,awarded:bool,receipt:MinimalReviewAwardReceiptV2,
    confirmation:super::gc2_confirmation::MinimalSourceConfirmationV1}
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"invalid minimal-review reward issuance receipt")}
fn empty()->MinimalReviewAwardReceiptV2 {
    let z=Hash64::default();
    MinimalReviewAwardReceiptV2{version:0,source:z,block:z,work:z,reservation:z,quote:MinimalReviewRewardQuoteV1{
        version:0,offer:z,claim:z,payer:z,fee_finalization:z,nominal_sompi:0,panel_budget_sompi:0,paid_service_sompi:0,
        reimbursement_sompi:0,unissued_sompi:0,issued_sompi:0}}
}
fn slot_key(awarded:bool,id:Hash64)->Vec<u8>{[PREFIX,&[u8::from(awarded)],id.as_byte_slice()].concat()}
fn decode(k:&[u8],bytes:&[u8])->io::Result<Slot>{
    let s:Slot=borsh::from_slice(bytes)?;
    if [s.offer,s.lease].contains(&Hash64::default())||*k!=slot_key(s.awarded,if s.awarded{s.receipt.quote.claim}else{s.offer})
        ||!s.awarded&&(s.receipt!=empty()||!s.confirmation.is_placeholder()){return Err(bad())}
    if s.awarded{
        s.receipt.quote.validate()?;
        if s.receipt.version!=2||s.receipt.quote.offer!=s.offer
            ||[s.receipt.source,s.receipt.block,s.receipt.work,s.receipt.reservation].contains(&Hash64::default()){
            return Err(bad())
        }
    }Ok(s)
}
pub(crate) fn row_lease(k:&[u8],bytes:&[u8])->io::Result<Hash64>{Ok(decode(k,bytes)?.lease)}
pub(crate) fn scan<R:io::Read>(k:&[u8],r:&mut NativeWireReaderV1<R>)->io::Result<NativeWireShapeV1>{
    if k.len()!=PREFIX.len()+65||!matches!(k[PREFIX.len()],0|1){return Err(bad())}
    Slot::scan_native_wire_v1(r)
}
fn initial(state:&PalwChainStateV2,offer:Hash64,lease:Hash64)->io::Result<Slot>{
    Ok(Slot{offer,lease,awarded:false,receipt:empty(),confirmation:
        super::gc2_confirmation::MinimalSourceConfirmationV1::placeholder(state)?})
}
pub(in crate::palw_state_v2) fn initial_retained_bytes(state:&PalwChainStateV2,offer:Hash64,lease:Hash64)->io::Result<u64>{
    super::super::minimal_review_fee::frame_bytes(&slot_key(false,offer),&initial(state,offer,lease)?)
}
pub(in crate::palw_state_v2) fn reserve(b:&mut TransitionBuilder<'_>,offer:Hash64,lease:Hash64)->Result<(),PalwStateV2Error>{
    let s=initial(&b.state,offer,lease)
        .map_err(|_|PalwStateV2Error::DeltaMismatch("minimal confirmation slot profile unavailable"))?;
    let k=slot_key(false,offer);
    if b.state.kernel_route.as_ref().is_some_and(|r|r.aux.contains_key(&(TABLE,k.clone()))){
        return Err(PalwStateV2Error::DeltaMismatch("review award slot already reserved"))
    }
    let start=b.entries.len();b.write_kernel_row_encoded_v1(TABLE,&k,Some(&s))?;
    super::super::fast_cycle::charge_retained_rows(b,lease,start)
}
pub(super) fn bind(b:&mut TransitionBuilder<'_>,claim:Hash64,receipt:&AwardReceipt,q:&MinimalReviewRewardQuoteV1,
    proof:&super::gc2_confirmation::MinimalRewardSourceProofV1)
    ->Result<(),PalwStateV2Error>{
    let invalid=PalwStateV2Error::DeltaMismatch("minimal issuance changes original fee settlement");
    let route=b.state.kernel_route.as_ref().ok_or(invalid.clone())?;
    let old=slot_key(false,q.offer);let new=slot_key(true,claim);
    let mut s=decode(&old,route.aux.get(&(TABLE,old.clone())).ok_or(invalid.clone())?).map_err(|_|invalid.clone())?;
    if s.awarded||route.aux.contains_key(&(TABLE,new.clone()))||q.claim!=claim
        ||b.state.minimal_review_reward_quote(claim,receipt.coinbase).map_err(|_|invalid.clone())?.as_ref()!=Some(q){return Err(invalid)}
    if s.confirmation.reservation()!=proof.confirmation().reservation()
        || borsh::to_vec(&s.confirmation).map_err(|_|invalid.clone())?.len()
            !=borsh::to_vec(proof.confirmation()).map_err(|_|invalid.clone())?.len(){return Err(invalid)}
    s.confirmation=proof.confirmation().clone();
    s.awarded=true;s.receipt=MinimalReviewAwardReceiptV2{version:2,source:receipt.source,block:receipt.block,
        work:receipt.work,reservation:receipt.reservation,quote:q.clone()};
    let start=b.entries.len();
    b.write_kernel_row(TABLE,old,None)?;
    b.write_kernel_row_encoded_v1(TABLE,&new,Some(&s))?;
    super::super::fast_cycle::charge_retained_rows(b,s.lease,start)
}
pub(crate) fn checked(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,claim:Hash64,receipt:&AwardReceipt)
    ->Result<Option<MinimalReviewAwardReceiptV2>,&'static str>{
    Ok(checked_slot(route,claim,receipt)?.map(|s|s.receipt))
}
fn checked_slot(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,claim:Hash64,receipt:&AwardReceipt)
    ->Result<Option<Slot>,&'static str>{
    let k=slot_key(true,claim);let Some(raw)=route.aux.get(&(TABLE,k.clone())) else{return Ok(None)};
    let s=decode(&k,raw).map_err(|_|"invalid minimal award sidecar")?;
    check_slot(&s,claim,receipt)?;
    Ok(Some(s))
}
#[derive(Clone, Copy)]
pub(super) struct PositionOrigin {
    pub offer: Hash64,
    pub issuance_daa: u64,
    pub final_position: Option<(Hash64, Hash64)>,
}
impl Slot {
    fn position_origin(&self) -> PositionOrigin {
        PositionOrigin {
            offer: self.offer,
            issuance_daa: self.confirmation.issuance_daa(),
            final_position: self.confirmation.final_position(self.receipt.quote.claim, self.receipt.work, self.receipt.source),
        }
    }
}
pub(super) fn position_origin(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,claim:Hash64,receipt:&AwardReceipt)
    ->Result<Option<PositionOrigin>,&'static str>{
    Ok(checked_slot(route,claim,receipt)?.map(|s|s.position_origin()))
}
fn check_slot(s:&Slot,claim:Hash64,receipt:&AwardReceipt)->Result<(),&'static str>{
    let r=&s.receipt;
    if !s.awarded||r.source!=receipt.source||r.block!=receipt.block||r.work!=receipt.work
        ||r.reservation!=receipt.reservation||r.quote.claim!=claim||r.quote.nominal_sompi!=receipt.coinbase
        ||r.quote.panel_budget_sompi!=receipt.panel{return Err("minimal award sidecar changes original nominal allocation")}
    Ok(())
}
/// New awards are first economically mature at their authenticated issuance.
/// Restore reopens the exact native source and one-use consumption; the full
/// bounded confirmation is also checked by validate_state below.
pub(super) fn credit_maturity(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim:Hash64,receipt:&AwardReceipt)->Result<Option<u64>,&'static str>{
    let Some(slot)=checked_slot(route,claim,receipt)? else{return Ok(None)};
    Ok(Some(credit_maturity_for(route,claim,receipt,&slot)?))
}
fn credit_maturity_for(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim:Hash64,receipt:&AwardReceipt,slot:&Slot)->Result<u64,&'static str>{
    let award=&slot.receipt;
    let source=super::super::gc2_original_receipt::read_source(route,claim)
        .map_err(|_|"invalid minimal credit Original")?.ok_or("minimal credit lost its Original")?;
    super::super::fast_jobs::execution::check_source(route,&source)
        .map_err(|_|"minimal credit changes its native EXEC source")?;
    let funding:IssuedFunding=route.aux_row(TABLE,&row(b'U',claim.as_byte_slice()))
        .ok_or("minimal credit lost actual funding")?;
    let reference=Moe2AwardReference{claim,close:source.work.execution_anchor,slot:source.work.exec_slot,
        attempt:funding.attempt,reservation:receipt.reservation};
    let daa=slot.confirmation.issuance_daa();
    if award.quote.issued_sompi==0||funding.output_value<award.quote.issued_sompi
        ||funding.expiry_close_slot!=Some((reference.close,reference.slot))||daa<funding.source_daa||daa>receipt.deadline
        ||source.reservation!=receipt.reservation
        ||route.aux.contains_key(&(TABLE,row(b'L',claim.as_byte_slice())))
        ||!super::super::gc2_original_receipt::consumption_matches_source(route,&source,reference,receipt.work)
            .map_err(|_|"invalid minimal credit consumed Work")? {
        return Err("minimal credit differs from first authenticated monetary maturity")
    }
    Ok(daa)
}
pub(super) fn check_retained_confirmation(
    state: &PalwChainStateV2,
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
    source: Hash64,
) -> Result<(), &'static str> {
    let key = slot_key(true, claim);
    let raw = route.aux.get(&(TABLE, key.clone())).ok_or("missing Minimal issuance proof")?;
    let slot = decode(&key, raw).map_err(|_| "invalid Minimal issuance proof")?;
    slot.confirmation.check_retained(state, claim, source).map_err(|_| "Minimal issuance confirmation differs from selected history")
}

pub(crate) fn issued(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,claim:Hash64,receipt:&AwardReceipt)->Result<u64,&'static str>{
    Ok(checked(route,claim,receipt)?.map_or(receipt.coinbase,|r|r.quote.issued_sompi))
}
pub(crate) fn panel(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,claim:Hash64,receipt:&AwardReceipt)->Result<u64,&'static str>{
    Ok(checked(route,claim,receipt)?.map_or(receipt.panel,|r|r.quote.reimbursement_sompi))
}
impl PalwChainStateV2 {
    /// Display-only opening of a retained native issuance. This never creates a
    /// confirmation or monetary authority from a decoded or caller-provided row.
    pub fn minimal_source_confirmation_observation(&self,claim:Hash64,max_refs:u32)
        ->io::Result<Option<serde_json::Value>> {
        let Some(route)=self.kernel_route.as_ref() else{return Ok(None)};
        let Some(receipt)=self.moe3_award_receipt(claim) else{return Ok(None)};
        let Some(slot)=checked_slot(route,claim,&receipt).map_err(io::Error::other)? else{return Ok(None)};
        // The existing owner check reopens the exact native funding and one-use
        // Work/Attempt consumption. Presence of an award row alone is insufficient.
        credit_maturity_for(route,claim,&receipt,&slot).map_err(io::Error::other)?;
        let mut view=slot.confirmation.checked_observation(self,claim,slot.receipt.source,max_refs)?;
        view["monetaryConsumptionChecked"]=serde_json::Value::Bool(true);
        Ok(Some(view))
    }
    pub fn moe3_minimal_review_award(&self,claim:Hash64)->io::Result<Option<MinimalReviewAwardReceiptV2>>{
        let Some(r)=self.kernel_route.as_ref() else{return Ok(None)};
        let Some(receipt)=self.moe3_award_receipt(claim) else{return Ok(None)};
        checked(r,claim,&receipt).map_err(io::Error::other)
    }
}
pub(in crate::palw_state_v2) fn validate_state(state:&PalwChainStateV2)->Result<(),PalwStateV2Error>{
    let invalid=PalwStateV2Error::DeltaMismatch("invalid retained minimal issuance");
    let Some(route)=state.kernel_route.as_ref() else{return Ok(())};let mut owners=BTreeMap::new();let mut awarded=BTreeMap::new();
    for ((t,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..){
        if *t!=TABLE||!k.starts_with(PREFIX){break}
        let s=decode(k,raw).map_err(|_|invalid.clone())?;
        let offer=state.fast_cycle_offer(s.offer).map_err(|_|invalid.clone())?.ok_or(invalid.clone())?;
        if offer.offer.review.is_none()||offer.offer.lease!=s.lease||owners.insert(s.offer,()).is_some(){return Err(invalid)}
        if s.awarded{
            if awarded.insert(s.receipt.quote.claim,s.offer).is_some(){return Err(invalid)}
            s.confirmation.check_retained(state,s.receipt.quote.claim,s.receipt.source).map_err(|_|invalid.clone())?;
            let receipt=state.moe3_award_receipt(s.receipt.quote.claim).ok_or(invalid.clone())?;
            receipt.check_minimal_window(&offer.offer.job.quote,s.confirmation.issuance_daa()).map_err(|_|invalid.clone())?;
            check_slot(&s,s.receipt.quote.claim,&receipt).map_err(|_|invalid.clone())?;
            super::position_fill::resolve(route,s.receipt.quote.claim,&receipt,Some(s.position_origin())).map_err(|_|invalid.clone())?;
            if state.minimal_review_reward_quote(s.receipt.quote.claim,receipt.coinbase).map_err(|_|invalid.clone())?
                !=Some(s.receipt.quote){return Err(invalid)}
            super::service_replay::check_issuance_queue(state, &receipt, &s.receipt)?;
            if route.aux.contains_key(&(TABLE,row(b'L',s.receipt.quote.claim.as_byte_slice()))){return Err(invalid)}
        } else if s.confirmation!=super::gc2_confirmation::MinimalSourceConfirmationV1::placeholder(state).map_err(|_|invalid.clone())? {
            return Err(invalid)
        }
    }
    for ((t,k),raw) in route.aux.range((TABLE,super::super::fast_jobs::OFFER.to_vec())..){
        if *t!=TABLE||!k.starts_with(super::super::fast_jobs::OFFER){break}
        let offer:super::super::fast_jobs::AcceptedJobOfferV1=borsh::from_slice(raw).map_err(|_|invalid.clone())?;
        if offer.offer.review.is_some()!=owners.contains_key(&offer.id()){return Err(invalid)}
    }
    let prefix=row(b'r',&[]);
    for ((t,k),_) in route.aux.range((TABLE,prefix.clone())..){
        if *t!=TABLE||!k.starts_with(&prefix){break}
        let claim=Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_|invalid.clone())?);
        if let Some(offer)=state.minimal_review_original_offer(claim).map_err(|_|invalid.clone())?
            && offer.offer.review.is_some() && awarded.get(&claim)!=Some(&offer.id()){return Err(invalid)}
    }
    Ok(())
}
// The issuance slot is the last row of fee admission. At award it is
// rekeyed exactly once by bind(). Only carry its fixed identity between
// decodes, never retain two variable-sized confirmation vectors.
pub(in crate::palw_state_v2) fn reserved(k:&[u8],raw:&[u8])->io::Result<(Hash64,Hash64,(Hash64,usize))>{
    if !k.starts_with(PREFIX) || k.len()!=PREFIX.len()+65 || k[PREFIX.len()]!=0 {return Err(bad())}
    let slot=decode(k,raw)?;
    if slot.awarded {return Err(bad())}
    Ok((slot.offer,slot.lease,slot.confirmation.reservation()))
}

pub(in crate::palw_state_v2) fn check_binding(
    at:PalwBlockContextV2, old:(&[u8],&[u8]), new:(&[u8],&[u8]),
)->io::Result<()>{
    if !new.0.starts_with(PREFIX) || new.0.len()!=PREFIX.len()+65 || new.0[PREFIX.len()]!=1 || old.1.len()!=new.1.len() {return Err(bad())}
    let owner=reserved(old.0,old.1)?;
    let slot=decode(new.0,new.1)?;
    let receipt=&slot.receipt;
    if !slot.awarded || owner!=(slot.offer,slot.lease,slot.confirmation.reservation())
        || receipt.block!=at.block || slot.confirmation.issuance_daa()!=at.daa_score
        || slot.confirmation.final_position(receipt.quote.claim,receipt.work,receipt.source).is_none()
    {
        return Err(bad())
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::palw_state_v2) fn journal_entry(
    offer:Hash64,lease:Hash64,profile:Hash64,capacity:usize,block:Option<Hash64>,
)->PalwDeltaEntryV2{
    let h=Hash64::from_u64_word;
    let awarded=block.is_some();
    let mut receipt=empty();
    if let Some(block)=block{
        receipt=MinimalReviewAwardReceiptV2{version:2,source:h(8),block,work:h(6),reservation:h(7),
            quote:MinimalReviewRewardQuoteV1{version:2,offer,claim:h(2),payer:h(5),fee_finalization:h(9),
                nominal_sompi:100,panel_budget_sompi:5,paid_service_sompi:3,reimbursement_sompi:3,
                unissued_sompi:2,issued_sompi:98}};
    }
    let confirmation=super::gc2_confirmation::MinimalSourceConfirmationV1::journal_example(profile,capacity,awarded);
    let key=slot_key(awarded,if awarded{receipt.quote.claim}else{offer});
    let slot=Slot{offer,lease,awarded,receipt,confirmation};
    PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,old:None,new:Some(borsh::to_vec(&slot).unwrap())}
}
crate::palw_native_resource_v1::native_struct!(MinimalReviewAwardReceiptV2;version,source,block,work,reservation,quote);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewAwardReceiptV2;u16,Hash64,Hash64,Hash64,Hash64,MinimalReviewRewardQuoteV1);
crate::palw_native_resource_v1::native_struct!(Slot;offer,lease,awarded,receipt,confirmation);
crate::palw_native_resource_v1::wire::wire_struct!(Slot;Hash64,Hash64,bool,MinimalReviewAwardReceiptV2,super::gc2_confirmation::MinimalSourceConfirmationV1);
