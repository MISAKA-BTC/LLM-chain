//! Resolve foreign sells from the two checked order indexes. Only
//! the local signer's nonce orders its own transfers. A resting buy may
//! receive its fill later. Use a maker credit only after another verified
//! order priority establishes that the sale preceded the next debit.
use super::*;
mod execution;
pub(super) use execution::Execution;
use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ForeignWriters {
    pub(super) conflict: bool,
    pub(super) positions: super::sequence::Positions,
    sells: BTreeMap<Hash64, (Hash64, Order)>,
}

#[derive(Default)]
pub(super) struct Credits {
    // Only for a new buy with at least one maker fill. Amounts are atoms.
    split: BTreeMap<Hash64, (u128, u128)>,
    pending: BTreeMap<u64, u128>,
    last: Option<u64>,
}

impl Credits {
    pub(super) fn at_placement(&self, id: Hash64, filled: u128, taker_only: bool) -> Option<u128> {
        match self.split.get(&id) {
            Some(&(now, later)) if !taker_only && now.checked_add(later)? == filled => Some(now),
            None if taker_only => Some(filled),
            _ => None,
        }
    }

    // The continuous book increments priority exactly once per successful
    // limit. A transfer, approval or cancel alone proves no such boundary.
    pub(super) fn before_limit(&mut self, priority: u64) -> Option<u128> {
        if self.last.is_some_and(|last| last >= priority) || self.pending.contains_key(&priority) {
            return None;
        }
        self.last = Some(priority);
        let mut ready = 0u128;
        while self.pending.first_key_value().is_some_and(|(&seq, _)| seq < priority) {
            ready = ready.checked_add(self.pending.pop_first()?.1)?;
        }
        Some(ready)
    }

    pub(super) fn deferred(&self) -> Option<u128> {
        self.pending.values().try_fold(0u128, |sum, &later| sum.checked_add(later))
    }
}

// Decoded only from checked_auction_order. The state reader has already
// verified the mirror, price, cumulative fees and counterparty identities.
#[derive(serde::Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
struct Fill {
    block: Hash64,
    maker: Hash64,
    taker: Hash64,
    trade_sequence: u64,
    trade_index: u32,
    tick: u32,
    lots: u64,
    cost_sompi: u64,
}

fn fills(row: &Value, id: Hash64, block: Hash64) -> Option<Vec<Fill>> {
    if row["fillsTruncated"] == true || row["tradeLinks"].as_array()?.len() > MAX_TRANSFERS {
        return None;
    }
    let links: Vec<Fill> = serde_json::from_value(row["tradeLinks"].clone()).ok()?;
    let priority = row["priority"].as_u64()?;
    let mut last = None;
    let mut lots = 0u64;
    let mut cost = 0u64;
    let mut counterparties = std::collections::BTreeSet::new();
    let mut taker_index = 0;
    for f in &links {
        let key = (f.trade_sequence, f.trade_index);
        if f.block != block
            || f.maker == f.taker
            || f.lots == 0
            || f.tick == 0
            || [f.maker, f.taker].contains(&Hash64::default())
            || !(f.maker == id && priority < f.trade_sequence || f.taker == id && priority == f.trade_sequence)
            || f.lots.checked_mul(100)?.checked_mul(u64::from(f.tick))? != f.cost_sompi
            || last.is_some_and(|prev| prev >= key)
        {
            return None;
        }
        let other = if f.maker == id {
            if row["tick"] != f.tick {
                return None;
            }
            f.taker
        } else {
            if f.trade_index != taker_index {
                return None;
            }
            taker_index += 1;
            f.maker
        };
        if !counterparties.insert(other) {
            return None;
        }
        cost = cost.checked_add(f.cost_sompi)?;
        lots = lots.checked_add(f.lots)?;
        last = Some(key);
    }
    (row["filledLots"] == lots && (row["buy"] == false || row["grossSompi"] == cost)).then_some(links)
}

impl ForeignWriters {
    /// Call for every canonical foreign occurrence, before excluding any
    /// transaction from the signer's nonce candidates. A different witness
    /// retaining the same ID locally disqualifies a cross-order attribution.
    pub fn observe(&mut self, target: Order, signer: Hash64, id: Hash64, other: Order, payer: Hash64) {
        if !AssetRows::possible_writer(target, signer, other, Some(payer)) {
            return;
        }
        if !matches!(other.side, Side::Limit { buy: false, period: CONTINUOUS, .. })
            || other.bond.is_some()
            || other.model != target.model
            || other.genesis != target.genesis
            || payer == signer
            || payer == Hash64::default()
            || id == Hash64::default()
            || (self.sells.len() >= MAX_TRANSFERS && !self.sells.contains_key(&id))
        {
            self.conflict = true;
        } else if let Some(old) = self.sells.insert(id, (payer, other)) {
            self.conflict |= old != (payer, other);
        }
    }

    pub(super) fn discard_sale(&mut self, id: &Hash64) {
        self.sells.remove(id);
    }

    pub(super) fn has_sells(&self) -> bool {
        !self.sells.is_empty()
    }

    pub(super) fn orders(&self, local: &BTreeMap<Hash64, Order>) -> Option<BTreeMap<Hash64, Order>> {
        if self.conflict || self.sells.is_empty() || self.sells.len().checked_add(local.len())? > MAX_TRANSFERS {
            return None;
        }
        let mut all = local.clone();
        for (&id, &(_, order)) in &self.sells {
            if all.insert(id, order).is_some() {
                return None;
            }
        }
        Some(all)
    }

    pub(super) fn credits(&self, before: &AssetRows, after: &AssetRows, p: AssetPoint) -> Option<Credits> {
        let mut credits = Credits::default();
        if self.conflict || self != &after.foreign {
            return None;
        }
        if self.sells.is_empty() {
            return Some(credits);
        }
        let (signer, _, local) = &before.scope;
        let profile = before.profile?;
        let balances = before.balances.as_ref()?;
        if profile.listing.is_none() || local.len().checked_add(self.sells.len())? > MAX_TRANSFERS {
            return None;
        }
        let mut sales = BTreeMap::new();
        let mut priorities = std::collections::BTreeSet::new();
        for (&id, &(seller, order)) in &self.sells {
            // A sale by another observed account also changes its own
            // inventory. That debit cannot be dropped from this replay.
            if local.contains_key(&id) || balances.observes(seller) {
                return None;
            }
            let change = before.book.change(&after.book, Some(profile), seller, order, id, p, &book::Pairs::new())?;
            let row = after.book.0.get(&id)?;
            let links = fills(row, id, p.accepting)?;
            if change.reserved_atoms.is_none() || !priorities.insert(row["priority"].as_u64()?) {
                return None;
            }
            for f in links {
                let buyer = if f.taker == id { f.maker } else { f.taker };
                if !local.contains_key(&buyer)
                    || u64::from(f.tick) < row["tick"].as_u64()?
                    || sales.len() >= MAX_TRANSFERS
                    || sales.insert((f.trade_sequence, f.trade_index), f).is_some()
                {
                    return None;
                }
            }
        }
        for (&id, &order) in local {
            let Side::Limit { buy: true, period: CONTINUOUS, tick, .. } = order.side else { continue };
            let row = after.book.0.get(&id)?;
            if row["owner"] != json!(signer) || before.book.0.get(&id)?["status"] != "not-found" {
                return None;
            }
            if !priorities.insert(row["priority"].as_u64()?) {
                return None;
            }
            if row["filledLots"] == 0 {
                continue;
            }
            let mut now = 0u128;
            let mut later = 0u128;
            for f in fills(row, id, p.accepting)? {
                let atoms = u128::from(f.lots).checked_mul(profile.lot_atoms)?;
                if f.maker == id {
                    if f.tick != tick || sales.remove(&(f.trade_sequence, f.trade_index))? != f {
                        return None;
                    }
                    later = later.checked_add(atoms)?;
                    let due = credits.pending.entry(f.trade_sequence).or_default();
                    *due = due.checked_add(atoms)?;
                } else {
                    // The incoming buy can also hit an older resting sell.
                    // checked_auction_order already verified that mirror.
                    if f.tick > tick
                        || local.contains_key(&f.maker)
                        || (self.sells.contains_key(&f.maker) && sales.remove(&(f.trade_sequence, f.trade_index))? != f)
                    {
                        return None;
                    }
                    now = now.checked_add(atoms)?;
                }
            }
            if later != 0 {
                credits.split.insert(id, (now, later));
            }
        }
        sales.is_empty().then_some(credits)
    }
}
