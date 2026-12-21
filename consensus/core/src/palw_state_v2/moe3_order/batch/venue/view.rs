use super::*;
use serde_json::{Value, json};

impl PalwChainStateV2 {
    /// Selected, provisional market data. The listing quote is an aggregate
    /// only; publishing a view does not add it to the consensus input.
    pub fn listing_status(&self, model: Hash64) -> ResultV<Value> {
        let r = db(self)?;
        let (start, current, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        let policy = p.listing.ok_or_else(bad)?;
        let Some((c, _)) = state(r, model, current.checked_sub(start).ok_or_else(bad)?)? else {
            return Ok(json!({"model":model,"phase":"not-listed","accepting":false}));
        };
        let phase = match c.phase() {
            Phase::Open(_) => "open",
            Phase::Locked(_) => "cancel-locked",
            Phase::Closed(_) => "intake-closed",
            Phase::Continuous => "continuous",
        };
        let mut info = json!({"model":model,"listingBlock":c.listing,"openedMs":c.opened,
            "elapsedMs":c.elapsed(),"phase":phase,"signedPeriod":slot(c).to_string(),
            "lotAtoms":p.lot_atoms.to_string(),"switchMs":c.opened+ROUND_MS*u64::from(ROUNDS),
            "settledRounds":c.settled,"settlement":"provisional","clockAllowsOrders":!matches!(c.phase(),Phase::Closed(_)),
            "clockAllowsCancel":matches!(c.phase(),Phase::Open(_)|Phase::Continuous)});
        if self.bmr1_retirement(model).is_some() {
            info["phase"] = json!("retired");
            info["accepting"] = json!(false);
            info["clockAllowsOrders"] = json!(false);
            return Ok(info);
        }
        if c.settled < ROUNDS {
            let mut who = None;
            let mut book = restored(model, c, p)?;
            for (i, (k, raw)) in entries(r, OPEN).enumerate() {
                if i >= p.max_orders as usize {
                    return Err(bad());
                }
                let row = decode(raw)?;
                if row.0.0 == model {
                    if who.replace(creator(row)).is_some_and(|v| v != creator(row)) {
                        return Err(bad());
                    }
                    // An earlier expiry is still reserved but cannot execute.
                    if row.1.3 >= (u64::from(c.settled) + 1) * ROUND_MS {
                        restore_order(&mut book, c, p, id(k)?, row)?;
                    }
                }
            }
            let creator = who.unwrap_or(Creator::Genesis);
            info["round"] = json!(c.settled);
            info["roundNumber"] = json!(c.settled + 1);
            info["closeMs"] = json!(c.opened + (u64::from(c.settled) + 1) * ROUND_MS);
            info["cutoffElapsedMs"] = json!(c.cutoff);
            info["priceBand"] = json!([policy.low, policy.high]);
            info["referenceTick"] = json!(policy.reference);
            let market = self.read_moe3_market(model)?.ok_or_else(bad)?;
            let (tick, lots) = book.indication(policy, market, creator).map_err(|_| bad())?;
            info["indication"] = json!({"tick":tick,"lots":lots,"priceSompi":tick.map(|k|u64::from(k)*creator.fees(100).net)});
        } else {
            let levels = reservations::continuous_depth(self, model, p.rules())?;
            let bid = levels.last_key_value().and_then(|(&(buy, tick), _)| buy.then_some(tick));
            let ask = levels.first_key_value().and_then(|(&(buy, tick), _)| (!buy).then_some(tick));
            info["bestBid"] = json!(bid);
            info["bestAsk"] = json!(ask);
            info["levels"] =
                json!(levels.iter().map(|(&(buy, tick), &lots)| json!({"buy":buy,"tick":tick,"lots":lots})).collect::<Vec<_>>());
        }
        Ok(info)
    }
}
pub(in crate::palw_state_v2::moe3_order::batch) fn order_view(r: &Route, key: Hash64) -> ResultV<Option<Value>> {
    let Some(((model, owner, buy, tick), (lots, filled, gross, cash, atoms), (burn, leg, rank, end))) =
        read::<History>(r, HISTORY, key)?
    else {
        return Ok(None);
    };
    let (_, _, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
    let status = match end {
        0 if filled == 0 => "resting",
        0 => "partial",
        1 => "filled",
        2 => "cancelled",
        3 => "expired",
        4 => "self-match-prevented",
        _ => return Err(bad()),
    };
    let mut v = json!({"status":status,"model":model,"owner":owner,"buy":buy,"tick":tick,"lots":lots,"filledLots":filled,
        "grossSompi":gross,"releasedSompi":cash,"releasedAtoms":atoms.to_string(),"burnSompi":burn,"creatorSompi":leg,
        "priority":rank,"settlement":"provisional","remainingLots":0});
    if let Some(row) = read::<Pending>(r, OPEN, key)? {
        let item = continuous::resting(r, key, row)?;
        let held = item.held(p.rules()).map_err(|_| bad())?;
        v["remainingLots"] = json!(item.left);
        v["heldSompi"] = json!(held.sompi);
        v["heldAtoms"] = json!(held.atoms.to_string());
        v["expiresMs"] = json!(item.order.expires_ms);
        v["deadlineDaa"] = json!(item.deadline);
    } else if end == 0 {
        return Err(bad());
    }
    // Return a bounded prefix and say when more history is retained.
    let prefix = index(TRADE, key);
    let mut fills = vec![];
    for ((t, k), raw) in r.aux.range((TABLE, prefix.clone())..) {
        if *t != TABLE || !k.starts_with(&prefix) {
            break;
        }
        if fills.len() == p.max_orders as usize {
            v["fillsTruncated"] = json!(true);
            break;
        }
        let (block, taker, no, n, f): (Hash64, Hash64, u64, u32, TradeRow) = borsh::from_slice(raw).map_err(|_| bad())?;
        fills.push((
            (no, n),
            json!({"block":block,"taker":taker,"maker":f.maker,"tick":f.tick,"lots":f.lots,
            "costSompi":f.paid,"sellerNetSompi":f.proceeds,"burnSompi":f.burn,"creatorSompi":f.creator}),
        ));
    }
    fills.sort_by_key(|v| v.0);
    v["fills"] = json!(fills.into_iter().map(|x| x.1).collect::<Vec<_>>());
    Ok(Some(v))
}
