//! Checked BMR1 row reads for an already authenticated native state.
//! Absence of an individual row is distinct from corrupt bytes or identity.
//! This does not authorize a new enrollment, reserve resources, or authenticate
//! the historical state; callers keep that exact-point native owner separately.
use super::*;

impl PalwChainStateV2 {
    pub fn bmr1_source_checked_v1(&self, bond: PalwBondKeyV2) -> Result<Option<Source>, PalwStateV2Error> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, source_key(bond)))) else {
            return Ok(None);
        };
        let invalid = PalwStateV2Error::DeltaMismatch;
        let source: Source = borsh::from_slice(raw).map_err(|_| invalid("invalid BMR1 funding source bytes"))?;
        if source.funding != bond || self.bond(&bond).is_some_and(|backing| source.owner != backing.operator_id) {
            return Err(invalid("BMR1 funding source identity differs"));
        }
        // Historical rows can outlive their funding bond. Absence does not
        // authenticate spendable collateral: new holds must separately require
        // the actual native bond (and funding UTXO) before using this row.
        // reserved may exceed net collateral after a legitimate prior slash.
        // Source::collectible preserves the other lots in that state. A reader
        // must not silently reject it or reset reserved to zero.
        Ok(Some(source))
    }

    pub fn bmr1_lot_checked_v1(&self, bond: PalwBondKeyV2, index: u64) -> Result<Option<Lot>, PalwStateV2Error> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, lot_key(bond, index)))) else {
            return Ok(None);
        };
        let invalid = PalwStateV2Error::DeltaMismatch;
        let lot: Lot = borsh::from_slice(raw).map_err(|_| invalid("invalid BMR1 liability lot bytes"))?;
        let source = self.bmr1_source_checked_v1(bond)?.ok_or(invalid("BMR1 liability lot has no funding source"))?;
        if index == 0
            || lot.funding != bond
            || lot.index != index
            || lot.owner != source.owner
            || lot.index > source.sequence
            || lot.remaining > source.reserved
        {
            return Err(invalid("BMR1 liability lot identity or reserved balance differs"));
        }
        Ok(Some(lot))
    }

    /// Resolve a real native duty pointer, its unique owner index, source and
    /// lot together. This is the old GateCAttestor duty, not an automatic GC2
    /// Panel enrollment or a substitute for the new shared-role plan.
    pub fn bmr1_gate_c_lot_checked_v1(&self, claim: Hash64, verifier: PalwBondKeyV2) -> Result<Option<Lot>, PalwStateV2Error> {
        let pointer = Duty::GateCAttestor.key(claim, verifier);
        let Some(route) = self.kernel_route.as_ref() else {
            return Ok(None);
        };
        let Some(raw) = route.aux.get(&(TABLE, pointer.clone())) else {
            return Ok(None);
        };
        let invalid = PalwStateV2Error::DeltaMismatch;
        let ((bond, index), owner) =
            crate::palw_bmr1::duty_pointer(&pointer, raw).map_err(|_| invalid("invalid BMR1 Gate C duty pointer"))?;
        if bond != verifier || route.duty_lot_owners.get(&(bond, index)) != Some(&owner) {
            return Err(invalid("BMR1 Gate C lot belongs to another duty"));
        }
        let lot = self.bmr1_lot_checked_v1(bond, index)?.ok_or(invalid("BMR1 Gate C duty lot is missing"))?;
        if lot.purpose != Purpose::GateC {
            return Err(invalid("BMR1 Gate C duty purpose differs"));
        }
        Ok(Some(lot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn state() -> (PalwChainStateV2, PalwBondKeyV2) {
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 0));
        let mut state = PalwChainStateV2::genesis();
        state.bonds.insert(
            bond,
            PalwBondStateV2 {
                pubkey: vec![],
                operator_id: id(2),
                collateral: 100,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 0,
                payout_payload: id(2),
                capable_classes: Default::default(),
            },
        );
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(3), id(4)), None, Default::default()));
        (state, bond)
    }
    fn source(bond: PalwBondKeyV2) -> Source {
        Source { funding: bond, owner: id(2), reserved: 30, sequence: 1 }
    }
    fn put_source(state: &mut PalwChainStateV2, bond: PalwBondKeyV2, source: Source) {
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, source_key(bond)), borsh::to_vec(&source).unwrap());
    }
    #[test]
    fn bmr1_checked_source_does_not_replace_corruption_with_empty_reservation() {
        let (mut state, bond) = state();
        assert_eq!(state.bmr1_source_checked_v1(bond).unwrap(), None);
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, source_key(bond)), vec![0]);
        assert!(state.bmr1_source_checked_v1(bond).is_err());
        let mut row = source(bond);
        row.owner = id(9);
        put_source(&mut state, bond, row);
        assert!(state.bmr1_source_checked_v1(bond).is_err());
    }
    #[test]
    fn bmr1_checked_source_keeps_closed_history_without_recreating_a_bond() {
        let (mut state, bond) = state();
        let row = Source { reserved: 0, ..source(bond) };
        put_source(&mut state, bond, row);
        state.bonds.remove(&bond);
        assert_eq!(state.bmr1_source_checked_v1(bond).unwrap(), Some(row));
        assert!(state.bond(&bond).is_none());
    }
    #[test]
    fn bmr1_checked_source_preserves_nominal_lots_after_a_prior_slash() {
        let (mut state, bond) = state();
        let row = Source { reserved: 120, ..source(bond) };
        put_source(&mut state, bond, row);
        assert_eq!(state.bmr1_source_checked_v1(bond).unwrap(), Some(row));
        assert!(row.reserve(100, id(5), Purpose::GateC, 1, None).is_err());
    }

    #[test]
    fn priced_escrow_and_panel_preserve_prior_lots_on_conflict_and_reorg() {
        let (initial, bond) = state();
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1 { private_common_admission: true, ..Default::default() };
        let mut b = TransitionBuilder::new(&initial, &params, false, false, false, false, &extras);
        duty_exposure(&mut b, Duty::PanelSeat, id(10), id(8), bond, 30, true).unwrap();
        let panel = b.state.bmr1_lot_checked_v1(bond, 1).unwrap().unwrap();
        formula::claim_change(&mut b, bond, id(11), id(8), None, Some(20)).unwrap();
        assert_eq!(b.state.bmr1_lot_checked_v1(bond, 1).unwrap(), Some(panel));
        assert_eq!(b.state.bmr1_source_checked_v1(bond).unwrap().unwrap().reserved, 50);
        let both = b.state.clone();

        // Both ordinary writers must fail before even the first journal write.
        let regressed = Source { reserved: 0, sequence: 0, ..source(bond) };
        for source_bytes in [None, Some(vec![0]), Some(borsh::to_vec(&regressed).unwrap())] {
            let mut trial = TransitionBuilder::new(&both, &params, false, false, false, false, &extras);
            let rows = &mut trial.state.kernel_route.as_mut().unwrap().aux;
            let key = (TABLE, source_key(bond));
            if let Some(bytes) = source_bytes {
                rows.insert(key, bytes);
            } else {
                rows.remove(&key);
            }
            let damaged = trial.state.clone();
            assert!(formula::claim_change(&mut trial, bond, id(12), id(8), None, Some(5)).is_err());
            assert!(duty_exposure(&mut trial, Duty::PanelSeat, id(13), id(8), bond, 5, true).is_err());
            assert!(trial.entries.is_empty());
            assert_eq!(trial.state, damaged);
        }
        for entry in b.entries.iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.kernel_route, initial.kernel_route);
        assert_eq!(b.state.state_root(), initial.state_root());
        for entry in &b.entries {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(b.state.kernel_route, both.kernel_route);
        assert_eq!(b.state.state_root(), both.state_root());
    }

    #[test]
    fn bmr1_checked_gate_c_pointer_requires_native_unique_duty_and_funding() {
        let (mut state, bond) = state();
        let claim = id(5);
        put_source(&mut state, bond, source(bond));
        let pointer = (TABLE, Duty::GateCAttestor.key(claim, bond));
        let raw = borsh::to_vec(&(bond, 1u64)).unwrap();
        let route = state.kernel_route.as_mut().unwrap();
        route.update_bmr1_indexes(&pointer, Some(&raw)).unwrap();
        route.aux.insert(pointer, raw);
        assert!(state.bmr1_gate_c_lot_checked_v1(claim, bond).is_err());
        let lot = Lot {
            funding: bond,
            owner: id(2),
            index: 1,
            model: id(6),
            purpose: Purpose::GateC,
            remaining: 30,
            liability_until: Some(20),
            held: true,
            sequence: 0,
        };
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, lot_key(bond, 1)), borsh::to_vec(&lot).unwrap());
        assert_eq!(state.bmr1_gate_c_lot_checked_v1(claim, bond).unwrap(), Some(lot));
        state.kernel_route.as_mut().unwrap().duty_lot_owners.remove(&(bond, 1));
        assert!(state.bmr1_gate_c_lot_checked_v1(claim, bond).is_err());
    }
}
