//! Fixed, public chain coordinates only. Neither the receipt nor a journal
//! path crosses the node boundary. This is never a delivery authorization.
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    market_external_v1::{Prefix, Request},
    tx::TransactionOutpoint,
};
use std::io::{self, ErrorKind};

mod receiver;
pub const VIEW: &str = "isolated-delivery-reservation-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Query {
    pub tip: Hash64,
    pub genesis: Hash64,
    pub policy: Hash64,
    pub request: Hash64,
    pub source: Hash64,
    pub output_index: u32,
    /// (accepting block, transaction) of source and intent, in order.
    pub accepted: [(Hash64, Hash64); 2],
    pub original: Prefix,
    pub frontier: Prefix,
}

impl Query {
    pub fn encode(&self) -> io::Result<String> {
        let [(a, x), (b, y)] = self.accepted;
        if [
            self.tip,
            self.genesis,
            self.policy,
            self.request,
            self.source,
            a,
            b,
            x,
            y,
            self.original.block,
            self.original.root,
            self.frontier.block,
            self.frontier.root,
        ]
        .contains(&Hash64::default())
            || a == b
            || x == y
            || Request::source_id(&TransactionOutpoint::new(x, self.output_index)) != self.source
            || self.original.block == self.frontier.block && self.original != self.frontier
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok(hex::encode(borsh::to_vec(self)?))
    }
    pub fn decode(key: &str) -> io::Result<Self> {
        if key.len() > 1800 {
            return Err(ErrorKind::InvalidInput.into());
        }
        let q: Self = borsh::from_slice(&hex::decode(key).map_err(|_| ErrorKind::InvalidInput)?)?;
        if q.encode()? != key {
            return Err(ErrorKind::InvalidInput.into());
        }
        Ok(q)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Check {
    Held,
    SafetyStop,
    Protected { latest: Prefix, settled: Prefix },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Read {
    pub query: Query,
    pub epoch: u64,
    pub generation: u64,
    pub check: Check,
}
impl Read {
    pub fn encode(&self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(self)?))
    }
    pub fn decode(raw: &str, query: Query, epoch: u64, generation: u64) -> io::Result<Self> {
        if raw.len() > 2400 {
            return Err(ErrorKind::InvalidData.into());
        }
        let r: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| ErrorKind::InvalidData)?)?;
        if (r.query, r.epoch, r.generation) != (query, epoch, generation) || r.encode()? != raw {
            return Err(ErrorKind::InvalidData.into());
        }
        if let Check::Protected { latest, settled } = r.check {
            if latest.block != query.tip
                || [latest.root, settled.block, settled.root].contains(&Hash64::default())
                || [query.original, query.frontier, latest, settled]
                    .iter()
                    .any(|p| p.block == settled.block && *p != settled || p.block == latest.block && *p != latest)
            {
                return Err(ErrorKind::InvalidData.into());
            }
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_tip_reimport_or_different_origin_withdraws_the_read() {
        let h = Hash64::from_u64_word;
        let old = Prefix { block: h(9), root: h(10) };
        let q = Query {
            tip: h(1),
            genesis: h(2),
            policy: h(3),
            request: h(4),
            source: Request::source_id(&TransactionOutpoint::new(h(6), 7)),
            output_index: 7,
            accepted: [(h(5), h(6)), (h(7), h(8))],
            original: old,
            frontier: old,
        };
        assert_eq!(Query::decode(&q.encode().unwrap()).unwrap(), q);
        let read = Read {
            query: q,
            epoch: 3,
            generation: 4,
            check: Check::Protected { latest: Prefix { block: h(1), root: h(11) }, settled: old },
        };
        let raw = read.encode().unwrap();
        assert_eq!(Read::decode(&raw, q, 3, 4).unwrap(), read);
        assert!(Read::decode(&raw, q, 4, 4).is_err());
        assert!(Read::decode(&raw, q, 3, 5).is_err());
        assert!(Read::decode(&raw, Query { request: h(12), ..q }, 3, 4).is_err());
        assert!(Query { output_index: 8, ..q }.encode().is_err());
    }
}

impl super::DeliveryScope {
    /// The selected block and independently known source index are the only
    /// inputs not already committed by the retained original.
    pub fn isolated_query(&self, raw: &str, tip: Hash64, output_index: u32) -> io::Result<Option<Query>> {
        use super::id;
        let record = self.parse(raw, true)?;
        if record.safety_stop {
            return Ok(None);
        }
        let Some(row) = record.reservation else { return Ok(None) };
        let Some(pair) = record.journal_evidence.original_acceptance else { return Ok(None) };
        let previous = record.journal_evidence.frontier.ok_or(ErrorKind::InvalidData)?;
        let q = Query {
            tip,
            genesis: self.genesis,
            policy: self.policy,
            source: self.source,
            request: self.request,
            output_index,
            accepted: [
                (id(&pair.source.block)?, id(&pair.source.transaction)?),
                (id(&pair.intent.block)?, id(&pair.intent.transaction)?),
            ],
            original: Prefix { block: id(&row.protected_block)?, root: id(&row.protected_root)? },
            frontier: Prefix { block: id(&previous.block)?, root: id(&previous.root)? },
        };
        q.encode()?;
        Ok(Some(q))
    }
}

pub async fn observe(
    api: &(impl crate::api::rpc::RpcApi + ?Sized),
    query: Query,
    at: &crate::market_position::PositionPublication,
) -> io::Result<Read> {
    if at.selected_block() != query.tip {
        return Err(ErrorKind::WouldBlock.into());
    }
    let request = crate::GetPalwFenceScheduleRequest { view: VIEW.into(), key: query.encode()? };
    let answer = api.get_palw_fence_schedule(request).await.map_err(|_| ErrorKind::WouldBlock)?;
    if !answer.available || !answer.found || Some(answer.now_daa) != at.selected_daa() {
        return Err(ErrorKind::WouldBlock.into());
    }
    Read::decode(
        &answer.view_json,
        query,
        at.import_epoch().ok_or(ErrorKind::WouldBlock)?,
        at.virtual_generation().ok_or(ErrorKind::WouldBlock)?,
    )
}

impl Read {
    /// A protected reservation alone says nothing about provider delivery.
    pub fn coordinates(&self) -> serde_json::Value {
        use serde_json::json;
        let q = self.query;
        let (state, points) = match self.check {
            Check::Held => ("held", None),
            Check::SafetyStop => ("safety-stop", None),
            Check::Protected { latest, settled } => {
                ("protected", Some(json!({"root":latest.root,"protectedBlock":settled.block,"protectedRoot":settled.root})))
            }
        };
        json!({"kind":VIEW,"readOnly":true,"resendAuthorized":false,"currentFulfillment":null,
            "genesis":q.genesis,"policy":q.policy,"source":q.source,"request":q.request,
            "outputIndex":q.output_index,"tip":q.tip,"importEpoch":self.epoch.to_string(),"virtualGeneration":self.generation.to_string(),
            "status":state,"points":points,"originalBlock":q.original.block,"originalRoot":q.original.root,
            "frontierBlock":q.frontier.block,"frontierRoot":q.frontier.root,
            "sourceBlock":q.accepted[0].0,"sourceTransaction":q.accepted[0].1,"intentBlock":q.accepted[1].0,"intentTransaction":q.accepted[1].1})
    }
}
