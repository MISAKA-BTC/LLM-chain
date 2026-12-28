//! Reconcile a mandatory movement in a partially resolved GC2 schedule.
//! Inactive IDs have already been removed. Never use the final balances to
//! select a subset of the surviving candidates.
use super::*;

pub(super) fn replay(
    signer: Hash64,
    point: AssetPoint,
    start: Balances,
    end: &Balances,
    rows: &[(Hash64, Packet)],
    mut trades: cross::Execution,
    change: impl Fn(Hash64, Packet) -> Option<Amounts>,
) -> Option<Amounts> {
    if rows.len() > MAX_TRANSFERS || end.next.checked_sub(start.next)? > rows.len() as u64 {
        return None;
    }
    // Each payer has an independent counter, but all payers can write
    // the same balances. The minimum for the suffix after a packet only
    // needs to be stored for the payer of that packet. Other payers'
    // suffixes did not change. Never walk a range supplied by the peer.
    let mut minimum_after = vec![0; rows.len()];
    let mut needed = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut ambiguous = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for (i, (id, p)) in rows.iter().enumerate().rev() {
        let n = action(p.order.side)?.1;
        let first = start.nonce(signer, p.payer)?;
        let limit = end.nonce(signer, p.payer)?;
        if !ids.insert(*id) || !(first..limit).contains(&n) {
            return None;
        }
        if !seen.insert((p.payer, n)) {
            ambiguous.insert((p.payer, n));
        }
        let next = needed.entry(p.payer).or_insert(limit);
        minimum_after[i] = *next;
        if n.checked_add(1)? == *next {
            *next = n;
        }
    }
    if !ids.contains(&point.transaction) || ambiguous.is_empty()
        || needed.iter().any(|(&payer, &n)| start.nonce(signer, payer) != Some(n))
    {
        return None;
    }
    let mut states = BTreeSet::from([start]);
    let mut target = None;
    for (i, &(id, p)) in rows.iter().enumerate() {
        let nonce = action(p.order.side)?.1;
        let local = p.payer == signer;
        let optional = ambiguous.contains(&(p.payer, nonce));
        let movement = matches!(p.order.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
        // Each book transition must have its own authenticated row.
        // No alternative may create a discretionary fill or reservation.
        if (optional && !movement) || (id == point.transaction && (!local || optional || !movement)) {
            return None;
        }
        let book = if movement {
            if palw_model_sell_window_v1(point.daa, p.order.deadline) != PalwModelSellWindowV1::Live {
                return None;
            }
            None
        } else {
            Some((change(id, p)?, trades.take(id)?))
        };
        let mut successors = BTreeSet::new();
        for mut balances in states {
            // Prune only by the remaining nonce interval. Invalid arithmetic
            // on a feasible path invalidates attribution for the whole read.
            let next = balances.nonce(signer, p.payer)?;
            if optional && next >= minimum_after[i] {
                successors.insert(balances.clone());
            }
            if next == nonce && nonce.checked_add(1)? >= minimum_after[i] {
                balances.advance(signer, p.payer, nonce)?;
                if let Some((effect, legs)) = &book {
                    effect.adjust_hold(balances.wallet(p.payer)?)?;
                    cross::Execution::credit(legs, &mut balances)?;
                } else {
                    let effect = balances.apply(p.payer, p.order)?;
                    if id == point.transaction {
                        // Check the result before merging equal states. A
                        // later overwrite may hide different prior allowances.
                        if target.as_ref().is_some_and(|old| old != &effect) {
                            return None;
                        }
                        target = Some(effect);
                    }
                }
                successors.insert(balances);
            } else if !optional {
                return None;
            }
            if successors.len() > MAX_TRANSFERS {
                return None;
            }
        }
        if successors.is_empty() {
            return None;
        }
        states = successors;
    }
    (trades.finished() && states.len() == 1 && states.contains(end)).then_some(())?;
    target
}
