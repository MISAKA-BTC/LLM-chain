use super::*;
use serde_json::{Value, json};

/// Read-only aggregate for one checked paid-devnet tip. A wallet can use
/// this to refuse stale orders, never as a substitute for the committed
/// parent, its balances, or the normal authorization checks.
pub const LISTING_VIEW: &str = "moe3-listing-v1";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectedListing {
    pub selected: Hash64,
    pub daa: u64,
    pub root: Hash64,
    pub params_id: kaspa_hashes::Hash,
    pub market: Value,
}

fn phase_name(c: Listing) -> &'static str {
    match c.phase() {
        Phase::Open(_) => "open",
        Phase::Locked(_) => "cancel-locked",
        Phase::Closed(_) => "intake-closed",
        Phase::Continuous => "continuous",
    }
}

impl PalwChainStateV2 {
    pub fn selected_listing(&self, params: &crate::config::params::Params, model: Hash64) -> ResultV<SelectedListing> {
        let point = self.last_point().ok_or_else(bad)?;
        let (_, _, p): Clock = db(self)?.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if !params.is_paid_devnet()
            || params.palw_batch_auction != Some(p)
            || !p.valid()
            || p.listing.is_none()
            || point.daa_score < p.activation_daa
        {
            return Err(bad());
        }
        Ok(SelectedListing {
            selected: point.block,
            daa: point.daa_score,
            root: self.state_root(),
            params_id: params.consensus_params_id(),
            market: self.listing_status(model)?,
        })
    }

    /// Reproduce the next clock from the authenticated parent before the
    /// signer opens a fee input. The selected tip may already have closed
    /// cancellations, crossed the intake cutoff or settled the last round.
    pub fn listing_clock_allows(&self, profile: Profile, order: Order, daa: u64, latest: &Value) -> ResultV<bool> {
        let r = db(self)?;
        let (start, now, saved): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if saved != profile || profile.listing.is_none() || !profile.valid() {
            return Err(bad());
        }
        let Some((old, _)) = state(r, order.model, now.checked_sub(start).ok_or_else(bad)?)? else { return Ok(false) };
        let (period, cancel, expiry) = match order.side {
            Side::Limit { period, expires_ms, .. } => (period, false, Some(expires_ms)),
            Side::Replace { period, expires_ms, .. } if period != CONTINUOUS => (period, true, Some(expires_ms)),
            Side::Cancel { period, .. } => (period, true, None),
            _ => return Ok(false),
        };
        let elapsed = latest["elapsedMs"].as_u64().ok_or_else(bad)?;
        let observed = old.opened.checked_add(elapsed).ok_or_else(bad)?;
        if observed < old.observed || observed - old.observed > profile.max_step_ms {
            return Ok(false);
        }
        // A listing reservation remains cancellable until the lock, even
        // if it can no longer execute. Continuous expiry releases it first.
        let target = match order.side {
            Side::Replace { target, .. } | Side::Cancel { target, period: CONTINUOUS, .. } => Some(target),
            _ => None,
        };
        if let Some(id) = target {
            let Some(raw) = r.aux.get(&(TABLE, index(OPEN, id))) else { return Ok(false) };
            let row = decode(raw)?;
            if row.0.0 != order.model || row.0.2 != period || row.1.3 < elapsed || row.2.0 < daa {
                return Ok(false);
            }
        }
        let next = old.advance(observed, |_| None).map_err(|_| bad())?;
        let can_cancel = matches!(next.phase(), Phase::Open(_) | Phase::Continuous);
        Ok(slot(old) == period
            && slot(next) == period
            && latest["burnOnly"].as_bool() == Some(burn_only_book(r))
            && latest["model"] == json!(old.model)
            && latest["listingBlock"] == json!(old.listing)
            && latest["openedMs"].as_u64() == Some(old.opened)
            && latest["switchMs"].as_u64() == Some(old.opened + ROUND_MS * u64::from(ROUNDS))
            && latest["lotAtoms"] == json!(profile.lot_atoms.to_string())
            && latest["settlement"] == "provisional"
            && latest["settledRounds"].as_u64() == Some(u64::from(next.settled))
            && latest["signedPeriod"] == json!(period.to_string())
            && latest["phase"] == phase_name(next)
            && latest["clockAllowsCancel"].as_bool() == Some(can_cancel)
            && latest["clockAllowsOrders"].as_bool() == Some(true)
            && !matches!(next.phase(), Phase::Closed(_))
            && (!cancel || can_cancel)
            && expiry.is_none_or(|e| e >= elapsed))
    }

    /// Selected, provisional market data. The listing quote is an aggregate
    /// only; publishing a view does not add it to the consensus input.
    pub fn listing_status(&self, model: Hash64) -> ResultV<Value> {
        let r = db(self)?;
        let (start, current, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        let policy = p.listing.ok_or_else(bad)?;
        let Some((c, _)) = state(r, model, current.checked_sub(start).ok_or_else(bad)?)? else {
            return Ok(json!({"model":model,"phase":"not-listed","accepting":false}));
        };
        let phase = phase_name(c);
        let mut info = json!({"model":model,"listingBlock":c.listing,"openedMs":c.opened,
            "elapsedMs":c.elapsed(),"phase":phase,"signedPeriod":slot(c).to_string(),"burnOnly":burn_only_book(r),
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
    let status = order_status(end, filled)?;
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

fn order_status(end: u8, filled: u64) -> ResultV<&'static str> {
    Ok(match end {
        0 if filled == 0 => "resting",
        0 => "partial",
        1 => "filled",
        2 => "cancelled",
        3 => "expired",
        4 => "self-match-prevented",
        _ => return Err(bad()),
    })
}

impl PalwChainStateV2 {
    /// A fixed number of indexed reads. The caller pins the post-state and
    /// checks paid Devnet activation. Never fall through to auction OPEN/CANCEL.
    pub fn continuous_order_snapshot(&self, expected: Profile, order: Hash64, rate_elapsed_ms: u64) -> ResultV<Option<Value>> {
        let r = db(self)?;
        let (start, now, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if p != expected || !p.valid() || p.listing.is_none() || order == Hash64::default() {
            return Err(bad());
        }
        let elapsed = now.checked_sub(start).ok_or_else(bad)?;
        let lag = rate_elapsed_ms.checked_sub(now).ok_or_else(bad)?;
        let Some(history) = read::<History>(r, HISTORY, order)? else {
            return Ok(None);
        };
        audit::history_terms(r, p, order, history)?;
        let ((model, owner, buy, tick), (lots, filled, gross, cash, atoms), (burn, creator, _, end)) = history;
        let (remaining, held_cash, held_atoms, expires, deadline) = if end == 0 {
            let row = read::<Pending>(r, OPEN, order)?.ok_or_else(bad)?;
            let item = continuous::resting(r, order, row)?;
            let held = item.held(p.rules()).map_err(|_| bad())?;
            (item.left, held.sompi, held.atoms, Some(item.order.expires_ms.to_string()), Some(item.deadline.to_string()))
        } else {
            if r.aux.contains_key(&(TABLE, index(RANK, order))) {
                return Err(bad());
            }
            (0, 0, 0, None, None)
        };
        // The wallet row was already debited on placement. Per-order holds
        // are separate and must not be subtracted from the wallet again.
        let wallet: u128 = self.position_value(&wallet_position(model, owner))?;
        Ok(Some(json!({
            "orderId":order,"model":model,"owner":owner,"buy":buy,"status":order_status(end,filled)?,
            "tick":tick.to_string(),"lots":lots.to_string(),"filledLots":filled.to_string(),
            "remainingLots":remaining.to_string(),"lotAtoms":p.lot_atoms.to_string(),
            "heldSompi":held_cash.to_string(),"heldAtoms":held_atoms.to_string(),
            "releasedSompi":cash.to_string(),"releasedAtoms":atoms.to_string(),
            "grossSompi":gross.to_string(),"burnSompi":burn.to_string(),"creatorSompi":creator.to_string(),
            "expiresMs":expires,"deadlineDaa":deadline,"marketElapsedMs":elapsed.to_string(),
            "marketOriginElapsedMs":start.to_string(),"marketMaxStepMs":p.max_step_ms.to_string(),"marketLagMs":lag.to_string(),
            "walletAtoms":wallet.to_string(),"settlement":"provisional"
        })))
    }
}
