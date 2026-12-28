//! Read-only selected depth and wallet orders. No first-generation auction
//! list is exposed. No quote authorizes admission or movement of any asset.
use super::*;
use crate::market_order::Unique;
use kaspa_consensus_core::{
    palw_market_observation_v1::atoms,
    palw_model_market_v1::moe3::{
        auction::{
            Rules,
            listing::{LOCK_MS, RANDOM_MS, ROUND_MS, ROUNDS, SLOT_MS, SWITCH_MS},
        },
        trade::Creator,
    },
    palw_state_v2::moe3_order::batch::{
        Profile,
        venue::{CONTINUOUS, ROUND_BASE, signed_period},
    },
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod opening;

pub const BOOK_VIEW: &str = "moe3-owner-book-v1";

type Check<T> = Result<T, ()>;
fn check(ok: bool) -> Check<()> {
    ok.then_some(()).ok_or(())
}
fn number(v: &Value) -> Check<u64> {
    let s = v.as_str().ok_or(())?;
    s.parse::<u64>().ok().filter(|n| n.to_string() == s).ok_or(())
}
fn tick(v: &Value, limit: u32) -> Check<u32> {
    u32::try_from(number(v)?).ok().filter(|n| (1..=limit).contains(n)).ok_or(())
}
fn hash(v: &Value) -> Check<Hash64> {
    let s = v.as_str().ok_or(())?;
    s.parse::<Hash64>().ok().filter(|h| *h != Hash64::default() && h.to_string() == s).ok_or(())
}
fn qty(v: &Value) -> Check<u128> {
    atoms(v.as_str().ok_or(())?).map_err(|_| ())
}

fn depth(m: &Value, own: &Value, rules: Rules, reserved: u128) -> Check<()> {
    let levels = m["levels"].as_array().ok_or(())?;
    let orders = own.as_array().ok_or(())?;
    check(levels.len() <= rules.max_orders as usize && orders.len() <= rules.max_orders as usize)?;
    let mut amounts = BTreeMap::new();
    let mut last = None;
    let mut total = 0u64;
    let (mut bid, mut ask) = (None, None);
    for row in levels {
        let buy = row["buy"].as_bool().ok_or(())?;
        let price = tick(&row["tick"], rules.max_tick)?;
        let lots = number(&row["lots"])?;
        let key = (buy, price);
        check(row.as_object().is_some_and(|r| r.len() == 3) && lots > 0 && last.is_none_or(|k| k < key))?;
        last = Some(key);
        total = total.checked_add(lots).ok_or(())?;
        if buy {
            bid = Some(price);
        } else if ask.is_none() {
            ask = Some(price);
        }
        amounts.insert(key, lots);
    }
    check(
        total <= rules.max_lots
            && bid.zip(ask).is_none_or(|(b, a)| b < a)
            && m.get("bestBid") == Some(&json!(bid.map(|n| n.to_string())))
            && m.get("bestAsk") == Some(&json!(ask.map(|n| n.to_string()))),
    )?;
    let mut priorities = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut sells = 0u128;
    for row in orders {
        let price = tick(&row["tick"], rules.max_tick)?;
        let buy = row["buy"].as_bool().ok_or(())?;
        let left = number(&row["remainingLots"])?;
        let lots = number(&row["lots"])?;
        check(
            row.as_object().is_some_and(|o| o.len() == 11)
                && ids.insert(hash(&row["orderId"])?)
                && priorities.insert(number(&row["priority"])?)
                && 0 < left
                && left <= lots
                && lots <= rules.max_lots
                && number(&row["expiresMs"])? >= SWITCH_MS,
        )?;
        number(&row["maxFeeSompi"])?;
        number(&row["deadlineDaa"])?;
        let available = amounts.get_mut(&(buy, price)).ok_or(())?;
        *available = available.checked_sub(left).ok_or(())?;
        let cash = if buy { left.checked_mul(100 * u64::from(price)).ok_or(())? } else { 0 };
        let held = if buy { 0 } else { u128::from(left).checked_mul(rules.lot_atoms).ok_or(())? };
        check(number(&row["heldSompi"])? == cash && qty(&row["heldAtoms"])? == held)?;
        sells = sells.checked_add(held).ok_or(())?;
    }
    check(sells == reserved)
}

// The client verifies only the shape of the selected observation. No quote
// or outcome grants permission to submit an order. Supply proofs remain in
// the selected native history and are never supplied by a public viewer.
fn market_one(m: &Value, elapsed: u64) -> Check<()> {
    let control = m.get("auctionControl").ok_or(())?;
    let waiting = m["waitingForDraw"].as_bool().ok_or(())?;
    let outcome = control["outcome"].as_str().ok_or(())?;
    check(
        m["marketRules"] == "T13-MARKET-1"
            && m["burnOnly"] == true
            && control.as_object().is_some_and(|o| o.len() == 7)
            && number(&control["version"])? == 1
            && control["assigned"].is_boolean()
            && control["waiting"] == waiting
            && waiting == (outcome == "pending")
            && (elapsed >= SWITCH_MS) == (outcome == "continuous")
            && matches!(
                outcome,
                "open"
                    | "pending"
                    | "continue"
                    | "draw"
                    | "unassigned"
                    | "timeout"
                    | "conflict"
                    | "rejected"
                    | "last"
                    | "skipped"
                    | "continuous"
            ),
    )?;
    for key in ["boundary", "frozenAtMs", "decidedAtMs"] {
        let field = control.get(key).ok_or(())?;
        if !field.is_null() {
            let n = number(field)?;
            check(key != "boundary" || n < 10)?;
        }
    }
    if waiting {
        check(m["clockAllowsOrders"] == false && m["clockAllowsCancel"] == false && !control["boundary"].is_null())?;
    }
    Ok(())
}

fn auction(m: &Value, round: u64, elapsed: u64, opened: u64, rules: Rules, book: Option<Profile>) -> Check<()> {
    let start = round * ROUND_MS;
    let offset = elapsed - start;
    let cutoff = m.get("cutoffElapsedMs").ok_or(())?;
    let phase = if !cutoff.is_null() {
        let at = number(cutoff)?.checked_sub(start).ok_or(())?;
        check(at >= RANDOM_MS && at <= offset && (at - RANDOM_MS) % SLOT_MS == 0)?;
        "intake-closed"
    } else if offset >= LOCK_MS {
        "cancel-locked"
    } else {
        "open"
    };
    check(
        m["phase"] == phase
            && m["clockAllowsOrders"] == (phase != "intake-closed")
            && m["clockAllowsCancel"] == (phase == "open")
            && number(&m["signedPeriod"])? == signed_period(m["marketRules"] == "T13-MARKET-1", ROUND_BASE + round).ok_or(())?
            && number(&m["round"])? == round
            && number(&m["roundNumber"])? == round + 1
            && number(&m["closeMs"])? == opened.checked_add(start + ROUND_MS).ok_or(())?
            && ["levels", "bestBid", "bestAsk"].iter().all(|k| m.get(*k).is_none()),
    )?;
    let band = m["priceBand"].as_array().filter(|a| a.len() == 2).ok_or(())?;
    let low = tick(&band[0], rules.max_tick)?;
    let high = tick(&band[1], rules.max_tick)?;
    let reference = tick(&m["referenceTick"], rules.max_tick)?;
    check(low <= reference && reference <= high)?;
    let estimate = m.get("indication").ok_or(())?;
    if m["marketRules"] == "T13-MARKET-1" {
        let source = m.get("referenceClearingId").ok_or(())?;
        if !source.is_null() {
            hash(source)?;
            check(round > 0)?;
        }
        check(
            number(&m["indicationElapsedMs"])? == elapsed / 5000 * 5000
                && u64::from(low) == (u64::from(reference) * 95).div_ceil(100)
                && u64::from(high) == (u64::from(reference) * 105 / 100).min(rules.max_tick.into()),
        )?;
        // Suppressed and published no-match are distinct responses.
        if estimate.is_null() {
            return Ok(());
        }
    } else if let Some(p) = book {
        let l = p.listing.ok_or(())?;
        check((l.low, l.high, l.reference) == (low, high, reference))?;
    }
    check(estimate.as_object().is_some_and(|o| o.len() == 3))?;
    let lots = number(&estimate["lots"])?;
    check(lots <= rules.max_lots)?;
    if lots == 0 {
        return check(estimate.get("tick") == Some(&Value::Null) && estimate.get("priceSompi") == Some(&Value::Null));
    }
    let price = tick(&estimate["tick"], high)?;
    let amount = number(&estimate["priceSompi"])?;
    check(
        price >= low
            && [Creator::Genesis, Creator::LegacyRegistered]
                .into_iter()
                .any(|c| (m["burnOnly"] == false || c == Creator::Genesis) && amount == u64::from(price) * c.fees(100).net),
    )
}

fn market(doc: &Value, model: Hash64, reserved: u128, book: Option<Profile>) -> Check<()> {
    let m = doc.get("market").ok_or(())?;
    let orders = doc.get("continuousOrders").ok_or(())?;
    match doc["status"].as_str() {
        Some("inactive" | "not-listed" | "retired" | "safetyStop") => return check(m.is_null() && orders.is_null()),
        Some("provisional") => {}
        _ => return Err(()),
    }
    let rules = Rules {
        max_tick: u32::try_from(number(&m["maxTick"])?).map_err(|_| ())?,
        lot_atoms: qty(&m["lotAtoms"])?,
        max_orders: u32::try_from(number(&m["maxOrders"])?).map_err(|_| ())?,
        max_lots: number(&m["maxLots"])?,
    };
    rules.validate().map_err(|_| ())?;
    check(rules.max_orders <= 256 && book.is_none_or(|p| p.listing.is_some() && p.rules() == rules))?;
    let opened = number(&m["openedMs"])?;
    let elapsed = number(&m["elapsedMs"])?;
    let round = (elapsed / ROUND_MS).min(u64::from(ROUNDS));
    hash(&m["listingBlock"])?;
    check(
        hash(&m["model"])? == model
            && m["settlement"] == "provisional"
            && m["burnOnly"].is_boolean()
            && number(&m["switchMs"])? == opened.checked_add(SWITCH_MS).ok_or(())?
            && opened.checked_add(elapsed).is_some()
            && number(&m["settledRounds"])? == round,
    )?;
    // No unvalidated extension fields may carry an auction order list
    // through the display view. All required fields are checked below.
    let size = if m.get("marketRules").is_some() {
        market_one(m, elapsed)?;
        if elapsed < SWITCH_MS { 28 } else { 22 }
    } else if elapsed < SWITCH_MS {
        23
    } else {
        19
    };
    check(m.as_object().is_some_and(|o| o.len() == size))?;
    if elapsed < SWITCH_MS {
        check(orders.is_null())?;
        return auction(m, round, elapsed, opened, rules, book);
    }
    check(
        m["phase"] == "continuous"
            && number(&m["signedPeriod"])? == signed_period(m["marketRules"] == "T13-MARKET-1", CONTINUOUS).ok_or(())?
            && m["clockAllowsOrders"] == true
            && m["clockAllowsCancel"] == true
            && ["indication", "round", "roundNumber", "priceBand", "referenceTick", "closeMs", "cutoffElapsedMs"]
                .iter()
                .all(|k| m.get(*k).is_none()),
    )?;
    depth(m, orders, rules, reserved)
}

impl PositionPublication {
    /// Supply the already checked wallet account and its selected open-sell
    /// index. Caller must bracket with the same publication and read session.
    pub async fn owner_book(
        &self,
        client: &(impl RpcApi + ?Sized),
        owner: Hash64,
        account: &crate::GetMoe3PositionResponse,
        reserved: Option<u128>,
        params: Option<&Params>,
    ) -> RpcResult<Option<Value>> {
        let (Some((daa, _, generation)), Some(epoch), Some(reserved)) = (self.sample, self.node.epoch, reserved) else {
            return Ok(None);
        };
        let bad = || diagnostic(self.tip, true);
        let model = hash(&json!(account.model)).map_err(|_| bad())?;
        if owner == Hash64::default() || account.parent != self.tip.to_string() || params.is_some_and(|p| !self.matches_params(p)) {
            return Err(bad());
        }
        let request = GetPalwFenceScheduleRequest { view: BOOK_VIEW.into(), key: format!("{}/{model}/{owner}", self.tip) };
        let reply = match client.get_palw_fence_schedule(request).await {
            Err(RpcError::General(s) | RpcError::RpcSubsystem(s))
                if s.contains("unknown view 'moe3-owner-book-v1' (fence-schedule,") =>
            {
                return Ok(None);
            }
            other => other?,
        };
        if !reply.available || !reply.found || reply.now_daa != daa {
            return Err(diagnostic(self.tip, false));
        }
        if reply.view_json.len() > 512 * 1024 {
            return Err(bad());
        }
        let Unique(doc) = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        let canonical_id = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !doc.as_object().is_some_and(|o| o.len() == 17)
            || !canonical_id(&self.node.params)
            || !canonical_id(&self.node.schedule)
            || doc["kind"] != BOOK_VIEW
            || doc["model"] != account.model
            || doc["owner"] != owner.to_string()
            || doc["network"] != self.node.network.to_string()
            || doc["genesis"] != self.node.genesis
            || doc["consensusParamsId"] != self.node.params
            || doc["consensusScheduleId"] != self.node.schedule
            || doc["orderAuthorized"] != false
            || doc["externalWithdrawalAuthorized"] != false
        {
            return Err(bad());
        }
        if doc["selectedBlock"] != account.parent
            || doc["selectedRoot"] != account.root
            || doc["selectedDaa"] != daa.to_string()
            || doc["virtualGeneration"] != generation.to_string()
            || doc["importEpoch"] != epoch.to_string()
        {
            return Err(diagnostic(self.tip, false));
        }
        let local = params.and_then(|p| p.palw_market_book_at(daa));
        if params.is_some() && (local.and_then(|p| p.listing).is_none() != (doc["status"] == "inactive")) {
            return Err(bad());
        }
        if doc["status"] == "provisional"
            && params.is_some_and(|p| p.t13_market_1_at(daa) != (doc["market"]["marketRules"] == "T13-MARKET-1"))
        {
            return Err(bad());
        }
        market(&doc, model, reserved, local).map_err(|_| bad())?;
        Ok(Some(doc))
    }
}

/// Standalone SDK/wRPC display read. The HTTP/WS adapter must also fence
/// connection replacement and newer requests for the same wallet subject.
pub async fn read_owner_book(
    client: &(impl RpcApi + ?Sized),
    network: NetworkId,
    genesis: Hash64,
    model: Hash64,
    owner: Hash64,
) -> RpcResult<Value> {
    use crate::market_position::read_position;
    if [genesis, model, owner].contains(&Hash64::default()) {
        return Err(RpcError::Diagnostic(Box::new(RpcDiagnostic::new(
            DiagnosticCode::InvalidRequest,
            RetryClass::Never,
            "invalid owner book subject".into(),
        ))));
    }
    let tip = client.get_sink().await?.sink;
    let cut = PositionPublication::read(client, network, genesis, tip).await?;
    let q = crate::GetMoe3PositionRequest {
        parent: tip.to_string(),
        model: model.to_string(),
        owner: owner.to_string(),
        spender: owner.to_string(),
        bond_txid: String::new(),
        bond_index: 0,
    };
    let account = read_position(client, q.clone()).await?;
    let reserved = cut.wallet_open_sells(client, owner, &account).await?;
    let (board, opening) = cut.owner_book_with_opening(client, owner, &account, reserved, None).await?;
    let again = read_position(client, q).await?;
    if json!(account) != json!(again)
        || cut != PositionPublication::read(client, network, genesis, tip).await?
        || client.get_sink().await?.sink != tip
    {
        return Err(diagnostic(tip, false));
    }
    Ok(json!({"network":network.to_string(),"genesis":genesis,"model":model,"owner":owner,"selectedBlock":tip,
        "selectedDaa":cut.selected_daa().map(|n|n.to_string()),"selectedRoot":account.root,
        "importEpoch":cut.import_epoch().map(|n|n.to_string()),"virtualGeneration":cut.virtual_generation().map(|n|n.to_string()),
        "openSellAtoms":reserved.map(|n|n.to_string()),"selectedBook":board,"selectedListingOrigin":opening,"readOnly":true,
        "orderAuthorized":false,"externalWithdrawalAuthorized":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn selected() -> Value {
        let row = json!({"orderId":h(2),"buy":false,"tick":"50","lots":"5","remainingLots":"3","heldAtoms":"27021597764222979",
            "heldSompi":"0","priority":"9007199254740993","deadlineDaa":"51","expiresMs":"36001000","maxFeeSompi":"100"});
        json!({"status":"provisional","market":{"phase":"continuous","model":h(1),"listingBlock":h(7),
            "burnOnly":true,"settlement":"provisional","clockAllowsCancel":true,"clockAllowsOrders":true,
            "openedMs":"19","switchMs":"36000019","elapsedMs":"36000000","settledRounds":"40","signedPeriod":CONTINUOUS.to_string(),
            "maxOrders":"10","maxTick":"100","maxLots":"20","lotAtoms":"9007199254740993",
            "levels":[{"buy":false,"tick":"50","lots":"4"},{"buy":true,"tick":"40","lots":"8"}],
            "bestBid":"40","bestAsk":"50"},"continuousOrders":[row]})
    }
    #[test]
    fn owner_depth_matches_remaining_sells_and_never_attributes_another_maker() {
        let saved = selected();
        let check = |d: &Value| market(d, h(1), 27021597764222979, None);
        check(&saved).unwrap();
        for (key, v) in [
            ("/market/bestAsk", json!("51")),
            ("/market/bestBid", Value::Null),
            ("/market/levels/1/tick", json!("50")),
            ("/market/levels/0/lots", json!("2")),
            ("/continuousOrders/0/heldAtoms", json!("27021597764222980")),
            ("/continuousOrders/0/remainingLots", json!(3)),
            ("/continuousOrders/0/heldSompi", json!("1")),
            ("/market/settledRounds", json!("39")),
        ] {
            let mut d = saved.clone();
            *d.pointer_mut(key).unwrap() = v;
            assert!(check(&d).is_err());
        }
        let mut d = saved.clone();
        d["continuousOrders"] = json!([]);
        assert!(check(&d).is_err());
        market(&d, h(1), 0, None).unwrap();
        d["continuousOrders"] = Value::Null;
        assert!(market(&d, h(1), 0, None).is_err());
    }
    #[test]
    fn auction_is_indicative_and_cannot_carry_continuous_depth_or_private_orders() {
        let mut doc = selected();
        let m = doc["market"].as_object_mut().unwrap();
        for key in ["bestBid", "bestAsk", "levels"] {
            m.remove(key);
        }
        m.extend(
            json!({"phase":"cancel-locked","clockAllowsCancel":false,"elapsedMs":"600000","settledRounds":"0",
            "signedPeriod":ROUND_BASE.to_string(),"round":"0","roundNumber":"1","closeMs":"900019","cutoffElapsedMs":null,
            "referenceTick":"50","priceBand":["30","70"],"indication":{"tick":null,"priceSompi":null,"lots":"0"}})
            .as_object()
            .unwrap()
            .clone(),
        );
        assert!(market(&doc, h(1), 0, None).is_err());
        doc["continuousOrders"] = Value::Null;
        market(&doc, h(1), 0, None).unwrap();
        doc["market"]["orders"] = json!([]);
        assert!(market(&doc, h(1), 0, None).is_err());
        doc["market"].as_object_mut().unwrap().remove("orders");
        doc["market"]["levels"] = json!([]);
        assert!(market(&doc, h(1), 0, None).is_err());
        doc["market"].as_object_mut().unwrap().remove("levels");
        doc["market"]["indication"]["lots"] = json!("1");
        assert!(market(&doc, h(1), 0, None).is_err());
    }

    #[test]
    fn market_one_aggregate_keeps_suppression_distinct_from_no_match() {
        let mut doc = selected();
        doc["continuousOrders"] = Value::Null;
        let m = doc["market"].as_object_mut().unwrap();
        for key in ["levels", "bestBid", "bestAsk"] {
            m.remove(key);
        }
        m.extend(json!({"phase":"cancel-locked","clockAllowsCancel":false,"elapsedMs":"604999","settledRounds":"0",
            "signedPeriod":signed_period(true,ROUND_BASE).unwrap().to_string(),"round":"0","roundNumber":"1","closeMs":"900019","cutoffElapsedMs":null,
            "referenceTick":"50","priceBand":["48","52"],"indication":null,"marketRules":"T13-MARKET-1",
            "referenceClearingId":null,"indicationElapsedMs":"600000","waitingForDraw":false,
            "auctionControl":{"version":"1","assigned":true,"waiting":false,"outcome":"open","boundary":null,"frozenAtMs":null,"decidedAtMs":null}})
            .as_object().unwrap().clone());
        market(&doc, h(1), 0, None).unwrap();
        doc["market"]["indication"] = json!({"tick":null,"priceSompi":null,"lots":"0"});
        market(&doc, h(1), 0, None).unwrap();
        doc["market"]["indication"] = json!({"tick":"52","priceSompi":"4940","lots":"4"});
        market(&doc, h(1), 0, None).unwrap();
        for (path, v) in [
            ("/market/priceBand/0", json!("47")),
            ("/market/signedPeriod", json!(ROUND_BASE.to_string())),
            ("/market/indicationElapsedMs", json!("605000")),
            ("/market/indication/lots", json!("0")),
            ("/market/waitingForDraw", json!(true)),
            ("/market/auctionControl/boundary", json!("10")),
            ("/market/referenceClearingId", json!(h(4))),
        ] {
            let mut bad = doc.clone();
            *bad.pointer_mut(path).unwrap() = v;
            assert!(market(&bad, h(1), 0, None).is_err());
        }
        doc["market"]["auctionControl"]["orders"] = json!([]);
        assert!(market(&doc, h(1), 0, None).is_err());
    }
}
