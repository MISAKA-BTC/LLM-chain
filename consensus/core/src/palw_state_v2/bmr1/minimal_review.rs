//! Selected minimal-review lots share the existing ordinary exposure owner.
//! No population-wide pool is reserved and no replacement debits a prior actor.
use super::*;
use crate::palw_minimal_review_v1::{MinimalAllocationV1,MinimalCandidateV1,ReviewRoleV1};
const INVALID:PalwStateV2Error=PalwStateV2Error::DeltaMismatch("minimal review role liability differs from native lot");
fn duty(role:ReviewRoleV1)->Duty {match role{ReviewRoleV1::G14=>Duty::Gc2G14,ReviewRoleV1::GateC=>Duty::Gc2GateC}}
pub(in crate::palw_state_v2) fn available(
    b:&TransitionBuilder<'_>,candidate:&MinimalCandidateV1,amount:u64,daa:u64,
)->Result<bool,PalwStateV2Error>{
    let Some(backing)=b.state.bond(&candidate.responsibility_source) else{return Ok(false)};
    Ok(backing.operator_id==candidate.operator_id
        && palw_bond_may_take_work_v2(backing,b.params.min_collateral_sompi)
        && palw_bond_may_judge_class_v2(backing,&candidate.model)
        && b.gate_room(&candidate.responsibility_source,daa,PalwRcoreGateV1::Work)?>=u128::from(amount))
}
pub(in crate::palw_state_v2) fn next_index(state:&PalwChainStateV2,bond:PalwBondKeyV2)->Result<u64,PalwStateV2Error>{
    state.bmr1_source_checked_v1(bond)?.map_or(0,|s|s.sequence).checked_add(1).ok_or(INVALID)
}
pub(in crate::palw_state_v2) fn reserve(
    b:&mut TransitionBuilder<'_>,a:&MinimalAllocationV1,c:&MinimalCandidateV1,amount:u64,
)->Result<(),PalwStateV2Error>{
    if amount==0 || a.responsibility_source!=c.responsibility_source || Some(c.panel_id)!=a.selected()
        || a.liability_lot!=next_index(&b.state,c.responsibility_source)?
        || !available(b,c,amount,a.accepted.daa_score)? {return Err(INVALID)}
    let d=duty(a.role);
    move_hold(b,c.model,c.responsibility_source,d.purpose(),d.key(a.id(),c.responsibility_source),amount,true)?;
    panel_v2::change_balance(b,c.responsibility_source,true,amount)?;
    check(&b.state,a,c,amount).map_err(|_|INVALID)?;
    Ok(())
}
pub(in crate::palw_state_v2) fn check(
    state:&PalwChainStateV2,a:&MinimalAllocationV1,c:&MinimalCandidateV1,amount:u64,
)->std::io::Result<Lot>{
    let route=state.kernel_route.as_ref().ok_or(std::io::ErrorKind::InvalidData)?;
    let lot = check_route(route, a, c, amount)?;
    if (lot.held && lot.remaining != amount) || (!lot.held && lot.sequence == 2) {
        let id = a.id();
        let (actor, point, evidence) = state.minimal_work_debit_actor(a.claim, |v| v.allocation == id)?;
        let receipt = qf1::recovery_from_route(route, qf1::minimal_work_offence_id(&actor))?
            .ok_or(std::io::ErrorKind::InvalidData)?;
        if receipt.decision != point.block || receipt.filing_daa != point.daa_score || receipt.evidence != evidence
            || receipt.principal_debit == 0
        {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        check_reviewer_debit(lot, amount, &actor, &receipt).map_err(std::io::Error::other)?;
    }
    Ok(lot)
}
pub(in crate::palw_state_v2) fn check_route(
    route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,a:&MinimalAllocationV1,c:&MinimalCandidateV1,amount:u64,
)->std::io::Result<Lot>{
    let bad=std::io::ErrorKind::InvalidData;
    let d=duty(a.role);let bond=c.responsibility_source;
    let lot:Lot=route.aux_row(TABLE,&lot_key(bond,a.liability_lot)).ok_or(bad)?;
    let source:Source=route.aux_row(TABLE,&source_key(bond)).ok_or(bad)?;
    let valid_progress = if lot.held {
        lot.sequence == u64::from(lot.remaining != amount)
    } else {
        lot.remaining == 0 && matches!(lot.sequence, 1 | 2)
    };
    if a.responsibility_source!=bond || lot.funding!=bond || lot.index!=a.liability_lot
        || a.selected()!=Some(c.panel_id) || amount==0 || lot.index==0 || lot.liability_until.is_some()
        || !valid_progress || lot.remaining>source.reserved
        || lot.owner!=c.operator_id || lot.model!=c.model || lot.purpose!=d.purpose()
        || lot.remaining>amount || source.funding!=bond || source.owner!=c.operator_id || source.sequence<lot.index {
        return Err(bad.into());
    }
    let pointer=route.aux.get(&(TABLE,d.key(a.id(),bond)));
    if lot.held {
        let raw=pointer.ok_or(bad)?;
        let (actual,owner)=crate::palw_bmr1::duty_pointer(&d.key(a.id(),bond),raw)?;
        if actual!=(bond,lot.index) || owner!=(d.tag(),a.id()) || route.duty_lot_owners.get(&actual)!=Some(&owner){return Err(bad.into())}
    }else if pointer.is_some() || route.duty_lot_owners.contains_key(&(bond,lot.index)){return Err(bad.into())}
    Ok(lot)
}
// Minimal replay reservations are fresh, dedicated to a single signed
// assignment. A debit increments their sequence once, then the eventual
// release increments it once more, even when no collateral remains.
pub(super) fn check_reviewer_debit(
    lot: Lot, amount: u64, actor: &crate::palw_minimal_review_v1::court::IndividualWorkFaultV1,
    receipt: &qf1::RecoveryReceipt,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_minimal_review_v1::court::WorkFaultActorV1;
    let expected = match actor.actor {
        WorkFaultActorV1::G14 => Purpose::Panel,
        WorkFaultActorV1::GateC => Purpose::GateC,
        WorkFaultActorV1::Miner => return Err(INVALID),
    };
    let left = amount.checked_sub(receipt.principal_debit).ok_or(INVALID)?;
    if lot.purpose != expected || lot.owner != actor.operator || lot.funding != actor.responsibility_source
        || lot.index != actor.liability_lot || lot.liability_until.is_some()
        || receipt.funding != lot.funding || receipt.lot != lot.index || receipt.claim != actor.claim
        || receipt.case != actor.fault || receipt.decision != receipt.evidence_case
        || receipt.cap != amount || receipt.opening_sequence != 0 || receipt.remaining_reserve().is_none()
        || lot.sequence != u64::from(receipt.principal_debit > 0) + u64::from(!lot.held)
        || lot.remaining != if lot.held { left } else { 0 }
    {
        return Err(INVALID);
    }
    Ok(())
}

/// Called only after native Court has no timely pending obligations. Timeout
/// replacement alone keeps the old lot held because the old role remains liable.
pub(in crate::palw_state_v2) fn release(
    b:&mut TransitionBuilder<'_>,a:&MinimalAllocationV1,c:&MinimalCandidateV1,amount:u64,
)->Result<(),PalwStateV2Error>{
    let lot=check(&b.state,a,c,amount).map_err(|_|INVALID)?;
    if !lot.held {return Ok(())}
    let d=duty(a.role);
    let pointer = d.key(a.id(), c.responsibility_source);
    if lot.remaining == 0 {
        // The verified Court debit already reduced both the source and
        // panel balance. Only the holder and exact pointer remain live.
        return close_collected(b, lot, pointer);
    }
    move_hold(b,c.model,c.responsibility_source,d.purpose(),pointer,lot.remaining,false)?;
    panel_v2::change_balance(b,c.responsibility_source,false,lot.remaining)
}

fn close_collected(b: &mut TransitionBuilder<'_>, lot: Lot, pointer: Vec<u8>) -> Result<(), PalwStateV2Error> {
    if !lot.held || lot.remaining != 0 || lot.sequence != 1 {
        return Err(INVALID);
    }
    let closed = Lot { held: false, sequence: lot.sequence.checked_add(1).ok_or(INVALID)?, ..lot };
    b.write_kernel_row_encoded_v1(TABLE, &lot_key(lot.funding, lot.index), Some(&closed))?;
    b.write_kernel_row(TABLE, pointer, None)
}
