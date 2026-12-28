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
    // minimum[i] is the lowest next nonce from which the suffix can
    // finish. Every larger value through end.next is also feasible.
    let mut minimum = vec![end.next; rows.len() + 1];
    let mut seen = BTreeSet::new();
    let mut ambiguous = BTreeSet::new();
    for (i, (_, p)) in rows.iter().enumerate().rev() {
        let n = action(p.order.side)?.1;
        minimum[i] = minimum[i + 1];
        if p.payer == signer {
            if !(start.next..end.next).contains(&n) {
                return None;
            }
            if !seen.insert(n) {
                ambiguous.insert(n);
            }
            if n.checked_add(1)? == minimum[i] {
                minimum[i] = n;
            }
        }
    }
    if minimum[0] != start.next || ambiguous.is_empty() {
        return None;
    }
    let mut states = BTreeSet::from([start]);
    let mut target = None;
    for (i, &(id, p)) in rows.iter().enumerate() {
        let nonce = action(p.order.side)?.1;
        let local = p.payer == signer;
        let optional = local && ambiguous.contains(&nonce);
        let movement = matches!(p.order.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
        // Each book transition and each foreign nonce must be fixed.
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
            if optional && balances.next >= minimum[i + 1] {
                successors.insert(balances.clone());
            }
            if !local || (balances.next == nonce && nonce.checked_add(1)? >= minimum[i + 1]) {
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
