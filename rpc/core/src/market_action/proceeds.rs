//! One seller credit (possibly for multiple orders) or one incoming bid
//! release. This endpoint locates the obligation, not a spendable output.
use super::*;
use kaspa_consensus_core::{
    palw_fork_choice_rule_e_leaf_v3::{PALW_FORK_CHOICE_LEAF_V3_LEN, PalwCommittedOpeningV2 as Opening},
    palw_state_v2::moe3_order::batch::settlement::{Leg, Payment},
};
use refund::payment::ProceedsRequest;
use serde_json::{Value, json};

pub const VIEW: &str = "moe3-market-proceeds-origin-v1";
const TAG: [u8; 8] = *b"MOE3ORG1";
pub const MAX_JSON: usize = 65536;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Request {
    pub tip: Hash64,
    pub block: Hash64,
    pub order: Hash64,
    pub leg: Leg,
}

impl Request {
    pub fn encode(self) -> io::Result<String> {
        if [self.tip, self.block, self.order].contains(&Hash64::default())
            || matches!(self.leg, Leg::Continuous { taker } if taker == Hash64::default())
        {
            return Err(InvalidInput.into());
        }
        Ok(hex::encode(borsh::to_vec(&(TAG, self))?))
    }

    pub fn decode(key: &str) -> io::Result<Self> {
        if !matches!(key.len(), 402 | 530) {
            return Err(InvalidInput.into());
        }
        let (tag, q): ([u8; 8], Self) = borsh::from_slice(&hex::decode(key).map_err(|_| InvalidInput)?)?;
        if tag != TAG || q.encode()? != key {
            return Err(InvalidInput.into());
        }
        Ok(q)
    }
}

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
    pub payment: Payment,
}

impl Origin {
    pub fn new(
        request: Request,
        epoch: u64,
        generation: u64,
        parent: Hash64,
        before: Opening,
        after: Opening,
        payment: Payment,
    ) -> io::Result<Self> {
        let result = Self {
            request,
            epoch,
            generation,
            parent,
            before: before.inner_root,
            after: after.inner_root,
            before_leaf: before.leaf,
            after_leaf: after.leaf,
            payment,
        };
        result.check()?;
        Ok(result)
    }

    fn check(&self) -> io::Result<()> {
        self.request.encode()?;
        if self.before_leaf.len() > PALW_FORK_CHOICE_LEAF_V3_LEN
            || self.after_leaf.len() > PALW_FORK_CHOICE_LEAF_V3_LEN
            || [self.parent, self.before, self.after].contains(&Hash64::default())
            || [self.request.tip, self.request.block].contains(&self.parent)
            || self.before == self.after
            || self.payment.block != self.request.block
            || self.payment.leg != self.request.leg
            || !self.payment.matches(self.request.order)
        {
            return Err(InvalidInput.into());
        }
        Ok(())
    }

    pub fn commitments(&self) -> (Hash64, Hash64) {
        let open = |leaf, inner_root| Opening { leaf, inner_root }.committed_root();
        (open(self.before_leaf.clone(), self.before), open(self.after_leaf.clone(), self.after))
    }

    pub fn first_page(&self) -> ProceedsRequest {
        ProceedsRequest { tip: self.request.tip, start: self.request.block, key: self.payment.key }
    }

    pub fn encode(&self) -> io::Result<Value> {
        self.check()?;
        let raw = hex::encode(borsh::to_vec(&(TAG, self))?);
        if raw.len() > MAX_JSON - 128 {
            return Err(InvalidInput.into());
        }
        Ok(json!({"kind":VIEW,"origin":raw}))
    }

    pub fn decode(doc: &Value) -> io::Result<Self> {
        let raw = doc["origin"].as_str().ok_or(InvalidInput)?;
        if doc["kind"] != VIEW || raw.len() > MAX_JSON - 128 {
            return Err(InvalidInput.into());
        }
        let (tag, origin): ([u8; 8], Self) = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if tag != TAG || origin.encode()? != *doc {
            return Err(InvalidInput.into());
        }
        Ok(origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_origin_binds_exact_leg_and_taker() {
        let h = Hash64::from_u64_word;
        for leg in [Leg::Auction, Leg::Improvement, Leg::Continuous { taker: h(4) }] {
            let q = Request { tip: h(1), block: h(2), order: h(3), leg };
            let encoded = q.encode().unwrap();
            assert_eq!(Request::decode(&encoded).unwrap(), q);
            assert!(Request::decode(&format!("{encoded}00")).is_err());
            assert!(Request::decode(&encoded[..402.min(encoded.len() - 2)]).is_err());
            assert!(Request::decode(&encoded.replacen("4d", "00", 1)).is_err());
            assert!(Request { leg: Leg::Continuous { taker: Hash64::default() }, ..q }.encode().is_err());
        }
    }
}
