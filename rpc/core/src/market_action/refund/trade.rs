//! Read-only identities of move-indexed MOE3 payouts. Refund keys are
//! separate even when a later cancellation pays the same buyer.
use super::*;
use kaspa_consensus_core::{
    palw_fork_choice_rule_e_leaf_v3::{PALW_FORK_CHOICE_LEAF_V3_LEN, PalwCommittedOpeningV2 as Opening},
    palw_model_market_v1::moe3::trade::Creator,
    palw_state_v2::{PALW_STATE_V2_DOMAIN_MODEL_PAYOUT, PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX},
};
use payment::Request;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind::{InvalidData, WouldBlock},
};

pub const VIEW: &str = "moe3-trade-origin-v1";
pub const PLACEMENT: &str = "moe3-trade-placement-v1";
pub const PAYMENT: &str = "moe3-trade-payment-v1";
pub const MAX_BYTES: usize = 96 * 1024;
// Local work bound. Require the complete set of expected distributions
// for this owner, including those that do not involve the queried order.
const MOVES: u32 = 4096;
const SHARES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Leg {
    Improvement,
    Sale,
    Auction,
}
impl Leg {
    pub fn name(self) -> &'static str {
        match self {
            Self::Improvement => "moe3-clob-improvement",
            Self::Sale => "moe3-clob-sell",
            Self::Auction => "moe3-batch-sell",
        }
    }
}

// Mirror the public ledger layout of moe3_order::model_payout_key using
// the native domain and prefix. Pin the encoding against the public
// sell and creator helpers in regression tests.
fn payout(daa: u64, ordinal: u32, model: Hash64, holder: Hash64, leg: &[u8]) -> Hash64 {
    let mut bytes = Vec::with_capacity(172);
    bytes.extend_from_slice(model.as_byte_slice());
    bytes.extend_from_slice(holder.as_byte_slice());
    bytes.extend_from_slice(&daa.to_le_bytes());
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    bytes.extend_from_slice(leg);
    let mut key = kaspa_hashes::blake2b_512_keyed(PALW_STATE_V2_DOMAIN_MODEL_PAYOUT, &bytes).as_bytes();
    key[0] = PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX;
    Hash64::from_bytes(key)
}

#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Distribution {
    // The clearing receipt or incoming continuous order, never the
    // transaction ID of a different maker in the same distribution.
    pub event: Hash64,
    pub sequence: u64,
    pub ordinal: u32,
    pub amount: u64,
    // Continuous components are net. At auction the fees are charged
    // once on the owner's total gross, so no arbitrary floor per order.
    pub orders: BTreeMap<Hash64, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Origin {
    pub request: Request,
    pub epoch: u64,
    pub generation: u64,
    pub daa: u64,
    pub parent: Hash64,
    pub before: Hash64,
    pub after: Hash64,
    before_leaf: Vec<u8>,
    after_leaf: Vec<u8>,
    pub model: Hash64,
    pub owner: Hash64,
    pub leg: Leg,
    pub rows: Vec<Distribution>,
}

fn n(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
fn id(v: &Value) -> Option<Hash64> {
    v.as_str()?.parse().ok().filter(|x| *x != Hash64::default())
}

/// Compute the buyer's *original* cash release even if the residual has
/// since expired or was cancelled. Resting maker fills are at its limit.
pub fn release(row: &Value) -> Option<(u64, u64)> {
    let improved = n(&row["priceImprovementSompi"])?;
    let stopped = if row["status"] == "self-match-prevented" {
        n(&row["tick"])?.checked_mul(100)?.checked_mul(n(&row["unfilledLots"])?)?
    } else {
        0
    };
    let total = improved.checked_add(stopped)?;
    if row["buy"] != true
        || !row["fills"].is_array()
        || total == 0
        || (!matches!(row["status"].as_str(), Some("cancelled" | "expired")) && n(&row["releasedSompi"])? != total)
    {
        return None;
    }
    Some((improved, stopped))
}

impl Origin {
    pub fn commitments(&self) -> (Hash64, Hash64) {
        let root = |leaf, inner_root| Opening { leaf, inner_root }.committed_root();
        (root(self.before_leaf.clone(), self.before), root(self.after_leaf.clone(), self.after))
    }
    pub fn key(&self, ordinal: u32) -> Hash64 {
        let holder = if self.leg == Leg::Improvement { self.request.transaction } else { self.owner };
        payout(self.daa, ordinal, self.model, holder, self.leg.name().as_bytes())
    }

    pub fn encode(&self) -> io::Result<Value> {
        let bytes = borsh::to_vec(self)?;
        if bytes.len() > MAX_BYTES / 2 {
            return Err(WouldBlock.into());
        }
        Ok(json!({"kind":VIEW,"origin":hex::encode(bytes)}))
    }
    pub fn decode(doc: &Value) -> io::Result<Self> {
        let raw = doc["origin"].as_str().ok_or(InvalidData)?;
        if raw.len() > MAX_BYTES {
            return Err(InvalidData.into());
        }
        let decoded: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidData)?)?;
        if decoded.encode()? != *doc || !decoded.valid() {
            return Err(InvalidData.into());
        }
        Ok(decoded)
    }

    pub fn new(
        request: Request,
        epoch: u64,
        generation: u64,
        daa: u64,
        parent: Hash64,
        before: Opening,
        after: Opening,
        model: Hash64,
        owner: Hash64,
        leg: Leg,
        rows: Vec<Distribution>,
        prior: &BTreeSet<Hash64>,
        state: &PalwChainStateV2,
    ) -> io::Result<Self> {
        let mut result = Self {
            request,
            epoch,
            generation,
            daa,
            parent,
            before: before.inner_root,
            after: after.inner_root,
            before_leaf: before.leaf,
            after_leaf: after.leaf,
            model,
            owner,
            leg,
            rows,
        };
        if result.rows.is_empty() || result.rows.iter().map(|r| r.orders.len()).sum::<usize>() > SHARES {
            return Err(WouldBlock.into());
        }
        let found = (0..MOVES)
            .filter_map(|ordinal| {
                let key = result.key(ordinal);
                state.pending_payout(&key).copied().map(|row| (ordinal, key, row))
            })
            .collect::<Vec<_>>();
        result.bind(prior, &found)?;
        Ok(result)
    }

    fn bind(&mut self, prior: &BTreeSet<Hash64>, found: &[(u32, Hash64, PalwPayoutV2)]) -> io::Result<()> {
        if found.len() != self.rows.len() {
            return Err(WouldBlock.into());
        }
        for (i, &(ordinal, key, row)) in found.iter().enumerate() {
            if key != self.key(ordinal) || prior.contains(&key) || row.payload != self.owner || row.amount != self.rows[i].amount
            {
                return Err(InvalidData.into());
            }
            self.rows[i].ordinal = ordinal;
        }
        if !self.valid() {
            return Err(InvalidData.into());
        }
        Ok(())
    }

    fn valid(&self) -> bool {
        let zero = Hash64::default();
        if self.rows.is_empty()
            || self.rows.iter().map(|r| r.orders.len()).sum::<usize>() > SHARES
            || self.before_leaf.len() > PALW_FORK_CHOICE_LEAF_V3_LEN
            || self.after_leaf.len() > PALW_FORK_CHOICE_LEAF_V3_LEN
            || self.parent == self.request.start
            || [self.parent, self.owner, self.model, self.before, self.after].contains(&zero)
            || self.leg != Leg::Sale && self.rows.len() != 1
            || self.rows.windows(2).any(|w| w[0].ordinal >= w[1].ordinal || w[0].sequence >= w[1].sequence)
            || !self.rows.iter().any(|r| r.orders.contains_key(&self.request.transaction))
        {
            return false;
        }
        let mut seen = BTreeSet::new();
        self.rows.iter().all(|r| {
            let Some(sum) = r.orders.values().try_fold(0u64, |t, &a| t.checked_add(a)) else { return false };
            if r.event == zero
                || !seen.insert(r.event)
                || r.ordinal >= MOVES
                || r.amount == 0
                || r.orders.contains_key(&zero)
                || r.orders.values().any(|&x| x == 0)
            {
                return false;
            }
            match self.leg {
                Leg::Improvement => r.event == self.request.transaction && r.orders.len() == 1 && r.amount == sum,
                Leg::Sale => r.amount == sum,
                Leg::Auction => {
                    [Creator::Genesis, Creator::LegacyRegistered].into_iter().any(|rate| rate.fees(sum).net == r.amount)
                }
            }
        })
    }

    // Compare every component belonging to this order at this block to
    // the independent canonical settlement read. No payment is inferred
    // from the owner's balance or from a single equal output.
    pub fn matches(&self, row: &Value) -> bool {
        let q = self.request;
        if !self.valid()
            || id(&row["orderId"]) != Some(q.transaction)
            || id(&row["model"]) != Some(self.model)
            || id(&row["owner"]) != Some(self.owner)
            || row["buy"] != (self.leg == Leg::Improvement)
        {
            return false;
        }
        let first = &self.rows[0];
        match self.leg {
            Leg::Improvement => {
                release(row).and_then(|(a, b)| a.checked_add(b)) == Some(first.amount)
                    && n(&row["priority"]) == Some(first.sequence)
            }
            Leg::Auction => {
                row["status"] == "closed"
                    && id(&row["clearing"]["block"]) == Some(q.start)
                    && id(&row["clearing"]["receipt"]) == Some(first.event)
                    && n(&row["clearing"]["period"]) == Some(first.sequence)
                    && n(&row["grossSompi"]) == first.orders.get(&q.transaction).copied()
                    && (first.orders.len() > 1
                        || row["sellerNetSompi"].is_null()
                        || n(&row["sellerNetSompi"]) == Some(first.amount))
            }
            Leg::Sale => {
                let Some(fills) = row["fills"].as_array() else { return false };
                if row["fillsTruncated"] == true {
                    return false;
                }
                let mut expected = BTreeMap::new();
                for fill in fills.iter().filter(|f| id(&f["block"]) == Some(q.start)) {
                    let (Some(event), Some(seq), Some(amount)) =
                        (id(&fill["taker"]), n(&fill["tradeSequence"]), n(&fill["sellerNetSompi"]))
                    else {
                        return false;
                    };
                    let total = expected.entry((seq, event)).or_insert(0u64);
                    let Some(value) = total.checked_add(amount) else { return false };
                    *total = value;
                }
                !expected.is_empty()
                    && expected
                        == self
                            .rows
                            .iter()
                            .filter_map(|r| Some(((r.sequence, r.event), *r.orders.get(&q.transaction)?)))
                            .collect::<BTreeMap<_, _>>()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_order::{order_creator_keys, sell_payout_key};
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn source() -> Origin {
        Origin {
            request: Request { tip: h(10), start: h(11), transaction: h(1) },
            epoch: 7,
            generation: 8,
            daa: 9007199254740993,
            parent: h(12),
            before: h(13),
            after: h(14),
            before_leaf: vec![],
            after_leaf: vec![],
            model: h(2),
            owner: h(3),
            leg: Leg::Sale,
            rows: vec![
                Distribution {
                    event: h(5),
                    sequence: 9,
                    ordinal: 0,
                    amount: 100,
                    orders: BTreeMap::from([(h(1), 40), (h(4), 60)]),
                },
                Distribution { event: h(6), sequence: 10, ordinal: 0, amount: 100, orders: BTreeMap::from([(h(1), 100)]) },
            ],
        }
    }

    #[test]
    fn payment_layout_tracks_native_sell_and_creator_keys() {
        let s = source();
        for ordinal in [0, 1, 4095, u32::MAX] {
            let key = |leg: &[u8]| payout(s.daa, ordinal, s.model, s.owner, leg);
            assert_eq!(key(b"moe3-sell"), sell_payout_key(s.daa, ordinal, &s.model, &s.owner));
            assert_eq!(
                [key(b"moe3-trade-owner"), key(b"moe3-trade-contributor")],
                order_creator_keys(s.daa, ordinal, &s.model, &s.owner)
            );
            assert_ne!(s.key(ordinal), key(b"moe3-batch-sell"));
        }
    }

    #[test]
    fn same_value_owner_distributions_require_all_new_keys_and_exact_taker_shares() {
        let mut s = source();
        let row = PalwPayoutV2 { payload: h(3), amount: 100 };
        let mut found = [(3, s.key(3), row), (7, s.key(7), row)];
        let empty = BTreeSet::new();
        assert!(s.clone().bind(&empty, &found[..1]).is_err());
        assert!(s.clone().bind(&BTreeSet::from([s.key(7)]), &found).is_err());
        assert!(s.clone().bind(&empty, &[found[1], found[0]]).is_err());
        s.bind(&empty, &found).unwrap();
        assert_eq!(Origin::decode(&s.encode().unwrap()).unwrap(), s);
        found[0].2.payload = h(4);
        assert!(s.clone().bind(&empty, &found).is_err());
        found[0].2 = row;
        found[0].1 = s.key(4);
        assert!(s.clone().bind(&empty, &found).is_err());
        let receipt = json!({"orderId":h(1),"model":h(2),"owner":h(3),"buy":false,"fills":[
            {"block":h(11),"taker":h(5),"tradeSequence":"9","sellerNetSompi":"40"},
            {"block":h(11),"taker":h(6),"tradeSequence":"10","sellerNetSompi":"100"}]});
        assert!(s.matches(&receipt));
        for (path, value) in [
            ("/owner", json!(h(8))),
            ("/fills/0/block", json!(h(10))),
            ("/fills/0/sellerNetSompi", json!("100")),
            ("/fills/0/taker", json!(h(6))),
        ] {
            let mut other = receipt.clone();
            *other.pointer_mut(path).unwrap() = value;
            assert!(!s.matches(&other));
        }
    }

    #[test]
    fn auction_fee_is_charged_once_and_buyer_release_excludes_later_refunds() {
        let mut s = source();
        s.leg = Leg::Auction;
        s.rows.truncate(1);
        s.rows[0].orders = BTreeMap::from([(h(1), 95), (h(4), 95)]);
        s.rows[0].amount = 181;
        let receipt = json!({"orderId":h(1),"model":h(2),"owner":h(3),"buy":false,"status":"closed",
            "clearing":{"block":h(11),"receipt":h(5),"period":"9"},"grossSompi":"95"});
        assert!(s.matches(&receipt));
        s.rows[0].amount = 182;
        assert!(!s.matches(&receipt));
        let mut bid = json!({"buy":true,"fills":[],"status":"self-match-prevented","tick":3,"unfilledLots":"2","priceImprovementSompi":"50","releasedSompi":650});
        assert_eq!(release(&bid), Some((50, 600)));
        bid["releasedSompi"] = json!(651);
        assert_eq!(release(&bid), None);
        for status in ["expired", "cancelled"] {
            bid["status"] = json!(status);
            assert_eq!(release(&bid), Some((50, 0)));
        }
    }
}
