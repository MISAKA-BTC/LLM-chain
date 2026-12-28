//! Resolve surplus nonce candidates only in the authenticated processing
//! order. Never choose between candidates based on the final wallet delta.
use super::*;

enum Trace {
    Ambiguous,
    Unique(BTreeSet<Hash64>),
}

// Every actual writer must be in the list. Each success advances this
// (market, payer) once, with no gaps or resets. The earliest and latest
// possible positions bound each position of every successful subsequence.
// A missing embedding contradicts the two snapshots. Equal nonces in
// different packets are still different positions.
fn consumed(rows: &[(Hash64, u64)], first: u64, end: u64) -> Option<Trace> {
    if end.checked_sub(first)? > rows.len() as u64 || rows.len() > MAX_TRANSFERS {
        return None;
    }
    if rows.iter().map(|(id, _)| id).collect::<BTreeSet<_>>().len() != rows.len() {
        return None;
    }
    let mut winners = BTreeSet::new();
    let mut next = first;
    for &(id, nonce) in rows {
        if nonce == next && next < end {
            if !winners.insert(id) {
                return None;
            }
            next = next.checked_add(1)?;
        }
    }
    if next != end {
        return None;
    }
    for &(id, nonce) in rows.iter().rev() {
        if next > first && nonce == next - 1 {
            if !winners.contains(&id) {
                return Some(Trace::Ambiguous);
            }
            next -= 1;
        }
    }
    (next == first).then_some(Trace::Unique(winners))
}

impl AssetRows {
    /// None means the verified order and serial transitions contradict
    /// each other. An empty vector means no additional local projection.
    /// The caller has checked scope and both adjacent roots. Keep the original
    /// account projection even when a packet didn't consume its nonce. A debit
    /// or grant on any of these accounts must still reconcile. Failed deposits
    /// may have a separate refund, never reported as a POSITION movement here.
    pub(in super::super) fn resolve_writers(&mut self, after: &mut Self, point: AssetPoint) -> Option<Vec<Value>> {
        let (signer, target, local) = &self.scope;
        let positions = &self.foreign.positions;
        let Some(plan) = &positions.verified else { return Some(Vec::new()) };
        if positions.unavailable
            || self.foreign != after.foreign
            || plan.accepting != point.accepting
            || plan.parent != self.block
            || positions.packets.len() > MAX_TRANSFERS
            || positions
                .packets
                .get(&point.transaction)
                .is_none_or(|p| (p.payer, p.order, p.source, p.index) != (*signer, *target, point.source, point.source_index))
            || !local.iter().all(|(id, o)| positions.packets.get(id).is_some_and(|p| p.order == *o && p.payer == *signer))
            || positions.packets.iter().any(|(id, p)| {
                (p.payer == *signer) != local.contains_key(id)
                    || !plan.ranks.contains_key(&p.source)
                    || (p.order.model, p.order.genesis) != (target.model, target.genesis)
                    || action(p.order.side).is_none()
            })
        {
            return Some(Vec::new());
        }

        // Check the original body map before projecting out any slots.
        // For movement reads the foreign ask list must also be complete.
        // A placement query does not collect other sellers' fills.
        let movement = matches!(target.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
        if !(if movement { self.foreign.matches_positions(*signer) } else { self.foreign.matches_slots() }) {
            return None;
        }
        let listing = self.profile.is_some_and(|p| p.listing.is_some());
        let ordered = positions.schedule(self.block, listing, &cross::Execution::default())?;
        let mut groups = BTreeMap::<Hash64, Vec<(Hash64, u64)>>::new();
        for (id, p) in &ordered {
            groups.entry(p.payer).or_default().push((*id, action(p.order.side)?.1));
        }
        let mut inactive = BTreeSet::new();
        let mut evidence = Vec::new();
        for (payer, rows) in groups {
            let (first, end) = if payer == *signer {
                (self.action.next, after.action.next)
            } else if let (Some(a), Some(b)) = (&self.shared, &after.shared) {
                (a.nonce(*signer, payer)?, b.nonce(*signer, payer)?)
            } else {
                // No matching before/after pair for this external signer.
                // Preserve every possible writer in the ordinary checks.
                continue;
            };
            let Trace::Unique(winners) = consumed(&rows, first, end)? else { continue };
            if rows.len() == winners.len() {
                continue;
            }
            if payer == *signer {
                if rows.len() == 1 {
                    continue;
                }
                let mut all = Vec::with_capacity(rows.len());
                for (id, p) in ordered.iter().filter(|(_, p)| p.payer == payer) {
                    let priority = p.priority_cancel(listing);
                    all.push(json!({"transaction":id,"nonce":action(p.order.side)?.1.to_string(),
                        "source":p.source,"sourceIndex":p.index,"rank":plan.ranks.get(&p.source)?,
                        "priorityCancel":priority,"applied":winners.contains(id)}));
                }
                evidence = all;
                // Keep the original complete writer list for an unsuccessful
                // target. Legacy readers must not assign it the winning nonce.
                if !winners.contains(&point.transaction) {
                    continue;
                }
            }
            inactive.extend(rows.iter().filter_map(|(id, _)| (!winners.contains(id)).then_some(*id)));
        }
        for row in [self, after] {
            for id in &inactive {
                row.scope.2.remove(id);
                row.foreign.positions.packets.remove(id);
                row.foreign.discard_inactive(id);
            }
        }
        Some(evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greedy_positions_agree_with_every_small_serial_subsequence() {
        // The oracle enumerates subsets of positions. Deliberately use
        // transaction IDs in reverse order, including identical nonces.
        let h = Hash64::from_u64_word;
        for n in 0usize..=5 {
            for code in 0..4usize.pow(n as u32) {
                let rows: Vec<_> = (0..n).map(|i| (h(10 - i as u64), ((code >> (2 * i)) & 3) as u64)).collect();
                for end in 1..=4 {
                    let mut valid = Vec::new();
                    for mask in 0..(1usize << n) {
                        let chosen = rows.iter().enumerate().filter(|(i, _)| mask & (1usize << *i) != 0);
                        if chosen.clone().map(|(_, row)| row.1).eq(1..end) {
                            valid.push(chosen.map(|(_, row)| row.0).collect::<BTreeSet<_>>());
                        }
                    }
                    match consumed(&rows, 1, end) {
                        None => assert!(valid.is_empty()),
                        Some(Trace::Unique(ids)) => assert_eq!(valid, [ids]),
                        Some(Trace::Ambiguous) => assert!(valid.len() > 1),
                    }
                }
            }
        }
    }

    #[test]
    fn intervals_never_wrap_or_walk_unbounded_gaps() {
        let h = Hash64::from_u64_word;
        let rows = [(h(1), u64::MAX), (h(2), u64::MAX - 1)];
        assert!(matches!(consumed(&rows,u64::MAX-1,u64::MAX),Some(Trace::Unique(ids)) if ids == BTreeSet::from([h(2)])));
        assert!(consumed(&rows, u64::MAX, 0).is_none());
        assert!(consumed(&rows, 0, u64::MAX).is_none());
        assert!(consumed(&[(h(1), 1), (h(1), 1)], 1, 2).is_none());
    }
}
