//! The two reserved coins advance together. Rebuild from actual paid
//! replies, never from actor order, database order or a clock tie-break.
use super::{payments::Postage, *};
use crate::{
    palw_native_resource_v1::{NativeCoverageV1, reserve_native_pending_requests_v1},
    palw_state_v2::{
        PalwBondKeyV2,
        qf1_terminal_court::{
            REQUEST_SUPPLIER, SUPPLIER_CHANGE, SUPPLIER_FEE_REMAINING, SUPPLIER_FUNDING, supplier_input_key, supplier_inputs,
        },
    },
    palw_tb1::{
        material_supplier::{SupplierFunding, SupplierTerms},
        panel_material::MaterialPayment,
    },
    tx::TransactionOutpoint,
};

type Pair = [TransactionOutpoint; 2];
type Step = (Hash64, [MaterialPayment; 2]);
type Duty = (Hash64, PalwBondKeyV2, u64);

fn inconsistent() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "minimal Court supplier change or allowance differs from paid responses")
}

fn assigned(route: &PalwKernelRouteStateV1, claim: Hash64, actor: Hash64, expected: Duty) -> io::Result<bool> {
    let k = [REQUEST_SUPPLIER.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let Some(raw) = route.aux.get(&(TABLE, k)) else { return Ok(false) };
    if borsh::from_slice::<Duty>(raw)? != expected {
        return Err(inconsistent());
    }
    Ok(true)
}

// Only a reply on a request attributed to this supplier can reduce the
// allowance. Voluntary excess is not an additional claim on the payer.
fn charge(left: u64, payer: Hash64, postage: Postage) -> u64 {
    postage.legs().filter(|p| p.payer == payer).fold(left, |n, p| n.saturating_sub(p.fee))
}

#[derive(Clone, Copy)]
struct Event {
    block: Hash64,
    ms: u64,
    // None is a request (including a direct deposit). An independent
    // response may have no signed assignment at all.
    reply: Option<bool>,
    fees: Postage,
}

impl Event {
    fn advance(self, grant: SupplierFunding, payer: Hash64) -> io::Result<[MaterialPayment; 2]> {
        if self.reply != Some(true) {
            return Err(inconsistent());
        }
        self.fees.check_reserved_pair(grant, payer)?;
        Ok([self.fees.carrier, self.fees.reference.ok_or_else(inconsistent)?])
    }
}

fn input_key(p: TransactionOutpoint) -> (Hash64, u32) {
    (p.transaction_id, p.index)
}

fn change(legs: [MaterialPayment; 2]) -> Pair {
    legs.map(|p| TransactionOutpoint::new(p.transaction, 0))
}

type Index = (usize, bool);
fn payment(events: &[Event], (index, reference): Index) -> MaterialPayment {
    let fees = events[index].fees;
    if reference { fees.reference.expect("only populated receipt legs are indexed") } else { fees.carrier }
}

fn reconstruct(
    events: &mut Vec<Event>,
    index: &mut Vec<Index>,
    chain: &mut Vec<Step>,
    mut grant: SupplierFunding,
    payer: Hash64,
    mut left: u64,
) -> io::Result<(Pair, u64)> {
    events.sort_unstable_by_key(|e| e.block);
    // An opening batch has one payment even when it creates many clocks.
    // A separate response is always a single new carrier.
    for w in events.windows(2) {
        if w[0].block == w[1].block && (w[0].reply.is_some() || w[1].reply.is_some() || w[0].ms != w[1].ms) {
            return Err(inconsistent());
        }
    }
    events.dedup_by_key(|e| e.block);
    for (i, e) in events.iter().enumerate() {
        index.push((i, false));
        if e.fees.reference.is_some() {
            index.push((i, true));
        }
        if e.reply == Some(true) {
            left = charge(left, payer, e.fees);
        }
    }
    index.sort_unstable_by_key(|i| payment(events, *i).transaction);
    if index.windows(2).any(|w| payment(events, w[0]).transaction == payment(events, w[1]).transaction) {
        return Err(inconsistent());
    }
    let by_input = |i: &Index| input_key(payment(events, *i).input);
    index.sort_unstable_by_key(&by_input);
    if index.windows(2).any(|w| by_input(&w[0]) == by_input(&w[1])) {
        return Err(inconsistent());
    }
    let max_steps = events.iter().filter(|e| e.reply == Some(true)).count();
    let mut previous_ms = 0;
    loop {
        let used = grant.inputs.map(|coin| index.binary_search_by_key(&input_key(coin), &by_input).ok().map(|at| index[at]));
        let i = match used {
            [None, None] => break,
            [Some((i, false)), Some((j, true))] if i == j => i,
            _ => return Err(inconsistent()),
        };
        let e = events[i];
        if e.ms < previous_ms || chain.len() >= max_steps {
            return Err(inconsistent());
        }
        let legs = e.advance(grant, payer)?;
        chain.push((e.block, legs));
        grant.inputs = change(legs);
        previous_ms = e.ms;
    }
    Ok((grant.inputs, left))
}

impl PalwChainStateV2 {
    /// Supply the selected coin reader with the original grant, current pair,
    /// registered payer, custody status and ordered paid response pairs.
    /// The visitor borrows one Claim's history only for this call.
    pub fn visit_minimal_supplier_funds(
        &self,
        mut check: impl FnMut(Hash64, SupplierTerms, SupplierFunding, Pair, Hash64, bool, &[Step]) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        for ((table, k), _) in route.aux.range((TABLE, CONTRACT.to_vec())..) {
            if *table != TABLE || !k.starts_with(CONTRACT) {
                break;
            }
            let claim = Hash64::from_bytes(k[CONTRACT.len()..].try_into().map_err(|_| inconsistent())?);
            if !supplier_inputs::minimal_source(route, claim)? {
                continue;
            }
            let (terms, current) = supplier_inputs::pair(route, claim, false)?;
            let original = read::<SupplierFunding>(route, SUPPLIER_FUNDING, claim)?.ok_or_else(inconsistent)?;
            let owner = self.qf1_supplier_liability(claim).ok_or_else(inconsistent)?;
            if (owner.1, owner.2) != (terms.bond, terms.lot) {
                return Err(inconsistent());
            }
            let bond = self.bond(&terms.bond).ok_or_else(inconsistent)?;
            let payer = kaspa_hashes::blake2b_512_address_payload(&bond.pubkey);
            let held = route.aux_row::<Hash64>(TABLE, &supplier_input_key(current.inputs[0])) == Some(claim);
            // The supplier binding outlives release, including on an
            // unanswered coordinate. Never infer default from its absence.
            let owners = key(REQUEST_SUPPLIER, claim);
            for ((_, k), raw) in
                route.aux.range((TABLE, owners.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&owners))
            {
                let actor = Hash64::from_bytes(k[owners.len()..].try_into().map_err(|_| inconsistent())?);
                let c = get(route, claim, actor)?.ok_or_else(inconsistent)?;
                if c.request == Hash64::default() || c.deadline_ms == c.accepted_ms || borsh::from_slice::<Duty>(raw)? != owner {
                    return Err(inconsistent());
                }
            }
            let prefix = key(CASE, claim);
            let rows =
                || route.aux.range((TABLE, prefix.clone())..).take_while(|((t, key), _)| *t == TABLE && key.starts_with(&prefix));
            let count = rows().count();
            // One request and at most one reply per coordinate. A pair
            // step consumes a reply. The allocation must be retryable.
            let bytes = count
                .checked_mul(2 * size_of::<Event>() + 4 * size_of::<Index>() + size_of::<Step>())
                .ok_or(io::ErrorKind::OutOfMemory)?;
            let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
            let mut events = Vec::new();
            let mut index = Vec::new();
            let mut chain = Vec::new();
            events.try_reserve_exact(2 * count).map_err(|_| io::ErrorKind::OutOfMemory)?;
            index.try_reserve_exact(4 * count).map_err(|_| io::ErrorKind::OutOfMemory)?;
            chain.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
            if let Some(lease) = &lease {
                lease.materialized_v1();
            }
            for ((_, k), raw) in rows() {
                let c: MaterialClock = borsh::from_slice(raw)?;
                if c.claim != claim || *k != case_key(claim, c.actor) || !reservation::valid_clock(&c) {
                    return Err(inconsistent());
                }
                events.push(Event { block: c.request, ms: c.accepted_ms, reply: None, fees: Postage::read_at(route, c.request)? });
                if let Some((block, ms)) = c.reply
                    && block != c.request
                {
                    let booked = assigned(route, claim, c.actor, owner)?;
                    events.push(Event { block, ms, reply: Some(booked), fees: Postage::read_at(route, block)? });
                }
            }
            let (head, left) = reconstruct(&mut events, &mut index, &mut chain, original, payer, terms.maximum_total_fee)?;
            if head != current.inputs || self.qf1_supplier_remaining_fee(claim) != Some(left) {
                return Err(inconsistent());
            }
            for (_, legs) in &chain {
                if legs.iter().any(|p| route.aux.contains_key(&(TABLE, supplier_input_key(p.input)))) {
                    return Err(inconsistent());
                }
            }
            check(claim, terms, original, head, payer, held, &chain)?;
        }
        Ok(())
    }

    pub(in crate::palw_state_v2) fn check_minimal_supplier_history(&self) -> Result<(), PalwStateV2Error> {
        self.check_minimal_supplier_exclusivity()?;
        self.visit_minimal_supplier_locks(|_| {}).map_err(bad)?;
        self.visit_minimal_supplier_funds(|_, _, _, _, _, _, _| Ok(())).map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory => PalwStateV2Error::NativeResource(
                NativeCoverageV1::unsupported::<Event>("minimal supplier history", &error.to_string()),
            ),
            _ => bad(error),
        })
    }
}

// The selected owner row must have an opening on the same edge.
// On undo the original owner row and its clock have both disappeared.
pub(in crate::palw_state_v2::court6h) fn check_assignment(route: &PalwKernelRouteStateV1, k: &[u8], block: Hash64) -> io::Result<()> {
    if !k.starts_with(REQUEST_SUPPLIER) || k.len() != 136 {
        return Ok(());
    }
    let claim = Hash64::from_bytes(k[8..72].try_into().map_err(|_| inconsistent())?);
    if !route.aux.contains_key(&(TABLE, key(CONTRACT, claim))) || !supplier_inputs::minimal_source(route, claim)? {
        return Ok(());
    }
    let actor = Hash64::from_bytes(k[72..].try_into().map_err(|_| inconsistent())?);
    match (route.aux.contains_key(&(TABLE, k.to_vec())), get(route, claim, actor)?) {
        (false, None) => Ok(()),
        (true, Some(c)) if c.request == block && c.reply.is_none() && c.deadline_ms > c.accepted_ms => Ok(()),
        _ => Err(inconsistent()),
    }
}

pub(in crate::palw_state_v2::court6h) fn check_initial(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<()> {
    if !supplier_inputs::minimal_source(route, claim)? {
        return Ok(());
    }
    let (terms, _) = supplier_inputs::pair(route, claim, true)?;
    if read::<u64>(route, SUPPLIER_FEE_REMAINING, claim)? != Some(terms.maximum_total_fee)
        || read::<Pair>(route, SUPPLIER_CHANGE, claim)?.is_some()
    {
        return Err(inconsistent());
    }
    Ok(())
}

// Inspect the parent on both redo and undo. The complete selected archive
// is only walked on cold restore, never for every block on the live path.
pub(in crate::palw_state_v2) fn check_supplier_parent(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    parent_edge(state, route, delta.point.block, &delta.entries).map_err(bad)
}

// A retained checkpoint can only expose a complete material event.
// Never borrow a payment, expiry or sibling pointer from the unapplied suffix.
pub(in crate::palw_state_v2) fn check_supplier_prefix(
    parent: &PalwChainStateV2,
    state: &PalwChainStateV2,
    at: Hash64,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    if let Some(route) = &parent.kernel_route {
        parent_edge(parent, route, at, entries).map_err(bad)?;
    }
    let Some(route) = &state.kernel_route else { return Ok(()) };
    reservation::check_receipt_entries(route, at, entries).map_err(bad)?;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if super::owns(k) {
            super::check_delta(k, old, new)?;
        }
        check_assignment(route, k, at).map_err(bad)?;
        for claim in supplier_inputs::touched(k, old.as_deref(), new.as_deref()).map_err(bad)?.into_iter().flatten() {
            if route.aux.contains_key(&(TABLE, key(CONTRACT, claim))) {
                validate_supplier_reservations(route, claim).map_err(bad)?;
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Writes {
    allowance: Option<(u64, u64)>,
    next: Option<(Option<Pair>, Pair)>,
}

impl Writes {
    fn reconcile(
        &self,
        route: &PalwKernelRouteStateV1,
        claim: Hash64,
        grant: SupplierFunding,
        payer: Hash64,
        event: Event,
    ) -> io::Result<()> {
        let before = read::<u64>(route, SUPPLIER_FEE_REMAINING, claim)?.ok_or_else(inconsistent)?;
        let after = if event.reply == Some(true) { charge(before, payer, event.fees) } else { before };
        // Identical writes are elided by the kernel. Voluntary excess
        // can therefore continue the pair even with no allowance left.
        if self.allowance != (after != before).then_some((before, after)) {
            return Err(inconsistent());
        }
        let reserved = event.fees.legs().any(|p| grant.inputs.contains(&p.input));
        let expected = if reserved {
            let paid = event.advance(grant, payer)?;
            let prior = read::<Pair>(route, SUPPLIER_CHANGE, claim)?;
            Some((prior, change(paid)))
        } else {
            None
        };
        if self.next != expected {
            return Err(inconsistent());
        }
        Ok(())
    }
}

fn parent_edge(state: &PalwChainStateV2, route: &PalwKernelRouteStateV1, at: Hash64, entries: &[PalwDeltaEntryV2]) -> io::Result<()> {
    use crate::palw_state_v2::qf1_terminal_court::SUPPLIER_TERMS;
    let tracked = |claim| -> io::Result<bool> {
        Ok(route.aux.contains_key(&(TABLE, key(CONTRACT, claim))) && supplier_inputs::minimal_source(route, claim)?)
    };
    let mut reply = None;
    let mut changed = None;
    let mut writes = Writes::default();
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if k.starts_with(CASE) && old.is_some() {
            let clock: MaterialClock = borsh::from_slice(new.as_deref().ok_or_else(inconsistent)?)?;
            if tracked(clock.claim)? && reply.replace(clock).is_some() {
                return Err(inconsistent());
            }
            continue;
        }
        if k.starts_with(REQUEST_SUPPLIER) {
            if k.len() != 136 {
                return Err(inconsistent());
            }
            let claim = Hash64::from_bytes(k[8..72].try_into().map_err(|_| inconsistent())?);
            if tracked(claim)? {
                let actor = Hash64::from_bytes(k[72..].try_into().map_err(|_| inconsistent())?);
                let owner: Duty = borsh::from_slice(new.as_deref().ok_or_else(inconsistent)?)?;
                if old.is_some() || Some(owner) != state.qf1_supplier_liability(claim) || get(route, claim, actor)?.is_some() {
                    return Err(inconsistent());
                }
            }
            continue;
        }
        if ![SUPPLIER_CHANGE, SUPPLIER_FEE_REMAINING, SUPPLIER_TERMS, SUPPLIER_FUNDING].iter().any(|prefix| k.starts_with(*prefix)) {
            continue;
        }
        let claim = Hash64::from_bytes(k[8..].try_into().map_err(|_| inconsistent())?);
        if !tracked(claim)? {
            continue;
        }
        if changed.replace(claim).is_some_and(|c| c != claim) {
            return Err(inconsistent());
        }
        let raw = new.as_deref().ok_or_else(inconsistent)?;
        if k.starts_with(SUPPLIER_CHANGE) {
            let before = old.as_deref().map(borsh::from_slice).transpose()?;
            if writes.next.replace((before, borsh::from_slice(raw)?)).is_some() {
                return Err(inconsistent());
            }
        } else if k.starts_with(SUPPLIER_FEE_REMAINING) {
            let before = borsh::from_slice(old.as_deref().ok_or_else(inconsistent)?)?;
            if writes.allowance.replace((before, borsh::from_slice(raw)?)).is_some() {
                return Err(inconsistent());
            }
        } else {
            return Err(inconsistent());
        } // Original terms and inputs never move.
    }
    let Some(clock) = reply else { return if changed.is_some() { Err(inconsistent()) } else { Ok(()) } };
    let claim = clock.claim;
    if changed.is_some_and(|c| c != claim) {
        return Err(inconsistent());
    }
    let (terms, grant) = supplier_inputs::pair(route, claim, true)?;
    let duty = state.qf1_supplier_liability(claim).ok_or_else(inconsistent)?;
    let payer = kaspa_hashes::blake2b_512_address_payload(&state.bond(&terms.bond).ok_or_else(inconsistent)?.pubkey);
    let (block, ms) = clock.reply.ok_or_else(inconsistent)?;
    let fees = Postage::from_entries(route, at, entries, false)?;
    let booked = assigned(route, claim, clock.actor, duty)?;
    if (duty.1, duty.2) != (terms.bond, terms.lot) || block != at {
        return Err(inconsistent());
    }
    for leg in fees.legs() {
        if let Some(raw) = route.aux.get(&(TABLE, supplier_input_key(leg.input))) {
            if borsh::from_slice::<Hash64>(raw)? != claim || !grant.inputs.contains(&leg.input) {
                return Err(inconsistent());
            }
        }
    }
    writes.reconcile(route, claim, grant, payer, Event { block, ms, reply: Some(booked), fees })?;
    if let Some((_, next)) = writes.next {
        check_rollover(entries, claim, grant.inputs, next)?;
    }
    Ok(())
}

// A second handoff must also discard both intermediate owners. The
// original and current pointers alone do not reveal a stranded middle row.
fn check_rollover(entries: &[PalwDeltaEntryV2], claim: Hash64, before: Pair, after: Pair) -> io::Result<()> {
    let previous = before.map(supplier_input_key);
    let next = after.map(supplier_input_key);
    let mut removed = [false; 2];
    let mut inserted = [false; 2];
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if let Some(i) = previous.iter().position(|key| key == k) {
            if removed[i] || new.is_some() || old.as_deref() != Some(claim.as_byte_slice().as_slice()) {
                return Err(inconsistent());
            }
            removed[i] = true;
        } else if let Some(i) = next.iter().position(|key| key == k) {
            if inserted[i] || old.is_some() || new.as_deref() != Some(claim.as_byte_slice().as_slice()) {
                return Err(inconsistent());
            }
            inserted[i] = true;
        } else if supplier_inputs::is_owner_key(k)
            && [old.as_deref(), new.as_deref()].contains(&Some(claim.as_byte_slice().as_slice()))
        {
            return Err(inconsistent());
        }
    }
    if removed != [true; 2] || inserted != [true; 2] {
        return Err(inconsistent());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1, palw_tb1::material_supplier::AttributionPolicy};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn pair(first: u64) -> Pair {
        [first, first + 1].map(|n| TransactionOutpoint::new(h(n), 0))
    }
    fn grant() -> SupplierFunding {
        SupplierFunding {
            attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 1, protected_pair_mass: 200, relay_sompi_per_kg: 1 },
            inputs: pair(10),
            fees: [4, 7],
            reuse_response_change: true,
        }
    }
    fn event(input: Pair, output: u64) -> Event {
        let leg = |i: usize| MaterialPayment { input: input[i], fee: [3, 6][i], payer: h(1), transaction: h(output + i as u64) };
        Event { block: h(1000 + output), ms: 501, reply: Some(true), fees: Postage::new(Some(leg(0)), Some(leg(1))).unwrap() }
    }
    fn restored(mut events: Vec<Event>) -> io::Result<(Pair, u64, Vec<Hash64>)> {
        let mut chain = Vec::new();
        let (head, left) = reconstruct(&mut events, &mut Vec::new(), &mut chain, grant(), h(1), 30)?;
        Ok((head, left, chain.iter().map(|v| v.0).collect()))
    }

    #[test]
    fn minimal_change_follows_spent_pairs_across_tied_clocks_and_mixed_payers() {
        let request = Event { reply: None, ms: 500, ..event(pair(70), 80) };
        let first = event(pair(10), 40);
        let second = event(pair(40), 20);
        let mut voluntary = event(pair(50), 60);
        voluntary.fees.carrier.payer = h(2);
        let unassigned = Event { reply: Some(false), ..event(pair(90), 100) };
        let expected = (pair(20), 6, vec![first.block, second.block]);
        let mut rows = vec![second, voluntary, request, first, unassigned, request];
        assert_eq!(restored(rows.clone()).unwrap(), expected);
        rows.reverse();
        assert_eq!(restored(rows).unwrap(), expected);
        assert_eq!(restored(vec![request, first, request]).unwrap(), (pair(40), 21, vec![first.block]));
        assert_eq!(restored(vec![request]).unwrap(), (pair(10), 30, vec![]));
    }

    #[test]
    fn minimal_change_rejects_split_pairs_reused_debits_and_reversed_clocks() {
        let first = event(pair(10), 40);
        let second = event(pair(40), 20);
        let mut high = second;
        high.fees.carrier.fee = 5;
        let mut other = second;
        other.fees.reference.as_mut().unwrap().payer = h(2);
        let mut only = second;
        only.fees.reference = None;
        let mut split = second;
        split.fees.reference.as_mut().unwrap().input = pair(70)[1];
        let mut reversed = second;
        reversed.fees.carrier.input = pair(40)[1];
        reversed.fees.reference.as_mut().unwrap().input = pair(40)[0];
        for invalid in [
            high,
            other,
            only,
            split,
            reversed,
            Event { ms: 500, ..second },
            Event { reply: Some(false), ..second },
            Event { reply: None, ..second },
            event(pair(40), 10),
            event(pair(10), 60),
            event(pair(70), 40),
            first,
        ] {
            assert!(restored(vec![first, invalid]).is_err());
        }
        assert!(restored(vec![first, second, event(pair(40), 60)]).is_err());
    }

    #[test]
    fn minimal_response_edge_charges_only_the_original_supplier_and_preserves_zero_allowance() {
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let claim = h(5);
        let mut terms = grant();
        terms.inputs = pair(40);
        let event = event(terms.inputs, 20);
        let allowance = key(SUPPLIER_FEE_REMAINING, claim);
        route.aux.insert((TABLE, allowance.clone()), borsh::to_vec(&7u64).unwrap());
        route.aux.insert((TABLE, key(SUPPLIER_CHANGE, claim)), borsh::to_vec(&terms.inputs).unwrap());
        let next = Some((Some(pair(40)), pair(20)));
        let check = |r: &PalwKernelRouteStateV1, allowance, next| Writes { allowance, next }.reconcile(r, claim, terms, h(1), event);
        check(&route, Some((7, 0)), next).unwrap();
        assert!(check(&route, None, next).is_err());
        assert!(check(&route, Some((7, 1)), next).is_err());
        assert!(check(&route, Some((7, 0)), None).is_err());
        assert!(check(&route, Some((7, 0)), Some((None, pair(20)))).is_err());
        assert!(check(&route, Some((7, 0)), Some((Some(pair(40)), pair(60)))).is_err());
        route.aux.insert((TABLE, allowance), borsh::to_vec(&0u64).unwrap());
        check(&route, None, next).unwrap();
        assert!(check(&route, Some((0, 0)), next).is_err());
    }

    #[test]
    fn supplier_prefix_requires_one_exact_change_pair_and_no_third_owner() {
        let claim = h(5);
        let mut entries = Vec::new();
        let row = |point, old: Option<Hash64>, new: Option<Hash64>| PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: supplier_input_key(point),
            old: old.map(|v| borsh::to_vec(&v).unwrap()),
            new: new.map(|v| borsh::to_vec(&v).unwrap()),
        };
        for (before, after) in pair(40).into_iter().zip(pair(20)) {
            entries.push(row(before, Some(claim), None));
            entries.push(row(after, None, Some(claim)));
        }
        let check = |entries: &[PalwDeltaEntryV2]| check_rollover(entries, claim, pair(40), pair(20));
        for end in 0..entries.len() {
            assert!(check(&entries[..end]).is_err());
        }
        check(&entries).unwrap();
        entries.push(row(pair(90)[0], Some(h(7)), None));
        check(&entries).unwrap();
        entries.push(row(pair(90)[1], None, Some(claim)));
        assert!(check(&entries).is_err());
        entries.pop();
        entries.push(row(pair(20)[0], Some(claim), None));
        assert!(check(&entries).is_err());
    }

    #[test]
    fn minimal_pair_journal_cannot_leave_an_intermediate_owner_on_either_replay_direction() {
        let claim = h(5);
        let mut entries = Vec::new();
        for (before, after) in pair(40).into_iter().zip(pair(20)) {
            let owner = Some(borsh::to_vec(&claim).unwrap());
            entries.push(PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: supplier_input_key(before),
                old: owner.clone(),
                new: None,
            });
            entries.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: supplier_input_key(after), old: None, new: owner });
        }
        let valid = |entries: Vec<_>| check_rollover(&entries, claim, pair(40), pair(20));
        valid(entries.clone()).unwrap();
        for i in 0..entries.len() {
            let mut torn = entries.clone();
            torn.remove(i);
            assert!(valid(torn).is_err());
        }
        entries.push(entries[0].clone());
        assert!(valid(entries).is_err());
    }
}
