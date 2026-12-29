//! Reconcile every retained source in the same reverse pass that opens
//! selected coinbases. Keep only retained payees and sources. Unrelated
//! credits can share a row, but a drain can cover only its own generation.
use super::*;
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};

#[derive(Default)]
pub struct CourtPaymentAuditV3 {
    claims: BTreeSet<Hash64>,
    sources: BTreeMap<Hash64, Origin>,
    recipients: BTreeMap<Hash64, Segment>,
    leases: Vec<NativeDemandLeaseV1>,
}

struct Origin {
    claim: Hash64,
    due: u64,
    paid: u64,
    queued: u64,
}

#[derive(Default)]
struct Segment {
    remaining: u64,
    drained: bool,
}

impl CourtPaymentAuditV3 {
    /// Register each checked, retained book once before walking any edges.
    /// The caller discards the entire audit on a failed read.
    pub fn include(&mut self, tip: &State, book: &Book) -> io::Result<()> {
        if book.entries.is_empty() {
            return Ok(());
        }
        // One source counter, at most one payee per part plus judgment
        // and refund. Reserve tree overhead and temporary decoded balances
        // before building them. This local lease never changes a tariff.
        let slots =
            book.entries.values().try_fold(0u64, |n, e| n.checked_add(3)?.checked_add(e.parts.len() as u64)).ok_or_else(invalid)?;
        let bytes =
            slots.checked_mul(1024).and_then(|n| n.checked_add(borsh::object_length(book).ok()? as u64)).ok_or_else(invalid)?;
        let lease = reserve_native_pending_requests_v1(bytes).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        self.register(book.times.claim, &money::derive(book)?, |to| {
            let row = tip.pending_payout(&palw_panel_payout_key_v1(&to));
            if row.is_some_and(|p| p.payload != to) {
                return Err(invalid());
            }
            Ok(row.map_or(0, |p| p.amount))
        })?;
        if let Some(lease) = lease {
            lease.materialized_v1();
            self.leases.push(lease);
        }
        Ok(())
    }

    fn register(&mut self, claim: Hash64, balances: &Accounts, pending: impl Fn(Hash64) -> io::Result<u64>) -> io::Result<()> {
        if !self.claims.insert(claim) {
            return Err(invalid());
        }
        for (&id, b) in balances {
            let retained = b.storage.values().copied().try_fold(b.held, u64::checked_add).ok_or_else(invalid)?;
            let due = b.opening.checked_sub(b.occupation_burn).and_then(|v| v.checked_sub(retained)).ok_or_else(invalid)?;
            if self.sources.insert(id, Origin { claim, due, paid: 0, queued: 0 }).is_some() {
                return Err(invalid());
            }
        }
        visit(&Accounts::new(), balances, invalid, |_, to, _| {
            if let std::collections::btree_map::Entry::Vacant(slot) = self.recipients.entry(to) {
                slot.insert(Segment { remaining: pending(to)?, drained: false });
            }
            Ok(())
        })
    }

    fn credits(&mut self, claim: Hash64, before: &Accounts, after: &Accounts) -> io::Result<()> {
        visit(before, after, invalid, |id, to, n| {
            let source = self.sources.get_mut(&id).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            let segment = self.recipients.get_mut(&to).ok_or_else(invalid)?;
            segment.remaining = segment.remaining.checked_sub(n).ok_or_else(invalid)?;
            let total = if segment.drained { &mut source.paid } else { &mut source.queued };
            *total = total.checked_add(n).ok_or_else(invalid)?;
            Ok(())
        })?;
        for id in after.keys().filter(|id| !before.contains_key(*id)) {
            let s = self.sources.remove(id).ok_or_else(invalid)?;
            if s.claim != claim || s.paid.checked_add(s.queued) != Some(s.due) {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn drain(&mut self, key: Hash64, payee: Hash64, amount: u64) {
        if key == palw_panel_payout_key_v1(&payee)
            && let Some(segment) = self.recipients.get_mut(&payee)
        {
            *segment = Segment { remaining: amount, drained: true };
        }
    }

    /// Call after checking the physical drain and the selected parent
    /// commitment. Reverse later deposits before crossing a same-edge drain.
    pub fn rewind(&mut self, entries: &[Entry]) -> io::Result<()> {
        for entry in entries.iter().rev() {
            match entry {
                Entry::KernelRouteRow { table: TABLE, key, old, new }
                    if key.starts_with(court::TAG) && key.get(8) == Some(&DOCKET) =>
                {
                    let claim = Hash64::from_bytes(key[9..].try_into().map_err(|_| invalid())?);
                    if !self.claims.contains(&claim) {
                        continue;
                    }
                    let next = decode(new.as_deref().ok_or_else(invalid)?)?;
                    let previous = old.as_deref().map(decode).transpose()?.map(|j| j.balances).unwrap_or_default();
                    self.credits(claim, &previous, &next.balances)?;
                }
                Entry::Payout { key, old: Some(p), new: None } => self.drain(*key, p.payload, p.amount),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn finish(self) -> io::Result<()> {
        if !self.sources.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_audit_separates_pending_from_paid_across_shared_reused_rows() {
        let h = Hash64::from_u64_word;
        let to = h(10);
        let key = palw_panel_payout_key_v1(&to);
        let old = ServiceBalance {
            opening: 27,
            held: 17,
            occupation_burn: 3,
            delivery: vec![(Position { block: h(1), group: 0, order: 1, ms: 2 }, to, 7)],
            ..Default::default()
        };
        let first = Accounts::from([(h(20), old.clone())]);
        let mut closed = old;
        closed.held = 0;
        closed.judgment = Some((to, 3));
        closed.refund = Some((to, 9));
        closed.storage.insert(h(30), 5);
        let after = Accounts::from([(h(20), closed)]);
        let other =
            Accounts::from([(h(21), ServiceBalance { opening: 6, occupation_burn: 2, refund: Some((to, 4)), ..Default::default() })]);
        let setup = |pending| {
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(h(2), &after, |_| Ok(pending)).unwrap();
            audit.register(h(3), &other, |_| Ok(pending)).unwrap();
            audit
        };
        let none = Accounts::new();
        let mut exact = setup(12);
        exact.credits(h(2), &first, &after).unwrap();
        assert_eq!(exact.sources[&h(20)].queued, 12);
        exact.drain(key, to, 31); // Includes 20 from other reservations.
        exact.credits(h(3), &none, &other).unwrap();
        exact.credits(h(2), &none, &first).unwrap();
        exact.finish().unwrap();
        let mut short = setup(12);
        short.credits(h(2), &first, &after).unwrap();
        short.drain(key, to, 10);
        short.credits(h(3), &none, &other).unwrap();
        assert!(short.credits(h(2), &none, &first).is_err());
        assert!(setup(11).credits(h(2), &first, &after).is_err());
        assert!(setup(12).credits(h(3), &first, &after).is_err());
        assert!(setup(12).finish().is_err());
    }

    #[test]
    fn reverse_audit_preserves_an_open_hold_and_rejects_duplicate_source() {
        let h = Hash64::from_u64_word;
        let active = Accounts::from([(h(1), ServiceBalance { opening: 99, occupation_burn: 5, held: 94, ..Default::default() })]);
        let mut audit = CourtPaymentAuditV3::default();
        audit.register(h(2), &active, |_| unreachable!()).unwrap();
        audit.credits(h(2), &Accounts::new(), &active).unwrap();
        audit.finish().unwrap();
        let mut duplicate = CourtPaymentAuditV3::default();
        duplicate.register(h(2), &active, |_| unreachable!()).unwrap();
        assert!(duplicate.register(h(3), &active, |_| unreachable!()).is_err());
    }
}
