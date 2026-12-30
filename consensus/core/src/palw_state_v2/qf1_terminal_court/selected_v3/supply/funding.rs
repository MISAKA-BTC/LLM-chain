//! Reconstruct G14SUP02 fee assignments from the original supplier and
//! selected responses. This never changes or spends an assigned outpoint.
use super::super::super::{
    CLOCKS, SUPPLIER_CHANGE, SUPPLIER_FEE_REMAINING, SUPPLIER_FUNDING, SupplierFunding, local_evidence_contract, supplier_input_key,
};
use super::*;
use crate::palw_tb1::winner_clock::Deadlines;

mod edges;
mod observations;
pub(super) use edges::visit_held;
pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) use edges::{check_edge, check_owner_count};
pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) use observations::{check_assessments, check_calendar};

type Pair = [TransactionOutpoint; 2];
pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) type Frozen =
    (Hash64, [u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN], SupplierTerms, SupplierFunding);

// An assignment may not duplicate its own signed plan. A paid material
// fee has consumed the output and must be separate from every plan.
#[derive(Clone, Copy)]
enum InputUse {
    Assigned(Hash64),
    Paid,
}

fn separate(route: &Route, usage: InputUse, point: TransactionOutpoint) -> io::Result<Hash64> {
    let id = court::accepted::source(point)?;
    if let Some(owner) = read::<Hash64>(route, SOURCE, id)? {
        match usage {
            InputUse::Assigned(reservation) if owner != reservation => {}
            _ => return Err(invalid()),
        }
    }
    Ok(id)
}

pub(super) fn paid_source(route: &Route, point: TransactionOutpoint) -> io::Result<Hash64> {
    separate(route, InputUse::Paid, point)
}

fn check_assignment(route: &Route, reservation: Hash64, pair: Pair) -> io::Result<[Hash64; 2]> {
    if pair[0] == pair[1] || !route.aux.contains_key(&(TABLE, key(REGISTER, reservation))) {
        return Err(invalid());
    }
    let usage = InputUse::Assigned(reservation);
    Ok([separate(route, usage, pair[0])?, separate(route, usage, pair[1])?])
}

impl State {
    pub(crate) fn gc2_court_response_inputs_v3(&self, reservation: Hash64, pair: Pair) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let [main, reference] = check_assignment(route, reservation, pair)?;
        // Original preflight sees the parent, before the new pair is held.
        // Another reservation's source pointer need not be a debit. Its
        // selected First is, even after the slot was released or reassigned.
        check_proposed(route, pair[0], Some(pair[1]))?;
        docket::check_input_history(route, main, Some(reference))
    }
}

pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn capture(state: &State, row: &Selected) -> io::Result<Frozen> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let terms: SupplierTerms = get(route, public_key(SUPPLIER_TERMS, row.claim))?.ok_or_else(invalid)?;
    let grant: SupplierFunding = get(route, public_key(SUPPLIER_FUNDING, row.claim))?.ok_or_else(invalid)?;
    let provider = state.bond(&terms.bond).ok_or_else(invalid)?;
    let key = provider.pubkey.as_slice().try_into().map_err(|_| invalid())?;
    let (_, held) = crate::palw_state_v2::bmr1::qf1::supplier_origin(
        route,
        row.claim,
        row.original.block,
        state.qf1_deadlines(row.claim).and_then(|c| c.liability_until.checked_add(1)).ok_or_else(invalid)?,
        terms,
    )?;
    if !held {
        return Err(invalid());
    }
    if grant.inputs.contains(&terms.bond.0) {
        return Err(invalid());
    }
    // The selected writer and replay check all new pairs and fees together
    // against the child in Spent::check_edge, once per accepting block.
    check_assignment(route, row.reservation, grant.inputs)?;
    Ok((row.original.block, key, terms, grant))
}

pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn issued_here(
    delta: &PalwStateDeltaV2,
    at: usize,
    claim: Hash64,
) -> bool {
    [SUPPLIER_TERMS, SUPPLIER_FUNDING, SUPPLIER_FEE_REMAINING].iter().all(|tag| {
        let expected = public_key(*tag, claim);
        let mut found = delta.entries.iter().enumerate().filter_map(|(i, entry)| match entry {
            Entry::KernelRouteRow { table: TABLE, key, old, new } if key == &expected => Some((i, old, new)),
            _ => None,
        });
        matches!(found.next(), Some((i,None,Some(_))) if i < at) && found.next().is_none()
    })
}

pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn check_source(
    state: &State,
    route: &Route,
    row: &Selected,
) -> io::Result<()> {
    let ((_, key, terms, _), _, held, _) = original(route, row)?;
    if let Some(bond) = state.bond(&terms.bond) {
        if key.as_slice() != bond.pubkey.as_slice() {
            return Err(invalid());
        }
    } else if held {
        return Err(invalid());
    }
    Ok(())
}

fn original(route: &Route, row: &Selected) -> io::Result<(Frozen, Hash64, bool, u64)> {
    let claim = row.claim;
    let (block, key, terms, grant): Frozen = read(route, RESPONSE, claim)?.ok_or_else(invalid)?;
    let clock: Deadlines = get(route, public_key(CLOCKS, claim))?.ok_or_else(invalid)?;
    let local = local_evidence_contract(route, claim).ok_or_else(invalid)?.0;
    let turns = grant.response_turns(terms, Some(local)).ok_or_else(invalid)?;
    if row.original.block != block
        || row.original.daa != clock.accepted
        || !terms.covers_liability(clock.liability_until)
        || grant.inputs.contains(&terms.bond.0)
        || route.aux.get(&(TABLE, public_key(SUPPLIER_TERMS, claim))) != Some(&borsh::to_vec(&terms)?)
        || route.aux.get(&(TABLE, public_key(SUPPLIER_FUNDING, claim))) != Some(&borsh::to_vec(&grant)?)
    {
        return Err(invalid());
    }
    let end = clock.liability_until.checked_add(1).ok_or_else(invalid)?;
    let (offence, held) = crate::palw_state_v2::bmr1::qf1::supplier_origin(route, claim, block, end, terms)?;
    crate::palw_state_v2::bmr1::qf1::check_supplier_schedule(route, claim, end, held, row.locked.is_some())?;
    Ok(((block, key, terms, grant), offence, held, turns))
}

// Same eligibility for advancing an assignment and reopening the pair
// observed in an older, still outstanding service interval.
fn response_handoff(grant: SupplierFunding, payer: Hash64, main: court::MaterialCharge, reference: court::MaterialCharge) -> bool {
    grant.reuse_response_change
        && !main.reference
        && reference.reference
        && (main.block, main.daa, main.ms) == (reference.block, reference.daa, reference.ms)
        && [main, reference].iter().enumerate().all(|(i, p)| p.response && p.payer == payer && p.amount <= grant.fees[i])
}

impl Account {
    fn by_input(&self, input: TransactionOutpoint) -> Option<(Hash64, court::MaterialCharge)> {
        let tx = *self.inputs.get(&PalwBondKeyV2(input))?;
        Some((tx, *self.receipts.charges.get(&tx)?))
    }

    // Registration authenticated both original P2PKH owners. Every material
    // payment has one input and one same-owner change at output zero. Follow
    // even a single leg outside the automatic paired hand-off, including
    // voluntary, mixed-payer and request fees. A paid input never changes
    // owners merely because the reservation was released.
    fn check_payers(&self, payer: Hash64, original: Pair) -> io::Result<()> {
        let charges = &self.receipts.charges;
        if self.inputs.len() != charges.len() || original.iter().any(|p| charges.contains_key(&p.transaction_id)) {
            return Err(invalid());
        }
        // Walk from external inputs in either page order. Outdegree is at
        // most one, so an unreachable component is a cycle or a reference
        // to a non-existent output. No second history index is required.
        let mut remaining = charges.len();
        for (&tx, first) in charges {
            if charges.contains_key(&first.input.transaction_id) {
                continue;
            }
            if original.contains(&first.input) && first.payer != payer {
                return Err(invalid());
            }
            let mut cursor = (tx, *first);
            loop {
                remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
                let (id, payment) = cursor;
                let Some(next) = self.by_input(TransactionOutpoint::new(id, 0)) else { break };
                let at = |p: court::MaterialCharge| Observed { block: p.block, daa: p.daa, ms: p.ms };
                if next.1.payer != payment.payer || !at(next.1).follows(at(payment)) {
                    return Err(invalid());
                }
                cursor = next;
            }
        }
        if remaining != 0 {
            return Err(invalid());
        }
        Ok(())
    }

    fn derive(&self, payer: Hash64, terms: SupplierTerms, grant: SupplierFunding, held: bool) -> io::Result<court::ResponseFunding> {
        self.check_payers(payer, grant.inputs)?;
        self.derive_before(payer, terms, grant, held, None)
    }

    // Omit just this accepting block to reconstruct the original delta's
    // old side. Equal RateClock times on adjacent blocks are distinct.
    fn derive_before(
        &self,
        payer: Hash64,
        terms: SupplierTerms,
        grant: SupplierFunding,
        held: bool,
        omit: Option<Hash64>,
    ) -> io::Result<court::ResponseFunding> {
        let mut own = 0u64;
        let mut other = 0u64;
        for payment in self.receipts.charges.values().filter(|p| p.response && Some(p.block) != omit) {
            let target = if payment.payer == payer { &mut own } else { &mut other };
            *target = target.checked_add(payment.amount).ok_or_else(invalid)?;
        }
        let inputs = self.handoffs(payer, grant, omit, |_| {})?;
        Ok(court::ResponseFunding {
            payer,
            original: grant.inputs,
            current: inputs,
            maximum: terms.maximum_total_fee,
            // Voluntary payments above the signed allowance do not create a debt.
            remaining: terms.maximum_total_fee.saturating_sub(own),
            supplier_paid: own,
            third_party_paid: other,
            held,
        })
    }

    // Only a simultaneous spend of the currently assigned pair rotates
    // the reservation. A voluntary payment by the same owner still counts
    // against the allowance, but cannot create a new assigned pair.
    fn handoffs(
        &self,
        payer: Hash64,
        grant: SupplierFunding,
        omit: Option<Hash64>,
        mut visit: impl FnMut([Hash64; 2]),
    ) -> io::Result<Pair> {
        let mut inputs = grant.inputs;
        let mut last: Option<Observed> = None;
        let mut remaining = self.inputs.len() / 2;
        while let [Some((a, main)), Some((b, reference))] = inputs.map(|input| self.by_input(input)) {
            if Some(main.block) == omit || Some(reference.block) == omit || !response_handoff(grant, payer, main, reference) {
                break;
            }
            let at = Observed { block: main.block, daa: main.daa, ms: main.ms };
            if last.is_some_and(|p| p.block == at.block || !at.follows(p)) {
                return Err(invalid());
            }
            remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
            last = Some(at);
            visit([a, b]);
            inputs = [a, b].map(|id| TransactionOutpoint::new(id, 0));
        }
        Ok(inputs)
    }
}

fn current(route: &Route, claim: Hash64, info: court::ResponseFunding) -> io::Result<()> {
    let change: Option<Pair> = get(route, public_key(SUPPLIER_CHANGE, claim))?;
    if info.original[0] == info.original[1]
        || info.current[0] == info.current[1]
        || change != (info.current != info.original).then_some(info.current)
        || get::<u64>(route, public_key(SUPPLIER_FEE_REMAINING, claim))? != Some(info.remaining)
    {
        return Err(invalid());
    }
    for point in info.current {
        let owner: Option<Hash64> = get(route, supplier_input_key(point))?;
        // Once released an unspent input may have a different lawful owner.
        if info.held != (owner == Some(claim)) {
            return Err(invalid());
        }
    }
    Ok(())
}

impl Account {
    pub(super) fn finish(&mut self, route: &Route, row: &Selected, now: Option<Observed>) -> io::Result<()> {
        let ((_, key, terms, grant), offence, held, turns) = original(route, row)?;
        let payer = kaspa_hashes::blake2b_512_address_payload(&key);
        if self.receipts.duties.len() as u64 > turns
            || self.receipts.duties.values().any(|d| (d.offence, d.bond, d.lot) != (offence, terms.bond, terms.lot))
        {
            return Err(invalid());
        }
        // The native supplier lot cannot have been released while a
        // selected request under that lot still lacks a reply or an
        // individual terminal observation at the original lock.
        if !held && self.receipts.pending() {
            return Err(invalid());
        }
        let last_funded = observations::check(route, row.claim, grant, self, payer, now)?;
        let info = self.derive(payer, terms, grant, held)?;
        let assigned = info.original.into_iter().chain(info.current).map(|p| (p, InputUse::Assigned(row.reservation)));
        let paid = self.inputs.keys().map(|k| (k.0, InputUse::Paid));
        for (point, usage) in assigned.chain(paid) {
            separate(route, usage, point)?;
            if !info.current.contains(&point) && get::<Hash64>(route, supplier_input_key(point))? == Some(row.claim) {
                return Err(invalid());
            }
        }
        current(route, row.claim, info)?;
        self.receipts.responses = Some(info);
        if let Some(daa) = last_funded {
            // Only strictly earlier DAA scores prove order in an unordered
            // account. check_pair checks the exact edge, and retained
            // payment replay resolves ties using the selected headers.
            self.receipts.check_funded_response_allowance_v3(grant, daa, |_| Ok(false))?;
        }
        self.receipts.paid()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

impl State {
    /// Shared by full and pruned restore while their retained Original and
    /// EXEC are leased and checked. An expired bond need not remain live.
    pub fn check_gc2_response_original_v3(
        &self,
        chain: Hash64,
        body: &crate::block::Block,
        reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        exec: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    ) -> io::Result<()> {
        let claim = reference.claim;
        let Some(checked) = self.court_selection_with_commitment(claim)? else {
            return if exec.court_v3.is_none() { Ok(()) } else { Err(invalid()) };
        };
        checked.check_response_original(chain, body, reference, exec)
    }
}

impl CheckedSelection<'_> {
    pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn check_response_original(
        &self,
        chain: Hash64,
        body: &crate::block::Block,
        reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        exec: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    ) -> io::Result<()> {
        let claim = reference.claim;
        let row = &self.row;
        if row.claim != claim || reference.reservation != row.reservation {
            return Err(invalid());
        }
        let route = self.state.kernel_route.as_ref().ok_or_else(invalid)?;
        let ((block, key, terms, funding), _, _, _) = original(route, row)?;
        let reg = &self.registered;
        let clock = self.state.qf1_deadlines(claim).ok_or_else(invalid)?;
        if exec.court_v3.is_none()
            || exec.key != crate::palw_tb1::exec_registration::registration_key(&reg.context)
            || block != body.hash()
            || body.header.daa_score != row.original.daa
            || (reference.close, reference.slot, reference.reservation) != (reg.block, reg.slot, row.reservation)
        {
            return Err(invalid());
        }
        let carrier = crate::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier::from_block(body).map_err(|_| invalid())?;
        let Some((consent, Some(signed))) = crate::palw_tb1::material_supplier::consent_using(
            |id| (*id == terms.bond).then_some(key.as_slice()),
            &body.transactions,
            &chain.as_bytes(),
            &reference,
            &exec.key,
            carrier.body,
            exec.court_policy.ok_or_else(invalid)?,
            clock.liability_until,
        )
        .map_err(|_| invalid())?
        else {
            return Err(invalid());
        };
        if borsh::to_vec(&(terms, funding))? != borsh::to_vec(&(consent, signed))? {
            return Err(invalid());
        }
        Ok(())
    }
}
