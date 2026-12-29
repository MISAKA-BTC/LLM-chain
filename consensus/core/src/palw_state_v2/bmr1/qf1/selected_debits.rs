//! Follow the same original role pointers as collect_roles. This is a
//! bounded lookup even when a claimant has a long history of other cases.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "selected Court debit differs from the retained contract")
}

pub(in crate::palw_state_v2) fn first_court_debits(
    route: &Route,
    claim: Hash64,
    original: Hash64,
    decision_daa: u64,
) -> io::Result<Vec<(Hash64, Hash64, RecoveryReceipt)>> {
    let mut entries = Vec::with_capacity(2);
    for role in [MINER, PANEL] {
        let Some(bytes) = route.aux.get(&(TABLE, row(role, claim.as_byte_slice()))) else {
            if role == MINER {
                return Err(invalid());
            }
            continue;
        };
        let c: Contract = borsh::from_slice(bytes)?;
        let id = offence_id(claim, role, c);
        if c.block != original {
            return Err(invalid());
        }
        let Some(r) = recovery_from_route(route, id)? else {
            // The original collector cannot manufacture a liability past
            // the role's own deadline, even within a later public window.
            if decision_daa < c.deadline {
                return Err(invalid());
            }
            continue;
        };
        if (r.funding, r.lot, r.cap) != (c.bond, c.index, c.cap) || r.filing_daa >= c.deadline {
            return Err(invalid());
        }
        entries.push((id, c.operator, r));
    }
    Ok(entries)
}

pub(in crate::palw_state_v2) fn check_court_debit(
    state: &PalwChainStateV2,
    id: Hash64,
    owner: Hash64,
    daa: u64,
    r: &RecoveryReceipt,
    reserved: u64,
) -> Result<(), PalwStateV2Error> {
    let consumed = state.consumed_offence(&id).ok_or(INVALID)?;
    let lot = state.bmr1_lot_checked_v1(r.funding, r.lot)?.ok_or(INVALID)?;
    let pending = state.reward_pending(&id);
    if consumed.claim_id != r.claim
        || consumed.accused != r.funding.0
        || consumed.amount != r.cap
        || consumed.collected != r.principal_debit
        || consumed.accepted_daa != daa
        || lot.owner != owner
        || lot.sequence < r.opening_sequence
        || r.principal_debit > 0 && lot.sequence == r.opening_sequence
        || !matches!(
            (consumed.kind, lot.purpose),
            (PalwOffenceKindV1::ExecutorRefuted, Purpose::Mining)
                | (PalwOffenceKindV1::PanelFalseValidV2, Purpose::Panel | Purpose::GateC)
        )
        || pending.map_or(0, |p| p.amount) != reserved
        || pending.is_some_and(|p| p.amount == 0 || p.evidence_id != r.evidence)
    {
        return Err(INVALID);
    }
    accounting::check_disbursement(state, id, r.awarded, r.finder_output, None)
}

/// Resolve the original *response* liability independently of the current
/// input owner.  A released lot cannot establish a new hold.
pub(in crate::palw_state_v2) fn supplier_origin(
    route: &Route,
    claim: Hash64,
    block: Hash64,
    deadline: u64,
    terms: crate::palw_tb1::material_supplier::SupplierTerms,
) -> io::Result<(Hash64, bool)> {
    let c: Contract = route.aux_row(TABLE, &row(SUPPLIER, claim.as_byte_slice())).ok_or_else(invalid)?;
    let lot: Lot = route.aux_row(TABLE, &lot_key(c.bond, c.index)).ok_or_else(invalid)?;
    let pointer = route
        .aux
        .get(&(TABLE, Duty::Qf1Supplier.key(claim, c.bond)))
        .map(|raw| borsh::from_slice::<(PalwBondKeyV2, u64)>(raw))
        .transpose()?;
    if (c.block, c.deadline, c.bond, c.index, c.cap) != (block, deadline, terms.bond, terms.lot, terms.principal)
        || (lot.funding, lot.index, lot.model, lot.owner) != (c.bond, c.index, c.model, c.operator)
        || lot.purpose != Purpose::CommonService
        || lot.remaining > c.cap
        || !lot.held && lot.remaining != 0
        || pointer != lot.held.then_some((c.bond, c.index))
    {
        return Err(invalid());
    }
    Ok((offence_id(claim, SUPPLIER, c), lot.held))
}

#[cfg(test)]
mod supplier_tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_tb1::material_supplier::SupplierTerms, tx::TransactionOutpoint,
    };

    #[test]
    fn selected_supplier_origin_survives_release_but_never_changes_role_principal_or_deadline() {
        let h = Hash64::from_u64_word;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let claim = h(3);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(4), 0));
        let c = Contract {
            block: h(5),
            execution: h(6),
            model: h(7),
            profile: h(8),
            actor: h(9),
            operator: h(9),
            payout_at_acceptance: h(10),
            bond,
            index: 1,
            cap: 50,
            deadline: 100,
        };
        let terms = SupplierTerms { bond, lot: 1, principal: 50, maximum_total_fee: 11, max_until_exclusive: 100 };
        let mut lot = Lot {
            funding: bond,
            owner: c.operator,
            index: c.index,
            model: c.model,
            purpose: Purpose::CommonService,
            remaining: c.cap,
            liability_until: None,
            held: true,
            sequence: 0,
        };
        let pointer = (TABLE, Duty::Qf1Supplier.key(claim, bond));
        let principal = (TABLE, lot_key(bond, c.index));
        route.aux.insert((TABLE, row(SUPPLIER, claim.as_byte_slice())), borsh::to_vec(&c).unwrap());
        route.aux.insert(principal.clone(), borsh::to_vec(&lot).unwrap());
        assert!(supplier_origin(&route, claim, c.block, 100, terms).is_err());
        route.aux.insert(pointer.clone(), borsh::to_vec(&(bond, c.index)).unwrap());
        let id = offence_id(claim, SUPPLIER, c);
        assert_eq!(supplier_origin(&route, claim, c.block, 100, terms).unwrap(), (id, true));
        assert!(supplier_origin(&route, claim, c.block, 99, terms).is_err());
        assert!(supplier_origin(&route, claim, c.block, 100, SupplierTerms { principal: 51, ..terms }).is_err());
        lot.remaining = 0;
        lot.held = false;
        lot.sequence += 1;
        route.aux.insert(principal.clone(), borsh::to_vec(&lot).unwrap());
        assert!(supplier_origin(&route, claim, c.block, 100, terms).is_err());
        route.aux.remove(&pointer);
        assert_eq!(supplier_origin(&route, claim, c.block, 100, terms).unwrap(), (id, false));
        lot.purpose = Purpose::GateC;
        route.aux.insert(principal, borsh::to_vec(&lot).unwrap());
        assert!(supplier_origin(&route, claim, c.block, 100, terms).is_err());
    }
}
