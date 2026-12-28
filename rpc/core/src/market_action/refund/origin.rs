//! A terminal order and the newly queued refund in its selected transition.
//! Listing cancellations retain no terms, so the predecessor is required.
use super::*;
use kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::{PALW_FORK_CHOICE_LEAF_V3_LEN, PalwCommittedOpeningV2 as Opening};
use payment::{Position, Request};
use std::io::ErrorKind::{InvalidData, WouldBlock};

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
}

fn n(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn id(v: &Value) -> Option<Hash64> {
    v.as_str()?.parse().ok().filter(|h| *h != Hash64::default())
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
            || self.parent == q.start
            || self.tick == 0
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
        match row["status"].as_str() {
            Some("cancelled") => {
                if id(&row["cancelBlock"]) != Some(q.start)
                    || id(&row["cancelTransaction"]) != Some(self.event)
                    || self.event == q.transaction
                    || self.amount != if self.buy { held } else { 0 }
                {
                    return false;
                }
                if row["releasedSompi"].is_null() {
                    return row["buy"].is_null() && id(&row["block"]) == Some(q.start);
                }
                same && n(&row["tick"]) == Some(self.tick)
                    && n(&row["unfilledLots"]) == Some(self.lots)
                    && n(&row["releasedSompi"]).and_then(|s| s.checked_sub(n(&row["priceImprovementSompi"])?))
                        == Some(self.amount)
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
    ) -> io::Result<Self> {
        if old["status"] == "not-found" {
            return Err(WouldBlock.into());
        }
        let closed = row["status"] == "closed";
        if !matches!(old["status"].as_str(), Some("open" | "partial" | "resting"))
            || closed && old["status"] != "open"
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
        let deferred = match queued {
            None if !buy => false,
            Some((p, pos)) if buy && amount > 0 && p.payload == owner && p.amount == amount => {
                if let Position::Deferred(at) = pos {
                    if at != blue {
                        return Err(InvalidData.into());
                    }
                    true
                } else {
                    false
                }
            }
            _ => return Err(InvalidData.into()),
        };
        let event = id(if closed { &row["clearing"]["receipt"] } else { &row["cancelTransaction"] }).ok_or(InvalidData)?;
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
}
