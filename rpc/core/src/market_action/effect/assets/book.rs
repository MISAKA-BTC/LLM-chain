//! Only indexed rows from the two authenticated states. An auction CANCEL
//! stores no amount, but its exact OPEN predecessor still binds the release.
use super::*;
use kaspa_consensus_core::{
    palw_model_market_v1::moe3::auction::{Assets, Limit, Side as Direction},
    palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, MARKET_1_CONTINUOUS, internal_period, period_v7},
};

#[derive(Default)]
pub(super) struct Book(pub(super) BTreeMap<Hash64, Value>);

pub(super) type Pairs = BTreeMap<Hash64, AuctionPair>;

pub(super) struct AuctionPair {
    closing: Hash64,
    closing_nonce: u64,
    buy: bool,
    held: Assets,
}

// A listing order can be opened and cancelled between adjacent roots.
// The native CANCEL row exists only after removing this precise live ID.
// Its key commits the opening packet, its value commits the closing packet.
// Neither the nonce gap nor a matching account delta can supply either ID.
pub(super) fn auction_pairs(before: &AssetRows, after: &AssetRows, point: AssetPoint) -> Pairs {
    let (payer, _, candidates) = &before.scope;
    pairs_for(before, after, point, *payer, candidates, before.action.next..after.action.next)
}

pub(super) fn pairs_for(
    before: &AssetRows,
    after: &AssetRows,
    point: AssetPoint,
    payer: Hash64,
    candidates: &BTreeMap<Hash64, Order>,
    interval: std::ops::Range<u64>,
) -> Pairs {
    paired_orders(before, after, point, payer, candidates, interval, true)
}

// Only for resolving serial candidates. A checked CANCEL record binds
// both transaction IDs, even if the accepted list includes other packets
// at either nonce. Asset reporting still goes through pairs_for after
// the full nonce sequence has independently passed.
pub(super) fn indexed_pairs(
    before: &AssetRows,
    after: &AssetRows,
    point: AssetPoint,
    payer: Hash64,
    candidates: &BTreeMap<Hash64, Order>,
    interval: std::ops::Range<u64>,
) -> Pairs {
    paired_orders(before, after, point, payer, candidates, interval, false)
}

fn paired_orders(
    before: &AssetRows,
    after: &AssetRows,
    point: AssetPoint,
    payer: Hash64,
    candidates: &BTreeMap<Hash64, Order>,
    interval: std::ops::Range<u64>,
    require_unique: bool,
) -> Pairs {
    use kaspa_consensus_core::palw_model_market_v1::moe3::auction::listing::ROUNDS;
    use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::ROUND_BASE;
    let mut pairs = Pairs::new();
    let Some(profile) = before.profile else { return pairs };
    let Some(policy) = profile.listing else { return pairs };
    let eligible = |nonce| {
        interval.contains(&nonce)
            && (!require_unique
                || candidates.values().filter(|order| action(order.side).is_some_and(|(_, n, _)| n == nonce)).count() == 1)
    };
    for (&closing, close) in candidates {
        let (Side::Cancel { target, period, nonce: closing_nonce } | Side::Replace { target, period, nonce: closing_nonce, .. }) =
            close.side
        else {
            continue;
        };
        let Some(open) = candidates.get(&target) else { continue };
        let (Side::Limit { buy, lots, tick, period: start, nonce, .. }
        | Side::Replace { buy, lots, tick, period: start, nonce, .. }) = open.side
        else {
            continue;
        };
        if target == Hash64::default()
            || closing == Hash64::default()
            || target == closing
            || period != start
            || !internal_period(period_v7(period), period).is_some_and(|v| (ROUND_BASE..ROUND_BASE + u64::from(ROUNDS)).contains(&v))
            || (!period_v7(period) && !(policy.low..=policy.high).contains(&tick))
            || open.model != close.model
            || nonce >= closing_nonce
            || !eligible(nonce)
            || !eligible(closing_nonce)
            || open.bond.is_some()
            || close.bond.is_some()
            || point.daa > open.deadline.min(close.deadline)
            || point.daa < profile.activation_daa
            || matches!(close.side, Side::Replace { buy: next,.. } if buy != next)
            || !before.book.0.get(&target).is_some_and(|row| row["status"] == "not-found")
        {
            continue;
        }
        let Some(row) = after.book.0.get(&target) else { continue };
        if row["status"] != "cancelled"
            || (period_v7(period) && row["checkedPlacement"] != json!([period, tick]))
            || row["block"] != json!(point.accepting)
            || row["orderId"] != json!(target)
            || row["cancelBlock"] != json!(point.accepting)
            || row["cancelTransaction"] != json!(closing)
            || row["heldSompi"] != 0
            || row["heldAtoms"] != "0"
            || row["remainingLots"] != 0
            || row.get("releasedAtoms") != Some(&Value::Null)
            || row.get("releasedSompi") != Some(&Value::Null)
        {
            continue;
        }
        let Ok(held) = limit(payer, buy, lots, tick).reservation(profile.rules()) else { continue };
        if buy && open.side.deposit().map(|v| v.0) != Some(held.sompi) {
            continue;
        }
        pairs.insert(target, AuctionPair { closing, closing_nonce, buy, held });
    }
    pairs
}

impl Book {
    pub(super) fn read(
        state: &PalwChainStateV2,
        profile: Option<Profile>,
        candidates: &BTreeMap<Hash64, Order>,
        keep_links: bool,
        target: Order,
    ) -> Self {
        let Some(profile) = profile else { return Self::default() };
        // Only retain bounded checked links for the requested continuous
        // packet. No additional state reads or peer-directed key scans.
        let mut target_budget = MAX_TRANSFERS;
        Self::read_indexed(candidates, keep_links, |key| {
            let mut row = state.checked_auction_order(profile, key).ok()?;
            if !keep_links && candidates.get(&key) == Some(&target)
                && matches!(target.side, Side::Limit { period: CONTINUOUS | MARKET_1_CONTINUOUS, .. })
            {
                retain_links(&mut row, &mut target_budget);
            }
            // Same-edge placements no longer have an OPEN row. Reopen
            // their own historical band in the selected post-state.
            if row["status"] == "cancelled"
                && row.get("priority").is_none()
                && let Some(order) = candidates.get(&key)
                && let Side::Limit { tick, period, .. } | Side::Replace { tick, period, .. } = order.side
                && (period_v7(period) || state.t13_listing_enabled())
            {
                let policy = state.selected_auction_band(profile, order.model, period).ok()?;
                if !(policy.low..=policy.high).contains(&tick) {
                    return None;
                }
                row["checkedPlacement"] = json!([period, tick]);
            }
            Some(row)
        })
    }

    pub(super) fn read_indexed(
        candidates: &BTreeMap<Hash64, Order>,
        keep_links: bool,
        mut read: impl FnMut(Hash64) -> Option<Value>,
    ) -> Self {
        use std::collections::BTreeSet;
        let mut rows = Self::default();
        let mut link_budget = if keep_links { 2 * MAX_TRANSFERS } else { 0 };
        // A stale cancellation may sort before the placement it names.
        // Classify keys before compacting fills, so neither that packet
        // nor a replacement can hide the original maker/taker evidence.
        let mut cancellations = BTreeSet::new();
        let mut placements = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for (&id, order) in candidates {
            if matches!(order.side, Side::Limit { .. } | Side::Replace { .. }) {
                placements.insert(id);
            }
            if let Side::Cancel { target, period: CONTINUOUS | MARKET_1_CONTINUOUS, .. } = order.side {
                cancellations.insert(target);
            }
            if let Side::Cancel { target, .. } | Side::Replace { target, .. } = order.side {
                targets.insert(target);
            }
        }
        // A continuous cancellation must bind the full history before
        // compacting a placement or a resting maker shared with another leg.
        let mut read = |id| {
            let mut row = read(id)?;
            if cancellations.contains(&id) && row.get("priority").is_some() && !bind_cancel_history(&mut row) {
                return None;
            }
            Some(row)
        };
        let mut makers = BTreeSet::new();
        for &id in &placements {
            let Some(mut row) = read(id) else { continue };
            if keep_links {
                retain_links(&mut row, &mut link_budget);
                // An older bid may itself be the target of a skipped
                // cancellation. Only a current sale can identify its maker.
                if row["buy"] == false {
                    for leg in row["tradeLinks"].as_array().into_iter().flatten() {
                        if leg["taker"] == json!(id)
                            && let Ok(key) = serde_json::from_value::<Hash64>(leg["maker"].clone())
                            && !placements.contains(&key)
                            && makers.len() < MAX_TRANSFERS
                        {
                            makers.insert(key);
                        }
                    }
                }
            }
            compact_fills(&mut row, id);
            rows.0.insert(id, row);
        }
        for &id in targets.union(&makers) {
            if placements.contains(&id) || (link_budget == 0 && !targets.contains(&id)) {
                continue;
            }
            if let Some(mut row) = read(id) {
                if makers.contains(&id) && link_budget > 0 {
                    retain_links(&mut row, &mut link_budget);
                }
                compact_fills(&mut row, id);
                rows.0.insert(id, row);
            }
        }
        rows
    }

    pub(super) fn taker_only(&self, id: Hash64, block: Hash64) -> bool {
        self.0.get(&id).is_some_and(|row| row["takerOnlyBlock"] == json!(block))
    }

    // A successful cancellation always consumes OPEN and records the
    // closing transaction under the original order ID. A replacement
    // performs that same change atomically with its new reservation.
    pub(super) fn excludes_close(
        &self, after: &Self, profile: Option<Profile>, payer: Hash64,
        (id, order): (Hash64, Order), point: AssetPoint, closers: &BTreeMap<Hash64, Hash64>,
    ) -> bool {
        let Some(profile) = profile else { return false };
        let (target, period) = match order.side {
            Side::Cancel { target, period, .. } => (target, period),
            // Funded bids retain the separate full-refund evidence rule.
            Side::Replace { target, period, buy:false, .. }
                if profile.listing.is_some() && !matches!(period, CONTINUOUS | MARKET_1_CONTINUOUS)
                    && [self, after].iter().all(|b| b.0.get(&id).is_some_and(|r| r["status"] == "not-found")) =>
            {
                (target, period)
            }
            _ => return false,
        };
        if order.bond.is_some() || target == id || target == Hash64::default() {
            return false;
        }
        let (Some(old), Some(new)) = (self.0.get(&target), after.0.get(&target)) else { return false };
        // These IDs are mandatory in the same payer's ordered trace, not
        // just references in a CANCEL row. change() already checked both
        // ends, including any opening packet on the same edge.
        if let Some(closing) = closers.get(&target) {
            return *closing != id && new["cancelTransaction"] == json!(closing);
        }
        if old != new || old["orderId"] != json!(target) {
            return false;
        }
        if old["status"] == "cancelled" {
            // An unchanged older CANCEL consumes this globally unique key.
            // The listing form has no owner or amount: use neither here.
            let Ok(block) = serde_json::from_value::<Hash64>(old["cancelBlock"].clone()) else { return false };
            let Ok(tx) = serde_json::from_value::<Hash64>(old["cancelTransaction"].clone()) else { return false };
            return ![Hash64::default(), point.accepting, point.committed_by].contains(&block)
                && ![Hash64::default(), id, target].contains(&tx)
                && old["remainingLots"] == 0 && old["heldSompi"] == 0 && old["heldAtoms"] == "0"
                && if matches!(period, CONTINUOUS | MARKET_1_CONTINUOUS) {
                    old["priority"].as_u64().is_some() && old["owner"] == json!(payer) && old["model"] == json!(order.model)
                } else {
                    old.get("priority").is_none() && old["block"] == json!(block)
                        && old.get("releasedSompi") == Some(&Value::Null) && old.get("releasedAtoms") == Some(&Value::Null)
                };
        }
        // No inference from an absent key. Require the same positive hold
        // under the same owner, model and period at both adjacent roots.
        old["cancelTransaction"].is_null() && old["cancelBlock"].is_null()
            && holding(old, profile, target, order.model, payer, period).is_some_and(|held| held != Assets::default())
    }

    pub(super) fn change(
        &self,
        after: &Self,
        profile: Option<Profile>,
        payer: Hash64,
        o: Order,
        id: Hash64,
        p: AssetPoint,
        pairs: &Pairs,
    ) -> Option<Amounts> {
        let book = profile?;
        if o.bond.is_some() || p.daa > o.deadline || p.daa < book.activation_daa {
            return None;
        }
        let mut a = Amounts::default();
        if let Side::Cancel { target, period, .. } | Side::Replace { target, period, .. } = o.side {
            if target == id {
                return None;
            }
            let old = self.0.get(&target)?;
            let cancelled = after.0.get(&target)?;
            let (held, buy) = if let Some(pair) = pairs.get(&target).filter(|pair| pair.closing == id) {
                (pair.held, pair.buy)
            } else {
                (holding(old, book, target, o.model, payer, period)?, old["buy"].as_bool()?)
            };
            if held == Assets::default()
                || cancelled["orderId"] != json!(target)
                || cancelled["status"] != "cancelled"
                || cancelled["cancelBlock"] != json!(p.accepting)
                || cancelled["cancelTransaction"] != json!(id)
                || cancelled["heldSompi"] != 0
                || cancelled["heldAtoms"] != "0"
                || cancelled["remainingLots"] != 0
                || matches!(o.side, Side::Replace { buy: new, .. } if new != buy || book.listing.is_none() || matches!(period,CONTINUOUS|MARKET_1_CONTINUOUS))
            {
                return None;
            }
            if matches!(period, CONTINUOUS | MARKET_1_CONTINUOUS) {
                // Continuous cancellations run before new limits. The legacy
                // cumulative cash includes earlier price improvements.
                if [
                    "model",
                    "owner",
                    "buy",
                    "tick",
                    "lots",
                    "lotAtoms",
                    "filledLots",
                    "unfilledLots",
                    "priority",
                    "priceImprovementSompi",
                    "grossSompi",
                    "cancelHistory",
                    "executionSplit",
                    "burnSompi",
                    "creatorSompi",
                    "sellerNetSompi",
                ]
                .iter()
                .any(|&k| old[k] != cancelled[k])
                    || cancelled["releasedSompi"].as_u64()? != old["releasedSompi"].as_u64()?.checked_add(held.sompi)?
                    || cancelled["releasedAtoms"] != held.atoms.to_string()
                {
                    return None;
                }
            } else if !cancelled["releasedSompi"].is_null() || !cancelled["releasedAtoms"].is_null() {
                return None;
            }
            if buy {
                a.refund = Some(held.sompi);
            } else {
                a.released = Some(held.atoms);
            }
        }
        if let Side::Limit { period, buy, lots, tick, max_fee, expires_ms, .. }
        | Side::Replace { period, buy, lots, tick, max_fee, expires_ms, .. } = o.side
        {
            if self.0.get(&id)?["status"] != "not-found" {
                return None;
            }
            let new = after.0.get(&id)?;
            if let Some(pair) = pairs.get(&id) {
                // Only the closing action reports a refund. This action
                // reports its original reservation and zero remaining hold.
                a.filled = Some(0);
                a.auction_close = Some(AuctionClose {
                    transaction: pair.closing,
                    nonce: pair.closing_nonce,
                    period,
                    lot_atoms: book.lot_atoms,
                    lots,
                    tick,
                });
                if buy {
                    a.reserved_sompi = Some(pair.held.sompi);
                    a.held_sompi = Some(0);
                    a.improvement = Some(0);
                } else {
                    a.reserved_atoms = Some(pair.held.atoms);
                    a.held_atoms = Some(0);
                }
                return Some(a);
            }
            if new["status"] == "self-match-prevented" {
                return prevention(new, book, o, payer, id, p);
            }
            let held = holding(new, book, id, o.model, payer, period)?;
            if new["lots"] != lots
                || new["tick"] != tick
                || new["buy"] != buy
                || (new["status"] != "filled"
                    && (new["expiresMs"] != expires_ms || new["deadlineDaa"] != o.deadline || new["maxFeeSompi"] != max_fee))
            {
                return None;
            }
            let reserved = limit(payer, buy, lots, tick).reservation(book.rules()).ok()?;
            a.filled = Some(u128::from(new["filledLots"].as_u64()?).checked_mul(book.lot_atoms)?);
            if buy {
                if o.side.deposit()?.0 != reserved.sompi {
                    return None;
                }
                a.reserved_sompi = Some(reserved.sompi);
                a.held_sompi = Some(held.sompi);
                a.improvement = Some(new["releasedSompi"].as_u64()?);
            } else {
                a.reserved_atoms = Some(reserved.atoms);
                a.held_atoms = Some(held.atoms);
            }
        }
        Some(a)
    }
}

// Continuous self-match prevention terminates the incoming limit only.
// The checked history has no pending row or deadline after termination.
// Its cumulative cash already includes the filled lots' price improvement.
fn prevention(row: &Value, book: Profile, order: Order, payer: Hash64, id: Hash64, point: AssetPoint) -> Option<Amounts> {
    let Side::Limit { buy, period: CONTINUOUS | MARKET_1_CONTINUOUS, tick, lots, .. } = order.side else { return None };
    let filled = row["filledLots"].as_u64()?;
    let unfilled = lots.checked_sub(filled)?;
    if book.listing.is_none()
        || unfilled == 0
        || row["orderId"] != json!(id)
        || row["owner"] != json!(payer)
        || row["model"] != json!(order.model)
        || row["tick"] != tick
        || row["lots"] != lots
        || row["buy"] != buy
        || row["lotAtoms"] != book.lot_atoms.to_string()
        || row["unfilledLots"] != unfilled
        || row["remainingLots"] != 0
        || row["heldSompi"] != 0
        || row["heldAtoms"] != "0"
        || row["priority"].as_u64().is_none()
        || row["fillsTruncated"] == true
        || !row["cancelBlock"].is_null()
        || !row["cancelTransaction"].is_null()
        || !row["expiresMs"].is_null()
        || !row["deadlineDaa"].is_null()
        || !row["maxFeeSompi"].is_null()
        || (filled > 0 && row["takerOnlyBlock"] != json!(point.accepting))
        || (filled == 0 && !row["takerOnlyBlock"].is_null())
    {
        return None;
    }
    let full = limit(payer, buy, lots, tick).reservation(book.rules()).ok()?;
    let rest = limit(payer, buy, unfilled, tick).reservation(book.rules()).ok()?;
    let gross = row["grossSompi"].as_u64()?;
    let improvement = row["priceImprovementSompi"].as_u64()?;
    let cash = row["releasedSompi"].as_u64()?;
    if (filled == 0) != (gross == 0)
        || row["releasedAtoms"] != rest.atoms.to_string()
        || rest.sompi.checked_add(improvement)? != cash
        || (buy && (order.side.deposit()?.0 != full.sompi || cash.checked_add(gross)? != full.sompi))
        || (!buy && (cash != 0 || improvement != 0))
    {
        return None;
    }
    Some(Amounts {
        reserved_atoms: (!buy).then_some(full.atoms),
        reserved_sompi: buy.then_some(full.sompi),
        held_atoms: (!buy).then_some(0),
        held_sompi: buy.then_some(0),
        filled: Some(u128::from(filled).checked_mul(book.lot_atoms)?),
        improvement: buy.then_some(improvement),
        prevention: Some(Prevention {
            lot_atoms: book.lot_atoms,
            lots,
            tick,
            unfilled,
            returned_atoms: (!buy).then_some(rest.atoms),
            returned_sompi: buy.then_some(rest.sompi),
            buyer_cost: buy.then_some(gross),
        }),
        ..Amounts::default()
    })
}

// A continuous cancel runs before new trades and cannot change past fills.
// Bind their exact checked order before compacting the rows. This digest is
// local to the two reads and never enters consensus or the public response.
fn bind_cancel_history(row: &mut Value) -> bool {
    if row["fillsTruncated"] == true {
        return false;
    }
    let Some(fills) = row["fills"].as_array() else { return false };
    let Ok(bytes) = serde_json::to_vec(fills) else { return false };
    row["cancelHistory"] = json!(kaspa_hashes::blake2b_512_keyed(b"MISAKA/rpc/continuous-cancel/v1", &bytes));
    true
}

pub(super) fn retain_links(row: &mut Value, budget: &mut usize) {
    if row["fillsTruncated"] == true {
        return;
    }
    let Some(links) = row["fills"].as_array() else { return };
    if links.len() <= MAX_TRANSFERS && links.len() <= *budget {
        *budget -= links.len();
        row["tradeLinks"] = Value::Array(links.clone());
    }
}

// A taker receives its complete purchase during placement only if every
// fill was its own action in this accepting block. The indexed reader
// already checked the mirrored rows, distinct sequence keys and totals.
pub(super) fn compact_fills(row: &mut Value, key: Hash64) {
    let Some(object) = row.as_object_mut() else { return };
    let Some(Value::Array(fills)) = object.remove("fills") else { return };
    if let Some(first) = fills.first()
        && object.get("fillsTruncated") != Some(&Value::Bool(true))
        && fills.iter().all(|f| f["taker"] == json!(key) && f["block"] == first["block"])
    {
        object.insert("takerOnlyBlock".into(), first["block"].clone());
    }
}

// Reservation depends only on side, lots, tick and the pinned book rules.
fn limit(owner: Hash64, buy: bool, lots: u64, tick: u32) -> Limit {
    Limit { owner, side: if buy { Direction::Buy } else { Direction::Sell }, lots, tick, expires_ms: 0, max_fee: 0 }
}

fn holding(row: &Value, book: Profile, id: Hash64, model: Hash64, payer: Hash64, period: u64) -> Option<Assets> {
    if row["orderId"] != json!(id)
        || row["model"] != json!(model)
        || row["owner"] != json!(payer)
        || row["lotAtoms"] != book.lot_atoms.to_string()
        || row["fillsTruncated"] == true
        || row["releasedAtoms"] != "0"
    {
        return None;
    }
    let tick = u32::try_from(row["tick"].as_u64()?).ok()?;
    let buy = row["buy"].as_bool()?;
    let lots = row["lots"].as_u64()?;
    let left = row["remainingLots"].as_u64()?;
    let filled = row["filledLots"].as_u64()?;
    let cash = row["releasedSompi"].as_u64()?;
    if left.checked_add(filled)? != lots || row["unfilledLots"] != left {
        return None;
    }
    let full = limit(payer, buy, lots, tick).reservation(book.rules()).ok()?;
    let held = if left == 0 { Assets::default() } else { limit(payer, buy, left, tick).reservation(book.rules()).ok()? };
    if row["heldAtoms"] != held.atoms.to_string() || row["heldSompi"] != held.sompi {
        return None;
    }
    if matches!(period, CONTINUOUS | MARKET_1_CONTINUOUS) {
        let status = if left == 0 {
            "filled"
        } else if filled > 0 {
            "partial"
        } else {
            "resting"
        };
        if book.listing.is_none()
            || row["status"] != status
            || row["priority"].as_u64().is_none()
            || row["priceImprovementSompi"] != cash
            || (!buy && cash != 0)
            || (buy && held.sompi.checked_add(cash)?.checked_add(row["grossSompi"].as_u64()?)? != full.sompi)
        {
            return None;
        }
    } else if row["status"] != "open" || row["period"] != period || filled != 0 || cash != 0 {
        return None;
    }
    Some(held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::Policy;

    #[test]
    fn partial_sell_cancel_releases_only_the_same_resting_history() {
        let h = Hash64::from_u64_word;
        let profile = Profile {
            activation_daa: 10,
            max_step_ms: 1000,
            lot_atoms: 3,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            mdc: None,
            listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        };
        let point = AssetPoint {
            transaction: h(7),
            signed_hash: h(8),
            source: h(9),
            source_index: 4,
            accepting: h(10),
            committed_by: h(11),
            before_root: h(12),
            after_root: h(13),
            daa: 20,
        };
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            deadline: 20,
            side: Side::Cancel { period: CONTINUOUS, target: h(20), nonce: 6 },
        };
        let live = json!({"orderId":h(20),"owner":h(3),"model":h(2),"buy":false,"tick":100,"lots":5,"lotAtoms":"3",
            "filledLots":2,"unfilledLots":3,"remainingLots":3,"heldAtoms":"9","heldSompi":0,"releasedSompi":0,
            "releasedAtoms":"0","priority":4,"priceImprovementSompi":0,"grossSompi":19000,"status":"partial",
            "fills":[{"maker":h(20),"taker":h(30),"block":h(40),"lots":2}]});
        let candidates = BTreeMap::from([(point.transaction, order)]);
        let read = |row: Value| {
            Book::read_indexed(&candidates, true, |id| {
                assert_eq!(id, h(20));
                Some(row.clone())
            })
        };
        let before = read(live.clone());
        let mut closed = live;
        closed.as_object_mut().unwrap().extend(
            json!({"status":"cancelled","cancelBlock":h(10),
            "cancelTransaction":h(7),"remainingLots":0,"heldAtoms":"0","releasedAtoms":"9"})
            .as_object()
            .unwrap()
            .clone(),
        );
        let change = |row| before.change(&read(row), Some(profile), h(3), order, h(7), point, &Pairs::new());
        assert_eq!(change(closed.clone()).unwrap().released, Some(9));
        for (field, value) in
            [("releasedAtoms", json!("15")), ("status", json!("self-match-prevented")), ("fillsTruncated", json!(true))]
        {
            let mut wrong = closed.clone();
            wrong[field] = value;
            assert!(change(wrong).is_none());
        }
        closed["fills"][0]["taker"] = json!(h(31));
        assert!(change(closed).is_none());
    }
}
