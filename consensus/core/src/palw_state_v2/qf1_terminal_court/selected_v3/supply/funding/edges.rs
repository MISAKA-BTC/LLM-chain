//! G14SUP02 ownership changes use the original native input index.
//! Read this delta in its forward orientation after redo and before undo.
//! Neither a failed publication nor expiry of the Court calendar releases
//! a supplier's pair: only release of its own native lot pointer can do so.
use super::super::super::super::SUPPLIER_INPUT_OWNER;
use super::*;
use crate::palw_state_v2::bmr1::Duty as Role;

fn tracked(route: &Route, claim: Hash64) -> bool {
    route.aux.contains_key(&(TABLE, key(RESPONSE, claim)))
}

// Supplier input keys use a big-endian output index, independently of
// Borsh's encoding of an outpoint in a material debit.
pub(in super::super) fn visit_held(route: &Route, mut visit: impl FnMut(TransactionOutpoint) -> io::Result<()>) -> io::Result<()> {
    for ((_, k), raw) in route
        .aux
        .range((TABLE, SUPPLIER_INPUT_OWNER.to_vec())..)
        .take_while(|((table, k), _)| *table == TABLE && k.starts_with(SUPPLIER_INPUT_OWNER))
    {
        if tracked(route, borsh::from_slice(raw)?) {
            if k.len() != 76 {
                return Err(invalid());
            }
            let tx = Hash64::from_bytes(k[8..72].try_into().map_err(|_| invalid())?);
            let index = u32::from_be_bytes(k[72..].try_into().map_err(|_| invalid())?);
            visit(TransactionOutpoint::new(tx, index))?;
        }
    }
    Ok(())
}

// Account::finish already checked both distinct required keys for each
// held pair. Count from the opposite direction once per restored snapshot
// to exclude extra assignments, including retired and unknown generations.
pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn check_owner_count(route: &Route, held: usize) -> io::Result<()> {
    let mut remaining = held.checked_mul(2).ok_or_else(invalid)?;
    visit_held(route, |_| {
        remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
        Ok(())
    })?;
    if remaining != 0 {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Default)]
struct Changes<'a> {
    added: BTreeSet<&'a [u8]>,
    removed: BTreeSet<&'a [u8]>,
    pointer: Option<(bool, PalwBondKeyV2, u64)>,
    issued: [bool; 2],
    allowance: Option<(Option<u64>, u64)>,
    successor: Option<(Option<Pair>, Pair)>,
}

fn replace<T: BorshDeserialize>(slot: &mut Option<(Option<T>, T)>, old: Option<&[u8]>, new: Option<&[u8]>) -> io::Result<()> {
    if slot.is_some() {
        return Err(invalid());
    }
    *slot = Some((old.map(borsh::from_slice).transpose()?, borsh::from_slice(new.ok_or_else(invalid)?)?));
    Ok(())
}

impl Changes<'_> {
    fn verify(
        mut self,
        terms: SupplierTerms,
        before: Option<court::ResponseFunding>,
        after: court::ResponseFunding,
    ) -> io::Result<()> {
        let created = before.is_none();
        let moved = before.is_some_and(|prior| prior.current != after.current);
        let released = self.pointer.is_some_and(|(opening, _, _)| !opening);
        if self.issued != [created; 2]
            || self.pointer != (created || released).then_some((created, terms.bond, terms.lot))
            || created && !after.held
            || released && after.held
            || moved && !after.held && !released
        {
            return Err(invalid());
        }
        let old_remaining = before.map(|p| p.remaining);
        let allowance = (old_remaining != Some(after.remaining)).then_some((old_remaining, after.remaining));
        let old_change = before.filter(|p| p.original != p.current).map(|p| p.current);
        if self.allowance != allowance || self.successor != moved.then_some((old_change, after.current)) {
            return Err(invalid());
        }
        if moved {
            remove_pair(&mut self.removed, before.ok_or_else(invalid)?.current)?;
        }
        if moved || created {
            remove_pair(&mut self.added, after.current)?;
        }
        if released {
            remove_pair(&mut self.removed, after.current)?;
        }
        if !self.removed.is_empty() || !self.added.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }
}

fn remove_pair(keys: &mut BTreeSet<&[u8]>, pair: Pair) -> io::Result<()> {
    for point in pair {
        if !keys.remove(supplier_input_key(point).as_slice()) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn check_edge(
    route: &Route,
    delta: &PalwStateDeltaV2,
) -> io::Result<()> {
    if rows(route, RESPONSE).next().is_none() {
        return Ok(());
    }
    let mut turn = observations::Edge::default();
    let mut changes = BTreeMap::<Hash64, Changes<'_>>::new();
    for entry in &delta.entries {
        let Entry::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        let (old, new) = (old.as_deref(), new.as_deref());
        turn.observe(route, k, old, new)?;
        if k.starts_with(SUPPLIER_INPUT_OWNER) {
            for (insert, raw) in [(false, old), (true, new)] {
                let Some(raw) = raw else { continue };
                let claim = borsh::from_slice(raw)?;
                if !tracked(route, claim) {
                    continue;
                }
                let edge = changes.entry(claim).or_default();
                let set = if insert { &mut edge.added } else { &mut edge.removed };
                if old.is_some() == new.is_some() || !set.insert(k.as_slice()) {
                    return Err(invalid());
                }
            }
        } else if crate::palw_bmr1::is_duty_pointer(TABLE, k) {
            if !tracked(route, Hash64::from_bytes(k[2..66].try_into().map_err(|_| invalid())?)) {
                continue;
            }
            let Some(raw) = old.or(new) else { continue };
            let ((bond, lot), (_, claim)) = crate::palw_bmr1::duty_pointer(k, raw)?;
            if tracked(route, claim) && *k == Role::Qf1Supplier.key(claim, bond) {
                if old.is_some() == new.is_some()
                    || changes.entry(claim).or_default().pointer.replace((new.is_some(), bond, lot)).is_some()
                {
                    return Err(invalid());
                }
            }
        } else if k.len() == 72
            && [SUPPLIER_CHANGE, SUPPLIER_FEE_REMAINING, SUPPLIER_FUNDING, SUPPLIER_TERMS].iter().any(|p| k.starts_with(*p))
        {
            let claim = Hash64::from_bytes(k[8..].try_into().map_err(|_| invalid())?);
            if !tracked(route, claim) {
                continue;
            }
            let edge = changes.entry(claim).or_default();
            if k.starts_with(SUPPLIER_CHANGE) {
                replace(&mut edge.successor, old, new)?;
            } else if k.starts_with(SUPPLIER_FEE_REMAINING) {
                replace(&mut edge.allowance, old, new)?;
            } else {
                let slot = usize::from(k.starts_with(SUPPLIER_FUNDING));
                if old.is_some() || new.is_none() || std::mem::replace(&mut edge.issued[slot], true) {
                    return Err(invalid());
                }
            }
        }
    }
    turn.finish(route, delta)?;
    for (claim, edge) in changes {
        let row: Selected = read(route, CLAIM, claim)?.ok_or_else(invalid)?;
        if row.claim != claim {
            return Err(invalid());
        }
        let mut account = Account::default();
        for actor in actors(route, claim) {
            let actor = actor?;
            let duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
            account.record(actor, duty)?;
        }
        account.finish(route, &row, None)?;
        let after = account.receipts.responses.ok_or_else(invalid)?;
        let (_, _, terms, grant): Frozen = read(route, RESPONSE, claim)?.ok_or_else(invalid)?;
        let before = if row.original.block == delta.point.block {
            None
        } else {
            Some(account.derive_before(after.payer, terms, grant, true, Some(delta.point.block))?)
        };
        edge.verify(terms, before, after)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(pair: &[Vec<u8>; 2]) -> BTreeSet<&[u8]> {
        pair.iter().map(Vec::as_slice).collect()
    }

    #[test]
    fn response_handoff_reopens_the_prior_pair_fees_and_release_on_the_same_edge() {
        use crate::palw_tb1::material_supplier::AttributionPolicy;
        let h = Hash64::from_u64_word;
        let pair = |n| [TransactionOutpoint::new(h(n), 0), TransactionOutpoint::new(h(n + 1), 0)];
        let terms = SupplierTerms {
            bond: PalwBondKeyV2(pair(100)[0]),
            lot: 5,
            principal: 20,
            maximum_total_fee: 33,
            max_until_exclusive: 500,
        };
        let grant = SupplierFunding {
            attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 2, protected_pair_mass: 400, relay_sompi_per_kg: 2 },
            inputs: pair(1),
            fees: [7, 4],
            reuse_response_change: true,
        };
        let payer = h(9);
        let mut a = Account::default();
        let first = a.derive(payer, terms, grant, true).unwrap();
        let old = pair(1).map(supplier_input_key);
        let new = pair(3).map(supplier_input_key);
        Changes {
            issued: [true; 2],
            added: keys(&old),
            pointer: Some((true, terms.bond, 5)),
            allowance: Some((None, 33)),
            ..Default::default()
        }
        .verify(terms, None, first)
        .unwrap();
        let cut = Observed { block: h(40), daa: 17, ms: 600 };
        a.record_fees(cut, ((h(3), pair(1)[0], payer, 7), Some((h(4), pair(1)[1], payer, 4))), true).unwrap();
        let after = a.derive(payer, terms, grant, true).unwrap();
        assert_eq!(a.derive_before(payer, terms, grant, true, Some(cut.block)).unwrap(), first);
        assert_eq!(a.derive_before(payer, terms, grant, true, Some(h(41))).unwrap(), after);
        let change = || Changes {
            added: keys(&new),
            removed: keys(&old),
            allowance: Some((Some(33), 22)),
            successor: Some((None, pair(3))),
            ..Default::default()
        };
        change().verify(terms, Some(first), after).unwrap();
        let mut partial = change();
        partial.removed.remove(old[1].as_slice());
        assert!(partial.verify(terms, Some(first), after).is_err());
        let mut wrong = change();
        wrong.allowance = Some((Some(32), 22));
        assert!(wrong.verify(terms, Some(first), after).is_err());
        let mut delayed = change();
        delayed.successor = None;
        assert!(delayed.verify(terms, Some(first), after).is_err());
        let closed = court::ResponseFunding { held: false, ..after };
        let close = || Changes { removed: keys(&new), pointer: Some((false, terms.bond, 5)), ..Default::default() };
        close().verify(terms, Some(after), closed).unwrap();
        assert!(close().verify(terms, Some(after), after).is_err());
        let mut stale = close();
        stale.removed = keys(&old);
        assert!(stale.verify(terms, Some(after), closed).is_err());
        let mut no_lot = close();
        no_lot.pointer = None;
        assert!(no_lot.verify(terms, Some(after), closed).is_err());
    }
}
