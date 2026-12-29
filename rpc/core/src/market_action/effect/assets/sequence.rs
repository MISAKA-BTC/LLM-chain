//! Reconcile POSITION packets from different payers. The accepted-ID root
//! authenticates membership, not execution order. ordered_body retains body
//! index order, the selected parent precedes all other bodies, and fold_orders
//! does not reorder POSITION transfers/approvals relative to one another.
use super::*;
mod consumed;
mod steps;
mod alternatives;
use crate::market_action::sources::{CheckedOrder, Locations};
use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, MARKET_1_CONTINUOUS};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Packet {
    payer: Hash64,
    order: Order,
    source: Hash64,
    index: u32,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Positions {
    unavailable: bool,
    pub(super) verified: Option<CheckedOrder>,
    packets: BTreeMap<Hash64, Packet>,
}

impl ForeignWriters {
    /// Call once after authenticating the bodies and recording all occurrences.
    /// This projection is only usable for the two selected roots it came from.
    pub fn bind_execution_order(
        &mut self, profile: kaspa_consensus_core::palw_gc2::profile::Gc2Profile,
        accepting: &kaspa_consensus_core::header::Header, parent: Hash64, blocks: &[Hash64],
        headers: &BTreeMap<Hash64, std::sync::Arc<kaspa_consensus_core::header::Header>>, ids: &Locations,
    ) -> std::io::Result<()> {
        let order = CheckedOrder::reopen(profile, accepting, parent, blocks, headers, ids)?;
        let rows = &mut self.positions;
        if rows.verified.is_some() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "duplicate POSITION execution order"));
        }
        if rows.packets.iter().any(|(id, p)| ids.get(id) != Some(&(p.source, p.index))) {
            rows.unavailable = true;
        }
        rows.verified = Some(order);
        Ok(())
    }

    /// Record accepted slots (all possible occurrences for legacy bodies), including local
    /// candidates. A second occurrence cannot establish a unique body slot.
    pub fn record_position(&mut self, id: Hash64, order: Order, payer: Option<Hash64>, source: Hash64, index: usize) {
        // Keep authenticated body order even if the payer cannot be used
        // for multi-account replay. Record each occurrence exactly once.
        self.observe_position(id, source, index);
        let rows = &mut self.positions;
        if rows.verified.is_some() { rows.unavailable = true; }
        if rows.unavailable {
            return;
        }
        if let (Some(payer), Ok(index)) = (payer, u32::try_from(index))
            && index != 0
            && ![id, payer, source].contains(&Hash64::default())
            && rows.packets.len() < MAX_TRANSFERS
            && rows.packets.insert(id, Packet { payer, order, source, index }).is_none()
        {
            return;
        }
        rows.unavailable = true;
    }
}

impl Packet {
    fn priority_cancel(&self, listing: bool) -> bool {
        listing && matches!(self.order.side, Side::Cancel { period: CONTINUOUS | MARKET_1_CONTINUOUS, .. })
    }

    // The two packets have distinct payers. Two credits may share a wallet.
    // Do not fund a debit from an unordered credit or pick an allowance value
    // from an unordered approval and delegated transfer.
    fn independent(self, id: Hash64, other: Self, other_id: Hash64, trades: &cross::Execution) -> bool {
        let keys = |p: Packet| match p.order.side {
            Side::Transfer { recipient, .. } => Some((Some((p.payer, p.order.bond)), Some(recipient), None)),
            Side::TransferFrom { owner, recipient, .. } => {
                Some((Some((owner, p.order.bond)), Some(recipient), Some((owner, p.order.bond, p.payer))))
            }
            Side::Approve { spender, .. } => Some((None, None, Some((p.payer, p.order.bond, spender)))),
            // Treat the entire owner wallet as reserved for book changes.
            // Another account can also be credited at this taker's slot.
            Side::Limit { .. } | Side::Cancel { .. } | Side::Replace { .. } => Some((Some((p.payer, None)), None, None)),
            _ => None,
        };
        let (Some((a, dest, allowance)), Some((b, to, approval))) = (keys(self), keys(other)) else { return false };
        let receives = |source, incoming| match source {
            Some((owner, None)) => trades.credits_wallet(incoming, owner),
            _ => false,
        };
        self.payer != other.payer
            && !receives(a, other_id)
            && !receives(b, id)
            && (allowance.is_none() || allowance != approval)
            && (a.is_none() || a != b && a != to.map(|id| (id, None)))
            && (b.is_none() || b != dest.map(|id| (id, None)))
    }
}

impl Positions {
    // Even a sale by the signer may credit an older bid belonging to
    // a recipient or a delegated owner. Include it in the slot replay.
    fn has_ask(&self) -> bool {
        self.packets.values().any(|p| matches!(p.order.side, Side::Limit { period: CONTINUOUS | MARKET_1_CONTINUOUS, buy: false, .. }))
    }

    pub(super) fn overlaps(&self, signer: Hash64, local: &BTreeMap<Hash64, Order>, sellers: bool) -> bool {
        // The legacy observer records no packets and can only use the
        // checked single-wallet path. A partial scan is never a legacy read.
        if self.unavailable || self.has_ask() || (sellers && !self.packets.is_empty()) {
            return true;
        }
        self.packets.values().any(|p| {
            p.payer != signer && local.values().any(|&o| AssetRows::possible_writer(o, signer, p.order, Some(p.payer)))
        })
    }

    pub(super) fn matches_slots(&self, slots: &BTreeMap<Hash64, Option<(Hash64, usize)>>) -> bool {
        self.packets.len() == slots.len() && self.packets.iter().all(|(id, p)| {
            slots.get(id) == Some(&Some((p.source, p.index as usize)))
        })
    }

    // The body scan and the fill reader must describe exactly the same
    // sells. A foreign nonce cannot supply a missing maker or its price.
    pub(super) fn matches_sources(
        &self,
        signer: Hash64,
        sales: &BTreeMap<Hash64, (Hash64, Order)>,
        slots: &BTreeMap<Hash64, Option<(Hash64, usize)>>,
    ) -> bool {
        if !self.matches_slots(slots) {
            return false;
        }
        let mut count = 0;
        for (id, p) in &self.packets {
            if p.payer != signer && matches!(p.order.side, Side::Limit { period: CONTINUOUS | MARKET_1_CONTINUOUS, buy: false, .. }) {
                if p.order.bond.is_some() || sales.get(id) != Some(&(p.payer, p.order)) {
                    return false;
                }
                count += 1;
            }
        }
        count == sales.len()
    }

    // Even independent foreign packets are part of the complete ordered
    // snapshot used when a local movement has more than one predecessor.
    pub(super) fn mixed_candidates(&self, signer: Hash64, local: &BTreeMap<Hash64, Order>) -> bool {
        let mut seen = BTreeSet::new();
        self.verified.is_some()
            && self.packets.values().any(|p| p.payer != signer)
            && local.values().any(|o| action(o.side).is_some_and(|(_, n, _)| !seen.insert(n)))
    }

    fn complete(&self, signer: Hash64, target: Order, local: &BTreeMap<Hash64, Order>) -> bool {
        matches!(target.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. })
            && !self.unavailable
            && (self.packets.len() > local.len() || self.has_ask() || self.verified.is_some())
            && self.packets.len() <= MAX_TRANSFERS
            && local.iter().all(|(id, order)| self.packets.get(id).is_some_and(|p| p.payer == signer && p.order == *order))
            && self.packets.iter().all(|(id, p)| {
                (p.payer == signer) == local.contains_key(id)
                    && (p.order.model, p.order.genesis) == (target.model, target.genesis)
                    && action(p.order.side).is_some()
            })
    }

    // Read only bids competing for another signer's own nonce. The
    // membership bound covers all packets, including the original.
    pub(super) fn competing_bids(&self, signer: Hash64) -> BTreeMap<Hash64, Order> {
        if self.unavailable || self.verified.is_none() {
            return BTreeMap::new();
        }
        let mut counts = BTreeMap::new();
        for p in self.packets.values().filter(|p| p.payer != signer) {
            if let Some((_, nonce, _)) = action(p.order.side) {
                *counts.entry((p.payer, nonce)).or_insert(0usize) += 1;
            }
        }
        self.packets.iter().filter_map(|(&id, p)| {
            let nonce = match p.order.side {
                Side::Limit { buy: true, nonce, .. } | Side::Replace { buy: true, nonce, .. } => nonce,
                _ => return None,
            };
            (p.order.bond.is_none() && counts.get(&(p.payer, nonce)).is_some_and(|&n| n > 1)).then_some((id, p.order))
        }).collect()
    }

    pub(super) fn orders(&self) -> BTreeMap<Hash64, Order> {
        self.packets.iter().map(|(&id, p)| (id, p.order)).collect()
    }

    pub(super) fn read(
        &self,
        state: &PalwChainStateV2,
        signer: Hash64,
        target: Order,
        local: &BTreeMap<Hash64, Order>,
    ) -> Option<Balances> {
        self.complete(signer, target, local).then_some(())?;
        Balances::read_for(state, target.model, signer, self.packets.values().map(|p| (p.payer, p.order)))
    }

    // Accepted transactions need not have advanced POSITION state. Only
    // successful operations consume the payer's exact next nonce. Keep
    // every original for source/slot checks, then discard only packets
    // outside the interval authenticated by the two neighboring states.
    // A competing packet *inside* the interval is still ambiguous.
    fn applied(
        &self, before: &AssetRows, point: AssetPoint, start: &Balances, end: &Balances, local_only: bool,
    ) -> Option<Vec<(Hash64, Packet)>> {
        let (signer, _, local) = &before.scope;
        let original = self.packets.get(&point.transaction)?;
        if self.unavailable || self.verified.as_ref()?.accepting != point.accepting
            || (original.source, original.index) != (point.source, point.source_index)
            || !before.foreign.matches_positions(*signer)
            || !local.iter().all(|(id, o)| self.packets.get(id).is_some_and(|p| p.payer == *signer && p.order == *o))
        {
            return None;
        }
        // The reopened plan fixes the entire order without using fill
        // priorities. Those are checked again while applying actual trades.
        let listing = before.profile.is_some_and(|profile| profile.listing.is_some());
        let mut progress = BTreeMap::new();
        let mut applied = Vec::new();
        for (id, packet) in self.schedule(before.block, listing, &cross::Execution::default())? {
            if packet.payer != *signer && local_only {
                continue;
            }
            if (packet.payer == *signer) != local.contains_key(&id) {
                return None;
            }
            let first = start.nonce(*signer, packet.payer)?;
            let last = end.nonce(*signer, packet.payer)?;
            let (next, _) = progress.entry(packet.payer).or_insert((first, last));
            let nonce = action(packet.order.side)?.1;
            if !(first..last).contains(&nonce) {
                continue;
            }
            if *next != nonce {
                return None;
            }
            *next = nonce.checked_add(1)?;
            applied.push((id, packet));
        }
        (progress.values().all(|(n, end)| n == end)
            && applied.iter().any(|(id, _)| *id == point.transaction)).then_some(applied)
    }

    // Only an independently reopened GC2 order may contain competing
    // candidates. For legacy reads every packet must consume a unique
    // nonce, so one payer can constrain the order of contiguous bodies.
    // Reject dependent ties in that partial order.
    fn schedule(&self, parent: Hash64, listing: bool, trades: &cross::Execution) -> Option<Vec<(Hash64, Packet)>> {
        // venue::ordered lifts continuous cancellations ahead of all other
        // actions while retaining the original order within each phase.
        let phase = |p: &Packet| !p.priority_cancel(listing);
        let group = |p: &Packet| (phase(p), p.source);
        let mut rows: Vec<_> = self.packets.iter().map(|(&id, &p)| (id, p)).collect();
        let mut sources = BTreeMap::new();
        let mut slots = BTreeSet::new();
        for (_, p) in &rows {
            if !slots.insert((p.source, p.index)) {
                return None;
            }
            let next = sources.len();
            sources.entry(group(p)).or_insert(next);
        }
        if let Some(plan) = &self.verified {
            if parent != plan.parent || rows.iter().any(|(_, p)| !plan.ranks.contains_key(&p.source)) {
                return None;
            }
            // The venue's cancellation phase is stable within each phase.
            // Replay still checks each payer nonce and order priority.
            rows.sort_by_key(|(_, p)| (phase(p), plan.ranks[&p.source], p.index));
            return Some(rows);
        }
        if sources.len() > u64::BITS as usize {
            return None;
        }
        let mut prior = vec![0u64; sources.len()];
        for (a_id, a) in &rows {
            for (b_id, b) in &rows {
                if group(a) != group(b)
                    && (phase(a) < phase(b)
                        || phase(a) == phase(b) && a.source == parent
                        || a.payer == b.payer && action(a.order.side)?.1 < action(b.order.side)?.1
                        || trades.priorities.get(a_id).zip(trades.priorities.get(b_id)).is_some_and(|(x, y)| x < y))
                {
                    prior[sources[&group(b)]] |= 1u64.checked_shl(sources[&group(a)] as u32)?;
                }
            }
        }
        for k in 0..prior.len() {
            let ancestors = prior[k];
            for set in &mut prior {
                if *set & (1u64 << k) != 0 {
                    *set |= ancestors;
                }
            }
        }
        for (i, (a_id, a)) in rows.iter().enumerate() {
            let x = sources[&group(a)];
            if prior[x] & (1u64 << x) != 0 {
                return None;
            }
            for (b_id, b) in &rows[..i] {
                let y = sources[&group(b)];
                if x != y && prior[x] & (1u64 << y) == 0 && prior[y] & (1u64 << x) == 0 && !a.independent(*a_id, *b, *b_id, trades) {
                    return None;
                }
            }
        }
        // A strict successor has a strict superset of its predecessor's
        // ancestors. Any remaining ties commute, including shared credits.
        rows.sort_by_key(|(_, p)| (prior[sources[&group(p)]].count_ones(), p.source, p.index));
        Some(rows)
    }
}

impl AssetRows {
    // Preserve the legacy all-candidates rule without an authenticated
    // order. With GC2 verify source order even for a single payer.
    pub(super) fn local_steps(
        &self, point: AssetPoint, start: &Balances, end: &Balances,
    ) -> Option<BTreeMap<u64, (Hash64, Order)>> {
        let positions = &self.foreign.positions;
        let mut steps = BTreeMap::new();
        if positions.verified.is_some() {
            for (id, packet) in positions.applied(self, point, start, end, true)? {
                steps.insert(action(packet.order.side)?.1, (id, packet.order));
            }
        } else {
            let candidates = &self.scope.2;
            if start.next.checked_add(candidates.len() as u64)? != end.next {
                return None;
            }
            for (&id, &order) in candidates {
                if steps.insert(action(order.side)?.1, (id, order)).is_some() {
                    return None;
                }
            }
        }
        Some(steps)
    }

    pub(super) fn replay_shared(&self, after: &Self, point: AssetPoint, pairs: &book::Pairs) -> Option<Amounts> {
        self.replay_schedule(after, point, pairs, false)
    }

    pub(super) fn replay_alternatives(&self, after: &Self, point: AssetPoint, pairs: &book::Pairs) -> Option<Amounts> {
        self.replay_schedule(after, point, pairs, true)
    }

    fn replay_schedule(&self, after: &Self, point: AssetPoint, pairs: &book::Pairs, alternatives: bool) -> Option<Amounts> {
        let (signer, target, local) = &self.scope;
        let positions = &self.foreign.positions;
        if self.foreign != after.foreign
            || !positions.complete(*signer, *target, local)
            || !self.foreign.matches_positions(*signer)
        {
            return None;
        }
        if positions.verified.as_ref().is_some_and(|plan| plan.accepting != point.accepting) {
            return None;
        }
        let original = positions.packets.get(&point.transaction)?;
        if (original.source, original.index) != (point.source, point.source_index) {
            return None;
        }
        if alternatives && positions.verified.as_ref().is_none_or(|plan| plan.parent != self.block) {
            return None;
        }
        let (mut balances, end) = if alternatives && positions.packets.len() == local.len()
            && !self.foreign.conflict && !self.foreign.has_sells()
        {
            (self.balances.clone()?, after.balances.as_ref()?)
        } else {
            (self.shared.clone()?, after.shared.as_ref()?)
        };
        let mut result = None;
        let listing = self.profile.is_some_and(|profile| profile.listing.is_some());
        let mut foreign = BTreeMap::<Hash64, BTreeMap<Hash64, Order>>::new();
        for (&id, p) in &positions.packets {
            if p.payer != *signer {
                foreign.entry(p.payer).or_default().insert(id, p.order);
            }
        }
        let mut pairs_by_payer = BTreeMap::new();
        for (&payer, orders) in &foreign {
            let interval = balances.nonce(*signer, payer)?..end.nonce(*signer, payer)?;
            pairs_by_payer.insert(payer, book::pairs_for(self, after, point, payer, orders, interval));
        }
        // The strict path requires a single packet per consumed nonce.
        // Partial replay must retain every viable candidate in authenticated
        // order until its alternatives agree on both the target and balances.
        let (mut trades, schedule) = if positions.verified.is_some() && !alternatives {
            let schedule = positions.applied(self, point, &balances, end, false)?;
            let orders = schedule.iter().map(|(id, p)| (*id, p.order)).collect();
            (cross::Execution::read(&orders, &self.book, &after.book, self.profile, point.accepting)?, schedule)
        } else {
            let trades = cross::Execution::read(&positions.orders(), &self.book, &after.book, self.profile, point.accepting)?;
            let schedule = positions.schedule(self.block, listing, &trades)?;
            (trades, schedule)
        };
        let change = |id, p: Packet| {
            let links = if p.payer == *signer { pairs } else { pairs_by_payer.get(&p.payer)? };
            let effect = self.book.change(&after.book, self.profile, p.payer, p.order, id, point, links)?;
            if let Side::Limit { period: CONTINUOUS | MARKET_1_CONTINUOUS, buy: false, .. } = p.order.side {
                let returned = effect.prevention.and_then(|x| x.returned_atoms).unwrap_or(0);
                if effect.filled?.checked_add(effect.held_atoms?)?.checked_add(returned)? != effect.reserved_atoms? {
                    return None;
                }
            }
            Some(effect)
        };
        if alternatives {
            return alternatives::replay(*signer, point, balances, end, &schedule, trades, change);
        }
        for (id, p) in schedule {
            balances.advance(*signer, p.payer, action(p.order.side)?.1)?;
            match p.order.side {
                Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. } => {
                    if palw_model_sell_window_v1(point.daa, p.order.deadline) != PalwModelSellWindowV1::Live {
                        return None;
                    }
                    let amounts = balances.apply(p.payer, p.order)?;
                    if id == point.transaction {
                        result = Some(amounts);
                    }
                }
                _ => {
                    change(id, p)?.adjust_hold(balances.wallet(p.payer)?)?;
                    trades.apply(id, &mut balances)?;
                }
            }
        }
        (trades.finished() && &balances == end).then_some(())?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn packet(source: u64, index: u32, nonce: u64) -> Packet {
        Packet {
            source: h(source),
            index,
            payer: h(3),
            order: Order {
                model: h(2),
                genesis: h(1),
                deadline: 20,
                bond: None,
                side: Side::Transfer { recipient: h(4), atoms: 1, nonce },
            },
        }
    }

    #[test]
    fn contiguous_body_order_rejects_nonce_cycles_and_honors_cancel_phase() {
        let mut a = Positions::default();
        a.packets.insert(h(10), packet(5, 1, 3));
        a.packets.insert(h(11), packet(5, 2, 5));
        a.packets.insert(h(12), packet(6, 1, 4));
        assert!(a.schedule(h(9), true, &cross::Execution::default()).is_none());
        let p = a.packets.get_mut(&h(10)).unwrap();
        p.order.side = Side::Cancel { nonce: 3, target: h(16), period: CONTINUOUS };
        let ids: Vec<_> = a.schedule(h(6), true, &cross::Execution::default()).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [h(10), h(12), h(11)]);
        assert!(a.schedule(h(6), false, &cross::Execution::default()).is_none());
    }

    #[test]
    fn reopened_body_ranks_keep_the_stable_cancellation_phase() {
        let mut a = Positions::default();
        a.packets.insert(h(10), packet(5, 1, 5));
        a.packets.insert(h(11), packet(5, 2, 3));
        a.packets.insert(h(12), packet(6, 1, 4));
        a.packets.get_mut(&h(11)).unwrap().order.side =
            Side::Cancel { nonce: 3, target: h(16), period: CONTINUOUS };
        a.verified = Some(CheckedOrder { accepting:h(8), parent:h(6), ranks:BTreeMap::from([(h(6),0),(h(5),1)]) });
        let ids = |listing| a.schedule(h(6), listing, &cross::Execution::default()).unwrap()
            .into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids(true), [h(11), h(12), h(10)]);
        assert_eq!(ids(false), [h(12), h(10), h(11)]);
        assert!(a.schedule(h(5), true, &cross::Execution::default()).is_none());
    }

    #[test]
    fn bounded_schedule_handles_the_last_body_and_rejects_missing_witness() {
        let mut f = ForeignWriters::default();
        for n in 1..=MAX_TRANSFERS as u64 {
            let p = packet(100 + n, 1, n);
            f.record_position(h(n), p.order, Some(p.payer), p.source, 1);
        }
        assert_eq!(f.positions.schedule(h(101), true, &cross::Execution::default()).unwrap().len(), MAX_TRANSFERS);
        assert!(!f.positions.unavailable);
        let p = packet(200, 1, 100);
        f.record_position(h(200), p.order, Some(p.payer), p.source, 1);
        assert!(f.positions.unavailable);
        let mut unknown = ForeignWriters::default();
        unknown.record_position(h(10), p.order, None, p.source, 1);
        assert!(unknown.positions.unavailable);
    }
}
