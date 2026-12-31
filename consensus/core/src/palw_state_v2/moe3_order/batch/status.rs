//! Read-only query of one selected branch. Outstanding orders are never
//! described as fills. Closed orders bind their exact model and auction.
use super::*;
use serde_json::{Value, json};

impl PalwChainStateV2 {
    pub fn auction_status(&self, id: Option<Hash64>) -> Result<Value, PalwStateV2Error> {
        let route = self.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction state"))?;
        let now = self.batch_elapsed_ms()?.ok_or(DeltaMismatch("auction not active on this branch"))?;
        let mut value = json!({"elapsedMs":now,"period":now/PERIOD_MS,"openOrders":open_count(self),"requestedId":id});
        let (_, _, profile): Clock =
            borsh::from_slice(route.aux.get(&(TABLE, CLOCK.to_vec())).ok_or(DeltaMismatch("missing auction clock"))?)
                .map_err(|_| DeltaMismatch("bad auction clock"))?;
        value["burnOnly"] = json!(burn_only_book(route));
        if profile.listing.is_some() {
            value["period"] = Value::Null;
            value["contract"] = json!("listing-clob-v1");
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
                "reserved30d":held,"issued30d":paid});
        }
        if let Some(id) = id {
            value["order"] = self.auction_order_row(id)?;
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
            orders.insert(id.to_string(), self.auction_order_row(id)?);
        }
        snapshot["orders"] = Value::Object(orders);
        Ok(snapshot)
    }

    fn auction_order_row(&self, id: Hash64) -> Result<Value, PalwStateV2Error> {
        let route = self.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction state"))?;
        if let Some(result) = venue::order_view(route, id)? {
            return Ok(result);
        }
        let row = |prefix: &[u8]| route.aux.get(&(TABLE, index(prefix, id)));
        let corrupt = || DeltaMismatch("inconsistent auction result");
        Ok(match (row(OPEN), row(CANCEL), row(FILL)) {
            (None, None, None) => json!({"status":"not-found"}),
            (Some(raw), None, None) => {
                let ((model, owner, period, buy), (tick, lots, max_fee, expires), (deadline, registered)) = decode(raw)?;
                // Report the actual origin even when the book no longer pays a creator.
                let registered = if burn_only_book(route) {
                    if registered {
                        return Err(corrupt());
                    }
                    self.class(&model).ok_or_else(corrupt)?.registrant_bond.is_some()
                } else {
                    registered
                };
                let (cash, atoms) = reservations::balances(self, model, owner)?;
                json!({"ownerReservedSompi":cash.to_string(),"ownerReservedModelAtoms":atoms.to_string(),"status":"open","model":model,"owner":owner,"period":period,"buy":buy,"tick":tick,
                    "lots":lots,"maxFeeSompi":max_fee,"expiresMs":expires,"deadlineDaa":deadline,"registered":registered})
            }
            (None, Some(raw), None) => {
                let (block, tx): (Hash64, Hash64) = borsh::from_slice(raw).map_err(|_| corrupt())?;
                json!({"status":"cancelled","block":block,"cancelTransaction":tx})
            }
            (None, None, Some(raw)) => {
                let ((receipt, owner, buy), (lots, filled, sompi, atoms)): Outcome = borsh::from_slice(raw).map_err(|_| corrupt())?;
                let close = route.aux.get(&(TABLE, index(CLOSE, receipt))).ok_or_else(corrupt)?;
                let ((block, model, period, root), (price, matched, pool, burn, creator), fills): Receipt =
                    borsh::from_slice(close).map_err(|_| corrupt())?;
                if receipt_id(block, model, period, root) != receipt || filled > lots || (buy && atoms != 0) || (!buy && sompi != 0) {
                    return Err(corrupt());
                }
                json!({"status":"closed","owner":owner,"buy":buy,"lots":lots,"filledLots":filled,
                    "releasedSompi":sompi,"releasedAtoms":atoms.to_string(),"clearing":{
                        "receipt":receipt,"block":block,"model":model,"period":period,"priceSompi":price,
                        "crossedLots":matched,"poolLots":pool,"burnSompi":burn,"creatorSompi":creator,
                        "inputRoot":root,"fillsRoot":fills}})
            }
            _ => return Err(corrupt()),
        })
    }
}
