//! A terminal order and the newly queued refund in its selected transition.
//! Listing cancellations retain no terms. Reopen the predecessor or both
//! accepted packets when placement and cancellation share a transition.
use super::*;
use kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::{PALW_FORK_CHOICE_LEAF_V3_LEN, PalwCommittedOpeningV2 as Opening};
use payment::{Position, Request};
use std::io::ErrorKind::{InvalidData, WouldBlock};

pub const EXPIRY_VIEW: &str = "moe3-order-expiry-v1";

/// Search results are hints. The candidate must be reopened as an
/// actual adjacent state transition by the origin reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ExpiryPage {
    pub request: Request,
    pub epoch: u64,
    pub generation: u64,
    pub block: Hash64,
    pub found: bool,
}

impl ExpiryPage {
    pub fn encode(self) -> io::Result<Value> {
        self.named(false)
    }
    pub fn named(self, placement: bool) -> io::Result<Value> {
        Ok(json!({"kind":if placement {super::trade::PLACEMENT} else {EXPIRY_VIEW},"page":hex::encode(borsh::to_vec(&self)?)}))
    }
    pub fn decode(doc: &Value) -> io::Result<Self> {
        Self::decode_named(doc, false)
    }
    pub fn decode_named(doc: &Value, placement: bool) -> io::Result<Self> {
        let raw = doc["page"].as_str().ok_or(InvalidData)?;
        if raw.len() != 546 {
            return Err(InvalidData.into());
        }
        let page: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidData)?)?;
        if page.named(placement)? != *doc || page.block == Hash64::default() || !page.found && page.block == page.request.start {
            return Err(InvalidData.into());
        }
        Ok(page)
    }
}

pub const VIEW: &str = "moe3-order-refund-origin-v1";

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Origin {
    pub request: Request,
    pub epoch: u64,
    pub generation: u64,
    pub parent: Hash64,
    pub before: Hash64,
    pub after: Hash64,
    before_leaf: Vec<u8>,
    after_leaf: Vec<u8>,
    pub event: Hash64,
    pub model: Hash64,
    pub owner: Hash64,
    pub buy: bool,
    pub tick: u64,
    pub lots: u64,
    pub amount: u64,
    pub deferred: bool,
    pub expiry: Option<(u64, u64, u64)>,
}

fn n(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn id(v: &Value) -> Option<Hash64> {
    v.as_str()?.parse().ok().filter(|h| *h != Hash64::default())
}

fn queue_stage(
    queued: Option<(PalwPayoutV2, Position)>,
    order: Hash64,
    owner: Hash64,
    buy: bool,
    amount: u64,
    blue: u64,
) -> io::Result<bool> {
    match queued {
        None if !buy && amount == 0 => Ok(false),
        Some((p, pos)) if buy && amount > 0 && p.payload == owner && p.amount == amount => match pos {
            Position::Deferred(at) if at == blue => Ok(true),
            Position::Queued => Ok(false),
            // Equal refunds to the same owner can share a drain. Only the
            // original order's key can bind this row to that drain.
            Position::Payable(prefix)
                if prefix.len() <= kaspa_consensus_core::palw_state_v2::PALW_V2_MAX_PAYOUTS_PER_BLOCK
                    && prefix.windows(2).all(|w| w[0].0 < w[1].0)
                    && prefix.contains(&(palw_model_refund_payout_key_v1(&order), p)) =>
            {
                Ok(false)
            }
            _ => Err(InvalidData.into()),
        },
        _ => Err(InvalidData.into()),
    }
}

impl Origin {
    pub fn commitments(&self) -> (Hash64, Hash64) {
        let open = |leaf, inner_root| Opening { leaf, inner_root }.committed_root();
        (open(self.before_leaf.clone(), self.before), open(self.after_leaf.clone(), self.after))
    }

    pub fn encode(&self) -> io::Result<Value> {
        Ok(json!({"kind": VIEW, "origin": hex::encode(borsh::to_vec(self)?)}))
    }

    pub fn decode(doc: &Value) -> io::Result<Self> {
        let raw = doc["origin"].as_str().ok_or(InvalidData)?;
        if raw.len() > 3072 {
            return Err(InvalidData.into());
        }
        let origin: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidData)?)?;
        if origin.before_leaf.len() > PALW_FORK_CHOICE_LEAF_V3_LEN
            || origin.after_leaf.len() > PALW_FORK_CHOICE_LEAF_V3_LEN
            || origin.encode()? != *doc
        {
            return Err(InvalidData.into());
        }
        Ok(origin)
    }

    // Both the native numbers and the decimal-string wire projection
    // must reconcile with exactly the same retained terminal row.
    pub fn matches(&self, row: &Value) -> bool {
        let q = self.request;
        if [self.parent, self.before, self.after, self.owner, self.model, self.event].contains(&Hash64::default())
            || [q.tip, q.start, q.transaction].contains(&Hash64::default())
            || [q.start, q.tip].contains(&self.parent)
            || self.before == self.after
            || self.tick == 0
            || self.tick > u64::from(u32::MAX)
            || self.lots == 0
            || id(&row["orderId"]) != Some(q.transaction)
            || self.amount == 0 && self.deferred
        {
            return false;
        }
        let Some(unit) = self.tick.checked_mul(100) else { return false };
        let cost = |lots: u64| lots.checked_mul(unit);
        let Some(held) = cost(self.lots) else { return false };
        let same = row["buy"] == self.buy && id(&row["owner"]) == Some(self.owner) && id(&row["model"]) == Some(self.model);
        if (row["status"] == "expired") != self.expiry.is_some() {
            return false;
        }
        match row["status"].as_str() {
            Some("expired") => {
                same && self.buy
                    && self.event == q.start
                    && self.amount == held
                    && row["cancelBlock"].is_null()
                    && row["cancelTransaction"].is_null()
                    && n(&row["tick"]) == Some(self.tick)
                    && n(&row["unfilledLots"]) == Some(self.lots)
                    && n(&row["releasedSompi"]).and_then(|s| s.checked_sub(n(&row["priceImprovementSompi"])?)) == Some(held)
            }
            Some("cancelled") => {
                if id(&row["cancelBlock"]) != Some(q.start)
                    || id(&row["cancelTransaction"]) != Some(self.event)
                    || self.event == q.transaction
                    || self.amount != if self.buy { held } else { 0 }
                {
                    return false;
                }
                if row["releasedSompi"].is_null() {
                    return row.get("releasedSompi") == Some(&Value::Null)
                        && ["buy", "owner", "model", "fills"].iter().all(|key| row.get(*key).is_none())
                        && id(&row["block"]) == Some(q.start);
                }
                same && n(&row["tick"]) == Some(self.tick)
                    && n(&row["unfilledLots"]) == Some(self.lots)
                    && n(&row["releasedSompi"]).and_then(|s| s.checked_sub(n(&row["priceImprovementSompi"])?)) == Some(self.amount)
            }
            Some("closed") => {
                same && self.buy
                    && self.amount > 0
                    && id(&row["clearing"]["block"]) == Some(q.start)
                    && id(&row["clearing"]["receipt"]) == Some(self.event)
                    && n(&row["lots"]) == Some(self.lots)
                    && n(&row["releasedSompi"]) == Some(self.amount)
                    && n(&row["grossSompi"]).and_then(|s| s.checked_add(self.amount)) == Some(held)
                    && n(&row["unfilledLots"]).and_then(cost).and_then(|s| s.checked_add(n(&row["priceImprovementSompi"])?))
                        == Some(self.amount)
            }
            _ => false,
        }
    }

    /// The selected CANCEL record retains both identities. If the parent
    /// has no row, only the two authenticated, ordered listing packets can
    /// supply the original terms. Never use the replacement's new limits.
    pub fn from_listing_pair(
        request: Request,
        epoch: u64,
        generation: u64,
        parent: Hash64,
        before: Opening,
        after: Opening,
        row: &Value,
        queued: Option<(PalwPayoutV2, Position)>,
        blue: u64,
        opening: (Hash64, Order),
        closing: (Hash64, Order),
    ) -> io::Result<Self> {
        use kaspa_consensus_core::{
            palw_model_market_v1::moe3::auction::listing::ROUNDS, palw_state_v2::moe3_order::batch::venue::{ROUND_BASE,MARKET_1_ROUND_BASE},
        };
        let (owner, placed) = opening;
        let (sender, closed) = closing;
        let (Side::Limit { buy, period, tick, lots, nonce, .. } | Side::Replace { buy, period, tick, lots, nonce, .. }) = placed.side
        else {
            return Err(InvalidData.into());
        };
        let (target, round, next) = match closed.side {
            Side::Cancel { target, period, nonce } => (target, period, nonce),
            Side::Replace { target, buy: side, period, nonce, .. } if side == buy => (target, period, nonce),
            _ => return Err(InvalidData.into()),
        };
        if owner != sender
            || placed.bond.is_some()
            || closed.bond.is_some()
            || placed.model != closed.model
            || placed.genesis != closed.genesis
            || target != request.transaction
            || nonce >= next
            || next == u64::MAX
            || round != period
            || ![ROUND_BASE, MARKET_1_ROUND_BASE].into_iter().any(|base| (base..base + u64::from(ROUNDS)).contains(&period))
            || row["status"] != "cancelled"
            || !row["releasedSompi"].is_null()
        {
            return Err(InvalidData.into());
        }
        let tick = u64::from(tick);
        let amount = if buy { placed.side.deposit().ok_or(InvalidData)?.0 } else { 0 };
        let deferred = queue_stage(queued, request.transaction, owner, buy, amount, blue)?;
        let result = Self {
            request,
            epoch,
            generation,
            parent,
            before: before.inner_root,
            after: after.inner_root,
            before_leaf: before.leaf,
            after_leaf: after.leaf,
            event: id(&row["cancelTransaction"]).ok_or(InvalidData)?,
            model: placed.model,
            owner,
            buy,
            tick,
            lots,
            amount,
            deferred,
            expiry: None,
        };
        if !result.matches(row) {
            return Err(InvalidData.into());
        }
        Ok(result)
    }

    pub fn new(
        request: Request,
        epoch: u64,
        generation: u64,
        parent: Hash64,
        before: Opening,
        after: Opening,
        old: &Value,
        row: &Value,
        queued: Option<(PalwPayoutV2, Position)>,
        blue: u64,
        expiry_clock: Option<(u64, u64)>,
    ) -> io::Result<Self> {
        if old["status"] == "not-found" {
            return Err(WouldBlock.into());
        }
        let closed = row["status"] == "closed";
        // A continuous order retains its release and fills. A listing
        // cancellation keeps neither. They cannot change venues on close.
        let listing = closed || (row["status"] == "cancelled" && row["releasedSompi"].is_null());
        if !matches!(old["status"].as_str(), Some("open" | "partial" | "resting"))
            || listing != (old["status"] == "open")
            || id(&old["orderId"]) != Some(request.transaction)
        {
            return Err(InvalidData.into());
        }
        let buy = old["buy"].as_bool().ok_or(InvalidData)?;
        let tick = n(&old["tick"]).ok_or(InvalidData)?;
        let lots = n(&old["remainingLots"]).ok_or(InvalidData)?;
        let held = n(&old["heldSompi"]).ok_or(InvalidData)?;
        if Some(held) != if buy { tick.checked_mul(100).and_then(|unit| unit.checked_mul(lots)) } else { Some(0) } {
            return Err(InvalidData.into());
        }
        let owner = id(&old["owner"]).ok_or(InvalidData)?;
        let amount = if closed { n(&row["releasedSompi"]).ok_or(InvalidData)? } else { held };
        let deferred = queue_stage(queued, request.transaction, owner, buy, amount, blue)?;
        let expiry = if row["status"] == "expired" {
            let (daa, elapsed) = expiry_clock.ok_or(InvalidData)?;
            let deadline = n(&old["deadlineDaa"]).ok_or(InvalidData)?;
            let expires = n(&old["expiresMs"]).ok_or(InvalidData)?;
            if daa <= deadline && elapsed <= expires {
                return Err(InvalidData.into());
            }
            Some((deadline, expires, elapsed))
        } else {
            None
        };
        let event = if expiry.is_some() {
            request.start
        } else {
            id(if closed { &row["clearing"]["receipt"] } else { &row["cancelTransaction"] }).ok_or(InvalidData)?
        };
        let result = Self {
            request,
            epoch,
            generation,
            parent,
            before: before.inner_root,
            after: after.inner_root,
            before_leaf: before.leaf,
            after_leaf: after.leaf,
            event,
            model: id(&old["model"]).ok_or(InvalidData)?,
            owner,
            buy,
            tick,
            lots,
            amount,
            deferred,
            expiry,
        };
        if !result.matches(row) {
            return Err(InvalidData.into());
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn sample() -> (Origin, Value) {
        let request = Request { tip: h(1), start: h(2), transaction: h(3) };
        let data = Origin {
            request,
            epoch: 11,
            generation: 22,
            parent: h(4),
            before: h(5),
            after: h(6),
            before_leaf: vec![],
            after_leaf: vec![],
            event: h(7),
            model: h(8),
            owner: h(9),
            buy: true,
            tick: 10,
            lots: 3,
            amount: 3000,
            deferred: true,
            expiry: None,
        };
        let row = json!({"orderId":h(3),"status":"cancelled","cancelBlock":h(2),"cancelTransaction":h(7),"owner":h(9),
            "model":h(8),"buy":true,"tick":"10","unfilledLots":"3","releasedSompi":"3400","priceImprovementSompi":"400"});
        (data, row)
    }

    #[test]
    fn continuous_cancel_excludes_improvements_and_binds_original_order() {
        let (data, row) = sample();
        assert!(data.matches(&row));
        assert_eq!(Origin::decode(&data.encode().unwrap()).unwrap(), data);
        assert_eq!(data.commitments(), (h(5), h(6)));
        let mut other = data.clone();
        other.after_leaf = vec![1; PALW_FORK_CHOICE_LEAF_V3_LEN];
        assert_ne!(data.commitments(), other.commitments());
        other.after_leaf.push(2);
        assert!(Origin::decode(&other.encode().unwrap()).is_err());
        let old = json!({"orderId":h(3),"status":"partial","owner":h(9),"model":h(8),"buy":true,"tick":10,"remainingLots":3,"heldSompi":3000});
        let make = |old: &Value, payload, amount, score| {
            Origin::new(
                data.request,
                11,
                22,
                h(4),
                Opening { inner_root: h(5), leaf: vec![] },
                Opening { inner_root: h(6), leaf: vec![] },
                old,
                &row,
                Some((PalwPayoutV2 { payload, amount }, Position::Deferred(score))),
                12,
                None,
            )
        };
        assert_eq!(make(&old, h(9), 3000, 12).unwrap(), data);
        assert!(make(&old, h(9), 3400, 12).is_err());
        assert!(make(&old, h(9), 3000, 13).is_err());
        assert!(make(&old, h(7), 3000, 12).is_err());
        assert_eq!(make(&json!({"status":"not-found"}), h(9), 3000, 12).unwrap_err().kind(), WouldBlock);
        for (k, v) in [
            ("orderId", json!(h(7))),
            ("cancelTransaction", json!(h(3))),
            ("cancelBlock", json!(h(1))),
            ("priceImprovementSompi", json!("0")),
            ("unfilledLots", json!("4")),
        ] {
            let mut bad = row.clone();
            bad[k] = v;
            assert!(!data.matches(&bad))
        }
    }

    #[test]
    fn cancellation_cannot_switch_between_listing_and_continuous_terms() {
        let (data, continuous) = sample();
        let listing = json!({"orderId":h(3),"status":"cancelled","cancelBlock":h(2),"cancelTransaction":h(7),
            "block":h(2),"releasedSompi":null});
        let make = |status: &str, row: &Value| {
            let old = json!({"orderId":h(3),"status":status,"owner":h(9),"model":h(8),"buy":true,"tick":10,
                "remainingLots":3,"heldSompi":3000});
            Origin::new(
                data.request,
                11,
                22,
                h(4),
                Opening { inner_root: h(5), leaf: vec![] },
                Opening { inner_root: h(6), leaf: vec![] },
                &old,
                row,
                Some((PalwPayoutV2 { payload: h(9), amount: 3000 }, Position::Deferred(12))),
                12,
                None,
            )
        };
        assert_eq!(make("open", &listing).unwrap(), data);
        assert!(make("open", &continuous).is_err());
        for state in ["partial", "resting"] {
            assert!(make(state, &listing).is_err());
            assert!(make(state, &continuous).is_ok());
        }
        let mut mixed = listing.clone();
        mixed["owner"] = json!(h(9));
        assert!(!data.matches(&mixed));
        assert!(!(Origin { after: data.before, ..data.clone() }).matches(&listing));
        assert!(!(Origin { parent: data.request.tip, ..data.clone() }).matches(&listing));
    }

    #[test]
    fn equal_refund_to_one_owner_requires_the_original_order_in_the_drain() {
        let (data, _) = sample();
        let payout = PalwPayoutV2 { payload: data.owner, amount: data.amount };
        let key = palw_model_refund_payout_key_v1(&data.request.transaction);
        let other = palw_model_refund_payout_key_v1(&h(40));
        assert!(!queue_stage(None, data.request.transaction, data.owner, false, 0, 12).unwrap());
        assert!(queue_stage(Some((payout, Position::Queued)), data.request.transaction, data.owner, false, 0, 12).is_err());
        let check = |keys: Vec<Hash64>| {
            queue_stage(
                Some((payout, Position::Payable(keys.into_iter().map(|k| (k, payout)).collect()))),
                data.request.transaction,
                data.owner,
                true,
                data.amount,
                12,
            )
        };
        let mut keys = vec![key, other];
        keys.sort();
        assert!(!check(keys.clone()).unwrap());
        keys.reverse();
        assert!(check(keys).is_err());
        assert!(check(vec![other]).is_err());
        assert!(check(vec![key, key]).is_err());
    }

    #[test]
    fn expiry_needs_a_selected_edge_strictly_after_either_original_deadline() {
        let (data, mut row) = sample();
        row["status"] = json!("expired");
        row["cancelBlock"] = Value::Null;
        row["cancelTransaction"] = Value::Null;
        let old = json!({"orderId":h(3),"status":"partial","owner":h(9),"model":h(8),"buy":true,"tick":10,
            "remainingLots":3,"heldSompi":3000,"deadlineDaa":91,"expiresMs":200});
        let make = |clock| {
            Origin::new(
                data.request,
                11,
                22,
                h(4),
                Opening { inner_root: h(5), leaf: vec![] },
                Opening { inner_root: h(6), leaf: vec![] },
                &old,
                &row,
                Some((PalwPayoutV2 { payload: h(9), amount: 3000 }, Position::Deferred(12))),
                12,
                clock,
            )
        };
        assert!(make(None).is_err());
        assert!(make(Some((91, 200))).is_err());
        for clock in [(92, 200), (91, 201)] {
            let edge = make(Some(clock)).unwrap();
            assert_eq!(edge.event, data.request.start);
            assert!(edge.matches(&row));
            assert_eq!(edge.amount, 3000);
        }
        let page = ExpiryPage { request: data.request, epoch: 11, generation: 22, block: h(4), found: false };
        assert_eq!(ExpiryPage::decode(&page.encode().unwrap()).unwrap(), page);
        let stuck = ExpiryPage { block: data.request.start, ..page };
        assert!(ExpiryPage::decode(&stuck.encode().unwrap()).is_err());
    }

    #[test]
    fn auction_refunds_unfilled_and_improvement_once_in_one_row() {
        let (mut data, _) = sample();
        let cancel = json!({"orderId":h(3),"status":"cancelled","cancelBlock":h(2),"cancelTransaction":h(7),"block":h(2),
            "releasedSompi":null});
        assert!(data.matches(&cancel));
        let row = json!({"orderId":h(3),"status":"closed","clearing":{"receipt":h(7),"block":h(2)},"owner":h(9),
            "model":h(8),"buy":true,"lots":"3","unfilledLots":"1","grossSompi":"1600","releasedSompi":"1400","priceImprovementSompi":"400"});
        data.amount = 1400;
        assert!(data.matches(&row));
        assert!(!data.matches(&cancel));
        for amount in [0, 400, 1000, 1800, 3000] {
            assert!(!(Origin { amount, ..data.clone() }).matches(&row))
        }
        assert!(!(Origin { tick: u64::MAX, ..data.clone() }).matches(&row));
        assert!(!(Origin { event: h(5), ..data.clone() }).matches(&row));
    }

    #[test]
    fn same_block_listing_replacement_uses_only_the_superseded_terms() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, ROUND_BASE};
        let (data, _) = sample();
        let row = json!({"orderId":h(3),"status":"cancelled","cancelBlock":h(2),"cancelTransaction":h(7),"block":h(2),
            "releasedSompi":null});
        let packet = |side| Order { genesis: h(15), model: h(8), bond: None, deadline: 20, side };
        let open = |period| packet(Side::Limit { buy: true, period, tick: 10, lots: 3, max_fee: 3000, expires_ms: 100, nonce: 8 });
        let replace = |period, target, nonce| {
            packet(Side::Replace { buy: true, period, target, nonce, tick: 12, lots: 5, max_fee: 6000, expires_ms: 100 })
        };
        let check = |placed, closed, owner, amount| {
            Origin::from_listing_pair(
                data.request,
                11,
                22,
                h(4),
                Opening { inner_root: h(5), leaf: vec![] },
                Opening { inner_root: h(6), leaf: vec![] },
                &row,
                Some((PalwPayoutV2 { payload: h(9), amount }, Position::Deferred(12))),
                12,
                (h(9), placed),
                (owner, closed),
            )
        };
        let original = open(ROUND_BASE);
        let next = replace(ROUND_BASE, h(3), 9);
        assert_eq!(check(original, next, h(9), 3000).unwrap(), data);
        assert_eq!(check(original, packet(Side::Cancel { period: ROUND_BASE, target: h(3), nonce: 10 }), h(9), 3000).unwrap(), data);
        // Replacing a replacement releases the first replacement's deposit.
        let prior = packet(Side::Replace {
            buy: true,
            period: ROUND_BASE,
            target: h(13),
            nonce: 8,
            tick: 10,
            lots: 3,
            max_fee: 3000,
            expires_ms: 100,
        });
        assert_eq!(check(prior, next, h(9), 3000).unwrap(), data);
        assert!(check(prior, next, h(9), 6000).is_err());
        assert!(check(original, next, h(9), 6000).is_err());
        assert!(check(original, next, h(8), 3000).is_err());
        for invalid in [replace(ROUND_BASE, h(8), 9), replace(ROUND_BASE + 1, h(3), 9), replace(ROUND_BASE, h(3), 8)] {
            assert!(check(original, invalid, h(9), 3000).is_err());
        }
        assert!(check(open(CONTINUOUS), replace(CONTINUOUS, h(3), 9), h(9), 3000).is_err());
    }
}
