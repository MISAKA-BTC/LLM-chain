use super::*;
use serde_json::{Value, json};

/// Read-only aggregate for one checked paid-devnet tip. A wallet can use
/// this to refuse stale orders, never as a substitute for the committed
/// parent, its balances, or the normal authorization checks.
pub const LISTING_VIEW: &str = "moe3-listing-v1";

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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

// The signer projects its committed parent to the selected quote. Relay and
// selection already own that post-state. Both use the identical phase rules.
fn clock_accepts_order(r: &Route, clock: Listing, order: Order, daa: u64) -> ResultV<bool> {
    let (period, cancel, expiry) = match order.side {
        Side::Limit { period, expires_ms, .. } => (period, false, Some(expires_ms)),
        Side::Replace { period, expires_ms, .. } if period != CONTINUOUS => (period, true, Some(expires_ms)),
        Side::Cancel { period, .. } => (period, true, None),
        _ => return Ok(false),
    };
    let elapsed = clock.elapsed();
    if slot(clock) != period
        || matches!(clock.phase(), Phase::Closed(_))
        || (cancel && !matches!(clock.phase(), Phase::Open(_) | Phase::Continuous))
        || expiry.is_some_and(|e| e < elapsed)
    {
        return Ok(false);
    }
    if period != CONTINUOUS {
        if control::enabled(r) && control::waiting(r, order.model)? {
            return Ok(false);
        }
        if let Side::Limit { tick, .. } | Side::Replace { tick, .. } = order.side {
            let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
            let policy = pricing::policy(r, profile, order.model, period)?;
            if !(policy.low..=policy.high).contains(&tick) {
                return Ok(false);
            }
        }
    }
    // An expired listing reservation remains cancellable until the lock.
    // Continuous expiry releases it before any new cancellation can run.
    if let Side::Replace { target, .. } | Side::Cancel { target, period: CONTINUOUS, .. } = order.side {
        let Some(raw) = r.aux.get(&(TABLE, index(OPEN, target))) else { return Ok(false) };
        let row = decode(raw)?;
        if row.0.0 != order.model || row.0.2 != period || row.1.3 < elapsed || row.2.0 < daa
            || matches!(order.side, Side::Replace { buy, .. } if buy != row.0.3)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

impl PalwChainStateV2 {
    /// Bounded lookups on the selected native owner only. No price indication,
    /// history replay or RPC serialization during transaction selection.
    pub(in crate::palw_state_v2::moe3_order) fn selected_listing_accepts(
        &self,
        profile: Profile,
        order: Order,
        daa: u64,
    ) -> ResultV<bool> {
        let Some(order) = internal_order(control::enabled(db(self)?), order) else { return Ok(false) };
        if !listing_terms_fit(profile, order, daa) {
            return Ok(false);
        }
        let r = db(self)?;
        let (start, now, saved): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if saved != profile || !profile.valid() {
            return Err(bad());
        }
        let Some((clock, _)) = state(r, order.model, now.checked_sub(start).ok_or_else(bad)?)? else { return Ok(false) };
        clock_accepts_order(r, clock, order, daa)
    }

    pub fn selected_listing(&self, params: &crate::config::params::Params, model: Hash64) -> ResultV<SelectedListing> {
        let point = self.last_point().ok_or_else(bad)?;
        let r = db(self)?;
        let (_, _, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        control::check_contract(r, params.listing_contract_at(point.daa_score))?;
        if params.palw_market_book_at(point.daa_score) != Some(p)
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
        let Some(order) = internal_order(control::enabled(db(self)?), order) else { return Ok(false) };
        if !listing_terms_fit(profile, order, daa) {
            return Ok(false);
        }
        let Some((old, _)) = state(r, order.model, now.checked_sub(start).ok_or_else(bad)?)? else { return Ok(false) };
        let elapsed = latest["elapsedMs"].as_u64().ok_or_else(bad)?;
        let observed = old.opened.checked_add(elapsed).ok_or_else(bad)?;
        if observed < old.observed || observed - old.observed > profile.max_step_ms {
            return Ok(false);
        }
        let next = if control::enabled(r) {
            // A quote cannot prove a draw or choose the next band's source.
            // Wait for a fresh selected parent across either boundary.
            if control::waiting(r, order.model)?
                || latest["marketRules"] != "T13-MARKET-1"
                || latest["waitingForDraw"] != false
                || latest.get("auctionControl") != control::observation(r, order.model)?.as_ref()
            {
                return Ok(false);
            }
            let projected = Listing { observed, ..old };
            if projected.validate().is_err() {
                return Ok(false);
            }
            projected
        } else {
            old.advance(observed, |_| None).map_err(|_| bad())?
        };
        if !clock_accepts_order(r, next, order, daa)? {
            return Ok(false);
        }
        let period = slot(next);
        let can_cancel = matches!(next.phase(), Phase::Open(_) | Phase::Continuous);
        if next.settled < ROUNDS {
            let policy = pricing::policy(r, profile, order.model, period)?;
            if control::enabled(r) {
                let (source, _, _) = pricing::display(r, old)?;
                if latest.get("referenceClearingId") != Some(&json!(source)) {
                    return Ok(false);
                }
            }
            if latest["priceBand"] != json!([policy.low, policy.high])
                || latest["referenceTick"] != json!(policy.reference)
                || latest["round"] != json!(next.settled)
                || latest["closeMs"].as_u64() != Some(next.opened + (u64::from(next.settled) + 1) * ROUND_MS)
                || latest.get("cutoffElapsedMs") != Some(&json!(next.cutoff))
            {
                return Ok(false);
            }
        }
        let signed = signed_period(control::enabled(r), period).ok_or_else(bad)?;
        Ok(slot(old) == period
            && latest["burnOnly"].as_bool() == Some(burn_only_book(r))
            && latest["model"] == json!(old.model)
            && latest["listingBlock"] == json!(old.listing)
            && latest["openedMs"].as_u64() == Some(old.opened)
            && latest["switchMs"].as_u64() == Some(old.opened + ROUND_MS * u64::from(ROUNDS))
            && latest["lotAtoms"] == json!(profile.lot_atoms.to_string())
            && latest["settlement"] == "provisional"
            && latest["settledRounds"].as_u64() == Some(u64::from(next.settled))
            && latest["signedPeriod"] == json!(signed.to_string())
            && latest["phase"] == phase_name(next)
            && latest["clockAllowsCancel"].as_bool() == Some(can_cancel)
            && latest["clockAllowsOrders"].as_bool() == Some(true))
    }

    /// Reopen the immutable band of a signed auction round from this
    /// publication. A cancellation may have consumed its OPEN row already.
    pub fn selected_auction_band(&self, profile: Profile, model: Hash64, signed: u64) -> ResultV<Policy> {
        let r = db(self)?;
        let (_, _, saved): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        let internal = internal_period(control::enabled(r), signed).ok_or_else(bad)?;
        if internal == CONTINUOUS || saved != profile || !profile.valid() {
            return Err(bad());
        }
        pricing::policy(r, profile, model, internal)
    }

    /// Read-only, owner-scoped continuous orders. Never enumerate auction
    /// participants. OPEN is bounded by the installed profile across models.
    /// Check the remaining lots against RANK/HISTORY and the two independent
    /// reservation indexes. Cash is global for the owner, atoms are per model.
    pub fn continuous_owner_orders(&self, p: Profile, model: Hash64, owner: Hash64) -> ResultV<Vec<Value>> {
        let r = db(self)?;
        let (_, _, saved): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if saved != p
            || !p.valid()
            || p.listing.is_none()
            || owner == Hash64::default()
            || self.market_phase(model)?.map(|v| v.0) != signed_period(control::enabled(r), CONTINUOUS)
        {
            return Err(bad());
        }
        let mut orders = Vec::new();
        let mut totals = reservations::OwnerTotals::default();
        for entry in expiry::owner_orders(r, p, owner)? {
            let (order, row) = entry?;
            let held = limit(row).reservation(p.rules()).map_err(|_| bad())?;
            totals.add(row, &held)?;
            if row.0.0 != model {
                continue;
            }
            let item = continuous::resting(r, order, row)?;
            orders.push(json!({
                "orderId":order, "buy":row.0.3, "tick":item.order.tick.to_string(),
                "priority":item.priority.to_string(), "lots":item.order.lots.to_string(),
                "remainingLots":item.left.to_string(), "heldAtoms":held.atoms.to_string(),
                "heldSompi":held.sompi.to_string(), "expiresMs":item.order.expires_ms.to_string(),
                "deadlineDaa":item.deadline.to_string(), "maxFeeSompi":item.order.max_fee.to_string()
            }));
        }
        totals.reconcile(r, p, model, owner)?;
        Ok(orders)
    }

    /// Selected, provisional market data. The listing quote is an aggregate
    /// only; publishing a view does not add it to the consensus input.
    pub fn listing_status(&self, model: Hash64) -> ResultV<Value> {
        let r = db(self)?;
        let (start, current, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        p.listing.ok_or_else(bad)?;
        let Some((c, _)) = state(r, model, current.checked_sub(start).ok_or_else(bad)?)? else {
            return Ok(json!({"model":model,"phase":"not-listed","accepting":false}));
        };
        let phase = phase_name(c);
        let signed = signed_period(control::enabled(r), slot(c)).ok_or_else(bad)?;
        let mut info = json!({"model":model,"listingBlock":c.listing,"openedMs":c.opened,
            "elapsedMs":c.elapsed(),"phase":phase,"signedPeriod":signed.to_string(),"burnOnly":burn_only_book(r),
            "lotAtoms":p.lot_atoms.to_string(),"switchMs":c.opened+ROUND_MS*u64::from(ROUNDS),
            "settledRounds":c.settled,"settlement":"provisional","clockAllowsOrders":!matches!(c.phase(),Phase::Closed(_)),
            "clockAllowsCancel":matches!(c.phase(),Phase::Open(_)|Phase::Continuous)});
        if control::enabled(r) {
            info["marketRules"] = json!("T13-MARKET-1");
            info["auctionControl"] = json!(control::observation(r, model)?);
            info["waitingForDraw"] = json!(control::waiting(r, model)?);
        }
        if self.bmr1_retirement(model).is_some() {
            info["phase"] = json!("retired");
            info["accepting"] = json!(false);
            info["clockAllowsOrders"] = json!(false);
            return Ok(info);
        }
        if c.settled < ROUNDS {
            let policy = pricing::policy(r, p, model, slot(c))?;
            info["round"] = json!(c.settled);
            info["roundNumber"] = json!(c.settled + 1);
            info["closeMs"] = json!(c.opened + (u64::from(c.settled) + 1) * ROUND_MS);
            info["cutoffElapsedMs"] = json!(c.cutoff);
            info["priceBand"] = json!([policy.low, policy.high]);
            info["referenceTick"] = json!(policy.reference);
            if control::enabled(r) {
                let (source, ms, quote) = pricing::display(r, c)?;
                info["referenceClearingId"] = json!(source);
                info["indicationElapsedMs"] = json!(ms);
                info["indication"] = quote
                    .map_or(Value::Null, |(tick, lots)| json!({"tick":tick,"lots":lots,"priceSompi":tick.map(|k|u64::from(k)*95)}));
            } else {
                let (creator, tick, lots) = indication::selected(self, c, p)?;
                info["indication"] = json!({"tick":tick,"lots":lots,"priceSompi":tick.map(|k|u64::from(k)*creator.fees(100).net)});
            }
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
// The resident snapshot uses decimal strings. Preserve the older numeric
// fields in auction_status, including the side-specific gross fee basis.
fn amount(n: u64, text: bool) -> Value {
    if text { json!(n.to_string()) } else { json!(n) }
}

fn continuous_row(
    state: &PalwChainStateV2,
    p: Profile,
    key: Hash64,
    history: History,
    text: bool,
) -> ResultV<(Value, Creator, Option<u128>)> {
    let r = db(state)?;
    let rate = audit::history_terms(r, p, key, history)?;
    let ((model, owner, buy, tick), (lots, filled, gross, cash, atoms), (burn, leg, priority, end)) = history;
    let (item, reserved) = if end == 0 {
        let row = read::<Pending>(r, OPEN, key)?.ok_or_else(bad)?;
        let item = continuous::resting(r, key, row)?;
        let (_, reserved) = reservations::open_balances(r, p, row)?;
        (Some(item), Some(reserved))
    } else {
        if r.aux.contains_key(&(TABLE, index(RANK, key))) {
            return Err(bad());
        }
        (None, None)
    };
    let held = item.map(|v| v.held(p.rules())).transpose().map_err(|_| bad())?.unwrap_or_default();
    let cancel = read::<(Hash64, Hash64)>(r, CANCEL, key)?;
    let fee = burn.checked_add(leg).ok_or_else(bad)?;
    let unfilled = lots.checked_sub(filled).ok_or_else(bad)?;
    let improvement = if buy {
        let paid_limit = filled.checked_mul(u64::from(tick) * 100).ok_or_else(bad)?;
        let refund = paid_limit.checked_sub(gross).ok_or_else(bad)?;
        if refund > cash {
            return Err(bad());
        }
        refund
    } else {
        0
    };
    // finish_release refunds only the unfilled reservation on cancel
    // or expiry. Earlier improvement and self-prevention use a separate leg.
    let refund = if buy && matches!(end, 2 | 3) { cash.checked_sub(improvement).ok_or_else(bad)? } else { 0 };
    state.check_order_refund(key, owner, refund)?;
    let num = |n| amount(n, text);
    let mut result = json!({
        "orderId":key,"model":model,"owner":owner,"buy":buy,"status":order_status(end,filled)?,
        "tick":num(u64::from(tick)),"lots":num(lots),"filledLots":num(filled),"lotAtoms":p.lot_atoms.to_string(),
        "remainingLots":num(item.map_or(0,|v|v.left)),"unfilledLots":num(unfilled),
        "heldSompi":num(held.sompi),"heldAtoms":held.atoms.to_string(),
        "releasedSompi":num(cash),"releasedAtoms":atoms.to_string(),"priceImprovementSompi":num(improvement),
        "grossSompi":num(gross),"burnSompi":num(burn),"creatorSompi":num(leg),"feeSompi":num(fee),
        "sellerNetSompi":(!buy).then(||num(rate.fees(gross).net)),
        "priority":num(priority),"settlement":"provisional"
    });
    result["expiresMs"] = json!(item.map(|v| num(v.order.expires_ms)));
    result["deadlineDaa"] = json!(item.map(|v| num(v.deadline)));
    result["maxFeeSompi"] = json!(item.map(|v| num(v.order.max_fee)));
    result["cancelBlock"] = json!(cancel.map(|v| v.0));
    result["cancelTransaction"] = json!(cancel.map(|v| v.1));
    Ok((result, rate, reserved))
}

impl PalwChainStateV2 {
    /// One pre-existing continuous bid, addressed by a later mirrored fill.
    /// The live OPEN, RANK and HISTORY must agree. No scan of other orders
    /// or replay of this bid's historical fills is needed at the parent.
    pub fn checked_resting_bid(&self, expected: Profile, model: Hash64, owner: Hash64, key: Hash64) -> ResultV<Option<Value>> {
        let r = db(self)?;
        let (start, current, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
        if !expected.valid() || expected != p || p.listing.is_none() || key == Hash64::default() {
            return Err(bad());
        }
        let Some(row) = read::<Pending>(r, OPEN, key)? else { return Ok(None) };
        if row.0 != (model, owner, CONTINUOUS, true) {
            return Ok(None);
        }
        let (clock, last) = state(r, model, current.checked_sub(start).ok_or_else(bad)?)?.ok_or_else(bad)?;
        let history = read::<History>(r, HISTORY, key)?.ok_or_else(bad)?;
        if !matches!(clock.phase(), Phase::Continuous) || history.2.2 > last || history.2.3 != 0 {
            return Err(bad());
        }
        let (mut bid, _, _) = continuous_row(self, p, key, history, false)?;
        bid["lastPriority"] = json!(last);
        Ok(Some(bid))
    }
}

type IndexedFill = (Hash64, Hash64, u64, u32, TradeRow);

// Keep the maker's authenticated FIFO position while sorting this one
// order's bounded index. The wire record only contains the taker's rank.
struct CheckedFill {
    row: IndexedFill,
    maker_priority: u64,
    maker_complete: bool,
}

// Verify the two indexed observations before disclosing the counterparty.
// A seller's actual charge is a cumulative difference. Never round the fee
// again per leg, even if the incoming order was a buy.
fn checked_fill(r: &Route, p: Profile, order: Hash64, history: History, suffix: &[u8], raw: &[u8]) -> ResultV<CheckedFill> {
    let other = id(suffix)?;
    if other == order
        || r.aux.get(&(TABLE, [TRADE, other.as_byte_slice(), order.as_byte_slice()].concat())).map(Vec::as_slice) != Some(raw)
    {
        return Err(bad());
    }
    let peer = read::<History>(r, HISTORY, other)?.ok_or_else(bad)?;
    let row: IndexedFill = borsh::from_slice(raw).map_err(|_| bad())?;
    let (_, taker, no, n, f) = row;
    let (maker_id, taker_id, maker, incoming) =
        if history.2.2 < peer.2.2 { (order, other, &history, &peer) } else { (other, order, &peer, &history) };
    let price = maker.0.3;
    let (bid, ask) = if history.0.2 { (history.0, peer.0) } else { (peer.0, history.0) };
    if bid.0 != ask.0
        || !bid.2
        || ask.2
        || bid.1 == ask.1
        || (f.buyer, f.seller) != (bid.1, ask.1)
        || history.2.2 == peer.2.2
        // The matching loop takes min(maker.left, incoming.left). A
        // self-prevented order never rests, and at least one side fills.
        || maker.2.3 == 4
        || (maker.2.3 != 1 && (incoming.2.3 != 1 || (n == 0 && f.lots != incoming.1.0)))
        || (f.maker, taker, f.tick, no) != (maker_id, taker_id, price, history.2.2.max(peer.2.2))
        || n >= p.listing.ok_or_else(bad)?.max_matches
        || price > bid.3
        || price < ask.3
        || f.lots == 0
        || f.lots > maker.1.1
        // Each preceding fill must account for at least one lot, even
        // when a resident snapshot can see only this maker's single leg.
        || f.lots.checked_add(u64::from(n)).is_none_or(|minimum| minimum > incoming.1.1)
        || f.lots.checked_mul(100 * u64::from(price)) != Some(f.paid)
        || f.proceeds.checked_add(f.burn).and_then(|n| n.checked_add(f.creator)) != Some(f.paid)
    {
        return Err(bad());
    }
    // Check the peer's lot, release and rank bounds before relying on its
    // terminal status. Do not recursively walk the peer's own trade index.
    audit::history_terms(r, p, other, peer)?;
    Ok(CheckedFill { row, maker_priority: maker.2.2, maker_complete: maker.2.3 == 1 })
}

fn fill_details(rate: Creator, row: IndexedFill, text: bool) -> ResultV<Value> {
    let (_, _, seq, index, trade) = row;
    let buyer = rate.fees(trade.paid);
    let seller_burn = trade.burn.checked_sub(buyer.burn).ok_or_else(bad)?;
    let seller_creator = trade.creator.checked_sub(buyer.registrant).ok_or_else(bad)?;
    let registered = matches!(rate, Creator::LegacyRegistered);
    if !(buyer.net / 20..=buyer.net.div_ceil(20)).contains(&seller_burn)
        || (registered && !(buyer.net / 100..=buyer.net.div_ceil(100)).contains(&seller_creator))
        || (!registered && seller_creator != 0)
    {
        return Err(bad());
    }
    let num = |n| amount(n, text);
    Ok(json!({"tradeSequence":num(seq),"tradeIndex":num(u64::from(index)),
        "priceSompi":num(u64::from(trade.tick)*rate.fees(100).net),"buyerCostPerLotSompi":num(u64::from(trade.tick)*100),
        "sellerGrossSompi":num(buyer.net),"buyerBurnSompi":num(buyer.burn),"buyerCreatorSompi":num(buyer.registrant),
        "sellerBurnSompi":num(seller_burn),"sellerCreatorSompi":num(seller_creator)}))
}

// Only a complete, ordered, mirrored index can distinguish an incoming
// execution from subsequent hits on its residual, even in the same block.
// These amounts describe this order, never the owner's intermediate balance.
fn execution_split(p: Profile, history: History, rate: Creator, fills: &[CheckedFill]) -> ResultV<Value> {
    let ((_, _, buy, tick), (lots, filled, gross, _, _), (_, _, priority, end)) = history;
    let split = fills.partition_point(|r| r.row.2 == priority);
    let (incoming, resting) = fills.split_at(split);
    let (mut taken, mut basis, mut proceeds) = (0u64, 0u64, 0u64);
    let mut previous = None;
    for (i, fill) in incoming.iter().enumerate() {
        let (block, _, _, index, f) = fill.row;
        // A buy takes the lowest ask first, a sell the highest bid.
        // Equal prices are broken by maker priority, never by order ID.
        let rank = (if buy { f.tick } else { u32::MAX - f.tick }, fill.maker_priority);
        taken = taken.checked_add(f.lots).ok_or_else(bad)?;
        if index as usize != i
            || block != incoming[0].row.0
            || previous.is_some_and(|prev| prev >= rank)
            || (!fill.maker_complete && taken != lots)
        {
            return Err(bad());
        }
        previous = Some(rank);
        basis = basis.checked_add(if buy { f.paid } else { rate.fees(f.paid).net }).ok_or_else(bad)?;
        if !buy {
            proceeds = proceeds.checked_add(f.proceeds).ok_or_else(bad)?;
            // The seller fee is cumulative, including the rounding carry.
            if proceeds != rate.fees(basis).net {
                return Err(bad());
            }
        }
    }
    // A taker can consume this specific maker only once. A self-prevented
    // order never enters the book and cannot subsequently be a maker.
    if resting.windows(2).any(|w| w[0].row.2 == w[1].row.2) || (end == 4 && !resting.is_empty()) {
        return Err(bad());
    }
    let made = filled.checked_sub(taken).ok_or_else(bad)?;
    let later_basis = gross.checked_sub(basis).ok_or_else(bad)?;
    let residual = lots.checked_sub(taken).ok_or_else(bad)?;
    let posted = if end == 4 { 0 } else { residual };
    let unit = u64::from(tick) * 100;
    let mut split = json!({
        "takerLots":taken, "makerLots":made, "takerGrossSompi":basis, "makerGrossSompi":later_basis,
        "postedLots":posted, "selfPreventedLots":residual - posted,
    });
    if buy {
        if made.checked_mul(unit) != Some(later_basis) {
            return Err(bad());
        }
        let improvement = taken.checked_mul(unit).and_then(|v| v.checked_sub(basis)).ok_or_else(bad)?;
        split["priceImprovementSompi"] = json!(improvement);
        split["postedSompi"] = json!(posted.checked_mul(unit).ok_or_else(bad)?);
    } else {
        split["postedAtoms"] = json!(u128::from(posted).checked_mul(p.lot_atoms).ok_or_else(bad)?.to_string());
        split["takerSellerNetSompi"] = json!(proceeds);
        split["makerSellerNetSompi"] = json!(rate.fees(gross).net.checked_sub(proceeds).ok_or_else(bad)?);
    }
    Ok(split)
}

// A live rank or an indexed trade is evidence of a continuous order,
// even if the history record is missing. Inspect only the first key in
// this order's trade range. An unrelated auction must still return None.
fn selected_history(r: &Route, key: Hash64) -> ResultV<Option<History>> {
    let history = read::<History>(r, HISTORY, key)?;
    if history.is_none() {
        let prefix = index(TRADE, key);
        if r.aux.contains_key(&(TABLE, index(RANK, key)))
            || r.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
        {
            return Err(bad());
        }
    }
    Ok(history)
}

pub(in crate::palw_state_v2::moe3_order::batch) fn order_view(state: &PalwChainStateV2, key: Hash64) -> ResultV<Option<Value>> {
    let r = db(state)?;
    let Some(history) = selected_history(r, key)? else { return Ok(None) };
    let (_, _, p): Clock = r.aux_row(TABLE, CLOCK).ok_or_else(bad)?;
    let (mut v, rate, reserved) = continuous_row(state, p, key, history, false)?;
    // A queried sell can belong to another signer. Reconcile that owner's
    // whole position on this branch, including sibling orders after release.
    let (model, owner, buy, _) = history.0;
    if !buy {
        state.checked_order_wallet(model, owner, reserved)?;
    }
    // The index is ordered by counterparty. Only a complete bounded result
    // is a chronological history. The two ordering keys identify each fill.
    let prefix = index(TRADE, key);
    let mut fills = vec![];
    let (mut lots, mut gross, mut net) = (0u64, 0u64, 0u64);
    let mut truncated = false;
    for ((t, k), raw) in r.aux.range((TABLE, prefix.clone())..) {
        if *t != TABLE || !k.starts_with(&prefix) {
            break;
        }
        if fills.len() == p.max_orders as usize {
            truncated = true;
            break;
        }
        let fill = checked_fill(r, p, key, history, &k[prefix.len()..], raw)?;
        let f = fill.row.4;
        lots = lots.checked_add(f.lots).ok_or_else(bad)?;
        gross = gross.checked_add(if history.0.2 { f.paid } else { rate.fees(f.paid).net }).ok_or_else(bad)?;
        net = net.checked_add(f.proceeds).ok_or_else(bad)?;
        fills.push(fill);
    }
    if !truncated && ((lots, gross) != (history.1.1, history.1.2) || (!history.0.2 && net != rate.fees(gross).net)) {
        return Err(bad());
    }
    if truncated {
        if lots >= history.1.1 || gross >= history.1.2 {
            return Err(bad());
        }
        v["fillsTruncated"] = json!(true);
    }
    fills.sort_unstable_by_key(|r| (r.row.2, r.row.3));
    if fills.windows(2).any(|w| (w[0].row.2, w[0].row.3) == (w[1].row.2, w[1].row.3)) {
        return Err(bad());
    }
    if !truncated {
        v["executionSplit"] = execution_split(p, history, rate, &fills)?;
    }
    let mut details = Vec::with_capacity(fills.len());
    let mut seller_gross = 0u64;
    for CheckedFill { row, .. } in fills {
        let (block, taker, _, _, f) = row;
        if !buy && !truncated {
            // As in audit::lineage::seller, a one-sompi carry belongs to
            // one specific fill even if the final proceeds are unchanged.
            let buyer = rate.fees(f.paid);
            let old = rate.fees(seller_gross);
            seller_gross = seller_gross.checked_add(buyer.net).ok_or_else(bad)?;
            let new = rate.fees(seller_gross);
            if new.burn.checked_sub(old.burn).and_then(|v| v.checked_add(buyer.burn)) != Some(f.burn)
                || new.registrant.checked_sub(old.registrant).and_then(|v| v.checked_add(buyer.registrant)) != Some(f.creator)
            {
                return Err(bad());
            }
        }
        let mut detail = fill_details(rate, row, false)?;
        let fields = json!({"block":block,"taker":taker,"maker":f.maker,"tick":f.tick,"lots":f.lots,
            "costSompi":f.paid,"sellerNetSompi":f.proceeds,"burnSompi":f.burn,"creatorSompi":f.creator});
        detail.as_object_mut().ok_or_else(bad)?.extend(fields.as_object().ok_or_else(bad)?.clone());
        details.push(detail);
    }
    v["fills"] = Value::Array(details);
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

/// The one-maker drill needs the actual counterpart, not an inferred price
/// match. Inspect at most two adjacent entries and the mirrored trade row.
/// Multi-fill orders retain their cumulative view without a single counterparty.
fn single_fill(r: &Route, p: Profile, order: Hash64, history: History, rate: Creator) -> ResultV<Option<(Value, Value)>> {
    let filled = history.1.1;
    let prefix = index(TRADE, order);
    let mut rows = r.aux.range((TABLE, prefix.clone())..).take_while(|((t, key), _)| *t == TABLE && key.starts_with(&prefix));
    let Some(((_, key), raw)) = rows.next() else { return if filled == 0 { Ok(None) } else { Err(bad()) } };
    if filled == 0 {
        return Err(bad());
    }
    if rows.next().is_some() {
        return Ok(None);
    }
    let row = checked_fill(r, p, order, history, &key[prefix.len()..], raw)?.row;
    let (block, taker, _, _, trade) = row;
    let gross = if history.0.2 { trade.paid } else { rate.fees(trade.paid).net };
    if trade.lots != filled || history.1.2 != gross || (!history.0.2 && rate.fees(gross).net != trade.proceeds) {
        return Err(bad());
    }
    // Existing clients compare the exact, symmetric singleFill object.
    let legacy = json!({"block":block,"maker":trade.maker,"taker":taker,"tick":trade.tick.to_string(),"lots":trade.lots.to_string(),
        "costSompi":trade.paid.to_string(),"sellerNetSompi":trade.proceeds.to_string(),
        "burnSompi":trade.burn.to_string(),"creatorSompi":trade.creator.to_string()});
    Ok(Some((legacy, fill_details(rate, row, true)?)))
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2::moe3_order::batch) fn checked_order_wallet(
        &self,
        model: Hash64,
        owner: Hash64,
        reserved: Option<u128>,
    ) -> ResultV<u128> {
        // Placement already debited the wallet. An outstanding reservation
        // is not a second deduction from the selected wallet balance.
        let wallet: u128 = self.position_value(&wallet_position(model, owner))?;
        // As in moe3_position_view, the released wallet plus all open sells
        // must fit the model's backing. A retired book can still report an
        // old order, using the same recorded market as release-only clearing.
        let held = match reserved {
            Some(atoms) => atoms,
            None => reservations::balances(self, model, owner)?.1,
        };
        let market = match self.read_moe3_market(model)? {
            Some(market) => market,
            None => self.bmr1_retirement(model).filter(|r| r.ballot.model == model).ok_or_else(bad)?.ballot.market,
        };
        if market.effective_reserve().is_err() || wallet.checked_add(held).is_none_or(|n| n > market.holders) {
            return Err(bad());
        }
        Ok(wallet)
    }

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
        let Some(history) = selected_history(r, order)? else {
            if read::<Pending>(r, OPEN, order)?.is_some_and(|row| row.0.2 == CONTINUOUS) {
                return Err(bad());
            }
            return Ok(None);
        };
        let (mut row, rate, reserved) = continuous_row(self, p, order, history, true)?;
        let (model, owner, _, _) = history.0;
        let wallet = self.checked_order_wallet(model, owner, reserved)?;
        let (fill, details) = single_fill(r, p, order, history, rate)?.unwrap_or_default();
        row["singleFill"] = fill;
        row["singleFillDetails"] = details;
        row["marketElapsedMs"] = json!(elapsed.to_string());
        row["marketOriginElapsedMs"] = json!(start.to_string());
        row["marketMaxStepMs"] = json!(p.max_step_ms.to_string());
        row["marketLagMs"] = json!(lag.to_string());
        row["walletAtoms"] = json!(wallet.to_string());
        Ok(Some(row))
    }
}
