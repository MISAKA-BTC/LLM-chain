//! The signed response and reference use one pair of reservations. BMR can
//! retain both after Court closure until the original supplier duty expires.
//! A released outpoint can subsequently belong to a different Claim.
mod selected;
use super::*;
use crate::palw_state_v2::bmr1::Duty;
use crate::{palw_kernel_route_v1::PalwKernelRouteStateV1, tx::TransactionOutpoint};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent minimal Court supplier reservations")
}

// Called only for a Fast Court. Older Fast sources keep their own contract.
pub(in crate::palw_state_v2) fn minimal_source(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<bool> {
    let source = crate::palw_state_v2::gc2_original_receipt::read_source(route, claim)?.ok_or_else(invalid)?;
    Ok(source.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION)
}

pub(in crate::palw_state_v2) fn pair(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    require_held: bool,
) -> io::Result<(SupplierTerms, SupplierFunding)> {
    let terms: SupplierTerms = route.aux_row(TABLE, &public_key(SUPPLIER_TERMS, claim)).ok_or_else(invalid)?;
    let mut funding: SupplierFunding = route.aux_row(TABLE, &public_key(SUPPLIER_FUNDING, claim)).ok_or_else(invalid)?;
    let pending: u64 = route.aux_row(TABLE, &public_key(MATERIAL_PENDING, claim)).ok_or_else(invalid)?;
    let remaining: u64 = route.aux_row(TABLE, &public_key(SUPPLIER_FEE_REMAINING, claim)).ok_or_else(invalid)?;
    if !funding.reuse_response_change
        || funding.total_fee().is_none_or(|fee| fee > terms.maximum_total_fee)
        || remaining > terms.maximum_total_fee
        || funding.inputs.contains(&terms.bond.0)
    {
        return Err(invalid());
    }
    let owned = |point| -> io::Result<bool> {
        Ok(route.aux.get(&(TABLE, supplier_input_key(point))).map(|v| borsh::from_slice::<Hash64>(v)).transpose()? == Some(claim))
    };
    if let Some(raw) = route.aux.get(&(TABLE, public_key(SUPPLIER_CHANGE, claim))) {
        let next: [TransactionOutpoint; 2] = borsh::from_slice(raw)?;
        if owned(funding.inputs[0])?
            || owned(funding.inputs[1])?
            || next[0] == next[1]
            || next.iter().any(|p| p.index != 0 || *p == terms.bond.0 || funding.inputs.contains(p))
        {
            return Err(invalid());
        }
        funding.inputs = next;
    }
    let held = owned(funding.inputs[0])?;
    // The last response may have used the entire fee allowance. Zero
    // remaining allowance does not release the two positive change outputs.
    let duty = route
        .aux
        .get(&(TABLE, Duty::Qf1Supplier.key(claim, terms.bond)))
        .map(|raw| borsh::from_slice::<(PalwBondKeyV2, u64)>(raw))
        .transpose()?;
    if held != owned(funding.inputs[1])? || (require_held || pending != 0) && !held || duty != held.then_some((terms.bond, terms.lot))
    {
        return Err(invalid());
    }
    Ok((terms, funding))
}

// Visit the live index only. The key uses a big-endian output index,
// unlike the Borsh encoding of the outpoint in the signed pair.
fn visit_held(
    route: &PalwKernelRouteStateV1,
    minimal: impl Fn(Hash64) -> io::Result<bool>,
    mut visit: impl FnMut(TransactionOutpoint),
) -> io::Result<()> {
    for ((table, key), raw) in route.aux.range((TABLE, SUPPLIER_INPUT_OWNER.to_vec())..) {
        if *table != TABLE || !key.starts_with(SUPPLIER_INPUT_OWNER) {
            break;
        }
        let owner: Hash64 = borsh::from_slice(raw)?;
        if !minimal(owner)? {
            continue;
        }
        // The reply builder's quote may already be exhausted. Custody
        // continues until the duty and both owner rows actually clear.
        let (_, current) = pair(route, owner, true)?;
        let point = current.inputs.into_iter().find(|&p| supplier_input_key(p) == *key).ok_or_else(invalid)?;
        visit(point);
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Exclude dedicated Minimal GC2 response coins from general funding.
    /// The authorized holder resolves its pair separately against this tip.
    /// Callers must discard the entire projection on a failed lookup.
    pub fn visit_minimal_supplier_locks(&self, visit: impl FnMut(TransactionOutpoint)) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        visit_held(route, |claim| crate::palw_state_v2::court6h::is_minimal_court(route, claim), visit)
    }
}

pub(super) fn release_pair(state: &PalwChainStateV2, claim: Hash64) -> io::Result<SupplierFunding> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let (terms, funding) = pair(route, claim, true)?;
    if route.aux_row::<u64>(TABLE, &public_key(MATERIAL_PENDING, claim)) != Some(0)
        || state.qf1_supplier_liability(claim).is_none_or(|(_, bond, lot)| (bond, lot) != (terms.bond, terms.lot))
    {
        return Err(invalid());
    }
    Ok(funding)
}

pub(in crate::palw_state_v2) fn is_owner_key(key: &[u8]) -> bool {
    key.starts_with(SUPPLIER_INPUT_OWNER)
}

// Check the selected side of a reversible edge. A released input can have a
// different owner on a later edge. Include both owners when checking a swap.
pub(in crate::palw_state_v2) fn touched(key: &[u8], old: Option<&[u8]>, new: Option<&[u8]>) -> io::Result<[Option<Hash64>; 2]> {
    if crate::palw_bmr1::is_duty_pointer(TABLE, key)
        && let Some(raw) = old.or(new)
    {
        let ((bond, _), (_, claim)) = crate::palw_bmr1::duty_pointer(key, raw)?;
        return Ok([(Duty::Qf1Supplier.key(claim, bond) == key).then_some(claim), None]);
    }
    if is_owner_key(key) {
        if key.len() != SUPPLIER_INPUT_OWNER.len() + 68 {
            return Err(invalid());
        }
        return Ok([old.map(borsh::from_slice).transpose()?, new.map(borsh::from_slice).transpose()?]);
    }
    for prefix in [SUPPLIER_FUNDING, SUPPLIER_CHANGE, SUPPLIER_FEE_REMAINING, SUPPLIER_TERMS, MATERIAL_PENDING] {
        if let Some(raw) = key.strip_prefix(prefix.as_slice()) {
            return Ok([Some(Hash64::from_bytes(raw.try_into().map_err(|_| invalid())?)), None]);
        }
    }
    Ok([None, None])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::material_supplier::AttributionPolicy;

    pub(super) fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    pub(super) fn point(i: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(h(i), 0)
    }

    pub(super) fn fixture() -> PalwKernelRouteStateV1 {
        let mut route = PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(7), h(8)),
            None,
            Default::default(),
        );
        let terms =
            SupplierTerms { bond: PalwBondKeyV2(point(2)), lot: 7, principal: 100, maximum_total_fee: 11, max_until_exclusive: 1000 };
        let funding = SupplierFunding {
            attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 1, protected_pair_mass: 2, relay_sompi_per_kg: 1 },
            inputs: [point(3), point(4)],
            fees: [5, 6],
            reuse_response_change: true,
        };
        for (prefix, raw) in [
            (SUPPLIER_TERMS, borsh::to_vec(&terms).unwrap()),
            (MATERIAL_PENDING, borsh::to_vec(&0u64).unwrap()),
            (SUPPLIER_FUNDING, borsh::to_vec(&funding).unwrap()),
            (SUPPLIER_FEE_REMAINING, borsh::to_vec(&11u64).unwrap()),
        ] {
            route.aux.insert((TABLE, public_key(prefix, h(1))), raw);
        }
        route.aux.insert((TABLE, Duty::Qf1Supplier.key(h(1), terms.bond)), borsh::to_vec(&(terms.bond, terms.lot)).unwrap());
        for p in funding.inputs {
            route.aux.insert((TABLE, supplier_input_key(p)), borsh::to_vec(&h(1)).unwrap());
        }
        route
    }

    #[test]
    fn exhausted_supplier_fee_keeps_both_change_outputs_until_release_and_restores_the_original_pair() {
        let mut route = fixture();
        let initial = [point(3), point(4)];
        let change = [point(5), point(6)];
        let fee = (TABLE, public_key(SUPPLIER_FEE_REMAINING, h(1)));
        let current = (TABLE, public_key(SUPPLIER_CHANGE, h(1)));
        assert_eq!(pair(&route, h(1), true).unwrap().1.inputs, initial);
        route.aux.insert(fee.clone(), borsh::to_vec(&0u64).unwrap());
        route.aux.insert(current.clone(), borsh::to_vec(&change).unwrap());
        for p in change {
            route.aux.insert((TABLE, supplier_input_key(p)), borsh::to_vec(&h(1)).unwrap());
        }
        assert!(pair(&route, h(1), true).is_err());
        for p in initial {
            route.aux.remove(&(TABLE, supplier_input_key(p)));
        }
        assert_eq!(pair(&route, h(1), true).unwrap().1.inputs, change);
        route.aux.remove(&(TABLE, supplier_input_key(change[0])));
        assert!(pair(&route, h(1), false).is_err());
        route.aux.remove(&(TABLE, supplier_input_key(change[1])));
        assert!(pair(&route, h(1), true).is_err());
        assert!(pair(&route, h(1), false).is_err());
        let pointer = (TABLE, Duty::Qf1Supplier.key(h(1), PalwBondKeyV2(point(2))));
        let duty = route.aux.remove(&pointer).unwrap();
        assert_eq!(touched(&pointer.1, Some(&duty), None).unwrap(), [Some(h(1)), None]);
        pair(&route, h(1), false).unwrap();
        let foreign = borsh::to_vec(&h(99)).unwrap();
        route.aux.insert((TABLE, supplier_input_key(change[0])), foreign.clone());
        pair(&route, h(1), false).unwrap();
        let owner = borsh::to_vec(&h(1)).unwrap();
        assert_eq!(touched(&supplier_input_key(change[0]), Some(&owner), Some(&foreign)).unwrap(), [Some(h(1)), Some(h(99))]);
        route.aux.remove(&(TABLE, supplier_input_key(change[0])));
        route.aux.remove(&current);
        route.aux.insert(pointer, duty);
        route.aux.insert(fee, borsh::to_vec(&11u64).unwrap());
        for p in initial {
            route.aux.insert((TABLE, supplier_input_key(p)), owner.clone());
        }
        assert_eq!(pair(&route, h(1), true).unwrap().1.inputs, initial);
    }

    #[test]
    fn supplier_selection_tracks_both_live_outputs_even_when_no_quote_remains() {
        let mut route = fixture();
        let current = [TransactionOutpoint::new(h(91), 0x01020304), point(7)];
        let mut grant: SupplierFunding = route.aux_row(TABLE, &public_key(SUPPLIER_FUNDING, h(1))).unwrap();
        for p in grant.inputs {
            route.aux.remove(&(TABLE, supplier_input_key(p)));
        }
        grant.inputs = current;
        route.aux.insert((TABLE, public_key(SUPPLIER_FUNDING, h(1))), borsh::to_vec(&grant).unwrap());
        route.aux.insert((TABLE, public_key(SUPPLIER_FEE_REMAINING, h(1))), borsh::to_vec(&0u64).unwrap());
        for p in current {
            route.aux.insert((TABLE, supplier_input_key(p)), borsh::to_vec(&h(1)).unwrap());
        }
        let collect = |r: &PalwKernelRouteStateV1| -> io::Result<Vec<TransactionOutpoint>> {
            let mut locks = Vec::new();
            visit_held(r, |id| Ok(id == h(1)), |p| locks.push(p))?;
            Ok(locks)
        };
        let locked = collect(&route).unwrap();
        assert_eq!(locked.len(), 2);
        assert!(current.iter().all(|p| locked.contains(p)));
        let stray = (TABLE, supplier_input_key(point(55)));
        route.aux.insert(stray.clone(), borsh::to_vec(&h(1)).unwrap());
        assert!(collect(&route).is_err());
        route.aux.insert(stray, borsh::to_vec(&h(2)).unwrap());
        assert_eq!(collect(&route).unwrap(), locked);
        route.aux.remove(&(TABLE, supplier_input_key(current[0])));
        assert!(collect(&route).is_err());
        route.aux.remove(&(TABLE, supplier_input_key(current[1])));
        route.aux.remove(&(TABLE, Duty::Qf1Supplier.key(h(1), PalwBondKeyV2(point(2)))));
        assert!(collect(&route).unwrap().is_empty());
    }

    #[test]
    fn pending_material_still_needs_both_inputs_and_its_original_duty() {
        let mut route = fixture();
        let pending = public_key(MATERIAL_PENDING, h(1));
        let count = borsh::to_vec(&1u64).unwrap();
        assert_eq!(touched(&pending, None, Some(&count)).unwrap(), [Some(h(1)), None]);
        route.aux.insert((TABLE, pending), count);
        pair(&route, h(1), true).unwrap();
        route.aux.remove(&(TABLE, Duty::Qf1Supplier.key(h(1), PalwBondKeyV2(point(2)))));
        for p in [point(3), point(4)] {
            route.aux.remove(&(TABLE, supplier_input_key(p)));
        }
        assert!(pair(&route, h(1), false).is_err());
    }

    #[test]
    fn broken_or_absent_supplier_funding_never_becomes_an_unfunded_release() {
        let mut route = fixture();
        let current = (TABLE, public_key(SUPPLIER_CHANGE, h(1)));
        route.aux.insert(current.clone(), vec![0xff]);
        assert!(pair(&route, h(1), false).is_err());
        route.aux.remove(&current);
        route.aux.remove(&(TABLE, public_key(SUPPLIER_FUNDING, h(1))));
        assert!(pair(&route, h(1), false).is_err());
    }
}
