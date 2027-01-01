//! Compare a released supplier account with its authenticated checkpoint.
//! A new receipt may only append a later selected event. Neither a missing
//! body nor a fee paid by another party identifies a defaulting supplier.
use super::*;
use crate::palw_state_v2::qf1_terminal_court::{MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_BLOCK, MATERIAL_FUNDED_INPUTS};

fn scoped(tag: &[u8; 8], claim: Hash64, actor: Hash64) -> Vec<u8> {
    [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat()
}

fn continuation(old: Option<Duty>, duty: Duty, mut later: impl FnMut(Observed) -> io::Result<u64>) -> io::Result<()> {
    if duty.reply.is_some() && duty.inconclusive.is_some() {
        return Err(invalid());
    }
    let request = if let Some(prior) = old {
        // A terminal observation belongs to this coordinate alone. An
        // unchanged total or another payment to the same key is irrelevant.
        if (Duty { reply: prior.reply, inconclusive: prior.inconclusive, ..duty }) != prior
            || (prior.reply.is_some() || prior.inconclusive.is_some()) && prior != duty
        {
            return Err(invalid());
        }
        if prior == duty {
            return Ok(());
        }
        None
    } else {
        Some(later(duty.request)?)
    };
    if let Some(at) = duty.reply.map(|pair| pair.0).or(duty.inconclusive) {
        let end = later(at)?;
        if request.is_some_and(|start| start >= end) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn coordinate(pin: &Route, tip: &Route, claim: Hash64, actor: Hash64, prior: Duty, current: Duty) -> io::Result<()> {
    let same = |key| {
        let k = (TABLE, key);
        pin.aux.get(&k) == tip.aux.get(&k)
    };
    let mut case: PanelMaterialCase = get(tip, material_key(claim, actor))?.ok_or_else(invalid)?;
    if case.pending != current.reply.is_none() {
        return Err(invalid());
    }
    case.pending = prior.reply.is_none();
    if pin.aux.get(&(TABLE, material_key(claim, actor))) != Some(&borsh::to_vec(&case)?)
        || !same(scoped(REQUEST_TURN, claim, actor))
        || !same(scoped(REQUEST_SUPPLIER, claim, actor))
        || !same(scoped(REQUEST_AT, claim, actor))
        || charges(pin, prior.request.block)? != prior.paid
        || get::<Hash64>(pin, public_key(OPENING_REPLY, actor))? != prior.reply.map(|(at, _)| at.block)
        || pin.aux.contains_key(&(TABLE, scoped(SUPPLIER_DEFAULT, claim, actor)))
    {
        return Err(invalid());
    }
    if let Some((at, paid)) = prior.reply
        && charges(pin, at.block)? != paid
    {
        return Err(invalid());
    }
    Ok(())
}

// An empty opportunity has either no funding or its original two
// inputs and observed values. A later handoff cannot rewrite that fact.
fn opportunity(
    pin: &Route,
    tip: &Route,
    claim: Hash64,
    actor: Hash64,
    later: impl FnOnce(Hash64, u64) -> io::Result<()>,
) -> io::Result<()> {
    let key = scoped(MATERIAL_EMPTY_BLOCK, claim, actor);
    let prior = get::<(Hash64, u64)>(pin, key.clone())?;
    let current = get::<(Hash64, u64)>(tip, key)?;
    if prior.is_some() && prior != current {
        return Err(invalid());
    }
    for tag in [MATERIAL_FUNDED_INPUTS, MATERIAL_FUNDED_BLOCK] {
        let k = (TABLE, scoped(tag, claim, actor));
        if prior.is_some() && pin.aux.get(&k) != tip.aux.get(&k) || prior.is_none() && pin.aux.contains_key(&k) {
            return Err(invalid());
        }
    }
    if let (None, Some((block, daa))) = (prior, current) {
        later(block, daa)?;
    }
    Ok(())
}

impl State {
    /// The caller has already reopened the tip's material account.
    /// Check both directions, including an entirely omitted old duty.
    /// Only events above the pin can require a header or an incoming edge.
    pub fn check_gc2_supplier_prefix_v3(
        &self,
        row: &Selected,
        snapshot: &Self,
        mut later: impl FnMut(Hash64, u64, Option<u64>) -> io::Result<u64>,
    ) -> io::Result<()> {
        let claim = row.claim;
        let tip = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let pin = snapshot.kernel_route.as_ref().ok_or_else(invalid)?;
        let prior = snapshot.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        let grant = (TABLE, key(RESPONSE, claim));
        if prior.original != row.original
            || prior.work != row.work
            || prior.reservation != row.reservation
            || prior.g14.is_some_and(|v| Some(v) != row.g14)
            || prior.certificate.is_some_and(|v| Some(v) != row.certificate)
            || prior.missed.is_some_and(|v| Some(v) != row.missed)
            || prior.adverse.is_some_and(|v| Some(v) != row.adverse)
            || prior.locked.is_some_and(|at| Some(at) != row.locked)
            || snapshot.qf1_deadlines(claim) != self.qf1_deadlines(claim)
            || snapshot.qf1_winner_trace_descriptor(claim) != self.qf1_winner_trace_descriptor(claim)
            || pin.aux.get(&grant) != tip.aux.get(&grant)
        {
            return Err(invalid());
        }
        if let (None, Some((at, _))) = (prior.missed, row.missed) {
            later(at.block, at.daa, Some(at.ms))?;
        }
        // A shared lock may close many coordinates at once. Authenticate
        // its selected position once for the whole account.
        let lock = match (prior.locked, row.locked) {
            (None, Some(at)) => Some((at, later(at.block, at.daa, Some(at.ms))?)),
            _ => None,
        };
        let mut remaining = 0usize;
        for actor in actors(pin, claim) {
            let actor = actor?;
            if !tip.aux.contains_key(&(TABLE, scoped(REQUEST_SUPPLIER, claim, actor))) {
                return Err(invalid());
            }
            remaining = remaining.checked_add(1).ok_or_else(invalid)?;
        }
        for actor in actors(tip, claim) {
            let actor = actor?;
            let duty: Duty = get(tip, index(claim, actor))?.ok_or_else(invalid)?;
            let old: Option<Duty> = get(pin, index(claim, actor))?;
            if let Some(original) = old {
                remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
                coordinate(pin, tip, claim, actor, original, duty)?;
            } else if prior.locked.is_some()
                || pin.aux.contains_key(&(TABLE, scoped(REQUEST_SUPPLIER, claim, actor)))
                || pin.aux.contains_key(&(TABLE, scoped(MATERIAL_EMPTY_BLOCK, claim, actor)))
            {
                return Err(invalid());
            }
            continuation(old, duty, |at| {
                if let Some((cut, score)) = lock
                    && cut == at
                {
                    return Ok(score);
                }
                later(at.block, at.daa, Some(at.ms))
            })?;
            opportunity(pin, tip, claim, actor, |block, daa| later(block, daa, None).map(drop))?;
        }
        if remaining != 0 {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn at(n: u64) -> Observed {
        Observed { block: h(n), daa: 42, ms: 100 }
    }
    fn payment(n: u64) -> MaterialPayment {
        MaterialPayment { transaction: h(n), input: TransactionOutpoint::new(h(n + 50), 0), payer: h(21), fee: 3 }
    }
    fn request() -> Duty {
        Duty {
            owner: (h(11), PalwBondKeyV2(TransactionOutpoint::new(h(12), 1)), 3),
            deadline: 50,
            request: at(1),
            paid: (debit(payment(30)).unwrap(), Some(debit(payment(31)).unwrap())),
            reply: None,
            inconclusive: None,
        }
    }
    fn route() -> Route {
        Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }

    #[test]
    fn supplier_prefix_preserves_the_paid_owner_across_pending_answer_and_unresolved_lock() {
        let pending = request();
        let answer = Duty { reply: Some((at(2), (debit(payment(32)).unwrap(), None))), ..pending };
        let locked = Duty { inconclusive: Some(at(3)), ..pending };
        let no_read = |_: Observed| -> io::Result<u64> { panic!("no new selected observation") };
        for prior in [pending, answer, locked] {
            continuation(Some(prior), prior, no_read).unwrap();
        }
        for outcome in [answer, locked] {
            continuation(Some(pending), outcome, |at| {
                assert_ne!(at, pending.request);
                Ok(8)
            })
            .unwrap();
            assert!(continuation(Some(outcome), pending, no_read).is_err());
            assert!(continuation(None, outcome, |_| Ok(8)).is_err());
            continuation(None, outcome, |pos| Ok(if pos == pending.request { 7 } else { 8 })).unwrap();
        }
        assert!(continuation(Some(answer), locked, no_read).is_err());
        assert!(continuation(Some(locked), answer, no_read).is_err());
        let mut changed = answer;
        changed.owner.2 += 1;
        assert!(continuation(Some(pending), changed, no_read).is_err());
        changed = answer;
        let (_, ((_, _, payer, _), _)) = changed.reply.as_mut().unwrap();
        *payer = h(66);
        assert!(continuation(Some(answer), changed, no_read).is_err());
        changed = pending;
        changed.paid.1.as_mut().unwrap().1.index = 10;
        assert!(continuation(Some(pending), changed, no_read).is_err());
        let missing = continuation(Some(pending), answer, |_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn original_supplier_case_keeps_the_same_root_and_both_charges_after_payload_release() {
        let mut pin = route();
        let mut tip = route();
        let claim = h(9);
        let actor = h(10);
        let old = request();
        let new = Duty { reply: Some((at(2), (debit(payment(32)).unwrap(), None))), ..old };
        let mut case = PanelMaterialCase {
            request: old.request.block,
            deadline: old.deadline,
            attempt: [1; 32],
            root: h(7),
            count: 2,
            index: 1,
            pending: true,
        };
        let material = (TABLE, material_key(claim, actor));
        for r in [&mut pin, &mut tip] {
            r.aux.insert((TABLE, scoped(REQUEST_SUPPLIER, claim, actor)), borsh::to_vec(&old.owner).unwrap());
            r.aux.insert((TABLE, scoped(REQUEST_AT, claim, actor)), borsh::to_vec(&(old.request.block, old.request.daa)).unwrap());
            for (key, n) in [(MATERIAL_PAYMENT, 30), (REFERENCE_PAYMENT, 31)] {
                r.aux.insert((TABLE, public_key(key, old.request.block)), borsh::to_vec(&payment(n)).unwrap());
            }
        }
        pin.aux.insert(material.clone(), borsh::to_vec(&case).unwrap());
        case.pending = false;
        tip.aux.insert(material.clone(), borsh::to_vec(&case).unwrap());
        let check = |pin: &Route, tip: &Route| coordinate(pin, tip, claim, actor, old, new);
        check(&pin, &tip).unwrap();
        let bad = (TABLE, scoped(SUPPLIER_DEFAULT, claim, actor));
        pin.aux.insert(bad.clone(), borsh::to_vec(&h(99)).unwrap());
        assert!(check(&pin, &tip).is_err());
        pin.aux.remove(&bad);
        case.root = h(8);
        tip.aux.insert(material.clone(), borsh::to_vec(&case).unwrap());
        assert!(check(&pin, &tip).is_err());
        case.root = h(7);
        tip.aux.insert(material, borsh::to_vec(&case).unwrap());
        pin.aux.remove(&(TABLE, public_key(REFERENCE_PAYMENT, old.request.block)));
        assert!(check(&pin, &tip).is_err());
    }

    #[test]
    fn later_change_cannot_rewrite_a_pinned_empty_opportunity_or_create_earlier_funding() {
        let mut pin = route();
        let mut tip = route();
        let (claim, actor) = (h(1), h(2));
        let k = |tag| (TABLE, scoped(tag, claim, actor));
        let empty = borsh::to_vec(&(h(3), 45u64)).unwrap();
        tip.aux.insert(k(MATERIAL_EMPTY_BLOCK), empty.clone());
        opportunity(&pin, &tip, claim, actor, |id, daa| {
            assert_eq!((id, daa), (h(3), 45));
            Ok(())
        })
        .unwrap();
        pin.aux.insert(k(MATERIAL_EMPTY_BLOCK), empty);
        let check = |a: &Route, b: &Route| opportunity(a, b, claim, actor, |_, _| panic!("already pinned"));
        check(&pin, &tip).unwrap();
        let balances = borsh::to_vec(&(h(3), 110u64, 75u64)).unwrap();
        let inputs = borsh::to_vec(&(h(3), [payment(30).input, payment(31).input])).unwrap();
        tip.aux.insert(k(MATERIAL_FUNDED_INPUTS), inputs.clone());
        tip.aux.insert(k(MATERIAL_FUNDED_BLOCK), balances.clone());
        assert!(check(&pin, &tip).is_err());
        pin.aux.insert(k(MATERIAL_FUNDED_INPUTS), inputs);
        pin.aux.insert(k(MATERIAL_FUNDED_BLOCK), balances);
        check(&pin, &tip).unwrap();
        tip.aux.insert(k(MATERIAL_FUNDED_BLOCK), borsh::to_vec(&(h(3), 109u64, 76u64)).unwrap());
        assert!(check(&pin, &tip).is_err());
        tip.aux.remove(&k(MATERIAL_EMPTY_BLOCK));
        assert!(check(&pin, &tip).is_err());
    }
}
