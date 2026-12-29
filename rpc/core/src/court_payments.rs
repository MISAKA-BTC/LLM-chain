//! Read-only GC2 claim accounting at a pinned state-carriage cut. Only
//! actual selected coinbase drains contribute to the paid amount.
use crate::GetPalwFenceScheduleResponse;
use kaspa_consensus_core::{Hash64, api::CourtServicePaymentsV3};
use serde::{Deserialize, Serialize};
use std::io;

pub const VIEW: &str = "gc2-court-service-payments-v3";
pub const MAX_BYTES: usize = 2048;

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent Court service payment observation")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub tip: Hash64,
    pub parent: Hash64,
    pub claim: Hash64,
}

impl Query {
    pub fn key(self) -> io::Result<String> {
        if self.tip == self.parent || [self.tip, self.parent, self.claim].contains(&Hash64::default()) {
            return Err(bad());
        }
        Ok(format!("{}/{}/{}", self.tip, self.parent, self.claim))
    }
    pub fn parse(key: &str) -> io::Result<Self> {
        if key.len() != 386 {
            return Err(bad());
        }
        let mut parts = key.split('/');
        let mut hash = || parts.next().filter(|s| s.len() == 128).and_then(|s| s.parse::<Hash64>().ok()).ok_or_else(bad);
        let query = Self { tip: hash()?, parent: hash()?, claim: hash()? };
        if query.key()? != key {
            return Err(bad());
        }
        Ok(query)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    genesis: Hash64,
    query: Query,
    committed_root: Hash64,
    parent_daa: String,
    generation: String,
    import_epoch: String,
    sources: String,
    paid: String,
    queued: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observation {
    pub generation: u64,
    pub import_epoch: u64,
    pub parent_daa: u64,
    pub sources: u64,
    pub paid: u128,
    pub queued: u128,
}

fn decimal<T: std::str::FromStr + ToString>(s: &str) -> io::Result<T> {
    s.parse::<T>().ok().filter(|n| n.to_string() == s).ok_or_else(bad)
}

impl Observation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        import_epoch: u64,
        cut: CourtServicePaymentsV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let wire = Wire {
            kind: VIEW.into(),
            genesis,
            query,
            committed_root: cut.committed_root,
            parent_daa: cut.parent_daa.to_string(),
            generation: generation.to_string(),
            import_epoch: import_epoch.to_string(),
            sources: cut.sources.to_string(),
            paid: cut.paid.to_string(),
            queued: cut.queued.to_string(),
        };
        let view_json = serde_json::to_string(&wire).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: cut.parent_daa, view_json };
        Self::decode(&reply, genesis, query, cut.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, committed_root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available
            || !reply.found
            || reply.view_json.len() > MAX_BYTES
            || [genesis, committed_root].contains(&Hash64::default())
        {
            return Err(bad());
        }
        let w: Wire = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        if w.kind != VIEW || w.query != query || w.genesis != genesis || w.committed_root != committed_root {
            return Err(bad());
        }
        let observed = Self {
            generation: decimal(&w.generation)?,
            import_epoch: decimal(&w.import_epoch)?,
            parent_daa: decimal(&w.parent_daa)?,
            sources: decimal(&w.sources)?,
            paid: decimal(&w.paid)?,
            queued: decimal(&w.queued)?,
        };
        if observed.parent_daa != reply.now_daa
            || observed.sources == 0
            || observed.paid.checked_add(observed.queued).is_none_or(|due| due > u128::from(observed.sources) * u128::from(u64::MAX))
        {
            return Err(bad());
        }
        Ok(observed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payment_view_rejects_other_parents_short_histories_and_noncanonical_totals() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let key = q.key().unwrap();
        assert_eq!(Query::parse(&key).unwrap(), q);
        assert!(Query::parse(&format!("{key}/")).is_err());
        assert!(Query { tip: q.parent, ..q }.key().is_err());
        let cut = CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 99, sources: 2, paid: 1u128 << 64, queued: 21 };
        let mut reply = Observation::encode(h(5), q, 7, 11, cut).unwrap();
        let read = |r| Observation::decode(r, h(5), q, h(4));
        let result = read(&reply).unwrap();
        assert_eq!((result.paid, result.queued, result.generation, result.import_epoch), (1u128 << 64, 21, 7, 11));
        assert!(Observation::decode(&reply, h(5), Query { parent: h(6), ..q }, h(4)).is_err());
        assert!(Observation::decode(&reply, h(5), q, h(6)).is_err());
        assert!(Observation::encode(h(5), q, 7, 11, CourtServicePaymentsV3 { sources: 1, ..cut }).is_err());
        reply.found = false;
        assert!(read(&reply).is_err());
        reply.found = true;
        reply.now_daa += 1;
        assert!(read(&reply).is_err());
        reply.now_daa -= 1;
        reply.view_json = reply.view_json.replace("\"21\"", "\"021\"");
        assert!(read(&reply).is_err());
    }
}
