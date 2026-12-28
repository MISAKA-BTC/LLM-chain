//! Resolve foreign sells from the two checked order indexes. Only
//! the local signer's nonce orders its own transfers. A resting buy may
//! receive its fill later. Only a verified limit priority or two unique
//! positions in one authenticated body can place that sale before a debit.
use super::*;
use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ForeignWriters {
    pub(super) conflict: bool,
    pub(super) positions: super::sequence::Positions,
    // None means the same ID was also found in another slot. Never use
    // iteration order of the merge set, hash order, or a foreign nonce.
    body_slots: BTreeMap<Hash64, Option<(Hash64, usize)>>,
    sells: BTreeMap<Hash64, (Hash64, Order)>,
}

#[derive(Default)]
pub(super) struct Credits {
    // Only for a new buy with at least one maker fill. Amounts are atoms.
    split: BTreeMap<Hash64, (u128, u128)>,
    pending: BTreeMap<u64, u128>,
    last: Option<u64>,
    takers: BTreeMap<u64, Hash64>,
    // Only for multi-payer replay. The seller's reservation is made in
    // full before a self-match release or a resting buyer's credit.
    debits: BTreeMap<Hash64, Sale>,
}

struct Sale {
    priority: u64,
    reserved: u128,
    returned: u128,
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

    // A continuous sale and a transfer are both in the ordinary (non
    // priority-cancel) pass of fold_orders. ordered_body preserves original
    // tx indices, including across its parallel validation windows.
    pub(super) fn before_debit(&mut self, writers: &ForeignWriters, debit: Hash64) -> Option<u128> {
        let mut ready = 0u128;
        for (&seq, &seller) in &self.takers {
            if writers.precedes(seller, debit) && let Some(atoms) = self.pending.remove(&seq) {
                ready = ready.checked_add(atoms)?;
            }
        }
        Some(ready)
    }

    pub(super) fn apply_sale(
        &mut self, id: Hash64, seller: Hash64, buyer: Hash64, balances: &mut Balances,
    ) -> Option<()> {
        let Sale { priority, reserved, returned } = self.debits.remove(&id)?;
        if seller == buyer || self.takers.get(&priority) != Some(&id)
            || self.last.is_some_and(|last| last >= priority)
            || self.pending.first_key_value().is_some_and(|(&seq, _)| seq < priority)
        {
            return None;
        }
        self.last = Some(priority);
        let source = balances.wallet(seller)?;
        *source = source.checked_sub(reserved)?.checked_add(returned)?;
        if let Some(atoms) = self.pending.remove(&priority) {
            let target = balances.wallet(buyer)?;
            *target = target.checked_add(atoms)?;
        }
        Some(())
    }

    pub(super) fn sales_complete(&self) -> bool {
        self.debits.is_empty() && self.pending.is_empty()
    }

    pub(super) fn has_maker_credits(&self) -> bool {
        !self.pending.is_empty()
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

fn fills(row: &Value, id: Hash64, block: Option<Hash64>) -> Option<Vec<Fill>> {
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
        if f.block == Hash64::default() || block.is_some_and(|expected| expected != f.block)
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
    /// Observe every occurrence of each accepted candidate in authenticated
    /// merge bodies, including the requested transaction and duplicate IDs.
    pub fn observe_position(&mut self, id: Hash64, source: Hash64, index: usize) {
        if self.body_slots.len() >= MAX_TRANSFERS && !self.body_slots.contains_key(&id) {
            self.conflict = true;
            return;
        }
        self.body_slots.entry(id).and_modify(|slot| *slot = None).or_insert(Some((source, index)));
    }

    fn precedes(&self, first: Hash64, second: Hash64) -> bool {
        matches!((self.body_slots.get(&first),self.body_slots.get(&second)),
            (Some(Some((a, i))), Some(Some((b, j)))) if a == b && *a != Hash64::default() && *i > 0 && i < j)
    }

    // Discover indexed old bids from incoming sells at the accepting root.
    // A missing or over-budget row never grants a credit.
    pub(super) fn maker_keys(&self, local: &BTreeMap<Hash64, Order>, post: &Book, block: Hash64) -> Option<std::collections::BTreeSet<Hash64>> {
        let mut keys = std::collections::BTreeSet::new();
        if self.sells.is_empty() {
            return None;
        }
        for &id in self.sells.keys() {
            for fill in fills(post.0.get(&id)?, id, Some(block))? {
                if fill.taker == id && !local.contains_key(&fill.maker) {
                    keys.insert(fill.maker);
                }
            }
        }
        (!keys.is_empty() && keys.len().checked_add(local.len())?.checked_add(self.sells.len())? <= MAX_TRANSFERS).then_some(keys)
    }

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

    pub(super) fn orders(&self, local: &BTreeMap<Hash64, Order>) -> Option<BTreeMap<Hash64, Order>> {
        if self.sells.is_empty() || self.sells.len().checked_add(local.len())? > MAX_TRANSFERS {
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
        if self.conflict {
            return None;
        }
        self.match_sales(before, after, p, false)
    }

    // An overlapping writer can be resolved only if every seller is
    // replayed as a payer. The fill and bid checks below are shared with
    // the single-account path, including the bound on mirrored links.
    pub(super) fn shared_credits(&self, before: &AssetRows, after: &AssetRows, p: AssetPoint) -> Option<Credits> {
        if !self.positions.matches_sellers(before.scope.0, &self.sells) {
            return None;
        }
        self.match_sales(before, after, p, true)
    }

    fn match_sales(&self, before: &AssetRows, after: &AssetRows, p: AssetPoint, shared: bool) -> Option<Credits> {
        let mut credits = Credits::default();
        if self != &after.foreign
            || self.body_slots.get(&p.transaction).copied().flatten()
                .is_some_and(|slot| slot != (p.source, p.source_index as usize))
        {
            return None;
        }
        if self.sells.is_empty() {
            return Some(credits);
        }
        let (signer, _, local) = &before.scope;
        let profile = before.profile?;
        let balances = if shared { before.shared.as_ref()? } else { before.balances.as_ref()? };
        if profile.listing.is_none() || local.len().checked_add(self.sells.len())? > MAX_TRANSFERS {
            return None;
        }
        let mut sales = BTreeMap::new();
        let mut priorities = std::collections::BTreeSet::new();
        let mut old_bids = std::collections::BTreeSet::new();
        for (&id, &(seller, order)) in &self.sells {
            // A sale by another observed account also changes its own
            // inventory. That debit cannot be dropped from this replay.
            if local.contains_key(&id) || balances.observes(seller) != shared {
                return None;
            }
            let change = before.book.change(&after.book, Some(profile), seller, order, id, p, &book::Pairs::new())?;
            let row = after.book.0.get(&id)?;
            let links = fills(row, id, Some(p.accepting))?;
            if change.reserved_atoms.is_none() || !priorities.insert(row["priority"].as_u64()?) {
                return None;
            }
            let priority = row["priority"].as_u64()?;
            credits.takers.insert(priority, id);
            if shared {
                let reserved = change.reserved_atoms?;
                let returned = change.prevention.and_then(|x| x.returned_atoms).unwrap_or(0);
                if change.filled?.checked_add(change.held_atoms?)?.checked_add(returned)? != reserved {
                    return None;
                }
                credits.debits.insert(id, Sale { priority, reserved, returned });
            }
            for f in links {
                let buyer = if f.taker == id { f.maker } else { f.taker };
                if !local.contains_key(&buyer) {
                    if f.taker != id {
                        return None;
                    }
                    old_bids.insert(buyer);
                }
                if u64::from(f.tick) < row["tick"].as_u64()?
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
            for f in fills(row, id, Some(p.accepting))? {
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
        for id in old_bids {
            let prior = before.book.0.get(&id)?;
            let post = after.book.0.get(&id)?;
            if !priorities.insert(prior["priority"].as_u64()?) {
                return None;
            }
            let added = resting_fills(prior, post, id, *signer, before.scope.1.model, profile, p.accepting)?;
            for f in added {
                if sales.remove(&(f.trade_sequence, f.trade_index))? != f {
                    return None;
                }
                let due = credits.pending.entry(f.trade_sequence).or_default();
                *due = due.checked_add(u128::from(f.lots).checked_mul(profile.lot_atoms)?)?;
            }
        }
        sales.is_empty().then_some(credits)
    }
}

// The prior is a checked OPEN bid. Its immutable terms and totals must
// exactly match the prefix of the complete post-state execution history.
// Only the accepting suffix at the old bid price can fund new transfers.
fn resting_fills(
    prior: &Value, post: &Value, id: Hash64, signer: Hash64, model: Hash64, profile: Profile, accepting: Hash64,
) -> Option<Vec<Fill>> {
    let last = prior["lastPriority"].as_u64()?;
    let priority = prior["priority"].as_u64()?;
    let tick = prior["tick"].as_u64()?;
    if !matches!(prior["status"].as_str(), Some("resting" | "partial"))
        || !matches!(post["status"].as_str(), Some("partial" | "filled"))
        || prior["orderId"] != json!(id) || prior["owner"] != json!(signer)
        || prior["model"] != json!(model) || prior["buy"] != true || prior["lotAtoms"] != profile.lot_atoms.to_string()
        || priority > last || tick == 0
        || ["orderId","owner","model","buy","lotAtoms","priority","tick","lots","priceImprovementSompi","releasedSompi"]
            .iter().any(|&key| prior[key] != post[key])
    {
        return None;
    }
    let links = fills(post, id, None)?;
    let cut = links.partition_point(|f| f.trade_sequence <= last);
    let (prefix, added) = links.split_at(cut);
    let mut lots = 0u64;
    let mut gross = 0u64;
    for f in prefix {
        if f.block == accepting { return None; }
        lots = lots.checked_add(f.lots)?;
        gross = gross.checked_add(f.cost_sompi)?;
    }
    if added.is_empty() || prior["filledLots"] != lots || prior["grossSompi"] != gross
        || added.iter().any(|f| f.block != accepting || f.maker != id || u64::from(f.tick) != tick)
    {
        return None;
    }
    for row in [prior, post] {
        let left = row["lots"].as_u64()?.checked_sub(row["filledLots"].as_u64()?)?;
        if row["remainingLots"] != left || row["heldSompi"] != left.checked_mul(tick)?.checked_mul(100)? {
            return None;
        }
    }
    Some(added.to_vec())
}
