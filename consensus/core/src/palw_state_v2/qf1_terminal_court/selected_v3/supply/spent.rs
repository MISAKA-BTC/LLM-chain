//! G14 native fee debits and still-assigned inputs. A released but unused assignment is
//! not a debit, and an unrelated quote is not an entitlement to a coin.
use super::super::super::{OPENING_COUNT, supplier_input_key};
use super::*;
use court::accepted::{Carrier, source};

// Compact temporary projection for the snapshot pass. The canonical
// route order visits all Claims before the first docket. No second scan
// of each journal is needed for cross-claim checks.
const _: () = assert!(CLAIM < DOCKET);

#[derive(Default)]
pub(in super::super) struct Spent {
    inputs: Vec<Hash64>,
    ids: Vec<Hash64>,
    sealed: bool,
}

fn held_elsewhere(route: &Route, claim: Hash64, point: TransactionOutpoint) -> io::Result<bool> {
    let owner: Option<Hash64> = get(route, supplier_input_key(point))?;
    Ok(owner.is_some_and(|id| id != claim && route.aux.contains_key(&(TABLE, key(RESPONSE, id)))))
}

// A direct deposit identifies its accepting block, but has no
// supplier observation. Never use the case deadline as a spend clock.
#[derive(Clone, Copy)]
enum PaidAt {
    Turn(Observed),
    Direct(Hash64),
}

impl Spent {
    pub(super) fn append_snapshot(&mut self, route: &Route, claim: Hash64, account: &court::MaterialAccount) -> io::Result<()> {
        let start = self.inputs.len();
        direct::visit(route, claim, |_, _, main, extra| self.deposit(route, claim, (debit(main)?, extra.map(debit).transpose()?)))?;
        if let Some(notice) = exhaustion::current(route, claim)? {
            self.deposit(route, claim, notice.fees()?)?;
        }
        self.append_from(account, start)
    }

    pub(in super::super) fn append(&mut self, account: &court::MaterialAccount) -> io::Result<()> {
        self.append_from(account, self.inputs.len())
    }

    fn append_from(&mut self, account: &court::MaterialAccount, start: usize) -> io::Result<()> {
        if self.sealed {
            return Err(invalid());
        }
        self.inputs.try_reserve(account.charges.len().checked_add(2).ok_or_else(invalid)?).map_err(|_| io::ErrorKind::OutOfMemory)?;
        self.ids.try_reserve(account.charges.len()).map_err(|_| io::ErrorKind::OutOfMemory)?;
        for (&tx, payment) in &account.charges {
            self.ids.push(tx);
            self.inputs.push(source(payment.input)?);
        }
        if let Some(owner) = account.responses.filter(|r| r.held) {
            // A voluntary spend may leave both assignment keys intact.
            // Fold only a hold over its own claim's actual debit. Two
            // payments or a different claim must still collide at seal.
            let end = self.inputs.len();
            for point in owner.current {
                let id = source(point)?;
                if !self.inputs[start..end].contains(&id) {
                    self.inputs.push(id);
                }
            }
        }
        Ok(())
    }

    // Only the new payment and new assignment belong to this edge.
    // One request may cover multiple coordinates, already coalesced
    // by the account. Never reconstruct a debit from a quiet lock.
    pub(in super::super) fn edge(&mut self, account: &court::MaterialAccount, now: Observed, original: Observed) -> io::Result<()> {
        if self.sealed {
            return Err(invalid());
        }
        let assigned = if original.block == now.block {
            Some(account.responses.ok_or_else(invalid)?.original)
        } else {
            // Paired replies can move both reservations to output zero
            // without creating a new claim. Account::derive follows the
            // authenticated input chain. Only project the new, held pair
            // on its producing block, never an unused released change.
            account.responses.filter(|r| r.held && r.current != r.original).and_then(|r| {
                r.current
                    .iter()
                    .all(|p| account.charges.get(&p.transaction_id).is_some_and(|c| c.block == now.block))
                    .then_some(r.current)
            })
        };
        if let Some(pair) = assigned {
            self.inputs.try_reserve(2).map_err(|_| io::ErrorKind::OutOfMemory)?;
            for point in pair {
                self.inputs.push(source(point)?);
            }
        }
        for (&id, payment) in &account.charges {
            if payment.block == now.block {
                // Within one account the charge may itself use a held
                // leg. Account::record already enforces one debit per leg.
                if assigned.is_none_or(|pair| !pair.contains(&payment.input)) {
                    self.inputs.try_reserve(1).map_err(|_| io::ErrorKind::OutOfMemory)?;
                    self.inputs.push(source(payment.input)?);
                }
                self.ids.try_reserve(1).map_err(|_| io::ErrorKind::OutOfMemory)?;
                self.ids.push(id);
            }
        }
        Ok(())
    }

    // A direct deposit spends its own payment inputs. Include them in
    // this edge's collision check, never in the supplier's earnings.
    pub(super) fn deposit(&mut self, route: &Route, claim: Hash64, (main, reference): Charges) -> io::Result<()> {
        if self.sealed {
            return Err(invalid());
        }
        let count = 1 + usize::from(reference.is_some());
        self.inputs.try_reserve(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        self.ids.try_reserve(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        for (tx, input, _, _) in std::iter::once(main).chain(reference) {
            if held_elsewhere(route, claim, input)? {
                return Err(invalid());
            }
            self.inputs.push(funding::paid_source(route, input)?);
            self.ids.push(tx);
        }
        Ok(())
    }

    pub(in super::super) fn check_edge(&mut self, route: &Route, now: Observed) -> io::Result<()> {
        self.seal()?;
        if !self.inputs.is_empty() {
            // The child contains this edge's own receipts. Match older
            // requests and replies separately: an answer can be new even
            // when its request (possibly at the same clocks) is not.
            // This includes charges of claims outside the active calendar.
            check_debits(route, |claim, at, tx, point| {
                let current = match at {
                    PaidAt::Turn(observed) => observed == now,
                    PaidAt::Direct(block) => block == now.block,
                };
                if !current {
                    return Ok(self.overlaps(tx, source(point)?, None));
                }
                // append() includes older held pairs on restore. edge()
                // projects only newly assigned pairs. Consult the child
                // owner after all releases and handoffs, not a partially
                // updated claim loop. A single leg can remain assigned
                // to its own claim even after a voluntary payment.
                held_elsewhere(route, claim, point)
            })?;
            docket::check_consumed(route, self)?;
        }
        Ok(())
    }

    pub(in super::super) fn seal(&mut self) -> io::Result<()> {
        if !self.sealed {
            for index in [&mut self.inputs, &mut self.ids] {
                index.sort_unstable();
                if index.windows(2).any(|pair| pair[0] == pair[1]) {
                    return Err(invalid());
                }
            }
            self.sealed = true;
        }
        Ok(())
    }

    fn overlaps(&self, tx: Hash64, ordinary: Hash64, locked: Option<Hash64>) -> bool {
        self.ids.binary_search(&tx).is_ok()
            || [Some(ordinary), locked].into_iter().flatten().any(|id| self.inputs.binary_search(&id).is_ok())
    }

    fn separate(&self, tx: Hash64, ordinary: Hash64, locked: Option<Hash64>) -> io::Result<()> {
        if !self.sealed || self.overlaps(tx, ordinary, locked) {
            return Err(invalid());
        }
        Ok(())
    }

    pub(in super::super) fn check(&mut self, records: &[Carrier]) -> io::Result<()> {
        self.seal()?;
        for event in records {
            self.separate(event.tx, event.ordinary, event.locked.map(|(id, _)| id))?;
            if event.retired_deposit_source()?.is_some_and(|id| self.inputs.binary_search(&id).is_ok()) {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

// A client's prospective UTXO still needs the historical spent check
// after a provider role, reservation or actual response pair has moved.
pub(in super::super) fn check_proposed(
    route: &Route,
    ordinary: TransactionOutpoint,
    deposit: Option<TransactionOutpoint>,
) -> io::Result<()> {
    check_debits(route, |_, _, _, point| Ok(point == ordinary || Some(point) == deposit))
}

// The signed docket retains source hashes, not the original outpoints.
// Match all prior fees against the candidate's existing projections,
// including retired duties, without retaining a second history index.
pub(in super::super) fn check_carried(route: &Route, txs: &BTreeSet<Hash64>, consumed: &BTreeSet<Hash64>) -> io::Result<()> {
    // On replay the populated UTXO parent is no longer available. The
    // selected owner index still protects unspent assignments, even if
    // their last response belongs to an earlier accepting block.
    funding::visit_held(route, |point| {
        if consumed.contains(&source(point)?) {
            return Err(invalid());
        }
        Ok(())
    })?;
    check_debits(route, |_, _, tx, point| Ok(txs.contains(&tx) || consumed.contains(&source(point)?)))
}

// A future EXEC cannot use a spent material input as an original
// funding source. Read the same paid turns as First preflight, including
// retired claims. An assignment alone has not consumed either output.
pub(in super::super) fn check_fee_sources(route: &Route, conflicts: impl Fn(Hash64) -> bool) -> io::Result<()> {
    check_debits(route, |_, _, _, point| Ok(conflicts(source(point)?)))
}

// A material transaction is accepted on its carrier's selected child.
// Even at equal DAA the tip's own inputs still belong to the pre-spend
// view. The same request may be named by several coordinates, so this
// predicate only checks custody and never accumulates paid amounts.
pub(super) fn check_retired(
    route: &Route,
    tip: (Hash64, u64),
    check: impl Fn(TransactionOutpoint) -> io::Result<()>,
) -> io::Result<()> {
    check_debits(route, |_, at, _, point| {
        let block = match at {
            PaidAt::Turn(observed) => {
                if observed.daa > tip.1 || observed.block == tip.0 && observed.daa != tip.1 {
                    return Err(invalid());
                }
                observed.block
            }
            PaidAt::Direct(block) => block,
        };
        if block != tip.0 {
            check(point)?;
        }
        Ok(false)
    })
}

impl State {
    /// Reject reuse of the fees of replacements located in selected
    /// history. This is a negative check only. The caller still owns
    /// carrier authentication, selected acceptance and the UTXO fold.
    pub fn check_gc2_replacement_conflicts_v3(
        &self,
        located: impl Iterator<Item = io::Result<(Hash64, Hash64, Hash64)>> + Clone,
        retired: Option<&dyn Fn(TransactionOutpoint) -> io::Result<()>>,
    ) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        check_replacements(route, self.last_point().ok_or_else(invalid)?.block, located, retired)
    }

    /// Replacement fees and resolved notices are both absent from the
    /// current per-coordinate rows. Check the two sets together, including
    /// collisions between them, without revisiting every docket per fee.
    pub fn check_gc2_displaced_fees_v3(
        &self,
        replacements: impl Iterator<Item = io::Result<(Hash64, Hash64, Hash64)>> + Clone,
        notices: impl Iterator<Item = (Hash64, Hash64)> + Clone,
        retired: Option<&dyn Fn(TransactionOutpoint) -> io::Result<()>>,
    ) -> io::Result<()> {
        if replacements.clone().next().is_none() && notices.clone().next().is_none() {
            return Ok(());
        }
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        check_displaced(route, self.last_point().ok_or_else(invalid)?.block, replacements, notices, retired)
    }

    /// Check actual request, reply and initial direct inputs, including reference fees.
    /// A reserved response pair or unspent change is not a payment.
    pub fn check_gc2_retired_material_inputs_v3(&self, check: impl Fn(TransactionOutpoint) -> io::Result<()>) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let tip = self.last_point().ok_or_else(invalid)?;
        check_retired(route, (tip.block, tip.daa_score), check)
    }
}

// The native case of a late replacement still names the original
// request. Use only the independently reopened block, never that request
// or the presence of a payment row, to identify the replacement fees.
fn check_replacements(
    route: &Route,
    tip: Hash64,
    located: impl Iterator<Item = io::Result<(Hash64, Hash64, Hash64)>> + Clone,
    retired: Option<&dyn Fn(TransactionOutpoint) -> io::Result<()>>,
) -> io::Result<()> {
    check_displaced(route, tip, located, std::iter::empty(), retired)
}

fn check_displaced(
    route: &Route,
    tip: Hash64,
    replacements: impl Iterator<Item = io::Result<(Hash64, Hash64, Hash64)>> + Clone,
    notices: impl Iterator<Item = (Hash64, Hash64)> + Clone,
    retired: Option<&dyn Fn(TransactionOutpoint) -> io::Result<()>>,
) -> io::Result<()> {
    let located = replacements
        .map(|row| row.map(|(claim, actor, block)| (claim, Some(actor), block)))
        .chain(notices.map(|(claim, block)| Ok((claim, None, block))));
    let legs = located.clone().try_fold(0usize, |count, position| {
        position?;
        count.checked_add(2).ok_or_else(invalid)
    })?;
    if legs == 0 {
        return Ok(());
    }
    let bytes = legs.checked_mul(std::mem::size_of::<[Hash64; 2]>()).ok_or_else(invalid)?;
    let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes as u64)
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
    let mut spent = Spent::default();
    spent.inputs.try_reserve_exact(legs).map_err(|_| io::ErrorKind::OutOfMemory)?;
    spent.ids.try_reserve_exact(legs).map_err(|_| io::ErrorKind::OutOfMemory)?;
    if let Some(held) = &lease {
        held.materialized_v1();
    }
    for position in located {
        let (claim, actor, block) = position?;
        let fees = charges(route, block)?;
        if let Some(actor) = actor {
            let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
            if duty.request.block == block || duty.reply.is_some() || duty.inconclusive.is_some_and(|cut| cut.block == block) {
                return Err(invalid());
            }
        } else if block == tip || fees.1.is_none() || !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
            // A resolved notice necessarily has a distinct selected successor.
            return Err(invalid());
        }
        spent.deposit(route, claim, fees)?;
        // A tip carrier is still in its pre-spend view. Its selected
        // child or the pending tip reader checks both inputs separately.
        if block != tip
            && let Some(check) = retired
        {
            for (_, point, _, _) in std::iter::once(fees.0).chain(fees.1) {
                check(point)?;
            }
        }
    }
    // Every displaced fee shares one projection. None can be its
    // own supplier turn, live capacity notice or initial direct case.
    spent.seal()?;
    // A historical single-claim query has no global custody view. Its
    // trail checks the selected turns without scanning other journals.
    if retired.is_none() {
        return Ok(());
    }
    check_debits(route, |_, _, tx, point| Ok(spent.overlaps(tx, source(point)?, None)))?;
    docket::check_consumed(route, &mut spent)
}

fn check_debits(route: &Route, conflicts: impl Fn(Hash64, PaidAt, Hash64, TransactionOutpoint) -> io::Result<bool>) -> io::Result<()> {
    // Initial direct deposits do not create a supplier duty. Read the
    // selected claim's bounded native case range, even after evidence
    // release. Replacements still name the old request and are checked
    // separately against the original selected delta.
    // Skip claims with no coordinates and leave other profiles alone.
    if rows(route, CLAIM).next().is_some() {
        exhaustion::visit(route, |claim, block, leg| {
            if conflicts(claim, PaidAt::Direct(block), leg.transaction, leg.input)? {
                return Err(invalid());
            }
            Ok(())
        })?;
        let first = (TABLE, OPENING_COUNT.to_vec());
        for ((_, k), _) in route.aux.range(first..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(OPENING_COUNT)) {
            let Ok(id) = k[OPENING_COUNT.len()..].try_into() else { continue };
            let claim = Hash64::from_bytes(id);
            if !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
                continue;
            }
            direct::visit(route, claim, |case, _, main, extra| {
                for leg in std::iter::once(main).chain(extra) {
                    if conflicts(claim, PaidAt::Direct(case.request), leg.transaction, leg.input)? {
                        return Err(invalid());
                    }
                }
                Ok(())
            })?;
        }
    }
    let prefix = [court::TAG.as_slice(), &[KIND]].concat();
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        if !is_row(k) {
            return Err(invalid());
        }
        // index(claim, coordinate) is fixed-width and is independent of
        // the material payer, who can serve more than one claim.
        let (claim, _) = k[prefix.len()..].split_first_chunk::<64>().ok_or_else(invalid)?;
        let claim = Hash64::from_bytes(*claim);
        let duty: Duty = borsh::from_slice(raw)?;
        for (at, (main, reference)) in std::iter::once((duty.request, duty.paid)).chain(duty.reply) {
            for (tx, point, _, _) in std::iter::once(main).chain(reference) {
                if conflicts(claim, PaidAt::Turn(at), tx, point)? {
                    return Err(invalid());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn input(n: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(h(n), 0)
    }
    fn at(n: u64) -> Observed {
        Observed { block: h(n), daa: 42, ms: n }
    }
    fn fee(n: u64) -> Debit {
        (h(n), input(n + 100), h(n + 200), 3)
    }

    #[test]
    fn resolved_capacity_fees_share_one_retired_input_set_with_selected_replacements() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let (claim, actor, block) = (h(20), h(21), h(22));
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 45,
            request: at(6),
            paid: (fee(10), None),
            reply: None,
            inconclusive: None,
        };
        route.aux.insert((TABLE, key(CLAIM, claim)), vec![]);
        route.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
        let pack =
            |(transaction, input, payer, fee): Debit| borsh::to_vec(&MaterialPayment { transaction, input, payer, fee }).unwrap();
        route.aux.insert((TABLE, public_key(MATERIAL_PAYMENT, block)), pack(fee(11)));
        for (carrier, n) in [(h(14), 30), (h(15), 32)] {
            route.aux.insert((TABLE, public_key(MATERIAL_PAYMENT, carrier)), pack(fee(n)));
            route.aux.insert((TABLE, public_key(REFERENCE_PAYMENT, carrier)), pack(fee(n + 1)));
        }
        let check = |r: &Route, seen: &dyn Fn(TransactionOutpoint) -> io::Result<()>| {
            check_displaced(
                r,
                block,
                [(claim, actor, block)].into_iter().map(Ok),
                [(claim, h(14)), (claim, h(15))].into_iter(),
                Some(seen),
            )
        };
        let seen = std::cell::RefCell::new(Vec::new());
        check(&route, &|input| {
            seen.borrow_mut().push(input);
            Ok(())
        })
        .unwrap();
        assert_eq!(seen.into_inner(), (30..34).map(|n| fee(n).1).collect::<Vec<_>>());
        let missing = |p| if p == fee(33).1 { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) };
        assert_eq!(check(&route, &missing).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for n in [10, 11, 30, 31, 32] {
            route.aux.insert((TABLE, public_key(REFERENCE_PAYMENT, h(15))), pack(fee(n)));
            assert!(check(&route, &|_| Ok(())).is_err());
        }
    }

    #[test]
    fn selected_replacement_retires_both_inputs_only_after_its_child_and_reopens_on_detach() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 45,
            request: at(6),
            paid: (fee(10), None),
            reply: None,
            inconclusive: None,
        };
        let (claim, actor, block) = (h(20), h(21), h(22));
        let selected = [(claim, actor, block)];
        let next = h(23);
        route.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
        let pack =
            |(transaction, input, payer, fee): Debit| borsh::to_vec(&MaterialPayment { transaction, input, payer, fee }).unwrap();
        let main = (TABLE, public_key(MATERIAL_PAYMENT, block));
        let extra = (TABLE, public_key(REFERENCE_PAYMENT, block));
        let accept = |_: TransactionOutpoint| Ok(());
        let check = |route: &Route| check_replacements(route, next, selected.into_iter().map(Ok), Some(&accept));
        route.aux.insert(extra.clone(), pack(fee(12)));
        assert!(check(&route).is_err());
        route.aux.insert(main.clone(), pack(fee(11)));
        check(&route).unwrap();
        let never = |_: TransactionOutpoint| -> io::Result<()> { panic!("no accepting child") };
        check_replacements(&route, block, selected.into_iter().map(Ok), Some(&never)).unwrap();
        check_replacements(&route, next, std::iter::empty().map(Ok), Some(&never)).unwrap();
        assert!(check_replacements(&route, next, selected.into_iter().chain(selected).map(Ok), Some(&accept)).is_err());
        for n in 11..=12 {
            let point = fee(n).1;
            let busy = |p| if p == point { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) };
            let error = check_replacements(&route, next, selected.into_iter().map(Ok), Some(&busy)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
            let booked = (TABLE, key(SOURCE, source(point).unwrap()));
            route.aux.insert(booked.clone(), borsh::to_vec(&h(71)).unwrap());
            assert!(check(&route).is_err());
            route.aux.remove(&booked);
            let assigned = (TABLE, supplier_input_key(point));
            route.aux.insert((TABLE, key(RESPONSE, h(72))), Vec::new());
            route.aux.insert(assigned.clone(), borsh::to_vec(&h(72)).unwrap());
            assert!(check(&route).is_err());
            route.aux.remove(&assigned);
            check(&route).unwrap();
        }
        // The old request and its later replacement remain distinct
        // expenses. One may not borrow the other's tx or input.
        for duplicate in [(h(10), input(80), h(50), 1), (h(80), fee(10).1, h(50), 1)] {
            route.aux.insert(extra.clone(), pack(duplicate));
            assert!(check(&route).is_err());
        }
        route.aux.remove(&extra);
        check(&route).unwrap();
        // A locator without the independently selected payment does not
        // turn the original request itself into a replacement.
        route.aux.insert((TABLE, public_key(MATERIAL_PAYMENT, duty.request.block)), pack(fee(13)));
        let prior = [(claim, actor, duty.request.block)];
        assert!(check_replacements(&route, next, prior.into_iter().map(Ok), Some(&accept)).is_err());
    }

    #[test]
    fn auxiliary_response_debit_cannot_reappear_as_a_different_claims_fee_or_deposit() {
        let mut first = Account::default();
        first.record_fees(at(7), (fee(1), Some(fee(2))), true).unwrap();
        let mut second = Account::default();
        second.record_fees(at(8), (fee(3), None), false).unwrap();
        let mut paid = Spent::default();
        paid.append(&first.receipts).unwrap();
        paid.append(&second.receipts).unwrap();
        paid.seal().unwrap();
        let reference = source(fee(2).1).unwrap();
        let fresh = source(input(700)).unwrap();
        let nonspent = source(input(701)).unwrap();
        paid.separate(h(90), fresh, Some(nonspent)).unwrap();
        assert!(paid.separate(h(90), reference, None).is_err());
        assert!(paid.separate(h(90), fresh, Some(reference)).is_err());
        assert!(paid.separate(fee(3).0, fresh, None).is_err());
        assert!(paid.append(&second.receipts).is_err());

        for duplicate in [(h(81), fee(2).1, h(11), 1), (fee(2).0, input(82), h(11), 1)] {
            let mut other = Account::default();
            other.record_fees(at(10), (duplicate, None), false).unwrap();
            let mut restore = Spent::default();
            restore.append(&other.receipts).unwrap();
            restore.append(&first.receipts).unwrap();
            assert!(restore.seal().is_err());
        }
    }

    #[test]
    fn releasing_the_pair_only_frees_the_still_unspent_leg() {
        let mut a = Account::default();
        a.record_fees(at(7), (fee(1), None), true).unwrap();
        let current = [fee(1).1, input(71)];
        for held in [true, false] {
            a.receipts.responses = Some(court::ResponseFunding {
                original: current,
                current,
                payer: fee(1).2,
                maximum: 80,
                remaining: 77,
                supplier_paid: 3,
                third_party_paid: 0,
                held,
            });
            let mut paid = Spent::default();
            paid.append(&a.receipts).unwrap();
            paid.seal().unwrap();
            assert!(paid.separate(h(90), source(current[0]).unwrap(), None).is_err());
            assert_eq!(paid.separate(h(90), source(current[1]).unwrap(), None).is_err(), held);
        }
    }

    #[test]
    fn paired_change_is_held_on_its_response_edge_until_release_but_never_recharged() {
        let mut a = Account::default();
        let main = fee(10);
        let reference = (h(11), input(111), main.2, 3);
        a.record_fees(at(8), (main, Some(reference)), true).unwrap();
        let original = [main.1, reference.1];
        let current = [input(10), input(11)];
        for held in [true, false] {
            a.receipts.responses = Some(court::ResponseFunding {
                original,
                current,
                payer: main.2,
                maximum: 10,
                remaining: 4,
                supplier_paid: 6,
                third_party_paid: 0,
                held,
            });
            let mut edge = Spent::default();
            edge.edge(&a.receipts, at(8), at(6)).unwrap();
            edge.seal().unwrap();
            let mut restored = Spent::default();
            restored.append(&a.receipts).unwrap();
            restored.seal().unwrap();
            assert_eq!(edge.inputs, restored.inputs);
            assert_eq!(edge.ids, restored.ids);
            for point in original {
                assert!(edge.separate(h(90), source(point).unwrap(), None).is_err());
            }
            for point in current {
                assert_eq!(edge.separate(h(90), source(input(300)).unwrap(), Some(source(point).unwrap())).is_err(), held);
            }
            let mut quiet = Spent::default();
            quiet.edge(&a.receipts, Observed { block: h(9), ..at(8) }, at(6)).unwrap();
            assert!(quiet.inputs.is_empty() && quiet.ids.is_empty());
        }
    }

    #[test]
    fn selected_child_retires_both_material_inputs_but_not_tip_debits_or_change() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let request = at(6);
        let reply = Observed { block: h(7), ..request };
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request,
            paid: (fee(10), Some(fee(11))),
            reply: Some((reply, (fee(12), Some(fee(13))))),
            inconclusive: None,
        };
        let key = (TABLE, index(h(20), h(21)));
        route.aux.insert(key.clone(), borsh::to_vec(&duty).unwrap());
        let check =
            |tip: Observed, live| check_retired(&route, (tip.block, tip.daa), |p| if p == live { Err(invalid()) } else { Ok(()) });
        for n in 10..=13 {
            assert_eq!(check(reply, fee(n).1).is_ok(), n >= 12);
            assert!(check(at(8), fee(n).1).is_err());
            check(at(8), input(n)).unwrap();
        }
        assert!(check(Observed { daa: 43, ..reply }, input(10)).is_err());
        let busy = check_retired(&route, (reply.block, reply.daa), |_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(busy.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        // Detaching the answer returns the request to the pre-spend tip.
        route.aux.insert(key, borsh::to_vec(&Duty { reply: None, ..duty }).unwrap());
        check_retired(&route, (request.block, request.daa), |_| unreachable!()).unwrap();
    }

    #[test]
    fn response_edge_excludes_only_its_own_receipts_and_matches_restore_after_detach() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let now = at(7);
        let earlier = Observed { block: h(6), ..now };
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request: earlier,
            paid: (fee(10), Some(fee(11))),
            reply: Some((now, (fee(12), Some(fee(13))))),
            inconclusive: None,
        };
        let key = (TABLE, index(h(20), h(21)));
        route.aux.insert(key.clone(), borsh::to_vec(&duty).unwrap());
        let mut account = Account::default();
        account.record(h(21), duty).unwrap();
        let mut edge = Spent::default();
        edge.edge(&account.receipts, now, at(5)).unwrap();
        edge.check_edge(&route, now).unwrap();
        let mut concurrent = Account::default();
        concurrent.record_fees(now, ((h(79), fee(11).1, h(80), 3), None), false).unwrap();
        let mut collision = Spent::default();
        collision.edge(&concurrent.receipts, now, at(4)).unwrap();
        assert!(collision.check_edge(&route, now).is_err());

        // A different claim cannot reuse a prior transaction or a prior
        // input. The request and answer can share both clocks.
        let next = Observed { block: h(8), ..now };
        for n in 10..=13 {
            let (tx, point, payer, amount) = fee(n);
            for duplicate in [(h(77), point, payer, amount), (tx, input(87), payer, amount)] {
                let mut other = Account::default();
                other.record_fees(next, (duplicate, None), false).unwrap();
                let mut restored = Spent::default();
                restored.append(&other.receipts).unwrap();
                restored.append(&account.receipts).unwrap();
                assert!(restored.seal().is_err());
                let mut edge = Spent::default();
                edge.edge(&other.receipts, next, at(3)).unwrap();
                assert!(edge.check_edge(&route, next).is_err());
                route.aux.insert(key.clone(), borsh::to_vec(&Duty { reply: None, ..duty }).unwrap());
                assert_eq!(edge.check_edge(&route, next).is_ok(), n >= 12);
                route.aux.insert(key.clone(), borsh::to_vec(&duty).unwrap());
                assert!(edge.check_edge(&route, next).is_err());
            }
        }
    }

    #[test]
    fn a_material_debit_cannot_leave_an_older_foreign_response_pair_funded_on_the_same_edge() {
        let claim = h(20);
        let other = h(22);
        let coordinate = h(21);
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        // Only the existing ownership index and the projected receipts
        // are under test. No carrier signature or new duty is created.
        for id in [claim, other] {
            route.aux.insert((TABLE, key(RESPONSE, id)), vec![]);
        }
        let now = at(7);
        let earlier = Observed { block: h(6), ..now };
        let paid = (fee(12), Some(fee(13)));
        for response in [false, true] {
            let duty = Duty {
                owner: (h(3), PalwBondKeyV2(input(4)), 1),
                deadline: 50,
                request: if response { earlier } else { now },
                paid: if response { (fee(10), None) } else { paid },
                reply: response.then_some((now, paid)),
                inconclusive: None,
            };
            route.aux.insert((TABLE, index(claim, coordinate)), borsh::to_vec(&duty).unwrap());
            let mut account = Account::default();
            account.record(coordinate, duty).unwrap();
            let mut live = Spent::default();
            live.edge(&account.receipts, now, at(5)).unwrap();
            for (_, point, payer, _) in [paid.0, paid.1.unwrap()] {
                let pair = [point, input(70)];
                let owner = (TABLE, supplier_input_key(point));
                let other_leg = (TABLE, supplier_input_key(pair[1]));
                let held = court::ResponseFunding {
                    original: pair,
                    current: pair,
                    payer,
                    maximum: 80,
                    remaining: 80,
                    supplier_paid: 0,
                    third_party_paid: 0,
                    held: true,
                };
                let mut restored = Spent::default();
                restored.append(&account.receipts).unwrap();
                restored.append(&court::MaterialAccount { responses: Some(held), ..Default::default() }).unwrap();
                assert!(restored.seal().is_err());
                for k in [&owner, &other_leg] {
                    route.aux.insert(k.clone(), borsh::to_vec(&other).unwrap());
                }
                assert!(live.check_edge(&route, now).is_err());
                // Release both unspent inputs first. An unrelated output
                // of the same transaction does not conflict with this debit.
                route.aux.remove(&owner);
                route.aux.remove(&other_leg);
                let sibling = (TABLE, supplier_input_key(TransactionOutpoint::new(point.transaction_id, 256)));
                route.aux.insert(sibling.clone(), borsh::to_vec(&other).unwrap());
                live.check_edge(&route, now).unwrap();
                route.aux.remove(&sibling);
                // Detaching that release restores the original conflict.
                route.aux.insert(owner.clone(), borsh::to_vec(&other).unwrap());
                assert!(live.check_edge(&route, now).is_err());
                route.aux.insert(owner.clone(), vec![1]);
                assert!(live.check_edge(&route, now).is_err());
                route.aux.insert(owner.clone(), borsh::to_vec(&claim).unwrap());
                live.check_edge(&route, now).unwrap();
                let mut own = Spent::default();
                account.receipts.responses = Some(held);
                own.append(&account.receipts).unwrap();
                own.seal().unwrap();
                account.receipts.responses = None;
                // A legacy assignment alone is outside this projection.
                route.aux.insert(owner.clone(), borsh::to_vec(&h(88)).unwrap());
                live.check_edge(&route, now).unwrap();
                route.aux.remove(&owner);
            }
        }
    }

    #[test]
    fn original_grant_rejects_retired_material_debits_but_accepts_unspent_change() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request: at(6),
            paid: (fee(10), None),
            reply: Some((at(7), (fee(11), Some(fee(12))))),
            inconclusive: None,
        };
        let reservation = h(30);
        let retired = (TABLE, index(h(20), h(21)));
        route.aux.insert((TABLE, key(REGISTER, reservation)), vec![]);
        route.aux.insert(retired.clone(), borsh::to_vec(&duty).unwrap());
        let mut state = State::genesis();
        state.kernel_route = Some(route);
        let check = |state: &State, pair| {
            let accepted = state.gc2_court_response_inputs_v3(reservation, pair).is_ok();
            let account = court::MaterialAccount {
                responses: Some(court::ResponseFunding {
                    original: pair,
                    current: pair,
                    payer: h(70),
                    maximum: 10,
                    remaining: 10,
                    supplier_paid: 0,
                    third_party_paid: 0,
                    held: true,
                }),
                ..Default::default()
            };
            let mut edge = Spent::default();
            edge.edge(&account, at(9), at(9)).unwrap();
            assert_eq!(accepted, edge.check_edge(state.kernel_route.as_ref().unwrap(), at(9)).is_ok());
            accepted
        };
        for n in 10..=12 {
            assert!(!check(&state, [fee(n).1, input(300)]));
            assert!(!check(&state, [input(300), fee(n).1]));
            assert!(check(&state, [input(300), input(n)]));
        }
        state.kernel_route.as_mut().unwrap().aux.remove(&retired);
        assert!(check(&state, [fee(10).1, fee(12).1]));
    }

    #[test]
    fn first_projection_reopens_other_claims_material_inputs_and_transactions_after_slot_release() {
        use court::{accepted::Record, upload::test_filing_prefix};
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request: at(6),
            paid: (fee(10), Some(fee(11))),
            reply: Some((at(7), (fee(12), Some(fee(13))))),
            inconclusive: None,
        };
        let k = (TABLE, index(h(20), h(21)));
        route.aux.insert(k.clone(), borsh::to_vec(&duty).unwrap());
        let (book, last) = test_filing_prefix();
        let entry = &book.entries[&last.case];
        let project = |route: &Route, tx, ordinary, locked| {
            let mut start = entry.start.clone();
            start.source = source(locked).unwrap();
            let first = Carrier {
                authenticated_input: None,
                profile: book.scope.profile,
                source_daa: 6,
                at: entry.origin,
                source_block: h(50),
                tx,
                actor: start.payer,
                ordinary: source(ordinary).unwrap(),
                receiver: entry.parts[0].fee_recipient,
                locked: Some((start.source, start.quote.total().unwrap())),
                record: Record::First(start, Vec::new(), entry.parts[0].data.clone()),
            };
            docket::carried(route, first.claim(), first.at.block, &[first])
        };
        for n in 10..=13 {
            let (tx, point, _, _) = fee(n);
            assert!(project(&route, h(80), point, input(301)).is_err());
            assert!(project(&route, h(80), input(300), point).is_err());
            assert!(project(&route, tx, input(300), input(301)).is_err());
            // The fee input was consumed, its unused change was not.
            project(&route, h(80), input(300), input(n)).unwrap();
        }
        // The signed assignment can outlive the filing and a prior
        // response. A distinct output of the same transaction is free.
        let change = TransactionOutpoint::new(h(305), 256);
        let owner = (TABLE, super::super::super::super::supplier_input_key(change));
        route.aux.insert((TABLE, key(RESPONSE, h(20))), vec![]);
        route.aux.insert(owner.clone(), borsh::to_vec(&h(20)).unwrap());
        assert!(project(&route, h(80), input(300), change).is_err());
        project(&route, h(80), input(300), input(305)).unwrap();
        route.aux.remove(&owner);
        project(&route, h(80), input(300), change).unwrap();
        assert!(project(&route, h(80), input(300), fee(13).1).is_err());
        route.aux.insert(k.clone(), borsh::to_vec(&Duty { reply: None, ..duty }).unwrap());
        project(&route, h(80), fee(12).1, fee(13).1).unwrap();
        assert!(project(&route, h(80), input(300), fee(11).1).is_err());
        route.aux.remove(&k);
        project(&route, h(80), fee(10).1, fee(11).1).unwrap();
    }

    #[test]
    fn exec_sources_exclude_paid_material_inputs_even_without_a_docket_and_reopen_on_detach() {
        use court::{
            Calendar, notice,
            settlement::{Asset, Plan, Source},
        };
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request: at(6),
            paid: (fee(10), Some(fee(11))),
            reply: Some((at(7), (fee(12), Some(fee(13))))),
            inconclusive: None,
        };
        let row = (TABLE, index(h(20), h(21)));
        let (book, _) = court::upload::test_filing_prefix();
        // Only the preflight's original-source projection is exercised.
        // No activation, signed contract or payable storage is created.
        let propose = |route: &Route, point| {
            let s = Source {
                id: source(point).unwrap(),
                owner: h(41),
                currency: h(42),
                asset: Asset::Service,
                opening: 30,
                recipient: h(43),
                refund: h(44),
                burn: h(45),
                cap: 30,
            };
            let contract = Contract {
                scope: book.scope,
                limits: book.times.limits,
                calendar: Calendar { intervals: vec![(1, 10, [10; 9])], total: [10; 9], direct: [1; 9] },
                reservations: Vec::new(),
                sources: vec![s],
                failure: Plan { variants: std::array::from_fn(|_| vec![s]) },
                notice: notice::Bounds { fields: [1; notice::FIELDS] },
                g14_publication: h(30),
                economic_publication: h(31),
                service: h(32),
            };
            capacity::check_incoming(route, &[], &contract)
        };
        route.aux.insert(row.clone(), borsh::to_vec(&duty).unwrap());
        for n in 10..=13 {
            let point = fee(n).1;
            assert!(propose(&route, point).is_err());
            propose(&route, TransactionOutpoint::new(point.transaction_id, 1)).unwrap();
            let registered = (TABLE, key(SOURCE, source(point).unwrap()));
            route.aux.insert(registered.clone(), borsh::to_vec(&h(40)).unwrap());
            assert!(capacity::check_live(&route).is_err());
            route.aux.remove(&registered);
            capacity::check_live(&route).unwrap();
        }
        route.aux.insert(row.clone(), borsh::to_vec(&Duty { reply: None, ..duty }).unwrap());
        propose(&route, fee(13).1).unwrap();
        assert!(propose(&route, fee(11).1).is_err());
        route.aux.remove(&row);
        propose(&route, fee(11).1).unwrap();
    }

    #[test]
    fn filing_preflight_reopens_actual_fees_after_release_until_their_detach() {
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let duty = Duty {
            owner: (h(3), PalwBondKeyV2(input(4)), 1),
            deadline: 50,
            request: at(6),
            paid: (fee(10), None),
            reply: Some((at(7), (fee(11), Some(fee(12))))),
            inconclusive: None,
        };
        let k = (TABLE, index(h(20), h(21)));
        route.aux.insert(k.clone(), borsh::to_vec(&duty).unwrap());
        for n in 10..=12 {
            assert!(check_proposed(&route, fee(n).1, None).is_err());
            assert!(check_proposed(&route, input(300), Some(fee(n).1)).is_err());
        }
        check_proposed(&route, input(300), Some(input(301))).unwrap();
        route.aux.insert(k.clone(), borsh::to_vec(&Duty { reply: None, ..duty }).unwrap());
        check_proposed(&route, fee(11).1, Some(fee(12).1)).unwrap();
        assert!(check_proposed(&route, fee(10).1, None).is_err());
        route.aux.remove(&k);
        check_proposed(&route, fee(10).1, None).unwrap();
    }
}
