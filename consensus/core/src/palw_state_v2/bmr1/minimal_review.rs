//! Selected minimal-review lots share the existing ordinary exposure owner.
//! No population-wide pool is reserved and no replacement debits a prior actor.
use super::*;
use crate::palw_minimal_review_v1::{MinimalAllocationV1, MinimalCandidateV1, ReviewRoleV1};
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("minimal review role liability differs from native lot");
fn duty(role: ReviewRoleV1) -> Duty {
    match role {
        ReviewRoleV1::G14 => Duty::Gc2G14,
        ReviewRoleV1::GateC => Duty::Gc2GateC,
    }
}
pub(in crate::palw_state_v2) fn available(
    b: &TransitionBuilder<'_>,
    candidate: &MinimalCandidateV1,
    amount: u64,
    daa: u64,
) -> Result<bool, PalwStateV2Error> {
    let Some(backing) = b.state.bond(&candidate.responsibility_source) else { return Ok(false) };
    Ok(backing.operator_id == candidate.operator_id
        && palw_bond_may_take_work_v2(backing, b.params.min_collateral_sompi)
        && palw_bond_may_judge_class_v2(backing, &candidate.model)
        && b.gate_room(&candidate.responsibility_source, daa, PalwRcoreGateV1::Work)? >= u128::from(amount))
}
pub(in crate::palw_state_v2) fn next_index(state: &PalwChainStateV2, bond: PalwBondKeyV2) -> Result<u64, PalwStateV2Error> {
    state.bmr1_source_checked_v1(bond)?.map_or(0, |s| s.sequence).checked_add(1).ok_or(INVALID)
}
pub(in crate::palw_state_v2) fn reserve(
    b: &mut TransitionBuilder<'_>,
    a: &MinimalAllocationV1,
    c: &MinimalCandidateV1,
    amount: u64,
) -> Result<(), PalwStateV2Error> {
    if amount == 0
        || a.responsibility_source != c.responsibility_source
        || Some(c.panel_id) != a.selected()
        || a.liability_lot != next_index(&b.state, c.responsibility_source)?
        || !available(b, c, amount, a.accepted.daa_score)?
    {
        return Err(INVALID);
    }
    let d = duty(a.role);
    move_hold(b, c.model, c.responsibility_source, d.purpose(), d.key(a.id(), c.responsibility_source), amount, true)?;
    panel_v2::change_balance(b, c.responsibility_source, true, amount)?;
    check(&b.state, a, c, amount).map_err(|_| INVALID)?;
    Ok(())
}
pub(in crate::palw_state_v2) fn check(
    state: &PalwChainStateV2,
    a: &MinimalAllocationV1,
    c: &MinimalCandidateV1,
    amount: u64,
) -> std::io::Result<Lot> {
    let route = state.kernel_route.as_ref().ok_or(std::io::ErrorKind::InvalidData)?;
    check_route(route, a, c, amount)
}
pub(in crate::palw_state_v2) fn check_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    a: &MinimalAllocationV1,
    c: &MinimalCandidateV1,
    amount: u64,
) -> std::io::Result<Lot> {
    let bad = std::io::ErrorKind::InvalidData;
    let d = duty(a.role);
    let bond = c.responsibility_source;
    let lot: Lot = route.aux_row(TABLE, &lot_key(bond, a.liability_lot)).ok_or(bad)?;
    let source: Source = route.aux_row(TABLE, &source_key(bond)).ok_or(bad)?;
    if a.responsibility_source != bond
        || lot.funding != bond
        || lot.index != a.liability_lot
        || lot.owner != c.operator_id
        || lot.model != c.model
        || lot.purpose != d.purpose()
        || lot.remaining > amount
        || source.funding != bond
        || source.owner != c.operator_id
        || source.sequence < lot.index
    {
        return Err(bad.into());
    }
    let pointer = route.aux.get(&(TABLE, d.key(a.id(), bond)));
    if lot.held {
        let raw = pointer.ok_or(bad)?;
        let (actual, owner) = crate::palw_bmr1::duty_pointer(&d.key(a.id(), bond), raw)?;
        if actual != (bond, lot.index) || owner != (d.tag(), a.id()) || route.duty_lot_owners.get(&actual) != Some(&owner) {
            return Err(bad.into());
        }
    } else if pointer.is_some() {
        return Err(bad.into());
    }
    Ok(lot)
}
/// Called only after native Court has no timely pending obligations. Timeout
/// replacement alone keeps the old lot held because the old role remains liable.
pub(in crate::palw_state_v2) fn release(
    b: &mut TransitionBuilder<'_>,
    a: &MinimalAllocationV1,
    c: &MinimalCandidateV1,
    amount: u64,
) -> Result<(), PalwStateV2Error> {
    let lot = check(&b.state, a, c, amount).map_err(|_| INVALID)?;
    if !lot.held {
        return Ok(());
    }
    let d = duty(a.role);
    move_hold(b, c.model, c.responsibility_source, d.purpose(), d.key(a.id(), c.responsibility_source), lot.remaining, false)?;
    panel_v2::change_balance(b, c.responsibility_source, false, lot.remaining)
}
