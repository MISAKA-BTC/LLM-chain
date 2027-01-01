//! Reconcile every retained source in the same reverse pass that opens
//! selected coinbases. Keep only retained payees and sources. Unrelated
//! credits can share a row, but a drain can cover only its own generation.
use super::*;
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1};
use crate::{api::CourtSourcePaymentV3, palw_gc2::court_v3::upload::DISPLAYED_FILINGS};

mod closing;
mod legs;
mod missed;
mod pinned;
mod receipts;
mod retired;
mod segments;
mod unpublished;

#[derive(Default)]
pub struct CourtPaymentAuditV3 {
    // A restore-only suffix always ends at the pinned post-state. It
    // cannot finish as a complete source audit or expose payment totals.
    pinned: bool,
    reporter: super::super::super::payment::history::Trace,
    receipts: receipts::Receipts,
    unpublished: unpublished::Claims,
    // Only an explicit single-claim read retains the displayed prefix.
    requested: Option<Hash64>,
    inventory: Option<crate::api::CourtInventoryV3>,
    edge: u64,
    current_block: Hash64,
    legs: Option<legs::Audit>,
    closing: closing::Closing,
    at_miss: Option<crate::api::CourtServiceCutV3>,
    cut_rows: BTreeMap<usize, CourtSourcePaymentV3>,
    positions: BTreeMap<Hash64, usize>,
    visible: Vec<Option<CourtSourcePaymentV3>>,
    claims: BTreeSet<Hash64>,
    sources: BTreeMap<Hash64, Origin>,
    // Follow the physical row even if a later write names a different
    // payload. The original recipient comes only from the selected debt.
    recipients: BTreeMap<Hash64, (Hash64, Segment)>,
    leases: Vec<NativeDemandLeaseV1>,
    completed: u64,
    paid: u128,
    queued: u128,
}

struct Origin {
    claim: Hash64,
    deposit: upload::DepositAtCut,
    miss: Option<missed::AtCut>,
    lock: Option<missed::AtCut>,
    paid: u64,
    queued: u64,
}

#[derive(Default)]
struct Segment {
    remaining: u64,
    drained: Option<u64>,
    output: Option<crate::api::CourtDrainV3>,
}

impl CourtPaymentAuditV3 {
    /// The result describes funded reporter debts only. Every ruling
    /// must be visited, even with no eligible finder or no principal.
    pub fn include_reporters(&mut self, state: &State, claim: Hash64, decision: Observed) -> io::Result<bool> {
        if self.requested.is_some_and(|id| id != claim) {
            return Err(invalid());
        }
        self.reporter.include(state, claim, decision, self.requested.is_some())
    }

    /// A drain outside both indexes still needs the ordinary ordered
    /// coinbase check, but no additional Court UTXO replay.
    pub fn tracks_drain(&self, key: Hash64, payload: Hash64) -> bool {
        self.recipients.contains_key(&key) || self.reporter.tracks_drain(key, payload)
    }

    pub fn rewind_reporters(
        &mut self,
        tip: &State,
        delta: &PalwStateDeltaV2,
        payout: Option<(Hash64, Option<u32>)>,
        params: &crate::palw_state_v2::PalwStateParamsV2,
    ) -> io::Result<()> {
        self.reporter.rewind(tip, &delta.point, &delta.entries, payout, params)
    }

    pub fn for_claim(claim: Hash64) -> Self {
        Self { requested: Some(claim), ..Self::default() }
    }

    fn select(&mut self, claim: Hash64, sources: impl Iterator<Item = Hash64>) -> io::Result<()> {
        if self.requested != Some(claim) || !self.visible.is_empty() {
            return Err(invalid());
        }
        for id in sources.take(DISPLAYED_FILINGS) {
            if self.sources.get(&id).is_none_or(|s| s.claim != claim) || self.positions.insert(id, self.visible.len()).is_some() {
                return Err(invalid());
            }
            self.visible.push(None);
        }
        Ok(())
    }

    /// Register each checked, retained book once before walking any edges.
    /// The caller discards the entire audit on a failed read.
    pub fn include(
        &mut self,
        tip: &State,
        book: &Book,
        records: &[Carrier],
        contract: &Contract,
        failure: Option<court::FailureRecord>,
    ) -> io::Result<()> {
        if self.pinned && failure.is_some() {
            return Err(invalid());
        }
        self.include_window(tip, book, records, contract, failure, false)
    }

    /// A funded checkpoint supplies a verified prefix, never the paid
    /// portion of an earlier First. Only reopen cuts in the suffix.
    pub fn include_funded_suffix(
        &mut self,
        tip: &State,
        book: &Book,
        records: &[Carrier],
        contract: &Contract,
        prior: &Selected,
        failure: Option<court::FailureRecord>,
    ) -> io::Result<()> {
        if !self.pinned || prior.claim != book.times.claim {
            return Err(invalid());
        }
        let later = closing::retained_failure(prior, failure)?;
        self.include_window(tip, book, records, contract, later, prior.missed.is_some())
    }

    fn include_window(
        &mut self,
        tip: &State,
        book: &Book,
        records: &[Carrier],
        contract: &Contract,
        failure: Option<court::FailureRecord>,
        prior_miss: bool,
    ) -> io::Result<()> {
        if self.unpublished.contains_key(&book.times.claim)
            || self.requested.is_some_and(|claim| claim != book.times.claim)
            || self.pinned && book.entries.is_empty()
        {
            return Err(invalid());
        }
        if book.entries.is_empty() {
            // Publish without First can still fail at the original miss
            // or at a material-only lock. Reopen the empty selected book
            // at those cuts without manufacturing a service account.
            if let Some(fixed) = failure {
                let held = reserve_native_pending_requests_v1(closing::empty_cut_bytes(fixed))
                    .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
                book.check_delivery_carriers(records)?;
                self.prepare_cuts(book, records, contract, fixed, prior_miss)?;
                if let Some(lease) = held {
                    lease.materialized_v1();
                    self.leases.push(lease);
                }
            }
            return Ok(());
        }
        // One source counter, at most one payee per part plus judgment
        // and refund. Reserve tree overhead and temporary decoded balances
        // before building them. This local lease never changes a tariff.
        let slots =
            book.entries.values().try_fold(0u64, |n, e| n.checked_add(3)?.checked_add(e.parts.len() as u64)).ok_or_else(invalid)?;
        // A release can have many more providers than paid parts. Reserve
        // the reverse index and temporary split for every generation, even
        // if its judgment and refund were both zero.
        let providers =
            book.releases.values().try_fold(0u64, |n, r| n.checked_add(r.fees.storage.len() as u64)).ok_or_else(invalid)?;
        let displayed = if self.requested.is_some() { book.entries.len().min(DISPLAYED_FILINGS) as u64 } else { 0 };
        // Two cut counters, the signed grant, the complete service plan
        // when all sources qualify, the peak derived receipt array and the
        // source identities at both the original failure and the first lock.
        let closure_slots = if failure.is_some() { (book.entries.len() as u64).checked_mul(10).ok_or_else(invalid)? } else { 0 };
        // The physical key and its expected payload now coexist. Account
        // for the wider recipient tree before materializing any addresses.
        let recipient_width = btree_node_envelope_bytes_v1::<Hash64, (Hash64, Segment)>()
            .checked_sub(btree_node_envelope_bytes_v1::<Hash64, Segment>())
            .ok_or_else(invalid)?;
        let extra = slots.checked_mul(recipient_width as u64).ok_or_else(invalid)?;
        let bytes = slots
            // One retained purpose record per positive credit plus its
            // bounded display. Charge all filings, including retired ones.
            .checked_add(slots)
            .and_then(|n| n.checked_add(closure_slots))
            .and_then(|n| n.checked_add(providers))
            .ok_or_else(invalid)?
            .checked_add(book.entries.len() as u64)
            .and_then(|n| n.checked_add(displayed))
            .and_then(|n| n.checked_mul(1024))
            .and_then(|n| n.checked_add(extra))
            .and_then(|n| n.checked_add(btree_node_envelope_bytes_v1::<Hash64, Hash64>() as u64))
            .and_then(|n| n.checked_add(borsh::object_length(book).ok()? as u64))
            .ok_or_else(invalid)?;
        let lease = reserve_native_pending_requests_v1(bytes).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let balances = money::derive(book)?;
        self.legs.get_or_insert_with(legs::Audit::default).include(book, self.requested.is_some(), &mut self.receipts)?;
        self.register(book.times.claim, &balances, |to| {
            let row = tip.pending_payout(&palw_panel_payout_key_v1(&to));
            if row.is_some_and(|p| p.payload != to || p.amount == 0) {
                return Err(invalid());
            }
            Ok(row.map_or(0, |p| p.amount))
        })?;
        self.receipts.bind_storage(book, records, &balances, &self.sources)?;
        if let Some(fixed) = failure {
            self.prepare_cuts(book, records, contract, fixed, prior_miss)?;
        }
        if self.requested.is_some() {
            self.inventory =
                Some(crate::api::CourtInventoryV3 { current: book.service_inventory_id(None)?, missed: None, locked: None });
            self.select(book.times.claim, book.filings_open_first().map(|(_, entry)| entry.start.source))?;
        }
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
            let deposit = b.deposit()?;
            if self.sources.insert(id, Origin { claim, deposit, miss: None, lock: None, paid: 0, queued: 0 }).is_some() {
                return Err(invalid());
            }
        }
        visit(&Accounts::new(), balances, invalid, |_, to, _, _| {
            use std::collections::btree_map::Entry;
            match self.recipients.entry(palw_panel_payout_key_v1(&to)) {
                Entry::Vacant(slot) => {
                    slot.insert((to, Segment { remaining: pending(to)?, drained: None, output: None }));
                }
                Entry::Occupied(slot) if slot.get().0 != to => return Err(invalid()),
                Entry::Occupied(_) => {}
            }
            Ok(())
        })
    }

    #[cfg(test)]
    fn credits(&mut self, claim: Hash64, before: &Accounts, after: &Accounts) -> io::Result<()> {
        assert!(self.legs.is_none());
        self.credits_at(claim, before, after, 0)
    }

    #[cfg(test)]
    fn credits_at(&mut self, claim: Hash64, before: &Accounts, after: &Accounts, clock: u64) -> io::Result<()> {
        self.attribute(claim, before, after, clock, |_, n, remaining| remaining.checked_sub(n).ok_or_else(invalid))
    }

    fn attribute(
        &mut self,
        claim: Hash64,
        before: &Accounts,
        after: &Accounts,
        clock: u64,
        mut cover: impl FnMut(Hash64, u64, u64) -> io::Result<u64>,
    ) -> io::Result<()> {
        visit(before, after, invalid, |id, to, n, purpose| {
            let source = self.sources.get_mut(&id).filter(|s| s.claim == claim).ok_or_else(invalid)?;
            let (recipient, segment) = self.recipients.get_mut(&palw_panel_payout_key_v1(&to)).ok_or_else(invalid)?;
            if *recipient != to {
                return Err(invalid());
            }
            let remaining = cover(to, n, segment.remaining)?;
            if let Some(legs) = &mut self.legs {
                // Use the actual part position in this selected balance.
                // A judgment or refund uses the writer's terminal position,
                // never the position of the later coinbase drain.
                let at = match purpose {
                    ServicePurpose::Delivery(i) => after.get(&id).and_then(|b| b.delivery.get(i as usize)).ok_or_else(invalid)?.0,
                    ServicePurpose::Judgment | ServicePurpose::Refund => terminal_position(self.current_block, clock),
                };
                if at.ms != clock {
                    return Err(invalid());
                }
                legs.observe(
                    upload::ServiceCredit { source: id, recipient: to, amount: n, block: self.current_block, purpose },
                    at,
                    segment,
                )?;
            }
            segment.remaining = remaining;
            if let Some(cut) = &mut source.miss {
                cut.credit_on(self.current_block, self.edge, segment.drained, n)?;
            }
            if let Some(cut) = &mut source.lock {
                cut.credit_on(self.current_block, self.edge, segment.drained, n)?;
            }
            let total = if segment.drained.is_some() { &mut source.paid } else { &mut source.queued };
            *total = total.checked_add(n).ok_or_else(invalid)?;
            Ok(())
        })?;
        for id in after.keys().filter(|id| !before.contains_key(*id)) {
            let s = self.sources.get(id).ok_or_else(invalid)?;
            // Reopen the original debit, not the residual of the
            // earlier live upload. The verified drains and queue must
            // leave the tip's entire provider reserve at this source.
            let first = &after[id];
            if s.claim != claim || first.opening != s.deposit.opening || first.occupation_burn != s.deposit.burned {
                return Err(invalid());
            }
            s.deposit.prior(s.paid, s.queued)?;
            if let Some(cut) = &s.miss {
                let line = cut.finish(*id, s.paid)?;
                if let Some(summary) = &mut self.at_miss {
                    summary.sources = summary.sources.checked_add(1).ok_or_else(invalid)?;
                    summary.paid = summary.paid.checked_add(u128::from(line.paid)).ok_or_else(invalid)?;
                    summary.queued = summary.queued.checked_add(u128::from(line.queued)).ok_or_else(invalid)?;
                    if let Some(&index) = self.positions.get(id)
                        && self.cut_rows.insert(index, line).is_some()
                    {
                        return Err(invalid());
                    }
                }
            }
            self.closing.complete(*id, s, self.positions.get(id).copied())?;
            // Only a verified first deposit closes a source. Its full
            // contribution is independent of all other payees in the drain.
            self.completed = self.completed.checked_add(1).ok_or_else(invalid)?;
            self.paid = self.paid.checked_add(u128::from(s.paid)).ok_or_else(invalid)?;
            self.queued = self.queued.checked_add(u128::from(s.queued)).ok_or_else(invalid)?;
            if let Some(index) = self.positions.remove(id) {
                let row = CourtSourcePaymentV3 { source: *id, paid: s.paid, queued: s.queued };
                if self.visible.get_mut(index).ok_or_else(invalid)?.replace(row).is_some() {
                    return Err(invalid());
                }
            }
            self.sources.remove(id);
        }
        Ok(())
    }

    #[cfg(test)]
    fn drain(&mut self, key: Hash64, payee: Hash64, amount: u64) {
        if let Some((to, segment)) = self.recipients.get_mut(&key)
            && *to == payee
        {
            *segment = Segment { remaining: amount, drained: Some(self.edge), output: None };
        }
    }

    /// Call after checking the physical drain and the selected parent
    /// commitment. Reverse later deposits before crossing a same-edge drain.
    pub fn rewind(&mut self, point: &Point, entries: &[Entry], payout: Option<(Hash64, Option<u32>)>) -> io::Result<()> {
        let mut end = payout.and_then(|(_, end)| end);
        self.current_block = point.block;
        let block = point.block;
        self.edge = self.edge.checked_add(1).ok_or_else(invalid)?;
        self.closing.cross(point, entries, self.edge, &mut self.sources)?;
        for (index, entry) in entries.iter().enumerate().rev() {
            match entry {
                Entry::KernelRouteRow { table: TABLE, key, old, new } if key.starts_with(court::TAG) && key.get(8) == Some(&CLAIM) => {
                    let claim = Hash64::from_bytes(key[9..].try_into().map_err(|_| invalid())?);
                    self.reporter.cross_ruling(claim, point, old.as_deref(), new.as_deref())?;
                    unpublished::cross(&mut self.unpublished, claim, point, old.as_deref(), new.as_deref())?;
                }
                Entry::KernelRouteRow { table: TABLE, key, old, new }
                    if key.starts_with(court::TAG) && key.get(8) == Some(&DOCKET) =>
                {
                    let claim = Hash64::from_bytes(key[9..].try_into().map_err(|_| invalid())?);
                    if self.unpublished.contains_key(&claim) {
                        return Err(invalid());
                    }
                    if !self.claims.contains(&claim) {
                        continue;
                    }
                    let next = decode(new.as_deref().ok_or_else(invalid)?)?;
                    let previous = old.as_deref().map(decode).transpose()?;
                    self.receipts.rewind_carriers(block, claim, previous.as_ref(), &next)?;
                    if matches!(next.book.times.failure, Some(Failure::NotCertified | Failure::CertifiedUnsettled))
                        && previous.as_ref().is_none_or(|j| j.book.times.failure.is_none())
                    {
                        if self.pinned {
                            self.check_pinned_balances(claim, &next.balances)?;
                        } else {
                            self.check_miss(claim, block, &next.balances)?;
                        }
                    }
                    if next.book.times.claim != claim {
                        return Err(invalid());
                    }
                    self.receipts.rewind(block, previous.as_ref().map(|j| &j.book), &next.book, &next.balances)?;
                    let balances = previous.map(|j| j.balances).unwrap_or_default();
                    self.selected_credits(claim, &balances, &next.balances, next.book.times.clock, preceding(&entries[..index]))?;
                }
                Entry::Payout { key, old, new: Some(p) } => self.rewind_addition(*key, *old, *p)?,
                Entry::Payout { key, old: Some(p), new: None } => {
                    let (transaction, _) = payout.ok_or_else(invalid)?;
                    if let Some(index) = &mut end {
                        *index = index.checked_sub(1).ok_or_else(invalid)?;
                    }
                    let output = crate::api::CourtDrainV3 { block, transaction, index: end, value: p.amount };
                    self.rewind_drain(*key, *p, output)?;
                }
                Entry::Payout { key, old: None, new: None } if self.recipients.contains_key(key) => return Err(invalid()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Only for an isolated single-claim read after the native owner has
    /// finished the selected walk. No partial or cross-claim totals.
    pub fn finish_claim(self, claim: Hash64) -> io::Result<(u64, u128, u128)> {
        if self.claims.len() != 1 || !self.claims.contains(&claim) || self.completed == 0 {
            return Err(invalid());
        }
        let totals = (self.completed, self.paid, self.queued);
        self.finish()?;
        Ok(totals)
    }

    pub fn finish_ledger(
        mut self,
        claim: Hash64,
        committed_root: Hash64,
        parent_daa: u64,
    ) -> io::Result<crate::api::CourtServiceLedgerV3> {
        if self.requested != Some(claim)
            || !self.positions.is_empty()
            || self.visible.len() as u64 != self.completed.min(DISPLAYED_FILINGS as u64)
        {
            return Err(invalid());
        }
        let visible = std::mem::take(&mut self.visible).into_iter().collect::<Option<Vec<_>>>().ok_or_else(invalid)?;
        let mut at_miss = self.at_miss.take();
        if let Some(summary) = &mut at_miss {
            summary.visible = std::mem::take(&mut self.cut_rows).into_values().collect();
        }
        let at_lock = self.closing.report(self.completed, visible.len())?;
        let credits = self.legs.as_mut().map(|a| a.take_report(self.paid, self.queued)).transpose()?.flatten();
        let inventory = self.inventory;
        if inventory.is_some_and(|ids| {
            ids.missed.is_some() != at_miss.is_some()
                || ids.locked.is_some() != at_lock.is_some()
                || ids.locked.is_some_and(|locked| locked != ids.current)
        }) {
            return Err(invalid());
        }
        let (failure_batch, booked_services) = match self.closing.take_batch(claim)? {
            Some(closing::Evidence::Complete(b)) => (Some(b), None),
            Some(closing::Evidence::Mixed(b)) => {
                let cut = at_miss.as_ref().or(at_lock.as_ref()).ok_or_else(invalid)?;
                if cut.block != b.block
                    || cut.sources > self.completed
                    || b.signed < self.completed
                    || cut.sources >= b.signed
                    || b.paid.len() as u64 != cut.sources
                    || b.paid.iter().map(|&p| u128::from(p)).sum::<u128>() != cut.paid
                {
                    return Err(invalid());
                }
                (None, Some(b))
            }
            None => (None, None),
        };
        if let Some(batch) = &failure_batch {
            let cut = at_miss.as_ref().or(at_lock.as_ref()).ok_or_else(invalid)?;
            if cut.block != batch.block
                || cut.sources != self.completed
                || batch.paid.len() as u64 != cut.sources
                || batch.paid.iter().map(|&p| u128::from(p)).sum::<u128>() != cut.paid
            {
                return Err(invalid());
            }
        }
        let reporter = self.reporter.finish()?;
        let (sources, paid, queued) = if self.claims.is_empty() && reporter.is_some() {
            if self.completed != 0
                || self.paid != 0
                || self.queued != 0
                || inventory.is_some()
                || credits.is_some()
                || at_miss.is_some()
                || at_lock.is_some()
            {
                return Err(invalid());
            }
            self.finish()?;
            (0, 0, 0)
        } else {
            self.finish_claim(claim)?
        };
        let totals = crate::api::CourtServicePaymentsV3 { committed_root, parent_daa, sources, paid, queued };
        Ok(crate::api::CourtServiceLedgerV3 {
            booked_services,
            failure_batch,
            reporter,
            inventory,
            totals,
            visible,
            at_miss,
            at_lock,
            credits,
        })
    }

    pub fn finish(self) -> io::Result<()> {
        if self.pinned {
            return Err(invalid());
        }
        self.complete()
    }

    fn complete(self) -> io::Result<()> {
        if self.unpublished.values().any(Option::is_some) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "missing Court history through the unpublished Original"));
        }
        if !self.sources.is_empty() {
            return Err(invalid());
        }
        if let Some(legs) = self.legs {
            legs.complete()?;
        }
        self.reporter.finish()?;
        self.receipts.finish()?;
        self.closing.finish()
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
        assert!(exact.finish_claim(h(2)).is_err());
        let one = || {
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(h(2), &after, |_| Ok(12)).unwrap();
            audit.credits(h(2), &first, &after).unwrap();
            audit.drain(key, to, 31);
            audit
        };
        assert!(one().finish_claim(h(2)).is_err());
        let mut selected = one();
        selected.credits(h(2), &none, &first).unwrap();
        assert_eq!(selected.finish_claim(h(2)).unwrap(), (1, 7, 12));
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
    fn visible_deposits_follow_request_order_even_when_the_hidden_source_was_paid_first() {
        let h = Hash64::from_u64_word;
        let claim = h(700);
        let to = h(800);
        let key = palw_panel_payout_key_v1(&to);
        let rows = |n: u64| -> Accounts {
            (1..=n)
                .map(|i| (h(i), ServiceBalance { opening: i + 1, occupation_burn: 1, refund: Some((to, i)), ..Default::default() }))
                .collect()
        };
        for n in [1, 31, 32, 33] {
            let mut audit = CourtPaymentAuditV3::for_claim(claim);
            let all = rows(n);
            audit.register(claim, &all, |_| Ok(n)).unwrap();
            audit.select(claim, (1..=n).rev().map(h)).unwrap();
            let earlier = rows(n - 1);
            audit.credits(claim, &earlier, &all).unwrap();
            if n > 1 {
                audit.drain(key, to, n * (n - 1) / 2);
            }
            audit.credits(claim, &Accounts::new(), &earlier).unwrap();
            let ledger = audit.finish_ledger(claim, h(900), 77).unwrap();
            assert_eq!(ledger.totals.sources, n);
            assert_eq!(ledger.totals.queued, u128::from(n));
            assert_eq!(ledger.totals.paid, u128::from(n * (n - 1) / 2));
            assert_eq!(ledger.visible.len(), n.min(32) as usize);
            for (offset, row) in ledger.visible.iter().enumerate() {
                let i = n - offset as u64;
                assert_eq!(row.source, h(i));
                assert_eq!((row.paid, row.queued), if i == n { (0, i) } else { (i, 0) });
            }
        }
        let mut short = CourtPaymentAuditV3::for_claim(claim);
        short.register(claim, &rows(2), |_| Ok(3)).unwrap();
        short.select(claim, [h(2)].into_iter()).unwrap();
        short.credits(claim, &Accounts::new(), &rows(2)).unwrap();
        assert!(short.finish_ledger(claim, h(900), 77).is_err());
    }

    #[test]
    fn restoring_a_paid_delivery_cannot_reduce_the_original_storage_backing() {
        let h = Hash64::from_u64_word;
        let source = h(11);
        let payee = h(12);
        let first = ServiceBalance {
            opening: 30,
            occupation_burn: 10,
            held: 15,
            delivery: vec![(Position { block: h(20), group: 0, order: 1, ms: 5 }, payee, 5)],
            ..Default::default()
        };
        let mut end = first.clone();
        end.held = 0;
        end.storage.insert(h(13), 5);
        end.refund = Some((payee, 10));
        let after = Accounts::from([(source, end)]);
        let reopen = |b: ServiceBalance| {
            let initial = Accounts::from([(source, b)]);
            let mut audit = CourtPaymentAuditV3::default();
            audit.register(h(2), &after, |_| Ok(10))?;
            audit.credits(h(2), &Accounts::from([(source, first.clone())]), &after)?;
            audit.drain(palw_panel_payout_key_v1(&payee), payee, 5);
            audit.credits(h(2), &Accounts::new(), &initial)?;
            audit.finish_claim(h(2))
        };
        assert_eq!(reopen(first.clone()).unwrap(), (1, 5, 10));
        // Same credits and burn, smaller actual initial deposit.
        let mut short = first.clone();
        short.opening -= 1;
        short.held -= 1;
        assert!(reopen(short).is_err());
    }

    #[test]
    fn reverse_audit_preserves_an_open_hold_and_rejects_duplicate_source() {
        let h = Hash64::from_u64_word;
        let active = Accounts::from([(h(1), ServiceBalance { opening: 99, occupation_burn: 5, held: 94, ..Default::default() })]);
        let mut audit = CourtPaymentAuditV3::default();
        audit.register(h(2), &active, |_| unreachable!()).unwrap();
        audit.credits(h(2), &Accounts::new(), &active).unwrap();
        assert_eq!(audit.finish_claim(h(2)).unwrap(), (1, 0, 0));
        // A smaller hold cannot manufacture another delivery for this
        // source, even if a recipient queue would cover the extra unit.
        let mut changed = active.clone();
        changed.get_mut(&h(1)).unwrap().held -= 1;
        assert!(CourtPaymentAuditV3::default().register(h(2), &changed, |_| Ok(1)).is_err());
        let mut duplicate = CourtPaymentAuditV3::default();
        duplicate.register(h(2), &active, |_| unreachable!()).unwrap();
        assert!(duplicate.register(h(3), &active, |_| unreachable!()).is_err());
    }
}
