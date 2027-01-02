//! Read-only query of one selected branch. Outstanding orders are never
//! described as fills. Closed orders bind their exact model and auction.
use super::*;
use serde_json::{Value, json};

impl PalwChainStateV2 {
    // The direct refund key is distinct from sale proceeds and CLOB
    // improvement. Absence is inconclusive: unpaid rows may still be
    // deferred, or the selected coinbase prefix may have consumed them.
    pub(super) fn check_order_refund(&self, order: Hash64, owner: Hash64, expected: u64) -> Result<(), PalwStateV2Error> {
        if let Some(row) = self.pending_payout(&palw_model_refund_payout_key_v1(&order))
            && (expected == 0 || row.payload != owner || row.amount != expected)
        {
            return Err(DeltaMismatch("queued market refund differs from selected order"));
        }
        Ok(())
    }

    pub fn auction_status(&self, id: Option<Hash64>) -> Result<Value, PalwStateV2Error> {
        let route = self.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction state"))?;
        let now = self.batch_elapsed_ms()?.ok_or(DeltaMismatch("auction not active on this branch"))?;
        let mut value = json!({"elapsedMs":now,"period":now/PERIOD_MS,"openOrders":open_count(self),"requestedId":id});
        let (_, _, profile): Clock =
            borsh::from_slice(route.aux.get(&(TABLE, CLOCK.to_vec())).ok_or(DeltaMismatch("missing auction clock"))?)
                .map_err(|_| DeltaMismatch("bad auction clock"))?;
        value["burnOnly"] = json!(burn_only_book(route));
        if seller::selected(self, profile)? {
            value["sellerPayoutScheme"] = json!("market-seller-v1");
        }
        if profile.listing.is_some() {
            value["period"] = Value::Null;
            value["contract"] = json!(if venue::control::enabled(route) { "T13-MARKET-1" } else { "listing-clob-v1" });
        }
        let migration = mdc::history::migration(Hash64::from_bytes(route.header.policy.network_domain), profile)?;
        value["reservedBudget"] = json!(profile.budget_with_history(open_count(self) as u64, migration));
        if let Some(ledger) = self.mdc_trial()? {
            let (generated, used, expired, remainder) = ledger.credit();
            let (pending, issued) = ledger.balances();
            let (held, paid) = ledger.windows();
            value["mdcTrial"] = json!({"generated":generated.to_string(),"used":used.to_string(),
                "expired":expired.to_string(),"remainderFifths":remainder,"base":ledger.base(),
                "extra":ledger.extra(),"available":ledger.available(),"reserved":pending,"issued":issued,
                "reserved7d":held,"issued7d":paid});
        }
        if let Some(id) = id {
            value["order"] = self.auction_order_row(profile, id)?;
        }
        Ok(value)
    }

    /// Read the requested rows against one clock and one replay of the MDC ledger.
    /// The caller must still verify that every order belongs to the same clearing.
    pub fn auction_orders(&self, ids: &[Hash64]) -> Result<Value, PalwStateV2Error> {
        let raw = self
            .kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec())))
            .ok_or(DeltaMismatch("missing auction clock"))?;
        let (_, _, p): Clock = borsh::from_slice(raw).map_err(|_| DeltaMismatch("bad auction clock"))?;
        if ids.is_empty() || ids.len() > p.max_orders as usize || ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
            return Err(DeltaMismatch("expected distinct order ids within the auction limit"));
        }
        let mut snapshot = self.auction_status(None)?;
        snapshot["rules"] = json!({"lotAtoms":p.lot_atoms.to_string(),"maxTick":p.max_tick,
            "maxOrders":p.max_orders,"maxLots":p.max_lots});
        let mut orders = serde_json::Map::new();
        for &id in ids {
            orders.insert(id.to_string(), self.auction_order_row(p, id)?);
        }
        self.round_seller_totals(ids, &mut orders)?;
        snapshot["orders"] = Value::Object(orders);
        Ok(snapshot)
    }

    /// One order under the exact book installed on this selected state.
    /// No full-board scan, MDC replay, or substitution of today's profile.
    pub fn checked_auction_order(&self, expected: Profile, id: Hash64) -> Result<Value, PalwStateV2Error> {
        let route = self.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction state"))?;
        let (start, current, saved): Clock = route.aux_row(TABLE, CLOCK).ok_or(DeltaMismatch("missing auction clock"))?;
        if !expected.valid() || saved != expected || start > current || id == Hash64::default() {
            return Err(DeltaMismatch("order query differs from selected book"));
        }
        self.auction_order_row(saved, id)
    }

    fn auction_order_row(&self, p: Profile, id: Hash64) -> Result<Value, PalwStateV2Error> {
        let route = self.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction state"))?;
        if let Some(result) = venue::order_view(self, id)? {
            return Ok(result);
        }
        let row = |prefix: &[u8]| route.aux.get(&(TABLE, index(prefix, id)));
        let corrupt = || DeltaMismatch("inconsistent auction result");
        Ok(match (row(OPEN), row(CANCEL), row(FILL)) {
            (None, None, None) => json!({"status":"not-found"}),
            (Some(raw), None, None) => {
                let pending = decode(raw)?;
                let ((model, owner, period, buy), (tick, lots, max_fee, expires), (deadline, registered)) = pending;
                if p.listing.is_some()
                    && (period == venue::CONTINUOUS
                        || !venue::tick_allowed(self, p, model, period, tick)?
                        || self.market_phase(model)?.is_none_or(|(selected, ..)| {
                            venue::signed_period(venue::control::enabled(route), period) != Some(selected)
                        }))
                {
                    return Err(corrupt());
                }
                self.check_order_refund(id, owner, 0)?;
                let held = limit(pending).reservation(p.rules()).map_err(|_| corrupt())?;
                // Report the actual origin even when the book no longer pays a creator.
                let registered = if burn_only_book(route) {
                    if registered {
                        return Err(corrupt());
                    }
                    self.class(&model).ok_or_else(corrupt)?;
                    self.has_registration_origin(model)
                } else {
                    registered
                };
                let (cash, atoms) = reservations::open_balances(route, p, pending)?;
                if !buy && p.listing.is_some() {
                    self.checked_order_wallet(model, owner, Some(atoms))?;
                }
                let v7 = venue::control::enabled(route);
                let signed = if p.listing.is_some() { venue::signed_period(v7, period).ok_or_else(corrupt)? } else { period };
                let mut result = json!({"ownerReservedSompi":cash.to_string(),"ownerReservedModelAtoms":atoms.to_string(),"status":"open","model":model,"owner":owner,"period":signed,"buy":buy,"tick":tick,
                    "lots":lots,"maxFeeSompi":max_fee,"expiresMs":expires,"deadlineDaa":deadline,"registered":registered,
                    "orderId":id,"settlement":"provisional","lotAtoms":p.lot_atoms.to_string(),"filledLots":0,
                    "remainingLots":lots,"unfilledLots":lots,"heldSompi":held.sompi,"heldAtoms":held.atoms.to_string(),
                    "releasedSompi":0,"releasedAtoms":"0","feeSompi":0});
                if v7 {
                    result["referenceTick"] = json!(venue::pricing::policy(route, p, model, period)?.reference);
                }
                result
            }
            (None, Some(raw), None) => {
                let (block, tx): (Hash64, Hash64) = borsh::from_slice(raw).map_err(|_| corrupt())?;
                // Historical auction CANCEL retained only these two identities.
                // No order quantity, refund or signed expiry can be recovered.
                json!({"status":"cancelled","block":block,"cancelBlock":block,"cancelTransaction":tx,"orderId":id,
                    "remainingLots":0,"heldSompi":0,"heldAtoms":"0","feeSompi":0,"settlement":"provisional",
                    "releasedSompi":null,"releasedAtoms":null,"unfilledLots":null,"expiresMs":null,"deadlineDaa":null})
            }
            (None, None, Some(raw)) => {
                let ((receipt, owner, buy), (lots, filled, sompi, atoms)): Outcome = borsh::from_slice(raw).map_err(|_| corrupt())?;
                let close = route.aux.get(&(TABLE, index(CLOSE, receipt))).ok_or_else(corrupt)?;
                let ((block, model, period, root), (price, matched, pool, burn, creator), fills): Receipt =
                    borsh::from_slice(close).map_err(|_| corrupt())?;
                if receipt_id(block, model, period, root) != receipt || filled > lots || (buy && atoms != 0) || (!buy && sompi != 0) {
                    return Err(corrupt());
                }
                let rate = auction_rate(route, model);
                let unit = rate.fees(100).net;
                let tick = price / unit;
                let max_side = matched.checked_add(pool).ok_or_else(corrupt)?;
                let policy = if p.listing.is_some() {
                    let signed = venue::ROUND_BASE.checked_add(period).ok_or_else(corrupt)?;
                    Some(venue::pricing::policy(route, p, model, signed)?)
                } else {
                    None
                };
                if price % unit != 0
                    || filled > max_side
                    || (max_side == 0) != (price == 0)
                    || max_side.checked_add(matched).is_none_or(|volume| volume > p.max_lots)
                    || policy.is_some_and(|policy| price != 0 && !(u64::from(policy.low)..=u64::from(policy.high)).contains(&tick))
                    || lots == 0
                    || lots > p.max_lots
                    || tick > u64::from(p.max_tick)
                    || (p.listing.is_some() && period >= u64::from(crate::palw_model_market_v1::moe3::auction::listing::ROUNDS))
                    || (!buy && Some(atoms) != u128::from(lots - filled).checked_mul(p.lot_atoms))
                {
                    return Err(corrupt());
                }
                if p.listing.is_some() {
                    let (selected, ..) = self.market_phase(model)?.ok_or_else(corrupt)?;
                    let selected = venue::internal_period(venue::control::enabled(route), selected).ok_or_else(corrupt)?;
                    // CLOSE stores a zero-based round, while OPEN and
                    // market_phase use the signed period or CONTINUOUS.
                    if selected != venue::CONTINUOUS && venue::ROUND_BASE + period >= selected {
                        return Err(corrupt());
                    }
                    if !buy {
                        self.checked_order_wallet(model, owner, None)?;
                    }
                }
                self.check_order_refund(id, owner, sompi)?;
                let gross = filled.checked_mul(if buy { tick * 100 } else { price }).ok_or_else(corrupt)?;
                let fees = rate.fees(gross);
                // Sellers settle once per owner/round. A per-order floor
                // can differ from the actual marginal fee by one sompi.
                let exact = buy || max_side == filled || (gross % 20 == 0 && (rate != Creator::LegacyRegistered || gross % 100 == 0));
                let mut result = json!({"status":"closed","owner":owner,"buy":buy,"lots":lots,"filledLots":filled,
                    "model":model,"orderId":id,"remainingLots":0,"unfilledLots":lots-filled,"heldSompi":0,"heldAtoms":"0",
                    "lotAtoms":p.lot_atoms.to_string(),"settlement":"provisional","expiresMs":null,"deadlineDaa":null,
                    "priceSompi":(filled>0).then_some(price),"grossSompi":gross,
                    "feeScope":if buy {"order"}else{"owner-round"},"feeSompi":exact.then_some(gross-fees.net),
                    "burnSompi":exact.then_some(fees.burn),"creatorSompi":exact.then_some(fees.registrant),
                    "sellerNetSompi":(!buy && exact).then_some(fees.net),
                    "releasedSompi":sompi,"releasedAtoms":atoms.to_string()});
                if venue::control::enabled(route) {
                    result["referenceTick"] = json!(policy.ok_or_else(corrupt)?.reference);
                }
                result["clearing"] = json!({"receipt":receipt,"block":block,"model":model,"period":period,"priceSompi":price,
                    "crossedLots":matched,"poolLots":pool,"burnSompi":burn,"creatorSompi":creator,
                    "inputRoot":root,"fillsRoot":fills});
                if buy {
                    let reserve = gross.checked_add(sompi).ok_or_else(corrupt)?;
                    let scale = lots.checked_mul(100).ok_or_else(corrupt)?;
                    let limit = reserve / scale;
                    if reserve % scale != 0
                        || limit == 0
                        || limit > u64::from(p.max_tick)
                        || (filled > 0 && limit < tick)
                        || policy.is_some_and(|policy| !(u64::from(policy.low)..=u64::from(policy.high)).contains(&limit))
                    {
                        return Err(corrupt());
                    }
                    result["priceImprovementSompi"] = json!(filled * 100 * limit - gross);
                }
                result
            }
            _ => return Err(corrupt()),
        })
    }

    // The FILL index is keyed by order, not owner. A bounded multi-order
    // request can prove it has every fill of a round by its clearing volumes.
    // Never search the whole historical book to complete a partial request.
    fn round_seller_totals(&self, ids: &[Hash64], rows: &mut serde_json::Map<String, Value>) -> Result<(), PalwStateV2Error> {
        let bad = || DeltaMismatch("inconsistent auction owner totals");
        let route = self.kernel_route.as_ref().ok_or_else(bad)?;
        let mut rounds = BTreeMap::<Hash64, (u64, u64)>::new();
        let mut sales = BTreeMap::<(Hash64, Hash64), u64>::new();
        let mut sellers = Vec::new();
        for &id in ids {
            let Some(raw) = route.aux.get(&(TABLE, index(FILL, id))) else { continue };
            let ((receipt, owner, buy), (_, filled, _, _)): Outcome = borsh::from_slice(raw).map_err(|_| bad())?;
            let ((_, model, _, _), (price, _, _, _, _), _): Receipt = route.aux_row(TABLE, &index(CLOSE, receipt)).ok_or_else(bad)?;
            let round = rounds.entry(receipt).or_default();
            let side = if buy { &mut round.0 } else { &mut round.1 };
            *side = side.checked_add(filled).ok_or_else(bad)?;
            if buy || filled == 0 {
                continue;
            }
            let total = sales.entry((receipt, owner)).or_default();
            *total = total.checked_add(filled.checked_mul(price).ok_or_else(bad)?).ok_or_else(bad)?;
            sellers.push((id, receipt, owner, model));
        }
        for (id, receipt, owner, model) in sellers {
            let (_, (_, matched, pool, _, _), _): Receipt = route.aux_row(TABLE, &index(CLOSE, receipt)).ok_or_else(bad)?;
            let (bids, asks) = rounds[&receipt];
            if bids.min(asks) != matched || bids.abs_diff(asks) != pool {
                continue;
            }
            let gross = sales[&(receipt, owner)];
            let fees = auction_rate(route, model).fees(gross);
            let row = rows.get_mut(&id.to_string()).ok_or_else(bad)?;
            row["ownerRoundSale"] = json!({"grossSompi":gross,"burnSompi":fees.burn,"creatorSompi":fees.registrant,
                "feeSompi":gross-fees.net,"sellerNetSompi":fees.net});
        }
        Ok(())
    }
}

fn auction_rate(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, model: Hash64) -> Creator {
    if burn_only_book(route) || route.aux.contains_key(&(TABLE, key(b'z', model.as_byte_slice()))) {
        Creator::Genesis
    } else {
        Creator::LegacyRegistered
    }
}
