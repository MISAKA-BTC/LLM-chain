//! Bridge from each held GC2CRT03 deposit to the existing native payout
//! queue. The journal retains the gross history. A row on the queue is a
//! debt until the normal parent coinbase drain produces its output.
use super::*;
use crate::palw_state_v2::palw_panel_payout_key_v1;
use upload::ServicePurpose;

mod audit;
pub use audit::CourtPaymentAuditV3;

type Accounts = BTreeMap<Hash64, ServiceBalance>;

/// The signed source is the stable key across slot reuse. Never pay the
/// historical prefix in Release.delivery again. An assessed storage share
/// remains reserved until its own service outcome is authenticated.
fn visit<E>(
    before: &Accounts,
    after: &Accounts,
    invalid: impl Fn() -> E,
    mut credit: impl FnMut(Hash64, Hash64, u64, ServicePurpose) -> Result<(), E>,
) -> Result<(), E> {
    if before.keys().any(|k| !after.contains_key(k)) {
        return Err(invalid());
    }
    for (source, current) in after {
        let (initial, available, burned) = if let Some(previous) = before.get(source) {
            if previous.checked_due().is_err() {
                return Err(invalid());
            }
            if previous.refund.is_some() {
                if previous != current {
                    return Err(invalid());
                }
                continue;
            }
            if previous.opening != current.opening
                || previous.occupation_burn != current.occupation_burn
                || !current.delivery.starts_with(&previous.delivery)
            {
                return Err(invalid());
            }
            // Previous deliveries already left this unallocated amount,
            // whether still queued or paid out by a later coinbase.
            (previous.delivery.len(), previous.held, 0)
        } else {
            (0, current.opening, current.occupation_burn)
        };
        // Charge the new service and the payer refund separately against
        // this source. An expired filing may have only a refund and a
        // custody hold. A new First is the only edge that burns occupation.
        let judgment = current.judgment.map_or(0, |(_, n)| n);
        let refund = current.refund.map_or(0, |(_, n)| n);
        let service = current.delivery[initial..].iter().try_fold(judgment, |n, part| n.checked_add(part.2)).ok_or_else(&invalid)?;
        let held = current.retained().map_err(|_| invalid())?;
        if crate::palw_native_settlement_v1::conditional::remaining(available, service, refund, burned) != Some(held) {
            return Err(invalid());
        }
        for (index, &(_, payee, amount)) in current.delivery.iter().enumerate().skip(initial) {
            if amount == 0 || payee == Hash64::default() {
                return Err(invalid());
            }
            credit(*source, payee, amount, ServicePurpose::Delivery(u32::try_from(index).map_err(|_| invalid())?))?;
        }
        for (purpose, row) in [(ServicePurpose::Judgment, current.judgment), (ServicePurpose::Refund, current.refund)] {
            let Some((payee, amount)) = row else { continue };
            if payee == Hash64::default() {
                return Err(invalid());
            }
            if amount != 0 {
                credit(*source, payee, amount, purpose)?;
            }
        }
    }
    Ok(())
}

mod queue;
pub(in super::super) use queue::check_docket_edges;
#[cfg(test)]
use queue::replay;
pub(super) use queue::{check_credit_edge, enqueue, replay_selected};

/// The credit run immediately precedes its docket. The last entry of
/// another case is its own docket, so no adjacent authority can borrow it.
pub(super) fn preceding(entries: &[Entry]) -> &[Entry] {
    let first = entries
        .iter()
        .rposition(|e| {
            !matches!(e,
                Entry::Payout{key,new:Some(p),..} if *key==palw_panel_payout_key_v1(&p.payload)
            )
        })
        .map_or(0, |i| i + 1);
    &entries[first..]
}

/// Reserve the worst encoded payout delta (both old and new amounts)
/// before the dedicated deposit can be removed. Pending cases still need
/// room for a judgment and refund even if all expire on the same edge.
pub(super) fn reserve(before: &Accounts, after: &Accounts, outstanding: usize) -> io::Result<u64> {
    // headroom::growth covers active cases. After slot release, the
    // separately held positive storage shares still need room for their
    // eventual credits, including shares from retired generations.
    let mut count = after.values().try_fold(outstanding, |n, balance| {
        let reserved = balance.storage.values().filter(|&&amount| amount != 0).count();
        n.checked_add(reserved).ok_or_else(invalid)
    })?;
    visit(before, after, invalid, |_, _, _, _| {
        count = count.checked_add(1).ok_or_else(invalid)?;
        Ok(())
    })?;
    let pay = crate::palw_state_v2::PalwPayoutV2 { payload: Hash64::default(), amount: u64::MAX };
    let frame = Entry::Payout { key: Hash64::default(), old: Some(pay), new: Some(pay) };
    let width = borsh::object_length(&frame)?;
    count.checked_mul(width).and_then(|n| u64::try_from(n).ok()).ok_or_else(invalid)
}

/// Non-persistent attribution of the selected claim's contributions to
/// shared native queues. Other credits in a merged row are never counted.
/// A drain consumes the entire old row, before this block's new credits.
#[derive(Default)]
struct ServiceCash {
    // Index by physical key so a substituted payload cannot hide a write.
    queued: BTreeMap<Hash64, PendingService>,
    paid: BTreeMap<Hash64, u64>,
}

struct PendingService {
    recipient: Hash64,
    parts: BTreeMap<Hash64, u64>,
}

impl ServiceCash {
    fn credit(&mut self, before: &Accounts, after: &Accounts) -> io::Result<()> {
        visit(before, after, invalid, |source, payee, amount, _| {
            let row = self
                .queued
                .entry(palw_panel_payout_key_v1(&payee))
                .or_insert_with(|| PendingService { recipient: payee, parts: BTreeMap::new() });
            if row.recipient != payee {
                return Err(invalid());
            }
            let value = row.parts.entry(source).or_default();
            *value = value.checked_add(amount).ok_or_else(invalid)?;
            Ok(())
        })
    }

    // One native row may also cover unrelated claims. Count this claim's
    // shares only, and validate the entire row before moving any of them.
    fn attribute(mut amount: u64, parts: &BTreeMap<Hash64, u64>, totals: &mut BTreeMap<Hash64, u64>) -> io::Result<()> {
        for (source, &share) in parts {
            amount = amount.checked_sub(share).ok_or_else(invalid)?;
            totals.get(source).copied().unwrap_or_default().checked_add(share).ok_or_else(invalid)?;
        }
        // Each source occurs once in parts, and totals is exclusively held.
        for (&source, &share) in parts {
            *totals.entry(source).or_default() += share;
        }
        Ok(())
    }

    // Native replay authenticates the old value and the parent's drain
    // prefix. Follow the intervening writes too: a later top-up cannot
    // repair a removed service credit. The edge checker follows newly
    // added credits through the child, including same-key reuse.
    fn drain(&mut self, entries: &[Entry]) -> io::Result<()> {
        for entry in entries {
            let Entry::Payout { key, old, new } = entry else { continue };
            let Some(pending) = self.queued.get(key) else { continue };
            let previous = old.filter(|p| p.payload == pending.recipient).ok_or_else(invalid)?;
            if let Some(row) = new {
                queue::check_increase(*key, Some(previous), *row)?;
                continue;
            }
            Self::attribute(previous.amount, &pending.parts, &mut self.paid)?;
            self.queued.remove(key);
        }
        Ok(())
    }

    fn finish(self, state: &State, balances: &Accounts) -> io::Result<BTreeMap<Hash64, court::settlement::Prior>> {
        let mut credited = BTreeMap::<Hash64, u64>::new();
        for (key, pending) in self.queued {
            let row = state.pending_payout(&key).ok_or_else(invalid)?;
            if row.payload != pending.recipient {
                return Err(invalid());
            }
            Self::attribute(row.amount, &pending.parts, &mut credited)?;
        }
        let mut paid = self.paid;
        let mut prior = BTreeMap::new();
        for (&source, balance) in balances {
            prior.insert(
                source,
                balance.prior(paid.remove(&source).unwrap_or_default(), credited.remove(&source).unwrap_or_default())?,
            );
        }
        if !paid.is_empty() || !credited.is_empty() {
            return Err(invalid());
        }
        Ok(prior)
    }
}

// Join each positive reserve to the verified publication and First
// before accepting any failure disposition. Use the selected source,
// never a sum by provider: the same recipient can already have a paid
// delivery or a queued refund without having earned a storage payment.
pub(super) fn visit_holds<'a>(
    book: &'a Book,
    records: &'a [Carrier],
    balances: &Accounts,
    at: Option<Position>,
    mut visit: impl FnMut(court::accepted::StorageOriginals<'a>) -> io::Result<()>,
) -> io::Result<()> {
    // The publication reader groups shares by the selected First. Sum
    // the actual positive obligations once, including retired slots.
    let mut selected = None;
    let mut remaining = 0u64;
    court::accepted::StorageOriginals::visit_assignments(book, records, at, |row| {
        let source = row.entry.start.source;
        if selected != Some(source) {
            let balance = balances.get(&source).ok_or_else(invalid)?;
            // visit_assignments emits positive rows only. Compare the
            // entire roster once, including providers rounded to zero.
            if remaining != 0
                || row.entry.supply_fault.is_some()
                || balance.deposit()? != row.balance
                || balance.refund != Some((row.entry.start.refund, row.release.fees.refund))
                || balance.judgment != row.release.adjudicator.map(|to| (to, row.release.fees.adjudication))
                || balance.delivery != row.release.delivery
                || balance.storage != row.release.fees.storage
            {
                return Err(invalid());
            }
            selected = Some(source);
            remaining = row.balance.held;
        }
        remaining = remaining.checked_sub(row.amount).ok_or_else(invalid)?;
        visit(row)
    })?;
    if remaining != 0 {
        return Err(invalid());
    }
    Ok(())
}

// Without Publish there is no service journal at all. A publication miss
// can still carry a signed failure plan. Require a selected prefix beginning
// before supply could start and ending at the actual miss or deferred lock.
// The empty result covers dedicated deposits only, never other source priors.
fn unpublished_cut(row: &Selected, parent: Option<Selected>, tip: Observed) -> io::Result<()> {
    let (miss, reason) = row.missed.ok_or_else(invalid)?;
    let expected = if row.certificate.is_some() { Failure::CertifiedUnsettled } else { Failure::NotCertified };
    if reason != expected
        || (tip != miss && row.locked != Some(tip))
        || !tip.follows(miss)
        || parent.is_some_and(|old| {
            old.claim != row.claim
                || old.original != row.original
                || old.work != row.work
                || old.reservation != row.reservation
                || old.g14.is_some()
                || old.certificate.is_some()
        })
    {
        return Err(invalid());
    }
    Ok(())
}

impl State {
    // The direct failure check has no earlier payment history. Only a
    // same-edge First can use it, and the child must still cover all
    // its credits at each destination. A historical replay instead
    // supplies the authenticated split of paid and pending amounts.
    pub(in super::super) fn gc2_failure_book_v3(
        &self,
        claim: Hash64,
        at: Position,
        cash: Option<&BTreeMap<Hash64, court::settlement::Prior>>,
    ) -> io::Result<Option<Book>> {
        let Some((j, _)) = self.checked_docket_v3(claim)? else {
            if cash.is_some_and(|m| !m.is_empty()) {
                return Err(invalid());
            }
            return Ok(None);
        };
        if cash.is_none() {
            queue::current(self, &j.book, &j.balances, at)?;
        }
        if !j.book.releases.is_empty() {
            visit_holds(&j.book, &j.accepted, &j.balances, None, |row| {
                if let Some(priors) = cash {
                    let prior = priors.get(&row.entry.start.source).ok_or_else(invalid)?;
                    if row.balance.prior(prior.paid, prior.credited)? != *prior {
                        return Err(invalid());
                    }
                }
                Ok(())
            })?;
        }
        Ok(Some(j.book))
    }

    /// Reconstruct the paid/credited split at this selected cut, from the
    /// authenticated parent preceding the first filing. Supply the store's
    /// contiguous forward journal, not an amount or an absence assertion.
    /// If no publication journal exists, start before G14 approval and
    /// cross the actual failure or lock. This checks the native coinbase
    /// drain prefix and grants no spending or branch selection authority.
    pub fn gc2_court_service_priors_v3<'a>(
        &self,
        claim: Hash64,
        parent: &State,
        selected: impl IntoIterator<Item = &'a PalwStateDeltaV2>,
        params: &crate::palw_state_v2::PalwStateParamsV2,
    ) -> io::Result<BTreeMap<Hash64, court::settlement::Prior>> {
        let target = key(DOCKET, claim);
        if parent.gc2_court_service_v3(claim)?.is_some_and(|b| !b.entries.is_empty()) {
            return Err(invalid());
        }
        let mut cash = ServiceCash::default();
        let mut state = parent.clone();
        let mut crossed = false;
        let mut saw_docket = false;
        let mut balances = Accounts::new();
        for delta in selected {
            crossed = true;
            let mut steps = delta.entries.iter().filter_map(|e| match e {
                Entry::LastPoint { old, new } => Some((old.as_ref(), new.as_ref())),
                _ => None,
            });
            if steps.next() != Some((state.last_point(), Some(&delta.point)))
                || steps.next().is_some()
                || state.last_point().is_some_and(|p| {
                    p.block == delta.point.block || p.blue_score >= delta.point.blue_score || p.daa_score > delta.point.daa_score
                })
            {
                return Err(invalid());
            }
            // Reuse both the queue prefix verifier and the authenticated
            // docket replay; a detached row or a short journal is insufficient.
            state = crate::palw_state_v2::replay_delta_owned_v1(state, delta, params, false).map_err(|_| invalid())?;
            cash.drain(&delta.entries)?;
            for (i, e) in delta.entries.iter().enumerate() {
                if let Entry::KernelRouteRow { table: TABLE, key, new, .. } = e
                    && key == &target
                {
                    saw_docket = true;
                    let next = decode(new.as_deref().ok_or_else(invalid)?)?;
                    replay_selected(&state, &balances, &next.balances, preceding(&delta.entries[..i]))?;
                    cash.credit(&balances, &next.balances)?;
                    balances = next.balances;
                }
            }
        }
        if state.last_point() != self.last_point() || state.state_root() != self.state_root() {
            return Err(invalid());
        }
        if let Some(book) = self.gc2_court_service_v3(claim)? {
            if balances != money::derive(&book)? {
                return Err(invalid());
            }
        } else {
            if !crossed || saw_docket {
                return Err(invalid());
            }
            let selected = self.court_selection_with_commitment(claim)?.ok_or_else(invalid)?;
            let tip = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
            selected.row.checked_through(tip, selected.contract.limits)?;
            unpublished_cut(&selected.row, parent.gc2_selected_court_v3(claim)?, tip)?;
        }
        cash.finish(self, &balances)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::PalwPayoutV2;
    fn row(to: Hash64, before: u64, amount: u64) -> Entry {
        let pay = |amount| PalwPayoutV2 { payload: to, amount };
        Entry::Payout { key: palw_panel_payout_key_v1(&to), old: (before != 0).then(|| pay(before)), new: Some(pay(before + amount)) }
    }
    #[test]
    fn no_publication_preserves_the_failure_cut_without_assuming_a_missing_ledger_is_empty() {
        let h = Hash64::from_u64_word;
        let at = |n| Observed { block: h(n), daa: n, ms: n };
        let mut row = Selected {
            claim: h(20),
            reservation: h(21),
            work: h(22),
            original: at(1),
            g14: None,
            certificate: None,
            adverse: None,
            missed: None,
            locked: None,
        };
        let before = row;
        assert!(unpublished_cut(&row, Some(before), at(5)).is_err());
        row.missed = Some((at(5), Failure::NotCertified));
        unpublished_cut(&row, Some(before), at(5)).unwrap();
        assert!(unpublished_cut(&row, Some(before), Observed { block: h(99), ..at(5) }).is_err());
        row.g14 = Some((at(2), h(23)));
        row.certificate = Some((at(3), h(24)));
        assert!(unpublished_cut(&row, Some(before), at(5)).is_err());
        row.missed = Some((at(5), Failure::CertifiedUnsettled));
        row.locked = Some(at(10));
        unpublished_cut(&row, Some(before), at(10)).unwrap();
        assert!(unpublished_cut(&row, Some(Selected { g14: row.g14, ..before }), at(10)).is_err());
        assert!(unpublished_cut(&row, Some(Selected { reservation: h(77), ..before }), at(10)).is_err());
        assert!(unpublished_cut(&row, None, at(11)).is_err());
    }

    #[test]
    fn release_credits_only_new_parts_and_return_and_keeps_unverified_storage() {
        let id = Hash64::from_u64_word;
        let source = id(1);
        let to = id(2);
        let accepted = Position { block: id(3), group: 1, order: 2, ms: 4 };
        let old =
            ServiceBalance { opening: 41, held: 30, occupation_burn: 6, delivery: vec![(accepted, to, 5)], ..Default::default() };
        let before = Accounts::from([(source, old.clone())]);
        replay(&Accounts::new(), &before, &[row(to, 0, 5)]).unwrap();
        let mut closed = old.clone();
        closed.held = 0;
        closed.delivery.push((Position { order: 3, ..accepted }, to, 7));
        closed.storage.insert(id(8), 6);
        closed.refund = Some((to, 17));
        let after = Accounts::from([(source, closed)]);
        let a = row(to, 5, 7);
        let b = row(to, 12, 17);
        let rows = [a.clone(), b.clone()];
        replay(&before, &after, preceding(&rows)).unwrap();
        assert_eq!(reserve(&before, &after, 0).unwrap(), reserve(&after, &after, 2).unwrap());
        replay(&after, &after, &[]).unwrap();
        assert!(replay(&after, &after, std::slice::from_ref(&b)).is_err());
        assert!(replay(&before, &after, &[b.clone(), a.clone()]).is_err());
        assert!(replay(&before, &after, &[row(to, 5, 24)]).is_err());
        assert!(replay(&before, &after, &[a.clone(), row(id(9), 0, 17)]).is_err());
        assert!(replay(&before, &after, &[a, b, row(id(8), 0, 6)]).is_err());
        assert!(replay(&after, &before, &[]).is_err());
    }

    #[test]
    fn released_generations_still_reserve_each_unsettled_storage_credit() {
        let id = Hash64::from_u64_word;
        let balance = ServiceBalance {
            opening: 19,
            occupation_burn: 2,
            storage: BTreeMap::from([(id(80), 3), (id(81), 0), (id(82), 5)]),
            refund: Some((id(90), 9)),
            ..Default::default()
        };
        let generations = Accounts::from([(id(1), balance.clone()), (id(2), balance)]);
        let empty = Accounts::new();
        let width = reserve(&empty, &empty, 1).unwrap();
        // Two immediate refunds; two positive held shares per generation.
        assert_eq!(reserve(&empty, &generations, 0).unwrap(), 6 * width);
        assert_eq!(reserve(&generations, &generations, 1).unwrap(), 5 * width);
        assert!(reserve(&generations, &generations, usize::MAX).is_err());
        replay(&generations, &generations, &[]).unwrap();
        assert!(replay(&generations, &generations, &[row(id(80), 0, 3)]).is_err());
    }

    #[test]
    fn same_edge_failure_requires_the_actual_child_credit_and_replay_preserves_the_prior_row() {
        use crate::palw_state_v2::{PalwStateParamsV2, PalwTransitionExtrasV1};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let at = Position { block: h(97), ms: 2001, group: 0, order: 1 };
        let (mut book, part) = court::upload::test_filing_at(Some(at));
        let miss = terminal_position(at.block, at.ms);
        book.sweep(miss, &BTreeMap::new()).unwrap();
        let payee = book.entries[&part.case].parts[0].fee_recipient;
        let current = money::derive(&book).unwrap();
        let none = Accounts::new();
        let mut b = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        let writes = [row(payee, 2, 5)];
        assert!(queue::current(&b.state, &book, &current, miss).is_err());
        b.add_panel_payout(payee, 4).unwrap();
        assert!(queue::current(&b.state, &book, &current, miss).is_err());
        b.add_panel_payout(payee, 1).unwrap();
        queue::current(&b.state, &book, &current, miss).unwrap();
        assert!(queue::current(&b.state, &book, &current, Position { block: h(98), ..miss }).is_err());
        // The replay has an additional authenticated parent credit.
        // Covering the new First alone is no longer sufficient.
        assert!(replay_selected(&b.state, &none, &current, &writes).is_err());
        b.add_panel_payout(payee, 2).unwrap();
        replay_selected(&b.state, &none, &current, &writes).unwrap();
        b.add_panel_payout(payee, 11).unwrap();
        replay_selected(&b.state, &none, &current, &writes).unwrap();
    }

    #[test]
    fn selected_service_credits_merge_once_then_drain_and_restore_with_the_parent() {
        use crate::palw_state_v2::{
            PalwStateCarriageV2, PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2, apply_palw_transition_v2, revert_delta_v2,
        };
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut b = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        let payee = h(73);
        let key = palw_panel_payout_key_v1(&payee);
        let accepted = Position { block: h(20), group: 0, order: 5, ms: 300 };
        let first =
            ServiceBalance { opening: 32, occupation_burn: 5, held: 22, delivery: vec![(accepted, payee, 5)], ..Default::default() };
        let before = Accounts::from([(h(40), first.clone())]);
        let mut closed = first;
        closed.held = 0;
        closed.judgment = Some((payee, 5));
        closed.storage.insert(h(81), 5);
        closed.refund = Some((payee, 12));
        let after = Accounts::from([(h(40), closed)]);
        enqueue(&mut b, &Accounts::new(), &before).unwrap();
        let start = b.entries.len();
        enqueue(&mut b, &before, &after).unwrap();
        let writes = b.entries[start..].to_vec();
        replay_selected(&b.state, &before, &after, &writes).unwrap();
        let end = b.entries.len();
        enqueue(&mut b, &after, &after).unwrap();
        assert_eq!(end, b.entries.len());
        assert_eq!(b.state.pending_payout(&key), Some(&PalwPayoutV2 { payload: payee, amount: 22 }));
        assert_eq!(b.state.pending_payouts_iter().count(), 1);
        let parent = PalwStateCarriageV2::from_state(&b.state).into_state(&params, Some(b.state.state_root())).unwrap();
        let point = Point { block: h(2), daa_score: 1, blue_score: 1, subsidy: 0 };
        let (paid, delta) = apply_palw_transition_v2(&parent, &params, &point, &[], None).unwrap();
        let mut cash = ServiceCash::default();
        cash.credit(&Accounts::new(), &before).unwrap();
        cash.credit(&before, &after).unwrap();
        let prior = cash.finish(&parent, &after).unwrap()[&h(40)];
        assert_eq!((prior.burned, prior.paid, prior.credited, prior.other_obligations), (5, 0, 22, 5));
        // The same recipient and the same 22-unit row cannot also back
        // a second source, even before either amount has been paid.
        let mut duplicate = after.clone();
        duplicate.insert(h(41), after[&h(40)].clone());
        let mut queued = ServiceCash::default();
        queued.credit(&Accounts::new(), &duplicate).unwrap();
        assert!(queued.finish(&parent, &duplicate).is_err());
        let mut missing = ServiceCash::default();
        missing.credit(&Accounts::new(), &after).unwrap();
        assert!(missing.finish(&paid, &after).is_err());
        let mut exact = ServiceCash::default();
        exact.credit(&Accounts::new(), &after).unwrap();
        exact.drain(&delta.entries).unwrap();
        let prior = exact.finish(&paid, &after).unwrap()[&h(40)];
        assert_eq!((prior.burned, prior.paid, prior.credited, prior.other_obligations), (5, 22, 0, 5));
        assert!(paid.pending_payout(&key).is_none());
        // The succeeding drain cannot stand in for the funding edge.
        assert!(replay_selected(&paid, &before, &after, &writes).is_err());
        let restored = revert_delta_v2(&paid, &delta, &params).unwrap();
        replay_selected(&restored, &before, &after, &writes).unwrap();
        assert_eq!(restored, parent);
        assert_eq!(apply_delta_v2(&restored, &delta, &params).unwrap(), paid);
    }

    #[test]
    fn an_intervening_write_cannot_replace_an_unpaid_service_before_failure() {
        let h = Hash64::from_u64_word;
        let to = h(71);
        let key = palw_panel_payout_key_v1(&to);
        let booked =
            Accounts::from([(h(1), ServiceBalance { opening: 8, occupation_burn: 1, refund: Some((to, 7)), ..Default::default() })]);
        let mut cash = ServiceCash::default();
        cash.credit(&Accounts::new(), &booked).unwrap();
        let payout = |payload, amount| Some(PalwPayoutV2 { payload, amount });
        // No update to this claim on either intermediate block. Even
        // restored totals cannot replace the reserved seven units.
        let lost = Entry::Payout { key, old: payout(to, 7), new: payout(to, 2) };
        assert!(cash.drain(&[lost, row(to, 2, 10)]).is_err());
        let moved = Entry::Payout { key, old: payout(to, 7), new: payout(h(90), 8) };
        assert!(cash.drain(&[moved]).is_err());
        assert!(cash.paid.is_empty());
        let drain = Entry::Payout { key, old: payout(to, 12), new: None };
        cash.drain(&[row(to, 7, 5)]).unwrap();
        cash.drain(&[drain, row(to, 0, 7)]).unwrap();
        assert_eq!(cash.finish(&State::genesis(), &booked).unwrap()[&h(1)].paid, 7);
    }

    #[test]
    fn shared_docket_credits_reject_replaced_debt_even_when_the_child_total_matches() {
        use crate::palw_state_v2::{PalwStateParamsV2, PalwTransitionExtrasV1};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut writer = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        let to = h(61);
        writer.add_panel_payout(to, 12).unwrap();
        let marker = |claim| Entry::KernelRouteRow { table: TABLE, key: key(DOCKET, claim), old: None, new: Some(vec![]) };
        let prior =
            Entry::Payout { key: palw_panel_payout_key_v1(&to), old: Some(PalwPayoutV2 { payload: to, amount: 7 }), new: None };
        // This checker follows the payout rows of two already verified
        // adjacent docket runs. The other five units are not this debt.
        let mut delta = PalwStateDeltaV2 {
            point: Point { block: h(50), daa_score: 1, blue_score: 1, subsidy: 0 },
            entries: vec![prior, row(to, 0, 3), marker(h(5)), row(to, 3, 4), marker(h(6)), row(to, 7, 5)],
        };
        check_docket_edges(&writer.state, &delta).unwrap();
        let mut short = delta.clone();
        short.entries.pop();
        assert!(check_docket_edges(&writer.state, &short).is_err());
        let replaced = Entry::Payout {
            key: palw_panel_payout_key_v1(&to),
            old: Some(PalwPayoutV2 { payload: to, amount: 7 }),
            new: Some(PalwPayoutV2 { payload: to, amount: 2 }),
        };
        delta.entries.pop();
        delta.entries.extend([replaced, row(to, 2, 10)]);
        assert!(check_docket_edges(&writer.state, &delta).is_err());
    }

    #[test]
    fn attributed_drain_only_counts_the_original_sources_before_same_key_reuse() {
        let h = Hash64::from_u64_word;
        let to = h(71);
        let case =
            |amount| ServiceBalance { opening: amount + 1, occupation_burn: 1, refund: Some((to, amount)), ..Default::default() };
        let initial = Accounts::from([(h(1), case(3)), (h(2), case(5))]);
        let mut next = initial.clone();
        next.insert(h(3), case(7));
        let drain =
            |amount| Entry::Payout { key: palw_panel_payout_key_v1(&to), old: Some(PalwPayoutV2 { payload: to, amount }), new: None };
        let mut short = ServiceCash::default();
        short.credit(&Accounts::new(), &initial).unwrap();
        assert!(short.drain(&[drain(7)]).is_err());
        assert!(short.paid.is_empty());
        assert_eq!(short.queued[&palw_panel_payout_key_v1(&to)].parts, BTreeMap::from([(h(1), 3), (h(2), 5)]));
        short.drain(&[drain(8)]).unwrap();
        assert!(short.queued.is_empty());
        assert_eq!(short.paid, BTreeMap::from([(h(1), 3), (h(2), 5)]));
        let mut exact = ServiceCash::default();
        exact.credit(&Accounts::new(), &initial).unwrap();
        exact.drain(&[drain(50)]).unwrap(); // 42 units belong to unrelated funding.
        exact.credit(&initial, &next).unwrap();
        assert_eq!(exact.paid, BTreeMap::from([(h(1), 3), (h(2), 5)]));
        assert_eq!(exact.queued[&palw_panel_payout_key_v1(&to)].parts, BTreeMap::from([(h(3), 7)]));
        exact.drain(&[drain(7)]).unwrap();
        let prior = exact.finish(&State::genesis(), &next).unwrap();
        assert_eq!((prior[&h(1)].paid, prior[&h(2)].paid, prior[&h(3)].paid), (3, 5, 7));
    }

    #[test]
    fn a_shared_service_row_cannot_partially_credit_equal_claims_or_overflow_the_last_source() {
        let h = Hash64::from_u64_word;
        let shares = BTreeMap::from([(h(1), 5), (h(2), 5)]);
        let last = *shares.keys().next_back().unwrap();
        let mut totals = BTreeMap::from([(last, u64::MAX - 4)]);
        assert!(ServiceCash::attribute(10, &shares, &mut totals).is_err());
        assert_eq!(totals, BTreeMap::from([(last, u64::MAX - 4)]));
        totals.clear();
        assert!(ServiceCash::attribute(5, &shares, &mut totals).is_err());
        assert!(totals.is_empty());
        ServiceCash::attribute(11, &shares, &mut totals).unwrap();
        assert_eq!(totals, shares);
    }

    #[test]
    fn service_credit_requires_the_original_prefix_and_preserves_the_occupation_burn() {
        let id = Hash64::from_u64_word;
        let to = id(1);
        let at = Position { block: id(3), group: 0, order: 2, ms: 4 };
        let account = ServiceBalance { opening: 25, held: 10, occupation_burn: 5, delivery: vec![(at, to, 10)], ..Default::default() };
        let before = Accounts::from([(id(4), account.clone())]);
        let mut end = account;
        end.held = 0;
        end.judgment = Some((id(9), 10));
        end.refund = Some((to, 0));
        let mut after = Accounts::from([(id(4), end)]);
        replay(&before, &after, &[row(id(9), 0, 10)]).unwrap();
        // An unchanged terminal row must also prove the old hold was
        // replaced. Moving one unit out of judgment keeps the sum equal.
        let mut mixed = after.clone();
        let stale = mixed.get_mut(&id(4)).unwrap();
        stale.held = 1;
        stale.judgment = Some((id(9), 9));
        assert!(replay(&mixed, &mixed, &[]).is_err());
        assert!(reserve(&mixed, &mixed, 0).is_err());
        assert!(replay(&before, &after, &[row(id(9), 0, 15)]).is_err());
        let mut short = before.clone();
        short.get_mut(&id(4)).unwrap().held -= 1;
        assert!(replay(&short, &after, &[row(id(9), 0, 10)]).is_err());
        after.get_mut(&id(4)).unwrap().delivery[0].0.order += 1;
        assert!(replay(&before, &after, &[row(id(9), 0, 10)]).is_err());
    }

    #[test]
    fn interleaved_delivery_and_payer_return_keep_their_original_addition_order() {
        use crate::palw_state_v2::{PalwStateParamsV2, PalwTransitionExtrasV1};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let recipient = h(30);
        let judge = h(31);
        let at = Position { block: h(10), group: 0, order: 1, ms: 100 };
        let closed = ServiceBalance {
            opening: 21,
            occupation_burn: 5,
            held: 0,
            delivery: vec![(at, recipient, 5)],
            judgment: Some((judge, 3)),
            refund: Some((recipient, 6)),
            storage: BTreeMap::from([(h(72), 2)]),
        };
        let accounts = Accounts::from([(h(40), closed)]);
        let mut writer = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        let cursor = writer.entries.len();
        enqueue(&mut writer, &Accounts::new(), &accounts).unwrap();
        let rows = &writer.entries[cursor..];
        assert_eq!(rows, &[row(recipient, 0, 5), row(judge, 0, 3), row(recipient, 5, 6)]);
        replay(&Accounts::new(), &accounts, rows).unwrap();
        let stale = [row(recipient, 0, 5), row(judge, 0, 3), row(recipient, 0, 6)];
        assert!(replay(&Accounts::new(), &accounts, &stale).is_err());
    }

    #[test]
    fn expiry_refunds_preflight_the_entire_shared_queue_before_the_first_write() {
        use crate::palw_state_v2::{PalwStateParamsV2, PalwTransitionExtrasV1};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let (mut book, last) = court::upload::test_filing_prefix();
        let start = money::derive(&book).unwrap();
        let payer = book.entries[&last.case].start.refund;
        let key = palw_panel_payout_key_v1(&payer);
        // A quiet jump beyond both deadlines still abandons an incomplete
        // upload, without a fresh delivery, judgment or storage payment.
        let at = Position { block: h(500), group: u32::MAX, order: u32::MAX, ms: book.times.limits.lock_ms };
        book.sweep(at, &BTreeMap::from([(last.case, BTreeSet::new())])).unwrap();
        let end = money::derive(&book).unwrap();
        let release = &book.releases[&last.case];
        assert_eq!(release.status, Status::Abandoned);
        assert_eq!(release.fees.refund, 10);
        assert_eq!(release.fees.storage[&h(31)], 5);
        // A second dedicated account has the very same refund destination.
        let pair = |map: &Accounts| {
            let mut pair = map.clone();
            pair.insert(h(91), map[&release.source].clone());
            pair
        };
        let before = pair(&start);
        let after = pair(&end);
        let mut blocked = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        blocked.add_panel_payout(payer, u64::MAX - 15).unwrap();
        let cursor = blocked.entries.len();
        assert!(enqueue(&mut blocked, &before, &after).is_err());
        assert_eq!(blocked.entries.len(), cursor);
        assert_eq!(blocked.state.pending_payout(&key).unwrap().amount, u64::MAX - 15);

        let mut b = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        b.add_panel_payout(payer, 7).unwrap();
        let cursor = b.entries.len();
        enqueue(&mut b, &before, &after).unwrap();
        let writes = &b.entries[cursor..];
        assert_eq!(writes.len(), 2);
        assert_eq!(b.state.pending_payout(&key).unwrap().amount, 27);
        replay(&before, &after, writes).unwrap();
        // Both additions individually pay 10, but the latter rewinds the
        // former credit. Reject it directly in the Court journal reader.
        assert!(replay(&before, &after, &[row(payer, 7, 10), row(payer, 7, 10)]).is_err());
        assert!(replay(&before, &after, &[row(payer, 7, 10), row(payer, 0, 10)]).is_err());
        let cursor = b.entries.len();
        enqueue(&mut b, &after, &after).unwrap();
        assert_eq!(cursor, b.entries.len());
    }

    #[test]
    fn abandoned_refund_crosses_the_real_parent_drain_and_each_shared_key_addition_once() {
        use crate::palw_state_v2::{
            PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2, apply_palw_transition_v2, revert_delta_v2,
        };
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let (mut book, part) = upload::test_filing_prefix();
        let payer = book.entries[&part.case].start.refund;
        let before = money::derive(&book).unwrap();
        let at = terminal_position(h(501), book.entries[&part.case].next_end + 1);
        book.sweep(at, &BTreeMap::from([(part.case, BTreeSet::new())])).unwrap();
        let end = money::derive(&book).unwrap();
        let release = &book.releases[&part.case];
        assert_eq!(release.status, Status::Abandoned);
        assert_eq!(end[&release.source].refund, Some((payer, 10)));
        assert_eq!(end[&release.source].retained().unwrap(), 5);

        let mut prior = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        prior.add_panel_payout(payer, 7).unwrap();
        let point = Point { block: at.block, daa_score: 1, blue_score: 1, subsidy: 0 };
        let (paid, mut delta) = apply_palw_transition_v2(&prior.state, &params, &point, &[], None).unwrap();
        let mut writer = TransitionBuilder::new(&paid, &params, false, false, false, false, &extras);
        writer.add_panel_payout(payer, 3).unwrap();
        let cut = delta.entries.len() + writer.entries.len();
        enqueue(&mut writer, &before, &end).unwrap();
        writer.add_panel_payout(payer, 6).unwrap();
        delta.entries.extend_from_slice(&writer.entries);
        let check = |edge: &PalwStateDeltaV2| {
            let refund = &edge.entries[cut..=cut];
            replay_selected(&writer.state, &before, &end, refund)?;
            check_credit_edge(&prior.state, &writer.state, edge, &end)
        };
        check(&delta).unwrap();
        // The increment still equals 10 and the tip can cover it. A
        // disconnected opening, a missing later credit or a repeated
        // credit must each prevent reporting this refund.
        let mut disconnected = delta.clone();
        disconnected.entries[cut] = row(payer, 2, 10);
        replay_selected(&writer.state, &before, &end, &disconnected.entries[cut..=cut]).unwrap();
        assert!(check(&disconnected).is_err());
        let mut short = delta.clone();
        short.entries.pop();
        assert!(check(&short).is_err());
        let mut repeated = delta.clone();
        repeated.entries.insert(cut + 1, delta.entries[cut].clone());
        assert!(check(&repeated).is_err());
        let mut no_drain = delta.clone();
        let removed = no_drain.entries.iter_mut().find(|e| matches!(e, Entry::Payout { new: None, .. })).unwrap();
        *removed = row(payer, 0, 1);
        assert!(check(&no_drain).is_err());
        // After a later payout and its undo, the restored 19 units
        // include this one refund only. Replaying pays that row once.
        let key = palw_panel_payout_key_v1(&payer);
        let next = Point { block: h(502), daa_score: 2, blue_score: 2, subsidy: 0 };
        let (settled, drain) = apply_palw_transition_v2(&writer.state, &params, &next, &[], None).unwrap();
        assert!(settled.pending_payout(&key).is_none());
        let restored = revert_delta_v2(&settled, &drain, &params).unwrap();
        assert_eq!(restored.pending_payout(&key).unwrap().amount, 19);
        check_credit_edge(&prior.state, &restored, &delta, &end).unwrap();
        assert_eq!(apply_delta_v2(&restored, &drain, &params).unwrap(), settled);
        check(&delta).unwrap();
    }

    #[test]
    fn inconclusive_refunds_only_the_unused_judgment_after_a_paid_delivery_and_replays_the_drain() {
        use crate::palw_state_v2::{
            PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2, apply_palw_transition_v2, revert_delta_v2,
        };
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let (mut book, part) = court::upload::test_filing_prefix();
        let case = part.case;
        // Delivery and the eventual refund share a queue key, but their
        // drains occur in different generations of that key.
        let recipient = part.fee_recipient;
        let key = palw_panel_payout_key_v1(&recipient);
        book.entries.get_mut(&case).unwrap().start.refund = recipient;
        book.append(part).unwrap();
        let ready = money::derive(&book).unwrap();
        let mut writer = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        enqueue(&mut writer, &Accounts::new(), &ready).unwrap();
        let mut cash = ServiceCash::default();
        cash.credit(&Accounts::new(), &ready).unwrap();
        let point = Point { block: h(81), daa_score: 1, blue_score: 1, subsidy: 0 };
        let (paid, first) = apply_palw_transition_v2(&writer.state, &params, &point, &[], None).unwrap();
        cash.drain(&first.entries).unwrap();
        assert!(paid.pending_payout(&key).is_none());
        let mut closing = TransitionBuilder::new(&paid, &params, false, false, false, false, &extras);
        let at = |n, ms| Position { block: h(n), ms, group: u32::MAX, order: u32::MAX };
        let roster = BTreeMap::from([(case, BTreeSet::new())]);
        book.sweep(at(82, book.entries[&case].window.resolve_end + 1), &roster).unwrap();
        let hold = money::derive(&book).unwrap();
        let cursor = closing.entries.len();
        enqueue(&mut closing, &ready, &hold).unwrap();
        assert_eq!(cursor, closing.entries.len());
        book.sweep(at(83, book.times.limits.lock_ms), &roster).unwrap();
        let end = money::derive(&book).unwrap();
        let release = &book.releases[&case];
        assert_eq!(release.status, Status::Inconclusive);
        enqueue(&mut closing, &hold, &end).unwrap();
        replay(&hold, &end, &closing.entries[cursor..]).unwrap();
        assert_eq!(closing.state.pending_payout(&key).unwrap().amount, 5);
        cash.credit(&hold, &end).unwrap();
        let next = Point { block: h(84), daa_score: 2, blue_score: 2, subsidy: 0 };
        let (settled, refund) = apply_palw_transition_v2(&closing.state, &params, &next, &[], None).unwrap();
        // No docket increment accompanies this payment. Reopen the old
        // credit and keep the separate provider reserve out of the drain.
        check_credit_edge(&closing.state, &settled, &refund, &end).unwrap();
        let mut missing = refund.clone();
        missing.entries.retain(|e| !matches!(e, Entry::Payout { key: k, new: None, .. } if *k == key));
        assert!(check_credit_edge(&closing.state, &settled, &missing, &end).is_err());
        assert!(check_credit_edge(&closing.state, &closing.state, &refund, &end).is_err());
        cash.drain(&refund.entries).unwrap();
        let prior = cash.finish(&settled, &end).unwrap()[&release.source];
        assert_eq!((prior.burned, prior.paid, prior.credited, prior.other_obligations), (10, 15, 0, 5));
        let restored = revert_delta_v2(&settled, &refund, &params).unwrap();
        assert_eq!(restored, closing.state);
        assert_eq!(apply_delta_v2(&restored, &refund, &params).unwrap(), settled);
    }
}
