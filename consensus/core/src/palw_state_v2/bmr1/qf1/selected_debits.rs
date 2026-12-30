//! Follow the same original role pointers as collect_roles. This is a
//! bounded lookup even when a claimant has a long history of other cases.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "selected Court debit differs from the retained contract")
}

impl PalwChainStateV2 {
    /// Pre-disclosure upper bound only. Reopen the actual claim or seat
    /// pointer and run the native recovery plan on copies. The accepting
    /// collector still deducts every other commitment at its own point.
    pub(in crate::palw_state_v2) fn gc2_possible_finder_v3(
        &self,
        claim: Hash64,
        evidence: Hash64,
        offence: Hash64,
        pointer: Hash64,
        model: Hash64,
        operator: Hash64,
        grant: CourtLot,
    ) -> io::Result<bool> {
        let CourtLot { duty, bond, index, maximum } = grant;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let lot = self.bmr1_lot_checked_v1(bond, index).map_err(io::Error::other)?.ok_or_else(invalid)?;
        if !matches!(duty, Duty::Qf1Miner | Duty::Qf1Panel | Duty::Gc2GateC)
            || lot.purpose != duty.purpose()
            || lot.owner != operator
            || lot.model != model
            || maximum == 0
            || matches!(duty, Duty::Gc2GateC) && (!lot.held || lot.remaining != maximum)
        {
            return Err(invalid());
        }
        // A retired mining lot can leave the original contract behind.
        // Its bond need not still exist and cannot fund another award.
        if lot.remaining == 0 {
            return Ok(false);
        }
        if !lot.held
            || route.duty_lot_owners.get(&(bond, index)) != Some(&(duty.tag(), pointer))
            || route.aux_row::<(PalwBondKeyV2, u64)>(TABLE, &duty.key(pointer, bond)) != Some((bond, index))
        {
            return Err(invalid());
        }
        let source = self.bmr1_source_checked_v1(bond).map_err(io::Error::other)?.ok_or_else(invalid)?;
        let backing = self.bond(&bond).ok_or_else(invalid)?;
        let debit = source.collectible(lot, backing.collateral).map_err(|_| invalid())?.min(maximum);
        if debit == 0 {
            return Ok(false);
        }
        let (plan, opening) = self
            .bmr1_court_recovery_from_owner(
                offence,
                evidence,
                claim,
                pointer,
                model,
                operator,
                lot.purpose,
                maximum,
                &[CourtLot { maximum: debit, ..grant }],
            )
            .map_err(|_| invalid())?;
        let (_, _, _, split) = opening.collect(&plan, source, lot, lot.sequence, debit).map_err(|_| invalid())?;
        Ok(split.finder_reserve != 0)
    }

    pub(in crate::palw_state_v2) fn gc2_precommit_roles_v3(
        &self,
        claim: Hash64,
        original: Hash64,
        evidence: Hash64,
        daa: u64,
    ) -> io::Result<Vec<Hash64>> {
        let mut keys = Vec::with_capacity(2);
        for role in [MINER, PANEL] {
            let Some(c) = read::<Contract>(self, row(role, claim.as_byte_slice())).map_err(io::Error::other)? else {
                if role == MINER {
                    return Err(invalid());
                }
                continue;
            };
            if c.block != original {
                return Err(invalid());
            }
            // A fresh commitment must precede filing, and collect_roles
            // requires filing strictly before the original role deadline.
            // Deferred settlement protects only an already timely filing.
            if daa.checked_add(1).is_none_or(|earliest| earliest >= c.deadline) {
                continue;
            }
            let id = offence_id(claim, role, c);
            let grant = CourtLot { duty: duty(role).map_err(io::Error::other)?, bond: c.bond, index: c.index, maximum: c.cap };
            if self.gc2_possible_finder_v3(claim, evidence, id, claim, c.model, c.operator, grant)? {
                keys.push(id);
            }
        }
        Ok(keys)
    }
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
    fn paid_precommit_uses_each_live_role_deadline_and_the_collectible_remainder() {
        let h = Hash64::from_u64_word;
        let claim = h(3);
        let mut state = PalwChainStateV2::genesis();
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, row(FINDER40, claim.as_byte_slice())), borsh::to_vec(&(1u64, 2u64)).unwrap());
        let mut roles = Vec::new();
        for (role, end) in [(MINER, 20), (PANEL, 25)] {
            let operator = h(100 + u64::from(role));
            let bond = PalwBondKeyV2(TransactionOutpoint::new(operator, 0));
            state.bonds.insert(
                bond,
                PalwBondStateV2 {
                    pubkey: vec![],
                    operator_id: operator,
                    collateral: 100,
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 0,
                    payout_payload: operator,
                    capable_classes: Default::default(),
                },
            );
            let c = Contract {
                block: h(4),
                execution: h(5),
                model: h(6),
                profile: h(7),
                actor: operator,
                operator,
                payout_at_acceptance: operator,
                bond,
                index: 1,
                cap: 40,
                deadline: end,
            };
            let d = duty(role).unwrap();
            let source = Source { funding: bond, owner: operator, reserved: 100, sequence: 2 };
            let lot = Lot {
                funding: bond,
                owner: operator,
                index: 1,
                model: c.model,
                purpose: d.purpose(),
                remaining: 40,
                liability_until: None,
                held: true,
                sequence: 0,
            };
            let pointer = (TABLE, d.key(claim, bond));
            let raw = borsh::to_vec(&(bond, 1u64)).unwrap();
            route.update_bmr1_indexes(&pointer, Some(&raw)).unwrap();
            route.aux.insert(pointer, raw);
            route.aux.insert((TABLE, row(role, claim.as_byte_slice())), borsh::to_vec(&c).unwrap());
            route.aux.insert((TABLE, source_key(bond)), borsh::to_vec(&source).unwrap());
            route.aux.insert((TABLE, lot_key(bond, 1)), borsh::to_vec(&lot).unwrap());
            roles.push((bond, offence_id(claim, role, c)));
        }
        state.kernel_route = Some(route);
        let keys = |state: &PalwChainStateV2, now| state.gc2_precommit_roles_v3(claim, h(4), h(9), now);
        let (miner, panel) = (roles[0], roles[1]);
        assert_eq!(keys(&state, 18).unwrap(), [miner.1, panel.1]);
        assert_eq!(keys(&state, 19).unwrap(), [panel.1]);
        assert!(keys(&state, 24).unwrap().is_empty());
        assert!(keys(&state, u64::MAX).unwrap().is_empty());
        assert!(state.gc2_precommit_roles_v3(claim, h(99), h(9), 18).is_err());
        // The other lot owns 60. Two collectible units have no finder
        // share at 40%, while the third yields one unit for this role.
        let original = state.clone();
        for (collateral, expected) in [(60, vec![panel.1]), (62, vec![panel.1]), (63, vec![miner.1, panel.1])] {
            state.bonds.get_mut(&miner.0).unwrap().collateral = collateral;
            assert_eq!(keys(&state, 18).unwrap(), expected);
        }
        state.kernel_route.as_mut().unwrap().duty_lot_owners.remove(&(miner.0, 1));
        assert!(keys(&state, 18).is_err());
        assert_eq!(keys(&original, 18).unwrap(), [miner.1, panel.1]);
        let lot = original.bmr1_lot(miner.0, 1).unwrap();
        assert_eq!(lot.remaining, 40);
        let mut retired = original.clone();
        retired.bonds.remove(&miner.0);
        assert!(keys(&retired, 18).is_err());
        let route = retired.kernel_route.as_mut().unwrap();
        let closed = Lot { remaining: 0, sequence: 1, ..lot };
        route.aux.insert((TABLE, lot_key(miner.0, 1)), borsh::to_vec(&closed).unwrap());
        let remaining = Source { funding: miner.0, owner: lot.owner, reserved: 60, sequence: 2 };
        route.aux.insert((TABLE, source_key(miner.0)), borsh::to_vec(&remaining).unwrap());
        assert_eq!(keys(&retired, 18).unwrap(), [panel.1]);
    }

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
