//! Reconcile POSITION packets from different payers. The accepted-ID root
//! authenticates membership, not execution order. ordered_body retains body
//! index order, the selected parent precedes all other bodies, and fold_orders
//! does not reorder POSITION transfers/approvals relative to one another.
use super::*;
use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS;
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
    packets: BTreeMap<Hash64, Packet>,
}

impl ForeignWriters {
    /// Record every occurrence in the verified merge bodies, including local
    /// candidates. A second occurrence cannot establish a unique body slot.
    pub fn record_position(&mut self, id: Hash64, order: Order, payer: Option<Hash64>, source: Hash64, index: usize) {
        // Keep authenticated body order even if the payer cannot be used
        // for multi-account replay. Record each occurrence exactly once.
        self.observe_position(id, source, index);
        let rows = &mut self.positions;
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
    // The two packets have distinct payers. Two credits may share a wallet.
    // Do not fund a debit from an unordered credit or pick an allowance value
    // from an unordered approval and delegated transfer.
    fn independent(self, other: Self) -> bool {
        let keys = |p: Packet| match p.order.side {
            Side::Transfer { recipient, .. } => Some((Some((p.payer, p.order.bond)), Some(recipient), None)),
            Side::TransferFrom { owner, recipient, .. } => {
                Some((Some((owner, p.order.bond)), Some(recipient), Some((owner, p.order.bond, p.payer))))
            }
            Side::Approve { spender, .. } => Some((None, None, Some((p.payer, p.order.bond, spender)))),
            _ => None,
        };
        let (Some((a, dest, allowance)), Some((b, to, approval))) = (keys(self), keys(other)) else { return false };
        self.payer != other.payer
            && (allowance.is_none() || allowance != approval)
            && (a.is_none() || a != b && a != to.map(|id| (id, None)))
            && (b.is_none() || b != dest.map(|id| (id, None)))
    }
}

impl Positions {
    pub(super) fn overlaps(&self, signer: Hash64, local: &BTreeMap<Hash64, Order>) -> bool {
        self.packets.values().any(|p| {
            if p.payer == signer {
                return false;
            }
            match p.order.side {
                Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. } => {
                    local.values().any(|&o| AssetRows::possible_writer(o, signer, p.order, Some(p.payer)))
                }
                // A seller can also receive our transfer or own its source.
                // Replay the full reservation against that same wallet.
                Side::Limit { period: CONTINUOUS, buy: false, .. } => local.values().any(|o| match o.side {
                    Side::Transfer { recipient, .. } => p.payer == recipient,
                    Side::TransferFrom { owner, recipient, .. } => p.payer == owner || p.payer == recipient,
                    _ => false,
                }),
                _ => false,
            }
        })
    }

    // The body scan and the fill reader must describe exactly the same
    // sells. A foreign nonce cannot supply a missing maker or its price.
    pub(super) fn matches_sellers(&self, signer: Hash64, sales: &BTreeMap<Hash64, (Hash64, Order)>) -> bool {
        let mut count = 0;
        for (id, p) in &self.packets {
            if p.payer != signer && matches!(p.order.side, Side::Limit { period: CONTINUOUS, buy: false, .. }) {
                if p.order.bond.is_some() || sales.get(id) != Some(&(p.payer, p.order)) {
                    return false;
                }
                count += 1;
            }
        }
        count == sales.len()
    }

    fn complete(&self, signer: Hash64, target: Order, local: &BTreeMap<Hash64, Order>) -> bool {
        matches!(target.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. })
            && !self.unavailable
            && self.packets.len() > local.len()
            && self.packets.len() <= MAX_TRANSFERS
            && local.iter().all(|(id, order)| self.packets.get(id).is_some_and(|p| p.payer == signer && p.order == *order))
            && self.packets.iter().all(|(id, p)| {
                (p.payer == signer) == local.contains_key(id)
                    && (p.order.model, p.order.genesis) == (target.model, target.genesis)
                    && (matches!(p.order.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. })
                        || p.payer == signer
                            && matches!(p.order.side, Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. })
                        || p.payer != signer && p.order.bond.is_none()
                            && matches!(p.order.side, Side::Limit { period: CONTINUOUS, buy: false, .. }))
            })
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

    // Every packet must have consumed its own unique nonce below. Therefore
    // one payer's nonces also constrain the order of entire, contiguous bodies.
    // Use only these constraints and the parent, never a peer's response order.
    fn schedule(&self, parent: Hash64, listing: bool) -> Option<Vec<(Hash64, Packet)>> {
        // venue::ordered lifts continuous cancellations ahead of all other
        // actions while retaining the original order within each phase.
        let phase = |p: &Packet| !(listing && matches!(p.order.side, Side::Cancel { period: CONTINUOUS, .. }));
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
        if sources.len() > u64::BITS as usize {
            return None;
        }
        let mut prior = vec![0u64; sources.len()];
        for (_, a) in &rows {
            for (_, b) in &rows {
                if group(a) != group(b)
                    && (phase(a) < phase(b)
                        || phase(a) == phase(b) && a.source == parent
                        || a.payer == b.payer && action(a.order.side)?.1 < action(b.order.side)?.1)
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
        for (i, (_, a)) in rows.iter().enumerate() {
            let x = sources[&group(a)];
            if prior[x] & (1u64 << x) != 0 {
                return None;
            }
            for (_, b) in &rows[..i] {
                let y = sources[&group(b)];
                if x != y && prior[x] & (1u64 << y) == 0 && prior[y] & (1u64 << x) == 0 && !a.independent(*b) {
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
    pub(super) fn replay_shared(&self, after: &Self, point: AssetPoint, pairs: &book::Pairs) -> Option<Amounts> {
        let (signer, target, local) = &self.scope;
        let positions = &self.foreign.positions;
        if self.foreign != after.foreign || !positions.complete(*signer, *target, local) {
            return None;
        }
        let original = positions.packets.get(&point.transaction)?;
        if (original.source, original.index) != (point.source, point.source_index) {
            return None;
        }
        let mut balances = self.shared.clone()?;
        let mut result = None;
        let listing = self.profile.is_some_and(|profile| profile.listing.is_some());
        let mut credits = self.foreign.shared_credits(self, after, point)?;
        for (id, p) in positions.schedule(self.block, listing)? {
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
                Side::Limit { period: CONTINUOUS, buy: false, .. } if p.payer != *signer => {
                    credits.apply_sale(id, p.payer, *signer, &mut balances)?;
                }
                _ if p.payer == *signer => self.apply_book(after, point, pairs, &mut balances, &mut credits, id, p.order)?,
                _ => return None,
            }
        }
        (credits.sales_complete() && &balances == after.shared.as_ref()?).then_some(())?;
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
        assert!(a.schedule(h(9), true).is_none());
        let p = a.packets.get_mut(&h(10)).unwrap();
        p.order.side = Side::Cancel { nonce: 3, target: h(16), period: CONTINUOUS };
        let ids: Vec<_> = a.schedule(h(6), true).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [h(10), h(12), h(11)]);
        assert!(a.schedule(h(6), false).is_none());
    }

    #[test]
    fn bounded_schedule_handles_the_last_body_and_rejects_missing_witness() {
        let mut f = ForeignWriters::default();
        for n in 1..=MAX_TRANSFERS as u64 {
            let p = packet(100 + n, 1, n);
            f.record_position(h(n), p.order, Some(p.payer), p.source, 1);
        }
        assert_eq!(f.positions.schedule(h(101), true).unwrap().len(), MAX_TRANSFERS);
        assert!(!f.positions.unavailable);
        let p = packet(200, 1, 100);
        f.record_position(h(200), p.order, Some(p.payer), p.source, 1);
        assert!(f.positions.unavailable);
        let mut unknown = ForeignWriters::default();
        unknown.record_position(h(10), p.order, None, p.source, 1);
        assert!(unknown.positions.unavailable);
    }
}
