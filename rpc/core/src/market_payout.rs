//! Fixed query and bounded read-only reply over getPalwFenceSchedule.
mod client;
pub use client::{ProtectedPayment,decode_observation,protected_receipt,read_protected_payment};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    market_external_v2::{LockRow, Prefix, Request},
    tx::{TransactionOutpoint, UtxoEntry},
};
use std::io::{self, ErrorKind};

pub const VIEW: &str = "market-payout-v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Funding {
    pub point: TransactionOutpoint,
    pub accepting_block: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Query {
    pub tip: Hash64,
    pub request: Request,
    /// Source, lock fee and payout fee in that order.
    pub funding: [Funding; 3],
    pub previous: Option<Prefix>,
}

impl Query {
    pub fn encode(&self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(self)?))
    }
    pub fn decode(key: &str) -> io::Result<Self> {
        let invalid = || io::Error::from(ErrorKind::InvalidInput);
        if key.len() > 2304 {
            return Err(invalid());
        }
        let q: Self = borsh::from_slice(&hex::decode(key).map_err(|_| invalid())?)?;
        if q.encode()? != key
            || q.tip == Hash64::default()
            || q.request.id().is_err()
            || Request::source_id(&q.funding[0].point) != q.request.source
            || q.funding.iter().enumerate().any(|(i, f)| {
                f.accepting_block == Hash64::default()
                    || f.point.transaction_id == Hash64::default()
                    || q.funding[..i].iter().any(|p| p.point == f.point)
            })
            || q.previous.is_some_and(|p| p.block == Hash64::default() || p.root == Hash64::default())
        {
            return Err(invalid());
        }
        Ok(q)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Snapshot {
    pub prefix: Prefix,
    pub row: Option<LockRow>,
    pub lock_protected: bool,
    pub payment_protected: bool,
    pub funding: [Option<UtxoEntry>; 3],
    pub escrow: Option<UtxoEntry>,
    pub recipient: Option<UtxoEntry>,
    pub available: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Response {
    Pending,
    SafetyStop,
    Observed(Snapshot),
}

impl Response {
    pub fn encode(&self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(self)?))
    }
    pub fn decode(raw: &str) -> io::Result<Self> {
        if raw.len() > 32768 {
            return Err(ErrorKind::InvalidData.into());
        }
        borsh::from_slice(&hex::decode(raw).map_err(|_| ErrorKind::InvalidData)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_query_rejects_aliases_duplicate_inputs_and_trailing_data() {
        let h = Hash64::from_u64_word;
        let funding = [1, 2, 3].map(|n| Funding { point: TransactionOutpoint::new(h(n), 0), accepting_block: h(5) });
        let request = Request {
            network: h(6),
            genesis: h(7),
            owner: h(8),
            asset: h(9),
            amount: 1,
            destination: h(10),
            nonce: 0,
            source: Request::source_id(&funding[0].point),
            policy: h(11),
        };
        let mut q = Query { tip: h(12), request, funding, previous: Some(Prefix { block: h(13), root: h(14) }) };
        let key = q.encode().unwrap();
        assert_eq!(Query::decode(&key).unwrap(), q);
        assert!(Query::decode(&key.to_uppercase()).is_err());
        assert!(Query::decode(&(key + "00")).is_err());
        q.funding[1] = q.funding[0];
        assert!(Query::decode(&q.encode().unwrap()).is_err());
        assert!(Response::decode("0000").is_err());
    }
}
