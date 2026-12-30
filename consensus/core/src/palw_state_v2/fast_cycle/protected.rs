//! Future Court metadata is reserved inside the existing signed lease stock.
//! Ordinary VSS, Job and fee growth cannot borrow it. Only the actual fault
//! or failure transition may consume its once-only portion.
use super::*;
use super::super::fast_jobs::{AcceptedJobOfferV1,JobPhaseV1};
const PROTECTED:&[u8]=b"FastCycle/v1/review-court-stock-v2/";
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ReviewCourtStockKindV1 {Fault,Failure}
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
struct Protection {fault:u64,failure:u64,fault_used:bool,failure_used:bool,released:bool}
impl Protection {
    fn remaining(self)->io::Result<u64>{
        if self.released{return Ok(0)}
        (if self.fault_used{0}else{self.fault})
            .checked_add(if self.failure_used{0}else{self.failure})
            .ok_or_else(||invalid("Court protected stock overflow"))
    }
}
fn protection_key(lease:Hash64,offer:Hash64)->Vec<u8>{[PROTECTED,lease.as_byte_slice(),offer.as_byte_slice()].concat()}
fn coordinates(k:&[u8])->io::Result<(Hash64,Hash64)>{
    let bytes=k.strip_prefix(PROTECTED).filter(|v|v.len()==128).ok_or_else(||invalid("Court stock key extent"))?;
    Ok((Hash64::from_bytes(bytes[..64].try_into().expect("fixed lease")),Hash64::from_bytes(bytes[64..].try_into().expect("fixed offer"))))
}
fn read(state:&PalwChainStateV2,lease:Hash64,offer:Hash64)->io::Result<Option<Protection>>{
    state.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,protection_key(lease,offer))))
        .map(|raw|borsh::from_slice(raw)).transpose()
}
pub(super) fn owned_key(k:&[u8])->bool{k.starts_with(PROTECTED)}
pub(super) fn remaining(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{
    let Some(route)=&state.kernel_route else{return Ok(0)};
    let prefix=[PROTECTED,lease.as_byte_slice()].concat(); let mut sum=0u64;
    for ((t,k),raw) in route.aux.range((TABLE,prefix.clone())..){
        if *t!=TABLE||!k.starts_with(&prefix){break}
        coordinates(k)?;
        let row:Protection=borsh::from_slice(raw)?;
        sum=sum.checked_add(row.remaining()?).ok_or_else(||invalid("Court stock sum overflow"))?;
    }Ok(sum)
}
pub fn available_retained_stock(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{
    let row=state.fast_cycle_lease(lease)?.ok_or_else(||invalid("Court stock lost signed lease"))?;
    let used=stock::retained_stock(state,lease)?;
    let held = stock::outstanding(state, &row)?;
    let available=row.lease.resources.0[5].checked_sub(used).and_then(|n| n.checked_sub(held))
        .ok_or_else(||invalid("Court stock exceeds existing lease capacity"))?;
    Ok(if row.closed(){0}else{available})
}
fn original_claim(state:&PalwChainStateV2,offer:&AcceptedJobOfferV1)->io::Result<Option<Hash64>>{
    let Some(tx)=offer.original_fee_paid else{return Ok(None)};
    let paid=state.fast_job_original_payment(tx)?.ok_or_else(||invalid("protected Court lost actual Original payment"))?;
    if paid.offer()!=offer.id()||!state.fast_job_original_payment_matches(offer.id(),paid.claim())?{
        return Err(invalid("protected Court payment changes the actual accepted Original"))
    }
    Ok(Some(paid.claim()))
}
fn release_allowed(state:&PalwChainStateV2,offer:&AcceptedJobOfferV1)->io::Result<bool>{
    if offer.original_fee_released||matches!(offer.phase,JobPhaseV1::Unexecuted{..}){return Ok(true)}
    let Some(claim)=original_claim(state,offer)? else{return Ok(false)};
    Ok(state.minimal_failed_review(claim)?.is_some()||state.fast_final_payload_release(claim)?.is_some())
}
pub(in crate::palw_state_v2) fn check_review_court_stock(state:&PalwChainStateV2,lease:Hash64,
    initial_bytes:u64,initial_review_bytes:u64)->io::Result<()> {
    check_review_batch_stock(state,lease,initial_bytes,initial_review_bytes,1)
}
pub(in crate::palw_state_v2) fn check_review_batch_stock(state:&PalwChainStateV2,lease:Hash64,
    initial_bytes:u64,initial_review_bytes:u64, jobs:u64)->io::Result<()> {
    let signed=state.fast_cycle_lease(lease)?.ok_or_else(||invalid("Court stock lost admitted lease"))?;
    let policy=signed.profile.review.ok_or_else(||invalid("Court stock lost original review policy"))?;
    let (fault,failure,_)=super::super::minimal_review::protected_court_row_sizes()?;
    let row=Protection{fault,failure,fault_used:false,failure_used:false,released:false};
    let own=u64::try_from(9+PROTECTED.len()+128+borsh::to_vec(&row)?.len()).map_err(|_|invalid("Court stock encoded extent overflow"))?;
    let additional = row.remaining()?.checked_mul(jobs).ok_or_else(||invalid("Court protected stock overflow"))?;
    let required=own.checked_mul(jobs).and_then(|n|n.checked_add(additional)).ok_or_else(||invalid("Court stock reservation overflow"))?;
    let used=super::super::minimal_review::retained_bytes(state,lease).map_err(|_|invalid("Court stock review extent unavailable"))?;
    let available=available_retained_stock(state,lease)?;
    let held=remaining(state,lease)?;
    if signed.closed() { return Err(invalid("original lease is closed")); }
    let retained = required.checked_add(initial_bytes).ok_or_else(|| invalid("Court initial stock overflow"))?;
    let review = used.checked_add(initial_review_bytes).and_then(|n| n.checked_add(held))
        .and_then(|n| n.checked_add(additional)).ok_or_else(|| invalid("Court review stock overflow"))?;
    check_stock_axes(lease, retained, available, review, policy.max_retained_bytes)
}

fn check_stock_axes(lease: Hash64, retained: u64, available: u64, review: u64, maximum: u64) -> io::Result<()> {
    if retained > available || review > maximum {
        // Keep the admission error kind. Only the unsigned preflight may
        // translate this typed deficit into a retry on a later selection.
        return Err(io::Error::new(io::ErrorKind::InvalidData, super::super::fast_jobs::ClaimCapacityHold::Lease {
            lease, retained: retained.saturating_sub(available), review: review.saturating_sub(maximum),
        }));
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn reserve_review_court_stock(b:&mut super::super::TransitionBuilder<'_>,lease:Hash64,offer:Hash64)
    ->Result<(),PalwStateV2Error>{
    if read(&b.state,lease,offer).map_err(|_|INVALID)?.is_some(){return Err(INVALID)}
    let job=b.state.fast_cycle_offer(offer).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let signed=b.state.fast_cycle_lease(lease).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if job.offer.lease!=lease||job.offer.review.is_none()||signed.closed(){return Err(INVALID)}
    let policy=signed.profile.review.ok_or(INVALID)?;
    let (fault,failure,_)=super::super::minimal_review::protected_court_row_sizes().map_err(|_|INVALID)?;
    let row=Protection{fault,failure,fault_used:false,failure_used:false,released:false};
    let k=protection_key(lease,offer);
    let raw=borsh::to_vec(&row).map_err(|_|INVALID)?;
    let own=u64::try_from(9+k.len()+raw.len()).map_err(|_|INVALID)?;
    let held=remaining(&b.state,lease).map_err(|_|INVALID)?;
    let need=row.remaining().map_err(|_|INVALID)?;
    let available=available_retained_stock(&b.state,lease).map_err(|_|INVALID)?;
    let review=super::super::minimal_review::retained_bytes(&b.state,lease).map_err(|_|INVALID)?;
    if own.checked_add(need).is_none_or(|n|n>available)
        || review.checked_add(held).and_then(|n|n.checked_add(need)).is_none_or(|n|n>policy.max_retained_bytes) {
        return Err(INVALID)
    }
    stock::charge_retained_stock(b,lease,i64::try_from(own).map_err(|_|INVALID)?)?;
    b.write_kernel_row(TABLE,k,Some(raw))
}
pub(in crate::palw_state_v2) fn consume_review_court_stock(b:&mut super::super::TransitionBuilder<'_>,lease:Hash64,offer:Hash64,kind:ReviewCourtStockKindV1)
    ->Result<(),PalwStateV2Error>{
    let mut row=read(&b.state,lease,offer).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let job=b.state.fast_cycle_offer(offer).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if row.released||job.offer.lease!=lease||original_claim(&b.state,&job).map_err(|_|INVALID)?.is_none(){return Err(INVALID)}
    let used=match kind{ReviewCourtStockKindV1::Fault=>&mut row.fault_used,ReviewCourtStockKindV1::Failure=>&mut row.failure_used};
    if *used{return Err(INVALID)}*used=true;
    // The fixed row keeps its exact encoded extent. Its released headroom is
    // immediately replaced by the actual checked fault/failure row in this delta.
    b.write_kernel_row_encoded_v1(TABLE,&protection_key(lease,offer),Some(&row))
}
pub(in crate::palw_state_v2) fn release_review_court_stock(b:&mut super::super::TransitionBuilder<'_>,lease:Hash64,offer:Hash64)
    ->Result<(),PalwStateV2Error>{
    let Some(mut row)=read(&b.state,lease,offer).map_err(|_|INVALID)? else{return Err(INVALID)};
    if row.released{return Ok(())}
    let job=b.state.fast_cycle_offer(offer).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if job.offer.lease!=lease||!release_allowed(&b.state,&job).map_err(|_|INVALID)?{return Err(INVALID)}
    row.released=true;
    b.write_kernel_row_encoded_v1(TABLE,&protection_key(lease,offer),Some(&row))?;
    // Pre-resident leases keep their exact historical journal. A V3 sequence
    // has a single Job. The no-EXEC sweep already removes its marker; only
    // an actual EXEC followed by the checked terminal above reaches this path.
    if matches!(job.phase, JobPhaseV1::ExecBound { .. })
        && b.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?.lease.resident()
    {
        let sequence = job.offer.cycle_sequence;
        let queue = b.state.fast_cycle_queue(lease, sequence).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if queue.inner_offer_ids.as_slice() != [offer] { return Err(INVALID); }
        pending_cycle(b, lease, sequence, false)?;
    }
    Ok(())
}
pub(super) fn retained_bytes(state:&PalwChainStateV2,lease:Hash64)->Result<u64,PalwStateV2Error>{
    let Some(route)=&state.kernel_route else{return Ok(0)};
    let prefix=[PROTECTED,lease.as_byte_slice()].concat(); let mut n=0u64;
    for ((t,k),raw) in route.aux.range((TABLE,prefix.clone())..){
        if *t!=TABLE||!k.starts_with(&prefix){break}
        coordinates(k).map_err(|_|INVALID)?;
        n=n.checked_add(u64::try_from(9+k.len()+raw.len()).map_err(|_|INVALID)?).ok_or(INVALID)?;
    }Ok(n)
}
pub(super) fn validate(state:&PalwChainStateV2)->Result<(),PalwStateV2Error>{
    let Some(route)=&state.kernel_route else{return Ok(())};
    let (fault,failure,_)=super::super::minimal_review::protected_court_row_sizes().map_err(|_|INVALID)?;
    for ((t,k),raw) in route.aux.range((TABLE,PROTECTED.to_vec())..){
        if *t!=TABLE||!owned_key(k){break}
        let (lease,offer)=coordinates(k).map_err(|_|INVALID)?;
        let row:Protection=borsh::from_slice(raw).map_err(|_|INVALID)?;
        let job=state.fast_cycle_offer(offer).map_err(|_|INVALID)?.ok_or(INVALID)?;
        let signed=state.fast_cycle_lease(lease).map_err(|_|INVALID)?.ok_or(INVALID)?;
        if job.offer.lease!=lease||job.offer.review.is_none()||row.fault!=fault||row.failure!=failure
            ||(signed.closed()&&row.remaining().map_err(|_|INVALID)?!=0){return Err(INVALID)}
        if signed.lease.resident() && matches!(job.phase, JobPhaseV1::ExecBound { .. }) {
            let pending = pending_cycle_key(lease, job.offer.cycle_sequence);
            if route.aux.contains_key(&(TABLE, pending)) == row.released { return Err(INVALID); }
        }
        let claim=original_claim(state,&job).map_err(|_|INVALID)?;
        let observed_fault=claim.map(|c|state.minimal_work_fault(c)).transpose().map_err(|_|INVALID)?.flatten().is_some();
        let observed_failure=claim.map(|c|state.minimal_failed_review(c)).transpose().map_err(|_|INVALID)?.flatten().is_some();
        if row.fault_used!=observed_fault||row.failure_used!=observed_failure
            || (row.released&&!release_allowed(state,&job).map_err(|_|INVALID)?) {return Err(INVALID)}
    }
    for lease in state.fast_cycle_leases().map_err(|_|INVALID)? {
        let held=remaining(state,lease.id()).map_err(|_|INVALID)?;
        if lease.closed()&&held!=0{return Err(INVALID)}
        if let Some(policy)=lease.profile.review {
            let used=super::super::minimal_review::retained_bytes(state,lease.id()).map_err(|_|INVALID)?;
            if used.checked_add(held).is_none_or(|n|n>policy.max_retained_bytes){return Err(INVALID)}
        }else if held!=0{return Err(INVALID)}
    }
    // Every accepted V2 Job owns one immutable protection record, including
    // no-Original failures. No import can lose a reservation to enlarge headroom.
    for ((t,k),raw) in route.aux.range((TABLE,super::super::fast_jobs::OFFER.to_vec())..){
        if *t!=TABLE||!k.starts_with(super::super::fast_jobs::OFFER){break}
        let job:AcceptedJobOfferV1=borsh::from_slice(raw).map_err(|_|INVALID)?;
        if job.offer.review.is_some() && read(state,job.offer.lease,job.id()).map_err(|_|INVALID)?.is_none(){return Err(INVALID)}
    }
    Ok(())
}
pub(super) fn check_delta(delta:&super::super::PalwStateDeltaV2)->Result<(),PalwStateV2Error>{
    for entry in &delta.entries{
        let super::super::PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:k,old,new}=entry else{continue};
        if !owned_key(k){continue}coordinates(k).map_err(|_|INVALID)?;
        let next:Protection=borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_|INVALID)?;
        if let Some(raw)=old {
            let before:Protection=borsh::from_slice(raw).map_err(|_|INVALID)?;
            if next.fault!=before.fault||next.failure!=before.failure
                ||(before.fault_used&&!next.fault_used)||(before.failure_used&&!next.failure_used)
                ||(before.released&&!next.released)||next==before{return Err(INVALID)}
        }else if next.fault_used||next.failure_used||next.released{return Err(INVALID)}
    }Ok(())
}
pub(super) fn scan<R:io::Read>(k:&[u8],reader:&mut NativeWireReaderV1<R>)->Option<io::Result<NativeWireShapeV1>>{
    owned_key(k).then(||{coordinates(k)?;Protection::scan_native_wire_v1(reader)})
}
crate::palw_native_resource_v1::native_struct!(Protection;fault,failure,fault_used,failure_used,released);
crate::palw_native_resource_v1::wire::wire_struct!(Protection;u64,u64,bool,bool,bool);

#[cfg(test)]
mod tests {
    use super::*;
    fn journal(old:Option<Protection>,new:Option<Protection>)->super::super::super::PalwStateDeltaV2{
        use super::super::super::{PalwStateDeltaV2,PalwDeltaEntryV2,PalwBlockContextV2};
        PalwStateDeltaV2{point:PalwBlockContextV2{block:Hash64::from_u64_word(1),daa_score:2,blue_score:3,subsidy:0},
            entries:vec![PalwDeltaEntryV2::KernelRouteRow{table:TABLE,
                key:protection_key(Hash64::from_u64_word(4),Hash64::from_u64_word(5)),
                old:old.map(|v|borsh::to_vec(&v).unwrap()),new:new.map(|v|borsh::to_vec(&v).unwrap())}]}
    }
    #[test]
    fn independent_stock_shortfalls_do_not_consume_another_lease() {
        use crate::palw_state_v2::fast_jobs::ClaimCapacityHold;
        let id = Hash64::from_u64_word;
        for (retained, review) in [(2, 0), (0, 3), (2, 3)] {
            let error = check_stock_axes(id(1), 10 + retained, 10, 20 + review, 20).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(error.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>(),
                Some(&ClaimCapacityHold::Lease { lease: id(1), retained, review }));
            check_stock_axes(id(2), 10, 10, 20, 20).unwrap();
        }
        check_stock_axes(id(1), 12, 12, 23, 23).unwrap();
    }
    #[test]
    fn batch_reserves_both_protected_rows_for_every_pending_job() {
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        use crate::palw_state_v2::fast_jobs::ClaimCapacityHold;
        let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
        let (fault, failure, _) = crate::palw_state_v2::minimal_review::protected_court_row_sizes().unwrap();
        // Hold the review axis exactly at two Jobs so only retained bytes can run out.
        let (_, state, lease, _) = super::super::tests::lease_fixture_with_profile(keys, CycleLeaseV1::INDEPENDENT, |profile| {
            profile.review.as_mut().unwrap().max_retained_bytes = 2 * (fault + failure);
        });
        let available = available_retained_stock(&state, lease).unwrap();
        let row = Protection { fault, failure, fault_used: false, failure_used: false, released: false };
        let one = (9 + PROTECTED.len() + 128 + borsh::object_length(&row).unwrap()) as u64 + row.remaining().unwrap();
        let exact = available.checked_sub(2 * one).unwrap();
        check_review_batch_stock(&state, lease, exact, 0, 2).unwrap();
        for (bytes, review) in [(1, 0), (0, 1), (1, 1)] {
            let err = check_review_batch_stock(&state, lease, exact + bytes, review, 2).unwrap_err();
            assert_eq!(err.get_ref().and_then(|e| e.downcast_ref::<ClaimCapacityHold>()),
                Some(&ClaimCapacityHold::Lease { lease, retained: bytes, review }));
        }
        let bytes = available.checked_sub(one).unwrap();
        check_review_court_stock(&state, lease, bytes, 0).unwrap();
        let short = check_review_batch_stock(&state, lease, bytes, 0, 2).unwrap_err();
        assert!(matches!(
            short.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>(),
            Some(ClaimCapacityHold::Lease {retained,..}) if *retained == one
        ));
        assert_eq!(available_retained_stock(&state, lease).unwrap(), available);
    }
    #[test]
    fn retained_reservation_cannot_be_deleted_resized_or_consumed_at_creation(){
        let original=Protection{fault:1000,failure:700,fault_used:false,failure_used:false,released:false};
        assert!(check_delta(&journal(None,Some(original))).is_ok());
        assert!(check_delta(&journal(Some(original),None)).is_err());
        assert!(check_delta(&journal(Some(original),Some(Protection{fault:999,..original}))).is_err());
        assert!(check_delta(&journal(None,Some(Protection{fault_used:true,..original}))).is_err());
    }
    #[test]
    fn forward_journal_cannot_reopen_consumed_or_released_headroom(){
        let original=Protection{fault:1000,failure:700,fault_used:false,failure_used:false,released:false};
        let consumed=Protection{fault_used:true,..original};
        assert!(check_delta(&journal(Some(original),Some(consumed))).is_ok());
        assert_eq!(consumed.remaining().unwrap(),700);
        assert!(check_delta(&journal(Some(consumed),Some(original))).is_err());
        let released=Protection{released:true,..consumed};
        assert!(check_delta(&journal(Some(consumed),Some(released))).is_ok());
        assert!(check_delta(&journal(Some(released),Some(consumed))).is_err());
        assert_eq!(released.remaining().unwrap(),0);
    }
}
