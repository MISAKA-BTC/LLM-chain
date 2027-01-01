//! At a response tip the journal already owns the two new outputs, while
//! the UTXO pass still has to accept the corresponding old inputs. Resolve
//! both from this parent only. Do not use the next wallet fee quote here.
use super::*;
use crate::palw_state_v2::{
    gc2_protocol_profile::MinimalContract, gc2_shared_calendar::fee_lock_key, minimal_review_fee::ownership,
    moe3_award::funding_owner_key,
};
use crate::palw_tb1::panel_material::MaterialPayment;

fn lock_owner(
    route: &PalwKernelRouteStateV1,
    point: TransactionOutpoint,
    minimal: impl FnOnce(Hash64) -> io::Result<bool>,
) -> io::Result<Option<Hash64>> {
    let Some(raw) = route.aux.get(&(TABLE, supplier_input_key(point))) else { return Ok(None) };
    let claim = borsh::from_slice::<Hash64>(raw)?;
    if !minimal(claim)? {
        return Ok(None);
    }
    let (_, grant) = pair(route, claim, true)?;
    if !grant.inputs.contains(&point) {
        return Err(invalid());
    }
    Ok(Some(claim))
}

type Paid = [MaterialPayment; 2];

fn selected_debit(
    route: &PalwKernelRouteStateV1,
    block: Hash64,
    minimal: impl Fn(Hash64) -> io::Result<bool>,
    payer: impl FnOnce(Hash64, SupplierTerms) -> io::Result<Hash64>,
) -> io::Result<Option<Paid>> {
    let read =
        |prefix| route.aux.get(&(TABLE, public_key(prefix, block))).map(|raw| borsh::from_slice::<MaterialPayment>(raw)).transpose();
    let payments = [read(MATERIAL_PAYMENT)?, read(REFERENCE_PAYMENT)?];
    let mut owners = [None; 2];
    for (i, leg) in payments.iter().enumerate() {
        if let Some(leg) = leg {
            owners[i] = lock_owner(route, TransactionOutpoint::new(leg.transaction, 0), &minimal)?;
        }
    }
    let claim = match owners {
        [None, None] => return Ok(None), // independent postage or no material carrier
        [Some(a), Some(b)] if a == b => a,
        _ => return Err(invalid()),
    };
    let [Some(answer), Some(reference)] = payments else { return Err(invalid()) };
    let paid = [answer, reference];
    let (terms, grant) = pair(route, claim, true)?;
    let change = route.aux_row::<[TransactionOutpoint; 2]>(TABLE, &public_key(SUPPLIER_CHANGE, claim));
    let owner = payer(claim, terms)?;
    if change != Some(grant.inputs)
        || answer.input == reference.input
        || paid.iter().enumerate().any(|(i, leg)| {
            grant.inputs[i] != TransactionOutpoint::new(leg.transaction, 0)
                || leg.fee == 0
                || leg.fee > grant.fees[i]
                || leg.payer != owner
                || route.aux.contains_key(&(TABLE, supplier_input_key(leg.input)))
        })
    {
        return Err(invalid());
    }
    Ok(Some(paid))
}

// No history walk. Check the same selected rows after the entire fold,
// including reservations written after the Original in the same candidate.
fn available(state: &PalwChainStateV2, point: TransactionOutpoint) -> io::Result<bool> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    if !ownership::available_for_probe(state, point)?
        || state.bond(&PalwBondKeyV2(point)).is_some()
        || state.external_payout_reserved(&point)?
        || route.aux.contains_key(&(TABLE, funding_owner_key(point)))
        || route.aux.contains_key(&(TABLE, fee_lock_key(&point)?))
    {
        return Ok(false);
    }
    Ok(true)
}

fn independent(state: &PalwChainStateV2, point: TransactionOutpoint) -> io::Result<()> {
    available(state, point)?.then_some(()).ok_or_else(invalid)
}

// On a reply tip the old pair may still be visible to the wallet. Its
// reservation pointers have moved, so looking only at those pointers
// would make both old coins appear eligible for a fresh Original.
fn new_pair_free(state: &PalwChainStateV2, inputs: [TransactionOutpoint; 2], pending: Option<Paid>) -> io::Result<bool> {
    if inputs[0] == inputs[1] || pending.is_some_and(|paid| paid.iter().any(|leg| inputs.contains(&leg.input))) {
        return Ok(false);
    }
    for point in inputs {
        if state.qf1_supplier_input_reserved(point) || !available(state, point)? {
            return Ok(false);
        }
    }
    let escrow = state.funded_escrows_v1().values().any(|e| e.settled_by.is_none() && inputs.contains(&e.funding_outpoint));
    Ok(!escrow && !state.tb1_edge_locked_fee_outpoints()?.iter().any(|p| inputs.contains(p)))
}

impl PalwChainStateV2 {
    /// Upper bound before allocating the disposable input indexes. Only
    /// live pointers, including any legacy owners that the visitor skips.
    pub fn supplier_input_row_count(&self) -> usize {
        self.kernel_route.as_ref().map_or(0, |route| {
            route
                .aux
                .range((TABLE, SUPPLIER_INPUT_OWNER.to_vec())..)
                .take_while(|((table, key), _)| *table == TABLE && key.starts_with(SUPPLIER_INPUT_OWNER))
                .count()
        })
    }

    /// A configured future cut is not an active selected contract. Do not
    /// fall through to a legacy spend when the selected row should exist.
    pub fn minimal_supplier_custody_active(&self, params: &crate::config::params::Params, parent: Hash64) -> io::Result<bool> {
        if !params.enforces_minimal_supplier_custody() {
            return Ok(false);
        }
        let profile = params.palw_public_gc2.ok_or_else(invalid)?;
        let point = self.last_point().ok_or_else(invalid)?;
        let expected = MinimalContract::at(profile, point.daa_score);
        if point.block != parent || self.gc2_minimal_contract()? != expected {
            return Err(invalid());
        }
        Ok(expected.is_some())
    }

    /// Live preflight only. Historical amount checks must still work
    /// when the replayed Original itself owns the current reservations.
    pub fn minimal_supplier_pair_free(
        &self,
        params: &crate::config::params::Params,
        inputs: [TransactionOutpoint; 2],
    ) -> io::Result<bool> {
        if !params.enforces_minimal_supplier_custody() {
            return Ok(true);
        }
        let parent = self.last_point().ok_or_else(invalid)?.block;
        if !self.minimal_supplier_custody_active(params, parent)? {
            return Ok(true);
        }
        new_pair_free(self, inputs, self.minimal_supplier_reply_at_tip(parent)?)
    }

    /// Used on the disposable child before publication and on restored
    /// selected state. An independent fee grant cannot consume held change.
    pub fn check_minimal_supplier_exclusivity(&self) -> Result<(), PalwStateV2Error> {
        const BAD: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("minimal supplier input also reserved for another purpose");
        let Some(genesis) = crate::config::params::t13::approved_supplier_genesis() else { return Ok(()) };
        let Some(MinimalContract::Public(contract)) = self.gc2_minimal_contract().map_err(|_| BAD)? else { return Ok(()) };
        if genesis != contract.genesis {
            return Ok(());
        }
        let mut held = false;
        let mut consistent = Ok(());
        self.visit_minimal_supplier_locks(|point| {
            held = true;
            if consistent.is_ok() {
                consistent = independent(self, point);
            }
        })
        .map_err(|_| BAD)?;
        consistent.map_err(|_| BAD)?;
        if held {
            let escrows = self.funded_escrows_v1().values().filter(|e| e.settled_by.is_none()).map(|e| e.funding_outpoint);
            for point in escrows.chain(self.tb1_edge_locked_fee_outpoints().map_err(|_| BAD)?) {
                if self.minimal_supplier_lock_owner(point).map_err(|_| BAD)?.is_some() {
                    return Err(BAD);
                }
            }
        }
        Ok(())
    }

    /// Check only this input in a captured parent, including its sibling and
    /// active duty. A failed read cannot be treated as an ordinary input.
    pub fn minimal_supplier_lock_owner(&self, point: TransactionOutpoint) -> io::Result<Option<Hash64>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        lock_owner(route, point, |claim| crate::palw_state_v2::court6h::is_minimal_court(route, claim))
    }

    /// Return the selected parent's two real receipts, in response and
    /// reference order. This is a requirement on acceptance, never a permit.
    pub fn minimal_supplier_reply_at_tip(&self, parent: Hash64) -> io::Result<Option<[MaterialPayment; 2]>> {
        if self.last_point().is_none_or(|at| at.block != parent) {
            return Err(invalid());
        }
        let Some(route) = &self.kernel_route else { return Ok(None) };
        selected_debit(
            route,
            parent,
            |claim| crate::palw_state_v2::court6h::is_minimal_court(route, claim),
            |claim, terms| {
                if self.qf1_supplier_liability(claim).is_none_or(|(_, bond, lot)| (bond, lot) != (terms.bond, terms.lot)) {
                    return Err(invalid());
                }
                let bond = self.bond(&terms.bond).ok_or_else(invalid)?;
                Ok(kaspa_hashes::blake2b_512_address_payload(&bond.pubkey))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fixture, h, point};
    use super::*;

    fn write(route: &mut PalwKernelRouteStateV1, paid: Paid) {
        for (prefix, leg) in [MATERIAL_PAYMENT, REFERENCE_PAYMENT].into_iter().zip(paid) {
            route.aux.insert((TABLE, public_key(prefix, h(10))), borsh::to_vec(&leg).unwrap());
        }
    }

    fn current() -> (PalwKernelRouteStateV1, Paid) {
        let mut route = fixture();
        let next = [point(7), point(8)];
        let paid = [0usize, 1].map(|i| MaterialPayment {
            input: point(3 + i as u64),
            transaction: next[i].transaction_id,
            payer: h(9),
            fee: [5, 6][i],
        });
        for (leg, out) in paid.into_iter().zip(next) {
            route.aux.remove(&(TABLE, supplier_input_key(leg.input)));
            route.aux.insert((TABLE, supplier_input_key(out)), borsh::to_vec(&h(1)).unwrap());
        }
        route.aux.insert((TABLE, public_key(SUPPLIER_FEE_REMAINING, h(1))), borsh::to_vec(&0u64).unwrap());
        route.aux.insert((TABLE, public_key(SUPPLIER_CHANGE, h(1))), borsh::to_vec(&next).unwrap());
        write(&mut route, paid);
        (route, paid)
    }

    fn read(route: &PalwKernelRouteStateV1) -> io::Result<Option<Paid>> {
        selected_debit(route, h(10), |id| Ok(id == h(1)), |_, _| Ok(h(9)))
    }

    #[test]
    fn fresh_supplier_pair_excludes_pending_debits_live_change_and_other_fee_locks() {
        let mut state = PalwChainStateV2::genesis();
        let (route, paid) = current();
        state.kernel_route = Some(route);
        let free = [point(13), point(14)];
        assert!(new_pair_free(&state, free, Some(paid)).unwrap());
        assert!(!new_pair_free(&state, [free[0]; 2], None).unwrap());
        for i in 0..2 {
            let mut pair = free;
            pair[i] = paid[i].input;
            assert!(!new_pair_free(&state, pair, Some(paid)).unwrap());
            pair[i] = point(7 + i as u64);
            assert!(!new_pair_free(&state, pair, None).unwrap());
            let key = (TABLE, crate::palw_state_v2::fast_jobs::fee_key(free[i]));
            state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&h(33)).unwrap());
            assert!(!new_pair_free(&state, free, None).unwrap());
            state.kernel_route.as_mut().unwrap().aux.remove(&key);
            assert!(new_pair_free(&state, free, None).unwrap());
        }
    }

    #[test]
    fn fresh_supplier_pair_preserves_uncertainty_on_missing_or_unreadable_parent() {
        let mut state = PalwChainStateV2::genesis();
        let free = [point(13), point(14)];
        assert!(new_pair_free(&state, free, None).is_err());
        let (mut route, _) = current();
        route.aux.insert((TABLE, crate::palw_state_v2::fast_jobs::fee_key(free[1])), vec![1]);
        state.kernel_route = Some(route);
        assert!(new_pair_free(&state, free, None).is_err());
    }

    #[test]
    fn supplier_change_cannot_back_a_second_job_or_service_after_the_same_fold() {
        let mut state = PalwChainStateV2::genesis();
        let (route, _) = current();
        assert_eq!(state.supplier_input_row_count(), 0);
        state.kernel_route = Some(route);
        assert_eq!(state.supplier_input_row_count(), 2);
        for held in [point(7), point(8)] {
            independent(&state, held).unwrap();
            for k in [
                crate::palw_state_v2::fast_jobs::fee_key(held),
                [b"MinimalReviewFee/v2/lock/".as_slice(), &borsh::to_vec(&held).unwrap()].concat(),
                fee_lock_key(&held).unwrap(),
                funding_owner_key(held),
            ] {
                let row = (TABLE, k);
                state.kernel_route.as_mut().unwrap().aux.insert(row.clone(), borsh::to_vec(&h(42)).unwrap());
                assert!(independent(&state, held).is_err());
                independent(&state, point(13)).unwrap();
                state.kernel_route.as_mut().unwrap().aux.remove(&row);
                independent(&state, held).unwrap();
            }
        }
    }

    #[test]
    fn selected_supplier_reply_owns_change_before_the_child_debits_the_old_pair() {
        let (route, paid) = current();
        for (i, leg) in paid.iter().enumerate() {
            assert_eq!(lock_owner(&route, leg.input, |_| Ok(true)).unwrap(), None);
            assert_eq!(lock_owner(&route, point(7 + i as u64), |_| Ok(true)).unwrap(), Some(h(1)));
        }
        assert_eq!(read(&route).unwrap().unwrap().map(|p| p.input), [point(3), point(4)]);
        assert!(selected_debit(&route, h(11), |_| Ok(true), |_, _| panic!()).unwrap().is_none());
        assert!(selected_debit(&route, h(10), |_| Ok(false), |_, _| panic!()).unwrap().is_none());
        assert!(selected_debit(&route, h(10), |_| Err(invalid()), |_, _| panic!()).is_err());
        let mut volunteer = route;
        write(&mut volunteer, [MaterialPayment { transaction: h(51), ..paid[0] }, MaterialPayment { transaction: h(52), ..paid[1] }]);
        assert!(read(&volunteer).unwrap().is_none());
    }

    #[test]
    fn selected_supplier_debit_rejects_torn_owners_mixed_payers_and_excess_fees() {
        let (mut route, [a, b]) = current();
        for wrong in [
            [b, a],
            [a, a],
            [a, MaterialPayment { input: a.input, ..b }],
            [a, MaterialPayment { fee: 7, ..b }],
            [MaterialPayment { fee: 0, ..a }, b],
            [a, MaterialPayment { payer: h(5), ..b }],
            [a, MaterialPayment { transaction: h(51), ..b }],
            [MaterialPayment { input: point(8), ..a }, b],
        ] {
            write(&mut route, wrong);
            assert!(read(&route).is_err());
        }
        write(&mut route, [a, b]);
        let k = (TABLE, supplier_input_key(point(7)));
        route.aux.insert(k.clone(), borsh::to_vec(&h(11)).unwrap());
        assert!(read(&route).is_err());
        route.aux.remove(&k);
        assert!(read(&route).is_err());
        let (mut route, _) = current();
        route.aux.remove(&(TABLE, public_key(REFERENCE_PAYMENT, h(10))));
        assert!(read(&route).is_err());
    }
}
