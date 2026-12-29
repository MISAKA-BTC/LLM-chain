//! Same-acceptance order evidence. Every amount comes from the existing
//! checked book transition. Never use the net wallet delta as a fill or
//! treat an obligation locator as proof of payment.
use super::*;
use kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1;

impl AssetRows {
    /// Compare a reconstructed continuous placement with the current
    /// order on the same selected publication. Later maker trades do not
    /// belong to the original operation. Missing legs in a bounded view
    /// are unobserved, never a substitute for an earlier receipt.
    pub fn selected_placement_steps(steps: &Value, row: &Value, accepting: Hash64, transaction: Hash64) -> Option<bool> {
        let block = json!(accepting);
        let id = json!(transaction);
        if steps["accepting"] != block || steps["sourceAction"]["transaction"] != id || row["orderId"] != id {
            return Some(false);
        }
        let Some(events) = steps["events"].as_array() else { return Some(false) };
        let Some(fills) = row["fills"].as_array() else { return Some(false) };
        let Some(hold) = events.first() else { return Some(false) };
        if hold["kind"] != "reserve" || hold["order"] != id
            || ["buy", "lots", "tick", "lotAtoms"].iter().any(|&key| row[key] != hold[key])
        {
            return Some(false);
        }
        let expected = events.iter().filter(|e| e["kind"] == "fill").collect::<Vec<_>>();
        let mut matched = 0;
        let mut next = 0;
        let mut later = false;
        let partial = row["fillsTruncated"] == true;
        for leg in fills {
            if leg["block"] != block {
                if leg["maker"] != id { return Some(false); }
                later = true;
                continue;
            }
            if later { return Some(false); }
            let Some(skip) = expected[next..].iter().position(|event| {
                event["maker"] == leg["maker"] && event["taker"]["transaction"] == leg["taker"]
                    && event["tradeIndex"].as_u64().is_some_and(|i| leg["tradeIndex"] == i.to_string())
                    && ["tradeSequence", "tick", "lots", "costSompi", "sellerNetSompi", "burnSompi", "creatorSompi"]
                        .iter().all(|&k| event[k].is_string() && event[k] == leg[k])
            }) else {
                return Some(false);
            };
            if skip != 0 && !partial { return Some(false); }
            next += skip + 1;
            matched += 1;
        }
        if matched == expected.len() { Some(true) } else if partial { None } else { Some(false) }
    }

    pub(in super::super) fn order_steps(&self, after: &Self, point: AssetPoint, amounts: &Amounts) -> Option<Value> {
        let positions = &self.foreign.positions;
        let plan = positions.verified.as_ref()?;
        let (payer, order, _) = &self.scope;
        let id = point.transaction;
        let target = positions.packets.get(&id)?;
        if positions.unavailable
            || !self.foreign.matches_slots()
            || self.foreign != after.foreign
            || (plan.parent, plan.accepting) != (self.block, point.accepting)
            || (target.payer, target.order, target.source, target.index) != (*payer, *order, point.source, point.source_index)
            || point.before_root == point.after_root
        {
            return None;
        }
        let listing = self.profile?.listing.is_some();
        let slot = |key: Hash64| {
            let packet = positions.packets.get(&key)?;
            let rank = *plan.ranks.get(&packet.source)?;
            Some((!packet.priority_cancel(listing), rank, packet.index))
        };
        let at = slot(id)?;
        let location = |key: Hash64| {
            let packet = positions.packets.get(&key)?;
            let (regular, rank, index) = slot(key)?;
            Some(json!({"transaction":key,"source":packet.source,"sourceIndex":index,"rank":rank,"priorityCancel":!regular}))
        };
        let (kind, nonce, old) = action(order.side)?;
        let mut events = Vec::new();
        if let Some(key) = old {
            let opening = if self.book.0.get(&key)?["status"] == "not-found" {
                let packet = positions.packets.get(&key)?;
                if packet.payer != *payer || slot(key)? >= at || action(packet.order.side)?.1 >= nonce {
                    return None;
                }
                Some(location(key)?)
            } else {
                None
            };
            events.push(json!({"kind":"release","order":key,"openingHere":opening,
                "atoms":amounts.released.map(|n|n.to_string()),"sompi":amounts.refund.map(|n|n.to_string()),
                "refundKey":amounts.refund.map(|_|palw_model_refund_payout_key_v1(&key))}));
        }
        if let Side::Limit { buy, lots, period, tick, .. } | Side::Replace { buy, lots, period, tick, .. } = order.side {
            events.push(json!({"kind":"reserve","order":id,"buy":buy,"lots":lots.to_string(),"period":period.to_string(),
                "tick":tick.to_string(),"lotAtoms":self.profile?.lot_atoms.to_string(),
                "atoms":amounts.reserved_atoms.map(|n|n.to_string()),"sompi":amounts.reserved_sompi.map(|n|n.to_string())}));
            if matches!(period, CONTINUOUS | MARKET_1_CONTINUOUS) {
                let row = after.book.0.get(&id)?;
                let links = cross::fills(row, id, Some(point.accepting))?;
                let details = row["tradeLinks"].as_array()?;
                let mut last = at;
                let mut taken = 0u64;
                let mut made = 0u64;
                let mut net = 0u64;
                let mut improvement = 0u64;
                for (fill, raw) in links.iter().zip(details) {
                    let current = slot(fill.taker)?;
                    let incoming = fill.taker == id;
                    // The incoming order can match an earlier block's resting
                    // order. When both were placed here, we have both signed
                    // packets and must also check their relative execution.
                    let peer_id = if incoming { fill.maker } else { fill.taker };
                    if let Some(peer) = positions.packets.get(&peer_id) {
                        let Side::Limit { period: peer_period, buy: peer_buy, tick: price, lots: capacity, .. } = peer.order.side
                        else {
                            return None;
                        };
                        if peer.payer == *payer
                            || peer.order.model != order.model
                            || peer.order.genesis != order.genesis
                            || peer_period != period
                            || peer_buy == buy
                            || peer.order.bond.is_some()
                            || point.daa > peer.order.deadline
                            || capacity < fill.lots
                            || (incoming && (slot(peer_id)? >= at || price != fill.tick))
                            || (peer_buy && price < fill.tick)
                            || (!peer_buy && price > fill.tick)
                        {
                            return None;
                        }
                    } else if !incoming {
                        return None;
                    }
                    if incoming {
                        if current != at || last != at || (buy && tick < fill.tick) || (!buy && tick > fill.tick) {
                            return None;
                        }
                        taken = taken.checked_add(fill.lots)?;
                    } else {
                        if current <= last {
                            return None;
                        }
                        last = current;
                        made = made.checked_add(fill.lots)?;
                    }
                    let delta = if buy && incoming {
                        let Side::Limit { tick, .. } = order.side else { return None };
                        u64::from(tick.checked_sub(fill.tick)?).checked_mul(100)?.checked_mul(fill.lots)?
                    } else {
                        0
                    };
                    improvement = improvement.checked_add(delta)?;
                    let seller = if buy { if incoming { fill.maker } else { fill.taker } } else { id };
                    let proceeds = raw["sellerNetSompi"].as_u64()?;
                    let burn = raw["burnSompi"].as_u64()?;
                    let creator = raw["creatorSompi"].as_u64()?;
                    if proceeds.checked_add(burn)?.checked_add(creator)? != fill.cost_sompi {
                        return None;
                    }
                    net = net.checked_add(proceeds)?;
                    events.push(json!({"kind":"fill","maker":fill.maker,"taker":location(fill.taker)?,
                        "tradeSequence":fill.trade_sequence.to_string(),"tradeIndex":fill.trade_index,
                        "tick":fill.tick.to_string(),"lots":fill.lots.to_string(),"costSompi":fill.cost_sompi.to_string(),
                        "burnSompi":burn.to_string(),"creatorSompi":creator.to_string(),"sellerNetSompi":proceeds.to_string(),
                        "sellerOrder":seller,"priceImprovementSompi":delta.to_string()}));
                }
                let split = &row["executionSplit"];
                let posted = split["postedLots"].as_u64()?;
                let withheld = split["selfPreventedLots"].as_u64()?;
                if split["takerLots"] != taken
                    || split["makerLots"] != made
                    || taken.checked_add(posted)?.checked_add(withheld)? != lots
                    || posted.checked_sub(made)? != row["remainingLots"].as_u64()?
                    || amounts.filled != Some(u128::from(taken.checked_add(made)?).checked_mul(self.profile?.lot_atoms)?)
                    || (buy && (amounts.improvement != Some(improvement) || split["priceImprovementSompi"] != improvement))
                    || (!buy && row["sellerNetSompi"] != net)
                    || (withheld != 0) != amounts.prevention.is_some()
                {
                    return None;
                }
                if let Some(release) = amounts.prevention {
                    events.push(json!({"kind":"selfPrevention","order":id,"release":release.document()}));
                }
            }
            if let Some(close) = &amounts.auction_close {
                let packet = positions.packets.get(&close.transaction)?;
                if slot(close.transaction)? <= at || packet.payer != *payer || action(packet.order.side)?.2 != Some(id) {
                    return None;
                }
                // Reference the operation. Only its own receipt records the refund.
                events.push(json!({"kind":"closedBy","order":id,"closing":location(close.transaction)?}));
            }
        }
        Some(json!({"version":1,"kind":kind,"sourceAction":location(id)?,"signedHash":point.signed_hash,
            "parent":self.block,"accepting":point.accepting,"committedBy":point.committed_by,
            "beforeRoot":point.before_root,"afterRoot":point.after_root,"daa":point.daa.to_string(),
            "model":order.model,"signer":payer,"nonce":nonce.to_string(),"events":events,"settlement":"provisional"}))
    }
}
